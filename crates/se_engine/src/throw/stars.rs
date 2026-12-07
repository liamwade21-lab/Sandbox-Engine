//! Thrown stars, white dwarfs and neutron stars (and what a star thrown at left: a white dwarf or a neutron star) drawn
//! as SE draws a star of the system (port guide §9.2 row 9; the spec's Look table: "SE's own star sphere and sprite"):
//! its emissive sphere (`system.rs` `StarSurfaceMaterial`, the surface SE's generator gives a star, at the body's
//! temperature) and its glare sprite (`stars.rs` `SunSpriteMaterial` with `system.rs` `star_sprite_mesh`: the colour of
//! its temperature, the magnitude of its luminosity), fed from [`ThrownStars`] and their [`ThrownBodies`] entries
//! (place, radius, turn, temperature, light). Black holes are `draw.rs`'s.
//!
//! A pool of [`tune::STAR_POOL`] slots, each a sphere and a sprite entity with their own material and sprite mesh, is
//! made on the first frame with a star to draw and kept (never freed, never grown): the GPU objects made by thrown stars
//! never grow. A slot takes a star by its collision and id; a ninth star is not drawn (one log line). Per frame only
//! components are written (the sphere's `Transform` and visibility; the sprite's `Transform`, whose translation is the
//! star's place from the camera in parsecs: `anchor.w = 2` of `stars.wesl`). A material or sprite mesh is written only
//! when a slot takes another star, when its light differs visibly from what it shows (`throw::star_redraw`, paced by
//! [`RedrawPace`] while it keeps changing), when the part of its disc no body hides changes, or when the star settings
//! change. With no star to draw nothing runs past one test.
//!
//! Its light on everything else is `lights.rs`'s (a loose light, a sun like any other); nothing here touches SE's
//! lighting.

use bevy::camera::visibility::NoFrustumCulling;
use bevy::prelude::*;
use se_core::catalog::{ObjectRef, StarRecord};
use se_core::star::{SpectralClass, StarKind as SeStarKind};
use se_core::units::{METERS_PER_PC, SOLAR_LUMINOSITY_W};
use se_core::usim::{BodyId, StarKind};

use super::bridge::{ThrownBodies, ThrownBody, ThrownStars};
use super::fragments::inverse_screen_height;
use super::{StarLight, star_redraw, tune};
use crate::camera::{FlyCamera, MainCamera};
use crate::stars::{StarSettings, SunSpriteMaterial, star_render_color, uniforms_for};
use crate::system::{StarSurfaceMaterial, StarSurfaceUniform, SystemBody, disc_tint, star_noise_image, star_sprite_mesh};
use crate::universe::ScaledSpace;

/// SE's star sphere is shown from this radius on screen (px; `system.rs` `update_star_spheres`).
const SPHERE_MIN_PX: f64 = 0.4;
/// The sprite's tint is written again when a channel moves by more than this (ours: a star passing behind a limb
/// changes it every frame; under this the glare's change is not seen).
const TINT_STEP: f32 = 0.01;

/// One slot of the pool: SE's star sphere and its sprite, made once.
struct Slot {
    sphere: Entity,
    surface: Handle<StarSurfaceMaterial>,
    sprite: Entity,
    sprite_mesh: Handle<Mesh>,
    sprite_material: Handle<SunSpriteMaterial>,
    /// The body it shows (its collision's target and its id) and the light it shows.
    shows: Option<((ObjectRef, BodyId), StarLight)>,
    /// How often its light is redrawn while it changes.
    pace: RedrawPace,
    /// The sprite's tint as last written.
    tint: Vec3,
}

/// How a star's sprite and sphere follow a light that keeps changing (the final review, part 2: the Sun's sprite was
/// redrawn 146 times in two seconds): while the light is still changing frame after frame, redrawn when it differs
/// visibly from what it shows (`throw::star_redraw`) and at most every [`tune::STAR_REDRAW_S`] of real time; once the
/// change ends (the light the same two frames running), at once to exactly the light it settled on (the catalog's when
/// the override is gone), so the last redraw shows the final values. `system.rs` (a catalog star's sprite and sphere) and
/// `stars.rs` (a thrown star's) both go through it.
#[derive(Clone, Copy, Debug, Default)]
pub struct RedrawPace {
    /// The light wanted last frame: a change is going on while it moves.
    last_want: Option<StarLight>,
    /// The real time of the last redraw (s), and whether it was made during a change that is still going on.
    redrawn_s: f64,
    changing: bool,
}

