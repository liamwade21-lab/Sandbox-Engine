//! The sandbox (the user's 2026-11-11 feature): the game starts on Earth's ground in first person, with Garry's Mod's
//! movement and controls, weapons and sounds; holding Q opens a spawn menu (props, weapons, the mods to play as); V switches
//! the port's own free flight on and off.
//!
//! `movement.rs` is Half-Life 2's player movement, `world.rs` the props' physics in a local frame on the planet (gravity is the
//! planet's own), `assets.rs` what is read from the Garry's Mod install (models, textures, sounds: nothing of it is copied into
//! the project), `props.rs` and `light.rs` how props and the weapon are drawn and lit like the ground, `weapons.rs` the weapons
//! and the HUD, `menu.rs` the Q menu, `audio.rs` the sounds. This file is the player's state, his keys, each frame's ticks and the
//! camera.
//!
//! Three modes (`Mode`): `Walk` (he owns the camera and the keys), `Fly` (the port's free flight exactly as it was; V) and `Hero`
//! (a mod plays: the Viltrumite hero owns everything, the sandbox only keeps its props going and its Q menu).

pub mod assets;
pub mod audio;
pub mod icon;
pub mod light;
pub mod main_menu;
pub mod menu;
pub mod movement;
pub mod props;
pub(crate) mod snow;
pub mod solids;
pub mod soundscript;
pub mod viewmodel;
mod water;
pub mod weapons;
pub mod world;

use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
use bevy::math::{DQuat, DVec3};
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use bevy_egui::{EguiContexts, PrimaryEguiContext};
use se_core::catalog::ObjectRef;
use se_core::ephemeris::Ephemeris;
use se_core::units::G;

use crate::camera::{FlyCamera, Follow};
use crate::config::EngineConfig;
use crate::data::SeData;
use crate::mods::ModControl;
use crate::scatter::library::ScatterLibrary;
use crate::scatter::probe::{BuildingProbe, ProbeAsk, ProbeBuilding, ProbeCapsule};
use crate::ship::{body_mass_now, ground_on};
use crate::system::SystemBody;
use crate::terrain::Terrain;
use crate::universe::{SimTime, UniverseSet};

use movement::{Cmd, Player, Punch, Vars, HULL_HALF, HULL_HEIGHT, HULL_HEIGHT_DUCK, TICK, UNIT_M};
use world::{Impact, LocalFrame, Met, SandboxWorld, Size, TerrainGrid};

/// Garry's Mod's `fov_desired` is 75 degrees across a 4:3 screen; Source keeps the height of the view whatever the screen's
/// shape, so that is 59.84 degrees up and down, which is what the port's field of view is.
const WALK_FOV_DEG: f32 = 59.84;
/// `sensitivity 3` x `m_yaw 0.022`: degrees a mouse count (Garry's Mod's `config_default.cfg`).
const MOUSE_DEG: f32 = 3.0 * 0.022;
/// The ground field: samples a side and their spacing. 60 m each way round the anchor.
const GRID_N: usize = 161;
const GRID_CELL: f32 = 0.75;
/// Half its width as made, m.
const FIELD_HALF_M: f64 = (GRID_N - 1) as f64 * GRID_CELL as f64 * 0.5;
/// A field carried down to under this share of its size (a planet shrinking under it) is made again at the size now.
const FIELD_SHARE_MIN: f64 = 0.5;
/// Within this of its edge (m) he could run off it before a new one is sampled a few rows a frame: it is sampled at once.
const FIELD_EDGE_M: f64 = 2.0;
/// A carried field further off the true ground than this (m: a change of the body's shape) is made again.
const CARRY_ERROR_M: f64 = 0.03;
/// A collision's dent that moved the ground under the field by more than this (m) gets a new field at once, not over
/// several frames (`keep_ground_field`): a step he would feel, as a 0.34 m step is Garry's Mod's highest.
const DENT_NOW_M: f32 = 0.1;
/// Further under the ground field's surface than this (m) he is put back on it (`keep_over_ground`).
const UNDER_M: f32 = 0.25;
/// Rows of it sampled a frame while a new one is made (about 2,600 heights: half a millisecond).
const GRID_ROWS_A_FRAME: usize = 16;
/// The frame is moved to the player when he is this far from its anchor (and never further than a small share of the body's
/// radius: on an asteroid "up" turns quickly).
const REBASE_M: f64 = 24.0;
const REBASE_RADII: f64 = 0.002;
/// How far the gap the hull keeps from what it meets is (Source's `DIST_EPSILON` is 0.03 units; rapier's casts are less exact).
const SKIN: f32 = 0.1;
/// First person is offered within this many radii of a body's surface.
const WALK_REACH_RADII: f64 = 3.0;
/// The lowest the eyes may be over the CPU's ground before the camera's clamp lifts them (`FlyCamera::eye_floor_m`).
const EYE_FLOOR_M: f64 = 0.12;
/// Source's `sv_maxvelocity`: nothing moves faster on any axis (a fall's terminal speed: 67 m/s).
const MAX_VELOCITY: f32 = 3500.0;
/// The free flight's assigned speed at most when it takes over by the ground (V, or out of the Sidewinder low down), m/s:
/// whatever it was left at (100 km/s at a fresh start) is a kilometre a frame from standing on the ground. A running pace to
/// begin with, as SE sets on landing; the wheel changes it.
const FLIGHT_START_SPEED: f64 = 20.0;

/// Where the game may start, picked by where the Sun is highest at launch: open, level land round the world (latitude and
/// longitude in degrees, east positive, and the way he faces, degrees from north).
const SPOTS: [(&str, f64, f64, f32); 8] = [
    ("Kansas", 38.52, -98.70, 200.0),
    ("the Pampas", -34.10, -61.20, 20.0),
    ("Salisbury Plain", 51.22, -1.92, 160.0),
    ("the Serengeti", -2.45, 34.85, 100.0),
    ("the Kazakh steppe", 49.60, 69.80, 180.0),
    ("the Mongolian steppe", 47.60, 106.30, 180.0),
    ("New South Wales", -31.90, 146.20, 0.0),
    ("the Canterbury Plains", -43.70, 171.90, 300.0),
];

/// `SE_SANDBOX`: `0` leaves the sandbox out (the port as it was), `1` starts on Earth in a scripted test run too.
fn env_switch() -> Option<bool> {
    static SWITCH: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *SWITCH.get_or_init(|| std::env::var("SE_SANDBOX").ok().map(|v| v.trim() != "0"))
}

/// The sandbox exists at all (V, Q).
pub fn enabled() -> bool {
    env_switch() != Some(false)
}

/// Without the sandbox: the game's one listener turned with the view (with it, `audio::play_cues` does that), so what
/// is heard from the side of the view is heard on that side. Says once how many listeners there are (one).
fn ears_follow_view(cam: Res<FlyCamera>, mut ears: Query<&mut Transform, With<audio::Ears>>, listeners: Query<(), With<SpatialListener>>, mut told: Local<bool>) {
    if !*told {
        *told = true;
        info!("sandbox: off; the listener rides the camera ({} listener in the game)", listeners.iter().count());
    }
    if let Ok(mut t) = ears.single_mut() {
        let rot = cam.rot.as_quat();
        if t.rotation != rot {
            t.rotation = rot;
        }
    }
}

