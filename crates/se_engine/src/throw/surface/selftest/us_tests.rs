//! US's own self-tests that are kernel runs (`runtime/captures/R7/selftests.csv`, which US passes exactly), reproduced
//! with the core's world and this game's kernels and readbacks in the loop: `LiquidDiffusionTest`, `GasDiffusionTest`
//! (its planet's volatiles made gas by an `InstantPhaseChange`) and `MaterialTransferTest`. Each compares the planet's
//! material masses (the core's buckets, which the material-sum readbacks set from the maps) before and after, within
//! US's relative 1e-6.

use bevy::math::DVec3;
use se_core::usim::materials::{CARBON_DIOXIDE, IRON, METHANE, NITROGEN, OXYGEN, SILICATE, SULFUR_DIOXIDE, WATER};
use se_core::usim::surface::records::{GpuInt, records_bytes};
use se_core::usim::surface::{Access, Constants, GridConstants, InstantPhaseChange, Kernel, Map, PhaseEnum};
use se_core::usim::{Body, BodyId, FrameInput, Quirks, Settings, SubstepBudget, Tags, UsWorld, from_known_composition};

use super::super::atlas::Roles;
use super::{Check, RES, Tester, compare, job, with_buffer, with_texture};

/// US's speed for a new simulation: one day per real second (arch §5.9), at 60 frames a second.
const SPEED: f64 = 86400.0;

/// Every simulated map of the self-test atlas cleared and the roles back to the start, as a fresh set.
pub(super) fn fresh(t: &mut Tester) -> Result<(), String> {
    t.roles = Roles::identity(4);
    let domain = t.domain();
    let all = [Map::Datamap, Map::TempSurface, Map::LiquidFlow, Map::GasFlow, Map::AccumulatedPhase, Map::Material(0), Map::Material(1), Map::Material(2), Map::Material(3)];
    let mut jobs = Vec::new();
    for four in all.chunks(4) {
        let c = Constants::Grid(GridConstants { grid_size: 1.0, tile_size: [domain[0] as f32, domain[1] as f32], quirks: 0 });
        let mut j = job(Kernel::ClearData, c, [domain[0] / 8, domain[1] / 8, 1]);
        j = with_buffer(j, "indexBuffer", records_bytes(&[GpuInt { value: 0 }]));
        for (k, name) in ["map0", "map1", "map2", "map3"].iter().enumerate() {
            j = with_texture(j, name, four.get(k).copied().unwrap_or(Map::Black), Access::ReadWrite, domain);
        }
        jobs.push(j);
    }
    t.run(&jobs)?;
    let _ = t.inbox.take_for(0, 1);
    Ok(())
}

/// A world at the self-test atlas's size with the grid on, US's settings with heating, fragments and phases off (the
/// tests' own settings).
fn world() -> Result<UsWorld, String> {
    let settings = Settings { enable_heating: false, enable_fragments: false, enable_phases: false, ..Settings::default() };
    world_at(RES, settings, SPEED)
}

pub(super) fn world_at(res: u32, settings: Settings, speed: f64) -> Result<UsWorld, String> {
    let mut w = UsWorld::new(settings, Quirks::universe_sandbox(), speed);
    w.set_surface_resolution(res as i32).map_err(|e| e.to_string())?;
    w.set_surface_grid(true).map_err(|e| e.to_string())?;
    Ok(w)
}

/// Frames of the world with its jobs run on this GPU and its readbacks given back before the next step.
fn drive(t: &mut Tester, w: &mut UsWorld, frames: usize) -> Result<(), String> {
    drive_at(t, w, frames, SPEED)
}

pub(super) fn drive_at(t: &mut Tester, w: &mut UsWorld, frames: usize, speed: f64) -> Result<(), String> {
    for _ in 0..frames {
        let dt = 1.0 / 60.0;
        w.step_frame(FrameInput { delta_time: dt, smooth_delta_time: dt, speed, budget: SubstepBudget::Unbudgeted, fps: 60.0, tick_count: 0 });
        let jobs = w.take_surface_frame().jobs;
        if !jobs.is_empty() {
            t.run(&jobs)?;
        }
        for (id, data) in t.inbox.take_for(0, 1) {
            let _ = w.give_surface_readback(id, &data);
        }
    }
    Ok(())
}

fn mass_of(b: &Body, material: i32) -> f64 {
    b.material_buckets.iter().filter(|k| k.material_id == material).map(|k| k.mass).sum()
}

/// `MaterialsSimulations.DiffusionTestPlanet`: Earth's mass of 20 % iron and 80 % silicate, 300 K, with 8.4e18 kg of
/// sulfur dioxide, 7e18 of methane and 5.6e18 each of water and carbon dioxide.
const VOLATILES: [(i32, f64); 4] = [(SULFUR_DIOXIDE, 8.4e18), (METHANE, 7e18), (WATER, 5.6e18), (CARBON_DIOXIDE, 5.6e18)];

