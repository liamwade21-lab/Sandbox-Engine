//! The scene test (B5): Earth with a surface, hit by a rock through `step_frame`, with a fake game that runs nothing
//! but answers every readback two frames after its request with plausible data.

use glam::DVec3;

use super::{grid_settings, step};
use crate::usim::create::{from_mass_and_radius, rock, CreationRandom, RockMix};
use crate::usim::quirks::Quirks;
use crate::usim::surface::{AtlasInfo, Constants, GpuJob, Kernel, Map, ReadbackKind, ReadbackRequest};
use crate::usim::world::UsWorld;

/// The record size of each structured buffer, by kernel and binding name (SI §3.4, STF §3.3).
fn record_size(kernel: Kernel, name: &str) -> usize {
    use Kernel::*;
    match (kernel, name) {
        (_, "perObjectData") => 212,
        (_, "perObjectTransform") => 120,
        (_, "materialData") => 88,
        (_, "materialIndices") => 64,
        (_, "_RadiativeSources") => 16,
        (_, "seaLvlTmpBuffer") => 12,
        (ImpactArea | ImpactInfluence, "dataBuffer") => 68,
        (HeatArea, "dataBuffer") => 32,
        (MaterialTransfer, "dataBuffer") => 144,
        (ChangeMaterialVolume, "dataBuffer") => 24,
        (RamPressure, "dataBuffer") => 40,
        (InitializeElevation, "dataBuffer") => 36,
        (StartingTemperature | SteadyStateTemperature | CopyFromArray, "dataBuffer") => 8,
        (Reorder, "dataBuffer") => 4,
        (ClearFlow | ScaleFlow | ChangeTemperature | ChangeSeaLevel, "dataBuffer") => 16,
        (RedistributeGas | InstantPhaseChange | ReplaceMaterial, "dataBuffer") => 12,
        (ImpactArea | ImpactInfluence | HeatArea | MaterialTransfer | ChangeMaterialVolume | ReplaceMaterial | RamPressure
        | RedistributeGas | InstantPhaseChange | ChangeSeaLevel, "indexBuffer") => 12,
        (_, "indexBuffer") => 4,
        (_, "_MaterialColors") => 60,
        _ => panic!("{kernel:?}: unknown buffer {name}"),
    }
}

fn is_reduction(k: Kernel) -> bool {
    use Kernel::*;
    matches!(
        k,
        ReduceElevation
            | ReduceElevationSecondPass
            | ReduceMaterialSums
            | ReduceTemperatureSelectChannel
            | ReduceTemperatureComputeReduction
            | ReduceSeaLevelCurve
            | ReduceSeaLevelCurveComputeSumReduction
    )
}

/// A job is consistent with the atlas: grid constants, groups, texture sizes, buffer lengths.
fn check_job(job: &GpuJob, atlas: &AtlasInfo) {
    let g = atlas.grid_size;
    let ts = atlas.tile_size;
    assert_eq!(job.constants.grid_size(), g as f32, "{:?}", job.kernel);
    assert!(job.groups.iter().all(|&n| n >= 1), "{:?} {:?}", job.kernel, job.groups);
    if is_reduction(job.kernel) {
        let src = job.textures.iter().find(|t| t.name == "source").unwrap().size;
        let dst = job.textures.iter().find(|t| t.name == "target").unwrap().size;
        assert_eq!(job.constants.tile_size(), [(src[0] / g) as f32, (src[1] / g) as f32]);
        assert_eq!(job.groups, [(dst[0] / g / 8).max(1), (dst[1] / g / 8).max(1), g * g]);
        assert_eq!(dst[1] * 2, dst[0]);
    } else {
        assert_eq!(job.constants.tile_size(), [ts[0] as f32, ts[1] as f32], "{:?}", job.kernel);
        assert_eq!(job.groups[..2], [(ts[0] / 8).max(1), (ts[1] / 8).max(1)], "{:?}", job.kernel);
    }
    for t in &job.textures {
        match t.map {
            Map::Black | Map::Gray => assert_eq!(t.size, [4, 4]),
            Map::HeightMap(crate::usim::surface::HeightMap::Planet(_)) => assert_eq!(t.size, [2048, 1024]),
            Map::HeightMap(_) => assert_eq!(t.size, [0, 0]),
            Map::Reduction { .. } => assert!(t.size[0] >= 2 * g && t.size[1] >= g),
            Map::Seed(_) => assert!(job.uploads.iter().any(|u| u.map == t.map && u.size == t.size)),
            Map::Material(s) => {
                assert!((s as u32) < atlas.material_slots);
                assert_eq!(t.size, atlas.domain_size);
            }
            _ => assert_eq!(t.size, atlas.domain_size, "{:?} {:?}", job.kernel, t.map),
        }
    }
    for b in &job.buffers {
        let size = record_size(job.kernel, b.name);
        assert_eq!(b.bytes.len() % size, 0, "{:?} {}", job.kernel, b.name);
        match b.name {
            "perObjectData" | "perObjectTransform" => assert_eq!(b.bytes.len(), (g * g) as usize * size),
            "materialData" => assert_eq!(b.bytes.len(), crate::usim::materials::materials().len() * 88),
            "indexBuffer" if !is_reduction(job.kernel) => assert_eq!(b.bytes.len() / size, job.groups[2] as usize, "{:?}", job.kernel),
            _ => {}
        }
    }
    for u in &job.uploads {
        assert_eq!(u.texels.len(), (u.size[0] * u.size[1]) as usize);
    }
    if let Some(r) = &job.readback {
        assert_eq!(r.size, [2 * g, g]);
        assert!(!r.sources.is_empty());
        assert!(job.textures.iter().any(|t| t.map == *r.sources.last().unwrap()));
    }
}

