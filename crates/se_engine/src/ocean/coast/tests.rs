use super::*;

const RADIUS: f64 = 6_371_000.;

fn state(gravity: f32) -> State {
    State::new(Default::default(), gravity, Basis::new(DVec3::Z * RADIUS), 0.)
}

fn xy(dir: DVec3) -> Vec2 {
    Vec2::new((RADIUS * dir.x / dir.z) as f32, (RADIUS * dir.y / dir.z) as f32)
}

fn slope(dir: DVec3) -> Option<f32> {
    Some(xy(dir).x * 0.105)
}

#[test]
fn rest_over_an_irregular_wet_dry_bottom_and_pause() {
    let sea = state(9.81);
    let mut coast = Coast::default();
    let bed = |dir| {
        let p = xy(dir);
        Some(p.x * 0.09 + 0.25 * (p.y * 0.32).sin() + 0.13 * (p.x * 0.4).cos())
    };
    for _ in 0..120 { coast.advance(&sea, 1. / 60., 0, bed); }
    let grid = coast.grid.as_ref().unwrap();
    for c in &grid.cells {
        assert!(c.h >= 0. && c.h.is_finite());
        assert!((c.h - (-c.bed).max(0.)).abs() < 1e-5);
        assert!(c.q.length() < 1e-5);
    }
    let saved = coast.texels().to_vec();
    coast.advance(&sea, 0., 0, bed);
    assert_eq!(saved, coast.texels());
    coast.advance(&sea, -1., 0, bed);
    assert!(coast.texels().is_empty());
}

#[test]
fn canyon_turns_the_current_along_the_bank_without_pumping_a_wall() {
    // Gravity and current from a 99.5 K hydrocarbon canyon. Without
    // the projection, pumping the mean current into this slope set
    // up a 2.32 m wall even with zero wind waves.
    let mut sea = state(1.401);
    let mut coast = Coast::default();
    let bed = |dir| Some((xy(dir).x - 23.) * 1.4);
    for i in 0..720 {
        if i == 330 {
            sea.basis = Basis::new((sea.basis.origin + DVec3::Y * 4.).normalize() * RADIUS);
        }
        sea.current = DVec3::new(if i < 450 { 0.664 } else { -0.664 }, 0.42, 0.);
        coast.advance(&sea, 1. / 60., 0, bed);
        let grid = coast.grid.as_ref().unwrap();
        for j in 64..75 {
            let a = grid.surface[SIDE * 48 + j];
            assert!((a.x * a.w).abs() < 0.21, "setup {} at step {i}", a.x * a.w);
        }
        if i == 300 || i == 719 {
            let v = grid.motion[SIDE * 48 + 67];
            assert!((v.y - 0.42).abs() < 0.07, "lost the channel current {v:?}");
        }
    }
}

#[test]
fn narrow_strait_does_not_accelerate_the_mean_into_a_supercritical_jet() {
    let g = 1.7;
    let mut grid = Grid::new(Basis::new(DVec3::Z * RADIUS), 0., 0, &|_| Some(-3.));
    for (i, c) in grid.cells.iter_mut().enumerate() {
        c.bed = if i % SIDE != 44 { -6. } else if i / SIDE == 45 { -0.20 } else { 1. };
        c.connected = c.bed < 0.;
    }
    for i in 0..190 {
        grid.projection.update(&grid.cells, Vec2::X * 2.4, g, i == 0);
    }
    let flux = &grid.projection.target;
    assert_eq!(flux[42 * SIDE + 43].x, 0.);
    let throat = flux[45 * SIDE + 43].x;
    assert!(throat > 0. && throat / 0.20 < 0.5 * (0.20 * g).sqrt());
    assert!(flux.iter().all(|q| q.is_finite()));
}

#[test]
fn deep_water_bad_data_and_full_ice_disable_the_window() {
    let mut sea = state(1.35);
    let mut coast = Coast::default();
    for z in [None, Some(f32::NAN), Some(-200.), Some(12.)] {
        coast.advance(&sea, 0.016, 0, |_| z);
        assert!(coast.texels().is_empty());
        assert_eq!(coast.sample(Vec2::ZERO), Vec4::ZERO);
    }
    coast.advance(&sea, 0.016, 0, slope);
    assert_eq!(coast.texels().len(), COUNT);
    for _ in 0..96 { coast.advance(&sea, 0.016, 0, |_| None); }
    assert!(coast.texels().is_empty());
    coast.advance(&sea, 0.016, 0, slope);
    sea.liquid.ice = 1.;
    coast.advance(&sea, 0.016, 0, slope);
    assert_eq!(coast.transform(), Vec4::ZERO);
    assert!(coast.texels().is_empty());
}

