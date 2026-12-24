//! Spacecraft and flight mode.
//!
//! The "Ships" window lists the designs in `models/spacecraft`; "Fly" (or the `ship NAME`
//! script command) spawns one where the camera is and enters flight mode. A ship is an
//! entity with a [`UPosition`] and [`UOrientation`] like every other body, with its merged
//! hull meshes and engine plumes as children (see `ship_assets.rs`). Physics run in f64 in
//! the universe frame:
//!
//! * engines are accelerations in m/s^2 (`MainEngines` etc., decoded from the executable),
//!   `TurnEngines` is an angular acceleration in rad/s^2;
//! * gravity is summed over every body of the active system;
//! * the warp drive multiplies the displacement by `10^boost`, with the boost limited by
//!   the altitude above the nearest body (the executable's "cross the altitude in no less
//!   than two frames" rule), so warp speed grows with distance from massive bodies;
//! * ground contact uses the terrain height field.
//!
//! * in an atmosphere the design's aerodynamic model adds drag, lift and stabilising moments
//!   (`se_core::ship::aero`, `air.rs`), when the Physics key `Aero` is on;
//! * attitude holds and the autopilot turn the ship and drive its engines (`autopilot.rs`).
//!
//! While flight mode is on, the free camera ([`FlyCamera`]) is driven by [`ship_camera`]
//! instead of the user: `camera.rs` checks [`FlightHold`] and leaves the camera alone.
//!
//! Keys are SE's ship bindings (key table FUN_1405ba8f0): = / - (keypad + / -) main engines +/-,
//! with Shift the retro engines, with Ctrl the hover engines (three separate levels), W/S/A/D/R/F (arrows,
//! keypad 1/0) the thrusters, keypad 8/2/4/6 and Q/E (keypad 7/9) turn, 5-0 Prograde .. Normal Down, End
//! Horizon, Num5 Kill rotation, U Flight assist, Z Stop engines, Alt+Z Stop hyperdrive, Shift+Z
//! Sync velocity, H Hold altitude, T Select target, P Select reference body, C Rotate to target,
//! Shift+G Fly to target, Alt+G Warp to target, G Fly or warp to target, Alt+= / Alt+- (and
//! PageUp / PageDown) warp drive +/-.

pub(crate) mod air;
mod autopilot;
mod engine_sound;
pub mod envmap;
pub mod hud;
mod manager;
mod persist;
pub mod warp;

use std::sync::Arc;

use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
use bevy::math::{DQuat, DVec2, DVec3};
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, futures::check_ready};
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};
use se_core::catalog::ObjectRef;
use se_core::ephemeris::Ephemeris;
use se_core::ship::aero::{AeroInput, aero_step};
use se_core::ship::{EffectGroup, ShipDesign, list_designs};
use se_core::units::{G, SPEED_OF_LIGHT, format_distance, format_speed};
use se_core::upos::UPos;

use self::air::AirCache;
use self::autopilot::{Attitude, Autopilot, Program, ProgramInput, RefMode};
use self::engine_sound::{EngineSoundCache, start_engine_sounds, update_engine_sounds};
use crate::camera::{FlightHold, FlyCamera, MainCamera, look_rotation};
use crate::data::SeData;
use crate::ship_assets::{
    HullDefaults, HullMaterial, LoadedShip, PlumeMaterial, PlumeSpec, PlumeUniform, add_hull_material, build_ship,
    engine_brightness, engine_step, engine_type, plume_box, plume_mesh,
};
use crate::system::SystemBody;
use crate::terrain::Terrain;
use crate::universe::{SimTime, UOrientation, UPosition, UniverseSet};

/// Largest angular rate (rad/s) per axis. The executable clamps its angular state to
/// +-0.03 in an unidentified unit; this value is an approximation that keeps big ships
/// steerable.
const MAX_TURN_RATE: f64 = 0.1;
/// Mouse turning: rad/s added per pixel, per rad/s^2 of `TurnEngines`.
const MOUSE_TURN_GAIN: f64 = 0.05;
/// Engine command slew (full scale per second) while = / - are held (SE's keyboard rate was not
/// found; its mouse wheel moves a command 0.02 of full scale per notch, FUN_1405b2620).
const THROTTLE_RATE: f64 = 0.5;
/// Engine spool-up (full scale per second); the executable's ramp factor is 2.0.
const ENGINE_SPOOL: f64 = 2.0;
/// Warp boost ramp, log10 units per second (the executable's default).
const WARP_RATE: f64 = 4.0;
/// Impact speed (m/s) from which a touchdown counts as a crash.
const CRASH_SPEED: f64 = 25.0;
/// Density (kg/m^3) assumed for bodies with no catalog mass.
const DEFAULT_DENSITY: f64 = 3000.0;

// ------------------------------------------------------------------------------------
// State
// ------------------------------------------------------------------------------------

/// Header-parsed designs available to fly.
#[derive(Resource, Default)]
pub struct ShipLibrary {
    pub designs: Vec<Arc<ShipDesign>>,
}

/// State of the Ships window (the ships manager, `manager.rs`).
#[derive(Resource, Default)]
pub struct ShipUi {
    pub show: bool,
    /// The design picked in the Build menu, and its filter.
    pub selected: usize,
    pub filter: String,
    pub tab: manager::Tab,
    pub build_menu: bool,
    /// The Build menu's class tab.
    pub class: usize,
    /// The ship picked in the list, and its nickname being edited.
    pub picked: Option<Entity>,
    pub nick: String,
}

/// Script and UI requests (`ship NAME`, `throttle X`, ...).
#[derive(Message, Clone, Debug)]
pub struct ShipCommand {
    pub verb: String,
    pub arg: String,
}

/// Player input gathered in `Update`, consumed by the physics in `PostUpdate`.
#[derive(Clone, Copy, Default, Debug)]
pub struct ShipInput {
    /// Thruster (RCS) translation, each axis -1..1 (x right, y up, z forward).
    pub rcs: DVec3,
    /// Torque command per local axis (x pitch up, y yaw left, z roll left), -1..1.
    pub turn: DVec3,
    /// Mouse turning request for this frame (pixels).
    pub mouse: DVec2,
    pub boost_turn: bool,
}

/// Aerodynamic numbers of the last frame (SE's ship panel: Mach, Dynamic pressure, Air velocity,
/// Attack angle, Sideslip angle, Aero accel).
#[derive(Clone, Copy, Debug, Default)]
pub struct AeroInfo {
    pub active: bool,
    pub air_speed: f64,
    pub mach: f64,
    pub q: f64,
    pub alpha: f64,
    pub beta: f64,
    pub accel: f64,
    pub density: f64,
    pub sound_speed: f64,
}

/// Numbers shown on the flight HUD, written by the physics.
#[derive(Clone, Debug, Default)]
pub struct FlightInfo {
    pub speed_rel: f64,
    pub speed_eff: f64,
    pub nearest: String,
    pub altitude: f64,
    pub g: f64,
    pub notice: String,
    pub notice_until: f64,
    pub aero: AeroInfo,
    /// Target name and distance from its centre (m).
    pub target: String,
    pub target_distance: f64,
    /// Velocity the warp drive multiplies (relative to its frame, universe axes, m/s).
    pub warp_vel: DVec3,
    /// SE's ship panel and the HUD's pointers.
    pub panel: hud::PanelInfo,
}

#[derive(Resource)]
pub struct Flight {
    /// Flight mode: the camera follows the ship and the keys fly it.
    pub active: bool,
    pub ship: Option<Entity>,
    /// Commanded main, retro and hover engine levels, each 0..1 of its engine's acceleration:
    /// SE's three engine groups (ShipMain/Retro/HoverEnginePlus/Minus, held = / - with no
    /// modifier, Shift or Ctrl).
    pub main_cmd: f64,
    pub retro_cmd: f64,
    pub hover_cmd: f64,
    /// Whether the warp drive is engaged, and the requested boost (log10).
    pub warp_on: bool,
    pub warp_cmd: f64,
    /// Angular damping (flight assist).
    pub assist: bool,
    pub gravity: bool,
    pub collisions: bool,
    /// Index into the chase presets; one past the last is the free orbit camera.
    pub cam_mode: usize,
    /// Chase camera distance factor.
    pub zoom: f64,
    /// The chase or cockpit view turned by SE's held look keys (ShipLookBack .. ShipLookDown).
    pub look: DQuat,
    pub orbit_yaw: f64,
    pub orbit_pitch: f64,
    pub orbit_dist: f64,
    pub input: ShipInput,
    /// Held RCS / turn commands set by the `shiprcs` / `shipturn` script commands.
    pub script_rcs: DVec3,
    pub script_turn: DVec3,
    pub info: FlightInfo,
    /// Orientation hold (5-0, End).
    pub attitude: Attitude,
    /// Running autopilot program and its target (ShipSelectTarget, T).
    pub autopilot: Option<Autopilot>,
    pub target: Option<ObjectRef>,
    /// Reference body mode (P) and the body picked for [`RefMode::Selected`].
    pub ref_mode: RefMode,
    pub ref_body: Option<ObjectRef>,
    /// Kill rotation (Num5), Sync velocity (Shift+Z) and Hold altitude (H) programs.
    pub kill_rotation: bool,
    pub sync_velocity: bool,
    pub hold_altitude: Option<f64>,
    /// The Physics key `Aero` (main-def.cfg: true).
    pub aero: bool,
    /// SE's cheats `FTL` ("Unlimited velocity", false: no speed of light cap outside warp,
    /// FUN_140537060) and `God` ("Invulnerability", true: with it off a crash destroys the ship,
    /// "Destroying spacecraft", FUN_14051b720 / FUN_140537060).
    pub ftl: bool,
    pub god: bool,
    /// The flown ship crashed without invulnerability: it is destroyed on the next command pass.
    pub wrecked: bool,
    /// The HUD mode (Ctrl+1 .. Ctrl+5).
    pub hud: hud::HudMode,
    /// Control remotely: the ship is flown, the camera stays where it is.
    pub remote: bool,
    /// Last build number given ([`Ship::serial`]).
    pub next_serial: u32,
}

impl Default for Flight {
    fn default() -> Self {
        Self {
            active: false,
            ship: None,
            main_cmd: 0.0,
            retro_cmd: 0.0,
            hover_cmd: 0.0,
            warp_on: false,
            warp_cmd: 0.0,
            assist: true,
            gravity: true,
            collisions: true,
            cam_mode: 0,
            zoom: 1.0,
            look: DQuat::IDENTITY,
            orbit_yaw: 0.6,
            orbit_pitch: 0.3,
            orbit_dist: 100.0,
            input: ShipInput::default(),
            script_rcs: DVec3::ZERO,
            script_turn: DVec3::ZERO,
            info: FlightInfo::default(),
            attitude: Attitude::Free,
            autopilot: None,
            target: None,
            ref_mode: RefMode::Nearest,
            ref_body: None,
            kill_rotation: false,
            sync_velocity: false,
            hold_altitude: None,
            aero: true,
            ftl: false,
            god: true,
            wrecked: false,
            hud: hud::HudMode::default(),
            remote: false,
            next_serial: 0,
        }
    }
}

impl Flight {
    /// A signed main / retro command (the `throttle` script command, the autopilot): positive
    /// for the main engines, negative for the retro engines; the hover engines are left alone.
    pub fn set_throttle(&mut self, t: f64) {
        let t = t.clamp(-1.0, 1.0);
        (self.main_cmd, self.retro_cmd) = (t.max(0.0), (-t).max(0.0));
    }

    /// ShipStopEngines (Z, FUN_140409c20): every engine group's command to 0.
    pub fn stop_engines(&mut self) {
        (self.main_cmd, self.retro_cmd, self.hover_cmd) = (0.0, 0.0, 0.0);
    }
}

/// Physical state of the player's ship.
#[derive(Component)]
pub struct Ship {
    pub design: Arc<ShipDesign>,
    /// Velocity in the universe frame (m/s).
    pub vel: DVec3,
    /// Angular velocity in the ship frame (rad/s).
    pub ang_vel: DVec3,
    /// Spooled main, retro and hover engine levels, 0..1 (FUN_140523240).
    pub main: f64,
    pub retro: f64,
    pub hover: f64,
    /// Current warp boost (log10 multiplier).
    pub warp: f64,
    /// Distance from the pivot to the hull bottom (m).
    pub clearance: f64,
    pub radius: f64,
    pub landed: Option<Landed>,
    /// SE's Nickname (ships manager), empty for none.
    pub nickname: String,
    /// One of the player's ships ("My ships"), or another's ("Other ships").
    pub mine: bool,
    /// Build number, the ship's number in the manager and the script commands.
    pub serial: u32,
    /// Where an idle ship holds station ([`park_ships`]).
    pub parked: Option<Parked>,
}

/// An idle ship's place relative to the body it holds station at: in the body's turning frame
/// close to it (`turning`), else in fixed axes. The body is kept as its catalog object, not its
/// entity: a system switch despawns the bodies and spawns them anew on the way back.
#[derive(Clone, Copy, Debug)]
pub struct Parked {
    pub body: ObjectRef,
    pub local_pos: DVec3,
    pub local_rot: DQuat,
    pub turning: bool,
}

/// The ship rests on a body and turns with it.
#[derive(Clone, Copy)]
pub struct Landed {
    pub body: ObjectRef,
    pub local_pos: DVec3,
    pub local_rot: DQuat,
    /// Level of the terrain node its height comes from, `None` for the bare ellipsoid: only ground
    /// at least as fine moves it ([`settle_landed`]).
    pub level: Option<u8>,
}

#[derive(Component)]
struct ShipLoading(Task<Option<LoadedShip>>);

struct PlumeInstance {
    /// The exhaust box and its material; `None` for a `Type` SE has no exhaust shape for (`Hyper`).
    draw: Option<(Entity, Handle<PlumeMaterial>)>,
    /// Ship space to the box's `[-1, 1]^3` frame.
    to_box: bevy::math::Affine3A,
    spec: PlumeSpec,
    /// Offset of the effect's noise time (s), SE's per-effect phase.
    phase: f32,
}

/// main-def.cfg `ShipEngineQuality` (the exhaust ray-march step) and `hdrShipEnginesBright`.
#[derive(Resource, Clone, Copy)]
struct EngineEffectSettings {
    step: f32,
    bright: f32,
}

/// main-def.cfg `Physics` `PhysicsTick` (0.015 s): SE advances every ship in steps of this times the
/// time rate (FUN_1401f2f80 calls the ship step FUN_140537060 with `PhysicsTick x rate`, the timer's
/// +0x17a8 x +0x1780, once per step of the frame). The port keeps the steps frame-locked (as many as
/// it takes, none longer) so the flown ship and the chase camera move every frame.
#[derive(Resource)]
struct PhysicsTick(f64);

