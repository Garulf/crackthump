//! Writes shots in different places to WAV files:
//! `cargo run --release --example render -- <directory>`.

mod wav;

use std::path::PathBuf;

use crackthump::acoustics::{Between, Material, Surroundings, Vec3, Way, boxed, unit};
use crackthump::arsenal::{Muzzle, gun};
use crackthump::interior::calibrate;
use crackthump::mixer::{Mixer, OUTPUT_RATE, Place};
use crackthump::rng::Rng;
use crackthump::scene::{Listener, Round, Shot, Site, compose};

const GLOCK: &str = "Glock 17";
const M4: &str = "Colt M4A1";
const AKM: &str = "Kalashnikov AKM";
const PUMP: &str = "Remington 870";
const MP5: &str = "Heckler & Koch MP5A3";
const LYNX: &str = "Gepard GM6 Lynx";
const RIMFIRE: &str = "Ruger 10/22";

struct Take {
    name: &'static str,
    around: Surroundings,
    bursts: Vec<Burst>,
}

struct Burst {
    model: &'static str,
    suppressed: bool,
    from: Vec3,
    aim: Vec3,
    between: Between,
    start: f64,
    shots: usize,
    rounds_a_minute: f64,
}

fn own(model: &'static str, start: f64, shots: usize, rounds_a_minute: f64) -> Burst {
    Burst {
        model,
        suppressed: false,
        from: [0.15, 0.75, -0.12],
        aim: [0.0, 1.0, 0.0],
        between: Between::Nothing,
        start,
        shots,
        rounds_a_minute,
    }
}

fn field() -> Surroundings {
    boxed(
        [0.0; 3],
        [None, None, None, None, None, Some(1.65)],
        Material::Grass,
        Material::Grass,
    )
}

fn street() -> Surroundings {
    boxed(
        [0.0; 3],
        [Some(9.0), Some(13.0), None, Some(70.0), None, Some(1.65)],
        Material::Brick,
        Material::Asphalt,
    )
}

fn garage() -> Surroundings {
    boxed(
        [0.0; 3],
        [
            Some(18.0),
            Some(11.0),
            Some(24.0),
            Some(15.0),
            Some(1.4),
            Some(1.65),
        ],
        Material::Concrete,
        Material::Concrete,
    )
}

fn bedroom() -> Surroundings {
    boxed(
        [0.0; 3],
        [
            Some(2.1),
            Some(1.6),
            Some(2.4),
            Some(1.9),
            Some(0.9),
            Some(1.65),
        ],
        Material::Plaster,
        Material::Fabric,
    )
}

fn takes() -> Vec<Take> {
    let parade = || {
        vec![
            own(GLOCK, 0.2, 2, 150.0),
            own(M4, 1.7, 2, 150.0),
            own(PUMP, 3.2, 1, 60.0),
            own(LYNX, 4.7, 1, 60.0),
        ]
    };
    let far = |start, from: Vec3, aim: Vec3, between| Burst {
        model: AKM,
        suppressed: false,
        from,
        aim: unit(aim),
        between,
        start,
        shots: 3,
        rounds_a_minute: 600.0,
    };
    let corner = Between::Wall {
        around: Some(Way::by([8.5, 30.0, 0.0])),
        other: None,
        shared: 0.3,
        thickness: 10.0,
        material: Material::Brick,
    };
    let next_room = Between::Wall {
        around: None,
        other: None,
        shared: 0.0,
        thickness: 0.12,
        material: Material::Plaster,
    };
    vec![
        Take {
            name: "1-open-field",
            around: field(),
            bursts: parade(),
        },
        Take {
            name: "2-street",
            around: street(),
            bursts: parade(),
        },
        Take {
            name: "3-parking-garage",
            around: garage(),
            bursts: parade(),
        },
        Take {
            name: "4-bedroom",
            around: bedroom(),
            bursts: parade(),
        },
        Take {
            name: "5-rapid-fire-street",
            around: street(),
            bursts: vec![
                own(M4, 0.2, 12, 850.0),
                own(AKM, 2.2, 10, 600.0),
                own(MP5, 4.4, 14, 800.0),
            ],
        },
        Take {
            name: "6-suppressed",
            around: street(),
            bursts: vec![
                own(GLOCK, 0.2, 1, 60.0),
                Burst {
                    suppressed: true,
                    ..own(GLOCK, 1.4, 3, 200.0)
                },
                own(M4, 3.2, 1, 60.0),
                Burst {
                    suppressed: true,
                    ..own(M4, 4.4, 4, 850.0)
                },
                Burst {
                    suppressed: true,
                    ..own(RIMFIRE, 6.0, 3, 250.0)
                },
            ],
        },
        Take {
            name: "7-distance-and-walls",
            around: street(),
            bursts: vec![
                far(0.2, [2.0, 20.0, 0.0], [1.0, 0.0, 0.0], Between::Nothing),
                far(1.8, [2.0, 100.0, 0.0], [1.0, 0.0, 0.0], Between::Nothing),
                far(3.6, [30.0, 60.0, 0.0], [1.0, 0.0, 0.0], corner),
                far(5.4, [5.0, 3.0, 0.0], [1.0, 0.0, 0.0], next_room),
                far(7.0, [2.0, 120.0, 0.0], [-0.03, -1.0, 0.0], Between::Nothing),
            ],
        },
    ]
}

