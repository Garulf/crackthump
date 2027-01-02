//! Adds up the arriving waves for two ears, lets the place ring, and fits
//! the 100 dB between a slide and a rifle into what a loudspeaker can play.
//!
//! [`Mixer::render`] neither allocates nor frees: what it is done with waits
//! in [`Mixer::spent`] for another thread to drop.

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::sync::{Arc, LazyLock};

use crate::acoustics::{Vec3, dot};
use crate::air;
use crate::ears::Ears;
use crate::head::{self, EachEar};
use crate::pace::{FINER, Pace};
use crate::room::{RINGS_AFTER, Room};
use crate::taps::Taps;

/// Frames a second played; waves are kept at twice this.
pub const OUTPUT_RATE: u32 = 48_000;
const PER_FRAME: f32 = 2.0;
/// Voices heard at once, and those that are still on their way.
const MOST_VOICES: usize = 256;
const MOST_COMING: usize = 4096;
/// Of [`MOST_COMING`], what is kept for voices of at least [`PLAIN`] pascals:
/// near gunfire nobody hears a fainter one.
const RESERVED: usize = MOST_COMING / 4;
const PLAIN: f32 = 1.0;
/// A voice this much weaker than the strongest of now is not heard.
const DROWNED: f32 = 3e-4;
const PLACES: usize = 3;
/// All that can be over in one go: what is here, and as much again just handed
/// over.
const MOST_SPENT: usize = 2 * MOST_COMING + MOST_VOICES + PLACES + PLACES_BEYOND + 2 * LEAVING;
/// Places heard from outside at once.
pub const PLACES_BEYOND: usize = 8;

/// A pressure over time at [`crate::gas::RATE`], shared by all that play it.
#[derive(Clone)]
pub struct Wave {
    pressure: Arc<[f32]>,
    peak: f32,
}

impl From<Vec<f32>> for Wave {
    fn from(pressure: Vec<f32>) -> Self {
        Self {
            peak: pressure.iter().fold(0.0, |peak, p| peak.max(p.abs())),
            pressure: pressure.into(),
        }
    }
}

impl std::ops::Deref for Wave {
    type Target = [f32];

    fn deref(&self) -> &[f32] {
        &self.pressure
    }
}

/// One wave on its way to the listener.
#[derive(Clone)]
pub struct Voice {
    pub wave: Wave,
    /// The frame it arrives at.
    pub at: f64,
    pub into: Destination,
}

#[derive(Clone, Copy, Debug)]
pub enum Destination {
    /// Two microphones for ears.
    Ears(EachEar),
    /// The ears of a head, as [`head::ears`] has it: from which side, and at
    /// which pace of the world it is thought to come in.
    Head {
        from: Bearing,
        gains: [f32; 3],
        pace: f32,
    },
    /// The reverberation of the place.
    Place([f32; 3]),
    /// That of the place the gun is in, heard from outside it.
    Beyond {
        /// As given to [`Mixer::enter_beyond`].
        place: u32,
        /// How strongly it is set ringing for the listener.
        gains: [f32; 3],
        /// Where it gets out to them.
        out: Out,
    },
}

/// Where a sound comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bearing {
    /// As for [`head::ears`], the way the head was turned when the sound was
    /// thought of.
    pub side: f32,
    /// The way there, for when the head has turned since ([`Mixer::face`]).
    pub way: Vec3,
}

impl Bearing {
    pub fn new(way: Vec3, right: Vec3) -> Self {
        Self {
            side: dot(way, right),
            way,
        }
    }

    fn for_head(self, right: Option<Vec3>) -> Self {
        right.map_or(self, |right| Self::new(self.way, right))
    }
}

/// Where a place's ringing comes from, for a listener outside.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Out {
    pub from: Bearing,
    /// How far to each side of its middle it reaches, seen from the listener:
    /// the sine of the angle.
    pub wide: f32,
}

impl Destination {
    /// What each ear gets, when it comes to the ears at once.
    pub fn ears(&self) -> Option<EachEar> {
        match *self {
            Self::Ears(ears) => Some(ears),
            Self::Head { from, gains, pace } => Some(head::ears(from.side, gains, pace)),
            Self::Place(_) | Self::Beyond { .. } => None,
        }
    }

    fn loud(&self) -> f32 {
        let top = |gains: &[f32; 3]| gains.iter().copied().fold(0.0, f32::max);
        match self {
            Self::Ears(_) | Self::Head { .. } => (self.ears().iter().flatten())
                .map(|(_, gains)| top(gains))
                .fold(0.0, f32::max),
            Self::Place(gains) | Self::Beyond { gains, .. } => top(gains),
        }
    }
}

/// Where the filters of a [`Crossover`] stand.
#[derive(Clone, Copy, Default)]
pub struct Bands {
    low: f32,
    below_high: f32,
}

/// Splits into the bands of [`air::BANDS_HZ`]; the three add up to the input.
#[derive(Clone, Copy)]
pub struct Crossover {
    poles: [f32; 2],
    /// Of the middle of each band, what the two filters let through.
    tones: [[Complex; 2]; 3],
}

type Complex = [f32; 2];

/// What `pole` lets through at `turn` radians a sample:
/// `pole / (1 - (1 - pole) e^(-i turn))`.
fn passed(pole: f32, turn: f32) -> Complex {
    let kept = 1.0 - pole;
    let (re, im) = (1.0 - kept * turn.cos(), kept * turn.sin());
    let size = re * re + im * im;
    [pole * re / size, -pole * im / size]
}

fn size(gains: [f32; 3], [low, below_high]: [Complex; 2]) -> f32 {
    let part = |i: usize, whole: f32| {
        gains[0] * low[i] + gains[1] * (below_high[i] - low[i]) + gains[2] * (whole - below_high[i])
    };
    part(0, 1.0).hypot(part(1, 0.0))
}

impl Crossover {
    pub fn at(rate: f64) -> Self {
        let poles =
            air::CROSSOVERS_HZ.map(|f| 1.0 - (-std::f64::consts::TAU * f / rate).exp() as f32);
        let tones = air::BANDS_HZ.map(|f| {
            let turn = (std::f64::consts::TAU * f / rate) as f32;
            poles.map(|p| passed(p, turn))
        });
        Self { poles, tones }
    }

    /// The gains with which the middle of each band comes out at `wanted`,
    /// for all that the bands lean over into each other.
    pub fn fit(&self, wanted: [f32; 3]) -> [f32; 3] {
        const ROUNDS: usize = 8;
        let mut gains = wanted;
        for _ in 0..ROUNDS {
            let previous = gains;
            for (b, wanted) in wanted.into_iter().enumerate() {
                gains[b] *= wanted / size(gains, self.tones[b]).max(1e-12);
            }
            if gains.map(f32::to_bits) == previous.map(f32::to_bits) {
                break;
            }
        }
        gains
    }

    /// How much of a tone gets through at fitted `gains`.
    pub fn response(&self, gains: [f32; 3], hz: f64, rate: f64) -> f32 {
        let turn = (std::f64::consts::TAU * hz / rate) as f32;
        size(gains, self.poles.map(|p| passed(p, turn)))
    }

    pub fn weigh(&self, state: &mut Bands, x: f32, gains: [f32; 3]) -> f32 {
        state.low += self.poles[0] * (x - state.low);
        state.below_high += self.poles[1] * (x - state.below_high);
        gains[0] * state.low
            + gains[1] * (state.below_high - state.low)
            + gains[2] * (x - state.below_high)
    }
}

/// A voice worked out for the mixer to take up at once.
pub struct Playing {
    voice: Voice,
    /// For a voice that comes to the ears, what each gets.
    ears: EachEar,
    bands: [Bands; 2],
    /// The most it can come to, Pa: at an ear, or what a place is sent.
    loud: f32,
    /// The world's pace that the ears are apart by, once it has arrived.
    pace: Option<f32>,
    /// Whether it goes into the finer frames, and is fitted to them.
    is_fine: bool,
    /// The [`Due`] it belongs to, if any.
    shot: u32,
}

/// A shot that waits for its beat. That is some of the world's time, and grows
/// long for the listener when the world slows down meanwhile.
#[derive(Clone, Copy)]
pub struct Due {
    /// As its voices are told by [`Playing::of`].
    pub shot: u32,
    /// The frame it is fired at.
    pub at: f64,
    /// By when the listener is to have it, frames of theirs from now on. Then
    /// it is fired earlier, with all that comes of it.
    pub within: f64,
}

impl Playing {
    /// The frame it arrives at.
    pub fn at(&self) -> f64 {
        self.voice.at
    }

    pub fn of(mut self, shot: u32) -> Self {
        self.shot = shot;
        self
    }

    pub fn put_back(&mut self, frames: f64) {
        self.voice.at += frames;
    }

    /// It comes in at `pace` to a head turned to have `right` there: when that is
    /// not what it was thought to, it is another head to it.
    fn arrive(&mut self, pace: f32, right: Option<Vec3>) {
        const ALIKE: f32 = 1.1;
        const TURNED: f32 = 0.02;
        self.pace = Some(pace);
        let is_fine = pace < SLOW;
        match self.voice.into {
            Destination::Head {
                from,
                gains,
                pace: thought,
            } => {
                let came = from.for_head(right);
                let is_alike = pace <= ALIKE * thought && thought <= ALIKE * pace;
                let is_turned = (came.side - from.side).abs() > TURNED;
                let is_as_thought = is_alike && !is_turned && is_fine == self.is_fine;
                self.is_fine = is_fine;
                self.voice.into = Destination::Head {
                    from: came,
                    gains,
                    pace,
                };
                if !is_as_thought {
                    self.ears = self.ears_at(pace);
                }
            }
            Destination::Ears(ears) if is_fine => {
                self.ears = fitted(&FINE, ears);
                self.is_fine = true;
            }
            Destination::Ears(_) | Destination::Place(_) | Destination::Beyond { .. } => {}
        }
    }

    /// What each ear gets while the world runs at `pace`. The head it came in to
    /// does not turn any more.
    fn ears_at(&self, pace: f32) -> EachEar {
        match self.voice.into {
            Destination::Head { from, gains, .. } => {
                fitted(crossover(self.is_fine), head::ears(from.side, gains, pace))
            }
            _ => self.ears,
        }
    }

    /// What it drowns others with. What a place is sent does not tell how loud
    /// that place will ring for the listener.
    fn drowns(&self) -> f32 {
        match self.voice.into {
            Destination::Ears(_) | Destination::Head { .. } => self.loud,
            Destination::Place(_) | Destination::Beyond { .. } => 0.0,
        }
    }
}

static OURS: LazyLock<Crossover> = LazyLock::new(|| Crossover::at(f64::from(OUTPUT_RATE)));

static FINE: LazyLock<Crossover> =
    LazyLock::new(|| Crossover::at(FINER as f64 * f64::from(OUTPUT_RATE)));
/// Below this pace a wave holds enough that the world's frames cannot.
pub(crate) const SLOW: f32 = 0.8;

fn crossover(is_fine: bool) -> &'static Crossover {
    if is_fine { &FINE } else { &OURS }
}

fn fitted(crossover: &Crossover, ears: EachEar) -> EachEar {
    ears.map(|(late, gains)| (late, crossover.fit(gains)))
}

