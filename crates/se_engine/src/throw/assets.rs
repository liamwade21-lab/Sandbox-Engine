//! Universe Sandbox's own files for Throw's look and sound (`assets/usim/`, spec D13): the lists of what is shipped and
//! the plain functions that load them at run time. No drawing, no sound playing here.
//!
//! The files are written only by the copy tool, `cargo test -p se_engine --release copy_universe_sandbox -- --ignored
//! --nocapture` (`copy.rs`), from the decompile's asset list (`docs/systems/asset-list.md`, "AL"; its rows are the
//! `al_row`s below) and its extractor. They are found through `config::asset_file` like every other file of the game
//! (beside the exe, then the source tree for an exe inside the project).
//!
//! Conventions every user of these files must keep (AL §2.2; the ported shaders keep US's conventions and the drawing
//! converts at the boundary, never the files):
//! - **Textures are not flipped**: rows are in Unity's order, the first row stored is v = 0, the bottom of the image
//!   (the files say `KTXorientation "ru"`). Sampled with US's own UVs they give US's result. Example: the blackbody
//!   ramps have 0 K in the first row and are sampled at `v = T / 31000`.
//! - **Alpha8 maps are R8** (the 16 height maps): US's shaders read the value from `.a`; the port reads it from `.r`.
//! - **RGB24 is widened to RGBA8** (the two blackbody ramps, `crab_nebula_lookup`) with alpha 255.
//! - **sRGB or linear** is each texture's KTX2 `vkFormat` (`*_SRGB` or `*_UNORM`, from Unity's colour space);
//!   [`load_ktx2_image`] refuses a flag that disagrees with it. The game renders in linear space, as US does.
//! - **The port sets each sampler itself**: KTX2 has none, and a loaded [`Image`] has Bevy's default. Where a US shader
//!   brings its own inline sampler the texture's settings do not apply (the planet shader reads the height and normal
//!   maps with linear repeat at level 0; the fragment shaders read the ramp with linear clamp: AL §2.2).
//! - **Meshes are in Unity's object space**: left-handed, +y up, UV v = 0 at the bottom, triangles wound clockwise seen
//!   from the front; not mirrored ([`UsmMesh`] says what a right-handed drawing must do).
//! - **Sounds** are PCM16 WAV at their own rate (two at 6,210 Hz, not resampled): play them through `pitched_audio.rs`,
//!   never with a speed given to rodio.
// Used by the drawing and sound tasks (P8b on); until then only the tests and the copy tool call these.
#![cfg_attr(not(test), allow(dead_code))]

use std::path::{Path, PathBuf};

use bevy::asset::RenderAssetUsages;
use bevy::audio::AudioSource;
use bevy::image::{CompressedImageFormats, ImageSampler, ImageType};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;

use crate::mods::SoundFacts;

/// The folder inside an assets folder.
pub const USIM_DIR: &str = "usim";

/// A shipped texture, with what AL gives for it.
#[derive(Clone, Copy, Debug)]
pub struct TextureFile {
    /// Its name in Universe Sandbox.
    pub name: &'static str,
    /// Inside `assets/usim/`.
    pub file: &'static str,
    /// AL §3's row ("Textures").
    pub al_row: u16,
    /// Sampled as sRGB (decoded to linear on sampling); the file's `vkFormat` says the same.
    pub srgb: bool,
    /// Width and height of level 0.
    pub size: (u32, u32),
    pub mips: u32,
    /// The format it loads as.
    pub format: TextureFormat,
    /// What it is for (port guide §9.2's rows).
    pub what: &'static str,
}

/// A shipped mesh (`NAME.usm`, converted by the copy tool from the extractor's `.glb`, values unchanged).
#[derive(Clone, Copy, Debug)]
pub struct MeshFile {
    pub name: &'static str,
    pub file: &'static str,
    /// AL §3's row ("Meshes").
    pub al_row: u16,
    pub vertices: usize,
    pub triangles: usize,
    pub tangents: bool,
    pub what: &'static str,
}

/// A shipped sound clip.
#[derive(Clone, Copy, Debug)]
pub struct SoundFile {
    pub name: &'static str,
    pub file: &'static str,
    /// AL §3's row ("Sounds").
    pub al_row: u16,
    pub rate: u32,
    pub channels: u32,
    pub frames: usize,
    pub what: &'static str,
}

