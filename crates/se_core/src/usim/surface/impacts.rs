//! The impact-driven systems of `SurfaceReactiveGroup` (SI §5.5-§5.7, STF §5.2.5): ejection heat, material
//! transfer, impact heat and craters, ram pressure.

use glam::{DVec3, Quat, Vec3};

use super::geometry::{index_table, local_to_surface, sort_by_atlas};
use super::records::{records_bytes, GpuHeat, GpuImpact, GpuMaterialTransfer, GpuRamPressure, GpuRecord};
use super::{
    Access, Constants, GpuJob, GridConstants, GridConstants48, HeatAreaConstants, ImpactAreaConstants, Kernel, Map,
    MapOffsetConstants, SurfaceMaterial, SurfaceMaterialFlags, TransferredSurfaceMaterial,
};
use crate::usim::collide::equations::{largest_remnant_mass, normalize, surface_point_world_velocity, surface_point_world_velocity_at};
use crate::usim::collide::ImpactEvent;
use crate::usim::config::{math_max, math_min};
use crate::usim::ids::BodyId;
use crate::usim::materials::{material, math_clamp};
use crate::usim::report::ReportEvent;
use crate::usim::spin::{quat_inverse, rotate_f32};
use crate::usim::world::UsWorld;

/// SI §6: `0.5 · HARDNESS_DENSITY_WINDOW.x` (kg/m³): below it an impactor is "low density".
const LOW_DENSITY_LIMIT: f64 = 0.5 * 1500.0;

/// The sorted record pipeline (`DispatchPipeline.ScheduleSortAndIndex` + `Upload`, SI §3.4): sorted records, their
/// bytes and the index table's bytes and length.
fn pipeline<T: GpuRecord>(mut records: Vec<T>, atlas: impl Fn(&T) -> f32) -> (Vec<u8>, Vec<u8>, u32) {
    sort_by_atlas(&mut records, &atlas);
    let table = index_table(&records.iter().map(&atlas).collect::<Vec<_>>());
    (records_bytes(&records), records_bytes(&table), table.len() as u32)
}

/// SI §5.6: `PrepareEjectionDataJob.Execute`: a shed fragment still inside its source heats the spot it leaves from.
pub(super) fn ejection_heat(f: &crate::usim::body::Body, s: &crate::usim::body::Body, atlas_index: i32, delta: f64) -> GpuHeat {
    let (r_f, rho_f, r_s, rho_s) = (f.radius.value, f.density.value, s.radius.value, s.density.value);
    let offset = f.position.value - s.position.value;
    let point = crate::usim::spin::normalize_f32(rotate_f32(quat_inverse(s.rotation.value), offset.as_vec3()));
    let rel = f.velocity.value
        - surface_point_world_velocity_at(offset, s.angular_velocity.value, r_s, s.rotation.value, s.velocity.value);
    // ω = 0 gives k = +inf and a value of 0 (SI §7).
    let k = r_f / (s.angular_velocity.value.length() * r_s);
    let value = 0.03 * (rho_f / rho_s) * rel.length_squared() / k * delta / 500.0;
    let outside = (s.position.value - f.position.value).length_squared() >= r_s * r_s;
    GpuHeat {
        atlas_index: atlas_index as f32,
        radius: (0.75 * (r_f / r_s)) as f32,
        position: local_to_surface(point, false),
        value: if outside { 0.0 } else { value as f32 },
        ..GpuHeat::default()
    }
}

/// SI §5.6: `SurfaceEjectionHeatSystem.OnUpdate` and its `HeatArea` dispatch. No `EnableHeating` gate and no
/// `AtlasIndex >= 0` check (SI §7: a −1 record writes into tile 0 unless the T2.3 quirk bit is set); 0 while paused.
pub(crate) fn surface_ejection_heat_system(w: &mut UsWorld) {
    let delta = w.state.advance_time;
    let mut records = Vec::new();
    for id in w.live_ids() {
        let Some(f) = w.live_body(id) else { continue };
        let Some(source) = f.surface_fragment else { continue };
        let Some(s) = w.live_body(source) else { continue };
        let Some(surface) = s.surface else { continue };
        records.push(ejection_heat(f, s, surface.atlas_index, delta));
    }
    if records.is_empty() {
        return;
    }
    let (data, index, count) = pipeline(records, |r| r.atlas_index);
    let constants = Constants::HeatArea(HeatAreaConstants { displace: 1.0, inflation: 1.1, ..Default::default() });
    let size = w.surface.atlas_size();
    let job = GpuJob::new(Kernel::HeatArea, constants, count)
        .buffer("indexBuffer", index)
        .buffer("dataBuffer", data)
        .texture("datamap", Map::Datamap, Access::ReadWrite, size);
    w.surface.add(job);
}