/// A plausible readback: every texel the same (so every tile resolves to the same values).
fn answer(r: &ReadbackRequest, surface_temperature: f32) -> Vec<f32> {
    let texel = match r.kind {
        // (max, min, mean, sum): each tile's two texels resolve to `surface_temperature` as the mean.
        ReadbackKind::Temperature => [surface_temperature + 10.0, surface_temperature - 10.0, surface_temperature, 1.0],
        ReadbackKind::Elevation => [0.6, 0.4, 0.5, std::f32::consts::PI],
        ReadbackKind::SeaLevel => [0.1, 0.2, 0.3, 0.4],
        ReadbackKind::MaterialSums => [0.0; 4],
    };
    let n = (r.size[0] * r.size[1]) as usize * r.sources.len();
    (0..n).flat_map(|_| texel).collect()
}

/// An airless Moon joining an Earth whose grid is running, with a fake game answering every readback `lag` frames
/// late: the Moon's surface temperature, frame by frame from its joining until `frames`.
fn moon_joining_a_running_grid(quirks: Quirks, join: u32, lag: u32, frames: u32) -> Vec<f32> {
    let mut w = UsWorld::new(grid_settings(256), quirks, 60.0);
    let earth = from_mass_and_radius("Earth", 5.97219e24, 6.371e6, None, Some(288.0), &mut CreationRandom::new(12345)).unwrap();
    w.add_body(earth).unwrap();
    let mut pending: Vec<(u32, ReadbackRequest)> = Vec::new();
    let mut moon_id = None;
    let mut seen = Vec::new();
    for frame in 1..=frames {
        if frame == join {
            let mut moon = from_mass_and_radius("Moon", 7.342e22, 1.7374e6, None, Some(250.0), &mut CreationRandom::new(7)).unwrap();
            moon.position.value = DVec3::new(3.84e8, 0.0, 0.0);
            moon_id = Some(w.add_body(moon).unwrap());
        }
        step(&mut w, 60.0);
        for job in w.take_surface_frame().jobs {
            if let Some(req) = job.readback {
                pending.push((frame + lag, req));
            }
        }
        let (due, later): (Vec<_>, Vec<_>) = pending.into_iter().partition(|p| p.0 <= frame);
        pending = later;
        for (_, req) in due {
            w.give_surface_readback(req.id, &answer(&req, 290.0)).unwrap();
        }
        if let Some(t) = moon_id.and_then(|id| w.body(id)).and_then(|b| b.temperature) {
            seen.push(t.surface);
        }
    }
    seen
}

/// Every (join frame, lag) of the review's case and the Moon's temperatures from joining on.
fn joins(quirks: Quirks) -> Vec<(u32, u32, Vec<f32>)> {
    let mut out = Vec::new();
    for lag in 1..=3 {
        for join in 8..=13 {
            out.push((join, lag, moon_joining_a_running_grid(quirks, join, lag, join + 24)));
        }
    }
    out
}

#[test]
fn p1_a_body_joining_a_running_grid_reads_zero_kelvin_as_in_us() {
    // The review's case, US's behaviour (P1 kept): a sea-level answer resolved in the frame the Moon's tile is handed
    // out sets `ReadbackReceived` before `TemperatureSurface` is seeded, and the Moon reads 0 K until its first
    // surface answer. Where the first answer comes later, the `Atmosphere` branch's seed keeps its 250 K.
    let runs = joins(Quirks::universe_sandbox());
    assert!(runs.iter().any(|(_, _, seen)| seen.contains(&0.0)), "US shows 0 K in some joins");
    assert!(runs.iter().any(|(_, _, seen)| !seen.contains(&0.0)), "and not in others");
    for (join, lag, seen) in &runs {
        assert_eq!(seen[0], 250.0, "join {join}, lag {lag}");
        assert_eq!(*seen.last().unwrap(), 290.0, "join {join}, lag {lag}: the fake surface answer in the end");
    }
}

