//! The voices: how the tones of a message sound.
//!
//! Every voice plays chords: several tones at once, each from its own band
//! of pitches, so one time slot carries several digits. The voices differ in
//! how many tones play at once, how long each slot lasts and how much repair
//! data is sent. The numbers match Python's `fastones.VOICES` and the web
//! page's `codec.js`.

use core::fmt;

use crate::math;

/// One of the robot voices.
///
/// The discriminant is the voice's number in the protocol; it goes into the
/// checksum, so a message read in the wrong voice is rejected.
///
/// # Examples
///
/// ```
/// use robot_tones::Voice;
/// let v = Voice::from_name("air").unwrap();
/// assert_eq!(v, Voice::Air);
/// assert_eq!(v.name(), "air");
/// assert_eq!(Voice::LADDER, [Voice::Flash, Voice::Air, Voice::Calm]);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Voice {
    /// 2 tones at once, 32 choices each, 40 ms slots, 4 repair bytes.
    Sturdy = 0,
    /// 4 tones at once, 16 choices each, 30 ms slots, 4 repair bytes.
    Quick = 1,
    /// 4 short tones at once, 20 ms slots, 2 repair bytes. Fastest useful voice.
    Flash = 2,
    /// 8 tones at once, 8 choices each, 20 ms slots. Fastest, least sturdy.
    Zip = 3,
    /// 3 bell notes at once from a 12-note pentatonic scale.
    Chime = 4,
    /// 2 tones at once from 3 tone sets in turn, 40 ms tones + 20 ms gaps.
    /// Made for real rooms.
    Air = 5,
    /// Like air but twice as slow, with more repair. The last step of the
    /// "say again, slower" ladder.
    Calm = 6,
}

#[derive(Clone, Copy)]
enum Pitches {
    Grid { lo: f64, step: f64 },
    Pentatonic,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BandLayout {
    Woven,
    SideBySide,
}

#[derive(Clone, Copy)]
struct Spec {
    name: &'static str,
    bits: usize,
    chord: usize,
    pitches: Pitches,
    tone: f64,
    gap: f64,
    fec: usize,
    hop: usize,
    layout: BandLayout,
    hpar: usize,
    grows_repair: bool,
    retries_lost_bytes: bool,
    is_bell: bool,
    blurb: &'static str,
}

const GRID_62: Pitches = Pitches::Grid { lo: 1000.0, step: 62.5 };
const GRID_75: Pitches = Pitches::Grid { lo: 1000.0, step: 75.0 };
const GRID_50: Pitches = Pitches::Grid { lo: 1000.0, step: 50.0 };

const CHORDS: Spec = Spec {
    name: "",
    bits: 4,
    chord: 4,
    pitches: GRID_62,
    tone: 0.040,
    gap: 0.005,
    fec: 2,
    hop: 1,
    layout: BandLayout::Woven,
    hpar: 2,
    grows_repair: false,
    retries_lost_bytes: false,
    is_bell: false,
    blurb: "",
};

const ROOM: Spec = Spec {
    bits: 4,
    chord: 2,
    pitches: GRID_50,
    gap: 0.020,
    hop: 3,
    layout: BandLayout::SideBySide,
    hpar: 4,
    grows_repair: true,
    retries_lost_bytes: true,
    ..CHORDS
};

const SPECS: [Spec; 7] = [
    Spec {
        name: "sturdy",
        bits: 5,
        chord: 2,
        tone: 0.040,
        fec: 4,
        blurb: "2 tones at once, 32 choices each, 40 ms slots, 4 repair bytes",
        ..CHORDS
    },
    Spec {
        name: "quick",
        tone: 0.030,
        fec: 4,
        blurb: "4 tones at once, 16 choices each, 30 ms slots, 4 repair bytes",
        ..CHORDS
    },
    Spec {
        name: "flash",
        pitches: GRID_75,
        tone: 0.020,
        gap: 0.004,
        blurb: "4 tones at once, 16 choices each, 20 ms slots, 2 repair bytes",
        ..CHORDS
    },
    Spec {
        name: "zip",
        bits: 3,
        chord: 8,
        pitches: GRID_75,
        tone: 0.020,
        gap: 0.004,
        blurb: "8 tones at once, 8 choices each, 20 ms slots, 2 repair bytes",
        ..CHORDS
    },
    Spec {
        name: "chime",
        bits: 2,
        chord: 3,
        pitches: Pitches::Pentatonic,
        tone: 0.035,
        is_bell: true,
        blurb: "3 bell notes at once from a 12-note pentatonic scale, 40 ms slots",
        ..CHORDS
    },
    Spec {
        name: "air",
        tone: 0.040,
        fec: 8,
        blurb: "2 tones at once from 3 sets in turn, 40 ms tones + 20 ms gaps, 8+ repair bytes",
        ..ROOM
    },
    Spec {
        name: "calm",
        tone: 0.080,
        gap: 0.040,
        fec: 12,
        blurb: "like air but twice as slow (80 ms tones + 40 ms gaps), 12+ repair bytes",
        ..ROOM
    },
];

const PENTATONIC_STEPS: [i32; 5] = [0, 2, 4, 7, 9];

fn note(midi: i32) -> f64 {
    440.0 * math::pow(2.0, f64::from(midi - 69) / 12.0)
}

impl Voice {
    /// Every voice, in protocol order.
    pub const ALL: [Voice; 7] =
        [Voice::Sturdy, Voice::Quick, Voice::Flash, Voice::Zip, Voice::Chime, Voice::Air, Voice::Calm];

