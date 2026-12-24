//! The star system around the observer.
//!
//! SpaceEngine only fully simulates the system the camera is in. We pick the
//! nearest catalog star, spawn an entity for every star/body of its system, keep
//! their positions and orientations current from the ephemeris and decide how
//! each one is drawn: a precise point sprite when it is tiny on screen, or a
//! sphere / terrain when it is resolved.

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::math::{DQuat, DVec3};
use bevy::prelude::*;
use se_core::catalog::{BodyTag, ObjectRef};
use se_core::ephemeris::Ephemeris;
use se_core::star::StarKind;
use se_core::units::{METERS_PER_AU, METERS_PER_PC};
use se_core::upos::UPos;

use bevy::tasks::{AsyncComputeTaskPool, Task, futures::check_ready};

use crate::atmosphere::AtmLoad;
use crate::camera::{FlyCamera, MainCamera};
use crate::data::SeData;
use crate::stars::{StarMaterial, StarSettings, SunSpriteMaterial, build_sprite_mesh, push_star, star_render_color, uniforms_for};
use crate::universe::{MeterScale, SimTime, UOrientation, UPosition, UniverseSet};

mod suns;
pub(crate) use suns::{Lit, lights_at, main_light, shown, sun_list};

/// Marks every entity owned by the active system (despawned on system change).
#[derive(Component)]
pub struct SystemMember;

#[derive(Component, Debug, Clone)]
pub struct SystemBody {
    pub obj: ObjectRef,
    pub radius_m: f64,
    pub star: bool,
    pub pos: UPos,
    pub orient: DQuat,
    /// Projected radius in pixels this frame.
    pub px_radius: f64,
    /// SE's ellipsoid: the semi-axes relative to `radius_m` (`BodyRecord::shape`; 1 for a sphere), along the axes of
    /// `shape_frame`.
    pub shape: DVec3,
    /// The turn from the body frame to the ellipsoid's principal axes (`throw::BodyOverride::shape_frame`): the
    /// identity for the catalog's own shape, so `shape` is then along the body's own axes. Only [`Self::to_shape`] and
    /// [`Self::from_shape`] (and what is built on them) honour it.
    pub shape_frame: DQuat,
    /// Destroyed by a `throw::BodyOverrides` entry: nothing of it is drawn, it lights, shades and pulls nothing.
    pub gone: bool,
    /// The catalog's radius and shape, which `radius_m` and `shape` go back to when an override ends. What was built
    /// once from the radius (the ground, sea, clouds, sky, scatter) is in these units, drawn [`Self::scale`] times.
    pub catalog_radius_m: f64,
    pub catalog_shape: DVec3,
    /// Made while the game runs (`Catalog::add_runtime_body`: a thrown planet, `throw/thrown_planets.rs`): hidden, as a
    /// gone body is, on any frame without its override, so its catalog orbit is never shown.
    pub runtime: bool,
    /// Its surface temperature now (K) while a simulation has one for it (`throw::BodyOverride::temperature_k`, a thrown
    /// planet's): its ground glows by it (`terrain.rs` `PatchLight::heat`). `None`: SE's own look.
    pub temperature_k: Option<f32>,
}

impl SystemBody {
    /// A body as its catalog record and orbit have it.
    pub fn new(obj: ObjectRef, radius_m: f64, star: bool, pos: UPos, orient: DQuat, shape: DVec3) -> Self {
        Self {
            obj,
            radius_m,
            star,
            pos,
            orient,
            px_radius: 0.0,
            shape,
            shape_frame: DQuat::IDENTITY,
            gone: false,
            catalog_radius_m: radius_m,
            catalog_shape: shape,
            runtime: false,
            temperature_k: None,
        }
    }

    /// A body-frame point of the sphere drawn as this body's ellipsoid: stretched by `shape` along the axes of
    /// `shape_frame` (with the identity, exactly `p * shape`).
    pub fn to_shape(&self, p: DVec3) -> DVec3 {
        if self.shape_frame == DQuat::IDENTITY {
            p * self.shape
        } else {
            self.shape_frame * ((self.shape_frame.inverse() * p) * self.shape)
        }
    }

    /// A body-frame point of the ellipsoid on the sphere the terrain is built on: [`Self::to_shape`] undone.
    pub fn from_shape(&self, p: DVec3) -> DVec3 {
        if self.shape_frame == DQuat::IDENTITY {
            p / self.shape
        } else {
            self.shape_frame * ((self.shape_frame.inverse() * p) / self.shape)
        }
    }

    /// How many times its catalog size the body is drawn (`throw::BodyOverrides`); exactly 1 without an override.
    pub fn scale(&self) -> f64 {
        self.radius_m / self.catalog_radius_m
    }

    /// The ellipsoid the ground's nodes are drawn with (their `MeterScale`): the shape times the scale, along the axes
    /// of `shape_frame` (the body's own while it is the identity).
    pub fn drawn_shape(&self) -> DVec3 {
        self.shape * self.scale()
    }

    /// A body-frame point of the terrain's sphere (catalog metres) where it is drawn: on the ellipsoid, scaled.
    pub fn to_drawn(&self, p: DVec3) -> DVec3 {
        self.to_shape(p) * self.scale()
    }

    /// A drawn body-frame point on the terrain's sphere (catalog metres): [`Self::to_drawn`] undone.
    pub fn from_drawn(&self, p: DVec3) -> DVec3 {
        self.from_shape(p) / self.scale()
    }
}

/// The catalog's ellipsoid of `obj` (`SystemBody::shape`).
pub(crate) fn catalog_shape(cat: &se_core::catalog::Catalog, obj: ObjectRef) -> DVec3 {
    match obj {
        ObjectRef::Body(i) => DVec3::from_array(cat.bodies[i as usize].shape()),
        ObjectRef::Star(i) => DVec3::from_array(cat.stars[i as usize].shape()),
        _ => DVec3::ONE,
    }
}

/// How many stars SE lights a body with (MAX_LIGHTS in its planet, sky and ring shaders,
/// FUN_1404bf5c0 stops gathering at 4).
pub const MAX_LIGHTS: usize = 4;
const _: () = assert!(crate::atmosphere::SKY_EXTRA_LIGHTS == MAX_LIGHTS - 1);

/// A secondary sun, a hot body or reflected light from a nearby planet or moon.
#[derive(Debug, Clone, Copy)]
pub struct ExtraLight {
    /// Unit direction (universe/render frame) from the body towards the star.
    pub dir: Vec3,
    /// The light's colour times its intensity relative to the brightest star.
    pub color: Vec3,
    /// The same on rings (0 for a star fainter than `RingsLightingFadeEndMagn`).
    pub rings_color: Vec3,
    /// Daylight for settlements. Reflected light still illuminates the ground.
    pub stellar_intensity: f32,
}

impl ExtraLight {
    fn from_source(source: &Lit, intensity: f32, fade: FadeFluxes) -> Self {
        let color = source.color * intensity;
        Self {
            dir: source.dir,
            color,
            rings_color: if source.star && fade.rings_lit(source.flux) { color } else { Vec3::ZERO },
            stellar_intensity: if source.star { intensity } else { 0.0 },
        }
    }
}

impl Default for ExtraLight {
    fn default() -> Self {
        Self { dir: Vec3::Y, color: Vec3::ZERO, rings_color: Vec3::ZERO, stellar_intensity: 0.0 }
    }
}

/// Illumination of a body by its brightest star, plus up to [`MAX_LIGHTS`] - 1 further ones in
/// `extra` (SE lights a planet in a multiple system by each of its suns).
#[derive(Component, Debug, Clone, Copy)]
pub struct BodyLighting {
    /// Unit direction (universe/render frame) from the body towards the star.
    pub sun_dir: Vec3,
    pub sun_color: Vec3,
    /// SE's light intensity ([`FadeFluxes::planet_intensity`]): 1 under a star brighter than the
    /// fade magnitude wherever the body is, less as the star fades, 0 unlit.
    pub sun_intensity: f32,
    /// The intensity on rings, which lose a star fainter than `RingsLightingFadeEndMagn`.
    pub rings_intensity: f32,
    pub star_pos: UPos,
    pub star_radius_m: f64,
    /// The star's effective temperature (K) and its heating L / d^2 (solar luminosities per AU^2),
    /// for SE's thermal emission.
    pub star_teff: f32,
    pub heat: f32,
    /// The further stars, brightest first; the first `n_extra` are used.
    pub extra: [ExtraLight; MAX_LIGHTS - 1],
    pub n_extra: usize,
}

impl BodyLighting {
    /// The further lights for a shader: `dir` xyz towards the star, w 1 when used; `color` rgb
    /// the light (`rings` picks the ring intensities).
    pub fn extra_uniforms(&self, rings: bool) -> ([Vec4; MAX_LIGHTS - 1], [Vec4; MAX_LIGHTS - 1]) {
        let mut dirs = [Vec4::ZERO; MAX_LIGHTS - 1];
        let mut colors = [Vec4::ZERO; MAX_LIGHTS - 1];
        for (i, l) in self.extra.iter().take(self.n_extra).enumerate() {
            dirs[i] = l.dir.extend(1.0);
            colors[i] = if rings { l.rings_color } else { l.color }.extend(0.0);
        }
        (dirs, colors)
    }

    /// Ground and objects use the spare colour channel to distinguish a sun from moonlight.
    pub fn ground_lights(&self) -> ([Vec4; MAX_LIGHTS - 1], [Vec4; MAX_LIGHTS - 1]) {
        let (dirs, mut colors) = self.extra_uniforms(false);
        for (color, source) in colors.iter_mut().zip(&self.extra).take(self.n_extra) {
            color.w = source.stellar_intensity;
        }
        (dirs, colors)
    }
}

impl Default for BodyLighting {
    fn default() -> Self {
        Self {
            sun_dir: Vec3::Y,
            sun_color: Vec3::ONE,
            sun_intensity: 1.0,
            rings_intensity: 1.0,
            star_pos: UPos::ZERO,
            star_radius_m: 0.0,
            star_teff: 5772.0,
            heat: 0.0,
            extra: [ExtraLight::default(); MAX_LIGHTS - 1],
            n_extra: 0,
        }
    }
}

/// Point sprite of a star of the system.
#[derive(Component)]
pub struct BodySprite {
    pub owner: Entity,
    pub material: Handle<SunSpriteMaterial>,
    /// The light its mesh shows in place of the catalog's (a `throw::BodyOverrides` light), and how often a changing one
    /// is redrawn.
    pub shown: Option<crate::throw::StarLight>,
    pub pace: crate::throw::RedrawPace,
}

/// A planet, moon or minor body drawn as a point in the shared sprite batch.
#[derive(Component)]
pub struct BatchedSprite {
    pub owner: Entity,
    pub rgb: [f32; 3],
}

/// One mesh holding the point sprites of every non-star body, rebuilt each frame:
/// one draw and one material instead of one per body.
#[derive(Resource)]
struct BodySpriteBatch {
    mesh: Handle<Mesh>,
    material: Handle<StarMaterial>,
}

/// Emissive sphere of a star.
#[derive(Component, Default)]
pub struct StarSphere {
    /// The light whose temperature its material shows in place of the catalog's (a `throw::BodyOverrides` light), and how
    /// often a changing one is redrawn.
    shown: Option<crate::throw::StarLight>,
    pace: crate::throw::RedrawPace,
}

/// Atmosphere sky shell belonging to a body.
#[derive(Component)]
pub struct SkyOf {
    pub body: Entity,
}

#[derive(Resource, Default)]
pub struct ActiveSystem {
    pub root: Option<u32>,
    pub name: String,
    pub bodies: Vec<Entity>,
    /// Nearest catalog star and its distance in parsecs.
    pub nearest_star: Option<(u32, f64)>,
    /// A level 4 civilization's home world in this system (its body index and culture seed) and the
    /// bodies it has colonized (the vegetation and civilizations plan, step 10).
    pub home: Option<(u32, u32)>,
    pub colonies: Vec<u32>,
}

/// `SE_CIV_TEST=LEVEL` (tests only): the level every body with land plants gets.
pub fn civ_test() -> Option<u8> {
    std::env::var("SE_CIV_TEST").ok().and_then(|v| v.parse::<u8>().ok()).filter(|l| (1..=4).contains(l))
}

/// The home world of a level 4 civilization among `objs` (`SE_CIV_TEST=4`: the first body with land
/// plants) and the bodies it has colonized (`civilization::colonized`).
fn colonies_of(cat: &se_core::catalog::Catalog, objs: &[ObjectRef]) -> (Option<(u32, u32)>, Vec<u32>) {
    use se_core::procgen::civilization::{ColonySite, colonized, culture_seed};
    let home = objs.iter().find_map(|o| match *o {
        ObjectRef::Body(i) => {
            let b = &cat.bodies[i as usize];
            let level = b.civilization().or(civ_test().filter(|_| crate::scatter::land_plants(&b.block)));
            (level == Some(4)).then_some(i)
        }
        _ => None,
    });
    let Some(h) = home else { return (None, Vec::new()) };
    let hb = &cat.bodies[h as usize];
    let seed = culture_seed(hb.names.first().map_or("", |n| n.as_str()));
    let mut colonies = Vec::new();
    for o in objs {
        let ObjectRef::Body(i) = *o else { continue };
        let b = &cat.bodies[i as usize];
        // (No giants: Neptune-class bodies and bigger, as the scatter's test.)
        if i == h || b.civilization().is_some() || se_core::surface_gen::catalog_bulk(b) >= se_core::surface_gen::bulk::NEPTUNE {
            continue;
        }
        let site = if hb.names.iter().any(|n| *n == b.parent) {
            ColonySite::HomeMoon
        } else if matches!(b.tag, BodyTag::Planet | BodyTag::DwarfPlanet) {
            ColonySite::Planet
        } else if matches!(b.tag, BodyTag::Moon | BodyTag::DwarfMoon) {
            ColonySite::OtherMoon
        } else {
            continue;
        };
        if colonized(seed, b.names.first().map_or("", |n| n.as_str()), site, b.radius_km, b.mass_kg / se_core::units::EARTH_MASS_KG) {
            colonies.push(i);
        }
    }
    (Some((h, seed)), colonies)
}

/// Env `SE_FRAMETIME_LOG=path`: appends one line per frame, `frame ms nearest-star`, for hitch hunting.
fn log_frame_times(active: Res<ActiveSystem>, data: Res<SeData>, mut st: Local<(Option<std::fs::File>, Option<std::time::Instant>, u64)>) {
    use std::io::Write;
    let (file, last, n) = &mut *st;
    if file.is_none() {
        let Some(path) = std::env::var_os("SE_FRAMETIME_LOG") else { return };
        *file = std::fs::File::create(path).ok();
    }
    let now = std::time::Instant::now();
    if let (Some(f), Some(prev)) = (file.as_mut(), *last) {
        let near = active.nearest_star.map(|(i, _)| data.catalog.stars[i as usize].names[0].as_str()).unwrap_or("-");
        let _ = writeln!(f, "{} {:.2} {}", *n, (now - prev).as_secs_f64() * 1000.0, near);
    }
    *last = Some(now);
    *n += 1;
}

/// SE's fade of starlight on planets and rings (`Lighting` in config/main-def.cfg, FUN_1404bb110 and
/// FUN_1404bf5c0): a star fainter than `PlanetLightingFadeBeginMagn` as seen from a body lights it
/// less, linearly in flux, and not at all past `PlanetLightingFadeEndMagn`. Rings drop a star fainter
/// than `RingsLightingFadeEndMagn` (SE never reads `RingsLightingFadeBeginMagn`).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct LightingFade {
    pub planet_begin_mag: f64,
    pub planet_end_mag: f64,
    pub rings_end_mag: f64,
    /// SE's `EnablePlanetShine` and `PlanetShineBright`: bodies lit by the light other planets and
    /// moons reflect onto them.
    pub planet_shine: bool,
    pub planet_shine_bright: f64,
}

impl Default for LightingFade {
    /// main-def.cfg's values.
    fn default() -> Self {
        Self { planet_begin_mag: -7.0, planet_end_mag: -5.0, rings_end_mag: -10.0, planet_shine: true, planet_shine_bright: 1.0 }
    }
}

impl LightingFade {
    pub fn from_main_def(text: &str) -> Self {
        let doc = se_core::sc::parse(text);
        let num = |k: &str, d: f64| doc.find_deep(k).and_then(|i| i.f64()).unwrap_or(d);
        let d = Self::default();
        Self {
            planet_begin_mag: num("PlanetLightingFadeBeginMagn", d.planet_begin_mag),
            planet_end_mag: num("PlanetLightingFadeEndMagn", d.planet_end_mag),
            rings_end_mag: num("RingsLightingFadeEndMagn", d.rings_end_mag),
            planet_shine: doc.find_deep("EnablePlanetShine").and_then(|i| i.bool()).unwrap_or(d.planet_shine),
            planet_shine_bright: num("PlanetShineBright", d.planet_shine_bright),
        }
    }

