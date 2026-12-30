//! The blasts of six bare muzzles solved in two dimensions: the same gas
//! leaving the same barrels, on a grid of rings around the bore (second-order
//! finite volumes, HLLC fluxes, cells of 0.7 mm at the muzzle and 2 mm
//! further out), so that nothing about how it spreads is assumed.

use crackthump::cartridge::{self, Cartridge};
use crackthump::gas::RATE;

pub struct Solved {
    pub name: &'static str,
    pub cartridge: &'static Cartridge,
    pub barrel: f64,
    /// Peak over all directions, dB at a metre.
    pub peak: f64,
    /// Exposure of the first millisecond over all directions per Hz in each
    /// of [`BANDS`], dB re (20 uPa s)^2.
    pub exposure: [f64; 3],
    /// Peak at each of [`DEGREES`], dB at a metre.
    pub around: [f64; 6],
}

/// The load that was solved for.
const SLOWER_BUCKSHOT: Cartridge = Cartridge {
    test_barrel: 0.457,
    test_velocity: 365.0,
    ..cartridge::GAUGE12
};

pub const BANDS: [(f64, f64); 3] = [(400.0, 800.0), (1000.0, 2200.0), (5600.0, 11_000.0)];
pub const DEGREES: [f64; 6] = [8.0, 30.0, 60.0, 90.0, 120.0, 150.0];

pub const SOLVED: [Solved; 6] = [
    Solved {
        name: "5.56, 406 mm",
        cartridge: &cartridge::NATO556,
        barrel: 0.406,
        peak: 167.6,
        exposure: [93.2, 89.9, 75.9],
        around: [171.6, 171.2, 169.9, 166.6, 162.5, 159.4],
    },
    Solved {
        name: "7.62, 610 mm",
        cartridge: &cartridge::NATO762,
        barrel: 0.61,
        peak: 168.9,
        exposure: [94.8, 91.4, 77.3],
        around: [173.3, 172.7, 170.7, 167.3, 163.7, 159.4],
    },
    Solved {
        name: ".45, 127 mm",
        cartridge: &cartridge::ACP45,
        barrel: 0.127,
        peak: 163.1,
        exposure: [87.0, 86.4, 71.8],
        around: [168.2, 168.0, 165.0, 160.7, 157.5, 151.9],
    },
    Solved {
        name: "9 mm, 102 mm",
        cartridge: &cartridge::LUGER9,
        barrel: 0.102,
        peak: 165.2,
        exposure: [89.9, 88.6, 73.3],
        around: [168.8, 169.5, 167.1, 163.5, 161.0, 155.8],
    },
    Solved {
        name: "12 gauge, 470 mm",
        cartridge: &SLOWER_BUCKSHOT,
        barrel: 0.47,
        peak: 165.9,
        exposure: [91.4, 88.9, 75.2],
        around: [170.9, 170.6, 167.5, 163.5, 159.9, 153.9],
    },
    Solved {
        name: ".22, 254 mm",
        cartridge: &cartridge::LR22,
        barrel: 0.254,
        peak: 151.2,
        exposure: [70.3, 71.3, 61.9],
        around: [156.2, 155.9, 153.5, 147.0, 145.0, 138.7],
    },
];

/// The first millisecond of a blast from just before its front, faded out.
fn first(wave: &[f32]) -> Vec<f64> {
    const KEPT: usize = (1e-3 * RATE) as usize;
    const FADED: usize = 24;
    let peak = wave.iter().fold(0.0f32, |m, p| m.max(*p));
    let front = wave.iter().position(|p| *p > 0.05 * peak).unwrap_or(0);
    wave[front.saturating_sub(2)..]
        .iter()
        .take(KEPT)
        .enumerate()
        .map(|(i, p)| {
            let gone = (i + FADED + 1).saturating_sub(KEPT) as f64 / FADED as f64;
            f64::from(*p) * (0.5 + 0.5 * (std::f64::consts::PI * gone).cos())
        })
        .collect()
}

pub fn exposure_db(wave: &[f32], (low, high): (f64, f64)) -> f64 {
    const TONES: usize = 24;
    let wave = first(wave);
    let energy: f64 = (0..TONES)
        .map(|i| {
            let hz = low + (i as f64 + 0.5) / TONES as f64 * (high - low);
            let turn = std::f64::consts::TAU * hz / RATE;
            let (re, im) = wave
                .iter()
                .enumerate()
                .fold((0.0, 0.0), |(re, im), (k, p)| {
                    let (sin, cos) = (turn * k as f64).sin_cos();
                    (re + p * cos, im + p * sin)
                });
            (re * re + im * im) / (RATE * RATE)
        })
        .sum();
    10.0 * (energy / TONES as f64 / 4e-10).log10()
}
