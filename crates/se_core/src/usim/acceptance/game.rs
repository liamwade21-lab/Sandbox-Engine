//! The recorded Earth and Moon head-on scene R3b under the game's set (`Quirks::game()`, P10) against the same replay
//! under US's. Every other test of the acceptance runs US's set; this one only shows what the fixes change. The spec's
//! rule ("Bugs: kept and fixed"): run with the fixes on, a golden collision ends close to US's, the starting bodies'
//! final masses within 2 % and the fragment count within 10 %, unless a fix is aimed at exactly that.

use super::compare::port_gone;
use super::scene::{Replay, SurfaceSource, ID_SETS};
use super::trace::{rel, Trace};
use crate::usim::quirks::Quirks;

/// R3b replayed to its last frame under `quirks`, with the recorded surface temperature.
fn r3b(t: &Trace, quirks: Quirks) -> Replay<'_> {
    let mut r = Replay::with_quirks(t, ID_SETS[0], quirks);
    r.surface = SurfaceSource::Recorded;
    r.run_to(599);
    r
}

#[test]
fn r3b_under_the_game_set_ends_close_to_us() {
    let t = Trace::load("R3b");
    let runs = [("US", r3b(&t, Quirks::universe_sandbox())), ("game", r3b(&t, Quirks::game()))];
    let summary = |r: &Replay| {
        let births: usize = r.results.iter().map(|f| f.births).sum();
        let last = r.results.last().expect("frames");
        let alive = last.fragments.as_ref().map_or(0, |s| s.count);
        let masses: Vec<Option<f64>> = last.bodies.iter().map(|b| b.as_ref().map(|b| b.mass)).collect();
        (births, alive, masses, port_gone(r, 1))
    };
    for (name, r) in &runs {
        assert!(r.w.bodies().all(|(_, b)| b.position.value.is_finite() && b.mass.value.is_finite()), "{name}");
        let (births, alive, masses, gone) = summary(r);
        eprintln!("R3b, {name}'s set: births {births}, fragments alive at 599 {alive}, final masses {masses:?}, the Moon gone at {gone:?}");
    }
    let (us, game) = (summary(&runs[0].1), summary(&runs[1].1));
    assert!(us.3.is_some() && game.3.is_some(), "the Moon merges in both");
    let (us_earth, game_earth) = (us.2[0].expect("Earth survives in US's"), game.2[0].expect("Earth survives in the game's"));
    assert!(rel(game_earth, us_earth) < 0.02, "Earth's final mass: {game_earth:e} against {us_earth:e}");
    assert!(rel(game.0 as f64, us.0 as f64) < 0.10, "births: {} against {}", game.0, us.0);
}
