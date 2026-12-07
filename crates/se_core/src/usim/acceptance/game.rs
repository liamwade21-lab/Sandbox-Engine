//! The six golden collisions (R3a to R3f) under the game's set (`Quirks::game()`, P10) against the same replays under
//! US's (Verification 4). Every other test of the acceptance runs US's set; these show what the fixes change. The
//! spec's rule ("Bugs: kept and fixed"): run with the fixes on, a golden collision ends close to US's, the starting
//! bodies' final masses within 2 % and the fragment count within 10 %, unless a fix is aimed at exactly that.
//!
//! Measured (recorded surface, to each recording's last frame; births are impact fragments, `FragmentKind::Built`):
//!
//! | scene | births US / game | first body's final mass US / game (kg) | the second gone at |
//! |---|---|---|---|
//! | R3a | 1,161 / 1,111 (−4.3 %) | 5.973155e24 / 5.973173e24 | 68 / 68 |
//! | R3b | 1,592 / 1,465 (−8.0 %) | 6.019765e24 / 6.022316e24 | 88 / 87 |
//! | R3c | 1,440 / 1,103 (−23 %) | 6.211962e24 / 6.304654e24 (+1.5 %) | 122 / 121 |
//! | R3d | 1,334 / 1,309 (−1.9 %) | both Earths gone in both | 172 / 172 |
//! | R3e | 1,003 / 1,003 | 5.972275e24, the same to the bit | 60 / 60 |
//! | R3f | 1,658 / 1,658 | 1.901101e27, the same to 3e-13 | 78 / 78 |
//!
//! R3c is the one scene outside the 10 %: FR T2.1 alone moves it (US's set with T2.1 alone: 1,101 births, Earth
//! 6.305350e24 kg; every other switch alone leaves 1,438 to 1,441), and T2.1 is aimed at exactly that: with the shedding
//! budget kept, a frame whose budget is under one fragment no longer loses it, so the surface shedding (frag §5.4) gives
//! 35 shed births where US's set gives 15 (the recording 21), and what is shed is not there to break into impact
//! fragments; more of it falls on the Earth.

use super::compare::port_gone;
use super::scene::{Replay, SurfaceSource, ID_SETS};
use super::trace::{rel, Trace};
use crate::usim::quirks::Quirks;

/// What a run ends with: impact births (`FragmentKind::Built`) and shed births, each starting body's final mass
/// (`None`: gone), and the frame the second starting body was gone by.
#[derive(Debug)]
struct End {
    births: usize,
    shed: usize,
    masses: Vec<Option<f64>>,
    gone: Option<i64>,
}

/// `scene` replayed to its last frame under `quirks`, with the recorded surface temperature.
fn end(t: &Trace, quirks: Quirks) -> End {
    let mut r = Replay::with_quirks(t, ID_SETS[0], quirks);
    r.surface = SurfaceSource::Recorded;
    r.run_to(t.last_frame());
    assert!(r.w.bodies().all(|(_, b)| b.position.value.is_finite() && b.mass.value.is_finite()), "{}", t.scene);
    let last = r.results.last().expect("frames");
    End {
        births: r.results.iter().map(|f| f.births).sum(),
        shed: r.results.iter().map(|f| f.shed_births).sum(),
        masses: last.bodies.iter().map(|b| b.as_ref().map(|b| b.mass)).collect(),
        gone: port_gone(&r, 1),
    }
}

/// US's run and the game's of `scene`, printed; the second starting body goes in both, within a frame.
fn both(scene: &str) -> (End, End) {
    let t = Trace::load(scene);
    let (us, game) = (end(&t, Quirks::universe_sandbox()), end(&t, Quirks::game()));
    eprintln!("{scene}: US {us:?}\n{scene}: game {game:?}");
    let (a, b) = (us.gone.expect("gone under US's set"), game.gone.expect("gone under the game's set"));
    assert!((a - b).abs() <= 1, "{scene}: the second body gone at {a} and {b}");
    (us, game)
}

/// The spec's band on the starting bodies: each one's final mass within 2 %, or gone in both.
fn masses_within_band(scene: &str, us: &End, game: &End) {
    for (k, (a, b)) in us.masses.iter().zip(&game.masses).enumerate() {
        match (a, b) {
            (Some(a), Some(b)) => assert!(rel(*b, *a) < 0.02, "{scene}: body {k}'s final mass {b:e} against {a:e}"),
            (None, None) => {}
            _ => panic!("{scene}: body {k} survives in one set only: US {a:?}, game {b:?}"),
        }
    }
}

/// Both of the spec's bands: the masses, and the births within 10 %.
fn within_bands(scene: &str, us: &End, game: &End) {
    masses_within_band(scene, us, game);
    assert!(rel(game.births as f64, us.births as f64) < 0.10, "{scene}: births {} against {}", game.births, us.births);
}

#[test]
fn r3a_under_the_game_set_ends_close_to_us() {
    let (us, game) = both("R3a");
    within_bands("R3a", &us, &game);
}

#[test]
fn r3b_under_the_game_set_ends_close_to_us() {
    let (us, game) = both("R3b");
    within_bands("R3b", &us, &game);
}

#[test]
fn r3c_under_the_game_set_moves_only_by_t2_1() {
    let t = Trace::load("R3c");
    let (us, game) = both("R3c");
    masses_within_band("R3c", &us, &game);
    // The births are T2.1's: US's set with it alone ends as the game's set does (within 1 %), and sheds more.
    let t2_1 = end(&t, Quirks { t2_1_surface_fragmentation_by_ref: true, ..Quirks::universe_sandbox() });
    eprintln!("R3c: US with T2.1 alone {t2_1:?}");
    assert!(rel(game.births as f64, us.births as f64) > 0.10, "no longer outside the band: update the table");
    assert!(rel(t2_1.births as f64, game.births as f64) < 0.01, "T2.1 alone {} against the game's {}", t2_1.births, game.births);
    assert!(t2_1.shed > us.shed && game.shed > us.shed, "shed births: US {}, T2.1 {}, game {}", us.shed, t2_1.shed, game.shed);
}

#[test]
fn r3d_under_the_game_set_ends_close_to_us() {
    let (us, game) = both("R3d");
    within_bands("R3d", &us, &game);
}

#[test]
fn r3e_and_r3f_are_untouched_by_the_fixes() {
    // No fix acts on an asteroid into Earth (R3e) or Earth into Jupiter (R3f) before the last frame: the births are
    // the same and the first body's final mass the same to 1e-12.
    for scene in ["R3e", "R3f"] {
        let (us, game) = both(scene);
        within_bands(scene, &us, &game);
        assert_eq!(us.births, game.births, "{scene}");
        assert!(rel(us.masses[0].expect("survives"), game.masses[0].expect("survives")) < 1e-12, "{scene}");
    }
}