/// A shipped material property set or data table (JSON or CSV, as the extractor or the decompile writes it).
#[derive(Clone, Copy, Debug)]
pub struct DataFile {
    pub file: &'static str,
    /// AL §3's row ("Materials" or "Data tables"); `None` for the physics' stellar tables, which come from the
    /// decompile's `data/t12/`.
    pub al_row: Option<u16>,
    pub what: &'static str,
}

const fn tex(
    name: &'static str,
    file: &'static str,
    al_row: u16,
    srgb: bool,
    size: (u32, u32),
    mips: u32,
    format: TextureFormat,
    what: &'static str,
) -> TextureFile {
    TextureFile { name, file, al_row, srgb, size, mips, format, what }
}

/// One of US's 16 planet height maps and its normal map (AL rows `$h` and `$h + 1`).
macro_rules! planet_maps {
    ($n:literal, $h:literal) => {
        [
            tex(
                concat!("planet", stringify!($n), "_height"),
                concat!("textures/planet", stringify!($n), "_height.ktx2"),
                $h,
                false,
                (2048, 1024),
                12,
                TextureFormat::R8Unorm,
                "a fresh rock's height map (Alpha8: read .r where US reads .a) (row 8)",
            ),
            tex(
                concat!("planet", stringify!($n), "_height_normals"),
                concat!("textures/planet", stringify!($n), "_height_normals.ktx2"),
                $h + 1,
                false,
                (2048, 1024),
                12,
                TextureFormat::Bc7RgbaUnorm,
                "a fresh rock's normal map (row 8)",
            ),
        ]
    };
}

const PLANET_MAPS: [[TextureFile; 2]; 16] = [
    planet_maps!(1, 24),
    planet_maps!(2, 26),
    planet_maps!(3, 28),
    planet_maps!(4, 30),
    planet_maps!(5, 32),
    planet_maps!(6, 34),
    planet_maps!(7, 36),
    planet_maps!(8, 38),
    planet_maps!(9, 40),
    planet_maps!(10, 10),
    planet_maps!(11, 12),
    planet_maps!(12, 14),
    planet_maps!(13, 16),
    planet_maps!(14, 18),
    planet_maps!(15, 20),
    planet_maps!(16, 22),
];

const LOOK_TEXTURES: [TextureFile; 11] = [
    tex("1D_Blackbody_Temperature_Ramp", "textures/1D_Blackbody_Temperature_Ramp.ktx2", 1, true, (1, 512), 1, TextureFormat::Rgba8UnormSrgb, "a star's disc colour by temperature, RGB24 widened (row 9; only if US's star shader is ported)"),
    tex("cloudnoise_3layer_02", "textures/cloudnoise_3layer_02.ktx2", 2, true, (1024, 1024), 11, TextureFormat::Bc7RgbaUnormSrgb, "the supernova blobs' noise (row 14)"),
    tex("crab_nebula_lookup", "textures/crab_nebula_lookup.ktx2", 3, true, (16, 16), 5, TextureFormat::Rgba8UnormSrgb, "the supernova blobs' colour lookup, RGB24 widened (row 14)"),
    tex("gas_particle_noise", "textures/gas_particle_noise.ktx2", 5, true, (512, 512), 10, TextureFormat::Rgba8UnormSrgb, "gas puffs (row 2)"),
    tex("glow_04", "textures/glow_04.ktx2", 6, true, (256, 256), 9, TextureFormat::Bc7RgbaUnormSrgb, "gas puffs' glow (row 2)"),
    tex("gradient_vertical", "textures/gradient_vertical.ktx2", 7, true, (4, 256), 9, TextureFormat::Bc1RgbaUnormSrgb, "body trails (row 4, optional)"),
    tex("LDR_Blackbody_Temperature_Ramp", "textures/LDR_Blackbody_Temperature_Ramp.ktx2", 8, true, (64, 512), 1, TextureFormat::Rgba8UnormSrgb, "the blackbody glow ramp, sampled at v = T / 31000, RGB24 widened (rows 1, 2, 5, 8, 9, 11)"),
    tex("molten_01", "textures/molten_01.ktx2", 9, true, (4096, 2048), 13, TextureFormat::Bc7RgbaUnormSrgb, "lava on the hit planet, fresh rocks and the shockwave (rows 5, 8, 11)"),
    tex("Shadow", "textures/Shadow.ktx2", 42, true, (256, 256), 1, TextureFormat::Bc3RgbaUnormSrgb, "the hit planet's crater shading (row 5)"),
    tex("stones_color", "textures/stones_color.ktx2", 44, true, (1024, 1024), 11, TextureFormat::Bc7RgbaUnormSrgb, "solid fragments' colour (row 1)"),
    tex("stones_normal_smoothness", "textures/stones_normal_smoothness.ktx2", 45, false, (1024, 1024), 11, TextureFormat::Rgba8Unorm, "solid fragments' normals and smoothness (row 1)"),
];