impl FromWorld for PhysicsTick {
    fn from_world(world: &mut World) -> Self {
        let cfg = world.get_resource::<crate::config::EngineConfig>();
        Self(cfg.and_then(|c| crate::stars::main_def_f64(c, "PhysicsTick")).unwrap_or(0.015).clamp(0.001, 0.1))
    }
}

impl FromWorld for EngineEffectSettings {
    fn from_world(world: &mut World) -> Self {
        let cfg = world.get_resource::<crate::config::EngineConfig>();
        let key = |k: &str| cfg.and_then(|c| crate::stars::main_def_f64(c, k));
        Self {
            step: engine_step(key("ShipEngineQuality").unwrap_or(2.0) as i32),
            bright: key("hdrShipEnginesBright").unwrap_or(1.0) as f32,
        }
    }
}

/// SE's per-effect phase of the exhaust noise (FUN_1402a8ed0: effect index * 0x414a, in units of
/// 1 / 7314.7 day), wrapped to the 256 s period of its time.
fn effect_phase(i: usize) -> f32 {
    ((i as f64 * 16714.0 * 86400.0 / 7314.7) % 256.0) as f32
}

#[derive(Component, Default)]
struct ShipVisuals {
    hull: Vec<Handle<HullMaterial>>,
    plumes: Vec<PlumeInstance>,
}

#[derive(Resource)]
struct PlumeMesh(Handle<Mesh>);

pub struct ShipPlugin;

impl Plugin for ShipPlugin {
    fn build(&self, app: &mut App) {
        add_hull_material(app);
        app.add_plugins((MaterialPlugin::<PlumeMaterial>::default(), warp::WarpPlugin, envmap::ShipEnvPlugin))
            .init_resource::<Flight>()
            .insert_resource(ShipUi { show: std::env::var_os("SE_SHIPS_WINDOW").is_some(), ..default() })
            .init_resource::<ShipLibrary>()
            .init_resource::<AirCache>()
            .init_resource::<EngineSoundCache>()
            .init_resource::<FlightKeys>()
            .init_resource::<EngineEffectSettings>()
            .init_resource::<PhysicsTick>()
            .add_message::<ShipCommand>()
            .add_systems(Startup, (load_library, make_plume_mesh))
            .add_systems(PreUpdate, take_flight_keys.after(bevy::input::InputSystems))
            .init_resource::<persist::PendingRefs>()
            .add_systems(Update, (disable_egui_keyboard_zoom, persist::restore_ships, persist::settle_restored))
            // After bevy_window turns the closed window into AppExit (as the session).
            .add_systems(Last, persist::save_ships_on_exit.after(bevy::window::ExitSystems))
            .add_systems(
                Update,
                (ship_commands, ship_input, finish_ship_loading, sync_hold, start_engine_sounds).chain(),
            )
            .add_systems(
                PostUpdate,
                // Plumes and sounds after the physics, which adds the programs' RCS and turn commands.
                (park_ships, ship_physics, ship_camera, update_ship_visuals, update_engine_sounds)
                    .chain()
                    .in_set(UniverseSet::Camera)
                    .after(crate::camera::travel_and_move)
                    .after(crate::ocean::OceanAdvance)
                    .before(crate::camera::sync_camera_transform),
            )
            .add_systems(
                PostUpdate,
                ship_near_plane.in_set(UniverseSet::Camera).after(crate::camera::sync_camera_transform),
            )
            .add_systems(
                EguiPrimaryContextPass,
                (manager::draw_ship_window, hud::draw_hud_pointers, hud::draw_flight_hud).in_set(crate::skin::UiSet::Draw),
            );
    }
}

fn load_library(data: Res<SeData>, mut lib: ResMut<ShipLibrary>) {
    let mut designs = Vec::new();
    for path in list_designs(&data.vfs) {
        match ShipDesign::load_header(&data.vfs, &path) {
            Some(d) => designs.push(Arc::new(d)),
            None => warn!("cannot read ship design {path}"),
        }
    }
    designs.sort_by_key(|d| d.name.to_ascii_lowercase());
    info!("{} ship designs", designs.len());
    lib.designs = designs;
}

fn make_plume_mesh(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>) {
    commands.insert_resource(PlumeMesh(meshes.add(plume_mesh())));
}

// ------------------------------------------------------------------------------------
// Commands, input
// ------------------------------------------------------------------------------------

fn find_design(lib: &ShipLibrary, name: &str) -> Option<Arc<ShipDesign>> {
    let n = name.trim().to_ascii_lowercase();
    if n.is_empty() {
        return None;
    }
    let exact = lib
        .designs
        .iter()
        .find(|d| d.id.to_ascii_lowercase() == n || d.name.to_ascii_lowercase() == n);
    exact
        .or_else(|| lib.designs.iter().find(|d| d.id.to_ascii_lowercase().contains(&n) || d.name.to_ascii_lowercase().contains(&n)))
        .cloned()
}

/// Velocity of a body in the universe frame (m per simulated second), also while the clock is
/// paused: the ship's physics then moves it relative to the frozen bodies ([`carry_with_frame`]),
/// and its velocity still holds the body's.
fn body_velocity(eph: &Ephemeris, obj: ObjectRef, sim: &SimTime) -> DVec3 {
    velocity_at(eph, obj, sim.jd)
}

/// A body's place and orientation at `jd` from the ephemeris, as `system.rs` sets them on its
/// entity, for a body whose system is not loaded; `None` once its generated system has been freed
/// (`Catalog::unload_generated` leaves a nameless placeholder).
fn body_frame_at(data: &SeData, eph: &Ephemeris, obj: ObjectRef, jd: f64) -> Option<(UPos, DQuat)> {
    (!data.catalog.display_name(obj).is_empty()).then(|| (eph.position(obj, jd), eph.orientation(obj, jd)))
}

pub(crate) fn velocity_at(eph: &Ephemeris, obj: ObjectRef, jd: f64) -> DVec3 {
    let h = 0.5 / 86_400.0;
    eph.position(obj, jd + h).delta_m(eph.position(obj, jd - h))
}

/// Velocity of the frame a ship at `pos` is "at rest" in: the body's orbital velocity, plus
/// its rotation (so the surface is stationary) up to one radius of altitude, faded out by two;
/// the orbital part fades out between 50 and 100 radii (far from every body the universe frame
/// is used: the planets' orbital speeds mean nothing there). The fades keep the frame continuous,
/// so the warp, which multiplies the velocity relative to it, never turns a switch into a jump.
fn reference_velocity(eph: &Ephemeris, obj: ObjectRef, body_pos: UPos, radius: f64, pos: UPos, sim: &SimTime) -> DVec3 {
    let rel = pos.delta_m(body_pos);
    let (_, fade, spin) = frame_terms(rel.length() - radius, radius);
    if fade <= 0.0 {
        return DVec3::ZERO;
    }
    let spin_v = if spin > 0.0 { body_spin(eph, obj, sim).cross(rel) * spin } else { DVec3::ZERO };
    (body_velocity(eph, obj, sim) + spin_v) * fade
}

/// A body's share of the blended frame at altitude `alt` over it (radius `r`): its weight
/// (inverse square altitude), the fade of its orbital velocity (1 below 50 radii, 0 beyond 100)
/// and of its rotation (1 below one radius, 0 beyond two).
pub(crate) fn frame_terms(alt: f64, r: f64) -> (f64, f64, f64) {
    let r = r.max(1.0);
    let w = 1.0 / alt.max(1e-3 * r).powi(2);
    let fade = ((100.0 * r - alt) / (50.0 * r)).clamp(0.0, 1.0);
    let spin = ((2.0 * r - alt) / r).clamp(0.0, 1.0);
    (w, fade, spin)
}

/// The frame the warp drive multiplies velocities against when the player warps: every body's
/// [`reference_velocity`] weighted by inverse square altitude, so it changes smoothly where the
/// nearest body changes (`parts`: altitude, radius, frame velocity of each body).
fn blend_frames(parts: impl IntoIterator<Item = (f64, f64, DVec3)>) -> DVec3 {
    let (mut sum, mut wsum) = (DVec3::ZERO, 0.0);
    for (alt, r, v) in parts {
        let (w, ..) = frame_terms(alt, r);
        sum += v * w;
        wsum += w;
    }
    if wsum > 0.0 { sum / wsum } else { DVec3::ZERO }
}

/// Angular velocity of a body (rad per simulated second, universe frame), also while paused.
fn body_spin(eph: &Ephemeris, obj: ObjectRef, sim: &SimTime) -> DVec3 {
    spin_at(eph, obj, sim.jd)
}

pub(crate) fn spin_at(eph: &Ephemeris, obj: ObjectRef, jd: f64) -> DVec3 {
    let h = 0.5 / 86_400.0;
    turn_vector(eph.orientation(obj, jd + h) * eph.orientation(obj, jd - h).inverse())
}

fn turn_vector(dq: DQuat) -> DVec3 {
    let (axis, angle) = dq.to_axis_angle();
    if angle.is_finite() { axis * angle } else { DVec3::ZERO }
}

/// How the frame a ship is at rest in near a body moves over a stretch of simulated time:
/// the body's place and velocity at its start and end, and its turn over it.
#[derive(Clone, Copy, Debug)]
struct FrameMotion {
    p_from: UPos,
    p_to: UPos,
    v_from: DVec3,
    v_to: DVec3,
    turn: DQuat,
}

impl FrameMotion {
    /// The motion of `obj` (now at `body_pos`, at `jd`) from `from_s` to `to_s` seconds from now:
    /// from its velocity and spin over a short stretch (two ephemeris lookups a second apart would
    /// differ by the rounding of the date, metres for a planet), from the ephemeris over a long one.
    fn of(eph: &Ephemeris, obj: ObjectRef, body_pos: UPos, jd: f64, from_s: f64, to_s: f64) -> Self {
        let span = to_s - from_s;
        if span.abs() < 1.0 {
            let (v, w) = (velocity_at(eph, obj, jd), spin_at(eph, obj, jd));
            return Self {
                p_from: body_pos.offset_m(v * from_s),
                p_to: body_pos.offset_m(v * to_s),
                v_from: v,
                v_to: v,
                turn: DQuat::from_scaled_axis(w * span),
            };
        }
        let (ja, jb) = (jd + from_s / 86_400.0, jd + to_s / 86_400.0);
        Self {
            p_from: eph.position(obj, ja),
            p_to: eph.position(obj, jb),
            v_from: velocity_at(eph, obj, ja),
            v_to: velocity_at(eph, obj, jb),
            turn: (eph.orientation(obj, jb) * eph.orientation(obj, ja).inverse()).normalize(),
        }
    }
}

/// Carry a ship (`pos`, `vel`, `rot`) with the frame it is at rest in near a body of radius
/// `radius` through `m`, as [`reference_velocity`] weighs it: the body's motion out to 50 radii
/// (faded out by 100), its rotation within one radius of altitude (faded out by two). The ship's
/// state relative to that frame stays the same.
fn carry_with_frame(m: &FrameMotion, radius: f64, pos: UPos, vel: DVec3, rot: DQuat) -> (UPos, DVec3, DQuat) {
    let rel = pos.delta_m(m.p_from);
    let (_, fade, spin) = frame_terms(rel.length() - radius, radius);
    let turn = DQuat::IDENTITY.slerp(m.turn, spin).normalize();
    let pos = m.p_from.offset_m(turn * rel + m.p_to.delta_m(m.p_from) * fade);
    let vel = m.v_from + (m.v_to - m.v_from) * fade + turn * (vel - m.v_from);
    (pos, vel, (turn * rot).normalize())
}

