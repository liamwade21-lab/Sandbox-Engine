//! Planet surfaces: a cube-sphere quadtree per body, textured with SpaceEngine's
//! tiled cube maps (colour, water mask, night lights, clouds) and displaced by
//! its 16-bit bump tiles.
//!
//! Each quadtree node is its own entity with a mesh built on a worker thread in
//! double precision relative to the node centre (so f32 vertices keep millimetre
//! precision anywhere on the planet) and a material referencing the deepest
//! available texture tile; nodes deeper than the data reuse an ancestor tile via
//! a UV sub-rectangle.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use bevy::asset::RenderAssetUsages;
// A fixed fast hasher for the per-node maps, looked up thousands of times a frame. Nothing relies
// on their order (std's was random per run).
use bevy::platform::collections::{HashMap as NodeMap, HashSet};
use bevy::image::{ImageSampler, ImageSamplerDescriptor, ImageAddressMode, ImageFilterMode};
use bevy::math::{DQuat, DVec3};
use bevy::mesh::{Indices, MeshVertexAttribute, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey};
use bevy::ecs::entity_disabling::Disabled;
use bevy::ecs::query::Allow;
use bevy::prelude::*;
use bevy::reflect::TypePath;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
    TextureDimension, TextureFormat, encase,
};
use bevy::render::storage::ShaderBuffer;
use bevy::shader::ShaderRef;
use bevy::tasks::{AsyncComputeTaskPool, Task, futures::check_ready};
use se_core::catalog::{BodyRecord, ObjectRef};
use se_core::planet_tiles::{CubeFace, SurfaceParams, TileKey, TileLayer};
use se_core::proc_surface::ProcSurface;
use se_core::upos::UPos;
use se_core::vfs::Vfs;

use crate::atmosphere::{AtmosphereGpu, AtmosphereParamsUniform};
use crate::camera::FlyCamera;
use crate::data::SeData;
mod bindings;
mod gradients;
mod lava;
pub(crate) mod snow;
mod setback;
mod order;
pub(crate) mod pits;
mod water_grid;
use crate::surface_tex::{BiomeUniform, SOIL_WRAP_M, SurfaceTextures};
use crate::system::{BodyLighting, MAX_LIGHTS, SystemBody, SystemMember};
use crate::universe::{MeterScale, ScaleAnchor, UOrientation, UPosition, UniverseSet};

/// The star's light on planetary surfaces, in the atmosphere tables' units (unit irradiance):
/// SE's `hdrPlanetSurfaceBright` (main-def.cfg).
pub const ATM_SUN_SCALE: f32 = 5.0;
/// The star's light the atmospheres scatter (sky, haze), times each atmosphere's `Bright`: SE's
/// `hdrAtmoScatterBright` (main-def.cfg).
pub const ATM_SCATTER_SCALE: f32 = 1.0;

/// Grid resolution of a node patch (vertices per side).
pub(crate) const GRID: usize = 33;
/// Deepest geometric subdivision.
pub(crate) const MAX_GEOM_LEVEL: u8 = 20;
/// Split when the camera is closer than this many node edge lengths.
const SPLIT_DISTANCE: f64 = 2.2;
const MAX_IN_FLIGHT: usize = 24;
/// Generated height grids kept per planet before unused ones are dropped (145^2 floats, 84 KB each).
const GEN_TILES_MAX: usize = 1500;
/// A grid with no node of its own is kept this long after it last served a request.
const GEN_TILE_KEEP_FRAMES: u64 = 600;

/// The fixed part of a patch's material. What a relight changes is in the node's [`PatchLight`];
/// the shader reads those components (marked "the slot's") from there.
#[derive(Clone, Copy, Debug, Default, ShaderType)]
pub struct PlanetUniform {
    /// xyz: planet centre in node-local (body-frame, meters) coordinates; w: radius (m).
    pub planet: Vec4,
    /// Texture sub-rectangles: xy offset, z size, w enabled (1/0).
    pub rect_color: Vec4,
    pub rect_lights: Vec4,
    pub rect_water: Vec4,
    pub rect_clouds: Vec4,
    /// rgb fallback albedo; w ambient (the slot's).
    pub base_color: Vec4,
    /// x glow brightness (self-emission included; the slot's), y water specular, z cloud opacity,
    /// w water roughness.
    pub params: Vec4,
    /// rgb SE's WaterSurfColor ([`Terrain::water_color`] x ModulateColor, linear); w: 1 = body has
    /// water.
    pub ocean_sea: Vec4,
    /// Refractive index, phase offset, signed thermal sensitivity and roughness at unresolved distances.
    pub liquid: Vec4,
    /// SE's WaterFogColor ([`Terrain::water_fog`]): the water's absorption, rgb and opacity, per km.
    pub water_fog: Vec4,
    /// x: atmosphere enabled (the slot's), y: sun irradiance scale for the tables, z: the scattered
    /// light's scale relative to y ([`scatter_rel`]), w: the surface's `DayAmbient`.
    pub atm_flags: Vec4,
    /// Procedural palette (lowland, midland, highland, polar), linear rgb.
    pub proc_pal0: Vec4,
    pub proc_pal1: Vec4,
    pub proc_pal2: Vec4,
    pub proc_pal3: Vec4,
    /// x: surface kind id, y: relief (m), z: surface climate (K), w: has life.
    pub proc_params: Vec4,
    /// x: radius (m), y: seed (fraction), z: procedural colour enabled, w: SE's volatiles class
    /// (4 Oceanic, 5 Superoceanic: 3D water at every distance, see [`water_reach_m`]).
    pub proc_params2: Vec4,
    pub atm: AtmosphereParamsUniform,
    /// Own rings: x inner, y outer radius (planet radii), z opacity, w 0 none / 0.5 untextured / 1 textured.
    pub ring: Vec4,
    /// xyz: ring plane normal (render orientation); w: SE's rings winter strength, `RingsWinter` x
    /// the rings' mean radius over the planet's (FUN_1404ae4a0), 0 without rings or the key.
    pub ring_normal: Vec4,
    /// Node position on its cube face for metre-scale soil textures: xy the node corner
    /// (m, modulo `SOIL_WRAP_M`), z the node edge length (m); w the split distance in node edges,
    /// for the geomorph (0: none; the slot's).
    pub soil_tile: Vec4,
    /// xyz: the node's +u axis on its cube face at its centre (body frame), for the waves;
    /// w: 1 on the water surface material (`water_fragment`, both sides), 0 on the ground.
    pub water: Vec4,
    /// [`Terrain::surf_modulate`].
    pub modulate: Vec4,
    /// [`Terrain::surf_hapke`].
    pub hapke: Vec4,
    /// SE's thermal emission: x the base temperature (thousand K; SE's surfTemperature), y the lava
    /// level, z the sun heating at the subsolar point (thousand K ^ 4), w 1 for a giant.
    pub thermal: Vec4,
    /// x 1 / (pi (R* / d)^2), the star's surface radiance per its irradiance here; y the star's
    /// temperature (K); z SE's ThermalEmissionShift (thousand K); w the self-emission scale
    /// ([`SelfEmission::scale`]; the slot's).
    pub thermal2: Vec4,
    /// SE's GlowColor: rgb the catalog's tint of the glow map, w its mode (1 "Night": off where
    /// light reaches the ground, 0 "Permanent").
    pub glow: Vec4,
    /// x lava source (1 mapped, 2 original terrain material), y gravity in m/s².
    pub lava: Vec4,
    /// SE's ice glint (planet.glsl AICE): x SpecBrightIce, y RoughnessIce, z 1 when the colour map's
    /// alpha is the ice mask (`DiffMapAlpha "Ice"`), else 0 (no glint); w SE's WaterSurfColor.a, the
    /// water display level ([`WaterDisplay`]; the slot's).
    pub ice: Vec4,
    /// A generated planet's civilization (settlement.wesl): x level (0 none), y culture seed
    /// (fraction), z its lights' brightness, w its liking for the coast; its lights' colour; its
    /// towns' colour by day.
    pub civ: Vec4,
    pub civ_light: Vec4,
    pub civ_urban: Vec4,
    /// The city layout's frame (city.wesl): xy the node corner's 4,096 m tile of face metres (the
    /// tile `soil_tile.xy` is the offset into), z the cube face, w diagnostic lava mask.
    pub city_tile: IVec4,
    /// x, y true metres per face metre along the face's u and v at the node's centre; z the
    /// culture's grid turn (0 aligned, 1 any angle); w 1 under `SE_CITY_TEST` (towns on all suitable
    /// land).
    pub city_frame: Vec4,
    /// x the ground's lowest point (m above the radius), y its height range (m): `Terrain::ground_range_m`.
    /// z marks domes, w marks a lava setback in the otherwise unused lights texture.
    pub city_land: Vec4,
    /// Throw's draw maps of a collision on this body (`throw::SurfaceDraw`, `GroundMaps::uniform`): x 1 while they are
    /// bound (2 on a giant: its heat only, no displacement), y, z their size (texels), w what makes their glow the
    /// star's surface radiance (`throw::GroundMaps::uniform`); all 0 on every other body, whose
    /// ground then never reads them (`surface_state`, `surface_look` are 1x1 stand-ins).
    pub surface: Vec4,
    /// The turn from the body frame to the surface tile's frame, as rows.
    pub surface_turn: [Vec4; 3],
    /// The node's record in the material's light page (`PlanetMaterial::light_page`).
    pub slot: u32,
}

/// The lighting of a node's patches (ground, sea surface, cloud layers): what a relight changes,
/// kept per node in its body's light pages, which the shaders read at the patch's `slot`. Rewriting
/// every patch's material instead made Bevy rebuild them all in one frame, a 50 ms hitch each time
/// the sun moved (every ~13 s on fast-orbiting worlds).
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct PatchLight {
    /// xyz: unit direction to the star (render frame); w: intensity.
    pub sun_dir: Vec4,
    /// rgb star colour.
    pub sun_color: Vec4,
    /// Each light's eclipse casters (`EclipseLight` in eclipse.wesl, from [`crate::eclipse::EclipseCasters`]).
    pub eclipse: [crate::eclipse::EclipseLight; MAX_LIGHTS],
    /// The further lights ([`BodyLighting::ground_lights`]): xyz direction, w 1 when used.
    pub light_dir: [Vec4; MAX_LIGHTS - 1],
    /// Their rgb light, intensity included. Only stars have daylight in w.
    pub light_color: [Vec4; MAX_LIGHTS - 1],
    /// SE's GlowColorAtmo ([`glow_color_atmo`]), rgb in the units of `light_color`; 0 without a
    /// glowing atmosphere.
    pub glow_atmo: Vec4,
    /// The relit components of [`PlanetUniform`]: x `base_color.w`, y `params.x`, z `thermal2.w`,
    /// w `ice.w`.
    pub levels: Vec4,
    /// x `atm_flags.x`, y `soil_tile.w`.
    pub flags: Vec4,
    /// The glow of a body whose surface temperature a simulation gives (`SystemBody::temperature_k`, a thrown planet):
    /// `throw::heat_record` (x the temperature now, K; yzw the knee that caps it). All 0 for every other body, which glows
    /// as SE's own (`planet.wesl` `thermal_emission`). Written in place each frame it changes, never into a material.
    pub heat: Vec4,
}

/// Records per light page.
const LIGHT_PAGE_SLOTS: u32 = 64;

/// A body's [`PatchLight`]s, one slot per built node, in fixed-size storage buffers. A buffer is never
/// resized (a new size re-creates it and rebuilds every material bound to it); more nodes take new
/// pages. Small pages keep the upload of a frame's few changed records small (Bevy writes a
/// changed buffer whole).
#[derive(Default)]
struct LightPages {
    pages: Vec<LightPage>,
    free: BTreeSet<u32>,
}

struct LightPage {
    buffer: Handle<ShaderBuffer>,
    lights: Vec<PatchLight>,
    dirty: bool,
}

impl LightPages {
    /// A free slot: the lowest, so the nodes built in one frame share pages.
    fn alloc(&mut self, buffers: &mut Assets<ShaderBuffer>) -> u32 {
        if let Some(s) = self.free.pop_first() {
            return s;
        }
        let base = self.pages.len() as u32 * LIGHT_PAGE_SLOTS;
        let lights = vec![PatchLight::default(); LIGHT_PAGE_SLOTS as usize];
        self.pages.push(LightPage { buffer: buffers.add(light_buffer(&lights)), lights, dirty: false });
        self.free.extend(base + 1..base + LIGHT_PAGE_SLOTS);
        base
    }

    fn release(&mut self, slot: u32) {
        self.free.insert(slot);
    }

    /// The page holding `slot`, and the slot's index in it (`PlanetUniform::slot`).
    fn page(&self, slot: u32) -> (Handle<ShaderBuffer>, u32) {
        (self.pages[(slot / LIGHT_PAGE_SLOTS) as usize].buffer.clone(), slot % LIGHT_PAGE_SLOTS)
    }

    fn set(&mut self, slot: u32, light: PatchLight) {
        let page = &mut self.pages[(slot / LIGHT_PAGE_SLOTS) as usize];
        let l = &mut page.lights[(slot % LIGHT_PAGE_SLOTS) as usize];
        if *l != light {
            *l = light;
            page.dirty = true;
        }
    }

    /// Sends the changed pages (same size: Bevy writes them into their buffers in place).
    fn upload(&mut self, buffers: &mut Assets<ShaderBuffer>) {
        for page in self.pages.iter_mut().filter(|p| p.dirty) {
            page.dirty = false;
            if let Some(mut b) = buffers.get_mut(&page.buffer) {
                *b = light_buffer(&page.lights);
            }
        }
    }
}

/// A light page's storage buffer (render world only: the page keeps its own copy).
pub(crate) fn light_buffer(lights: &[PatchLight]) -> ShaderBuffer {
    let mut bytes = encase::StorageBuffer::new(Vec::<u8>::new());
    bytes.write(lights).expect("light page");
    ShaderBuffer::new(bytes.into_inner(), RenderAssetUsages::RENDER_WORLD)
}

/// SE's water filter (main-def.cfg ObjectFilters `ShowWater`, key `ToggleWater`): seas and lakes fade
/// out and in (planet.glsl's WaterSurfColor.a "water on/off animation" scales the water mask), here
/// over SE's OverlayFadeOut / OverlayFadeIn seconds.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct WaterDisplay {
    pub show: bool,
    /// The shown share, 0..1, following `show`.
    pub level: f32,
    pub fade_in_s: f32,
    pub fade_out_s: f32,
}

impl Default for WaterDisplay {
    fn default() -> Self {
        Self { show: true, level: 1.0, fade_in_s: 0.2, fade_out_s: 0.35 }
    }
}

impl WaterDisplay {
    /// Moves `level` towards `show` over `dt` seconds.
    pub fn step(&mut self, dt: f32) {
        self.level = if self.show {
            (self.level + dt / self.fade_in_s.max(1e-3)).min(1.0)
        } else {
            (self.level - dt / self.fade_out_s.max(1e-3)).max(0.0)
        };
    }
}

fn animate_water_display(time: Res<Time>, mut water: ResMut<WaterDisplay>) {
    let target = if water.show { 1.0 } else { 0.0 };
    if water.level != target {
        water.step(time.delta_secs());
    }
}

/// SE's self-emission settings (main-def.cfg `EnableSelfEmission`, `SelfEmissionBright`; key
/// `ToggleSelfEmission`, GUI "Self-emission" / "Self-emission brightness"): city lights, lava and
/// thermal glow of planets (FUN_1404acdd0 drops the EMIS/THERM paths when off; FUN_1404bb110 scales
/// GlowColor and SurfParams4.w by the brightness).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct SelfEmission {
    pub enabled: bool,
    pub bright: f32,
}

impl Default for SelfEmission {
    fn default() -> Self {
        Self { enabled: true, bright: 1.0 }
    }
}

impl SelfEmission {
    /// The factor on glow maps and thermal emission.
    pub fn scale(&self) -> f32 {
        if self.enabled { self.bright.max(0.0) } else { 0.0 }
    }
}

fn load_surface_settings(mut commands: Commands, cfg: Res<crate::config::EngineConfig>) {
    let text = std::fs::read_to_string(cfg.se_path.join("config/main-def.cfg")).unwrap_or_default();
    let def = se_core::sc::parse(&text);
    let d = SelfEmission::default();
    commands.insert_resource(SelfEmission {
        enabled: def.find_deep("EnableSelfEmission").and_then(|i| i.bool()).unwrap_or(d.enabled),
        bright: def.find_deep("SelfEmissionBright").and_then(|i| i.f64()).map_or(d.bright, |v| v as f32),
    });
    let w = WaterDisplay::default();
    let show = def.find_deep("ShowWater").and_then(|i| i.bool()).unwrap_or(w.show);
    let f = |k: &str, d: f32| def.find_deep(k).and_then(|i| i.f64()).map_or(d, |v| v as f32);
    commands.insert_resource(WaterDisplay {
        show,
        level: if show { 1.0 } else { 0.0 },
        fade_in_s: f("OverlayFadeIn", w.fade_in_s),
        fade_out_s: f("OverlayFadeOut", w.fade_out_s),
    });
}

/// SE's `ThermalEmissionShift` (main-def.cfg 0), in thousand K.
const THERMAL_EMISSION_SHIFT: f32 = 0.0;

/// SE's thermal emission inputs (planet.glsl THERM with the tg_*_glow temperature maps): the body's
/// temperature as SE's surfTemperature (giants glow all over at it, `tg_gasgiant_glow`; rocky worlds
/// only where lava covers them, `tg_terra_glow` / `tg_selena_glow`), and the sun's heating
/// `0.010673289 L / d^2` (L in solar luminosities, d in AU) at the subsolar point.
pub(crate) fn thermal_uniform(terrain: &Terrain, light: &crate::system::BodyLighting) -> Vec4 {
    // SE's bulk class decides the generator: Neptune, Jupiter and Chthonia use the gas giant glow.
    let giant = terrain.proc.kind.is_giant() || terrain.surf_gen.classes.bulk >= se_core::surface_gen::bulk::NEPTUNE;
    let lava = terrain.lava.level();
    let t = terrain.proc.temperature_k as f32 / 1000.0;
    Vec4::new(t, lava, 0.010_673_289 * light.heat, if giant { 1.0 } else { 0.0 })
}

/// Bodies casting shadows on a lit body from its main star, kept on the CPU for the sky's sun-disc mask
/// (system.rs); the surface and clouds take eclipse.rs's casters of every light.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct EclipseUniform {
    /// xyz: occluder centre relative to the lit body (universe orientation, lit-body radii);
    /// w: occluder radius in lit-body radii, negative when it has an atmosphere.
    pub occ: [Vec4; 4],
    /// x: star angular radius (rad), y: occluder count.
    pub info: Vec4,
}

/// Whether the casters moved enough to be worth re-uploading the materials.
fn casters_differ(a: &[crate::eclipse::EclipseLight], b: &[crate::eclipse::EclipseLight]) -> bool {
    a.iter().zip(b).any(|(a, b)| {
        a.info.y != b.info.y
            || (a.info.x - b.info.x).abs() > a.info.x * 1e-3
            || a.casters.iter().zip(&b.casters).any(|(c, d)| (*c - *d).abs().max_element() > 2e-4)
    })
}

impl EclipseUniform {
    /// CPU version of `eclipse_light`: starlight reaching `p` (lit-body radii) from direction `l`.
    pub fn light_at(&self, p: DVec3, l: DVec3) -> Vec3 {
        let mut light = Vec3::ONE;
        let rs = (self.info.x as f64).max(1e-7);
        for o in self.occ.iter().take(self.info.y as usize) {
            let v = o.truncate().as_dvec3() - p;
            let dist = v.length();
            let r = (o.w as f64).abs();
            if dist <= r || v.dot(l) <= 0.0 {
                continue;
            }
            let ro = (r / dist).min(1.0).asin();
            let dir = v / dist;
            let sep = dir.cross(l).length().atan2(dir.dot(l));
            let f = disc_overlap(rs, ro, sep) as f32;
            let residual = if o.w < 0.0 { Vec3::new(0.1, 0.03, 0.006) } else { Vec3::ZERO };
            light *= Vec3::ONE - f * (Vec3::ONE - residual);
        }
        light
    }
}

/// Fraction of a disc of angular radius `rs` covered by one of radius `ro` at separation `d`.
pub(crate) fn disc_overlap(rs: f64, ro: f64, d: f64) -> f64 {
    if d >= rs + ro {
        return 0.0;
    }
    if d <= (ro - rs).abs() {
        return if ro >= rs { 1.0 } else { (ro * ro) / (rs * rs) };
    }
    let a1 = rs * rs * ((d * d + rs * rs - ro * ro) / (2.0 * d * rs)).clamp(-1.0, 1.0).acos();
    let a2 = ro * ro * ((d * d + ro * ro - rs * rs) / (2.0 * d * ro)).clamp(-1.0, 1.0).acos();
    let k = ((-d + rs + ro) * (d + rs - ro) * (d - rs + ro) * (d + rs + ro)).max(0.0).sqrt();
    ((a1 + a2 - 0.5 * k) / (std::f64::consts::PI * rs * rs)).clamp(0.0, 1.0)
}

/// Finds the bodies whose shadow (umbra or penumbra) can reach each resolved
/// terrain body, largest apparent size first. None with SE's eclipses switch off (Ctrl+L).
/// Only bodies over half a pixel get any: the others are visited only to clear what they had
/// (`held`, the bodies whose eclipse is not the default; a Terrain starts with the default).
fn update_eclipses(
    switches: Res<crate::switches::RenderSwitches>,
    bodies: Query<(Entity, &SystemBody)>,
    lights: Query<&BodyLighting>,
    mut set: ParamSet<(Query<&Terrain>, Query<&mut Terrain>)>,
    mut held: Local<HashSet<Entity>>,
) {
    let mut occluders: Vec<(Entity, ObjectRef, UPos, f64)> = Vec::new();
    let mut visit: Vec<Entity> = Vec::new();
    for (entity, b) in &bodies {
        if !b.star && !b.gone && b.radius_m > 1000.0 {
            occluders.push((entity, b.obj, b.pos, b.radius_m));
        }
        if b.px_radius > 0.5 {
            visit.push(entity);
        }
    }
    visit.extend(held.iter().copied().filter(|e| !bodies.get(*e).is_ok_and(|(_, b)| b.px_radius > 0.5)));
    let mut changed: Vec<(Entity, EclipseUniform)> = Vec::new();
    let terrains = set.p0();
    for entity in visit {
        // Gone, or its terrain is: nothing to clear.
        let Ok(terrain) = terrains.get(entity) else {
            held.remove(&entity);
            continue;
        };
        let (Ok((_, body)), Ok(light)) = (bodies.get(entity), lights.get(entity)) else { continue };
        let mut e = EclipseUniform::default();
        let star_dist = light.star_pos.delta_m(body.pos).length();
        // (A ground that draws nothing, a thrown planet holding none, takes no eclipse.)
        if switches.eclipses && body.px_radius > 0.5 && !terrain.suspended && light.star_radius_m > 0.0 && star_dist > 0.0 {
            let a_s = (light.star_radius_m / star_dist).min(1.0).asin();
            let mut found: Vec<(f64, Vec4)> = Vec::new();
            for &(occ, obj, pos, r_o) in &occluders {
                if obj == body.obj {
                    continue;
                }
                // Lit body relative to the occluder, and the occluder's anti-star axis.
                let w = body.pos.delta_m(pos);
                let to_star = light.star_pos.delta_m(pos).normalize_or(DVec3::Y);
                let t = -w.dot(to_star);
                if t <= 0.0 {
                    continue;
                }
                let perp = (w + to_star * t).length();
                if perp > body.radius_m + r_o + t * a_s {
                    continue;
                }
                let rel = -w / body.radius_m;
                let r = (r_o / body.radius_m) as f32;
                let atm = terrains.get(occ).is_ok_and(|t| t.atmosphere.is_some());
                found.push((r_o / w.length(), rel.as_vec3().extend(if atm { -r } else { r })));
            }
            found.sort_by(|a, b| b.0.total_cmp(&a.0));
            for (i, (_, o)) in found.iter().take(4).enumerate() {
                e.occ[i] = *o;
            }
            e.info = Vec4::new(a_s as f32, found.len().min(4) as f32, 0.0, 0.0);
        }
        if e != terrain.eclipse {
            debug!("eclipse on {:?}: {:?}", body.obj, e);
            changed.push((entity, e));
        }
        if e == EclipseUniform::default() {
            held.remove(&entity);
        } else {
            held.insert(entity);
        }
    }
    let mut terrains = set.p1();
    for (entity, e) in changed {
        if let Ok(mut terrain) = terrains.get_mut(entity) {
            terrain.eclipse = e;
        }
    }
}

/// Unit direction of a vertex in the body frame (for latitude and noise).
pub const ATTRIBUTE_BODY_DIR: MeshVertexAttribute =
    MeshVertexAttribute::new("BodyDir", 0x5E57_0011, bevy::render::render_resource::VertexFormat::Float32x3);

/// Height of a vertex above the reference radius (sea level), meters.
pub const ATTRIBUTE_HEIGHT: MeshVertexAttribute =
    MeshVertexAttribute::new("TerrainHeight", 0x5E57_0010, bevy::render::render_resource::VertexFormat::Float32);

/// Geomorphing: xyz the offset from the vertex to where the parent node's surface has it (m,
/// node frame), w the parent's height minus the vertex's. A fresh node starts on its parent's
/// shape and morphs into its own as the camera nears it, so detail grows in instead of popping.
pub const ATTRIBUTE_MORPH: MeshVertexAttribute =
    MeshVertexAttribute::new("TerrainMorph", 0x5E57_0012, bevy::render::render_resource::VertexFormat::Float32x4);

/// Texels per edge of a node's normal map: shading detail at twice the mesh's resolution.
const NORMAL_RES: usize = 4 * (GRID - 1) + 1;
/// Height of the first fractal detail octave over its size (`detail_height`).
const DETAIL_AMPLITUDE: f64 = 0.02;
/// Smallest relief the terrain generator adds (m), at every level. SE's generator has fixed octave
/// counts that stop at hundreds of metres; below that its ground is smooth and the soils' normal
/// maps carry the relief. Metre-scale fractal relief would also tilt flat sand into the slopes of
/// SE's gravel and blocks soils (soils are matched by slope).
const FINEST_FEATURE_M: f64 = 20.0;
/// Height scale of the normal map's alpha, `0.5 + 0.5 tanh(h / SHORE_CODE_M)`: fine near sea level
/// (centimetres), coarse beyond a few tens of metres. Same constant in `planet.wesl`.
const SHORE_CODE_M: f64 = 8.0;

/// Share the immutable bindings between the material and its render world
/// clones. The sea has a separate record for its own uniform.
#[derive(AsBindGroup, Debug, Clone)]
pub struct PatchBindings {
    pub u: PlanetUniform,
    pub(crate) biomes: Arc<bindings::Biomes>,
    pub(super) uniform: std::sync::OnceLock<bindings::PatchUniform>,
    #[texture(1)]
    #[sampler(2)]
    pub color: Handle<Image>,
    #[texture(3)]
    #[sampler(4)]
    pub lights: Handle<Image>,
    #[texture(5)]
    #[sampler(6)]
    pub water: Handle<Image>,
    #[texture(7)]
    #[sampler(8)]
    pub clouds: Handle<Image>,
    #[texture(9, dimension = "3d")]
    #[sampler(10)]
    pub inscatter: Handle<Image>,
    #[texture(11)]
    pub transmittance: Handle<Image>,
    #[texture(12)]
    pub irradiance: Handle<Image>,
    /// The body's ring texture (for ring shadows), or a placeholder.
    #[texture(13)]
    #[sampler(14)]
    pub ring: Handle<Image>,
    #[texture(16, dimension = "2d_array")]
    #[sampler(17)]
    pub samples: Handle<Image>,
    #[texture(18, dimension = "2d_array")]
    #[sampler(19)]
    pub soils: Handle<Image>,
    /// The node's normal map (body-frame normals, `NORMAL_RES` texels a side).
    #[texture(20)]
    #[sampler(21)]
    pub normals: Handle<Image>,
    /// The soils' normal and roughness/height/AO maps (sampled with the soils' sampler).
    #[texture(22, dimension = "2d_array")]
    pub soil_norm: Handle<Image>,
    #[texture(23, dimension = "2d_array")]
    pub soil_rhao: Handle<Image>,
    /// The sample layers' relief (normal, roughness, height), sampled with the samples' sampler.
    #[texture(24, dimension = "2d_array")]
    pub sample_relief: Handle<Image>,
    /// Airless worlds use the height generator's cellular noise. Terra variants may
    /// use the same slot for the gradient table. Both use textureLoad.
    #[texture(25, dimension = "3d", sample_type = "float", filterable = false)]
    pub noise: Handle<Image>,
    /// The light page holding the node's [`PatchLight`] (at `u.slot`).
    #[storage(26, read_only)]
    pub light_page: Handle<ShaderBuffer>,
    /// The volumetric clouds' cover map and shadow record, for their shadows on the ground of the
    /// body they draw (volumetric_clouds.rs `CloudShadowAssets`).
    #[texture(27, dimension = "cube")]
    #[sampler(28)]
    pub cloud_cover: Handle<Image>,
    #[storage(29, read_only)]
    pub cloud_shadow: Handle<ShaderBuffer>,
    #[texture(30)]
    #[sampler(31)]
    pub cloud_map: Handle<Image>,
    /// The body's weather cube shaping that cover, and the weather's cloud pattern (read with the
    /// cover's sampler).
    #[texture(32, dimension = "cube")]
    pub cloud_weather: Handle<Image>,
    #[texture(33, dimension = "cube")]
    pub cloud_pattern: Handle<Image>,
    /// A ship's shadow maps (volumetric_clouds.rs `SHIP_SHADE_IMAGE`, the same texture for every node from
    /// start-up), read with the shadow map's sampler (31) only while a ship casts (`ShipShade::live`).
    #[texture(34)]
    pub ship_shade: Handle<Image>,
    /// Throw's draw maps (`throw::GroundMaps`, read with `textureLoad` only while `u.surface.x` is set): the
    /// displacement and glow, and the look's three layers. On every other body [`DefaultTextures`]' black stand-ins,
    /// so the layout stays the same. Both pipelines are warmed before a collision can switch them.
    #[texture(35)]
    pub surface_state: Handle<Image>,
    #[texture(36, dimension = "2d_array")]
    pub surface_look: Handle<Image>,
    #[storage(38, read_only)]
    pub sea_state: Handle<ShaderBuffer>,
    /// Pits punched in the ground ([`pits::PIT_BUFFER`], the same for every node).
    #[storage(43, read_only)]
    pub pits: Handle<ShaderBuffer>,
    #[texture(39, dimension = "2d_array")]
    pub sea_grid: Handle<Image>,
    #[texture(40)]
    pub sea_scene: Handle<Image>,
    #[texture(41, dimension = "3d")]
    pub sea_facets: Handle<Image>,
    #[storage(42, read_only)]
    pub sea_nearby: Handle<ShaderBuffer>,
}

#[derive(Asset, TypePath, Debug, Clone, Deref)]
pub struct PlanetMaterial {
    #[deref]
    pub patch: Arc<PatchBindings>,
    /// The noises the node's pipeline works out at its vertices ([`VertexNoise`]; not a binding):
    /// [`vertex_noise`]'s choice once that variant's pipelines are built, until then `None`, which
    /// draws the same ground with every pixel working them out ([`NodeNoise`]).
    pub variant: VertexNoise,
}

/// Pipeline key: the water surface is drawn from both sides with its own entry points; ground nodes
/// fine enough for it carry the colour generator's kilometre-scale noises at their vertices.
/// Standard ground omits the collision, lava and gas giant code from both stages.
#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub struct PlanetMaterialKey {
    water: bool,
    standard: bool,
    noise: VertexNoise,
}

impl From<&PlanetMaterial> for PlanetMaterialKey {
    fn from(m: &PlanetMaterial) -> Self {
        let water = m.u.water.w > 0.5;
        Self { water, standard: m.biomes.standard_ground(&m.u), noise: if water { VertexNoise::None } else { m.variant } }
    }
}

/// Use the per-pixel shader until the driver finishes building the desired
/// vertex noise variant. A slow first compile can otherwise leave a hole
/// for several seconds after landing. See [`upgrade_node_noise`].
#[derive(Component)]
pub(crate) struct NodeNoise {
    want: VertexNoise,
    pub(crate) used: VertexNoise,
    pub(crate) sea: bool,
    ground: Handle<PlanetMaterial>,
    /// The node's sea surface material, if it has one (it takes the draw maps with the ground).
    water: Option<Handle<PlanetMaterial>>,
    /// The `throw::GroundMaps::id` its materials are bound to (0: the stand-ins).
    surface: u64,
    /// How far the mesh bounds are padded for a collision's dent (m, node units; `pad_dented_bounds`).
    pad: f32,
}

/// Limit the number of material upgrades per frame. Otherwise a landing
/// temporarily doubles the number of live bind groups.
const NOISE_UPGRADES_PER_FRAME: usize = 128;

