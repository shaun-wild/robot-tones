//! Live microphone and speaker, through `cpal` (the default audio devices).

use std::collections::VecDeque;
use std::io::BufRead;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, SizedSample, Stream, StreamConfig};
use robot_tones::talk::{Station, StationOutput, TalkConfig, TalkEvent};
use robot_tones::{Event, Listener, ListenerConfig, Voice};

type Queue = Arc<Mutex<VecDeque<f32>>>;

fn to_f32<T: SizedSample>(s: T) -> f32
where
    f32: cpal::FromSample<T>,
{
    <f32 as cpal::FromSample<T>>::from_sample_(s)
}

fn input_stream<T>(device: &cpal::Device, config: &StreamConfig, tx: mpsc::Sender<Vec<f32>>) -> Result<Stream, String>
where
    T: SizedSample + Send + 'static,
    f32: cpal::FromSample<T>,
{
    let channels = usize::from(config.channels);
    device
        .build_input_stream(
            config,
            move |data: &[T], _: &cpal::InputCallbackInfo| {
                let mono = data.chunks(channels).map(|f| f.iter().map(|&s| to_f32(s)).sum::<f32>() / channels as f32);
                let _ = tx.send(mono.collect());
            },
            |e| eprintln!("microphone error: {e}"),
            None,
        )
        .map_err(|e| format!("could not open the microphone: {e}"))
}

fn open_mic(rate: Option<u32>) -> Result<(Stream, u32, Receiver<Vec<f32>>), String> {
    let device = cpal::default_host().default_input_device().ok_or("no microphone found")?;
    let supported = device.default_input_config().map_err(|e| format!("microphone: {e}"))?;
    let mut config: StreamConfig = supported.config();
    if let Some(rate) = rate {
        config.sample_rate = cpal::SampleRate(rate);
    }
    let (tx, rx) = mpsc::channel();
    let stream = match supported.sample_format() {
        SampleFormat::F32 => input_stream::<f32>(&device, &config, tx),
        SampleFormat::I16 => input_stream::<i16>(&device, &config, tx),
        SampleFormat::U16 => input_stream::<u16>(&device, &config, tx),
        other => Err(format!("microphone sample format {other} not supported")),
    }?;
    stream.play().map_err(|e| format!("microphone: {e}"))?;
    Ok((stream, config.sample_rate.0, rx))
}

fn output_stream<T>(device: &cpal::Device, config: &StreamConfig, queue: Queue) -> Result<Stream, String>
where
    T: SizedSample + cpal::FromSample<f32> + Send + 'static,
{
    let channels = usize::from(config.channels);
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                let mut q = queue.lock().unwrap();
                for frame in data.chunks_mut(channels) {
                    let s = T::from_sample(q.pop_front().unwrap_or(0.0));
                    frame.iter_mut().for_each(|o| *o = s);
                }
            },
            |e| eprintln!("speaker error: {e}"),
            None,
        )
        .map_err(|e| format!("could not open the speaker: {e}"))
}

fn open_speaker(rate: u32) -> Result<(Stream, Queue), String> {
    let device = cpal::default_host().default_output_device().ok_or("no speaker found")?;
    let supported = device.default_output_config().map_err(|e| format!("speaker: {e}"))?;
    let mut config: StreamConfig = supported.config();
    config.sample_rate = cpal::SampleRate(rate);
    let queue: Queue = Arc::new(Mutex::new(VecDeque::new()));
    let stream = match supported.sample_format() {
        SampleFormat::F32 => output_stream::<f32>(&device, &config, queue.clone()),
        SampleFormat::I16 => output_stream::<i16>(&device, &config, queue.clone()),
        SampleFormat::U16 => output_stream::<u16>(&device, &config, queue.clone()),
        other => Err(format!("speaker sample format {other} not supported")),
    }?;
    stream.play().map_err(|e| format!("speaker: {e}"))?;
    Ok((stream, queue))
}

/// Prints every message and control signal the microphone hears.
pub fn listen(voice: Option<Voice>) -> Result<(), String> {
    let (_stream, fs, rx) = open_mic(None)?;
    let mut config = ListenerConfig::default();
    if let Some(v) = voice {
        config = config.voices(&[v]);
    }
    let mut listener = Listener::with_config(fs, config);
    eprintln!("listening at {fs} Hz, press Ctrl-C to stop");
    for block in rx {
        for event in listener.push(&block) {
            match event {
                Event::Message(m) => println!("{}  ({}, {} bytes, fixed {})", m.text, m.voice, m.length, m.bytes_fixed),
                Event::Control(c) => println!("[{}] {}", c.kind, c.kind.meaning()),
                Event::Failed { error, .. } => eprintln!("heard a start but could not read it: {error}"),
                Event::Whoop { .. } => {}
            }
        }
    }
    Ok(())
}

fn describe(e: &TalkEvent) -> String {
    match e {
        TalkEvent::Sending { voice, attempt } => format!("> sending in {voice} (try {attempt})"),
        TalkEvent::Waiting { voice } => format!("> sent in {voice}, waiting for \"got it\""),
        TalkEvent::SlowingDown { voice } => format!("> asked to slow down, next: {voice}"),
        TalkEvent::Delivered { voice, tried } => format!("> delivered in {voice} (tried {})", names(tried)),
        TalkEvent::Failed { reason, tried } => format!("> failed: {reason} (tried {})", names(tried)),
        TalkEvent::Received { text, voice, times } => {
            format!("< {text}  ({voice}{})", if *times > 1 { format!(", heard {times} times") } else { String::new() })
        }
        TalkEvent::HeardJunk { error } => {
            format!("< (heard a start but could not read it: {error}), asking to say it again")
        }
    }
}

fn names(v: &[Voice]) -> String {
    v.iter().map(|v| v.name()).collect::<Vec<_>>().join(" -> ")
}

/// Chats over the default microphone and speaker: type a line to send it.
pub fn talk(first_voice: Voice) -> Result<(), String> {
    let (_mic, fs, rx) = open_mic(None)?;
    let (_speaker, queue) = open_speaker(fs)?;
    let (line_tx, line_rx) = mpsc::channel::<String>();
    thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if line_tx.send(line).is_err() {
                break;
            }
        }
    });
    let mut station = Station::new(fs, TalkConfig { first_voice, ..TalkConfig::default() });
    let t0 = Instant::now();
    let mut playing = false;
    eprintln!("talking at {fs} Hz, first voice {first_voice}; type a line and press Enter");
    loop {
        let now = t0.elapsed().as_secs_f64();
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(block) => station.push_audio(now, &block),
            Err(RecvTimeoutError::Timeout) => station.tick(now),
            Err(RecvTimeoutError::Disconnected) => return Err("microphone stopped".into()),
        }
        while let Ok(line) = line_rx.try_recv() {
            let line = line.trim();
            if !line.is_empty() {
                if let Err(e) = station.send(now, line) {
                    eprintln!("! {e}");
                }
            }
        }
        if playing && queue.lock().unwrap().is_empty() {
            playing = false;
            station.played(t0.elapsed().as_secs_f64());
        }
        while let Some(out) = station.poll() {
            match out {
                StationOutput::Play(samples) => {
                    queue.lock().unwrap().extend(samples);
                    playing = true;
                }
                StationOutput::Event(e) => println!("{}", describe(&e)),
            }
        }
    }
}
