//! `throw selftest` and the ignored GPU tests: the kernels run through the real executor on a small atlas of their own
//! (Res 1024, so a 2×2 grid's tile is SI §8's 1024×512) and are compared with the worked values: SI §8 and the f32
//! emulation `data/v10/impactarea_example.txt` (ImpactArea), FR T2.2's centre texel, STF §8 and
//! `data/v11/h1_temp_example.txt` (ComputeTemperature), CPU references for StartingTemperature and Reorder (bilinear
//! with the longitude wrap and the pole reflection), each reduction chain against a CPU sum of the same texels, and a
//! seed's round trip through CopyFromArray. One line per check: the value, the expected one and the difference.

use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderDevice, RenderQueue};
use se_core::usim::surface::records::{
    GpuFloat2, GpuHeat, GpuImpact, GpuInt, GpuInt2, GpuRadiationSource, IndexEntry, PerObjectData, PerObjectTransform, records_bytes,
};
use se_core::usim::surface::{
    Access, BufferBinding, ComputeReductionConstants, ComputeTemperatureConstants, Constants, GpuJob, GridConstants, GridConstants48,
    HeatAreaConstants, ImpactAreaConstants, Kernel, Map, QUIRK_T2_2_CRATER_CENTRE, ReadbackId, ReadbackKind,
    ReadbackRequest, ReduceConstants, ReorderConstants, SeaLevelCurveConstants, SelectChannelConstants, TextureBinding, TextureUpload,
};

use super::atlas::{self, AtlasSet, Roles, Tex};
use super::executor::{Executor, Run};
use super::kernels::{self, Kernels};
use super::readback::{self, Inbox, row_pitch, unpad};

mod elevation;
mod materials;
mod us_tests;

/// The self-test atlas: Res 1024, a 2×2 grid's tile 1024×512.
const RES: u32 = 1024;
const G: u32 = 2;
const TS: [u32; 2] = [1024, 512];

/// One check's result.
pub(super) struct Check {
    pub name: String,
    pub got: String,
    pub want: String,
    pub diff: f64,
    pub pass: bool,
}

impl Check {
    pub(super) fn line(&self) -> String {
        format!(
            "throw: selftest: {}: got {}, expected {}, largest difference {:.3e}: {}",
            self.name,
            self.got,
            self.want,
            self.diff,
            if self.pass { "pass" } else { "FAIL" }
        )
    }
}

fn fail(name: &str, why: String) -> Check {
    Check { name: name.to_string(), got: why, want: "-".to_string(), diff: f64::INFINITY, pass: false }
}

/// Values against expected ones: the largest difference, passing within `tol` (absolute, or relative to the expected
/// value when it is larger than 1).
fn compare(name: &str, got: &[f32], want: &[f64], tol: f64) -> Check {
    let mut diff: f64 = 0.0;
    let mut pass = got.len() == want.len();
    for (g, w) in got.iter().zip(want) {
        let d = (f64::from(*g) - w).abs();
        diff = diff.max(d);
        if !(d <= tol * w.abs().max(1.0)) {
            pass = false;
        }
    }
    let show = |v: &mut dyn Iterator<Item = f64>| v.map(|x| format!("{x:.9}")).collect::<Vec<_>>().join(", ");
    Check {
        name: name.to_string(),
        got: format!("({})", show(&mut got.iter().map(|&v| f64::from(v)))),
        want: format!("({})", show(&mut want.iter().copied())),
        diff,
        pass,
    }
}

fn grid(quirks: u32) -> GridConstants {
    GridConstants { grid_size: G as f32, tile_size: [TS[0] as f32, TS[1] as f32], quirks }
}

fn job(kernel: Kernel, constants: Constants, groups: [u32; 3]) -> GpuJob {
    GpuJob {
        kernel,
        constants,
        buffers: Vec::new(),
        textures: Vec::new(),
        groups,
        uploads: Vec::new(),
        swap_after: None,
        clear_after: None,
        readback: None,
        render_only: false,
    }
}

fn with_buffer(mut j: GpuJob, name: &'static str, bytes: Vec<u8>) -> GpuJob {
    j.buffers.push(BufferBinding { name, bytes });
    j
}

fn with_texture(mut j: GpuJob, name: &'static str, map: Map, access: Access, size: [u32; 2]) -> GpuJob {
    j.textures.push(TextureBinding { name, map, access, size });
    j
}

/// A tile's thread groups (US's `SafeDispatch`).
fn tile_groups(ts: [u32; 2], count: u32) -> [u32; 3] {
    [(ts[0] / 8).max(1), (ts[1] / 8).max(1), count]
}

/// The atlas, the kernels and an executor, and how to run jobs and read textures.
struct Tester<'a> {
    device: &'a RenderDevice,
    queue: &'a RenderQueue,
    kernels: Kernels,
    atlas: AtlasSet,
    roles: Roles,
    exec: Executor,
    inbox: Inbox,
}

