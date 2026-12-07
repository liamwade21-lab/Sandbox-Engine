//! The P5c kernels' checks (`throw selftest`): each against the worked values the specs and FR print where they exist
//! (STF §8's phase side, FR T2.7's overdraw and boiling-point tables, FR T2.9's limiter, SI §5.7's deposited volume),
//! and otherwise against the kernel's own formula on the CPU in f32 at a few texels, or a conservation law the spec
//! states.

use bevy::render::render_resource::*;
use se_core::usim::materials::{self, CARBON_DIOXIDE, WATER};
use se_core::usim::surface::records::{
    GpuFloat3, GpuFloat4, GpuInt, GpuMaterialTransfer, GpuRamPressure, GpuVolumeChange, IndexEntry, PerObjectData, material_params_gpu_bytes,
    records_bytes,
};
use se_core::usim::surface::{
    Access, Constants, FlowConstants, GpuJob, Kernel, Map, MapOffsetConstants, PhaseChangeConstants, PhaseColorsConstants,
    QUIRK_T2_3_ATLAS_INDEX_GUARD, QUIRK_T2_7_BOILING_POINT, QUIRK_T2_7_JOINT_PHASE_CAP, QUIRK_T2_9_FLOW_LIMITER_GAS,
    QUIRK_T2_9_FLOW_LIMITER_LIQUID, ReplaceMaterialConstants,
};

use super::super::atlas::Tex;
use super::super::readback::row_pitch;
use super::{Check, G, TS, Tester, compare, grid, job, tile_groups, with_buffer, with_texture};

const R_EARTH: f32 = 6.371e6;
const ER: f32 = 12742.0;

fn maps4(mut j: GpuJob, size: [u32; 2]) -> GpuJob {
    for (k, name) in ["map0", "map1", "map2", "map3"].iter().enumerate() {
        j = with_texture(j, name, Map::Material(k as u8), Access::ReadWrite, size);
    }
    j
}

fn offset_constants(offset: f32) -> Constants {
    Constants::MapOffset(MapOffsetConstants { grid_size: G as f32, tile_size: [TS[0] as f32, TS[1] as f32], map_index_offset: offset, quirks: 0 })
}

/// A tile row's solid angle as the kernels compute it (`band_area`, f32 on the CPU).
fn band_area(row: u32) -> f32 {
    let (dlon, dlat) = (std::f32::consts::TAU / TS[0] as f32, std::f32::consts::PI / TS[1] as f32);
    let j = row as f32;
    dlon * ((j * dlat + std::f32::consts::FRAC_PI_2).sin() + (-((j * dlat + dlat) + std::f32::consts::FRAC_PI_2)).sin()).abs()
}

/// Per-object data for tile 0 (and the three others alike).
fn pods(o: PerObjectData) -> Vec<u8> {
    records_bytes(&[o; 4])
}

fn earth(gravity: f32) -> PerObjectData {
    PerObjectData { radius: R_EARTH, surface_gravity: gravity, elevation_range: ER, material_flags: 1, ..Default::default() }
}

/// A tile of `f(i, j)` over tile `a` of `map`.
fn paint(t: &mut Tester, map: Map, a: i32, f: &dyn Fn(u32, u32) -> [f32; 4]) -> Result<(), String> {
    let texels: Vec<[f32; 4]> = (0..TS[1]).flat_map(|j| (0..TS[0]).map(move |i| (i, j))).map(|(i, j)| f(i, j)).collect();
    t.seed(map, a, G, TS, texels)
}

/// Every texel of tile 0 of `map` (row by row).
fn tile0(t: &Tester, map: Map) -> Vec<[f32; 4]> {
    let role = super::atlas::role_of(map, 4).expect("an atlas map");
    t.read(Tex::Map(t.roles.0[role]), [0, 0], TS, 4).chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect()
}

/// `ClearFlow` clears a tile's liquid flow (`d.y > 0`) and keeps its gas flow; `ScaleFlow` scales them; with FR T2.3's
/// bit a record outside the grid is skipped.
pub(super) fn clear_and_scale_flow(t: &mut Tester) -> Result<Vec<Check>, String> {
    t.fill(Map::LiquidFlow, 1, [1.0, 2.0, 3.0, 4.0])?;
    t.fill(Map::GasFlow, 1, [5.0, 6.0, 7.0, 8.0])?;
    let domain = t.domain();
    let flow_job = |kernel, rec: [f32; 4], quirks| {
        let mut j = job(kernel, Constants::Grid(grid(quirks)), tile_groups(TS, 1));
        j = with_buffer(j, "dataBuffer", records_bytes(&[GpuFloat4 { value: rec }]));
        j = with_texture(j, "liquidFlowMap", Map::LiquidFlow, Access::ReadWrite, domain);
        with_texture(j, "gasFlowMap", Map::GasFlow, Access::ReadWrite, domain)
    };
    let jobs = [flow_job(Kernel::ClearFlow, [1.0, 1.0, 0.0, 0.0], 0), flow_job(Kernel::ScaleFlow, [1.0, 0.0, 0.5, 0.0], 0)];
    t.run(&jobs)?;
    let mut got = t.texel(Map::LiquidFlow, 1, 10, 10).to_vec();
    got.extend(t.texel(Map::GasFlow, 1, 10, 10));
    let mut out = vec![compare("ClearFlow then ScaleFlow: tile 1's liquid and gas flow at (10, 10)", &got, &[0.0, 0.0, 0.0, 0.0, 2.5, 3.0, 3.5, 4.0], 0.0)];
    t.run(&[flow_job(Kernel::ClearFlow, [7.0, 0.0, 1.0, 0.0], QUIRK_T2_3_ATLAS_INDEX_GUARD)])?;
    out.push(compare("ClearFlow: FR T2.3's bit skips atlas index 7 of a 2×2 grid", &t.texel(Map::GasFlow, 1, 10, 10), &[2.5, 3.0, 3.5, 4.0], 0.0));
    Ok(out)
}

