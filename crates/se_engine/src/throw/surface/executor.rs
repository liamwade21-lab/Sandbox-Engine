//! Running a world's `SurfaceFrame` on its atlas set (architecture-throw.md B5): one compute pass per job, in order, the
//! bind group from the job's constants, buffers and textures; a job's `clear_after` applied even when its kernel is
//! skipped (not ported yet), its `swap_after` only when the kernel ran (a skipped ping-pong kernel is left as the
//! identity: swapping without it would hand the map tempSurface's stale texels); a readback's sources copied into a
//! staging buffer right after its job, but for the kinds the game leaves unanswered ([`ANSWERED`]). The constants and records of every job of the frame go into two pooled buffers
//! written once a frame and bound with dynamic offsets; seed uploads through a third. Bind groups are cached by the
//! textures they bind. Nothing is made per frame once the pools have grown to the frame's size.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::num::NonZeroU64;

use bevy::prelude::*;
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderDevice, RenderQueue};
use se_core::usim::surface::{Access, GpuJob, Kernel, Map, ReadbackKind};

use super::atlas::{AtlasSet, Roles, Tex, role_of};
use super::kernels::{self, Bound, Kernels, Slot};
use super::readback::{Answer, Pending, StagingPool, row_pitch};

/// The bytes a job's constants are bound with (the largest cbuffer, 64 bytes, and its 16-byte quirks block).
pub(super) const UNIFORM_WINDOW: u64 = 256;
/// The bytes a job's structured buffer is bound with: the largest record list a frame can carry (`PerObjectData` of
/// a 64×64 grid is 868 KB).
pub(super) const STORAGE_WINDOW: u64 = 1 << 20;
/// Zero bytes at the start of the record buffer: an empty buffer (US's zero-length `_RadiativeSources`) is bound
/// there, so a kernel reading it out of range reads 0, as D3D does.
const ZERO_HEAD: u64 = 256;

/// One world's frame to run.
pub(super) struct Run<'a> {
    pub atlas: &'a AtlasSet,
    pub roles: &'a mut Roles,
    pub jobs: &'a [GpuJob],
    pub set: usize,
    pub generation: u32,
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

/// The bind group cache's key: the set, the kernel and every texture it binds.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct BindKey {
    set: u64,
    kernel: Kernel,
    textures: Vec<Tex>,
}

/// Where a job's data sits in the frame's buffers.
struct Plan {
    uniform: u32,
    buffers: Vec<u32>,
    upload: u64,
}

/// The executor's pools.
pub(super) struct Executor {
    uniform: Arena,
    storage: Arena,
    upload: Arena,
    bind_cache: HashMap<BindKey, BindGroup>,
    clear_cache: HashMap<u64, BindGroup>,
    pub staging: StagingPool,
    /// Problems logged once each.
    warned: HashSet<String>,
    /// Jobs skipped this frame, by kernel (their kernel is not ported, or the job could not be bound).
    pub skipped: BTreeMap<&'static str, u64>,
}

impl Default for Executor {
    fn default() -> Self {
        Executor {
            uniform: Arena::new("usim_surface_constants", BufferUsages::UNIFORM | BufferUsages::COPY_DST),
            storage: Arena::new("usim_surface_records", BufferUsages::STORAGE | BufferUsages::COPY_DST),
            upload: Arena::new("usim_surface_upload", BufferUsages::COPY_SRC | BufferUsages::COPY_DST),
            bind_cache: HashMap::new(),
            clear_cache: HashMap::new(),
            staging: StagingPool::default(),
            warned: HashSet::new(),
            skipped: BTreeMap::new(),
        }
    }
}

/// Whether a job's `swap_after` is applied: only for a kernel this game runs (a skipped one leaves the map as it was).
/// The main world keeps the same bookkeeping (`mod.rs` `after_step`).
pub(super) fn swaps(kernel: Kernel) -> bool {
    kernels::kernel_def(kernel).is_some()
}

