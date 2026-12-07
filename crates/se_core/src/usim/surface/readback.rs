//! `SurfaceReadbackGroup` (SI §4, §5.9; STF §5.3, §5.6.2): the dispatcher's playback, then the four readback systems:
//! each keeps one request in flight, notes the per-tile factors at request time, and resolves the data the game hands
//! back at the next frame's turn.

use glam::Vec4;

use super::geometry::safe_dispatch;
use super::{
    kernel_quirks, playback, Access, ComputeReductionConstants, Constants, GpuJob, Kernel, Map, ReadbackId,
    ReadbackKind, ReadbackRequest, ReduceConstants, SeaLevelCurveConstants, SelectChannelConstants, SharedBuffer,
    Surface, SurfaceMaterial, SurfaceMaterialFlags,
};
use crate::usim::materials::{material, MaterialBucket};
use crate::usim::quirks::Quirks;
use crate::usim::world::{UsWorld, UsimError};

/// A request in flight.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct InFlight {
    pub id: ReadbackId,
    /// `ResolveTemperatureReadbackJob.SeaLevel` for this request (the temperature readback only).
    pub sea_level: bool,
    /// Floats the game must hand back.
    pub expected: usize,
    /// `None`: not arrived; `Some(None)`: the readback failed; `Some(Some(texels))`: arrived.
    pub data: Option<Option<Vec<[f32; 4]>>>,
}

/// One readback system's state: its request and the factors it noted (`requestFactors`, grow-only as US's).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ReadbackSlot {
    pub in_flight: Option<InFlight>,
    /// `float4(ElevationRange, (float)R, (float)M, ScaleEpoch)` per atlas index.
    pub factors: Vec<[f32; 4]>,
    /// `requestMaterialEpochs` (the material-sums readback only).
    pub material_epochs: Vec<i32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Readbacks {
    pub temperature: ReadbackSlot,
    pub sea_level: ReadbackSlot,
    pub material_sums: ReadbackSlot,
    pub elevation: ReadbackSlot,
    /// `SurfaceReadbackTemperatureSystem.seaLevelRequest`.
    pub sea_level_request: i32,
    pub next_id: u64,
}

impl Readbacks {
    /// `UsWorld::give_surface_readback`: the data of an in-flight request (US's `request.done` from then on).
    pub fn arrive(&mut self, id: ReadbackId, data: &[f32]) -> Result<(), UsimError> {
        let slot = [&mut self.temperature, &mut self.sea_level, &mut self.material_sums, &mut self.elevation]
            .into_iter()
            .find_map(|s| s.in_flight.as_mut().filter(|f| f.id == id && f.data.is_none()))
            .ok_or(UsimError::Rejected("readback", "no such request in flight"))?;
        if data.is_empty() {
            slot.data = Some(None);
            return Ok(());
        }
        if data.len() != slot.expected {
            return Err(UsimError::Rejected("readback", "wrong data length for the request"));
        }
        slot.data = Some(Some(data.as_chunks::<4>().0.to_vec()));
        Ok(())
    }
}

/// SI §4: `SurfaceSimulationDispatchSystem.OnUpdate` (first in the Readback group): `Playback()`, then `Clear()`.
/// Before it, the port's rule (B5): a world holds only the newest frame's jobs, so the last frame's, if the game did
/// not take them, are dropped; their readbacks stay in flight, never answered.
pub(crate) fn surface_simulation_dispatch_system(w: &mut UsWorld) {
    w.surface.frame.clear();
    playback(w);
}

/// SI §5.9: `SurfaceReadbackProcessorSystem.ChooseScanSize`: 2 for an even remainder, else 1.
fn choose_scan_size(remaining: i32) -> i32 {
    let mut n = 2;
    while n > 1 && remaining % n != 0 {
        n >>= 1;
    }
    n
}

/// One reduction to queue (SI §5.9 `Reduce`): its sources, kernels and per-pass constants.
struct Reduction<'a> {
    id: ReadbackId,
    sources: Vec<Map>,
    first: Kernel,
    later: Kernel,
    constants: &'a dyn Fn(bool, u32, [f32; 2]) -> Constants,
    per_object_data: bool,
}

