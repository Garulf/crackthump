//! Inside the barrel until the bullet leaves: the powder burns at a rate
//! set by its own pressure, the gas pushes the bullet, and the bullet makes
//! room for the gas (the lumped model of Résal with a Lagrange gradient),
//! which loses heat to the bore it rushes along.
//!
//! The constants every cartridge shares were fitted to how speed grows with
//! the barrel in the studies `examples/accuracy` lists, and to the muzzle
//! pressures of one of them.

use crate::cartridge::{COVOLUME, Cartridge, GAS_GAMMA, GAS_R, POWDER_DENSITY};

const STEP: f64 = 0.4e-6;
const LONGEST: f64 = 20e-3;
const BURN_EXPONENT: f64 = 0.86;
/// What the primer has burnt when the powder catches.
const PRIMED: f64 = 0.015;
/// The bullet lets go of the case and takes the rifling at about this share
/// of the peak pressure, and drags on the bore at this pressure afterwards.
const ENGRAVING: f64 = 0.115;
const DRAG: f64 = 2e6;
/// A shot charge has a plastic wad and no rifling to take.
const WAD_LETS_GO: f64 = 0.03;
const WAD_DRAG: f64 = 0.4e6;
/// The skin of the bore while the gas is on it.
const WALL_K: f64 = 800.0;

/// The two unknowns of a powder charge that its published test fixes.
#[derive(Clone, Copy, Debug)]
pub struct Burn {
    /// Vieille's coefficient, in 1/s at the peak pressure.
    pub rate: f64,
    /// Of the powder's impetus, as this load must have it.
    pub strength: f64,
}

/// How one round differs from the nominal load, as factors near 1.
#[derive(Clone, Copy, Debug)]
pub struct Spread {
    pub charge: f64,
    pub burn_rate: f64,
    pub bullet_mass: f64,
    pub case_volume: f64,
}

pub const NOMINAL: Spread = Spread {
    charge: 1.0,
    burn_rate: 1.0,
    bullet_mass: 1.0,
    case_volume: 1.0,
};

/// The barrel at the instant the bullet uncorks it.
#[derive(Clone, Copy, Debug)]
pub struct Exit {
    pub velocity: f64,
    /// Space-averaged over the gas.
    pub pressure: f64,
    pub temperature: f64,
    pub gas_mass: f64,
    pub time: f64,
    pub peak_pressure: f64,
}

/// The share of its heat that gas rushing down a bore of `d` metres gives to
/// the wall: Nordheim, Soodak and Nordheim's fit to gun barrels.
fn wall_film(d: f64) -> f64 {
    0.5 * (13.2 + 4.0 * (100.0 * d).log10()).powi(-2)
}

/// Burns a round of `cartridge` in a barrel `barrel` metres long, measured
/// as the trade does ([`Cartridge::travel`]).
pub fn burn(cartridge: &Cartridge, barrel: f64, burn: Burn, spread: Spread) -> Exit {
    let charge = cartridge.charge * spread.charge;
    let mass = cartridge.bullet_mass * spread.bullet_mass;
    let volume = cartridge.case_volume * spread.case_volume;
    let area = std::f64::consts::FRAC_PI_4 * cartridge.bore * cartridge.bore;
    let rate = burn.rate * spread.burn_rate;
    let powder = cartridge.powder;
    let impetus = powder.impetus * burn.strength;
    let barrel = cartridge.travel(barrel);

    let (lets_go, drag) = if cartridge.bullet_length > 0.0 {
        (ENGRAVING, DRAG)
    } else {
        (WAD_LETS_GO, WAD_DRAG)
    };
    let film = wall_film(cartridge.bore);
    let around = std::f64::consts::PI * cartridge.bore;

    let pressure = |[burnt, x, v, lost]: [f64; 4]| {
        let free = volume + area * x - charge * ((1.0 - burnt) / POWDER_DENSITY + burnt * COVOLUME);
        let spent = 0.5 * (mass + charge / 3.0) * v * v + lost;
        ((charge * burnt * impetus - (GAS_GAMMA - 1.0) * spent) / free.max(1e-9)).max(0.0)
    };
    let slope = |state: [f64; 4]| {
        let [burnt, x, v, _] = state;
        let p = pressure(state);
        let left = (1.0 - burnt).max(0.0);
        let shape = left.powf(powder.form) * (1.0 + powder.progressivity * burnt);
        let base = p / (1.0 + charge / (3.0 * mass));
        let hold = if x < 0.5 * cartridge.bore {
            lets_go * cartridge.peak_pressure
        } else {
            drag
        };
        let push = if x == 0.0 && base < hold {
            0.0
        } else {
            area * (base - hold) / mass
        };
        let filled = volume + area * x;
        let heat = GAS_R * GAS_GAMMA / (GAS_GAMMA - 1.0);
        let hot = p * filled / (charge * burnt * GAS_R);
        let flow = charge * burnt / filled * 0.5 * v;
        let taken = film * heat * flow * around * x * (hot - WALL_K).max(0.0);
        [
            rate * (p / cartridge.peak_pressure).powf(BURN_EXPONENT) * shape,
            v,
            push,
            taken,
        ]
    };

    let mut state = [PRIMED, 0.0, 0.0, 0.0];
    let (mut time, mut peak) = (0.0, 0.0f64);
    while state[1] < barrel && time < LONGEST {
        let k1 = slope(state);
        let middle = std::array::from_fn(|i| state[i] + 0.5 * STEP * k1[i]);
        let k2 = slope(middle);
        state = std::array::from_fn(|i| state[i] + STEP * k2[i]);
        state[0] = state[0].min(1.0);
        state[2] = state[2].max(0.0);
        time += STEP;
        peak = peak.max(pressure(state));
    }
    let [burnt, x, velocity, _] = state;
    let pressure = pressure(state);
    let gas_mass = charge * burnt;
    let free = volume + area * x - gas_mass * COVOLUME;
    Exit {
        velocity,
        pressure,
        temperature: pressure * free / (gas_mass * GAS_R),
        gas_mass,
        time,
        peak_pressure: peak,
    }
}

