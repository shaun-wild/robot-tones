//! Two robots talking through one pretend air, using the sans-IO `Talk`
//! handshake via `Station`. The first try (flash) is damaged on the way,
//! so the listener asks "say again, slower" and the sender steps down to air.
//!
//!     cargo run --release --example conversation

use std::collections::VecDeque;

use robot_tones::talk::{Station, StationOutput, TalkConfig, TalkEvent};
use robot_tones::Voice;

const FS: u32 = 48000;
const BLOCK: usize = 960;

struct Robot {
    name: &'static str,
    station: Station,
    speaker: VecDeque<f32>,
    playing: bool,
    sent_flash: bool,
}

impl Robot {
    fn new(name: &'static str, first_voice: Voice) -> Self {
        let station = Station::new(FS, TalkConfig { first_voice, ..TalkConfig::default() });
        Robot { name, station, speaker: VecDeque::new(), playing: false, sent_flash: false }
    }

    fn step(&mut self, now: f64) -> Option<TalkEvent> {
        let mut last = None;
        while let Some(out) = self.station.poll() {
            match out {
                StationOutput::Play(mut sound) => {
                    if self.sent_flash {
                        let n = sound.len();
                        sound[n / 4..].iter_mut().for_each(|s| *s = 0.0);
                        self.sent_flash = false;
                    }
                    self.speaker.extend(sound);
                    self.playing = true;
                }
                StationOutput::Event(e) => {
                    println!("{now:5.2} s  {:5}  {}", self.name, e.to_json());
                    self.sent_flash = matches!(e, TalkEvent::Sending { voice: Voice::Flash, .. });
                    last = Some(e);
                }
            }
        }
        last
    }

    fn speak(&mut self, now: f64) -> Vec<f32> {
        let block = (0..BLOCK).map(|_| self.speaker.pop_front().unwrap_or(0.0)).collect();
        if self.playing && self.speaker.is_empty() {
            self.playing = false;
            self.station.played(now);
        }
        block
    }
}

fn main() {
    let mut alice = Robot::new("alice", Voice::Flash);
    let mut bob = Robot::new("bob", Voice::Air);
    alice.station.send(0.0, "Robot 7 to base: battery 82%, all good.").unwrap();
    let mut noise = 12345u32;
    for k in 0..(30 * FS as usize / BLOCK) {
        let now = (k + 1) as f64 * BLOCK as f64 / f64::from(FS);
        let done = matches!(alice.step(now), Some(TalkEvent::Delivered { .. } | TalkEvent::Failed { .. }));
        bob.step(now);
        let (a, b) = (alice.speak(now), bob.speak(now));
        let mut hiss = || {
            noise = noise.wrapping_mul(1664525).wrapping_add(1013904223);
            (noise >> 8) as f32 / (1 << 24) as f32 * 0.01 - 0.005
        };
        let air: Vec<f32> = a.iter().zip(&b).map(|(x, y)| x + y + hiss()).collect();
        alice.station.push_audio(now, &air);
        bob.station.push_audio(now, &air);
        if done {
            break;
        }
    }
}