fn swell(sea: &mut State, seconds: f32) {
    let k = std::f32::consts::TAU / 42.;
    let omega = (sea.gravity * k * (5. * k).tanh()).sqrt();
    sea.waves.train[0] = Vec4::new(k, 0., -omega * seconds, 0.61);
    sea.waves.hs = 1.6;
    sea.waves.peak = 42.;
}

#[test]
fn incident_train_runs_up_drains_and_leaves_foam_and_wet_sand() {
    let mut sea = state(9.81);
    let mut coast = Coast::default();
    let mut uprush = 0_f32;
    let mut drawdown = 0_f32;
    let mut crest = 0_f32;
    let mut foam = 0_f32;
    let mut damp = false;
    let p = Vec2::new(1.5, 0.5);
    for frame in 0..1370 {
        swell(&mut sea, frame as f32 / 40.);
        // A finite wave packet followed by a lull. Test wetness after backwash
        // rather than assuming every trough must expose the same bit of beach.
        let envelope = 1. - smooth(820., 940., frame as f32);
        sea.waves.train[0].w *= envelope;
        sea.waves.hs *= envelope;
        coast.advance(&sea, 1. / 40., 0, slope);
        let mut f = Field::default();
        coast.apply(p, 0., &mut f);
        let sample = coast.sample(p);
        if frame < 80 { continue; }
        uprush = uprush.max(f.flow.x);
        drawdown = drawdown.min(f.flow.x);
        crest = crest.max(f.height);
        foam = foam.max(f.foam);
        for x in [1.5, 2.5, 3.5, 4.5, 5.5] {
            let beach = coast.sample(Vec2::new(x, 0.5));
            damp |= beach.z > 0.6 && beach.x < 0.105 * x;
        }
        assert!((sample.x - f.height).abs() < 1e-5);
        assert!((sample.y - f.foam).abs() < 1e-5);
    }
    assert!(crest > 0.21 && uprush > 0.1 && drawdown < -0.1, "{crest} {uprush} {drawdown}");
    assert!(foam > 0.08 && damp, "foam {foam}, damp {damp}");
}

#[test]
fn isolated_pool_conserves_volume_and_a_sill_blocks_an_adjacent_pool() {
    let sea = state(9.81);
    let waves = incident::Waves::new(&sea.waves, Vec2::ZERO, Vec2::X);
    let mut g = Grid::new(sea.basis, 0., 0, &|_| Some(2.));
    for y in 20..76 {
        for x in 20..76 {
            if x == 48 { continue; }
            let h = if x < 32 { 1.9 } else { 1. };
            g.cells[y * SIDE + x] = Cell { ground: -1., bed: -1., h, ..Cell::default() };
        }
    }
    let volume = |g: &Grid| g.cells.iter().map(|c| f64::from(c.h)).sum::<f64>();
    let start = volume(&g);
    let mut reached = false;
    for _ in 0..230 {
        g.solve(&sea, Vec2::ZERO, &waves, 1. / 40.);
        reached |= g.cells[47 * SIDE + 46].h > 1.1;
        assert!(g.cells.iter().all(|c| c.h.is_finite() && c.h >= 0.));
    }
    assert!(reached);
    assert!((volume(&g) - start).abs() < 0.01);
    for y in 20..76 {
        for x in 49..76 {
            let c = g.cells[y * SIDE + x];
            assert_eq!((c.h, c.q), (1., Vec2::ZERO));
        }
    }
}

#[test]
fn moving_window_preserves_world_texels_and_teleports_discard_them() {
    let mut sea = state(9.81);
    let mut coast = Coast::default();
    coast.advance(&sea, 0.025, 0, slope);
    let g = coast.grid.as_mut().unwrap();
    for (i, texel) in g.surface.iter_mut().enumerate() {
        *texel = Vec4::new((i % SIDE) as f32, (i / SIDE) as f32, 0.25, 1.);
    }
    let original = coast.sample(Vec2::new(4., -4.));
    sea.basis = Basis::new((sea.basis.origin + DVec3::new(4., -4., 0.)).normalize() * RADIUS);
    coast.advance(&sea, 0., 0, slope);
    assert!(coast.sample(Vec2::ZERO).distance(original) < 0.0001);
    assert_eq!(coast.sample(Vec2::splat(90.)), Vec4::ZERO);
    sea.basis = Basis::new(DVec3::Y * RADIUS);
    coast.advance(&sea, 0.025, 0, slope);
    assert!(coast.texels().is_empty());
    assert_eq!(coast.transform(), Vec4::ZERO);
}