impl Tester<'_> {
    fn domain(&self) -> [u32; 2] {
        self.atlas.domain()
    }

    /// Runs the jobs (one frame, each as the game sends and splits it: a height map not shipped stood in for) and waits
    /// for the GPU; readbacks land in the inbox.
    fn run(&mut self, jobs: &[GpuJob]) -> Result<(), String> {
        let mut jobs: Vec<GpuJob> = jobs.iter().cloned().flat_map(kernels::expand).collect();
        for j in &mut jobs {
            kernels::stand_in_missing_maps(j, true);
        }
        let mut encoder = self.device.create_command_encoder(&CommandEncoderDescriptor { label: Some("usim_selftest") });
        let mut pending = Vec::new();
        let mut failures = Vec::new();
        {
            let mut runs = [Run { atlas: &self.atlas, roles: &mut self.roles, jobs: &jobs, set: 0, generation: 1 }];
            self.exec.run(self.device, self.queue, &mut encoder, &self.kernels, &mut runs, &mut pending, &mut failures);
        }
        if let Some(f) = failures.first() {
            return Err(f.why.clone());
        }
        self.queue.submit([encoder.finish()]);
        readback::map_pending(pending, &self.exec.staging, &self.inbox, &super::walk::WalkInbox::default());
        self.wait();
        Ok(())
    }

    fn wait(&self) {
        let _ = self.device.poll(PollType::wait_indefinitely());
    }

    /// `size` texels from `origin` of a texture (RGBA32F, or R32F: `channels` 1).
    fn read(&self, tex: Tex, origin: [u32; 2], size: [u32; 2], channels: u32) -> Vec<f32> {
        let t = self.atlas.texture(tex);
        let pitch = row_pitch(size[0], 4 * channels);
        let buffer = self.device.create_buffer(&BufferDescriptor {
            label: Some("usim_selftest_read"),
            size: u64::from(pitch) * u64::from(size[1]),
            usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&CommandEncoderDescriptor { label: Some("usim_selftest_read") });
        encoder.copy_texture_to_buffer(
            TexelCopyTextureInfo { texture: &t.texture, mip_level: 0, origin: Origin3d { x: origin[0], y: origin[1], z: 0 }, aspect: TextureAspect::All },
            TexelCopyBufferInfo { buffer: &buffer, layout: TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(pitch), rows_per_image: Some(size[1]) } },
            Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        );
        self.queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(MapMode::Read, |_| {});
        self.wait();
        let out = buffer.slice(..).get_mapped_range().map(|v| unpad(&v, size[0], size[1], channels, pitch, 1)).unwrap_or_default();
        buffer.unmap();
        out
    }

    /// The datamap texel (i, j) of tile `a` of the self-test grid.
    fn texel(&self, map: Map, a: u32, i: u32, j: u32) -> [f32; 4] {
        let role = atlas::role_of(map, 4).expect("an atlas map");
        let origin = [(a % G) * TS[0] + i, (a / G) * TS[1] + j];
        let v = self.read(Tex::Map(self.roles.0[role]), origin, [1, 1], 4);
        [v[0], v[1], v[2], v[3]]
    }

    /// `CopyFromArray` of `texels` (a whole tile) over tile `a` of `map`, with the grid `g`, `ts`.
    fn seed(&mut self, map: Map, a: i32, g: u32, ts: [u32; 2], texels: Vec<[f32; 4]>) -> Result<(), String> {
        let c = GridConstants { grid_size: g as f32, tile_size: [ts[0] as f32, ts[1] as f32], quirks: 0 };
        let mut j = job(Kernel::CopyFromArray, Constants::Grid(c), tile_groups(ts, 1));
        j.uploads.push(TextureUpload { map: Map::Seed(0), size: ts, texels });
        j = with_texture(j, "texture0", Map::Seed(0), Access::Read, ts);
        for name in ["texture1", "texture2", "texture3", "texture4"] {
            j = with_texture(j, name, Map::Black, Access::Read, [4, 4]);
        }
        j = with_buffer(j, "dataBuffer", records_bytes(&[GpuInt2 { value: [a, 0] }]));
        j = with_texture(j, "target", map, Access::ReadWrite, self.domain());
        self.run(&[j])
    }

    fn fill(&mut self, map: Map, a: i32, value: [f32; 4]) -> Result<(), String> {
        self.seed(map, a, G, TS, vec![value; (TS[0] * TS[1]) as usize])
    }
}

/// Every check, in order. A check that cannot run fails with the reason.
pub(super) fn run_all(device: &RenderDevice, queue: &RenderQueue, read: &dyn Fn(&str) -> Result<String, String>) -> Vec<Check> {
    let kernels = match kernels::build_direct(device, read) {
        Ok(k) => k,
        Err(e) => return vec![fail("kernels", e)],
    };
    let atlas = match atlas::make_set(device, queue, RES, 4) {
        Ok(a) => a,
        Err(e) => return vec![fail("atlas", e)],
    };
    let mut t = Tester { device, queue, kernels, atlas, roles: Roles::identity(4), exec: Executor::default(), inbox: Inbox::default() };
    let mut out = Vec::new();
    type Step = fn(&mut Tester) -> Result<Vec<Check>, String>;
    let steps: [(&str, Step); 25] = [
        ("CopyFromArray", copy_round_trip),
        ("ClearData", clear_data),
        ("StartingTemperature", starting_temperature),
        ("ImpactArea", impact_area),
        ("ImpactInfluence", impact_influence),
        ("HeatArea", heat_area),
        ("Reorder", reorder),
        ("ComputeTemperature", compute_temperature),
        ("reductions", reductions),
        ("ClearFlow", materials::clear_and_scale_flow),
        ("ReplaceMaterial", materials::replace_material),
        ("RedistributeGas", materials::redistribute_gas),
        ("ChangeSeaLevel", materials::change_sea_level),
        ("ChangeMaterialVolume", materials::change_material_volume),
        ("MaterialTransfer", materials::material_transfer),
        ("RamPressure", materials::ram_pressure),
        ("MaterialDiffusion", materials::material_diffusion),
        ("flows", materials::flows),
        ("MaterialPhaseChange", materials::phase_change),
        ("InstantPhaseChange", materials::instant_phase_change),
        ("render kernels", materials::render_kernels),
        ("LiquidDiffusionTest", us_tests::liquid_diffusion_test),
        ("GasDiffusionTest", us_tests::gas_diffusion_test),
        ("MaterialTransferTest", us_tests::material_transfer_test),
        ("InitializeElevation", elevation::initialize_elevation),
    ];
    for (name, step) in steps {
        match step(&mut t) {
            Ok(checks) => out.extend(checks),
            Err(e) => out.push(fail(name, e)),
        }
    }
    out
}

