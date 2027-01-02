//! What stands between the listener and a gun, found by rays a few at a time:
//! whoever casts them can stop after any [`Search::step`] and go on later.

use std::f32::consts::{PI, TAU};

use crate::acoustics::{
    Between, Gap, Hit, LEVEL, Material, Outlook, Passage, Vec3, Way, along, dot, length, meet,
    meet_where, round, sub, unit,
};

/// Casts rays through the world.
pub trait Look {
    type Error;

    /// The first thing on the way that stops sound. `gun` is no wall to its own
    /// shot.
    fn look(&mut self, from: Vec3, to: Vec3, gun: Option<Vec3>)
    -> Result<Option<Hit>, Self::Error>;
}

/// The directions a gun looks in for a way out.
const WAYS_OUT: usize = 32;
/// How far before a door that is at their back the listener may be, m.
pub(crate) const BEFORE_A_DOOR: f32 = 2.1;
/// A bend goes by a corner this far from the wall, m.
pub const OFF_THE_WALL: f32 = 0.15;
/// How far a gun looks round itself, m.
const FAR: f32 = 60.0;
/// How far above the wall ways over it are looked for, m.
const OVER: [f32; 6] = [0.3, 0.6, 1.5, 4.0, 10.0, 25.0];
/// How far beside the straight way gaps in the wall are looked for, m.
const GAPS: [f32; 8] = [0.3, 0.65, 1.0, 1.35, 1.7, 2.05, 2.5, 3.0];
/// How far from its middle the ends of an opening are looked for, m.
const OPENS: f32 = 1.35;
/// A listener who sees less than the first share of what the gun sees is in
/// another place, and one who sees the second in the same.
const ELSEWHERE: f32 = 0.4;
const TOGETHER: f32 = 0.7;

fn middle(a: Vec3, b: Vec3) -> Vec3 {
    along(a, sub(b, a), 0.5)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Front,
    Over(usize),
    /// The lowest way over it.
    Lower(usize),
    /// Up and to a side, as for a window up high.
    Aslant(usize),
    Outlook(usize),
    Sees(usize),
    /// A wall between: the way round it, how far the openings reach, and what
    /// else gets through.
    Beside,
    Gap(usize),
    /// Below the straight way, as for a window that it passes over.
    Under(usize),
    Nearer,
    /// Round two edges, by the openings on either side of the wall: along its
    /// faces, then nearer to the straight way.
    Pair(usize),
    Pull(usize),
    /// The far edge and the lintel of the gap at each.
    Jambs(usize),
    /// The pair that led there last time.
    LastPair,
    /// Round what stands before an end of the wall that only one side sees: the
    /// gun's, then the listener's.
    Onward(usize),
    Tighten(usize),
    /// Along it to the corner that it goes round, from either end.
    ToCorner(usize),
    /// Into the corner of a window: sideways, then up.
    Into(usize),
    /// The far side of the gap that way goes through.
    Beyond(usize),
    FarEdge(usize),
    /// What the gap ends at across that.
    Frame(usize),
    ToFrame(usize),
    Other,
    /// Whether that is another way at all.
    Another,
    Edges(usize),
    Passages(usize),
    /// In sight: how far off the opening is, and how far it reaches.
    Mouth(usize),
    Side(usize),
    /// In the same place: whether a door is behind the listener.
    Behind,
    /// How far exactly, if that is near.
    Post(usize),
    ToPost(usize),
    /// So narrow that others may let more by.
    Slit,
    /// In sight, and what stands close beside the way.
    Close(usize),
    /// The same, closer.
    Closer(usize),
    Done,
}

/// The ways round a wall, one after the other.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Leg {
    Over,
    Beside,
    Other,
}

/// The wall in the way.
#[derive(Clone, Copy)]
struct Front {
    /// What the gun and what the listener sees of it.
    faces: [Hit; 2],
    middle: Vec3,
    thickness: f32,
    material: Material,
}

impl Front {
    fn between(theirs: Hit, ours: Hit) -> Self {
        let through = sub(theirs.point, ours.point);
        Self {
            faces: [theirs, ours],
            middle: along(ours.point, through, 0.5),
            thickness: length(through).max(0.02),
            material: ours.material,
        }
    }
}

/// Two bends one after the other, where one does not lead round.
#[derive(Clone, Copy, Default)]
struct Pair {
    looked: bool,
    /// Where the gun's and the listener's side of the wall end, to either hand.
    ends: [[Option<Vec3>; 2]; 2],
    /// How often it was looked whether two of those see each other.
    joins: usize,
    /// Two that do, and the far edge and the lintel of the gap at each.
    bends: Option<[Vec3; 2]>,
    jambs: [[Option<Vec3>; 2]; 2],
    /// Towards the straight way from each, where it is hidden.
    hidden: [Vec3; 2],
    /// How the wall at each faces, and the other way along that, level: where the
    /// gap lies.
    normals: [Vec3; 2],
    opens: [Vec3; 2],
    /// An end of the wall, and what stands between it and the other side.
    before: Option<(Vec3, Hit)>,
}

#[derive(Clone)]
pub struct Search {
    gun: Vec3,
    listener: Vec3,
    step: Step,
    /// Whether to go on after the first ray if it tells nothing new.
    all: bool,
    /// What was found last time, and how often it was looked for.
    before: Option<Between>,
    /// Whether the wall found last, or this time, was seen by at a slit.
    was_a_slit: bool,
    is_a_slit: bool,
    looks: u32,
    front: Option<Front>,
    /// The way over the wall.
    over: Option<Way>,
    /// How far above the middle of the wall it still hides them, m, and how far
    /// above it they see each other.
    top: [f32; 2],
    pair: Pair,
    beside: Option<Vec3>,
    /// The part of the way to the straight line that it can at most be pulled.
    pulled: f32,
    /// The way beside it that was found last time.
    last_beside: Option<Vec3>,
    last_other: Option<Vec3>,
    /// Which way [`Self::beside`] and the rest are of.
    leg: Leg,
    /// The way beside the wall, all of it, and the one round the other side.
    first: Option<Way>,
    other: Option<Way>,
    /// The far edge of the gap that [`Self::beside`] goes by, and how far beside
    /// that way they still see each other and don't any more, m.
    beyond: Option<Vec3>,
    gap: [f32; 2],
    /// Where the gap ends across that, up and down or left and right, and between
    /// which distances from its middle, m.
    frame: [Option<[f32; 2]>; 2],
    /// What stands close to the left and right of the free way, below and above.
    close: [Option<Vec3>; 4],
    /// Of what is beside the free way at the most, where it is still free and
    /// where it is not.
    edge: [f32; 2],
    theirs: Outlook<WAYS_OUT>,
    reached: [bool; WAYS_OUT],
    shared: f32,
    /// How far from the gun the opening is, m, 0 when no wall tells, and how far
    /// to each side of the line of sight it reaches, as angles.
    inside: f32,
    sides: [f32; 2],
    /// The same, m, for left, right, below and above, as far as is known: still
    /// in the opening, and beside it.
    posts: [Option<[f32; 2]>; 4],
    /// Which way a door behind the listener leads.
    leads: Option<Vec3>,
}

impl Pair {
    const JOINS: usize = 13;
    /// How far along a face its end is looked for, m.
    const ALONG: [f32; 10] = [0.3, 0.7, 1.1, 1.5, 2.0, 2.5, 3.0, 3.6, 4.3, 5.2];

    fn way(&self) -> Option<Way> {
        let [first, last] = self.bends?;
        let [[beyond, above], [far, lintel]] = self.jambs;
        Some(Way {
            bend: first,
            second: Some(Gap {
                bend: last,
                beyond: far,
                above: lintel,
                // The solid part of the corner lies behind its face and the other way.
                opens: [0, 1].map(|side| along(self.opens[side], self.normals[side], 1.0)),
            }),
            beyond,
            frame: [None, above],
        })
    }
}

impl Search {
    pub fn new(gun: Vec3, listener: Vec3) -> Self {
        Self {
            gun,
            listener,
            step: Step::Front,
            all: true,
            before: None,
            was_a_slit: false,
            is_a_slit: false,
            looks: 0,
            front: None,
            over: None,
            top: [0.0; 2],
            pair: Pair::default(),
            beside: None,
            pulled: 1.0,
            last_beside: None,
            last_other: None,
            leg: Leg::Over,
            first: None,
            other: None,
            beyond: None,
            gap: [0.0; 2],
            frame: [None; 2],
            close: [None; 4],
            edge: [0.0; 2],
            theirs: Outlook {
                from: gun,
                turned: 0.0,
                clear: [0.0; WAYS_OUT],
            },
            reached: [false; WAYS_OUT],
            shared: 0.0,
            inside: 0.0,
            sides: [0.0; 2],
            posts: [None; 4],
            leads: None,
        }
    }

    /// Looks again, from where the two are now: with `all` for everything, else
    /// whether the wall is still there, or still not.
    pub fn again(&mut self, gun: Vec3, listener: Vec3, all: bool) {
        const GOLDEN: f32 = 0.618_034;
        // Each time between the last directions.
        let turned = (self.theirs.turned + GOLDEN).fract();
        *self = Self {
            all: all || self.step != Step::Done,
            before: self.found(),
            was_a_slit: self.is_a_slit || (self.was_a_slit && !self.done()),
            looks: self.looks,
            last_beside: self.gap_middle().or(self.beside).or(self.last_beside),
            last_other: (self.other)
                .map(|way| way.beyond.map_or(way.bend, |far| middle(way.bend, far)))
                .or(self.last_other),
            ..Self::new(gun, listener)
        };
        self.theirs.turned = turned;
    }

    /// Of the gap that the way beside the wall goes through: from a step further
    /// on that is still in sight when its edge is not.
    fn gap_middle(&self) -> Option<Vec3> {
        let (near, far) = (self.beside?, self.beyond?);
        Some(middle(near, far))
    }

    pub fn done(&self) -> bool {
        self.step == Step::Done
    }

    /// Whether it is known what is straight between the two.
    pub fn begun(&self) -> bool {
        self.step != Step::Front
    }

    /// Whether the gun is in sight, by a look from where the two are now.
    pub fn is_in_sight(&self) -> bool {
        self.begun() && !matches!(self.found(), None | Some(Between::Wall { .. }))
    }

    /// What is known so far; nothing before the first step.
    pub fn found(&self) -> Option<Between> {
        if self.step == Step::Front {
            return self.before;
        }
        if !self.done() || !self.all {
            return Some(match (self.before, self.front) {
                (
                    Some(Between::Wall {
                        around,
                        other,
                        shared,
                        ..
                    }),
                    Some(Front {
                        thickness,
                        material,
                        ..
                    }),
                ) => Between::Wall {
                    around,
                    other,
                    shared,
                    thickness,
                    material,
                },
                (Some(before), None)
                    if self.was_a_slit || !matches!(before, Between::Wall { .. }) =>
                {
                    before
                }
                _ => self.result(),
            });
        }
        Some(self.steadied(self.result()))
    }

    fn result(&self) -> Between {
        let Some(front) = self.front else {
            return self.opening();
        };
        const CLOSE: f32 = 0.1;
        let beside = self.first.or(self.beside.map(Way::by));
        // Near a frame both searches can find the same edge. At a free corner
        // the roof and the end still count separately, with overlap in round_both.
        let near = |way: &Way| length(self.off_the_way(way.bend)) < CLOSE;
        let framed = |way: &Way| way.beyond.is_some() || way.frame != [None; 2];
        let over = self.over.filter(|top| {
            !near(top)
                || !beside.iter().chain(&self.other).any(|side| {
                    near(side)
                        && (framed(top) || framed(side) || self.is_same_side(top.bend, side.bend))
                })
        });
        let mut ways = [over, beside, self.other];
        let long = |way: &Option<Way>| way.map_or(f32::INFINITY, |way| self.long(way.bend));
        ways.sort_by(|a, b| long(a).total_cmp(&long(b)));
        let around = match (ways[0], self.pair.way()) {
            (Some(one), Some(two)) => {
                let loud = |way: &Way| round(self.gun, way, self.listener)[1];
                Some(if loud(&two) > loud(&one) { two } else { one })
            }
            (one, two) => one.or(two),
        };
        let is_other =
            |way: &Way| !around.is_some_and(|first| self.is_same_side(first.bend, way.bend));
        Between::Wall {
            around,
            other: ways.iter().flatten().copied().find(is_other),
            shared: self.shared,
            thickness: front.thickness,
            material: front.material,
        }
    }

    /// What comes next when all of a way beside the wall is known.
    fn after_way(&mut self) -> Step {
        let way = self.beside.map(|bend| Way {
            bend,
            second: None,
            beyond: self.beyond,
            frame: self.frame_at(bend),
        });
        match self.leg {
            Leg::Over => {
                self.over = way;
                self.set_out(Leg::Beside, None);
                Step::Outlook(0)
            }
            Leg::Beside => {
                self.first = way;
                Step::Other
            }
            Leg::Other => {
                self.other = way;
                self.back_to_the_first()
            }
        }
    }

    fn set_out(&mut self, leg: Leg, beside: Option<Vec3>) {
        (self.leg, self.beside, self.beyond) = (leg, beside, None);
        (self.gap, self.frame, self.pulled) = ([0.0; 2], [None; 2], 1.0);
    }

    fn back_to_the_first(&mut self) -> Step {
        self.beside = self.first.map(|first| first.bend);
        self.beyond = self.first.and_then(|first| first.beyond);
        Step::Edges(0)
    }

    /// Whether two ways go by the same side of the straight one, and so round the
    /// same edge.
    fn is_same_side(&self, a: Vec3, b: Vec3) -> bool {
        const ALIKE: f32 = 0.7;
        dot(unit(self.off_the_way(a)), unit(self.off_the_way(b))) > ALIKE
    }

    /// From the straight way to a point.
    fn off_the_way(&self, point: Vec3) -> Vec3 {
        let (to, straight) = (sub(point, self.gun), self.straight());
        along(to, straight, -dot(to, straight))
    }

    fn frame_at(&self, bend: Vec3) -> [Option<Vec3>; 2] {
        [0, 1].map(|side| {
            /// Nearer it is the edge that the way goes by, m.
            const NEAREST: f32 = 0.1;
            let [free, shut] = self.frame[side].filter(|[_, shut]| *shut > NEAREST)?;
            Some(along(bend, self.across_the_gap(side)?, 0.5 * (free + shut)))
        })
    }

    /// Down and up when the way leads by beside the straight one, left and right
    /// when below or above it.
    fn across_the_gap(&self, side: usize) -> Option<Vec3> {
        let sides = if self.is_more_upright(self.beside?) {
            0
        } else {
            2
        };
        Some(self.towards(sides + side))
    }

    /// Left, right, down and up for who looks from the gun to the listener.
    fn towards(&self, side: usize) -> Vec3 {
        const STEEP: f32 = 1e-3;
        let [x, y, _] = self.straight();
        let [x, y, _] = if x.hypot(y) > STEEP {
            unit([x, y, 0.0])
        } else {
            [0.0, 1.0, 0.0]
        };
        [
            [-y, x, 0.0],
            [y, -x, 0.0],
            [0.0, 0.0, -1.0],
            [0.0, 0.0, 1.0],
        ][side]
    }

