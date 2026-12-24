//! GPU scatter: objects standing on a planet's ground (trees now; later grass, buildings, props and
//! cars), placed and culled on the GPU. The plan is `docs/spec-vegetation-civilizations.md` ("GPU
//! scatter system"); what it learned is in its build log.
//!
//! - **Cells.** Objects belong to fixed cells of the cube-sphere quadtree at one level per class
//!   (trees: about 400-800 m on Earth). A cell's candidates come from a hash of its key and the
//!   body's seed, so the same tree always stands in the same place. A cell within range gets a slot
//!   of the pooled instance buffer and a placement job (`scatter.wesl` `place`); out of range it
//!   gives its slot back.
//! - **Standing on the drawn ground.** Every drawn terrain node under a resident cell gets a page
//!   of the GPU height atlas: its 33 x 33 vertex positions (node-local, with the height in w),
//!   remade from its height grid exactly as `build_node` makes them ([`terrain::node_vertices`]).
//!   Each cell has a small quadtree of the drawn nodes over it ([`build_cell_tree`]): an instance
//!   walks it to the node under it, and the cull pass rebuilds the triangle the ground draws there,
//!   the geomorph included. So trees sit on whatever level of ground is drawn, and follow it as
//!   nodes split, on flattened planets too (the page's frame is the node's own).
//! - **Cull.** Every frame a compute pass (`scatter.wesl` `cull`) lifts each instance, tests the
//!   view, picks mesh or impostor by distance (dithered bands) and appends it to its (model, LOD)
//!   bucket up to the bucket's cap; `finish` writes the indirect draw arguments. No CPU readback.
//! - **GPU memory** is pooled: fixed-size buffers made once (slots, pages, the cell trees, the
//!   output), so the number of GPU objects never grows.
//!
//! Step 2 of the plan scatters Megaton Rainfall's `tree_0` evenly over the land of whatever planet
//! the camera is at, when `SE_SCATTER_TEST=1` (or the dev command `scatter test`). The vegetation
//! itself (where plants grow, the species) is step 3.

pub mod earth;
mod gpu;
mod impostor;
pub(crate) mod library;
pub mod probe;
pub mod trees;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy::math::{DQuat, DVec3};
use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use se_core::planet_tiles::{CubeFace, TileKey};

use crate::camera::FlyCamera;
use crate::system::SystemBody;
use crate::terrain::{self, GRID, MAX_GEOM_LEVEL, Terrain};
use crate::universe::{ScaledSpace, UniverseSet};

pub use library::ScatterLibrary;

/// Instance slots (one per resident cell): enough for the impostors' range at Ultra with the
/// smallest cells (400 m) and the 15 % kept past it (up to about 270), the grass's cells (20-40 m
/// within 150 m: up to about 180; nearest first, they would otherwise take the far trees' slots), and
/// the cities' buildings (about 320 near cells within 7 km, up to 200 far ones within 20 km).
pub const SLOTS: u32 = 1024;
/// Candidates (and so at most instances) per cell.
pub const SLOT_CAP: u32 = 8192;
/// Pages of the height atlas (drawn nodes under resident cells).
pub const PAGES: u32 = 2048;
/// Positions plus the street exclusions per page. Each row of 32 cells
/// becomes two 16-bit halves so conversion to f32 stays exact.
pub const PAGE_VERTS: u32 = (GRID * GRID + (GRID - 1) / 2) as u32;
/// Entries of all cells' node trees.
pub const TREE_MAX: u32 = 65_536;
/// Placement jobs per frame at most (each one cell, `SLOT_CAP` threads).
pub const MAX_JOBS: u32 = 24;
/// A tree leaf entry's flag; the rest is the page, `NO_PAGE` when the ground there has none.
pub const LEAF: u32 = 0x8000_0000;
pub const NO_PAGE: u32 = 0x7FFF_FFFF;

/// Distances (m, Ultra) of the tree class.
#[derive(Clone, Copy, Debug)]
pub struct LodDistances {
    /// The meshes draw to here; their dithered hand-over to the impostors is `band` wide below it.
    pub mesh_far: f32,
    pub band: f32,
    /// The impostors draw to here (fading over `band` * 4).
    pub impostor_far: f32,
    /// From `thin_start` to `thin_end` three trees in four fade out and the fourth grows to keep the
    /// cover (twice the size: four times the crown's area).
    pub thin_start: f32,
    pub thin_end: f32,
}

impl Default for LodDistances {
    fn default() -> Self {
        LodDistances { mesh_far: 250.0, band: 15.0, impostor_far: 3000.0, thin_start: 1000.0, thin_end: 1500.0 }
    }
}

/// What the Vegetation and Cities settings (graphics.rs, 0 Off, 1 Low, 2 High, 3 Ultra) set: the
/// trees' distances, the grass's range (0: none), the near and far buildings' ranges (m). Ultra is
/// what the plan's budget was measured with; High about half its objects, Low less again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Levels {
    pub veg: u32,
    pub city: u32,
    pub lod: LodDistances,
    pub grass_range: f32,
    pub build_range: f64,
    pub far_range: f64,
    /// The street objects' range (m; `STREET_RANGE_M` at Ultra).
    pub street_range: f32,
}

impl Levels {
    pub fn new(veg: u32, city: u32) -> Self {
        let (lod, grass_range) = match veg {
            0 | 1 => (LodDistances { mesh_far: 100.0, band: 10.0, impostor_far: 1500.0, thin_start: 500.0, thin_end: 750.0 }, 0.0),
            2 => (LodDistances { mesh_far: 170.0, band: 12.0, impostor_far: 2200.0, thin_start: 750.0, thin_end: 1100.0 }, 80.0),
            _ => (LodDistances::default(), GRASS_RANGE_M),
        };
        let (build_range, far_range) = match city {
            0 | 1 => (3000.0, 9000.0),
            2 => (5000.0, 14000.0),
            _ => (BUILD_RANGE_M, FAR_RANGE_M),
        };
        // (`SE_STREET=0`: no street objects, for comparisons.)
        static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let off = *OFF.get_or_init(|| std::env::var("SE_STREET").is_ok_and(|v| v == "0"));
        let street_range = match city {
            _ if off => 0.0,
            0 => 0.0,
            1 => 100.0,
            2 => 150.0,
            _ => STREET_RANGE_M,
        };
        Levels { veg: veg.min(3), city: city.min(3), lod, grass_range, build_range, far_range, street_range }
    }
}

impl PartialEq for LodDistances {
    fn eq(&self, o: &Self) -> bool {
        (self.mesh_far, self.band, self.impostor_far, self.thin_start, self.thin_end) == (o.mesh_far, o.band, o.impostor_far, o.thin_start, o.thin_end)
    }
}

/// How far below the drawn ground a tree's base stands (m): the soils' "3D stones" move the near
/// ground up and down by decimetres that the pages do not hold.
const SINK_M: f32 = 0.4;
/// Mean ground area (m^2) per tree in the step 2 test (even cover).
const TEST_AREA_PER_TREE: f64 = 900.0;
/// Ground area (m^2) per tree in the densest forest (MR's trees: 12-30 m tall, crowns 11-22 m).
const FOREST_AREA_PER_TREE: f64 = 90.0;

/// How a body's plants are decided (`scatter.wesl` `Body::veg.x`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VegKind {
    /// No land plants.
    #[default]
    None = 0,
    /// The step 2 test: an even cover of one tree over any land.
    Test = 1,
    /// SE's terra generator's climate bands (planet.wesl `se_terra_weights`, `surface_class.wesl`).
    SeTerra = 2,
    /// A colour map's forests, grassland and steppe (Earth's: `earth.rs`).
    Map = 3,
}

/// Whether a body's catalog Life gives it land plants: multicellular (organic or exotic) life whose
/// biome takes in land (`Terrestrial`, `Marine/Terrestrial`). Unicellular life keeps the ground's
/// colours only; ocean-only life has no land plants.
pub fn land_plants(block: &se_core::sc::Block) -> bool {
    se_core::body_params::LifeParams::all_from_body(block).iter().any(|l| {
        let class = l.class.as_deref().unwrap_or("").to_ascii_lowercase();
        let kind = l.kind.as_deref().unwrap_or("").to_ascii_lowercase();
        let biome = l.biome.as_deref().unwrap_or("").to_ascii_lowercase();
        (class == "organic" || class == "exotic") && (kind.contains("multi") || kind.contains("intelligent")) && biome.contains("terrestrial")
    })
}

pub struct ScatterPlugin;

