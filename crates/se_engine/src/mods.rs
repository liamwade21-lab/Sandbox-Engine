//! The Mods menu (docs/spec-mods-viltrumite-powers.md, flow F1). Mods are built into the game, one
//! folder each under `assets/mods`, found once when the game starts: no plug-ins, nothing added without
//! a build. A folder's `mod.cfg` (SE's syntax, read with `se_core::sc`) names the mod, its `Code` (which
//! mod this build knows it as) and each file it needs (`Need "relative path"`, only what exists by now).
//!
//! [`ModRegistry`] is what was found, [`ModControl`] what is on. A row is grey, with the reason, when the
//! mod's files are missing or bad, when this build doesn't know its `Code`, while a ship is being piloted
//! and while a script runs; starting to pilot or a script while a mod is on turns it off first.
//!
//! With every mod off nothing here runs each frame but its run conditions (`SE_MODS=0` also hides the
//! button and skips the scan, for comparisons).
//!
//! Adding a mod: `assets/mods/README.md` is the guide, and it names this file's functions (`KNOWN_CODES`,
//! `ModControl::off`, `apply_request`, `check_inside`, `read_mod`, `check_need`, `check_files`, `refuse`,
//! `load_sidewinder`, `off_for_pilot_or_script`, `grab_cursor`, `snapshot_input`, `check_sound`, `mod_file`,
//! `draw_mods_window`): rename one and the guide changes with it.

use std::path::{Component, PathBuf};

use bevy::audio::{Decodable, Source, Volume};
use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll, MouseScrollUnit};
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, PrimaryEguiContext, egui};
use se_core::hero_asset::{self, ClipSet, HeroModel};

use crate::hud::HudState;
use crate::i18n::I18n;
use crate::scripting::ScriptRunner;
use crate::ship::Flight;

/// The `Code`s this build knows. A mod with any other came from a newer build: its row says so.
const KNOWN_CODES: &[&str] = &[crate::viltrumite::CODE, crate::skate::CODE, crate::sidewinder::CODE];

/// `SE_MODS=0` (comparisons): no Mods button, no scan.
pub fn mods_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("SE_MODS").map_or(true, |v| v != "0"))
}

/// Why a mod's row is grey.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GreyReason {
    /// A file the mod needs isn't there (the path as its `mod.cfg` gives it).
    Missing(String),
    /// A file the mod needs is there but can't be used: empty, unreadable, not a file, a path that
    /// leaves the mod's folder, or a refusal when first enable looks inside it.
    Bad(String),
    /// Its `Code` is unknown to this build.
    NewerBuild,
    Piloting,
    Script,
}

impl std::fmt::Display for GreyReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GreyReason::Missing(p) => write!(f, "Missing {p}"),
            GreyReason::Bad(p) => write!(f, "Bad {p}"),
            GreyReason::NewerBuild => f.write_str("Needs a newer build"),
            GreyReason::Piloting => f.write_str("A ship is being piloted"),
            GreyReason::Script => f.write_str("A script is running"),
        }
    }
}

/// One folder under `assets/mods`.
#[derive(Clone, Debug)]
pub struct ModInfo {
    /// The folder's name.
    pub id: String,
    pub name: String,
    pub description: String,
    pub code: String,
    /// What keeps it off whatever the game is doing: a bad file or an unknown `Code`.
    pub fault: Option<GreyReason>,
    /// The `Need` lines of its `mod.cfg`. The scan only looks at their sizes; first enable looks inside.
    pub needs: Vec<String>,
}

/// The mods found on disk, scanned once at start.
#[derive(Resource, Default)]
pub struct ModRegistry {
    pub mods: Vec<ModInfo>,
}

impl ModRegistry {
    fn get(&self, id: &str) -> Option<&ModInfo> {
        self.mods.iter().find(|m| m.id == id)
    }

    /// A mod by its folder or its name, as a dev command gives it.
    fn find(&self, name: &str) -> Option<&ModInfo> {
        self.mods.iter().find(|m| m.id.eq_ignore_ascii_case(name) || m.name.eq_ignore_ascii_case(name))
    }

    fn name_of<'a>(&'a self, id: &'a str) -> &'a str {
        self.get(id).map_or(id, |m| &m.name)
    }

    /// A file turned out unusable when a mod loaded it (the checks and parsers run on first enable): grey from now on.
    pub fn mark(&mut self, id: &str, why: GreyReason) {
        warn!("mods: {id} cannot be turned on: {why}");
        if let Some(m) = self.mods.iter_mut().find(|m| m.id == id) {
            m.fault = Some(why);
        }
    }
}

/// What the menu or a dev command asks for; [`apply_request`] is the one place that acts on it.
#[derive(Clone, Debug)]
enum ModRequest {
    On { id: String, dev: bool },
    Off,
}

/// What is on.
#[derive(Resource, Default)]
pub struct ModControl {
    /// The folder name of the mod that is on. One at a time: a mod owns the camera and the keys.
    pub active: Option<String>,
    /// Tab's menus are open: the mouse goes to egui, the panels are back (step 4).
    pub menus: bool,
    /// A mod that was turned off still has pools or a broken table draining (steps 8 and 10).
    pub aftermath: bool,
    /// Turned on by a dev command: a test run with no real keyboard or mouse.
    pub dev: bool,
    /// Turned on and still loading its assets and pipelines: the row reads "Loading". `viltrumite::draw`
    /// clears it when he can show.
    pub loading: bool,
    /// The mod that is on is Viltrumite powers (`Code "viltrumite"`): what the hero's systems run on.
    pub hero: bool,
    /// The mod that is on is Skate 3 physics (`Code "skate3"`): the sandbox's walker skates (`skate/mod.rs`).
    pub skate: bool,
    /// The window has lost the focus: that counts as `menus` (the spec's F8).
    pub unfocused: bool,
    /// The sandbox's first-person player is walking (`sandbox`, which sets this every frame): the free camera's mouse,
    /// wheel and steering keys are his, and the panels are hidden, as with the hero.
    pub walker: bool,
    /// The sandbox's Q menu is held open: the mouse goes to egui, and only that menu shows.
    pub spawn_menu: bool,
    /// The main menu is up (`sandbox/main_menu.rs`, set every frame): the mouse goes to egui, no key reaches anything else, and
    /// the panels are hidden (its Options window is the settings window, which doesn't go by them).
    pub main_menu: bool,
    /// The mod that is on is the Faulcon DeLacy Sidewinder (`Code "sidewinder"`) and the player sits in its seat.
    pub pilot: bool,
    /// A mod is drawing hyperspace (the Sidewinder's tunnel; `sidewinder/seat.rs` sets it every frame): nothing of the universe's
    /// overlays is shown (orbits, labels, markers, the selection pointer, constellations, grids, waypoints) and the automatic
    /// exposure holds its adapted value (`exposure.rs` `update_auto_frame`).
    pub tunnel: bool,
    /// What the Mods row or a test asks of the Sidewinder (spawn, restock): not "a mod on" (`sidewinder/mod.rs`).
    pub ship_request: Option<crate::sidewinder::ShipRequest>,
    /// A Sidewinder is parked somewhere (set by `sidewinder/mod.rs`): the row offers the restock.
    pub ship_parked: bool,
    request: Option<ModRequest>,
}

impl ModControl {
    /// The mouse goes to egui and the cursor shows: Tab's menus, or the window has lost the focus.
    pub fn menus_open(&self) -> bool {
        self.menus || self.unfocused || self.spawn_menu || self.main_menu
    }

    /// Ask for a mod to be turned on, as a click on its row does (`apply_request` does it next frame, with every check).
    pub fn request_on(&mut self, id: &str) {
        self.request = Some(ModRequest::On { id: id.to_string(), dev: false });
    }

    /// Ask for the mod that is on to be turned off.
    pub fn request_off(&mut self) {
        if self.active.is_some() {
            self.request = Some(ModRequest::Off);
        }
    }

    /// He's on and playing: the panels are hidden. (While he's loading they stay, and the row says so: F1.)
    pub fn panels_hidden(&self) -> bool {
        self.main_menu || self.walker || self.pilot || self.spawn_menu || (self.hero && !self.loading && !self.menus_open())
    }

    /// The sandbox's undo (Z) or its "Clean up everything" takes the parked Sidewinder away: the same removal its Mods row
    /// asks for (`sidewinder/mod.rs` does it; ARCHITECTURE.md A11).
    pub fn remove_ship(&mut self) {
        self.ship_request = Some(crate::sidewinder::ShipRequest::Remove);
    }

    /// Into the Sidewinder's seat: it becomes the mod that is on (any other goes off). The one way on that isn't a row's
    /// click: its row spawns a ship, E at the ship boards it (`sidewinder/seat.rs`).
    pub(crate) fn board(&mut self, reg: &ModRegistry, id: &str) {
        self.off(reg, "boarding the Sidewinder");
        info!("mods: {} on (seated)", reg.name_of(id));
        self.active = Some(id.to_string());
        self.pilot = true;
    }

    /// Turn the mod that is on off. Every way off comes through here.
    fn off(&mut self, reg: &ModRegistry, why: &str) {
        if let Some(id) = self.active.take() {
            info!("mods: {} off ({why})", reg.name_of(&id));
        }
        self.menus = false;
        self.unfocused = false;
        self.dev = false;
        self.loading = false;
        self.hero = false;
        self.skate = false;
        self.pilot = false;
        self.tunnel = false;
    }
}

/// The Viltrumite mod's parsed model and clips, from its first enable on (spec, F1: loaded once, kept
/// until quit). Parsing is the check on them: a file the parsers refuse greys the row.
#[derive(Resource)]
pub struct HeroAssets {
    pub model: HeroModel,
    pub clips: ClipSet,
}

/// What greys a row at first enable, and what to log about it.
pub(crate) type FileFault = (GreyReason, String);

/// The Sidewinder mod's files, checked and read (on a worker thread: `sidewinder/mod.rs`).
pub(crate) fn load_sidewinder(id: &str, needs: &[String]) -> Result<crate::sidewinder::assets::Loaded, FileFault> {
    let roots = mod_roots();
    check_files(&roots, id, needs)?;
    let read = |rel: &str| read_need(&roots, id, rel).map_err(|(_, why)| why);
    crate::sidewinder::load(&read).map_err(|(file, why)| (GreyReason::Bad(file), why))
}