/// This launch starts on Earth's ground in first person: any launch the user makes. Test runs (`--run`, `--screenshot`,
/// `--script`) and `--start NAME` keep the port's own start unless `SE_SANDBOX=1`.
pub fn starts_on_earth(cfg: &EngineConfig) -> bool {
    match env_switch() {
        Some(false) => false,
        Some(true) => true,
        None => !crate::settings::scripted(cfg) && !cfg.start_given,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// The port's free flight, as it always was.
    Fly,
    /// First person.
    Walk,
    /// A mod plays (the Viltrumite hero).
    Hero,
    /// In the Sidewinder's seat (`sidewinder/`): it writes the camera; its keys are Elite's.
    Pilot,
}

/// Where he's to be put down once the ground there is known.
#[derive(Clone, Copy, Debug)]
struct Pending {
    obj: ObjectRef,
    /// Body frame, metres from the centre: his eyes if `eyes`, else a point over the spot (dropped to the ground).
    point: DVec3,
    eyes: bool,
    /// Degrees from north, when the view isn't the camera's.
    heading: Option<f32>,
    /// Where the camera waits meanwhile, and its turn: in the body's frame, so it stays over the spot.
    cam_point: DVec3,
    cam_rot: DQuat,
    /// The body's drawn ellipsoid (`SystemBody::drawn_shape`) the points are on: a body drawn at another size by the time he
    /// is set down (`throw::BodyOverrides`) has them carried with it. `None`: they are taken as the body is then.
    drawn: Option<DVec3>,
}

impl Pending {
    /// Its points on the body as it is drawn now.
    fn on(mut self, b: &SystemBody) -> Pending {
        if let Some(was) = self.drawn {
            let ratio = b.drawn_shape() / was;
            if ratio != DVec3::ONE {
                (self.point, self.cam_point) = (self.point * ratio, self.cam_point * ratio);
            }
        }
        self
    }
}

/// A new ground field being sampled, a few rows a frame.
struct Build {
    frame: LocalFrame,
    /// The body's size it is sampled for (a body changing size meanwhile has it carried when done: `resize_world`).
    size: Size,
    ground: crate::terrain::GroundSampler,
    heights: Vec<f32>,
    // The skater still rides the undisturbed sea. Walkers and props use the seabed.
    board: Option<Vec<f32>>,
    row: usize,
    /// The time its sampling has taken so far.
    spent: std::time::Duration,
}

impl Build {
    /// A normal refresh works in batches. On arrival or a large local
    /// change, reuse the drawn tile for adjacent samples across all rows.
    fn sample_rows(&mut self, radius: f64, rows: usize) -> Option<()> {
        let mut sample = self.ground.row_sampler();
        for row in self.row..(self.row + rows).min(GRID_N) {
            let y = row as f64 * GRID_CELL as f64 - FIELD_HALF_M;
            for ix in 0..GRID_N {
                let x = ix as f64 * GRID_CELL as f64 - FIELD_HALF_M;
                let z = ground_z(&self.frame, self.size, radius, x, y, &mut sample)?;
                if self.ground.has_ocean {
                    let surface = water::board_level(&self.frame, self.size, &self.ground, x, y, z);
                    if surface > z && self.board.is_none() {
                        let mut heights = Vec::with_capacity(GRID_N * GRID_N);
                        heights.extend_from_slice(&self.heights);
                        self.board = Some(heights);
                    }
                    if let Some(board) = &mut self.board { board.push(surface); }
                }
                self.heights.push(z);
            }
            self.row += 1;
        }
        Some(())
    }
}

/// What a tick did that is heard or seen (`audio.rs`, the view).
#[derive(Clone, Copy, Debug)]
pub enum Event {
    Step { left: bool, speed: f32, ducked: bool, snow: f32 },
    Jump { snow: f32 },
    /// Landed at this speed down, units/s. Snow is sampled at the tick of contact.
    Land { speed: f32, snow: f32 },
    PropImpact(Impact),
}

/// What the menu, the keys and the test commands ask of the props (`props::handle_requests`).
#[derive(Clone, Debug)]
pub enum Request {
    /// A prop by its model's path, where he looks.
    Spawn(String),
    /// The last prop spawned goes (Z).
    Undo,
    Clear,
}

/// The keys of this frame (as `mods::ModInput` is the hero's): read once, before everything else.
#[derive(Resource, Default, Clone, Copy, Debug)]
pub struct WalkInput {
    pub forward: f32,
    pub side: f32,
    pub jump: bool,
    pub duck: bool,
    pub sprint: bool,
    pub walk: bool,
    pub attack: bool,
    pub attack_pressed: bool,
    pub attack2: bool,
    pub attack2_pressed: bool,
    pub use_pressed: bool,
    pub use_held: bool,
    pub reload_pressed: bool,
    /// R is down.
    pub reload: bool,
    pub undo_pressed: bool,
    pub flashlight_pressed: bool,
    /// 1..=9 pressed.
    pub slot: Option<u8>,
    pub wheel: f32,
    /// Counts the mouse moved.
    pub mouse: Vec2,
    /// V was pressed: the free flight's switch.
    pub toggle_flight: bool,
}

#[derive(Resource)]
pub struct Sandbox {
    pub mode: Mode,
    /// The mode a mod took over from, to go back to.
    pub(crate) before_hero: Mode,
    pending: Option<Pending>,
    pub world: Option<SandboxWorld>,
    /// Where he is kept on the ground field as made while the body under him changes size (`resize_world`).
    carried: Option<world::Carried>,
    /// The ground field as carried may be off the true ground by more than `CARRY_ERROR_M`: a new one is to be made.
    remake: bool,
    pub player: Player,
    /// On the ground field: he moves. Until then he's held where he was put.
    pub placed: bool,
    /// The view, Source's angles in radians: yaw from east, turning left; pitch up.
    pub yaw: f32,
    pub pitch: f32,
    pub punch: Punch,
    pub vars: Vars,
    /// Seconds of real time not yet ticked.
    accumulator: f32,
    /// The player's origin a tick ago and now, and the eyes' height: drawn between the two.
    prev_origin: Vec3,
    prev_view_z: f32,
    build: Option<Build>,
    /// Ticks until the ground field is next checked against the terrain.
    check_in: u32,
    /// The terrain's dent revision (a collision's changed ground, `Terrain::dent_revision`) the field was last checked
    /// against, and whether the field being made is wanted at once (the dent moved the ground under him).
    dent_seen: u64,
    footing_seen: u64,
    build_now: bool,
    /// The Q menu is held open.
    pub menu: bool,
    /// Milliseconds moving on the ground since the last step and which foot is next.
    step_dist: f32,
    step_left: bool,
    pub(crate) tracks: crate::terrain::snow::Tracks,
    pub(crate) spray: snow::spray::Spray,
    snow_sound: snow::Sounds,
    pub(crate) water_events: Vec<crate::ocean::Impact>,
    pub(crate) bubble_trails: Vec<crate::ocean::entrainment::Trail>,
    swim: water::Swimmer,
    /// What the last frame's ticks did.
    pub events: Vec<Event>,
    /// The ticks ever run (the tests' clock).
    pub ticks: u64,
    /// The eyes this frame in the local frame (metres) and the view's forward and up there: what the weapon and the menu use.
    pub eye: Vec3,
    pub forward: Vec3,
    /// Gravity at the player, m/s^2 (the planet's own).
    pub gravity: f32,
    /// A dev command's view angles for the next frame (degrees).
    dev_look: Option<(f32, f32)>,
    log_state: bool,
    /// `sbx where`: log his place on the body to the last digit, for the next walking frame.
    log_where: bool,
    /// A test holds the Q menu open.
    dev_menu: bool,
    cursor: CursorState,
    /// What was asked of the props this frame, and the sounds to play (`audio::play_cues`).
    pub requests: Vec<Request>,
    pub cues: Vec<audio::Cue>,
    pub rng: audio::Rng,
    /// What he stood on a tick ago (a prop's surface; `None` the ground): a jump's sound is its.
    pub last_ground: Option<String>,
    /// The ground's own surface property, for his steps and what strikes it (`audio::ground_name`).
    pub ground_material: &'static str,
    /// The buildings and trees made solid round him (`solids.rs`).
    pub solids: solids::Solids,
    /// The sound that goes on while a gun holds a prop: its file and volume.
    pub loop_sound: Option<(&'static str, f32)>,
    /// The prop a gun holds, or his hands (E: `by_hand`).
    pub held: Option<u32>,
    pub by_hand: bool,
    /// The mouse turns the held prop, not the view (the physics gun's E): this frame's counts are in `spin`.
    pub rotating: bool,
    pub spin: Vec2,
    /// The Skate 3 mod's skater while it's on (`skate/mod.rs`): his tick replaces the walker's move, and the camera chases him.
    pub skate: Option<crate::skate::Skater>,
}

#[derive(Default)]
struct CursorState {
    focused: Option<bool>,
    /// Frames left in which the mouse doesn't count: the cursor is on its way back to locked.
    regain: u8,
    menu: bool,
    walking: bool,
}

impl Default for Sandbox {
    fn default() -> Self {
        Sandbox {
            mode: Mode::Fly,
            before_hero: Mode::Fly,
            pending: None,
            world: None,
            carried: None,
            remake: false,
            player: Player::at(Vec3::ZERO),
            placed: false,
            yaw: 0.0,
            pitch: 0.0,
            punch: Punch::default(),
            vars: Vars::default(),
            accumulator: 0.0,
            prev_origin: Vec3::ZERO,
            prev_view_z: movement::VIEW_Z,
            build: None,
            check_in: 0,
            dent_seen: 0,
            footing_seen: 0,
            build_now: false,
            menu: false,
            step_dist: 0.0,
            step_left: true,
            tracks: default(),
            snow_sound: default(),
            water_events: Vec::new(),
            bubble_trails: Vec::new(),
            swim: default(),
            spray: default(),
            events: Vec::new(),
            ticks: 0,
            eye: Vec3::ZERO,
            forward: Vec3::X,
            gravity: 9.81,
            dev_look: None,
            log_state: false,
            log_where: false,
            dev_menu: false,
            cursor: CursorState::default(),
            requests: Vec::new(),
            cues: Vec::new(),
            rng: audio::Rng(0x5EED_1234),
            last_ground: None,
            ground_material: "grass",
            solids: solids::Solids::default(),
            loop_sound: None,
            held: None,
            by_hand: false,
            rotating: false,
            spin: Vec2::ZERO,
            skate: None,
        }
    }
}

impl Sandbox {
    pub fn walking(&self) -> bool {
        self.mode == Mode::Walk
    }

    /// On foot as the Skate 3 mod's skater (still `walking`: the sandbox's ground, solids and light follow him).
    pub fn skating(&self) -> bool {
        self.mode == Mode::Walk && self.skate.is_some()
    }

    /// How far this frame is between the last two ticks, 0..1: what moves by ticks is drawn there.
    pub fn tick_fraction(&self) -> f32 {
        (self.accumulator / TICK).clamp(0.0, 1.0)
    }

    /// The view's forward in the local frame (x east, y north, z up).
    fn view_forward(&self, pitch_extra_deg: f32, yaw_extra_deg: f32) -> Vec3 {
        let (p, y) = (self.pitch + pitch_extra_deg.to_radians(), self.yaw + yaw_extra_deg.to_radians());
        Vec3::new(p.cos() * y.cos(), p.cos() * y.sin(), p.sin())
    }
}

pub struct SandboxPlugin;

impl Plugin for SandboxPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Sandbox>().init_resource::<WalkInput>().init_resource::<assets::GmodAssets>().init_resource::<props::Props>().init_resource::<menu::Menu>().init_resource::<weapons::Arsenal>().init_resource::<main_menu::MainMenu>();
        // The game's one listener (`audio::Ears`), with the sandbox or without: the collision sounds (`throw/sound.rs`) and
        // the mods' are heard by it too. With the sandbox `audio::play_cues` turns it with the view, without it this does.
        app.add_systems(Startup, audio::spawn_ears);
        if !enabled() {
            app.add_systems(PostUpdate, ears_follow_view.after(UniverseSet::Camera));
            // The hero can play without first person. Only run the cue
            // mixer then if he actually made a sound on the snow.
            app.add_systems(PostUpdate, audio::play_cues
                .after(crate::viltrumite::draw::update_hero)
                .after(ears_follow_view)
                .run_if(|sb: Res<Sandbox>| !sb.cues.is_empty()));
            return;
        }
        light::build(app);
        main_menu::build(app);
        viewmodel::build(app);
        app.add_systems(Startup, find_gmod)
            .add_systems(Update, (gmod_found.run_if(resource_exists::<GmodSearch>), props::handle_requests))
            .add_systems(bevy_egui::EguiPrimaryContextPass, (weapons::draw_hud, menu::draw_menu).chain().in_set(crate::skin::UiSet::Draw))
            .add_systems(PostUpdate, weapons::weapon_frame.after(sandbox_step))
            .add_systems(PostUpdate, audio::play_cues.after(weapons::weapon_frame).after(crate::viltrumite::draw::update_hero))
            .add_systems(Update, audio::log_voices)
            .add_systems(
                PostUpdate,
                // Where things are drawn this frame: after the camera is where the frame draws from, placed from it as the
                // floating origin places what it moves.
                (props::place_props, weapons::place_weapon, snow::spray::render)
                    .after(UniverseSet::Camera)
                    .after(weapons::weapon_frame)
                    .after(crate::terrain::update_node_transforms)
                    .before(UniverseSet::FloatingOrigin)
                    .before(bevy::camera::CameraUpdateSystems),
            )
            .add_systems(PostStartup, start_on_earth.after(crate::session::restore_session))
            // His keys and the cursor: after the frame's input (and a test's pressed keys), before the mod's snapshot (which
            // must see the Q menu) and before everything else reads the keys.
            .add_systems(
                PreUpdate,
                (
                    read_input.after(bevy::input::InputSystems).after(crate::viltrumite::dev_keys).before(crate::mods::snapshot_input),
                    strip_egui_input.after(bevy_egui::EguiPreUpdateSet::ProcessInput).before(bevy_egui::EguiPreUpdateSet::BeginPass),
                ),
            )
            .add_systems(
                PostUpdate,
                // With the camera's own motion, as a ship's and the hero's, before its transform is set.
                sandbox_step
                    .in_set(UniverseSet::Camera)
                    .after(crate::camera::travel_and_move)
                    // (Before the hero's: the frame a mod takes over, he's placed from the camera, which this has just put
                    // at the player's eyes for this frame's place of the body.)
                    .before(crate::viltrumite::hero::hero_move)
                    .before(crate::camera::sync_camera_transform),
            )
            .add_systems(
                PostUpdate,
                // The first-person near plane, after everything that sets it.
                near_plane.after(crate::terrain::keep_camera_above_ground).after(crate::camera::sync_camera_transform).before(bevy::camera::CameraUpdateSystems),
            );
    }
}

/// The search for Garry's Mod's files, on a worker thread.
#[derive(Resource)]
struct GmodSearch(bevy::tasks::Task<assets::Opened>);

fn find_gmod(mut commands: Commands) {
    commands.insert_resource(GmodSearch(bevy::tasks::AsyncComputeTaskPool::get().spawn(async { assets::open_install() })));
}

fn gmod_found(mut commands: Commands, mut search: ResMut<GmodSearch>, mut found: ResMut<assets::GmodAssets>) {
    let Some(opened) = bevy::tasks::futures::check_ready(&mut search.0) else { return };
    for line in &opened.lines {
        info!("sandbox: {line}");
    }
    found.install = opened.install;
    found.lists = opened.lists;
    found.scripts = opened.scripts;
    found.views = opened.views;
    found.looked = true;
    commands.remove_resource::<GmodSearch>();
}

/// The launch: on Earth's ground, where the Sun is highest among `SPOTS`.
fn start_on_earth(cfg: Res<EngineConfig>, data: Res<SeData>, time: Res<SimTime>, mut cam: ResMut<FlyCamera>, mut sb: ResMut<Sandbox>) {
    if !starts_on_earth(&cfg) {
        return;
    }
    if !put_on_earth(&data, time.jd, &mut cam, &mut sb, "starting") {
        warn!("sandbox: no Earth in the catalog: the port's own start stays");
    }
}

/// On Earth's ground, where the Sun is highest among `SPOTS`, on foot (the launch, and the main menu's Play once playing).
/// False without an Earth.
pub(crate) fn put_on_earth(data: &SeData, jd: f64, cam: &mut FlyCamera, sb: &mut Sandbox, why: &str) -> bool {
    let cat = &data.catalog;
    let (Some(earth), Some(sun)) = (cat.find("Earth"), cat.find("Sun")) else {
        return false;
    };
    let eph = Ephemeris::new(cat);
    let q = eph.orientation(earth, jd);
    let to_sun = q.inverse() * eph.position(sun, jd).delta_m(eph.position(earth, jd)).normalize_or(DVec3::X);
    let forced = std::env::var("SE_SANDBOX_SPOT").ok().and_then(|v| v.trim().parse::<usize>().ok()).filter(|i| *i < SPOTS.len());
    let best = forced.unwrap_or_else(|| {
        let height = |i: usize| sphere_dir(SPOTS[i].1, SPOTS[i].2).dot(to_sun);
        (0..SPOTS.len()).max_by(|a, b| height(*a).total_cmp(&height(*b))).unwrap_or(0)
    });
    let (name, lat, lon, heading) = SPOTS[best];
    info!("sandbox: {why} on Earth in {name} ({lat:.2}, {lon:.2}), the Sun {:.0} degrees up", sphere_dir(lat, lon).dot(to_sun).asin().to_degrees());
    cam.selected = Some(earth);
    place_on(sb, cam, &eph, jd, earth, DVec3::from_array(body_shape(cat, earth)), lat, lon, heading);
    true
}

fn body_shape(cat: &se_core::catalog::Catalog, obj: ObjectRef) -> [f64; 3] {
    match obj {
        ObjectRef::Body(i) => cat.bodies[i as usize].shape(),
        _ => [1.0; 3],
    }
}

/// SE's body frame: +X at longitude 0, +Y north, +Z at 90 W.
fn sphere_dir(lat_deg: f64, lon_deg: f64) -> DVec3 {
    let (lat, lon) = (lat_deg.to_radians(), lon_deg.to_radians());
    DVec3::new(lat.cos() * lon.cos(), lat.sin(), -lat.cos() * lon.sin())
}

/// A direction of the body's frame as latitude and longitude (degrees): `sphere_dir` the other way.
fn lat_lon(d: DVec3) -> (f64, f64) {
    (d.y.asin().to_degrees(), (-d.z).atan2(d.x).to_degrees())
}