impl From<Voice> for Playing {
    fn from(mut voice: Voice) -> Self {
        let crossover = &*OURS;
        let loud = voice.wave.peak * voice.into.loud();
        let is_fine = matches!(voice.into, Destination::Head { pace, .. } if pace < SLOW);
        let ears = voice
            .into
            .ears()
            .map(|ears| fitted(self::crossover(is_fine), ears))
            .unwrap_or_default();
        match &mut voice.into {
            Destination::Ears(_) | Destination::Head { .. } => {}
            Destination::Place(gains) | Destination::Beyond { gains, .. } => {
                *gains = crossover.fit(*gains)
            }
        }
        Self {
            loud,
            pace: None,
            is_fine,
            shot: 0,
            voice,
            ears,
            bands: [Bands::default(); 2],
        }
    }
}

/// In a heap of these the first to arrive is on top.
struct Coming(Playing);

impl Ord for Coming {
    fn cmp(&self, other: &Self) -> Ordering {
        other.0.voice.at.total_cmp(&self.0.voice.at)
    }
}

impl PartialOrd for Coming {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Coming {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Coming {}

pub struct Mixer {
    now: u64,
    crossover: Crossover,
    coming: BinaryHeap<Coming>,
    /// The shots not fired yet, by the listener's frames in `listened`.
    due: Vec<Due>,
    listened: f64,
    playing: Vec<Playing>,
    /// The place the listener is in, last; the ones they left ring out.
    places: Vec<Place>,
    /// The places heard from outside.
    beyond: Vec<Beyond>,
    send: Vec<f32>,
    /// Which way the listener's right is, once it was told.
    right: Option<Vec3>,
    world: Vec<[f32; 2]>,
    /// What comes in while the world runs slowly, [`FINER`] frames for each of
    /// the world's: heard so low, all that its waves hold is within hearing.
    fine: Vec<[f32; 2]>,
    pace: Pace,
    /// Frames since the world stood still.
    still: usize,
    /// What was put out last, and what of it falls yet, over how many frames.
    last: [f32; 2],
    falls: ([f32; 2], usize),
    /// `None` to put out the pressure itself, in pascals.
    ears: Option<Ears>,
    /// Waves and places finished with, to be dropped by another thread.
    pub spent: Vec<Spent>,
}

pub enum Spent {
    Wave(Wave),
    Place(Place),
}

impl Default for Mixer {
    fn default() -> Self {
        Self::new()
    }
}

impl Mixer {
    pub fn new() -> Self {
        // Else the first voice makes them while the output waits.
        for table in [&HALVED, &WHOLE] {
            LazyLock::force(table);
        }
        for crossover in [&OURS, &FINE] {
            LazyLock::force(crossover);
        }
        Self {
            now: 0,
            crossover: Crossover::at(f64::from(OUTPUT_RATE)),
            coming: BinaryHeap::with_capacity(MOST_COMING),
            due: Vec::with_capacity(MOST_DUE),
            listened: 0.0,
            playing: Vec::with_capacity(MOST_VOICES),
            places: Vec::with_capacity(PLACES + LEAVING),
            beyond: Vec::with_capacity(PLACES_BEYOND + LEAVING),
            send: vec![0.0; BLOCK],
            right: None,
            world: vec![[0.0; 2]; BLOCK],
            fine: vec![[0.0; 2]; FINER * BLOCK],
            pace: Pace::new(BLOCK),
            still: 0,
            last: [0.0; 2],
            falls: ([0.0; 2], 0),
            ears: Some(Ears::new()),
            spent: Vec::with_capacity(MOST_SPENT),
        }
    }

    /// A microphone rather than a listener: what it puts out are pascals.
    pub fn microphone() -> Self {
        Self {
            ears: None,
            ..Self::new()
        }
    }

    /// What quiet sounds are turned up or down by; peaks stay under full
    /// scale at any.
    pub fn set_volume(&mut self, volume: f32) {
        if let Some(ears) = &mut self.ears {
            ears.set_volume(volume);
        }
    }

    /// How fast the world runs against the listener's time, from 1 down: it
    /// glides there. At 0 it stands still, unheard.
    pub fn set_pace(&mut self, pace: f32) {
        self.pace.set(pace);
    }

    /// Turns the listener: from here on `right` is to their right, for all that
    /// has not come in yet.
    pub fn face(&mut self, right: Vec3) {
        self.right = Some(right);
    }

    /// The world's frame the next [`Self::render`] starts with.
    pub fn now(&self) -> u64 {
        self.now
    }

    /// The world's frame that the next [`Self::render`] will end with, if it is
    /// asked for `count`.
    pub fn after(&self, count: usize) -> u64 {
        self.now + self.pace.takes(count) as u64
    }

    /// Whether anything is left to hear.
    pub fn is_silent(&self) -> bool {
        self.playing.is_empty()
            && self.coming.is_empty()
            && self.places.iter().all(|p| p.asleep)
            && self.beyond.iter().all(|b| b.place.asleep)
    }

    /// Takes a voice, or drops it when too many are on their way, the faint ones
    /// first.
    pub fn play(&mut self, voice: impl Into<Playing>) {
        /// What comes later than this is from nowhere near: 20 km.
        const LATEST: f64 = 60.0 * OUTPUT_RATE as f64;
        let coming = Coming(voice.into());
        let wait = coming.0.voice.at - self.now as f64;
        if !wait.is_finite() || wait >= LATEST {
            self.discard(Spent::Wave(coming.0.voice.wave));
            return;
        }
        let room = if coming.0.loud < PLAIN {
            MOST_COMING - RESERVED
        } else {
            MOST_COMING
        };
        if self.coming.len() < room {
            self.coming.push(coming);
        } else {
            self.discard(Spent::Wave(coming.0.voice.wave));
        }
    }

    /// Tells of a shot before its voices, for it not to come too late when the
    /// world slows down.
    pub fn expect(&mut self, due: Due) {
        if self.due.len() < MOST_DUE && due.at > self.now as f64 {
            self.due.push(Due {
                within: due.within + self.listened,
                ..due
            });
        }
    }

    /// Keeps all that is still to come `new` frames of the world longer, which are
    /// `count` of the listener's: in a fade it would come too faint.
    fn put_off(&mut self, new: usize, count: usize) {
        for due in &mut self.due {
            due.at += new as f64;
            due.within += count as f64;
        }
        // Taken up already, a few frames ahead.
        let now = self.now as f64;
        for playing in self.playing.iter_mut().filter(|p| p.voice.at >= now) {
            playing.voice.at += new as f64;
        }
        let mut coming = std::mem::take(&mut self.coming).into_vec();
        for Coming(playing) in &mut coming {
            playing.voice.at += new as f64;
        }
        self.coming = BinaryHeap::from(coming);
    }

    /// Fires earlier what would be too late at the pace the world has now.
    fn hurry(&mut self) {
        /// Less than this is left for the next time, the listener's frames.
        const LITTLE: f64 = 24.0;
        let (now, pace) = (self.now as f64, f64::from(self.pace.now()));
        self.due.retain(|due| due.at > now);
        let mut earlier = [0.0; MOST_DUE];
        for (due, earlier) in self.due.iter_mut().zip(&mut earlier) {
            let left = (due.within - self.listened).max(0.0);
            let too_long = due.at - (now + pace * left);
            if too_long > LITTLE * pace {
                due.at -= too_long;
                *earlier = too_long;
            }
        }
        if earlier.iter().all(|by| *by == 0.0) {
            return;
        }
        let mut coming = std::mem::take(&mut self.coming).into_vec();
        for Coming(playing) in coming.iter_mut().filter(|c| c.0.shot != 0) {
            let of = self.due.iter().position(|due| due.shot == playing.shot);
            if let Some(i) = of {
                playing.voice.at -= earlier[i];
            }
        }
        self.coming = BinaryHeap::from(coming);
    }

    /// Takes up what arrives before `end`; when that is too much, instead of
    /// the faintest.
    fn take_up(&mut self, end: u64) {
        /// The first frames made of a wave are from before it.
        const AHEAD: f64 = (NEAR / 2) as f64 / PER_FRAME as f64;
        let strongest = (self.playing.iter().map(Playing::drowns)).fold(0.0, f32::max);
        let mut least = None;
        while let Some(first) = self.coming.peek()
            && first.0.voice.at < end as f64 + AHEAD
        {
            let Some(Coming(mut faintest)) = self.coming.pop() else {
                break;
            };
            if faintest.loud >= DROWNED * strongest {
                if self.playing.len() < MOST_VOICES {
                    self.playing.push(faintest);
                    continue;
                }
                let playing = &mut self.playing;
                let i = least.take().or_else(|| {
                    let louds = playing.iter().map(|p| p.loud).enumerate();
                    louds.min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
                });
                if let Some(i) = i {
                    if playing[i].loud < faintest.loud {
                        std::mem::swap(&mut playing[i], &mut faintest);
                    } else {
                        least = Some(i);
                    }
                }
            }
            self.discard(Spent::Wave(faintest.voice.wave));
        }
        for new in self.playing.iter_mut().filter(|p| p.pace.is_none()) {
            new.arrive(self.pace.now(), self.right);
        }
    }

    /// Frames that what is heard takes to be gone once hushed: 5 ms.
    const FALL: usize = 240;

    /// Drops all that is on its way and lets nothing ring on. What is heard at
    /// that moment falls to nothing without a click.
    pub fn hush(&mut self) {
        if self.ears.is_some() && self.falls.1 == 0 {
            self.falls = (self.last, Self::FALL);
        }
        self.drop_all();
    }

    /// The same before another output takes over, which has heard nothing yet.
    pub fn start_afresh(&mut self) {
        (self.last, self.falls) = ([0.0; 2], ([0.0; 2], 0));
        self.drop_all();
    }

    fn drop_all(&mut self) {
        self.due.clear();
        while let Some(Coming(playing)) = self.coming.pop() {
            self.discard(Spent::Wave(playing.voice.wave));
        }
        while let Some(playing) = self.playing.pop() {
            self.discard(Spent::Wave(playing.voice.wave));
        }
        self.places.iter_mut().for_each(Place::hush);
        self.beyond.iter_mut().for_each(Beyond::hush);
        self.pace.forget();
        if let Some(ears) = &mut self.ears {
            ears.forget();
        }
    }

    /// Moves the listener to another place; the last ones go on ringing.
    pub fn enter(&mut self, place: Place) {
        if self.places.len() == self.places.capacity() {
            let left = self.places.remove(0);
            self.discard(Spent::Place(left));
        }
        self.places.push(place);
        let staying = self.places.len().saturating_sub(PLACES);
        self.places[..staying].iter_mut().for_each(Place::leave);
    }

    /// A place that guns are heard in from outside, by the number that their
    /// voices name it by. It takes over from the one [`PLACES_BEYOND`] before it,
    /// whose late voices then ring nowhere.
    pub fn enter_beyond(&mut self, number: u32, place: Place) {
        if self.beyond.len() == self.beyond.capacity() {
            let first = self.beyond.iter().position(|b| b.place.falls > 0.0);
            let left = self.beyond.remove(first.unwrap_or(0));
            self.discard(Spent::Place(left.place));
        }
        let slot = |number: u32| number as usize % PLACES_BEYOND;
        for left in (self.beyond.iter_mut()).filter(|b| slot(b.number) == slot(number)) {
            left.place.leave();
        }
        self.beyond.push(Beyond::new(number, place));
    }

