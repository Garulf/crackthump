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
        if mach <= 1.02 {
            return None;
        }
        made_at = along - aside / (mach * mach - 1.0).sqrt();
    }
    if !(0.0..=range).contains(&made_at) {
        return None;
    }
    let cone = mach * mach - 1.0;
    let (d, l) = (cartridge.bore, cartridge.bullet_length);
    let far = aside.max(NEAREST);
    Some(Crack {
        made_at,
        made_after: ((SPEED_LOST_PER_M * made_at).exp() - 1.0) / (SPEED_LOST_PER_M * velocity),
        distance: aside.hypot(along - made_at),
        peak: 1.075 * SHAPE * air::PRESSURE_PA * cone.powf(0.125) * d
            / (far.powf(0.75) * l.powf(0.25)),
        duration: 3.684 * SHAPE * mach * far.powf(0.25) * d
            / (air::SOUND_SPEED * cone.powf(0.375) * l.powf(0.25)),
    })
}

impl Crack {
    /// The N wave, averaged over each sample so the shocks don't alias.
    pub fn wave(&self) -> Vec<f32> {
        const LEAD: f64 = 1.0;
        let length = self.duration * RATE;
        // The integral of the wave up to `t` samples after its front.
        let area = |t: f64| {
            let t = t.clamp(0.0, length);
            self.peak * (t - t * t / length)
        };
        (0..(length + 2.0 * LEAD).ceil() as usize + 1)
            .map(|i| (area(i as f64 + 1.0 - LEAD) - area(i as f64 - LEAD)) as f32)
            .collect()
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
