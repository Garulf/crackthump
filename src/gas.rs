//! The powder gas after the bullet has gone: out of the barrel, through a
//! suppressor's chambers if there is one, and into the air as a blast wave.
//!
//! The Euler equations in a tube of changing cross-section (second-order
//! finite volumes, HLLC fluxes). Outside, the tube opens to the share of the
//! sphere that the blast mostly goes to, so the wave that passes the probe has
//! the real spreading, shock and suction behind it; which way the gas was
//! going is put back by [`crate::blast::Directivity`].

use crate::air;
use crate::cartridge::{COVOLUME, GAS_GAMMA, GAS_R};
use crate::interior::Exit;

/// The rate waves are kept at. Twice what is played, so that a voice can
/// read between samples without losing treble.
pub const RATE: f64 = 96_000.0;

const CELL: f64 = 2e-3;
/// A can's holes smear its shocks out anyway.
const CELL_WITH_CAN: f64 = 3e-3;
/// Where the wave is taken, m from the muzzle: outside the gas, and before
/// cells this long have worn its shock down.
pub const PROBE: f64 = 0.4;
const FINE_UNTIL: f64 = 0.44;
const EDGE: f64 = 9.0;
const STRETCH: f64 = 1.06;
const COURANT: f64 = 0.8;
const SHORTEST: f64 = 9e-3;
const LONGEST: f64 = 36e-3;
/// Darcy friction factors: a rifled bore, and a can full of baffles.
const BORE_FRICTION: f64 = 0.02;
const BAFFLE_FRICTION: f64 = 0.06;
const WALL_K: f64 = 320.0;
/// Heat from the powder's unburnt hydrogen and carbon monoxide per kg of
/// oxygen, and how much of a can's oxygen they find before the gas leaves.
const HEAT_PER_OXYGEN: f64 = 13.1e6;
const OXYGEN_FOUND: f64 = 0.35;
const AFTERBURN: f64 = 1.0e-3;
/// How much of a jet's momentum its frayed edge loses, per width of the jet
/// it flies: a mixing layer 0.18 of its length thick (Brown and Roshko),
/// halved by the jet's speed (Dimotakis), its inner half outside the next
/// hole.
const FRAYED: f64 = 0.07;
/// The share of the rest that gets past baffles shaped to turn it aside. The
/// one number here fitted to suppressors: it puts the peak beside two .22s, a
/// .223 and a .308 within 3 dB of what was measured there, and what a .22 can
/// takes out of each octave from 500 Hz to 8 kHz between the figures for slow
/// and for fast ammunition (Murphy and others, 2018).
const PAST_BAFFLES: f64 = 0.90;
const OXYGEN_SHARE: f64 = 0.232;

/// A suppressor: a tube of chambers parted by baffles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Can {
    pub length: f64,
    /// Inside the tube.
    pub diameter: f64,
    /// The chamber next to the muzzle, before the first baffle.
    pub blast_chamber: f64,
    pub baffles: usize,
    /// The hole the bullet passes through.
    pub hole: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Tube {
    pub bore: f64,
    /// From the bullet's tail in the case to the muzzle.
    pub barrel: f64,
    pub case_volume: f64,
    /// How long the bullet is.
    pub bullet: f64,
    pub can: Option<Can>,
    /// The can still holds the last shot's gas, so nothing burns in it.
    pub fouled: bool,
    /// The share of all directions the gas spreads out into.
    pub sky: f64,
}

/// What left the muzzle, one value per sample of [`RATE`].
pub struct Outflow {
    /// Overpressure [`PROBE`] from the muzzle, Pa.
    pub blast: Vec<f32>,
    /// The sound power of the jet's turbulence, W, and the frequency it is
    /// loudest at.
    pub jet: Vec<Jet>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Jet {
    pub power: f32,
    pub peak_hz: f32,
}

#[derive(Clone, Copy, Default)]
struct State {
    density: f64,
    velocity: f64,
    pressure: f64,
    /// `1 / (gamma - 1)`: tells powder gas from air.
    stiffness: f64,
}

impl State {
    fn gamma(self) -> f64 {
        1.0 + 1.0 / self.stiffness
    }

