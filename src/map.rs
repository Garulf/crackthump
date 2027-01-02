//! Where in a place the sound of a shot beside the listener gets to, and when.

use std::f32::consts::{PI, TAU};

use crate::acoustics::{Vec3, along, length};
use crate::air;
use crate::room::{KNOTS, WAYS, between_ways};

/// Each ring is so much wider than the one inside it, from [`FIRST`] metres on.
const WIDER: f32 = 1.25;
const FIRST: f32 = 1.0;
const RINGS: usize = 22;
const SPOKES: usize = 24;
/// How finely what the listener sees of each spoke is told: a passage 4 m wide
/// has to be seen down to its end.
const FINER: usize = 32;
/// How many ways round them the listener looks to see how far the place goes.
const ROUND: usize = SPOKES * FINER;
/// Below the listener, level with them and above.
const LAYERS: usize = 3;
const HIGH: f32 = 4.0;
/// How often each ray is asked where it is for each of [`KNOTS`].
const LOOKS: usize = 16;

/// A shot far off in the same place gets to the listener by the same ways as one
/// beside them gets there, taken the other way round: so this tells how thin its
/// sound is by then.
pub struct Map {
    /// The energy in each part of the place by [`KNOTS`], a cubic metre, by the
    /// way it goes there, of [`WAYS`].
    parts: Vec<[f32; WAYS.len()]>,
    /// The same round the listener, whichever way it goes, for each ring in as
    /// large a part.
    here: [[f32; RINGS]; KNOTS.len()],
    /// But no smaller than this round them, m.
    within: f32,
    /// How far they see each way round, m.
    clear: [f32; ROUND],
    /// Which share of each part they see. What is behind a wall is not the same
    /// place, and what they see nothing of counts as a whole.
    seen: [[f32; SPOKES]; RINGS],
}

fn number(knot: usize, layer: usize, ring: usize, spoke: usize) -> usize {
    ((knot * LAYERS + layer) * RINGS + ring) * SPOKES + spoke
}

/// From where on a ring is, m.
fn starts(ring: usize) -> f32 {
    FIRST * WIDER.powi(ring as i32)
}

/// How large a part of the place is, m^2.
fn area(ring: usize) -> f32 {
    area_within(starts(ring)) * (WIDER * WIDER - 1.0) / SPOKES as f32
}

fn area_within(radius: f32) -> f32 {
    PI * radius * radius
}

/// Rings and spokes from the middle to a place, both in parts of one.
fn on_the_map(x: f32, y: f32) -> (f32, f32) {
    let ring = 0.5 * ((x * x + y * y) / (FIRST * FIRST)).ln() / WIDER.ln();
    (ring, (y.atan2(x) / TAU).rem_euclid(1.0) * SPOKES as f32)
}

/// When a knot's time begins: half way from the one before.
fn begins(knot: usize) -> f32 {
    match knot {
        0 => 0.0,
        k if k < KNOTS.len() => 0.5 * (KNOTS[k - 1] + KNOTS[k]),
        k => 2.0 * KNOTS[k - 1] - begins(k - 1),
    }
}

impl Map {
    /// For a listener who sees as far as `clear` tells by the part of the way
    /// round, and `within` some metres of whom it is as beside them.
    pub fn new(within: f32, clear: impl Fn(f32) -> f32) -> Self {
        let clear = std::array::from_fn(|i| clear((i as f32 + 0.5) / ROUND as f32));
        let seen = std::array::from_fn(|ring| {
            let [inner, outer] = [starts(ring), starts(ring + 1)].map(area_within);
            std::array::from_fn(|spoke| {
                let of_it = clear[spoke * FINER..][..FINER].iter();
                let seen = of_it.map(|far| (area_within(*far).min(outer) - inner).max(0.0));
                seen.sum::<f32>() / (outer - inner) / FINER as f32
            })
        });
        Self {
            parts: vec![[0.0; WAYS.len()]; KNOTS.len() * LAYERS * RINGS * SPOKES],
            here: [[0.0; RINGS]; KNOTS.len()],
            within,
            clear,
            seen,
        }
    }

