//! What it costs; `cargo test --release --test cost -- --ignored --nocapture`.

use std::time::Instant;

use crackthump::acoustics::{Between, Material, boxed};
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
        around: Some([4.0, 48.0, 0.0]),
        other: None,
        beyond: None,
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