/// Switches the ground nodes waiting for their [`VertexNoise`] variant to it once its pipelines are
/// built (a material change only then, never every frame), [`NOISE_UPGRADES_PER_FRAME`] at a time.
fn upgrade_node_noise(
    pipes: Res<crate::pipeline_watch::GroundPipelines>,
    mut seen: Local<(u32, bool)>,
    mut nodes: Query<&mut NodeNoise, Allow<Disabled>>,
    mut materials: ResMut<Assets<PlanetMaterial>>,
) {
    let rev = pipes.revision();
    if rev == seen.0 && !seen.1 {
        return;
    }
    seen.0 = rev;
    seen.1 = false;
    let mut budget = NOISE_UPGRADES_PER_FRAME;
    for mut n in &mut nodes {
        if n.used != n.want && pipes.usable(n.want) == n.want {
            if budget == 0 {
                // (More next frame.)
                seen.1 = true;
                break;
            }
            budget -= 1;
            let want = n.want;
            if let Some(mut m) = materials.get_mut(&n.ground) {
                m.variant = want;
            }
            n.used = want;
        }
    }
}

/// Switching the collision maps on a node replaces the ground and any
/// water material. Limit the peak as for [`NOISE_UPGRADES_PER_FRAME`].
const SURFACE_REBINDS_PER_FRAME: usize = 64;

/// Binds a collision's draw maps (`throw::SurfaceDraw`) on its target's built nodes when the collision's entry comes,
/// and the stand-ins back when it goes: a material change only then, never per frame, [`SURFACE_REBINDS_PER_FRAME`]
/// nodes at a time. Nodes built meanwhile take the maps when built (`update_terrain`).
fn apply_surface_draw(
    draw: Res<crate::throw::SurfaceDraw>,
    defaults: Option<Res<DefaultTextures>>,
    mut seen: Local<(u64, bool)>,
    bodies: Query<(Entity, &SystemBody, &Terrain)>,
    mut nodes: Query<(&mut NodeNoise, &BodyAttached), Allow<Disabled>>,
    mut materials: ResMut<Assets<PlanetMaterial>>,
) {
    if draw.revision() == seen.0 && !seen.1 {
        return;
    }
    let Some(defaults) = defaults else { return };
    seen.0 = draw.revision();
    seen.1 = false;
    let owners: Vec<(Entity, Option<&crate::throw::GroundMaps>, bool)> = bodies.iter().map(|(e, b, t)| (e, draw.ground(b.obj), t.giant())).collect();
    let mut budget = SURFACE_REBINDS_PER_FRAME;
    for (mut n, attached) in &mut nodes {
        let Some(&(_, maps, giant)) = owners.iter().find(|o| o.0 == attached.body) else { continue };
        if n.surface == maps.map_or(0, |g| g.id) {
            continue;
        }
        if budget == 0 {
            // (More next frame.)
            seen.1 = true;
            break;
        }
        budget -= 1;
        let (state, look) = maps.map_or_else(|| (defaults.black.clone(), defaults.black_array.clone()), |g| (g.state.clone(), g.look.clone()));
        let (flags, turn) = maps.map_or((Vec4::ZERO, [Vec4::ZERO; 3]), |g| g.uniform(giant));
        // New maps change two fields of the uniform too. Replace the shared
        // snapshot so old render frames retain their own matching buffer.
        for h in std::iter::once(&n.ground).chain(n.water.as_ref()) {
            if let Some(mut m) = materials.get_mut(h) {
                let patch = Arc::new(PatchBindings {
                    u: PlanetUniform { surface: flags, surface_turn: turn, ..m.u },
                    uniform: default(),
                    surface_state: state.clone(),
                    surface_look: look.clone(),
                    ..(*m.patch).clone()
                });
                m.patch = patch;
            }
        }
        n.surface = maps.map_or(0, |g| g.id);
    }
}

/// A collision's dent moves its target's ground by up to kilometres along the radial up (planet.wesl's vertex stage),
/// but Bevy culls each node by the box of its undented mesh: near the view's edges (and in the shadows'
/// views) nodes whose dented ground shows were dropped and the sky showed through. So the boxes of a target's nodes are
/// padded by the largest dent its tile holds, up or down (the CPU copy's `GroundDent::reach_m`; until the first copy,
/// the tile's elevation range), with a tenth and 10 m to spare: grown when the dent outgrows them, put back when the
/// collision ends. Every other body's nodes are untouched, and with no collision this returns at once.
fn pad_dented_bounds(
    draw: Res<crate::throw::SurfaceDraw>,
    bodies: Query<(Entity, &SystemBody, &Terrain)>,
    mut nodes: Query<(&mut NodeNoise, &BodyAttached, Option<&mut bevy::camera::primitives::Aabb>), Allow<Disabled>>,
    mut padded: Local<bool>,
) {
    if draw.is_empty() && !*padded {
        return;
    }
    let wants: Vec<(Entity, f32)> = bodies
        .iter()
        .filter(|(_, _, t)| !t.giant())
        .filter_map(|(e, b, t)| {
            let g = draw.ground(b.obj)?;
            let reach = t.dent().map_or(f64::from(g.elevation_range_m), |d| d.reach_m());
            Some((e, (reach * 1.1 + 10.0) as f32))
        })
        .collect();
    *padded = false;
    for (mut n, attached, aabb) in &mut nodes {
        let want = wants.iter().find(|w| w.0 == attached.body).map_or(0.0, |w| w.1);
        // (Grown when outgrown, shrunk only when far too big: each change touches every node of the body.)
        let pad = if want == 0.0 || want > n.pad || want < n.pad * 0.5 { want } else { n.pad };
        *padded |= n.pad != 0.0 || pad != 0.0;
        let Some(mut aabb) = aabb.filter(|_| pad != n.pad) else { continue };
        // The edge walls share this box. The sea stays at sea level and
        // the independently animated lava vents already skip frustum culling.
        aabb.half_extents += bevy::math::Vec3A::splat(pad - n.pad);
        n.pad = pad;
    }
}

/// Which of SE's colour generator noises a ground node works out at its vertices for its pixels to
/// interpolate (`planet.wesl`), instead of every pixel working them out: most of the ground's cost
/// on procedural worlds, though they vary only over kilometres.
#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
pub enum VertexNoise {
    #[default]
    None,
    /// The airless worlds' (`selena_noise`, 43 noises a pixel).
    Selena,
    /// The terra worlds' planet-wide ones (`terra_noise`, 26 a pixel, 34 with plants).
    Terra,
    /// Same vertex work as Terra. Fine tiles reuse enough lattice corners to benefit from the texture.
    TerraFine,
    /// Those and the flatland climate distortion (`terra_climate_noise`, 28 more), whose ridges
    /// by SE's hillsFreq are finer: only the nodes nearest the camera.
    TerraClimate,
    /// Nodes too coarse for all of `terra_noise`: the vertices carry its warp and the octaves of its
    /// sums that fit (`planet.wesl` `vertex_octaves`), each pixel adds its own finer ones. Measured
    /// on the moon RS 8514-916-6-8246-147 5.1 the per-pixel noise on such nodes was about half the
    /// ground's GPU time from 13 to 350 km up (2026-11-04).
    TerraPartial,
}

impl VertexNoise {
    pub(crate) const ALL: [VertexNoise; 6] =
        [Self::None, Self::Selena, Self::Terra, Self::TerraClimate, Self::TerraPartial, Self::TerraFine];

    // Wide patches access unrelated corners. Select the arithmetic pipeline
    // once per tile instead of adding a branch to every octave in the shader.
    fn with_gradients(self, edge_m: f32, ready: bool) -> Self {
        if self == Self::Terra && ready && edge_m < 6000.0 { Self::TerraFine } else { self }
    }

    fn uses_gradients(self) -> bool {
        matches!(self, Self::TerraFine | Self::TerraClimate)
    }

    pub(crate) fn index(self) -> usize {
        Self::ALL.iter().position(|&v| v == self).unwrap_or(0)
    }

    /// The variant a planet.wesl pipeline was built for, from whether each define is set.
    pub(crate) fn from_defs(has: impl Fn(&str) -> bool) -> VertexNoise {
        let set = |v: VertexNoise| Self::ALL.iter().flat_map(|a| a.shader_defs()).all(|d| has(d) == v.shader_defs().contains(d));
        Self::ALL.into_iter().find(|&v| set(v)).unwrap_or(VertexNoise::None)
    }

    pub(crate) fn shader_defs(self) -> &'static [&'static str] {
        match self {
            VertexNoise::None => &[],
            VertexNoise::Selena => &["SELENA_AT_VERTICES"],
            VertexNoise::Terra => &["TERRA_AT_VERTICES"],
            VertexNoise::TerraFine => &["TERRA_AT_VERTICES", "TERRA_GRADIENTS"],
            VertexNoise::TerraClimate => &["TERRA_AT_VERTICES", "TERRA_CLIMATE_AT_VERTICES", "TERRA_GRADIENTS"],
            VertexNoise::TerraPartial => &["TERRA_AT_VERTICES", "TERRA_PARTIAL"],
        }
    }
}

/// [`VertexNoise`] for a ground node: a set of noises goes to the vertices only where the node's
/// cells (up to 1.5 times their mean size on the cube face) are at most 1/16 of the finest of their
/// features, which their warps can halve. The colour terms then differ from the per-pixel ones by
/// under 1/1000, a quarter of an 8-bit step (measured on RSN 0-7-460129-1254-197-12 4: under
/// 1/16384 with cells of 1/64, and the error grows with the cell's square), and every pixel there
/// keeps all their octaves, as the vertices do. Coarser nodes, and other worlds, keep them per
/// pixel. `textured`: the body has a colour map; `edge_m` the node's edge, `radius_m` the body's
/// (the material's `soil_tile.z`, `proc_params2.x`).
fn vertex_noise(b: &crate::surface_tex::BiomeUniform, textured: bool, edge_m: f32, radius_m: f32) -> VertexNoise {
    let c = &b.climate;
    // The biomes on and SE's own colour generators; not the procedural asteroids' own colour,
    // which reads none of these noises.
    if b.flags.x < 0.5 || c[4].w < 0.5 || (c[7].z > 1.5 && !textured) {
        return VertexNoise::None;
    }
    let lac = 2.218281828459_f64;
    let cell_m = edge_m as f64 / (GRID - 1) as f64 * 1.5;
    // Whether the node is fine enough for noises whose finest octave has frequency `freq` on the
    // unit sphere.
    let fits = |freq: f64| cell_m * 16.0 * freq <= radius_m as f64;
    if c[7].z > 0.5 {
        // Airless: the latitude's (6 octaves from 0.7), the variation's (8 from 0.378) and, on
        // cratered worlds, the young terrain's (8 from 1).
        let mut freq = (0.7 * lac.powi(5)).max(0.378 * lac.powi(7));
        if c[7].w > 0.05 {
            freq = freq.max(lac.powi(7));
        }
        return if fits(freq) { VertexNoise::Selena } else { VertexNoise::None };
    }
    // Terra: the latitude's, the albedo variation's (8 from 1) and with plants the humidity's (8
    // from 1.73); then the climate distortion's ridges (4 octaves from 100 pf) and its colour Fbm (4
    // from df), whose own warp (1.2 Fbm3D at 0.38 df) can shorten its features three times.
    let mut freq = (0.7 * lac.powi(5)).max(lac.powi(7));
    if b.flags.z > 0.5 {
        freq = freq.max(1.73 * lac.powi(7));
    }
    if !fits(freq) {
        // The warp (4 octaves from 0.07) whole at the vertices, the sums split.
        return if fits(0.07 * lac.powi(3)) { VertexNoise::TerraPartial } else { VertexNoise::None };
    }
    let pf = 0.0005 * c[7].x as f64 / (c[7].y as f64 * c[7].y as f64).max(1e-6);
    let df = c[5].y as f64 * 0.005;
    if fits((100.0 * pf).max(3.0 * df) * lac.powi(3)) { VertexNoise::TerraClimate } else { VertexNoise::Terra }
}

impl Material for PlanetMaterial {
    fn vertex_shader() -> ShaderRef {
        "shaders/planet.wesl".into()
    }
    fn fragment_shader() -> ShaderRef {
        "shaders/planet.wesl".into()
    }
    fn alpha_mode(&self) -> AlphaMode {
        // The sea surface lets the seabed (drawn by the ground pass) show through from above.
        if self.u.water.w > 0.5 { AlphaMode::Premultiplied } else { AlphaMode::Opaque }
    }
    fn depth_bias(&self) -> f32 {
        // The sea surface after the sky shells, as the clouds: from under water the sky shows through
        // it (water.glsl's alpha), and looking up the shell (sorted by the planet's centre, behind
        // the camera) would come after it and fail its depth.
        if self.u.water.w > 0.5 { 1.0e10 } else { 0.0 }
    }
    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        let water = key.bind_group_data.water;
        // Select both shader entry points from the same material key. A
        // warmup for each ground variant used to compile the whole ocean
        // fragment as well. The water pass never needs the soil vertex path.
        let standard = key.bind_group_data.standard.then_some("STANDARD_GROUND");
        let sea = water.then_some("SEA_SURFACE");
        for def in key.bind_group_data.noise.shader_defs().iter().copied().chain(standard).chain(sea) {
            descriptor.vertex.shader_defs.push(def.into());
            if let Some(f) = descriptor.fragment.as_mut() {
                f.shader_defs.push(def.into());
            }
        }
        if water {
            if let Some(f) = descriptor.fragment.as_mut() {
                f.shader_defs.push("OCEAN_RANGE".into());
            }
            descriptor.primitive.cull_mode = None;
            // Still hides what is drawn after it beyond it (far from the camera it is opaque).
            if let Some(ds) = descriptor.depth_stencil.as_mut() {
                ds.depth_write_enabled = Some(true);
            }
        }
        if let Some(f) = descriptor.fragment.as_mut() {
            f.entry_point = Some(if water { "water_fragment" } else { "fragment" }.into());
        }
        let vertex_layout = layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_NORMAL.at_shader_location(1),
            Mesh::ATTRIBUTE_UV_0.at_shader_location(2),
            ATTRIBUTE_HEIGHT.at_shader_location(3),
            ATTRIBUTE_BODY_DIR.at_shader_location(4),
            ATTRIBUTE_MORPH.at_shader_location(5),
        ])?;
        descriptor.vertex.buffers = vec![vertex_layout];
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct TerrainLayers {
    pub color: Option<TileLayer>,
    pub water: Option<TileLayer>,
    pub bump: Option<TileLayer>,
    pub lights: Option<TileLayer>,
    /// One per `Terrain::clouds` layer (`None` for a procedural or missing map).
    pub clouds: Vec<Option<TileLayer>>,
}

/// One of SE's cloud layers: each `Clouds` block of a body is its own shell (Titan has three haze
/// layers, Mars two textured ones and a procedural one).
#[derive(Debug, Clone)]
pub struct CloudLayer {
    pub map: Option<String>,
    /// `DiffMapAlpha None`: the map is the clouds' colour and the layer is opaque (Venus). Otherwise
    /// (SE's default "Transparent") the map is the clouds' opacity.
    pub opaque_map: bool,
    pub opacity: f32,
    /// Altitude above the reference radius, meters.
    pub height: f64,
    /// The clouds' albedo, SE's `ModulateColor` x `ModulateBright`.
    pub color: Vec3,
    /// x `DayAmbient`, y `SubsurfScatBright`, z `SubsurfScatPower`, w `Hapke`.
    pub look: Vec4,
    /// The relief of the cloud tops (m): SE's `BumpHeight` when the layer has a `BumpMap` (SE's
    /// Earth uses its cloud map), else 0.
    pub bump_m: f32,
    /// The layer turns about the pole by `FlipMap` (180 degrees) plus its `Velocity` drift
    /// (`rad_per_s`, signed by the body's sense of rotation) over the simulation time.
    pub flip: bool,
    pub rad_per_s: f64,
}

impl CloudLayer {
    fn from_block(c: &se_core::sc::Block, radius: f64, sense: f64) -> Self {
        let f = |k: &str, d: f64| c.f64(k).unwrap_or(d) as f32;
        let m = c.vec3("ModulateColor").unwrap_or([1.0; 3]);
        let k = c.f64("ModulateBright").unwrap_or(1.0);
        let height = c.f64("Height").unwrap_or(5.0) * 1000.0;
        let flip = c.bool("FlipMap").unwrap_or(false);
        Self {
            map: c.str("DiffMap").map(str::to_string),
            opaque_map: c.str("DiffMapAlpha").is_some_and(|a| a.eq_ignore_ascii_case("None")),
            opacity: f("Opacity", 1.0),
            height,
            color: Vec3::new((m[0] * k) as f32, (m[1] * k) as f32, (m[2] * k) as f32),
            // SE's catalog loader defaults (FUN_1405057e0): DayAmbient 0.07, no subsurface scattering.
            look: Vec4::new(f("DayAmbient", 0.07), f("SubsurfScatBright", 0.0), f("SubsurfScatPower", 0.0), f("Hapke", 0.0)),
            // A procedural layer's relief is its generated height map's (tg_clouds_height.glsl).
            bump_m: if c.str("BumpMap").is_some() || c.str("DiffMap").is_none() {
                (c.f64("BumpHeight").unwrap_or(0.0) * 1000.0) as f32
            } else {
                0.0
            },
            flip,
            rad_per_s: sense * c.f64("Velocity").unwrap_or(0.0) / 3.6 / (radius + height),
        }
    }

    /// One of SE's generated layers (procedural, the loader's defaults otherwise).
    fn generated(g: &se_core::climate::CloudGen, radius: f64, sense: f64) -> Self {
        let mut l = Self::from_block(&se_core::sc::Block::default(), radius, sense);
        l.height = g.height_km as f64 * 1000.0;
        l.bump_m = g.bump_km * 1000.0;
        l.rad_per_s = sense * g.velocity_kmh as f64 / 3.6 / (radius + l.height);
        l
    }

    /// SE's default layer (5 km up, no relief) on an Earth-sized body, for tests.
    #[cfg(test)]
    pub fn test_layer() -> Self {
        Self::from_block(&se_core::sc::Block::default(), 6.4e6, 1.0)
    }

    /// The layer's turn about the body's pole (rad) at simulation time `jd`.
    pub fn spin_at(&self, jd: f64) -> f64 {
        let drift = (self.rad_per_s * (jd - se_core::time::J2000) * 86_400.0).rem_euclid(std::f64::consts::TAU);
        drift + if self.flip { std::f64::consts::PI } else { 0.0 }
    }
}

enum NodeState {
    Loading(Task<NodeBuild>),
    /// The ground patch and one patch per drawn cloud layer.
    Ready(Entity, Vec<Entity>),
}

struct NodeSlot {
    state: NodeState,
    last_used: u64,
    /// Frame the node's entity was spawned. Spawns apply at the end of that frame, so
    /// the node is only drawable from the next one (else a tile-sized hole flashes
    /// between hiding the parent and showing the children).
    ready_frame: u64,
    /// The `Terrain::light_gen` its materials were last lit for.
    light_gen: u64,
    /// Its [`PatchLight`] in `Terrain::lights` (once built).
    light: u32,
}

#[derive(Component)]
pub struct Terrain {
    pub radius: f64,
    pub surface: SurfaceParams,
    /// The body's cloud layers, in catalog order.
    pub clouds: Vec<CloudLayer>,
    /// Layers without a map are procedural, with the body's (coverage, frequency, octaves, 0):
    /// SE keeps these keys on the body, so every layer shares them (the last block's win).
    /// `None` for giants, which draw their own look.
    pub cloud_proc: Option<Vec4>,
    /// The surface's `DayAmbient` (SE's loader default 0.07): ambient light on the day side.
    pub day_ambient: f32,
    /// The surface's tint, SE's `ModulateColor` x `ModulateBright` (on the colour map), and in w its
    /// `Hapke` (or `Lommel`): how far the shading goes from Lambert to SE's Hapke BRDF.
    pub surf_modulate: Vec4,
    /// SE's opposition surge (`HapkeParams`): `SpotBright`, 1 / `SpotWidth`, `SpotBrightCB`,
    /// 1 / `SpotWidthCB` (a width of 0: no spot).
    pub surf_hapke: Vec4,
    pub base_color: Vec3,
    pub has_ocean: bool,
    pub(crate) liquid: Option<se_core::liquid::Liquid>,
    pub(crate) solvents: se_core::liquid::Solvents,
    pub(crate) sea: Option<Box<crate::ocean::State>>,
    /// Procedural surface (used where real data is missing or too coarse).
    pub proc: ProcSurface,
    lava: lava::Source,
    pub(crate) gravity: f32,
    /// SE's generated surface parameters (classes, SurfStyle, climate, landforms).
    pub surf_gen: se_core::surface_gen::SurfaceGen,
    /// Water `SpecBrightWater` and `RoughnessWater` (catalog, else SE's class defaults).
    pub water_spec: (f32, f32),
    /// SE's water colour and absorption from the body's preset ([`SurfaceTextures::ocean_palette`]):
    /// `OceanPalette` `Deep` (linear) and `Absorption` (per km). SE reads no `colorSea` key.
    pub water_color: Vec3,
    pub water_fog: Vec4,
    /// Precomputed scattering tables, if the body has an atmosphere.
    pub atmosphere: Option<AtmosphereGpu>,
    /// The atmosphere's `Bright` and look (Opacity, Hue, Saturation, SkyLight), set with `atmosphere`.
    pub atm_bright: f32,
    pub atm_look: Vec4,
    /// The equilibrium and mean surface temperatures (K) SE's glowing atmosphere is drawn from
    /// ([`glow_color_atmo`]).
    pub glow_temps: (f32, f32),
    /// Biome texturing; `None` until chosen (and for bodies without a preset).
    pub(crate) biome: Option<BiomeUniform>,
    biome_chosen: bool,
    biome_binding: std::sync::Weak<bindings::Biomes>,
    layers: Option<Arc<TerrainLayers>>,
    /// Height grids of loaded nodes, for ground-height queries.
    node_heights: NodeMap<TileKey, Arc<Vec<f32>>>,
    /// Only tiles with loose snow. The walking and drawing code use the same samples.
    snow: NodeMap<TileKey, snow::Grid>,
    /// A small icy moon can use asteroid relief while retaining an icy crust.
    ice_rich: bool,
    /// H2O that condensed as solid ice, independently of the ocean mixture.
    water_ice_kg_m2: f32,
    /// The blocked street cells of each drawn patch near a lava pool.
    town_blocks: NodeMap<TileKey, setback::Blocks>,
    /// Lowest and highest ground of loaded nodes (m above the reference radius), for the LOD.
    node_hrange: NodeMap<TileKey, (f32, f32)>,
    /// Nodes drawn this frame (sorted): the ground the camera collides with.
    visible: Vec<TileKey>,
    /// Bumped whenever `visible` changes (the scatter's height pages follow it).
    pub(crate) visible_rev: u64,
    /// The body's lighting as every node's light record holds it (without the geomorph distance),
    /// for objects standing on the ground (`scatter.rs`).
    pub(crate) body_light: PatchLight,
    /// `body_light` was written this frame: an unresolved body's stays as it was. (An empty `visible` doesn't
    /// say so: under a gas giant's radius the list is empty and the record fresh.)
    pub(crate) body_light_fresh: bool,
    /// A built node's material uniform: its per-body fields (atmosphere, rings, glow, the cloud key)
    /// are the same for every node, for objects standing on the ground.
    pub(crate) body_uniform: Option<PlanetUniform>,
    /// Nodes with a patch (ground or cloud) shown: the only ones whose visibility can change next
    /// frame, so the thousands of cached ones are not touched every frame.
    drawn: Vec<TileKey>,
    /// The turned cloud layers' node lists and the clouds switch the visibility pass last ran for
    /// (with `visible`); `None` when it must run. With the same inputs it would change nothing.
    vis_inputs: Option<(Vec<Option<Vec<TileKey>>>, bool)>,
    /// The `light_gen` every node in `drawn` is lit for; `None` once `drawn` has changed.
    drawn_lit: Option<u64>,
    /// Radii of the highest and the lowest ground, for the horizon test.
    horizon_top: f64,
    horizon_floor: f64,
    nodes: NodeMap<TileKey, NodeSlot>,
    /// The nodes still being built (`NodeState::Loading`), in the order they were started: the
    /// only ones to poll.
    loading: Vec<TileKey>,
    /// Preserve the generator's original lock input for the height grids.
    pub tidal_lock: bool,
    /// A moon locked to its parent still sees a day and a night.
    pub stellar_lock: bool,
    /// The catalog's Life gives land plants (`scatter::land_plants`): the scatter's vegetation.
    pub land_plants: bool,
    /// The surface air pressure (atm) SE's generator works with (catalog or completed), 0 unknown:
    /// the generated flora's crowns.
    pub pressure_atm: f32,
    /// Its civilization's level (1-4) and culture seed (`BodyRecord::civilization`; a level 4
    /// civilization's colony: 3 and the home world's seed).
    pub civ: Option<(u8, u32)>,
    /// A colony without air: its towns stand under domes (`city.wesl` `ct_dome`).
    pub domes: bool,
    /// Its ground shows whole or not at all: none of it is drawn before its six root nodes are built
    /// ([`Terrain::ground_ready`]; a thrown planet, whose rock stands in until then).
    pub whole: bool,
    /// Draws and loads nothing, as when unresolved (a thrown planet holding no ground: `throw/thrown_planets.rs`, which
    /// frees its nodes with [`free_ground`] once it has not held ground for a while).
    pub suspended: bool,
    /// What a collision dug or piled up on this ground (`throw/surface/walk.rs`, set only while one has a CPU copy of
    /// it): added to every height this terrain answers, as the ground's vertices are moved by it (`planet.wesl`).
    dent: Option<Arc<dyn GroundDent>>,
    /// Counts the changes of `dent` (the sandbox remakes its ground field when it changes under him).
    dent_revision: u64,
    /// Pits punched in it (`pits.rs`), of every height it answers.
    pits: Option<pits::Pits>,
    /// Fine nodes were built here without flat shells (`FLAT_CLOUD_MAX_LEVEL`): they get theirs when
    /// wanted, and until then nothing need look for them.
    shells_missing: bool,
    /// Flat shells being made for nodes built without them.
    shell_jobs: Vec<(TileKey, Task<ShellBuild>)>,
    /// Drawn nodes still waiting for theirs (counts as loading, for the captures).
    shells_waiting: usize,
    /// The vegetation the light records last told the ground (`PatchLight::flags` z, w).
    last_veg: Vec2,
    last_street: f32,
    /// The glow the light records last told the ground (`PatchLight::heat`).
    last_heat: Vec4,
    /// SE's own height generator on the GPU (`terrain_gen`), for worlds with SE surface parameters
    /// and no height data: requested grids (job id, frame) and the grids read back (with the frame
    /// they last served a request).
    gen_jobs: NodeMap<TileKey, (u64, u64)>,
    gen_tiles: NodeMap<TileKey, (Arc<HeightTile>, u64)>,
    gen_failed: bool,
    frame: u64,
    last_sun: Vec4,
    last_ambient: f32,
    last_emission: SelfEmission,
    last_water: f32,
    /// `TerrainQuality::split_scale` the materials' geomorph distance (`soil_tile.w`) was last set from.
    last_split: f64,
    last_extra: [Vec4; MAX_LIGHTS - 1],
    last_extra_color: [Vec4; MAX_LIGHTS - 1],
    /// Current shadows from other bodies, and the value last sent to the materials.
    pub eclipse: EclipseUniform,
    /// The materials' casters ([`crate::eclipse::EclipseCasters`]) and the last uploaded ones.
    casters: [crate::eclipse::EclipseLight; MAX_LIGHTS],
    last_casters: [crate::eclipse::EclipseLight; MAX_LIGHTS],
    /// Bumped when the lighting changes: shown nodes take it at once, cached ones when shown again.
    light_gen: u64,
    /// The built nodes' lighting.
    lights: LightPages,
}

/// The light an atmosphere of `Bright` `atm_bright` scatters (haze, the sky seen in water) relative to
/// the light on the ground: SE multiplies its inscatter by `Bright` x `hdrAtmoScatterBright`, its
/// surfaces by `hdrPlanetSurfaceBright`.
pub fn scatter_rel(atm_bright: f32) -> f32 {
    atm_bright * ATM_SCATTER_SCALE / ATM_SUN_SCALE
}

/// SE's GlowColorAtmo (FUN_1404c4250, HDR photo mode), the light of a hot atmosphere that sky.glsl
/// and planet.glsl (THERM) scatter as if lit from the planet's centre. Its strength comes from the
/// equilibrium temperature `t_eq` (record +0x1248; none below 644.211 K):
/// `(T / 5572)^4 x emission / hdrAtmoScatterBright x 10^(8.36619 - 3880.12 / T - 1380540 / T^2
/// - 0.775597 ln T) x` the star surface gain at T (FUN_1404c4090, [`crate::system::star_surface_gain`]),
/// none under 0.001 and `(k - 0.001) / 0.002` up to 0.003; its colour from the PlanckFunction table
/// at the surface temperature `t_surf` (+0x1250). `emission` is the self-emission scale (renderer
/// +0xc80, 0 with self-emission off).
pub fn glow_color_atmo(t_eq: f64, t_surf: f64, emission: f32) -> Vec3 {
    if t_eq < 644.211 || emission <= 0.0 {
        return Vec3::ZERO;
    }
    let x = t_eq.min(1.0e5);
    let curve = 10f64.powf(8.366_19 - 3880.12 / x - 1_380_540.0 / (x * x) - 0.775_597 * x.ln());
    let mut k = (t_eq / 5572.0).powi(4) * emission as f64 / ATM_SCATTER_SCALE as f64
        * curve
        * crate::system::star_surface_gain(t_eq);
    if k < 0.001 {
        return Vec3::ZERO;
    }
    if k < 0.003 {
        k = (k - 0.001) / 0.002;
    }
    let c = crate::blackholes::planck_lookup(t_surf);
    Vec3::new((k * c[0]) as f32, (k * c[1]) as f32, (k * c[2]) as f32)
}

impl Terrain {
    pub(crate) fn lava_clock(&self, b: &SystemBody, draw: &crate::throw::SurfaceDraw) -> bool {
        if b.px_radius <= 4.0 || self.giant() { return false; }
        self.lava.active() || draw.ground(b.obj).is_some()
    }

    // Only build impact vents if the existing camera window contains hot
    // pixels. The shader still checks each vent against the live GPU mask.
    fn impact_lava(&self, b: &SystemBody, draw: &crate::throw::SurfaceDraw) -> bool {
        !self.giant() && draw.ground(b.obj).is_some() && self.dent().is_some_and(|d| d.molten_nearby())
    }

    /// Nodes whose tiles are still being built (the HD screenshot's and skybox export's "Wait
    /// loading completeness", `capture.rs`).
    pub fn loading_nodes(&self) -> usize {
        self.loading.len() + self.shell_jobs.len() + self.shells_waiting
    }

    /// The terrain's resident nodes and kept generated grids (perf.rs).
    pub fn resident(&self) -> (usize, usize) {
        (self.nodes.len(), self.gen_tiles.len())
    }

    /// Whether its six root nodes draw at its next update (`update_terrain`): from then on its ground always draws (a node
    /// stands in for its children until they are built), so a thrown planet's rock gives way to it in that frame
    /// (`throw/thrown_planets.rs`; [`Terrain::whole`]).
    pub fn ground_ready(&self) -> bool {
        roots_ready(self, self.frame + 1)
    }

    /// Whether the body draws from a colour map (Earth), not SE's generator.
    pub fn has_color_map(&self) -> bool {
        self.tile_layers().is_some_and(|l| l.color.is_some())
    }

    /// The ground's height range: its lowest point (m above the radius; with a sea, under it) and its
    /// span (m), SE's bump height. The towns' land (planet.wesl, scatter.wesl) is measured on it.
    pub fn ground_range_m(&self) -> (f32, f32) {
        ground_range(&self.proc, &self.surface)
    }

    /// The middle of the ground's relief (m above the radius), never below the sea at the radius: where
    /// SE's generated cloud layers count their heights from (se_core `cloud_layers`' base), and where
    /// the volumetric clouds' lower atmosphere begins.
    pub fn ground_mid_m(&self) -> f32 {
        let mid = if self.proc.se.is_some() {
            (0.5 - gen_ref(&self.proc)) * self.proc.bump_m
        } else {
            (0.5 * self.surface.bump_height_km - self.surface.bump_offset_km) * 1000.0
        };
        mid.max(0.0) as f32
    }

    /// SE's GlowColorAtmo for this body's atmosphere at self-emission scale `emission`; 0 without one.
    pub fn glow_atmo(&self, emission: f32) -> Vec3 {
        if self.atmosphere.is_none() {
            return Vec3::ZERO;
        }
        glow_color_atmo(self.glow_temps.0 as f64, self.glow_temps.1 as f64, emission)
    }

