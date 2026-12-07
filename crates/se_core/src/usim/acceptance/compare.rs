//! Port against recording: the quantities golden-traces §3 compares and §4 gives tolerances for, and a frame table
//! that shows where the two part (`report`, printed by every scene test: `-- --nocapture`). The same measures compare
//! the port with another run of itself (`Reference::Port`: the "own IDs" spread).

use std::fmt::Write as _;

use glam::DVec3;

use super::scene::{FrameResult, Replay, Snapshot};
use super::trace::{rel, FragmentEvents, FragmentStats, Trace};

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

/// What a replay is compared with: its recording, or another replay of the same scene (the port's own spread).
#[derive(Clone, Copy)]
pub(super) enum Reference<'a> {
    Recording(&'a Trace),
    Port(&'a Replay<'a>),
}

/// One frame's fragment births and deaths as the comparisons read them (`FragmentKind::Built` unless named).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Counts {
    births: usize,
    solid_deaths: usize,
    gas_deaths: usize,
    shed_births: usize,
    volatile_births: usize,
}

impl Counts {
    fn of_port(f: &FrameResult) -> Counts {
        Counts {
            births: f.births,
            solid_deaths: f.deaths.total() - f.deaths.gas,
            gas_deaths: f.deaths.gas,
            shed_births: f.shed_births,
            volatile_births: f.volatile_births,
        }
    }

    fn of_recording(e: &FragmentEvents) -> Counts {
        Counts {
            births: e.births,
            solid_deaths: e.deaths - e.gas_deaths,
            gas_deaths: e.gas_deaths,
            shed_births: e.shed_births,
            volatile_births: e.volatile_births,
        }
    }
}

impl<'a> Reference<'a> {
    /// Starting body `k` at `frame` while alive.
    fn body(&self, k: usize, frame: i64) -> Option<Snapshot> {
        match self {
            Reference::Recording(t) => t.row(k, frame).filter(|r| r.alive).map(|r| Snapshot {
                mass: r.mass,
                radius: r.radius,
                density: r.density,
                p: r.p,
                v: r.v,
                w: r.w,
                // A missing recorded temperature compares as equal (it is not checked).
                tcore: r.tcore.unwrap_or(f32::NAN),
                tsurf: r.tsurf.unwrap_or(f32::NAN),
            }),
            Reference::Port(r) => r.results.get(frame as usize).and_then(|f| f.bodies[k].clone()),
        }
    }

    fn counts(&self, frame: i64) -> Counts {
        match self {
            Reference::Recording(t) => t.fragment_events.get(&frame).map(Counts::of_recording).unwrap_or_default(),
            Reference::Port(r) => r.results.get(frame as usize).map(Counts::of_port).unwrap_or_default(),
        }
    }

    fn stats(self, frame: i64) -> Option<&'a FragmentStats> {
        match self {
            Reference::Recording(t) => t.fragments.iter().find(|q| q.frame == frame),
            Reference::Port(r) => r.results.get(frame as usize).and_then(|f| f.fragments.as_ref()),
        }
    }

    /// (Σ m v, Σ m) over every body.
    fn momentum(&self, frame: i64) -> Option<(DVec3, f64)> {
        match self {
            Reference::Recording(t) => t.summary.get(frame as usize).map(|s| (s.momentum, s.total_mass)),
            Reference::Port(r) => r.results.get(frame as usize).map(|f| (f.momentum, f.total_mass)),
        }
    }

    fn clock(&self, frame: i64) -> Option<(f64, i32)> {
        match self {
            Reference::Recording(t) => t.summary.get(frame as usize).map(|s| (s.advance, s.step_count)),
            Reference::Port(r) => r.results.get(frame as usize).map(|f| (f.advance, f.step_count)),
        }
    }

    fn contact(&self) -> Option<i64> {
        match self {
            Reference::Recording(t) => recorded_contact(t),
            Reference::Port(r) => port_contact(r),
        }
    }

    fn gone(&self, k: usize) -> Option<i64> {
        match self {
            Reference::Recording(t) => recorded_gone(t, k),
            Reference::Port(r) => port_gone(r, k),
        }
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
    /// |Δω| over the reference's |ω| of the same frame (`spin_rel`).
    pub spin: Worst,
    pub tcore: Worst,
    pub tsurf: Worst,
}

