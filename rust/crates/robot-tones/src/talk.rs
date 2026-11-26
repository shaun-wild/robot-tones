//! The Talk handshake: "got it" and "say again, slower".
//!
//! After a robot sends a message, it listens. The other robot answers with
//! "got it" (ack) when the message passed every check, or "say again,
//! slower" (nack) when it heard a start whoop but could not read the
//! message. On "say again, slower" the sender repeats the message one step
//! down the ladder (flash, then air, then calm). On silence it tries once
//! more in the same voice, then gives up. At most 5 tries per message.
//!
//! [`Talk`] is a sans-IO state machine: it never touches a clock, a speaker
//! or a microphone. You feed it the time, what the [`Listener`] heard and
//! when your sound finished playing; it tells you what to play and what
//! happened. [`Station`] wires a [`Talk`] to a [`Listener`] and the encoder,
//! so a platform only has to move samples and call [`Station::tick`].
//!
//! The timings follow the web page that was tested phone to phone: wait
//! 3.5 s for an answer, answer 0.8 s after a message ends, and ignore the
//! microphone while playing and for 0.3 s after (each phone hears its own
//! beeps, since echo cancelling mangles them).
//!
//! [`Talk`]: crate::talk::Talk
//! [`Station`]: crate::talk::Station
//! [`Station::tick`]: crate::talk::Station::tick
//! [`Listener`]: crate::Listener

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use crate::frame::{frame_bits, TooLong};
use crate::listen::{Event, Listener, ListenerConfig, ReadError};
use crate::sound::{encode, Control};
use crate::Voice;

/// Timings and limits for a [`Talk`].
///
/// [`Talk`]: crate::talk::Talk
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TalkConfig {
    /// The first voice to send in.
    pub first_voice: Voice,
    /// Seconds to wait for an answer after a message finishes playing.
    pub wait: f64,
    /// Seconds to wait before answering, so the sender stops hearing itself.
    pub reply_delay: f64,
    /// Seconds of room echo to ignore after our own sound ends.
    pub tail: f64,
    /// Extra seconds to ignore for the speaker and microphone delay.
    pub latency: f64,
    /// Most tries for one message.
    pub max_sends: u32,
    /// Seconds to pause after "say again, slower" before repeating.
    pub retry_pause: f64,
    /// The same text heard again within this many seconds counts as a repeat.
    pub repeat_window: f64,
    /// Seconds between two "say again, slower" answers, at least.
    pub nack_spacing: f64,
}

impl Default for TalkConfig {
    fn default() -> Self {
        TalkConfig {
            first_voice: Voice::Air,
            wait: 3.5,
            reply_delay: 0.8,
            tail: 0.3,
            latency: 0.1,
            max_sends: 5,
            retry_pause: 0.3,
            repeat_window: 20.0,
            nack_spacing: 1.5,
        }
    }
}

/// A sound for the host to play.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sound {
    /// A message in a voice.
    Message {
        /// The text.
        text: String,
        /// The voice.
        voice: Voice,
    },
    /// A "got it" or "say again, slower" signal.
    Control(Control),
}

impl Sound {
    /// Returns the sound as samples at sample rate `fs`.
    ///
    /// # Errors
    ///
    /// Returns [`TooLong`] if a message squashes to more than 4095 bytes.
    ///
    /// [`TooLong`]: crate::frame::TooLong
    pub fn render(&self, fs: u32) -> Result<Vec<f32>, TooLong> {
        match self {
            Sound::Message { text, voice } => encode(text, *voice, fs),
            Sound::Control(c) => Ok(c.encode(fs)),
        }
    }
}

/// Why a message was not delivered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendFailure {
    /// Nothing came back, twice in a row, or the tries ran out.
    NoAnswer,
    /// The other robot still asked to say it again after the last try.
    StillAskedToRepeat,
}

impl fmt::Display for SendFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SendFailure::NoAnswer => "no answer",
            SendFailure::StillAskedToRepeat => "still asked to say it again",
        })
    }
}

