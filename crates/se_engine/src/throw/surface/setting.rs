//! Whether the grid runs and at what size: `settings.cfg`'s `ThrowSurfaceGrid`, the environment, the adapter, US's size
//! rule (`tune::surface_resolution`); decided on the first frame, and only then are the kernels' shaders made.

use std::collections::HashMap;

use bevy::prelude::*;
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderAdapter, RenderAdapterInfo, RenderDevice};
use bevy::shader::Shader;
use se_core::usim::surface::ATLAS_RESOLUTIONS;

use super::draw_gpu::DrawAssets;
use super::{Grid, KernelShaders, KernelState, KernelStatus, SurfaceGpu, atlas, kernels};
use crate::throw::assets::{USIM_TEXTURES, load_usim_texture};
use crate::throw::tune;

/// `settings.cfg`'s `ThrowSurfaceGrid`: `auto` (the size rule in `tune.rs`), `off`, or one of US's atlas heights.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SurfaceGridSetting {
    #[default]
    Auto,
    Off,
    Size(u32),
}

impl SurfaceGridSetting {
    /// The setting a `settings.cfg` value names (`None` for one it does not).
    pub fn parse(value: &str) -> Option<SurfaceGridSetting> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(SurfaceGridSetting::Auto),
            "off" => Some(SurfaceGridSetting::Off),
            v => v.parse::<u32>().ok().filter(|r| ATLAS_RESOLUTIONS.contains(&(*r as i32))).map(SurfaceGridSetting::Size),
        }
    }

    /// The value `settings.cfg` stores.
    pub fn cfg_value(self) -> String {
        match self {
            SurfaceGridSetting::Auto => "auto".to_string(),
            SurfaceGridSetting::Off => "off".to_string(),
            SurfaceGridSetting::Size(r) => r.to_string(),
        }
    }
}

/// Why the grid is off: in a player's words (what the panel's "Surface map ..." line and the log say) and the
/// technical reason (the log's alone).
#[derive(Debug, PartialEq)]
struct Off {
    player: &'static str,
    technical: &'static str,
}

/// The ground stays as it is: the player's words end with what that means for them.
const NO_CHANGE: &str = "so the ground will not change";

/// Whether the grid runs, and why not: `Ok(first set's height)` or `Err(why)` (B5's order: the switch, then the
/// adapter). `SE_THROW_SURFACE=0` is off; `SE_THROW_SURFACE_RES` (one of US's heights) wins over the setting; `auto` is
/// `tune::surface_resolution` (US's rule on the video memory, MB); never wider than the device's largest texture.
fn choose(off: Option<&str>, res: Option<&str>, setting: SurfaceGridSetting, memory: Option<u64>, discrete: bool, read_write: bool, max_texture: u32) -> Result<u32, Off> {
    if off.is_some_and(|v| v.trim() == "0") {
        return Err(Off { player: "off: it was switched off when the game started", technical: "SE_THROW_SURFACE=0" });
    }
    let forced = res.and_then(|v| SurfaceGridSetting::parse(v)).and_then(|s| match s {
        SurfaceGridSetting::Size(r) => Some(r),
        _ => None,
    });
    let mut size = match (forced, setting) {
        (Some(r), _) => r,
        (None, SurfaceGridSetting::Off) => return Err(Off { player: "off: it is switched off in the settings", technical: "settings.cfg: ThrowSurfaceGrid \"off\"" }),
        (None, SurfaceGridSetting::Size(r)) => r,
        (None, SurfaceGridSetting::Auto) => tune::surface_resolution(memory, discrete),
    };
    if !read_write {
        return Err(Off { player: "off: this graphics card cannot run it", technical: "the adapter cannot read and write float textures in place" });
    }
    while size > atlas::SMALLEST && size * 2 > max_texture {
        size /= 2;
    }
    Ok(size)
}

/// The first frame (the settings are read at `PostStartup`): the switch, then the adapter; only with both the kernels'
/// shaders are made (their pipelines are then queued by the render world).
pub(super) fn decide_grid(
    mut gpu: ResMut<SurfaceGpu>,
    setting: Res<SurfaceGridSetting>,
    adapter: Option<Res<RenderAdapter>>,
    info: Option<Res<RenderAdapterInfo>>,
    device: Option<Res<RenderDevice>>,
    mut shaders: ResMut<Assets<Shader>>,
    mut out: ResMut<KernelShaders>,
    (mut draw, mut images): (ResMut<DrawAssets>, ResMut<Assets<Image>>),
) {
    let read_write = |f| adapter.as_ref().is_some_and(|a| a.get_texture_format_features(f).flags.contains(TextureFormatFeatureFlags::STORAGE_READ_WRITE));
    let rw = read_write(TextureFormat::Rgba32Float) && read_write(TextureFormat::R32Float);
    let discrete = info.as_ref().is_some_and(|i| format!("{:?}", i.device_type).contains("Discrete"));
    let max_texture = device.as_ref().map_or(0, |d| d.limits().max_texture_dimension_2d);
    let env = |k| std::env::var(k).ok();
    // (Read only when the rule needs it: it asks Windows' registry once, at start.)
    let memory = (*setting == SurfaceGridSetting::Auto && env("SE_THROW_SURFACE").as_deref() != Some("0")).then(crate::graphics::video_memory_mb).flatten();
    gpu.grid = match choose(env("SE_THROW_SURFACE").as_deref(), env("SE_THROW_SURFACE_RES").as_deref(), *setting, memory, discrete, rw, max_texture) {
        Ok(res) => Grid::On(res),
        Err(off) => {
            info!("throw: surface: the surface grid is off ({}): no kernel or surface texture is made", off.technical);
            Grid::Off(format!("{}, {NO_CHANGE}", off.player))
        }
    };
    match &gpu.grid {
        Grid::On(res) => {
            info!(
                "throw: surface: the grid is on: a {} GPU with {}, the first set {}×{res}, the others {}×{}",
                if discrete { "discrete" } else { "non-discrete" },
                memory.map_or("unknown video memory".to_string(), |mb| format!("{mb} MB of video memory")),
                res * 2,
                atlas::set_resolution(1, *res) * 2,
                atlas::set_resolution(1, *res)
            );
            load_shaders(&mut shaders, &mut out, &gpu.status);
            load_draw(&mut shaders, &mut images, &mut draw);
        }
        Grid::Off(_) | Grid::Undecided => {}
    }
}

