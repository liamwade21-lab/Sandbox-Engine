//! The grid's public edges: the atlas resolution (SI §3.1), the grid switch, seeds, and the job list nobody takes.

use glam::DVec3;

use super::{grid_settings, planet, step};
use crate::usim::ids::KillReason;
use crate::usim::quirks::Quirks;
use crate::usim::surface::{determine_best_atlas_size, SurfaceSeed};
use crate::usim::world::UsWorld;

const MB: u64 = 1024 * 1024;

fn earth_world(resolution: i32) -> (UsWorld, crate::usim::BodyId) {
    let mut w = UsWorld::new(grid_settings(resolution), Quirks::universe_sandbox(), 60.0);
    let id = w.add_body(planet(5.97219e24, 6371010.0, DVec3::ZERO)).unwrap();
    (w, id)
}

#[test]
fn the_atlas_resolution_is_one_us_can_have() {
    // SI §3.1, the desktop row, in whole MB.
    let rule = [16384, 6052, 6051, 4001, 4000, 1537, 1536, 512, 0].map(|m| determine_best_atlas_size(m * MB));
    assert_eq!(rule, [2048, 2048, 1024, 1024, 512, 512, 256, 256, 256]);
    assert_eq!(determine_best_atlas_size(6052 * MB - 1), 1024, "6051.99 MB is 6051 MB");
    assert_eq!(determine_best_atlas_size(u64::MAX), 2048);
    // Every power of two from 16 to 2048 is taken (the game's GPU tests run a tiny atlas), and the world runs.
    for good in [16, 32, 64, 128, 256, 2048] {
        let (mut w, _) = earth_world(good);
        assert_eq!((w.settings().surface_resolution, w.surface_atlas().resolution), (good, good as u32), "{good}");
        w.set_surface_resolution(good).unwrap();
        step(&mut w, 60.0);
        step(&mut w, 60.0);
        assert!(!w.take_surface_frame().jobs.is_empty(), "{good}");
    }
    // Any other value is US's default, and the world runs (384 used to grow the reduction loop without end).
    for bad in [384, 0, 48, 8, -256, 4096, i32::MAX, i32::MIN] {
        let (mut w, _) = earth_world(bad);
        assert_eq!((w.settings().surface_resolution, w.surface_atlas().resolution), (2048, 2048), "{bad}");
        assert!(w.set_surface_resolution(bad).is_err(), "{bad}");
        step(&mut w, 60.0);
        step(&mut w, 60.0);
        assert!(!w.take_surface_frame().jobs.is_empty());
    }
    // Allowed until a body has a tile, then refused.
    let (mut w, id) = earth_world(2048);
    w.set_surface_resolution(256).unwrap();
    assert_eq!((w.settings().surface_resolution, w.surface_atlas().resolution), (256, 256));
    step(&mut w, 60.0);
    assert!(w.body(id).unwrap().surface.unwrap().atlas_index >= 0);
    assert!(w.set_surface_resolution(512).is_err());
    assert_eq!(w.surface_atlas().resolution, 256);
}

#[test]
fn the_grid_cannot_be_turned_off_once_a_body_has_a_surface() {
    let (mut w, id) = earth_world(256);
    w.set_surface_grid(false).unwrap();
    w.set_surface_grid(true).unwrap();
    step(&mut w, 60.0);
    assert!(w.body(id).unwrap().surface.is_some());
    assert!(w.set_surface_grid(false).is_err());
    assert!(w.settings().surface_grid);
    // Through `settings_mut`: put back at the next frame, and the grid goes on running.
    w.settings_mut().surface_grid = false;
    step(&mut w, 60.0);
    assert!(w.settings().surface_grid);
    assert!(!w.take_surface_frame().jobs.is_empty());
}

#[test]
fn a_world_holds_only_the_newest_frames_jobs() {
    let ((mut taken, _), (mut untaken, _)) = (earth_world(256), earth_world(256));
    let mut last = Vec::new();
    for _ in 0..30 {
        step(&mut taken, 60.0);
        last = taken.take_surface_frame().jobs;
        step(&mut untaken, 60.0);
    }
    assert!(!last.is_empty());
    assert_eq!(untaken.take_surface_frame().jobs, last);
}

#[test]
fn a_seed_is_refused_when_it_cannot_be_seeded_whole() {
    let (mut w, id) = earth_world(256);
    let tile = |heights: usize| SurfaceSeed { width: 256, height: 128, heights_m: vec![0.0; heights], base_m: -1.0, sea_level_m: Some(0.0) };
    assert!(w.seed_surface(id, tile(256 * 128)).is_err(), "still waiting to join: no tile");
    step(&mut w, 0.0);
    // Not the tile's size, and a size whose product overflows u32 (65536² wraps to 0): refused, no panic.
    assert!(w.seed_surface(id, SurfaceSeed { width: 128, height: 64, ..tile(128 * 64) }).is_err());
    assert!(w.seed_surface(id, SurfaceSeed { width: 65536, height: 65536, ..tile(0) }).is_err());
    assert!(w.seed_surface(id, tile(10)).is_err(), "heights do not fill the tile");
    let untouched = |w: &UsWorld| w.surface.saved_data.is_empty() && w.body(id).unwrap().surface_requests.pending_sea_level.is_none();
    assert!(untouched(&w));
    // The seeding frame has run: too late, and nothing half done (no saved tile, no sea-level request).
    step(&mut w, 0.0);
    assert!(w.seed_surface(id, tile(256 * 128)).is_err());
    assert!(untouched(&w));
    // A body being removed, and one that is gone.
    let (mut w, id) = earth_world(256);
    step(&mut w, 0.0);
    w.remove_body(id, KillReason::Deletion).unwrap();
    assert!(w.seed_surface(id, tile(256 * 128)).is_err(), "being removed");
    step(&mut w, 0.0);
    assert!(w.seed_surface(id, tile(256 * 128)).is_err(), "gone");
    // The right moment and size: accepted.
    let (mut w, id) = earth_world(256);
    step(&mut w, 0.0);
    w.seed_surface(id, tile(256 * 128)).unwrap();
}
