//! What it costs; `cargo test --release --test cost -- --ignored --nocapture`.

use std::time::Instant;

use crackthump::acoustics::{Between, Material, Way, boxed};
use crackthump::arsenal::gun;
use crackthump::interior::calibrate;
use crackthump::mixer::{Mixer, OUTPUT_RATE, Place};
use crackthump::rng::Rng;
use crackthump::scene::{Beyond, Listener, Round, Shot, Site, compose};

/// A firefight: the listener and three others all firing full automatic in a
/// street for four seconds, one of them in a room round a corner.
#[test]
#[ignore = "a benchmark"]
fn a_firefight() {
    let gun = gun("Colt M4A1").unwrap();
    let mut rng = Rng::new(1);
    let tuned = calibrate(gun.cartridge);
    let start = Instant::now();
    let rounds: Vec<Round> = (0..4)
        .map(|_| Round::bake(gun, gun.muzzle, tuned, true, &mut rng))
        .collect();
    println!(
        "bake {:.0} ms a round",
        start.elapsed().as_secs_f64() * 250.0
    );

    let around = boxed(
        [0.0; 3],
        [Some(9.0), Some(13.0), None, Some(70.0), None, Some(1.65)],
        Material::Brick,
        Material::Asphalt,
    );
    let site = Site::new(around);
    let listener = Listener {
        position: [0.0; 3],
        right: [1.0, 0.0, 0.0],
        ahead: [0.0, 1.0, 0.0],
        pace: 1.0,
    };
    let walls = [4.0, 5.0, 3.0, 4.0, 1.4, 1.6].map(Some);
    let theirs = Site::new(boxed([0.0; 3], walls, Material::Plaster, Material::Wood));
    let hidden = Between::Wall {
        around: Some(Way::by([4.0, 48.0, 0.0])),
        other: None,
        shared: 0.05,
        thickness: 0.2,
        material: Material::Brick,
    };
    let mut mixer = Mixer::new();
    mixer.enter(Place::new(&site.room));
    let next_door = Beyond {
        site: &theirs,
        number: 0,
    };
    mixer.enter_beyond(0, Place::new(&theirs.room));
    let (mut composing, mut mixing, mut worst, mut shots, mut voices) = (0.0, 0.0, 0.0f64, 0, 0);
    const SECONDS: usize = 4;
    let mut block = [[0.0f32; 2]; 480];
    for tick in 0..SECONDS * 100 {
        if tick % 7 == 0 {
            for shooter in 0..4 {
                let muzzle = [shooter as f32 * 2.0, 0.8 + 25.0 * shooter as f32, -0.1];
                let at = (mixer.now() + 480) as f64;
                let round = &rounds[rng.below(4)];
                let (between, around) = if shooter == 3 {
                    (hidden, Some(next_door))
                } else {
                    (Between::Nothing, None)
                };
                let shot = Shot {
                    gun,
                    round,
                    muzzle,
                    aim: [0.0, 1.0, 0.0],
                    range: 300.0,
                    flies_over: false,
                    own: shooter == 0,
                    at,
                    around,
                };
                let start = Instant::now();
                compose(&shot, &listener, &site, &between, &mut rng, |v| {
                    voices += 1;
                    mixer.play(v);
                });
                composing += start.elapsed().as_secs_f64();
                shots += 1;
            }
        }
        let start = Instant::now();
        mixer.render(&mut block);
        let took = start.elapsed().as_secs_f64();
        mixing += took;
        worst = worst.max(took);
        mixer.spent.clear();
    }
    println!(
        "{shots} shots, {:.0} voices each: {:.0} us to compose a shot, mixing {:.2} % of a core at {} Hz, worst 10 ms block {:.0} us",
        voices as f64 / shots as f64,
        composing * 1e6 / shots as f64,
        100.0 * mixing / SECONDS as f64,
        OUTPUT_RATE,
        worst * 1e6
    );
}

/// Twenty rifles in full automatic, in the street and then all behind the walls of
/// eight rooms, at the paces of slow motion and focus mode.
#[test]
#[ignore = "a benchmark"]
fn twenty_rifles_at_once() {
    const ROOMS: u32 = 8;
    const BLOCKS: usize = 200;
    let gun = gun("Colt M4A1").unwrap();
    let mut rng = Rng::new(1);
    let tuned = calibrate(gun.cartridge);
    let rounds: Vec<Round> = (0..4)
        .map(|_| Round::bake(gun, gun.muzzle, tuned, true, &mut rng))
        .collect();
    let site = Site::new(boxed(
        [0.0; 3],
        [Some(9.0), Some(13.0), None, Some(70.0), None, Some(1.65)],
        Material::Brick,
        Material::Asphalt,
    ));
    let walls = [4.0, 5.0, 3.0, 4.0, 1.4, 1.6].map(Some);
    let theirs = Site::new(boxed([0.0; 3], walls, Material::Plaster, Material::Wood));
    for is_hidden in [false, true] {
        for pace in [1.0, 0.79, 0.33, 0.155] {
            let mut mixer = Mixer::new();
            mixer.enter(Place::new(&site.room));
            (0..ROOMS).for_each(|n| mixer.enter_beyond(n, Place::new(&theirs.room)));
            mixer.set_pace(pace);
            let listener = Listener {
                position: [0.0; 3],
                right: [1.0, 0.0, 0.0],
                ahead: [0.0, 1.0, 0.0],
                pace,
            };
            let mut block = [[0.0f32; 2]; 480];
            let (mut fired, mut composing) = (0u64, 0.0f64);
            let mut took: Vec<f64> = (0..BLOCKS)
                .map(|_| {
                    while fired * 3360 < mixer.now() + 480 {
                        for shooter in 0..20 {
                            let away = 5.0 + 3.0 * shooter as f32;
                            let between = if is_hidden {
                                Between::Wall {
                                    around: Some(Way::by([7.0, away, 0.0])),
                                    other: None,
                                    shared: 0.05,
                                    thickness: 0.2,
                                    material: Material::Brick,
                                }
                            } else {
                                Between::Nothing
                            };
                            let shot = Shot {
                                gun,
                                round: &rounds[rng.below(4)],
                                muzzle: [if is_hidden { 10.0 } else { 2.0 }, away, 0.0],
                                aim: [0.0, -1.0, 0.0],
                                range: 300.0,
                                flies_over: false,
                                own: false,
                                at: (fired * 3360 + 960) as f64,
                                around: is_hidden.then_some(Beyond {
                                    site: &theirs,
                                    number: shooter % ROOMS,
                                }),
                            };
                            let start = Instant::now();
                            compose(&shot, &listener, &site, &between, &mut rng, |v| {
                                mixer.play(v)
                            });
                            composing += start.elapsed().as_secs_f64();
                        }
                        fired += 1;
                    }
                    let start = Instant::now();
                    mixer.render(&mut block);
                    mixer.spent.clear();
                    start.elapsed().as_secs_f64() * 1e6
                })
                .collect();
            took.sort_by(f64::total_cmp);
            println!(
                "{} at {pace}: {:.0} us to compose a shot, a 10 ms block takes {:.0} us, one in twenty {:.0}, the worst {:.0}",
                if is_hidden {
                    "behind walls"
                } else {
                    "in the street"
                },
                composing * 1e6 / (20 * fired) as f64,
                took[BLOCKS / 2],
                took[BLOCKS * 19 / 20],
                took[BLOCKS - 1],
            );
        }
    }
}