#[test]
fn p1_fix_keeps_the_seeded_temperature_until_the_first_surface_answer() {
    let quirks = Quirks { p1_sea_level_readback_zero_kelvin: true, ..Quirks::universe_sandbox() };
    for (join, lag, seen) in joins(quirks) {
        let first_answer = seen.iter().position(|&t| t == 290.0).unwrap_or_else(|| panic!("join {join}, lag {lag}: {seen:?}"));
        assert!(seen[..first_answer].iter().all(|&t| t == 250.0), "join {join}, lag {lag}: {seen:?}");
        assert!(seen[first_answer..].iter().all(|&t| t == 290.0), "join {join}, lag {lag}: {seen:?}");
    }
}

#[test]
fn p1_under_the_game_set_no_joining_body_reads_zero_kelvin() {
    // The review's case under `Quirks::game()` (P1, P2, P3 and the kernel fixes on together): in no join and lag does
    // the Moon read 0 K, and it ends on the fake surface answer.
    for (join, lag, seen) in joins(Quirks::game()) {
        assert!(seen.iter().all(|&t| t.is_finite() && t > 0.0), "join {join}, lag {lag}: {seen:?}");
        assert_eq!(*seen.last().unwrap(), 290.0, "join {join}, lag {lag}");
    }
}

/// Every job's `quirks` word over `frames` frames of Earth with a surface under `quirks` (the fake game answering every
/// readback a frame late), and how many of those jobs asked for a readback.
fn quirk_words(quirks: Quirks, frames: u32) -> (Vec<u32>, usize) {
    let mut w = UsWorld::new(grid_settings(256), quirks, 60.0);
    let earth = from_mass_and_radius("Earth", 5.97219e24, 6.371e6, None, Some(288.0), &mut CreationRandom::new(12345)).unwrap();
    w.add_body(earth).unwrap();
    let (mut words, mut readbacks) = (Vec::new(), 0);
    for _ in 0..frames {
        step(&mut w, 60.0);
        for job in w.take_surface_frame().jobs {
            words.push(job.constants.quirks());
            if let Some(req) = job.readback {
                readbacks += 1;
                w.give_surface_readback(req.id, &answer(&req, 290.0)).unwrap();
            }
        }
    }
    (words, readbacks)
}

#[test]
fn each_kernel_fix_reaches_every_job_from_the_worlds_quirks() {
    // The surface contract's `quirks` word (jobs.rs): each of its six bits comes from its own switch of the world's
    // `Quirks`, in every job the frame hands out, the readback chains' included.
    use crate::usim::surface::{
        QUIRK_T2_2_CRATER_CENTRE, QUIRK_T2_3_ATLAS_INDEX_GUARD, QUIRK_T2_7_BOILING_POINT, QUIRK_T2_7_JOINT_PHASE_CAP,
        QUIRK_T2_9_FLOW_LIMITER_GAS, QUIRK_T2_9_FLOW_LIMITER_LIQUID,
    };
    let bits: [(fn(&mut Quirks), u32); 6] = [
        (|q| q.t2_2_crater_centre_atan2 = true, QUIRK_T2_2_CRATER_CENTRE),
        (|q| q.t2_3_atlas_index_negative = true, QUIRK_T2_3_ATLAS_INDEX_GUARD),
        (|q| q.t2_7_phase_cap_overdraw = true, QUIRK_T2_7_JOINT_PHASE_CAP),
        (|q| q.t2_7_boiling_point_tc_clamp = true, QUIRK_T2_7_BOILING_POINT),
        (|q| q.t2_9_flow_limiter_liquid = true, QUIRK_T2_9_FLOW_LIMITER_LIQUID),
        (|q| q.t2_9_flow_limiter_gas = true, QUIRK_T2_9_FLOW_LIMITER_GAS),
    ];
    for (set, bit) in bits {
        let mut q = Quirks::universe_sandbox();
        set(&mut q);
        let (words, readbacks) = quirk_words(q, 6);
        assert!(!words.is_empty() && readbacks > 0, "bit {bit:#x}: jobs {}, readbacks {readbacks}", words.len());
        assert!(words.iter().all(|&w| w == bit), "bit {bit:#x}: {words:?}");
    }
    // US's set carries none; the game's set carries the five it switches on (not T2.7's boiling point).
    assert!(quirk_words(Quirks::universe_sandbox(), 6).0.iter().all(|&w| w == 0));
    let game = QUIRK_T2_2_CRATER_CENTRE
        | QUIRK_T2_3_ATLAS_INDEX_GUARD
        | QUIRK_T2_7_JOINT_PHASE_CAP
        | QUIRK_T2_9_FLOW_LIMITER_LIQUID
        | QUIRK_T2_9_FLOW_LIMITER_GAS;
    assert!(quirk_words(Quirks::game(), 6).0.iter().all(|&w| w == game));
}

