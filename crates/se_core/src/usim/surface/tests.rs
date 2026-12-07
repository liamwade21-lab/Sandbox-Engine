//! The surface grid's worked examples (SI §8, seeding.md §6, FR T2.4-T2.8 with `tools/t22_*.py`, `data/t22/`), the
//! readbacks' resolve maths, the atlas layout, and (in `scene`) a collision through `step_frame` with a fake game.

use glam::{DVec3, Quat, Vec3, Vec4};

use super::impacts::{crater_fraction, impact_records, transfer_deposit, ImpactBodies};
use super::readback::{resolve_elevation, resolve_material_sums, resolve_pairs, resolve_sea_level, resolve_temperature};
use super::tracking::{track_surface_materials, update_material_data};
use super::*;
use crate::usim::body::{Body, BodyKind};
use crate::usim::collide::ImpactEvent;
use crate::usim::config::Settings;
use crate::usim::frame::{FrameInput, SubstepBudget};
use crate::usim::materials::{MaterialBucket, SILICATE};
use crate::usim::quirks::Quirks;
use crate::usim::world::{Command, CommandBuffer, PairEntity, UsWorld};

mod edges;
mod elevation;
mod scene;
mod seeding;

const G: f64 = 6.6740831E-11;

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs().max(1e-30)
}

pub(super) fn grid_settings(resolution: i32) -> Settings {
    Settings { surface_grid: true, surface_resolution: resolution, ..Settings::default() }
}

pub(super) fn step(w: &mut UsWorld, speed: f64) {
    w.step_frame(FrameInput {
        delta_time: 1.0 / 60.0,
        smooth_delta_time: 1.0 / 60.0,
        speed,
        budget: SubstepBudget::Unbudgeted,
        fps: 60.0,
        tick_count: 0,
    });
}

pub(super) fn planet(mass: f64, radius: f64, at: DVec3) -> Body {
    let mut b = Body::new(BodyKind::Celestial);
    b.mass.value = mass;
    b.radius.value = radius;
    b.position.value = at;
    b.temperature = Some(crate::usim::thermal::Temperature { surface: 288.0, authored: true, ..Default::default() });
    b
}

// ---- SI §8: the worked impact -----------------------------------------------------------------------------------

/// SI §8's inputs: Earth-like primary, 1e18 kg impactor at 20 km/s, c = 800, H = 1e17 W, Δ = 60 s, MD = 600 s.
fn si8_event() -> ImpactEvent {
    let r = 6.371e6;
    ImpactEvent {
        impactor_mass: 1e18,
        estimated_total_energy: 2e26,
        heating_power: 1e17,
        hardness: 1.0,
        shockwave_strength: 0.5,
        average_speed: 20000.0,
        max_duration: 600.0,
        crater_radius: 0.05 * r,
        max_crater_radius: 0.05 * r,
        main_shockwave_radius: 0.05 * r,
        secondary_shockwave_radius: 0.05 * r,
        intersection_ring_radius: 0.02 * r,
        body_normal_initial: Vec3::Z,
        body_normal: Vec3::Z,
        ..Default::default()
    }
}

fn si8_bodies(secondary_surface: bool) -> ImpactBodies {
    ImpactBodies {
        m1: 5.972e24,
        r1: 6.371e6,
        rho1: 5514.0,
        m2: 1e18,
        r2: 4.9e4,
        rot1: Quat::IDENTITY,
        rot2: Quat::IDENTITY,
        // The secondary 20 km/s relative to the primary's (still, unspun) surface.
        dv2: 20000.0 * 20000.0,
        sec_is_member: true,
        primary: Some((0, 800.0)),
        secondary: secondary_surface.then_some((1, 800.0)),
    }
}

#[test]
fn si8_impact_record() {
    // SI §8 steps 1-2 (`tools/t10_example.py`): Q* = 2.595e8 > Q, m_ej = max(3.853e17, 1e18) = 1e18, so
    // temperatureChange = 0.1·1e17·60/(800·1e18) = 7.5e-4 K; ringTemperature = min(0.5·20000²/800, 4000) = 4000 K;
    // vesc = 11185.8 m/s < 20 km/s, so pressureFactor = min(strength, 1).
    let records = impact_records(&si8_bodies(true), &si8_event(), 60.0, true, false);
    assert_eq!(records.len(), 2);
    let p = records[0];
    assert_eq!(p.temperature_change, 0.00075f64 as f32);
    assert_eq!(p.ring_temperature, 4000.0);
    assert_eq!(p.atlas_index, 0.0);
    assert!((p.main_position[0] - 0.5).abs() < 1e-6 && (p.main_position[1] - 0.5).abs() < 1e-6);
    assert_eq!(p.main_position, p.secondary_position);
    assert_eq!((p.main_radius, p.secondary_radius), (0.05, 0.05));
    assert_eq!(p.intersection_ring, 0.02);
    assert_eq!(p.max_intersection_ring, 0.0, "never assigned (SI §3.4)");
    assert_eq!((p.crater_radius, p.max_crater_radius), (0.05, 0.05));
    assert_eq!(p.crater_fraction, 0.1);
    assert_eq!((p.hardness, p.kinetic), (1.0, 1000.0));
    assert_eq!(p.pressure_factor, 0.5);
    // The secondary's record: its own radius, the reversed normal (the antipode, u = 0 or 1).
    let s = records[1];
    assert_eq!((s.atlas_index, s.ring_temperature), (1.0, 4000.0));
    assert_eq!(s.main_radius, (0.05 * 6.371e6 / 4.9e4) as f32);
    assert!(s.main_position[0] < 1e-6 || s.main_position[0] > 1.0 - 1e-6);
    // SI §5.5: the primary's ring needs the secondary to have a `Surface`; heating off gives no heat but the crater.
    let alone = impact_records(&si8_bodies(false), &si8_event(), 60.0, true, false);
    assert_eq!((alone.len(), alone[0].ring_temperature), (1, 0.0));
    let cold = impact_records(&si8_bodies(true), &si8_event(), 60.0, false, false);
    assert_eq!((cold[0].temperature_change, cold[0].ring_temperature, cold[0].crater_fraction), (0.0, 0.0, 0.1));
}

