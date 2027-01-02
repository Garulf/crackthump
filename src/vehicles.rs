//! A fallback for vehicles missing from the world's collision queries.
//! Keep a short list near the lines of fire. Only a crossing needs a probe.

use crate::acoustics::{Hit, Material, Vec3, along, cross, dot, length, sub};

/// A snapshot in model axes. A new snapshot needs a new collision probe.
#[derive(Clone, Copy)]
pub struct Vehicle {
    center: Vec3,
    axes: [Vec3; 3],
    half: Vec3,
    missing: Option<bool>,
}

impl Vehicle {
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
            half[i] = width * 0.5;
            center = along(center, axes[i], low[i] + half[i]);
        }
        Some(Self {
            center,
            axes,
            half,
            missing: None,
        })
    }

    /// Squared distance to the closest point on any listener-to-gun segment.
    pub fn proximity(&self, listener: Vec3, guns: impl Iterator<Item = Vec3>) -> f32 {
        let offset = sub(self.center, listener);
        guns.fold(dot(offset, offset), |nearest, gun| {
            let line = sub(gun, listener);
            let t = (dot(offset, line) / dot(line, line)).clamp(0.0, 1.0);
            let away = along(offset, line, -t);
            nearest.min(dot(away, away))
        })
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
        if self.missing.is_none() {
            let side = |n| along(self.center, self.axes[0], n);
            self.missing = probe_clear(side(-self.half[0] * 2.0), side(self.half[0] * 2.0));
        }
        if self.missing == Some(true) {
            Some(hit)
        } else {
            found
        }
    }
}

/// The nearest vehicles, bounded like the list of guns. Reuse between scans.
pub struct Nearby<T>(Vec<(f32, T)>);

impl<T> Default for Nearby<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> Nearby<T> {
    /// Start another scan without releasing the storage.
    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Keep the nearest 48, in order of distance from the lines of fire.
    pub fn consider(&mut self, distance_squared: f32, item: T) {
        const LIMIT: usize = 48;
        if !distance_squared.is_finite() {
            return;
        }
        let at = self.0.partition_point(|&(d, _)| d <= distance_squared);
        if at < LIMIT {
            if self.0.len() == LIMIT {
                self.0.pop();
            }
            self.0.insert(at, (distance_squared, item));
        }
    }

    /// Visit candidates nearest the lines of fire first.
    pub fn candidates(&mut self) -> impl Iterator<Item = &mut T> {
        self.0.iter_mut().map(|(_, item)| item)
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
    fn reject_bad_snapshots() {
        for high in [f32::NAN, 31., -1.] {
            assert!(Vehicle::new(FROM, AXES, [0.; 3], [1., high, 1.]).is_none());
        }
        let mut axes = AXES;
        axes[0] = axes[1];
        assert!(Vehicle::new(FROM, axes, [0.; 3], [1.; 3]).is_none());
        assert!(Vehicle::new(FROM, AXES, [0.; 3], [1.; 3]).is_some());
    }

    #[test]
    fn a_distant_gun_can_bring_a_vehicle_into_the_shortlist() {
        let mut near = Nearby::default();
        for i in 1..100 {
            near.consider(i as f32, i);
        }
        near.consider(van().proximity(FROM, [FROM, TO].into_iter()), 0);
        assert!(near.candidates().map(|i| *i).eq(0..48));
    }

    /// cargo test --release --lib vehicle_cost -- --ignored --nocapture
    #[test]
    #[ignore]
    fn vehicle_cost() {
        use std::hint::black_box;
        let mut list = [van(); 48];
        for (i, v) in list.iter_mut().enumerate() {
            v.center[1] = i as f32;
            v.missing = Some(true);
        }
        for n in [0, 48, 48, 48] {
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
