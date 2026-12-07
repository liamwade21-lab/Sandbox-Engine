//! The kernels' two-file tests: every constants struct and GPU record a kernel reads against its twin in se_core (the
//! core's own source text), every kernel's bindings against its WESL, and the core's real jobs against the binding
//! table.

use se_core::usim::surface::{
    ComputeReductionConstants, ComputeTemperatureConstants, FlowConstants, GridConstants, GridConstants48, HeatAreaConstants, ImpactAreaConstants,
    InitializeElevationConstants, MapOffsetConstants, PhaseChangeConstants, PhaseColorsConstants, ReduceConstants, ReorderConstants,
    ReplaceMaterialConstants, SeaLevelCurveConstants, SelectChannelConstants, SteadyStateConstants,
};

use se_core::usim::surface::GpuJob;

use super::*;
use crate::shader_text::{assert_same_bytes, rust_fields, shader};

fn core_source(rel: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../se_core/src/usim").join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn surface_shader(file: &str) -> String {
    shader(&format!("usim/surface/{file}"))
}

/// The `constants!` structs of se_core's `jobs.rs` as plain `#[repr(C)]` Rust text, every field at the offset the
/// macro gives it (gaps as `padN`), then `quirks` at the cbuffer's size and the rest of its 16-byte block: the layout
/// `as_bytes` writes. Returns (name, size, text) for each.
fn core_constants() -> Vec<(String, usize, String)> {
    let src = core_source("surface/jobs.rs");
    let mut out = Vec::new();
    for chunk in src.split("\nconstants!(").skip(1) {
        let body: String = chunk.split(");").next().unwrap().lines().filter(|l| !l.trim_start().starts_with("///")).collect::<Vec<_>>().join("\n");
        let mut head = body.splitn(3, ',');
        let name = head.next().unwrap().trim().to_string();
        if name.starts_with('$') {
            continue;
        }
        let size: usize = head.next().unwrap().trim().parse().unwrap();
        let fields_src = body.split_once('{').unwrap().1.rsplit_once('}').unwrap().0;
        let mut fields = vec![("grid_size".to_string(), "f32".to_string(), 0usize), ("tile_size".to_string(), "[f32; 2]".to_string(), 4)];
        for f in fields_src.split(',').map(str::trim).filter(|f| !f.is_empty()) {
            // `ident ("meta"): ty = off` (a type may hold a comma: `[f32; 2]` has none, `[f32; 4]` neither).
            let ident = f.split_whitespace().next().unwrap().to_string();
            let ty = f.split_once("):").unwrap().1.split('=').next().unwrap().trim().to_string();
            let off: usize = f.rsplit('=').next().unwrap().trim().parse().unwrap();
            fields.push((ident, ty, off));
        }
        fields.sort_by_key(|f| f.2);
        let width = |ty: &str| match ty {
            "f32" | "i32" | "u32" => 4,
            "[f32; 2]" => 8,
            "[f32; 4]" => 16,
            other => panic!("{name}: a field of type {other}"),
        };
        let mut text = format!("#[repr(C)]\npub struct {name} {{\n");
        let (mut at, mut pads) = (0, 0);
        for (ident, ty, off) in &fields {
            if *off > at {
                text.push_str(&format!("    pub pad{pads}: [u32; {}],\n", (off - at) / 4));
                pads += 1;
            }
            text.push_str(&format!("    pub {ident}: {ty},\n"));
            at = off + width(ty);
        }
        if size > at {
            text.push_str(&format!("    pub pad{pads}: [u32; {}],\n", (size - at) / 4));
            pads += 1;
        }
        text.push_str(&format!("    pub quirks: u32,\n    pub pad{pads}: [u32; 3],\n}}\n"));
        out.push((name, size, text));
    }
    out
}

