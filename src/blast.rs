//! One shot's muzzle blast as a wave: the gas solver's shock with the jet's
//! turbulence in it, how it leans to the front, and how it changes on a long
//! way through the air.

use crate::air;
use crate::arsenal::{Gun, Muzzle, can_for};
use crate::gas::{self, Jet, Outflow, RATE, Tube};
use crate::interior::{Burn, Spread, burn};
use crate::rng::Rng;

/// Round-to-round differences of factory ammunition, one deviation: these
/// give the 7 m/s of military 5.56 and the 2 to 3 of pistol rounds.
const CHARGE_SPREAD: f64 = 0.005;
const BURN_SPREAD: f64 = 0.007;
const BULLET_SPREAD: f64 = 0.003;
const VOLUME_SPREAD: f64 = 0.01;
/// How much the blasts of ten rounds from one gun differ beyond that, which
/// the gas's own unsteadiness must make: three guns' peaks spread by 3 to 5 %,
/// <https://www.montana.edu/rmaher/publications/maher_aesconf_0619_20461.pdf>.
const BLAST_SPREAD: f64 = 0.04;

/// The muzzle blast of one round, a metre from the muzzle and averaged over
/// all directions.
pub struct Blast {
    pub wave: Vec<f32>,
    pub velocity: f64,
    /// Of the bullet at the muzzle together with the gas, N s.
    pub recoil: f64,
    pub directivity: Directivity,
}

pub fn fire(gun: &Gun, muzzle: Muzzle, tuned: Burn, fouled: bool, rng: &mut Rng) -> Blast {
    let spread = Spread {
        charge: 1.0 + CHARGE_SPREAD * rng.normal(),
        burn_rate: 1.0 + BURN_SPREAD * rng.normal(),
        bullet_mass: 1.0 + BULLET_SPREAD * rng.normal(),
        case_volume: 1.0 + VOLUME_SPREAD * rng.normal(),
    };
    let c = gun.cartridge;
    let exit = burn(c, gun.barrel, tuned, spread);
    let directivity = Directivity::new(muzzle, exit.velocity);
    let can = (muzzle == Muzzle::Suppressor).then(|| can_for(c));
    let tube = Tube {
        bore: c.bore,
        barrel: c.travel(gun.barrel),
        case_volume: c.case_volume,
        bullet: c.bullet_length,
        can,
        fouled,
        sky: directivity.sky(),
    };
    let out = gas::release(&tube, &exit);
    let after = 1.25 * (gas_speed(&exit) + exit.velocity) * 0.5;
    Blast {
        wave: a_metre_out(&out, tube.sky, 1.0 + BLAST_SPREAD * rng.normal(), rng),
        velocity: exit.velocity,
        recoil: c.bullet_mass * exit.velocity + exit.gas_mass * after,
        directivity,
    }
}

fn gas_speed(exit: &crate::interior::Exit) -> f64 {
    use crate::cartridge::{GAS_GAMMA, GAS_R};
    (2.0 / (GAS_GAMMA - 1.0)).sqrt() * (GAS_GAMMA * GAS_R * exit.temperature).sqrt()
}

/// The blast a metre out, over all directions: the shock that crossed the
/// probe with the jet's noise in it.
fn a_metre_out(out: &Outflow, sky: f64, strength: f64, rng: &mut Rng) -> Vec<f32> {
    let share = (strength * gas::PROBE * sky.sqrt()) as f32;
    let mut wave: Vec<f32> = out.blast.iter().map(|p| p * share).collect();
    add_turbulence(&mut wave, &out.jet, rng);
    trim(&mut wave);
    travel(&wave, gas::PROBE, 1.0)
}