/// Put him on a body at a latitude and longitude, facing `heading` degrees from north: the camera goes there now (so the
/// ground there loads) and he's set down once it's known.
#[allow(clippy::too_many_arguments)]
fn place_on(sb: &mut Sandbox, cam: &mut FlyCamera, eph: &Ephemeris, jd: f64, obj: ObjectRef, shape: DVec3, lat: f64, lon: f64, heading: f32) {
    let radius = eph.radius_m(obj);
    let q = eph.orientation(obj, jd);
    let centre = eph.position(obj, jd);
    let dir = sphere_dir(lat, lon);
    // Well over any ground there can be: the eyes are dropped onto it.
    let point = dir * shape * radius + dir * 12_000.0;
    let frame = LocalFrame::at(obj, shape, dir * shape * radius);
    let fwd = frame.axes.y_axis * (heading.to_radians().cos() as f64) + frame.axes.x_axis * (heading.to_radians().sin() as f64);
    let cam_point = dir * shape * radius + dir * 2.0;
    let cam_rot = crate::camera::look_rotation(fwd, frame.axes.z_axis);
    cam.pos = centre.offset_m(q * cam_point);
    cam.rot = (q * cam_rot).normalize();
    cam.velocity = DVec3::ZERO;
    cam.travel = None;
    cam.follow = Some(Follow::automatic(obj, centre, q));
    // (Its points are on the catalog's ellipsoid, from the ephemeris.)
    sb.pending = Some(Pending { obj, point, eyes: false, heading: Some(heading), cam_point, cam_rot, drawn: Some(shape) });
    enter_walk(sb);
}

impl Sandbox {
    /// On foot again at a point of a body (its frame, metres from the centre: a point over the spot, dropped to the ground once
    /// the ground there is known), facing `heading` degrees from north, or the camera's way if `None`. The camera waits at
    /// `cam_point`/`cam_rot` (the body's frame) meanwhile. (The Sidewinder sets him down beside it so.)
    pub(crate) fn set_down(&mut self, obj: ObjectRef, point: DVec3, heading: Option<f32>, cam_point: DVec3, cam_rot: DQuat) {
        self.pending = Some(Pending { obj, point, eyes: false, heading, cam_point, cam_rot, drawn: None });
        enter_walk(self);
    }

    /// Into the free flight, the camera staying where it was last written and nothing set down: what V gives the walker
    /// (`sandbox_step`, at the frame's end), and what leaving the Sidewinder's seat away from the ground gives, where the
    /// ship was (ARCHITECTURE.md A12). `by_ground`: he was on the ground, or the ship was by ground he could stand on, so
    /// the free flight's assigned speed starts at V's running pace; in space it is left as it was.
    pub(crate) fn free_flight(&mut self, cam: &mut FlyCamera, by_ground: bool) {
        self.mode = Mode::Fly;
        self.pending = None;
        if by_ground {
            cam.speed = cam.speed.min(FLIGHT_START_SPEED);
        }
        if let Some(w) = self.world.as_mut() {
            w.park_player();
        }
    }
}

fn enter_walk(sb: &mut Sandbox) {
    sb.mode = Mode::Walk;
    sb.placed = false;
    sb.build = None;
    sb.accumulator = 0.0;
    sb.punch = Punch::default();
}

/// Nothing else moves the camera while he walks, and it is bound to the body as SE's "rotate with object" binds it, as of
/// this frame's place of the body: free flight or a mod taking it over carries it on from exactly here.
pub(crate) fn bind_camera(cam: &mut FlyCamera, b: &SystemBody) {
    cam.velocity = DVec3::ZERO;
    cam.travel = None;
    cam.track = false;
    cam.hold_agl = None;
    cam.follow = Some(Follow::automatic(b.obj, b.pos, b.orient));
}

/// The frame's keys for the walking player, the cursor, V and the Q menu. Nothing else sees his keys' presses.
#[allow(clippy::too_many_arguments)]
pub(crate) fn read_input(
    mut input: ResMut<WalkInput>,
    mut sb: ResMut<Sandbox>,
    mut control: ResMut<ModControl>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut buttons: ResMut<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    mut egui: EguiContexts,
    window: Single<(&mut Window, &mut CursorOptions), With<PrimaryWindow>>,
    cfg: Res<EngineConfig>,
    hold: Res<crate::camera::FlightHold>,
) {
    let (mut window, mut cursor) = window.into_inner();
    let sb = &mut *sb;
    let real = crate::mods::real_window(&cfg);
    let focused = !real || window.focused;
    let typing = egui.ctx_mut().map(|c| c.egui_wants_keyboard_input()).unwrap_or(false);
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    let alt = keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
    *input = WalkInput::default();
    // V: the free flight's switch and nothing else (not while a ship is flown: its keys are its own).
    if !typing && !hold.0 && keys.just_pressed(KeyCode::KeyV) && !(ctrl || alt) {
        input.toggle_flight = true;
        keys.clear_just_pressed(KeyCode::KeyV);
    }
    // Q held: the menu, walking or playing a mod. (In free flight Q stays the roll key; in the Sidewinder's seat it is a thruster.)
    let menu = (!typing && focused && !matches!(sb.mode, Mode::Fly | Mode::Pilot) && keys.pressed(KeyCode::KeyQ)) || (sb.dev_menu && !matches!(sb.mode, Mode::Fly | Mode::Pilot));
    if sb.menu != menu {
        sb.menu = menu;
    }
    if control.spawn_menu != menu {
        control.spawn_menu = menu;
    }
    let walking = sb.mode == Mode::Walk;
    if control.walker != walking {
        control.walker = walking;
    }
    // The main menu is up (`main_menu.rs`, which has already taken every key this frame): the cursor is free and egui has the
    // mouse, as with the Q menu, but nothing of it is drawn here.
    let main = control.main_menu;
    let menu = menu || main;
    let st = &mut sb.cursor;
    if st.focused != Some(focused) {
        if focused {
            st.regain = crate::mods::SWALLOW_FRAMES;
        }
        st.focused = Some(focused);
    }
    if (st.menu && !menu) || (walking && !st.walking) {
        st.regain = crate::mods::SWALLOW_FRAMES;
    }
    st.menu = menu;
    let was_walking = std::mem::replace(&mut st.walking, walking);
    if !walking {
        if was_walking && real && sb.mode == Mode::Fly {
            cursor.grab_mode = CursorGrabMode::None;
            cursor.visible = true;
        }
        return;
    }
    // No text field keeps the keys while he walks with the cursor locked. (Under the main menu the Options window may have one.)
    if !menu {
        crate::mods::drop_text_focus(&mut egui);
    }
    if !typing && focused {
        let held = |k: KeyCode| keys.pressed(k);
        let axis = |plus: KeyCode, minus: KeyCode| (held(plus) as i8 - held(minus) as i8) as f32;
        input.forward = axis(KeyCode::KeyW, KeyCode::KeyS);
        input.side = axis(KeyCode::KeyD, KeyCode::KeyA);
        input.jump = held(KeyCode::Space);
        input.duck = ctrl;
        input.sprint = shift;
        input.walk = alt;
        input.use_pressed = keys.just_pressed(KeyCode::KeyE);
        input.use_held = held(KeyCode::KeyE);
        input.reload_pressed = keys.just_pressed(KeyCode::KeyR);
        input.reload = held(KeyCode::KeyR);
        input.undo_pressed = keys.just_pressed(KeyCode::KeyZ);
        input.flashlight_pressed = keys.just_pressed(KeyCode::KeyF);
        const SLOTS: [KeyCode; 9] = [KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3, KeyCode::Digit4, KeyCode::Digit5, KeyCode::Digit6, KeyCode::Digit7, KeyCode::Digit8, KeyCode::Digit9];
        input.slot = SLOTS.iter().position(|k| keys.just_pressed(*k)).map(|i| i as u8 + 1);
        if !menu && st.regain == 0 {
            input.attack = buttons.pressed(MouseButton::Left);
            input.attack_pressed = buttons.just_pressed(MouseButton::Left);
            input.attack2 = buttons.pressed(MouseButton::Right);
            input.attack2_pressed = buttons.just_pressed(MouseButton::Right);
            if real {
                input.mouse = motion.delta;
                input.wheel = crate::mods::wheel_notches(&scroll);
            } else {
                // (A test run: its buttons count, the real mouse's motion doesn't.)
            }
        }
    }
    // Nothing else sees these keys' presses (Space pauses the clock, 1-4 change the flight mode, G goes to the selection...).
    const HIS: [KeyCode; 23] = [
        KeyCode::Space,
        KeyCode::KeyW,
        KeyCode::KeyA,
        KeyCode::KeyS,
        KeyCode::KeyD,
        KeyCode::KeyQ,
        KeyCode::KeyE,
        KeyCode::KeyR,
        KeyCode::KeyF,
        KeyCode::KeyZ,
        KeyCode::KeyX,
        KeyCode::KeyC,
        KeyCode::KeyG,
        KeyCode::KeyT,
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
    ];
    for k in HIS {
        keys.clear_just_pressed(k);
    }
    if !menu {
        for b in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
            buttons.clear_just_pressed(b);
            buttons.clear_just_released(b);
        }
    }
    if real {
        // (winit's lock: through `None` at the window's middle, then `Locked`: `mods::grab_cursor`, the hero's and the seat's too.)
        let free = menu || !focused;
        crate::mods::grab_cursor(&mut window, &mut cursor, free, st.regain);
        if cursor.visible != free {
            cursor.visible = free;
        }
    }
    st.regain = st.regain.saturating_sub(1);
}

/// With the cursor locked a click must not press whatever egui has under it; with the Q menu or the main menu open everything
/// reaches it.
fn strip_egui_input(sb: Res<Sandbox>, control: Res<ModControl>, mut q: Query<&mut bevy_egui::EguiInput, With<PrimaryEguiContext>>) {
    if !sb.walking() {
        return;
    }
    let menus = sb.menu || control.main_menu;
    for mut input in &mut q {
        input.events.retain(|e| crate::mods::reaches_egui(e, menus));
    }
}

/// The world's answer to the player's hull traces.
struct Tracer<'a> {
    world: &'a mut SandboxWorld,
}

impl Tracer<'_> {
    fn hull(ducked: bool) -> Vec3 {
        let h = if ducked { HULL_HEIGHT_DUCK } else { HULL_HEIGHT };
        Vec3::new(HULL_HALF, HULL_HALF, h * 0.5) * UNIT_M
    }

    // A box swept over a height field can catch an internal triangle edge.
    // A wall normal there can turn a sprint into a jump. Only substitute
    // the surface slope where both sides of each axis are gentle.
    fn gentle_ground(grid: &TerrainGrid, p: Vec3) -> Option<Vec3> {
        let d = grid.cell * 0.05;
        let z = grid.height(p.x, p.y)?;
        let east = grid.height(p.x + d, p.y)? - z;
        let west = z - grid.height(p.x - d, p.y)?;
        let north = grid.height(p.x, p.y + d)? - z;
        let south = z - grid.height(p.x, p.y - d)?;
        let steepest = east.abs().max(west.abs()).hypot(north.abs().max(south.abs()));
        (steepest < 0.31 * d).then(|| Vec3::new(-east - west, -north - south, 2.0 * d).normalize())
    }
}

impl movement::MoveWorld for Tracer<'_> {
    fn trace(&self, start: Vec3, end: Vec3, ducked: bool) -> movement::Trace {
        let half = Self::hull(ducked);
        let centre = |p: Vec3| p * UNIT_M + Vec3::Z * half.z;
        if start == end {
            let blocked = self.world.box_blocked(centre(start), half - Vec3::splat(0.0005));
            return movement::Trace { fraction: if blocked { 0.0 } else { 1.0 }, end: start, normal: Vec3::ZERO, start_solid: blocked, hit: None };
        }
        let Some(mut hit) = self.world.sweep_box(centre(start), centre(end), half) else { return movement::Trace::clear(end) };
        let way = end - start;
        if hit.met == Met::Ground && hit.normal.z < 0.94 && (way.x != 0.0 || way.y != 0.0) {
            let ice = self.world.ice_at(hit.point);
            if let Some(n) = ice.or_else(|| self.world.terrain()).and_then(|grid| Self::gentle_ground(grid, hit.point)) {
                // A diver can also meet the underside of the ice.
                hit.normal = if ice.is_some() && centre(start).z < hit.point.z { -n } else { n };
            }
        }
        let len = way.length();
        // Stop a hair short of it, so the next move along it starts clear.
        let into = (-(way / len).dot(hit.normal)).max(0.05);
        let free = (len * hit.fraction - SKIN / into).max(0.0);
        let fraction = (free / len).min(1.0);
        let what = match hit.met {
            Met::Ground | Met::Solid(_) => movement::Hit::World,
            Met::Prop(id) => movement::Hit::Prop(id, self.world.velocity_at(id, hit.point) / UNIT_M),
        };
        movement::Trace { fraction, end: start + way * fraction, normal: hit.normal, start_solid: false, hit: Some(what) }
    }

    fn touch(&mut self, prop: u32, _at: Vec3, velocity: Vec3, normal: Vec3) {
        // Walking into a prop shoves it, as the player's physics shadow does in Source: up to a walking pace, and what is
        // heavier than he can push (`SetPushMassLimit` 350 kg) hardly at all.
        let Some((centre, v)) = self.world.motion(prop) else { return };
        let Some(mass) = self.world.prop(prop).map(|p| p.mass) else { return };
        let push = (-velocity.dot(normal) * UNIT_M).min(2.2);
        let along = -normal;
        let gain = push - v.dot(along);
        if gain > 0.0 {
            let share = (350.0 / mass).min(1.0);
            self.world.impulse(prop, along * (gain * mass * share * 0.6), centre);
        }
    }
}

