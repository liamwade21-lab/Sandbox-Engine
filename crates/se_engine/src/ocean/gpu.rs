//! One fixed size array shared across terrain nodes. The CPU uploads modes and
//! pressure packets once. No copies of surface data back to the simulation.
use super::*;
use bevy::asset::RenderAssetUsages;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    sampler, storage_buffer_read_only_sized, storage_buffer_sized, texture_2d_array, texture_storage_2d, texture_storage_2d_array,
};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::storage::GpuShaderBuffer;
use bevy::render::texture::GpuImage;
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};

mod verify;

const FORMAT: TextureFormat = TextureFormat::Rgba16Float;
const TRAIL_SPAN: f32 = 192.0;
const TRAIL_LAYER: u32 = 7;
const WAKE_LAYER: u32 = 8;
const ICE_LAYER: u32 = 9;
const LIGHT_LAYER: u32 = 11;
// Layer 12 is distant slope, 13 and 14 carry the two geometric bands'
// strain tensors and horizontal orbital flow for breaking and entrainment.
const OUTER_LAYER: u32 = 12;
const ORBITAL_LAYERS: u32 = 2;
const HORIZON_LAYER: u32 = OUTER_LAYER + 1 + ORBITAL_LAYERS;
// Workgroup plane 7 is free during integration because the foam in
// texture layer 7 is written later. Use it for the 84 m pressure grid.
const WAKE_TRACK: u32 = HORIZON_LAYER + 1;
const CAP_LAYER: u32 = WAKE_TRACK + 1;
const SPUME_LAYER: u32 = CAP_LAYER + 1;
const WIDE_SPAN: f32 = 11_264.;
const CHOP_SPAN: f32 = 912.;
const LIGHT_SPAN: f32 = 24.;
const LIGHT_SIDE: u32 = 384;

/// Retain the sampling lattice in the body frame while it follows the eye.
/// Reproject first, then reduce the offset to half a texel in either direction.
fn lattice(previous: Vec4, shift: Vec2, pitch: f32) -> Vec2 {
    let offset = shift - previous.xy();
    let q = Vec2::new(previous.z * offset.x + previous.w * offset.y,
        previous.z * offset.y - previous.w * offset.x);
    q - (q / pitch).round() * pitch
}

// Convert metres in the new plane back to previous metres. Do the
// subtraction before narrowing to f32. This also handles crossing a pole.
fn reprojection(old: Basis, current: Basis) -> Vec4 {
    let delta = old.project(current.origin - old.origin).as_vec2();
    let axis = old.project(current.east).as_vec2().normalize_or(Vec2::X);
    Vec4::new(delta.x, delta.y, axis.x, axis.y)
}

#[derive(Clone, Copy, ShaderType)]
pub(super) struct OceanFrame {
    pub key: Vec4,       // active radius and seed, wave detail, height of the eye
    pub east: Vec4,      // spherical body tangent, mean sea height
    pub north: Vec4,     // tangent, Hs
    pub flow: Vec4,      // current, wind speed, fraction of a storm
    pub wind: Vec4,      // wind direction, clock, storm severity
    pub capillary: Vec4, // group velocity, damping, wavelength, direct impact gain
    pub breaking: Vec4,  // compression RMS, threshold, effective wind, phase mobility
    pub scale: Vec4,     // peak wavelength, slope RMS, g, packets
    pub optical: Vec4,   // index of refraction, ice, suspended matter, water fraction
    pub extinction: Vec4,
    pub scatter: Vec4,
    pub spans: Vec4,
    pub adjust: Vec4,    // offset from the field origin in tangent metres, impulse grid edges
    pub origin: Vec4,    // precise phase anchor for foam and caustics
    pub coast_map: Vec4, // solver grid origin and rotated inverse span
    pub previous: Vec4,  // offset, cos and sin to the previous tangent frame
    pub drift: Vec4,     // advected ice offset and liquid precipitation
    pub ice_origin: Vec4, // absolute tangent centre minus drift, inverse radius
    pub frost: Vec4,      // camera minus ice drift modulo 16 m, fractional supercooling response
    pub slab: Vec4,      // freeboard, thickness, draft, displaced fraction
    pub memory: Vec4,    // advection time, lifetime, span, history valid
    pub up: Vec4,        // render frame up and water visibility
    pub lens: Vec4,      // local surface normal and dome port radius in metres
    pub axis_x: Vec4,    // render east, take the background snapshot
    pub axis_y: Vec4,    // render north, underwater column active
    pub light: Vec4,     // world primary sun direction and daylight
    pub irradiance: Vec4, // all suns, atmospheric mass
    pub tide: Vec4,      // local gradient per metre, shelf bound, planet detail
    pub potential: [Vec4; 2], // quadrupole diagonal and twice its cross terms
    pub currents: [Vec4; 81], // spatial surface flow relative to the active patch
    pub outer: Vec4,     // swell span, chop span, aerial weight, flight roughness
    pub lattice: Vec4,   // roll and chop sample origins on the body
    pub bound: [Vec4; spectrum::GROUPS], // carrier amplitudes for second order group interactions
    pub curve: [Vec4; spectrum::CURVES], // curvature of the first two groups of spherical waves
    pub variance: Vec4,  // mean square slope carried by each wave band
    pub photons: Vec4,   // snapped light grid centre, side in texels, intensity
    pub beam: Vec4,      // refracted horizontal distance per metre of depth, span and sun cosine
    pub caps: Vec4,      // expected coverage, extended breaking weight, diagnostic mask, grid size
    pub spume: Vec4,     // crest source rate, settling speed, eye above mean, valid history
    pub horizon: Vec4,   // horizontal heading to the star, elevation tangent, resolved share
    pub orbital: [Vec4; spectrum::GEOMETRY],
    pub modes: [Vec4; spectrum::N],
    pub rings: [Vec4; impact::MAX],
    pub jets: [Vec4; impact::MAX],
    pub froth: [Vec4; impact::MAX],
    pub leads: [Vec4; super::ice::MAX], // XY, opening radius, orientation
    pub rocking: [Vec4; super::ice::MAX], // radial, oriented dipole XY, short radial
    pub views: [Vec4; 24], // eight distant tide charts, key and two tensor rows
    pub beach: [Vec4; 3], // pore wetting controls and recent high water relative to the tide
}