/// `ReplaceMaterial`: the record whose `(value_1, value_2)` is `_MapIndexPair` adds map0 into map1 and clears map0.
pub(super) fn replace_material(t: &mut Tester) -> Result<Vec<Check>, String> {
    t.fill(Map::Material(0), 0, [1.0, 2.0, 3.0, 4.0])?;
    t.fill(Map::Material(1), 0, [10.0, 20.0, 30.0, 40.0])?;
    let c = Constants::ReplaceMaterial(ReplaceMaterialConstants {
        grid_size: G as f32,
        tile_size: [TS[0] as f32, TS[1] as f32],
        map_index_pair: [0.0, 1.0],
        quirks: 0,
    });
    let mut j = job(Kernel::ReplaceMaterial, c, tile_groups(TS, 1));
    j = with_buffer(j, "indexBuffer", records_bytes(&[IndexEntry { atlas_index: 0, start: 0, count: 2 }]));
    j = with_buffer(j, "dataBuffer", records_bytes(&[GpuFloat3 { value: [0.0, 5.0, 5.0] }, GpuFloat3 { value: [0.0, 0.0, 1.0] }]));
    j = with_texture(j, "map0", Map::Material(0), Access::ReadWrite, t.domain());
    j = with_texture(j, "map1", Map::Material(1), Access::ReadWrite, t.domain());
    t.run(&[j])?;
    let mut got = t.texel(Map::Material(0), 0, 33, 44).to_vec();
    got.extend(t.texel(Map::Material(1), 0, 33, 44));
    Ok(vec![compare("ReplaceMaterial: map0 cleared, map1 = map0 + map1 (one matching record of two)", &got, &[0.0, 0.0, 0.0, 0.0, 11.0, 22.0, 33.0, 44.0], 0.0)])
}

/// `RedistributeGas`: the record's slot gets the pressure in y, x z w kept.
pub(super) fn redistribute_gas(t: &mut Tester) -> Result<Vec<Check>, String> {
    t.fill(Map::Material(2), 0, [1.0, 2.0, 3.0, 4.0])?;
    let mut j = job(Kernel::RedistributeGas, offset_constants(0.0), tile_groups(TS, 1));
    j = with_buffer(j, "indexBuffer", records_bytes(&[IndexEntry { atlas_index: 0, start: 0, count: 1 }]));
    j = with_buffer(j, "dataBuffer", records_bytes(&[GpuFloat3 { value: [0.0, 2.0, 1234.5] }]));
    t.run(&[maps4(j, t.domain())])?;
    Ok(vec![compare("RedistributeGas: slot 2 at (7, 300)", &t.texel(Map::Material(2), 0, 7, 300), &[1.0, 1234.5, 3.0, 4.0], 0.0)])
}

/// `ChangeSeaLevel` (STF §5.6.1): liquid `max(level − elevation, 0)·|fill|`, a negative fill clearing gas, solid, snow.
pub(super) fn change_sea_level(t: &mut Tester) -> Result<Vec<Check>, String> {
    paint(t, Map::Datamap, 0, &|i, _| [288.0, if i < 512 { 0.3 } else { 0.8 }, 0.0, 0.0])?;
    t.fill(Map::Material(1), 0, [0.1, 500.0, 0.2, 0.05])?;
    t.fill(Map::Material(2), 0, [0.1, 500.0, 0.2, 0.05])?;
    let mut j = job(Kernel::ChangeSeaLevel, offset_constants(0.0), tile_groups(TS, 1));
    j = with_buffer(j, "indexBuffer", records_bytes(&[IndexEntry { atlas_index: 0, start: 0, count: 2 }]));
    j = with_buffer(j, "dataBuffer", records_bytes(&[GpuFloat4 { value: [0.0, 1.0, 0.6, -0.5] }, GpuFloat4 { value: [0.0, 2.0, 0.6, 1.0] }]));
    j = with_texture(j, "datamap", Map::Datamap, Access::Read, t.domain());
    t.run(&[maps4(j, t.domain())])?;
    let mut got = t.texel(Map::Material(1), 0, 100, 100).to_vec();
    got.extend(t.texel(Map::Material(1), 0, 700, 100));
    got.extend(t.texel(Map::Material(2), 0, 100, 100));
    let low = f64::from((0.6f32 - 0.3).max(0.0) * 0.5);
    let full = f64::from((0.6f32 - 0.3).max(0.0));
    Ok(vec![compare(
        "ChangeSeaLevel: a claimed slot below and above the level, then a kept one (x y z w each)",
        &got,
        &[low, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, full, 500.0, f64::from(0.2f32), f64::from(0.05f32)],
        0.0,
    )])
}

/// `ChangeMaterialVolume` (SI §5.8): mode 0 sets, mode 1 scales or sets (|value| for a negative one; w only while
/// value.x ≠ 0), mode 2 turns the gas into `g·y/(cell area·R²)`.
pub(super) fn change_material_volume(t: &mut Tester) -> Result<Vec<Check>, String> {
    let m = [0.2f32, 1000.0, 0.4, 0.7];
    for k in 0..4 {
        t.fill(Map::Material(k), 0, m)?;
    }
    let rec = |mode: f32, slot: f32, value: [f32; 3]| GpuVolumeChange { mode, index: [0.0, slot], value };
    let records = [rec(0.0, 0.0, [0.5, 6.0, 7.0]), rec(1.0, 1.0, [2.0, -3.0, 0.5]), rec(1.0, 2.0, [0.0, 1.0, 1.0]), rec(2.0, 3.0, [0.0; 3])];
    let mut j = job(Kernel::ChangeMaterialVolume, offset_constants(0.0), tile_groups(TS, 1));
    j = with_buffer(j, "indexBuffer", records_bytes(&[IndexEntry { atlas_index: 0, start: 0, count: 4 }]));
    j = with_buffer(j, "dataBuffer", records_bytes(&records));
    j = with_buffer(j, "perObjectData", pods(earth(9.8)));
    t.run(&[maps4(j, t.domain())])?;
    let row = 300u32;
    let mut got = Vec::new();
    for k in 0..4 {
        got.extend(t.texel(Map::Material(k), 0, 40, row));
    }
    let gas = 9.8f32 * m[1] / (band_area(row) * (R_EARTH * R_EARTH));
    let want: Vec<f64> = [[0.5, 6.0, 7.0, 0.7], [0.4, 3.0, 0.2, 0.7], [0.0, 1000.0, 0.4, 0.0], [0.2, gas, 0.4, 0.7]].iter().flatten().map(|&v| f64::from(v)).collect();
    Ok(vec![compare("ChangeMaterialVolume: modes 0, 1 (scale, set), 1 (value.x = 0), 2 at (40, 300) of slots 0-3", &got, &want, 2e-5)])
}

