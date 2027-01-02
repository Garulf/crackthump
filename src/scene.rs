//! One shot, where it was fired, and every way its sound takes to the
//! listener's ears.

use crate::acoustics::{
    self, Between, DIRECTIONS, Hit, Material, REACH, Surroundings, Vec3, Way, along, between_edges,
    cross, direction, dot, length, sub, through, unit,
};
use crate::action;
use crate::air;
use crate::arsenal::{Gun, Muzzle};
use crate::blast::{self, Directivity};
use crate::cartridge::Cartridge;
use crate::gas::RATE;
use crate::interior::Burn;
use crate::map::Map;
use crate::mixer::{Bearing, Destination, OUTPUT_RATE, Out, Place, Voice, Wave};
use crate::rng::Rng;
use crate::room::{self, Room, View, WAYS, anywhere};
use crate::search;
use crate::shockwave::{self, Crack};

/// The distances a round's blast is kept for, with all that the air has done
/// to it by then: from 1 to 512 m, a quarter of an octave apart, or the treble
/// would jump between them.
const AGES: usize = 37;
const AGES_AN_OCTAVE: f64 = 4.0;

fn age(i: usize) -> f64 {
    (i as f64 / AGES_AN_OCTAVE).exp2()
}

fn nearest_age(distance: f64) -> usize {
    ((AGES_AN_OCTAVE * distance.max(1.0).log2()).round() as usize).min(AGES - 1)
}

/// The kept distance that a blast heard at `distance` metres is played from,
/// and what the air takes in each band on the rest of the way.
pub fn aged_for(distance: f64) -> (f64, [f32; 3]) {
    let kept = age(nearest_age(distance));
    (kept, air::transmission(distance - kept))
}
/// What comes back from all round has lost what a blast loses this far out, m:
/// after that it loses little more.
const ECHOED: f64 = 16.0;
/// How long a rough patch of wall smears an echo, s, and the way in the air, m,
/// that it is kept for, up to the next.
const SMEARS: [Smear; 8] = [
    Smear::new(2e-3, 3.0, 4.5),
    Smear::new(8e-3, 9.0, 18.0),
    Smear::new(28e-3, 28.0, 43.0),
    Smear::new(28e-3, 66.0, 83.0),
    Smear::new(28e-3, 100.0, 130.0),
    Smear::new(28e-3, 160.0, 195.0),
    Smear::new(28e-3, 230.0, 285.0),
    Smear::new(28e-3, 350.0, f32::INFINITY),
];
/// Echoes smeared alike, each with a pattern of its own: two of the same would
/// make a comb.
const ALIKE: usize = 4;

struct Smear {
    seconds: f64,
    metres: f64,
    up_to: f32,
}

impl Smear {
    const fn new(seconds: f64, metres: f64, up_to: f32) -> Self {
        Self {
            seconds,
            metres,
            up_to,
        }
    }
}

/// A wave that the air has had some metres of, and what gives each band back
/// what it lost there: the way it really comes takes that again.
struct Flown {
    wave: Wave,
    back: [f32; 3],
}

impl Flown {
    fn new(wave: &[f32], metres: f64) -> Self {
        Self {
            wave: air::absorb(wave, metres).into(),
            back: air::transmission(-metres),
        }
    }

    fn gains(&self, wanted: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|b| self.back[b] * wanted[b])
    }
}

/// How `wave` comes back from all round, and off the walls.
struct Thrown {
    /// The echoes of each [`room::BIN`], no two alike: one wave played bin after
    /// bin would buzz.
    spread: [Flown; room::BINS],
    smeared: [[Flown; ALIKE]; SMEARS.len()],
}

impl Thrown {
    fn new(wave: &[f32], rng: &mut Rng) -> Self {
        Self {
            smeared: SMEARS.map(|like| {
                std::array::from_fn(|_| Flown::new(&smear(wave, like.seconds, rng), like.metres))
            }),
            spread: std::array::from_fn(|i| {
                Flown::new(&spread(wave, rng), Self::pair(i) * air::SOUND_SPEED)
            }),
        }
    }

    /// When both of a pair of bins come on average, s.
    fn pair(bin: usize) -> f64 {
        f64::from(room::BIN) * (bin / 2 * 2 + 1) as f64
    }

    /// Those of each bin with its pair's: other echoes, as far away.
    fn other_spread(&self) -> impl Iterator<Item = &Flown> + Clone {
        (0..self.spread.len()).map(|i| &self.spread[i ^ 1])
    }
}

/// One fired round, computed ahead of time and ready to be heard from
/// anywhere.
pub struct Round {
    aged: [Wave; AGES],
    exposure: f64,
    thrown: Thrown,
    action: Option<Wave>,
    directivity: Directivity,
    pub velocity: f64,
    trail: Option<Trail>,
}

/// What comes back of the shock that a metre of the bullet's flight leaves.
struct Trail {
    thrown: Thrown,
    /// That of each of these waves, Pa^2 s.
    energy: f32,
    /// What its energy counts for against that of a blast at a metre.
    counts: f32,
}

impl Round {
    pub fn bake(gun: &Gun, muzzle: Muzzle, tuned: Burn, fouled: bool, rng: &mut Rng) -> Self {
        let fired = blast::fire(gun, muzzle, tuned, fouled, rng);
        let echoed = blast::travel(&fired.wave, 1.0, ECHOED);
        let thrown = Thrown::new(&echoed, rng);
        let shock = shockwave::left_behind(gun.cartridge, fired.velocity);
        let trail = shock.map(|(wave, counts)| {
            // As late in its wave as the blast is.
            let peak = echoed.iter().fold(0.0f32, |peak, p| peak.max(p.abs()));
            let lead = echoed.iter().take_while(|p| p.abs() < 0.02 * peak);
            let wave: Vec<f32> = lead.map(|_| 0.0).chain(wave).collect();
            Trail {
                thrown: Thrown::new(&wave, rng),
                energy: wave.iter().map(|p| p * p).sum::<f32>() / RATE as f32,
                counts: counts as f32,
            }
        });
        Self {
            trail,
            exposure: fired
                .wave
                .iter()
                .map(|p| f64::from(*p).powi(2))
                .sum::<f64>()
                / RATE,
            aged: std::array::from_fn(|i| {
                air::absorb(&blast::travel(&fired.wave, 1.0, age(i)), age(i)).into()
            }),
            thrown,
            action: action::cycle(gun, fired.recoil, rng).map(Into::into),
            directivity: fired.directivity,
            velocity: fired.velocity,
        }
    }

    fn aged(&self, distance: f32) -> Wave {
        self.aged[nearest_age(f64::from(distance))].clone()
    }
}

/// The bullet's shock as a source of the place's ringing, along its way.
struct Flight {
    /// How much later the shock sets out a metre on, s.
    slowness: f32,
    aim: Vec3,
    /// From the gun to who hears it, s.
    off: f32,
    /// Whether the blast comes before all else: the bullet goes away, and what
    /// it leaves behind rings after the shot has been heard.
    blast_first: bool,
    /// The metres of the way that the place rings of by [`room::KNOTS`].
    seen: [f32; room::KNOTS.len()],
    /// What [`Self::sent`] is on average over all ways, before it is told against
    /// that.
    sent: f32,
}

impl Flight {
    fn of(shot: &Shot, site: &Site, heard_from: Vec3) -> Self {
        let long = (shot.range)
            .min(site.clear(shot.muzzle, shot.aim))
            .min(shockwave::falls_silent(shot.round.velocity) as f32);
        let off = length(sub(shot.muzzle, heard_from)) / air::SOUND_SPEED as f32;
        let mut flight = Self {
            slowness: (1.0 / shot.round.velocity) as f32,
            aim: shot.aim,
            off,
            blast_first: off >= room::RINGS_AFTER
                && dot(sub(shot.muzzle, heard_from), shot.aim) >= 0.0,
            seen: [0.0; room::KNOTS.len()],
            sent: 1.0,
        };
        flight.sent = set_out_towards(Room::ALIKE, |way| flight.sent(way).sqrt());
        let from = sub(shot.muzzle, heard_from);
        flight.seen = site.map.along_a_line(
            from,
            shot.aim,
            long,
            shockwave::trail(shot.round.velocity),
            |way| flight.sent(way),
        );
        flight
    }

    /// The energy sent `way` against that sent all round: the shock leaves at
    /// right angles to its cone. [`WAYS`] are far apart, so it is taken to be wide
    /// enough for them not to miss it.
    fn sent(&self, way: Vec3) -> f32 {
        const WIDE: f32 = 0.3;
        let steep = air::SOUND_SPEED as f32 * self.slowness;
        (-0.5 * ((dot(way, self.aim) - steep) / WIDE).powi(2)).exp() / self.sent
    }

    /// The metres of it that the place rings of `after` seconds after the shot.
    fn rings(&self, after: f32) -> f32 {
        let next = room::KNOTS.partition_point(|t| *t < after);
        let then = next.min(room::KNOTS.len() - 1);
        let (before, was) = match next.checked_sub(1) {
            Some(before) => (room::KNOTS[before], self.seen[before]),
            None => (0.0, 0.0),
        };
        let sets_in = was <= f32::EPSILON;
        let start = if sets_in {
            before.max(self.off)
        } else {
            before
        };
        let gap = (room::KNOTS[then] - start).max(1e-3);
        let part = ((after - start) / gap).clamp(0.0, 1.0);
        let part = if sets_in && self.blast_first {
            part * part
        } else {
            part
        };
        was + part * (self.seen[then] - was)
    }
}

/// Plays how `site` rings of a sound that is not heard before `there` seconds
/// after it was made, until its lines do: `hear` gets each wave, when it comes
/// and its pressure. `strength` tells the energy by when, and of what set out by
/// which shares of [`WAYS`].
fn ring_early<'a>(
    site: &Site,
    there: f32,
    waves: impl Iterator<Item = &'a Flown> + Clone,
    strength: impl Fn(f32, [f32; WAYS.len()]) -> f32,
    hear: &mut dyn FnMut(&Flown, f32, [f32; 3], bool),
) -> Tail {
    let early = site.room.early.iter().zip(site.room.set_out);
    for (i, ((bin, set_out), wave)) in early.zip(waves.clone()).enumerate() {
        if let Some((when, left)) = still_to_come(i, there) {
            let part = left * strength(when, set_out);
            hear(wave, when, bin.map(|energy| (part * energy).sqrt()), false);
        }
    }
    let tail = Tail::of(site, there);
    for ((when, gains), wave) in tail.until_the_lines(site).zip(waves) {
        let lean = strength(when + 0.5 * room::BIN, site.room.set_out_late()).sqrt();
        hear(wave, when, gains.map(|gain| lean * gain), false);
    }
    tail
}

/// The blast in `site`. What `hear` gets last is for the place's lines. If more
/// is heard from some time on, `grows`, they are sent the rest then. Far from the
/// shot more comes the longer it rings: there they are sent it a piece at a time.
fn ring_of_blast<'a>(
    round: &'a Round,
    site: &Site,
    there: f32,
    waves: impl Iterator<Item = &'a Flown> + Clone,
    strength: impl Fn(f32, [f32; WAYS.len()]) -> f32,
    grows: Option<f32>,
    hear: &mut dyn FnMut(&Flown, f32, [f32; 3], bool),
) {
    /// So much more energy in a piece than in those before is worth a voice.
    const MORE: f32 = 1.15;
    /// Which part of all that is still to come is over when each begins.
    const PIECES: [f32; 5] = [0.0, 0.1, 0.3, 0.6, 1.0];
    let tail = ring_early(site, there, waves.clone(), &strength, hear);
    let over = |part: f32| tail.rings() - site.room.lateness[1] * (1.0 - part).ln();
    let strength = |when: f32| strength(when, site.room.set_out_late());
    // What reverberates has been scattered already.
    let late = &round.thrown.smeared[site.scattered()][0];
    let mut send = |wave: &Flown, when: f32, energy: f32| {
        let (at, left) = tail.sends_more(site, when, energy);
        hear(wave, at, left, true);
    };
    if let Some(when) = grows.filter(|when| *when > tail.rings()) {
        let before = strength(over(0.5).min(0.5 * (tail.rings() + when)));
        send(late, tail.rings(), before);
        if let Some(wave) = waves.last() {
            send(wave, when, strength(when) - before);
        }
        return;
    }
    let mut before = 0.0;
    for (piece, wave) in PIECES.windows(2).zip(std::iter::once(late).chain(waves)) {
        let by_then = strength(over(0.5 * (piece[0] + piece[1])));
        if by_then > MORE * before {
            send(wave, over(piece[0]), by_then - before);
            before = by_then;
        }
    }
}

/// The bullet's shock in `site`. The more of its way is heard the more the
/// place rings, long after the shot: each time the lines are sent what came to
/// it.
fn ring_of_bullet<'a>(
    trail: &'a Trail,
    flight: &Flight,
    site: &Site,
    there: f32,
    waves: impl Iterator<Item = &'a Flown> + Clone,
    hear: &mut dyn FnMut(&Flown, f32, [f32; 3], bool),
) {
    let strength = |after: f32| trail.counts * flight.rings(after);
    let tail = ring_early(site, there, waves, |after, _| strength(after), hear);
    let late = &trail.thrown.smeared[site.scattered()][0];
    let mut before = strength(tail.rings());
    hear(
        late,
        tail.sent,
        tail.left.map(|left| before.sqrt() * left),
        true,
    );
    let mut since = tail.rings();
    // Off other walls each time: the same wave again would be heard as one.
    for (knot, wave) in room::KNOTS.into_iter().zip(&trail.thrown.spread) {
        let by_then = strength(knot);
        if knot > since && by_then > before {
            // The shortest lines give back early what they are given: before the
            // blast there must be nothing.
            let sets_in = flight.blast_first && since == tail.rings();
            let when = if sets_in { knot } else { 0.5 * (since + knot) };
            let (at, left) = tail.sends_more(site, when, by_then - before);
            hear(wave, at, left, true);
            before = by_then;
        }
        since = since.max(knot);
    }
}

const COPIES_PER_MS: f64 = 12.0;

/// Which of [`SMEARS`] an echo that comes `metres` far is like.
fn nearest_smear(metres: f32) -> usize {
    let like = SMEARS.iter().position(|s| metres < s.up_to);
    like.unwrap_or(SMEARS.len() - 1)
}

/// How late what is smeared like [`SMEARS`]`[index]` comes on average, frames.
fn smeared_late(index: usize) -> f64 {
    0.5 * SMEARS[index].seconds * f64::from(OUTPUT_RATE)
}

/// The echo of `wave` off something rough: many small copies over `seconds`,
/// with the energy of one.
fn smear(wave: &[f32], seconds: f64, rng: &mut Rng) -> Vec<f32> {
    let count = (seconds * 1e3 * COPIES_PER_MS).max(8.0) as usize;
    /// What comes later than this many times `seconds` is lost in the rest.
    const LATEST: f64 = 2.5;
    let span = seconds * RATE;
    let copies: Vec<(usize, f32)> = (0..count)
        .map(|_| {
            let late = -f64::from(1.0 - rng.unit()).ln() * 0.5 * span;
            (late.min(LATEST * span) as usize, rng.signed())
        })
        .collect();
    scattered_copies(wave, &copies, (LATEST * span) as usize + 1)
}

/// What comes back in one [`room::BIN`] from all over a place: as much in every
/// part of it, for the next bin to go on from.
fn spread(wave: &[f32], rng: &mut Rng) -> Vec<f32> {
    let long = f64::from(room::BIN) * RATE;
    let count = (f64::from(room::BIN) * 1e3 * COPIES_PER_MS) as usize;
    let copies: Vec<(usize, f32)> = (0..count)
        .map(|i| {
            let part = (i as f64 + f64::from(rng.unit())) / count as f64;
            ((part * long) as usize, rng.signed())
        })
        .collect();
    scattered_copies(wave, &copies, long as usize + 1)
}

/// `wave` as often as `copies` has it, each so late and so strong, with the
/// energy of one.
fn scattered_copies(wave: &[f32], copies: &[(usize, f32)], latest: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; wave.len() + latest];
    for (late, size) in copies {
        for (o, w) in out[*late..].iter_mut().zip(wave) {
            *o += size * w;
        }
    }
    let energy = |w: &[f32]| w.iter().map(|x| x * x).sum::<f32>();
    let scale = (energy(wave) / energy(&out).max(1e-12)).sqrt();
    out.iter_mut().for_each(|x| *x *= scale);
    out
}

/// A shot as the world sees it.
#[derive(Clone, Copy)]
pub struct Shot<'a> {
    pub gun: &'a Gun,
    pub round: &'a Round,
    pub muzzle: Vec3,
    /// Where it is aimed, at length 1.
    pub aim: Vec3,
    /// How far the bullet flies before it hits something, m.
    pub range: f32,
    /// The listener sees the source of the crack or the passing bullet,
    /// though the gun is hidden.
    pub flies_over: bool,
    /// The listener's own gun, whose action they hear up close.
    pub own: bool,
    /// The frame it was fired at.
    pub at: f64,
    /// What surrounds the gun, if the listener does not see it.
    pub around: Option<Beyond<'a>>,
}

