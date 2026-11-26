//! The handshake end to end: two stations sharing one pretend air, with
//! hiss, a delay, and optional damage to some sounds.

mod common;

use std::collections::VecDeque;

use common::Rng;
use robot_tones::talk::{SendError, SendFailure, Station, StationOutput, Talk, TalkConfig, TalkEvent};
use robot_tones::Voice;

const FS: u32 = 48000;
const BLOCK: usize = 1024;

#[derive(Clone, Copy, PartialEq)]
enum Damage {
    None,
    Flash,
    Always,
}

struct Robot {
    station: Station,
    playing: VecDeque<f32>,
    is_playing: bool,
    last_voice: Option<Voice>,
    events: Vec<TalkEvent>,
    damage: Damage,
    finished: usize,
}

impl Robot {
    fn new(first_voice: Voice, damage: Damage) -> Self {
        Robot {
            station: Station::new(FS, TalkConfig { first_voice, ..TalkConfig::default() }),
            playing: VecDeque::new(),
            is_playing: false,
            last_voice: None,
            events: Vec::new(),
            damage,
            finished: 0,
        }
    }

    fn poll(&mut self) {
        while let Some(out) = self.station.poll() {
            match out {
                StationOutput::Play(mut samples) => {
                    let hurt = match self.damage {
                        Damage::None => false,
                        Damage::Flash => self.last_voice == Some(Voice::Flash),
                        Damage::Always => self.last_voice.is_some(),
                    };
                    if hurt {
                        let n = samples.len();
                        samples[n / 4..].iter_mut().for_each(|s| *s = 0.0);
                    }
                    self.last_voice = None;
                    self.playing.extend(samples);
                    self.is_playing = true;
                }
                StationOutput::Event(e) => {
                    if let TalkEvent::Sending { voice, .. } = e {
                        self.last_voice = Some(voice);
                    }
                    self.events.push(e);
                }
            }
        }
    }

    fn speak(&mut self, now: f64) -> Vec<f32> {
        let block: Vec<f32> = (0..BLOCK).map(|_| self.playing.pop_front().unwrap_or(0.0)).collect();
        if self.is_playing && self.playing.is_empty() {
            self.is_playing = false;
            self.finished += 1;
            self.station.played(now);
        }
        block
    }
}

struct Air {
    rng: Rng,
    to_a: bool,
    to_b: bool,
    drop_first_ack_to_a: bool,
}

fn run(a: &mut Robot, b: &mut Robot, air: &mut Air, text: &str, seconds: f64) {
    a.station.send(0.0, text).unwrap();
    let steps = (seconds * f64::from(FS) / BLOCK as f64) as usize;
    for k in 0..steps {
        let now = (k + 1) as f64 * BLOCK as f64 / f64::from(FS);
        a.poll();
        b.poll();
        let from_a = a.speak(now);
        let first_ack = b.is_playing && b.finished == 0;
        let mut from_b = b.speak(now);
        if air.drop_first_ack_to_a && first_ack {
            from_b.iter_mut().for_each(|s| *s = 0.0);
        }
        let hiss: Vec<f32> = (0..BLOCK).map(|_| (0.003 * air.rng.gauss()) as f32).collect();
        let mix = |x: &[f32], y: &[f32], on: bool| -> Vec<f32> {
            (0..BLOCK).map(|i| hiss[i] + x[i] + if on { 0.5 * y[i] } else { 0.0 }).collect()
        };
        a.station.push_audio(now, &mix(&from_a, &from_b, air.to_a));
        b.station.push_audio(now, &mix(&from_b, &from_a, air.to_b));
        if a.events.iter().any(|e| matches!(e, TalkEvent::Delivered { .. } | TalkEvent::Failed { .. })) {
            for _ in 0..(FS as usize / BLOCK) {
                b.poll();
                let _ = b.speak(now);
            }
            return;
        }
    }
}