    /// The flux (L_sun / AU^2, the Sun at 1 AU = 1) of a light of apparent magnitude `mag`
    /// (SE's FUN_1401df4c0 at 1 AU: a solar absolute magnitude of 4.83).
    fn flux(mag: f64) -> f64 {
        let au_pc = METERS_PER_AU / METERS_PER_PC;
        10f64.powf(0.4 * (se_core::units::SOLAR_ABS_MAG_V + 5.0 * au_pc.log10() - 5.0 - mag))
    }

    /// SE's intensity of the lights `(flux, star)`, brightest first (FUN_1404bf5c0): the list ends at
    /// the first light past the fade end, each is faded, then `(F / max(F_begin, F_max))^0.35`
    /// with `F_max` over the stars only (planet shine never sets the scale).
    pub fn planet_intensities(&self, lights: &[(f64, bool)]) -> Vec<f32> {
        let (begin, end) = (Self::flux(self.planet_begin_mag), Self::flux(self.planet_end_mag));
        let lit: Vec<(f64, bool)> = lights
            .iter()
            .take_while(|l| l.0 >= end)
            .map(|&(flux, star)| (if flux < begin { ((flux - end) / (begin - end)).max(0.0) * flux } else { flux }, star))
            .collect();
        let max = lit.iter().filter(|l| l.1).fold(begin, |m, l| m.max(l.0));
        lit.iter().map(|l| (l.0 / max).powf(0.35) as f32).collect()
    }

    /// The flux past which a light is dropped (`PlanetLightingFadeEndMagn`).
    pub fn end_flux(&self) -> f64 {
        Self::flux(self.planet_end_mag)
    }

    /// The fade's fluxes, worked out once for the frame's bodies.
    pub fn fluxes(&self) -> FadeFluxes {
        FadeFluxes { begin: Self::flux(self.planet_begin_mag), end: Self::flux(self.planet_end_mag), rings_end: Self::flux(self.rings_end_mag) }
    }
}

/// [`LightingFade`]'s fluxes worked out once: no `powf` or `Vec` per body.
#[derive(Clone, Copy, Debug)]
pub struct FadeFluxes {
    begin: f64,
    end: f64,
    rings_end: f64,
}

impl FadeFluxes {
    /// SE's intensity of the brightest star of flux `flux` on a planet: faded, then
    /// `(F / max(F_begin, F))^0.35`, the brightest star normalised to 1. The steps of
    /// [`LightingFade::planet_intensities`] for one star.
    pub fn planet_intensity(&self, flux: f64) -> f32 {
        if !(flux >= self.end) {
            return 0.0;
        }
        let (begin, end) = (self.begin, self.end);
        let f = if flux < begin { ((flux - end) / (begin - end)).max(0.0) * flux } else { flux };
        let max = begin.max(f);
        (f / max).powf(0.35) as f32
    }

    /// Whether rings take a star of flux `flux` (`RingsLightingFadeEndMagn`).
    pub fn rings_lit(&self, flux: f64) -> bool {
        flux >= self.rings_end
    }
}

/// SE's `AmbientLighting` (0 to 1 in steps of 0.05, none by default): a flat light on every
/// surface, day and night, so dark bodies can be seen. `>` / `<` (Shift+. / Shift+,) change it
/// (IncAmbient / DecAmbient in SE's key table, FUN_1405ba8f0).
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub struct AmbientLighting(pub f32);

const AMBIENT_STEP: f32 = 0.05;

fn ambient_keys(
    keys: Res<ButtonInput<KeyCode>>,
    mut egui: bevy_egui::EguiContexts,
    mut ambient: ResMut<AmbientLighting>,
    mut msg: ResMut<crate::messages::Messages>,
    i18n: Res<crate::i18n::I18n>,
) {
    if egui.ctx_mut().is_ok_and(|c| c.egui_wants_keyboard_input()) {
        return;
    }
    let held = |a, b| keys.pressed(a) || keys.pressed(b);
    if !held(KeyCode::ShiftLeft, KeyCode::ShiftRight) || held(KeyCode::ControlLeft, KeyCode::ControlRight) || held(KeyCode::AltLeft, KeyCode::AltRight) {
        return;
    }
    let step = match (keys.just_pressed(KeyCode::Period), keys.just_pressed(KeyCode::Comma)) {
        (true, false) => AMBIENT_STEP,
        (false, true) => -AMBIENT_STEP,
        _ => return,
    };
    // SE rounds to its steps (FUN_1404c12c0).
    ambient.0 = ((ambient.0 + step) / AMBIENT_STEP).round().clamp(0.0, 1.0 / AMBIENT_STEP) * AMBIENT_STEP;
    msg.show(format!("{}: {:.2}", i18n.tr("Ambient lighting"), ambient.0));
}

fn load_lighting_fade(mut commands: Commands, cfg: Res<crate::config::EngineConfig>) {
    if let Ok(text) = std::fs::read_to_string(cfg.se_path.join("config/main-def.cfg")) {
        commands.insert_resource(LightingFade::from_main_def(&text));
    }
}

/// Steps of the active system's frame others order against: whoever writes `throw::BodyOverrides` for the frame runs
/// after `Select` (the system may have changed) and before `Bodies` (`update_bodies` puts them on the bodies); whoever
/// writes `throw::LooseLights` for the frame runs before `Lighting` (`update_lighting` reads them).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum SystemSteps {
    Select,
    /// The members' spawn (`spawn_system_members`): after `Select`, before `Bodies`. Throw's bridge runs after it, so a
    /// member spawned this frame (a thrown planet) exists when the bridge looks for it or drops it.
    Members,
    Bodies,
    Lighting,
}

pub struct SystemPlugin;

impl Plugin for SystemPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ActiveSystem>()
            .init_resource::<SystemLoad>()
            .init_resource::<OpaqueDeck>()
            .init_resource::<LightingFade>()
            .init_resource::<AmbientLighting>()
            .add_systems(Update, ambient_keys)
            .add_plugins(MaterialPlugin::<StarSurfaceMaterial>::default())
            .add_systems(Startup, (setup_sprite_batch, load_lighting_fade))
            .add_systems(Last, log_frame_times)
            .add_systems(
                PostUpdate,
                (
                    select_active_system.in_set(SystemSteps::Select),
                    spawn_system_members.in_set(SystemSteps::Members),
                    attach_pending_atmospheres,
                    update_bodies.in_set(SystemSteps::Bodies),
                    update_lighting.in_set(SystemSteps::Lighting),
                )
                    .chain()
                    .after(crate::universe::advance_time)
                    .in_set(UniverseSet::Simulate),
            )
            .add_systems(
                PostUpdate,
                (update_projected_size, update_sprites, update_star_spheres, update_sky_shells)
                    .chain()
                    .after(UniverseSet::Camera)
                    .before(UniverseSet::FloatingOrigin),
            );
    }
}

/// Components of a multiple system lie at most this far from its barycentre (catalog `Separation`s
/// reach 0.25 pc).
const SYSTEM_REACH_PC: f64 = 0.5;

/// Distance (pc) from `cam_pc` to catalog star `i` where it really is: a component of a multiple
/// system at its orbital position, not at the barycentre its `pos_pc` holds.
fn star_distance_pc(cat: &se_core::catalog::Catalog, eph: &Ephemeris, i: u32, jd: f64, cam_pc: DVec3) -> f64 {
    let s = &cat.stars[i as usize];
    if s.parent.is_some() {
        eph.position(ObjectRef::Star(i), jd).to_parsecs().distance(cam_pc)
    } else {
        s.pos_pc.distance(cam_pc)
    }
}

/// Radius (pc) around the camera of the stars [`nearest_catalog_star`] keeps between catalog changes.
const NEAR_SET_PC: f64 = 20.0;

/// Only positions and indices are hot during a flight. The catalog records also contain
/// names, parsed scripts and orbits, so walking them every time the camera leaves a sphere
/// pulls tens of megabytes of unrelated data into the cache.
#[derive(Default)]
struct NearSet {
    key: Option<(usize, u64)>,
    centre: DVec3,
    radius: f64,
    stars: Vec<u32>,
    positions: Vec<(DVec3, u32)>,
    edits: u64,
    resolved: usize,
}

impl NearSet {
    fn refresh(&mut self, cat: &se_core::catalog::Catalog, key: (usize, u64)) {
        if self.key == Some(key) {
            return;
        }
        // Only the resolved prefix is immutable across appends. Re-check has_position at
        // use time as unloads can invalidate a record without incrementing edits().
        let from = if self.key.is_some_and(|k| k.0 == key.0) && self.edits == cat.edits() {
            self.resolved.min(cat.resolved_stars()).min(cat.stars.len())
        } else {
            0
        };
        self.positions.truncate(self.positions.partition_point(|p| (p.1 as usize) < from));
        self.positions.extend(cat.stars.iter().enumerate().skip(from)
            .filter(|(_, s)| s.has_position && !s.barycenter)
            .map(|(i, s)| (s.pos_pc, i as u32)));
        self.edits = cat.edits();
        self.resolved = cat.resolved_stars();
        self.key = Some(key);
        self.radius = 0.0;
    }
}

