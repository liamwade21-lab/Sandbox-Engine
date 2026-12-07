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
    world_with(res, settings, Quirks::universe_sandbox(), speed)
}

fn world_with(res: u32, settings: Settings, quirks: Quirks, speed: f64) -> Result<UsWorld, String> {
    let mut w = UsWorld::new(settings, quirks, speed);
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

/// One frame of a recorded scene replayed with the grid on ([`replay`]): Earth's surface temperature, ours and the
/// recording's, the fragments born so far in ours, and a line with the rest (sea level, surface materials, mass).
#[cfg(test)]
pub(super) struct ReplayFrame {
    pub frame: usize,
    pub ours: f32,
    pub recorded: Option<f32>,
    pub births: usize,
    pub line: String,
}

/// A recorded scene: its `frames.csv` (of the decompile's `runtime/captures*`), the frame whose bodies it starts from
/// (every body alive then), the speed it runs at from there (s/s at 60 frames a second) and how many frames.
#[cfg(test)]
pub(super) struct Scene<'a> {
    pub frames_csv: &'a str,
    pub start: usize,
    pub speed: f64,
    pub frames: usize,
}

/// A recorded scene replayed with the grid on, at US's atlas for an 8 GB card, under `quirks`: Earth's numbers by
/// frame beside the recording's. Every body alive at `scene.start` is made from its row there (mass, radius,
/// composition, place, velocity, spin, surface temperature); Earth's elevation is US's own seeding with no height map
/// (Unity's grey: a flat tile), where US's Earth has its relief and the game's its terrain. The recording's frame
/// `start + f` is the replay's `f + 1`th step (frame 0 is after the load's first steps, golden-traces §2).
#[cfg(test)]
pub(super) fn replay(t: &mut Tester, scene: &Scene, quirks: Quirks) -> Result<Vec<ReplayFrame>, String> {
    fresh(t)?;
    let rows: Vec<Vec<String>> = scene.frames_csv.lines().skip(1).map(|l| l.split(',').map(str::to_string).collect()).collect();
    let field = |r: &Vec<String>, k: usize| r[k].parse::<f64>().map_err(|e| format!("{e}: {}", r[k]));
    let comp = |r: &Vec<String>| -> Vec<(i32, f64)> {
        r[22].split(';').filter_map(|p| p.split_once(':')).filter_map(|(m, v)| Some((m.parse().ok()?, v.parse().ok()?))).collect()
    };
    let settings = Settings { enable_fragments: true, enable_heating: true, enable_phases: true, ..Settings::default() };
    let mut w = world_with(2048, settings, quirks, scene.speed)?;
    let mut ids = Vec::new();
    let start = scene.start.to_string();
    for r in rows.iter().filter(|r| r[0] == start && r[23] == "1") {
        let mut b = from_known_composition(field(r, 8)?, field(r, 9)?, &comp(r), None, Some(field(r, 21)? as f32)).map_err(|e| e.to_string())?;
        b.position.value = DVec3::new(field(r, 11)?, field(r, 12)?, field(r, 13)?);
        b.velocity.value = DVec3::new(field(r, 14)?, field(r, 15)?, field(r, 16)?);
        b.angular_velocity.value = DVec3::new(field(r, 17)?, field(r, 18)?, field(r, 19)?);
        ids.push((r[7].clone(), w.add_body(b).map_err(|e| e.to_string())?));
    }
    let earth = ids.iter().find(|(n, _)| n == "Earth").map(|x| x.1).ok_or("no Earth at the start")?;
    let recorded: std::collections::HashMap<usize, &Vec<String>> =
        rows.iter().filter(|r| r[7] == "Earth").filter_map(|r| Some((r[0].parse().ok()?, r))).collect();
    let mut born: std::collections::HashSet<BodyId> = std::collections::HashSet::new();
    let mut out = Vec::new();
    for f in (scene.start..).take(scene.frames) {
        drive_at(t, &mut w, 1, scene.speed)?;
        born.extend(w.bodies().map(|(id, _)| id).filter(|id| !ids.iter().any(|x| x.1 == *id)));
        let Some(b) = w.body(earth) else {
            out.push(ReplayFrame { frame: f, ours: f32::NAN, recorded: None, births: born.len(), line: format!("frame {f}: Earth is gone") });
            break;
        };
        let ours_t = b.temperature.map_or(f32::NAN, |x| x.surface);
        let ours = |m: i32| mass_of(b, m);
        let sea = b.surface.map_or(f32::NAN, |s| s.sea_level);
        let r = recorded.get(&f);
        let line = match r {
            Some(r) => {
                let theirs: Vec<(i32, f64)> = comp(r);
                let theirs = |m: i32| theirs.iter().filter(|x| x.0 == m).map(|x| x.1).sum::<f64>();
                format!(
                    "frame {f}: Earth surface {ours_t:.2} K (recorded {}), sea level {sea:.1} m (not recorded), water {:.6e} kg ({:.6e}), N2 {:.6e} ({:.6e}), O2 {:.6e} ({:.6e}), CO2 {:.6e} ({:.6e}), mass {:.10e} ({}), {} births",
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
                    r[8],
                    born.len()
                )
            }
            None => format!("frame {f}: Earth surface {ours_t:.2} K, sea level {sea:.1} m (no recorded row), {} births", born.len()),
        };
        let recorded_t = r.and_then(|r| r[21].parse::<f32>().ok());
        out.push(ReplayFrame { frame: f, ours: ours_t, recorded: recorded_t, births: born.len(), line });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::gpu_tester;
    use super::*;

    fn frames_csv(path: &str) -> String {
        let root = std::env::var("US_DECOMP").unwrap_or_else(|_| "C:/Users/liamw/Desktop/us decomp".to_string());
        std::fs::read_to_string(format!("{root}/runtime/{path}")).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    /// The recorded scene R6b (`R6/R6b_asteroid10km_30kms`, R3e again with readback logging: Earth hit at 30 km/s by a
    /// body of 9.7396e14 kg and 11,100 m at frame 59-60) replayed with the grid on ([`replay`]; needs a Vulkan GPU with
    /// 2 GB free and the decompile: `US_DECOMP`, default `C:/Users/liamw/Desktop/us decomp`). Prints Earth's numbers.
    #[test]
    #[ignore]
    fn r6b_replay_with_the_grid() {
        let csv = frames_csv("captures/R6/R6b_asteroid10km_30kms/frames.csv");
        gpu_tester(2048, |t| {
            let watch = [0usize, 1, 2, 5, 10, 30, 58, 59, 60, 62, 65, 70, 80, 100, 150, 180, 240, 300, 400, 500, 599];
            for f in replay(t, &Scene { frames_csv: &csv, start: 0, speed: 600.0, frames: 600 }, Quirks::universe_sandbox()).expect("the replay").iter().filter(|f| watch.contains(&f.frame)) {
                println!("{}", f.line);
            }
        });
    }

    /// The recorded scene R3b (`R3b_earth_moon_10kms_headon`: the Moon into Earth head-on at 10 km/s, contact at frame
    /// 60) replayed with the grid on ([`replay`]): the real kernels' surface temperature, through the readbacks, held
    /// to the recording's over all 600 frames under US's quirks, and printed beside it under the game's set (whose
    /// fixes are meant to differ from US; measured 2026-12-07: 8 % cooler on the plateau, 1,465 births). Needs what
    /// `r6b_replay_with_the_grid` needs; about 10 s.
    ///
    /// The bound is US against itself: R5 is the same scene recorded at another launch position (other entity ids,
    /// other fragments), and Earth's surface temperature in R5 and R3b differs by up to 6.6 % (rel, frame 102) while it
    /// heats (frames 100-299) and 2.4 % (frame 595) on the plateau (300-599). A port with its own ids and fragments and
    /// a flat tile cannot be held closer than US holds itself; the rows are held at that × 1.5 (the core's interim rule),
    /// 10 % and 3.6 % (measured 7.9 % and 1.8 %). Frames 60-99, the contact itself, swing by 9 % in US against itself
    /// and are not held; the births are (±3 % of US's 1,595, golden-traces §4, and none after frame 300: US's last is at
    /// frame 186; measured 1,602, the last by frame 200). What it catches: the final review's hot run (Earth at 2,440 K
    /// where US has 1,789 K, 36 % over) fails every plateau frame.
    #[test]
    #[ignore]
    fn r3b_replay_with_the_grid_holds_the_surface_temperature() {
        let csv = frames_csv("captures2/R3b_earth_moon_10kms_headon/frames.csv");
        gpu_tester(2048, |t| {
            for (name, quirks, held) in [("US's quirks", Quirks::universe_sandbox(), true), ("the game's", Quirks::game(), false)] {
                let frames = replay(t, &Scene { frames_csv: &csv, start: 0, speed: 600.0, frames: 600 }, quirks).expect("the replay");
                let mut worst = [(0.0f64, 0usize); 2];
                for f in &frames {
                    let Some(rec) = f.recorded else { continue };
                    let rel = f64::from((f.ours - rec).abs() / f.ours.max(rec));
                    let range = match f.frame {
                        100..=299 => 0,
                        300.. => 1,
                        _ => continue,
                    };
                    if !(rel <= worst[range].0) {
                        worst[range] = (rel, f.frame);
                    }
                    if f.frame % 50 == 0 {
                        println!("{name}: {}", f.line);
                    }
                }
                let births = |f: usize| frames.get(f).map_or(0, |x| x.births);
                println!(
                    "{name}: worst rel 100-299 {:.4} (frame {}), 300-599 {:.4} (frame {}); births {} by frame 186, {} by 300, {} by 599 (US 1,595, all by frame 186)",
                    worst[0].0, worst[0].1, worst[1].0, worst[1].1, births(186), births(300), births(599)
                );
                if !held {
                    continue;
                }
                assert!(worst[0].0 <= 0.10 && worst[1].0 <= 0.036, "{name}: Earth's surface temperature parts from R3b's");
                assert!((births(599) as f64 - 1595.0).abs() <= 0.03 * 1595.0, "{name}: {} births where US has 1,595", births(599));
                assert_eq!(births(300), births(599), "{name}: births go on after frame 300");
            }
        });
    }
    /// The recorded scene R4a (`R4a_roche_any_test/seg0`: the Moon put in orbit 15,000 km from Earth's centre at frame
    /// 4, torn apart by tides; 18,000 s/s, 300 s a frame) replayed with the grid on ([`replay`]), under US's quirks and
    /// the game's. Prints only: it does not hold the recording's 281-284 K, and cannot as built. The bodies take the
    /// port's own ids, so the Moon's shedding stream (seeded from its id and the step count, frag §5.0) and with it
    /// every fragment differ from the recording's (the core matches R4a frame by frame only at the recorded ids:
    /// `acceptance/roche.rs`). Measured 2026-12-07: from frame 31 rocky fragments skim Earth for several frames;
    /// each such contact's `ImpactEvent` stays `Intersecting`, and US's `PrepareImpactDataJob` (SI §5.5) puts
    /// `0.1 · HeatingPower · AdvanceTime / (c · m_ej)` on every texel of a shock cap that grows by `ShockwaveSpeed ·
    /// AdvanceTime` a frame, with `HeatingPower` the event's whole energy over `2 r_s / v` (about 40 s): 20,000 to
    /// 34,000 K a frame over a hemisphere at 300 s a frame. Earth reads 5,000 K under US's quirks and 720 K under the
    /// game's, where US's own fragments never skimmed (its fragment 168 passes 123 to 1,021 km inside Earth at frames
    /// 60, 90 and 120 without a contact).
    #[test]
    #[ignore]
    fn r4a_replay_with_the_grid() {
        let csv = frames_csv("captures2/R4a_roche_any_test/seg0/frames.csv");
        gpu_tester(2048, |t| {
            for (name, quirks) in [("US's quirks", Quirks::universe_sandbox()), ("the game's", Quirks::game())] {
                let frames = replay(t, &Scene { frames_csv: &csv, start: 4, speed: 18000.0, frames: 121 }, quirks).expect("the replay");
                for f in frames.iter().filter(|f| f.frame % 10 == 0 || f.frame < 12) {
                    println!("{name}: {}", f.line);
                }
            }
        });
    }
}