/// SI §5.9: `SurfaceReadbackProcessorSystem.Reduce` (and `ReduceForMaterialSums`, four maps at a time): passes that
/// shrink every tile by the scan size until it is 2×1 texels. Returns the final maps, each (2G, G).
fn reduce(w: &mut UsWorld, r: Reduction) -> Vec<Map> {
    let config = w.surface.config;
    let g = config.grid_size;
    let quirks = kernel_quirks(&w.quirks);
    let per_object = w.surface.buffers.get(SharedBuffer::PerObjectData).to_vec();
    let mut finals = Vec::new();
    for (batch_index, batch) in r.sources.chunks(4).enumerate() {
        let mut src: Vec<Map> = batch.to_vec();
        let mut src_size = config.domain_size();
        let mut remaining = (src_size[1] / g).max(1);
        let mut pass = 0u8;
        loop {
            let scan = choose_scan_size(remaining);
            remaining /= scan;
            let h = src_size[1] / scan;
            let dst_size = [h * 2, h];
            let dst: Vec<Map> = (0..src.len())
                .map(|k| Map::Reduction { readback: r.id, slot: (batch_index * 4 + k) as u8, pass })
                .collect();
            let ts = [src_size[0] as f32 / g as f32, src_size[1] as f32 / g as f32];
            let kernel = if pass == 0 { r.first } else { r.later };
            let mut constants = (r.constants)(pass == 0, scan as u32, ts);
            constants.set_grid(g as f32, ts);
            constants.set_quirks(quirks);
            let mut job = GpuJob::new(kernel, constants, (g * g) as u32);
            job.groups = safe_dispatch([dst_size[0] / g, dst_size[1] / g], (g * g) as u32);
            let s = [src_size[0] as u32, src_size[1] as u32];
            let d = [dst_size[0] as u32, dst_size[1] as u32];
            let names = if src.len() > 1 || kernel == Kernel::ReduceMaterialSums {
                (["source", "source1", "source2", "source3"], ["target", "target1", "target2", "target3"])
            } else {
                (["source", "", "", ""], ["target", "", "", ""])
            };
            for (name, &map) in names.0.iter().zip(&src) {
                job = job.texture(name, map, Access::Read, s);
            }
            if r.per_object_data && pass == 0 {
                job = job.buffer("perObjectData", per_object.clone());
            }
            for (name, &map) in names.1.iter().zip(&dst) {
                job = job.texture(name, map, Access::ReadWrite, d);
            }
            w.surface.frame.push(job);
            src = dst;
            src_size = dst_size;
            pass += 1;
            if remaining <= 1 {
                break;
            }
        }
        finals.extend(src);
    }
    finals
}

/// SI §5.9: `CaptureReadbackFactorsJob` (every surface with an index in range) after `CaptureRequestFactors` grew
/// the array to `max(1, G²)`.
fn capture_factors(w: &UsWorld, factors: &mut Vec<[f32; 4]>) {
    let g = w.surface.config.grid_size;
    let n = (g * g).max(1) as usize;
    if factors.len() < n {
        *factors = vec![[0.0; 4]; n];
    }
    for (_, b) in w.bodies.iter().filter(|(_, b)| !b.is_pending()) {
        let Some(s) = b.surface else { continue };
        if s.atlas_index >= 0 && (s.atlas_index as usize) < factors.len() {
            factors[s.atlas_index as usize] =
                [s.elevation_range, b.radius.value as f32, b.mass.value as f32, s.scale_epoch as f32];
        }
    }
}

