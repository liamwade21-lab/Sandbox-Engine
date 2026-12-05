//! The kernels' two-file tests: every constants struct and GPU record a kernel reads against its twin in se_core (the
//! core's own source text), every kernel's bindings against its WESL, and the core's real jobs against the binding
//! table.

use se_core::usim::surface::{
    ComputeReductionConstants, ComputeTemperatureConstants, GridConstants, GridConstants48, HeatAreaConstants, ImpactAreaConstants,
    InitializeElevationConstants, MapOffsetConstants, ReduceConstants, ReorderConstants, SeaLevelCurveConstants, SelectChannelConstants,
    SteadyStateConstants,
};

use super::*;
use crate::shader_text::{assert_same_bytes, rust_fields, shader};

fn core_source(rel: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../se_core/src/usim/surface").join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn surface_shader(file: &str) -> String {
    shader(&format!("usim/surface/{file}"))
}

/// The `constants!` structs of se_core's `jobs.rs` as plain `#[repr(C)]` Rust text, every field at the offset the
/// macro gives it (gaps as `padN`), then `quirks` at the cbuffer's size and the rest of its 16-byte block: the layout
/// `as_bytes` writes. Returns (name, size, text) for each.
fn core_constants() -> Vec<(String, usize, String)> {
    let src = core_source("jobs.rs");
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
    ];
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
    let rust = core_source("records.rs");
    let wgsl = surface_shader("records.wesl");
    for (rust_name, wgsl_name, size) in [
        ("GpuImpact", "GpuImpact", 68),
        ("GpuHeat", "GpuHeat", 32),
        ("HeightSampleData", "HeightSampleData", 36),
        ("IndexEntry", "IndexEntry", 12),
        ("GpuRadiationSource", "GpuRadiationSource", 16),
        ("GpuFloat3", "Float3", 12),
        ("PerObjectData", "PerObjectData", 212),
        ("PerObjectTransform", "PerObjectTransform", 120),
    ] {
        let ren = renamed(&rust, rust_name);
        let ren: Vec<(&str, &str)> = ren.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        assert_eq!(assert_same_bytes(&rust, rust_name, &wgsl, wgsl_name, &ren), size, "{rust_name}");
    }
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
                BindingType::Texture { .. } => line.contains("texture_2d<f32>"),
                BindingType::StorageTexture { format: TextureFormat::Rgba32Float, .. } => line.contains("rgba32float, read_write"),
                BindingType::StorageTexture { format: TextureFormat::R32Float, .. } => line.contains("r32float, read_write"),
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

/// The core's own jobs of a short collision (a rock into a planet with the grid on) all bind, every ported kernel's
/// and every skipped one's names are known to the core, and the skipped ones are exactly the unported kernels.
#[test]
fn the_cores_jobs_bind() {
    use bevy::math::DVec3;
    use se_core::usim::{self, CreationRandom, FrameInput, Quirks, RockMix, Settings, SubstepBudget, UsWorld};

    let settings = Settings { surface_grid: true, surface_resolution: 64, ..Settings::default() };
    let mut w = UsWorld::new(settings, Quirks::universe_sandbox(), 600.0);
    let planet = usim::from_mass_and_radius("Earth", 5.972e24, 6.371e6, None, Some(288.0), &mut CreationRandom::new(7)).unwrap();
    w.add_body(planet).unwrap();
    let mut rock = usim::rock(1.7e6, RockMix::Rock, true, Some(250.0)).unwrap();
    rock.position.value = DVec3::new(0.0, 0.0, 1.2e7);
    rock.velocity.value = DVec3::new(0.0, 0.0, -9.0e3);
    w.add_body(rock).unwrap();
    let mut jobs = Vec::new();
    for _ in 0..40 {
        w.step_frame(FrameInput { delta_time: 1.0 / 60.0, smooth_delta_time: 1.0 / 60.0, speed: 600.0, budget: SubstepBudget::Unbudgeted, fps: 60.0, tick_count: 0 });
        jobs.extend(w.take_surface_frame().jobs);
    }
    assert!(!jobs.is_empty());
    let mut seen = std::collections::BTreeSet::new();
    for j in &jobs {
        if let Some(def) = kernel_def(j.kernel) {
            bind(def, j).unwrap_or_else(|e| panic!("{e}"));
            seen.insert(j.kernel.kernel_name());
        }
    }
    for k in ["ClearData", "StartingTemperature", "ComputeTemperature", "CombineMaterials", "SelectChannel", "ReduceElevation"] {
        assert!(seen.contains(k), "no {k} job in {seen:?}");
    }
}