/// The place of a gun that is somewhere else than the listener.
#[derive(Clone, Copy)]
pub struct Beyond<'a> {
    pub site: &'a Site,
    /// What the mixer knows a [`Place`] that rings like it by.
    pub number: u32,
}

/// Where the listener's head is and which way it faces.
#[derive(Clone, Copy, Debug)]
pub struct Listener {
    pub position: Vec3,
    pub right: Vec3,
    pub ahead: Vec3,
    /// How fast the world runs for them, 1 or less.
    pub pace: f32,
}

/// The listener's surroundings with what is worked out from them once.
pub struct Site {
    pub around: Surroundings,
    pub room: Room,
    map: Map,
    /// [`Place::delays`] of the room.
    delays: [f32; 2],
    view: View,
}

impl Site {
    pub fn new(mut around: Surroundings) -> Self {
        for hit in &mut around.hits {
            hit.take_if(|h| !(are_finite([h.point, h.normal]) && h.distance.is_finite()));
        }
        let view = View::of(&around);
        let (room, map) = Room::and_map(&around, &view);
        Self {
            around,
            room,
            map,
            delays: Place::delays(&room),
            view,
        }
    }
}

impl Site {
    /// How far it is clear from somewhere in the place.
    fn clear(&self, from: Vec3, way: Vec3) -> f32 {
        let met = self.view.next(sub(from, self.view.middle), way);
        met.map_or(REACH, |(distance, _)| distance)
    }

    /// The front that `gate` is in, for sound that sets out `from` somewhere in
    /// the place.
    fn front(&self, gate: Vec3, from: Vec3) -> Option<Front<'_>> {
        /// So near a wall the gate is in it, m.
        const IN_IT: f32 = 1.0;
        let [gate, from] = [gate, from].map(|at| sub(at, self.view.middle));
        let upright = || self.view.planes.iter().filter(|p| p.normal[2].abs() < 0.5);
        let off = |p: &room::Plane| (dot(p.normal, gate) - p.offset).abs();
        let wall = upright()
            .filter(|p| p.offset < 0.0 && off(p) < IN_IT)
            .min_by(|a, b| off(a).total_cmp(&off(b)))?;
        let behind = |p: &room::Plane| dot(p.normal, from) - p.offset;
        let opposite = upright()
            .filter(|p| dot(p.normal, wall.normal) < -0.5)
            .min_by(|a, b| behind(a).total_cmp(&behind(b)));
        let depth = dot(wall.normal, sub(from, gate));
        let returns = |p| (2.0 * behind(p) + depth) / air::SOUND_SPEED as f32;
        Some(Front {
            wall,
            opposite,
            depth,
            returns: opposite.map_or(f32::INFINITY, returns),
        })
    }

    /// The part of the pressure of what reverberates that is left after `when`
    /// seconds.
    fn left_by(&self, when: f32) -> [f32; 3] {
        let over = when - room::RINGS_AFTER;
        (self.room.lateness).map(|late| (-0.5 * over / late).exp())
    }

    /// Which of [`SMEARS`] what the lines are sent has been through. They take
    /// what the air does after that.
    fn scattered(&self) -> usize {
        let begins = room::RINGS_AFTER * air::SOUND_SPEED as f32;
        nearest_smear((6.0 * self.room.mean_path).min(begins))
    }
}

/// The wall of a place that sound leaves it by.
struct Front<'a> {
    wall: &'a room::Plane,
    opposite: Option<&'a room::Plane>,
    /// How far from where the sound sets out it is, m.
    depth: f32,
    /// How long after that sound comes here from the other end of the place, s.
    returns: f32,
}

/// One way from the gun to the listener.
struct Path {
    /// The way's length, m, and the direction it comes in from.
    distance: f32,
    from: Vec3,
    /// How much louder than on average the blast is that way, which is in the
    /// gains.
    lean: f32,
    gains: [f32; 3],
}

impl Path {
    /// For a wave that has the air's losses in it as far as it was kept.
    fn gains_when_aged(&self) -> [f32; 3] {
        let whole = air::transmission(f64::from(self.distance));
        let (_, rest) = aged_for(f64::from(self.distance));
        std::array::from_fn(|b| {
            // From many miles off the air leaves nothing of the treble.
            if whole[b] > 0.0 {
                self.gains[b] * rest[b] / whole[b]
            } else {
                0.0
            }
        })
    }

    fn loudness(&self) -> f32 {
        self.gains.iter().sum()
    }
}

const FEWEST_METRES: f32 = 0.35;
/// About how far from the listener the traced sound of a place sets out, m.
const TRACED_FROM: f32 = 2.0;
const MOST_ECHOES: usize = 14;
const MOST_MIRRORS: usize = 6;

/// Everything the listener hears of `shot`, handed to `play` voice by voice.
pub fn compose(
    shot: &Shot,
    listener: &Listener,
    site: &Site,
    between: &Between,
    rng: &mut Rng,
    mut play: impl FnMut(Voice),
) {
    if !are_finite([shot.muzzle, shot.aim, listener.position]) {
        return;
    }
    let round = shot.round;
    let ways = ways(shot, listener, between);
    let direct = &ways[0];
    let head = Head::new(listener);
    let hear =
        |wave: Wave, gains: [f32; 3], path: &Path, rng: &mut Rng, play: &mut dyn FnMut(Voice)| {
            let gains = unsteady(gains, path.distance, rng);
            play(Voice {
                wave,
                at: shot.at + frames(path.distance),
                into: head.ears(path.from, gains),
            });
        };
    for path in &ways {
        hear(
            round.aged(path.distance),
            path.gains_when_aged(),
            path,
            rng,
            &mut play,
        );
    }

    let way_in = WayIn::of(shot.muzzle, listener.position, between);
    // What throws the sound back on the gun's side of an opening is known from
    // there, when anything is.
    let theirs = shot.around.map(|theirs| theirs.site);
    let (ours, by_the_door) = match &way_in {
        WayIn::Through(door) if theirs.is_some() => {
            let only = |side| WayIn::Through(Door { side, ..*door });
            (only(Side::Listener), Some(only(Side::Gun)))
        }
        WayIn::Shared(_) if theirs.is_some() => {
            let door = Door::beside(shot.muzzle, listener.position, between);
            (way_in, door.map(WayIn::Through))
        }
        _ => (way_in, None),
    };
    let next_door = theirs.zip(by_the_door.as_ref());
    let mut like_it = [0; SMEARS.len()];
    for (site, way_in, from_gun) in std::iter::once((site, &ours, false))
        .chain(next_door.map(|(site, way_in)| (site, way_in, true)))
    {
        for path in mirrored(shot, listener, site, way_in) {
            hear(
                round.aged(path.distance),
                path.gains_when_aged(),
                &path,
                rng,
                &mut play,
            );
        }
        for (path, smear, begins) in echoes(shot, listener, site, way_in, from_gun).gathered() {
            let echo = &round.thrown.smeared[smear][like_it[smear] % ALIKE];
            like_it[smear] += 1;
            let gains = unsteady(echo.gains(path.gains), path.distance, rng);
            play(Voice {
                wave: echo.wave.clone(),
                at: shot.at + begins,
                into: head.ears(path.from, gains),
            });
        }
    }
    let Fed {
        gains: fed,
        with_us,
        open,
        since,
        there,
    } = reverberant(shot, listener, direct, site, between);
    let threshold = Threshold::of(shot, listener, site, between);
    let later = threshold
        .as_ref()
        .map_or(0.0, |door| door.late() * door.farther);
    let (since, there) = (
        since + frames(later),
        there - later / air::SOUND_SPEED as f32,
    );
    let off = sub(shot.muzzle, listener.position);
    let leaning = |way: Vec3| round.directivity.towards(dot(way, shot.aim));
    let is_in = matches!(
        between,
        Between::Nothing | Between::Edges(_) | Between::Behind { .. }
    );
    // How strongly the place rings by then, against by a shot beside the
    // listener that sounded alike all round, where that would be `as_near`.
    let leaves_again = match &ours {
        WayIn::Through(door) => door.lets_out_again(site),
        _ => None,
    };
    let from_there = |after: f32, as_near: f32| match site.map.at(off, after, leaning) {
        Some((part, sure)) => as_near + sure * (part - as_near),
        None => as_near,
    };
    let spread = |after: f32, as_near: f32| {
        if is_in {
            return from_there(after, as_near);
        }
        let let_in = match leaves_again {
            Some((when, part)) if after >= when => 1.0 - part,
            _ => 1.0,
        };
        if with_us > 0.0 {
            let_in + with_us * (from_there(after, 1.0) - let_in)
        } else {
            let_in
        }
    };
    let by_theirs = (theirs.filter(|_| open > 0.0 && fed[1] > 0.0)).map(|theirs| {
        let late = ((since - shot.at) / f64::from(OUTPUT_RATE)) as f32;
        move |after: f32| {
            let part = open * (1.0 - with_us) / (16.0 * std::f32::consts::PI);
            part * rung_by(&theirs.room, &site.room, after, late) / fed[1].powi(2)
        }
    });
    let blast = |after: f32, set_out: [f32; WAYS.len()]| {
        let near = spread(after, set_out_towards(set_out, leaning));
        let near = near + by_theirs.as_ref().map_or(0.0, |more| more(after));
        (threshold.as_ref()).map_or(near, |door| door.rings(near, after))
    };
    let mut hear = |echo: &Flown, when: f32, gains: [f32; 3], in_lines: bool| {
        let gains = std::array::from_fn(|b| fed[b] * gains[b]);
        if is_faint(gains) {
            return;
        }
        let gains = echo.gains(gains);
        play(Voice {
            wave: echo.wave.clone(),
            at: since + f64::from(when * OUTPUT_RATE as f32),
            into: if in_lines {
                Destination::Place(gains)
            } else {
                head.ears(anywhere(rng), gains)
            },
        });
    };
    ring_of_blast(
        round,
        site,
        there,
        round.thrown.spread.iter(),
        blast,
        None,
        &mut hear,
    );
    if let Some(trail) = round.trail.as_ref().filter(|_| is_in) {
        let flight = Flight::of(shot, site, listener.position);
        let ours = (threshold.as_ref()).map_or(1.0, |door| (1.0 - door.late()).sqrt());
        ring_of_bullet(
            trail,
            &flight,
            site,
            there,
            trail.thrown.spread.iter(),
            &mut |echo, when, gains, in_lines| {
                hear(echo, when, gains.map(|gain| ours * gain), in_lines);
            },
        );
    }

    if let Some(theirs) = shot.around {
        ringing_out(shot, listener, between, theirs, &head, &mut play);
    }
    if shot.own || direct.distance < 25.0 {
        let rings =
            (threshold.as_ref()).map_or(1.0, |door| door.rings(1.0, room::RINGS_AFTER).sqrt());
        let fed = fed.map(|gain| rings * gain);
        working_action(shot, &ways, fed, site, &head, &mut play);
    }
    if shot.flies_over || !matches!(between, Between::Wall { .. }) {
        // Its echoes off the mirrors are looked for one by one, wherever the gun is.
        let to_mirrors = if shot.flies_over { &WayIn::Free } else { &ours };
        passing_bullet(shot, listener, site, to_mirrors, &head, &mut play);
        let echoes = scattered_shock(shot, listener, site, &ours, &head, &mut play);
        let to = sub(listener.position, shot.muzzle);
        let mut noise = rng.clone();
        // A broadband addition below 1% of the reflected energy
        // changes the level by under 0.05 dB. Use the room's middle
        // band and the same 45 dB floor as the ear.
        let mask = |time: f64| {
            let after = (time - (since - shot.at) / f64::from(OUTPUT_RATE)) as f32;
            let room = &site.room;
            let power = if after + 0.5 / (OUTPUT_RATE as f32) < there {
                0.0
            } else if after < room::RINGS_AFTER {
                room.early
                    .get((after / room::BIN) as usize)
                    .map_or(0.0, |bin| bin[1] / room::BIN)
            } else {
                let late = room.lateness[1].max(room::BIN);
                room.ringing[1] / late * ((room::RINGS_AFTER - after) / late).exp()
            };
            let blast = round.exposure * f64::from(power * fed[1] * fed[1]);
            (0.01 * (blast + echoes.power(time))).sqrt().max(0.00356)
        };
        crate::flight::render(
            shot.gun.cartridge,
            round.velocity,
            [
                dot(to, shot.aim).into(),
                length(cross(to, shot.aim)).into(),
                shot.range.into(),
            ],
            &mut noise,
            mask,
            |stretch| {
                let made = along(shot.muzzle, shot.aim, stretch.at as f32);
                let kept = to_mirrors.by(made).sqrt();
                if kept > 0.0 {
                    let gains = air::transmission(stretch.distance).map(|g| kept * g);
                    play(Voice {
                        wave: stretch.wave.into(),
                        at: shot.at + stretch.arrival * f64::from(OUTPUT_RATE),
                        into: head.ears(unit(sub(made, listener.position)), gains),
                    });
                }
            },
        );
    }
}

fn are_finite<const N: usize>(all: [Vec3; N]) -> bool {
    all.as_flattened().iter().all(|x| x.is_finite())
}

fn frames(distance: f32) -> f64 {
    f64::from(distance) / air::SOUND_SPEED * f64::from(OUTPUT_RATE)
}

/// The ways from the gun to the listener, the loudest first: when a wall stands
/// between them they lead through it and round it.
fn ways(shot: &Shot, listener: &Listener, between: &Between) -> Vec<Path> {
    let to = sub(listener.position, shot.muzzle);
    let distance = length(to).max(FEWEST_METRES);
    let towards = |way: Vec3| shot.round.directivity.towards(dot(unit(way), shot.aim));
    let straight = |left: [f32; 3]| {
        let air = air::transmission(f64::from(distance));
        let lean = towards(to);
        Path {
            distance,
            from: unit(sub(shot.muzzle, listener.position)),
            lean,
            gains: std::array::from_fn(|b| lean * air[b] * left[b] / distance),
        }
    };
    let Between::Wall {
        around,
        other,
        thickness,
        material,
        ..
    } = between
    else {
        return vec![straight(past_the_edges(
            shot.muzzle,
            listener.position,
            between,
        ))];
    };
    let round = |(way, edge): (&Way, [f32; 3])| {
        let long = way.long(shot.muzzle, listener.position).max(distance);
        let air = air::transmission(f64::from(long));
        let lean = towards(sub(way.bend, shot.muzzle));
        Path {
            distance: long,
            from: unit(sub(way.last(), listener.position)),
            lean,
            gains: std::array::from_fn(|b| lean * air[b] * edge[b]),
        }
    };
    let both = [around.as_ref(), other.as_ref()];
    let edges = acoustics::round_both(shot.muzzle, both, listener.position);
    let mut ways: Vec<Path> = (both.into_iter().zip(edges))
        .filter_map(|(way, edge)| way.zip(edge))
        .map(round)
        .chain([straight(through(*material, *thickness))])
        .collect();
    ways.sort_by(|a, b| b.loudness().total_cmp(&a.loudness()));
    ways
}

/// The part of the pressure that what stands beside the free way leaves.
pub(crate) fn past_the_edges(gun: Vec3, listener: Vec3, between: &Between) -> [f32; 3] {
    let edges = match *between {
        Between::Edges(edges) => edges,
        Between::Opening { at, wide, tall, .. } => {
            let [x, y, _] = sub(listener, gun);
            let aside = unit([-y, x, 0.0]);
            let post = |half: f32| Some(along(at, aside, half * wide));
            // The sill and lintel were measured at the height of the line of
            // sight, which can pass to either side of the middle of the frame.
            let sight = along(at, aside, -dot(sub(at, gun), aside));
            let level = |up: f32| move |far: f32| along(sight, [0.0, 0.0, up], far);
            [
                post(0.5),
                post(-0.5),
                tall[0].map(level(-1.0)),
                tall[1].map(level(1.0)),
            ]
        }
        Between::Nothing | Between::Behind { .. } | Between::Wall { .. } => return [1.0; 3],
    };
    between_edges(gun, edges, listener)
}

/// How high doors and windows are, m: so far below and above the line of sight,
/// when nothing else is known.
const HIGH: f32 = 2.2;
const TALL: [f32; 2] = [1.5, HIGH - 1.5];

fn high(tall: [Option<f32>; 2]) -> f32 {
    tall[0].unwrap_or(TALL[0]) + tall[1].unwrap_or(TALL[1])
}

/// How sound that something throws back gets from the gun to the listener.
enum WayIn {
    Free,
    /// Round a wall, a share of it.
    Shared(f32),
    /// Through an opening across the way.
    Through(Door),
}