    /// `completion` is SE's generated atmosphere and ocean for a body the catalog leaves without;
    /// `bump_km` its `BumpHeight` (catalog or SE's default).
    pub fn new(
        radius: f64,
        body: &BodyRecord,
        temperature_k: f64,
        climate_k: f32,
        surf_gen: se_core::surface_gen::SurfaceGen,
        completion: Option<&se_core::climate::Completion>,
        bump_km: f64,
    ) -> Self {
        let b = &body.block;
        let surface = b.sub("Surface").map(SurfaceParams::from_block).unwrap_or_default();
        let cloud_blocks: Vec<&se_core::sc::Block> = if b.bool("NoClouds").unwrap_or(false) {
            Vec::new()
        } else {
            b.all("Clouds").filter_map(|i| i.block.as_ref()).collect()
        };
        let sense = match &body.rotation {
            se_core::rotation::RotationModel::Iau(r) if r.rotation_rate < 0.0 => -1.0,
            se_core::rotation::RotationModel::Simple(r) if r.period_hours < 0.0 => -1.0,
            _ => 1.0,
        };
        let mut clouds: Vec<CloudLayer> = cloud_blocks.iter().map(|c| CloudLayer::from_block(c, radius, sense)).collect();
        // A body without a `Clouds` block gets SE's cloud layers when its completion forms clouds
        // (above 0.05 atm, FUN_1405057e0): 1 to PlanetCloudsTerra of them at SE's heights, reliefs
        // and winds, with the layer defaults and SE's generated cloud parameters.
        // Giants and brown dwarfs keep their clouds in the surface: SE's height shader leaves
        // their cloud layers empty (tg_gasgiant_height.glsl / tg_browndwarf_height.glsl).
        let giant = (se_core::surface_gen::bulk::NEPTUNE..=se_core::surface_gen::bulk::BROWN_DWARF).contains(&surf_gen.classes.bulk);
        let no_clouds = b.bool("NoClouds").unwrap_or(false) || b.sub("Atmosphere").is_some() || giant;
        if clouds.is_empty() && !no_clouds {
            if let Some(c) = completion.filter(|c| c.has_clouds) {
                clouds.extend(c.clouds.iter().map(|g| CloudLayer::generated(g, radius, sense)));
            }
        }
        let base = body
            .color
            .map(|c| Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32))
            .or(surf_gen.color.map(Vec3::from_array))
            .unwrap_or_else(|| class_color(body.class.as_deref().unwrap_or("")));
        let has_atm = (b.sub("Atmosphere").is_some() && !b.bool("NoAtmosphere").unwrap_or(false))
            || completion.is_some_and(|c| c.has_atmosphere());
        let has_ocean = se_core::climate::has_ocean(b, completion);
        let mut proc = ProcSurface::for_body(
            body.names.first().map(String::as_str).unwrap_or("body"),
            body.class.as_deref(),
            radius,
            body.mass_kg,
            temperature_k,
            has_atm,
            has_ocean,
            b.sub("Life").is_some(),
        );
        proc.set_climate(body, climate_k);
        // Without a bump map the relief is SE's procedural one, spanning `BumpHeight` (catalog or
        // SE's default) up from the bottom (`gen_ref`). Asteroids keep theirs whole (SE's default
        // is up to 0.9 R, their irregular shapes); other bodies are held within 0.2 R.
        let asteroid = surf_gen.classes.bulk == se_core::surface_gen::bulk::ASTEROID;
        let max_relief = radius * if asteroid { 1.0 } else { 0.2 };
        if surface.bump_map.is_none() {
            proc = proc.with_se(surf_gen.clone(), bump_km.min(max_relief / 1000.0));
        }
        let hmax = if proc.se.is_some() {
            (1.0 - gen_ref(&proc)).max(0.3) * proc.bump_m + 300.0
        } else {
            (surface.bump_height_km - surface.bump_offset_km).max(0.0) * 1000.0 + 300.0
        }
        .min(max_relief);
        let hmin = if proc.se.is_some() {
            (gen_ref(&proc) + 0.05) * proc.bump_m + 300.0
        } else {
            surface.bump_offset_km.max(0.0) * 1000.0 + 300.0
        }
        .min(max_relief);
        let (horizon_top, horizon_floor) = (radius + hmax, radius - hmin);
        // Giants draw their own look.
        // SE's generated (or given) cloud parameters: Coverage, mainFreq, mainOctaves.
        let cloud_proc = (clouds.iter().any(|c| c.map.is_none()) && !proc.kind.is_giant()).then(|| {
            use se_core::surface_gen as sg;
            let g = |i: usize, d: f32| surf_gen.get(i).unwrap_or(d);
            Vec4::new(g(sg::CLOUDS_COVERAGE, 0.5), g(sg::CLOUDS_MAIN_FREQ, 1.0), g(sg::CLOUDS_MAIN_OCTAVES, 6.0), 0.0)
        });
        let water_spec = (
            b.sub("Surface")
                .and_then(|s| s.f64("SpecBrightWater"))
                .map_or_else(|| se_core::surface_gen::water_spec_default(surf_gen.classes.surface), |v| v as f32),
            b.sub("Surface").and_then(|s| s.f64("RoughnessWater")).map_or(0.35, |v| v as f32),
        );
        let lava = lava::Source::for_body(body, &surface, &proc, &surf_gen);
        lava.trace(body, &proc, completion);
        let gravity = (se_core::units::G * body.mass_kg / radius.powi(2).max(1.0)) as f32;
        Self {
            radius,
            proc,
            lava,
            water_ice_kg_m2: snow::ice_column(completion, radius),
            ice_rich: surface.diff_map_alpha_ice
                || surf_gen.classes.bulk == se_core::surface_gen::bulk::AQUARIA
                || body.class.as_deref().is_some_and(|s| se_core::surface_gen::bulk_of(s) == se_core::surface_gen::bulk::AQUARIA),
            gravity: if gravity.is_finite() && gravity > 0.0 { gravity } else { 1.796 },
            water_spec,
            // SE's defaults (FUN_140166410) until the preset is chosen.
            water_color: Vec3::new(0.04, 0.1, 0.2).powf(2.2),
            water_fog: Vec4::new(40.0, 5.0, 1.0, 5.0),
            surf_gen,
            surface,
            clouds,
            cloud_proc,
            day_ambient: b.sub("Surface").and_then(|s| s.f64("DayAmbient")).unwrap_or(0.07) as f32,
            surf_modulate: {
                let s = b.sub("Surface");
                let m = s.and_then(|s| s.vec3("ModulateColor")).unwrap_or([1.0; 3]);
                let k = s.and_then(|s| s.f64("ModulateBright")).unwrap_or(1.0);
                let hapke = s.and_then(|s| s.f64("Hapke").or_else(|| s.f64("Lommel"))).unwrap_or(0.0);
                Vec4::new((m[0] * k) as f32, (m[1] * k) as f32, (m[2] * k) as f32, hapke as f32)
            },
            surf_hapke: {
                let s = b.sub("Surface");
                let f = |k: &str| s.and_then(|s| s.f64(k)).unwrap_or(0.0) as f32;
                let inv = |w: f32| if w > 0.0 { 1.0 / w } else { 0.0 };
                let (bw, cw) = (f("SpotWidth"), f("SpotWidthCB"));
                Vec4::new(if bw > 0.0 { f("SpotBright") } else { 0.0 }, inv(bw), if cw > 0.0 { f("SpotBrightCB") } else { 0.0 }, inv(cw))
            },
            base_color: base,
            atmosphere: None,
            atm_bright: 1.0,
            atm_look: crate::atmosphere::ATM_LOOK_DEFAULT,
            glow_temps: (0.0, 0.0),
            biome: None,
            shells_missing: false,
            shell_jobs: Vec::new(),
            shells_waiting: 0,
            biome_chosen: false,
            biome_binding: default(),
            has_ocean,
            liquid: None,
            solvents: default(),
            sea: None,
            layers: None,
            node_heights: NodeMap::new(),
            snow: NodeMap::new(),
            town_blocks: NodeMap::new(),
            node_hrange: NodeMap::new(),
            visible: Vec::new(),
            visible_rev: 0,
            body_light: PatchLight::default(),
            body_light_fresh: false,
            body_uniform: None,
            drawn: Vec::new(),
            vis_inputs: None,
            drawn_lit: None,
            horizon_top,
            horizon_floor,
            nodes: NodeMap::new(),
            loading: Vec::new(),
            tidal_lock: false,
            stellar_lock: false,
            land_plants: false,
            pressure_atm: 0.0,
            civ: None,
            domes: false,
            whole: false,
            suspended: false,
            dent: None,
            dent_revision: 0,
            pits: None,
            last_veg: Vec2::ZERO,
            last_street: 0.0,
            last_heat: Vec4::ZERO,
            gen_jobs: NodeMap::new(),
            gen_tiles: NodeMap::new(),
            gen_failed: false,
            frame: 0,
            last_sun: Vec4::ZERO,
            last_ambient: 0.0,
            last_emission: SelfEmission::default(),
            last_water: 1.0,
            last_split: 0.0,
            last_extra: [Vec4::ZERO; MAX_LIGHTS - 1],
            last_extra_color: [Vec4::ZERO; MAX_LIGHTS - 1],
            eclipse: EclipseUniform::default(),
            casters: Default::default(),
            last_casters: Default::default(),
            light_gen: 0,
            lights: LightPages::default(),
        }
    }

    /// Height of the rendered surface (m above the reference radius) in body-frame
    /// direction `dir`: from the node drawn there, else the deepest loaded one; `None`
    /// if nothing is loaded. A coarser node stays on screen until all its children
    /// load, and it can sit metres above them, so the drawn one is what counts.
    /// Ground or the local tide, in catalogue metres. Used by landing,
    /// visibility and acoustics. Moving craft also sample the waves.
    pub fn surface_height(&self, dir: DVec3) -> f64 {
        self.surface_sample(dir).map_or(0.0, |s| s.0)
    }

    /// The terrain node level comes from the same bed as the water query.
    pub fn surface_sample(&self, dir: DVec3) -> Option<(f64, u8)> {
        let (bed, level) = self.ground_sample(dir)?;
        Some((self.support(dir, bed), level))
    }

    fn support(&self, dir: DVec3, bed: f64) -> f64 {
        if self.admits_sea(dir) { bed.max(self.water_level(dir)) } else { bed }
    }

    /// A landing can precede the first frame at eye height. Use the
    /// resolution the first collision grid will have, including the tide.
    pub(crate) fn landing_surface(&self, directions: &[DVec3; 9]) -> Option<f64> {
        let dir = directions[4];
        let limit = shared_level(&self.node_heights, &self.visible, directions);
        let (base, _) = sample_grids(&self.node_heights, &self.visible, dir, limit)?;
        Some(self.support(dir, base + self.dent_at(dir).unwrap_or(0.)))
    }

    /// A drained crater vetoes wetting even when its floor is very low.
    /// Do not impose a second veto at zero height. The tide may cover old
    /// land or leave the old bed exposed. The same mask is in planet.wesl.
    pub(crate) fn admits_sea(&self, dir: DVec3) -> bool {
        self.has_ocean && admits_water(self.dent.as_deref(), dir)
    }

    fn water_level(&self, dir: DVec3) -> f64 {
        self.sea.as_deref().map_or(0., |s| s.datum_at(dir))
    }

    /// Still water over the loaded bed, for snow and acoustic classification.
    pub fn sea_at(&self, dir: DVec3) -> Option<bool> {
        let bed = self.ground_height(dir)?;
        Some(self.admits_sea(dir) && bed < self.water_level(dir))
    }

    fn coast_height(&self, dir: DVec3) -> Option<f64> {
        let bed = self.ground_height(dir)?;
        Some(if self.admits_sea(dir) { bed - self.water_level(dir) } else { bed.max(0.) })
    }

    /// A collision's dent in the ground at `dir` (m), when one is set (`set_dent`) and covers `dir`.
    fn dent_at(&self, dir: DVec3) -> Option<f64> {
        let dug = self.dent.as_ref().and_then(|d| d.dent_m(dir));
        if self.pits.is_none() { dug } else { Some(dug.unwrap_or(0.) + self.pit_at(dir)) }
    }

    /// How far the pits move the ground at `dir` (m, up).
    pub(crate) fn pit_at(&self, dir: DVec3) -> f64 {
        self.pits.as_ref().map_or(0., |p| pits::dent(p, self.radius, dir))
    }

    /// Sets this ground's pits (none: an empty list). `settled`: they stay as they are now, so what's built from the heights is made
    /// anew (`dent_revision`); not while one is still opening.
    pub(crate) fn set_pits(&mut self, pits: &[pits::Pit], settled: bool) {
        self.pits = (!pits.is_empty()).then(|| Arc::from(pits));
        self.dent_revision += u64::from(settled);
    }

    /// What a collision dug or piled up on this ground, as its CPU copy has it (`throw/surface/walk.rs`).
    pub(crate) fn dent(&self) -> Option<&Arc<dyn GroundDent>> {
        self.dent.as_ref()
    }

    /// Sets or clears the collision's dent every height of this terrain adds.
    pub(crate) fn set_dent(&mut self, dent: Option<Arc<dyn GroundDent>>) {
        self.dent = dent;
        self.dent_revision += 1;
    }

    /// Counts the changes of the collision's dent (`set_dent`): anything built from this terrain's heights is stale
    /// when it changes.
    pub(crate) fn dent_revision(&self) -> u64 {
        self.dent_revision
    }

    /// The nearest coast to `dir` in the loaded terrain (body frame): a point `back` m from it
    /// on the land side, and the level direction from there towards the sea.
    /// Search the instantaneous astronomical level, ignoring passing crests.
    pub fn nearest_shore(&self, dir: DVec3, radius: f64, back: f64) -> Option<(DVec3, DVec3)> {
        let se_ground = |d| self.coast_height(d);
        let e1 = dir.any_orthonormal_vector();
        let e2 = dir.cross(e1);
        let at = |b: f64, d: f64| (dir * (d / radius).cos() + (e1 * b.cos() + e2 * b.sin()) * (d / radius).sin()).normalize();
        let wet0 = se_ground(dir)? < 0.0;
        let (mut prev, mut d) = (0.0, 1.0);
        while d < 300e3 {
            // Test the whole ring before choosing a bearing. Stopping at
            // the first ray biased the camera along the shore by up to
            // 40 degrees, especially when looking from exposed ground.
            let mut nearest = f64::INFINITY;
            let mut answer = None;
            'bearing: for k in 0..48 {
                let b = k as f64 * std::f64::consts::TAU / 48.0;
                if se_ground(at(b, d)).is_none_or(|h| (h < 0.0) == wet0) {
                    continue;
                }
                if prev > 0. && se_ground(at(b, prev)).is_none() { continue; }
                let (mut lo, mut hi) = (prev, d);
                for _ in 0..24 {
                    let m = 0.5 * (lo + hi);
                    let Some(z) = se_ground(at(b, m)) else { continue 'bearing };
                    if (z < 0.) == wet0 { lo = m } else { hi = m }
                    if lo >= nearest { continue 'bearing; }
                }
                if hi >= nearest { continue; }
                // A narrow spit may be shallower than the requested
                // setback. Keep the camera on the requested side of it.
                let edge = if wet0 { hi } else { lo };
                let mut offset = if wet0 { back } else { -back };
                let Some(land) = (0..=16).find_map(|_| {
                    let p = at(b, edge + offset);
                    offset *= 0.5;
                    se_ground(p).filter(|&h| (h < 0.) == (back < 0.)).map(|_| p)
                }) else { continue };
                let tangent = e1 * b.cos() + e2 * b.sin();
                let outward = (dir.cross(tangent)).cross(land);
                let to_sea = if wet0 { -outward } else { outward };
                nearest = hi;
                answer = Some((land, to_sea.normalize()));
            }
            if answer.is_some() { return answer; }
            prev = d;
            d *= 1.3;
        }
        None
    }

    /// Radius (m) no ground rises above: up to twice the radius on an asteroid, whose relief
    /// spans up to a whole radius.
    pub fn top_radius(&self) -> f64 {
        self.horizon_top
    }

    /// Radius (m) up to which a node shows past the horizon: its ground or its highest cloud layer.
    fn cull_top(&self) -> f64 {
        self.clouds.iter().map(|c| self.radius + c.height).fold(self.horizon_top, f64::max)
    }

    pub fn ground_height(&self, dir: DVec3) -> Option<f64> {
        self.ground_sample(dir).map(|s| s.0)
    }

    /// The context for asking where this body's towns of streets are (`RoadCtx::town_at`): `None` below
    /// level 2 (a level 1 village has no street lamps) or before its layers are known.
    pub(crate) fn town_ctx(&self, caches: &TileCaches) -> Option<crate::road_level::RoadCtx> {
        town_source(self, self.layers.as_ref()?, caches)
    }

    /// The nodes drawn this frame (sorted): a partition of the ground up to the horizon.
    pub(crate) fn drawn_nodes(&self) -> &[TileKey] {
        &self.visible
    }

    /// A loaded node's height grid (`GRID` x `GRID`, m above the radius, row by row along v).
    pub(crate) fn node_grid(&self, key: &TileKey) -> Option<&Arc<Vec<f32>>> {
        self.node_heights.get(key)
    }

    pub(crate) fn town_blocks(&self, key: &TileKey) -> Option<&[u32; GRID - 1]> {
        self.town_blocks.get(key)
    }

    /// Street lighting on characters uses the same lot as the buildings.
    pub(crate) fn town_blocked(&self, dir: DVec3, level: u8) -> bool {
        if self.town_blocks.is_empty() {
            return false;
        }
        let (face, u, v) = CubeFace::from_dir(dir);
        let side = (GRID - 1) as u32;
        let cells = side << level;
        let cell = |s: f64| ((s * f64::from(cells)) as u32).min(cells - 1);
        let (x, y) = (cell(u), cell(v));
        let key = TileKey { face, level, col: x / side, row: y / side };
        self.town_blocks(&key).is_some_and(|rows| rows[(y % side) as usize] & (1 << (x % side)) != 0)
    }

    /// The graphics quality's split factor the nodes' geomorph distance is set from.
    pub(crate) fn split_scale(&self) -> f64 {
        self.last_split
    }

    /// [`Self::ground_height`] and the level of the node it comes from: SE's ground and a collision's dent in it.
    pub(crate) fn ground_sample(&self, dir: DVec3) -> Option<(f64, u8)> {
        let (ground, level) = sample_grids(&self.node_heights, &self.visible, dir, MAX_GEOM_LEVEL)?;
        Some((self.dent_at(dir).map_or(ground, |d| ground + d), level))
    }

    /// A copy of the loaded nodes' height grids (shared) and the drawn list, to sample SE's own ground off the main
    /// thread as [`Self::ground_height`] does, without a collision's dent (throw's surface seed, `throw/surface/seed.rs`).
    pub(crate) fn ground_sampler(&self) -> GroundSampler {
        GroundSampler {
            heights: self.node_heights.clone(), visible: self.visible.clone(),
            has_ocean: self.has_ocean, dent: None, level: MAX_GEOM_LEVEL, pits: None, radius: self.radius,
        }
    }

    /// A physics grid spans several render frames. Hold one set of tiles,
    /// impact heights and drainage until every row of that grid is ready.
    pub(crate) fn collision_sampler(&self) -> GroundSampler {
        GroundSampler { dent: self.dent.clone(), pits: self.pits.clone(), ..self.ground_sampler() }
    }
}

/// A collision's dent in a body's ground (Throw, architecture-throw.md B9: `throw/surface/walk.rs` is the one), which the
/// terrain adds to every height it answers: in catalog metres (the terrain's), up, at a body-frame direction on the
/// terrain's sphere; `None` where it does not know.
pub(crate) trait GroundDent: Send + Sync {
    fn dent_m(&self, dir: DVec3) -> Option<f64>;
    /// How much of SE's sea is drawn at `dir` (1 all of it; 0 none, where the collision dried the place).
    fn sea(&self, dir: DVec3) -> Option<f64>;
    fn molten_nearby(&self) -> bool;
    /// The largest dent anywhere on the ground, up or down (m): the nodes' culling bounds are padded by it.
    fn reach_m(&self) -> f64;
}

fn admits_water(dent: Option<&dyn GroundDent>, dir: DVec3) -> bool {
    dent.and_then(|d| d.sea(dir)).is_none_or(|s| s >= 0.5)
}

/// The loaded ground of a body, sampled as `Terrain::ground_height` samples SE's ground, away from the terrain itself.
#[derive(Clone)]
pub(crate) struct GroundSampler {
    heights: NodeMap<TileKey, Arc<Vec<f32>>>,
    visible: Vec<TileKey>,
    pub has_ocean: bool,
    dent: Option<Arc<dyn GroundDent>>,
    level: u8,
    pits: Option<pits::Pits>,
    radius: f64,
}

impl GroundSampler {
    /// Adjacent quadtree branches can refine independently under a standing
    /// hull. Sample their shared level until both sides are ready. A real
    /// cliff present in both tiles retains its full height.
    pub(crate) fn align_contact(&mut self, directions: &[DVec3]) {
        self.level = shared_level(&self.heights, &self.visible, directions);
    }

    /// `Terrain::ground_height` of the copied grids.
    pub(crate) fn ground_height(&self, dir: DVec3) -> Option<f64> {
        let (base, _) = sample_grids(&self.heights, &self.visible, dir, self.level)?;
        Some(base + self.moved(dir))
    }

    /// How far a collision and the pits have moved the ground at `dir` (m, up).
    fn moved(&self, dir: DVec3) -> f64 {
        self.dent.as_ref().and_then(|d| d.dent_m(dir)).unwrap_or(0.) + self.pits.as_ref().map_or(0., |p| pits::dent(p, self.radius, dir))
    }

    /// Neighbouring collision vertices mostly land on the same displayed
    /// tile. Skip the tree walk only while inside that exact tile. A
    /// fallback grid outside the view can have loaded descendants.
    pub(crate) fn row_sampler(&self) -> impl FnMut(DVec3) -> Option<f64> + '_ {
        let mut last: Option<(TileKey, &[f32])> = None;
        move |dir| {
            let (face, u, v) = CubeFace::from_dir(dir);
            let (key, grid) = match last {
                Some((key, grid)) if key == tile_at(face, u, v, key.level) => (key, grid),
                _ => {
                    let (key, grid) = grid_at(&self.heights, &self.visible, face, u, v, self.level)?;
                    last = self.visible.binary_search(&key).is_ok().then_some((key, grid));
                    (key, grid)
                }
            };
            Some(sample_grid(key, grid, u, v) + self.moved(dir))
        }
    }

    pub(crate) fn admits_sea(&self, dir: DVec3) -> bool {
        self.has_ocean && admits_water(self.dent.as_deref(), dir)
    }
}

fn shared_level(heights: &NodeMap<TileKey, Arc<Vec<f32>>>, visible: &[TileKey], directions: &[DVec3]) -> u8 {
    let mut limit = MAX_GEOM_LEVEL;
    while limit > 0 {
        let levels = directions.iter().filter_map(|&dir| sample_grids(heights, visible, dir, limit).map(|s| s.1));
        let (lo, hi) = levels.fold((u8::MAX, 0), |(lo, hi), l| (lo.min(l), hi.max(l)));
        if lo >= hi { break; }
        limit = lo;
    }
    limit
}

fn tile_at(face: CubeFace, u: f64, v: f64, level: u8) -> TileKey {
    let n = 1u32 << level;
    let cell = |s: f64| ((s * n as f64) as u32).min(n - 1);
    TileKey { face, level, row: cell(v), col: cell(u) }
}

/// The ground's height in body-frame direction `dir` and its node's level: from the node drawn there, else the deepest
/// loaded one (`Terrain::ground_sample`).
fn sample_grids(heights: &NodeMap<TileKey, Arc<Vec<f32>>>, visible: &[TileKey], dir: DVec3, limit: u8) -> Option<(f64, u8)> {
    let (face, u, v) = CubeFace::from_dir(dir);
    let (key, h) = grid_at(heights, visible, face, u, v, limit)?;
    Some((sample_grid(key, h, u, v), key.level))
}

fn grid_at<'a>(
    heights: &'a NodeMap<TileKey, Arc<Vec<f32>>>, visible: &[TileKey],
    face: CubeFace, u: f64, v: f64, limit: u8,
) -> Option<(TileKey, &'a [f32])> {
    let mut deepest = None;
    // Visible nodes partition the terrain. No visible descendant of a
    // visible node can override it, even if its grid is already loaded.
    for level in 0..=limit {
        let key = tile_at(face, u, v, level);
        if let Some(h) = heights.get(&key) {
            deepest = Some((key, h.as_slice()));
            if visible.binary_search(&key).is_ok() { break; }
        }
    }
    deepest
}

/// Sample the actual triangles for both camera collision and lava vent origins.
pub(crate) fn sample_grid(key: TileKey, h: &[f32], u: f64, v: f64) -> f64 {
    let (u0, v0, size) = key.uv_rect();
    let fx = ((u - u0) / size * (GRID - 1) as f64).clamp(0.0, (GRID - 1) as f64);
    let fy = ((v - v0) / size * (GRID - 1) as f64).clamp(0.0, (GRID - 1) as f64);
    let (x0, y0) = ((fx.floor() as usize).min(GRID - 2), (fy.floor() as usize).min(GRID - 2));
    let (tx, ty) = (fx - x0 as f64, fy - y0 as f64);
    let at = |x: usize, y: usize| h[y * GRID + x] as f64;
    // The mesh splits each cell along the (x+1, y)-(x, y+1) diagonal; follow its
    // triangles rather than a bilinear patch, which can bulge above them.
    let (a, b, c, d) = (at(x0, y0), at(x0 + 1, y0), at(x0, y0 + 1), at(x0 + 1, y0 + 1));
    if tx + ty <= 1.0 {
        a + (b - a) * tx + (c - a) * ty
    } else {
        d + (c - d) * (1.0 - tx) + (b - d) * (1.0 - ty)
    }
}

/// Fractal detail from `start_scale` (m) down to `finest_scale` (m). The octaves
/// are a fixed function of direction, so coarser LODs share their lower octaves.
/// Fractal detail below the resolution of the height data. `rough` scales it: 1 on
/// plains, up to 4 in high mountains, where the octaves also sharpen into ridges.
/// Each octave tilts the ground by about the same few degrees, so the amplitude stays small: SE's
/// ground between its data texels is smooth, and steeper plains would take SE's gravel and
/// blocks soils (laid by slope) instead of its sand.
fn detail_height(proc: &ProcSurface, dir: DVec3, start_scale: f64, finest_scale: f64, rough: f64) -> f64 {
    if proc.kind.is_giant() {
        return 0.0;
    }
    let ridged = ((rough - 1.0) / 2.0).clamp(0.0, 1.0);
    let mut scale = start_scale;
    let mut amp = start_scale * DETAIL_AMPLITUDE * rough;
    let mut h = 0.0;
    let mut octave = 0u64;
    while scale > finest_scale && octave < 14 {
        let p = dir * (proc.radius_m / scale);
        let n = se_core::noise::gradient(p, proc.seed ^ (0xD37A_11 + octave));
        h += amp * (n * (1.0 - ridged) + (0.35 - n.abs()) * ridged);
        scale *= 0.5;
        amp *= 0.48;
        octave += 1;
    }
    h
}

/// A normal map texel's rgb: the surface normal `n`'s departure from the smooth sphere's `up`
/// (body frame), each component square-root encoded (`sign(d) sqrt|d|`, -1..1 to 0..255). A smooth
/// body's map is then exactly flat, where whole normals in 8 bits quantised the sphere's own
/// curvature into a grid that showed near the terminator (04-014), and gentle slopes keep finer
/// steps than steep ones. planet.wesl `ground_normal` decodes it.
fn encode_normal_offset(n: DVec3, up: DVec3) -> [u8; 3] {
    encode_offset((n - up).as_vec3())
}