/// Whether the game answers a readback kind. Not the material sums until the kernels that fill the material maps are
/// ported (P5c: `ChangeSeaLevel`, `ChangeMaterialVolume`, `MaterialTransfer`, ...): the core sets a body's tracked
/// bucket masses to the measured sums, so an answer from the still-empty maps would change the planet's composition,
/// mass and radius. Left unanswered, the core keeps that kind's request in flight and the body as it is (the
/// contract: "a request never answered blocks its kind").
pub(super) fn answered(kind: ReadbackKind) -> bool {
    kind != ReadbackKind::MaterialSums
}

fn align(at: u64, to: u64) -> u64 {
    at.div_ceil(to) * to
}

/// The texture a job's map is bound as, given the roles now and the job's seed uploads (`Tex::Temp(k)` for its k-th).
pub(super) fn resolve(map: Map, access: Access, roles: &Roles, slots: u32, uploads: &[Map]) -> Result<Tex, String> {
    if let Some(role) = role_of(map, slots) {
        return roles.0.get(role).map(|&t| Tex::Map(t)).ok_or_else(|| format!("{map:?} has no texture"));
    }
    Ok(match map {
        Map::InfluenceMap => Tex::Influence,
        Map::Black => match access {
            Access::Read => Tex::Black,
            // D3D drops writes to Unity's black texture: a scratch texture takes them here.
            Access::ReadWrite => Tex::Scratch,
        },
        Map::Gray => Tex::Gray,
        Map::Seed(_) => Tex::Temp(uploads.iter().position(|&m| m == map).ok_or("a seed the job does not upload")?),
        Map::Reduction { slot, pass, .. } => {
            if slot >= 4 {
                return Err(format!("a reduction of material slot {slot}: this game has 4 slots"));
            }
            Tex::Temp(if pass % 2 == 0 { slot as usize } else { 4 + slot as usize })
        }
        other => return Err(format!("{other:?} is not made by this game yet")),
    })
}

impl Executor {
    fn warn_once(&mut self, what: String) {
        if self.warned.insert(what.clone()) {
            warn!("throw: surface: {what}");
        }
    }

