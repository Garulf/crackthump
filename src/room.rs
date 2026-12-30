//! How a place rings: sound sent round the surfaces the rays found, again and
//! again, until it is spent or out in the open.

use crate::acoustics::{
    DIRECTIONS, Hit, REACH, Surroundings, Vec3, along, direction, dot, length, sub, unit,
};
use crate::air;
use crate::rng::Rng;

/// Rays are sent out in even handfuls, the more the sooner they get lost.
const HANDFUL: usize = 768;
const MOST_HANDFULS: usize = 60;
const ENOUGH_BOUNCES: usize = 100_000;
const MOST_BOUNCES: usize = 200;
/// Energy left when a ray is given up, of what it set out with.
const SPENT: f32 = 1e-3;

/// The first of what comes back is kept bin by bin, for a low hall and a
/// street are nothing like an even decay yet; what comes after rings.
pub const BINS: usize = 8;
/// How long each bin is, s.
pub const BIN: f32 = 0.012;
pub const RINGS_AFTER: f32 = BINS as f32 * BIN;

/// The ways a sound can set out: a direction's squared parts along them add
/// up to 1.
pub const AXES: [Vec3; 6] = [
    [1.0, 0.0, 0.0],
    [-1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, -1.0, 0.0],
    [0.0, 0.0, 1.0],
    [0.0, 0.0, -1.0],
];

/// So much of a way of length 1 goes up or down at most when it is nearly level.
const LEVEL: f32 = 0.15;

/// How much sound goes nearly level, by the way: the parts of its energy along x,
/// along both and along y, that is alike to both ends of a line and whichever way
/// the axes are turned. A `way` gets `way * self * way`, 1 of sound that goes all
/// ways alike.
#[derive(Clone, Copy, Debug, Default)]
pub struct Level([f32; 3]);

impl Level {
    const EVEN: Self = Self([1.0, 0.0, 1.0]);

    fn add(&mut self, [x, y, _]: Vec3, energy: f32) {
        for (sum, part) in self.0.iter_mut().zip([x * x, x * y, y * y]) {
            *sum += part * energy;
        }
    }

    /// Of `whole` that goes any way.
    fn of(self, whole: f32) -> Self {
        if whole > 0.0 {
            // Half of what goes level is along each axis.
            Self(self.0.map(|part| 2.0 * part / (LEVEL * whole)))
        } else {
            Self::EVEN
        }
    }

    fn along(&self, [x, y, _]: Vec3) -> f32 {
        let [xx, xy, yy] = self.0;
        x * x * xx + 2.0 * x * y * xy + y * y * yy
    }
}

/// How much of `way` is along each of [`AXES`].
fn shares(way: Vec3) -> [f32; 6] {
    AXES.map(|axis| dot(axis, way).max(0.0).powi(2))
}

fn in_parts(energy: [f32; 6]) -> [f32; 6] {
    let whole: f32 = energy.iter().sum();
    energy.map(|part| part / whole.max(f32::MIN_POSITIVE))
}

/// The place as a reverberant space.
#[derive(Clone, Copy, Debug)]
pub struct Room {
    /// Share of the directions that lead out.
    pub open: f32,
    /// Between two bounces, m.
    pub mean_path: f32,
    /// What comes back after two bounces and more in each [`BIN`] from the
    /// shot on, per band of [`air::BANDS_HZ`], against the energy of the
    /// sound itself at 1 m.
    pub early: [[f32; 3]; BINS],
    /// Which way the sound of each bin set out: the shares that went along
    /// each of [`AXES`].
    pub set_out: [[f32; 6]; BINS],
    /// Which way it goes when it is heard, likewise, and at the end what comes
    /// after [`RINGS_AFTER`].
    pub comes: [[f32; 6]; BINS + 1],
    /// What of it goes nearly level when it is heard, before and after
    /// [`RINGS_AFTER`]. In a flat place that meets the fewest surfaces, and it is
    /// what gets out by a door to someone far off.
    pub level: [Level; 2],
    /// The energy of all that comes after [`RINGS_AFTER`].
    pub ringing: [f32; 3],
    /// How long after that it comes on average, s.
    pub lateness: [f32; 3],
}

