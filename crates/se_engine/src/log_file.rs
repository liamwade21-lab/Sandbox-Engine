//! SE's log file (main-def.cfg `Log`). SE rewrites `system/se.log` on every start: a version line,
//! then one line per message, `[MT] ` from the main thread or `[NN] ` from worker NN
//! (LogThreadStamp), after an optional time stamp (LogTimeStamp), with `ERROR: ` / `WARNING: ` in
//! front of problems. The port never writes into the install, so its log is `se.log` in its user
//! folder (`%APPDATA%/SpaceEngine-rs-v2`), next to its settings.

use std::fmt::Write as _;
use std::io::Write as _;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use bevy::log::BoxedLayer;
use bevy::log::tracing::{Event, Level, Subscriber, field};
use bevy::log::tracing_subscriber::Layer;
use bevy::log::tracing_subscriber::layer::Context;
use bevy::prelude::*;

const RECOVERY_FILE: &str = "gpu-recovery.flag";
static RECOVERING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static REPORTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static MAIN_FAILURE: Mutex<Option<String>> = Mutex::new(None);

fn graphics_oom(text: &str) -> bool {
    let s = text.to_ascii_lowercase();
    s.contains("out_of_device_memory") || s.contains("out of device memory")
        || s.contains("out of video memory") || s.contains("out of graphics memory")
        || s.contains("out of vram")
        || (["wgpu", "vulkan", "gpu allocator", "gpu-alloc", "device::create_", "queue::submit"].iter().any(|k| s.contains(k))
            && (s.contains("out of memory") || s.contains("outofmemory") || s.contains("out_of_memory") || s.contains("not enough memory left")))
}

/// Some drivers stop the process without unwinding. Check the end of the
/// previous player log before Bevy replaces it. Ignore warnings and errors
/// followed by a clean shutdown.
fn last_gpu_failure(log: &str) -> Option<&str> {
    log.lines().rev().take(40)
        .take_while(|line| !line.contains("saved the session to "))
        .find(|line| line.contains("ERROR:") && graphics_oom(line))
}

fn recover_previous_log() -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(crate::settings::user_file("se.log")) else { return false };
    let Ok(meta) = f.metadata() else { return false };
    if f.seek(SeekFrom::Start(meta.len().saturating_sub(32768))).is_err() {
        return false;
    }
    let mut tail = Vec::new();
    if f.take(32768).read_to_end(&mut tail).is_err() {
        return false;
    }
    let tail = String::from_utf8_lossy(&tail);
    let Some(detail) = last_gpu_failure(&tail) else { return false };
    let _ = std::fs::write(crate::settings::user_file("se-crash.log"), format!("Previous launch\n{detail}\n"));
    true
}

/// A double click launch has no visible console. Keep the actual error apart
/// from the regular log. A failed GPU allocation requests a safe next launch.
pub fn prepare_recovery(cfg: &mut crate::config::EngineConfig) {
    if crate::settings::scripted(cfg) {
        return;
    }
    cfg.safe_gpu |= crate::settings::user_file(RECOVERY_FILE).is_file() || recover_previous_log();
    RECOVERING.store(cfg.safe_gpu, Ordering::Relaxed);
    let already_safe = cfg.safe_gpu;
    let main_thread = std::thread::current().id();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        let detail = p.to_string();
        let oom = graphics_oom(&detail);
        if oom || detail.contains("wgpu error:") || detail.contains("Unable to find a GPU")
            || detail.contains("Failed to find a suitable GPU adapter")
        {
            report_failure(&detail, true, oom, already_safe);
        } else if std::thread::current().id() == main_thread && let Ok(mut last) = MAIN_FAILURE.lock() {
            // Decoders can catch their own panic. Only show this to the player
            // if it actually makes it all the way out of the game.
            *last = Some(detail);
        }
        previous(p);
    }));
}

pub fn report_unhandled() {
    let last = MAIN_FAILURE.lock().ok().and_then(|mut e| e.take());
    if let Some(detail) = last {
        report_failure(&detail, false, false, RECOVERING.load(Ordering::Relaxed));
    }
}

