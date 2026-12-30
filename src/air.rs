//! The air the sound travels through: a warm, humid coastal day.

use crate::gas::RATE;

pub const TEMPERATURE_K: f64 = 300.0;
pub const RELATIVE_HUMIDITY: f64 = 70.0;
pub const PRESSURE_PA: f64 = 101_325.0;
pub const GAS_CONSTANT: f64 = 287.05;
pub const GAMMA: f64 = 1.4;
pub const DENSITY: f64 = PRESSURE_PA / (GAS_CONSTANT * TEMPERATURE_K);
/// `sqrt(1.4 * 287.05 * 300)`, in m/s.
pub const SOUND_SPEED: f64 = 347.2;
/// The coefficient of nonlinearity, `(gamma + 1) / 2`.
pub const NONLINEARITY: f64 = (GAMMA + 1.0) / 2.0;

/// The bands every frequency-dependent loss is computed in, and where one
/// band gives way to the next.
pub const BANDS_HZ: [f64; 3] = [250.0, 1_500.0, 8_000.0];
pub const CROSSOVERS_HZ: [f64; 2] = [600.0, 3_500.0];

/// What this air takes from a pure tone, in dB per metre.
pub fn absorption_db_per_m(frequency: f64) -> f64 {
    absorption_in(TEMPERATURE_K, RELATIVE_HUMIDITY, frequency)
}

/// ISO 9613-1, for any air at sea level: kelvin, per cent and Hz to dB per
/// metre.
pub fn absorption_in(kelvin: f64, humidity: f64, frequency: f64) -> f64 {
    const REFERENCE_K: f64 = 293.15;
    const TRIPLE_POINT_K: f64 = 273.16;
    let t = kelvin / REFERENCE_K;
    let saturation = 10f64.powf(-6.8346 * (TRIPLE_POINT_K / kelvin).powf(1.261) + 4.6151);
    let water = humidity * saturation;
    let oxygen = 24.0 + 4.04e4 * water * (0.02 + water) / (0.391 + water);
    let nitrogen =
        t.powf(-0.5) * (9.0 + 280.0 * water * (-4.170 * (t.powf(-1.0 / 3.0) - 1.0)).exp());
    let f2 = frequency * frequency;
    8.686
        * f2
        * (1.84e-11 * t.sqrt()
            + t.powf(-2.5)
                * (0.012_75 * (-2239.1 / kelvin).exp() / (oxygen + f2 / oxygen)
                    + 0.1068 * (-3352.0 / kelvin).exp() / (nitrogen + f2 / nitrogen)))
}

/// The pressure left in each band after `metres` of air.
pub fn transmission(metres: f64) -> [f32; 3] {
    BANDS_HZ.map(|f| 10f64.powf(-absorption_db_per_m(f) * metres / 20.0) as f32)
}

/// `wave`, at [`RATE`], after `metres` of air.
pub fn absorb(wave: &[f32], metres: f64) -> Vec<f32> {
    /// The answer to a click fits in this many samples either side.
    const SIDE: usize = 96;
    const TONES: usize = 512;
    let left: Vec<f64> = (0..TONES)
        .map(|i| {
            let hz = (i as f64 + 0.5) * 0.5 * RATE / TONES as f64;
            10f64.powf(-absorption_db_per_m(hz) * metres / 20.0)
        })
        .collect();
    let click: Vec<f32> = (0..=SIDE)
        .map(|n| {
            let turn = std::f64::consts::PI * n as f64 / TONES as f64;
            let sum: f64 = left
                .iter()
                .enumerate()
                .map(|(i, l)| l * ((i as f64 + 0.5) * turn).cos())
                .sum();
            // Cut off sharply it would leave notches where little is left.
            let out = (2.0 * n as f64 / (SIDE + 1) as f64 - 1.0).max(0.0);
            let taper = (0.5 * std::f64::consts::PI * out).cos();
            (sum / TONES as f64 * taper * taper) as f32
        })
        .collect();
    let mut out: Vec<f32> = wave.iter().map(|x| x * click[0]).collect();
    // A tap at a time over the whole wave: that way the compiler takes many
    // samples at once.
    for (n, tap) in click.iter().enumerate().skip(1) {
        let later = n.min(wave.len());
        for (o, x) in out[later..].iter_mut().zip(wave) {
            *o += tap * x;
        }
        for (o, x) in out.iter_mut().zip(&wave[later..]) {
            *o += tap * x;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_loses_what_the_standard_takes_from_each_tone() {
        let mut click = vec![0.0; 401];
        click[200] = 1.0;
        let heard = absorb(&click, 256.0);
        for hz in [250.0, 1e3, 4e3, 8e3] {
            let turn = std::f64::consts::TAU * hz / RATE;
            let left: f64 = heard
                .iter()
                .enumerate()
                .map(|(i, x)| f64::from(*x) * (turn * (i as f64 - 200.0)).cos())
                .sum();
            let loss = -20.0 * left.log10();
            let standard = 256.0 * absorption_db_per_m(hz);
            assert!(
                (loss - standard).abs() < 0.5,
                "{hz} Hz: {loss} against {standard}"
            );
        }
    }

    /// The higher, the less is left: no tone is taken out on its own.
    #[test]
    fn far_off_the_treble_falls_without_notches() {
        let mut click = vec![0.0; 401];
        click[200] = 1.0;
        for metres in [28.0, 66.0, 160.0] {
            let heard = absorb(&click, metres);
            let left = |hz: f64| -> f64 {
                let turn = std::f64::consts::TAU * hz / RATE;
                (heard.iter().enumerate())
                    .map(|(i, x)| f64::from(*x) * (turn * (i as f64 - 200.0)).cos())
                    .sum::<f64>()
                    .abs()
            };
            for khz in 2..46 {
                let hz = 1e3 * f64::from(khz);
                let (lower, higher) = (left(hz), left(hz + 1e3));
                assert!(higher < lower.max(3e-4), "{metres} m, {hz} Hz");
            }
        }
    }

    #[test]
    fn the_sound_speed_is_that_of_the_air() {
        let c = (GAMMA * GAS_CONSTANT * TEMPERATURE_K).sqrt();
        assert!((c - SOUND_SPEED).abs() < 0.1, "{c}");
    }

    /// ISO 9613-2:1996, table 2, dB/km from 500 Hz to 8 kHz.
    #[test]
    fn absorption_agrees_with_the_standards_table() {
        for (celsius, humidity, row) in [
            (10.0, 70.0, [1.9, 3.7, 9.7, 32.8, 117.0]),
            (20.0, 70.0, [2.8, 5.0, 9.0, 22.9, 76.6]),
            (30.0, 70.0, [3.1, 7.4, 12.7, 23.1, 59.3]),
        ] {
            for (published, hz) in row.into_iter().zip([500.0, 1e3, 2e3, 4e3, 8e3]) {
                let km = 1e3 * absorption_in(celsius + 273.15, humidity, hz);
                assert!(
                    (km - published).abs() < 0.05 + 0.02 * published,
                    "{celsius} C, {hz} Hz: {km}"
                );
            }
        }
    }
}