/// SI §5.7: `PrepareTransferDataJob.IsSignificantDeposit`.
fn is_significant_deposit(materials: &[SurfaceMaterial], transfers: &[TransferredSurfaceMaterial], slots: i32) -> bool {
    transfers.iter().any(|t| match materials.iter().find(|m| m.material_id == t.material_id) {
        None => (materials.len() as i32) < slots,
        Some(m) => m.mass <= 0.0 || t.mass > 0.0001 * m.mass,
    })
}

/// SI §5.7: `PrepareTransferDataJob.Execute` for one impact: the primary's tracking flags and slots, and its deposit
/// record (`None`: nothing deposited on the GPU).
pub(super) fn transfer_deposit(
    w: &mut UsWorld,
    e: &ImpactEvent,
    transfers: &[TransferredSurfaceMaterial],
    low_density_threshold: f64,
) -> Option<GpuMaterialTransfer> {
    let slots = w.surface.config.material_slots;
    let (pid, sid) = (e.primary?, e.secondary?);
    let secondary = w.live_body(sid)?;
    let (r_s, rho_s) = (secondary.radius.value, secondary.density.value);
    let p = w.body_mut(pid)?;
    let r_p = p.radius.value;
    let phases = |id: i32| p.material_buckets.iter().find(|b| b.material_id == id).map(|b| b.phases.truncate());
    let phases: Vec<(i32, Option<Vec3>)> = transfers.iter().map(|t| (t.material_id, phases(t.material_id))).collect();
    let surface = p.surface.as_mut()?;
    if surface.atlas_index < 0 || surface.elevation_range <= 0.0 {
        return None;
    }
    let mut r = e.intersection_ring_radius;
    if e.particle_impact {
        r = math_max(r, r_s);
        r = math_max(r, 0.009999999776482582 * r_p);
    }
    if r <= 0.0 {
        return None;
    }
    let rr = r / r_p;
    surface.update_composition_from_readback = true;
    surface.correct_from_buckets_after_readback = true;
    let materials = p.surface_materials.get_or_insert_with(Vec::new);
    if is_significant_deposit(materials, transfers, slots) {
        surface.material_epoch += 1;
    }
    if rho_s < LOW_DENSITY_LIMIT && rr > low_density_threshold {
        return None;
    }
    let mut rec = GpuMaterialTransfer {
        atlas_index: surface.atlas_index as f32,
        radius: rr as f32,
        position: local_to_surface(e.body_normal_initial, true),
        ..GpuMaterialTransfer::default()
    };
    let mut any = false;
    for (t, (_, bucket_phases)) in transfers.iter().zip(&phases) {
        let Some(m) = material(t.material_id) else { continue };
        let k = match materials.iter().position(|m| m.material_id == t.material_id) {
            Some(k) => k,
            None => {
                if materials.len() as i32 >= slots {
                    continue;
                }
                let free = surface.get_free_slot(slots);
                if free < 0 {
                    continue;
                }
                surface.occupied_material_slots |= 1 << free;
                let f = bucket_phases.unwrap_or(Vec3::new(1.0, 0.0, 0.0));
                materials.push(SurfaceMaterial {
                    material_id: t.material_id,
                    map_index: free,
                    fractions: f,
                    new_fractions: f,
                    flags: SurfaceMaterialFlags::None,
                    ..SurfaceMaterial::default()
                });
                materials.len() - 1
            }
        };
        let liquid_density = m.params.liquid_density;
        if liquid_density <= 0.0 {
            continue;
        }
        let hgt = t.mass / liquid_density as f64 / (3.1415927410125732 * (r * r)) / surface.elevation_range as f64;
        if hgt > 0.0 {
            let slot = materials[k].map_index as usize;
            rec.mat_radius[slot] = rr as f32;
            rec.mat_value[slot] = hgt as f32;
            any = true;
        }
    }
    any.then_some(rec)
}