impl OceanFrame {
    fn empty() -> Self {
        Self {
            key: Vec4::ZERO, east: Vec4::ZERO, north: Vec4::ZERO, flow: Vec4::ZERO, wind: Vec4::ZERO, capillary: Vec4::ZERO,
            breaking: Vec4::ZERO, scale: Vec4::ZERO, optical: Vec4::ZERO, extinction: Vec4::ZERO, scatter: Vec4::ZERO,
            spans: Vec4::from_array(spectrum::SPANS), adjust: Vec4::new(0., 0., impact::SMALL, impact::LARGE),
            origin: Vec4::ZERO, coast_map: Vec4::ZERO, previous: Vec4::ZERO, memory: Vec4::ZERO, slab: Vec4::ZERO, drift: Vec4::ZERO, ice_origin: Vec4::ZERO, frost: Vec4::ZERO,
            up: Vec4::ZERO, lens: Vec4::ZERO, axis_x: Vec4::ZERO, axis_y: Vec4::ZERO,
            light: Vec4::ZERO, irradiance: Vec4::ZERO, tide: Vec4::ZERO, potential: [Vec4::ZERO; 2], currents: [Vec4::ZERO; 81],
            outer: Vec4::ZERO, lattice: Vec4::ZERO, bound: [Vec4::ZERO; spectrum::GROUPS], curve: [Vec4::ZERO; spectrum::CURVES],
            variance: Vec4::ZERO, photons: Vec4::ZERO, beam: Vec4::ZERO,
            caps: Vec4::ZERO, spume: Vec4::ZERO, horizon: Vec4::ZERO, orbital: [Vec4::ZERO; spectrum::GEOMETRY], modes: [Vec4::ZERO; spectrum::N], rings: [Vec4::ZERO; impact::MAX],
            jets: [Vec4::ZERO; impact::MAX], froth: [Vec4::ZERO; impact::MAX], leads: [Vec4::ZERO; super::ice::MAX],
            rocking: [Vec4::ZERO; super::ice::MAX], views: [Vec4::ZERO; 24], beach: [Vec4::ZERO; 3],
        }
    }
    fn buffer(&self) -> ShaderBuffer {
        ShaderBuffer::new(crate::stars::gpu_bytes(self), RenderAssetUsages::default())
    }
}

#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
pub(crate) struct Atlas {
    pub state: Handle<ShaderBuffer>,
    pub grid: Handle<Image>,
    pub scene: Handle<Image>,
    /// Any opaque object in the range of a reflected or transmitted ray.
    /// Cleared and consumed on the GPU in the same view, before water draws.
    pub nearby: Handle<ShaderBuffer>,
    pub facets: Handle<Image>,
    comparison: verify::Capture,
    coast: Handle<ShaderBuffer>,
    trail: Handle<Image>,
    previous: Option<(ObjectRef, Basis)>,
    evolve: bool,
    horizon: bool,
    light_side: u32,
    light_offset: Vec2,
    aerial: bool,
    diagnostic: u8,
    anchor: Option<(ObjectRef, Basis, Vec4)>,
    pub snapshot: bool,
    pub submerged: bool,
    pub spume: bool,
    suspension: f32,
    active: bool,
    layers: u32,
    side: u32,
}

// Pack two uncorrelated scalar lattices into a single trilinear read.
// Duplicate the last plane on every axis for clamp sampling. The detail
// lives in the body's metre frame and wraps exactly at the 16384 m origin.
// Large waves, currents, ice geometry and cloud shadows use their own fields.
fn facets() -> Image {
    const N: u32 = 128;
    let edge = N + 1;
    let mut data = Vec::with_capacity((edge * edge * edge * 2) as usize);
    for z in 0..edge {
        for y in 0..edge {
            for x in 0..edge {
                let mut h = (x % N).wrapping_mul(0x8da6b343) ^ (y % N).wrapping_mul(0xd8163841)
                    ^ (z % N).wrapping_mul(0xcb1ab31f);
                h = (h ^ (h >> 16)).wrapping_mul(0x7feb352d);
                h = (h ^ (h >> 15)).wrapping_mul(0x846ca68b);
                data.extend_from_slice(&((h ^ (h >> 16)) as u16).to_le_bytes());
            }
        }
    }
    Image::new(
        Extent3d { width: edge, height: edge, depth_or_array_layers: edge },
        TextureDimension::D3, data, TextureFormat::Rg8Unorm, RenderAssetUsages::RENDER_WORLD,
    )
}