impl Plugin for ScatterPlugin {
    fn build(&self, app: &mut App) {
        let test = std::env::var("SE_SCATTER_TEST").is_ok_and(|v| v != "0");
        let debug = std::env::var("SE_SCATTER_DEBUG").is_ok_and(|v| v != "0");
        let off = std::env::var("SE_SCATTER").is_ok_and(|v| v == "0");
        app.insert_resource(Scatter { enabled: !off, test, debug, ..default() })
            .init_resource::<ScatterFrame>()
            .add_plugins(ExtractResourcePlugin::<ScatterFrame>::default())
            .add_plugins(library::LibraryPlugin)
            .add_systems(PostUpdate, update_scatter.after(UniverseSet::FloatingOrigin));
        probe::build(app);
        gpu::build(app);
    }
}

/// A resident cell.
struct CellSlot {
    slot: u32,
    used: u64,
    job: PlaceJob,
}

/// A page of the height atlas.
struct PageSlot {
    page: u32,
    used: u64,
    snow: u32,
}

/// The layout in the previous active ScatterFrame. Keep the exact jobs in
/// slot traversal order so a recycled slot or a change of class invalidates it.
#[derive(Default)]
struct CellLayout {
    resident: Vec<(TileKey, u32, PlaceJob)>,
    frame: Option<u64>,
}

/// The main-world state: which cells and pages are resident.
#[derive(Resource, Default)]
pub struct Scatter {
    /// On (the vegetation).
    pub enabled: bool,
    /// The step 2 test (`SE_SCATTER_TEST=1`, dev command `scatter test`): MR's trees evenly on any land.
    pub test: bool,
    /// The library is ready (MR's models read and their impostors baked): the ground draws its
    /// forest floor and canopy only then (terrain.rs).
    pub ready: bool,
    /// The flora the active body wants (a generated life planet's: `library.rs` makes it), and
    /// whether the library holds it (until then the ground draws no forest floor: terrain.rs).
    pub flora_want: Option<library::FloraWant>,
    pub flora_ready: bool,
    body: Option<Entity>,
    seed: u32,
    /// How the body's plants are decided.
    veg: VegKind,
    /// The colour map's plants around the camera (`VegKind::Map`).
    earth: earth::EarthVeg,
    /// The camera stood outside that patch last frame (a jump of hundreds of km: a Go To, a place, the sandbox's
    /// start): what was placed meanwhile read nothing, or another place's map. `replace` counts the patches that
    /// reached it again; the render world then places every slot anew (`ScatterFrame::replace`).
    uncovered: bool,
    replace: u32,
    /// The wind at the camera (body frame, m/s), worked out every second.
    wind: DVec3,
    wind_frame: u64,
    /// The season (`season_of`), worked out with the wind and at once after a jump in the date, and
    /// the date (JD) it was worked out for.
    season: Vec4,
    season_jd: f64,
    cells: HashMap<TileKey, CellSlot>,
    /// The buildings' cells (cities) by class (1 near, 2 far), sharing the slots with the plants'.
    bcells: HashMap<(TileKey, u32), CellSlot>,
    free_slots: Vec<u32>,
    pages: HashMap<TileKey, PageSlot>,
    free_pages: Vec<u32>,
    frame: u64,
    /// Warned once that the atlas is full.
    warned_pages: bool,
    /// `SE_SCATTER_DEBUG=1`: log the resident cells and pages every 120 frames.
    debug: bool,
    /// Every ancestor of the terrain's drawn nodes, for the cells' trees, and the terrain's
    /// `visible_rev` it was made for.
    split: HashSet<TileKey>,
    split_rev: Option<u64>,
    layout: CellLayout,
    pub lod: LodDistances,
    /// The Vegetation and Cities settings' distances (`None` until the first frame reads them).
    pub levels: Option<Levels>,
}

impl Scatter {
    /// The Vegetation setting is not Off (the ground's forest floor and canopy go with the trees).
    pub fn plants_on(&self) -> bool {
        self.levels.is_none_or(|l| l.veg > 0)
    }

    /// The street objects' range on `terrain` (m) while this scatter draws them there, else 0.
    pub fn street_range_on(&self, terrain: &Terrain) -> f32 {
        let lv = self.levels();
        let kind = veg_kind(false, terrain);
        let towns = matches!(kind, VegKind::SeTerra | VegKind::None) || (kind == VegKind::Map && self.earth.lights.is_some());
        if self.enabled && self.ready && !self.test && lv.city > 0 && towns && terrain.civ.is_some_and(|c| c.0 >= 2) && !terrain.domes {
            lv.street_range
        } else {
            0.0
        }
    }

    fn levels(&self) -> Levels {
        self.levels.unwrap_or_else(|| Levels::new(3, 3))
    }

    /// The body the objects stand on (the nearest with land, in linear space), once its cells are made.
    pub fn body(&self) -> Option<Entity> {
        self.body
    }

    /// Starts over with the body (after a switch of the test or of the vegetation).
    pub fn reset_body(&mut self) {
        self.reset();
    }

    fn residents(&self) -> impl Iterator<Item = (TileKey, u32, PlaceJob)> + '_ {
        self.cells.iter().map(|(k, c)| (*k, c.slot, c.job))
            .chain(self.bcells.iter().map(|(k, c)| (k.0, c.slot, c.job)))
    }

    fn cached_layout(&self, rev: u64) -> Option<u64> {
        let frame = self.layout.frame?;
        (self.split_rev == Some(rev) && self.layout.resident.len() == self.cells.len() + self.bcells.len()
            && self.residents().eq(self.layout.resident.iter().copied())).then_some(frame)
    }

    fn reset(&mut self) {
        self.cells.clear();
        self.bcells.clear();
        self.pages.clear();
        self.free_slots = (0..SLOTS).rev().collect();
        self.free_pages = (0..PAGES).rev().collect();
        self.body = None;
        self.split_rev = None;
        self.layout = default();
        self.earth = default();
    }

    /// The page holding node `key`, allocated (and queued for upload) when new. `None` when the
    /// atlas is full of pages used this frame.
    fn page(&mut self, key: TileKey, terrain: &Terrain, uploads: &mut Vec<(u32, Arc<Vec<[f32; 4]>>)>) -> Option<u32> {
        let frame = self.frame;
        if let Some(p) = self.pages.get_mut(&key) {
            p.used = frame;
            return Some(p.page);
        }
        let grid = terrain.node_grid(&key)?;
        let page = match self.free_pages.pop() {
            Some(p) => p,
            None => {
                // The least recently used page not used this frame.
                let (&old, _) = self.pages.iter().filter(|(_, p)| p.used < frame).min_by_key(|(_, p)| p.used)?;
                self.pages.remove(&old).map(|p| p.page)?
            }
        };
        let mut vertices = terrain::node_vertices(key, terrain.radius, grid);
        for rows in terrain.town_blocks(&key).unwrap_or(&[0; GRID - 1]).chunks_exact(2) {
            vertices.push([(rows[0] & 65535) as f32, (rows[0] >> 16) as f32, (rows[1] & 65535) as f32, (rows[1] >> 16) as f32]);
        }
        debug_assert_eq!(vertices.len(), PAGE_VERTS as usize);
        uploads.push((page, Arc::new(vertices)));
        self.pages.insert(key, PageSlot { page, used: frame, snow: terrain.snow_corners(&key) });
        Some(page)
    }
}

/// Per resident cell, what the cull pass reads (`scatter.wesl` `Cell`).
#[derive(Clone, Copy, Default, Debug, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct CellGpu {
    /// The ellipsoid's up at the cell's centre (render frame).
    pub up: [f32; 3],
    /// The cell's node tree's root entry.
    pub root: u32,
    /// Where the cell lies in a coarser drawn node: its column and row offsets in it, and (bits 0-7)
    /// the level difference (0 when the drawn nodes are the cell's level or finer); bit 8 set when the
    /// slot holds a placed cell this frame.
    pub off: [u32; 2],
    pub shift_live: u32,
    /// The cell's placement seed (the cull pass re-derives each instance from it and its number).
    pub seed: u32,
    /// Its corner in the city layout's frame and edge (`PlaceJob`), its metric at its middle: the cars
    /// are worked out from them every frame (`scatter.wesl` `cull_cars`), the probe's building ids too
    /// (`probe.rs`), with its cube face.
    pub tile: [i32; 2],
    pub local: [f32; 2],
    pub edge: f32,
    pub k: f32,
    pub face: f32,
    pub pad: f32,
}

