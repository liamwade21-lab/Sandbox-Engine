//! Port against recording: the quantities golden-traces §3 compares and §4 gives tolerances for, and a frame table
//! that shows where the two part (`report`, printed by every scene test: `-- --nocapture`).

use std::fmt::Write as _;

use super::scene::Replay;
use super::trace::{rel, Trace};

/// The largest error over a frame range, and the frame it is at.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Worst {
    pub value: f64,
    pub frame: i64,
}

impl Worst {
    fn add(&mut self, value: f64, frame: i64) {
        // A NaN error is the worst of all.
        if value.is_nan() || value > self.value {
            if !self.value.is_nan() {
                *self = Worst { value, frame };
            }
        }
    }
}

impl std::fmt::Display for Worst {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:.3e} (frame {})", self.value, self.frame)
    }
}

/// One starting body's largest errors over a frame range (golden-traces §4's quantities: "Rel" for mass, radius,
/// density and temperatures, metres and m/s for position and velocity), on the frames both have it alive.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct BodyErrors {
    pub frames: usize,
    pub mass: Worst,
    pub radius: Worst,
    pub density: Worst,
    pub position: Worst,
    pub velocity: Worst,
    /// |Δω|, rad/s (no golden tolerance: shown, not asserted).
    pub spin: Worst,
    pub tcore: Worst,
    pub tsurf: Worst,
}

pub(super) fn body_errors(r: &Replay, k: usize, first: i64, last: i64) -> BodyErrors {
    let mut e = BodyErrors::default();
    for frame in first.max(0)..=last.min(r.results.len() as i64 - 1) {
        let (Some(rec), Some(port)) = (r.trace.row(k, frame), r.results[frame as usize].bodies[k].as_ref()) else {
            continue;
        };
        if !rec.alive {
            continue;
        }
        e.frames += 1;
        e.mass.add(rel(port.mass, rec.mass), frame);
        e.radius.add(rel(port.radius, rec.radius), frame);
        e.density.add(rel(port.density, rec.density), frame);
        e.position.add((port.p - rec.p).length(), frame);
        e.velocity.add((port.v - rec.v).length(), frame);
        e.spin.add((port.w - rec.w).length(), frame);
        if let Some(t) = rec.tcore {
            e.tcore.add(rel(port.tcore as f64, t as f64), frame);
        }
        if let Some(t) = rec.tsurf {
            e.tsurf.add(rel(port.tsurf as f64, t as f64), frame);
        }
    }
    e
}

/// The first frame a starting body's mass differs from its frame-0 mass: contact (the first transfer).
/// A mass change smaller than this is not contact: a rebuilt body's mass becomes its bucket sum on frame 1, which can
/// differ from the recorded mass by one unit in the last place (the recording's `comp` sums each material's buckets, so
/// US's own summation order is lost: R3c's Mars, R3f's Jupiter).
const CONTACT_REL: f64 = 1e-12;

pub(super) fn recorded_contact(t: &Trace) -> Option<i64> {
    let start = t.starting();
    t.bodies
        .iter()
        .find(|row| start.iter().any(|s| s.index == row.index && s.version == row.version && rel(s.mass, row.mass) > CONTACT_REL))
        .map(|row| row.frame)
}

pub(super) fn port_contact(r: &Replay) -> Option<i64> {
    let start = &r.results[0].bodies;
    r.results
        .iter()
        .find(|f| {
            f.bodies.iter().zip(start).any(|(b, s)| match (b, s) {
                (Some(b), Some(s)) => rel(b.mass, s.mass) > CONTACT_REL,
                (b, s) => b.is_some() != s.is_some(),
            })
        })
        .map(|f| f.frame)
}

/// The frame starting body `k` is gone (its `death` event; the port: the first frame it is not in the world).
pub(super) fn recorded_gone(t: &Trace, k: usize) -> Option<i64> {
    let s = t.starting()[k];
    t.starting_deaths.iter().find(|(_, i, v)| *i == s.index && *v == s.version).map(|(f, _, _)| *f)
}