    /// The moments a ray is asked at, m of its way.
    pub fn looks() -> [f32; KNOTS.len() * LOOKS] {
        std::array::from_fn(|i| {
            let (knot, look) = (i / LOOKS, i % LOOKS);
            let part = (look as f32 + 0.5) / LOOKS as f32;
            let when = begins(knot) + part * (begins(knot + 1) - begins(knot));
            when * air::SOUND_SPEED as f32
        })
    }

    /// Notes that at look `index` a ray with `energy` was `at`, on its `way`.
    pub fn note(&mut self, index: usize, at: Vec3, way: Vec3, energy: f32) {
        let knot = index / LOOKS;
        let layer = ((at[2] + 0.5 * HIGH) / HIGH).floor() + 1.0;
        if !(0.0..LAYERS as f32).contains(&layer) {
            return;
        }
        let (ring, spoke) = on_the_map(at[0], at[1]);
        let far = at[0].hypot(at[1]);
        let is_seen = far < self.clear[((spoke * FINER as f32) as usize).min(ROUND - 1)];
        if layer == 1.0 && is_seen {
            // For the smallest part it is in; [`Self::finish`] adds up.
            let smallest = if far < self.within {
                0
            } else {
                let larger = (area_within(far) / area(0)).ln() / (2.0 * WIDER.ln());
                larger.max(0.0).ceil() as usize
            };
            if let Some(here) = self.here[knot].get_mut(smallest) {
                *here += energy;
            }
        }
        if !(0.0..RINGS as f32).contains(&ring) {
            return;
        }
        let (ring, spoke) = (ring as usize, (spoke as usize).min(SPOKES - 1));
        if !is_seen && self.seen[ring][spoke] > 0.0 {
            return;
        }
        let part = &mut self.parts[number(knot, layer as usize, ring, spoke)];
        for (sum, share) in part.iter_mut().zip(between_ways(way)) {
            *sum += energy * share;
        }
    }

    /// Makes energies of parts of any size those of a cubic metre.
    pub fn finish(&mut self) {
        for here in &mut self.here {
            let mut sum = 0.0;
            for (ring, here) in here.iter_mut().enumerate() {
                sum += *here;
                let round = area(ring).max(area_within(self.within));
                let seen = self.clear.map(|far| area_within(far).min(round));
                *here = sum / (seen.iter().sum::<f32>() / ROUND as f32 * HIGH);
            }
        }
        for (i, part) in self.parts.iter_mut().enumerate() {
            let (ring, spoke) = (i / SPOKES % RINGS, i % SPOKES);
            let seen = self.seen[ring][spoke];
            let large = area(ring) * HIGH * if seen > 0.0 { seen } else { 1.0 };
            *part = part.map(|sum| sum / large);
        }
    }

    /// How strongly the place rings for the listener `after` seconds after a
    /// shot `there`, against one beside them that sounded alike all round:
    /// energy. `lean` tells the pressure it sets out with each way. `None` right
    /// beside the listener, and next to that it is not all to go by: how sure it
    /// is comes with it, from 0 to 1.
    pub fn at(&self, there: Vec3, after: f32, lean: impl Fn(Vec3) -> f32) -> Option<(f32, f32)> {
        const SURE: f32 = 1.3;
        let far = there[0].hypot(there[1]);
        if !(FIRST..f32::MAX).contains(&far) {
            return None;
        }
        let sure = ((far - FIRST) / (SURE - FIRST)).min(1.0);
        let sends = WAYS.map(|way| lean(way.map(|x| -x)).powi(2));
        Some((self.by_then(there, after, &sends), sure))
    }