#[allow(clippy::too_many_arguments)]
fn ship_commands(
    mut reader: MessageReader<ShipCommand>,
    mut commands: Commands,
    data: Res<SeData>,
    lib: Res<ShipLibrary>,
    sim: Res<SimTime>,
    mut flight: ResMut<Flight>,
    mut cam: ResMut<FlyCamera>,
    time: Res<Time>,
    bodies: Query<&SystemBody>,
    mut ships: Query<(Entity, &UPosition, &mut Ship)>,
    hull_defaults: Res<HullDefaults>,
) {
    let (mut teleports, mut nicknames) = (Vec::new(), Vec::new());
    if std::mem::take(&mut flight.wrecked) {
        if let Some(e) = flight.ship.take() {
            info!("Destroying spacecraft");
            commands.entity(e).despawn();
            flight.active = false;
        }
    }
    for msg in reader.read() {
        let arg = msg.arg.trim();
        match msg.verb.as_str() {
            "ship" => {
                // `ship NAME` builds a ship and takes control of it; the ships manager's actions:
                // `ship build|fleet|other NAME`, `ship take|remote|teleport|destroy SHIP`,
                // `ship destroyall`, `ship nick SHIP TEXT` (SHIP: its number or nickname).
                let (sub, rest) = arg.split_once(' ').map_or((arg, ""), |(a, b)| (a, b.trim()));
                let (action, name) = match manager::Action::parse(sub) {
                    Some(a) => (a, rest),
                    None => (manager::Action::Fly, arg),
                };
                match action {
                    a @ (manager::Action::Fly | manager::Action::Build | manager::Action::Fleet | manager::Action::Other) => {
                        let design = if name.is_empty() { lib.designs.first().cloned() } else { find_design(&lib, name) };
                        let Some(design) = design else {
                            warn!("ship: no design matching '{name}'");
                            continue;
                        };
                        let count = if a == manager::Action::Fleet { manager::FLEET_SIZE } else { 1 };
                        for i in 0..count {
                            let place = if a == manager::Action::Fly { Placement::Pilot } else { Placement::Ahead(i) };
                            let mine = a != manager::Action::Other;
                            let look = (hull_defaults.thermal_shift, hull_defaults.model_bright);
                            spawn_ship(&mut commands, &data, &sim, &mut flight, &mut cam, &bodies, design.clone(), look, place, mine);
                        }
                    }
                    manager::Action::DestroyAll => {
                        for (e, _, s) in &ships {
                            if s.mine {
                                commands.entity(e).despawn();
                                if flight.ship == Some(e) {
                                    flight.ship = None;
                                    flight.active = false;
                                }
                            }
                        }
                    }
                    a => {
                        let (who, text) = if a == manager::Action::Nick { rest.split_once(' ').map_or((rest, ""), |(w, t)| (w, t.trim())) } else { (rest, "") };
                        let Some(e) = manager::find_ship(ships.iter().map(|(e, _, s)| (e, s)), who) else {
                            warn!("ship {sub}: no ship '{who}'");
                            continue;
                        };
                        match a {
                            manager::Action::Take | manager::Action::Remote => {
                                if let Ok((_, _, s)) = ships.get(e) {
                                    let design = s.design.clone();
                                    take_control(&mut flight, &mut cam, e, &design, a == manager::Action::Remote);
                                }
                            }
                            manager::Action::Teleport => {
                                if let Ok((_, _, s)) = ships.get(e) {
                                    let (p, r, v) = place_ahead(&cam, &data, &sim, &bodies, &s.design, 0);
                                    commands.entity(e).insert((UPosition(p), UOrientation(r)));
                                    teleports.push((e, v));
                                }
                            }
                            manager::Action::Destroy => {
                                commands.entity(e).despawn();
                                if flight.ship == Some(e) {
                                    flight.ship = None;
                                    flight.active = false;
                                }
                            }
                            manager::Action::Nick => nicknames.push((e, text.to_string())),
                            _ => {}
                        }
                    }
                }
            }
            "throttle" => {
                // `throttle X` (signed: main, or retro below 0), `throttle main|retro|hover X` (0..1).
                let (group, value) = arg.split_once(' ').map_or(("", arg), |(a, b)| (a, b.trim()));
                if let Ok(v) = value.parse::<f64>() {
                    let v01 = v.clamp(0.0, 1.0);
                    match group {
                        "main" => flight.main_cmd = v01,
                        "retro" => flight.retro_cmd = v01,
                        "hover" => flight.hover_cmd = v01,
                        _ => flight.set_throttle(v),
                    }
                }
            }
            "warp" => {
                if let Ok(v) = arg.parse::<f64>() {
                    flight.warp_cmd = v.max(0.0);
                    flight.warp_on = v > 0.0;
                } else {
                    flight.warp_on = !matches!(arg, "off" | "0");
                }
            }
            "shipcam" => {
                if let Ok(v) = arg.parse::<usize>() {
                    flight.cam_mode = v;
                }
            }
            "shiporbit" => {
                // shiporbit YAW PITCH [DIST_M]: the orbit camera, angles in degrees.
                let v: Vec<f64> = arg.split_whitespace().filter_map(|s| s.parse().ok()).collect();
                if v.len() >= 2 {
                    flight.orbit_yaw = v[0].to_radians();
                    flight.orbit_pitch = v[1].to_radians();
                    if let Some(d) = v.get(2) {
                        flight.orbit_dist = *d;
                    }
                    flight.cam_mode = usize::MAX; // any index past the chase presets is the orbit view
                }
            }
            "shiprcs" | "shipturn" => {
                let v: Vec<f64> = arg.split_whitespace().filter_map(|s| s.parse().ok()).collect();
                let c = DVec3::new(
                    v.first().copied().unwrap_or(0.0),
                    v.get(1).copied().unwrap_or(0.0),
                    v.get(2).copied().unwrap_or(0.0),
                )
                .clamp(DVec3::splat(-1.0), DVec3::ONE);
                if msg.verb == "shiprcs" {
                    flight.script_rcs = c;
                } else {
                    flight.script_turn = c;
                }
            }
            "flight" => {
                // `flight on|off`, or a flight program: `flight target NAME|selected`,
                // `flight ap flyto|warpto|goto|rotateto|off`, `flight hold MODE`,
                // `flight ref nearest|influence|NAME`, `flight aero on|off`, `flight sync`,
                // `flight killrot`, `flight holdalt`.
                let (sub, rest) = arg.split_once(' ').map_or((arg, ""), |(a, b)| (a, b.trim()));
                let on = !matches!(rest, "off" | "0" | "false");
                let find = |n: &str| if n.is_empty() || n == "selected" { cam.selected } else { data.catalog.find(n) };
                match sub {
                    "target" => flight.target = find(rest),
                    "ap" => {
                        let program = match rest {
                            "flyto" => Some(Program::FlyTo),
                            "warpto" => Some(Program::WarpTo),
                            "rotateto" => Some(Program::RotateTo),
                            "goto" => {
                                let eph = Ephemeris::new(&data.catalog);
                                let d = match (flight.target, flight.ship.and_then(|e| ships.get(e).ok())) {
                                    (Some(t), Some((_, p, ship))) => (eph.position(t, sim.jd).delta_m(p.0).length(), ship.design.clone()),
                                    _ => continue,
                                };
                                Some(autopilot::choose_goto(d.1.can_warp(), d.0, d.1.main_engines))
                            }
                            _ => None,
                        };
                        start_program(&mut flight, program, time.elapsed_secs_f64());
                    }
                    "hold" => {
                        if let Some(a) = Attitude::parse(rest) {
                            flight.attitude = a;
                            flight.autopilot = None;
                        }
                    }
                    "ref" => {
                        flight.ref_mode = match rest {
                            "nearest" => RefMode::Nearest,
                            "influence" => RefMode::Influence,
                            n => {
                                flight.ref_body = find(n);
                                RefMode::Selected
                            }
                        }
                    }
                    "aero" => flight.aero = on,
                    "sync" => flight.sync_velocity = on,
                    "killrot" => flight.kill_rotation = on,
                    "hud" => {
                        if let Some(m) = hud::HudMode::parse(rest) {
                            flight.hud = m;
                        }
                    }
                    "holdalt" => flight.hold_altitude = if on { Some(flight.info.altitude) } else { None },
                    _ => {
                        flight.active = flight.ship.is_some() && !matches!(arg, "off" | "0" | "false");
                        flight.remote = false;
                    }
                }
            }
            "unship" => {
                for (e, ..) in &ships {
                    commands.entity(e).despawn();
                }
                flight.ship = None;
                flight.active = false;
            }
            _ => {}
        }
    }
    for (e, v) in teleports {
        if let Ok((_, _, mut s)) = ships.get_mut(e) {
            s.vel = v;
            s.landed = None;
            s.parked = None;
            s.ang_vel = DVec3::ZERO;
        }
    }
    for (e, t) in nicknames {
        if let Ok((_, _, mut s)) = ships.get_mut(e) {
            s.nickname = t;
        }
    }
}

/// Where a new ship goes: in the pilot's seat (its first chase camera at the free camera), or
/// built ahead of the camera, the `i`-th of a fleet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Placement {
    Pilot,
    Ahead(usize),
}

/// Velocity of the frame a ship at `pos` is at rest in: that of the body with the nearest surface.
fn rest_velocity(data: &SeData, sim: &SimTime, bodies: &Query<&SystemBody>, pos: UPos) -> DVec3 {
    let eph = Ephemeris::new(&data.catalog);
    bodies
        .iter()
        .min_by(|a, b| {
            let da = a.pos.delta_m(pos).length() - a.radius_m;
            let db = b.pos.delta_m(pos).length() - b.radius_m;
            da.total_cmp(&db)
        })
        .map(|b| reference_velocity(&eph, b.obj, b.pos, b.radius_m, pos, sim))
        .unwrap_or(DVec3::ZERO)
}

/// Position, orientation and rest velocity of the `i`-th ship built ahead of the camera (SE's
/// Build and Teleport here): facing the camera's way, a few lengths ahead, a fleet in a V.
fn place_ahead(cam: &FlyCamera, data: &SeData, sim: &SimTime, bodies: &Query<&SystemBody>, design: &ShipDesign, i: usize) -> (UPos, DQuat, DVec3) {
    let preset = design.default_camera();
    let orient = (cam.rot * preset.rot.inverse()).normalize();
    let local = manager::fleet_offset(i, design.length_m);
    let pos = cam.pos.offset_m(cam.rot * local);
    (pos, orient, rest_velocity(data, sim, bodies, pos))
}

/// Builds `design` at `place`, at rest relative to the nearest body; in the pilot's seat it
/// enters flight mode.
#[allow(clippy::too_many_arguments)]
fn spawn_ship(
    commands: &mut Commands,
    data: &SeData,
    sim: &SimTime,
    flight: &mut Flight,
    cam: &mut FlyCamera,
    bodies: &Query<&SystemBody>,
    design: Arc<ShipDesign>,
    // SE's ThermalEmissionShift and hdrShipModelBright (ship_assets::HullDefaults).
    (thermal_shift, model_bright): (f32, f32),
    place: Placement,
    mine: bool,
) {
    let full = match ShipDesign::load(&data.vfs, &design.path) {
        Some(d) => Arc::new(d),
        None => {
            warn!("ship: cannot load {}", design.path);
            return;
        }
    };
    let (pos, orient, vel) = match place {
        Placement::Pilot => {
            let preset = full.default_camera();
            let orient = (cam.rot * preset.rot.inverse()).normalize();
            let pos = cam.pos.offset_m(-(orient * preset.pos));
            (pos, orient, rest_velocity(data, sim, bodies, pos))
        }
        Placement::Ahead(i) => place_ahead(cam, data, sim, bodies, &full, i),
    };

    let id = spawn_built(commands, data, flight, full.clone(), (thermal_shift, model_bright), pos, orient, vel, mine);
    if place == Placement::Pilot {
        take_control(flight, cam, id, &full, false);
        info!("flying {} ({} modules)", full.name, full.modules.len());
    } else {
        info!("built {} ({} modules)", full.name, full.modules.len());
    }
}

/// Spawns a ship of the loaded design `full` at `pos` with its hull building in the background.
#[allow(clippy::too_many_arguments)]
fn spawn_built(
    commands: &mut Commands,
    data: &SeData,
    flight: &mut Flight,
    full: Arc<ShipDesign>,
    (thermal_shift, model_bright): (f32, f32),
    pos: UPos,
    orient: DQuat,
    vel: DVec3,
    mine: bool,
) -> Entity {
    let vfs = data.vfs.clone();
    let d2 = full.clone();
    let task = AsyncComputeTaskPool::get().spawn(async move { build_ship(&vfs, &d2, thermal_shift, model_bright) });
    flight.next_serial += 1;
    let ship = Ship {
        design: full.clone(),
        vel,
        ang_vel: DVec3::ZERO,
        main: 0.0,
        retro: 0.0,
        hover: 0.0,
        warp: 0.0,
        clearance: full.length_m * 0.1,
        radius: full.length_m * 0.5,
        landed: None,
        nickname: String::new(),
        mine,
        serial: flight.next_serial,
        parked: None,
    };
    commands
        .spawn((ship, ShipLoading(task), ShipVisuals::default(), UPosition(pos), UOrientation(orient), Transform::IDENTITY, Visibility::Visible))
        .id()
}

/// SE's Take control / Control remotely: fly `ship`, from its chase camera or from where the
/// camera is.
fn take_control(flight: &mut Flight, cam: &mut FlyCamera, e: Entity, design: &ShipDesign, remote: bool) {
    if flight.ship != Some(e) {
        stop_programs(flight);
        flight.stop_engines();
        flight.warp_on = false;
        flight.warp_cmd = design.warp_boost_log;
        flight.cam_mode = 0;
        flight.zoom = 1.0;
        flight.orbit_dist = design.length_m * 1.3;
        flight.input = ShipInput::default();
        flight.autopilot = None;
    }
    flight.ship = Some(e);
    flight.active = true;
    flight.remote = remote;
    if !remote {
        cam.travel = None;
        cam.follow = None;
        cam.velocity = DVec3::ZERO;
    }
}