pub(super) fn port_gone(r: &Replay, k: usize) -> Option<i64> {
    r.results.iter().find(|f| f.bodies[k].is_none()).map(|f| f.frame)
}

/// Frames whose advance or substep count differs from the recording's.
pub(super) fn clock_mismatches(r: &Replay) -> Vec<i64> {
    r.results
        .iter()
        .skip(1)
        .filter(|f| {
            let rec = &r.trace.summary[f.frame as usize];
            f.advance != rec.advance || f.step_count != rec.step_count
        })
        .map(|f| f.frame)
        .collect()
}

/// The frame table: every 10th frame (and every frame from contact to contact + 30), port / recorded.
pub(super) fn report(r: &Replay) -> String {
    let t = r.trace;
    let mut s = String::new();
    let contact = recorded_contact(t).unwrap_or(i64::MAX);
    writeln!(
        s,
        "{}: contact port {:?} / recorded {:?}; gone port {:?} / recorded {:?}; clock mismatches {:?}",
        t.scene,
        port_contact(r),
        recorded_contact(t),
        (0..r.ids.len()).map(|k| port_gone(r, k)).collect::<Vec<_>>(),
        (0..r.ids.len()).map(|k| recorded_gone(t, k)).collect::<Vec<_>>(),
        clock_mismatches(r)
    )
    .unwrap();
    writeln!(s, "frame | births p/r (gas p/r) | deaths p (merged+timeout[decayed,nomat,nomass]+other; gas) / r (gas) | bodies: mass rel, radius rel, |dp| m, |dv| m/s, tsurf p/r").unwrap();
    for f in &r.results {
        let frame = f.frame;
        if frame % 10 != 0 && !(contact..=contact + 30).contains(&frame) {
            continue;
        }
        let rec = t.fragment_events.get(&frame).copied().unwrap_or_default();
        let d = f.deaths;
        write!(
            s,
            "{frame:4} | {:3}/{:3} ({}/{}) | {:3} ({}+{}[{},{},{}]+{}; {}) / {:3} ({}) |",
            f.births, rec.births, f.gas_births, rec.gas_births, d.total(), d.merged, d.timeout, d.decayed, d.no_material, d.no_mass, d.other, d.gas, rec.deaths, rec.gas_deaths
        )
        .unwrap();
        for (k, b) in f.bodies.iter().enumerate() {
            match (b, t.row(k, frame)) {
                (Some(p), Some(q)) => write!(
                    s,
                    " [{:.2e} {:.2e} {:.2e} {:.2e} {:.1}/{:.1}]",
                    rel(p.mass, q.mass),
                    rel(p.radius, q.radius),
                    (p.p - q.p).length(),
                    (p.v - q.v).length(),
                    p.tsurf,
                    q.tsurf.unwrap_or(f32::NAN)
                )
                .unwrap(),
                (p, q) => write!(s, " [port {} rec {}]", if p.is_some() { "alive" } else { "gone" }, if q.is_some_and(|q| q.alive) { "alive" } else { "gone" }).unwrap(),
            }
        }
        writeln!(s).unwrap();
        if let (Some(p), Some(q)) = (&f.fragments, t.fragments.iter().find(|q| q.frame == frame)) {
            writeln!(
                s,
                "     fragments p/r: count {}/{} (gas {}/{}), mass {:.4e}/{:.4e} (gas {:.3e}/{:.3e}), |Σmv| {:.3e}/{:.3e}, \
                 mass q50 {:.3e}/{:.3e}, speed q10-50-90 {:.0}-{:.0}-{:.0}/{:.0}-{:.0}-{:.0} m/s, distance q50 {:.4e}/{:.4e} m",
                p.count, q.count, p.gas_count, q.gas_count, p.mass, q.mass, p.gas_mass, q.gas_mass,
                p.momentum.length(), q.momentum.length(), p.mass_q[1], q.mass_q[1],
                p.speed_q[0], p.speed_q[1], p.speed_q[2], q.speed_q[0], q.speed_q[1], q.speed_q[2],
                p.distance_q[1], q.distance_q[1]
            )
            .unwrap();
        }
    }
    s
}

// ---- Checks against golden-traces §4 ---------------------------------------------------------------------------------

