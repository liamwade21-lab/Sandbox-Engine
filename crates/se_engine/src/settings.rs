//! Persistent user settings, stored in SpaceEngine's own `.cfg` syntax at
//! `%APPDATA%/SpaceEngine-rs-v2/settings.cfg` (or `./settings.cfg` elsewhere), never in the SE install.
//!
//! As SE's `config/main-user.cfg` over `main-def.cfg`: the defaults come from the install's main-def.cfg
//! (each module reads its keys), and this file holds the user's values by SE's key names, in SE's blocks
//! (`PostEffects`, `Export`, the graphics preset's keys). SE creates its user file on first run ("Creating
//! user config file") and picks the graphics preset from the video memory on a hardware or version change
//! (FUN_14030b0e0, `DetectVersionChange`); the port does the same on first run or when the saved `GPU` or
//! `Version` differs. "Reset settings" deletes the file and restarts.

use std::path::PathBuf;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use crate::bloom::BloomSettings;
use crate::camera::{FlyCamera, MainCamera};
use crate::color_correction::{ColorCorrection, FinalImage};
use crate::config::EngineConfig;
use crate::data::SeData;
use crate::exposure::{ExposureComp, PhotoMode};
use crate::graphics::{GraphicsSettings, Quality};
use crate::i18n::I18n;
use crate::lensflare::LensFlareSettings;
use crate::music::MusicState;
use crate::overlay::{KindSet, MarkerKind, OverlaySettings, SkySwitches};
use crate::screenshot::ScreenshotSettings;
use crate::sidewinder::pilot::{DEFAULT_MOUSE_SENSITIVITY, MOUSE_SENSITIVITY_RANGE};
use crate::sidewinder::MouseSetting;
use crate::stars::StarSettings;
use crate::switches::RenderSwitches;

pub struct SettingsPlugin;

impl Plugin for SettingsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ResetRequest>()
            .add_systems(PostStartup, load_settings)
            .add_systems(Update, (apply_pending_color, save_when_changed, reset_settings).chain())
            .add_systems(Last, save_on_exit.after(bevy::window::ExitSystems).after(crate::scripting::stop_on_exit))
            .add_systems(Last, restart_after_reset.after(crate::session::save_on_exit).after(save_on_exit));
    }
}

/// "Reset settings" confirmed in the settings window.
#[derive(Resource, Default)]
pub struct ResetRequest(pub bool);

/// Scripted runs (`--run`, `--screenshot`) neither read nor write the user's settings,
/// so tests are reproducible and leave no camera state behind.
pub fn scripted(cfg: &EngineConfig) -> bool {
    !cfg.commands.is_empty() || cfg.screenshot.is_some() || cfg.script.is_some()
}

/// Version 2's user folder in `%APPDATA%`. Version 1 (a separate copy of the port) keeps
/// `SpaceEngine-rs`: the two must not write each other's files (version 1 would drop the keys it doesn't
/// know), so version 2 starts from a copy of version 1's folder (`prepare_user_dir`).
pub const USER_DIR: &str = "SpaceEngine-rs-v2";
const V1_USER_DIR: &str = "SpaceEngine-rs";

/// A user file in `%APPDATA%/SpaceEngine-rs-v2/` (or the working directory when APPDATA is unset).
pub fn user_file(name: &str) -> PathBuf {
    std::env::var_os("APPDATA")
        .map(|p| PathBuf::from(p).join(USER_DIR).join(name))
        .unwrap_or_else(|| PathBuf::from(name))
}

/// First run of version 2: copy version 1's user folder (settings, saved session, places, ships) into
/// version 2's when only version 1's exists. Called first thing in `main`, before anything (the log file)
/// creates the folder; returns a line for the log once logging is up (`Err` for a warning). A failed copy
/// starts with defaults; version 1's folder is only ever read.
pub fn prepare_user_dir() -> Option<Result<String, String>> {
    let appdata = PathBuf::from(std::env::var_os("APPDATA")?);
    let (v1, v2) = (appdata.join(V1_USER_DIR), appdata.join(USER_DIR));
    match copy_v1_folder(&v1, &v2) {
        Ok(true) => Some(Ok(format!("first run of version 2: copied {} to {}", v1.display(), v2.display()))),
        Ok(false) => None,
        Err(e) => Some(Err(format!("could not copy {} to {} ({e}); starting with default settings", v1.display(), v2.display()))),
    }
}

/// Copies `v1` to `v2` when `v2` doesn't exist and `v1` does; `Ok(true)` when it did. The copy is made in a
/// sibling `<v2>.partial` and renamed into place, so a failed copy leaves no half-filled `v2` behind.
fn copy_v1_folder(v1: &std::path::Path, v2: &std::path::Path) -> std::io::Result<bool> {
    if v2.exists() || !v1.is_dir() {
        return Ok(false);
    }
    let mut partial = v2.as_os_str().to_owned();
    partial.push(".partial");
    let partial = PathBuf::from(partial);
    // A leftover from an interrupted first run: this function's own scratch folder.
    if partial.exists() {
        std::fs::remove_dir_all(&partial)?;
    }
    let done = copy_dir(v1, &partial).and_then(|()| std::fs::rename(&partial, v2));
    if done.is_err() {
        let _ = std::fs::remove_dir_all(&partial);
    }
    done.map(|()| true)
}

/// Copies a folder's files and subfolders (links are skipped).
fn copy_dir(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_dir(&entry.path(), &to.join(entry.file_name()))?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), to.join(entry.file_name()))?;
        }
    }
    Ok(())
}