/// Half the offset is stored: its length is 2 sin(slope / 2), so whole offsets past 60 degrees of
/// slope would not fit the -1..1 range.
fn encode_offset(d: Vec3) -> [u8; 3] {
    (d * 0.5).to_array().map(|c| ((c.signum() * c.abs().sqrt() * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8)
}

fn decode_normal_offset(rgb: [u8; 3]) -> Vec3 {
    let e = Vec3::from_array(rgb.map(|c| c as f32 / 127.5 - 1.0));
    2.0 * e * e.abs()
}

/// A node's normal map (`n` x `n` RGBA8: normal offset, shore code) followed by its mip chain, each
/// level the 2x2 mean of the one above. Returns the data and the level count.
fn with_mips(level0: Vec<u8>, n: usize) -> (Vec<u8>, u32) {
    let mut all = level0;
    let (mut start, mut m, mut levels) = (0, n, 1);
    while m > 1 {
        let m2 = m / 2;
        let mut next = Vec::with_capacity(m2 * m2 * 4);
        for y in 0..m2 {
            for x in 0..m2 {
                let (mut off, mut a) = (Vec3::ZERO, 0.0);
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let k = start + ((2 * y + dy).min(m - 1) * m + (2 * x + dx).min(m - 1)) * 4;
                    off += decode_normal_offset([all[k], all[k + 1], all[k + 2]]);
                    a += all[k + 3] as f32;
                }
                next.extend(encode_offset(off * 0.25));
                next.push((a / 4.0).round() as u8);
            }
        }
        start = all.len();
        all.extend_from_slice(&next);
        m = m2;
        levels += 1;
    }
    (all, levels)
}

/// Fallback albedo by SpaceEngine planet class.
fn class_color(class: &str) -> Vec3 {
    match class.to_ascii_lowercase().as_str() {
        "terra" => Vec3::new(0.45, 0.42, 0.36),
        "ferria" | "carbonia" => Vec3::new(0.42, 0.39, 0.36),
        "aquaria" => Vec3::new(0.35, 0.45, 0.6),
        "glacia" | "ice" => Vec3::new(0.85, 0.87, 0.9),
        "jupiter" | "gasgiant" => Vec3::new(0.8, 0.7, 0.55),
        "neptune" => Vec3::new(0.45, 0.6, 0.9),
        "selena" => Vec3::new(0.55, 0.53, 0.5),
        _ => Vec3::new(0.6, 0.57, 0.52),
    }
}

/// Decoded data shared between node builds.
#[derive(Clone)]
struct HeightTile {
    w: usize,
    h: usize,
    data: Vec<f32>,
    /// Texel position of the tile's u = 0 edge, and texels across it to u = 1.
    border: f64,
    span: f64,
    /// Shared by finer volcanic terrain workers. Empty for all ordinary tiles.
    setback: std::sync::OnceLock<Option<setback::Mask>>,
}

impl HeightTile {
    /// Height at tile coordinates `u, v` in 0..1, Catmull-Rom between texels as SE's vertex shader
    /// reads magnified tiles (`interpolate`, planet.glsl), so no creases run along texel lines.
    /// SE's tiles carry a 2-texel border shared
    /// with their neighbours (each repeats the other's 4 edge texels; fitted against the parent
    /// tiles, texel `i` sits at `(i - 1.5) / 252`): the tile proper spans texels 2 to 254. Sampled
    /// over all 256, patches on either side of a tile edge disagreed by up to a texel, hundreds of
    /// metres on Mars's steep ground: straight cliffs along the tile edges.
    fn sample(&self, u: f64, v: f64) -> f64 {
        let x = (self.border + u * self.span).clamp(0.0, (self.w - 1) as f64);
        let y = (self.border + v * self.span).clamp(0.0, (self.h - 1) as f64);
        let (x0, y0) = (x.floor() as isize, y.floor() as isize);
        let (fx, fy) = (x - x0 as f64, y - y0 as f64);
        // Normal and settlement grids usually land on an exact generated sample.
        if fx == 0.0 && fy == 0.0 {
            return self.data[y0 as usize * self.w + x0 as usize] as f64;
        }
        let p = |xx: isize, yy: isize| {
            let (xx, yy) = (xx.clamp(0, self.w as isize - 1) as usize, yy.clamp(0, self.h as isize - 1) as usize);
            self.data[yy * self.w + xx] as f64
        };
        let row = |yy: isize| catmull_rom([p(x0 - 1, yy), p(x0, yy), p(x0 + 1, yy), p(x0 + 2, yy)], fx);
        catmull_rom([row(y0 - 1), row(y0), row(y0 + 1), row(y0 + 2)], fy)
    }
}

/// SE's `interpolate` (planet.glsl): Catmull-Rom through `r[1]` (t = 0) and `r[2]` (t = 1).
fn catmull_rom(r: [f64; 4], t: f64) -> f64 {
    let a = -0.5 * r[0] + 1.5 * r[1] - 1.5 * r[2] + 0.5 * r[3];
    let b = r[0] - 2.5 * r[1] + 2.0 * r[2] - 0.5 * r[3];
    let c = -0.5 * r[0] + 0.5 * r[2];
    ((a * t + b) * t + c) * t + r[1]
}

/// Caches shared by all terrains.
#[derive(Resource, Clone, Default)]
pub struct TileCaches {
    heights: Arc<Mutex<HashMap<String, Arc<HeightTile>>>>,
    textures: Arc<Mutex<HashMap<String, CachedTexture>>>,
    /// Lights tiles decoded for levelling the roads (road_level.rs).
    lums: crate::road_level::LumCache,
}

impl TileCaches {
    /// The texture tiles kept: their count and size (MB), and the height tiles kept (perf.rs).
    pub fn sizes(&self) -> (usize, usize, usize) {
        let (n, bytes) = self.textures.lock().map_or((0, 0), |c| (c.len(), c.values().map(|t| t.bytes).sum::<usize>()));
        (n, bytes >> 20, self.heights.lock().map_or(0, |c| c.len()))
    }
}

/// A catalog planet's texture tile (SE's colour, lights, water and cloud tiles) kept for the nodes
/// that use it, with its size and the frame it was last handed to a node.
struct CachedTexture {
    handle: Handle<Image>,
    bytes: usize,
    used: u32,
}

/// The texture tiles kept beyond what the drawn nodes hold (MB). Over it the least recently used go
/// (their nodes keep their own handles; a node that needs one again decodes it anew). Kept without a
/// limit, every tile of every catalog planet visited stayed in video memory for the session (0.25 to
/// 1 MB each, decoded): the longer the user explored, the slower the game became (2026-11-04).
const TEXTURE_CACHE_MB: usize = 1024;
/// A tile handed to a node within this many frames is never dropped.
const TEXTURE_KEEP_FRAMES: u32 = 600;

#[derive(Resource)]
pub struct DefaultTextures {
    pub(crate) ocean: crate::ocean::gpu::Atlas,
    pub white: Handle<Image>,
    pub black: Handle<Image>,
    /// 1x1x1 3D texture standing in for absent scattering tables.
    pub black3d: Handle<Image>,
    /// SE's 64^3 noise texture ([`PlanetMaterial::noise`]).
    pub noise3d: Handle<Image>,
    gradients: Option<gradients::Gradients>,
    /// A 1x1 array of one black layer: [`PlanetMaterial::surface_look`] on bodies without a collision's maps.
    pub black_array: Handle<Image>,
}

impl DefaultTextures {
    pub(crate) fn has_gradients(&self) -> bool {
        self.gradients.is_some()
    }
}

struct DecodedTexture {
    path: String,
    image: Image,
}

struct NodeBuild {
    hot: bool,
    snow: Option<snow::Grid>,
    setback: Option<setback::Mask>,
    /// Ground followed by its edge walls, sharing the vertices along each edge.
    mesh: Mesh,
    /// GRID x GRID heights above the reference radius (m), for ground queries.
    grid_heights: Vec<f32>,
    /// Sea surface patch (same centre as `mesh`), where the node reaches below sea level.
    water: Option<Mesh>,
    /// Cloud shell patches and their centres (body frame), with their layer index.
    cloud: Vec<(usize, Mesh, DVec3)>,
    /// Node centre in body frame (meters, relative to body centre).
    center: DVec3,
    textures: Vec<DecodedTexture>,
    normals: Image,
}

pub struct TerrainPlugin;

impl Plugin for TerrainPlugin {
    fn build(&self, app: &mut App) {
        order::build(app);
        gradients::build(app);
        pits::build(app);
        app.add_plugins(MaterialPlugin::<PlanetMaterial>::default())
            .add_plugins(MaterialPlugin::<CloudMaterial>::default())
            .add_plugins(crate::brown_dwarf::BrownDwarfPlugin)
            .init_resource::<TileCaches>()
            .init_resource::<SelfEmission>()
            .init_resource::<WaterDisplay>()
            .init_resource::<water_grid::Grids>()
            .add_systems(Startup, (make_default_textures, load_surface_settings))
            .add_systems(Update, (animate_water_display, upgrade_node_noise, apply_surface_draw))
            .add_systems(
                PostUpdate,
                pad_dented_bounds
                    .after(bevy::camera::visibility::VisibilitySystems::CalculateBounds)
                    .before(bevy::camera::visibility::VisibilitySystems::CheckVisibility),
            )
            .add_observer(forget_gen_jobs)
            .add_systems(
                PostUpdate,
                // After update_terrain, so the camera collides with this frame's nodes. Before Bevy
                // turns the projection into this frame's matrix: `keep_camera_above_ground` brings
                // the near plane in to the ground, and `sync_camera_transform` sets it each frame from
                // the reference sphere, kilometres below high ground (11 km on Eris, so the near
                // plane sat 11 m out and cut away the ground in front of a camera 1.5 m up).
                (update_eclipses, update_terrain, crate::sandbox::sync_footing, lava::sync_vents,
                 snow::sync, cull_sea_patches, keep_camera_above_ground, update_node_transforms)
                    .chain()
                    .after(UniverseSet::Camera)
                    .before(UniverseSet::FloatingOrigin)
                    .before(bevy::camera::CameraUpdateSystems),
            );
    }
}

/// A terrain going away (its system unloaded) forgets the grids still being made for it, which
/// would otherwise wait for it in the generator's results for the rest of the session.
fn forget_gen_jobs(ev: On<Remove<Terrain>>, terrains: Query<&Terrain>, tgen: Option<Res<crate::terrain_gen::TerrainGen>>) {
    if let (Ok(t), Some(tgen)) = (terrains.get(ev.entity), tgen) {
        tgen.forget(t.gen_jobs.values().map(|&(id, _)| id));
    }
}

fn solid_image(rgba: [u8; 4]) -> Image {
    Image::new(
        Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba.to_vec(),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    )
}

fn make_default_textures(mut commands: Commands, mut images: ResMut<Assets<Image>>, mut buffers: ResMut<Assets<ShaderBuffer>>) {
    let black3d = Image::new(
        Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        TextureDimension::D3,
        vec![0, 0, 0, 0],
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    let n = se_core::tg::NOISE3D_SIZE as u32;
    let noise3d = Image::new(
        Extent3d { width: n, height: n, depth_or_array_layers: n },
        TextureDimension::D3,
        se_core::tg::noise3d(),
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    let mut black_array = solid_image([0, 0, 0, 0]);
    black_array.texture_view_descriptor =
        Some(bevy::render::render_resource::TextureViewDescriptor { dimension: Some(bevy::render::render_resource::TextureViewDimension::D2Array), ..default() });
    let gradients = gradients::Gradients::allocate(&mut commands, &mut images);
    let ocean = crate::ocean::gpu::Atlas::create(&mut images, &mut buffers);
    commands.insert_resource(ocean.clone());
    commands.insert_resource(DefaultTextures {
        ocean,
        gradients,
        white: images.add(solid_image([255, 255, 255, 255])),
        black: images.add(solid_image([0, 0, 0, 255])),
        black3d: images.add(black3d),
        noise3d: images.add(noise3d),
        black_array: images.add(black_array),
    });
}

fn discover_layers(vfs: &Vfs, t: &Terrain) -> TerrainLayers {
    let s = &t.surface;
    let color = s.diff_map.as_deref().and_then(|m| TileLayer::discover(vfs, m, &["_c"]));
    let water = if s.diff_map_alpha_water {
        s.diff_map.as_deref().and_then(|m| TileLayer::discover(vfs, m, &["_a"])).filter(|l| l.suffix == "_a")
    } else {
        None
    };
    TerrainLayers {
        color,
        water,
        bump: s.bump_map.as_deref().and_then(|m| TileLayer::discover(vfs, m, &[])),
        lights: s.glow_map.as_deref().and_then(|m| TileLayer::discover(vfs, m, &[])),
        clouds: t.clouds.iter().map(|c| c.map.as_deref().and_then(|m| TileLayer::discover(vfs, m, &[]))).collect(),
    }
}

impl Terrain {
    /// The body's tile layers, once discovered.
    pub fn tile_layers(&self) -> Option<&Arc<TerrainLayers>> {
        self.layers.as_ref()
    }

    /// A gas or ice giant (its biomes are the giant's clouds; a collision draws only its heat on it).
    fn giant(&self) -> bool {
        self.proc.kind.is_giant() || self.surf_gen.classes.bulk >= se_core::surface_gen::bulk::NEPTUNE
    }

    /// The cloud layers drawn as shells: (layer index, shell radius m). A layer is drawn with its
    /// map, or procedurally without one.
    fn drawn_clouds(&self, layers: &TerrainLayers) -> Vec<(usize, f64)> {
        self.clouds
            .iter()
            .enumerate()
            .filter(|(i, c)| if c.map.is_some() { layers.clouds[*i].is_some() } else { self.cloud_proc.is_some() })
            .map(|(i, c)| (i, self.radius + c.height))
            .collect()
    }

    /// The layer whose map shadows the ground: the first with a map that does not turn (the ground
    /// samples it in its own tile, so a turned map would cast its shadows in the wrong place).
    fn shadow_clouds(&self, layers: &TerrainLayers) -> Option<usize> {
        (0..self.clouds.len()).find(|&i| layers.clouds[i].is_some() && !self.clouds[i].flip && self.clouds[i].rad_per_s == 0.0)
    }
}

/// Decode an 8-bit tile into an sRGB (or linear) RGBA image.
/// Only the six root faces remain on screen when a planet shrinks to a few pixels.
/// Give them a complete chain without adding a third to every close terrain tile.
/// Each texel averages radiance, so city lights and bright clouds keep their energy.
fn orbital_mips(image: &mut Image, srgb: bool) {
    use std::sync::LazyLock;
    static LINEAR: LazyLock<[f32; 256]> = LazyLock::new(|| std::array::from_fn(|i| {
        let v = i as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    }));
    static SRGB: LazyLock<[u8; 4097]> = LazyLock::new(|| std::array::from_fn(|i| {
        (crate::capture::srgb_encode(i as f32 / 4096.0) * 255.0).round() as u8
    }));
    let (linear, encode) = (&*LINEAR, &*SRGB);
    let extent = image.texture_descriptor.size;
    let (mut w, mut h) = (extent.width as usize, extent.height as usize);
    let Some(data) = image.data.as_mut() else { return };
    data.reserve(data.len() / 3 + 4);
    let mut start = 0;
    while w > 1 || h > 1 {
        let next = data.len();
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        for y in 0..nh {
            for x in 0..nw {
                let i = start + (2 * y * w + 2 * x) * 4;
                let right = i + usize::from(w > 1) * 4;
                let row = usize::from(h > 1) * w * 4;
                for c in 0..4 {
                    let v = [data[i + c], data[right + c], data[i + row + c], data[right + row + c]];
                    let mean = if srgb && c < 3 {
                        let sum = v.map(|s| linear[s as usize]).into_iter().sum::<f32>();
                        encode[(sum * 1024.0).round() as usize]
                    } else {
                        ((v.into_iter().map(u16::from).sum::<u16>() + 2) / 4) as u8
                    };
                    data.push(mean);
                }
            }
        }
        (start, w, h) = (next, nw, nh);
        image.texture_descriptor.mip_level_count += 1;
    }
}

fn decode_texture(bytes: &[u8], srgb: bool, orbital: bool) -> Option<Image> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    let mut image = Image::new(
        Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        img.into_raw(),
        if srgb { TextureFormat::Rgba8UnormSrgb } else { TextureFormat::Rgba8Unorm },
        RenderAssetUsages::RENDER_WORLD,
    );
    if orbital {
        orbital_mips(&mut image, srgb);
    }
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: if orbital { 4 } else { 1 },
        ..default()
    });
    Some(image)
}

fn decode_height(bytes: &[u8]) -> Option<HeightTile> {
    let img = image::load_from_memory(bytes).ok()?;
    let (w, h) = (img.width() as usize, img.height() as usize);
    let data: Vec<f32> = match img {
        image::DynamicImage::ImageLuma16(b) => b.into_raw().into_iter().map(|v| v as f32 / 65535.0).collect(),
        other => other.to_luma32f().into_raw(),
    };
    Some(HeightTile { w, h, data, border: 1.5, span: w as f64 - 4.0, setback: default() })
}

struct BuildInput {
    key: TileKey,
    snow: Option<snow::Climate>,
    radius: f64,
    surface: SurfaceParams,
    layers: Arc<TerrainLayers>,
    vfs: Arc<Vfs>,
    caches: TileCaches,
    /// Texture tiles that still need decoding.
    textures: Vec<TileRead>,
    /// The drawn cloud layers: (layer index, shell radius m).
    cloud_radii: Vec<(usize, f64)>,
    proc: ProcSurface,
    lava: lava::Source,
    /// The body has an ocean: the mesh is clamped to sea level (SE's flat ocean surface).
    ocean: bool,
    /// SE's generator's grid for this node or its ancestor, and the height (SE's units) and
    /// metres per unit of the reference radius.
    generated: Option<(TileKey, Arc<HeightTile>, f64, f64)>,
    /// All inhabited basins, including primitive settlements without streets.
    settled: bool,
    regions: Vec<(TileKey, Arc<HeightTile>)>,
    /// The towns' roads to level the ground across (a civilization that builds streets).
    roads: Option<crate::road_level::RoadCtx>,
}

/// A node's flat cloud shell patches for the layers `cloud_radii` (layer, shell radius m): each one's
/// mesh and centre (body frame).
fn cloud_patches(key: TileKey, cloud_radii: Vec<(usize, f64)>) -> Vec<(usize, Mesh, DVec3)> {
    let (u0, v0, size) = key.uv_rect();
    let idx = |i: usize, j: usize| (j * GRID + i) as u32;
    cloud_radii.into_iter().map(|(layer, rc)| {
        // Lifted by its cells' sag (cell^2 / 8 r): the flat cells of a coarse node otherwise dip
        // below the cloud height, on a giant down through the ground (5 km for a level-1 node of
        // Jupiter, shown while the finer ones load).
        let cell = rc * std::f64::consts::FRAC_PI_2 * size / (GRID - 1) as f64;
        let rc = rc + cell * cell / (8.0 * rc);
        let c_center = key.center_dir() * rc;
        let (mut cp, mut cn, mut cu) = (Vec::new(), Vec::new(), Vec::new());
        for j in 0..GRID {
            for i in 0..GRID {
                let u = u0 + size * i as f64 / (GRID - 1) as f64;
                let v = v0 + size * j as f64 / (GRID - 1) as f64;
                let dir = key.face.uv_to_dir(u, v);
                cp.push((dir * rc - c_center).as_vec3().to_array());
                cn.push(dir.as_vec3().to_array());
                cu.push([i as f32 / (GRID - 1) as f32, j as f32 / (GRID - 1) as f32]);
            }
        }
        let mut ci: Vec<u32> = Vec::with_capacity((GRID - 1) * (GRID - 1) * 6);
        for j in 0..GRID - 1 {
            for i in 0..GRID - 1 {
                let (a, b, c, d) = (idx(i, j), idx(i + 1, j), idx(i, j + 1), idx(i + 1, j + 1));
                ci.extend_from_slice(&[a, c, b, b, c, d]);
            }
        }
        let m = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, cp)
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, cn)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, cu)
            .with_inserted_indices(Indices::U32(ci));
        (layer, m, c_center)
    }).collect()
}

struct TileRead {
    path: String,
    srgb: bool,
    orbital: bool,
}

fn request_texture(requests: &mut Vec<TileRead>, cached: &HashMap<String, CachedTexture>, layer: Option<&TileLayer>, key: TileKey, srgb: bool) {
    let Some(layer) = layer else { return };
    let source = layer.source(key);
    let path = layer.tile_path(source);
    if !cached.contains_key(&path) && !requests.iter().any(|r| r.path == path) {
        requests.push(TileRead { path, srgb, orbital: source.level == 0 });
    }
}

/// Decodes texture tiles on a worker thread.
fn decode_tiles(vfs: &Vfs, textures: Vec<TileRead>) -> Vec<DecodedTexture> {
    let mut decoded = Vec::new();
    for TileRead { path, srgb, orbital } in textures {
        if let Ok(bytes) = vfs.read(&path) {
            if let Some(image) = decode_texture(&bytes, srgb, orbital) {
                decoded.push(DecodedTexture { path, image });
            }
        }
    }
    decoded
}

/// Flat shell patches for a node built without them, and the tiles they need.
struct ShellBuild {
    cloud: Vec<(usize, Mesh, DVec3)>,
    textures: Vec<DecodedTexture>,
}

/// What all of a node's flat cloud patches take from it.
struct CloudPatchShared<'a> {
    body_entity: Entity,
    body: &'a SystemBody,
    atm_flags: Vec4,
    atm: AtmosphereParamsUniform,
    inscatter: Handle<Image>,
    transmittance: Handle<Image>,
    irradiance: Handle<Image>,
    light_page: Handle<ShaderBuffer>,
    page_slot: u32,
    noise: &'a Handle<Image>,
    cloud_weather: Handle<Image>,
    cloud_shadow: Handle<ShaderBuffer>,
}

/// Spawns a node's flat cloud patch of layer `layer` (hidden, as the node's patches start).
#[allow(clippy::too_many_arguments)]
fn spawn_cloud_patch(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    cloud_mats: &mut Assets<CloudMaterial>,
    terrain: &Terrain,
    s: &CloudPatchShared,
    (layer, cmesh, ccenter): (usize, Mesh, DVec3),
    (ctex, crect): (Handle<Image>, Vec4),
) -> Entity {
    let c = &terrain.clouds[layer];
    let procedural = c.map.is_none();
    let cmat = cloud_mats.add(CloudMaterial {
        u: CloudUniform {
            rect: crect,
            params: Vec4::new(c.opacity.min(1.0), c.bump_m, if c.opaque_map { 1.0 } else { 0.0 }, (terrain.radius + c.height) as f32),
            planet: (-ccenter).as_vec3().extend(terrain.radius as f32),
            proc: terrain
                .cloud_proc
                .filter(|_| procedural)
                .map_or(Vec4::ZERO, |p| p.truncate().extend(1.0)),
            proc2: Vec4::new(
                // Each layer its own pattern.
                (terrain.proc.seed as f32 / u64::MAX as f32 + layer as f32 * 0.379).fract(),
                layer as f32,
                if terrain.proc.kind.is_giant() { 0.0 } else { 1.0 },
                (terrain.proc.seed % 10_000) as f32 / 10_000.0,
            ),
            se: se_cloud_uniform(&terrain.surf_gen, terrain.tidal_lock, procedural, layer),
            color: c.color.extend(1.0),
            look: c.look,
            atm_flags: Vec4::new(s.atm_flags.x, ATM_SUN_SCALE, s.atm_flags.z, 0.0),
            atm: s.atm,
            slot: s.page_slot,
        },
        bindings: CloudBindings {
            clouds: ctex,
            inscatter: s.inscatter.clone(),
            transmittance: s.transmittance.clone(),
            irradiance: s.irradiance.clone(),
            light_page: s.light_page.clone(),
            cloud_weather: s.cloud_weather.clone(),
            cloud_shadow: s.cloud_shadow.clone(),
            noise: s.noise.clone(),
        },
    });
    let body = s.body;
    commands
        .spawn((
            SystemMember,
            CloudNode { layer },
            BodyAttached {
                body: s.body_entity,
                center: ccenter,
                model_m: None,
            },
            Mesh3d(meshes.add(cmesh)),
            MeshMaterial3d(cmat),
            UPosition(body.pos.offset_m(body.orient * body.to_drawn(ccenter))),
            UOrientation(body.orient),
            ScaleAnchor(body.pos),
            MeterScale(body.drawn_shape()),
            Transform::IDENTITY,
            Visibility::Hidden,
            Disabled,
        ))
        .id()
}

fn build_node(input: BuildInput) -> NodeBuild {
    let started = std::time::Instant::now();
    let BuildInput {
        key,
        snow,
        radius,
        surface,
        layers,
        vfs,
        caches,
        textures,
        cloud_radii,
        proc,
        lava,
        ocean,
        generated,
        settled,
        regions,
        roads,
    } = input;
    // Heights.
    let height = layers.bump.as_ref().and_then(|bl| {
        let anc = bl.source(key);
        let path = bl.tile_path(anc);
        let cached = caches.heights.lock().ok()?.get(&path).cloned();
        let tile = match cached {
            Some(t) => t,
            None => {
                let t = Arc::new(decode_height(&vfs.read(&path).ok()?)?);
                let mut c = caches.heights.lock().ok()?;
                if c.len() > 768 {
                    c.clear();
                }
                c.insert(path, t.clone());
                t
            }
        };
        Some((anc, tile))
    });
    let pools = match (&lava, &layers.lights) {
        (lava::Source::Map(cache), Some(lights)) => Some(cache.get_or_init(|| {
            lava::Pools::read(&vfs, lights, layers.bump.as_ref(), &surface, &proc)
        })),
        _ => None,
    };
    let ceiling = lava.ceiling(&proc);
    let (u0, v0, size) = key.uv_rect();
    let center = key.center_dir() * radius;
    // Real bump data resolves features down to about one tile pixel.
    let data_scale = layers
        .bump
        .as_ref()
        .map(|bl| radius * std::f64::consts::FRAC_PI_2 / (1u64 << bl.max_level) as f64 / 256.0 * 2.0);
    // One surface for every level, as SE's generator has fixed octave counts: a node samples the
    // same heights as its parent, only more densely, so coasts and lakes stay put as nodes split.
    let finest = FINEST_FEATURE_M;
    // `u, v` may lie a sample past the face's edge (the outer ring for the normals, along `dir`).
    let rock_at = |u: f64, v: f64, dir: DVec3| -> f64 {
        if let Some((gk, tile, h_ref, metres)) = &generated {
            // SE's own heights: below their finest level its tiles are only interpolated. Their
            // border (`GEN_BORDER`) holds the heights past the face's edge: clamped there, the outer
            // ring stood a step out at the edge's height and halved the slope along the cube's edges.
            let (gu, gv, gs) = gk.uv_rect();
            return (tile.sample((u - gu) / gs, (v - gv) / gs) - h_ref) * metres;
        }
        let (u, v) = (u.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
        match &height {
            Some((anc, tile)) => {
                let (au, av, asz) = anc.uv_rect();
                let base = surface.height_m(tile.sample((u - au) / asz, (v - av) / asz));
                let rough = 1.0 + (base / 2500.0).clamp(0.0, 3.0);
                let detail = detail_height(&proc, dir, data_scale.unwrap_or(4000.0), finest, rough);
                if ocean {
                    // The detail (hundreds of metres) would raise shallow seas into islands and sink
                    // coastal plains into ponds: it fades out towards sea level, and never moves
                    // ground across it, so the coast stays where the data has it.
                    let k = (base.abs() / 300.0).min(1.0);
                    let h = base + detail * k * k;
                    if base < 0.0 { h.min(base * 0.25) } else { h.max(base * 0.25) }
                } else {
                    base + detail
                }
            }
            None if proc.kind.is_giant() => 0.0,
            None => {
                let base_scale = (radius / 1500.0).max(200.0);
                proc.height_m_lod(dir, finest) + detail_height(&proc, dir, base_scale, finest, 1.0)
            }
        }
    };
    // Only an authored glow map has surveyed lake floors. Generated lava
    // is a material on the original relief, including at the coastline.
    let h_at = |u: f64, v: f64, dir: DVec3| {
        let raw = rock_at(u, v, dir);
        if ocean && raw <= 0.0 { raw } else { pools.map_or(raw, |p| p.height(key.face, u, v, raw)) }
    };
    // Keep roads and structures clear without feeding a settlement mask
    // back into the lava colour or the sea level channel.
    let setback = ceiling.filter(|_| settled).and_then(|limit| {
        let parents: Vec<_> = regions.iter().filter_map(|(k, grid)| {
            setback::regional(grid, *k, limit, gen_ref(&proc), proc.bump_m)
        }).collect();
        setback::Mask::build(key.uv_rect(), &parents, |u, v| {
            let dir = if generated.is_some() { DVec3::ZERO } else { key.face.uv_to_dir(u, v) };
            rock_at(u, v, dir) < limit
        })
    });
    let restricted = |u: f64, v: f64| setback.as_ref().is_some_and(|m| m.sample((u - u0) / size, (v - v0) / size) < 0.5);
    // The towns' roads levelled into the ground (road_level.rs) on nodes fine enough to show them, in
    // the normal maps of nodes a little coarser; the parent's heights for the geomorph by the parent's
    // own rule, so a node morphs into exactly the surface its parent drew.
    let spacing = radius * std::f64::consts::FRAC_PI_2 * size / (GRID - 1) as f64;
    let node_roads = roads.as_ref().filter(|_| spacing <= crate::road_level::LEVEL_NORMALS_SPACING_M).and_then(|r| r.node(key, &vfs));
    let parent_roads = roads
        .as_ref()
        .filter(|_| 2.0 * spacing <= crate::road_level::LEVEL_SPACING_M)
        .and_then(|r| key.parent().and_then(|p| r.node(p, &vfs)));
    let levelled = |r: &Option<crate::road_level::NodeRoads>, u: f64, v: f64, dir: DVec3| -> f64 {
        let h = h_at(u, v, dir);
        if restricted(u, v) { h } else { r.as_ref().map_or(h, |r| r.level(u, v, dir, h, &h_at)) }
    };
    let h_node = |u: f64, v: f64, dir: DVec3| -> f64 {
        if spacing <= crate::road_level::LEVEL_SPACING_M { levelled(&node_roads, u, v, dir) } else { h_at(u, v, dir) }
    };
    let h_parent = |u: f64, v: f64, dir: DVec3| -> f64 { levelled(&parent_roads, u, v, dir) };
    // Position and true height. The ground keeps the seabed; an ocean's surface is a separate
    // mesh at sea level (SE's ocean sphere), below.
    let pos_at = |i: f64, j: f64| -> (DVec3, f64) {
        let u = u0 + size * i / (GRID - 1) as f64;
        let v = v0 + size * j / (GRID - 1) as f64;
        let dir = key.face.uv_to_dir(u, v);
        let h = h_node(u, v, dir);
        (dir * (radius + h), h)
    };
    let mut dirs: Vec<[f32; 3]> = Vec::with_capacity(GRID * GRID + 4 * GRID);
    let mut heights: Vec<f32> = Vec::with_capacity(GRID * GRID + 4 * GRID);
    // Extended grid for normals.
    let n_ext = GRID + 2;
    let mut ext = Vec::with_capacity(n_ext * n_ext);
    for j in 0..n_ext {
        for i in 0..n_ext {
            ext.push(pos_at(i as f64 - 1.0, j as f64 - 1.0));
        }
    }
    let at = |i: usize, j: usize| ext[(j + 1) * n_ext + (i + 1)].0;
    let edge_m = radius * std::f64::consts::FRAC_PI_2 * size;
    let skirt = edge_m * 0.03 + 20.0;
    let mut positions = Vec::with_capacity(GRID * GRID + 4 * GRID);
    let mut normals = Vec::with_capacity(GRID * GRID + 4 * GRID);
    let mut uvs = Vec::with_capacity(GRID * GRID + 4 * GRID);
    for j in 0..GRID {
        for i in 0..GRID {
            let p = at(i, j);
            let dx = ext[(j + 1) * n_ext + (i + 2)].0 - ext[(j + 1) * n_ext + i].0;
            let dy = ext[(j + 2) * n_ext + (i + 1)].0 - ext[j * n_ext + (i + 1)].0;
            let mut n = dy.cross(dx).normalize_or(p.normalize());
            if n.dot(p) < 0.0 {
                n = -n;
            }
            positions.push((p - center).as_vec3().to_array());
            normals.push(n.as_vec3().to_array());
            uvs.push([i as f32 / (GRID - 1) as f32, j as f32 / (GRID - 1) as f32]);
            heights.push(ext[(j + 1) * n_ext + (i + 1)].1 as f32);
            dirs.push(p.normalize().as_vec3().to_array());
        }
    }
    // Deposit on the actual height grid so collision, plants, props and shadows
    // see the same snowbank. Skirts and the ocean still use the unmodified radial.
    let snow = snow.and_then(|climate| {
        if ocean && heights.iter().all(|h| *h <= 0.0) { return None; }
        let mask = snow::Maps::read(key, &layers, &caches, &vfs);
        climate.settle(key, &mask, &mut positions, &mut normals, &mut heights, |u, v, _| {
            pools.map_or(0.0, |p| p.heat(key.face, u, v))
        })
    });
    // The parent's surface at each vertex: its own vertices (every other one of ours)
    // coarser detail) and, between them, the midpoints of its straight edges and diagonals.
    let nc = (GRID - 1) / 2 + 3;
    let coarse: Vec<(DVec3, f64)> = if key.level == 0 {
        Vec::new()
    } else {
        (0..nc * nc)
            .map(|k| {
                let (i, j) = (2.0 * (k % nc) as f64 - 2.0, 2.0 * (k / nc) as f64 - 2.0);
                let u = u0 + size * i / (GRID - 1) as f64;
                let v = v0 + size * j / (GRID - 1) as f64;
                let dir = key.face.uv_to_dir(u, v);
                let h = h_parent(u, v, dir);
                (dir * (radius + h), h)
            })
            .collect()
    };
    let parent_at = |i: usize, j: usize| -> (DVec3, f64) {
        let c = |a: usize, b: usize| coarse[(b + 1) * nc + (a + 1)];
        let mid = |x: (DVec3, f64), y: (DVec3, f64)| ((x.0 + y.0) * 0.5, (x.1 + y.1) * 0.5);
        let (a, b) = (i / 2, j / 2);
        match (i % 2, j % 2) {
            (0, 0) => c(a, b),
            (1, 0) => mid(c(a, b), c(a + 1, b)),
            (0, 1) => mid(c(a, b), c(a, b + 1)),
            // The parent splits its cells along the (x+1, y)-(x, y+1) diagonal.
            _ => mid(c(a + 1, b), c(a, b + 1)),
        }
    };
    let mut morph: Vec<[f32; 4]> = Vec::with_capacity(GRID * GRID + 4 * GRID);
    for j in 0..GRID {
        for i in 0..GRID {
            if coarse.is_empty() {
                morph.push([0.0; 4]);
            } else {
                let (pc, hc) = parent_at(i, j);
                let (p, h) = ext[(j + 1) * n_ext + (i + 1)];
                morph.push([(pc.x - p.x) as f32, (pc.y - p.y) as f32, (pc.z - p.z) as f32, (hc - h) as f32]);
            }
        }
    }
    // Normal map: the surface at four times the mesh's resolution (SE: 256 texels on 33 vertices),
    // so relief finer than the mesh still shades from afar and a split changes little.
    // Alpha holds the height near sea level (`SHORE_CODE_M`), so the shader finds the coast per
    // pixel, as SE's `step(height, seaLevel)` on its height tile does, not along mesh triangles.
    let hot = pools.is_some_and(|p| p.hot_patch(key))
        || ceiling.is_some_and(|limit| heights.iter().take(GRID * GRID).any(|&h| f64::from(h) < limit));
    let normals_img = {
        let n = NORMAL_RES;
        let ne = n + 2;
        let pts: Vec<(DVec3, f64)> = (0..ne * ne)
            .map(|k| {
                let (i, j) = ((k % ne) as f64 - 1.0, (k / ne) as f64 - 1.0);
                let u = u0 + size * i / (n - 1) as f64;
                let v = v0 + size * j / (n - 1) as f64;
                let dir = key.face.uv_to_dir(u, v);
                let h = levelled(&node_roads, u, v, dir);
                (dir * (radius + h), h)
            })
            .collect();
        let mut data = Vec::with_capacity(n * n * 4);
        for j in 0..n {
            for i in 0..n {
                let (p, h) = pts[(j + 1) * ne + i + 1];
                let dx = pts[(j + 1) * ne + i + 2].0 - pts[(j + 1) * ne + i].0;
                let dy = pts[(j + 2) * ne + i + 1].0 - pts[j * ne + i + 1].0;
                let mut nn = dy.cross(dx).normalize_or(p.normalize());
                if nn.dot(p) < 0.0 {
                    nn = -nn;
                }
                data.extend(encode_normal_offset(nn, p.normalize()));
                let shore = (0.5 + 0.5 * (h / SHORE_CODE_M).tanh()) as f32;
                data.push((shore * 255.0).round() as u8);
            }
        }
        let (all, levels) = with_mips(data, n);
        let mut image = Image::new(
            Extent3d { width: n as u32, height: n as u32, depth_or_array_layers: 1 },
            TextureDimension::D2,
            all[..n * n * 4].to_vec(),
            TextureFormat::Rgba8Unorm,
            RenderAssetUsages::RENDER_WORLD,
        );
        image.data = Some(all);
        image.texture_descriptor.mip_level_count = levels;
        // Mipmapped and anisotropic, as SE's tiles (`MipmapsLand`, `AnisotropyLevel 16`).
        image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: ImageAddressMode::ClampToEdge,
            address_mode_v: ImageAddressMode::ClampToEdge,
            mag_filter: ImageFilterMode::Linear,
            min_filter: ImageFilterMode::Linear,
            mipmap_filter: ImageFilterMode::Linear,
            anisotropy_clamp: 16,
            ..default()
        });
        image
    };
    let mut indices: Vec<u32> = Vec::with_capacity((GRID - 1) * (GRID - 1) * 6 + (GRID - 1) * 48);
    let idx = |i: usize, j: usize| (j * GRID + i) as u32;
    for j in 0..GRID - 1 {
        for i in 0..GRID - 1 {
            let (a, b, c, d) = (idx(i, j), idx(i + 1, j), idx(i, j + 1), idx(i + 1, j + 1));
            indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
    // Skirts along the four edges (walk each edge, duplicate vertices pushed down).
    let edges: [Vec<(usize, usize)>; 4] = [
        (0..GRID).map(|i| (i, 0)).collect(),
        (0..GRID).map(|j| (GRID - 1, j)).collect(),
        (0..GRID).rev().map(|i| (i, GRID - 1)).collect(),
        (0..GRID).rev().map(|j| (0, j)).collect(),
    ];
    for edge in &edges {
        let base = positions.len() as u32;
        for &(i, j) in edge {
            let p = center + Vec3::from_array(positions[j * GRID + i]).as_dvec3();
            let down = p - p.normalize() * skirt;
            positions.push((down - center).as_vec3().to_array());
            normals.push(normals[(j * GRID + i) as usize]);
            uvs.push(uvs[(j * GRID + i) as usize]);
            heights.push(heights[(j * GRID + i) as usize]);
            dirs.push(dirs[(j * GRID + i) as usize]);
            morph.push(morph[j * GRID + i]);
        }
        for k in 0..edge.len() - 1 {
            let (i0, j0) = edge[k];
            let (i1, j1) = edge[k + 1];
            let (t0, t1) = (idx(i0, j0), idx(i1, j1));
            let (s0, s1) = (base + k as u32, base + k as u32 + 1);
            // Edges walk clockwise around the patch as seen from outside, so the
            // skirt faces outward with this winding; both sides are cheap anyway.
            indices.extend_from_slice(&[t0, t1, s0, s0, t1, s1, t0, s0, t1, s0, s1, t1]);
        }
    }
    let grid_heights = heights[..GRID * GRID].to_vec();
    // The sea surface over this node, where any of it lies below sea level: the grid moved to
    // the sphere, keeping the seabed height for the depth. Instead of skirts (walls that showed
    // from just under the surface) each edge gets a flange: one more row of the grid, continued
    // along the sphere over the neighbour and a hair below it, which covers the crack between
    // a coarser neighbour's straight edge and the sphere from above and below.
    // Keep a narrow dynamic coast available for tides, run-up and wave crests.
    let water = (ocean && grid_heights.iter().any(|&h| h < crate::ocean::SHELF_M as f32)).then(|| {
        let seg = edge_m / (GRID - 1) as f64;
        let drop = seg * 1e-4;
        // Keep sub-metre precision. Rounding a unit direction to f32 before
        // multiplying by the planet radius can move it by an entire wave.
        let sea = |k: usize| key.face.uv_to_dir(
            u0 + size * (k % GRID) as f64 / (GRID - 1) as f64,
            v0 + size * (k / GRID) as f64 / (GRID - 1) as f64,
        );
        let mut wp: Vec<[f32; 3]> = (0..GRID * GRID).map(|k| (sea(k) * radius - center).as_vec3().to_array()).collect();
        let mut wn: Vec<[f32; 3]> = dirs[..GRID * GRID].to_vec();
        let mut wu: Vec<[f32; 2]> = uvs[..GRID * GRID].to_vec();
        let mut wh: Vec<f32> = grid_heights.clone();
        let mut wd: Vec<[f32; 3]> = dirs[..GRID * GRID].to_vec();
        let mut wi: Vec<u32> = indices[..(GRID - 1) * (GRID - 1) * 6].to_vec();
        for (e, edge) in edges.iter().enumerate() {
            let base = wp.len() as u32;
            for &(i, j) in edge {
                let k = j * GRID + i;
                // The grid point one row inside, mirrored through the edge.
                let k_in = match e {
                    0 => GRID + i,
                    1 => j * GRID + GRID - 2,
                    2 => (GRID - 2) * GRID + i,
                    _ => j * GRID + 1,
                };
                let out = (sea(k) * 2.0 - sea(k_in)).normalize();
                wp.push((out * (radius - drop) - center).as_vec3().to_array());
                wn.push(out.as_vec3().to_array());
                wu.push([wu[k][0] * 2.0 - wu[k_in][0], wu[k][1] * 2.0 - wu[k_in][1]]);
                wh.push(wh[k] * 2.0 - wh[k_in]);
                wd.push(out.as_vec3().to_array());
            }
            for k in 0..edge.len() - 1 {
                let (t0, t1) = (idx(edge[k].0, edge[k].1), idx(edge[k + 1].0, edge[k + 1].1));
                let (s0, s1) = (base + k as u32, base + k as u32 + 1);
                wi.extend_from_slice(&[t0, t1, s0, s0, t1, s1]);
            }
        }
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, wp)
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, wn)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, wu)
            .with_inserted_attribute(ATTRIBUTE_HEIGHT, wh)
            .with_inserted_attribute(ATTRIBUTE_MORPH, vec![[0.0f32; 4]; wd.len()])
            .with_inserted_attribute(ATTRIBUTE_BODY_DIR, wd)
            .with_inserted_indices(Indices::U32(wi))
    });
    if let Some(cover) = snow.as_ref() {
        // On the ground only. Sea vertices above still need unit directions.
        for (d, uv) in dirs.iter_mut().zip(&uvs) {
            let index = |v: f32| (v * (GRID - 1) as f32).round() as usize;
            *d = snow::vertex_data(cover[index(uv[1]) * GRID + index(uv[0])], 0.0);
        }
    }
    // Draw the walls after their own grid. terrain/order.rs also puts any
    // nearer neighbour first so it can hide the walls before they are shaded.
    let mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
        .with_inserted_attribute(ATTRIBUTE_HEIGHT, heights)
        .with_inserted_attribute(ATTRIBUTE_BODY_DIR, dirs)
        .with_inserted_attribute(ATTRIBUTE_MORPH, morph)
        .with_inserted_indices(Indices::U32(indices));
    let cloud = cloud_patches(key, cloud_radii);
    let decoded = decode_tiles(&vfs, textures);
    debug!("node {key:?} built in {:.1} ms", started.elapsed().as_secs_f64() * 1e3);
    NodeBuild {
        hot,
        snow: snow.map(|v| snow::Grid::new(v, radius * size * std::f64::consts::FRAC_PI_2)),
        setback,
        mesh,
        grid_heights,
        water,
        cloud,
        center,
        textures: decoded,
        normals: normals_img,
    }
}

