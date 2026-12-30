//! Adds up the arriving waves for two ears, lets the place ring, and fits
//! the 100 dB between a slide and a rifle into what a loudspeaker can play.
//!
//! [`Mixer::render`] neither allocates nor frees: what it is done with waits
//! in [`Mixer::spent`] for another thread to drop.

use std::sync::Arc;

use crate::air;
use crate::room::{RINGS_AFTER, Room};

/// Frames a second played; waves are kept at twice this.
pub const OUTPUT_RATE: u32 = 48_000;
const PER_FRAME: f32 = 2.0;
const MOST_VOICES: usize = 192;
const PLACES: usize = 3;

/// One wave on its way to the listener.
#[derive(Clone)]
pub struct Voice {
    pub wave: Arc<[f32]>,
    /// The frame it arrives at.
    pub at: f64,
    pub into: Destination,
}

#[derive(Clone, Copy, Debug)]
pub enum Destination {
    /// Each ear's lateness in seconds and gain per band.
    Ears([(f32, [f32; 3]); 2]),
    /// The reverberation of the place.
    Place([f32; 3]),
    /// That of the place the gun is in, heard from outside it: how strongly
    /// it is set ringing for the listener, and each ear's share of it.
    Beyond([f32; 3], [[f32; 3]; 2]),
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
            for (b, wanted) in wanted.into_iter().enumerate() {
                gains[b] *= wanted / size(gains, self.tones[b]).max(1e-12);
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

struct Playing {
    voice: Voice,
    bands: [Bands; 2],
}

pub struct Mixer {
    now: u64,
    crossover: Crossover,
    playing: Vec<Playing>,
    /// The place the listener is in, last; the ones they left ring out.
    places: Vec<Place>,
    /// The same of the places heard from outside.
    beyond: Vec<Beyond>,
    send: Vec<f32>,
    send_beyond: Vec<f32>,
    /// `None` to put out the pressure itself, in pascals.
    ears: Option<Ears>,
    /// Waves and places finished with, to be dropped by another thread.
    pub spent: Vec<Spent>,
}

pub enum Spent {
    Wave(Arc<[f32]>),
    Place(Place),
}

impl Default for Mixer {
    fn default() -> Self {
        Self::new()
    }
}

impl Mixer {
    pub fn new() -> Self {
        Self {
            now: 0,
            crossover: Crossover::at(f64::from(OUTPUT_RATE)),
            playing: Vec::with_capacity(MOST_VOICES),
            places: Vec::with_capacity(PLACES + 1),
            beyond: Vec::with_capacity(PLACES + 1),
            send: vec![0.0; BLOCK],
            send_beyond: vec![0.0; BLOCK],
            ears: Some(Ears::new()),
            spent: Vec::with_capacity(4 * MOST_VOICES),
        }
    }

    /// A microphone rather than a listener: what it puts out are pascals.
    pub fn microphone() -> Self {
        Self {
            ears: None,
            ..Self::new()
        }
    }

    /// The frame the next [`Self::render`] starts with.
    pub fn now(&self) -> u64 {
        self.now
    }

    /// Whether anything is left to hear.
    pub fn is_silent(&self) -> bool {
        self.playing.is_empty()
            && self.places.iter().all(|p| p.asleep)
            && self.beyond.iter().all(|b| b.place.asleep)
    }

    /// Takes a voice unless there are too many already.
    pub fn play(&mut self, mut voice: Voice) {
        let fit = |gains: &mut [f32; 3]| *gains = self.crossover.fit(*gains);
        match &mut voice.into {
            Destination::Ears(ears) => ears.iter_mut().for_each(|(_, gains)| fit(gains)),
            Destination::Place(gains) => fit(gains),
            Destination::Beyond(gains, ears) => {
                fit(gains);
                ears.iter_mut().for_each(fit);
            }
        }
        if self.playing.len() < MOST_VOICES {
            self.playing.push(Playing {
                voice,
                bands: [Bands::default(); 2],
            });
        } else {
            self.discard(Spent::Wave(voice.wave));
        }
    }

    /// Moves the listener to another place; the last one goes on ringing.
    pub fn enter(&mut self, place: Place) {
        if self.places.len() == PLACES {
            let left = self.places.remove(0);
            self.discard(Spent::Place(left));
        }
        self.places.push(place);
    }

    /// The place guns are heard in from outside from now on; the last one goes
    /// on ringing.
    pub fn enter_beyond(&mut self, place: Place) {
        if self.beyond.len() == PLACES {
            let left = self.beyond.remove(0);
            self.discard(Spent::Place(left.place));
        }
        self.beyond.push(Beyond::new(place));
    }

    fn discard(&mut self, spent: Spent) {
        // Full only if nobody collects; dropping here is then the lesser evil.
        if self.spent.len() < self.spent.capacity() {
            self.spent.push(spent);
        }
    }

    pub fn render(&mut self, out: &mut [[f32; 2]]) {
        for block in out.chunks_mut(BLOCK) {
            block.fill([0.0; 2]);
            self.send[..block.len()].fill(0.0);
            self.send_beyond[..block.len()].fill(0.0);
            for playing in &mut self.playing {
                let send = if let Destination::Beyond(_, ears) = playing.voice.into {
                    let arrived = playing.voice.at < (self.now + block.len() as u64) as f64;
                    if let (true, Some(beyond)) = (arrived, self.beyond.last_mut()) {
                        beyond.towards = ears;
                    }
                    &mut self.send_beyond
                } else {
                    &mut self.send
                };
                playing.add(self.now, &self.crossover, block, send);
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
            let newest = self.beyond.len().wrapping_sub(1);
            for (i, beyond) in self.beyond.iter_mut().enumerate() {
                let send = (i == newest).then_some(&self.send_beyond[..block.len()]);
                beyond.add(send, &self.crossover, block);
            }
            if let Some(ears) = &mut self.ears {
                ears.hear(block);
            }
            self.now = end;
        }
    }
}

const BLOCK: usize = 128;

impl Playing {
    fn is_over(&self, now: u64) -> bool {
        const LATEST_EAR: f64 = 64.0;
        now as f64
            > self.voice.at + LATEST_EAR + self.voice.wave.len() as f64 / f64::from(PER_FRAME)
    }

    fn add(&mut self, now: u64, crossover: &Crossover, block: &mut [[f32; 2]], send: &mut [f32]) {
        if (now + block.len() as u64) as f64 <= self.voice.at {
            return;
        }
        let begin = (now as f64 - self.voice.at) as f32 * PER_FRAME;
        let wave = &self.voice.wave[..];
        let bands = &mut self.bands;
        match self.voice.into {
            Destination::Ears(ears) => {
                for (ear, (late, gains)) in ears.into_iter().enumerate() {
                    let begin = begin - late * OUTPUT_RATE as f32 * PER_FRAME;
                    read(wave, begin, block.len(), |i, x| {
                        block[i][ear] += crossover.weigh(&mut bands[ear], x, gains);
                    });
                }
            }
            Destination::Place(gains) | Destination::Beyond(gains, _) => {
                read(wave, begin, block.len(), |i, x| {
                    send[i] += crossover.weigh(&mut bands[0], x, gains)
                });
            }
        }
    }
}

/// Hands `frames` frames of `wave` from sample `begin` on to `each`, with
/// what lies between the frames averaged in so that it doesn't alias.
fn read(wave: &[f32], begin: f32, frames: usize, mut each: impl FnMut(usize, f32)) {
    let whole = begin.floor();
    let part = begin - whole;
    let at = |i: i64| {
        usize::try_from(i)
            .ok()
            .and_then(|i| wave.get(i))
            .copied()
            .unwrap_or(0.0)
    };
    let first = whole as i64;
    let last = first + 2 * frames as i64 + 2;
    if last < 0 || first - 2 > wave.len() as i64 {
        return;
    }
    let taps = [
        0.25 * (1.0 - part),
        0.5 - 0.25 * part,
        0.25 + 0.25 * part,
        0.25 * part,
    ];
    for i in 0..frames {
        let k = first + 2 * i as i64 - 1;
        each(
            i,
            taps[0] * at(k) + taps[1] * at(k + 1) + taps[2] * at(k + 2) + taps[3] * at(k + 3),
        );
    }
}

const LINES: usize = 16;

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
    energy: f32,
    asleep: bool,
}

/// A place heard from outside, as from where its sound gets out.
struct Beyond {
    place: Place,
    /// Each ear's gains, and those of the shot heard last, which they follow.
    ears: [[f32; 3]; 2],
    towards: [[f32; 3]; 2],
    bands: [Bands; 2],
}

impl Beyond {
    fn new(place: Place) -> Self {
        Self {
            place,
            ears: [[0.0; 3]; 2],
            towards: [[0.0; 3]; 2],
            bands: [Bands::default(); 2],
        }
    }

    fn add(&mut self, send: Option<&[f32]>, crossover: &Crossover, block: &mut [[f32; 2]]) {
        /// Of the way to new gains, a block.
        const FOLLOWS: f32 = 0.2;
        if self.place.asleep {
            self.ears = self.towards;
        }
        for (now, wanted) in (self.ears.iter_mut().flatten()).zip(self.towards.iter().flatten()) {
            *now += FOLLOWS * (wanted - *now);
        }
        let mut heard = [[0.0; 2]; BLOCK];
        self.place.add(send, &mut heard[..block.len()]);
        if self.place.asleep {
            return;
        }
        for (frame, heard) in block.iter_mut().zip(heard) {
            for ear in 0..2 {
                frame[ear] += crossover.weigh(&mut self.bands[ear], heard[ear], self.ears[ear]);
            }
        }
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
        let crossing = (room.mean_path / air::SOUND_SPEED as f32).clamp(0.012, LONGEST);
        std::array::from_fn(|i| {
            // Golden-ratio spacing: no two lengths share an echo. Longer than
            // the way between walls, whose first echoes are heard on their
            // own: the more delay in all, the denser the resonances and the
            // less a long tail sounds of metal.
            let spread = 0.5 + 2.0 * ((i as f32 + 0.5) * 0.618_034).fract();
            ((crossing * spread * rate) as usize | 1).max(31)
        })
    }

    /// How long sound takes round the lines, s: it has to be sent this much
    /// before it is to ring.
    pub fn head_start(room: &Room) -> f32 {
        let lengths = Self::lengths(room);
        lengths.iter().sum::<usize>() as f32 / LINES as f32 / OUTPUT_RATE as f32
    }

    pub fn new(room: &Room) -> Self {
        let rate = OUTPUT_RATE as f32;
        let crossover = Crossover::at(f64::from(OUTPUT_RATE));
        let lengths = Self::lengths(room);
        let mean_length = Self::head_start(room);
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
        Self {
            gains: crossover.fit(std::array::from_fn(|b| {
                (room.ringing[b] * 13.8 * mean_length / decay[b]).sqrt()
            })),
            crossover,
            lines: lines.into(),
            sent: Bands::default(),
            energy: 0.0,
            asleep: true,
        }
    }

    fn add(&mut self, send: Option<&[f32]>, block: &mut [[f32; 2]]) {
        const QUIET: f32 = 1e-9;
        if send.is_some_and(|s| s.iter().any(|x| *x != 0.0)) {
            self.asleep = false;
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
            for (l, x) in x.iter().enumerate() {
                // Two rows of a Hadamard matrix: the ears get unrelated sums.
                frame[0] += if l & 1 == 0 { *x } else { -*x };
                frame[1] += if l & 2 == 0 { *x } else { -*x };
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
        self.energy = loudest.max(self.energy * 0.9);
        if self.energy < QUIET.sqrt() && send.is_none_or(|s| s.iter().all(|x| *x == 0.0)) {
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

/// From pascals to a loudspeaker, in the two steps an ear takes. How loud
/// the last tenth of a second was sets the level, quickly down and slowly up
/// again, so that a room still dies away as it should after a shot; and the
/// millisecond of the blast itself, 20 dB above that, is held to full scale.
struct Ears {
    ahead: [[f32; 2]; LOOKAHEAD],
    at: usize,
    /// Mean square over the ear's integration time, Pa^2.
    energy: f32,
    /// What the ear has adapted to, dB.
    level: f32,
    sense: f32,
    /// Pa.
    peak: f32,
    limit: f32,
}

const LOOKAHEAD: usize = 48;

impl Ears {
    const INTEGRATION: f32 = 0.035;
    /// The level played at [`Self::LOUDEST`], and how the ones below follow.
    const LOUDEST_DB: f32 = 142.0;
    const LOUDEST: f32 = 0.30;
    const RATIO: f32 = 2.5;
    const LINEAR_BELOW_DB: f32 = 85.0;
    const RECOVERY_DB_PER_S: f32 = 14.0;
    const PEAK_HOLD: f32 = 0.006;
    const CEILING: f32 = 0.92;

    fn new() -> Self {
        let quiet = Self::LINEAR_BELOW_DB;
        Self {
            ahead: [[0.0; 2]; LOOKAHEAD],
            at: 0,
            energy: 0.0,
            level: quiet,
            sense: Self::sense(quiet),
            peak: 0.0,
            limit: 1.0,
        }
    }

    /// Output per pascal when adapted to `db`.
    fn sense(db: f32) -> f32 {
        let db = db.max(Self::LINEAR_BELOW_DB);
        Self::LOUDEST * 10f32.powf((db - Self::LOUDEST_DB) / Self::RATIO / 20.0)
            / (20e-6 * 10f32.powf(db / 20.0))
    }

    fn hear(&mut self, block: &mut [[f32; 2]]) {
        const EVERY: usize = 8;
        const ATTACK: f32 = 0.12;
        const RATE: f32 = OUTPUT_RATE as f32;
        let forget = 1.0 / (Self::INTEGRATION * RATE);
        let release = (-1.0 / (Self::PEAK_HOLD * RATE)).exp();
        let recover = Self::RECOVERY_DB_PER_S * EVERY as f32 / RATE;
        let mut target = self.sense;
        for (i, frame) in block.iter_mut().enumerate() {
            self.energy +=
                forget * (0.5 * (frame[0] * frame[0] + frame[1] * frame[1]) - self.energy);
            if i % EVERY == 0 {
                let now = 10.0 * (self.energy.max(1e-12) / 4e-10).log10();
                self.level = now.max(self.level - recover).max(Self::LINEAR_BELOW_DB);
                target = Self::sense(self.level);
            }
            self.sense += ATTACK * (target - self.sense);
            self.peak = (self.peak * release).max(frame[0].abs().max(frame[1].abs()));
            self.limit +=
                ATTACK * (Self::CEILING / (self.peak * self.sense).max(Self::CEILING) - self.limit);
            let heard = std::mem::replace(&mut self.ahead[self.at], *frame);
            self.at = (self.at + 1) % LOOKAHEAD;
            *frame = heard.map(|p| soft(p * self.sense * self.limit));
        }
    }
}

/// Straight to 0.8, then bends so that nothing passes 1.
fn soft(x: f32) -> f32 {
    const KNEE: f32 = 0.8;
    let over = x.abs() - KNEE;
    if over <= 0.0 {
        x
    } else {
        x.signum() * (KNEE + (1.0 - KNEE) * (over / (1.0 - KNEE)).tanh())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acoustics::{Material, boxed};

    fn click() -> Arc<[f32]> {
        [0.0, 50.0, 100.0, 50.0, 0.0].into()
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
        assert!(peak(0).abs_diff(301 + LOOKAHEAD) <= 1, "{}", peak(0));
        assert!((peak(1) - peak(0)).abs_diff(24) <= 1);
        assert!(mixer.is_silent());
        assert_eq!(mixer.spent.len(), 1);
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
        let late = moment / energy - 0.02 - Place::head_start(&room);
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

    /// A hall's tail must fall after the shot, never swell.
    #[test]
    fn a_dying_room_never_swells() {
        let mut ears = Ears::new();
        let mut heard = vec![];
        for i in 0..300 {
            let mut block = [[0.0f32; 2]; BLOCK];
            for (k, frame) in block.iter_mut().enumerate() {
                let t = (i * BLOCK + k) as f32 / OUTPUT_RATE as f32;
                let blast = if t < 0.0003 { 1500.0 } else { 0.0 };
                *frame = [blast + 40.0 * 10f32.powf(-3.0 * t / 2.0) * (2500.0 * t).sin(); 2];
            }
            ears.hear(&mut block);
            heard.push(block.iter().map(|f| f[0] * f[0]).sum::<f32>());
        }
        let mean = |from: usize| heard[from..from + 40].iter().sum::<f32>();
        let levels: Vec<f32> = (1..7).map(|i| mean(i * 40)).collect();
        assert!(levels.windows(2).all(|w| w[1] < w[0]), "{levels:?}");
    }

    #[test]
    fn nothing_passes_full_scale() {
        let mut mixer = Mixer::new();
        for i in 0..40 {
            let wave: Arc<[f32]> = vec![20_000.0; 60].into();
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
                .all(|x| x.is_finite() && x.abs() <= 1.0)
        );
    }
}
