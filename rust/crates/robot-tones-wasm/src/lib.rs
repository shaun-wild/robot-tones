//! WebAssembly bindings for robot tones, for web pages.
//!
//! Build with `wasm-pack build --target web` or `cargo build --target
//! wasm32-unknown-unknown --release` plus `wasm-bindgen --target web`. Events
//! come back as JSON text (one array per call), so no extra JavaScript glue
//! is needed beyond `JSON.parse`.
//!
//! ```js
//! import init, { encode, Listener } from "./robot_tones_wasm.js";
//! await init();
//! const samples = encode("Hello robot", "air", 48000);      // Float32Array
//! const ears = new Listener(48000, "");                      // "" = every voice
//! for (const e of JSON.parse(ears.push(samples))) console.log(e);
//! ```

use robot_tones::talk::{Station as CoreStation, StationOutput, TalkConfig};
use robot_tones::{Control, Event, Listener as CoreListener, ListenerConfig, Voice};
use wasm_bindgen::prelude::*;

fn voice(name: &str) -> Result<Voice, JsError> {
    Voice::from_name(name).ok_or_else(|| JsError::new(&format!("unknown voice {name:?}")))
}

fn events_json(events: &[Event]) -> String {
    let parts: Vec<String> = events.iter().map(Event::to_json).collect();
    format!("[{}]", parts.join(","))
}

/// Returns `text` as samples at `fs` Hz in the named voice.
///
/// # Errors
///
/// Fails for an unknown voice or a text that squashes to more than 4095 bytes.
#[wasm_bindgen]
pub fn encode(text: &str, voice_name: &str, fs: u32) -> Result<Vec<f32>, JsError> {
    robot_tones::encode(text, voice(voice_name)?, fs).map_err(|e| JsError::new(&e.to_string()))
}

/// Returns "ack" ("got it") or "nack" ("say again, slower") as samples at `fs` Hz.
///
/// # Errors
///
/// Fails if `kind` is not "ack" or "nack".
#[wasm_bindgen(js_name = encodeControl)]
pub fn encode_control(kind: &str, fs: u32) -> Result<Vec<f32>, JsError> {
    let kind = Control::from_name(kind).ok_or_else(|| JsError::new("kind must be ack or nack"))?;
    Ok(kind.encode(fs))
}

/// Returns the length in seconds of `text` in the named voice.
///
/// # Errors
///
/// Fails for an unknown voice or a text that is too long.
#[wasm_bindgen]
pub fn duration(text: &str, voice_name: &str) -> Result<f64, JsError> {
    robot_tones::duration(text, voice(voice_name)?).map_err(|e| JsError::new(&e.to_string()))
}

/// Returns every message in a whole recording as a JSON array of message events.
#[wasm_bindgen(js_name = decodeSamples)]
pub fn decode_samples(samples: &[f32], fs: u32) -> String {
    let messages: Vec<Event> = robot_tones::decode_samples(samples, fs, &[]).into_iter().map(Event::Message).collect();
    events_json(&messages)
}

/// The streaming listener.
#[wasm_bindgen]
pub struct Listener(CoreListener);

#[wasm_bindgen]
impl Listener {
    /// Creates a listener for `fs` Hz; `voices` is a comma-separated list, or "" for every voice.
    ///
    /// # Errors
    ///
    /// Fails if a voice name is unknown.
    #[wasm_bindgen(constructor)]
    pub fn new(fs: u32, voices: &str) -> Result<Listener, JsError> {
        let mut config = ListenerConfig::default();
        if !voices.trim().is_empty() {
            let list = voices.split(',').map(|v| voice(v.trim())).collect::<Result<Vec<_>, _>>()?;
            config = config.voices(&list);
        }
        Ok(Listener(CoreListener::with_config(fs, config)))
    }

    /// Feeds samples in; returns what was heard as a JSON array of events.
    pub fn push(&mut self, samples: &[f32]) -> String {
        events_json(&self.0.push(samples))
    }

    /// Ends the recording; returns the last events as a JSON array.
    pub fn flush(&mut self) -> String {
        events_json(&self.0.flush())
    }
}

/// A robot's ears and mouth with the "got it" / "say again, slower" handshake.
///
/// Call `poll()` until it returns `undefined`. A `{"type":"play"}` output
/// means: play `sound()` now, then call `played(now)` when it ends.
#[wasm_bindgen]
pub struct Station {
    inner: CoreStation,
    sound: Vec<f32>,
}

#[wasm_bindgen]
impl Station {
    /// Creates a station for `fs` Hz that sends in `first_voice` first.
    ///
    /// # Errors
    ///
    /// Fails if the voice is unknown.
    #[wasm_bindgen(constructor)]
    pub fn new(fs: u32, first_voice: &str) -> Result<Station, JsError> {
        let config = TalkConfig { first_voice: voice(first_voice)?, ..TalkConfig::default() };
        Ok(Station { inner: CoreStation::new(fs, config), sound: Vec::new() })
    }

    /// Starts sending `text`; `now` is seconds on any steady clock.
    ///
    /// # Errors
    ///
    /// Fails if a message is still being sent or the text is too long.
    pub fn send(&mut self, now: f64, text: &str) -> Result<(), JsError> {
        self.inner.send(now, text).map_err(|e| JsError::new(&e.to_string()))
    }

    /// Feeds microphone samples in; `now` is the time at the end of the block.
    #[wasm_bindgen(js_name = pushAudio)]
    pub fn push_audio(&mut self, now: f64, samples: &[f32]) {
        self.inner.push_audio(now, samples);
    }

    /// Lets timers run.
    pub fn tick(&mut self, now: f64) {
        self.inner.tick(now);
    }

    /// Says the last sound finished playing.
    pub fn played(&mut self, now: f64) {
        self.inner.played(now);
    }

    /// Returns the next output as JSON, or `undefined` when there is none.
    pub fn poll(&mut self) -> Option<String> {
        Some(match self.inner.poll()? {
            StationOutput::Play(samples) => {
                self.sound = samples;
                String::from(r#"{"type":"play"}"#)
            }
            StationOutput::Event(e) => e.to_json(),
        })
    }

    /// Returns the samples of the last `play` output.
    pub fn sound(&self) -> Vec<f32> {
        self.sound.clone()
    }
}
