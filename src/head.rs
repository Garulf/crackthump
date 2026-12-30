//! The listener's head between their ears: Woodworth's lateness and Brown and
//! Duda's shadow, for two ears on a rigid ball.

use crate::air;

const RADIUS: f32 = 0.0875;

/// Each ear's lateness in seconds and gain per band.
pub type EachEar = [(f32, [f32; 3]); 2];

/// What the left and the right ear get of a wave from `side`, from -1 for
/// straight from the left to 1.
///
/// Slow motion, at `pace`, slows the sound and not the head: it takes the wave
/// as low as it is heard, and is as long as ever in passing it on.
pub fn ears(side: f32, gains: [f32; 3], pace: f32) -> EachEar {
    [-1.0f32, 1.0].map(|ear| {
        let towards = (ear * side).clamp(-1.0, 1.0);
        let angle = towards.acos();
        let late = RADIUS / air::SOUND_SPEED as f32
            * if towards > 0.0 {
                1.0 - towards
            } else {
                1.0 + angle - std::f32::consts::FRAC_PI_2
            };
        let treble = 1.05 + 0.95 * (angle * 180.0 / 150.0).cos();
        let corner = 2.0 * air::SOUND_SPEED as f32 / RADIUS / std::f32::consts::TAU;
        let shaded = std::array::from_fn(|b| {
            let x = pace * air::BANDS_HZ[b] as f32 / corner;
            gains[b] * ((1.0 + (treble * x).powi(2)) / (1.0 + x * x)).sqrt()
        });
        (late, shaded)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_motion_does_not_make_the_head_bigger() {
        let [left, right] = ears(1.0, [1.0; 3], 1.0);
        let [slow_left, slow_right] = ears(1.0, [1.0; 3], 0.25);
        assert_eq!((left.0, right.0), (slow_left.0, slow_right.0));
        let shade = |b: usize| slow_left.1[b] / left.1[b];
        assert!(
            shade(2) > 1.5 && shade(0) < 1.2,
            "{} {}",
            shade(2),
            shade(0)
        );
    }
}
