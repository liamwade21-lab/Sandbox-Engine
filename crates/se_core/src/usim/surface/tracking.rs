//! The material systems of `SurfaceSimulationGroup` (SI §5.8, STF §5.6.1): which buckets are tracked in which slot,
//! the volume changes that follow the buckets, and setting the sea level.

use glam::Vec3;

use super::init::queue_volume_changes;
use super::records::{records_bytes, GpuFloat4, GpuVolumeChange};
use super::geometry::{index_table, sort_by_atlas};
use super::{
    Access, Constants, GpuJob, Kernel, Map, MapOffsetConstants, Queued, SharedBuffer, Surface, SurfaceMaterial,
    SurfaceMaterialFlags,
};
use crate::usim::body::Body;
use crate::usim::ids::BodyId;
use crate::usim::materials::{material, materials, MaterialBucket, WATER};
use crate::usim::world::UsWorld;

/// SI §6: `0.5 · HARDNESS_DENSITY_WINDOW.x`.
const DENSITY_LIMIT: f64 = 1500.0 * 0.5;

/// `MaterialIndexLookupSingleton` (SI §3.3): a material's index in `MaterialsByDensityDescending`.
pub(crate) fn material_index(id: i32) -> Option<usize> {
    materials().iter().position(|m| m.id == id)
}

/// SI §5.8: `BucketComparer`: locked first, then mass descending (`double.CompareTo`). Unity's sort is unstable;
/// the port's is stable [assumed equal: ties need equal masses].
fn sort_buckets(buckets: &mut [MaterialBucket]) {
    buckets.sort_by(|a, b| b.is_locked.cmp(&a.is_locked).then_with(|| b.mass.total_cmp(&a.mass)));
}

// The negated comparison is US's `!(a >= b)` (NaN counts as smaller).
#[allow(clippy::neg_cmp_op_on_partial_ord)]
/// SI §5.8: `TrackSurfaceMaterialsJob.Execute` (no restored surfaces: saves are not ported, so `flag` is false and
/// the legacy slot order never applies).
pub(super) fn track_surface_materials(b: &mut Body, slots: i32, transferred: &[i32]) {
    let pending = b.surface_requests.pending_sea_level.map(|p| p.material_id);
    let (Some(surface), Some(tracked)) = (b.surface.as_mut(), b.surface_materials.as_mut()) else { return };
    let buckets = &mut b.material_buckets;
    sort_buckets(buckets);
    let mut counted = 0;
    for bucket in buckets.iter() {
        if !material(bucket.material_id).is_some_and(|m| m.surface_simulated) {
            continue;
        }
        counted += 1;
        if counted > slots {
            break;
        }
        if tracked.iter().any(|m| m.material_id == bucket.material_id) {
            continue;
        }
        let not_fresh = transferred.contains(&bucket.material_id)
            || pending == Some(bucket.material_id)
            || surface.update_composition_from_readback;
        let entry = SurfaceMaterial {
            material_id: bucket.material_id,
            mass: bucket.mass,
            synced_mass: bucket.mass,
            restored: false,
            flags: if not_fresh { SurfaceMaterialFlags::None } else { SurfaceMaterialFlags::Fresh },
            fractions: bucket.phases.truncate(),
            ..SurfaceMaterial::default()
        };
        let free = surface.get_free_slot(slots);
        if free < 0 {
            // Replace the lightest tracked material whose bucket is not locked, if the newcomer is locked or heavier.
            let mut lightest = -1i32;
            let mut least = f64::MAX;
            for (j, m) in tracked.iter().enumerate() {
                let locked = buckets.iter().find(|x| x.material_id == m.material_id).is_some_and(|x| x.is_locked);
                if !locked && m.mass < least {
                    least = m.mass;
                    lightest = j as i32;
                }
            }
            if lightest >= 0 && (bucket.is_locked || !(tracked[lightest as usize].mass >= bucket.mass)) {
                let r = &mut tracked[lightest as usize];
                *r = SurfaceMaterial { map_index: r.map_index, new_mass: r.new_mass, new_fractions: r.new_fractions, ..entry };
            }
        } else {
            surface.occupied_material_slots |= 1 << free;
            tracked.push(SurfaceMaterial { map_index: free, ..entry });
        }
    }
    if surface.update_composition_from_readback {
        return;
    }
    for r in tracked.iter_mut() {
        if r.flags == SurfaceMaterialFlags::Fresh || pending == Some(r.material_id) {
            continue;
        }
        match buckets.iter().find(|x| x.material_id == r.material_id) {
            Some(bucket) => {
                let restored_over = r.restored && r.synced_mass > 0.0 && r.mass > bucket.mass * 1.001;
                if (bucket.mass != r.synced_mass) | restored_over {
                    let restored = r.restored && r.synced_mass > 0.0;
                    r.new_mass = if bucket.mass <= 0.0 {
                        0.0
                    } else if restored {
                        (r.mass + bucket.mass - r.synced_mass).clamp(0.0, bucket.mass)
                    } else {
                        bucket.mass
                    };
                    r.new_fractions = bucket.phases.truncate();
                    r.flags = SurfaceMaterialFlags::Update;
                    r.synced_mass = bucket.mass;
                }
            }
            None if r.synced_mass > 0.0 => {
                r.new_mass = 0.0;
                r.flags = SurfaceMaterialFlags::Update;
                r.synced_mass = 0.0;
            }
            None => {}
        }
    }
}

