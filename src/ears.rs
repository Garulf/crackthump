//! From pascals to a loudspeaker, in the two steps an ear takes. How loud the
//! last tenth of a second was sets the level, down at once and up again within
//! a few tenths, so that the echo of a shot is heard for as long as the place
//! has one; and the millisecond of the blast itself, 20 dB above that, is held
//! under full scale. Between the two the bass comes up by what an ear loses of
//! it at the level of a loudspeaker.
//!
//! The gain is down before a blast arrives and stays where it is until the
//! blast is over, so that the wave comes out smaller but in its own shape.

use crate::mixer::OUTPUT_RATE;
use crate::taps::weighed;

const RATE: f32 = OUTPUT_RATE as f32;
/// How long the gain takes to come down, frames.
const RAMP: usize = 96;
/// How long it stays down after a peak, frames: about the length of a rifle's
/// blast, at the slowest pace [`SLOWEST`] times as long.
const HOLD: usize = 96;
const SLOWEST: usize = 10;
const LONGEST: usize = RAMP + 1 + HOLD * SLOWEST;
/// How often the level is taken, frames.
const EVERY: usize = 8;
/// Peaks between two frames are found from this many round them.
const TAPS: usize = 12;
const BETWEEN: usize = 3;
/// How much later everything comes out than it went in, frames.
pub const DELAY: usize = RAMP - 1 + TAPS / 2;

pub struct Ears {
    volume: f32,
    /// Of the world that is heard.
    pace: f32,
    /// Frames until the level is taken again.
    until: usize,
    ceiling: f32,
    /// Mean square over the ear's integration time, Pa^2.
    energy: f32,
    /// The same over the last instant, Pa^2.
    instant: f32,
    /// What the ear has adapted to, dB.
    level: f32,
    /// The least it has heard of what it hears, and of what was played, dB.
    least: f32,
    floor: f32,
    /// The loudest of the last instants, below nothing.
    quietest: Lowest,
    /// Output per pascal at that level.
    sense: f32,
    bass: Bass,
    late: Late,
    between: [[f32; TAPS]; BETWEEN],
    allowed: Lowest,
    gain: f32,
    ramp: Ramp,
}

impl Ears {
    const INTEGRATION: f32 = 0.035;
    /// A blast is over this soon, s: what comes behind it is told
    /// from it by the level over so long.
    const INSTANT: f32 = 0.005;
    /// The level played at [`Self::LOUDEST`], and how the ones below follow.
    const LOUDEST_DB: f32 = 142.0;
    const LOUDEST: f32 = 0.504;
    const RATIO: f32 = 2.5;
    const LINEAR_BELOW_DB: f32 = 85.0;
    /// How fast the ear gets its hearing back, s: with the integration time the
    /// 0.07 s that the muscles of the middle ear take to let go after a gunshot.
    /// Forward masking is over about as soon.
    const RECOVERY: f32 = 0.07 - Self::INTEGRATION;
    /// How much quieter everything is played for each dB the ear has adapted by.
    const TAKEN: f32 = 1.0 - 1.0 / Self::RATIO;
    /// So fast may all come up again, dB/s of the world: nobody hears an echo swell
    /// by that, and someone far away is not hushed for long after a shot.
    const CREEPS: f32 = 16.0;
    const RELEASE: f32 = 0.003;
    /// 1 dB below full scale.
    const CEILING: f32 = 0.891;

    pub fn new() -> Self {
        let quiet = Self::LINEAR_BELOW_DB;
        Self {
            volume: 1.0,
            pace: 1.0,
            until: 0,
            ceiling: Self::CEILING,
            energy: 0.0,
            instant: 0.0,
            level: quiet,
            least: quiet,
            floor: f32::MAX,
            quietest: Lowest::over(Self::held(1.0)),
            sense: Self::sense(quiet),
            bass: Bass::default(),
            late: Late::new(),
            between: std::array::from_fn(|i| interpolator((i + 1) as f64 / (BETWEEN + 1) as f64)),
            allowed: Lowest::over(RAMP + 1 + HOLD),
            gain: Self::sense(quiet),
            ramp: Ramp::at(Self::sense(quiet)),
        }
    }

