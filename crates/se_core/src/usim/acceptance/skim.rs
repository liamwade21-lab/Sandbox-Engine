//! Which fragments meet the Earth in R4a, and for how long (task V-core item 7). At 300 s frames an impact's shock
//! cap grows by its shockwave speed times the frame each frame its contact lasts, and the frame's heat goes over all
//! of it again (`ImpactEventSystem.cs:162-165`, `:542`; `SurfaceImpactHeatSystem.cs:178`, `:192-206`), so a fragment
//! that stays in contact for several frames heats a hemisphere where one swallowed in a frame heats a spot.
//!
//! At the recorded ids under US's set the port meets the Earth as the recording does: the Earth's gain every frame is
//! the recording's within 1 % (the expanded gas clouds that overlap it for most of the run, and the two rock
//! fragments, each swallowed whole in one frame, at the recording's frames). That holds once the Moon's surface
//! temperature on the frames the recording leaves it out is its last recorded one (`SurfaceSource::RecordedHeld`):
//! fed nothing there, the Moon takes the port's single-point temperature (797 K against US's 295.6 K), its gas
//! fragments are born that hot and expand 1.64 times as fast (`materials/expansion.rs`: `√T`), and from frame 29 they
//! overlap the Earth frames early. So the contacts themselves are US's; under other ids, or the game's set (whose T2.1
//! draws the shedding stream differently from the second shedding frame, FR T2.1), the fragments are other ones,
//! and some rock fragments graze the Earth for several frames: chance, counted by the ignored study below.

use std::collections::BTreeMap;

use super::scene::{IdSet, Replay, SurfaceSource, RECORDED_ID_SETS};
use super::trace::{rel, Trace};
use crate::usim::ids::BodyId;
use crate::usim::quirks::Quirks;
use crate::usim::report::ReportEvent;

/// One fragment's meeting with the Earth.
#[derive(Clone, Debug, Default, PartialEq)]
struct Contact {
    /// Rock (`Density` at or above 2,000 kg/m³ when it first gave the Earth mass) or gas.
    rock: bool,
    /// The frames on which it gave the Earth mass, and how much.
    frames: Vec<(i64, f64)>,
}

impl Contact {
    /// The longest run of consecutive frames it gave the Earth mass.
    fn longest(&self) -> usize {
        let (mut best, mut run, mut last) = (0, 0, i64::MIN);
        for &(f, _) in &self.frames {
            run = if f == last + 1 { run + 1 } else { 1 };
            best = best.max(run);
            last = f;
        }
        best
    }
}

/// R4a under `quirks` and `ids` with the Moon's held surface temperature, to its last frame: each fragment's contact
/// with the Earth, and the Earth's gain each frame (index = frame).
fn contacts(t: &Trace, quirks: Quirks, ids: IdSet) -> (BTreeMap<BodyId, Contact>, Vec<f64>) {
    let earth = t.starting().iter().position(|r| r.name == "Earth").expect("an Earth");
    let mut r = Replay::with_quirks(t, ids, quirks);
    r.surface = SurfaceSource::RecordedHeld;
    let earth = r.ids[earth];
    let (mut met, mut gain) = (BTreeMap::<BodyId, Contact>::new(), vec![0.0]);
    for f in 1..=t.last_frame() {
        r.run_to(f);
        let mut gained = 0.0;
        for e in &r.w.report().events {
            let ReportEvent::MassMoved { from, to, mass } = *e else { continue };
            if to != earth {
                continue;
            }
            gained += mass;
            let rock = r.w.body(from).is_some_and(|b| !b.density.is_gas());
            let c = met.entry(from).or_insert_with(|| Contact { rock, frames: Vec::new() });
            match c.frames.last_mut() {
                Some(last) if last.0 == f => last.1 += mass,
                _ => c.frames.push((f, mass)),
            }
        }
        gain.push(gained);
    }
    (met, gain)
}

#[test]
fn r4a_at_the_recorded_ids_meets_the_earth_as_us_does() {
    let t = Trace::load("R4a");
    let earth = t.starting().iter().position(|r| r.name == "Earth").expect("an Earth");
    let (met, gain) = contacts(&t, Quirks::universe_sandbox(), RECORDED_ID_SETS[0]);
    // The recording's gain each frame, from the Earth's row (recorded every frame).
    let mass = |f: i64| t.row(earth, f).expect("the Earth every frame").mass;
    let mut worst = (0.0, 0);
    for f in 1..=t.last_frame() {
        let us = mass(f) - mass(f - 1);
        // Below 1e15 kg (1e-10 of the Earth) is rounding in the recorded mass, or the port's one 1e9 kg sliver.
        let gap = rel(gain[f as usize], us);
        if us.abs().max(gain[f as usize]) > 1e15 && gap > worst.0 {
            worst = (gap, f);
        }
    }
    eprintln!("the Earth's gain a frame against the recording: the largest gap {:.2e} at frame {}", worst.0, worst.1);
    assert!(worst.0 < 0.01, "{worst:?}");
    // The recording's two rock fragments that hit (its 177 and 211, 1.929e20 and 1.344e20 kg), each swallowed whole in
    // one frame; every other contact is a gas cloud.
    let rocks: Vec<&Contact> = met.values().filter(|c| c.rock).collect();
    assert_eq!(rocks.len(), 2, "{rocks:?}");
    for (c, (frame, kg)) in rocks.iter().zip([(27, 1.929e20), (31, 1.344e20)]) {
        assert!(c.frames.len() == 1 && c.frames[0].0 == frame && rel(c.frames[0].1, kg) < 1e-3, "{c:?}");
    }
}

/// How often fragments stay in contact with the Earth for 3 frames or more, over 80 shedding streams (the Moon's id,
/// which seeds its stream, frag §5.0) under each set. Measured: a rock fragment hits the Earth in most runs, and in
/// 29 runs of 80 under US's set (35 of 170 rock hits) and 26 under the game's (28 of 145) one grazes it for 3 to 4
/// frames; expanded gas clouds overlap it for 3 frames or more in every run (about 410 a run), as in the recording.
#[test]
#[ignore = "160 runs of R4a; prints the counts (run with --release --nocapture)"]
fn r4a_contact_lengths_over_eighty_streams() {
    let t = Trace::load("R4a");
    for (name, quirks) in [("US", Quirks::universe_sandbox()), ("game", Quirks::game())] {
        let (mut runs, mut hits, mut grazes, mut gas) = (0, 0, 0, 0);
        for shift in 0..80 {
            let (met, _) = contacts(&t, quirks, IdSet { shift, cycles: 0, recorded: false });
            let rocks: Vec<usize> = met.values().filter(|c| c.rock).map(Contact::longest).collect();
            let long = rocks.iter().filter(|&&n| n >= 3).count();
            runs += (long > 0) as usize;
            hits += rocks.len();
            grazes += long;
            gas += met.values().filter(|c| !c.rock && c.longest() >= 3).count();
            eprintln!("{name} {shift}: rock contacts {:?}", rocks);
        }
        eprintln!("{name}: runs with a rock 3+ frames in contact {runs} of 80; rock hits {hits}, of them 3+ frames {grazes}; gas clouds 3+ frames {gas}");
    }
}
