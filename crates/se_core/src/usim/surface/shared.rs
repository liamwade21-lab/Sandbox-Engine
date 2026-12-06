//! `SurfaceSharedDataSystem` (STF §5.1; SI §3.4): each frame's per-object GPU data, the radiative sources and the
//! material parameters, uploaded by its dispatch closure (the Init group's last), so every later kernel sees them.

use glam::{DMat3, Quat};

use super::records::{material_params_gpu_bytes, records_bytes, GpuRadiationSource, PerObjectData, PerObjectTransform};
use super::{Queued, SharedBuffer};
use crate::usim::materials::materials;
use crate::usim::maths::{float3x3_from_quat, mul, narrow, transpose, widen};
use crate::usim::spin::{quat_inverse, quat_mul};
use crate::usim::world::UsWorld;

/// The shared GPU buffers' contents as last uploaded (`SurfaceSimulationManagedData`'s buffers).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SharedContents {
    per_object_data: Vec<u8>,
    per_object_transform: Vec<u8>,
    radiative_sources: Vec<u8>,
    material_data: Vec<u8>,
    material_indices: Vec<u8>,
}

impl SharedContents {
    pub fn set(&mut self, buffer: SharedBuffer, bytes: Vec<u8>) {
        *self.slot(buffer) = bytes;
    }

    pub fn get(&self, buffer: SharedBuffer) -> &[u8] {
        match buffer {
            SharedBuffer::PerObjectData => &self.per_object_data,
            SharedBuffer::PerObjectTransform => &self.per_object_transform,
            SharedBuffer::RadiativeSources => &self.radiative_sources,
            SharedBuffer::MaterialData => &self.material_data,
            SharedBuffer::MaterialIndices => &self.material_indices,
        }
    }

    fn slot(&mut self, buffer: SharedBuffer) -> &mut Vec<u8> {
        match buffer {
            SharedBuffer::PerObjectData => &mut self.per_object_data,
            SharedBuffer::PerObjectTransform => &mut self.per_object_transform,
            SharedBuffer::RadiativeSources => &mut self.radiative_sources,
            SharedBuffer::MaterialData => &mut self.material_data,
            SharedBuffer::MaterialIndices => &mut self.material_indices,
        }
    }
}

/// The host arrays US keeps between frames (`SurfaceUtils.EnsureSize` only grows them, doubling, and never clears
/// them, so a freed tile's entry stays as it was: SI §7).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct HostArrays {
    pub per_object_data: Vec<PerObjectData>,
    pub per_object_transform: Vec<PerObjectTransform>,
    /// `SurfaceMaterialTrackingSystem.materiaIndexArray`: one `float4x4` per entry.
    pub material_indices: Vec<[f32; 16]>,
}

/// `SurfaceUtils.EnsureSize(ref NativeArray, count)`: `count >= Length` resizes to `count·2`.
pub(crate) fn ensure_size<T: Default + Clone>(array: &mut Vec<T>, count: usize) {
    if count >= array.len() {
        array.resize(count * 2, T::default());
    }
}

/// `quaternion.Euler(radians(90), radians(90), 0)` (ZXY), f32, in Unity.Mathematics' term order.
// The `* -1.0` and `* 1.0` terms are Unity's sign vector, kept so the products round as US's do.
#[allow(clippy::neg_multiply, clippy::identity_op)]
fn texture_space_adjustment() -> Quat {
    let half = 0.5f32 * (90.0f32 * 0.017_453_292f32);
    let (sx, cx) = (half.sin(), half.cos());
    let (sy, cy) = (sx, cx);
    let (sz, cz) = (0.0f32, 1.0f32);
    Quat::from_xyzw(
        sx * cy * cz + sy * sz * cx * -1.0,
        sy * cx * cz + sx * sz * cy * 1.0,
        sz * cx * cy + sx * sy * cz * -1.0,
        cx * cy * cz + sy * sz * sx * 1.0,
    )
}

/// The `float3x3` columns of a `double3x3` cast to f32 (column-major).
fn columns(m: &DMat3) -> [f32; 9] {
    let f = narrow(m);
    let (a, b, c) = (f.x_axis, f.y_axis, f.z_axis);
    [a.x, a.y, a.z, b.x, b.y, b.z, c.x, c.y, c.z]
}