fn settings_path() -> PathBuf {
    user_file("settings.cfg")
}

/// Every setting persisted, live.
#[derive(SystemParam)]
struct Live<'w, 's> {
    stars: ResMut<'w, StarSettings>,
    overlay: ResMut<'w, OverlaySettings>,
    cam: ResMut<'w, FlyCamera>,
    music: Option<ResMut<'w, MusicState>>,
    sound: ResMut<'w, crate::sound::SoundSettings>,
    ship_mouse: Option<ResMut<'w, MouseSetting>>,
    i18n: ResMut<'w, I18n>,
    skin: ResMut<'w, crate::skin::Skin>,
    gfx: ResMut<'w, GraphicsSettings>,
    lens: ResMut<'w, LensFlareSettings>,
    bloom: ResMut<'w, BloomSettings>,
    display: Res<'w, crate::display::DisplaySettings>,
    switches: ResMut<'w, RenderSwitches>,
    post: (ResMut<'w, PhotoMode>, ResMut<'w, ExposureComp>, ResMut<'w, FinalImage>, ResMut<'w, ScreenshotSettings>),
    planets: (Option<ResMut<'w, crate::terrain::SelfEmission>>, Option<ResMut<'w, crate::terrain::WaterDisplay>>),
    /// Throw's surface grid (`ThrowSurfaceGrid`: auto, off or an atlas height; no menu entry).
    throw_surface: Option<ResMut<'w, crate::throw::SurfaceGridSetting>>,
    deep_sky: (ResMut<'w, crate::procgalaxies::ProcSettings>, Option<ResMut<'w, crate::clusters::ClusterSettings>>),
    color: Query<'w, 's, &'static ColorCorrection, With<MainCamera>>,
    capture: (ResMut<'w, crate::projection::ProjectionSettings>, ResMut<'w, crate::capture::SkyboxSettings>),
    adapter: Option<Res<'w, bevy::render::renderer::RenderAdapterInfo>>,
}

/// Everything persisted, as one comparable snapshot.
#[derive(Debug, Clone, PartialEq)]
struct Snapshot {
    mag_limit: f32,
    star_overbright: f32,
    star_size: f32,
    star_saturation: f32,
    star_desaturation: f32,
    star_color_shift: f32,
    illum_saturation: f32,
    illum_saturation_auto: bool,
    star_points: u32,
    blur_length: f32,
    /// `PointFlareBright`, `PointFlareDecay`, `LinkScaleToScreenRes`.
    flare: (f32, f32, bool),
    fov: f32,
    /// SE's `AutoHorizon` (Controls).
    auto_horizon: bool,
    orbits: bool,
    labels_mode: u8,
    markers: bool,
    /// SE's per-kind `ShowOrbits*`, `ShowLabels*`, `ShowMarkers*`.
    kinds: [KindSet; 3],
    /// SE's constellation and grid switches ([`SkySwitches::KEYS`]).
    sky: [bool; 12],
    /// SE's switches for what is drawn around planets ([`RenderSwitches::KEYS`]).
    render: [bool; 13],
    /// `ShowProcGalaxies`, `ShowProcClusters`, `ShowProcNebulae`, `ShowCatClusters`.
    deep_sky: [bool; 4],
    star_label_mag: f32,
    show_fps: bool,
    info_full: bool,
    music: bool,
    music_volume: f32,
    /// SE's SoundVolume and the two weather controls.
    sound_volume: f32,
    weather_volume: f32,
    thunder_volume: f32,
    /// The Sidewinder's mouse sensitivity (`SidewinderMouseSensitivity`, U3).
    ship_mouse: f32,
    language: String,
    /// The interface skin (SE's `Skin`).
    skin: String,
    gfx_preset: String,
    gfx: Quality,
    lens: LensFlareSettings,
    bloom: BloomSettings,
    display: crate::display::DisplaySettings,
    photo_mode: u8,
    /// SE's `ExposureComp` (negated: positive darker).
    exposure_comp: f32,
    tone: String,
    /// `Brightness`, `Contrast`, `Saturation`, `Gamma`.
    bcsg: [f32; 4],
    dithering: bool,
    /// `Sharpness`.
    sharpness: f32,
    /// `EnableSelfEmission`, `SelfEmissionBright`.
    self_emission: (bool, f32),
    show_water: bool,
    /// `ThrowSurfaceGrid`.
    throw_surface: String,
    shots: ScreenshotSettings,
    /// SE's `Export` `SkyboxFormat`.
    skybox_format: String,
    /// SE's `Projection` block.
    projection: crate::projection::ProjectionSettings,
    gpu: String,
}