/// A file a mod needs, read now: `Missing` if it has gone since the scan, `Bad` if it can't be read.
pub(crate) fn read_need(roots: &[PathBuf], id: &str, rel: &str) -> Result<Vec<u8>, FileFault> {
    if let Some(why) = check_need(roots, id, rel) {
        return Err((why, "at first enable".to_string()));
    }
    let path = find_file(roots, id, rel).ok_or_else(|| (GreyReason::Missing(rel.to_string()), "at first enable".to_string()))?;
    std::fs::read(path).map_err(|e| (GreyReason::Bad(rel.to_string()), e.to_string()))
}

/// The mod's model and clips from the first root that has them, or the file that's wrong and why.
fn load_hero_assets(roots: &[PathBuf], id: &str) -> Result<HeroAssets, FileFault> {
    const MODEL: &str = "omniman.sevm";
    const CLIPS: &str = "clips.sevc";
    let refused = |rel: &str, e: hero_asset::HeroAssetError| (GreyReason::Bad(rel.to_string()), e.to_string());
    let model = hero_asset::parse_model(&read_need(roots, id, MODEL)?).map_err(|e| refused(MODEL, e))?;
    let clips = hero_asset::parse_clips(&read_need(roots, id, CLIPS)?).map_err(|e| refused(CLIPS, e))?;
    hero_asset::check_pair(&model, &clips).map_err(|e| refused(CLIPS, e))?;
    Ok(HeroAssets { model, clips })
}

/// Looks inside one file by its kind, as the part of the game that will use it reads it. Rubbish in a texture's
/// blocks passes (any bytes are blocks) and draws as rubbish; everything that could crash or fail to load doesn't.
/// The model and clips are `load_hero_assets`'s; any other kind has only the scan's checks.
fn check_inside(rel: &str, bytes: Vec<u8>) -> Result<(), String> {
    match std::path::Path::new(rel).extension().and_then(|e| e.to_str()) {
        Some("dds") => se_core::dds::parse_dds(&bytes).map(|_| ()).map_err(|e| e.to_string()),
        Some("sehm") => hero_asset::check_sehm(&bytes).map_err(|e| e.to_string()),
        Some("ogg") => check_sound(bytes).map(|_| ()),
        Some("wav") => check_wav(bytes).map(|_| ()),
        Some("s3m") => se_core::skate3::parse_model(&bytes).map(|_| ()).map_err(|e| e.to_string()),
        Some("png") => image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).map(|_| ()).map_err(|e| e.to_string()),
        Some("json") => check_json(rel, &bytes),
        Some("edm") => se_core::elite_asset::parse_edm(&bytes).map(|_| ()).map_err(|e| e.to_string()),
        Some("binds") => se_core::elite_asset::Binds::parse(&String::from_utf8_lossy(&bytes)).map(|_| ()).map_err(|e| e.to_string()),
        _ => Ok(()),
    }
}

/// A `.json` need: the Sidewinder's `materials.json` and `ship.json` through their parsers (`se_core::elite_ship`), any
/// other only as JSON.
fn check_json(rel: &str, bytes: &[u8]) -> Result<(), String> {
    match std::path::Path::new(rel).file_name().and_then(|n| n.to_str()) {
        Some("materials.json") => se_core::elite_ship::parse_materials(bytes).map(|_| ()).map_err(|e| e.to_string()),
        Some("ship.json") => se_core::elite_ship::parse_ship(bytes).map(|_| ()).map_err(|e| e.to_string()),
        _ => serde_json::from_slice::<serde_json::Value>(bytes).map(|_| ()).map_err(|e| e.to_string()),
    }
}

/// First enable: every file the mod needs is still there and is what it should be. The first wrong one greys the
/// row, so a damaged file is found here and not when a later part of the mod first reaches for it. The files are
/// checked on every core at once (the Sidewinder's 1,778 took 9.7 s one after another, 1.0 s on 24 threads).
fn check_files(roots: &[PathBuf], id: &str, needs: &[String]) -> Result<(), FileFault> {
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get());
    check_files_on(roots, id, needs, workers)
}

/// `check_files` on `workers` threads (the caller's own among them), each taking the next `Need` in `mod.cfg`'s order.
/// The answer is the serial loop's: the FIRST failing `Need` in that order. A failure stops the workers taking any
/// later file, and every file before it is still checked; all the threads have ended when this returns.
fn check_files_on(roots: &[PathBuf], id: &str, needs: &[String], workers: usize) -> Result<(), FileFault> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let check = |rel: &String| check_inside(rel, read_need(roots, id, rel)?).map_err(|why| (GreyReason::Bad(rel.clone()), why));
    let next = AtomicUsize::new(0);
    let first_bad = std::sync::Mutex::new(None::<(usize, FileFault)>);
    let work = || loop {
        let i = next.fetch_add(1, Ordering::Relaxed);
        let stop = first_bad.lock().unwrap().as_ref().map_or(needs.len(), |(at, _)| *at);
        if i >= stop {
            return;
        }
        if let Err(fault) = check(&needs[i]) {
            let mut first = first_bad.lock().unwrap();
            if first.as_ref().is_none_or(|(at, _)| i < *at) {
                *first = Some((i, fault));
            }
        }
    };
    std::thread::scope(|s| {
        for _ in 1..workers.clamp(1, needs.len().max(1)) {
            s.spawn(work);
        }
        work();
    });
    first_bad.into_inner().unwrap().map_or(Ok(()), |(_, fault)| Err(fault))
}

/// What a sound decodes to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SoundFacts {
    pub channels: u32,
    pub rate: u32,
    pub seconds: f32,
    pub peak: f32,
}

/// A mod's sound as a source the game can play, decoded once with the same decoder as playing it. bevy_audio
/// panics on anything but Ogg Vorbis (spec, F10) and on a file whose headers are cut short: the guard goes first,
/// and a panic of the decoder's here is only a refusal, before anything tries to play it.
pub fn check_sound(bytes: Vec<u8>) -> Result<(AudioSource, SoundFacts), String> {
    if !crate::music::is_ogg_vorbis(&bytes) {
        return Err("not an Ogg Vorbis file".to_string());
    }
    decode_check(bytes)
}

/// A mod's `.wav` as `check_sound` takes an Ogg: the guard (a RIFF WAVE file of 16-bit PCM, the only kind the mods ship:
/// the Sidewinder's ADPCM recordings decoded by its converter), then the whole file through the decoder that will play it.
pub fn check_wav(bytes: Vec<u8>) -> Result<(AudioSource, SoundFacts), String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a RIFF WAVE file".to_string());
    }
    let mut at = 12;
    let fmt = loop {
        let Some(head) = bytes.get(at..at + 8) else { return Err("no fmt chunk".to_string()) };
        let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        if &head[0..4] == b"fmt " {
            break bytes.get(at + 8..at + 8 + len.min(16)).filter(|f| f.len() == 16).ok_or("its fmt chunk is cut short")?;
        }
        at += 8 + len + (len & 1);
    };
    let (format, bits) = (u16::from_le_bytes([fmt[0], fmt[1]]), u16::from_le_bytes([fmt[14], fmt[15]]));
    if format != 1 || bits != 16 {
        return Err(format!("not 16-bit PCM (format {format}, {bits} bits)"));
    }
    decode_check(bytes)
}

/// The decoder run over a whole guarded sound, its panic caught.
fn decode_check(bytes: Vec<u8>) -> Result<(AudioSource, SoundFacts), String> {
    let source = AudioSource { bytes: std::sync::Arc::from(bytes) };
    let decode = std::panic::AssertUnwindSafe(|| {
        let decoder = source.decoder();
        let (channels, rate) = (u32::from(decoder.channels().get()), decoder.sample_rate().get());
        let (mut samples, mut peak) = (0u64, 0.0f32);
        for s in decoder {
            samples += 1;
            peak = peak.max(s.abs());
        }
        (channels, rate, samples, peak)
    });
    let (channels, rate, samples, peak) = std::panic::catch_unwind(decode).map_err(|_| "its decoder refused it".to_string())?;
    if samples == 0 {
        return Err("no samples".to_string());
    }
    let seconds = samples as f32 / (channels.max(1) * rate.max(1)) as f32;
    Ok((source, SoundFacts { channels, rate, seconds, peak }))
}

/// A sound the dev command `mods sound` started: the log says when it really plays and when it ends.
#[derive(Resource)]
struct DevSound {
    entity: Entity,
    name: String,
    playing: bool,
}

/// One frame of the player's keys and mouse for the mod that is on, all zero while a text field has the focus. Taken
/// before anything else reads the frame's input: `snapshot_input`.
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq)]
pub struct ModInput {
    /// W is +1, S -1.
    pub forward: f32,
    /// D is +1, A -1.
    pub right: f32,
    /// Space is +1, Ctrl -1.
    pub up: f32,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// Pressed this frame.
    pub space_pressed: bool,
    /// Space held (the user's Viltrumite mod: a tap or a charge).
    pub space: bool,
    /// W and S held, and pressed this frame (double taps).
    pub w: bool,
    pub s: bool,
    pub w_pressed: bool,
    pub s_pressed: bool,
    pub x_pressed: bool,
    pub z: bool,
    /// G pressed this frame (the lock-on: `viltrumite/lock.rs`; the camera's plain G is his while he's on).
    pub g_pressed: bool,
    /// The mouse, unless the menus have it. (From step 8: punches, the charge.)
    pub left: bool,
    pub left_pressed: bool,
    pub left_released: bool,
    pub right_button: bool,
    pub right_pressed: bool,
    pub right_released: bool,
    pub mouse: Vec2,
    /// Notches, +1 away from the player.
    pub wheel: f32,
    /// The mouse isn't his this frame (the menus, the focus coming back, a text field): a button reading up hasn't been let go.
    pub mouse_lost: bool,
}