pub(super) fn body_errors(r: &Replay, reference: Reference, k: usize, first: i64, last: i64) -> BodyErrors {
    let mut e = BodyErrors::default();
    for frame in first.max(0)..=last.min(r.results.len() as i64 - 1) {
        let (Some(q), Some(p)) = (reference.body(k, frame), r.results[frame as usize].bodies[k].as_ref()) else {
            continue;
        };
        e.frames += 1;
        e.mass.add(rel(p.mass, q.mass), frame);
        e.radius.add(rel(p.radius, q.radius), frame);
        e.density.add(rel(p.density, q.density), frame);
        e.position.add((p.p - q.p).length(), frame);
        e.velocity.add((p.v - q.v).length(), frame);
        e.spin.add(spin_rel(p.w, q.w), frame);
        if !q.tcore.is_nan() {
            e.tcore.add(rel(p.tcore as f64, q.tcore as f64), frame);
        }
        if !q.tsurf.is_nan() {
            e.tsurf.add(rel(p.tsurf as f64, q.tsurf as f64), frame);
        }
    }
    e
}

/// A spin's gap, frame by frame: |Δω| over the reference's |ω| (|Δω| itself when the reference does not spin).
pub(super) fn spin_rel(port: DVec3, reference: DVec3) -> f64 {
    let s = reference.length();
    let d = (port - reference).length();
    if s > 0.0 { d / s } else { d }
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

/// Frames whose advance or substep count differs from the reference's.
fn clock_mismatches(r: &Replay, reference: Reference) -> Vec<i64> {
    r.results.iter().skip(1).filter(|f| reference.clock(f.frame) != Some((f.advance, f.step_count))).map(|f| f.frame).collect()
}

/// The frame table: every 10th frame (and every frame from contact to contact + 30), port / recorded.
pub(super) fn report(r: &Replay) -> String {
    let t = r.trace;
    let mut s = String::new();
    let contact = recorded_contact(t).unwrap_or(i64::MAX);
    writeln!(
        s,
        "{} ({:?}): contact port {:?} / recorded {:?}; gone port {:?} / recorded {:?}; clock mismatches {:?}",
        t.scene,
        r.surface,
        port_contact(r),
        recorded_contact(t),
        (0..r.ids.len()).map(|k| port_gone(r, k)).collect::<Vec<_>>(),
        (0..r.ids.len()).map(|k| recorded_gone(t, k)).collect::<Vec<_>>(),
        clock_mismatches(r, Reference::Recording(t))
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
        if rec.shed_births + rec.volatile_births > 0 {
            write!(s, " | recorded later-phase births: shed {}, volatile {}", rec.shed_births, rec.volatile_births).unwrap();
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
    /// golden-traces §4: rel 1e-4 before contact, 1e-3 after, "starting from the trace's own frame-0 `tsurf` (GPU
    /// surface)". With `SurfaceSource::Recorded` it is fed, so it checks only that the feed reached the body.
    SurfaceTemperature,
    /// Before contact only: the spin the tides drive (tidal §5.3, §5.10), the largest |Δω| over the recording's largest
    /// |ω| in the range. golden-traces §4 gives no tolerance for it (my reading below, `golden`).
    Spin,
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
    /// golden-traces §3's "mass distribution": every 10th frame with at least `MIN_DISTRIBUTION` fragments on both
    /// sides, the largest "Rel" of the 10th, 50th and 90th percentile of the fragments' masses.
    MassQuantiles,
    /// The same for the fragments' speeds relative to the primary (§3's "speed distribution").
    SpeedQuantiles,
    /// §3's "total momentum (`summary.csv`)" as the barycentre's velocity: every frame, |Σ m v − Σ m v (recorded)|
    /// over the recorded total mass, m/s.
    Momentum,
    /// Later phases' fragments' births, total "Rel" (`FragmentKind`: surface shedding, built; volatilization, P7); the
    /// other fragment rows leave them out.
    ShedBirths,
    VolatileBirths,
}

impl What {
    /// A quantity of the frames before contact: the clock and the starting bodies' `Before` rows. (The clock is
    /// compared over every frame; it holds the substeps, which no surface temperature changes.)
    pub(super) fn before_contact(self) -> bool {
        matches!(self, What::Clock | What::Body(_, Range::Before, _))
    }
}

/// The fewest fragments a percentile is compared over (below it a percentile is a handful of draws).
const MIN_DISTRIBUTION: usize = 20;

/// golden-traces §4's tolerance for a port with its own IDs.
pub(super) fn golden(what: What) -> f64 {
    match what {
        What::Body(_, Range::Before, Q::Position) => 1e-6,
        What::Body(_, Range::Before, Q::Velocity) => 1e-9,
        What::Body(_, Range::Before, Q::SurfaceTemperature) => 1e-4,
        // My reading: golden-traces §4 has no spin row, and US's own Burst-against-plain noise gives none either: R5's
        // repeat set has the starting bodies' spins identical before contact (`repeat.csv`'s `spin` rows, 0 for frames
        // 0-59; 1.3e-2 through the merge). Measured frame by frame (`spin_rel`), the port is at most 1.145e-3 off
        // (R3c's Mars at frames 18-36; R3c's Earth 4.99e-4, R3f's Jupiter 6.9e-7, R3a's Ceres 3.8e-7, the rest 0):
        // the port's start misses what the recordings do not hold (the bodies' places in the two load frames, the
        // catalog shape's last bits). 1.5 times that, rounded up.
        What::Body(_, Range::Before, Q::Spin) => 1.8e-3,
        What::Body(_, _, Q::Spin) => unreachable!("spin is compared before contact only"),
        What::Body(_, _, Q::SurfaceTemperature) => 1e-3,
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
        | What::GasFragmentMass
        | What::ShedBirths
        | What::VolatileBirths => 0.03,
        // My reading of §3 ("compare fragments statistically"), which gives no tolerance of its own: the percentiles
        // at §4's ±3 % for counts; the total momentum, a mass-weighted mean velocity, at §4's velocity tolerance after
        // contact (5 m/s; before contact the starting bodies' 1e-9 m/s rows hold it tighter).
        What::MassQuantiles | What::SpeedQuantiles => 0.03,
        What::Momentum => 5.0,
    }
}

/// `max` that keeps a NaN (`f64::max` drops it): a NaN gap must fail its comparison, not vanish.
fn max_keep_nan(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

/// The running totals' largest gap, over the reference's total.
fn curve_gap(r: &Replay, reference: Reference, count: fn(&Counts) -> usize) -> f64 {
    let (mut p, mut q, mut gap) = (0usize, 0usize, 0usize);
    for f in &r.results[1..] {
        p += count(&Counts::of_port(f));
        q += count(&reference.counts(f.frame));
        gap = gap.max(p.abs_diff(q));
    }
    gap as f64 / q.max(1) as f64
}

/// Total births over the frames run, "Rel".
fn births_rel(r: &Replay, reference: Reference, count: fn(&Counts) -> usize) -> f64 {
    let p: usize = r.results[1..].iter().map(|f| count(&Counts::of_port(f))).sum();
    let q: usize = r.results[1..].iter().map(|f| count(&reference.counts(f.frame))).sum();
    rel(p as f64, q as f64)
}

/// The port's and the reference's fragment statistics of the same frames.
fn paired_stats<'a>(r: &'a Replay, reference: Reference<'a>) -> impl Iterator<Item = (&'a FragmentStats, &'a FragmentStats)> {
    r.results.iter().filter_map(move |f| Some((f.fragments.as_ref()?, reference.stats(f.frame)?)))
}

/// The largest gap between the port's and the reference's fragment statistic, over the reference's largest value.
fn stats_gap(r: &Replay, reference: Reference, stat: fn(&FragmentStats) -> f64) -> f64 {
    let (mut gap, mut scale) = (0.0f64, 0.0f64);
    for (p, q) in paired_stats(r, reference) {
        gap = max_keep_nan(gap, (stat(p) - stat(q)).abs());
        scale = max_keep_nan(scale, stat(q).abs());
    }
    if scale == 0.0 {
        gap
    } else {
        gap / scale
    }
}

/// The largest "Rel" of the three percentiles of `q` over the frames where both sides have `MIN_DISTRIBUTION`
/// fragments; 0 when there is no such frame.
fn quantiles_gap(r: &Replay, reference: Reference, q: fn(&FragmentStats) -> [f64; 3]) -> f64 {
    paired_stats(r, reference)
        .filter(|(a, b)| a.count >= MIN_DISTRIBUTION && b.count >= MIN_DISTRIBUTION)
        .flat_map(|(a, b)| q(a).into_iter().zip(q(b)).map(|(x, y)| rel(x, y)).collect::<Vec<_>>())
        .fold(0.0, max_keep_nan)
}

/// The measured value of `what` against `reference`; `None` when it does not apply (a body gone before the range).
pub(super) fn measure(r: &Replay, reference: Reference, contact: i64, what: What) -> Option<f64> {
    // A reference frame after the last one run did not happen yet.
    let ran = |f: Option<i64>| f.filter(|&f| f < r.results.len() as i64);
    let frame_gap = |p: Option<i64>, q: Option<i64>| match (p, q) {
        (Some(p), Some(q)) => (p - q).abs() as f64,
        (None, None) => 0.0,
        _ => f64::INFINITY,
    };
    Some(match what {
        What::Body(k, range, q) => {
            let (first, last) = range.frames(contact);
            let e = body_errors(r, reference, k, first, last);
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
                Q::SurfaceTemperature => e.tsurf.value,
                Q::Spin => e.spin.value,
            }
        }
        What::Clock => clock_mismatches(r, reference).len() as f64,
        What::Contact => frame_gap(port_contact(r), ran(reference.contact())),
        What::Gone(k) => frame_gap(port_gone(r, k), ran(reference.gone(k))),
        What::Births => births_rel(r, reference, |c| c.births),
        What::BirthCurve => curve_gap(r, reference, |c| c.births),
        What::SolidDeathCurve => curve_gap(r, reference, |c| c.solid_deaths),
        What::GasDeathCurve => curve_gap(r, reference, |c| c.gas_deaths),
        What::SolidFragments => stats_gap(r, reference, |s| (s.count - s.gas_count) as f64),
        What::SolidFragmentMass => stats_gap(r, reference, |s| s.mass - s.gas_mass),
        What::GasFragments => stats_gap(r, reference, |s| s.gas_count as f64),
        What::GasFragmentMass => stats_gap(r, reference, |s| s.gas_mass),
        What::MassQuantiles => quantiles_gap(r, reference, |s| s.mass_q),
        What::SpeedQuantiles => quantiles_gap(r, reference, |s| s.speed_q),
        What::Momentum => r.results[1..]
            .iter()
            .map(|f| reference.momentum(f.frame).map_or(f64::NAN, |(p, m)| (f.momentum - p).length() / m))
            .fold(0.0, max_keep_nan),
        What::ShedBirths => births_rel(r, reference, |c| c.shed_births),
        What::VolatileBirths => births_rel(r, reference, |c| c.volatile_births),
    })
}

/// Every quantity of golden-traces §3 and §4 for every starting body and range a replay ran through.
pub(super) fn all(r: &Replay, contact: i64) -> Vec<What> {
    let n = r.ids.len();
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
        What::MassQuantiles,
        What::SpeedQuantiles,
        What::Momentum,
        What::ShedBirths,
        What::VolatileBirths,
    ]);
    let qs = [Q::Mass, Q::Radius, Q::Density, Q::Position, Q::Velocity, Q::CoreTemperature, Q::SurfaceTemperature];
    for k in 0..n {
        for range in [Range::Before, Range::Merge, Range::After] {
            if range.frames(contact).0 < r.results.len() as i64 {
                all.extend(qs.map(|q| What::Body(k, range, q)));
                if range == Range::Before {
                    all.push(What::Body(k, range, Q::Spin));
                }
            }
        }
    }
    all
}

