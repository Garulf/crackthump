//! What stands around the listener and between them and the gun, as traced
//! rays tell it: materials, the size and deadness of the place, and what a
//! wall in the way leaves of the sound.

use crate::air;
use crate::fresnel::{Edge, in_common, through as through_a_frame};

pub type Vec3 = [f32; 3];

pub fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn along(a: Vec3, direction: Vec3, by: f32) -> Vec3 {
    [
        a[0] + direction[0] * by,
        a[1] + direction[1] * by,
        a[2] + direction[2] * by,
    ]
}

pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn length(a: Vec3) -> f32 {
    dot(a, a).sqrt()
}

/// `a` at length 1; straight up when it has none, or none that can be told.
pub fn unit(a: Vec3) -> Vec3 {
    let l = length(a);
    if (1e-6..f32::INFINITY).contains(&l) {
        a.map(|x| x / l)
    } else {
        [0.0, 0.0, 1.0]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Material {
    Concrete,
    Asphalt,
    Brick,
    Stone,
    Metal,
    Glass,
    Wood,
    Plaster,
    Fabric,
    Soil,
    Grass,
    Sand,
    Gravel,
    Foliage,
    Water,
}

/// How a material takes sound.
#[derive(Clone, Copy, Debug)]
pub struct Surface {
    /// Share of the energy that doesn't come back, per band of
    /// [`air::BANDS_HZ`] (tables of ISO 354 measurements; the ground ones
    /// from the Delany-Bazley flow resistivities).
    pub absorption: [f32; 3],
    /// Share of what comes back that goes everywhere rather than mirrored.
    pub scatter: f32,
    /// kg/m^3 of a wall built of it, for what gets through.
    pub density: f32,
}

impl Surface {
    /// Joints, fittings and clutter take this much more than the bare samples
    /// the tables were measured on.
    const FITTINGS: f32 = 0.04;

    /// Share of each band's energy that comes back.
    pub fn kept(&self) -> [f32; 3] {
        self.absorption.map(|a| 1.0 - (a + Self::FITTINGS).min(1.0))
    }
}

impl Material {
    pub fn surface(self) -> Surface {
        let (absorption, scatter, density) = match self {
            Self::Concrete => ([0.02, 0.03, 0.05], 0.15, 2300.0),
            Self::Asphalt => ([0.03, 0.05, 0.10], 0.15, 2200.0),
            Self::Brick => ([0.03, 0.05, 0.07], 0.25, 1800.0),
            Self::Stone => ([0.02, 0.04, 0.06], 0.40, 2500.0),
            Self::Metal => ([0.08, 0.05, 0.05], 0.20, 1500.0),
            Self::Glass => ([0.25, 0.08, 0.04], 0.05, 2500.0),
            Self::Wood => ([0.20, 0.10, 0.10], 0.25, 500.0),
            Self::Plaster => ([0.15, 0.06, 0.08], 0.15, 160.0),
            Self::Fabric => ([0.15, 0.55, 0.70], 0.50, 200.0),
            Self::Soil => ([0.15, 0.45, 0.65], 0.40, 1700.0),
            Self::Grass => ([0.20, 0.60, 0.75], 0.50, 1500.0),
            Self::Sand => ([0.25, 0.60, 0.75], 0.35, 1600.0),
            Self::Gravel => ([0.30, 0.70, 0.80], 0.60, 1700.0),
            Self::Foliage => ([0.45, 0.65, 0.85], 1.00, 20.0),
            Self::Water => ([0.01, 0.02, 0.03], 0.15, 1000.0),
        };
        Surface {
            absorption,
            scatter,
            density,
        }
    }
}

/// How many directions the surroundings are sampled in evenly, so that each
/// stands for the same share of them.
pub const DIRECTIONS: usize = 64;
/// How many more go level all round: in a wide, low place the far walls fill
/// too little of the view for the even ones to find.
pub const LEVEL: usize = 16;
pub const RAYS: usize = DIRECTIONS + LEVEL;
/// How far a ray looks, m. Echoes from beyond are lost in the distance.
pub const REACH: f32 = 300.0;

/// Evenly over the sphere (a Fibonacci spiral), interleaved so that any few
/// in a row look all ways.
pub fn direction(index: usize) -> Vec3 {
    if index >= DIRECTIONS {
        return level((index * 7) % LEVEL, 0.0);
    }
    let i = (index * 37) % DIRECTIONS;
    let z = 1.0 - (2.0 * i as f32 + 1.0) / DIRECTIONS as f32;
    let turn = i as f32 * 2.399_963_2;
    let flat = (1.0 - z * z).sqrt();
    [flat * turn.cos(), flat * turn.sin(), z]
}

#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub distance: f32,
    pub point: Vec3,
    /// Out of the surface, towards the listener.
    pub normal: Vec3,
    pub material: Material,
}

/// What each of [`direction`]'s rays met, `None` for the open.
#[derive(Clone, Debug)]
pub struct Surroundings {
    pub hits: [Option<Hit>; RAYS],
}

impl Surroundings {
    pub const OPEN: Self = Self { hits: [None; RAYS] };

    pub fn hits(&self) -> impl Iterator<Item = &Hit> {
        self.hits.iter().flatten()
    }

    /// How far it is clear to go `way`, by the ray that went most nearly there, m.
    pub fn clear(&self, way: Vec3) -> f32 {
        let nearest = (0..RAYS)
            .max_by(|a, b| dot(direction(*a), way).total_cmp(&dot(direction(*b), way)))
            .and_then(|i| self.hits[i]);
        nearest.map_or(REACH, |hit| hit.distance)
    }

    /// Those that stand for equal shares of all directions, each with its own.
    pub fn even_hits(&self) -> impl Iterator<Item = (Vec3, &Hit)> {
        let hits = self.hits[..DIRECTIONS].iter().enumerate();
        hits.filter_map(|(i, hit)| hit.as_ref().map(|hit| (direction(i), hit)))
    }

    /// Where the rays set out from, on average if the listener moved.
    pub fn middle(&self) -> Option<Vec3> {
        let count = self.hits().count() as f32;
        let sum = self
            .hits
            .iter()
            .enumerate()
            .filter_map(|(i, hit)| hit.map(|h| along(h.point, direction(i), -h.distance)))
            .fold([0.0; 3], |sum, from| along(sum, from, 1.0));
        (count > 0.0).then(|| sum.map(|x| x / count))
    }
}

/// What lies on the straight line from the gun to the listener.
#[derive(Clone, Copy, Debug)]
#[expect(
    clippy::large_enum_variant,
    reason = "a few a shot, copied where nothing may be allocated"
)]
pub enum Between {
    Nothing,
    /// Nothing, but something stands close beside: the edges next to the line of
    /// sight.
    Edges([Option<Vec3>; 4]),
    /// Nothing, but the gun is in another place, seen through a door or gate.
    Opening {
        /// Its middle, at the height of the line of sight.
        at: Vec3,
        /// How wide it is, m.
        wide: f32,
        /// How far below and above that it reaches, m, when its sill and its
        /// lintel are that near.
        tall: [Option<f32>; 2],
        /// As for a wall.
        shared: f32,
    },
    /// Nothing, but the listener has a door at their back: what they see by it is
    /// another place than the gun's.
    Behind {
        /// As of an opening.
        at: Vec3,
        wide: f32,
        tall: [Option<f32>; 2],
        /// Which way it leads, away from the gun.
        leads: Vec3,
    },
    Wall {
        /// The best way around.
        around: Option<Way>,
        /// The way round the other side.
        other: Option<Way>,
        /// The share of the gun's directions that lead to something the
        /// listener sees, by a room in between if need be: what of its sound
        /// gets to the room they are in.
        shared: f32,
        /// How thick, m, and of what.
        thickness: f32,
        material: Material,
    },
}