/// golden-traces §4's frame ranges, from the scene's own recorded contact frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Range {
    /// Frames 1 to contact − 1 (§4: "frames 0-59 (before contact)").
    Before,
    /// Contact to 119 ("frames 60-119 (the merge)").
    Merge,
    /// 120 to 599.
    After,
}

impl Range {
    fn frames(self, contact: i64) -> (i64, i64) {
        match self {
            Range::Before => (1, contact - 1),
            Range::Merge => (contact, 119),
            Range::After => (120, 599),
        }
    }
}

/// A starting body's quantity with a §4 tolerance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Q {
    Mass,
    Radius,
    Density,
    Position,
    Velocity,
    CoreTemperature,
}

/// One compared quantity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum What {
    /// Starting body `k` over a range.
    Body(usize, Range, Q),
    /// Frames whose advance or substep count differs (§4: exact).
    Clock,
    /// |port − recorded| first contact frame.
    Contact,
    /// |port − recorded| frame starting body `k` is gone.
    Gone(usize),
    /// Total births, "Rel" (§4: ±3 %).
    Births,
    /// Births per frame: the largest gap between the two running totals over all frames, over the recorded total
    /// (the ±3 % count tolerance applied to every frame's total so far).
    BirthCurve,
    /// The same for the solid fragments' deaths (`Density` ≥ 2000 kg/m³), over the recorded total of those.
    SolidDeathCurve,
    /// The same for the gas fragments' deaths (below 2000 kg/m³: the ones `ExpansionSystem` grows, mat §5.10).
    GasDeathCurve,
    /// Solid fragments alive, every 10th frame: the largest gap over the recording's largest count.
    SolidFragments,
    /// Solid fragments' mass, every 10th frame: the largest gap over the recording's largest.
    SolidFragmentMass,
    /// Gas fragments alive, every 10th frame: the largest gap over the recording's largest count.
    GasFragments,
    /// Gas fragments' mass, every 10th frame.
    GasFragmentMass,
}

/// golden-traces §4's tolerance for a port with its own IDs.
fn golden(what: What) -> f64 {
    match what {
        What::Body(_, Range::Before, Q::Position) => 1e-6,
        What::Body(_, Range::Before, Q::Velocity) => 1e-9,
        What::Body(_, Range::Before, _) => 1e-12,
        What::Body(_, _, Q::Density) => 0.0,
        What::Body(_, _, Q::CoreTemperature) => 1e-3,
        What::Body(_, Range::Merge, Q::Mass) => 2e-2,
        What::Body(_, Range::Merge, Q::Radius) => 1e-3,
        What::Body(_, Range::Merge, Q::Position) => 100.0,
        What::Body(_, Range::Merge, Q::Velocity) => 2.0,
        What::Body(_, Range::After, Q::Mass) => 1e-3,
        What::Body(_, Range::After, Q::Radius) => 5e-4,
        What::Body(_, Range::After, Q::Position) => 20e3,
        What::Body(_, Range::After, Q::Velocity) => 5.0,
        What::Clock | What::Contact | What::Gone(_) => 0.0,
        What::Births
        | What::BirthCurve
        | What::SolidDeathCurve
        | What::GasDeathCurve
        | What::SolidFragments
        | What::SolidFragmentMass
        | What::GasFragments
        | What::GasFragmentMass => 0.03,
    }
}

/// The running totals' largest gap, over the recorded total.
fn curve_gap(port: impl Fn(&super::scene::FrameResult) -> usize, rec: impl Fn(&super::trace::FragmentEvents) -> usize, r: &Replay) -> f64 {
    let (mut p, mut q, mut gap) = (0usize, 0usize, 0usize);
    for f in &r.results[1..] {
        p += port(f);
        q += r.trace.fragment_events.get(&f.frame).map_or(0, &rec);
        gap = gap.max(p.abs_diff(q));
    }
    if q == 0 {
        gap as f64
    } else {
        gap as f64 / q as f64
    }
}

