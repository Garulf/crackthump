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

type Complex = [f64; 2];

fn times([a, b]: Complex, [c, d]: Complex) -> Complex {
    [a * c - b * d, a * d + b * c]
}

fn over(a: Complex, [c, d]: Complex) -> Complex {
    times(a, [c / (c * c + d * d), -d / (c * c + d * d)])
}

fn exp([re, im]: Complex) -> Complex {
    let (sin, cos) = im.sin_cos();
    [re.exp() * cos, re.exp() * sin]
}

/// `exp(z^2) erfc(z)` for a `z` that is not negative, by Humlicek's rational
/// approximations (JQSRT 27, 437, 1982): within 0.004 per cent.
fn erfcx(z: Complex) -> Complex {
    let polynomial = |x: Complex, parts: &[f64]| {
        parts.iter().rev().fold([0.0; 2], |sum, part| {
            let [re, im] = times(sum, x);
            [re + part, im]
        })
    };
    let (up, square) = (z[1].abs(), times(z, z));
    let far = up + z[0];
    if far >= 15.0 {
        return over(z.map(|x| x * 0.564_189_6), polynomial(square, &[0.5, 1.0]));
    }
    if far >= 5.5 {
        let above = times(z, polynomial(square, &[1.410_474, 0.564_189_6]));
        return over(above, polynomial(square, &[0.75, 3.0, 1.0]));
    }
    if z[0] >= 0.195 * up - 0.176 {
        return over(
            polynomial(z, &[16.4955, 20.20933, 11.96482, 3.778_987, 0.564_223_6]),
            polynomial(z, &[16.4955, 38.82363, 39.27121, 21.69274, 6.699_398, 1.0]),
        );
    }
    let above = [
        36183.31, -3321.9905, 1540.787, -219.0313, 35.76683, -1.320_522, 0.56419,
    ];
    let below = [
        32066.6, -24322.84, 9022.228, -2186.181, 364.2191, -61.57037, 1.841_439, -1.0,
    ];
    let [re, im] = over(
        times(z, polynomial(square, &above)),
        polynomial(square, &below),
    );
    let whole = exp(square);
    [whole[0] - re, whole[1] - im]
}

/// How far a bend that makes the way `longer` metres longer lies in the shadow of
/// its edge, by the wave: below 0 for one that is beside the way.
fn depth(longer: f32, hides: bool, wave: f32) -> f64 {
    /// So far beside it an edge takes nothing any more.
    const FREE: f64 = 4.0;
    let deep = f64::from(2.0 * (std::f32::consts::PI * longer.max(0.0) / wave).sqrt());
    if hides { deep } else { -deep.min(FREE) }
}

/// The part of the pressure that one edge leaves.
fn by_one(deep: f64) -> f64 {
    let z = [0.5 * deep.abs(); 2];
    let [re, im] = erfcx(z).map(|x| 0.5 * x);
    if deep >= 0.0 {
        return re.hypot(im);
    }
    let [whole, turned] = exp(times(z, z));
    (whole - re).hypot(turned - im)
}

/// The part that two edges leave, one after the other, `alike` by as much as their
/// openings have in common, below 0 when they lie on different sides: Fresnel's
/// integral over both openings at once. The inner one is known, the outer one
/// summed up at 16 places (Gauss and Legendre), within 0.3 dB.
fn by_both([first, last]: [f64; 2], alike: f64) -> f64 {
    const PLACES: [[f64; 2]; 8] = [
        [0.095_012_509_837_637_4, 0.189_450_610_455_068_5],
        [0.281_603_550_779_258_9, 0.182_603_415_044_923_6],
        [0.458_016_777_657_227_4, 0.169_156_519_395_002_5],
        [0.617_876_244_402_643_8, 0.149_595_988_816_576_7],
        [0.755_404_408_355_003, 0.124_628_971_255_533_9],
        [0.865_631_202_387_831_8, 0.095_158_511_682_492_8],
        [0.944_575_023_073_232_6, 0.062_253_523_938_647_9],
        [0.989_400_934_991_649_9, 0.027_152_459_411_754_1],
    ];
    const ENOUGH: f64 = 6.0;
    let apart = (1.0 - alike * alike).sqrt();
    let to = ENOUGH / if alike > 0.0 { apart } else { 1.0 }
        + 1.5 * ((-first).max(0.0) + (-last).max(0.0));
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let at = |place: f64| {
        let u = to * place * place;
        let z = [(half * last - alike * u) * half, 0.5 * last];
        let fades = [-0.5 * u * u - half * first * u, -half * first * u];
        let there = |z| times(exp(fades), erfcx(z));
        let [re, im] = if z[0] >= 0.0 {
            there(z)
        } else {
            let other = there(z.map(|x| -x));
            let [re, im] = times(z, z);
            let whole = exp([re + fades[0], im + fades[1]]);
            [2.0 * whole[0] - other[0], 2.0 * whole[1] - other[1]]
        };
        [re * to * place, im * to * place]
    };
    let mut sum = [0.0; 2];
    for [place, weight] in PLACES {
        for place in [0.5 * (1.0 + place), 0.5 * (1.0 - place)] {
            let [re, im] = at(place);
            sum = [sum[0] + weight * re, sum[1] + weight * im];
        }
    }
    apart / std::f64::consts::TAU * std::f64::consts::FRAC_PI_2.sqrt() * sum[0].hypot(sum[1])
}

/// What two edges one after the other leave against what each would alone, in the
/// middle of each band. Each makes the way so much `longer`, m, and `hides` what is
/// behind it or is beside the way.
pub(crate) fn in_common(longer: [f32; 2], hides: [bool; 2], alike: f32) -> [f32; 3] {
    const MIDDLES_HZ: [f32; 3] = [245.0, 1449.0, 7937.0];
    /// Two that have more in common are nearly one.
    const MOST: f32 = 0.98;
    let alike = f64::from(alike.clamp(-MOST, MOST));
    MIDDLES_HZ.map(|hz| {
        let wave = SOUND_SPEED as f32 / hz;
        let deep = [0, 1].map(|i| depth(longer[i], hides[i], wave));
        let alone = by_one(deep[0]) * by_one(deep[1]);
        (by_both(deep, alike) / alone.max(1e-9)) as f32
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Against the whole integral along another path with 200 places, and where it
    /// is known: two edges with nothing in common, and right behind both.
    #[test]
    fn two_edges_leave_what_the_double_integral_does() {
        for (deep, alike, db) in [
            ([0.011_338, 0.034_239], 0.98, -7.6),
            ([1.145_036, 1.145_036], 0.5, -22.84),
            ([1.045_270, 0.083_958], 0.8032, -17.6),
        ] {
            let ours = 20.0 * by_both(deep, alike).log10();
            assert!((ours - db).abs() < 0.3, "{deep:?}: {ours}");
        }
        for deep in [[1.0, 2.0], [-1.0, 0.3], [-3.0, -0.5], [8.0, 0.1]] {
            let ratio = by_both(deep, 0.0) / (by_one(deep[0]) * by_one(deep[1]));
            assert!((ratio - 1.0).abs() < 0.05, "{deep:?}: {ratio}");
        }
        for alike in [-0.9, -0.5, 0.5, 0.9f64] {
            let known = 0.25 * (1.0 + std::f64::consts::FRAC_2_PI * alike.asin());
            let ours = by_both([0.0; 2], alike);
            assert!((ours / known - 1.0).abs() < 0.02, "{alike}: {ours} {known}");
        }
    }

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