/// Adds the jet's noise: random, as loud and as high as the jet is at each
/// moment. Its spectrum is that of fine turbulence (Tam, Golebiowski and
/// Seiner), which two one-pole filters follow within a decibel or so from a
/// thirtieth of its peak to three times it: broad, with much below the peak.
fn add_turbulence(wave: &mut [f32], jets: &[Jet], rng: &mut Rng) {
    const RISES_AT: f32 = 0.14;
    const FALLS_AT: f32 = 3.5;
    const RATE: f32 = gas::RATE as f32;
    let at_one_metre = (air::DENSITY * air::SOUND_SPEED / (4.0 * std::f64::consts::PI)) as f32;
    let delay = (gas::PROBE * gas::RATE / air::SOUND_SPEED) as usize;
    let pole = |hz: f32| {
        let g = (std::f32::consts::PI * hz.min(0.45 * RATE) / RATE).tan();
        g / (1.0 + g)
    };
    let (mut smooth, mut slow) = (0.0f32, 0.0f32);
    let (mut falls, mut rises, mut density) = (0.0f32, 0.0f32, 0.0f32);
    let mut flowed = false;
    for (i, jet) in jets.iter().enumerate() {
        let Jet { power, peak_hz } = *jet;
        let flows = peak_hz > 0.0;
        if flows && (i % 16 == 0 || !flowed) {
            let (low, high) = (RISES_AT * peak_hz, FALLS_AT * peak_hz);
            (rises, falls) = (pole(low), pole(high));
            // The spectrum's width, Hz, against the white noise's, whose
            // variance is 1/3. What lies above RATE / 2 is left out.
            let width = 0.5 * std::f32::consts::PI * high * high / (low + high);
            density = 3.0 * 0.5 * RATE / width.max(1.0);
        }
        flowed = flows;
        let step = falls * (rng.signed() - smooth);
        let passed = smooth + step;
        smooth = passed + step;
        let step = rises * (passed - slow);
        let below = slow + step;
        slow = below + step;
        if let Some(sample) = wave.get_mut(i + delay) {
            *sample += (passed - below) * (density * power * at_one_metre).sqrt();
        }
    }
}

/// Cuts the silence off the front and fades the end out.
fn trim(wave: &mut Vec<f32>) {
    const LEAD: usize = 8;
    const FADE: usize = 192;
    let peak = wave.iter().fold(0.0f32, |m, p| m.max(p.abs()));
    let start = wave
        .iter()
        .position(|p| p.abs() > 0.01 * peak)
        .unwrap_or(0)
        .saturating_sub(LEAD);
    wave.drain(..start);
    let count = wave.len();
    for (i, sample) in wave.iter_mut().rev().take(FADE.min(count)).enumerate() {
        *sample *= i as f32 / FADE as f32;
    }
}

/// How the blast leans to where the gas went (Fansler's moving-source form).
/// Solved on a grid of rings around the bore, the blasts of six guns lean
/// alike at every pitch from 400 Hz to 11 kHz.
#[derive(Clone, Copy, Debug)]
pub struct Directivity {
    momentum: f64,
    level: f64,
    sky: f64,
}

impl Directivity {
    /// The gas comes out as fast as the bullet, and carries the blast along the
    /// more for it. Fitted to six guns in the field at eight angles each, which
    /// it leaves within 0.4 to 1.2 dB, a .45 at 0.5 and a .223 at 0.73:
    /// <https://www.montana.edu/rmaher/publications/maher_aesconf_0610_1-6.pdf>.
    const FASTEST_MOMENTUM: f64 = 0.74;
    const CARRIED_AT: f64 = 230.0;

    /// `velocity` is the bullet's at the muzzle, m/s.
    /// A missing or negative speed gives no forward momentum.
    pub fn new(muzzle: Muzzle, velocity: f64) -> Self {
        let velocity = velocity.max(0.0);
        let bare = Self::FASTEST_MOMENTUM * (1.0 - (-velocity / Self::CARRIED_AT).exp());
        let momentum = bare * (1.0 - muzzle.momentum_taken());
        const STEPS: i32 = 64;
        let mean = |power: i32| {
            (0..STEPS)
                .map(|i| (f64::from(i) + 0.5) * 2.0 / f64::from(STEPS) - 1.0)
                .map(|cosine| Self::reach(momentum, cosine).powi(power))
                .sum::<f64>()
                / f64::from(STEPS)
        };
        let energy = mean(2);
        Self {
            momentum,
            level: energy.sqrt().recip(),
            sky: energy * energy / mean(4),
        }
    }

