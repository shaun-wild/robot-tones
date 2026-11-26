//! The streaming listener: voices found by themselves, any block size, noise,
//! speed drift, sample rates, and no false signals in silence.

mod common;

use common::{noisy, Rng};
use robot_tones::{decode_samples, encode, find_controls, Control, Event, Listener, Voice};

const TEXTS: [&str; 3] = ["Hello, my name is home server.", "Robot 7 to base: battery 82%, all good.", "ok"];

#[test]
fn every_voice_reads_back_without_being_told() {
    for v in Voice::ALL {
        for t in TEXTS {
            let heard = decode_samples(&encode(t, v, 48000).unwrap(), 48000, &[]);
            assert_eq!(heard.len(), 1, "{v} {t:?}");
            assert_eq!((heard[0].text.as_str(), heard[0].voice), (t, v));
            assert_eq!(heard[0].bytes_fixed, 0);
        }
    }
}

#[test]
fn block_size_does_not_change_what_is_heard() {
    let fs = 44100;
    let mut x = vec![0.001f32; 7000];
    x.extend(encode(TEXTS[1], Voice::Air, fs).unwrap());
    x.extend(Control::Ack.encode(fs));
    x.extend(encode(TEXTS[0], Voice::Flash, fs).unwrap());
    x.extend(vec![0.001f32; 30000]);
    let mut reference: Option<Vec<String>> = None;
    for block in [1, 17, 128, 1000, 4096, 48000, x.len()] {
        let mut l = Listener::new(fs);
        let mut events = Vec::new();
        for b in x.chunks(block) {
            events.extend(l.push(b));
        }
        events.extend(l.flush());
        let got: Vec<String> = events
            .iter()
            .filter_map(|e| match e {
                Event::Message(m) => Some(format!("{} {} {:.4}", m.voice, m.text, m.start)),
                Event::Control(c) => Some(format!("{} {:.3}", c.kind, c.start)),
                _ => None,
            })
            .collect();
        assert_eq!(got.len(), 3, "block {block}: {got:?}");
        match &reference {
            None => reference = Some(got),
            Some(r) => assert_eq!(&got, r, "block {block}"),
        }
    }
}

#[test]
fn reads_through_hiss_random_start_and_speed_drift() {
    let mut rng = Rng(20261126);
    for v in [Voice::Air, Voice::Flash, Voice::Calm] {
        for (i, t) in TEXTS.iter().enumerate() {
            for (fs, speed) in [(48000, 1.01), (48000, 0.99), (44100, 1.01)] {
                if fs == 44100 && i > 0 {
                    continue;
                }
                let (x, off) = noisy(&encode(t, v, fs).unwrap(), fs, speed, &mut rng);
                let heard = decode_samples(&x, fs, &[]);
                assert_eq!(heard.len(), 1, "{v} {t:?} {fs} {speed}");
                assert_eq!((heard[0].text.as_str(), heard[0].voice), (*t, v), "{fs} {speed}");
                assert!((heard[0].start - off - 0.02 / speed).abs() < 0.001, "start {} vs {off}", heard[0].start);
                assert!((heard[0].speed - speed).abs() < 0.002, "speed {} vs {speed}", heard[0].speed);
            }
        }
    }
}

#[test]
fn works_at_low_and_odd_sample_rates() {
    for fs in [16000, 22050, 32000, 96000] {
        for v in [Voice::Air, Voice::Calm, Voice::Flash] {
            let heard = decode_samples(&encode(TEXTS[0], v, fs).unwrap(), fs, &[]);
            assert_eq!(heard.first().map(|m| m.text.as_str()), Some(TEXTS[0]), "{v} at {fs} Hz");
        }
    }
}

#[test]
fn digital_silence_after_sound_is_not_a_control_signal() {
    let fs = 44100;
    let mut x = Control::Ack.encode(fs);
    x.extend(encode("ok", Voice::Flash, fs).unwrap());
    x.extend(vec![0.0; fs as usize]);
    let found: Vec<Control> = find_controls(&x, fs).into_iter().map(|c| c.kind).collect();
    assert_eq!(found, [Control::Ack]);
    let quick = encode(TEXTS[1], Voice::Quick, 48000).unwrap();
    assert!(find_controls(&quick, 48000).is_empty());
}

