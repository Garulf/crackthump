//! Holds the simulation against published measurements and exact solutions:
//! `cargo run --release --example accuracy [-- <part of a heading>]`.
//! Ends with an error when anything is further off than its source allows.

mod exact;
mod grid;
mod measured;
mod town;

use std::process::ExitCode;

use crackthump::acoustics::{
    Between, DIRECTIONS, LEAKS_DB, Material, Surroundings, Vec3, Way, along, beside, boxed,
    diffraction, direction, length, sub, through,
};
use crackthump::air;
use crackthump::arsenal::{Gun, Muzzle, gun};
use crackthump::blast::{self, Directivity};
use crackthump::cartridge::{self, Cartridge};
use crackthump::gas::RATE;
use crackthump::head;
use crackthump::interior::{NOMINAL, burn, calibrate};
use crackthump::mixer::{Bands, Crossover, Destination, Mixer, OUTPUT_RATE, Place, Voice};
use crackthump::rng::Rng;
use crackthump::scene::{Beyond, Head, Listener, Round, Shot, Site, aged_for, compose};
use crackthump::shockwave;
use exact::{BIN, Door, Hall, Screen};
use measured::OCTAVES;
use town::Town;

const INCH: f64 = 0.0254;
const FOOT: f64 = 0.3048;

/// How far ours may lie from the reference.
#[derive(Clone, Copy)]
enum Within {
    /// The reference's own unit.
    By(f64),
    /// A share of the reference.
    Share(f64),
}

struct Check {
    what: String,
    ours: f64,
    reference: f64,
    within: Within,
}

impl Check {
    fn off(&self) -> f64 {
        match self.within {
            Within::By(most) => (self.ours - self.reference).abs() / most,
            Within::Share(most) => (self.ours / self.reference - 1.0).abs() / most,
        }
    }

    fn print(&self) {
        let (gap, most) = match self.within {
            Within::By(most) => (
                format!("{:+.2}", self.ours - self.reference),
                format!("{most:.2}"),
            ),
            Within::Share(most) => (
                format!("{:+.1} %", 100.0 * (self.ours / self.reference - 1.0)),
                format!("{:.0} %", 100.0 * most),
            ),
        };
        let mark = if self.off() > 1.0 { "OFF" } else { "" };
        println!(
            "  {:<44} {:>10.2} {:>10.2} {gap:>9} {most:>6} {mark}",
            self.what, self.ours, self.reference
        );
    }
}

struct Part {
    heading: &'static str,
    source: String,
    checks: Vec<Check>,
}

type Work = fn() -> Part;

const PARTS: &[(&str, Work)] = &[
    ("flight noise", flight_noise),
    ("speed by barrel, 5.56", speeds_556),
    ("speed by barrel, 5.56 short", speeds_556_short),
    ("speed by barrel, 5.56 inch by inch", speeds_inch_by_inch),
    ("pressure at the muzzle", muzzle_pressure),
    ("speed by barrel, .308", speeds_308),
    ("speed by barrel, 9 mm", speeds_9),
    ("blast on a grid, strength", blast_on_a_grid),
    ("blast on a grid, by angle", blast_on_a_grid_by_angle),
    ("blast from shot to shot", shot_to_shot),
    ("blast around an M16", blast_around_m16),
    ("blast by barrel", blast_inch_by_inch),
    ("blast around six guns", blast_around),
    ("bass", bass),
    ("silencer", silencer),
    ("crack length", crack_length),
    ("crack strength", crack_strength),
    ("crack arrival", crack_arrival),
    ("air, pure tones", air_tones),
    ("air, as played", air_played),
    ("ageing in steps", ageing_steps),
    ("edges", edges),
    ("walls", walls),
    ("rooms", rooms),
    ("bullets in rooms", bullets_in_rooms),
    ("town", through_a_town),
    ("doors", out_of_a_door),
    ("doors, coming in", in_by_a_door),
];