/// The catalog star (not a barycentre) nearest to the camera and its distance in pc. The coarse
/// pass measures every star at `pos_pc`; stars that could still be nearer once their systems are
/// spread out are then measured at their real positions (Regor A is 2863 AU from its barycentre).
/// Stars near the camera are kept in `near`, which later calls measure instead of the catalog.
fn nearest_catalog_star(cat: &se_core::catalog::Catalog, eph: &Ephemeris, jd: f64, cam_pc: DVec3, key: (usize, u64), near: &mut NearSet) -> Option<(u32, f64)> {
    let drawn = |i: usize| {
        let s = &cat.stars[i];
        s.has_position && !s.barycenter && !s.hidden()
    };
    // Stars within reach of the nearest one, in index order, measured where they really are; the
    // first of equal distances wins.
    let in_reach = |stars: &mut dyn Iterator<Item = usize>, d0: f64| {
        let reach2 = (d0 + SYSTEM_REACH_PC).powi(2);
        stars
            .filter(|&i| cat.stars[i].pos_pc.distance_squared(cam_pc) < reach2 && drawn(i))
            .map(|i| (i as u32, star_distance_pc(cat, eph, i as u32, jd, cam_pc)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
    };
    // Slack (pc) for the rounding of the distances, which grows with the coordinates.
    let slack = 1e-6 + cam_pc.abs().max_element() * 1e-9;
    near.refresh(cat, key);
    if near.radius > 0.0 {
        // `d < best` skips `hidden()` for stars that can't lower the minimum; the minimum is the same.
        let mut best = f64::INFINITY;
        for &i in &near.stars {
            let d = cat.stars[i as usize].pos_pc.distance_squared(cam_pc);
            if d < best && drawn(i as usize) {
                best = d;
            }
        }
        let d0 = best.sqrt();
        // The sphere also covers components spread out from their barycentres.
        if d0.is_finite() && near.centre.distance(cam_pc) + d0 + SYSTEM_REACH_PC + slack <= near.radius {
            return in_reach(&mut near.stars.iter().map(|&i| i as usize), d0);
        }
    }
    let mut best = f64::INFINITY;
    for &(pos, i) in &near.positions {
        let d = pos.distance_squared(cam_pc);
        if d < best && drawn(i as usize) {
            best = d;
        }
    }
    let d0 = best.sqrt();
    if !d0.is_finite() {
        near.radius = 0.0;
        return None;
    }
    // Outside the dense part of the catalog, keep enough neighbours for several more
    // steps too. Iteration stays in index order for exact ties.
    near.radius = if d0 + SYSTEM_REACH_PC + slack < NEAR_SET_PC { NEAR_SET_PC } else { d0 + NEAR_SET_PC + slack };
    near.centre = cam_pc;
    let set2 = near.radius * near.radius;
    near.stars.clear();
    near.stars.extend(near.positions.iter().filter(|p| p.0.distance_squared(cam_pc) <= set2).map(|p| p.1));
    in_reach(&mut near.stars.iter().map(|&i| i as usize), d0)
}

/// A generator's output, its script parsed (with SE's life), how long that took, and the bodies
/// with life.
pub(crate) type Generated = (se_core::procgen::GeneratedSystem, se_core::sc::Block, std::time::Duration, usize);

/// Generate a star's planetary system (with SE's component stars when `multiples`), parse it and
/// run SE's life generator on it (FUN_1404faf40), with the system's seed (its root's). The Star
/// browser's search lists catalog stars' generated systems from it too (star_search.rs).
pub(crate) fn generate(cat: &se_core::catalog::Catalog, star: u32, multiples: bool) -> impl FnOnce() -> Generated + Send + 'static {
    let (mut params, seed) = proc_system_input(&cat.stars[star as usize]);
    let root = cat.system_root(ObjectRef::Star(star)).unwrap_or(star);
    params.se_seed = Some(se_core::procgen::se_system_seed(&cat.stars[root as usize]));
    let stars: Vec<_> = std::iter::once(root)
        .chain(cat.system_members(&cat.stars[root as usize].names[0]).into_iter().filter_map(|m| match m {
            ObjectRef::Star(i) => Some(i),
            _ => None,
        }))
        .map(|i| cat.stars[i as usize].clone())
        .collect();
    let tables = cat.climate.clone();
    move || {
        let t = std::time::Instant::now();
        let mut g = if multiples { se_core::procgen::generate_system(&params, seed) } else { se_core::procgen::generate_planets(&params, seed) };
        let mut doc = se_core::sc::parse(&g.sc);
        let living = tables.map_or(0, |tab| se_core::procgen::complete_doc(
            &stars, tab, g.root_mass_sol, &mut doc, se_core::time::J2000, &mut g.bodies));
        (g, doc, t.elapsed(), living)
    }
}

/// At hundreds of AU per frame a planet would already be behind the camera by the time
/// its system loads. Two successive steps distinguish flight from a teleport or a cut.
#[derive(Default)]
struct InterstellarFlight {
    last: Option<DVec3>,
    moving: bool,
}

impl InterstellarFlight {
    fn step(&mut self, pos: DVec3) -> bool {
        let crossed = self.last.replace(pos).is_some_and(|p| pos.distance_squared(p) > 0.002f64.powi(2));
        let old = std::mem::replace(&mut self.moving, crossed);
        old && crossed
    }
}

/// What `select_active_system` keeps between frames.
#[derive(Default)]
struct ActiveScan {
    /// Camera position (pc) and nearest catalog star at the last full scan, and frames since.
    last_pc: DVec3,
    last_star: Option<u32>,
    age: u32,
    /// Roots whose planetary system was generated (once per star, as SE).
    generated: std::collections::HashSet<u32>,
    /// The planetary system being generated off the main thread, one at a time (SE's
    /// asynchronous loader, `LoaderMode 2`): root, star and task; then its result until the
    /// catalog is free to take it.
    running: Option<(u32, u32, Task<Generated>)>,
    ready: Option<(u32, u32, Generated)>,
    /// The generated systems' roots, least recently entered first: SE keeps `CacheSizeSolarSystems`
    /// planetary systems in memory and frees the oldest beyond that.
    entered: std::collections::VecDeque<u32>,
    /// The stars near the camera at the last full scan.
    near: NearSet,
}

/// The members of the system just entered still to spawn, a few each frame (SE's loader works
/// to a time budget per frame, `MaxTimePerFrame`).
#[derive(Resource, Default)]
struct SystemLoad {
    pending: std::collections::VecDeque<ObjectRef>,
    /// The system's stars (for the light on its bodies) and the sphere mesh of its stars.
    lit: Vec<u32>,
    sphere: Option<Handle<Mesh>>,
    /// Time spent and bodies spawned so far, and whether the system's entry was logged (a member added later,
    /// [`spawn_member`], is not an entry).
    spent: std::time::Duration,
    bodies: u32,
    entered: bool,
}

/// The one way to add a member to the active system once it is entered: `obj` (a body `Catalog::add_runtime_body`
/// made under its root) is spawned by the members' own code, as an entry spawns them, at the next `spawn_system_members`.
pub fn spawn_member(world: &mut World, obj: ObjectRef) {
    world.resource_mut::<SystemLoad>().pending.push_back(obj);
}

/// Takes one member made by [`spawn_member`] out of the active system as a change of system takes them all: its entity
/// goes with every member entity it owns (its ground's and clouds' nodes, its sprite, its sky shell; such a body has no
/// rings, aurora or model), or, not spawned yet, its turn to spawn. Nothing when it is in neither.
pub fn despawn_member(world: &mut World, obj: ObjectRef) {
    world.resource_mut::<SystemLoad>().pending.retain(|o| *o != obj);
    let mut bodies = world.query::<(Entity, &SystemBody)>();
    let Some(body) = bodies.iter(world).find(|(_, b)| b.obj == obj).map(|(e, _)| e) else { return };
    let mut members = world.query_filtered::<
        (Entity, Option<&crate::terrain::BodyAttached>, Option<&BatchedSprite>, Option<&SkyOf>),
        (With<SystemMember>, bevy::ecs::query::Allow<bevy::ecs::entity_disabling::Disabled>),
    >();
    let owned: Vec<Entity> = members
        .iter(world)
        .filter(|(_, a, s, k)| a.is_some_and(|a| a.body == body) || s.is_some_and(|s| s.owner == body) || k.is_some_and(|k| k.body == body))
        .map(|(e, ..)| e)
        .collect();
    // (A child, a node's sea, goes with its parent.)
    for e in owned.into_iter().chain([body]) {
        let _ = world.try_despawn(e);
    }
    world.resource_mut::<ActiveSystem>().bodies.retain(|e| *e != body);
}

/// Spawning time per frame for a system's members (the port's; SE's loader allows 10 ms for all
/// its loading).
const SPAWN_BUDGET: std::time::Duration = std::time::Duration::from_millis(4);

fn select_active_system(
    mut commands: Commands,
    mut data: ResMut<SeData>,
    nearest_proc: Res<crate::procstars::NearestProcStar>,
    cam: Res<FlyCamera>,
    sim: Res<SimTime>,
    mut active: ResMut<ActiveSystem>,
    // Hidden terrain patches are `Disabled` (terrain.rs `show_patch`): they go too.
    members: Query<Entity, (With<SystemMember>, bevy::ecs::query::Allow<bevy::ecs::entity_disabling::Disabled>)>,
    mut load: ResMut<SystemLoad>,
    mut scan: Local<ActiveScan>,
    mut flight: Local<InterstellarFlight>,
    memory: Option<Res<crate::memory::MemoryLimits>>,
) {
    let cam_pc = cam.pos.to_parsecs();
    let cat_key = data.catalog_key();
    let cat = data.catalog.clone();
    // The full catalog scan only reruns once the camera has moved by a percent of the
    // distance to the nearest star (or every couple of seconds).
    let ActiveScan { last_pc, last_star, age, generated, running, ready, entered, near } = &mut *scan;
    *age += 1;
    let mut nearest = {
        let eph = Ephemeris::new(&cat);
        let reuse = last_star
            .map(|i| (i, star_distance_pc(&cat, &eph, i, sim.jd, cam_pc)))
            .filter(|&(_, d)| near.key == Some(cat_key) && *age < 120 && last_pc.distance(cam_pc) < d * 0.01);
        reuse.or_else(|| {
            let n = nearest_catalog_star(&cat, &eph, sim.jd, cam_pc, cat_key, near);
            *last_pc = cam_pc;
            *last_star = n.map(|(i, _)| i);
            *age = 0;
            n
        })
    };
    active.nearest_star = nearest;
    // Release our Arc clone so make_mut below does not deep-copy the catalog.
    drop(cat);
    // A procedural star closer than any catalog star becomes a real catalog entry.
    let cat_dist = nearest.map(|(_, d)| d).unwrap_or(f64::INFINITY);
    // Keep drawing the catalog and procedural sprites throughout fast travel. Do not
    // promote fleeting stars, generate their planets or allocate their surface materials.
    // Decelerating, arriving close to a star or zooming resumes normal loading immediately.
    if flight.step(cam_pc) && cat_dist.min(nearest_proc.dist_pc) > 0.003 && cam.fov_deg > 1.0 {
        if let Some(root) = active.root
            && data.catalog.stars[root as usize].pos_pc.distance_squared(cam_pc) > 0.1f64.powi(2)
        {
            for entity in &members {
                commands.entity(entity).despawn();
            }
            *load = SystemLoad::default();
            *active = ActiveSystem { nearest_star: nearest, ..default() };
        }
        return;
    }
    if let Some(ps) = nearest_proc.star.as_ref() {
        if nearest_proc.dist_pc < cat_dist * 0.9 && nearest_proc.dist_pc < crate::procstars::PROMOTE_PC {
            let rec = procedural_star_record(ps, nearest_proc.pos_pc);
            let existing = match data.catalog.find(&rec.names[0]) {
                Some(ObjectRef::Star(i)) => Some(i),
                _ => None,
            };
            // Adding a star needs the catalog unshared: `make_mut` would deep-copy all of it
            // (a ~300 ms stall) while anything else holds a clone, so a new star waits for
            // a frame where nothing does. Its planets follow from a background task.
            let added = match existing {
                Some(_) => None,
                None => data.catalog_get_mut().map(|cat_mut| promote_star(cat_mut, rec)),
            };
            if let Some(idx) = existing.or(added) {
                nearest = Some((idx, nearest_proc.dist_pc));
                active.nearest_star = nearest;
            }
        }
    }
    if let Some(t) = running.as_mut().and_then(|(_, _, t)| check_ready(t)) {
        let (r, s, _) = running.take().unwrap();
        *ready = Some((r, s, t));
    }
    let Some((ni, _)) = nearest else { return };
    let root = data.catalog.system_root(ObjectRef::Star(ni)).unwrap_or(ni);
    if ready.as_ref().is_some_and(|(r, _, _)| *r != root) {
        // The camera has moved on: SE's loader drops a request it no longer needs. Freeing a
        // thousand parsed bodies takes milliseconds, so a worker does it.
        let stale = ready.take();
        AsyncComputeTaskPool::get().spawn(async move { drop(stale) }).detach();
    }
    if active.root == Some(root) {
        return;
    }
    // A procedural star's system, or the generated one SE gives a catalog star without catalog
    // planets unless `NoPlanets` (FUN_140510f40), once per star. It is made in the background while
    // the camera stays in its current system: at hundreds of parsecs a second the nearest star
    // changes every frame, and only a star still nearest when its system is ready is entered.
    let want = if generated.contains(&root) {
        None
    } else if needs_system(&data.catalog, root) {
        Some((root, true))
    } else if data.catalog.stars[root as usize].source == "procedural" {
        // Made at once by a selection (`materialize_star`): a generated system like the others,
        // freed beyond CacheSizeSolarSystems.
        generated.insert(root);
        None
    } else {
        generated_system_star(&data.catalog, root).map(|s| (s, false))
    };
    if let Some((star, multiples)) = want {
        let Some((_, _, out)) = ready.take() else {
            if running.is_none() {
                let job = generate(&data.catalog, star, multiples);
                *running = Some((root, star, AsyncComputeTaskPool::get().spawn(async move { job() })));
            }
            return;
        };
        match data.catalog_get_mut() {
            Some(cat_mut) => {
                generated.insert(root);
                // Unless it was made meanwhile (a selection materializes a star at once).
                if !multiples || needs_system(cat_mut, root) {
                    load_generated(cat_mut, star, out);
                }
                // Beyond SE's CacheSizeSolarSystems the least recently entered systems are freed;
                // entering one again generates it anew (the same, from its seed).
                let cap = memory.as_ref().map_or(64, |m| m.solar_systems);
                // Never the systems the camera still refers to: its selection, the object it is
                // bound to or flying to, and the earlier selections (Backspace).
                let refs = cam.selected.into_iter().chain(cam.follow.map(|f| f.target)).chain(cam.travel.as_ref().map(|t| t.target)).chain(cam.history.iter().copied());
                let keep = [Some(root), active.root]
                    .into_iter()
                    .flatten()
                    .chain(refs.filter(|r| matches!(r, ObjectRef::Star(_) | ObjectRef::Body(_))).filter_map(|r| cat_mut.system_root(r)))
                    .collect::<Vec<_>>();
                for old in systems_to_unload(entered, generated.len(), cap, &keep) {
                    let name = cat_mut.stars[old as usize].names[0].clone();
                    let n = cat_mut.unload_generated(&name);
                    generated.remove(&old);
                    entered.retain(|r| *r != old);
                    info!("unloaded the planetary system of {name} ({n} objects; CacheSizeSolarSystems {cap})");
                }
            }
            None => {
                *ready = Some((root, star, out));
                return;
            }
        }
    }
    let cat = &data.catalog;
    // Switch systems: the old members go now, the new ones spawn from the next system on, stars
    // and planets first.
    for e in &members {
        commands.entity(e).despawn();
    }
    active.bodies.clear();
    active.root = Some(root);
    if generated.contains(&root) {
        entered.retain(|r| *r != root);
        entered.push_back(root);
    }
    active.name = cat.stars[root as usize].names[0].clone();
    let mut objs = cat.system_members(&active.name);
    (active.home, active.colonies) = colonies_of(cat, &objs);
    objs.push(ObjectRef::Star(root));
    objs.sort_by_key(|o| match o {
        ObjectRef::Star(_) => 0,
        ObjectRef::Body(i) => match cat.bodies[*i as usize].tag {
            BodyTag::Planet | BodyTag::DwarfPlanet => 1,
            BodyTag::Moon | BodyTag::DwarfMoon => 2,
            _ => 3,
        },
        _ => 4,
    });
    *load = SystemLoad { pending: objs.into(), lit: se_core::climate::system_stars(cat, root), ..default() };
}

/// Spawn an entity for every star and body of the active system, within [`SPAWN_BUDGET`] a frame.
fn spawn_system_members(
    mut commands: Commands,
    data: Res<SeData>,
    sim: Res<SimTime>,
    mut active: ResMut<ActiveSystem>,
    mut load: ResMut<SystemLoad>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut star_mats: ResMut<Assets<SunSpriteMaterial>>,
    (mut surf_mats, mut star_noise): (ResMut<Assets<StarSurfaceMaterial>>, Local<Option<Handle<Image>>>),
    settings: Res<StarSettings>,
    (mut images, mut atm_cache): (ResMut<Assets<Image>>, ResMut<crate::atmosphere::AtmosphereCache>),
    mut ring_mats: ResMut<Assets<crate::rings::RingMaterial>>,
    defaults: Option<Res<crate::terrain::DefaultTextures>>,
    mut sky_mats: ResMut<Assets<crate::atmosphere::SkyMaterial>>,
) {
    atm_cache.start_preload(data.vfs.clone());
    if load.pending.is_empty() {
        return;
    }
    let cat = &data.catalog;
    let eph = Ephemeris::new(cat);
    let sphere = load.sphere.get_or_insert_with(|| meshes.add(Sphere::new(1.0).mesh().uv(256, 128))).clone();
    let lit = std::mem::take(&mut load.lit);
    let mut n_bodies = 0;
    let t = std::time::Instant::now();
    while let Some(obj) = load.pending.pop_front() {
        if t.elapsed() >= SPAWN_BUDGET {
            load.pending.push_front(obj);
            break;
        }
        let radius_m = eph.radius_m(obj);
        if radius_m <= 0.0 {
            continue;
        }
        let pos = eph.position(obj, sim.jd);
        let orient = eph.orientation(obj, sim.jd);
        let star = matches!(obj, ObjectRef::Star(_));
        let shape = catalog_shape(cat, obj);
        // A body made while the game runs starts hidden: its override places it from its first frame (`update_bodies`).
        let runtime = matches!(obj, ObjectRef::Body(i) if cat.bodies[i as usize].source == se_core::catalog::RUNTIME_SOURCE);
        if runtime {
            info!("{} joins the system {} (made while the game runs)", cat.display_name(obj), active.name);
        }
        let mut ec = commands.spawn((
            SystemMember,
            SystemBody { runtime, gone: runtime, ..SystemBody::new(obj, radius_m, star, pos, orient, shape) },
            BodyLighting::default(),
            UPosition(pos),
            UOrientation(orient),
            MeterScale(DVec3::splat(radius_m) * shape),
            Transform::IDENTITY,
            Visibility::Hidden,
        ));
        let body_entity = ec.id();
        if let ObjectRef::Star(i) = obj {
            let s = &cat.stars[i as usize];
            let rgb = star_render_color(s.class.kind, s.teff);
            if s.class.kind != StarKind::BlackHole {
                // SE's photosphere parameters (its surface generator's star branch).
                let surf = se_core::surface_gen::generate(
                    &se_core::surface_gen::star_input(s),
                    &se_core::surface_gen::given_from(s.block.sub("Surface"), None),
                );
                let noise = star_noise.get_or_insert_with(|| images.add(star_noise_image())).clone();
                ec.insert((
                    Mesh3d(sphere.clone()),
                    MeshMaterial3d(surf_mats.add(StarSurfaceMaterial {
                        u: StarSurfaceUniform::new(s.teff.max(500.0) as f32, &surf),
                        noise,
                    })),
                    StarSphere::default(),
                ));
            }
            spawn_sprite(&mut commands, &mut meshes, &mut star_mats, &settings, body_entity, rgb, s.abs_mag as f32);
        } else if let ObjectRef::Body(i) = obj {
            let b = &cat.bodies[i as usize];
            let light = se_core::climate::generation_light_from(&eph, cat, obj, sim.jd, &lit);
            let mut temperature = se_core::climate::equilibrium_temperature(light.flux_mean, b);
            // SE fills in the atmosphere and ocean of solid planets the catalog leaves without.
            let body_in = se_core::climate::catalog_body_in(cat, i as usize, &light);
            let completion = cat.climate.as_ref().and_then(|t| {
                let c = se_core::climate::complete(t, body_in.as_ref()?)?;
                debug!(
                    "climate of {}: {:.3} atm {:.0} K, ocean {:.2} km, age {:.2} Gyr, gases {:?}",
                    b.names[0],
                    c.pressure_atm,
                    c.t_surf,
                    c.ocean_depth_km,
                    light.age_gyr,
                    c.gas_percent(t).iter().take(4).collect::<Vec<_>>()
                );
                Some(c)
            });
            if let Some(c) = &completion {
                temperature = c.t_surf as f64;
            }
            // SE's surface parameters (and colour, SurfStyle) for the body.
            let greenhouse = b.block.sub("Atmosphere").and_then(|a| a.f64("Greenhouse")).unwrap_or(0.0);
            let (gen_in, given) = se_core::surface_gen::catalog_input(cat, i as usize, temperature - greenhouse, greenhouse, light.flux_mean, completion.as_ref());
            let surf_gen = se_core::surface_gen::generate(&gen_in, &given);
            // Only reasonably large bodies get a sprite; tiny ones are invisible at a distance. A thrown planet gets none:
            // far away its rock is drawn (two points would add up).
            if !runtime && (radius_m >= 20_000.0 || matches!(b.tag, BodyTag::Planet | BodyTag::DwarfPlanet | BodyTag::Moon)) {
                let c = b.color.map(|c| [c[0] as f32, c[1] as f32, c[2] as f32]).or(surf_gen.color).unwrap_or([1.0, 0.97, 0.92]);
                commands.spawn((SystemMember, BatchedSprite { owner: body_entity, rgb: c }));
            }
            let bump_km = se_core::surface_gen::catalog_bump_km(cat, i as usize, completion.as_ref());
            let arid = surf_gen.classes.volq == 1;
            let life = b.block.sub("Life").is_some();
            let mut terrain = crate::terrain::Terrain::new(radius_m, b, temperature, gen_in.t_class, surf_gen, completion.as_ref(), bump_km);
            terrain.glow_temps = (gen_in.t_eq, gen_in.t_surf);
            terrain.tidal_lock = body_in.as_ref().is_some_and(|c| c.tidally_locked);
            terrain.stellar_lock = completion.as_ref().and_then(|c| c.thermal)
                .map_or_else(|| body_in.as_ref().is_some_and(|c| c.tidally_locked && c.star_parent), |t| t.locked_to_star);
            terrain.land_plants = crate::scatter::land_plants(&b.block);
            terrain.pressure_atm = gen_in.pressure_atm;
            if terrain.has_ocean {
                terrain.gravity = se_core::liquid::surface_gravity(b, terrain.radius).unwrap_or(terrain.gravity);
                if let Some((liquid, solvents)) = se_core::liquid::Liquid::resolve(
                    b, &terrain.proc, completion.as_ref(), cat.climate.as_deref(), gen_in.pressure_atm,
                ) {
                    terrain.liquid = Some(liquid);
                    terrain.solvents = solvents;
                }
            }
            // (A thrown planet's rock stands in until its ground can be drawn whole; it holds no ground until its owner
            // gives it some.)
            (terrain.whole, terrain.suspended) = (runtime, runtime);
            // `SE_CIV_TEST=LEVEL` (tests only) gives every body with land plants a civilization of that
            // level: the nearby real ones all orbit deep-red dwarfs, whose light hides the towns by day.
            terrain.civ = b
                .civilization()
                .or(civ_test().filter(|_| terrain.land_plants))
                .map(|l| (l, se_core::procgen::civilization::culture_seed(b.names.first().map_or("", |n| n.as_str()))));
            if let Some((level, _)) = terrain.civ {
                info!("{}: a level {level} civilization", b.names.first().map_or("", |n| n.as_str()));
            } else if let (true, Some((h, seed))) = (active.colonies.contains(&i), active.home) {
                // A level 4 civilization's colony: level 3 towns of its culture, under domes where
                // there is no air to breathe.
                terrain.civ = Some((3, seed));
                terrain.domes = gen_in.pressure_atm < 0.05;
                info!(
                    "{}: a colony of {}{}",
                    b.names.first().map_or("", |n| n.as_str()),
                    cat.bodies[h as usize].names.first().map_or("", |n| n.as_str()),
                    if terrain.domes { ", domed" } else { "" }
                );
            }
            let extras = se_core::body_params::BodyExtras::from_body_block(&b.block);
            // The catalog's atmosphere, or the look SE gives a generated one.
            // Look: Opacity, Hue, Saturation, SkyLight (`AtmosphereParamsUniform::look`).
            // Its visual height: the catalog's `Height`, else SE's (FUN_140448ef0) from a scale height in
            // air (molar mass 29; a giant's hydrogen, 2.3, at 15.6 scale heights).
            let giant = terrain.proc.kind.is_giant();
            let catalog_height = |atm: &se_core::body_params::AtmosphereParams| {
                if atm.height_km > 0.0 {
                    return atm.height_km;
                }
                let (r_km, m_earth) = (radius_m / 1000.0, b.mass_kg / se_core::units::EARTH_MASS_KG);
                let g = se_core::units::G * b.mass_kg / (radius_m * radius_m);
                if g <= 0.0 {
                    return r_km * 0.01;
                }
                if giant {
                    (8.314 * temperature / (0.0023 * g) / 1000.0 * 15.6).max(100.0).min(r_km * 0.05)
                } else {
                    let scale_h = 8.314 * (temperature + atm.greenhouse_k) / (0.029 * g) / 1000.0;
                    se_core::climate::se_visual_atm_height_km(atm.pressure_atm as f32, scale_h as f32, m_earth as f32, r_km as f32) as f64
                }
            };
            let sky = match extras.atmosphere.as_ref().filter(|_| !extras.no_atmosphere) {
                Some(atm) => Some((
                    atm.model.clone().unwrap_or_else(|| "Earth".to_string()),
                    catalog_height(atm),
                    atm.bright as f32,
                    Vec4::new(atm.opacity as f32, atm.hue.unwrap_or(0.0) as f32, atm.saturation.unwrap_or(1.0) as f32, atm.sky_light as f32),
                )),
                None => completion.as_ref().zip(cat.climate.as_ref()).and_then(|(c, t)| {
                    let look = se_core::climate::atmosphere_look(gen_in.seeds.0, c, arid, life)?;
                    Some((
                        t.atm_models[look.model].clone(),
                        (c.atm_height_km * look.height_scale) as f64,
                        look.bright,
                        Vec4::new(look.opacity, 0.0, 1.0, look.sky_light),
                    ))
                }),
            };
            let mut held = None;
            if let Some((model, height_km, bright, look)) = sky {
                match atm_cache.get_or_load(&data.vfs, &model, &mut images) {
                    AtmLoad::Ready(gpu) => {
                        let sky = Sky { body: body_entity, radius_m, height_km, bright, look, pos, orient, shape };
                        attach_atmosphere(&mut commands, &mut meshes, &mut sky_mats, gpu, &sky, Some(&mut terrain));
                    }
                    AtmLoad::Pending => held = Some(PendingAtmosphere { model, height_km, bright, look, terrain: None }),
                    AtmLoad::Missing => warn!("atmosphere model {model} not found"),
                }
            }
            match b.block.str("Model") {
                Some(model_ref) => {
                    commands.entity(body_entity).insert(crate::body_models::BodyModel::new(model_ref));
                    if let Some(p) = held {
                        commands.entity(body_entity).insert(p);
                    }
                }
                // The ground waits for an atmosphere still being generated, so that it is built with it.
                None => match held {
                    Some(p) => {
                        commands.entity(body_entity).insert(PendingAtmosphere { terrain: Some(terrain), ..p });
                    }
                    None => {
                        commands.entity(body_entity).insert(terrain);
                    }
                },
            }
            if let Some(d) = defaults.as_ref() {
                crate::rings::spawn_rings(
                    &mut commands,
                    &data.vfs,
                    &mut meshes,
                    &mut images,
                    &mut ring_mats,
                    body_entity,
                    &b.block,
                    radius_m,
                    d.white.clone(),
                );
            }
            n_bodies += 1;
        }
        active.bodies.push(body_entity);
    }
    load.lit = lit;
    load.spent += t.elapsed();
    load.bodies += n_bodies;
    if load.pending.is_empty() && !load.entered {
        load.entered = true;
        info!("entered system {} ({} bodies) in {:.0} ms", active.name, load.bodies, load.spent.as_secs_f64() * 1e3);
    }
}

/// A body's atmosphere as drawn: model height (km), `Bright` and look, and the body's place.
struct Sky {
    body: Entity,
    radius_m: f64,
    height_km: f64,
    bright: f32,
    look: Vec4,
    pos: UPos,
    orient: DQuat,
    shape: DVec3,
}

/// Spawn a body's sky shell and give its terrain the atmosphere.
fn attach_atmosphere(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    sky_mats: &mut Assets<crate::atmosphere::SkyMaterial>,
    gpu: crate::atmosphere::AtmosphereGpu,
    sky: &Sky,
    terrain: Option<&mut crate::terrain::Terrain>,
) {
    let gpu = gpu.with_height(sky.radius_m, sky.height_km * 1000.0);
    let bright = sky.bright.max(0.1);
    let shell = crate::atmosphere::spawn_sky_shell(commands, meshes, sky_mats, &gpu, sky.radius_m, sky.height_km * 1000.0, bright, sky.look);
    commands.entity(shell).insert((
        SystemMember,
        SkyOf { body: sky.body },
        UPosition(sky.pos),
        // Turned with the body and flattened like it (`sky.wesl` works in the shell's frame).
        UOrientation(sky.orient),
        MeterScale(DVec3::splat(gpu.top_radius_m(sky.radius_m)) * sky.shape),
        Visibility::Hidden,
    ));
    if let Some(terrain) = terrain {
        terrain.atmosphere = Some(gpu);
        terrain.atm_bright = bright;
        terrain.atm_look = sky.look;
    }
}

/// A body whose atmosphere model is still being generated in the background (an add-on's
/// `.cfg`-only model, `AtmLoad::Pending`): its sky shell, and its terrain, held back so that its
/// ground is built with the atmosphere, wait for the model.
#[derive(Component)]
pub(crate) struct PendingAtmosphere {
    model: String,
    height_km: f64,
    bright: f32,
    look: Vec4,
    terrain: Option<crate::terrain::Terrain>,
}

/// Give the bodies waiting for their atmosphere model the model once it is ready (or their terrain
/// without it, should the model turn out missing).
fn attach_pending_atmospheres(
    mut commands: Commands,
    data: Res<SeData>,
    mut pending: Query<(Entity, &SystemBody, &mut PendingAtmosphere)>,
    (mut images, mut atm_cache): (ResMut<Assets<Image>>, ResMut<crate::atmosphere::AtmosphereCache>),
    mut meshes: ResMut<Assets<Mesh>>,
    mut sky_mats: ResMut<Assets<crate::atmosphere::SkyMaterial>>,
) {
    for (e, body, mut p) in &mut pending {
        let gpu = match atm_cache.get_or_load(&data.vfs, &p.model, &mut images) {
            AtmLoad::Pending => continue,
            AtmLoad::Ready(gpu) => Some(gpu),
            AtmLoad::Missing => {
                warn!("atmosphere model {} not found", p.model);
                None
            }
        };
        let mut terrain = p.terrain.take();
        if let Some(gpu) = gpu {
            // (The catalog's size: the model's height is made relative to it, and the shell drawn scaled.)
            let sky = Sky { body: e, radius_m: body.catalog_radius_m, height_km: p.height_km, bright: p.bright, look: p.look, pos: body.pos, orient: body.orient, shape: body.catalog_shape };
            attach_atmosphere(&mut commands, &mut meshes, &mut sky_mats, gpu, &sky, terrain.as_mut());
        }
        let mut ec = commands.entity(e);
        ec.remove::<PendingAtmosphere>();
        if let Some(t) = terrain {
            ec.insert(t);
        }
    }
}

/// Add a procedural star to the catalog without its planets (a barycentre when SE makes it a
/// multiple system, its components coming with the planets); returns its star index.
pub fn promote_star(cat: &mut se_core::catalog::Catalog, mut rec: se_core::catalog::StarRecord) -> u32 {
    // SE turns a procedural star into a multiple system's barycentre (CreateProcedural).
    let (params, seed) = proc_system_input(&rec);
    rec.barycenter = se_core::procgen::is_multiple(&params, seed);
    cat.add_star_record(rec)
}

/// Add a procedural star to the catalog together with its generated planetary system, at once;
/// returns its star index.
pub fn materialize_star(cat: &mut se_core::catalog::Catalog, rec: se_core::catalog::StarRecord) -> u32 {
    let idx = promote_star(cat, rec);
    if needs_system(cat, idx) {
        let out = generate(cat, idx, true)();
        load_generated(cat, idx, out);
    }
    idx
}

/// A procedural star still without its generated system (component stars and planets).
fn needs_system(cat: &se_core::catalog::Catalog, idx: u32) -> bool {
    let s = &cat.stars[idx as usize];
    s.source == "procedural" && cat.children_of(&s.names[0]).is_empty()
}

/// The generated systems to free when `count` are kept and the cache holds `cap`: the least
/// recently entered first, never one in `keep` (the one entered, the one being left and those the
/// camera's selection, binding, flight and selection history are in).
fn systems_to_unload(entered: &std::collections::VecDeque<u32>, count: usize, cap: usize, keep: &[u32]) -> Vec<u32> {
    entered.iter().copied().filter(|r| !keep.contains(r)).take(count.saturating_sub(cap)).collect()
}

/// Load a star's generated planetary system (with SE's component stars for a procedural star)
/// into the catalog.
fn load_generated(cat: &mut se_core::catalog::Catalog, idx: u32, (g, doc, took, living): Generated) {
    let t = std::time::Instant::now();
    // The bodies whose life has land plants (the scatter's vegetation), for finding them.
    let plants: Vec<&str> = doc.items.iter().filter(|it| it.block.as_ref().is_some_and(crate::scatter::land_plants)).filter_map(|it| it.name()).collect();
    if !plants.is_empty() {
        info!("generated bodies with land plants: {}", plants.join(", "));
    }
    cat.load_doc(doc, se_core::climate::PROCEDURAL_SOURCE);
    if let Some(m) = g.root_mass_sol {
        // The record becomes the system's barycentre, of all its stars' mass; the star's own is
        // kept for generating the system again (`proc_system_input`) once it has been unloaded.
        let st = &mut cat.stars[idx as usize];
        if st.block.f64(OWN_MASS_KEY).is_none() {
            st.block.items.push(se_core::sc::Item { key: OWN_MASS_KEY.into(), args: vec![se_core::sc::Value::Num(st.mass_kg)], ..default() });
        }
        st.mass_kg = m * se_core::units::SOLAR_MASS_KG;
        cat.note_edit();
    }
    cat.finalize();
    let name = &cat.stars[idx as usize].names[0];
    info!(
        "generated system for {name} in {took:.0?}, loaded in {:.0?} ({} stars, {} bodies, {} binary planets, {living} with life)",
        t.elapsed(),
        g.stars.len().max(1),
        g.bodies.len(),
        g.barycenters.len()
    );
}

/// The star of a catalog system SE fills with a generated one: a system without catalog bodies
/// whose one real star (alone, or under its barycentre) has no `NoPlanets true`.
pub(crate) fn generated_system_star(cat: &se_core::catalog::Catalog, root: u32) -> Option<u32> {
    let r = &cat.stars[root as usize];
    if r.source == "procedural" {
        return None;
    }
    let mut stars = vec![root];
    for m in cat.system_members(&r.names[0]) {
        match m {
            ObjectRef::Body(_) => return None,
            ObjectRef::Star(i) if !stars.contains(&i) => stars.push(i),
            _ => {}
        }
    }
    let mut real = stars.into_iter().filter(|&i| !cat.stars[i as usize].barycenter);
    let star = real.next()?;
    if real.next().is_some() || cat.stars[star as usize].block.bool("NoPlanets") == Some(true) {
        return None;
    }
    Some(star)
}

/// The key of a star record's own mass (kg) once its generated system made it a barycentre.
const OWN_MASS_KEY: &str = "PortOwnMassKg";

/// The generator's input for a procedural star's planetary system (its star and seed).
pub fn proc_system_input(st: &se_core::catalog::StarRecord) -> (se_core::procgen::StarParams, u64) {
    let lum_bol = se_core::star::lum_from_abs_mag(st.abs_mag) * 10f64.powf(-0.4 * se_core::star::bolometric_correction(st.teff));
    // The star's own mass, not its system's (`load_generated`). Catalog stars may lack a mass or
    // radius: the main-sequence values for their light.
    let mass_kg = st.block.f64(OWN_MASS_KEY).unwrap_or(st.mass_kg);
    let mass_sol = if mass_kg > 0.0 { mass_kg / se_core::units::SOLAR_MASS_KG } else { lum_bol.max(1e-4).powf(1.0 / 3.5).clamp(0.08, 80.0) };
    let radius_sol = if st.radius_km > 0.0 {
        st.radius_km / se_core::units::SOLAR_RADIUS_KM
    } else {
        se_core::star::radius_from_lum_teff(lum_bol, st.teff.max(1000.0))
    };
    // The star's own age, [Fe/H] and C/O when its record gives them (procedural stars carry SE's
    // draws, `procedural_star_record`), and SE's position seed (06-015).
    let given = |k: &str| st.block.f64(k).filter(|v| v.is_finite());
    let se_seed = se_core::procgen::se_system_seed(st);
    let params = se_core::procgen::StarParams {
        name: st.names[0].clone(),
        mass_sol,
        lum_bol,
        teff: st.teff,
        radius_sol,
        age_gyr: given("Age").unwrap_or(4.0),
        feh: given("FeH").unwrap_or(0.0),
        kind: st.class.kind,
        class: Some(st.class.clone()),
        c_to_o: given("CtoO"),
        se_seed: Some(se_seed),
    };
    let seed = se_core::proc_surface::name_seed(&params.name);
    (params, seed)
}

pub fn procedural_star_record(s: &crate::procstars::ProcStarInfo, pos_pc: DVec3) -> se_core::catalog::StarRecord {
    use se_core::star;
    let class = star::SpectralClass::parse(&s.class);
    let teff = s.teff as f64;
    let abs_mag = s.abs_mag as f64;
    let lum_bol = star::lum_from_abs_mag(abs_mag) * 10f64.powf(-0.4 * star::bolometric_correction(teff));
    // SE's star physics (procgen::se_stars), drawn on a stream of the star's name (assumed):
    // - mass from light (FUN_1401dd9f0; a giant's from its giant light, as FUN_1401d63b0 sets it
    //   after FUN_1401d70c0), and a giant's age at the end of its lifetime (FUN_1401d63b0:194-200);
    // - solitary white dwarfs, neutron stars and black holes alike: SE's mass laws, radii for the
    //   mass and the remnant draws (FUN_1401d63b0:46-56, FUN_1401d5fe0);
    // - [Fe/H] and C/O by the star's place in its galaxy (FUN_1401d63b0); cluster members (`RSC`)
    //   draw a cluster's (FUN_1401d6c60), their age and [Fe/H] coming from `clusters::member_record`.
    use se_core::procgen::se_stars as ss;
    let record = |abs_mag: f64, teff: f64, radius_km: f64, mass_sol: f64, age: f64, feh: f64, cto: f64| se_core::catalog::StarRecord {
        names: vec![s.name.clone()],
        barycenter: false,
        parent: None,
        pos_pc,
        has_position: true,
        class: class.clone(),
        abs_mag,
        teff,
        radius_km,
        mass_kg: mass_sol * se_core::units::SOLAR_MASS_KG,
        orbit: None,
        rotation: se_core::rotation::RotationModel::default(),
        source: "procedural".into(),
        block: se_core::sc::parse(&format!("Age {age}\nFeH {feh}\nCtoO {cto}\n")),
    };
    // A rogue planet of SE's star octree: a dark system centre, its planet generated at its place.
    if class.kind == se_core::star::StarKind::Planemo {
        let f = s.se.unwrap_or(crate::procstars::SeStarFacts { mass_sol: 0.0, age_gyr: 4.0, feh: 0.0, c_to_o: 0.55 });
        return record(30.0, 1000.0, 0.0, 0.0, f.age_gyr as f64, f.feh as f64, f.c_to_o as f64);
    }
    // A galaxy field star of SE's star octree carries its generator's mass, age, [Fe/H] and C/O.
    if let Some(f) = s.se.filter(|f| f.mass_sol > 0.0) {
        let mass = f.mass_sol as f64;
        let radius_km = ss::remnant_radius_km(class.kind, mass).unwrap_or_else(|| star::radius_from_lum_teff(lum_bol, teff) * se_core::units::SOLAR_RADIUS_KM);
        return record(abs_mag, teff, radius_km, mass, f.age_gyr as f64, f.feh as f64, f.c_to_o as f64);
    }
    let h = se_core::proc_surface::name_seed(&s.name);
    let mut r = se_core::surface_gen::SeRng::new(h as u32, (h >> 32) as u32);
    let (lum_code, letter, _) = se_core::climate::star_class_bits(&class);
    let remnant = ss::remnant_mass(&mut r, class.kind);
    let (mass_sol, radius_km) = match remnant {
        Some(m) => (m, ss::remnant_radius_km(class.kind, m).unwrap_or(0.0)),
        None => (ss::mass_from_lum(lum_bol, lum_code, letter), star::radius_from_lum_teff(lum_bol, teff) * se_core::units::SOLAR_RADIUS_KM),
    };
    let lifetime = se_core::climate::star_lifetime_gyr(mass_sol as f32, lum_code) as f64;
    let draw = if remnant.is_some() {
        ss::remnant_star(&mut r)
    } else {
        let x = crate::procstars::galaxy_radius_fraction(pos_pc).unwrap_or(2.0 / 3.0);
        let mut d = ss::field_star(&mut r, x, lifetime);
        match s.age_feh {
            // A cluster member: its cluster's age and [Fe/H] with SE's scatter (clusters.rs).
            Some((age, feh)) => (d.age_gyr, d.feh) = (age as f64, feh as f64),
            None => {
                if s.name.starts_with("RSC ") {
                    d = ss::group_star(&mut r, d.age_gyr);
                }
                if lum_code <= 6 {
                    d.age_gyr = lifetime.min(ss::MAX_AGE_GYR);
                }
            }
        }
        d
    };
    let block = se_core::sc::parse(&format!("Age {}\nFeH {}\nCtoO {}\n", draw.age_gyr, draw.feh, draw.c_to_o));
    se_core::catalog::StarRecord {
        names: vec![s.name.clone()],
        barycenter: false,
        parent: None,
        pos_pc,
        has_position: true,
        class,
        abs_mag,
        teff,
        radius_km,
        mass_kg: mass_sol * se_core::units::SOLAR_MASS_KG,
        orbit: None,
        rotation: se_core::rotation::RotationModel::default(),
        source: "procedural".into(),
        block,
    }
}

fn spawn_sprite(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    mats: &mut Assets<SunSpriteMaterial>,
    settings: &StarSettings,
    owner: Entity,
    rgb: [f32; 3],
    abs_mag: f32,
) {
    let mesh = meshes.add(star_sprite_mesh(rgb, abs_mag));
    let material = mats.add(SunSpriteMaterial {
        uniforms: uniforms_for(Vec3::ZERO, settings),
    });
    commands.spawn((
        SystemMember,
        Mesh3d(mesh),
        MeshMaterial3d(material.clone()),
        Transform::IDENTITY,
        Visibility::Visible,
        NoFrustumCulling,
        BodySprite { owner, material, shown: None, pace: Default::default() },
    ));
    let _ = RenderAssetUsages::RENDER_WORLD;
}

/// A star's own sprite: one point of colour `rgb` and absolute magnitude `abs_mag` (`throw/stars.rs` draws a thrown
/// star's with it too).
pub(crate) fn star_sprite_mesh(rgb: [f32; 3], abs_mag: f32) -> Mesh {
    let (mut p, mut d, mut c, mut i) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    push_star(&mut p, &mut d, &mut c, &mut i, [0.0; 3], rgb, abs_mag);
    build_sprite_mesh(p, d, c, i)
}

/// update_bodies' plan of the members' parent chains, and its ancestors' positions this frame.
#[derive(Default)]
struct BodyPlan {
    plan: se_core::ephemeris::BatchPlan,
    frame: se_core::ephemeris::PlanFrame,
}

fn update_bodies(
    data: Res<SeData>,
    sim: Res<SimTime>,
    overrides: Res<crate::throw::BodyOverrides>,
    mut q: Query<(&mut SystemBody, &mut UPosition, &mut UOrientation, Option<&mut MeterScale>)>,
    mut plan: Local<BodyPlan>,
    mut overridden: Local<bool>,
) {
    let eph = Ephemeris::new(&data.catalog);
    // The plan holds parents found by name: rebuild it when the catalog changes (names are
    // re-registered or unloaded) and when members join. Members that left only cost a little work.
    if data.is_changed() || q.iter_mut().any(|(b, ..)| b.is_added()) {
        plan.plan = se_core::ephemeris::BatchPlan::new(&data.catalog, q.iter().map(|(b, ..)| b.obj));
    }
    // Each parent (the Sun, the planets) once, instead of once per child.
    let BodyPlan { plan, frame } = &mut *plan;
    plan.solve_parents(&eph, sim.jd, frame);
    // Thousands of bodies (asteroids, comets) in the Solar System: spread over threads.
    q.par_iter_mut().for_each(|(mut b, mut pos, mut rot, _)| {
        (b.pos, b.orient) = plan.solve(&eph, b.obj, frame);
        pos.0 = b.pos;
        rot.0 = b.orient;
    });
    // After the orbits: a body's moons were solved from its orbit, never from its override (the spec's D2).
    if overrides.is_empty() && !*overridden {
        return;
    }
    *overridden = !overrides.is_empty();
    for (mut b, mut pos, mut rot, scale) in &mut q {
        match overrides.get(b.obj) {
            Some(o) => {
                (b.pos, b.orient, b.radius_m, b.shape, b.shape_frame, b.gone) = (o.pos, o.orient, o.radius_m, o.shape, o.shape_frame, o.gone);
                b.temperature_k = o.temperature_k;
                pos.0 = b.pos;
                rot.0 = b.orient;
            }
            // (A body made while the game runs is hidden without its override.)
            None if b.radius_m != b.catalog_radius_m || b.shape != b.catalog_shape || b.shape_frame != DQuat::IDENTITY || b.gone != b.runtime || b.temperature_k.is_some() => {
                (b.radius_m, b.shape, b.shape_frame, b.gone, b.temperature_k) = (b.catalog_radius_m, b.catalog_shape, DQuat::IDENTITY, b.runtime, None);
            }
            None => continue,
        }
        // A star's sphere (and a body drawn as a sphere) is the body's own mesh.
        let want = DVec3::splat(b.radius_m) * b.shape;
        if let Some(mut s) = scale.filter(|s| s.0 != want) {
            s.0 = want;
        }
    }
}

/// SE's colour of a star's light on its planets (FUN_1404d6970): the star's colour, brightest channel
/// 1, pulled towards its luma by the illumination saturation: `SunIllumSaturation`, or with
/// `IllumSaturationAuto` [`auto_illum_saturation`] of the star's temperature.
pub(crate) fn illum_color(c: Vec3, teff: f32, s: &StarSettings) -> Vec3 {
    let c = c / c.max_element().max(1e-3);
    let sat = if s.illum_saturation_auto { auto_illum_saturation(teff) } else { s.illum_saturation };
    let luma = Vec3::splat((0.299 * c.x * c.x + 0.587 * c.y * c.y + 0.114 * c.z * c.z).sqrt());
    luma + (c - luma) * sat
}

/// SE's automatic illumination saturation for a star of temperature `t` (FUN_1401a5270, its default
/// colour mode 2), approximating how the eye sees the light: 0.87 at 2000 K, none near 6000 K,
/// 0.45 at 10000 K and 0.75 from 18700 K.
fn auto_illum_saturation(t: f32) -> f32 {
    if t <= 6000.0 {
        (1.071_384_8 - t * 5.220_866_3e-5 - t * t * 2.335_497_3e-8).clamp(0.0, 1.0)
    } else if t <= 6700.0 {
        t * 2.08 / 6000.0 - 2.08
    } else if t < 18700.0 {
        ((t - 5200.0) / 24000.0).sqrt()
    } else {
        0.75
    }
}

/// SE's planet shine from body `p` onto `target` (FUN_1404da600): each star lighting `p`, of flux
/// `F` there, adds `F (R/d)^2 albedo Lambert(a) clamp(pi - asin(R/d) - a, 0, 1)` times the opposition
/// surge, `a` the phase angle at `p`; the total is scaled by the luminance of `p`'s colour (its
/// PlanetShineMode 1 colour) and the light's colour is `p`'s times the stars', brightest channel 1.
pub(crate) fn planet_shine(pos: UPos, radius_m: f64, albedo: f64, color: Vec3, hapke: Option<(f32, f32, f32)>, stars: &[(f64, UPos, Vec3)], target: UPos) -> Option<(f64, Vec3)> {
    use std::f64::consts::PI;
    let to_target = target.delta_m(pos);
    let d = to_target.length();
    if d <= radius_m || radius_m <= 0.0 {
        return None;
    }
    let (rd, to_target) = (radius_m / d, to_target / d);
    let max_phase = PI - rd.asin();
    let (mut total, mut rgb) = (0.0, Vec3::ZERO);
    for &(flux, star_pos, star_rgb) in stars {
        let cos = star_pos.delta_m(pos).normalize_or(DVec3::Y).dot(to_target).clamp(-1.0, 1.0);
        let a = cos.acos();
        let lambert = a.sin() / PI + (1.0 - a / PI) * cos;
        let mut f = flux * rd * rd * albedo * lambert * (max_phase - a).clamp(0.0, 1.0);
        if let Some((h, spot, inv_w)) = hapke {
            let surge = spot / (((1.0 - cos) / (1.0 + cos).max(1e-9)).sqrt() as f32 * inv_w + 1.0) + 1.0;
            f *= if h < 0.0 { 1.0 } else if h <= 1.0 { ((surge - 1.0) * h + 1.0) as f64 } else { surge as f64 };
        }
        if f > 0.0 {
            total += f;
            rgb += star_rgb * f as f32;
        }
    }
    let rgb = rgb * color;
    let max = rgb.max_element();
    (total > 0.0 && max > 0.0).then(|| (total * color.dot(Vec3::new(0.299, 0.587, 0.114)) as f64, rgb / max))
}

/// The bodies' family tree for planet shine, rebuilt when the set of bodies changes.
#[derive(Default)]
struct ShineTree {
    key: (usize, u64),
    /// The bodies (not stars) and their parents.
    entities: Vec<Entity>,
    parent: Vec<Option<ObjectRef>>,
    index: std::collections::HashMap<Entity, usize>,
    by_ref: std::collections::HashMap<ObjectRef, usize>,
    children: std::collections::HashMap<ObjectRef, Vec<usize>>,
}

impl ShineTree {
    /// SE's planet-shine sources for body `i` (FUN_1404bbf40): its own moons, then up its parents,
    /// a planet itself, and at the first star or barycentre its other children (may repeat one).
    fn sources(&self, i: usize, obj: ObjectRef, out: &mut Vec<usize>) {
        out.clear();
        out.extend(self.children.get(&obj).into_iter().flatten());
        let mut up = self.parent[i];
        for _ in 0..8 {
            let Some(r) = up else { break };
            match self.by_ref.get(&r) {
                Some(&p) => {
                    out.push(p);
                    up = self.parent[p];
                }
                None => {
                    out.extend(self.children.get(&r).into_iter().flatten().filter(|&&c| c != i));
                    break;
                }
            }
        }
    }
}

/// A star's luminosity (the Sun's) and effective temperature (K): its catalog record's, or the light a
/// `throw::BodyOverrides` entry gives it.
pub(crate) fn star_light(cat: &se_core::catalog::Catalog, i: u32, overrides: &crate::throw::BodyOverrides) -> (f64, f64) {
    let s = &cat.stars[i as usize];
    match overrides.get(ObjectRef::Star(i)).and_then(|o| o.star) {
        Some(l) => (l.luminosity_suns(), l.temperature_k),
        None => (se_core::star::lum_from_abs_mag(s.abs_mag), s.teff),
    }
}

fn update_lighting(
    data: Res<SeData>,
    fade: Res<LightingFade>,
    settings: Res<StarSettings>,
    sprites: Query<&BatchedSprite>,
    terrains: Query<&crate::terrain::Terrain>,
    overrides: Res<crate::throw::BodyOverrides>,
    loose: Res<crate::throw::LooseLights>,
    mut tree: Local<ShineTree>,
    mut q: Query<(Entity, &SystemBody, &mut BodyLighting)>,
) {
    let cat = &data.catalog;
    // The suns (`suns.rs`): the system's stars that are not gone, then the loose lights. The eye adapts to its sun: SE
    // shows a red dwarf's planet tan, not deep red (the star itself is still drawn in its full colour); each sun's colour
    // is worked out once a frame, as every body takes its colour from the same few suns.
    let suns = sun_list(cat, q.iter().map(|(_, b, _)| b), &overrides, &loose, &settings);
    // A body's main light: the brightest full sun that lights it (a hot body leads only where no full sun lights it).
    let brightest_at = |pos: UPos, obj: ObjectRef| main_light(&suns, pos, Some(obj));
    // A body's suns of the most flux, its main light first (flux, index in `suns`).
    let star_lights = |pos: UPos, obj: ObjectRef| {
        let mut lit = lights_at(&suns, pos, Some(obj));
        lit.truncate(MAX_LIGHTS);
        lit
    };
    let star_color = |k: usize| suns[k].color;
    let fade_fluxes = fade.fluxes();
    let star_light = |pos: UPos, l: (f64, usize)| Lit::of_sun(&suns, pos, l);

    // SE lights a body with its up to MAX_LIGHTS lights of the most flux (FUN_1404bf5c0): its stars
    // and, with planet shine, the planets and moons around it. Only bodies drawn as discs (or their
    // rings) show more than their brightest star.
    let mut full: std::collections::HashMap<Entity, Vec<Lit>> = std::collections::HashMap::new();
    if fade.planet_shine && q.iter().any(|(_, b, _)| !b.star && b.px_radius >= 0.5) {
        let key = q.iter().fold((0usize, 0u64), |(n, h), (e, _, _)| (n + 1, h ^ e.to_bits().wrapping_mul(0x9e37_79b9_7f4a_7c15)));
        if tree.key != key {
            *tree = ShineTree { key, ..default() };
            for (e, b, _) in &q {
                let ObjectRef::Body(i) = b.obj else { continue };
                let parent = cat.find(&cat.bodies[i as usize].parent);
                let k = tree.entities.len();
                tree.entities.push(e);
                tree.parent.push(parent);
                tree.index.insert(e, k);
                tree.by_ref.insert(b.obj, k);
                if let Some(p) = parent {
                    tree.children.entry(p).or_default().push(k);
                }
            }
        }
        // Each body's position and the most light it can reflect, `F R^2 albedo` doubled for the
        // opposition surge and times its stars (SE's albedo for a body without one: FUN_1404da600).
        let reach: Vec<(UPos, f64, f64)> = tree
            .entities
            .iter()
            .map(|&e| {
                let Ok((_, b, _)) = q.get(e) else { return (UPos::ZERO, 0.0, 0.0) };
                let ObjectRef::Body(i) = b.obj else { return (b.pos, 0.0, 0.0) };
                if b.gone {
                    return (b.pos, 0.0, 0.0);
                }
                let albedo = Some(cat.bodies[i as usize].albedo).filter(|&a| a > 0.0).unwrap_or(0.36);
                // A body inside its star (an orbit the port cannot place) reflects nothing.
                let flux = brightest_at(b.pos, b.obj).filter(|&(_, k)| suns[k].pos.delta_m(b.pos).length() > suns[k].radius_m).map_or(0.0, |l| l.0);
                (b.pos, albedo, 2.0 * flux * b.radius_m * b.radius_m * albedo * suns.len().min(MAX_LIGHTS) as f64)
            })
            .collect();
        let end_flux = fade.end_flux() / fade.planet_shine_bright.max(1e-30);
        let mut colors: Option<std::collections::HashMap<Entity, Vec3>> = None;
        let mut sources = Vec::new();
        // (A thrown planet holding no ground is drawn as its rock: its own lighting, none of this.)
        for (e, b, _) in q.iter().filter(|(e, b, _)| !b.star && !b.gone && b.px_radius >= 0.5 && !terrains.get(*e).is_ok_and(|t| t.suspended)) {
            let Some(&i) = tree.index.get(&e) else { continue };
            let mut lights: Vec<Lit> = star_lights(b.pos, b.obj).into_iter().map(|l| star_light(b.pos, l)).collect();
            tree.sources(i, b.obj, &mut sources);
            let mut seen: Vec<usize> = Vec::new();
            for &k in &sources {
                // Most of a star's other planets are far too faint: skip them before the trigonometry.
                let (pos, albedo, power) = reach[k];
                if power < end_flux * pos.delta_m(b.pos).length_squared() || seen.contains(&k) {
                    continue;
                }
                seen.push(k);
                let src = tree.entities[k];
                let Ok((_, p, _)) = q.get(src) else { continue };
                let lit: Vec<(f64, UPos, Vec3)> = star_lights(p.pos, p.obj).into_iter().map(|(f, s)| (f, suns[s].pos, star_color(s))).collect();
                let colors = colors.get_or_insert_with(|| sprites.iter().map(|s| (s.owner, Vec3::from_array(s.rgb))).collect());
                let color = colors.get(&src).copied().unwrap_or(Vec3::ONE);
                let hapke = terrains.get(src).ok().map(|t| (t.surf_modulate.w, t.surf_hapke.x, t.surf_hapke.y));
                if let Some((flux, color)) = planet_shine(p.pos, p.radius_m, albedo, color, hapke, &lit, b.pos) {
                    let dir = p.pos.delta_m(b.pos).normalize_or(DVec3::Y).as_vec3();
                    lights.push(Lit { flux: flux * fade.planet_shine_bright, dir, color, star: false, capped: false });
                }
            }
            full.insert(e, lights);
        }
    }

    for (e, b, mut light) in &mut q {
        if b.star {
            continue;
        }
        let Some((main_flux, main_star)) = brightest_at(b.pos, b.obj).filter(|_| !b.gone) else {
            // No sun (or the body is gone): SE lights nothing.
            (light.sun_intensity, light.rings_intensity, light.heat, light.n_extra) = (0.0, 0.0, 0.0, 0);
            continue;
        };
        let s = &suns[main_star];
        light.sun_dir = s.pos.delta_m(b.pos).normalize_or(DVec3::Y).as_vec3();
        light.sun_color = star_color(main_star);
        light.star_pos = s.pos;
        light.star_radius_m = s.radius_m;
        light.star_teff = s.teff.max(500.0) as f32;
        light.heat = main_flux as f32;
        light.n_extra = 0;
        let more = || (suns.len() > 1 && b.px_radius >= 0.15).then(|| star_lights(b.pos, b.obj).into_iter().map(|l| star_light(b.pos, l)).collect());
        let Some(mut lights) = full.remove(&e).or_else(more) else {
            // Too small to show more than its brightest star (and the only one in most systems). (SE's intensity of a
            // lone light is at most 1: a hot body leading is no brighter than a main sun, as `suns::shown` has it.)
            light.sun_intensity = fade_fluxes.planet_intensity(main_flux);
            light.rings_intensity = if s.full && fade_fluxes.rings_lit(main_flux) { light.sun_intensity } else { 0.0 };
            continue;
        };
        // The main light stays first; the rest by flux (`suns::shown`). Rings take the full suns only.
        let shown = shown(&fade, &mut lights);
        light.sun_intensity = shown.first().copied().unwrap_or(0.0);
        light.rings_intensity = if s.full && fade_fluxes.rings_lit(main_flux) { light.sun_intensity } else { 0.0 };
        for (l, &k) in lights.iter().zip(&shown).skip(1) {
            let n = light.n_extra;
            light.extra[n] = ExtraLight::from_source(l, k, fade_fluxes);
            light.n_extra += 1;
        }
    }
}

/// Camera inside an optically thick giant. The photosphere, corona, atmospheric
/// disc and flare are separate passes. Give them the same view of the sky.
#[derive(Resource, Default)]
pub(crate) struct OpaqueDeck(pub Option<(Entity, f32)>);

/// Approximate projected radius in pixels for each body.
pub(crate) fn update_projected_size(
    cam: Res<FlyCamera>,
    windows: Query<&Window>,
    cams: Query<&Projection, With<MainCamera>>,
    mut q: Query<(Entity, &mut SystemBody)>,
    terrain: Query<&crate::terrain::Terrain>,
    mut deck: ResMut<OpaqueDeck>,
) {
    let h = windows.iter().next().map(|w| w.height() as f64).unwrap_or(900.0);
    let fov = cams
        .iter()
        .next()
        .and_then(|p| match p {
            Projection::Perspective(p) => Some(p.fov as f64),
            _ => None,
        })
        .unwrap_or(1.0);
    let k = h * 0.5 / (fov * 0.5).tan();
    deck.0 = None;
    for (entity, mut b) in &mut q {
        // A gone body covers nothing: whatever is drawn from its size on screen (ground, sky, star sphere) hides.
        if b.gone {
            b.px_radius = 0.0;
            continue;
        }
        let d = b.pos.delta_m(cam.pos).length().max(1e-3);
        if d <= b.radius_m * 1.2 && let Ok(t) = terrain.get(entity)
            && let Some(h) = crate::volumetric_clouds::opaque_giant_depth(&b, t, cam.pos)
        {
            deck.0 = Some((entity, h));
        }
        b.px_radius = if d <= b.radius_m { 1e9 } else { (b.radius_m / (d * d - b.radius_m * b.radius_m).sqrt()) * k };
    }
}

/// Apparent magnitude of a body lit by a star (Lambert phase function).
fn body_apparent_mag(data: &SeData, body: &SystemBody, light: &BodyLighting, cam: UPos) -> f64 {
    let cat = &data.catalog;
    let albedo = match body.obj {
        ObjectRef::Body(i) => cat.bodies[i as usize].albedo.clamp(0.01, 1.0),
        _ => 0.3,
    };
    let to_obs = cam.delta_m(body.pos);
    let d_obs = to_obs.length().max(1.0);
    let to_star = light.star_pos.delta_m(body.pos);
    let d_star = to_star.length().max(1.0);
    let cos_a = (to_obs / d_obs).dot(to_star / d_star).clamp(-1.0, 1.0);
    let alpha = cos_a.acos();
    let phase = ((alpha.sin() + (std::f64::consts::PI - alpha) * cos_a) / std::f64::consts::PI).max(1e-6);
    // The star's apparent magnitude at the body, from its flux there.
    let star_mag_at_body = -26.74 - 2.5 * (light.heat as f64).max(1e-30).log10();
    star_mag_at_body - 2.5 * (albedo * phase * (body.radius_m / d_obs).powi(2)).log10()
}

fn batch_uniforms(settings: &StarSettings) -> crate::stars::StarParams {
    let mut u = uniforms_for(Vec3::ZERO, settings);
    // Magnitudes arrive per vertex; planets keep their colour (SE's PLANET sprite has no greying).
    u.params2.x = 0.0;
    u.params2.y = 0.0;
    u.params2.w = 0.0;
    u.anchor = Vec4::new(0.0, 0.0, 0.0, 3.0);
    u
}

fn setup_sprite_batch(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut mats: ResMut<Assets<StarMaterial>>,
    settings: Res<StarSettings>,
) {
    let (mut p, mut d, mut c, mut i) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    push_star(&mut p, &mut d, &mut c, &mut i, [0.0; 3], [0.0; 3], 99.0);
    let mesh = meshes.add(build_sprite_mesh(p, d, c, i));
    let material = mats.add(StarMaterial {
        uniforms: batch_uniforms(&settings),
        camera: crate::stars::SPRITE_CAMERA,
    });
    commands.spawn((
        Mesh3d(mesh.clone()),
        MeshMaterial3d(material.clone()),
        Transform::IDENTITY,
        Visibility::Visible,
        NoFrustumCulling,
    ));
    commands.insert_resource(BodySpriteBatch { mesh, material });
}

fn update_sprites(
    cam: Res<FlyCamera>,
    space: Res<crate::universe::ScaledSpace>,
    data: Res<SeData>,
    settings: Res<StarSettings>,
    bodies: Query<(&SystemBody, &BodyLighting)>,
    occluders: Query<(&SystemBody, Option<&crate::terrain::Terrain>)>,
    (overrides, real): (Res<crate::throw::BodyOverrides>, Res<Time<Real>>),
    mut sprites: Query<(&mut BodySprite, &Mesh3d, &mut Visibility)>,
    batched: Query<&BatchedSprite>,
    batch: Option<Res<BodySpriteBatch>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut mats: ResMut<Assets<StarMaterial>>,
    mut sun_mats: ResMut<Assets<SunSpriteMaterial>>,
    mut last: Local<(Vec<[f32; 3]>, Vec<[f32; 4]>)>,
) {
    // Stars: a few sprites with their own material.
    for (mut sprite, mesh, mut vis) in &mut sprites {
        let Ok((body, _)) = bodies.get(sprite.owner) else { continue };
        if body.gone {
            *vis = Visibility::Hidden;
            continue;
        }
        // A star given another light: its point rebuilt for it at the pace of `throw::RedrawPace` (a light that changes
        // every frame rebuilds it at most every `STAR_REDRAW_S`, at once to the final light when the change ends), and
        // once more when the light ends; logged once a change.
        if let ObjectRef::Star(i) = body.obj {
            let want = if overrides.is_empty() { None } else { overrides.get(body.obj).and_then(|o| o.star) };
            let shown = sprite.shown;
            if let Some((show, first)) = sprite.pace.next(shown, want, real.elapsed_secs_f64()) {
                let s = &data.catalog.stars[i as usize];
                let (t, mag) = show.map_or((s.teff, s.abs_mag as f32), |l| (l.temperature_k, se_core::star::abs_mag_from_lum(l.luminosity_suns()) as f32));
                if let Some(mut m) = meshes.get_mut(&mesh.0) {
                    *m = star_sprite_mesh(star_render_color(s.class.kind, t), mag);
                }
                sprite.shown = show;
                if first {
                    info!("throw: the sprite of {} follows {}", data.catalog.display_name(body.obj), show.map_or("its catalog light".to_string(), |l| format!("a new light ({:.4} suns at {:.0} K)", l.luminosity_suns(), l.temperature_k)));
                }
            }
        }
        let rel_pc = (cam.pos.delta_m(body.pos) / METERS_PER_PC).as_vec3();
        let tint = sun_sprite_tint(body, cam.pos, &occluders);
        *vis = if tint.max_element() > 0.0 { Visibility::Visible } else { Visibility::Hidden };
        if let Some(mut m) = sun_mats.get_mut(&sprite.material) {
            m.uniforms = uniforms_for(rel_pc, &settings);
            m.uniforms.tint = tint.extend(1.0);
        }
    }
    // Everything else: one batched mesh in render space.
    let Some(batch) = batch else { return };
    if settings.is_changed() {
        if let Some(mut m) = mats.get_mut(&batch.material) {
            m.uniforms = batch_uniforms(&settings);
        }
    }
    let (mut p, mut d, mut c, mut i) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for s in &batched {
        let Ok((body, light)) = bodies.get(s.owner) else { continue };
        if body.gone {
            continue;
        }
        // Hand over to the resolved disk as it grows.
        let fade = 1.0 - ((body.px_radius - 0.5) / 1.0).clamp(0.0, 1.0) as f32;
        if fade <= 0.0 {
            continue;
        }
        let m_app = body_apparent_mag(&data, body, light, cam.pos) as f32;
        if m_app > settings.mag_limit + settings.zoom_mag() + 2.0 {
            continue;
        }
        // Anchor just in front of the body so its own disk never hides the sprite.
        // Pull in render space (after scaled-space mapping) by the body's angular
        // radius so the ratio survives the depth compression.
        let delta = body.pos.delta_m(cam.pos);
        let dist = delta.length().max(1.0);
        let (render_pos, _) = space.map(delta);
        let pull = 1.0 - (2.0 * body.radius_m / dist).min(0.5) as f32;
        let shift = crescent_shift(cam.rot, delta * pull as f64, light.star_pos.delta_m(cam.pos), body.radius_m, light.star_radius_m > 0.0);
        let rgb = s.rgb.map(|x| x * fade);
        let anchor = render_pos * pull + (shift * (render_pos.length() as f64 / dist)).as_vec3();
        push_star(&mut p, &mut d, &mut c, &mut i, anchor.to_array(), rgb, m_app);
    }
    if p.is_empty() {
        push_star(&mut p, &mut d, &mut c, &mut i, [0.0; 3], [0.0; 3], 99.0);
    }
    // Keep the mesh while nothing moved: replacing it makes Bevy re-upload it and recheck every
    // mesh entity. The corners and indices follow from the count, so positions and data decide.
    if same_bits(&p, &last.0) && same_bits(&d, &last.1) {
        return;
    }
    if let Some(mut mesh) = meshes.get_mut(&batch.mesh) {
        *last = (p.clone(), d.clone());
        *mesh = build_sprite_mesh(p, d, c, i);
    }
}

/// Whether two vertex arrays hold the same bits (a -0.0 for 0.0, or a changed NaN, differs).
fn same_bits<const N: usize>(a: &[[f32; N]], b: &[[f32; N]]) -> bool {
    a.len() == b.len() && a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| x.to_bits() == y.to_bits())
}