fn pattern(i: u32, j: u32) -> [f32; 4] {
    [i as f32 + 0.25, j as f32 * 0.5, (i ^ j) as f32, 1.0 + i as f32 * 1e-3]
}

/// A seed written straight (seeding.md §4.1 "Port") over tile 1 comes back texel for texel.
fn copy_round_trip(t: &mut Tester) -> Result<Vec<Check>, String> {
    let texels: Vec<[f32; 4]> = (0..TS[1]).flat_map(|j| (0..TS[0]).map(move |i| pattern(i, j))).collect();
    t.seed(Map::Datamap, 1, G, TS, texels.clone())?;
    let back = t.read(Tex::Map(t.roles.0[0]), [TS[0], 0], TS, 4);
    let want: Vec<f64> = texels.iter().flat_map(|v| v.map(f64::from)).collect();
    let mut c = compare("CopyFromArray: a seed's round trip (tile 1, 1024×512 texels)", &back, &want, 0.0);
    c.got = format!("{} texels", back.len() / 4);
    c.want = format!("{} texels equal", want.len() / 4);
    Ok(vec![c])
}

/// `ClearData` over tile 1 of the datamap, the flows and tempSurface: every texel 0.
fn clear_data(t: &mut Tester) -> Result<Vec<Check>, String> {
    let mut j = job(Kernel::ClearData, Constants::Grid(grid(0)), tile_groups(TS, 1));
    j = with_buffer(j, "indexBuffer", records_bytes(&[GpuInt { value: 1 }]));
    for (name, map) in [("map0", Map::Datamap), ("map1", Map::LiquidFlow), ("map2", Map::GasFlow), ("map3", Map::TempSurface)] {
        j = with_texture(j, name, map, Access::ReadWrite, t.domain());
    }
    t.run(&[j])?;
    let back = t.read(Tex::Map(t.roles.0[0]), [TS[0], 0], TS, 4);
    let mut c = compare("ClearData: tile 1 of the datamap", &back, &vec![0.0; back.len()], 0.0);
    c.got = format!("largest {}", back.iter().fold(0.0f32, |m, v| m.max(v.abs())));
    c.want = "0".to_string();
    Ok(vec![c])
}

/// STF §5.2.1 on tile 0 at 288 K: rows 0, 128, 256 against the kernel's formula in f32 on the CPU; y and z kept, w 0.
fn starting_temperature(t: &mut Tester) -> Result<Vec<Check>, String> {
    t.fill(Map::Datamap, 0, [0.0, 0.3, 0.1, 0.7])?;
    let mut j = job(Kernel::StartingTemperature, Constants::Grid(grid(0)), tile_groups(TS, 1));
    j = with_buffer(j, "dataBuffer", records_bytes(&[GpuFloat2 { value: [0.0, 288.0] }]));
    j = with_texture(j, "target", Map::Datamap, Access::ReadWrite, t.domain());
    t.run(&[j])?;
    let mut got = Vec::new();
    let mut want = Vec::new();
    for row in [0u32, 128, 256] {
        let v = t.texel(Map::Datamap, 0, 5, row);
        let tt = 288.0f32;
        let x = ((3.1415927f32 / TS[1] as f32) * row as f32).sin().abs() * (tt * 0.13999999) * 1.2732395 + tt * 0.86;
        got.extend(v);
        want.extend([f64::from(x), 0.3f32.into(), 0.1f32.into(), 0.0]);
    }
    Ok(vec![compare("StartingTemperature: rows 0, 128, 256 at 288 K (x y z w each)", &got, &want, 1e-6)])
}

/// SI §8's impact.
fn si8_impact() -> GpuImpact {
    GpuImpact {
        main_position: [0.5, 0.5],
        secondary_position: [0.5, 0.5],
        main_radius: 0.05,
        secondary_radius: 0.05,
        intersection_ring: 0.02,
        max_intersection_ring: 0.0,
        ring_temperature: 4000.0,
        temperature_change: 7.5e-4,
        atlas_index: 0.0,
        crater_radius: 0.05,
        max_crater_radius: 0.05,
        crater_fraction: 0.1,
        hardness: 0.0,
        kinetic: 1000.0,
        pressure_factor: 1.0,
    }
}

fn impact_job(kernel: Kernel, constants: Constants, map: Map, size: [u32; 2]) -> GpuJob {
    let mut j = job(kernel, constants, tile_groups(TS, 1));
    j = with_buffer(j, "indexBuffer", records_bytes(&[IndexEntry { atlas_index: 0, start: 0, count: 1 }]));
    j = with_buffer(j, "dataBuffer", records_bytes(&[si8_impact()]));
    let name = if kernel == Kernel::ImpactInfluence { "influenceMap" } else { "datamap" };
    with_texture(j, name, map, Access::ReadWrite, size)
}