/// Where the sound of a shot beside the listener has got to by [`KNOTS`]. A
/// shot far off in the same place gets to them by the same ways, taken the
/// other way round: so it tells how thin its sound is by then.
pub struct Spread([Vec<Bit>; KNOTS.len()]);

/// Seconds after the shot.
pub const KNOTS: [f32; 8] = [0.03, 0.06, 0.1, 0.16, 0.25, 0.4, 0.6, 0.9];

/// A ray's share of the sound: where it is, level, from the listener, and which
/// way it goes there.
struct Bit {
    at: [f32; 2],
    way: Vec3,
    energy: f32,
    /// Whether it has met walls enough to count in [`Room::early`].
    rings: bool,
}

impl Spread {
    /// How strongly the place rings for the listener `after` seconds after a
    /// shot `there`, against one beside them that sounded alike all round:
    /// energy. `lean` tells the pressure it sets out with each way. Nearer the
    /// few rays tell less: how sure it is comes with it, from 0 to 1.
    pub fn at(&self, there: Vec3, after: f32, lean: impl Fn(Vec3) -> f32) -> Option<(f32, f32)> {
        const NEAREST: f32 = 1.0;
        const SURE: f32 = 3.0;
        const WITHIN: f32 = 2.0;
        let far = there[0].hypot(there[1]);
        if far < NEAREST {
            return None;
        }
        let sure = ((far - NEAREST) / (SURE - NEAREST)).min(1.0);
        let part = |knot: usize| self.part(knot, there, (0.25 * far).max(WITHIN), &lean);
        let next = KNOTS.partition_point(|t| *t < after);
        if next == 0 || next == KNOTS.len() {
            return Some((part(next.min(KNOTS.len() - 1)), sure));
        }
        let between = (after - KNOTS[next - 1]) / (KNOTS[next] - KNOTS[next - 1]);
        let (before, then) = (part(next - 1), part(next));
        Some((before + between * (then - before), sure))
    }

    /// Which length of a line, `long` metres on from `start`, a place rings of for
    /// the listener by each knot, against by a shot beside them: a sound that is
    /// `slowness` seconds a metre later the further on, and sets out each way with
    /// the energy that `lean` tells. `None` where no ray came by the listener.
    pub fn along_a_line(
        &self,
        start: Vec3,
        way: Vec3,
        long: f32,
        slowness: f32,
        lean: impl Fn(Vec3) -> f32,
    ) -> [Option<f32>; KNOTS.len()] {
        /// The strip looked at is this wide to both sides, as is the ring round
        /// the listener, m.
        const WITHIN: f32 = 4.0;
        let level = way[0].hypot(way[1]).max(0.1);
        let mut line = [0.0f32; KNOTS.len()];
        for (k, bits) in self.0.iter().enumerate() {
            let before = if k == 0 { 0.0 } else { KNOTS[k - 1] };
            let next = KNOTS.get(k + 1).copied().unwrap_or(f32::INFINITY);
            for bit in bits {
                let (x, y) = (bit.at[0] - start[0], bit.at[1] - start[1]);
                let on = (x * way[0] + y * way[1]) / (level * level);
                let off = (x * way[1] - y * way[0]) / level;
                if off.abs() > WITHIN || !(0.0..long).contains(&on) {
                    continue;
                }
                let energy = bit.energy * lean(bit.way.map(|x| -x));
                for (line, knot) in line.iter_mut().zip(KNOTS).skip(k) {
                    let when = knot - on * slowness;
                    if when >= next {
                        break;
                    }
                    let near = if when > KNOTS[k] {
                        (next - when) / (next - KNOTS[k])
                    } else {
                        ((when - before) / (KNOTS[k] - before)).max(0.0)
                    };
                    *line += energy * near.min(1.0);
                }
            }
        }
        std::array::from_fn(|k| {
            let here: f32 = (self.0[k].iter())
                .filter(|bit| bit.at[0].hypot(bit.at[1]) < WITHIN)
                .map(|bit| bit.energy)
                .sum();
            let round = std::f32::consts::PI * WITHIN * WITHIN;
            (here > 0.0).then(|| line[k] / (2.0 * WITHIN) / level * round / here)
        })
    }

