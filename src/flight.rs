//! Broadband sound from a moving bullet. Split at the minimum of emission
//! time plus travel time. Each side then plays in arrival order, including
//! the reversed part of a supersonic flight.

use crate::air::{DENSITY, PRESSURE_PA, SOUND_SPEED};
use crate::cartridge::Cartridge;
use crate::gas::RATE;
use crate::rng::Rng;
use crate::shockwave::{SPEED_LOST_PER_M, first_heard, mach};

/// A short stretch of the path seen in nearly the same direction.
pub struct Stretch {
    /// Midpoint along the line of fire, metres.
    pub at: f64,
    /// Distance from there to the listener, metres.
    pub distance: f64,
    /// Arrival of its first sample, seconds after firing.
    pub arrival: f64,
    /// Pressure in pascals before air absorption.
    pub wave: Vec<f32>,
}

struct Path {
    speed: f64,
    ahead: f64,
    aside: f64,
    bore: f64,
}

impl Path {
    fn distance(&self, at: f64) -> f64 {
        self.aside.hypot(self.ahead - at)
    }

    fn arrival(&self, at: f64) -> f64 {
        (at * SPEED_LOST_PER_M).exp_m1() / (self.speed * SPEED_LOST_PER_M)
            + self.distance(at) / SOUND_SPEED
    }

    fn compression(&self, at: f64, m: f64, r: f64) -> f64 {
        let r = r.max(self.bore);
        let slope = 1.0 - m * (self.ahead - at) / r;
        // Across one radius the squared retarded-time discriminant
        // changes by about M^2 d/r. Average over that scale at the fold.
        slope.abs().max(m * (self.bore / r).sqrt()).recip()
    }

    fn sound(&self, at: f64) -> Sound {
        let m = mach(self.speed, at);
        let speed = m * SOUND_SPEED;
        let distance = self.distance(at);
        let compression = self.compression(at, m, distance);
        let area = std::f64::consts::FRAC_PI_4 * self.bore.powi(2);
        // Curle: rms pressure times distance = f F_rms / (2 c).
        // Subsonic coefficient from the .308 pass. Local supersonic base
        // fluctuations are 4.5% of mean base pressure. Take 0.3 atmosphere
        // and one quadrant coherent. Blend over the transonic interval.
        let share = ((m - 1.0) / 0.2).clamp(0.0, 1.0);
        let st = 0.2 + share * (0.094 - 0.2);
        let frequency = st * speed / self.bore;
        // The three low-speed peaks give 0.08. Near Mach one the
        // remaining excess in the Finnish curve is about 18 dB at
        // local M=0.97 and 4 dB at 0.93. Interpolate in pressure.
        let sup = 0.045 * 0.3 * PRESSURE_PA / 4.0;
        let stress = if share == 1.0 {
            sup
        } else {
            let excess = 16.0 * (-(m - 1.0).abs() / 0.026).exp();
            let sub = 0.08 * 0.5 * DENSITY * speed * speed * (1.0 + excess);
            sub + share * (sup - sub)
        };
        let r = distance.max(20.0 * self.bore);
        let rms = frequency * stress * area / (2.0 * SOUND_SPEED * r);
        Sound {
            hz: frequency * compression,
            rms: rms * compression,
        }
    }
}

struct Sound {
    hz: f64,
    rms: f64,
}

impl Sound {
    fn fill(&self, rng: &mut Rng, wave: &mut [f32]) {
        // Differentiate twice-smoothed white noise. The spectral maximum
        // satisfies 2 sin(pi f/fs) = (1-a)/sqrt(a). The sum of squared
        // impulse coefficients is 2/(1+a)^3, input variance 1/3.
        let band = (0.5 * RATE / self.hz).min(1.0);
        let s = (std::f64::consts::PI * self.hz.min(0.5 * RATE) / RATE).sin();
        let a = ((1.0 + s * s).sqrt() - s).powi(2) as f32;
        let gain = (self.rms * band.powf(1.5)) as f32 * (1.5 * (1.0 + a).powi(3)).sqrt();
        let (mut first, mut second) = (0.0, 0.0);
        for x in wave {
            first = rng.signed() + a * first;
            let next = first + a * second;
            *x = gain * (next - second);
            second = next;
        }
    }
}