/// SI §5.7: `SurfaceMaterialTransferSystem.OnUpdate` and its `MaterialTransfer` batches. FR T2.8's second gate.
pub(crate) fn surface_material_transfer_system(w: &mut UsWorld) {
    if w.quirks.t2_8_impact_events_paused && w.state.advance_time <= 0.0 {
        // FR T2.8 fix: no deposit while paused.
        return;
    }
    // quirk kept with the switch off (SI §4, FR T2.8): `transfer.Mass` (not scaled by delta) is deposited again on
    // every paused frame, since only `TransferMaterialSystem`, which skips paused frames, clears the buffer.
    let threshold = w.settings.low_density_impact_radius_threshold as f64;
    let mut records = Vec::new();
    for pid in w.pairs.ids() {
        let Some(pe) = w.pairs.get(pid) else { continue };
        let Some(e) = pe.impact_event else { continue };
        if pe.transferred_surface_material.is_empty() {
            continue;
        }
        let transfers = pe.transferred_surface_material.clone();
        if e.primary.and_then(|p| w.live_body(p)).is_none_or(|b| b.surface.is_none()) {
            continue;
        }
        if let Some(rec) = transfer_deposit(w, &e, &transfers, threshold) {
            records.push(rec);
        }
    }
    if records.is_empty() {
        return;
    }
    let (data, index, count) = pipeline(records, |r| r.atlas_index);
    for batch in 0..w.surface.config.batches() {
        let constants = Constants::MapOffset(MapOffsetConstants { map_index_offset: (batch * 4) as f32, ..Default::default() });
        let job = GpuJob::new(Kernel::MaterialTransfer, constants, count)
            .buffer("indexBuffer", index.clone())
            .buffer("dataBuffer", data.clone());
        let job = w.surface.with_batch_maps(job, batch);
        w.surface.add(job);
    }
}

/// SI §5.5: `PrepareImpactDataJob.NormalToSurface`: the contact normal (in the primary's frame) turned into body
/// `normal_to`'s (u, v); the secondary sees it reversed.
fn normal_to_surface(normal: Vec3, normal_to: Quat, primary: Quat, is_secondary: bool) -> [f32; 2] {
    let mut v = rotate_f32(primary, normal);
    if is_secondary {
        v *= -1.0;
    }
    local_to_surface(rotate_f32(quat_inverse(normal_to), v), false)
}

/// SI §5.5, FR T2.5: `craterFraction`. US: `min(delta / MaxDuration, 1)`, applied every frame the event lives.
pub(super) fn crater_fraction(e: &ImpactEvent, delta: f64, fix: bool) -> f32 {
    if fix {
        // FR T2.5 fix: the share of [0, MaxDuration] this frame covered, `Age` already advanced by `delta`.
        let md = e.max_duration;
        if md <= 0.0 {
            return if e.age - delta == 0.0 { 1.0 } else { 0.0 };
        }
        return ((math_min(e.age, md) - math_min(e.age - delta, md)) / md) as f32;
    }
    // quirk kept with the switch off (SI §7, FR T2.5): craters keep deepening past `MaxDuration`.
    math_min(delta / e.max_duration, 1.0) as f32
}

/// The bodies an impact record reads (`ComponentLookup`s; a missing secondary reads defaults).
pub(super) struct ImpactBodies {
    pub m1: f64,
    pub r1: f64,
    pub rho1: f64,
    pub m2: f64,
    pub r2: f64,
    pub rot1: Quat,
    pub rot2: Quat,
    pub dv2: f64,
    pub sec_is_member: bool,
    pub primary: Option<(i32, f32)>,
    pub secondary: Option<(i32, f32)>,
}

