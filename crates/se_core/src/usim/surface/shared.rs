//! `SurfaceSharedDataSystem` (STF §5.1; SI §3.4): each frame's per-object GPU data, the radiative sources and the
//! material parameters, uploaded by its dispatch closure (the Init group's last), so every later kernel sees them.

use glam::{DMat3, Quat};

use super::records::{
    material_colors_gpu, material_params_gpu_bytes, records_bytes, GpuMaterialColors, GpuRadiationSource, PerObjectData,
    PerObjectTransform,
};
use super::{Queued, SharedBuffer};
use crate::usim::config::{math_max, math_min};
use crate::usim::materials::{determine_celestial_type, materials, CelestialType};
use crate::usim::radiation::radiation_sources;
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
    material_colors: Vec<u8>,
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
            SharedBuffer::MaterialColors => &self.material_colors,
        }
    }

    fn slot(&mut self, buffer: SharedBuffer) -> &mut Vec<u8> {
        match buffer {
            SharedBuffer::PerObjectData => &mut self.per_object_data,
            SharedBuffer::PerObjectTransform => &mut self.per_object_transform,
            SharedBuffer::RadiativeSources => &mut self.radiative_sources,
            SharedBuffer::MaterialData => &mut self.material_data,
            SharedBuffer::MaterialIndices => &mut self.material_indices,
            SharedBuffer::MaterialColors => &mut self.material_colors,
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
pub(super) fn clamp_f32(x: f64) -> f32 {
    x.clamp(-3.4028234663852886E+38, 3.4028234663852886E+38) as f32
}

/// STF §5.1: `SurfaceSharedDataSystem.OnUpdate` with `UpdateSharedDataJob`, `GatherSurfacePositionsJob`,
/// `UpdateRadiationSourcesJob`, `UpdateMaterialParamsJob` and its upload closure.
/// STF §5.1 (`SurfaceSharedDataSystem.cs:288-317`): the lapse rate `g / cp` of a body with an atmosphere, capped so
/// the top of the relief is not colder than the background, 0 for anything but a terrestrial planet or planetoid.
/// `gravity` is the f32 surface gravity; the cap reads the tile's `temperature_sea_level.z`.
pub(crate) fn lapse_rate(
    atmosphere: Option<&crate::usim::atmosphere::Atmosphere>,
    gravity: f32,
    surface: &super::Surface,
    ty: CelestialType,
    background_temp: f64,
) -> f64 {
    let mut lapse = 0.0f64;
    if let Some(atm) = atmosphere {
        lapse = if atm.mass > 0.0 { gravity as f64 / atm.specific_heat_const_pressure() } else { 0.0 };
        if atm.mass > 0.0 && surface.elevation_to_radius_ratio > 0.0 {
            let cap = (surface.temperature_sea_level.z as f64 - background_temp) / surface.elevation_range as f64;
            lapse = math_min(lapse, cap);
        }
        lapse = math_max(lapse, 0.0);
    }
    if !matches!(ty, CelestialType::TerrestrialPlanet | CelestialType::Planetoid) {
        lapse = 0.0;
    }
    lapse
}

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
    // `backgroundTemp`: `Settings.CMBTemperature` (`?? 2.725` without settings, which a world always has).
    let background_temp = s.cmb_temperature;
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
        // STF §5.1: the `Atmosphere` branch (`SurfaceSharedDataSystem.cs:288-317`): water's phase temperatures at
        // the surface pressure (render only), the lapse rate `g / cp` and its cap, and the tile's first seed.
        let mut phase_temps = glam::Vec4::ZERO;
        if let Some(atm) = b.atmosphere {
            let p = math_max(atm.pressure, 10.0);
            let p_bar = 100.0 * (p * 1E-05);
            let low = (temperature.surface as f64) < 373.15;
            let (a, bb, c) = if low { (8.07131, 1730.63, 233.426) } else { (8.14019, 1810.94, 244.485) };
            let boil = bb / (a - (p * 0.007501).log10()) - c - -273.15;
            let x = 0.35;
            let mut freeze = (-0.0575 + 0.001710523 * f64::sqrt(x) - 0.0002154996 * x) * x - 0.000753 * p_bar - -273.15;
            if boil < freeze {
                freeze = boil - a;
            }
            phase_temps = glam::Vec4::new(
                (freeze - 10.3) as f32,
                (freeze - 1.3) as f32,
                (boil - 5.0) as f32,
                (boil + 5.0) as f32,
            );
            if !surface.readback_received {
                let t = glam::Vec3::splat(temperature.surface);
                surface.temperature_sea_level = t;
                surface.temperature_surface = t;
                surface.readback_received = true;
            }
        }
        let ty = determine_celestial_type(b.mass.value, b.radius.value, b.composition.gas_thickness, g);
        let lapse = lapse_rate(b.atmosphere.as_ref(), gravity, surface, ty, background_temp);
        // The geostrophic wind (`:320-355`): a custom speed when enabled; else from the sea-level temperature
        // contrast, written back into a disabled component.
        let wind = match b.geostrophic_wind {
            Some(gw) if gw.enabled => gw.speed as f64,
            _ => {
                let mut v = 0.0;
                let tsl = surface.temperature_sea_level;
                if tsl.x as f64 > 0.0
                    && let Some(atm) = b.atmosphere
                {
                    let dp = (atm.pressure * (tsl.y as f64 / tsl.x as f64 - 1.0)).abs();
                    let length = std::f64::consts::PI / 2.0 * b.radius.value;
                    let rho = if tsl.z as f64 > 0.0 { atm.pressure / (287.058 * tsl.z as f64) } else { 0.0 };
                    let coriolis = 2.0 * spin * 45.0f64.to_radians().sin();
                    let mu = if atm.mean_molecular_weight_dry_air > 0.0 { atm.mean_molecular_weight_dry_air } else { 43.5 };
                    let c2 = 11640.24694 * temperature.surface as f64 / mu;
                    let cap = if c2 > 0.0 && !c2.is_infinite() { c2.sqrt() } else { 0.0 };
                    if (length * rho * coriolis).abs() > 0.0 {
                        v = math_min(dp / (length * rho * coriolis), cap);
                    }
                    if omega.y < 0.0 {
                        v = 0.0 - v;
                    }
                }
                if let Some(gw) = b.geostrophic_wind.as_mut() {
                    gw.speed = v as f32;
                }
                v
            }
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
    // `GatherSurfacePositionsJob` and `UpdateRadiationSourcesJob` (STF §5.1, `:1049-1080`, `:1394-1431`): every
    // emitter bright enough at some surface body, else the nearest one (`radiation`).
    let surfaces: Vec<glam::DVec3> =
        w.live_ids().iter().filter_map(|&id| w.live_body(id).filter(|b| b.surface.is_some())).map(|b| b.position.value).collect();
    let tb = math_max(background_temp, 2.725);
    let cutoff = 7.125634793166226E-08 * tb * tb * tb * tb;
    let radiation_sources: Vec<GpuRadiationSource> = radiation_sources(w, &surfaces, cutoff)
        .into_iter()
        .map(|(p, l)| GpuRadiationSource { position: [p.x as f32, p.y as f32, p.z as f32], luminosity: l as f32 })
        .collect();
    // `UpdateMaterialParamsJob`: every material's `GPUParams`, in `MaterialsByDensityDescending` order.
    let mut material_data = Vec::new();
    for m in materials() {
        material_data.extend_from_slice(&material_params_gpu_bytes(&m.params));
    }
    // `UpdateMaterialColorsJob`: every material's colours, in the same order.
    let colors: Vec<GpuMaterialColors> = materials().iter().map(material_colors_gpu).collect();
    let host = &w.surface.host;
    let per_object = records_bytes(&host.per_object_data[..surfaces_count]);
    let transforms = records_bytes(&host.per_object_transform[..surfaces_count]);
    let q = &mut w.surface.queue;
    q.push(Queued::Upload(SharedBuffer::PerObjectData, per_object));
    q.push(Queued::Upload(SharedBuffer::PerObjectTransform, transforms));
    q.push(Queued::Upload(SharedBuffer::RadiativeSources, records_bytes(&radiation_sources)));
    q.push(Queued::Upload(SharedBuffer::MaterialColors, records_bytes(&colors)));
    q.push(Queued::Upload(SharedBuffer::MaterialData, material_data));
}

impl SharedContents {
    /// `SurfaceSimulationManagedData.radiativeSourceCount`, as the closures read it at playback.
    pub fn radiative_source_count(&self) -> f32 {
        (self.radiative_sources.len() / 16) as f32
    }
}