fn main() -> ExitCode {
    let wanted = std::env::args().nth(1).unwrap_or_default();
    let parts: Vec<Part> = std::thread::scope(|scope| {
        let running: Vec<_> = PARTS
            .iter()
            .filter(|(name, _)| name.contains(&wanted))
            .map(|(_, work)| scope.spawn(work))
            .collect();
        running
            .into_iter()
            .map(|r| r.join().expect("a check panicked"))
            .collect()
    });
    for part in &parts {
        println!("\n{}\n  {}", part.heading, part.source);
        println!(
            "  {:<44} {:>10} {:>10} {:>9} {:>6}",
            "", "ours", "reference", "apart", "most"
        );
        part.checks.iter().for_each(Check::print);
    }
    println!("\nWithin what the source allows:");
    let mut all_good = true;
    for part in &parts {
        let good = part.checks.iter().filter(|c| c.off() <= 1.0).count();
        all_good &= good == part.checks.len();
        println!("  {:<62} {good:>3} of {}", part.heading, part.checks.len());
    }
    if all_good {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn speeds(
    heading: &'static str,
    source: &str,
    cartridge: &Cartridge,
    table: &[(f64, f64)],
    within: f64,
) -> Part {
    let tuned = calibrate(cartridge);
    let speed = |inches: f64| burn(cartridge, inches * INCH, tuned, NOMINAL).velocity;
    Part {
        heading,
        source: source.into(),
        checks: table
            .iter()
            .map(|(inches, feet)| Check {
                what: format!("{inches} inch barrel, m/s"),
                ours: speed(*inches),
                reference: feet * FOOT,
                within: Within::Share(within),
            })
            .collect(),
    }
}

/// Another maker's load: only how the speed falls with the barrel counts.
fn speeds_against_longest(
    heading: &'static str,
    source: &str,
    cartridge: &Cartridge,
    table: &[(f64, f64)],
    within: f64,
) -> Part {
    let mut part = speeds(heading, source, cartridge, table, within);
    let scale = part.checks[0].ours / part.checks[0].reference;
    for check in &mut part.checks {
        check.reference *= scale;
    }
    part.checks.remove(0);
    part
}

fn speeds_556() -> Part {
    speeds(
        "Muzzle velocity of M855 from one barrel cut shorter and shorter",
        measured::CUT_DOWN_556,
        &cartridge::NATO556,
        measured::M855_CUT_DOWN,
        0.03,
    )
}

fn speeds_556_short() -> Part {
    speeds(
        "Muzzle velocity of M855 from short barrels",
        measured::SHORT_556,
        &cartridge::NATO556,
        measured::M855_SHORT,
        0.03,
    )
}

fn speeds_308() -> Part {
    speeds_against_longest(
        "Fall of .308 velocity from a 28 inch barrel",
        measured::CUT_DOWN_308,
        &cartridge::NATO762,
        measured::BALL_308,
        0.03,
    )
}

fn speeds_9() -> Part {
    speeds_against_longest(
        "Fall of 9 mm velocity from a 16 inch barrel",
        measured::BY_THE_INCH_9,
        &cartridge::LUGER9,
        measured::LUGER,
        // Ours is NATO's hot load, not the mean of ten from the shops.
        0.06,
    )
}

/// The guns of the measurements that the table lacks.
fn sample(model: &str, barrel_mm: f64, muzzle: Muzzle) -> Gun {
    let mut gun = *gun(model).unwrap();
    gun.barrel = barrel_mm * 1e-3;
    gun.muzzle = muzzle;
    gun
}

const GLOCK: &str = "Glock 17";
const M1911: &str = "Colt M1911A1";
const PYTHON: &str = "Colt Python";
const PUMP: &str = "Remington 870";
const M4: &str = "Colt M4A1";
const RIMFIRE: &str = "Ruger 10/22";
const REMINGTON_308: &str = "Remington 700 AICS";

fn ar15() -> Gun {
    sample(M4, 406.0, Muzzle::FlashHider)
}

/// Shots of one gun, 1 m from the muzzle.
struct Shots(Vec<blast::Blast>);

impl Shots {
    fn of(gun: &Gun, muzzle: Muzzle, count: usize) -> Self {
        let tuned = calibrate(gun.cartridge);
        let mut rng = Rng::new(41);
        Self(
            (0..count)
                .map(|_| blast::fire(gun, muzzle, tuned, true, &mut rng))
                .collect(),
        )
    }

    /// What a microphone gets of each at `metres` and `degrees` from the bore.
    fn at(&self, metres: f64, degrees: f64) -> impl Iterator<Item = Vec<f32>> {
        self.0.iter().map(move |shot| {
            let lean = shot.directivity.towards(degrees.to_radians().cos() as f32);
            let air = air::transmission(metres);
            let gains = std::array::from_fn(|b| lean * air[b] / metres as f32);
            weighed(&blast::travel(&shot.wave, 1.0, metres), gains)
        })
    }

    fn mean(&self, metres: f64, degrees: f64, of: fn(&[f32]) -> f64) -> f64 {
        self.at(metres, degrees).map(|w| of(&w)).sum::<f64>() / self.0.len() as f64
    }
}

/// The mixer's split into bands, at the rate the waves are kept at.
fn weighed(wave: &[f32], gains: [f32; 3]) -> Vec<f32> {
    let crossover = Crossover::at(RATE);
    let gains = crossover.fit(gains);
    let mut bands = Bands::default();
    wave.iter()
        .map(|x| crossover.weigh(&mut bands, *x, gains))
        .collect()
}

fn peak(wave: &[f32]) -> f64 {
    f64::from(wave.iter().fold(0.0f32, |m, p| m.max(p.abs())))
}

fn db(pascals: f64) -> f64 {
    20.0 * (pascals / 20e-6).log10()
}

fn peak_db(wave: &[f32]) -> f64 {
    db(peak(wave))
}

/// Over 9 ms from just before the front, as Maher and Shaw did.
fn level_db(wave: &[f32]) -> f64 {
    const WINDOW: f64 = 9e-3;
    let energy: f64 = wave
        .iter()
        .take((WINDOW * RATE) as usize)
        .map(|p| f64::from(*p).powi(2))
        .sum();
    db((energy / (WINDOW * RATE)).sqrt())
}

const GRID: &str = "computed: the same gas on a two-dimensional grid (grid.rs)";

fn solved_guns() -> impl Iterator<Item = (Shots, &'static grid::Solved)> {
    grid::SOLVED.iter().map(|solved| {
        let mut gun = sample(M4, 1e3 * solved.barrel, Muzzle::Bare);
        gun.cartridge = solved.cartridge;
        (Shots::of(&gun, Muzzle::Bare, 4), solved)
    })
}

fn blast_on_a_grid() -> Part {
    let mut checks = vec![];
    for (shots, solved) in solved_guns() {
        let mean = |of: &dyn Fn(&[f32]) -> f64| {
            shots.0.iter().map(|s| of(&s.wave)).sum::<f64>() / shots.0.len() as f64
        };
        checks.push(Check {
            what: format!("{}, peak", solved.name),
            ours: mean(&peak_db),
            reference: solved.peak,
            within: Within::By(2.0),
        });
        for (band, reference) in grid::BANDS.into_iter().zip(solved.exposure) {
            checks.push(Check {
                what: format!("{}, {} to {} Hz", solved.name, band.0, band.1),
                ours: mean(&|w| grid::exposure_db(w, band)),
                reference,
                within: Within::By(3.0),
            });
        }
    }
    Part {
        heading: "Blast of a bare muzzle over all directions, dB at 1 m",
        source: GRID.into(),
        checks,
    }
}

fn blast_on_a_grid_by_angle() -> Part {
    let mut checks = vec![];
    for (shots, solved) in solved_guns() {
        for (degrees, reference) in grid::DEGREES.into_iter().zip(solved.around) {
            checks.push(Check {
                what: format!("{}, {degrees} degrees", solved.name),
                ours: shots.mean(1.0, degrees, peak_db),
                reference,
                within: Within::By(3.0),
            });
        }
    }
    Part {
        heading: "Peak of a bare muzzle's blast by angle, dB at 1 m",
        source: GRID.into(),
        checks,
    }
}

/// Ten shots of each gun: the extremes lie 3 deviations apart on average.
fn shot_to_shot() -> Part {
    let spread = |gun: &Gun| {
        let shots = Shots::of(gun, gun.muzzle, 10);
        let peaks: Vec<f64> = shots.at(3.0, 0.0).map(|w| peak(&w)).collect();
        let mean = peaks.iter().sum::<f64>() / 10.0;
        let most = peaks.iter().copied().fold(0.0, f64::max);
        let least = peaks.iter().copied().fold(f64::MAX, f64::min);
        100.0 * (most - least) / mean
    };
    Part {
        heading: "Loudest less quietest peak of ten shots, % of the mean",
        source: measured::TEN_SHOTS.into(),
        checks: [
            ("Colt M1911A1, .45", sample(M1911, 127.0, Muzzle::Bare), 9.3),
            (
                ".308 bolt rifle",
                sample(REMINGTON_308, 610.0, Muzzle::Bare),
                16.8,
            ),
            ("AR-15, 5.56", ar15(), 13.3),
        ]
        .into_iter()
        .map(|(name, gun, measured)| Check {
            what: name.into(),
            ours: spread(&gun),
            reference: measured,
            within: Within::Share(0.6),
        })
        .collect(),
    }
}

fn blast_around_m16() -> Part {
    let gun = sample(M4, 508.0, Muzzle::FlashHider);
    let shots = Shots::of(&gun, gun.muzzle, 8);
    let ours: [f64; 11] = std::array::from_fn(|i| shots.mean(3.67, 15.0 * (i + 1) as f64, peak_db));
    let mean = |levels: [f64; 11]| levels.iter().sum::<f64>() / 11.0;
    let (our_mean, their_mean) = (mean(ours), mean(measured::M16_AROUND));
    let mut checks = vec![Check {
        what: "mean of all angles".into(),
        ours: our_mean,
        reference: their_mean,
        // The two studies of this rifle lie 3 to 4 dB apart.
        within: Within::By(4.0),
    }];
    checks.extend((0..11).map(|i| Check {
        what: format!("{} degrees against the mean", 15 * (i + 1)),
        ours: ours[i] - our_mean,
        reference: measured::M16_AROUND[i] - their_mean,
        within: Within::By(2.0),
    }));
    Part {
        heading: "Peak 3.67 m from an M16A4, dB",
        source: measured::QUANTICO.into(),
        checks,
    }
}

/// That lot as it shot from the 20 inch barrel.
fn slower_lot() -> Cartridge {
    Cartridge {
        test_velocity: 2979.0 * FOOT,
        ..cartridge::NATO556
    }
}

fn muzzle_pressure() -> Part {
    const PSI: f64 = 6894.76;
    let lot = slower_lot();
    let tuned = calibrate(&lot);
    Part {
        heading: "Pressure behind an M855 bullet as it leaves, MPa",
        source: format!(
            "{}\n  given: its speed from 20 inches; the readings are raised by {:.0} %, as such a gauge reads low",
            measured::CUT_INCH_BY_INCH,
            100.0 * (measured::GAUGE_READS_LOW - 1.0)
        ),
        checks: measured::M855_INCH_BY_INCH
            .iter()
            .map(|(inches, psi, _, _)| {
                let exit = burn(&lot, inches * INCH, tuned, NOMINAL);
                Check {
                    what: format!("{inches} inch barrel"),
                    ours: 1e-6 * exit.pressure / (1.0 + lot.charge / (3.0 * lot.bullet_mass)),
                    reference: 1e-6 * psi * PSI * measured::GAUGE_READS_LOW,
                    within: Within::Share(0.15),
                }
            })
            .collect(),
    }
}

fn speeds_inch_by_inch() -> Part {
    let table: Vec<(f64, f64)> = measured::M855_INCH_BY_INCH
        .iter()
        .map(|r| (r.0, r.2))
        .collect();
    speeds(
        "Muzzle velocity of a slower lot of M855, cut inch by inch",
        measured::CUT_INCH_BY_INCH,
        &slower_lot(),
        &table,
        // Their own neighbours differ by up to 4 %.
        0.05,
    )
}

fn blast_inch_by_inch() -> Part {
    let mut gun = sample(M4, 508.0, Muzzle::Bare);
    let lot: &'static Cartridge = Box::leak(Box::new(slower_lot()));
    gun.cartridge = lot;
    Part {
        heading: "Peak a metre to the left of that barrel, dBA",
        source: measured::CUT_INCH_BY_INCH.into(),
        checks: measured::M855_INCH_BY_INCH
            .iter()
            .map(|(inches, _, _, level)| {
                gun.barrel = inches * INCH;
                Check {
                    what: format!("{inches} inch barrel"),
                    ours: Shots::of(&gun, Muzzle::Bare, 3).mean(1.0, 90.0, a_weighted_peak),
                    reference: *level,
                    within: Within::By(3.0),
                }
            })
            .collect(),
    }
}

/// The peak after the A weighting of IEC 61672: four zeros at nothing, poles
/// at 20.6 (twice), 107.7, 737.9 and 12,194 Hz (twice).
fn a_weighted_peak(wave: &[f32]) -> f64 {
    let pole = |hz: f64| 1.0 - (-std::f64::consts::TAU * hz / RATE).exp();
    let mut wave: Vec<f64> = wave.iter().map(|p| f64::from(*p)).collect();
    for (hz, high_pass) in [
        (20.6, true),
        (20.6, true),
        (107.7, true),
        (737.9, true),
        (12_194.0, false),
        (12_194.0, false),
    ] {
        let mut low = 0.0;
        for x in &mut wave {
            low += pole(hz) * (*x - low);
            *x = if high_pass { *x - low } else { low };
        }
    }
    const AT_1_KHZ: f64 = 1.2589;
    db(AT_1_KHZ * wave.iter().fold(0.0f64, |m, p| m.max(p.abs())))
}

fn blast_around() -> Part {
    let guns = [
        sample(REMINGTON_308, 610.0, Muzzle::Bare),
        sample(REMINGTON_308, 457.0, Muzzle::Bare),
        sample(PUMP, 457.0, Muzzle::Bare),
        sample(PYTHON, 76.0, Muzzle::Bare),
        sample(GLOCK, 102.0, Muzzle::Bare),
        sample(M1911, 127.0, Muzzle::Bare),
    ];
    let mut checks = vec![];
    for (mut gun, (name, levels)) in guns.into_iter().zip(measured::LEVELS) {
        if name.starts_with(".223") {
            gun.cartridge = &cartridge::NATO556;
        }
        let shots = Shots::of(&gun, Muzzle::Bare, 3);
        for (degrees, level) in measured::AZIMUTHS.into_iter().zip(levels) {
            // The shooter's head and shoulder stand before the last two.
            if degrees < 170.0 {
                checks.push(Check {
                    what: format!("{name}, {degrees} degrees"),
                    ours: shots.mean(3.0, degrees, level_db),
                    reference: level,
                    within: Within::By(3.0),
                });
            }
        }
    }
    Part {
        heading: "Level of the first 9 ms 3 m from the muzzle by angle, dB",
        source: measured::TEN_GUNS_AROUND.into(),
        checks,
    }
}

fn tone_db(wave: &[f32], hz: f64) -> f64 {
    let turn = std::f64::consts::TAU * hz / RATE;
    let (re, im) = wave
        .iter()
        .enumerate()
        .fold((0.0, 0.0), |(re, im), (i, p)| {
            let (sin, cos) = (turn * i as f64).sin_cos();
            (re + f64::from(*p) * cos, im + f64::from(*p) * sin)
        });
    20.0 * f64::hypot(re, im).log10()
}

fn bass() -> Part {
    let shots = Shots::of(&sample(M4, 508.0, Muzzle::Bare), Muzzle::Bare, 3);
    let mut checks = vec![];
    for (degrees, levels) in measured::BASS_556 {
        let waves: Vec<_> = shots.at(10.0, degrees).collect();
        let mean = |hz| waves.iter().map(|w| tone_db(w, hz)).sum::<f64>() / waves.len() as f64;
        for (hz, level) in measured::BASS_HZ.into_iter().zip(levels) {
            checks.push(Check {
                what: format!("5.56, {degrees} degrees, {hz} Hz"),
                ours: mean(hz) - mean(500.0),
                reference: level,
                within: Within::By(3.0),
            });
        }
    }
    Part {
        heading: "Bass of a rifle 10 m off, dB against its 500 Hz",
        source: measured::RIFLE_FROM_20_HZ.into(),
        checks,
    }
}

fn bench_guns() -> [Gun; 4] {
    let mut rifle_223 = sample(REMINGTON_308, 610.0, Muzzle::Bare);
    rifle_223.cartridge = &cartridge::NATO556;
    [
        sample(RIMFIRE, 254.0, Muzzle::Bare),
        sample(RIMFIRE, 533.0, Muzzle::Bare),
        rifle_223,
        sample(REMINGTON_308, 610.0, Muzzle::Bare),
    ]
}

fn silencer() -> Part {
    Part {
        heading: "What a silencer takes off the peak beside the muzzle, dB",
        source: measured::SILENCERS.into(),
        checks: bench_guns()
            .iter()
            .zip(measured::BESIDE)
            .map(|(gun, (name, bare, silenced))| {
                let level = |muzzle| Shots::of(gun, muzzle, 3).mean(0.6, 90.0, peak_db);
                Check {
                    what: name.into(),
                    ours: level(Muzzle::Bare) - level(Muzzle::Suppressor),
                    reference: bare - silenced,
                    within: Within::By(4.0),
                }
            })
            .collect(),
    }
}

const CRACKING: [(&Cartridge, f64); 3] = [
    (&cartridge::NATO556, 900.0),
    (&cartridge::NATO762, 838.0),
    (&cartridge::BMG50, 850.0),
];
/// The sensors stood about this far down the range.
const DOWN_THE_RANGE: f64 = 100.0;

fn crack_length() -> Part {
    let mut checks = vec![];
    for ((cartridge, velocity), (name, factor, power)) in
        CRACKING.into_iter().zip(measured::CRACK_LENGTHS)
    {
        for aside in [3.0, 10.0, 25.0] {
            let crack =
                shockwave::crack(cartridge, velocity, DOWN_THE_RANGE, aside, 500.0).unwrap();
            checks.push(Check {
                what: format!("{name}, {aside} m aside"),
                ours: crack.duration * 1e6,
                reference: factor * aside.powf(power),
                within: Within::Share(0.15),
            });
        }
    }
    Part {
        heading: "Length of a passing bullet's crack, microseconds",
        source: measured::CRACKS.into(),
        checks,
    }
}

/// A shock's strength is what makes the wave grow longer as it goes: both
/// ends run from the middle at half `NONLINEARITY * p / (rho c^2)` of the
/// speed of sound each, along rays that leave the path at the shock's angle.
fn crack_strength() -> Part {
    let mut checks = vec![];
    for ((cartridge, velocity), (name, factor, power)) in
        CRACKING.into_iter().zip(measured::CRACK_LENGTHS)
    {
        for aside in [3.0, 10.0, 25.0] {
            let crack =
                shockwave::crack(cartridge, velocity, DOWN_THE_RANGE, aside, 500.0).unwrap();
            let growth_per_metre =
                1e-6 * factor * power * aside.powf(power - 1.0) * aside / crack.distance;
            let pascals =
                air::DENSITY * air::SOUND_SPEED.powi(3) / air::NONLINEARITY * growth_per_metre;
            checks.push(Check {
                what: format!("{name}, {aside} m aside"),
                ours: db(crack.peak),
                reference: db(pascals),
                // The slope of a fit to 196 shots is less sure than the fit.
                within: Within::By(4.0),
            });
        }
    }
    Part {
        heading: "Peak of a passing bullet's crack, dB, from how the measured length grows",
        source: measured::CRACKS.into(),
        checks,
    }
}

fn crack_arrival() -> Part {
    const LOSS: f64 = 0.0011;
    let mut checks = vec![];
    for (ahead, aside) in [(30.0, 1.0), (100.0, 5.0), (200.0, 40.0), (300.0, 10.0)] {
        let crack = shockwave::crack(&cartridge::NATO556, 900.0, ahead, aside, 500.0).unwrap();
        checks.push(Check {
            what: format!("{ahead} m down the range, {aside} m aside"),
            ours: 1e3 * (crack.made_after + crack.distance / air::SOUND_SPEED),
            reference: 1e3 * exact::first_crack(900.0, LOSS, ahead, aside),
            within: Within::By(0.2),
        });
    }
    Part {
        heading: "When a 5.56 bullet's crack arrives, ms after the shot",
        source: "exact: the quickest way over any point of the bullet's path".into(),
        checks,
    }
}

/// The pitch the standard means by an octave's round name.
fn exact_octave(hz: f64) -> f64 {
    1e3 * 10f64.powf(0.3 * (hz / 1e3).log2().round())
}

fn air_tones() -> Part {
    let mut checks = vec![];
    for (celsius, humidity, row) in measured::AIR_TABLE {
        for (hz, published) in OCTAVES.into_iter().zip(row) {
            checks.push(Check {
                what: format!("{celsius} C, {humidity} %, {hz} Hz"),
                ours: 1e3 * air::absorption_in(celsius + 273.15, humidity, exact_octave(hz)),
                reference: published,
                within: Within::By(0.06 + 0.01 * published),
            });
        }
    }
    Part {
        heading: "What the air takes, dB/km",
        source: format!("{}, table 2", measured::AIR),
        checks,
    }
}

fn loss_played(gains: [f32; 3], hz: f64) -> f64 {
    let rate = f64::from(OUTPUT_RATE);
    let crossover = Crossover::at(rate);
    -20.0 * f64::from(crossover.response(crossover.fit(gains), hz, rate)).log10()
}

fn air_played() -> Part {
    let mut checks = vec![];
    for metres in [50.0, 200.0, 500.0] {
        let (kept, rest) = aged_for(metres);
        let mut click = vec![0.0; 401];
        click[200] = 1.0;
        let click = air::absorb(&click, kept);
        for hz in OCTAVES {
            checks.push(Check {
                what: format!("{metres} m, {hz} Hz"),
                ours: exact::loss_db(&click, hz) + loss_played(rest, hz),
                reference: metres * air::absorption_db_per_m(hz),
                within: Within::By(2.0 + 0.1 * metres * air::absorption_db_per_m(hz)),
            });
        }
    }
    Part {
        heading: "What the air takes of each octave of a blast as played, dB",
        source: "not a measurement: our own ISO 9613-1 figure, to test the filters that play it"
            .into(),
        checks,
    }
}

/// A round's blast is kept at a few distances and played from the nearest.
fn ageing_steps() -> Part {
    let gun = ar15();
    let shot = blast::fire(
        &gun,
        gun.muzzle,
        calibrate(gun.cartridge),
        true,
        &mut Rng::new(3),
    );
    let at = |metres: f64| peak_db(&blast::travel(&shot.wave, 1.0, metres));
    Part {
        heading: "Peak of a 5.56 blast played from the nearest kept distance, dB",
        source: "not a measurement: our own blast aged to that very distance".into(),
        checks: [2.8, 11.0, 45.0, 90.0, 360.0]
            .into_iter()
            .map(|metres| Check {
                what: format!("{metres} m"),
                ours: at(aged_for(metres).0),
                reference: at(metres),
                within: Within::By(1.0),
            })
            .collect(),
    }
}

fn edges() -> Part {
    let mut checks = vec![];
    for (name, screen) in [
        (
            "just hidden",
            Screen {
                gun: (10.0, 0.1),
                listener: (5.0, 0.1),
            },
        ),
        (
            "low wall",
            Screen {
                gun: (15.0, 0.5),
                listener: (2.0, 0.5),
            },
        ),
        (
            "round a corner",
            Screen {
                gun: (8.0, 2.0),
                listener: (6.0, 2.0),
            },
        ),
        (
            "over a house",
            Screen {
                gun: (20.0, 6.0),
                listener: (12.0, 6.0),
            },
        ),
        (
            "right behind",
            Screen {
                gun: (3.0, 4.0),
                listener: (1.0, 4.0),
            },
        ),
    ] {
        let below = |away: f64, down: f64| [away as f32, 0.0, -down as f32];
        let (gun, listener) = (screen.gun, screen.listener);
        let gains = diffraction(
            below(-gun.0, gun.1),
            [0.0; 3],
            below(listener.0, listener.1),
        )
        .map(|g| g * screen.straight() as f32);
        for hz in OCTAVES {
            checks.push(Check {
                what: format!("{name}, {hz} Hz"),
                ours: loss_played(gains, hz),
                reference: -screen.loss_db(hz),
                within: Within::By(3.0),
            });
        }
    }
    for (name, over) in [
        ("just in sight", 0.1),
        ("in sight", 0.5),
        ("well in sight", 1.5),
    ] {
        let screen = Screen {
            gun: (6.0, -over),
            listener: (4.0, -over),
        };
        let gains = beside([-6.0, 0.0, over as f32], [0.0; 3], [4.0, 0.0, over as f32]);
        for hz in OCTAVES {
            checks.push(Check {
                what: format!("{name}, {hz} Hz"),
                ours: loss_played(gains, hz),
                reference: -screen.loss_db(hz),
                within: Within::By(3.0),
            });
        }
    }
    Part {
        heading: "What an edge in the way takes, dB",
        source: "exact: a point source by a rigid half plane (Svensson and others 1999)".into(),
        checks,
    }
}

/// Energy through the gaps of a real building, between the bands' figures.
fn leaked(hz: f64) -> f64 {
    let [low, middle, high] = LEAKS_DB.map(f64::from);
    let [a, b, c] = air::BANDS_HZ.map(f64::log2);
    let at = hz.log2().clamp(a, c);
    let db = if at < b {
        low + (middle - low) * (at - a) / (b - a)
    } else {
        middle + (high - middle) * (at - b) / (c - b)
    };
    10f64.powf(-db / 10.0)
}

fn walls() -> Part {
    let ours = [
        (Material::Concrete, 0.103),
        (Material::Brick, 0.125),
        (Material::Glass, 0.006),
        (Material::Wood, 0.020),
        (Material::Plaster, 0.124),
    ];
    let mut checks = vec![];
    for ((material, thickness), (name, losses)) in ours.into_iter().zip(measured::TRANSMISSION) {
        for (hz, loss) in OCTAVES.into_iter().zip(losses) {
            let sealed = 10f64.powf(-loss / 10.0);
            checks.push(Check {
                what: format!("{name}, {hz} Hz"),
                ours: loss_played(through(material, thickness), hz),
                reference: -10.0 * (sealed + leaked(hz)).log10(),
                within: Within::By(5.0),
            });
        }
    }
    Part {
        heading: "What a wall takes with the leaks of a real building, dB",
        source: format!(
            "{}, table 5.2\n  given: the leaks, which we added to the sealed walls measured there",
            measured::WALLS
        ),
        checks,
    }
}

const GUN: Vec3 = [1.2, 2.0, 0.2];
const AIM: Vec3 = [0.0, 1.0, 0.0];

/// What a blast is 16 m out, where it comes back from what is round it: the rays
/// know nothing of its losing strength by being loud, nor of how long it lasts.
struct Worn {
    /// The part of its energy left, of what it had where it is heard itself.
    left: [f64; 3],
    /// How its energy is spread over the bins from its arrival on.
    lasts: Vec<[f64; 3]>,
}

impl Worn {
    fn of(gun: &Gun, muzzle: Muzzle, from: f64) -> Self {
        const ECHOED: f64 = 16.0;
        let tuned = calibrate(gun.cartridge);
        let fired = blast::fire(gun, muzzle, tuned, true, &mut Rng::new(9));
        let frames = |metres: f64| -> Vec<[f32; 2]> {
            let wave = blast::travel(&fired.wave, 1.0, metres);
            let level = |i: usize| wave.get(i).map_or(0.0, |x| *x);
            (0..wave.len() / 2 + 4800)
                .map(|i| [0.5 * (level(2 * i) + level(2 * i + 1)); 2])
                .collect()
        };
        let whole = |frames: &[[f32; 2]]| -> [f64; 3] {
            let bins = in_bands(frames);
            std::array::from_fn(|b| bins.iter().map(|e| e[b]).sum())
        };
        let echoed = frames(ECHOED);
        let (all, before) = (whole(&echoed), whole(&frames(from)));
        Self {
            left: std::array::from_fn(|b| all[b] / before[b]),
            lasts: lasts(&echoed),
        }
    }

    /// What such blasts make of what the rays brought, from the shot itself on,
    /// which is left out.
    fn heard(&self, traced: &[[f64; 3]]) -> Vec<[f64; 3]> {
        const THE_SHOT: usize = 2;
        let came = |(i, e): (usize, &[f64; 3])| {
            let left = if i < THE_SHOT { [0.0; 3] } else { self.left };
            std::array::from_fn(|b| e[b] * left[b])
        };
        let came: Vec<[f64; 3]> = traced.iter().enumerate().map(came).collect();
        lasting(&came, &self.lasts)
    }
}

/// How the energy of a wave is spread over the bins, of 1 in all, the first of
/// `frames` being its first.
fn lasts(frames: &[[f32; 2]]) -> Vec<[f64; 3]> {
    const LONG: usize = (0.03 / BIN) as usize;
    let bins = in_bands(frames);
    let whole: [f64; 3] = std::array::from_fn(|b| bins.iter().map(|e| e[b]).sum());
    (bins[..LONG].iter())
        .map(|e| std::array::from_fn(|b| e[b] / whole[b]))
        .collect()
}

/// What waves that last so long make of the energy that `came`.
fn lasting(came: &[[f64; 3]], lasts: &[[f64; 3]]) -> Vec<[f64; 3]> {
    let mut heard = vec![[0.0; 3]; came.len()];
    for (i, came) in came.iter().enumerate() {
        for (sum, part) in heard[i..].iter_mut().zip(lasts) {
            for b in 0..3 {
                sum[b] += came[b] * part[b];
            }
        }
    }
    heard
}

/// Each with where the gun is, from the listener.
fn halls() -> [(Hall, Vec3); 7] {
    let near = [
        Hall {
            name: "bedroom",
            walls: [2.4, 1.6, 2.8, 1.9, 1.0, 1.6].map(Some),
            material: Material::Plaster,
            floor: Material::Wood,
        },
        Hall {
            name: "lobby",
            walls: [7.0, 6.0, 9.0, 5.0, 3.0, 1.6].map(Some),
            material: Material::Plaster,
            floor: Material::Stone,
        },
        Hall {
            name: "garage",
            walls: [18.0, 11.0, 24.0, 15.0, 1.4, 1.6].map(Some),
            material: Material::Concrete,
            floor: Material::Concrete,
        },
        Hall {
            name: "street",
            walls: [Some(9.0), Some(13.0), None, None, None, Some(1.6)],
            material: Material::Brick,
            floor: Material::Asphalt,
        },
    ];
    let far = [
        Hall {
            name: "long garage, gun 40 m off",
            walls: [15.0, 12.0, 46.0, 9.0, 2.0, 1.6].map(Some),
            material: Material::Concrete,
            floor: Material::Concrete,
        },
        Hall {
            name: "tunnel, gun 60 m off",
            walls: [Some(5.0), Some(4.0), None, None, Some(4.0), Some(1.6)],
            material: Material::Concrete,
            floor: Material::Asphalt,
        },
        Hall {
            name: "street, gun 80 m off",
            walls: [Some(9.0), Some(13.0), None, None, None, Some(1.6)],
            material: Material::Brick,
            floor: Material::Asphalt,
        },
    ];
    let [bedroom, lobby, garage, street] = near.map(|hall| (hall, GUN));
    let [long, tunnel, down] = far;
    [
        bedroom,
        lobby,
        garage,
        street,
        (long, [1.2, 40.0, 0.2]),
        (tunnel, [1.2, 60.0, 0.2]),
        (down, [1.2, 80.0, 0.2]),
    ]
}

/// The place's share of the sound: energy per band against the direct
/// sound's, in windows after it, and how long it takes to die away.
fn rooms() -> Part {
    in_halls(
        Muzzle::Bare,
        0.0,
        "What a place adds to the direct sound, dB against it",
        "exact: 400,000 rays traced through the same place, from far off four times as many\n  given: what a blast loses by its own strength, which rays do not",
    )
}

/// With a silencer most of what rings in a place is the bullet's.
fn bullets_in_rooms() -> Part {
    in_halls(
        Muzzle::Suppressor,
        300.0,
        "What a place adds to a silenced shot, its bullet included, dB against it",
        "exact: 400,000 rays traced from the gun and as many from along the bullet's way, from far off four times as many\n  given: the shock itself, checked above, and what a blast loses by its own strength",
    )
}

fn in_halls(muzzle: Muzzle, range: f32, heading: &'static str, source: &'static str) -> Part {
    let gun = *gun(REMINGTON_308).unwrap();
    let tuned = calibrate(gun.cartridge);
    let mut rng = Rng::new(5);
    // Rough walls smear every round differently.
    let rounds: [Round; 6] =
        std::array::from_fn(|_| Round::bake(&gun, muzzle, tuned, true, &mut rng));
    let lean = Directivity::new(muzzle, gun.cartridge.test_velocity);
    let flight = (range > 0.0).then(|| Flight::of(&gun, muzzle));
    let mut checks = vec![];
    let heard: Vec<_> = std::thread::scope(|scope| {
        let running = halls().map(|(hall, at)| {
            let (gun, rounds, lean, flight) = (&gun, &rounds, &lean, &flight);
            scope.spawn(move || {
                let start = (exact::metres(at) / air::SOUND_SPEED / BIN) as usize;
                let worn = Worn::of(gun, muzzle, exact::metres(at));
                let mut traced = worn.heard(&exact::traced(&hall, at, AIM, lean)[start..]);
                if let Some(flight) = flight {
                    let (velocity, share) = (flight.velocity, flight.share);
                    let bullet = exact::traced_bullet(&hall, at, AIM, velocity, share);
                    let bullet = lasting(&bullet[start..], &flight.lasts);
                    for (sum, bullet) in traced.iter_mut().zip(bullet) {
                        *sum = std::array::from_fn(|b| sum[b] + bullet[b] * worn.left[b]);
                    }
                }
                let around = boxed([0.0; 3], hall.walls, hall.material, hall.floor);
                let site = Site::new(around);
                let shots = rounds
                    .each_ref()
                    .map(|round| played(&site, at, gun, round, range));
                let bins = shots.iter().map(Vec::len).min().unwrap_or(0);
                let mean = |i: usize, b: usize| {
                    shots.iter().map(|s| s[i][b]).sum::<f64>() / shots.len() as f64
                };
                let ours: Vec<[f64; 3]> = (0..bins)
                    .map(|i| std::array::from_fn(|b| mean(i, b)))
                    .collect();
                (hall, at, ours, traced)
            })
        });
        running
            .into_iter()
            .map(|r| r.join().expect("a hall panicked"))
            .collect()
    });
    for (hall, at, ours, traced) in heard {
        let ahead = lean.towards(-at[1] / exact::metres(at) as f32);
        let direct = (f64::from(ahead) / exact::metres(at)).powi(2);
        let reference: Vec<[f64; 3]> = (traced.into_iter())
            .map(|e| e.map(|e| e / direct))
            .collect();
        for (b, band) in ["bass", "middle", "treble"].into_iter().enumerate() {
            for (from, to) in [(0.012, 0.05), (0.05, 0.15), (0.15, 0.4)] {
                let within = |e: &[[f64; 3]]| {
                    let sum: f64 = e[(from / BIN) as usize..(to / BIN) as usize]
                        .iter()
                        .map(|e| e[b])
                        .sum();
                    10.0 * sum.max(1e-12).log10()
                };
                let (ours, reference) = (within(&ours), within(&reference));
                if reference > -45.0 {
                    checks.push(Check {
                        what: format!(
                            "{}, {band}, {:.0} to {:.0} ms",
                            hall.name,
                            from * 1e3,
                            to * 1e3
                        ),
                        ours,
                        reference,
                        within: Within::By(3.0),
                    });
                }
            }
        }
    }
    Part {
        heading,
        source: source.into(),
        checks,
    }
}

/// What the bullet does on its way.
struct Flight {
    velocity: f64,
    /// What a metre of it puts into a place against the blast, and how that is
    /// spread over the bins.
    share: [f64; 3],
    lasts: Vec<[f64; 3]>,
}

impl Flight {
    fn of(gun: &Gun, muzzle: Muzzle) -> Self {
        const ASIDE: f64 = 4.0;
        let mut rng = Rng::new(1);
        let fired = blast::fire(gun, muzzle, calibrate(gun.cartridge), true, &mut rng);
        let crack = shockwave::crack(gun.cartridge, fired.velocity, ASIDE, ASIDE, 500.0).unwrap();
        // Through a cylinder round a metre of the way, against through a ball.
        let outwards = (1.0 - (air::SOUND_SPEED / fired.velocity).powi(2)).sqrt();
        let counts = 2.0 * ASIDE * outwards / 4.0;
        let frames = |wave: &[f32]| -> Vec<[f32; 2]> {
            (wave.chunks(2))
                .map(|pair| [pair.iter().sum::<f32>() / 2.0; 2])
                .chain([[0.0; 2]; 4800])
                .collect()
        };
        let energy = |frames: &[[f32; 2]]| -> [f64; 3] {
            let bands = in_bands(frames);
            std::array::from_fn(|b| bands.iter().map(|e| e[b]).sum())
        };
        let crack = frames(&crack.wave());
        let bullet = energy(&crack);
        let blast = energy(&frames(&blast::travel(&fired.wave, 1.0, 16.0)));
        Self {
            velocity: fired.velocity,
            share: std::array::from_fn(|b| counts * bullet[b] / blast[b]),
            lasts: lasts(&crack),
        }
    }
}

/// What comes back to a shooter on their way along a street, step by step: how
/// far off it is on average and typically, and how much it changes.
fn through_a_town() -> Part {
    const MUZZLE: Vec3 = [0.2, 0.7, -0.15];
    /// Less than this against the shot itself nobody hears, dB.
    const FAINT: f64 = -45.0;
    const WINDOWS: [(f64, f64); 3] = [(0.012, 0.05), (0.05, 0.15), (0.15, 0.4)];
    let gun = *gun(REMINGTON_308).unwrap();
    let tuned = calibrate(gun.cartridge);
    let mut rng = Rng::new(5);
    let rounds: [Round; 2] =
        std::array::from_fn(|_| Round::bake(&gun, Muzzle::Bare, tuned, true, &mut rng));
    let lean = Directivity::new(Muzzle::Bare, gun.cartridge.test_velocity);
    let metres = exact::metres(MUZZLE);
    let ahead = lean.towards(-MUZZLE[1] / metres as f32);
    let direct = (f64::from(ahead) / metres).powi(2);
    let worn = Worn::of(&gun, Muzzle::Bare, metres);
    let town = Town::new();
    let ears: Vec<Vec3> = Town::walk().collect();
    let level = |bins: &[[f64; 3]], b: usize, (from, to): (f64, f64)| {
        let bins = &bins[(from / BIN) as usize..(to / BIN) as usize];
        (10.0 * bins.iter().map(|e| e[b]).sum::<f64>().log10()).max(FAINT)
    };
    let step = |ear: &Vec3| -> [[[f64; 2]; 3]; 3] {
        let site = Site::new(town.around(*ear));
        let ours = rounds
            .each_ref()
            .map(|r| played(&site, MUZZLE, &gun, r, 0.0));
        let traced = town.traced(*ear, MUZZLE, AIM, &lean);
        let start = (metres / air::SOUND_SPEED / BIN) as usize;
        let truly: Vec<[f64; 3]> = (worn.heard(&traced[start..]).into_iter())
            .map(|e| e.map(|e| e / direct))
            .collect();
        std::array::from_fn(|b| {
            WINDOWS.map(|window| {
                let ours = ours.iter().map(|o| level(o, b, window)).sum::<f64>();
                [ours / rounds.len() as f64, level(&truly, b, window)]
            })
        })
    };
    let walked: Vec<[[[f64; 2]; 3]; 3]> = std::thread::scope(|scope| {
        let running: Vec<_> = (ears.chunks(ears.len().div_ceil(4)))
            .map(|some| scope.spawn(|| some.iter().map(step).collect::<Vec<_>>()))
            .collect();
        (running.into_iter())
            .flat_map(|r| r.join().expect("a walk panicked"))
            .collect()
    });
    let mean = |values: &mut dyn Iterator<Item = f64>| {
        let all: Vec<f64> = values.collect();
        all.iter().sum::<f64>() / all.len() as f64
    };
    let mut checks = vec![];
    for (b, band) in ["bass", "middle", "treble"].into_iter().enumerate() {
        for (w, (from, to)) in WINDOWS.into_iter().enumerate() {
            let at = |step: &[[[f64; 2]; 3]; 3]| step[b][w];
            let off = |step: &[[[f64; 2]; 3]; 3]| at(step)[0] - at(step)[1];
            let change = |whose: usize| {
                mean(
                    &mut walked
                        .windows(2)
                        .map(|s| (at(&s[1])[whose] - at(&s[0])[whose]).abs()),
                )
            };
            let average = |whose: usize| mean(&mut walked.iter().map(|s| at(s)[whose]));
            let window = format!("{band}, {:.0} to {:.0} ms", from * 1e3, to * 1e3);
            let mut check = |what: &str, ours, reference, most| {
                checks.push(Check {
                    what: format!("{window}, {what}"),
                    ours,
                    reference,
                    within: Within::By(most),
                });
            };
            check("on average", average(0), average(1), 3.0);
            let typical = mean(&mut walked.iter().map(|s| off(s).abs()));
            check("off at a step", typical, 0.0, 4.0);
            check("changes from step to step", change(0), change(1), 1.0);
            // Of two steps next to each other, how much more one is off.
            let jump = (walked.windows(2))
                .map(|s| (off(&s[1]) - off(&s[0])).abs())
                .fold(0.0, f64::max);
            check("jumps at most", jump, 0.0, 6.0);
        }
    }
    Part {
        heading: "What comes back along a street with gaps, dB against the shot",
        source: "exact: 300,000 rays traced through the same street from each step".into(),
        checks,
    }
}

/// Where the shot itself is measured, m.
const YARDSTICK: f32 = 5.0;

/// Shots in a hall, heard from outside, off its door: what comes out of it
/// against the sound of the shot itself a metre off.
fn out_of_a_door() -> Part {
    let gun = sample(M4, 368.0, Muzzle::Bare);
    let tuned = calibrate(gun.cartridge);
    let rounds: [Round; 6] = std::array::from_fn(|i| {
        Round::bake(
            &gun,
            Muzzle::Bare,
            tuned,
            true,
            &mut Rng::new(40 + i as u64),
        )
    });
    let lean = Directivity::new(Muzzle::Bare, gun.cartridge.test_velocity);
    let worn = Worn::of(&gun, Muzzle::Bare, YARDSTICK.into());
    let cases = [
        (
            "office, 6 m from the door",
            6.0,
            1.2,
            [4.0, 5.0, 3.0, 4.0, 1.4, 1.6].map(Some),
            Material::Plaster,
        ),
        (
            "office, 15 m from the door",
            15.0,
            1.2,
            [4.0, 5.0, 3.0, 4.0, 1.4, 1.6].map(Some),
            Material::Plaster,
        ),
        (
            "concrete hall, 10 m from the gate",
            10.0,
            3.0,
            [9.0, 11.0, 14.0, 4.0, 4.0, 1.6].map(Some),
            Material::Concrete,
        ),
        (
            "concrete hall, 25 m from the gate",
            25.0,
            3.0,
            [9.0, 11.0, 14.0, 4.0, 4.0, 1.6].map(Some),
            Material::Concrete,
        ),
        (
            "office in sight, 6 m from the door",
            6.0,
            1.2,
            [4.0, 5.0, 3.0, 4.0, 1.4, 1.6].map(Some),
            Material::Plaster,
        ),
        (
            "concrete hall in sight, 10 m from the gate",
            10.0,
            3.0,
            [9.0, 11.0, 14.0, 4.0, 4.0, 1.6].map(Some),
            Material::Concrete,
        ),
        (
            "long hall, gun 24 m from the gate",
            12.0,
            3.0,
            [9.0, 7.0, 6.0, 24.0, 4.0, 1.6].map(Some),
            Material::Concrete,
        ),
        (
            "hangar open behind, gun 24 m from the gate",
            12.0,
            6.0,
            [
                Some(12.0),
                Some(8.0),
                None,
                Some(24.0),
                Some(6.0),
                Some(1.6),
            ],
            Material::Metal,
        ),
        (
            "hangar 54 m deep, gun 24 m from the gate",
            12.0,
            6.0,
            [12.0, 8.0, 30.0, 24.0, 6.0, 1.6].map(Some),
            Material::Metal,
        ),
        (
            "hangar 124 m deep, gun 24 m from the gate",
            12.0,
            6.0,
            [12.0, 8.0, 100.0, 24.0, 6.0, 1.6].map(Some),
            Material::Metal,
        ),
    ];
    let checks = std::thread::scope(|scope| {
        let running = cases.map(|(name, off, wide, walls, material)| {
            // Aside of the door, or straight before it and in sight.
            let aside = if name.contains("in sight") { 0.0 } else { 3.0 };
            let (gun, rounds, lean, worn) = (&gun, &rounds, &lean, &worn);
            scope.spawn(move || {
                let hall = Hall {
                    name,
                    walls,
                    material,
                    floor: Material::Concrete,
                };
                let door = Door {
                    middle: [0.0, off, -0.5],
                    wide,
                    high: 2.2,
                };
                let from_the_door = [aside, walls[3].expect("the door's wall"), 0.0];
                let muzzle = [from_the_door[0], off + from_the_door[1], 0.0];
                let traced = exact::traced_out(&hall, &door, muzzle, AIM, lean, &before(&door));
                let ours = heard_outside(&hall, &door, gun, rounds, muzzle);
                let start =
                    ((off + length(from_the_door)) as f64 / air::SOUND_SPEED / BIN) as usize;
                compared_outside(&hall, &ours[start..], &traced[start..], worn)
            })
        });
        (running.into_iter())
            .flat_map(|r| r.join().expect("a hall panicked"))
            .collect()
    });
    Part {
        heading: "What comes out of a door after a shot inside, dB against the shot at 1 m",
        source:
            "exact: 3,000,000 rays traced through the hall and its door, heard from 21 places\n  given: what a blast loses by its own strength, which rays do not"
                .into(),
        checks,
    }
}

/// A shot outside, heard in a hall that it comes into by the door, against the
/// sound of the shot itself a metre off.
fn in_by_a_door() -> Part {
    let gun = sample(M4, 368.0, Muzzle::Bare);
    let tuned = calibrate(gun.cartridge);
    let rounds: [Round; 6] = std::array::from_fn(|i| {
        let mut rng = Rng::new(60 + i as u64);
        Round::bake(&gun, Muzzle::Bare, tuned, true, &mut rng)
    });
    let lean = Directivity::new(Muzzle::Bare, gun.cartridge.test_velocity);
    let worn = Worn::of(&gun, Muzzle::Bare, YARDSTICK.into());
    let office = [4.0, 5.0, 3.0, 4.0, 1.4, 1.6].map(Some);
    let hall = [9.0, 11.0, 14.0, 6.0, 4.0, 1.6].map(Some);
    let away = [0.0, -1.0, 0.0];
    let across = [1.0, 0.0, 0.0];
    let cases = [
        (
            "office, 6 m before the door, aimed away",
            office,
            Material::Plaster,
            1.2,
            6.0,
            0.0,
            away,
        ),
        (
            "office, 6 m before the door, aimed at it",
            office,
            Material::Plaster,
            1.2,
            6.0,
            0.0,
            AIM,
        ),
        (
            "office, 15 m before the door",
            office,
            Material::Plaster,
            1.2,
            15.0,
            0.0,
            across,
        ),
        (
            "office, 6 m off beside the door",
            office,
            Material::Plaster,
            1.2,
            6.0,
            5.0,
            across,
        ),
        (
            "concrete hall, 10 m before the gate",
            hall,
            Material::Concrete,
            3.0,
            10.0,
            0.0,
            across,
        ),
        (
            "concrete hall, 10 m off beside the gate",
            hall,
            Material::Concrete,
            3.0,
            10.0,
            12.0,
            across,
        ),
    ];
    let checks = std::thread::scope(|scope| {
        let running = cases.map(|(name, walls, material, wide, off, aside, aim)| {
            let (gun, rounds, lean, worn) = (&gun, &rounds, &lean, &worn);
            scope.spawn(move || {
                let hall = Hall {
                    name,
                    walls,
                    material,
                    floor: Material::Concrete,
                };
                let door = Door {
                    middle: [0.0, -walls[3].expect("the door's wall"), -0.5],
                    wide,
                    high: 2.2,
                };
                let muzzle = [aside, door.middle[1] - off, 0.0];
                let traced = exact::traced_in(&hall, &door, muzzle, aim, lean);
                let ours = heard_inside(&hall, &door, gun, rounds, muzzle, aim);
                let start = (exact::metres(muzzle) / air::SOUND_SPEED / BIN) as usize;
                compared_outside(&hall, &ours[start..], &traced[start..], worn)
            })
        });
        (running.into_iter())
            .flat_map(|r| r.join().expect("a hall panicked"))
            .collect()
    });
    Part {
        heading: "What a shot outside brings into a hall by its door, dB against it at 1 m",
        source: "exact: 400,000 rays traced through the door and the hall\n  given: what a blast loses by its own strength, which rays do not"
            .into(),
        checks,
    }
}

/// Places as far from the door as the listener, all round the front of it.
/// Straight before it alone, the bare wall opposite throws its echoes at them.
/// The door shows each of them other echoes off two walls, if any.
fn before(door: &Door) -> [Vec3; 21] {
    std::array::from_fn(|i| {
        let turn = (i as f32 * 6.0 - 60.0).to_radians();
        let off = door.middle[1];
        along(door.middle, [turn.sin(), -turn.cos(), 0.0], off)
    })
}

fn compared_outside(
    hall: &Hall,
    ours: &[[f64; 3]],
    traced: &[[f64; 3]],
    worn: &Worn,
) -> Vec<Check> {
    /// dB below all of it.
    const FAINT: f64 = 15.0;
    let traced = &worn.heard(traced)[..];
    let whole = |b: usize| 10.0 * traced.iter().map(|e| e[b]).sum::<f64>().log10();
    let mut checks = vec![];
    for (b, band) in ["bass", "middle", "treble"].into_iter().enumerate() {
        for (from, to) in [(0.012, 0.05), (0.05, 0.15), (0.15, 0.4)] {
            let level = |e: &[[f64; 3]]| {
                let sum: f64 = e[(from / BIN) as usize..(to / BIN) as usize]
                    .iter()
                    .map(|e| e[b])
                    .sum();
                10.0 * sum.max(1e-12).log10()
            };
            // What comes after, and the shot itself, are much louder.
            if (from, to) == (0.012, 0.05) && level(traced) < whole(b) - FAINT {
                continue;
            }
            checks.push(Check {
                what: format!(
                    "{}, {band}, {:.0} to {:.0} ms",
                    hall.name,
                    from * 1e3,
                    to * 1e3
                ),
                ours: level(ours),
                reference: level(traced),
                within: Within::By(4.0),
            });
        }
    }
    checks
}

/// [`heard_outside`] for a gun outside and a listener in the hall.
fn heard_inside(
    hall: &Hall,
    door: &Door,
    gun: &Gun,
    rounds: &[Round],
    muzzle: Vec3,
    aim: Vec3,
) -> Vec<[f64; 3]> {
    let site = Site::new(boxed([0.0; 3], hall.walls, hall.material, hall.floor));
    let between = by_the_door(door, muzzle, [0.0; 3]);
    let rounds: Vec<&Round> = rounds.iter().collect();
    averaged(&rounds, |round, seed| {
        let shot = Shot {
            gun,
            round,
            muzzle,
            aim,
            range: 0.0,
            flies_over: false,
            own: false,
            at: 0.0,
            around: None,
        };
        in_bands(&heard_by_a_microphone(
            &shot,
            [0.0; 3],
            &site,
            &between,
            usize::MAX,
            seed,
            |mixer| mixer.enter(Place::new(&site.room)),
        ))
    })
}

/// On average over the `rounds` the energy per band and bin of what `heard` gives
/// for each, against that of the shot at 1 m.
fn averaged(rounds: &[&Round], heard: impl Fn(&Round, u64) -> Vec<[f64; 3]>) -> Vec<[f64; 3]> {
    let gun = sample(M4, 368.0, Muzzle::Bare);
    let nowhere = Site::new(Surroundings::OPEN);
    let lean = f64::from(
        Directivity::new(Muzzle::Bare, gun.cartridge.test_velocity).towards(-1.0) / YARDSTICK,
    )
    .powi(2);
    let mut mean = vec![[0.0f64; 3]; (1.0 / BIN) as usize];
    for (&round, seed) in rounds.iter().zip(6..) {
        let near = Shot {
            gun: &gun,
            round,
            muzzle: [0.0, YARDSTICK, 0.0],
            aim: AIM,
            range: 0.0,
            flies_over: false,
            own: false,
            at: 0.0,
            around: None,
        };
        let near = heard_by_a_microphone(
            &near,
            [0.0; 3],
            &nowhere,
            &Between::Nothing,
            1,
            seed,
            |_| (),
        );
        let near = in_bands(&near);
        let whole: [f64; 3] =
            std::array::from_fn(|b| near.iter().map(|e| e[b]).sum::<f64>() / lean);
        for (mean, e) in mean.iter_mut().zip(heard(round, seed)) {
            for b in 0..3 {
                mean[b] += e[b] / whole[b] / rounds.len() as f64;
            }
        }
    }
    mean
}

/// A second of the first `most` voices of a shot.
#[allow(clippy::too_many_arguments)]
fn heard_by_a_microphone(
    shot: &Shot,
    at: Vec3,
    site: &Site,
    between: &Between,
    most: usize,
    seed: u64,
    enter: impl Fn(&mut Mixer),
) -> Vec<[f32; 2]> {
    let mut voices: Vec<Voice> = vec![];
    let mut rng = Rng::new(seed);
    let listener = Listener {
        position: at,
        ..listener()
    };
    compose(shot, &listener, site, between, &mut rng, |v| voices.push(v));
    voices.truncate(most);
    let mut mixer = Mixer::microphone();
    enter(&mut mixer);
    voices
        .into_iter()
        .for_each(|v| mixer.play(without_a_head(v)));
    let mut out = vec![[0.0f32; 2]; 48_000];
    mixer.render(&mut out);
    out
}

/// Energy per band and bin against that of the shot at 1 m, on average over
/// the rounds.
fn heard_outside(
    hall: &Hall,
    door: &Door,
    gun: &Gun,
    rounds: &[Round],
    muzzle: Vec3,
) -> Vec<[f64; 3]> {
    let site = Site::new(boxed(muzzle, hall.walls, hall.material, hall.floor));
    let nowhere = Site::new(Surroundings::OPEN);
    let ears = before(door);
    let mut mean = vec![[0.0; 3]; (1.0 / BIN) as usize];
    for (i, ear) in ears.into_iter().enumerate() {
        let between = by_the_door(door, muzzle, ear);
        let some = [&rounds[i % rounds.len()]];
        let heard = averaged(&some, |round, seed| {
            let shot = Shot {
                gun,
                round,
                muzzle,
                aim: AIM,
                range: 0.0,
                flies_over: false,
                own: false,
                at: 0.0,
                around: Some(Beyond {
                    site: &site,
                    number: 0,
                }),
            };
            let place = |mixer: &mut Mixer| mixer.enter_beyond(0, Place::new(&site.room));
            in_bands(&heard_by_a_microphone(
                &shot,
                ear,
                &nowhere,
                &between,
                usize::MAX,
                seed,
                place,
            ))
        });
        for (mean, heard) in mean.iter_mut().zip(heard) {
            for b in 0..3 {
                mean[b] += heard[b] / ears.len() as f64;
            }
        }
    }
    mean
}

/// What stands between a gun and a listener on the two sides of a wall with a
/// door, exactly.
fn by_the_door(door: &Door, gun: Vec3, listener: Vec3) -> Between {
    let middle = [door.middle[0], door.middle[1], 0.0];
    let half = 0.5 * door.wide;
    let jamb = |side: f32| along(middle, [1.0, 0.0, 0.0], side * half);
    let turn = |v: Vec3| (v[0] - gun[0]).atan2((v[1] - gun[1]).abs());
    let shared = (turn(jamb(1.0)) - turn(jamb(-1.0))).abs() / std::f32::consts::TAU;
    let way = sub(listener, gun);
    let by = gun[0] + way[0] * (middle[1] - gun[1]) / way[1];
    if (by - middle[0]).abs() < half {
        Between::Opening {
            at: middle,
            wide: door.wide * way[1].abs() / length(way),
            tall: [None; 2],
            shared,
        }
    } else {
        Between::Wall {
            other: None,
            around: Some(Way::by(jamb((by - middle[0]).signum()))),
            shared,
            thickness: 0.3,
            material: Material::Concrete,
        }
    }
}

fn listener() -> Listener {
    Listener {
        position: [0.0; 3],
        right: [1.0, 0.0, 0.0],
        ahead: AIM,
        pace: 1.0,
    }
}

/// Energy per band and bin after the direct sound, which counts 1.
/// The bullet flies for `range` metres.
fn played(site: &Site, at: Vec3, gun: &Gun, round: &Round, range: f32) -> Vec<[f64; 3]> {
    let shot = Shot {
        gun,
        round,
        muzzle: at,
        aim: AIM,
        range,
        flies_over: false,
        own: false,
        at: 0.0,
        around: None,
    };
    let mut voices: Vec<Voice> = vec![];
    compose(
        &shot,
        &listener(),
        site,
        &Between::Nothing,
        &mut Rng::new(6),
        |v| voices.push(v),
    );
    let bands = |voices: &[Voice]| {
        let mut mixer = Mixer::microphone();
        mixer.enter(Place::new(&site.room));
        voices.iter().for_each(|v| mixer.play(v.clone()));
        let mut out = vec![[0.0f32; 2]; 48_000];
        mixer.render(&mut out);
        in_bands(&out)
    };
    let direct = bands(&voices[..1]);
    let all_round = head_all_round(at);
    let direct: [f64; 3] =
        std::array::from_fn(|b| direct.iter().map(|e| e[b]).sum::<f64>() * all_round[b]);
    let start = (exact::metres(at) / air::SOUND_SPEED / BIN) as usize;
    bands(&voices[1..])[start..]
        .iter()
        .map(|e| std::array::from_fn(|b| e[b] / direct[b]))
        .collect()
}

/// As a bare microphone has it, which is how the rays are counted.
fn without_a_head(voice: Voice) -> Voice {
    let into = match voice.into {
        Destination::Head { gains, .. } => Destination::Ears([(0.0, gains); 2]),
        Destination::Beyond { place, gains, out } => {
            let ears = head::ears(out.from.side, [1.0; 3], 1.0);
            let head =
                |b: usize| (0.5 * ears.iter().map(|(_, g)| g[b].powi(2)).sum::<f32>()).sqrt();
            Destination::Beyond {
                place,
                gains: std::array::from_fn(|b| gains[b] / head(b)),
                out,
            }
        }
        into => into,
    };
    Voice { into, ..voice }
}

/// What the head does to sound from all sides against what it did to the
/// direct sound: the rays are counted by a bare microphone.
fn head_all_round(gun: Vec3) -> [f64; 3] {
    let from = gun.map(|x| x / exact::metres(gun) as f32);
    let head = Head::new(&listener());
    let energy = |from: Vec3| -> [f64; 3] {
        let ears = head.ears(from, [1.0; 3]).ears().expect("a head has ears");
        std::array::from_fn(|b| ears.iter().map(|(_, g)| f64::from(g[b]).powi(2)).sum())
    };
    let here = energy(from);
    let mut mean = [0.0; 3];
    for i in 0..DIRECTIONS {
        for (m, e) in mean.iter_mut().zip(energy(direction(i))) {
            *m += e / DIRECTIONS as f64;
        }
    }
    std::array::from_fn(|b| mean[b] / here[b])
}

/// Energy of both ears per bin in an octave round each of the bands' pitches.
fn in_bands(frames: &[[f32; 2]]) -> Vec<[f64; 3]> {
    let mut energy = vec![[0.0f64; 3]; (1.0 / BIN) as usize];
    let bin = (BIN * f64::from(OUTPUT_RATE)) as usize;
    for (b, hz) in air::BANDS_HZ.into_iter().enumerate() {
        for ear in 0..2 {
            let mut octave = [Octave::at(hz); 2];
            for (i, frame) in frames.iter().enumerate() {
                let x = octave
                    .iter_mut()
                    .fold(f64::from(frame[ear]), |x, o| o.pass(x));
                if let Some(e) = energy.get_mut(i / bin) {
                    e[b] += x * x;
                }
            }
        }
    }
    energy
}

/// A two-pole band pass an octave and a half wide; two make an octave.
#[derive(Clone, Copy)]
struct Octave {
    gain: f64,
    back: [f64; 2],
    past: [f64; 4],
}

impl Octave {
    fn at(hz: f64) -> Self {
        const QUALITY: f64 = 0.9;
        let turn = std::f64::consts::TAU * hz / f64::from(OUTPUT_RATE);
        let alpha = turn.sin() / (2.0 * QUALITY);
        Self {
            gain: alpha / (1.0 + alpha),
            back: [
                -2.0 * turn.cos() / (1.0 + alpha),
                (1.0 - alpha) / (1.0 + alpha),
            ],
            past: [0.0; 4],
        }
    }

    fn pass(&mut self, x: f64) -> f64 {
        let [x1, x2, y1, y2] = self.past;
        let y = self.gain * (x - x2) - self.back[0] * y1 - self.back[1] * y2;
        self.past = [x, x1, y, y1];
        y
    }
}

fn flight_noise() -> Part {
    let mut bullet = cartridge::NATO762;
    bullet.bore = 0.00783;
    bullet.bullet_length = 0.0231;
    let checks = [
        (200., 85.5),
        (250., 87.5),
        (300., 91.),
        (325., 96.),
        (340., 112.),
        (360., 126.),
        (380., 133.),
        (400., 137.),
        (420., 138.),
        (600., 139.),
        (800., 139.),
        (1000., 139.),
    ]
    .into_iter()
    .map(|(v, reference)| {
        // The Mach 1 mark on the plot is at 340 m/s. Match Mach at 5 m.
        let speed = v * air::SOUND_SPEED / 340.0 * (5.0 * shockwave::SPEED_LOST_PER_M).exp();
        let mut pressure = vec![0.0; RATE as usize];
        let mut add = |time: f64, distance: f64, wave: &[f32]| {
            let at = (time * RATE).round() as usize;
            for (out, p) in pressure
                .iter_mut()
                .skip(at)
                .zip(air::absorb(wave, distance))
            {
                *out += p;
            }
        };
        if let Some(c) = shockwave::crack(&bullet, speed, 32., 10., 132.) {
            add(
                c.made_after + c.distance / air::SOUND_SPEED,
                c.distance,
                &c.wave(),
            );
        }
        crackthump::flight::noise(&bullet, speed, 32., 10., 132., &mut Rng::new(1), |part| {
            add(part.arrival, part.distance, &part.wave)
        });
        Check {
            what: format!("{v} m/s at 5 m"),
            ours: a_weighted_peak(&pressure),
            reference,
            // Several dB for shot scatter, blast contamination and
            // meter response. Near sonic the slope approaches 1 dB per
            // m/s and the temperature is unknown to several m/s.
            within: Within::By(if (325.0..=360.0).contains(&v) {
                8.0
            } else {
                5.0
            }),
        }
    })
    .collect();
    Part {
        heading: "Flight noise at 32 m downrange, 10 m aside, peak dBA",
        source: "http://guns.connect.fi/rs/bulnoise.html".into(),
        checks,
    }
}

#[test]
fn the_pass_follows_the_finnish_curve() {
    for check in flight_noise().checks {
        assert!(
            check.off() <= 1.0,
            "{}: {} vs {}",
            check.what,
            check.ours,
            check.reference
        );
    }
}
