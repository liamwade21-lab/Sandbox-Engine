//! Readbacks (architecture-throw.md B5): a reduction's final textures are copied into a staging buffer right after the
//! job that carries the request, mapped once the frame is submitted, and their texels travel back to the main world
//! through the [`Inbox`], where the bridge hands them to their world before its next step (1-3 frames later). A failed
//! map answers with no data (the core's failed readback). Staging buffers are pooled: one is reused once its map has
//! finished, so a collision reset while a map is pending leaves nothing behind.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use bevy::render::render_resource::*;
use bevy::render::renderer::RenderDevice;
use se_core::usim::surface::ReadbackId;

use super::walk::{Arrived as WalkArrived, DentField, WalkAnswer, WalkInbox};

/// A readback's answer on its way to the main world.
#[derive(Debug)]
pub(super) struct Arrived {
    pub set: usize,
    pub generation: u32,
    pub id: ReadbackId,
    /// Every source's texels (x, y, z, w each), or empty for a failed map.
    pub data: Vec<f32>,
}

/// Answers that have arrived and are not yet given to their worlds.
#[derive(Clone, Default)]
pub(super) struct Inbox(Arc<Mutex<Vec<Arrived>>>);

impl Inbox {
    pub(super) fn push(&self, a: Arrived) {
        if let Ok(mut v) = self.0.lock() {
            v.push(a);
        }
    }

    /// The answers for the set's current user (`generation`), in arrival order; older users' answers are dropped.
    pub(super) fn take_for(&self, set: usize, generation: u32) -> Vec<(ReadbackId, Vec<f32>)> {
        let Ok(mut v) = self.0.lock() else { return Vec::new() };
        let mut out = Vec::new();
        v.retain_mut(|a| {
            if a.set != set {
                return true;
            }
            if a.generation == generation {
                out.push((a.id, std::mem::take(&mut a.data)));
            }
            false
        });
        out
    }

    /// Drops the answers of sets nobody uses any more (`in_use` = the (set, generation) of every collision).
    pub(super) fn retain_users(&self, in_use: &[(usize, u32)]) {
        if let Ok(mut v) = self.0.lock() {
            v.retain(|a| in_use.contains(&(a.set, a.generation)));
        }
    }
}

/// The texels of `images` copies of `width`×`height` RGBA32F (or R32F with `channels` 1) laid out with `row_pitch`
/// bytes a row, rows packed: the padding at each row's end dropped.
pub(super) fn unpad(bytes: &[u8], width: u32, height: u32, channels: u32, row_pitch: u32, images: u32) -> Vec<f32> {
    let row = (width * channels * 4) as usize;
    let mut out = Vec::with_capacity((width * height * channels * images) as usize);
    for r in 0..(height * images) as usize {
        let at = r * row_pitch as usize;
        if at + row > bytes.len() {
            break;
        }
        out.extend(bytes[at..at + row].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])));
    }
    out
}

/// `bytes_per_row` for a copy of `width` texels of `texel_bytes`: wgpu wants a multiple of 256.
pub(super) fn row_pitch(width: u32, texel_bytes: u32) -> u32 {
    (width * texel_bytes).div_ceil(COPY_BYTES_PER_ROW_ALIGNMENT) * COPY_BYTES_PER_ROW_ALIGNMENT
}

/// wgpu's row alignment for copies between textures and buffers.
const COPY_BYTES_PER_ROW_ALIGNMENT: u32 = 256;

/// A staging buffer and whether its map is still pending.
pub(super) struct Staging {
    pub buffer: Buffer,
    pub size: u64,
    pub busy: Arc<AtomicBool>,
}

/// The pooled staging buffers (made on demand, the size rounded up to a power of two, never freed).
#[derive(Default)]
pub(super) struct StagingPool {
    pub buffers: Vec<Staging>,
}

