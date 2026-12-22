//! The CPU copy of a collision's changed ground (architecture-throw.md B9 "Walking", task P6b): what the player on
//! foot, the props, the hero, the camera's floor and its height over the ground stand on. `Terrain`'s heights add the
//! dent through it (`terrain::GroundDent`), so everything that asks the terrain how high the ground is agrees with the
//! drawn ground.
//!
//! - **What is read back.** A window of the draw maps round the point under the camera ([`WINDOW`] texels a side, the
//!   tile's whole width or height where it is narrower), from `state` (x the dent, RGBA16F: the very texels the ground's
//!   vertices read), `start` (z the mark, i.e. the weight; w the temperature now, RGBA32F) and `look`'s layer 3 (z how
//!   much of SE's sea is drawn), `state`'s pole row and the set's extent (the largest dent the tile holds, up and down:
//!   the ground's culling bounds are padded by it). About 112 KB a copy. Not the whole tile: the largest tile is 2048×1024, 16 MB of `state` alone, milliseconds to map
//!   and copy every time it changes; and a smaller copy of the whole tile is not the drawn ground (the dent is jagged
//!   texel to texel and drawn Catmull-Rom over full-size texels). 64 texels of Earth's largest tile are 1,250 km: all
//!   the ground anything near the camera stands on. Outside the window the copy says nothing (no dent added).
//! - **When.** Asked for after a fill of the draw maps (they change only while the tile does and the ground is drawn),
//!   when the point under the camera comes within [`MARGIN`] texels of the window's edge, and when there is none yet;
//!   one in flight, a stale answer dropped by the set's generation and the copy's number. Nothing while nothing changes.
//! - **Sampled** with the ground's own filter and mapping: `mapping::tile_uv` (the tile mapping) and the Catmull-Rom
//!   over the state texels that `usim/surface/dent.wesl` `dent_displacement` is (its addressing, the poles' means and
//!   the far side past a pole). The ignored GPU test `the_cpu_copy_samples_as_the_ground_shader_does` runs the shader's
//!   functions on a small map and compares.

use std::sync::{Arc, Mutex};

use bevy::math::{DMat3, DVec3};
use bevy::prelude::*;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::*;
use bevy::render::renderer::RenderDevice;
use bevy::render::texture::GpuImage;

use super::mapping::{tile_turn, tile_uv};
use super::draw_gpu::EXTENT_BYTES;
use super::readback::{Answer, Pending, StagingPool, row_pitch};
use super::SurfaceGpu;
use crate::system::SystemBody;
use crate::terrain::{GroundDent, Terrain};

/// Texels a side of the window read back (Earth's largest tile: 1,250 km).
pub(super) const WINDOW: u32 = 64;
/// The window is read again round the camera once the point under it is this many texels from the window's edge
/// (where the tile goes on past it): 16 keeps the 4×4 texels the filter reads, and 300 km of Earth's ground round it.
const MARGIN: i32 = 16;
/// A copy asked for and not answered after this many of its collision's frames is forgotten (its answer, if it ever
/// comes, is dropped by its number): a frame the render world could not run never answers.
const LOST_AFTER: u64 = 30;
/// A window wider than this many texels (near a pole: up to the whole 2048, 3.5 MB a copy) is copied at most every
/// [`WIDE_EVERY`] of its collision's frames while the tile changes (elsewhere after every fill, about every 3 frames).
const WIDE_TEXELS: u32 = 256;
const WIDE_EVERY: u64 = 10;
/// Bytes of a `state` texel (RGBA16F), a `start` texel (RGBA32F) and a `look` texel (RGBA8).
const STATE_TEXEL: u32 = 8;
const START_TEXEL: u32 = 16;
const LOOK_TEXEL: u32 = 4;
/// The `look` layer that says what stands and where SE's sea is drawn.
const LOOK_LAYER: u32 = 3;

/// The texels read back: columns `origin[0]` on (wrapping round the body), rows `origin[1]` on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Window {
    pub origin: [u32; 2],
    pub size: [u32; 2],
}