/// `MaterialTransfer` (SI §5.7): the lens's centre is `1.5·value`, and `Σ x·dΩ ≈ value·π·R²` (the spec's
/// "approximately": a lens 16 texels wide on this grid); slots without a value are untouched.
pub(super) fn material_transfer(t: &mut Tester) -> Result<Vec<Check>, String> {
    for k in 0..4 {
        t.fill(Map::Material(k), 0, [0.0; 4])?;
    }
    let (ci, cj, rr) = (300u32, 200u32, 0.05f32);
    let mut rec = GpuMaterialTransfer { position: [ci as f32 / TS[0] as f32, cj as f32 / TS[1] as f32], atlas_index: 0.0, radius: rr, ..Default::default() };
    rec.mat_radius[0] = rr;
    rec.mat_value[0] = 0.01;
    rec.mat_radius[2] = rr;
    rec.mat_value[2] = 0.02;
    let mut j = job(Kernel::MaterialTransfer, offset_constants(0.0), tile_groups(TS, 1));
    j = with_buffer(j, "indexBuffer", records_bytes(&[IndexEntry { atlas_index: 0, start: 0, count: 1 }]));
    j = with_buffer(j, "dataBuffer", records_bytes(&[rec]));
    t.run(&[maps4(j, t.domain())])?;
    let centre = [t.texel(Map::Material(0), 0, ci, cj)[0], t.texel(Map::Material(2), 0, ci, cj)[0]];
    let mut out = vec![compare("MaterialTransfer: the lens's centre in slots 0 and 2 (1.5·value)", &centre, &[f64::from(0.01f32 * 1.5), f64::from(0.02f32 * 1.5)], 0.0)];
    let volume = |map| -> f64 { tile0(t, map).iter().enumerate().map(|(k, v)| f64::from(v[0]) * f64::from(band_area(k as u32 / TS[0]))).sum() };
    let (v0, v1, v2) = (volume(Map::Material(0)), volume(Map::Material(1)), volume(Map::Material(2)));
    let lens = |value: f64| value * std::f64::consts::PI * f64::from(rr) * f64::from(rr);
    out.push(compare("MaterialTransfer: Σ x·dΩ of slots 0, 1, 2 against value·π·R² (SI §5.7, approximately)", &[v0 as f32, v1 as f32, v2 as f32], &[lens(0.01), 0.0, lens(0.02)], 0.03));
    Ok(out)
}

/// `RamPressure` (STF §5.2.5) against its formula at the impact's facing point and two others.
pub(super) fn ram_pressure(t: &mut Tester) -> Result<Vec<Check>, String> {
    t.fill(Map::Datamap, 0, [300.0, 0.5, 0.0, 0.0])?;
    // Coming from −Z: the cells facing it (n·direction < 0.5) are lit.
    let rec = GpuRamPressure { direction: [0.0, 0.0, -1.0], motion: [0.0, 300.0, 1000.0], atlas_index: 0.0, temperature_change: 2.0, distance_to_atmosphere: 0.5, radius: 1.0 };
    let mut j = job(Kernel::RamPressure, Constants::Grid(grid(0)), tile_groups(TS, 1));
    j = with_buffer(j, "indexBuffer", records_bytes(&[IndexEntry { atlas_index: 0, start: 0, count: 1 }]));
    j = with_buffer(j, "dataBuffer", records_bytes(&[rec]));
    j = with_texture(j, "datamap", Map::Datamap, Access::ReadWrite, t.domain());
    t.run(&[j])?;
    let mut got = Vec::new();
    let mut want = Vec::new();
    for (i, jj) in [(512u32, 256u32), (600, 300), (900, 100)] {
        got.push(t.texel(Map::Datamap, 0, i, jj)[0]);
        let lat = ((jj as f32 / TS[1] as f32).fract() + -0.5) * std::f32::consts::PI;
        let lon = ((i as f32 / TS[0] as f32).fract() + -0.5) * std::f32::consts::TAU;
        let n = [lon.sin() * -lat.cos(), lat.sin(), lon.cos() * lat.cos()];
        let along = n[0] * rec.direction[0] + n[1] * rec.direction[1] + n[2] * rec.direction[2];
        let lit = if 0.0 < -along * rec.radius + rec.distance_to_atmosphere { 1.0 } else { 0.0 };
        let facing = (n[1] * rec.motion[1] + n[2] * rec.motion[2]) + n[0] * rec.motion[0];
        want.push(f64::from(lit * rec.temperature_change * facing.max(0.0) + 300.0));
    }
    Ok(vec![compare("RamPressure: T at (512, 256), (600, 300), (900, 100)", &got, &want, 1e-5)])
}