#[test]
fn hiss_alone_is_heard_as_nothing() {
    let mut rng = Rng(7);
    let x: Vec<f32> = (0..48000 * 20).map(|_| (0.1 * rng.gauss()) as f32).collect();
    let mut l = Listener::new(48000);
    let mut events = Vec::new();
    for b in x.chunks(2048) {
        events.extend(l.push(b));
    }
    events.extend(l.flush());
    assert!(events.iter().all(|e| matches!(e, Event::Whoop { .. } | Event::Failed { .. })), "{events:?}");
    assert!(!events.iter().any(|e| matches!(e, Event::Whoop { .. })), "pure hiss should not even look like a whoop");
}

#[test]
fn a_damaged_message_is_reported_not_guessed() {
    let fs = 48000;
    let mut x = encode(TEXTS[1], Voice::Flash, fs).unwrap();
    let start = (0.02 + 0.05 + 0.01) * fs as f64;
    for s in &mut x[start as usize + 3000..start as usize + 9000] {
        *s = 0.0;
    }
    let mut l = Listener::new(fs);
    let mut events = l.push(&x);
    events.extend(l.flush());
    assert!(!events.iter().any(|e| matches!(e, Event::Message(_))));
    assert!(events.iter().any(|e| matches!(e, Event::Failed { .. })), "{events:?}");
}

#[test]
fn long_messages_use_the_long_header() {
    let text: String = (0..60).map(|i| format!("w{i} ")).collect();
    let heard = decode_samples(&encode(&text, Voice::Air, 48000).unwrap(), 48000, &[]);
    assert_eq!(heard[0].text, text);
    assert!(heard[0].length >= 127);
    assert!(robot_tones::frame_bits(&"🤖".repeat(1100), Voice::Air).is_err());
}

/// The same damaged recording as the web page's test.mjs: flash with all but its
/// first quarter silenced, in hiss made by the same generator.
fn damaged_flash(seed: u32, text: &str, fs: u32) -> Vec<f32> {
    let mut m = encode(text, Voice::Flash, fs).unwrap();
    let n = m.len();
    m[n / 4..].iter_mut().for_each(|s| *s = 0.0);
    let mut s = u64::from(seed);
    let mut g = || {
        s = (s * 1664525 + 1013904223) % 4294967296;
        s as f64 / 4294967296.0
    };
    (0..n + 8 * fs as usize)
        .map(|i| {
            let (u, v) = (g() + 1e-12, g());
            let hiss = 0.003 * (-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * v).cos();
            (hiss + if i < n { f64::from(m[i]) } else { 0.0 }) as f32
        })
        .collect()
}

#[test]
fn a_damaged_message_is_reported_in_time_for_say_again() {
    for (seed, text) in [(2, "Robot 7 to base: battery 82%, all good."), (10, "Hello, my name is home server.")] {
        let fs = 48000;
        let x = damaged_flash(seed, text, fs);
        let mut l = Listener::new(fs);
        let (mut pushed, mut whoop, mut failed_at) = (0usize, None, None);
        for block in x.chunks(1024) {
            pushed += block.len();
            for e in l.push(block) {
                match e {
                    Event::Whoop { start, .. } if whoop.is_none() => whoop = Some(start),
                    Event::Failed { .. } if failed_at.is_none() => failed_at = Some(pushed as f64 / f64::from(fs)),
                    Event::Message(m) => panic!("seed {seed}: read {:?} from a damaged message", m.text),
                    _ => {}
                }
            }
        }
        let lag = failed_at.unwrap_or(f64::INFINITY) - whoop.unwrap();
        assert!(lag < 2.0, "seed {seed}: failure reported {lag:.2} s after the whoop");
    }
}
