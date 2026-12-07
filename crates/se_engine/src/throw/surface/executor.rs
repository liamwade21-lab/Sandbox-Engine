//! Running a world's `SurfaceFrame` on its atlas set (architecture-throw.md B5): one compute pass per job (as
//! `kernels::expand` splits it), in order, the bind group from the job's constants, buffers and textures; a job's
//! swap applied only once the job has really been encoded, its `clear_after` after it; a readback's sources copied
//! into a staging buffer right after its job. A job that cannot run (a binding the kernel lacks, a seed larger than
//! any texture it could go through: a contract break) stops its world's frame there and is reported, and the bridge
//! ends that collision as the NaN safety net does. The constants and records of every job of the frame go into two
//! pooled buffers written once a frame and bound with dynamic offsets; seed uploads through a third, written in place.
//! Bind groups are cached by the textures they bind, at most [`BIND_CACHE_CAP`], the least recently used one dropped
//! past it. Nothing is made per frame once the pools have grown to the frame's size.

use std::collections::HashMap;
use std::num::NonZeroU64;

use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderDevice, RenderQueue};
use se_core::usim::surface::{Access, GpuJob, Kernel, Map};

use super::super::draw::height_map_layer;
use super::atlas::{AtlasSet, Roles, Tex, role_of};
use super::kernels::{self, Bound, Kernels, Slot};
use super::readback::{Answer, Pending, StagingPool, row_pitch};

/// The bytes a job's constants are bound with (the largest cbuffer, 64 bytes, and its 16-byte quirks block).
pub(super) const UNIFORM_WINDOW: u64 = 256;
/// The bytes a job's structured buffer is bound with: the largest record list a frame can carry (`PerObjectData` of
/// a 64×64 grid is 868 KB). The record buffer's first window is never written (wgpu makes buffers zeroed): an empty
/// buffer (US's zero-length `_RadiativeSources`, `_MaterialColors`) is bound there, so a kernel reading it anywhere in
/// the window reads 0, as D3D does past a buffer's end.
pub(super) const STORAGE_WINDOW: u64 = 1 << 20;
/// Most bind groups kept: four sets' working sets. One Earth collision uses 101 distinct groups over 400 frames, the
/// role swaps included (the test `the_bind_group_cache_holds_a_collisions_working_set`); 160 a set leaves room for
/// longer runs, and the cap gives the GPU's object count a ceiling whatever the swaps do (past it the least recently
/// used group goes).
pub(super) const BIND_CACHE_CAP: usize = 640;

/// One world's frame to run.
pub(super) struct Run<'a> {
    pub atlas: &'a AtlasSet,
    pub roles: &'a mut Roles,
    pub jobs: &'a [GpuJob],
    pub set: usize,
    pub generation: u32,
}

/// A world's frame that stopped at a job that could not run.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Failure {
    pub set: usize,
    pub generation: u32,
    pub why: String,
}

/// A growable GPU buffer, written whole once a frame.
struct Arena {
    buffer: Option<Buffer>,
    cap: u64,
    label: &'static str,
    usage: BufferUsages,
}

impl Arena {
    fn new(label: &'static str, usage: BufferUsages) -> Arena {
        Arena { buffer: None, cap: 0, label, usage }
    }

    /// Makes sure `need` bytes fit; true when a new buffer had to be made.
    fn ensure(&mut self, device: &RenderDevice, need: u64) -> bool {
        if self.buffer.is_some() && need <= self.cap {
            return false;
        }
        let cap = need.next_power_of_two().max(64 * 1024);
        self.buffer = Some(device.create_buffer(&BufferDescriptor { label: Some(self.label), size: cap, usage: self.usage, mapped_at_creation: false }));
        self.cap = cap;
        true
    }
}

/// What a texture slot binds: a texture of the job's set, or one of the 16 shipped height maps (`planet<N>_height`,
/// layer N - 1: one view each of the rocks' array, shared by every set; `InitializeElevation`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Source {
    Set(Tex),
    HeightMap(u32),
}