    fn sound_speed(self) -> f64 {
        (self.gamma() * self.pressure / self.density).sqrt()
    }

    fn energy(self) -> f64 {
        self.pressure * self.stiffness + 0.5 * self.density * self.velocity * self.velocity
    }

    fn zip(self, other: Self, f: impl Fn(f64, f64) -> f64) -> Self {
        Self {
            density: f(self.density, other.density),
            velocity: f(self.velocity, other.velocity),
            pressure: f(self.pressure, other.pressure),
            stiffness: f(self.stiffness, other.stiffness),
        }
    }

    fn total_pressure(self) -> f64 {
        let gamma = self.gamma();
        let mach2 = self.velocity * self.velocity / (gamma * self.pressure / self.density);
        self.pressure * (1.0 + 0.5 * (gamma - 1.0) * mach2).powf(gamma / (gamma - 1.0))
    }

    fn gas_constant(self) -> f64 {
        const AIR: f64 = 1.0 / (air::GAMMA - 1.0);
        const POWDER: f64 = 1.0 / (GAS_GAMMA - 1.0);
        air::GAS_CONSTANT
            + (GAS_R - air::GAS_CONSTANT)
                * ((self.stiffness - AIR) / (POWDER - AIR)).clamp(0.0, 1.0)
    }
}

#[derive(Clone, Copy, Default)]
struct Flux {
    mass: f64,
    momentum: f64,
    energy: f64,
    /// Of the contact, and the gas that crosses with it.
    velocity: f64,
    stiffness: f64,
}

fn limited(back: f64, ahead: f64) -> f64 {
    if back * ahead <= 0.0 {
        return 0.0;
    }
    let central = 0.5 * (back + ahead);
    central.signum() * central.abs().min(2.0 * back.abs()).min(2.0 * ahead.abs())
}

fn hllc(l: State, r: State) -> Flux {
    let (cl, cr) = (l.sound_speed(), r.sound_speed());
    let sl = (l.velocity - cl).min(r.velocity - cr);
    let sr = (l.velocity + cl).max(r.velocity + cr);
    let (ml, mr) = (l.density * (sl - l.velocity), r.density * (sr - r.velocity));
    let contact = (r.pressure - l.pressure + l.velocity * ml - r.velocity * mr) / (ml - mr);
    let (side, speed, m) = if contact >= 0.0 {
        (l, sl, ml)
    } else {
        (r, sr, mr)
    };
    let mass = side.density * side.velocity;
    let energy = side.energy();
    let mut flux = Flux {
        mass,
        momentum: mass * side.velocity + side.pressure,
        energy: side.velocity * (energy + side.pressure),
        velocity: side.velocity,
        stiffness: side.stiffness,
    };
    if sl < 0.0 && sr > 0.0 {
        let density = m / (speed - contact);
        let star =
            energy / side.density + (contact - side.velocity) * (contact + side.pressure / m);
        flux.mass += speed * (density - side.density);
        flux.momentum += speed * (density * contact - mass);
        flux.energy += speed * (density * star - energy);
        flux.velocity = contact;
    }
    flux
}

/// The stiffness of an even mix of air and powder gas.
const HALF_AIR: f64 = 0.5 * (1.0 / (air::GAMMA - 1.0) + 1.0 / (GAS_GAMMA - 1.0));

/// A hole of a can, which the bullet stops up on its way through.
struct Hole {
    face: usize,
    /// How far from the muzzle, m.
    at: f64,
    open: f64,
    around_bullet: f64,
}

impl Hole {
    fn free(&self, mesh: &Mesh) -> f64 {
        mesh.face[self.face] / self.open
    }
}

struct Mesh {
    cell: f64,
    /// One more than there are cells.
    face: Vec<f64>,
    volume: Vec<f64>,
    length: Vec<f64>,
    /// Darcy friction over hydraulic diameter, 1/m.
    rough: Vec<f64>,
    /// Slopes stop at a step in the tube.
    smooth: Vec<bool>,
    streams: Vec<Stream>,
    holes: Vec<Hole>,
    muzzle: usize,
    exit: usize,
    probe: usize,
}

impl Mesh {
    fn new(tube: &Tube) -> Self {
        let bore_area = std::f64::consts::FRAC_PI_4 * tube.bore * tube.bore;
        let cell = if tube.can.is_some() {
            CELL_WITH_CAN
        } else {
            CELL
        };
        let mut mesh = Self {
            cell,
            face: vec![0.0],
            volume: vec![],
            length: vec![],
            rough: vec![],
            smooth: vec![],
            streams: vec![],
            holes: vec![],
            muzzle: 0,
            exit: 0,
            probe: 0,
        };
        let chamber = tube.case_volume / bore_area;
        let inside = ((tube.barrel + chamber) / cell).round().max(8.0) as usize;
        let step = (tube.barrel + chamber) / inside as f64;
        for _ in 0..inside {
            mesh.push(
                step,
                step * bore_area,
                bore_area,
                BORE_FRICTION / tube.bore,
                true,
            );
        }
        mesh.muzzle = inside;

        let mut opening = bore_area;
        if let Some(can) = tube.can {
            let tube_area = std::f64::consts::FRAC_PI_4 * can.diameter * can.diameter;
            opening = std::f64::consts::FRAC_PI_4 * can.hole * can.hole;
            let cells = (can.length / cell).round().max(4.0) as usize;
            let step = can.length / cells as f64;
            let spacing = (can.length - can.blast_chamber) / can.baffles as f64;
            let rough = BAFFLE_FRICTION * (1.0 / can.diameter + 0.5 / spacing);
            let baffle_after =
                |x: f64| ((x - can.blast_chamber) / spacing + 1e-6).floor().max(-1.0);
            let mut entered_by = mesh.muzzle;
            for i in 0..cells {
                let end = step * (i + 1) as f64;
                let walled = i + 1 == cells || baffle_after(end) > baffle_after(end - step);
                mesh.push(
                    step,
                    step * tube_area,
                    if walled { opening } else { tube_area },
                    rough,
                    false,
                );
                if walled {
                    let arrives = mesh.muzzle + i + 1;
                    let way = step * (arrives - entered_by) as f64;
                    mesh.holes.push(Hole {
                        face: arrives,
                        at: end,
                        open: opening,
                        around_bullet: (opening - bore_area).max(0.0),
                    });
                    mesh.streams.push(Stream {
                        leaves: entered_by,
                        source: if entered_by == mesh.muzzle {
                            bore_area
                        } else {
                            opening
                        },
                        arrives,
                        way,
                        flying: Load::default(),
                    });
                    entered_by = arrives;
                }
            }
        }
        mesh.exit = mesh.volume.len();

        let round = 4.0 * std::f64::consts::PI * tube.sky;
        let volume = |x: f64| opening * x + round / 3.0 * x.powi(3);
        let (mut x, mut step) = (0.0, cell);
        while x < EDGE {
            if x > FINE_UNTIL {
                step *= STRETCH;
            }
            if x < PROBE {
                mesh.probe = mesh.volume.len();
            }
            let next = x + step;
            mesh.push(
                step,
                volume(next) - volume(x),
                opening + round * next * next,
                0.0,
                true,
            );
            x = next;
        }
        mesh.smooth[mesh.exit] = false;
        mesh
    }

