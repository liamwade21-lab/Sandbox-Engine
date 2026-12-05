//! The kernels (architecture-throw.md B5): which WESL file and entry point each ported `Kernel` runs, its bindings
//! (named as the core's jobs name them, in the shader's binding order after the constants at binding 0), the shader
//! text composed from its imports, and the pipelines. In the game they are queued on Bevy's pipeline cache at start-up
//! (a shader error surfaces there, as `terrain_gen.rs` handles it); the self-test and the GPU tests make them directly
//! on their device. A kernel with no entry here is skipped by the executor (task P5c ports the rest).

use std::collections::HashMap;
use bevy::render::render_resource::*;
use bevy::render::renderer::RenderDevice;
use se_core::usim::surface::{Access, GpuJob, Kernel, Map};

/// Where the kernels' sources sit under the game's assets.
pub(super) const SHADER_DIR: &str = "shaders/usim/surface";

/// A storage texture's format: the atlas maps are RGBA32F, the influence map R32F.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Format {
    Rgba,
    R,
}

impl Format {
    pub(super) fn texture_format(self) -> TextureFormat {
        match self {
            Format::Rgba => TextureFormat::Rgba32Float,
            Format::R => TextureFormat::R32Float,
        }
    }
}

/// One binding after the constants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Slot {
    /// A structured buffer (read-only storage, bound with a dynamic offset into the frame's arena).
    Buffer(&'static str),
    /// A `t` texture read with `textureLoad`.
    Read(&'static str),
    /// A `t` texture sampled with the kernel's linear repeat sampler (the last binding).
    Filtered(&'static str),
    /// A `u` texture, read-write in place.
    Storage(&'static str, Format),
}

impl Slot {
    fn name(self) -> &'static str {
        match self {
            Slot::Buffer(n) | Slot::Read(n) | Slot::Filtered(n) | Slot::Storage(n, _) => n,
        }
    }
}

/// A ported kernel.
#[derive(Debug)]
pub(super) struct KernelDef {
    pub file: &'static str,
    pub entry: &'static str,
    pub slots: &'static [Slot],
    pub sampler: bool,
}

use Format::{R, Rgba};
use Slot::{Buffer, Filtered, Read, Storage};

const MAPS4: [Slot; 4] = [Storage("map0", Rgba), Storage("map1", Rgba), Storage("map2", Rgba), Storage("map3", Rgba)];

const fn def(file: &'static str, entry: &'static str, slots: &'static [Slot]) -> KernelDef {
    KernelDef { file, entry, slots, sampler: false }
}

static CLEAR_DATA: KernelDef = def("clear_data.wesl", "main", &[Buffer("indexBuffer"), MAPS4[0], MAPS4[1], MAPS4[2], MAPS4[3]]);
static REORDER: KernelDef =
    def("reorder.wesl", "main", &[Read("source"), Buffer("dataBuffer"), Buffer("indexBuffer"), Storage("target", Rgba)]);
static INITIALIZE_ELEVATION: KernelDef = KernelDef {
    file: "initialize_elevation.wesl",
    entry: "main",
    slots: &[Filtered("heightmap1"), Filtered("heightmap2"), Buffer("dataBuffer"), Storage("target", Rgba)],
    sampler: true,
};
static COPY_FROM_ARRAY: KernelDef = def(
    "copy_from_array.wesl",
    "main",
    &[
        Read("texture0"),
        Read("texture1"),
        Read("texture2"),
        Read("texture3"),
        Read("texture4"),
        Buffer("dataBuffer"),
        Storage("target", Rgba),
    ],
);
static IMPACT_AREA: KernelDef =
    def("impact_area.wesl", "main", &[Buffer("indexBuffer"), Buffer("dataBuffer"), Storage("datamap", Rgba)]);
static IMPACT_INFLUENCE: KernelDef =
    def("impact_influence.wesl", "main", &[Buffer("indexBuffer"), Buffer("dataBuffer"), Storage("influenceMap", R)]);
static HEAT_AREA: KernelDef = def("heat_area.wesl", "main", &[Buffer("indexBuffer"), Buffer("dataBuffer"), Storage("datamap", Rgba)]);
static COMBINE_MATERIALS: KernelDef = def(
    "combine_materials.wesl",
    "main",
    &[Buffer("indexBuffer"), MAPS4[0], MAPS4[1], MAPS4[2], MAPS4[3], Storage("target", Rgba)],
);
static REDUCE_ELEVATION: KernelDef = def("reduce_elevation.wesl", "main", &[Read("source"), Storage("target", Rgba)]);
static REDUCE_ELEVATION_SECOND: KernelDef = def("reduce_elevation.wesl", "second_pass", &[Read("source"), Storage("target", Rgba)]);
static REDUCE_MATERIAL_SUMS: KernelDef = def(
    "reduce_material_sums.wesl",
    "main",
    &[
        Read("source"),
        Read("source1"),
        Read("source2"),
        Read("source3"),
        Storage("target", Rgba),
        Storage("target1", Rgba),
        Storage("target2", Rgba),
        Storage("target3", Rgba),
    ],
);
static SELECT_CHANNEL: KernelDef =
    def("reduce_select_channel.wesl", "main", &[Read("source"), Buffer("perObjectData"), Storage("target", Rgba)]);
static COMPUTE_REDUCTION: KernelDef = def("reduce_compute_reduction.wesl", "main", &[Read("source"), Storage("target", Rgba)]);
static SEA_LEVEL_CURVE: KernelDef = def("reduce_sea_level_curve.wesl", "main", &[Read("source"), Storage("target", Rgba)]);
static SEA_LEVEL_SUM: KernelDef =
    def("reduce_sea_level_curve.wesl", "compute_sum_reduction", &[Read("source"), Storage("target", Rgba)]);
static STARTING_TEMPERATURE: KernelDef =
    def("starting_temperature.wesl", "main", &[Buffer("dataBuffer"), Storage("target", Rgba)]);
static COMPUTE_TEMPERATURE: KernelDef = def(
    "compute_temperature.wesl",
    "main",
    &[
        Buffer("_RadiativeSources"),
        Buffer("perObjectData"),
        Buffer("perObjectTransform"),
        Buffer("indexBuffer"),
        Read("source"),
        Storage("target", Rgba),
    ],
);
static STEADY_STATE: KernelDef = def(
    "steady_state_temperature.wesl",
    "main",
    &[
        Buffer("dataBuffer"),
        Buffer("_RadiativeSources"),
        Buffer("perObjectData"),
        Buffer("perObjectTransform"),
        Storage("target", Rgba),
    ],
);
static CHANGE_TEMPERATURE: KernelDef = def(
    "change_temperature.wesl",
    "main",
    &[Buffer("seaLvlTmpBuffer"), Buffer("dataBuffer"), Buffer("perObjectData"), Storage("datamap", Rgba)],
);

/// Ours: a job's `clear_after` of the influence map (`clear_map.wesl`; its map is binding 0, no constants).
pub(super) static CLEAR_MAP: KernelDef = def("clear_map.wesl", "main", &[Storage("map", R)]);

/// The kernels this task ports, in no particular order.
pub(super) const PORTED: [Kernel; 19] = [
    Kernel::ClearData,
    Kernel::Reorder,
    Kernel::InitializeElevation,
    Kernel::CopyFromArray,
    Kernel::ImpactArea,
    Kernel::ImpactInfluence,
    Kernel::HeatArea,
    Kernel::CombineMaterials,
    Kernel::ReduceElevation,
    Kernel::ReduceElevationSecondPass,
    Kernel::ReduceMaterialSums,
    Kernel::ReduceTemperatureSelectChannel,
    Kernel::ReduceTemperatureComputeReduction,
    Kernel::ReduceSeaLevelCurve,
    Kernel::ReduceSeaLevelCurveComputeSumReduction,
    Kernel::StartingTemperature,
    Kernel::ComputeTemperature,
    Kernel::SteadyStateTemperature,
    Kernel::ChangeTemperature,
];

/// A ported kernel's definition; `None` for a kernel the executor skips.
pub(super) fn kernel_def(kernel: Kernel) -> Option<&'static KernelDef> {
    Some(match kernel {
        Kernel::ClearData => &CLEAR_DATA,
        Kernel::Reorder => &REORDER,
        Kernel::InitializeElevation => &INITIALIZE_ELEVATION,
        Kernel::CopyFromArray => &COPY_FROM_ARRAY,
        Kernel::ImpactArea => &IMPACT_AREA,
        Kernel::ImpactInfluence => &IMPACT_INFLUENCE,
        Kernel::HeatArea => &HEAT_AREA,
        Kernel::CombineMaterials => &COMBINE_MATERIALS,
        Kernel::ReduceElevation => &REDUCE_ELEVATION,
        Kernel::ReduceElevationSecondPass => &REDUCE_ELEVATION_SECOND,
        Kernel::ReduceMaterialSums => &REDUCE_MATERIAL_SUMS,
        Kernel::ReduceTemperatureSelectChannel => &SELECT_CHANNEL,
        Kernel::ReduceTemperatureComputeReduction => &COMPUTE_REDUCTION,
        Kernel::ReduceSeaLevelCurve => &SEA_LEVEL_CURVE,
        Kernel::ReduceSeaLevelCurveComputeSumReduction => &SEA_LEVEL_SUM,
        Kernel::StartingTemperature => &STARTING_TEMPERATURE,
        Kernel::ComputeTemperature => &COMPUTE_TEMPERATURE,
        Kernel::SteadyStateTemperature => &STEADY_STATE,
        Kernel::ChangeTemperature => &CHANGE_TEMPERATURE,
        _ => return None,
    })
}

/// What one slot of a job is bound to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Bound {
    /// The job's buffer at this index.
    Buffer(usize),
    /// A map the job names.
    Texture(Map),
    /// A read slot the job leaves out (a part-filled reduction batch): the black texture.
    ReadFallback,
    /// A write slot the job leaves out: a scratch texture whose writes nothing reads.
    StorageFallback,
}

