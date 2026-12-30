//! The world at a pace of its own. In slow motion everything that sounds in
//! it, on its way or ringing on, comes slower and lower, as a film of it run
//! slower would have it. The listener's ears are not in the film: what they
//! do comes after this.

use crate::mixer::OUTPUT_RATE;

/// Frames that a value between two of them is made of.
const TAPS: usize = 32;
const STEPS: usize = 128;
/// How many frames of what is made finer go into one of the world's.
pub const FINER: usize = 2;
/// How much later everything comes out than it went in, frames of the world.
#[cfg(test)]
pub const DELAY: usize = TAPS / 2 + 1;
/// Frames made at a time.
const MOST: usize = 512;

/// The slowest that the world is heard at; slower than this only at 0.
pub const SLOWEST: f32 = 0.05;

/// Where the next frame lies in the world.
#[derive(Clone, Copy)]
struct Glide {
    now: f32,
    wanted: f32,
    /// How far between two of the world's frames.
    part: f32,
}

impl Glide {
    /// Goes on by a frame, and tells how many of the world's that were.
    fn step(&mut self) -> usize {
        /// Of the way to another pace, a frame: there in some 25 ms.
        const SHARE: f32 = 1.0 / (0.008 * OUTPUT_RATE as f32);
        const THERE: f32 = 1e-4;
        /// How much faster it runs to get back onto the world's own frames.
        const PULL: f32 = 1.0 / 512.0;
        self.now += SHARE * (self.wanted - self.now);
        if (self.wanted - self.now).abs() < THERE {
            self.now = self.wanted;
        }
        self.part += self.now;
        if self.now == 1.0 && self.part > 1.0 {
            self.part = (self.part + PULL).min(2.0);
        }
        let whole = self.part as usize;
        self.part = self.part.fract();
        whole
    }
}

pub struct Pace {
    glide: Glide,
    is_held: bool,
    /// Down to 0 while held.
    heard: f32,
    /// The world's last [`TAPS`] frames and room for new ones.
    kept: Vec<[f32; 2]>,
    /// As many of what is made finer, and how many frames of the world ago
    /// there was any.
    fine: Vec<[f32; 2]>,
    without_fine: usize,
    /// Where each frame lies, from the plan to the playing of it.
    places: Vec<(usize, f32)>,
    between: Vec<[f32; TAPS]>,
    /// The same for the fine frames, without what is too high for the output
    /// at the full pace.
    lowered: Vec<[f32; TAPS]>,
}

impl Pace {
    /// `block` frames of the world are made at a time at most.
    pub fn new(block: usize) -> Self {
        Self {
            glide: Glide {
                now: 1.0,
                wanted: 1.0,
                part: 0.0,
            },
            is_held: false,
            heard: 1.0,
            kept: vec![[0.0; 2]; TAPS + block],
            fine: vec![[0.0; 2]; FINER * (TAPS + block)],
            without_fine: TAPS,
            places: Vec::with_capacity(MOST),
            between: (0..=STEPS)
                .map(|i| weights(i as f64 / STEPS as f64, 1.0))
                .collect(),
            lowered: (0..=STEPS)
                .map(|i| weights(i as f64 / STEPS as f64, 1.0 / FINER as f64))
                .collect(),
        }
    }

    pub fn now(&self) -> f32 {
        self.glide.now
    }

    /// From 1 down; at 0 the world stands still and is not heard.
    pub fn set(&mut self, pace: f32) {
        self.is_held = pace <= 0.0;
        if !self.is_held {
            self.glide.wanted = pace.clamp(SLOWEST, 1.0);
        }
    }

    /// Whether nothing comes until the world moves on.
    pub fn stands_still(&self) -> bool {
        self.is_held && self.heard == 0.0
    }

    /// As if nothing had been played yet.
    pub fn forget(&mut self) {
        self.kept.fill([0.0; 2]);
        self.fine.fill([0.0; 2]);
        self.without_fine = TAPS;
    }