struct Door {
    at: Vec3,
    wide: f32,
    tall: [Option<f32>; 2],
    /// Which way it leads, level, away from the gun.
    leads: Vec3,
    gun: Vec3,
    listener: Vec3,
    /// Where what throws it back has to be.
    side: Side,
    /// How far both sides of it are one place.
    same: f32,
}

impl Door {
    /// The opening whose near edge the sound comes round, by which the listener
    /// sees some of what is round the gun. Past two of them they see none of it.
    fn beside(gun: Vec3, listener: Vec3, between: &Between) -> Option<Self> {
        let Between::Wall {
            around:
                Some(Way {
                    bend: edge,
                    second: None,
                    ..
                }),
            shared,
            ..
        } = *between
        else {
            return None;
        };
        let [x, y, _] = sub(listener, gun);
        let through = unit([x, y, 0.0]);
        let off = sub(edge, gun);
        let ahead = dot(off, through);
        let [x, y, _] = sub(off, along([0.0; 3], through, ahead));
        let aside = x.hypot(y);
        if aside < 1e-3 {
            return None;
        }
        let wide = shared * std::f32::consts::TAU * length(off);
        Some(Self {
            at: along(edge, [x / aside, y / aside, 0.0], 0.5 * wide),
            wide,
            tall: [None; 2],
            leads: through,
            gun,
            listener,
            side: Side::Gun,
            same: 0.0,
        })
    }

    /// A shot from outside comes in as a beam, and the wall over against the door
    /// throws part of it out there again: how long after it came in, s, and how
    /// much of the energy.
    fn lets_out_again(&self, site: &Site) -> Option<(f32, f32)> {
        /// Walls that face each other, by the cosine.
        const FACING: f32 = -0.999;
        let Front { wall, opposite, .. } = site.front(self.at, self.at)?;
        let mirror = opposite.filter(|p| dot(p.normal, wall.normal) < FACING)?;
        let at = sub(self.at, site.view.middle);
        let there_and_back = 2.0 * (dot(mirror.normal, at) - mirror.offset);
        let came = sub(self.at, self.gun);
        let outside = dot(came, wall.normal);
        if outside <= 0.0 || there_and_back <= 0.0 {
            return None;
        }
        // By then the beam has gone on aside and grown wider.
        let gone_on = there_and_back / outside;
        let in_the_door = |came: f32, [from, to]: [f32; 2], [low, high]: [f32; 2]| {
            let beam = [from, to].map(|edge| came * gone_on + edge * (1.0 + gone_on));
            (beam[1].min(high) - beam[0].max(low)).max(0.0) / (beam[1] - beam[0]).max(1e-6)
        };
        let half = 0.5 * self.wide * length(came) / outside;
        let across = [-half, half];
        let along_the_wall = came[1] * wall.normal[0] - came[0] * wall.normal[1];
        let part_across = in_the_door(along_the_wall, across, across);
        let [below, above] = [0, 1].map(|i| self.tall[i].unwrap_or(TALL[i]));
        let upright = [-below, above];
        // Off the floor and the roof it comes out as by a door mirrored in them.
        let mirrored = (site.view.planes.iter())
            .filter(|p| p.normal[2].abs() > -FACING)
            .map(|p| {
                let twice = 2.0 * (p.offset * p.normal[2] - at[2]);
                (1.0 - p.scatter) * in_the_door(came[2], upright, [twice - above, twice + below])
            });
        let part_upright = in_the_door(came[2], upright, upright) + mirrored.sum::<f32>();
        let part = (1.0 - self.same) * (1.0 - mirror.scatter) * part_across * part_upright.min(1.0);
        Some((there_and_back / air::SOUND_SPEED as f32, part))
    }
}

fn level([x, y, _]: Vec3) -> Vec3 {
    unit([x, y, 0.0])
}

/// What a listener with a door at their back hears ring: the gun's place, which
/// they are in, and the one behind the door, which only what the gun sends in by
/// it sets ringing.
struct Threshold {
    /// How much of the energy of a shot at the listener's that one gets, and how
    /// much farther it has come, m.
    let_in: f32,
    farther: f32,
    /// How much of what rings around the listener is from there, by the bins of
    /// [`room::Room::comes`].
    there: [f32; room::BINS + 1],
    /// How far that goes for the last of it: well out of the door the map tells
    /// better how much gets there.
    holds: f32,
}

impl Threshold {
    fn of(shot: &Shot, listener: &Listener, site: &Site, between: &Between) -> Option<Self> {
        let Between::Behind {
            at,
            wide,
            tall,
            leads,
        } = *between
        else {
            return None;
        };
        let to = sub(at, shot.muzzle);
        let area = wide * high(tall);
        let lean = shot.round.directivity.towards(dot(unit(to), shot.aim));
        let past = dot(sub(listener.position, at), leads);
        let towards = |shares: [f32; 6], sign: f32| -> f32 {
            (room::AXES.iter().zip(shares))
                .map(|(way, share)| share * (sign * dot(*way, leads)).max(0.0).powi(2))
                .sum()
        };
        let out = (-past / search::BEFORE_A_DOOR).clamp(0.0, 1.0);
        Some(Self {
            holds: 1.0 - out * out,
            let_in: (lean.powi(2) * taken_up(area, length(to)) / leads_in(area, past)).min(1.0),
            farther: length(to).min(length(sub(listener.position, shot.muzzle))),
            there: site.room.comes.map(|shares| {
                /// What comes from the sides, as off the posts, tells nothing: then
                /// it is as with the last of it.
                const AS_THE_LAST: f32 = 0.3;
                let last = site.room.comes[room::BINS];
                let all = |sign: f32| towards(shares, sign) + AS_THE_LAST * towards(last, sign);
                // What comes from before the door is in part what came out by it.
                let (out, into) = (all(-1.0), all(1.0));
                out.powi(2) / (out.powi(2) + into.powi(2)).max(f32::MIN_POSITIVE)
            }),
        })
    }

    fn late(&self) -> f32 {
        self.there[room::BINS]
    }

    /// The energy `after` a shot, against by one beside the listener that sounded
    /// alike all round, where that would be `near` of what is heard by one in
    /// their place.
    fn rings(&self, near: f32, after: f32) -> f32 {
        let bin = (after / room::BIN) as usize;
        let part = match self.there.get(bin) {
            Some(part) if bin < room::BINS => *part,
            _ => self.holds * self.there[room::BINS],
        };
        (1.0 - part) * near + part * self.let_in
    }
}

/// Which part of all directions leads into the place behind a door of `area`
/// square metres from `past` metres behind it, or from before it.
fn leads_in(area: f32, past: f32) -> f32 {
    let door = taken_up(area, past.abs());
    if past > 0.0 { 1.0 - door } else { door }
}

#[derive(PartialEq)]
enum Side {
    Either,
    Gun,
    Listener,
}

impl WayIn {
    fn of(gun: Vec3, listener: Vec3, between: &Between) -> Self {
        match *between {
            Between::Nothing | Between::Edges(_) => Self::Free,
            Between::Wall { shared, .. } => Self::Shared(shared),
            Between::Opening {
                at,
                wide,
                tall,
                shared,
            } => Self::Through(Door {
                same: together(shared),
                at,
                wide,
                tall,
                leads: level(sub(listener, gun)),
                gun,
                listener,
                side: Side::Either,
            }),
            Between::Behind {
                at,
                wide,
                tall,
                leads,
            } => Self::Through(Door {
                same: 0.0,
                at,
                wide,
                tall,
                leads,
                gun,
                listener,
                side: Side::Either,
            }),
        }
    }

    /// The part of the energy that gets to the listener by `point`, which they
    /// see.
    fn by(&self, point: Vec3) -> f32 {
        match *self {
            Self::Free => 1.0,
            Self::Shared(shared) => shared,
            Self::Through(Door {
                at,
                wide,
                tall,
                leads: through,
                gun,
                listener,
                ref side,
                same,
            }) => {
                let past = |p: Vec3| dot(sub(p, at), through);
                let is_past = past(point) > 0.0;
                if !is_past && past(listener) <= 0.0 {
                    return 1.0;
                }
                if *side == (if is_past { Side::Gun } else { Side::Listener }) {
                    return 0.0;
                }
                let (from, to) = if is_past {
                    (gun, point)
                } else {
                    (point, listener)
                };
                let part = past(from) / (past(from) - past(to)).min(-1e-3);
                let [x, y, z] = sub(along(from, sub(to, from), part), at);
                let aside = (x * through[1] - y * through[0]).abs();
                let far = tall[usize::from(z > 0.0)].unwrap_or(HIGH);
                if aside < 0.5 * wide && z.abs() < far {
                    1.0
                } else {
                    same
                }
            }
        }
    }
}

/// Whether `mirror` reaches as far as `point` and both the listener and what is
/// mirrored there see it.
fn in_view(view: &View, mirror: usize, point: Vec3, listener: Vec3, mirrored: Vec3) -> bool {
    let seen = |at: Vec3| sub(at, view.middle);
    let point = seen(point);
    view.reaches(mirror, point)
        && !view.hides(mirror, seen(listener), point)
        && !view.hides(mirror, seen(mirrored), point)
}

/// Mirror images in the flat surfaces around the listener.
fn mirrored(shot: &Shot, listener: &Listener, site: &Site, way_in: &WayIn) -> Vec<Path> {
    let view = &site.view;
    let mut paths: Vec<Path> = (view.mirrors())
        .filter_map(|(i, mirror)| {
            let off = |from: Vec3| dot(mirror.normal, sub(from, view.middle)) - mirror.offset;
            let (height, ours) = (off(shot.muzzle), off(listener.position));
            if height <= 0.0
                || ours <= 0.0
                || (matches!(way_in, WayIn::Shared(_)) && height > ours + 5.0)
            {
                return None;
            }
            let image = along(shot.muzzle, mirror.normal, -2.0 * height);
            let way = sub(image, listener.position);
            let point = along(listener.position, way, ours / (ours + height));
            if !in_view(view, i, point, listener.position, shot.muzzle) {
                return None;
            }
            let distance = length(way).max(FEWEST_METRES);
            let lean = shot
                .round
                .directivity
                .towards(dot(unit(sub(point, shot.muzzle)), shot.aim));
            let air = air::transmission(f64::from(distance));
            let screened = way_in.by(point).sqrt();
            if screened == 0.0 {
                return None;
            }
            let mirrored = mirror.mirrored();
            Some(Path {
                distance,
                from: unit(way),
                lean,
                gains: std::array::from_fn(|b| {
                    screened * lean * air[b] * mirrored[b].sqrt() / distance
                }),
            })
        })
        .collect();
    paths.sort_by(|a, b| b.gains[0].total_cmp(&a.gains[0]));
    paths.truncate(MOST_MIRRORS);
    paths
}

/// What the rough parts of the surroundings throw back, gathered into a few
/// groups by how far it has come.
struct Echoes {
    groups: [Option<Group>; MOST_ECHOES],
    /// What of it comes first, m.
    first: f32,
}

#[derive(Clone, Copy)]
struct Group {
    energy: [f32; 3],
    /// The shortest, and all summed by `weight`.
    first: f32,
    distance: f32,
    from: Vec3,
    weight: f32,
}

impl Echoes {
    fn new(first: f32) -> Self {
        Self {
            groups: [None; MOST_ECHOES],
            first: first.clamp(1.0, 8.0),
        }
    }

    fn add(&mut self, from: Vec3, distance: f32, energy: [f32; 3]) {
        let slot = ((distance / self.first).max(1.0).log2() * 2.5) as usize;
        let group = self.groups[slot.min(MOST_ECHOES - 1)].get_or_insert(Group {
            energy: [0.0; 3],
            first: distance,
            distance: 0.0,
            from: [0.0; 3],
            weight: 0.0,
        });
        let weight = energy[0].max(1e-12);
        for (sum, e) in group.energy.iter_mut().zip(energy) {
            *sum += e;
        }
        group.first = group.first.min(distance);
        group.distance += weight * distance;
        group.from = along(group.from, from, weight);
        group.weight += weight;
    }

    /// Each with which of [`SMEARS`] it is like and the frame that begins in: its
    /// middle comes when the group does.
    fn gathered(self) -> impl Iterator<Item = (Path, usize, f64)> {
        self.groups.into_iter().flatten().map(|g| {
            let distance = g.distance / g.weight;
            let path = Path {
                distance,
                from: unit(g.from),
                lean: 1.0,
                gains: g.energy.map(f32::sqrt),
            };
            let smear = nearest_smear(distance);
            let begins = frames(distance) - smeared_late(smear);
            (path, smear, begins.max(frames(g.first)))
        })
    }
}

/// Where a ray from the listener, or from the gun, meets something rough.
struct Spot {
    point: Vec3,
    normal: Vec3,
    material: Material,
    /// How far the ray went, and how much of all round a square metre there is to
    /// whoever sent it, 1/m^2.
    distance: f32,
    shows: f32,
}

