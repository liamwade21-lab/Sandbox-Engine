//! Aiming and the click (the spec's "Aiming", "The path preview", "The click"). While the panel is open in free flight
//! and the cursor is not over the interface, [`track_aim`] finds what the cursor is on every frame (`aim.rs`), works out
//! where a throw at it would start and its path (`launch::plan`, `preview.rs`) into [`ThrowUi::hover`], and draws the
//! crosshair (red when the throw would be refused) and the path's line on the overlay's layer, with a ring where it lands
//! and its arrival time, or its closest approach and "misses". A short click on a hovered body is handed over by the
//! overlay (`overlay.rs` `pick_on_click`, its 4 px rule) and thrown by [`take_click`], through the function the dev
//! command uses (`launch::throw_from_camera`); the click also selects the target. With the panel closed nothing here
//! runs past one test.

use bevy::ecs::system::SystemParam;
use bevy::math::DVec3;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::{EguiContexts, egui};
use se_core::catalog::Catalog;

use super::aim::{self, Picked, Point, Solid};
use super::bridge::{ThrownBody, ThrownBodies};
use super::launch::{self, Launch, Spot};
use super::panel::{Hover, ThrowUi, capitalised, duration, over_interface};
use super::preview::{self, End};
use super::worlds::Kind;
use super::{BodyOverrides, tune};
use crate::camera::{FlyCamera, MainCamera};
use crate::data::SeData;
use crate::hud::HudState;
use crate::mods::ModControl;
use crate::overlay::{ScreenMarkers, View, clip_runs, overlay_layer, view_fov_deg};
use crate::sandbox::{Mode, Sandbox};
use crate::system::SystemBody;

/// What decides whether the panel is shown and the cursor aims.
#[derive(SystemParam)]
pub(super) struct Gate<'w> {
    hud: Res<'w, HudState>,
    sandbox: Res<'w, Sandbox>,
    control: Res<'w, ModControl>,
    photo: Res<'w, crate::exposure::PhotoMode>,
}

impl Gate<'_> {
    /// Open, in free flight, with the interface shown (not hidden, not hidden by a mod or the main menu) and not in photo
    /// mode (B: Manual or Auto exposure).
    fn active(&self) -> bool {
        self.hud.show_throw
            && !self.hud.hidden
            && self.sandbox.mode == Mode::Fly
            && !self.control.panels_hidden()
            && !self.control.tunnel
            && self.photo.0 == 0
    }
}

/// What the cursor can be on: the system's bodies, their markers, the thrown bodies.
#[derive(SystemParam)]
pub(super) struct Scene<'w, 's> {
    bodies: Query<'w, 's, &'static SystemBody>,
    markers: Res<'w, ScreenMarkers>,
    thrown: Res<'w, ThrownBodies>,
    data: Res<'w, SeData>,
    overrides: Res<'w, BodyOverrides>,
}