const fn all_textures() -> [TextureFile; 43] {
    let mut out = [LOOK_TEXTURES[0]; 43];
    let mut i = 0;
    while i < LOOK_TEXTURES.len() {
        out[i] = LOOK_TEXTURES[i];
        i += 1;
    }
    let mut n = 0;
    while n < PLANET_MAPS.len() {
        out[i] = PLANET_MAPS[n][0];
        out[i + 1] = PLANET_MAPS[n][1];
        i += 2;
        n += 1;
    }
    out
}

/// Every shipped texture: the one list (the copy tool copies exactly these).
pub const USIM_TEXTURES: &[TextureFile] = &all_textures();

const fn mesh(name: &'static str, file: &'static str, al_row: u16, vertices: usize, triangles: usize, tangents: bool, what: &'static str) -> MeshFile {
    MeshFile { name, file, al_row, vertices, triangles, tangents, what }
}

/// Every shipped mesh.
pub const USIM_MESHES: &[MeshFile] = &[
    mesh("cross.obj", "meshes/cross.usm", 1, 15, 12, false, "gas puffs (row 2)"),
    mesh("Cube", "meshes/Cube__3825.usm", 2, 12, 6, true, "supernova blobs, US's Cube #3825 (row 14)"),
    mesh("Plane", "meshes/Plane.usm", 5, 4, 2, true, "sub-pixel fragments (row 3; only in the Realistic style)"),
    mesh("QuadSphere_N128_eqNZ_pad50", "meshes/QuadSphere_N128_eqNZ_pad50.usm", 6, 98_575, 196_608, true, "a fresh rock's sphere, finest level (row 8)"),
    mesh("QuadSphere_N16_eqNZ_pad50", "meshes/QuadSphere_N16_eqNZ_pad50.usm", 7, 1_583, 3_072, true, "a fresh rock's sphere (row 8); a black hole under 2 px (row 15)"),
    mesh("QuadSphere_N2_eqNZ_pad50", "meshes/QuadSphere_N2_eqNZ_pad50.usm", 8, 43, 48, true, "a fresh rock's sphere, coarsest level (row 8)"),
    mesh("QuadSphere_N32_eqNZ_pad50", "meshes/QuadSphere_N32_eqNZ_pad50.usm", 9, 6_223, 12_288, true, "a fresh rock's sphere (row 8)"),
    mesh("QuadSphere_N4_eqNZ_pad50", "meshes/QuadSphere_N4_eqNZ_pad50.usm", 10, 119, 192, true, "a fresh rock's sphere (row 8)"),
    mesh("QuadSphere_N64_eqNZ_pad50", "meshes/QuadSphere_N64_eqNZ_pad50.usm", 11, 24_719, 49_152, true, "a fresh rock's sphere (row 8)"),
    mesh("QuadSphere_N8_eqNZ_pad50", "meshes/QuadSphere_N8_eqNZ_pad50.usm", 12, 415, 768, false, "a fresh rock's sphere (row 8); the shockwave ring (row 11)"),
    mesh("Stone_2", "meshes/Stone_2.usm", 13, 133, 192, true, "solid fragments (row 1)"),
    mesh("Stone_3", "meshes/Stone_3.usm", 14, 124, 192, true, "solid fragments (row 1)"),
    mesh("Stone_4", "meshes/Stone_4.usm", 15, 114, 192, true, "solid fragments (row 1)"),
    mesh("Stone_5", "meshes/Stone_5.usm", 16, 116, 192, true, "solid fragments (row 1)"),
];