impl ModInput {
    /// What the keys and buttons say. `menus`: the mouse isn't his.
    fn read(keys: &ButtonInput<KeyCode>, buttons: &ButtonInput<MouseButton>, mouse: Vec2, wheel: f32, menus: bool) -> ModInput {
        let axis = |plus: KeyCode, minus: KeyCode| keys.pressed(plus) as i32 as f32 - keys.pressed(minus) as i32 as f32;
        let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
        let mut i = ModInput {
            forward: axis(KeyCode::KeyW, KeyCode::KeyS),
            right: axis(KeyCode::KeyD, KeyCode::KeyA),
            up: keys.pressed(KeyCode::Space) as i32 as f32 - ctrl as i32 as f32,
            shift: keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]),
            ctrl,
            alt: keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]),
            space_pressed: keys.just_pressed(KeyCode::Space),
            space: keys.pressed(KeyCode::Space),
            w: keys.pressed(KeyCode::KeyW),
            s: keys.pressed(KeyCode::KeyS),
            w_pressed: keys.just_pressed(KeyCode::KeyW),
            s_pressed: keys.just_pressed(KeyCode::KeyS),
            x_pressed: keys.just_pressed(KeyCode::KeyX),
            z: keys.just_pressed(KeyCode::KeyZ),
            g_pressed: keys.just_pressed(KeyCode::KeyG),
            mouse_lost: menus,
            ..default()
        };
        if !menus {
            i.left = buttons.pressed(MouseButton::Left);
            i.left_pressed = buttons.just_pressed(MouseButton::Left);
            i.left_released = buttons.just_released(MouseButton::Left);
            i.right_button = buttons.pressed(MouseButton::Right);
            i.right_pressed = buttons.just_pressed(MouseButton::Right);
            i.right_released = buttons.just_released(MouseButton::Right);
            i.mouse = mouse;
            i.wheel = wheel;
        }
        i
    }

    /// The same frame with no mouse: just focused, or the cursor about to lock.
    fn without_mouse(self) -> ModInput {
        ModInput { left: false, left_pressed: false, left_released: false, right_button: false, right_pressed: false, right_released: false, mouse: Vec2::ZERO, wheel: 0.0, mouse_lost: true, ..self }
    }
}

/// The keys only he reads while on: nothing else sees their presses. (`pressed` stays: `reset` would drop a key held
/// through the frame. The camera's readers of it are gated in `input_controls`.) F is the table's "does nothing": it would
/// board a ship.
const HIS_KEYS: [KeyCode; 7] = [KeyCode::Space, KeyCode::KeyX, KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD, KeyCode::KeyF];

/// Frames after the cursor comes back in which no mouse counts: the click that gave the focus, the jump of the lock.
pub(crate) const SWALLOW_FRAMES: u8 = 3;

/// The cursor's grab for whoever owns the mouse this frame: the hero's snapshot below, the sandbox's walker
/// (`sandbox::read_input`) and the pilot's seat (`sidewinder/seat.rs`). winit's lock is a 1x1 rect that a regained focus
/// doesn't reapply: through `None`, then `Locked`. And it locks the cursor where it is: outside the window, a click would go
/// to whatever is under it. So on the frame the swallowing starts (`regain == SWALLOW_FRAMES`) the cursor is free and put
/// at the window's middle, and locked from the next. `free`: a menu has the mouse, or the window has lost the focus. The
/// grab is written only when it changes; whether the cursor shows is the caller's.
pub(crate) fn grab_cursor(window: &mut Mut<Window>, cursor: &mut Mut<CursorOptions>, free: bool, regain: u8) {
    let want = if free || regain == SWALLOW_FRAMES { CursorGrabMode::None } else { CursorGrabMode::Locked };
    if !free && regain == SWALLOW_FRAMES {
        let middle = Vec2::new(window.width(), window.height()) * 0.5;
        window.set_cursor_position(Some(middle));
    }
    if cursor.grab_mode != want {
        cursor.grab_mode = want;
    }
}

/// No text field keeps the keys: whoever plays with the cursor locked takes the focus from egui's every frame.
pub(crate) fn drop_text_focus(egui: &mut EguiContexts) {
    if let Ok(ctx) = egui.ctx_mut() {
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
    }
}

/// The wheel's turn this frame in notches (a touchpad's pixels: a hundred a notch).
pub(crate) fn wheel_notches(scroll: &AccumulatedMouseScroll) -> f32 {
    match scroll.unit {
        MouseScrollUnit::Line => scroll.delta.y,
        MouseScrollUnit::Pixel => scroll.delta.y / 100.0,
    }
}

/// What the snapshot remembers.
#[derive(Default)]
pub(crate) struct FocusState {
    /// As last seen, once a frame has been seen.
    focused: Option<bool>,
    /// Frames left of swallowing the mouse. At `SWALLOW_FRAMES` the cursor goes to `None` and to the window's middle, after
    /// that to `Locked`.
    regain: u8,
    /// The menus' state last frame: closing them locks the cursor anew.
    menus: bool,
    /// A held button that came before the cursor did stays swallowed until it's let go.
    held_left: bool,
    held_right: bool,
}

/// `--run` tests don't grab the cursor (`settings::scripted`) and have no focus to speak of, unless they say they drive
/// the real window (`SE_HERO_GRAB=1`).
pub(crate) fn real_window(cfg: &crate::config::EngineConfig) -> bool {
    !crate::settings::scripted(cfg) || std::env::var_os("SE_HERO_GRAB").is_some()
}

/// The spec's F8. Runs right after the frame's input is read, before all its readers.
#[allow(clippy::too_many_arguments)]
pub(crate) fn snapshot_input(
    mut input: ResMut<ModInput>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut buttons: ResMut<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    mut control: ResMut<ModControl>,
    mut egui: EguiContexts,
    window: Single<(&mut Window, &mut CursorOptions), With<PrimaryWindow>>,
    cfg: Res<crate::config::EngineConfig>,
    hero: Res<crate::viltrumite::Hero>,
    mut state: Local<FocusState>,
) {
    let (mut window, mut cursor) = window.into_inner();
    let real = real_window(&cfg);
    let focused = !real || window.focused;
    if state.focused != Some(focused) {
        if focused {
            state.regain = SWALLOW_FRAMES;
        }
        state.focused = Some(focused);
    }
    // Just turned on: the click on the Mods row was the last the mouse did for the menus.
    if !hero.placed {
        state.regain = SWALLOW_FRAMES;
    }
    if control.unfocused == focused {
        control.unfocused = !focused;
    }
    let alt = keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
    if keys.just_pressed(KeyCode::Tab) && !alt {
        control.menus = !control.menus;
    }
    // While he plays no text field keeps the keys, or they'd stay dead with the cursor locked: leaving the menus, turned on
    // with Find open, the end of his loading (the panels are up till then). hud.rs's Find asks for the focus only with them up.
    // (Under the main menu the Options window may have a text field.)
    if control.panels_hidden() && !control.main_menu {
        drop_text_focus(&mut egui);
    }
    let menus = control.menus_open();
    if state.menus && !menus {
        state.regain = SWALLOW_FRAMES;
    }
    state.menus = menus;
    let typing = egui.ctx_mut().map(|c| c.egui_wants_keyboard_input()).unwrap_or(false);
    let notches = wheel_notches(&scroll);
    // (Raw device motion comes whoever has the focus: in a test run, someone using the computer would turn its view.)
    let (moved, notches) = if real { (motion.delta, notches) } else { (Vec2::ZERO, 0.0) };
    let mut read = ModInput::read(&keys, &buttons, moved, notches, menus);
    if state.regain > 0 {
        state.held_left = buttons.pressed(MouseButton::Left);
        state.held_right = buttons.pressed(MouseButton::Right);
        read = read.without_mouse();
    }
    // A button held from before stays out of it until it's let go.
    if state.held_left {
        state.held_left = buttons.pressed(MouseButton::Left);
        (read.left, read.left_released) = (false, false);
    }
    if state.held_right {
        state.held_right = buttons.pressed(MouseButton::Right);
        (read.right_button, read.right_released) = (false, false);
    }
    *input = if typing { ModInput { mouse_lost: true, ..default() } } else { read };
    take_presses(&mut keys, &mut buttons, menus);
    if real {
        grab_cursor(&mut window, &mut cursor, menus, state.regain);
        // (It shows only for the menus: free on the frame the lock is taken again, it stays hidden.)
        if cursor.visible != menus {
            cursor.visible = menus;
        }
    }
    state.regain = state.regain.saturating_sub(1);
}

/// Nothing else sees his keys' presses, or the mouse buttons' unless the menus have them. (Held stays held.) Alt+X isn't
/// his: it stays the constellation names' switch. Shift+X and Ctrl+X are: he's holding those to boost and to fly down.
fn take_presses(keys: &mut ButtonInput<KeyCode>, buttons: &mut ButtonInput<MouseButton>, menus: bool) {
    let alt = keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
    for k in HIS_KEYS {
        if !(alt && k == KeyCode::KeyX) {
            keys.clear_just_pressed(k);
        }
    }
    if !menus {
        for b in [MouseButton::Left, MouseButton::Right] {
            buttons.clear_just_pressed(b);
            buttons.clear_just_released(b);
        }
    }
}

/// Whether an input event reaches egui while he's on. Tab goes to him, never to egui: it would focus a widget,
/// `egui_wants_keyboard_input` would turn true and every key's guard would go dead (hud.rs `hud_keys`). And with the cursor
/// locked at its last place, a click there must not press what's under it. A button's release always goes: held through
/// Tab, egui would otherwise keep it down, and a window dragged then would stick to the cursor on the next Tab.
pub(crate) fn reaches_egui(e: &egui::Event, menus: bool) -> bool {
    match e {
        egui::Event::Key { key: egui::Key::Tab, .. } => false,
        egui::Event::PointerButton { pressed: false, .. } => true,
        egui::Event::PointerMoved(_) | egui::Event::MouseMoved(_) | egui::Event::PointerButton { .. } | egui::Event::MouseWheel { .. } | egui::Event::PointerGone => menus,
        _ => true,
    }
}

pub(crate) fn strip_egui_input(control: Res<ModControl>, mut q: Query<&mut bevy_egui::EguiInput, With<PrimaryEguiContext>>) {
    let menus = control.menus_open();
    for mut input in &mut q {
        input.events.retain(|e| reaches_egui(e, menus));
    }
}

pub struct ModsPlugin;

impl Plugin for ModsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ModRegistry>()
            .init_resource::<ModControl>()
            .init_resource::<ModInput>()
            .add_systems(Startup, scan_at_start)
            // His keys and mouse, before anything else reads the frame's: the spec's F8.
            .add_systems(
                PreUpdate,
                (
                    snapshot_input.run_if(hero_on).after(bevy::input::InputSystems),
                    strip_egui_input.run_if(hero_on).after(bevy_egui::EguiPreUpdateSet::ProcessInput).before(bevy_egui::EguiPreUpdateSet::BeginPass),
                ),
            )
            // After whatever can start piloting this frame (`ship_input` and the commands chained before it:
            // Enter, F, the Ships window; `move_mode_keys`: key 4), and before a script's first command: the
            // mod goes off first.
            .add_systems(
                Update,
                (off_for_pilot_or_script.run_if(mod_on), apply_request.run_if(has_request))
                    .chain()
                    .after(crate::ship::ship_input)
                    .after(crate::camera::move_mode_keys)
                    .after(crate::camera::input_controls)
                    .before(crate::scripting::run_script),
            )
            // After bevy_window turns the closed window into AppExit, before the session is saved.
            .add_systems(Last, off_on_exit.after(bevy::window::ExitSystems).before(crate::session::save_on_exit).run_if(mod_on))
            .add_systems(Update, watch_dev_sound.run_if(resource_exists::<DevSound>))
            .add_systems(EguiPrimaryContextPass, draw_mods_window.in_set(crate::skin::UiSet::Draw).run_if(window_open));
    }
}