    /// Hands over the places that have faded out.
    fn let_go(&mut self) {
        while let Some(i) = self.places.iter().position(Place::is_gone) {
            let left = self.places.remove(i);
            self.discard(Spent::Place(left));
        }
        while let Some(i) = self.beyond.iter().position(|b| b.place.is_gone()) {
            let left = self.beyond.remove(i);
            self.discard(Spent::Place(left.place));
        }
    }

    fn discard(&mut self, spent: Spent) {
        // Full only if nobody collects; dropping here is then the lesser evil.
        if self.spent.len() < self.spent.capacity() {
            self.spent.push(spent);
        }
    }

    pub fn render(&mut self, out: &mut [[f32; 2]]) {
        self.render_on(out);
        let (from, left) = &mut self.falls;
        for (frame, left) in out.iter_mut().zip((0..*left).rev()) {
            let part = (left as f32 / Self::FALL as f32).powi(2);
            *frame = std::array::from_fn(|side| frame[side] + part * from[side]);
        }
        *left = left.saturating_sub(out.len());
        if let Some(last) = out.last() {
            self.last = *last;
        }
    }

    fn render_on(&mut self, mut out: &mut [[f32; 2]]) {
        let mut world = std::mem::take(&mut self.world);
        let mut fine = std::mem::take(&mut self.fine);
        while !out.is_empty() {
            let is_still = self.pace.stands_still();
            let (count, new) = if is_still {
                out.fill([0.0; 2]);
                (out.len(), 0)
            } else {
                self.pace.plan(out.len())
            };
            let (block, rest) = std::mem::take(&mut out).split_at_mut(count);
            // What is on its way through the ears comes out before they rest: a
            // pause is not a quiet they could recover in.
            let rests = is_still && self.still > crate::ears::DELAY;
            if is_still {
                self.still = self.still.saturating_add(count);
            } else {
                self.still = 0;
                if self.pace.fades() {
                    self.put_off(new, count);
                }
                self.hurry();
                let fine = &mut fine[..FINER * new];
                let has_fine = self.make(&mut world[..new], fine);
                let fine = if has_fine { &*fine } else { &[] };
                self.pace.play(&world[..new], fine, block);
                self.listened += count as f64;
            }
            if let Some(ears) = self.ears.as_mut().filter(|_| !rests) {
                ears.set_pace(self.pace.now());
                ears.hear(block);
            }
            out = rest;
        }
        self.world = world;
        self.fine = fine;
    }

    /// The next frames of the world, as many as `block` holds, and whether there
    /// is anything in the `fine` ones.
    fn make(&mut self, block: &mut [[f32; 2]], fine: &mut [[f32; 2]]) -> bool {
        let mut has_fine = false;
        if !block.is_empty() {
            block.fill([0.0; 2]);
            self.send[..block.len()].fill(0.0);
            if !self.pace.fades() {
                self.take_up(self.now + block.len() as u64);
            }
            has_fine = self.playing.iter().any(|p| p.is_fine);
            if has_fine {
                fine.fill([0.0; 2]);
            }
            let pace = self.pace.now();
            for playing in &mut self.playing {
                if let Destination::Ears(_) | Destination::Head { .. } = playing.voice.into {
                    let block = if playing.is_fine {
                        &mut *fine
                    } else {
                        &mut *block
                    };
                    playing.add_to_ears(self.now, pace, block);
                    continue;
                }
                let mut send: &mut [f32] = &mut self.send;
                if let Destination::Beyond { place, out, .. } = playing.voice.into {
                    let newest = self.beyond.iter_mut().rev().find(|b| b.number == place);
                    let Some(beyond) = newest else {
                        continue;
                    };
                    beyond.out = Some(out);
                    beyond.is_sent = true;
                    send = &mut beyond.send;
                }
                playing.add_to_send(self.now, &self.crossover, &mut send[..block.len()]);
            }
            let end = self.now + block.len() as u64;
            let mut i = 0;
            while i < self.playing.len() {
                if self.playing[i].is_over(end) {
                    let done = self.playing.swap_remove(i);
                    self.discard(Spent::Wave(done.voice.wave));
                } else {
                    i += 1;
                }
            }
            let newest = self.places.len().wrapping_sub(1);
            for (i, place) in self.places.iter_mut().enumerate() {
                place.add((i == newest).then_some(&self.send[..block.len()]), block);
            }
            for beyond in &mut self.beyond {
                beyond.turn(self.pace.now(), self.right, &self.crossover);
                beyond.add(self.pace.now(), &self.crossover, block);
            }
            self.let_go();
            self.now = end;
        }
        has_fine
    }
}

const BLOCK: usize = 128;
/// Samples of a wave for each of the world's frames.
const STEP: usize = PER_FRAME as usize;

impl Playing {
    fn is_over(&self, now: u64) -> bool {
        const LATEST_EAR: f64 = 64.0;
        now as f64
            > self.voice.at + LATEST_EAR + self.voice.wave.len() as f64 / f64::from(PER_FRAME)
    }

    /// Where in the wave the frame `now` lies, samples.
    fn begin(&self, now: u64) -> f32 {
        (now as f64 - self.voice.at) as f32 * PER_FRAME
    }

    /// What comes to a place.
    fn add_to_send(&mut self, now: u64, crossover: &Crossover, send: &mut [f32]) {
        let (Destination::Place(gains) | Destination::Beyond { gains, .. }) = self.voice.into
        else {
            return;
        };
        let mut heard = [0.0; BLOCK];
        let heard = &mut heard[..send.len()];
        let begin = self.begin(now);
        // The bands sound on a little after the wave.
        if read::<STEP>(&self.voice.wave, begin, &HALVED, [1.0; 2], heard) || begin > 0.0 {
            for (send, x) in send.iter_mut().zip(heard) {
                *send += crossover.weigh(&mut self.bands[0], *x, gains);
            }
        }
    }

    /// What comes to the ears, in `block` or in [`FINER`] frames for each of the
    /// world's. While the world slows down, to `pace` now, the head stays as wide
    /// and shades each pitch as it is heard.
    fn add_to_ears(&mut self, now: u64, pace: f32, block: &mut [[f32; 2]]) {
        const { assert!(FINER == STEP) }
        /// The ears move by no less, frames.
        const LEAST: f32 = 0.25;
        let begin = self.begin(now);
        let crossover = crossover(self.is_fine);
        let was = self.pace.unwrap_or(pace);
        let latest = self.ears[0].0.max(self.ears[1].0);
        let moves = (pace - was).abs() * latest * OUTPUT_RATE as f32 > LEAST;
        let then = if moves { self.ears_at(pace) } else { self.ears };
        let mut heard = [[0.0; FINER * BLOCK]; 2];
        // The bands sound on a little after the wave.
        let mut is_there = begin > 0.0;
        for ((late, _), heard) in self.ears.iter().zip(&mut heard) {
            let mut read = |pace: f32, share: [f32; 2]| {
                let begin = begin - pace * late * OUTPUT_RATE as f32 * PER_FRAME;
                let (wave, heard) = (&self.voice.wave, &mut heard[..block.len()]);
                is_there |= if self.is_fine {
                    read::<1>(wave, begin, &WHOLE, share, heard)
                } else {
                    read::<STEP>(wave, begin, &HALVED, share, heard)
                };
            };
            if moves {
                read(was, [1.0, 0.0]);
                read(pace, [0.0, 1.0]);
            } else {
                read(was, [1.0; 2]);
            }
        }
        if is_there {
            // Kept out of memory, or each frame waits for the last one's.
            let ([mut of_left, mut of_right], crossover) = (self.bands, *crossover);
            let [left, right] = &heard;
            let [mut to_left, mut to_right] = self.ears.map(|(_, gains)| gains);
            let frames = block.iter_mut().zip(left).zip(right);
            if moves {
                let long = frames.len() as f32;
                let grows = |ear: usize| -> [f32; 3] {
                    std::array::from_fn(|b| (then[ear].1[b] - self.ears[ear].1[b]) / long)
                };
                let (by_left, by_right) = (grows(0), grows(1));
                for ((frame, left), right) in frames {
                    frame[0] += crossover.weigh(&mut of_left, *left, to_left);
                    frame[1] += crossover.weigh(&mut of_right, *right, to_right);
                    to_left = std::array::from_fn(|b| to_left[b] + by_left[b]);
                    to_right = std::array::from_fn(|b| to_right[b] + by_right[b]);
                }
            } else {
                for ((frame, left), right) in frames {
                    frame[0] += crossover.weigh(&mut of_left, *left, to_left);
                    frame[1] += crossover.weigh(&mut of_right, *right, to_right);
                }
            }
            self.bands = [of_left, of_right];
        }
        self.ears = then;
        self.pace = Some(if moves { pace } else { was });
    }
}

/// Samples of a wave that a frame is made of.
const NEAR: usize = 12;
type Near = Taps<NEAR>;

/// Reads a wave at its own rate.
static WHOLE: LazyLock<Near> = LazyLock::new(|| Taps::new(1.0));
/// Reads it [`PER_FRAME`] samples a frame, without what would fold back.
static HALVED: LazyLock<Near> = LazyLock::new(|| Taps::new(0.55));

/// Reads `wave` from `begin` every `STEP` samples into a cleared buffer.
/// When the delay moves, adds two reads with opposite ramps instead.
fn read<const STEP: usize>(
    wave: &[f32],
    begin: f32,
    taps: &Near,
    share: [f32; 2],
    out: &mut [f32],
) -> bool {
    const { assert!(STEP <= PER_FRAME as usize) }
    /// Frames done in one go, their sums all in registers.
    const ABREAST: usize = 8;
    const LONG: usize = FINER * BLOCK + NEAR;
    let whole = begin.floor();
    let first = whole as i64 - Near::BEFORE as i64;
    let long = STEP * out.len() + NEAR;
    if first + (long as i64) < 0 || first > wave.len() as i64 {
        return false;
    }
    // Every `STEP`th sample in a row.
    let mut rows = [[0.0f32; LONG]; STEP];
    if let Ok(first) = usize::try_from(first) {
        let there = &wave[first.min(wave.len())..wave.len().min(first + long)];
        let (steps, rest) = there.as_chunks::<STEP>();
        for (i, step) in steps.iter().enumerate() {
            for (row, x) in rows.iter_mut().zip(step) {
                row[i] = *x;
            }
        }
        for (row, x) in rows.iter_mut().zip(rest) {
            row[steps.len()] = *x;
        }
    } else {
        let before = first.unsigned_abs() as usize;
        for (i, x) in (before..long).zip(wave) {
            rows[i % STEP][i / STEP] = *x;
        }
    }
    let taps = taps.at(begin - whole);
    let filtered = |i: usize| {
        let mut sum = [0.0f32; ABREAST];
        for (n, tap) in taps.iter().enumerate() {
            let near = &rows[n % STEP][ABREAST * i + n / STEP..][..ABREAST];
            for (sum, x) in sum.iter_mut().zip(near) {
                *sum += tap * x;
            }
        }
        sum
    };
    if share == [1.0; 2] {
        let (chunks, rest) = out.as_chunks_mut::<ABREAST>();
        for (i, chunk) in chunks.iter_mut().enumerate() {
            *chunk = filtered(i);
        }
        if !rest.is_empty() {
            rest.copy_from_slice(&filtered(chunks.len())[..rest.len()]);
        }
    } else {
        let grows = (share[1] - share[0]) / out.len() as f32;
        for (i, chunk) in out.chunks_mut(ABREAST).enumerate() {
            for (j, (out, sum)) in chunk.iter_mut().zip(filtered(i)).enumerate() {
                *out += (share[0] + grows * (i * ABREAST + j) as f32) * sum;
            }
        }
    }
    true
}

const LINES: usize = 16;
/// How many shots at once may wait for their beat.
const MOST_DUE: usize = 64;
/// How many places at once may be fading out.
const LEAVING: usize = 3;

/// The reverberation of one place: sixteen delays as long as its sound takes
/// between walls, feeding each other through a loss-free mix, with the loss
/// the walls and the air have put into each.
pub struct Place {
    crossover: Crossover,
    lines: Vec<Line>,
    /// What a wave of unit energy has to be scaled by to leave the
    /// reverberant energy the room gives it.
    gains: [f32; 3],
    sent: Bands,
    /// Frames since anything was louder than nothing, and of the longest line.
    quiet_for: usize,
    longest: usize,
    asleep: bool,
    /// How much of it is heard, and what goes off that each frame.
    level: f32,
    falls: f32,
}

/// A place heard from outside, as from where its sound gets out.
struct Beyond {
    number: u32,
    place: Place,
    /// What the voices of this block bring it, if any do.
    send: [f32; BLOCK],
    is_sent: bool,
    /// Where the shot heard last let it out.
    out: Option<Out>,
    /// Which way that is from the head and at which pace, what each ear gets of
    /// it, and what they get now, which follows it.
    heard_from: Option<(Out, f32)>,
    towards: Heard,
    now: Heard,
    /// The world's pace at the end of the last block.
    pace: f32,
    bands: [Bands; 2],
    /// The last of what both ears hear alike, for the farther one.
    alike: [f32; BLOCK],
}

/// How two ears hear a place's ringing from outside.
#[derive(Clone, Copy, Default)]
struct Heard {
    /// Each ear's lateness, frames of the listener's, and gains.
    ears: EachEar,
    /// The parts of the pressure that they hear alike and each for itself.
    parts: [f32; 2],
}

impl Heard {
    fn new(out: Out, pace: f32, crossover: &Crossover) -> Self {
        /// How far apart the ears are for sound that bends round the head, m,
        /// and the pitch to go by, Hz.
        const APART: f32 = 0.2;
        const PITCH: f32 = 1000.0;
        // Of a source that wide, each part of which sounds by itself.
        let turns = std::f32::consts::TAU * PITCH * pace * APART / air::SOUND_SPEED as f32;
        let x = (turns * out.wide).max(1e-3);
        let alike = (x.sin() / x).max(0.0);
        Self {
            ears: fitted(crossover, head::ears(out.from.side, [1.0; 3], pace))
                .map(|(late, gains)| (late * OUTPUT_RATE as f32, gains)),
            parts: [0.5 * (1.0 + alike), 0.5 * (1.0 - alike)].map(f32::sqrt),
        }
    }