/// A node's ground patch (its sea surface, if any, is a child entity). Its materials are never
/// changed after the build: the lighting is in the node's [`PatchLight`].
#[derive(Component)]
pub struct TerrainNode;

#[derive(Component)]
pub struct CloudNode {
    /// Index into `Terrain::clouds`.
    pub layer: usize,
}

/// A patch rigidly attached to a body: centre in body frame (meters, at the body's catalog size).
#[derive(Component)]
pub struct BodyAttached {
    pub body: Entity,
    pub center: DVec3,
    /// A model's part (`body_models.rs`): its metres a mesh unit at the body's catalog size, drawn without the
    /// ellipsoid. `None`: the ground's nodes and cloud shells, drawn on the body's ellipsoid.
    pub model_m: Option<f64>,
}

/// A node's sea surface (SE's 3D water mesh, water.glsl), a child of its ground node; `extent_m`
/// bounds the node's reach from its centre.
#[derive(Component)]
pub struct SeaPatch {
    extent_m: f64,
    detail_m: f32,
    coarse: Handle<Mesh>,
}

/// SE's WaterVisibilityHeight (config variable, default 10 km; not in main-def.cfg).
const WATER_VISIBILITY_HEIGHT_M: f64 = 10_000.0;

/// How far from the camera SE draws its 3D water, 2 / WaterParams.z (FUN_1404acdd0): 200 km from sea
/// level down to 2 km at WaterVisibilityHeight and above; past it the ground pass draws a flat sea.
/// `None` (everywhere) from under water (1 / (2 R)) and on Oceanic and Superoceanic worlds
/// (volatiles class 4, 5: 0). `alt_m` is the camera's height above sea level.
pub fn water_reach_m(alt_m: f64, volq: i32) -> Option<f64> {
    if volq == 4 || volq == 5 || alt_m <= 0.0 {
        return None;
    }
    let t = (alt_m / WATER_VISIBILITY_HEIGHT_M).min(1.0);
    Some(2.0 * (100.0 - 99.0 * t) * 1000.0)
}

/// Hides the sea patches SE would not draw (beyond [`water_reach_m`]); their water is the ground
/// pass's flat sea there.
fn cull_sea_patches(
    cam: Res<FlyCamera>,
    grids: Res<water_grid::Grids>,
    bodies: Query<(&SystemBody, &Terrain)>,
    nodes: Query<&BodyAttached, Allow<Disabled>>,
    mut seas: Query<(&SeaPatch, &ChildOf, &mut Visibility, &mut Mesh3d), Allow<Disabled>>,
) {
    for (sea, parent, mut vis, mut mesh) in &mut seas {
        let Ok(node) = nodes.get(parent.parent()) else { continue };
        let Ok((body, terrain)) = bodies.get(node.body) else { continue };
        let cam_body = body.from_drawn(body.orient.inverse() * cam.pos.delta_m(body.pos));
        let reach = water_reach_m(cam_body.length() - terrain.radius, terrain.surf_gen.classes.volq);
        let range_m = (cam_body - node.center).length();
        let near = reach.is_none_or(|r| range_m - sea.extent_m < r);
        if near && sea.detail_m > 0. {
            let weight = terrain.sea.as_deref().map_or(0., |s| s.mesh_detail);
            let target = grids.choose(sea, range_m, weight);
            if mesh.0 != *target {
                mesh.0 = target.clone();
            }
        }
        vis.set_if_neq(if near { Visibility::Inherited } else { Visibility::Hidden });
    }
}

/// The road levelling's context (road_level.rs) for a body whose civilization builds streets (level 2
/// and up), by planet.wesl's two paths: a generated planet's settlement field (no colour map) and a
/// map body's lights (Earth). `SE_ROAD_LEVEL=0` turns it off.
fn road_ctx(terrain: &Terrain, layers: &TerrainLayers, caches: &TileCaches) -> Option<crate::road_level::RoadCtx> {
    // (`SE_ROAD_LEVEL=0`: the roads lie as the ground does, for comparisons.)
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *OFF.get_or_init(|| std::env::var("SE_ROAD_LEVEL").is_ok_and(|v| v == "0")) {
        return None;
    }
    town_source(terrain, layers, caches)
}

/// Where a body's towns of streets are (level 2 and up), by planet.wesl's two paths.
fn town_source(terrain: &Terrain, layers: &TerrainLayers, caches: &TileCaches) -> Option<crate::road_level::RoadCtx> {
    use crate::road_level::{RoadCtx, TownSource};
    use se_core::procgen::city_roads;
    let (level, seed) = terrain.civ?;
    if level < 2 {
        return None;
    }
    let culture = se_core::procgen::civilization::culture(seed, level);
    let generated = layers.color.is_none();
    let towns = if generated {
        let (lo, span) = ground_range(&terrain.proc, &terrain.surface);
        TownSource::Field {
            lo,
            span,
            sea: terrain.has_ocean || layers.water.is_some(),
            coast: culture.coast,
            test: if crate::scatter::city_test() { 1.0 } else { 0.0 },
            airless: terrain.domes,
            fert_min: if terrain.biome.is_some_and(|b| b.flags.x > 0.5) { 0.3 } else { 1.0 },
        }
    } else {
        TownSource::Lights { lights: layers.lights.clone()?, water: layers.water.clone(), cache: caches.lums.clone() }
    };
    Some(RoadCtx {
        layout_seed: city_roads::layout_seed(seed),
        field_seed: city_roads::field_seed(seed),
        level: level as u32,
        spread: if generated { culture.grid_turn } else { 0.35 },
        radius: terrain.radius,
        coast: terrain.has_ocean.then(|| terrain.sea.as_deref()
            .and_then(crate::ocean::State::banks).cloned().unwrap_or_default()),
        towns,
    })
}

/// Layer rect for a node: (ancestor key, uniform rect).
fn layer_rect(layer: Option<&TileLayer>, key: TileKey) -> (Option<String>, Vec4) {
    match layer {
        Some(l) => {
            let anc = l.source(key);
            let (u, v, s) = key.rect_in(anc);
            (Some(l.tile_path(anc)), Vec4::new(u as f32, v as f32, s as f32, 1.0))
        }
        None => (None, Vec4::ZERO),
    }
}

/// Height range (m above the reference radius) of a node's ground, or of its nearest loaded
/// ancestor's (a node not built yet lies about within its parent's range).
/// SE's generated height (0..1 of `BumpHeight`) at the reference radius: `BumpOffset / BumpHeight`,
/// where `BumpOffset` is the ocean's height, and 0 without one (FUN_1405057e0 sets it; the renderer,
/// FUN_1404ae4a0, puts height 0 at `R - BumpOffset`). So the ground of a dry world or an asteroid
/// rises from the radius, and sea level is the radius of an ocean world.
/// [`Terrain::ground_range_m`] from the body's surface: SE's generated ground spans `bump_m` from its
/// sea's reference down; a catalog surface its BumpHeight from -BumpOffset.
fn ground_range(proc: &ProcSurface, surface: &SurfaceParams) -> (f32, f32) {
    let (lo, span) = if proc.se.is_some() {
        (-gen_ref(proc) * proc.bump_m as f64, proc.bump_m as f64)
    } else {
        (-surface.bump_offset_km * 1000.0, surface.bump_height_km * 1000.0)
    };
    (lo as f32, span.max(100.0) as f32)
}

fn gen_ref(proc: &ProcSurface) -> f64 {
    match &proc.se {
        Some(g) if proc.ocean_fraction > 0.0 => g.v(se_core::surface_gen::SEA_LEVEL) as f64,
        _ => 0.0,
    }
}

/// Deepest level SE's generator is asked for: grid steps of at least 2 m (its point is an f32 unit
/// vector, good to about half a metre on an Earth-sized world). Deeper nodes interpolate it.
fn gen_max_level(radius: f64) -> u8 {
    let steps = radius * std::f64::consts::FRAC_PI_2 / (crate::terrain_gen::GEN_SPAN * 2.0);
    (steps.max(1.0).log2().floor() as u8).min(MAX_GEOM_LEVEL)
}

/// The grid of node `key` for SE's generator `g`: `GEN_N` samples a side, `GEN_BORDER` beyond the
/// node's edges, as unit-cube points (the port's cube is SE's: its tiles load on it).
fn gen_params(key: TileKey, se: &[[f32; 4]; 20], g: u32) -> crate::terrain_gen::TgParams {
    let (u0, v0, size) = key.uv_rect();
    let step = size / crate::terrain_gen::GEN_SPAN;
    let b = crate::terrain_gen::GEN_BORDER * step;
    let c = |u: f64, v: f64| key.face.uv_to_cube(u, v);
    let origin = c(u0 - b, v0 - b);
    let du = c(u0 + step, v0) - c(u0, v0);
    let dv = c(u0, v0 + step) - c(u0, v0);
    crate::terrain_gen::TgParams::new(
        se,
        origin.as_vec3().extend(crate::terrain_gen::GEN_N as f32),
        du.as_vec3().extend(0.0),
        dv.as_vec3().extend(g as f32),
    )
}

fn height_range(t: &Terrain, key: TileKey) -> (f64, f64) {
    let mut k = Some(key);
    while let Some(c) = k {
        if let Some(&(lo, hi)) = t.node_hrange.get(&c) {
            return (lo as f64, if t.has_ocean && lo < 0.0 { hi.max(0.0) } else { hi } as f64);
        }
        k = c.parent();
    }
    (0.0, 0.0)
}

/// `scale` is the graphics quality's factor (`graphics::TerrainQuality`, SE's `LandLOD`);
/// `hrange` the node's ground heights ([`height_range`]); `dir` its centre direction.
fn wants_split(key: TileKey, dir: DVec3, radius: f64, cam_body: DVec3, scale: f64, hrange: (f64, f64), focus: water_grid::Focus) -> bool {
    if key.level >= MAX_GEOM_LEVEL {
        return false;
    }
    let edge = radius * std::f64::consts::FRAC_PI_2 / (1u64 << key.level) as f64;
    // The patch at the height of its ground nearest the camera's: measured on the reference sphere,
    // high ground (Mars's highlands, 500 m up at 0 N 82 E) left the camera hundreds of metres from
    // every patch, and the ones under it stopped splitting at a few hundred metres, a blurry half
    // of the view beside sharp ones.
    let h = (cam_body.length() - radius).clamp(hrange.0, hrange.1.max(hrange.0));
    let center = dir * (radius + h);
    // Distance to the patch, approximated by distance to centre minus its half diagonal.
    let d = focus.range(center - cam_body) - edge * 0.7;
    d < edge * SPLIT_DISTANCE * scale
}

/// A node material's `soil_tile.w`: the split distance in node edges at quality `scale`, for the
/// geomorph (0 on the roots, which do not morph).
pub(crate) fn node_split(level: u8, scale: f64) -> f32 {
    if level == 0 { 0.0 } else { (SPLIT_DISTANCE * scale) as f32 }
}

/// A node's vertex positions as `build_node` makes them (`dir * (radius + h) - centre`, worked
/// out in f64, body frame on the sphere) with the height in w, from its height grid. A collision's
/// dent is not in them: the shaders add it to these as to the mesh's (planet.wesl `vertex`,
/// scatter.wesl `drawn_vertex`, both through `usim/surface/dent.wesl`).
pub(crate) fn node_vertices(key: TileKey, radius: f64, grid: &[f32]) -> Vec<[f32; 4]> {
    let (u0, v0, size) = key.uv_rect();
    let center = key.center_dir() * radius;
    let mut out = Vec::with_capacity(crate::scatter::PAGE_VERTS as usize);
    for j in 0..GRID {
        for i in 0..GRID {
            let u = u0 + size * i as f64 / (GRID - 1) as f64;
            let v = v0 + size * j as f64 / (GRID - 1) as f64;
            let h = grid[j * GRID + i] as f64;
            let p = key.face.uv_to_dir(u, v) * (radius + h) - center;
            out.push([p.x as f32, p.y as f32, p.z as f32, h as f32]);
        }
    }
    out
}

/// Whether node `key` lies wholly past the horizon: ground no lower than `floor` (radius) hides
/// everything up to `top` beyond it. Measured from the lowest ground, the test holds down to the
/// surface; it used to be dropped within 0.01 % of the reference radius (638 m on Earth), and
/// every node on the far side became wanted at once, the terrain falling back to coarse nodes
/// until they loaded and the camera, pushed up by the coarse ground, flickering across the line.
/// `gap` is the node's [`Horizon::gap`].
fn beyond_horizon(gap: f64) -> bool {
    gap > 0.0
}

/// The camera's horizon for [`select`]'s walk, worked out once (it depends only on the camera and
/// the terrain's radii, which the walk does not change).
struct Horizon {
    /// The camera's direction from the centre, `None` at the centre (everything may show).
    cam_dir: Option<DVec3>,
    /// Arc from below the camera to the horizon of the lowest ground, plus on to where the
    /// highest ground (or cloud top) rises over it.
    arc: f64,
}

impl Horizon {
    fn new(cam_body: DVec3, top: f64, floor: f64) -> Self {
        let rc = cam_body.length();
        if rc <= 0.0 {
            return Self { cam_dir: None, arc: 0.0 };
        }
        let r0 = floor.min(rc);
        let arc = (r0 / rc).clamp(-1.0, 1.0).acos() + (r0 / top.max(r0)).clamp(-1.0, 1.0).acos();
        Self { cam_dir: Some(cam_body.normalize()), arc }
    }

    /// How far node `key` (centre direction `dir`) lies past the horizon (radians of arc;
    /// negative when some of it may show).
    fn gap(&self, key: TileKey, dir: DVec3) -> f64 {
        let Some(cam_dir) = self.cam_dir else { return -1.0 };
        let ang = cam_dir.dot(dir).clamp(-1.0, 1.0).acos();
        ang - (self.arc + node_angle(key.level) + 0.01)
    }
}

/// Angular radius (generous) of a node at `level`.
fn node_angle(level: u8) -> f64 {
    std::f64::consts::FRAC_PI_4 * 1.5 / (1u64 << level) as f64
}