/// Something that happened in the conversation.
#[derive(Debug, Clone, PartialEq)]
pub enum TalkEvent {
    /// A try of our message started playing.
    Sending {
        /// The voice of this try.
        voice: Voice,
        /// Which try this is, from 1.
        attempt: u32,
    },
    /// Our message finished playing; waiting for "got it".
    Waiting {
        /// The voice it was sent in.
        voice: Voice,
    },
    /// The other robot asked to say it again; the next try uses `voice`.
    SlowingDown {
        /// The voice of the next try.
        voice: Voice,
    },
    /// The other robot said "got it".
    Delivered {
        /// The voice that got through.
        voice: Voice,
        /// Every voice tried, in order.
        tried: Vec<Voice>,
    },
    /// The message was not delivered.
    Failed {
        /// Why.
        reason: SendFailure,
        /// Every voice tried, in order.
        tried: Vec<Voice>,
    },
    /// A message arrived; we answer "got it".
    Received {
        /// The text.
        text: String,
        /// The voice it came in.
        voice: Voice,
        /// How many times this text has arrived in a row (above 1 when our "got it" was lost).
        times: u32,
    },
    /// A start whoop was heard but its message could not be read; we answer "say again, slower".
    HeardJunk {
        /// Why it could not be read.
        error: ReadError,
    },
}

/// What a [`Talk`] wants the host to do or know.
///
/// [`Talk`]: crate::talk::Talk
#[derive(Debug, Clone, PartialEq)]
pub enum Output {
    /// Play this sound now, then call [`Talk::played`] when it ends.
    ///
    /// [`Talk::played`]: crate::talk::Talk::played
    Play(Sound),
    /// Something happened.
    Event(TalkEvent),
}

/// Says that a message is already being sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendError {
    /// Wait for the current message to be delivered or fail first.
    Busy,
    /// The text squashes to more than 4095 bytes.
    TooLong(TooLong),
}

impl fmt::Display for SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SendError::Busy => f.write_str("already sending a message"),
            SendError::TooLong(e) => e.fmt(f),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum OutState {
    Sending,
    Waiting { until: f64 },
    Retrying { at: f64 },
}

struct Outgoing {
    text: String,
    ladder: &'static [Voice],
    step: usize,
    sends: u32,
    silent: u32,
    state: OutState,
    tried: Vec<Voice>,
}

impl Outgoing {
    fn voice(&self) -> Voice {
        self.ladder[self.step]
    }
}

struct LastIn {
    text: String,
    at: f64,
    count: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Playing {
    Nothing,
    OurMessage,
    Other,
}

/// The handshake as a state machine, with no clock and no audio.
///
/// Times are seconds on any clock that only goes forward.
///
/// # Examples
///
/// ```
/// use robot_tones::talk::{Output, Sound, Talk, TalkConfig, TalkEvent};
/// use robot_tones::{Control, Event, HeardControl, Voice};
///
/// let mut talk = Talk::new(TalkConfig { first_voice: Voice::Flash, ..TalkConfig::default() });
/// talk.send(0.0, "Hello robot").unwrap();
/// let mut outputs: Vec<Output> = std::iter::from_fn(|| talk.poll()).collect();
/// assert!(outputs.contains(&Output::Play(Sound::Message { text: "Hello robot".into(), voice: Voice::Flash })));
///
/// talk.played(0.5);
/// let nack = HeardControl { kind: Control::Nack, start: 0.0, score: 0.5 };
/// talk.heard(1.5, &Event::Control(nack));
/// talk.tick(1.9);
/// outputs = std::iter::from_fn(|| talk.poll()).collect();
/// assert!(outputs.contains(&Output::Event(TalkEvent::SlowingDown { voice: Voice::Air })));
/// assert!(outputs.contains(&Output::Play(Sound::Message { text: "Hello robot".into(), voice: Voice::Air })));
/// ```
pub struct Talk {
    config: TalkConfig,
    out: Option<Outgoing>,
    last_in: Option<LastIn>,
    last_nack: f64,
    replies: Vec<(f64, Control)>,
    to_play: VecDeque<(Sound, Playing)>,
    playing: Playing,
    mute_until: f64,
    outputs: VecDeque<Output>,
}

impl Talk {
    /// Creates a conversation with the given timings.
    pub fn new(config: TalkConfig) -> Self {
        Talk {
            config,
            out: None,
            last_in: None,
            last_nack: f64::NEG_INFINITY,
            replies: Vec::new(),
            to_play: VecDeque::new(),
            playing: Playing::Nothing,
            mute_until: f64::NEG_INFINITY,
            outputs: VecDeque::new(),
        }
    }