#[test]
fn earth_hit_by_a_rock_with_a_fake_game() {
    let mut w = UsWorld::new(grid_settings(256), Quirks::universe_sandbox(), 60.0);
    let mut earth = from_mass_and_radius("Earth", 5.97219e24, 6.371e6, None, Some(288.0), &mut CreationRandom::new(12345)).unwrap();
    earth.managed.as_mut().unwrap().surface_grid.elevation_to_radius_ratio = 0.0032961858;
    let earth_id = w.add_body(earth).unwrap();
    let mut r = rock(25_000.0, RockMix::Rock, true, Some(250.0)).unwrap();
    r.position.value = DVec3::new(6.371e6 + 3.0e5, 0.0, 0.0);
    r.velocity.value = DVec3::new(-2.0e4, 0.0, 0.0);
    w.add_body(r).unwrap();

    // (frame due, request, whether it is a surface-temperature request, the value answered)
    let mut pending: Vec<(u32, ReadbackRequest, bool, f32)> = Vec::new();
    let mut answered_surface: Vec<(u32, f32)> = Vec::new();
    let mut impact_frames = 0;
    let mut first_impact_order_checked = false;
    for frame in 1..=40u32 {
        step(&mut w, 60.0);
        let atlas = w.surface_atlas();
        let jobs = w.take_surface_frame().jobs;
        let mut use_lapse = false;
        for job in &jobs {
            check_job(job, &atlas);
            if let Constants::SelectChannel(c) = job.constants {
                use_lapse = c.use_lapse == 1;
            }
            if let Some(req) = &job.readback {
                let surface = req.kind == ReadbackKind::Temperature && use_lapse;
                pending.push((frame + 2, req.clone(), surface, 300.0 + frame as f32));
            }
        }
        let kernels: Vec<Kernel> = jobs.iter().map(|j| j.kernel).collect();
        if kernels.contains(&Kernel::ImpactArea) {
            impact_frames += 1;
            if !first_impact_order_checked {
                // SI §4: GPU order = system order: the reactive group's kernels, then the material and AdvanceSim chain,
                // then the readback reductions.
                let at = |k: Kernel| kernels.iter().position(|&x| x == k).unwrap();
                assert!(at(Kernel::ImpactArea) + 1 == at(Kernel::ImpactInfluence));
                assert!(at(Kernel::ImpactInfluence) < at(Kernel::CombineMaterials));
                assert!(at(Kernel::CombineMaterials) < at(Kernel::ComputeNormals));
                if let Some(first_reduction) = kernels.iter().position(|&k| is_reduction(k)) {
                    assert!(at(Kernel::ComputeNormals) < first_reduction);
                    assert!(kernels[first_reduction..].iter().all(|&k| is_reduction(k)));
                }
                first_impact_order_checked = true;
            }
        }
        // One request of each kind in flight.
        for kind in [ReadbackKind::Temperature, ReadbackKind::Elevation, ReadbackKind::SeaLevel, ReadbackKind::MaterialSums] {
            assert!(pending.iter().filter(|p| p.1.kind == kind).count() <= 1, "frame {frame}: {kind:?}");
        }
        // The fake game: what is due arrives now, before the next step.
        let (due, later): (Vec<_>, Vec<_>) = pending.into_iter().partition(|p| p.0 <= frame);
        pending = later;
        for (_, req, surface, value) in due {
            w.give_surface_readback(req.id, &answer(&req, value)).unwrap();
            assert!(w.give_surface_readback(req.id, &answer(&req, value)).is_err(), "answered once");
            if surface {
                answered_surface.push((frame, value));
            }
        }
        assert!(w.bodies().all(|(_, b)| b.position.value.is_finite()));
    }
    assert!(impact_frames > 0, "the rock hit");
    assert!(first_impact_order_checked);
    // The body's temperature comes from the fake readbacks: the last surface answer given at least two frames before
    // the end has been resolved (next frame's readback group) and copied (the frame after's temperature system).
    // The temperature system runs before the surface group, so the body shows the answer resolved a frame earlier
    // or the current one.
    let &(_, last) = answered_surface.iter().rev().find(|(f, _)| *f <= 38).expect("a surface readback was answered");
    let earth = w.body(earth_id).unwrap();
    let s = earth.surface.unwrap();
    assert!(s.readback_received);
    let t = earth.temperature.unwrap().surface;
    assert!(answered_surface.iter().any(|&(_, v)| v == t), "{t} is a fake answer, not the single-point step");
    assert!(answered_surface.iter().any(|&(_, v)| v == s.temperature_surface.z));
    assert!(t >= last && t <= s.temperature_surface.z, "{last} <= {t} <= {}", s.temperature_surface.z);
    assert!(s.elevation.y > 0.0, "the elevation readback resolved");
}