    fn part(&self, knot: usize, there: Vec3, within: f32, lean: impl Fn(Vec3) -> f32) -> f32 {
        /// So much gets everywhere, whatever the rays did not see.
        const LEAST: f32 = 0.02;
        // The nearer the more, so that no ray comes in or goes at once.
        let near = |bit: &Bit, x: f32, y: f32| {
            let off = (bit.at[0] - x).powi(2) + (bit.at[1] - y).powi(2);
            (1.0 - off / (2.0 * within * within)).max(0.0)
        };
        // Of all of it, and of what rings.
        let (mut here, mut far) = ([0.0; 2], [0.0; 2]);
        for bit in &self.0[knot] {
            let count = |sums: &mut [f32; 2], energy: f32| {
                sums[0] += energy;
                sums[1] += if bit.rings { energy } else { 0.0 };
            };
            count(&mut here, near(bit, 0.0, 0.0) * bit.energy);
            let part = near(bit, there[0], there[1]);
            if part > 0.0 {
                let lean = lean(bit.way.map(|x| -x)).powi(2);
                count(&mut far, part * bit.energy * lean);
            }
        }
        if here[0] <= 0.0 {
            return 1.0;
        }
        // What has not met a wall yet, dense as it is by the gun, makes nothing
        // ring more.
        let rings = if here[1] > 0.0 { far[1] / here[1] } else { 1.0 };
        (far[0] / here[0]).min(rings.max(1.0)).max(LEAST)
    }

    /// Notes where a ray is at each knot on its way from one wall to the next.
    fn note(&mut self, ray: &Ray, distance: f32, rings: bool) {
        for (bits, knot) in self.0.iter_mut().zip(KNOTS) {
            let on = knot * air::SOUND_SPEED as f32 - ray.flown;
            if (0.0..distance).contains(&on) {
                let [x, y, _] = along(ray.at, ray.way, on);
                let energy = ray.energy[1];
                bits.push(Bit {
                    at: [x, y],
                    way: ray.way,
                    energy,
                    rings,
                });
            }
        }
    }
}

impl Room {
    /// How much of what is heard `after` a shot goes `way`, against as much going
    /// all ways alike: energy.
    pub fn goes(&self, way: Vec3, after: f32) -> f32 {
        let is_late = after >= RINGS_AFTER;
        self.level[usize::from(is_late)].along(way) + way[2] * way[2]
    }

    pub const OPEN: Self = Self {
        open: 1.0,
        mean_path: 40.0,
        early: [[0.0; 3]; BINS],
        set_out: [[1.0 / 6.0; 6]; BINS],
        comes: [[1.0 / 6.0; 6]; BINS + 1],
        level: [Level::EVEN; 2],
        ringing: [0.0; 3],
        lateness: [0.05; 3],
    };

    /// The energy that comes back per second `after` a shot, in the middle band.
    pub fn strength(&self, after: f32) -> f32 {
        match self.early.get((after / BIN) as usize) {
            Some(bin) => bin[1] / BIN,
            None => {
                let lateness = self.lateness[1];
                self.ringing[1] / lateness * (-(after - RINGS_AFTER) / lateness).exp()
            }
        }
    }

    pub fn of(around: &Surroundings) -> Self {
        Self::and_spread(around, &View::of(around)).0
    }