/// SE's OffsetToCrescent (`star_point.glsl` / `star_sprite.glsl` PLANET): a point-like body's
/// sprite moves towards its sunlit side by phase x radius in the view plane, the phase being
/// 1 - (the angle between the body and its star seen from the camera) / pi. `body` and `star` are
/// relative to the camera (m), `rot` the camera's orientation; the result is a world offset (m).
fn crescent_shift(rot: DQuat, body: DVec3, star: DVec3, radius_m: f64, lit: bool) -> DVec3 {
    let inv = rot.inverse();
    let (v, s) = (inv * body, inv * star);
    if !lit || s.length_squared() == 0.0 || v.length_squared() == 0.0 {
        return DVec3::ZERO;
    }
    let phase = 1.0 - v.angle_between(s) / std::f64::consts::PI;
    let Some(dir) = bevy::math::DVec2::new(s.x - v.x, s.y - v.y).try_normalize() else { return DVec3::ZERO };
    rot * (dir * phase * radius_m).extend(0.0)
}

/// SE's star sprite modulation (`star_sprite.glsl` MODULATE): the glare is drawn over the bodies and
/// skies, scaled by the part of the star's disc no body hides and coloured by the atmospheres the
/// line of sight crosses (a star behind a planet's limb is hidden whole, not cut by the planet).
pub(crate) fn sun_sprite_tint(star: &SystemBody, cam: UPos, occluders: &Query<(&SystemBody, Option<&crate::terrain::Terrain>)>) -> Vec3 {
    star_tint(star, cam, occluders, false)
}

