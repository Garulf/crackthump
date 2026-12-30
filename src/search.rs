//! What stands between the listener and a gun, found by rays a few at a time:
//! whoever casts them can stop after any [`Search::step`] and go on later.

use std::f32::consts::{PI, TAU};

use crate::acoustics::{
    Between, Hit, LEVEL, Material, Outlook, Passage, Vec3, along, dot, length, meet, meet_where,
    sub, unit,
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
/// A bend goes by a corner this far from the wall, m.
pub const OFF_THE_WALL: f32 = 0.15;
/// How far a gun looks round itself, m.
const FAR: f32 = 60.0;
/// How far above the wall ways over it are looked for, m.
const OVER: [f32; 4] = [1.5, 4.0, 10.0, 25.0];
/// A listener who sees less than the first share of what the gun sees is in
/// another place, and one who sees the second in the same.
const ELSEWHERE: f32 = 0.4;
const TOGETHER: f32 = 0.7;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Front,
    Over(usize),
    Outlook(usize),
    Sees(usize),
    /// A wall between: the way round it, how far the openings reach, and what
    /// else gets through.
    Beside,
    Nearer,
    Tighten,
    Other,
    Edges(usize),
    Passages(usize),
    /// In sight: how far off the opening is, and how far it reaches.
    Mouth(usize),
    Side(usize),
    /// In sight, and what stands close beside the way.
    Close(usize),
    Done,
}

/// The wall in the way.
#[derive(Clone, Copy)]
struct Front {
    middle: Vec3,
    thickness: f32,
    material: Material,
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
    looks: u32,
    front: Option<Front>,
    over: Option<Vec3>,
    beside: Option<Vec3>,
    /// The way beside it that was found last time.
    last_beside: Option<Vec3>,
    /// The way round the other side of the wall.
    other: Option<Vec3>,
    /// What stands close to the left and right of the free way.
    close: [Option<Vec3>; 2],
    theirs: Outlook<WAYS_OUT>,
    reached: [bool; WAYS_OUT],
    shared: f32,
    /// How far from the gun the opening is, m, 0 when no wall tells, and how far
    /// to each side of the line of sight it reaches, as angles.
    inside: f32,
    sides: [f32; 2],
}

impl Search {
    pub fn new(gun: Vec3, listener: Vec3) -> Self {
        Self {
            gun,
            listener,
            step: Step::Front,
            all: true,
            before: None,
            looks: 0,
            front: None,
            over: None,
            beside: None,
            last_beside: None,
            other: None,
            close: [None; 2],
            theirs: Outlook {
                from: gun,
                turned: 0.0,
                clear: [0.0; WAYS_OUT],
            },
            reached: [false; WAYS_OUT],
            shared: 0.0,
            inside: 0.0,
            sides: [0.0; 2],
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
            looks: self.looks,
            last_beside: self.beside.or(self.last_beside),
            ..Self::new(gun, listener)
        };
        self.theirs.turned = turned;
    }

    pub fn done(&self) -> bool {
        self.step == Step::Done
    }