    fn opening(&self) -> Between {
        /// Beyond this an opening is as wide as the place.
        const WIDEST: f32 = 0.42 * PI;
        if self.leads.is_none() && (self.inside <= 0.0 || self.shared >= 1.0) {
            return match self.close {
                [None, None, None, None] => Between::Nothing,
                close => Between::Edges(close),
            };
        }
        let by_angle = |side: usize| self.inside * self.sides[side].clamp(0.0, WIDEST).tan();
        let [left, right] = [0, 1].map(|side| {
            self.posts[side].map_or_else(|| by_angle(side), |[free, shut]| 0.5 * (free + shut))
        });
        let least = if self.posts[..2].iter().all(Option::is_some) {
            0.0
        } else {
            0.3
        };
        let [x, y, _] = self.straight();
        let at = along(
            along(self.gun, self.straight(), self.inside),
            unit([-y, x, 0.0]),
            0.5 * (left - right),
        );
        let wide = (left + right).max(least);
        let tall = [2, 3].map(|side| self.posts[side].map(|[free, shut]| 0.5 * (free + shut)));
        match self.leads {
            Some(leads) => Between::Behind {
                at,
                wide,
                tall,
                leads,
            },
            None => Between::Opening {
                at,
                wide,
                tall,
                shared: self.shared,
            },
        }
    }

    /// With what goes through on average over the last few looks: each sees a
    /// narrow opening a little differently.
    fn steadied(&self, new: Between) -> Between {
        const OVER: u32 = 3;
        let settle = |shared: &mut f32, before: f32| {
            *shared = before + (*shared - before) / (self.looks + 1).min(OVER) as f32;
        };
        let mut new = new;
        match (&mut new, self.before) {
            (Between::Wall { shared, .. }, Some(Between::Wall { shared: before, .. }))
            | (Between::Opening { shared, .. }, Some(Between::Opening { shared: before, .. })) => {
                settle(shared, before);
            }
            _ => {}
        }
        new
    }

    /// So far from where the straight way meets the wall. A little on the gun's
    /// side of it: whether a point in a sheet is hidden by it no ray can tell.
    fn off_the_front(&self, by: Vec3) -> Vec3 {
        let front = self.front.map_or(self.gun, |f| f.middle);
        let to = sub(self.gun, front);
        let past = OFF_THE_WALL.min(0.5 * length(to));
        along(along(front, unit(to), past), by, 1.0)
    }

    /// The same, so far to the left and up, m.
    fn on_the_front(&self, [left, up]: [f32; 2]) -> Vec3 {
        let [x, y, _] = self.straight();
        let [x, y, _] = unit([-y, x, 0.0]);
        self.off_the_front([left * x, left * y, up])
    }

    /// The way round by `bend`, m.
    fn long(&self, bend: Vec3) -> f32 {
        length(sub(bend, self.listener)) + length(sub(self.gun, bend))
    }

    /// From the gun to the listener.
    fn straight(&self) -> Vec3 {
        unit(sub(self.listener, self.gun))
    }

    /// Casts the next rays, eight at most, and goes by the listener's view of
    /// what is round them.
    pub fn step<L: Look>(&mut self, look: &mut L, view: &Outlook<LEVEL>) -> Result<(), L::Error> {
        self.step = match self.step {
            Step::Front => self.look_straight(look)?,
            Step::Over(i) => {
                let bend = self.off_the_front([0.0, 0.0, OVER[i]]);
                if self.both_see(look, bend)? {
                    self.beside = Some(bend);
                    self.top = [if i == 0 { 0.0 } else { OVER[i - 1] }, OVER[i]];
                    Step::Lower(0)
                } else if i + 1 < OVER.len() {
                    Step::Over(i + 1)
                } else {
                    Step::Aslant(0)
                }
            }
            Step::Aslant(i) => {
                /// How far to either side, less than a window is wide apart, and
                /// how far up, m.
                const ASIDE: [f32; 4] = [0.65, 1.3, 1.95, 2.6];
                const UP: f32 = 0.6;
                for aside in [ASIDE[i], -ASIDE[i]] {
                    let point = self.on_the_front([aside, UP]);
                    if self.both_see(look, point)? {
                        self.beside = Some(point);
                        self.step = Step::Tighten(0);
                        return Ok(());
                    }
                }
                if i + 1 < ASIDE.len() {
                    Step::Aslant(i + 1)
                } else {
                    self.leg = Leg::Beside;
                    Step::Outlook(0)
                }
            }
            Step::Lower(i) => {
                const HALVINGS: usize = 5;
                let half = 0.5 * (self.top[0] + self.top[1]);
                let bend = self.off_the_front([0.0, 0.0, half]);
                let is_free = self.both_see(look, bend)?;
                self.top[usize::from(is_free)] = half;
                if is_free {
                    self.beside = Some(bend);
                }
                if i + 1 < HALVINGS {
                    Step::Lower(i + 1)
                } else {
                    // It may lead through a window.
                    Step::Beyond(0)
                }
            }
            Step::Outlook(i) => {
                self.theirs.clear[i] = self.clear(look, self.theirs.way(i as f32))?;
                match (i + 1 < WAYS_OUT, self.front) {
                    // In the open the first few tell.
                    (_, None) => Step::Sees(i),
                    (true, Some(_)) => Step::Outlook(i + 1),
                    (false, Some(_)) => Step::Sees(0),
                }
            }
            Step::Sees(i) => {
                let (way, clear) = (self.theirs.way(i as f32), self.theirs.clear[i]);
                self.reached[i] = self.listener_sees(look, way, clear)?;
                match (i + 1 < WAYS_OUT, self.front) {
                    (true, Some(_)) => Step::Sees(i + 1),
                    (true, None) if self.together() < 1.0 => Step::Outlook(i + 1),
                    (false, Some(_)) => Step::Beside,
                    (_, None) => self.apart(),
                }
            }
            Step::Edges(i) => {
                self.shared += self.reached_after(look, i)? / WAYS_OUT as f32;
                if i + 1 < WAYS_OUT {
                    Step::Edges(i + 1)
                } else if self.shared == 0.0 {
                    Step::Passages(0)
                } else {
                    self.shared += (1.0 - self.shared) * self.together();
                    self.finish()
                }
            }
            Step::Passages(i) => {
                let passage = Passage::new(i, view, &self.theirs);
                let mut free = 0;
                for &into in &passage.into {
                    free += usize::from(look.look(passage.from, into, None)?.is_none());
                }
                self.shared += passage.shared(free) / Passage::PLACES as f32;
                if i + 1 < Passage::PLACES {
                    Step::Passages(i + 1)
                } else {
                    self.finish()
                }
            }
            Step::Beside => {
                for bend in [meet(view, &self.theirs), self.last_beside] {
                    if let Some(bend) = bend
                        && self.beside.is_none_or(|b| self.long(bend) < self.long(b))
                        && self.both_see(look, bend)?
                    {
                        self.beside = Some(bend);
                    }
                }
                if let Some(last) = self.last_beside {
                    // Nearly straight below, moving up or down looks along the ray.
                    if self.up_across().is_none() {
                        let out = along(last, unit(self.off_the_way(last)), OFF_THE_WALL);
                        if self.beside.is_none_or(|b| self.long(out) < self.long(b))
                            && self.both_see(look, out)?
                        {
                            self.beside = Some(out);
                        }
                    } else if self.beside.is_none() {
                        self.beside = self.by_the_last(look, last)?;
                    }
                }
                Step::Gap(0)
            }
            Step::Gap(i) => {
                let gap = self.gap_beside(look, i)?;
                self.beside = gap.or(self.beside);
                match self.beside {
                    None if i + 1 < GAPS.len() => Step::Gap(i + 1),
                    Some(_) if gap.is_none() && i + 1 < GAPS.len() => Step::Gap(i + 1),
                    None => Step::Under(0),
                    Some(_) => Step::Tighten(0),
                }
            }
            Step::Under(i) => {
                /// How far to the left and up, m.
                const THERE: [[f32; 2]; 7] = [
                    [0.0, -0.3],
                    [0.0, -0.8],
                    [0.0, -1.4],
                    [0.6, -0.5],
                    [-0.6, -0.5],
                    [0.0, -2.2],
                    [0.0, -3.2],
                ];
                let point = self.on_the_front(THERE[i]);
                if self.both_see(look, point)? {
                    self.beside = Some(point);
                    Step::Tighten(0)
                } else if i + 1 < THERE.len() {
                    Step::Under(i + 1)
                } else {
                    Step::Nearer
                }
            }
            Step::Nearer => {
                self.beside = self.nearest_in_sight(look)?;
                match self.beside {
                    Some(_) => Step::Tighten(0),
                    None => Step::Pair(0),
                }
            }
            Step::LastPair => {
                if let Some(Between::Wall {
                    around: Some(way), ..
                }) = self.before
                    && let Some(second) = way.second
                    && self.still_leads(look, Some(way))?
                {
                    self.pair.bends = Some([way.bend, second.bend]);
                    let first = [way.beyond, way.frame[1]];
                    self.pair.jambs = [first, [second.beyond, second.above]];
                    (self.pair.opens, self.pair.normals) = (second.opens, [[0.0; 3]; 2]);
                    self.after_pair()
                } else {
                    Step::Onward(0)
                }
            }
            Step::Onward(i) => self.go_onward(look, i)?,
            Step::Pair(0) if self.pair.looked || !self.is_a_detour() => self.after_pair(),
            Step::Pair(i) => self.pair_up(look, i)?,
            Step::Pull(i) => self.pull_pair(look, i)?,
            Step::Jambs(i) => self.jambs(look, i)?,
            Step::Tighten(0) if !self.pair.looked && self.is_a_detour() => Step::Pair(0),
            Step::Tighten(i) => {
                const TIMES: usize = 2;
                let is_close = self.tighten(look)?;
                if is_close || i + 1 == TIMES {
                    if self.leg == Leg::Other {
                        Step::Another
                    } else {
                        Step::ToCorner(0)
                    }
                } else {
                    Step::Tighten(i + 1)
                }
            }
            Step::ToCorner(i) => {
                self.slide(look, i)?;
                if i == 0 {
                    Step::ToCorner(1)
                } else {
                    Step::Into(0)
                }
            }
            Step::Into(axis) => {
                self.pull_along(look, axis)?;
                if axis == 0 {
                    Step::Into(1)
                } else {
                    Step::Beyond(0)
                }
            }
            Step::Beyond(i) => {
                /// How far aside of the way the other side of the gap is looked
                /// for, m.
                const FAR: [f32; 6] = [0.25, 0.5, 0.9, 1.3, 2.5, 5.0];
                if self.is_free_aside(look, FAR[i])? {
                    self.gap[0] = FAR[i];
                    if i + 1 < FAR.len() {
                        Step::Beyond(i + 1)
                    } else {
                        Step::Frame(0)
                    }
                } else {
                    self.gap[1] = FAR[i];
                    Step::FarEdge(0)
                }
            }
            Step::FarEdge(i) => {
                const HALVINGS: usize = 3;
                let half = 0.5 * (self.gap[0] + self.gap[1]);
                let is_free = self.is_free_aside(look, half)?;
                self.gap[usize::from(!is_free)] = half;
                if i + 1 < HALVINGS {
                    Step::FarEdge(i + 1)
                } else {
                    let half = 0.5 * (self.gap[0] + self.gap[1]);
                    self.beyond = self.aside_of_the_way(half);
                    Step::Frame(0)
                }
            }
            Step::Frame(side) => {
                self.frame[side] = self.frame_beside(look, side)?;
                match (self.frame[side], side) {
                    (Some(_), _) => Step::ToFrame(side),
                    (None, 0) => Step::Frame(1),
                    (None, _) => self.after_way(),
                }
            }
            Step::ToFrame(side) => {
                self.close_in_on_frame(look, side)?;
                if side == 0 {
                    Step::Frame(1)
                } else {
                    self.after_way()
                }
            }
            Step::Other => match self.other_side(look, view)? {
                Some(other) => {
                    self.set_out(Leg::Other, Some(other));
                    Step::Tighten(0)
                }
                None => Step::Edges(0),
            },
            Step::Another => match self.beside {
                Some(other) if self.is_apart(look, other)? => Step::ToCorner(0),
                _ => self.back_to_the_first(),
            },
            Step::Mouth(i) => self.find_mouth(look, i)?,
            Step::Side(side) => {
                self.sides[side] = self.reach(look, [1.0, -1.0][side])?;
                if side == 0 {
                    Step::Side(1)
                } else {
                    let through = (self.sides[0] + self.sides[1]) / TAU;
                    self.shared = through + (1.0 - through) * self.together();
                    Step::Post(0)
                }
            }
            Step::Behind => self.look_behind(look, view)?,
            Step::Post(side) => {
                self.posts[side] = self.post_beside(look, side)?.or(self.posts[side]);
                if self.posts[side].is_some() {
                    Step::ToPost(side)
                } else {
                    self.after_post(side)
                }
            }
            Step::ToPost(side) => {
                self.close_in_on_post(look, side)?;
                self.after_post(side)
            }
            Step::Slit => self.beside_the_slit(look)?,
            Step::Close(side) => {
                self.close[side] = self.edge_beside(look, side)?;
                if self.close[side].is_some() {
                    Step::Closer(side)
                } else {
                    self.after_side(side)
                }
            }
            Step::Closer(side) => {
                self.close_in(look, side)?;
                self.after_side(side)
            }
            Step::Done => Step::Done,
        };
        Ok(())
    }

