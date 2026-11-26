//! Measures how much work the listener costs per second of audio.
//!
//!     cargo run --release --example cpu_cost
//!
//! It makes 60 s of quiet hiss with a few messages and control signals
//! mixed in, pushes it through a listener in 1024-sample blocks (like a
//! microphone callback), and prints the time per second of audio.

use std::time::Instant;

use robot_tones::{encode, Control, Controls, Event, Listener, ListenerConfig, Voice};

struct Hiss(u64);

impl Hiss {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.02
    }
}

fn recording(fs: u32, seconds: usize) -> Vec<f32> {
    let mut hiss = Hiss(0x9E3779B97F4A7C15);
    let mut x: Vec<f32> = (0..fs as usize * seconds).map(|_| hiss.next()).collect();
    let sounds = [
        encode("Hello, my name is home server.", Voice::Air, fs).unwrap(),
        Control::Ack.encode(fs),
        encode("Robot 7 to base: battery 82%, all good.", Voice::Flash, fs).unwrap(),
        Control::Nack.encode(fs),
        encode("Kitchen lights off, door locked, 21 degrees.", Voice::Calm, fs).unwrap(),
    ];
    for (i, s) in sounds.iter().enumerate() {
        let at = (5 + 10 * i) * fs as usize;
        for (j, v) in s.iter().enumerate() {
            x[at + j] += 0.5 * v;
        }
    }
    x
}

fn run(label: &str, fs: u32, x: &[f32], config: ListenerConfig) {
    let mut listener = Listener::with_config(fs, config);
    let (mut messages, mut controls) = (0, 0);
    let t = Instant::now();
    for block in x.chunks(1024) {
        for e in listener.push(block) {
            match e {
                Event::Message(_) => messages += 1,
                Event::Control(_) => controls += 1,
                _ => {}
            }
        }
    }
    let secs = t.elapsed().as_secs_f64();
    let audio = x.len() as f64 / f64::from(fs);
    println!(
        "{label:38} {:6.2} ms per second of audio ({:5.2}% of one core), {messages} messages, {controls} controls",
        1000.0 * secs / audio,
        100.0 * secs / audio
    );
}

fn main() {
    for fs in [48000, 44100, 16000] {
        let x = recording(fs, 60);
        println!("{fs} Hz, 60 s with 3 messages and 2 control signals:");
        run("  whole listener (messages + controls)", fs, &x, ListenerConfig::default().voices(&Voice::WEB));
        run("  messages only", fs, &x, ListenerConfig::default().voices(&Voice::WEB).controls(Controls::Ignore));
        let quiet: Vec<f32> = x.iter().enumerate().filter(|(i, _)| *i < fs as usize * 4).map(|(_, v)| *v).collect();
        let mut quiet60 = Vec::new();
        for _ in 0..15 {
            quiet60.extend_from_slice(&quiet);
        }
        run("  hiss only (the doorbell part)", fs, &quiet60, ListenerConfig::default().voices(&Voice::WEB));
    }
}