    /// As if nothing had been heard yet.
    pub fn forget(&mut self) {
        let volume = self.volume;
        *self = Self::new();
        self.set_volume(volume);
    }

    /// Louder than 1 brings up what is quiet, never the peaks.
    pub fn set_volume(&mut self, volume: f32) {
        /// From nothing at all the gain could not rise again.
        const NOTHING: f32 = 1e-5;
        let volume = volume.max(NOTHING);
        self.volume = volume;
        self.ceiling = Self::CEILING * volume.min(1.0);
    }

    /// In slow motion a blast is longer, and so is the time that its peak holds the
    /// gain down: one that moved within the wave would bend it. The ear itself is
    /// no part of the world and adapts as fast as ever.
    pub fn set_pace(&mut self, pace: f32) {
        self.pace = pace;
        self.quietest.window = Self::held(pace);
        self.allowed.window = RAMP + 1 + (HOLD as f32 / pace).min((HOLD * SLOWEST) as f32) as usize;
    }

    /// For how many times [`EVERY`] frames a sound counts as loud as it was: longer
    /// than the pauses in a flutter, and than half a wave slowed down.
    fn held(pace: f32) -> usize {
        const HELD: f32 = 0.020;
        const LONGEST_HELD: f32 = 0.060;
        ((HELD / pace).min(LONGEST_HELD) * RATE) as usize / EVERY
    }

    /// Output per pascal when adapted to `db`.
    fn sense(db: f32) -> f32 {
        let db = db.max(Self::LINEAR_BELOW_DB);
        Self::LOUDEST * 10f32.powf((db - Self::LOUDEST_DB) / Self::RATIO / 20.0)
            / (20e-6 * 10f32.powf(db / 20.0))
    }

    /// The level to adapt to, dB, [`EVERY`] frames later, with `now` heard at this
    /// instant and `lately` over the ear's integration time.
    /// For an ear that recovers meanwhile, what dies away in the world would swell:
    /// it comes back over the least that was played only at [`Self::CREEPS`].
    fn adapted(&mut self, now: f32, lately: f32) -> f32 {
        /// What comes this far out of what dies away is another sound, dB.
        const ANOTHER: f32 = 8.0;
        /// Whatever becomes of what is below this, nobody hears it, dB.
        const UNHEARD: f32 = 45.0;
        const SECONDS: f32 = EVERY as f32 / RATE;
        let held = -self.quietest.with(-now);
        if lately >= self.level || held > self.least + ANOTHER || held < UNHEARD {
            self.least = held;
            self.floor = f32::MAX;
        }
        self.least = self.least.min(held);
        self.floor += Self::CREEPS * self.pace * SECONDS;
        let recovered = self.level + SECONDS / Self::RECOVERY * (lately - self.level);
        let swells_below = ((held - self.floor) / Self::TAKEN).min(self.level);
        let level = lately
            .max(recovered)
            .max(swells_below)
            .max(Self::LINEAR_BELOW_DB);
        self.floor = self.floor.min(held - Self::TAKEN * level);
        level
    }

    pub fn hear(&mut self, block: &mut [[f32; 2]]) {
        const FORGET: f32 = 1.0 / (Ears::INTEGRATION * RATE);
        const SOON: f32 = 1.0 / (Ears::INSTANT * RATE);
        let decibels = |energy: f32| 10.0 * (energy.max(1e-12) / 4e-10).log10();
        let release = (self.pace / (Self::RELEASE * RATE)).exp();
        for frame in block {
            let power = 0.5 * (frame[0] * frame[0] + frame[1] * frame[1]);
            self.energy += FORGET * (power - self.energy) + NEXT_TO_NOTHING;
            self.instant += SOON * (power - self.instant) + NEXT_TO_NOTHING;
            if self.until == 0 {
                self.until = EVERY;
                let (now, lately) = (decibels(self.instant), decibels(self.energy));
                self.level = self.adapted(now, lately);
                self.sense = Self::sense(self.level) * self.volume;
            }
            self.until -= 1;
            self.late.push(self.bass.with(*frame));
            let peak = self.late.peak(&self.between);
            let allowed = self
                .allowed
                .with(self.sense.min(self.ceiling / peak.max(1e-9)));
            self.gain = allowed.min(self.gain * release);
            let gain = self.ramp.with(self.gain);
            *frame = self.late.back(DELAY).map(|p| p * gain);
        }
    }
}