/// What a kernel slot binds (`None` for a buffer), given the roles now. A height map the game does not ship is a
/// contract break here: the main world has already put Unity's grey in its place (`kernels::stand_in_missing_maps`).
pub(super) fn source(slot: &Slot, bound: Bound, roles: &Roles, slots: u32) -> Result<Option<Source>, String> {
    Ok(Some(match bound {
        Bound::Buffer(_) => return Ok(None),
        Bound::Texture(Map::HeightMap(m)) => {
            Source::HeightMap(height_map_layer(m).ok_or_else(|| format!("the height map {} is not shipped", m.resource()))?)
        }
        Bound::Texture(map) => {
            let access = if matches!(slot, Slot::Storage(..)) { Access::ReadWrite } else { Access::Read };
            Source::Set(resolve(map, access, roles, slots)?)
        }
        Bound::ReadFallback => Source::Set(Tex::Black),
        Bound::StorageFallback => Source::Set(Tex::Scratch),
    }))
}

/// The 16 shipped height maps' views (one layer each of the array the rocks draw from), made once for its texture.
struct HeightViews {
    texture: TextureId,
    views: Vec<TextureView>,
}

/// The bind group cache's key: the set, the kernel and every texture it binds.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct BindKey {
    set: u64,
    kernel: Kernel,
    textures: Vec<Source>,
}

/// Where a job's data sits in the frame's buffers.
struct Plan {
    uniform: u32,
    buffers: Vec<u32>,
    /// Its seed upload's place in the upload buffer (`CopyFromArray` carries at most one once expanded).
    upload: Option<u64>,
}

/// A seed's texels laid out in the upload buffer: where, its row pitch, the texels.
struct Upload<'a> {
    at: u64,
    pitch: u64,
    width: usize,
    texels: &'a [[f32; 4]],
}

/// The executor's pools.
pub(super) struct Executor {
    uniform: Arena,
    storage: Arena,
    upload: Arena,
    bind_cache: HashMap<BindKey, (BindGroup, u64)>,
    clear_cache: HashMap<u64, BindGroup>,
    /// The shipped height maps' views, once their texture is on the GPU ([`Executor::set_height_maps`]).
    heights: Option<HeightViews>,
    /// Frames run, for the cache's least recently used order.
    tick: u64,
    pub staging: StagingPool,
}

impl Default for Executor {
    fn default() -> Self {
        Executor {
            uniform: Arena::new("usim_surface_constants", BufferUsages::UNIFORM | BufferUsages::COPY_DST),
            storage: Arena::new("usim_surface_records", BufferUsages::STORAGE | BufferUsages::COPY_DST),
            upload: Arena::new("usim_surface_upload", BufferUsages::COPY_SRC | BufferUsages::COPY_DST),
            bind_cache: HashMap::new(),
            clear_cache: HashMap::new(),
            heights: None,
            tick: 0,
            staging: StagingPool::default(),
        }
    }
}

fn align(at: u64, to: u64) -> u64 {
    at.div_ceil(to) * to
}

/// The texture a job's map is bound as, given the roles now (a seed: the first large temporary).
pub(super) fn resolve(map: Map, access: Access, roles: &Roles, slots: u32) -> Result<Tex, String> {
    if let Some(role) = role_of(map, slots) {
        return roles.0.get(role).map(|&t| Tex::Map(t)).ok_or_else(|| format!("{map:?} has no texture"));
    }
    Ok(match map {
        Map::InfluenceMap => Tex::Influence,
        Map::Normalmap => Tex::Normal,
        Map::Black => match access {
            Access::Read => Tex::Black,
            // D3D drops writes to Unity's black texture: a scratch texture takes them here.
            Access::ReadWrite => Tex::Scratch,
        },
        Map::Gray => Tex::Gray,
        Map::Seed(_) => Tex::Temp(0),
        Map::Reduction { slot, pass, .. } => {
            if slot >= 4 {
                return Err(format!("a reduction of material slot {slot}: this game has 4 slots"));
            }
            Tex::Temp(if pass % 2 == 0 { slot as usize } else { 4 + slot as usize })
        }
        other => return Err(format!("{other:?} has no texture in this game")),
    })
}