impl RedrawPace {
    /// This frame's redraw of a star showing `shown` that should show `want` (`None`: the catalog's own light), the real
    /// clock at `now_s`: the light to show (`None`: the catalog's), and whether it is the first redraw of a visible change
    /// (the one to log: a change is logged once, not once a redraw); `None` when nothing is redrawn this frame.
    pub fn next(&mut self, shown: Option<StarLight>, want: Option<StarLight>, now_s: f64) -> Option<(Option<StarLight>, bool)> {
        let moving = want != self.last_want;
        self.last_want = want;
        // While it changes, only a visible difference; once it has settled, the light it settled on exactly.
        let visible = star_redraw(shown, want);
        let due = if moving { visible } else { (shown != want).then_some(want) };
        let Some(show) = due else {
            self.changing &= moving;
            return None;
        };
        if moving && self.changing && now_s - self.redrawn_s < tune::STAR_REDRAW_S {
            return None;
        }
        // (Only a visible one: settling on a light too close to tell is no change to log.)
        let first = !self.changing && visible.is_some();
        (self.changing, self.redrawn_s) = (moving, now_s);
        Some((show, first))
    }
}

/// The pool (empty until the first star is drawn).
#[derive(Resource, Default)]
pub(super) struct StarPool {
    slots: Vec<Slot>,
    /// The over-the-pool line was logged (until the stars fit again).
    warned: bool,
}

impl StarPool {
    fn showing(&self) -> bool {
        self.slots.iter().any(|s| s.shows.is_some())
    }
}

/// A star-like body this pass draws: its key, kind, light and its `ThrownBodies` entry.
struct Drawn<'a> {
    key: (ObjectRef, BodyId),
    kind: StarKind,
    light: StarLight,
    body: &'a ThrownBody,
}

/// The light a star shows as SE draws it: never quite 0 (a neutron star starts at 0 W: US's `CreateNeutronStar` leaves
/// its luminosity unset until its first evolution frame), and SE's sphere's 500 K floor is the sphere's own.
fn shown_light(luminosity_w: f64, temperature_k: f32) -> StarLight {
    StarLight { luminosity_w: luminosity_w.max(f64::MIN_POSITIVE), temperature_k: temperature_k as f64 }
}

/// SE's spectral class for a thrown body of `kind` at `teff` (ours: SE's surface generator wants one; the letter by the
/// Harvard temperature bounds, a main-sequence star; a white dwarf `DA`, a neutron star `Q`).
fn spectral_class(kind: StarKind, teff: f64) -> SpectralClass {
    let raw = match kind {
        StarKind::WhiteDwarf => "DA".to_string(),
        StarKind::NeutronStar => "Q".to_string(),
        _ => {
            let bounds = [(30_000.0, 'O'), (10_000.0, 'B'), (7_500.0, 'A'), (6_000.0, 'F'), (5_200.0, 'G'), (3_700.0, 'K')];
            format!("{}5V", bounds.iter().find(|b| teff >= b.0).map_or('M', |b| b.1))
        }
    };
    SpectralClass::parse(&raw)
}

/// SE's star surface for a thrown body (its surface generator's star branch, as `system.rs` makes a catalog star's),
/// seeded by its id.
fn surface_of(b: &ThrownBody, kind: StarKind) -> StarSurfaceUniform {
    star_surface(format!("thrown {} {}", b.id.index, b.id.version), kind, b.temperature_k as f64, b.radius_m, b.mass_kg)
}

/// SE's star surface of a star of this name (its seed), kind, temperature, radius (m) and mass (kg).
fn star_surface(name: String, kind: StarKind, teff: f64, radius_m: f64, mass_kg: f64) -> StarSurfaceUniform {
    let record = StarRecord {
        names: vec![name],
        barycenter: false,
        parent: None,
        pos_pc: bevy::math::DVec3::ZERO,
        has_position: true,
        class: spectral_class(kind, teff),
        abs_mag: 0.0,
        teff,
        radius_km: radius_m / 1000.0,
        mass_kg,
        orbit: None,
        rotation: Default::default(),
        source: "thrown".into(),
        block: Default::default(),
    };
    let surf = se_core::surface_gen::generate(&se_core::surface_gen::star_input(&record), &se_core::surface_gen::given_from(None, None));
    StarSurfaceUniform::new(teff.max(500.0) as f32, &surf)
}