    /// Goes to where it is to be for `frames` of the listener's.
    fn follow(&mut self, wanted: &Self, frames: f32) {
        /// It is as good as there after a few times this many.
        const SOON: f32 = 0.012 * OUTPUT_RATE as f32;
        let share = 1.0 - (-frames / SOON).exp();
        let follow = |now: &mut f32, wanted: f32| *now += share * (wanted - *now);
        for ((late, gains), wanted) in self.ears.iter_mut().zip(wanted.ears) {
            follow(late, wanted.0);
            (gains.iter_mut().zip(wanted.1)).for_each(|(now, wanted)| follow(now, wanted));
        }
        (self.parts.iter_mut().zip(wanted.parts)).for_each(|(now, wanted)| follow(now, wanted));
    }
}

impl Beyond {
    fn new(number: u32, place: Place) -> Self {
        Self {
            number,
            place,
            send: [0.0; BLOCK],
            is_sent: false,
            out: None,
            heard_from: None,
            towards: Heard::default(),
            now: Heard::default(),
            pace: 1.0,
            bands: [Bands::default(); 2],
            alike: [0.0; BLOCK],
        }
    }

    fn hush(&mut self) {
        self.place.hush();
        self.bands = [Bands::default(); 2];
        self.alike = [0.0; BLOCK];
    }

    fn turn(&mut self, pace: f32, right: Option<Vec3>, crossover: &Crossover) {
        let Some(out) = self.out else {
            return;
        };
        let from = out.from.for_head(right);
        let now = Some((Out { from, ..out }, pace));
        if self.heard_from != now {
            self.heard_from = now;
            self.towards = Heard::new(Out { from, ..out }, pace, crossover);
        }
    }

    fn add(&mut self, pace: f32, crossover: &Crossover, block: &mut [[f32; 2]]) {
        if self.place.asleep {
            self.now = self.towards;
            self.pace = pace;
        }
        let was = self.now;
        let was_pace = std::mem::replace(&mut self.pace, pace);
        (self.now).follow(&self.towards, block.len() as f32 / pace);
        let mut heard = [[0.0; 2]; BLOCK];
        let is_sent = std::mem::take(&mut self.is_sent);
        let send = is_sent.then_some(&self.send[..block.len()]);
        self.place.add(send, &mut heard[..block.len()]);
        if is_sent {
            self.send.fill(0.0);
        }
        if self.place.asleep {
            return;
        }
        // The last frames of what is alike, then those of this block.
        let mut alike = [0.0; 2 * BLOCK];
        alike[..BLOCK].copy_from_slice(&self.alike);
        for (alike, heard) in alike[BLOCK..].iter_mut().zip(&heard) {
            *alike = std::f32::consts::FRAC_1_SQRT_2 * (heard[0] + heard[1]);
        }
        let [both, each] = self.now.parts;
        let long = block.len() as f32;
        for (i, (frame, heard)) in block.iter_mut().zip(heard).enumerate() {
            let apart = std::f32::consts::FRAC_1_SQRT_2 * (heard[0] - heard[1]);
            let part = (i + 1) as f32 / long;
            for (ear, own) in [apart, -apart].into_iter().enumerate() {
                let (late, gains) = self.now.ears[ear];
                let before = was.ears[ear].0 * was_pace;
                let late = before + part * (late * pace - before);
                let at = (BLOCK + i) as f32 - late;
                let (whole, between) = (at as usize, at.fract());
                let alike =
                    alike[whole] + between * (alike[(whole + 1).min(BLOCK + i)] - alike[whole]);
                let x = both * alike + each * own;
                frame[ear] += crossover.weigh(&mut self.bands[ear], x, gains);
            }
        }
        self.alike.copy_from_slice(&alike[block.len()..][..BLOCK]);
    }
}

struct Line {
    buffer: Vec<f32>,
    at: usize,
    kept: [f32; 3],
    bands: Bands,
}

impl Place {
    fn lengths(room: &Room) -> [usize; LINES] {
        let rate = OUTPUT_RATE as f32;
        /// On average the lines are 1.5 crossings long; what they ring with
        /// has to be sent after the shot itself.
        const LONGEST: f32 = RINGS_AFTER / 1.5;
        /// The more delay in all, the denser the resonances and the less a long
        /// tail sounds of metal: in a small room the lines take a few crossings
        /// at once.
        const SHORTEST: f32 = 0.012;
        let crossing = (room.mean_path / air::SOUND_SPEED as f32).max(1e-3);
        let crossing = (crossing * (SHORTEST / crossing).ceil().max(1.0)).min(LONGEST);
        // No two rooms ring at the same pitches, however alike their sizes.
        let own = (room.mean_path * 7.3).fract();
        std::array::from_fn(|i| {
            // Golden-ratio spacing: no two lengths share an echo. Longer than
            // the way between walls, whose first echoes are heard on their own.
            let spread = 0.5 + 2.0 * ((i as f32 + 0.5 + own) * 0.618_034).fract();
            ((crossing * spread * rate) as usize | 1).max(31)
        })
    }

    /// How long sound takes round the lines, s, the shortest of them and on
    /// average: it has to be sent the latter before it is to ring.
    pub fn delays(room: &Room) -> [f32; 2] {
        let lengths = Self::lengths(room);
        let shortest = lengths.into_iter().fold(usize::MAX, usize::min);
        let mean = lengths.iter().sum::<usize>() as f32 / LINES as f32;
        [shortest as f32, mean].map(|frames| frames / OUTPUT_RATE as f32)
    }

    pub fn new(room: &Room) -> Self {
        let rate = OUTPUT_RATE as f32;
        let crossover = Crossover::at(f64::from(OUTPUT_RATE));
        let lengths = Self::lengths(room);
        // An exponential decay's energy comes 1/13.8 of its length after its
        // start on average.
        let decay = room.lateness.map(|late| (13.8 * late).clamp(0.05, 12.0));
        let lines = lengths.map(|length| {
            let seconds = length as f32 / rate;
            Line {
                buffer: vec![0.0; length],
                at: 0,
                kept: steady(&crossover, decay.map(|d| 10f32.powf(-3.0 * seconds / d))),
                bands: Bands::default(),
            }
        });
        // A line gives back what it kept once, twice and so on: that has to come
        // to all that the room rings with.
        let returned: [f32; 3] = std::array::from_fn(|b| {
            let once = |line: &Line| size(line.kept, crossover.tones[b]).powi(2);
            lines.iter().map(once).sum::<f32>() / LINES as f32
        });
        Self {
            gains: crossover.fit(std::array::from_fn(|b| {
                (room.ringing[b] * (1.0 / returned[b].max(f32::MIN_POSITIVE) - 1.0)).sqrt()
            })),
            crossover,
            lines: lines.into(),
            sent: Bands::default(),
            quiet_for: 0,
            longest: lengths.into_iter().fold(0, usize::max),
            asleep: true,
            level: 1.0,
            falls: 0.0,
        }
    }

    /// Fades it out, to be let go.
    fn leave(&mut self) {
        const SECONDS: f32 = 0.15;
        self.falls = 1.0 / (SECONDS * OUTPUT_RATE as f32);
    }

    fn is_gone(&self) -> bool {
        self.falls > 0.0 && (self.asleep || self.level == 0.0)
    }

    fn hush(&mut self) {
        for line in &mut self.lines {
            line.buffer.fill(0.0);
            line.bands = Bands::default();
        }
        self.sent = Bands::default();
        self.quiet_for = 0;
        self.asleep = true;
    }