/// The body a point is nearest the surface of, among those he could walk on: solid ground the port has heights for.
fn walkable_near<'a>(bodies: &'a Query<(&SystemBody, Option<&Terrain>)>, pos: se_core::upos::UPos) -> Option<(&'a SystemBody, &'a Terrain, f64)> {
    bodies
        .iter()
        .filter_map(|(b, t)| {
            let t = t?;
            if b.star || b.gone || b.radius_m <= 0.0 || t.proc.kind.is_giant() {
                return None;
            }
            let h = b.from_shape(b.orient.inverse() * pos.delta_m(b.pos)).length() - b.radius_m;
            (h < b.radius_m * WALK_REACH_RADII).then_some((b, t, h))
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))
}

/// The ground's height in a frame at a point of it (metres over the frame's anchor's level), the body drawn at `size`;
/// `None` where no ground is loaded.
fn ground_z(frame: &LocalFrame, size: Size, radius: f64, x: f64, y: f64, mut bed: impl FnMut(DVec3) -> Option<f64>) -> Option<f32> {
    // Always sample the solid bed. The skater's mean waterline and the
    // swimmer's moving waterline are both handled separately.
    vertical_sample(frame, x, y, |point| {
        let dir = (point / size.shape).try_normalize()?;
        let h = bed(dir)? * (size.radius_m / radius);
        Some((size.radius_m + h) * (dir * size.shape).length())
    })
}

// Up on an oblate moon isn't radial. Projecting the ground towards the
// centre can sample a different hill several metres from a player's feet.
// Follow the local vertical, repeating only if the lateral error matters.
fn vertical_sample(frame: &LocalFrame, x: f64, y: f64, mut radius: impl FnMut(DVec3) -> Option<f64>) -> Option<f32> {
    let origin = frame.to_body(DVec3::new(x, y, 0.0));
    let up = frame.axes.z_axis;
    let mut z = 0.0;
    for _ in 0..4 {
        let point = origin + up * z;
        let radial = point.try_normalize()?;
        let step = (radius(point)? - point.length()) / radial.dot(up).max(0.5);
        z += step;
        if step.abs() < 0.002 || radial.cross(up).length_squared() * step * step < 0.0001 {
            break;
        }
    }
    Some(z as f32)
}

/// The body's size as drawn now.
fn size_of(b: &SystemBody) -> Size {
    Size { radius_m: b.radius_m, shape: b.shape }
}

/// The point of the ground under (or over) a body-frame point; `None` where no ground is loaded.
fn ground_under(b: &SystemBody, t: &Terrain, point: DVec3) -> Option<DVec3> {
    let dir = b.from_shape(point).try_normalize()?;
    let center = b.to_drawn(dir * t.radius);
    let h = t.landing_surface(&footprint(b, center))?;
    Some(b.to_drawn(dir * (t.radius + h)))
}

/// Both ends of every grid interval used by the player hull, including
/// corners. A standing player may be exactly on a tile or cube boundary.
pub(crate) fn footprint(b: &SystemBody, point: DVec3) -> [DVec3; 9] {
    let basis = LocalFrame::at(b.obj, b.shape, point).axes;
    let span = GRID_CELL as f64 + (HULL_HALF * UNIT_M) as f64;
    std::array::from_fn(|i| {
        let (x, y) = ((i % 3) as f64 - 1., (i / 3) as f64 - 1.);
        b.from_shape(point + basis * DVec3::new(x * span, y * span, 0.)).normalize_or_zero()
    })
}

/// What stands round him: the probe's newest list of buildings and trees with the body it is on, the trees' trunks, and
/// the buildings the Viltrumite hero broke (`solids.rs`).
struct Near<'a> {
    list: Option<(&'a [ProbeBuilding], u32, ObjectRef)>,
    lib: &'a ScatterLibrary,
    broken: Option<&'a crate::viltrumite::breakable::BrokenSet>,
}

/// One frame of the sandbox: the modes' changes, the ground field, the ticks (his move, then the props'), and the camera.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sandbox_step(
    time: Res<Time<Real>>,
    data: Res<SeData>,
    input: Res<WalkInput>,
    mut sb: ResMut<Sandbox>,
    mut cam: ResMut<FlyCamera>,
    mut control: ResMut<ModControl>,
    mut msg: ResMut<crate::messages::Messages>,
    (mut probe, mut ask, lib, broken): (ResMut<BuildingProbe>, ResMut<ProbeAsk>, Res<ScatterLibrary>, Option<Res<crate::viltrumite::breakable::BrokenSet>>),
    bodies: Query<(&SystemBody, Option<&Terrain>)>,
    overrides: Res<crate::throw::BodyOverrides>,
) {
    let sb = &mut *sb;
    sb.events.clear();

    // Leaving first person (for a mod, or for free flight) happens at the end of this frame: the camera is written once more
    // where his eyes are and bound to the body there, so whatever takes it carries it on from the right place. (The body moves
    // 500 m a frame round the Sun: a camera left where last frame had it is that far off.)
    let mut leave = None;
    if control.hero && sb.mode != Mode::Hero {
        // (The Sidewinder's seat is released when a mod takes over from it: its mode is never gone back to, walking is.)
        sb.before_hero = if sb.mode == Mode::Pilot { Mode::Walk } else { sb.mode };
        if sb.mode == Mode::Walk {
            leave = Some(Mode::Hero);
        } else {
            sb.mode = Mode::Hero;
        }
    } else if !control.hero && sb.mode == Mode::Hero {
        sb.mode = Mode::Fly;
        if sb.before_hero == Mode::Walk {
            walk_from_camera(sb, &mut cam, &bodies, &mut msg);
        }
    }
    // Into the Sidewinder's seat (`sidewinder/`): first person is left at the end of this frame, as for the hero. (Getting out
    // is the Sidewinder's: it sets him down beside the ship, `set_down`.)
    if control.pilot && sb.mode == Mode::Walk && leave.is_none() {
        leave = Some(Mode::Pilot);
    }
    // The Skate 3 mod turned on in free flight: on foot at the camera first (he skates from there), or the mod goes off.
    if control.skate && sb.mode == Mode::Fly && !input.toggle_flight && !walk_from_camera(sb, &mut cam, &bodies, &mut msg) {
        control.request_off();
    }
    // V.
    if input.toggle_flight {
        match sb.mode {
            Mode::Walk if leave.is_none() => {
                if control.skate {
                    // Free flight takes over from the skater: the mod goes off, and V again is on foot.
                    control.request_off();
                }
                leave = Some(Mode::Fly);
                msg.show("Free flight: on (V)".to_string());
                info!("sandbox: V: free flight on");
            }
            Mode::Walk => {}
            Mode::Fly => {
                if walk_from_camera(sb, &mut cam, &bodies, &mut msg) {
                    msg.show("Free flight: off (V)".to_string());
                    info!("sandbox: V: free flight off, on foot again");
                }
            }
            Mode::Hero => {
                // The mod's hero goes, and the free flight is what's left: V again walks.
                control.request_off();
                sb.before_hero = Mode::Fly;
                msg.show("Free flight: on (V)".to_string());
            }
            // (Seated, V is Elite's: the free flight is off until he gets out.)
            Mode::Pilot => {}
        }
    }
    if sb.log_state && (sb.mode != Mode::Walk || sb.world.is_none()) {
        sb.log_state = false;
        info!(
            "sandbox: mode {:?}, pending {}, a mod on: {}, props {}; the camera {:.2} m from the nearest surface, bound {}",
            sb.mode,
            sb.pending.is_some(),
            control.hero,
            sb.world.as_ref().map_or(0, |w| w.prop_count()),
            cam.nearest_surface,
            cam.follow.is_some()
        );
    }
    let lost = {
        // (The list carried to the body's size now: `throw::BodyOverrides`.)
        let listed = probe.body.filter(|_| probe.arrived).and_then(|e| bodies.get(e).ok()).map(|(b, _)| (probe.list_on(b), b.obj));
        let near = Near { list: listed.as_ref().map(|(l, obj)| (&l[..], probe.list_seq, *obj)), lib: &lib, broken: broken.as_deref() };
        world_frame(sb, &mut cam, (&data, &overrides), &input, time.delta_secs().min(0.25), &bodies, &near)
    };
    // The buildings and trees round him, for the frames to come (the list comes back 3-5 frames after it is asked for).
    if sb.mode == Mode::Walk && sb.placed && sb.pending.is_none() && sb.world.is_some() && leave.is_none() && !lost {
        ask.capsule = Some(ProbeCapsule { from: cam.pos, to: cam.pos, margin_m: solids::BUILDING_REACH_M, both: false, trees_m: solids::TREE_REACH_M });
    }
    if let Some(to) = leave.or(lost.then_some(Mode::Fly)).filter(|_| sb.mode == Mode::Walk) {
        if to == Mode::Fly {
            // (Nothing asks the probe now; a mod that takes over asks for itself. What is solid stays as it is.)
            probe.clear();
            // The free flight's assigned velocity is whatever it was left at (100 km/s at a fresh start): from standing on
            // the ground that is a kilometre a frame. A running pace to begin with, as SE sets on landing; the wheel changes it.
            sb.free_flight(&mut cam, true);
        } else {
            sb.mode = to;
            sb.pending = None;
            if let Some(w) = sb.world.as_mut() {
                w.park_player();
            }
        }
    }
    if control.walker != (sb.mode == Mode::Walk) {
        control.walker = sb.mode == Mode::Walk;
    }
}

/// The frame's work on the world: where he's to be set down, the ground field, the ticks, the camera. `true` if he walks
/// and the body under him has gone (its system left, or the body destroyed: `throw::BodyOverrides`; free flight takes over).
fn world_frame(
    sb: &mut Sandbox,
    cam: &mut FlyCamera,
    (data, overrides): (&SeData, &crate::throw::BodyOverrides),
    input: &WalkInput,
    dt: f32,
    bodies: &Query<(&SystemBody, Option<&Terrain>)>,
    near: &Near,
) -> bool {
    // The body the world is on (or is to be on).
    let obj = sb.pending.map(|p| p.obj).or(sb.world.as_ref().map(|w| w.frame.obj));
    let found = obj.and_then(|o| bodies.iter().find(|(b, _)| b.obj == o && !b.gone)).and_then(|(b, t)| Some((b, t?)));
    let Some((b, terrain)) = found else {
        // Its system has gone (a trip to another star in free flight): the props go with it. (At the very start the
        // bodies aren't made yet: he waits.)
        if sb.world.is_some() && sb.mode != Mode::Walk {
            sb.world = None;
            sb.build = None;
        }
        return sb.mode == Mode::Walk && sb.pending.is_none() && sb.world.is_some();
    };
    let gm = G * body_mass_now(data, overrides, b);

    // Set down where he was asked to be, once there is ground there. Until then the camera waits at the spot, on the body.
    if let Some(p) = sb.pending.map(|p| p.on(b)) {
        if sb.mode == Mode::Walk {
            cam.pos = b.pos.offset_m(b.orient * p.cam_point);
            cam.rot = (b.orient * p.cam_rot).normalize();
            bind_camera(cam, b);
        }
        if let Some(ground) = ground_under(b, terrain, p.point) {
            let eyes_up = (p.point.length() - ground.length()).max(0.0);
            let frame = LocalFrame::at(b.obj, b.shape, ground);
            match sb.world.as_mut().filter(|w| w.frame.obj == b.obj) {
                Some(w) => {
                    w.clear_terrain();
                    w.rebase(frame);
                }
                None => sb.world = Some(SandboxWorld::new(frame, TICK)),
            }
            if let Some(w) = sb.world.as_mut() {
                w.made_for(size_of(b));
            }
            sb.build = None;
            sb.footing_seen = u64::MAX;
            let mut feet = if p.eyes { (eyes_up as f32 / UNIT_M - movement::VIEW_Z).max(0.0) } else { 0.0 };
            sb.swim = default();
            sb.swim.arriving = !p.eyes && terrain.has_ocean;
            let contact = crate::ocean::sample(b, terrain, ground);
            if let Some(sample) = contact {
                // V keeps the eyes at their old depth, even on a deep ocean. A fresh
                // landing starts at the local waterline, never kilometres below it.
                let above = if p.eyes {
                    (p.point.length() - ground.length()) * frame.axes.z_axis.dot(ground.normalize()) - (movement::VIEW_Z * UNIT_M) as f64
                } else {
                    sample.depth_m - water::FLOAT_DEPTH as f64
                };
                feet = (above.max(sample.depth_m - sample.column_m) as f32) / UNIT_M;
                sb.swim.arriving = false;
            }
            sb.player = Player::at(Vec3::new(0.0, 0.0, feet + 1.0));
            sb.step_dist = 0.0;
            sb.step_left = true;
            sb.last_ground = None;
            sb.prev_origin = sb.player.origin;
            sb.prev_view_z = movement::VIEW_Z;
            match p.heading {
                Some(h) => {
                    // From north, clockwise, to Source's yaw from east, turning left.
                    sb.yaw = (90.0 - h).to_radians();
                    sb.pitch = 0.0;
                }
                None => {
                    let f = (frame.axes.transpose() * (p.cam_rot * DVec3::NEG_Z)).as_vec3();
                    sb.yaw = f.y.atan2(f.x);
                    sb.pitch = f.z.clamp(-1.0, 1.0).asin();
                }
            }
            sb.pending = None;
            sb.placed = false;
            let (lat, lon) = lat_lon((ground / b.shape).normalize());
            let land = (ground / b.shape).length() - b.radius_m;
            info!(
                "sandbox: set down on {} at {:.4} {:.4}, {:.1} m over the ground, which is {land:.0} m over the body's radius{}",
                data.catalog.display_name(b.obj),
                lat,
                lon,
                feet * UNIT_M,
                // (The sea where it is drawn: a crater a collision dried below its level is ground.)
                if contact.is_some() || (terrain.sea.is_none() && terrain.sea_at((ground / b.shape).normalize()) == Some(true)) { " (the sea)" } else { "" }
            );
        }
    }
    // (Out of `sb` while the frame works on both.)
    let Some(mut world) = sb.world.take() else { return false };
    step_world(sb, &mut world, b, terrain, gm, input, dt, cam, data, near);
    sb.world = Some(world);
    false
}