/// `MaterialDiffusion` (STF §5.4.3) of two slots whose sum is the total: each slot's Σ x·dΩ is kept, every cell's
/// total stays, and one texel matches the kernel's formula on the CPU.
pub(super) fn material_diffusion(t: &mut Tester) -> Result<Vec<Check>, String> {
    let s0 = |i: u32, j: u32| [0.01 + 0.005 * ((i as f32) * 0.05).sin().abs() + if j < 100 { 0.004 } else { 0.0 }, 600.0 + (j % 37) as f32, 0.0, 0.0];
    let s1 = |i: u32, j: u32| [0.02 + 0.003 * ((j as f32) * 0.07).cos().abs(), 1500.0 - (i % 23) as f32 * 10.0, 0.0, 0.0];
    paint(t, Map::Material(0), 0, &|i, j| s0(i, j))?;
    paint(t, Map::Material(1), 0, &|i, j| s1(i, j))?;
    paint(t, Map::AccumulatedPhase, 0, &|i, j| {
        let (a, b) = (s0(i, j), s1(i, j));
        [a[0] + b[0], a[1] + b[1], 0.0, 0.0]
    })?;
    let before = tile0(t, Map::Material(0));
    let sum = |tile: &[[f32; 4]], c: usize| -> f64 { tile.iter().enumerate().map(|(k, v)| f64::from(v[c]) * f64::from(band_area(k as u32 / TS[0]))).sum() };
    let diffuse = |slot: u8| {
        let mut j = job(Kernel::MaterialDiffusion, Constants::Grid(grid(0)), tile_groups(TS, 1));
        j = with_texture(j, "source", Map::Material(slot), Access::Read, [TS[0] * G, TS[1] * G]);
        j = with_texture(j, "totalmaterialmap", Map::AccumulatedPhase, Access::Read, [TS[0] * G, TS[1] * G]);
        j = with_buffer(j, "indexBuffer", records_bytes(&[GpuInt { value: 0 }]));
        j = with_texture(j, "target", Map::TempSurface, Access::ReadWrite, [TS[0] * G, TS[1] * G]);
        j.swap_after = Some((Map::Material(slot), Map::TempSurface));
        j
    };
    t.run(&[diffuse(0), diffuse(1)])?;
    let after0 = tile0(t, Map::Material(0));
    let after1 = tile0(t, Map::Material(1));
    let mut out = vec![compare(
        "MaterialDiffusion: slot 0's Σ liquid·dΩ and Σ gas·dΩ kept",
        &[sum(&after0, 0) as f32, sum(&after0, 1) as f32],
        &[sum(&before, 0), sum(&before, 1)],
        1e-5,
    )];
    let at = |i: u32, j: u32| (j * TS[0] + i) as usize;
    let cells = [(300u32, 99u32), (0, 200), (1023, 511)];
    let got: Vec<f32> = cells.iter().map(|&(i, j)| after0[at(i, j)][0] + after1[at(i, j)][0]).collect();
    let want: Vec<f64> = cells.iter().map(|&(i, j)| f64::from(s0(i, j)[0] + s1(i, j)[0])).collect();
    out.push(compare("MaterialDiffusion: each cell's liquid total kept at (300, 99), the seam (0, 200), the pole (1023, 511)", &got, &want, 1e-5));
    // The kernel's sum at an interior texel, on the CPU (f32).
    let (i, j) = (300u32, 99u32);
    let nb = [(i, j - 1), (i + 1, j), (i, j + 1), (i - 1, j)];
    let om = [band_area(j - 1), band_area(j), band_area(j + 1), band_area(j)];
    let om_p = band_area(j);
    let tot = |i: u32, j: u32| s0(i, j)[0] + s1(i, j)[0];
    let (m, tp) = (s0(i, j)[0], tot(i, j));
    let (own_m, tot_p) = (om_p * m, om_p * tp);
    let f_p = if tot_p != 0.0 { own_m / tot_p } else { 0.0 };
    let mut d = [0.0f32; 4];
    for (k, &(ni, nj)) in nb.iter().enumerate() {
        let pair = s0(ni, nj)[0] * om[k] + own_m;
        let tot2 = tot(ni, nj) * om[k] + tot_p;
        let f_pair = if tot2 != 0.0 { pair / tot2 } else { 0.0 };
        d[k] = if (om[k] * tot(ni, nj)) * tot_p != 0.0 { f_pair - f_p } else { 0.0 } * tot_p;
    }
    let dl = ((d[1] * 0.25 + d[0] * 0.25) + d[2] * 0.25) + d[3] * 0.25;
    out.push(compare("MaterialDiffusion: slot 0's liquid at (300, 99) against the kernel's sum on the CPU", &[before[at(i, j)][0]], &[f64::from(m)], 0.0));
    let got = after0[at(i, j)][0];
    out.push(compare("MaterialDiffusion: the same texel after one step", &[got], &[f64::from(dl / om_p + m)], 2e-5));
    Ok(out)
}

fn flow_constants(delta: f32, quirks: u32) -> FlowConstants {
    FlowConstants {
        grid_size: G as f32,
        tile_size: [TS[0] as f32, TS[1] as f32],
        inverse_tile_size: [1.0 / TS[0] as f32, 1.0 / TS[1] as f32],
        delta,
        quirks,
    }
}

fn out_flow(t: &Tester, delta: f32, quirks: u32, pod: PerObjectData) -> GpuJob {
    let mut j = job(Kernel::MaterialOutFlow, Constants::Flow(flow_constants(delta, quirks)), tile_groups(TS, 1));
    j = with_texture(j, "datamap", Map::Datamap, Access::Read, t.domain());
    j = with_texture(j, "totalmaterialmap", Map::AccumulatedPhase, Access::Read, t.domain());
    j = with_texture(j, "influencemap", Map::InfluenceMap, Access::Read, t.domain());
    j = with_buffer(j, "perObjectData", pods(pod));
    j = with_buffer(j, "indexBuffer", records_bytes(&[GpuInt { value: 0 }]));
    j = with_texture(j, "liquidflowmap", Map::LiquidFlow, Access::ReadWrite, t.domain());
    with_texture(j, "gasflowmap", Map::GasFlow, Access::ReadWrite, t.domain())
}

