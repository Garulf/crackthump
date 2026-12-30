//! The crack of a supersonic bullet: the N-shaped shock wave its flight drags
//! along (Whitham), heard as it sweeps past.

use crate::air;
use crate::cartridge::Cartridge;
use crate::gas::RATE;

/// Drag takes this share of a bullet's speed per metre at first (a G7
/// coefficient near 0.2 for rifles; pistol bullets lose it faster).
const SPEED_LOST_PER_M: f64 = 0.0011;

/// How strong a shock a bullet's outline makes for its bore and length:
/// Whitham's integral over M855, M80, M33 and 115 grain 9 mm bullets gives
/// 0.58 to 0.60.
const SHAPE: f64 = 0.585;
/// Slower than this against sound a bullet has no shock worth the name.
const SLOWEST: f64 = 1.02;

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
    /// Closer to the path than this a far-field shock says nothing, m.
    const NEAREST: f64 = 0.3;
    let speed_at = |s: f64| velocity * (-SPEED_LOST_PER_M * s).exp();
    let mut made_at = along;
    let mut mach = 0.0;
    for _ in 0..4 {
        mach = speed_at(made_at.max(0.0)) / air::SOUND_SPEED;
        if mach <= SLOWEST {
            return None;
        }
        made_at = along - aside / (mach * mach - 1.0).sqrt();
    }
    if !(0.0..=range).contains(&made_at) {
        return None;
    }
    let (peak, duration) = shock(cartridge, mach, aside.max(NEAREST));
    Some(Crack {
        made_at,
        made_after: ((SPEED_LOST_PER_M * made_at).exp() - 1.0) / (SPEED_LOST_PER_M * velocity),
        distance: aside.hypot(along - made_at),
        peak,
        duration,
    })
}

/// How far a bullet flies before it is too slow for a shock, m.
pub fn falls_silent(velocity: f64) -> f64 {
    ((velocity / (SLOWEST * air::SOUND_SPEED)).ln() / SPEED_LOST_PER_M).max(0.0)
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

/// The far-field shock's peak in pascals and length in seconds, `aside` metres
/// from the path.
fn shock(cartridge: &Cartridge, mach: f64, aside: f64) -> (f64, f64) {
    let cone = mach * mach - 1.0;
    let (d, l) = (cartridge.bore, cartridge.bullet_length);
    (
        1.075 * SHAPE * air::PRESSURE_PA * cone.powf(0.125) * d / (aside.powf(0.75) * l.powf(0.25)),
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
