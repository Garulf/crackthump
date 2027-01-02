//! The crack of a supersonic bullet: the N-shaped shock wave its flight drags
//! along (Whitham), heard as it sweeps past.

use crate::air;
use crate::cartridge::Cartridge;
use crate::gas::RATE;

/// Drag takes this share of a bullet's speed per metre at first (a G7
/// coefficient near 0.2 for rifles; pistol bullets lose it faster).
pub const SPEED_LOST_PER_M: f64 = 0.0011;

/// How strong a shock a bullet's outline makes for its bore and length:
/// Whitham's integral over M855, M80, M33 and 115 grain 9 mm bullets gives
/// 0.58 to 0.60.
const SHAPE: f64 = 0.585;

#[derive(Clone, Copy, Debug)]
pub struct Crack {
    /// Where along the path the part of the shock that arrives was made, m
    /// from the muzzle, and when.
    pub made_at: f64,
    pub made_after: f64,
    /// From there to the listener.
    pub distance: f64,
    pub peak: f64,
    pub duration: f64,
}

/// The crack at a point `along` metres down the line of fire and `aside`
/// metres off it, if the shock ever reaches there.
pub fn crack(
    cartridge: &Cartridge,
    velocity: f64,
    along: f64,
    aside: f64,
    range: f64,
) -> Option<Crack> {
    if cartridge.bullet_length == 0.0 {
        return None;
    }
    // Stop at the nearest measured part of the pressure slope (Fig. 5,
    // https://stacks.cdc.gov/view/cdc/217132/cdc_217132_DS1.pdf).
    let nearest = 20.0 * cartridge.bore;
    let last = range.min(along).min(falls_silent(velocity));
    let made_at = first_heard(velocity, along, aside, last)?;
    let mach = mach(velocity, made_at);
    let (peak, duration) = shock(cartridge, mach, aside.max(nearest));
    Some(Crack {
        made_at,
        made_after: ((SPEED_LOST_PER_M * made_at).exp() - 1.0) / (SPEED_LOST_PER_M * velocity),
        distance: aside.hypot(along - made_at),
        peak,
        duration,
    })
}

/// From where between the muzzle and `last` a bullet's sound comes first of all to
/// a point: what is made before and after that arrives later.
pub(crate) fn first_heard(velocity: f64, along: f64, aside: f64, last: f64) -> Option<f64> {
    const ROUNDS: usize = 20;
    const NEAR: f64 = 1e-3;
    // How much later a metre further on is heard, in metres of sound; it only
    // grows. And how fast.
    let later = |s: f64| {
        let slowness = air::SOUND_SPEED / velocity * (SPEED_LOST_PER_M * s).exp();
        let (ahead, away) = (along - s, aside.hypot(along - s).max(1e-9));
        (
            slowness - ahead / away,
            SPEED_LOST_PER_M * slowness + aside * aside / away.powi(3),
        )
    };
    let (mut before, mut after) = (0.0, last);
    if !(last > 0.0 && later(before).0 <= 0.0 && later(after).0 >= 0.0) {
        return None;
    }
    let mut at = (along - aside).clamp(before, after);
    for _ in 0..ROUNDS {
        let (off, grows) = later(at);
        if off > 0.0 {
            after = at;
        } else {
            before = at;
        }
        let next = at - off / grows;
        let next = if next > before && next < after {
            next
        } else {
            0.5 * (before + after)
        };
        if (next - at).abs() < NEAR {
            return Some(next);
        }
        at = next;
    }
    Some(at)
}

/// How many times as fast as sound it is `at` metres from the muzzle.
pub fn mach(velocity: f64, at: f64) -> f64 {
    velocity * (-SPEED_LOST_PER_M * at).exp() / air::SOUND_SPEED
}

/// How far a bullet flies before it is too slow for a shock, m.
pub fn falls_silent(velocity: f64) -> f64 {
    ((velocity / air::SOUND_SPEED).ln() / SPEED_LOST_PER_M).max(0.0)
}

/// What a metre of a bullet's flight leaves in the air: a wave, and what its
/// energy counts for against that of a blast alike all round at a metre.
pub fn left_behind(cartridge: &Cartridge, velocity: f64) -> Option<(Vec<f32>, f64)> {
    /// Far enough out for the far-field shock, near enough for all its treble,
    /// m.
    const ASIDE: f64 = 4.0;
    if cartridge.bullet_length == 0.0 || falls_silent(velocity) == 0.0 {
        return None;
    }
    let mach = velocity / air::SOUND_SPEED;
    let (peak, duration) = shock(cartridge, mach, ASIDE);
    let outwards = (1.0 - mach.powi(-2)).sqrt();
    Some((n_wave(peak, duration), 0.5 * ASIDE * outwards))
}