    /// Which length of a line, `long` metres on from `start`, a place rings of for
    /// the listener by each knot, against by a shot beside them: a sound whose time
    /// and relative energy come from `emission`, and which sets out each way with
    /// the energy that `lean` tells.
    pub fn along_a_line(
        &self,
        start: Vec3,
        way: Vec3,
        long: f32,
        emission: impl Fn(f32) -> (f32, f32),
        lean: impl Fn(Vec3) -> f32,
    ) -> [f32; KNOTS.len()] {
        /// A piece of it is so long, and the further on the longer, m.
        const PIECE: f32 = 1.0;
        const LONGER: f32 = 0.25;
        let sends = WAYS.map(|way| lean(way.map(|x| -x)));
        let mut line = [0.0; KNOTS.len()];
        let mut from = 0.0;
        while from < long {
            let piece = (PIECE + LONGER * from).min(long - from);
            let on = from + 0.5 * piece;
            let at = along(start, way, on);
            let soonest = length(at) / air::SOUND_SPEED as f32;
            let (time, energy) = emission(on);
            for (line, knot) in line.iter_mut().zip(KNOTS) {
                let after = knot - time;
                if after >= soonest {
                    *line += piece * energy * self.by_then(at, after, &sends);
                }
            }
            from += piece;
        }
        line
    }

    fn by_then(&self, there: Vec3, after: f32, sends: &[f32; WAYS.len()]) -> f32 {
        let part = |knot: usize| self.part(knot, there, sends);
        let next = KNOTS.partition_point(|t| *t < after);
        if next == 0 || next == KNOTS.len() {
            return part(next.min(KNOTS.len() - 1));
        }
        let between = (after - KNOTS[next - 1]) / (KNOTS[next] - KNOTS[next - 1]);
        let (before, then) = (part(next - 1), part(next));
        before + between * (then - before)
    }

    fn part(&self, knot: usize, there: Vec3, sends: &[f32; WAYS.len()]) -> f32 {
        /// More than this is one ray by itself and not how the place is.
        const MOST: f32 = 2.0;
        let (ring, spoke) = on_the_map(there[0], there[1]);
        let ring = (ring - 0.5).clamp(0.0, (RINGS - 1) as f32);
        let spoke = (spoke - 0.5).rem_euclid(SPOKES as f32);
        let layer = (there[2] / HIGH + 1.0).clamp(0.0, (LAYERS - 1) as f32);
        /// What is behind a wall counts so much beside what is not.
        const HIDDEN: f32 = 1e-3;
        let (mut here, mut all, mut sum, mut whole) = (0.0, 0.0, 0.0, 0.0);
        for (ring, out) in between(ring, RINGS) {
            here += out * self.here[knot][ring];
            for (layer, up) in between(layer, LAYERS) {
                for (spoke, round) in between(spoke, usize::MAX) {
                    let part = &self.parts[number(knot, layer, ring, spoke % SPOKES)];
                    let sent: f32 = part.iter().zip(sends).map(|(e, s)| e * s).sum();
                    let counts = up * out * round * (self.seen[ring][spoke % SPOKES] + HIDDEN);
                    whole += counts;
                    all += counts * part.iter().sum::<f32>();
                    sum += counts * sent;
                }
            }
        }
        // Where hardly a ray came by there is nothing to tell them apart by.
        let one_ray = 1.0 / (area(ring as usize).max(area_within(self.within)) * HIGH);
        let thick = (all / whole + one_ray) / (here + one_ray);
        (sum / whole + one_ray) / (here + one_ray) * (MOST / thick).min(1.0)
    }
}