    pub fn and_spread(around: &Surroundings, view: &View) -> (Self, Spread) {
        /// Rays enough to tell where the sound is.
        const FOLLOWED: usize = 10 * HANDFUL;
        let mut spread = Spread(Default::default());
        if view.planes.is_empty() {
            return (Self::OPEN, spread);
        }
        let nearest = around.hits().map(|h| h.distance).fold(f32::MAX, f32::min);
        let mut heard = Heard::new(nearest.clamp(0.3, 1.5));
        let mut rng = Rng::new(1);
        // Up between walls without end a ray would spend all the bounces of many.
        let unroofed = view.is_endless_above();
        let longest = if unroofed {
            KNOTS[KNOTS.len() - 1] * air::SOUND_SPEED as f32
        } else {
            f32::INFINITY
        };
        // What is noted is gone through for every shot.
        let noted_most = if unroofed { 2 * HANDFUL } else { FOLLOWED };
        let (mut rays, mut bounces) = (0, 0);
        while bounces < ENOUGH_BOUNCES && rays < MOST_HANDFULS * HANDFUL {
            // From here on each batch sets out from other points and other ways: the
            // same few narrow ways would find the listener each time, or never.
            let alike = if unroofed { 0 } else { FOLLOWED };
            let batch = rays.saturating_sub(alike) / HANDFUL;
            for ray in 0..HANDFUL {
                let from = view.beside(ray + batch);
                let way = evenly(ray, batch, &mut rng);
                let noted = (rays < noted_most).then_some(&mut spread);
                bounces += follow(view, from, way, &mut heard, noted, &mut rng, longest);
            }
            rays += HANDFUL;
        }
        let share = |energy: f32| 4.0 * std::f32::consts::PI * energy / rays as f32;
        let room = Self {
            open: 1.0 - around.even_hits().count() as f32 / DIRECTIONS as f32,
            mean_path: if heard.bounces_per_m > 0.0 {
                rays as f32 / heard.bounces_per_m
            } else {
                Self::OPEN.mean_path
            },
            early: heard.early.map(|bin| bin.map(share)),
            set_out: heard.set_out.map(in_parts),
            comes: heard.comes.map(in_parts),
            level: heard.level.map(|(level, whole)| level.of(whole)),
            ringing: heard.late.map(share),
            lateness: std::array::from_fn(|b| {
                if heard.late[b] > 0.0 {
                    heard.moment[b] / heard.late[b]
                } else {
                    Self::OPEN.lateness[b]
                }
            }),
        };
        (room, spread)
    }
}

/// Everything found to lie in one plane, seen from the middle at the origin.
pub struct Plane {
    pub normal: Vec3,
    pub offset: f32,
    /// What it sends back of each band's energy, and which part of that not as
    /// a mirror would.
    pub kept: [f32; 3],
    pub scatter: f32,
}

impl Plane {
    /// What it sends back as a mirror would, energy.
    pub fn mirrored(&self) -> [f32; 3] {
        self.kept.map(|kept| kept * (1.0 - self.scatter))
    }

    fn distance_towards(&self, way: Vec3) -> f32 {
        let leaning = dot(way, self.normal);
        if leaning < 0.0 {
            self.offset / leaning
        } else {
            f32::INFINITY
        }
    }
}

/// The surroundings as the rays saw them.
pub struct View {
    /// Where the rays set out from.
    pub middle: Vec3,
    pub planes: Vec<Plane>,
    /// Which way each ray went, and which of the planes it met.
    rays: Vec<(Vec3, Option<usize>)>,
    /// For each of [`PATCHES`] by [`PATCHES`] small parts of all directions, bit
    /// by bit the planes that reach there.
    sky: Vec<u128>,
}

const PATCHES: usize = 32;

/// All directions laid out as a square: a sphere pressed onto an octahedron
/// and unfolded.
fn patch(way: Vec3) -> usize {
    let size = way[0].abs() + way[1].abs() + way[2].abs();
    let (x, y) = (way[0] / size, way[1] / size);
    let (x, y) = if way[2] < 0.0 {
        ((1.0 - y.abs()).copysign(x), (1.0 - x.abs()).copysign(y))
    } else {
        (x, y)
    };
    let place = |x: f32| ((0.5 * (x + 1.0) * PATCHES as f32) as usize).min(PATCHES - 1);
    place(y) * PATCHES + place(x)
}

