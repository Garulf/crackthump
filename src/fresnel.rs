//! What a frame of up to four straight edges leaves of a sound that comes
//! through it: Fresnel's integrals, over the tones of each band.

use crate::acoustics::{Vec3, length, sub};
use crate::air::{CROSSOVERS_HZ, SOUND_SPEED};

/// The end of a rigid screen beside a way, or across it. What gets round it is
/// Macdonald's solution, a Fresnel integral of the sound itself and one of its
/// mirror image in the screen, which is taken to stand halfway between the way
/// from the gun and the one to the listener.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Edge {
    hides: bool,
    /// By how much the way by the edge is longer than the straight one and than
    /// the one from the mirror image, m, and how strong each is by it.
    longer: [f32; 2],
    strong: [f32; 2],
}

impl Edge {
    /// Beside a way of `long` metres, or across it if it `hides` the listener.
    pub fn new(gun: Vec3, edge: Vec3, listener: Vec3, long: f32, hides: bool) -> Self {
        let (before, after) = (length(sub(edge, gun)), length(sub(listener, edge)));
        let over = before + after;
        let long = long.min(over);
        let ways = [long, (before - after).abs()];
        Self {
            hides,
            longer: ways.map(|way| over - way),
            strong: ways.map(|way| long * (2.0 / (over * (over + way)).max(1e-6)).sqrt()),
        }
    }

    /// The part of a wave that is missing behind it, real and imaginary.
    fn takes(&self, wave: f32) -> [f32; 2] {
        let number = |longer: f32| 2.0 * (longer / wave).sqrt();
        let (straight, mirrored) = (number(self.longer[0]), number(self.longer[1]));
        let ([a, b], [c, d]) = (tail(straight), tail(mirrored));
        let [own, image] = self.strong;
        let side = if self.hides { -1.0 } else { 1.0 };
        let re = side * own * a - image * c;
        let im = side * own * b - image * d;
        let (sin, cos) = (std::f32::consts::FRAC_PI_2 * straight * straight).sin_cos();
        let whole = f32::from(u8::from(self.hides));
        [whole + re * cos + im * sin, im * cos - re * sin]
    }
}

/// The part of the pressure that gets through between edges to the left, the
/// right, below and above, on the whole of each band.
pub(crate) fn through(edges: [Option<Edge>; 4]) -> [f32; 3] {
    const TONES: usize = 8;
    const ENDS_HZ: [f64; 4] = [100.0, CROSSOVERS_HZ[0], CROSSOVERS_HZ[1], 18_000.0];
    std::array::from_fn(|band| {
        let [low, high] = [ENDS_HZ[band], ENDS_HZ[band + 1]].map(|hz| hz as f32);
        let energy = |tone: usize| {
            let hz = low * (high / low).powf((tone as f32 + 0.5) / TONES as f32);
            let wave = SOUND_SPEED as f32 / hz;
            let [left, right, below, above] =
                edges.map(|edge| edge.map_or([0.0; 2], |edge| edge.takes(wave)));
            let pair = |a: [f32; 2], b: [f32; 2]| {
                let [re, im] = [1.0 - a[0] - b[0], a[1] + b[1]];
                re * re + im * im
            };
            pair(left, right) * pair(below, above)
        };
        ((0..TONES).map(energy).sum::<f32>() / TONES as f32).sqrt()
    })
}

/// How strong the part of a wave is that passes farther off than `v`, a Fresnel
/// number, against the phase at `v`: by the auxiliary functions of Abramowitz and
/// Stegun, 7.3.32 and 33.
fn tail(v: f32) -> [f32; 2] {
    let f = (1.0 + 0.926 * v) / (2.0 + v * (1.792 + 3.104 * v));
    let g = 1.0 / (2.0 + v * (4.142 + v * (3.492 + 6.670 * v)));
    [0.5 * (f + g), 0.5 * (g - f)]
}

#[cfg(test)]
mod tests {
    use super::*;

    const GUN: Vec3 = [0.0, 50.0, 0.0];
    const LISTENER: Vec3 = [0.0, -50.0, 0.0];

    fn edge(aside: f32, hides: bool) -> Option<Edge> {
        Some(Edge::new(GUN, [aside, 0.0, 0.0], LISTENER, 100.0, hides))
    }

    fn db(edges: [Option<Edge>; 4]) -> [f32; 3] {
        through(edges).map(|gain| 20.0 * gain.log10())
    }

    #[test]
    fn half_of_it_passes_an_edge_that_just_touches() {
        for hides in [false, true] {
            for db in db([edge(0.0, hides), None, None, None]) {
                assert!((db + 6.02).abs() < 0.5, "{db}");
            }
        }
        assert_eq!(through([None; 4]), [1.0; 3]);
    }

    /// As far as the gap goes, against the edge alone.
    #[test]
    fn a_slit_closes() {
        let slit = |far: f32| db([edge(1.0, true), edge(far, false), None, None]);
        let one = db([edge(1.0, true), None, None, None]);
        for ((shut, open), one) in slit(1.02).into_iter().zip(slit(60.0)).zip(one) {
            assert!(shut < one - 6.0, "{shut} {one}");
            assert!((open - one).abs() < 1.0, "{open} {one}");
        }
    }
}