/// Starts a request: the reduction's jobs, the request on the last one, the factors noted.
fn request(w: &mut UsWorld, kind: ReadbackKind, sea_level: bool) {
    let id = ReadbackId(w.surface.readbacks.next_id);
    w.surface.readbacks.next_id += 1;
    let config = w.surface.config;
    let use_lapse = !sea_level;
    let (sources, first, later, per_object): (Vec<Map>, Kernel, Kernel, bool) = match kind {
        ReadbackKind::Temperature => {
            (vec![Map::Datamap], Kernel::ReduceTemperatureSelectChannel, Kernel::ReduceTemperatureComputeReduction, true)
        }
        ReadbackKind::SeaLevel => {
            (vec![Map::Datamap], Kernel::ReduceSeaLevelCurve, Kernel::ReduceSeaLevelCurveComputeSumReduction, false)
        }
        ReadbackKind::Elevation => (vec![Map::Datamap], Kernel::ReduceElevation, Kernel::ReduceElevationSecondPass, false),
        ReadbackKind::MaterialSums => (
            (0..config.material_slots).map(|s| Map::Material(s as u8)).collect(),
            Kernel::ReduceMaterialSums,
            Kernel::ReduceMaterialSums,
            false,
        ),
    };
    let constants = move |first: bool, scan: u32, _ts: [f32; 2]| -> Constants {
        match kind {
            // `Reduce(datamap, reduceTemperature, 0, useArea: true, useLapse: seaLevelRequest == 0)`.
            ReadbackKind::Temperature if first => Constants::SelectChannel(SelectChannelConstants {
                channel: 0,
                scansize: scan,
                use_area: 1,
                use_lapse: use_lapse as u32,
                ..Default::default()
            }),
            ReadbackKind::Temperature => {
                Constants::ComputeReduction(ComputeReductionConstants { scansize: scan, use_area: 1, ..Default::default() })
            }
            // `useArea: false` (not in this kernel's cbuffer).
            ReadbackKind::SeaLevel => Constants::SeaLevelCurve(SeaLevelCurveConstants { scansize: scan, ..Default::default() }),
            ReadbackKind::Elevation => Constants::Reduce(ReduceConstants { scansize: scan, use_area: 1, ..Default::default() }),
            // `useArea` on the first pass only.
            ReadbackKind::MaterialSums => {
                Constants::Reduce(ReduceConstants { scansize: scan, use_area: first as u32, ..Default::default() })
            }
        }
    };
    let n_sources = sources.len();
    let finals = reduce(w, Reduction { id, sources, first, later, constants: &constants, per_object_data: per_object });
    let g = config.grid_size as u32;
    if let Some(last) = w.surface.frame.last_mut() {
        last.readback = Some(ReadbackRequest { id, kind, sources: finals, size: [2 * g, g] });
    }
    let expected = 4 * (2 * g * g) as usize * n_sources;
    let mut slot = std::mem::take(slot_of(&mut w.surface.readbacks, kind));
    capture_factors(w, &mut slot.factors);
    if kind == ReadbackKind::MaterialSums {
        // `CaptureMaterialEpochs`.
        let n = (config.grid_size * config.grid_size).max(1) as usize;
        if slot.material_epochs.len() < n {
            slot.material_epochs = vec![0; n];
        }
        for (_, b) in w.bodies.iter().filter(|(_, b)| !b.is_pending()) {
            if let Some(s) = b.surface.filter(|s| s.atlas_index >= 0 && (s.atlas_index as usize) < n) {
                slot.material_epochs[s.atlas_index as usize] = s.material_epoch;
            }
        }
    }
    slot.in_flight = Some(InFlight { id, sea_level, expected, data: None });
    *slot_of(&mut w.surface.readbacks, kind) = slot;
}

fn slot_of(r: &mut Readbacks, kind: ReadbackKind) -> &mut ReadbackSlot {
    match kind {
        ReadbackKind::Temperature => &mut r.temperature,
        ReadbackKind::SeaLevel => &mut r.sea_level,
        ReadbackKind::MaterialSums => &mut r.material_sums,
        ReadbackKind::Elevation => &mut r.elevation,
    }
}

/// `SurfaceReadbackProcessorSystem.OnUpdate`'s poll: an arrived request is taken (a failed one is just dropped).
fn poll(w: &mut UsWorld, kind: ReadbackKind) -> Option<(InFlight, Vec<[f32; 4]>, ReadbackSlot)> {
    let slot = slot_of(&mut w.surface.readbacks, kind);
    let arrived = slot.in_flight.as_ref().is_some_and(|f| f.data.is_some());
    if !arrived {
        return None;
    }
    let mut f = slot.in_flight.take()?;
    let data = f.data.take()??;
    Some((f, data, slot.clone()))
}

/// SI §5.9: `ResolveReadbackBufferJob`: the two texels of each tile merged (max, min, mean of z, sum of w), or summed.
pub(crate) fn resolve_pairs(buffer: &[[f32; 4]], all_sums: bool) -> Vec<[f32; 4]> {
    buffer
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[a, b]| {
            if all_sums {
                [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
            } else {
                [a[0].max(b[0]), a[1].min(b[1]), (a[2] + b[2]) / 2.0, a[3] + b[3]]
            }
        })
        .collect()
}