/// SI §5.5: `PrepareImpactDataJob.Execute`: one `GpuImpact` per body of the impact that has a `Surface`.
pub(super) fn impact_records(b: &ImpactBodies, e: &ImpactEvent, delta: f64, enable_heating: bool, fix_crater: bool) -> Vec<GpuImpact> {
    let h = if enable_heating { 0.1 * e.heating_power } else { 0.0 };
    let mt = b.m1 + e.impactor_mass;
    let lr = largest_remnant_mass(mt, e.estimated_total_energy / mt, b.r1, b.rho1);
    let m_ej = math_max(mt - lr, e.impactor_mass);
    let cf = crater_fraction(e, delta, fix_crater);
    let record = |atlas: i32, c: f32, rb: f64, mb: f64, main: [f32; 2], sec: [f32; 2], ring: bool| {
        let c = c as f64;
        let ring_temperature = if ring { math_min(0.5 * b.dv2 / c, 4000.0) } else { 0.0 };
        let vesc = (1.33481662E-10 * mb / rb).sqrt();
        GpuImpact {
            atlas_index: atlas as f32,
            main_radius: (e.main_shockwave_radius / rb) as f32,
            secondary_radius: (e.secondary_shockwave_radius / rb) as f32,
            intersection_ring: (e.intersection_ring_radius / rb) as f32,
            main_position: main,
            secondary_position: sec,
            temperature_change: (h * delta / (c * m_ej)) as f32,
            ring_temperature: ring_temperature as f32,
            crater_radius: math_clamp(e.crater_radius / rb, 0.0, 1.0) as f32,
            max_crater_radius: math_clamp(e.max_crater_radius / rb, 0.0, 1.0) as f32,
            crater_fraction: cf,
            hardness: e.hardness as f32,
            kinetic: 1000.0,
            pressure_factor: (math_min(e.shockwave_strength, 1.0) * math_min(e.average_speed / vesc, 1.0)) as f32,
            ..GpuImpact::default()
        }
    };
    let mut out = Vec::new();
    if let Some((atlas, c)) = b.primary {
        let sec = normal_to_surface(e.body_normal, b.rot1, b.rot1, false);
        let main = normal_to_surface(e.body_normal_initial, b.rot1, b.rot1, false);
        let ring = b.sec_is_member && b.secondary.is_some() && enable_heating;
        out.push(record(atlas, c, b.r1, b.m1, main, sec, ring));
    }
    if let Some((atlas, c)) = b.secondary {
        let sec = normal_to_surface(e.body_normal, b.rot2, b.rot1, true);
        let main = normal_to_surface(e.body_normal_initial, b.rot2, b.rot1, true);
        out.push(record(atlas, c, b.r2, b.m2, main, sec, enable_heating));
    }
    out
}

/// What the impact job reads of its two bodies; `None` when the event does not qualify.
pub(super) fn impact_bodies(w: &UsWorld, e: &ImpactEvent) -> Option<ImpactBodies> {
    let pid = e.primary?;
    let p = w.live_body(pid)?;
    if e.hardness == 0.0 || e.heating_power == 0.0 || p.n_body_member.is_none() {
        return None;
    }
    let s = e.secondary.and_then(|id| w.live_body(id));
    let (pos2, vel2) = s.map_or((DVec3::ZERO, DVec3::ZERO), |s| (s.position.value, s.velocity.value));
    let v_surf =
        surface_point_world_velocity(pos2 - p.position.value, p.angular_velocity.value, p.rotation.value, p.velocity.value);
    let heat = |b: &crate::usim::body::Body| b.surface.map(|sf| (sf.atlas_index, b.temperature.map_or(0.0, |t| t.specific_heat_capacity)));
    Some(ImpactBodies {
        m1: p.mass.value,
        r1: p.radius.value,
        rho1: p.density.value,
        m2: s.map_or(0.0, |s| s.mass.value),
        r2: s.map_or(0.0, |s| s.radius.value),
        rot1: p.rotation.value,
        // `GetComponentOrDefault`: a missing secondary's rotation is the zero quaternion (read only when it has a
        // `Surface`, so it exists).
        rot2: s.map_or(Quat::from_xyzw(0.0, 0.0, 0.0, 0.0), |s| s.rotation.value),
        dv2: (vel2 - v_surf).length_squared(),
        sec_is_member: s.is_some_and(|s| s.n_body_member.is_some()),
        primary: heat(p),
        secondary: s.and_then(heat),
    })
}