/// Every shipped sound: US's one physics sound, the collision, in three sizes (port guide §9.2 row 17).
pub const USIM_SOUNDS: &[SoundFile] = &[
    SoundFile { name: "collisionx_large_01", file: "audio/collisionx_large_01.wav", al_row: 1, rate: 6_210, channels: 2, frames: 29_138, what: "the collision sound, large (row 17)" },
    SoundFile { name: "collisionx_medium_01", file: "audio/collisionx_medium_01.wav", al_row: 2, rate: 6_210, channels: 2, frames: 12_432, what: "the collision sound, medium (row 17)" },
    SoundFile { name: "collisionx_small_01", file: "audio/collisionx_small_01.wav", al_row: 3, rate: 44_100, channels: 2, frames: 45_823, what: "the collision sound, small (row 17)" },
];

/// Every shipped material property set: the saved floats, colours, keywords and texture slots of US's live materials,
/// for the ported shaders to rebuild them.
pub const USIM_MATERIALS: &[DataFile] = &[
    DataFile { file: "materials/HDRP BlackHole.json", al_row: Some(1), what: "SRP/BlackHole: a black hole under 2 px (row 15)" },
    DataFile { file: "materials/HDRP Lines.json", al_row: Some(2), what: "Shader Graphs/Lines: body trails (row 4)" },
    DataFile { file: "materials/HDRP NovaParticle.json", al_row: Some(3), what: "SRP/NovaGalaxyParticle: supernova blobs (row 14)" },
    DataFile { file: "materials/HDRP Particle.json", al_row: Some(4), what: "SRP/Particles: solid fragments (row 1)" },
    DataFile { file: "materials/HDRP Planet.json", al_row: Some(5), what: "SRP/Planet: the hit planet and fresh rocks (rows 5, 8)" },
    DataFile { file: "materials/HDRP Shockwave.json", al_row: Some(6), what: "Shader Graphs/Shockwave: the shockwave ring (row 11)" },
    DataFile { file: "materials/HDRP Star.json", al_row: Some(7), what: "SRP/Star: a star's disc (row 9; only if US's star shader is ported)" },
    DataFile { file: "materials/HDRP SubScale Object.json", al_row: Some(8), what: "SRP/SubScaleQuad: sub-pixel bodies (row 3)" },
    DataFile { file: "materials/HDRP SubScale Particle.json", al_row: Some(9), what: "SRP/SubScaleQuad: sub-pixel fragments (row 3)" },
    DataFile { file: "materials/HDRP SurfaceGlow Particles.json", al_row: Some(10), what: "SRP/SurfaceGlowParticles: glow decals (row 12)" },
    DataFile { file: "materials/HDRP Transparent Standard Particle.json", al_row: Some(11), what: "SRP/Transparent Particles: gas puffs (row 2)" },
    DataFile { file: "materials/IonTail.json", al_row: Some(12), what: "SRP/MagneticField: jets (row 15; no thrown body has one)" },
    DataFile { file: "materials/MultiBlackHole.json", al_row: Some(13), what: "Shader Graphs/MultiBlackHole: the black hole lens (row 15)" },
    DataFile { file: "materials/SolarFlare.json", al_row: Some(14), what: "Shader Graphs/SolarFlare: prominences (row 9, optional)" },
];

/// Every shipped data table the look needs (AL "Data tables"; the five raw stellar TextAssets are left out: the
/// physics reads the decompile's parsed copies, [`USIM_STELLAR_TABLES`]).
pub const USIM_TABLES: &[DataFile] = &[
    DataFile { file: "tables/blackbody_1d_ramp_1x512.csv", al_row: Some(6), what: "the 1D blackbody ramp's 512 rows" },
    DataFile { file: "tables/blackbody_ldr_ramp_1x512.csv", al_row: Some(7), what: "the LDR ramp's 1x512 box average: hot bodies' light colour (row 10)" },
    DataFile { file: "tables/blackbody_ldr_ramp_col0.csv", al_row: Some(8), what: "the LDR ramp's column 0" },
    DataFile { file: "tables/crab_nebula_lookup_16x16.csv", al_row: Some(9), what: "the crab-nebula lookup's level 0 (row 14)" },
    DataFile { file: "tables/lighting_presets.json", al_row: Some(10), what: "the eight lighting presets (Enhanced is the default)" },
    DataFile { file: "tables/material_colors.json", al_row: Some(11), what: "the materials' phase colours (row 5)" },
    DataFile { file: "tables/material_data.json", al_row: Some(12), what: "every MaterialData field with its run-time view" },
    DataFile { file: "tables/phase_diagrams.json", al_row: Some(13), what: "the six phase diagrams" },
    DataFile { file: "tables/view_mode_presets.json", al_row: Some(14), what: "the three view presets (SpaceGoggles is the default; row 16)" },
];