fn air() -> Air {
    Air { rng: Rng(42), to_a: true, to_b: true, drop_first_ack_to_a: false }
}

fn outcome(r: &Robot) -> Option<&TalkEvent> {
    r.events.iter().find(|e| matches!(e, TalkEvent::Delivered { .. } | TalkEvent::Failed { .. }))
}

#[test]
fn delivers_first_time_in_a_quiet_room() {
    let (mut a, mut b) = (Robot::new(Voice::Air, Damage::None), Robot::new(Voice::Air, Damage::None));
    run(&mut a, &mut b, &mut air(), "Hello robot", 15.0);
    assert_eq!(outcome(&a), Some(&TalkEvent::Delivered { voice: Voice::Air, tried: vec![Voice::Air] }));
    assert!(b.events.contains(&TalkEvent::Received { text: "Hello robot".into(), voice: Voice::Air, times: 1 }));
}

#[test]
fn steps_down_when_asked_to_say_it_again() {
    let (mut a, mut b) = (Robot::new(Voice::Flash, Damage::Flash), Robot::new(Voice::Air, Damage::None));
    run(&mut a, &mut b, &mut air(), "Robot 7 to base: battery 82%, all good.", 20.0);
    assert_eq!(outcome(&a), Some(&TalkEvent::Delivered { voice: Voice::Air, tried: vec![Voice::Flash, Voice::Air] }));
    assert!(a.events.contains(&TalkEvent::SlowingDown { voice: Voice::Air }));
    assert!(b.events.iter().any(|e| matches!(e, TalkEvent::HeardJunk { .. })));
}

#[test]
fn gives_up_after_two_silences() {
    let (mut a, mut b) = (Robot::new(Voice::Air, Damage::None), Robot::new(Voice::Air, Damage::None));
    let mut air = air();
    air.to_b = false;
    run(&mut a, &mut b, &mut air, "anyone there?", 30.0);
    assert_eq!(
        outcome(&a),
        Some(&TalkEvent::Failed { reason: SendFailure::NoAnswer, tried: vec![Voice::Air, Voice::Air] })
    );
    assert!(b.events.is_empty());
}

#[test]
fn a_lost_got_it_means_one_repeat_seen_once() {
    let (mut a, mut b) = (Robot::new(Voice::Air, Damage::None), Robot::new(Voice::Air, Damage::None));
    let mut air = air();
    air.drop_first_ack_to_a = true;
    run(&mut a, &mut b, &mut air, "ok", 30.0);
    assert_eq!(outcome(&a), Some(&TalkEvent::Delivered { voice: Voice::Air, tried: vec![Voice::Air, Voice::Air] }));
    let times: Vec<u32> = b
        .events
        .iter()
        .filter_map(|e| if let TalkEvent::Received { times, .. } = e { Some(*times) } else { None })
        .collect();
    assert_eq!(times, [1, 2]);
}

#[test]
fn stops_after_five_tries() {
    let (mut a, mut b) = (Robot::new(Voice::Flash, Damage::Always), Robot::new(Voice::Air, Damage::None));
    run(&mut a, &mut b, &mut air(), "Kitchen lights off, door locked, 21 degrees.", 60.0);
    let tried = vec![Voice::Flash, Voice::Air, Voice::Calm, Voice::Calm, Voice::Calm];
    assert_eq!(outcome(&a), Some(&TalkEvent::Failed { reason: SendFailure::StillAskedToRepeat, tried }));
}

#[test]
fn one_message_at_a_time() {
    let mut talk = Talk::new(TalkConfig::default());
    talk.send(0.0, "first").unwrap();
    assert_eq!(talk.send(0.1, "second"), Err(SendError::Busy));
    assert!(talk.is_deaf(0.1), "deaf while its own sound is playing");
    talk.played(1.0);
    assert!(talk.is_deaf(1.2) && !talk.is_deaf(1.5), "deaf for the echo tail only");
    assert_eq!(talk.next_deadline(), Some(4.5));
}