fn rise(mach: f64) -> f64 {
    ((mach - 1.0) / 0.2).clamp(0.0, 1.0)
}

fn cone(mach: f64) -> f64 {
    mach.max(1.02).powi(2) - 1.0
}

// Per metre, energy is proportional to peak² times duration times
// the outward component of the wave normal. The bore and length cancel.
fn deposited(mach: f64) -> f64 {
    let outward = (mach * mach - 1.0).max(0.0).sqrt();
    rise(mach).powi(2) * outward / cone(mach).powf(0.125)
}

/// Emission time and energy relative to the baked muzzle wave along the path.
pub(crate) fn trail(velocity: f64) -> impl Fn(f32) -> (f32, f32) {
    let start = deposited(velocity / air::SOUND_SPEED);
    move |at| {
        let at = f64::from(at);
        let time = (at * SPEED_LOST_PER_M).exp_m1() / (velocity * SPEED_LOST_PER_M);
        let energy = deposited(mach(velocity, at));
        let part = if start > 0.0 { energy / start } else { 0.0 };
        (time as f32, part as f32)
    }
}

/// The far-field shock's peak in pascals and length in seconds, `aside` metres
/// from the path.
fn shock(cartridge: &Cartridge, mach: f64, aside: f64) -> (f64, f64) {
    // The Finnish .308 curve reaches its plateau by Mach 1.2. Below
    // that the excess speed, hence the weak shock jump, goes to zero.
    // Bound the extrapolated duration by its value at the old cutoff.
    let rise = rise(mach);
    let cone = cone(mach);
    let (d, l) = (cartridge.bore, cartridge.bullet_length);
    (
        rise * 1.075 * SHAPE * air::PRESSURE_PA * cone.powf(0.125) * d
            / (aside.powf(0.75) * l.powf(0.25)),
        3.684 * SHAPE * mach * aside.powf(0.25) * d
            / (air::SOUND_SPEED * cone.powf(0.375) * l.powf(0.25)),
    )
}

/// The N wave, averaged over each sample so the shocks don't alias.
fn n_wave(peak: f64, duration: f64) -> Vec<f32> {
    const LEAD: f64 = 1.0;
    let length = duration * RATE;
    // The integral of the wave up to `t` samples after its front.
    let area = |t: f64| {
        let t = t.clamp(0.0, length);
        peak * (t - t * t / length)
    };
    (0..(length + 2.0 * LEAD).ceil() as usize + 1)
        .map(|i| (area(i as f64 + 1.0 - LEAD) - area(i as f64 - LEAD)) as f32)
        .collect()
}

impl Crack {
    pub fn wave(&self) -> Vec<f32> {
        n_wave(self.peak, self.duration)
    }