    /// Narrows the holes that a bullet is in whose tail is `gone` m out of
    /// the muzzle. Bullets are about as long as baffles are apart, so the gas
    /// stays corked up behind one until it has left the last hole.
    fn cork(&mut self, gone: f64, bullet: f64) {
        for hole in &self.holes {
            let inside = ((gone + bullet - hole.at) / self.cell).clamp(0.0, 1.0)
                * ((hole.at - gone) / self.cell + 1.0).clamp(0.0, 1.0);
            self.face[hole.face] = hole.open + (hole.around_bullet - hole.open) * inside;
        }
    }

    fn push(&mut self, length: f64, volume: f64, end_face: f64, rough: f64, smooth: bool) {
        self.length.push(length);
        self.volume.push(volume);
        self.rough.push(rough);
        self.smooth.push(smooth);
        self.face.push(end_face);
    }
}

fn initial(tube: &Tube, exit: &Exit, mesh: &Mesh) -> Vec<State> {
    let air = State {
        density: air::DENSITY,
        velocity: 0.0,
        pressure: air::PRESSURE_PA,
        stiffness: 1.0 / (air::GAMMA - 1.0),
    };
    let mut cells = vec![air; mesh.volume.len()];
    let held: f64 = mesh.volume[..mesh.muzzle].iter().sum();
    let density = exit.gas_mass / held;
    // An ideal gas with the same heat as the real one with its covolume.
    let pressure = exit.pressure * (1.0 - COVOLUME * density).max(0.5);
    let behind = tube.case_volume
        / (tube.case_volume + std::f64::consts::FRAC_PI_4 * tube.bore * tube.bore * tube.barrel);
    for (i, cell) in cells[..mesh.muzzle].iter_mut().enumerate() {
        let along = (i as f64 + 0.5) / mesh.muzzle as f64;
        *cell = State {
            density,
            velocity: exit.velocity * ((along - behind) / (1.0 - behind)).max(0.0),
            pressure,
            stiffness: 1.0 / (GAS_GAMMA - 1.0),
        };
    }
    if tube.fouled {
        const WARM_K: f64 = 420.0;
        for cell in &mut cells[mesh.muzzle..mesh.exit] {
            cell.stiffness = 1.0 / (GAS_GAMMA - 1.0);
            cell.density = air::PRESSURE_PA / (GAS_R * WARM_K);
        }
    }
    cells
}

/// The air a clean can starts with feeds the hot gas that rushes in, which
/// is why the first shot through one is louder.
struct Afterburn {
    /// J per m^3 still to come, by cell of the can.
    left: Vec<f64>,
}

impl Afterburn {
    fn new(tube: &Tube, mesh: &Mesh) -> Self {
        let heat = air::DENSITY * OXYGEN_SHARE * OXYGEN_FOUND * HEAT_PER_OXYGEN;
        Self {
            left: vec![if tube.fouled { 0.0 } else { heat }; mesh.exit - mesh.muzzle],
        }
    }