impl Snapshot {
    fn capture(l: &Live) -> Self {
        let (photo, exposure, fi, shots) = (&l.post.0, &l.post.1, &l.post.2, &l.post.3);
        let (s, o) = (&*l.stars, &*l.overlay);
        Self {
            language: l.i18n.lang().to_string(),
            skin: l.skin.name.clone(),
            gfx_preset: l.gfx.preset.clone(),
            gfx: l.gfx.quality.clone(),
            lens: l.lens.clone(),
            bloom: l.bloom.clone(),
            display: l.display.clone(),
            mag_limit: s.mag_limit,
            star_overbright: s.overbright,
            star_size: s.point_scale,
            star_saturation: s.saturation,
            star_desaturation: s.desaturation,
            star_color_shift: s.color_shift,
            illum_saturation: s.illum_saturation,
            illum_saturation_auto: s.illum_saturation_auto,
            star_points: s.point_style.method(),
            blur_length: s.blur_length,
            flare: (s.flare_bright, s.flare_decay, s.link_screen_res),
            fov: l.cam.fov_deg,
            auto_horizon: l.cam.auto_horizon,
            orbits: o.orbits,
            labels_mode: o.labels_mode,
            markers: o.markers,
            kinds: [o.orbit_kinds, o.label_kinds, o.marker_kinds],
            sky: o.sky.saved(),
            render: l.switches.saved(),
            deep_sky: [l.deep_sky.0.galaxies, l.deep_sky.0.clusters, l.deep_sky.0.nebulae, l.deep_sky.1.as_ref().is_none_or(|c| c.show_cat)],
            star_label_mag: o.star_label_mag,
            show_fps: o.show_fps,
            info_full: o.info_full,
            music: l.music.as_ref().map(|m| m.enabled).unwrap_or(true),
            music_volume: l.music.as_ref().map(|m| m.volume).unwrap_or(crate::music::DEFAULT_VOLUME),
            sound_volume: l.sound.volume,
            weather_volume: l.sound.weather,
            thunder_volume: l.sound.thunder,
            ship_mouse: l.ship_mouse.as_ref().map_or(DEFAULT_MOUSE_SENSITIVITY, |m| m.sensitivity),
            photo_mode: photo.0,
            exposure_comp: -exposure.stops,
            tone: fi.tone_name().to_string(),
            bcsg: l.color.iter().next().map(|c| c.values()).unwrap_or(ColorCorrection::default().values()),
            dithering: fi.dithering,
            sharpness: fi.sharpness,
            self_emission: l.planets.0.as_ref().map_or((true, 1.0), |e| (e.enabled, e.bright)),
            show_water: l.planets.1.as_ref().is_none_or(|w| w.show),
            throw_surface: l.throw_surface.as_deref().copied().unwrap_or_default().cfg_value(),
            shots: (**shots).clone(),
            skybox_format: l.capture.1.format.clone(),
            projection: (*l.capture.0).clone(),
            gpu: l.adapter.as_ref().map(|a| a.name.clone()).unwrap_or_default(),
        }
    }

    fn to_cfg(&self) -> String {
        let b = |v: bool| if v { "true" } else { "false" };
        format!(
            "// SpaceEngine-rs user settings (overrides of the install's config/main-def.cfg)\nVersion \"{}\"\nSettings\n{{\n\tStarMagnLimit   {}\n\tPointOverbright {}\n\tPointScale      {}\n\tStarColorSaturation {}\n\tPointDesaturation {}\n\tStarColorShift  {}\n\tSunIllumSaturation {}\n\tIllumSaturationAuto {}\n\tStarPointMethod {}\n\tMotionBlurLength {}\n\tPointFlareBright {}\n\tPointFlareDecay {}\n\tLinkScaleToScreenRes {}\n\tFOV             {}\n\tAutoHorizon     {}\n\tShowOrbits      {}\n\tLabelsMode      {}\n\tShowMarkers     {}\n\tStarNameMagn    {}\n\tFPS             {}\n\tTextMode        {}\n\tMusic           {}\n\tMusicVolume     {}\n\tSoundVolume     {}\n{}{}\tLanguage        \"{}\"\n\tSkin            \"{}\"\n\tEnableSelfEmission {}\n\tSelfEmissionBright {}\n\tShowWater       {}\n\tThrowSurfaceGrid \"{}\"\n{}}}\n",
            env!("CARGO_PKG_VERSION"),
            self.mag_limit,
            self.star_overbright,
            self.star_size,
            self.star_saturation,
            self.star_desaturation,
            self.star_color_shift,
            self.illum_saturation,
            b(self.illum_saturation_auto),
            self.star_points,
            self.blur_length,
            self.flare.0,
            self.flare.1,
            b(self.flare.2),
            self.fov,
            b(self.auto_horizon),
            b(self.orbits),
            self.labels_mode,
            b(self.markers),
            self.star_label_mag,
            b(self.show_fps),
            if self.info_full { 2 } else { 1 },
            b(self.music),
            (self.music_volume * 100.0).round(),
            (self.sound_volume * 100.0).round(),
            weather_cfg(self.weather_volume, self.thunder_volume),
            ship_mouse_cfg(self.ship_mouse),
            self.language,
            self.skin,
            b(self.self_emission.0),
            self.self_emission.1,
            b(self.show_water),
            self.throw_surface,
            self.filters_cfg()
        ) + &self.post_cfg()
            + &self.graphics_cfg()
            + &self.display.to_cfg()
            + &self.projection.to_cfg()
    }

    /// The per-kind overlay filters and switches, by SE's keys.
    fn filters_cfg(&self) -> String {
        let mut out = String::new();
        for (set, filter) in self.kinds.iter().zip(["ShowOrbits", "ShowLabels", "ShowMarkers"]) {
            for k in MarkerKind::ALL {
                out += &format!("\t{filter}{} {}\n", k.key(), set.has(k));
            }
        }
        for (key, on) in SkySwitches::KEYS.iter().zip(self.sky) {
            out += &format!("\t{key} {on}\n");
        }
        for (key, on) in RenderSwitches::KEYS.iter().zip(self.render) {
            out += &format!("\t{key} {on}\n");
        }
        for (key, on) in DEEP_SKY_KEYS.iter().zip(self.deep_sky) {
            out += &format!("\t{key} {on}\n");
        }
        out
    }