/// `math.clamp(x, -float.MaxValue, float.MaxValue)` then `(float)`.
fn clamp_f32(x: f64) -> f32 {
    x.clamp(-3.4028234663852886E+38, 3.4028234663852886E+38) as f32
}

/// STF §5.1: `SurfaceSharedDataSystem.OnUpdate` with `UpdateSharedDataJob`, `GatherSurfacePositionsJob`,
/// `UpdateRadiationSourcesJob`, `UpdateMaterialParamsJob` and its upload closure.
pub(crate) fn surface_shared_data_system(w: &mut UsWorld) {
    let config = w.surface.config;
    let surfaces_count = (config.grid_size * config.grid_size) as usize;
    let host = &mut w.surface.host;
    ensure_size(&mut host.per_object_data, surfaces_count);
    ensure_size(&mut host.per_object_transform, surfaces_count);
    let s = &w.settings;
    // `SurfaceSharedDataSystem.cs:1365-1375`: the flags from `Sandbox.ActiveSimulation.Settings`.
    let heating_flags = (s.enable_surface_heating && s.enable_heating) as i32
        | (s.enable_heat_flow as i32) << 1
        | (s.cooling_enabled as i32) << 2;
    let material_flags = s.enable_phases as i32
        | (s.enable_gas_flow as i32) << 1
        | (s.enable_liquid_flow as i32) << 2
        | (s.enable_geostrophic_wind as i32) << 3;
    let simulation_flags = (s.enable_spin_liquid_flow_effects as i32) << 1
        | (s.enable_spin_gas_flow_effects as i32) << 2
        | (s.enable_tidal_liquid_flow_effects as i32) << 3
        | (s.enable_tidal_gas_flow_effects as i32) << 4;
    let occlusion = if s.enable_surface_occlusion { 1.0f32 } else { 0.0 };
    let silicate = if s.enable_silicate_flow { 1.0f32 } else { 0.0 };
    let surface_features = [
        s.surface_occlusion_elevation_scale * occlusion,
        s.surface_occlusion_normal_intensity * occlusion,
        s.surface_occlusion_albedo_normals_flattening_strength * occlusion,
        s.silicate_melt_intensity * silicate,
    ];
    let advance_time = w.state.advance_time;
    let g = w.config.g;
    let adjustment = texture_space_adjustment();
    for id in w.live_ids() {
        let Some(b) = w.bodies.get_mut(id).filter(|b| !b.is_pending()) else { continue };
        let has_nbody = b.n_body_member.is_some();
        let Some(temperature) = b.temperature else { continue };
        let Some(surface) = b.surface.as_mut() else { continue };
        if surface.atlas_index < 0 {
            continue;
        }
        let omega = b.angular_velocity.value;
        let spin = omega.length();
        let period = if spin > 0.0 { std::f64::consts::PI * 2.0 / spin } else { 0.0 };
        let rotation_average = if advance_time > 10.0 * period { 1.0f32 } else { 0.0 };
        let radius = clamp_f32(b.radius.value);
        let mass = clamp_f32(b.mass.value);
        let gravity = clamp_f32(g * b.mass.value / (b.radius.value * b.radius.value));
        let tidal = b.tidal_effects.map_or([0.0; 9], |t| {
            let inv = widen(&float3x3_from_quat(quat_inverse(b.rotation.value)));
            columns(&mul(&mul(&inv, &t.stress), &transpose(&inv)))
        });
        let mut deformation = [0.0f32; 16];
        match b.deformation_state.as_ref() {
            // `new float4x4((float3x3)Deformation, float3.zero)`.
            Some(d) => {
                let c = columns(&d.deformation);
                deformation[0..3].copy_from_slice(&c[0..3]);
                deformation[4..7].copy_from_slice(&c[3..6]);
                deformation[8..11].copy_from_slice(&c[6..9]);
                deformation[15] = 1.0;
            }
            None => {
                for k in [0, 5, 10, 15] {
                    deformation[k] = 1.0;
                }
            }
        }
        // P7 (therm §3.2): the `Atmosphere` branch (water phase temperatures, the lapse rate and its cap), then
        // `lapse = 0` unless `DetermineCelestialType(M, R, GasThickness, G)` is a terrestrial planet or planetoid. No
        // body has an `Atmosphere` component yet: phase temps 0, lapse rate 0.
        // The branch's first seed is ported now: in US every body with a `Surface` has an `Atmosphere` (`Body.cs:3248`
        // gives one, with `Textures`, to every celestial that is not a prefab or a black hole; the `Surface` grant and
        // the eligibility grant both need that), so until a readback arrives the tile's temperatures are the body's
        // own, and a sea-level answer arriving first never hands `Temperature.Surface` the unset 0 K.
        if !surface.readback_received {
            let t = glam::Vec3::splat(temperature.surface);
            surface.temperature_sea_level = t;
            surface.temperature_surface = t;
            surface.readback_received = true;
        }
        let phase_temps = glam::Vec4::ZERO;
        let lapse = 0.0f64;
        // The geostrophic wind: a custom speed when enabled; else computed, which needs an `Atmosphere` (P7) and so
        // is 0 here, and written back into a disabled component.
        let wind = match b.geostrophic_wind.as_mut() {
            Some(gw) if gw.enabled => gw.speed as f64,
            Some(gw) => {
                gw.speed = 0.0;
                0.0
            }
            None => 0.0,
        };
        surface.phase_temps = phase_temps;
        surface.lapse_rate = lapse as f32;
        let a = surface.atlas_index as usize;
        let host = &mut w.surface.host;
        host.per_object_data[a] = PerObjectData {
            freezing_point: phase_temps.y + 1.3,
            boiling_point: phase_temps.w - 5.0,
            albedo: b.albedo.value,
            radius,
            mass,
            lapse_rate: lapse as f32,
            non_directional_power: clamp_f32(temperature.non_directional_power()),
            volume_power: clamp_f32(temperature.volume_heating_power()),
            localized_power: clamp_f32(temperature.localized_power()),
            elevation_range: surface.elevation_range,
            elevation_min: surface.elevation.x,
            surface_gravity: gravity,
            spin_vector: [omega.x as f32, omega.y as f32, omega.z as f32],
            tidal_tensor: tidal,
            surface_heat_capacity: temperature.surface_heat_capacity,
            specific_heat_capacity: temperature.specific_heat_capacity,
            emissivity_factor: temperature.emissivity_factor,
            sea_level_elevation: surface.sea_level,
            sea_level_temperature: [surface.temperature_sea_level.y, surface.temperature_sea_level.x],
            geostrophic_wind_speed: wind as f32,
            rotation_average,
            heating_flags: if has_nbody { heating_flags } else { heating_flags & -2 },
            material_flags,
            simulation_flags,
            visibility_flags: surface.visibility_flags,
            surface_normal_strength: surface_features,
            ..PerObjectData::default()
        };
        let p = b.position.value;
        let r = quat_mul(b.rotation.value, adjustment);
        host.per_object_transform[a] = PerObjectTransform {
            position: [p.x as f32, p.y as f32, p.z as f32],
            rotation: [r.x, r.y, r.z, r.w],
            deformation,
            ..PerObjectTransform::default()
        };
    }
    // `UpdateRadiationSourcesJob` (STF §5.1): every `RadiationSource + Luminosity` emitter bright enough at a surface
    // body, else the nearest one. P7 (stars §5.1) gives bodies `Luminosity`; until then there is no emitter.
    let radiation_sources: Vec<GpuRadiationSource> = Vec::new();
    // `UpdateMaterialParamsJob`: every material's `GPUParams`, in `MaterialsByDensityDescending` order.
    let mut material_data = Vec::new();
    for m in materials() {
        material_data.extend_from_slice(&material_params_gpu_bytes(&m.params));
    }
    let host = &w.surface.host;
    let per_object = records_bytes(&host.per_object_data[..surfaces_count]);
    let transforms = records_bytes(&host.per_object_transform[..surfaces_count]);
    let q = &mut w.surface.queue;
    q.push(Queued::Upload(SharedBuffer::PerObjectData, per_object));
    q.push(Queued::Upload(SharedBuffer::PerObjectTransform, transforms));
    q.push(Queued::Upload(SharedBuffer::RadiativeSources, records_bytes(&radiation_sources)));
    q.push(Queued::Upload(SharedBuffer::MaterialData, material_data));
}

impl SharedContents {
    /// `SurfaceSimulationManagedData.radiativeSourceCount`, as the closures read it at playback.
    pub fn radiative_source_count(&self) -> f32 {
        (self.radiative_sources.len() / 16) as f32
    }
}