/// A scene's comparisons against its recording: every `What` at its golden tolerance unless an interim bound replaces
/// it.
pub(super) struct Checks<'r, 't> {
    r: &'r Replay<'t>,
    contact: i64,
    interim: Vec<(What, f64)>,
    /// Only what comes before the recorded contact (the clock and the starting bodies' `Before` rows).
    before_contact_only: bool,
}

impl<'r, 't> Checks<'r, 't> {
    pub(super) fn new(r: &'r Replay<'t>) -> Checks<'r, 't> {
        let contact = recorded_contact(r.trace).expect("a scene with contact");
        Checks { r, contact, interim: Vec::new(), before_contact_only: false }
    }

    /// Checks only what comes before the recorded contact (`What::before_contact`).
    pub(super) fn before_contact_only(&mut self) -> &mut Self {
        self.before_contact_only = true;
        self
    }

    /// An interim bound for `what` (its reason is the row's cause in `scenes.rs`).
    pub(super) fn interim(&mut self, what: What, bound: f64) -> &mut Self {
        assert!(!self.interim.iter().any(|(w, _)| *w == what), "{what:?} twice");
        self.interim.push((what, bound));
        self
    }

    /// The measured value of `what` (`None` when it does not apply).
    pub(super) fn measured(&self, what: What) -> Option<f64> {
        measure(self.r, Reference::Recording(self.r.trace), self.contact, what)
    }

    /// Prints the table and fails on any quantity outside its bound (and on an interim bound for nothing measured).
    pub(super) fn assert_all(&self) {
        let mut all = all(self.r, self.contact);
        if self.before_contact_only {
            all.retain(|w| w.before_contact());
        }
        let mut lines = Vec::new();
        let mut failures = Vec::new();
        for (what, _) in &self.interim {
            if !all.contains(what) {
                failures.push(format!("{what:?}: an interim bound for a quantity this run does not measure"));
            }
        }
        for what in all {
            let Some(measured) = self.measured(what) else { continue };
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
        assert!(failures.is_empty(), "{} ({:?}): outside the bounds:\n{}", self.r.trace.scene, self.r.surface, failures.join("\n"));
    }
}