    /// SE's `PostEffects` (photo mode, exposure, tone shader, colour correction) and `Export` blocks.
    fn post_cfg(&self) -> String {
        let [br, co, sa, ga] = self.bcsg;
        let s = &self.shots;
        format!(
            "PostEffects\n{{\n\tPhotoMode         {}\n\tExposureComp      {}\n\tToneMappingShader \"{}\"\n\tBrightness        {br}\n\tContrast          {co}\n\tSaturation        {sa}\n\tGamma             {ga}\n\tDithering         {}\n\tSharpness         {}\n}}\nExport\n{{\n\tScreenshotFormat  \"{}\"\n\tJpegQuality       {}\n\tSaveAlpha         {}\n\tSkyboxFormat      \"{}\"\n}}\n",
            self.photo_mode, self.exposure_comp, self.tone, self.dithering, self.sharpness, s.format, s.jpeg_quality, s.save_alpha, self.skybox_format
        )
    }

    fn graphics_cfg(&self) -> String {
        let b = |v: bool| if v { "true" } else { "false" };
        let l = &self.lens;
        format!(
            "Graphics\n{{\n\tPreset            \"{}\"\n\tGPU               \"{}\"\n{}\tEnableLensFlares  {}\n\tEnableLensGhosts  {}\n\tEnablePseudoFlares {}\n\tLensFlareScale    {}\n\tLensFlareBright   {}\n\tPseudoFlareBright {}\n\tLensFlarePreset   \"{}\"\n\tLensGhostPreset   \"{}\"\n\tPseudoFlarePreset \"{}\"\n\tEnableBloom       {}\n\tBloomBright       {}\n\tBloomThreshold    {}\n}}\n",
            self.gfx_preset,
            self.gpu,
            self.gfx.cfg_lines(),
            b(l.flares),
            b(l.ghosts),
            b(l.pseudo),
            l.scale,
            l.bright,
            l.pseudo_bright,
            l.flare_preset,
            l.ghost_preset,
            l.pseudo_preset,
            b(self.bloom.enabled),
            self.bloom.bright,
            self.bloom.threshold
        )
    }
}

/// The Sidewinder's mouse sensitivity's line of the `Settings` block (U3, ARCHITECTURE.md A9).
fn ship_mouse_cfg(sensitivity: f32) -> String {
    format!("\tSidewinderMouseSensitivity {sensitivity}\n")
}

/// The saved mouse sensitivity, if the block has a usable one (finite, over 0), clamped to the slider's range; a file
/// without the key keeps the default.
fn load_ship_mouse(b: &se_core::sc::Block) -> Option<f32> {
    b.f64("SidewinderMouseSensitivity").filter(|v| v.is_finite() && *v > 0.0).map(|v| (v as f32).clamp(*MOUSE_SENSITIVITY_RANGE.start(), *MOUSE_SENSITIVITY_RANGE.end()))
}

/// SE's deep-sky filters kept in the `Settings` block.
const DEEP_SKY_KEYS: [&str; 4] = ["ShowProcGalaxies", "ShowProcClusters", "ShowProcNebulae", "ShowCatClusters"];

#[derive(Resource)]
struct Saved {
    last: Snapshot,
    timer: f32,
    /// With `SE_NO_MUSIC` set, the saved music preference is kept as it was.
    keep_music: Option<bool>,
    /// With `SE_LANG` set, the saved language is kept as it was.
    keep_lang: Option<String>,
}

impl Saved {
    fn capture(&self, l: &Live) -> Snapshot {
        let mut snap = Snapshot::capture(l);
        if let Some(m) = self.keep_music {
            snap.music = m;
        }
        if let Some(lang) = &self.keep_lang {
            snap.language = lang.clone();
        }
        snap
    }
}

/// `Brightness`/`Contrast`/`Saturation`/`Gamma` read before the camera had its colour correction.
#[derive(Resource)]
struct PendingColor([f32; 4]);

fn apply_pending_color(mut commands: Commands, pending: Option<Res<PendingColor>>, mut cams: Query<&mut ColorCorrection, With<MainCamera>>) {
    let Some(p) = pending else { return };
    let [br, co, sa, ga] = p.0;
    let mut done = false;
    for mut c in &mut cams {
        c.bcsg = ColorCorrection::new(br, co, sa, ga).bcsg;
        done = true;
    }
    if done {
        commands.remove_resource::<PendingColor>();
    }
}

fn weather_cfg(weather: f32, thunder: f32) -> String {
    format!("\tWeatherVolume   {:.0}\n\tThunderVolume   {:.0}\n", weather * 100.0, thunder * 100.0)
}

fn load_weather_volumes(b: &se_core::sc::Block, sound: &mut crate::sound::SoundSettings) {
    for (key, value) in [("WeatherVolume", &mut sound.weather), ("ThunderVolume", &mut sound.thunder)] {
        if let Some(v) = b.f64(key).filter(|v| v.is_finite()) {
            *value = (v / 100.0).clamp(0.0, 1.0) as f32;
        }
    }
}