    fn burn(&mut self, cells: &mut [State], dt: f64) {
        for (left, cell) in self.left.iter_mut().zip(cells) {
            if cell.stiffness > HALF_AIR {
                let released = *left * (dt / AFTERBURN).min(1.0);
                *left -= released;
                cell.pressure += released / cell.stiffness;
            }
        }
    }
}

/// Lets the gas of `exit` out of `tube`.
pub fn release(tube: &Tube, exit: &Exit) -> Outflow {
    let mut mesh = Mesh::new(tube);
    let mut cells = initial(tube, exit, &mesh);
    let mut slopes = vec![State::default(); cells.len()];
    let mut fluxes = vec![Flux::default(); cells.len() + 1];
    let mut streams = mesh.streams.clone();
    let still = cells[cells.len() - 1];
    let mut afterburn = Afterburn::new(tube, &mesh);
    let mut record = Record::default();
    let mut front = mesh.exit + 4;
    let mut time = 0.0;

    while time < LONGEST && (time < SHORTEST || record.flowing) {
        let fastest = cells[..front]
            .iter()
            .zip(&mesh.length)
            .map(|(c, h)| (c.velocity.abs() + c.sound_speed()) / h)
            .fold(0.0, f64::max);
        let dt = COURANT / fastest;
        mesh.cork(exit.velocity * time, tube.bullet);
        advance(&mesh, &mut cells[..], &mut slopes, &mut fluxes, front, dt);
        let out = carry(&mesh, &mut cells, &fluxes, &mut streams, dt);
        afterburn.burn(&mut cells[mesh.muzzle..mesh.exit], dt);
        time += dt;
        while front + 4 < cells.len()
            && (cells[front - 3].pressure / still.pressure - 1.0).abs() > 1e-7
        {
            front += 1;
        }
        if front + 4 >= cells.len() {
            front = cells.len();
        }
        record.add(
            dt,
            &cells[mesh.probe],
            jet_noise(&cells[mesh.exit - 1], &out, mesh.face[mesh.exit]),
        );
        record.flowing = cells[mesh.exit - 1].pressure > 1.02 * air::PRESSURE_PA
            || fluxes[mesh.exit].velocity.abs() > 30.0;
    }
    Outflow {
        blast: record.blast,
        jet: record.jet,
    }
}

/// Gas in flight: kg, kg m/s, J, and the stiffness it brings.
#[derive(Clone, Copy, Default)]
struct Load {
    mass: f64,
    momentum: f64,
    energy: f64,
    stiffness: f64,
}

impl Load {
    /// What a flux brings a cell at `pressure` in `dt`. The push of the
    /// pressure at the hole counts to the jet, which it is about to speed up.
    fn through(flux: &Flux, area: f64, pressure: f64, dt: f64) -> Self {
        if flux.mass <= 0.0 {
            return Self::default();
        }
        let passed = area * dt;
        let momentum = (flux.momentum - pressure).max(0.0) * passed;
        Self {
            mass: flux.mass * passed,
            momentum,
            energy: flux.energy * passed,
            stiffness: flux.stiffness,
        }
    }

