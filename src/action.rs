//! The gun working itself: the slide or bolt hitting its stops. Each hit jolts
//! the gun, which pushes the air aside once (the click), and sets its walls
//! bending (the ring), which move as much air in as out and so are heard only
//! as far as they are large against the wave.

use std::f64::consts::{PI, TAU};

use crate::air;
use crate::arsenal::{Action, Gun};
use crate::gas::RATE;
use crate::rng::Rng;

const STEEL_SPEED: f64 = 5050.0;
const STEEL_DENSITY: f64 = 7800.0;
/// Parts that rub in their joints, held in two hands.
const GUN_LOSS: f64 = 0.06;
const HIGHEST_HZ: f64 = 20_000.0;

/// A piece of metal as the air sees it.
struct Body {
    mass: f64,
    /// Of the ball that stands for it, m.
    radius: f64,
    /// The surface that bends, m^2.
    area: f64,
    loss: f64,
}

struct Hit {
    /// Sample it starts at.
    at: usize,
    impulse: f64,
    /// How long the two touch, s.
    contact: f64,
    /// J there are to be had.
    energy: f64,
}

/// The share of a flat piston's radiation that a ball of `ka` gives off when
/// it swings to and fro, as a bending bar does.
fn radiated(ka: f64) -> f64 {
    ka.powi(4) / (ka.powi(4) + 4.0)
}

/// How much of an impulse a mode sees when the contact lasts `contact` s.
fn softened(hz: f64, contact: f64) -> f64 {
    1.0 / (1.0 + (PI * hz * contact).powi(2))
}

/// Adds what `hit` makes of `body`, as heard a metre away.
fn strike(wave: &mut [f32], body: &Body, modes: &[f64], hit: &Hit, rng: &mut Rng) {
    click(wave, body, hit);
    let mut speeds: Vec<f64> = modes
        .iter()
        .map(|hz| hit.impulse / body.mass * rng.normal() * softened(*hz, hit.contact))
        .collect();
    let taken: f64 = speeds.iter().map(|v| 0.5 * body.mass * v * v).sum();
    if taken > hit.energy {
        let scale = (hit.energy / taken).sqrt();
        speeds.iter_mut().for_each(|v| *v *= scale);
    }
    for (hz, speed) in modes.iter().zip(speeds) {
        ring(wave, body, *hz, speed, hit.at);
    }
}

/// The body thrown from rest to its new speed: a ball's answer to a step
/// (Koss and Alfredson), spread over the contact and averaged over all
/// directions.
fn click(wave: &mut [f32], body: &Body, hit: &Hit) {
    let speed = hit.impulse / body.mass;
    let peak = air::DENSITY * air::SOUND_SPEED * speed * body.radius / 3f64.sqrt();
    let touching = ((hit.contact * RATE) as usize).max(1);
    let per_sample = air::SOUND_SPEED / (body.radius * RATE);
    let lasting = (8.0 / per_sample) as usize + 1;
    for push in 0..touching {
        let along = (push as f64 + 0.5) / touching as f64;
        let share = (PI * along).sin() * 0.5 * PI / touching as f64;
        for (i, sample) in wave
            .iter_mut()
            .skip(hit.at + push)
            .take(lasting)
            .enumerate()
        {
            let l = (i as f64 + 0.5) * per_sample;
            *sample += (peak * share * (-l).exp() * (l.cos() - l.sin())) as f32;
        }
    }
}

/// A mode at `hz` whose surface starts at `speed`, dying away.
fn ring(wave: &mut [f32], body: &Body, hz: f64, speed: f64, at: usize) {
    let ka = TAU * hz / air::SOUND_SPEED * body.radius;
    let peak = air::DENSITY
        * air::SOUND_SPEED
        * radiated(ka).sqrt()
        * (body.area / (4.0 * PI)).sqrt()
        * speed;
    let turn = TAU * hz / RATE;
    let decay = (-0.5 * body.loss * turn).exp();
    let (step, mut before, mut now) = (2.0 * decay * turn.cos(), -peak * turn.sin() / decay, 0.0);
    for sample in wave.iter_mut().skip(at) {
        *sample += now as f32;
        (before, now) = (now, step * now - decay * decay * before);
        if now.abs() + before.abs() < 1e-4 * peak.abs() {
            break;
        }
    }
}

/// The bending modes of a gun, Hz: as many as walls of that area and thickness
/// have, at no regular distance, because no two of its parts are alike.
fn gun_modes(gun: &Gun, body: &Body, rng: &mut Rng) -> Vec<f64> {
    const WALL: f64 = 0.004;
    let spacing = WALL * STEEL_SPEED / (3f64.sqrt() * body.area);
    let mut hz = 1.03 * STEEL_SPEED * 0.012 / (gun.receiver * gun.receiver);
    let mut modes = vec![];
    while hz < HIGHEST_HZ {
        modes.push(hz);
        hz -= spacing * f64::from(1.0 - rng.unit()).ln();
    }
    modes
}