    /// How many of `left` frames come next, and how many of the world's have
    /// to be made for them.
    pub fn plan(&mut self, left: usize) -> (usize, usize) {
        let block = self.kept.len() - TAPS;
        let count = ((block - 2) as f32 / self.glide.now.max(self.glide.wanted)) as usize;
        let count = count.min(left).min(MOST);
        self.places.clear();
        let first = TAPS / 2 - 1;
        let mut at = first;
        for _ in 0..count {
            self.places.push((at, self.glide.part));
            at += self.glide.step();
        }
        (count, at - first)
    }

    /// How many of the world's frames the next `count` will take.
    pub fn takes(&self, count: usize) -> usize {
        if self.stands_still() {
            return 0;
        }
        let mut glide = self.glide;
        (0..count).map(|_| glide.step()).sum()
    }

    /// Plays the frames planned last, with the world's `new` ones and
    /// [`FINER`] times as many `fine` ones, or none of those.
    pub fn play(&mut self, new: &[[f32; 2]], fine: &[[f32; 2]], out: &mut [[f32; 2]]) {
        const FADE: f32 = 1.0 / (0.01 * OUTPUT_RATE as f32);
        self.kept[TAPS..TAPS + new.len()].copy_from_slice(new);
        self.without_fine = if fine.is_empty() {
            self.without_fine.saturating_add(new.len())
        } else {
            0
        };
        let has_fine = self.without_fine < TAPS + new.len();
        if has_fine {
            let room = &mut self.fine[FINER * TAPS..FINER * (TAPS + new.len())];
            if fine.is_empty() {
                room.fill([0.0; 2]);
            } else {
                room.copy_from_slice(fine);
            }
        }
        // At 1 / FINER of the full pace all that is in them can be heard.
        let lowered = 1.0 - (1.0 / self.glide.now - 1.0).clamp(0.0, 1.0);
        for (out, &(at, part)) in out.iter_mut().zip(&self.places) {
            *out = if part == 0.0 {
                self.kept[at]
            } else {
                weighed(&self.kept, at, part, &self.between)
            };
            if has_fine {
                let place = part * FINER as f32;
                let (at, part) = (FINER * at + place as usize, place.fract());
                let mut add = |share: f32, table| {
                    if share > 0.0 {
                        let x = weighed(&self.fine, at, part, table);
                        out[0] += share * x[0];
                        out[1] += share * x[1];
                    }
                };
                add(1.0 - lowered, &self.between);
                add(lowered, &self.lowered);
            }
            if self.is_held || self.heard < 1.0 {
                let step = if self.is_held { -FADE } else { FADE };
                self.heard = (self.heard + step).clamp(0.0, 1.0);
                *out = out.map(|x| x * self.heard);
            }
        }
        self.kept.copy_within(new.len()..new.len() + TAPS, 0);
        if has_fine {
            (self.fine).copy_within(FINER * new.len()..FINER * (new.len() + TAPS), 0);
        }
    }
}

/// The value at `part` of the way from the frame `at` to the next.
fn weighed(kept: &[[f32; 2]], at: usize, part: f32, table: &[[f32; TAPS]]) -> [f32; 2] {
    let near = &kept[at + 1 - TAPS / 2..=at + TAPS / 2];
    let step = part * STEPS as f32;
    let (row, on) = (step as usize, step.fract());
    let mut sum = [0.0f32; 2];
    for ((x, a), b) in near
        .iter()
        .zip(&table[row])
        .zip(&table[(row + 1).min(STEPS)])
    {
        let weight = a + on * (b - a);
        sum[0] += weight * x[0];
        sum[1] += weight * x[1];
    }
    sum
}