impl StagingPool {
    /// A free buffer of at least `size` bytes, marked busy.
    pub(super) fn take(&mut self, device: &RenderDevice, size: u64) -> usize {
        if let Some(i) = self.buffers.iter().position(|s| s.size >= size && !s.busy.load(Ordering::Acquire)) {
            self.buffers[i].busy.store(true, Ordering::Release);
            return i;
        }
        let size = size.next_power_of_two().max(4096);
        let buffer = device.create_buffer(&BufferDescriptor {
            label: Some("usim_surface_staging"),
            size,
            usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        if self.buffers.len() == 32 {
            warn!("throw: surface: 32 staging buffers are in use (readbacks are not being answered)");
        }
        self.buffers.push(Staging { buffer, size, busy: Arc::new(AtomicBool::new(true)) });
        self.buffers.len() - 1
    }
}

/// What a copied staging buffer answers.
pub(super) enum Answer {
    /// A world's readback.
    Readback { set: usize, generation: u32, id: ReadbackId },
    /// `throw surface dump`: the tile written to a file as raw f32 (x, y, z, w per texel, rows from the south pole).
    Dump(PathBuf),
    /// A window of the draw maps for the CPU copy (`walk.rs`: its own layout, `row_pitch` its whole size).
    Walk(WalkAnswer),
}

/// A staging buffer copied this frame, to be mapped once the frame is submitted.
pub(super) struct Pending {
    pub staging: usize,
    pub answer: Answer,
    pub width: u32,
    pub height: u32,
    pub images: u32,
    pub row_pitch: u32,
}

/// What a mapped staging buffer gave: a readback's or a dump's texels (empty for a failed map), or a CPU copy.
enum Got {
    Texels(Vec<f32>),
    /// The copy and the microseconds its decoding took.
    Walk(Option<DentField>, u64),
}

/// Maps the frame's copied buffers (after the frame's submit: `RenderSystems::Cleanup`). Each answer goes to its inbox
/// (or its file) when its map finishes.
pub(super) fn map_pending(pending: Vec<Pending>, pool: &StagingPool, inbox: &Inbox, walks: &WalkInbox) {
    for p in pending {
        let Some(s) = pool.buffers.get(p.staging) else { continue };
        let (buffer, busy, inbox, walks) = (s.buffer.clone(), s.busy.clone(), inbox.clone(), walks.clone());
        let used = u64::from(p.row_pitch) * u64::from(p.height * p.images);
        s.buffer.slice(..used).map_async(MapMode::Read, move |result| {
            let read = |view: Option<&[u8]>| match &p.answer {
                Answer::Walk(a) => {
                    let t0 = std::time::Instant::now();
                    let field = view.and_then(|v| DentField::decode(v, a.map, a.window));
                    Got::Walk(field, t0.elapsed().as_micros() as u64)
                }
                _ => Got::Texels(view.map_or_else(Vec::new, |v| unpad(v, p.width, p.height, 4, p.row_pitch, p.images))),
            };
            let got = match result {
                Ok(()) => {
                    let got = match buffer.slice(..used).get_mapped_range() {
                        Ok(view) => read(Some(&view[..])),
                        Err(_) => read(None),
                    };
                    buffer.unmap();
                    got
                }
                Err(_) => read(None),
            };
            busy.store(false, Ordering::Release);
            match (p.answer, got) {
                (Answer::Readback { set, generation, id }, Got::Texels(data)) => inbox.push(Arrived { set, generation, id, data }),
                (Answer::Dump(path), Got::Texels(data)) => write_dump(&path, p.width, p.height, &data),
                (Answer::Walk(a), Got::Walk(field, micros)) => walks.push(WalkArrived { set: a.set, generation: a.generation, seq: a.seq, field, micros }),
                _ => {}
            }
        });
    }
}

fn write_dump(path: &std::path::Path, width: u32, height: u32, data: &[f32]) {
    if data.is_empty() {
        warn!("throw: surface dump: the tile could not be read back");
        return;
    }
    let bytes: Vec<u8> = data.iter().flat_map(|v| v.to_le_bytes()).collect();
    match std::fs::write(path, bytes) {
        Ok(()) => {
            let mut lines = Vec::new();
            for (c, name) in ["temperature K", "elevation/ER", "displacement/ER", "mark"].iter().enumerate() {
                let ch = data.iter().skip(c).step_by(4).copied();
                let (lo, hi) = ch.fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
                lines.push(format!("{name} {lo}..{hi}"));
            }
            info!("throw: surface dump: {} ({width}×{height} texels of 4 f32, rows from the south pole): {}", path.display(), lines.join(", "));
        }
        Err(e) => warn!("throw: surface dump: {}: {e}", path.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_inbox_gives_each_user_its_own_answers() {
        let inbox = Inbox::default();
        let a = |set, generation, id| Arrived { set, generation, id: ReadbackId(id), data: vec![id as f32] };
        inbox.push(a(0, 1, 10));
        inbox.push(a(1, 1, 11));
        // An answer to set 0's earlier user (generation 1) after it was handed to a new one (2): dropped.
        inbox.push(a(0, 2, 12));
        assert_eq!(inbox.take_for(0, 2), vec![(ReadbackId(12), vec![12.0])]);
        assert!(inbox.take_for(0, 2).is_empty());
        inbox.push(a(2, 3, 13));
        inbox.retain_users(&[(1, 1)]);
        assert_eq!(inbox.take_for(1, 1).len(), 1);
        assert!(inbox.take_for(2, 3).is_empty());
    }

    #[test]
    fn rows_are_unpadded() {
        // Two texels a row (32 bytes) in rows of 256, two rows, two images.
        let pitch = row_pitch(2, 16);
        assert_eq!(pitch, 256);
        assert_eq!(row_pitch(32, 16), 512);
        let mut bytes = vec![0u8; 256 * 4];
        for r in 0..4 {
            for k in 0..8 {
                let v = (r * 8 + k) as f32;
                bytes[r * 256 + k * 4..r * 256 + k * 4 + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
        let out = unpad(&bytes, 2, 2, 4, pitch, 2);
        assert_eq!(out.len(), 32);
        assert_eq!(out, (0..32).map(|v| v as f32).collect::<Vec<_>>());
    }
}