#[test]
fn crater_fraction_t2_5() {
    // FR T2.5 (`data/t22/crater_life.txt`): MD = 1330.9 s; an event seen floor(MD/Δ) + 1 times, frame k reading
    // Age = (k+1)·Δ. Σcf: Δ 60 s 1.0369 (bug) / 1.0000 (fix); Δ = MD 2.0000 / 1.0000; Δ 3000 s 1 / 1.
    for (delta, bug) in [(60.0, 1.0369), (1330.9, 2.0), (600.0, 1.3525), (3000.0, 1.0)] {
        let md = 1330.9f64;
        let frames = (md / delta).floor() as usize + 1;
        let (mut sb, mut sf) = (0.0f64, 0.0f64);
        for k in 0..frames {
            let e = ImpactEvent { max_duration: md, age: (k + 1) as f64 * delta, ..Default::default() };
            sb += crater_fraction(&e, delta, false) as f64;
            sf += crater_fraction(&e, delta, true) as f64;
        }
        assert!((sb - bug).abs() < 5e-5, "Δ {delta}: bug {sb}");
        assert!((sf - 1.0).abs() < 1e-6, "Δ {delta}: fix {sf}");
    }
    // The `MaxDuration <= 0` guard: 1 on the first frame, else 0.
    let first = ImpactEvent { max_duration: 0.0, age: 10.0, ..Default::default() };
    assert_eq!(crater_fraction(&first, 10.0, true), 1.0);
    let later = ImpactEvent { max_duration: 0.0, age: 20.0, ..Default::default() };
    assert_eq!(crater_fraction(&later, 10.0, true), 0.0);
}

// ---- SI §5.7, §5.8: deposits and volume changes ------------------------------------------------------------------

#[test]
fn update_from_zero_t2_6() {
    // FR T2.6 (`tools/t22_layer.py`): 1e16 kg (0.7 liquid, 0.1 gas, 0.2 solid water) on an Earth-size body, ER 0.002·R:
    // bug (−1.0770e-6, −19.252 Pa, −3.3558e-7), fix the same positive.
    let (m, r) = (5.972e24, 6.371e6);
    for (fix, sign) in [(false, -1.0f64), (true, 1.0)] {
        let mut s = Surface::granted();
        s.atlas_index = 2;
        s.elevation_range = (0.002 * r) as f32;
        let mut mats = [SurfaceMaterial {
            material_id: crate::usim::materials::WATER,
            map_index: 1,
            new_mass: 1e16,
            new_fractions: Vec3::new(0.2, 0.7, 0.1),
            flags: SurfaceMaterialFlags::Update,
            ..Default::default()
        }];
        let mut out = Vec::new();
        let scale = update_material_data(&mut s, r, m, G, &mut mats, fix, &mut out);
        assert_eq!(out.len(), 1);
        let v = out[0];
        assert_eq!((v.mode, v.index), (0.0, [2.0, 1.0]));
        assert!(close(v.value[0] as f64, sign * 1.0770e-6, 1e-3), "{fix}: {:?}", v.value);
        assert!(close(v.value[1] as f64, sign * 19.252, 1e-3), "{fix}: {:?}", v.value);
        assert!(close(v.value[2] as f64, sign * 3.3558e-7, 1e-3), "{fix}: {:?}", v.value);
        assert_eq!(mats[0].mass, 1e16);
        assert_eq!(s.material_epoch, 1);
        // No earlier volume: the flow scales are 0 (SI §5.8).
        assert_eq!(scale, Some([2.0, 0.0, 0.0]));
    }
}

#[test]
fn fresh_volume_change_and_clear() {
    // SI §5.8: a Fresh entry's uniform layer, `thick(m·liq, ρl)/ER`, gas `m·gas·g/(4πR²)`; `Clear` zeroes even with
    // NewMass ≠ 0 and keeps `Mass`.
    let (m, r) = (5.972e24, 6.371e6);
    let mut s = Surface::granted();
    s.elevation_range = 12742.0;
    let mut mats = [
        SurfaceMaterial { material_id: crate::usim::materials::WATER, mass: 1e16, fractions: Vec3::new(0.0, 1.0, 0.0), flags: SurfaceMaterialFlags::Fresh, ..Default::default() },
        SurfaceMaterial { material_id: SILICATE, map_index: 1, mass: 5.0, new_mass: 7.0, flags: SurfaceMaterialFlags::Clear, ..Default::default() },
    ];
    let mut out = Vec::new();
    update_material_data(&mut s, r, m, G, &mut mats, false, &mut out);
    let thick = (3.0 / (4.0 * std::f64::consts::PI) * (1.0f32 / 1000.0) as f64 * 1e16 + r * r * r).powf(1.0 / 3.0) - r;
    assert_eq!(out[0].value[..2], [thick as f32 / 12742.0, 0.0]);
    assert!(out[0].value[2].abs() < 1e-9, "no solid: cbrt(R³) − R, clamped at 0");
    assert!(close(out[0].value[0] as f64 * 12742.0, 1e16 / 1000.0 / (4.0 * std::f64::consts::PI * r * r), 1e-6));
    assert_eq!((out[1].mode, out[1].value), (0.0, [0.0; 3]));
    assert_eq!(mats[1].mass, 5.0, "quirk kept: Clear leaves Mass");
    assert!(mats.iter().all(|m| m.flags == SurfaceMaterialFlags::None));
}