/// SE's colour kind for a thrown body's sprite.
fn se_kind(kind: StarKind) -> SeStarKind {
    match kind {
        StarKind::WhiteDwarf => SeStarKind::WhiteDwarf,
        StarKind::NeutronStar => SeStarKind::NeutronStar,
        StarKind::BlackHole => SeStarKind::BlackHole,
        StarKind::Star => SeStarKind::Normal,
    }
}

/// The sprite's material values: SE's for the settings, drawn at infinity in the direction of its `Transform`'s
/// translation (`anchor.w = 2`), tinted by the part of its disc no body hides.
fn sprite_uniforms(settings: &StarSettings, tint: Vec3) -> crate::stars::StarParams {
    let mut u = uniforms_for(Vec3::ZERO, settings);
    u.anchor = Vec4::new(0.0, 0.0, 0.0, 2.0);
    u.tint = tint.extend(1.0);
    u
}

/// Makes the pool's entities and assets (once).
fn make_pool(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
    surfaces: &mut Assets<StarSurfaceMaterial>,
    sprites: &mut Assets<SunSpriteMaterial>,
    settings: &StarSettings,
) -> Vec<Slot> {
    // SE's star sphere mesh (`system.rs` `load_system`'s) and noise texture.
    let sphere = meshes.add(Sphere::new(1.0).mesh().uv(256, 128));
    let noise = images.add(star_noise_image());
    // (A slot's surface is its star's from when it takes one; until then a Sun's, never shown.)
    let resting = star_surface("thrown".into(), StarKind::Star, 5772.0, 6.957e8, 1.989e30);
    (0..tune::STAR_POOL)
        .map(|_| {
            let surface = surfaces.add(StarSurfaceMaterial { u: resting, noise: noise.clone() });
            let sprite_mesh = meshes.add(star_sprite_mesh([0.0; 3], 99.0));
            let sprite_material = sprites.add(SunSpriteMaterial { uniforms: sprite_uniforms(settings, Vec3::ONE) });
            let sphere = commands.spawn((Mesh3d(sphere.clone()), MeshMaterial3d(surface.clone()), Transform::IDENTITY, Visibility::Hidden)).id();
            let sprite = commands
                .spawn((Mesh3d(sprite_mesh.clone()), MeshMaterial3d(sprite_material.clone()), Transform::IDENTITY, Visibility::Hidden, NoFrustumCulling))
                .id();
            Slot { sphere, surface, sprite, sprite_mesh, sprite_material, shows: None, pace: RedrawPace::default(), tint: Vec3::ONE }
        })
        .collect()
}