/// SI §8 and `data/v10/impactarea_example.txt` (US's kernel, quirk bits 0), then FR T2.2's centre texel.
fn impact_area(t: &mut Tester) -> Result<Vec<Check>, String> {
    t.fill(Map::Datamap, 0, [288.0, 0.5, 0.0, 0.0])?;
    let c = ImpactAreaConstants { grid_size: 2.0, tile_size: [1024.0, 512.0], inflation: 1.1, crater_depth: 2.0, quirks: 0 };
    t.run(&[impact_job(Kernel::ImpactArea, Constants::ImpactArea(c), Map::Datamap, t.domain())])?;
    // `data/v10/impactarea_example.txt`, the f32 DXBC emulation (SI §8 rows 6-7: (513, 256) and (512, 256)).
    let oracle: [((u32, u32), [f64; 4]); 5] = [
        ((512, 256), [4000.0, 0.5, 0.0, 0.0]),
        ((513, 256), [4000.0, 0.4950864911079407, 0.049135006964206696, 0.0]),
        ((520, 256), [288.0000305175781, 0.4996490478515625, 0.0035093892365694046, 0.004884533118456602]),
        ((512, 258), [4000.0, 0.49510321021080017, 0.04896781966090202, 0.0]),
        ((530, 262), [288.0, 0.5, 0.0, 0.0]),
    ];
    let mut out = Vec::new();
    for ((i, j), want) in oracle {
        let v = t.texel(Map::Datamap, 0, i, j);
        out.push(compare(&format!("ImpactArea: SI §8 texel ({i}, {j}) (T, y, z, w)"), &v, &want, 2e-6));
    }
    // FR T2.2: the centre texel keeps its bowl: dh = −D (n2 = 0, ρ = 0), y = 0.5 + 0.1·dh, z = D.
    t.fill(Map::Datamap, 0, [288.0, 0.5, 0.0, 0.0])?;
    let c = ImpactAreaConstants { quirks: QUIRK_T2_2_CRATER_CENTRE, ..c };
    t.run(&[impact_job(Kernel::ImpactArea, Constants::ImpactArea(c), Map::Datamap, t.domain())])?;
    let kk = (0.05f32 * 0.63661975).clamp(0.0, 1.0);
    let depth = (1.0 - kk).powi(8) * (kk * 2.0);
    let v = t.texel(Map::Datamap, 0, 512, 256);
    out.push(compare(
        "ImpactArea: the crater's centre (512, 256) with the T2.2 bit",
        &v,
        &[4000.0, f64::from(-depth * 0.1 + 0.5), f64::from(depth), 0.0],
        2e-6,
    ));
    Ok(out)
}

/// `ImpactInfluence` (no worked value in the specs): the centre texel gains `pressureFactor` (q = 0), a texel far
/// outside nothing; then a job's `clear_after` zeroes the map.
fn impact_influence(t: &mut Tester) -> Result<Vec<Check>, String> {
    let c = GridConstants48 { grid_size: 2.0, tile_size: [1024.0, 512.0], quirks: 0 };
    let j = impact_job(Kernel::ImpactInfluence, Constants::Grid48(c), Map::InfluenceMap, t.domain());
    t.run(&[j.clone()])?;
    let centre = t.read(Tex::Influence, [512, 256], [1, 1], 1)[0];
    let far = t.read(Tex::Influence, [100, 100], [1, 1], 1)[0];
    let mut out = vec![compare("ImpactInfluence: centre and a far texel", &[centre, far], &[1.0, 0.0], 1e-6)];
    let mut cleared = j;
    cleared.clear_after = Some(Map::InfluenceMap);
    t.run(&[cleared])?;
    let after = t.read(Tex::Influence, [512, 256], [1, 1], 1)[0];
    out.push(compare("clear_after of the influence map", &[after], &[0.0], 0.0));
    Ok(out)
}

/// `HeatArea` (`.asm` only, no worked value in the specs): a source of 100 K over the centre texel (q = 1, the texel
/// wholly covered) makes it 388 K with `_Displace = 1` (`heat·q + T`), a far texel stays 288 K, y z w unchanged.
fn heat_area(t: &mut Tester) -> Result<Vec<Check>, String> {
    t.fill(Map::Datamap, 0, [288.0, 0.5, 0.0, 0.25])?;
    let c = HeatAreaConstants { grid_size: 2.0, tile_size: [1024.0, 512.0], displace: 1.0, inflation: 1.1, quirks: 0 };
    let mut j = job(Kernel::HeatArea, Constants::HeatArea(c), tile_groups(TS, 1));
    j = with_buffer(j, "indexBuffer", records_bytes(&[IndexEntry { atlas_index: 0, start: 0, count: 1 }]));
    let heat = GpuHeat { position: [0.5, 0.5], radius: 0.02, value: 100.0, atlas_index: 0.0, ..Default::default() };
    j = with_buffer(j, "dataBuffer", records_bytes(&[heat]));
    j = with_texture(j, "datamap", Map::Datamap, Access::ReadWrite, t.domain());
    t.run(&[j])?;
    let mut got = t.texel(Map::Datamap, 0, 512, 256).to_vec();
    got.extend(t.texel(Map::Datamap, 0, 100, 100));
    Ok(vec![compare("HeatArea: centre and far texel (T, y, z, w each)", &got, &[388.0, 0.5, 0.0, 0.25, 288.0, 0.5, 0.0, 0.25], 1e-5)])
}

/// The kernel's bilinear resampling on the CPU (SI §5.2; Reorder__v0.asm 37-125): a neighbour's column wraps in
/// longitude, and on a row beyond a pole it is mirrored and the row kept.
fn reorder_reference(src: &dyn Fn(u32, u32) -> [f32; 4], s: [f32; 2], tile_origin: [f32; 2], ots: [f32; 2]) -> [f32; 4] {
    let f0 = [s[0].floor(), s[1].floor()];
    let fr = [s[0] - f0[0], s[1] - f0[1]];
    let (x0, y0) = (f0[0], f0[1]);
    let lx0 = x0 - tile_origin[0];
    let ly0 = y0 - tile_origin[1];
    let edge = |x: f32, pole: bool| {
        let w = if x >= ots[0] { 0.0 } else { x };
        let w = if w < 0.0 { ots[0] - 1.0 } else { w };
        if pole { ots[0] - 1.0 - w } else { w }
    };
    let pole1 = ly0 + 1.0 >= ots[1];
    let y1 = ly0 + 1.0 - if pole1 { 1.0 } else { 0.0 };
    let at = |x: f32, y: f32| src((tile_origin[0] + x) as u32, (tile_origin[1] + y) as u32);
    let (s00, s10, s01, s11) = (at(lx0, ly0), at(edge(lx0 + 1.0, false), ly0), at(edge(lx0, pole1), y1), at(edge(lx0 + 1.0, pole1), y1));
    let w = [(1.0 - fr[1]) * (1.0 - fr[0]), fr[0] * (1.0 - fr[1]), fr[1] * (1.0 - fr[0]), fr[1] * fr[0]];
    std::array::from_fn(|c| w[0] * s00[c] + w[1] * s10[c] + w[2] * s01[c] + w[3] * s11[c])
}

