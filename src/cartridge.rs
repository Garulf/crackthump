//! Cartridges as loaded: what the powder has to push, how much of it there
//! is, and the two published numbers (peak pressure and muzzle velocity from
//! a test barrel) that fix how fast and how strongly it burns.

/// A powder's thermochemistry.
#[derive(Clone, Copy, Debug)]
pub struct Powder {
    /// `R * T` of the flame, J/kg.
    pub impetus: f64,
    /// How much faster it burns at the end than at the start (deterrents).
    pub progressivity: f64,
    /// The burning surface left is the unburnt share to this power: 2/3 for
    /// even balls, near 0 for a thin flake, 1 for balls of many sizes.
    pub form: f64,
}

pub const GAS_GAMMA: f64 = 1.24;
/// Of the powder gas, m^3/kg.
pub const COVOLUME: f64 = 1.0e-3;
pub const POWDER_DENSITY: f64 = 1600.0;
/// `R` of the powder gas (mean molar mass 24.5 g/mol).
pub const GAS_R: f64 = 339.0;

pub const PISTOL: Powder = Powder {
    impetus: 1.05e6,
    progressivity: 3.0,
    form: 1.0,
};
pub const MAGNUM: Powder = Powder {
    impetus: 1.05e6,
    progressivity: 1.0,
    form: 0.6,
};
pub const RIFLE: Powder = Powder {
    impetus: 0.99e6,
    progressivity: 5.5,
    form: 0.95,
};

pub const SHOT: Powder = Powder {
    impetus: 1.05e6,
    progressivity: 3.0,
    form: 0.8,
};

/// SI units throughout.
#[derive(Clone, Copy, Debug)]
pub struct Cartridge {
    pub name: &'static str,
    pub powder: Powder,
    pub bore: f64,
    /// The bullet, or the shot and its wad.
    pub bullet_mass: f64,
    /// 0 for shot, which makes no single shock wave.
    pub bullet_length: f64,
    pub charge: f64,
    /// Behind the seated bullet.
    pub case_volume: f64,
    /// Where the bullet's tail sits, m from the bolt face. Barrels are
    /// measured from there too, but a revolver's only from the cylinder on.
    pub starts_at: f64,
    pub peak_pressure: f64,
    pub test_barrel: f64,
    pub test_velocity: f64,
}

impl Cartridge {
    /// How far the bullet is pushed in a barrel of `length` metres.
    pub fn travel(&self, length: f64) -> f64 {
        length - self.starts_at
    }
}

struct Load {
    name: &'static str,
    powder: Powder,
    bore_mm: f64,
    bullet_g: f64,
    bullet_mm: f64,
    charge_g: f64,
    volume_cc: f64,
    seat_mm: f64,
    peak_mpa: f64,
    barrel_mm: f64,
    velocity: f64,
}

const fn load(l: Load) -> Cartridge {
    Cartridge {
        name: l.name,
        powder: l.powder,
        bore: l.bore_mm * 1e-3,
        bullet_mass: l.bullet_g * 1e-3,
        bullet_length: l.bullet_mm * 1e-3,
        charge: l.charge_g * 1e-3,
        case_volume: l.volume_cc * 1e-6,
        starts_at: l.seat_mm * 1e-3,
        peak_pressure: l.peak_mpa * 1e6,
        test_barrel: l.barrel_mm * 1e-3,
        test_velocity: l.velocity,
    }
}

macro_rules! loads {
    ($($id:ident: $name:literal $powder:ident bore $bore:literal bullet $mass:literal g $len:literal mm
        charge $charge:literal g in $vol:literal cc from $seat:literal mm peak $peak:literal MPa barrel $barrel:literal mm
        velocity $v:literal;)*) => {
        $(pub const $id: Cartridge = load(Load {
            name: $name, powder: $powder, bore_mm: $bore, bullet_g: $mass, bullet_mm: $len,
            charge_g: $charge, volume_cc: $vol, seat_mm: $seat, peak_mpa: $peak, barrel_mm: $barrel, velocity: $v,
        });)*
        pub const ALL: &[Cartridge] = &[$($id),*];
    };
}