/// In silence nothing may shrink to where sums take the processor a hundred times
/// as long, Pa or Pa^2.
const NEXT_TO_NOTHING: f32 = 1e-20;

/// Bass is heard far less well at the level of a loudspeaker than at that of a
/// gunshot: brings up what the ear loses between 100 and 75 phon (ISO 226).
#[derive(Default)]
pub(crate) struct Bass {
    low: [f32; 2],
}

impl Bass {
    const BELOW_HZ: f32 = 82.0;
    const MORE: f32 = 3.2;

    pub(crate) fn with(&mut self, frame: [f32; 2]) -> [f32; 2] {
        const POLE: f32 = std::f32::consts::TAU * Bass::BELOW_HZ / RATE;
        std::array::from_fn(|ear| {
            let low = self.low[ear] + POLE * (frame[ear] - self.low[ear]);
            self.low[ear] = if low.abs() < NEXT_TO_NOTHING {
                0.0
            } else {
                low
            };
            frame[ear] + Self::MORE * self.low[ear]
        })
    }
}

/// The last frames, each ear's in a row, written twice so that any few of
/// them lie together.
struct Late {
    ears: [[f32; 2 * Self::KEPT]; 2],
    newest: usize,
}

impl Late {
    const KEPT: usize = 128;

    fn new() -> Self {
        const { assert!(Self::KEPT > DELAY && Self::KEPT >= TAPS) }
        Self {
            ears: [[0.0; 2 * Self::KEPT]; 2],
            newest: 0,
        }
    }

    fn push(&mut self, frame: [f32; 2]) {
        self.newest = (self.newest + 1) % Self::KEPT;
        for (ear, x) in self.ears.iter_mut().zip(frame) {
            ear[self.newest] = x;
            ear[self.newest + Self::KEPT] = x;
        }
    }

    fn back(&self, frames: usize) -> [f32; 2] {
        self.ears
            .each_ref()
            .map(|ear| ear[self.newest + Self::KEPT - frames])
    }

    /// The highest that either ear's wave gets from the middle one of the
    /// last [`TAPS`] frames to the next.
    fn peak(&self, between: &[[f32; TAPS]; BETWEEN]) -> f32 {
        let mut peak = 0.0f32;
        for ear in &self.ears {
            let newest = self.newest + Self::KEPT;
            let Some(last) = ear[newest + 1 - TAPS..=newest].first_chunk() else {
                continue;
            };
            peak = peak.max(last[TAPS / 2 - 1].abs()).max(last[TAPS / 2].abs());
            for taps in between {
                peak = peak.max(weighed(last, taps).abs());
            }
        }
        peak
    }
}

/// What gives a wave's value at `part` of the way between two frames: a
/// windowed sinc.
fn interpolator(part: f64) -> [f32; TAPS] {
    use std::f64::consts::PI;
    let weights: [f64; TAPS] = std::array::from_fn(|i| {
        let away = part - (i as f64 - (TAPS / 2 - 1) as f64);
        let window = (PI * away / TAPS as f64).cos().powi(2);
        (PI * away).sin() / (PI * away) * window
    });
    let sum: f64 = weights.iter().sum();
    weights.map(|w| (w / sum) as f32)
}

/// The lowest of the last `window` values, [`LONGEST`] at most: those that no later one is
/// below, in a ring, each with when it came.
struct Lowest {
    window: usize,
    kept: [(u32, f32); LONGEST],
    first: usize,
    count: usize,
    now: u32,
}