/// The kernels' shaders from the asset files (each file composed with its imports once).
fn load_shaders(shaders: &mut Assets<Shader>, out: &mut KernelShaders, status: &KernelStatus) {
    let mut by_file: HashMap<&str, Handle<Shader>> = HashMap::new();
    for (kernel, def) in kernels::all_defs() {
        let handle = match by_file.get(def.file) {
            Some(h) => h.clone(),
            None => match kernels::compose(&kernels::read_asset, def.file) {
                Ok(source) => {
                    let h = shaders.add(Shader::from_wgsl(source, format!("{}/{}", kernels::SHADER_DIR, def.file)));
                    by_file.insert(def.file, h.clone());
                    h
                }
                Err(e) => {
                    error!("throw: surface: {e}");
                    status.set(KernelState::Failed(e));
                    out.0.clear();
                    return;
                }
            },
        };
        out.0.push((kernel, handle));
    }
}

/// The draw maps' pass (`draw_gpu.rs`): its shader, composed with US's glow (`usim/blackbody.wesl`), and the two US
/// textures it reads. A file that cannot be had leaves the pass unmade (one error line): the physics runs, the ground
/// shows nothing of it.
fn load_draw(shaders: &mut Assets<Shader>, images: &mut Assets<Image>, draw: &mut DrawAssets) {
    let read = |file: &str| kernels::read_asset(if file == "blackbody.wesl" { "../blackbody.wesl" } else { file });
    let texture = |name: &str| USIM_TEXTURES.iter().find(|t| t.name == name).ok_or_else(|| format!("{name} is not in the list")).and_then(load_usim_texture);
    let made = kernels::compose(&read, "draw_maps.wesl").and_then(|source| Ok((source, texture("LDR_Blackbody_Temperature_Ramp")?, texture("molten_01")?)));
    match made {
        Ok((source, ramp, molten)) => {
            draw.shader = Some(shaders.add(Shader::from_wgsl(source, format!("{}/draw_maps.wesl", kernels::SHADER_DIR))));
            draw.ramp = images.add(ramp);
            draw.molten = images.add(molten);
        }
        Err(e) => error!("throw: surface: the draw maps cannot be made: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_comes_before_the_adapter() {
        use SurfaceGridSetting::{Auto, Off, Size};
        // `auto`: US's rule on the video memory; unknown, 8 GB on a discrete adapter, US's smallest on any other.
        assert_eq!(choose(None, None, Auto, Some(16303), true, true, 16384), Ok(2048));
        assert_eq!(choose(None, None, Auto, Some(4096), true, true, 16384), Ok(1024));
        assert_eq!(choose(None, None, Auto, None, true, true, 16384), Ok(2048));
        assert_eq!(choose(None, None, Auto, None, false, true, 16384), Ok(256));
        assert_eq!(choose(None, None, Size(512), Some(16303), true, true, 16384), Ok(512));
        // The environment wins: off, or a size US can have.
        assert!(choose(Some("0"), Some("512"), Auto, None, true, true, 16384).unwrap_err().technical.contains("SE_THROW_SURFACE=0"));
        assert_eq!(choose(Some("1"), Some("512"), Off, None, true, true, 16384), Ok(512));
        assert_eq!(choose(None, Some("700"), Auto, None, true, true, 16384), Ok(2048));
        assert!(choose(None, None, Off, None, true, false, 16384).unwrap_err().technical.contains("ThrowSurfaceGrid"));
        // An adapter that cannot read and write float storage in place: off, with why.
        let card = choose(None, None, Auto, None, true, false, 16384).unwrap_err();
        assert!(card.technical.contains("cannot read and write float textures"));
        // The player's words (the panel's line) carry none of the technical ones.
        for off in [card, choose(Some("0"), None, Auto, None, true, true, 16384).unwrap_err(), choose(None, None, Off, None, true, true, 16384).unwrap_err()] {
            assert!(off.player.starts_with("off: ") && !["float", "SE_", "settings.cfg", "ThrowSurfaceGrid"].iter().any(|w| off.player.contains(w)), "{off:?}");
        }
        // Never wider than the GPU's largest texture.
        assert_eq!(choose(None, None, Auto, None, true, true, 2048), Ok(1024));
    }

    #[test]
    fn the_setting_reads_back_what_it_writes() {
        for s in [SurfaceGridSetting::Auto, SurfaceGridSetting::Off, SurfaceGridSetting::Size(256), SurfaceGridSetting::Size(2048)] {
            assert_eq!(SurfaceGridSetting::parse(&s.cfg_value()), Some(s));
        }
        assert_eq!(SurfaceGridSetting::parse(" OFF "), Some(SurfaceGridSetting::Off));
        assert_eq!(SurfaceGridSetting::parse("300"), None);
        assert_eq!(SurfaceGridSetting::parse("4096"), None);
    }
}