/// The slide or bolt after a shot that kicks with `recoil` N s: a metre away,
/// from the moment of firing. `None` where nothing moves by itself.
pub fn cycle(gun: &Gun, recoil: f64, rng: &mut Rng) -> Option<Vec<f32>> {
    const LOADING_SPRING: f64 = 80.0;
    /// Lugs, rails and stops meet one after the other.
    const CONTACTS: usize = 5;
    const BETWEEN_CONTACTS: f64 = 0.25e-3;
    let (open, close) = match gun.action {
        Action::Manual => return None,
        Action::Slide => {
            let speed = 0.75 * recoil / gun.moving;
            (
                gun.travel / speed,
                (2.0 * gun.travel * gun.moving / LOADING_SPRING).sqrt(),
            )
        }
        Action::Cycling(rounds) => (0.35 * 60.0 / rounds, 0.45 * 60.0 / rounds),
    };
    let wobble = 1.0 + 0.03 * f64::from(rng.signed());
    let closing = 1.6 * gun.travel / close;
    let round = gun.cartridge.bullet_mass + gun.cartridge.charge;
    // Against the back stop, picking up the next round, and shut.
    let hits = [
        (open, gun.moving, 0.7 * gun.travel / open, 180e-6),
        (open + 0.4 * close, round, 0.6 * closing, 120e-6),
        (open + close, gun.moving, closing, 90e-6),
    ];
    let body = Body {
        mass: gun.mass,
        // Half of what a gun fills is air.
        radius: (3.0 * 2.0 * gun.mass / STEEL_DENSITY / (4.0 * PI)).cbrt(),
        area: 4.0 * gun.receiver * 0.03,
        loss: GUN_LOSS,
    };
    let modes = gun_modes(gun, &body, rng);
    let mut wave = vec![0.0f32; ((open + close) * 1.05 * RATE) as usize + 5000];
    for (time, mass, speed, contact) in hits {
        let shares: [f64; CONTACTS] = std::array::from_fn(|_| 0.1 + f64::from(rng.unit()));
        let all: f64 = shares.iter().sum();
        let mut time = time * wobble;
        for share in shares.map(|s| s / all) {
            strike(
                &mut wave,
                &body,
                &modes,
                &Hit {
                    at: (time * RATE) as usize,
                    impulse: share * mass * speed,
                    contact: contact * (0.6 + 0.8 * f64::from(rng.unit())),
                    energy: share * 0.5 * mass * speed * speed,
                },
                rng,
            );
            time -= BETWEEN_CONTACTS * f64::from(1.0 - rng.unit()).ln();
        }
    }
    let count = wave.len();
    for (i, sample) in wave.iter_mut().rev().take(400.min(count)).enumerate() {
        *sample *= i as f32 / 400.0;
    }
    Some(wave)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arsenal::{GUNS, gun};

    #[test]
    fn a_slide_is_far_quieter_than_a_shot_and_still_heard() {
        let wave = cycle(&GUNS[0], 3.9, &mut Rng::new(3)).unwrap();
        let peak = wave.iter().fold(0.0f32, |m, p| m.max(p.abs()));
        let db = 20.0 * (peak / 20e-6).log10();
        assert!((95.0..128.0).contains(&db), "{db}");
    }

    #[test]
    fn a_revolver_has_nothing_to_slam() {
        assert!(cycle(gun("Colt Python").unwrap(), 8.0, &mut Rng::new(3)).is_none());
    }

    /// Real slides clack over the whole range without a note of their own.
    #[test]
    fn a_slide_has_no_note() {
        for model in ["Glock 17", "Colt M4A1", "Heckler & Koch MP5A3"] {
            let wave = cycle(gun(model).unwrap(), 3.9, &mut Rng::new(3)).unwrap();
            let pitches: Vec<f64> = (0..240)
                .map(|i| {
                    let hz = 500.0 * 2f64.powf(f64::from(i) / 48.0);
                    let turn = TAU * hz / RATE;
                    let (re, im) = wave
                        .iter()
                        .enumerate()
                        .fold((0.0, 0.0), |(re, im), (k, p)| {
                            let (sin, cos) = (turn * k as f64).sin_cos();
                            (re + f64::from(*p) * cos, im + f64::from(*p) * sin)
                        });
                    (re * re + im * im) * hz
                })
                .collect();
            let all: f64 = pitches.iter().sum();
            let most = pitches
                .windows(8)
                .map(|w| w.iter().sum::<f64>())
                .fold(0.0, f64::max);
            assert!(most < 0.4 * all, "{model}: {:.2}", most / all);
        }
    }
}