impl Atlas {
    pub fn create(images: &mut Assets<Image>, buffers: &mut Assets<ShaderBuffer>) -> Self {
        let budget = crate::memory::gpu_budget_mb();
        let side = std::env::var("SE_OCEAN_GRID").ok().and_then(|s| s.parse::<u32>().ok())
            .filter(|n| matches!(n, 256 | 384 | 512 | 768 | 1024))
            .unwrap_or(if budget < 3072 { 256 } else { 512 });
        info!("ocean: wave grids {side}x{side}, GPU budget {budget} MiB");
        let mut grid = Image::new_uninit(
            Extent3d { width: side, height: side, depth_or_array_layers: SPUME_LAYER + 1 },
            TextureDimension::D2, FORMAT, RenderAssetUsages::RENDER_WORLD);
        grid.texture_descriptor.usage = TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING | TextureUsages::COPY_DST;
        let mut trail = Image::new_target_texture(side, side, FORMAT, None);
        trail.texture_descriptor.usage = TextureUsages::STORAGE_BINDING | TextureUsages::COPY_SRC;
        grid.texture_view_descriptor = Some(TextureViewDescriptor { dimension: Some(TextureViewDimension::D2Array), ..default() });
        // The shallow solver is CPU authoritative. Only upload its 96²
        // field when a coast is active. Convert to half in the compute pass.
        let coast = buffers.add(ShaderBuffer::new(vec![0u8; coast::SIDE * coast::SIDE * 32],
            RenderAssetUsages::default()));
        let width = side * 3;
        let scene = Image::new_target_texture(width, width / 2, FORMAT, None);
        let nearby = buffers.add(ShaderBuffer::new(vec![0u8; 4], RenderAssetUsages::RENDER_WORLD));
        Self { state: buffers.add(OceanFrame::empty().buffer()), grid: images.add(grid), side, nearby,
            facets: images.add(facets()), comparison: default(), scene: images.add(scene), coast, trail: images.add(trail), previous: None, evolve: false, horizon: false, light_side: 0, light_offset: Vec2::ZERO, aerial: false, anchor: None,
            diagnostic: if std::env::var("SE_OCEAN_MASK").as_deref() == Ok("1") { 2 }
                else { (std::env::var("SE_OCEAN_CAPS").as_deref() == Ok("1")) as u8 },
            snapshot: false, submerged: false, spume: false, suspension: 0., active: false, layers: 0 }
    }
    pub(super) fn clear(&mut self, buffers: &mut Assets<ShaderBuffer>, views: &[Vec4; 24]) {
        let visible = views[0].x > 0.;
        if self.active || visible {
            let mut empty = OceanFrame::empty();
            empty.views = *views;
            empty.caps.z = self.diagnostic as f32;
            crate::stars::write_in_place(buffers, &self.state, &empty);
            self.active = visible;
            self.snapshot = false;
            self.submerged = false;
            self.spume = false;
            self.suspension = 0.;
            self.layers = 0;
            self.aerial = false;
            self.anchor = None;
            self.previous = None;
            self.evolve = false;
        }
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn update(&mut self, b: &SystemBody, light: &BodyLighting, t: &Terrain,
        point: DVec3, height: f32, contact: Option<super::Sample>, display: f32, views: &[Vec4; 24], buffers: &mut Assets<ShaderBuffer>) {
        let Some(sea) = t.sea.as_deref() else { self.clear(buffers, views); return };
        let f = sea.basis;
        let material = sea.liquid;
        let mut u = OceanFrame::empty();
        u.views = *views;
        let dir = b.from_shape(point).normalize_or(f.up);
        let offset = f.project(b.from_shape(point) - f.origin).as_vec2();
        let detail = 1. - smooth(980., 3700., height.abs());
        u.key = Vec4::new(t.radius as f32, (t.proc.seed % 10_000) as f32 / 10000., detail, height);
        u.east = f.east.as_vec3().extend(sea.tide.level(dir) as f32);
        u.north = f.north.as_vec3().extend(sea.waves.hs);
        let tidal_slope = f.project(sea.tide.gradient(dir)) / f.radius;
        let resolved = tides::apparent(b.px_radius).max(1. - smooth(5_000., 65_000., height.abs()));
        u.tide = tidal_slope.as_vec2().extend(sea.tide.shelf() as f32).extend(resolved);
        u.potential = sea.tide.coefficients();
        u.potential[0].w = sea.banks().map_or(2., |bank| bank.land_min_m(dir));
        u.potential[1].w = sea.mesh_detail;
        u.beach = sea.exposure.uniform;
        u.flow = f.project(sea.current).as_vec2().extend(sea.wind.length() as f32).extend(sea.storm);
        let clock = ((sea.jd - se_core::time::J2000) * 86400.).rem_euclid(4096.) as f32;
        u.wind = f.project(sea.wind).as_vec2().normalize_or(Vec2::X).extend(clock).extend(sea.storm);
        let agitation = (sea.wind.length() as f32 * (material.air_kg_m3 / 1.225 *
            (1025. / material.density_kg_m3)).clamp(0., 20.).powf(0.32)).min(65.);
        // Centre the ring on the dispersive gravity / capillary crossover.
        // Constrain optically resolvable wavelengths and group speeds.
        let cap = (material.tension_n_m / material.density_kg_m3).max(1e-8);
        let k = (sea.gravity / cap).sqrt().clamp(85., 460.);
        let omega = (sea.gravity * k + cap * k.powi(3)).sqrt();
        let group = (sea.gravity + 3. * cap * k * k) / (2. * omega);
        u.capillary = Vec4::new(group.clamp(0.055, 0.7), 2. * material.at_depth(1.).kinematic_viscosity() * k * k,
            std::f32::consts::TAU / k, (sea.gravity / 9.81 * (1000. / material.density_kg_m3)).powf(0.23).clamp(0.4, 1.7));
        let mobile = (1. - material.ice).powi(2) / (1.0 + 200. * material.kinematic_viscosity()).sqrt();
        u.breaking = Vec4::new(sea.waves.compression, sea.waves.cutoff, agitation, mobile);
        u.scale = Vec4::new(sea.waves.peak, sea.waves.steepness, sea.gravity, sea.pulses.len() as f32);
        u.optical = Vec4::new(material.ior, material.ice, material.turbidity, material.water);
        u.extinction = (Vec3::from_array(material.absorption) + Vec3::from_array(material.scattering)).extend(material.vapor);
        u.scatter = Vec3::from_array(material.scattering).extend(material.salinity);
        u.adjust.x = offset.x;
        u.adjust.y = offset.y;
        let origin = b.from_shape(point);
        u.origin = Vec4::new(origin.x.rem_euclid(16_384.) as f32, origin.y.rem_euclid(16_384.) as f32,
            origin.z.rem_euclid(16_384.) as f32, sea.liquid.depth_m);
        // A dome port has a finite area. The upper and lower parts of
        // the same view can lie in different media when crossing a wave.
        if let Some(surface) = contact && height.abs() < 0.29 {
            let cover = if sea.fractures.open(dir * b.radius_m) { 0. } else { material.ice };
            let aperture = 0.126 * (1. - smooth(0.66, 0.95, cover))
                * smooth(0.005, 0.13, surface.column_m as f32);
            let normal = (b.orient * surface.normal).as_vec3();
            u.lens = normal.extend(aperture);
        }
        self.submerged = display > 0.01 && contact.is_some() && height < 2.1 * u.lens.w + 0.007;
        self.snapshot = display > 0.01 && ((0.0..275.0).contains(&height)
            || self.submerged && height > -32.);
        let up = (b.orient * f.up).as_vec3();
        let illumination = |v: Vec3| {
            let c = v.dot(up);
            smooth(-0.11, 0.04, c) * (0.105 + c.max(0.).sqrt() * 0.895)
        };
        let main = light.sun_intensity * illumination(light.sun_dir);
        let mut lux = light.sun_color * main;
        for s in light.extra.iter().take(light.n_extra) { lux += s.color * illumination(s.dir); }
        u.up = up.extend(display);
        u.axis_x = (b.orient * f.east).as_vec3().extend(self.snapshot as u8 as f32);
        u.axis_y = (b.orient * f.north).as_vec3().extend(self.submerged as u8 as f32);
        u.light = light.sun_dir.extend(main);
        u.irradiance = (lux * (1. - sea.storm * 0.55)).extend(material.air_kg_m3);
        let shore = sea.coast.texels();
        if !shore.is_empty() && let Some(mut buffer) = buffers.get_mut(&self.coast)
            && let Some(data) = buffer.cast_slice_mut::<u8>()
        {
            let (surface, motion) = data.split_at_mut(data.len() / 2);
            surface.copy_from_slice(bytemuck::cast_slice(shore));
            sea.coast.write_motion(motion);
            u.coast_map = sea.coast.transform();
        }
        (u.leads, u.rocking) = sea.fractures.pack(&f);
        // Every pressure pass uses >0 for the presence of a local field.
        // Only the compute loop casts to u32 for the actual packet count.
        // Keep rendering the resonant tail with zero packets until it dies.
        if u.scale.w == 0. && u.leads[0].z > 0. && u.rocking.iter().any(|v| v.abs().max_element() > 0.00001) {
            u.scale.w = 0.5;
        }
        self.evolve = display > 0.001 && height.abs() < 760. && (material.ice < 0.995 || u.leads[0].z > 0.);
        if self.evolve {
            u.currents = currents::foam(sea);
            let dt = sea.dt;
            u.memory = Vec4::new(dt.clamp(0., 0.18), sea.foam_seconds(), TRAIL_SPAN, 0.);
            if let Some((body, old)) = self.previous && body == b.obj && (0.0..=0.4).contains(&dt)
                && old.origin.distance_squared(f.origin) < (TRAIL_SPAN as f64 * 0.9).powi(2)
                && old.up.dot(f.up) > 0.999 {
                u.previous = reprojection(old, f);
                u.memory.w = 1.;
            }
            self.previous = Some((b.obj, f));
        } else { self.previous = None; }
        // Airborne spray carries a different velocity and residence time
        // from the bubble field. Let a squall's trail settle after wind
        // subsides. A teleport, time jump or change of body invalidates it.
        let old = self.spume && u.memory.w > 0.5;
        self.suspension = if old { (self.suspension - u.memory.x).max(0.) } else { 0. };
        if self.evolve && (-1.0..92.).contains(&height) && self.diagnostic == 0 {
            let p = spume::resolve(material, sea.gravity, u.flow.z, u.north.w);
            let wet = contact.as_ref().map_or(0., |s| smooth(0.14, 2.5, s.column_m as f32));
            let rate = p.source * wet * (1. - smooth(58., 92., height));
            if rate > 0.00025 { self.suspension = 6.; }
            let altitude = (origin.length() - f.radius) as f32 - u.east.w;
            u.spume = Vec4::new(rate, p.settling.max(0.12), altitude, old as u8 as f32);
        } else { self.suspension = 0.; }
        self.spume = self.suspension > 0.;
        if !self.spume { u.spume = Vec4::ZERO; }
        // The light map can only be seen from the top of a liquid or over
        // a shelf. Skip it for deep ocean flight, night, full ice and orbit.
        let dot = up.dot(light.sun_dir);
        // Distant and unresolved waves already use statistical masking.
        // Resolve the nearby geometric horizon only for grazing direct light.
        let weight = smooth(0.002, 0.028, dot) * (1. - smooth(0.34, 0.61, dot))
            * (1. - smooth(145., 440., height.abs())) * smooth(0.01, 0.12, main);
        self.horizon = self.evolve && weight > 0.0001 && (sea.waves.hs > 0.012 || !sea.pulses.is_empty());
        if self.horizon {
            let dir = Vec2::new(u.axis_x.truncate().dot(light.sun_dir), u.axis_y.truncate().dot(light.sun_dir));
            u.horizon = dir.normalize_or(Vec2::X).extend(dot / dir.length().max(0.1)).extend(weight);
        }
        let depth = if self.evolve && height > -54. && height < 125. && dot > 0.015 && main > 0.001 {
            t.ground_height(dir).map_or(f32::INFINITY, |bed| u.east.w - bed as f32)
        } else { f32::INFINITY };
        let receiver = if self.submerged { 1. - smooth(27., 54., -height) } else {
            (1. - smooth(22., 46., depth)) * (1. - smooth(45., 125., height))
        };
        let gain = receiver * smooth(0.015, 0.26, dot) * (1. - material.ice) * (1. - material.vapor);
        self.light_side = 0;
        if self.evolve && gain > 0.001 && dot > 0.015 && main > 0.001 && height > -54. {
            self.light_side = self.side.min(LIGHT_SIDE);
            let pitch = LIGHT_SPAN / self.light_side as f32;
            self.light_offset = lattice(u.previous, self.light_offset, pitch);
            u.photons = self.light_offset.extend(self.light_side as f32).extend(gain);
            // Divide the horizontal refracted component by its vertical
            // component. Use this flat surface as the bundle's reference ray.
            let k = (material.ior.powi(2) + dot * dot - 1.).max(0.01).sqrt();
            let v = Vec2::new(light.sun_dir.dot(u.axis_x.xyz()), light.sun_dir.dot(u.axis_y.xyz()));
            u.beam = (v / k).extend(LIGHT_SPAN).extend(dot);
        } else { self.light_offset = Vec2::ZERO; }
        let cover = sea.ice_cover();
        let thick = cover.thickness();
        u.slab = Vec4::new(cover.freeboard(), thick, thick - cover.freeboard(), cover.submerged_fraction);
        u.drift = sea.drift.rem_euclid(DVec3::splat(16_384.)).as_vec3().extend(sea.precipitation);
        // The closest grains are millimetres across. Wrap in double
        // precision before narrowing. All their cell pitches divide 16 m.
        let undercooling = 1. - material.temperature_k / material.freeze_k.max(1.);
        u.frost = (origin - sea.drift).rem_euclid(DVec3::splat(16.)).as_vec3()
            .extend(smooth(0.0005, 0.037, undercooling));
        u.ice_origin = (f.origin - sea.drift).rem_euclid(DVec3::splat(16_384.)).as_vec3().extend(f.radius.recip() as f32);
        u.bound = sea.waves.bound;
        u.orbital = sea.waves.orbital;
        u.modes = sea.waves.train;
        // Preserve the slope variance filtered out of the specular normal
        // as its wavelength falls below a pixel or leaves a cascade.
        u.variance = sea.waves.variance;
        let airborne = smooth(2., 22., height) * (1. - smooth(6350., 16000., height));
        let local = smooth(9., 190., height) * (1. - smooth(12_000., 70_000., height));
        u.outer = Vec4::new(WIDE_SPAN, CHOP_SPAN, 0., local);
        // A camera at the surface can still see breaking crests beyond
        // the short geometry window. Compute their field in the same
        // dispatch as the wide aerial normal, even at eye height.
        let spill = smooth(0., 0.001, sea.waves.area)
            * smooth(-0.5, 0.1, height) * (1. - smooth(6100., 14500., height));
        self.aerial = (airborne > 0.0001 || spill > 0.0001) && display > 0.001 && material.ice < 0.995;
        u.caps = Vec4::new(sea.waves.area, 0., self.diagnostic as f32, self.side as f32);
        if self.aerial {
            u.outer.z = airborne;
            u.caps.y = spill;
            u.curve = sea.waves.curve;
            if let Some((id, old, grid)) = self.anchor
                && id == b.obj && old.origin.distance_squared(f.origin) < 2500f64.powi(2) && old.up.dot(f.up) > 0.998 {
                let previous = reprojection(old, f);
                let roll = lattice(previous, grid.xy(), WIDE_SPAN / self.side as f32);
                let chop = lattice(previous, grid.zw(), CHOP_SPAN / self.side as f32);
                u.lattice = Vec4::new(roll.x, roll.y, chop.x, chop.y);
            }
            self.anchor = Some((b.obj, f, u.lattice));
        } else { self.anchor = None; }
        for (i, p) in sea.pulses.iter().enumerate() {
            (u.rings[i], u.jets[i], u.froth[i]) = p.pack(&f);
        }
        self.comparison.sample(t, sea, detail);
        crate::stars::write_in_place(buffers, &self.state, &u);
        self.active = true;
        self.layers = if detail <= 0. || display < 0.001 { 0 } else if material.ice > 0.001 { ICE_LAYER + 2 }
            else if !sea.pulses.is_empty() { WAKE_LAYER + 1 }
            else if !shore.is_empty() { 7 } else { 4 };
    }
}

#[derive(Resource)]
struct Integrate {
    layout: BindGroupLayoutDescriptor, integrate: CachedComputePipelineId, outer: CachedComputePipelineId,
    history: BindGroupLayoutDescriptor, transfer: CachedComputePipelineId, horizon: CachedComputePipelineId, linear: Sampler,
    spindrift: CachedComputePipelineId,
    illumination: BindGroupLayoutDescriptor, photons: Buffer,
    refract: CachedComputePipelineId, resolve: CachedComputePipelineId,
    compare: Option<verify::Pass>,
}

pub(super) fn install(app: &mut App) {
    app.add_plugins(ExtractResourcePlugin::<Atlas>::default());
    let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
    render.add_systems(RenderStartup, init).add_systems(Render, integrate.in_set(RenderSystems::PrepareBindGroups));
}

fn init(mut commands: Commands, assets: Res<AssetServer>, cache: Res<PipelineCache>, device: Res<RenderDevice>) {
    let layout = BindGroupLayoutDescriptor::new("ocean spectrum", &BindGroupLayoutEntries::sequential(ShaderStages::COMPUTE, (
        storage_buffer_read_only_sized(false, Some(OceanFrame::min_size())),
        texture_storage_2d_array(FORMAT, StorageTextureAccess::WriteOnly),
        storage_buffer_read_only_sized(false, None),
    )));
    let id = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("ocean spectrum".into()),
        layout: vec![layout.clone()], shader: assets.load("shaders/ocean_field.wesl"),
        entry_point: Some("integrate".into()), ..default()
    });
    let outer = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("ocean aerial".into()),
        layout: vec![layout.clone()], shader: assets.load("shaders/ocean_field.wesl"),
        entry_point: Some("outer_field".into()), ..default()
    });
    let history = BindGroupLayoutDescriptor::new("ocean drift", &BindGroupLayoutEntries::sequential(ShaderStages::COMPUTE, (
        storage_buffer_read_only_sized(false, Some(OceanFrame::min_size())),
        texture_2d_array(TextureSampleType::Float { filterable: true }),
        sampler(SamplerBindingType::Filtering),
        texture_storage_2d(FORMAT, StorageTextureAccess::WriteOnly),
    )));
    let transfer = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("ocean drift".into()),
        layout: vec![history.clone()], shader: assets.load("shaders/ocean_history.wesl"),
        entry_point: Some("advect".into()), ..default()
    });
    let spindrift = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("ocean spindrift".into()),
        layout: vec![history.clone()], shader: assets.load("shaders/ocean_history.wesl"),
        entry_point: Some("spindrift".into()), ..default()
    });
    let horizon = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("ocean horizon".into()),
        layout: vec![history.clone()], shader: assets.load("shaders/ocean_history.wesl"),
        entry_point: Some("horizon".into()), ..default()
    });
    let linear = device.create_sampler(&SamplerDescriptor {
        min_filter: FilterMode::Linear, mag_filter: FilterMode::Linear, ..default()
    });
    let illumination = BindGroupLayoutDescriptor::new("ocean light", &BindGroupLayoutEntries::sequential(ShaderStages::COMPUTE, (
        storage_buffer_read_only_sized(false, Some(OceanFrame::min_size())),
        texture_2d_array(TextureSampleType::Float { filterable: true }),
        sampler(SamplerBindingType::Filtering),
        texture_storage_2d(FORMAT, StorageTextureAccess::WriteOnly),
        storage_buffer_sized(false, None),
    )));
    let photons = device.create_buffer(&BufferDescriptor {
        label: Some("ocean flux"), size: 16 * (LIGHT_SIDE * LIGHT_SIDE) as u64,
        usage: BufferUsages::STORAGE, mapped_at_creation: false,
    });
    let light = |entry: &'static str| cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some(entry.into()), layout: vec![illumination.clone()],
        shader: assets.load("shaders/ocean_photons.wesl"), entry_point: Some(entry.into()), ..default()
    });
    let refract = light("refract_light");
    let resolve = light("resolve_light");
    commands.insert_resource(Integrate { layout, integrate: id, outer, history, transfer, horizon, spindrift, linear,
        illumination, photons, refract, resolve, compare: verify::Pass::create(&device, &assets, &cache) });
}