#[allow(clippy::too_many_arguments)]
fn update_terrain(
    mut commands: Commands,
    data: Res<SeData>,
    cam: Res<FlyCamera>,
    caches: Res<TileCaches>,
    defaults: Option<Res<DefaultTextures>>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<PlanetMaterial>>,
    mut cloud_mats: ResMut<Assets<CloudMaterial>>,
    mut bodies: Query<(Entity, &SystemBody, &BodyLighting, &mut Terrain, Option<&crate::eclipse::EclipseCasters>)>,
    (ambient, emission, water_display, switches, volumetric, cloud_assets, pipes, scatter, splash): (
        Res<crate::system::AmbientLighting>,
        Res<SelfEmission>,
        Res<WaterDisplay>,
        Res<crate::switches::RenderSwitches>,
        Res<crate::volumetric_clouds::VolumetricClouds>,
        Option<Res<crate::volumetric_clouds::CloudShadowAssets>>,
        Res<crate::pipeline_watch::GroundPipelines>,
        Option<Res<crate::scatter::Scatter>>,
        Option<Res<crate::splash::Splash>>,
    ),
    clouds_q: Query<&CloudNode, Allow<Disabled>>,
    mut vis_q: Query<(&mut Visibility, Has<Disabled>), (Or<(With<TerrainNode>, With<CloudNode>)>, Allow<Disabled>)>,
    rings: Query<&crate::rings::Rings>,
    (ring_mats, surface_tex, quality, mut tgen, mut gen_queue, mut shader_buffers, time, memory, mut tick, children, surface_draw): (
        Res<Assets<crate::rings::RingMaterial>>,
        Option<Res<SurfaceTextures>>,
        Res<crate::graphics::TerrainQuality>,
        ResMut<crate::terrain_gen::TerrainGen>,
        ResMut<crate::terrain_gen::GenQueue>,
        ResMut<Assets<bevy::render::storage::ShaderBuffer>>,
        Res<crate::universe::SimTime>,
        Res<crate::memory::MemoryLimits>,
        Local<u32>,
        Query<&Children, Allow<Disabled>>,
        Res<crate::throw::SurfaceDraw>,
    ),
) {
    let (Some(defaults), Some(surface_tex), Some(cloud_assets)) = (defaults, surface_tex, cloud_assets) else { return };
    let gradients = defaults.gradients.as_ref().and_then(|g| g.ready_texture());
    let cloud_noise = gradients.unwrap_or(&defaults.noise3d);
    let mut in_flight: usize = bodies.iter().map(|(_, _, _, t, _)| t.loading.len()).sum();
    // Tiles started this frame, over all bodies (SE's `MaxTilesPerFrame`).
    // The first scene is hidden by the loading screen. Fill the existing
    // worker slots there, then honour the normal frame limit during play.
    let requests_per_frame = if splash.is_some_and(|s| s.covering()) { MAX_IN_FLIGHT } else { quality.tiles_per_frame };
    let mut started = 0usize;
    for (body_entity, body, light, mut terrain, casters) in &mut bodies {
        let resolved = body.px_radius > 0.5 && !terrain.suspended;
        // A system can have thousands of subpixel moons and asteroids. After
        // the frame that hides their patches and drains their jobs there is
        // no light page, ring shadow or tile state left to update.
        if !resolved && terrain.biome_chosen && !terrain.body_light_fresh && terrain.loading_nodes() == 0
            && terrain.vis_inputs.is_none() && terrain.drawn.is_empty() && terrain.visible.is_empty()
        {
            if !terrain.nodes.is_empty() {
                terrain.frame += 1; // keep cached tiles ageing for eviction
            }
            continue;
        }
        // SE's EclipseCasters per light (eclipse.rs), none with the eclipses switch off.
        terrain.casters = casters.filter(|_| switches.eclipses).map_or_else(Default::default, |c| c.lights);
        let terrain = &mut *terrain;
        if !terrain.biome_chosen {
            terrain.biome_chosen = true;
            let giant = terrain.giant();
            if let ObjectRef::Body(i) = body.obj {
                let cat = &data.catalog;
                let mut info = crate::surface_tex::body_info(
                    cat,
                    &cat.bodies[i as usize],
                    terrain.proc.temperature_k,
                    terrain.atmosphere.is_some(),
                    terrain.has_ocean,
                );
                // SE's choice: generated SurfStyle, SE classes, SE's star temperature.
                info.surf_style = terrain.surf_gen.surf_style() as f64;
                info.se = Some(terrain.surf_gen.classes);
                info.sun_temp = Some(se_core::surface_gen::preset_sun_temp(cat, i as usize));
                debug!(
                    "surface of {}: preset {:?}, SurfStyle {:.4}, classes {:?}",
                    info.name,
                    surface_tex.preset_file(&info),
                    info.surf_style,
                    terrain.surf_gen.classes
                );
                terrain.biome = if giant { surface_tex.giant_uniform(&info, &terrain.surf_gen) } else { surface_tex.biome_uniform(&info) };
                let (deep, fog) = surface_tex.ocean_palette(&info);
                terrain.water_color = Vec3::from_array(deep);
                terrain.water_fog = Vec4::from_array(fog);
                if let (Some(u), true, false) = (terrain.biome.as_mut(), terrain.proc.se.is_some(), giant) {
                    u.climate = crate::surface_tex::climate_uniform(&terrain.surf_gen, terrain.proc.bump_m, terrain.proc.ocean_fraction > 0.0, terrain.tidal_lock);
                }
            }
        }
        terrain.frame += 1;
        let frame = terrain.frame;
        // The body's rings, for their shadow on the surface.
        let ring = rings
            .iter()
            .find(|r| r.body == body_entity)
            .and_then(|r| ring_mats.get(&r.material))
            .map(|m| (m.texture.clone(), m.u.geom.truncate().extend(if m.u.params.z > 0.5 { 1.0 } else { 0.5 })));
        // SE's rings winter: `RingsWinter` x MeanRadius / R (the ring's inner and outer radius here
        // are in planet radii; MeanRadius is taken as their middle).
        let winter = match (&ring, terrain.surface.rings_winter) {
            (Some((_, g)), Some(w)) => (w * 0.5 * (g.x + g.y) as f64) as f32,
            _ => 0.0,
        };
        let ring_normal = (body.orient * DVec3::Y).as_vec3().extend(winter);
        // Poll finished builds.
        let shadow = terrain.layers.as_ref().and_then(|l| terrain.shadow_clouds(l));
        let thermal = thermal_uniform(terrain, light);
        // A near snow grid and the distant shader can be visible at the
        // same time. Pass one temperature to both, even on a runtime body.
        let surface_k = body.temperature_k.filter(|v| v.is_finite() && *v > 0.)
            .unwrap_or_else(|| terrain.proc.mean_temperature(None));
        let snow_climate = snow::Climate::for_body(terrain, body, light, surface_k);
        let keys = terrain.loading.clone();
        let glow_atmo_u = terrain.glow_atmo(emission.scale()).extend(terrain.last_street);
        let setup_start = std::time::Instant::now();
        for key in keys {
            if quality.time_budget_ms.is_some_and(|ms| setup_start.elapsed().as_secs_f32() * 1000.0 >= ms) {
                break;
            }
            let slot = terrain.nodes.get_mut(&key).unwrap();
            let NodeState::Loading(task) = &mut slot.state else { continue };
            let Some(build) = check_ready(task) else { continue };
            terrain.loading.retain(|k| *k != key);
            in_flight = in_flight.saturating_sub(1);
            let layers = terrain.layers.clone().unwrap();
            let mut tex_cache = caches.textures.lock().unwrap();
            for t in build.textures {
                if !tex_cache.contains_key(&t.path) {
                    let bytes = t.image.data.as_ref().map_or(0, |d| d.len());
                    let handle = images.add(t.image);
                    tex_cache.insert(t.path, CachedTexture { handle, bytes, used: *tick });
                }
            }
            let now = *tick;
            let mut tex = |path: &Option<String>, fallback: &Handle<Image>| {
                path.as_ref()
                    .and_then(|p| tex_cache.get_mut(p))
                    .map(|c| {
                        c.used = now;
                        c.handle.clone()
                    })
                    .unwrap_or_else(|| fallback.clone())
            };
            let (pc, rc) = layer_rect(layers.color.as_ref(), key);
            let (pl, rl) = layer_rect(layers.lights.as_ref(), key);
            let (pw, rw) = layer_rect(layers.water.as_ref(), key);
            let (pcl, rcl) = layer_rect(shadow.and_then(|i| layers.clouds[i].as_ref()), key);
            let s = &terrain.surface;
            let (u0n, v0n, sizen) = key.uv_rect();
            let (extra_dir, extra_color) = light.ground_lights();
            let light_slot = terrain.lights.alloc(&mut shader_buffers);
            let (light_page, page_slot) = terrain.lights.page(light_slot);
            let culture = terrain.civ.map(|(level, seed)| (level, seed, se_core::procgen::civilization::culture(seed, level)));
            let biome_u = terrain.biome.unwrap_or_default();
            // A collision's draw maps on this body, if one draws on it (`throw::SurfaceDraw`; `apply_surface_draw` keeps
            // the built nodes in step).
            let surface_maps = surface_draw.ground(body.obj);
            let surface_u = surface_maps.map_or((Vec4::ZERO, [Vec4::ZERO; 3]), |g| g.uniform(terrain.giant()));
            let (sea_colour, extinction, fluid) = crate::ocean::distant_sea(terrain);
            let u = PlanetUniform {
                planet: (-build.center).as_vec3().extend(terrain.radius as f32),
                rect_color: rc,
                rect_lights: rl,
                rect_water: rw,
                rect_clouds: rcl,
                base_color: terrain.base_color.extend(ambient.0),
                params: Vec4::new(
                    s.glow_bright as f32 * 1.5 * emission.scale(),
                    terrain.water_spec.0,
                    shadow.map_or(0.0, |i| terrain.clouds[i].opacity.min(1.0)),
                    terrain.water_spec.1,
                ),
                ocean_sea: sea_colour.extend(if terrain.has_ocean || layers.water.is_some() { 1.0 } else { 0.0 }),
                liquid: fluid,
                water_fog: extinction,
                atm_flags: Vec4::new(
                    if terrain.atmosphere.is_some() && switches.atmospheres { 1.0 } else { 0.0 },
                    ATM_SUN_SCALE,
                    scatter_rel(terrain.atm_bright),
                    terrain.day_ambient,
                ),
                proc_pal0: Vec3::from_array(terrain.proc.palette[0]).extend(1.0),
                proc_pal1: Vec3::from_array(terrain.proc.palette[1]).extend(1.0),
                proc_pal2: Vec3::from_array(terrain.proc.palette[2]).extend(1.0),
                proc_pal3: Vec3::from_array(terrain.proc.palette[3]).extend(1.0),
                proc_params: Vec4::new(
                    terrain.proc.kind.id(),
                    terrain.proc.relief_m as f32,
                    surface_k,
                    if terrain.proc.has_life { 1.0 } else { 0.0 },
                ),
                proc_params2: Vec4::new(
                    terrain.radius as f32,
                    (terrain.proc.seed % 10_000) as f32 / 10_000.0,
                    if layers.color.is_none() { 1.0 } else { 0.0 },
                    terrain.surf_gen.classes.volq as f32,
                ),
                atm: terrain
                    .atmosphere
                    .as_ref()
                    .map(|a| AtmosphereParamsUniform { look: terrain.atm_look, ..a.uniform() })
                    .unwrap_or_else(|| (&se_core::atm::AtmParams {
                        radius_ground: 6360.0,
                        radius_top: 6420.0,
                        rayleigh_h: 8.0,
                        mie_h: 1.2,
                        rayleigh_beta: [0.0; 3],
                        mie_sca_beta: [0.0; 3],
                        mie_ext_beta: [0.0; 3],
                        mie_g: 0.8,
                        mie_fade: 0.1,
                    }).into()),
                ring: ring.as_ref().map_or(Vec4::ZERO, |r| r.1),
                ring_normal,
                soil_tile: {
                    let edge = terrain.radius * std::f64::consts::FRAC_PI_2 / (1u64 << key.level) as f64;
                    let wrap = |i: u32| (i as f64 * edge).rem_euclid(SOIL_WRAP_M) as f32;
                    Vec4::new(wrap(key.col), wrap(key.row), edge as f32, node_split(key.level, quality.split_scale))
                },
                water: {
                    let (cu, cv) = (u0n + sizen * 0.5, v0n + sizen * 0.5);
                    let du = key.face.uv_to_dir(cu + sizen * 0.01, cv) - key.face.uv_to_dir(cu - sizen * 0.01, cv);
                    du.normalize().as_vec3().extend(0.0)
                },
                modulate: terrain.surf_modulate,
                hapke: terrain.surf_hapke,
                thermal,
                thermal2: {
                    let d = light.star_pos.delta_m(body.pos).length().max(1.0);
                    let omega = (light.star_radius_m / d).powi(2).max(1e-30);
                    Vec4::new((1.0 / (std::f64::consts::PI * omega)) as f32, light.star_teff, THERMAL_EMISSION_SHIFT, emission.scale())
                },
                glow: Vec3::from_array(s.glow_color.map(|c| c as f32)).extend(if s.glow_permanent { 0.0 } else { 1.0 }),
                lava: terrain.lava.uniform(terrain.gravity),
                ice: Vec4::new(
                    s.spec_bright_ice
                        .unwrap_or_else(|| se_core::planet_tiles::ice_spec_default(terrain.surf_gen.classes.surface, terrain.surf_gen.classes.atmo > 0))
                        as f32,
                    s.roughness_ice.unwrap_or(se_core::planet_tiles::ROUGHNESS_ICE_DEFAULT) as f32,
                    if s.diff_map_alpha_ice && layers.color.is_some() { 1.0 } else { 0.0 },
                    water_display.level,
                ),
                civ: culture.map_or(Vec4::ZERO, |(level, seed, c)| Vec4::new(level as f32, (seed % 10_000) as f32 / 10_000.0, c.brightness, c.coast)),
                civ_light: culture.map_or(Vec4::ZERO, |(_, _, c)| Vec3::from_array(c.light).extend(0.0)),
                civ_urban: culture.map_or(Vec4::ZERO, |(_, _, c)| Vec3::from_array(c.urban).extend(0.0)),
                city_tile: {
                    let edge = terrain.radius * std::f64::consts::FRAC_PI_2 / (1u64 << key.level) as f64;
                    let tile = |i: u32| (i as f64 * edge / SOIL_WRAP_M).floor() as i32;
                    IVec4::new(tile(key.col), tile(key.row), key.face as i32, lava::show_mask() as i32)
                },
                city_frame: {
                    let (cu, cv) = (u0n + sizen * 0.5, v0n + sizen * 0.5);
                    let e = sizen * 0.01;
                    let du = (key.face.uv_to_dir(cu + e, cv) - key.face.uv_to_dir(cu - e, cv)).length() / (2.0 * e);
                    let dv = (key.face.uv_to_dir(cu, cv + e) - key.face.uv_to_dir(cu, cv - e)).length() / (2.0 * e);
                    let face_m = std::f64::consts::FRAC_PI_2;
                    Vec4::new((du / face_m) as f32, (dv / face_m) as f32, culture.map_or(0.0, |(_, _, c)| c.grid_turn), if crate::scatter::city_test() { 1.0 } else { 0.0 })
                },
                city_land: {
                    let (lo, span) = ground_range(&terrain.proc, &terrain.surface);
                    Vec4::new(lo, span, if terrain.domes { 1.0 } else { 0.0 }, if build.setback.is_some() { 1.0 } else { 0.0 })
                },
                surface: surface_u.0,
                surface_turn: surface_u.1,
                slot: page_slot,
            };
            // The node's lighting now (its patches all take the same).
            terrain.lights.set(
                light_slot,
                PatchLight {
                    sun_dir: light.sun_dir.extend(light.sun_intensity),
                    sun_color: light.sun_color.extend(1.0),
                    eclipse: terrain.casters,
                    light_dir: extra_dir,
                    light_color: extra_color,
                    glow_atmo: glow_atmo_u,
                    levels: Vec4::new(u.base_color.w, u.params.x, u.thermal2.w, u.ice.w),
                    flags: Vec4::new(u.atm_flags.x, u.soil_tile.w, terrain.last_veg.x, terrain.last_veg.y),
                    heat: terrain.last_heat,
                },
            );
            terrain.body_uniform = Some(u);
            let water_u = PlanetUniform { water: u.water.truncate().extend(1.0), ..u };
            // Its own noise variant once that pipeline is built, until then the per-pixel one (`NodeNoise`).
            let want_noise = vertex_noise(&biome_u, u.rect_color.w > 0.5, u.soil_tile.z, u.proc_params2.x)
                .with_gradients(u.soil_tile.z, gradients.is_some());
            let used_noise = pipes.usable(want_noise);
            let town_mask = build.setback.map(|mask| {
                // Entirely molten or unbuilt nodes share one black texel.
                if mask.closed() {
                    terrain.town_blocks.insert(key, [u32::MAX; GRID - 1]);
                    defaults.black.clone()
                } else {
                    terrain.town_blocks.insert(key, mask.blocked());
                    images.add(mask.image())
                }
            });
            let ground = PlanetMaterial {
                patch: Arc::new(PatchBindings {
                    uniform: default(),
                    u,
                    biomes: terrain.biome_binding.upgrade().unwrap_or_else(|| {
                        let mut biome_u = biome_u;
                        biome_u.climate[11] = snow_climate.map_or(Vec4::ZERO, snow::Climate::material);
                        let binding = Arc::new(bindings::Biomes::new(biome_u));
                        terrain.biome_binding = Arc::downgrade(&binding);
                        binding
                    }),
                    color: tex(&pc, &defaults.white),
                    lights: town_mask.unwrap_or_else(|| tex(&pl, &defaults.black)),
                    water: tex(&pw, &defaults.black),
                    clouds: tex(&pcl, &defaults.black),
                    inscatter: terrain.atmosphere.as_ref().map(|a| a.inscatter.clone()).unwrap_or_else(|| defaults.black3d.clone()),
                    transmittance: terrain.atmosphere.as_ref().map(|a| a.transmittance.clone()).unwrap_or_else(|| defaults.black.clone()),
                    irradiance: terrain.atmosphere.as_ref().map(|a| a.irradiance.clone()).unwrap_or_else(|| defaults.black.clone()),
                    ring: ring.as_ref().map_or_else(|| defaults.white.clone(), |r| r.0.clone()),
                    samples: surface_tex.samples.clone(),
                    soils: surface_tex.soils.clone(),
                    normals: images.add(build.normals),
                    soil_norm: surface_tex.soil_norm.clone(),
                    soil_rhao: surface_tex.soil_rhao.clone(),
                    sample_relief: surface_tex.sample_relief.clone(),
                    noise: gradients.filter(|_| want_noise.uses_gradients()).unwrap_or(&defaults.noise3d).clone(),
                    light_page: light_page.clone(),
                    cloud_cover: cloud_assets.cover.clone(),
                    cloud_shadow: cloud_assets.shadow.clone(),
                    cloud_map: cloud_assets.map.clone(),
                    cloud_weather: cloud_assets.weather.clone(),
                    cloud_pattern: cloud_assets.pattern.clone(),
                    ship_shade: crate::volumetric_clouds::SHIP_SHADE_IMAGE,
                    surface_state: surface_maps.map_or_else(|| defaults.black.clone(), |g| g.state.clone()),
                    sea_state: defaults.ocean.state.clone(),
                    pits: pits::PIT_BUFFER,
                    sea_grid: defaults.ocean.grid.clone(),
                    sea_scene: defaults.ocean.scene.clone(),
                    sea_facets: defaults.ocean.facets.clone(),
                    sea_nearby: defaults.ocean.nearby.clone(),
                    surface_look: surface_maps.map_or_else(|| defaults.black_array.clone(), |g| g.look.clone()),
                }),
                variant: used_noise,
            };
            let fine_water = water_grid::eligible(water_u.soil_tile.z, terrain.radius);
            let water_mat = build.water.as_ref().map(|_| {
                let mut sea = PatchBindings { u: water_u, uniform: default(), ..(*ground.patch).clone() };
                if fine_water {
                    sea.lights = images.add(water_grid::prepare(&mut sea.u, key, terrain.radius, &build.grid_heights));
                }
                let patch = Arc::new(sea);
                materials.add(PlanetMaterial { patch, ..ground.clone() })
            });
            let shared = CloudPatchShared {
                body_entity,
                body,
                atm_flags: ground.u.atm_flags,
                atm: ground.u.atm,
                inscatter: ground.inscatter.clone(),
                transmittance: ground.transmittance.clone(),
                irradiance: ground.irradiance.clone(),
                light_page: light_page.clone(),
                page_slot,
                noise: cloud_noise,
                cloud_weather: cloud_assets.weather.clone(),
                cloud_shadow: cloud_assets.shadow.clone(),
            };
            let material = materials.add(ground);
            let cloud_texs: Vec<(Handle<Image>, Vec4)> = build
                .cloud
                .iter()
                .map(|(i, ..)| {
                    let (p, r) = layer_rect(layers.clouds[*i].as_ref(), key);
                    (tex(&p, &defaults.black), r)
                })
                .collect();
            drop(tex_cache);
            let cloud_entities: Vec<Entity> = build
                .cloud
                .into_iter()
                .zip(cloud_texs)
                .map(|(patch, tex)| spawn_cloud_patch(&mut commands, &mut meshes, &mut cloud_mats, terrain, &shared, patch, tex))
                .collect();
            let mesh = meshes.add(build.mesh);
            let center_u = body.pos.offset_m(body.orient * body.to_drawn(build.center));
            let node_noise = NodeNoise {
                want: want_noise,
                used: used_noise,
                sea: build.water.is_some(),
                ground: material.clone(),
                water: water_mat.clone(),
                surface: surface_maps.map_or(0, |g| g.id),
                pad: 0.0,
            };
            let mut node = commands.spawn((
                    SystemMember,
                    TerrainNode,
                    node_noise,
                    BodyAttached {
                        body: body_entity,
                        center: build.center,
                        model_m: None,
                    },
                    Mesh3d(mesh),
                    MeshMaterial3d(material),
                    UPosition(center_u),
                    UOrientation(body.orient),
                    ScaleAnchor(body.pos),
                    MeterScale(body.drawn_shape()),
                    Transform::IDENTITY,
                    Visibility::Hidden,
                    Disabled,
                ));
            if u.soil_tile.z <= 1024.0 && !terrain.giant() {
                node.insert(lava::VentPatch { key, hot: build.hot });
            }
            if let Some(grid) = build.snow {
                if grid.samples.is_some() {
                    node.insert(snow::Patch { key });
                }
                terrain.snow.insert(key, grid);
            }
            // The sea surface shares the node's centre, transform, visibility and `Disabled`.
            if let (Some(wm), Some(wmat)) = (build.water, water_mat) {
                let extent_m = terrain.radius * node_angle(key.level);
                // The water vertices move in the shader. The flat sea's bounds
                // can otherwise clip entire wave crests at a grazing angle.
                use bevy::camera::primitives::MeshAabb;
                let mut bounds = wm.get_aabb().expect("nonempty sea mesh");
                let outward = build.center.normalize_or_zero().abs().as_vec3();
                let arc = (extent_m / terrain.radius.max(1.0)).min(1.0) as f32;
                bounds.half_extents += bevy::math::Vec3A::from((outward + Vec3::splat(arc)).min(Vec3::ONE) * 135.);
                let detail_m = if fine_water { water_u.soil_tile.z } else { 0. };
                let coarse = meshes.add(wm);
                // All reference meshes use the original patch bounds. Their
                // positions exist only after the vertex shader runs.
                node.with_child((SeaPatch { extent_m, detail_m, coarse: coarse.clone() },
                    Mesh3d(coarse), MeshMaterial3d(wmat), bounds, bevy::camera::visibility::NoAutoAabb,
                    Transform::IDENTITY, Visibility::Inherited, Disabled));
            }
            let e = node.id();
            let range = build.grid_heights.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &h| (lo.min(h), hi.max(h)));
            terrain.node_hrange.insert(key, range);
            terrain.node_heights.insert(key, Arc::new(build.grid_heights));
            let slot = terrain.nodes.get_mut(&key).unwrap();
            slot.state = NodeState::Ready(e, cloud_entities);
            slot.light_gen = terrain.light_gen;
            slot.light = light_slot;
            slot.ready_frame = frame;
        }
        // Flat shells finished for nodes built without them: they join their nodes (the ground is never
        // disturbed), and the visibility pass below places them.
        terrain.shells_waiting = 0;
        let mut j = 0;
        while j < terrain.shell_jobs.len() {
            let Some(built) = check_ready(&mut terrain.shell_jobs[j].1) else {
                j += 1;
                continue;
            };
            let (key, _) = terrain.shell_jobs.swap_remove(j);
            let (Some(light_slot), Some(u), Some(layers)) = (
                terrain.nodes.get(&key).filter(|s| matches!(s.state, NodeState::Ready(..))).map(|s| s.light),
                terrain.body_uniform,
                terrain.layers.clone(),
            ) else {
                continue;
            };
            let mut tex_cache = caches.textures.lock().unwrap();
            for t in built.textures {
                if !tex_cache.contains_key(&t.path) {
                    let bytes = t.image.data.as_ref().map_or(0, |d| d.len());
                    let handle = images.add(t.image);
                    tex_cache.insert(t.path, CachedTexture { handle, bytes, used: *tick });
                }
            }
            let (light_page, page_slot) = terrain.lights.page(light_slot);
            let shared = CloudPatchShared {
                body_entity,
                body,
                atm_flags: u.atm_flags,
                atm: u.atm,
                inscatter: terrain.atmosphere.as_ref().map(|a| a.inscatter.clone()).unwrap_or_else(|| defaults.black3d.clone()),
                transmittance: terrain.atmosphere.as_ref().map(|a| a.transmittance.clone()).unwrap_or_else(|| defaults.black.clone()),
                irradiance: terrain.atmosphere.as_ref().map(|a| a.irradiance.clone()).unwrap_or_else(|| defaults.black.clone()),
                light_page,
                page_slot,
                noise: cloud_noise,
                cloud_weather: cloud_assets.weather.clone(),
                cloud_shadow: cloud_assets.shadow.clone(),
            };
            let mut made = Vec::with_capacity(built.cloud.len());
            for patch in built.cloud {
                let (path, rect) = layer_rect(layers.clouds[patch.0].as_ref(), key);
                let used = *tick;
                let ctex = path.as_ref().and_then(|p| tex_cache.get_mut(p)).map_or_else(
                    || defaults.black.clone(),
                    |c| {
                        c.used = used;
                        c.handle.clone()
                    },
                );
                made.push(spawn_cloud_patch(&mut commands, &mut meshes, &mut cloud_mats, terrain, &shared, patch, (ctex, rect)));
            }
            drop(tex_cache);
            if let Some(NodeSlot { state: NodeState::Ready(_, c), .. }) = terrain.nodes.get_mut(&key) {
                c.extend(made);
            }
            terrain.vis_inputs = None;
        }

        if !resolved {
            terrain.body_light_fresh = false;
            terrain.lights.upload(&mut shader_buffers);
            terrain.visible.clear();
            terrain.visible_rev += 1;
            terrain.vis_inputs = None;
            terrain.drawn_lit = None;
            // Hide what is shown; keep nodes cached for a while.
            for key in std::mem::take(&mut terrain.drawn) {
                if let Some(NodeSlot { state: NodeState::Ready(e, c), .. }) = terrain.nodes.get(&key) {
                    for &e in std::iter::once(e).chain(c) {
                        if let Ok((mut vis, disabled)) = vis_q.get_mut(e) {
                            show_patch(&mut commands, &children, e, &mut vis, disabled, false);
                        }
                    }
                }
            }
            continue;
        }
        if terrain.layers.is_none() {
            terrain.layers = Some(Arc::new(discover_layers(&data.vfs, terrain)));
        }
        let layers = terrain.layers.clone().unwrap();

        // Camera in body frame, on the terrain's sphere (a scaled body's camera scaled back: its nodes split by their size
        // on screen).
        let cam_body = body.from_drawn(body.orient.inverse() * cam.pos.delta_m(body.pos));
        let mut visible: Vec<TileKey> = Vec::new();
        let mut requests: Vec<TileKey> = Vec::new();
        let focus = if terrain.has_ocean {
            let axis = body.from_drawn(body.orient.inverse() * (cam.rot * DVec3::NEG_Z));
            water_grid::Focus::new(axis, cam_body.length() - terrain.radius, cam.fov_deg)
        } else { default() };
        select_all(terrain, &cam_body, frame, &mut visible, &mut requests, quality.split_scale, focus);
        if cam.eye_floor_m.is_some() && !terrain.proc.kind.is_giant() && cam_body.length() <= terrain.top_radius() * 1.2 {
            let probes = crate::sandbox::footprint(body, body.to_drawn(cam_body));
            match_footing(&mut visible, &probes, |k| {
                terrain.nodes.get(&k).is_some_and(|s| matches!(s.state, NodeState::Ready(..)) && s.ready_frame < frame)
            });
        }
        // A ground shown whole draws nothing while a root is still loading, and loads only its missing roots meanwhile (the
        // walk asks for the finer nodes in view first, and never for a root whose face is all past the horizon).
        if terrain.whole && !roots_ready(terrain, frame) {
            visible.clear();
            requests.clear();
            requests.extend(CubeFace::ALL.map(TileKey::root).into_iter().filter(|k| !terrain.nodes.contains_key(k)));
        }
        // Hide a giant's bands from underneath even while its cloud map loads.
        // Seen from below only the nodes' skirts showed, a grid of lines
        // over the sky (the user's 2026-11-04 video). (Its nodes still load, for the way back up.)
        if terrain.proc.kind.is_giant() && cam_body.length() < terrain.radius {
            visible.clear();
        }
        // A turned cloud layer (FlipMap, Velocity) shows each node's patch elsewhere: its patches are
        // those of the nodes a camera turned back by the layer's spin would see. Not while the flat
        // shells are hidden or their nodes have none (near a body with the volumetric clouds on): all
        // those nodes, loaded for a view nobody sees, once made up half of a planet's. Such a layer's
        // list is empty then, never the ground's: its patches would stand at the wrong longitudes in
        // the seconds after arriving, before the volumetric clouds draw.
        let flat_wanted = quality.fine_flat_clouds
            || (!(volumetric.body == Some(body_entity) && volumetric.flat_hidden) && cam_body.length() > 3.0 * terrain.radius);
        let cloud_visible: Vec<Option<Vec<TileKey>>> = (0..terrain.clouds.len())
            .map(|i| {
                let c = &terrain.clouds[i];
                let spin = (c.flip || c.rad_per_s != 0.0).then(|| c.spin_at(time.jd));
                spin.map(|spin| {
                    let mut v = Vec::new();
                    if flat_wanted {
                        let cam_l = DQuat::from_rotation_y(-spin) * cam_body;
                        select_all(terrain, &cam_l, frame, &mut v, &mut requests, quality.split_scale, default());
                    }
                    v
                })
            })
            .collect();
        requests.sort();
        requests.dedup();
        // Start loads: SE's PlanetReverseLoading puts the deepest nodes first, then nearest first.
        requests.sort_by(|a, b| {
            let da = (a.center_dir() * terrain.radius - cam_body).length();
            let db = (b.center_dir() * terrain.radius - cam_body).length();
            let by_level = if quality.reverse_loading { b.level.cmp(&a.level) } else { std::cmp::Ordering::Equal };
            by_level.then(da.total_cmp(&db))
        });
        // SE's generator for this body: grids come back a few frames after they are asked for.
        let generator = (layers.bump.is_none() && !terrain.gen_failed && terrain.proc.se.is_some() && !terrain.proc.kind.is_giant())
            .then(|| se_core::tg::generator(&terrain.surf_gen))
            .flatten();
        if generator.is_some() {
            let done: Vec<(TileKey, Arc<Vec<f32>>)> =
                terrain.gen_jobs.iter().filter_map(|(k, &(id, _))| tgen.take(id).map(|d| (*k, d))).collect();
            for (k, d) in done {
                terrain.gen_jobs.remove(&k);
                debug!("generated {k:?}: {:.4}..{:.4}", d.iter().cloned().fold(f32::INFINITY, f32::min), d.iter().cloned().fold(f32::NEG_INFINITY, f32::max));
                let n = crate::terrain_gen::GEN_N as usize;
                let tile = HeightTile {
                    w: n, h: n, data: (*d).clone(),
                    border: crate::terrain_gen::GEN_BORDER, span: crate::terrain_gen::GEN_SPAN,
                    setback: default(),
                };
                terrain.gen_tiles.insert(k, (Arc::new(tile), frame));
            }
            // A generator that cannot run (its pipeline failed): back to the port's own heights.
            // Only then: falling back because answers were slow (a job waiting 600 frames, as when
            // the window was minimized) gave the rest of the planet other heights, kilometres off
            // the nodes already loaded, with holes between them.
            if gen_queue.failed() {
                warn!("terrain generator failed; using the port's own heights");
                terrain.gen_failed = true;
                tgen.forget(terrain.gen_jobs.drain().map(|(_, (id, _))| id));
            }
            // Over the limit, grids whose node is gone and that served no request for a while go.
            // A grid arrives before its node exists (the node is built from it), so dropping every
            // grid without a node threw away each new one as it came in, once a planet had 1500 (a
            // first landing makes that many): it was asked for again, and again, and the terrain
            // under the camera stopped refining from the second landing on.
            if terrain.gen_tiles.len() > GEN_TILES_MAX {
                let nodes = &terrain.nodes;
                terrain.gen_tiles.retain(|k, &mut (_, used)| nodes.contains_key(k) || frame - used < GEN_TILE_KEEP_FRAMES);
            }
        }
        let gen_level = gen_max_level(terrain.radius);
        let occupied = terrain.civ.is_some() || terrain.land_plants;
        let settled = occupied && layers.color.is_none() && layers.lights.is_none() && terrain.lava.ceiling(&terrain.proc).is_some();
        'load: for key in requests {
            if in_flight >= MAX_IN_FLIGHT || (quality.time_budget_ms.is_none() && started >= requests_per_frame) {
                break;
            }
            if terrain.nodes.contains_key(&key) {
                continue;
            }
            let mut generated = None;
            let mut regions = Vec::new();
            if let Some(g) = generator {
                let own = key.ancestor_at(gen_level);
                // A direct jump to ground level can request the children first.
                // Ask for their volcanic neighbourhoods through the same bounded
                // queue. A world without inhabited lava only needs its own grid.
                let parents = setback::LEVELS.into_iter()
                    .filter(|&level| settled && level < own.level)
                    .map(|level| key.ancestor_at(level));
                for gk in parents.chain(std::iter::once(own)) {
                    let Some((tile, used)) = terrain.gen_tiles.get_mut(&gk) else {
                        if !terrain.gen_jobs.contains_key(&gk) {
                            let se = se_core::tg::uniforms(&terrain.surf_gen, terrain.tidal_lock);
                            let id = crate::terrain_gen::request(&mut tgen, &mut gen_queue, &mut shader_buffers, gen_params(gk, &se, g));
                            terrain.gen_jobs.insert(gk, (id, frame));
                            started += 1;
                        }
                        continue 'load;
                    };
                    *used = frame;
                    if gk == own {
                        generated = Some((gk, tile.clone(), gen_ref(&terrain.proc), terrain.proc.bump_m));
                    } else {
                        regions.push((gk, tile.clone()));
                    }
                }
            }
            let with_shells = key.level <= FLAT_CLOUD_MAX_LEVEL || quality.fine_flat_clouds || terrain.proc.kind.is_giant();
            terrain.shells_missing |= !with_shells;
            let tex_cache = caches.textures.lock().unwrap();
            let mut textures = Vec::new();
            for (layer, srgb) in [
                (layers.color.as_ref(), true),
                (layers.lights.as_ref(), true),
                (layers.water.as_ref(), false),
            ]
            .into_iter()
            .chain(
                // (Without shells only the layer that shadows the ground.)
                layers
                    .clouds
                    .iter()
                    .zip(&terrain.clouds)
                    .enumerate()
                    .filter(|(i, _)| with_shells || shadow == Some(*i))
                    .map(|(_, (l, c))| (l.as_ref(), c.opaque_map)),
            )
            {
                request_texture(&mut textures, &tex_cache, layer, key, srgb);
            }
            drop(tex_cache);
            let input = BuildInput {
                key,
                snow: snow_climate.and_then(|c| c.for_tile(key)),
                radius: terrain.radius,
                surface: terrain.surface.clone(),
                layers: layers.clone(),
                vfs: data.vfs.clone(),
                caches: caches.clone(),
                textures,
                cloud_radii: if with_shells { terrain.drawn_clouds(&layers) } else { Vec::new() },
                proc: terrain.proc.clone(),
                lava: terrain.lava.clone(),
                ocean: terrain.has_ocean,
                generated,
                settled,
                regions,
                roads: road_ctx(terrain, &layers, &caches),
            };
            let task = AsyncComputeTaskPool::get().spawn(async move { build_node(input) });
            terrain.nodes.insert(
                key,
                NodeSlot {
                    state: NodeState::Loading(task),
                    last_used: frame,
                    ready_frame: u64::MAX,
                    light_gen: 0,
                    light: u32::MAX,
                },
            );
            terrain.loading.push(key);
            in_flight += 1;
            started += 1;
        }
        // Flat shells wanted on fine nodes built without them (the volumetric clouds turned off, an
        // offscreen view): made on worker threads, the drawn nodes' alone.
        if terrain.shells_missing && quality.fine_flat_clouds {
            let radii = terrain.drawn_clouds(&layers);
            if !radii.is_empty() {
                let tex_cache = caches.textures.lock().unwrap();
                for key in visible.iter().chain(cloud_visible.iter().flatten().flatten()).copied() {
                    let Some(NodeSlot { state: NodeState::Ready(_, c), .. }) = terrain.nodes.get(&key) else { continue };
                    if !c.is_empty() || terrain.shell_jobs.iter().any(|(k, _)| *k == key) {
                        continue;
                    }
                    if terrain.shell_jobs.len() >= SHELL_JOBS_MAX {
                        terrain.shells_waiting += 1;
                        continue;
                    }
                    let mut textures = Vec::new();
                    for (i, _) in &radii {
                        request_texture(&mut textures, &tex_cache, layers.clouds[*i].as_ref(), key, terrain.clouds[*i].opaque_map);
                    }
                    let (radii, vfs) = (radii.clone(), data.vfs.clone());
                    let task = AsyncComputeTaskPool::get().spawn(async move { ShellBuild { cloud: cloud_patches(key, radii), textures: decode_tiles(&vfs, textures) } });
                    terrain.shell_jobs.push((key, task));
                }
            }
        }
        // Visibility: of the nodes drawn now and those shown last frame (every other is hidden).
        // The same lists as last frame change nothing (their nodes are all ready and, touched every
        // frame, cannot be evicted), so the pass is skipped and `drawn` stays.
        // The flat cloud shells, unless the volumetric clouds draw this body's alone (within 40 radii,
        // volumetric_clouds.rs).
        let flat_clouds = switches.clouds && !(volumetric.body == Some(body_entity) && volumetric.flat_hidden);
        if !vis_inputs_same(terrain, &visible, &cloud_visible, flat_clouds) {
            let mut touch: Vec<TileKey> = std::mem::take(&mut terrain.drawn);
            let before = touch.clone();
            touch.extend(visible.iter().copied());
            touch.extend(cloud_visible.iter().flatten().flatten().copied());
            touch.sort_unstable();
            touch.dedup();
            terrain.visible = visible;
            terrain.visible_rev += 1;
            let visible = &terrain.visible;
            let mut drawn = Vec::with_capacity(touch.len());
            for key in touch {
                let Some(NodeSlot { state: NodeState::Ready(e, c), .. }) = terrain.nodes.get(&key) else { continue };
                let want = visible.binary_search(&key).is_ok();
                let mut shown = false;
                for &e in std::iter::once(e).chain(c) {
                    let cloud = clouds_q.get(e).ok();
                    let want = match cloud.and_then(|cn| cloud_visible.get(cn.layer)?.as_ref()) {
                        Some(v) => v.binary_search(&key).is_ok(),
                        None => want,
                    } && (cloud.is_none() || flat_clouds);
                    shown |= want;
                    if let Ok((mut vis, disabled)) = vis_q.get_mut(e) {
                        show_patch(&mut commands, &children, e, &mut vis, disabled, want);
                    }
                }
                if shown {
                    drawn.push(key);
                }
            }
            if drawn != before {
                terrain.drawn_lit = None;
            }
            terrain.drawn = drawn;
            terrain.vis_inputs = Some((cloud_visible, flat_clouds));
        }
        // Update lighting on materials when the sun moves noticeably.
        let sun = light.sun_dir.extend(light.sun_intensity);
        // SE's atmospheres switch (Shift+A) also takes the aerial perspective off the ground and clouds.
        let atm_on = if terrain.atmosphere.is_some() && switches.atmospheres { 1.0 } else { 0.0 };
        if terrain.last_ambient != ambient.0
            || terrain.last_emission != *emission
            || terrain.last_water != water_display.level
            || switches.is_changed()
        {
            terrain.last_ambient = ambient.0;
            terrain.last_emission = *emission;
            terrain.last_water = water_display.level;
            terrain.last_sun = Vec4::ZERO;
        }
        let glow_bright = terrain.surface.glow_bright as f32 * 1.5 * emission.scale();
        // The 3D street objects' range while the scatter draws them on this body (planet.wesl
        // `street_near`, in the light record's `glow_atmo.w`): the ground leaves its flat cars and lamp
        // heads to them there, and keeps them everywhere else.
        let street = scatter.as_deref().map_or(0.0, |sc| sc.street_range_on(&terrain));
        let glow_atmo = terrain.glow_atmo(emission.scale()).extend(street);
        let eclipse = terrain.casters;
        let (extra_dir, extra_color) = light.ground_lights();
        // An extra sun can dim or disappear without changing direction.
        let extra_changed = extra_dir.iter().zip(&terrain.last_extra).any(|(a, b)| (*a - *b).length_squared() > 1e-6)
            || extra_color.iter().zip(&terrain.last_extra_color).any(|(a, b)| (*a - *b).length_squared() > 1e-6);
        // A new LandLOD, graphics preset or window height changes the split distance: the nodes
        // built before morph over the old one unless it is set again (with the lighting).
        let split_scale = quality.split_scale;
        let heat = crate::throw::heat_record(body.temperature_k);
        // The vegetation the ground draws its forest floor and canopy for (planet.wesl): the
        // scatter's kind for this body while the scatter is on, and the trees' range.
        let veg = match scatter.as_deref() {
            Some(sc) if sc.enabled && sc.ready && !sc.test && sc.plants_on() => {
                let kind = crate::scatter::veg_kind(false, &terrain);
                // A generated planet's trees wait for its flora: so does its forest floor.
                if kind == crate::scatter::VegKind::SeTerra && !sc.flora_ready {
                    Vec2::ZERO
                } else {
                    Vec2::new(kind as u32 as f32, sc.lod.impostor_far)
                }
            }
            _ => Vec2::ZERO,
        };
        if (sun - terrain.last_sun).length() > 1e-3
            || extra_changed
            || casters_differ(&eclipse, &terrain.last_casters)
            || terrain.last_split != split_scale
            || terrain.last_veg != veg
            || terrain.last_street != street
            || terrain.last_heat != heat
        {
            terrain.last_veg = veg;
            terrain.last_street = street;
            terrain.last_heat = heat;
            terrain.last_sun = sun;
            terrain.last_extra = extra_dir;
            terrain.last_extra_color = extra_color;
            terrain.last_casters = eclipse;
            terrain.last_split = split_scale;
            terrain.light_gen += 1;
        }
        // The shown nodes are lit now; cached ones when they are shown again. Only their light
        // records change: the materials (ground, sea surface, clouds) read them by slot.
        let light_gen = terrain.light_gen;
        let lit = PatchLight {
            sun_dir: sun,
            sun_color: light.sun_color.extend(1.0),
            eclipse,
            light_dir: extra_dir,
            light_color: extra_color,
            glow_atmo,
            levels: Vec4::new(ambient.0, glow_bright, emission.scale(), water_display.level),
            flags: Vec4::new(atm_on, 0.0, veg.x, veg.y),
            heat,
        };
        terrain.body_light = lit;
        terrain.body_light_fresh = true;
        // Lit for this generation already and none shown since: nothing to relight.
        if terrain.drawn_lit != Some(light_gen) {
            for key in &terrain.drawn {
                let Some(slot) = terrain.nodes.get_mut(key) else { continue };
                if slot.light_gen == light_gen {
                    continue;
                }
                slot.light_gen = light_gen;
                if let NodeState::Ready(..) = &slot.state {
                    terrain.lights.set(slot.light, PatchLight { flags: Vec4::new(atm_on, node_split(key.level, split_scale), veg.x, veg.y), ..lit });
                }
            }
            terrain.drawn_lit = Some(light_gen);
        }
        terrain.lights.upload(&mut shader_buffers);
    }
    // SE's CacheSizeLandNode (main-def.cfg 10000): the nodes of all planets together; beyond it the
    // least recently used ones go first (only nodes unused for STALE_FRAMES, never a root or one
    // still loading).
    let total: usize = bodies.iter().map(|(_, _, _, t, _)| t.nodes.len()).sum();
    let cap = memory.land_nodes;
    *tick += 1;
    if *tick % 60 == 0 {
        trim_texture_cache(&caches, *tick);
    }
    if *tick % 300 == 0 {
        debug!("terrain: {total} resident nodes (cache {cap})");
    }
    if total > cap {
        // Unused for a while first; when that leaves more than a tenth over the cache, any node the
        // walk did not use this frame too (least recently used first). With the stale ones alone, a
        // landing held twice the cache for seconds (every node it passed was used within the last
        // 30 frames), and that peak of GPU objects slowed every frame after it (wgpu sizes each
        // pass's tracking by the most buffers ever alive at once).
        let unused = |min_age: u64| -> Vec<(u64, Entity, TileKey)> {
            bodies
                .iter()
                .flat_map(|(e, _, _, t, _)| {
                    t.nodes
                        .iter()
                        .filter(move |(k, s)| k.level > 0 && !matches!(s.state, NodeState::Loading(_)) && t.frame - s.last_used >= min_age)
                        .map(move |(k, s)| (t.frame - s.last_used, e, *k))
                })
                .collect()
        };
        let mut stale = unused(STALE_FRAMES + 1);
        let mut n = evict_count(total, cap);
        if total > cap + cap / 4 && *tick % 30 == 0 {
            let loading: usize = bodies.iter().map(|(_, _, _, t, _)| t.nodes.values().filter(|s| matches!(s.state, NodeState::Loading(_))).count()).sum();
            let fresh = unused(1).len();
            debug!("terrain: {total} nodes over the cache of {cap}: {loading} loading, {} stale, {fresh} unused this frame, {} bodies", stale.len(), bodies.iter().filter(|(_, _, _, t, _)| !t.nodes.is_empty()).count());
        }
        if total - n.min(stale.len()) > cap + cap / 10 {
            stale = unused(1);
            n = total - cap;
        }
        stale.sort_unstable_by_key(|s| std::cmp::Reverse(s.0));
        for (_, e, k) in stale.into_iter().take(n) {
            let Ok((_, _, _, mut terrain, _)) = bodies.get_mut(e) else { continue };
            drop_node(&mut commands, &mut terrain, k);
        }
    }
}