/// Draws this frame's thrown stars with the pool: each slot follows its star; slots whose star is gone are hidden.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_stars(
    mut commands: Commands,
    (bodies, stars): (Res<ThrownBodies>, Res<ThrownStars>),
    mut pool: ResMut<StarPool>,
    (cam, space, settings, real): (Res<FlyCamera>, Res<ScaledSpace>, Res<StarSettings>, Res<Time<Real>>),
    (windows, projections): (Query<&Window>, Query<&Projection, With<MainCamera>>),
    occluders: Query<(&SystemBody, Option<&crate::terrain::Terrain>)>,
    (mut meshes, mut images): (ResMut<Assets<Mesh>>, ResMut<Assets<Image>>),
    (mut surfaces, mut sprites): (ResMut<Assets<StarSurfaceMaterial>>, ResMut<Assets<SunSpriteMaterial>>),
    mut placed: Query<(&mut Transform, &mut Visibility)>,
) {
    let drawn: Vec<Drawn> = stars
        .0
        .iter()
        .filter(|s| s.kind != StarKind::BlackHole)
        .map(|s| {
            let body = &bodies.0[s.index];
            Drawn { key: (body.collision, body.id), kind: s.kind, light: shown_light(s.luminosity_w, body.temperature_k), body }
        })
        .collect();
    if drawn.is_empty() && !pool.showing() {
        return;
    }
    let pool = &mut *pool;
    if pool.slots.is_empty() {
        pool.slots = make_pool(&mut commands, &mut meshes, &mut images, &mut surfaces, &mut sprites, &settings);
        // (Spawned by the commands at the end of this system: placed from the next frame.)
        return;
    }
    // Slots whose star is no longer drawn are freed and hidden.
    for slot in pool.slots.iter_mut().filter(|s| s.shows.is_some_and(|(k, _)| !drawn.iter().any(|d| d.key == k))) {
        slot.shows = None;
        for e in [slot.sphere, slot.sprite] {
            if let Ok((_, mut v)) = placed.get_mut(e) {
                *v = Visibility::Hidden;
            }
        }
    }
    let over = drawn.len() > pool.slots.len();
    if over && !pool.warned {
        warn!("throw: {} thrown stars to draw, more than the pool's {}: the first {} are drawn", drawn.len(), pool.slots.len(), pool.slots.len());
    }
    pool.warned = over;
    let view = View {
        cam: &cam,
        space: &space,
        inverse_height: inverse_screen_height(&windows, &projections),
        settings: &settings,
        settings_changed: settings.is_changed(),
        now_s: real.elapsed_secs_f64(),
    };
    for d in &drawn {
        let slot = match pool.slots.iter().position(|s| s.shows.is_some_and(|(k, _)| k == d.key)) {
            Some(i) => &mut pool.slots[i],
            None => {
                let Some(i) = pool.slots.iter().position(|s| s.shows.is_none()) else { continue };
                // A new star in this slot: its own surface, and a light that differs from any shown.
                let slot = &mut pool.slots[i];
                if let Some(mut m) = surfaces.get_mut(&slot.surface) {
                    m.u = surface_of(d.body, d.kind);
                }
                slot.shows = Some((d.key, StarLight { luminosity_w: 0.0, temperature_k: 0.0 }));
                slot.pace = RedrawPace::default();
                slot
            }
        };
        follow(slot, d, &view, &occluders, &mut placed, &mut meshes, &mut surfaces, &mut sprites);
    }
}

/// The frame's view of the stars: the camera, the scaled space, US's `HFoV / Screen.height` and SE's star settings.
struct View<'a> {
    cam: &'a FlyCamera,
    space: &'a ScaledSpace,
    inverse_height: f64,
    settings: &'a StarSettings,
    settings_changed: bool,
    /// The real clock (s), which paces the redraws of a changing light.
    now_s: f64,
}