/// What the even rays met, for others to meet it too: each stands for what is
/// round where it got to, as flat as there.
struct Rough<'a> {
    seen: [Option<(Vec3, Vec3, &'a Hit)>; DIRECTIONS],
    ways: [Vec3; DIRECTIONS],
    met: [Option<Vec3>; DIRECTIONS],
}

impl<'a> Rough<'a> {
    fn of(around: &'a Surroundings) -> Self {
        let mut seen = [None; DIRECTIONS];
        for (seen, (way, hit)) in seen.iter_mut().zip(around.even_hits()) {
            *seen = Some((along(hit.point, way, -hit.distance), way, hit));
        }
        Self {
            seen,
            ways: std::array::from_fn(direction),
            met: std::array::from_fn(|i| around.hits[i].map(|hit| hit.point)),
        }
    }

    fn spot(origin: Vec3, hit: &Hit, point: Vec3) -> Spot {
        let to = sub(point, origin);
        let distance = length(to);
        Spot {
            point,
            normal: hit.normal,
            material: hit.material,
            distance,
            shows: (-dot(unit(to), hit.normal)).max(0.0) / distance.powi(2).max(0.01),
        }
    }

    /// Where the rays got to themselves.
    fn spots(&self) -> impl Iterator<Item = Spot> {
        (self.seen.iter().flatten()).map(|(origin, _, hit)| Self::spot(*origin, hit, hit.point))
    }

    /// Where one from somewhere else would: on what a ray stands for, or else on
    /// what goes on past that, as the ground does under rays that just miss it.
    fn met(&self, from: Vec3, way: Vec3) -> Option<Spot> {
        /// Cosines of how far off a ray that may be.
        const ROUND_IT: [f32; 2] = [0.95, 0.85];
        let mut nearest = [(REACH, None); 2];
        for (origin, towards, hit) in self.seen.iter().flatten() {
            let falls = -dot(way, hit.normal);
            let distance = -dot(sub(hit.point, from), hit.normal) / falls;
            if falls <= 0.0 || distance <= 0.0 || distance >= nearest[0].0 {
                continue;
            }
            let point = along(from, way, distance);
            let to = sub(point, *origin);
            let near = dot(to, *towards) / length(to);
            for (nearest, round_it) in nearest.iter_mut().zip(ROUND_IT) {
                if near > round_it && distance < nearest.0 {
                    *nearest = (distance, Some((*origin, *hit, point)));
                }
            }
        }
        let [on_it, past_it] = nearest.map(|(_, met)| met);
        let (origin, hit, point) = on_it.or(past_it)?;
        (self.is_there(origin, hit, point)).then(|| Self::spot(origin, hit, point))
    }

    /// Whether what `hit` met goes on to `point`: of all rays that would have met
    /// it, the one nearest to there did.
    fn is_there(&self, origin: Vec3, hit: &Hit, point: Vec3) -> bool {
        /// So far off it is still the same, m.
        const FLAT: f32 = 0.3;
        let over = -dot(sub(hit.point, origin), hit.normal);
        let to = sub(point, origin);
        let would_meet = |way: &Vec3| over < -dot(*way, hit.normal) * REACH;
        let nearest = (self.ways.iter().enumerate())
            .filter(|(_, way)| would_meet(way))
            .max_by(|a, b| dot(*a.1, to).total_cmp(&dot(*b.1, to)));
        nearest
            .and_then(|(i, _)| self.met[i])
            .is_some_and(|met| dot(sub(met, hit.point), hit.normal).abs() < FLAT)
    }
}

/// The part of what comes to a spot that it sends on to whoever sent rays all
/// round, by Lambert's law, when others get there `also` that thickly: each ray
/// stands for the less, the more there are.
fn sent_on(spot: &Spot, also: f32) -> f32 {
    4.0 * spot.shows / (DIRECTIONS as f32 * spot.shows + also)
}

/// The shot itself off the rough parts of a place, which is the listener's, or
/// as the gun sees it. What lies close to the other of the two gets a lot of the
/// sound and may fall between the rays, so that one looks round as well.
fn echoes(shot: &Shot, listener: &Listener, site: &Site, way_in: &WayIn, from_gun: bool) -> Echoes {
    /// How many rays the other sends.
    const BACK: usize = 16;
    let mut echoes = Echoes::new(length(sub(listener.position, shot.muzzle)));
    let other = if from_gun {
        listener.position
    } else {
        shot.muzzle
    };
    let rough = Rough::of(&site.around);
    let back = (0..BACK).filter_map(|i| rough.met(other, direction(i)));
    for spot in rough.spots().chain(back) {
        let to = sub(spot.point, other);
        let distance = length(to);
        let facing = -dot(unit(to), spot.normal);
        let let_in = way_in.by(spot.point);
        if facing <= 0.0 || let_in == 0.0 {
            continue;
        }
        let also = BACK as f32 * facing / (distance * distance).max(0.01);
        let distance = distance.max(1.0);
        let surface = spot.material.surface();
        let kept = surface.kept();
        let set_out = unit(sub(spot.point, shot.muzzle));
        let lean = shot.round.directivity.towards(dot(set_out, shot.aim));
        let way = distance + spot.distance;
        let air = air::transmission(f64::from(way));
        let share = sent_on(&spot, also) * facing / (distance * distance) * let_in;
        echoes.add(
            unit(sub(spot.point, listener.position)),
            way,
            std::array::from_fn(|b| share * surface.scatter * kept[b] * (lean * air[b]).powi(2)),
        );
    }
    echoes
}

/// How a place rings `after` seconds of what `other` rings with, that began
/// `late` seconds sooner, against how it rings of a shot in it. As if each
/// square metre between them were 16 pi large: sound that goes all ways alike
/// sends a quarter of its strength through a hole, and a shot's is spread over
/// 4 pi m^2 at 1 m.
fn rung_by(other: &Room, own: &Room, after: f32, late: f32) -> f32 {
    const STEPS: usize = 32;
    let now = own.strength(after);
    if now <= 0.0 {
        return 0.0;
    }
    let step = (after + late) / STEPS as f32;
    let sum = |i: usize| {
        let then = (i as f32 + 0.5) * step;
        other.strength(then) * own.strength(after + late - then)
    };
    (0..STEPS).map(sum).sum::<f32>() * step / now
}

/// How a shot sets the listener's own place ringing.
struct Fed {
    gains: [f32; 3],
    /// Which part of the energy is of the gun being in the same place.
    with_us: f32,
    /// How large a hole lets as much of the ringing of the gun's place into the
    /// listener's as all there is between them, m^2.
    open: f32,
    /// The frame from which on it rings by [`Room::early`] and what follows,
    /// and how long after that the shot itself gets to the listener, s.
    since: f64,
    there: f32,
}

/// The part of all directions that something `area` square metres large takes
/// up from `distance` metres, half of them at most.
fn taken_up(area: f32, distance: f32) -> f32 {
    let far = distance * distance;
    0.5 * (1.0 - (far / (far + area / std::f32::consts::PI)).sqrt())
}

/// How far the gun and the listener are in one place, by the share of what is
/// round the one that the other sees too.
fn together(shared: f32) -> f32 {
    /// With more than this there is nothing but a corner or a pillar between, or
    /// two of them.
    const SAME: f32 = 0.5;
    ((shared - SAME) / (1.0 - SAME)).clamp(0.0, 1.0)
}

/// What a room `mean_path` metres from wall to wall shows of a wall, m^2.
fn wall_of(mean_path: f32) -> f32 {
    // The mean way between the walls of a cube is two thirds of its side.
    let side = 1.5 * mean_path;
    side * side.min(HIGH * 1.5)
}

/// A place in which the gun is as well rings by one clock and as loud all
/// over: at its far end the shot is late, and part of the ringing is over. A
/// shot that comes in from somewhere else sets it ringing when it gets there,
/// with what the gun sends to where it gets in.
fn reverberant(
    shot: &Shot,
    listener: &Listener,
    direct: &Path,
    site: &Site,
    between: &Between,
) -> Fed {
    let whole = direct.distance / air::SOUND_SPEED as f32;
    let over = sub(listener.position, shot.muzzle);
    let towards = |at: Vec3| {
        let way = unit(sub(at, shot.muzzle));
        shot.round.directivity.towards(dot(way, shot.aim)).powi(2)
    };
    let (at, wide, high, same, walls, ours, leaks) = match *between {
        Between::Nothing | Between::Edges(_) | Between::Behind { .. } => {
            return Fed {
                gains: [1.0; 3],
                with_us: 1.0,
                open: 0.0,
                since: shot.at,
                there: whole,
            };
        }
        Between::Opening {
            at,
            wide,
            tall,
            shared,
        } => {
            let high = high(tall);
            let past = length(sub(listener.position, at));
            let ours = leads_in(wide * high, past);
            (at, wide, high, together(shared), [0.0; 3], ours, 0.0)
        }
        Between::Wall {
            other: _,
            around,
            shared,
            thickness,
            material,
        } => {
            let half_way = along(shot.muzzle, sub(listener.position, shot.muzzle), 0.5);
            let at = around.map_or(half_way, |way| way.last());
            let wide = shared * std::f32::consts::TAU * length(sub(at, shot.muzzle));
            let area = wall_of(site.room.mean_path);
            let straight = length(sub(listener.position, shot.muzzle));
            let off = (straight - 0.75 * site.room.mean_path).max(1.0);
            let onto = towards(listener.position) * taken_up(area, off);
            (
                at,
                wide,
                HIGH,
                together(shared),
                through(material, thickness).map(|kept| onto * kept * kept),
                1.0,
                area * through(material, thickness)[1].powi(2),
            )
        }
    };
    let outside = length(sub(at, shot.muzzle)).min(direct.distance);
    let air = air::transmission(f64::from(outside));
    // From close by what is let in goes all ways past the edges, not to the very
    // middle: that may be right at the muzzle.
    let past = along(at, unit(over), 0.5 * wide);
    let let_in = towards(past) * taken_up(wide * high, outside) / ours;
    let apart = outside * (1.0 - same);
    let let_in = walls.map(|wall| let_in + wall);
    let open = wide * high + leaks;
    let let_in: [f32; 3] = std::array::from_fn(|b| (let_in[b] * air[b] * air[b]).min(1.0));
    let both = let_in.map(|let_in| let_in + (1.0 - let_in) * same);
    Fed {
        gains: both.map(f32::sqrt),
        with_us: 1.0 - let_in[1] / both[1].max(f32::MIN_POSITIVE),
        open,
        since: shot.at + frames(apart),
        there: (direct.distance - apart) / air::SOUND_SPEED as f32,
    }
}

/// How the late ringing of a place is played, whose shot takes a while to get to
/// the listener. The mixer's lines are as long as they are, and the first of
/// what they give back may not be there before the shot: where they would have
/// to be sent it sooner for that, single waves stand in for them until they ring.
struct Tail {
    /// When it begins, and when the lines are sent it, s after the shot.
    starts: f32,
    sent: f32,
    /// How much later than it begins the lines ring, s.
    waits: f32,
    /// The part of the pressure left by then.
    left: [f32; 3],
}

impl Tail {
    fn of(site: &Site, there: f32) -> Self {
        let [shortest, mean] = site.delays;
        let starts = there.max(room::RINGS_AFTER);
        let sent = (starts - mean).max(there - shortest);
        let waits = sent + mean - starts;
        Self {
            starts,
            sent,
            waits,
            left: site.left_by(starts + waits),
        }
    }

    /// When the lines ring.
    fn rings(&self) -> f32 {
        self.starts + self.waits
    }

    /// When the lines are sent what comes to the place by `when`, and how much of
    /// the pressure, for that much more energy.
    fn sends_more(&self, site: &Site, when: f32, energy: f32) -> (f32, [f32; 3]) {
        let part = energy.max(0.0).sqrt();
        let left = site.left_by(when).map(|left| part * left);
        (self.sent + when - self.rings(), left)
    }

    /// What comes before the lines ring, [`room::BIN`] by [`room::BIN`]: when,
    /// and its pressure.
    fn until_the_lines(&self, site: &Site) -> impl Iterator<Item = (f32, [f32; 3])> {
        let (from, to) = (self.starts, self.starts + self.waits);
        let room = site.room;
        let left = move |when: f32, b: usize| {
            (-(when - room::RINGS_AFTER) / room.lateness[b]).exp() * room.ringing[b]
        };
        (0..)
            .map(move |i| from + i as f32 * room::BIN)
            .take_while(move |when| *when < to)
            .map(move |when| {
                let next = (when + room::BIN).min(to);
                let gains = std::array::from_fn(|b| (left(when, b) - left(next, b)).sqrt());
                (when, gains)
            })
    }
}

/// How much of what set out by `shares` of [`WAYS`] a shot sends that way,
/// `leaning` as it does: energy.
fn set_out_towards(shares: [f32; WAYS.len()], leaning: impl Fn(Vec3) -> f32) -> f32 {
    (WAYS.iter().zip(shares))
        .map(|(way, share)| share * leaning(*way).powi(2))
        .sum()
}

/// How much of what is in a place `after` a shot, before its back wall sends
/// anything, leaves by its front, `depth` metres off, which the shot sends `ahead` to, against as much
/// going all ways alike: energy.
///
/// Between the side walls sound keeps its speed along the place. What leaves only
/// now was that slow, and only what roughness turns round comes out straight.
fn leaves_open_ends(depth: f32, after: f32, ahead: f32) -> f32 {
    /// Of a scattered part all ways alike: the square of its share of the speed
    /// outwards, half of it being on its way in.
    const TURNED: f32 = 1.0 / 6.0;
    let along = (depth / (air::SOUND_SPEED as f32 * after)).min(1.0).powi(2);
    along * ahead + (1.0 - along) * TURNED
}

/// When the echoes of bin `i` start, s after the shot, and which part of them,
/// where the shot itself takes `there` seconds to: nothing comes before it.
fn still_to_come(i: usize, there: f32) -> Option<(f32, f32)> {
    const FIRST: f32 = TRACED_FROM / air::SOUND_SPEED as f32;
    let (from, to) = (i as f32 * room::BIN, (i + 1) as f32 * room::BIN);
    let start = from.max(there).max(FIRST);
    (start < to).then(|| (start, (to - start) / (to - from.max(FIRST))))
}

/// The place around a gun that is somewhere else than the listener goes on
/// ringing after the shot, and they hear it by the way out and through the
/// walls.
fn ringing_out(
    shot: &Shot,
    listener: &Listener,
    between: &Between,
    theirs: Beyond,
    head: &Head,
    play: &mut dyn FnMut(Voice),
) {
    let Beyond { site, number } = theirs;
    let Some(mouth) = let_out(shot.muzzle, listener.position, between, site) else {
        return;
    };
    // A place rings by one clock all over: how far in the gun is does not put
    // it off, but by the time the shot is at the mouth part of it is over.
    let since = shot.at + frames(mouth.outside);
    let there = mouth.inside / air::SOUND_SPEED as f32;
    let round = shot.round;
    let leaning = |way: Vec3| round.directivity.towards(dot(way, shot.aim));
    let out = Out {
        from: Bearing::new(mouth.from, head.right),
        wide: (mouth.wide / 2.0).atan2(mouth.outside).sin(),
    };
    // What gets out by the way out is what goes there; walls let all of it by.
    let outwards = (mouth.inside > 0.0).then(|| mouth.from.map(|x| -x));
    let goes_out = |after: f32| outwards.map_or(1.0, |way| site.room.goes(way, after));
    let mut hear = |echo: &Flown, when: f32, inside: [f32; 3], in_lines: bool| {
        let gains = std::array::from_fn(|b| mouth.gains[b] * inside[b]);
        if is_faint(gains) {
            return;
        }
        let gains = echo.gains(gains);
        play(Voice {
            wave: echo.wave.clone(),
            at: since + f64::from(when * OUTPUT_RATE as f32),
            into: if in_lines {
                Destination::Beyond {
                    place: number,
                    gains,
                    out,
                }
            } else {
                head.ears(mouth.from, gains)
            },
        });
    };
    let gate = along(listener.position, mouth.from, mouth.outside);
    let front = (mouth.inside > 0.0 && mouth.wide > 0.0)
        .then(|| site.front(gate, shot.muzzle))
        .flatten();
    let blast = |after: f32, set_out: [f32; WAYS.len()]| match &front {
        Some(front) if after < front.returns => {
            let ahead = leaning(unit(sub(gate, shot.muzzle)));
            leaves_open_ends(front.depth, after, ahead.powi(2))
        }
        _ => goes_out(after) * set_out_towards(set_out, leaning),
    };
    // Others than theirs, so that the place does not echo the listener's own.
    let waves = round.thrown.other_spread();
    let returns = front.as_ref().map(|front| front.returns);
    ring_of_blast(round, site, there, waves, blast, returns, &mut hear);
    if let Some(trail) = &round.trail {
        let flight = Flight::of(shot, site, shot.muzzle);
        ring_of_bullet(
            trail,
            &flight,
            site,
            there,
            trail.thrown.other_spread(),
            &mut hear,
        );
    }
}

/// Less than this against the shot itself is not worth a voice.
fn is_faint(gains: [f32; 3]) -> bool {
    gains.into_iter().fold(0.0, f32::max) < 1e-6
}

/// Where a place's ringing gets out to the listener.
struct Mouth {
    from: Vec3,
    /// From the gun to it and from it to the listener, m.
    inside: f32,
    outside: f32,
    /// How wide what lets it out is, m.
    wide: f32,
    /// The part of the pressure inside that they hear.
    gains: [f32; 3],
}

/// How a listener outside hears a place ring.
///
/// Sound that goes all ways alike is as strong seen through an opening as in
/// the place itself, from any distance: what counts is how much of what is
/// round the listener the opening takes up. The walls add what they let by.
fn let_out(gun: Vec3, listener: Vec3, between: &Between, theirs: &Site) -> Option<Mouth> {
    let by = |at: Vec3, inside: f32, outside: f32, wide: f32, elsewhere: f32, seen: [f32; 3]| {
        let air = air::transmission(f64::from(outside));
        Some(Mouth {
            from: unit(sub(at, listener)),
            inside,
            outside,
            wide,
            gains: std::array::from_fn(|b| (elsewhere * seen[b]).sqrt() * air[b]),
        })
    };
    let (around, shared, thickness, material) = match *between {
        Between::Nothing | Between::Edges(_) | Between::Behind { .. } => return None,
        Between::Opening {
            at,
            wide,
            tall,
            shared,
        } => {
            let (inside, outside) = (length(sub(at, gun)), length(sub(listener, at)));
            let seen = taken_up(wide * high(tall), outside);
            return by(at, inside, outside, wide, 1.0 - shared, [seen; 3]);
        }
        Between::Wall {
            other: _,
            around,
            shared,
            thickness,
            material,
        } => (around, shared, thickness, material),
    };
    let straight = length(sub(listener, gun)).max(FEWEST_METRES);
    let (inside, outside) = around.map_or((0.0, straight), |way| {
        let outside = length(sub(listener, way.last()));
        (way.long(gun, listener) - outside, outside)
    });
    let wide = shared * std::f32::consts::TAU * inside;
    let opening = taken_up(wide * HIGH, outside);
    let whole = wall_of(theirs.room.mean_path);
    let wall = taken_up(whole, (straight - 0.75 * theirs.room.mean_path).max(1.0));
    let walls = through(material, thickness);
    let by_the_wall = |b: usize| wall * walls[b] * walls[b];
    let seen = std::array::from_fn(|b| opening + by_the_wall(b));
    match around {
        Some(way) if opening > by_the_wall(1) => {
            by(way.last(), inside, outside, wide, 1.0 - shared, seen)
        }
        _ => by(gun, 0.0, straight, whole.sqrt(), 1.0 - shared, seen),
    }
}

/// The slide or bolt, heard by the same ways as the blast. It sounds alike all
/// round.
fn working_action(
    shot: &Shot,
    ways: &[Path],
    fed: [f32; 3],
    site: &Site,
    head: &Head,
    play: &mut dyn FnMut(Voice),
) {
    /// The receiver is nearer to the shooter than the muzzle.
    const BEHIND_THE_MUZZLE: f32 = 0.5;
    let Some(wave) = &shot.round.action else {
        return;
    };
    let mut first = f64::INFINITY;
    for path in ways {
        let distance = (path.distance - BEHIND_THE_MUZZLE).max(0.5);
        let nearer = path.distance / distance / path.lean;
        let at = shot.at + frames(distance);
        first = first.min(at);
        play(Voice {
            wave: wave.clone(),
            at,
            into: head.ears(path.from, path.gains.map(|g| g * nearer)),
        });
    }
    play(Voice {
        wave: wave.clone(),
        at: first + f64::from((room::RINGS_AFTER - site.delays[1]) * OUTPUT_RATE as f32),
        into: Destination::Place(fed),
    });
}

/// The bullet's shock as it reaches `ear`, and where on its way it was made.
fn shock_at(shot: &Shot, ear: Vec3) -> Option<(Crack, Vec3)> {
    let bullet = (shot.gun.cartridge, shot.round.velocity);
    crack_of(bullet, (shot.muzzle, shot.aim), shot.range, ear)
}

/// Where to check sight to a hidden gun's bullet. Prefer the crack, then
/// the closest point of a pass that reaches the listener's plane.
pub fn flight_sight_point(
    (gun, velocity): (&Gun, f64),
    line: (Vec3, Vec3),
    range: f32,
    ear: Vec3,
) -> Option<Vec3> {
    if let Some((_, made)) = crack_of((gun.cartridge, velocity), line, range, ear) {
        return Some(made);
    }
    let (from, aim) = line;
    let ahead = dot(sub(ear, from), aim);
    (gun.cartridge.bullet_length > 0. && velocity > 0. && ahead > 0. && ahead <= range)
        .then(|| along(from, aim, ahead))
}

fn crack_of(
    (cartridge, velocity): (&Cartridge, f64),
    (muzzle, aim): (Vec3, Vec3),
    range: f32,
    ear: Vec3,
) -> Option<(Crack, Vec3)> {
    let to = sub(ear, muzzle);
    let ahead = dot(to, aim);
    let aside = length(cross(to, aim));
    let crack = shockwave::crack(
        cartridge,
        velocity,
        f64::from(ahead),
        f64::from(aside),
        f64::from(range),
    )?;
    let made = along(muzzle, aim, crack.made_at as f32);
    Some((crack, made))
}

/// The bullet's shock off the rough parts of what is round the listener, each
/// as it sweeps over them: that reaches those whom it passes by.
fn scattered_shock(
    shot: &Shot,
    listener: &Listener,
    site: &Site,
    way_in: &WayIn,
    head: &Head,
    play: &mut dyn FnMut(Voice),
) -> ShockMask {
    let mut mask = ShockMask::default();
    let Some(trail) = &shot.round.trail else {
        return mask;
    };
    let echoes = off_the_bullet(shot, listener, site, way_in);
    for (i, (path, smear, begins)) in echoes.gathered().enumerate() {
        let echo = &trail.thrown.smeared[smear][i % ALIKE];
        mask.bins[i] = (
            begins / f64::from(OUTPUT_RATE),
            f64::from(trail.energy * path.gains[1].powi(2)),
        );
        play(Voice {
            wave: echo.wave.clone(),
            at: shot.at + begins,
            into: head.ears(path.from, echo.gains(path.gains)),
        });
    }
    mask
}

#[derive(Default)]
struct ShockMask {
    bins: [(f64, f64); MOST_ECHOES],
}

impl ShockMask {
    fn power(&self, time: f64) -> f64 {
        // The ear integrates over 35 ms, longer than the widest smear.
        const WINDOW: f64 = 0.035;
        self.bins
            .iter()
            .filter(|(start, _)| (0.0..WINDOW).contains(&(time - start)))
            .map(|(_, energy)| energy / WINDOW)
            .sum()
    }
}

/// What [`scattered_shock`] is made of.
fn off_the_bullet(shot: &Shot, listener: &Listener, site: &Site, way_in: &WayIn) -> Echoes {
    /// Nothing of it is before this, m.
    const FIRST: f32 = 4.0;
    let mut echoes = Echoes::new(FIRST);
    let Some(trail) = &shot.round.trail else {
        return echoes;
    };
    let rough = Rough::of(&site.around);
    let shocks = Shockwaves::of(shot, listener.position);
    let back = shocks.rays().filter_map(|(from, way)| rough.met(from, way));
    for spot in rough.spots().chain(back) {
        let let_in = way_in.by(spot.point);
        if let_in == 0.0 {
            continue;
        }
        let Some((crack, made)) = shock_at(shot, spot.point) else {
            continue;
        };
        let facing = -dot(unit(sub(spot.point, made)), spot.normal);
        if facing <= 0.0 {
            continue;
        }
        let surface = spot.material.surface();
        let kept = surface.kept();
        let flown = crack.distance as f32 + spot.distance;
        let air = air::transmission(f64::from(flown));
        // As for the shot itself, but it does not thin out as from a point.
        let share = sent_on(
            &spot,
            facing * shocks.shows(crack.made_at as f32, crack.distance as f32),
        ) * facing
            * let_in
            * crack.energy() as f32
            / trail.energy;
        echoes.add(
            unit(sub(spot.point, listener.position)),
            (crack.made_after * air::SOUND_SPEED) as f32 + flown,
            std::array::from_fn(|b| share * surface.scatter * kept[b] * air[b] * air[b]),
        );
    }
    echoes
}

/// The part of a bullet's way on which it is faster than sound, to look out from
/// in the directions that its shock goes. More rays set out from where the
/// listener is near.
struct Shockwaves<'a> {
    shot: &'a Shot<'a>,
    /// Where that is, how near, and the angles its two ends are seen at from there.
    nearest: f32,
    off: f32,
    ends: [f32; 2],
}