pub(crate) fn ship_input(
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    time: Res<Time>,
    mut flight: ResMut<Flight>,
    ships: Query<(&Ship, &UPosition)>,
    mut cursor: Single<&mut CursorOptions, With<PrimaryWindow>>,
    mut egui: EguiContexts,
    mut taken: ResMut<FlightKeys>,
    cam: Res<FlyCamera>,
    data: Res<SeData>,
    sim: Res<SimTime>,
) {
    let taken = std::mem::take(&mut *taken);
    let (egui_pointer, egui_keys) = egui
        .ctx_mut()
        .map(|c| (c.egui_wants_pointer_input() || crate::hud::pointer_over_ui(c), c.egui_wants_keyboard_input()))
        .unwrap_or((false, false));
    let dt = time.delta_secs_f64();

    if !egui_keys {
        if keys.just_pressed(KeyCode::Escape) && flight.active {
            flight.active = false;
            flight.stop_engines();
            stop_programs(&mut flight);
        } else if keys.just_pressed(KeyCode::Enter) && flight.ship.is_some() {
            flight.active = !flight.active;
            flight.remote = false;
            if !flight.active {
                flight.stop_engines();
            }
        } else if keys.just_pressed(KeyCode::KeyF) && flight.ship.is_some() && !flight.active && !keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight, KeyCode::ControlLeft, KeyCode::ControlRight, KeyCode::AltLeft, KeyCode::AltRight]) {
            // F only enters: in flight it is SE's ShipMoveDown.
            flight.active = true;
            flight.remote = false;
        }
    }
    flight.input = ShipInput::default();
    let Some((ship, ship_pos)) = flight.ship.and_then(|e| ships.get(e).ok()) else {
        if flight.active {
            flight.active = false;
        }
        return;
    };
    if !flight.active {
        return;
    }

    // Mouse: turning in chase views, orbiting in the free view.
    let n_chase = ship.design.chase_cameras().len();
    let orbit_view = flight.cam_mode >= n_chase;
    let dragging = !egui_pointer && (buttons.pressed(MouseButton::Right) || buttons.pressed(MouseButton::Left));
    if dragging {
        cursor.grab_mode = CursorGrabMode::Locked;
        cursor.visible = false;
        if orbit_view {
            flight.orbit_yaw -= motion.delta.x as f64 * 0.005;
            flight.orbit_pitch = (flight.orbit_pitch + motion.delta.y as f64 * 0.005).clamp(-1.5, 1.5);
        } else {
            flight.input.mouse = motion.delta.as_dvec2();
        }
    } else if cursor.grab_mode != CursorGrabMode::None {
        cursor.grab_mode = CursorGrabMode::None;
        cursor.visible = true;
    }
    if !egui_pointer && scroll.delta.y != 0.0 {
        let f = 0.9f64.powf(scroll.delta.y as f64);
        if orbit_view {
            flight.orbit_dist = (flight.orbit_dist * f).clamp(ship.design.length_m * 0.2, ship.design.length_m * 20.0);
        } else {
            flight.zoom = (flight.zoom * f).clamp(0.2, 10.0);
        }
    }
    if egui_keys {
        return;
    }

    // Engine groups (SE's key table FUN_1405ba8f0): = / - (or the keypad's + / -) raise and lower
    // the main engines, with Shift the retro engines, with Ctrl the hover engines (with Alt the
    // warp drive, below). Z is SE's Stop engines (ShipStopEngines).
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    let plain = !shift && !alt && !ctrl;
    let now = time.elapsed_secs_f64();
    let plus = keys.any_pressed([KeyCode::Equal, KeyCode::NumpadAdd]) as i32 as f64;
    let minus = keys.any_pressed([KeyCode::Minus, KeyCode::NumpadSubtract]) as i32 as f64;
    let d = (plus - minus) * THROTTLE_RATE * dt;
    if d != 0.0 && !alt && !(shift && ctrl) {
        let cmd = if shift {
            &mut flight.retro_cmd
        } else if ctrl {
            &mut flight.hover_cmd
        } else {
            &mut flight.main_cmd
        };
        *cmd = (*cmd + d).clamp(0.0, 1.0);
    }
    if keys.just_pressed(KeyCode::KeyZ) {
        if alt {
            stop_warp_drive(&mut flight);
        } else if shift {
            // ShipSyncVelocity.
            flight.sync_velocity = !flight.sync_velocity;
            flight.autopilot = None;
        } else {
            // ShipStopEngines: also ends a running program (and the jump it was making).
            flight.stop_engines();
            if flight.autopilot.take().is_some_and(|a| a.program == Program::WarpTo) {
                flight.warp_on = false;
            }
            flight.hold_altitude = None;
        }
    }

    // SE's key table (FUN_1405ba8f0): the thrusters ShipMoveForward/Back/Left/Right are W/S/A/D or
    // the arrows, ShipMoveUp/Down R/F or the keypad's 1/0; ShipTurnUp/Down/Left/Right the keypad's
    // 8/2/4/6 (Ctrl + keypad are the ShipLook views), ShipTurnCCW/CW Q/E or the keypad's 7/9. The
    // letters are bound without modifiers, so Shift+A (atmospheres) and the like leave them alone.
    let down = |letter: KeyCode, alt_key: KeyCode| ((plain && keys.pressed(letter)) || keys.pressed(alt_key)) as i32 as f64;
    let pad = |k: KeyCode| (!ctrl && !alt && keys.pressed(k)) as i32 as f64;
    flight.input.rcs = DVec3::new(
        down(KeyCode::KeyD, KeyCode::ArrowRight) - down(KeyCode::KeyA, KeyCode::ArrowLeft),
        down(KeyCode::KeyR, KeyCode::Numpad1) - down(KeyCode::KeyF, KeyCode::Numpad0),
        down(KeyCode::KeyW, KeyCode::ArrowUp) - down(KeyCode::KeyS, KeyCode::ArrowDown),
    );
    // Rotation (Shift turns faster).
    flight.input.turn = DVec3::new(
        pad(KeyCode::Numpad8) - pad(KeyCode::Numpad2),
        pad(KeyCode::Numpad4) - pad(KeyCode::Numpad6),
        down(KeyCode::KeyQ, KeyCode::Numpad7) - down(KeyCode::KeyE, KeyCode::Numpad9),
    );
    flight.input.rcs = (flight.input.rcs + flight.script_rcs).clamp(DVec3::splat(-1.0), DVec3::ONE);
    flight.input.turn = (flight.input.turn + flight.script_turn).clamp(DVec3::splat(-1.0), DVec3::ONE);
    flight.input.boost_turn = shift;

    hud::hud_keys(&keys, &mut flight);
    // SE's view keys (key table FUN_1405ba8f0 entries 189-193, 218, 219): while Ctrl + keypad 5 / 4 / 6 /
    // 8 / 2 are held the chase or cockpit view looks back / left / right / up / down (ShipLookBack ..
    // ShipLookDown); Alt+O is the orbit view (ShipViewOrbit), Alt+C centres it on the ship (ShipCenter).
    let look = |k: KeyCode| ctrl && keys.pressed(k);
    flight.look = if look(KeyCode::Numpad5) {
        DQuat::from_rotation_y(std::f64::consts::PI)
    } else if look(KeyCode::Numpad4) {
        DQuat::from_rotation_y(std::f64::consts::FRAC_PI_2)
    } else if look(KeyCode::Numpad6) {
        DQuat::from_rotation_y(-std::f64::consts::FRAC_PI_2)
    } else if look(KeyCode::Numpad8) {
        DQuat::from_rotation_x(std::f64::consts::FRAC_PI_2)
    } else if look(KeyCode::Numpad2) {
        DQuat::from_rotation_x(-std::f64::consts::FRAC_PI_2)
    } else {
        DQuat::IDENTITY
    };
    if alt && keys.just_pressed(KeyCode::KeyO) {
        flight.cam_mode = n_chase;
    }
    if alt && keys.just_pressed(KeyCode::KeyC) {
        (flight.orbit_yaw, flight.orbit_pitch) = (0.0, 0.3);
    }
    if keys.just_pressed(KeyCode::KeyU) && plain {
        // ShipFlightAssist.
        flight.assist = !flight.assist;
    }
    if keys.just_pressed(KeyCode::Numpad5) && plain {
        // ShipStopRotation: drop the holds and brake the rotation.
        flight.attitude = Attitude::Free;
        flight.kill_rotation = true;
        if flight.autopilot.is_some_and(|a| a.program == Program::RotateTo) {
            flight.autopilot = None;
        }
    }
    // Orientation holds, 5-0 and End (pressing the active one again releases it).
    let holds = [
        (KeyCode::Digit5, Attitude::Prograde),
        (KeyCode::Digit6, Attitude::Retrograde),
        (KeyCode::Digit7, Attitude::Radial),
        (KeyCode::Digit8, Attitude::Antiradial),
        (KeyCode::Digit9, Attitude::NormalUp),
        (KeyCode::Digit0, Attitude::NormalDown),
        (KeyCode::End, Attitude::Horizon),
    ];
    for (k, a) in holds {
        let pressed = if k == KeyCode::Digit0 { taken.digit0 } else { keys.just_pressed(k) };
        if pressed && plain {
            flight.attitude = if flight.attitude == a { Attitude::Free } else { a };
            flight.kill_rotation = false;
            if flight.autopilot.is_some_and(|a| a.program == Program::RotateTo) {
                flight.autopilot = None;
            }
        }
    }
    if keys.just_pressed(KeyCode::KeyH) && plain {
        // ShipHoldAlt.
        flight.hold_altitude = match flight.hold_altitude {
            Some(_) => None,
            None => flight.info.altitude.is_finite().then_some(flight.info.altitude),
        };
    }
    // Target and reference body: the camera's selection.
    if keys.just_pressed(KeyCode::KeyT) && plain {
        flight.target = cam.selected;
        let name = cam.selected.map_or("none".to_string(), |o| data.catalog.display_name(o).to_string());
        notify(&mut flight, format!("Target: {name}"), now);
    }
    if taken.p {
        flight.ref_mode = match flight.ref_mode {
            RefMode::Nearest => RefMode::Influence,
            RefMode::Influence if cam.selected.is_some() => RefMode::Selected,
            _ => RefMode::Nearest,
        };
        if flight.ref_mode == RefMode::Selected {
            flight.ref_body = cam.selected;
        }
        let label = flight.ref_mode.label();
        notify(&mut flight, format!("Reference body: {label}"), now);
    }
    // Autopilot: C rotate to, Shift+G fly to, Alt+G warp to, G fly or warp.
    let program = if keys.just_pressed(KeyCode::KeyC) && plain {
        Some(Program::RotateTo)
    } else if keys.just_pressed(KeyCode::KeyG) && !ctrl {
        Some(if shift {
            Program::FlyTo
        } else if alt {
            Program::WarpTo
        } else {
            let eph = Ephemeris::new(&data.catalog);
            let d = flight.target.map_or(0.0, |t| eph.position(t, sim.jd).delta_m(ship_pos.0).length());
            autopilot::choose_goto(ship.design.can_warp(), d, ship.design.main_engines)
        })
    } else {
        None
    };
    if let Some(p) = program {
        let running = flight.autopilot.is_some_and(|a| a.program == p);
        start_program(&mut flight, if running { None } else { Some(p) }, now);
    }
    if keys.just_pressed(KeyCode::KeyV) && plain {
        flight.cam_mode = if flight.cam_mode >= n_chase { 0 } else { flight.cam_mode + 1 };
        flight.zoom = 1.0;
    }
    // Warp drive +/- (SE's ShipWarpDrivePlus / Minus, Alt+= / Alt+-; also PageUp / PageDown):
    // + engages the drive at its last level, then raises it; - lowers it and stops it at 0.
    let wmax = ship.design.warp_boost_log;
    if keys.just_pressed(KeyCode::PageUp) || (alt && keys.just_pressed(KeyCode::Equal)) {
        if !ship.design.can_warp() {
            notify(&mut flight, "No warp drive".to_string(), now);
        } else if !flight.warp_on {
            flight.warp_on = true;
            if flight.warp_cmd < 1.0 {
                flight.warp_cmd = wmax;
            }
        } else {
            flight.warp_cmd = (flight.warp_cmd + 1.0).min(wmax);
        }
    }
    if keys.just_pressed(KeyCode::PageDown) || (alt && keys.just_pressed(KeyCode::Minus)) {
        flight.warp_cmd = (flight.warp_cmd - 1.0).max(0.0);
        if flight.warp_cmd < 1.0 {
            flight.warp_on = false;
        }
    }
}

/// Ctrl+= / Ctrl+- are SE's hover engine keys (and the camera's): egui's keyboard zoom, on by
/// default, would scale the whole interface with them. Turned off once the context exists.
fn disable_egui_keyboard_zoom(mut egui: EguiContexts, mut done: Local<bool>) {
    if *done {
        return;
    }
    if let Ok(ctx) = egui.ctx_mut() {
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        *done = true;
    }
}

/// Keys SE uses in flight that other parts of the port bind globally (0 toggles the chart in
/// `browser.rs`, P resets the magnitude limit in `stars.rs`): taken from the input while flying.
#[derive(Resource, Default)]
pub(crate) struct FlightKeys {
    digit0: bool,
    p: bool,
}

fn take_flight_keys(hold: Res<FlightHold>, mut keys: ResMut<ButtonInput<KeyCode>>, mut taken: ResMut<FlightKeys>, mut egui: EguiContexts) {
    if !hold.0 || egui.ctx_mut().is_ok_and(|c| c.egui_wants_keyboard_input()) {
        return;
    }
    let mods = [KeyCode::ShiftLeft, KeyCode::ShiftRight, KeyCode::AltLeft, KeyCode::AltRight, KeyCode::ControlLeft, KeyCode::ControlRight];
    if !keys.any_pressed(mods) {
        taken.digit0 |= keys.clear_just_pressed(KeyCode::Digit0);
        taken.p |= keys.clear_just_pressed(KeyCode::KeyP);
    }
}

/// ShipStopWarpDrive (Alt+Z, SE's "Stop hyperdrive"): the drive off, and a Warp to target program with it (it would
/// engage the drive again).
fn stop_warp_drive(flight: &mut Flight) {
    flight.warp_on = false;
    if flight.autopilot.is_some_and(|a| a.program == Program::WarpTo) {
        flight.autopilot = None;
        flight.set_throttle(0.0);
    }
}

/// Ends the autopilot and every hold (leaving the pilot's seat, braking): nothing keeps driving
/// the engines or the warp drive it engaged.
fn stop_programs(flight: &mut Flight) {
    if let Some(a) = flight.autopilot.take() {
        if a.program != Program::RotateTo {
            flight.set_throttle(0.0);
        }
        if a.program == Program::WarpTo {
            flight.warp_on = false;
        }
    }
    flight.attitude = Attitude::Free;
    flight.kill_rotation = false;
    flight.sync_velocity = false;
    flight.hold_altitude = None;
}

fn notify(flight: &mut Flight, text: String, now: f64) {
    flight.info.notice = text;
    flight.info.notice_until = now + 3.0;
}

/// Starts an autopilot program at the target (`None` stops the running one); the holds give way.
fn start_program(flight: &mut Flight, program: Option<Program>, now: f64) {
    match program {
        Some(_) if flight.target.is_none() => notify(flight, "Select a target first (T)".to_string(), now),
        Some(p) => {
            flight.autopilot = Some(Autopilot::new(p));
            flight.attitude = Attitude::Free;
            flight.kill_rotation = false;
            flight.sync_velocity = false;
            notify(flight, format!("Autopilot: {}", p.label()), now);
        }
        None => {
            if let Some(a) = flight.autopilot.take() {
                if a.program == Program::WarpTo {
                    flight.warp_on = false;
                }
                notify(flight, "Autopilot off".to_string(), now);
            }
        }
    }
}

fn sync_hold(flight: Res<Flight>, mut hold: ResMut<FlightHold>) {
    if hold.0 != flight.active {
        hold.0 = flight.active;
    }
}

// ------------------------------------------------------------------------------------
// Loading
// ------------------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn finish_ship_loading(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut hull_mats: ResMut<Assets<HullMaterial>>,
    mut plume_mats: ResMut<Assets<PlumeMaterial>>,
    hull_defaults: Res<HullDefaults>,
    engine_fx: Res<EngineEffectSettings>,
    plume_mesh: Option<Res<PlumeMesh>>,
    mut loading: Query<(Entity, &mut ShipLoading, &mut Ship, &mut ShipVisuals)>,
    mut flight: ResMut<Flight>,
) {
    let Some(plume_mesh) = plume_mesh else { return };
    for (entity, mut task, mut ship, mut visuals) in &mut loading {
        let Some(result) = check_ready(&mut task.0) else { continue };
        commands.entity(entity).remove::<ShipLoading>();
        let Some(loaded) = result else {
            warn!("failed to build ship {}", ship.design.name);
            if flight.ship == Some(entity) {
                flight.active = false;
                flight.ship = None;
            }
            commands.entity(entity).despawn();
            continue;
        };
        ship.clearance = loaded.clearance;
        ship.radius = loaded.radius;
        let n_groups = loaded.groups.len();
        for g in loaded.groups {
            let mat = hull_mats.add(g.tex.into_material(&mut images, &hull_defaults, g.u));
            visuals.hull.push(mat.clone());
            commands.spawn((
                ChildOf(entity),
                Mesh3d(meshes.add(g.mesh)),
                MeshMaterial3d(mat),
                Transform::IDENTITY,
                Visibility::Inherited,
                NoFrustumCulling,
                RenderLayers::layer(warp::SHIP_LAYER),
            ));
        }
        for (i, spec) in loaded.plumes.iter().enumerate() {
            let tf = plume_box(spec.pos, spec.dir, spec.x_axis, spec.size);
            let draw = engine_type(&spec.kind).map(|kind| {
                let material = plume_mats.add(PlumeMaterial {
                    u: PlumeUniform { color: Vec4::ZERO, params: Vec4::new(kind as f32, 0.0, engine_fx.step, 0.0) },
                });
                let e = commands
                    .spawn((
                        ChildOf(entity),
                        Mesh3d(plume_mesh.0.clone()),
                        MeshMaterial3d(material.clone()),
                        tf,
                        Visibility::Hidden,
                        NoFrustumCulling,
                        RenderLayers::layer(warp::SHIP_LAYER),
                    ))
                    .id();
                (e, material)
            });
            visuals.plumes.push(PlumeInstance { draw, to_box: tf.compute_affine().inverse(), spec: spec.clone(), phase: effect_phase(i) });
        }
        info!(
            "ship {} built: {} meshes, {} vertices, {} plumes, {} modules unresolved",
            ship.design.name,
            n_groups,
            loaded.vertices,
            visuals.plumes.len(),
            loaded.modules_missing
        );
    }
}