fn load_settings(mut commands: Commands, cfg: Res<EngineConfig>, data: Res<SeData>, mut live: Live) {
    if scripted(&cfg) {
        return;
    }
    let no_music = std::env::var_os("SE_NO_MUSIC").is_some();
    // SE_LANG (testing) wins over the saved language, as SE_NO_MUSIC does for music.
    let lang_forced = std::env::var_os("SE_LANG").is_some();
    // SE_NO_PROCGAL / SE_PROC (testing) win over the saved deep-sky filters.
    let proc_forced = std::env::var_os("SE_NO_PROCGAL").is_some() || std::env::var_os("SE_PROC").is_some();
    let mut saved_music = true;
    let mut saved_lang: Option<String> = None;
    let text = std::fs::read_to_string(settings_path()).ok();
    // FUN_14030b0e0: the optimal preset on first run or a hardware / version change.
    let doc = text.as_deref().map(se_core::sc::parse);
    let gpu_now = live.adapter.as_ref().map(|a| a.name.clone()).unwrap_or_default();
    let saved_gpu = doc.as_ref().and_then(|d| d.sub("Graphics")).and_then(|g| g.str("GPU").map(str::to_string));
    let saved_version = doc.as_ref().and_then(|d| d.str("Version").map(str::to_string));
    // A file from an older port has neither key: not a change (its saved preset stays), but it is
    // rewritten at once so they are there from then on.
    let changed = doc.is_none()
        || saved_gpu.as_deref().is_some_and(|g| g != gpu_now)
        || saved_version.as_deref().is_some_and(|v| v != env!("CARGO_PKG_VERSION"));
    let rewrite = cfg.safe_gpu || changed || saved_version.is_none() || saved_gpu.is_none();
    if let Some(doc) = &doc {
        if let Some(b) = doc.sub("Settings") {
            let f = |k: &str, v: &mut f32| {
                if let Some(x) = b.f64(k) {
                    *v = x as f32;
                }
            };
            let bo = |k: &str, v: &mut bool| {
                if let Some(x) = b.bool(k) {
                    *v = x;
                }
            };
            let stars = &mut *live.stars;
            // SE's key names (the port's earlier StarMagLimit/StarBrightness/StarSize/StarSaturation
            // meant something else and are ignored).
            f("StarMagnLimit", &mut stars.mag_limit);
            stars.mag_limit_reset = stars.mag_limit;
            f("PointOverbright", &mut stars.overbright);
            f("PointScale", &mut stars.point_scale);
            f("StarColorSaturation", &mut stars.saturation);
            f("PointDesaturation", &mut stars.desaturation);
            f("StarColorShift", &mut stars.color_shift);
            f("SunIllumSaturation", &mut stars.illum_saturation);
            bo("IllumSaturationAuto", &mut stars.illum_saturation_auto);
            f("MotionBlurLength", &mut stars.blur_length);
            f("PointFlareBright", &mut stars.flare_bright);
            f("PointFlareDecay", &mut stars.flare_decay);
            bo("LinkScaleToScreenRes", &mut stars.link_screen_res);
            if let Some(m) = b.f64("StarPointMethod") {
                stars.point_style = crate::stars::PointStyle::from_method(m as u32);
            }
            f("FOV", &mut live.cam.fov_deg);
            bo("AutoHorizon", &mut live.cam.auto_horizon);
            let o = &mut *live.overlay;
            bo("ShowOrbits", &mut o.orbits);
            bo("ShowMarkers", &mut o.markers);
            match (b.f64("LabelsMode"), b.bool("ShowLabels")) {
                (Some(m), _) => o.labels_mode = m.clamp(0.0, 2.0) as u8,
                // The port's earlier ShowLabels / ShowStarNames.
                (None, Some(on)) => o.labels_mode = on as u8,
                _ => {}
            }
            if let Some(on) = b.bool("ShowStarNames") {
                o.label_kinds.set(MarkerKind::Star, on);
            }
            for k in MarkerKind::ALL {
                for (filter, set) in [("ShowOrbits", &mut o.orbit_kinds), ("ShowLabels", &mut o.label_kinds), ("ShowMarkers", &mut o.marker_kinds)] {
                    if let Some(on) = b.bool(&format!("{filter}{}", k.key())) {
                        set.set(k, on);
                    }
                }
            }
            for key in SkySwitches::KEYS {
                if let Some(on) = b.bool(key) {
                    o.sky.set_var(key, on);
                }
            }
            for key in RenderSwitches::KEYS {
                if let Some(on) = b.bool(key) {
                    live.switches.set_var(key, on);
                }
            }
            if !proc_forced {
                let p = &mut *live.deep_sky.0;
                bo("ShowProcGalaxies", &mut p.galaxies);
                bo("ShowProcClusters", &mut p.clusters);
                bo("ShowProcNebulae", &mut p.nebulae);
            }
            if let Some(c) = live.deep_sky.1.as_mut() {
                bo("ShowCatClusters", &mut c.show_cat);
            }
            f("StarNameMagn", &mut o.star_label_mag);
            bo("FPS", &mut o.show_fps);
            if let Some(m) = b.f64("TextMode") {
                o.info_full = m >= 2.0;
            }
            if let Some(e) = live.planets.0.as_mut() {
                bo("EnableSelfEmission", &mut e.enabled);
                f("SelfEmissionBright", &mut e.bright);
            }
            if let (Some(w), Some(show)) = (live.planets.1.as_mut(), b.bool("ShowWater")) {
                w.show = show;
                w.level = if show { 1.0 } else { 0.0 };
            }
            if let Some(s) = live.throw_surface.as_mut() {
                let value = b.str("ThrowSurfaceGrid").map(str::to_string).or_else(|| b.f64("ThrowSurfaceGrid").map(|v| v.to_string()));
                if let Some(v) = value.as_deref().and_then(crate::throw::SurfaceGridSetting::parse) {
                    **s = v;
                }
            }
            bo("Music", &mut saved_music);
            if let Some(s) = b.str("Skin") {
                live.skin.name = s.to_string();
            }
            saved_lang = b.str("Language").map(str::to_string);
            if let Some(v) = b.f64("SoundVolume").filter(|v| v.is_finite()) {
                live.sound.volume = (v / 100.0).clamp(0.0, 1.0) as f32;
            }
            load_weather_volumes(b, &mut live.sound);
            if let (Some(m), Some(s)) = (live.ship_mouse.as_mut(), load_ship_mouse(b)) {
                m.sensitivity = s;
            }
            if let (false, Some(l)) = (lang_forced, &saved_lang) {
                live.i18n.set_language(&data.vfs, l);
            }
            if let Some(m) = live.music.as_mut() {
                // The SE_NO_MUSIC override wins over the saved preference.
                if !no_music {
                    m.enabled = saved_music;
                }
                // SE's 0..100 (the port wrote 0..1 before).
                if let Some(v) = b.f64("MusicVolume") {
                    m.volume = (if v > 1.0 { v / 100.0 } else { v }).clamp(0.0, 1.0) as f32;
                }
            }
            info!("loaded settings from {}", settings_path().display());
        }
        if let Some(p) = doc.sub("PostEffects") {
            load_post(p, &mut live, &mut commands);
        }
        if let Some(e) = doc.sub("Export") {
            let s = &mut *live.post.3;
            if let Some(f) = e.str("ScreenshotFormat").map(str::to_ascii_lowercase).filter(|f| crate::screenshot::FORMATS.contains(&f.as_str())) {
                s.format = f;
            }
            if let Some(q) = e.f64("JpegQuality") {
                s.jpeg_quality = q.clamp(1.0, 100.0) as u8;
            }
            s.save_alpha = e.bool("SaveAlpha").unwrap_or(s.save_alpha);
            if let Some(f) = e.str("SkyboxFormat").map(str::to_ascii_lowercase).filter(|f| crate::capture::SKYBOX_FORMATS.contains(&f.as_str())) {
                live.capture.1.format = f;
            }
        }
        if let Some(p) = doc.sub("Projection") {
            live.capture.0.read(p);
        }
        if let Some(g) = doc.sub("Graphics") {
            load_graphics(g, &mut live.gfx, &mut live.lens, &mut live.bloom);
        }
    }
    if cfg.safe_gpu {
        // Keep the original file available when replacing an unusable preset.
        if let Some(text) = &text {
            let backup = user_file("settings.before-gpu-recovery.cfg");
            if !backup.exists() {
                let _ = write_atomic(&backup, text);
            }
        }
        warn!("GPU recovery: windowed at 1280x720, minimum graphics preset. Adjust graphics after startup.");
        live.gfx.pick_preset("Potato");
        // Drop any saved multi-face render targets on the recovery launch.
        live.capture.0.mode = 0;
    } else if changed {
        let mb = crate::memory::gpu_budget_mb();
        let preset = crate::graphics::optimal_preset(mb);
        info!("{} - loading the {preset} graphics preset ({mb} MB of video memory)", if doc.is_none() { "first run" } else { "hardware or version change detected" });
        live.gfx.pick_preset(preset);
    }
    let mut saved = Saved {
        last: Snapshot::capture(&live),
        timer: 0.0,
        keep_music: no_music.then_some(saved_music),
        keep_lang: lang_forced.then(|| saved_lang.clone().unwrap_or_else(|| se_core::locale::DEFAULT_LANG.to_string())),
    };
    saved.last = saved.capture(&live);
    if rewrite {
        // A first run or a hardware / version change writes the file at once (SE's "Creating user
        // config file", "Performing full update of the config file").
        saved.last.gpu.push('\0');
        saved.timer = 2.0;
    }
    commands.insert_resource(saved);
}