    /// Whether it is known what is straight between the two.
    pub fn begun(&self) -> bool {
        self.step != Step::Front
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
                (Some(before), None) if !matches!(before, Between::Wall { .. }) => before,
                _ => self.result(),
            });
        }
        Some(self.steadied(self.result()))
    }

    fn result(&self) -> Between {
        let Some(front) = self.front else {
            return self.opening();
        };
        let around = (self.over.iter().chain(&self.beside))
            .min_by(|a, b| self.long(**a).total_cmp(&self.long(**b)))
            .copied();
        Between::Wall {
            around,
            other: self.other.filter(|_| around == self.beside),
            shared: self.shared,
            thickness: front.thickness,
            material: front.material,
        }
    }

    fn opening(&self) -> Between {
        /// Beyond this an opening is as wide as the place.
        const WIDEST: f32 = 0.42 * PI;
        if self.inside <= 0.0 || self.shared >= 1.0 {
            return match self.close {
                [None, None] => Between::Nothing,
                close => Between::Edges(close),
            };
        }
        let [left, right] = self
            .sides
            .map(|angle| self.inside * angle.clamp(0.0, WIDEST).tan());
        let [x, y, _] = self.straight();
        Between::Opening {
            at: along(
                along(self.gun, self.straight(), self.inside),
                unit([-y, x, 0.0]),
                0.5 * (left - right),
            ),
            wide: (left + right).max(0.3),
            shared: self.shared,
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
                let front = self.front.map_or(self.gun, |f| f.middle);
                let bend = along(front, [0.0, 0.0, 1.0], OVER[i]);
                if self.both_see(look, bend)? {
                    self.over = Some(bend);
                    Step::Outlook(0)
                } else if i + 1 < OVER.len() {
                    Step::Over(i + 1)
                } else {
                    Step::Outlook(0)
                }
            }
            Step::Outlook(i) => {
                self.theirs.clear[i] = self.clear(look, self.theirs.way(i as f32))?;
                if i + 1 < WAYS_OUT {
                    Step::Outlook(i + 1)
                } else {
                    Step::Sees(0)
                }
            }
            Step::Sees(i) => {
                let (way, clear) = (self.theirs.way(i as f32), self.theirs.clear[i]);
                self.reached[i] = self.listener_sees(look, way, clear)?;
                match (i + 1 < WAYS_OUT, self.front) {
                    (true, _) => Step::Sees(i + 1),
                    (false, Some(_)) => Step::Beside,
                    (false, None) => self.apart(),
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
                if self.beside.is_some() {
                    Step::Tighten
                } else {
                    Step::Nearer
                }
            }
            Step::Nearer => {
                self.beside = self.nearest_in_sight(look)?;
                match self.beside {
                    Some(_) => Step::Tighten,
                    None => Step::Edges(0),
                }
            }
            Step::Tighten => {
                self.tighten(look)?;
                Step::Other
            }
            Step::Other => {
                self.other = self.round_the_other_side(look, view)?;
                Step::Edges(0)
            }
            Step::Mouth(i) => self.find_mouth(look, i)?,
            Step::Side(side) => {
                self.sides[side] = self.reach(look, [1.0, -1.0][side])?;
                if side == 0 {
                    Step::Side(1)
                } else {
                    let through = (self.sides[0] + self.sides[1]) / TAU;
                    self.shared = through + (1.0 - through) * self.together();
                    self.finish()
                }
            }
            Step::Close(side) => {
                self.close[side] = self.edge_beside(look, [1.0, -1.0][side])?;
                if side == 0 {
                    Step::Close(1)
                } else {
                    self.finish()
                }
            }
            Step::Done => Step::Done,
        };
        Ok(())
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
                Some(Between::Nothing | Between::Edges(_) | Between::Opening { .. })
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
        let through = sub(back.map_or(front.point, |h| h.point), front.point);
        self.front = Some(Front {
            middle: along(front.point, through, 0.5),
            thickness: length(through).max(0.02),
            material: front.material,
        });
        if !self.all && matches!(self.before, Some(Between::Wall { .. })) {
            return Ok(Step::Done);
        }
        self.all = true;
        Ok(Step::Over(0))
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

    /// Pulls the bend towards the straight line as far as both ends see it.
    fn tighten<L: Look>(&mut self, look: &mut L) -> Result<(), L::Error> {
        const HALVINGS: usize = 4;
        let Some(bend) = self.beside else {
            return Ok(());
        };
        let straight = sub(self.gun, self.listener);
        let part = dot(sub(bend, self.listener), straight) / dot(straight, straight).max(1e-6);
        let pull = sub(along(self.listener, straight, part.clamp(0.05, 0.95)), bend);
        let (mut near, mut far) = (0.0, 1.0);
        for _ in 0..HALVINGS {
            let half = 0.5 * (near + far);
            if self.both_see(look, along(bend, pull, half))? {
                near = half;
            } else {
                far = half;
            }
        }
        self.beside = Some(along(bend, pull, near));
        Ok(())
    }

    /// How far to the left of the line from the gun to the listener a point is,
    /// seen from above, m.
    fn aside(&self, point: Vec3) -> f32 {
        let ([x, y, _], [dx, dy, _]) = (self.straight(), sub(point, self.gun));
        (x * dy - y * dx) / x.hypot(y).max(1e-3)
    }

    /// Sound goes round both sides of a pillar: the shortest way there is on the
    /// side that [`Self::beside`] is not, as far as four more rays tell.
    fn round_the_other_side<L: Look>(
        &self,
        look: &mut L,
        view: &Outlook<LEVEL>,
    ) -> Result<Option<Vec3>, L::Error> {
        const TIMES: usize = 3;
        let Some(first) = self.beside else {
            return Ok(None);
        };
        let side = self.aside(first).signum();
        let there = |point: &Vec3| self.aside(*point) * side < 0.0;
        let Some(mut bend) = meet_where(view, &self.theirs, there) else {
            return Ok(None);
        };
        if !self.both_see(look, bend)? {
            return Ok(None);
        }
        let straight = sub(self.gun, self.listener);
        let part = dot(sub(bend, self.listener), straight) / dot(straight, straight).max(1e-6);
        let pull = sub(along(self.listener, straight, part.clamp(0.05, 0.95)), bend);
        let mut by = 0.5;
        for _ in 0..TIMES {
            let nearer = along(bend, pull, by);
            if self.both_see(look, nearer)? {
                bend = nearer;
            }
            by *= 0.5;
        }
        Ok(Some(bend))
    }

    /// The edge of what reaches from the side `sign` to near the free way: nearer
    /// than it takes to let the deepest band by whole.
    fn edge_beside<L: Look>(&self, look: &mut L, sign: f32) -> Result<Option<Vec3>, L::Error> {
        const HALVINGS: usize = 3;
        /// How much longer the way by there is than the free one, m.
        const LONGER: f32 = 0.2;
        let apart = length(sub(self.listener, self.gun));
        let [x, y, _] = self.straight();
        let wide = (0.5 * LONGER * apart).sqrt();
        let middle = along(self.gun, self.straight(), 0.5 * apart);
        let aside = unit([-y * sign, x * sign, 0.0]);
        let mut edge = None;
        let (mut free, mut shut) = (0.0, 1.0);
        for halving in 0..=HALVINGS {
            let part = if halving == 0 {
                1.0
            } else {
                0.5 * (free + shut)
            };
            let point = along(middle, aside, part * wide);
            let gun = Some(self.gun);
            let hit = match look.look(self.listener, point, gun)? {
                None => look.look(self.gun, point, gun)?,
                hit => hit,
            };
            match hit {
                // A wall along the way hides nothing: it throws the sound back.
                Some(hit) if dot(hit.normal, self.straight()).abs() < 0.5 => return Ok(None),
                Some(hit) => (edge, shut) = (Some(hit.point), part),
                None if halving == 0 => return Ok(None),
                None => free = part,
            }
        }
        Ok(edge)
    }

    /// How much the listener of a gun in sight is in the same place, 0 to 1.
    fn together(&self) -> f32 {
        let seen = self.reached.iter().filter(|r| **r).count() as f32 / WAYS_OUT as f32;
        ((seen - ELSEWHERE) / (TOGETHER - ELSEWHERE)).clamp(0.0, 1.0)
    }

    /// What comes next for a gun in sight.
    fn apart(&mut self) -> Step {
        if self.together() == 1.0 {
            return Step::Close(0);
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
            Step::Close(0)
        })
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
    use crate::acoustics::level;

    /// Walls, all as `high`, seen from above.
    struct Plan {
        walls: Vec<[f32; 4]>,
        high: f32,
        rays: usize,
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
                    let under = from[2] + on * way[2] < self.high;
                    (turn != 0.0
                        && under
                        && (1e-5..1.0).contains(&on)
                        && (0.0..=1.0).contains(&part))
                    .then_some((on, [-wy, wx, 0.0]))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0));
            Ok(nearest.map(|(on, normal)| Hit {
                distance: on * length(way),
                point: along(from, way, on),
                normal: unit(normal),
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
            let Between::Opening { at, wide, shared } = plan.between(gun, listener) else {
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
            walls: vec![],
            high: f32::INFINITY,
            rays: 0,
        };
        let same = field.between([0.0, 150.0, 0.0], [0.0; 3]);
        assert!(matches!(same, Between::Nothing), "{same:?}");
        let mut street = Plan {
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
            let bend = around.unwrap();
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
        let bend = around.unwrap();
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
        assert!(search.done() && plan.rays - before - looked <= 2);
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
            walls: vec![[-50.0, 5.0, 50.0, 5.0]],
            high: 0.8,
            rays: 0,
        };
        let between = plan.between([0.0, 9.0, 0.0], [0.0; 3]);
        let Between::Wall { around, .. } = between else {
            panic!("{between:?}")
        };
        let bend = around.unwrap();
        assert!((0.8..2.0).contains(&bend[2]), "{bend:?}");
    }

    #[test]
    fn a_way_round_goes_close_by_the_corner() {
        let (gun, listener) = ([0.0, 8.0, 0.0], [0.0; 3]);
        let mut plan = Plan {
            walls: vec![[-3.0, 4.0, 1.0, 4.0]],
            high: f32::INFINITY,
            rays: 0,
        };
        let between = plan.between(gun, listener);
        let Between::Wall { around, .. } = between else {
            panic!("{between:?}")
        };
        let bend = around.unwrap();
        assert!((1.0..1.3).contains(&bend[0]), "{bend:?}");
    }

    #[test]
    fn sound_goes_round_both_sides_of_a_pillar() {
        let (gun, listener) = ([0.1, 8.0, 0.0], [0.0; 3]);
        let mut plan = Plan {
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
        let sides = [around, other].map(|bend| bend.expect("a way round")[0]);
        assert!(sides[0] * sides[1] < 0.0, "{sides:?}");
        assert!(sides.iter().all(|x| x.abs() < 0.8), "{sides:?}");
    }

    #[test]
    fn the_end_of_a_wall_is_found_close_by_the_line_of_sight() {
        let (gun, listener) = ([0.0, 10.0, 0.0], [0.0; 3]);
        let mut wall = Plan {
            walls: vec![[-2.0, 5.0, -0.3, 5.0], [-2.0, 5.2, -0.3, 5.2]],
            high: f32::INFINITY,
            rays: 0,
        };
        let between = wall.between(gun, listener);
        let Between::Edges([Some(edge), None] | [None, Some(edge)]) = between else {
            panic!("{between:?}")
        };
        assert!((-0.6..-0.2).contains(&edge[0]), "{edge:?}");
        assert!((edge[1] - 5.1).abs() < 0.3, "{edge:?}");
        // Along walls sound goes unhindered.
        let mut corridor = Plan {
            walls: vec![[-0.8, -30.0, -0.8, 30.0], [0.8, -30.0, 0.8, 30.0]],
            high: f32::INFINITY,
            rays: 0,
        };
        let between = corridor.between(gun, listener);
        assert!(matches!(between, Between::Nothing), "{between:?}");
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