// ------------------------------------------------------------------------------------
// Physics
// ------------------------------------------------------------------------------------

pub(crate) struct BodyInfo<'a> {
    pub(crate) obj: ObjectRef,
    pub(crate) pos: UPos,
    pub(crate) orient: DQuat,
    pub(crate) radius: f64,
    /// SE's ellipsoid the terrain is drawn on ([`SystemBody::shape`]).
    pub(crate) shape: DVec3,
    pub(crate) gm: f64,
    pub(crate) terrain: Option<&'a Terrain>,
}

impl BodyInfo<'_> {
    /// A body-frame point of the ellipsoid on the sphere the terrain is built on, as [`SystemBody::from_shape`].
    pub(crate) fn from_shape(&self, p: DVec3) -> DVec3 {
        p / self.shape
    }
}

pub(crate) fn body_mass(data: &SeData, obj: ObjectRef, radius: f64) -> f64 {
    let m = match obj {
        ObjectRef::Body(i) => data.catalog.bodies.get(i as usize).map(se_core::liquid::physical_mass_kg).unwrap_or(0.0),
        ObjectRef::Star(i) => data.catalog.stars.get(i as usize).map(|s| s.mass_kg).unwrap_or(0.0),
        _ => 0.0,
    };
    if m > 0.0 { m } else { 4.0 / 3.0 * std::f64::consts::PI * radius.powi(3) * DEFAULT_DENSITY }
}

/// A system body's mass now: a `throw::BodyOverrides` entry's while one is set, else [`body_mass`] (none while gone).
pub(crate) fn body_mass_now(data: &SeData, overrides: &crate::throw::BodyOverrides, b: &SystemBody) -> f64 {
    match overrides.get(b.obj) {
        Some(o) if o.gone => 0.0,
        Some(o) => o.mass_kg,
        None => body_mass(data, b.obj, b.radius_m),
    }
}

/// Gravitational acceleration at `pos` summed over `bodies` (m/s^2).
pub(crate) fn gravity_at(bodies: &[BodyInfo], pos: UPos) -> DVec3 {
    let mut a = DVec3::ZERO;
    for b in bodies {
        let r = b.pos.delta_m(pos);
        let d = r.length();
        if d <= 0.0 {
            continue;
        }
        // Inside the body the field falls off linearly (uniform density).
        let d_eff = d.max(b.radius);
        a += r * (b.gm / (d_eff * d_eff * d_eff));
    }
    a
}