impl Lowest {
    fn over(window: usize) -> Self {
        Self {
            window,
            kept: [(0, 0.0); LONGEST],
            first: 0,
            count: 0,
            now: 0,
        }
    }

    fn with(&mut self, value: f32) -> f32 {
        self.now = self.now.wrapping_add(1);
        while self.count > 0 && self.kept[(self.first + self.count - 1) % LONGEST].1 >= value {
            self.count -= 1;
        }
        while self.count > 0 && self.now.wrapping_sub(self.kept[self.first].0) >= self.window as u32
        {
            self.first = (self.first + 1) % LONGEST;
            self.count -= 1;
        }
        self.kept[(self.first + self.count) % LONGEST] = (self.now, value);
        self.count += 1;
        self.kept[self.first].1
    }
}

/// The mean of the last [`RAMP`] values.
struct Ramp {
    kept: [f32; RAMP],
    at: usize,
    sum: f64,
}

impl Ramp {
    fn at(value: f32) -> Self {
        Self {
            kept: [value; RAMP],
            at: 0,
            sum: f64::from(value) * RAMP as f64,
        }
    }

    fn with(&mut self, value: f32) -> f32 {
        let gone = std::mem::replace(&mut self.kept[self.at], value);
        self.at += 1;
        if self.at == RAMP {
            // Summed anew once round, so that rounding never adds up.
            self.at = 0;
            self.sum = self.kept.iter().map(|x| f64::from(*x)).sum();
        } else {
            self.sum += f64::from(value) - f64::from(gone);
        }
        (self.sum / RAMP as f64) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(ears: &mut Ears, wave: impl Iterator<Item = f32>) -> Vec<f32> {
        let mut frames: Vec<[f32; 2]> = wave.map(|x| [x; 2]).collect();
        frames.chunks_mut(128).for_each(|block| ears.hear(block));
        frames.iter().map(|f| f[0]).collect()
    }

    /// A blast of `peak` pascals: 0.3 ms of pressure, then the pull after it.
    fn blast(peak: f32) -> impl Fn(usize) -> f32 {
        move |i| {
            let t = i as f32 / (0.0003 * RATE);
            peak * (1.0 - t) * (-0.6 * t).exp()
        }
    }

    /// The highest point of the wave itself, on eight times as many points.
    fn true_peak(wave: &[f32]) -> f64 {
        const REACH: i64 = 24;
        let value = |i: i64, part: f64| -> f64 {
            (1 - REACH..=REACH)
                .map(|k| {
                    let away = std::f64::consts::PI * (part - k as f64);
                    let sinc = if away == 0.0 { 1.0 } else { away.sin() / away };
                    let window = (away / (2 * REACH) as f64).cos().powi(2);
                    let x = usize::try_from(i + k).ok().and_then(|i| wave.get(i));
                    sinc * window * f64::from(*x.unwrap_or(&0.0))
                })
                .sum()
        };
        (0..wave.len() as i64)
            .flat_map(|i| (0..8).map(move |p| value(i, f64::from(p) / 8.0).abs()))
            .fold(0.0, f64::max)
    }

    #[test]
    fn a_blast_comes_out_in_its_own_shape() {
        for peak in [30.0, 300.0, 3000.0] {
            let blast = blast(peak);
            let mut bass = Bass::default();
            let wave: Vec<f32> = (0..HOLD).map(|i| bass.with([blast(i); 2])[0]).collect();
            let out = heard(
                &mut Ears::new(),
                (0..4000).map(|i| if i < 1000 { 0.0 } else { blast(i - 1000) }),
            );
            let scale = out[1000 + DELAY] / wave[0];
            for i in 0..HOLD {
                let (got, due) = (out[1000 + DELAY + i], scale * wave[i]);
                assert!(
                    (got - due).abs() < 0.03 * scale * peak,
                    "{peak} Pa, frame {i}: {got} for {due}"
                );
            }
        }
    }

    /// Against 1 kHz, what a tone gains that is 100 phon loud and played at 75 (ISO 226).
    #[test]
    fn bass_is_as_loud_as_beside_the_gun() {
        let played = |hz: f32| {
            let tone = |i: usize| 0.02 * (std::f32::consts::TAU * hz * i as f32 / RATE).sin();
            let out = heard(&mut Ears::new(), (0..48_000).map(tone));
            10.0 * out[24_000..].iter().map(|x| x * x).sum::<f32>().log10()
        };
        let of_1_khz = played(1000.0);
        for (hz, gains) in [
            (63.0, 9.6),
            (125.0, 7.0),
            (250.0, 4.2),
            (500.0, 1.6),
            (4000.0, 0.0),
        ] {
            let got = played(hz) - of_1_khz;
            assert!((got - gains).abs() < 1.0, "{hz} Hz: {got} dB for {gains}");
        }
    }

    #[test]
    fn a_burst_stays_under_the_ceiling_between_the_frames_too() {
        for volume in [0.5, 1.0, 4.0] {
            let mut ears = Ears::new();
            ears.set_volume(volume);
            let out = heard(
                &mut ears,
                (0..24_000).map(|i| {
                    let shot = blast([2600.0, 800.0, 90.0][i / 4000 % 3])(i % 4000);
                    shot + 20.0 * (i as f32 * 1.571 + 0.785).sin()
                }),
            );
            let top = f64::from(ears.ceiling);
            let peak = true_peak(&out);
            assert!(
                (0.9 * top..1.04 * top).contains(&peak),
                "{peak} at volume {volume}"
            );
        }
    }

    #[test]
    fn a_volume_of_nothing_can_be_turned_up_again() {
        let mut ears = Ears::new();
        let shot = |ears: &mut Ears| {
            let out = heard(ears, (0..24_000).map(blast(300.0)));
            out.iter().fold(0.0f32, |peak, x| peak.max(x.abs()))
        };
        ears.set_volume(0.0);
        assert!(shot(&mut ears) < 1e-4);
        ears.set_volume(1.0);
        shot(&mut ears);
        assert!(shot(&mut ears) > 0.5);
    }

    /// How a click comes out half a second after a shot, by the size of the blocks
    /// and the pace of the world.
    fn after_a_shot(block: usize, pace: f32) -> f32 {
        let mut ears = Ears::new();
        ears.set_pace(pace);
        let (shot, click) = (blast(2000.0), blast(2.0));
        let wave = |i: usize| match i {
            0..2_000 => shot(i),
            24_000.. => click(i - 24_000),
            _ => 0.0,
        };
        let mut frames: Vec<[f32; 2]> = (0..26_000).map(|i| [wave(i); 2]).collect();
        frames.chunks_mut(block).for_each(|block| ears.hear(block));
        let late = &frames[24_000..];
        20.0 * late
            .iter()
            .fold(0.0f32, |peak, f| peak.max(f[0].abs()))
            .log10()
    }

    #[test]
    fn the_ear_recovers_alike_in_blocks_of_any_size() {
        let whole = after_a_shot(480, 1.0);
        for block in [1, 7, 127, 133] {
            let off = after_a_shot(block, 1.0) - whole;
            assert!(off.abs() < 0.1, "{block} frames: {off} dB");
        }
    }

    #[test]
    fn the_ear_recovers_no_slower_in_slow_motion() {
        let off = after_a_shot(480, 0.155) - after_a_shot(480, 1.0);
        assert!(off.abs() < 1.0, "{off} dB");
    }

    /// What falls in the world must never swell as it is played, however far below
    /// the blast it starts, once it is too late for the blast to mask it.
    #[test]
    fn a_dying_room_never_swells() {
        for (echo, pace) in [(40.0, 1.0), (4.0, 1.0), (1.0, 1.0), (40.0, 0.1), (4.0, 0.1)] {
            let mut ears = Ears::new();
            ears.set_pace(pace);
            let frames = (0.8 * RATE / pace) as usize;
            let out = heard(
                &mut ears,
                (0..frames).map(|i| {
                    let t = i as f32 / RATE * pace;
                    let blast = if t < 0.0003 { 1500.0 } else { 0.0 };
                    blast + echo * 10f32.powf(-3.0 * t / 2.0) * (2500.0 * t / pace).sin()
                }),
            );
            const MASKED: usize = 7680;
            let levels = out[DELAY + MASKED..]
                .as_chunks::<1920>()
                .0
                .iter()
                .map(|part| level_db(part));
            let swells = swells(levels, 1920.0 / RATE * pace);
            assert!(swells < 2.0, "{echo} Pa at {pace}: by {swells} dB");
        }
    }

    fn level_db(part: &[f32]) -> f32 {
        10.0 * (part.iter().map(|x| x * x).sum::<f32>() / part.len() as f32).log10()
    }

    /// How far levels `apart` seconds of the world come up beyond what they may, dB.
    fn swells(levels: impl Iterator<Item = f32>, apart: f32) -> f32 {
        let (mut may, mut most) = (f32::MAX, 0.0f32);
        for level in levels {
            most = most.max(level - may);
            may = (may + Ears::CREEPS * apart).min(level);
        }
        most
    }

    /// The flutter between two walls: pulses with gaps between them that die away.
    #[test]
    fn a_flutter_never_swells() {
        for (tone, pace) in [(1000.0, 1.0), (1000.0, 0.2), (100.0, 0.1)] {
            let mut ears = Ears::new();
            ears.set_pace(pace);
            let every = if tone < 500.0 {
                1
            } else {
                (0.015 * RATE) as usize
            };
            let out = heard(
                &mut ears,
                (0..(RATE / pace) as usize).map(|i| {
                    let t = i as f32 / RATE * pace;
                    let on = every == 1 || i % every < every / 3;
                    let pulse = if on {
                        (std::f32::consts::TAU * tone * t).sin()
                    } else {
                        0.0
                    };
                    blast(1500.0)((i as f32 * pace) as usize) + 10f32.powf(-t) * pulse
                }),
            );
            let levels = out[DELAY + 7680..]
                .as_chunks::<5760>()
                .0
                .iter()
                .map(|part| level_db(part));
            let swells = swells(levels, 5760.0 / RATE * pace);
            assert!(swells < 2.0, "{tone} Hz at {pace}: by {swells} dB");
        }
    }

    /// Someone far away who fires on right after the player's own shot.
    #[test]
    fn a_quiet_sound_after_a_shot_is_not_hushed_for_long() {
        let played = |shot: f32| {
            let quiet = |i: usize| {
                if i < 4_800 {
                    0.0
                } else {
                    (0.0654 * i as f32).sin()
                }
            };
            let wave = |i: usize| blast(shot)(i) + quiet(i);
            let out = heard(&mut Ears::new(), (0..96_000).map(wave));
            level_db(&out[86_400..])
        };
        let hushed = played(0.0) - played(1500.0);
        assert!(hushed < 3.0, "by {hushed} dB");
    }

    /// Noise that falls by 60 dB in `dies` seconds after a shot, and how long it
    /// takes to as it is played, from its first 5 to 20 dB.
    fn played(dies: f32, pace: f32) -> f32 {
        let mut ears = Ears::new();
        ears.set_pace(pace);
        let mut rng = crate::rng::Rng::new(5);
        let out = heard(
            &mut ears,
            (0..(1.2 * dies * RATE) as usize).map(|i| {
                let left = 10f32.powf(-3.0 * i as f32 / RATE / dies);
                300.0 * left * rng.normal() as f32
            }),
        );
        let mut left = 0.0;
        let mut levels: Vec<f32> = (out.iter().rev())
            .map(|x| {
                left += f64::from(x * x);
                (10.0 * left.log10()) as f32
            })
            .collect();
        levels.reverse();
        let at = |db: f32| levels.iter().position(|l| *l < levels[0] - db).unwrap();
        4.0 * (at(20.0) - at(5.0)) as f32 / RATE
    }

    /// Another gun that fires on after a loud shot, each time a little fainter.
    #[test]
    fn the_ear_recovers_while_someone_else_fires_on() {
        for (fades, pace) in [(0.0, 1.0), (0.05, 1.0), (0.5, 1.0), (0.5, 0.1)] {
            let mut ears = Ears::new();
            ears.set_pace(pace);
            let wave = |i: usize| {
                let (shot, at) = (i / 4_800, i % 4_800);
                let peak = if shot == 0 { 1_000.0 } else { 40.0 };
                let left = 10f32.powf(-fades * i as f32 / RATE / 20.0);
                if at < 96 { peak * left } else { 0.0 }
            };
            heard(&mut ears, (0..6 * OUTPUT_RATE as usize).map(wave));
            assert!(ears.level < 118.0, "{fades} dB/s at {pace}: {}", ears.level);
        }
    }

    /// From the blast down to where it is quiet, its whole range takes as much less
    /// of the loudspeaker's as every loudness does.
    #[test]
    fn a_room_dies_away_evenly() {
        for (dies, pace) in [(0.5, 1.0), (1.8, 1.0), (4.0, 1.0), (9.0, 0.2)] {
            let played = played(dies, pace) / (Ears::RATIO * dies);
            assert!((0.65..1.1).contains(&played), "{dies} s: {played} of it");
        }
    }

    /// The echo of a shot must be heard for as long as it is louder than a street.
    #[test]
    fn an_echo_is_not_cut_short() {
        const STREET: f32 = 0.0089;
        for dies in [0.6f32, 1.2, 2.4] {
            let mut rng = crate::rng::Rng::new(5);
            let wave = |i: usize| {
                let echo = 40.0 * 10f32.powf(-3.0 * i as f32 / RATE / dies);
                blast(1000.0)(i) + echo * rng.normal() as f32
            };
            let out = heard(
                &mut Ears::new(),
                (0..(1.5 * dies * RATE) as usize).map(wave),
            );
            let level = |part: &[f32]| (part.iter().map(|x| x * x).sum::<f32>() / 960.0).sqrt();
            let lasts = out
                .as_chunks::<960>()
                .0
                .iter()
                .rposition(|part| level(part) > STREET);
            let lasts = (lasts.unwrap() + 1) as f32 * 0.02;
            let louder_than_70_db = dies * (40.0f32 / 0.0632).log10() / 3.0;
            assert!(
                lasts > 0.85 * louder_than_70_db,
                "{dies} s: {lasts} of {louder_than_70_db}"
            );
        }
    }

    /// Rapid fire: each shot must stand out from the echo of the last.
    #[test]
    fn the_shots_of_a_burst_stay_apart() {
        let mut rng = crate::rng::Rng::new(5);
        let every = (RATE / 13.0) as usize;
        let wave = |i: usize| {
            let pressure = if i % every < 480 { 12.0 } else { 4.0 };
            pressure * rng.normal() as f32
        };
        let world: Vec<f32> = (0..10 * every).map(wave).collect();
        let out = heard(&mut Ears::new(), world.iter().copied());
        let level = |part: &[f32]| {
            10.0 * (part.iter().map(|x| x * x).sum::<f32>() / part.len() as f32).log10()
        };
        let apart = |wave: &[f32], shot: usize| {
            level(&wave[shot..shot + 480]) - level(&wave[shot - 960..shot - 96])
        };
        for shot in (3..9).map(|n| n * every) {
            let (heard, there) = (apart(&out, shot + DELAY), apart(&world, shot));
            assert!(heard > 0.6 * there, "{heard} dB of {there}");
        }
    }

    #[test]
    fn the_lowest_is_that_of_the_window() {
        let values: Vec<f32> = (0..2000).map(|i| (i * 7919 % 1009) as f32).collect();
        let mut lowest = Lowest::over(RAMP + 1 + HOLD);
        for (i, value) in values.iter().enumerate() {
            let window = &values[(i + 1).saturating_sub(RAMP + 1 + HOLD)..=i];
            assert_eq!(
                lowest.with(*value),
                window.iter().copied().fold(f32::MAX, f32::min)
            );
        }
    }
}