    /// Returns the settings.
    pub fn config(&self) -> &TalkConfig {
        &self.config
    }

    /// Returns whether a message is being sent and not yet delivered or failed.
    pub fn is_sending(&self) -> bool {
        self.out.is_some()
    }

    /// Returns whether the microphone should be ignored now (while playing and just after).
    pub fn is_deaf(&self, now: f64) -> bool {
        self.playing != Playing::Nothing || now < self.mute_until
    }

    /// Starts sending a message.
    ///
    /// # Errors
    ///
    /// Returns [`SendError::Busy`] if a message is still being sent, or
    /// [`SendError::TooLong`] if the text is too long.
    ///
    /// [`SendError::Busy`]: crate::talk::SendError::Busy
    /// [`SendError::TooLong`]: crate::talk::SendError::TooLong
    pub fn send(&mut self, now: f64, text: &str) -> Result<(), SendError> {
        if self.out.is_some() {
            return Err(SendError::Busy);
        }
        frame_bits(text, self.config.first_voice).map_err(SendError::TooLong)?;
        self.out = Some(Outgoing {
            text: String::from(text),
            ladder: self.config.first_voice.ladder(),
            step: 0,
            sends: 0,
            silent: 0,
            state: OutState::Sending,
            tried: Vec::new(),
        });
        self.attempt();
        self.tick(now);
        Ok(())
    }

    /// Tells the conversation that the sound it asked for has finished playing.
    pub fn played(&mut self, now: f64) {
        let was = core::mem::replace(&mut self.playing, Playing::Nothing);
        if was == Playing::Nothing {
            return;
        }
        self.mute_until = self.mute_until.max(now + self.config.tail + self.config.latency);
        if was == Playing::OurMessage {
            if let Some(o) = self.out.as_mut() {
                if o.state == OutState::Sending {
                    o.state = OutState::Waiting { until: now + self.config.wait };
                    let voice = o.voice();
                    self.outputs.push_back(Output::Event(TalkEvent::Waiting { voice }));
                }
            }
        }
        self.tick(now);
    }

    /// Tells the conversation what the listener heard.
    ///
    /// Anything heard while [`is_deaf`] is ignored.
    ///
    /// [`is_deaf`]: crate::talk::Talk::is_deaf
    pub fn heard(&mut self, now: f64, event: &Event) {
        if self.is_deaf(now) {
            return;
        }
        match event {
            Event::Message(m) => self.heard_message(now, &m.text, m.voice),
            Event::Failed { error, .. } => self.heard_junk(now, *error),
            Event::Control(c) => self.heard_control(now, c.kind),
            Event::Whoop { .. } => {}
        }
        self.tick(now);
    }

    /// Lets timers run: answers that are due, retries, and giving up on silence.
    pub fn tick(&mut self, now: f64) {
        let mut due: Vec<Control> = Vec::new();
        self.replies.retain(|&(at, kind)| {
            if at <= now {
                due.push(kind);
            }
            at > now
        });
        for kind in due {
            self.to_play.push_back((Sound::Control(kind), Playing::Other));
        }
        if let Some(o) = self.out.as_ref() {
            match o.state {
                OutState::Retrying { at } if now >= at => self.attempt(),
                OutState::Waiting { until } if now >= until => self.no_answer(),
                _ => {}
            }
        }
        if self.playing == Playing::Nothing {
            if let Some((sound, kind)) = self.to_play.pop_front() {
                self.playing = kind;
                self.outputs.push_back(Output::Play(sound));
            }
        }
    }