/// One frame of a slot showing `d`: its sphere placed and sized as SE places a star's (camera-relative, in the scaled
/// space), shown from [`SPHERE_MIN_PX`]; its sprite in the star's direction; its surface's temperature and its sprite's
/// colour and magnitude written when the light differs visibly from what it shows, its tint when it changes.
#[allow(clippy::too_many_arguments)]
fn follow(
    slot: &mut Slot,
    d: &Drawn,
    view: &View,
    occluders: &Query<(&SystemBody, Option<&crate::terrain::Terrain>)>,
    placed: &mut Query<(&mut Transform, &mut Visibility)>,
    meshes: &mut Assets<Mesh>,
    surfaces: &mut Assets<StarSurfaceMaterial>,
    sprites: &mut Assets<SunSpriteMaterial>,
) {
    let (b, cam) = (d.body, view.cam);
    let delta = b.pos.delta_m(cam.pos);
    let (translation, k) = view.space.map(delta);
    if let Ok((mut t, mut v)) = placed.get_mut(slot.sphere) {
        *t = Transform { translation, rotation: b.orient.as_quat(), scale: Vec3::splat((b.radius_m * k) as f32) };
        let px = b.radius_m / (view.inverse_height * delta.length().max(1.0));
        *v = if px > SPHERE_MIN_PX { Visibility::Visible } else { Visibility::Hidden };
    }
    let Some((key, shown)) = slot.shows else { return };
    if let Some(show) = slot.pace.next(Some(shown), Some(d.light), view.now_s).and_then(|(show, _)| show) {
        if let Some(mut m) = surfaces.get_mut(&slot.surface) {
            m.u = m.u.with_teff((show.temperature_k.max(500.0)) as f32);
        }
        let mag = se_core::star::abs_mag_from_lum(show.luminosity_w / SOLAR_LUMINOSITY_W) as f32;
        if let Some(mut m) = meshes.get_mut(&slot.sprite_mesh) {
            *m = star_sprite_mesh(star_render_color(se_kind(d.kind), show.temperature_k), mag);
        }
        slot.shows = Some((key, show));
    }
    let tint = disc_tint(b.pos, b.radius_m, cam.pos, occluders, false);
    let retint = (tint - slot.tint).abs().max_element() > TINT_STEP || (tint.max_element() == 0.0) != (slot.tint.max_element() == 0.0);
    if retint || view.settings_changed {
        if let Some(mut m) = sprites.get_mut(&slot.sprite_material) {
            m.uniforms = sprite_uniforms(view.settings, tint);
        }
        slot.tint = tint;
    }
    if let Ok((mut t, mut v)) = placed.get_mut(slot.sprite) {
        t.translation = (delta / METERS_PER_PC).as_vec3();
        *v = if slot.tint.max_element() > 0.0 { Visibility::Visible } else { Visibility::Hidden };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SE's class for a thrown body: the letter by temperature, a white dwarf and a neutron star by kind.
    #[test]
    fn a_thrown_bodys_class() {
        let letter = |t: f64| spectral_class(StarKind::Star, t).letter;
        assert_eq!([3000.0, 4500.0, 5772.0, 6500.0, 9000.0, 20_000.0, 40_000.0].map(letter), ['M', 'K', 'G', 'F', 'A', 'B', 'O']);
        assert_eq!(spectral_class(StarKind::WhiteDwarf, 25_000.0).kind, SeStarKind::WhiteDwarf);
        assert_eq!(spectral_class(StarKind::NeutronStar, 1.0e6).kind, SeStarKind::NeutronStar);
        assert!(shown_light(0.0, 1.0e6).luminosity_w > 0.0);
    }

    /// A light that changes every frame is redrawn at most every `tune::STAR_REDRAW_S` and named once; when the change
    /// ends it is redrawn at once to the light it settled on; a new change is named again; the override's end too.
    #[test]
    fn a_changing_light_is_redrawn_at_a_pace_and_named_once() {
        let l = |lum: f64| Some(StarLight { luminosity_w: lum, temperature_k: 5000.0 });
        let (mut pace, mut shown, dt) = (RedrawPace::default(), None, 1.0 / 60.0);
        let (mut redraws, mut named) = (Vec::new(), 0);
        // Two seconds of a light 5 % brighter each frame (the review's Sun: 146 redraws in 2 s).
        for f in 0..120 {
            let want = l(1.0e26 * 1.05f64.powi(f));
            if let Some((show, first)) = pace.next(shown, want, f as f64 * dt) {
                (shown, named) = (show, named + usize::from(first));
                redraws.push(f);
            }
        }
        assert_eq!(named, 1, "{redraws:?}");
        assert!(redraws.windows(2).all(|w| (w[1] - w[0]) as f64 * dt >= tune::STAR_REDRAW_S - 1e-9), "{redraws:?}");
        assert!(redraws.len() <= 9, "{redraws:?}");
        // The change ends (the same light two frames running): redrawn at once to it, and not named again.
        let last = l(1.0e26 * 1.05f64.powi(120));
        assert!(pace.next(shown, last, 2.0).is_none_or(|(_, first)| !first));
        let (show, first) = pace.next(shown, last, 2.0 + dt).expect("the settled light at once");
        assert!(show == last && !first);
        shown = show;
        assert!(pace.next(shown, last, 2.0 + 2.0 * dt).is_none());
        // A change too small to see while it goes on still ends showing its final values exactly (and is not named).
        let near = l(1.0e26 * 1.05f64.powi(120) * 1.005);
        assert_eq!(pace.next(shown, near, 2.05), None);
        assert_eq!(pace.next(shown, near, 2.06), Some((near, false)));
        shown = near;
        // A new jump is a new change: redrawn and named at once; the override's end likewise.
        assert_eq!(pace.next(shown, l(5.0e26), 2.1), Some((l(5.0e26), true)));
        assert_eq!(pace.next(l(5.0e26), l(5.0e26), 2.11), None);
        assert_eq!(pace.next(l(5.0e26), None, 2.12), Some((None, true)));
    }

    /// The sprite is drawn at infinity in the direction of its translation, with SE's settings and the tint.
    #[test]
    fn the_sprite_is_drawn_by_its_translation() {
        let u = sprite_uniforms(&StarSettings::default(), Vec3::new(0.5, 0.4, 0.3));
        assert_eq!(u.anchor, Vec4::new(0.0, 0.0, 0.0, 2.0));
        assert_eq!(u.tint, Vec4::new(0.5, 0.4, 0.3, 1.0));
        assert_eq!(u.cam_pos, Vec4::ZERO);
    }
}