/// The same with `flattened`: each body as the ellipsoid it is drawn as (worked out in its sphere frame), not a
/// sphere of its equatorial radius. Above a flattened giant's pole the point can be under that radius by
/// thousands of km with the star in full view.
pub(crate) fn star_tint(star: &SystemBody, cam: UPos, occluders: &Query<(&SystemBody, Option<&crate::terrain::Terrain>)>, flattened: bool) -> Vec3 {
    disc_tint(star.pos, star.radius_m, cam, occluders, flattened)
}

/// [`star_tint`] of a star's disc at `pos` of `radius_m` that is no body of the system (a star thrown by
/// `throw/stars.rs`).
pub(crate) fn disc_tint(pos: UPos, radius_m: f64, cam: UPos, occluders: &Query<(&SystemBody, Option<&crate::terrain::Terrain>)>, flattened: bool) -> Vec3 {
    disc_tint_except(pos, radius_m, cam, occluders, flattened, None)
}

/// [`disc_tint`] with the body `except` taken for no occluder (a hot body's own light, which sits at its centre:
/// `suns.rs`).
pub(crate) fn disc_tint_except(
    pos: UPos,
    radius_m: f64,
    cam: UPos,
    occluders: &Query<(&SystemBody, Option<&crate::terrain::Terrain>)>,
    flattened: bool,
    except: Option<ObjectRef>,
) -> Vec3 {
    let rel = pos.delta_m(cam);
    let dist = rel.length();
    if dist <= radius_m {
        return Vec3::ONE;
    }
    let star_dir = rel / dist;
    let ang_r = (radius_m / dist).asin().max(1e-9);
    let mut visible = 1.0;
    let mut tr = DVec3::ONE;
    for (b, t) in occluders {
        if b.star || b.gone || b.radius_m <= 0.0 || except == Some(b.obj) {
            continue;
        }
        let (o, dir) = if flattened {
            let sphere = |v: DVec3| b.from_shape(b.orient.inverse() * v);
            (sphere(b.pos.delta_m(cam)), sphere(star_dir).normalize_or(star_dir))
        } else {
            (b.pos.delta_m(cam), star_dir)
        };
        if t.is_some_and(|t| crate::volumetric_clouds::opaque_giant_depth(b, t, cam).is_some()) {
            return Vec3::ZERO;
        }
        let d_o = o.length();
        if d_o <= b.radius_m {
            // Below the body's radius: its horizon plane hides the lower sky.
            if dir.dot(-o / d_o.max(1e-9)) < 0.0 {
                visible = 0.0;
            }
        } else if d_o < dist {
            let sep = (o / d_o).angle_between(dir);
            visible *= 1.0 - crate::terrain::disc_overlap(ang_r, (b.radius_m / d_o).asin(), sep);
        }
        if let Some(a) = t.and_then(|t| t.atmosphere.as_ref()) {
            let km = a.params.radius_ground as f64 / b.radius_m;
            tr *= crate::atmosphere::transmittance_to_space(&a.params, -o * km, dir);
        }
        if visible <= 0.0 {
            return Vec3::ZERO;
        }
    }
    (tr * visible).as_vec3()
}