/// What a candidate under the cursor stands for.
#[derive(Clone, Copy)]
enum What<'a> {
    Body(&'a SystemBody),
    Thrown(&'a ThrownBody),
}

/// Every frame while the panel is shown: the hover and the throw at it, the crosshair and the path's line.
pub(super) fn track_aim(
    mut contexts: EguiContexts,
    mut state: ResMut<ThrowUi>,
    gate: Gate,
    cam: Res<FlyCamera>,
    cams: Query<&Camera, With<MainCamera>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    scene: Scene,
) -> Result {
    if !gate.active() {
        state.rest();
        return Ok(());
    }
    state.active = true;
    state.hover = None;
    let (Ok(camera), Ok(window)) = (cams.single(), windows.single()) else { return Ok(()) };
    let Some(vp) = camera.logical_viewport_size() else { return Ok(()) };
    let ctx = contexts.ctx_mut()?;
    let Some(cursor) = state.cursor(window.cursor_position()) else { return Ok(()) };
    let over_ui = match state.aim_at {
        // A test's point: over a window or panel of the interface (not the overlay's background layer).
        Some(p) => over_interface(ctx, p),
        None => crate::hud::pointer_over_ui(ctx),
    };
    if over_ui {
        return Ok(());
    }
    let view = View::of(&cam, vp, view_fov_deg(&cam, Some(camera)));
    let at = egui::pos2(cursor.x, cursor.y);
    let rock_kg = state.rock_mass_kg();
    state.hover = hover(&view, view.ray(at), at, &cam, &scene, state.launch, rock_kg);
    ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
    let painter = ctx.layer_painter(overlay_layer());
    let refused = state.hover.as_ref().is_some_and(|h| h.plan.is_err());
    draw_crosshair(&painter, at, if refused { RED } else { WHITE });
    if let Some(h) = &state.hover {
        draw_path(&painter, &view, h, h.centre.delta_m(cam.pos), state.launch.diam_km * 500.0);
    }
    Ok(())
}

/// What the cursor's ray `dir` (through the window point `at`) is on, and a throw of `l` (of `rock_kg`) at it.
fn hover(view: &View, dir: DVec3, at: egui::Pos2, cam: &FlyCamera, scene: &Scene, l: Launch, rock_kg: f64) -> Option<Hover> {
    let mut solids: Vec<(Solid, What)> = Vec::new();
    let mut points: Vec<(Point, What)> = Vec::new();
    let px_of = |centre: DVec3, radius: f64| view.focal * radius / centre.length().max(1.0);
    let point_at = |centre: DVec3| view.project(view.local(centre)).map(|s| Point { centre, px: s.distance(at) });
    for b in scene.bodies.iter().filter(|b| b.radius_m > 0.0 && !b.gone) {
        let centre = b.pos.delta_m(cam.pos);
        if b.px_radius >= tune::SOLID_MIN_PX {
            solids.push((Solid { centre, orient: b.orient, semi: b.shape * b.radius_m, gone: false }, What::Body(b)));
        }
    }
    // Small bodies by their markers, as the overlay picks them (only what it shows is aimed at).
    for m in &scene.markers.items {
        if let Some(b) = scene.bodies.iter().find(|b| b.obj == m.obj && b.radius_m > 0.0 && !b.gone && b.px_radius < tune::SOLID_MIN_PX) {
            points.push((Point { centre: b.pos.delta_m(cam.pos), px: m.screen.distance(Vec2::new(at.x, at.y)) }, What::Body(b)));
        }
    }
    for t in scene.thrown.0.iter().filter(|t| t.kind == Kind::Thrown) {
        let centre = t.pos.delta_m(cam.pos);
        if px_of(centre, t.radius_m) >= tune::SOLID_MIN_PX {
            solids.push((Solid { centre, orient: t.orient, semi: DVec3::splat(t.radius_m), gone: false }, What::Thrown(t)));
        } else if let Some(p) = point_at(centre) {
            points.push((p, What::Thrown(t)));
        }
    }
    let ss: Vec<Solid> = solids.iter().map(|s| s.0).collect();
    let ps: Vec<Point> = points.iter().map(|p| p.0).collect();
    let (what, spot, lat_lon) = match aim::pick(dir, &ss, &ps)? {
        Picked::Solid { index, spot, .. } => {
            let (s, what) = solids[index];
            let ll = aim::lat_lon(spot, s.semi);
            match what {
                What::Body(_) => (what, Spot::LatLon(ll.0, ll.1), Some(ll)),
                What::Thrown(t) => (what, Spot::Place(t.pos), None),
            }
        }
        Picked::Point { index, .. } => match points[index].1 {
            w @ What::Body(_) => (w, Spot::Centre, None),
            w @ What::Thrown(t) => (w, Spot::Place(t.pos), None),
        },
        Picked::Beside { index, point, .. } => (solids[index].1, Spot::Place(cam.pos.offset_m(point)), None),
    };
    let cat = &scene.data.catalog;
    let (obj, name, centre, orient, semi, mass, star) = match what {
        What::Body(b) => {
            let mass = crate::ship::body_mass_now(&scene.data, &scene.overrides, b);
            (b.obj, cat.display_name(b.obj).to_string(), b.pos, b.orient, b.shape * b.radius_m, mass, b.star)
        }
        What::Thrown(t) => (t.collision, thrown_name(cat, t), t.pos, t.orient, DVec3::splat(t.radius_m), t.mass_kg, false),
    };
    let camera = cam.pos.delta_m(centre);
    let aimed = match spot {
        Spot::LatLon(lat, lon) => orient * (super::frames::surface_dir(lat, lon) * semi),
        Spot::Centre => DVec3::ZERO,
        Spot::Place(p) => p.delta_m(centre),
    };
    let radius = l.diam_km * 500.0;
    let plan = launch::plan(camera, aimed, radius, l.speed_kms * 1000.0, semi.max_element());
    // Two bodies falling together move relative to each other as one body round a fixed one of both masses.
    let target = preview::Target { orient, semi, mu: se_core::units::G * (mass + rock_kg) };
    let path = plan.as_ref().ok().and_then(|(start, v)| preview::path(*start, *v, radius, &target));
    Some(Hover { obj, name, spot, lat_lon, centre, orient, semi, distance_m: camera.length(), star, plan, path })
}

/// A thrown body's name in the panel.
fn thrown_name(cat: &Catalog, t: &ThrownBody) -> String {
    format!("a thrown body at {}", cat.display_name(t.collision))
}

const WHITE: egui::Color32 = egui::Color32::from_rgb(235, 235, 235);
const RED: egui::Color32 = egui::Color32::from_rgb(255, 70, 50);
const PATH: egui::Color32 = egui::Color32::from_rgb(255, 200, 80);
const MISS: egui::Color32 = egui::Color32::from_rgb(140, 190, 255);

/// The crosshair at the cursor: four ticks round a gap, outlined dark to show on a bright planet.
fn draw_crosshair(painter: &egui::Painter, at: egui::Pos2, color: egui::Color32) {
    for (width, c) in [(4.0, egui::Color32::from_black_alpha(160)), (2.0, color)] {
        for d in [egui::vec2(1.0, 0.0), egui::vec2(-1.0, 0.0), egui::vec2(0.0, 1.0), egui::vec2(0.0, -1.0)] {
            painter.line_segment([at + d * 4.0, at + d * 13.0], egui::Stroke::new(width, c));
        }
    }
}

/// The preview's line from the start to the contact (a ring at the spot under it and the arrival time beside it), or
/// past the target with its closest approach marked and "misses". `base` is the target's centre from the camera.
fn draw_path(painter: &egui::Painter, view: &View, h: &Hover, base: DVec3, radius_m: f64) {
    let Some(path) = &h.path else { return };
    let color = if matches!(path.end, End::Lands { .. }) { PATH } else { MISS };
    let pts: Vec<(DVec3, f32)> = path.points.iter().map(|(p, _)| (view.local(base + *p), 1.0)).collect();
    for run in clip_runs(&pts) {
        let screen: Vec<egui::Pos2> = run.iter().map(|(v, _)| view.screen(*v)).collect();
        painter.add(egui::Shape::line(screen, egui::Stroke::new(2.0, color)));
    }
    let font = egui::FontId::proportional(13.0);
    match path.end {
        End::Lands { surface, time_s, .. } => {
            let Some(s) = view.project(view.local(base + surface)) else { return };
            let px = (view.focal * radius_m / (base + surface).length().max(1.0)) as f32;
            let r = px.max(6.0);
            painter.circle_stroke(s, r, egui::Stroke::new(2.0, color));
            painter.text(s + egui::vec2(r + 6.0, 0.0), egui::Align2::LEFT_CENTER, duration(time_s), font, color);
        }
        End::Misses { closest, .. } => {
            let Some(s) = view.project(view.local(base + closest)) else { return };
            let stroke = egui::Stroke::new(2.0, color);
            painter.line_segment([s + egui::vec2(-5.0, -5.0), s + egui::vec2(5.0, 5.0)], stroke);
            painter.line_segment([s + egui::vec2(-5.0, 5.0), s + egui::vec2(5.0, -5.0)], stroke);
            painter.text(s + egui::vec2(10.0, 0.0), egui::Align2::LEFT_CENTER, "misses", font, color);
        }
    }
}

/// A short click the overlay handed over: thrown at the hovered body (next, in the world's commands).
pub(super) fn take_click(mut state: ResMut<ThrowUi>, mut commands: Commands) {
    if state.clicked.is_none() {
        return;
    }
    state.clicked = None;
    let Some(h) = state.hover.clone() else { return };
    let l = state.launch;
    commands.queue(move |world: &mut World| click_throw(world, &h, &l));
}

/// The click: the target is selected and a throw made at the hovered spot (`launch::throw_from_camera`); a refusal is
/// shown in the panel for [`tune::MESSAGE_SECS`].
fn click_throw(world: &mut World, h: &Hover, l: &Launch) {
    world.resource_mut::<FlyCamera>().selected = Some(h.obj);
    info!("throw: click on {} ({:?})", h.name, h.spot);
    let result = launch::target_body(world, h.obj).and_then(|(body, lighting)| launch::throw_from_camera(world, l, &body, lighting.as_ref(), h.spot));
    let until = world.resource::<Time<Real>>().elapsed_secs_f64() + tune::MESSAGE_SECS;
    world.resource_mut::<ThrowUi>().message = result.err().map(|e| (capitalised(&e), until));
}
