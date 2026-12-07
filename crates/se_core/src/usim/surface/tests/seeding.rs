//! A seeded tile reading back its own starting values: the port's switches P2 (the sea-level temperature's lapse) and
//! P3 (the seeded sea level kept), and the seed's cost.

use glam::{DVec3, Vec3};

use super::{grid_settings, planet, step};
use crate::usim::ids::BodyId;
use crate::usim::materials::WATER;
use crate::usim::quirks::Quirks;
use crate::usim::surface::readback::resolve_elevation;
use crate::usim::surface::{SeededSeaLevel, Surface, SurfaceMaterial, SurfaceSeed};
use crate::usim::world::UsWorld;

/// An Earth with an atmosphere (5e18 kg) whose 256 × 128 tile waits for its seed.
fn earth(quirks: Quirks, resolution: i32) -> (UsWorld, BodyId) {
    let mut w = UsWorld::new(grid_settings(resolution), quirks, 0.0);
    let mut b = planet(5.97219e24, 6371010.0, DVec3::ZERO);
    b.managed.as_mut().unwrap().surface_grid.elevation_to_radius_ratio = 0.003296185750514269f64 as f32;
    let id = w.add_body(b).unwrap();
    step(&mut w, 0.0);
    w.take_surface_frame();
    w.body_mut(id).unwrap().atmosphere.as_mut().unwrap().mass = 5e18;
    (w, id)
}

/// Half the rows land at 2000 m above the sea (0 m), the rest sea floor at −4000 m; datum −11000 m.
fn half_land(width: u32, height: u32) -> SurfaceSeed {
    let heights = (0..height).flat_map(|j| (0..width).map(move |_| if j % 2 == 0 { 2000.0 } else { -4000.0 })).collect();
    SurfaceSeed { width, height, heights_m: heights, base_m: -11000.0, sea_level_m: Some(0.0) }
}

/// What the first lapse-corrected temperature answer reads (`ReduceTemperatureSelectChannel`, `useLapse` 1, area
/// weights): the area mean of `max(x − lapse·max(y·ER − sea, 0), 0)` over the seeded texels.
fn first_answer(w: &UsWorld, id: BodyId, lapse: f64) -> f64 {
    let saved = &w.surface.saved_data[0];
    let [width, height] = saved.size;
    let s = w.body(id).unwrap().surface.unwrap();
    let texels = saved.texels();
    let (mut sum, mut area) = (0.0, 0.0);
    for j in 0..height {
        let d = std::f64::consts::PI / height as f64;
        let weight = ((j as f64 * d).cos() - ((j + 1) as f64 * d).cos()).abs();
        for t in &texels[(j * width) as usize..((j + 1) * width) as usize] {
            let h = (t[1] * s.elevation_range - s.sea_level).max(0.0) as f64;
            sum += weight * (t[0] as f64 - lapse * h).max(0.0);
            area += weight;
        }
    }
    sum / area
}

/// The lapse rate `SurfaceSharedDataSystem` gives the body (STF §5.1).
fn lapse(w: &mut UsWorld, id: BodyId) -> f64 {
    crate::usim::surface::shared::surface_shared_data_system(w);
    w.body(id).unwrap().surface.unwrap().lapse_rate as f64
}

#[test]
fn p2_seed_temperature_lapse_both_branches() {
    for fix in [false, true] {
        let (mut w, id) = earth(Quirks { p2_seed_temperature_lapse: fix, ..Quirks::universe_sandbox() }, 256);
        w.seed_surface(id, half_land(256, 128)).unwrap();
        let lapse = lapse(&mut w, id);
        assert!(lapse > 0.0, "{lapse}");
        let read = first_answer(&w, id, lapse);
        let t = 288.0;
        if fix {
            // P2 fix: the body reads back its own 288 K (the profile's own mean is t to 2e-3 K at 128 rows).
            assert!((read - t).abs() < 0.01, "{read}");
        } else {
            // US: colder by the land's mean lapse (half the area at 2000 m).
            let drop = lapse * 2000.0 * 0.5;
            assert!((read - (t - drop)).abs() < 0.05 * drop, "{read} against {}", t - drop);
        }
    }
}

#[test]
fn p3_seeded_sea_level_kept_both_branches() {
    for fix in [false, true] {
        let (mut w, id) = earth(Quirks { p3_seeded_sea_level_kept: fix, ..Quirks::universe_sandbox() }, 256);
        w.seed_surface(id, half_land(256, 128)).unwrap();
        let s = w.body(id).unwrap().surface.unwrap();
        assert_eq!(s.seeded_sea_level.is_some(), fix);
        assert!((s.sea_level - 11000.0).abs() < 1e-2, "{}", s.sea_level);
    }
    // The elevation answer (SI §5.9) on a tile whose curve puts 1.5 normalised units at 0.35 of ER.
    let (er, r) = (1000.0f32, 1000.0f64);
    let water = |units: f64| SurfaceMaterial {
        material_id: WATER,
        mass: units * r * r * er as f64 * 1000.0,
        fractions: Vec3::new(0.0, 1.0, 0.0),
        ..Default::default()
    };
    let resolved = [[0.8, 0.2, 0.5, 10.0]];
    let tile = |seeded| {
        let mut s = Surface { atlas_index: 0, elevation_range: er, seeded_sea_level: seeded, ..Surface::granted() };
        s.sea_level_volume_curve = glam::Vec4::new(1.0, 2.0, 4.0, 6.0);
        s
    };
    // US (off): the curve's level replaces the seeded 520 m at once.
    let mut s = tile(None);
    s.sea_level = 520.0;
    resolve_elevation(&mut s, r, &[water(1.5)], &resolved, &[]);
    assert!((s.sea_level - 350.0).abs() < 1e-2, "{}", s.sea_level);
    // P3 fix: kept while no water is tracked, then while the first volume holds; the curve once it changes.
    let mut s = tile(Some(SeededSeaLevel { level: 520.0, volume: 0.0 }));
    resolve_elevation(&mut s, r, &[], &resolved, &[]);
    assert_eq!(s.sea_level, 520.0);
    resolve_elevation(&mut s, r, &[water(1.5)], &resolved, &[]);
    assert_eq!(s.sea_level, 520.0);
    assert!(s.seeded_sea_level.unwrap().volume > 0.0);
    resolve_elevation(&mut s, r, &[water(1.5)], &resolved, &[]);
    assert_eq!(s.sea_level, 520.0);
    resolve_elevation(&mut s, r, &[water(1.6)], &resolved, &[]);
    assert!(s.seeded_sea_level.is_none());
    assert!((s.sea_level - 360.0).abs() < 1e-1, "{}", s.sea_level);
}

#[test]
#[ignore = "a timing: run in release (`cargo test -p se_core --release seed_cost -- --ignored --nocapture`)"]
fn seed_cost_at_2048() {
    // The game seeds a 2048 × 1024 tile on its main thread: the check and the hand-over only (the texels are made at
    // the seeding frame, straight into the upload).
    let (mut w, id) = earth(Quirks::universe_sandbox(), 2048);
    let seed = half_land(2048, 1024);
    let start = std::time::Instant::now();
    w.seed_surface(id, seed).unwrap();
    let seeded = start.elapsed();
    let start = std::time::Instant::now();
    let texels = w.surface.saved_data[0].texels();
    let made = start.elapsed();
    eprintln!("seed_surface {seeded:?}; the texels at the seeding frame {made:?} ({} texels)", texels.len());
    // 0.79 ms alone on the user's machine (2026-12-06); the bound leaves room for a busy test run.
    assert!(seeded.as_secs_f64() < 5e-3, "{seeded:?}");
}