#[allow(clippy::too_many_arguments)]
fn ship_physics(
    time: Res<Time>,
    tick: Res<PhysicsTick>,
    sim: Res<SimTime>,
    data: Res<SeData>,
    mut flight: ResMut<Flight>,
    mut air: ResMut<AirCache>,
    body_q: Query<(&SystemBody, Option<&Terrain>)>,
    overrides: Res<crate::throw::BodyOverrides>,
    mut ships: Query<(&mut Ship, &mut UPosition, &mut UOrientation)>,
    mut sb: ResMut<crate::sandbox::Sandbox>,
) {
    let Some(entity) = flight.ship else { return };
    let Ok((mut ship, mut upos, mut urot)) = ships.get_mut(entity) else { return };
    let dt = time.delta_secs_f64().min(0.1);
    if dt <= 0.0 {
        return;
    }
    // Ship time follows simulated time (up to 10x), or real time while the clock is paused.
    let ship_dt = if sim.paused { dt } else { dt * sim.rate.abs().clamp(0.01, 10.0) };
    let design = ship.design.clone();
    let eph = Ephemeris::new(&data.catalog);
    let now = time.elapsed_secs_f64();
    let ang_vel0 = ship.ang_vel;

    let infos: Vec<BodyInfo> = body_q
        .iter()
        .filter(|(b, _)| !b.gone)
        .map(|(b, terrain)| BodyInfo {
            obj: b.obj,
            pos: b.pos,
            orient: b.orient,
            radius: b.radius_m,
            shape: b.shape,
            gm: G * body_mass_now(&data, &overrides, b),
            terrain,
        })
        .collect();
    // The ship's steps cover `ship_dt` of the frame's simulated time; over the rest (above 10x,
    // backwards, or none while paused) it goes with the frame it is at rest in, so the bodies
    // neither leave it behind nor stop for it.
    let sim_dt = if sim.paused { 0.0 } else { time.delta_secs_f64() * sim.rate };
    if ship.landed.is_none() && sim_dt != ship_dt {
        let p = upos.0;
        if let Some(b) = reference_body(&infos, flight.ref_mode, flight.ref_body, p).or_else(|| nearest_body(&infos, p)) {
            let m = FrameMotion::of(&eph, b.obj, b.pos, sim.jd, -sim_dt, -ship_dt);
            let (pos, vel, rot) = carry_with_frame(&m, b.radius, p, ship.vel, urot.0);
            (upos.0, ship.vel, urot.0) = (pos, vel, rot);
        }
    }
    let (nearest, _, _, altitude) = nearest_state(&infos, &eph, &sim, &data, upos.0);
    let refb = reference_body(&infos, flight.ref_mode, flight.ref_body, upos.0).or(nearest);
    let ref_vel = refb.map_or(DVec3::ZERO, |b| reference_velocity(&eph, b.obj, b.pos, b.radius, upos.0, &sim));

    // Engine accelerations.
    let retro_a = if design.retro_engines > 0.0 {
        design.retro_engines
    } else if design.corr_engines > 0.0 {
        design.corr_engines
    } else {
        design.main_engines * 0.2
    };
    let corr_a = if design.corr_engines > 0.0 { design.corr_engines } else { design.main_engines * 0.05 };
    let up_a = if design.hover_engines > 0.0 { design.hover_engines } else { corr_a };
    // A program's upward push goes to the hover engines when the design has them (`up_a`), on
    // top of the pilot's hover command; the thrusters (ShipMove*) push with `corr_a`.
    let mut hover_prog = 0.0f64;
    let route_up = |rcs: &mut DVec3, hover: &mut f64| {
        if design.hover_engines > 0.0 && rcs.y > 0.0 {
            *hover = hover.max(rcs.y);
            rcs.y = 0.0;
        }
    };

    // --- Autopilot and attitude holds ---------------------------------------------------------
    let mut input = flight.input;
    let mut attitude: Option<DQuat> = None;
    let mut ap_out = autopilot::ProgramOutput::default();
    let target = flight.target.map(|t| {
        let b = infos.iter().find(|b| b.obj == t);
        let pos = b.map_or_else(|| eph.position(t, sim.jd), |b| b.pos);
        let radius = b.map_or_else(|| eph.radius_m(t), |b| b.radius);
        (t, pos.delta_m(upos.0), ship.vel - body_velocity(&eph, t, &sim), radius)
    });
    flight.info.target = flight.target.map_or(String::new(), |t| data.catalog.display_name(t).to_string());
    flight.info.target_distance = target.map_or(f64::NAN, |t| t.1.length());
    if !flight.active {
        // Programs run only while the ship is piloted (the Ships window's Leave, `flight off`).
        stop_programs(&mut flight);
    }
    match (flight.autopilot, target) {
        (Some(mut ap), Some((_, to_target, rel_vel, radius))) => {
            let i = ProgramInput {
                orient: urot.0,
                to_target,
                rel_vel,
                gravity: if flight.gravity { gravity_at(&infos, upos.0) } else { DVec3::ZERO },
                stop_distance: (radius * autopilot::STOP_RADII).max(design.length_m * 20.0),
                main: design.main_engines,
                retro: design.retro_engines.max(0.0),
                corr: corr_a,
                up: up_a,
                can_warp: design.can_warp(),
                flip_time: autopilot::flip_time(design.turn_engines, MAX_TURN_RATE),
                warp: ship.warp,
                dt: ship_dt,
            };
            let before = ap.stage;
            ap_out = autopilot::run_program(&mut ap, &i);
            attitude = ap_out.attitude;
            if ap.stage != before {
                info!("autopilot {}: {} at {} from the target", ap.program.label(), ap.stage.label(), format_distance(to_target.length()));
            }
            if ap_out.done {
                info!("autopilot {} done at {} from the target", ap.program.label(), format_distance(to_target.length()));
                flight.autopilot = None;
                if ap.program != Program::RotateTo {
                    // Arrived: match the frame of the body there. (A turn leaves a warp the pilot
                    // engaged alone.)
                    flight.warp_on = false;
                    flight.sync_velocity = true;
                    flight.set_throttle(0.0);
                }
                notify(&mut flight, format!("{}: done", ap.program.label()), now);
            } else {
                flight.autopilot = Some(ap);
                if ap.program != Program::RotateTo {
                    flight.set_throttle(ap_out.throttle);
                    flight.warp_on = ap_out.warp_on;
                    if ap_out.warp_on && flight.warp_cmd < 1.0 {
                        flight.warp_cmd = design.warp_boost_log;
                    }
                    let mut rcs = ap_out.rcs;
                    route_up(&mut rcs, &mut hover_prog);
                    input.rcs = (input.rcs + rcs).clamp(DVec3::splat(-1.0), DVec3::ONE);
                }
            }
        }
        (Some(_), None) => {
            flight.autopilot = None;
            flight.warp_on = false;
        }
        _ => {}
    }
    if attitude.is_none() && flight.attitude != Attitude::Free {
        if let Some(b) = refb {
            attitude = autopilot::attitude_rotation(flight.attitude, urot.0, upos.0.delta_m(b.pos), ship.vel - ref_vel);
        }
    }

    // --- Air ---------------------------------------------------------------------------------
    // The nearest body whose atmosphere the ship is in (SE: planet with air, altitude under its
    // height, the Physics key Aero).
    let aero_body = nearest.filter(|_| flight.aero && ship.landed.is_none()).and_then(|b| {
        let top = b.terrain.and_then(|t| t.atmosphere.as_ref()).map(|a| a.top_radius_m(b.radius) - b.radius);
        let p = air.get(&data, &eph, sim.jd, b.obj, b.radius, top)?;
        (altitude < p.height_m).then(|| {
            let ground = upos.0.delta_m(b.pos).length() - b.radius - altitude;
            (b, p, body_velocity(&eph, b.obj, &sim), body_spin(&eph, b.obj, &sim), ground)
        })
    });
    let aero_at = |pos: UPos, vel: DVec3, rot: DQuat, w: DVec3| {
        let (b, p, bv, spin, ground) = aero_body?;
        let rel = pos.delta_m(b.pos);
        let st = p.state(rel.length() - b.radius - ground);
        let v_air = rot.inverse() * (vel - bv - spin.cross(rel));
        let o = aero_step(&AeroInput {
            model: design.aero,
            length_m: design.length_m,
            mass_kg: design.mass_kg,
            v_air,
            w_se: -w,
            density: st.density,
            sound_speed: st.sound_speed,
            controls: DVec3::ZERO,
        });
        Some((o, st, v_air.length()))
    };
    let aero0 = aero_at(upos.0, ship.vel, urot.0, ship.ang_vel);

    // --- Rotation ------------------------------------------------------------------------
    let alpha = design.turn_engines.max(1e-6) * if input.boost_turn { 10.0 } else { 1.0 };
    let cmd = input.turn;
    if ship.landed.is_none() {
        let mut w = ship.ang_vel;
        if let Some((o, ..)) = aero0 {
            // SE's angular state is the negated physical rate.
            w -= o.ang_accel_se * ship_dt;
        }
        if let Some(t) = attitude {
            // A program turns the ship; the player's turn commands are ignored meanwhile.
            let w0 = w;
            let (nw, _) = autopilot::steer(urot.0, t, w, design.turn_engines.max(1e-6), MAX_TURN_RATE, ship_dt);
            w = nw;
            input.turn = ((nw - w0) / (design.turn_engines.max(1e-6) * ship_dt)).clamp(DVec3::splat(-1.0), DVec3::ONE);
        } else if flight.kill_rotation {
            // ShipStopRotation (FUN_140539700): brake the rotation at the turn engines' rate.
            let step = alpha * ship_dt;
            w = if w.length() <= step { DVec3::ZERO } else { w - w.normalize() * step };
            input.turn = DVec3::from_array(w.to_array().map(|x| if x.abs() > 1e-9 { -x.signum() } else { 0.0 }));
            if w == DVec3::ZERO {
                flight.kill_rotation = false;
            }
        } else {
            // Mouse movement is an impulse of angular velocity (pitch up when moving up).
            w.x += -input.mouse.y * MOUSE_TURN_GAIN * design.turn_engines * if input.boost_turn { 10.0 } else { 1.0 };
            w.y += -input.mouse.x * MOUSE_TURN_GAIN * design.turn_engines * if input.boost_turn { 10.0 } else { 1.0 };
            for k in 0..3 {
                let c = cmd[k];
                if c != 0.0 {
                    w[k] += c * alpha * ship_dt;
                } else if flight.assist {
                    let step = alpha * ship_dt;
                    w[k] = if w[k].abs() <= step { 0.0 } else { w[k] - step * w[k].signum() };
                }
            }
        }
        for k in 0..3 {
            w[k] = w[k].clamp(-MAX_TURN_RATE, MAX_TURN_RATE);
        }
        ship.ang_vel = w;
        if w != DVec3::ZERO {
            urot.0 = (urot.0 * DQuat::from_scaled_axis(w * ship_dt)).normalize();
        }
    } else {
        ship.ang_vel = DVec3::ZERO;
    }

    // --- Hold altitude (H) ---------------------------------------------------------------------
    if let (Some(h0), Some(b)) = (flight.hold_altitude, refb) {
        // Vertical speed towards the held altitude, gravity compensated, with the hover engines
        // or RCS (and the main engines when the nose points up or down). Altitude, vertical and
        // velocity frame all of the reference body, as the held altitude (the HUD's).
        let up = upos.0.delta_m(b.pos).normalize_or(DVec3::Y);
        let vz = (ship.vel - ref_vel).dot(up);
        let vz_want = hold_climb_rate(h0, body_altitude(b, upos.0));
        let g_up = if flight.gravity { gravity_at(&infos, upos.0).dot(up) } else { 0.0 };
        let a_up = (vz_want - vz) - g_up;
        let l = urot.0.inverse() * (up * a_up);
        let mut rcs = DVec3::new(0.0, (l.y / if l.y > 0.0 { up_a } else { corr_a }).clamp(-1.0, 1.0), 0.0);
        route_up(&mut rcs, &mut hover_prog);
        input.rcs.y = (input.rcs.y + rcs.y).clamp(-1.0, 1.0);
        if (urot.0 * DVec3::NEG_Z).dot(up).abs() > 0.7 {
            flight.set_throttle(if l.z <= 0.0 { (-l.z / design.main_engines.max(1e-6)).min(1.0) } else { -(l.z / retro_a).min(1.0) });
        }
    }

    // --- Thrust ----------------------------------------------------------------------------
    // Each engine group spools towards its command (FUN_140523240), then the main engines push
    // forward (-z), the retro engines back, the hover engines up; the thrusters (ShipMove*: x
    // right, y up, z forward) with the correction engines.
    let step = ENGINE_SPOOL * ship_dt;
    let spool = |level: &mut f64, cmd: f64| *level += (cmd.clamp(0.0, 1.0) - *level).clamp(-step, step);
    spool(&mut ship.main, flight.main_cmd);
    spool(&mut ship.retro, flight.retro_cmd);
    spool(&mut ship.hover, flight.hover_cmd.max(hover_prog));
    let a_local = DVec3::new(
        input.rcs.x * corr_a,
        input.rcs.y * corr_a + ship.hover * design.hover_engines.max(0.0),
        -ship.main * design.main_engines + ship.retro * retro_a - input.rcs.z * corr_a,
    );
    let mut a_thrust = urot.0 * a_local;

    // --- Pinned to the ground -----------------------------------------------------------
    let mut pos = upos.0;
    let mut vel = ship.vel;
    let mut skip_integration = false;
    if let Some(l) = ship.landed {
        match infos.iter().find(|b| b.obj == l.body) {
            Some(b) => {
                // The ground under the ship may be refined (or fall away) as terrain loads.
                let mut kept = l;
                // A ship resting on the sea follows both crests and
                // troughs. Terrain's drop tolerance would leave it
                // suspended after every passing crest.
                let support = crate::ocean::vehicles::support(b.radius, b.shape, b.terrain, l.local_pos);
                let on_ground = if let Some(s) = support.filter(|s| s.afloat && flight.collisions) {
                    kept.local_pos = l.local_pos.normalize_or(DVec3::Y) * (s.radial + ship.clearance);
                    kept.level = Some(s.level);
                    true
                } else {
                    let ground = support.map_or_else(|| ground_on(b.radius, b.shape, b.terrain, l.local_pos), |s| s.ground());
                    settle_landed(&mut kept, ground, ship.clearance, flight.collisions)
                };
                ship.landed = on_ground.then_some(kept);
                pos = b.pos.offset_m(b.orient * kept.local_pos);
                urot.0 = (b.orient * l.local_rot).normalize();
                let rel = pos.delta_m(b.pos);
                vel = body_velocity(&eph, b.obj, &sim) + body_spin(&eph, b.obj, &sim).cross(rel);
                let up = rel.normalize_or(DVec3::Y);
                let g_up = if flight.gravity { gravity_at(&infos, pos).dot(up) } else { 0.0 };
                a_thrust = urot.0 * a_local;
                if a_thrust.dot(up) > -g_up.min(0.0) + 0.5 && a_thrust.dot(up) > 0.0 {
                    ship.landed = None;
                } else {
                    skip_integration = ship.landed.is_some();
                }
            }
            // Its system is not loaded (the camera went to another): it stays where it stands.
            None => match body_frame_at(&data, &eph, l.body, sim.jd) {
                Some((bp, bq)) => {
                    pos = bp.offset_m(bq * l.local_pos);
                    urot.0 = (bq * l.local_rot).normalize();
                    vel = body_velocity(&eph, l.body, &sim) + body_spin(&eph, l.body, &sim).cross(bq * l.local_pos);
                    skip_integration = true;
                }
                None => ship.landed = None,
            },
        }
    }

    // --- Warp boost ---------------------------------------------------------------------------
    // The warp multiplies the velocity relative to the reference frame, or to the target while
    // the autopilot warps there.
    let warp_frame = match (flight.autopilot, target) {
        (Some(a), Some((t, ..))) if a.program == Program::WarpTo => body_velocity(&eph, t, &sim),
        _ => blend_frames(infos.iter().map(|b| {
            let alt = upos.0.delta_m(b.pos).length() - b.radius;
            // Only bodies within 100 radii have a frame velocity (and are worth an ephemeris lookup).
            let v = if frame_terms(alt, b.radius).1 > 0.0 {
                reference_velocity(&eph, b.obj, b.pos, b.radius, upos.0, &sim)
            } else {
                DVec3::ZERO
            };
            (alt, b.radius, v)
        })),
    };
    let speed = (vel - ref_vel).length().max((vel - warp_frame).length());
    let wmax = design.warp_boost_log;
    let mut warp_target = if flight.warp_on && design.can_warp() { flight.warp_cmd.min(wmax) } else { 0.0 };
    if flight.autopilot.is_some_and(|a| a.program == Program::WarpTo) {
        warp_target = warp_target.min(ap_out.warp_limit);
    }
    if warp_target > 0.0 && altitude.is_finite() {
        // The executable keeps the warp from crossing the remaining altitude in under two frames.
        let radius = nearest.map(|b| b.radius).unwrap_or(1.0);
        if altitude < 0.01 * radius {
            warp_target = 0.0;
        } else if speed > 1e-6 {
            let t_cross = altitude / (speed * 10f64.powf(warp_target));
            if t_cross < 2.0 * ship_dt {
                warp_target = (altitude / (speed * 2.0 * ship_dt)).log10().clamp(0.0, warp_target);
            }
        }
    }
    let step = WARP_RATE * ship_dt;
    ship.warp += (warp_target - ship.warp).clamp(-step, step);
    if ship.warp < 1e-3 && warp_target == 0.0 {
        ship.warp = 0.0;
    }
    // The boost exponent times the field efficiency (FUN_140537060): flying sideways, the warp fails.
    let efficiency = warp::field_efficiency(vel - warp_frame, urot.0 * DVec3::Z);
    let mut boost = 10f64.powf(ship.warp * efficiency);
    if boost > 1.0 && altitude.is_finite() && speed > 1e-9 {
        // Never step more than half the remaining altitude, however far the boost still has to ramp down.
        boost = boost.min((altitude.max(0.0) / (2.0 * speed * ship_dt)).max(1.0));
    }
    if flight.autopilot.is_some_and(|a| a.program == Program::WarpTo) {
        // The same for the distance left to the autopilot's stop point.
        boost = boost.min(10f64.powf(ap_out.warp_limit.max(0.0)));
    }

    // --- Integration -----------------------------------------------------------------------------
    let sync = flight.sync_velocity;
    let start = pos;
    let mut aero_accel = DVec3::ZERO;
    if !skip_integration {
        // Steps no longer than SE's PhysicsTick times the ship's time rate.
        let rate = ship_dt / dt;
        let n = ((ship_dt / (tick.0 * rate)).ceil() as usize).clamp(1, 64);
        let h = ship_dt / n as f64;
        for _ in 0..n {
            let mut a = a_thrust;
            if flight.gravity {
                a += gravity_at(&infos, pos);
            }
            if boost <= 1.0 {
                if let Some((o, _, v_air)) = aero_at(pos, vel, urot.0, ship.ang_vel) {
                    // Drag never reverses the air velocity within a step.
                    let mut aa = urot.0 * o.accel;
                    if aa.length() * h > 0.5 * v_air {
                        aa *= 0.5 * v_air / (aa.length() * h);
                    }
                    aero_accel = aa;
                    a += aa;
                }
            }
            if sync {
                let vr = vel - ref_vel;
                let s = vr.length();
                let cap = retro_a.max(corr_a).max(design.main_engines * 0.5);
                if s > 0.0 {
                    let want = (s / h).min(cap);
                    a -= vr / s * want;
                }
            }
            vel += a * h;
            if ship.warp == 0.0 && !flight.ftl && vel.length() > SPEED_OF_LIGHT {
                vel *= SPEED_OF_LIGHT / vel.length();
            }
            pos = pos.offset_m((warp_frame + (vel - warp_frame) * boost) * h);
        }
    }
    if flight.sync_velocity && (vel - ref_vel).length() < 0.05 {
        flight.sync_velocity = false;
    }

    // The water needs the incoming speed, before a crash takes it out.
    // Subtract translation and spin over this integration interval only.
    // A warp, a parked ship or a cheat with collisions off leaves no trail.
    if !skip_integration && flight.collisions && boost <= 1.
        && let Some((b, t)) = body_q.iter().find_map(|(b, t)| {
            let t = t?;
            (!b.gone && t.sea.is_some()).then_some((b, t))
        }) {
        let rel = pos.delta_m(b.pos);
        let turn = b.orient.inverse();
        let drift = body_velocity(&eph, b.obj, &sim) + body_spin(&eph, b.obj, &sim).cross(rel);
        let hull = |p: DVec3| p - p.normalize_or(DVec3::Y) * ship.clearance;
        let to = hull(turn * rel);
        let pass = crate::ocean::vehicles::Pass {
            from: hull(turn * (rel - pos.delta_m(start) + drift * ship_dt)), to,
            velocity: turn * (vel - drift), mass_kg: design.mass_kg as f32,
            radius_m: (0.15 * design.length_m).clamp(0.2, 100.) as f32,
        };
        let stopped = crate::ocean::sample(b, t, to).is_some_and(|s| s.depth_m >= 0.);
        pass.sweep(b, t, stopped, &mut sb.water_events);
    }

    // --- Ground contact -----------------------------------------------------------------------------
    let mut notice: Option<String> = None;
    if flight.collisions && ship.landed.is_none() {
        for b in &infos {
            let rel = pos.delta_m(b.pos);
            let d = rel.length();
            let top = b.terrain.map_or(b.radius, |t| t.top_radius().max(b.radius)) * b.shape.max_element().max(1.0);
            if d > top * 1.2 + 20_000.0 + ship.clearance || d <= 0.0 {
                continue;
            }
            let (ground_r, level) = ground_radius_local(b, b.orient.inverse() * rel);
            let min_r = ground_r + ship.clearance;
            if d >= min_r {
                continue;
            }
            let up = rel / d;
            pos = b.pos.offset_m(up * min_r);
            let rel = up * min_r;
            let surf_vel = body_velocity(&eph, b.obj, &sim) + body_spin(&eph, b.obj, &sim).cross(rel);
            let mut v_rel = vel - surf_vel;
            let vn = v_rel.dot(up);
            if vn < 0.0 {
                if -vn >= CRASH_SPEED {
                    notice = Some(format!("CRASH: impact at {}", format_speed(-vn)));
                    // Without invulnerability (SE's God cheat off) the crash destroys the ship.
                    flight.wrecked |= !flight.god;
                }
                v_rel -= up * vn;
            }
            v_rel *= (-3.0 * ship_dt).exp();
            let lifting = a_thrust.dot(up) > 0.5;
            vel = surf_vel + v_rel;
            if v_rel.length() < 0.5 && !lifting {
                vel = surf_vel;
                ship.landed = Some(Landed {
                    body: b.obj,
                    local_pos: b.orient.inverse() * rel,
                    local_rot: b.orient.inverse() * urot.0,
                    level,
                });
                notice = notice.or(Some("Landed".to_string()));
            }
            break;
        }
    }

    ship.vel = vel;
    upos.0 = pos;
    flight.input.rcs = input.rcs;
    flight.input.turn = input.turn;

    // --- HUD numbers -------------------------------------------------------------------------------
    // Recomputed at the final position: the bodies have moved since the start of the frame.
    let (_, _, near_name, altitude_end) = nearest_state(&infos, &eph, &sim, &data, pos);
    let refb_end = reference_body(&infos, flight.ref_mode, flight.ref_body, pos).or(nearest);
    let ref_vel_end = refb_end.map_or(DVec3::ZERO, |b| reference_velocity(&eph, b.obj, b.pos, b.radius, pos, &sim));
    let speed_rel = (vel - ref_vel_end).length();
    let g_vec = gravity_at(&infos, pos);
    flight.info.speed_rel = speed_rel;
    flight.info.warp_vel = vel - warp_frame;
    flight.info.speed_eff = speed_rel * boost;
    flight.info.nearest = refb_end.map_or(near_name, |b| data.catalog.display_name(b.obj).to_string());
    flight.info.altitude = refb_end.map_or(altitude_end, |b| body_altitude(b, pos));
    flight.info.g = g_vec.length();
    flight.info.aero = match aero0 {
        Some((o, st, v_air)) => AeroInfo {
            active: true,
            air_speed: v_air,
            mach: o.mach,
            q: o.q,
            alpha: o.alpha,
            beta: o.beta,
            accel: aero_accel.length(),
            density: st.density,
            sound_speed: st.sound_speed,
        },
        None => AeroInfo::default(),
    };
    // SE's ship panel and the HUD's pointers, in the reference body's frame.
    let mut panel = hud::PanelInfo::default();
    if let Some(b) = refb_end {
        let r = pos.delta_m(b.pos);
        let body_v = body_velocity(&eph, b.obj, &sim);
        let spin = body_spin(&eph, b.obj, &sim);
        let atmo = b.terrain.and_then(|t| t.atmosphere.as_ref()).map(|a| a.top_radius_m(b.radius) - b.radius);
        let axis = b.orient * DVec3::Y;
        panel.body_rows(r, vel, body_v, body_v + spin.cross(r), b.gm, axis, b.radius, atmo, design.length_m);
    }
    let non_grav = a_thrust + aero_accel;
    panel.grav = g_vec.length();
    panel.thrust = a_thrust.length();
    panel.total = (non_grav + if flight.gravity { g_vec } else { DVec3::ZERO }).length();
    panel.g_force = non_grav.length() / hud::G0;
    panel.ang_vel = ship.ang_vel.length();
    panel.ang_accel = (ship.ang_vel - ang_vel0).length() / ship_dt;
    panel.boost = boost;
    panel.efficiency = efficiency;
    panel.boost_cmd = if flight.warp_on { 10f64.powf(flight.warp_cmd.min(wmax)) } else { 1.0 };
    panel.arrival = (flight.info.target_distance.is_finite() && speed_rel * boost > 0.0).then(|| flight.info.target_distance / (speed_rel * boost));
    panel.nose = urot.0 * DVec3::NEG_Z;
    panel.ref_vel = vel - ref_vel_end;
    panel.to_target = target.map(|t| t.1);
    panel.target_vel = target.map_or(DVec3::ZERO, |t| t.2);
    panel.warp_vel = vel - warp_frame;
    flight.info.panel = panel;
    if let Some(n) = notice {
        flight.info.notice = n;
        flight.info.notice_until = now + 4.0;
    } else if ship.landed.is_some() && flight.info.notice_until < now {
        flight.info.notice = "Landed".to_string();
        flight.info.notice_until = now + 0.5;
    }
}