/// SI §5.5: `SurfaceImpactHeatSystem.OnUpdate` and its dispatch (`ImpactArea`, then `ImpactInfluence` over the same
/// index table). FR T2.8's first gate.
pub(crate) fn surface_impact_heat_system(w: &mut UsWorld) {
    if w.quirks.t2_8_impact_events_paused && w.state.advance_time <= 0.0 {
        // FR T2.8 fix: no ring floor, crater shape or influence re-applied while paused.
        return;
    }
    // quirk kept with the switch off (SI §4, FR T2.8): no pause check; ring heat, crater shape and influence apply on
    // every paused frame (temperature change and crater fraction are 0 then).
    let delta = w.state.advance_time;
    let enable_heating = w.config.enable_heating;
    let fix_crater = w.quirks.t2_5_crater_max_duration;
    let mut records = Vec::new();
    for pid in w.pairs.ids() {
        let Some(pe) = w.pairs.get(pid) else { continue };
        let Some(e) = pe.impact_event else { continue };
        let Some(bodies) = impact_bodies(w, &e) else { continue };
        let made = impact_records(&bodies, &e, delta, enable_heating, fix_crater);
        if pe.impact_event_start {
            let owners: Vec<BodyId> =
                [bodies.primary.and(e.primary), bodies.secondary.and(e.secondary)].into_iter().flatten().collect();
            for (body, r) in owners.into_iter().zip(&made) {
                w.report.push(ReportEvent::CraterStarted {
                    body,
                    position: r.main_position,
                    max_crater_radius: r.max_crater_radius,
                });
            }
        }
        records.extend(made);
    }
    if records.is_empty() {
        return;
    }
    let (data, index, count) = pipeline(records, |r| r.atlas_index);
    let size = w.surface.atlas_size();
    let constants = Constants::ImpactArea(ImpactAreaConstants {
        inflation: 1.1,
        crater_depth: w.settings.crater_depth,
        ..Default::default()
    });
    let area = GpuJob::new(Kernel::ImpactArea, constants, count)
        .buffer("indexBuffer", index.clone())
        .buffer("dataBuffer", data.clone())
        .texture("datamap", Map::Datamap, Access::ReadWrite, size);
    w.surface.add(area);
    let influence = GpuJob::new(Kernel::ImpactInfluence, Constants::Grid48(GridConstants48::default()), count)
        .buffer("indexBuffer", index)
        .buffer("dataBuffer", data)
        .texture("influenceMap", Map::InfluenceMap, Access::ReadWrite, size);
    w.surface.add(influence);
}

/// STF §5.2.5: `PrepareRamPressureDataJob.Execute`.
pub(super) fn ram_pressure(w: &UsWorld, id: BodyId, delta: f64) -> Option<GpuRamPressure> {
    let b = w.live_body(id)?;
    let s = b.surface?;
    let t = b.temperature?;
    if s.atlas_index < 0 || t.ram_pressure_power <= 0.0 {
        return None;
    }
    let a = w.live_body(b.orbital_info.strongest_attractor?)?;
    if a.radius.value <= b.radius.value {
        return None;
    }
    let x = b.position.value - a.position.value;
    let d = x.length();
    let shell = a.radius.value * 1.02;
    if d < a.radius.value || d >= b.radius.value + shell {
        return None;
    }
    let q = quat_inverse(b.rotation.value);
    let direction = rotate_f32(q, normalize(x).as_vec3());
    let motion = rotate_f32(q, normalize(b.velocity.value - a.velocity.value).as_vec3());
    let capacity = (t.surface_heat_capacity * 4.0f32) as f64 * std::f64::consts::PI * b.radius.value * b.radius.value;
    Some(GpuRamPressure {
        atlas_index: s.atlas_index as f32,
        direction: direction.to_array(),
        motion: motion.to_array(),
        temperature_change: (t.ram_pressure_power / capacity * delta) as f32,
        distance_to_atmosphere: (shell - d) as f32,
        radius: b.radius.value as f32,
    })
}

/// STF §5.2.5: `SurfaceRamPressureSystem.OnUpdate` (skipped while paused) and its `RamPressure` dispatch.
pub(crate) fn surface_ram_pressure_system(w: &mut UsWorld) {
    let delta = w.state.advance_time;
    if delta <= 0.0 {
        return;
    }
    let records: Vec<GpuRamPressure> = w.live_ids().into_iter().filter_map(|id| ram_pressure(w, id, delta)).collect();
    if records.is_empty() {
        return;
    }
    let (data, index, count) = pipeline(records, |r| r.atlas_index);
    let size = w.surface.atlas_size();
    let job = GpuJob::new(Kernel::RamPressure, Constants::Grid(GridConstants::default()), count)
        .buffer("indexBuffer", index)
        .buffer("dataBuffer", data)
        .texture("datamap", Map::Datamap, Access::ReadWrite, size);
    w.surface.add(job);
}