/// The gap that a way goes through at its second bend.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    /// Right by the edge that it bends round.
    pub bend: Vec3,
    /// The far edge, if that is near, and the lintel.
    pub beyond: Option<Vec3>,
    pub above: Option<Vec3>,
    /// Which way from the first bend and this one it is free: away from what the
    /// edge is of.
    pub opens: [Vec3; 2],
}

/// A way round what is between.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Way {
    /// Where it bends, right by an edge.
    pub bend: Vec3,
    /// Where it bends again, for a gun behind one door after the other.
    pub second: Option<Gap>,
    /// The far edge of the gap that it goes through, if that is narrow.
    pub beyond: Option<Vec3>,
    /// What the gap ends at across that: a window's sill and lintel.
    pub frame: [Option<Vec3>; 2],
}

impl Way {
    /// Round an edge with nothing else near.
    pub fn by(bend: Vec3) -> Self {
        Self {
            bend,
            second: None,
            beyond: None,
            frame: [None; 2],
        }
    }

    /// The last bend before the listener.
    pub fn last(&self) -> Vec3 {
        self.second.map_or(self.bend, |gap| gap.bend)
    }

    /// How long it is, m.
    pub fn long(&self, gun: Vec3, listener: Vec3) -> f32 {
        let between = length(sub(self.last(), self.bend));
        length(sub(self.bend, gun)) + between + length(sub(listener, self.last()))
    }
}

