//! The finite watch (ours, no US system): when a caller turns it on (`UsWorld::watch_finite`), the frame looks at every
//! body after each group of systems and keeps the first place a number a caller reads
//! ([`Body::first_non_finite`](crate::usim::Body::first_non_finite)), or one that feeds a place and velocity within the
//! frame (acceleration, jerk, force, torque, density), stopped being finite: which frame, after which systems, which
//! body, which field. It changes nothing in the world; off, each checkpoint is one test.

use crate::usim::ids::BodyId;
use crate::usim::world::UsWorld;

/// Where a body first turned non-finite.
#[derive(Clone, Debug, PartialEq)]
pub struct FiniteFault {
    /// The world's frame, counted from 1 since the watch was turned on.
    pub frame: u64,
    /// The checkpoint it was first seen at: the group of systems that ran last (`frame/mod.rs`'s names), or
    /// `"between frames"` when it was already so as the frame began (an edit, a removal or a readback the caller gave).
    pub after: &'static str,
    pub body: BodyId,
    /// The field: one [`Body::first_non_finite`](crate::usim::Body::first_non_finite) names, or the acceleration, jerk,
    /// force, torque or density.
    pub field: &'static str,
    /// The body as it was then (its `Debug`), for the systems' own fields.
    pub dump: String,
}

/// The watch's state on a world.
#[derive(Clone, Debug, Default)]
pub(crate) struct FiniteWatch {
    on: bool,
    frames: u64,
    fault: Option<FiniteFault>,
}

impl UsWorld {
    /// Turns the finite watch on or off (off clears what it found).
    pub fn watch_finite(&mut self, on: bool) {
        self.watch = FiniteWatch { on, ..FiniteWatch::default() };
    }

    /// The first place a body turned non-finite since the watch was turned on, if it has.
    pub fn finite_fault(&self) -> Option<&FiniteFault> {
        self.watch.fault.as_ref()
    }

    /// A frame begins: counted, and anything already non-finite came from between frames.
    pub(super) fn watch_frame_start(&mut self) {
        #[cfg(test)]
        probe::call(self, "between frames");
        if self.watch.on {
            self.watch.frames += 1;
            self.watch_point("between frames");
        }
    }

    /// The checkpoint after the group of systems named `after`.
    pub(super) fn watch_point(&mut self, after: &'static str) {
        #[cfg(test)]
        probe::call(self, after);
        self.watch_bodies(after);
        // The step-cost test's laps: the watch is a part of its own (every checkpoint follows a lap).
        #[cfg(test)]
        super::laps::lap("finite watch");
    }

    /// The checkpoint after a group of systems that writes none of the numbers the watch looks at (said at each call;
    /// `acceptance::cost`'s `the_unwatched_groups_write_no_watched_field` holds them to it over a whole collision):
    /// nothing can have turned non-finite since the last checkpoint, so the bodies are not looked at again.
    pub(super) fn watch_point_unchanged(&mut self, _after: &'static str) {
        #[cfg(test)]
        probe::call(self, _after);
        #[cfg(test)]
        super::laps::lap("finite watch");
    }

    /// The watch's look at the bodies after `after`.
    fn watch_bodies(&mut self, after: &'static str) {
        if !self.watch.on || self.watch.fault.is_some() {
            return;
        }
        // Nearly every body passes the one-test check; only one that fails is asked which field it is.
        let found = self
            .bodies()
            .filter(|(_, b)| !b.watched_all_finite())
            .find_map(|(id, b)| b.first_non_finite_watched().map(|field| (id, field, b)));
        if let Some((body, field, b)) = found {
            let fault = FiniteFault { frame: self.watch.frames, after, body, field, dump: format!("{b:?}") };
            self.watch.fault = Some(fault);
        }
    }
}

/// Test builds only: a look at the world at every checkpoint of the watch (`"between frames"` as a frame begins, then
/// after each group of systems), whether the watch is on or not, so a test can find the group that changes a field.
/// Nothing is called until `probe::set` on this thread.
#[cfg(test)]
pub(crate) mod probe {
    use std::cell::RefCell;

    use crate::usim::world::UsWorld;

