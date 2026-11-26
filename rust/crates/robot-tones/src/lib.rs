//! Robot tones: send short text between robots as beeps through a speaker and a microphone.
//!
//! Text is squashed (common words become short codes), framed with a
//! checksum and Reed-Solomon repair bytes, scrambled, and played as chords
//! of tones. A listener finds the start whoop, works out the voice and the
//! playback speed by itself, reads the tones back, repairs and checks them.
//! Two short signals, "got it" and "say again, slower", let robots confirm
//! they were heard and step down to slower, sturdier voices.
//!
//! Everything is byte-for-byte compatible with the Python reference
//! (`fastones.py`, `squash.py`) and the web page (`codec.js`): the same text
//! gives the same bits, and the samples agree to well within one 16-bit step.
//!
//! The crate is `#![no_std]` and only needs `alloc`, so the same code runs on
//! microcontrollers, phones, servers and the web.
//!
//! # Examples
//!
//! Encode a message and read it back:
//!
//! ```
//! use robot_tones::{decode_samples, encode, Voice};
//!
//! let fs = 48000;
//! let samples = encode("Robot 7 to base: battery 82%, all good.", Voice::Air, fs).unwrap();
//! let heard = decode_samples(&samples, fs, &[]);
//! assert_eq!(heard[0].text, "Robot 7 to base: battery 82%, all good.");
//! assert_eq!(heard[0].voice, Voice::Air);
//! ```
//!
//! Listen to a live stream, block by block:
//!
//! ```
//! use robot_tones::{encode, Control, Event, Listener, Voice};
//!
//! let fs = 44100;
//! let mut sound = encode("ok", Voice::Flash, fs).unwrap();
//! sound.extend(Control::Ack.encode(fs));
//! let mut listener = Listener::new(fs);
//! let mut events = Vec::new();
//! for block in sound.chunks(512) {
//!     events.extend(listener.push(block));
//! }
//! events.extend(listener.flush());
//! assert!(events.iter().any(|e| matches!(e, Event::Message(m) if m.text == "ok")));
//! assert!(events.iter().any(|e| matches!(e, Event::Control(c) if c.kind == Control::Ack)));
//! ```
//!
//! For the "got it" / "say again, slower" handshake, see [`talk`].

#![no_std]
#![warn(missing_docs)]

extern crate alloc;

pub mod check;
mod fft;
pub mod frame;
mod json;
pub mod listen;
mod math;
pub mod rs;
pub mod sound;
pub mod squash;
pub mod talk;
mod voice;
pub mod wav;

#[allow(missing_docs, clippy::all)]
mod tables {
    include!(concat!(env!("OUT_DIR"), "/tables.rs"));
}

pub use frame::{frame_bits, FrameBits, TooLong, MAX_LEN};
pub use listen::{
    decode_samples, find_controls, Controls, Event, HeardControl, Listener, ListenerConfig, Message, ReadError,
};
pub use sound::{duration, encode, encode_bits, Control};
pub use squash::Packing;
pub use voice::Voice;