/// The job's buffers and textures in the kernel's binding order. Fails when the job names a binding the kernel does not
/// have, binds one with the other access, or leaves out a buffer (a contract break: the job is not run).
pub(super) fn bind(def: &KernelDef, job: &GpuJob) -> Result<Vec<Bound>, String> {
    for b in &job.buffers {
        if !def.slots.contains(&Slot::Buffer(b.name)) {
            return Err(format!("{:?}: no buffer binding {}", job.kernel, b.name));
        }
    }
    for t in &job.textures {
        let slot = def.slots.iter().find(|s| s.name() == t.name && !matches!(s, Slot::Buffer(_)));
        match (slot, t.access) {
            (Some(Slot::Read(_) | Slot::Filtered(_)), Access::Read) | (Some(Slot::Storage(..)), Access::ReadWrite) => {}
            _ => return Err(format!("{:?}: no {:?} texture binding {}", job.kernel, t.access, t.name)),
        }
    }
    def.slots
        .iter()
        .map(|s| match *s {
            Slot::Buffer(n) => job
                .buffers
                .iter()
                .position(|b| b.name == n)
                .map(Bound::Buffer)
                .ok_or_else(|| format!("{:?}: the job has no buffer {n}", job.kernel)),
            Slot::Read(n) | Slot::Filtered(n) => Ok(job.textures.iter().find(|t| t.name == n).map_or(Bound::ReadFallback, |t| Bound::Texture(t.map))),
            Slot::Storage(n, _) => Ok(job.textures.iter().find(|t| t.name == n).map_or(Bound::StorageFallback, |t| Bound::Texture(t.map))),
        })
        .collect()
}