/// The body under the world is drawn at another size or shape since the last frame (`throw::BodyOverrides`; a collision
/// changes it a little every frame): everything is carried with its ground (`SandboxWorld::resize`). The frame and the
/// ground field are the ones as made carried to the size now, and he, the props and the buildings and trees go with the
/// ground under them, each keeping its height over it in metres. He and the props are kept in f64 as where they are on the
/// field as made (`world::Carried`), so nothing drifts however small or many the changes; on a body that keeps its shape
/// the map is a plain scale about the body's centre, which keeps his latitude and longitude. A field being sampled is
/// sampled for the size it began at and carried when done (`keep_ground_field`). When the carried field may be off the
/// true ground by more than `CARRY_ERROR_M` (a change of shape stretches it unevenly) a new one is asked for.
fn resize_world(sb: &mut Sandbox, world: &mut SandboxWorld, b: &SystemBody) {
    let now = size_of(b);
    let Some(was) = world.size().filter(|s| *s != now) else {
        // (The one test a frame while nothing changes. A world whose size isn't known yet takes this one.)
        if world.size().is_none() {
            world.resize(now);
        }
        return;
    };
    let from = world.frame;
    let him = world.follow(sb.carried, sb.player.origin, UNIT_M as f64);
    // The Skate 3 mod's simulation keeps its own ground: it is told how far the ground under him moved (`ground_moved`).
    let skate_ground = sb.skate.is_some().then(|| {
        let o = sb.player.origin * UNIT_M;
        from.to_body(DVec3::new(o.x as f64, o.y as f64, world.terrain().and_then(|g| g.height(o.x, o.y)).unwrap_or(o.z) as f64))
    });
    let Some(r) = world.resize(now) else { return };
    let mut him = him;
    let o = world.place(&mut him);
    sb.prev_origin = if sb.prev_origin == sb.player.origin { o } else { sb.prev_origin + (o - sb.player.origin) };
    sb.player.origin = o;
    sb.carried = Some(him);
    if let Some(turn) = r.turn {
        sb.player.velocity = turn * sb.player.velocity;
    }
    if let (Some(sk), Some(ground)) = (sb.skate.as_mut(), skate_ground) {
        let ratio = (now.shape * now.radius_m) / (was.shape * was.radius_m);
        sk.ground_moved((ground * ratio - ground).dot(from.axes.z_axis));
    }
    let half = Tracer::hull(sb.player.ducked);
    let box_now = (sb.mode == Mode::Walk && sb.placed).then(|| (sb.player.origin * UNIT_M + Vec3::Z * half.z, half));
    let push = sb.solids.carry(world, r.from, r.turn, box_now) / UNIT_M;
    sb.player.origin += push;
    sb.prev_origin += push;
    if r.error_m > CARRY_ERROR_M {
        sb.remake = true;
    }
}

/// The ground field under him: made when there is none, when he has walked off from the anchor, when the terrain under
/// it changed (finer nodes arrive over the first half minute), and when a body changing size has carried it down to under
/// `FIELD_SHARE_MIN` of its size or too far off the true ground (`resize_world`). `at`: where he stands in the frame (m) as
/// the frame began. The distances that decide it are the field's as carried: off it he would stand on nothing, so near
/// its edge a new one is sampled at once, and off it he is held where he is (not placed) until one covers him.
fn keep_ground_field(sb: &mut Sandbox, world: &mut SandboxWorld, b: &SystemBody, terrain: &Terrain, walking: bool, at: DVec3) {
    let field_half = world.terrain().map(|g| g.half() as f64);
    let share = field_half.map_or(1.0, |h| (h / FIELD_HALF_M).min(1.0));
    let reach = REBASE_M.min(b.radius_m * REBASE_RADII) * share;
    // How far inside the field's edge he is (m; under 0 off it).
    let inside = field_half.map(|h| h - at.x.abs().max(at.y.abs()));
    let edge = walking && inside.is_some_and(|i| i < FIELD_EDGE_M);
    if walking && sb.placed && inside.is_some_and(|i| i < 0.0) {
        sb.placed = false;
        info!("sandbox: off the ground field ({:.2} m past its edge): held there until a new one covers him", -inside.unwrap_or(0.0));
    }
    // A collision's dent changed under the field (a new CPU copy of its ground, `throw/surface/walk.rs`): checked at once,
    // and a change he would feel is a new field at once (one being sampled had the old ground in it), so he stands on the
    // drawn ground and is carried with it (`replace_ground` keeps everyone's height over it) the frame the copy comes.
    if terrain.dent_revision() != sb.dent_seen {
        sb.dent_seen = terrain.dent_revision();
        if sb.pending.is_none() && world.terrain().is_some() && terrain_change(world, b, terrain) > DENT_NOW_M {
            sb.build = None;
            sb.remake = true;
            sb.build_now = true;
        }
    }
    if sb.build.is_none() && sb.pending.is_none() {
        let far = walking && at.truncate().length() > reach;
        let stale = world.terrain().is_some() && {
            sb.check_in = sb.check_in.saturating_sub(1);
            sb.check_in == 0 && {
                sb.check_in = 40;
                terrain_change(world, b, terrain) > 0.03
            }
        };
        let small = share < FIELD_SHARE_MIN;
        if !world.has_ground() || far || stale || small || sb.remake {
            let frame = if far {
                // At the ground under him (his feet may be in the air).
                let here = world.frame.to_body(at);
                ground_under(b, terrain, here).map(|g| LocalFrame::at(b.obj, b.shape, g))
            } else {
                Some(world.frame)
            };
            if let Some(frame) = frame {
                sb.remake = false;
                let mut ground = terrain.collision_sampler();
                if walking {
                    let points = footprint(b, world.frame.to_body(at));
                    ground.align_contact(&points);
                }
                sb.build = Some(Build {
                    frame, size: size_of(b), ground,
                    heights: Vec::with_capacity(GRID_N * GRID_N), board: None, row: 0, spent: std::time::Duration::ZERO,
                });
            }
        }
    }
    if let Some(build) = sb.build.as_mut() {
        // (The first field of a place is made at once: he's waiting for it. So is one he would run off the last before.)
        let rows = if world.has_ground() && !edge && !sb.build_now { GRID_ROWS_A_FRAME } else { GRID_N };
        let started = std::time::Instant::now();
        let failed = build.sample_rows(terrain.radius, rows).is_none();
        build.spent += started.elapsed();
        if failed {
            sb.build = None;
        } else if build.row >= GRID_N {
            let build = sb.build.take().unwrap();
            sb.build_now = false;
            if build.spent.as_millis() > 60 {
                // (About 26,000 heights: 15 ms as measured. Much more would be felt as he walks.)
                info!("sandbox: a ground field took {} ms to sample", build.spent.as_millis());
            }
            // He keeps his height over the ground through the change, as the props do (`replace_ground`).
            let o = sb.player.origin * UNIT_M;
            let bed_contact = sb.skate.is_none() && sb.player.on_ground() && world.over_water(o.x, o.y)
                && world.ice_height(o.x, o.y).is_none_or(|z| o.z < z - 0.5);
            let over = world.terrain().and_then(|old| {
                // Until a new tile arrives a coast can show as land. Carry
                // the player with that shoreline, not a newly exposed abyss.
                let reference = if bed_contact { old.height(o.x, o.y)? } else { world.board_height(o.x, o.y)? };
                Some(o.z - reference)
            });
            let board = build.board.map(|heights| TerrainGrid { n: GRID_N, cell: GRID_CELL, heights });
            if let Some(from) = world.replace_ground(build.frame, build.size, TerrainGrid { n: GRID_N, cell: GRID_CELL, heights: build.heights }, board) {
                // The player goes with the frame.
                let to = world.frame;
                let turn = (to.axes.transpose() * from.axes).as_mat3();
                let shift = |p: Vec3| (to.from_body(from.to_body(p.as_dvec3() * UNIT_M as f64)) / UNIT_M as f64).as_vec3();
                sb.player.origin = shift(sb.player.origin);
                sb.prev_origin = shift(sb.prev_origin);
                sb.player.velocity = turn * sb.player.velocity;
                // (The Skate 3 mod's simulation keeps its own ground: nothing of it moves.)
            }
            world.lift_onto_ground();
            let o = sb.player.origin * UNIT_M;
            let bed = world.terrain().and_then(|t| t.height(o.x, o.y));
            let floor = if bed_contact { bed } else { world.board_height(o.x, o.y) };
            if let (Some(agl), Some(h)) = (over, floor) {
                let agl = if agl < 0.0 && terrain.has_ocean { agl.max(bed.unwrap_or(h) - h) } else { agl };
                // The Skate 3 mod's simulation keeps its own ground: it follows the change under him (`ground_moved`).
                if let Some(sk) = sb.skate.as_mut() {
                    sk.ground_moved((h + agl - o.z) as f64);
                }
                let dz = (h + agl - o.z) / UNIT_M;
                if dz.abs() > 0.1 {
                    sb.player.origin.z += dz;
                    sb.prev_origin.z += dz;
                }
            }
            if walking && sb.skate.is_none() {
                let height = if sb.player.ducked { HULL_HEIGHT_DUCK } else { HULL_HEIGHT };
                world.carry_player(sb.player.origin * UNIT_M, height * UNIT_M);
            }
            if walking && !sb.placed {
                sb.placed = true;
                sb.accumulator = 0.0;
            }
        }
    }
}

fn sync_ice(world: &mut SandboxWorld, b: &SystemBody, terrain: &Terrain) {
    let frame = world.frame;
    let cover = terrain.sea.as_deref().map_or_else(Default::default, |s| s.ice_cover());
    let openings = terrain.sea.as_deref().map(|s| &s.fractures);
    world.sync_pack(cover, openings, |p| water::ice_datum(&frame, size_of(b), terrain, p),
        |p| crate::ocean::ice_level(b, terrain, frame.to_body(p.as_dvec3())),
        |p| b.from_drawn(frame.to_body(p.as_dvec3())));
}

fn walking_eye(sb: &Sandbox) -> Vec3 {
    let k = sb.tick_fraction();
    let origin = if sb.placed { sb.prev_origin.lerp(sb.player.origin, k) } else { sb.player.origin };
    let view_z = sb.prev_view_z + (sb.player.view_z() - sb.player.step_smooth - sb.prev_view_z) * k;
    (origin + Vec3::Z * view_z) * UNIT_M
}