/// STF §5.3: `ResolveTemperatureReadbackJob.Execute`.
pub(crate) fn resolve_temperature(
    s: &mut Surface,
    resolved: &[[f32; 4]],
    factors: &[[f32; 4]],
    sea_level: bool,
    quirks: &Quirks,
) {
    let a = s.atlas_index;
    if a < 0 || a as usize >= resolved.len() {
        return;
    }
    if (a as usize) < factors.len() && factors[a as usize][3] as i32 != s.scale_epoch {
        return;
    }
    let v = resolved[a as usize];
    let xyz = glam::Vec3::new(v[0], v[1], v[2]);
    if sea_level {
        s.temperature_sea_level = xyz;
    } else {
        s.temperature_surface = xyz;
    }
    if quirks.p1_sea_level_readback_zero_kelvin && sea_level {
        // P1's fix (STF §5.3; US's behaviour: `ResolveTemperatureReadbackJob.cs:118-132`, `TemperatureSystem.cs:1893`):
        // only a surface answer sets `ReadbackReceived`, so the temperature system goes on keeping the body's seeded
        // temperature (or the `Atmosphere` branch's seed of it) until the first one.
    } else {
        // quirk kept (P1; `ResolveTemperatureReadbackJob.cs:132`, `TemperatureSystem.cs:1893`): a sea-level answer
        // also sets `ReadbackReceived`. A body whose tile is handed out in a frame whose readback group resolves a
        // sea-level answer (the tile's epoch is still 0, so the stale data is accepted) has it set before
        // `SurfaceSharedDataSystem` ever seeds `TemperatureSurface` (it skips a body without a tile, and runs before
        // the indexer); the next frames' temperature system copies the unset 0 K until a surface answer arrives.
        s.readback_received = true;
    }
}

/// STF §5.6.2: `ResolveSeaLevelReadbackJob.Execute`.
pub(crate) fn resolve_sea_level(s: &mut Surface, resolved: &[[f32; 4]], factors: &[[f32; 4]]) {
    let a = s.atlas_index;
    if a < 0 || a as usize >= resolved.len() {
        return;
    }
    if (a as usize) < factors.len() && factors[a as usize][3] as i32 != s.scale_epoch {
        return;
    }
    s.sea_level_volume_curve = Vec4::from_array(resolved[a as usize]);
}

/// SI §5.9: `ResolveElevationReadbackJob.Execute` (f32): elevation, the empty volume and the sea level from the
/// tracked liquid volume through the curve (a different inversion from `LevelFromVolume`, STF §5.6.3).
pub(crate) fn resolve_elevation(
    s: &mut Surface,
    radius: f64,
    materials: &[SurfaceMaterial],
    resolved: &[[f32; 4]],
    factors: &[[f32; 4]],
) {
    let a = s.atlas_index;
    if a < 0 || a as usize >= resolved.len() || ((a as usize) < factors.len() && factors[a as usize][3] as i32 != s.scale_epoch) {
        return;
    }
    let v = resolved[a as usize];
    let x = v[0];
    let min = x.min(v[1]);
    s.elevation = glam::Vec3::new(min, x, v[2]) * s.elevation_range;
    let mut volume = 0.0f32;
    for m in materials {
        if let Some(p) = material(m.material_id) {
            volume += m.liquid_mass() / p.params.liquid_density;
        }
    }
    let empty = std::f32::consts::PI * 4.0 - v[3];
    s.empty_elevation_volume = empty;
    let f = factors.get(a as usize).copied().unwrap_or([0.0; 4]);
    let er = if f[0] > 0.0 { f[0] } else { s.elevation_range };
    let r = if f[1] > 0.0 { f[1] } else { radius as f32 };
    let vn = (volume as f64 / (r as f64 * r as f64 * er as f64)) as f32;
    let level = if vn == 0.0 {
        0.0
    } else if x == min {
        vn / (std::f32::consts::PI * 4.0) + min
    } else if vn >= empty {
        1.0 + (vn - empty) / (std::f32::consts::PI * 4.0)
    } else {
        let lv = [0.3f32, 0.4, 0.6, 0.8];
        let curve = s.sea_level_volume_curve.to_array();
        let mut level = 0.0;
        for i in 0..5 {
            let c0 = if i == 0 { 0.0 } else { curve[i - 1] };
            let c1 = if i == 4 { empty } else { curve[i] };
            let start = (if i == 0 { min } else { lv[i - 1] }).max(min);
            let end = if i == 4 { 1.0 } else { lv[i] };
            if vn <= c1 {
                let span = c1 - c0;
                let t = if span > 0.0 { (vn - c0) / span } else { 0.0 };
                // `Mathf.Lerp`: t clamped to 0..1.
                level = start + (end - start) * t.clamp(0.0, 1.0);
                break;
            }
        }
        level
    };
    if let Some(seeded) = s.seeded_sea_level.as_mut() {
        // P3 fix (`Quirks::p3_seeded_sea_level_kept`, which alone sets `seeded_sea_level`, in `seed_surface`; US's
        // behaviour: `ResolveElevationReadbackJob.cs:158-191`, the curve's lerp at :186 and `SeaLevel = level · ER` at
        // :191, below): the seeded level stays while the tracked liquid volume is none yet or its first non-zero value (relative 1e-6).
        if volume == 0.0 || seeded.volume == 0.0 || (volume - seeded.volume).abs() <= 1e-6 * seeded.volume {
            if seeded.volume == 0.0 {
                seeded.volume = volume;
            }
            s.sea_level = seeded.level;
            return;
        }
        s.seeded_sea_level = None;
    }
    // SI §5.9 (US, `ResolveElevationReadbackJob.cs:158-191`): the level from the curve (quirk kept with P3 off: a
    // seeded level is replaced on the first answer).
    s.sea_level = level * s.elevation_range;
}