    /// Runs every world's frame, in order, on `encoder`; the readbacks' copies are added to `pending` (map them after
    /// the submit: `readback::map_pending`).
    pub(super) fn run(
        &mut self,
        device: &RenderDevice,
        queue: &RenderQueue,
        encoder: &mut CommandEncoder,
        kernels: &Kernels,
        runs: &mut [Run],
        pending: &mut Vec<Pending>,
    ) {
        let limits = device.limits();
        let ua = u64::from(limits.min_uniform_buffer_offset_alignment).max(16);
        let sa = u64::from(limits.min_storage_buffer_offset_alignment).max(16);
        // The frame's constants, records and uploads, laid out in order.
        let (mut ubytes, mut sbytes, mut upbytes) = (Vec::new(), vec![0u8; ZERO_HEAD as usize], Vec::new());
        let mut plans: Vec<Vec<Option<Plan>>> = Vec::with_capacity(runs.len());
        for r in runs.iter() {
            let mut run_plans = Vec::with_capacity(r.jobs.len());
            for job in r.jobs {
                if kernels::kernel_def(job.kernel).is_none() {
                    run_plans.push(None);
                    continue;
                }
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
                    offsets.push(at as u32);
                }
                let upload = align(upbytes.len() as u64, 512);
                for up in &job.uploads {
                    upbytes.resize(align(upbytes.len() as u64, 512) as usize, 0);
                    let pitch = row_pitch(up.size[0], 16) as usize;
                    let start = upbytes.len();
                    upbytes.resize(start + pitch * up.size[1] as usize, 0);
                    for (row, texels) in up.texels.chunks(up.size[0] as usize).enumerate() {
                        let at = start + row * pitch;
                        for (k, t) in texels.iter().enumerate() {
                            for (c, v) in t.iter().enumerate() {
                                upbytes[at + k * 16 + c * 4..at + k * 16 + c * 4 + 4].copy_from_slice(&v.to_le_bytes());
                            }
                        }
                    }
                }
                run_plans.push(Some(Plan { uniform: at as u32, buffers: offsets, upload }));
            }
            plans.push(run_plans);
        }
        let grown = self.uniform.ensure(device, ubytes.len() as u64 + UNIFORM_WINDOW)
            | self.storage.ensure(device, sbytes.len() as u64 + STORAGE_WINDOW);
        if grown {
            self.bind_cache.clear();
        }
        if !upbytes.is_empty() {
            self.upload.ensure(device, upbytes.len() as u64);
        }
        if let Some(b) = &self.uniform.buffer
            && !ubytes.is_empty()
        {
            queue.write_buffer(b, 0, &ubytes);
        }
        if let Some(b) = &self.storage.buffer {
            queue.write_buffer(b, 0, &sbytes);
        }
        if let Some(b) = &self.upload.buffer
            && !upbytes.is_empty()
        {
            queue.write_buffer(b, 0, &upbytes);
        }
        for (r, run_plans) in runs.iter_mut().zip(plans) {
            for (job, plan) in r.jobs.iter().zip(run_plans) {
                match plan {
                    Some(plan) => {
                        if let Err(e) = self.encode(device, encoder, kernels, r, job, &plan, pending) {
                            *self.skipped.entry(job.kernel.kernel_name()).or_default() += 1;
                            self.warn_once(format!("a {:?} job was not run: {e}", job.kernel));
                        }
                    }
                    None => *self.skipped.entry(job.kernel.kernel_name()).or_default() += 1,
                }
                if let Some((a, b)) = job.swap_after
                    && swaps(job.kernel)
                {
                    r.roles.swap(a, b, r.atlas.slots);
                }
                if let Some(map) = job.clear_after {
                    if map == Map::InfluenceMap {
                        self.clear_influence(device, encoder, kernels, r.atlas);
                    } else {
                        self.warn_once(format!("clear_after of {map:?} is not made"));
                    }
                }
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
        let def = kernels::kernel_def(job.kernel).ok_or("not ported")?;
        let pipe = kernels.get(job.kernel).ok_or("no pipeline")?;
        let bounds = kernels::bind(def, job)?;
        if job.buffers.iter().any(|b| b.bytes.len() as u64 > STORAGE_WINDOW) {
            return Err(format!("a buffer of more than {STORAGE_WINDOW} bytes"));
        }
        // Seed uploads into the large temporaries (they are free between reductions: commands run in order).
        if job.uploads.len() > 4 {
            return Err(format!("{} seed uploads in one job (4 at most)", job.uploads.len()));
        }
        let upload_maps: Vec<Map> = job.uploads.iter().map(|u| u.map).collect();
        let mut at = plan.upload;
        for (k, up) in job.uploads.iter().enumerate() {
            at = align(at, 512);
            let dest = r.atlas.texture(Tex::Temp(k));
            if up.size[0] > dest.size[0] || up.size[1] > dest.size[1] {
                return Err(format!("a seed of {:?} is larger than its temporary {:?}", up.size, dest.size));
            }
            let pitch = row_pitch(up.size[0], 16);
            let buffer = self.upload.buffer.as_ref().ok_or("no upload buffer")?;
            encoder.copy_buffer_to_texture(
                TexelCopyBufferInfo { buffer, layout: TexelCopyBufferLayout { offset: at, bytes_per_row: Some(pitch), rows_per_image: Some(up.size[1]) } },
                TexelCopyTextureInfo { texture: &dest.texture, mip_level: 0, origin: Origin3d::ZERO, aspect: TextureAspect::All },
                Extent3d { width: up.size[0], height: up.size[1], depth_or_array_layers: 1 },
            );
            at += u64::from(pitch) * u64::from(up.size[1]);
        }
        let mut textures = Vec::new();
        let mut offsets = vec![plan.uniform];
        for (slot, b) in def.slots.iter().zip(&bounds) {
            match *b {
                Bound::Buffer(i) => offsets.push(plan.buffers[i]),
                Bound::Texture(map) => {
                    let access = if matches!(slot, Slot::Storage(..)) { Access::ReadWrite } else { Access::Read };
                    textures.push(resolve(map, access, r.roles, r.atlas.slots, &upload_maps)?);
                }
                Bound::ReadFallback => textures.push(Tex::Black),
                Bound::StorageFallback => textures.push(Tex::Scratch),
            }
        }
        let key = BindKey { set: r.atlas.uid, kernel: job.kernel, textures };
        if !self.bind_cache.contains_key(&key) {
            if self.bind_cache.len() >= 1024 {
                self.bind_cache.clear();
            }
            let group = self.make_group(device, pipe, def, &key.textures, r.atlas)?;
            self.bind_cache.insert(key.clone(), group);
        }
        let group = &self.bind_cache[&key];
        {
            let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some(job.kernel.kernel_name()), timestamp_writes: None });
            pass.set_pipeline(&pipe.pipeline);
            pass.set_bind_group(0, &**group, &offsets);
            pass.dispatch_workgroups(job.groups[0], job.groups[1], job.groups[2]);
        }
        if let Some(req) = job.readback.as_ref().filter(|r| answered(r.kind)) {
            let mut textures = Vec::with_capacity(req.sources.len());
            for &map in &req.sources {
                textures.push(r.atlas.texture(resolve(map, Access::Read, r.roles, r.atlas.slots, &upload_maps)?));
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

    fn make_group(&self, device: &RenderDevice, pipe: &kernels::Pipe, def: &kernels::KernelDef, textures: &[Tex], atlas: &AtlasSet) -> Result<BindGroup, String> {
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
                _ => BindingResource::TextureView(&atlas.texture(*tex.next().ok_or("too few textures")?).view),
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

    /// `throw surface dump`: the datamap's region `origin`, `size` copied for writing to `path` once mapped.
    pub(super) fn dump(
        &mut self,
        device: &RenderDevice,
        encoder: &mut CommandEncoder,
        atlas: &AtlasSet,
        roles: &Roles,
        origin: [u32; 2],
        size: [u32; 2],
        path: std::path::PathBuf,
        pending: &mut Vec<Pending>,
    ) {
        let Some(&t) = roles.0.first() else { return };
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
    use se_core::usim::surface::ReadbackId;

    use super::*;

    #[test]
    fn maps_resolve_to_the_textures_playing_them() {
        let mut roles = Roles::identity(4);
        roles.swap(Map::Datamap, Map::TempSurface, 4);
        assert_eq!(resolve(Map::Datamap, Access::Read, &roles, 4, &[]), Ok(Tex::Map(1)));
        assert_eq!(resolve(Map::TempSurface, Access::ReadWrite, &roles, 4, &[]), Ok(Tex::Map(0)));
        assert_eq!(resolve(Map::Material(2), Access::ReadWrite, &roles, 4, &[]), Ok(Tex::Map(7)));
        assert_eq!(resolve(Map::InfluenceMap, Access::ReadWrite, &roles, 4, &[]), Ok(Tex::Influence));
        // Unity's black texture: read as zeros; written into a scratch texture (US's writes there are dropped).
        assert_eq!(resolve(Map::Black, Access::Read, &roles, 4, &[]), Ok(Tex::Black));
        assert_eq!(resolve(Map::Black, Access::ReadWrite, &roles, 4, &[]), Ok(Tex::Scratch));
        // Seeds take the large temporaries in upload order; reductions alternate large (even passes) and small.
        assert_eq!(resolve(Map::Seed(9), Access::Read, &roles, 4, &[Map::Seed(8), Map::Seed(9)]), Ok(Tex::Temp(1)));
        let red = |slot, pass| Map::Reduction { readback: ReadbackId(1), slot, pass };
        assert_eq!(resolve(red(2, 0), Access::ReadWrite, &roles, 4, &[]), Ok(Tex::Temp(2)));
        assert_eq!(resolve(red(2, 1), Access::ReadWrite, &roles, 4, &[]), Ok(Tex::Temp(6)));
        assert_eq!(resolve(red(0, 4), Access::Read, &roles, 4, &[]), Ok(Tex::Temp(0)));
        assert!(resolve(red(4, 0), Access::Read, &roles, 4, &[]).is_err());
        assert!(resolve(Map::Normalmap, Access::ReadWrite, &roles, 4, &[]).is_err());
    }
}
