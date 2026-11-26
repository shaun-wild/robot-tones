//! JSON text for events, shared by the command line, WebAssembly and C bindings.

use alloc::string::String;
use core::fmt::Write as _;

use crate::listen::Event;
use crate::talk::TalkEvent;
use crate::Voice;

pub(crate) fn string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => write!(out, "\\u{:04x}", c as u32).unwrap(),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn voices(out: &mut String, vs: &[Voice]) {
    out.push('[');
    for (i, v) in vs.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        string(out, v.name());
    }
    out.push(']');
}

impl Event {
    /// Returns the event as one line of JSON, with a `"type"` field.
    ///
    /// # Examples
    ///
    /// ```
    /// use robot_tones::{Control, Event, HeardControl};
    /// let e = Event::Control(HeardControl { kind: Control::Ack, start: 1.5, score: 0.7 });
    /// assert_eq!(e.to_json(), r#"{"type":"control","kind":"ack","start":1.5,"score":0.7}"#);
    /// ```
    pub fn to_json(&self) -> String {
        let mut o = String::new();
        match self {
            Event::Whoop { start, score, speed } => {
                write!(o, r#"{{"type":"whoop","start":{start},"score":{score},"speed":{speed}}}"#).unwrap();
            }
            Event::Message(m) => {
                o.push_str(r#"{"type":"message","text":"#);
                string(&mut o, &m.text);
                write!(
                    o,
                    r#","voice":"{}","length":{},"squashed":{},"fec":{},"speed":{},"bytes_fixed":{},"start":{},"whoop":{}}}"#,
                    m.voice,
                    m.length,
                    m.packing == crate::Packing::Squashed,
                    m.fec,
                    m.speed,
                    m.bytes_fixed,
                    m.start,
                    m.whoop
                )
                .unwrap();
            }
            Event::Failed { start, error } => {
                write!(o, r#"{{"type":"failed","start":{start},"error":"{error}"}}"#).unwrap();
            }
            Event::Control(c) => {
                write!(o, r#"{{"type":"control","kind":"{}","start":{},"score":{}}}"#, c.kind, c.start, c.score)
                    .unwrap();
            }
        }
        o
    }
}

impl TalkEvent {
    /// Returns the event as one line of JSON, with a `"type"` field.
    ///
    /// # Examples
    ///
    /// ```
    /// use robot_tones::talk::TalkEvent;
    /// use robot_tones::Voice;
    /// let e = TalkEvent::SlowingDown { voice: Voice::Air };
    /// assert_eq!(e.to_json(), r#"{"type":"slowing_down","voice":"air"}"#);
    /// ```
    pub fn to_json(&self) -> String {
        let mut o = String::new();
        match self {
            TalkEvent::Sending { voice, attempt } => {
                write!(o, r#"{{"type":"sending","voice":"{voice}","attempt":{attempt}}}"#).unwrap()
            }
            TalkEvent::Waiting { voice } => write!(o, r#"{{"type":"waiting","voice":"{voice}"}}"#).unwrap(),
            TalkEvent::SlowingDown { voice } => write!(o, r#"{{"type":"slowing_down","voice":"{voice}"}}"#).unwrap(),
            TalkEvent::Delivered { voice, tried } => {
                write!(o, r#"{{"type":"delivered","voice":"{voice}","tried":"#).unwrap();
                voices(&mut o, tried);
                o.push('}');
            }
            TalkEvent::Failed { reason, tried } => {
                write!(o, r#"{{"type":"failed","reason":"{reason}","tried":"#).unwrap();
                voices(&mut o, tried);
                o.push('}');
            }
            TalkEvent::Received { text, voice, times } => {
                o.push_str(r#"{"type":"received","text":"#);
                string(&mut o, text);
                write!(o, r#","voice":"{voice}","times":{times}}}"#).unwrap();
            }
            TalkEvent::HeardJunk { error } => write!(o, r#"{{"type":"heard_junk","error":"{error}"}}"#).unwrap(),
        }
        o
    }
}