/// The physics' stellar tables, copied byte for byte from the decompile's `data/t12/` (its `tools/t12_stellar_lookup.py`
/// parses the install's TextAssets into them); a later physics phase reads them.
pub const USIM_STELLAR_TABLES: &[DataFile] = &[
    DataFile { file: "tables/brown_dwarfs.csv", al_row: None, what: "brown dwarfs (TextAsset BrownDwarfPropertiesDataTable, resources.assets #4511)" },
    DataFile { file: "tables/neutron_stars.csv", al_row: None, what: "neutron stars (TextAsset NeutronStarPropertiesDataTable, resources.assets #4690)" },
    DataFile { file: "tables/stars.csv", al_row: None, what: "stars (TextAsset StellarPropertiesDataTable, resources.assets #4579)" },
    DataFile { file: "tables/white_dwarfs.csv", al_row: None, what: "white dwarfs (TextAsset WhiteDwarfPropertiesDataTable, resources.assets #4761)" },
];

/// Every shipped file, inside `usim/`, in the lists' order.
pub fn shipped_files() -> Vec<&'static str> {
    USIM_TEXTURES
        .iter()
        .map(|t| t.file)
        .chain(USIM_MESHES.iter().map(|m| m.file))
        .chain(USIM_SOUNDS.iter().map(|s| s.file))
        .chain(USIM_MATERIALS.iter().chain(USIM_TABLES).chain(USIM_STELLAR_TABLES).map(|d| d.file))
        .collect()
}

/// The copy tool's two notes beside the files: where each came from, and how the folder is made.
pub const SOURCES: &str = "SOURCES.txt";
pub const README: &str = "README.md";

/// Every file under `dir`, as sorted `/`-separated paths relative to it.
#[cfg(test)]
pub(super) fn files_under(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap_or_else(|e| panic!("{}: {e}", d.display())).flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                found.push(p.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }
    found.sort();
    found
}

/// One of the shipped files, `rel` inside `usim/` (`textures/molten_01.ktx2`), from the first assets folder that has it.
pub fn usim_file(rel: &str) -> Option<PathBuf> {
    crate::config::asset_file(&Path::new(USIM_DIR).join(rel))
}

/// The bytes of a shipped file; a missing or unreadable one is an `Err` naming it.
pub fn read_usim(rel: &str) -> Result<Vec<u8>, String> {
    let path = usim_file(rel).ok_or_else(|| format!("{USIM_DIR}/{rel}: not in any assets folder (made by copy_universe_sandbox)"))?;
    std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
}

// --- Textures ---------------------------------------------------------------------------------------------------------

/// The KTX2 identifier every file starts with.
const KTX2_MAGIC: [u8; 12] = [0xAB, 0x4B, 0x54, 0x58, 0x20, 0x32, 0x30, 0xBB, 0x0D, 0x0A, 0x1A, 0x0A];

/// A KTX2 file's `vkFormat`.
pub fn ktx2_vk_format(bytes: &[u8]) -> Result<u32, String> {
    if bytes.len() < 16 || bytes[..12] != KTX2_MAGIC {
        return Err("not a KTX2 file".to_string());
    }
    Ok(u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]))
}

/// Whether a Vulkan format the extractor writes is sRGB (`Some(true)`) or linear; `None` for one it never writes.
pub fn vk_is_srgb(vk: u32) -> Option<bool> {
    match vk {
        // R8_UNORM, R8G8B8A8_UNORM, BC1_RGBA_UNORM, BC3_UNORM, BC4_UNORM, BC7_UNORM
        9 | 37 | 133 | 137 | 139 | 145 => Some(false),
        // R8_SRGB, R8G8B8A8_SRGB, BC1_RGBA_SRGB, BC3_SRGB, BC7_SRGB
        15 | 43 | 134 | 138 | 146 => Some(true),
        _ => None,
    }
}