impl CellGpu {
    pub const LIVE: u32 = 0x100;
}

/// Per page, per frame (`scatter.wesl` `PageInfo`).
#[derive(Clone, Copy, Default, Debug, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct PageGpu {
    /// The node's centre relative to the camera (render frame, render units).
    pub t: [f32; 3],
    /// The geomorph's split distance (m; 0: no morph).
    pub split_m: f32,
    /// The camera in the node's frame (body frame on the sphere, m from the node's centre).
    pub cam: [f32; 3],
    /// Local snow at the four corners in UV order, packed as four unorm8.
    pub snow: u32,
    /// The node's centre direction (body frame, the sphere's).
    pub dir: [f32; 3],
    pub split: f32,
}

/// A placement job (`scatter.wesl` `Job`).
#[derive(Clone, Copy, Default, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct PlaceJob {
    pub slot: u32,
    pub face: u32,
    pub level: u32,
    pub row: u32,
    pub col: u32,
    /// The chance a candidate is kept.
    pub keep: f32,
    pub seed: u32,
    /// The models its candidates take: the first, and how many in the high 16 bits.
    pub models: u32,
    /// 0 plants, 1 buildings near, 2 far (cities: one candidate a point of a 90 x 90 grid over the
    /// cell), 3 street objects.
    pub kind: u32,
    /// The cell's corner in the city layout's frame (`city.wesl`): its 4,096 m tile of face metres,
    /// the corner's face metres in it, and the cell's edge in face metres.
    pub tile: [i32; 2],
    pub local: [f32; 2],
    pub edge: f32,
}

/// The body the objects stand on, per frame.
#[derive(Clone, Default, Debug)]
pub struct BodyFrame {
    /// Body frame (sphere) to render frame: orientation x the ellipsoid's axes x the space's scale.
    pub m: Mat3,
    /// The body's centre relative to the camera (render frame).
    pub centre: Vec3,
    pub radius_m: f32,
    /// Minimum elevation for dry land above the terrain datum, in metres.
    pub land_min_m: f32,
    pub light: terrain::PatchLight,
    pub uniform: terrain::PlanetUniform,
    /// The atmosphere tables (inscatter, transmittance, irradiance), if the body has them.
    pub atmosphere: Option<(Handle<Image>, Handle<Image>, Handle<Image>)>,
    pub veg: VegKind,
    /// SE's climate parameters (`BiomeUniform::climate`) and the biomes' flags.
    pub climate: [Vec4; 8],
    pub biome_flags: Vec4,
    /// Towards the star in the body frame (the ground's `g_sun_body`).
    pub sun_body: Vec3,
    /// The trees' season (`season_of`; zero without seasons).
    pub season: Vec4,
    /// `VegKind::Map`: the plants' patch (classes, colour) and its frame (centre and tan of the
    /// half-angle, then its two axes).
    pub patch: Option<Handle<Image>>,
    /// The lights map over the patch (Earth's towns for the cities).
    pub patch_lights: Option<Handle<Image>>,
    pub patch_frame: [Vec4; 3],
    /// The wind (render frame, m/s).
    pub wind: Vec3,
    /// SE's forest slot colour (`BiomeUniform::color[11]`, linear), the trees' colour on its terra
    /// worlds, and the gain from the trees' tint colour to the ground's look (`scatter_draw.wesl`).
    pub forest: Vec4,
    /// SE's grass slot colour (`color[10]`), the grass's there; the first grass model and how many.
    pub grass: Vec4,
    pub grass_models: UVec2,
    /// Earth's species' first model, the flora's, 1 when the flora is this body's, the buildings' box
    /// model; the ground's relief (m) for the flora's highland species.
    pub species: UVec4,
    pub relief_m: f32,
    pub tint_gain: Vec3,
    /// The body's civilization (cities): x its level (0 none), y the culture seed (fraction, as the
    /// ground's `civ.y`), z its grid turn, w the radius (m); `city2` x the buildings' range (m), y 1
    /// under `SE_CITY_TEST`, z the ground's lowest point and w its height range (m, the towns' land).
    pub city: Vec4,
    pub city2: Vec4,
    /// The culture's light colour (its brightest channel 1; 6 bits a channel, r * 4096 + g * 64 + b):
    /// level 3's windows, light strips.
    pub civ_light: u32,
    /// A colony without air: its towns under domes (`Terrain::domes`).
    pub domes: bool,
    /// The far buildings' range (m; the Cities setting's).
    pub far_range: f32,
    /// The street objects' range (m; the Cities setting's).
    pub street_range: f32,
    /// A collision's draw maps on this body (`throw::SurfaceDraw`): the dent the objects stand on and where they are
    /// gone (`scatter.wesl` `drawn_vertex`, the cull); `None` on every other body.
    pub surface: Option<crate::throw::GroundMaps>,
}

/// What the render world needs this frame (extracted).
#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
pub struct ScatterFrame {
    pub active: bool,
    /// Every resident cell's placement, nearest first (the render world places the new ones).
    pub jobs: Vec<PlaceJob>,
    /// Counts the times every slot must be placed again (`Scatter::replace`: the map's patch didn't reach the camera).
    pub replace: u32,
    pub page_uploads: Vec<(u32, Arc<Vec<[f32; 4]>>)>,
    /// Indexed by page (up to the highest used).
    pub pages: Arc<Vec<PageGpu>>,
    /// Indexed by slot (up to the highest used).
    pub cells: Arc<Vec<CellGpu>>,
    pub tree: Arc<Vec<u32>>,
    pub body: BodyFrame,
    pub lod: LodDistances,
    pub sink: f32,
    /// The scatter's clock (s), for the wind.
    pub time: f32,
    /// The ground's clock (its `globals.time`), for the traffic.
    pub traffic: f32,
    /// Whether any cell of street objects is resident (else their draws are left out).
    pub streets: bool,
    /// The mod's probe this frame (`probe.rs`; `None` with the mod off).
    pub probe: Option<probe::ProbeFrame>,
    /// The mod's broken buildings (step 10; `None` with none: the render world then writes the count 0 once).
    pub broken: Option<probe::BrokenFrame>,
}

/// A cell's largest real edge (m): cells are the nodes of the cube-sphere quadtree split until
/// their edges are no longer than this, so every cell is 400-800 m across wherever it lies on the
/// cube (one fixed level would give cells differing nine times in area: the cube's corners and the
/// level's rounding).
pub const CELL_EDGE_M: f64 = 800.0;

/// Cities (the plan's step 7): buildings stand within this range (m) of the camera, one a lot of
/// the city layout (`city.wesl`), in the plants' 800 m cells (a cell of their own class).
pub const BUILD_RANGE_M: f64 = 7000.0;
/// The far buildings (the tall ones alone, from 85 % of the near range) to this range (m), in cells
/// of at most this edge (m): the city's skyline from afar.
pub const FAR_RANGE_M: f64 = 20000.0;
const FAR_EDGE_M: f64 = 3200.0;
/// The street objects (lamps, furniture, cars: Megaton Rainfall's 150 m) stand within this range (m) of
/// the camera at Ultra, in cells of their own (kind 3).
pub const STREET_RANGE_M: f32 = 250.0;
/// The city layout's tile of face metres (`city.wesl` CITY_TILE, the ground's `SOIL_WRAP_M`).
const CITY_TILE_M: f64 = 4096.0;

/// `SE_CITY_TEST=1` (tests only): a civilization's towns cover all its suitable land (the ground's
/// streets and the buildings), to check them anywhere.
pub fn city_test() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("SE_CITY_TEST").is_ok_and(|v| v == "1"))
}

/// Whether the active body's buildings are placed: a civilization on a generated planet (its towns
/// from the settlement field) or on Earth (from its lights map), the library holding the box, and
/// not the test cover.
fn buildings_on(sc: &Scatter, lib: &ScatterLibrary, terrain: &Terrain) -> bool {
    if sc.levels().city == 0 {
        return false;
    }
    let towns = matches!(sc.veg, VegKind::SeTerra | VegKind::None) || (sc.veg == VegKind::Map && sc.earth.lights.is_some());
    terrain.civ.is_some() && towns && (lib.building as usize) < lib.models.len()
}

/// Grass: cells of at most this edge (m) within this range of the camera (Megaton Rainfall's 140-150
/// m), about this many tufts a square metre (MR: 2.2), shrinking to nothing over the last 10 m.
pub const GRASS_EDGE_M: f64 = 40.0;
pub const GRASS_RANGE_M: f32 = 120.0;
const GRASS_PER_M2: f64 = 2.5;