    fn add(&mut self, send: Option<&[f32]>, block: &mut [[f32; 2]]) {
        const QUIET: f32 = 3e-5;
        if send.is_some_and(|s| s.iter().any(|x| *x != 0.0)) {
            self.asleep = false;
            self.quiet_for = 0;
        }
        if self.asleep {
            return;
        }
        let mut loudest = 0.0f32;
        for (i, frame) in block.iter_mut().enumerate() {
            let mut x = [0.0f32; LINES];
            for (x, line) in x.iter_mut().zip(&mut self.lines) {
                *x = self
                    .crossover
                    .weigh(&mut line.bands, line.buffer[line.at], line.kept);
            }
            let mut heard = [0.0; 2];
            for (l, x) in x.iter().enumerate() {
                // Two rows of a Hadamard matrix: the ears get unrelated sums.
                heard[0] += if l & 1 == 0 { *x } else { -*x };
                heard[1] += if l & 2 == 0 { *x } else { -*x };
            }
            self.level = (self.level - self.falls).max(0.0);
            for (frame, heard) in frame.iter_mut().zip(heard) {
                *frame += self.level * heard;
            }
            hadamard(&mut x);
            let sent = send.map_or(0.0, |s| s[i]);
            let input =
                self.crossover.weigh(&mut self.sent, sent, self.gains) / (LINES as f32).sqrt();
            for (l, (x, line)) in x.iter().zip(&mut self.lines).enumerate() {
                line.buffer[line.at] = x + if (l * 5) & 4 == 0 { input } else { -input };
                line.at = (line.at + 1) % line.buffer.len();
                loudest = loudest.max(x.abs());
            }
            loudest = loudest.max(input.abs());
        }
        // For as long as the longest line is, nothing may come out of a place
        // that rings on.
        self.quiet_for = if loudest > QUIET {
            0
        } else {
            self.quiet_for + block.len()
        };
        if self.quiet_for > self.longest {
            self.asleep = true;
        }
    }
}

/// Fitted gains that let no pitch grow from round to round.
fn steady(crossover: &Crossover, kept: [f32; 3]) -> [f32; 3] {
    const MOST: f32 = 0.9995;
    const PITCHES: usize = 24;
    let gains = crossover.fit(kept);
    let rate = f64::from(OUTPUT_RATE);
    let loudest = (0..=PITCHES)
        .map(|i| {
            crossover.response(
                gains,
                0.5 * rate * (i as f64 / PITCHES as f64).powi(3),
                rate,
            )
        })
        .fold(0.0, f32::max);
    gains.map(|g| g * (MOST / loudest).min(1.0))
}

fn hadamard(x: &mut [f32; LINES]) {
    let mut half = LINES / 2;
    while half > 0 {
        for start in (0..LINES).step_by(2 * half) {
            for i in start..start + half {
                (x[i], x[i + half]) = (x[i] + x[i + half], x[i] - x[i + half]);
            }
        }
        half /= 2;
    }
    for x in x {
        *x *= 0.25;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acoustics::{Material, boxed};

    fn click() -> Wave {
        vec![0.0, 50.0, 100.0, 50.0, 0.0].into()
    }

    #[test]
    fn a_voice_arrives_when_it_should_in_each_ear() {
        let mut mixer = Mixer::new();
        let ear = |late| (late, [1.0; 3]);
        mixer.play(Voice {
            wave: click(),
            at: 300.0,
            into: Destination::Ears([ear(0.0), ear(0.0005)]),
        });
        let mut out = vec![[0.0f32; 2]; 1000];
        mixer.render(&mut out);
        let peak = |e: usize| {
            (0..1000)
                .max_by(|a, b| out[*a][e].abs().total_cmp(&out[*b][e].abs()))
                .unwrap()
        };
        assert!(
            peak(0).abs_diff(301 + crate::ears::DELAY + crate::pace::DELAY) <= 1,
            "{}",
            peak(0)
        );
        assert!((peak(1) - peak(0)).abs_diff(24) <= 1);
        assert!(mixer.is_silent());
        assert_eq!(mixer.spent.len(), 1);
    }

    #[test]
    fn a_voice_from_no_place_on_earth_is_not_waited_for() {
        let mut mixer = Mixer::new();
        for at in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e20, 1e7] {
            mixer.play(Voice {
                wave: click(),
                at,
                into: Destination::Ears([(0.0, [1.0; 3]); 2]),
            });
            assert!(mixer.is_silent(), "{at}");
        }
        assert_eq!(mixer.spent.len(), 5);
    }

    /// How much of a tone in the world is heard at `pace`, dB.
    fn heard_of(hz: f32, pace: f32) -> f32 {
        let mut mixer = Mixer::microphone();
        mixer.set_pace(pace);
        mixer.render(&mut vec![[0.0; 2]; 9_600]);
        let turn = std::f32::consts::TAU * hz / (PER_FRAME * OUTPUT_RATE as f32);
        mixer.play(Voice {
            wave: (0..19_200)
                .map(|i| (turn * i as f32).sin())
                .collect::<Vec<f32>>()
                .into(),
            at: mixer.now() as f64 + 0.3,
            into: Destination::Ears([(0.0, [1.0; 3]); 2]),
        });
        let mut out = vec![[0.0; 2]; (9_600.0 / pace) as usize];
        mixer.render(&mut out);
        let middle = &out[out.len() / 4..out.len() * 3 / 4];
        let power = middle.iter().map(|x| x[0] * x[0]).sum::<f32>() / middle.len() as f32;
        10.0 * (2.0 * power).max(1e-9).log10()
    }

    #[test]
    fn every_tone_within_hearing_comes_through_at_every_pace() {
        for pace in [1.0, 0.9, 0.81, 0.79, 0.6, 0.45, 0.33, 0.155] {
            for heard in [1_000.0, 4_000.0, 8_000.0, 12_000.0, 16_000.0] {
                // What a wave holds ends at 48 kHz.
                let hz = heard / pace;
                if hz < 36_000.0 {
                    let level = heard_of(hz, pace);
                    let most = if heard > 12_000.0 { 1.3 } else { 0.5 };
                    assert!(level.abs() < most, "{heard} Hz at {pace}: {level} dB");
                }
            }
        }
    }

    /// Whether a wave is made finer is told when it comes: that may not hang on
    /// how many frames are asked for at once.
    #[test]
    fn a_wave_that_comes_as_the_world_slows_down_is_alike_in_all_blocks() {
        let heard = |block: usize, after: f64, paces: [f32; 2]| {
            let mut mixer = Mixer::microphone();
            mixer.set_pace(paces[0]);
            mixer.render(&mut vec![[0.0; 2]; 9_600]);
            mixer.play(Voice {
                wave: (0..960)
                    .map(|i| (1.9 * i as f32).sin())
                    .collect::<Vec<f32>>()
                    .into(),
                at: mixer.now() as f64 + after,
                into: Destination::Ears([(0.0, [1.0; 3]); 2]),
            });
            mixer.set_pace(paces[1]);
            let mut out = vec![[0.0f32; 2]; 4_800];
            out.chunks_mut(block).for_each(|part| mixer.render(part));
            out
        };
        for paces in [[1.0, 0.2], [0.2, 1.0]] {
            for after in (0..500).step_by(20) {
                let of = |block| heard(block, f64::from(after), paces);
                let (long, short) = (of(480), of(1));
                let apart = long.iter().zip(&short).map(|(a, b)| (a[0] - b[0]).abs());
                let apart = apart.fold(0.0, f32::max);
                assert!(apart < 1e-3, "{after} after {paces:?}: {apart}");
            }
        }
    }

    #[test]
    fn what_is_beyond_hearing_does_not_fold_back() {
        for (pace, hz) in [
            (1.0, 33_000.0),
            (1.0, 40_000.0),
            (0.81, 40_000.0),
            (0.79, 40_000.0),
            (0.6, 46_500.0),
        ] {
            let level = heard_of(hz, pace);
            assert!(level < -17.0, "{hz} Hz at {pace}: {level} dB");
        }
    }

    #[test]
    fn the_bands_add_up_to_the_whole() {
        let c = Crossover::at(f64::from(OUTPUT_RATE));
        let mut state = Bands::default();
        for i in 0..200 {
            let x = (i as f32 * 0.7).sin();
            assert!((c.weigh(&mut state, x, [1.0; 3]) - x).abs() < 1e-5);
        }
    }

    #[test]
    fn each_band_goes_by_its_own_gain() {
        let rate = f64::from(OUTPUT_RATE);
        let c = Crossover::at(rate);
        for gains in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] {
            for hz in air::BANDS_HZ {
                let mut state = Bands::default();
                let turn = std::f64::consts::TAU * hz / rate;
                let energy: f32 = (0..48_000)
                    .map(|i| c.weigh(&mut state, (turn * f64::from(i)).sin() as f32, gains))
                    .skip(24_000)
                    .map(|x| x * x)
                    .sum();
                let got = (energy / 12_000.0).sqrt();
                let wanted = c.response(gains, hz, rate);
                assert!((got - wanted).abs() < 0.01, "{hz} Hz: {got} {wanted}");
            }
        }
    }

    /// The bands' middles come out as asked, however steeply they fall.
    #[test]
    fn fitted_gains_give_what_was_asked() {
        let rate = f64::from(OUTPUT_RATE);
        let c = Crossover::at(rate);
        for wanted in [[1.0; 3], [0.9, 0.7, 0.45], [0.5, 0.35, 0.18]] {
            let gains = c.fit(wanted);
            for (hz, wanted) in air::BANDS_HZ.into_iter().zip(wanted) {
                let got = c.response(gains, hz, rate);
                assert!((got / wanted - 1.0).abs() < 0.03, "{hz} Hz: {got} {wanted}");
            }
        }
    }

    #[test]
    fn a_place_gives_back_the_treble_that_its_room_rings_with() {
        let street = boxed(
            [0.0; 3],
            [Some(7.0), Some(5.0), None, None, None, Some(1.6)],
            Material::Brick,
            Material::Asphalt,
        );
        let room = Room::of(&street);
        // From 7 to 9 kHz: one pitch alone the lines may miss.
        let sweep: Vec<f32> = (0..40 * BLOCK)
            .map(|i| {
                let part = i as f32 / (40 * BLOCK) as f32;
                let turns = (7_000.0 + 1_000.0 * part) * i as f32 / OUTPUT_RATE as f32;
                (std::f32::consts::TAU * turns.fract()).sin()
            })
            .collect();
        let energy = |sound: &[f32]| sound.iter().map(|x| x * x).sum::<f32>();
        let mut place = Place::new(&room);
        let mut rung = 0.0;
        for i in 0..800 {
            let mut block = [[0.0f32; 2]; BLOCK];
            place.add(sweep.get(i * BLOCK..(i + 1) * BLOCK), &mut block);
            rung += 0.5 * energy(block.as_flattened());
        }
        let off = 10.0 * (rung / energy(&sweep) / room.ringing[2]).log10();
        assert!(off.abs() < 1.0, "{off} dB");
    }

    /// What comes out of a place has the energy and the lateness its room
    /// was found to have.
    #[test]
    fn a_place_rings_as_its_room_does() {
        let around = boxed(
            [0.0; 3],
            [6.0, 5.0, 4.0, 7.0, 2.0, 1.6].map(Some),
            Material::Brick,
            Material::Wood,
        );
        let room = Room::of(&around);
        let mut place = Place::new(&room);
        // A 250 Hz burst, where the first band is measured.
        let burst: Vec<f32> = (0..20 * BLOCK)
            .map(|i| {
                let t = i as f32 / OUTPUT_RATE as f32;
                (std::f32::consts::TAU * 250.0 * t).sin() * (-((t - 0.02) / 0.006).powi(2)).exp()
            })
            .collect();
        let sent: f32 = burst.iter().map(|x| x * x).sum();
        let (mut energy, mut moment) = (0.0f32, 0.0f32);
        for i in 0..1500 {
            let mut block = [[0.0f32; 2]; BLOCK];
            place.add(burst.get(i * BLOCK..(i + 1) * BLOCK), &mut block);
            let e: f32 = block
                .iter()
                .map(|f| 0.5 * (f[0] * f[0] + f[1] * f[1]))
                .sum();
            energy += e;
            moment += e * (i * BLOCK) as f32 / OUTPUT_RATE as f32;
        }
        let late = moment / energy - 0.02 - Place::delays(&room)[1];
        assert!(
            (energy / sent / room.ringing[0] - 1.0).abs() < 0.3,
            "{} against {room:?}",
            energy / sent
        );
        assert!(
            (late / room.lateness[0] - 1.0).abs() < 0.2,
            "{late} against {room:?}"
        );
    }