    /// Returns the next thing to do or know, if any.
    pub fn poll(&mut self) -> Option<Output> {
        self.outputs.pop_front()
    }

    /// Returns the earliest time a timer is due, so a host can sleep until then.
    pub fn next_deadline(&self) -> Option<f64> {
        let mut t = self.replies.iter().map(|r| r.0).fold(f64::INFINITY, f64::min);
        if let Some(o) = self.out.as_ref() {
            match o.state {
                OutState::Retrying { at } => t = t.min(at),
                OutState::Waiting { until } => t = t.min(until),
                OutState::Sending => {}
            }
        }
        if t.is_finite() {
            Some(t)
        } else {
            None
        }
    }

    fn attempt(&mut self) {
        let Some(o) = self.out.as_mut() else { return };
        let voice = o.voice();
        o.sends += 1;
        o.state = OutState::Sending;
        o.tried.push(voice);
        let attempt = o.sends;
        let text = o.text.clone();
        self.outputs.push_back(Output::Event(TalkEvent::Sending { voice, attempt }));
        self.to_play.push_back((Sound::Message { text, voice }, Playing::OurMessage));
    }

    fn finish(&mut self, event: impl FnOnce(Vec<Voice>, Voice) -> TalkEvent) {
        let Some(o) = self.out.take() else { return };
        let voice = o.voice();
        self.outputs.push_back(Output::Event(event(o.tried, voice)));
    }

    fn no_answer(&mut self) {
        let Some(o) = self.out.as_ref() else { return };
        if o.silent >= 1 || o.sends >= self.config.max_sends {
            self.finish(|tried, _| TalkEvent::Failed { reason: SendFailure::NoAnswer, tried });
            return;
        }
        if let Some(o) = self.out.as_mut() {
            o.silent += 1;
        }
        self.attempt();
    }

    fn heard_control(&mut self, now: f64, kind: Control) {
        let Some(o) = self.out.as_ref() else { return };
        if !matches!(o.state, OutState::Waiting { .. }) {
            return;
        }
        let out_of_tries = o.sends >= self.config.max_sends;
        match kind {
            Control::Ack => self.finish(|tried, voice| TalkEvent::Delivered { voice, tried }),
            Control::Nack if out_of_tries => {
                self.finish(|tried, _| TalkEvent::Failed { reason: SendFailure::StillAskedToRepeat, tried });
            }
            Control::Nack => {
                let Some(o) = self.out.as_mut() else { return };
                o.step = (o.step + 1).min(o.ladder.len() - 1);
                o.state = OutState::Retrying { at: now + self.config.retry_pause };
                let voice = o.voice();
                self.outputs.push_back(Output::Event(TalkEvent::SlowingDown { voice }));
            }
        }
    }

    fn heard_message(&mut self, now: f64, text: &str, voice: Voice) {
        let times = match self.last_in.as_mut() {
            Some(last) if last.text == text && now - last.at < self.config.repeat_window => {
                last.at = now;
                last.count += 1;
                last.count
            }
            _ => {
                self.last_in = Some(LastIn { text: String::from(text), at: now, count: 1 });
                1
            }
        };
        self.outputs.push_back(Output::Event(TalkEvent::Received { text: String::from(text), voice, times }));
        self.replies.push((now + self.config.reply_delay, Control::Ack));
    }