/// SI §5.8: `FilterImpactEventsJob.Execute`: for a dense impactor, a transferred material's `Update` is taken as done
/// (`MaterialTransfer` already deposited it on the GPU) and a `Fresh` one cleared.
fn filter_impact_event(w: &mut UsWorld, primary: BodyId, secondary: Option<BodyId>, transfers: &[i32]) {
    let Some(density) = secondary.and_then(|s| w.live_body(s)).map(|s| s.density.value) else { return };
    if density < DENSITY_LIMIT {
        return;
    }
    let Some(materials) = w.body_mut(primary).and_then(|b| b.surface_materials.as_mut()) else { return };
    for &id in transfers {
        if let Some(r) = materials.iter_mut().find(|m| m.material_id == id) {
            match r.flags {
                SurfaceMaterialFlags::Update => {
                    r.mass = r.new_mass;
                    r.fractions = r.new_fractions;
                    r.flags = SurfaceMaterialFlags::None;
                }
                SurfaceMaterialFlags::Fresh => r.flags = SurfaceMaterialFlags::None,
                _ => {}
            }
        }
    }
}

/// SI §5.8: `SurfaceMaterialTrackingSystem.OnUpdate`: `CollectTransferredMaterialsJob`, `TrackSurfaceMaterialsJob`,
/// `FilterImpactEventsJob` (FR T2.8's third gate), `BuildMaterialIndicesJob` and the `materialIndexBuffer` upload.
pub(crate) fn surface_material_tracking_system(w: &mut UsWorld) {
    let slots = w.surface.config.material_slots;
    // `CollectTransferredMaterialsJob`: (primary, material) of every impact's transfers.
    let mut transferred: Vec<(BodyId, i32)> = Vec::new();
    let mut impacts: Vec<(BodyId, Option<BodyId>, Vec<i32>)> = Vec::new();
    for (_, pe) in w.pairs.iter() {
        let Some(e) = pe.impact_event else { continue };
        let Some(primary) = e.primary else { continue };
        let ids: Vec<i32> = pe.transferred_surface_material.iter().map(|t| t.material_id).collect();
        transferred.extend(ids.iter().map(|&m| (primary, m)));
        impacts.push((primary, e.secondary, ids));
    }
    for id in w.live_ids() {
        let mine: Vec<i32> = transferred.iter().filter(|(p, _)| *p == id).map(|&(_, m)| m).collect();
        if let Some(b) = w.body_mut(id) {
            track_surface_materials(b, slots, &mine);
        }
    }
    if w.quirks.t2_8_impact_events_paused && w.state.advance_time <= 0.0 {
        // FR T2.8 fix: the filter is skipped while paused, so a paused edit of that material's bucket survives.
    } else {
        // quirk kept with the switch off (FR T2.8): the filter runs on paused frames too.
        for (primary, secondary, ids) in impacts {
            filter_impact_event(w, primary, secondary, &ids);
        }
    }
    // `BuildMaterialIndicesJob` over `Surface + SurfaceMaterial`, and the upload of the first `surfacesCount` entries.
    let ids = w.live_ids();
    let surfaces_count = ids
        .iter()
        .filter(|&&id| w.live_body(id).is_some_and(|b| b.surface.is_some() && b.surface_materials.is_some()))
        .count();
    super::shared::ensure_size(&mut w.surface.host.material_indices, surfaces_count);
    for id in ids {
        let Some(b) = w.bodies.get_mut(id).filter(|b| !b.is_pending()) else { continue };
        let (Some(s), Some(tracked)) = (b.surface.as_mut(), b.surface_materials.as_ref()) else { continue };
        if s.atlas_index < 0 {
            continue;
        }
        for m in tracked {
            if let Some(index) = material_index(m.material_id) {
                s.material_indices[m.map_index as usize] = index as f32;
            }
        }
        let host = &mut w.surface.host.material_indices;
        let a = s.atlas_index as usize;
        if a >= host.len() {
            // US's array holds 2·surfacesCount entries and is indexed by atlas index; a tile past it would write out of
            // range there. The port grows the array instead.
            host.resize(a + 1, [0.0; 16]);
        }
        host[a] = s.material_indices;
    }
    let host = &mut w.surface.host.material_indices;
    let mut bytes = Vec::with_capacity(surfaces_count * 64);
    for m in &host[..surfaces_count] {
        for v in m {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
    }
    // quirk kept (SI §7): only the first `surfacesCount` matrices are uploaded, though the buffer is indexed by atlas
    // index, so a tile above the count reads a stale matrix.
    w.surface.queue.push(Queued::Upload(SharedBuffer::MaterialIndices, bytes));
}

/// seeding.md §4.4 path 2: `SurfaceInitMaterialSystem`: a `Fresh` material with mass gets a texture blitted into its
/// slot (`CopyFromArray`) from the body's `SavedMaterials` or US's `Textures/Planets/<body>_<material>` resources.
/// Neither source exists in this port (no saves; the core reads no game files), so no material ever has a texture
/// and every `Fresh` entry is left to `SurfaceUpdateMaterialsSystem`'s uniform layer, as US does for a body with none.
pub(crate) fn surface_init_material_system(_w: &mut UsWorld) {}

/// SI §5.8: `SurfaceSimulationPersistenceSystem` is not built: it saves and restores the atlas with a scene, which
/// this game does not do.
pub(crate) fn surface_simulation_persistence_system(_w: &mut UsWorld) {}

/// SI §5.8: `thick(m, ρ) = cbrt(3/(4π)·(double)(1f/ρ)·m + R³) − R`.
fn thick(m: f64, rho: f32, r3: f64, r: f64) -> f64 {
    (3.0 / (4.0 * std::f64::consts::PI) * (1.0f32 / rho) as f64 * m + r3).powf(1.0 / 3.0) - r
}

/// SI §5.8: `UpdateMaterialDataJob.Execute`: the volume changes for one body's materials, its flow scale
/// `(atlas, liquid, gas)` when anything changed, and its `MaterialEpoch`.
pub(super) fn update_material_data(
    s: &mut Surface,
    radius: f64,
    mass: f64,
    g: f64,
    materials: &mut [SurfaceMaterial],
    fix_t2_6: bool,
    out: &mut Vec<GpuVolumeChange>,
) -> Option<[f32; 3]> {
    let r3 = radius * radius * radius;
    let area = 12.566370964050293 * radius * radius;
    let gravity = g * mass / (radius * radius);
    let (mut v_liq, mut m_gas, mut dv_liq, mut dm_gas) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    let (mut changed, mut epoch) = (false, false);
    for m in materials.iter() {
        if let (true, Some(p)) = (m.flags != SurfaceMaterialFlags::Fresh, material(m.material_id)) {
            let rl = p.params.liquid_density;
            v_liq += if rl > 0.0 { m.mass * m.fractions.y as f64 / rl as f64 } else { 0.0 };
            m_gas += m.mass * m.fractions.z as f64;
        }
    }
    let er = s.elevation_range;
    let atlas = s.atlas_index as f32;
    for r in materials.iter_mut() {
        let flags = r.flags;
        if flags == SurfaceMaterialFlags::None {
            continue;
        }
        r.flags = SurfaceMaterialFlags::None;
        let Some(p) = material(r.material_id) else { continue };
        let (rl, rs) = (p.params.liquid_density, p.params.solid_density);
        let index = [atlas, r.map_index as f32];
        if flags == SurfaceMaterialFlags::Fresh {
            let sol = thick(r.mass * r.fractions.x as f64, rs, r3, radius).max(0.0);
            let liq = thick(r.mass * r.fractions.y as f64, rl, r3, radius).max(0.0);
            let gas = (r.mass * r.fractions.z as f64 * gravity / area) as f32;
            changed = true;
            epoch = true;
            out.push(GpuVolumeChange { mode: 0.0, index, value: [liq as f32 / er, gas, sol as f32 / er] });
            continue;
        }
        if r.new_mass != 0.0 && flags == SurfaceMaterialFlags::Update {
            let old = r.mass;
            let (ol, os, og) = (old * r.fractions.y as f64, old * r.fractions.x as f64, old * r.fractions.z as f64);
            let new = r.new_mass;
            let (nl, ns, ng) = (new * r.new_fractions.y as f64, new * r.new_fractions.x as f64, new * r.new_fractions.z as f64);
            let ts = thick(ns, rs, r3, radius);
            let tl = thick(nl, rl, r3, radius);
            let tg = ng * gravity / area;
            if r.mass > 0.0 {
                let sl = if ol > 0.0 { (nl / ol) as f32 } else { (0.0 - tl) as f32 / er };
                let ss = if os > 0.0 { (ns / os) as f32 } else { (0.0 - ts) as f32 / er };
                let sg = if og > 0.0 { (ng / og) as f32 } else { (0.0 - tg) as f32 };
                if sg != 1.0 || sl != 1.0 || ss != 1.0 {
                    dv_liq += if rl > 0.0 { (nl - ol) / rl as f64 } else { 0.0 };
                    dm_gas += ng - og;
                    changed = true;
                    let tol = 0.0001 * old.max(new);
                    epoch |= (nl - ol).abs() > tol || (ng - og).abs() > tol || (ns - os).abs() > tol;
                    out.push(GpuVolumeChange { mode: 1.0, index, value: [sl, sg, ss] });
                }
            } else {
                dv_liq += if rl > 0.0 { nl / rl as f64 } else { 0.0 };
                dm_gas += ng;
                changed = true;
                epoch |= new > 0.0;
                let value = if fix_t2_6 {
                    // FR T2.6 fix: the heights as they are, clamped at 0 as the Fresh path does.
                    [tl.max(0.0) as f32 / er, tg as f32, ts.max(0.0) as f32 / er]
                } else {
                    // quirk kept with the switch off (SI §5.8, FR T2.6): mode 0 stores the negated heights as they are.
                    [(0.0 - tl as f32) / er, 0.0 - tg as f32, (0.0 - ts as f32) / er]
                };
                out.push(GpuVolumeChange { mode: 0.0, index, value });
            }
            r.mass = r.new_mass;
            r.fractions = r.new_fractions;
            continue;
        }
        // `Update` with `NewMass == 0`, and `Clear`, fall through to the zeroing.
        if flags != SurfaceMaterialFlags::Update && flags != SurfaceMaterialFlags::Clear {
            continue;
        }
        // quirk kept (SI §5.8): `Clear` zeroes even when `NewMass != 0`, and `Mass` is left as it was.
        dv_liq -= if rl > 0.0 { r.mass * r.fractions.y as f64 / rl as f64 } else { 0.0 };
        dm_gas -= r.mass * r.fractions.z as f64;
        changed = true;
        epoch |= r.mass > 0.0;
        out.push(GpuVolumeChange { mode: 0.0, index, value: [0.0; 3] });
    }
    if epoch {
        s.material_epoch += 1;
    }
    if !changed {
        return None;
    }
    let liq = (v_liq + dv_liq).max(0.0);
    let gas = (m_gas + dm_gas).max(0.0);
    let mut sl = if v_liq > 0.0 { (liq / v_liq) as f32 } else { 0.0 };
    let mut sg = if m_gas > 0.0 { (gas / m_gas) as f32 } else { 0.0 };
    if !sl.is_finite() {
        sl = 0.0;
    }
    if !sg.is_finite() {
        sg = 0.0;
    }
    Some([atlas, sl, sg])
}

/// SI §5.8: `SurfaceUpdateMaterialsSystem.OnUpdate` and its dispatch (`ChangeMaterialVolume` batches, then
/// `ScaleFlow` with each tile's flow scale, `(1, 1)` for a tile with none).
pub(crate) fn surface_update_materials_system(w: &mut UsWorld) {
    let g = w.config.g;
    let fix = w.quirks.t2_6_update_from_zero_heights;
    let mut records = Vec::new();
    let mut flow_scales: Vec<[f32; 3]> = Vec::new();
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        let (radius, mass) = (b.radius.value, b.mass.value);
        let (Some(s), Some(materials)) = (b.surface.as_mut(), b.surface_materials.as_mut()) else { continue };
        if let Some(scale) = update_material_data(s, radius, mass, g, materials, fix, &mut records) {
            flow_scales.push(scale);
        }
    }
    let scale_of = move |r: &GpuVolumeChange| {
        flow_scales.iter().find(|f| f[0] as i32 == r.index[0] as i32).map_or([1.0, 1.0], |f| [f[1], f[2]])
    };
    queue_volume_changes(w, records, scale_of);
}