/// One of [`LEVEL`] level directions, `turned` by a part of the angle between
/// two.
pub fn level(index: usize, turned: f32) -> Vec3 {
    let turn = (index as f32 + turned) / LEVEL as f32 * std::f32::consts::TAU;
    [turn.cos(), turn.sin(), 0.0]
}

/// The index of the direction that is [`level`]`(index, 0.0)`.
pub fn level_ray(index: usize) -> usize {
    // 7 is its own inverse in sixteen.
    DIRECTIONS + (index * 7) % LEVEL
}

/// How far one sees all round, m, in this many level directions.
#[derive(Clone, Copy, Debug)]
pub struct Outlook<const WAYS: usize> {
    pub from: Vec3,
    /// By which part of the angle between two the first is off +x.
    pub turned: f32,
    pub clear: [f32; WAYS],
}

impl<const WAYS: usize> Outlook<WAYS> {
    /// The direction of `clear[index]`, or one between two.
    pub fn way(&self, index: f32) -> Vec3 {
        let turn = (index + self.turned) / WAYS as f32 * std::f32::consts::TAU;
        [turn.cos(), turn.sin(), 0.0]
    }
}

/// Where the views of a listener and a gun that don't see each other cross on
/// the shortest way.
pub fn meet<const OURS: usize, const THEIRS: usize>(
    listener: &Outlook<OURS>,
    gun: &Outlook<THEIRS>,
) -> Option<Vec3> {
    meet_where(listener, gun, |_| true)
}

/// [`meet`], of the crossings that are `there`.
pub fn meet_where<const OURS: usize, const THEIRS: usize>(
    listener: &Outlook<OURS>,
    gun: &Outlook<THEIRS>,
    there: impl Fn(&Vec3) -> bool,
) -> Option<Vec3> {
    let to = sub(gun.from, listener.from);
    let ways = listener.ways();
    let mut best: Option<(f32, Vec3)> = None;
    for (g, gun_clear) in gun.clear.iter().enumerate() {
        let theirs = gun.way(g as f32);
        for (&ours, clear) in ways.iter().zip(&listener.clear) {
            let Some((near, far)) = crossing(to, ours, theirs) else {
                continue;
            };
            if near <= 0.0 || far <= 0.0 || near >= *clear || far >= *gun_clear {
                continue;
            }
            if best.is_none_or(|(long, _)| near + far < long) {
                let mut point = along(listener.from, ours, near);
                point[2] += to[2] * near / (near + far);
                if there(&point) {
                    best = Some((near + far, point));
                }
            }
        }
    }
    best.map(|(_, point)| point)
}

/// For a gun that shines on nothing the listener sees: a place the listener
/// sees, and where the level directions from there enter the gun's view. Sound
/// of the gun gets there by those of them that nothing stands in.
pub struct Passage {
    pub from: Vec3,
    /// At most [`Self::TRIED`], evenly out of all there are.
    pub into: Vec<Vec3>,
    /// The share of all directions that go there.
    share: f32,
}

impl Passage {
    /// How many places are worth looking from: any few in a row lie all round
    /// the listener.
    pub const PLACES: usize = LEVEL;
    const TRIED: usize = 3;

    pub fn new<const THEIRS: usize>(
        index: usize,
        listener: &Outlook<LEVEL>,
        gun: &Outlook<THEIRS>,
    ) -> Self {
        const GOLDEN: f32 = 0.618_034;
        let way = (index * 7) % LEVEL;
        let half = 0.5 * listener.clear[way].max(0.0);
        let from = along(listener.from, listener.way(way as f32), half);
        let turned = (way as f32 * GOLDEN).fract();
        let ways = gun.ways();
        let all: Vec<Vec3> = (0..LEVEL)
            .filter_map(|i| gun.entered(from, level(i, turned), &ways))
            .collect();
        let tried = all.len().min(Self::TRIED);
        Self {
            from,
            into: (0..tried)
                .map(|i| all[(2 * i + 1) * all.len() / (2 * tried)])
                .collect(),
            share: all.len() as f32 / LEVEL as f32,
        }
    }