impl Window {
    /// The window round texel `c` of a tile of `map` texels: [`WINDOW`] rows, and as many columns as span [`WINDOW`]
    /// rows' worth of ground along its poleward edge (a column narrows towards a pole). One that reaches a pole is the
    /// whole way round: every column meets there, and next to it the ground's filter reads texels half a turn round.
    pub(super) fn round(c: [i32; 2], map: [u32; 2]) -> Window {
        let ch = WINDOW.min(map[1]);
        let y = (c[1] - ch as i32 / 2).clamp(0, (map[1] - ch) as i32) as u32;
        let cw = if y == 0 || y + ch == map[1] {
            map[0]
        } else {
            // The poleward edge's latitude, and the columns WINDOW rows of ground take there (a row is half a turn / h,
            // a column a turn / w times the cosine).
            let lat = |row: u32| (f64::from(row) / f64::from(map[1]) - 0.5) * std::f64::consts::PI;
            let cos = lat(y).cos().min(lat(y + ch).cos()).max(1e-6);
            let cols = f64::from(WINDOW) * f64::from(map[0]) / (2.0 * f64::from(map[1]) * cos);
            (cols.ceil() as u32).clamp(WINDOW.min(map[0]), map[0])
        };
        let x = (c[0] - cw as i32 / 2).rem_euclid(map[0] as i32) as u32;
        Window { origin: [x, y], size: [cw, ch] }
    }

    /// Whether texel `c` lies at least [`MARGIN`] texels inside the window (columns: as much ground as MARGIN rows,
    /// in the window's own scale), where the tile goes on past its edge.
    fn holds(&self, c: [i32; 2], map: [u32; 2]) -> bool {
        let (w, h) = (map[0] as i32, map[1] as i32);
        let (cw, ch) = (self.size[0] as i32, self.size[1] as i32);
        let across = cw >= w || {
            let dx = (c[0] - self.origin[0] as i32).rem_euclid(w);
            let margin = MARGIN * cw / WINDOW as i32;
            (margin..cw - margin).contains(&dx)
        };
        let (y0, y1) = (self.origin[1] as i32, self.origin[1] as i32 + ch);
        let low = if y0 == 0 { 0 } else { y0 + MARGIN };
        let high = if y1 == h { h } else { y1 - MARGIN };
        across && c[1] >= low && c[1] < high
    }

    /// The window's columns as copies: (first column in the tile, first column in the window, width), split where
    /// it wraps past the tile's last column.
    fn spans(&self, map: [u32; 2]) -> Vec<(u32, u32, u32)> {
        let (x, cw) = (self.origin[0], self.size[0]);
        if x + cw <= map[0] {
            vec![(x, 0, cw)]
        } else {
            let first = map[0] - x;
            vec![(x, 0, first), (0, first, cw - first)]
        }
    }
}

/// The direction under the camera at `cam` in `b`'s body frame, on the terrain's sphere (`None` at its centre).
pub(super) fn camera_dir(b: &SystemBody, cam: se_core::upos::UPos) -> Option<DVec3> {
    b.from_shape(b.orient.inverse() * cam.delta_m(b.pos)).try_normalize()
}

/// The texel under a body-frame direction (the sphere's), by the tile mapping.
pub(super) fn texel_under(dir: DVec3, map: [u32; 2]) -> [i32; 2] {
    let (u, v) = tile_uv(tile_turn() * dir);
    [((u * f64::from(map[0])) as i32).min(map[0] as i32 - 1), ((v * f64::from(map[1])) as i32).min(map[1] as i32 - 1)]
}

/// Where each part of a copy lies in its staging buffer: `state`'s window rows, then `start`'s, then `look`'s layer 3,
/// then the pole row's two texels, then the set's extent.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Layout {
    state_pitch: u32,
    start_pitch: u32,
    look_pitch: u32,
    start_at: u64,
    look_at: u64,
    poles_at: u64,
    extent_at: u64,
    bytes: u64,
}

impl Layout {
    fn of(window: Window) -> Layout {
        let (cw, ch) = (window.size[0], u64::from(window.size[1]));
        let state_pitch = row_pitch(cw, STATE_TEXEL);
        let start_pitch = row_pitch(cw, START_TEXEL);
        let look_pitch = row_pitch(cw, LOOK_TEXEL);
        let start_at = u64::from(state_pitch) * ch;
        let look_at = start_at + u64::from(start_pitch) * ch;
        let poles_at = look_at + u64::from(look_pitch) * ch;
        let extent_at = poles_at + u64::from(row_pitch(2, STATE_TEXEL));
        Layout { state_pitch, start_pitch, look_pitch, start_at, look_at, poles_at, extent_at, bytes: extent_at + EXTENT_BYTES }
    }
}