/// The bind group layout of a kernel: binding 0 the constants (a uniform with a dynamic offset), then its slots, then
/// its sampler. `CLEAR_MAP` has no constants: its map is binding 0.
pub(super) fn layout_entries(def: &KernelDef) -> Vec<BindGroupLayoutEntry> {
    let constants = !std::ptr::eq(def, &CLEAR_MAP);
    let mut entries = Vec::new();
    let entry = |binding: u32, ty: BindingType| BindGroupLayoutEntry { binding, visibility: ShaderStages::COMPUTE, ty, count: None };
    if constants {
        entries.push(entry(0, BindingType::Buffer { ty: BufferBindingType::Uniform, has_dynamic_offset: true, min_binding_size: None }));
    }
    for (k, slot) in def.slots.iter().enumerate() {
        let binding = k as u32 + u32::from(constants);
        let ty = match *slot {
            Slot::Buffer(_) => BindingType::Buffer {
                ty: BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: true,
                min_binding_size: None,
            },
            Slot::Read(_) => BindingType::Texture {
                sample_type: TextureSampleType::Float { filterable: false },
                view_dimension: TextureViewDimension::D2,
                multisampled: false,
            },
            Slot::Filtered(_) => BindingType::Texture {
                sample_type: TextureSampleType::Float { filterable: true },
                view_dimension: TextureViewDimension::D2,
                multisampled: false,
            },
            Slot::Storage(_, f) => BindingType::StorageTexture {
                access: StorageTextureAccess::ReadWrite,
                format: f.texture_format(),
                view_dimension: TextureViewDimension::D2,
            },
        };
        entries.push(entry(binding, ty));
    }
    if def.sampler {
        entries.push(entry(def.slots.len() as u32 + 1, BindingType::Sampler(SamplerBindingType::Filtering)));
    }
    entries
}

