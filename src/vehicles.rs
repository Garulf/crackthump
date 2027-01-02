//! A fallback for vehicles missing from the world's collision queries.
//! Keep a short list near the lines of fire. Only a crossing needs a probe.

use crate::acoustics::{Hit, Material, Vec3, along, cross, dot, length, sub};

/// A snapshot in model axes. A new snapshot needs a new collision probe, and
/// goes by what the last one found until then.
#[derive(Clone, Copy, Debug)]
pub struct Vehicle {
    center: Vec3,
    axes: [Vec3; 3],
    half: Vec3,
    missing: Option<bool>,
    probed: bool,
}

impl Vehicle {
    /// The widest lorry with its mirrors, m. Wider are rotors, wings and hulls,
    /// whose box is mostly air.
    const WIDEST: f32 = 3.8;

    /// Reject torn transforms, reversed or implausibly large bounds.
    pub fn new(origin: Vec3, axes: [Vec3; 3], low: Vec3, high: Vec3) -> Option<Self> {
        let [x, y, z] = axes;
        // Allow roundoff in single precision, including compressed rotations.
        const TOLERANCE: f32 = 0.001;
        if !origin.iter().all(|v| v.is_finite())
            || !axes.iter().all(|&a| (dot(a, a) - 1.0).abs() < TOLERANCE)
            || !(dot(x, y).abs() < TOLERANCE && length(sub(cross(x, y), z)) < TOLERANCE)
        {
            return None;
        }
        let mut center = origin;
        let mut half = [0.0; 3];
        for i in 0..3 {
            let width = high[i] - low[i];
            if !(width > 0.0 && width <= 30.0 && low[i].abs().max(high[i].abs()) <= 30.0) {
                return None;
            }
            if i == 0 && width > Self::WIDEST {
                return None;
            }
            half[i] = width * 0.5;
            center = along(center, axes[i], low[i] + half[i]);
        }
        Some(Self {
            center,
            axes,
            half,
            missing: None,
            probed: false,
        })
    }

    /// The world's rays are known to miss it, and no probe is needed.
    pub fn is_out_of_reach(&mut self) {
        (self.missing, self.probed) = (Some(true), true);
    }

    /// The same vehicle a moment later.
    pub fn follow(&mut self, before: &Self) {
        self.missing = self.missing.or(before.missing);
    }

    /// Whether the model encloses a point, allowing extra room on each face.
    pub fn contains(&self, point: Vec3, room: f32) -> bool {
        let offset = sub(point, self.center);
        (0..3).all(|i| dot(offset, self.axes[i]).abs() <= self.half[i] + room)
    }

    fn crossing(&self, from: Vec3, to: Vec3) -> Option<Hit> {
        let offset = sub(from, self.center);
        let line = sub(to, from);
        let (mut enter, mut leave) = (0.0_f32, 1.0_f32);
        let mut normal = [0.0; 3];
        for (&axis, extent) in self.axes.iter().zip(self.half) {
            let start = dot(offset, axis);
            let delta = dot(line, axis);
            if delta == 0.0 {
                if start.abs() >= extent {
                    return None;
                }
                continue;
            }
            let face = -delta.signum();
            let near = (face * extent - start) / delta;
            if near > enter {
                enter = near;
                normal = axis.map(|x| face * x);
            }
            leave = leave.min((-face * extent - start) / delta);
            if enter >= leave {
                return None;
            }
        }
        // Neither end may be in or on the vehicle.
        (enter > 0.0 && leave < 1.0).then(|| Hit {
            point: along(from, line, enter),
            distance: length(line) * enter,
            normal,
            material: Material::Metal,
        })
    }

    /// Keep the world's nearer hit or its more exact shape. A probe across
    /// the width returns Some(true) only for a confirmed clear line.
    pub fn stop(
        &mut self,
        from: Vec3,
        to: Vec3,
        held: Option<(Vec3, f32)>,
        found: Option<Hit>,
        probe_clear: impl FnOnce(Vec3, Vec3) -> Option<bool>,
    ) -> Option<Hit> {
        let Some(hit) = self.crossing(from, to) else {
            return found;
        };
        if found.is_some_and(|h| h.distance <= hit.distance)
            || held.is_some_and(|(gun, radius)| self.contains(gun, radius))
        {
            return found;
        }
        if found.is_some_and(|h| self.contains(h.point, 0.0)) {
            return found;
        }
        if !self.probed {
            let side = |n| along(self.center, self.axes[0], n);
            let clear = probe_clear(side(-self.half[0] * 2.0), side(self.half[0] * 2.0));
            self.probed = clear.is_some();
            self.missing = clear.or(self.missing);
        }
        if self.missing == Some(true) {
            Some(hit)
        } else {
            found
        }
    }
}