#[test]
fn storm_forcing_and_missing_terrain_remain_finite_at_gravity_extremes() {
    for gravity in [0.04, 1.35, 9.81, 500.] {
        let mut sea = state(gravity);
        let mut coast = Coast::default();
        let bed = |dir| if xy(dir).y.abs() < 1. { None } else { slope(dir) };
        for i in 0..85 {
            sea.waves.update(&sea.basis, i as f64 / 30., sea.liquid, gravity, sea.basis.east * 53., 1.);
            coast.advance(&sea, 1. / 30., 0, bed);
        }
        let g = coast.grid.as_deref().unwrap();
        assert!(g.cells.iter().all(|c| c.q.is_finite() && (0.0..20.0).contains(&c.h)));
        assert!(g.surface.iter().all(|s| s.is_finite() && (0.0..=1.0).contains(&s.y)));
        assert!(g.motion.iter().all(|v| v.is_finite()));
        assert!(g.cells.iter().any(|c| c.ground == BLOCKED));
        assert!(g.cells.iter().all(|c| c.ground != BLOCKED || c.h == 0.));
    }
}

#[test]
fn tide_floods_new_cells_then_exposes_damp_sand() {
    let sea = state(9.81);
    let mut grid = Grid::new(sea.basis, 0., 0, &slope);
    let waves = incident::Waves::new(&sea.waves, Vec2::ZERO, Vec2::X);
    let beach = 48 * SIDE + 49;
    assert_eq!(grid.cells[beach].h, 0.);
    // A smooth rising tide, a high stand, then a retreat below datum.
    for i in 0..480 {
        let level = 0.5 * smooth(0., 200., i as f32);
        grid.refresh(&slope, level);
        grid.solve(&sea, Vec2::ZERO, &waves, 0.025);
    }
    assert!(grid.cells[beach].h > 0.18);
    assert!(grid.cells[beach].wet > 0.95);
    for i in 0..300 {
        let level = 0.5 - 0.8 * smooth(0., 240., i as f32);
        grid.refresh(&slope, level);
        grid.solve(&sea, Vec2::ZERO, &waves, 0.025);
    }
    assert!(grid.cells[beach].h < 0.002);
    assert!((0.65..0.99).contains(&grid.surface[beach].z));
}

#[test]
fn deep_inland_pond_has_no_spectral_source_behind_a_barrier() {
    let mut sea = state(9.81);
    let mut coast = Coast::default();
    let bed = |dir| {
        let p = xy(dir);
        Some(if p.x < -18. || p.length() < 9. { -5.7 } else { 5. })
    };
    for i in 0..125 {
        swell(&mut sea, i as f32 * 0.025);
        coast.advance(&sea, 0.025, 0, bed);
    }
    let g = coast.grid.as_deref().unwrap();
    let pond = g.cells[48 * SIDE + 48];
    let open = g.cells[48 * SIDE + 10];
    assert!(open.connected && open.q.length() > 0.01);
    assert!(!pond.connected);
    assert_eq!((pond.h, pond.q), (5.7, Vec2::ZERO));
}

#[test]
fn surface_foam_changes_with_bubble_speed_and_basin_depth() {
    let mut sea = state(9.81);
    sea.liquid.depth_m = 57.;
    sea.liquid.salinity = 0.;
    sea.waves.hs = 0.8;
    let fresh = sea.foam_seconds();
    assert!((0.18..0.33).contains(&sea.bubble_speed()));
    sea.liquid.salinity = 0.035;
    let sea_time = sea.foam_seconds();
    assert!(sea_time > fresh && (2.0..4.0).contains(&sea_time));
    sea.gravity = 1.4;
    let slow = sea.foam_seconds();
    assert!(slow > sea_time);
    sea.liquid.depth_m = 0.22;
    assert!(sea.foam_seconds() < slow);
    sea.liquid.ice = 1.;
    assert!(sea.foam_seconds() < 1.);
}