/// A world with one surface body (index `atlas`) and a pair whose impact carries `transfers` from a dense secondary.
fn deposit_world(quirks: Quirks, transfers: Vec<TransferredSurfaceMaterial>) -> (UsWorld, crate::usim::ids::BodyId) {
    let mut w = UsWorld::new(Settings::default(), quirks, 0.0);
    let mut p = planet(5.972e24, 6.371e6, DVec3::ZERO);
    let mut s = Surface::granted();
    s.atlas_index = 0;
    s.elevation_range = 12742.0;
    p.surface = Some(s);
    p.surface_materials = Some(Vec::new());
    p.surface_cleanup = Some(SurfaceCleanup::default());
    let pid = w.add_body(p).unwrap();
    let mut rock = planet(1e18, 4.9e4, DVec3::new(6.5e6, 0.0, 0.0));
    rock.density.value = 3000.0;
    let sid = w.add_body(rock).unwrap();
    w.try_init_bodies();
    let e = ImpactEvent {
        primary: Some(pid),
        secondary: Some(sid),
        intersection_ring_radius: 1e5,
        body_normal_initial: Vec3::Z,
        ..si8_event()
    };
    let pe = PairEntity { impact_event: Some(e), transferred_surface_material: transfers, ..Default::default() };
    w.queue(CommandBuffer::CollisionEvents, Command::CreatePair(Box::new(pe)));
    w.play_command_buffer(CommandBuffer::CollisionEvents);
    (w, pid)
}

#[test]
fn material_transfer_record() {
    // SI §5.7: r = IntersectionRingRadius = 100 km; rr = r/R; hgt = Mass/ρl/(π r²)/ER into the claimed slot 0.
    let t = vec![TransferredSurfaceMaterial { material_id: crate::usim::materials::WATER, mass: 1e15 }];
    let (mut w, pid) = deposit_world(Quirks::universe_sandbox(), t.clone());
    let e = w.pairs.iter().find_map(|(_, p)| p.impact_event).unwrap();
    let rec = transfer_deposit(&mut w, &e, &t, 0.33).unwrap();
    let rr = 1e5 / 6.371e6;
    assert_eq!((rec.atlas_index, rec.radius), (0.0, rr as f32));
    assert!((rec.position[0] - 0.5).abs() < 1e-6 && (rec.position[1] - 0.5).abs() < 1e-6);
    assert_eq!(rec.mat_radius[0], rr as f32);
    assert_eq!(rec.mat_value[0], (1e15 / 1000.0 / (3.1415927410125732 * 1e10) / 12742.0) as f32);
    assert!(rec.mat_value[1..].iter().all(|&v| v == 0.0));
    let b = w.body(pid).unwrap();
    let s = b.surface.unwrap();
    assert!(s.update_composition_from_readback && s.correct_from_buckets_after_readback);
    assert_eq!((s.occupied_material_slots, s.material_epoch), (1, 1));
    let m = b.surface_materials.as_ref().unwrap()[0];
    assert_eq!((m.material_id, m.map_index, m.fractions), (crate::usim::materials::WATER, 0, Vec3::new(1.0, 0.0, 0.0)));
}

#[test]
fn paused_frame_t2_8() {
    // FR T2.8: while paused (AdvanceTime 0) US still queues the impact's ImpactArea/ImpactInfluence, re-deposits the
    // transfer, and the tracking filter still accepts a transferred material's Update; the fix stops all three.
    let t = vec![TransferredSurfaceMaterial { material_id: crate::usim::materials::WATER, mass: 1e14 }];
    for fix in [false, true] {
        let quirks = Quirks { t2_8_impact_events_paused: fix, ..Quirks::universe_sandbox() };
        let (mut w, pid) = deposit_world(quirks, t.clone());
        assert_eq!(w.state.advance_time, 0.0);
        surface_impact_heat_system(&mut w);
        surface_material_transfer_system(&mut w);
        let kernels: Vec<Kernel> =
            w.surface.queue.iter().filter_map(|q| if let Queued::Job(j) = q { Some(j.kernel) } else { None }).collect();
        if fix {
            assert!(kernels.is_empty(), "{kernels:?}");
        } else {
            assert!(kernels.contains(&Kernel::ImpactArea) && kernels.contains(&Kernel::ImpactInfluence));
            assert!(kernels.contains(&Kernel::MaterialTransfer));
        }
        // The filter: a water entry flagged Update.
        let b = w.body_mut(pid).unwrap();
        b.surface_materials = Some(vec![SurfaceMaterial {
            material_id: crate::usim::materials::WATER,
            mass: 1.0,
            new_mass: 2.0,
            flags: SurfaceMaterialFlags::Update,
            ..Default::default()
        }]);
        b.material_buckets.clear();
        surface_material_tracking_system(&mut w);
        let m = w.body(pid).unwrap().surface_materials.as_ref().unwrap()[0];
        if fix {
            assert_eq!((m.flags, m.mass), (SurfaceMaterialFlags::Update, 1.0));
        } else {
            assert_eq!((m.flags, m.mass), (SurfaceMaterialFlags::None, 2.0));
        }
    }
}