/// The bounds of a vehicle's solid shape if they fit those of its model, else
/// the model's. The shape has the load on a lorry's back, and no mirrors.
pub fn truer_bounds(model: [Vec3; 2], shape: Option<[Vec3; 2]>) -> [Vec3; 2] {
    const LOAD: f32 = 4.0;
    let fits = |[low, high]: &[Vec3; 2]| {
        (0..3).all(|i| {
            let more = if i == 0 { 0.2 } else { LOAD };
            low[i] < high[i]
                && (model[0][i] - more..=model[1][i]).contains(&low[i])
                && (model[0][i]..=model[1][i] + more).contains(&high[i])
                && high[i] - low[i] > 0.3 * (model[1][i] - model[0][i])
        })
    };
    shape.filter(fits).unwrap_or(model)
}

/// Squared distance to the closest point on any listener-to-gun segment.
pub fn off_the_lines(place: Vec3, listener: Vec3, guns: impl Iterator<Item = Vec3>) -> f32 {
    let offset = sub(place, listener);
    guns.fold(dot(offset, offset), |nearest, gun| {
        let line = sub(gun, listener);
        let long = dot(line, line).max(f32::MIN_POSITIVE);
        let away = along(offset, line, -(dot(offset, line) / long).clamp(0.0, 1.0));
        nearest.min(dot(away, away))
    })
}

/// The vehicles nearest to the lines of fire. Reuse between scans.
pub struct Nearby<T>(Vec<(f32, T)>);

impl<T> Default for Nearby<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> Nearby<T> {
    /// About as many as a busy street has within 100 m.
    const LIMIT: usize = 160;

    /// Start another scan without releasing the storage.
    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Keep it if there is room, or instead of the farthest.
    pub fn consider(&mut self, distance_squared: f32, item: T) {
        if !distance_squared.is_finite() {
            return;
        }
        if self.0.len() < Self::LIMIT {
            self.0.push((distance_squared, item));
            return;
        }
        let farthest = self.0.iter_mut().max_by(|a, b| a.0.total_cmp(&b.0));
        if let Some(farthest) = farthest.filter(|f| f.0 > distance_squared) {
            *farthest = (distance_squared, item);
        }
    }

    /// The scan is over: the nearest come first.
    pub fn settle(&mut self) {
        self.0.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    }