/// Where a one-seed `CopyFromArray` writes its seed straight (the seed larger than the temporaries: a one-tile grid's
/// tile is the whole atlas): the tile's first texel, when the kernel's own copy would be the same texel for texel (a
/// tile a multiple of 8 texels on both axes, the whole of it covered by the dispatch). `None` otherwise.
fn straight_copy_origin(job: &GpuJob) -> Option<[u32; 2]> {
    let [tw, th] = job.constants.tile_size();
    let g = job.constants.grid_size();
    let record = job.buffers.iter().find(|b| b.name == "dataBuffer")?.bytes.get(..4)?;
    let a = i32::from_le_bytes([record[0], record[1], record[2], record[3]]);
    let (tw, th, g) = (tw as u32, th as u32, g as i32);
    if a < 0 || g <= 0 || a >= g * g || tw == 0 || th == 0 || tw % 8 != 0 || th % 8 != 0 {
        return None;
    }
    Some([(a % g) as u32 * tw, (a / g) as u32 * th])
}

impl Executor {
    /// The 16 shipped height maps, as the array texture the rocks draw from (`draw.rs` `RockAssets::heights`, R8, one
    /// layer a map): one 2D view a layer, made the first time and again only if it is another texture (the cached bind
    /// groups naming the old views are dropped then). No texture is made or copied: the rocks' own is bound.
    pub(super) fn set_height_maps(&mut self, texture: &Texture) {
        if self.heights.as_ref().is_some_and(|h| h.texture == texture.id()) {
            return;
        }
        let views = (0..texture.depth_or_array_layers())
            .map(|layer| {
                texture.create_view(&TextureViewDescriptor {
                    label: Some("usim_surface_height_map"),
                    dimension: Some(TextureViewDimension::D2),
                    base_array_layer: layer,
                    array_layer_count: Some(1),
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        if self.heights.is_some() {
            self.bind_cache.clear();
        }
        self.heights = Some(HeightViews { texture: texture.id(), views });
    }

    /// Runs every world's frame, in order, on `encoder`; the readbacks' copies are added to `pending` (map them after
    /// the submit: `readback::map_pending`), a frame that stopped at a job that could not run to `failures`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn run(
        &mut self,
        device: &RenderDevice,
        queue: &RenderQueue,
        encoder: &mut CommandEncoder,
        kernels: &Kernels,
        runs: &mut [Run],
        pending: &mut Vec<Pending>,
        failures: &mut Vec<Failure>,
    ) {
        self.tick += 1;
        let limits = device.limits();
        let ua = u64::from(limits.min_uniform_buffer_offset_alignment).max(16);
        let sa = u64::from(limits.min_storage_buffer_offset_alignment).max(16);
        // The frame's constants and records, laid out in order (the records after the zero window), and its seeds.
        let (mut ubytes, mut sbytes) = (Vec::new(), Vec::new());
        let mut uploads: Vec<Upload> = Vec::new();
        let mut upload_end = 0u64;
        let mut plans: Vec<Vec<Plan>> = Vec::with_capacity(runs.len());
        for r in runs.iter() {
            let mut run_plans = Vec::with_capacity(r.jobs.len());
            for job in r.jobs {
                let at = align(ubytes.len() as u64, ua);
                ubytes.resize(at as usize, 0);
                ubytes.extend_from_slice(&job.constants.as_bytes());
                let mut offsets = Vec::with_capacity(job.buffers.len());
                for b in &job.buffers {
                    if b.bytes.is_empty() {
                        offsets.push(0);
                        continue;
                    }
                    let at = align(sbytes.len() as u64, sa);
                    sbytes.resize(at as usize, 0);
                    sbytes.extend_from_slice(&b.bytes);
                    offsets.push((STORAGE_WINDOW + at) as u32);
                }
                let upload = job.uploads.first().map(|up| {
                    let at = align(upload_end, 512);
                    let pitch = u64::from(row_pitch(up.size[0], 16));
                    upload_end = at + pitch * u64::from(up.size[1]);
                    uploads.push(Upload { at, pitch, width: up.size[0] as usize, texels: &up.texels });
                    at
                });
                run_plans.push(Plan { uniform: at as u32, buffers: offsets, upload });
            }
            plans.push(run_plans);
        }
        let grown = self.uniform.ensure(device, ubytes.len() as u64 + UNIFORM_WINDOW)
            | self.storage.ensure(device, STORAGE_WINDOW + sbytes.len() as u64 + STORAGE_WINDOW);
        if grown {
            self.bind_cache.clear();
        }
        if let Some(b) = &self.uniform.buffer
            && !ubytes.is_empty()
        {
            queue.write_buffer(b, 0, &ubytes);
        }
        if let Some(b) = &self.storage.buffer
            && !sbytes.is_empty()
        {
            queue.write_buffer(b, STORAGE_WINDOW, &sbytes);
        }
        if !uploads.is_empty() {
            let t0 = std::time::Instant::now();
            self.write_uploads(device, queue, &uploads, upload_end);
            bevy::log::info!("throw: surface: {} seed(s), {:.0} MB, packed in {:.1} ms", uploads.len(), upload_end as f64 / 1048576.0, t0.elapsed().as_secs_f64() * 1000.0);
        }
        for (r, run_plans) in runs.iter_mut().zip(plans) {
            for (job, plan) in r.jobs.iter().zip(run_plans) {
                if let Err(e) = self.encode(device, encoder, kernels, r, job, &plan, pending) {
                    failures.push(Failure { set: r.set, generation: r.generation, why: format!("a {} job could not run: {e}", job.kernel.kernel_name()) });
                    break;
                }
                // Swapped only now that the job that wrote them has run.
                for (a, b) in kernels::swaps_of(job) {
                    r.roles.swap(a, b, r.atlas.slots);
                }
                if let Some(map) = job.clear_after {
                    if map != Map::InfluenceMap {
                        failures.push(Failure { set: r.set, generation: r.generation, why: format!("clear_after of {map:?} has no clear in this game") });
                        break;
                    }
                    self.clear_influence(device, encoder, kernels, r.atlas);
                }
            }
        }
    }

    /// The frame's seeds packed into the upload buffer in place, each row one slice (no copy through a staging `Vec`).
    fn write_uploads(&mut self, device: &RenderDevice, queue: &RenderQueue, uploads: &[Upload], end: u64) {
        let Some(size) = NonZeroU64::new(end) else { return };
        self.upload.ensure(device, end);
        let Some(buffer) = &self.upload.buffer else { return };
        let Some(mut view) = queue.write_buffer_with(buffer, 0, size) else { return };
        for up in uploads {
            let row_bytes = up.width * 16;
            for (row, texels) in up.texels.chunks(up.width.max(1)).enumerate() {
                let at = up.at as usize + row * up.pitch as usize;
                view.slice(at..at + row_bytes).copy_from_slice(bytemuck::cast_slice(texels));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn encode(
        &mut self,
        device: &RenderDevice,
        encoder: &mut CommandEncoder,
        kernels: &Kernels,
        r: &Run,
        job: &GpuJob,
        plan: &Plan,
        pending: &mut Vec<Pending>,
    ) -> Result<(), String> {
        let def = kernels::kernel_def(job.kernel).ok_or("the game has no such kernel")?;
        let pipe = kernels.get(job.kernel).ok_or("no pipeline")?;
        let bounds = kernels::bind(def, job)?;
        if job.buffers.iter().any(|b| b.bytes.len() as u64 > STORAGE_WINDOW) {
            return Err(format!("a buffer of more than {STORAGE_WINDOW} bytes"));
        }
        if job.uploads.len() > 1 {
            return Err(format!("{} seeds in one job (expand gives one each)", job.uploads.len()));
        }
        let mut dispatch = true;
        if let (Some(up), Some(at)) = (job.uploads.first(), plan.upload) {
            let buffer = self.upload.buffer.as_ref().ok_or("no upload buffer")?;
            let temp = r.atlas.texture(Tex::Temp(0));
            let (dest, origin) = if up.size[0] <= temp.size[0] && up.size[1] <= temp.size[1] {
                (temp, [0, 0])
            } else {
                // Larger than any temporary: written straight over its tile when that is what the kernel would do.
                let target = job.textures.iter().find(|t| t.name == "target").ok_or("a seed with no target")?;
                let origin = straight_copy_origin(job).filter(|_| up.size == [job.constants.tile_size()[0] as u32, job.constants.tile_size()[1] as u32]);
                let origin = origin.ok_or_else(|| format!("a seed of {:?} larger than its temporary {:?}", up.size, temp.size))?;
                dispatch = false;
                (r.atlas.texture(resolve(target.map, Access::ReadWrite, r.roles, r.atlas.slots)?), origin)
            };
            encoder.copy_buffer_to_texture(
                TexelCopyBufferInfo { buffer, layout: TexelCopyBufferLayout { offset: at, bytes_per_row: Some(row_pitch(up.size[0], 16)), rows_per_image: Some(up.size[1]) } },
                TexelCopyTextureInfo { texture: &dest.texture, mip_level: 0, origin: Origin3d { x: origin[0], y: origin[1], z: 0 }, aspect: TextureAspect::All },
                Extent3d { width: up.size[0], height: up.size[1], depth_or_array_layers: 1 },
            );
        }
        if dispatch {
            let mut textures = Vec::new();
            let mut offsets = vec![plan.uniform];
            for (slot, &b) in def.slots.iter().zip(&bounds) {
                match (source(slot, b, r.roles, r.atlas.slots)?, b) {
                    (Some(s), _) => textures.push(s),
                    (None, Bound::Buffer(i)) => offsets.push(plan.buffers[i]),
                    (None, _) => {}
                }
            }
            let key = BindKey { set: r.atlas.uid, kernel: job.kernel, textures };
            let tick = self.tick;
            if let Some(entry) = self.bind_cache.get_mut(&key) {
                entry.1 = tick;
            } else {
                if self.bind_cache.len() >= BIND_CACHE_CAP
                    && let Some(oldest) = self.bind_cache.iter().min_by_key(|(_, (_, t))| *t).map(|(k, _)| k.clone())
                {
                    self.bind_cache.remove(&oldest);
                }
                let group = self.make_group(device, pipe, def, &key.textures, r.atlas)?;
                self.bind_cache.insert(key.clone(), (group, tick));
            }
            let group = &self.bind_cache[&key].0;
            let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some(job.kernel.kernel_name()), timestamp_writes: None });
            pass.set_pipeline(&pipe.pipeline);
            pass.set_bind_group(0, &**group, &offsets);
            pass.dispatch_workgroups(job.groups[0], job.groups[1], job.groups[2]);
        }
        if let Some(req) = job.readback.as_ref() {
            let mut textures = Vec::with_capacity(req.sources.len());
            for &map in &req.sources {
                textures.push(r.atlas.texture(resolve(map, Access::Read, r.roles, r.atlas.slots)?));
            }
            let pitch = row_pitch(req.size[0], 16);
            let image = u64::from(pitch) * u64::from(req.size[1]);
            let staging = self.staging.take(device, image * textures.len() as u64);
            let buffer = &self.staging.buffers[staging].buffer;
            for (k, t) in textures.iter().enumerate() {
                encoder.copy_texture_to_buffer(
                    TexelCopyTextureInfo { texture: &t.texture, mip_level: 0, origin: Origin3d::ZERO, aspect: TextureAspect::All },
                    TexelCopyBufferInfo {
                        buffer,
                        layout: TexelCopyBufferLayout { offset: image * k as u64, bytes_per_row: Some(pitch), rows_per_image: Some(req.size[1]) },
                    },
                    Extent3d { width: req.size[0], height: req.size[1], depth_or_array_layers: 1 },
                );
            }
            pending.push(Pending {
                staging,
                answer: Answer::Readback { set: r.set, generation: r.generation, id: req.id },
                width: req.size[0],
                height: req.size[1],
                images: textures.len() as u32,
                row_pitch: pitch,
            });
        }
        Ok(())
    }

    fn make_group(&self, device: &RenderDevice, pipe: &kernels::Pipe, def: &kernels::KernelDef, textures: &[Source], atlas: &AtlasSet) -> Result<BindGroup, String> {
        let uniform = self.uniform.buffer.as_ref().ok_or("no constants buffer")?;
        let storage = self.storage.buffer.as_ref().ok_or("no records buffer")?;
        let mut entries = vec![BindGroupEntry {
            binding: 0,
            resource: BindingResource::Buffer(BufferBinding { buffer: uniform, offset: 0, size: NonZeroU64::new(UNIFORM_WINDOW) }),
        }];
        let mut tex = textures.iter();
        for (k, slot) in def.slots.iter().enumerate() {
            let resource = match slot {
                Slot::Buffer(_) => BindingResource::Buffer(BufferBinding { buffer: storage, offset: 0, size: NonZeroU64::new(STORAGE_WINDOW) }),
                _ => BindingResource::TextureView(match *tex.next().ok_or("too few textures")? {
                    Source::Set(t) => &atlas.texture(t).view,
                    Source::HeightMap(layer) => {
                        let heights = self.heights.as_ref().ok_or("the height maps are not loaded")?;
                        heights.views.get(layer as usize).ok_or_else(|| format!("no height map layer {layer}"))?
                    }
                }),
            };
            entries.push(BindGroupEntry { binding: k as u32 + 1, resource });
        }
        if def.sampler {
            entries.push(BindGroupEntry { binding: def.slots.len() as u32 + 1, resource: BindingResource::Sampler(&atlas.sampler) });
        }
        Ok(device.create_bind_group(def.file, &pipe.layout, &entries))
    }

    /// `clear_after` of the influence map: zeros over the whole map.
    fn clear_influence(&mut self, device: &RenderDevice, encoder: &mut CommandEncoder, kernels: &Kernels, atlas: &AtlasSet) {
        let group = self.clear_cache.entry(atlas.uid).or_insert_with(|| {
            device.create_bind_group(
                "usim_surface_clear",
                &kernels.clear.layout,
                &[BindGroupEntry { binding: 0, resource: BindingResource::TextureView(&atlas.influence.view) }],
            )
        });
        let [w, h] = atlas.influence.size;
        let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some("usim_surface_clear"), timestamp_writes: None });
        pass.set_pipeline(&kernels.clear.pipeline);
        pass.set_bind_group(0, &**group, &[]);
        pass.dispatch_workgroups(w.div_ceil(8), h.div_ceil(8), 1);
    }

    /// The bind groups kept now (for `throw state` and the GPU object checks).
    pub(super) fn cached_groups(&self) -> usize {
        self.bind_cache.len() + self.clear_cache.len()
    }

    /// `throw surface dump`: `map`'s region `origin`, `size` copied for writing to `path` once mapped.
    pub(super) fn dump(
        &mut self,
        device: &RenderDevice,
        encoder: &mut CommandEncoder,
        atlas: &AtlasSet,
        roles: &Roles,
        (origin, size, map): ([u32; 2], [u32; 2], Map),
        path: std::path::PathBuf,
        pending: &mut Vec<Pending>,
    ) {
        let Some(&t) = super::atlas::role_of(map, atlas.slots).and_then(|r| roles.0.get(r)) else { return };
        let pitch = row_pitch(size[0], 16);
        let staging = self.staging.take(device, u64::from(pitch) * u64::from(size[1]));
        encoder.copy_texture_to_buffer(
            TexelCopyTextureInfo {
                texture: &atlas.texture(Tex::Map(t)).texture,
                mip_level: 0,
                origin: Origin3d { x: origin[0], y: origin[1], z: 0 },
                aspect: TextureAspect::All,
            },
            TexelCopyBufferInfo {
                buffer: &self.staging.buffers[staging].buffer,
                layout: TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(pitch), rows_per_image: Some(size[1]) },
            },
            Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        );
        pending.push(Pending { staging, answer: Answer::Dump(path), width: size[0], height: size[1], images: 1, row_pitch: pitch });
    }
}

#[cfg(test)]
mod tests {
    use se_core::usim::surface::{Constants, GridConstants, ReadbackId};