    #[test]
    fn a_crowd_of_faint_voices_makes_way_for_a_loud_one() {
        let mut mixer = Mixer::microphone();
        let voice = |gain: f32| Voice {
            wave: click(),
            at: 100.0,
            into: Destination::Ears([(0.0, [gain; 3]); 2]),
        };
        (0..MOST_VOICES + 40).for_each(|_| mixer.play(voice(1e-6)));
        mixer.play(voice(1.0));
        let mut out = vec![[0.0f32; 2]; 400];
        mixer.render(&mut out);
        let peak = out.iter().flatten().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(peak > 50.0, "{peak}");
    }

    fn plain(wave: Vec<f32>, at: f64, gain: f32) -> Voice {
        Voice {
            wave: wave.into(),
            at,
            into: Destination::Ears([(0.0, [gain; 3]); 2]),
        }
    }

    fn peak_after(mixer: &mut Mixer, frames: usize) -> f32 {
        let mut out = vec![[0.0f32; 2]; frames];
        mixer.render(&mut out);
        out.iter().flatten().fold(0.0f32, |m, x| m.max(x.abs()))
    }

    /// A far blast is strong by its wave, not by its gain.
    #[test]
    fn a_crowd_of_weak_waves_makes_way_for_a_strong_one_from_afar() {
        let mut mixer = Mixer::microphone();
        for _ in 0..MOST_VOICES {
            mixer.play(plain(vec![1e-3; 60], 100.0, 0.02));
        }
        mixer.play(plain(vec![1000.0; 60], 100.0, 0.01));
        assert!(peak_after(&mut mixer, 400) > 5.0);
    }

    #[test]
    fn a_blast_gets_in_past_thousands_of_faint_echoes_on_their_way() {
        let mut mixer = Mixer::microphone();
        for _ in 0..2 * MOST_COMING {
            mixer.play(plain(vec![0.1; 60], 90_000.0, 1.0));
        }
        mixer.play(plain(vec![1000.0; 60], 100.0, 0.01));
        assert!(peak_after(&mut mixer, 400) > 5.0);
    }

    /// The gun sends its place as much from any distance.
    #[test]
    fn what_a_place_is_sent_drowns_nothing() {
        let mut mixer = Mixer::microphone();
        mixer.play(Voice {
            wave: vec![1000.0; 9600].into(),
            at: 0.0,
            into: Destination::Place([1.0; 3]),
        });
        mixer.play(plain(vec![0.1; 9600], 200.0, 1.0));
        mixer.render(&mut [[0.0; 2]; 400]);
        assert_eq!(mixer.playing.len(), 2);
    }

    #[test]
    fn what_a_loud_voice_drowns_is_let_go() {
        let mut mixer = Mixer::microphone();
        let mut hear = |gain: f32| {
            mixer.play(Voice {
                wave: vec![1.0; 9600].into(),
                at: 0.0,
                into: Destination::Ears([(0.0, [gain; 3]); 2]),
            });
            mixer.render(&mut [[0.0; 2]; BLOCK]);
            mixer.playing.len()
        };
        assert_eq!([1.0, 1e-5, 1e-2].map(&mut hear), [1, 1, 2]);
    }

    #[test]
    fn a_place_next_door_takes_over_from_another() {
        let mut mixer = Mixer::microphone();
        for number in [0, 1, 0] {
            mixer.enter_beyond(number, Place::new(&Room::OPEN));
        }
        mixer.render(&mut [[0.0; 2]; BLOCK]);
        assert_eq!((mixer.beyond.len(), mixer.spent.len()), (2, 1));
        for number in 0..2 * PLACES_BEYOND as u32 {
            mixer.enter_beyond(number, Place::new(&Room::OPEN));
            mixer.render(&mut [[0.0; 2]; BLOCK]);
        }
        assert_eq!(mixer.beyond.len(), PLACES_BEYOND);
        assert!((mixer.beyond.iter()).all(|b| b.number >= PLACES_BEYOND as u32));
    }

    fn hall() -> Place {
        let walls = [9.0, 9.0, 11.0, 11.0, 8.0, 1.7].map(Some);
        let around = boxed([0.0; 3], walls, Material::Concrete, Material::Concrete);
        Place::new(&Room::of(&around))
    }

    /// Through three doors one after the other, while the first place rings.
    #[test]
    fn a_place_left_behind_is_not_cut_off() {
        let mut mixer = Mixer::microphone();
        mixer.enter(hall());
        mixer.play(Voice {
            wave: click(),
            at: 100.0,
            into: Destination::Place([1.0; 3]),
        });
        let mut out = vec![[0.0f32; 2]; 48_000];
        mixer.render(&mut out[..14_400]);
        (0..PLACES).for_each(|_| mixer.enter(Place::new(&Room::OPEN)));
        mixer.render(&mut out[14_400..]);
        let loud = |from: usize| {
            let part = &out[from..from + 1_200];
            (part.iter().map(|x| x[0] * x[0]).sum::<f32>() / 1_200.0).sqrt()
        };
        assert!(loud(14_400) > 0.5 * loud(13_200));
        assert!(loud(18_000) > 0.05 * loud(13_200) && loud(26_000) == 0.0);
        assert_eq!((mixer.places.len(), mixer.spent.len()), (PLACES, 2));
    }

    /// The parts of two signals that are alike, `late` frames apart, by the
    /// frames of `out`.
    fn alike(out: &[[f32; 2]], late: usize) -> f32 {
        let (mut both, mut left, mut right) = (0.0, 0.0, 0.0);
        for (l, r) in out[late..].iter().zip(out) {
            both += l[0] * r[1];
            left += l[0] * l[0];
            right += r[1] * r[1];
        }
        both / (left * right).sqrt()
    }

    #[test]
    fn a_hall_behind_a_far_door_rings_from_there() {
        let heard = |out: Out| {
            let mut mixer = Mixer::microphone();
            mixer.enter_beyond(1, hall());
            mixer.play(Voice {
                // As long as a blast.
                wave: (0..200)
                    .map(|i| (i as f32 * 0.0314).sin())
                    .collect::<Vec<_>>()
                    .into(),
                at: 100.0,
                into: Destination::Beyond {
                    place: 1,
                    gains: [1.0; 3],
                    out,
                },
            });
            let mut out = vec![[0.0f32; 2]; 48_000];
            mixer.render(&mut out);
            out
        };
        let (ahead, right) = (0.0, 1.0);
        let near = |side| {
            let from = Bearing {
                side,
                way: [0.0; 3],
            };
            heard(Out { from, wide: 0.03 })
        };
        assert!(alike(&near(ahead), 0) > 0.95);
        let late = ((0.0875 / 343.0) * (1.0 + std::f32::consts::FRAC_PI_2) * 48_000.0) as usize;
        let sideways = near(right);
        assert!(alike(&sideways, late) > 0.8, "{}", alike(&sideways, late));
        let all_round = heard(Out {
            wide: 1.0,
            ..Out::default()
        });
        assert!(alike(&all_round, 0).abs() < 0.2);
        let energy = |out: &[[f32; 2]]| out.iter().flatten().map(|x| x * x).sum::<f32>();
        let ratio = energy(&near(ahead)) / energy(&all_round);
        assert!((0.8..1.25).contains(&ratio), "{ratio}");
    }

    #[test]
    fn small_rooms_ring_each_in_their_own_way() {
        let rings = |walls: [f32; 6]| {
            let concrete = Material::Concrete;
            let mut place = Place::new(&Room::of(&boxed(
                [0.0; 3],
                walls.map(Some),
                concrete,
                concrete,
            )));
            let mut out = vec![[0.0f32; 2]; 36_000 / BLOCK * BLOCK];
            for (i, block) in out.chunks_mut(BLOCK).enumerate() {
                place.add((i == 0).then_some(&[1.0; BLOCK]), block);
            }
            out.split_off(12_000)
        };
        let bathroom = rings([1.0, 1.0, 1.5, 1.5, 1.4, 1.6]);
        for other in [
            [1.0, 1.0, 21.0, 21.0, 1.4, 1.6],
            [2.0, 2.0, 2.5, 2.5, 1.4, 1.6],
        ] {
            let other = rings(other);
            let both: Vec<[f32; 2]> = (bathroom.iter().zip(&other))
                .map(|(a, b)| [a[0], b[0]])
                .collect();
            assert!(alike(&both, 0).abs() < 0.3, "{}", alike(&both, 0));
        }
    }

    #[test]
    fn a_place_goes_to_sleep_once_it_has_rung_out() {
        let around = boxed([0.0; 3], [Some(4.0); 6], Material::Brick, Material::Brick);
        let mut place = Place::new(&Room::of(&around));
        let mut block = [[0.0; 2]; BLOCK];
        place.add(Some(&[1.0; BLOCK]), &mut block);
        let mut heard = 0;
        while !place.asleep {
            place.add(None, &mut block);
            heard += BLOCK as u32;
            assert!(heard < 20 * OUTPUT_RATE);
        }
        assert!(heard > OUTPUT_RATE / 2, "{heard}");
    }

    /// Two guns in two places, the nearer heard first though it fired last.
    #[test]
    fn each_shot_rings_in_its_own_place() {
        let place = |half: f32| {
            Place::new(&Room::of(&boxed(
                [0.0; 3],
                [Some(half); 6],
                Material::Concrete,
                Material::Concrete,
            )))
        };
        let heard = |first: u32| {
            let mut mixer = Mixer::microphone();
            mixer.enter_beyond(1, place(6.0));
            mixer.enter_beyond(2, Place::new(&Room::OPEN));
            mixer.play(Voice {
                wave: click(),
                at: 9_000.0,
                into: Destination::Beyond {
                    place: first,
                    gains: [1.0; 3],
                    out: Out::default(),
                },
            });
            let mut out = vec![[0.0f32; 2]; 48_000];
            mixer.render(&mut out);
            out.iter().flatten().map(|x| x * x).sum::<f32>()
        };
        assert!(heard(1) > 0.0);
        assert_eq!(heard(2), 0.0);
        assert_eq!(heard(3), 0.0);
    }

    #[test]
    fn a_hushed_mixer_says_no_more() {
        let mut mixer = Mixer::new();
        mixer.enter(Place::new(&Room::of(&boxed(
            [0.0; 3],
            [Some(5.0); 6],
            Material::Concrete,
            Material::Concrete,
        ))));
        for (at, into) in [
            (100.0, Destination::Place([1.0; 3])),
            (9_000.0, Destination::Ears([(0.0, [1.0; 3]); 2])),
        ] {
            let wave = click();
            mixer.play(Voice { wave, at, into });
        }
        let mut out = vec![[0.0f32; 2]; 6_000];
        mixer.render(&mut out);
        mixer.hush();
        assert!(mixer.is_silent());
        mixer.render(&mut out);
        assert!(out[Mixer::FALL..].iter().flatten().all(|x| *x == 0.0));
    }

