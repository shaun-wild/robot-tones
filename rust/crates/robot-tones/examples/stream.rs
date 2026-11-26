//! Feeds a live-style stream to the listener, block by block, as a microphone callback would.
//!
//!     cargo run --example stream

use robot_tones::{encode, Control, Event, Listener, Voice};

fn main() {
    let fs = 44100;
    let mut stream = vec![0.0f32; fs as usize / 2];
    stream.extend(encode("Kitchen lights off", Voice::Flash, fs).unwrap());
    stream.extend(Control::Ack.encode(fs));
    stream.extend(vec![0.0f32; fs as usize / 2]);
    stream.extend(encode("Door locked, 21 degrees.", Voice::Calm, fs).unwrap());
    stream.extend(vec![0.0f32; fs as usize]);

    let mut ears = Listener::new(fs);
    for block in stream.chunks(512) {
        for event in ears.push(block) {
            match event {
                Event::Whoop { start, .. } => println!("{start:6.2} s  start whoop..."),
                Event::Message(m) => println!("{:6.2} s  message in {}: {:?}", m.start, m.voice, m.text),
                Event::Control(c) => println!("{:6.2} s  {} ({})", c.start, c.kind, c.kind.meaning()),
                Event::Failed { start, error } => println!("{start:6.2} s  could not read: {error}"),
            }
        }
    }
}
