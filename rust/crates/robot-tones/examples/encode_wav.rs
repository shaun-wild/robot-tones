//! Writes a message to a WAV file and reads it back.
//!
//!     cargo run --example encode_wav -- "Hello robot" air hello.wav

use std::env;
use std::fs;

use robot_tones::wav::{read_wav, write_wav};
use robot_tones::{decode_samples, encode, Voice};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let text = args.first().map_or("Hello robot", String::as_str);
    let voice = args.get(1).and_then(|v| Voice::from_name(v)).unwrap_or(Voice::Air);
    let path = args.get(2).map_or("hello.wav", String::as_str);
    let fs = 48000;

    let samples = encode(text, voice, fs).expect("text is short enough");
    fs::write(path, write_wav(&samples, fs)).expect("write the WAV file");
    println!("wrote {path}: {:.2} s in {voice}", samples.len() as f64 / f64::from(fs));

    let audio = read_wav(&fs::read(path).unwrap()).unwrap();
    for m in decode_samples(&audio.samples, audio.sample_rate, &[]) {
        println!("read back: {:?} ({}, {} bytes, speed {:.4})", m.text, m.voice, m.length, m.speed);
    }
}