/// Emit the moving source in arrival-time slices, up to 16 voices.
/// Distances in metres, launch speed in m/s.
pub fn noise(
    bullet: &Cartridge,
    speed: f64,
    ahead: f64,
    aside: f64,
    range: f64,
    rng: &mut Rng,
    hear: impl FnMut(Stretch),
) {
    render(bullet, speed, [ahead, aside, range], rng, |_| 0., hear);
}

pub(crate) fn render(
    bullet: &Cartridge,
    speed: f64,
    [ahead, aside, range]: [f64; 3],
    rng: &mut Rng,
    mask: impl Fn(f64) -> f64,
    mut hear: impl FnMut(Stretch),
) {
    if !(bullet.bullet_length > 0.0 && range > 0.0 && speed > 0.0) {
        return;
    }
    let path = Path {
        speed,
        ahead,
        aside,
        bore: bullet.bore,
    };
    // If the bullet hits before the fold, the last emission arrives
    // first. The whole surviving branch runs towards the muzzle.
    let turn = first_heard(speed, ahead, aside, range.min(ahead)).unwrap_or_else(|| {
        if path.arrival(range) < path.arrival(0.) {
            range
        } else {
            0.
        }
    });
    let scale = aside.max(20.0 * bullet.bore);
    let coord = |x: f64| ((x - ahead) / scale).asinh();
    let position = |u: f64| (ahead + scale * u.sinh()).clamp(0.0, range);
    // One second of samples per shot. At long range keep the part
    // nearest the listener even when the approach lasts longer.
    let near = path.arrival(ahead.clamp(0., range));
    let front = path.arrival(turn);
    let mut budget = RATE as usize;
    for end in [0.0, range] {
        // Reserve half for the outgoing sound if both branches exist.
        let allowance = if end == 0.0 && turn < range {
            budget / 2
        } else {
            budget
        };
        let from = (near - 0.5 * allowance as f64 / RATE).max(front);
        let until = from + allowance as f64 / RATE;
        let start = coord(turn);
        let span = coord(end) - start;
        let count = span.abs().ceil().min(8.) as usize;
        for i in 0..count {
            let place = |part: f64| position(start + span * (i as f64 + part) / count as f64);
            let arrival = path.arrival(place(0.0)).max(from);
            let frames =
                |part| ((path.arrival(place(part)).min(until) - arrival) * RATE).round() as usize;
            let len = frames(1.0).min(budget);
            if len == 0 {
                continue;
            }
            let at = place(0.5);
            let floor = mask(arrival);
            if path.sound(at).rms < floor
                && path.sound(place(0.)).rms < floor
                && path.sound(place(1.)).rms < floor
            {
                continue;
            }
            let mut wave = vec![0.0; len];
            let mut first = 0;
            for j in 0..8 {
                let last = frames((j + 1) as f64 / 8.).min(len);
                if last > first {
                    let sound = path.sound(place((j as f64 + 0.5) / 8.));
                    sound.fill(rng, &mut wave[first..last]);
                    first = last;
                }
            }
            // The observed wake extends to 20 kHz. A four-stage
            // moving average rolls off the ultrasonic tail before
            // slow motion could bring it back into the passband.
            for _ in 0..2 {
                let (mut previous, mut before) = (0.0, 0.0);
                for x in &mut wave {
                    let now = *x;
                    *x = 0.25 * (before + 2.0 * previous + now);
                    before = previous;
                    previous = now;
                }
            }
            budget -= len;
            hear(Stretch {
                at,
                arrival,
                distance: path.distance(at),
                wave,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cartridge::{LUGER9, NATO762};
    use crate::mixer::{Destination, Mixer, OUTPUT_RATE, Voice};

    #[test]
    fn approach_and_departure_follow_the_retarded_clock() {
        let path = Path {
            speed: 300.,
            ahead: 32.,
            aside: 3.,
            bore: LUGER9.bore,
        };
        let time = |s: f64| {
            (0.0011 * s).exp_m1() / (300. * 0.0011) + (3.0f64).hypot(32. - s) / SOUND_SPEED
        };
        for at in [26., 32., 38.] {
            let ratio = (time(at + 0.001) - time(at - 0.001)) / 0.002;
            let shifted = path.sound(at).hz;
            // Strouhal cycles per metre, compared with arrival seconds per metre.
            let cycles_per_metre = 0.2 / LUGER9.bore;
            assert!(
                (shifted * ratio / cycles_per_metre - 1.).abs() < 0.015,
                "{at} {shifted}"
            );
        }
        let mut previous = None;
        let mut last = 0.;
        noise(&LUGER9, 300., 32., 3., 40., &mut Rng::new(7), |part| {
            if let Some((at, arrival)) = previous {
                assert!(part.at > at && part.arrival > arrival);
            } else {
                assert!((part.arrival - time(0.)).abs() < 1e-8);
            }
            assert!(part.at < 40.);
            last = part.arrival + part.wave.len() as f64 / RATE;
            previous = Some((part.at, part.arrival));
        });
        assert!((last - time(40.)).abs() < 1. / RATE, "{last}");
    }

    #[test]
    fn both_branches_begin_at_the_crack_and_stop_at_their_endpoints() {
        let c = crate::shockwave::crack(&NATO762, 838., 32., 3., 80.).unwrap();
        let front = c.made_after + c.distance / SOUND_SPEED;
        let mut first = [f64::INFINITY; 2];
        let mut last = [0.0f64; 2];
        noise(&NATO762, 838., 32., 3., 80., &mut Rng::new(7), |part| {
            let side = usize::from(part.at > c.made_at);
            first[side] = first[side].min(part.arrival);
            last[side] = last[side].max(part.arrival + part.wave.len() as f64 / RATE);
            assert!(part.wave.iter().any(|x| x.abs() > 0.));
        });
        for time in first {
            assert!((time - front).abs() < 1. / RATE, "{time} {front}");
        }
        assert!((last[0] - 32.0f64.hypot(3.) / SOUND_SPEED).abs() < 1. / RATE);
        let end = 0.088f64.exp_m1() / (838. * 0.0011) + 48.0f64.hypot(3.) / SOUND_SPEED;
        assert!((last[1] - end).abs() < 1. / RATE);
        noise(&NATO762, 838., 32., 3., 0., &mut Rng::new(7), |_| {
            panic!("no flight")
        });
    }

    #[test]
    fn hitting_a_wall_before_the_cone_leaves_only_the_returning_branch() {
        let impact = 0.011f64.exp_m1() / (838. * 0.0011) + 22.0f64.hypot(3.) / SOUND_SPEED;
        let mut previous = 11.;
        let mut heard = false;
        noise(&NATO762, 838., 32., 3., 10., &mut Rng::new(1), |part| {
            if !heard {
                assert!((part.arrival - impact).abs() < 1. / RATE);
            }
            assert!(part.at < previous && part.at <= 10.);
            previous = part.at;
            heard = true;
        });
        assert!(heard);
    }

    #[test]
    fn a_long_approach_cannot_spend_the_whole_budget_before_the_pass() {
        let beside = 0.55f64.exp_m1() / (270. * 0.0011) + 3. / SOUND_SPEED;
        let mut covered = false;
        let mut samples = 0;
        noise(&LUGER9, 270., 500., 3., 700., &mut Rng::new(7), |part| {
            samples += part.wave.len();
            covered |=
                part.arrival <= beside && part.arrival + part.wave.len() as f64 / RATE >= beside;
        });
        assert!(covered && samples <= RATE as usize, "{samples}");
    }

    #[test]
    fn slowing_the_pass_preserves_energy_per_world_second() {
        let energy = |pace: f32, block: usize| {
            let mut mixer = Mixer::microphone();
            mixer.set_pace(pace);
            mixer.render(&mut vec![[0.; 2]; 12000]);
            let start = mixer.now() as f64;
            noise(&LUGER9, 270., 10., 1., 16., &mut Rng::new(7), |part| {
                mixer.play(Voice {
                    wave: part.wave.into(),
                    at: start + part.arrival * f64::from(OUTPUT_RATE),
                    into: Destination::Ears([(0., [1.; 3]); 2]),
                })
            });
            let mut out = vec![[0.; 2]; (6000. / pace) as usize];
            for frames in out.chunks_mut(block) {
                mixer.render(frames);
            }
            out.iter().map(|x| f64::from(x[0]).powi(2)).sum::<f64>() * f64::from(pace)
        };
        let normal = energy(1., 480);
        assert!(normal > 0.);
        for pace in [1., 0.79, 1. / 3., 0.155] {
            for block in [31, 480, 2048] {
                let ratio = energy(pace, block) / normal;
                assert!((ratio - 1.).abs() < 0.05, "{pace} {block} {ratio}");
            }
        }
    }
}
