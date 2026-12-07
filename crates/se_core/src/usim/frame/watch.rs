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
        if !self.watch.on || self.watch.fault.is_some() {
            return;
        }
        let found = self.bodies().find_map(|(id, b)| b.first_non_finite_watched().map(|field| (id, field, b)));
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

    use crate::usim::config::Settings;
    use crate::usim::quirks::Quirks;
    use crate::usim::stars::scenes::{earth, step};
    use crate::usim::world::UsWorld;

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