    #[test]
    fn hushed_in_slow_motion_it_does_not_click() {
        let steepest = |hush: fn(&mut Mixer)| {
            let mut mixer = Mixer::new();
            mixer.set_pace(0.155);
            let tone = |i: usize| (i as f32 * std::f32::consts::TAU * 200.0 / 48_000.0).sin();
            let wave: Wave = (0..9_600).map(tone).collect::<Vec<_>>().into();
            let into = Destination::Ears([(0.0, [1.0; 3]); 2]);
            mixer.play(Voice {
                wave,
                at: 0.0,
                into,
            });
            let mut out = vec![[0.0f32; 2]; 24_000];
            // One block each, as the device asks for them.
            let mut render = |mixer: &mut Mixer, from: usize, to: usize| {
                out[from..to]
                    .chunks_mut(480)
                    .for_each(|block| mixer.render(block));
            };
            render(&mut mixer, 0, 12_240);
            hush(&mut mixer);
            render(&mut mixer, 12_240, 24_000);
            assert!(out[12_239][0].abs() > 0.01, "{}", out[12_239][0]);
            assert_eq!(out[23_999], [0.0; 2]);
            let step = |w: &[[f32; 2]]| (w[1][0] - w[0][0]).abs();
            out[12_000..].windows(2).map(step).fold(0.0, f32::max) / out[12_239][0].abs()
        };
        assert!(steepest(Mixer::hush) < 0.02);
        assert!(steepest(Mixer::start_afresh) > 0.9);
    }

    /// The world slows down while a shot waits: it comes when it was to for the
    /// listener, and what comes of it as long after it as ever.
    #[test]
    fn a_shot_that_waits_is_not_held_up_by_slow_motion() {
        let heard = |is_due: bool| -> Vec<usize> {
            let mut mixer = Mixer::microphone();
            mixer.render(&mut vec![[0.0; 2]; 480]);
            let at = mixer.now() as f64 + 3_360.0;
            if is_due {
                mixer.expect(Due {
                    shot: 7,
                    at,
                    within: 3_840.0,
                });
            }
            for after in [0.0, 400.0] {
                let voice = plain(vec![1.0; 4], at + after, 1.0);
                mixer.play(Playing::from(voice).of(7));
            }
            mixer.set_pace(0.25);
            let mut out = vec![[0.0f32; 2]; 24_000];
            out.chunks_mut(480).for_each(|block| mixer.render(block));
            let loud = |x: &[f32; 2]| x[0].abs() > 0.4;
            let first = out.iter().position(loud).unwrap();
            let second = first + 400 + out[first + 400..].iter().position(loud).unwrap();
            vec![first, second]
        };
        let (late, in_time) = (heard(false), heard(true));
        assert!(late[0] > 12_000, "{late:?}");
        assert!((3_600..4_100).contains(&in_time[0]), "{in_time:?}");
        let apart = [&late, &in_time].map(|heard| heard[1] - heard[0]);
        assert!(apart[0].abs_diff(apart[1]) < 8, "{apart:?}");
    }

    /// Whenever a pause comes, what was still to be heard is so after it, as loud as
    /// without one and as far apart.
    #[test]
    fn a_pause_swallows_nothing() {
        for (pace, due) in (0..2_000)
            .step_by(90)
            .chain(118..124)
            .chain(476..484)
            .flat_map(|due| [(1.0, due), (0.25, due)])
        {
            let mut mixer = Mixer::microphone();
            mixer.set_pace(pace);
            mixer.render(&mut vec![[0.0; 2]; 9_600]);
            let at = (mixer.now() + due) as f64;
            for after in [0.0, 2_000.0] {
                mixer.play(plain(vec![1.0; 60], at + after, 1.0));
            }
            let mut out = vec![[0.0f32; 2]; 48_000];
            for (i, block) in out.chunks_mut(480).enumerate() {
                mixer.set_pace(if (1..20).contains(&i) { 0.0 } else { pace });
                mixer.render(block);
            }
            let is_loud = |x: &[f32; 2]| x[0] > 0.9;
            let first = out.iter().position(is_loud).unwrap();
            let long = (2_000.0 / pace) as usize;
            let next = first + long / 2 + out[first + long / 2..].iter().position(is_loud).unwrap();
            let paused = if first < 960 && next > 960 {
                19 * 480
            } else {
                0
            };
            assert!(
                (next - first).abs_diff(long + paused) < 1_000,
                "{pace}, {due}: {first}, {next}"
            );
        }
    }

    /// At a fifth of the pace 30 kHz in the air is a tone of 6 kHz, and
    /// nothing else.
    #[test]
    fn in_slow_motion_all_that_a_wave_holds_is_heard() {
        const PACE: f32 = 0.2;
        const SPAN: usize = 24_000;
        let heard = |world_hz: f32, hz: f32| {
            let turn = std::f32::consts::TAU * world_hz / (PER_FRAME * OUTPUT_RATE as f32);
            let wave: Vec<f32> = (0..48_000).map(|i| (turn * i as f32).sin()).collect();
            let mut mixer = Mixer::microphone();
            mixer.set_pace(PACE);
            mixer.render(&mut vec![[0.0; 2]; 9_600]);
            mixer.play(plain(wave, mixer.now() as f64, 1.0));
            let mut out = vec![[0.0f32; 2]; 9_600 + SPAN];
            mixer.render(&mut out);
            let turn = std::f64::consts::TAU * f64::from(hz) / f64::from(OUTPUT_RATE);
            let (mut re, mut im) = (0.0, 0.0);
            for (i, x) in out[9_600..].iter().enumerate() {
                let (sin, cos) = (turn * i as f64).sin_cos();
                re += f64::from(x[0]) * cos;
                im += f64::from(x[0]) * sin;
            }
            20.0 * (re.hypot(im) * 2.0 / SPAN as f64).log10()
        };
        for hz in [1_000.0, 10_000.0, 20_000.0, 30_000.0] {
            let level = heard(hz, PACE * hz);
            assert!(level.abs() < 2.5, "{hz} Hz comes out at {level} dB");
        }
        let folded = heard(30_000.0, PACE * 18_000.0);
        assert!(folded < -50.0, "{folded} dB");
    }

    #[test]
    fn a_hushed_place_starts_afresh() {
        let mut mixer = Mixer::microphone();
        mixer.enter_beyond(1, hall());
        mixer.play(a_shot_next_door(1, EAST));
        let mut out = vec![[0.0f32; 2]; 9_600];
        mixer.render(&mut out);
        mixer.hush();
        let mut late = a_shot_next_door(1, EAST);
        late.at = mixer.now() as f64 + 10.0;
        mixer.play(late);
        mixer.render(&mut out[..256]);
        assert!(out[..256].iter().flatten().all(|x| *x == 0.0));
    }

    #[test]
    fn in_slow_motion_a_voice_is_on_its_way_for_longer() {
        let mut mixer = Mixer::microphone();
        mixer.set_pace(0.25);
        let mut out = vec![[0.0f32; 2]; 48_000];
        mixer.render(&mut out[..9_600]);
        let at = mixer.now() + 2_400;
        mixer.play(Voice {
            wave: click(),
            at: at as f64,
            into: Destination::Ears([(0.0, [1.0; 3]); 2]),
        });
        mixer.render(&mut out[9_600..]);
        let peak = (0..out.len())
            .max_by(|a, b| out[*a][0].total_cmp(&out[*b][0]))
            .unwrap();
        // 50 ms of the world are 200 for the listener.
        assert!(
            peak.abs_diff(9_600 + 9_600 + 4 * crate::pace::DELAY) < 12,
            "{peak}"
        );
    }

    #[test]
    fn a_wave_ends_the_same_in_output_blocks_of_any_size() {
        let heard = |block: usize, pace: f32| {
            let mut wave = vec![0.0f32; 127];
            wave[126] = 1.0;
            let mut mixer = Mixer::microphone();
            mixer.set_pace(pace);
            let mut out = vec![[0.0f32; 2]; 1_200];
            mixer.render(&mut vec![[0.0; 2]; 9_600]);
            mixer.play(Voice {
                wave: wave.into(),
                at: mixer.now() as f64 + 10.25,
                into: Destination::Ears([(0.0, [1.0, 0.1, 0.05]); 2]),
            });
            out.chunks_mut(block).for_each(|out| mixer.render(out));
            out
        };
        for pace in [1.0, 0.25] {
            let whole = heard(480, pace);
            let top = whole.iter().fold(0.0f32, |top, f| top.max(f[0].abs()));
            for block in [1, 7, 441] {
                let off = (heard(block, pace).iter().zip(&whole))
                    .fold(0.0f32, |off, (a, b)| off.max((a[0] - b[0]).abs()));
                assert!(off < 0.02 * top, "{block}: {off} of {top}");
            }
        }
    }

    #[test]
    fn the_ears_are_as_far_apart_as_ever_at_the_pace_a_voice_comes_in() {
        let mut mixer = Mixer::microphone();
        let mut out = vec![[0.0f32; 2]; 48_000];
        mixer.render(&mut out[..4_800]);
        // Composed at the full pace, heard at a tenth of it.
        mixer.play(Voice {
            wave: click(),
            at: 6_000.0,
            into: Destination::Ears([(0.0, [1.0; 3]), (0.000_65, [1.0; 3])]),
        });
        mixer.set_pace(0.1);
        mixer.render(&mut out[4_800..]);
        let peak = |ear: usize| {
            (0..out.len())
                .max_by(|a, b| out[*a][ear].total_cmp(&out[*b][ear]))
                .unwrap()
        };
        let apart = peak(1) as i64 - peak(0) as i64;
        assert!((apart - 31).abs() <= 10, "{apart} frames");
    }

    #[test]
    fn a_voice_that_sounds_on_is_shaded_as_one_that_comes_in_at_the_new_pace() {
        let tone: Wave = (0..200_000)
            .map(|i| (std::f32::consts::TAU * i as f32 / 12.0).sin())
            .collect::<Vec<_>>()
            .into();
        let heard = |before: f32, after: f32| {
            let mut mixer = Mixer::microphone();
            mixer.set_pace(before);
            let mut out = vec![[0.0f32; 2]; 24_000];
            mixer.render(&mut out[..2_400]);
            mixer.play(Voice {
                wave: tone.clone(),
                at: 0.0,
                into: Destination::Head {
                    from: Bearing::new(EAST, EAST),
                    gains: [1.0; 3],
                    pace: before,
                },
            });
            mixer.render(&mut out[2_400..4_800]);
            mixer.set_pace(after);
            mixer.render(&mut out[4_800..]);
            [0, 1].map(|ear| {
                let energy: f32 = out[12_000..].iter().map(|f| f[ear] * f[ear]).sum();
                10.0 * energy.log10()
            })
        };
        for (before, after) in [(1.0, 0.7), (0.5, 0.25), (0.25, 0.5), (1.0, 0.95)] {
            let (stayed, came) = (heard(before, after), heard(after, after));
            for (stayed, came) in stayed.into_iter().zip(came) {
                assert!(
                    (stayed - came).abs() < 0.2,
                    "{before} to {after}: {stayed} against {came} dB"
                );
            }
        }
    }