    pub fn candidates(&mut self) -> impl Iterator<Item = &mut T> {
        self.0.iter_mut().map(|(_, item)| item)
    }

    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.0.iter().map(|(_, item)| item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AXES: [Vec3; 3] = [[0., 1., 0.], [-1., 0., 0.], [0., 0., 1.]];
    const FROM: Vec3 = [0., 0., 1.];
    const TO: Vec3 = [10., 0., 1.];

    fn van() -> Vehicle {
        Vehicle::new([5., 0., 1.], AXES, [-1., -1., -0.8], [1., 2., 1.]).unwrap()
    }

    #[test]
    fn rotated_offset_body_leaves_air_above_and_below() {
        let v = van();
        let hit = v.crossing(FROM, TO).unwrap();
        assert_eq!(hit.distance, 3.);
        assert_eq!(hit.normal, [-1., 0., 0.]);
        assert_eq!(v.crossing(TO, FROM).unwrap().distance, 4.);
        for z in [0.1, 2.1] {
            assert!(v.crossing([0., 0., z], [10., 0., z]).is_none());
        }
        for inside in [[3., 0., 1.], [5., 0., 1.]] {
            assert!(v.crossing(inside, TO).is_none());
            assert!(v.crossing(FROM, inside).is_none());
        }
    }

    #[test]
    fn only_a_confirmed_miss_stops_a_bullet() {
        let mut v = van();
        assert!(v.stop(FROM, TO, None, None, |_, _| None).is_none());
        assert!(
            v.stop(FROM, TO, Some(([2.5, 0., 1.], 0.8)), None, |_, _| panic!())
                .is_none()
        );
        let hit = v
            .stop(FROM, TO, None, None, |a, b| {
                assert_eq!((a[1], b[1]), (-2., 2.));
                Some(true)
            })
            .unwrap();
        assert_eq!(hit.distance, 3.);
        assert_eq!(
            v.stop(TO, FROM, None, None, |_, _| panic!())
                .unwrap()
                .distance,
            4.
        );
        for distance in [2., 4.] {
            let precise = Hit {
                distance,
                point: [distance, 0., 1.],
                ..hit
            };
            assert_eq!(
                v.stop(FROM, TO, None, Some(precise), |_, _| panic!())
                    .unwrap()
                    .distance,
                distance
            );
        }
        let mut visible = van();
        assert!(
            visible
                .stop(FROM, TO, None, None, |_, _| Some(false))
                .is_none()
        );
        assert!(
            visible
                .stop(FROM, TO, None, None, |_, _| panic!())
                .is_none()
        );
    }

    #[test]
    fn a_vehicle_stays_a_wall_while_no_probe_can_be_spared() {
        let mut before = van();
        assert!(
            before
                .stop(FROM, TO, None, None, |_, _| Some(true))
                .is_some()
        );
        let mut now = van();
        now.follow(&before);
        assert!(now.stop(FROM, TO, None, None, |_, _| None).is_some());
        assert!(now.stop(FROM, TO, None, None, |_, _| Some(false)).is_none());
        assert!(now.stop(FROM, TO, None, None, |_, _| panic!()).is_none());
        now.is_out_of_reach();
        assert!(now.stop(FROM, TO, None, None, |_, _| panic!()).is_some());
    }

    #[test]
    fn a_lorry_has_its_load_and_nonsense_does_not_count() {
        let chassis = [[-1.60, -4.39, -1.19], [1.61, 3.31, 1.42]];
        let loaded = [[-1.56, -5.54, -1.20], [1.56, 3.10, 2.39]];
        assert_eq!(truer_bounds(chassis, Some(loaded)), loaded);
        assert_eq!(truer_bounds(chassis, None), chassis);
        for bad in [f32::NAN, 1e9, -5.0, -1.0] {
            let odd = [loaded[0], [1.56, 3.10, bad]];
            assert_eq!(truer_bounds(chassis, Some(odd)), chassis, "{bad}");
        }
        let motorcycle = [[-0.49, -1.12, -0.54], [0.49, 1.23, 0.85]];
        let without_bars = [[-0.18, -1.04, -0.50], [0.18, 1.18, 0.70]];
        assert_eq!(truer_bounds(motorcycle, Some(without_bars)), without_bars);
    }

    #[test]
    fn reject_bad_snapshots() {
        for high in [f32::NAN, 31., -1.] {
            assert!(Vehicle::new(FROM, AXES, [0.; 3], [1., high, 1.]).is_none());
        }
        let helicopter = Vehicle::new(FROM, AXES, [-5.3, -4.3, -1.7], [5.3, 4.3, 1.7]);
        assert!(helicopter.is_none());
        let bus = Vehicle::new(FROM, AXES, [-1.74, -6.2, -1.0], [1.74, 6.2, 2.2]);
        assert!(bus.is_some());
        let mut axes = AXES;
        axes[0] = axes[1];
        assert!(Vehicle::new(FROM, axes, [0.; 3], [1.; 3]).is_none());
        assert!(Vehicle::new(FROM, AXES, [0.; 3], [1.; 3]).is_some());
    }

    #[test]
    fn a_distant_gun_can_bring_a_vehicle_into_the_shortlist() {
        let mut near = Nearby::default();
        for i in (1..300).rev() {
            near.consider(i as f32, i);
        }
        near.consider(
            off_the_lines([5., 0.5, 1.], FROM, [FROM, TO].into_iter()),
            0,
        );
        near.settle();
        assert!(near.iter().copied().eq(0..160));
    }

    /// cargo test --release --lib vehicle_cost -- --ignored --nocapture
    #[test]
    #[ignore]
    fn vehicle_cost() {
        use std::hint::black_box;
        let mut list = [van(); 160];
        for (i, v) in list.iter_mut().enumerate() {
            v.center[1] = i as f32;
            (v.missing, v.probed) = (Some(true), true);
        }
        for n in [0, 48, 160, 160] {
            let start = std::time::Instant::now();
            for _ in 0..100_000 {
                let mut found = None;
                for v in black_box(&mut list[..n]) {
                    found = v.stop(FROM, TO, None, found, |_, _| unreachable!());
                }
                black_box(found);
            }
            eprintln!("{n} boxes: {:?} per ray", start.elapsed() / 100_000);
        }
    }
}