#[test]
fn tracking_claims_slots_heaviest_first() {
    // SI §5.8: buckets sorted locked first, then by mass; the first `MaterialSlots` surface-simulated ones get slots
    // (Fresh); a pending sea level's material is None.
    let mut b = planet(5.972e24, 6.371e6, DVec3::ZERO);
    b.surface = Some(Surface { atlas_index: 0, ..Surface::granted() });
    b.surface_materials = Some(Vec::new());
    b.surface_requests.pending_sea_level = Some(PendingSeaLevel { level: 0.5, material_id: crate::usim::materials::WATER, target_volume: 0.0 });
    let bucket = |id, mass| MaterialBucket { material_id: id, mass, phases: Vec4::new(1.0, 0.0, 0.0, 0.0), ..Default::default() };
    b.material_buckets = vec![bucket(SILICATE, 1e20), bucket(crate::usim::materials::WATER, 1e22), bucket(crate::usim::materials::IRON, 1e21)];
    track_surface_materials(&mut b, 4, &[]);
    let t = b.surface_materials.as_ref().unwrap();
    assert_eq!(b.material_buckets[0].material_id, crate::usim::materials::WATER, "the buffer itself is sorted");
    let simulated: Vec<i32> = b.material_buckets.iter().map(|x| x.material_id).filter(|&id| crate::usim::materials::material(id).unwrap().surface_simulated).collect();
    assert_eq!(t.iter().map(|m| m.material_id).collect::<Vec<_>>(), simulated);
    assert_eq!(t[0].flags, SurfaceMaterialFlags::None, "pending sea level");
    assert!(t[1..].iter().all(|m| m.flags == SurfaceMaterialFlags::Fresh));
    assert_eq!(t.iter().map(|m| m.map_index).collect::<Vec<_>>(), (0..t.len() as i32).collect::<Vec<_>>());
}

// ---- SI §5.1, FR T2.4: eligibility ------------------------------------------------------------------------------

#[test]
fn granted_elevation_range_t2_4() {
    // FR T2.4 (`data/t22/er.txt`): an Earth-size body granted a surface gets ER 1 m (US) or 12742.0 m (fix: ratio
    // 0.002 when its SurfaceGrid's is 0).
    for (fix, er) in [(false, 1.0f32), (true, 12742.0)] {
        let quirks = Quirks { t2_4_granted_elevation_range: fix, ..Quirks::universe_sandbox() };
        let mut w = UsWorld::new(Settings::default(), quirks, 0.0);
        let mut p = planet(5.972e24, 6.371e6, DVec3::ZERO);
        p.material_buckets = vec![MaterialBucket { material_id: SILICATE, mass: 5.972e24, ..Default::default() }];
        let id = w.add_body(p).unwrap();
        w.try_init_bodies();
        surface_eligibility_system(&mut w);
        assert!(w.body(id).unwrap().surface.is_none(), "applied at the end of the frame");
        w.play_command_buffer(CommandBuffer::EndSimulation);
        let b = w.body_mut(id).unwrap();
        let radius = b.radius.value;
        let s = b.surface.as_mut().unwrap();
        assert_eq!(s.atlas_index, -1);
        super::init::elevation_range_job(s, radius);
        assert_eq!(s.elevation_range, er, "fix {fix}");
        assert_eq!(s.last_radius, 6.371e6);
        assert!(super::init::elevation_range_job(s, radius).is_none(), "no rescale after");
    }
}

#[test]
fn elevation_range_rescale() {
    // SI §5.4: R grows 10 %: newER = ratio·R', s = (ER/newER)·(LastRadius/R')², SeaLevel and Elevation scale by
    // newER/ER, ScaleEpoch++; a change under 0.5 % does nothing.
    let mut s = Surface { elevation_to_radius_ratio: 0.002, elevation_range: 12742.0, last_radius: 6.371e6, sea_level: 1000.0, ..Surface::granted() };
    assert!(super::init::elevation_range_job(&mut s, 6.371e6 * 1.004).is_none());
    let k = super::init::elevation_range_job(&mut s, 6.371e6 * 1.1).unwrap();
    let new_er = (0.002 * 6.371e6 * 1.1) as f32;
    assert_eq!(s.elevation_range, new_er);
    assert_eq!(k, (12742.0 / new_er) * ((1.0f64 / 1.1).powf(2.0) as f32));
    assert_eq!(s.sea_level, 1000.0 * (new_er / 12742.0));
    assert_eq!(s.scale_epoch, 1);
}

// ---- SI §5.2: the atlas layout and the index pool ----------------------------------------------------------------

fn clear_counts(frame: &SurfaceFrame) -> Vec<u32> {
    frame.jobs.iter().filter(|j| j.kernel == Kernel::ClearData).map(|j| j.groups[2]).collect()
}

#[test]
fn atlas_layout_grows_with_the_count() {
    // SI §3.1, §5.2: G = the smallest power of two with G² ≥ count (minimum 2); TileSize = (2·Res, Res)/G; indices
    // from 0, smallest first; ClearData for the new tiles (datamap/flows/temp, then the four material maps).
    for (n, g) in [(1usize, 2u32), (4, 2), (5, 4), (16, 4), (17, 8)] {
        let mut w = UsWorld::new(grid_settings(256), Quirks::universe_sandbox(), 0.0);
        for i in 0..n {
            w.add_body(planet(5.972e24, 6.371e6, DVec3::new(1e12 * (i + 1) as f64, 0.0, 0.0))).unwrap();
        }
        step(&mut w, 0.0);
        let atlas = w.surface_atlas();
        assert_eq!((atlas.grid_size, atlas.domain_size), (g, [512, 256]), "{n} surfaces");
        assert_eq!(atlas.tile_size, [512 / g, 256 / g]);
        let mut indices: Vec<i32> = atlas.tiles.iter().map(|&(_, a)| a).collect();
        indices.sort();
        assert_eq!(indices, (0..n as i32).collect::<Vec<_>>());
        let frame = w.take_surface_frame();
        assert_eq!(clear_counts(&frame), vec![n as u32, n as u32]);
        assert!(frame.jobs.iter().all(|j| j.kernel != Kernel::Reorder), "nothing to move on the first frame");
    }
}