    /// Of the wave, Pa^2 s.
    pub fn energy(&self) -> f64 {
        self.peak * self.peak * self.duration / 3.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cartridge;

    /// A 7.62 NATO bullet passing at 10 m: 282 microseconds by a fit to 196
    /// measured shots, <https://archive.cone.informatik.uni-freiburg.de/teaching/labcourse/Adhocnetworks-w07/wsn/shooter.pdf>.
    #[test]
    fn a_rifle_bullet_cracks_as_measured() {
        let c = crack(&cartridge::NATO762, 838.0, 100.0, 10.0, 500.0).unwrap();
        assert!((100.0..300.0).contains(&c.peak), "{c:?}");
        assert!((250e-6..320e-6).contains(&c.duration), "{c:?}");
        assert!(c.made_at < 100.0);
    }

    /// Peak errors stayed roughly constant over 20 to 100 diameters, Fig. 5,
    /// <https://stacks.cdc.gov/view/cdc/217132/cdc_217132_DS1.pdf>.
    #[test]
    fn close_passes_follow_the_measured_peak_slope() {
        let bullet = &cartridge::NATO556;
        let peak = |diameters| {
            crack(bullet, 880.0, 60.0, diameters * bullet.bore, 300.0)
                .unwrap()
                .peak
        };
        let rise = 20.0 * (peak(20.0) / peak(100.0)).log10();
        assert!((rise - 10.48).abs() < 1.0, "{rise} dB");
        assert!(peak(0.0).is_finite());
    }

    /// At 3 m, the 196-shot fit in Fig. 9 gives 221 microseconds for 7.62 mm.
    /// Stoughton, Table II, gives a peak exponent of -0.734 +/- 0.015
    /// between 3 and 10 m, <https://doi.org/10.1121/1.419904>.
    #[test]
    fn rifle_cracks_at_three_metres_follow_the_measured_duration_and_decay() {
        let at = |miss| crack(&cartridge::NATO762, 838.0, 100.0, miss, 500.0).unwrap();
        let near = at(3.0);
        assert!((near.duration - 221e-6).abs() < 0.1 * 221e-6, "{near:?}");
        let exponent = (near.peak / at(10.0).peak).ln() / 0.3_f64.ln();
        assert!((exponent + 0.734).abs() < 0.02, "{exponent}");
    }

    /// Too slow by the time it is abreast, it still was fast enough before.
    #[test]
    fn a_slow_bullet_cracks_ahead_of_where_it_falls_silent() {
        let c = crack(&cartridge::NATO762, 375.0, 55.0, 5.0, 500.0).unwrap();
        assert!((c.made_at - 36.8).abs() < 0.2, "{c:?}");
        let arrives = c.made_after + c.distance / air::SOUND_SPEED;
        assert!((arrives - 0.1545).abs() < 2e-4, "{arrives}");
        assert!(crack(&cartridge::NATO762, 375.0, 55.0, 5.0, 30.0).is_none());
        assert!(crack(&cartridge::NATO762, 375.0, 5.0, 40.0, 500.0).is_none());
        assert!(crack(&cartridge::NATO762, 330.0, 55.0, 5.0, 500.0).is_none());
    }

    #[test]
    fn slow_bullets_and_listeners_behind_hear_none() {
        assert!(crack(&cartridge::ACP45, 259.0, 50.0, 5.0, 500.0).is_none());
        assert!(crack(&cartridge::NATO556, 880.0, -1.0, 0.5, 500.0).is_none());
        assert!(crack(&cartridge::GAUGE12, 380.0, 50.0, 5.0, 500.0).is_none());
    }

    /// The cone of a 375 m/s bullet leaves 4 parts in 10 of its way aside.
    #[test]
    fn a_bullet_that_just_misses_cracks() {
        let c = crack(&cartridge::LUGER9, 375.0, 0.5, 0.1, 500.0).unwrap();
        assert!((c.made_at - 0.255).abs() < 0.01, "{c:?}");
        assert!((c.distance - 0.264).abs() < 0.01, "{c:?}");
    }

    #[test]
    fn the_trail_fades_with_the_local_shock() {
        let energy = |velocity| {
            let (wave, counts) = left_behind(&cartridge::LUGER9, velocity).unwrap();
            counts * wave.iter().map(|p| f64::from(*p).powi(2)).sum::<f64>()
        };
        let at = trail(375.);
        let (time, part) = at(50.);
        let expected = energy(375. * (-0.055f64).exp()) / energy(375.);
        assert!(
            (f64::from(part) / expected - 1.).abs() < 0.05,
            "{part} {expected}"
        );
        assert!((time - 0.13707).abs() < 0.0001);
        assert_eq!(at(75.).1, 0.);
    }

    /// The shock takes its energy from the bullet: a part of what drag costs it.
    #[test]
    fn a_bullet_leaves_no_more_behind_than_it_loses() {
        for (cartridge, velocity) in [
            (&cartridge::NATO556, 880.0),
            (&cartridge::NATO762, 838.0),
            (&cartridge::LUGER9, 375.0),
        ] {
            let (wave, counts) = left_behind(cartridge, velocity).unwrap();
            let squares: f64 = wave.iter().map(|p| f64::from(*p).powi(2)).sum();
            let through = squares / RATE / (air::DENSITY * air::SOUND_SPEED);
            let left = 4.0 * std::f64::consts::PI * counts * through;
            let lost = SPEED_LOST_PER_M * cartridge.bullet_mass * velocity * velocity;
            assert!((0.05..0.9).contains(&(left / lost)), "{left} J of {lost} J");
        }
        assert!(left_behind(&cartridge::ACP45, 259.0).is_none());
    }

    #[test]
    fn the_n_wave_pushes_as_much_as_it_pulls() {
        let wave = crack(&cartridge::NATO556, 880.0, 60.0, 3.0, 500.0)
            .unwrap()
            .wave();
        let (up, down) = wave
            .iter()
            .fold((0.0, 0.0), |(u, d), p| (u + p.max(0.0), d - p.min(0.0)));
        assert!((up / down - 1.0f32).abs() < 0.02, "{up} {down}");
    }
}