    /// The share of all directions an even beam of the same energy and
    /// strength would fill.
    pub fn sky(&self) -> f64 {
        self.sky
    }

    fn reach(momentum: f64, cosine: f64) -> f64 {
        momentum * cosine + (1.0 - momentum * momentum * (1.0 - cosine * cosine)).sqrt()
    }

    /// Towards a direction at `cosine` from the bore.
    pub fn towards(&self, cosine: f32) -> f32 {
        (self.level * Self::reach(self.momentum, f64::from(cosine).clamp(-1.0, 1.0))) as f32
    }
}

/// What nonlinear air makes of a wave between `from` and `to` metres out,
/// both scaled to a metre as if they had only spread: the loud
/// parts run ahead, so shocks steepen, lose peak and grow longer.
///
/// The exact weak-shock solution of Burgers' equation, by Hopf's formula:
/// each output sample is the best of the paths that could reach it.
pub fn travel(wave: &[f32], from: f64, to: f64) -> Vec<f32> {
    let peak = wave.iter().fold(0.0f32, |m, p| m.max(p.abs()));
    let advance =
        air::NONLINEARITY * (to / from).max(1.0).ln() / (air::DENSITY * air::SOUND_SPEED.powi(3));
    let farthest = advance * f64::from(peak) * RATE;
    if farthest < 0.01 {
        return wave.to_vec();
    }
    let reach = farthest.ceil() as isize + 1;
    let mut sum = 0.0f64;
    let potential: Vec<f64> = std::iter::once(0.0)
        .chain(wave.iter().map(|p| {
            sum += f64::from(*p) / RATE;
            sum
        }))
        .collect();
    let last = potential[wave.len()];
    let at = |i: isize| {
        if i < 0 {
            0.0
        } else {
            potential.get(i as usize).copied().unwrap_or(last)
        }
    };
    let cost = 1.0 / (2.0 * advance * RATE * RATE);
    let evolved = |t: isize| {
        (-reach..reach)
            .map(|d| {
                // The pressure is even from sample to sample, so the best path
                // out of there is known.
                let (here, next) = (at(t + d), at(t + d + 1));
                let away = ((next - here) / (2.0 * cost)).clamp(d as f64, (d + 1) as f64);
                here + (next - here) * (away - d as f64) - cost * away * away
            })
            .fold(f64::MIN, f64::max)
    };
    let mut before = evolved(-reach);
    (-reach + 1..=wave.len() as isize)
        .map(|t| {
            let now = evolved(t);
            let p = (now - before) * RATE;
            before = now;
            p as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arsenal::{GUNS, gun};
    use crate::interior::calibrate;

    #[test]
    fn without_a_forward_speed_the_blast_is_isotropic() {
        for speed in [0.0, -900.0, f64::NEG_INFINITY, f64::NAN] {
            let beam = Directivity::new(Muzzle::Bare, speed);
            assert_eq!(beam.sky(), 1.0);
            for cosine in [-1.0, 0.0, 1.0] {
                assert_eq!(beam.towards(cosine), 1.0);
            }
        }
    }

    /// Weak-shock theory: a triangular pulse of peak p and length T falls to
    /// p/sqrt(1 + a p/T) and grows by the same factor.
    #[test]
    fn a_shock_ages_as_whitham_says() {
        let n = 40;
        let mut wave: Vec<f32> = (0..n)
            .map(|i| 4000.0 * (1.0 - i as f32 / n as f32))
            .collect();
        wave.extend([0.0; 200]);
        let aged = travel(&wave, 1.0, 200.0);
        let a = air::NONLINEARITY * 200f64.ln() / (air::DENSITY * air::SOUND_SPEED.powi(3));
        let expected = 4000.0 / (1.0 + a * 4000.0 / (n as f64 / RATE)).sqrt();
        let peak = f64::from(aged.iter().copied().fold(0.0, f32::max));
        assert!(
            (peak / expected - 1.0).abs() < 0.06,
            "{peak} against {expected}"
        );
        let area = |w: &[f32]| w.iter().sum::<f32>();
        assert!((area(&aged) / area(&wave) - 1.0).abs() < 0.01);
    }

    /// A quiet wave runs ahead by less than a sample, and does so all the same.
    #[test]
    fn a_quiet_wave_ages_too() {
        let mut wave = vec![0.0f32; 20];
        wave.extend([200.0; 200]);
        let aged = travel(&wave, 0.4, 1.0);
        let area = |w: &[f32]| f64::from(w.iter().sum::<f32>()) / 200.0;
        let lead = aged.len() - wave.len();
        // At a shock the front runs at half the speed that the pressure behind
        // it does; what is behind it arrives earlier by the whole of it.
        let ran = area(&aged[..lead + 120]) - area(&wave[..120]);
        let a = air::NONLINEARITY * 2.5f64.ln() / (air::DENSITY * air::SOUND_SPEED.powi(3));
        let due = 0.5 * a * 200.0 * RATE;
        assert!((ran / due - 1.0).abs() < 0.02, "{ran} against {due}");
    }

    #[test]
    fn a_jet_starts_again_without_a_click() {
        let flow = |on: std::ops::Range<usize>, i: usize| Jet {
            power: if on.contains(&i) { 1.0 } else { 0.0 },
            peak_hz: if on.contains(&i) { 4000.0 } else { 0.0 },
        };
        let jets: Vec<Jet> = (0..8000)
            .map(|i| {
                if i < 4000 {
                    flow(0..1000, i)
                } else {
                    flow(5003..8000, i)
                }
            })
            .collect();
        let mut wave = vec![0.0f32; 9000];
        add_turbulence(&mut wave, &jets, &mut Rng::new(2));
        let loudest = |part: &[f32]| part.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        let delay = (gas::PROBE * gas::RATE / air::SOUND_SPEED) as usize;
        let start = loudest(&wave[delay + 5003..delay + 5040]);
        let later = loudest(&wave[delay + 5100..delay + 8000]);
        assert!(start < 1.2 * later, "{start} against {later}");
    }

    /// What a muzzle sends one way it does not send another.
    #[test]
    fn a_muzzle_sends_out_as_much_as_an_even_one() {
        for muzzle in [Muzzle::Bare, Muzzle::Brake, Muzzle::Suppressor] {
            let beam = Directivity::new(muzzle, 900.0);
            let energy: f32 = (0..1000)
                .map(|i| beam.towards((i as f32 + 0.5) / 500.0 - 1.0).powi(2))
                .sum();
            assert!((energy / 1000.0 - 1.0).abs() < 0.01, "{muzzle:?}: {energy}");
        }
    }

    /// 5.56 rifles measure 15 to 22 dB louder ahead than behind at the peak.
    #[test]
    fn a_bare_muzzle_is_loudest_ahead_and_a_brake_behind() {
        let db = |d: Directivity| 20.0 * (d.towards(1.0) / d.towards(-1.0)).log10();
        let bare = db(Directivity::new(Muzzle::Bare, 900.0));
        assert!((12.0..22.0).contains(&bare), "{bare}");
        assert!(db(Directivity::new(Muzzle::Brake, 900.0)) < 0.0);
    }

    /// In the field an 870 with 00 buck is 1.7 to 2.2 dB louder behind the shooter
    /// than a Glock, and 2.8 to 5.1 ahead.
    #[test]
    fn a_shotgun_is_louder_than_a_pistol_all_round() {
        let level = |model: &str, degrees: f32| {
            let gun = GUNS.iter().find(|g| g.model == model).unwrap();
            let shots = (1..5).map(|seed| {
                let mut rng = Rng::new(seed);
                let shot = fire(gun, gun.muzzle, calibrate(gun.cartridge), false, &mut rng);
                let lean = shot.directivity.towards(degrees.to_radians().cos());
                shot.wave.iter().map(|p| (p * lean).powi(2)).sum::<f32>()
            });
            10.0 * (shots.sum::<f32>() / 4.0).log10()
        };
        for degrees in [0.0, 90.0, 135.0] {
            let louder = level("Remington 870", degrees) - level("Glock 17", degrees);
            assert!((1.0..6.0).contains(&louder), "{louder} dB at {degrees}");
        }
    }

    /// Published reductions of full-size cans run from 25 to 35 dB; the first
    /// shot, with air in the can, is louder.
    #[test]
    fn a_can_takes_off_what_real_ones_do() {
        let gun = crate::arsenal::gun("Colt M4A1").unwrap();
        let tuned = calibrate(gun.cartridge);
        let db = |muzzle, fouled| {
            let wave = fire(gun, muzzle, tuned, fouled, &mut Rng::new(1)).wave;
            20.0 * (wave.iter().fold(0.0f32, |m, p| m.max(p.abs())) / 20e-6).log10()
        };
        let (bare, first, later) = (
            db(gun.muzzle, true),
            db(Muzzle::Suppressor, false),
            db(Muzzle::Suppressor, true),
        );
        assert!((25.0..38.0).contains(&(bare - later)), "{bare} to {later}");
        assert!(first > later, "{first} then {later}");
    }

    #[test]
    fn no_two_rounds_are_alike_but_all_are_close() {
        let gun = &GUNS[0];
        let tuned = calibrate(gun.cartridge);
        let mut rng = Rng::new(7);
        let speeds: Vec<f64> = (0..8)
            .map(|_| fire(gun, Muzzle::Bare, tuned, false, &mut rng).velocity)
            .collect();
        let mean = speeds.iter().sum::<f64>() / 8.0;
        let deviation = (speeds.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / 7.0).sqrt();
        assert!((1.0..8.0).contains(&deviation), "{deviation}");
    }

    /// Energy of `wave` in the octave above `from` Hz, by its Fourier
    /// integral at 24 pitches.
    fn octave(wave: &[f32], from: f64) -> f64 {
        const STEPS: i32 = 24;
        (0..STEPS)
            .map(|i| {
                let hz = from * 2f64.powf((f64::from(i) + 0.5) / f64::from(STEPS));
                let turn = std::f64::consts::TAU * hz / RATE;
                let (re, im) = wave
                    .iter()
                    .enumerate()
                    .fold((0.0, 0.0), |(re, im), (k, p)| {
                        let (sin, cos) = (turn * k as f64).sin_cos();
                        (re + f64::from(*p) * cos, im + f64::from(*p) * sin)
                    });
                (re * re + im * im) * hz
            })
            .sum()
    }

    /// What a suppressor took out of a .22 pistol per octave with fast and
    /// with slow ammunition, dB, read off figure 4 of Murphy and others
    /// (2018), <https://pmc.ncbi.nlm.nih.gov/articles/PMC8588962/>. Too much
    /// below 4 kHz leaves a thin hiss.
    #[test]
    fn a_can_takes_out_of_each_octave_what_was_measured() {
        let mut pistol = *gun("Ruger 10/22").unwrap();
        pistol.barrel = 0.254;
        let tuned = calibrate(pistol.cartridge);
        let shot = |muzzle| fire(&pistol, muzzle, tuned, false, &mut Rng::new(1)).wave;
        let (bare, canned) = (shot(Muzzle::Bare), shot(Muzzle::Suppressor));
        for (from, fast, slow) in [
            (500.0, 23.0, 33.0),
            (1000.0, 19.0, 34.0),
            (2000.0, 12.0, 28.0),
            (4000.0, 8.0, 20.0),
            (8000.0, 7.0, 14.0),
        ] {
            let loss = 10.0 * (octave(&bare, from) / octave(&canned, from)).log10();
            println!("{from} Hz: {loss:.1} dB");
            assert!((fast - 3.0..slow + 3.0).contains(&loss), "{from}: {loss}");
        }
    }
}