#[test]
fn atlas_reorder_and_index_reuse() {
    let mut w = UsWorld::new(grid_settings(256), Quirks::universe_sandbox(), 0.0);
    let ids: Vec<_> = (0..4).map(|i| w.add_body(planet(5.972e24, 6.371e6, DVec3::new(1e12 * (i + 1) as f64, 0.0, 0.0))).unwrap()).collect();
    step(&mut w, 0.0);
    w.take_surface_frame();
    // A fifth surface: G 2 → 4, the four existing tiles get new indices (0..3 again from the reset pool) and are
    // resampled: Reorder over the datamap (_Displacement 1), both flows and the four material maps (0).
    let fifth = w.add_body(planet(5.972e24, 6.371e6, DVec3::new(9e12, 0.0, 0.0))).unwrap();
    step(&mut w, 0.0);
    let frame = w.take_surface_frame();
    let reorder: Vec<&GpuJob> = frame.jobs.iter().filter(|j| j.kernel == Kernel::Reorder).collect();
    assert_eq!(reorder.len(), 7);
    let Constants::Reorder(c) = reorder[0].constants else { panic!() };
    assert_eq!((c.small_grid_size, c.displacement, c.grid_size), (2.0, 1.0, 4.0));
    assert_eq!(reorder[0].swap_after, Some((Map::Datamap, Map::TempSurface)));
    assert!(reorder[1..].iter().all(|j| matches!(j.constants, Constants::Reorder(c) if c.displacement == 0.0)));
    assert_eq!(reorder[0].groups, [16, 8, 4]);
    assert!(ids.iter().all(|&id| w.body(id).unwrap().surface.unwrap().scale_epoch >= 1));
    assert_eq!(w.body(fifth).unwrap().surface.unwrap().atlas_index, 4);
    assert_eq!(clear_counts(&frame), vec![1, 1]);
    // Back to four: the grid shrinks at once (SI §5.2), the pool is reset, and the gone body's cleanup is from the old
    // pool version, so its tile is not freed one by one.
    w.remove_body(ids[0], crate::usim::ids::KillReason::Deletion).unwrap();
    step(&mut w, 0.0);
    assert_eq!(w.surface_atlas().grid_size, 2);
    let frame = w.take_surface_frame();
    assert_eq!(frame.jobs.iter().filter(|j| j.kernel == Kernel::Reorder).count(), 7);
    assert!(clear_counts(&frame).is_empty());
}

#[test]
fn freed_index_reused_smallest_first() {
    // SI §5.2: a removed surface's index goes back to the pool (ClearData over it); the next new surface takes it.
    let mut w = UsWorld::new(grid_settings(256), Quirks::universe_sandbox(), 0.0);
    let ids: Vec<_> = (0..3).map(|i| w.add_body(planet(5.972e24, 6.371e6, DVec3::new(1e12 * (i + 1) as f64, 0.0, 0.0))).unwrap()).collect();
    step(&mut w, 0.0);
    w.take_surface_frame();
    let freed = w.body(ids[1]).unwrap().surface.unwrap().atlas_index;
    w.remove_body(ids[1], crate::usim::ids::KillReason::Deletion).unwrap();
    step(&mut w, 0.0);
    assert_eq!(clear_counts(&w.take_surface_frame()), vec![1, 1], "the freed tile is cleared");
    let newcomer = w.add_body(planet(5.972e24, 6.371e6, DVec3::new(2e13, 0.0, 0.0))).unwrap();
    step(&mut w, 0.0);
    assert_eq!(w.body(newcomer).unwrap().surface.unwrap().atlas_index, freed);
}

#[test]
fn index_pool_rules() {
    // SI §5.2: popped smallest first; an empty pool hands out size + i; releases are deduplicated and range-checked.
    let mut pool = AtlasIndexPool::default();
    pool.reset(4);
    assert_eq!(pool.take(2), vec![0, 1]);
    pool.release(&[1, 1, 7, -1]);
    assert_eq!(pool.take(4), vec![1, 2, 3, 7], "size + i (i the loop's index) once empty");
    assert_eq!(pool.version, 1);
}

// ---- SI §5.9, STF §5.3, §5.6.2: resolving readbacks ---------------------------------------------------------------

#[test]
fn resolve_merges_the_two_texels() {
    let data = [[300.0, 250.0, 290.0, 5.0], [310.0, 240.0, 280.0, 6.0]];
    assert_eq!(resolve_pairs(&data, false), vec![[310.0, 240.0, 285.0, 11.0]]);
    assert_eq!(resolve_pairs(&data, true), vec![[610.0, 490.0, 570.0, 11.0]]);
}

#[test]
fn resolve_temperature_both_ways() {
    // STF §5.3: accepted when the captured ScaleEpoch matches, or the index is past the factors; sea level or surface.
    let mut s = Surface { atlas_index: 1, scale_epoch: 3, ..Surface::granted() };
    let resolved = [[0.0; 4], [301.0, 199.0, 288.5, 0.0]];
    resolve_temperature(&mut s, &resolved, &[[0.0; 4], [0.0, 0.0, 0.0, 2.0]], false, &Quirks::universe_sandbox());
    assert!(!s.readback_received, "stale: captured epoch 2");
    resolve_temperature(&mut s, &resolved, &[[0.0; 4], [0.0, 0.0, 0.0, 3.0]], false, &Quirks::universe_sandbox());
    assert_eq!((s.temperature_surface, s.readback_received), (Vec3::new(301.0, 199.0, 288.5), true));
    resolve_temperature(&mut s, &resolved, &[], true, &Quirks::universe_sandbox());
    assert_eq!(s.temperature_sea_level, Vec3::new(301.0, 199.0, 288.5));
    let mut far = Surface { atlas_index: 5, ..Surface::granted() };
    resolve_temperature(&mut far, &resolved, &[], true, &Quirks::universe_sandbox());
    assert!(!far.readback_received, "index past the buffer");
    resolve_sea_level(&mut s, &resolved, &[]);
    assert_eq!(s.sea_level_volume_curve, Vec4::new(301.0, 199.0, 288.5, 0.0));
}

