//! Solutions that need no measurement: an edge, a bullet's shock cone, and a
//! box traced ray by ray.

use std::f64::consts::{PI, TAU};

use crackthump::acoustics::{Material, Vec3, along, dot, length, sub, unit};
use crackthump::air;
use crackthump::blast::Directivity;
use crackthump::gas::RATE;
use crackthump::rng::Rng;

/// A thin screen with its edge up: how far the gun and the listener are from
/// its plane and how far below the edge, m.
#[derive(Clone, Copy)]
pub struct Screen {
    pub gun: (f64, f64),
    pub listener: (f64, f64),
}

impl Screen {
    pub fn straight(self) -> f64 {
        (self.gun.0 + self.listener.0).hypot(self.gun.1 - self.listener.1)
    }

    /// Pressure past the screen, or with both above its edge over it, against that
    /// without it, dB: the exact
    /// field of a point source by a rigid half plane, as an integral along
    /// the edge (Svensson, Fred and Vanderkooy 1999).
    pub fn loss_db(self, hz: f64) -> f64 {
        const INDEX: f64 = 0.5;
        const STEPS: usize = 60_000;
        const FAR: f64 = 9.0;
        let (rs, rr) = (
            self.gun.0.hypot(self.gun.1),
            self.listener.0.hypot(self.listener.1),
        );
        let theta_s = self.gun.0.atan2(self.gun.1);
        let theta_r = TAU - self.listener.0.atan2(self.listener.1);
        let angles = [
            PI + theta_s + theta_r,
            PI + theta_s - theta_r,
            PI - theta_s + theta_r,
            PI - theta_s - theta_r,
        ];
        let k = TAU * hz / air::SOUND_SPEED;
        let step = FAR / STEPS as f64;
        let (re, im) = (0..STEPS).fold((0.0, 0.0), |(re, im), i| {
            let eta = (i as f64 + 0.5) * step;
            let way = (rs * rs + rr * rr + 2.0 * rs * rr * eta.cosh()).sqrt();
            let beta: f64 = angles
                .iter()
                .map(|a| (INDEX * a).sin() / ((INDEX * eta).cosh() - (INDEX * a).cos()))
                .sum();
            let size = INDEX / TAU * beta / way * step;
            let (sin, cos) = (k * way).sin_cos();
            (re - size * cos, im + size * sin)
        });
        let in_sight = self.gun.1 < 0.0 && self.listener.1 < 0.0;
        let direct = f64::from(u8::from(in_sight)) / self.straight();
        let (sin, cos) = (k * self.straight()).sin_cos();
        let (re, im) = (re + direct * cos, im - direct * sin);
        20.0 * (re.hypot(im) * self.straight()).log10()
    }
}

/// What became of a tone in `click`, the answer to a single 1, dB.
pub fn loss_db(click: &[f32], hz: f64) -> f64 {
    let turn = TAU * hz / RATE;
    let (re, im) = click
        .iter()
        .enumerate()
        .fold((0.0, 0.0), |(re, im), (i, x)| {
            let (sin, cos) = (turn * i as f64).sin_cos();
            (re + f64::from(*x) * cos, im + f64::from(*x) * sin)
        });
    -20.0 * re.hypot(im).log10()
}

/// When the first sound of a bullet reaches a point, s after the shot: the
/// least over the whole path of its flight there and the sound's way on.
pub fn first_crack(velocity: f64, loss_per_m: f64, ahead: f64, aside: f64) -> f64 {
    const STEP: f64 = 0.01;
    (0..(ahead / STEP) as usize)
        .map(|i| {
            let s = i as f64 * STEP;
            ((loss_per_m * s).exp() - 1.0) / (loss_per_m * velocity)
                + aside.hypot(ahead - s) / air::SOUND_SPEED
        })
        .fold(f64::MAX, f64::min)
}

/// A box around the listener at the origin, in the order of
/// [`crackthump::acoustics::boxed`].
pub struct Hall {
    pub name: &'static str,
    pub walls: [Option<f32>; 6],
    pub material: Material,
    pub floor: Material,
}

pub const BIN: f64 = 2e-3;
const BINS: usize = 1500;

/// How many rays it takes and how large an ear, m: from far off few come by, and
/// in a street open to the sky the odd one that does would be all there is.
fn enough_for(gun: Vec3) -> (usize, f32) {
    const FAR: f64 = 30.0;
    if metres(gun) < FAR {
        (400_000, 0.4)
    } else {
        (1_600_000, 0.8)
    }
}

/// Energy per band and bin of [`BIN`] seconds after the shot, for a shot that
/// brings a unit of energy at 1 m.
pub fn traced(hall: &Hall, gun: Vec3, aim: Vec3, lean: &Directivity) -> Vec<[f64; 3]> {
    let (rays, ear) = enough_for(gun);
    let mut rng = Rng::new(77);
    let mut heard = vec![[0.0f64; 3]; BINS];
    for _ in 0..rays {
        let way = anywhere(&mut rng);
        let energy = 4.0 * std::f32::consts::PI * lean.towards(dot(way, aim)).powi(2) / rays as f32;
        follow(
            hall,
            None,
            gun,
            way,
            [energy; 3],
            0.0,
            ear,
            &mut heard,
            &mut rng,
        );
    }
    heard
}