/// SI §5.9: `ResolveMaterialSumsReadbackJob.Execute` (float maths): each tracked slot's mass and phases from the
/// sums, and the bucket corrections the flags ask for.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_material_sums(
    s: &mut Surface,
    materials: &mut [SurfaceMaterial],
    buckets: &mut [MaterialBucket],
    mass: f64,
    radius: f64,
    gravity: f64,
    slots: i32,
    resolved: &[[f32; 4]],
    factors: &[[f32; 4]],
    material_epochs: &[i32],
) {
    if s.skip_readback {
        s.skip_readback = false;
        return;
    }
    let a = s.atlas_index;
    if a < 0 {
        return;
    }
    let update = s.update_composition_from_readback;
    let take_measured = update && !s.correct_from_buckets_after_readback;
    let gas_from_buckets = update && s.correct_from_buckets_after_readback && s.gas_from_buckets_after_readback;
    let f = factors.get(a as usize).copied().unwrap_or([0.0; 4]);
    let epoch = material_epochs.get(a as usize).copied().unwrap_or(0);
    if f[3] as i32 != s.scale_epoch || epoch != s.material_epoch {
        return;
    }
    let er = if f[0] > 0.0 { f[0] } else { s.elevation_range };
    let r = if f[1] > 0.0 { f[1] } else { radius as f32 };
    let m = if f[2] > 0.0 { f[2] } else { mass as f32 };
    let r2 = r * r;
    let er_r2 = er * r2;
    let g_inv = 1.0f32 / (gravity * m as f64 / r2 as f64) as f32;
    let per_slot = resolved.len() / slots as usize;
    for i in 0..slots {
        let Some(k) = materials.iter().position(|x| x.map_index == i) else { continue };
        let r_mat = &mut materials[k];
        let Some(p) = material(r_mat.material_id) else { continue };
        let Some(sums) = resolved.get(i as usize * per_slot + a as usize) else { continue };
        let gas = sums[1] * r2 * g_inv;
        let liq = sums[0] * er_r2 * p.params.liquid_density;
        let sol = sums[2] * er_r2 * p.params.solid_density;
        let tot = gas + liq + sol;
        let old = r_mat.mass;
        r_mat.mass = tot as f64;
        let share = |x: f32| if tot > 0.0 { x / tot } else { 0.0 };
        r_mat.fractions = glam::Vec3::new(share(sol), share(liq), share(gas));
        let Some(bucket) = buckets.iter_mut().find(|b| b.material_id == r_mat.material_id) else { continue };
        let condensed = sol + liq;
        if gas_from_buckets && bucket.mass > 0.0 && condensed > 0.0 {
            let z = 1.0 - bucket.phases.z;
            let phases = glam::Vec3::new(z * sol / condensed, z * liq / condensed, bucket.phases.z);
            bucket.phases = phases.extend(bucket.phases.w);
            r_mat.new_mass = bucket.mass;
            r_mat.new_fractions = phases;
            r_mat.flags = SurfaceMaterialFlags::Update;
            r_mat.synced_mass = bucket.mass;
            continue;
        }
        bucket.phases.x = share(sol);
        bucket.phases.y = share(liq);
        bucket.phases.z = share(gas);
        if take_measured {
            bucket.mass = if r_mat.restored && r_mat.synced_mass > 0.0 {
                (bucket.mass + tot as f64 - old).max(0.0)
            } else {
                tot as f64
            };
            r_mat.synced_mass = bucket.mass;
        } else if update && r_mat.restored && r_mat.synced_mass > 0.0 {
            r_mat.synced_mass = bucket.mass;
        } else if r_mat.synced_mass == -1.0 && bucket.mass > 0.0 {
            let liquid = bucket.mass - sol as f64 - gas as f64;
            if liquid >= 0.0 {
                bucket.phases.x = (sol as f64 / bucket.mass) as f32;
                bucket.phases.y = (liquid / bucket.mass) as f32;
                bucket.phases.z = (gas as f64 / bucket.mass) as f32;
            }
        }
    }
    if update {
        s.update_composition_from_readback = false;
        s.correct_from_buckets_after_readback = false;
        s.gas_from_buckets_after_readback = false;
    } else if !materials.is_empty() {
        s.gas_from_buckets_after_readback = false;
    }
}