fn in_flow(t: &Tester, delta: f32, pod: PerObjectData) -> GpuJob {
    let mut j = job(Kernel::MaterialInFlow, Constants::Flow(flow_constants(delta, 0)), tile_groups(TS, 1));
    j = with_texture(j, "liquidflowmap", Map::LiquidFlow, Access::Read, t.domain());
    j = with_texture(j, "gasflowmap", Map::GasFlow, Access::Read, t.domain());
    j = with_texture(j, "totalmaterialmap", Map::AccumulatedPhase, Access::Read, t.domain());
    j = with_buffer(j, "perObjectData", pods(pod));
    j = with_buffer(j, "indexBuffer", records_bytes(&[GpuInt { value: 0 }]));
    maps4(j, t.domain())
}

/// Zeroes tile 0 of the flow maps and the influence map's texel `p` set to `v`.
fn flows_reset(t: &mut Tester, influence: Option<([u32; 2], f32)>) -> Result<(), String> {
    t.fill(Map::LiquidFlow, 0, [0.0; 4])?;
    t.fill(Map::GasFlow, 0, [0.0; 4])?;
    let zeros = vec![0u8; (TS[0] * G * TS[1] * G * 4) as usize];
    let tex = &t.atlas.influence.texture;
    t.queue.write_texture(
        TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: Origin3d::ZERO, aspect: TextureAspect::All },
        &zeros,
        TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(TS[0] * G * 4), rows_per_image: Some(TS[1] * G) },
        Extent3d { width: TS[0] * G, height: TS[1] * G, depth_or_array_layers: 1 },
    );
    if let Some((p, v)) = influence {
        t.queue.write_texture(
            TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: Origin3d { x: p[0], y: p[1], z: 0 }, aspect: TextureAspect::All },
            &v.to_le_bytes(),
            TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4), rows_per_image: Some(1) },
            Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        );
    }
    Ok(())
}

/// The cell's E-W width as the flow kernels compute it (f32).
fn cell_width(row_local: u32) -> f32 {
    let inv = [1.0 / TS[0] as f32, 1.0 / TS[1] as f32];
    let v = row_local as f32 * inv[1];
    R_EARTH * ((v * std::f32::consts::PI + inv[1] * std::f32::consts::FRAC_PI_2).sin().abs() * (inv[0] * std::f32::consts::TAU))
}

/// `MaterialOutFlow` and `MaterialInFlow` (STF §5.4.1-2): with `dt ≥ 1` the liquid's and the gas's Σ·dΩ are kept over a
/// step (old-value reads: the double buffer); FR T2.9's limiters on a saturated cell at 1/60 s (US: it sends its hold
/// divided by dt; the fix: its hold, and for gas its hold less the wind's share).
pub(super) fn flows(t: &mut Tester) -> Result<Vec<Check>, String> {
    let mut out = Vec::new();
    let patch = |i: u32, j: u32| (400..420).contains(&i) && (200..220).contains(&j);
    paint(t, Map::Datamap, 0, &|_, _| [288.0, 0.5, 0.0, 0.0])?;
    let m0 = move |i: u32, j: u32| [if patch(i, j) { 0.01 } else { 0.0 }, if patch(i, j) { 3000.0 } else { 1000.0 }, 0.0, 0.0];
    paint(t, Map::Material(0), 0, &|i, j| m0(i, j))?;
    paint(t, Map::AccumulatedPhase, 0, &|i, j| m0(i, j))?;
    for k in 1..4 {
        t.fill(Map::Material(k), 0, [0.0; 4])?;
    }
    flows_reset(t, None)?;
    // bL and bG on; g 9.8 makes dtL = sqrt(9.80665/9.8) > 1; Δ 60 s makes dtG = 1.
    let pod = PerObjectData { material_flags: 0b110, ..earth(9.8) };
    let before = tile0(t, Map::Material(0));
    t.run(&[out_flow(t, 60.0, 0, pod), in_flow(t, 60.0, pod)])?;
    let after = tile0(t, Map::Material(0));
    let sum = |tile: &[[f32; 4]], c: usize| -> f64 { tile.iter().enumerate().map(|(k, v)| f64::from(v[c]) * f64::from(band_area(k as u32 / TS[0]))).sum() };
    let moved = before.iter().zip(&after).filter(|(b, a)| b[0] != a[0]).count();
    let mut c = compare("Out- and in-flow, dt ≥ 1: Σ liquid·dΩ and Σ gas·dΩ kept", &[sum(&after, 0) as f32, sum(&after, 1) as f32], &[sum(&before, 0), sum(&before, 1)], 1e-5);
    c.got = format!("{} ({moved} texels' liquid moved)", c.got);
    c.pass &= moved > 0;
    out.push(c);
    // FR T2.9: one tall cell (its ground 0.8 ER above the rest) holding a film of liquid, and an influence spike under
    // its gas, at 1/60 s and g 9.81: every pipe saturated.
    let (ci, cj) = (500u32, 250u32);
    let held_liquid = 1e-4f32;
    let gas = 1000.0f32;
    paint(t, Map::Datamap, 0, &|i, j| [288.0, if (i, j) == (ci, cj) { 0.9 } else { 0.1 }, 0.0, 0.0])?;
    let cell = move |i: u32, j: u32| [if (i, j) == (ci, cj) { held_liquid } else { 0.0 }, gas, 0.0, 0.0];
    paint(t, Map::AccumulatedPhase, 0, &|i, j| cell(i, j))?;
    let (g, delta) = (9.81f32, 1.0 / 60.0f32);
    let dx = cell_width(cj);
    let wind_fraction = 0.5f32;
    let pod = PerObjectData { material_flags: 0b1110, geostrophic_wind_speed: wind_fraction * dx / delta, ..earth(g) };
    let area = band_area(cj) * (R_EARTH * R_EARTH);
    let (held_l, held_g) = (area * held_liquid, (area * gas) / g);
    let dt_l = (9.80665f32 / g).sqrt().min(delta);
    let dt_g = delta.min(1.0);
    let mut sent = |quirks: u32| -> Result<(f32, f32), String> {
        flows_reset(t, Some(([ci, cj], 100.0)))?;
        t.run(&[out_flow(t, delta, quirks, pod)])?;
        let s = |v: [f32; 4]| v.iter().sum::<f32>();
        Ok((s(t.texel(Map::LiquidFlow, 0, ci, cj)), s(t.texel(Map::GasFlow, 0, ci, cj))))
    };
    let (bug_l, bug_g) = sent(0)?;
    let (fix_l, fix_g) = sent(QUIRK_T2_9_FLOW_LIMITER_LIQUID | QUIRK_T2_9_FLOW_LIMITER_GAS)?;
    out.push(compare(
        "FR T2.9, US: a saturated cell sends its hold / dt (liquid, gas)",
        &[bug_l, bug_g],
        &[f64::from(held_l / dt_l), f64::from(held_g / dt_g)],
        1e-4,
    ));
    out.push(compare(
        "FR T2.9, the fix: liquid its hold, gas its hold less the wind's share (f = 0.5)",
        &[fix_l, fix_g],
        &[f64::from(held_l), f64::from(held_g * (1.0 - wind_fraction))],
        1e-4,
    ));
    flows_reset(t, None)?;
    Ok(out)
}

