//! The atlas sets (SI §3.2, architecture-throw.md B5): one set of textures per collision, from a pool of at most
//! [`MAX_SETS`] that are made the first time a collision needs one and then reused, never freed (the GPU object rule:
//! a fixed handful of textures). The first set takes US's resolution for the video memory (SI §3.1
//! `DetermineBestAtlasSize`, by our rule in `tune.rs`), the others one step smaller. A set holds the simulated maps at
//! the domain size (RGBA32F but the R32F influence map), the render-only normal map and the two phase-colour arrays
//! (RGBA8, SI §3.2's ARGB32), eight reduction temporaries that also carry seed uploads, and Unity's small black and
//! grey textures. A set is made inside wgpu error scopes (out of memory, validation): a set that cannot be made is an
//! `Err`, never a lost device.

use std::sync::atomic::{AtomicU64, Ordering};

use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderDevice, RenderQueue};
use se_core::usim::surface::{ATLAS_RESOLUTIONS, Map};
use wgpu::ErrorFilter;

use super::super::tune;

/// Most sets alive at once: one per collision.
pub(super) const MAX_SETS: usize = tune::MAX_COLLISIONS;

/// The swappable atlas maps' roles, in this order: datamap, tempSurface, liquidFlow, gasFlow, accumulatedPhase, then
/// the material slots, then phasecolors and phasecolorsTemp. A set has one texture per role (RGBA32F, the phase colours
/// RGBA8 arrays); which texture plays which role changes with every job's swap (`Roles`; swaps only pair maps of one
/// kind).
pub(super) const FIXED_ROLES: usize = 5;

/// The role a map plays, if it is one of the swappable atlas maps.
pub(super) fn role_of(map: Map, slots: u32) -> Option<usize> {
    let phase = FIXED_ROLES + slots as usize;
    match map {
        Map::Datamap => Some(0),
        Map::TempSurface => Some(1),
        Map::LiquidFlow => Some(2),
        Map::GasFlow => Some(3),
        Map::AccumulatedPhase => Some(4),
        Map::Material(k) if u32::from(k) < slots => Some(FIXED_ROLES + k as usize),
        Map::PhaseColors => Some(phase),
        Map::PhaseColorsTemp => Some(phase + 1),
        _ => None,
    }
}

/// Which texture plays each role (index = role, value = texture).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Roles(pub Vec<usize>);

impl Roles {
    pub(super) fn identity(slots: u32) -> Roles {
        Roles((0..FIXED_ROLES + slots as usize + 2).collect())
    }

    /// US's `SwapDispatch`: the two maps exchange textures (maps that are not swappable atlas maps are left alone).
    pub(super) fn swap(&mut self, a: Map, b: Map, slots: u32) {
        if let (Some(i), Some(j)) = (role_of(a, slots), role_of(b, slots))
            && i < self.0.len()
            && j < self.0.len()
        {
            self.0.swap(i, j);
        }
    }
}

/// A texture of a set, by its place in the set (for the bind group cache's keys).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Tex {
    /// The atlas map texture `k` (not a role: `Roles` maps roles to these).
    Map(usize),
    Influence,
    /// The render-only normal map (RGBA8).
    Normal,
    /// Reduction temporaries: 0-3 the large ones (even passes, and seeds), 4-7 the quarter-size ones (odd passes).
    Temp(usize),
    /// Unity's black texture: 4×4 zeros (RGBA8, so it can also stand in a filtered slot), only ever read.
    Black,
    /// A 4×4 RGBA32F storage texture for write slots US would drop (a batch's slots past the last material).
    Scratch,
    /// Unity's grey texture (4×4, 0.5).
    Gray,
}

/// One texture and its view.
pub(super) struct GpuTexture {
    pub texture: Texture,
    pub view: TextureView,
    pub size: [u32; 2],
}

/// One collision's textures.
pub(super) struct AtlasSet {
    /// A number no other set ever has (the bind group cache keys on it).
    pub uid: u64,
    /// `Resolution`: the atlas height.
    pub res: u32,
    pub slots: u32,
    pub maps: Vec<GpuTexture>,
    pub influence: GpuTexture,
    pub normal: GpuTexture,
    pub temps: Vec<GpuTexture>,
    pub black: GpuTexture,
    pub scratch: GpuTexture,
    pub gray: GpuTexture,
    pub sampler: Sampler,
    /// Video memory the set takes.
    pub bytes: u64,
}

impl AtlasSet {
    pub(super) fn domain(&self) -> [u32; 2] {
        [self.res * 2, self.res]
    }

    pub(super) fn texture(&self, t: Tex) -> &GpuTexture {
        match t {
            Tex::Map(k) => &self.maps[k],
            Tex::Influence => &self.influence,
            Tex::Normal => &self.normal,
            Tex::Temp(k) => &self.temps[k],
            Tex::Black => &self.black,
            Tex::Scratch => &self.scratch,
            Tex::Gray => &self.gray,
        }
    }
}

