//! Guns by their dimensions: cartridge, barrel, what is on the muzzle, and
//! the parts that move.

use crate::cartridge::{self, Cartridge};
use crate::gas::Can;

/// What is on the muzzle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Muzzle {
    Bare,
    FlashHider,
    Compensator,
    Brake,
    Suppressor,
}

impl Muzzle {
    /// How much of the gas's forward momentum the device takes away: a
    /// birdcage none that an M16A4's measured blast would show, a brake more
    /// than all of it, which is why the shooter behind one hears the worst.
    pub fn momentum_taken(self) -> f64 {
        match self {
            Self::Bare => 0.0,
            Self::FlashHider => 0.0,
            Self::Compensator => 0.5,
            Self::Suppressor => 0.75,
            Self::Brake => 1.2,
        }
    }
}

/// How the gun works itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    /// The shot's own recoil throws the slide.
    Slide,
    /// A bolt or carrier that keeps a cyclic rate, in rounds a minute.
    Cycling(f64),
    /// Nothing moves until the shooter moves it.
    Manual,
}

#[derive(Clone, Copy, Debug)]
pub struct Gun {
    pub model: &'static str,
    pub cartridge: &'static Cartridge,
    pub barrel: f64,
    pub muzzle: Muzzle,
    pub action: Action,
    /// Of the slide or the bolt and carrier, kg, and how far it goes, m.
    pub moving: f64,
    pub travel: f64,
    /// The whole gun, kg, and the length of the part that rings, m.
    pub mass: f64,
    pub receiver: f64,
}

macro_rules! guns {
    ($($model:literal $cartridge:ident $barrel:literal mm $muzzle:ident $action:expr,
        $moving:literal kg over $travel:literal mm in $mass:literal kg $receiver:literal mm;)*) => {
        pub const GUNS: &[Gun] = &[$(Gun {
            model: $model, cartridge: &cartridge::$cartridge, barrel: $barrel * 1e-3, muzzle: Muzzle::$muzzle,
            action: $action, moving: $moving, travel: $travel * 1e-3, mass: $mass, receiver: $receiver * 1e-3,
        }),*];
    };
}

use Action::{Cycling, Manual, Slide};