/// The terrain picks its tiles *after* the movement ticks. A new coast
/// underfoot has to carry the actual hull, props and interpolated eyes
/// before this frame is shown. No extra movement tick or water impulse.
/// Changes far from the feet still use the normal background refresh.
pub(crate) fn sync_footing(
    mut cam: ResMut<FlyCamera>,
    sandbox: Option<ResMut<Sandbox>>,
    bodies: Query<(&SystemBody, &Terrain)>,
) {
    if cam.eye_floor_m.is_none() { return; }
    let Some(mut sb) = sandbox else { return };
    if !sb.walking() || !sb.placed || sb.pending.is_some() || sb.skate.is_some() { return; }
    let Some(world) = sb.world.as_ref() else { return };
    let Some((b, terrain)) = bodies.iter().find(|(b, _)| b.obj == world.frame.obj) else { return };
    if terrain.visible_rev == sb.footing_seen { return; }
    let at = sb.player.origin.as_dvec3() * UNIT_M as f64;
    let changed = footing_changed(world, b, terrain, at);
    sb.footing_seen = terrain.visible_rev;
    if !changed { return; }

    let Some(mut world) = sb.world.take() else { return };
    sb.build = None;
    sb.remake = true;
    sb.build_now = true;
    keep_ground_field(&mut sb, &mut world, b, terrain, true, at);
    sync_ice(&mut world, b, terrain);
    sb.eye = walking_eye(&sb);
    cam.pos = b.pos.offset_m(b.orient * world.frame.to_body(sb.eye.as_dvec3()));
    sb.world = Some(world);
}

/// The rest of the frame, once there is a world: its ground field, the ticks and the camera.
#[allow(clippy::too_many_arguments)]
fn step_world(sb: &mut Sandbox, world: &mut SandboxWorld, b: &SystemBody, terrain: &Terrain, gm: f64, input: &WalkInput, dt: f32, cam: &mut FlyCamera, data: &SeData, near: &Near) {
    let walking = sb.mode == Mode::Walk;
    // Only the active planet owns the wave solver. Keep the last wet world
    // suspended in distant free flight instead of dropping floats to the bed.
    if !walking && terrain.sea.is_none() && world.board.is_some() { return; }
    if world.frame.obj == b.obj {
        resize_world(sb, world, b);
    }
    let at = sb.player.origin.as_dvec3() * UNIT_M as f64;
    keep_ground_field(sb, world, b, terrain, walking, at);
    sync_ice(world, b, terrain);

    // The buildings and trees round him, as the probe last listed them: solid (while he walks; off foot they stay as they
    // were, so what leans on them goes on leaning).
    if walking && sb.pending.is_none() {
        let list = near.list.filter(|l| l.2 == world.frame.obj).map(|l| (l.0, l.1));
        let half = Tracer::hull(sb.player.ducked);
        let centre = sb.player.origin * UNIT_M + Vec3::Z * half.z;
        sb.solids.sync(world, list, near.lib, &|k| near.broken.is_some_and(|b| b.has(k)), sb.placed.then_some((centre, half)));
    }

    sb.ground_material = audio::ground_name(terrain.land_plants, sb.solids.buildings > 0);

    // Gravity: the planet's own, at where he is.
    let r = world.frame.to_body(at).length().max(b.radius_m * 0.5);
    sb.gravity = (gm / (r * r)) as f32;
    world.gravity = sb.gravity;
    sb.vars.gravity = sb.gravity / UNIT_M;

    // The view: the mouse turns it at once, whatever the ticks do.
    if walking {
        if let Some((yaw, pitch)) = sb.dev_look.take() {
            sb.yaw = yaw.to_radians();
            sb.pitch = pitch.to_radians();
        }
        if sb.rotating {
            sb.spin = input.mouse;
        } else {
            sb.spin = Vec2::ZERO;
            sb.yaw -= (input.mouse.x * MOUSE_DEG).to_radians();
            sb.pitch = (sb.pitch - (input.mouse.y * MOUSE_DEG).to_radians()).clamp(-89f32.to_radians(), 89f32.to_radians());
            sb.yaw = sb.yaw.rem_euclid(std::f32::consts::TAU);
        }
        // (While skating Z is the controller's LB: `skate::read_pad`.)
        if input.undo_pressed && sb.skate.is_none() {
            sb.requests.push(Request::Undo);
        }
    }

    // The Skate 3 mod: its simulation ticks at its own rate in place of the walker's move; the walker's origin is the board's
    // (the ground field, the solids round him and the light follow it) and his box stands in the props' world there, so the
    // props meet him.
    if walking && sb.placed && sb.skate.is_some() {
        sb.swim.arriving = false;
        let sk = sb.skate.as_mut().unwrap();
        let surface = crate::terrain::snow::SnowSurface { body: b.obj, shape: b.drawn_shape(), terrain };
        sk.frame(world, dt, surface, &mut sb.tracks, &mut sb.spray);
        let (pos, vel) = sk.rider(world);
        if let Some((left, amount, gain, pitch)) = sk.snow.sound.take() {
            sb.crunch(left, amount, gain, pitch, None);
        }
        sb.prev_origin = sb.player.origin;
        sb.player.origin = pos / UNIT_M;
        sb.player.velocity = vel / UNIT_M;
        world.set_player(pos, HULL_HALF * UNIT_M, HULL_HEIGHT * UNIT_M);
        water::board_wake(sb, world, b, terrain, pos, vel, dt);
    }

    // The ticks.
    sb.accumulator += dt;
    let mut impacts = Vec::new();
    let mut ran = 0;
    while sb.accumulator >= TICK && ran < 8 {
        sb.accumulator -= TICK;
        ran += 1;
        sb.ticks += 1;
        if walking && sb.placed && sb.skate.is_none() {
            let cmd = Cmd { forward: input.forward, side: input.side, yaw: sb.yaw, jump: input.jump, duck: input.duck, sprint: input.sprint, walk: input.walk };
            keep_over_ground(&mut sb.player, world);
            unstick(&mut sb.player, world);
            water::clear_ice(&mut sb.player, world, &mut sb.swim);
            sb.prev_origin = sb.player.origin;
            sb.prev_view_z = sb.player.view_z() - sb.player.step_smooth;
            let was_ground = sb.player.on_ground();
            let takeoff = matches!(sb.player.ground, Some(movement::Hit::World));
            let ev = water::move_player(sb, world, b, terrain, &cmd);
            sb.player.velocity = sb.player.velocity.clamp(Vec3::splat(-MAX_VELOCITY), Vec3::splat(MAX_VELOCITY));
            sb.punch.decay(TICK);
            if ev.jumped {
                let snow = if takeoff { snow::contact(sb, world, b, terrain, snow::Action::PushOff) } else { 0.0 };
                sb.events.push(Event::Jump { snow });
            }
            if let Some(speed) = ev.landed {
                let snow = if speed > 45.0 && matches!(sb.player.ground, Some(movement::Hit::World)) {
                    snow::contact(sb, world, b, terrain, snow::Action::Land(speed))
                } else { 0.0 };
                sb.events.push(Event::Land { speed, snow });
                if speed > movement::FALL_PUNCH_SPEED {
                    // `PlayerRoughLandingEffects`: the view rolls.
                    sb.punch.angle.z = (speed * 0.013).min(8.0);
                }
            }
            footsteps(sb, world, b, terrain, was_ground);
            let h = if sb.player.ducked { HULL_HEIGHT_DUCK } else { HULL_HEIGHT };
            world.set_player(sb.player.origin * UNIT_M, HULL_HALF * UNIT_M, h * UNIT_M);
        }
        let first = impacts.len();
        if terrain.has_ocean && world.prop_count() > 0 {
            world.fluid_step(b, terrain, &mut sb.water_events);
        }
        world.step(&mut impacts);
        if world.prop_count() > 0 && terrain.has_snow() {
            let surface = crate::terrain::snow::SnowSurface { body: b.obj, shape: b.drawn_shape(), terrain };
            world.snow_step(surface, sb, &mut impacts[first..]);
        }
    }
    if ran == 8 {
        sb.accumulator = 0.0;
    }
    sb.events.extend(impacts.into_iter().map(Event::PropImpact));

    // (While he waits to be set down elsewhere the camera waits there: `world_frame`.)
    if !walking || sb.pending.is_some() {
        return;
    }
    // The Skate 3 mod: Skate 3's own camera (its camera graph, in the simulation).
    if let Some(sk) = sb.skate.as_mut() {
        let (eye, fwd, up) = sk.camera(world).unwrap_or((sb.eye, sb.forward, Vec3::Z));
        sb.eye = eye;
        sb.forward = fwd;
        let frame = &world.frame;
        let to_world = b.orient * frame.rotation();
        write_eye_camera(cam, b, frame, eye, crate::camera::look_rotation(to_world * fwd.as_dvec3(), to_world * up.as_dvec3()).normalize());
        if sb.log_state {
            sb.log_state = false;
            info!("sandbox: {}", crate::skate::describe(sk));
        }
        return;
    }
    // The camera: his eyes, between the last two ticks.
    let eye = walking_eye(sb);
    let fwd = sb.view_forward(-sb.punch.angle.x, sb.punch.angle.y);
    sb.eye = eye;
    sb.forward = sb.view_forward(0.0, 0.0);
    let frame = &world.frame;
    let to_world = b.orient * frame.rotation();
    let rot = (crate::camera::look_rotation(to_world * fwd.as_dvec3(), to_world * DVec3::Z) * DQuat::from_rotation_z(-(sb.punch.angle.z as f64).to_radians())).normalize();
    write_eye_camera(cam, b, frame, eye, rot);
    if sb.log_state {
        sb.log_state = false;
        log_state(sb, world, data, b);
    }
    if sb.log_where {
        sb.log_where = false;
        log_where(sb, world, data, b, terrain);
    }
}

/// Never under the ground field: found more than `UNDER_M` under its surface (a field made or carried under him while he
/// moved; the planet changing size by tens of percent a frame), he is put back on it, falling no further. A place that is
/// not a number (it never should be) puts him on the ground at the anchor.
fn keep_over_ground(p: &mut Player, world: &SandboxWorld) {
    let Some(grid) = world.terrain() else { return };
    if !p.origin.is_finite() || !p.velocity.is_finite() {
        warn!("sandbox: his place was not a number: put on the ground at the frame's anchor");
        p.origin = Vec3::new(0.0, 0.0, grid.height(0.0, 0.0).unwrap_or(0.0) / UNIT_M);
        p.velocity = Vec3::ZERO;
        return;
    }
    let o = p.origin * UNIT_M;
    if let Some(h) = grid.height(o.x, o.y).filter(|h| o.z < h - UNDER_M) {
        warn!("sandbox: {:.2} m under the ground field: put back on it", h - o.z);
        p.origin.z = h / UNIT_M;
        p.velocity.z = p.velocity.z.max(0.0);
    }
}

/// Through the ground's surface (new ground that rose under a corner of his box on a slope, a landing at a fall's full speed):
/// lifted clear. Inside it no trace would answer sensibly, and he would hang there gathering speed.
fn unstick(p: &mut Player, world: &SandboxWorld) {
    let half = Tracer::hull(p.ducked);
    let centre = p.origin * UNIT_M + Vec3::Z * half.z;
    let inner = half - Vec3::splat(0.003);
    if !world.box_in_ground(centre, inner) {
        return;
    }
    for i in 1..=80 {
        let up = i as f32 * 0.025;
        if !world.box_in_ground(centre + Vec3::Z * up, inner) {
            p.origin.z += up / UNIT_M;
            p.velocity.z = p.velocity.z.max(0.0);
            return;
        }
    }
}

/// V in free flight, or a mod handing the camera back: first person at the camera, if there's a world to stand on near it.
fn walk_from_camera(sb: &mut Sandbox, cam: &mut FlyCamera, bodies: &Query<(&SystemBody, Option<&Terrain>)>, msg: &mut crate::messages::Messages) -> bool {
    let Some((b, _, _)) = walkable_near(bodies, cam.pos) else {
        msg.show("No solid ground near enough to walk on: free flight stays on".to_string());
        return false;
    };
    let point = b.orient.inverse() * cam.pos.delta_m(b.pos);
    sb.pending = Some(Pending { obj: b.obj, point, eyes: true, heading: None, cam_point: point, cam_rot: b.orient.inverse() * cam.rot, drawn: Some(b.drawn_shape()) });
    enter_walk(sb);
    true
}

/// Compare grid vertices, not an interpolated height on a different
/// triangle. Otherwise walking across a static slope could trigger a rebuild.
fn footing_changed(world: &SandboxWorld, b: &SystemBody, t: &Terrain, at: DVec3) -> bool {
    let Some(g) = world.terrain() else { return false };
    let cell = f64::from(g.cell);
    let first = (at.truncate() / cell).round();
    for iy in -1..=1 {
        for ix in -1..=1 {
            let x = (first.x + f64::from(ix)) * cell;
            let y = (first.y + f64::from(iy)) * cell;
            let Some(was) = g.height(x as f32, y as f32) else { continue };
            let Some(now) = ground_z(&world.frame, size_of(b), t.radius, x, y, |dir| t.ground_height(dir)) else { continue };
            if f64::from(now.max(was)) >= at.z - 3.0 && (now - was).abs() > 0.03 {
                return true;
            }
        }
    }
    false
}