/// Show or hide a node's patch. A hidden one is also `Disabled`, so the thousands of cached patches
/// (SE's CacheSizeLandNode, 10000 nodes) drop out of every per-entity scan (transforms, visibility,
/// render extraction); shown again, it is enabled before the floating origin places it (the
/// commands apply at the sync point after `update_terrain`). Its sea surface (a child) goes with it.
fn show_patch(commands: &mut Commands, children: &Query<&Children, Allow<Disabled>>, e: Entity, vis: &mut Mut<Visibility>, disabled: bool, show: bool) {
    vis.set_if_neq(if show { Visibility::Visible } else { Visibility::Hidden });
    if show == disabled {
        for e in std::iter::once(e).chain(children.get(e).into_iter().flatten().copied()) {
            if show {
                commands.entity(e).remove::<Disabled>();
            } else {
                commands.entity(e).insert(Disabled);
            }
        }
    }
}

/// Whether the visibility pass last ran for these very lists (each cloud layer's `None`, following
/// the ground, or its own list) and clouds switch.
fn vis_inputs_same(t: &Terrain, visible: &[TileKey], cloud_visible: &[Option<Vec<TileKey>>], clouds_on: bool) -> bool {
    t.vis_inputs.as_ref().is_some_and(|(c, on)| *on == clouds_on && c.as_slice() == cloud_visible) && t.visible == visible
}

/// Drops the least recently used texture tiles beyond [`TEXTURE_CACHE_MB`].
fn trim_texture_cache(caches: &TileCaches, now: u32) {
    // (`SE_TILE_CACHE_MB` overrides the limit, for comparisons.)
    static CAP: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let cap = *CAP.get_or_init(|| std::env::var("SE_TILE_CACHE_MB").ok().and_then(|v| v.trim().parse().ok()).unwrap_or_else(|| match crate::memory::gpu_budget_mb() {
        ..=2560 => 96,
        ..=4096 => 192,
        ..=6144 => 384,
        _ => TEXTURE_CACHE_MB,
    })) << 20;
    let Ok(mut c) = caches.textures.lock() else { return };
    let mut total: usize = c.values().map(|t| t.bytes).sum();
    if total <= cap {
        return;
    }
    let mut old: Vec<(u32, String, usize)> =
        c.iter().filter(|(_, t)| now.wrapping_sub(t.used) > TEXTURE_KEEP_FRAMES).map(|(p, t)| (t.used, p.clone(), t.bytes)).collect();
    old.sort_unstable_by_key(|o| o.0);
    for (_, path, bytes) in old {
        if total <= cap {
            break;
        }
        c.remove(&path);
        total -= bytes;
    }
}

/// A node unused for this many frames may be evicted.
const STALE_FRAMES: u64 = 30;

/// The finest level whose nodes carry flat cloud shells while the volumetric clouds are on. Those draw
/// a body's clouds within 40 radii, and from farther only coarse nodes show (level 8 is 39 km on Earth,
/// seen from within a thousand km). On every fine node the shells were thousands of hidden materials
/// and meshes, a buffer and a bind group each per layer, for nothing: wgpu's per-pass tracking grows
/// with the most buffers ever alive at once, so they slowed every frame of the session.
const FLAT_CLOUD_MAX_LEVEL: u8 = 8;

/// Flat shells made for nodes built without them at once (a few dozen meshes and a tile or two).
const SHELL_JOBS_MAX: usize = 16;

/// Drops a built node: its entities and its light record.
fn drop_node(commands: &mut Commands, terrain: &mut Terrain, k: TileKey) {
    terrain.node_heights.remove(&k);
    terrain.snow.remove(&k);
    terrain.town_blocks.remove(&k);
    terrain.node_hrange.remove(&k);
    if let Some(slot) = terrain.nodes.remove(&k) {
        if let NodeState::Ready(e, c) = slot.state {
            for e in std::iter::once(e).chain(c) {
                commands.entity(e).despawn();
            }
            terrain.lights.release(slot.light);
        }
    }
}

/// Frees all of a ground: every node goes as [`drop_node`] drops one (the loading ones too), and its light pages with
/// them, so the terrain owns no GPU object until it is drawn again (a thrown planet that holds no ground,
/// `throw/thrown_planets.rs`).
pub fn free_ground(commands: &mut Commands, terrain: &mut Terrain) {
    for k in terrain.nodes.keys().copied().collect::<Vec<_>>() {
        drop_node(commands, terrain, k);
    }
    terrain.loading.clear();
    terrain.shell_jobs.clear();
    terrain.drawn.clear();
    terrain.visible.clear();
    terrain.visible_rev += 1;
    terrain.vis_inputs = None;
    terrain.drawn_lit = None;
    terrain.lights = LightPages::default();
}

/// Nodes to evict from `total` over the cache size `cap`: the excess, at least 64 at a time.
pub fn evict_count(total: usize, cap: usize) -> usize {
    if total > cap { (total - cap).max(64) } else { 0 }
}

/// Whether all six root nodes are drawable in frame `frame` (built in an earlier one, as [`select`] asks).
fn roots_ready(t: &Terrain, frame: u64) -> bool {
    CubeFace::ALL.iter().all(|f| t.nodes.get(&TileKey::root(*f)).is_some_and(|s| matches!(s.state, NodeState::Ready(..)) && s.ready_frame < frame))
}

/// Walks the quadtrees of all six faces ([`select`]); `visible` comes back sorted.
fn select_all(
    t: &mut Terrain, cam_body: &DVec3, frame: u64, visible: &mut Vec<TileKey>,
    requests: &mut Vec<TileKey>, scale: f64, focus: water_grid::Focus,
) {
    let horizon = Horizon::new(*cam_body, t.cull_top(), t.horizon_floor);
    for face in CubeFace::ALL {
        let root = TileKey::root(face);
        select(t, root, root.center_dir(), -1.0, cam_body, &horizon, frame, visible, requests, scale, focus);
    }
    // Each node is visited once a walk, so this is the list the sorted inserts made.
    visible.sort_unstable();
}

/// One side of a footprint can refine many frames before its neighbour.
/// Show both at their shared resolution during that interval. The normal
/// traversal has already queued all the children and touched their parents.
/// Replace complete subtrees only, with no gaps or duplicate sea patches.
fn match_footing(visible: &mut Vec<TileKey>, directions: &[DVec3; 9], ready: impl Fn(TileKey) -> bool) {
    let at = directions.map(|dir| {
        let (face, u, v) = CubeFace::from_dir(dir);
        let leaf = tile_at(face, u, v, MAX_GEOM_LEVEL);
        (0..=MAX_GEOM_LEVEL).rev().map(|l| leaf.ancestor_at(l))
            .find(|key| visible.binary_search(key).is_ok())
    });
    let Some(level) = at.iter().flatten().map(|k| k.level).min() else { return };
    let mut replace = Vec::new();
    for k in at.into_iter().flatten().filter(|k| k.level > level) {
        let parent = k.ancestor_at(level);
        if !ready(parent) { return; }
        if !replace.contains(&parent) { replace.push(parent); }
    }
    if replace.is_empty() { return; }
    visible.retain(|k| !replace.contains(&k.ancestor_at(level)));
    visible.extend(replace);
    visible.sort_unstable();
}

/// Quadtree traversal. Pushes nodes to draw into `visible` (in walk order) and nodes to load
/// into `requests`. Returns whether this subtree is drawable. `dir` is the node's centre direction
/// and `gap` its [`Horizon::gap`] (unused on a root), both from its parent.
#[allow(clippy::too_many_arguments)]
fn select(
    t: &mut Terrain,
    key: TileKey,
    dir: DVec3,
    gap: f64,
    cam_body: &DVec3,
    horizon: &Horizon,
    frame: u64,
    visible: &mut Vec<TileKey>,
    requests: &mut Vec<TileKey>,
    scale: f64,
    focus: water_grid::Focus,
) -> bool {
    // In use even past the horizon: a node there stays cached under its parent. Evicted, it came
    // back into view as the horizon receded (flying up) and the parent's coarse whole stood in for
    // it, often the whole view, for the frame or two it took to reload (a flicker).
    if let Some(slot) = t.nodes.get_mut(&key) {
        slot.last_used = frame;
    }
    if key.level > 0 && beyond_horizon(gap) {
        return true;
    }
    let ready = |t: &Terrain, k: &TileKey| {
        t.nodes.get(k).is_some_and(|s| matches!(s.state, NodeState::Ready(..)) && s.ready_frame < frame)
    };
    if wants_split(key, dir, t.radius, *cam_body, scale, height_range(t, key), focus) {
        let children = key.children();
        let dirs = children.map(|c| c.center_dir());
        let gaps: [f64; 4] = std::array::from_fn(|i| horizon.gap(children[i], dirs[i]));
        let all_ready = (0..4).all(|i| ready(t, &children[i]) || beyond_horizon(gaps[i]));
        if all_ready {
            // Children within a node of the horizon load ahead, ready when it recedes.
            for (c, g) in children.iter().zip(gaps) {
                if !t.nodes.contains_key(c) && g < node_angle(c.level) {
                    requests.push(*c);
                }
            }
            let mut ok = true;
            for i in 0..4 {
                ok &= select(t, children[i], dirs[i], gaps[i], cam_body, horizon, frame, visible, requests, scale, focus);
            }
            if ok {
                return true;
            }
        } else {
            // A child already here (built, or loading) is in use while it waits for its siblings: the
            // eviction would drop it, and a view needing more nodes than the cache would reload it for ever.
            for (c, g) in children.iter().zip(gaps) {
                if let Some(slot) = t.nodes.get_mut(c) {
                    slot.last_used = frame;
                } else if !beyond_horizon(g) {
                    requests.push(*c);
                }
            }
        }
    }
    if ready(t, &key) {
        visible.push(key);
        true
    } else {
        if !t.nodes.contains_key(&key) {
            requests.push(key);
        }
        false
    }
}

/// Minimum eye height above the rendered ground, meters (SpaceEngine's `ClipHeight`,
/// 0.0015 km in `config/main-def.cfg`).
const MIN_ALTITUDE_M: f64 = 1.5;

/// Minimum height above a body drawn as a plain sphere (stars, and bodies without terrain), as a
/// fraction of its radius. Such a body is one mesh scaled to its radius and placed relative to the
/// camera in `f32`, which is only good to about `radius * 1.2e-7` (80 m for the Sun); closer than
/// a few dozen of those steps the surface could land on the camera's side and open up. SpaceEngine
/// stops the camera at its stars' procedural surface, 1.6 km above the Sun's photosphere.
const SPHERE_MIN_ALTITUDE: f64 = 2.0e-6;

/// Push the camera back to `min_r` from a body centre if it is closer, and stop its motion into
/// the body; like SpaceEngine, hitting a surface resets the assigned velocity to 100 m/s.
fn push_out(cam: &mut FlyCamera, center: UPos, rel: DVec3, dist: f64, min_r: f64) {
    if dist >= min_r {
        return;
    }
    let up = rel / dist;
    cam.pos = center.offset_m(up * min_r);
    cam.floor_push += up * (min_r - dist);
    let v = cam.velocity;
    let into = v.dot(up);
    if into < 0.0 {
        cam.velocity = v - up * into;
        cam.speed = cam.speed.min(100.0);
    }
}

/// A push out of ground a collision's dent was not known at yet (`FloorHold`): the camera may drift this far (m, in
/// the body's frame) and still count as left where the push put it.
const HOLD_SLACK_M: f64 = 0.05;

/// The camera pushed out of a collision's ground where the CPU copy of its dent (`throw/surface/walk.rs`) did not
/// reach yet: a jump (`surface`, a place, Go To) landing outside the copy's window is answered for a few frames
/// without the dent. The place it asked for is kept, body frame, and given back once the copy covers it (the dent
/// may lie a kilometre below), unless something else moved the camera meanwhile.
pub(crate) struct FloorHold {
    body: Entity,
    /// Where the camera was asked to be, and where the push left it (body frame, from the body's centre).
    asked: DVec3,
    left: DVec3,
}

/// Push the camera out of the terrain of any nearby body and out of stars and other bodies
/// drawn as spheres, and keep the near clipping plane in front of the ground:
/// `nearest_surface` (which sets it) counts from the reference sphere, which lies kilometres
/// below the camera in high mountains.
pub(crate) fn keep_camera_above_ground(
    mut cam: ResMut<FlyCamera>,
    graphics: Res<crate::graphics::GraphicsSettings>,
    switches: Res<crate::switches::RenderSwitches>,
    captures: Query<(), With<crate::capture::CaptureView>>,
    bodies: Query<(Entity, &SystemBody, &Terrain)>,
    spheres: Query<&SystemBody, Without<Terrain>>,
    mut proj: Query<&mut Projection, With<crate::camera::MainCamera>>,
    mut held: Local<Option<FloorHold>>,
) {
    let mut clearance = f64::INFINITY;
    let mut depth: f64 = 0.0;
    if cam.floor_push != DVec3::ZERO {
        cam.floor_push = DVec3::ZERO;
    }
    // A first-person player's eyes are lower than the free camera may go (the sandbox sets this each frame it walks).
    // (The sandbox carries him down onto a dent that arrives under him itself: no `FloorHold` for him.)
    let walking = cam.eye_floor_m.is_some();
    // Whether the body a hold belongs to was looked at this frame (gone or out of range, the hold ends).
    let mut held_seen = false;
    let min_alt = if walking || cam.chase_floor_m.is_some() { cam.eye_floor_m.take().or(cam.chase_floor_m).unwrap_or(MIN_ALTITUDE_M) } else { MIN_ALTITUDE_M };
    if cam.chase_floor_m.is_some() {
        cam.chase_floor_m = None;
    }
    for body in &spheres {
        let rel = cam.pos.delta_m(body.pos);
        let dist = rel.length();
        if body.gone || body.radius_m <= 0.0 || dist > body.radius_m * 1.2 || dist <= 0.0 {
            continue;
        }
        let min_r = body.radius_m + (body.radius_m * SPHERE_MIN_ALTITUDE).max(MIN_ALTITUDE_M);
        push_out(&mut cam, body.pos, rel, dist, min_r);
        clearance = clearance.min(dist.max(min_r) - body.radius_m);
    }
    for (e, body, terrain) in &bodies {
        let rel = cam.pos.delta_m(body.pos);
        let dist = rel.length();
        // The terrain's heights are at the body's catalog size: drawn `scale` times (`throw::BodyOverrides`).
        let scale = body.scale();
        if body.gone || dist > (terrain.top_radius() * scale).max(body.radius_m) * 1.2 || dist <= 0.0 {
            continue;
        }
        // On SE's ellipsoid: the terrain sphere's direction drawn along the camera's, and how far out
        // along it the ellipsoid lies relative to the sphere.
        let dir_body = body.from_shape(body.orient.inverse() * rel).normalize();
        let k = body.to_shape(dir_body).length();
        if let (Some(back), true) = (cam.find_shore.take(), terrain.has_ocean) {
            match terrain.nearest_shore(dir_body, body.radius_m, back) {
                Some((land, to_sea)) => {
                    let up = body.orient * land;
                    let g = terrain.surface_height(land);
                    cam.pos = body.pos.offset_m(body.orient * body.to_drawn(land * (body.catalog_radius_m + g)) + up * 2.0);
                    cam.rot = crate::camera::look_rotation((body.orient * to_sea - up * 0.035).normalize(), up);
                    cam.velocity = DVec3::ZERO;
                }
                None => warn!("shore: no coast in the loaded terrain"),
            }
            continue;
        }
        // A gas giant whose volumetric decks are drawn: the camera goes down through them, to below the
        // view's dark limit (its flat bands are only their tops).
        // The selected cloud body is from the previous frame. On a fast dive, clamping to
        // that frame's flat bands strands the camera there even once the map is ready.
        let floor = crate::volumetric_clouds::giant_floor_m(terrain).filter(|_| {
            terrain.atmosphere.is_some() && crate::volumetric_clouds::volumes_enabled(&graphics, &switches, captures.is_empty())
        });
        // Before any of the surface loads, a world without oceans has its ground at the
        // reference radius; one with oceans is left alone, as its seabed is unknown.
        let Some(ground) = floor.or_else(|| terrain.ground_height(dir_body)).or((!terrain.has_ocean).then_some(0.0)) else {
            clearance = clearance.min((dist - body.radius_m * k).abs());
            continue;
        };
        let min_r = (body.catalog_radius_m + ground) * k * scale + min_alt;
        // Whether the collision's copy of its dent covers the camera's place (`None`: no collision draws here).
        let covered = terrain.dent().map(|d| d.dent_m(dir_body).is_some());
        let mut asked = rel;
        if let Some(h) = held.as_ref().filter(|h| h.body == e) {
            held_seen = true;
            // (Against where the hold left the camera, not where it was last frame: one moving slowly is let go.)
            let still = (body.orient.inverse() * rel - h.left).length() < HOLD_SLACK_M;
            if still {
                asked = body.orient * h.asked;
            }
            if !still || covered != Some(false) || walking || cam.hold_agl.is_some() {
                *held = None;
            }
        }
        let holding = held.as_ref().is_some_and(|h| h.body == e);
        let (rel, dist) = match cam.hold_agl {
            Some(agl) => {
                let r = (body.catalog_radius_m + ground) * k * scale + agl.max(min_alt);
                cam.pos = body.pos.offset_m(rel * (r / dist));
                (rel * (r / dist), r)
            }
            // The copy has come: the camera goes back to the place it was asked to be, over the dented ground.
            None if !holding && asked != rel => {
                cam.pos = body.pos.offset_m(asked);
                (asked, asked.length())
            }
            None => (rel, dist),
        };
        // A push against ground the copy does not cover makes a hold, or moves this body's hold to where it left the
        // camera (only its own pushes move it: anything else letting the camera drift ends it).
        if covered == Some(false) && cam.hold_agl.is_none() && !walking && dist < min_r {
            let left = body.orient.inverse() * (rel * (min_r / dist));
            held_seen = true;
            match held.as_mut().filter(|h| h.body == e) {
                Some(h) => h.left = left,
                None => *held = Some(FloorHold { body: e, asked: body.orient.inverse() * asked, left }),
            }
        }
        push_out(&mut cam, body.pos, rel, dist, min_r);
        clearance = clearance.min(dist.max(min_r) - (min_r - min_alt));
        // The camera passes through an ocean's surface (down to the seabed, as in SE), but
        // the surface still needs the near plane in front of it. (Not where a collision dried the
        // place: SE's sea is not drawn there, `Terrain::sea_at`.)
        if terrain.admits_sea(dir_body) {
            let p = body.orient.inverse() * cam.pos.delta_m(body.pos);
            if let Some(water) = crate::ocean::sample(body, terrain, p) {
                clearance = clearance.min(water.depth_m.abs());
                depth = depth.max(water.depth_m);
            } else if terrain.sea.is_none() {
                let alt = dist.max(min_r) - body.radius_m * k;
                clearance = clearance.min(alt.abs());
                depth = depth.max(-alt);
            }
        }
    }
    if !held_seen {
        *held = None;
    }
    cam.depth_m = depth;
    // Under water `update_nearest` (from the reference sphere) says 0: use the distance to the
    // sea surface or the seabed, which also brings the near plane in to millimetres at the surface.
    if clearance < cam.nearest_surface || depth > 0.0 {
        cam.nearest_surface = clearance.max(0.001);
        for mut p in &mut proj {
            if let Projection::Perspective(p) = p.as_mut() {
                // `min`: `ship_near_plane` may already have brought it closer for the hull.
                p.near = p.near.min(crate::camera::near_plane(cam.nearest_surface));
            }
        }
    }
}