/// SE's `PostEffects`: photo mode, exposure, tone shader and the final colour correction.
fn load_post(p: &se_core::sc::Block, live: &mut Live, commands: &mut Commands) {
    if let Some(m) = p.f64("PhotoMode") {
        *live.post.0 = PhotoMode::new(m.max(0.0) as u8);
    }
    if let Some(v) = p.f64("ExposureComp") {
        live.post.1.set(-v as f32);
    }
    if let Some(t) = p.str("ToneMappingShader").and_then(crate::color_correction::tone_index) {
        live.post.2.tone = t;
    }
    live.post.2.dithering = p.bool("Dithering").unwrap_or(live.post.2.dithering);
    live.post.2.sharpness = p.f64("Sharpness").map_or(live.post.2.sharpness, |v| (v as f32).clamp(0.0, 1.0));
    let d = ColorCorrection::default().values();
    let v = |k: &str, i: usize| p.f64(k).map_or(d[i], |x| x as f32);
    commands.insert_resource(PendingColor([v("Brightness", 0), v("Contrast", 1), v("Saturation", 2), v("Gamma", 3)]));
}

/// What holds settings that are not the user's: a script that will give the user's back, and a
/// high-resolution screenshot's own LandLOD.
#[derive(SystemParam)]
struct Holders<'w> {
    runner: Option<Res<'w, crate::scripting::ScriptRunner>>,
    hires: Option<Res<'w, crate::screenshot::HiresState>>,
}