/// The longest edge (m) of node `key` on a sphere of radius `r` (chords of its corners).
fn node_edge(key: TileKey, r: f64) -> f64 {
    let (u0, v0, s) = key.uv_rect();
    let p = |a: f64, b: f64| key.face.uv_to_dir(u0 + a * s, v0 + b * s);
    let (a, b, c, d) = (p(0.0, 0.0), p(1.0, 0.0), p(0.0, 1.0), p(1.0, 1.0));
    [(a, b), (a, c), (b, d), (c, d)].iter().map(|(x, y)| (*x - *y).length()).fold(0.0, f64::max) * r
}

/// Whether node `key` is a cell (no longer split) on a body of radius `r`.
fn is_cell(key: TileKey, r: f64, edge: f64) -> bool {
    key.level >= MAX_GEOM_LEVEL || node_edge(key, r) <= edge
}

/// Angular radius (rad) of node `key` about its centre direction.
fn angular_radius(key: TileKey) -> f64 {
    let (u0, v0, s) = key.uv_rect();
    let c = key.center_dir();
    [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)]
        .iter()
        .map(|&(a, b)| key.face.uv_to_dir(u0 + a * s, v0 + b * s).dot(c).clamp(-1.0, 1.0).acos())
        .fold(0.0, f64::max)
}

// Trees, grass, buildings and streets each walk the same six faces twice,
// for visible cells and the slightly wider retention range. A cell's cone
// depends only on its key. Its exact distance is common to all those walks.
struct CellReach {
    center: DVec3,
    angle: f64,
    distance: f64,
    generation: u64,
}

#[derive(Default)]
pub(crate) struct CellSearch {
    cones: bevy::platform::collections::HashMap<TileKey, CellReach>,
    generation: u64,
    dir: DVec3,
    height: f64,
    radius: f64,
}

impl CellSearch {
    fn begin(&mut self, dir: DVec3, height: f64, radius: f64) {
        // Keep a moving neighbourhood, not the history of the whole trip.
        if self.cones.len() >= 8192 {
            self.cones.retain(|_, c| c.generation == self.generation);
        }
        if self.dir != dir || self.height != height || self.radius != radius {
            self.generation += 1;
            self.dir = dir;
            self.height = height;
            self.radius = radius;
        }
    }

    fn distance(&mut self, key: TileKey) -> f64 {
        let c = self.cones.entry(key).or_insert_with(|| CellReach {
            center: key.center_dir(),
            angle: angular_radius(key),
            distance: 0.0,
            generation: self.generation.wrapping_sub(1),
        });
        if c.generation != self.generation {
            let ang = c.center.dot(self.dir).clamp(-1.0, 1.0).acos();
            let ground = (ang - c.angle).max(0.0) * self.radius;
            c.distance = (ground * ground + self.height * self.height).sqrt();
            c.generation = self.generation;
        }
        c.distance
    }

    fn walk(&mut self, key: TileKey, range: f64, edge: f64, out: &mut Vec<(TileKey, f64)>) {
        let d = self.distance(key);
        if d > range {
            return;
        }
        if is_cell(key, self.radius, edge) {
            out.push((key, d));
            return;
        }
        for child in key.children() {
            self.walk(child, range, edge, out);
        }
    }

    fn find(&mut self, range: f64, edge: f64, out: &mut Vec<(TileKey, f64)>) {
        if self.height <= range {
            for face in CubeFace::ALL {
                self.walk(TileKey::root(face), range, edge, out);
            }
        }
    }
}

/// Builds cell `cell`'s tree of drawn nodes into `tree`; returns (root, column/row offset in a
/// coarser drawn node, level difference). Leaves hold pages (`page` allocates them).
///
/// `split` holds every ancestor of a drawn node: a node neither drawn nor in it has no drawn ground
/// under it (past the horizon), and is a leaf without a page instead of a tree down to the deepest
/// level (which filled the tree buffer).
fn build_cell_tree(
    cell: TileKey,
    drawn: &[TileKey],
    split: &HashSet<TileKey>,
    tree: &mut Vec<u32>,
    page: &mut dyn FnMut(TileKey) -> Option<u32>,
) -> (u32, [u32; 2], u32) {
    let leaf = |p: Option<u32>| LEAF | p.unwrap_or(NO_PAGE);
    // A drawn node at the cell's level or coarser covers it all.
    for l in (0..=cell.level).rev() {
        let anc = cell.ancestor_at(l);
        if drawn.binary_search(&anc).is_ok() {
            let d = (cell.level - l) as u32;
            let root = tree.len() as u32;
            tree.push(leaf(page(anc)));
            return (root, [cell.col - (anc.col << d), cell.row - (anc.row << d)], d);
        }
    }
    fn fill(
        key: TileKey,
        at: usize,
        drawn: &[TileKey],
        split: &HashSet<TileKey>,
        tree: &mut Vec<u32>,
        page: &mut dyn FnMut(TileKey) -> Option<u32>,
    ) {
        if drawn.binary_search(&key).is_ok() {
            tree[at] = LEAF | page(key).unwrap_or(NO_PAGE);
            return;
        }
        if !split.contains(&key) || key.level >= MAX_GEOM_LEVEL || tree.len() + 4 > TREE_MAX as usize {
            tree[at] = LEAF | NO_PAGE;
            return;
        }
        let first = tree.len();
        tree.extend([0; 4]);
        tree[at] = first as u32;
        // Children in the shader's order: index = 2 * (row bit) + (column bit).
        for q in 0..4u32 {
            let child = TileKey { face: key.face, level: key.level + 1, row: key.row * 2 + q / 2, col: key.col * 2 + q % 2 };
            fill(child, first + q as usize, drawn, split, tree, page);
        }
    }
    let root = tree.len();
    tree.push(0);
    fill(cell, root, drawn, split, tree, page);
    (root as u32, [0, 0], 0)
}

/// A u32 hash of a cell key and the body's seed (the placement's per-cell seed).
fn cell_seed(key: TileKey, body_seed: u32) -> u32 {
    let mut h = body_seed ^ 0x9E37_79B9;
    for v in [key.face as u32, key.level as u32, key.row, key.col] {
        h ^= v.wrapping_mul(0x85EB_CA6B);
        h = h.rotate_left(13).wrapping_mul(5).wrapping_add(0xE654_6B64);
    }
    h
}