fn diffusion_test(t: &mut Tester, name: &str, gas: bool) -> Result<Vec<Check>, String> {
    fresh(t)?;
    let mut w = world()?;
    let rocky = 5.97219e24;
    let mut buckets = vec![(IRON, 0.2 * rocky), (SILICATE, 0.8 * rocky)];
    buckets.extend(VOLATILES);
    let mass: f64 = buckets.iter().map(|b| b.1).sum();
    let mut planet = from_known_composition(mass, 6.371e6, &buckets, None, Some(300.0)).map_err(|e| e.to_string())?;
    planet.tags.remove(Tags::DETERMINE_TUNING_FACTOR);
    if gas {
        // `SurfaceGrid.InstantPhaseToggle = PhaseEnum.Gas`: every slot all gas once the surface is ready.
        planet.surface_requests.instant_phase_change = Some(InstantPhaseChange { material_id: 0, phase: PhaseEnum::Gas, map_index: -2 });
    }
    let id = w.add_body(planet).map_err(|e| e.to_string())?;
    drive(t, &mut w, 1)?;
    let before: Vec<f64> = VOLATILES.iter().map(|&(m, _)| w.body(id).map_or(0.0, |b| mass_of(b, m))).collect();
    // About US's 347,040 s (`selftests.csv`).
    drive(t, &mut w, 240)?;
    let b = w.body(id).ok_or("the planet is gone")?;
    let after: Vec<f32> = VOLATILES.iter().map(|&(m, _)| mass_of(b, m) as f32).collect();
    let mut c = compare(&format!("{name} (R7): SO2, CH4, H2O, CO2 masses (kg) after 240 frames against before"), &after, &before, 1e-6);
    let tiles = w.surface_atlas().tiles.len();
    // The volatiles' share of gas (the buckets' phases, from the material sums): all of it after the gas test's
    // `InstantPhaseChange`.
    let gas_share: f64 = VOLATILES.iter().filter_map(|&(m, _)| b.material_buckets.iter().find(|k| k.material_id == m)).map(|k| f64::from(k.phases.z)).sum::<f64>() / 4.0;
    c.pass &= tiles == 1 && (!gas || gas_share > 0.999);
    c.got = format!("{} ({tiles} tile, gas share {gas_share:.4})", c.got);
    Ok(vec![c])
}

pub(super) fn liquid_diffusion_test(t: &mut Tester) -> Result<Vec<Check>, String> {
    diffusion_test(t, "LiquidDiffusionTest", false)
}

pub(super) fn gas_diffusion_test(t: &mut Tester) -> Result<Vec<Check>, String> {
    diffusion_test(t, "GasDiffusionTest", true)
}

/// `MaterialTransferTest` (R7_4; the core's `material_transfer_test` without the grid): a silicate planet of
/// 5.97219e24 kg and bodies of nitrogen, carbon dioxide, oxygen and water (0.25, 0.2, 0.15, 0.1 × 1.4e21 kg) at rest
/// 1.5 to 4.5 planet radii away; 77 frames later (the game's count) each material's mass in the planet is what fell
/// in, through `MaterialTransfer`'s deposits and the material sums read back.
pub(super) fn material_transfer_test(t: &mut Tester) -> Result<Vec<Check>, String> {
    fresh(t)?;
    let mut w = world()?;
    let made_of = |material: i32, mass: f64| -> Result<Body, String> {
        let radius = (3.0 * mass / (4.0 * std::f64::consts::PI * 2800.0)).cbrt();
        let mut b = from_known_composition(mass, radius, &[(material, mass)], None, None).map_err(|e| e.to_string())?;
        b.tags.remove(Tags::DETERMINE_TUNING_FACTOR);
        Ok(b)
    };
    let planet_body = made_of(SILICATE, 5.97219e24)?;
    let r = planet_body.radius.value;
    let planet = w.add_body(planet_body).map_err(|e| e.to_string())?;
    let falling = [(NITROGEN, 0.25), (CARBON_DIOXIDE, 0.2), (OXYGEN, 0.15), (WATER, 0.1)];
    let directions = [DVec3::X, DVec3::Y, DVec3::Z, DVec3::NEG_X];
    let mut others: Vec<BodyId> = Vec::new();
    for (i, (&(m, share), d)) in falling.iter().zip(directions).enumerate() {
        let mut b = made_of(m, share * 1.4e21)?;
        b.position.value = d * r * (1.5 + i as f64);
        others.push(w.add_body(b).map_err(|e| e.to_string())?);
    }
    drive(t, &mut w, 77)?;
    let fell = others.iter().all(|&id| w.body(id).is_none());
    let p = w.body(planet).ok_or("the planet is gone")?;
    let got: Vec<f32> = falling.iter().map(|&(m, _)| mass_of(p, m) as f32).collect();
    let want: Vec<f64> = falling.iter().map(|&(_, share)| share * 1.4e21).collect();
    let mut c = compare("MaterialTransferTest (R7): N2, CO2, O2, H2O masses in the planet (kg) after 77 frames", &got, &want, 1e-6);
    c.pass &= fell;
    c.got = format!("{}{}", c.got, if fell { "" } else { " (not all fell in)" });
    Ok(vec![c])
}

