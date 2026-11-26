//! Turns `data/tables.json` (the squash word list and letter tables, made by
//! `web/build.py` from `squash.py`) into Rust constants at compile time.

use std::fmt::Write as _;
use std::{env, fs, path::Path};

use serde_json::Value;

fn freqs(v: &Value) -> Vec<u64> {
    v.as_array()
        .expect("table must be a list")
        .iter()
        .map(|x| x.as_u64().expect("count must be a whole number"))
        .collect()
}

fn cum(v: &Value) -> Vec<u64> {
    let mut out = vec![0];
    for f in freqs(v) {
        out.push(out.last().unwrap() + f);
    }
    out
}

fn emit_cum(out: &mut String, name: &str, v: &Value) {
    let c = cum(v);
    writeln!(out, "pub static {name}: [u32; {}] = {c:?};", c.len()).unwrap();
}

fn rust_str(s: &str) -> String {
    format!("{s:?}")
}

fn main() {
    let src = Path::new("data/tables.json");
    println!("cargo:rerun-if-changed={}", src.display());
    let t: Value =
        serde_json::from_str(&fs::read_to_string(src).expect("read tables.json")).expect("tables.json is not JSON");
    let mut out = String::new();

    let words: Vec<&str> = t["WORDS"].as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect();
    writeln!(
        out,
        "pub static WORDS: [&str; {}] = [{}];",
        words.len(),
        words.iter().map(|w| rust_str(w)).collect::<Vec<_>>().join(", ")
    )
    .unwrap();
    let mut sorted: Vec<(&str, usize)> = words.iter().copied().zip(0..).collect();
    sorted.sort();
    writeln!(
        out,
        "pub static WORDS_SORTED: [(&str, u16); {}] = [{}];",
        sorted.len(),
        sorted.iter().map(|(w, i)| format!("({}, {i})", rust_str(w))).collect::<Vec<_>>().join(", ")
    )
    .unwrap();

    let punct: Vec<char> = t["PUNCT"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            let mut cs = p.as_str().unwrap().chars();
            let c = cs.next().unwrap();
            assert!(cs.next().is_none(), "punctuation must be one character");
            c
        })
        .collect();
    writeln!(out, "pub static PUNCT: [char; {}] = {punct:?};", punct.len()).unwrap();
    for key in ["STOPS", "SPACE_AFTER", "LETTERS"] {
        writeln!(out, "pub const {key}: &str = {};", rust_str(t[key].as_str().unwrap())).unwrap();
    }
    for key in ["TOTAL", "BITS"] {
        writeln!(out, "pub const {key}: u64 = {};", t[key].as_u64().unwrap()).unwrap();
    }
    let char_bits = freqs(&t["CHAR_BITS"]);
    writeln!(out, "pub static CHAR_BITS: [u32; {}] = {char_bits:?};", char_bits.len()).unwrap();

    emit_cum(&mut out, "MAIN_BEGIN", &t["MAIN"]["begin"]);
    emit_cum(&mut out, "MAIN_STOP", &t["MAIN"]["stop"]);
    emit_cum(&mut out, "MAIN_MID", &t["MAIN"]["mid"]);
    emit_cum(&mut out, "CASE_START", &t["CASE"]["start"]);
    emit_cum(&mut out, "CASE_MID", &t["CASE"]["mid"]);
    emit_cum(&mut out, "UPBIT", &t["UPBIT"]);
    emit_cum(&mut out, "DIGIT1", &t["DIGIT1"]);
    emit_cum(&mut out, "DIGITN", &t["DIGITN"]);
    emit_cum(&mut out, "CHAR_CLASS", &t["CHAR_CLASS"]);

    let spell = t["SPELLT"].as_array().unwrap();
    for (i, row) in spell.iter().enumerate() {
        emit_cum(&mut out, &format!("SPELLT_{i}"), row);
    }
    writeln!(
        out,
        "pub static SPELLT: [&[u32]; {}] = [{}];",
        spell.len(),
        (0..spell.len()).map(|i| format!("&SPELLT_{i}")).collect::<Vec<_>>().join(", ")
    )
    .unwrap();

    for k in 1..=8 {
        emit_cum(&mut out, &format!("UNIFORM_{k}"), &t["UNIFORM"][k.to_string()]);
    }
    writeln!(
        out,
        "pub static UNIFORM: [&[u32]; 8] = [{}];",
        (1..=8).map(|k| format!("&UNIFORM_{k}")).collect::<Vec<_>>().join(", ")
    )
    .unwrap();

    for key in ["END", "SPELL", "NUMBER", "CHAR", "SPACE", "GLUE", "P0", "W0"] {
        writeln!(out, "pub const TOKEN_{key}: usize = {};", t["TOKENS"][key].as_u64().unwrap()).unwrap();
    }

    let dest = Path::new(&env::var("OUT_DIR").unwrap()).join("tables.rs");
    fs::write(dest, out).expect("write tables.rs");
}