/// The material data and indices for the phase kernels: slot 0 water, slot 1 carbon dioxide.
fn phase_buffers() -> Result<(Vec<u8>, Vec<u8>), String> {
    let mut data = Vec::new();
    for id in [WATER, CARBON_DIOXIDE] {
        data.extend(material_params_gpu_bytes(&materials::material(id).ok_or("no such material")?.params));
    }
    let mut indices = [0.0f32; 16];
    indices[1] = 1.0;
    let one: Vec<u8> = indices.iter().flat_map(|v| v.to_le_bytes()).collect();
    Ok((data, one.repeat(4)))
}

fn phase_job(t: &Tester, delta: f32, quirks: u32, pod: PerObjectData) -> Result<GpuJob, String> {
    let (data, indices) = phase_buffers()?;
    let c = PhaseChangeConstants { grid_size: G as f32, tile_size: [TS[0] as f32, TS[1] as f32], delta, map_index_offset: 0.0, quirks };
    let mut j = job(Kernel::MaterialPhaseChange, Constants::PhaseChange(c), tile_groups(TS, 1));
    j = with_texture(j, "datamap", Map::Datamap, Access::Read, t.domain());
    j = with_texture(j, "totalmaterialmap", Map::AccumulatedPhase, Access::Read, t.domain());
    j = with_buffer(j, "materialIndices", indices);
    j = with_buffer(j, "perObjectData", pods(pod));
    j = with_buffer(j, "materialData", data);
    j = with_buffer(j, "indexBuffer", records_bytes(&[GpuInt { value: 0 }]));
    Ok(maps4(j, t.domain()))
}

/// One phase step of a single cell (`T`, `Ptot`, the slot's texel) at texel `p` of tile 0; the slot's texel after it.
#[allow(clippy::too_many_arguments)]
fn phase_cell(t: &mut Tester, p: [u32; 2], temperature: f32, p_tot: f32, slot: u8, m: [f32; 4], delta: f32, quirks: u32, pod: PerObjectData) -> Result<[f32; 4], String> {
    t.fill(Map::Datamap, 0, [temperature, 0.5, 0.0, 0.0])?;
    t.fill(Map::AccumulatedPhase, 0, [0.0, p_tot, 0.0, 0.0])?;
    for k in 0..4 {
        t.fill(Map::Material(k), 0, if k == slot { m } else { [0.0; 4] })?;
    }
    t.run(&[phase_job(t, delta, quirks, pod)?])?;
    Ok(t.texel(Map::Material(slot), 0, p[0], p[1]))
}

