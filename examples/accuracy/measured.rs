//! What others measured, with where to read it.

pub const CUT_DOWN_556: &str = "https://rifleshooter.com/2014/04/223-remington5-56-nato-velocity-versus-barrel-length-a-man-his-chop-box-and-his-friends-rifle/";
pub const SHORT_556: &str = "https://www.luckygunner.com/lounge/223-ballistics/";
pub const CUT_DOWN_308: &str = "https://rifleshooter.com/2014/12/308-winchester-7-62x51mm-nato-barrel-length-versus-velocity-28-to-16-5/";
pub const BY_THE_INCH_9: &str = "http://www.ballisticsbytheinch.com/9luger.html";
pub const CUT_INCH_BY_INCH: &str =
    "http://www.dtic.mil/ndia/2010/armament/WednesdayCumberlandPhilipDater.pdf";
pub const QUANTICO: &str = "https://stacks.cdc.gov/view/cdc/221680/cdc_221680_DS1.pdf";
pub const TEN_SHOTS: &str =
    "https://www.montana.edu/rmaher/publications/maher_aesconf_0619_20461.pdf";
pub const TEN_GUNS_AROUND: &str =
    "https://www.montana.edu/rmaher/publications/maher_aesconf_0610_1-6.pdf";
pub const RIFLE_FROM_20_HZ: &str =
    "https://pub.dega-akustik.de/DAS-DAGA_2025/files/upload/paper/188.pdf";
pub const SILENCERS: &str = "https://pmc.ncbi.nlm.nih.gov/articles/PMC8588962/";
pub const CRACKS: &str = "https://archive.cone.informatik.uni-freiburg.de/teaching/labcourse/Adhocnetworks-w07/wsn/shooter.pdf";
pub const AIR: &str = "https://cdn.standards.iteh.ai/samples/20649/f3dc22f932b648bdbfb5fea04fe41f66/ISO-9613-2-1996.pdf";
pub const WALLS: &str = "https://ntrs.nasa.gov/api/citations/19820003985/downloads/19820003985.pdf";

/// A 5.56 rifle 10 m off, figures 7 to 9: degrees from the bore, and the
/// spectrum at [`BASS_HZ`] against that at 500 Hz, dB.
pub const BASS_556: [(f64, [f64; 4]); 3] = [
    (10.0, [-18.6, -13.0, -9.2, -3.9]),
    (90.0, [-19.0, -13.0, -9.1, -3.7]),
    (130.0, [-16.0, -11.1, -7.7, -2.8]),
];
pub const BASS_HZ: [f64; 4] = [31.5, 63.0, 100.0, 200.0];

/// Barrel in inches, velocity in ft/s.
pub const M855_CUT_DOWN: &[(f64, f64)] = &[
    (26.0, 3280.0),
    (24.0, 3188.0),
    (22.0, 3158.0),
    (20.0, 3097.0),
    (18.0, 3052.0),
    (16.5, 2992.0),
];
/// Another lot of M855: barrel in inches, pressure in the bore as the bullet
/// leaves in psi, velocity in ft/s, and the peak a metre to the left in dBA.
pub const M855_INCH_BY_INCH: &[(f64, f64, f64, f64)] = &[
    (24.0, 4800.0, 2964.0, 162.5),
    (20.0, 5717.0, 2979.0, 162.9),
    (18.0, 6600.0, 2889.0, 163.1),
    (16.0, 7430.0, 2786.0, 163.3),
    (14.0, 8487.0, 2686.0, 163.6),
    (12.0, 9814.0, 2626.0, 164.6),
    (10.0, 12140.0, 2575.0, 164.3),
    (8.0, 15860.0, 2357.0, 164.7),
    (6.0, 20760.0, 2034.0, 164.5),
    (5.0, 25042.0, 1823.0, 165.1),
];
/// What must be added to those pressures: between the 5 and the 24 inch
/// barrel they push the bullet with 9.9 ksi on average, and it gains the
/// speed of 12.
pub const GAUGE_READS_LOW: f64 = 1.21;
pub const M855_SHORT: &[(f64, f64)] = &[
    (18.0, 3058.0),
    (16.0, 2990.0),
    (14.5, 2920.0),
    (10.5, 2653.0),
    (7.0, 2257.0),
];
/// Winchester's 147 grain ball.
pub const BALL_308: &[(f64, f64)] = &[
    (28.0, 2965.0),
    (24.0, 2909.0),
    (22.0, 2837.0),
    (20.0, 2804.0),
    (18.0, 2739.0),
    (16.5, 2682.0),
];
/// The mean of ten loads, each against its own speed from 16 inches; they
/// differ from it by 1.4 to 1.9 %. Scaled to 1243 ft/s.
pub const LUGER: &[(f64, f64)] = &[
    (16.0, 1243.0),
    (10.0, 1202.0),
    (8.0, 1183.0),
    (6.0, 1145.0),
    (5.0, 1121.0),
    (4.0, 1066.0),
    (3.0, 1004.0),
];