fn mod_on(control: Res<ModControl>) -> bool {
    control.active.is_some()
}

fn hero_on(control: Res<ModControl>) -> bool {
    control.hero
}

fn has_request(control: Res<ModControl>) -> bool {
    control.request.is_some()
}

fn window_open(hud: Res<HudState>, control: Res<ModControl>) -> bool {
    // (While he plays it waits for Tab: the mouse couldn't reach it.)
    hud.show_mods && !hud.hidden && mods_enabled() && !control.panels_hidden()
}

/// Where mods are looked for, in order: `asset_dir()` (the assets folder next to the exe when there is
/// one), then the crate's source tree for an exe inside the project (`config::asset_roots`).
fn mod_roots() -> Vec<PathBuf> {
    crate::config::asset_roots().into_iter().map(|r| r.join("mods")).collect()
}

/// A mod's file, by the path its `mod.cfg` gives, from the first root that has it.
pub fn mod_file(id: &str, rel: &str) -> Option<PathBuf> {
    find_file(&mod_roots(), id, rel)
}

fn find_file(roots: &[PathBuf], id: &str, rel: &str) -> Option<PathBuf> {
    roots.iter().map(|r| r.join(id).join(rel)).find(|p| p.is_file())
}

/// Every folder in every root, the first root winning a name both have, sorted by name.
fn scan(roots: &[PathBuf]) -> Vec<ModInfo> {
    let mut ids: Vec<String> = roots
        .iter()
        .filter_map(|r| std::fs::read_dir(r).ok())
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    ids.sort();
    ids.dedup();
    ids.iter().map(|id| read_mod(roots, id)).collect()
}

/// A folder's `mod.cfg`, and the checks on what it needs. Whatever is wrong makes a grey row, never a panic.
fn read_mod(roots: &[PathBuf], id: &str) -> ModInfo {
    let mut info = ModInfo { id: id.to_string(), name: id.to_string(), description: String::new(), code: String::new(), fault: None, needs: Vec::new() };
    let Some(path) = find_file(roots, id, "mod.cfg") else {
        info.fault = Some(GreyReason::Missing("mod.cfg".into()));
        return info;
    };
    let bad_cfg = || Some(GreyReason::Bad("mod.cfg".into()));
    let Ok(text) = std::fs::read_to_string(&path) else {
        info.fault = bad_cfg();
        return info;
    };
    let cfg = se_core::sc::parse(&text);
    let (Some(name), Some(code)) = (cfg.str("Name"), cfg.str("Code")) else {
        info.fault = bad_cfg();
        return info;
    };
    info.name = name.to_string();
    info.code = code.to_string();
    info.description = cfg.str("Description").unwrap_or_default().to_string();
    if !KNOWN_CODES.contains(&code) {
        info.fault = Some(GreyReason::NewerBuild);
        return info;
    }
    info.fault = cfg.all("Need").find_map(|need| match need.str() {
        Some(rel) => check_need(roots, id, rel),
        None => bad_cfg(),
    });
    info.needs = cfg.all("Need").filter_map(|need| need.str()).map(str::to_string).collect();
    info
}

/// What's wrong with a file a mod needs, if anything. A path that leaves the mod's folder is bad, and an
/// empty file is: a copy cut short. First enable looks inside (`check_files`, `load_hero_assets`).
fn check_need(roots: &[PathBuf], id: &str, rel: &str) -> Option<GreyReason> {
    let bad = || Some(GreyReason::Bad(rel.to_string()));
    let stays_inside = std::path::Path::new(rel).components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    if rel.is_empty() || !stays_inside {
        return bad();
    }
    match find_file(roots, id, rel) {
        Some(p) => match std::fs::metadata(p) {
            Ok(m) if m.len() > 0 => None,
            _ => bad(),
        },
        None if roots.iter().any(|r| r.join(id).join(rel).exists()) => bad(),
        None => Some(GreyReason::Missing(rel.to_string())),
    }
}

/// Why this mod can't be turned on right now, if it can't. A mod that is on is never grey: it can always
/// be turned off.
pub fn grey_reason(info: &ModInfo, piloting: bool, script: bool) -> Option<GreyReason> {
    info.fault.clone().or_else(|| {
        if piloting {
            Some(GreyReason::Piloting)
        } else if script {
            Some(GreyReason::Script)
        } else {
            None
        }
    })
}

fn scan_at_start(mut reg: ResMut<ModRegistry>) {
    if !mods_enabled() {
        info!("mods: off (SE_MODS=0)");
        return;
    }
    reg.mods = scan(&mod_roots());
    for m in &reg.mods {
        match &m.fault {
            None => info!("mods: found {} ({})", m.name, m.id),
            Some(why) => warn!("mods: {} ({}) cannot be turned on: {why}", m.name, m.id),
        }
    }
}

/// Starting to pilot, or a script, turns the mod off first (flow F3).
fn off_for_pilot_or_script(mut control: ResMut<ModControl>, reg: Res<ModRegistry>, flight: Res<Flight>, runner: Res<ScriptRunner>) {
    if flight.active {
        control.off(&reg, "a ship is being piloted");
    } else if runner.starting() {
        control.off(&reg, "a script is starting");
    }
}

/// A mod's first enable refused: logged, and its row greyed for good.
fn refuse(reg: &mut ModRegistry, id: &str, (grey, why): FileFault) {
    warn!("mods: {id}: {grey}: {why}");
    reg.mark(id, grey);
}

pub(crate) fn apply_request(
    mut commands: Commands,
    mut control: ResMut<ModControl>,
    mut reg: ResMut<ModRegistry>,
    flight: Res<Flight>,
    runner: Res<ScriptRunner>,
    hero: Option<Res<HeroAssets>>,
    skate: Option<Res<crate::skate::SkateAssets>>,
) {
    match control.request.take() {
        Some(ModRequest::Off) => control.off(&reg, "asked"),
        Some(ModRequest::On { id, dev }) => {
            let Some(m) = reg.get(&id) else {
                warn!("mods: no mod {id}");
                return;
            };
            if control.active.as_deref() == Some(id.as_str()) {
                return;
            }
            if let Some(why) = grey_reason(m, flight.active, runner.starting()) {
                warn!("mods: {} stays off: {why}", m.name);
                return;
            }
            // First enable: look inside the files. A refusal greys the row for good.
            if m.code == crate::viltrumite::CODE && hero.is_none() {
                let started = std::time::Instant::now();
                let roots = mod_roots();
                let checked = check_files(&roots, &id, &m.needs);
                let check_ms = started.elapsed().as_millis();
                let loaded = checked.and_then(|()| load_hero_assets(&roots, &id));
                match loaded {
                    Ok(assets) => {
                        let (model, clips) = (&assets.model, &assets.clips);
                        info!(
                            "mods: {id}: {} bones, {} draws, {} vertices, {} triangles; {} clips; {} files checked in {check_ms} ms, all read in {} ms",
                            model.bones.len(),
                            model.draws.len(),
                            model.vertices.len(),
                            model.indices.len() / 3,
                            clips.clips.len(),
                            m.needs.len(),
                            started.elapsed().as_millis()
                        );
                        if clips.stand_ins() > 0 {
                            warn!("mods: {id}: {} clips are stand-ins until the Mixamo ones are converted", clips.stand_ins());
                        }
                        commands.insert_resource(assets);
                    }
                    Err(fault) => {
                        refuse(&mut reg, &id, fault);
                        return;
                    }
                }
            }
            // The Sidewinder isn't "on" by its row: a test's `mods on sidewinder` spawns one (boarding turns it on: step 1.3).
            if m.code == crate::sidewinder::CODE {
                control.ship_request = Some(crate::sidewinder::ShipRequest::Spawn);
                return;
            }
            if m.code == crate::skate::CODE && !crate::sandbox::enabled() {
                warn!("mods: {} stays off: it plays in the sandbox, which is off (SE_SANDBOX=0)", m.name);
                return;
            }
            if m.code == crate::skate::CODE && skate.is_none() {
                let started = std::time::Instant::now();
                let roots = mod_roots();
                let checked = check_files(&roots, &id, &m.needs);
                let loaded = checked.and_then(|()| {
                    let read = |rel: &str| read_need(&roots, &id, rel).map_err(|(_, why)| why);
                    // (The simulation reads its retail files itself, from the folder that holds them.)
                    let root = mod_file(&id, "private/game.json").and_then(|p| Some(p.parent()?.parent()?.to_path_buf()));
                    let root = root.ok_or_else(|| (GreyReason::Missing("private/game.json".to_string()), "at first enable".to_string()))?;
                    crate::skate::load(&read, &m.needs, root).map_err(|(file, why)| (GreyReason::Bad(file), why))
                });
                match loaded {
                    Ok(assets) => {
                        info!(
                            "mods: {id}: {} bones, {} draws, {} vertices; {} sounds; the simulation's files in {}; {} files checked and read in {} ms",
                            assets.model.bones.len(),
                            assets.model.draws.len(),
                            assets.model.vertices.len(),
                            assets.sounds.count(),
                            assets.root.display(),
                            m.needs.len(),
                            started.elapsed().as_millis()
                        );
                        commands.insert_resource(assets);
                    }
                    Err(fault) => {
                        refuse(&mut reg, &id, fault);
                        return;
                    }
                }
            }
            let name = reg.name_of(&id).to_string();
            let is_hero = m.code == crate::viltrumite::CODE;
            control.off(&reg, "another mod turned on");
            info!("mods: {name} on");
            control.active = Some(id);
            control.dev = dev;
            control.hero = is_hero;
            control.skate = m.code == crate::skate::CODE;
            control.loading = is_hero;
        }
        None => {}
    }
}

pub(crate) fn off_on_exit(mut exits: MessageReader<AppExit>, mut control: ResMut<ModControl>, reg: Res<ModRegistry>) {
    if exits.read().next().is_some() {
        control.off(&reg, "the game is closing");
    }
}