fn integrate(
    atlas: Option<Res<Atlas>>, pipe: Res<Integrate>, cache: Res<PipelineCache>,
    images: Res<RenderAssets<GpuImage>>, buffers: Res<RenderAssets<GpuShaderBuffer>>,
    device: Res<RenderDevice>, queue: Res<RenderQueue>,
    diagnostics: Option<Res<bevy::render::diagnostic::DiagnosticsRecorder>>,
) {
    use bevy::render::diagnostic::RecordDiagnostics;
    let diagnostics = diagnostics.as_deref();
    let Some(a) = atlas.filter(|a| a.layers != 0 || a.aerial) else { return };
    let (Some(pipeline), Some(tex), Some(state)) = (cache.get_compute_pipeline(pipe.integrate), images.get(&a.grid), buffers.get(&a.state)) else { return };
    let Some(coast) = buffers.get(&a.coast) else { return };
    let layout = cache.get_bind_group_layout(&pipe.layout);
    let group = device.create_bind_group("ocean spectrum", &layout,
        &BindGroupEntries::sequential((state.buffer.as_entire_binding(), &tex.texture_view, coast.buffer.as_entire_binding())));
    let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor { label: Some("ocean spectrum") });
    let total = diagnostics.time_span(&mut encoder, "ocean_compute");
    let field = diagnostics.time_span(&mut encoder, "field");
    {
        let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor::default());
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        if a.layers > 0 { pass.dispatch_workgroups(a.side / 8, a.side / 8, a.layers); }
        if a.aerial && let Some(roll) = cache.get_compute_pipeline(pipe.outer) {
            pass.set_pipeline(roll);
            pass.dispatch_workgroups(a.side / 8, a.side / 8, 1);
        }
    }
    field.end(&mut encoder);
    if a.evolve && let Some(program) = cache.get_compute_pipeline(pipe.transfer)
        && let Some(trail) = images.get(&a.trail)
    {
        let drift = diagnostics.time_span(&mut encoder, "foam");
        let layout = cache.get_bind_group_layout(&pipe.history);
        let group = device.create_bind_group("ocean drift", &layout, &BindGroupEntries::sequential((
            state.buffer.as_entire_binding(), &tex.texture_view, &pipe.linear, &trail.texture_view,
        )));
        {
            let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor::default());
            pass.set_pipeline(program);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(a.side / 8, a.side / 8, 1);
        }
        // Reuse one scratch target for these atlas operations. Each copy
        // stays on the GPU in this submission, before terrain is drawn.
        encoder.copy_texture_to_texture(
            TexelCopyTextureInfo { texture: &trail.texture, mip_level: 0, origin: Origin3d::ZERO, aspect: TextureAspect::All },
            TexelCopyTextureInfo { texture: &tex.texture, mip_level: 0, origin: Origin3d { x: 0, y: 0, z: TRAIL_LAYER }, aspect: TextureAspect::All },
            Extent3d { width: a.side, height: a.side, depth_or_array_layers: 1 },
        );
        drift.end(&mut encoder);
        for (active, program, layer, label) in [
            (a.horizon, pipe.horizon, HORIZON_LAYER, "shadows"),
            (a.spume, pipe.spindrift, SPUME_LAYER, "spindrift"),
        ] {
            if !active { continue; }
            let Some(shader) = cache.get_compute_pipeline(program) else { continue };
            let span = diagnostics.time_span(&mut encoder, label);
            {
                let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor::default());
                pass.set_pipeline(shader);
                pass.set_bind_group(0, &group, &[]);
                pass.dispatch_workgroups(a.side / 8, a.side / 8, 1);
            }
            encoder.copy_texture_to_texture(
                TexelCopyTextureInfo { texture: &trail.texture, mip_level: 0, origin: Origin3d::ZERO, aspect: TextureAspect::All },
                TexelCopyTextureInfo { texture: &tex.texture, mip_level: 0, origin: Origin3d { x: 0, y: 0, z: layer }, aspect: TextureAspect::All },
                Extent3d { width: a.side, height: a.side, depth_or_array_layers: 1 },
            );
            span.end(&mut encoder);
        }
    }
    if a.light_side > 0 && let Some(trace) = cache.get_compute_pipeline(pipe.refract)
        && let Some(resolve) = cache.get_compute_pipeline(pipe.resolve)
        && let Some(temp) = images.get(&a.trail)
    {
        // Reuse the foam scratch image only after its copy. Bin four
        // depth slices, then read and zero them atomically in the resolve.
        let photons = diagnostics.time_span(&mut encoder, "caustics");
        let layout = cache.get_bind_group_layout(&pipe.illumination);
        let group = device.create_bind_group("ocean light", &layout, &BindGroupEntries::sequential((
            state.buffer.as_entire_binding(), &tex.texture_view, &pipe.linear, &temp.texture_view,
            pipe.photons.as_entire_binding(),
        )));
        let side = a.light_side;
        {
            let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor::default());
            pass.set_pipeline(trace);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(side / 4, side / 4, 1);
            pass.set_pipeline(resolve);
            pass.dispatch_workgroups(side / 8, side / 8, 1);
        }
        encoder.copy_texture_to_texture(
            TexelCopyTextureInfo { texture: &temp.texture, mip_level: 0, origin: Origin3d::ZERO, aspect: TextureAspect::All },
            TexelCopyTextureInfo { texture: &tex.texture, mip_level: 0, origin: Origin3d { x: 0, y: 0, z: LIGHT_LAYER }, aspect: TextureAspect::All },
            Extent3d { width: side, height: side, depth_or_array_layers: 1 },
        );
        photons.end(&mut encoder);
    }
    total.end(&mut encoder);
    let verification = if a.layers > 0 {
        verify::record(&mut encoder, &a.comparison, &pipe, &device, &queue, &cache, state, tex)
    } else { None };
    queue.submit([encoder.finish()]);
    if let Some(pending) = verification { pending.receive(); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shader_text::{assert_same_record, shader, source};

    #[test]
    fn foam_follows_the_body_across_the_pole_and_origin_shifts() {
        for r in [100_000.0, 6_378_000., 70_000_000.] {
            let old = Basis::new(DVec3::new(12., r, 2.));
            for offset in [DVec3::new(-13., 0., 1.), DVec3::new(7., 0., 8.), DVec3::new(-12., 0., -2.)] {
                let f = Basis::new(old.origin + offset);
                let a = reprojection(old, f);
                for p in [Vec2::ZERO, Vec2::new(70., -33.), Vec2::new(-91., 86.)] {
                    let actual = a.xy() + Vec2::new(a.z * p.x - a.w * p.y, a.w * p.x + a.z * p.y);
                    let expected = old.project(f.origin - old.origin + f.lift(p)).as_vec2();
                    assert!(actual.distance(expected) < 0.0001);
                }
            }
        }
    }

    #[test]
    fn light_lattice_stays_locked_while_the_camera_moves() {
        let pitch = LIGHT_SPAN / LIGHT_SIDE as f32;
        let mut offset = Vec2::ZERO;
        let mut eye = Vec2::ZERO;
        for i in 0..1024 {
            let motion = Vec2::new(0.032, 0.012) * ((i as f32 * 0.071).sin() + 0.5);
            eye += motion;
            offset = lattice(motion.extend(1.).extend(0.), offset, pitch);
            assert!(offset.abs().max_element() <= 0.5 * pitch);
            let grid = (eye + offset) / pitch;
            assert!((grid - grid.round()).abs().max_element() < 0.001);
        }
    }

    #[test]
    fn waves_and_disturbances_share_the_shader_layout() {
        assert_same_record(&source("ocean/gpu.rs"), "OceanFrame",
            &shader("ocean_common.wesl"), "OceanFrame",
            &[("spectrum::N", spectrum::N), ("impact::MAX", impact::MAX),
              ("super::ice::MAX", crate::ocean::ice::MAX),
              ("spectrum::GROUPS", spectrum::GROUPS), ("spectrum::CURVES", spectrum::CURVES), ("spectrum::GEOMETRY", spectrum::GEOMETRY)], &[]);
        assert!(shader("ocean_common.wesl").contains(&format!("const SPUME_LAYER: i32 = {SPUME_LAYER};")));
        let field = shader("ocean_field.wesl");
        let planet = shader("planet.wesl");
        assert!(planet.contains(&format!("const FIRST_RIPPLE: u32 = {}u;", spectrum::GEOMETRY)));
        assert!(planet.contains(&format!("const RIPPLE_COUNT: u32 = {}u;", spectrum::N - spectrum::GEOMETRY)));
        assert!(field.contains(&format!("const LONG: u32 = {}u;", spectrum::LONG)));
        assert!(field.contains(&format!("const SHORT: u32 = {}u;", spectrum::PER_BAND)));
        assert!(shader("ocean_common.wesl").contains(&format!("const WAKE_TRACK: i32 = {WAKE_TRACK};")));
        assert!(shader("ocean_common.wesl").contains(&format!("const CAP_LAYER: i32 = {CAP_LAYER};")));
    }
}