guns! {
    "Glock 17" LUGER9 114.0 mm Bare Slide, 0.47 kg over 45.0 mm in 0.90 kg 186.0 mm;
    "Glock 17 with an auto sear" LUGER9 114.0 mm Bare Cycling(1150.0), 0.47 kg over 45.0 mm in 0.92 kg 186.0 mm;
    "Beretta 92FS" LUGER9 125.0 mm Bare Slide, 0.44 kg over 48.0 mm in 1.18 kg 197.0 mm;
    "Colt M1911A1" ACP45 127.0 mm Bare Slide, 0.50 kg over 52.0 mm in 1.26 kg 188.0 mm;
    "Bersa Thunder 380" ACP380 90.0 mm Bare Slide, 0.28 kg over 38.0 mm in 0.66 kg 150.0 mm;
    "Smith & Wesson M&P9" LUGER9 108.0 mm Bare Slide, 0.48 kg over 45.0 mm in 0.88 kg 187.0 mm;
    "Desert Eagle Mark XIX" AE50 152.0 mm Bare Slide, 0.75 kg over 55.0 mm in 2.05 kg 230.0 mm;

    "Smith & Wesson Model 10" SPL38 102.0 mm Bare Manual, 0.0 kg over 0.0 mm in 0.96 kg 150.0 mm;
    "Smith & Wesson Model 642" SPL38 48.0 mm Bare Manual, 0.0 kg over 0.0 mm in 0.45 kg 110.0 mm;
    "Colt Python" MAG357 152.0 mm Bare Manual, 0.0 kg over 0.0 mm in 1.20 kg 170.0 mm;
    "Taurus Raging Hunter" MAG44 213.0 mm Compensator Manual, 0.0 kg over 0.0 mm in 1.56 kg 200.0 mm;
    "Smith & Wesson Model 629" MAG44 165.0 mm Bare Manual, 0.0 kg over 0.0 mm in 1.35 kg 180.0 mm;

    "Heckler & Koch MP5A3" LUGER9 225.0 mm Bare Cycling(800.0), 0.60 kg over 95.0 mm in 3.00 kg 330.0 mm;
    "Heckler & Koch MP5K" LUGER9 115.0 mm Bare Cycling(900.0), 0.55 kg over 75.0 mm in 2.10 kg 280.0 mm;
    "MAC-10" ACP45 146.0 mm Bare Cycling(1150.0), 0.62 kg over 60.0 mm in 2.84 kg 269.0 mm;
    "Intratec TEC-9" LUGER9 127.0 mm Bare Slide, 0.45 kg over 80.0 mm in 1.23 kg 240.0 mm;
    "Brügger & Thomet MP9" LUGER9 130.0 mm Bare Cycling(1100.0), 0.40 kg over 60.0 mm in 1.40 kg 260.0 mm;
    "Brügger & Thomet APC9K" LUGER9 110.0 mm Bare Cycling(1080.0), 0.55 kg over 65.0 mm in 2.20 kg 250.0 mm;
    "Uzi" LUGER9 260.0 mm Bare Cycling(600.0), 0.72 kg over 100.0 mm in 3.50 kg 300.0 mm;
    "FN P90" FN57 264.0 mm FlashHider Cycling(900.0), 0.38 kg over 90.0 mm in 2.60 kg 350.0 mm;

    "Remington 870" GAUGE12 470.0 mm Bare Manual, 0.0 kg over 0.0 mm in 3.20 kg 240.0 mm;
    "Remington 870, 14 inch" GAUGE12 356.0 mm Bare Manual, 0.0 kg over 0.0 mm in 2.80 kg 240.0 mm;
    "Stoeger Coach Gun" GAUGE12 508.0 mm Bare Manual, 0.0 kg over 0.0 mm in 2.90 kg 200.0 mm;
    "Sawn-off double" GAUGE12 280.0 mm Bare Manual, 0.0 kg over 0.0 mm in 2.20 kg 200.0 mm;
    "Beretta DT11" GAUGE12 760.0 mm Bare Manual, 0.0 kg over 0.0 mm in 4.00 kg 200.0 mm;
    "Sawn-off over-and-under" GAUGE12 300.0 mm Bare Manual, 0.0 kg over 0.0 mm in 2.40 kg 200.0 mm;
    "Beretta A391" GAUGE12 660.0 mm Bare Cycling(280.0), 0.42 kg over 90.0 mm in 3.30 kg 260.0 mm;
    "Beretta A391, short" GAUGE12 470.0 mm Bare Cycling(280.0), 0.42 kg over 90.0 mm in 3.00 kg 260.0 mm;
    "Benelli M4" GAUGE12 470.0 mm Bare Cycling(300.0), 0.48 kg over 95.0 mm in 3.82 kg 280.0 mm;
    "Franchi SPAS-12" GAUGE12 546.0 mm Bare Cycling(250.0), 0.55 kg over 95.0 mm in 4.40 kg 300.0 mm;
    "Saiga-12K" GAUGE12 430.0 mm Bare Cycling(350.0), 0.55 kg over 100.0 mm in 3.50 kg 290.0 mm;

    "Colt M4A1" NATO556 368.0 mm FlashHider Cycling(850.0), 0.43 kg over 95.0 mm in 3.10 kg 200.0 mm;
    "Kalashnikov AKM" M43 415.0 mm Compensator Cycling(600.0), 0.52 kg over 125.0 mm in 3.30 kg 260.0 mm;
    "Micro Draco" M43 159.0 mm Bare Cycling(650.0), 0.50 kg over 120.0 mm in 2.20 kg 260.0 mm;
    "Heckler & Koch HK433" NATO556 368.0 mm FlashHider Cycling(700.0), 0.45 kg over 90.0 mm in 3.40 kg 230.0 mm;
    "Springfield Hellion" NATO556 406.0 mm FlashHider Cycling(850.0), 0.48 kg over 90.0 mm in 3.60 kg 260.0 mm;
    "FN FAL" NATO762 533.0 mm FlashHider Cycling(680.0), 0.63 kg over 100.0 mm in 4.25 kg 280.0 mm;
    "Ruger PC Carbine" LUGER9 409.0 mm Bare Cycling(700.0), 0.68 kg over 60.0 mm in 3.10 kg 240.0 mm;
    "Ruger Mini-14" NATO556 470.0 mm Bare Cycling(700.0), 0.45 kg over 85.0 mm in 3.10 kg 230.0 mm;
    "Ruger 10/22" LR22 470.0 mm Bare Cycling(900.0), 0.17 kg over 35.0 mm in 2.30 kg 170.0 mm;
    "Springfield M1A" NATO762 559.0 mm FlashHider Cycling(725.0), 0.62 kg over 100.0 mm in 4.20 kg 260.0 mm;
    "Mk 14 EBR" NATO762 457.0 mm Brake Cycling(725.0), 0.62 kg over 100.0 mm in 5.10 kg 300.0 mm;

    "Remington 700" CREEDMOOR65 610.0 mm Bare Manual, 0.0 kg over 0.0 mm in 3.40 kg 220.0 mm;
    "Remington 700 PSS" NATO762 660.0 mm Bare Manual, 0.0 kg over 0.0 mm in 4.10 kg 220.0 mm;
    "Remington 700 AICS" NATO762 610.0 mm Bare Manual, 0.0 kg over 0.0 mm in 5.40 kg 220.0 mm;
    "Remington MSR" LAPUA338 686.0 mm Brake Manual, 0.0 kg over 0.0 mm in 5.90 kg 250.0 mm;
    "Gepard GM6 Lynx" BMG50 730.0 mm Brake Cycling(200.0), 2.60 kg over 150.0 mm in 11.40 kg 400.0 mm;

    "FN M249" NATO556 465.0 mm FlashHider Cycling(800.0), 0.72 kg over 120.0 mm in 7.50 kg 350.0 mm;
    "M60E6" NATO762 560.0 mm FlashHider Cycling(600.0), 1.05 kg over 140.0 mm in 9.30 kg 380.0 mm;
}