/// Peak around an M16A4 on a stand, dB at 3.67 m every 15 degrees from 15 on,
/// read off figure 12, both sides averaged. Nothing was clipped.
pub const M16_AROUND: [f64; 11] = [
    163.4, 163.1, 161.9, 160.0, 158.4, 155.9, 152.3, 150.3, 148.0, 145.5, 144.2,
];

pub const AZIMUTHS: [f64; 10] = [0.0, 9.0, 40.5, 49.5, 85.5, 94.5, 130.5, 139.5, 171.0, 180.0];
/// Level over the first 9 ms 3 m away at [`AZIMUTHS`], dB, read off figures 2
/// to 4.
pub const LEVELS: [(&str, [f64; 10]); 6] = [
    (
        ".308 rifle",
        [
            145.2, 145.0, 143.5, 142.3, 138.8, 137.9, 132.0, 131.1, 128.5, 129.1,
        ],
    ),
    (
        ".223 rifle",
        [
            144.0, 144.3, 143.4, 142.8, 137.8, 137.0, 130.9, 129.6, 127.3, 127.9,
        ],
    ),
    (
        "12 gauge",
        [
            143.9, 145.1, 141.2, 139.9, 136.0, 135.6, 132.0, 131.7, 129.2, 130.9,
        ],
    ),
    (
        ".357 revolver",
        [
            143.7, 143.4, 141.3, 141.1, 138.4, 136.9, 133.6, 132.8, 128.8, 130.4,
        ],
    ),
    (
        "9 mm pistol",
        [
            140.5, 140.0, 138.0, 138.0, 134.8, 134.1, 130.3, 129.5, 125.0, 126.8,
        ],
    ),
    (
        ".45 pistol",
        [
            136.6, 137.0, 136.5, 136.2, 133.8, 133.6, 131.1, 129.3, 126.1, 129.0,
        ],
    ),
];

/// Peak 0.6 m to the left of the muzzle, dB, bare and with a silencer. Only
/// their difference counts: a .223 bare is 7 dB over [`M855_INCH_BY_INCH`]'s.
pub const BESIDE: [(&str, f64, f64); 4] = [
    (".22 pistol, 10 inch", 160.0, 138.0),
    (".22 rifle", 152.0, 131.0),
    (".223 bolt rifle", 176.0, 148.0),
    (".308 bolt rifle", 176.0, 150.0),
];

/// Length of the N wave, microseconds, at `b` metres from the bullet's path:
/// `factor * b^power`, fitted to 196 shots.
pub const CRACK_LENGTHS: [(&str, f64, f64); 3] = [
    ("5.56 mm", 144.39, 0.1757),
    ("7.62 mm", 178.11, 0.1996),
    (".50 BMG", 237.75, 0.2059),
];

pub const OCTAVES: [f64; 6] = [250.0, 500.0, 1e3, 2e3, 4e3, 8e3];
/// Celsius, per cent, dB/km at [`OCTAVES`].
pub const AIR_TABLE: [(f64, f64, [f64; 6]); 6] = [
    (10.0, 70.0, [1.0, 1.9, 3.7, 9.7, 32.8, 117.0]),
    (20.0, 70.0, [1.1, 2.8, 5.0, 9.0, 22.9, 76.6]),
    (30.0, 70.0, [1.0, 3.1, 7.4, 12.7, 23.1, 59.3]),
    (15.0, 20.0, [1.2, 2.7, 8.2, 28.2, 88.8, 202.0]),
    (15.0, 50.0, [1.2, 2.2, 4.2, 10.8, 36.2, 129.0]),
    (15.0, 80.0, [1.1, 2.4, 4.1, 8.3, 23.7, 82.8]),
];

/// Laboratory transmission loss at [`OCTAVES`], dB (table 5.2).
pub const TRANSMISSION: [(&str, [f64; 6]); 5] = [
    ("concrete, 103 mm", [35.0, 37.0, 43.0, 44.0, 50.0, 55.0]),
    ("brick, 125 mm", [37.0, 40.0, 46.0, 54.0, 57.0, 59.0]),
    ("glass, 6 mm", [24.0, 28.0, 32.0, 27.0, 35.0, 39.0]),
    ("plywood, 20 mm", [22.0, 27.0, 28.0, 25.0, 27.0, 35.0]),
    ("stud wall, 124 mm", [22.0, 28.0, 38.0, 50.0, 52.0, 55.0]),
];