    fn heard_junk(&mut self, now: f64, error: ReadError) {
        if self.out.is_some() || now - self.last_nack < self.config.nack_spacing {
            return;
        }
        self.last_nack = now;
        self.outputs.push_back(Output::Event(TalkEvent::HeardJunk { error }));
        self.replies.push((now + self.config.reply_delay, Control::Nack));
    }
}

/// What a [`Station`] wants the host to do or know.
///
/// [`Station`]: crate::talk::Station
#[derive(Debug, Clone, PartialEq)]
pub enum StationOutput {
    /// Play these samples now, then call [`Station::played`] when they end.
    ///
    /// [`Station::played`]: crate::talk::Station::played
    Play(Vec<f32>),
    /// Something happened.
    Event(TalkEvent),
}

/// A [`Talk`] wired to a [`Listener`] and the encoder: a whole robot's ears and mouth.
///
/// Feed it microphone blocks with [`push_audio`], call [`tick`] now and then,
/// play what [`poll`] hands out and call [`played`] when it ends. While the
/// robot is playing (and for a short echo tail) the microphone is replaced
/// with silence, so it never reads its own beeps.
///
/// # Examples
///
/// ```
/// use robot_tones::talk::{Station, StationOutput, TalkConfig, TalkEvent};
///
/// let fs = 48000;
/// let mut alice = Station::new(fs, TalkConfig::default());
/// let mut bob = Station::new(fs, TalkConfig::default());
/// alice.send(0.0, "ok").unwrap();
/// let Some(StationOutput::Play(sound)) = std::iter::from_fn(|| alice.poll()).find(|o| matches!(o, StationOutput::Play(_))) else {
///     panic!("alice should beep");
/// };
/// let mut now = 0.0;
/// for block in sound.chunks(4800) {
///     now += block.len() as f64 / fs as f64;
///     bob.push_audio(now, block);
/// }
/// bob.push_audio(now + 0.5, &vec![0.0; 24000]);
/// let got: Vec<_> = std::iter::from_fn(|| bob.poll()).collect();
/// assert!(got.iter().any(|o| matches!(o, StationOutput::Event(TalkEvent::Received { text, .. }) if text == "ok")));
/// ```
///
/// [`Talk`]: crate::talk::Talk
/// [`Listener`]: crate::Listener
/// [`push_audio`]: crate::talk::Station::push_audio
/// [`tick`]: crate::talk::Station::tick
/// [`poll`]: crate::talk::Station::poll
/// [`played`]: crate::talk::Station::played
pub struct Station {
    fs: u32,
    talk: Talk,
    listener: Listener,
    silence: Vec<f32>,
}

impl Station {
    /// Creates a station for sound at `fs` samples per second, listening for every web voice.
    pub fn new(fs: u32, config: TalkConfig) -> Self {
        Station::with_listener(fs, config, ListenerConfig::default().voices(&Voice::WEB))
    }

    /// Creates a station with custom listener settings.
    pub fn with_listener(fs: u32, config: TalkConfig, listener: ListenerConfig) -> Self {
        Station { fs, talk: Talk::new(config), listener: Listener::with_config(fs, listener), silence: Vec::new() }
    }

    /// Returns the conversation state machine.
    pub fn talk(&self) -> &Talk {
        &self.talk
    }

    /// Returns the sample rate.
    pub fn sample_rate(&self) -> u32 {
        self.fs
    }

    /// Starts sending a message.
    ///
    /// # Errors
    ///
    /// Returns [`SendError`] if a message is still being sent or the text is too long.
    ///
    /// [`SendError`]: crate::talk::SendError
    pub fn send(&mut self, now: f64, text: &str) -> Result<(), SendError> {
        self.talk.send(now, text)
    }

    /// Feeds microphone samples in; `now` is the time at the end of the block.
    pub fn push_audio(&mut self, now: f64, samples: &[f32]) {
        let events = if self.talk.is_deaf(now) {
            self.silence.clear();
            self.silence.resize(samples.len(), 0.0);
            self.listener.push(&self.silence)
        } else {
            self.listener.push(samples)
        };
        for e in &events {
            self.talk.heard(now, e);
        }
        self.talk.tick(now);
    }

    /// Lets timers run.
    pub fn tick(&mut self, now: f64) {
        self.talk.tick(now);
    }

    /// Tells the station the sound it handed out has finished playing.
    pub fn played(&mut self, now: f64) {
        self.talk.played(now);
    }

    /// Returns the next thing to do or know, if any.
    pub fn poll(&mut self) -> Option<StationOutput> {
        let out = self.talk.poll()?;
        Some(match out {
            Output::Event(e) => StationOutput::Event(e),
            Output::Play(sound) => StationOutput::Play(sound.render(self.fs).expect("send() checked the length")),
        })
    }
}
