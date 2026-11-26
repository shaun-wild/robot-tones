//! `robot-tones`: send text as beeps from the command line.

#[cfg(feature = "audio")]
mod audio;

use std::fmt::Write as _;
use std::process::ExitCode;
use std::{env, fs};

use robot_tones::wav::{read_wav, write_wav};
use robot_tones::{
    duration, encode, find_controls, Control, Controls, Event, Listener, ListenerConfig, Message, Voice,
};

const USAGE: &str = "robot-tones: send text between robots as beeps

usage:
  robot-tones encode TEXT [-o out.wav] [--voice air] [--rate 48000]
  robot-tones decode FILE... [--json]          print each file's message (or [ack] / [nack])
  robot-tones control ack|nack [-o ack.wav] [--rate 48000]
  robot-tones voices
  robot-tones listen [--voice NAME]            read messages from the microphone (needs --features audio)
  robot-tones talk [--voice flash]             type lines to send them; answers \"got it\" (needs --features audio)
";

struct Args {
    positional: Vec<String>,
    out: Option<String>,
    voice: Option<Voice>,
    rate: u32,
    json: bool,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut a = Args { positional: Vec::new(), out: None, voice: None, rate: 48000, json: false };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().cloned().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "-o" | "--out" => a.out = Some(value(arg)?),
            "--voice" => {
                let name = value(arg)?;
                a.voice =
                    Some(Voice::from_name(&name).ok_or(format!("unknown voice {name:?} (see `robot-tones voices`)"))?);
            }
            "--rate" => {
                let v = value(arg)?;
                a.rate = v.parse().ok().filter(|&r| r >= 8000).ok_or(format!("bad sample rate {v:?}"))?;
            }
            "--json" => a.json = true,
            "-h" | "--help" => return Err(String::new()),
            s if s.starts_with('-') && s.len() > 1 => return Err(format!("unknown option {s}")),
            s => a.positional.push(s.to_string()),
        }
    }
    Ok(a)
}

fn json_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => write!(out, "\\u{:04x}", c as u32).unwrap(),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn cmd_encode(a: &Args) -> Result<(), String> {
    let [text] = a.positional.as_slice() else { return Err("encode needs one TEXT".into()) };
    let voice = a.voice.unwrap_or(Voice::Air);
    let out = a.out.clone().unwrap_or_else(|| "msg.wav".into());
    let x = encode(text, voice, a.rate).map_err(|e| e.to_string())?;
    fs::write(&out, write_wav(&x, a.rate)).map_err(|e| format!("{out}: {e}"))?;
    let secs = duration(text, voice).map_err(|e| e.to_string())?;
    let (_, bytes) = robot_tones::squash::squash(text);
    println!("{out}: {} characters as {} bytes, {secs:.2} s, voice {voice}", text.chars().count(), bytes.len());
    Ok(())
}

fn decode_one(path: &str, json: bool) -> Result<bool, String> {
    let audio = read_wav(&fs::read(path).map_err(|e| format!("{path}: {e}"))?).map_err(|e| format!("{path}: {e}"))?;
    let mut ears = Listener::with_config(audio.sample_rate, ListenerConfig::default().controls(Controls::Ignore));
    let mut events = Vec::new();
    for block in audio.samples.chunks(4096) {
        events.extend(ears.push(block));
    }
    events.extend(ears.flush());
    let heard: Vec<&Message> =
        events.iter().filter_map(|e| if let Event::Message(m) = e { Some(m) } else { None }).collect();
    let failed = events.iter().find_map(|e| if let Event::Failed { error, .. } = e { Some(*error) } else { None });
    if let Some(m) = heard.first() {
        if json {
            println!(
                "{{\"file\":{},\"text\":{},\"voice\":\"{}\",\"length\":{},\"fec\":{},\"bytes_fixed\":{},\"speed\":{:.5},\"start\":{:.4}}}",
                json_str(path), json_str(&m.text), m.voice, m.length, m.fec, m.bytes_fixed, m.speed, m.start
            );
        } else {
            println!("{}", m.text);
        }
        return Ok(true);
    }
    let controls = find_controls(&audio.samples, audio.sample_rate);
    let best = controls.iter().max_by(|a, b| a.score.total_cmp(&b.score));
    match (best, json) {
        (Some(c), true) => {
            println!("{{\"file\":{},\"control\":\"{}\",\"start\":{:.4}}}", json_str(path), c.kind, c.start)
        }
        (Some(c), false) => println!("[{}]", c.kind),
        (None, true) => match failed {
            Some(e) => println!("{{\"file\":{},\"text\":null,\"failed\":\"{e}\"}}", json_str(path)),
            None => println!("{{\"file\":{},\"text\":null}}", json_str(path)),
        },
        (None, false) => eprintln!("{path}: no message found"),
    }
    Ok(best.is_some())
}

fn cmd_decode(a: &Args) -> Result<bool, String> {
    if a.positional.is_empty() {
        return Err("decode needs a FILE".into());
    }
    let mut all = true;
    for path in &a.positional {
        all &= decode_one(path, a.json)?;
    }
    Ok(all)
}

fn cmd_control(a: &Args) -> Result<(), String> {
    let [kind] = a.positional.as_slice() else { return Err("control needs ack or nack".into()) };
    let kind = Control::from_name(kind).ok_or("control needs ack or nack")?;
    let out = a.out.clone().unwrap_or_else(|| format!("{kind}.wav"));
    let x = kind.encode(a.rate);
    fs::write(&out, write_wav(&x, a.rate)).map_err(|e| format!("{out}: {e}"))?;
    println!("{out}: {} ({kind}), {:.2} s", kind.meaning(), kind.duration());
    Ok(())
}

fn cmd_voices() {
    for v in Voice::ALL {
        let secs = duration("Hello, my name is home server.", v).unwrap_or(0.0);
        println!("{:7} {}x{:<3} {:.2} s  {}", v.name(), v.chord(), v.digits(), secs, v.blurb());
    }
}

fn run(args: &[String]) -> Result<bool, String> {
    let Some((cmd, rest)) = args.split_first() else { return Err(String::new()) };
    let a = parse(rest)?;
    match cmd.as_str() {
        "encode" => cmd_encode(&a).map(|_| true),
        "decode" => cmd_decode(&a),
        "control" => cmd_control(&a).map(|_| true),
        "voices" => {
            cmd_voices();
            Ok(true)
        }
        "listen" | "talk" => live(cmd, &a),
        "-h" | "--help" | "help" => Err(String::new()),
        other => Err(format!("unknown command {other:?}")),
    }
}

#[cfg(feature = "audio")]
fn live(cmd: &str, a: &Args) -> Result<bool, String> {
    match cmd {
        "listen" => audio::listen(a.voice),
        _ => audio::talk(a.voice.unwrap_or(Voice::Flash)),
    }
    .map(|_| true)
}

#[cfg(not(feature = "audio"))]
fn live(_: &str, _: &Args) -> Result<bool, String> {
    Err("this build has no audio; rebuild with `cargo build --release --features audio`".into())
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match run(&args) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) if e.is_empty() => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("robot-tones: {e}");
            ExitCode::from(2)
        }
    }
}