/// The same for a shot outside, which comes in by the hall's door.
pub fn traced_in(
    hall: &Hall,
    door: &Door,
    gun: Vec3,
    aim: Vec3,
    lean: &Directivity,
) -> Vec<[f64; 3]> {
    const RAYS: usize = 400_000;
    const EAR: f32 = 0.5;
    let mut rng = Rng::new(79);
    let mut heard = vec![[0.0f64; 3]; BINS];
    for _ in 0..RAYS {
        let across = [
            0.5 * door.wide * rng.signed(),
            0.0,
            0.5 * door.high * rng.signed(),
        ];
        let to = sub(along(door.middle, across, 1.0), gun);
        let (far, way) = (length(to), unit(to));
        let part = door.wide * door.high * way[1].abs() / (far * far);
        let energy = part * lean.towards(dot(way, aim)).powi(2) / RAYS as f32;
        follow(
            hall,
            Some(door),
            gun,
            way,
            [energy; 3],
            0.0,
            EAR,
            &mut heard,
            &mut rng,
        );
    }
    heard
}

/// The same for the shock that a bullet drags along from the gun to the wall
/// it hits: it goes out at right angles to the shock's cone all the way. A
/// metre of it has `share` of the energy that is a unit at 1 m.
pub fn traced_bullet(
    hall: &Hall,
    gun: Vec3,
    aim: Vec3,
    velocity: f64,
    share: [f64; 3],
) -> Vec<[f64; 3]> {
    let (rays, ear) = enough_for(gun);
    const FARTHEST: f32 = 300.0;
    let flies = next_wall(&hall.walls, gun, aim).map_or(FARTHEST, |(metres, _)| metres);
    let slowness = (air::SOUND_SPEED / velocity) as f32;
    let mut rng = Rng::new(80);
    let mut heard = vec![[0.0f64; 3]; BINS];
    let energy = share.map(|share| 4.0 * std::f32::consts::PI * share as f32 * flies / rays as f32);
    for _ in 0..rays {
        let flown = flies * rng.unit();
        let any = anywhere(&mut rng);
        let aside = unit(along(any, aim, -dot(any, aim)));
        let outwards = (1.0 - slowness * slowness).sqrt();
        let way = along(aim.map(|x| x * slowness), aside, outwards);
        let from = along(gun, aim, 0.9999 * flown);
        follow(
            hall,
            None,
            from,
            way,
            energy,
            flown * slowness,
            ear,
            &mut heard,
            &mut rng,
        );
    }
    heard
}

/// Notes what a ray brings a listener at the origin with ears `ear` metres round,
/// from the door on when it comes in by one, until it is lost. It sets out `late`,
/// in metres of sound.
///
/// Few rays that a far wall scatters would find the ears by themselves: from
/// there the share that goes to them is counted instead.
#[allow(clippy::too_many_arguments)]
fn follow(
    hall: &Hall,
    door: Option<&Door>,
    mut at: Vec3,
    mut way: Vec3,
    mut energy: [f32; 3],
    late: f32,
    ear: f32,
    heard: &mut [[f64; 3]],
    rng: &mut Rng,
) {
    const TOWARDS_US: usize = 3;
    let sound = air::SOUND_SPEED as f32;
    let volume = 4.0 / 3.0 * std::f32::consts::PI * ear.powi(3);
    let air_loss = air::BANDS_HZ.map(|f| air::absorption_db_per_m(f) as f32 / 4.343);
    let mut is_counted = false;
    let mut gone = 0.0f32;
    loop {
        let next = next_wall(&hall.walls, at, way);
        let distance = next.map_or(f32::INFINITY, |(distance, _)| distance);
        let nearest = -dot(at, way);
        let past = length(along(at, way, nearest));
        if !is_counted && past < ear && nearest > -ear && nearest < distance + ear {
            let half = (ear * ear - past * past).sqrt();
            let chord = (nearest + half).min(distance) - (nearest - half).max(0.0);
            let bin = (f64::from((late + gone + nearest.max(0.0)) / sound) / BIN) as usize;
            if let (Some(bin), true) = (heard.get_mut(bin), chord > 0.0) {
                for (b, sum) in bin.iter_mut().enumerate() {
                    let air = (-air_loss[b] * (gone + nearest)).exp();
                    *sum += f64::from(energy[b] * air * chord / volume);
                }
            }
        }
        let Some((_, wall)) = next else {
            return;
        };
        gone += distance;
        if f64::from((late + gone) / sound) > BIN * BINS as f64 {
            return;
        }
        let point = along(at, way, distance);
        if let Some(door) = door
            && wall == TOWARDS_US
            && 2.0 * (point[0] - door.middle[0]).abs() < door.wide
            && 2.0 * (point[2] - door.middle[2]).abs() < door.high
        {
            return;
        }
        at = along(at, way, distance * 0.9999);
        let scattered_off = bounce(hall, wall, &mut way, &mut energy, rng);
        is_counted = scattered_off.is_some();
        if let Some(normal) = scattered_off {
            let far = length(at).max(ear);
            let share = dot(normal, unit(at.map(|x| -x))).max(0.0) / std::f32::consts::PI;
            let whole = gone + far;
            if let Some(bin) = heard.get_mut((f64::from((late + whole) / sound) / BIN) as usize) {
                for (b, sum) in bin.iter_mut().enumerate() {
                    let air = (-air_loss[b] * whole).exp();
                    *sum += f64::from(energy[b] * air * share / (far * far));
                }
            }
        }
    }
}