/// A 4×4 grid's tile 5 resampled into the 2×2 grid's tile 0 (`_Displacement = 1`), at the interior, the longitude seam
/// and the north pole's row, against the CPU's bilinear rule.
fn reorder(t: &mut Tester) -> Result<Vec<Check>, String> {
    let ots = [512u32, 256];
    let f = |i: u32, j: u32| [i as f32 * 0.5, j as f32, (i as f32 * 0.1).sin() + (j as f32 * 0.07).cos(), (i * j) as f32 * 1e-3];
    let texels: Vec<[f32; 4]> = (0..ots[1]).flat_map(|j| (0..ots[0]).map(move |i| f(i, j))).collect();
    t.seed(Map::Datamap, 5, 4, ots, texels)?;
    let c = ReorderConstants { grid_size: 2.0, tile_size: [1024.0, 512.0], small_grid_size: 4.0, displacement: 1.0, quirks: 0 };
    let mut j = job(Kernel::Reorder, Constants::Reorder(c), tile_groups(TS, 1));
    j = with_texture(j, "source", Map::Datamap, Access::Read, t.domain());
    j = with_buffer(j, "dataBuffer", records_bytes(&[GpuInt { value: 5 }]));
    j = with_buffer(j, "indexBuffer", records_bytes(&[GpuInt { value: 0 }]));
    j = with_texture(j, "target", Map::TempSurface, Access::ReadWrite, t.domain());
    j.swap_after = Some((Map::Datamap, Map::TempSurface));
    t.run(&[j])?;
    // Old tile 5 = column 1, row 1 of the 4×4 grid: its first texel (512, 256) of the atlas.
    let origin = [512.0f32, 256.0];
    let src = |x: u32, y: u32| f(x - 512, y - 256);
    let mut got = Vec::new();
    let mut want = Vec::new();
    for (li, lj) in [(10u32, 20u32), (301, 177), (1023, 100), (500, 511), (1023, 511)] {
        let s = [origin[0] + 0.5 * li as f32, origin[1] + 0.5 * lj as f32];
        got.extend(t.texel(Map::Datamap, 0, li, lj));
        want.extend(reorder_reference(&src, s, origin, [ots[0] as f32, ots[1] as f32]).map(f64::from));
    }
    Ok(vec![compare("Reorder: 4×4 grid tile 5 into 2×2 tile 0 at (10,20) (301,177) (1023,100) seam (500,511) pole (1023,511)", &got, &want, 2e-6)])
}

/// STF §8 (`data/v11/h1_temp_example.txt`): one equatorial cell, the Sun overhead, 3600 s: Tout 288.006927 K; with a
/// surface heat capacity below 1 the cell jumps to Teq 360.035858 K.
fn compute_temperature(t: &mut Tester) -> Result<Vec<Check>, String> {
    let mut out = Vec::new();
    let shc_water = (70.0 * 75.3270034790039 * 1000.0 * 1000.0 / 18.01527976989746f64) as f32;
    for (shc, want, what) in [(shc_water, 288.006927, "Tout"), (0.5, 360.035858, "Teq (heat capacity below 1)")] {
        t.fill(Map::Datamap, 0, [288.0, 0.5, 0.0, 0.0])?;
        let r = 6.371e6f64;
        let pod = PerObjectData {
            albedo: 0.3,
            non_directional_power: (4.0 * std::f64::consts::PI * r * r * 5.6704e-8 * 2.725f64.powi(4)) as f32,
            radius: r as f32,
            mass: 5.972e24,
            surface_heat_capacity: shc,
            heating_flags: 1,
            ..Default::default()
        };
        let pot = PerObjectTransform { rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() };
        let sun = GpuRadiationSource { position: [1.496e11, 0.0, 0.0], luminosity: 3.828e26 };
        let c = ComputeTemperatureConstants {
            grid_size: 2.0,
            tile_size: [1024.0, 512.0],
            delta: 3600.0,
            radiative_source_count: 1.0,
            heat_flow_capacity: 2.08e-7,
            quirks: 0,
        };
        let mut j = job(Kernel::ComputeTemperature, Constants::ComputeTemperature(c), tile_groups(TS, 1));
        j = with_buffer(j, "_RadiativeSources", records_bytes(&[sun]));
        j = with_buffer(j, "perObjectData", records_bytes(&[pod]));
        j = with_buffer(j, "perObjectTransform", records_bytes(&[pot]));
        j = with_buffer(j, "indexBuffer", records_bytes(&[GpuInt { value: 0 }]));
        j = with_texture(j, "source", Map::Datamap, Access::Read, t.domain());
        j = with_texture(j, "target", Map::TempSurface, Access::ReadWrite, t.domain());
        j.swap_after = Some((Map::Datamap, Map::TempSurface));
        t.run(&[j])?;
        let v = t.texel(Map::Datamap, 0, 0, 256);
        out.push(compare(&format!("ComputeTemperature: STF §8 {what} at the equator (0, 256)"), &[v[0]], &[want], 2e-7));
    }
    Ok(out)
}