fn middle_of(patch: usize) -> Vec3 {
    let place = |i: usize| 2.0 * (i as f32 + 0.5) / PATCHES as f32 - 1.0;
    let (x, y) = (place(patch % PATCHES), place(patch / PATCHES));
    let z = 1.0 - x.abs() - y.abs();
    unit(if z < 0.0 {
        [(1.0 - y.abs()).copysign(x), (1.0 - x.abs()).copysign(y), z]
    } else {
        [x, y, z]
    })
}

impl View {
    /// Whether the walls go up forever, with neither a roof nor a gap in them.
    fn is_endless_above(&self) -> bool {
        self.planes.iter().enumerate().all(|(at, plane)| {
            plane.normal[2] >= -0.1 && self.sky.iter().all(|reach| reach & (1 << at) != 0)
        })
    }

    /// The planes that are smooth enough to be a mirror, by their numbers.
    pub fn mirrors(&self) -> impl Iterator<Item = (usize, &Plane)> {
        /// Rougher than this is none.
        const ROUGH: f32 = 0.7;
        (self.planes.iter().enumerate()).filter(|(_, plane)| plane.scatter <= ROUGH)
    }

    pub fn of(around: &Surroundings) -> Self {
        let middle = around.middle().unwrap_or_default();
        let mut planes = vec![];
        let rays: Vec<_> = around
            .hits
            .iter()
            .enumerate()
            .map(|(i, hit)| match hit {
                Some(hit) => {
                    let point = sub(hit.point, middle);
                    (unit(point), Some(sort_in(&mut planes, hit, point)))
                }
                None => (direction(i), None),
            })
            .collect();
        // A ray that met a plane tells that it is there, one that went through
        // it to something behind that it is not; between them the nearer is
        // right. Between the walls of a closed room none tells of a gap.
        let mut sky = vec![0; PATCHES * PATCHES];
        for (i, plane) in planes.iter().enumerate() {
            let told: Vec<(Vec3, bool)> = (rays.iter().zip(&around.hits))
                .filter_map(|((way, met), hit)| {
                    let there = *met == Some(i);
                    let seen = hit.map_or(REACH, |h| h.distance);
                    (there || plane.distance_towards(*way) < seen).then_some((*way, there))
                })
                .collect();
            for (j, reaching) in sky.iter_mut().enumerate() {
                let way = middle_of(j);
                let nearest = (told.iter()).max_by(|a, b| dot(a.0, way).total_cmp(&dot(b.0, way)));
                *reaching |= u128::from(nearest.is_some_and(|n| n.1)) << i;
            }
        }
        Self {
            middle,
            planes,
            rays,
            sky,
        }
    }

    /// A place for a gun, level with the listener and a few metres off.
    /// Straight above or below, every flutter between floor and ceiling would
    /// come right back.
    fn beside(&self, index: usize) -> Vec3 {
        const FARTHEST: f32 = 1.7;
        const OF_THE_WAY: f32 = 0.6;
        let (ray, met) = self.rays[DIRECTIONS + index % (self.rays.len() - DIRECTIONS)];
        let room = met.map_or(FARTHEST, |plane| {
            OF_THE_WAY * self.planes[plane].distance_towards(ray)
        });
        along([0.0; 3], ray, room.clamp(0.0, FARTHEST))
    }

    /// What a ray meets next and how far off.
    fn next(&self, at: Vec3, way: Vec3) -> Option<(f32, &Plane)> {
        let mut found: Option<(f32, &Plane)> = None;
        for (i, plane) in self.planes.iter().enumerate() {
            let closing = -dot(way, plane.normal);
            let distance = (dot(at, plane.normal) - plane.offset) / closing;
            if closing > 1e-4
                && distance > 1e-3
                && found.is_none_or(|(nearest, _)| distance < nearest)
                && self.reaches(i, along(at, way, distance))
            {
                found = Some((distance, plane));
            }
        }
        found
    }