static NEXT_UID: AtomicU64 = AtomicU64::new(1);

/// Set `index`'s resolution: the first set's, the others one step smaller (at least US's smallest).
pub(super) fn set_resolution(index: usize, first: u32) -> u32 {
    if index == 0 { first } else { (first / 2).max(SMALLEST) }
}

/// US's smallest atlas height (`surface::ATLAS_RESOLUTIONS`).
pub(super) const SMALLEST: u32 = ATLAS_RESOLUTIONS[0] as u32;

/// Makes a set of `res` (its height) inside wgpu's out-of-memory and validation error scopes: `Err` when the GPU's
/// limits do not allow it or wgpu reports an error while making it (the textures made are dropped again).
pub(super) fn make_set(device: &RenderDevice, queue: &RenderQueue, res: u32, slots: u32) -> Result<AtlasSet, String> {
    if !ATLAS_RESOLUTIONS.contains(&(res as i32)) {
        return Err(format!("resolution {res} is not one US can have ({ATLAS_RESOLUTIONS:?})"));
    }
    let limits = device.limits();
    if res * 2 > limits.max_texture_dimension_2d {
        return Err(format!("{}×{res} is wider than the GPU's largest texture ({})", res * 2, limits.max_texture_dimension_2d));
    }
    let wgpu = device.wgpu_device();
    let out_of_memory = wgpu.push_error_scope(ErrorFilter::OutOfMemory);
    let validation = wgpu.push_error_scope(ErrorFilter::Validation);
    let set = build_set(device, queue, res, slots);
    let invalid = bevy::tasks::block_on(validation.pop());
    let no_memory = bevy::tasks::block_on(out_of_memory.pop());
    match (no_memory, invalid) {
        (Some(e), _) | (None, Some(e)) => Err(format!("{}×{res} could not be made: {e}", res * 2)),
        (None, None) => Ok(set),
    }
}

fn build_set(device: &RenderDevice, queue: &RenderQueue, res: u32, slots: u32) -> AtlasSet {
    let usage = TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC | TextureUsages::COPY_DST;
    let mut bytes = 0u64;
    let mut make = |label: &'static str, size: [u32; 2], layers: u32, format: TextureFormat, usage: TextureUsages| {
        let texture = device.create_texture(&TextureDescriptor {
            label: Some(label),
            size: Extent3d { width: size[0], height: size[1], depth_or_array_layers: layers },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        });
        bytes += u64::from(size[0]) * u64::from(size[1]) * u64::from(layers) * u64::from(format.block_copy_size(None).unwrap_or(16));
        let dimension = if layers > 1 { TextureViewDimension::D2Array } else { TextureViewDimension::D2 };
        let view = texture.create_view(&TextureViewDescriptor { dimension: Some(dimension), ..Default::default() });
        GpuTexture { texture, view, size }
    };
    let domain = [res * 2, res];
    let mut maps: Vec<GpuTexture> = (0..FIXED_ROLES + slots as usize).map(|_| make("usim_surface_map", domain, 1, TextureFormat::Rgba32Float, usage)).collect();
    // phasecolors and phasecolorsTemp (3 layers: solid, liquid, gas).
    let colours = TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC;
    maps.extend((0..2).map(|_| make("usim_surface_phase_colors", domain, 3, TextureFormat::Rgba8Unorm, colours)));
    let normal = make("usim_surface_normalmap", domain, 1, TextureFormat::Rgba8Unorm, colours);
    let influence = make("usim_surface_influence", domain, 1, TextureFormat::R32Float, usage);
    let mut temps: Vec<GpuTexture> = (0..4).map(|_| make("usim_surface_temp", [res, res / 2], 1, TextureFormat::Rgba32Float, usage)).collect();
    temps.extend((0..4).map(|_| make("usim_surface_temp_small", [(res / 2).max(1), (res / 4).max(1)], 1, TextureFormat::Rgba32Float, usage)));
    let black = make("usim_surface_black", [4, 4], 1, TextureFormat::Rgba8Unorm, TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST);
    let scratch = make("usim_surface_scratch", [4, 4], 1, TextureFormat::Rgba32Float, usage);
    let gray = make("usim_surface_gray", [4, 4], 1, TextureFormat::Rgba8Unorm, TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST);
    // Unity's grey texture: 0.5 in every channel as 8-bit (128). The textures above start at 0 (wgpu clears them).
    queue.write_texture(
        TexelCopyTextureInfo { texture: &gray.texture, mip_level: 0, origin: Origin3d::ZERO, aspect: TextureAspect::All },
        &[128u8; 64],
        TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(16), rows_per_image: Some(4) },
        Extent3d { width: 4, height: 4, depth_or_array_layers: 1 },
    );
    let sampler = device.create_sampler(&SamplerDescriptor {
        label: Some("usim_surface_heightmap"),
        address_mode_u: AddressMode::Repeat,
        address_mode_v: AddressMode::Repeat,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        ..Default::default()
    });
    AtlasSet {
        uid: NEXT_UID.fetch_add(1, Ordering::Relaxed),
        res,
        slots,
        maps,
        influence,
        normal,
        temps,
        black,
        scratch,
        gray,
        sampler,
        bytes,
    }
}