/// A reduction's chain of jobs as the core makes it (SI §5.9 `Reduce`): passes of `scansize` 2 down to 2×1 per tile,
/// the readback on the last one.
fn chain(first: Kernel, later: Kernel, sources: &[Map], constants: &dyn Fn(bool, u32) -> Constants, pod: Option<Vec<u8>>, id: u64) -> Vec<GpuJob> {
    let mut jobs = Vec::new();
    let mut src: Vec<Map> = sources.to_vec();
    let mut src_size = [RES * 2, RES];
    let mut remaining = RES / G;
    let mut pass = 0u8;
    loop {
        let scan = if remaining % 2 == 0 { 2 } else { 1 };
        remaining /= scan;
        let h = src_size[1] / scan;
        let dst_size = [h * 2, h];
        let dst: Vec<Map> = (0..src.len()).map(|k| Map::Reduction { readback: ReadbackId(id), slot: k as u8, pass }).collect();
        let ts = [src_size[0] as f32 / G as f32, src_size[1] as f32 / G as f32];
        let mut c = constants(pass == 0, scan);
        if let Constants::Reduce(r) = &mut c {
            r.grid_size = G as f32;
            r.tile_size = ts;
        }
        if let Constants::SelectChannel(r) = &mut c {
            r.grid_size = G as f32;
            r.tile_size = ts;
        }
        if let Constants::ComputeReduction(r) = &mut c {
            r.grid_size = G as f32;
            r.tile_size = ts;
        }
        if let Constants::SeaLevelCurve(r) = &mut c {
            r.grid_size = G as f32;
            r.tile_size = ts;
        }
        let kernel = if pass == 0 { first } else { later };
        let mut j = job(kernel, c, tile_groups([dst_size[0] / G, dst_size[1] / G], G * G));
        let many = src.len() > 1 || kernel == Kernel::ReduceMaterialSums;
        let names = if many { ["source", "source1", "source2", "source3"] } else { ["source", "", "", ""] };
        for (name, &m) in names.iter().zip(&src) {
            j = with_texture(j, name, m, Access::Read, src_size);
        }
        if pass == 0
            && let Some(p) = &pod
        {
            j = with_buffer(j, "perObjectData", p.clone());
        }
        let tnames = if many { ["target", "target1", "target2", "target3"] } else { ["target", "", "", ""] };
        for (name, &m) in tnames.iter().zip(&dst) {
            j = with_texture(j, name, m, Access::ReadWrite, dst_size);
        }
        jobs.push(j);
        src = dst;
        src_size = dst_size;
        pass += 1;
        if remaining <= 1 {
            break;
        }
    }
    let last = jobs.last_mut().expect("a chain has a pass");
    last.readback = Some(ReadbackRequest { id: ReadbackId(id), kind: ReadbackKind::Elevation, sources: src, size: [2 * G, G] });
    jobs
}

/// The solid angle of a tile row (f64): `dLon·|sin(j·dLat + π/2) + sin(−((j + 1)·dLat + π/2))|`.
fn row_area(j: u32) -> f64 {
    let (dlon, dlat) = (std::f64::consts::TAU / f64::from(TS[0]), std::f64::consts::PI / f64::from(TS[1]));
    let jf = f64::from(j);
    dlon * ((jf * dlat + std::f64::consts::FRAC_PI_2).sin() + (-((jf * dlat + dlat) + std::f64::consts::FRAC_PI_2)).sin()).abs()
}

/// A smooth field over a tile, different in each tile and channel, all above 0.
fn field(a: u32, i: u32, j: u32) -> [f32; 4] {
    let (x, y) = (i as f32 / TS[0] as f32, j as f32 / TS[1] as f32);
    [
        200.0 + 100.0 * a as f32 + 50.0 * (6.0 * x).sin() * (3.0 * y).cos(),
        0.2 + 0.1 * a as f32 + 0.15 * (4.0 * x + y).sin().abs(),
        0.01 * (1.0 + (9.0 * y).cos()),
        0.5,
    ]
}