/// STF §5.6.1: `FindOrCreateSlot`: the material's slot, else a free one (a new `SurfaceMaterial`), else the lightest
/// material's record taken over; `claimed` when it was not tracked. The material's bucket is found or added (and
/// locked when a record was taken over).
fn find_or_create_slot(
    s: &mut Surface,
    materials: &mut Vec<SurfaceMaterial>,
    buckets: &mut Vec<MaterialBucket>,
    id: i32,
    slots: i32,
) -> (i32, bool) {
    if let Some(m) = materials.iter().find(|m| m.material_id == id) {
        return (m.map_index, false);
    }
    let free = s.get_free_slot(slots);
    let slot = if free < 0 {
        let mut lowest = None;
        let mut least = f64::MAX;
        for (i, m) in materials.iter().enumerate() {
            if m.mass < least {
                least = m.mass;
                lowest = Some(i);
            }
        }
        let Some(k) = lowest else { return (-1, false) };
        let r = &mut materials[k];
        r.material_id = id;
        r.new_mass = 0.0;
        r.mass = 0.0;
        r.synced_mass = 0.0;
        r.fractions = Vec3::new(0.0, 1.0, 0.0);
        r.flags = SurfaceMaterialFlags::None;
        r.map_index
    } else {
        s.occupied_material_slots |= 1 << free;
        materials.push(SurfaceMaterial {
            material_id: id,
            fractions: Vec3::new(0.0, 1.0, 0.0),
            map_index: free,
            flags: SurfaceMaterialFlags::None,
            ..SurfaceMaterial::default()
        });
        free
    };
    let k = match buckets.iter().position(|b| b.material_id == id) {
        Some(k) => k,
        None => {
            buckets.push(MaterialBucket { material_id: id, phases: glam::Vec4::new(0.0, 1.0, 0.0, 0.0), ..MaterialBucket::default() });
            buckets.len() - 1
        }
    };
    if free < 0 {
        buckets[k].is_locked = true;
    }
    (slot, true)
}