    use super::*;

    #[test]
    fn maps_resolve_to_the_textures_playing_them() {
        let mut roles = Roles::identity(4);
        roles.swap(Map::Datamap, Map::TempSurface, 4);
        assert_eq!(resolve(Map::Datamap, Access::Read, &roles, 4), Ok(Tex::Map(1)));
        assert_eq!(resolve(Map::TempSurface, Access::ReadWrite, &roles, 4), Ok(Tex::Map(0)));
        assert_eq!(resolve(Map::Material(2), Access::ReadWrite, &roles, 4), Ok(Tex::Map(7)));
        assert_eq!(resolve(Map::InfluenceMap, Access::ReadWrite, &roles, 4), Ok(Tex::Influence));
        // The phase colours are the last two roles and swap as the others do; the normal map has its own texture.
        assert_eq!(resolve(Map::PhaseColors, Access::Read, &roles, 4), Ok(Tex::Map(9)));
        roles.swap(Map::PhaseColors, Map::PhaseColorsTemp, 4);
        assert_eq!(resolve(Map::PhaseColorsTemp, Access::ReadWrite, &roles, 4), Ok(Tex::Map(9)));
        assert_eq!(resolve(Map::Normalmap, Access::ReadWrite, &roles, 4), Ok(Tex::Normal));
        // Unity's black texture: read as zeros; written into a scratch texture (US's writes there are dropped).
        assert_eq!(resolve(Map::Black, Access::Read, &roles, 4), Ok(Tex::Black));
        assert_eq!(resolve(Map::Black, Access::ReadWrite, &roles, 4), Ok(Tex::Scratch));
        // A seed goes through the first large temporary; reductions alternate large (even passes) and small.
        assert_eq!(resolve(Map::Seed(9), Access::Read, &roles, 4), Ok(Tex::Temp(0)));
        let red = |slot, pass| Map::Reduction { readback: ReadbackId(1), slot, pass };
        assert_eq!(resolve(red(2, 0), Access::ReadWrite, &roles, 4), Ok(Tex::Temp(2)));
        assert_eq!(resolve(red(2, 1), Access::ReadWrite, &roles, 4), Ok(Tex::Temp(6)));
        assert_eq!(resolve(red(0, 4), Access::Read, &roles, 4), Ok(Tex::Temp(0)));
        assert!(resolve(red(4, 0), Access::Read, &roles, 4).is_err());
        assert!(resolve(Map::Material(4), Access::Read, &roles, 4).is_err());
    }