/// Every reduction chain on four seeded tiles, each final texel (a tile's left or right half) against a CPU reduction
/// (f64) of the same texels: max and min exactly, area means and sums to 2e-6 relative.
fn reductions(t: &mut Tester) -> Result<Vec<Check>, String> {
    for a in 0..4u32 {
        let texels: Vec<[f32; 4]> = (0..TS[1]).flat_map(|j| (0..TS[0]).map(move |i| field(a, i, j))).collect();
        t.seed(Map::Datamap, a as i32, G, TS, texels.clone())?;
        for k in 0..4u8 {
            let m: Vec<[f32; 4]> = texels.iter().map(|v| [v[1] * (1.0 + f32::from(k)), v[0] * 0.01, v[2], 0.0]).collect();
            t.seed(Map::Material(k), a as i32, G, TS, m)?;
        }
    }
    // The CPU's view: per tile and half, (max, min, Σ v·dΩ, Σ dΩ, Σ v) of a value of the texel.
    let half = |a: u32, h: u32, value: &dyn Fn([f32; 4]) -> f64| {
        let (mut mx, mut mn, mut sw, mut w, mut s) = (f64::MIN, f64::MAX, 0.0, 0.0, 0.0);
        for j in 0..TS[1] {
            let area = row_area(j);
            for i in h * TS[0] / 2..(h + 1) * TS[0] / 2 {
                let v = value(field(a, i, j));
                mx = mx.max(v);
                mn = mn.min(v);
                sw += v * area;
                w += area;
                s += v;
            }
        }
        (mx, mn, sw, w, s)
    };
    let er = 21000.0f32;
    let (sl, lr) = (9000.0f32, 0.0065f32);
    let pods: Vec<PerObjectData> = (0..4).map(|_| PerObjectData { elevation_range: er, sea_level_elevation: sl, lapse_rate: lr, ..Default::default() }).collect();
    let pod = records_bytes(&pods);
    let surface = move |v: [f32; 4]| -> f64 {
        let h = (v[1] * er - sl).max(0.0);
        f64::from((-h * lr + v[0]).max(0.0))
    };
    type Expect = Box<dyn Fn(u32, u32) -> Vec<f64>>;
    let cases: Vec<(&str, Vec<GpuJob>, usize, Expect)> = vec![
        (
            "ReduceElevation chain (max, min, area mean, Σ y·dΩ)",
            chain(
                Kernel::ReduceElevation,
                Kernel::ReduceElevationSecondPass,
                &[Map::Datamap],
                &|_, s| Constants::Reduce(ReduceConstants { scansize: s, use_area: 1, ..Default::default() }),
                None,
                11,
            ),
            1,
            Box::new(move |a, h| {
                let (mx, mn, sw, w, _) = half(a, h, &|v| f64::from(v[1]));
                vec![mx, mn, sw / w, sw]
            }),
        ),
        (
            "SelectChannel + ComputeReduction chain, lapse-corrected (max, min, area mean, sum)",
            chain(
                Kernel::ReduceTemperatureSelectChannel,
                Kernel::ReduceTemperatureComputeReduction,
                &[Map::Datamap],
                &|first, s| {
                    if first {
                        Constants::SelectChannel(SelectChannelConstants { channel: 0, scansize: s, use_area: 1, use_lapse: 1, ..Default::default() })
                    } else {
                        Constants::ComputeReduction(ComputeReductionConstants { scansize: s, use_area: 1, ..Default::default() })
                    }
                },
                Some(pod),
                12,
            ),
            1,
            Box::new(move |a, h| {
                let (mx, mn, sw, w, s) = half(a, h, &surface);
                vec![mx, mn, sw / w, s]
            }),
        ),
        (
            "ReduceSeaLevelCurve chain (volume to levels 0.3, 0.4, 0.6, 0.8)",
            chain(
                Kernel::ReduceSeaLevelCurve,
                Kernel::ReduceSeaLevelCurveComputeSumReduction,
                &[Map::Datamap],
                &|_, s| Constants::SeaLevelCurve(SeaLevelCurveConstants { scansize: s, ..Default::default() }),
                None,
                13,
            ),
            1,
            Box::new(move |a, h| {
                [0.3f32, 0.4, 0.6, 0.8].iter().map(|&l| half(a, h, &|v| f64::from((l - v[1]).max(0.0))).2).collect()
            }),
        ),
        (
            "ReduceMaterialSums chain, slot 2 (Σ x·dΩ, Σ y·dΩ, Σ z·dΩ, 0)",
            chain(
                Kernel::ReduceMaterialSums,
                Kernel::ReduceMaterialSums,
                &[Map::Material(0), Map::Material(1), Map::Material(2), Map::Material(3)],
                &|first, s| Constants::Reduce(ReduceConstants { scansize: s, use_area: u32::from(first), ..Default::default() }),
                None,
                14,
            ),
            4,
            Box::new(move |a, h| {
                let x = half(a, h, &|v| f64::from(v[1] * 3.0)).2;
                let y = half(a, h, &|v| f64::from(v[0] * 0.01)).2;
                let z = half(a, h, &|v| f64::from(v[2])).2;
                vec![x, y, z, 0.0]
            }),
        ),
    ];
    let mut out = Vec::new();
    for (name, jobs, sources, expect) in cases {
        let id = jobs.last().and_then(|j| j.readback.as_ref()).map(|r| r.id).ok_or("no readback")?;
        t.run(&jobs)?;
        let answers = t.inbox.take_for(0, 1);
        let Some((_, data)) = answers.into_iter().find(|a| a.0 == id) else { return Err(format!("{name}: no readback arrived")) };
        if data.len() != (4 * 2 * G * G) as usize * sources {
            return Err(format!("{name}: {} floats read back", data.len()));
        }
        // The last source (slot 2 of the material sums is the third image): texel pair (2c, 2c+1) of row r = tile r·G + c.
        let image = if sources == 4 { 2 } else { 0 };
        let mut got = Vec::new();
        let mut want = Vec::new();
        for a in 0..4u32 {
            for h in 0..2u32 {
                let (c, r) = (a % G, a / G);
                let at = image * (4 * 2 * G * G) as usize + 4 * (r * 2 * G + 2 * c + h) as usize;
                got.extend_from_slice(&data[at..at + 4]);
                want.extend(expect(a, h));
            }
        }
        // Area-weighted sums take each row's solid angle as the difference of two nearly equal sines (`band_area`), so
        // the GPU's sine (about 5e-7 off) moves a row's area by up to ~1e-4: US's own kernels do the same on D3D.
        let tol = if name.contains("SelectChannel") { 2e-6 } else { 1e-4 };
        out.push(compare(&format!("{name}, 4 tiles × 2 halves, through the readback"), &got, &want, tol));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use bevy::render::settings::{Backends, RenderResources, WgpuSettings};

    use super::*;

    fn shader_file(file: &str) -> Result<String, String> {
        Ok(crate::shader_text::shader(&format!("usim/surface/{file}")))
    }

    /// Every check of `throw selftest` passes on this machine's GPU (needs a Vulkan GPU: ignored by default).
    #[test]
    #[ignore]
    fn surface_kernels_match_their_worked_values() {
        let RenderResources(device, queue, ..) =
            bevy::tasks::block_on(bevy::render::renderer::initialize_renderer(Backends::VULKAN, None, &WgpuSettings::default()));
        let checks = run_all(&device, &queue, &shader_file);
        for c in &checks {
            println!("{}", c.line());
        }
        let failed: Vec<&str> = checks.iter().filter(|c| !c.pass).map(|c| c.name.as_str()).collect();
        assert!(failed.is_empty(), "failed: {failed:?}");
        assert!(checks.len() >= 15, "{} checks", checks.len());
    }

    /// The recorded scene R6b replayed with the grid on (`us_tests::r6b_replay`; needs a Vulkan GPU with 2 GB free and
    /// the decompile: `US_DECOMP`, default `C:/Users/liamw/Desktop/us decomp`). Prints Earth's numbers by frame.
    #[test]
    #[ignore]
    fn r6b_replay_with_the_grid() {
        let root = std::env::var("US_DECOMP").unwrap_or_else(|_| "C:/Users/liamw/Desktop/us decomp".to_string());
        let csv = std::fs::read_to_string(format!("{root}/runtime/captures/R6/R6b_asteroid10km_30kms/frames.csv")).expect("R6b's frames.csv");
        let RenderResources(device, queue, ..) =
            bevy::tasks::block_on(bevy::render::renderer::initialize_renderer(Backends::VULKAN, None, &WgpuSettings::default()));
        let kernels = kernels::build_direct(&device, &shader_file).expect("the kernels");
        let atlas = atlas::make_set(&device, &queue, 2048, 4).expect("a 4096×2048 set");
        let mut t = Tester { device: &device, queue: &queue, kernels, atlas, roles: Roles::identity(4), exec: Executor::default(), inbox: Inbox::default() };
        for line in us_tests::r6b_replay(&mut t, &csv).expect("the replay") {
            println!("{line}");
        }
    }

    /// Where the grid's GPU time goes (`throw_surface/elapsed_gpu` in the game): an Earth collision at US's largest atlas
    /// (a 3,475 km rock at 9 km/s, 600 s/s), each job of a frame before and one after contact run 20 times in one
    /// submit, the wall time per run less an empty submit's, summed by kernel; and every 10th frame whole. Needs a
    /// Vulkan GPU: ignored.
    #[test]
    #[ignore]
    fn surface_kernel_costs() {
        use bevy::math::DVec3;
        use se_core::usim::{self, CreationRandom, RockMix, Settings};
        let RenderResources(device, queue, ..) =
            bevy::tasks::block_on(bevy::render::renderer::initialize_renderer(Backends::VULKAN, None, &WgpuSettings::default()));
        let kernels = kernels::build_direct(&device, &shader_file).expect("the kernels");
        let atlas = atlas::make_set(&device, &queue, 2048, 4).expect("a 4096×2048 set");
        let mut t = Tester { device: &device, queue: &queue, kernels, atlas, roles: Roles::identity(4), exec: Executor::default(), inbox: Inbox::default() };
        let mut w = us_tests::world_at(2048, Settings::default(), 600.0).unwrap();
        w.add_body(usim::from_mass_and_radius("Earth", 5.972e24, 6.371e6, None, Some(288.0), &mut CreationRandom::new(7)).unwrap()).unwrap();
        let mut rock = usim::rock(1.7375e6, RockMix::Rock, true, Some(250.0)).unwrap();
        rock.position.value = DVec3::new(0.0, 0.0, 1.4e7);
        rock.velocity.value = DVec3::new(0.0, 0.0, -9.0e3);
        w.add_body(rock).unwrap();
        let repeat = 20;
        let time = |t: &mut Tester, jobs: &[GpuJob]| -> f64 {
            let t0 = std::time::Instant::now();
            t.run(jobs).unwrap();
            t0.elapsed().as_secs_f64() * 1000.0
        };
        let base = (0..5).map(|_| time(&mut t, &[])).fold(f64::INFINITY, f64::min);
        for frame in 0..200 {
            let mut jobs = w.take_surface_frame().jobs;
            super::super::hook::skip_render_only(&mut jobs);
            // The whole frame every 10 frames (its cost grows with the materials in play and the impact records).
            if frame % 10 == 0 {
                let one: Vec<GpuJob> = jobs
                    .iter()
                    .cloned()
                    .map(|mut j| {
                        j.readback = None;
                        j.uploads.clear();
                        j
                    })
                    .collect();
                let all: Vec<GpuJob> = one.iter().cycle().take(one.len() * repeat).cloned().collect();
                println!("frame {frame}: {} jobs, {:.3} ms", one.len(), (time(&mut t, &all) - base) / repeat as f64);
            }
            if (40..44).contains(&frame) || (150..153).contains(&frame) {
                let mut cost: std::collections::BTreeMap<&str, (f64, usize)> = std::collections::BTreeMap::new();
                for job in &jobs {
                    let mut one = job.clone();
                    one.readback = None;
                    one.uploads.clear();
                    let ms = (time(&mut t, &vec![one; repeat]) - base) / repeat as f64;
                    let e = cost.entry(job.kernel.kernel_name()).or_default();
                    e.0 += ms;
                    e.1 += 1;
                }
                let total: f64 = cost.values().map(|c| c.0).sum();
                println!("frame {frame} ({} tiles, grid {}): {total:.3} ms a frame", w.surface_atlas().tiles.len(), w.surface_atlas().grid_size);
                for (k, (ms, n)) in &cost {
                    println!("  {k}: {ms:.3} ms ({n} jobs)");
                }
            }
            t.run(&jobs).unwrap();
            for (id, data) in t.inbox.take_for(0, 1) {
                let _ = w.give_surface_readback(id, &data);
            }
            let dt = 1.0 / 60.0;
            w.step_frame(se_core::usim::FrameInput { delta_time: dt, smooth_delta_time: dt, speed: 600.0, budget: se_core::usim::SubstepBudget::Unbudgeted, fps: 60.0, tick_count: 0 });
        }
    }

    #[test]
    fn a_chain_ends_at_two_texels_a_tile() {
        let jobs = chain(Kernel::ReduceElevation, Kernel::ReduceElevationSecondPass, &[Map::Datamap], &|_, s| {
            Constants::Reduce(ReduceConstants { scansize: s, ..Default::default() })
        }, None, 1);
        // 512 rows a tile halve to 1: nine passes, the last 4×2 texels for the 2×2 grid.
        assert_eq!(jobs.len(), 9);
        assert_eq!(jobs[0].kernel, Kernel::ReduceElevation);
        assert_eq!(jobs[8].textures.last().map(|t| t.size), Some([4, 2]));
        assert!(jobs[8].readback.is_some());
    }
}