/// Keep node world positions/orientations attached to their moving, rotating body.
pub(crate) fn update_node_transforms(
    time: Res<crate::universe::SimTime>,
    bodies: Query<(&SystemBody, Option<&Terrain>)>,
    mut nodes: Query<(&BodyAttached, Option<&CloudNode>, &Visibility, &mut UPosition, &mut UOrientation, &mut ScaleAnchor, &mut MeterScale)>,
) {
    for (node, cloud, vis, mut pos, mut rot, mut anchor, mut scale) in &mut nodes {
        if *vis == Visibility::Hidden {
            continue;
        }
        if let Ok((b, terrain)) = bodies.get(node.body) {
            // A cloud layer turns about the pole (FlipMap, Velocity); the shell stays on the
            // ellipsoid as long as the body is round about its pole, as every one with clouds is.
            let spin = cloud
                .zip(terrain)
                .and_then(|(c, t)| t.clouds.get(c.layer))
                .map_or(DQuat::IDENTITY, |l| DQuat::from_rotation_y(l.spin_at(time.jd)));
            let center = b.pos.offset_m(b.orient * b.to_drawn(spin * node.center));
            let orientation = b.orient * spin;
            if pos.0 != center {
                pos.0 = center;
            }
            if rot.0 != orientation {
                rot.0 = orientation;
            }
            if anchor.0 != b.pos {
                anchor.0 = b.pos;
            }
            // The body's size (`throw::BodyOverrides`): the node scales with it about the body's centre.
            let drawn = node.model_m.map_or_else(|| b.drawn_shape(), |m| DVec3::splat(m * b.scale()));
            if scale.0 != drawn {
                scale.0 = drawn;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Cloud layer material.

/// SE's HeightMapCloudsTerra inputs: 0 (cloudsFreq, cloudsOctaves, stripeZones, stripeTwist),
/// 1 (cycloneMagn, cycloneFreq, cycloneDensity, cycloneOctaves), 2 (Randomize, tidal lock +-1);
/// zeros (the port's own clouds) for mapped layers and giants. SE moves the k-th layer's (from 1)
/// Randomize by k (0.716, -0.239, 0.381) (FUN_1402fba00; 0 is the ground), so each has its pattern.
pub(crate) fn se_cloud_uniform(g: &se_core::surface_gen::SurfaceGen, tidal_lock: bool, procedural: bool, layer: usize) -> [Vec4; 3] {
    use se_core::surface_gen as sg;
    if !procedural || g.get(sg::CLOUDS_MAIN_FREQ).is_none() || (sg::bulk::NEPTUNE..=sg::bulk::BROWN_DWARF).contains(&g.classes.bulk) {
        return [Vec4::ZERO; 3];
    }
    let v = |i: usize| g.v(i);
    let k = (layer + 1) as f32;
    [
        Vec4::new(v(sg::CLOUDS_MAIN_FREQ), v(sg::CLOUDS_MAIN_OCTAVES).clamp(1.0, 12.0), v(sg::STRIPE_ZONES), v(sg::STRIPE_TWIST)),
        Vec4::new(v(sg::CYCLONE_MAGN), v(sg::CYCLONE_FREQ), v(sg::CYCLONE_DENSITY), v(sg::CYCLONE_OCTAVES).clamp(0.0, 8.0)),
        Vec4::new(
            v(sg::RANDOMIZE) + k * 0.716,
            v(sg::RANDOMIZE + 1) - k * 0.239,
            v(sg::RANDOMIZE + 2) + k * 0.381,
            if tidal_lock { 1.0 } else { -1.0 },
        ),
    ]
}

/// The fixed part of a cloud patch's material; its lighting is its node's [`PatchLight`].
#[derive(Clone, Copy, Debug, ShaderType)]
pub struct CloudUniform {
    /// Cloud tile sub-rectangle: xy offset, z size, w enabled.
    pub rect: Vec4,
    /// x opacity, y relief of the cloud tops (m; SE's `BumpHeight` with a `BumpMap`, else 0),
    /// z 1 when the map is the colour of an opaque layer (`CloudLayer::opaque_map`),
    /// w nominal radius (m), before the coarse shell is lifted for rasterization.
    pub params: Vec4,
    /// xyz: planet centre in node-local coordinates (m); w: planet radius (m).
    pub planet: Vec4,
    /// Procedural clouds (no texture): x coverage, y base frequency, z octaves, w enabled.
    pub proc: Vec4,
    /// x seed, y the layer's index in `Terrain::clouds`, z latitude belt strength, w the body's seed
    /// fraction (with `planet.w`, which body the volumetric clouds' record is for).
    pub proc2: Vec4,
    /// SE's terra clouds ([`se_cloud_uniform`]).
    pub se: [Vec4; 3],
    /// rgb: albedo (`CloudLayer::color`).
    pub color: Vec4,
    /// `CloudLayer::look`.
    pub look: Vec4,
    /// x: atmosphere enabled (the slot's), y: sun irradiance scale for the tables, z: the scattered
    /// light's scale relative to y, w unused (SkyLight is in `atm.look`).
    pub atm_flags: Vec4,
    pub atm: AtmosphereParamsUniform,
    /// The node's record in the material's light page.
    pub slot: u32,
}

#[derive(Asset, TypePath, Debug, Clone)]
pub struct CloudMaterial {
    u: CloudUniform,
    bindings: CloudBindings,
}

#[derive(AsBindGroup, Debug, Clone)]
pub struct CloudBindings {
    #[texture(1)]
    #[sampler(2)]
    pub clouds: Handle<Image>,
    /// The body's atmosphere tables (placeholders without one), as on [`PlanetMaterial`].
    #[texture(3, dimension = "3d")]
    #[sampler(4)]
    pub inscatter: Handle<Image>,
    #[texture(5)]
    pub transmittance: Handle<Image>,
    #[texture(6)]
    pub irradiance: Handle<Image>,
    /// The light page of the patch's node ([`PlanetMaterial::light_page`]).
    #[storage(7, read_only)]
    pub light_page: Handle<ShaderBuffer>,
    /// The volumetric clouds' weather cube and record (as on [`PlanetMaterial`]): for the body they
    /// draw, the weather shapes the shell's cover and the far cross-fade fades it.
    #[texture(8, dimension = "cube")]
    #[sampler(9)]
    pub cloud_weather: Handle<Image>,
    #[storage(10, read_only)]
    pub cloud_shadow: Handle<ShaderBuffer>,
    #[texture(25, dimension = "3d", sample_type = "float", filterable = false)]
    pub noise: Handle<Image>,
}

impl Material for CloudMaterial {
    fn vertex_shader() -> ShaderRef {
        "shaders/clouds.wesl".into()
    }
    fn fragment_shader() -> ShaderRef {
        "shaders/clouds.wesl".into()
    }
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }
    fn depth_bias(&self) -> f32 {
        // After the sky shells, which would otherwise hide it in daylight (see `SkyMaterial`).
        1.0e10
    }
    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        let vertex_layout = layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_NORMAL.at_shader_location(1),
            Mesh::ATTRIBUTE_UV_0.at_shader_location(2),
        ])?;
        descriptor.vertex.buffers = vec![vertex_layout];
        descriptor.primitive.cull_mode = None;
        if let Some(fragment) = descriptor.fragment.as_mut() {
            fragment.shader_defs.push("CLOUD_GRADIENTS".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glowing_atmospheres() {
        // None below SE's 644.211 K, or with self-emission off.
        assert_eq!(glow_color_atmo(600.0, 900.0, 1.0), Vec3::ZERO);
        assert_eq!(glow_color_atmo(2500.0, 2500.0, 0.0), Vec3::ZERO);
        // A 2500 K hot Jupiter: (2500/5572)^4 x 10^0.525 x 23.9 = 3.24 times a red Planck colour.
        let g = glow_color_atmo(2500.0, 2500.0, 1.0);
        let c = crate::blackholes::planck_lookup(2500.0);
        assert!((g.x as f64 / c[0] - 3.24).abs() < 0.05, "{g:?} {c:?}");
        assert!(g.x > g.y && g.y > g.z && g.z >= 0.0);
        // At 4000 K: 0.2656 x 10^0.877 x 1.226 = 2.45 (the gain falls as the Planck colour rises).
        assert!((glow_color_atmo(4000.0, 2500.0, 1.0).x as f64 / c[0] - 2.45).abs() < 0.05);
        // The colour follows the surface temperature.
        let w = glow_color_atmo(2500.0, 6000.0, 1.0);
        assert!(w.z / w.x > g.z / g.x);
    }

    #[test]
    fn only_fine_terra_tiles_opt_in_to_the_extra_gradient_pipeline() {
        use VertexNoise as V;
        assert_eq!(V::Terra.with_gradients(5999.0, true), V::TerraFine);
        for v in V::ALL {
            assert_eq!(v.with_gradients(6000.0, true), v);
            assert_eq!(v.with_gradients(400.0, false), v);
            assert_eq!(v.shader_defs().contains(&"TERRA_GRADIENTS"), v.uses_gradients());
        }
    }

    #[test]
    fn colour_noises_at_vertices_only_on_fine_nodes() {
        use VertexNoise as V;
        // An airless world (SE's generator 1) with young terrain, like RSN 0-7-460129-1254-197-12 4
        // (radius 2909.6 km): its finest noise feature is 2909.6 km / 2.218^7 = 11 km, so the nodes
        // carry the noises at their vertices up to cells of 11 km / 16 / 1.5 = 459 m (15 km edges).
        let mut b = crate::surface_tex::BiomeUniform::default();
        b.flags.x = 1.0;
        b.climate[4].w = 1.0;
        b.climate[7].z = 1.0;
        b.climate[7].w = 0.3;
        let r = 2_909_640.0;
        assert_eq!(vertex_noise(&b, false, 14_000.0, r), V::Selena);
        assert_eq!(vertex_noise(&b, false, 16_000.0, r), V::None);
        // Without young terrain the finest is the variation's, 2.6 times coarser.
        b.climate[7].w = 0.0;
        assert_eq!(vertex_noise(&b, false, 30_000.0, r), V::Selena);
        // Not for the procedural asteroids' own colour, or with the biomes off.
        b.climate[7].z = 2.0;
        assert_eq!(vertex_noise(&b, false, 100.0, r), V::None);
        assert_eq!(vertex_noise(&b, true, 100.0, r), V::Selena);
        b.climate[7].z = 1.0;
        b.flags.x = 0.0;
        assert_eq!(vertex_noise(&b, false, 100.0, r), V::None);

        // A terra world (generator 0) like RSN 0-7-460129-1254-197-12 2 (radius 4376 km): the
        // albedo variation's finest feature is 16.6 km (nodes up to 22 km), the climate ridges' by
        // hillsFreq 400 and hillsMagn 0.13 are 339 m (nodes up to 452 m).
        b.flags.x = 1.0;
        b.climate[7] = Vec4::new(400.0, 0.13, 0.0, 0.0);
        b.climate[5].y = 800.0;
        let r = 4_376_000.0;
        // Coarser nodes split it: the warp's finest features (1.3 radii) fit even the roots'.
        assert_eq!(vertex_noise(&b, false, 23_000.0, r), V::TerraPartial);
        assert_eq!(vertex_noise(&b, false, r * std::f32::consts::FRAC_PI_2, r), V::TerraPartial);
        assert_eq!(vertex_noise(&b, false, 20_000.0, r), V::Terra);
        assert_eq!(vertex_noise(&b, false, 500.0, r), V::Terra);
        assert_eq!(vertex_noise(&b, false, 400.0, r), V::TerraClimate);
        // With plants the humidity's 9.6 km features are the finest of the first set.
        b.flags.z = 1.0;
        assert_eq!(vertex_noise(&b, false, 20_000.0, r), V::TerraPartial);
        assert_eq!(vertex_noise(&b, false, 12_000.0, r), V::Terra);
        // Not SE's generator (the designed biomes of Earth and other catalog worlds).
        b.climate[4].w = 0.0;
        assert_eq!(vertex_noise(&b, false, 100.0, r), V::None);
    }

    #[test]
    fn sea_reach_follows_se() {
        // 2 / WaterParams.z: 200 km at sea level, 2 km from WaterVisibilityHeight (10 km) up.
        assert!((water_reach_m(1.0, 3).unwrap() - 199_980.2).abs() < 0.1);
        assert_eq!(water_reach_m(5_000.0, 3), Some(101_000.0));
        assert_eq!(water_reach_m(20_000.0, 2), Some(2_000.0));
        // Under water, and on Oceanic and Superoceanic worlds, everywhere.
        assert_eq!(water_reach_m(-3.0, 3), None);
        assert_eq!(water_reach_m(50_000.0, 4), None);
        assert_eq!(water_reach_m(50_000.0, 5), None);
    }

    #[test]
    fn normal_offset_is_flat_on_a_smooth_sphere() {
        let up = DVec3::new(0.3, 0.8, -0.52).normalize();
        assert!(decode_normal_offset(encode_normal_offset(up, up)).length() < 1e-4);
    }

    #[test]
    fn normal_offset_round_trips_finer_on_gentle_slopes() {
        let up = DVec3::new(0.0, 1.0, 0.0);
        for (tilt, tol) in [(0.01, 0.002), (0.1, 0.004), (0.6, 0.02)] {
            let n = DVec3::new(tilt, 1.0, 0.0).normalize();
            let back = (up.as_vec3() + decode_normal_offset(encode_normal_offset(n, up))).normalize();
            assert!((back - n.as_vec3()).length() < tol, "tilt {tilt}: {back} vs {n}");
        }
    }

    #[test]
    fn water_display_fades_over_se_overlay_times() {
        let mut w = WaterDisplay { show: false, ..Default::default() };
        w.step(0.175);
        assert!((w.level - 0.5).abs() < 1e-5, "{}", w.level);
        w.step(1.0);
        assert_eq!(w.level, 0.0);
        w.show = true;
        w.step(0.1);
        assert!((w.level - 0.5).abs() < 1e-5);
        w.step(1.0);
        assert_eq!(w.level, 1.0);
    }

    #[test]
    fn self_emission_scale() {
        assert_eq!(SelfEmission::default().scale(), 1.0);
        assert_eq!(SelfEmission { enabled: true, bright: 2.5 }.scale(), 2.5);
        assert_eq!(SelfEmission { enabled: false, bright: 2.5 }.scale(), 0.0);
    }

    #[test]
    fn orbital_filter_preserves_linear_light_and_coverage() {
        let pixels = [0u8, 64, 255, 0, 255, 64, 0, 255].repeat(4);
        for srgb in [true, false] {
            let mut image = Image::new(
                Extent3d { width: 4, height: 2, depth_or_array_layers: 1 },
                TextureDimension::D2,
                pixels.clone(),
                if srgb { TextureFormat::Rgba8UnormSrgb } else { TextureFormat::Rgba8Unorm },
                RenderAssetUsages::RENDER_WORLD,
            );
            orbital_mips(&mut image, srgb);
            assert_eq!(image.texture_descriptor.mip_level_count, 3);
            let data = image.data.unwrap();
            assert_eq!(&data[..32], pixels.as_slice());
            let grey = if srgb { 188 } else { 128 };
            assert_eq!(&data[32..], &[grey, 64, grey, 128].repeat(3));
        }
    }

    #[test]
    fn normal_offset_mips_average() {
        let flat = encode_offset(Vec3::ZERO);
        let level0: Vec<u8> = (0..4).flat_map(|_| [flat[0], flat[1], flat[2], 200]).collect();
        let (all, levels) = with_mips(level0, 2);
        assert_eq!(levels, 2);
        assert!(decode_normal_offset([all[16], all[17], all[18]]).length() < 1e-4);
        assert_eq!(all[19], 200);
    }

    pub(super) fn test_terrain(radius: f64) -> Terrain {
        let rec = BodyRecord {
            tag: se_core::catalog::BodyTag::Planet,
            names: vec!["Test".into()],
            parent: String::new(),
            class: None,
            radius_km: radius / 1000.0,
            mass_kg: 6.0e24,
            oblateness: 0.0,
            color: None,
            albedo: 0.3,
            orbit: None,
            rotation: Default::default(),
            lock: Default::default(),
            source: String::new(),
            block: Default::default(),
        };
        use se_core::surface_gen as sg;
        let surf_gen = sg::SurfaceGen { p: [sg::UNSET; sg::N_PARAMS], color: None, classes: Default::default() };
        Terrain::new(radius, &rec, 288.0, 288.0, surf_gen, None, 5.0)
    }

    #[test]
    fn matching_footing_only_replaces_ready_complete_subtrees() {
        let [west, east, far, _] = TileKey::root(CubeFace::PosZ).children();
        let mut visible = vec![west];
        visible.extend(east.children());
        visible.extend(far.children());
        visible.sort_unstable();
        let original = visible.clone();
        let dirs = std::array::from_fn(|i| CubeFace::PosZ.uv_to_dir(0.5 + (i as f64 - 4.) * 1e-7, 0.25));
        match_footing(&mut visible, &dirs, |_| false);
        assert_eq!(visible, original);
        match_footing(&mut visible, &dirs, |k| k == east);
        let mut expected = vec![west, east];
        expected.extend(far.children());
        assert_eq!(visible, expected);
        match_footing(&mut visible, &dirs, |_| panic!("already aligned"));
        assert_eq!(visible, expected);

        // Across a cube face, the two tiles have no common parent.
        let z = TileKey::root(CubeFace::PosZ);
        let x = TileKey::root(CubeFace::PosX);
        visible = vec![z];
        visible.extend(x.children());
        visible.sort_unstable();
        let seam = std::array::from_fn(|i| DVec3::new(1. + (i as f64 - 4.) * 1e-7, 0., 1.).normalize());
        match_footing(&mut visible, &seam, |k| k == x);
        let mut expected = vec![z, x];
        expected.sort_unstable();
        assert_eq!(visible, expected);
    }

    #[test]
    fn row_sampler_crosses_edges_and_keeps_the_deepest_fallback() {
        let mut t = test_terrain(6_371_000.);
        for (i, face) in [CubeFace::PosZ, CubeFace::PosX].into_iter().enumerate() {
            let root = TileKey::root(face);
            t.node_heights.insert(root, Arc::new(vec![-0.5; GRID * GRID]));
            for (j, child) in root.children().into_iter().enumerate() {
                t.node_heights.insert(child, Arc::new((0..GRID * GRID)
                    .map(|a| (10 * i + j) as f32 + a as f32 * 0.0001).collect()));
                // The root on PosX is off screen. Its left half has no
                // loaded child. Caching it would cover the right half.
                if i == 1 && j % 2 == 0 { t.node_heights.remove(&child); }
                if i == 0 { t.visible.push(child); }
            }
        }
        let ground = t.collision_sampler();
        let mut sample = ground.row_sampler();
        for v in [0., 0.2, 0.5, 0.85, 1.] {
            for face in [CubeFace::PosZ, CubeFace::PosX, CubeFace::PosZ] {
                for i in 0..=200 {
                    let d = face.uv_to_dir(i as f64 / 200., v);
                    assert_eq!(sample(d), ground.ground_height(d));
                }
            }
        }
    }

    #[test]
    fn level_changes_under_a_hull_do_not_raise_one_edge_before_the_other() {
        let mut t = test_terrain(6_371_000.);
        let [west, east, ..] = TileKey::root(CubeFace::PosZ).children();
        for parent in [west, east] {
            t.node_heights.insert(parent, Arc::new(vec![2.; GRID * GRID]));
        }
        let split = |t: &mut Terrain, key: TileKey, z: f32| {
            t.visible.retain(|&k| k != key);
            for child in key.children() {
                t.node_heights.insert(child, Arc::new(vec![z; GRID * GRID]));
                t.visible.push(child);
            }
            t.visible.sort();
        };
        t.visible.push(west);
        split(&mut t, east, 26.);
        let at = |offset| CubeFace::PosZ.uv_to_dir(0.5 + offset, 0.25);
        let dirs = [at(-1e-7), at(0.), at(1e-7)];
        assert_eq!(t.ground_height(dirs[0]), Some(2.));
        assert_eq!(t.ground_height(dirs[2]), Some(26.));
        let footprint = std::array::from_fn(|i| dirs[i % 3]);
        assert_eq!(t.landing_surface(&footprint), Some(2.));
        let mut partial = t.collision_sampler();
        partial.align_contact(&dirs);
        assert!(dirs.iter().all(|&d| partial.ground_height(d) == Some(2.)));

        // When a genuine step exists at equal resolution, preserve it.
        split(&mut t, west, 25.);
        assert_eq!(t.landing_surface(&footprint), Some(26.));
        let mut ready = t.collision_sampler();
        ready.align_contact(&dirs);
        assert_eq!(ready.ground_height(dirs[0]), Some(25.));
        assert_eq!(ready.ground_height(dirs[2]), Some(26.));
        assert!(dirs.iter().all(|&d| partial.ground_height(d) == Some(2.)));
    }

    #[test]
    fn a_collision_field_keeps_the_same_ground_and_water_across_rows() {
        // The first half of a physics grid can be complete before the
        // parent is exchanged for its children. The seam crosses the feet.
        struct Crater;
        impl GroundDent for Crater {
            fn dent_m(&self, _: DVec3) -> Option<f64> { Some(-2.) }
            fn sea(&self, _: DVec3) -> Option<f64> { Some(0.) }
            fn molten_nearby(&self) -> bool { false }
            fn reach_m(&self) -> f64 { 2. }
        }
        let mut t = test_terrain(6_371_000.);
        t.has_ocean = true;
        let root = TileKey { face: CubeFace::PosZ, level: 0, col: 0, row: 0 };
        t.visible.push(root);
        t.node_heights.insert(root, Arc::new(vec![-3.; GRID * GRID]));
        let first = t.collision_sampler();
        let radius = t.radius;
        let at = |row: i32| DVec3::new(0., row as f64 * 0.75, radius).normalize();
        assert_eq!(first.ground_height(at(-1)), Some(-3.));

        t.visible = root.children().to_vec();
        t.visible.sort();
        for &child in &t.visible {
            t.node_heights.insert(child, Arc::new(vec![4.5; GRID * GRID]));
        }
        t.set_dent(Some(Arc::new(Crater)));
        let next = t.collision_sampler();
        t.set_dent(None);
        for i in -3..=3 {
            let dir = at(i);
            assert_eq!(first.ground_height(dir), Some(-3.));
            assert!(first.admits_sea(dir));
            assert_eq!(next.ground_height(dir), Some(2.5));
            assert!(!next.admits_sea(dir));
            assert_eq!(t.ground_height(dir), Some(4.5));
            assert!(t.admits_sea(dir));
        }
        // Impact seeding must still read the untouched rock.
        t.set_dent(Some(Arc::new(Crater)));
        assert_eq!(t.ground_sampler().ground_height(DVec3::Z), Some(4.5));
    }

    #[test]
    fn street_lighting_checks_the_lot_under_the_character() {
        let mut t = test_terrain(2.0e6);
        let key = TileKey { face: CubeFace::PosX, level: 2, col: 2, row: 1 };
        let mut rows = [0; GRID - 1];
        rows[3] = (1 << 31) | (1 << 16);
        t.town_blocks.insert(key, rows);
        let dir = |x: f64, y: f64| key.face.uv_to_dir(0.5 + x / 128.0, 0.25 + y / 128.0);
        assert!(t.town_blocked(dir(31.5, 3.5), 2));
        assert!(t.town_blocked(dir(16.5, 3.5), 2));
        assert!(!t.town_blocked(dir(15.5, 3.5), 2));
        assert!(!t.town_blocked(dir(31.5, 4.5), 2));
        assert!(!t.town_blocked(dir(32.5, 3.5), 2));
    }

    #[test]
    fn ground_draw_keeps_all_four_edge_walls_and_a_separate_height_grid() {
        let t = test_terrain(6.4e6);
        let node = build_node(BuildInput {
            snow: None,
            key: TileKey { face: CubeFace::PosZ, level: 13, row: 3100, col: 4010 },
            radius: t.radius,
            surface: t.surface.clone(),
            layers: Arc::new(TerrainLayers { color: None, water: None, bump: None, lights: None, clouds: Vec::new() }),
            vfs: Arc::new(Vfs::new()),
            caches: default(),
            textures: Vec::new(),
            cloud_radii: Vec::new(),
            proc: t.proc.clone(),
            lava: lava::Source::Off,
            ocean: false,
            generated: None,
            settled: false,
            regions: Vec::new(),
            roads: None,
        });
        let grid = GRID * GRID;
        assert_eq!(node.grid_heights.len(), grid);
        assert_eq!(node.mesh.count_vertices(), grid + 4 * GRID);
        let indices: Vec<_> = node.mesh.indices().unwrap().iter().collect();
        let (surface, walls) = indices.split_at((GRID - 1) * (GRID - 1) * 6);
        assert!(surface.iter().all(|&i| i < grid));
        assert_eq!(walls.len(), 4 * (GRID - 1) * 12);
        let mut seen = [false; 4 * GRID];
        for tri in walls.chunks_exact(3) {
            assert!(tri.iter().any(|&i| i < grid) && tri.iter().any(|&i| i >= grid));
            for &i in tri {
                if i >= grid {
                    seen[i - grid] = true;
                } else {
                    assert!(i < GRID || i >= grid - GRID || i % GRID == 0 || i % GRID == GRID - 1);
                }
            }
        }
        assert!(seen.into_iter().all(|used| used));
    }

    #[test]
    fn light_pages_keep_their_size_and_records() {
        let mut buffers = Assets::<ShaderBuffer>::default();
        let mut pages = LightPages::default();
        let slots: Vec<u32> = (0..70).map(|_| pages.alloc(&mut buffers)).collect();
        assert_eq!(slots, (0..70).collect::<Vec<_>>());
        assert_eq!(pages.pages.len(), 2);
        // Freed slots are taken again, lowest first, before any new one.
        pages.release(66);
        pages.release(5);
        assert_eq!([pages.alloc(&mut buffers), pages.alloc(&mut buffers), pages.alloc(&mut buffers)], [5, 66, 70]);
        let rec = PatchLight {
            sun_dir: Vec4::new(0.6, 0.8, 0.0, 0.7),
            sun_color: Vec4::new(1.0, 0.9, 0.8, 1.0),
            light_dir: [Vec4::new(0.0, 1.0, 0.0, 1.0); MAX_LIGHTS - 1],
            levels: Vec4::new(0.01, 1.5, 1.0, 0.5),
            flags: Vec4::new(1.0, 2.2, 0.0, 0.0),
            ..Default::default()
        };
        pages.set(67, rec);
        assert!(!pages.pages[0].dirty && pages.pages[1].dirty);
        pages.upload(&mut buffers);
        assert!(!pages.pages[1].dirty);
        // Setting the same record again changes nothing.
        pages.set(67, rec);
        assert!(!pages.pages[1].dirty);
        // A page is always the same size (a resize would rebuild its materials), and reads back.
        assert_eq!(PatchLight::min_size().get(), 768);
        for p in &pages.pages {
            assert_eq!(buffers.get(&p.buffer).unwrap().buffer_size(), 768 * LIGHT_PAGE_SLOTS as u64);
        }
        let b = buffers.get(&pages.pages[1].buffer).unwrap();
        let bevy::render::storage::ShaderBufferData::Initialized { data, .. } = &b.data else { panic!() };
        let back: Vec<PatchLight> = encase::StorageBuffer::new(&data[..]).create().unwrap();
        assert_eq!(back[3], rec);
        assert_eq!(pages.page(67).1, 3);
    }

    // The walk before the horizon was cached and `visible` sorted once (02-3), for the test below.
    fn old_horizon_gap(key: TileKey, cam_body: DVec3, top: f64, floor: f64) -> f64 {
        let rc = cam_body.length();
        if rc <= 0.0 {
            return -1.0;
        }
        let r0 = floor.min(rc);
        let horizon = (r0 / rc).clamp(-1.0, 1.0).acos() + (r0 / top.max(r0)).clamp(-1.0, 1.0).acos();
        let ang = cam_body.normalize().dot(key.center_dir()).clamp(-1.0, 1.0).acos();
        ang - (horizon + node_angle(key.level) + 0.01)
    }

    fn old_beyond_horizon(key: TileKey, cam_body: DVec3, top: f64, floor: f64) -> bool {
        old_horizon_gap(key, cam_body, top, floor) > 0.0
    }

    fn old_select(t: &mut Terrain, key: TileKey, cam_body: &DVec3, frame: u64, visible: &mut Vec<TileKey>, requests: &mut Vec<TileKey>, scale: f64) -> bool {
        if let Some(slot) = t.nodes.get_mut(&key) {
            slot.last_used = frame;
        }
        if key.level > 0 && old_beyond_horizon(key, *cam_body, t.cull_top(), t.horizon_floor) {
            return true;
        }
        let ready = |t: &Terrain, k: &TileKey| t.nodes.get(k).is_some_and(|s| matches!(s.state, NodeState::Ready(..)) && s.ready_frame < frame);
        if wants_split(key, key.center_dir(), t.radius, *cam_body, scale, height_range(t, key), default()) {
            let children = key.children();
            let all_ready = children.iter().all(|c| ready(t, c) || old_beyond_horizon(*c, *cam_body, t.cull_top(), t.horizon_floor));
            if all_ready {
                for c in children {
                    if !t.nodes.contains_key(&c) && old_horizon_gap(c, *cam_body, t.cull_top(), t.horizon_floor) < node_angle(c.level) {
                        requests.push(c);
                    }
                }
                let mut ok = true;
                for c in children {
                    ok &= old_select(t, c, cam_body, frame, visible, requests, scale);
                }
                if ok {
                    return true;
                }
            } else {
                for c in children {
                    if let Some(slot) = t.nodes.get_mut(&c) {
                        slot.last_used = frame;
                    } else if !old_beyond_horizon(c, *cam_body, t.cull_top(), t.horizon_floor) {
                        requests.push(c);
                    }
                }
            }
        }
        if ready(t, &key) {
            if let Err(pos) = visible.binary_search(&key) {
                visible.insert(pos, key);
            }
            true
        } else {
            if !t.nodes.contains_key(&key) {
                requests.push(key);
            }
            false
        }
    }

    #[test]
    fn select_walk_matches_the_old_one() {
        let radius = 6.4e6;
        // On the ground, low, high, far, and at the centre; the camera drifts each frame.
        for (alt, dir) in [(2.0, DVec3::new(0.3, -0.5, 0.8)), (300.0, DVec3::new(-0.9, 0.1, 0.2)), (4.0e5, DVec3::X), (2.0e7, DVec3::new(0.2, 0.9, -0.4)), (-radius, DVec3::Y)] {
            let (mut a, mut b) = (test_terrain(radius), test_terrain(radius));
            for frame in 1..60u64 {
                let d = (dir.normalize() + DVec3::new(0.0, 1e-7, 2e-7) * frame as f64).normalize();
                let cam = d * (radius + alt);
                let (mut va, mut ra, mut vb, mut rb) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
                for face in CubeFace::ALL {
                    old_select(&mut a, TileKey::root(face), &cam, frame, &mut va, &mut ra, 1.0);
                }
                select_all(&mut b, &cam, frame, &mut vb, &mut rb, 1.0, default());
                assert_eq!((&va, &ra), (&vb, &rb), "alt {alt} frame {frame}");
                // The requested nodes are ready the next frame, some of them with relief.
                for (i, k) in ra.iter().enumerate().take(400) {
                    for t in [&mut a, &mut b] {
                        t.nodes.entry(*k).or_insert(NodeSlot { state: NodeState::Ready(Entity::PLACEHOLDER, Vec::new()), last_used: frame, ready_frame: frame, light_gen: 0, light: 0 });
                        if i % 3 == 0 {
                            t.node_hrange.insert(*k, (-50.0, 900.0 + i as f32));
                        }
                    }
                }
            }
            let used = |t: &Terrain| t.nodes.iter().map(|(k, s)| (*k, s.last_used)).collect::<std::collections::BTreeMap<_, _>>();
            assert_eq!(used(&a), used(&b));
            assert!(a.nodes.len() > 20, "alt {alt}: {} nodes", a.nodes.len());
            if alt == 2.0 {
                assert!(a.nodes.len() > 1000 && a.nodes.keys().any(|k| k.level >= 15), "{} nodes", a.nodes.len());
            }
        }
    }

    #[test]
    fn visibility_pass_skips_only_the_same_inputs() {
        let mut t = test_terrain(6.4e6);
        let k = |l| TileKey::root(CubeFace::ALL[l]);
        t.visible = vec![k(0), k(1)];
        // Never run (or everything hidden since): the pass must run.
        assert!(!vis_inputs_same(&t, &[k(0), k(1)], &[None], true));
        t.vis_inputs = Some((vec![None, Some(vec![k(2)])], true));
        assert!(vis_inputs_same(&t, &[k(0), k(1)], &[None, Some(vec![k(2)])], true));
        assert!(!vis_inputs_same(&t, &[k(0)], &[None, Some(vec![k(2)])], true));
        assert!(!vis_inputs_same(&t, &[k(0), k(1)], &[None, Some(vec![k(2)])], false));
        assert!(!vis_inputs_same(&t, &[k(0), k(1)], &[None, Some(vec![])], true));
        // A layer that starts or stops turning changes shape, even with no patches.
        t.vis_inputs = Some((vec![None, Some(vec![])], true));
        assert!(!vis_inputs_same(&t, &[k(0), k(1)], &[None, None], true));
        assert!(!vis_inputs_same(&t, &[k(0), k(1)], &[None], true));
    }

    /// Times one walk, old and new, over a settled tree 2 m above a 6400 km planet:
    /// `cargo test -p se_engine --release bench_select -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_select() {
        let radius = 6.4e6;
        let mut t = test_terrain(radius);
        t.clouds.push(CloudLayer::from_block(&se_core::sc::Block::default(), radius, 1.0));
        let cam = DVec3::new(0.31, 0.83, 0.47).normalize() * (radius + 2.0);
        let mut frame = 1;
        for _ in 0..400 {
            frame += 1;
            let (mut v, mut r) = (Vec::new(), Vec::new());
            select_all(&mut t, &cam, frame, &mut v, &mut r, 1.0, default());
            r.sort();
            r.dedup();
            if r.is_empty() {
                break;
            }
            for k in r {
                t.nodes.insert(k, NodeSlot { state: NodeState::Ready(Entity::PLACEHOLDER, Vec::new()), last_used: frame, ready_frame: frame, light_gen: 0, light: 0 });
                t.node_hrange.insert(k, ((k.row % 7) as f32 * -10.0, (k.col % 5) as f32 * 30.0 + 50.0));
            }
        }
        let n = 3000;
        let (mut vo, mut vn) = (Vec::new(), Vec::new());
        for round in 0..3 {
            let t0 = std::time::Instant::now();
            for _ in 0..n {
                frame += 1;
                let (mut v, mut r) = (Vec::new(), Vec::new());
                for face in CubeFace::ALL {
                    old_select(&mut t, TileKey::root(face), &cam, frame, &mut v, &mut r, 1.0);
                }
                vo = std::hint::black_box(v);
            }
            let old = t0.elapsed().as_secs_f64() * 1e3 / n as f64;
            let t1 = std::time::Instant::now();
            for _ in 0..n {
                frame += 1;
                let (mut v, mut r) = (Vec::new(), Vec::new());
                select_all(&mut t, &cam, frame, &mut v, &mut r, 1.0, default());
                vn = std::hint::black_box(v);
            }
            let new = t1.elapsed().as_secs_f64() * 1e3 / n as f64;
            // The poll loop's old key scan (nothing loading once settled) against the loading list.
            let t2 = std::time::Instant::now();
            let mut hits = 0;
            for _ in 0..n {
                hits += t.nodes.values().filter(|n| matches!(n.state, NodeState::Loading(_))).count();
                let keys: Vec<TileKey> = t.nodes.keys().copied().collect();
                let start = std::time::Instant::now();
                for key in keys {
                    if start.elapsed().as_secs_f32() * 1000.0 >= 10.0 {
                        break;
                    }
                    let slot = t.nodes.get_mut(&key).unwrap();
                    let NodeState::Loading(_) = &mut slot.state else { continue };
                    hits += 1;
                }
            }
            let poll = t2.elapsed().as_secs_f64() * 1e3 / n as f64;
            println!("round {round}: {} nodes, {} visible: walk old {old:.3} ms, new {new:.3} ms; old poll scan {poll:.3} ms ({hits})", t.nodes.len(), vn.len());
        }
        assert_eq!(vo, vn);
    }

    // update_eclipses before it skipped the bodies under half a pixel (04-4), for the test below.
    fn old_update_eclipses(
        switches: Res<crate::switches::RenderSwitches>,
        mut set: ParamSet<(Query<(&SystemBody, Option<&Terrain>)>, Query<(&SystemBody, &BodyLighting, &mut Terrain)>)>,
    ) {
        let occluders: Vec<(ObjectRef, UPos, f64, bool)> = set
            .p0()
            .iter()
            .filter(|(b, _)| !b.star && b.radius_m > 1000.0)
            .map(|(b, t)| (b.obj, b.pos, b.radius_m, t.is_some_and(|t| t.atmosphere.is_some())))
            .collect();
        for (body, light, mut terrain) in &mut set.p1() {
            let mut e = EclipseUniform::default();
            let star_dist = light.star_pos.delta_m(body.pos).length();
            if switches.eclipses && body.px_radius > 0.5 && light.star_radius_m > 0.0 && star_dist > 0.0 {
                let a_s = (light.star_radius_m / star_dist).min(1.0).asin();
                let mut found: Vec<(f64, Vec4)> = Vec::new();
                for &(obj, pos, r_o, atm) in &occluders {
                    if obj == body.obj {
                        continue;
                    }
                    let w = body.pos.delta_m(pos);
                    let to_star = light.star_pos.delta_m(pos).normalize_or(DVec3::Y);
                    let t = -w.dot(to_star);
                    if t <= 0.0 {
                        continue;
                    }
                    let perp = (w + to_star * t).length();
                    if perp > body.radius_m + r_o + t * a_s {
                        continue;
                    }
                    let rel = -w / body.radius_m;
                    let r = (r_o / body.radius_m) as f32;
                    found.push((r_o / w.length(), rel.as_vec3().extend(if atm { -r } else { r })));
                }
                found.sort_by(|a, b| b.0.total_cmp(&a.0));
                for (i, (_, o)) in found.iter().take(4).enumerate() {
                    e.occ[i] = *o;
                }
                e.info = Vec4::new(a_s as f32, found.len().min(4) as f32, 0.0, 0.0);
            }
            if e != terrain.eclipse {
                terrain.eclipse = e;
            }
        }
    }

    /// Times update_eclipses, old and new, over 2500 bodies of which 3 are resolved:
    /// `cargo test -p se_engine --release bench_eclipses -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_eclipses() {
        for (name, new) in [("old", false), ("new", true), ("old", false), ("new", true)] {
            let mut w = World::new();
            w.insert_resource(crate::switches::RenderSwitches::default());
            let mut s = Schedule::default();
            if new {
                s.add_systems(update_eclipses);
            } else {
                s.add_systems(old_update_eclipses);
            }
            let light = BodyLighting { star_radius_m: 7.0e8, ..Default::default() };
            for i in 0..2500u32 {
                let a = i as f64;
                let p = DVec3::new(a.sin(), (a * 1.7).cos(), (a * 0.3).sin()) * 1.5e11 * (1.0 + 0.001 * a);
                let b = SystemBody { px_radius: if i < 3 { 50.0 } else { 0.01 }, ..SystemBody::new(ObjectRef::Body(i), 1.0e6, false, UPos::ZERO.offset_m(p), DQuat::IDENTITY, DVec3::ONE) };
                w.spawn((b, light, test_terrain(1.0e6)));
            }
            s.run(&mut w);
            let n = 300;
            let t0 = std::time::Instant::now();
            for _ in 0..n {
                s.run(&mut w);
            }
            println!("{name}: {:.3} ms", t0.elapsed().as_secs_f64() * 1e3 / n as f64);
        }
    }

    #[test]
    fn eclipses_match_visiting_every_body() {
        let mut worlds: Vec<(World, Schedule)> = (0..2)
            .map(|i| {
                let mut w = World::new();
                w.insert_resource(crate::switches::RenderSwitches::default());
                let mut s = Schedule::default();
                if i == 0 {
                    s.add_systems(old_update_eclipses);
                } else {
                    s.add_systems(update_eclipses);
                }
                (w, s)
            })
            .collect();
        let au = 1.5e11;
        let light = BodyLighting { star_radius_m: 7.0e8, ..Default::default() };
        let body = |i: u32, x: f64, y: f64, r: f64, px: f64| SystemBody {
            px_radius: px,
            ..SystemBody::new(ObjectRef::Body(i), r, false, UPos::ZERO.offset_m(DVec3::new(x, y, 0.0)), DQuat::IDENTITY, DVec3::ONE)
        };
        let atm = || AtmosphereGpu {
            params: se_core::atm::AtmParams {
                radius_ground: 6360.0,
                radius_top: 6420.0,
                rayleigh_h: 8.0,
                mie_h: 1.2,
                rayleigh_beta: [0.0; 3],
                mie_sca_beta: [0.0; 3],
                mie_ext_beta: [0.0; 3],
                mie_g: 0.8,
                mie_fade: 0.1,
            },
            inscatter: Handle::default(),
            transmittance: Handle::default(),
            irradiance: Handle::default(),
        };
        let mut ids = Vec::new();
        for (w, _) in &mut worlds {
            let mut e = Vec::new();
            // A lit planet, a moon with an atmosphere and one without shading it, a body with no
            // terrain in front of both, one behind, and small far bodies.
            e.push(w.spawn((body(0, au, 0.0, 6.4e6, 40.0), light, test_terrain(6.4e6))).id());
            let mut moon = test_terrain(1.7e6);
            moon.atmosphere = Some(atm());
            e.push(w.spawn((body(1, au - 4.0e8, 2.0e6, 1.7e6, 3.0), light, moon)).id());
            e.push(w.spawn((body(2, au - 3.0e8, -1.0e6, 1.7e6, 2.0), light, test_terrain(1.7e6))).id());
            e.push(w.spawn(body(3, au - 6.0e8, 0.5e6, 2.5e6, 0.2)).id());
            e.push(w.spawn((body(4, au + 4.0e8, 0.0, 1.0e6, 0.1), light, test_terrain(1.0e6))).id());
            for i in 5..12 {
                e.push(w.spawn((body(i, au + 1.0e9 * i as f64, 0.0, 2.0e5, 0.01), light, test_terrain(2.0e5))).id());
            }
            ids.push(e);
        }
        assert_eq!(ids[0], ids[1]);
        let ids = ids[0].clone();
        // Frame by frame: as set up, the planet under half a pixel, back, the moon moving out of
        // line, the eclipses switched off and on, and the planet removed.
        for frame in 0..8 {
            for (w, s) in &mut worlds {
                match frame {
                    1 => w.get_mut::<SystemBody>(ids[0]).unwrap().px_radius = 0.3,
                    2 => w.get_mut::<SystemBody>(ids[0]).unwrap().px_radius = 40.0,
                    3 => w.get_mut::<SystemBody>(ids[1]).unwrap().pos = UPos::ZERO.offset_m(DVec3::new(au - 4.0e8, 5.0e7, 0.0)),
                    4 => w.resource_mut::<crate::switches::RenderSwitches>().eclipses = false,
                    5 => w.resource_mut::<crate::switches::RenderSwitches>().eclipses = true,
                    6 => w.get_mut::<SystemBody>(ids[1]).unwrap().pos = UPos::ZERO.offset_m(DVec3::new(au - 4.0e8, 2.0e6, 0.0)),
                    7 => {
                        w.despawn(ids[0]);
                    }
                    _ => {}
                }
                s.run(w);
            }
            let eclipses = |w: &World| ids.iter().map(|e| w.get::<Terrain>(*e).map(|t| t.eclipse)).collect::<Vec<_>>();
            assert_eq!(eclipses(&worlds[0].0), eclipses(&worlds[1].0), "frame {frame}");
            if frame == 0 {
                let e = worlds[0].0.get::<Terrain>(ids[0]).unwrap().eclipse;
                assert!(e.info.y >= 2.0 && e.occ.iter().any(|o| o.w < 0.0), "{e:?}");
            }
        }
    }

    /// The ground's and the cloud layers' uniforms are their shaders' structs field for field: `PlanetUniform` is
    /// planet.wesl's `Planet`, `CloudUniform` is clouds.wesl's `Clouds`, and
    /// clouds.wesl declares the light record a second time.
    #[test]
    fn the_grounds_records_match_the_shaders() {
        use crate::shader_text::{assert_same_record, shader, source};
        use crate::surface_tex::{BIOME_SLOTS, SOIL_SLOTS, CLIMATE_VECS};
        let rust = source("terrain.rs");
        let structs = [("AtmosphereParamsUniform", "AtmParams"), ("BiomeUniform", "Biomes"), ("crate::eclipse::EclipseLight", "EclipseLight")];
        let ground = shader("planet.wesl");
        assert_same_record(&rust, "PlanetUniform", &ground, "Planet", &[], &structs);
        assert_same_record(
            &source("surface_tex.rs"), "BiomeUniform", &ground, "Biomes",
            &[("BIOME_SLOTS", BIOME_SLOTS), ("SOIL_SLOTS", SOIL_SLOTS), ("CLIMATE_VECS", CLIMATE_VECS)], &[],
        );
        let clouds = shader("clouds.wesl");
        assert_same_record(&rust, "CloudUniform", &clouds, "Clouds", &[], &structs);
        assert_same_record(&rust, "PatchLight", &clouds, "PatchLight", &[("MAX_LIGHTS", MAX_LIGHTS)], &structs);
    }
}