#[test]
fn smooth_breaker_preserves_a_cell_of_foam_without_overshoot() {
    let mut pixels = vec![Vec4::ZERO; COUNT];
    let k = SIDE / 2 * (SIDE + 1);
    pixels[k] = Vec4::ONE;
    for sub in 0..29 {
        let x = sub as f32 / 29.;
        let y = 1. - x;
        let mut sum = 0.;
        for j in 0..4 {
            for i in 0..4 {
                let q = reconstruct(&pixels, k + j * SIDE + i - 2 * SIDE - 2, x, y);
                assert!(q.min_element() >= -1e-6 && q.max_element() <= 1.000001);
                sum += q.x;
            }
        }
        assert!((sum - 1.).abs() < 2e-6, "{sub} {sum}");
    }
    let q = reconstruct(&pixels, k, 0., 0.);
    assert!((q.x - 4. / 9.).abs() < 1e-6);
    let l = reconstruct(&pixels, k - 1, 0.999, 0.);
    let r = reconstruct(&pixels, k, 0.001, 0.);
    assert!((q.x * 2. - l.x - r.x).abs() < 2e-6);
    pixels[0] = Vec4::ONE;
    assert_eq!(reconstruct(&pixels, 0, 0.5, 0.25), Vec4::splat(0.375));
}

#[test]
fn a_breaker_keeps_its_foam_through_the_moving_coast_window() {
    let mut sea = state(9.81);
    let mut coast = Coast::default();
    for _ in 0..55 { coast.advance(&sea, 0.025, 0, slope); }
    let incoming = 0.82;
    // Follow one world point while the observer moves along the beach.
    // The incident foam should not acquire the square outline of the grid.
    let start = sea.basis;
    let point = start.origin - start.east * 12. + start.north * 52.;
    let mut overlap = [false; 3];
    for i in 0..=13 {
        let eye = start.origin + start.north * (4. * i as f64);
        sea.basis = Basis::new(eye.normalize() * RADIUS);
        coast.advance(&sea, 0.025, 0, slope);
        let p = sea.basis.project(point - sea.basis.origin).as_vec2();
        let weight = coast.sample(p).w;
        overlap[if weight == 0. { 0 } else if weight < 0.999 { 1 } else { 2 }] = true;
        let mut f = Field { foam: incoming, ..Field::default() };
        coast.apply(p, 0., &mut f);
        assert!((f.foam - incoming).abs() < 1e-5, "step {i} weight {weight} foam {}", f.foam);
    }
    assert_eq!(overlap, [true; 3]);
}

#[test]
fn only_connected_water_carries_breakers_in_the_uploaded_grid() {
    let sea = state(9.81);
    let mut coast = Coast::default();
    let bed = |dir| {
        let p = xy(dir);
        // Open sea, low dry wall, an isolated pool and the higher bank.
        Some(if p.x < -18. || p.length() < 8. { -1.2 } else if p.x < 0. { 2. } else { 3. })
    };
    for _ in 0..50 { coast.advance(&sea, 0.025, 0, bed); }
    let mut packed = vec![Vec4::ZERO; COUNT];
    coast.write_motion(bytemuck::cast_slice_mut(&mut packed));
    for (x, connected) in [(-23.5, 1.), (-13.5, 0.), (0.5, 0.), (13.5, 0.)] {
        let p = Vec2::new(x, 0.5);
        let i = 48 * SIDE + (x + MID) as usize;
        assert_eq!(packed[i].z, connected, "wrong GPU connection at {x}");
        let mut f = Field { foam: 1., ..Field::default() };
        coast.apply(p, 0., &mut f);
        let weight = coast.sample(p).w;
        if x == 13.5 {
            // The solver fades between 2.5 and 5 metres of relief. At
            // +3 m only the unmodified, nonlocal fraction can remain.
            assert!(weight > 0. && weight < 1.);
            assert!((f.foam - (1. - weight)).abs() < 1e-5);
        } else {
            assert_eq!(weight, 1.);
            assert!((f.foam - connected).abs() < 1e-5, "{x}: {f:?}");
        }
    }
}

#[test]
fn rotated_texel_interpolation_matches_the_gpu_contract() {
    let mut sea = state(9.81);
    let mut coast = Coast::default();
    coast.advance(&sea, 0.025, 0, slope);
    let g = coast.grid.as_mut().unwrap();
    for (i, pixel) in g.surface.iter_mut().enumerate() {
        // Linear ramp with binary16-exact texel values.
        let z = ((i % SIDE) + 2 * (i / SIDE)) as f32 / 256.;
        *pixel = Vec4::new(z, 0.5, 0.25, 0.75);
        // No offshore input. Exercise a pure local coverage blend.
        g.cells[i].connected = false;
        g.motion[i] = Vec4::new(1.5, -0.5, 0.25, 0.625);
    }
    sea.basis.east = DVec3::Y;
    sea.basis.north = -DVec3::X;
    coast.advance(&sea, 0., 0, slope);
    let xy = Vec2::new(0.25, 0.75);
    let t = coast.transform();
    let u = t.x + t.z * xy.x - t.w * xy.y;
    let v = t.y + t.w * xy.x + t.z * xy.y;
    let expected = ((u * SIDE as f32 - 0.5) + 2. * (v * SIDE as f32 - 0.5)) / 256.;
    let mut f = Field { height: 0.25, foam: 1., ..Field::default() };
    coast.apply(xy, 0., &mut f);
    assert!((f.height - (0.25 * 0.25 + 0.75 * expected)).abs() < 0.00001);
    assert!(f.slope.distance(Vec2::new(2., -1.) * (0.75 / 256.)) < 0.00001);
    assert_eq!(f.foam, 0.625);
    let m = coast.motion()[0];
    let carried = Vec2::new(t.z * m.x + t.w * m.y, t.z * m.y - t.w * m.x) * SIDE as f32;
    assert!(carried.distance(Vec2::new(-0.5, -1.5)) < 1e-6);
    assert!(f.flow.distance(carried * 0.75) < 1e-6);
    assert!((f.rise - 0.1875).abs() < 1e-6);
    assert_eq!(coast.sample(xy).z, 0.25);
}

