//! A street with houses, gaps between them, cars and an open lot at its end,
//! and what rays traced through it bring back to where they were sent out.

use crackthump::acoustics::{
    Hit, Material, REACH, Surroundings, Vec3, along, direction, dot, length, sub, unit,
};
use crackthump::air;
use crackthump::blast::Directivity;
use crackthump::rng::Rng;
use crackthump::room::anywhere;

use crate::exact::BIN;

struct Block {
    low: Vec3,
    high: Vec3,
    material: Material,
}

pub struct Town(Vec<Block>);

/// The listener's ears over the street, m.
const EARS: f32 = 1.65;

impl Town {
    pub fn new() -> Self {
        use Material::{Brick, Concrete, Metal, Plaster};
        let block = |x: [f32; 2], y: [f32; 2], high, material| Block {
            low: [x[0], y[0], 0.0],
            high: [x[1], y[1], high],
            material,
        };
        Self(vec![
            block([-21.0, -9.0], [-60.0, -20.0], 8.0, Brick),
            block([-21.0, -9.0], [-14.0, 10.0], 6.0, Concrete),
            block([-21.0, -9.0], [13.0, 45.0], 12.0, Brick),
            block([9.0, 21.0], [-50.0, -5.0], 5.0, Plaster),
            block([9.0, 21.0], [5.0, 40.0], 10.0, Concrete),
            block([30.0, 50.0], [60.0, 90.0], 8.0, Brick),
            block([-40.0, -39.8], [50.0, 100.0], 2.5, Concrete),
            block([4.0, 6.0], [-12.0, -7.5], 1.5, Metal),
            block([-6.0, -4.0], [20.0, 24.5], 1.5, Metal),
            block([8.0, 10.0], [62.0, 66.5], 1.5, Metal),
        ])
    }

    /// Where a listener walks, a step at a time.
    pub fn walk() -> impl Iterator<Item = Vec3> {
        const STEP: f32 = 2.0;
        (0..55).map(|i| [2.0, -29.7 + STEP * i as f32, EARS])
    }

    fn cast(&self, from: Vec3, way: Vec3) -> Option<Hit> {
        let ground = (way[2] < -1e-6).then(|| Hit {
            distance: -from[2] / way[2],
            point: [0.0; 3],
            normal: [0.0, 0.0, 1.0],
            material: Material::Asphalt,
        });
        let blocks = self.0.iter().filter_map(|b| {
            let (mut near, mut far, mut facing) = (f32::MIN, f32::MAX, 0);
            for axis in 0..3 {
                let to = |wall: f32| (wall - from[axis]) / way[axis];
                let (one, other) = (to(b.low[axis]), to(b.high[axis]));
                if one.min(other) > near {
                    (near, facing) = (one.min(other), axis);
                }
                far = far.min(one.max(other));
            }
            let mut normal = [0.0; 3];
            normal[facing] = -way[facing].signum();
            (near < far && near > 1e-4).then_some(Hit {
                distance: near,
                point: [0.0; 3],
                normal,
                material: b.material,
            })
        });
        let hit = blocks
            .chain(ground)
            .min_by(|a, b| a.distance.total_cmp(&b.distance))?;
        (hit.distance < REACH).then(|| Hit {
            point: along(from, way, hit.distance),
            ..hit
        })
    }

    /// As the title's rays tell it, seen from the listener.
    pub fn around(&self, ear: Vec3) -> Surroundings {
        let seen = |i| {
            let hit = self.cast(ear, direction(i))?;
            Some(Hit {
                point: sub(hit.point, ear),
                ..hit
            })
        };
        Surroundings {
            hits: std::array::from_fn(seen),
        }
    }

    /// As [`crate::exact::traced`], for a gun `gun` from the listener's ears.
    /// Few rays that a far wall scatters would find the ears by themselves:
    /// from there the share that goes to them is counted instead.
    pub fn traced(&self, ear: Vec3, gun: Vec3, aim: Vec3, lean: &Directivity) -> Vec<[f64; 3]> {
        const RAYS: usize = 300_000;
        const LONGEST: f32 = 200.0;
        let mut rng = Rng::new(5);
        let mut heard = Heard::default();
        for _ in 0..RAYS {
            let (mut at, mut way) = (along(ear, gun, 1.0), anywhere(&mut rng));
            let sent = lean.towards(dot(way, aim)).powi(2);
            let mut energy = [4.0 * std::f32::consts::PI * sent / RAYS as f32; 3];
            let mut flown = 0.0;
            let mut is_scattered = false;
            while flown < LONGEST {
                let hit = self.cast(at, way);
                if !is_scattered {
                    heard.pass(
                        at,
                        way,
                        hit.map_or(REACH, |h| h.distance),
                        ear,
                        flown,
                        energy,
                    );
                }
                let Some(hit) = hit else { break };
                let surface = hit.material.surface();
                for (e, kept) in energy.iter_mut().zip(surface.kept()) {
                    *e *= kept;
                }
                flown += hit.distance;
                at = along(hit.point, hit.normal, 1e-3);
                is_scattered = rng.unit() < surface.scatter;
                way = if is_scattered {
                    let to = sub(ear, at);
                    let far = length(to);
                    let facing = dot(to, hit.normal) / far;
                    let is_seen = self.cast(at, unit(to)).is_none_or(|h| h.distance > far);
                    if facing > 0.0 && is_seen {
                        let part = facing / (std::f32::consts::PI * far * far);
                        heard.note(flown + far, energy.map(|e| e * part));
                    }
                    unit(along(anywhere(&mut rng), hit.normal, 1.0))
                } else {
                    along(way, hit.normal, -2.0 * dot(way, hit.normal))
                };
            }
        }
        heard.0
    }
}

struct Heard(Vec<[f64; 3]>);

impl Default for Heard {
    fn default() -> Self {
        Self(vec![[0.0; 3]; 500])
    }
}

impl Heard {
    fn note(&mut self, gone: f32, energy: [f32; 3]) {
        let bin = f64::from(gone) / air::SOUND_SPEED / BIN;
        if let Some(bin) = self.0.get_mut(bin as usize) {
            for ((sum, e), hz) in bin.iter_mut().zip(energy).zip(air::BANDS_HZ) {
                let lost = air::absorption_db_per_m(hz) * f64::from(gone);
                *sum += f64::from(e) * 10f64.powf(-0.1 * lost);
            }
        }
    }

    /// What a ray leaves in a ball around the ears.
    fn pass(&mut self, at: Vec3, way: Vec3, clear: f32, ear: Vec3, flown: f32, energy: [f32; 3]) {
        const ROUND: f32 = 0.7;
        let to = sub(ear, at);
        let nearest = dot(to, way);
        let past = length(along(to, way, -nearest));
        if past < ROUND {
            let half = (ROUND * ROUND - past * past).sqrt();
            let chord = (nearest + half).min(clear) - (nearest - half).max(0.0);
            if chord > 0.0 {
                let volume = 4.0 / 3.0 * std::f32::consts::PI * ROUND.powi(3);
                self.note(flown + nearest.max(0.0), energy.map(|e| e * chord / volume));
            }
        }
    }
}