/// A KTX2 texture as a Bevy [`Image`], through Bevy's own KTX2 support (every level, the bytes as stored: BC blocks are
/// not decoded, rows stay in Unity's order). `is_srgb` must agree with the file's `vkFormat` (Bevy itself takes the flag,
/// not the file's): a disagreement is an `Err`. The sampler is Bevy's default: the caller sets the one US's shader uses.
pub fn load_ktx2_image(bytes: &[u8], is_srgb: bool) -> Result<Image, String> {
    let vk = ktx2_vk_format(bytes)?;
    match vk_is_srgb(vk) {
        None => return Err(format!("vkFormat {vk} is none the copy tool writes")),
        Some(s) if s != is_srgb => return Err(format!("vkFormat {vk} is {}, asked for {}", srgb_name(s), srgb_name(is_srgb))),
        Some(_) => {}
    }
    Image::from_buffer(
        bytes,
        ImageType::Extension("ktx2"),
        CompressedImageFormats::BC,
        is_srgb,
        ImageSampler::Default,
        RenderAssetUsages::RENDER_WORLD,
    )
    .map_err(|e| format!("{e}"))
}

fn srgb_name(srgb: bool) -> &'static str {
    if srgb { "sRGB" } else { "linear" }
}

/// A shipped texture, read and loaded with its own sRGB flag.
pub fn load_usim_texture(t: &TextureFile) -> Result<Image, String> {
    load_ktx2_image(&read_usim(t.file)?, t.srgb).map_err(|e| format!("{}: {e}", t.file))
}

// --- Meshes -------------------------------------------------------------------------------------------------------------

/// The `.usm` format's first four bytes.
pub(super) const USM_MAGIC: &[u8; 4] = b"USM1";
/// Which attributes a `.usm` holds (its header's flags), in the order they follow the positions.
pub(super) const USM_NORMALS: u32 = 1;
pub(super) const USM_TANGENTS: u32 = 2;
pub(super) const USM_UV0: u32 = 4;
pub(super) const USM_UV1: u32 = 8;
/// The header: magic, vertex count, index count, flags.
pub(super) const USM_HEADER: usize = 16;

/// A mesh as US stores it: Unity's object space, left-handed, +y up, UV v = 0 at the bottom, triangles wound clockwise
/// seen from the front, the values exactly as in the install. A right-handed drawing that shows it as an ordinary model
/// negates one axis and reverses the winding, and negating an axis also flips the tangents' w (AL §2.2); the ported
/// shaders keep US's conventions instead. Nothing here converts.
///
/// The `.usm` file (written by the copy tool, read by [`load_usm`]): `USM1`, then the vertex count, the index count and
/// the flags (`USM_*`) as little-endian u32; then the positions (3 f32 a vertex) and, as the flags say, the normals (3),
/// the tangents (4), uv0 (2) and uv1 (2) as little-endian f32; then the indices as little-endian u32.
#[derive(Clone, Debug, PartialEq)]
pub struct UsmMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Option<Vec<[f32; 3]>>,
    pub tangents: Option<Vec<[f32; 4]>>,
    pub uv0: Option<Vec<[f32; 2]>>,
    pub uv1: Option<Vec<[f32; 2]>>,
    pub indices: Vec<u32>,
}

impl UsmMesh {
    /// The header's flags for what this mesh holds.
    pub(super) fn flags(&self) -> u32 {
        let has = |b: bool, f: u32| if b { f } else { 0 };
        has(self.normals.is_some(), USM_NORMALS)
            | has(self.tangents.is_some(), USM_TANGENTS)
            | has(self.uv0.is_some(), USM_UV0)
            | has(self.uv1.is_some(), USM_UV1)
    }

    /// A Bevy triangle-list [`Mesh`] with the attributes as they are (no change of handedness or winding: the caller
    /// converts, see [`UsmMesh`]).
    pub fn to_bevy_mesh(&self) -> Mesh {
        let mut m = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions.clone());
        if let Some(n) = &self.normals {
            m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, n.clone());
        }
        if let Some(t) = &self.tangents {
            m.insert_attribute(Mesh::ATTRIBUTE_TANGENT, t.clone());
        }
        if let Some(uv) = &self.uv0 {
            m.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv.clone());
        }
        if let Some(uv) = &self.uv1 {
            m.insert_attribute(Mesh::ATTRIBUTE_UV_1, uv.clone());
        }
        m.with_inserted_indices(Indices::U32(self.indices.clone()))
    }
}