fn update_star_spheres(
    deck: Res<OpaqueDeck>,
    data: Res<SeData>,
    overrides: Res<crate::throw::BodyOverrides>,
    real: Res<Time<Real>>,
    mut mats: ResMut<Assets<StarSurfaceMaterial>>,
    mut q: Query<(&SystemBody, &mut StarSphere, &MeshMaterial3d<StarSurfaceMaterial>, &mut Visibility)>,
) {
    for (b, mut sphere, mat, mut vis) in &mut q {
        *vis = if deck.0.is_none() && b.px_radius > 0.4 { Visibility::Visible } else { Visibility::Hidden };
        // A star given another light: its surface's temperature written for it at the pace of `throw::RedrawPace` (as
        // its sprite's), at once to the final light when a change ends, and once more when the light ends.
        if overrides.is_empty() && sphere.shown.is_none() {
            continue;
        }
        let want = overrides.get(b.obj).and_then(|o| o.star);
        let shown = sphere.shown;
        if let Some((show, _)) = sphere.pace.next(shown, want, real.elapsed_secs_f64()) {
            if let (ObjectRef::Star(i), Some(mut m)) = (b.obj, mats.get_mut(&mat.0)) {
                let teff = show.map_or(data.catalog.stars[i as usize].teff, |l| l.temperature_k);
                m.u = m.u.with_teff(teff.max(500.0) as f32);
            }
            sphere.shown = show;
        }
    }
}