    /// Whether something else stands before the point of a mirror that is seen
    /// at `point` from `from`, both seen from the middle.
    pub fn hides(&self, mirror: usize, from: Vec3, point: Vec3) -> bool {
        /// What is as good as at the mirror hides nothing.
        const BEFORE: f32 = 0.95;
        let way = sub(point, from);
        (self.planes.iter().enumerate()).any(|(i, plane)| {
            let closing = -dot(way, plane.normal);
            let part = (dot(from, plane.normal) - plane.offset) / closing;
            i != mirror
                && closing > 1e-4
                && (1e-3..BEFORE).contains(&part)
                && self.reaches(i, along(from, way, part))
        })
    }

    /// Whether a plane reaches `point`, seen from the middle.
    pub fn reaches(&self, plane: usize, point: Vec3) -> bool {
        self.sky[patch(unit(point))] & (1 << plane) != 0
    }
}

/// The plane a ray's hit lies in, a new one if none is there yet.
fn sort_in(planes: &mut Vec<Plane>, hit: &Hit, point: Vec3) -> usize {
    const SAME_WAY: f32 = 0.98;
    let offset = dot(hit.normal, point);
    let same = |p: &Plane| {
        dot(p.normal, hit.normal) > SAME_WAY
            && (p.offset - offset).abs() < 0.4 + 0.02 * hit.distance
    };
    planes.iter().position(same).unwrap_or_else(|| {
        let surface = hit.material.surface();
        planes.push(Plane {
            normal: hit.normal,
            offset,
            kept: surface.kept(),
            scatter: surface.scatter,
        });
        planes.len() - 1
    })
}

/// What passes through a ball around the listener.
struct Heard {
    radius: f32,
    volume: f32,
    lost_per_m: [f32; 3],
    early: [[f32; 3]; BINS],
    /// The energy over all bands by the way it set out.
    set_out: [[f32; 6]; BINS],
    /// The same by the way it goes there, and at the end of all that is late.
    comes: [[f32; 6]; BINS + 1],
    /// What was going nearly level and all of it, before and after
    /// [`RINGS_AFTER`].
    level: [(Level, f32); 2],
    late: [f32; 3],
    /// The late energy times how long after [`RINGS_AFTER`] it came.
    moment: [f32; 3],
    /// Summed over the rays.
    bounces_per_m: f32,
}

impl Heard {
    fn new(radius: f32) -> Self {
        Self {
            radius,
            volume: 4.0 / 3.0 * std::f32::consts::PI * radius.powi(3),
            lost_per_m: air::BANDS_HZ.map(|f| air::absorption_db_per_m(f) as f32 / 4.343),
            early: [[0.0; 3]; BINS],
            set_out: [[0.0; 6]; BINS],
            comes: [[0.0; 6]; BINS + 1],
            level: Default::default(),
            late: [0.0; 3],
            moment: [0.0; 3],
            bounces_per_m: 0.0,
        }
    }

    fn pass(&mut self, ray: &Ray, distance: f32) {
        let Ray { at, way, .. } = *ray;
        let nearest = -dot(at, way);
        let past = length(along(at, way, nearest));
        if past >= self.radius {
            return;
        }
        let half = (self.radius * self.radius - past * past).sqrt();
        let chord = (nearest + half).min(distance) - (nearest - half).max(0.0);
        if chord <= 0.0 {
            return;
        }
        let goes = way;
        let way = ray.flown + nearest.max(0.0);
        let when = way / air::SOUND_SPEED as f32;
        let bin = (when / BIN) as usize;
        let goes_by = shares(goes);
        for (b, e) in ray.energy.into_iter().enumerate() {
            let came = e * (-self.lost_per_m[b] * way).exp() * chord / self.volume;
            let (level, whole) = &mut self.level[usize::from(bin >= BINS)];
            *whole += came;
            if goes[2].abs() < LEVEL {
                level.add(goes, came);
            }
            for (sum, share) in self.comes[bin.min(BINS)].iter_mut().zip(goes_by) {
                *sum += share * came;
            }
            if bin < BINS {
                self.early[bin][b] += came;
                for (sum, share) in self.set_out[bin].iter_mut().zip(ray.set_out) {
                    *sum += share * came;
                }
            } else {
                self.late[b] += came;
                self.moment[b] += came * (when - RINGS_AFTER);
            }
        }
    }
}