/// Reads a `.usm` file (the format: [`UsmMesh`]); one cut short, too long, with unknown flags or an index out of range
/// is an `Err`.
pub fn load_usm(bytes: &[u8]) -> Result<UsmMesh, String> {
    if bytes.len() < USM_HEADER || &bytes[..4] != USM_MAGIC {
        return Err("not a .usm file".to_string());
    }
    let word = |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
    let (nv, ni, flags) = (word(4) as usize, word(8) as usize, word(12));
    if flags & !(USM_NORMALS | USM_TANGENTS | USM_UV0 | USM_UV1) != 0 {
        return Err(format!("unknown flags {flags:#x}"));
    }
    let floats_per_vertex = 3
        + if flags & USM_NORMALS != 0 { 3 } else { 0 }
        + if flags & USM_TANGENTS != 0 { 4 } else { 0 }
        + if flags & USM_UV0 != 0 { 2 } else { 0 }
        + if flags & USM_UV1 != 0 { 2 } else { 0 };
    let want = nv
        .checked_mul(floats_per_vertex)
        .and_then(|f| f.checked_add(ni))
        .and_then(|w| w.checked_mul(4))
        .and_then(|b| b.checked_add(USM_HEADER))
        .ok_or("its counts overflow")?;
    if bytes.len() != want {
        return Err(format!("{} bytes where its header ({nv} vertices, {ni} indices) needs {want}", bytes.len()));
    }
    let words: Vec<u32> = bytes[USM_HEADER..].chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    // The next `n` words, in file order.
    let mut at = 0;
    let mut next = |n: usize| {
        at += n;
        at - n..at
    };
    fn floats<const N: usize>(w: &[u32]) -> Vec<[f32; N]> {
        w.chunks_exact(N).map(|c| std::array::from_fn(|k| f32::from_bits(c[k]))).collect()
    }
    let positions = floats::<3>(&words[next(3 * nv)]);
    let normals = (flags & USM_NORMALS != 0).then(|| floats::<3>(&words[next(3 * nv)]));
    let tangents = (flags & USM_TANGENTS != 0).then(|| floats::<4>(&words[next(4 * nv)]));
    let uv0 = (flags & USM_UV0 != 0).then(|| floats::<2>(&words[next(2 * nv)]));
    let uv1 = (flags & USM_UV1 != 0).then(|| floats::<2>(&words[next(2 * nv)]));
    let indices = words[next(ni)].to_vec();
    if let Some(bad) = indices.iter().find(|&&i| i as usize >= nv) {
        return Err(format!("index {bad} out of range ({nv} vertices)"));
    }
    if ni % 3 != 0 {
        return Err(format!("{ni} indices is not whole triangles"));
    }
    Ok(UsmMesh { positions, normals, tangents, uv0, uv1, indices })
}

/// A shipped mesh, read and loaded.
pub fn load_usim_mesh(m: &MeshFile) -> Result<UsmMesh, String> {
    load_usm(&read_usim(m.file)?).map_err(|e| format!("{}: {e}", m.file))
}

// --- Sounds -------------------------------------------------------------------------------------------------------------