    /// Two clicks in one wave, the second after the world has slowed down.
    #[test]
    fn the_head_stays_as_wide_while_the_world_slows_down() {
        for (pace, late) in [(0.25, 0.000_65), (0.7, 0.000_65), (0.155, 0.0)] {
            let mut mixer = Mixer::microphone();
            let mut wave = vec![0.0f32; 20_000];
            wave[100] = 1.0;
            wave[19_000] = 1.0;
            mixer.play(Voice {
                wave: wave.into(),
                at: 0.0,
                into: Destination::Ears([(0.0, [1.0; 3]), (late, [1.0; 3])]),
            });
            let mut out = vec![[0.0f32; 2]; 96_000];
            mixer.render(&mut out[..2_400]);
            mixer.set_pace(pace);
            mixer.render(&mut out[2_400..]);
            let peak = |ear: usize| {
                (2_400..out.len())
                    .max_by(|a, b| out[*a][ear].total_cmp(&out[*b][ear]))
                    .unwrap()
            };
            let apart = peak(1) as f32 - peak(0) as f32;
            let due = late * OUTPUT_RATE as f32;
            assert!(
                (apart - due).abs() <= 3.0,
                "{pace}: {apart} frames for {due}"
            );
        }
    }

    #[test]
    fn a_pause_stops_the_world_at_the_same_frame_however_it_is_asked_for() {
        let stops = |block: usize| {
            let mut mixer = Mixer::new();
            mixer.set_pace(0.25);
            mixer.render(&mut [[0.0; 2]; 132]);
            mixer.set_pace(0.0);
            let foreseen = mixer.after(2_048);
            let mut out = [[0.0; 2]; 2_048];
            out.chunks_mut(block).for_each(|out| mixer.render(out));
            assert_eq!(mixer.now(), foreseen, "blocks of {block}");
            foreseen
        };
        assert!(
            [1, 127, 480]
                .iter()
                .all(|block| stops(*block) == stops(2_048))
        );
    }

    /// Fired at the full pace and heard in slow motion, it is shaded as a sound
    /// that slow.
    #[test]
    fn the_head_shades_a_voice_as_it_comes_in() {
        let heard = |thought: f32| {
            let mut mixer = Mixer::microphone();
            let mut out = vec![[0.0f32; 2]; 48_000];
            mixer.set_pace(0.1);
            mixer.render(&mut out);
            mixer.play(Voice {
                wave: click(),
                at: mixer.now() as f64 + 100.0,
                into: Destination::Head {
                    from: Bearing::new([1.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
                    gains: [1.0; 3],
                    pace: thought,
                },
            });
            mixer.render(&mut out);
            out
        };
        assert_eq!(heard(1.0), heard(0.1));
    }

    /// How much louder it is on the right, dB.
    fn to_the_right(out: &[[f32; 2]]) -> f32 {
        let energy = |ear: usize| out.iter().map(|x| x[ear] * x[ear]).sum::<f32>();
        10.0 * (energy(1) / energy(0)).log10()
    }

    const EAST: Vec3 = [1.0, 0.0, 0.0];
    const WEST: Vec3 = [-1.0, 0.0, 0.0];

    /// They turn round while it is on its way.
    #[test]
    fn a_voice_comes_from_where_it_is_when_it_comes() {
        let heard = |thought: Vec3, turned: Option<Vec3>| {
            let mut mixer = Mixer::microphone();
            mixer.play(Voice {
                wave: click(),
                at: 9_000.0,
                into: Destination::Head {
                    from: Bearing::new(EAST, thought),
                    gains: [1.0; 3],
                    pace: 1.0,
                },
            });
            let mut out = vec![[0.0f32; 2]; 12_000];
            mixer.render(&mut out[..4_800]);
            if let Some(right) = turned {
                mixer.face(right);
            }
            mixer.render(&mut out[4_800..]);
            out
        };
        assert!(to_the_right(&heard(EAST, None)) > 3.0);
        assert!(to_the_right(&heard(EAST, Some(WEST))) < -3.0);
        assert_eq!(heard(EAST, Some(WEST)), heard(WEST, None));
    }

    fn a_shot_next_door(place: u32, way: Vec3) -> Voice {
        Voice {
            wave: click(),
            at: 100.0,
            into: Destination::Beyond {
                place,
                gains: [1.0; 3],
                out: Out {
                    from: Bearing::new(way, EAST),
                    wide: 0.03,
                },
            },
        }
    }

    #[test]
    fn a_ringing_place_turns_and_slows_with_the_world() {
        let heard = |right: Vec3, before: f32, after: f32| {
            let mut mixer = Mixer::microphone();
            mixer.enter_beyond(1, hall());
            mixer.set_pace(before);
            let mut out = vec![[0.0f32; 2]; 48_000];
            mixer.render(&mut out[..1]);
            mixer.play(a_shot_next_door(1, EAST));
            mixer.render(&mut out[..12_000]);
            mixer.set_pace(after);
            mixer.face(right);
            mixer.render(&mut out[12_000..]);
            out.split_off(24_000)
        };
        // Frames by which the left ear is behind.
        let behind =
            |out: &[[f32; 2]]| (0..300).max_by(|a, b| alike(out, *a).total_cmp(&alike(out, *b)));
        for (before, after) in [(1.0, 1.0), (1.0, 0.155), (0.155, 0.155), (0.155, 1.0)] {
            let behind = behind(&heard(EAST, before, after)).unwrap();
            assert!((25..=45).contains(&behind), "{behind}: {before} to {after}");
        }
        let (stayed, turned) = (heard(EAST, 1.0, 1.0), heard(WEST, 1.0, 1.0));
        let sum = to_the_right(&stayed) + to_the_right(&turned);
        assert!(to_the_right(&stayed) > 3.0 && sum.abs() < 1.0, "{sum}");
    }

    #[test]
    fn a_ringing_place_stays_where_it_is_while_the_pace_changes() {
        for (before, after) in [(1.0, 0.25), (0.25, 1.0)] {
            let mut mixer = Mixer::microphone();
            mixer.enter_beyond(1, hall());
            mixer.set_pace(before);
            let mut out = vec![[0.0f32; 2]; 24_000];
            mixer.render(&mut out[..1]);
            mixer.play(a_shot_next_door(1, EAST));
            mixer.render(&mut out[..12_000]);
            mixer.set_pace(after);
            mixer.render(&mut out[12_000..]);
            for from in [12_240, 12_480, 12_720] {
                let out = &out[from..from + 960];
                let behind = (0..120)
                    .max_by(|a, b| alike(out, *a).total_cmp(&alike(out, *b)))
                    .unwrap();
                assert!(
                    (25..=40).contains(&behind),
                    "{before} to {after}, {from}: {behind}"
                );
            }
        }
    }

    #[test]
    fn a_place_that_rings_on_is_not_the_one_to_go() {
        let mut mixer = Mixer::microphone();
        let most = PLACES_BEYOND as u32;
        for number in (0..most).chain(most + 1..most + 1 + LEAVING as u32 + 1) {
            mixer.enter_beyond(number, hall());
        }
        mixer.play(a_shot_next_door(0, EAST));
        let mut out = vec![[0.0f32; 2]; 12_000];
        mixer.render(&mut out);
        assert!(out.iter().flatten().any(|x| x.abs() > 1e-3));
    }

    #[test]
    fn how_much_of_the_world_comes_next_is_known_beforehand() {
        let mut mixer = Mixer::new();
        let mut out = vec![[0.0f32; 2]; 700];
        for (pace, count) in [(1.0, 480), (0.1, 480), (0.1, 700), (0.6, 13), (1.0, 700)] {
            mixer.set_pace(pace);
            let after = mixer.after(count);
            mixer.render(&mut out[..count]);
            assert_eq!(mixer.now(), after, "{count} at {pace}");
        }
    }

    #[test]
    fn a_pause_does_not_bring_the_tail_up() {
        let tail = |pause: usize| {
            let mut mixer = Mixer::new();
            let wave: Vec<f32> = (0..96_000)
                .map(|i| if i < 400 { 100.0 } else { 0.01 } * (i as f32 * 0.05).sin())
                .collect();
            mixer.play(Voice {
                wave: wave.into(),
                at: 100.0,
                into: Destination::Ears([(0.0, [1.0; 3]); 2]),
            });
            let mut out = vec![[0.0f32; 2]; 9_600];
            mixer.render(&mut out);
            mixer.set_pace(0.0);
            (0..pause).for_each(|_| mixer.render(&mut out));
            mixer.set_pace(1.0);
            mixer.render(&mut out);
            out[4_800..].iter().map(|x| x[0] * x[0]).sum::<f32>()
        };
        let louder = 10.0 * (tail(25) / tail(1)).log10();
        assert!(louder.abs() < 0.1, "{louder} dB");
    }

    /// Held down for no longer than a blast is at full pace, the gain would
    /// come up within a slowed one.
    #[test]
    fn a_slowed_blast_keeps_its_shape() {
        let blast: Vec<f32> = (0..600)
            .map(|i| {
                let t = i as f32 / 60.0;
                4_000.0 * (1.0 - t) * (-t).exp()
            })
            .collect();
        for pace in [1.0f32, 0.5, 0.2] {
            let render = |mut mixer: Mixer| {
                mixer.set_pace(pace);
                let mut out = vec![[0.0f32; 2]; 24_000];
                mixer.render(&mut out[..4_800]);
                mixer.play(Voice {
                    wave: blast.clone().into(),
                    at: (mixer.now() + 480) as f64,
                    into: Destination::Ears([(0.0, [1.0; 3]); 2]),
                });
                mixer.render(&mut out[4_800..]);
                out.into_iter().map(|x| x[0]).collect::<Vec<f32>>()
            };
            let (played, wave) = (render(Mixer::new()), render(Mixer::microphone()));
            let start = 4_800 + (470.0 / pace) as usize;
            let long = (200.0 / pace) as usize;
            let mut bass = crate::ears::Bass::default();
            let wave: Vec<f32> = wave.iter().map(|x| bass.with([*x; 2])[0]).collect();
            let wave = &wave[start..start + long];
            let played = &played[start + crate::ears::DELAY..][..long];
            let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
            let gain = dot(played, wave) / dot(wave, wave);
            let bent: f32 = (played.iter().zip(wave))
                .map(|(p, w)| (p - gain * w).powi(2))
                .sum();
            let bent = 10.0 * (bent / dot(played, played)).log10();
            assert!(bent < -18.0, "{pace}: {bent} dB");
        }
    }

    #[test]
    fn nothing_passes_full_scale() {
        let mut mixer = Mixer::new();
        for i in 0..40 {
            let wave: Wave = vec![20_000.0; 60].into();
            mixer.play(Voice {
                wave,
                at: 100.0 + f64::from(i),
                into: Destination::Ears([(0.0, [1.0; 3]); 2]),
            });
        }
        let mut out = vec![[0.0f32; 2]; 4000];
        mixer.render(&mut out);
        assert!(
            out.iter()
                .flatten()
                .all(|x| x.is_finite() && x.abs() <= 0.9)
        );
    }
}