/// STF §5.6.1: `FillRatio`: +1 for a slot already tracked, −1 for a newly claimed one (which also clears gas, solid
/// and snow).
fn fill_ratio(claimed: bool) -> f32 {
    if claimed { -1.0 } else { 1.0 }
}

/// STF §5.6.1: `LevelFromVolume` (f32): the ER-normalised level holding volume `v` (m³).
pub(crate) fn level_from_volume(s: &Surface, v: f64, radius: f64) -> f32 {
    let er = s.elevation_range;
    let vn = (v / (radius * radius * er as f64)) as f32;
    let (lo, hi) = (s.elevation.x / er, s.elevation.y / er);
    let lv = [0.3f32, 0.4, 0.6, 0.8];
    let curve = s.sea_level_volume_curve.to_array();
    for i in 0..4 {
        let c0 = if i == 0 { 0.0 } else { curve[i - 1] };
        let c1 = curve[i];
        let start = (if i == 0 { lo } else { lv[i - 1] }).max(lo);
        if vn <= c1 {
            let span = c1 - c0;
            let t = if span > 0.0 { (vn - c0) / span } else { 0.0 };
            return start + (lv[i] - start) * t;
        }
    }
    let e = s.empty_elevation_volume;
    if e > curve[3] && vn <= e {
        let span = e - curve[3];
        let t = if span > 0.0 { (vn - curve[3]) / span } else { 0.0 };
        return 0.8 + (1.0 - 0.8) * t;
    }
    if e > 0.0 {
        return 1.0 + (vn - e) / (std::f32::consts::PI * 4.0);
    }
    hi
}