/// `MaterialPhaseChange` (STF §5.5.1): STF §8's phase side (water at 288 K, its gas at 1000 Pa: Pv 15562.0 Pa,
/// Hertz-Knudsen 15.93 kg m⁻² s⁻¹), FR T2.7's overdraw (carbon dioxide at 200 K under 600 Pa, a 1e10 m² cell, 60 s, 1e8
/// kg of liquid: freeze 9.976e7, boil 3.026e7, 3.0e7 kg created; the joint cap scales both by 0.7691 and creates none)
/// and FR T2.7's boiling point (water under 30 MPa: US's Tbe 0, the fix's 647.10 K).
pub(super) fn phase_change(t: &mut Tester) -> Result<Vec<Check>, String> {
    let mut out = Vec::new();
    let water = materials::material(WATER).ok_or("no water")?.params;
    let co2 = materials::material(CARBON_DIOXIDE).ok_or("no carbon dioxide")?.params;
    let (pi, pj) = (512u32, 256u32);
    let g = 9.81f32;
    let pod = earth(g);
    let area = band_area(pj) * (R_EARTH * R_EARTH);
    let a_og = area / g;
    // STF §8: 1 s, so the gas gains `kHK·(Pv − Pg)·g` Pa.
    let after = phase_cell(t, [pi, pj], 288.0, 101325.0, 0, [0.01, 1000.0, 0.0, 0.0], 1.0, 0, pod)?;
    let k_hk = 0.01857f32 / 288f32.sqrt();
    let pv = 1000.0 + (after[1] - 1000.0) / (k_hk * g);
    let flux = (after[1] - 1000.0) / g;
    out.push(compare("MaterialPhaseChange: STF §8 water at 288 K: Pv (Pa) and the Hertz-Knudsen flux (kg m⁻² s⁻¹)", &[pv, flux], &[15562.0, 15.93], 3e-4));
    // FR T2.7's overdraw.
    let ac = band_area(pj);
    let r = (1e10f32 / ac).sqrt();
    let pod_c = PerObjectData { radius: r, ..pod };
    let area_c = ac * (r * r);
    let (a_og_c, k_l, k_s) = (area_c / g, area_c * ER * co2.liquid_density, area_c * ER * co2.solid_density);
    let liquid = 1e8f32 / k_l;
    // The slot's own gas at the sublimation pressure: no sublimation or deposition in the way.
    let p_sub = ((200.0f32 / co2.triple_point_temp) * 7.2217226).exp2();
    let m = [liquid, p_sub, 0.0, 0.0];
    let mass = |v: [f32; 4]| [f64::from(k_l * v[0]), f64::from(k_s * v[2]), f64::from(a_og_c * v[1])];
    let before = mass(m);
    for (quirks, what, want) in [(0, "US", [9.976e7, 3.026e7, 9.976e7 + 3.026e7 - 1e8]), (QUIRK_T2_7_JOINT_PHASE_CAP, "the joint cap", [9.976e7 * 0.7691, 3.026e7 * 0.7691, 0.0])] {
        let v = mass(phase_cell(t, [pi, pj], 200.0, 600.0, 1, m, 60.0, quirks, pod_c)?);
        let frozen = v[1] - before[1];
        let boiled = v[2] - before[2];
        let created = (v[0] + v[1] + v[2]) - (before[0] + before[1] + before[2]);
        let mut c = compare(&format!("MaterialPhaseChange: FR T2.7 overdraw, {what}: frozen, boiled (kg)"), &[frozen as f32, boiled as f32], &want[..2], 1.5e-3);
        let created_ok = (created - want[2]).abs() <= 1e-3 * 1e8;
        c.got = format!("{}, created {created:.4e}", c.got);
        c.want = format!("{}, created {:.4e}", c.want, want[2]);
        c.pass &= created_ok;
        out.push(c);
    }
    // FR T2.7's boiling point under 30 MPa, read back from the boiled mass `Bo = σ(T⁴ − Tbe⁴)·A·Δ/Hv`. Above Tbe nothing
    // evaporates or condenses (`T < Tbe` gates both) and above Tm nothing sublimates: the slot starts with no gas.
    let delta = 60.0f32;
    let sigma = f64::from(0.000000056704f32);
    let boiled = |after: [f32; 4]| f64::from(a_og) * f64::from(after[1]);
    let scale = |temperature: f32| sigma * f64::from(temperature).powi(4) * f64::from(area) * f64::from(delta) / f64::from(water.heat_of_vaporization);
    let bug = phase_cell(t, [pi, pj], 400.0, 30.0e6, 0, [0.01, 0.0, 0.0, 0.0], delta, 0, pod)?;
    let fix = phase_cell(t, [pi, pj], 650.0, 30.0e6, 0, [0.01, 0.0, 0.0, 0.0], delta, QUIRK_T2_7_BOILING_POINT, pod)?;
    // US's Tbe 0: all of σT⁴ boils (the ratio 1); the fix's Tbe from the rest.
    let ratio = boiled(bug) / scale(400.0);
    let tbe_fix = (f64::from(650.0f32).powi(4) * (1.0 - boiled(fix) / scale(650.0))).max(0.0).powf(0.25);
    out.push(compare(
        "MaterialPhaseChange: FR T2.7 water under 30 MPa: US boils σT⁴ (Tbe 0: ratio 1) at 400 K; the fix's Tbe (K) at 650 K",
        &[ratio as f32, tbe_fix as f32],
        &[1.0, 647.10],
        2e-4,
    ));
    Ok(out)
}

/// `InstantPhaseChange` (STF §5.5.2): all to gas, liquid, solid (per unit area) against the formulas; a phase outside
/// 1-4 writes the texel back as it was.
pub(super) fn instant_phase_change(t: &mut Tester) -> Result<Vec<Check>, String> {
    let (data, indices) = phase_buffers()?;
    let m = [0.1f32, 2000.0, 0.05, 0.3];
    for k in 0..4 {
        t.fill(Map::Material(k), 0, m)?;
    }
    t.fill(Map::Datamap, 0, [288.0, 0.5, 0.0, 0.0])?;
    let g = 9.81f32;
    let records = [GpuFloat3 { value: [0.0, 0.0, 1.0] }, GpuFloat3 { value: [0.0, 1.0, 2.0] }, GpuFloat3 { value: [0.0, 2.0, 3.0] }, GpuFloat3 { value: [0.0, 3.0, 5.0] }];
    let mut j = job(Kernel::InstantPhaseChange, offset_constants(0.0), tile_groups(TS, 1));
    j = with_texture(j, "datamap", Map::Datamap, Access::Read, t.domain());
    j = with_buffer(j, "indexBuffer", records_bytes(&[IndexEntry { atlas_index: 0, start: 0, count: 4 }]));
    j = with_buffer(j, "dataBuffer", records_bytes(&records));
    j = with_buffer(j, "perObjectData", pods(earth(g)));
    j = with_buffer(j, "materialIndices", indices);
    j = with_buffer(j, "materialData", data);
    t.run(&[maps4(j, t.domain())])?;
    let water = materials::material(WATER).ok_or("no water")?.params;
    let co2 = materials::material(CARBON_DIOXIDE).ok_or("no carbon dioxide")?.params;
    let (rl0, rs0, rl1, rs1) = (water.liquid_density, water.solid_density, co2.liquid_density, co2.solid_density);
    let gas = (ER * (m[0] * rl0 + m[2] * rs0)) * g + m[1];
    let liquid = (rs1 * m[2]) / rl1 + m[0] + m[1] / (g * (ER * rl1));
    // Slot 2's material index is 0 (water): `materialIndices[a][2]` is 0 in these buffers.
    let solid = (rl0 * m[0]) / rs0 + m[2] + m[1] / (g * (ER * rs0));
    let mut got = Vec::new();
    for k in 0..4 {
        got.extend(t.texel(Map::Material(k), 0, 77, 88));
    }
    let want: Vec<f64> = [[0.0, gas, 0.0, 0.0], [liquid, 0.0, 0.0, 0.0], [0.0, 0.0, solid, 0.0], m].iter().flatten().map(|&v| f64::from(v)).collect();
    Ok(vec![compare("InstantPhaseChange: slots 0-3 to gas, liquid, solid, and a phase of 5 (unchanged)", &got, &want, 1e-6)])
}