/// The largest gap between the port's and the recording's fragment statistic, over the recording's largest value.
fn stats_gap(r: &Replay, stat: impl Fn(&super::trace::FragmentStats) -> f64) -> f64 {
    let (mut gap, mut scale) = (0.0f64, 0.0f64);
    for f in &r.results {
        let (Some(p), Some(q)) = (&f.fragments, r.trace.fragments.iter().find(|q| q.frame == f.frame)) else { continue };
        gap = gap.max((stat(p) - stat(q)).abs());
        scale = scale.max(stat(q).abs());
    }
    if scale == 0.0 {
        gap
    } else {
        gap / scale
    }
}

/// The measured value of `what`; `None` when it does not apply (a body gone before the range).
fn measure(r: &Replay, contact: i64, what: What) -> Option<f64> {
    // A recorded frame after the last one run did not happen yet.
    let ran = |f: Option<i64>| f.filter(|&f| f < r.results.len() as i64);
    let frame_gap = |p: Option<i64>, q: Option<i64>| match (p, q) {
        (Some(p), Some(q)) => (p - q).abs() as f64,
        (None, None) => 0.0,
        _ => f64::INFINITY,
    };
    Some(match what {
        What::Body(k, range, q) => {
            let (first, last) = range.frames(contact);
            let e = body_errors(r, k, first, last);
            if e.frames == 0 {
                return None;
            }
            match q {
                Q::Mass => e.mass.value,
                Q::Radius => e.radius.value,
                Q::Density => e.density.value,
                Q::Position => e.position.value,
                Q::Velocity => e.velocity.value,
                Q::CoreTemperature => e.tcore.value,
            }
        }
        What::Clock => clock_mismatches(r).len() as f64,
        What::Contact => frame_gap(port_contact(r), ran(recorded_contact(r.trace))),
        What::Gone(k) => frame_gap(port_gone(r, k), ran(recorded_gone(r.trace, k))),
        What::Births => {
            let port: usize = r.results.iter().skip(1).map(|f| f.births).sum();
            let rec: usize = r.trace.fragment_events.range(1..r.results.len() as i64).map(|(_, e)| e.births).sum();
            rel(port as f64, rec as f64)
        }
        What::BirthCurve => curve_gap(|f| f.births, |e| e.births, r),
        What::SolidDeathCurve => curve_gap(|f| f.deaths.total() - f.deaths.gas, |e| e.deaths - e.gas_deaths, r),
        What::GasDeathCurve => curve_gap(|f| f.deaths.gas, |e| e.gas_deaths, r),
        What::SolidFragments => stats_gap(r, |s| (s.count - s.gas_count) as f64),
        What::SolidFragmentMass => stats_gap(r, |s| s.mass - s.gas_mass),
        What::GasFragments => stats_gap(r, |s| s.gas_count as f64),
        What::GasFragmentMass => stats_gap(r, |s| s.gas_mass),
    })
}

/// A scene's comparisons: every `What` at its golden tolerance unless an interim bound replaces it.
pub(super) struct Checks<'r, 't> {
    r: &'r Replay<'t>,
    contact: i64,
    interim: Vec<(What, f64)>,
}

impl<'r, 't> Checks<'r, 't> {
    pub(super) fn new(r: &'r Replay<'t>) -> Checks<'r, 't> {
        let contact = recorded_contact(r.trace).expect("a scene with contact");
        Checks { r, contact, interim: Vec::new() }
    }

    /// An interim bound for `what` (its reason is the `TIGHTEN` / `BUG` / `OWN IDS` comment at the call).
    pub(super) fn interim(&mut self, what: What, bound: f64) -> &mut Self {
        assert!(!self.interim.iter().any(|(w, _)| *w == what), "{what:?} twice");
        self.interim.push((what, bound));
        self
    }

    /// The measured value of `what` (`None` when it does not apply).
    pub(super) fn measured(&self, what: What) -> Option<f64> {
        measure(self.r, self.contact, what)
    }