fn save_when_changed(time: Res<Time>, saved: Option<ResMut<Saved>>, live: Live, holders: Holders) {
    let Some(mut saved) = saved else { return };
    saved.timer += time.delta_secs();
    if saved.timer < 2.0 {
        return;
    }
    saved.timer = 0.0;
    save_now(&mut saved, &live, &holders);
}

/// The last write on exit, after a running script gave the user's settings back
/// (`scripting::stop_on_exit`), so changes from the last two seconds are kept too.
fn save_on_exit(mut exits: MessageReader<AppExit>, saved: Option<ResMut<Saved>>, live: Live, holders: Holders) {
    if exits.read().count() == 0 {
        return;
    }
    if let Some(mut saved) = saved {
        save_now(&mut saved, &live, &holders);
    }
}

fn save_now(saved: &mut Saved, live: &Live, holders: &Holders) {
    // A script's values (a tutorial's DefaultSettings) are never saved over the user's.
    if holders.runner.as_ref().is_some_and(|r| r.holds_user_settings()) {
        return;
    }
    let mut now = saved.capture(live);
    if let Some(lod) = holders.hires.as_ref().and_then(|h| h.user_land_lod()) {
        now.gfx.land_lod = lod;
    }
    if now != saved.last {
        let path = settings_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match write_atomic(&path, &now.to_cfg()) {
            Ok(()) => {
                debug!("saved settings to {}", path.display());
                crate::log_file::finish_recovery();
            }
            Err(e) => warn!("cannot save settings to {}: {e}", path.display()),
        }
        saved.last = now;
    }
}