/// One texel of an RGBA8 texture (or layer), as floats 0-1.
fn read8(t: &Tester, tex: Tex, p: [u32; 2], layer: u32) -> [f32; 4] {
    let texture = &t.atlas.texture(tex).texture;
    let pitch = row_pitch(1, 4);
    let buffer = t.device.create_buffer(&BufferDescriptor { label: Some("usim_selftest_read8"), size: u64::from(pitch), usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST, mapped_at_creation: false });
    let mut encoder = t.device.create_command_encoder(&CommandEncoderDescriptor { label: Some("usim_selftest_read8") });
    encoder.copy_texture_to_buffer(
        TexelCopyTextureInfo { texture, mip_level: 0, origin: Origin3d { x: p[0], y: p[1], z: layer }, aspect: TextureAspect::All },
        TexelCopyBufferInfo { buffer: &buffer, layout: TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(pitch), rows_per_image: Some(1) } },
        Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
    );
    t.queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(MapMode::Read, |_| {});
    t.wait();
    let v = buffer.slice(..).get_mapped_range().map(|b| [b[0], b[1], b[2], b[3]]).unwrap_or_default();
    buffer.unmap();
    v.map(|c| f32::from(c) / 255.0)
}

/// The render-only kernels: a flat dry tile's normals are all 0.5 (128/255); with no material colours (the core sends
/// none) every phase-colour layer is 0, and the borders pass copies the solid layer.
pub(super) fn render_kernels(t: &mut Tester) -> Result<Vec<Check>, String> {
    t.fill(Map::Datamap, 0, [288.0, 0.5, 0.0, 0.0])?;
    t.fill(Map::AccumulatedPhase, 0, [0.0, 1000.0, 0.01, 0.0])?;
    let mut n = job(Kernel::ComputeNormals, Constants::Grid(grid(0)), tile_groups(TS, 1));
    n = with_texture(n, "_DataMap", Map::Datamap, Access::Read, t.domain());
    n = with_texture(n, "_WaterMap", Map::AccumulatedPhase, Access::Read, t.domain());
    n = with_buffer(n, "perObjectData", pods(PerObjectData { visibility_flags: 1, ..earth(9.81) }));
    n = with_buffer(n, "indexBuffer", records_bytes(&[GpuInt { value: 0 }]));
    n = with_texture(n, "target", Map::Normalmap, Access::ReadWrite, t.domain());
    let (_, indices) = phase_buffers()?;
    let c = PhaseColorsConstants { grid_size: G as f32, tile_size: [TS[0] as f32, TS[1] as f32], map_count: 4.0, ..Default::default() };
    let mut p = job(Kernel::ComputePhaseColors, Constants::PhaseColors(c), tile_groups(TS, 1));
    p = with_buffer(p, "materialIndices", indices);
    p = with_buffer(p, "_MaterialColors", Vec::new());
    p = with_buffer(p, "indexBuffer", records_bytes(&[GpuInt { value: 0 }]));
    p = with_texture(p, "accumulatedPhase", Map::AccumulatedPhase, Access::Read, t.domain());
    for (k, name) in ["source0", "source1", "source2", "source3"].iter().enumerate() {
        p = with_texture(p, name, Map::Material(k as u8), Access::Read, t.domain());
    }
    p = with_texture(p, "sourceArray", Map::PhaseColors, Access::Read, t.domain());
    p = with_texture(p, "target", Map::PhaseColorsTemp, Access::ReadWrite, t.domain());
    p.swap_after = Some((Map::PhaseColors, Map::PhaseColorsTemp));
    let mut b = job(Kernel::ComputePhaseColorBorders, Constants::PhaseColors(c), tile_groups(TS, 1));
    b = with_buffer(b, "indexBuffer", records_bytes(&[GpuInt { value: 0 }]));
    b = with_texture(b, "accumulatedPhase", Map::AccumulatedPhase, Access::Read, t.domain());
    b = with_texture(b, "sourceArray", Map::PhaseColors, Access::Read, t.domain());
    b = with_texture(b, "target", Map::PhaseColorsTemp, Access::ReadWrite, t.domain());
    b.swap_after = Some((Map::PhaseColors, Map::PhaseColorsTemp));
    t.run(&[n, p, b])?;
    let half = f64::from(128.0f32 / 255.0);
    let normal = read8(t, Tex::Normal, [200, 100], 0);
    // (0.5 is 127.5 in 8 bits: Vulkan lets the conversion round either way.)
    let mut out = vec![compare("ComputeNormals: a flat dry tile at (200, 100)", &normal, &[half; 4], 1.0 / 255.0 + 1e-6)];
    let role = super::atlas::role_of(Map::PhaseColors, 4).ok_or("no phase colours")?;
    let tex = Tex::Map(t.roles.0[role]);
    let mut got = Vec::new();
    for layer in 0..3 {
        got.extend(read8(t, tex, [200, 100], layer));
    }
    out.push(compare("ComputePhaseColors + borders: no material colours, every layer 0", &got, &[0.0; 12], 0.0));
    Ok(out)
}