/// The CPU copy of a target's changed ground: a window of its draw maps.
#[derive(Clone, Debug)]
pub(super) struct DentField {
    /// The maps' tile size (texels).
    map: [u32; 2],
    window: Window,
    /// Per window texel, row by row: the dent (m, the start's metres, as the ground draws it: catalog metres).
    dent: Vec<f32>,
    /// The temperature now (K) and the mark (the draw maps' weight: 0 untouched, 1 changed).
    temperature: Vec<f32>,
    mark: Vec<f32>,
    /// How much of SE's sea is drawn (1 all of it, 0 none: the collision dried the place).
    sea: Vec<f32>,
    /// What still stands (`look` layer 3: the vegetation's share, a settlement's), for `throw state`.
    trees: Vec<f32>,
    towns: Vec<f32>,
    /// Layer 3 alpha, reduced across this window while it is already on the CPU.
    molten: bool,
    /// Each pole's mean dent (south, north).
    poles: [f32; 2],
    /// The largest dent the whole tile has held since its start, up and down (m).
    extent: [f32; 2],
    /// SE's body frame to the tile's.
    turn: DMat3,
}

/// A half float's bits at `at` of `b`.
fn half(b: &[u8], at: usize) -> f32 {
    crate::capture::f16_to_f32(u16::from_le_bytes([b[at], b[at + 1]]))
}

