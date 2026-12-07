//! Aiming and the click (the spec's "Aiming", "The path preview", "The click"). While the panel is open in free flight
//! and the cursor is not over the interface, [`track_aim`] finds what the cursor is on every frame (`aim.rs`: a drawn
//! body the ray hits, else the one it passes beside, else a marker the player can see), works out where a throw at it
//! would start (`launch::plan`, `launch::clear_of`) and what can be said of it (`preview::outlook`: its path, or at a
//! moving body no landing claim) into [`ThrowUi::hover`], and draws the crosshair (red when the throw would be refused)
//! and the path's line on the overlay's layer, with a ring where it lands and its arrival time, or its closest approach
//! and "misses", or a plain aim line at a moving body. A short click on a hovered body is handed over by the overlay
//! (`overlay.rs` `pick_on_click`, its 4 px rule) and [`take_click`] throws exactly the plan the panel showed
//! (`launch::throw_planned`, the dev command's own refusals and messages), or nothing when it showed a refusal; a throw
//! selects its target. With the panel closed nothing here runs past one test.

use std::collections::HashMap;

use bevy::ecs::system::SystemParam;
use bevy::math::DVec3;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::{EguiContexts, egui};
use se_core::catalog::{Catalog, ObjectRef};
use se_core::ephemeris::Ephemeris;

use super::aim::{self, Picked, Point, Solid};
use super::bridge::{ThrownBody, ThrownBodies};
use super::launch::{self, Launch, Planned, Refusal, Spot};
use super::panel::{Hover, ThrowUi, capitalised, duration, over_interface};
use super::preview::{self, End, Outlook};
use super::worlds::{Kind, ThrowWorlds};
use super::{BodyOverrides, frames, tune};
use crate::camera::{FlyCamera, MainCamera};
use crate::data::SeData;
use crate::hud::HudState;
use crate::mods::ModControl;
use crate::overlay::{MARKERS_DRAWN, OverlaySettings, ScreenMarkers, View, clip_runs, overlay_layer, view_fov_deg};
use crate::sandbox::{Mode, Sandbox};
use crate::system::SystemBody;
use crate::universe::SimTime;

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

/// What the cursor can be on: the system's bodies, the markers the player sees, the thrown bodies and their collisions.
#[derive(SystemParam)]
pub(super) struct Scene<'w, 's> {
    bodies: Query<'w, 's, &'static SystemBody>,
    markers: Res<'w, ScreenMarkers>,
    overlay: Res<'w, OverlaySettings>,
    thrown: Res<'w, ThrownBodies>,
    worlds: Res<'w, ThrowWorlds>,
    data: Res<'w, SeData>,
    overrides: Res<'w, BodyOverrides>,
    sim: Res<'w, SimTime>,
    /// The markers the player sees this frame, by body (kept to reuse its room).
    seen: Local<'s, HashMap<ObjectRef, Vec2>>,
    /// The last outlook and what it was worked out from: reused while that stays the same.
    last: Local<'s, Option<(OutlookKey, Option<Outlook>)>>,
}

/// What `preview::outlook` is worked out from. Its path is about a thousand Kepler steps (0.2 ms a frame, measured), so
/// the last one is reused while these stay the same: to a millimetre, a micrometre a second, and a ten-thousandth of a
/// radian of the target's turn (a hundredth of a degree of the arrival spot, recomputed every frame or so only while
/// time runs fast).
#[derive(Clone, Copy, Debug)]
struct OutlookKey {
    start: DVec3,
    velocity: DVec3,
    radius_m: f64,
    target: preview::Target,
    motion: DVec3,
    spin: Option<DVec3>,
    camera: DVec3,
}

impl OutlookKey {
    fn same(&self, o: &OutlookKey) -> bool {
        let near = |a: DVec3, b: DVec3, tol: f64| (a - b).length() < tol;
        near(self.start, o.start, 1e-3)
            && near(self.camera, o.camera, 1e-3)
            && near(self.velocity, o.velocity, 1e-6)
            && near(self.motion, o.motion, 1e-6)
            && self.radius_m == o.radius_m
            && self.target.semi == o.target.semi
            && self.target.mu == o.target.mu
            && self.spin == o.spin
            && frames::turn_angle(self.target.orient, o.target.orient) < 1e-4
    }

