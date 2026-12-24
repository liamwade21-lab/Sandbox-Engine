use super::*;

fn climate() -> Climate {
    Climate {
        seed: 454,
        radius: 6_378_137.0,
        mean: 289.0,
        ocean: true,
        moist: true,
        solvent: None,
        icy: false,
        mapped: true,
        polar_frost: false,
        locked: false,
        sun: Vec3::X,
        cap: 0.99,
        snow_m: f32::INFINITY,
        pole: 0.9375,
        spacing: 0.26,
        gravity: 9.81,
    }
}

#[test]
fn mapped_ice_is_not_the_same_thing_as_white_sand_or_a_cloud_deck() {
    let c = climate();
    assert!(c.cover(Vec3::Y, 1932.0, 0.02, Vec2::X) > 0.99);
    assert_eq!(c.cover(Vec3::X, 100.0, 0.0, Vec2::X), 0.0);
    assert_eq!(c.cover(Vec3::Y, -0.01, 0.0, Vec2::X), 0.0);
    assert_eq!(c.cover(Vec3::Y, 400.0, 0.0, Vec2::ONE), 0.0);
    assert_eq!(c.cover(Vec3::Y, 400.0, 0.6, Vec2::X), 0.0);
    assert!(c.cover(Vec3::X, 6500.0, 0.03, Vec2::ZERO) > 0.95);
    let barren = Climate { mean: 214.0, ocean: false, moist: false, ..c };
    assert_eq!(barren.cover(Vec3::Y, 350.0, 0.05, Vec2::ZERO), 0.0);
    assert_eq!(barren.cover(Vec3::Y, 350.0, 0.05, Vec2::X), 1.0);
    let dry_cap = Climate { polar_frost: true, ..barren };
    assert!(dry_cap.cover(Vec3::Y, -3000.0, 0.01, Vec2::ZERO) > 0.99);
    assert_eq!(dry_cap.cover(Vec3::X, 1300.0, 0.01, Vec2::ZERO), 0.0);
}

#[test]
fn procedural_caps_peaks_icy_moons_and_locked_nightsides() {
    let c = Climate { mapped: false, snow_m: 1840.0, ..climate() };
    assert!(c.cover(Vec3::X, 1960.0, 0.01, Vec2::ZERO) > 0.95);
    assert_eq!(c.cover(Vec3::X, 1500.0, 0.01, Vec2::ZERO), 0.0);
    let locked = Climate { locked: true, ..c };
    assert!(locked.cover(Vec3::NEG_X, 50.0, 0.0, Vec2::ZERO) > 0.9);
    assert_eq!(locked.cover(Vec3::X, 50.0, 0.0, Vec2::ZERO), 0.0);
    let icy = Climate { icy: true, mean: 103.0, moist: false, ocean: false, ..c };
    assert!(icy.cover(Vec3::X, -343.0, 0.0, Vec2::ZERO) > 0.6);
}

#[test]
fn deposited_height_is_in_the_collision_grid_and_tapers_off_hot_ground() {
    let key = TileKey { face: CubeFace::PosY, level: 20, col: 524288, row: 524288 };
    let c = climate();
    let mut heights = vec![810.0; COUNT];
    let mut pos: Vec<_> = node_vertices(key, c.radius, &heights).iter().map(|v| [v[0], v[1], v[2]]).collect();
    let mut normals = vec![Vec3::Y.to_array(); COUNT];
    let original = pos[COUNT / 2];
    let center = key.center_dir();
    let map = Maps { corners: [Vec2::X; 4] };
    let snow = c.settle(key, &map, &mut pos, &mut normals, &mut heights, |_, _, dir| if dir.x < 0.5 * center.x { 0.95 } else { 0.0 }).unwrap();
    assert_eq!(heights[0], 810.0);
    assert_eq!(snow[0], 0.0);
    let depth = heights[COUNT / 2] - 810.0;
    assert!((0.08..0.30).contains(&depth));
    assert!((pos[COUNT / 2][1] - original[1] - depth).abs() < 0.001);
    assert!(normals.iter().all(|v| v[1] > 0.6));
}

#[test]
fn coarse_ground_keeps_the_same_cover_without_retaining_a_walking_grid() {
    let fine = climate();
    let coarse = Climate { spacing: 22.0, ..fine };
    let amount = |c: Climate| c.cover(Vec3::Y, 810.0, 0.1, Vec2::ZERO);
    assert_eq!(amount(coarse), amount(fine));
    assert_eq!(coarse.depth(DVec3::Y, amount(coarse)), 0.0);
    let mut cover = vec![0.0; COUNT];
    cover[SIDE] = 0.5;
    cover[SIDE * GRID] = 1.0;
    cover[COUNT - 1] = 0.25;
    let near = Grid::new(cover.clone(), 8.0);
    let far = Grid::new(cover, 1000.0);
    assert!(near.samples.is_some() && far.samples.is_none());
    assert_eq!(near.corners, far.corners);
    assert_eq!(near.corners.to_le_bytes(), [0, 128, 255, 64]);
}