/// A WGSL text with every struct field `name: array<f32, N>,` written as N fields `name_0: f32,` ...
fn flatten_arrays(wgsl: &str) -> String {
    let mut out = String::new();
    for line in wgsl.lines() {
        let t = line.trim();
        if let Some((name, ty)) = t.trim_end_matches(',').split_once(": array<f32, ")
            && let Ok(n) = ty.trim_end_matches('>').parse::<usize>()
        {
            for k in 0..n {
                out.push_str(&format!("    {name}_{k}: f32,"));
                out.push('\n');
            }
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Each Rust array field `name: [T; N]` is spelled `name_0 .. name_{N-1}` in the WESL.
fn renamed(rust_src: &str, name: &str) -> Vec<(String, String)> {
    rust_fields(rust_src, name).into_iter().filter(|(_, t)| t.starts_with('[')).map(|(n, _)| (n.clone(), format!("{n}_0"))).collect()
}

#[test]
fn every_kernels_constants_are_the_cores_bytes() {
    let core = core_constants();
    let sizes = [
        ("GridConstants", GridConstants::SIZE),
        ("GridConstants48", GridConstants48::SIZE),
        ("ReorderConstants", ReorderConstants::SIZE),
        ("InitializeElevationConstants", InitializeElevationConstants::SIZE),
        ("ImpactAreaConstants", ImpactAreaConstants::SIZE),
        ("HeatAreaConstants", HeatAreaConstants::SIZE),
        ("MapOffsetConstants", MapOffsetConstants::SIZE),
        ("ReduceConstants", ReduceConstants::SIZE),
        ("SelectChannelConstants", SelectChannelConstants::SIZE),
        ("ComputeReductionConstants", ComputeReductionConstants::SIZE),
        ("SeaLevelCurveConstants", SeaLevelCurveConstants::SIZE),
        ("ComputeTemperatureConstants", ComputeTemperatureConstants::SIZE),
        ("SteadyStateConstants", SteadyStateConstants::SIZE),
        ("ReplaceMaterialConstants", ReplaceMaterialConstants::SIZE),
        ("FlowConstants", FlowConstants::SIZE),
        ("PhaseChangeConstants", PhaseChangeConstants::SIZE),
        ("PhaseColorsConstants", PhaseColorsConstants::SIZE),
    ];
    let twins = [
        ("clear_data.wesl", "GridConstants"),
        ("copy_from_array.wesl", "GridConstants"),
        ("starting_temperature.wesl", "GridConstants"),
        ("change_temperature.wesl", "GridConstants"),
        ("impact_influence.wesl", "GridConstants48"),
        ("reorder.wesl", "ReorderConstants"),
        ("initialize_elevation.wesl", "InitializeElevationConstants"),
        ("impact_area.wesl", "ImpactAreaConstants"),
        ("heat_area.wesl", "HeatAreaConstants"),
        ("combine_materials.wesl", "MapOffsetConstants"),
        ("reduce_elevation.wesl", "ReduceConstants"),
        ("reduce_material_sums.wesl", "ReduceConstants"),
        ("reduce_select_channel.wesl", "SelectChannelConstants"),
        ("reduce_compute_reduction.wesl", "ComputeReductionConstants"),
        ("reduce_sea_level_curve.wesl", "SeaLevelCurveConstants"),
        ("compute_temperature.wesl", "ComputeTemperatureConstants"),
        ("steady_state_temperature.wesl", "SteadyStateConstants"),
        ("clear_flow.wesl", "GridConstants"),
        ("ram_pressure.wesl", "GridConstants"),
        ("material_diffusion.wesl", "GridConstants"),
        ("compute_normals.wesl", "GridConstants"),
        ("material_transfer.wesl", "MapOffsetConstants"),
        ("change_material_volume.wesl", "MapOffsetConstants"),
        ("redistribute_gas.wesl", "MapOffsetConstants"),
        ("instant_phase_change.wesl", "MapOffsetConstants"),
        ("change_sea_level.wesl", "MapOffsetConstants"),
        ("replace_material.wesl", "ReplaceMaterialConstants"),
        ("material_out_flow.wesl", "FlowConstants"),
        ("material_in_flow.wesl", "FlowConstants"),
        ("material_phase_change.wesl", "PhaseChangeConstants"),
        ("compute_phase_colors.wesl", "PhaseColorsConstants"),
        ("compute_phase_color_borders.wesl", "PhaseColorsConstants"),
    ];
    // Every kernel file's constants are in this list.
    for (_, def) in all_defs() {
        assert!(std::ptr::eq(def, &CLEAR_MAP) || twins.iter().any(|t| t.0 == def.file), "{}: its constants are not checked", def.file);
    }
    for (file, name) in twins {
        let (_, size, text) = core.iter().find(|c| c.0 == name).unwrap_or_else(|| panic!("no {name} in jobs.rs"));
        let want = sizes.iter().find(|s| s.0 == name).unwrap().1;
        assert_eq!(*size, want, "{name}: the macro's size against SIZE");
        let ren = renamed(text, name);
        let ren: Vec<(&str, &str)> = ren.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        let bytes = assert_same_bytes(text, name, &surface_shader(file), name, &ren);
        assert_eq!(bytes, want + 16, "{file}: {name} is US's cbuffer and the quirks block");
    }
}

#[test]
fn every_record_a_kernel_reads_is_the_cores_bytes() {
    let rust = core_source("surface/records.rs");
    // (The byte reader takes scalars and structs: an `array<f32, N>` field is read as its N floats `name_0..`.)
    let wgsl = flatten_arrays(&surface_shader("records.wesl"));
    for (rust_name, wgsl_name, size) in [
        ("GpuImpact", "GpuImpact", 68),
        ("GpuHeat", "GpuHeat", 32),
        ("HeightSampleData", "HeightSampleData", 36),
        ("IndexEntry", "IndexEntry", 12),
        ("GpuRadiationSource", "GpuRadiationSource", 16),
        ("GpuFloat3", "Float3", 12),
        ("PerObjectData", "PerObjectData", 212),
        ("PerObjectTransform", "PerObjectTransform", 120),
        ("GpuMaterialTransfer", "GpuMaterialTransfer", 144),
        ("GpuVolumeChange", "GpuVolumeChange", 24),
        ("GpuRamPressure", "GpuRamPressure", 40),
    ] {
        let ren = renamed(&rust, rust_name);
        let ren: Vec<(&str, &str)> = ren.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        assert_eq!(assert_same_bytes(&rust, rust_name, &wgsl, wgsl_name, &ren), size, "{rust_name}");
    }
    // `materialData`: the core's `MaterialParams` (materials/mod.rs), whose GPU copy `material_params_gpu_bytes` writes
    // in its own field order (five fields as 0).
    let params = core_source("materials/mod.rs");
    assert_eq!(assert_same_bytes(&params, "MaterialParams", &wgsl, "MaterialParams", &[]), 88, "MaterialParams");
    // `materialIndices`: a `float4x4` (16 floats) per atlas index.
    assert_eq!(crate::shader_text::wgsl_fields(&wgsl, "MaterialIndices").len(), 16);
}

/// Every definition's bindings are its shader's, in order and kind, and its entry point exists.
#[test]
fn every_kernels_bindings_are_its_shaders() {
    for (_, def) in all_defs() {
        let text = compose(&|f: &str| Ok(surface_shader(f)), def.file).unwrap();
        assert!(text.contains(&format!("fn {}(", def.entry)), "{}: no entry {}", def.file, def.entry);
        let mut bindings: Vec<(u32, String)> = text
            .lines()
            .filter(|l| l.contains("@binding("))
            .map(|l| (l.split("@binding(").nth(1).unwrap().split(')').next().unwrap().parse().unwrap(), l.to_string()))
            .collect();
        bindings.sort_by_key(|b| b.0);
        let entries = layout_entries(def);
        assert_eq!(bindings.len(), entries.len(), "{}: {bindings:?}", def.file);
        for (e, (n, line)) in entries.iter().zip(&bindings) {
            assert_eq!(e.binding, *n, "{}", def.file);
            let ok = match e.ty {
                BindingType::Buffer { ty: BufferBindingType::Uniform, .. } => line.contains("var<uniform>"),
                BindingType::Buffer { .. } => line.contains("var<storage, read>"),
                BindingType::Texture { view_dimension: TextureViewDimension::D2Array, .. } => line.contains("texture_2d_array<f32>"),
                BindingType::Texture { .. } => line.contains("texture_2d<f32>"),
                BindingType::StorageTexture { format: TextureFormat::Rgba32Float, .. } => line.contains("texture_storage_2d<rgba32float, read_write>"),
                BindingType::StorageTexture { format: TextureFormat::R32Float, .. } => line.contains("texture_storage_2d<r32float, read_write>"),
                BindingType::StorageTexture { format: TextureFormat::Rgba8Unorm, view_dimension: TextureViewDimension::D2Array, .. } => {
                    line.contains("texture_storage_2d_array<rgba8unorm, write>")
                }
                BindingType::StorageTexture { format: TextureFormat::Rgba8Unorm, .. } => line.contains("texture_storage_2d<rgba8unorm, write>"),
                BindingType::Sampler(_) => line.contains(": sampler"),
                _ => false,
            };
            assert!(ok, "{} binding {n}: {line} against {:?}", def.file, e.ty);
        }
    }
}

#[test]
fn imports_are_composed_once() {
    let files = |f: &str| -> Result<String, String> {
        Ok(match f {
            "k.wesl" => "import super::a::{x};\nimport super::b::{y,\n    z};\nfn main() {}\n// import super::a::{x}; in a comment\n".to_string(),
            "a.wesl" => "fn x() {}\n".to_string(),
            "b.wesl" => "fn y() {}\nfn z() {}\n".to_string(),
            other => return Err(format!("no {other}")),
        })
    };
    let text = compose(&files, "k.wesl").unwrap();
    assert!(!text.lines().any(|l| l.starts_with("import")));
    assert_eq!(text.matches("fn x()").count(), 1);
    assert!(text.contains("fn z()") && text.contains("fn main()"));
}

/// A short collision of the core (a rock into a planet with the grid on, US's smallest atlas): its frames' jobs. Earth
/// names its own height map (not shipped), the rock two of the 16 (its appearance drawn as the game's collisions do).
fn core_jobs(frames: usize) -> Vec<Vec<GpuJob>> {
    use bevy::math::DVec3;
    use se_core::usim::{self, CreationRandom, FrameInput, Quirks, RockMix, Settings, SubstepBudget, UsWorld};

    let settings = Settings { surface_grid: true, surface_resolution: 256, ..Settings::default() };
    let mut w = UsWorld::new(settings, Quirks::universe_sandbox(), 600.0);
    let mut random = CreationRandom::new(7);
    let planet = usim::from_mass_and_radius("Earth", 5.972e24, 6.371e6, None, Some(288.0), &mut random).unwrap();
    w.add_body(planet).unwrap();
    let mut rock = usim::rock(1.7e6, RockMix::Rock, true, Some(250.0)).unwrap();
    usim::create::initialize_appearance(&mut rock, &mut random);
    rock.position.value = DVec3::new(0.0, 0.0, 1.2e7);
    rock.velocity.value = DVec3::new(0.0, 0.0, -9.0e3);
    w.add_body(rock).unwrap();
    (0..frames)
        .map(|_| {
            w.step_frame(FrameInput { delta_time: 1.0 / 60.0, smooth_delta_time: 1.0 / 60.0, speed: 600.0, budget: SubstepBudget::Unbudgeted, fps: 60.0, tick_count: 0 });
            w.take_surface_frame().jobs
        })
        .collect()
}

/// The core's own jobs of a short collision all bind, expanded as the game runs them; every kernel the core named is
/// one the game runs; the swaps the main world keeps (`swaps_of`) are the expanded jobs' own.
#[test]
fn the_cores_jobs_bind() {
    let frames = core_jobs(40);
    let mut seen = std::collections::BTreeSet::new();
    for job in frames.into_iter().flatten() {
        let swaps = swaps_of(&job);
        let expanded = expand(job.clone());
        assert_eq!(expanded.iter().filter_map(|j| j.swap_after).collect::<Vec<_>>(), swaps, "{:?}", job.kernel);
        // The render world applies `swaps_of` of each expanded job: the same swaps.
        assert_eq!(expanded.iter().flat_map(swaps_of).collect::<Vec<_>>(), swaps, "{:?}", job.kernel);
        for j in &expanded {
            let def = kernel_def(j.kernel).unwrap_or_else(|| panic!("no kernel {:?}", j.kernel));
            bind(def, j).unwrap_or_else(|e| panic!("{e}"));
            assert!(j.uploads.len() <= 1);
        }
        seen.insert(job.kernel.kernel_name());
    }
    for k in ["ClearData", "StartingTemperature", "ComputeTemperature", "CombineMaterials", "SelectChannel", "ReduceElevation", "MaterialInFlow", "MaterialOutFlow", "ComputeNormals"] {
        assert!(seen.contains(k), "no {k} job in {seen:?}");
    }
}

/// `MaterialInFlow` runs one slot at a time from the slot's map into tempSurface; a seeded `CopyFromArray` carrying
/// several seeds runs once per seed, each its own record, its seed moved, never copied.
#[test]
fn jobs_are_split_as_the_game_runs_them() {
    use se_core::usim::surface::{Access, BufferBinding, Constants, GridConstants, Map, TextureBinding, TextureUpload};
    let base = |kernel| GpuJob {
        kernel,
        constants: Constants::Grid(GridConstants::default()),
        buffers: Vec::new(),
        textures: Vec::new(),
        groups: [2, 2, 3],
        uploads: Vec::new(),
        swap_after: None,
        clear_after: None,
        readback: None,
        render_only: false,
    };
    let tex = |name, map, access| TextureBinding { name, map, access, size: [64, 32] };
    let mut inflow = base(Kernel::MaterialInFlow);
    inflow.textures = vec![
        tex("liquidflowmap", Map::LiquidFlow, Access::Read),
        tex("map0", Map::Material(0), Access::ReadWrite),
        tex("map1", Map::Material(1), Access::ReadWrite),
        tex("map2", Map::Black, Access::ReadWrite),
    ];
    let parts = expand(inflow.clone());
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[1].swap_after, Some((Map::Material(1), Map::TempSurface)));
    assert!(parts[1].textures.contains(&tex("map", Map::Material(1), Access::Read)));
    assert!(parts[1].textures.iter().any(|t| t.name == "target" && t.map == Map::TempSurface));
    assert_eq!(swaps_of(&inflow), vec![(Map::Material(0), Map::TempSurface), (Map::Material(1), Map::TempSurface)]);
    let mut copy = base(Kernel::CopyFromArray);
    let record = |a: i32, k: i32| [a.to_le_bytes(), k.to_le_bytes()].concat();
    copy.buffers.push(BufferBinding { name: "dataBuffer", bytes: [record(5, 0), record(9, 1)].concat() });
    copy.textures.push(tex("target", Map::Datamap, Access::ReadWrite));
    for k in 0..2 {
        copy.uploads.push(TextureUpload { map: Map::Seed(k), size: [2, 1], texels: vec![[k as f32; 4]; 2] });
    }
    let parts = expand(copy);
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[1].buffers[0].bytes, record(9, 0));
    assert_eq!(parts[1].groups, [2, 2, 1]);
    assert_eq!(parts[1].uploads[0].texels[0], [1.0; 4]);
    assert!(parts[1].textures.iter().any(|t| t.name == "texture0" && t.map == Map::Seed(1) && t.size == [2, 1]));
}

/// The bind group cache's cap holds the working set of four collisions: each collision's distinct (kernel, textures)
/// over its frames, the roles following every swap as the render world does, times the four sets a pool has.
#[test]
fn the_bind_group_cache_holds_a_collisions_working_set() {
    use super::super::atlas::Roles;
    use super::super::executor::{BIND_CACHE_CAP, Source, source};
    let mut roles = Roles::identity(4);
    let mut keys = std::collections::HashSet::new();
    let mut height_maps = 0;
    for mut job in core_jobs(400).into_iter().flatten().flat_map(expand) {
        // As the main world sends it (`hook.rs`): Earth's own map is not shipped, Unity's grey goes in its place.
        stand_in_missing_maps(&mut job, true);
        let def = kernel_def(job.kernel).unwrap();
        let bounds = bind(def, &job).unwrap();
        let textures: Vec<Source> = def.slots.iter().zip(bounds).filter_map(|(slot, b)| source(slot, b, &roles, 4).unwrap()).collect();
        height_maps += textures.iter().filter(|s| matches!(s, Source::HeightMap(_))).count();
        keys.insert((job.kernel, textures));
        if let Some((a, b)) = job.swap_after {
            roles.swap(a, b, 4);
        }
    }
    println!("{} bind groups for one collision over 400 frames", keys.len());
    assert!(keys.len() <= BIND_CACHE_CAP / super::super::atlas::MAX_SETS, "{} a collision", keys.len());
    assert!(height_maps >= 2, "the rock's two shipped maps are bound ({height_maps})");
}

/// A height map the game does not ship (Earth's own) is replaced by Unity's grey and named, with the tiles its job
/// seeds; the 16 shipped maps are kept.
#[test]
fn missing_height_maps_are_stood_in_for() {
    use se_core::usim::surface::HeightMap;
    let mut seen = 0;
    for mut job in core_jobs(3).into_iter().flatten().filter(|j| j.kernel == Kernel::InitializeElevation) {
        let before = job.clone();
        let missing = stand_in_missing_maps(&mut job, true);
        let named = before.textures.iter().any(|t| t.map == Map::HeightMap(HeightMap::Named("Textures/Planets/earth_height")));
        assert_eq!(missing, if named { vec!["Textures/Planets/earth_height".to_string()] } else { Vec::new() });
        assert!(job.textures.iter().all(|t| !matches!(t.map, Map::HeightMap(HeightMap::Named(_)))));
        let planets = |j: &GpuJob| j.textures.iter().filter(|t| matches!(t.map, Map::HeightMap(HeightMap::Planet(_)))).count();
        assert_eq!(planets(&job), planets(&before));
        assert_eq!(seeded_tiles(&job).len(), job.groups[2] as usize);
        seen += 1;
    }
    assert!(seen >= 1, "no InitializeElevation job");
}

/// When the rocks' files failed to load, every height map, the shipped ones too, is Unity's grey (the job then binds
/// nothing the executor lacks, and the collision goes on).
#[test]
fn without_the_rocks_files_every_height_map_is_grey() {
    let mut seen = 0;
    for mut job in core_jobs(3).into_iter().flatten().filter(|j| j.kernel == Kernel::InitializeElevation) {
        let maps = job.textures.iter().filter(|t| matches!(t.map, Map::HeightMap(_))).count();
        assert_eq!(stand_in_missing_maps(&mut job, false).len(), maps);
        assert!(job.textures.iter().all(|t| !matches!(t.map, Map::HeightMap(_))));
        seen += 1;
    }
    assert!(seen >= 1, "no InitializeElevation job");
}