    fn outlook(&self) -> Option<Outlook> {
        preview::outlook(self.start, self.velocity, self.radius_m, &self.target, self.motion, self.spin, self.camera)
    }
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
    mut scene: Scene,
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
    state.hover = hover(&view, view.ray(at), at, &cam, &mut scene, &mut state);
    ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
    let painter = ctx.layer_painter(overlay_layer());
    let refused = state.hover.as_ref().is_some_and(|h| h.plan.is_err());
    draw_crosshair(&painter, at, if refused { RED } else { WHITE });
    if let Some(h) = &state.hover {
        draw_outlook(&painter, &view, h, h.centre.delta_m(cam.pos), h.radius_m);
    }
    Ok(())
}

/// What the cursor's ray `dir` (through the window point `at`) is on, and a throw of the panel's choice at it: the body
/// as its throw would make it (`ThrowUi::made_size`, from the stream of the collision it would join).
fn hover(view: &View, dir: DVec3, at: egui::Pos2, cam: &FlyCamera, scene: &mut Scene, state: &mut ThrowUi) -> Option<Hover> {
    let l = state.launch;
    let mut solids: Vec<(Solid, What)> = Vec::new();
    let mut points: Vec<(Point, What)> = Vec::new();
    let px_of = |centre: DVec3, radius: f64| view.focal * radius / centre.length().max(1.0);
    let point_at = |centre: DVec3| view.project(view.local(centre)).map(|s| Point { centre, px: s.distance(at) });
    // Small bodies by their markers: only those the player sees (the filters that draw them are on) within reach of the
    // cursor, looked up once.
    let (selected, cursor) = (cam.selected, Vec2::new(at.x, at.y));
    scene.seen.clear();
    let seen_markers = scene.markers.items.iter().take(MARKERS_DRAWN).filter(|m| m.screen.distance(cursor) < tune::MARKER_PICK_PX);
    scene.seen.extend(seen_markers.filter(|m| m.seen(&scene.overlay, selected == Some(m.obj))).map(|m| (m.obj, m.screen)));
    let any_seen = !scene.seen.is_empty();
    for b in scene.bodies.iter().filter(|b| b.radius_m > 0.0 && !b.gone) {
        // A thrown planet (`thrown_planets.rs`) is offered once, as its rock (a throw at it joins its collision): as
        // this body while it draws it, else as the rock it still is (below).
        let what = if !b.runtime {
            What::Body(b)
        } else if let Some(t) = scene.thrown.0.iter().find(|t| t.planet == Some(b.obj) && t.as_body) {
            What::Thrown(t)
        } else {
            continue;
        };
        if b.px_radius >= tune::SOLID_MIN_PX {
            let centre = b.pos.delta_m(cam.pos);
            solids.push((Solid { centre, orient: b.orient, semi: b.shape * b.radius_m, gone: false }, what));
        } else if let Some(screen) = any_seen.then(|| scene.seen.get(&b.obj)).flatten() {
            points.push((Point { centre: b.pos.delta_m(cam.pos), px: screen.distance(cursor) }, what));
        }
    }
    for t in scene.thrown.0.iter().filter(|t| t.kind == Kind::Thrown && !t.as_body) {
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
    let (obj, name, centre, orient, semi, mass) = match what {
        What::Body(b) => {
            let mass = crate::ship::body_mass_now(&scene.data, &scene.overrides, b);
            (b.obj, cat.display_name(b.obj).to_string(), b.pos, b.orient, b.shape * b.radius_m, mass)
        }
        What::Thrown(t) => (t.collision, thrown_name(cat, t), t.pos, t.orient, DVec3::splat(t.radius_m), t.mass_kg),
    };
    let camera = cam.pos.delta_m(centre);
    let aimed = match spot {
        Spot::LatLon(lat, lon) => orient * (frames::surface_dir(lat, lon) * semi),
        Spot::Centre => DVec3::ZERO,
        Spot::Place(p) => p.delta_m(centre),
    };
    // A thrown body's place from its collision's main body, its velocity relative to it; a catalog body's spin (the
    // collision keeps a target on its catalog turn).
    let (main_offset, motion, spin) = match what {
        What::Body(b) => {
            let eph = Ephemeris::new(cat);
            (DVec3::ZERO, DVec3::ZERO, Some(frames::body_spin(|jd| eph.orientation(b.obj, jd), scene.sim.jd)))
        }
        What::Thrown(t) => (t.pos.delta_m(t.centre), scene.worlds.relative_velocity(t.collision, t.id).unwrap_or(DVec3::ZERO), None),
    };
    let made = state.made_size(launch::thread_for(&scene.worlds, &scene.data, obj));
    let (radius, thrown_kg) = made.as_ref().map_or((0.0, 0.0), |m| *m);
    let plan = match made {
        Ok(_) => plan_hover(camera, aimed, radius, l.speed_kms * 1000.0, semi.max_element(), main_offset, &scene.worlds.others_round(obj)),
        Err(e) => Err(Refusal::Unmade(e)),
    };
    // Two bodies falling together move relative to each other as one body round a fixed one of both masses.
    let target = preview::Target { orient, semi, mu: se_core::units::G * (mass + thrown_kg) };
    let outlook = plan.as_ref().ok().and_then(|p| {
        let key = OutlookKey { start: p.start, velocity: p.velocity, radius_m: radius, target, motion, spin, camera };
        match &*scene.last {
            Some((k, o)) if k.same(&key) => o.clone(),
            _ => {
                let o = key.outlook();
                *scene.last = Some((key, o.clone()));
                o
            }
        }
    });
    let collision = cat.display_name(obj).to_string();
    Some(Hover { obj, name, collision, spot, lat_lon, centre, orient, semi, distance_m: camera.length(), main_offset, radius_m: radius, plan, outlook })
}

/// The throw the hover shows (from the centre of what is aimed at, `main_offset` from its collision's main body) of a
/// body of `radius_m`: `launch::plan` and, from the main body, `launch::clear_of` against the collision's other bodies
/// (`others`, from the main body: a thrown body aimed at passes, the plan having found its start clear of it).
fn plan_hover(
    camera: DVec3,
    aimed: DVec3,
    radius_m: f64,
    speed_ms: f64,
    body_radius_m: f64,
    main_offset: DVec3,
    others: &[(DVec3, f64)],
) -> Result<Planned, Refusal> {
    let p = launch::plan(camera, aimed, radius_m, speed_ms, body_radius_m)?;
    launch::clear_of(&p.from_centre(main_offset), radius_m, others)?;
    Ok(p)
}

/// A thrown body's name in the panel: a thrown planet's own ("Rock 1, thrown at Earth").
fn thrown_name(cat: &Catalog, t: &ThrownBody) -> String {
    match t.planet {
        Some(p) => format!("{}, thrown at {}", cat.display_name(p), cat.display_name(t.collision)),
        None => format!("a thrown body at {}", cat.display_name(t.collision)),
    }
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
/// past the target with its closest approach marked and "misses"; at a moving body a plain straight aim line. `base` is
/// the target's centre from the camera.
fn draw_outlook(painter: &egui::Painter, view: &View, h: &Hover, base: DVec3, radius_m: f64) {
    let path = match &h.outlook {
        Some(Outlook::Path { path, .. }) => path,
        Some(Outlook::Moving { line, .. }) => return draw_line(painter, view, base, line, MISS),
        None => return,
    };
    let color = if matches!(path.end, End::Lands { .. }) { PATH } else { MISS };
    let points: Vec<DVec3> = path.points.iter().map(|(p, _)| *p).collect();
    draw_line(painter, view, base, &points, color);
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

/// A line through `points` (from the target's centre, `base` from the camera), clipped to the view.
fn draw_line(painter: &egui::Painter, view: &View, base: DVec3, points: &[DVec3], color: egui::Color32) {
    let pts: Vec<(DVec3, f32)> = points.iter().map(|p| (view.local(base + *p), 1.0)).collect();
    for run in clip_runs(&pts) {
        let screen: Vec<egui::Pos2> = run.iter().map(|(v, _)| view.screen(*v)).collect();
        painter.add(egui::Shape::line(screen, egui::Stroke::new(2.0, color)));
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

/// What a click on the hover throws: the plan the panel shows, from the collision's main body, or the refusal it shows
/// (nothing is thrown then).
fn clicked_plan(h: &Hover) -> Result<Planned, &Refusal> {
    h.plan.as_ref().map(|p| p.from_centre(h.main_offset))
}

/// The click: exactly the throw the panel shows (`launch::throw_planned`, which checks it once more against the
/// collision as it is now), or, when it shows a refusal, that refusal with its log line and nothing thrown. A refusal is
/// shown in the panel for [`tune::MESSAGE_SECS`]; a throw selects its target.
fn click_throw(world: &mut World, h: &Hover, l: &Launch) {
    info!("throw: click on {} ({:?})", h.name, h.spot);
    let result = match clicked_plan(h) {
        Err(r) => {
            let e = r.words(l.pick.name(), &h.name, &h.collision);
            warn!("throw: refused: {e}");
            Err(e)
        }
        Ok(p) => launch::target_body(world, h.obj)
            .inspect_err(|e| warn!("throw: refused: {e}"))
            .and_then(|(body, lighting)| launch::throw_planned(world, l, &body, lighting.as_ref(), &p)),
    };
    if result.is_ok() {
        world.resource_mut::<FlyCamera>().selected = Some(h.obj);
    }
    let until = world.resource::<Time<Real>>().elapsed_secs_f64() + tune::MESSAGE_SECS;
    world.resource_mut::<ThrowUi>().message = result.err().map(|e| (capitalised(&e), until));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::{Marker, MarkerKind};
    use bevy::math::DQuat;
    use se_core::upos::UPos;

    fn hover(plan: Result<Planned, Refusal>, main_offset: DVec3) -> Hover {
        Hover {
            obj: ObjectRef::Body(3),
            name: "Earth".to_string(),
            collision: "Earth".to_string(),
            spot: Spot::Centre,
            lat_lon: None,
            centre: UPos::ZERO,
            orient: DQuat::IDENTITY,
            semi: DVec3::splat(6.371e6),
            distance_m: 6.0e7,
            main_offset,
            radius_m: 1.5e4,
            plan,
            outlook: None,
        }
    }

    /// The reviewer's ten quick clicks while the hover read "refused": a click throws only the plan the panel shows,
    /// moved to the collision's main body, and nothing when the panel shows a refusal.
    #[test]
    fn a_click_throws_only_what_the_panel_shows() {
        let p = Planned { camera: DVec3::new(0.0, 0.0, 6.0e7), start: DVec3::new(0.0, 0.0, 6.0e7 - 1.5e4), velocity: DVec3::new(0.0, 0.0, -1.0e4) };
        let offset = DVec3::new(2.0e6, 0.0, 0.0);
        assert_eq!(clicked_plan(&hover(Ok(p), DVec3::ZERO)), Ok(p));
        assert_eq!(clicked_plan(&hover(Ok(p), offset)), Ok(p.from_centre(offset)));
        let crowded = Refusal::Crowded { back_km: 15.0 };
        assert_eq!(clicked_plan(&hover(Err(crowded.clone()), DVec3::ZERO)), Err(&crowded));
        let unmade = Refusal::Unmade("a white dwarf is 0.2 to 1.35 solar masses, not 2".to_string());
        assert_eq!(clicked_plan(&hover(Err(unmade.clone()), DVec3::ZERO)), Err(&unmade));
    }

    /// The reviewer's click beside Earth with the markers hidden that went to an asteroid 1.35 AU away: a hidden marker
    /// is never one the cursor can aim at, and aiming beside a drawn body comes before any marker.
    #[test]
    fn hidden_markers_are_never_aimed_at() {
        let asteroid = Marker { obj: ObjectRef::Body(7), screen: Vec2::new(965.0, 452.0), label: String::new(), priority: 0.0, kind: MarkerKind::Asteroid, small: true };
        let mut s = OverlaySettings::default();
        (s.markers, s.labels_mode) = (false, 0);
        assert!(!asteroid.seen(&s, false), "markers and labels off");
        s.markers = true;
        assert!(asteroid.seen(&s, false), "markers on");
        (s.markers, s.labels_mode) = (false, 1);
        assert!(!asteroid.seen(&s, false), "a tiny asteroid's label waits for the detail mode");
        assert!(asteroid.seen(&s, true), "unless it is the selection");
        // Earth 60,000 km ahead; the ray 1.5 of its radii off its centre, the asteroid's marker 3 px from the cursor.
        let earth = Solid { centre: DVec3::new(0.0, 0.0, -6.0e7), orient: DQuat::IDENTITY, semi: DVec3::splat(6.371e6), gone: false };
        let marker = Point { centre: DVec3::new(0.0, 0.0, -2.0e11), px: 3.0 };
        let beside = DVec3::new(1.5 * 6.371e6, 0.0, -6.0e7).normalize();
        assert!(matches!(aim::pick(beside, &[earth], &[marker]), Some(Picked::Beside { index: 0, .. })));
        // Past the beside zone: the marker only when the player sees it (the caller leaves hidden ones out).
        let off = DVec3::new(2.5 * 6.371e6, 0.0, -6.0e7).normalize();
        assert!(matches!(aim::pick(off, &[earth], &[marker]), Some(Picked::Point { index: 0, .. })));
        assert_eq!(aim::pick(off, &[earth], &[]), None);
    }
}