fn report_failure(detail: &str, graphics: bool, oom: bool, already_safe: bool) {
    if REPORTED.swap(true, Ordering::Relaxed) {
        return;
    }
    let report = crate::settings::user_file("se-crash.log");
    if let Some(dir) = report.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let budget = crate::memory::GPU_BUDGET.get().copied();
    let saved = std::fs::write(&report, format!("Sandbox Engine {}\nGraphics budget (MiB) {budget:?}\nRecovery {already_safe}\n{detail}\n", env!("CARGO_PKG_VERSION"))).is_ok();
    if oom {
        RECOVERING.store(false, Ordering::Relaxed);
    }
    let retry = oom && std::fs::write(crate::settings::user_file(RECOVERY_FILE), "GPU allocation failed. Start with reduced settings.\n").is_ok();
    let message = if retry && !already_safe {
        "The game ran out of graphics memory. Start it again to use lower settings in a smaller window."
    } else if oom {
        "The game ran out of graphics memory. Close other graphics applications and try launching with --safe-gpu."
    } else if graphics {
        "The graphics system failed. Check that a Vulkan graphics driver is installed for the selected GPU."
    } else {
        "Sandbox Engine stopped unexpectedly. Please include the crash details when reporting this problem."
    };
    let message = if saved {
        format!("{message}\n\nDetails in {}", report.display())
    } else {
        format!("{message}\n\n{detail}")
    };
    #[cfg(windows)]
    crate::ownership::show_graphics_error(&message);
    #[cfg(not(windows))]
    eprintln!("{message}");
}

/// Clear only the marker for this recovery run, after saving the usable settings.
pub fn finish_recovery() {
    if RECOVERING.swap(false, Ordering::Relaxed) {
        let _ = std::fs::remove_file(crate::settings::user_file(RECOVERY_FILE));
    }
}

/// SE's `Log` settings (main-def.cfg).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogSettings {
    /// `LogTimeStamp`: a time stamp before each line.
    pub time_stamp: bool,
    /// `LogThreadStamp`: the thread before each line.
    pub thread_stamp: bool,
    /// `CatalogLogLevel` 0-4: 0 logs nothing from the catalog loader, 1 and 3 its errors and
    /// warnings, 2 and 4 everything (1 and 2 capped by each catalog's own `LogLevel`).
    pub catalog_level: u8,
    /// `CsvLogLevel` 0-2: the same for the `.csv` catalogs.
    pub csv_level: u8,
}

impl Default for LogSettings {
    /// main-def.cfg's values.
    fn default() -> Self {
        Self { time_stamp: false, thread_stamp: true, catalog_level: 2, csv_level: 1 }
    }
}

impl LogSettings {
    /// Reads the `Log` block of SE's main-def.cfg text; missing keys keep SE's defaults.
    pub fn from_main_def(text: &str) -> Self {
        let doc = se_core::sc::parse(text);
        let d = Self::default();
        let level = |k: &str, def: u8, max: f64| doc.find_deep(k).and_then(|i| i.f64()).map_or(def, |v| v.clamp(0.0, max) as u8);
        Self {
            time_stamp: doc.find_deep("LogTimeStamp").and_then(|i| i.bool()).unwrap_or(d.time_stamp),
            thread_stamp: doc.find_deep("LogThreadStamp").and_then(|i| i.bool()).unwrap_or(d.thread_stamp),
            catalog_level: level("CatalogLogLevel", d.catalog_level, 4.0),
            csv_level: level("CsvLogLevel", d.csv_level, 2.0),
        }
    }

    pub fn load(cfg: &crate::config::EngineConfig) -> Self {
        std::fs::read_to_string(cfg.se_path.join("config/main-def.cfg")).map_or_else(|_| Self::default(), |t| Self::from_main_def(&t))
    }

    /// Whether a catalog loader message about `source` is logged: CSV files by `CsvLogLevel`,
    /// the others by `CatalogLogLevel` (the port's loader only reports problems, which every
    /// level above 0 logs).
    pub fn logs_catalog(&self, source: &str) -> bool {
        if source.to_ascii_lowercase().ends_with(".csv") { self.csv_level > 0 } else { self.catalog_level > 0 }
    }
}

/// The `[MT]` / `[NN]` stamp of the calling thread: SE numbers its workers; the port numbers its
/// threads in the order they first log.
fn thread_stamp() -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    thread_local!(static ID: u32 = NEXT.fetch_add(1, Ordering::Relaxed));
    let main = std::thread::current().name() == Some("main");
    if main { "[MT] ".to_string() } else { ID.with(|id| format!("[{:02}] ", id % 100)) }
}

/// One log line as SE writes it.
fn format_line(s: &LogSettings, time: Option<&str>, thread: &str, level: Level, message: &str) -> String {
    let mut line = String::new();
    if let (true, Some(t)) = (s.time_stamp, time) {
        let _ = write!(line, "{t} ");
    }
    if s.thread_stamp {
        line.push_str(thread);
    }
    match level {
        Level::ERROR => line.push_str("ERROR: "),
        Level::WARN => line.push_str("WARNING: "),
        _ => {}
    }
    line.push_str(message);
    line
}

#[derive(Default)]
struct Message(String);