/// How far the terrain under the ground field has moved since it was sampled (m, the most of nine points of it against
/// the terrain now: a collision's dent included).
fn terrain_change(world: &SandboxWorld, b: &SystemBody, t: &Terrain) -> f32 {
    let Some(grid) = world.terrain() else { return 0.0 };
    let half = grid.half() * 0.8;
    let mut most = 0.0f32;
    for iy in -1..=1 {
        for ix in -1..=1 {
            let (x, y) = (ix as f32 * half, iy as f32 * half);
            let Some(was) = grid.height(x, y) else { continue };
            let Some(now) = ground_z(&world.frame, size_of(b), t.radius, x as f64, y as f64, |dir| t.ground_height(dir)) else { continue };
            most = most.max((was - now).abs());
        }
    }
    most
}

/// `UpdateStepSound` as Garry's Mod times it (`GM:PlayerStepSoundTime`): a step every so many milliseconds by the speed asked
/// for, only on the ground and moving.
fn footsteps(sb: &mut Sandbox, world: &SandboxWorld, b: &SystemBody, terrain: &Terrain, was_ground: bool) {
    let p = &sb.player;
    let speed = p.velocity.truncate().length();
    if !p.on_ground() || !was_ground {
        sb.step_dist = 0.0;
        return;
    }
    let (walk, _run) = if p.ducked { (60.0, 80.0) } else { (90.0, 220.0) };
    if speed + 0.001 < walk {
        sb.step_dist = 0.0;
        return;
    }
    // Garry's Mod: 400 ms at up to 100 units/s asked for, 350 to 300, 250 beyond, 50 more crouched.
    let ms = if speed <= 100.0 { 400.0 } else if speed <= 300.0 { 350.0 } else { 250.0 } + if p.ducked { 50.0 } else { 0.0 };
    sb.step_dist += TICK * 1000.0;
    if sb.step_dist >= ms {
        sb.step_dist = 0.0;
        let ducked = p.ducked;
        if sb.swim.step(sb.step_left, p, world, b, terrain, &mut sb.water_events) {
            sb.step_left = !sb.step_left;
            return;
        }
        let snow = if matches!(p.ground, Some(movement::Hit::World)) {
            snow::contact(sb, world, b, terrain, snow::Action::Step)
        } else { 0.0 };
        sb.events.push(Event::Step { left: sb.step_left, speed, ducked, snow });
        sb.step_left = !sb.step_left;
    }
}

/// The walking view's projection, after the camera's own is set from `FlyCamera`: Garry's Mod's field of view (the free
/// flight's `fov_deg` is left as the user has it: it is saved with the settings), and the near plane in for the weapon in
/// his hands, 20 to 60 cm from his eyes.
fn near_plane(sb: Res<Sandbox>, mut proj: Query<&mut Projection, With<crate::camera::MainCamera>>) {
    if !sb.walking() && sb.mode != Mode::Pilot {
        return;
    }
    for mut p in &mut proj {
        if let Projection::Perspective(p) = p.as_mut() {
            p.fov = WALK_FOV_DEG.to_radians();
            p.near = p.near.min(0.02);
        }
    }
}

/// The camera at his eyes (`eye`: the sandbox's frame, m), turned by `rot` (the universe's axes) and bound to the body as of
/// this frame (`bind_camera`): the one way the walker and the skater write it.
fn write_eye_camera(cam: &mut FlyCamera, b: &SystemBody, frame: &LocalFrame, eye: Vec3, rot: DQuat) {
    cam.pos = b.pos.offset_m(b.orient * frame.to_body(eye.as_dvec3()));
    cam.rot = rot;
    bind_camera(cam, b);
    cam.eye_floor_m = Some(EYE_FLOOR_M);
}

fn log_state(sb: &Sandbox, world: &SandboxWorld, data: &SeData, b: &SystemBody) {
    let p = &sb.player;
    let d = (world.frame.to_body(p.origin.as_dvec3() * UNIT_M as f64) / b.shape).normalize();
    let (lat, lon) = lat_lon(d);
    let ground = world.terrain().and_then(|t| t.height(p.origin.x * UNIT_M, p.origin.y * UNIT_M));
    info!(
        "sandbox: mode {:?} placed {} on {} at {lat:.5} {lon:.5}; origin {:.1} {:.1} {:.1} u, {:.3} m over the field's ground; velocity {:.1} {:.1} {:.1} u/s (speed {:.1}); ground {:?}; ducked {}; yaw {:.1} pitch {:.1}; gravity {:.3} m/s2; props {}; solid: {} buildings, {} trees ({} pieces, {} waiting for him to step out); tick {}",
        sb.mode,
        sb.placed,
        data.catalog.display_name(b.obj),
        p.origin.x,
        p.origin.y,
        p.origin.z,
        ground.map_or(f32::NAN, |g| p.origin.z * UNIT_M - g),
        p.velocity.x,
        p.velocity.y,
        p.velocity.z,
        p.velocity.truncate().length(),
        p.ground.map(|g| match g {
            movement::Hit::World => "the ground".to_string(),
            movement::Hit::Prop(id, _) => format!("prop {id}"),
        }),
        p.ducked,
        sb.yaw.to_degrees(),
        sb.pitch.to_degrees(),
        sb.gravity,
        world.prop_count(),
        sb.solids.buildings,
        sb.solids.trees,
        world.solid_count(),
        sb.solids.waiting(),
        sb.ticks,
    );
}

/// `sbx where`: his place on the body to the last digit (the direction from its centre in the terrain's frame, so the same
/// on the body at any size), how high he is over the field's ground, how far the frame's anchor is (it follows him), and the
/// size the body is drawn at (`throw::BodyOverrides`).
fn log_where(sb: &Sandbox, world: &SandboxWorld, data: &SeData, b: &SystemBody, terrain: &Terrain) {
    let o = sb.player.origin * UNIT_M;
    let feet = world.frame.to_body(o.as_dvec3());
    let (lat, lon) = lat_lon(b.from_drawn(feet).normalize());
    let over = world.terrain().and_then(|t| t.height(o.x, o.y)).map_or(f32::NAN, |g| o.z - g);
    // The terrain's own answer there (the ground as drawn: a collision's dent in it, `Terrain::set_dent`).
    let (r, _) = ground_on(b.radius_m, b.shape, Some(terrain), feet);
    let dir = b.from_shape(feet).normalize();
    if crate::terrain::snow::trace() {
        terrain.log_snow(dir);
        if let Some((gap, point)) = world.bed_contact(o, Tracer::hull(sb.player.ducked)) {
            let contact = world.frame.to_body(point.as_dvec3());
            let (radius, _) = ground_on(b.radius_m, b.shape, Some(terrain), contact);
            info!(
                "snow: hull grounded {} gap {gap:.4} m, support above centre {:.4} m, terrain error {:.4} m",
                sb.player.on_ground(), point.z - o.z + over, contact.length() - radius
            );
        }
    }
    let dent = terrain.dent().and_then(|d| d.dent_m(dir)).map_or("none".to_string(), |d| format!("{d:.2} m"));
    info!(
        "sandbox: where: on {} at {lat:.9} {lon:.9}, {over:.4} m over the field's ground, {:.4} m over the terrain's (a collision's dent there {dent}), {:.3} m from the frame's anchor (origin {:.4} {:.4} {:.4} m); drawn {:.6} times its catalog size; gravity {:.4} m/s2; tick {}",
        data.catalog.display_name(b.obj),
        feet.length() - r,
        o.length(),
        o.x,
        o.y,
        o.z,
        b.scale(),
        sb.gravity,
        sb.ticks
    );
}