struct Ray {
    set_out: [f32; 6],
    at: Vec3,
    way: Vec3,
    flown: f32,
    energy: [f32; 3],
}

/// Sends a ray out and says how many surfaces it met.
fn follow(
    view: &View,
    at: Vec3,
    way: Vec3,
    heard: &mut Heard,
    mut spread: Option<&mut Spread>,
    rng: &mut Rng,
    longest: f32,
) -> usize {
    const FARTHEST: f32 = 1e4;
    let mut ray = Ray {
        set_out: shares(way),
        at,
        way,
        flown: 0.0,
        energy: [1.0; 3],
    };
    let mut bounces = 0;
    while bounces < MOST_BOUNCES && ray.flown < longest {
        let next = view.next(ray.at, ray.way);
        let distance = next.map_or(FARTHEST, |(d, _)| d);
        if bounces >= 2 {
            heard.pass(&ray, distance);
        }
        if let Some(spread) = &mut spread {
            spread.note(&ray, distance, bounces >= 2);
        }
        let Some((_, plane)) = next else { break };
        ray.flown += distance;
        bounces += 1;
        for (e, kept) in ray.energy.iter_mut().zip(plane.kept) {
            *e *= kept;
        }
        if ray.energy.iter().all(|e| *e < SPENT) {
            break;
        }
        ray.at = along(ray.at, ray.way, distance);
        ray.way = if rng.unit() < plane.scatter {
            unit(along(anywhere(rng), plane.normal, 1.0))
        } else {
            along(ray.way, plane.normal, -2.0 * dot(ray.way, plane.normal))
        };
    }
    if ray.flown > 0.0 {
        heard.bounces_per_m += bounces as f32 / ray.flown;
    }
    bounces
}

fn evenly(ray: usize, batch: usize, rng: &mut Rng) -> Vec3 {
    let z = 1.0 - 2.0 * (ray as f32 + rng.unit()) / HANDFUL as f32;
    round(z, (ray + batch) as f32 * 2.399_963_2)
}

/// Any direction, all as likely.
pub fn anywhere(rng: &mut Rng) -> Vec3 {
    let z = rng.signed();
    round(z, std::f32::consts::TAU * rng.unit())
}