#[test]
fn resolve_elevation_and_sea_level_curve() {
    // SI §5.9: Elevation = (min(x, y), x, z)·ER, Empty = 4π − w; the level from the liquid volume through the curve.
    let er = 1000.0f32;
    let r = 1000.0f64;
    let mut s = Surface { atlas_index: 0, elevation_range: er, ..Surface::granted() };
    s.sea_level_volume_curve = Vec4::new(1.0, 2.0, 4.0, 6.0);
    let resolved = [[0.8, 0.2, 0.5, 10.0]];
    resolve_elevation(&mut s, r, &[], &resolved, &[]);
    assert_eq!(s.elevation, Vec3::new(200.0, 800.0, 500.0));
    assert_eq!(s.empty_elevation_volume, std::f32::consts::PI * 4.0 - 10.0);
    assert_eq!(s.sea_level, 0.0, "no liquid");
    // 1.5 normalised units of water (vN = V/(R²·ER) = 1.5): segment 1, between 0.3 (1.0) and 0.4 (2.0): 0.35.
    let water = SurfaceMaterial {
        material_id: crate::usim::materials::WATER,
        mass: 1.5 * r * r * er as f64 * 1000.0,
        fractions: Vec3::new(0.0, 1.0, 0.0),
        ..Default::default()
    };
    resolve_elevation(&mut s, r, &[water], &resolved, &[]);
    assert!((s.sea_level - 0.35 * er).abs() < 1e-2, "{}", s.sea_level);
    // A stale request leaves everything.
    let before = s;
    resolve_elevation(&mut s, r, &[water], &[[0.0; 4]], &[[0.0, 0.0, 0.0, 9.0]]);
    assert_eq!(s, before);
}

#[test]
fn resolve_material_sums_takes_the_measured_mass() {
    // SI §5.9: liq = Σx·ER·R²·ρl, gas = Σy·R²/g, sol = Σz·ER·R²·ρs; with UpdateComposition and not Correct the bucket
    // takes the measured mass and the flags clear.
    let (m, r, er) = (6e24, 6.4e6, 20000.0f32);
    let mut s = Surface { atlas_index: 1, elevation_range: er, update_composition_from_readback: true, ..Surface::granted() };
    let mut mats = [SurfaceMaterial { material_id: crate::usim::materials::WATER, map_index: 0, ..Default::default() }];
    let mut buckets = [MaterialBucket { material_id: crate::usim::materials::WATER, mass: 1.0, ..Default::default() }];
    // Four slots, G² = 4 tiles each: slot 0, tile 1.
    let mut resolved = vec![[0.0f32; 4]; 16];
    resolved[1] = [1e-3, 0.0, 0.0, 0.0];
    let factors = [[0.0; 4], [er, r as f32, m as f32, 0.0]];
    resolve_material_sums(&mut s, &mut mats, &mut buckets, m, r, G, 4, &resolved, &factors, &[0, 0]);
    let liq = 1e-3f32 * (er * (r as f32 * r as f32)) * 1000.0;
    assert_eq!(mats[0].mass, liq as f64);
    assert_eq!(mats[0].fractions, Vec3::new(0.0, 1.0, 0.0));
    assert_eq!((buckets[0].mass, mats[0].synced_mass), (liq as f64, liq as f64));
    assert!(!s.update_composition_from_readback);
    // SkipReadback: the first result is skipped and the flag cleared; a MaterialEpoch mismatch drops it.
    s.skip_readback = true;
    resolve_material_sums(&mut s, &mut mats, &mut buckets, m, r, G, 4, &resolved, &factors, &[0, 0]);
    assert!(!s.skip_readback);
    s.material_epoch = 1;
    mats[0].mass = 7.0;
    resolve_material_sums(&mut s, &mut mats, &mut buckets, m, r, G, 4, &resolved, &factors, &[0, 0]);
    assert_eq!(mats[0].mass, 7.0);
}

/// The temperature request a frame's jobs carry, with whether it is a surface (lapse-corrected) one.
fn temperature_request(frame: &SurfaceFrame) -> Option<(ReadbackRequest, bool)> {
    let lapse = frame.jobs.iter().find_map(|j| match j.constants {
        Constants::SelectChannel(c) => Some(c.use_lapse == 1),
        _ => None,
    })?;
    let r = frame.jobs.iter().filter_map(|j| j.readback.clone()).find(|r| r.kind == ReadbackKind::Temperature)?;
    Some((r, lapse))
}

fn temperature_data(r: &ReadbackRequest, t: f32) -> Vec<f32> {
    (0..(r.size[0] * r.size[1]) as usize).flat_map(|_| [t, t, t, 1.0]).collect()
}