fn float(b: &[u8], at: usize) -> f32 {
    f32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// Catmull-Rom's weights at `t` (`dent.wesl` `dent_cr`, the same expression).
fn cr(t: f32) -> [f32; 4] {
    let t2 = t * t;
    let t3 = t2 * t;
    [0.5 * (-t3 + 2.0 * t2 - t), 0.5 * (3.0 * t3 - 5.0 * t2 + 2.0), 0.5 * (-3.0 * t3 + 4.0 * t2 + t), 0.5 * (t3 - t2)]
}

impl DentField {
    /// A copy from a staging buffer's bytes (`Layout::of(window)`); `None` when they are too few.
    pub(super) fn decode(bytes: &[u8], map: [u32; 2], window: Window) -> Option<DentField> {
        let l = Layout::of(window);
        if (bytes.len() as u64) < l.bytes {
            return None;
        }
        let (cw, ch) = (window.size[0] as usize, window.size[1] as usize);
        let mut field = DentField {
            map,
            window,
            dent: Vec::with_capacity(cw * ch),
            temperature: Vec::with_capacity(cw * ch),
            mark: Vec::with_capacity(cw * ch),
            sea: Vec::with_capacity(cw * ch),
            trees: Vec::with_capacity(cw * ch),
            towns: Vec::with_capacity(cw * ch),
            molten: false,
            poles: [half(bytes, l.poles_at as usize), half(bytes, l.poles_at as usize + STATE_TEXEL as usize)],
            extent: [float(bytes, l.extent_at as usize), float(bytes, l.extent_at as usize + 4)],
            turn: tile_turn(),
        };
        for y in 0..ch {
            for x in 0..cw {
                field.dent.push(half(bytes, y * l.state_pitch as usize + x * STATE_TEXEL as usize));
                let at = l.start_at as usize + y * l.start_pitch as usize + x * START_TEXEL as usize;
                field.mark.push(float(bytes, at + 8));
                field.temperature.push(float(bytes, at + 12));
                let look = l.look_at as usize + y * l.look_pitch as usize + x * LOOK_TEXEL as usize;
                field.trees.push(f32::from(bytes[look]) / 255.0);
                field.towns.push(f32::from(bytes[look + 1]) / 255.0);
                field.sea.push(f32::from(bytes[look + 2]) / 255.0);
                field.molten |= bytes[look + 3] > 3;
            }
        }
        Some(field)
    }

    /// The draw maps' texel coordinates of a body-frame direction (`dent.wesl` `dent_coord`, by `mapping::tile_uv`).
    fn coord(&self, dir: DVec3) -> [f32; 2] {
        let (u, v) = tile_uv(self.turn * dir);
        [(u * f64::from(self.map[0])) as f32, (v * f64::from(self.map[1])) as f32]
    }

    /// One of the window's values by its tile column and row; `None` outside the window.
    fn texel(&self, values: &[f32], x: i32, j: i32) -> Option<f32> {
        let dx = (x - self.window.origin[0] as i32).rem_euclid(self.map[0] as i32) as u32;
        let dy = j - self.window.origin[1] as i32;
        if dx >= self.window.size[0] || dy < 0 || dy as u32 >= self.window.size[1] {
            return None;
        }
        values.get(dy as usize * self.window.size[0] as usize + dx as usize).copied()
    }

    /// A state texel's dent as `dent.wesl` `dent_state` addresses it: wrapping round, past a pole the far side's, on a
    /// pole its mean.
    fn state(&self, x: i32, j: i32) -> Option<f32> {
        let (w, h) = (self.map[0] as i32, self.map[1] as i32);
        let (mut xx, mut jj) = (x, j);
        if jj < 0 {
            jj = -jj;
            xx += w / 2;
        }
        if jj > h {
            jj = 2 * h - jj;
            xx += w / 2;
        }
        if jj == 0 {
            return Some(self.poles[0]);
        }
        if jj == h {
            return Some(self.poles[1]);
        }
        self.texel(&self.dent, xx, jj)
    }

    /// The dent at a body-frame direction (m, catalog metres: the terrain's units), as the ground's vertices are
    /// moved there (`dent.wesl` `dent_displacement`); `None` outside the window.
    pub(super) fn dent_at(&self, dir: DVec3) -> Option<f32> {
        let c = self.coord(dir);
        let (fx, fy) = (c[0].floor(), c[1].floor());
        let (i, j) = (fx as i32, fy as i32);
        let (wx, wy) = (cr(c[0] - fx), cr(c[1] - fy));
        let mut out = 0.0f32;
        for (r, wr) in wy.iter().enumerate() {
            let j = j - 1 + r as i32;
            let row = [self.state(i - 1, j)?, self.state(i, j)?, self.state(i + 1, j)?, self.state(i + 2, j)?];
            let v = row[0] * wx[0] + row[1] * wx[1] + row[2] * wx[2] + row[3] * wx[3];
            out += v * wr;
        }
        Some(out)
    }

    /// A window value bilinear at a direction (the rows clamped, as the ground's look reads its maps).
    fn bilinear(&self, values: &[f32], dir: DVec3) -> Option<f32> {
        let c = self.coord(dir);
        let (fx, fy) = (c[0].floor(), c[1].floor());
        let (tx, ty) = (c[0] - fx, c[1] - fy);
        let h = self.map[1] as i32;
        let at = |x: i32, j: i32| self.texel(values, x, j.clamp(0, h - 1));
        let (i, j) = (fx as i32, fy as i32);
        Some((at(i, j)? * (1.0 - tx) + at(i + 1, j)? * tx) * (1.0 - ty) + (at(i, j + 1)? * (1.0 - tx) + at(i + 1, j + 1)? * tx) * ty)
    }

    /// The temperature now at a direction (K; §5.6's, the lapse taken at half).
    pub(super) fn temperature_k(&self, dir: DVec3) -> Option<f32> {
        self.bilinear(&self.temperature, dir)
    }

    /// The mark at a direction: how far the ground there is from its start (0 untouched, 1 changed: the draw maps'
    /// weight, which never falls).
    pub(super) fn mark(&self, dir: DVec3) -> Option<f32> {
        self.bilinear(&self.mark, dir)
    }

    /// `throw state`'s words on it, at a direction.
    pub(super) fn line(&self, dir: DVec3) -> String {
        let shown = |v: Option<f32>| v.map_or("outside the window".to_string(), |v| format!("{v:.2}"));
        format!(
            "window {:?} of {:?} texels at {:?}, largest dent up {:.0} m, down {:.0} m; under the camera: dent {} m, temperature {} K, mark {}, vegetation {}, settlements {}, SE's sea {}",
            self.window.size,
            self.map,
            self.window.origin,
            self.extent[0],
            self.extent[1],
            shown(self.dent_at(dir)),
            shown(self.temperature_k(dir)),
            shown(self.mark(dir)),
            shown(self.bilinear(&self.trees, dir)),
            shown(self.bilinear(&self.towns, dir)),
            shown(self.bilinear(&self.sea, dir))
        )
    }
}

impl GroundDent for DentField {
    fn dent_m(&self, dir: DVec3) -> Option<f64> {
        self.dent_at(dir).map(f64::from)
    }

    fn sea(&self, dir: DVec3) -> Option<f64> {
        self.bilinear(&self.sea, dir).map(f64::from)
    }

    fn molten_nearby(&self) -> bool {
        self.molten
    }

    fn reach_m(&self) -> f64 {
        f64::from(self.extent[0].max(self.extent[1]))
    }
}

/// An order to the render world: copy `window` of a set's draw maps after this frame's fill.
pub(super) struct WalkOrder {
    pub state: Handle<Image>,
    pub start: Handle<Image>,
    pub look: Handle<Image>,
    pub map: [u32; 2],
    pub window: Window,
    pub seq: u64,
}

/// A copy on its way back to the main world (`None`: its map failed).
pub(super) struct Arrived {
    pub set: usize,
    pub generation: u32,
    pub seq: u64,
    pub field: Option<DentField>,
    /// How long decoding it took (µs, off the main thread: `throw state` shows the mean).
    pub micros: u64,
}

/// What a walk copy's staging buffer answers (`readback.rs` maps it).
pub(super) struct WalkAnswer {
    pub set: usize,
    pub generation: u32,
    pub seq: u64,
    pub map: [u32; 2],
    pub window: Window,
}

/// Copies that have arrived and are not yet given to their collisions.
#[derive(Clone, Default)]
pub(super) struct WalkInbox(Arc<Mutex<Vec<Arrived>>>);

impl WalkInbox {
    pub(super) fn push(&self, a: Arrived) {
        if let Ok(mut v) = self.0.lock() {
            v.push(a);
        }
    }

    fn take(&self) -> Vec<Arrived> {
        self.0.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default()
    }

    /// Answers for (set, generation)'s that nobody uses any more are dropped.
    pub(super) fn retain_users(&self, in_use: &[(usize, u32)]) {
        if let Ok(mut v) = self.0.lock() {
            v.retain(|a| in_use.contains(&(a.set, a.generation)));
        }
    }
}

/// A collision's copy, in the main world.
#[derive(Default)]
pub(super) struct WalkState {
    /// The draw maps were filled since the last copy was asked for.
    filled: bool,
    /// The copy asked for and not answered: its number and the collision's frame then.
    in_flight: Option<(u64, u64)>,
    next_seq: u64,
    /// The window last asked for, and the collision's frame then.
    window: Option<Window>,
    asked_at: u64,
    /// The newest copy.
    pub copy: Option<Arc<DentField>>,
    /// Copies asked for and received, and the microseconds their decoding took in all (`throw state`).
    pub asked: u64,
    pub received: u64,
    pub micros: u64,
}

impl WalkState {
    /// Whether to read the maps back this frame, and which window: after a fill, when the point under the camera
    /// (`centre`) nears the window's edge, or with none yet; never with one in flight. `frame`: the collision's.
    pub(super) fn order(&mut self, filled: bool, centre: [i32; 2], map: [u32; 2], frame: u64) -> Option<(Window, u64)> {
        self.filled |= filled;
        if let Some((_, at)) = self.in_flight {
            if frame < at + LOST_AFTER {
                return None;
            }
            self.in_flight = None;
        }
        let moved = self.window.is_none_or(|w| !w.holds(centre, map));
        if !(self.filled || moved) {
            return None;
        }
        let window = Window::round(centre, map);
        // (A wide window only for a fill at most every WIDE_EVERY frames: the camera moving off it is asked at once.)
        if !moved && window.size[0] > WIDE_TEXELS && self.window.is_some() && frame < self.asked_at + WIDE_EVERY {
            return None;
        }
        self.filled = false;
        self.asked_at = frame;
        self.next_seq += 1;
        self.in_flight = Some((self.next_seq, frame));
        self.window = Some(window);
        self.asked += 1;
        Some((window, self.next_seq))
    }

    /// An answer: taken when it is the one in flight (a failed one only frees the way for the next).
    fn take(&mut self, seq: u64, field: Option<DentField>) -> bool {
        if self.in_flight.map(|f| f.0) != Some(seq) {
            return false;
        }
        self.in_flight = None;
        let Some(field) = field else { return false };
        self.copy = Some(Arc::new(field));
        self.received += 1;
        true
    }
}

/// The render world's half: copies `order`'s window of the maps into a pooled staging buffer, mapped after the submit
/// (`readback::map_pending`). Nothing when a texture is not on the GPU yet (the main world asks again later).
pub(super) fn encode_copy(
    device: &RenderDevice,
    encoder: &mut CommandEncoder,
    images: &RenderAssets<GpuImage>,
    staging: &mut StagingPool,
    extent: &Buffer,
    order: &WalkOrder,
    (set, generation): (usize, u32),
    pending: &mut Vec<Pending>,
) {
    let (Some(state), Some(start), Some(look)) = (images.get(&order.state), images.get(&order.start), images.get(&order.look)) else { return };
    let (window, map) = (order.window, order.map);
    let l = Layout::of(window);
    let i = staging.take(device, l.bytes);
    let buffer = &staging.buffers[i].buffer;
    let copy = |encoder: &mut CommandEncoder, texture: &Texture, origin: [u32; 3], size: [u32; 2], offset: u64, pitch: u32| {
        encoder.copy_texture_to_buffer(
            TexelCopyTextureInfo { texture, mip_level: 0, origin: Origin3d { x: origin[0], y: origin[1], z: origin[2] }, aspect: TextureAspect::All },
            TexelCopyBufferInfo { buffer, layout: TexelCopyBufferLayout { offset, bytes_per_row: Some(pitch), rows_per_image: Some(size[1]) } },
            Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        );
    };
    let (y, ch) = (window.origin[1], window.size[1]);
    for (x, col, width) in window.spans(map) {
        copy(encoder, &state.texture, [x, y, 0], [width, ch], u64::from(col * STATE_TEXEL), l.state_pitch);
        copy(encoder, &start.texture, [x, y, 0], [width, ch], l.start_at + u64::from(col * START_TEXEL), l.start_pitch);
        copy(encoder, &look.texture, [x, y, LOOK_LAYER], [width, ch], l.look_at + u64::from(col * LOOK_TEXEL), l.look_pitch);
    }
    copy(encoder, &state.texture, [0, map[1], 0], [2, 1], l.poles_at, row_pitch(2, STATE_TEXEL));
    encoder.copy_buffer_to_buffer(extent, EXTENT_BYTES * set as u64, buffer, l.extent_at, EXTENT_BYTES);
    let answer = Answer::Walk(WalkAnswer { set, generation, seq: order.seq, map, window });
    pending.push(Pending { staging: i, answer, width: 0, height: 1, images: 1, row_pitch: l.bytes as u32 });
}

/// The main world's half, each frame: arrived copies given to their collisions, and each body's terrain told the
/// copy of the collision on it (none once it ends). Only when a copy arrived or a collision came or went.
pub(super) fn apply_copies(mut gpu: ResMut<SurfaceGpu>, mut terrains: Query<(&SystemBody, &mut Terrain)>, mut seen: Local<u64>) {
    for a in gpu.walk_inbox.take() {
        let gpu = &mut *gpu;
        let Some(c) = gpu.collisions.iter_mut().find(|c| c.set == Some((a.set, a.generation))) else { continue };
        c.walk.micros += a.micros;
        if c.walk.take(a.seq, a.field) {
            gpu.walk_revision += 1;
        }
    }
    if gpu.walk_revision == *seen {
        return;
    }
    *seen = gpu.walk_revision;
    for (b, mut t) in &mut terrains {
        let want = gpu.collisions.iter().find(|c| c.target == b.obj).and_then(|c| c.walk.copy.clone());
        let same = match (t.dent(), &want) {
            (None, None) => true,
            (Some(a), Some(w)) => std::ptr::addr_eq(Arc::as_ptr(a), Arc::as_ptr(w)),
            _ => false,
        };
        if !same {
            t.set_dent(want.map(|w| w as Arc<dyn GroundDent>));
        }
    }
}

#[cfg(test)]
mod tests;