/// The burn rate and strength with which `cartridge` gives its published peak
/// pressure and velocity from its test barrel.
pub fn calibrate(cartridge: &Cartridge) -> Burn {
    let fired = |tried| burn(cartridge, cartridge.test_barrel, tried, NOMINAL);
    let rate_for = |strength: f64| {
        let (mut low, mut high) = (50.0f64, 400_000.0f64);
        for _ in 0..24 {
            let rate = (low * high).sqrt();
            if fired(Burn { rate, strength }).peak_pressure < cartridge.peak_pressure {
                low = rate
            } else {
                high = rate
            }
        }
        (low * high).sqrt()
    };
    let (mut low, mut high) = (0.6, 1.6);
    for _ in 0..12 {
        let strength = 0.5 * (low + high);
        let rate = rate_for(strength);
        if fired(Burn { rate, strength }).velocity < cartridge.test_velocity {
            low = strength
        } else {
            high = strength
        }
    }
    let strength = 0.5 * (low + high);
    Burn {
        rate: rate_for(strength),
        strength,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cartridge::{self, ALL};

    #[test]
    fn every_cartridge_meets_its_published_test() {
        for c in ALL {
            let tuned = calibrate(c);
            let e = burn(c, c.test_barrel, tuned, NOMINAL);
            println!(
                "{:<18} rate {:>8.0} strength {:.2}  peak {:>4.0} MPa  {:>4.0} m/s  exit {:>5.1} MPa {:>5.0} K  {:.2} ms",
                c.name,
                tuned.rate,
                tuned.strength,
                e.peak_pressure / 1e6,
                e.velocity,
                e.pressure / 1e6,
                e.temperature,
                e.time * 1e3
            );
            assert!(
                (e.peak_pressure / c.peak_pressure - 1.0).abs() < 0.03,
                "{}: {:?}",
                c.name,
                e
            );
            assert!(
                (e.velocity / c.test_velocity - 1.0).abs() < 0.03,
                "{}: {:?}",
                c.name,
                e
            );
        }
    }

    /// Barrels the calibration never saw: the M4's 368 mm gives 880 to 910 m/s
    /// with M855, the MP5's 225 mm about 400 with 8 g, a Glock 17's 114 mm
    /// about 360.
    #[test]
    fn other_barrel_lengths_come_out_as_measured() {
        for (c, barrel, low, high) in [
            (cartridge::NATO556, 0.368, 855.0, 915.0),
            (cartridge::LUGER9, 0.225, 390.0, 440.0),
            (cartridge::LUGER9, 0.114, 345.0, 372.0),
        ] {
            let v = burn(&c, barrel, calibrate(&c), NOMINAL).velocity;
            println!("{} from {barrel} m: {v:.0} m/s", c.name);
            assert!((low..high).contains(&v), "{} from {barrel} m: {v}", c.name);
        }
    }

    #[test]
    fn a_hotter_charge_is_faster_and_a_heavier_bullet_slower() {
        let c = cartridge::LUGER9;
        let tuned = calibrate(&c);
        let v = |spread| burn(&c, 0.114, tuned, spread).velocity;
        assert!(
            v(Spread {
                charge: 1.03,
                ..NOMINAL
            }) > v(NOMINAL)
        );
        assert!(
            v(Spread {
                bullet_mass: 1.03,
                ..NOMINAL
            }) < v(NOMINAL)
        );
    }
}