    /// The share of the place's directions that lead into the gun's view, when
    /// so many of [`Self::into`] are free.
    pub fn shared(&self, free: usize) -> f32 {
        self.share * free as f32 / self.into.len().max(1) as f32
    }
}

impl<const WAYS: usize> Outlook<WAYS> {
    fn ways(&self) -> [Vec3; WAYS] {
        std::array::from_fn(|i| self.way(i as f32))
    }

    /// Where the level way `ahead` from a point outside first enters this view.
    fn entered(&self, from: Vec3, ahead: Vec3, ways: &[Vec3; WAYS]) -> Option<Vec3> {
        let to = sub(self.from, from);
        self.clear
            .iter()
            .zip(ways)
            .filter_map(|(clear, &way)| {
                let (near, far) = crossing(to, ahead, way)?;
                (near > 0.0 && far > 0.0 && far < *clear).then_some((near, far))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(near, far)| {
                let mut point = along(from, ahead, near);
                point[2] += to[2] * near / (near + far);
                point
            })
    }
}

/// How far along `ours` from here and along `theirs` from `to` the two level
/// ways cross.
fn crossing(to: Vec3, ours: Vec3, theirs: Vec3) -> Option<(f32, f32)> {
    const PARALLEL: f32 = 1e-3;
    let turn = ours[1] * theirs[0] - ours[0] * theirs[1];
    (turn.abs() >= PARALLEL).then(|| {
        (
            (to[1] * theirs[0] - to[0] * theirs[1]) / turn,
            (ours[0] * to[1] - ours[1] * to[0]) / turn,
        )
    })
}

/// Pressure at the listener from a sound of 1 at a metre that bends round an
/// edge.
pub fn diffraction(gun: Vec3, edge: Vec3, listener: Vec3) -> [f32; 3] {
    round(gun, &Way::by(edge), listener)
}

/// The same by a way that other edges may be near: the listener is on the free
/// side of those.
pub(crate) fn round(gun: Vec3, way: &Way, listener: Vec3) -> [f32; 3] {
    let Some(gap) = way.second else {
        return round_one(gun, way, true, listener);
    };
    let straight = length(sub(listener, gun));
    let (first, last) = (way.bend, gap.bend);
    let second = Way {
        beyond: gap.beyond,
        frame: [None, gap.above],
        ..Way::by(last)
    };
    let alone = Way {
        second: None,
        ..*way
    };
    // As people walk on one of the two may come to be out of the way.
    let hides = |from: Vec3, bend: Vec3, to: Vec3, opens: Vec3| {
        let [before, after] = [unit(sub(bend, from)), unit(sub(to, bend))];
        // Not counting how far that lies ahead.
        let ahead = unit(along(before, after, 1.0));
        let turn = sub(after, before);
        dot(turn, along(opens, ahead, -dot(opens, ahead))) <= 0.0
    };
    let [is_first_shut, is_last_shut] = [
        hides(gun, first, last, gap.opens[0]),
        hides(first, last, listener, gap.opens[1]),
    ];
    let a = round_one(gun, &alone, is_first_shut, last);
    let b = round_one(first, &second, is_last_shut, listener);
    let hides = [is_first_shut, is_last_shut];
    let both = one_after_the_other(gun, [first, last], gap.opens, hides, listener);
    let far = [length(sub(last, gun)), length(sub(listener, first))];
    // Each has got weaker with its own distance: together they do so once.
    let once = far[0] * far[1] / straight.max(1e-3);
    std::array::from_fn(|i| a[i] * b[i] * both[i] * once)
}

/// [`round`], by the way round and the way round another side. What passes by the
/// corner between the two is in both, and is taken out of them once: mostly of the
/// longer one, of either as much when they are as long.
pub(crate) fn round_both(
    gun: Vec3,
    [around, other]: [Option<&Way>; 2],
    listener: Vec3,
) -> [Option<[f32; 3]>; 2] {
    let parts = [around, other].map(|way| way.map(|way| round(gun, way, listener)));
    let (Some(ways), [Some(first), Some(second)]) = (around.zip(other), parts) else {
        return parts;
    };
    let straight = length(sub(listener, gun));
    let common = at_one_corner(gun, ways, listener);
    let detour = |way: &Way| (way.long(gun, listener) - straight).max(1e-4).powi(2);
    let (one, two) = (detour(ways.0), detour(ways.1));
    let without = |part: [f32; 3], gives: f32, by: [f32; 3]| {
        let given = common * gives / (one + two);
        std::array::from_fn(|b| part[b] * (1.0 - given * (straight * by[b]).min(1.0)))
    };
    [
        Some(without(first, one, second)),
        Some(without(second, two, first)),
    ]
}

/// How far two ways lead by the same corner: 1 for one over a wall and one round
/// its end, 0 for two round opposite ends or when the edge of one ends before the
/// corner.
fn at_one_corner(gun: Vec3, (a, b): (&Way, &Way), listener: Vec3) -> f32 {
    const NEAR: f32 = 0.05;
    let ahead = unit(sub(listener, gun));
    let off = |point: Vec3| {
        let to = sub(point, gun);
        along(to, ahead, -dot(to, ahead))
    };
    let reaches = |way: &Way, other: &Way| {
        let (from, to) = (off(way.bend), off(other.bend));
        let there = unit(to);
        let corner = dot(sub(to, from), there).max(NEAR);
        (way.beyond.into_iter())
            .chain(way.frame.into_iter().flatten())
            .map(|end| dot(sub(off(end), from), there))
            .map(|end| {
                let short = 1.0 - ((end / corner - 0.8) / 0.4).clamp(0.0, 1.0);
                1.0 - short * (end / NEAR - 1.0).clamp(0.0, 1.0)
            })
            .fold(1.0, f32::min)
    };
    let sideways = dot(unit(off(a.bend)), unit(off(b.bend)));
    (1.0 + sideways).clamp(0.0, 1.0) * reaches(a, b) * reaches(b, a)
}

/// By a way with a single bend, which `hides` the two from each other or is only
/// beside the way.
fn round_one(gun: Vec3, way: &Way, hides: bool, listener: Vec3) -> [f32; 3] {
    let straight = length(sub(listener, gun));
    let long = way.long(gun, listener);
    let beside = |edge, long| Edge::new(gun, edge, listener, long, false);
    let [below, above] = way.frame.map(|edge| Some(beside(edge?, long)));
    through_a_frame([
        Some(Edge::new(gun, way.bend, listener, straight, hides)),
        way.beyond.map(|edge| beside(edge, straight)),
        below,
        above,
    ])
    .map(|part| part / straight.max(1e-3))
}

/// What two edges near each other leave against what each would alone, the first
/// for a listener at the second and the second for a gun at the first.
fn one_after_the_other(
    gun: Vec3,
    [first, last]: [Vec3; 2],
    opens: [Vec3; 2],
    hides: [bool; 2],
    listener: Vec3,
) -> [f32; 3] {
    let [before, between, after] = [sub(first, gun), sub(last, first), sub(listener, last)];
    let [a, b, c] = [before, between, after].map(|way| length(way).max(1e-3));
    let alike = (a * c / ((a + b) * (b + c))).sqrt();
    let along_it = unit(between);
    let [ours, theirs] = opens.map(|way| along(way, along_it, -dot(way, along_it)));
    let same_way = dot(ours, theirs) / (length(ours) * length(theirs)).max(1e-3);
    let longer = [
        a + b - length(sub(last, gun)),
        b + c - length(sub(listener, first)),
    ];
    in_common(longer, hides, same_way * alike)
}

/// The part of the pressure that an edge beside the straight way from the gun to
/// the listener leaves of what comes along it.
pub fn beside(gun: Vec3, edge: Vec3, listener: Vec3) -> [f32; 3] {
    between_edges(gun, [Some(edge), None, None, None], listener)
}

/// The same for a frame: edges to the left, the right, below and above.
pub(crate) fn between_edges(gun: Vec3, edges: [Option<Vec3>; 4], listener: Vec3) -> [f32; 3] {
    let straight = length(sub(listener, gun));
    through_a_frame(edges.map(|edge| Some(Edge::new(gun, edge?, listener, straight, false))))
}

/// What leaks by the windows, doors and gaps no real building is without.
pub const LEAKS_DB: [f32; 3] = [30.0, 38.0, 45.0];

/// How fast sound runs along a stiff sheet of the material, m/s: at the pitch
/// where bending waves in it keep pace with the air, it lets sound pass.
fn along_the_sheet(material: Material) -> Option<f32> {
    match material {
        Material::Concrete | Material::Stone => Some(3500.0),
        Material::Brick => Some(2500.0),
        Material::Glass => Some(5200.0),
        Material::Metal => Some(5100.0),
        Material::Wood => Some(3000.0),
        _ => None,
    }
}

/// What a wall takes from a sound that comes from all sides, dB: the mass law
/// and, from half the coincidence pitch on, Sharp's rule.
fn wall_loss_db(material: Material, thickness: f32, hz: f32) -> f32 {
    const DAMPING: f32 = 0.03;
    let sound = air::SOUND_SPEED as f32;
    let mass = material.surface().density * thickness;
    let limp = |hz: f32| 20.0 * (mass * hz).log10() - 47.0;
    let stiff = |hz: f32, coincidence: f32| {
        limp(hz) + 4.6 + 10.0 * (2.0 * DAMPING * hz / (std::f32::consts::PI * coincidence)).log10()
    };
    let Some(speed) = along_the_sheet(material) else {
        return limp(hz);
    };
    let coincidence = sound * sound / (1.8 * speed * thickness);
    if hz <= 0.5 * coincidence {
        limp(hz)
    } else if hz >= coincidence {
        stiff(hz, coincidence).min(limp(hz))
    } else {
        let (low, high) = (limp(0.5 * coincidence), stiff(coincidence, coincidence));
        low + (high - low) * (2.0 * hz / coincidence).log2()
    }
}

/// Pressure that gets through a wall itself and by the leaks.
pub fn through(material: Material, thickness: f32) -> [f32; 3] {
    const THINNEST: f32 = 0.004;
    std::array::from_fn(|b| {
        let hz = air::BANDS_HZ[b] as f32;
        let db = wall_loss_db(material, thickness.clamp(THINNEST, 1.0), hz).max(0.0);
        10f32
            .powf(-db / 20.0)
            .hypot(10f32.powf(-LEAKS_DB[b] / 20.0))
            .min(1.0)
    })
}

/// A box with the listener inside, for tests and demonstrations: each wall's
/// distance along +x, -x, +y, -y, +z, -z, `None` where it is open.
pub fn boxed(
    at: Vec3,
    walls: [Option<f32>; 6],
    material: Material,
    floor: Material,
) -> Surroundings {
    Surroundings {
        hits: std::array::from_fn(|i| {
            let d = direction(i);
            (0..6)
                .filter_map(|w| {
                    let (axis, sign) = (w / 2, if w % 2 == 0 { 1.0 } else { -1.0 });
                    let distance = walls[w]? / (d[axis] * sign);
                    let mut normal = [0.0; 3];
                    normal[axis] = -sign;
                    (distance > 0.0 && distance < REACH).then_some(Hit {
                        distance,
                        point: along(at, d, distance),
                        normal,
                        material: if w == 5 { floor } else { material },
                    })
                })
                .min_by(|a, b| a.distance.total_cmp(&b.distance))
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_points_nowhere_points_up() {
        for odd in [[0.0; 3], [f32::NAN, 0.0, 1.0], [f32::INFINITY, 0.0, 1.0]] {
            assert_eq!(unit(odd), [0.0, 0.0, 1.0], "{odd:?}");
        }
        assert_eq!(unit([0.0, -4.0, 0.0]), [0.0, -1.0, 0.0]);
    }

    /// The end of one of two edges comes out from the bend to the corner and on.
    #[test]
    fn a_corner_comes_and_goes_little_by_little() {
        let beside = Way::by([1.0, 0.0, 0.0]);
        let shared = |centimetres: i32| {
            let end = [0.01 * centimetres as f32, 0.0, 1.0];
            let over = Way {
                frame: [Some(end), None],
                ..Way::by([0.0, 0.0, 1.0])
            };
            at_one_corner([0.0, -5.0, 0.0], (&over, &beside), [0.0, 5.0, 0.0])
        };
        assert_eq!([50, 130].map(shared), [0.0, 1.0]);
        for at in -20..150 {
            let step = (shared(at + 1) - shared(at)).abs();
            assert!(step < 0.25, "{step} at {at} cm");
        }
    }

    /// Against the Fresnel integral over both openings at once, over that over
    /// each of them, dB: over two edges, and over one and under the next.
    #[test]
    fn two_edges_leave_what_the_integral_over_both_does() {
        for ([a, b, c], [first, last], reference) in [
            ([10.0, 10.0, 10.0], [1.0, 1.0], [1.2, 0.2, -1.0]),
            ([10.0, 0.2, 10.0], [2.0, 2.0], [-1.3, -6.5, -11.1]),
            ([3.0, 20.0, 5.0], [1.0, 0.5], [0.4, 0.0, -0.2]),
            ([2.0, 1.0, 30.0], [0.5, 0.5], [2.1, 0.0, -2.6]),
            ([10.0, 2.0, 10.0], [0.3, -0.3], [-7.2, -6.1, -5.7]),
            ([5.0, 2.0, 7.0], [0.0, -0.8], [-5.2, -4.4, -4.1]),
            ([4.0, 0.5, 4.0], [0.05, -0.05], [-9.8, -9.1, -8.0]),
        ] {
            let (gun, listener) = ([-a, 0.0, 0.0], [b + c, 0.0, 0.0]);
            let bends = [[0.0, first, 0.0], [b, last, 0.0]];
            // By the edge at 0 the way bends down.
            let opens = [
                [0.0, 1.0f32.copysign(first), 0.0],
                [0.0, last.signum(), 0.0],
            ];
            let there = one_after_the_other(gun, bends, opens, [true; 2], listener);
            let back = one_after_the_other(
                listener,
                [bends[1], bends[0]],
                [opens[1], opens[0]],
                [true; 2],
                gun,
            );
            for ((there, back), reference) in there.into_iter().zip(back).zip(reference) {
                assert!((there - back).abs() < 1e-3 * there, "{there} {back}");
                let db = 20.0 * there.log10();
                assert!((db - reference).abs() < 2.0, "{db} against {reference}");
            }
        }
    }

    /// The edge of a screen goes past the sight from the gun to the edge of the
    /// next one. Fresnel's integral over both openings, which lie the same way,
    /// stays at -7.8 dB meanwhile; the walls' mirror images add to that.
    #[test]
    fn a_bend_that_is_no_longer_needed_goes_without_a_jump() {
        let up = [0.0, 1.0, 0.0];
        let heard = |y: f32| {
            let way = Way {
                second: Some(Gap {
                    bend: [0.2, y, 0.0],
                    beyond: None,
                    above: None,
                    opens: [up; 2],
                }),
                ..Way::by([0.0, 0.1, 0.0])
            };
            let left = round([-10.0, 0.0, 0.0], &way, [10.2, 0.0, 0.0]);
            20.0 * (left[1] * 20.2).log10()
        };
        let steps: Vec<f32> = (0..20).map(|i| heard(0.09 + 0.001 * i as f32)).collect();
        for pair in steps.windows(2) {
            assert!((pair[1] - pair[0]).abs() < 0.5, "{steps:.1?}");
        }
        assert!(
            steps.iter().all(|db| (-8.0..-5.0).contains(db)),
            "{steps:.1?}"
        );
    }

    /// The exact field behind a rigid half plane (Svensson and others 1999)
    /// against the free one, dB at 250 and 8000 Hz: on the edge of the
    /// shadow, by a low wall, and close behind a high one. Ours is of the whole
    /// band around them, of which the lower tones get round better.
    #[test]
    fn an_edge_shades_as_the_exact_solution_has_it() {
        for (gun, listener, low, high) in [
            ([-10.0, 0.0, -0.1], [5.0, 0.0, -0.1], 5.9, 9.0),
            ([-15.0, 0.0, -0.5], [2.0, 0.0, -0.5], 8.3, 20.0),
            ([-3.0, 0.0, -4.0], [1.0, 0.0, -4.0], 24.7, 39.8),
        ] {
            let left = diffraction(gun, [0.0; 3], listener);
            let straight = length(sub(listener, gun));
            for (band, exact) in [(0, low), (2, high)] {
                let db = -20.0 * (left[band] * straight).log10();
                assert!((-1.2..0.3).contains(&(db - exact)), "{db} against {exact}");
            }
        }
    }

    /// Two rooms, a wall along x = 0 between them that ends at y = 1.
    fn past_the_wall(from: Vec3, turned: f32) -> Outlook<LEVEL> {
        let clear = std::array::from_fn(|i| {
            let way = level(i, turned);
            let wall = -from[0] / way[0];
            if wall > 0.0 && from[1] + wall * way[1] < 1.0 {
                wall
            } else {
                20.0
            }
        });
        Outlook {
            from,
            turned,
            clear,
        }
    }

    #[test]
    fn the_way_round_a_wall_goes_by_its_end() {
        let listener = past_the_wall([-3.0, 0.0, 1.0], 0.0);
        let near = past_the_wall([3.0, 0.0, 2.0], 0.5);
        let bend = meet(&listener, &near).expect("no way found");
        let long = length(sub(bend, listener.from)) + length(sub(near.from, bend));
        assert!(long < 1.25 * 6.4, "{bend:?} makes it {long} m");
        assert!((1.0..2.0).contains(&bend[2]), "{bend:?}");
    }

    #[test]
    fn a_level_ray_is_found_again() {
        for i in 0..LEVEL {
            assert_eq!(direction(level_ray(i)), level(i, 0.0));
        }
    }

    #[test]
    fn views_of_closed_rooms_do_not_meet() {
        let closed = |from| Outlook {
            from,
            turned: 0.0,
            clear: [2.0; LEVEL],
        };
        assert!(meet(&closed([0.0; 3]), &closed([5.0, 1.0, 0.0])).is_none());
    }

    /// Three rooms in a row, 6 m wide each: the listener's, one between and the
    /// gun's, with doors that are not in line. Of the ways drawn at random,
    /// 1500 for each pair, 1.34% lead into the gun's view.
    #[test]
    fn sound_gets_through_a_room_in_between() {
        const DOORS: [(f32, f32); 2] = [(6.0, 2.0), (12.0, 3.0)];
        let stopped = |from: Vec3, way: Vec3| {
            let to = |at: f32, x: f32, v: f32| ((at - x) / v, v);
            let sides = [to(0.0, from[1], way[1]), to(6.0, from[1], way[1])];
            let ends = [to(0.0, from[0], way[0]), to(18.0, from[0], way[0])];
            let doors = DOORS.map(|(x, y)| {
                let (far, v) = to(x, from[0], way[0]);
                let open = (from[1] + far * way[1] - y).abs() < 0.6;
                (if open { f32::MAX } else { far }, v)
            });
            [sides.as_slice(), &ends, &doors]
                .concat()
                .into_iter()
                .filter(|(far, v)| v.abs() > 1e-6 && *far > 0.0)
                .fold(f32::MAX, |least, (far, _)| least.min(far))
        };
        let view = |from: Vec3, turned: f32| Outlook::<LEVEL> {
            from,
            turned,
            clear: std::array::from_fn(|i| stopped(from, level(i, turned)) - 0.1),
        };
        let heard = |listener: &Outlook<LEVEL>, gun: &Outlook<LEVEL>| -> f32 {
            assert!(meet(listener, gun).is_none());
            let shares = (0..Passage::PLACES).map(|i| {
                let passage = Passage::new(i, listener, gun);
                let free = passage.into.iter().filter(|into| {
                    let way = sub(**into, passage.from);
                    stopped(passage.from, unit([way[0], way[1], 0.0])) > way[0].hypot(way[1])
                });
                passage.shared(free.count())
            });
            shares.sum::<f32>() / Passage::PLACES as f32
        };
        let mut sum = 0.0;
        for ear in [[4.0, 5.0, 1.0], [4.5, 4.5, 1.0], [5.0, 5.0, 1.0]] {
            for gun in [
                [16.0, 1.5, 2.0],
                [14.0, 1.5, 2.0],
                [13.0, 4.5, 2.0],
                [13.5, 1.0, 2.0],
            ] {
                sum += heard(&view(ear, 0.0), &view(gun, 0.5));
            }
        }
        let db = 10.0 * (sum / 12.0 / 0.0134).log10();
        assert!(db.abs() < 3.0, "{db} dB off");
    }

    #[test]
    fn a_plaster_wall_lets_more_through_than_concrete() {
        assert!(through(Material::Plaster, 0.1)[0] > 1.5 * through(Material::Concrete, 0.2)[0]);
    }

    #[test]
    fn any_dozen_rays_in_a_row_look_all_ways() {
        for start in 0..DIRECTIONS {
            let sum = (start..start + 12)
                .map(|i| direction(i % DIRECTIONS))
                .fold([0.0; 3], |s, d| along(s, d, 1.0));
            assert!(length(sum) < 5.0, "{start}: {sum:?}");
        }
    }
}