/// A door in the wall towards -y, as wide and as high as this, m.
pub struct Door {
    pub middle: Vec3,
    pub wide: f32,
    pub high: f32,
}

/// The same for listeners outside a hall, on average over all of them. The
/// walls are given from the gun.
pub fn traced_out(
    hall: &Hall,
    door: &Door,
    gun: Vec3,
    aim: Vec3,
    lean: &Directivity,
    ears: &[Vec3],
) -> Vec<[f64; 3]> {
    const RAYS: usize = 3_000_000;
    const EAR: f32 = 0.7;
    const TOWARDS_US: usize = 3;
    let sound = air::SOUND_SPEED as f32;
    let volume = 4.0 / 3.0 * std::f32::consts::PI * EAR.powi(3);
    let air_loss = air::BANDS_HZ.map(|f| air::absorption_db_per_m(f) as f32 / 4.343);
    let mut rng = Rng::new(78);
    let mut heard = vec![[0.0f64; 3]; BINS];
    for _ in 0..RAYS {
        let mut at = [0.0; 3];
        let mut way = anywhere(&mut rng);
        let mut energy =
            [4.0 * std::f32::consts::PI * lean.towards(dot(way, aim)).powi(2) / RAYS as f32; 3];
        let mut gone = 0.0f32;
        while let Some((distance, wall)) = next_wall(&hall.walls, at, way) {
            let point = along(at, way, distance);
            let off = sub(along(gun, point, 1.0), door.middle);
            if wall == TOWARDS_US
                && 2.0 * off[0].abs() < door.wide
                && 2.0 * off[2].abs() < door.high
            {
                for ear in ears {
                    let from = sub(along(gun, at, 1.0), *ear);
                    let nearest = -dot(from, way);
                    let past = length(along(from, way, nearest));
                    if past >= EAR || nearest <= distance {
                        continue;
                    }
                    let whole = gone + nearest;
                    let chord = 2.0 * (EAR * EAR - past * past).sqrt();
                    let weight = chord / (volume * ears.len() as f32);
                    if let Some(bin) = heard.get_mut((f64::from(whole / sound) / BIN) as usize) {
                        for (b, sum) in bin.iter_mut().enumerate() {
                            *sum += f64::from(energy[b] * (-air_loss[b] * whole).exp() * weight);
                        }
                    }
                }
                break;
            }
            gone += distance;
            if f64::from(gone / sound) > BIN * BINS as f64 {
                break;
            }
            bounce(hall, wall, &mut way, &mut energy, &mut rng);
            at = along(at, sub(point, at), 0.9999);
        }
    }
    heard
}

/// Turns a ray round at a wall and takes what the wall keeps. When the wall
/// scatters it, the wall's own direction comes back.
fn bounce(
    hall: &Hall,
    wall: usize,
    way: &mut Vec3,
    energy: &mut [f32; 3],
    rng: &mut Rng,
) -> Option<Vec3> {
    let material = if wall == 5 { hall.floor } else { hall.material };
    let surface = material.surface();
    for (e, kept) in energy.iter_mut().zip(surface.kept()) {
        *e *= kept;
    }
    let (axis, out) = (wall / 2, if wall.is_multiple_of(2) { 1.0 } else { -1.0 });
    if rng.unit() < surface.scatter {
        let mut normal = [0.0; 3];
        normal[axis] = -out;
        *way = unit(along(anywhere(rng), normal, 1.0));
        Some(normal)
    } else {
        way[axis] = -way[axis];
        None
    }
}

fn anywhere(rng: &mut Rng) -> Vec3 {
    let z = rng.signed();
    let turn = std::f32::consts::TAU * rng.unit();
    let flat = (1.0 - z * z).sqrt();
    [flat * turn.cos(), flat * turn.sin(), z]
}

fn next_wall(walls: &[Option<f32>; 6], at: Vec3, way: Vec3) -> Option<(f32, usize)> {
    (0..6)
        .filter_map(|w| {
            let (axis, out) = (w / 2, if w % 2 == 0 { 1.0 } else { -1.0 });
            let speed = way[axis] * out;
            let distance = (walls[w]? - at[axis] * out) / speed;
            (speed > 0.0).then_some((distance.max(0.0), w))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
}

/// From the listener to the gun.
pub fn metres(gun: Vec3) -> f64 {
    f64::from(length(sub(gun, [0.0; 3])))
}