/// The two whole numbers under `count` round `at` and how much of each to take.
fn between(at: f32, count: usize) -> [(usize, f32); 2] {
    let below = at as usize;
    let part = at - below as f32;
    [(below, 1.0 - part), ((below + 1).min(count - 1), part)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acoustics::{Material, Surroundings, boxed};
    use crate::rng::Rng;
    use crate::room::{Room, View, anywhere};

    #[test]
    fn a_way_is_shared_out_whole_and_all_ways_alike() {
        const MANY: usize = 100_000;
        let mut rng = Rng::new(1);
        let mut sum = [0.0; WAYS.len()];
        for _ in 0..MANY {
            let shares = between_ways(anywhere(&mut rng));
            assert!((shares.iter().sum::<f32>() - 1.0).abs() < 1e-4);
            for (sum, share) in sum.iter_mut().zip(shares) {
                *sum += share / MANY as f32;
            }
        }
        for (sum, share) in sum.into_iter().zip(Room::ALIKE) {
            assert!((sum - share).abs() < 0.002, "{sum} {share}");
        }
    }

    /// A concrete room 7 by 8 metres with the listener in it, and a door 1.1 m
    /// wide 2 m ahead of them.
    fn room_with_a_door() -> Surroundings {
        const AHEAD: f32 = 2.0;
        let walls = [3.5, 3.5, AHEAD, 6.0, 1.4, 1.6].map(Some);
        let mut around = boxed([0.0; 3], walls, Material::Concrete, Material::Concrete);
        for hit in &mut around.hits {
            let is_door = |h: &mut crate::acoustics::Hit| {
                h.point[1] > AHEAD - 0.01 && h.point[0].abs() < 0.55 && h.point[2] < 0.5
            };
            hit.take_if(is_door);
        }
        around
    }

    #[test]
    fn a_room_hardly_rings_of_a_gun_out_by_its_door() {
        let around = room_with_a_door();
        let (_, map) = Room::and_map(&around, &View::of(&around));
        let part = |y: f32| map.at([0.0, y, 0.0], 0.1, |_| 1.0).unwrap().0;
        let [inside, just_out, far_out] = [-4.0, 4.5, 9.0].map(part);
        assert!((0.6..1.5).contains(&inside), "{inside}");
        assert!(just_out < 0.12, "{just_out}");
        assert!(far_out < 0.6 * just_out, "{just_out} {far_out}");
    }

    /// Down a narrow tunnel no step to the side changes how a far gun rings.
    #[test]
    fn a_narrow_passage_is_seen_down_to_its_end() {
        let part = |aside: f32| {
            let walls = [
                Some(2.0 - aside),
                Some(2.0 + aside),
                None,
                None,
                Some(0.7),
                Some(1.6),
            ];
            let around = boxed([0.0; 3], walls, Material::Concrete, Material::Concrete);
            let (_, map) = Room::and_map(&around, &View::of(&around));
            map.at([-aside, 80.0, 0.0], 0.4, |_| 1.0).unwrap().0
        };
        let parts = [0.0, 0.1, 0.2, 0.3, 0.4].map(part);
        for two in parts.windows(2) {
            let step = 10.0 * (two[1] / two[0]).log10();
            assert!(step.abs() < 2.0, "{parts:?}");
        }
    }

    /// At the open end of a passage what goes out by it is lost: late as it is,
    /// what still rings there went the other way.
    #[test]
    fn what_rings_late_sets_out_to_where_it_rings() {
        let walls = [Some(3.0), Some(3.0), None, Some(8.0), Some(3.0), Some(1.6)];
        let dead_end = Room::of(&boxed(
            [0.0; 3],
            walls,
            Material::Concrete,
            Material::Concrete,
        ));
        let hall = Room::of(&boxed(
            [0.0; 3],
            [
                Some(5.0),
                Some(5.0),
                Some(6.0),
                Some(6.0),
                Some(3.0),
                Some(1.6),
            ],
            Material::Concrete,
            Material::Concrete,
        ));
        let behind = |room: &Room| {
            let sets_out = |sign: f32| -> f32 {
                (WAYS.iter().zip(room.set_out_late()))
                    .map(|(way, share)| share * (sign * way[1]).max(0.0))
                    .sum()
            };
            sets_out(-1.0) / sets_out(1.0).max(1e-6)
        };
        assert!((0.8..1.25).contains(&behind(&hall)), "{}", behind(&hall));
        assert!(behind(&dead_end) > 1.4, "{}", behind(&dead_end));
    }
}