loads! {
    LR22: ".22 LR" PISTOL bore 5.7 bullet 2.6 g 12.0 mm charge 0.11 g in 0.22 cc from 13.4 mm peak 165.0 MPa barrel 470.0 mm velocity 360.0;
    ACP380: ".380 ACP" PISTOL bore 9.02 bullet 6.16 g 11.5 mm charge 0.20 g in 0.42 cc from 13.5 mm peak 148.0 MPa barrel 95.0 mm velocity 290.0;
    LUGER9: "9x19 mm" PISTOL bore 9.02 bullet 8.04 g 15.0 mm charge 0.40 g in 0.56 cc from 14.7 mm peak 240.0 MPa barrel 125.0 mm velocity 375.0;
    ACP45: ".45 ACP" PISTOL bore 11.48 bullet 14.9 g 17.0 mm charge 0.33 g in 0.90 cc from 15.4 mm peak 145.0 MPa barrel 127.0 mm velocity 259.0;
    SPL38: ".38 Special" PISTOL bore 9.07 bullet 10.24 g 18.0 mm charge 0.26 g in 0.90 cc from -20.0 mm peak 117.0 MPa barrel 102.0 mm velocity 240.0;
    MAG357: ".357 Magnum" MAGNUM bore 9.07 bullet 10.24 g 18.0 mm charge 0.97 g in 1.15 cc from -20.0 mm peak 241.0 MPa barrel 102.0 mm velocity 380.0;
    MAG44: ".44 Magnum" MAGNUM bore 10.9 bullet 15.55 g 19.0 mm charge 1.50 g in 1.70 cc from -22.0 mm peak 248.0 MPa barrel 165.0 mm velocity 410.0;
    AE50: ".50 AE" RIFLE bore 12.7 bullet 19.4 g 21.0 mm charge 2.20 g in 2.15 cc from 20.0 mm peak 248.0 MPa barrel 152.0 mm velocity 440.0;
    FN57: "5.7x28 mm" RIFLE bore 5.7 bullet 2.0 g 21.6 mm charge 0.42 g in 0.85 cc from 19.0 mm peak 345.0 MPa barrel 263.0 mm velocity 716.0;
    NATO556: "5.56x45 mm" RIFLE bore 5.69 bullet 4.02 g 23.2 mm charge 1.69 g in 1.80 cc from 34.0 mm peak 380.0 MPa barrel 508.0 mm velocity 948.0;
    M43: "7.62x39 mm" RIFLE bore 7.9 bullet 7.9 g 26.7 mm charge 1.65 g in 2.00 cc from 29.3 mm peak 318.0 MPa barrel 415.0 mm velocity 718.0;
    NATO762: "7.62x51 mm" RIFLE bore 7.82 bullet 9.5 g 28.5 mm charge 2.98 g in 3.15 cc from 42.6 mm peak 365.0 MPa barrel 559.0 mm velocity 838.0;
    CREEDMOOR65: "6.5 mm Creedmoor" RIFLE bore 6.7 bullet 9.07 g 34.5 mm charge 2.72 g in 3.10 cc from 37.3 mm peak 420.0 MPa barrel 610.0 mm velocity 825.0;
    LAPUA338: ".338 Lapua Magnum" RIFLE bore 8.6 bullet 16.2 g 44.0 mm charge 5.90 g in 6.40 cc from 49.5 mm peak 420.0 MPa barrel 686.0 mm velocity 905.0;
    BMG50: ".50 BMG" RIFLE bore 12.95 bullet 42.8 g 58.0 mm charge 15.2 g in 16.8 cc from 80.0 mm peak 372.0 MPa barrel 1143.0 mm velocity 887.0;
    GAUGE12: "12 gauge 00 buck" SHOT bore 18.5 bullet 37.0 g 0.0 mm charge 2.10 g in 3.60 cc from 20.0 mm peak 79.0 MPa barrel 457.0 mm velocity 365.0;
}
