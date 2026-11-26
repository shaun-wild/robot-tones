//! Checks the crate against golden vectors made by the Python reference
//! (and, for some WAVs, by the web page's JavaScript). Remake them with
//! `tools/make_golden.py`.

use std::fs;
use std::path::{Path, PathBuf};

use robot_tones::rs::{Codec, SymbolSize};
use robot_tones::squash::{pack, squash, unsquash, Packing};
use robot_tones::wav::read_wav;
use robot_tones::{check, decode_samples, duration, encode, find_controls, frame_bits, Control, Voice};
use serde_json::Value;

fn data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(name)
}

fn json(name: &str) -> Value {
    serde_json::from_str(&fs::read_to_string(data(name)).unwrap()).unwrap()
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

fn bits(s: &str) -> Vec<u8> {
    s.bytes().map(|b| b - b'0').collect()
}

fn voice(v: &Value) -> Voice {
    Voice::from_name(v.as_str().unwrap()).unwrap()
}

#[test]
fn squash_matches_python() {
    for case in json("squash.json").as_array().unwrap() {
        let text = case["text"].as_str().unwrap();
        assert_eq!(pack(text), hex(case["pack"].as_str().unwrap()), "pack {text:?}");
        let (packing, bytes) = squash(text);
        let flag = case["flag"].as_u64().unwrap();
        assert_eq!(packing.flag() as u64, flag, "flag {text:?}");
        assert_eq!(bytes, hex(case["hex"].as_str().unwrap()), "bytes {text:?}");
        assert_eq!(unsquash(packing, &bytes).unwrap(), text);
    }
}

#[test]
fn checks_match_python() {
    let c = json("checks.json");
    for case in c["crc"].as_array().unwrap() {
        let d = hex(case["hex"].as_str().unwrap());
        assert_eq!(u64::from(check::crc8(&d)), case["crc8"].as_u64().unwrap());
        assert_eq!(u64::from(check::crc16(&d)), case["crc16"].as_u64().unwrap());
    }
    for case in c["scramble"].as_array().unwrap() {
        assert_eq!(check::scramble(&bits(case["bits"].as_str().unwrap())), bits(case["out"].as_str().unwrap()));
    }
}

fn codec(case: &Value) -> Codec {
    let size = if case["c_exp"].as_u64() == Some(4) { SymbolSize::Nibble } else { SymbolSize::Byte };
    Codec::new(case["nsym"].as_u64().unwrap() as usize, size)
}

#[test]
fn reed_solomon_matches_reedsolo() {
    let r = json("rs.json");
    for case in r["encode"].as_array().unwrap() {
        assert_eq!(codec(case).encode(&hex(case["data"].as_str().unwrap())), hex(case["code"].as_str().unwrap()));
    }
    let (mut fixed, mut refused) = (0, 0);
    for case in r["decode"].as_array().unwrap() {
        let erase: Vec<usize> =
            case["erase"].as_array().unwrap().iter().map(|p| p.as_u64().unwrap() as usize).collect();
        let got = codec(case).decode(&hex(case["input"].as_str().unwrap()), &erase).ok();
        let want = case["output"].as_str().map(hex);
        assert_eq!(got, want, "case {case}");
        if want.is_some() {
            fixed += 1
        } else {
            refused += 1
        }
    }
    assert!(fixed > 50 && refused > 20, "vectors should cover both outcomes: {fixed} fixed, {refused} refused");
}

#[test]
fn frame_bits_match_python() {
    let cases = json("frames.json");
    for case in cases.as_array().unwrap() {
        let (v, text) = (voice(&case["voice"]), case["text"].as_str().unwrap());
        let f = frame_bits(text, v).unwrap();
        assert_eq!(f.bits, bits(case["bits"].as_str().unwrap()), "{v} {text:?}");
        let p = &case["parts"];
        assert_eq!(f.header as u64, p["header"].as_u64().unwrap());
        assert_eq!(f.text as u64, p["text"].as_u64().unwrap());
        assert_eq!(f.crc as u64, p["crc"].as_u64().unwrap());
        assert_eq!(f.repair as u64, p["repair"].as_u64().unwrap());
        assert_eq!(f.packing == Packing::Squashed, p["squashed"].as_u64().unwrap() == 1);
        assert!((duration(text, v).unwrap() - case["duration"].as_f64().unwrap()).abs() < 1e-12);
    }
}

fn read_f32(name: &str) -> Vec<f32> {
    fs::read(data(&format!("samples/{name}")))
        .unwrap()
        .chunks(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

#[test]
fn samples_match_python() {
    let mut worst = 0.0f32;
    for case in json("samples.json").as_array().unwrap() {
        let fs = case["fs"].as_u64().unwrap() as u32;
        let want = read_f32(case["file"].as_str().unwrap());
        let got = match case.get("control") {
            Some(kind) => Control::from_name(kind.as_str().unwrap()).unwrap().encode(fs),
            None => encode(case["text"].as_str().unwrap(), voice(&case["voice"]), fs).unwrap(),
        };
        assert_eq!(got.len(), want.len(), "{}", case["file"]);
        let diff = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        assert!(diff <= 1e-6, "{}: largest difference {diff}", case["file"]);
        worst = worst.max(diff);
    }
    println!("largest sample difference from Python: {worst:e} (one 16-bit step is {:e})", 1.0 / 32767.0);
}

#[test]
fn reads_python_and_js_wavs() {
    for case in json("wav.json").as_array().unwrap() {
        let file = case["file"].as_str().unwrap();
        let audio = read_wav(&fs::read(data(&format!("wav/{file}"))).unwrap()).unwrap();
        assert_eq!(u64::from(audio.sample_rate), case["fs"].as_u64().unwrap());
        let controls = find_controls(&audio.samples, audio.sample_rate);
        let python = case["python_controls"].as_array().unwrap();
        assert_eq!(controls.len(), python.len(), "{file}: Python heard other control signals");
        for (got, want) in controls.iter().zip(python) {
            assert_eq!(got.kind.name(), want["kind"].as_str().unwrap(), "{file}");
            assert!((got.start - want["start"].as_f64().unwrap()).abs() < 1e-3, "{file}");
        }
        let heard = decode_samples(&audio.samples, audio.sample_rate, &[]);
        if let Some(kind) = case.get("control") {
            assert_eq!(controls[0].kind.name(), kind.as_str().unwrap(), "{file}");
            assert!(heard.is_empty(), "{file}: a control is not a message");
            continue;
        }
        assert_eq!(heard.len(), 1, "{file}");
        assert_eq!(heard[0].text, case["text"].as_str().unwrap(), "{file}");
        assert_eq!(heard[0].voice, voice(&case["voice"]), "{file}");
    }
}

#[test]
fn reads_room_recordings_like_python_and_js() {
    for case in json("rooms.json").as_array().unwrap() {
        let file = case["file"].as_str().unwrap();
        let audio = read_wav(&fs::read(data(&format!("rooms/{file}"))).unwrap()).unwrap();
        let heard = decode_samples(&audio.samples, audio.sample_rate, &[]);
        let got = heard.first().map(|m| m.text.as_str());
        assert_eq!(got, case["js"].as_str(), "{file}: JS read something else");
        assert_eq!(got, case["python"].as_str(), "{file}: Python read something else");
        if let Some(m) = heard.first() {
            assert_eq!(Some(m.voice.name()), case["js_voice"].as_str(), "{file}");
        }
    }
}

#[test]
fn tables_are_the_web_pages_tables() {
    let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../web/tables.json");
    let Ok(web) = fs::read(&web) else {
        println!("web/tables.json not found next to the crate, skipped");
        return;
    };
    assert_eq!(fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("data/tables.json")).unwrap(), web);
}