    #[test]
    fn a_one_tile_seed_is_copied_over_its_tile() {
        let job = |g: f32, ts: [f32; 2], a: i32| {
            let c = Constants::Grid(GridConstants { grid_size: g, tile_size: ts, quirks: 0 });
            let mut j = GpuJob {
                kernel: Kernel::CopyFromArray,
                constants: c,
                buffers: Vec::new(),
                textures: Vec::new(),
                groups: [1, 1, 1],
                uploads: Vec::new(),
                swap_after: None,
                clear_after: None,
                readback: None,
                render_only: false,
            };
            let mut record = a.to_le_bytes().to_vec();
            record.extend_from_slice(&0i32.to_le_bytes());
            j.buffers.push(se_core::usim::surface::BufferBinding { name: "dataBuffer", bytes: record });
            j
        };
        assert_eq!(straight_copy_origin(&job(1.0, [512.0, 256.0], 0)), Some([0, 0]));
        assert_eq!(straight_copy_origin(&job(2.0, [256.0, 128.0], 3)), Some([256, 128]));
        // A tile the dispatch would run past (4 rows: SI §7) or an index outside the grid: not copied straight.
        assert_eq!(straight_copy_origin(&job(64.0, [8.0, 4.0], 0)), None);
        assert_eq!(straight_copy_origin(&job(1.0, [512.0, 256.0], 1)), None);
    }
}