#[test]
fn readback_latency_and_epochs() {
    // SI §4, §5.9, STF §5.3: one request of each kind in flight; resolved at the next frame's readback group after the
    // data arrives (1, 2 or 5 frames late, or never: then no new request); requests alternate sea level and surface; a
    // tile whose ScaleEpoch changed meanwhile is dropped; a failed readback is dropped and re-requested.
    let mut w = UsWorld::new(grid_settings(256), Quirks::universe_sandbox(), 0.0);
    let id = w.add_body(planet(5.972e24, 6.371e6, DVec3::ZERO)).unwrap();
    step(&mut w, 0.0);
    let (first, lapse) = temperature_request(&w.take_surface_frame()).expect("requested on the first frame");
    assert!(!lapse, "the first request is the sea-level one");
    // 5 frames late: no other temperature request meanwhile.
    for _ in 0..4 {
        step(&mut w, 0.0);
        assert!(temperature_request(&w.take_surface_frame()).is_none());
    }
    assert!(w.give_surface_readback(first.id, &[1.0; 4]).is_err(), "wrong length");
    assert!(w.give_surface_readback(ReadbackId(999), &temperature_data(&first, 1.0)).is_err(), "unknown id");
    w.give_surface_readback(first.id, &temperature_data(&first, 280.0)).unwrap();
    step(&mut w, 0.0);
    assert!(temperature_request(&w.take_surface_frame()).is_none(), "resolved this frame, the next request follows");
    // Stale: the tile was seeded (InitializeElevation bumps ScaleEpoch) after the request was made. What the tile
    // holds is the `Atmosphere` branch's seed, the body's own 288 K (SurfaceSharedDataSystem).
    let s = w.body(id).unwrap().surface.unwrap();
    assert_eq!((s.temperature_sea_level.z, s.readback_received), (288.0, true));
    // 1 frame late: the surface request.
    step(&mut w, 0.0);
    let (second, lapse) = temperature_request(&w.take_surface_frame()).unwrap();
    assert!(lapse);
    w.give_surface_readback(second.id, &temperature_data(&second, 290.0)).unwrap();
    step(&mut w, 0.0);
    assert_eq!(w.body(id).unwrap().surface.unwrap().temperature_surface.z, 290.0);
    w.take_surface_frame();
    step(&mut w, 0.0);
    assert_eq!(w.body(id).unwrap().temperature.unwrap().surface, 290.0, "copied by the next temperature system");
    let (third, lapse) = temperature_request(&w.take_surface_frame()).unwrap();
    assert!(!lapse, "alternating");
    // A rescale while in flight: the tile's answer is dropped.
    w.body_mut(id).unwrap().surface.as_mut().unwrap().scale_epoch += 1;
    w.give_surface_readback(third.id, &temperature_data(&third, 999.0)).unwrap();
    step(&mut w, 0.0);
    assert_eq!(w.body(id).unwrap().surface.unwrap().temperature_sea_level.z, 288.0, "stale: dropped");
    // A failed readback (empty data): dropped, a new request the next frame.
    step(&mut w, 0.0);
    let (fourth, _) = temperature_request(&w.take_surface_frame()).unwrap();
    w.give_surface_readback(fourth.id, &[]).unwrap();
    step(&mut w, 0.0);
    w.take_surface_frame();
    step(&mut w, 0.0);
    let (fifth, _) = temperature_request(&w.take_surface_frame()).expect("re-requested");
    // Never answered: no further request.
    for _ in 0..6 {
        step(&mut w, 0.0);
        assert!(temperature_request(&w.take_surface_frame()).is_none());
    }
    assert_ne!(fifth.id, fourth.id);
}

#[test]
fn ejection_heat_record() {
    // SI §5.6: a fragment (R 10 km, ρ 2000) 500 km above a source's centre (R 1000 km, ρ 3000, ω = 1e-3 rad/s about
    // y), moving at 100 m/s: point +Z → (0.5, 0.5); v_surf = ω × (r̂·R) = (1000, 0, 0); k = R_F/(|ω| R_S) = 10;
    // value = 0.03·(2000/3000)·900²/10·60/500 = 194.4; radius 0.75·R_F/R_S = 0.0075.
    let mut s = planet(1e20, 1e6, DVec3::ZERO);
    s.density.value = 3000.0;
    s.angular_velocity.value = DVec3::new(0.0, 1e-3, 0.0);
    let mut f = Body::new(BodyKind::Fragment);
    f.radius.value = 1e4;
    f.density.value = 2000.0;
    f.position.value = DVec3::new(0.0, 0.0, 5e5);
    f.velocity.value = DVec3::new(100.0, 0.0, 0.0);
    let h = super::impacts::ejection_heat(&f, &s, 3, 60.0);
    assert_eq!((h.atlas_index, h.radius), (3.0, 0.0075));
    assert!((h.position[0] - 0.5).abs() < 1e-6 && (h.position[1] - 0.5).abs() < 1e-6);
    assert!(close(h.value as f64, 0.03 * (2000.0 / 3000.0) * 810000.0 / 10.0 * 60.0 / 500.0, 1e-6), "{}", h.value);
    assert_eq!((h.depth, h.rim_height, h.hardness), (0.0, 0.0, 0.0));
    f.position.value = DVec3::new(0.0, 0.0, 2e6);
    assert_eq!(super::impacts::ejection_heat(&f, &s, 3, 60.0).value, 0.0, "outside the source: no heat");
    s.angular_velocity.value = DVec3::ZERO;
    f.position.value = DVec3::new(0.0, 0.0, 5e5);
    assert_eq!(super::impacts::ejection_heat(&f, &s, 3, 60.0).value, 0.0, "ω = 0: k = inf (SI §7)");
}