/// One place of the pool.
pub(super) struct PoolSlot<T> {
    pub item: T,
    pub res: u32,
    /// The collision using it, if any.
    pub user: Option<u64>,
    /// Bumped each time it is handed out: an answer from an earlier user is told apart by it.
    pub generation: u32,
}

/// The pool of sets: free ones are reused (the largest first); a new one is made only while fewer than `MAX_SETS`
/// exist.
pub(super) struct Pool<T> {
    pub slots: Vec<PoolSlot<T>>,
}

impl<T> Default for Pool<T> {
    fn default() -> Self {
        Self { slots: Vec::new() }
    }
}

impl<T> Pool<T> {
    /// A set for `user`: a free one, else a new one made by `make(its index)` (which gives the set and its
    /// resolution). Returns its index and generation, and whether it was made now.
    pub(super) fn acquire(&mut self, user: u64, make: impl FnOnce(usize) -> Result<(T, u32), String>) -> Result<(usize, u32, bool), String> {
        if let Some(i) = self.slots.iter().position(|s| s.user.is_none()) {
            let s = &mut self.slots[i];
            s.user = Some(user);
            s.generation += 1;
            return Ok((i, s.generation, false));
        }
        if self.slots.len() >= MAX_SETS {
            return Err(format!("all {MAX_SETS} surface sets are in use"));
        }
        let index = self.slots.len();
        let (item, res) = make(index)?;
        self.slots.push(PoolSlot { item, res, user: Some(user), generation: 1 });
        Ok((index, 1, true))
    }

    /// The set `user` holds goes back to the pool.
    pub(super) fn release(&mut self, user: u64) {
        for s in self.slots.iter_mut().filter(|s| s.user == Some(user)) {
            s.user = None;
        }
    }

    pub(super) fn get(&self, index: usize) -> Option<&PoolSlot<T>> {
        self.slots.get(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_sets_are_one_size_smaller() {
        assert_eq!([0, 1, 2, 3].map(|i| set_resolution(i, 2048)), [2048, 1024, 1024, 1024]);
        assert_eq!(set_resolution(1, 256), 256);
        assert_eq!(SMALLEST, 256);
    }

    #[test]
    fn a_phase_colour_pair_swaps_and_nothing_else_moves() {
        let mut r = Roles::identity(4);
        assert_eq!(r.0.len(), FIXED_ROLES + 4 + 2);
        assert_eq!((role_of(Map::PhaseColors, 4), role_of(Map::PhaseColorsTemp, 4)), (Some(9), Some(10)));
        r.swap(Map::PhaseColors, Map::PhaseColorsTemp, 4);
        assert_eq!(r.0[9..], [10, 9]);
        assert_eq!(r.0[..9], (0..9).collect::<Vec<_>>()[..]);
    }

    #[test]
    fn the_pool_reuses_sets_and_makes_at_most_four() {
        let mut pool: Pool<u32> = Pool::default();
        let mut made = Vec::new();
        for user in 1..=4u64 {
            let (i, g, new) = pool
                .acquire(user, |i| {
                    made.push(i);
                    Ok((i as u32, set_resolution(i, 2048)))
                })
                .unwrap();
            assert_eq!((i, g, new), (user as usize - 1, 1, true));
        }
        assert_eq!(made, [0, 1, 2, 3]);
        assert_eq!(pool.slots.iter().map(|s| s.res).collect::<Vec<_>>(), [2048, 1024, 1024, 1024]);
        assert!(pool.acquire(5, |_| panic!("no fifth set is made")).is_err());
        // A released set is reused by the next collision, with a new generation; nothing is made.
        pool.release(2);
        let (i, g, new) = pool.acquire(6, |_| panic!("reused, not made")).unwrap();
        assert_eq!((i, g, new), (1, 2, false));
        // The largest free one first.
        pool.release(1);
        pool.release(3);
        assert_eq!(pool.acquire(7, |_| panic!()).unwrap().0, 0);
    }

    #[test]
    fn roles_swap() {
        let mut r = Roles::identity(4);
        assert_eq!(role_of(Map::Material(3), 4), Some(8));
        assert_eq!(role_of(Map::Material(4), 4), None);
        r.swap(Map::Datamap, Map::TempSurface, 4);
        r.swap(Map::Material(2), Map::TempSurface, 4);
        assert_eq!(r.0[..3], [1, 7, 2]);
        assert_eq!(r.0[7], 0);
        // A map with no role (the normal map, a seed) changes nothing.
        let before = r.clone();
        r.swap(Map::Normalmap, Map::TempSurface, 4);
        assert_eq!(r, before);
    }
}