    /// Every quantity of golden-traces §4 for every starting body and range the scene ran through.
    fn all(&self) -> Vec<What> {
        let n = self.r.ids.len();
        let mut all = vec![What::Clock, What::Contact];
        all.extend((0..n).map(What::Gone));
        all.extend([
            What::Births,
            What::BirthCurve,
            What::SolidDeathCurve,
            What::GasDeathCurve,
            What::SolidFragments,
            What::SolidFragmentMass,
            What::GasFragments,
            What::GasFragmentMass,
        ]);
        let ranges = [Range::Before, Range::Merge, Range::After];
        let qs = [Q::Mass, Q::Radius, Q::Density, Q::Position, Q::Velocity, Q::CoreTemperature];
        for k in 0..n {
            for range in ranges {
                if range.frames(self.contact).0 >= self.r.results.len() as i64 {
                    continue;
                }
                all.extend(qs.map(|q| What::Body(k, range, q)));
            }
        }
        all
    }

    /// Prints the table and fails on any quantity outside its bound (and on an interim bound for nothing measured).
    pub(super) fn assert_all(&self) {
        let mut lines = Vec::new();
        let mut failures = Vec::new();
        for (what, _) in &self.interim {
            if !self.all().contains(what) {
                failures.push(format!("{what:?}: an interim bound for a quantity this run does not measure"));
            }
        }
        for what in self.all() {
            let Some(measured) = measure(self.r, self.contact, what) else { continue };
            let golden = golden(what);
            let interim = self.interim.iter().find(|(w, _)| *w == what).map(|(_, b)| *b);
            let bound = interim.unwrap_or(golden);
            let ok = measured <= bound;
            let note = match interim {
                Some(_) if measured <= golden => " (interim no longer needed: tighten it)",
                Some(_) => " (interim)",
                None => "",
            };
            let line = format!("{what:?}: measured {measured:.3e}, golden {golden:.0e}, bound {bound:.3e}{note}");
            if !ok {
                failures.push(format!("{line}; measured × 1.5 = {:.2e}", measured * 1.5));
            }
            lines.push(line);
        }
        eprintln!("{}\n{}", report(self.r), lines.join("\n"));
        assert!(failures.is_empty(), "{}: outside the bounds:\n{}", self.r.trace.scene, failures.join("\n"));
    }
}

/// The port against itself with every entity index moved (`Replay::with_ids_shifted`): what `what` owes to the ids
/// alone, the same measure as `measure` with `b` in the recording's place. For the quantities an `OWN IDS` row names.
pub(super) fn own_id_spread(a: &Replay, b: &Replay, what: What) -> f64 {
    let n = a.results.len().min(b.results.len());
    let curve = |x: &dyn Fn(&super::scene::FrameResult) -> usize| {
        let (mut p, mut q, mut gap) = (0usize, 0usize, 0usize);
        for (fa, fb) in a.results[1..n].iter().zip(&b.results[1..n]) {
            p += x(fa);
            q += x(fb);
            gap = gap.max(p.abs_diff(q));
        }
        gap as f64 / q.max(1) as f64
    };
    let stats = |x: &dyn Fn(&super::trace::FragmentStats) -> f64| {
        let (mut gap, mut scale) = (0.0f64, 0.0f64);
        for (fa, fb) in a.results[..n].iter().zip(&b.results[..n]) {
            if let (Some(sa), Some(sb)) = (&fa.fragments, &fb.fragments) {
                gap = gap.max((x(sa) - x(sb)).abs());
                scale = scale.max(x(sb).abs());
            }
        }
        if scale == 0.0 { gap } else { gap / scale }
    };
    match what {
        What::Births => {
            let total = |r: &Replay| r.results[1..n].iter().map(|f| f.births).sum::<usize>() as f64;
            rel(total(a), total(b))
        }
        What::BirthCurve => curve(&|f| f.births),
        What::SolidDeathCurve => curve(&|f| f.deaths.total() - f.deaths.gas),
        What::GasDeathCurve => curve(&|f| f.deaths.gas),
        What::SolidFragments => stats(&|s| (s.count - s.gas_count) as f64),
        What::SolidFragmentMass => stats(&|s| s.mass - s.gas_mass),
        What::GasFragments => stats(&|s| s.gas_count as f64),
        What::GasFragmentMass => stats(&|s| s.gas_mass),
        what => panic!("{what:?}: no own-ID spread"),
    }
}