/// The window, a copy of Places: one selectable row per mod, its description under it.
fn draw_mods_window(
    mut contexts: EguiContexts,
    mut hud: ResMut<HudState>,
    reg: Res<ModRegistry>,
    mut control: ResMut<ModControl>,
    flight: Res<Flight>,
    runner: Res<ScriptRunner>,
    i18n: Res<I18n>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    let mut open = true;
    let mut request = None;
    egui::Window::new(crate::skin::title(ctx, i18n.tr("Mods"))).open(&mut open).default_width(300.0).show(ctx, |ui| {
        if reg.mods.is_empty() {
            ui.label(i18n.tr("No mods found")); // (weak text is nearly invisible under the skin)
        }
        egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
            for m in &reg.mods {
                let on = control.active.as_deref() == Some(m.id.as_str());
                let grey = if on { None } else { grey_reason(m, flight.active, runner.starting()) };
                let state = match (on, control.loading) {
                    (true, true) => format!("  [{}]", i18n.tr("Loading")),
                    (true, false) => format!("  [{}]", i18n.tr("On")),
                    _ => String::new(),
                };
                let label = format!("{}{state}", i18n.tr(&m.name));
                let row = ui.add_enabled_ui(grey.is_none(), |ui| ui.selectable_label(on, label)).inner;
                let hint = if on { "Click to turn it off" } else { "Click to turn it on" };
                let row = row.on_hover_text(i18n.tr(hint));
                crate::script_gui::mark(ui, "Mods", &m.name, &row);
                if row.clicked() {
                    request = Some(if on { ModRequest::Off } else { ModRequest::On { id: m.id.clone(), dev: false } });
                }
                if !m.description.is_empty() {
                    ui.label(i18n.tr(&m.description)); // (weak text is nearly invisible under the skin)
                }
                if let Some(why) = grey {
                    ui.colored_label(ui.visuals().warn_fg_color, why.to_string());
                }
                ui.add_space(6.0);
            }
        });
    });
    hud.show_mods = open;
    if request.is_some() {
        control.request = request;
    }
    Ok(())
}

/// Plays a mod's sound once: `sfx/NAME.ogg`, as a test run's proof that its files play in the game.
fn dev_play_sound(world: &mut World, name: &str) {
    let rel = format!("sfx/{name}.ogg");
    let Some(path) = mod_file("viltrumite", &rel) else {
        warn!("mods: sound {rel} not found");
        return;
    };
    let checked = std::fs::read(&path).map_err(|e| e.to_string()).and_then(check_sound);
    let (source, facts) = match checked {
        Ok(ok) => ok,
        Err(why) => {
            warn!("mods: sound {rel}: {why}");
            return;
        }
    };
    info!("mods: sound {rel}: decoded {} channels, {} Hz, {:.2} s, peak {:.2}", facts.channels, facts.rate, facts.seconds, facts.peak);
    let volume = world.resource::<crate::sound::SoundSettings>().volume;
    let handle = world.resource_mut::<Assets<AudioSource>>().add(source);
    let entity = world.spawn((AudioPlayer(handle), PlaybackSettings::DESPAWN.with_volume(Volume::Linear(volume)))).id();
    world.insert_resource(DevSound { entity, name: rel, playing: false });
}

fn watch_dev_sound(mut commands: Commands, mut sound: ResMut<DevSound>, sinks: Query<(), With<AudioSink>>, alive: Query<()>) {
    if !sound.playing && sinks.contains(sound.entity) {
        sound.playing = true;
        info!("mods: sound {} is playing", sound.name);
    }
    if !alive.contains(sound.entity) {
        info!("mods: sound {} finished", sound.name);
        commands.remove_resource::<DevSound>();
    }
}

/// The dev command `mods list | on NAME | off | window [off] | sound NAME` (camera.rs's match).
pub fn dev_command(world: &mut World, arg: &str) {
    let (verb, name) = arg.split_once(' ').map_or((arg, ""), |(a, b)| (a, b.trim()));
    match verb.to_ascii_lowercase().as_str() {
        "list" => {
            let reg = world.resource::<ModRegistry>();
            let control = world.resource::<ModControl>();
            let piloting = world.resource::<Flight>().active;
            let script = world.resource::<ScriptRunner>().starting();
            info!("mods: {} found{}", reg.mods.len(), if mods_enabled() { "" } else { " (SE_MODS=0)" });
            for m in &reg.mods {
                let state = if control.active.as_deref() == Some(m.id.as_str()) {
                    "on".to_string()
                } else {
                    grey_reason(m, piloting, script).map_or("off".to_string(), |why| format!("grey: {why}"))
                };
                info!("mods: {} = {} (code {}): {state}", m.id, m.name, m.code);
            }
        }
        "on" => {
            let id = world.resource::<ModRegistry>().find(name).map(|m| m.id.clone());
            match id {
                Some(id) => world.resource_mut::<ModControl>().request = Some(ModRequest::On { id, dev: true }),
                None => warn!("mods: no mod named '{name}'"),
            }
        }
        "off" => world.resource_mut::<ModControl>().request = Some(ModRequest::Off),
        "window" => world.resource_mut::<HudState>().show_mods = name != "off",
        "sound" => dev_play_sound(world, name),
        _ => warn!("mods: unknown command '{arg}'"),
    }
}