/// The recorded scene R6b (`runtime/captures/R6/R6b_asteroid10km_30kms`, R3e again with readback logging: Earth hit
/// at 30 km/s by a body of 9.7396e14 kg and 11,100 m at frame 59-60, 600 s/s) replayed with the grid on, at US's atlas
/// for an 8 GB card: Earth's surface temperature, sea level and surface materials by frame, beside the recording's.
/// Earth is made from the recording's frame 0 (mass, radius, composition, temperatures); its elevation is US's own
/// seeding with no heightmap (Unity's grey: flat), where US's Earth has its relief.
#[cfg(test)]
pub(super) fn r6b_replay(t: &mut Tester, frames_csv: &str) -> Result<Vec<String>, String> {
    fresh(t)?;
    let rows: Vec<Vec<String>> = frames_csv.lines().skip(1).map(|l| l.split(',').map(str::to_string).collect()).collect();
    let field = |r: &Vec<String>, k: usize| r[k].parse::<f64>().map_err(|e| format!("{e}: {}", r[k]));
    let comp = |r: &Vec<String>| -> Vec<(i32, f64)> {
        r[22].split(';').filter_map(|p| p.split_once(':')).filter_map(|(m, v)| Some((m.parse().ok()?, v.parse().ok()?))).collect()
    };
    let start: Vec<&Vec<String>> = rows.iter().filter(|r| r[0] == "0").collect();
    let mut w = world_at(2048, Settings { enable_fragments: true, enable_heating: true, enable_phases: true, ..Settings::default() }, 600.0)?;
    let mut ids = Vec::new();
    for r in &start {
        let mut b = from_known_composition(field(r, 8)?, field(r, 9)?, &comp(r), None, Some(field(r, 21)? as f32)).map_err(|e| e.to_string())?;
        b.position.value = DVec3::new(field(r, 11)?, field(r, 12)?, field(r, 13)?);
        b.velocity.value = DVec3::new(field(r, 14)?, field(r, 15)?, field(r, 16)?);
        ids.push((r[7].clone(), w.add_body(b).map_err(|e| e.to_string())?));
    }
    let earth = ids.iter().find(|(n, _)| n == "Earth").map(|x| x.1).ok_or("no Earth in frame 0")?;
    let recorded = |f: usize| rows.iter().find(|r| r[0] == f.to_string() && r[7] == "Earth");
    let watch = [0usize, 1, 2, 5, 10, 30, 58, 59, 60, 62, 65, 70, 80, 100, 150, 180, 240, 300, 400, 500, 599];
    let mut out = Vec::new();
    for f in 0..600usize {
        drive_at(t, &mut w, 1, 600.0)?;
        if !watch.contains(&f) {
            continue;
        }
        let Some(b) = w.body(earth) else {
            out.push(format!("frame {f}: Earth is gone"));
            break;
        };
        let ours = |m: i32| mass_of(b, m);
        let sea = b.surface.map_or(f32::NAN, |s| s.sea_level);
        let line = match recorded(f) {
            Some(r) => {
                let theirs: Vec<(i32, f64)> = comp(r);
                let theirs = |m: i32| theirs.iter().filter(|x| x.0 == m).map(|x| x.1).sum::<f64>();
                format!(
                    "frame {f}: Earth surface {:.2} K (recorded {}), sea level {sea:.1} m (not recorded), water {:.6e} kg ({:.6e}), N2 {:.6e} ({:.6e}), O2 {:.6e} ({:.6e}), CO2 {:.6e} ({:.6e}), mass {:.10e} ({})",
                    b.temperature.map_or(f32::NAN, |x| x.surface),
                    r[21],
                    ours(WATER),
                    theirs(WATER),
                    ours(NITROGEN),
                    theirs(NITROGEN),
                    ours(OXYGEN),
                    theirs(OXYGEN),
                    ours(CARBON_DIOXIDE),
                    theirs(CARBON_DIOXIDE),
                    b.mass.value,
                    r[8]
                )
            }
            None => format!("frame {f}: Earth surface {:.2} K, sea level {sea:.1} m (no recorded row)", b.temperature.map_or(f32::NAN, |x| x.surface)),
        };
        out.push(line);
    }
    Ok(out)
}