    /// The voices the web page speaks and listens for (all but chime).
    pub const WEB: [Voice; 6] = [Voice::Sturdy, Voice::Quick, Voice::Flash, Voice::Zip, Voice::Air, Voice::Calm];

    /// The "say again, slower" ladder: each step is slower and sturdier.
    pub const LADDER: [Voice; 3] = [Voice::Flash, Voice::Air, Voice::Calm];

    fn spec(self) -> &'static Spec {
        &SPECS[self as usize]
    }

    /// Returns the voice's name, as used by Python and the web page.
    pub fn name(self) -> &'static str {
        self.spec().name
    }

    /// Returns a one-line description of how the voice sounds.
    pub fn blurb(self) -> &'static str {
        self.spec().blurb
    }

    /// Returns the voice with this name, if there is one.
    ///
    /// # Examples
    ///
    /// ```
    /// assert_eq!(robot_tones::Voice::from_name("calm"), Some(robot_tones::Voice::Calm));
    /// assert_eq!(robot_tones::Voice::from_name("modem"), None);
    /// ```
    pub fn from_name(name: &str) -> Option<Voice> {
        Voice::ALL.into_iter().find(|v| v.name() == name)
    }

    /// Returns the voice with this protocol number, if there is one.
    pub fn from_index(index: u8) -> Option<Voice> {
        Voice::ALL.get(usize::from(index)).copied()
    }

    /// Returns the protocol number of the voice.
    pub fn index(self) -> u8 {
        self as u8
    }

    /// Returns the voices to try, slowest last, starting from this one.
    ///
    /// # Examples
    ///
    /// ```
    /// use robot_tones::Voice;
    /// assert_eq!(Voice::Air.ladder(), &[Voice::Air, Voice::Calm]);
    /// assert_eq!(Voice::Quick.ladder(), &[Voice::Quick, Voice::Air, Voice::Calm]);
    /// ```
    pub fn ladder(self) -> &'static [Voice] {
        match self {
            Voice::Flash => &Voice::LADDER,
            Voice::Air => &Voice::LADDER[1..],
            Voice::Calm => &Voice::LADDER[2..],
            Voice::Sturdy => &[Voice::Sturdy, Voice::Air, Voice::Calm],
            Voice::Quick => &[Voice::Quick, Voice::Air, Voice::Calm],
            Voice::Zip => &[Voice::Zip, Voice::Air, Voice::Calm],
            Voice::Chime => &[Voice::Chime, Voice::Air, Voice::Calm],
        }
    }

    /// Returns the number of bits each tone carries.
    pub fn bits(self) -> usize {
        self.spec().bits
    }

    /// Returns the number of tones that play at once.
    pub fn chord(self) -> usize {
        self.spec().chord
    }

    /// Returns the number of choices for each tone (2 to the power of [`bits`]).
    ///
    /// [`bits`]: crate::Voice::bits
    pub fn digits(self) -> usize {
        1 << self.spec().bits
    }

    /// Returns the bits carried by one slot (one chord).
    pub fn slot_bits(self) -> usize {
        self.bits() * self.chord()
    }

    /// Returns the seconds of sound in each slot.
    pub fn tone(self) -> f64 {
        self.spec().tone
    }

    /// Returns the seconds of silence after each slot.
    pub fn gap(self) -> f64 {
        self.spec().gap
    }

    /// Returns the seconds from one slot's start to the next.
    pub fn slot(self) -> f64 {
        self.spec().tone + self.spec().gap
    }

    /// Returns the number of tone sets taken in turn, one per slot.
    pub fn hop(self) -> usize {
        self.spec().hop
    }

    /// Returns the number of repair pieces guarding the header.
    pub fn header_parity(self) -> usize {
        self.spec().hpar
    }

    pub(crate) fn base_fec(self) -> usize {
        self.spec().fec
    }

    pub(crate) fn grows_repair(self) -> bool {
        self.spec().grows_repair
    }

    pub(crate) fn retries_lost_bytes(self) -> bool {
        self.spec().retries_lost_bytes
    }

    pub(crate) fn is_bell(self) -> bool {
        self.spec().is_bell
    }

    /// Returns the total number of distinct tones the voice uses.
    pub fn tone_count(self) -> usize {
        self.hop() * self.digits() * self.chord()
    }

    /// Returns the pitch in Hz of tone number `index` (0 to [`tone_count`] - 1).
    ///
    /// [`tone_count`]: crate::Voice::tone_count
    pub fn freq(self, index: usize) -> f64 {
        match self.spec().pitches {
            Pitches::Grid { lo, step } => lo + step * index as f64,
            Pitches::Pentatonic => {
                let octave = (index / PENTATONIC_STEPS.len()) as i32;
                note(84 + 12 * octave + PENTATONIC_STEPS[index % PENTATONIC_STEPS.len()])
            }
        }
    }

    /// Returns which tone plays digit `digit` in band `band` during tone set `set`.
    pub fn tone_index(self, set: usize, digit: usize, band: usize) -> usize {
        let (d, c, h) = (self.digits(), self.chord(), self.hop());
        match self.spec().layout {
            BandLayout::SideBySide => band * d * h + digit * h + set,
            BandLayout::Woven => (digit * c + band) * h + set,
        }
    }
}

impl fmt::Display for Voice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}