impl<'a> Shockwaves<'a> {
    /// Rays set out from so many places, and so many from each.
    const PLACES: usize = 8;
    const ROUND: usize = 4;

    fn of(shot: &'a Shot<'a>, ear: Vec3) -> Self {
        /// Nearer than this it is as good as there, m.
        const LEAST: f32 = 3.0;
        let to = sub(ear, shot.muzzle);
        let nearest = dot(to, shot.aim);
        let off = length(along(to, shot.aim, -nearest)).max(LEAST);
        let last = (shot.range).min(shockwave::falls_silent(shot.round.velocity) as f32);
        Self {
            shot,
            nearest,
            off,
            ends: [0.0, last.max(0.0)].map(|end| ((end - nearest) / off).atan()),
        }
    }

    /// Cosine of the angle to the bullet's way that its shock leaves it at.
    fn leans(&self, at: f32) -> f32 {
        (1.0 / shockwave::mach(self.shot.round.velocity, f64::from(at))).min(1.0) as f32
    }

    fn rays(&self) -> impl Iterator<Item = (Vec3, Vec3)> {
        let aim = self.shot.aim;
        let (aside, over) = across(aim);
        (0..Self::PLACES * Self::ROUND).map(move |i| {
            let [first, last] = self.ends;
            let part = ((i / Self::ROUND) as f32 + 0.5) / Self::PLACES as f32;
            let at = self.nearest + self.off * (first + part * (last - first)).tan();
            let ahead = self.leans(at);
            let aslant = (1.0 - ahead * ahead).sqrt();
            // Each place looks between where the last one did.
            let turn = std::f32::consts::TAU * i as f32 * (1.0 / Self::ROUND as f32 + 0.077);
            let (sin, cos) = turn.sin_cos();
            let way = along(
                along(aim.map(|x| x * ahead), aside, aslant * cos),
                over,
                aslant * sin,
            );
            (along(self.shot.muzzle, aim, at), way)
        })
    }

    /// How thickly these rays lie `away` metres from where they set out, `at` metres
    /// down the way, against ones that go one to each of 4 pi.
    fn shows(&self, at: f32, away: f32) -> f32 {
        let [first, last] = self.ends;
        let past = (at - self.nearest) / self.off;
        let a_metre =
            Self::PLACES as f32 / ((last - first).max(1e-6) * self.off * (1.0 + past * past));
        let ahead = self.leans(at);
        // The bullet slows down, and each next place looks further ahead.
        let spreads = 1.0 - ahead * ahead + away * ahead * shockwave::SPEED_LOST_PER_M as f32;
        2.0 * Self::ROUND as f32 * a_metre / (away * spreads).max(0.01)
    }
}