fn render(take: &Take) -> Vec<[f32; 2]> {
    let mut rng = Rng::new(20);
    let site = Site::new(take.around.clone());
    let listener = Listener {
        position: [0.0; 3],
        right: [1.0, 0.0, 0.0],
        ahead: [0.0, 1.0, 0.0],
        pace: 1.0,
    };
    let mut mixer = Mixer::new();
    mixer.enter(Place::new(&site.room));
    let mut voices = vec![];
    let mut end = 0.0f64;
    for burst in &take.bursts {
        let gun = gun(burst.model).unwrap();
        let tuned = calibrate(gun.cartridge);
        let muzzle = if burst.suppressed {
            Muzzle::Suppressor
        } else {
            gun.muzzle
        };
        let rounds: Vec<Round> = (0..burst.shots.min(6))
            .map(|i| Round::bake(gun, muzzle, tuned, i > 0, &mut rng))
            .collect();
        for i in 0..burst.shots {
            let round = &rounds[if i < rounds.len() {
                i
            } else {
                1 + rng.below(rounds.len() - 1)
            }];
            let time =
                burst.start + i as f64 * 60.0 / burst.rounds_a_minute * (1.0 + 0.01 * rng.normal());
            let sway = [0.004 * rng.signed(), 0.0, 0.004 * rng.signed()];
            let aim = unit([burst.aim[0] + sway[0], burst.aim[1], burst.aim[2] + sway[2]]);
            let own = burst.from[1] < 1.0;
            let shot = Shot {
                gun,
                round,
                muzzle: burst.from,
                aim,
                range: 400.0,
                flies_over: false,
                own,
                at: time * f64::from(OUTPUT_RATE),
                around: None,
            };
            compose(&shot, &listener, &site, &burst.between, &mut rng, |v| {
                voices.push(v)
            });
            end = end.max(time);
        }
    }
    voices.sort_by(|a, b| a.at.total_cmp(&b.at));
    let mut voices = voices.into_iter().peekable();
    let mut out = vec![[0.0f32; 2]; ((end + 2.2) * f64::from(OUTPUT_RATE)) as usize];
    for block in out.chunks_mut(480) {
        while voices
            .peek()
            .is_some_and(|v| v.at < (mixer.now() + 960) as f64)
        {
            mixer.play(voices.next().unwrap());
        }
        mixer.render(block);
        mixer.spent.clear();
    }
    out
}

fn main() -> std::io::Result<()> {
    let directory = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| ".".into()));
    std::fs::create_dir_all(&directory)?;
    std::thread::scope(|scope| {
        let written: Vec<_> = takes()
            .into_iter()
            .map(|take| {
                let path = directory.join(format!("{}.wav", take.name));
                scope.spawn(move || {
                    let frames = render(&take);
                    println!(
                        "{} {:.1} s",
                        take.name,
                        frames.len() as f64 / f64::from(OUTPUT_RATE)
                    );
                    wav::write(&path, &frames)
                })
            })
            .collect();
        written
            .into_iter()
            .try_for_each(|t| t.join().expect("a take panicked"))
    })
}