/// The sky shells: placed with their bodies, lit by the body's lights (the eclipses and the rings'
/// shadow per fragment in `sky.wesl`, SE's sky.glsl), and drawn at least `AtmoMinWidthPix` thick
/// from afar (SE's FUN_14044fe70).
#[allow(clippy::too_many_arguments)]
pub(crate) fn update_sky_shells(
    cam: Res<FlyCamera>,
    deck: Res<OpaqueDeck>,
    bodies: Query<(&SystemBody, &BodyLighting, Option<&crate::terrain::Terrain>, Option<&crate::eclipse::EclipseCasters>)>,
    mut shells: Query<(&SkyOf, &crate::atmosphere::SkyShell, &mut UPosition, &mut UOrientation, &mut MeterScale, &mut Visibility)>,
    emission: Res<crate::terrain::SelfEmission>,
    mut mats: ResMut<Assets<crate::atmosphere::SkyMaterial>>,
    rings: Query<&crate::rings::Rings>,
    ring_mats: Res<Assets<crate::rings::RingMaterial>>,
    switches: Res<crate::switches::RenderSwitches>,
) {
    for (sky, shell, mut pos, mut rot, mut scale, mut vis) in &mut shells {
        let Ok((body, light, terrain, casters)) = bodies.get(sky.body) else { continue };
        pos.0 = body.pos;
        rot.0 = body.orient;
        let inside = deck.0.filter(|(e, _)| *e == sky.body).map(|(_, h)| h);
        let show = body.px_radius > 0.5 && (switches.atmospheres || inside.is_some());
        *vis = if show { Visibility::Visible } else { Visibility::Hidden };
        if !show {
            continue;
        }
        let star_dist = light.star_pos.delta_m(body.pos).length().max(1.0);
        let ang = (light.star_radius_m / star_dist) as f32;
        let eclipse = casters.map_or_else(Default::default, |c| c.lights);
        let cam_rel = cam.pos.delta_m(body.pos) / body.radius_m;
        // The shell paints an analytic sun disc over anything behind it, so mask the part covered by
        // an eclipsing body (the largest one in front of the star, seen from the camera) while the
        // camera (or the ground below it) is in a shadow.
        let p = if cam_rel.length() < 1.0 { cam_rel.normalize_or(DVec3::Y) } else { cam_rel };
        let in_shadow = terrain.is_some_and(|t| t.eclipse.light_at(p, light.sun_dir.as_dvec3()).max_element() < 0.999);
        let main = &eclipse[0];
        let occluder = main
            .casters
            .iter()
            .take(main.info.y as usize)
            .filter(|_| switches.eclipses && in_shadow)
            .map(|o| {
                let v = o.truncate().as_dvec3() - cam_rel;
                let r = (o.w as f64 / v.length()).min(1.0).asin();
                v.normalize_or(DVec3::Y).as_vec3().extend(r as f32)
            })
            .filter(|o| o.truncate().dot(light.sun_dir) > (o.w + ang).cos() && o.truncate().dot(light.sun_dir) > 0.0)
            .max_by(|a, b| a.w.total_cmp(&b.w))
            .unwrap_or(Vec4::ZERO);

        // SE's atmosphere at a distance: the drawn height set to AtmoMinWidthPix (at most 0.05 R), its
        // light scaled to match; the eye's distance for the scattering capped at AtmoDistanceLimit radii.
        let gpu = terrain.and_then(|t| t.atmosphere.as_ref());
        let (mut bright, mut atm, mut top_m) = (1.0f32, None, None);
        if let Some(gpu) = gpu {
            let d = cam.pos.delta_m(body.pos).length().max(body.radius_m * 1.0001);
            let px_per_rad = body.px_radius * (d * d - body.radius_m * body.radius_m).sqrt() / body.radius_m;
            let min_width = (switches.atmo_min_width_px as f64 / px_per_rad.max(1e-9)).tan() * d;
            let height = gpu.top_radius_m(body.radius_m) - body.radius_m;
            let forward = cam.rot * DVec3::NEG_Z;
            let cos_view = forward.dot(cam.pos.delta_m(body.pos) / d);
            let (drawn, b) = crate::atmosphere::widened_height(height, body.radius_m, min_width, cos_view);
            if (drawn - height).abs() > height * 1e-4 {
                let wide = gpu.with_height(body.radius_m, drawn);
                atm = Some(wide.uniform());
                top_m = Some(wide.top_radius_m(body.radius_m));
                bright = b as f32;
            } else {
                atm = Some(gpu.uniform());
                top_m = Some(gpu.top_radius_m(body.radius_m));
            }
        }
        if let Some(top) = top_m {
            let want = DVec3::splat(top) * body.shape;
            if scale.0 != want {
                scale.0 = want;
            }
        }
        let top = top_m.unwrap_or(body.radius_m * 1.02);
        // The rings' shadow on the sky (AtmoRingsShadow).
        let ring = rings.iter().find(|r| r.body == sky.body).and_then(|r| ring_mats.get(&r.material));
        let ring_u = ring
            .filter(|_| switches.sky_rings_shadows)
            .map_or(Vec4::ZERO, |m| m.u.geom.truncate().extend(if m.u.params.z > 0.5 { 1.0 } else { 0.5 }));
        let limit = switches.atmo_distance_limit as f64 * body.radius_m / top;
        crate::atmosphere::sky_shadow_update(
            &mut mats,
            shell,
            (ring_u, ring.map(|m| &m.texture)),
            Vec4::new((body.radius_m / top) as f32, switches.eclipse_intensity(), limit as f32, if switches.atmo_extinction { 1.0 } else { 0.0 }),
            eclipse,
            atm,
        );
        crate::atmosphere::sky_uniform_update(
            &mut mats,
            shell,
            light.sun_dir,
            // SE's scattered light: the star's times `Bright` (in the shader) x hdrAtmoScatterBright.
            light.sun_color * light.sun_intensity * crate::terrain::ATM_SCATTER_SCALE * bright,
            ang,
            occluder,
            light.sun_color * light.sun_intensity * crate::terrain::ATM_SUN_SCALE,
            {
                let (dirs, mut colors) = light.extra_uniforms(false);
                for c in &mut colors {
                    *c *= crate::terrain::ATM_SCATTER_SCALE * bright;
                }
                (dirs, colors)
            },
            if let Some(depth) = inside {
                // The sky also paints a solar disc. There is no direct sight of space
                // below a thick deck, even before its detailed colour map is ready.
                let mu = cam_rel.normalize_or_zero().as_vec3().dot(light.sun_dir);
                let sun = light.sun_color * light.sun_intensity * crate::terrain::ATM_SUN_SCALE;
                crate::volumetric_clouds::giant_background(depth, sun, mu).extend(1.0)
            } else {
                let glow = terrain.map_or(Vec3::ZERO, |t| t.glow_atmo(emission.scale()));
                (glow * crate::terrain::ATM_SCATTER_SCALE * bright).extend(0.0)
            },
        );
    }
}

// ---------------------------------------------------------------------------
// Star surface material: emissive sphere with limb darkening.

use bevy::reflect::TypePath;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;

/// SE's star surface (`tg_sun_glow` in `star_surface.wesl`), from the slots its surface generator
/// fills for stars (`surface_gen::star_surface`, named as tg_common.glh's `sun*` defines).
#[derive(Clone, Copy, Debug, ShaderType)]
pub struct StarSurfaceUniform {
    /// rgb SE's surface brightness at the disc centre's mean temperature, w 1.
    pub color: Vec4,
    /// x Teff (K), y SE's limb darkening amount, z SE's spot temperature (relative to Teff).
    pub temp: Vec4,
    /// xyz SE's Randomize.
    pub randomize: Vec4,
    /// x sunFlowDistFreq, y sunGranMagn, z sunGranFreq, w sunGranOctaves.
    pub gran: Vec4,
    /// x sunGranTempDistort, y sunGranBotTemp, z sunGranTopTemp.
    pub gran2: Vec4,
    /// x sunSpotSqrtDensity, y sunSpotFreq, z sunSpotFilamentFreq.
    pub spots: Vec4,
    /// x sunSpotMaxLat, y sunSpotMinLat.
    pub spots2: Vec4,
}

/// SE's `SurfParams1.y` for stars (the amount of its 0.86x..1.1x temperature limb darkening); the
/// value SE uploads is not decoded, so the full effect is assumed.
const STAR_LIMB_DARKENING: f32 = 1.0;

/// main-def.cfg `hdrStarSurfaceBright` (HDR photo mode, the port's only mode).
pub const HDR_STAR_SURFACE_BRIGHT: f64 = 2000.0;

/// SE's Planck table colour of a blackbody at `t` K: the spectrum from 380 to 780 nm in 5 nm steps
/// through the CIE 1931 matching functions (multi-lobe Gaussian fit) to linear sRGB, scaled so that
/// B(555 nm, 5700 K) = 1.
pub fn planck_table_rgb(t: f64) -> [f64; 3] {
    let lobe = |l: f64, mu: f64, s1: f64, s2: f64| {
        let x = (l - mu) / if l < mu { s1 } else { s2 };
        (-0.5 * x * x).exp()
    };
    let planck = |lm: f64, t: f64| 1.191_042_805_64e-16 / (lm.powi(5) * ((0.014_387_751_9 / (lm * t)).exp() - 1.0));
    let n = 1.0 / planck(555e-9, 5700.0);
    let mut xyz = [0.0; 3];
    for k in 0..81 {
        let l = 380.0 + 5.0 * k as f64;
        let b = planck(l * 1e-9, t) * n;
        xyz[0] += b * (1.056 * lobe(l, 599.8, 37.9, 31.0) + 0.362 * lobe(l, 442.0, 16.0, 26.7) - 0.065 * lobe(l, 501.1, 20.4, 26.2));
        xyz[1] += b * (0.821 * lobe(l, 568.8, 46.9, 40.5) + 0.286 * lobe(l, 530.9, 16.3, 31.1));
        xyz[2] += b * (1.217 * lobe(l, 437.0, 11.8, 36.0) + 0.681 * lobe(l, 459.0, 26.0, 13.8));
    }
    let [x, y, z] = xyz;
    [
        (3.2406 * x - 1.5372 * y - 0.4986 * z).max(0.0),
        (-0.9689 * x + 1.8758 * y + 0.0415 * z).max(0.0),
        (0.0557 * x - 0.2040 * y + 1.0570 * z).max(0.0),
    ]
}

/// SE's star surface brightness in HDR mode (FUN_1404c4090, uploaded as SurfParams4.w by
/// FUN_1404ae4a0, planet.glsl:1310): hdrStarSurfaceBright x 10^((3 - 2s) s^2 (5931.23 / T + 2.37526
/// - 0.852509 ln T)), s = clamp((T - 1200) / 300, 0, 1), T clamped to 808.86..1e5 K; it multiplies the
/// Planck table colour. SE adds an offset lerped from renderer +0x35c0 / +0x35c4, which only its
/// constructor and FUN_140258200 set (to 0).
pub fn star_surface_gain(teff: f64) -> f64 {
    let t = teff.clamp(808.86, 1.0e5);
    let s = ((t - 1200.0) / 300.0).clamp(0.0, 1.0);
    HDR_STAR_SURFACE_BRIGHT * 10f64.powf((3.0 - 2.0 * s) * s * s * (5931.23 / t + 2.375_26 - 0.852_509 * t.ln()))
}

impl StarSurfaceUniform {
    pub fn new(teff: f32, g: &se_core::surface_gen::SurfaceGen) -> Self {
        use se_core::surface_gen as sg;
        let v = |i: usize| g.v(i);
        Self {
            color: Vec4::ZERO,
            temp: Vec4::ZERO,
            randomize: Vec4::new(v(0), v(1), v(2), 0.0),
            gran: Vec4::new(v(sg::COLOR_DIST_FREQ), v(sg::HILLS_MAGN), v(sg::HILLS_FREQ), v(sg::CRACKS_OCTAVES).clamp(0.0, 15.0)),
            gran2: Vec4::new(v(sg::CANYONS_MAGN), v(sg::TROPIC_LATITUDE), v(sg::ICECAP_LATITUDE), 0.0),
            // The shader's mareSqrtDensity is the square root of the slot, as for maria.
            spots: Vec4::new(v(sg::MARE_DENSITY).max(0.0).sqrt(), v(sg::MARE_FREQ), v(sg::MONTES_FREQ), 0.0),
            spots2: Vec4::new(v(sg::CLIMATE_POLE), v(sg::CLIMATE_TROPIC), 0.0, 0.0),
        }
        .with_teff(teff)
    }

    /// The same surface at temperature `teff`: its brightness and spots' temperature follow it.
    pub fn with_teff(self, teff: f32) -> Self {
        // GlowMapSun's spotTemp: sunGranBotTemp x clamp(1.27944 x 0.999889^Teff, 0.1, 0.95), so
        // umbrae are darker on hotter stars.
        let spot = self.gran2.y * (1.27944 * 0.999889f32.powf(teff)).clamp(0.1, 0.95);
        // SE's brightness at the disc centre's mean temperature (`star_surface.wesl` tc); the shader
        // carries it to each pixel's temperature.
        let (bot, top) = (self.gran2.y as f64, self.gran2.z as f64);
        let tc = teff as f64 * 1.1 * (bot + (top - bot) * 0.3);
        let rgb = planck_table_rgb(tc).map(|c| (c * star_surface_gain(teff as f64)) as f32);
        Self { color: Vec4::new(rgb[0], rgb[1], rgb[2], 1.0), temp: Vec4::new(teff, STAR_LIMB_DARKENING, spot, 0.0), ..self }
    }
}

#[cfg(test)]
mod star_surface_tests {
    use super::*;

    fn luma(t: f64, teff: f64) -> f64 {
        let c = planck_table_rgb(t);
        (0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]) * star_surface_gain(teff)
    }

    #[test]
    fn star_discs_follow_ses_brightness_chain() {
        // The Sun: about 7.1 at the disc centre (1.1 Teff), 2.3 at the limb (0.86 Teff).
        assert!((luma(5778.0 * 1.1, 5778.0) - 7.11).abs() < 0.05, "{}", luma(5778.0 * 1.1, 5778.0));
        assert!((luma(5778.0 * 0.86, 5778.0) - 2.3).abs() < 0.1);
        assert!((luma(3000.0 * 1.1, 3000.0) - 5.54).abs() < 0.05);
        assert!((luma(30000.0 * 1.1, 30000.0) - 2.10).abs() < 0.05);
        // The table is 1 at 555 nm and 5700 K, so a solar blackbody is near white.
        let c = planck_table_rgb(5778.0 * 1.1);
        assert!(c[0] / c[2] > 0.95 && c[0] / c[2] < 1.15);
    }
}

/// SE's 64^3 noise texture (`Noise3DSampler`), read with `textureLoad` by the star surfaces (`throw/stars.rs` makes one
/// for its pool).
pub(crate) fn star_noise_image() -> Image {
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
    let n = se_core::tg::NOISE3D_SIZE as u32;
    Image::new(
        Extent3d { width: n, height: n, depth_or_array_layers: n },
        TextureDimension::D3,
        se_core::tg::noise3d(),
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    )
}

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct StarSurfaceMaterial {
    #[uniform(0)]
    pub u: StarSurfaceUniform,
    #[texture(1, dimension = "3d")]
    pub noise: Handle<Image>,
}