/// Writes `text` to `<path>.tmp`, then renames it over `path`, so a crash mid-write never leaves a
/// truncated file.
pub fn write_atomic(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// Set by "Reset settings": the port starts again once this one has saved its session and is exiting.
#[derive(Resource)]
struct RestartOnExit;

/// "Reset settings": the user file goes, and the port restarts on main-def.cfg's values (SE restarts too).
fn reset_settings(mut commands: Commands, mut req: ResMut<ResetRequest>, mut exit: MessageWriter<AppExit>) {
    if !req.0 {
        return;
    }
    req.0 = false;
    commands.remove_resource::<Saved>();
    let path = settings_path();
    if let Err(e) = std::fs::remove_file(&path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        warn!("cannot remove {}: {e}", path.display());
    }
    commands.insert_resource(RestartOnExit);
    exit.write(AppExit::Success);
}

/// The new process starts after the session was written (`session.rs`, also in `Last`).
fn restart_after_reset(restart: Option<Res<RestartOnExit>>) {
    if restart.is_none() {
        return;
    }
    match std::env::current_exe().and_then(|exe| std::process::Command::new(exe).args(std::env::args_os().skip(1)).spawn()) {
        Ok(_) => info!("settings reset; restarting"),
        Err(e) => warn!("settings reset; cannot restart: {e}"),
    }
}

/// The `Graphics` block: a preset name, then its values (a "Custom" preset keeps the individual ones).
fn load_graphics(g: &se_core::sc::Block, gfx: &mut GraphicsSettings, lens: &mut LensFlareSettings, bloom: &mut BloomSettings) {
    if let Some(p) = g.str("Preset") {
        gfx.apply_preset(p);
        gfx.preset = p.to_string();
    }
    // The saved values over the preset's: the block holds the whole preset (SE's main-user.cfg does too).
    let mut text = String::from("Graphics\n{\n");
    for item in &g.items {
        if let Some(v) = item.args.first() {
            let v = match v {
                se_core::sc::Value::Str(s) => format!("\"{s}\""),
                se_core::sc::Value::Num(x) => x.to_string(),
                se_core::sc::Value::Ident(s) => s.clone(),
                se_core::sc::Value::Tuple(_) => continue,
            };
            text.push_str(&format!("{} {v}\n", item.key));
        }
    }
    text.push_str("}\n");
    let mut q = Quality::from_cfg(&text, &gfx.quality);
    if crate::memory::gpu_budget_mb() > 4096 {
        q.native_for_stock_preset(&gfx.preset);
    }
    // Only preset keys: the window, lens flare and bloom keys of the block are not part of it.
    let preset_keys: Vec<String> = gfx.presets.first().map(|(_, p)| p.keys.iter().map(|(k, _)| k.clone()).collect()).unwrap_or_default();
    if !preset_keys.is_empty() {
        q.keys.retain(|(k, _)| preset_keys.contains(k));
    }
    // A Custom block saved before the Vegetation and Cities keys keeps what the port drew then (Ultra's
    // distances); a named preset gives its own.
    if gfx.preset.eq_ignore_ascii_case("Custom") {
        if g.f64("Vegetation").is_none() {
            q.vegetation = 3;
        }
        if g.f64("Cities").is_none() {
            q.cities = 3;
        }
    }
    gfx.quality = q;
    gfx.loaded = true;
    let f = |k: &str, v: &mut f32| {
        if let Some(x) = g.f64(k) {
            *v = x as f32;
        }
    };
    let bo = |k: &str, v: &mut bool| {
        if let Some(x) = g.bool(k) {
            *v = x;
        }
    };
    let st = |k: &str, v: &mut String| {
        if let Some(x) = g.str(k) {
            *v = x.to_string();
        }
    };
    bo("EnableLensFlares", &mut lens.flares);
    bo("EnableLensGhosts", &mut lens.ghosts);
    bo("EnablePseudoFlares", &mut lens.pseudo);
    f("LensFlareScale", &mut lens.scale);
    f("LensFlareBright", &mut lens.bright);
    f("PseudoFlareBright", &mut lens.pseudo_bright);
    st("LensFlarePreset", &mut lens.flare_preset);
    st("LensGhostPreset", &mut lens.ghost_preset);
    st("PseudoFlarePreset", &mut lens.pseudo_preset);
    // SE_NO_BLOOM wins over the saved setting.
    if std::env::var_os("SE_NO_BLOOM").is_none() {
        bo("EnableBloom", &mut bloom.enabled);
    }
    f("BloomBright", &mut bloom.bright);
    f("BloomThreshold", &mut bloom.threshold);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weather_controls_round_trip_and_old_settings_keep_defaults() {
        let read = |lines: &str| {
            let mut sound = crate::sound::SoundSettings::default();
            let doc = se_core::sc::parse(&format!("Settings\n{{\n{lines}}}\n"));
            load_weather_volumes(doc.sub("Settings").unwrap(), &mut sound);
            (sound.weather, sound.thunder)
        };
        assert_eq!(read("\tSoundVolume 30\n"), (0.8, 0.8));
        assert_eq!(read(&weather_cfg(0.0, 0.62)), (0.0, 0.62));
        assert_eq!(read("\tWeatherVolume 130\n\tThunderVolume -1\n"), (1.0, 0.0));
    }

    #[test]
    fn graphics_block_round_trips_the_whole_preset() {
        let preset = Quality::from_cfg("Memory\n{\n\tVideoMemorySize 4096\n}\nTextureRendering\n{\n\tSolidResolution 0.85\n\tEnableGalaxyFBO true\n}\n", &Quality::default());
        let mut gfx = GraphicsSettings { presets: vec![("High".into(), preset.clone())], ..default() };
        gfx.apply_preset("High");
        gfx.quality.msaa = 4;
        gfx.quality.keys[1].1 = "0.5".into();
        let block = format!("Graphics\n{{\n\tPreset \"Custom\"\n\tGPU \"x\"\n{}\tEnableBloom false\n}}\n", gfx.quality.cfg_lines());
        let doc = se_core::sc::parse(&block);
        let mut back = GraphicsSettings { presets: gfx.presets.clone(), ..default() };
        let (mut lens, mut bloom) = (LensFlareSettings::default(), BloomSettings::default());
        load_graphics(doc.sub("Graphics").unwrap(), &mut back, &mut lens, &mut bloom);
        assert_eq!(back.preset, "Custom");
        assert_eq!(back.quality, gfx.quality);
    }

    /// U3: the Sidewinder's mouse sensitivity is written and read back exactly; a file without it, or with a value that isn't
    /// finite and over 0, keeps the default; a value past the slider's range is clamped to it.
    #[test]
    fn ship_mouse_sensitivity_round_trips() {
        let read = |text: &str| load_ship_mouse(se_core::sc::parse(text).sub("Settings").unwrap());
        let line = ship_mouse_cfg(DEFAULT_MOUSE_SENSITIVITY);
        assert_eq!(line, "\tSidewinderMouseSensitivity 0.2725\n");
        assert_eq!(read(&format!("Settings\n{{\n{line}}}\n")), Some(0.2725));
        assert_eq!(read("Settings\n{\n\tSoundVolume 30\n}\n"), None, "no key: the default stays");
        for bad in ["0", "-1", "nan"] {
            assert_eq!(read(&format!("Settings\n{{\n\tSidewinderMouseSensitivity {bad}\n}}\n")), None, "{bad}");
        }
        assert_eq!(read("Settings\n{\n\tSidewinderMouseSensitivity 5.0\n}\n"), Some(2.0));
    }

    #[test]
    fn first_run_copies_version_1_folder_once() {
        let root = std::env::temp_dir().join(format!("se-rs-user-dir-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (v1, v2) = (root.join("SpaceEngine-rs"), root.join("SpaceEngine-rs-v2"));
        // No version 1 folder: nothing to copy, nothing created.
        assert!(!copy_v1_folder(&v1, &v2).unwrap());
        assert!(!v2.exists());
        std::fs::create_dir_all(v1.join("cache")).unwrap();
        std::fs::write(v1.join("settings.cfg"), "Settings\n{\n}\n").unwrap();
        std::fs::write(v1.join("cache").join("a.atm"), [1u8, 2, 3]).unwrap();
        assert!(copy_v1_folder(&v1, &v2).unwrap());
        assert_eq!(std::fs::read_to_string(v2.join("settings.cfg")).unwrap(), "Settings\n{\n}\n");
        assert_eq!(std::fs::read(v2.join("cache").join("a.atm")).unwrap(), [1u8, 2, 3]);
        assert!(!root.join("SpaceEngine-rs-v2.partial").exists());
        // Version 2's own changes are never overwritten, and version 1's files are untouched.
        std::fs::write(v2.join("settings.cfg"), "v2").unwrap();
        std::fs::write(v1.join("settings.cfg"), "v1 changed").unwrap();
        assert!(!copy_v1_folder(&v1, &v2).unwrap());
        assert_eq!(std::fs::read_to_string(v2.join("settings.cfg")).unwrap(), "v2");
        assert_eq!(std::fs::read_to_string(v1.join("settings.cfg")).unwrap(), "v1 changed");
        let _ = std::fs::remove_dir_all(&root);
    }
}