fn round(z: f32, turn: f32) -> Vec3 {
    let flat = (1.0 - z * z).max(0.0).sqrt();
    [flat * turn.cos(), flat * turn.sin(), z]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acoustics::{Material, boxed};

    fn whole(room: &Room) -> f32 {
        room.ringing[0] + room.early.iter().map(|e| e[0]).sum::<f32>()
    }

    fn hall(walls: [Option<f32>; 6], material: Material) -> Room {
        Room::of(&boxed([5.0, -3.0, 40.0], walls, material, material))
    }

    /// 8 by 6 by 3 m of concrete: a mean free path of 4 * 144 / 180 = 3.2 m,
    /// and by Sabine and Eyring a reverberant energy of 16 pi / (180 * a) of
    /// which the first two bounces, heard on their own, are (1 - a)^2. Smooth
    /// walls don't mix the sound as evenly as those two assume.
    #[test]
    fn a_box_rings_as_its_size_and_walls_say() {
        let room = hall([4.0, 4.0, 3.0, 3.0, 1.5, 1.5].map(Some), Material::Concrete);
        assert!((room.mean_path / 3.2 - 1.0).abs() < 0.15, "{room:?}");
        let lost = 1.0 - Material::Concrete.surface().kept()[1];
        let expected = 16.0 * std::f32::consts::PI / (180.0 * lost) * (1.0 - lost).powi(2);
        let rings = whole(&room);
        assert!((rings / expected - 1.0).abs() < 0.35, "{room:?} {expected}");
        assert!(
            room.open == 0.0 && room.lateness[2] < room.lateness[0],
            "{room:?}"
        );
    }

    /// Between smooth walls what goes level misses the floor and the ceiling.
    #[test]
    fn under_a_low_ceiling_the_last_to_ring_goes_level() {
        let level = |half: f32| {
            let walls = [9.0, 9.0, 9.0, 9.0, half, half].map(Some);
            let room = hall(walls, Material::Concrete);
            let along = |x: f32, y: f32| room.goes([x, y, 0.0], 1.0);
            assert_eq!(room.goes([0.0, 0.0, 1.0], 1.0), 1.0);
            0.25 * (along(1.0, 0.0) + along(-1.0, 0.0) + along(0.0, 1.0) + along(0.0, -1.0))
        };
        let (low, high) = (level(1.5), level(9.0));
        assert!(low > 1.3 * high, "{low} {high}");
        assert!((0.7..1.4).contains(&high), "{high}");
    }

    /// As long as two of its sides are alike, no way along them is another.
    #[test]
    fn a_square_place_sends_as_much_out_by_each_side() {
        let walls = [6.0, 6.0, 6.0, 6.0, 1.5, 1.5].map(Some);
        let room = hall(walls, Material::Concrete);
        for after in [0.02, 0.065, 1.0] {
            let goes = |turn: f32| room.goes([turn.cos(), turn.sin(), 0.0], after);
            let ways = [0.0, 0.8, 1.6, 2.4, 3.2, 4.7].map(goes);
            let most = ways.iter().copied().fold(0.0, f32::max);
            let least = ways.iter().copied().fold(f32::MAX, f32::min);
            assert!(least > 0.7 && most < 1.6 * least, "{after} {ways:?}");
        }
    }

    #[test]
    fn a_field_has_no_reverberation_to_speak_of() {
        let room = hall([None, None, None, None, None, Some(1.6)], Material::Grass);
        assert_eq!(whole(&room), 0.0);
    }

    /// Many rays through the same room bring back 0.22 of the energy, and that
    /// 0.83 as late.
    #[test]
    fn opening_a_wall_lets_the_sound_out() {
        let walls = [4.0, 4.0, 3.0, 3.0, 1.5, 1.5].map(Some);
        let shut = hall(walls, Material::Concrete);
        let mut walls = walls;
        walls[0] = None;
        let open = hall(walls, Material::Concrete);
        let energy = open.ringing[0] / shut.ringing[0];
        let lateness = open.lateness[0] / shut.lateness[0];
        assert!((0.18..0.27).contains(&energy), "{energy}");
        assert!((0.78..0.9).contains(&lateness), "{lateness}");
    }

    /// Beside the end of a long wall there is nothing to throw anything back,
    /// however near the wall that the rays saw is.
    #[test]
    fn a_wall_that_ends_does_not_ring_past_its_end() {
        let ringing = |end: f32| {
            let mut around = boxed(
                [0.0; 3],
                [Some(8.0), Some(8.0), None, None, None, Some(1.6)],
                Material::Brick,
                Material::Asphalt,
            );
            for (i, hit) in around.hits.iter_mut().enumerate() {
                let is_wall = |h: &Hit| h.normal[2] == 0.0;
                if hit.is_some_and(|h| is_wall(&h) && h.point[1] > end) {
                    let down = direction(i)[2];
                    *hit = (down < -0.01).then(|| Hit {
                        distance: 1.6 / -down,
                        point: direction(i).map(|x| x * 1.6 / -down),
                        normal: [0.0, 0.0, 1.0],
                        material: Material::Asphalt,
                    });
                }
            }
            whole(&Room::of(&around))
        };
        let (between, past) = (ringing(1e3), ringing(-6.0));
        assert!(past < 0.12 * between, "{past} {between}");
    }
}