impl Material for StarSurfaceMaterial {
    fn vertex_shader() -> ShaderRef {
        "shaders/star_surface.wesl".into()
    }
    fn fragment_shader() -> ShaderRef {
        "shaders/star_surface.wesl".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With the identity frame and the catalog's flattening `to_drawn` / `from_drawn` are today's `p * shape * scale`
    /// and `p / shape / scale`, bit for bit.
    #[test]
    fn an_identity_shape_frame_draws_the_catalog_shape_bit_for_bit() {
        let shape = DVec3::new(1.0, 1.0 - 1.0 / 298.257, 1.0);
        let mut b = SystemBody::new(ObjectRef::Body(3), 6.378e6, false, UPos::ZERO, DQuat::from_rotation_x(0.4), shape);
        b.radius_m = 1.1 * b.catalog_radius_m;
        for p in [DVec3::new(6.1e6, -1.3e6, 2.2e5), DVec3::new(-3.0, 7.0, 1.0e-3), DVec3::Y * 6.356e6] {
            assert_eq!(b.to_drawn(p).to_array().map(f64::to_bits), (p * shape * b.scale()).to_array().map(f64::to_bits));
            assert_eq!(b.from_drawn(p).to_array().map(f64::to_bits), (p / shape / b.scale()).to_array().map(f64::to_bits));
        }
    }

    /// A stretched, turned ellipsoid: `to_drawn` and `from_drawn` undo each other, and the principal axes (the frame's
    /// x, y, z in the body frame) come out at their semi-axes' lengths, along themselves.
    #[test]
    fn a_turned_ellipsoid_maps_its_axes_to_their_lengths() {
        let mut b = SystemBody::new(ObjectRef::Body(3), 6.0e6, false, UPos::ZERO, DQuat::IDENTITY, DVec3::ONE);
        b.radius_m = 0.8 * b.catalog_radius_m;
        b.shape = DVec3::new(1.45, 0.62, 0.95);
        b.shape_frame = DQuat::from_euler(bevy::math::EulerRot::YXZ, 0.7, -0.3, 1.1);
        for (k, axis) in [DVec3::X, DVec3::Y, DVec3::Z].into_iter().enumerate() {
            let e = b.shape_frame * axis;
            let d = b.to_drawn(e * b.catalog_radius_m);
            let want = b.shape[k] * b.radius_m;
            assert!((d.length() - want).abs() < 1e-6, "axis {k}: {} against {want}", d.length());
            assert!(d.normalize().dot(e) > 1.0 - 1e-12, "axis {k} turned away");
        }
        for p in [DVec3::new(6.1e6, -1.3e6, 2.2e5), DVec3::new(-2.0e6, 4.0e6, -5.5e6)] {
            assert!((b.from_drawn(b.to_drawn(p)) - p).length() < 1e-6 * p.length());
            assert!((b.to_drawn(b.from_drawn(p)) - p).length() < 1e-6 * p.length());
        }
    }

    /// `nearest_catalog_star` as it was: both passes over the whole catalog.
    fn nearest_full(cat: &se_core::catalog::Catalog, eph: &Ephemeris, jd: f64, cam_pc: DVec3) -> Option<(u32, f64)> {
        let drawn = |i: usize| {
            let s = &cat.stars[i];
            s.has_position && !s.barycenter && !s.hidden()
        };
        let d0 = (0..cat.stars.len())
            .filter(|&i| drawn(i))
            .map(|i| cat.stars[i].pos_pc.distance_squared(cam_pc))
            .fold(f64::INFINITY, f64::min)
            .sqrt();
        if !d0.is_finite() {
            return None;
        }
        let reach2 = (d0 + SYSTEM_REACH_PC).powi(2);
        (0..cat.stars.len())
            .filter(|&i| drawn(i) && cat.stars[i].pos_pc.distance_squared(cam_pc) < reach2)
            .map(|i| (i as u32, star_distance_pc(cat, eph, i as u32, jd, cam_pc)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// The kept near set finds the same star as scanning the whole catalog, frame after frame along
    /// a path through a star cloud (hidden stars, barycentres with spread-out components, twins at
    /// one place), with stars added and removed on the way, and out of the cloud.
    #[test]
    fn near_set_finds_the_same_nearest_star_as_a_full_scan() {
        let mut seed = 12345u64;
        let mut rnd = move || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let info = |name: String| crate::procstars::ProcStarInfo { name, class: "G2V".into(), abs_mag: 4.8, teff: 5800.0, age_feh: Some((4.0, 0.0)), se: None };
        let mut cat = se_core::catalog::Catalog::new();
        for i in 0..3000 {
            let pos = DVec3::new(rnd(), rnd(), rnd()) * 100.0;
            let mut rec = procedural_star_record(&info(format!("S{i}")), pos);
            if i % 13 == 0 {
                rec.block = se_core::sc::parse("Hidden true");
            }
            rec.barycenter = i % 29 == 0;
            cat.add_star_record(rec.clone());
            if i % 97 == 0 {
                // A twin at the same place: the first index wins.
                rec.names = vec![format!("S{i} twin")];
                cat.add_star_record(rec);
            }
        }
        // Components 0.3 pc from their barycentres (as far as an orbit takes them, at 2 AU per day).
        let mut sc = String::new();
        for i in (0..3000).step_by(29) {
            for (c, w) in [("A", 0.0), ("B", 180.0)] {
                sc += &format!("Star \"S{i} {c}\" {{ ParentBody \"S{i}\" Class \"K0V\" MassSol 0.8 Orbit {{ SemiMajorAxis 62000 Period 5 ArgOfPericenter {w} }} }}\n");
            }
        }
        cat.load_sc(&sc, "test.sc");
        cat.finalize();
        let jd = se_core::time::J2000;
        let mut near = NearSet::default();
        let (mut hits, mut frames, mut added) = (0, 0, 0);
        let dir = DVec3::new(1.0, 0.3, 0.2).normalize();
        for step in 0..900 {
            // Through the cloud, then out of it (the nearest star beyond the set's reach).
            let t = if step < 600 { step as f64 * 0.25 } else { 150.0 + (step - 600) as f64 * 2.0 };
            let cam = DVec3::splat(5.0) + dir * t;
            if step % 37 == 5 {
                let rec = procedural_star_record(&info(format!("N{added}")), cam + dir * 1.5);
                cat.add_star_record(rec);
                added += 1;
            }
            if step % 53 == 7 {
                let name = format!("S{}", (step * 7) % 3000);
                cat.load_sc(&format!("RemoveStar \"{name}\"\n"), "test.sc");
            }
            let eph = Ephemeris::new(&cat);
            let key = (0, cat.revision());
            let before = (near.key, near.centre);
            let got = nearest_catalog_star(&cat, &eph, jd + step as f64 * 0.01, cam, key, &mut near);
            assert_eq!(got, nearest_full(&cat, &eph, jd + step as f64 * 0.01, cam), "step {step}");
            hits += (before == (Some(key), near.centre)) as u32;
            frames += 1;
        }
        // Most frames used the kept set.
        assert!(hits > frames / 2, "{hits} of {frames}");
    }

    #[test]
    fn rapid_flight_does_not_latch_after_arrival_or_a_camera_cut() {
        let mut flight = InterstellarFlight::default();
        assert!(!flight.step(DVec3::ZERO));
        assert!(!flight.step(DVec3::X * 7.0));
        assert!(!flight.step(DVec3::X * 7.0));
        assert!(!flight.step(DVec3::X * 7.1));
        assert!(flight.step(DVec3::X * 7.2));
        assert!(!flight.step(DVec3::X * 7.20001));
    }

    #[test]
    fn least_recently_entered_systems_go_first() {
        let entered: std::collections::VecDeque<u32> = [7, 3, 9, 4].into();
        assert_eq!(systems_to_unload(&entered, 5, 3, &[1, 7]), vec![3, 9]);
        assert!(systems_to_unload(&entered, 3, 3, &[]).is_empty());
    }

    #[test]
    fn cluster_members_keep_their_age() {
        let info = |age_feh| crate::procstars::ProcStarInfo { name: "RSC 8514-12-3-4-5".into(), class: "K0V".into(), abs_mag: 6.0, teff: 5200.0, age_feh, se: None };
        let rec = procedural_star_record(&info(Some((0.12, -0.3))), DVec3::new(100.0, 0.0, 0.0));
        let (params, _) = proc_system_input(&rec);
        assert!((params.age_gyr - 0.12).abs() < 1e-6 && (params.feh + 0.3).abs() < 1e-6, "{} {}", params.age_gyr, params.feh);
        // A field star draws its own.
        let (field, _) = proc_system_input(&procedural_star_record(&info(None), DVec3::new(100.0, 0.0, 0.0)));
        assert!(field.age_gyr > 0.0 && (field.age_gyr - 0.12).abs() > 1e-3);
    }

    #[test]
    fn unloaded_multiple_systems_generate_the_same_again() {
        let mut multiples = 0;
        for i in 0..200 {
            let info = crate::procstars::ProcStarInfo { name: format!("RS 0-1-2-{i}"), class: "G2V".into(), abs_mag: 4.8, teff: 5772.0, age_feh: None, se: None };
            let rec = procedural_star_record(&info, DVec3::new(100.0 + i as f64, 20.0, -30.0));
            // The system as first made, from a star not yet loaded.
            let mut fresh = se_core::catalog::Catalog::default();
            let i0 = promote_star(&mut fresh, rec.clone());
            if !fresh.stars[i0 as usize].barycenter {
                continue;
            }
            multiples += 1;
            let first = generate(&fresh, i0, true)().0.sc;
            let mut cat = se_core::catalog::Catalog::default();
            let idx = materialize_star(&mut cat, rec.clone());
            assert!(cat.stars[idx as usize].mass_kg > rec.mass_kg);
            assert_eq!(proc_system_input(&cat.stars[idx as usize]).0.mass_sol, proc_system_input(&rec).0.mass_sol);
            // Freed beyond CacheSizeSolarSystems and entered again: the same system.
            cat.unload_generated(&info.name);
            assert!(needs_system(&cat, idx));
            assert_eq!(generate(&cat, idx, true)().0.sc, first, "{}", info.name);
            if multiples == 3 {
                break;
            }
        }
        assert!(multiples > 0);
    }

    #[test]
    fn crescent_shift_follows_the_phase() {
        let r = 1000.0;
        // Camera looking down -Z at a body 1e9 m ahead.
        let body = DVec3::new(0.0, 0.0, -1e9);
        // Star behind the camera: full phase, no shift.
        assert!(crescent_shift(DQuat::IDENTITY, body, DVec3::new(0.0, 0.0, 1e12), r, true).length() < 1e-6);
        // Star beside the body on screen (90 degrees away): half a radius towards it.
        let s = crescent_shift(DQuat::IDENTITY, body, DVec3::new(1e12, 0.0, 0.0), r, true);
        assert!((s - DVec3::new(0.5 * r, 0.0, 0.0)).length() < 1e-3, "{s:?}");
        // The shift turns with the camera, and is none without a star.
        let q = DQuat::from_rotation_y(0.3);
        let t = crescent_shift(q, q * body, q * DVec3::new(1e12, 0.0, 0.0), r, true);
        assert!((t - q * s).length() < 1e-3, "{t:?}");
        assert_eq!(crescent_shift(DQuat::IDENTITY, body, DVec3::new(1e12, 0.0, 0.0), r, false), DVec3::ZERO);
    }

    #[test]
    fn city_daylight_ignores_reflections_but_keeps_a_second_sun() {
        let fade = LightingFade::default().fluxes();
        // Same apparent brightness, both below the rings' threshold. Only one is a star.
        let moon = Lit { flux: 1e-7, dir: Vec3::X, color: Vec3::ONE, star: false, capped: false };
        let sun = Lit { star: true, dir: Vec3::Z, ..moon };
        let mut light = BodyLighting { n_extra: 2, ..default() };
        light.extra[0] = ExtraLight::from_source(&moon, 0.25, fade);
        light.extra[1] = ExtraLight::from_source(&sun, 0.25, fade);
        let (dirs, colors) = light.ground_lights();
        assert_eq!(dirs, [Vec3::X.extend(1.0), Vec3::Z.extend(1.0), Vec4::ZERO]);
        assert_eq!(colors[0], Vec3::splat(0.25).extend(0.0));
        assert_eq!(colors[1], Vec4::splat(0.25));
        assert_eq!(light.extra_uniforms(true).1, [Vec4::ZERO; 3]);
        // A light falling out of range must not leave daylight in an unused slot.
        light.n_extra = 1;
        assert_eq!(light.ground_lights().1[1], Vec4::ZERO);
    }

    #[test]
    fn planet_light_fades_by_magnitude() {
        let f = LightingFade::from_main_def("Lighting\n{\n\tPlanetLightingFadeBeginMagn -7\n\tPlanetLightingFadeEndMagn -5\n\tRingsLightingFadeEndMagn -10\n}\n");
        assert_eq!(f, LightingFade::default());
        // The Sun at 1 AU is -26.74; -7 is 1.27e-8 of that (some 9000 AU away).
        assert!((LightingFade::flux(-7.0) / 1.271e-8 - 1.0).abs() < 0.01);
        let f = f.fluxes();
        // The brightest star lights a planet fully wherever it is brighter than -7.
        for flux in [1000.0, 1.0, 1e-3, 2e-8] {
            assert_eq!(f.planet_intensity(flux), 1.0, "{flux}");
        }
        assert_eq!(f.planet_intensity(1e-9), 0.0);
        assert_eq!(f.planet_intensity(0.0), 0.0);
        let mid: Vec<f32> = [3e-9, 6e-9, 1e-8].iter().map(|&x| f.planet_intensity(x)).collect();
        assert!(mid[0] > 0.0 && mid[0] < mid[1] && mid[1] < mid[2] && mid[2] < 1.0, "{mid:?}");
        // Rings lose the star from -10 (2e-7).
        assert!(f.rings_lit(1e-6) && !f.rings_lit(1e-7));
    }

    #[test]
    fn sprite_batch_keeps_only_bit_equal_arrays() {
        let a = [[1.0f32, 0.0, f32::NAN], [2.0, 3.0, 4.0]];
        assert!(same_bits(&a, &a));
        assert!(!same_bits(&a, &a[..1]));
        assert!(!same_bits(&a, &[[1.0, -0.0, f32::NAN], [2.0, 3.0, 4.0]]));
        assert!(!same_bits(&a, &[[1.0, 0.0, f32::from_bits(f32::NAN.to_bits() ^ 1)], [2.0, 3.0, 4.0]]));
        assert!(!same_bits::<3>(&[], &a) && same_bits::<4>(&[], &[]));
    }

    #[test]
    fn frame_fade_fluxes_match_the_fade() {
        // The once-a-frame fluxes give the same bits as the per-body fade, at and past its ends.
        let odd = LightingFade { planet_begin_mag: -3.0, planet_end_mag: 2.5, rings_end_mag: 0.0, ..default() };
        for f in [LightingFade::default(), odd] {
            let ff = f.fluxes();
            let edges = [LightingFade::flux(f.planet_begin_mag), LightingFade::flux(f.planet_end_mag), LightingFade::flux(f.rings_end_mag)];
            let sweep = (-300..300).map(|k| 10f64.powf(k as f64 * 0.05));
            let special = [0.0, -1.0, f64::NAN, f64::INFINITY, f64::MIN_POSITIVE];
            for x in sweep.chain(special).chain(edges.iter().flat_map(|&e| [e, e.next_up(), e.next_down()])) {
                let one = f.planet_intensities(&[(x, true)]).first().copied().unwrap_or(0.0);
                assert_eq!(ff.planet_intensity(x).to_bits(), one.to_bits(), "{x}");
                assert_eq!(ff.rings_lit(x), x >= LightingFade::flux(f.rings_end_mag), "{x}");
            }
        }
    }

    #[test]
    fn several_stars_are_normalised_to_the_brightest() {
        let f = LightingFade::default();
        // A companion a quarter as bright shows at 0.25^0.35; a star past the fade end, and every
        // one after it, is dropped.
        let k = f.planet_intensities(&[(4.0, true), (1.0, true), (1e-9, true), (1e-10, true)]);
        assert_eq!(k.len(), 2);
        assert_eq!(k[0], 1.0);
        assert!((k[1] - 0.25f32.powf(0.35)).abs() < 1e-6, "{k:?}");
        // Under a faint brightest star the normalisation is to the fade start, as for one star.
        let faint = 2.0 * LightingFade::flux(-7.0);
        assert_eq!(f.planet_intensities(&[(faint, true), (faint, true)]), vec![1.0, 1.0]);
        // Planet shine never sets the scale: 1e-4 of the Sun's light shows at 1e-4^0.35.
        let k = f.planet_intensities(&[(1.0, true), (1e-4, false)]);
        assert!((k[1] - 1e-4f32.powf(0.35)).abs() < 1e-6, "{k:?}");
        // Alone it is scaled to the fade start, as SE does (the port always has a star first).
        assert!((f.planet_intensities(&[(1e-4, false)])[0] - (1e-4 / LightingFade::flux(-7.0)).powf(0.35) as f32).abs() < 1e-3);
        assert!(f.planet_intensities(&[]).is_empty());
    }

    #[test]
    fn illumination_colour() {
        assert!((auto_illum_saturation(2000.0) - 0.874).abs() < 0.01);
        assert_eq!(auto_illum_saturation(6000.0), 0.0);
        assert!((auto_illum_saturation(6700.0) - 0.2427).abs() < 0.01 && (auto_illum_saturation(6701.0) - 0.25).abs() < 0.01);
        assert!((auto_illum_saturation(10000.0) - 0.447).abs() < 0.01);
        assert_eq!(auto_illum_saturation(30000.0), 0.75);
        let mut s = StarSettings::default();
        assert!(illum_color(Vec3::ONE, 3000.0, &s).abs_diff_eq(Vec3::ONE, 1e-6));
        // A red dwarf's light keeps its hue at a lower saturation; without auto, SunIllumSaturation.
        let red = Vec3::new(1.0, 0.5, 0.3);
        let c = illum_color(red, 3000.0, &s);
        assert!(c.x > c.y && c.y > c.z && c.x < 1.0 && c.z > 0.3, "{c}");
        s.illum_saturation_auto = false;
        s.illum_saturation = 1.0;
        assert!(illum_color(red, 3000.0, &s).abs_diff_eq(red, 1e-6));
    }
}