/// Two directions across `way`, and across each other.
fn across(way: Vec3) -> (Vec3, Vec3) {
    let other = if way[2].abs() < 0.9 {
        [0.0, 0.0, 1.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let aside = unit(cross(way, other));
    (aside, cross(aside, way))
}

/// The bullet's shock as it sweeps past, and off the mirrors around the
/// listener: each shows them another bullet, and stands in for another
/// listener whom that shock reaches.
fn passing_bullet(
    shot: &Shot,
    listener: &Listener,
    site: &Site,
    way_in: &WayIn,
    head: &Head,
    play: &mut dyn FnMut(Voice),
) {
    let mut hear = |crack: Crack, from: Vec3, kept: [f32; 3]| {
        let air = air::transmission(crack.distance);
        play(Voice {
            wave: crack.wave().into(),
            at: shot.at + crack.made_after * f64::from(OUTPUT_RATE) + frames(crack.distance as f32),
            into: head.ears(from, std::array::from_fn(|b| kept[b] * air[b])),
        });
    };
    if let Some((crack, made)) = shock_at(shot, listener.position) {
        hear(crack, unit(sub(made, listener.position)), [1.0; 3]);
    }
    let view = &site.view;
    for (i, mirror) in view.mirrors() {
        let off = |from: Vec3| dot(mirror.normal, sub(from, view.middle)) - mirror.offset;
        let ours = off(listener.position);
        if ours <= 0.0 {
            continue;
        }
        let Some((crack, made)) =
            shock_at(shot, along(listener.position, mirror.normal, -2.0 * ours))
        else {
            continue;
        };
        let height = off(made);
        let way = sub(along(made, mirror.normal, -2.0 * height), listener.position);
        let point = along(listener.position, way, ours / (ours + height));
        if height > 0.0 && in_view(view, i, point, listener.position, made) {
            let screened = way_in.by(point);
            let kept = mirror.mirrored().map(|kept| (screened * kept).sqrt());
            hear(crack, unit(way), kept);
        }
    }
}

/// Turbulent air makes each arrival swing in level, more the longer the way
/// and the higher the pitch.
fn unsteady(gains: [f32; 3], distance: f32, rng: &mut Rng) -> [f32; 3] {
    const DB_AT_100_M: [f32; 3] = [0.5, 1.5, 3.0];
    let far = (distance / 100.0).min(4.0).sqrt();
    std::array::from_fn(|b| {
        gains[b] * 10f32.powf(DB_AT_100_M[b] * far * rng.normal() as f32 / 20.0)
    })
}

/// Which way the listener's head is turned.
pub struct Head {
    right: Vec3,
    pace: f32,
}

impl Head {
    pub fn new(listener: &Listener) -> Self {
        Self {
            right: listener.right,
            pace: listener.pace,
        }
    }

    pub fn ears(&self, from: Vec3, gains: [f32; 3]) -> Destination {
        Destination::Head {
            from: Bearing::new(from, self.right),
            gains,
            pace: self.pace,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acoustics::boxed;
    use crate::arsenal::gun;
    use crate::interior::calibrate;
    use crate::mixer::{Crossover, Mixer};

    #[test]
    fn a_window_seen_near_one_post_keeps_its_sill_on_the_sightline() {
        let gun = [0.5, 4.0, 1.0];
        let listener = [0.5, -8.0, 1.0];
        let window = Between::Opening {
            at: [0.0, 0.0, 1.0],
            wide: 1.25,
            tall: [Some(0.03125), Some(1.125)],
            shared: 0.1,
        };
        let edges = Between::Edges([
            Some([0.625, 0.0, 1.0]),
            Some([-0.625, 0.0, 1.0]),
            Some([0.5, 0.0, 0.96875]),
            Some([0.5, 0.0, 2.125]),
        ]);
        assert_eq!(
            past_the_edges(gun, listener, &window),
            past_the_edges(gun, listener, &edges)
        );
    }

    const M4: &str = "Colt M4A1";

    fn round(muzzle: Muzzle) -> Round {
        let gun = gun(M4).unwrap();
        Round::bake(
            gun,
            muzzle,
            calibrate(gun.cartridge),
            true,
            &mut Rng::new(9),
        )
    }

    fn listener() -> Listener {
        Listener {
            position: [0.0; 3],
            right: [1.0, 0.0, 0.0],
            ahead: [0.0, 1.0, 0.0],
            pace: 1.0,
        }
    }

    fn shot(round: &Round, muzzle: Vec3, aim: Vec3, own: bool) -> Shot<'_> {
        Shot {
            gun: gun(M4).unwrap(),
            round,
            muzzle,
            aim,
            range: 300.0,
            flies_over: false,
            own,
            at: 0.0,
            around: None,
        }
    }

    fn voices(shot: &Shot, site: &Site, between: &Between) -> Vec<Voice> {
        let mut out = vec![];
        compose(shot, &listener(), site, between, &mut Rng::new(4), |v| {
            out.push(v)
        });
        out
    }

    fn field() -> Site {
        Site::new(boxed(
            [0.0; 3],
            [None, None, None, None, None, Some(1.6)],
            Material::Grass,
            Material::Grass,
        ))
    }

    fn hall() -> Site {
        Site::new(boxed(
            [0.0; 3],
            [
                Some(4.0),
                Some(3.0),
                Some(6.0),
                Some(5.0),
                Some(1.6),
                Some(1.6),
            ],
            Material::Concrete,
            Material::Concrete,
        ))
    }

    /// Energy heard in the half second after the first 60 ms, against all.
    fn tail(site: Site) -> f32 {
        let round = round(Muzzle::FlashHider);
        let mut mixer = Mixer::new();
        mixer.enter(Place::new(&site.room));
        voices(
            &shot(&round, [0.1, 0.8, -0.1], [0.0, 1.0, 0.0], true),
            &site,
            &Between::Nothing,
        )
        .into_iter()
        .for_each(|v| mixer.play(v));
        let mut out = vec![[0.0f32; 2]; 24_000];
        mixer.render(&mut out);
        let energy = |frames: &[[f32; 2]]| frames.iter().flatten().map(|x| x * x).sum::<f32>();
        energy(&out[2880..]) / energy(&out)
    }

    #[test]
    fn a_hall_rings_and_a_field_does_not() {
        let (inside, outside) = (tail(hall()), tail(field()));
        assert!(
            inside > 0.3 && outside < 0.3 * inside,
            "{inside} inside, {outside} outside"
        );
    }

    /// A wall from the left with its end 1 m to the right of the gun, and the
    /// listener on their way out from behind it.
    #[test]
    fn a_shot_does_not_jump_as_it_comes_into_sight() {
        let round = round(Muzzle::Bare);
        let shot = shot(&round, [0.0, 10.0, 0.0], [1.0, 0.0, 0.0], false);
        let edge = [1.0, 5.0, 0.0];
        let heard = |at: f32, between: &Between| {
            let listener = Listener {
                position: [at, 0.0, 0.0],
                ..listener()
            };
            ways(&shot, &listener, between)[0]
                .gains
                .map(|g| 20.0 * g.log10())
        };
        let level = |at: f32| {
            let between = if at < 2.0 {
                Between::Wall {
                    around: Some(Way::by(edge)),
                    other: None,
                    shared: 0.5,
                    thickness: 0.2,
                    material: Material::Brick,
                }
            } else {
                Between::Edges([Some(edge), None, None, None])
            };
            heard(at, &between)
        };
        let steps: Vec<[f32; 3]> = (0..60).map(|i| level(0.55 + 0.05 * i as f32)).collect();
        for (i, step) in steps.windows(2).enumerate() {
            for b in 0..3 {
                let change = step[1][b] - step[0][b];
                assert!((-0.2..1.6).contains(&change), "{i}, {b}: {change} dB");
            }
        }
        let whole = heard(3.5, &Between::Nothing);
        assert!((steps[59][2] - whole[2]).abs() < 0.5, "{steps:?} {whole:?}");
    }

    #[test]
    fn a_wall_in_the_way_takes_the_treble_first() {
        let round = round(Muzzle::FlashHider);
        let shot = shot(&round, [0.0, 40.0, 0.0], [1.0, 0.0, 0.0], false);
        let clear = ways(&shot, &listener(), &Between::Nothing)[0].gains;
        let wall = Between::Wall {
            around: Some(Way::by([3.0, 20.0, 0.0])),
            other: None,
            shared: 0.0,
            thickness: 0.2,
            material: Material::Concrete,
        };
        let shaded = ways(&shot, &listener(), &wall)[0].gains;
        assert!(shaded[0] < 0.5 * clear[0], "{shaded:?} {clear:?}");
        assert!(
            shaded[2] / clear[2] < 0.7 * shaded[0] / clear[0],
            "{shaded:?} {clear:?}"
        );
    }

    #[test]
    fn what_comes_through_a_wall_does_not_wait_for_what_goes_round() {
        let round = round(Muzzle::FlashHider);
        let shot = shot(&round, [0.0, 4.0, 0.0], [1.0, 0.0, 0.0], false);
        let wall = Between::Wall {
            around: Some(Way::by([6.0, 2.0, 0.0])),
            other: None,
            shared: 0.0,
            thickness: 0.1,
            material: Material::Plaster,
        };
        let mut ways = ways(&shot, &listener(), &wall);
        ways.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        let [through, round] = &ways[..] else {
            panic!("{} ways", ways.len());
        };
        assert!((through.distance - 4.0).abs() < 1e-3 && through.from[1] > 0.99);
        assert!((round.distance - 160f32.sqrt()).abs() < 1e-3 && round.from[0] > 0.9);
    }

    /// The slide fades into a wall's shadow as the blast does, at any lean.
    #[test]
    fn the_action_has_no_edge_to_fall_off() {
        let round = round(Muzzle::FlashHider);
        let level = |thickness: f32| {
            let shot = shot(&round, [0.0, 3.0, 0.0], [0.0, 1.0, 0.0], false);
            let wall = Between::Wall {
                around: None,
                other: None,
                shared: 0.0,
                thickness,
                material: Material::Fabric,
            };
            let ways = ways(&shot, &listener(), &wall);
            let mut loud = 0.0f32;
            working_action(
                &shot,
                &ways,
                [0.0; 3],
                &field(),
                &Head::new(&listener()),
                &mut |v| {
                    if let Destination::Head { gains, .. } = v.into {
                        loud += gains[2];
                    }
                },
            );
            loud
        };
        let mut before = level(0.004);
        for i in 1..60 {
            let now = level(0.004 * 1.06f32.powi(i));
            assert!(now <= before && now > 0.8 * before, "{i}: {now} {before}");
            before = now;
        }
    }

    #[test]
    fn a_gun_hidden_in_the_same_room_still_fills_it() {
        let round = round(Muzzle::FlashHider);
        let shot = shot(&round, [0.0, 4.0, 0.0], [1.0, 0.0, 0.0], false);
        let site = hall();
        let fed = |shared| {
            let wall = Between::Wall {
                other: None,
                around: None,
                shared,
                thickness: 0.2,
                material: Material::Concrete,
            };
            let direct = &ways(&shot, &listener(), &wall)[0];
            reverberant(&shot, &listener(), direct, &site, &wall).gains[1]
        };
        assert!(
            fed(1.0) > 0.95 && fed(0.0) < 0.05,
            "{} {}",
            fed(1.0),
            fed(0.0)
        );
        assert!((0.1..0.5).contains(&fed(0.25)), "{}", fed(0.25));
    }

    /// Between two pillars a gun is in the hall as well, not in another one.
    #[test]
    fn a_gun_past_two_pillars_rings_as_without_them() {
        let round = round(Muzzle::FlashHider);
        let shot = shot(&round, [0.0, 4.0, 0.0], [1.0, 0.0, 0.0], false);
        let site = hall();
        let rings = |between: &Between| {
            let sum = |v: &Voice| -> f32 {
                let gain = match v.into {
                    Destination::Ears([left, _]) => left.1[1],
                    Destination::Place(gains) => gains[1],
                    _ => 0.0,
                };
                gain.powi(2) * v.wave.iter().map(|p| p * p).sum::<f32>()
            };
            let voices = voices(&shot, &site, between);
            10.0 * voices.iter().skip(1).map(sum).sum::<f32>().log10()
        };
        let past = |shared| Between::Opening {
            at: [0.0, 1.0, 0.0],
            wide: 1.9,
            tall: [None, None],
            shared,
        };
        let free = rings(&Between::Nothing);
        let [all, most, little] = [1.0, 0.96, 0.4].map(|shared| rings(&past(shared)) - free);
        println!("{all} {most} {little}");
        assert!(
            all.abs() < 0.8 && most.abs() < 0.8 && little < -3.0,
            "{all} {most} {little}"
        );
    }

    #[test]
    fn a_shot_in_a_hall_rings_out_of_its_door() {
        let round = round(Muzzle::FlashHider);
        let hall = hall();
        let theirs = Beyond {
            site: &hall,
            number: 7,
        };
        let heard = |shared, around| {
            let wall = Between::Wall {
                other: None,
                around: Some(Way::by([0.0, 12.0, 0.0])),
                shared,
                thickness: 0.2,
                material: Material::Concrete,
            };
            let shot = Shot {
                around,
                ..shot(&round, [5.0, 15.0, 0.0], [0.0, 1.0, 0.0], false)
            };
            let mut mixer = Mixer::microphone();
            mixer.enter_beyond(7, Place::new(&hall.room));
            voices(&shot, &field(), &wall)
                .into_iter()
                .for_each(|v| mixer.play(v));
            let mut out = vec![[0.0f32; 2]; 48_000];
            mixer.render(&mut out);
            let late = &out[9_600..];
            late.iter().flatten().map(|x| x * x).sum::<f32>()
        };
        let (silent, closed) = (heard(0.06, None), heard(0.0, Some(theirs)));
        let (door, gate) = (heard(0.06, Some(theirs)), heard(0.24, Some(theirs)));
        assert!(door > 30.0 * silent, "{door} {silent}");
        assert!(door > 10.0 * closed && closed > 0.0, "{door} {closed}");
        assert!((2.0..6.0).contains(&(gate / door)), "{gate} {door}");
    }

    fn rendered(voices: Vec<Voice>, here: &Site, theirs: &Site) -> Vec<[f32; 2]> {
        let mut mixer = Mixer::microphone();
        mixer.enter(Place::new(&here.room));
        mixer.enter_beyond(7, Place::new(&theirs.room));
        voices.into_iter().for_each(|v| mixer.play(v));
        let mut out = vec![[0.0f32; 2]; 48_000];
        mixer.render(&mut out);
        out
    }

    /// Past the edge of the door the blast is gone, and the hall rings on as
    /// it did.
    #[test]
    fn a_hall_rings_alike_before_and_behind_the_edge_of_its_door() {
        let round = round(Muzzle::FlashHider);
        let hall = hall();
        let late = |between| {
            let shot = Shot {
                around: Some(Beyond {
                    site: &hall,
                    number: 7,
                }),
                ..shot(&round, [0.8, 16.0, 0.0], [0.0, 1.0, 0.0], false)
            };
            let out = rendered(voices(&shot, &field(), &between), &field(), &hall);
            let ringing = &out[4_800..];
            ringing.iter().flatten().map(|x| x * x).sum::<f32>()
        };
        let shared = 0.06;
        let before = late(Between::Opening {
            at: [0.0, 12.0, 0.0],
            wide: 1.5,
            tall: [None; 2],
            shared,
        });
        let behind = late(Between::Wall {
            other: None,
            around: Some(Way::by([0.7, 12.0, 0.0])),
            shared,
            thickness: 0.2,
            material: Material::Concrete,
        });
        let apart = 10.0 * (before / behind).log10();
        assert!(apart.abs() < 1.5, "{apart} dB");
    }

    /// Whoever stands in the door of a hall hears it ring as much on either side
    /// of the sill: with what a shot outside sends in, not with all of it.
    #[test]
    fn a_hall_behind_the_listener_rings_as_one_they_are_in() {
        let round = round(Muzzle::FlashHider);
        let mut around = boxed(
            [0.0; 3],
            [6.0, 6.0, 40.0, 11.0, 1.5, 1.6].map(Some),
            Material::Concrete,
            Material::Concrete,
        );
        for (i, hit) in around.hits.iter_mut().enumerate() {
            let is_floor = hit.is_some_and(|hit| hit.normal[2] > 0.5);
            if direction(i)[1] > 0.0 && !is_floor {
                *hit = None;
            }
        }
        let hall = Site::new(around);
        let shot = shot(&round, [0.0, 3.5, 0.0], [0.0, 1.0, 0.0], true);
        // The blast's is the first that the place's lines are sent.
        let late = |between| {
            let sent = voices(&shot, &hall, &between).into_iter();
            let mut rings = sent.filter_map(|voice| match voice.into {
                Destination::Place(gains) => Some(gains),
                _ => None,
            });
            20.0 * rings.next().unwrap()[1].log10()
        };
        let (wide, tall) = (1.2, [None; 2]);
        let within = late(Between::Opening {
            at: [0.0, 0.05, 0.0],
            wide,
            tall,
            shared: 0.05,
        });
        let before = late(Between::Behind {
            at: [0.0, -0.05, 0.0],
            wide,
            tall,
            leads: [0.0, -1.0, 0.0],
        });
        let whole = late(Between::Nothing);
        assert!((before - within).abs() < 3.0, "{within} {before}");
        assert!(before < whole - 10.0, "{before} {whole}");
    }

    #[test]
    fn a_door_behind_the_listener_hides_the_place_behind_it_from_the_gun() {
        let (gun, listener) = ([0.0, 4.0, 0.0], [0.0; 3]);
        let door = Between::Behind {
            at: [0.0, -0.5, 0.0],
            wide: 1.0,
            tall: [None; 2],
            leads: [0.0, -1.0, 0.0],
        };
        let way_in = WayIn::of(gun, listener, &door);
        for (point, free) in [
            ([5.0, 2.0, 0.0], true),
            ([-8.0, 0.0, 0.0], true),
            ([0.0, -9.0, 0.0], true),
            ([4.0, -4.0, 0.0], false),
        ] {
            assert_eq!(way_in.by(point), f32::from(u8::from(free)), "{point:?}");
        }
    }

    #[test]
    fn an_opening_lets_in_what_goes_through_it() {
        let (gun, listener) = ([0.0, 10.0, 0.0], [0.0; 3]);
        let door = Between::Opening {
            at: [0.0, 6.0, 0.0],
            wide: 2.0,
            tall: [None; 2],
            shared: 0.1,
        };
        let way_in = WayIn::of(gun, listener, &door);
        for (point, free) in [
            ([0.0, -3.0, 0.0], true),
            ([0.0, 5.0, -1.6], true),
            ([8.0, 0.0, 0.0], false),
            ([0.5, 12.0, 0.0], true),
            ([0.0, 0.0, 30.0], false),
        ] {
            assert_eq!(way_in.by(point), f32::from(u8::from(free)), "{point:?}");
        }
    }

    /// All that a room rings with in the end is what came in by the door, as
    /// often as the room gives back what it gets.
    #[test]
    fn a_room_gives_back_all_that_the_next_one_sends_in() {
        let small = [
            Some(2.0),
            Some(2.0),
            Some(1.5),
            Some(1.5),
            Some(1.2),
            Some(1.6),
        ];
        let small = boxed([0.0; 3], small, Material::Brick, Material::Wood);
        let own = hall().room;
        for other in [Room::of(&small), own] {
            const STEP: f32 = 0.004;
            let all =
                |room: &Room| (room.early.iter().map(|bin| bin[1]).sum::<f32>()) + room.ringing[1];
            let late = 0.01;
            let rings = |i: usize| {
                let after = (i as f32 + 0.5) * STEP;
                STEP * rung_by(&other, &own, after, late) * own.strength(after)
            };
            let sum: f32 = (0..1500).map(rings).sum();
            let expected = all(&other) * all(&own);
            assert!((sum / expected - 1.0).abs() < 0.1, "{sum} {expected}");
        }
    }

    /// Behind a door to a hall one's own room rings of that hall, not only of
    /// what comes straight in.
    #[test]
    fn the_next_room_sets_ones_own_ringing() {
        let round = round(Muzzle::FlashHider);
        let (own, theirs) = (hall(), hall());
        let wall = Between::Wall {
            other: None,
            around: Some(Way::by([0.0, 3.0, 0.0])),
            shared: 0.05,
            thickness: 0.2,
            material: Material::Concrete,
        };
        let rings = |around| {
            let mut shot = shot(&round, [2.0, 7.0, 0.0], [1.0, 0.0, 0.0], false);
            shot.around = around;
            let late = |v: &Voice| match v.into {
                Destination::Place(gains) => gains[1].powi(2),
                _ => 0.0,
            };
            voices(&shot, &own, &wall).iter().map(late).sum::<f32>()
        };
        let number = 7;
        let with = rings(Some(Beyond {
            site: &theirs,
            number,
        }));
        let more = 10.0 * (with / rings(None)).log10();
        assert!((3.0..17.0).contains(&more), "{more}");
    }

    /// Down a long tunnel only what a gun sends that way gets to the listener;
    /// in a closed hall the rest comes back.
    #[test]
    fn a_far_gun_rings_as_its_sound_has_spread() {
        let long = |ahead, behind| {
            Site::new(boxed(
                [0.0; 3],
                [Some(5.0), Some(4.0), ahead, behind, Some(4.0), Some(1.6)],
                Material::Concrete,
                Material::Concrete,
            ))
        };
        let part = |site: &Site, aim: f32| {
            let lean = |way: Vec3| 1.0 + 0.5 * aim * way[1];
            site.map.at([0.0, 40.0, 0.0], 0.16, lean).unwrap().0
        };
        let (hall, tunnel) = (long(Some(45.0), Some(8.0)), long(None, None));
        assert!((0.6..1.7).contains(&part(&hall, 0.0)));
        let away = |site: &Site| part(site, 1.0) / part(site, -1.0);
        let (closed, open) = (away(&hall), away(&tunnel));
        assert!(open < 0.4 && closed > 1.5 * open, "{open} {closed}");
        let beside = field().map.at([0.0, 0.9, 0.0], 0.1, |_| 1.0);
        assert!(beside.is_none());
    }

    /// The shot itself passes by 10 m off, dense as it is, when little has come
    /// back to the listener yet: that rings nowhere.
    #[test]
    fn what_has_not_met_a_wall_yet_makes_nothing_ring_more() {
        let walls = [Some(4.0), None, None, None, None, Some(1.6)];
        let yard = boxed([0.0; 3], walls, Material::Concrete, Material::Asphalt);
        let (part, sure) = (Site::new(yard).map)
            .at([0.0, 10.0, 0.0], 0.03, |_| 1.0)
            .unwrap();
        assert!(sure == 1.0 && part <= 1.0, "{part}");
    }

    /// The player steps out of an alley, the camera is still in it: what they
    /// fire goes off into the open, whether or not its mouth counts as a door.
    #[test]
    fn a_gun_just_out_of_an_alley_hardly_rings_in_it() {
        const MOUTH: f32 = 2.0;
        let walls = [Some(2.0), Some(2.0), None, Some(6.0), None, Some(1.6)];
        let mut around = boxed([0.0; 3], walls, Material::Concrete, Material::Asphalt);
        for (i, hit) in around.hits.iter_mut().enumerate() {
            if hit.is_some_and(|h| h.normal[2] == 0.0 && h.point[1] > MOUTH) {
                let way = acoustics::direction(i);
                *hit = (way[2] < -0.01).then(|| acoustics::Hit {
                    distance: 1.6 / -way[2],
                    point: way.map(|x| x * 1.6 / -way[2]),
                    normal: [0.0, 0.0, 1.0],
                    material: Material::Asphalt,
                });
            }
        }
        let alley = Site::new(around);
        let round = round(Muzzle::FlashHider);
        let rings = |ahead: f32, between: &Between| {
            let shot = shot(&round, [0.0, ahead, 0.0], [0.0, 1.0, 0.0], false);
            let late = |v: &Voice| match v.into {
                Destination::Place(gains) => Some(gains[1]),
                _ => None,
            };
            20.0 * (voices(&shot, &alley, between).iter())
                .find_map(late)
                .unwrap()
                .log10()
        };
        let mouth = Between::Opening {
            at: [0.0, MOUTH, 0.0],
            wide: 4.0,
            tall: [None; 2],
            shared: 1.0,
        };
        let beside = rings(0.5, &Between::Nothing);
        let [free, by_the_mouth] = [&Between::Nothing, &mouth].map(|way| rings(4.0, way) - beside);
        println!("{free} {by_the_mouth}");
        assert!(free < -4.0 && by_the_mouth < -4.0, "{free} {by_the_mouth}");
    }

    /// The air leaves nothing of the treble there, and nothing over nothing is
    /// not a gain.
    #[test]
    fn a_gun_beyond_all_hearing_has_gains_all_the_same() {
        let round = round(Muzzle::FlashHider);
        for far in [14_000.0, 20_000.0, 1e6] {
            let shot = shot(&round, [0.0, far, 0.0], [0.0, 1.0, 0.0], false);
            for voice in voices(&shot, &field(), &Between::Nothing) {
                let gains = match voice.into {
                    Destination::Ears(ears) => ears.map(|(_, gains)| gains).concat(),
                    Destination::Head { gains, .. }
                    | Destination::Place(gains)
                    | Destination::Beyond { gains, .. } => gains.to_vec(),
                };
                assert!(gains.iter().all(|g| g.is_finite()), "{far} m: {gains:?}");
            }
        }
    }

    #[test]
    fn a_broken_world_makes_no_broken_sound() {
        let round = round(Muzzle::FlashHider);
        let broken = [f32::NAN, 0.0, 1.0];
        let aim = shot(&round, [0.0, 5.0, 0.0], broken, false);
        assert!(voices(&aim, &field(), &Between::Nothing).is_empty());
        let mut around = boxed(
            [0.0; 3],
            [4.0, 4.0, 9.0, 9.0, 3.0, 1.65].map(Some),
            Material::Concrete,
            Material::Asphalt,
        );
        for hit in around.hits.iter_mut().step_by(3).flatten() {
            hit.normal = broken;
        }
        let hall = Site::new(around);
        assert!(hall.room.ringing.iter().all(|e| e.is_finite() && *e > 0.0));
        let mut mixer = Mixer::new();
        mixer.enter(Place::new(&hall.room));
        let shot = shot(&round, [0.0, 5.0, 0.0], [0.0, 1.0, 0.0], false);
        for voice in voices(&shot, &hall, &Between::Nothing) {
            mixer.play(voice);
        }
        let mut out = vec![[0.0f32; 2]; 24_000];
        mixer.render(&mut out);
        assert!(out.iter().flatten().all(|x| x.is_finite()));
    }

    /// However far off the gun is: what the lines need to get going is not taken
    /// from before the shot.
    #[test]
    fn a_far_gun_is_not_announced_by_its_echo() {
        let round = round(Muzzle::FlashHider);
        for far in [15.0, 25.0, 40.0, 60.0, 120.0] {
            let tunnel = Site::new(boxed(
                [0.0; 3],
                [4.0, 4.0, 130.0, 130.0, 4.0, 1.65].map(Some),
                Material::Concrete,
                Material::Asphalt,
            ));
            let shot = shot(&round, [0.0, far, 0.0], unit([0.1, 1.0, 0.0]), false);
            let mut mixer = Mixer::microphone();
            mixer.enter(Place::new(&tunnel.room));
            for voice in voices(&shot, &tunnel, &Between::Nothing) {
                mixer.play(voice);
            }
            let mut out = vec![[0.0f32; 2]; 48_000];
            mixer.render(&mut out);
            let there = (frames(far) as usize) + crate::pace::DELAY;
            let (before, after) = out.split_at(there - 48);
            let energy = |part: &[[f32; 2]]| part.iter().flatten().map(|x| x * x).sum::<f32>();
            assert!(energy(before) < 1e-6 * energy(after), "{far} m");
        }
    }

    /// What the three bands cannot tell apart: at 200 m the air has taken all of
    /// 30 kHz, and a good part of 8 kHz is left.
    #[test]
    fn an_echo_from_afar_has_no_ultrasound() {
        let round = round(Muzzle::FlashHider);
        let left = |echo: &Flown, hz: f64| {
            let turn = std::f64::consts::TAU * hz / RATE;
            let (mut re, mut im) = (0.0, 0.0);
            for (i, x) in echo.wave.iter().enumerate() {
                let (sin, cos) = (turn * i as f64).sin_cos();
                let part = std::f64::consts::PI * i as f64 / echo.wave.len() as f64;
                let x = part.sin().powi(2) * f64::from(*x);
                re += x * cos;
                im += x * sin;
            }
            re.hypot(im)
        };
        let of = |metres: f32, hz: f64| -> f64 {
            let alike = &round.thrown.smeared[nearest_smear(metres)];
            alike.iter().map(|echo| left(echo, hz).powi(2)).sum()
        };
        let drop = |hz| 10.0 * (of(200.0, hz) / of(20.0, hz)).log10();
        assert!(drop(30_000.0) < -40.0, "{}", drop(30_000.0));
        assert!(drop(8_000.0) > -30.0, "{}", drop(8_000.0));
    }

    /// The waves of a shot's early echoes, here and next door: two alike would
    /// make a tone of the time between them.
    #[test]
    fn no_two_early_echoes_of_a_shot_are_alike() {
        let round = round(Muzzle::FlashHider);
        let spread = &round.thrown.spread;
        for (i, Flown { wave, .. }) in spread.iter().enumerate() {
            for Flown { wave: other, .. } in &spread[..i] {
                let both: f32 = wave.iter().zip(&other[..]).map(|(a, b)| a * b).sum();
                let energy = |w: &[f32]| w.iter().map(|x| x * x).sum::<f32>();
                let alike = both / (energy(wave) * energy(other)).sqrt();
                assert!(alike.abs() < 0.5, "{i}: {alike}");
            }
        }
    }

    /// A blast pushes first.
    #[test]
    fn the_first_of_a_blast_is_pressure() {
        let round = round(Muzzle::Bare);
        let shot = shot(&round, [3.0, 20.0, 0.0], [0.0, -1.0, 0.0], false);
        let blast = voices(&shot, &field(), &Between::Nothing).remove(0);
        let out = rendered(vec![blast], &field(), &field());
        for ear in 0..2 {
            let peak = out.iter().fold(0.0f32, |m, f| m.max(f[ear].abs()));
            let first = out.iter().find(|f| f[ear].abs() > 0.3 * peak).unwrap();
            assert!(first[ear] > 0.0, "ear {ear}");
        }
    }

    /// The most any sound repeats itself 3 to 30 ms later, from 0 to 1.
    fn repeats(sound: &[f32]) -> f32 {
        let sharp: Vec<f32> = sound.windows(2).map(|w| w[1] - w[0]).collect();
        let alike = |late: usize| {
            let pairs = || sharp.iter().zip(&sharp[late..]);
            let both: f32 = pairs().map(|(a, b)| a * b).sum();
            let (one, other) = pairs().fold((0.0, 0.0), |(x, y), (a, b)| (x + a * a, y + b * b));
            both / (one * other).sqrt()
        };
        (144..1440).map(alike).fold(0.0, f32::max)
    }

    #[test]
    fn a_hall_heard_through_its_door_does_not_buzz() {
        let round = round(Muzzle::FlashHider);
        let hall = hall();
        let shot = Shot {
            around: Some(Beyond {
                site: &hall,
                number: 7,
            }),
            ..shot(&round, [5.0, 15.0, 0.0], [0.0, 1.0, 0.0], false)
        };
        let wall = Between::Wall {
            around: Some(Way::by([0.0, 12.0, 0.0])),
            other: None,
            shared: 0.24,
            thickness: 0.2,
            material: Material::Concrete,
        };
        for site in [field(), self::hall()] {
            let mut mixer = Mixer::microphone();
            mixer.enter(Place::new(&site.room));
            mixer.enter_beyond(7, Place::new(&hall.room));
            voices(&shot, &site, &wall)
                .into_iter()
                .for_each(|v| mixer.play(v));
            let mut out = vec![[0.0f32; 2]; 12_000];
            mixer.render(&mut out);
            let left: Vec<f32> = out.iter().map(|x| x[0]).collect();
            let again = repeats(&left);
            assert!(again < 0.25, "{again}");
        }
    }

    #[test]
    fn nothing_echoes_before_the_shot_is_heard() {
        let round = round(Muzzle::FlashHider);
        let shot = shot(&round, [0.0, 3.0, 0.0], [0.0, 1.0, 0.0], false);
        let corridor = Site::new(boxed(
            [0.0; 3],
            [
                Some(0.8),
                Some(0.8),
                Some(9.0),
                Some(9.0),
                Some(1.0),
                Some(1.6),
            ],
            Material::Concrete,
            Material::Concrete,
        ));
        assert!(corridor.room.early[0][1] > 0.0);
        let starts = |v: &Voice| {
            let peak = v.wave.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            let first = v.wave.iter().position(|x| x.abs() > 0.02 * peak).unwrap();
            v.at + first as f64 * f64::from(OUTPUT_RATE) / RATE
        };
        let heard = voices(&shot, &corridor, &Between::Nothing);
        let action = round.action.as_ref().unwrap();
        let blast = starts(&heard[0]);
        for echo in heard.iter().filter(|v| !std::ptr::eq(&*v.wave, &**action)) {
            assert!(starts(echo) > blast - 10.0, "{} {blast}", starts(echo));
        }
    }

    /// Neither the hall the gun is deep in nor the one the listener is in rings
    /// before the shot has come all the way, whichever part of it is the longer.
    #[test]
    fn a_shot_from_another_place_rings_nowhere_before_it_is_heard() {
        let round = round(Muzzle::FlashHider);
        let hall = hall();
        for (gun, door) in [(100.0, 7.0), (100.0, 93.0)] {
            let shot = Shot {
                around: Some(Beyond {
                    site: &hall,
                    number: 7,
                }),
                ..shot(&round, [0.0, gun, 0.0], [0.0, 1.0, 0.0], false)
            };
            let at = [0.0, door, 0.0];
            let shared = 0.1;
            for between in [
                Between::Opening {
                    at,
                    wide: 2.0,
                    tall: [None; 2],
                    shared,
                },
                Between::Wall {
                    other: None,
                    around: Some(Way::by(at)),
                    shared,
                    thickness: 0.2,
                    material: Material::Concrete,
                },
            ] {
                let mouth = let_out(shot.muzzle, [0.0; 3], &between, &hall).unwrap();
                assert_eq!((mouth.inside, mouth.outside), (gun - door, door));
                let [shortest, _] = hall.delays;
                let mut rings = 0;
                for voice in voices(&shot, &hall, &between) {
                    let first = match voice.into {
                        Destination::Head { .. } => voice.at,
                        _ => {
                            rings += 1;
                            voice.at + f64::from(shortest * OUTPUT_RATE as f32)
                        }
                    };
                    assert!(first > frames(gun) - 2.0, "{first} {between:?}");
                }
                // Ours, and theirs of the blast; the bullet's come in parts.
                assert!(rings > 2, "{rings}");
            }
        }
    }

    #[test]
    fn a_blast_is_kept_for_about_every_distance() {
        for i in 0..90 {
            let distance = 1.07f64.powi(i);
            let (kept, _) = aged_for(distance);
            assert!(
                (0.9..1.12).contains(&(kept / distance)),
                "{kept} {distance}"
            );
        }
    }

    /// Sound takes 70 ms from deep inside to the door, and by then most of what
    /// a yard sends back is over.
    /// Against the air all the way, however far the way that an echo is kept for.
    #[test]
    fn echoes_lose_in_the_air_what_their_own_way_takes() {
        let ours = Crossover::at(f64::from(OUTPUT_RATE));
        for metres in [
            20.0, 42.0, 44.0, 82.0, 99.0, 101.0, 129.0, 200.0, 290.0, 400.0, 550.0,
        ] {
            let kept = SMEARS[nearest_smear(metres)].metres;
            let gains = ours.fit(air::transmission(f64::from(metres) - kept));
            for hz in [250.0, 1_000.0, 2_000.0, 4_000.0, 8_000.0, 12_000.0] {
                let took = |metres: f64| air::absorption_db_per_m(hz) * metres;
                let exact = -took(f64::from(metres));
                let got = 20.0 * ours.response(gains, hz, f64::from(OUTPUT_RATE)).log10();
                let got = f64::from(got) - took(kept);
                // Less than this is left of nothing that was ever loud.
                if exact > -30.0 {
                    let off = got - exact;
                    assert!(off.abs() < 3.0, "{hz} Hz from {metres} m: {off:.1} dB off");
                }
            }
        }
    }

    #[test]
    fn a_front_hears_of_the_back_wall_when_sound_has_been_there() {
        let hangar = |back| {
            boxed(
                [0.0; 3],
                [
                    Some(12.0),
                    Some(8.0),
                    back,
                    Some(24.0),
                    Some(6.0),
                    Some(1.6),
                ],
                Material::Metal,
                Material::Concrete,
            )
        };
        let gate = [3.0, -24.0, 0.0];
        for (back, metres) in [
            (None, f32::INFINITY),
            (Some(290.0), 604.0),
            (Some(30.0), 84.0),
        ] {
            let site = Site::new(hangar(back));
            let front = site.front(gate, [0.0; 3]).unwrap();
            assert!((front.depth - 24.0).abs() < 0.5, "{}", front.depth);
            let sound = front.returns * air::SOUND_SPEED as f32;
            assert!(sound >= 0.97 * metres && sound <= 1.03 * metres, "{sound}");
        }
        assert!(field().front(gate, [0.0; 3]).is_none());

        // Straight behind the gun there is a window in the back wall.
        let mut around = hangar(Some(9.0));
        let behind = (0..crate::acoustics::RAYS)
            .max_by(|a, b| direction(*a)[1].total_cmp(&direction(*b)[1]))
            .unwrap();
        around.hits[behind] = None;
        let site = Site::new(around);
        let returns = site.front(gate, [0.0; 3]).unwrap().returns * air::SOUND_SPEED as f32;
        assert!((returns - 42.0).abs() < 2.0, "{returns}");
    }

    #[test]
    fn a_shot_before_a_door_leaves_by_it_again_and_one_beside_it_stays_in() {
        let office = Site::new(boxed(
            [0.0; 3],
            [4.0, 5.0, 3.0, 4.0, 1.4, 1.6].map(Some),
            Material::Plaster,
            Material::Concrete,
        ));
        let leaves = |gun| {
            let door = Door {
                at: [0.0, -4.0, 0.0],
                wide: 1.2,
                tall: [Some(1.6), Some(0.6)],
                leads: [0.0, 1.0, 0.0],
                gun,
                listener: [0.0; 3],
                side: Side::Either,
                same: 0.0,
            };
            door.lets_out_again(&office).unwrap()
        };
        let (when, near) = leaves([0.0, -10.0, 0.0]);
        assert!((when - 14.0 / 343.0).abs() < 0.003, "{when}");
        let far = leaves([0.0, -34.0, 0.0]).1;
        let aside = leaves([12.0, -10.0, 0.0]).1;
        // At the door again the beam is 10/3 as wide and as high, floor included.
        assert!((0.12..0.18).contains(&near), "{near}");
        assert!(far > 3.0 * near, "{near} {far}");
        assert!(aside < 0.01, "{aside}");
    }

    #[test]
    fn a_corridor_open_behind_is_so_whichever_way_it_runs() {
        for degrees in [0.0f32, 5.0, 11.0, 22.5] {
            let (sin, cos) = degrees.to_radians().sin_cos();
            let turned = |[x, y, z]: Vec3| [x * cos - y * sin, x * sin + y * cos, z];
            let back = |[x, y, z]: Vec3| [x * cos + y * sin, y * cos - x * sin, z];
            let walls = [
                ([1.0, 0.0, 0.0], 2.0),
                ([-1.0, 0.0, 0.0], 2.0),
                ([0.0, -1.0, 0.0], 10.0),
                ([0.0, 0.0, 1.0], 1.4),
                ([0.0, 0.0, -1.0], 1.6),
            ];
            let hits = std::array::from_fn(|i| {
                let way = back(direction(i));
                let met = |(out, off): (Vec3, f32)| Some((off / dot(way, out), out));
                let (distance, out) = (walls.into_iter().filter_map(met))
                    .filter(|(distance, _)| (0.0..300.0).contains(distance))
                    .min_by(|a, b| a.0.total_cmp(&b.0))?;
                Some(crate::acoustics::Hit {
                    distance,
                    point: along([0.0; 3], direction(i), distance),
                    normal: turned(out.map(|x| -x)),
                    material: Material::Concrete,
                })
            });
            let site = Site::new(crate::acoustics::Surroundings { hits });
            let front = site.front(turned([0.0, -10.0, 0.0]), [0.0; 3]).unwrap();
            assert_eq!(front.returns, f32::INFINITY, "{degrees} degrees");
        }
    }

    #[test]
    fn a_muzzle_right_in_a_doorway_is_let_in_as_one_before_it() {
        let round = round(Muzzle::Bare);
        let hall = field();
        let at = [0.0, 8.0, 0.0];
        let door = Between::Opening {
            at,
            wide: 0.6,
            tall: [Some(1.0), Some(1.0)],
            shared: 0.0,
        };
        let let_in = |before: f32| {
            let shot = shot(
                &round,
                along(at, [0.0, 1.0, 0.0], before),
                [0.0, 1.0, 0.0],
                false,
            );
            let direct = &ways(&shot, &listener(), &door)[0];
            reverberant(&shot, &listener(), direct, &hall, &door).gains[1]
        };
        let steps = [0.0, 1e-4, 0.1, 0.25].map(let_in);
        for pair in steps.windows(2) {
            assert!(
                (20.0 * (pair[1] / pair[0]).log10()).abs() < 3.0,
                "{steps:?}"
            );
        }
    }

    #[test]
    fn what_a_far_back_wall_sends_out_of_the_front_comes_when_it_is_there() {
        let mut round = round(Muzzle::Bare);
        round.trail = None;
        let gun = [0.0, 36.0, 0.0];
        let ringing = |back| {
            let hangar = Site::new(boxed(
                gun,
                [
                    Some(12.0),
                    Some(8.0),
                    back,
                    Some(24.0),
                    Some(6.0),
                    Some(1.6),
                ],
                Material::Metal,
                Material::Concrete,
            ));
            let gate = Between::Opening {
                at: [0.0, 12.0, 0.0],
                wide: 6.0,
                tall: [Some(1.6), Some(2.0)],
                shared: 0.0,
            };
            let shot = Shot {
                around: Some(Beyond {
                    site: &hangar,
                    number: 0,
                }),
                ..shot(&round, gun, [0.0, 1.0, 0.0], false)
            };
            let to_the_lines = |voice: Voice| match voice.into {
                Destination::Beyond { gains, .. } => {
                    Some((voice.at / f64::from(OUTPUT_RATE), gains[1]))
                }
                _ => None,
            };
            let sent: Vec<_> = (voices(&shot, &field(), &gate).into_iter())
                .filter_map(to_the_lines)
                .collect();
            sent
        };
        let (open, shut) = (ringing(None), ringing(Some(30.0)));
        assert_eq!((open.len(), shut.len()), (1, 2), "{open:?} {shut:?}");
        let louder = shut[1].1 / shut[0].1;
        assert!(shut[1].0 - shut[0].0 > 0.05 && louder > 0.7, "{shut:?}");
    }

    #[test]
    fn what_stays_in_a_place_open_at_both_ends_leaves_it_slowly() {
        let there = 24.0 / air::SOUND_SPEED as f32;
        assert!((leaves_open_ends(24.0, there, 1.0) - 1.0).abs() < 1e-3);
        let parts = [1.0, 2.0, 4.0, 8.0].map(|n| leaves_open_ends(24.0, n * there, 1.0));
        assert!(parts.is_sorted_by(|a, b| a > b), "{parts:?}");
        assert!((0.16..0.2).contains(&parts[3]), "{parts:?}");
    }

    #[test]
    fn a_gun_deep_in_a_yard_rings_out_less_than_one_by_the_gate() {
        let round = round(Muzzle::FlashHider);
        let yard = Site::new(boxed(
            [0.0; 3],
            [Some(5.0), Some(5.0), None, None, None, Some(1.6)],
            Material::Brick,
            Material::Concrete,
        ));
        let heard = |deep: f32| {
            // A gate as wide for both.
            let wall = Between::Wall {
                around: Some(Way::by([0.0, 12.0, 0.0])),
                other: None,
                shared: 0.4 / deep,
                thickness: 1.0,
                material: Material::Concrete,
            };
            let shot = shot(&round, [0.0, 12.0 + deep, 0.0], [0.0, 1.0, 0.0], false);
            let theirs = Beyond {
                site: &yard,
                number: 7,
            };
            let mut voices = vec![];
            let head = Head::new(&listener());
            ringing_out(&shot, &listener(), &wall, theirs, &head, &mut |v| {
                voices.push(v)
            });
            voices.retain(|v| matches!(v.into, Destination::Head { .. }));
            let first = voices.iter().map(|v| v.at).fold(f64::INFINITY, f64::min);
            assert!(first > frames(12.0 + deep) - 1.0, "{first}");
            let energy = |v: &Voice| match v.into {
                Destination::Head { gains, .. } => gains[1].powi(2),
                _ => 0.0,
            };
            voices.iter().map(energy).sum::<f32>()
        };
        let (near, far) = (heard(4.0), heard(24.0));
        assert!(far < 0.6 * near, "{far} {near}");
    }

    #[test]
    fn each_part_of_the_early_echoes_runs_on_into_the_next() {
        let click = [1.0f32];
        let long = (f64::from(room::BIN) * RATE) as usize;
        let mut rng = Rng::new(3);
        let mut thirds = [0.0f32; 3];
        for _ in 0..200 {
            let part = spread(&click, &mut rng);
            for (i, x) in part.iter().enumerate() {
                thirds[(3 * i / long).min(2)] += x * x;
            }
        }
        let [first, _, last] = thirds;
        assert!((first / last - 1.0).abs() < 0.1, "{thirds:?}");
    }

    #[test]
    fn close_passes_keep_their_direction_and_arrival_at_long_range() {
        let bullet = (&crate::cartridge::NATO556, 880.0);
        let aim = unit([3.0, -4.0, 0.0]);
        let right = [0.8, 0.6, 0.0];
        for far in [10.0, 60.0, 200.0] {
            for miss in [0.1, 0.5, 3.0, 5.0] {
                for side in [-1.0, 1.0] {
                    let muzzle = along(right.map(|x| x * miss * side), aim, -far);
                    let (c, made) = crack_of(bullet, (muzzle, aim), 300.0, [0.0; 3]).unwrap();
                    let cosine = 1.0 / shockwave::mach(bullet.1, c.made_at);
                    let lateral = (1.0 - cosine * cosine).sqrt();
                    let bearing = dot(unit(made), right) * side;
                    assert!(
                        (f64::from(bearing) - lateral).abs() < 0.002,
                        "{far} {miss} {c:?}"
                    );
                    let path = f64::from(miss) / lateral;
                    let at = f64::from(far) - path * cosine;
                    let k = shockwave::SPEED_LOST_PER_M;
                    let arrival = (k * at).exp_m1() / (k * bullet.1) + path / air::SOUND_SPEED;
                    let heard = c.made_after + c.distance / air::SOUND_SPEED;
                    assert!((heard - arrival).abs() < 1e-6, "{far} {miss} {c:?}");
                }
            }
        }
    }

    #[test]
    fn the_blast_of_a_far_gun_comes_after_its_bullet() {
        let round = round(Muzzle::FlashHider);
        let shot = shot(&round, [0.0, 100.0, 0.0], unit([0.04, -1.0, 0.0]), false);
        let site = field();
        let heard = voices(&shot, &site, &Between::Nothing);
        let blast = heard[0].at;
        // By way of the ground everything takes longer.
        let crack = heard.iter().map(|v| v.at).fold(f64::MAX, f64::min);
        // 100 m at 347 m/s is 288 ms; the bullet is there in about 120.
        assert!((blast - 0.288 * 48_000.0).abs() < 100.0, "{blast}");
        assert!(
            (0.10 * 48_000.0..0.16 * 48_000.0).contains(&crack),
            "{crack}"
        );
    }

    /// Over a floor the listener's image under it hears the shock a little later
    /// than they do: by the longer way aside, as steep as the shock's cone is.
    /// Over the edge of a roof one sees the street, which goes on below the
    /// house.
    #[test]
    fn a_street_does_not_echo_through_the_roof_one_stands_on() {
        const HIGH: f32 = 10.0;
        const HALF: f32 = 6.0;
        let ears = 1.65;
        let hits = std::array::from_fn(|i| {
            let way = crate::acoustics::direction(i);
            let down = -way[2];
            let at = |distance: f32| Hit {
                distance,
                point: way.map(|x| x * distance),
                normal: [0.0, 0.0, 1.0],
                material: Material::Asphalt,
            };
            let roof = at(ears / down);
            let is_roof = roof.point[0].abs().max(roof.point[1].abs()) < HALF;
            (down > 0.02).then(|| {
                if is_roof {
                    roof
                } else {
                    at((ears + HIGH) / down)
                }
            })
        });
        let site = Site::new(Surroundings { hits });
        let round = round(Muzzle::Bare);
        let shot = shot(&round, [0.8, 1.5, -0.2], [0.0, 1.0, 0.0], true);
        let paths = mirrored(&shot, &listener(), &site, &WayIn::Free);
        assert_eq!(paths.len(), 1);
        assert!(paths[0].distance < 5.0, "{}", paths[0].distance);
    }

    /// Behind a car the gun is out of sight, and its bullets still come by overhead.
    #[test]
    fn a_bullet_over_the_car_cracks_and_one_into_the_wall_does_not() {
        let round = round(Muzzle::FlashHider);
        let hidden = Between::Wall {
            around: None,
            other: None,
            shared: 0.0,
            thickness: 1.8,
            material: Material::Metal,
        };
        let past = shot(&round, [2.0, -60.0, 1.0], [0.0, 1.0, 0.0], false);
        let over = Shot {
            flies_over: true,
            ..past
        };
        let heard = |shot| voices(shot, &field(), &hidden).len();
        assert!(heard(&over) > heard(&past));
        let made = flight_sight_point(
            (past.gun, round.velocity),
            (past.muzzle, past.aim),
            past.range,
            [0.0; 3],
        );
        let made = made.expect("it is faster than sound");
        assert!(made[1] > -10.0 && made[1] < 0.0, "{made:?}");
        let stopped = flight_sight_point(
            (past.gun, round.velocity),
            (past.muzzle, past.aim),
            30.0,
            [0.0; 3],
        );
        assert!(stopped.is_none());
    }

    #[test]
    fn a_slow_pass_is_heard_on_both_sides_only_when_there_is_a_way() {
        let gun = gun("Colt M1911A1").unwrap();
        let round = Round::bake(
            gun,
            Muzzle::Bare,
            calibrate(gun.cartridge),
            false,
            &mut Rng::new(9),
        );
        assert!(round.velocity < air::SOUND_SPEED);
        let pass = Shot {
            gun,
            ..shot(&round, [-32., 1., 0.], [1., 0., 0.], false)
        };
        let sight = |range| {
            flight_sight_point(
                (gun, round.velocity),
                (pass.muzzle, pass.aim),
                range,
                [0.; 3],
            )
        };
        assert_eq!(sight(pass.range), Some([0., 1., 0.]));
        assert_eq!(sight(31.), None);
        let stopped = Shot { range: 0., ..pass };
        let site = Site::new(Surroundings::OPEN);
        let wall = Between::Wall {
            around: None,
            other: None,
            shared: 0.,
            thickness: 1.,
            material: Material::Brick,
        };
        assert_eq!(
            voices(&pass, &site, &wall).len(),
            voices(&stopped, &site, &wall).len()
        );
        let visible = Shot {
            flies_over: true,
            ..pass
        };
        assert!(voices(&visible, &site, &wall).len() > voices(&pass, &site, &wall).len());
        let direct = voices(&stopped, &site, &Between::Nothing).len();
        let heard = voices(&pass, &site, &Between::Nothing);
        let sides: Vec<_> = heard[direct..]
            .iter()
            .filter_map(|v| match v.into {
                Destination::Head { from, .. } => Some(from.side),
                _ => None,
            })
            .collect();
        assert!(sides.len() <= 16);
        assert!(
            sides.iter().any(|&x| x < -0.5) && sides.iter().any(|&x| x > 0.5),
            "{sides:?}"
        );
    }

    #[test]
    fn a_passing_bullet_echoes_off_the_ground() {
        let round = round(Muzzle::Suppressor);
        let site = Site::new(boxed(
            [0.0; 3],
            [None, None, None, None, None, Some(1.6)],
            Material::Concrete,
            Material::Concrete,
        ));
        let mut cracks = vec![];
        let shot = shot(&round, [3.0, -50.0, 0.0], [0.0, 1.0, 0.0], false);
        let head = Head::new(&listener());
        passing_bullet(&shot, &listener(), &site, &WayIn::Free, &head, &mut |v| {
            cracks.push(v)
        });
        let [straight, echo] = &cracks[..] else {
            panic!("{} cracks", cracks.len());
        };
        let mach = round.velocity * (-0.0011f64 * 48.0).exp() / air::SOUND_SPEED;
        let steep = (mach * mach - 1.0).sqrt() / mach;
        let later = (3.0f64.hypot(3.2) - 3.0) * steep / air::SOUND_SPEED;
        let heard = (echo.at - straight.at) / f64::from(OUTPUT_RATE);
        assert!((heard / later - 1.0).abs() < 0.03, "{heard} {later}");
    }

    /// Nobody behind the muzzle hears the shock itself, only what it leaves in
    /// the hall.
    /// The shock itself only ever goes ahead.
    #[test]
    fn whoever_stands_behind_the_gun_hears_the_bullet_off_the_houses() {
        let street = [Some(9.0), Some(13.0), None, None, None, None];
        let heard = |material: Material| {
            let site = Site::new(boxed([0.0; 3], street, material, Material::Asphalt));
            let round = round(Muzzle::Suppressor);
            let shot = shot(&round, [0.5, 2.0, 0.0], [0.0, 1.0, 0.0], false);
            let mut voices = vec![];
            scattered_shock(
                &shot,
                &listener(),
                &site,
                &WayIn::Free,
                &Head::new(&listener()),
                &mut |v| voices.push(v),
            );
            let loud = |v: &Voice| v.into.ears().map_or(0.0, |[left, _]| left.1[1].powi(2));
            voices.iter().map(loud).sum::<f32>()
        };
        let (rough, smooth) = (heard(Material::Stone), heard(Material::Glass));
        assert!(smooth > 0.0 && rough > 3.0 * smooth, "{rough} {smooth}");
    }

    #[test]
    fn a_silenced_rifle_leaves_a_hall_ringing_with_its_bullet() {
        let round = round(Muzzle::Suppressor);
        let site = hall();
        let sent = |range: f32| {
            let shot = Shot {
                range,
                ..shot(&round, [0.2, 0.7, -0.15], [0.0, 1.0, 0.0], true)
            };
            let heard = voices(&shot, &site, &Between::Nothing);
            let energy = heard.iter().map(|v| match v.into {
                Destination::Place(gains) => {
                    gains[1].powi(2) * v.wave.iter().map(|p| p * p).sum::<f32>()
                }
                _ => 0.0,
            });
            energy.sum::<f32>()
        };
        let (blast, both) = (sent(0.0), sent(300.0));
        assert!(both > 4.0 * blast, "{both} {blast}");
    }

    #[test]
    fn a_gun_on_the_right_is_heard_there() {
        let round = round(Muzzle::Bare);
        let shot = shot(&round, [30.0, 0.0, 0.0], [0.0, 1.0, 0.0], false);
        let heard = voices(&shot, &field(), &Between::Nothing);
        let [left, right] = heard[0].into.ears().expect("it comes to the ears");
        assert!(
            right.0 < left.0 && (left.0 - right.0) < 0.8e-3,
            "{left:?} {right:?}"
        );
        assert!(right.1[2] > 3.0 * left.1[2]);
    }

    /// A quay sounds alike whichever way it lies: no ray that happens to meet the
    /// water under the gun may stand for all of it.
    #[test]
    fn rough_ground_echoes_alike_all_round() {
        const EAR: f32 = 1.5;
        let floor = [None, None, None, None, None, Some(EAR)];
        let water = boxed([0.0; 3], floor, Material::Water, Material::Water);
        let site = Site::new(water);
        let round = round(Muzzle::Bare);
        let energy = |of: Echoes| of.gathered().map(|(p, ..)| p.gains[0].powi(2)).sum::<f32>();
        let level = |x: f32| 10.0 * x.log10();
        let (mut blasts, mut bullets) = (vec![], vec![]);
        for turn in (0..120).map(|i| i as f32 * 3f32.to_radians()) {
            let way = [turn.cos(), turn.sin(), 0.0];
            let shot = shot(&round, way.map(|x| 50.0 * x), way, false);
            let ear = listener();
            blasts.push(level(energy(echoes(
                &shot,
                &ear,
                &site,
                &WayIn::Free,
                false,
            ))));
            bullets.push(level(energy(off_the_bullet(
                &shot,
                &ear,
                &site,
                &WayIn::Free,
            ))));
        }
        for (name, heard) in [("blast", blasts), ("bullet", bullets)] {
            let mean = heard.iter().sum::<f32>() / heard.len() as f32;
            let off = heard.iter().map(|x| (x - mean).abs()).fold(0.0, f32::max);
            println!("{name}: {mean:.1} dB, off by {off:.1} at most");
            assert!(off < 4.0, "{name}: {heard:.1?}");
        }
    }

    /// A quay that ends 5 m ahead sends back nothing of what is over the water beyond.
    #[test]
    fn ground_ends_where_no_ray_met_it() {
        let ground = [None, None, None, None, None, Some(1.5)];
        let round = round(Muzzle::Bare);
        let mean = |ends: f32| -> [f32; 2] {
            let mut sums = [0.0; 2];
            for turn in (0..60).map(|i| i as f32 * 6f32.to_radians()) {
                let way = [turn.cos(), turn.sin(), 0.0];
                let mut around = boxed([0.0; 3], ground, Material::Concrete, Material::Concrete);
                for hit in &mut around.hits {
                    *hit = hit.filter(|hit| dot(hit.point, way) < ends);
                }
                let site = Site::new(around);
                let shot = shot(&round, way.map(|x| 50.0 * x), way, false);
                let of = [
                    echoes(&shot, &listener(), &site, &WayIn::Free, false),
                    off_the_bullet(&shot, &listener(), &site, &WayIn::Free),
                ];
                for (sum, echoes) in sums.iter_mut().zip(of) {
                    *sum += echoes
                        .gathered()
                        .map(|(p, ..)| p.gains[0].powi(2))
                        .sum::<f32>()
                        / 60.0;
                }
            }
            sums.map(|sum| 10.0 * (sum + 1e-9).log10())
        };
        let (whole, quay) = (mean(f32::MAX), mean(5.0));
        println!("whole {whole:.1?}, quay {quay:.1?} dB");
        assert!(quay[1] < whole[1] - 7.0, "{whole:?} {quay:?}");
    }

    #[test]
    fn echoes_carry_no_more_energy_than_the_shot() {
        let round = round(Muzzle::FlashHider);
        let shot = shot(&round, [0.1, 0.8, -0.1], [0.0, 1.0, 0.0], true);
        let site = hall();
        let total: f32 = echoes(&shot, &listener(), &site, &WayIn::Free, false)
            .gathered()
            .map(|(p, ..)| p.gains[0].powi(2))
            .sum();
        assert!(total > 0.0 && total < 2.0, "{total}");
    }
}