/// The readback systems' shared turn: request when none is in flight, then resolve one that has arrived.
fn readback_system(w: &mut UsWorld, kind: ReadbackKind) {
    // `RequireForUpdate(Surface)`.
    if !w.bodies.iter().any(|(_, b)| !b.is_pending() && b.surface.is_some()) {
        return;
    }
    if slot_of(&mut w.surface.readbacks, kind).in_flight.is_none() {
        let mut sea_level = false;
        if kind == ReadbackKind::Temperature {
            let r = &mut w.surface.readbacks;
            r.sea_level_request = 1 - r.sea_level_request;
            sea_level = r.sea_level_request > 0;
        }
        request(w, kind, sea_level);
    }
    let Some((f, data, slot)) = poll(w, kind) else { return };
    let slots = w.surface.config.material_slots;
    let gravity = w.config.g;
    let quirks = w.quirks;
    let resolved = match kind {
        ReadbackKind::Temperature | ReadbackKind::Elevation => resolve_pairs(&data, false),
        ReadbackKind::SeaLevel | ReadbackKind::MaterialSums => resolve_pairs(&data, true),
    };
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        let (mass, radius) = (b.mass.value, b.radius.value);
        let Some(s) = b.surface.as_mut() else { continue };
        match kind {
            ReadbackKind::Temperature => resolve_temperature(s, &resolved, &slot.factors, f.sea_level, &quirks),
            ReadbackKind::SeaLevel => resolve_sea_level(s, &resolved, &slot.factors),
            ReadbackKind::Elevation => {
                if let Some(materials) = b.surface_materials.as_ref() {
                    resolve_elevation(s, radius, materials, &resolved, &slot.factors);
                }
            }
            ReadbackKind::MaterialSums => {
                if let Some(materials) = b.surface_materials.as_mut() {
                    let factors = (&slot.factors, &slot.material_epochs);
                    resolve_material_sums(
                        s,
                        materials,
                        &mut b.material_buckets,
                        mass,
                        radius,
                        gravity,
                        slots,
                        &resolved,
                        factors.0,
                        factors.1,
                    );
                }
            }
        }
    }
}

/// STF §5.3: `SurfaceReadbackTemperatureSystem.OnUpdate`: requests alternate sea-level and surface (lapse-corrected)
/// temperatures.
pub(crate) fn surface_readback_temperature_system(w: &mut UsWorld) {
    readback_system(w, ReadbackKind::Temperature);
}

/// STF §5.6.2: `SurfaceReadbackSeaLevelSystem.OnUpdate`.
pub(crate) fn surface_readback_sea_level_system(w: &mut UsWorld) {
    readback_system(w, ReadbackKind::SeaLevel);
}

/// SI §5.9: `SurfaceReadbackMaterialSumsSystem.OnUpdate`.
pub(crate) fn surface_readback_material_sums_system(w: &mut UsWorld) {
    readback_system(w, ReadbackKind::MaterialSums);
}

/// SI §5.9: `SurfaceReadbackElevationSystem.OnUpdate`.
pub(crate) fn surface_readback_elevation_system(w: &mut UsWorld) {
    readback_system(w, ReadbackKind::Elevation);
}

/// The end of the surface group: the surface signals `SignalRemovalSystem` removes (OrderLast, after this group,
/// which is their only reader) are dropped now.
pub(crate) fn surface_signal_removal(w: &mut UsWorld) {
    for id in w.live_ids() {
        if let Some(b) = w.body_mut(id) {
            let r = &mut b.surface_requests;
            r.initialize_surface = false;
            r.initialize_elevation = false;
            r.change_sea_level = None;
            r.change_temperature = None;
            r.steady_state = false;
            r.clear_flow = None;
            r.redist_gas = false;
            r.replace_material = None;
        }
    }
}