/// A shipped clip as a source the game can play, checked by the mods' own WAV check (`mods::check_wav`: 16-bit PCM, the
/// whole file through the decoder that plays it). Play it through `pitched_audio::Wave::decode` and `PitchedSound`: two
/// clips are at 6,210 Hz, a rate rodio's own converter is not safe at.
pub fn load_usim_sound(s: &SoundFile) -> Result<(AudioSource, SoundFacts), String> {
    crate::mods::check_wav(read_usim(s.file)?).map_err(|e| format!("{}: {e}", s.file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pitched_audio::Wave;

    /// Every file the lists name, and nothing else, is in `assets/usim/`; each loads and has the size and format AL
    /// gives. Needs neither Universe Sandbox nor the decompile (a clean clone passes).
    #[test]
    fn every_shipped_file_loads_as_the_asset_list_says() {
        let mut problems = Vec::new();
        for t in USIM_TEXTURES {
            match load_usim_texture(t) {
                Err(e) => problems.push(e),
                Ok(img) => {
                    let d = &img.texture_descriptor;
                    let got = ((d.size.width, d.size.height), d.mip_level_count, d.format, d.size.depth_or_array_layers);
                    if got != (t.size, t.mips, t.format, 1) {
                        problems.push(format!("{}: {got:?}, AL gives {:?} {} mips {:?}", t.file, t.size, t.mips, t.format));
                    }
                }
            }
        }
        for m in USIM_MESHES {
            match load_usim_mesh(m) {
                Err(e) => problems.push(e),
                Ok(mesh) => {
                    let got = (mesh.positions.len(), mesh.indices.len() / 3, mesh.tangents.is_some(), mesh.normals.is_some(), mesh.uv0.is_some());
                    if got != (m.vertices, m.triangles, m.tangents, true, true) {
                        problems.push(format!("{}: (vertices, triangles, tangents, normals, uv0) {got:?}, AL gives {} / {}", m.file, m.vertices, m.triangles));
                    }
                    if !mesh.positions.iter().flatten().all(|v| v.is_finite()) {
                        problems.push(format!("{}: a position is not finite", m.file));
                    }
                    let bevy = mesh.to_bevy_mesh();
                    if bevy.count_vertices() != m.vertices || bevy.indices().map(|i| i.len()) != Some(3 * m.triangles) {
                        problems.push(format!("{}: the Bevy mesh's counts differ", m.file));
                    }
                }
            }
        }
        for s in USIM_SOUNDS {
            match load_usim_sound(s) {
                Err(e) => problems.push(e),
                Ok((source, facts)) => {
                    let seconds = s.frames as f32 / s.rate as f32;
                    if (facts.rate, facts.channels) != (s.rate, s.channels) || (facts.seconds - seconds).abs() > 1e-4 {
                        problems.push(format!("{}: {facts:?}, AL gives {} Hz, {} ch, {seconds} s", s.file, s.rate, s.channels));
                    }
                    match Wave::decode(&source) {
                        Some(w) if w.frames() == s.frames => {}
                        other => problems.push(format!("{}: pitched_audio decodes {:?} frames, AL gives {}", s.file, other.map(|w| w.frames()), s.frames)),
                    }
                }
            }
        }
        for d in USIM_MATERIALS.iter().chain(USIM_TABLES).chain(USIM_STELLAR_TABLES) {
            match read_usim(d.file) {
                Err(e) => problems.push(e),
                Ok(bytes) if d.file.ends_with(".json") => {
                    if let Err(e) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                        problems.push(format!("{}: {e}", d.file));
                    }
                }
                Ok(bytes) => {
                    if bytes.iter().filter(|&&b| b == b'\n').count() < 2 {
                        problems.push(format!("{}: not a table", d.file));
                    }
                }
            }
        }
        assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
    }

    /// The folder holds exactly the listed files and the tool's two notes: nothing stale, nothing unlisted.
    #[test]
    fn the_folder_holds_exactly_the_lists() {
        let dir = usim_file(SOURCES).expect("assets/usim/SOURCES.txt").parent().unwrap().to_path_buf();
        let mut listed: Vec<String> = shipped_files().into_iter().chain([README, SOURCES]).map(str::to_string).collect();
        listed.sort();
        assert_eq!(files_under(&dir), listed);
    }

    /// The flag passed must be the file's own.
    #[test]
    fn a_texture_loaded_with_the_wrong_colour_space_is_refused() {
        let t = USIM_TEXTURES.iter().find(|t| t.name == "molten_01").unwrap();
        let bytes = read_usim(t.file).unwrap();
        assert!(load_ktx2_image(&bytes, !t.srgb).unwrap_err().contains("sRGB"));
        assert!(load_ktx2_image(&bytes[..10], t.srgb).is_err());
    }

    /// A damaged mesh is an `Err`, never a panic.
    #[test]
    fn a_damaged_usm_is_refused() {
        let bytes = read_usim(USIM_MESHES[0].file).unwrap();
        assert!(load_usm(&bytes[..bytes.len() - 4]).is_err());
        assert!(load_usm(&bytes[..3]).is_err());
        let mut bad = bytes.clone();
        bad[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(load_usm(&bad).is_err());
        assert!(read_usim("meshes/none.usm").unwrap_err().contains("none.usm"));
    }
}