/// STF §5.6.1: `SurfaceChangeSeaLevelSystem.OnUpdate`: `PrepareDataJob` (the `ChangeSeaLevel` signal), then
/// `PreparePendingSeaLevelJob`, and the `ChangeSeaLevel` batches.
pub(crate) fn surface_change_sea_level_system(w: &mut UsWorld) {
    let slots = w.surface.config.material_slots;
    let mut records: Vec<GpuFloat4> = Vec::new();
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        let Some(change) = b.surface_requests.change_sea_level else { continue };
        let (Some(s), Some(materials)) = (b.surface.as_mut(), b.surface_materials.as_mut()) else { continue };
        let lvl = change.value / s.elevation_range as f64;
        let mut v = 0.0f64;
        for m in materials.iter() {
            if let Some(p) = material(m.material_id) {
                v += (m.liquid_mass() / p.params.liquid_density) as f64;
            }
        }
        if change.conserve_mass && v <= 0.0 {
            continue;
        }
        s.update_composition_from_readback = true;
        s.correct_from_buckets_after_readback = change.conserve_mass;
        s.scale_epoch += 1;
        let a = s.atlas_index as f32;
        if change.material_id != 0 {
            let (slot, claimed) = find_or_create_slot(s, materials, &mut b.material_buckets, change.material_id, slots);
            if slot < 0 {
                continue;
            }
            for m in materials.iter().filter(|m| m.map_index != slot) {
                records.push(GpuFloat4 { value: [a, m.map_index as f32, lvl as f32, 0.0] });
            }
            records.push(GpuFloat4 { value: [a, slot as f32, lvl as f32, fill_ratio(claimed)] });
        } else if v > 0.0 {
            let inv = 1.0 / v;
            for m in materials.iter_mut() {
                let Some(p) = material(m.material_id) else { continue };
                if m.liquid_mass() == 0.0 {
                    continue;
                }
                let share = m.liquid_mass() as f64 * inv / p.params.liquid_density as f64;
                records.push(GpuFloat4 { value: [a, m.map_index as f32, lvl as f32, share as f32] });
                if change.conserve_mass {
                    m.synced_mass = -1.0;
                }
            }
        } else {
            let (slot, claimed) = find_or_create_slot(s, materials, &mut b.material_buckets, WATER, slots);
            if slot >= 0 {
                records.push(GpuFloat4 { value: [a, slot as f32, lvl as f32, fill_ratio(claimed)] });
            }
        }
    }
    for id in w.live_ids() {
        let Some(b) = w.body_mut(id) else { continue };
        let radius = b.radius.value;
        let (Some(pending), true) = (b.surface_requests.pending_sea_level, b.surface_requests.pending_sea_level_enabled) else {
            continue;
        };
        let (Some(s), Some(materials)) = (b.surface.as_mut(), b.surface_materials.as_mut()) else { continue };
        if s.atlas_index < 0 {
            continue;
        }
        let mut lvl = pending.level;
        if lvl < 0.0 {
            if s.sea_level_volume_curve.w <= 0.0 || s.elevation.y == 0.0 {
                continue;
            }
            lvl = level_from_volume(s, pending.target_volume, radius);
        }
        let (slot, claimed) = find_or_create_slot(s, materials, &mut b.material_buckets, pending.material_id, slots);
        if slot < 0 {
            continue;
        }
        let a = s.atlas_index as f32;
        for m in materials.iter().filter(|m| m.map_index != slot) {
            records.push(GpuFloat4 { value: [a, m.map_index as f32, lvl, 0.0] });
        }
        records.push(GpuFloat4 { value: [a, slot as f32, lvl, fill_ratio(claimed)] });
        s.update_composition_from_readback = true;
        s.correct_from_buckets_after_readback = false;
        s.scale_epoch += 1;
        b.surface_requests.pending_sea_level_enabled = false;
    }
    if records.is_empty() {
        return;
    }
    sort_by_atlas(&mut records, |r| r.value[0]);
    let table = index_table(&records.iter().map(|r| r.value[0]).collect::<Vec<_>>());
    let (data, index) = (records_bytes(&records), records_bytes(&table));
    let size = w.surface.atlas_size();
    for batch in 0..w.surface.config.batches() {
        let constants = Constants::MapOffset(MapOffsetConstants { map_index_offset: (batch * 4) as f32, ..Default::default() });
        let job = GpuJob::new(Kernel::ChangeSeaLevel, constants, table.len() as u32)
            .buffer("indexBuffer", index.clone())
            .buffer("dataBuffer", data.clone())
            .texture("datamap", Map::Datamap, Access::Read, size);
        let job = w.surface.with_batch_maps(job, batch);
        w.surface.add(job);
    }
}