/// Area (m^2) of cell `key` on a sphere of radius `r`: its solid angle (the cube's cells differ
/// about 5x across a face).
fn cell_area(key: TileKey, r: f64) -> f64 {
    let (u0, v0, s) = key.uv_rect();
    let p = |a: f64, b: f64| key.face.uv_to_dir(u0 + a * s, v0 + b * s);
    // Two spherical triangles (Van Oosterom & Strackee).
    let tri = |a: DVec3, b: DVec3, c: DVec3| {
        let num = a.dot(b.cross(c)).abs();
        let den = 1.0 + a.dot(b) + b.dot(c) + c.dot(a);
        2.0 * num.atan2(den)
    };
    let (a, b, c, d) = (p(0.0, 0.0), p(1.0, 0.0), p(0.0, 1.0), p(1.0, 1.0));
    (tri(a, b, d) + tri(a, d, c)) * r * r
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn update_scatter(
    gfx: Res<crate::graphics::GraphicsSettings>,
    mut sc: ResMut<Scatter>,
    mut out: ResMut<ScatterFrame>,
    cam: Res<FlyCamera>,
    space: Res<ScaledSpace>,
    time: Res<Time>,
    lib: Res<ScatterLibrary>,
    data: Option<Res<crate::data::SeData>>,
    sim: Res<crate::universe::SimTime>,
    mut images: ResMut<Assets<Image>>,
    bodies: Query<(Entity, &SystemBody, &Terrain)>,
    stars: Query<&SystemBody>,
    surface_draw: Res<crate::throw::SurfaceDraw>,
    mut search: Local<CellSearch>,
) {
    out.jobs.clear();
    out.page_uploads.clear();
    out.active = false;
    // Wrapped at 200 pi s: the wind's frequencies are whole multiples of 0.01 rad/s, so its sines
    // never jump at the wrap (Bevy's own wrap is an hour).
    out.time = (time.elapsed_secs_f64() % (200.0 * std::f64::consts::PI)) as f32;
    out.traffic = time.elapsed_secs_wrapped();
    out.streets = false;
    sc.ready = lib.ready();
    sc.flora_ready = sc.flora_want.is_none_or(|w| lib.has_flora(w.key));
    if sc.free_slots.is_empty() && sc.cells.is_empty() && sc.bcells.is_empty() {
        sc.reset();
    }
    if !sc.enabled || !lib.ready() {
        if sc.body.is_some() {
            sc.reset();
        }
        return;
    }
    // The Vegetation and Cities settings. The cells follow the new ranges by themselves (those out of
    // range go, new ones come); starting over would also drop Earth's plants' patch, and nothing
    // would draw until it was made again.
    let want = Levels::new(gfx.quality.vegetation, gfx.quality.cities);
    if sc.levels != Some(want) {
        if sc.levels.is_some() {
            info!("scatter: vegetation {} cities {}", want.veg, want.city);
        }
        sc.levels = Some(want);
        sc.lod = want.lod;
    }
    let lv = want;
    sc.frame += 1;
    let lod = sc.lod;
    let range = lod.impostor_far as f64 + 50.0;
    // The body whose ground is nearest (it is drawn in linear space).
    let best = bodies
        .iter()
        // Bodies with land: not stars, nor giants (gas and ice giants, brown dwarfs: terrain.rs's test).
        .filter(|(_, b, t)| !b.star && !b.gone && !t.proc.kind.is_giant() && t.surf_gen.classes.bulk < se_core::surface_gen::bulk::NEPTUNE)
        // (In the terrain's units: a body drawn scaled, `throw::BodyOverrides`, has its scatter scaled with it.)
        .map(|(e, b, t)| (e, b, t, cam.pos.delta_m(b.pos).length() / b.scale() - t.radius))
        // (A civilization's skyline shows from its far buildings' range, over high ground too.)
        .filter(|x| x.3 < (range * 4.0).max(if x.2.civ.is_some() { lv.far_range * 1.5 } else { 0.0 }))
        .min_by(|a, b| a.3.total_cmp(&b.3));
    let Some((entity, body, terrain, _)) = best else {
        if sc.body.is_some() {
            sc.reset();
        }
        return;
    };
    let rel = cam.pos.delta_m(body.pos);
    let k = space.factor(rel.length());
    if (k - 1.0).abs() > 1e-9 || terrain.drawn_nodes().is_empty() {
        return;
    }
    if sc.body != Some(entity) {
        sc.reset();
        sc.body = Some(entity);
        sc.seed = (terrain.proc.seed as u32) ^ (terrain.radius as u32).rotate_left(7);
        sc.veg = veg_kind(sc.test, terrain);
        sc.flora_want = (sc.veg == VegKind::SeTerra).then(|| flora_want(body, terrain, data.as_deref()));
        info!("scatter: {:?} on the body at {:.0} km radius", sc.veg, terrain.radius / 1000.0);
    }
    // (A body without plants may still have a civilization's buildings: a level 4 civilization's
    // colonies on airless moons.)
    let plants = sc.veg != VegKind::None && lv.veg > 0;
    if !plants && (terrain.civ.is_none() || lv.city == 0) {
        return;
    }
    let r = terrain.radius;
    // The camera in the body frame, on the sphere the terrain is built on.
    let cam_body = body.from_drawn(body.orient.inverse() * rel);
    let dir = cam_body.normalize();
    let ground = terrain.ground_height(dir).unwrap_or(0.0);
    let height = (cam_body.length() - r - ground).max(0.0);
    if sc.veg == VegKind::Map {
        // The colour map's plants around the camera; nothing until the first patch is made.
        let (Some(d), Some(layers)) = (data.as_deref(), terrain.tile_layers()) else { return };
        let Some(color) = layers.color.as_ref() else { return };
        sc.earth.update(&d.vfs, color, layers.water.as_ref(), layers.lights.as_ref(), r, dir, &mut images);
        if sc.earth.color.is_none() {
            return;
        }
        // Cells placed while the patch didn't reach the camera hold nothing (no trees, no town: New York stood empty
        // round a player set down there from another continent, only its far skyline placed late enough to show).
        // The patch that reaches it again places them all anew.
        let covered = sc.earth.covers(r, dir);
        if covered && sc.uncovered {
            sc.replace += 1;
        }
        sc.uncovered = !covered;
    }
    out.replace = sc.replace;
    // The wind the trees sway in: the derived weather's at the camera, near the ground.
    let sun_body = (body.orient.inverse() * terrain.body_light.sun_dir.truncate().as_dvec3()).normalize_or_zero();
    if sc.frame >= sc.wind_frame + 60 || sc.wind_frame == 0 {
        sc.wind_frame = sc.frame;
        sc.wind = data.as_deref().map_or(DVec3::ZERO, |d| crate::volumetric_clouds::wind_at(d, body, terrain, dir, sun_body, sim.jd));
    }
    if sc.wind_frame == sc.frame || (sim.jd - sc.season_jd).abs() > 0.5 {
        let sun_dir = terrain.body_light.sun_dir.truncate().as_dvec3();
        sc.season = data.as_deref().map_or(Vec4::ZERO, |d| season_of(&d.catalog, body, &stars, sun_dir, sim.jd));
        sc.season_jd = sim.jd;
    }
    search.begin(dir, height, r);
    let mut wanted = Vec::new();
    // Keep cells a little past the range (no thrashing at the edge).
    let mut keep: Vec<(TileKey, f64)> = Vec::new();
    if plants {
        search.find(range, CELL_EDGE_M, &mut wanted);
        search.find(range * 1.15, CELL_EDGE_M, &mut keep);
    }
    // The grass's finer cells near the camera (not in the test).
    let mut grass_cells = bevy::platform::collections::HashSet::new();
    if plants && sc.veg != VegKind::Test && lib.grass > 0 && lv.grass_range > 0.0 {
        let mut g = Vec::new();
        search.find(lv.grass_range as f64 + 10.0, GRASS_EDGE_M, &mut g);
        grass_cells.extend(g.iter().map(|c| c.0));
        wanted.extend(g);
        let mut gk = Vec::new();
        search.find((lv.grass_range as f64 + 10.0) * 1.15, GRASS_EDGE_M, &mut gk);
        keep.extend(gk);
    }
    let keep: bevy::platform::collections::HashSet<TileKey> = keep.into_iter().map(|c| c.0).collect();
    sc.cells.retain(|k, _| keep.contains(k));
    // The buildings' cells (a civilization's generated planet; not in the test).
    let mut bwanted: Vec<(TileKey, f64, u32)> = Vec::new();
    if buildings_on(&sc, &lib, terrain) {
        let (mut near, mut far, mut nk, mut fk) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        search.find(lv.build_range, CELL_EDGE_M, &mut near);
        search.find(lv.far_range, FAR_EDGE_M, &mut far);
        bwanted.extend(near.into_iter().map(|(k, d)| (k, d, 1)));
        // Not the far cells wholly inside the near buildings' range (they would draw none there).
        bwanted.extend(far.into_iter().filter(|&(k, d)| d + node_edge(k, r) * 1.5 > lv.build_range * 0.85).map(|(k, d)| (k, d, 2)));
        search.find(lv.build_range * 1.15, CELL_EDGE_M, &mut nk);
        search.find(lv.far_range * 1.15, FAR_EDGE_M, &mut fk);
        // The street objects' cells: towns of level 2 and up, not a colony's under its domes.
        let mut sk = Vec::new();
        if lv.street_range > 0.0 && terrain.civ.is_some_and(|c| c.0 >= 2) && !terrain.domes {
            let mut st = Vec::new();
            search.find(lv.street_range as f64, CELL_EDGE_M, &mut st);
            search.find(lv.street_range as f64 * 1.15, CELL_EDGE_M, &mut sk);
            out.streets = !st.is_empty();
            bwanted.extend(st.into_iter().map(|(k, d)| (k, d, 3)));
        }
        let bk: bevy::platform::collections::HashSet<(TileKey, u32)> = nk.into_iter().map(|c| (c.0, 1)).chain(fk.into_iter().map(|c| (c.0, 2))).chain(sk.into_iter().map(|c| (c.0, 3))).collect();
        sc.bcells.retain(|k, _| bk.contains(k));
    } else {
        sc.bcells.clear();
    }
    let mut used = [false; SLOTS as usize];
    for c in sc.cells.values().chain(sc.bcells.values()) {
        used[c.slot as usize] = true;
    }
    sc.free_slots.clear();
    sc.free_slots.extend((0..SLOTS).rev().filter(|&s| !used[s as usize]));
    // New cells, nearest first. Every resident cell's job goes to the render world, nearest first:
    // it places the slots it has not placed yet, a few a frame (`gpu.rs` `prepare`), so a job is
    // never lost while the passes are not ready.
    wanted.sort_by(|a, b| a.1.total_cmp(&b.1));
    let frame = sc.frame;
    let seed = sc.seed;
    for (key, _) in &wanted {
        if let Some(c) = sc.cells.get_mut(key) {
            c.used = frame;
        } else if let Some(slot) = sc.free_slots.pop() {
            let grass = grass_cells.contains(key);
            let per_tree = if grass {
                1.0 / GRASS_PER_M2
            } else if sc.veg == VegKind::Test {
                TEST_AREA_PER_TREE
            } else {
                FOREST_AREA_PER_TREE
            };
            let keep = (cell_area(*key, r) / per_tree / SLOT_CAP as f64).min(1.0) as f32;
            let models = if grass { lib.trees | (lib.grass << 16) } else { lib.trees << 16 };
            let job = PlaceJob {
                slot,
                face: key.face as u32,
                level: key.level as u32,
                row: key.row,
                col: key.col,
                keep,
                seed: cell_seed(*key, seed),
                models,
                ..default()
            };
            sc.cells.insert(*key, CellSlot { slot, used: frame, job });
        } else {
            continue;
        }
        out.jobs.push(sc.cells[key].job);
    }
    // The buildings' cells, nearest first, after the plants' (one building a lot: the layout's).
    bwanted.sort_by(|a, b| a.1.total_cmp(&b.1));
    for &(key, _, kind) in &bwanted {
        if let Some(c) = sc.bcells.get_mut(&(key, kind)) {
            c.used = frame;
        } else if let Some(slot) = sc.free_slots.pop() {
            let edge = r * std::f64::consts::FRAC_PI_2 / (1u64 << key.level) as f64;
            let (x0, y0) = (key.col as f64 * edge, key.row as f64 * edge);
            let tile = [(x0 / CITY_TILE_M).floor(), (y0 / CITY_TILE_M).floor()];
            let job = PlaceJob {
                slot,
                face: key.face as u32,
                level: key.level as u32,
                row: key.row,
                col: key.col,
                keep: 1.0,
                seed: cell_seed(key, seed ^ 0xb11d_0c75),
                models: lib.building | (1 << 16),
                kind,
                tile: [tile[0] as i32, tile[1] as i32],
                local: [(x0 - tile[0] * CITY_TILE_M) as f32, (y0 - tile[1] * CITY_TILE_M) as f32],
                edge: edge as f32,
            };
            sc.bcells.insert((key, kind), CellSlot { slot, used: frame, job });
        } else {
            continue;
        }
        out.jobs.push(sc.bcells[&(key, kind)].job);
    }
    // Cells kept past the range (not wanted this frame) last.
    for c in sc.cells.values().chain(sc.bcells.values()) {
        if c.used != frame {
            out.jobs.push(c.job);
        }
    }
    let drawn = terrain.drawn_nodes();
    // Cell membership and terrain LOD determine every tree and page index.
    // Reuse them while looking around. Page transforms, placement priority,
    // wind and the orientation of each cell still follow the camera and time.
    let used = if let Some(previous) = sc.cached_layout(terrain.visible_rev) {
        let cells = Arc::make_mut(&mut out.cells);
        for &(key, slot, _) in &sc.layout.resident {
            cells[slot as usize].up = (body.orient * (key.center_dir() / body.shape).normalize()).as_vec3().to_array();
        }
        sc.layout.frame = Some(frame);
        previous
    } else {
        let mut uploads = Vec::new();
        if sc.split_rev != Some(terrain.visible_rev) {
            sc.split.clear();
            for k in drawn {
                let mut a = *k;
                while let Some(p) = a.parent() {
                    if !sc.split.insert(p) {
                        break;
                    }
                    a = p;
                }
            }
            sc.split_rev = Some(terrain.visible_rev);
        }
        let split = std::mem::take(&mut sc.split);
        let mut tree: Vec<u32> = Vec::with_capacity(4096);
        let mut cells = vec![CellGpu::default(); SLOTS as usize];
        let resident: Vec<_> = sc.residents().collect();
        let mut max_slot = 0;
        let mut full = false;
        for &(key, slot, job) in &resident {
            let sc_ref = &mut *sc;
            let mut page = |n: TileKey| {
                let p = sc_ref.page(n, terrain, &mut uploads);
                full |= p.is_none();
                p
            };
            // A cell whose tree no longer fits is left out this frame.
            let fits = tree.len() < TREE_MAX as usize;
            let (root, off, shift) = if fits { build_cell_tree(key, drawn, &split, &mut tree, &mut page) } else { (0, [0; 2], 0) };
            let live = if fits && tree.len() <= TREE_MAX as usize { CellGpu::LIVE } else { 0 };
            let c = key.center_dir();
            let up = (body.orient * (c / body.shape).normalize()).as_vec3();
            let k = crate::road_level::node_metric(key);
            cells[slot as usize] =
                CellGpu { up: up.to_array(), root, off, shift_live: shift | live, seed: job.seed, tile: job.tile, local: job.local, edge: job.edge, k, face: key.face as u32 as f32, pad: 0.0 };
            max_slot = max_slot.max(slot + 1);
        }
        sc.split = split;
        if full && !sc.warned_pages {
            warn!("scatter: the height atlas is full ({PAGES} pages): some trees are left out");
            sc.warned_pages = true;
        }
        cells.truncate(max_slot as usize);
        out.cells = Arc::new(cells);
        out.tree = Arc::new(tree);
        out.page_uploads = uploads;
        sc.layout.resident = resident;
        sc.layout.frame = (!full).then_some(frame);
        frame
    };
    // The pages' frames this frame.
    let split_scale = terrain.split_scale();
    let mut pages = vec![PageGpu::default(); sc.pages.values().map(|p| p.page + 1).max().unwrap_or(0) as usize];
    let orient = body.orient;
    let inv = orient.inverse();
    for (key, p) in &mut sc.pages {
        if p.used != used {
            continue;
        }
        // Keep cached pages resident until the next tree rebuild can evict them.
        p.used = frame;
        let direction = key.center_dir();
        let center = direction * r;
        let node_pos = body.pos.offset_m(orient * body.to_drawn(center));
        let t = node_pos.delta_m(cam.pos);
        let cam_local = body.from_drawn(inv * (-t));
        let edge = r * std::f64::consts::FRAC_PI_2 / (1u64 << key.level) as f64;
        pages[p.page as usize] = PageGpu {
            t: t.as_vec3().to_array(),
            split_m: (edge as f32) * terrain::node_split(key.level, split_scale),
            cam: cam_local.as_vec3().to_array(),
            snow: p.snow,
            dir: direction.as_vec3().to_array(),
            split: terrain::node_split(key.level, split_scale),
        };
    }
    let m = DMat3Ext::from_quat_scale(orient, body.drawn_shape() * k);
    if sc.debug && frame % 120 == 0 {
        info!(
            "scatter debug (cpu): height {height:.0} m, cells {} ({} jobs), pages {} of {PAGES}, tree {}, drawn nodes {} (levels {}..{})",
            sc.cells.len(),
            out.jobs.len(),
            sc.pages.values().filter(|p| p.used == frame).count(),
            out.tree.len(),
            drawn.len(),
            drawn.iter().map(|k| k.level).min().unwrap_or(0),
            drawn.iter().map(|k| k.level).max().unwrap_or(0)
        );
    }
    out.active = true;
    out.pages = Arc::new(pages);
    out.lod = lod;
    out.sink = SINK_M;
    out.body = BodyFrame {
        m,
        centre: body.pos.delta_m(cam.pos).as_vec3(),
        radius_m: r as f32,
        land_min_m: terrain.sea.as_deref().zip(data.as_deref()).map_or(2., |(sea, data)|
            sea.prepare_high_water(body, &data.catalog, stars.iter()).land_min_m(dir)),
        light: terrain.body_light,
        uniform: terrain.body_uniform.unwrap_or_default(),
        atmosphere: terrain.atmosphere.as_ref().map(|a| (a.inscatter.clone(), a.transmittance.clone(), a.irradiance.clone())),
        veg: sc.veg,
        climate: terrain.biome.as_ref().map_or([Vec4::ZERO; 8], |b| std::array::from_fn(|i| b.climate[i])),
        biome_flags: terrain.biome.as_ref().map_or(Vec4::ZERO, |b| b.flags),
        sun_body: sun_body.as_vec3(),
        season: if matches!(sc.veg, VegKind::Map | VegKind::SeTerra) { sc.season } else { Vec4::ZERO },
        wind: (body.orient * sc.wind).as_vec3(),
        forest: terrain.biome.as_ref().map_or(Vec4::ZERO, |b| b.color[11]),
        grass: terrain.biome.as_ref().map_or(Vec4::ZERO, |b| b.color[10]).truncate().extend(lv.grass_range),
        grass_models: UVec2::new(lib.trees, lib.grass),
        species: UVec4::new(lib.earth0, lib.flora0, sc.flora_want.is_some_and(|w| lib.has_flora(w.key)) as u32, lib.building),
        relief_m: terrain.proc.relief_m as f32,
        // Matched to the ground with the trees off (2026-11-04, pixel means 0.7-3 km away): the
        // crowns' ball shading is about 1.5 times darker than level ground; Earth's ground also
        // brightens its colour map by its detail textures' brightness (about 1.6), SE's terra ground
        // draws its slot colours (its sample layers keep their mean at 1).
        tint_gain: if sc.veg == VegKind::Map { Vec3::new(2.6, 2.3, 3.5) } else { Vec3::new(1.7, 1.8, 1.8) },
        city: terrain.civ.map_or(Vec4::ZERO, |(level, seed)| {
            let c = se_core::procgen::civilization::culture(seed, level);
            // (A map body's ground draws its streets with a fixed spread and sodium lamps: planet.wesl.)
            let spread = if terrain.has_color_map() { 0.35 } else { c.grid_turn };
            Vec4::new(level as f32, (seed % 10_000) as f32 / 10_000.0, spread, r as f32)
        }),
        domes: terrain.domes,
        far_range: lv.far_range as f32,
        street_range: lv.street_range,
        civ_light: terrain.civ.map_or(0, |(level, seed)| {
            let l = if terrain.has_color_map() { [1.0, 0.68, 0.32] } else { se_core::procgen::civilization::culture(seed, level).light };
            let m = l[0].max(l[1]).max(l[2]).max(1e-3);
            let q = |c: f32| ((c / m).clamp(0.0, 1.0) * 63.0).round() as u32;
            q(l[0]) * 4096 + q(l[1]) * 64 + q(l[2])
        }),
        city2: {
            let (lo, span) = terrain.ground_range_m();
            Vec4::new(lv.build_range as f32, if city_test() { 1.0 } else { 0.0 }, lo, span)
        },
        patch: sc.earth.color.clone(),
        patch_lights: sc.earth.lights.clone(),
        surface: surface_draw.ground(body.obj).cloned(),
        patch_frame: {
            let (e1, e2) = earth::frame_axes(sc.earth.centre);
            [sc.earth.centre.as_vec3().extend(sc.earth.tan_a as f32), e1.as_vec3().extend(0.0), e2.as_vec3().extend(0.0)]
        },
    };
}

/// The season at `body` for its trees (the plan's step 11): x the sine of its star's declination
/// now, y +1 while it climbs (towards the northern summer) and -1 while it falls, z the sine of the
/// body's axial tilt to the orbit that makes its seasons, w 1. The star is the one its light comes
/// from (the best aligned with `sun_dir`, render frame). The orbit is the body's own round that star,
/// a moon's planet's (never the moon's month), a circumbinary planet's round the barycentre holding
/// the star (never the star's own motion in the binary), from the ephemeris 90 s either side (a
/// day was a large part of a short year: the trend came out backwards).
fn season_of(cat: &se_core::catalog::Catalog, body: &SystemBody, stars: &Query<&SystemBody>, sun_dir: DVec3, jd: f64) -> Vec4 {
    let towards = |s: &SystemBody| s.pos.delta_m(body.pos).normalize_or_zero().dot(sun_dir);
    let Some(star) = stars.iter().filter(|s| s.star).max_by(|a, b| towards(a).total_cmp(&towards(b))) else {
        return Vec4::ZERO;
    };
    let eph = se_core::ephemeris::Ephemeris::new(cat);
    let star_chain: Vec<se_core::catalog::ObjectRef> = std::iter::successors(Some(star.obj), |&o| eph.parent_of(o)).take(8).collect();
    let (mut orb, mut centre, mut cur) = (body.obj, star.obj, body.obj);
    for _ in 0..8 {
        let Some(p) = eph.parent_of(cur) else { break };
        if star_chain.contains(&p) {
            (orb, centre) = (cur, p);
            break;
        }
        cur = p;
    }
    const STEP_DAYS: f64 = 1.0e-3;
    let to_star = |t: f64| eph.position(centre, t).delta_m(eph.position(orb, t));
    let (s1, s2) = (to_star(jd - STEP_DAYS), to_star(jd + STEP_DAYS));
    let pole = (body.orient * DVec3::Y).normalize();
    let orbit_n = s1.cross(s2).normalize_or_zero();
    let (d1, d2) = (pole.dot(s1.normalize_or_zero()), pole.dot(s2.normalize_or_zero()));
    Vec4::new(d1 as f32, if d2 >= d1 { 1.0 } else { -1.0 }, pole.cross(orbit_n).length() as f32, 1.0)
}

/// How the plants of `body` are decided: the test's even cover; for bodies with land plants, a
/// colour map's forests (Earth) or SE's climate bands on its generated worlds; else none.
/// The ground (terrain.rs, planet.wesl) asks the same for its forest floor and canopy.
pub fn veg_kind(test: bool, terrain: &Terrain) -> VegKind {
    if test {
        return VegKind::Test;
    }
    if !terrain.land_plants {
        return VegKind::None;
    }
    // A colour map: its plants come from its colours (the ground's `proc_params2.z` 0).
    let Some(layers) = terrain.tile_layers() else { return VegKind::None };
    if layers.color.is_some() {
        return VegKind::Map;
    }
    // SE's generator (climate[4].w), its terra colour (climate[7].z 0) and plants on (flags.z).
    let Some(b) = terrain.biome.as_ref() else { return VegKind::None };
    if b.climate[4].w > 0.5 && b.climate[7].z < 0.5 && b.flags.z > 0.5 {
        return VegKind::SeTerra;
    }
    VegKind::None
}

/// The flora a generated life planet wants: its seed, its surface gravity and its air's pressure
/// (the catalog's mass; the pressure SE's generator works with, else the catalog's `Atmosphere {
/// Pressure }`, else Earth's).
fn flora_want(body: &SystemBody, terrain: &Terrain, data: Option<&crate::data::SeData>) -> library::FloraWant {
    let rec = match (data, body.obj) {
        (Some(d), se_core::catalog::ObjectRef::Body(i)) => d.catalog.bodies.get(i as usize),
        _ => None,
    };
    let r = terrain.radius.max(1.0);
    let gravity = rec.map_or(9.81, |b| (se_core::units::G * b.mass_kg / (r * r)) as f32);
    let gravity = if gravity.is_finite() && gravity > 0.01 { gravity } else { 9.81 };
    let pressure = Some(terrain.pressure_atm)
        .filter(|p| *p > 0.0)
        .or_else(|| rec.and_then(|b| b.block.sub("Atmosphere").map(|a| se_core::body_params::AtmosphereParams::from_block(a).pressure_atm as f32)))
        .filter(|p| *p > 0.0)
        .unwrap_or(1.0);
    let seed = (terrain.proc.seed as u32) ^ (terrain.radius as u32).rotate_left(11);
    library::FloraWant { key: library::flora_key(seed, gravity, pressure), seed, gravity, pressure }
}

/// Body frame to render frame as an f32 matrix: rotation `q` after a per-axis scale `s`.
pub(crate) struct DMat3Ext;

impl DMat3Ext {
    pub(crate) fn from_quat_scale(q: DQuat, s: DVec3) -> Mat3 {
        let r = bevy::math::DMat3::from_quat(q);
        Mat3::from_cols((r.x_axis * s.x).as_vec3(), (r.y_axis * s.y).as_vec3(), (r.z_axis * s.z).as_vec3())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_height_trees_require_same_drawn_nodes_cells_and_placement() {
        let mut sc = Scatter::default();
        let key = TileKey::root(CubeFace::PosY);
        let job = PlaceJob { seed: 12, slot: 7, ..default() };
        sc.cells.insert(key, CellSlot { slot: 7, used: 1, job });
        sc.split_rev = Some(21);
        sc.layout.resident = sc.residents().collect();
        assert_eq!(sc.cached_layout(21), None); // incomplete trees retry
        sc.layout.frame = Some(2);
        sc.cells.get_mut(&key).unwrap().used = 4;
        assert_eq!(sc.cached_layout(21), Some(2));
        assert_eq!(sc.cached_layout(22), None);
        sc.cells.get_mut(&key).unwrap().job.seed += 1;
        assert_eq!(sc.cached_layout(21), None);
        sc.cells.clear();
        sc.bcells.insert((key, 1), CellSlot { slot: 7, used: 4, job: PlaceJob { kind: 1, ..job } });
        assert_eq!(sc.cached_layout(21), None);
        sc.layout.resident = sc.residents().collect();
        assert_eq!(sc.cached_layout(21), Some(2));
        sc.bcells.get_mut(&(key, 1)).unwrap().slot = 3;
        assert_eq!(sc.cached_layout(21), None);
        sc.reset();
        assert_eq!(sc.cached_layout(21), None);
        assert!(sc.layout.resident.is_empty());
    }

    #[test]
    fn cached_cell_walk_keeps_membership_distance_and_order() {
        // Reference traversal at face edges and corners, after a turn, an
        // altitude change, a camera jump and a change of planet radius.
        fn visit(key: TileKey, view: &CellSearch, range: f64, edge: f64, out: &mut Vec<(TileKey, f64)>) {
            let a = key.center_dir().dot(view.dir).clamp(-1.0, 1.0).acos();
            let g = (a - angular_radius(key)).max(0.0) * view.radius;
            let d = (g * g + view.height * view.height).sqrt();
            if d <= range {
                if is_cell(key, view.radius, edge) {
                    out.push((key, d));
                } else {
                    for c in key.children() {
                        visit(c, view, range, edge, out);
                    }
                }
            }
        }
        let mut search = CellSearch::default();
        for (dir, height, r) in [
            (DVec3::Y, 1.5, 6_371_000.0),
            (DVec3::ONE.normalize(), 1.5, 6_371_000.0),
            (DVec3::ONE.normalize(), 450.0, 6_371_000.0),
            (DVec3::ONE.normalize(), 450.0, 875_000.0),
            (DVec3::new(0.0, 1.0, 1.0).normalize(), 1.0, 875_000.0),
            (-DVec3::X, 30_000.0, 1_743_000.0),
        ] {
            search.begin(dir, height, r);
            for (range, edge) in [(6800.0, CELL_EDGE_M), (130.0, GRASS_EDGE_M), (20_000.0, FAR_EDGE_M)] {
                let mut expected = Vec::new();
                for face in CubeFace::ALL {
                    visit(TileKey::root(face), &search, range, edge, &mut expected);
                }
                for _ in 0..2 {
                    let mut actual = Vec::new();
                    search.find(range, edge, &mut actual);
                    assert_eq!(actual, expected);
                }
            }
        }
    }

    #[test]
    fn cells_are_400_to_800_m() {
        // Earth: at a face's centre, its edges and a corner.
        let r = 6_371_000.0;
        for (u, v) in [(0.5, 0.5), (0.01, 0.5), (0.002, 0.003)] {
            let mut key = TileKey::root(CubeFace::PosY);
            while !is_cell(key, r, CELL_EDGE_M) {
                let l = key.level + 1;
                let n = (1u64 << l) as f64;
                key = TileKey { face: key.face, level: l, row: (v * n) as u32, col: (u * n) as u32 };
            }
            let e = node_edge(key, r);
            assert!(e > 380.0 && e <= 800.0, "{e} at {u} {v}");
        }
    }

    #[test]
    fn cell_areas_cover_the_sphere() {
        let r = 1000.0;
        let total: f64 = CubeFace::ALL.iter().flat_map(|&f| TileKey::root(f).children()).map(|k| cell_area(k, r)).sum();
        assert!((total - 4.0 * std::f64::consts::PI * r * r).abs() / total < 1e-9);
    }

    #[test]
    fn cell_trees() {
        let cell = TileKey { face: CubeFace::PosX, level: 3, row: 2, col: 5 };
        let mut pages = 0u32;
        let mut page = |_k: TileKey| {
            pages += 1;
            Some(pages - 1)
        };
        // A coarser drawn node covers the cell.
        let drawn = vec![cell.ancestor_at(1)];
        let ancestors = |drawn: &[TileKey]| {
            let mut s = HashSet::new();
            for k in drawn {
                let mut a = *k;
                while let Some(p) = a.parent() {
                    s.insert(p);
                    a = p;
                }
            }
            s
        };
        let mut tree = Vec::new();
        let (root, off, shift) = build_cell_tree(cell, &drawn, &ancestors(&drawn), &mut tree, &mut page);
        assert_eq!((root, shift), (0, 2));
        assert_eq!(off, [5 - (cell.ancestor_at(1).col << 2), 2 - (cell.ancestor_at(1).row << 2)]);
        assert_eq!(tree, vec![LEAF]);
        // The cell split into its children, one of which split again.
        let mut drawn: Vec<TileKey> = cell.children().to_vec();
        let split = drawn.remove(3);
        drawn.extend(split.children());
        drawn.sort();
        let mut tree = Vec::new();
        let (root, _, shift) = build_cell_tree(cell, &drawn, &ancestors(&drawn), &mut tree, &mut page);
        assert_eq!((root, shift), (0, 0));
        assert_eq!(tree.len(), 1 + 4 + 4);
        assert!(tree[..5].iter().filter(|&&e| e & LEAF != 0).count() == 3);
        // Child 3 (row bit 1, column bit 1) is the split one.
        assert_eq!(tree[4], 5);
        let c3 = TileKey { face: cell.face, level: 4, row: cell.row * 2 + 1, col: cell.col * 2 + 1 };
        assert!(drawn.binary_search(&c3).is_err());
        // No drawn node over or under the cell (past the horizon): one leaf without a page.
        let far: Vec<TileKey> = vec![TileKey::root(CubeFace::NegZ)];
        let mut tree = Vec::new();
        build_cell_tree(cell, &far, &ancestors(&far), &mut tree, &mut page);
        assert_eq!(tree, vec![LEAF | NO_PAGE]);
    }

    /// The cull's cell, page and job records are scatter.wesl's structs byte for byte (`Job` spells a job's tile and its
    /// local position out as two scalars each).
    #[test]
    fn the_cells_records_match_the_shader() {
        use crate::shader_text::{assert_same_bytes, shader, source};
        let (rust, wgsl) = (source("scatter.rs"), shader("scatter.wesl"));
        assert_eq!(assert_same_bytes(&rust, "CellGpu", &wgsl, "Cell", &[]), std::mem::size_of::<CellGpu>());
        assert_eq!(assert_same_bytes(&rust, "PageGpu", &wgsl, "PageInfo", &[]), std::mem::size_of::<PageGpu>());
        assert_eq!(assert_same_bytes(&rust, "PlaceJob", &wgsl, "Job", &[("tile", "tile_x"), ("local", "local_x")]), std::mem::size_of::<PlaceJob>());
    }

    /// A plant's hash (its wind phase, its season's bare patches and turn) is fixed on it: the cull works it out from the
    /// candidate's own numbers alone and packs it in `Inst::fades`, and both draws read it there. It once came from the
    /// low 16 bits of `Inst::xa`, the model's x axis in the render frame, which turns with the body: at Earth's spin those
    /// bits stepped every second or so, and the far trees' bare patches jumped with the camera still (2026-12-07).
    #[test]
    fn a_plants_hash_is_fixed_on_it() {
        use crate::shader_text::shader;
        let (cull, draw) = (shader("scatter.wesl"), shader("scatter_draw.wesl"));
        let line = cull.lines().find(|l| l.trim_start().starts_with("let plant_hash = ")).expect("the cull's plant hash");
        let rhs = line.split_once('=').unwrap().1;
        let words: Vec<&str> = rhs.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_').filter(|w| w.starts_with(|ch: char| ch.is_ascii_alphabetic())).collect();
        assert!(words.iter().all(|w| ["f32", "mix32", "c", "x"].contains(w)), "the plant hash reads more than the candidate: {rhs}");
        assert!(cull.contains("pack4x8unorm(vec4<f32>(fade, mesh, snow, plant_hash))"), "the cull no longer packs the plant hash in `fades`");
        assert_eq!(draw.matches("let h = fd.w;").count(), 2, "the mesh and impostor draws take the hash from `fades`");
        assert!(!draw.contains("inst.xa &") && !draw.contains("inst.xa >>"), "a draw takes a number from the render frame's `xa`");
    }
}