    /// Looks for the ends of the wall's two faces, each from its own side, and
    /// whether any two of them see each other: 40 rays and [`Pair::JOINS`] at most.
    fn pair_up<L: Look>(&mut self, look: &mut L, i: usize) -> Result<Step, L::Error> {
        let Some(front) = self.front else {
            return Ok(self.after_pair());
        };
        self.pair.looked = true;
        let gun = Some(self.gun);
        for (side, from) in [self.gun, self.listener].into_iter().enumerate() {
            let hit = front.faces[side];
            let along_it = self.along_face(hit.normal);
            // As if the wall went on: what is seen there is past its end.
            let in_it = along(hit.point, unit(sub(hit.point, from)), 0.03);
            for (hand, sign) in [-1.0, 1.0].into_iter().enumerate() {
                let point = along(in_it, along_it, sign * Pair::ALONG[i]);
                if self.pair.ends[side][hand].is_none() && look.look(from, point, gun)?.is_none() {
                    self.pair.ends[side][hand] = Some(point);
                }
            }
        }
        for (ours, theirs) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            let ends = &mut self.pair.ends;
            let (Some(first), Some(second)) = (ends[0][ours], ends[1][theirs]) else {
                continue;
            };
            let Some(hit) = look.look(first, second, gun)? else {
                self.pair.bends = Some([first, second]);
                self.pair.hidden = front.faces.map(|hit| hit.point);
                self.pair.normals = front.faces.map(|hit| hit.normal);
                return Ok(Step::Pull(0));
            };
            // The jamb of the nearer one is in the way: on from there next time.
            if hit.distance < 0.5 * length(sub(second, first)) {
                ends[0][ours] = None;
            } else {
                ends[1][theirs] = None;
            }
            self.pair.joins += 1;
            if self.pair.joins == Pair::JOINS {
                return Ok(Step::LastPair);
            }
        }
        Ok(if i + 1 < Pair::ALONG.len() {
            Step::Pair(i + 1)
        } else {
            Step::LastPair
        })
    }

    /// Looks for the way on from an end that one side sees to the other, which it
    /// is hidden from by another wall: the straight way passes that one's opening,
    /// so both faces known are the same wall's. Two rays, then four a step.
    fn go_onward<L: Look>(&mut self, look: &mut L, i: usize) -> Result<Step, L::Error> {
        const STEPS: usize = Pair::ALONG.len() + 1;
        let (side, at) = (i / STEPS, i % STEPS);
        let Some(front) = self.front.filter(|_| side < 2) else {
            return Ok(self.after_pair());
        };
        let gun = Some(self.gun);
        let other = [self.listener, self.gun][side];
        if at == 0 {
            let off = |end: &Vec3| length(self.off_the_way(*end));
            let ends = self.pair.ends[side].iter().flatten();
            self.pair.before = match ends.copied().min_by(|a, b| off(a).total_cmp(&off(b))) {
                Some(end) => look.look(other, end, gun)?.map(|hit| (end, hit)),
                None => None,
            };
        } else if let Some((end, hit)) = self.pair.before {
            let along_it = self.along_face(hit.normal);
            let in_it = along(hit.point, unit(sub(end, hit.point)), 0.03);
            for sign in [-1.0, 1.0] {
                let point = along(in_it, along_it, sign * Pair::ALONG[at - 1]);
                if look.look(end, point, gun)?.is_none() && look.look(other, point, gun)?.is_none()
                {
                    let mut bends = [end, point];
                    let mut hidden = [front.faces[side].point, hit.point];
                    self.pair.normals = [front.faces[side].normal, hit.normal];
                    if side == 1 {
                        bends.reverse();
                        hidden.reverse();
                        self.pair.normals.reverse();
                    }
                    (self.pair.bends, self.pair.hidden) = (Some(bends), hidden);
                    return Ok(Step::Pull(0));
                }
            }
        }
        Ok(match self.pair.before {
            Some(_) => Step::Onward(i + 1),
            None => Step::Onward((side + 1) * STEPS),
        })
    }

    /// Level along a wall, or the way the two are apart along a floor.
    fn along_face(&self, [x, y, z]: Vec3) -> Vec3 {
        const LIES: f32 = 0.7;
        if z.abs() < LIES {
            return unit([-y, x, 0.0]);
        }
        let [ahead, aside, _] = self.straight();
        if ahead.hypot(aside) < 1e-6 {
            unit([1.0, 0.0, -x / z])
        } else {
            unit([ahead, aside, -(ahead * x + aside * y) / z])
        }
    }

    /// Pulls the bends towards the straight way first the gun's, then the listener's, as far as
    /// all still see each other: 24 rays at most.
    fn pull_pair<L: Look>(&mut self, look: &mut L, i: usize) -> Result<Step, L::Error> {
        const TURNS: usize = 4;
        const HALVED: usize = 3;
        const CLOSE: f32 = 0.04;
        let Some(mut bends) = self.pair.bends else {
            return Ok(self.after_pair());
        };
        let (side, gun) = (i / 2, Some(self.gun));
        let from = [self.gun, self.listener][side];
        for _ in 0..HALVED {
            let hidden = &mut self.pair.hidden[side];
            if length(sub(*hidden, bends[side])) < CLOSE {
                break;
            }
            let point = middle(*hidden, bends[side]);
            if look.look(from, point, gun)?.is_none()
                && look.look(point, bends[1 - side], gun)?.is_none()
            {
                bends[side] = point;
            } else {
                *hidden = point;
            }
        }
        self.pair.bends = Some(bends);
        self.pair.opens = std::array::from_fn(|side| {
            /// So much along the wall tells which way, of all that it moved.
            const TELLS: f32 = 0.05;
            let [x, y, _] = sub(bends[side], self.pair.hidden[side]);
            let moved = [x, y, 0.0];
            let along_it = self.along_face(self.pair.normals[side]);
            let part = dot(moved, along_it);
            if part.abs() > TELLS * length(moved) {
                unit(along_it.map(|x| x * part.signum()))
            } else {
                unit(moved)
            }
        });
        Ok(if i + 1 < TURNS {
            Step::Pull(i + 1)
        } else {
            Step::Jambs(0)
        })
    }

    /// Where the gap ends that the way goes through at one of the bends, level
    /// away from its edge and then up: three rays a step.
    fn jambs<L: Look>(&mut self, look: &mut L, i: usize) -> Result<Step, L::Error> {
        /// A gap wider than this is as good as open, m.
        const WIDE: f32 = 3.0;
        const INTO_IT: f32 = 0.05;
        let Some([first, last]) = self.pair.bends else {
            return Ok(self.after_pair());
        };
        let (side, up, gun) = (i / 2, i % 2 == 1, Some(self.gun));
        let (from, bend, to) = [(self.gun, first, last), (first, last, self.listener)][side];
        let away = if up {
            [0.0, 0.0, 1.0]
        } else {
            self.pair.opens[side]
        };
        let hit = look.look(bend, along(bend, away, WIDE), gun)?;
        self.pair.jambs[side][usize::from(up)] = match hit {
            Some(hit) => {
                let past = along(hit.point, away, INTO_IT);
                let through = unit(sub(to, from));
                let faces =
                    |hit: Option<Hit>| hit.is_some_and(|h| dot(h.normal, through).abs() > 0.5);
                (faces(look.look(from, past, gun)?) || faces(look.look(to, past, gun)?))
                    .then_some(hit.point)
            }
            None => None,
        };
        Ok(if i < 3 {
            Step::Jambs(i + 1)
        } else {
            self.after_pair()
        })
    }

    /// Whether the ways round one edge are so much longer than the straight one
    /// that one round two may be louder, or there are none.
    fn is_a_detour(&self) -> bool {
        const DETOUR: f32 = 2.0;
        let near = length(sub(self.listener, self.gun)) + DETOUR;
        let over = self.over.map(|way| way.bend);
        !(self.beside.iter().chain(&over)).any(|way| self.long(*way) < near)
    }

    /// On with the way round one edge, if there is one.
    fn after_pair(&self) -> Step {
        match self.beside {
            Some(_) => Step::Tighten(0),
            None => Step::Edges(0),
        }
    }

    fn finish(&mut self) -> Step {
        self.looks += 1;
        Step::Done
    }

    fn look_straight<L: Look>(&mut self, look: &mut L) -> Result<Step, L::Error> {
        /// Nearer than this a gun in sight is in the same place, m.
        const BESIDE: f32 = 2.0;
        let Some(front) = look.look(self.listener, self.gun, Some(self.gun))? else {
            let same = matches!(
                self.before,
                Some(
                    Between::Nothing
                        | Between::Edges(_)
                        | Between::Opening { .. }
                        | Between::Behind { .. }
                )
            );
            let beside = length(sub(self.gun, self.listener)) < BESIDE;
            if beside {
                self.all = true;
            }
            return Ok(if beside || (same && !self.all) {
                Step::Done
            } else {
                self.all = true;
                Step::Outlook(0)
            });
        };
        let back = look.look(self.gun, self.listener, Some(self.gun))?;
        self.front = Some(Front::between(back.unwrap_or(front), front));
        if !self.all
            && let Some(Between::Wall { around, other, .. }) = self.before
            && self.still_leads(look, around)?
            && self.still_leads(look, other)?
        {
            return Ok(Step::Done);
        }
        self.all = true;
        Ok(Step::Over(0))
    }

    /// Whether a way round that was found last is still free: a little beside the
    /// corner, which itself hides as they move.
    fn still_leads<L: Look>(&self, look: &mut L, way: Option<Way>) -> Result<bool, L::Error> {
        const BESIDE: f32 = 0.3;
        let Some(Way {
            bend,
            beyond,
            second,
            ..
        }) = way
        else {
            return Ok(true);
        };
        if let Some(last) = second {
            let gun = Some(self.gun);
            return Ok(look.look(self.gun, bend, gun)?.is_none()
                && look.look(bend, last.bend, gun)?.is_none()
                && look.look(self.listener, last.bend, gun)?.is_none());
        }
        let outwards = unit(self.off_the_way(bend));
        let point = beyond.map_or(along(bend, outwards, BESIDE), |far| middle(bend, far));
        self.both_see(look, point)
    }

    /// How far the gun sees along `way`, m.
    fn clear<L: Look>(&self, look: &mut L, way: Vec3) -> Result<f32, L::Error> {
        let hit = look.look(self.gun, along(self.gun, way, FAR), Some(self.gun))?;
        Ok(hit.map_or(FAR, |hit| (hit.distance - OFF_THE_WALL).max(0.0)))
    }

    fn listener_sees<L: Look>(
        &self,
        look: &mut L,
        way: Vec3,
        clear: f32,
    ) -> Result<bool, L::Error> {
        if clear == 0.0 {
            // The first ray already went from the listener to the gun.
            return Ok(self.front.is_none());
        }
        let end = along(self.gun, way, clear);
        Ok(look.look(self.listener, end, Some(self.gun))?.is_none())
    }

    /// Whether what goes `clear` metres that way leaves the gun's place: some of
    /// that is in sight of the listener too, by the way out.
    fn leaves(&self, way: Vec3, clear: f32) -> bool {
        let out = match (self.front, self.beside) {
            (None, _) => along([0.0; 3], self.straight(), self.inside),
            (Some(_), Some(bend)) => sub(bend, self.gun),
            (Some(_), None) => return true,
        };
        clear * dot(way, out) > dot(out, out)
    }

    fn both_see<L: Look>(&self, look: &mut L, point: Vec3) -> Result<bool, L::Error> {
        let gun = Some(self.gun);
        Ok(look.look(self.listener, point, gun)?.is_none()
            && look.look(self.gun, point, gun)?.is_none())
    }

    /// The part of the angle from way `i` to the next in which the gun's sound
    /// gets to something the listener sees.
    fn reached_after<L: Look>(&self, look: &mut L, i: usize) -> Result<f32, L::Error> {
        let there = |i: usize| {
            self.reached[i] && self.leaves(self.theirs.way(i as f32), self.theirs.clear[i])
        };
        let here = there(i);
        if here == there((i + 1) % WAYS_OUT) {
            return Ok(f32::from(u8::from(here)));
        }
        let (mut same, mut other) = (0.0, 1.0);
        self.halve(look, 3, |part| i as f32 + part, here, &mut same, &mut other)?;
        let edge = 0.5 * (same + other);
        Ok(if here { edge } else { 1.0 - edge })
    }

    /// Closes in on where what the listener sees of the gun's surroundings
    /// changes between `same`, where it is `here`, and `other`.
    fn halve<L: Look>(
        &self,
        look: &mut L,
        times: usize,
        index: impl Fn(f32) -> f32,
        here: bool,
        same: &mut f32,
        other: &mut f32,
    ) -> Result<(), L::Error> {
        for _ in 0..times {
            let half = 0.5 * (*same + *other);
            let way = self.theirs.way(index(half));
            let clear = self.clear(look, way)?;
            let gets_there = self.leaves(way, clear) && self.listener_sees(look, way, clear)?;
            if gets_there == here {
                *same = half;
            } else {
                *other = half;
            }
        }
        Ok(())
    }

    /// Where both see something the gun has the opening in sight, too: as close to
    /// the listener on the way there as the gun still sees.
    fn nearest_in_sight<L: Look>(&self, look: &mut L) -> Result<Option<Vec3>, L::Error> {
        const HALVINGS: usize = 7;
        let ends = (0..WAYS_OUT)
            .filter(|i| self.reached[*i])
            .map(|i| along(self.gun, self.theirs.way(i as f32), self.theirs.clear[i]));
        let Some(end) = ends.min_by(|a, b| self.long(*a).total_cmp(&self.long(*b))) else {
            return Ok(None);
        };
        let way = sub(end, self.listener);
        let (mut hidden, mut seen) = (0.0, 1.0);
        for _ in 0..HALVINGS {
            let half = 0.5 * (hidden + seen);
            let point = along(self.listener, way, half);
            if look.look(self.gun, point, Some(self.gun))?.is_none() {
                seen = half;
            } else {
                hidden = half;
            }
        }
        Ok(Some(along(self.listener, way, seen)))
    }

    /// Whether there is a gap in the wall [`GAPS`]`[i]` to the left or right of
    /// where the straight way meets it: narrower ones than what is between two of
    /// the ways that were looked.
    fn gap_beside<L: Look>(&self, look: &mut L, i: usize) -> Result<Option<Vec3>, L::Error> {
        let [x, y, _] = self.straight();
        for sign in [1.0, -1.0] {
            let point = self.off_the_front(unit([-y, x, 0.0]).map(|x| sign * GAPS[i] * x));
            let is_known = (self.beside).is_some_and(|b| self.long(b) <= self.long(point));
            if !is_known && self.both_see(look, point)? {
                return Ok(Some(point));
            }
        }
        Ok(None)
    }

    /// Pulls the bend towards the straight line as far as both ends see it, and
    /// tells whether it is as close as matters.
    fn tighten<L: Look>(&mut self, look: &mut L) -> Result<bool, L::Error> {
        const HALVINGS: usize = 4;
        const CLOSE: f32 = 0.02;
        let Some(bend) = self.beside else {
            return Ok(true);
        };
        let straight = sub(self.gun, self.listener);
        let part = dot(sub(bend, self.listener), straight) / dot(straight, straight).max(1e-6);
        let pull = sub(along(self.listener, straight, part.clamp(0.05, 0.95)), bend);
        let far_off = length(pull);
        let (mut near, mut far) = (0.0, self.pulled);
        for _ in 0..HALVINGS {
            if (far - near) * far_off < CLOSE {
                break;
            }
            let half = 0.5 * (near + far);
            if self.both_see(look, along(bend, pull, half))? {
                near = half;
            } else {
                far = half;
            }
        }
        self.beside = Some(along(bend, pull, near));
        // Of the way that is left.
        self.pulled = ((far - near) / (1.0 - near).max(1e-3)).min(1.0);
        Ok((far - near) * far_off < CLOSE)
    }

    /// How far the way there is below the straight one, m.
    fn below(&self, bend: Vec3) -> f32 {
        let straight = sub(self.gun, self.listener);
        let [x, y, _] = straight;
        let [dx, dy, dz] = sub(bend, self.listener);
        let part = (dx * x + dy * y) / (x * x + y * y).max(1e-6);
        part * straight[2] - dz
    }

    fn is_more_upright(&self, bend: Vec3) -> bool {
        let aside = self.aside(bend);
        length(self.off_the_way(bend)) > aside.abs() * std::f32::consts::SQRT_2
    }

    /// Brings a way that leads by below or above the straight one closer to it,
    /// sideways or up and down, as far as both see it: straight towards it one edge of a window stops
    /// it where only the other would have to.
    fn pull_along<L: Look>(&mut self, look: &mut L, axis: usize) -> Result<(), L::Error> {
        const HALVINGS: usize = 3;
        const CLOSE: f32 = 0.02;
        let Some(bend) = self.beside.filter(|bend| self.below(*bend).abs() > CLOSE) else {
            return Ok(());
        };
        let [x, y, _] = self.straight();
        let pull = if axis == 0 {
            unit([-y, x, 0.0]).map(|x| -self.aside(bend) * x)
        } else {
            [0.0, 0.0, self.below(bend)]
        };
        if length(pull) < CLOSE {
            return Ok(());
        }
        let (mut near, mut far, mut next) = (0.0, 1.0, 1.0);
        for _ in 0..=HALVINGS {
            if self.both_see(look, along(bend, pull, next))? {
                near = next;
            } else {
                far = next;
            }
            if near == far {
                break;
            }
            next = 0.5 * (near + far);
        }
        self.beside = Some(along(bend, pull, near));
        Ok(())
    }

    fn up_across(&self) -> Option<Vec3> {
        const LEVEL_ENOUGH: f32 = 0.1;
        let straight = self.straight();
        let up = along([0.0, 0.0, 1.0], straight, -straight[2]);
        (length(up) > LEVEL_ENOUGH).then_some(up)
    }

    /// `metres` from the way beside the wall, off the straight one.
    fn aside_of_the_way(&self, metres: f32) -> Option<Vec3> {
        let bend = self.beside?;
        if self.is_more_upright(bend) {
            // Square to the way, which may be steep.
            let off = if let Some(up) = self.up_across() {
                along([0.0; 3], up, -self.below(bend).signum())
            } else {
                self.off_the_way(bend)
            };
            return Some(along(bend, unit(off), metres));
        }
        let [x, y, _] = self.straight();
        let left = self.aside(bend).signum();
        Some(along(bend, unit([-y, x, 0.0]), left * metres))
    }

    /// In a window's corner the way goes by two edges, and what is looked for along
    /// one must not graze it.
    fn off_the_other_edge(&self) -> Vec3 {
        const OFF: f32 = 0.05;
        let Some(bend) = self.beside else {
            return [0.0; 3];
        };
        let is_upright = self.is_more_upright(bend);
        let off = if is_upright {
            self.aside(bend)
        } else {
            -self.below(bend)
        };
        if off.abs() < OFF {
            return [0.0; 3];
        }
        let away = if is_upright { [0, 1] } else { [3, 2] };
        self.towards(away[usize::from(off < 0.0)]).map(|x| OFF * x)
    }

    fn is_free_aside<L: Look>(&self, look: &mut L, metres: f32) -> Result<bool, L::Error> {
        let point = self.aside_of_the_way(metres).unwrap_or(self.gun);
        self.both_see(look, along(point, self.off_the_other_edge(), 1.0))
    }

    /// Whether a way on the other side is another than the first: something is
    /// between the two, and not only a corner by a hair.
    fn is_apart<L: Look>(&self, look: &mut L, other: Vec3) -> Result<bool, L::Error> {
        let Some(first) = self.first else {
            return Ok(true);
        };
        let [here, there] = [first.bend, other].map(|bend| self.aside(bend).abs());
        let part = here / (here + there).max(1e-6);
        let between = along(first.bend, sub(other, first.bend), part);
        Ok(!self.both_see(look, between)? && self.goes_on_aside(look, other)?)
    }

    /// Whether it is as free a little farther off the straight way: right beside
    /// that a corner may be in between by a hair.
    fn goes_on_aside<L: Look>(&self, look: &mut L, bend: Vec3) -> Result<bool, L::Error> {
        let aside = self.towards(usize::from(self.aside(bend) < 0.0));
        self.both_see(look, along(bend, aside, OFF_THE_WALL))
    }

    /// Slides the bend along the way towards the gun, or the listener, as far as
    /// the other still sees it: from anywhere on the way to the corner itself. No
    /// farther than the wall, as right beside a corner they see on past it.
    fn slide<L: Look>(&mut self, look: &mut L, end: usize) -> Result<(), L::Error> {
        const HALVINGS: usize = 7;
        let Some(bend) = self.beside else {
            return Ok(());
        };
        let [to, from] = match end {
            0 => [self.gun, self.listener],
            _ => [self.listener, self.gun],
        };
        let way = sub(to, bend);
        let wall = self.front.map_or(bend, |front| front.middle);
        let last = dot(sub(wall, bend), way) / dot(way, way).max(1e-6);
        if last <= 0.0 {
            return Ok(());
        }
        let (mut near, mut far) = (0.0, last.min(1.0));
        for _ in 0..HALVINGS {
            let half = 0.5 * (near + far);
            if look
                .look(from, along(bend, way, half), Some(self.gun))?
                .is_none()
            {
                near = half;
            } else {
                far = half;
            }
        }
        self.beside = Some(along(bend, way, near));
        Ok(())
    }

    /// Between which two distances from its middle the gap ends across the way
    /// beside the wall. A floor and a ceiling are no end of it.
    fn frame_beside<L: Look>(
        &self,
        look: &mut L,
        side: usize,
    ) -> Result<Option<[f32; 2]>, L::Error> {
        const LOOKED: [f32; 2] = [0.65, OPENS];
        let mut free = 0.0;
        for metres in LOOKED {
            let Some(point) = self.in_the_frame(side, metres) else {
                break;
            };
            if let Some(hit) = self.hidden(look, point)? {
                let is_end = self.is_an_end(look, hit, point)?;
                return Ok(is_end.then_some([free, metres]));
            }
            free = metres;
        }
        Ok(None)
    }

    fn close_in_on_frame<L: Look>(&mut self, look: &mut L, side: usize) -> Result<(), L::Error> {
        const HALVINGS: usize = 4;
        let Some([mut free, mut shut]) = self.frame[side] else {
            return Ok(());
        };
        for _ in 0..HALVINGS {
            let half = 0.5 * (free + shut);
            let Some(point) = self.in_the_frame(side, half) else {
                break;
            };
            if self.hidden(look, point)?.is_none() {
                free = half;
            } else {
                shut = half;
            }
        }
        self.frame[side] = Some([free, shut]);
        Ok(())
    }

    fn in_the_frame(&self, side: usize, metres: f32) -> Option<Vec3> {
        let middle = self.gap_middle().or_else(|| self.aside_of_the_way(0.3))?;
        Some(along(middle, self.across_the_gap(side)?, metres))
    }

    /// Whether what hides `point` is where a gap ends, not a floor or ceiling that
    /// goes on along the way: that hides it from both.
    fn is_an_end<L: Look>(&self, look: &mut L, hit: Hit, point: Vec3) -> Result<bool, L::Error> {
        let goes_on = |hit: Hit| dot(hit.normal, self.straight()).abs() < 0.5;
        if !goes_on(hit) {
            return Ok(true);
        }
        let from_gun = look.look(self.gun, point, Some(self.gun))?;
        let from_listener = look.look(self.listener, point, Some(self.gun))?;
        Ok(![from_gun, from_listener]
            .into_iter()
            .all(|hit| hit.is_some_and(goes_on)))
    }

    /// What hides a point from either.
    fn hidden<L: Look>(&self, look: &mut L, point: Vec3) -> Result<Option<Hit>, L::Error> {
        let gun = Some(self.gun);
        Ok(match look.look(self.listener, point, gun)? {
            None => look.look(self.gun, point, gun)?,
            hit => hit,
        })
    }

    /// How far to the left of the line from the gun to the listener a point is,
    /// seen from above, m.
    fn aside(&self, point: Vec3) -> f32 {
        let ([x, y, _], [dx, dy, _]) = (self.straight(), sub(point, self.gun));
        (x * dy - y * dx) / x.hypot(y).max(1e-3)
    }

    /// Sound goes round both sides of a pillar: a way there on the side that
    /// [`Self::beside`] is not, or the one found last time.
    fn other_side<L: Look>(
        &self,
        look: &mut L,
        view: &Outlook<LEVEL>,
    ) -> Result<Option<Vec3>, L::Error> {
        let Some(first) = self.beside else {
            return Ok(None);
        };
        let side = self.aside(first).signum();
        let there = |point: &Vec3| self.aside(*point) * side < 0.0;
        let mut found: Option<Vec3> = None;
        for bend in [
            meet_where(view, &self.theirs, there),
            self.last_other.filter(there),
            // They change places as one passes by.
            self.last_beside.filter(there),
        ] {
            if let Some(bend) = bend
                && found.is_none_or(|b| self.long(bend) < self.long(b))
                && self.both_see(look, bend)?
            {
                found = Some(bend);
            }
        }
        Ok(found)
    }

    /// The edge of what reaches to near the free way from the left, the right,
    /// below or above: nearer than it takes to let the deepest band by whole.
    fn edge_beside<L: Look>(
        &mut self,
        look: &mut L,
        side: usize,
    ) -> Result<Option<Vec3>, L::Error> {
        /// Of the farthest that matters, where something is looked for: what is
        /// thinner than the next is missed.
        const LOOKED: [f32; 3] = [1.0, 0.4, 0.15];
        for part in LOOKED {
            let Some(hit) = self.hit_beside(look, side, part)? else {
                continue;
            };
            // A wall along the way hides nothing: it throws the sound back.
            let is_along = dot(hit.normal, self.straight()).abs() < 0.5;
            self.edge = [0.0, part];
            return Ok((!is_along).then_some(hit.point));
        }
        Ok(None)
    }

    /// Finds that edge more closely.
    fn close_in<L: Look>(&mut self, look: &mut L, side: usize) -> Result<(), L::Error> {
        const HALVINGS: usize = 4;
        for _ in 0..HALVINGS {
            let half = 0.5 * (self.edge[0] + self.edge[1]);
            match self.hit_beside(look, side, half)? {
                Some(hit) => {
                    self.edge[1] = half;
                    self.close[side] = Some(hit.point);
                }
                None => self.edge[0] = half,
            }
        }
        // It ends between the last two.
        self.close[side] = self.close[side].map(|hit| {
            let ahead = dot(sub(hit, self.gun), self.straight());
            let on_the_way = along(self.gun, self.straight(), ahead);
            let part = 0.5 * (self.edge[0] + self.edge[1]) / self.edge[1];
            along(on_the_way, sub(hit, on_the_way), part)
        });
        Ok(())
    }

    /// What hides a point beside the middle of the free way from either: `part`
    /// of the farthest off that matters.
    fn hit_beside<L: Look>(
        &self,
        look: &mut L,
        side: usize,
        part: f32,
    ) -> Result<Option<Hit>, L::Error> {
        /// How much longer the way by there is than the free one, m.
        const LONGER: f32 = 0.2;
        let apart = length(sub(self.listener, self.gun));
        let middle = along(self.gun, self.straight(), 0.5 * apart);
        let off = part * (0.5 * LONGER * apart).sqrt();
        self.hidden(look, along(middle, self.towards(side), off))
    }

    fn after_side(&mut self, side: usize) -> Step {
        if side + 1 < self.close.len() {
            Step::Close(side + 1)
        } else {
            self.finish()
        }
    }

    /// How much the listener of a gun in sight is in the same place, 0 to 1.
    fn together(&self) -> f32 {
        let seen = self.reached.iter().filter(|r| **r).count() as f32 / WAYS_OUT as f32;
        ((seen - ELSEWHERE) / (TOGETHER - ELSEWHERE)).clamp(0.0, 1.0)
    }

    /// What comes next for a gun in sight.
    fn apart(&mut self) -> Step {
        if self.together() == 1.0 {
            return Step::Behind;
        }
        self.inside = 0.0;
        Step::Mouth(0)
    }

    /// The index, as the gun's ways are counted, of the way to the listener.
    fn index_ahead(&self) -> f32 {
        let [x, y, _] = self.straight();
        (y.atan2(x) / TAU * WAYS_OUT as f32 - self.theirs.turned).rem_euclid(WAYS_OUT as f32)
    }

    /// The first ways off the line of sight, on the side `sign`, that lead to
    /// nothing the listener sees.
    fn unseen(&self, sign: f32) -> impl Iterator<Item = usize> {
        let ahead = self.index_ahead();
        (0..WAYS_OUT / 4)
            .map(move |i| {
                let first = if sign > 0.0 {
                    ahead.ceil()
                } else {
                    ahead.floor()
                };
                (first + sign * i as f32).rem_euclid(WAYS_OUT as f32) as usize % WAYS_OUT
            })
            .filter(|i| !self.reached[*i])
    }

    /// The gun's place ends where, on the way to the listener, the wall beside
    /// the opening gets out of sight.
    fn find_mouth<L: Look>(&mut self, look: &mut L, i: usize) -> Result<Step, L::Error> {
        const HALVINGS: usize = 6;
        const WALLS: usize = 4;
        let wall = self.unseen([1.0, -1.0][i % 2]).nth(i / 2);
        if let Some(wall) = wall {
            let point = along(
                self.gun,
                self.theirs.way(wall as f32),
                self.theirs.clear[wall],
            );
            let straight = self.straight();
            let apart = length(sub(self.listener, self.gun));
            let last = if self.inside > 0.0 {
                self.inside
            } else {
                apart
            };
            let (mut near, mut far) = (0.0, last);
            // Seldom does another wall end nearer than the first.
            let mut next = 0.95 * far;
            for halving in 0..=HALVINGS {
                let from = along(self.gun, straight, next);
                if look.look(from, point, Some(self.gun))?.is_some() {
                    far = next;
                } else if halving == 0 {
                    break;
                } else {
                    near = next;
                }
                next = 0.5 * (near + far);
            }
            if far < last {
                self.inside = (0.5 * (near + far)).max(2.0 * OFF_THE_WALL);
            }
        }
        Ok(if i + 1 < WALLS {
            Step::Mouth(i + 1)
        } else if self.inside > 0.0 {
            Step::Side(0)
        } else {
            Step::Behind
        })
    }

    /// Whether the gun does not see what the listener sees behind them, for a wall
    /// close by on either hand: they stand at a door.
    fn look_behind<L: Look>(
        &mut self,
        look: &mut L,
        view: &Outlook<LEVEL>,
    ) -> Result<Step, L::Error> {
        /// How far they may be past the door, or before it, m.
        const NEAR: [f32; 2] = [0.4, BEFORE_A_DOOR];
        /// Of what is far off only the way there counts, m.
        const SEEN: f32 = 8.0;
        /// So near to it they end on the face of the wall, m.
        const FACE: f32 = 2.0 * OFF_THE_WALL;
        const MORE: f32 = 0.3;
        let straight = self.straight();
        let ahead = |point: Vec3| dot(sub(point, self.gun), straight);
        let apart = length(sub(self.listener, self.gun));
        let mut seen: [Option<(Vec3, Option<Hit>)>; LEVEL] = [None; LEVEL];
        for (i, seen) in seen.iter_mut().enumerate() {
            let way = view.way(i as f32);
            if dot(way, straight) > 0.2 {
                let point = along(self.listener, way, view.clear[i].min(SEEN));
                *seen = Some((point, look.look(self.gun, point, Some(self.gun))?));
            }
        }
        let is_wall = |hit: &&Hit| {
            let off = ahead(hit.point) - apart;
            dot(hit.normal, straight) < -0.5 && (-NEAR[0]..NEAR[1]).contains(&off)
        };
        let walls = seen.iter().flatten().filter_map(|(_, hit)| hit.as_ref());
        let nearest = |a: &&Hit, b: &&Hit| ahead(a.point).total_cmp(&ahead(b.point));
        let wall = match walls.filter(is_wall).min_by(nearest) {
            Some(wall) => Some(*wall),
            None => self.wall_behind(look, view)?.filter(|hit| is_wall(&hit)),
        };
        let Some(wall) = wall else {
            return Ok(Step::Close(0));
        };
        let inside = ahead(wall.point) + 0.5 * OFF_THE_WALL;
        // How far to either side of the straight way they still see each other's
        // there, and no more.
        // Where the listener sees the wall itself, not one along the way.
        let is_there = |i: usize| {
            (seen[i % LEVEL]).is_some_and(|(p, _)| (0.0..FACE).contains(&(inside - ahead(p))))
        };
        let across = |(i, seen): (usize, &Option<(Vec3, Option<Hit>)>)| {
            let (point, hit) = (*seen)?;
            let part = inside / ahead(point);
            if part < 1.0 {
                let there = along(self.gun, sub(point, self.gun), part);
                return Some((self.aside(there), hit.is_none()));
            }
            let is_face = is_there(i) && (is_there(i + 1) || is_there(i + LEVEL - 1));
            is_face.then(|| (self.aside(point), false))
        };
        let across = || seen.iter().enumerate().filter_map(across);
        let posts = [1.0, -1.0].map(|side| {
            let there = |is_free: bool| {
                across()
                    .filter(move |(aside, free)| *free == is_free && aside * side >= 0.0)
                    .map(|(aside, _)| aside.abs())
            };
            let shut = there(false).fold(f32::INFINITY, f32::min);
            // Past the post is another opening, if any.
            let free = there(true)
                .filter(|aside| *aside < shut)
                .fold(0.0, f32::max);
            [free, shut]
        });
        let [left, right] = posts.map(|[_, shut]| shut);
        let is_open = across().any(|(aside, free)| free && -right < aside && aside < left);
        if !is_open || !left.is_finite() || !right.is_finite() {
            return Ok(Step::Close(0));
        }
        // A passage as wide as where they stand is no door, whatever juts into it.
        let wide: f32 = posts.iter().map(|[free, shut]| 0.5 * (free + shut)).sum();
        let beside = [1.0, -1.0].map(|side| {
            (0..LEVEL)
                .filter(|i| dot(view.way(*i as f32), straight).abs() < 0.4)
                .map(|i| along(self.listener, view.way(i as f32), view.clear[i]))
                .filter(|end| ahead(*end) < inside - FACE)
                .map(|end| side * self.aside(end))
                .filter(|aside| *aside > 0.0)
                .fold(f32::INFINITY, f32::min)
        });
        if beside[0] + beside[1] < wide + MORE {
            return Ok(Step::Close(0));
        }
        let [x, y, _] = wall.normal;
        self.leads = Some(unit([-x, -y, 0.0]));
        self.inside = inside;
        self.posts[..2].copy_from_slice(&posts.map(Some));
        Ok(Step::Post(0))
    }

    /// What stands nearest to the listener on the side away from the gun, as the
    /// gun sees it: in front of a door the wall that the door is in.
    fn wall_behind<L: Look>(
        &self,
        look: &mut L,
        view: &Outlook<LEVEL>,
    ) -> Result<Option<Hit>, L::Error> {
        const INTO: f32 = 0.3;
        let straight = self.straight();
        let off = |i: &usize| view.clear[*i] * dot(view.way(*i as f32), straight);
        let nearest = (0..LEVEL)
            .filter(|i| dot(view.way(*i as f32), straight) > 0.35)
            .min_by(|a, b| off(a).total_cmp(&off(b)));
        let Some(i) = nearest else {
            return Ok(None);
        };
        let point = along(self.listener, view.way(i as f32), view.clear[i] + INTO);
        look.look(self.gun, point, Some(self.gun))
    }

    fn after_post(&mut self, side: usize) -> Step {
        /// Narrower than this it is no more than a way round the wall, as any, m.
        const SLIT: f32 = 0.25;
        let half = |post: Option<[f32; 2]>| post.map(|[free, shut]| 0.5 * (free + shut));
        let wide = half(self.posts[0]).zip(half(self.posts[1]));
        if side == 1 && wide.is_some_and(|(left, right)| left + right < SLIT) {
            Step::Slit
        } else if side + 1 < self.posts.len() {
            Step::Post(side + 1)
        } else {
            self.finish()
        }
    }

    /// The wall that a slit is in, from either side: seen aslant, each may see it
    /// by another edge.
    fn beside_the_slit<L: Look>(&mut self, look: &mut L) -> Result<Step, L::Error> {
        const INTO: f32 = 0.05;
        /// What is thinner has more of them beside, as a fence has, m.
        const WALL: f32 = 0.15;
        let apart = length(sub(self.listener, self.gun));
        let mut faces = [None; 2];
        for (face, from) in faces.iter_mut().zip([self.gun, self.listener]) {
            for side in 0..2 {
                let shut = self.posts[side].map_or(0.0, |[_, shut]| shut);
                let way = unit(sub(self.in_the_opening(side, shut + INTO), from));
                *face = face.or(look.look(from, along(from, way, apart), Some(self.gun))?);
            }
        }
        let [Some(theirs), Some(ours)] = faces else {
            return Ok(Step::Post(2));
        };
        let front = Front::between(theirs, ours);
        if front.thickness < WALL {
            return Ok(Step::Post(2));
        }
        (self.front, self.shared, self.is_a_slit) = (Some(front), 0.0, true);
        Ok(Step::Over(0))
    }

    /// The way beside the wall that was found last, from a little higher or lower:
    /// it may have led by the corner of a window.
    fn by_the_last<L: Look>(&self, look: &mut L, last: Vec3) -> Result<Option<Vec3>, L::Error> {
        for up in [-0.1, 0.1] {
            let point = along(last, [0.0, 0.0, 1.0], up);
            if self.both_see(look, point)? {
                return Ok(Some(point));
            }
        }
        Ok(None)
    }

    /// What hides a point `metres` from the middle of the opening, to the left,
    /// the right, below or above.
    fn hit_in_the_opening<L: Look>(
        &self,
        look: &mut L,
        side: usize,
        metres: f32,
    ) -> Result<Option<Hit>, L::Error> {
        self.hidden(look, self.in_the_opening(side, metres))
    }

    fn in_the_opening(&self, side: usize, metres: f32) -> Vec3 {
        let mut middle = along(self.gun, self.straight(), self.inside);
        if side >= 2 {
            // The straight way may pass right by a post.
            let [left, right] = [0, 1]
                .map(|side| self.posts[side].map_or(OPENS, |[free, shut]| 0.5 * (free + shut)));
            middle = along(middle, self.towards(0), 0.5 * (left - right));
        }
        along(middle, self.towards(side), metres)
    }

    /// Between which two distances from its middle a narrow opening ends on a
    /// side. A floor and a ceiling are no end of it: they go on along the way.
    fn post_beside<L: Look>(
        &self,
        look: &mut L,
        side: usize,
    ) -> Result<Option<[f32; 2]>, L::Error> {
        const LOOKED: [f32; 4] = [0.3, 0.65, 1.0, OPENS];
        let mut free = 0.0;
        for metres in LOOKED {
            if let Some(hit) = self.hit_in_the_opening(look, side, metres)? {
                let point = self.in_the_opening(side, metres);
                let is_end = side < 2 || self.is_an_end(look, hit, point)?;
                return Ok(is_end.then_some([free, metres]));
            }
            free = metres;
        }
        Ok(None)
    }

    /// Finds out to a few centimetres how far a narrow opening reaches to a side.
    fn close_in_on_post<L: Look>(&mut self, look: &mut L, side: usize) -> Result<(), L::Error> {
        const HALVINGS: usize = 3;
        let Some([mut free, mut shut]) = self.posts[side] else {
            return Ok(());
        };
        for _ in 0..HALVINGS {
            let half = 0.5 * (free + shut);
            if self.hit_in_the_opening(look, side, half)?.is_none() {
                free = half;
            } else {
                shut = half;
            }
        }
        self.posts[side] = Some([free, shut]);
        Ok(())
    }

    /// How far the opening reaches from the line of sight to the side `sign`, as
    /// an angle.
    fn reach<L: Look>(&self, look: &mut L, sign: f32) -> Result<f32, L::Error> {
        let ahead = self.index_ahead();
        let first = if sign > 0.0 {
            ahead.ceil()
        } else {
            ahead.floor()
        };
        let mut last = 0.0;
        for i in 0..WAYS_OUT / 4 {
            let off = (first - ahead).abs() + i as f32;
            let way = (first + sign * i as f32).rem_euclid(WAYS_OUT as f32) as usize % WAYS_OUT;
            if self.reached[way] && self.leaves(self.theirs.way(way as f32), self.theirs.clear[way])
            {
                last = off;
                continue;
            }
            let mut beyond = off;
            self.halve(
                look,
                4,
                |off| ahead + sign * off,
                true,
                &mut last,
                &mut beyond,
            )?;
            last = 0.5 * (last + beyond);
            break;
        }
        Ok(last * TAU / WAYS_OUT as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acoustics::{level, round_both, through};
    use crate::scene::past_the_edges;

    /// Walls, all as `high`, seen from above.
    #[derive(Clone)]
    struct Plan {
        walls: Vec<[f32; 4]>,
        /// Solid ones, from and to along x, y and z.
        blocks: Vec<[[f32; 2]; 3]>,
        /// A hole in all of them: from and to where it goes along x, and up.
        window: Option<[f32; 4]>,
        high: f32,
        rays: usize,
    }

    /// Where on the way, which goes `way` from `from`, a block begins, and the
    /// side it meets.
    fn into(block: &[[f32; 2]; 3], from: Vec3, way: Vec3) -> Option<(f32, Vec3)> {
        let (mut first, mut last, mut side) = (0.0, 1.0, [0.0; 3]);
        for axis in 0..3 {
            let mut at = block[axis].map(|end| (end - from[axis]) / way[axis]);
            if way[axis] == 0.0 {
                if !(block[axis][0]..=block[axis][1]).contains(&from[axis]) {
                    return None;
                }
                continue;
            }
            at.sort_by(f32::total_cmp);
            if at[0] > first {
                first = at[0];
                side = [0.0; 3];
                side[axis] = -way[axis].signum();
            }
            last = at[1].min(last);
        }
        (first > 1e-5 && first < last).then_some((first, side))
    }

    impl Look for Plan {
        type Error = ();

        fn look(&mut self, from: Vec3, to: Vec3, _: Option<Vec3>) -> Result<Option<Hit>, ()> {
            self.rays += 1;
            let way = sub(to, from);
            let nearest = self
                .walls
                .iter()
                .filter_map(|[ax, ay, bx, by]| {
                    let (wx, wy) = (bx - ax, by - ay);
                    let turn = way[0] * wy - way[1] * wx;
                    let (dx, dy) = (ax - from[0], ay - from[1]);
                    let on = (dx * wy - dy * wx) / turn;
                    let part = (dx * way[1] - dy * way[0]) / turn;
                    let [x, _, z] = along(from, way, on);
                    let is_window = (self.window).is_some_and(|[left, right, sill, lintel]| {
                        (left..right).contains(&x) && (sill..lintel).contains(&z)
                    });
                    let under = z < self.high && !is_window;
                    (turn != 0.0
                        && under
                        && (1e-5..=1.0).contains(&on)
                        && (0.0..=1.0).contains(&part))
                    .then_some((on, [-wy, wx, 0.0]))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0));
            let blocks = (self.blocks.iter()).filter_map(|block| into(block, from, way));
            let nearest = (nearest.into_iter().chain(blocks)).min_by(|a, b| a.0.total_cmp(&b.0));
            Ok(nearest.map(|(on, normal)| Hit {
                distance: on * length(way),
                point: along(from, way, on),
                normal: unit(normal.map(|x| -x * dot(normal, way).signum())),
                material: Material::Brick,
            }))
        }
    }

    impl Plan {
        /// A room from -`half` to `half` and from y = 5 on, `deep` metres, with a
        /// door `wide` in the middle of the wall towards the listener.
        fn room(half: f32, deep: f32, wide: f32) -> Self {
            let (door, end) = (0.5 * wide, 5.0 + deep);
            let mut walls = vec![
                [-half, 5.0, -half, end],
                [half, 5.0, half, end],
                [-half, end, half, end],
            ];
            for y in [5.0, 4.8] {
                walls.push([-half, y, -door, y]);
                walls.push([door, y, half, y]);
            }
            walls.push([-door, 4.8, -door, 5.0]);
            walls.push([door, 4.8, door, 5.0]);
            Self {
                window: None,
                blocks: vec![],
                walls,
                high: f32::INFINITY,
                rays: 0,
            }
        }

        fn view(&mut self, from: Vec3) -> Outlook<LEVEL> {
            Outlook {
                from,
                turned: 0.0,
                clear: std::array::from_fn(|i| {
                    let end = along(from, level(i, 0.0), FAR);
                    let hit = self.look(from, end, None).unwrap();
                    hit.map_or(FAR, |h| h.distance) - OFF_THE_WALL
                }),
            }
        }

        fn search(&mut self, search: &mut Search) -> Between {
            let view = self.view(search.listener);
            while !search.done() {
                let before = self.rays;
                search.step(self, &view).unwrap();
                assert!(self.rays - before <= 8, "{} rays", self.rays - before);
            }
            search.found().unwrap()
        }

        fn between(&mut self, gun: Vec3, listener: Vec3) -> Between {
            self.search(&mut Search::new(gun, listener))
        }
    }

    #[test]
    fn a_gun_seen_through_a_door_is_in_another_place() {
        for (gun, listener) in [
            ([0.0, 9.0, 0.0], [0.0, -5.0, 0.0]),
            ([0.3, 14.0, 0.0], [0.2, -12.0, 0.0]),
            ([1.5, 9.0, 0.0], [-1.2, 0.0, 0.0]),
        ] {
            let mut plan = Plan::room(4.0, 12.0, 1.4);
            let Between::Opening {
                at, wide, shared, ..
            } = plan.between(gun, listener)
            else {
                panic!("{gun:?} is in sight in another room");
            };
            assert!((at[1] - 4.9).abs() < 0.6, "{at:?}");
            assert!(at[0].abs() < 0.5, "{at:?}");
            assert!((0.9..2.0).contains(&wide), "{wide}");
            assert!((0.01..0.12).contains(&shared), "{shared}");
        }
    }

    #[test]
    fn a_gun_in_the_same_place_is_not() {
        let mut hall = Plan::room(6.0, 40.0, 1.0);
        let same = hall.between([2.0, 40.0, 0.0], [-1.0, 8.0, 0.0]);
        assert!(matches!(same, Between::Nothing), "{same:?}");
        let mut field = Plan {
            window: None,
            blocks: vec![],
            walls: vec![],
            high: f32::INFINITY,
            rays: 0,
        };
        let same = field.between([0.0, 150.0, 0.0], [0.0; 3]);
        assert!(matches!(same, Between::Nothing), "{same:?}");
        let mut street = Plan {
            window: None,
            blocks: vec![],
            walls: vec![[-9.0, -200.0, -9.0, 200.0], [9.0, -200.0, 9.0, 200.0]],
            high: f32::INFINITY,
            rays: 0,
        };
        let same = street.between([3.0, 80.0, 0.0], [-3.0, 0.0, 0.0]);
        assert!(matches!(same, Between::Nothing), "{same:?}");
    }

    /// Right in the door there is no telling the two places apart, and what is
    /// said just before that is of the door, not of all there is.
    #[test]
    fn a_gun_that_walks_out_through_a_door_is_heard_out_of_the_door() {
        let mut plan = Plan::room(6.0, 14.0, 1.4);
        for y in [9.0, 7.0, 6.0, 5.4, 5.1, 5.0, 4.9, 4.7, 4.0, 2.0] {
            match plan.between([0.0, y, 0.0], [0.0, -5.0, 0.0]) {
                Between::Nothing => assert!(y < 5.3, "{y}"),
                Between::Opening { at, wide, .. } => {
                    assert!(
                        (4.3..5.6).contains(&at[1]) && wide < 3.0,
                        "{y}: {at:?} {wide}"
                    );
                }
                wall => panic!("{y}: {wall:?}"),
            }
        }
    }

    /// A camera that follows whoever leaves a room is the last to go out by the
    /// door: until it is well past that, what rings behind it is another place.
    #[test]
    fn a_listener_who_backs_through_a_door_is_never_in_both_places() {
        let mut plan = Plan::room(6.0, 14.0, 1.4);
        for listener in [6.0, 5.3, 5.1, 4.95, 4.9, 4.85, 4.7, 4.5, 4.2] {
            let found = plan.between([0.1, listener - 3.6, 0.0], [0.1, listener, 0.0]);
            let (Between::Opening { at, wide, .. } | Between::Behind { at, wide, .. }) = found
            else {
                panic!("{listener}: {found:?}");
            };
            assert!((at[1] - 4.9).abs() < 0.3, "{listener}: {at:?}");
            assert!((1.1..1.7).contains(&wide), "{listener}: {wide}");
            assert_eq!(
                matches!(found, Between::Behind { .. }),
                listener < 5.05,
                "{listener}"
            );
        }
    }

    /// Two doors on, a gun seen by a hand's breadth between their posts is heard
    /// by all of them.
    #[test]
    fn a_slit_between_posts_is_not_the_only_way() {
        let wall = |x: f32, y: [f32; 2]| [[x - 0.1, x + 0.1], y, [-1.5, 1.5]];
        let gaps = [[-12.0, -3.0], [-1.8, 1.0], [2.2, 5.0], [6.2, 12.0]];
        let mut plan = Plan {
            window: None,
            blocks: (gaps.iter().flat_map(|y| [-1.5, 1.5].map(|x| wall(x, *y))))
                .chain([-5.0, 5.0].map(|x| wall(x, [-12.0, 12.0])))
                .collect(),
            walls: vec![],
            high: 1.5,
            rays: 0,
        };
        for y in [-3.87, -3.77, -3.57, -3.37, -3.17, -3.07] {
            let found = plan.between([0.13, y, 0.0], [3.4, 8.7, 0.0]);
            let Between::Wall { shared, .. } = found else {
                panic!("{y}: {found:?}");
            };
            assert!(shared > 0.02, "{y}: {shared}");
        }
        // Nor is the wall gone while it is looked at again.
        let (gun, listener) = ([0.13, -3.57, 0.0], [3.4, 8.7, 0.0]);
        let mut search = Search::new(gun, listener);
        plan.search(&mut search);
        search.again(gun, listener, true);
        let view = plan.view(listener);
        while !search.done() {
            search.step(&mut plan, &view).unwrap();
            let found = search.found();
            assert!(matches!(found, Some(Between::Wall { .. })), "{found:?}");
        }
    }

    /// Whatever the rays round the listener end on, from in the door on.
    #[test]
    fn a_door_is_behind_a_listener_until_they_are_well_out_of_it() {
        let wall = |x: [f32; 2], y: [f32; 2]| [x, y, [-1.5, 1.5]];
        let plan = |blocks| Plan {
            window: None,
            blocks,
            walls: vec![],
            high: 1.5,
            rays: 0,
        };
        let hall = plan(vec![
            wall([-6.0, -0.6], [-0.1, 0.1]),
            wall([0.6, 6.0], [-0.1, 0.1]),
        ]);
        let mut gaps = [[-12.0, -3.0], [-1.8, 1.0], [2.2, 5.0], [6.2, 12.0]]
            .map(|y| [-1.5, 1.5].map(|x| wall([x - 0.1, x + 0.1], y)));
        let mut corridor = plan(gaps.as_flattened_mut().to_vec());
        for x in [-5.0, 5.0] {
            corridor
                .blocks
                .push(wall([x - 0.1, x + 0.1], [-12.0, 12.0]));
        }
        let mut hall = hall;
        for i in 0..18 {
            let y = 0.03 + 0.1 * i as f32;
            let found = hall.between([0.13, y + 3.6, 0.0], [0.13, y, 0.0]);
            let Between::Behind { wide, .. } = found else {
                panic!("{y}: {found:?}");
            };
            assert!((0.9..1.5).contains(&wide), "{y}: {wide}");
        }
        let doors = (0..60).filter(|i| {
            let y = -2.5 + 0.1 * *i as f32;
            let found = corridor.between([0.13, y + 3.6, 0.0], [0.13, y, 0.0]);
            matches!(found, Between::Behind { .. })
        });
        assert!(doors.count() < 4);
    }

    #[test]
    fn a_narrow_door_is_found_and_not_lost_again() {
        let (gun, listener) = ([0.4, 16.0, 0.0], [2.4, -5.0, 0.0]);
        let mut plan = Plan::room(6.0, 14.0, 0.6);
        let mut search = Search::new(gun, listener);
        let long = |by: Vec3| length(sub(by, gun)) + length(sub(listener, by));
        for look in 0..8 {
            let Between::Wall { shared, around, .. } = plan.search(&mut search) else {
                panic!()
            };
            let bend = around.unwrap().bend;
            assert!(
                long(bend) < 1.02 * long([0.3, 4.8, 0.0]),
                "{look}: {bend:?}"
            );
            assert!((0.001..0.03).contains(&shared), "{look}: {shared}");
            search.again(gun, listener, true);
        }
    }

    /// From in sight to behind the wall as much gets through the door.
    #[test]
    fn a_door_lets_as_much_through_from_beside_it() {
        let gun = [0.0, 9.0, 0.0];
        let mut plan = Plan::room(4.0, 12.0, 1.4);
        let Between::Opening { shared: before, .. } = plan.between(gun, [0.0, -3.0, 0.0]) else {
            panic!()
        };
        let Between::Wall { shared, around, .. } = plan.between(gun, [2.5, -3.0, 0.0]) else {
            panic!()
        };
        assert!((0.5..2.0).contains(&(shared / before)), "{shared} {before}");
        let bend = around.unwrap().bend;
        let long = |by: Vec3| length(sub(by, gun)) + length(sub([2.5, -3.0, 0.0], by));
        assert!(long(bend) < 1.02 * long([0.7, 4.8, 0.0]), "{bend:?}");
    }

    #[test]
    fn a_first_answer_takes_two_rays() {
        let mut plan = Plan::room(4.0, 12.0, 1.4);
        let mut search = Search::new([3.0, 9.0, 0.0], [3.0, 0.0, 0.0]);
        assert!(search.found().is_none());
        let view = plan.view(search.listener);
        let before = plan.rays;
        search.step(&mut plan, &view).unwrap();
        assert!(plan.rays - before <= 2);
        let Some(Between::Wall { thickness, .. }) = search.found() else {
            panic!()
        };
        assert!((thickness - 0.2).abs() < 1e-3, "{thickness}");
    }

    /// While it looks again the last answer holds, unless the wall has gone.
    #[test]
    fn another_look_goes_on_from_the_last() {
        let (gun, listener) = ([3.0, 9.0, 0.0], [3.0, 0.0, 0.0]);
        let mut plan = Plan::room(4.0, 12.0, 1.4);
        let mut search = Search::new(gun, listener);
        let Between::Wall { shared, .. } = plan.search(&mut search) else {
            panic!()
        };
        assert!(shared > 0.0);

        search.again(gun, listener, false);
        let before = plan.rays;
        let view = plan.view(listener);
        let looked = plan.rays - before;
        search.step(&mut plan, &view).unwrap();
        assert!(search.done() && plan.rays - before - looked <= 4);
        assert!(matches!(search.found(), Some(Between::Wall { shared: s, .. }) if s == shared));

        search.again(gun, listener, true);
        search.step(&mut plan, &view).unwrap();
        assert!(!search.done());
        assert!(matches!(search.found(), Some(Between::Wall { shared: s, .. }) if s == shared));

        search.again([0.0, 9.0, 0.0], [0.0; 3], false);
        search.step(&mut plan, &view).unwrap();
        assert!(!search.done(), "the wall has gone: all is new");
        assert!(matches!(search.found(), Some(Between::Nothing)));
    }

    #[test]
    fn a_fence_is_heard_over() {
        let mut plan = Plan {
            window: None,
            blocks: vec![],
            walls: vec![[-50.0, 5.0, 50.0, 5.0]],
            high: 0.8,
            rays: 0,
        };
        let between = plan.between([0.0, 9.0, 0.0], [0.0; 3]);
        let Between::Wall { around, .. } = between else {
            panic!("{between:?}")
        };
        let bend = around.unwrap().bend;
        assert!((0.8..2.0).contains(&bend[2]), "{bend:?}");
    }

    #[test]
    fn a_way_round_goes_close_by_the_corner() {
        let (gun, listener) = ([0.0, 8.0, 0.0], [0.0; 3]);
        let mut plan = Plan {
            window: None,
            blocks: vec![],
            walls: vec![[-3.0, 4.0, 1.0, 4.0]],
            high: f32::INFINITY,
            rays: 0,
        };
        let between = plan.between(gun, listener);
        let Between::Wall { around, .. } = between else {
            panic!("{between:?}")
        };
        let bend = around.unwrap().bend;
        assert!((1.0..1.3).contains(&bend[0]), "{bend:?}");
    }

    #[test]
    fn sound_goes_round_both_sides_of_a_pillar() {
        let (gun, listener) = ([0.1, 8.0, 0.0], [0.0; 3]);
        let mut plan = Plan {
            window: None,
            blocks: vec![],
            walls: vec![
                [-0.4, 3.0, 0.4, 3.0],
                [-0.4, 3.8, 0.4, 3.8],
                [-0.4, 3.0, -0.4, 3.8],
                [0.4, 3.0, 0.4, 3.8],
            ],
            high: f32::INFINITY,
            rays: 0,
        };
        let between = plan.between(gun, listener);
        let Between::Wall { around, other, .. } = between else {
            panic!("{between:?}")
        };
        let sides = [around, other].map(|bend| bend.expect("a way round").bend[0]);
        assert!(sides[0] * sides[1] < 0.0, "{sides:?}");
        assert!(sides.iter().all(|x| x.abs() < 0.8), "{sides:?}");
    }

    #[test]
    fn the_end_of_a_wall_is_found_close_by_the_line_of_sight() {
        let (gun, listener) = ([0.0, 10.0, 0.0], [0.0; 3]);
        let mut wall = Plan {
            window: None,
            blocks: vec![],
            walls: vec![[-2.0, 5.0, -0.3, 5.0], [-2.0, 5.2, -0.3, 5.2]],
            high: f32::INFINITY,
            rays: 0,
        };
        let between = wall.between(gun, listener);
        let Between::Edges([Some(edge), None, None, None] | [None, Some(edge), None, None]) =
            between
        else {
            panic!("{between:?}")
        };
        assert!((-0.6..-0.2).contains(&edge[0]), "{edge:?}");
        assert!((edge[1] - 5.1).abs() < 0.3, "{edge:?}");
        // Along walls sound goes unhindered.
        let mut corridor = Plan {
            window: None,
            blocks: vec![],
            walls: vec![[-0.8, -30.0, -0.8, 30.0], [0.8, -30.0, 0.8, 30.0]],
            high: f32::INFINITY,
            rays: 0,
        };
        let between = corridor.between(gun, listener);
        assert!(matches!(between, Between::Nothing), "{between:?}");
    }

    /// How loud the shot is in each band against one in the open, dB.
    fn heard(gun: Vec3, listener: Vec3, between: &Between) -> [f32; 3] {
        let Between::Wall {
            material,
            thickness,
            ..
        } = between
        else {
            return round_edges(gun, listener, between).map(|p| 20.0 * p.log10());
        };
        let leaks = through(*material, *thickness);
        let bent = round_edges(gun, listener, between);
        std::array::from_fn(|b| 20.0 * (leaks[b] + bent[b]).log10())
    }

    /// The part of the pressure that comes by anything but the wall itself.
    fn round_edges(gun: Vec3, listener: Vec3, between: &Between) -> [f32; 3] {
        let Between::Wall { around, other, .. } = between else {
            return past_the_edges(gun, listener, between);
        };
        let apart = length(sub(gun, listener));
        let mut sum = [0.0; 3];
        for part in round_both(gun, [around.as_ref(), other.as_ref()], listener)
            .into_iter()
            .flatten()
        {
            (sum.iter_mut().zip(part)).for_each(|(sum, part)| *sum += apart * part);
        }
        sum
    }

    /// The worst jump from step to step of 5 cm as both walk aside or up from
    /// `from`, dB.
    fn jumps(plan: &mut Plan, from: [Vec3; 2], step: Vec3) -> f32 {
        let mut search = Search::new(from[0], from[1]);
        let mut last: Option<[f32; 3]> = None;
        let mut worst = 0.0f32;
        for i in 0..80 {
            let [gun, listener] = from.map(|p| along(p, step, i as f32));
            search.again(gun, listener, true);
            let between = plan.search(&mut search);
            let now = heard(gun, listener, &between);
            if let Some(last) = last {
                for (now, last) in now.iter().zip(last) {
                    worst = worst.max((now - last).abs());
                }
            }
            last = Some(now);
        }
        worst
    }

    #[test]
    fn nothing_jumps_as_a_corner_or_a_gap_goes_by() {
        let plan = |walls: Vec<[f32; 4]>, high| Plan {
            window: None,
            blocks: vec![],
            walls,
            high,
            rays: 0,
        };
        let sideways = [0.05, 0.0, 0.0];
        let from = |near: f32| [[-1.41, near, 1.5], [-1.41, -near, 1.5]];
        let wall = [-100.0, 0.0, 0.0, 0.0];
        let slit = |half: f32| vec![[-100.0, 0.0, -half, 0.0], [half, 0.0, 100.0, 0.0]];
        let house = vec![
            [-8.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 8.0],
            [-8.0, 0.0, -8.0, 8.0],
            [-8.0, 8.0, 0.0, 8.0],
        ];
        let tall = f32::INFINITY;
        let front = Plan {
            window: Some([-0.5, 0.5, 0.9, 2.1]),
            ..plan(
                vec![[-100.0, 0.1, 100.0, 0.1], [-100.0, -0.1, 100.0, -0.1]],
                tall,
            )
        };
        let window = |z: f32| [[-1.41, 5.0, z], [-1.41, -5.0, z]];
        for (name, mut plan, from, step) in [
            ("wall", plan(vec![wall], tall), from(5.0), sideways),
            ("far wall", plan(vec![wall], tall), from(30.0), sideways),
            ("slit", plan(slit(0.2), tall), from(20.0), sideways),
            ("gate", plan(slit(0.5), tall), from(5.0), sideways),
            (
                "pillar",
                plan(vec![[-0.3, 0.0, 0.3, 0.0]], tall),
                from(5.0),
                sideways,
            ),
            (
                "house",
                plan(house, tall),
                [[2.0, 5.0, 1.5], [-3.5, -5.0, 1.5]],
                sideways,
            ),
            (
                "slit from afar",
                plan(slit(0.5), tall),
                from(90.0),
                sideways,
            ),
            ("window", front.clone(), window(1.5), sideways),
            (
                "window's corner",
                front.clone(),
                window(1.8),
                [0.05, 0.0, 0.01],
            ),
            (
                "window from below",
                front,
                [[0.0, 5.0, 0.4], [0.0, -5.0, 0.4]],
                [0.0, 0.0, 0.05],
            ),
            (
                "cover",
                plan(vec![[-100.0, 0.0, 100.0, 0.0]], 1.6),
                [[0.0, 5.0, 0.41], [0.0, -5.0, 0.41]],
                [0.0, 0.0, 0.05],
            ),
        ] {
            let before = plan.rays;
            let worst = jumps(&mut plan, from, step);
            let rays = (plan.rays - before) / 80 - LEVEL;
            println!("{name}: {worst:.1} dB, {rays} rays a search");
            assert!(worst < 5.5, "{name}: {worst:.1} dB");
        }
    }

    /// Walls whole but for a window up high, a slot, and a door behind another.
    fn openings() -> [Plan; 3] {
        let wall = |y: f32, [left, right]: [f32; 2], [low, high]: [f32; 2]| {
            let deep = [y, y + 0.2];
            [
                [[-40.0, left], deep, [-40.0, 40.0]],
                [[right, 40.0], deep, [-40.0, 40.0]],
                [[left, right], deep, [-40.0, low]],
                [[left, right], deep, [high, 40.0]],
            ]
        };
        [
            wall(0.0, [0.8, 1.8], [1.7, 2.25]).to_vec(),
            wall(0.0, [-40.0, 40.0], [1.73, 1.98]).to_vec(),
            [
                wall(0.0, [1.0, 2.0], [0.0, 2.1]),
                wall(2.0, [0.4, 1.5], [0.0, 2.1]),
            ]
            .concat(),
        ]
        .map(|blocks| Plan {
            window: None,
            walls: vec![],
            blocks,
            high: 0.0,
            rays: 0,
        })
    }

    #[test]
    fn both_doors_carry_the_shot_and_a_closed_one_stops_it() {
        let mut plan = openings()[2].clone();
        let (gun, listener) = ([-1.2, 4.0, 1.4], [-2.0, -5.0, 1.6]);
        let mut search = Search::new(gun, listener);
        search.again(gun, listener, true);
        let view = plan.view(listener);
        let mut extra = 0;
        while !search.done() {
            let before = plan.rays;
            let trying = matches!(
                search.step,
                Step::Pair(_) | Step::Pull(_) | Step::Jambs(_) | Step::LastPair | Step::Onward(_)
            );
            search.step(&mut plan, &view).unwrap();
            assert!(plan.rays - before <= 8);
            if trying {
                extra += plan.rays - before;
            }
        }
        assert!(extra <= 80, "{extra}");
        let found = search.found().unwrap();
        let Between::Wall {
            around: Some(way), ..
        } = found
        else {
            panic!("no way through the doors: {found:?}");
        };
        let last = way.second.expect("one bend cannot reach both doors").bend;
        for (from, to) in [(gun, way.bend), (way.bend, last), (last, listener)] {
            assert!(plan.look(from, to, None).unwrap().is_none(), "{way:?}");
        }
        assert!(heard(gun, listener, &found)[0] > -25.0);
        plan.blocks
            .push([[-100.0, 100.0], [0.9, 1.1], [-100.0, 100.0]]);
        search.again(gun, listener, false);
        let closed = plan.search(&mut search);
        assert!(
            matches!(closed, Between::Wall { around: None, .. }),
            "{closed:?}"
        );
    }

    /// The straight way goes through one of the doors, and only the other's wall is
    /// in it.
    #[test]
    fn a_door_that_the_straight_way_goes_through_is_found_round() {
        let wall = |y: f32, thick: f32, [left, right]: [f32; 2]| {
            let deep = [y, y + thick];
            [
                [[-40.0, left], deep, [-40.0, 40.0]],
                [[right, 40.0], deep, [-40.0, 40.0]],
                [[left, right], deep, [2.1, 40.0]],
            ]
        };
        let plan = |thick, far| Plan {
            window: None,
            walls: vec![],
            blocks: [wall(0.0, thick, [1.0, 2.0]), wall(2.0, thick, far)].concat(),
            high: 0.0,
            rays: 0,
        };
        for (mut plan, from) in [
            (plan(0.2, [0.8, 1.9]), 2.4),
            (plan(0.5, [0.0, 1.1]), 0.6),
            (plan(0.02, [-1.4, -0.3]), 0.0),
        ] {
            let listener = [-2.0, -5.0, 1.6];
            let mut last: Option<[f32; 3]> = None;
            for i in 0..14 {
                let gun = [from + 0.05 * i as f32, 4.0, 1.4];
                plan.rays = 0;
                let way = plan.search(&mut Search::new(gun, listener));
                assert!(plan.rays - LEVEL < 260, "{}", plan.rays);
                let now = round_edges(gun, listener, &way).map(|p| 20.0 * p.max(1e-3).log10());
                if let Some(last) = last.replace(now) {
                    let step = (0..3).map(|b| (now[b] - last[b]).abs()).fold(0.0, f32::max);
                    assert!(step < 10.0, "{gun:.2?}: {last:.1?} {now:.1?} {way:.2?}");
                }
            }
        }
    }

    #[test]
    fn an_opening_is_found_and_found_alike_from_either_side() {
        let names = ["high window", "slot", "two doors"];
        for ((name, mut plan), side) in names.into_iter().zip(openings()).zip([0.0, 0.0, -1.2]) {
            let gun = [side, 4.0, 1.4];
            let mut walked = |from: f32, step: f32| -> Vec<[f32; 3]> {
                let at = |i: usize| [from + step * i as f32, -5.0, 1.6];
                let mut search = Search::new(gun, at(0));
                (0..=80)
                    .map(|i| {
                        search.again(gun, at(i), true);
                        {
                            let way = plan.search(&mut search);
                            round_edges(gun, at(i), &way).map(|p| 20.0 * p.max(1e-3).log10())
                        }
                    })
                    .collect()
            };
            let (there, back) = (walked(-0.5, 0.05), walked(3.5, -0.05));
            for (i, (there, back)) in there.iter().zip(back.iter().rev()).enumerate() {
                let x = 0.05 * i as f32 - 0.5;
                let off = (0..3)
                    .map(|b| (there[b] - back[b]).abs())
                    .fold(0.0, f32::max);
                assert!(off < 4.0, "{name} at {x:.2} m: {there:.1?} {back:.1?}");
                assert!(there[1] > -45.0, "{name} at {x:.2} m: {there:.1?}");
            }
        }
    }

    /// The worst jump, dB, and the most rays, as a gun and a listener go on by
    /// steps, or stand still.
    fn walk(name: &str, plan: &mut Plan, from: [Vec3; 2], steps: [Vec3; 2], times: usize) -> f32 {
        let mut search = Search::new(from[0], from[1]);
        let mut last: Option<([f32; 3], Between)> = None;
        let (mut worst, mut most, mut at) = (0.0f32, 0, String::new());
        for i in 0..times {
            let [gun, listener] = [0, 1].map(|n| along(from[n], steps[n], i as f32));
            let before = plan.rays;
            search.again(gun, listener, true);
            let between = plan.search(&mut search);
            most = most.max(plan.rays - before - LEVEL);
            let now = heard(gun, listener, &between);
            if let Some((last, was)) = last {
                let by = (0..3).map(|b| (now[b] - last[b]).abs()).fold(0.0, f32::max);
                if by > worst {
                    worst = by;
                    at = format!("{i}: {last:.1?} {was:.2?}\n   {now:.1?} {between:.2?}");
                }
            }
            last = Some((now, between));
        }
        println!("{name}: {worst:.1} dB, {most} rays at most, at {at}");
        worst
    }

    #[test]
    fn nothing_jumps_or_flickers_among_blocks() {
        let plan = |blocks: Vec<[[f32; 2]; 3]>| Plan {
            window: None,
            walls: vec![],
            blocks,
            high: 0.0,
            rays: 0,
        };
        let house = plan(vec![
            [[-6.0, -3.6], [0.0, 0.3], [0.0, 3.0]],
            [[-2.4, -0.5], [0.0, 0.3], [0.0, 3.0]],
            [[0.5, 2.4], [0.0, 0.3], [0.0, 3.0]],
            [[3.6, 6.0], [0.0, 0.3], [0.0, 3.0]],
            [[-6.0, 6.0], [0.0, 0.3], [2.2, 3.0]],
            [[-6.0, -0.5], [0.0, 0.3], [0.0, 1.0]],
            [[0.5, 6.0], [0.0, 0.3], [0.0, 1.0]],
            [[-6.0, 6.0], [0.0, 6.0], [3.0, 3.3]],
            [[-6.0, 6.0], [6.0, 6.3], [0.0, 3.0]],
            [[-6.0, -5.7], [0.0, 6.0], [0.0, 3.0]],
            [[5.7, 6.0], [0.0, 6.0], [0.0, 3.0]],
        ]);
        let windows = plan(vec![
            [[-30.0, -1.4], [0.0, 0.3], [0.0, 6.0]],
            [[-0.2, 0.2], [0.0, 0.3], [0.0, 6.0]],
            [[1.4, 30.0], [0.0, 0.3], [0.0, 6.0]],
            [[-30.0, 30.0], [0.0, 0.3], [0.0, 1.0]],
            [[-30.0, 30.0], [0.0, 0.3], [2.2, 6.0]],
        ]);
        let mut car_park = vec![
            [[-12.0, 12.0], [0.0, 0.3], [0.0, 1.3]],
            [[-12.0, 12.0], [-6.0, 6.0], [3.0, 3.3]],
        ];
        for pillar in -3..4 {
            let x = 3.0 * pillar as f32;
            car_park.push([[x - 0.3, x + 0.3], [0.0, 0.6], [1.3, 3.0]]);
        }
        let mut stairs = vec![
            [[-2.0, 2.0], [0.0, 5.0], [2.8, 3.1]],
            [[-2.0, -1.8], [-5.0, 5.0], [0.0, 6.0]],
            [[1.8, 2.0], [-5.0, 5.0], [0.0, 6.0]],
        ];
        for step in 0..14 {
            let (y, up) = (0.3 * step as f32 - 4.2, 0.2 * (step + 1) as f32);
            stairs.push([[0.0, 1.8], [y, y + 0.3], [0.0, up]]);
        }
        let balcony = plan(vec![
            [[-6.0, 6.0], [0.0, 4.0], [3.0, 3.3]],
            [[-6.0, 6.0], [0.0, 0.2], [3.3, 4.3]],
        ]);
        let fence = (-10..11).map(|post| 0.6 * post as f32);
        let fence = plan(
            fence
                .map(|x| [[x, x + 0.4], [0.0, 0.12], [0.0, 2.0]])
                .collect(),
        );
        let [high_window, slot, two_doors] = openings();
        let landing = plan(stairs);
        let (still, x, y) = ([0.0; 3], [0.05, 0.0, 0.0], [0.0, 0.05, 0.0]);
        let mut wrong = vec![];
        for (name, plan, from, steps, times) in [
            (
                "street 5 m off",
                &house,
                [[2.7, 3.0, 1.6], [-10.0, -5.0, 1.6]],
                [still, x],
                400,
            ),
            (
                "street 15 m off",
                &house,
                [[2.7, 3.0, 1.6], [-10.0, -15.0, 1.6]],
                [still, x],
                400,
            ),
            (
                "car park",
                &plan(car_park),
                [[-5.0, 3.0, 1.6], [-5.0, -4.0, 1.6]],
                [x, x],
                200,
            ),
            (
                "stairs",
                &landing,
                [[-1.0, 2.0, 4.6], [-1.0, -4.0, 1.6]],
                [still, y],
                160,
            ),
            (
                "landing",
                &landing,
                [[-1.0, 2.0, 4.6], [-1.0, -1.99, 1.6]],
                [still, still],
                64,
            ),
            (
                "balcony",
                &balcony,
                [[0.0, 1.0, 4.9], [0.0, -8.0, 1.6]],
                [still, y],
                200,
            ),
            (
                "door",
                &house,
                [[2.0, 3.0, 1.6], [0.37, -4.0, 1.6]],
                [still, y],
                130,
            ),
            (
                "high window",
                &high_window,
                [[0.0, 4.0, 1.4], [-3.0, -5.0, 1.6]],
                [still, x],
                160,
            ),
            (
                "slot under a roof",
                &slot,
                [[0.0, 4.0, 1.4], [-3.0, -5.0, 1.6]],
                [still, x],
                120,
            ),
            (
                "two doors",
                &two_doors,
                [[-1.2, 4.0, 1.4], [-2.0, -5.0, 1.6]],
                [still, x],
                120,
            ),
            (
                "past two doors",
                &two_doors,
                [[2.0, 4.0, 1.4], [-2.0, -5.0, 1.6]],
                [still, x],
                120,
            ),
            (
                "gun past two doors",
                &two_doors,
                [[-2.0, 4.0, 1.4], [-2.0, -5.0, 1.6]],
                [x, still],
                120,
            ),
            (
                "fence",
                &fence,
                [[-3.01, 4.0, 1.6], [-3.01, -8.0, 1.6]],
                [x, x],
                120,
            ),
            (
                "by a post",
                &fence,
                [[-2.56, 4.0, 1.6], [-2.56, -8.0, 1.6]],
                [still, still],
                64,
            ),
            (
                "both",
                &house,
                [[-5.0, 3.0, 1.6], [5.0, -7.0, 1.6]],
                [x, [-0.05, 0.0, 0.0]],
                200,
            ),
            (
                "windows",
                &windows,
                [[-3.01, 4.0, 1.6], [-3.01, -8.0, 1.6]],
                [x, x],
                120,
            ),
        ] {
            let worst = walk(name, &mut plan.clone(), from, steps, times);
            let most = match name {
                // Seen through a gap it is not heard over the fence as well.
                "fence" => 12.0,
                // From behind both doors to behind one, with a third edge near.
                "two doors" => 10.5,
                "past two doors" => 15.0,
                "gun past two doors" => 14.0,
                _ => 5.5,
            };
            if worst > most {
                wrong.push(format!("{name}: {worst:.1} dB"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    const BANDS: [[f64; 2]; 3] = [[100.0, 600.0], [600.0, 3_500.0], [3_500.0, 18_000.0]];

    /// What gets to the listener through parts of the plane y = 0, against what
    /// does without a wall there, by band and tone: the sound of every bit of
    /// them (Rayleigh).
    fn through_the_plane(
        gun: Vec3,
        listener: Vec3,
        parts: &[[f32; 4]],
        bands: &[[f64; 2]],
        fine: f64,
    ) -> Vec<[[f64; 2]; 8]> {
        let straight = f64::from(length(sub(listener, gun)));
        let of_tone = |[low, high]: [f64; 2], tone: usize| {
            let hz = low * (high / low).powf((tone as f64 + 0.5) / 8.0);
            let k = f64::from(TAU) * hz / crate::air::SOUND_SPEED;
            let (mut re, mut im) = (0.0, 0.0);
            for [left, right, low, high] in parts.iter().map(|h| h.map(f64::from)) {
                let cells = |from: f64, to: f64| {
                    let count = ((to - from) / fine).ceil();
                    (count as usize, (to - from) / count)
                };
                let ((across, wide), (up, tall)) = (cells(left, right), cells(low, high));
                for i in 0..across {
                    for j in 0..up {
                        let x = left + (i as f64 + 0.5) * wide;
                        let z = low + (j as f64 + 0.5) * tall;
                        let off = |p: Vec3| {
                            let [px, py, pz] = p.map(f64::from);
                            ((px - x).powi(2) + py * py + (pz - z).powi(2)).sqrt()
                        };
                        let (r, s) = (off(gun), off(listener));
                        let part =
                            f64::from(gun[1].abs()) / (r * r * s) * wide * tall / f64::from(TAU);
                        let (sin, cos) = (k * (r + s - straight)).sin_cos();
                        // The gradient, 1/r - ik, for a source on this side.
                        re += part * (k * sin + cos / r);
                        im += part * (sin / r - k * cos);
                    }
                }
            }
            [re * straight, im * straight]
        };
        (bands.iter())
            .map(|band| std::array::from_fn(|tone| of_tone(*band, tone)))
            .collect()
    }

    fn decibels(tones: &[[f64; 2]; 8]) -> f32 {
        let energy: f64 = tones.iter().map(|[re, im]| re * re + im * im).sum();
        10.0 * (energy / 8.0).log10() as f32
    }

    /// What gets through holes in a thin rigid wall at y = 0 against what there
    /// would be without it, dB.
    fn through_holes(gun: Vec3, listener: Vec3, holes: &[[f32; 4]]) -> [f32; 3] {
        let bands = through_the_plane(gun, listener, holes, &BANDS, 0.01);
        [0, 1, 2].map(|b| decibels(&bands[b]))
    }

    /// What gets past a thin rigid screen at y = 0, dB: all there is without what
    /// would come through where it is.
    fn past_a_screen(gun: Vec3, listener: Vec3, screen: &[[f32; 4]]) -> [f32; 2] {
        let bands = through_the_plane(gun, listener, screen, &BANDS[..2], 0.02);
        [0, 1].map(|b| decibels(&bands[b].map(|[re, im]| [1.0 - re, -im])))
    }

    #[test]
    fn a_way_that_has_closed_is_not_taken_again() {
        let mut plan = Plan {
            window: None,
            walls: vec![[-100.0, 0.0, 0.0, 0.0], [1.0, 0.0, 100.0, 0.0]],
            blocks: vec![],
            high: 3.0,
            rays: 0,
        };
        let (gun, listener) = ([-1.0, 5.0, 1.5], [-1.0, -5.0, 1.5]);
        let mut search = Search::new(gun, listener);
        let by_the_gap = |between: Between| match between {
            Between::Wall { around, .. } => around.is_some_and(|way| way.bend[2] < 2.0),
            _ => false,
        };
        assert!(by_the_gap(plan.search(&mut search)));
        let before = plan.rays;
        search.again(gun, listener, false);
        assert!(by_the_gap(plan.search(&mut search)));
        assert!(plan.rays - before <= 6 + LEVEL, "{}", plan.rays - before);
        plan.walls.push([0.0, 0.0, 1.0, 0.0]);
        search.again(gun, listener, false);
        assert!(!by_the_gap(plan.search(&mut search)));
    }

    /// A van stops beside the car that they shoot over.
    #[test]
    fn a_second_way_that_has_closed_is_not_taken_again() {
        let mut plan = Plan {
            window: None,
            walls: vec![],
            blocks: vec![[[-2.3, 2.3], [-0.5, 0.5], [-9.0, 1.45]]],
            high: 0.0,
            rays: 0,
        };
        let (gun, listener) = ([0.3, 3.0, 0.9], [1.8, -6.0, 1.6]);
        let mut search = Search::new(gun, listener);
        let round_the_end = |between: Between| match between {
            Between::Wall { around, other, .. } => {
                assert!(around.is_some_and(|way| way.bend[2] > 1.4), "{around:?}");
                other.is_some_and(|way| (2.0..2.8).contains(&way.bend[0]) && way.bend[2] < 1.4)
            }
            _ => panic!("{between:?}"),
        };
        assert!(round_the_end(plan.search(&mut search)));
        search.again(gun, listener, false);
        assert!(round_the_end(plan.search(&mut search)));
        plan.blocks.push([[2.3, 7.0], [-1.0, 1.0], [-9.0, 2.5]]);
        search.again(gun, listener, false);
        assert!(!round_the_end(plan.search(&mut search)));
    }

    /// What was seen from the last place says nothing of a car that came since.
    #[test]
    fn a_gun_is_in_sight_only_after_a_look() {
        let mut plan = Plan {
            window: None,
            walls: vec![],
            blocks: vec![],
            high: 0.0,
            rays: 0,
        };
        let (gun, listener) = ([0.0, 9.0, 0.0], [0.0; 3]);
        let mut search = Search::new(gun, listener);
        plan.search(&mut search);
        assert!(search.is_in_sight());
        search.again(gun, listener, false);
        assert!(!search.is_in_sight());
        plan.blocks.push([[-2.0, 2.0], [4.0, 5.0], [-1.0, 1.0]]);
        plan.search(&mut search);
        assert!(!search.is_in_sight());
    }

    /// What is heard past the edges, dB, each way when it gets there.
    fn played(gun: Vec3, listener: Vec3, between: &Between) -> [f32; 2] {
        let straight = length(sub(listener, gun));
        let ways: Vec<(f32, [f32; 3])> = match between {
            Between::Wall { around, other, .. } => {
                let both = [around.as_ref(), other.as_ref()];
                (both.into_iter().zip(round_both(gun, both, listener)))
                    .filter_map(|(way, part)| way.zip(part))
                    .map(|(way, part)| (way.long(gun, listener) - straight, part))
                    .map(|(longer, part)| (longer, part.map(|p| p * straight)))
                    .collect()
            }
            _ => vec![(0.0, past_the_edges(gun, listener, between))],
        };
        [0, 1].map(|b| {
            let [low, high] = BANDS[b];
            let tones = std::array::from_fn(|tone| {
                let hz = low * (high / low).powf((tone as f64 + 0.5) / 8.0);
                let turn = f64::from(TAU) * hz / crate::air::SOUND_SPEED;
                ways.iter().fold([0.0; 2], |[re, im], (longer, part)| {
                    let (sin, cos) = (turn * f64::from(*longer)).sin_cos();
                    [re + f64::from(part[b]) * cos, im + f64::from(part[b]) * sin]
                })
            });
            decibels(&tones)
        })
    }

    #[test]
    fn both_edges_of_a_screen_count_near_its_corner() {
        let mut plan = Plan {
            window: None,
            walls: vec![],
            blocks: vec![[[-4.6, 0.0], [-0.01, 0.01], [-4.0, 0.0]]],
            high: 0.0,
            rays: 0,
        };
        for x in [-0.12, -0.08, -0.04] {
            let (gun, listener) = ([x, 3.0, -0.07], [x, -6.0, -0.07]);
            let between = plan.between(gun, listener);
            let ours = played(gun, listener, &between);
            let exact = past_a_screen(gun, listener, &[[-4.6, 0.0, -4.0, 0.0]]);
            for b in 0..2 {
                assert!(
                    (ours[b] - exact[b]).abs() < 1.0,
                    "{x}: {ours:?} against {exact:?}"
                );
            }
        }
    }

    /// Somebody crouches behind a car and fires; the listener walks by on its
    /// other side.
    #[test]
    fn a_car_lets_by_what_waves_do() {
        // From the side: body and cabin, down to the road.
        let shape = [[-2.3, 2.3, -9.0, 0.95], [-1.1, 1.5, 0.95, 1.45]];
        let mut plan = Plan {
            window: None,
            walls: vec![],
            blocks: (shape.iter())
                .map(|&[left, right, low, high]| [[left, right], [-0.01, 0.01], [low, high]])
                .chain([[[-90.0, 90.0], [-90.0, 90.0], [-90.0, -8.9]]])
                .collect(),
            high: 0.0,
            rays: 0,
        };
        let mut worst = 0.0f32;
        let crossing = (0..33).map(|i| [0.25 * i as f32 - 4.0, -6.0, 1.6]);
        let up = (0..9).map(|i| [0.3, -6.0, 1.0 + 0.2 * i as f32]);
        for [x, y, z] in crossing.chain(up) {
            let (gun, listener) = ([0.3, 3.0, 0.9], [x, y, z]);
            let mut search = Search::new(gun, listener);
            for _ in 0..3 {
                plan.search(&mut search);
                search.again(gun, listener, true);
            }
            let between = plan.search(&mut search);
            let ours = played(gun, listener, &between);
            let exact = past_a_screen(gun, listener, &shape);
            let off = [0, 1].map(|b| ours[b] - exact[b]);
            println!("car {x:.2} {z:.1}: {ours:.1?} exact {exact:.1?} dB, {off:.1?}");
            worst = worst.max(off[0].abs()).max(off[1].abs());
        }
        assert!(worst < 3.5, "{worst:.1} dB");
    }

    #[test]
    fn windows_let_by_what_waves_do() {
        let holes = [[-1.4, -0.2, 1.0, 2.2], [0.2, 1.4, 1.0, 2.2]];
        let wall = |x: [f32; 2], z: [f32; 2]| [x, [-0.01, 0.01], z];
        let mut plan = Plan {
            window: None,
            walls: vec![],
            blocks: vec![
                wall([-90.0, -1.4], [-90.0, 90.0]),
                wall([-0.2, 0.2], [-90.0, 90.0]),
                wall([1.4, 90.0], [-90.0, 90.0]),
                wall([-90.0, 90.0], [-90.0, 1.0]),
                wall([-90.0, 90.0], [2.2, 90.0]),
            ],
            high: 0.0,
            rays: 0,
        };
        // In one window the other is not heard: 4 dB of bass right by the post.
        let sideways =
            (0..29).map(|i| [-3.0 + 0.1 * i as f32, 1.6, if i < 26 { 4.0 } else { 4.5 }]);
        let up = (0..36).map(|i| [0.8, 0.3 + 0.1 * i as f32, 4.0]);
        let behind_the_post = [[0.0, 1.6, 1.5]];
        for [x, z, most] in sideways.chain(up).chain(behind_the_post) {
            let (gun, listener) = ([x, 4.0, z], [x, -8.0, z]);
            let mut search = Search::new(gun, listener);
            for _ in 0..3 {
                plan.search(&mut search);
                search.again(gun, listener, true);
            }
            let between = plan.search(&mut search);
            let ours = round_edges(gun, listener, &between).map(|p| 20.0 * p.log10());
            let exact = through_holes(gun, listener, &holes);
            let off = [0, 1, 2].map(|b| ours[b] - exact[b]);
            println!("integral {x:.1} {z:.1}: {ours:.1?} exact {exact:.1?} dB, {off:.1?}");
            // Far in the shadow it hangs on which tones cancel.
            let limit = |b: usize| if exact[b] < -22.0 { 6.0 } else { most };
            let is_it = (0..3).all(|b| off[b].abs() < limit(b));
            assert!(is_it, "{x:.1} {z:.1}: {off:.1?} dB, {between:.2?}");
        }
    }

    /// Neither sees anything the other does.
    #[test]
    fn some_of_a_shot_gets_out_of_a_room_by_a_door_round_the_corner() {
        let (gun, listener) = ([5.0, 5.6, 0.0], [5.0, 4.0, 0.0]);
        let mut plan = Plan::room(6.0, 14.0, 1.4);
        let mut search = Search::new(gun, listener);
        let between = plan.search(&mut search);
        assert!(!search.reached.iter().any(|r| *r));
        let Between::Wall { shared, .. } = between else {
            panic!("{between:?}")
        };
        assert!((0.0005..0.05).contains(&shared), "{shared}");

        let view = plan.view(listener);
        let looked = plan.rays;
        search.step(&mut plan, &view).unwrap();
        assert!(search.done() && plan.rays == looked);
    }

    #[test]
    fn an_opening_settles_over_a_few_looks() {
        let (gun, listener) = ([3.0, 9.0, 0.0], [3.0, 0.0, 0.0]);
        let mut plan = Plan::room(4.0, 12.0, 1.4);
        let mut search = Search::new(gun, listener);
        let mut seen = vec![];
        for _ in 0..12 {
            let Between::Wall { shared, .. } = plan.search(&mut search) else {
                panic!()
            };
            seen.push(shared);
            search.again(gun, listener, true);
        }
        let late = &seen[4..];
        let (low, high) = late
            .iter()
            .fold((f32::MAX, 0.0f32), |(l, h), x| (l.min(*x), h.max(*x)));
        assert!(high / low < 1.2, "{seen:?}");
    }
}