/// What gives a wave's value at `part` of the way between the middle two of
/// [`TAPS`] frames: a windowed sinc. Only what is below `highest` of all that
/// the frames can hold gets through.
fn weights(part: f64, highest: f64) -> [f32; TAPS] {
    use std::f64::consts::PI;
    let weights: [f64; TAPS] = std::array::from_fn(|i| {
        let away = part - (i as f64 - (TAPS / 2 - 1) as f64);
        if away.abs() < 1e-9 {
            return 1.0;
        }
        let window = (PI * away / (TAPS + 1) as f64).cos().powi(2);
        (PI * highest * away).sin() / (PI * highest * away) * window
    });
    let sum: f64 = weights.iter().sum();
    weights.map(|w| (w / sum) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plays a tone of `hz` in the world for `seconds`, with the pace that
    /// `pace` gives for each time.
    fn tone(hz: f32, seconds: f32, pace: impl Fn(f32) -> f32) -> (Vec<f32>, usize) {
        let rate = OUTPUT_RATE as f32;
        let mut out = vec![[0.0f32; 2]; (seconds * rate) as usize];
        let mut slowed = Pace::new(128);
        let (mut made, mut done) = (0usize, 0);
        while done < out.len() {
            slowed.set(pace(done as f32 / rate));
            if slowed.stands_still() {
                done += 480;
                continue;
            }
            let (count, new) = slowed.plan((out.len() - done).min(480));
            assert!(count > 0 && new <= 128, "{count} {new}");
            let world: Vec<[f32; 2]> = (made..made + new)
                .map(|i| [(std::f32::consts::TAU * hz * (i as f32 / rate).fract()).sin(); 2])
                .collect();
            slowed.play(&world, &[], &mut out[done..done + count]);
            made += new;
            done += count;
        }
        (out.into_iter().map(|x| x[0]).collect(), made)
    }

    fn rises(wave: &[f32]) -> usize {
        wave.windows(2)
            .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
            .count()
    }

    #[test]
    fn a_tone_falls_with_the_pace() {
        for pace in [0.1f32, 0.35, 0.5, 1.0] {
            let (wave, made) = tone(1000.0, 1.0, |_| pace);
            // Past the glide from the full pace.
            let heard = rises(&wave[12_000..]) as f32 / 0.75;
            assert!((heard - 1000.0 * pace).abs() < 3.0, "{pace}: {heard} Hz");
            let lasts = made as f32 / OUTPUT_RATE as f32;
            assert!((lasts - pace).abs() < 0.01, "{pace}: {lasts} s");
        }
    }

    #[test]
    fn a_change_of_pace_makes_no_click() {
        let steepest = |wave: &[f32]| {
            let steps = wave.windows(2).map(|w| (w[1] - w[0]).abs());
            steps.fold(0.0, f32::max)
        };
        let (steady, _) = tone(500.0, 0.5, |_| 1.0);
        let (changing, _) = tone(
            500.0,
            0.5,
            |t| if (0.1..0.3).contains(&t) { 0.2 } else { 1.0 },
        );
        assert!(steepest(&changing[100..]) < 1.02 * steepest(&steady[100..]));
    }

    #[test]
    fn the_pace_glides_to_the_one_asked_for() {
        let mut pace = Pace::new(128);
        pace.set(0.25);
        let mut last = pace.now();
        let mut steps = 0;
        while pace.now() > 0.25 {
            pace.plan(48);
            assert!(last - pace.now() < 0.2, "{last} to {}", pace.now());
            last = pace.now();
            steps += 1;
            assert!(steps < 1000);
        }
        assert!(steps > 5, "{steps} ms");
    }

    #[test]
    fn at_the_full_pace_the_world_comes_out_as_it_is() {
        let rate = OUTPUT_RATE as f32;
        let (wave, made) = tone(440.0, 0.5, |t| if t < 0.1 { 0.3 } else { 1.0 });
        let last = made - 1;
        let same = |back: usize| {
            let world = last - back;
            (std::f32::consts::TAU * 440.0 * (world as f32 / rate).fract()).sin()
        };
        for back in 0..100 {
            let heard = wave[wave.len() - 1 - back];
            assert!((heard - same(back + DELAY)).abs() < 1e-6, "{back}");
        }
    }

    #[test]
    fn a_world_that_stands_still_is_silent_and_goes_on_where_it_was() {
        let (wave, made) = tone(
            300.0,
            0.6,
            |t| if (0.2..0.4).contains(&t) { 0.0 } else { 1.0 },
        );
        assert!(wave[10_560..19_200].iter().all(|x| *x == 0.0));
        assert!(wave[20_000..].iter().any(|x| x.abs() > 0.9));
        let missed = 0.6 * OUTPUT_RATE as f32 - made as f32;
        assert!(
            (missed - 0.19 * OUTPUT_RATE as f32).abs() < 500.0,
            "{missed}"
        );
    }
}