    type Probe = Box<dyn FnMut(&UsWorld, &'static str)>;

    thread_local! {
        static PROBE: RefCell<Option<Probe>> = const { RefCell::new(None) };
    }

    /// From now on `f` is called at every checkpoint of every world stepped on this thread, until `clear`.
    pub(crate) fn set(f: impl FnMut(&UsWorld, &'static str) + 'static) {
        PROBE.with(|p| *p.borrow_mut() = Some(Box::new(f)));
    }

    pub(crate) fn clear() {
        PROBE.with(|p| *p.borrow_mut() = None);
    }

    pub(super) fn call(w: &UsWorld, after: &'static str) {
        PROBE.with(|p| {
            if let Some(f) = p.borrow_mut().as_mut() {
                f(w, after);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use glam::DVec3;

    use crate::usim::body::Body;
    use crate::usim::config::Settings;
    use crate::usim::quirks::Quirks;
    use crate::usim::stars::scenes::{earth, step};
    use crate::usim::world::UsWorld;

    /// The watch's one-test check answers as the field-by-field one: for each watched field made NaN, +inf or -inf (and
    /// one made huge, which must still pass), on a body with and without a temperature and a luminosity.
    #[test]
    fn the_one_test_check_agrees_with_the_field_by_field_one() {
        type Set = fn(&mut Body, f64);
        let sets: [(&str, Set); 15] = [
            ("position", |b, x| b.position.value.y = x),
            ("velocity", |b, x| b.velocity.value.z = x),
            ("angular_velocity", |b, x| b.angular_velocity.value.x = x),
            ("rotation", |b, x| b.rotation.value.w = x as f32),
            ("mass", |b, x| b.mass.value = x),
            ("radius", |b, x| b.radius.value = x),
            ("temperature.surface", |b, x| b.temperature.as_mut().unwrap().surface = x as f32),
            ("temperature.core", |b, x| b.temperature.as_mut().unwrap().core = x as f32),
            ("luminosity", |b, x| b.luminosity.as_mut().unwrap().value = x),
            ("acceleration", |b, x| b.acceleration.value.x = x),
            ("jerk", |b, x| b.jerk.value.y = x),
            ("force", |b, x| b.force.value.z = x),
            ("torque", |b, x| b.torque.value.x = x),
            ("density", |b, x| b.density.value = x),
            ("previous acceleration", |b, x| b.acceleration.previous_value.x = x),
        ];
        let mut base = earth();
        base.luminosity = Some(Default::default());
        assert!(base.temperature.is_some());
        let bare = Body { temperature: None, luminosity: None, ..base.clone() };
        for b in [&base, &bare] {
            assert!(b.watched_all_finite() && b.first_non_finite_watched().is_none());
        }
        for (name, set) in sets {
            for x in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX, -f64::MAX, 1e300] {
                let mut b = base.clone();
                set(&mut b, x);
                assert_eq!(b.watched_all_finite(), b.first_non_finite_watched().is_none(), "{name} = {x}");
            }
        }
    }

    #[test]
    fn the_watch_names_the_first_non_finite_field_and_where_it_came_from() {
        let world = || {
            let mut w = UsWorld::new(Settings::default(), Quirks::game(), 60.0);
            let e = w.add_body(earth()).unwrap();
            step(&mut w, 60.0);
            (w, e)
        };
        // Off: nothing is kept.
        let (mut w, e) = world();
        w.body_mut(e).unwrap().angular_velocity.value = DVec3::splat(f64::NAN);
        step(&mut w, 60.0);
        assert!(w.finite_fault().is_none());
        // On: a NaN put in between frames is seen as the next frame begins, by its field.
        let (mut w, e) = world();
        w.watch_finite(true);
        w.body_mut(e).unwrap().angular_velocity.value = DVec3::splat(f64::NAN);
        step(&mut w, 60.0);
        let f = w.finite_fault().expect("caught");
        assert_eq!((f.frame, f.after, f.body, f.field), (1, "between frames", e, "angular_velocity"));
        assert!(f.dump.contains("angular_velocity"));
        // The first one is kept; turning it on again clears it.
        step(&mut w, 60.0);
        assert_eq!(w.finite_fault().map(|f| f.frame), Some(1));
        w.watch_finite(true);
        assert!(w.finite_fault().is_none());
    }
}