/// Ships nobody flies hold station: a landed one stays where it stands on its body, any other
/// keeps its place relative to the body with the nearest surface when it was left (turning with it
/// within two radii, as the frame the warp uses), rebuilt from the body every frame so it follows
/// the body at any time rate (SE goes on simulating them; not ported). Engines and warp off.
fn park_ships(
    sim: Res<SimTime>,
    data: Res<SeData>,
    flight: Res<Flight>,
    body_q: Query<&SystemBody>,
    mut ships: Query<(Entity, &mut Ship, &mut UPosition, &mut UOrientation)>,
) {
    let eph = Ephemeris::new(&data.catalog);
    // Where a body is and how it is turned: as its entity has it, or from the ephemeris while its
    // system is not loaded (the camera went to another one).
    let frame_of = |obj: ObjectRef| {
        body_q.iter().find(|b| b.obj == obj).map(|b| (b.pos, b.orient)).or_else(|| body_frame_at(&data, &eph, obj, sim.jd))
    };
    for (e, mut ship, mut upos, mut urot) in &mut ships {
        if flight.ship == Some(e) {
            if ship.parked.is_some() {
                ship.parked = None;
            }
            continue;
        }
        (ship.main, ship.retro, ship.hover, ship.warp, ship.ang_vel) = (0.0, 0.0, 0.0, 0.0, DVec3::ZERO);
        if let Some(l) = ship.landed {
            if let Some((bp, bq)) = frame_of(l.body) {
                let rel = bq * l.local_pos;
                upos.0 = bp.offset_m(rel);
                urot.0 = (bq * l.local_rot).normalize();
                ship.vel = body_velocity(&eph, l.body, &sim) + body_spin(&eph, l.body, &sim).cross(rel);
                continue;
            }
            ship.landed = None;
        }
        let place = ship.parked.and_then(|pk| frame_of(pk.body).map(|f| (pk, f)));
        let (pk, (bp, bq)) = match place {
            Some(x) => x,
            None => {
                let p = upos.0;
                let Some(b) = body_q
                    .iter()
                    .min_by(|a, b| (a.pos.delta_m(p).length() - a.radius_m).total_cmp(&(b.pos.delta_m(p).length() - b.radius_m)))
                else {
                    continue;
                };
                let rel = p.delta_m(b.pos);
                let turning = rel.length() - b.radius_m < 2.0 * b.radius_m;
                let frame = if turning { b.orient } else { DQuat::IDENTITY };
                let pk = Parked { body: b.obj, local_pos: frame.inverse() * rel, local_rot: frame.inverse() * urot.0, turning };
                ship.parked = Some(pk);
                (pk, (b.pos, b.orient))
            }
        };
        let frame = if pk.turning { bq } else { DQuat::IDENTITY };
        upos.0 = bp.offset_m(frame * pk.local_pos);
        urot.0 = (frame * pk.local_rot).normalize();
        let spin = if pk.turning { body_spin(&eph, pk.body, &sim).cross(frame * pk.local_pos) } else { DVec3::ZERO };
        ship.vel = body_velocity(&eph, pk.body, &sim) + spin;
    }
}

/// The reference body for `mode` (SE's ShipSelectRefBody): the nearest surface, the strongest
/// gravity, or the picked body when it is in the system.
fn reference_body<'a>(infos: &'a [BodyInfo<'a>], mode: RefMode, picked: Option<ObjectRef>, pos: UPos) -> Option<&'a BodyInfo<'a>> {
    match mode {
        RefMode::Nearest => None,
        RefMode::Influence => infos.iter().max_by(|a, b| {
            let g = |x: &BodyInfo| x.gm / pos.delta_m(x.pos).length_squared().max(1.0);
            g(a).total_cmp(&g(b))
        }),
        RefMode::Selected => picked.and_then(|o| infos.iter().find(|b| b.obj == o)),
    }
}

/// The body with the nearest surface to `pos`, the velocity of the frame the ship is at rest
/// in there, its name, and the altitude above its (terrain) surface.
fn nearest_state<'a>(
    infos: &'a [BodyInfo<'a>],
    eph: &Ephemeris,
    sim: &SimTime,
    data: &SeData,
    pos: UPos,
) -> (Option<&'a BodyInfo<'a>>, DVec3, String, f64) {
    let nearest = nearest_body(infos, pos);
    match nearest {
        Some(b) => {
            let altitude = body_altitude(b, pos);
            (
                nearest,
                reference_velocity(eph, b.obj, b.pos, b.radius, pos, sim),
                data.catalog.display_name(b.obj).to_string(),
                altitude,
            )
        }
        None => (None, DVec3::ZERO, String::new(), f64::INFINITY),
    }
}

/// The body with the nearest (reference sphere) surface to `pos`.
fn nearest_body<'a>(infos: &'a [BodyInfo<'a>], pos: UPos) -> Option<&'a BodyInfo<'a>> {
    infos
        .iter()
        .min_by(|a, b| (a.pos.delta_m(pos).length() - a.radius).total_cmp(&(b.pos.delta_m(pos).length() - b.radius)))
}

/// Altitude of `pos` over the (terrain) surface of `b`.
fn body_altitude(b: &BodyInfo, pos: UPos) -> f64 {
    let rel = pos.delta_m(b.pos);
    rel.length() - surface_radius(b, rel)
}

/// Vertical speed (m/s) Hold altitude asks for at altitude `h` to come back to `h0`.
fn hold_climb_rate(h0: f64, h: f64) -> f64 {
    ((h0 - h) * 0.5).clamp(-100.0, 100.0)
}

/// Distance from the centre of `b` to its rendered surface along `rel` (universe axes).
fn surface_radius(b: &BodyInfo, rel: DVec3) -> f64 {
    surface_radius_local(b, b.orient.inverse() * rel)
}

/// The same along `local` in the body's axes: the terrain is built on a sphere and drawn on SE's
/// ellipsoid (as `keep_camera_above_ground`), so the sphere's direction drawn along `local` and
/// how far out along it the ellipsoid lies relative to the sphere.
fn surface_radius_local(b: &BodyInfo, local: DVec3) -> f64 {
    surface_radius_on(b.radius, b.shape, b.terrain, local)
}

fn surface_radius_on(radius: f64, shape: DVec3, terrain: Option<&Terrain>, local: DVec3) -> f64 {
    flight_ground(radius, shape, terrain, local).0
}

/// [`surface_radius_local`] and the level of the terrain node the ground comes from, `None` on the
/// bare ellipsoid (no terrain, or none loaded there).
fn ground_radius_local(b: &BodyInfo, local: DVec3) -> (f64, Option<u8>) {
    flight_ground(b.radius, b.shape, b.terrain, local)
}

/// Controllers sample individual waves. Navigation, landing and acoustic
/// queries can use the smoother tidal surface from `ground_on`.
pub(crate) fn flight_ground(radius: f64, shape: DVec3, terrain: Option<&Terrain>, local: DVec3) -> (f64, Option<u8>) {
    crate::ocean::vehicles::support(radius, shape, terrain, local)
        .map_or_else(|| ground_on(radius, shape, terrain, local), |s| s.ground())
}

pub(crate) fn ground_on(radius: f64, shape: DVec3, terrain: Option<&Terrain>, local: DVec3) -> (f64, Option<u8>) {
    let Some(dir) = (local / shape).try_normalize() else { return (radius, None) };
    let k = (dir * shape).length();
    let s = terrain.and_then(|t| t.surface_sample(dir).map(|s| (s, t.radius)));
    // The terrain's heights are at the body's catalog radius (`Terrain::radius`): a body drawn at another
    // (`throw::BodyOverrides`) has them scaled with it.
    ((radius + s.map_or(0.0, |(s, catalog_r)| s.0 * (radius / catalog_r))) * k, s.map(|(s, _)| s.1))
}

/// A landed ship on the ground now under it (`ground`: radius and node level, as
/// [`ground_radius_local`]): lifted onto ground that rises, off the ground (`false`) where it falls
/// away more than 2 m, but only for ground at least as fine as the one it stands on. Coarser or
/// missing terrain (the camera went away, its nodes not loaded yet) leaves it where it is.
fn settle_landed(l: &mut Landed, ground: (f64, Option<u8>), clearance: f64, collisions: bool) -> bool {
    let (ground_r, level) = ground;
    let d = l.local_pos.length();
    if d <= 0.0 || level < l.level {
        return true;
    }
    l.level = level;
    let min_r = ground_r + clearance;
    if d < min_r {
        l.local_pos *= min_r / d;
    } else if d > min_r + 2.0 && collisions {
        return false;
    }
    true
}

// ------------------------------------------------------------------------------------
// Camera
// ------------------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn ship_camera(
    flight: Res<Flight>,
    ships: Query<(&Ship, &UPosition, &UOrientation)>,
    bodies: Query<(&SystemBody, &Terrain)>,
    mut cam: ResMut<FlyCamera>,
) {
    if !flight.active || flight.remote {
        return;
    }
    let Some((ship, pos, rot)) = flight.ship.and_then(|e| ships.get(e).ok()) else { return };
    let design = &ship.design;
    let chase = design.chase_cameras();
    let mode = flight.cam_mode.min(chase.len());
    let (cp, cr) = if mode < chase.len() {
        let c = &chase[mode];
        let local = c.pos * flight.zoom;
        (pos.0.offset_m(rot.0 * local), (rot.0 * c.rot * flight.look).normalize())
    } else {
        let dir = DQuat::from_rotation_y(flight.orbit_yaw) * DQuat::from_rotation_x(-flight.orbit_pitch) * DVec3::Z;
        let world_dir = rot.0 * dir;
        let p = pos.0.offset_m(world_dir * flight.orbit_dist);
        (p, look_rotation(-world_dir, rot.0 * DVec3::Y))
    };
    cam.pos = cp;
    cam.rot = cr;
    cam.velocity = DVec3::ZERO;
    cam.travel = None;
    cam.follow = None;
    // Keep the camera out of the terrain.
    for (body, terrain) in &bodies {
        let rel = cam.pos.delta_m(body.pos);
        let d = rel.length();
        if body.gone || d > terrain.top_radius().max(body.radius_m) * body.shape.max_element().max(1.0) * 1.2 || d <= 0.0 {
            continue;
        }
        let min_r = surface_radius_on(body.radius_m, body.shape, Some(terrain), body.orient.inverse() * rel) + 2.0;
        if d < min_r {
            cam.pos = body.pos.offset_m(rel / d * min_r);
        }
    }
}

/// The ship is usually far closer to the camera than the nearest body is to the surface;
/// pull the near plane in so the hull is not clipped.
fn ship_near_plane(
    flight: Res<Flight>,
    ships: Query<(&Ship, &UPosition)>,
    cam: Res<FlyCamera>,
    mut proj: Query<&mut Projection, With<MainCamera>>,
) {
    if !flight.active || flight.remote {
        return;
    }
    let Some((ship, pos)) = flight.ship.and_then(|e| ships.get(e).ok()) else { return };
    let d = pos.0.delta_m(cam.pos).length();
    let near = (d * 0.01).clamp(0.02, 50.0).min((ship.radius * 0.02).max(0.05)) as f32;
    for mut p in &mut proj {
        if let Projection::Perspective(p) = p.as_mut() {
            p.near = p.near.min(near.max(0.02));
        }
    }
}

// ------------------------------------------------------------------------------------
// Lighting and plumes
// ------------------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn update_ship_visuals(
    time: Res<Time>,
    data: Res<SeData>,
    flight: Res<Flight>,
    fade: Res<crate::system::LightingFade>,
    ambient: Res<crate::system::AmbientLighting>,
    star_settings: Res<crate::stars::StarSettings>,
    ships: Query<(Entity, &Ship, &UPosition, &UOrientation, &ShipVisuals)>,
    bodies: Query<(&SystemBody, Option<&crate::terrain::Terrain>)>,
    mut hull_mats: ResMut<Assets<HullMaterial>>,
    mut plume_mats: ResMut<Assets<PlumeMaterial>>,
    engine_fx: Res<EngineEffectSettings>,
    cam: Res<FlyCamera>,
    mut vis_q: Query<&mut Visibility>,
    (overrides, loose): (Res<crate::throw::BodyOverrides>, Res<crate::throw::LooseLights>),
) {
    // The suns, once a frame for every ship.
    let suns = crate::system::sun_list(&data.catalog, bodies.iter().map(|(b, _)| b), &overrides, &loose, &star_settings);
    for (entity, ship, pos, rot, vis) in &ships {
        // Only the flown ship takes the pilot's thruster and turn commands.
        let input = if flight.ship == Some(entity) { flight.input } else { ShipInput::default() };
        // The camera in ship space, to tell when it is inside an exhaust box.
        let cam_ship = (rot.0.inverse() * cam.pos.delta_m(pos.0)).as_vec3();
        // SE lights a ship like a body (FUN_1404bf5c0, called for ships with kind 7 from
        // FUN_1401f2b10): its up to MAX_LIGHTS stars of the most flux, faded and normalised to the
        // brightest, each dimmed by the bodies eclipsing it (ship.glsl ECL). Its suns are the shared list
        // (`system::sun_list`: the system's stars that are not gone, with a `throw::BodyOverrides` light where one is
        // set, then the thrown stars, supernovae and hot bodies), its lights and their intensities `system::shown`'s.
        let lit = crate::system::lights_at(&suns, pos.0, None);
        let mut lights: Vec<crate::system::Lit> = lit.iter().map(|&l| crate::system::Lit::of_sun(&suns, pos.0, l)).collect();
        let k = crate::system::shown(&fade, &mut lights);
        let (mut dirs, mut colors) = ([Vec4::ZERO; 4], [Vec4::ZERO; 4]);
        for (i, ((l, &(_, s)), k)) in lights.iter().zip(&lit).zip(&k).enumerate() {
            let s = &suns[s];
            let shadow = crate::system::disc_tint_except(s.pos, s.radius_m, pos.0, &bodies, false, s.on);
            dirs[i] = l.dir.extend(1.0);
            colors[i] = (l.color * *k * shadow).extend(1.0);
        }
        for h in &vis.hull {
            // Only a change re-prepares the material's bind group.
            let same = hull_mats.get(h).is_some_and(|m| m.u.light_dir == dirs && m.u.light_color == colors && m.u.ambient.x == ambient.0);
            if !same {
                if let Some(mut m) = hull_mats.get_mut(h) {
                    (m.u.light_dir, m.u.light_color, m.u.ambient.x) = (dirs, colors, ambient.0);
                }
            }
        }

        // Exhaust: the box is fixed, the level sets its brightness (FUN_14048d180, which skips a
        // level of 0); the noise time runs with a 256 s period.
        let t = time.elapsed_secs_f64();
        for p in &vis.plumes {
            let Some((entity, material)) = &p.draw else { continue };
            let level = plume_level(&p.spec, ship, &input);
            let show = level > 0.0;
            if let Ok(mut v) = vis_q.get_mut(*entity) {
                let want = if show { Visibility::Inherited } else { Visibility::Hidden };
                if *v != want {
                    *v = want;
                }
            }
            if show {
                if let Some(mut m) = plume_mats.get_mut(material) {
                    let c = p.to_box.transform_point3(cam_ship);
                    m.u.params.w = if c.abs().max_element() < 1.05 { 1.0 } else { 0.0 };
                    let k = engine_brightness(level, engine_fx.bright, p.spec.brightness);
                    m.u.color = (Vec3::from_array(p.spec.color) * k).extend(0.0);
                    m.u.params.y = ((t + p.phase as f64) % 256.0) as f32;
                }
            }
        }
    }
}

