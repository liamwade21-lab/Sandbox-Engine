//! Command line / environment configuration.

use bevy::prelude::*;
use std::path::{Path, PathBuf};

const DEFAULT_SE_PATH: &str = "D:/SteamLibrary/steamapps/common/SpaceEngine";

#[derive(Resource, Debug, Clone)]
pub struct EngineConfig {
    /// Root of the SpaceEngine installation (contains `data/`).
    pub se_path: PathBuf,
    /// `SE_PATH` or `--se-path` named the install (it must still pass `ownership::check`).
    pub se_path_given: bool,
    /// Root of the user's Megaton Rainfall install (contains `Assets/`), whose trees, buildings
    /// and cars the vegetation and cities read (`mr_assets.rs`). `--mr-path` or `MR_PATH`.
    pub mr_path: PathBuf,
    pub width: u32,
    pub height: u32,
    /// Windowed recovery with small caches following an allocation failure, or by request.
    pub safe_gpu: bool,
    /// Object to start at (catalog name).
    pub start_at: String,
    /// `--start` was given: the saved session (`session.rs`) is not restored.
    pub start_given: bool,
    /// Save a screenshot to this path after `screenshot_frames` frames, then exit.
    pub screenshot: Option<PathBuf>,
    pub screenshot_frames: u32,
    /// Script of commands to run at startup (semicolon separated, see `camera::Command`).
    pub commands: Vec<String>,
    /// SpaceEngine `.se` script to run at startup (VFS path or file path).
    pub script: Option<String>,
    /// Let scripts continue on their own when they wait for the user (testing).
    pub script_auto: bool,
}

impl EngineConfig {
    pub fn from_args() -> Self {
        let mut cfg = EngineConfig {
            se_path: std::env::var_os("SE_PATH")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(DEFAULT_SE_PATH)),
            se_path_given: std::env::var_os("SE_PATH").is_some(),
            // The default (the user's own install) only for an exe inside the project folder: a
            // player's copy reads Megaton Rainfall only when told where (`--mr-path`, `MR_PATH`).
            mr_path: std::env::var_os("MR_PATH")
                .map(PathBuf::from)
                .or_else(|| source_assets().map(|_| PathBuf::from(se_core::mr::DEFAULT_MR_PATH)))
                .unwrap_or_default(),
            width: 1600,
            height: 900,
            safe_gpu: false,
            start_at: "Earth".into(),
            start_given: false,
            screenshot: None,
            screenshot_frames: 120,
            commands: Vec::new(),
            script: None,
            script_auto: false,
        };
        let mut args = std::env::args().skip(1);
        while let Some(a) = args.next() {
            match a.as_str() {
                "--se-path" => {
                    if let Some(p) = args.next() {
                        cfg.se_path = PathBuf::from(p);
                        cfg.se_path_given = true;
                    }
                }
                "--mr-path" => cfg.mr_path = args.next().map(PathBuf::from).unwrap_or(cfg.mr_path),
                "--safe-gpu" => cfg.safe_gpu = true,
                "--size" => {
                    if let Some((w, h)) = args.next().as_deref().and_then(|s| s.split_once('x')) {
                        cfg.width = w.parse().unwrap_or(cfg.width);
                        cfg.height = h.parse().unwrap_or(cfg.height);
                    }
                }
                "--start" => {
                    cfg.start_at = args.next().unwrap_or(cfg.start_at);
                    cfg.start_given = true;
                }
                "--screenshot" => cfg.screenshot = args.next().map(PathBuf::from),
                "--frames" => cfg.screenshot_frames = args.next().and_then(|s| s.parse().ok()).unwrap_or(120),
                "--run" => {
                    if let Some(s) = args.next() {
                        cfg.commands.extend(s.split(';').map(|c| c.trim().to_string()).filter(|c| !c.is_empty()));
                    }
                }
                "--script" => cfg.script = args.next(),
                "--script-auto" => cfg.script_auto = true,
                "--help" | "-h" => {
                    println!(
                        "spaceengine-rs [--se-path DIR] [--mr-path DIR] [--size WxH] [--safe-gpu] [--start NAME] \
                         [--run \"cmd; cmd\"] [--script PATH.se [--script-auto]] [--screenshot FILE.png --frames N]"
                    );
                    std::process::exit(0);
                }
                other => eprintln!("ignoring unknown argument {other}"),
            }
        }
        cfg
    }
}

