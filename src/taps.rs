//! The value of a wave between two of its samples, or without what is too high
//! for fewer of them to hold: a windowed sinc.

const STEPS: usize = 128;

/// What the nearest `N` samples weigh, for places all the way from one to the next.
pub struct Taps<const N: usize> {
    rows: Vec<[f32; N]>,
}

impl<const N: usize> Taps<N> {
    /// Of the nearest samples, those before the place, the one it starts from left
    /// out.
    pub const BEFORE: usize = N / 2 - 1;

    /// Only what is below `highest` of all that the samples can hold gets through.
    pub fn new(highest: f64) -> Self {
        Self {
            rows: (0..=STEPS)
                .map(|i| weights(i as f64 / STEPS as f64, highest))
                .collect(),
        }
    }

    /// The weights `part` of the way between the middle two.
    pub fn at(&self, part: f32) -> [f32; N] {
        let step = part * STEPS as f32;
        let (row, on) = (step as usize, step.fract());
        let (a, b) = (&self.rows[row], &self.rows[(row + 1).min(STEPS)]);
        std::array::from_fn(|i| a[i] + on * (b[i] - a[i]))
    }
}

/// The sum of `near`, each as it weighs, in lanes that the processor can take at
/// once. `N` is a multiple of four.
#[inline]
pub fn weighed<const N: usize>(near: &[f32; N], taps: &[f32; N]) -> f32 {
    const LANES: usize = 4;
    const { assert!(N.is_multiple_of(LANES)) }
    let mut sums = [0.0f32; LANES];
    for (near, taps) in (near.as_chunks::<LANES>().0.iter()).zip(taps.as_chunks::<LANES>().0) {
        for ((sum, x), tap) in sums.iter_mut().zip(near).zip(taps) {
            *sum += x * tap;
        }
    }
    (sums[0] + sums[1]) + (sums[2] + sums[3])
}

fn weights<const N: usize>(part: f64, highest: f64) -> [f32; N] {
    use std::f64::consts::PI;
    let weights: [f64; N] = std::array::from_fn(|i| {
        let away = part - (i as f64 - (N / 2 - 1) as f64);
        if away.abs() < 1e-9 {
            return 1.0;
        }
        let window = (PI * away / (N + 1) as f64).cos().powi(2);
        (PI * highest * away).sin() / (PI * highest * away) * window
    });
    let sum: f64 = weights.iter().sum();
    weights.map(|w| (w / sum) as f32)
}