/// `sbx walk [LAT LON [HEADING]]` | `fly` | `look YAW PITCH` | `state` | `where`: test runs have no keyboard or mouse. `walk` alone is V
/// from free flight (first person at the camera); with a place, he's put down there on the selected body. `look` sets the
/// view (degrees: yaw from east turning left, pitch up). `state` logs where he is and how he moves. Keys are pressed with
/// `hero keys KEYS SECS` (`w+shift`, `space`, `ctrl`, `v`, `q`, `1`..`6`, `lmb`, `rmb`).
pub fn dev_command(world: &mut World, arg: &str) {
    if !enabled() {
        warn!("sbx: the sandbox is off (SE_SANDBOX=0)");
        return;
    }
    let mut parts = arg.split_whitespace();
    let verb = parts.next().unwrap_or("").to_ascii_lowercase();
    let rest: Vec<&str> = parts.collect();
    let nums: Vec<f64> = rest.iter().filter_map(|s| s.parse().ok()).collect();
    match verb.as_str() {
        "walk" if nums.len() >= 2 => {
            world.resource_scope(|world, mut sb: Mut<Sandbox>| {
                world.resource_scope(|world, mut cam: Mut<FlyCamera>| {
                    let data = world.resource::<SeData>();
                    let jd = world.resource::<SimTime>().jd;
                    let Some(obj) = cam.selected else {
                        warn!("sbx walk: nothing is selected");
                        return;
                    };
                    let eph = Ephemeris::new(&data.catalog);
                    let shape = DVec3::from_array(body_shape(&data.catalog, obj));
                    place_on(&mut sb, &mut cam, &eph, jd, obj, shape, nums[0], nums[1], nums.get(2).copied().unwrap_or(0.0) as f32);
                });
            });
        }
        "walk" | "fly" => {
            let want = if verb == "walk" { Mode::Walk } else { Mode::Fly };
            if world.resource::<Sandbox>().mode != want {
                world.resource_mut::<WalkInput>().toggle_flight = true;
                // (Read by this frame's `sandbox_step`: `read_input` has already run.)
            }
        }
        "look" if nums.len() >= 2 => world.resource_mut::<Sandbox>().dev_look = Some((nums[0] as f32, nums[1] as f32)),
        "state" => world.resource_mut::<Sandbox>().log_state = true,
        "where" => world.resource_mut::<Sandbox>().log_where = true,
        "water" => water::report(world),
        // spawn NAME: a prop where he looks, by its model's path or the end of it (`oildrum001`).
        "spawn" => {
            let want = rest.first().map(|s| s.to_ascii_lowercase()).unwrap_or_default();
            let found = world.resource::<assets::GmodAssets>().lists.iter().flat_map(|l| l.models.iter()).find(|m| **m == want || assets::prop_name(m).eq_ignore_ascii_case(&want) || m.ends_with(&format!("/{want}.mdl"))).cloned();
            match found {
                Some(path) => world.resource_mut::<Sandbox>().requests.push(Request::Spawn(path)),
                None => warn!("sbx spawn: no prop named '{want}' in the spawn lists"),
            }
        }
        "undo" => world.resource_mut::<Sandbox>().requests.push(Request::Undo),
        "clear" => world.resource_mut::<Sandbox>().requests.push(Request::Clear),
        // menu on|off|spawnlists|weapons|mods: hold the Q menu open, or choose its tab.
        "menu" => match rest.first().copied().unwrap_or("on") {
            "on" => world.resource_mut::<Sandbox>().dev_menu = true,
            "off" => world.resource_mut::<Sandbox>().dev_menu = false,
            tab => world.resource_mut::<menu::Menu>().dev_tab = Some(tab.to_ascii_lowercase()),
        },
        // weapon N: take the Nth weapon of `weapons::WEAPONS` in hand (1: the crowbar).
        "weapon" if !nums.is_empty() => world.resource_mut::<weapons::Arsenal>().take((nums[0] as usize).saturating_sub(1)),
        // props: where every prop is and how it moves.
        "props" => {
            let sb = world.resource::<Sandbox>();
            let Some(w) = sb.world.as_ref() else {
                info!("sandbox: no world");
                return;
            };
            info!("sandbox: {} props, gravity {:.3} m/s2", w.prop_count(), w.gravity);
            let mut props: Vec<_> = w.props().collect();
            props.sort_by_key(|p| p.id);
            for p in props {
                let ground = w.terrain().and_then(|t| t.height(p.now.pos.x, p.now.pos.y));
                let v = w.motion(p.id).map_or(Vec3::ZERO, |m| m.1);
                info!(
                    "sandbox: prop {} ({:?}, {:.0} kg) at {:.2} {:.2} {:.2} m, {:.3} m over the ground, velocity {:.2} {:.2} {:.2} m/s{}{}",
                    p.id,
                    p.surface,
                    p.mass,
                    p.now.pos.x,
                    p.now.pos.y,
                    p.now.pos.z,
                    ground.map_or(f32::NAN, |g| p.now.pos.z - g),
                    v.x,
                    v.y,
                    v.z,
                    if p.frozen { ", frozen" } else { "" },
                    if p.held { ", held" } else { "" },
                );
            }
        }
        // solids: the nearest buildings and trees made solid, with the way to each (the yaw `sbx look` takes).
        "solids" => {
            let sb = world.resource::<Sandbox>();
            let at = sb.player.origin * UNIT_M;
            info!("sandbox: solid: {} buildings, {} trees; he is at {:.1} {:.1} {:.1} m", sb.solids.buildings, sb.solids.trees, at.x, at.y, at.z);
            for (tree, foot, size, waiting) in sb.solids.nearest(at, 8) {
                let d = foot - at;
                info!(
                    "sandbox: a {} {:.1} m off at yaw {:.1}, its foot {:.2} m over his feet, size {:.1} {:.1} {:.1}{}",
                    if tree { "tree" } else { "building" },
                    d.truncate().length(),
                    d.y.atan2(d.x).to_degrees(),
                    d.z,
                    size.x,
                    size.y,
                    size.z,
                    if waiting { " (waiting for him to step out)" } else { "" }
                );
            }
        }
        // arsenal: the weapon in hand and what its view model is playing.
        "arsenal" => info!("sandbox: in hand: {}", world.resource::<weapons::Arsenal>().describe()),
        _ => warn!("sbx: unknown command '{arg}'"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Without the sandbox the one listener turns with the view: a sound placed (as the collision sounds place their
    /// voices: universe axes from the camera) to the right of the view is on the listener's right, whichever way the
    /// view turns.
    #[test]
    fn the_listener_rides_the_view_without_the_sandbox() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let ears = world.spawn((audio::Ears, SpatialListener::default(), Transform::IDENTITY)).id();
        for rot in [DQuat::from_rotation_y(1.2), DQuat::from_euler(EulerRot::YXZ, -2.0, 0.4, 0.3)] {
            world.insert_resource(FlyCamera { rot, ..default() });
            world.run_system_once(ears_follow_view).unwrap();
            let t = *world.get::<Transform>(ears).unwrap();
            let right = (rot * DVec3::X * 100.0).as_vec3();
            assert!((t.rotation.inverse() * right - Vec3::X * 100.0).length() < 1e-3, "{rot:?}");
        }
    }

    #[test]
    fn sprint_over_shallow_snow_drifts_does_not_launch_the_player() {
        let frame = LocalFrame::at(ObjectRef::Body(3), DVec3::ONE, DVec3::Y * 6378137.0);
        let mut world = SandboxWorld::new(frame, TICK);
        let heights = (0..GRID_N * GRID_N).map(|i| {
            let x = (i % GRID_N) as f32 * GRID_CELL;
            let y = (i / GRID_N) as f32 * GRID_CELL;
            0.04 * x + 0.055 * (1.7 * x + 0.8 * y).sin() + 0.025 * (x - y).cos()
        }).collect();
        let grid = TerrainGrid { n: GRID_N, cell: GRID_CELL, heights };
        world.set_terrain(grid);
        let vars = Vars::default();
        let run = Cmd { forward: 1.0, sprint: true, ..default() };
        for north in [0.0, 0.08, 0.21, 0.46] {
            let z = world.terrain().unwrap().height(-38.0, north).unwrap();
            let mut p = Player::at(Vec3::new(-38.0, north, z + 0.12) / UNIT_M);
            for _ in 0..28 {
                movement::player_move(&mut p, &Cmd::default(), &vars, &mut Tracer { world: &mut world }, TICK);
            }
            assert!(p.on_ground());
            for _ in 0..660 {
                unstick(&mut p, &world);
                let event = movement::player_move(&mut p, &run, &vars, &mut Tracer { world: &mut world }, TICK);
                assert!(!event.jumped && event.landed.is_none() && p.on_ground(), "lost contact at {:?}, velocity {:?}", p.origin * UNIT_M, p.velocity);
            }
            assert!(p.origin.x * UNIT_M > 36.0);
            let jump = Cmd { jump: true, ..default() };
            let event = movement::player_move(&mut p, &jump, &vars, &mut Tracer { world: &mut world }, TICK);
            assert!(event.jumped && !p.on_ground() && p.velocity.z > 150.0);
        }
    }

    #[test]
    fn snow_drift_seam_correction_leaves_real_ledge_normals_alone() {
        // Flat to the west, a steep obstacle to the east. Sampling just
        // the average would also miss a narrow ridge with equal slopes.
        for heights in [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0]] {
            let grid = TerrainGrid { n: 3, cell: GRID_CELL, heights: heights.repeat(3) };
            assert!(Tracer::gentle_ground(&grid, Vec3::ZERO).is_none());
            assert!(Tracer::gentle_ground(&grid, Vec3::X * GRID_CELL).is_none());
        }
    }

    #[test]
    fn snow_contact_on_an_oblate_moon_samples_the_slope_under_the_boot() {
        let shape = DVec3::new(1.02, 0.98, 1.0);
        let base = sphere_dir(34.0, -29.0) * 252000.0 * shape;
        let frame = LocalFrame::at(ObjectRef::Body(16), shape, base);
        let target = frame.to_body(DVec3::new(3.0, 1.5, 388.0));
        // A tilted plane through the sole. Its radial intersection at a
        // different latitude is several metres below the boot.
        let n = frame.axes * DVec3::new(0.1, 0.3, 1.0);
        let radius = |p: DVec3| Some(target.dot(n) / p.normalize().dot(n));
        let z = vertical_sample(&frame, 3.0, 1.5, radius).unwrap();
        assert!((z - 388.0).abs() < 0.002, "{z}");
        assert!(vertical_sample(&frame, 0.0, 0.0, |_| None).is_none());
    }

    #[test]
    fn every_spot_is_a_place_on_earth() {
        for (name, lat, lon, heading) in SPOTS {
            assert!((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon) && (0.0..360.0).contains(&heading), "{name}");
            let d = sphere_dir(lat, lon);
            assert!((d.length() - 1.0).abs() < 1e-12);
            assert!((d.y.asin().to_degrees() - lat).abs() < 1e-9);
        }
    }

    #[test]
    fn lat_lon_undoes_sphere_dir() {
        for (lat, lon) in [(0.0, 0.0), (-43.7, 171.9), (51.2, -1.8), (80.0, 135.0), (-2.3, -179.0)] {
            let (a, o) = lat_lon(sphere_dir(lat, lon));
            assert!((a - lat).abs() < 1e-9 && (o - lon).abs() < 1e-9, "{lat} {lon}: {a} {o}");
        }
    }

    #[test]
    fn the_view_looks_where_its_angles_say() {
        let mut sb = Sandbox::default();
        // Yaw 0 looks east, a quarter turn left looks north; pitch looks up.
        assert!((sb.view_forward(0.0, 0.0) - Vec3::X).length() < 1e-6);
        sb.yaw = std::f32::consts::FRAC_PI_2;
        assert!((sb.view_forward(0.0, 0.0) - Vec3::Y).length() < 1e-6);
        sb.pitch = 0.5;
        assert!(sb.view_forward(0.0, 0.0).z > 0.4);
    }

    /// `throw::BodyOverrides` resizing the planet under him, at once and a little every frame (a ramp up and back): he keeps
    /// his place on the body (the direction from its centre) and his height over the ground, so do the props, and the
    /// frame's anchor stays by him.
    #[test]
    fn a_planet_drawn_at_another_size_carries_his_world_with_its_ground() {
        use crate::sandbox::world::{PropShape, Surface};
        const R: f64 = 6.371e6;
        let shape = DVec3::new(1.0, 0.9966, 1.0);
        let ground = |x: f32, y: f32| 0.1 * x - 0.05 * y;
        let grid = TerrainGrid { n: 65, cell: 1.0, heights: (0..65 * 65).map(|i| ground((i % 65) as f32 - 32.0, (i / 65) as f32 - 32.0)).collect() };
        let at = sphere_dir(-34.1, 18.4) * shape * R;
        let mut sb = Sandbox::default();
        let mut w = SandboxWorld::new(LocalFrame::at(ObjectRef::Body(3), shape, at), TICK);
        w.set_terrain(grid);
        w.made_for(Size { radius_m: R, shape });
        sb.player.origin = Vec3::new(7.0, -4.0, ground(7.0, -4.0) + 0.02) / UNIT_M;
        sb.prev_origin = sb.player.origin;
        let crate_at = Vec3::new(-3.0, 5.0, ground(-3.0, 5.0) + 0.25);
        let prop = w.spawn(&PropShape::Box { centre: Vec3::ZERO, half: Vec3::splat(0.25) }, crate_at, Quat::IDENTITY, 20.0, Surface::WoodCrate).unwrap();
        // His direction from the centre (on the terrain's sphere), his and the crate's height over the field's ground.
        let place = |sb: &Sandbox, w: &SandboxWorld| (w.frame.to_body((sb.player.origin * UNIT_M).as_dvec3()) / shape).normalize();
        let over = |w: &SandboxWorld, p: Vec3| p.z - w.terrain().unwrap().height(p.x, p.y).unwrap();
        let (place0, over0, crate0) = (place(&sb, &w), over(&w, sb.player.origin * UNIT_M), over(&w, w.prop(prop).unwrap().now.pos));
        let mut body = SystemBody::new(ObjectRef::Body(3), R, false, se_core::upos::UPos::ZERO, DQuat::IDENTITY, shape);
        let mut resize_to = |sb: &mut Sandbox, w: &mut SandboxWorld, scale: f64| {
            body.radius_m = R * scale;
            resize_world(sb, w, &body);
        };
        let check = |sb: &Sandbox, w: &SandboxWorld, when: &str| {
            let o = sb.player.origin * UNIT_M;
            // (The chord, not `angle_between`: its acos is good to only 1.5e-8 rad, 10 cm on Earth.)
            let moved = (place(sb, w) - place0).length();
            assert!(moved < 1e-9, "{when}: he moved on the body by {moved} rad");
            assert!((over(w, o) - over0).abs() < 1e-3, "{when}: {} m over the ground, not {over0}", over(w, o));
            assert!((over(w, w.prop(prop).unwrap().now.pos) - crate0).abs() < 1e-3, "{when}: the crate");
            assert!(o.truncate().length() < 9.0, "{when}: the anchor is {} m away", o.truncate().length());
        };
        resize_to(&mut sb, &mut w, 0.9);
        check(&sb, &w, "at 0.9");
        assert!((w.frame.anchor - at * 0.9).length() < 1e-5);
        // 20 s at 60 frames a second from 0.9 to 1.1, then back to the catalog's size.
        for f in 1..=1200 {
            resize_to(&mut sb, &mut w, 0.9 + 0.2 * f as f64 / 1200.0);
        }
        check(&sb, &w, "after the ramp");
        resize_to(&mut sb, &mut w, 1.0);
        check(&sb, &w, "back");
        // Back at the size it was made for, exactly where it all was: the frame, he and the crate (`world::Carried`).
        assert_eq!(w.frame.anchor, at);
        assert_eq!(sb.player.origin, Vec3::new(7.0, -4.0, ground(7.0, -4.0) + 0.02) / UNIT_M);
        assert_eq!(w.prop(prop).unwrap().now.pos, crate_at);
        // Changes too small for an f32 (1e-9 of the size a frame, 4 m of Earth's radius over 600 frames) are kept too.
        for f in 1..=600 {
            resize_to(&mut sb, &mut w, 1.0 + 1e-9 * f as f64);
        }
        let o = (sb.player.origin * UNIT_M).as_dvec3();
        let want = DVec3::new(7.0, -4.0, 0.0) * (1.0 + 6e-7);
        assert!((o.truncate() - want.truncate()).length() < 2e-6, "{o} against {want}");
        resize_to(&mut sb, &mut w, 1.0);
        assert_eq!(sb.player.origin, Vec3::new(7.0, -4.0, ground(7.0, -4.0) + 0.02) / UNIT_M);
    }

    /// He walks while the planet changes size: what he walked is kept, and a round trip of sizes brings him back to where he
    /// walked to, not where he started.
    #[test]
    fn a_walk_during_a_change_of_size_is_kept() {
        const R: f64 = 6.371e6;
        let shape = DVec3::ONE;
        let at = sphere_dir(40.75, -73.98) * R;
        let mut sb = Sandbox::default();
        let mut w = SandboxWorld::new(LocalFrame::at(ObjectRef::Body(3), shape, at), TICK);
        w.set_terrain(TerrainGrid { n: 33, cell: 2.0, heights: vec![1.5; 33 * 33] });
        w.made_for(Size { radius_m: R, shape });
        sb.player.origin = Vec3::new(0.0, 0.0, 1.5) / UNIT_M;
        let mut body = SystemBody::new(ObjectRef::Body(3), R, false, se_core::upos::UPos::ZERO, DQuat::IDENTITY, shape);
        for f in 1..=100 {
            body.radius_m = R * (1.0 + 1e-4 * f as f64 / 100.0);
            resize_world(&mut sb, &mut w, &body);
            // A step east each frame (as a tick would move him).
            sb.player.origin.x += 0.05 / UNIT_M;
        }
        body.radius_m = R;
        resize_world(&mut sb, &mut w, &body);
        let o = sb.player.origin * UNIT_M;
        assert!((o.x - 5.0).abs() < 1e-3 && o.y == 0.0 && (o.z - 1.5).abs() < 1e-5, "{o}");
    }
}