/// Level (0..1) of an engine effect: its exhaust brightness and the loudness of its sound. Main,
/// retro and hover follow their spooled engine group, warp effects the boost, and a thruster fires
/// when its push helps the translation or turn command.
fn plume_level(s: &PlumeSpec, ship: &Ship, input: &ShipInput) -> f32 {
    let rcs = input.rcs;
    let wfrac = if ship.design.warp_boost_log > 0.0 { (ship.warp / ship.design.warp_boost_log) as f32 } else { 0.0 };
    match s.group {
        EffectGroup::Main => ship.main as f32,
        EffectGroup::Retro => ship.retro as f32,
        EffectGroup::Hover => ship.hover as f32,
        EffectGroup::Hyper => wfrac,
        EffectGroup::Thruster => {
            // The nozzle pushes the ship along -dir; it fires when that helps a command.
            let push = -s.dir.as_dvec3();
            // Ship axes: forward is -z.
            let trans = push.dot(DVec3::new(rcs.x, rcs.y, -rcs.z).normalize_or(DVec3::ZERO)).max(0.0);
            let torque = s.pos.as_dvec3().cross(push);
            let rot_cmd = input.turn;
            let rot = if torque.length() > 1e-6 && rot_cmd.length() > 0.0 { torque.normalize().dot(rot_cmd.normalize()).max(0.0) } else { 0.0 };
            (trans + rot * 0.8) as f32
        }
        EffectGroup::Other => 0.0,
    }
    .clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gravity_points_to_the_body_and_follows_inverse_square() {
        let mk = |x: f64| BodyInfo {
            obj: ObjectRef::Body(0),
            pos: UPos::from_meters(DVec3::new(x, 0.0, 0.0)),
            orient: DQuat::IDENTITY,
            radius: 6.371e6,
            shape: DVec3::ONE,
            gm: G * 5.972e24,
            terrain: None,
        };
        let b = [mk(0.0)];
        let g1 = gravity_at(&b, UPos::from_meters(DVec3::new(6.371e6, 0.0, 0.0)));
        // Surface gravity of the Earth, pointing at the centre (-X).
        assert!((g1.x + 9.82).abs() < 0.05, "{g1:?}");
        let g2 = gravity_at(&b, UPos::from_meters(DVec3::new(2.0 * 6.371e6, 0.0, 0.0)));
        assert!((g2.x / g1.x - 0.25).abs() < 1e-6);
        // Inside: linear fall-off.
        let g3 = gravity_at(&b, UPos::from_meters(DVec3::new(0.5 * 6.371e6, 0.0, 0.0)));
        assert!((g3.x / g1.x - 0.5).abs() < 1e-6);
    }

    #[test]
    fn design_lookup_by_id_or_name() {
        let d = |id: &str, name: &str| Arc::new(ShipDesign { id: id.into(), name: name.into(), ..Default::default() });
        let lib = ShipLibrary { designs: vec![d("DragonFly", "Fire Dragonfly"), d("Shuttle", "Shuttle")] };
        assert_eq!(find_design(&lib, "dragonfly").unwrap().id, "DragonFly");
        assert_eq!(find_design(&lib, "Fire Dragonfly").unwrap().id, "DragonFly");
        assert_eq!(find_design(&lib, "shut").unwrap().id, "Shuttle");
        assert!(find_design(&lib, "nope").is_none());
        assert!(find_design(&lib, "").is_none());
    }
    #[test]
    fn warp_frame_is_continuous() {
        // Orbital frame in full below 50 radii, none beyond 100; rotation to one radius, gone by two.
        assert_eq!(frame_terms(40.0, 1.0).1, 1.0);
        assert!((frame_terms(75.0, 1.0).1 - 0.5).abs() < 1e-12);
        assert_eq!(frame_terms(100.0, 1.0).1, 0.0);
        assert_eq!(frame_terms(0.5, 1.0).2, 1.0);
        assert_eq!(frame_terms(2.0, 1.0).2, 0.0);
        // Crossing from one body to another 1000 km away the blended frame never jumps.
        let (va, vb, r, gap) = (DVec3::new(0.0, 1000.0, 0.0), DVec3::new(0.0, -1000.0, 0.0), 1000.0, 1.0e6);
        let mut last: Option<DVec3> = None;
        for k in 0..=995 {
            let x = 2000.0 + k as f64 * 1000.0;
            let v = blend_frames([(x - r, r, va), (gap - x - r, r, vb)]);
            if let Some(l) = last {
                assert!((v - l).length() < 20.0, "{k}: {l:?} -> {v:?}");
            }
            last = Some(v);
        }
        // Each body's frame rules close to it.
        assert!((blend_frames([(10.0, r, va), (1e5, r, vb)]) - va).length() < 1.0);
    }

    #[test]
    fn hold_altitude_measures_from_the_reference_body() {
        let b = BodyInfo {
            obj: ObjectRef::Body(0),
            pos: UPos::from_meters(DVec3::new(1e7, 0.0, 0.0)),
            orient: DQuat::IDENTITY,
            radius: 6.371e6,
            shape: DVec3::ONE,
            gm: 0.0,
            terrain: None,
        };
        let p = UPos::from_meters(DVec3::new(1e7 + 6.371e6 + 5000.0, 0.0, 0.0));
        assert!((body_altitude(&b, p) - 5000.0).abs() < 1e-6);
        assert_eq!(hold_climb_rate(5000.0, body_altitude(&b, p)), 0.0);
        assert_eq!(hold_climb_rate(5000.0, 4990.0), 5.0);
        assert_eq!(hold_climb_rate(5000.0, 9000.0), -100.0);
    }

    #[test]
    fn leaving_the_seat_and_stopping_the_warp_end_the_programs() {
        let mut f = Flight { autopilot: Some(Autopilot::new(Program::WarpTo)), warp_on: true, main_cmd: 1.0, ..default() };
        stop_warp_drive(&mut f);
        assert!(!f.warp_on && f.autopilot.is_none() && f.main_cmd == 0.0);
        // Fly to target uses no warp: Alt+Z leaves it running.
        f.autopilot = Some(Autopilot::new(Program::FlyTo));
        stop_warp_drive(&mut f);
        assert!(f.autopilot.is_some());
        f.attitude = Attitude::Prograde;
        f.hold_altitude = Some(1000.0);
        f.sync_velocity = true;
        f.set_throttle(1.0);
        f.hover_cmd = 0.5;
        stop_programs(&mut f);
        assert!(f.autopilot.is_none() && f.attitude == Attitude::Free && f.hold_altitude.is_none() && !f.sync_velocity);
        // The programs' main / retro command ends; the pilot's hover level stays.
        assert_eq!((f.main_cmd, f.retro_cmd, f.hover_cmd), (0.0, 0.0, 0.5));
    }

    #[test]
    fn engine_groups_are_separate_levels() {
        let mut f = Flight::default();
        f.set_throttle(-0.5);
        assert_eq!((f.main_cmd, f.retro_cmd), (0.0, 0.5));
        f.hover_cmd = 0.3;
        f.set_throttle(0.8);
        assert_eq!((f.main_cmd, f.retro_cmd, f.hover_cmd), (0.8, 0.0, 0.3));
        f.stop_engines();
        assert_eq!((f.main_cmd, f.retro_cmd, f.hover_cmd), (0.0, 0.0, 0.0));
    }

    #[test]
    fn thrusters_follow_the_turn_command_the_programs_write() {
        let ship = Ship {
            design: Arc::new(ShipDesign::default()),
            vel: DVec3::ZERO,
            ang_vel: DVec3::ZERO,
            main: 0.0,
            retro: 0.0,
            hover: 0.0,
            warp: 0.0,
            clearance: 1.0,
            radius: 1.0,
            landed: None,
            nickname: String::new(),
            mine: true,
            serial: 1,
            parked: None,
        };
        // A nose thruster blowing to +x pushes the nose left: it fires for a left yaw.
        let spec = PlumeSpec {
            group: EffectGroup::Thruster,
            kind: "Ion".into(),
            color: [1.0; 3],
            pos: Vec3::new(5.0, 0.0, -10.0),
            dir: Vec3::X,
            x_axis: Vec3::Y,
            size: Vec3::ONE,
            brightness: 1.0,
            sound: None,
            volume: 0.02,
        };
        let yaw = |y: f64| ShipInput { turn: DVec3::new(0.0, y, 0.0), ..default() };
        assert!((plume_level(&spec, &ship, &yaw(1.0)) - 0.8).abs() < 1e-6);
        assert_eq!(plume_level(&spec, &ship, &yaw(-1.0)), 0.0);
    }

    /// One frame of `ship_physics` for a ship coasting with a planet moving in a straight line:
    /// the carry over the simulated time the ship's steps leave out, then the ship's own steps.
    fn coast_one_frame(sim_dt: f64, ship_dt: f64) -> DVec3 {
        let v = DVec3::new(30_000.0, 0.0, 0.0);
        let body_now = UPos::from_meters(DVec3::new(1.5e11, 0.0, 0.0));
        let offset = DVec3::new(0.0, 2.0e7, 0.0);
        // The ship's state is from the end of the last frame, `sim_dt` ago.
        let pos = body_now.offset_m(-v * sim_dt + offset);
        let m = FrameMotion {
            p_from: body_now.offset_m(-v * sim_dt),
            p_to: body_now.offset_m(-v * ship_dt),
            v_from: v,
            v_to: v,
            turn: DQuat::IDENTITY,
        };
        let (pos, vel, _) = carry_with_frame(&m, 6.4e6, pos, v, DQuat::IDENTITY);
        pos.offset_m(vel * ship_dt).delta_m(body_now) - offset
    }

    #[test]
    fn fast_time_and_pause_keep_the_ship_with_its_body() {
        // 1000x at 60 fps: the ship steps 10x; before, the planet left it 495 km behind a frame.
        assert!(coast_one_frame(1000.0 / 60.0, 10.0 / 60.0).length() < 1e-3);
        // Backwards at -100x: the ship's steps still go forwards.
        assert!(coast_one_frame(-100.0 / 60.0, 10.0 / 60.0).length() < 1e-3);
        // Paused: the planet stands still and the ship moves only relative to it.
        assert!(coast_one_frame(0.0, 1.0 / 60.0).length() < 1e-3);
    }

    #[test]
    fn carry_turns_with_the_body_only_close_to_it() {
        let r = 1.0e6;
        let turn = DQuat::from_rotation_y(0.1);
        let m = FrameMotion { p_from: UPos::ZERO, p_to: UPos::ZERO, v_from: DVec3::ZERO, v_to: DVec3::ZERO, turn };
        // Hovering 1 km up in the turning frame: place, velocity and attitude turn with the ground.
        let rel = DVec3::new(r + 1000.0, 0.0, 0.0);
        let vel = DVec3::new(0.0, 0.0, -5.0);
        let (p, v, q) = carry_with_frame(&m, r, UPos::from_meters(rel), vel, DQuat::IDENTITY);
        assert!((p.delta_m(UPos::ZERO) - turn * rel).length() < 1e-3);
        assert!((v - turn * vel).length() < 1e-9);
        assert!(q.angle_between(turn) < 1e-9);
        // Beyond two radii up the frame does not turn.
        let far = DVec3::new(3.5 * r, 0.0, 0.0);
        let (p, v, _) = carry_with_frame(&m, r, UPos::from_meters(far), vel, DQuat::IDENTITY);
        assert!((p.delta_m(UPos::ZERO) - far).length() < 1e-3);
        assert!((v - vel).length() < 1e-9);
    }

    #[test]
    fn ground_lies_on_the_ellipsoid() {
        let (r, shape) = (6.378e6, DVec3::new(1.0, 1.0 - 1.0 / 298.257, 1.0));
        assert!((surface_radius_on(r, shape, None, DVec3::X * 7.0e6) - r).abs() < 1e-6);
        assert!((surface_radius_on(r, shape, None, DVec3::Y * 7.0e6) - r * shape.y).abs() < 1e-6);
        // At 45 degrees the ellipse x^2/a^2 + y^2/b^2 = 1 along the direction.
        let u = DVec3::new(1.0, 1.0, 0.0).normalize();
        let want = r / ((u.x / shape.x).powi(2) + (u.y / shape.y).powi(2)).sqrt();
        assert!((surface_radius_on(r, shape, None, u * 7.0e6) - want).abs() < 1e-6);
        // At 45N Earth's sphere stands ~10.7 km above the ellipsoid: a ship rested on it.
        assert!(r - want > 10_000.0);
    }

    #[test]
    fn landed_ship_ignores_coarser_ground() {
        let r = 6.0e6;
        let landed = |h: f64, level| Landed { body: ObjectRef::Body(0), local_pos: DVec3::X * (r + h), local_rot: DQuat::IDENTITY, level };
        let height = |l: &Landed| l.local_pos.length() - r;
        // Stood on level-12 ground at 100 m (no clearance): coarser ground, higher or lower, or
        // none loaded leaves it there and landed.
        for ground in [(r + 300.0, Some(8)), (r + 20.0, Some(11)), (r, None)] {
            let mut l = landed(100.0, Some(12));
            assert!(settle_landed(&mut l, ground, 0.0, true));
            assert!((height(&l) - 100.0).abs() < 1e-6 && l.level == Some(12));
        }
        // Ground at least as fine lifts it, or lets it go where it falls away.
        let mut l = landed(100.0, Some(12));
        assert!(settle_landed(&mut l, (r + 150.0, Some(12)), 0.0, true));
        assert!((height(&l) - 150.0).abs() < 1e-6);
        let mut l = landed(100.0, Some(12));
        assert!(!settle_landed(&mut l, (r + 50.0, Some(14)), 0.0, true));
        // Landed on the bare ellipsoid: the first terrain that loads places it.
        let mut l = landed(0.0, None);
        assert!(settle_landed(&mut l, (r + 40.0, Some(3)), 0.0, true));
        assert!((height(&l) - 40.0).abs() < 1e-6 && l.level == Some(3));
    }
}