#[test]
fn ram_pressure_record() {
    // STF §5.2.5: a 100 km body 10100 km from a 10000 km attractor's centre (inside 1.02·R_A + R), moving at 1 km/s
    // along y: direction +X, motion +Y, dT = P/(4·C·π·R²)·Δ, distanceToAtmosphere = 1.02·R_A − d.
    let mut w = UsWorld::new(Settings::default(), Quirks::universe_sandbox(), 0.0);
    let a = w.add_body(planet(1e25, 1e7, DVec3::ZERO)).unwrap();
    let mut b = planet(1e20, 1e5, DVec3::new(1.01e7, 0.0, 0.0));
    b.velocity.value = DVec3::new(0.0, 1000.0, 0.0);
    b.surface = Some(Surface { atlas_index: 1, ..Surface::granted() });
    let t = b.temperature.as_mut().unwrap();
    t.ram_pressure_power = 1e12;
    t.surface_heat_capacity = 1e6;
    let id = w.add_body(b).unwrap();
    w.try_init_bodies();
    w.body_mut(id).unwrap().orbital_info.strongest_attractor = Some(a);
    let r = super::impacts::ram_pressure(&w, id, 60.0).unwrap();
    assert_eq!((r.atlas_index, r.radius), (1.0, 1e5));
    assert_eq!((r.direction, r.motion), ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
    assert_eq!(r.temperature_change, (1e12 / ((1e6f32 * 4.0) as f64 * std::f64::consts::PI * 1e10) * 60.0) as f32);
    assert_eq!(r.distance_to_atmosphere, (1.02e7 - 1.01e7) as f32);
    w.body_mut(id).unwrap().position.value = DVec3::new(1.05e7, 0.0, 0.0);
    assert!(super::impacts::ram_pressure(&w, id, 60.0).is_none(), "outside the shell");
}

// ---- seeding.md §6 ---------------------------------------------------------------------------------------------

#[test]
fn seeding_earth_worked_values() {
    // seeding.md §6: ratio 0.003296185750514269 (f32), R = 6371010 m → ER = 21000.033 m; base −11000 m: −11000, 0,
    // 8848, −4000 m → y = 0, 0.5238087, 0.9451414, 0.3333328; sea level 0 m → L = 0.5238087, SeaLevel = 11000 m.
    let mut w = UsWorld::new(grid_settings(256), Quirks::universe_sandbox(), 0.0);
    let mut earth = planet(5.97219e24, 6371010.0, DVec3::ZERO);
    earth.managed.as_mut().unwrap().surface_grid.elevation_to_radius_ratio = 0.003296185750514269f64 as f32;
    let id = w.add_body(earth).unwrap();
    step(&mut w, 0.0);
    w.take_surface_frame();
    let er = w.body(id).unwrap().surface.unwrap().elevation_range;
    assert!((er - 21000.033).abs() < 1e-3, "{er}");
    // The tile at 256 and G = 2: 256 × 128; the four heights are its first texels, the rest at the datum.
    let mut heights = vec![-11000.0; 256 * 128];
    heights[..4].copy_from_slice(&[-11000.0, 0.0, 8848.0, -4000.0]);
    let seed = SurfaceSeed { width: 256, height: 128, heights_m: heights, base_m: -11000.0, sea_level_m: Some(0.0) };
    assert!(w.seed_surface(id, SurfaceSeed { heights_m: vec![0.0], ..seed.clone() }).is_err());
    w.seed_surface(id, seed).unwrap();
    let (texels, size) = (w.surface.saved_data[0].texels(), w.surface.saved_data[0].size);
    assert_eq!(size, [256, 128]);
    let y: Vec<f32> = texels[..4].iter().map(|t| t[1]).collect();
    for (got, want) in y.iter().zip([0.0, 0.5238087, 0.9451414, 0.3333328]) {
        assert!((got - want).abs() < 2e-7, "{y:?}");
    }
    assert!(texels.iter().all(|t| t[2] == 0.0 && t[3] == 0.0));
    let b = w.body(id).unwrap();
    let pending = b.surface_requests.pending_sea_level.unwrap();
    assert!((pending.level - 0.5238087).abs() < 2e-7);
    assert!((b.surface.unwrap().sea_level - 11000.0).abs() < 1e-2);
    // The seeding frame: the custom data is copied after the elevation and temperature seeding (it wins), and the
    // pending sea level fills the water slot with max(L − y, 0) (ChangeSeaLevel, a newly claimed slot: fill −1).
    step(&mut w, 0.0);
    let kernels: Vec<Kernel> = w.take_surface_frame().jobs.iter().map(|j| j.kernel).collect();
    let at = |k: Kernel| kernels.iter().position(|&x| x == k).unwrap_or_else(|| panic!("{k:?} in {kernels:?}"));
    assert!(at(Kernel::InitializeElevation) < at(Kernel::StartingTemperature));
    assert!(at(Kernel::StartingTemperature) < at(Kernel::CopyFromArray));
    assert!(at(Kernel::CopyFromArray) < at(Kernel::ChangeSeaLevel));
    let water = w.body(id).unwrap().surface_materials.as_ref().unwrap().iter().find(|m| m.material_id == crate::usim::materials::WATER).copied().unwrap();
    assert_eq!(water.flags, SurfaceMaterialFlags::None, "pending sea level: no uniform layer");
}

#[test]
fn starting_temperature_profile() {
    // seeding.md §6: T = 288 K on a 256-row tile: row 0 → 247.68 K, row 64 → 283.98 K, row 128 → 299.02 K.
    for (row, want) in [(0, 247.68), (64, 283.98), (128, 299.02)] {
        assert!((super::init::starting_temperature(288.0, row, 256) - want).abs() < 6e-3, "row {row}");
    }
}

// ---- SI §3.4: PerObjectData from the shared-data system ----------------------------------------------------------

#[test]
fn per_object_data_record() {
    // STF §5.1: Radius, Mass, SurfaceGravity (f32 of G·M/R²), ER, the flag words from the default settings
    // (heating 1|2|4, materials 1|2|4|8, simulation 2|4|8|16), RotationAverage 1 with no spin and time running.
    let mut w = UsWorld::new(grid_settings(256), Quirks::universe_sandbox(), 0.0);
    let id = w.add_body(planet(5.972e24, 6.371e6, DVec3::new(1.0, 2.0, 3.0))).unwrap();
    step(&mut w, 0.0);
    w.state.advance_time = 60.0;
    super::shared::surface_shared_data_system(&mut w);
    let a = w.body(id).unwrap().surface.unwrap().atlas_index as usize;
    let p = w.surface.host.per_object_data[a];
    assert_eq!((p.radius, p.mass), (6.371e6, 5.972e24));
    assert_eq!(p.surface_gravity, (w.config.g * 5.972e24 / (6.371e6 * 6.371e6)) as f32);
    assert_eq!(p.elevation_range, 1.0);
    assert_eq!((p.heating_flags, p.material_flags, p.simulation_flags), (7, 15, 30));
    assert_eq!((p.rotation_average, p.surface_normal_strength), (1.0, [1.0, 1.0, 1.0, 0.0]));
    assert_eq!(w.surface.host.per_object_transform[a].position, [1.0, 2.0, 3.0]);
}