/// Only use a checkout containing this executable. The build directory can move, and a
/// player launching from a different folder must never pick up the developer's files.
fn source_assets_in(exe_dir: &Path) -> Option<PathBuf> {
    let root = exe_dir.ancestors().find(|root| {
        root.join("Cargo.toml").is_file()
            && root.join("crates/se_engine/Cargo.toml").is_file()
            && root.join("crates/se_core/Cargo.toml").is_file()
    })?;
    let assets = root.join("crates/se_engine/assets");
    assets.join("shaders").is_dir().then_some(assets)
}

fn source_assets() -> Option<PathBuf> {
    static SOURCE: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    SOURCE.get_or_init(|| source_assets_in(std::env::current_exe().ok()?.parent()?)).clone()
}

fn choose_assets(beside: PathBuf, source: Option<PathBuf>) -> PathBuf {
    if beside.join("shaders").is_dir() { beside } else { source.unwrap_or(beside) }
}

/// A player's assets beside the executable take priority. Development builds can also
/// run directly from target, its test folders, or the project's benchmark folders.
pub fn asset_dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let beside = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("assets")))
            .unwrap_or_else(|| PathBuf::from("assets"));
        choose_assets(beside, source_assets())
    })
    .clone()
}

/// Whether the port's shaders were found (without them the universe draws black).
pub fn assets_found() -> bool {
    asset_dir().join("shaders").is_dir()
}

/// Every assets folder to look in for one file, in order: `asset_dir()`, then the source tree's
/// (an exe inside the project with only its shaders beside it).
pub fn asset_roots() -> Vec<PathBuf> {
    let mut roots = vec![asset_dir()];
    if let Some(tree) = source_assets()
        && !roots.contains(&tree)
    {
        roots.push(tree);
    }
    roots
}

/// One of the port's own files, `rel` inside an assets folder, from the first root that has it.
pub fn asset_file(rel: &std::path::Path) -> Option<PathBuf> {
    asset_roots().into_iter().map(|r| r.join(rel)).find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moved_checkout_and_standalone_download() {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let temp = std::env::temp_dir().join(format!("sandbox assets {} {nonce}", std::process::id()));
        std::fs::create_dir(&temp).unwrap();
        let project = temp.join("renamed checkout");
        let source = project.join("crates/se_engine/assets");
        let beside = temp.join("download/assets");
        std::fs::create_dir_all(source.join("shaders")).unwrap();
        std::fs::create_dir_all(project.join("crates/se_core")).unwrap();
        let release = project.join("target/release");
        // A matching directory name alone is not our workspace.
        assert_eq!(source_assets_in(&release), None);
        for manifest in ["Cargo.toml", "crates/se_core/Cargo.toml", "crates/se_engine/Cargo.toml"] {
            std::fs::write(project.join(manifest), "").unwrap();
        }
        for dir in ["target/release", "target/release/deps", ".optimize/scratch/bench"] {
            assert_eq!(source_assets_in(&project.join(dir)).as_ref(), Some(&source));
        }
        std::fs::rename(source.join("shaders"), source.join("missing")).unwrap();
        assert_eq!(source_assets_in(&release), None);
        std::fs::rename(source.join("missing"), source.join("shaders")).unwrap();
        assert_eq!(source_assets_in(&temp.join("download")), None);
        assert_eq!(choose_assets(beside.clone(), None), beside);
        assert_eq!(choose_assets(beside.clone(), Some(source.clone())), source);
        std::fs::create_dir_all(beside.join("shaders")).unwrap();
        assert_eq!(choose_assets(beside.clone(), Some(source)), beside);
        std::fs::remove_dir_all(temp).unwrap();
    }
}