impl field::Visit for Message {
    fn record_debug(&mut self, f: &field::Field, value: &dyn std::fmt::Debug) {
        if f.name() == "message" {
            let _ = write!(self.0, "{value:?}");
        } else if !f.name().starts_with("log.") {
            // (`log.target` and the like come from crates logging through `log`.)
            let _ = write!(self.0, " {}={value:?}", f.name());
        }
    }
}

struct FileLayer {
    file: Mutex<std::fs::File>,
    settings: LogSettings,
    start: std::time::Instant,
}

impl<S: Subscriber> Layer<S> for FileLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let mut m = Message::default();
        event.record(&mut m);
        let time = format!("{:10.3}", self.start.elapsed().as_secs_f64());
        let line = format_line(&self.settings, Some(&time), &thread_stamp(), *event.metadata().level(), &m.0);
        if let Ok(mut f) = self.file.lock() {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// The log file layer for Bevy's `LogPlugin::custom_layer`: `se.log` in the port's user folder,
/// rewritten on every start; scripted test runs write `se-test.log` instead, so the user's own last
/// log stays for looking into what they saw. None when the file can't be created.
pub fn layer(app: &mut App) -> Option<BoxedLayer> {
    let cfg = app.world().get_resource::<crate::config::EngineConfig>();
    let settings = cfg.map(LogSettings::load).unwrap_or_default();
    let name = if cfg.is_some_and(crate::settings::scripted) { "se-test.log" } else { "se.log" };
    app.insert_resource(CatalogLog(settings));
    let path = crate::settings::user_file(name);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut file = std::fs::File::create(&path).ok()?;
    let _ = writeln!(file, "SpaceEngine {} (Rust/Bevy port)\n\nSTARTING", env!("CARGO_PKG_VERSION"));
    Some(Box::new(FileLayer { file: Mutex::new(file), settings, start: std::time::Instant::now() }))
}

/// SE's catalog log levels, for the catalog loader's messages (data.rs).
#[derive(Resource, Debug, Clone, Copy)]
pub struct CatalogLog(pub LogSettings);

#[cfg(test)]
mod tests {
    #[test]
    fn only_gpu_exhaustion_requests_graphics_recovery() {
        assert!(super::graphics_oom("wgpu error: Out of Memory"));
        assert!(super::graphics_oom("VK_ERROR_OUT_OF_DEVICE_MEMORY"));
        assert!(super::graphics_oom("Vulkan failed: OutOfMemory"));
        assert!(super::graphics_oom("Error in Device::create_texture: Not enough memory left."));
        assert!(super::graphics_oom("wgpu::Queue::submit: Not enough memory left."));
        assert!(!super::graphics_oom("Not enough memory left to load a sound."));
        assert!(!super::graphics_oom("wgpu error: Validation Error"));
        assert!(!super::graphics_oom("out of memory reading a compressed archive"));
    }

    use super::*;

    #[test]
    fn old_logs_only_request_recovery_for_unresolved_gpu_errors() {
        let oom = "[12] ERROR: Vulkan failed with VK_ERROR_OUT_OF_DEVICE_MEMORY";
        assert_eq!(last_gpu_failure(oom), Some(oom));
        assert!(last_gpu_failure(&oom.replace("ERROR:", "WARNING:")).is_none());
        assert!(last_gpu_failure(&format!("{oom}\n[MT] saved the session to save.cfg")).is_none());
        assert!(last_gpu_failure(&format!("{oom}\n{}", "loading\n".repeat(50))).is_none());
        assert!(last_gpu_failure("ERROR: an audio file could not load").is_none());
    }

    #[test]
    fn reads_main_def_and_formats_like_se() {
        let s = LogSettings::from_main_def(
            "Log\n{\n\tLogTimeStamp true\n\tLogThreadStamp false\n\tCatalogLogLevel 0\n\tCsvLogLevel 2\n}\n",
        );
        assert_eq!(s, LogSettings { time_stamp: true, thread_stamp: false, catalog_level: 0, csv_level: 2 });
        assert_eq!(LogSettings::from_main_def(""), LogSettings::default());
        assert!(!s.logs_catalog("catalogs/stars/Stars.sc") && s.logs_catalog("catalogs/stars/HIPPARCOS.csv"));
        let d = LogSettings::default();
        assert_eq!(format_line(&d, Some("1.0"), "[MT] ", Level::INFO, "Loading galaxies catalogs"), "[MT] Loading galaxies catalogs");
        assert_eq!(format_line(&d, None, "[04] ", Level::ERROR, "bad"), "[04] ERROR: bad");
        assert_eq!(format_line(&s, Some("1.0"), "[MT] ", Level::WARN, "w"), "1.0 WARNING: w");
    }
}