    fn times(self, share: f64) -> Self {
        Self {
            mass: self.mass * share,
            momentum: self.momentum * share,
            energy: self.energy * share,
            ..self
        }
    }

    fn add(&mut self, other: Self) {
        self.mass += other.mass;
        self.momentum += other.momentum;
        self.energy += other.energy;
        if other.mass > 0.0 {
            self.stiffness = other.stiffness;
        }
    }

    /// Puts this into a cell, or takes it out when `sign` is -1.
    fn move_into(self, cell: &mut State, volume: f64, sign: f64) {
        if self.mass <= 0.0 {
            return;
        }
        let density = cell.density + sign * self.mass / volume;
        let momentum = cell.density * cell.velocity + sign * self.momentum / volume;
        let energy = cell.energy() + sign * self.energy / volume;
        if sign > 0.0 {
            let room = (self.energy / (self.stiffness * cell.pressure * volume)).min(1.0);
            cell.stiffness += (self.stiffness - cell.stiffness) * room;
        }
        let heat = energy - 0.5 * momentum * momentum / density;
        if density > 0.2 * cell.density && heat > 0.0 {
            cell.density = density;
            cell.velocity = momentum / density;
            cell.pressure = heat / cell.stiffness;
        }
    }
}

/// The jet along the bullet's line of flight from one hole of a can to the
/// next, which a tube of cells alone would stop dead in every chamber.
#[derive(Clone)]
struct Stream {
    leaves: usize,
    /// Of the hole it comes from, m^2.
    source: f64,
    arrives: usize,
    way: f64,
    flying: Load,
}

/// How much wider than its hole a jet of `from` gets in `into`: the area
/// ratio of an ideal nozzle between the two pressures.
fn swollen(from: State, into: State) -> f64 {
    let gamma = from.gamma();
    let ratio = (into.pressure / from.total_pressure()).min(1.0);
    let choked = (2.0 / (gamma + 1.0)).powf(gamma / (gamma - 1.0));
    if ratio >= choked {
        return 1.0;
    }
    let throat = (0.5 * (gamma - 1.0)).sqrt()
        * (2.0 / (gamma + 1.0)).powf((gamma + 1.0) / (2.0 * (gamma - 1.0)));
    throat / (ratio.powf(1.0 / gamma) * (1.0 - ratio.powf((gamma - 1.0) / gamma)).sqrt())
}

/// Carries the streams one step on. What flies out of the last hole is
/// returned with the flux there.
fn carry(
    mesh: &Mesh,
    cells: &mut [State],
    fluxes: &[Flux],
    streams: &mut [Stream],
    dt: f64,
) -> Flux {
    let mut out = fluxes[mesh.exit];
    let mut landing = Load::default();
    for (stream, hole) in streams.iter_mut().zip(&mesh.holes) {
        let into = stream.leaves;
        let from = stream.source;
        let straight = PAST_BAFFLES
            * (hole.open / (from * swollen(cells[into - 1], cells[into]))).min(1.0)
            * (1.0 - FRAYED * stream.way / (from * 4.0 / std::f64::consts::PI).sqrt()).max(0.0);
        let fresh =
            Load::through(&fluxes[into], mesh.face[into], cells[into].pressure, dt).times(straight);
        fresh.move_into(&mut cells[into], mesh.volume[into], -1.0);
        landing
            .times(1.0 - straight)
            .move_into(&mut cells[into], mesh.volume[into], 1.0);
        stream.flying.add(fresh);
        stream.flying.add(landing.times(straight));
        let speed = if stream.flying.mass > 0.0 {
            stream.flying.momentum / stream.flying.mass
        } else {
            0.0
        };
        let arrived = stream
            .flying
            .times((speed.max(50.0) * dt / stream.way).min(1.0));
        stream.flying.add(arrived.times(-1.0));
        // What meets the bullet in the hole goes no further.
        let free = hole.free(mesh);
        let before = stream.arrives - 1;
        arrived
            .times(1.0 - free)
            .move_into(&mut cells[before], mesh.volume[before], 1.0);
        landing = arrived.times(free);
        if stream.arrives == mesh.exit {
            landing.move_into(&mut cells[mesh.exit], mesh.volume[mesh.exit], 1.0);
            let per = 1.0 / (mesh.face[mesh.exit] * dt);
            out.mass += landing.mass * per;
            out.energy += landing.energy * per;
        }
    }
    out
}

fn advance(
    mesh: &Mesh,
    cells: &mut [State],
    slopes: &mut [State],
    fluxes: &mut [Flux],
    front: usize,
    dt: f64,
) {
    for i in 1..front.min(cells.len() - 1) {
        slopes[i] = if mesh.smooth[i] {
            cells[i]
                .zip(cells[i - 1], |a, b| a - b)
                .zip(cells[i + 1].zip(cells[i], |a, b| a - b), limited)
        } else {
            State::default()
        };
    }
    let half = |i: usize, side: f64| {
        let (c, d) = (cells[i], slopes[i]);
        let back = 0.5 * dt / mesh.length[i];
        let widening =
            c.velocity * (mesh.face[i + 1] - mesh.face[i]) * mesh.length[i] / mesh.volume[i];
        let widening = if mesh.smooth[i] { widening } else { 0.0 };
        let edge = State {
            density: c.density + 0.5 * side * d.density
                - back * (c.velocity * d.density + c.density * (d.velocity + widening)),
            velocity: c.velocity + 0.5 * side * d.velocity
                - back * (c.velocity * d.velocity + d.pressure / c.density),
            pressure: c.pressure + 0.5 * side * d.pressure
                - back
                    * (c.velocity * d.pressure + c.gamma() * c.pressure * (d.velocity + widening)),
            stiffness: c.stiffness + 0.5 * side * d.stiffness - back * c.velocity * d.stiffness,
        };
        if edge.density > 0.1 * c.density && edge.pressure > 0.1 * c.pressure {
            edge
        } else {
            c
        }
    };
    fluxes[0] = Flux {
        momentum: cells[0].pressure,
        stiffness: cells[0].stiffness,
        ..Flux::default()
    };
    for f in 1..front {
        fluxes[f] = hllc(half(f - 1, 1.0), half(f, -1.0));
    }
    let outside = cells[front.min(cells.len() - 1)];
    fluxes[front] = hllc(cells[front - 1], outside);

    for i in 0..front {
        let (a, b, c) = (fluxes[i], fluxes[i + 1], cells[i]);
        let (fa, fb) = (mesh.face[i], mesh.face[i + 1]);
        let per = dt / mesh.volume[i];
        let density = (c.density - per * (b.mass * fb - a.mass * fa)).max(1e-3);
        let mut momentum = c.density * c.velocity
            - per * (b.momentum * fb - a.momentum * fa - c.pressure * (fb - fa));
        let mut energy = c.energy() - per * (b.energy * fb - a.energy * fa);
        let stiffness = c.stiffness
            - per
                * (b.velocity * fb * (b.stiffness - c.stiffness)
                    - a.velocity * fa * (a.stiffness - c.stiffness));

        if mesh.rough[i] > 0.0 {
            let wash = 0.5 * (a.velocity.abs() + b.velocity.abs());
            let rubbed = 0.5 * mesh.rough[i] * dt;
            momentum /= 1.0 + rubbed * c.velocity.abs();
            let hot = c.pressure / (c.density * c.gas_constant());
            let exchanged =
                rubbed * wash * c.gamma() * c.stiffness * c.pressure * (1.0 - WALL_K / hot);
            energy -= exchanged.clamp(-0.1 * energy, 0.1 * energy);
        }
        let velocity = momentum / density;
        let pressure = ((energy - 0.5 * momentum * velocity) / stiffness).max(100.0);
        cells[i] = State {
            density,
            velocity,
            pressure,
            stiffness,
        };
    }
}

#[derive(Default)]
struct Record {
    blast: Vec<f32>,
    jet: Vec<Jet>,
    flowing: bool,
    pressure: f64,
    power: f64,
    tone: f64,
    filled: f64,
}

impl Record {
    /// Averages over each sample, which keeps what is above the rate out.
    fn add(&mut self, mut dt: f64, probe: &State, jet: Jet) {
        while dt > 0.0 {
            let part = dt.min(1.0 / RATE - self.filled);
            self.pressure += part * (probe.pressure - air::PRESSURE_PA);
            self.power += part * f64::from(jet.power);
            self.tone += part * f64::from(jet.peak_hz);
            self.filled += part;
            dt -= part;
            if self.filled >= (1.0 - 1e-9) / RATE {
                self.blast.push((self.pressure * RATE) as f32);
                self.jet.push(Jet {
                    power: (self.power * RATE) as f32,
                    peak_hz: (self.tone * RATE) as f32,
                });
                (self.pressure, self.power, self.tone, self.filled) = (0.0, 0.0, 0.0, 0.0);
            }
        }
    }
}

/// Lighthill's eighth-power law, levelling off at the half per cent of the
/// jet's power that rockets turn into sound; loudest at a Strouhal number
/// of 0.2.
fn jet_noise(inside: &State, out: &Flux, area: f64) -> Jet {
    const EFFICIENCY_AT_MACH_1: f64 = 1e-4;
    const HIGHEST_EFFICIENCY: f64 = 5e-3;
    if out.mass <= 0.0 {
        return Jet::default();
    }
    let gamma = inside.gamma();
    let heat = out.energy / out.mass;
    let cooling = (air::PRESSURE_PA / inside.total_pressure())
        .min(1.0)
        .powf((gamma - 1.0) / gamma);
    let speed = (2.0 * heat * (1.0 - cooling)).sqrt();
    if speed < 1.0 {
        return Jet::default();
    }
    let flow = out.mass * area;
    let efficiency =
        (EFFICIENCY_AT_MACH_1 * (speed / air::SOUND_SPEED).powi(5)).min(HIGHEST_EFFICIENCY);
    let expanded = air::PRESSURE_PA * gamma / ((gamma - 1.0) * heat * cooling);
    let width = (4.0 * flow / (std::f64::consts::PI * expanded * speed)).sqrt();
    Jet {
        power: (efficiency * 0.5 * flow * speed * speed) as f32,
        peak_hz: (0.2 * speed / width.max(1e-3)).clamp(100.0, 30_000.0) as f32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cartridge::{self, Cartridge};
    use crate::interior::{NOMINAL, burn, calibrate};

    fn fire(c: &Cartridge, barrel: f64) -> Outflow {
        let exit = burn(c, barrel, calibrate(c), NOMINAL);
        release(
            &Tube {
                bore: c.bore,
                barrel: c.travel(barrel),
                case_volume: c.case_volume,
                bullet: c.bullet_length,
                can: None,
                fouled: false,
                sky: 1.0,
            },
            &exit,
        )
    }

    fn peak_db(wave: &[f32]) -> f64 {
        20.0 * (f64::from(wave.iter().fold(0.0f32, |m, p| m.max(p.abs()))) / 20e-6).log10()
    }

    /// Sod's shock tube, whose exact solution is known: 0.3031 between the
    /// waves, moving at 0.9275.
    #[test]
    fn a_shock_tube_matches_the_exact_solution() {
        let n = 200;
        let mesh = Mesh {
            cell: 1.0 / n as f64,
            face: vec![1.0; n + 1],
            volume: vec![1.0 / n as f64; n],
            length: vec![1.0 / n as f64; n],
            rough: vec![0.0; n],
            smooth: vec![true; n],
            streams: vec![],
            holes: vec![],
            muzzle: 0,
            exit: 0,
            probe: 0,
        };
        let gas = |density, pressure| State {
            density,
            velocity: 0.0,
            pressure,
            stiffness: 2.5,
        };
        let mut cells: Vec<State> = (0..n)
            .map(|i| {
                if i < n / 2 {
                    gas(1e3, 1e5)
                } else {
                    gas(125.0, 1e4)
                }
            })
            .collect();
        let (mut slopes, mut fluxes) = (vec![State::default(); n], vec![Flux::default(); n + 1]);
        let mut time = 0.0;
        while time < 0.02 {
            advance(&mesh, &mut cells, &mut slopes, &mut fluxes, n, 1.5e-4);
            time += 1.5e-4;
        }
        let star = cells[130];
        assert!(
            (star.pressure / 0.3031e5 - 1.0).abs() < 0.02,
            "{}",
            star.pressure
        );
        assert!(
            (star.velocity / 9.275 - 1.0).abs() < 0.02,
            "{}",
            star.velocity
        );
    }

    #[test]
    fn a_quiet_gun_stays_quiet() {
        let tube = Tube {
            bore: 9e-3,
            barrel: 0.1,
            case_volume: 0.6e-6,
            bullet: 15e-3,
            can: None,
            fouled: false,
            sky: 1.0,
        };
        let mesh = Mesh::new(&tube);
        let air = State {
            density: air::DENSITY,
            velocity: 0.0,
            pressure: air::PRESSURE_PA,
            stiffness: 2.5,
        };
        let mut cells = vec![air; mesh.volume.len()];
        let n = cells.len();
        let (mut slopes, mut fluxes) = (vec![State::default(); n], vec![Flux::default(); n + 1]);
        for _ in 0..200 {
            advance(&mesh, &mut cells, &mut slopes, &mut fluxes, n, 2e-6);
        }
        assert!(
            cells
                .iter()
                .all(|c| (c.pressure - air::PRESSURE_PA).abs() < 1e-3)
        );
    }

    /// Peaks a metre from the muzzle as published for the bare guns, dB:
    /// 9 mm pistols 159 to 163, 5.56 carbines 163 to 168, .22 rifles 138 to
    /// 146. The solver knows none of them.
    #[test]
    fn bare_muzzles_are_as_loud_as_measured() {
        for (c, barrel, low, high) in [
            (cartridge::LUGER9, 0.114, 156.0, 165.0),
            (cartridge::NATO556, 0.368, 161.0, 170.0),
            (cartridge::LR22, 0.47, 134.0, 150.0),
        ] {
            let out = fire(&c, barrel);
            let db = peak_db(&out.blast) + 20.0 * PROBE.log10();
            let positive = out
                .blast
                .iter()
                .skip_while(|p| **p < 50.0)
                .take_while(|p| **p > 0.0)
                .count();
            println!(
                "{} {db:.1} dB, positive phase {:.2} ms, {} samples",
                c.name,
                positive as f64 / RATE * 1e3,
                out.blast.len()
            );
            assert!((low..high).contains(&db), "{}: {db}", c.name);
        }
    }
}