/// The dev command `uiclick X Y`: a left click for egui at that window point (its logical pixels), so a
/// test run, which has no mouse, can press real buttons. For a slider hold the button
/// across frames with `uiclick X Y down` and `uiclick X Y up`.
pub fn dev_ui_click(world: &mut World, arg: &str) {
    let v: Vec<f32> = arg.split_whitespace().filter_map(|s| s.parse().ok()).collect();
    let [x, y] = v[..] else {
        warn!("uiclick: wants X Y, got '{arg}'");
        return;
    };
    let mut contexts = world.query_filtered::<&mut bevy_egui::EguiInput, With<PrimaryEguiContext>>();
    let Ok(mut input) = contexts.single_mut(world) else { return };
    let pos = egui::pos2(x, y);
    let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    input.events.push(egui::Event::PointerMoved(pos));
    match arg.split_whitespace().nth(2) {
        Some("down") => input.events.push(button(true)),
        Some("up") => input.events.push(button(false)),
        _ => input.events.extend([button(true), button(false)]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// The Sidewinder's JSON needs go through their parsers on first enable: a damaged one greys the row with the
    /// parser's message; any other JSON file is only read as JSON.
    #[test]
    fn json_needs_are_parsed_by_kind() {
        let not_ship = br#"{"format": 1, "rigs": []}"#;
        let e = check_inside("ship.json", not_ship.to_vec()).unwrap_err();
        assert!(e.starts_with("ship.json: "), "{e}");
        let e = check_inside("materials.json", br#"{"materials": {"Hull": {"shader": "s"}}}"#.to_vec()).unwrap_err();
        assert!(e.contains("lower case"), "{e}");
        assert!(check_inside("materials.json", br#"{"materials": {"hull": {"shader": "s"}}}"#.to_vec()).is_ok());
        assert!(check_inside("other.json", not_ship.to_vec()).is_ok());
        assert!(check_inside("other.json", b"{".to_vec()).is_err());
    }

    fn pressed(keys: &[KeyCode]) -> ButtonInput<KeyCode> {
        let mut k = ButtonInput::default();
        for key in keys {
            k.press(*key);
        }
        k
    }

    #[test]
    fn the_keys_map_as_the_spec_table_says() {
        let none = ButtonInput::<MouseButton>::default();
        let read = |keys: &[KeyCode]| ModInput::read(&pressed(keys), &none, Vec2::ZERO, 0.0, false);
        assert_eq!(read(&[]), ModInput::default());
        assert_eq!(read(&[KeyCode::KeyW]).forward, 1.0);
        assert_eq!(read(&[KeyCode::KeyS]).forward, -1.0);
        assert_eq!(read(&[KeyCode::KeyW, KeyCode::KeyS]).forward, 0.0);
        assert_eq!(read(&[KeyCode::KeyD]).right, 1.0);
        assert_eq!(read(&[KeyCode::KeyA]).right, -1.0);
        let up = read(&[KeyCode::Space]);
        assert!(up.up == 1.0 && up.space_pressed);
        let down = read(&[KeyCode::ControlRight]);
        assert!(down.up == -1.0 && down.ctrl && !down.space_pressed);
        assert!(read(&[KeyCode::ShiftRight]).shift);
        assert!(read(&[KeyCode::AltLeft]).alt);
        assert!(read(&[KeyCode::KeyX]).x_pressed);
        assert!(read(&[KeyCode::KeyZ]).z);
        // G is the lock-on's (viltrumite/lock.rs).
        assert_eq!(read(&[KeyCode::KeyG]), ModInput { g_pressed: true, ..default() });
        // Nothing else moves him: the keys that steered the free camera, and the others.
        for k in [KeyCode::KeyR, KeyCode::KeyF, KeyCode::KeyQ, KeyCode::KeyE, KeyCode::ArrowUp, KeyCode::ArrowLeft, KeyCode::Numpad8, KeyCode::KeyC, KeyCode::Digit4] {
            assert_eq!(read(&[k]), ModInput::default(), "{k:?}");
        }
    }

    #[test]
    fn the_mouse_is_his_unless_the_menus_have_it() {
        let mut b = ButtonInput::<MouseButton>::default();
        b.press(MouseButton::Left);
        let keys = pressed(&[KeyCode::KeyW]);
        let his = ModInput::read(&keys, &b, Vec2::new(3.0, -2.0), 1.5, false);
        assert!(his.left && his.left_pressed && his.mouse == Vec2::new(3.0, -2.0) && his.wheel == 1.5);
        let menus = ModInput::read(&keys, &b, Vec2::new(3.0, -2.0), 1.5, true);
        assert!(!menus.left && !menus.left_pressed && menus.mouse == Vec2::ZERO && menus.wheel == 0.0);
        // The keys stay his in the menus.
        assert_eq!(menus.forward, 1.0);
        // Just focused: no mouse, keys kept.
        let quiet = his.without_mouse();
        assert!(!quiet.left && !quiet.left_pressed && quiet.mouse == Vec2::ZERO && quiet.wheel == 0.0 && quiet.forward == 1.0);
        // A button that reads up there wasn't let go (a charge held into the menus doesn't clap).
        assert!(!his.mouse_lost && menus.mouse_lost && quiet.mouse_lost);
    }

    /// `clear_just_pressed`, never `reset`: a key held stays held, nothing else sees the press.
    #[test]
    fn nothing_else_sees_his_presses_and_held_stays_held() {
        let mut keys = pressed(&[KeyCode::Space, KeyCode::KeyX, KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD, KeyCode::KeyF, KeyCode::KeyG, KeyCode::KeyZ, KeyCode::ShiftLeft, KeyCode::Tab]);
        let mut b = ButtonInput::<MouseButton>::default();
        b.press(MouseButton::Left);
        b.press(MouseButton::Middle);
        take_presses(&mut keys, &mut b, false);
        for k in HIS_KEYS {
            assert!(!keys.just_pressed(k), "{k:?}");
            assert!(keys.pressed(k), "{k:?} still held");
        }
        for k in [KeyCode::KeyG, KeyCode::KeyZ, KeyCode::ShiftLeft] {
            assert!(keys.just_pressed(k), "{k:?} is for everybody");
        }
        assert!(b.pressed(MouseButton::Left) && !b.just_pressed(MouseButton::Left));
        assert!(b.just_pressed(MouseButton::Middle));
        // Alt+X stays the constellation names'; Shift+X and Ctrl+X are his.
        let mut keys = pressed(&[KeyCode::KeyX, KeyCode::AltLeft]);
        take_presses(&mut keys, &mut b, false);
        assert!(keys.just_pressed(KeyCode::KeyX));
        for m in [KeyCode::ShiftLeft, KeyCode::ControlLeft] {
            let mut keys = pressed(&[KeyCode::KeyX, m]);
            take_presses(&mut keys, &mut b, false);
            assert!(!keys.just_pressed(KeyCode::KeyX), "{m:?}");
        }
        // In the menus the buttons are egui's and the game's as usual; the keys stay his.
        let mut keys = pressed(&[KeyCode::Space]);
        let mut b = ButtonInput::<MouseButton>::default();
        b.press(MouseButton::Left);
        take_presses(&mut keys, &mut b, true);
        assert!(!keys.just_pressed(KeyCode::Space));
        assert!(b.just_pressed(MouseButton::Left));
    }

    #[test]
    fn tab_never_reaches_egui_and_the_pointer_only_in_the_menus() {
        let tab = egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let w = egui::Event::Key { key: egui::Key::W, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let text = egui::Event::Text("w".into());
        let click = egui::Event::PointerButton { pos: egui::pos2(1.0, 1.0), button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE };
        let moved = egui::Event::PointerMoved(egui::pos2(1.0, 1.0));
        for menus in [false, true] {
            assert!(!reaches_egui(&tab, menus));
            assert!(reaches_egui(&w, menus) && reaches_egui(&text, menus), "a text field still types");
            assert_eq!(reaches_egui(&click, menus), menus);
            assert_eq!(reaches_egui(&moved, menus), menus);
            let release = egui::Event::PointerButton { pos: egui::pos2(1.0, 1.0), button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE };
            assert!(reaches_egui(&release, menus), "a release always goes");
        }
    }

    /// An empty folder of the test's own in the system's temp folder.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("se_mods_test_{}_{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The project's own mods folder.
    fn tree() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets").join("mods")
    }

    /// The guide to adding a mod (`assets/mods/README.md`, the user's 2026-11-30: pointers for new sessions and people)
    /// points into the code. Every project path it names is there, and everything it names inside a file is still in
    /// that file: a rename fails here, so the guide is changed in the same commit.
    #[test]
    fn the_guide_to_adding_a_mod_points_at_what_exists() {
        let crate_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let project = crate_dir.parent().and_then(|p| p.parent()).unwrap().to_path_buf();
        let guide = fs::read_to_string(tree().join("README.md")).expect("assets/mods/README.md");
        // Each `path` in backticks that starts in the project (one with NAME in it is a pattern, not a path).
        let mut paths = 0;
        for word in guide.split('`').skip(1).step_by(2) {
            let in_project = ["crates/", "docs/", ".audit/", ".optimize/"].iter().any(|p| word.starts_with(p));
            if in_project && !word.contains("NAME") && !word.contains(char::is_whitespace) {
                assert!(project.join(word).exists(), "the guide names {word}, which is not there");
                paths += 1;
            }
        }
        assert!(paths >= 20, "only {paths} paths were read out of the guide");
        // What it names inside the crate's files: a function, a record, a constant or a switch of `ModControl`.
        let named: &[(&str, &[&str])] = &[
            (
                "src/mods.rs",
                &[
                    "KNOWN_CODES", "ModControl", "off", "apply_request", "check_inside", "read_mod", "check_need", "check_files", "refuse",
                    "load_sidewinder", "off_for_pilot_or_script", "grab_cursor", "snapshot_input", "ModInput", "check_sound", "check_wav",
                    "mod_file", "draw_mods_window", "panels_hidden", "menus_open", "hero", "skate", "pilot", "walker",
                ],
            ),
            ("src/config.rs", &["asset_roots"]),
            ("src/camera.rs", &["input_controls", "travel_and_move"]),
            ("src/viltrumite/mod.rs", &["CODE", "hand_back"]),
            ("src/skate/mod.rs", &["CODE", "load", "dev_command"]),
            ("src/sidewinder/mod.rs", &["CODE"]),
            ("src/skate/convert.rs", &["copy_skate3"]),
            ("src/sidewinder/convert/mod.rs", &["copy_sidewinder"]),
            ("src/sidewinder/seat.rs", &["take_keys"]),
            ("src/sidewinder/assets.rs", &["test_read"]),
            ("src/shader_text.rs", &["assert_same_record", "assert_same_bytes"]),
            ("assets/shaders/ground_light.wesl", &["point_light_at"]),
            ("assets/shaders/sandbox_light.wesl", &["sandbox_lit"]),
        ];
        for (file, names) in named {
            let text = fs::read_to_string(crate_dir.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
            for name in *names {
                let there = [format!("fn {name}("), format!("fn {name}<"), format!("struct {name} "), format!("const {name}:"), format!("pub {name}: bool")];
                assert!(there.iter().any(|t| text.contains(t.as_str())), "the guide names {name} in {file}, which has none");
                assert!(guide.contains(name), "{name} of {file} is checked here but the guide no longer names it");
            }
        }
        // The other files it sends a reader to, and the test commands' words it says to add one beside.
        for file in ["src/main.rs", "src/skate/input.rs", "src/viltrumite/light.rs", "src/sandbox/menu.rs", "src/skate/CLAUDE.md", "src/viltrumite/CLAUDE.md", "src/sidewinder/CLAUDE.md"] {
            assert!(crate_dir.join(file).is_file(), "the guide names {file}, which is not there");
        }
        let camera = fs::read_to_string(crate_dir.join("src/camera.rs")).unwrap();
        for word in ["\"hero\" =>", "\"skate\" =>", "\"sw\" =>"] {
            assert!(camera.contains(word), "camera.rs has no test command {word}");
        }
    }

    #[test]
    fn the_real_mod_is_found_with_every_need_there() {
        let m = read_mod(&[tree()], "viltrumite");
        assert_eq!(m.fault, None);
        assert_eq!(m.code, "viltrumite");
        let cfg = se_core::sc::parse(&fs::read_to_string(tree().join("viltrumite").join("mod.cfg")).unwrap());
        let needs: Vec<&str> = cfg.all("Need").filter_map(|n| n.str()).collect();
        for must in ["omniman.sevm", "clips.sevc", "sfx/sonic_boom_v2.ogg", "props/nibsuper_rock1.sehm", "sprites/ptfx_smoke_wispy_anim.dds"] {
            assert!(needs.contains(&must), "{must} isn't a Need");
        }
        assert_eq!(needs.iter().filter(|n| n.starts_with("sfx/")).count(), 32, "the plan's sound tables, and the user's mod's punch sounds (2026-11-07)");
    }

    #[test]
    fn the_real_model_and_clips_load() {
        let assets = load_hero_assets(&[tree()], "viltrumite").unwrap();
        assert_eq!(assets.model.bones.len(), 128);
        assert!(assets.clips.clip("bf_idle").is_some());
    }

    /// A file the parsers refuse names itself; the registry greys the row with it (`apply_request`). One that isn't
    /// there says Missing, not Bad, whether it went after the scan or `mod.cfg` never named it.
    #[test]
    fn a_bad_model_or_clip_file_is_named_and_greys_the_row() {
        let root = scratch("bad_hero");
        let real = tree().join("viltrumite");
        let copy = |name: &str| fs::copy(real.join(name), root.join("m").join(name)).unwrap();
        write(&root, "m", "mod.cfg", "Name \"x\"\nCode \"viltrumite\"\n");
        assert_eq!(load_hero_assets(std::slice::from_ref(&root), "m").err().unwrap().0, GreyReason::Missing("omniman.sevm".into()));
        write(&root, "m", "omniman.sevm", "not a model");
        let (grey, why) = load_hero_assets(std::slice::from_ref(&root), "m").err().unwrap();
        assert_eq!(grey, GreyReason::Bad("omniman.sevm".into()));
        assert!(why.contains("SEVM"), "{why}");
        copy("omniman.sevm");
        assert_eq!(load_hero_assets(std::slice::from_ref(&root), "m").err().unwrap().0, GreyReason::Missing("clips.sevc".into()));
        write(&root, "m", "clips.sevc", "SEVC and then nonsense");
        assert_eq!(load_hero_assets(std::slice::from_ref(&root), "m").err().unwrap().0, GreyReason::Bad("clips.sevc".into()));
        copy("clips.sevc");
        assert!(load_hero_assets(std::slice::from_ref(&root), "m").is_ok());

        let mut reg = ModRegistry { mods: vec![read_mod(std::slice::from_ref(&root), "m")] };
        assert_eq!(reg.mods[0].fault, None, "the Need check only looks at sizes");
        reg.mark("m", GreyReason::Bad("clips.sevc".into()));
        assert_eq!(grey_reason(&reg.mods[0], false, false).unwrap().to_string(), "Bad clips.sevc");
        let _ = fs::remove_dir_all(&root);
    }

    /// Rubbish in, or a cut-short copy of, each kind of file the mod has: its own path greys the row, whichever
    /// file is damaged. A real file of each kind passes. The whole real mod passes too.
    #[test]
    fn first_enable_looks_inside_every_kind_of_file() {
        let root = scratch("kinds");
        let real = tree().join("viltrumite");
        let roots = [root.clone()];
        for rel in ["tex/feet_normal_000.dds", "sprites/ptfx_smoke_wispy_anim.dds", "props/nibsuper_rock1.sehm", "sfx/punch_1.ogg"] {
            let whole = fs::read(real.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
            let needs = [rel.to_string()];
            fs::create_dir_all(root.join("m").join(rel).parent().unwrap()).unwrap();
            fs::write(root.join("m").join(rel), &whole).unwrap();
            check_files(&roots, "m", &needs).unwrap_or_else(|e| panic!("{rel}: {e:?}"));
            for damaged in [b"a few bytes of rubbish".to_vec(), vec![0xA5; 4096]] {
                fs::write(root.join("m").join(rel), &damaged).unwrap();
                let (grey, why) = check_files(&roots, "m", &needs).err().unwrap_or_else(|| panic!("{rel} passed with rubbish in it"));
                assert_eq!(grey, GreyReason::Bad(rel.to_string()), "{why}");
            }
            fs::remove_file(root.join("m").join(rel)).unwrap();
            assert_eq!(check_files(&roots, "m", &needs).err().unwrap().0, GreyReason::Missing(rel.to_string()), "gone since the scan");
        }
        // Cut short: the textures' and props' sizes no longer add up. (A sound cut short may still play, shorter.)
        for rel in ["tex/feet_normal_000.dds", "props/nibsuper_rock1.sehm"] {
            let whole = fs::read(real.join(rel)).unwrap();
            fs::create_dir_all(root.join("m").join(rel).parent().unwrap()).unwrap();
            fs::write(root.join("m").join(rel), &whole[..whole.len() - 1]).unwrap();
            assert_eq!(check_files(&roots, "m", &[rel.to_string()]).err().unwrap().0, GreyReason::Bad(rel.to_string()));
        }
        let _ = fs::remove_dir_all(&root);

        let m = read_mod(&[tree()], "viltrumite");
        assert_eq!(m.needs.len(), 58);
        let started = std::time::Instant::now();
        check_files(&[tree()], "viltrumite", &m.needs).unwrap();
        println!("the whole mod checked in {} ms", started.elapsed().as_millis());
    }

    /// The parallel check gives the serial loop's answer (one worker takes the `Need`s strictly in order and stops at the
    /// first wrong one): on every shipped mod, and on a small mod with a file gone, one damaged, and two damaged, where the
    /// earlier one in `mod.cfg` is the one reported.
    #[test]
    fn the_parallel_check_reports_what_the_serial_one_does() {
        let many = std::thread::available_parallelism().map_or(1, |n| n.get()).max(4);
        for id in ["viltrumite", "skate3", "sidewinder"] {
            let m = read_mod(&[tree()], id);
            let started = std::time::Instant::now();
            let serial = check_files_on(&[tree()], id, &m.needs, 1);
            let serial_ms = started.elapsed().as_millis();
            let started = std::time::Instant::now();
            assert_eq!(check_files_on(&[tree()], id, &m.needs, many), serial, "{id}");
            println!("{id}: {} files, serial {serial_ms} ms, {many} workers {} ms", m.needs.len(), started.elapsed().as_millis());
            assert_eq!(serial, Ok(()), "{id}");
        }

        let root = scratch("parallel");
        let real = tree().join("viltrumite");
        let files = ["sfx/sonic_boom_v2.ogg", "tex/feet_normal_000.dds", "props/nibsuper_rock1.sehm", "sfx/punch_1.ogg", "sprites/ptfx_smoke_wispy_anim.dds"];
        let needs: Vec<String> = files.iter().map(|f| f.to_string()).collect();
        let put = |rel: &str| {
            fs::create_dir_all(root.join("m").join(rel).parent().unwrap()).unwrap();
            fs::copy(real.join(rel), root.join("m").join(rel)).unwrap();
        };
        let damage = |rel: &str| fs::write(root.join("m").join(rel), b"a few bytes of rubbish").unwrap();
        let roots = [root.clone()];
        let both = |want: Result<(), GreyReason>| {
            for workers in [1, 2, many] {
                assert_eq!(check_files_on(&roots, "m", &needs, workers).map_err(|e| e.0), want, "{workers} workers");
            }
        };
        files.iter().for_each(|f| put(f));
        both(Ok(()));
        fs::remove_file(root.join("m").join(files[3])).unwrap();
        both(Err(GreyReason::Missing(files[3].to_string())));
        put(files[3]);
        damage(files[2]);
        both(Err(GreyReason::Bad(files[2].to_string())));
        damage(files[4]);
        both(Err(GreyReason::Bad(files[2].to_string())));
        put(files[2]);
        both(Err(GreyReason::Bad(files[4].to_string())));
        let _ = fs::remove_dir_all(&root);
    }

    /// Every sound through the guard and the real decoder, as `mods sound` and step 6 play them. The loops: at
    /// most about 10 s (the plan's trim), no silence at the end, and no click at the seam.
    #[test]
    fn every_sound_decodes_and_the_loops_close() {
        let dir = tree().join("viltrumite").join("sfx");
        let mut count = 0;
        for e in fs::read_dir(&dir).unwrap().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let bytes = fs::read(e.path()).unwrap();
            let (source, facts) = check_sound(bytes).unwrap_or_else(|why| panic!("{name}: {why}"));
            assert!(facts.seconds > 0.1 && facts.peak > 0.01, "{name}: {facts:?}");
            count += 1;
            // (`sentry_flightfx_loop_end` is a one-shot: it ends in silence.)
            if name.ends_with("_loop.ogg") {
                assert!(facts.seconds <= 10.2, "{name}: {facts:?}");
                let samples: Vec<f32> = source.decoder().collect();
                let ch = facts.channels as usize;
                let tail = &samples[samples.len() - 2048 * ch..];
                let rms = |s: &[f32]| (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt();
                let whole = rms(&samples);
                assert!(rms(tail) > 0.2 * whole, "{name}: the end is quiet ({} against {whole}): padding would gap the loop", rms(tail));
                let jump = (0..ch).map(|c| (samples[samples.len() - ch + c] - samples[c]).abs()).fold(0.0f32, f32::max);
                println!("{name}: {facts:?}, tail {} of {whole}, seam jump {jump}", rms(tail));
                assert!(jump < 6.0 * rms(tail).max(0.01) * 0.5 + 0.08, "{name}: a click at the seam, {jump}");
            }
        }
        assert_eq!(count, 32);
    }

    #[test]
    fn what_isnt_ogg_vorbis_is_refused_before_the_decoder() {
        assert!(check_sound(b"RIFF....WAVEfmt ".to_vec()).is_err());
        assert!(check_sound(Vec::new()).is_err());
        assert!(check_sound(b"OggS and not vorbis".to_vec()).is_err());
    }

    /// A sound cut short at any point: refused or a shorter sound, never a panic out of here.
    #[test]
    fn a_sound_cut_short_never_panics() {
        let whole = fs::read(tree().join("viltrumite").join("sfx").join("punch_1.ogg")).unwrap();
        let (_, full) = check_sound(whole.clone()).unwrap();
        for n in [10, 40, 60, 100, 300, 1000, 3000, whole.len() / 2, whole.len() - 1] {
            if let Ok((_, cut)) = check_sound(whole[..n].to_vec()) {
                assert!(cut.seconds <= full.seconds, "{n} bytes: {cut:?}");
            }
        }
    }

    fn write(root: &std::path::Path, id: &str, rel: &str, text: &str) {
        let path = root.join(id).join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    const GOOD: &str = "Name \"Test mod\"\nDescription \"For the tests\"\nCode \"viltrumite\"\nNeed \"a.bin\"\nNeed \"sub/b.bin\"\n";

    #[test]
    fn a_missing_file_greys_the_row_and_finding_it_clears_it() {
        let root = scratch("missing");
        write(&root, "m", "mod.cfg", GOOD);
        write(&root, "m", "a.bin", "x");
        let roots = [root.clone()];
        let m = read_mod(&roots, "m");
        assert_eq!((m.name.as_str(), m.description.as_str(), m.code.as_str()), ("Test mod", "For the tests", "viltrumite"));
        assert_eq!(m.fault, Some(GreyReason::Missing("sub/b.bin".into())));
        assert_eq!(m.fault.as_ref().unwrap().to_string(), "Missing sub/b.bin");
        write(&root, "m", "sub/b.bin", "x");
        assert_eq!(read_mod(&roots, "m").fault, None);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_folder_without_mod_cfg_is_a_grey_row_named_after_it() {
        let root = scratch("nocfg");
        fs::create_dir_all(root.join("empty")).unwrap();
        fs::write(root.join("a_file_not_a_mod"), "x").unwrap();
        let found = scan(&[root.clone()]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "empty");
        assert_eq!(found[0].fault, Some(GreyReason::Missing("mod.cfg".into())));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn bad_files_grey_the_row_and_nothing_panics() {
        let root = scratch("bad");
        let roots = [root.clone()];
        let cfg_bad = Some(GreyReason::Bad("mod.cfg".into()));
        // A mod.cfg that says nothing useful, or isn't text at all.
        for (id, text) in [("nothing", ""), ("no_code", "Name \"x\"\n"), ("no_name", "Code \"viltrumite\"\n"), ("garbage", "{{{ }} \" \u{1} ) Need"), ("need_number", "Name \"x\"\nCode \"viltrumite\"\nNeed 5\n")] {
            write(&root, id, "mod.cfg", text);
            assert_eq!(read_mod(&roots, id).fault, cfg_bad, "{id}");
        }
        fs::create_dir_all(root.join("binary")).unwrap();
        fs::write(root.join("binary").join("mod.cfg"), [0xffu8, 0xfe, 0x00, 0x80]).unwrap();
        assert_eq!(read_mod(&roots, "binary").fault, cfg_bad);
        // A needed file cut short, a folder where a file should be, a path that leaves the mod's folder.
        write(&root, "m", "empty.bin", "");
        fs::create_dir_all(root.join("m").join("dir.bin")).unwrap();
        write(&root, "m", "mod.cfg", "Name \"x\"\nCode \"viltrumite\"\nNeed \"empty.bin\"\n");
        assert_eq!(read_mod(&roots, "m").fault, Some(GreyReason::Bad("empty.bin".into())));
        write(&root, "m", "mod.cfg", "Name \"x\"\nCode \"viltrumite\"\nNeed \"dir.bin\"\n");
        assert_eq!(read_mod(&roots, "m").fault, Some(GreyReason::Bad("dir.bin".into())));
        for rel in ["../other/mod.cfg", "C:/Windows/notepad.exe", "/etc/passwd", ""] {
            write(&root, "m", "mod.cfg", &format!("Name \"x\"\nCode \"viltrumite\"\nNeed \"{rel}\"\n"));
            assert_eq!(read_mod(&roots, "m").fault, Some(GreyReason::Bad(rel.into())), "{rel}");
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn an_unknown_code_needs_a_newer_build() {
        let root = scratch("code");
        write(&root, "m", "mod.cfg", "Name \"From the future\"\nCode \"warp_kittens\"\nNeed \"never_there.bin\"\n");
        let m = read_mod(&[root.clone()], "m");
        assert_eq!(m.name, "From the future");
        assert_eq!(m.fault, Some(GreyReason::NewerBuild));
        assert_eq!(m.fault.unwrap().to_string(), "Needs a newer build");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn the_first_root_wins_and_the_second_fills_in() {
        let (a, b) = (scratch("root_a"), scratch("root_b"));
        // Beside the exe: its own copy of a mod, whose file is only in the source tree (orbital.rs's rule
        // is per file). Only in the source tree: another mod.
        write(&a, "both", "mod.cfg", "Name \"From A\"\nCode \"viltrumite\"\nNeed \"only_b.bin\"\n");
        write(&b, "both", "mod.cfg", "Name \"From B\"\nCode \"viltrumite\"\n");
        write(&b, "both", "only_b.bin", "x");
        write(&b, "only_b", "mod.cfg", "Name \"Tree\"\nCode \"viltrumite\"\n");
        // No `mods` folder at all beside the exe is the usual case (the baseline's folder, the run from target).
        let roots = [a.join("no_such_folder"), a.clone(), b.clone()];
        let found = scan(&roots);
        assert_eq!(found.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["both", "only_b"]);
        assert_eq!(found[0].name, "From A");
        assert_eq!(found[0].fault, None);
        assert_eq!(found[1].name, "Tree");
        assert_eq!(find_file(&roots, "both", "only_b.bin"), Some(b.join("both").join("only_b.bin")));
        assert_eq!(find_file(&roots, "both", "mod.cfg"), Some(a.join("both").join("mod.cfg")));
        assert_eq!(scan(&[a.join("no_such_folder")]).len(), 0);
        let _ = fs::remove_dir_all(a);
        let _ = fs::remove_dir_all(b);
    }

    #[test]
    fn the_shipped_mod_is_good_in_this_tree() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets").join("mods");
        let found = scan(&[root]);
        let m = found.iter().find(|m| m.id == "viltrumite").expect("assets/mods/viltrumite");
        assert_eq!(m.code, "viltrumite");
        assert_eq!(m.name, "Viltrumite powers");
        assert_eq!(m.fault, None);
        assert!(!m.description.is_empty());
    }

    #[test]
    fn a_file_fault_comes_before_what_the_game_is_doing() {
        let mut m = ModInfo { id: "m".into(), name: "M".into(), description: String::new(), code: "viltrumite".into(), fault: None, needs: Vec::new() };
        assert_eq!(grey_reason(&m, false, false), None);
        assert_eq!(grey_reason(&m, true, false), Some(GreyReason::Piloting));
        assert_eq!(grey_reason(&m, false, true), Some(GreyReason::Script));
        assert_eq!(grey_reason(&m, true, true), Some(GreyReason::Piloting));
        m.fault = Some(GreyReason::Missing("a".into()));
        assert_eq!(grey_reason(&m, true, true), m.fault);
    }

    #[test]
    fn a_parser_refusing_a_file_greys_the_row_from_then_on() {
        let mut reg = ModRegistry {
            mods: vec![ModInfo { id: "m".into(), name: "M".into(), description: String::new(), code: "viltrumite".into(), fault: None, needs: Vec::new() }],
        };
        reg.mark("m", GreyReason::Bad("omniman.sevm".into()));
        reg.mark("nobody", GreyReason::Bad("x".into()));
        assert_eq!(grey_reason(reg.get("m").unwrap(), false, false), Some(GreyReason::Bad("omniman.sevm".into())));
        reg.mark("m", GreyReason::Missing("sfx/a.ogg".into()));
        assert_eq!(grey_reason(reg.get("m").unwrap(), false, false).unwrap().to_string(), "Missing sfx/a.ogg");
    }

    /// The two systems that decide what is on, without the rest of the game.
    /// Empty assets: these tests turn mods on and off without reading the real files.
    fn no_assets() -> HeroAssets {
        let model = HeroModel { bones: vec![], draws: vec![], vertices: vec![], indices: vec![], cape_first: None, cape_chains: 0, cape_links: 0, bounds_min: Vec3::ZERO, bounds_max: Vec3::ZERO };
        let clips = ClipSet { fps: 30.0, bone_count: 0, clips: vec![], tracks: vec![], events: vec![], quats: vec![], roots: vec![] };
        HeroAssets { model, clips }
    }

    /// First enable: the real files parse and stay; a folder whose files don't turns grey and stays off.
    #[test]
    fn first_enable_reads_the_files_and_a_refusal_greys_the_row() {
        let mut app = control_app(&[("viltrumite", None), ("no_files_here", None)]);
        app.world_mut().remove_resource::<HeroAssets>();
        ask(&mut app, on("no_files_here"));
        assert_eq!(active(&app), None);
        let row = app.world().resource::<ModRegistry>().get("no_files_here").unwrap().clone();
        assert_eq!(grey_reason(&row, false, false).unwrap().to_string(), "Missing omniman.sevm");
        assert!(!app.world().contains_resource::<HeroAssets>());
        ask(&mut app, on("viltrumite"));
        assert_eq!(active(&app).as_deref(), Some("viltrumite"));
        app.update();
        let assets = app.world().resource::<HeroAssets>();
        assert_eq!(assets.model.bones.len(), 128);
        assert!(!assets.clips.clips.is_empty());
    }

    fn control_app(mods: &[(&str, Option<GreyReason>)]) -> App {
        let mut app = App::new();
        let mods = mods
            .iter()
            .map(|(id, fault)| ModInfo { id: id.to_string(), name: id.to_string(), description: String::new(), code: "viltrumite".into(), fault: fault.clone(), needs: Vec::new() })
            .collect();
        app.insert_resource(ModRegistry { mods })
            .insert_resource(no_assets())
            .init_resource::<ModControl>()
            .init_resource::<Flight>()
            .init_resource::<ScriptRunner>()
            .add_systems(Update, (off_for_pilot_or_script.run_if(mod_on), apply_request.run_if(has_request)).chain());
        app
    }

    fn ask(app: &mut App, request: ModRequest) {
        app.world_mut().resource_mut::<ModControl>().request = Some(request);
        app.update();
    }

    fn on(id: &str) -> ModRequest {
        ModRequest::On { id: id.to_string(), dev: false }
    }

    fn active(app: &App) -> Option<String> {
        app.world().resource::<ModControl>().active.clone()
    }

    #[test]
    fn turning_on_and_off() {
        let mut app = control_app(&[("a", None), ("b", None), ("grey", Some(GreyReason::Missing("x".into())))]);
        ask(&mut app, on("a"));
        assert_eq!(active(&app).as_deref(), Some("a"));
        // Viltrumite's code: the hero's systems run, and the row reads Loading until he can show.
        let control = app.world().resource::<ModControl>();
        assert!(control.hero && control.loading);
        // One at a time; a grey or unknown mod changes nothing; off is always allowed.
        ask(&mut app, on("b"));
        assert_eq!(active(&app).as_deref(), Some("b"));
        ask(&mut app, on("grey"));
        ask(&mut app, on("nobody"));
        assert_eq!(active(&app).as_deref(), Some("b"));
        ask(&mut app, ModRequest::Off);
        assert_eq!(active(&app), None);
        let control = app.world().resource::<ModControl>();
        assert!(!control.hero && !control.loading);
        ask(&mut app, ModRequest::Off);
        assert_eq!(active(&app), None);
    }

    #[test]
    fn piloting_turns_it_off_and_keeps_it_off() {
        let mut app = control_app(&[("a", None)]);
        ask(&mut app, on("a"));
        app.world_mut().resource_mut::<Flight>().active = true;
        app.update();
        assert_eq!(active(&app), None);
        ask(&mut app, on("a"));
        assert_eq!(active(&app), None);
        app.world_mut().resource_mut::<Flight>().active = false;
        ask(&mut app, on("a"));
        assert_eq!(active(&app).as_deref(), Some("a"));
    }

    #[test]
    fn a_script_starting_turns_it_off_and_keeps_it_off() {
        let mut app = control_app(&[("a", None)]);
        ask(&mut app, on("a"));
        app.world_mut().resource_mut::<ScriptRunner>().request("scripts/x.se");
        app.update();
        assert_eq!(active(&app), None);
        ask(&mut app, on("a"));
        assert_eq!(active(&app), None);
    }

    /// The plugin's own order against the real key 4, whichever way round the systems were added: the mod
    /// is off in the very frame piloting starts (flow F3), and asking for it that frame changes nothing.
    #[test]
    fn key_4_turns_the_mod_off_in_the_frame_piloting_starts() {
        for camera_first in [true, false] {
            for already_on in [true, false] {
                let mut app = App::new();
                app.init_resource::<ButtonInput<KeyCode>>()
                    .init_resource::<crate::camera::FlyCamera>()
                    .init_resource::<crate::messages::Messages>()
                    .init_resource::<bevy_egui::EguiUserTextures>()
                    .init_resource::<Flight>()
                    .init_resource::<ScriptRunner>()
                    .init_resource::<ButtonInput<MouseButton>>()
                    .init_resource::<AccumulatedMouseMotion>()
                    .init_resource::<AccumulatedMouseScroll>()
                    .insert_resource(crate::i18n::I18n::new(&se_core::vfs::Vfs::new(), "eng"));
                if camera_first {
                    app.add_systems(Update, crate::camera::move_mode_keys).add_plugins(ModsPlugin);
                } else {
                    app.add_plugins(ModsPlugin).add_systems(Update, crate::camera::move_mode_keys);
                }
                app.insert_resource(no_assets());
                app.update(); // Startup's scan of the real folders: the test's own list replaces it.
                app.world_mut().resource_mut::<ModRegistry>().mods =
                    vec![ModInfo { id: "a".into(), name: "a".into(), description: String::new(), code: "viltrumite".into(), fault: None, needs: Vec::new() }];
                if already_on {
                    ask(&mut app, on("a"));
                    assert_eq!(active(&app).as_deref(), Some("a"));
                } else {
                    app.world_mut().resource_mut::<ModControl>().request = Some(on("a"));
                }
                let ship = app.world_mut().spawn_empty().id();
                app.world_mut().resource_mut::<Flight>().ship = Some(ship);
                app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Digit4);
                app.update();
                assert!(app.world().resource::<Flight>().active, "key 4 pilots the parked ship");
                assert_eq!(active(&app), None, "camera_first {camera_first}, already_on {already_on}");
            }
        }
    }
}