#[test]
fn rotated_breaker_normal_is_independent_of_compass_heading() {
    let mut sea = state(9.81);
    let mut coast = Coast::default();
    coast.advance(&sea, 0.025, 0, slope);
    let g = coast.grid.as_mut().unwrap();
    for (i, pixel) in g.surface.iter_mut().enumerate() {
        let (x, y) = ((i % SIDE) as f32, (i / SIDE) as f32);
        *pixel = Vec4::new((1.8 * x - 1.2 * y).sin() * 0.4, 0., 0., 1.);
    }
    let at = Vec2::new(0.27, -1.69);
    let centred = |u: Vec2| (coast.sample(at + u).x - coast.sample(at - u).x) * 0.5;
    let expected = Vec2::new(centred(Vec2::X), centred(Vec2::Y));
    for step in 0..37 {
        let (s, c) = (step as f64 * 0.17).sin_cos();
        sea.basis.east = DVec3::new(c, s, 0.);
        sea.basis.north = DVec3::new(-s, c, 0.);
        coast.advance(&sea, 0., 0, slope);
        let rotate = |p: Vec2| Vec2::new(c as f32, -s as f32).rotate(p);
        let mut f = Field::default();
        coast.apply(rotate(at), 0., &mut f);
        assert!(f.slope.distance(rotate(expected)) < 0.00001, "{step} {:?}", f.slope);
    }
}

#[test]
fn return_shear_has_opposite_signs_and_preserves_column_transport() {
    let flux = Vec3::new(0.46, -0.11, 2.);
    let surface = solver::shear(flux, 0., 9.81);
    let bed = solver::shear(flux, 2., 9.81);
    assert!(surface.x > 0. && bed.x < 0.);
    let mut sum = Vec2::ZERO;
    for i in 0..256 {
        sum += solver::shear(flux, (i as f32 + 0.5) / 128., 9.81);
    }
    assert!((sum / 256.).length() < 0.00001);

    let mut sea = state(9.81);
    let mut coast = Coast::default();
    let mut signal = 0_f32;
    for i in 0..360 {
        swell(&mut sea, i as f32 * 0.025);
        coast.advance(&sea, 0.025, 0, slope);
        let p = Vec2::new(-14.5, 0.5);
        let (mut top, mut deep) = (Field::default(), Field::default());
        coast.apply(p, 0., &mut top);
        coast.apply(p, 1.35, &mut deep);
        signal = signal.max(top.flow.x - deep.flow.x);
    }
    assert!(signal > 0.015, "{signal}");
}

#[test]
#[ignore = "Manual timing on a synthetic beach, run in release mode with --ignored --nocapture"]
fn coast_cpu_timing() {
    use std::{hint::black_box, time::Instant};
    for wind in [4., 18., 36.] {
        let mut sea = state(9.81);
        let mut coast = Coast::default();
        let mut us = Vec::with_capacity(720);
        for frame in 0..720 {
            sea.waves.update(&sea.basis, frame as f64 / 60., sea.liquid, 9.81, sea.basis.east * wind, 0.7);
            let start = Instant::now();
            coast.advance(&sea, 1. / 60., 0, slope);
            us.push(start.elapsed().as_secs_f64() * 1e6);
            black_box(coast.texels());
        }
        us.sort_by(f64::total_cmp);
        assert_eq!(coast.texels().len(), COUNT);
        println!("wind {wind} m/s, mean {:.1} us, median {:.1} us, p95 {:.1} us",
            us.iter().sum::<f64>() / us.len() as f64, us[360], us[684]);
    }
}