/// A kernel's shader as one WGSL text: its file without its `import super::NAME::{..};` statements, then each imported
/// file once (WGSL's declarations are order-free; the imported files import nothing).
pub(super) fn compose(read: &dyn Fn(&str) -> Result<String, String>, file: &str) -> Result<String, String> {
    let text = read(file)?;
    let mut body = String::with_capacity(text.len());
    let mut modules: Vec<String> = Vec::new();
    let mut rest = text.as_str();
    while let Some(at) = rest.find("import super::") {
        let line_start = rest[..at].rfind('\n').map_or(0, |n| n + 1);
        if !rest[line_start..at].trim().is_empty() {
            body.push_str(&rest[..at + 1]);
            rest = &rest[at + 1..];
            continue;
        }
        body.push_str(&rest[..at]);
        let end = rest[at..].find(';').ok_or_else(|| format!("{file}: an import without ';'"))? + at;
        let module = rest[at + "import super::".len()..end].split("::").next().unwrap_or("").trim().to_string();
        if module.is_empty() {
            return Err(format!("{file}: an import names no module"));
        }
        if !modules.contains(&module) {
            modules.push(module);
        }
        rest = &rest[end + 1..];
    }
    body.push_str(rest);
    for m in modules {
        body.push('\n');
        body.push_str(&read(&format!("{m}.wesl"))?);
    }
    Ok(body)
}

/// Reads a kernel source from the game's assets (`config::asset_file`).
pub(super) fn read_asset(file: &str) -> Result<String, String> {
    let rel = std::path::Path::new(SHADER_DIR).join(file);
    let path = crate::config::asset_file(&rel).ok_or_else(|| format!("{} not found in the assets", rel.display()))?;
    std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Every definition the game makes a pipeline of: the ported kernels and `CLEAR_MAP`.
pub(super) fn all_defs() -> Vec<(Option<Kernel>, &'static KernelDef)> {
    let mut defs: Vec<(Option<Kernel>, &'static KernelDef)> =
        PORTED.iter().map(|&k| (Some(k), kernel_def(k).expect("a ported kernel has a definition"))).collect();
    defs.push((None, &CLEAR_MAP));
    defs
}

/// One kernel's pipeline and bind group layout.
#[derive(Clone)]
pub(super) struct Pipe {
    pub pipeline: ComputePipeline,
    pub layout: BindGroupLayout,
}

/// Every kernel's pipeline, ready to dispatch.
#[derive(Clone)]
pub(super) struct Kernels {
    pub pipes: HashMap<Kernel, Pipe>,
    pub clear: Pipe,
}

impl Kernels {
    pub(super) fn get(&self, kernel: Kernel) -> Option<&Pipe> {
        self.pipes.get(&kernel)
    }
}

/// The pipelines made straight on a device (the self-test, the GPU tests). A shader error is wgpu's (on a device of
/// Bevy's it stops the renderer: the game makes them this way only after the pipeline cache built every one).
pub(super) fn build_direct(device: &RenderDevice, read: &dyn Fn(&str) -> Result<String, String>) -> Result<Kernels, String> {
    let mut pipes = HashMap::new();
    let mut clear = None;
    for (kernel, d) in all_defs() {
        let source = compose(read, d.file)?;
        let module = device.wgpu_device().create_shader_module(ShaderModuleDescriptor {
            label: Some(d.file),
            source: ShaderSource::Wgsl(source.into()),
        });
        let layout = device.create_bind_group_layout(d.file, &layout_entries(d));
        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some(d.file),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&RawComputePipelineDescriptor {
            label: Some(d.entry),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some(d.entry),
            compilation_options: PipelineCompilationOptions::default(),
            cache: None,
        });
        let pipe = Pipe { pipeline, layout };
        match kernel {
            Some(k) => {
                pipes.insert(k, pipe);
            }
            None => clear = Some(pipe),
        }
    }
    Ok(Kernels { pipes, clear: clear.ok_or("no clear kernel")? })
}

#[cfg(test)]
mod tests;