/// The gun of that name in [`GUNS`].
pub fn gun(model: &str) -> Option<&'static Gun> {
    GUNS.iter().find(|g| g.model == model)
}

/// A suppressor of the usual size for a bore.
pub fn can_for(cartridge: &Cartridge) -> Can {
    /// Cans are bored 1.0 to 1.5 mm over the bullet.
    const CLEARANCE: f64 = 1.2e-3;
    let (length, diameter, blast_chamber, baffles) = match cartridge.bore * 1e3 {
        b if b > 15.0 => (0.254, 0.048, 0.070, 7),
        b if b > 12.8 => (0.380, 0.060, 0.110, 8),
        b if b > 9.5 => (0.205, 0.032, 0.050, 9),
        b if b > 9.0 => (0.190, 0.030, 0.045, 9),
        b if b > 8.0 => (0.240, 0.040, 0.060, 9),
        b if b > 6.0 => (0.200, 0.037, 0.050, 8),
        _ if cartridge.charge < 0.2e-3 => (0.130, 0.022, 0.020, 8),
        _ => (0.170, 0.035, 0.045, 7),
    };
    Can {
        length,
        diameter,
        blast_chamber,
        baffles,
        hole: cartridge.bore + CLEARANCE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_name_is_two_guns() {
        for (i, g) in GUNS.iter().enumerate() {
            assert!(
                GUNS[..i].iter().all(|other| other.model != g.model),
                "{}",
                g.model
            );
        }
    }

    #[test]
    fn every_can_has_room_for_its_baffles() {
        for g in GUNS {
            let can = can_for(g.cartridge);
            assert!(
                (can.length - can.blast_chamber) / can.baffles as f64 > 9e-3,
                "{}",
                g.model
            );
            assert!(can.hole < can.diameter / 2.0, "{}", g.model);
        }
    }
}