#[test]
fn solid_water_and_a_different_liquid_are_independent_reservoirs() {
    use se_core::{climate::{Completion, H2O}, liquid::Liquid};
    let mut t = super::super::tests::test_terrain(6_371_000.0);
    t.has_ocean = true;
    t.liquid = Some(Liquid { water: 0.0, freeze_k: 197.69, ..Liquid::default() });
    let mut c = Completion::default();
    c.volatiles.liquid[H2O] = 1.0;
    assert_eq!(ice_column(None, t.radius), 0.0);
    assert_eq!(ice_column(Some(&c), t.radius), 0.0);
    assert!(t.solvent_frost() && t.snow_matches_precipitation());
    c.volatiles.ice[H2O] = 0.01;
    t.water_ice_kg_m2 = ice_column(Some(&c), t.radius);
    assert!((t.water_ice_kg_m2 - 101.95).abs() < 0.1);
    assert_eq!(ice_column(Some(&c), t.radius * 2.0), t.water_ice_kg_m2 * 0.25);
    assert!(!t.solvent_frost() && !t.snow_matches_precipitation());
    t.water_ice_kg_m2 = 0.0;
    t.ice_rich = true;
    assert!(!t.solvent_frost());
    t.ice_rich = false;
    t.liquid = Some(Liquid::default());
    assert!(!t.solvent_frost() && t.snow_matches_precipitation());
}

#[test]
fn dry_solvent_frost_obeys_its_own_freezing_point_on_the_grid_and_in_orbit() {
    let frost = Vec3::new(197.69, 0.25, 0.003);
    let c = Climate { solvent: Some(frost), mean: 236.07, mapped: false, moist: false, ..climate() };
    let m = c.material();
    assert_ne!(m.x as u32 & 128, 0);
    assert_eq!(Vec3::new(m.y, m.z, m.w), frost);
    // Even over a bright material, high latitude alone cannot create water snow.
    assert_eq!(c.cover(Vec3::Y, 400.0, 0.02, Vec2::X), 0.0);
    let colder = Climate { mean: 202.0, ..c };
    assert_eq!(colder.cover(Vec3::X, 400.0, 0.02, Vec2::ZERO), 0.0);
    assert_eq!(colder.cover(Vec3::Y, 400.0, 0.02, Vec2::ZERO), 1.0);
    assert_eq!(colder.cover(Vec3::Y, -0.8, 0.02, Vec2::ZERO), 0.0);
    assert_eq!(colder.cover(Vec3::X, 4900.0, 0.02, Vec2::ZERO), 1.0);
    let no_precip = Climate { solvent: Some(Vec3::ZERO), ..colder };
    assert_eq!(no_precip.cover(Vec3::Y, 400.0, 0.02, Vec2::X), 0.0);
}

#[test]
fn distant_snow_outlives_the_interactive_grid_on_a_cold_generated_world() {
    let c = Climate { radius: 4_282_000.0, mapped: false, mean: 206.3, ..climate() };
    let key = |level| TileKey { face: CubeFace::PosX, level, col: 0, row: 0 };
    let near = c.for_tile(key(18)).unwrap();
    assert!(c.for_tile(key(10)).is_none());
    assert!(c.for_tile(key(0)).is_none());
    assert_eq!(near.material(), c.material());
    let m = c.material();
    assert!(m.is_finite() && m.x as u32 & 2 != 0);
    assert_eq!(m.w, 1.0);
    assert_eq!(near.cover(Vec3::X, 3550.0, 0.02, Vec2::ZERO), 1.0);
    assert_eq!(near.cover(Vec3::X, -10.0, 0.02, Vec2::ZERO), 0.0);
    let ground = crate::shader_text::shader("planet.wesl");
    assert!(ground.contains("settled_snow(climate,"));
    assert!(ground.contains(&format!("planet.soil_tile.z >= {:.1}", GRID_SPACING_M * SIDE as f32)));
    assert!(!ground.contains("powder_fade"));
}

#[test]
fn mapped_lowlands_thaw_while_high_ground_and_permanent_ice_keep_snow() {
    let earth = Climate { mean: 281.6, ..climate() };
    let at = |lat: f32| Vec3::new(lat.to_radians().cos(), lat.to_radians().sin(), 0.0);
    assert_eq!(earth.cover(at(53.0), 150.0, 0.02, Vec2::ZERO), 0.0);
    assert_eq!(earth.cover(at(53.0), 150.0, 0.02, Vec2::X), 1.0);
    assert_eq!(earth.cover(at(53.0), 3000.0, 0.02, Vec2::ZERO), 1.0);
    assert_eq!(earth.cover(at(68.4), 535.0, 0.02, Vec2::ZERO), 1.0);
    let frozen = Climate { mean: 231.0, ..earth };
    assert_eq!(frozen.cover(at(53.0), 150.0, 0.02, Vec2::ZERO), 1.0);
}

#[test]
fn distant_material_distinguishes_mapped_caps_ice_and_synchronous_nights() {
    let mapped = climate().material();
    assert_eq!(mapped.w, 0.0);
    assert_eq!(mapped.y, climate().cap);
    assert!(mapped.z.is_finite() && mapped.z > 1.0e6);
    let locked = Climate { locked: true, snow_m: 2500.0, mapped: false, ..climate() }.material();
    assert_ne!(locked.x as u32 & 16, 0);
    assert_eq!(locked.z, 2500.0);
    let dry = Climate { moist: false, ocean: false, polar_frost: true, ..climate() };
    assert_eq!(dry.material().x as u32 & (2 | 4 | 8 | 32), 8);
    let icy = Climate { icy: true, polar_frost: false, ..dry };
    assert_eq!(icy.material().x as u32 & (2 | 4 | 8 | 32), 4);
}

#[test]
fn snow_vertices_have_a_distinct_tag_and_both_shader_channels() {
    let v = vertex_data(0.91, 0.7);
    assert_eq!(v, [0.91, 0.7, 2.0]);
    let shader = crate::shader_text::shader("planet.wesl");
    for s in ["v.body_dir.z > 1.5", "powder = v.body_dir.xy", "dir = normalize(v.position - planet.planet.xyz)", "snow_surface(", "in.up.w"] {
        assert!(shader.contains(s), "missing {s}");
    }
}
