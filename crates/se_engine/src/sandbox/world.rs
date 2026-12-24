//! The sandbox's physics: props and the player's box in one rapier world, in a local frame fixed to the planet.
//!
//! The frame (`LocalFrame`) is east, north, up at an anchor on the body, in metres, turning with the body: gravity is straight
//! down it at the planet's own strength. Rapier works in `f32`, so the anchor follows the player (`rebase`): nothing is ever more
//! than a few hundred metres from the frame's origin, where `f32` is good to a hundredth of a millimetre. The ground is a height
//! field sampled from the terrain's own loaded heights round the anchor (`TerrainGrid`); props that leave it are frozen until it
//! covers them again, as nothing would hold them up.

use std::collections::HashMap;

use bevy::math::{DMat3, DQuat, DVec2, DVec3, Mat3, Quat, Vec3};
use rapier3d::parry::query::ShapeCastOptions;
use rapier3d::parry::utils::Array2;
use rapier3d::prelude::*;
use se_core::catalog::ObjectRef;

mod fluid;
mod powder;

/// The ground, the props, the player's box, and a prop the gravity gun holds (which passes through the player).
const G_TERRAIN: Group = Group::GROUP_1;
const G_PROP: Group = Group::GROUP_2;
const G_PLAYER: Group = Group::GROUP_3;
const G_HELD: Group = Group::GROUP_4;
/// What stands on the ground and never moves: a building's pieces, a tree's trunk (`solids.rs`).
const G_SOLID: Group = Group::GROUP_5;

fn groups(member: Group, filter: Group) -> InteractionGroups {
    InteractionGroups::new(member, filter, InteractionTestMode::And)
}

/// East, north, up at a point of a body, in the body's turning frame.
#[derive(Clone, Copy, Debug)]
pub struct LocalFrame {
    pub obj: ObjectRef,
    /// Body frame, metres from its centre.
    pub anchor: DVec3,
    /// Columns: east, north, up.
    pub axes: DMat3,
}

impl LocalFrame {
    /// The frame at `point` (body frame) of a body of this ellipsoid `shape`: up is the ellipsoid's normal there, so level ground
    /// is level on a flattened planet too.
    pub fn at(obj: ObjectRef, shape: DVec3, point: DVec3) -> Self {
        let up = (point / shape / shape).try_normalize().unwrap_or(DVec3::Y);
        let north = (DVec3::Y - up * up.y).try_normalize().unwrap_or_else(|| up.any_orthonormal_vector());
        let east = north.cross(up);
        LocalFrame { obj, anchor: point, axes: DMat3::from_cols(east, north, up) }
    }

    pub fn to_body(&self, p: DVec3) -> DVec3 {
        self.anchor + self.axes * p
    }

    pub fn from_body(&self, q: DVec3) -> DVec3 {
        self.axes.transpose() * (q - self.anchor)
    }

    /// The turn from this frame's axes to the body's.
    pub fn rotation(&self) -> DQuat {
        DQuat::from_mat3(&self.axes)
    }
}

/// The ground's heights round the anchor: `n` x `n` samples `cell` metres apart, `heights[iy * n + ix]` the height (local z) at
/// x = (ix - (n-1)/2) cell east, y = (iy - (n-1)/2) cell north.
#[derive(Clone, Debug)]
pub struct TerrainGrid {
    pub n: usize,
    pub cell: f32,
    pub heights: Vec<f32>,
}

impl TerrainGrid {
    pub fn half(&self) -> f32 {
        (self.n - 1) as f32 * self.cell * 0.5
    }

    /// The height at a point of the grid, as the height field's triangles have it nearly enough (bilinear); `None` off the grid.
    pub fn height(&self, x: f32, y: f32) -> Option<f32> {
        let h = self.half();
        let fx = (x + h) / self.cell;
        let fy = (y + h) / self.cell;
        let max = (self.n - 1) as f32;
        if !(0.0..=max).contains(&fx) || !(0.0..=max).contains(&fy) {
            return None;
        }
        let (ix, iy) = ((fx as usize).min(self.n - 2), (fy as usize).min(self.n - 2));
        let (tx, ty) = (fx - ix as f32, fy - iy as f32);
        let at = |x: usize, y: usize| self.heights[y * self.n + x];
        let a = at(ix, iy) + (at(ix + 1, iy) - at(ix, iy)) * tx;
        let b = at(ix, iy + 1) + (at(ix + 1, iy + 1) - at(ix, iy + 1)) * tx;
        Some(a + (b - a) * ty)
    }

    /// `height` in f64, from the same samples (what a carried point stands on: `Carried`).
    pub fn height_f64(&self, x: f64, y: f64) -> Option<f64> {
        let cell = self.cell as f64;
        let h = (self.n - 1) as f64 * cell * 0.5;
        let (fx, fy) = ((x + h) / cell, (y + h) / cell);
        let max = (self.n - 1) as f64;
        if !(0.0..=max).contains(&fx) || !(0.0..=max).contains(&fy) {
            return None;
        }
        let (ix, iy) = ((fx as usize).min(self.n - 2), (fy as usize).min(self.n - 2));
        let (tx, ty) = (fx - ix as f64, fy - iy as f64);
        let at = |x: usize, y: usize| self.heights[y * self.n + x] as f64;
        let a = at(ix, iy) + (at(ix + 1, iy) - at(ix, iy)) * tx;
        let b = at(ix, iy + 1) + (at(ix + 1, iy + 1) - at(ix, iy + 1)) * tx;
        Some(a + (b - a) * ty)
    }

    /// The same ground stretched about the anchor: its samples `across` times as far apart, its heights `up` times as high
    /// (a planet drawn at another size: `SandboxWorld::resize`). Each from this grid's own numbers, in one multiplication.
    pub fn scaled(&self, s: Stretch) -> TerrainGrid {
        TerrainGrid { n: self.n, cell: (self.cell as f64 * s.across) as f32, heights: self.heights.iter().map(|h| (*h as f64 * s.up) as f32).collect() }
    }

    /// Half the size of the box the field fills: across, and up (its highest or lowest sample from the frame's level).
    fn extent(&self) -> DVec3 {
        let half = (self.n - 1) as f64 * self.cell as f64 * 0.5;
        DVec3::new(half, half, self.heights.iter().fold(0.0f32, |m, h| m.max(h.abs())) as f64)
    }
}

/// A body's size as it is drawn (`SystemBody::radius_m` and `shape`): what a frame and a ground field are made for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    pub radius_m: f64,
    pub shape: DVec3,
}

/// How a frame and its ground field as made for one size of the body are drawn at another: a point of the made frame
/// (metres) is at `(across x, across y, up z)` in the frame now (`carry_frame`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stretch {
    pub across: f64,
    pub up: f64,
}

impl Stretch {
    pub const NONE: Stretch = Stretch { across: 1.0, up: 1.0 };
}

/// The frame `made`, made for the body at size `from`, on the body at size `now`: its anchor at its own place on the body
/// as drawn now (each axis of the body's frame stretched as the ellipsoid's), its axes the ellipsoid's there. With the
/// stretch from the made frame's metres to its, and how far (m) that stretch is from the true map anywhere in a box of
/// half-sizes `extent` round the anchor: 0 when the shape is kept (a plain scale about the body's centre is one about the
/// anchor too, exactly); a change of shape stretches the ground unevenly, which a field can't follow.
pub fn carry_frame(made: &LocalFrame, from: Size, now: Size, extent: DVec3) -> (LocalFrame, Stretch, f64) {
    if now.shape == from.shape {
        let k = now.radius_m / from.radius_m;
        return (LocalFrame { anchor: made.anchor * k, ..*made }, Stretch { across: k, up: k }, 0.0);
    }
    let r = (now.shape * now.radius_m) / (from.shape * from.radius_m);
    let to = LocalFrame::at(made.obj, now.shape, made.anchor * r);
    // (The made frame's level plane goes onto the new one: a stretch keeps the ellipsoid's tangent planes. So the true map
    // has no z from x or y, and the rest is the error.)
    let m = to.axes.transpose() * DMat3::from_diagonal(r) * made.axes;
    let across = (m.x_axis.x * m.y_axis.y - m.y_axis.x * m.x_axis.y).abs().sqrt();
    let s = Stretch { across, up: m.z_axis.z };
    let off = m - DMat3::from_diagonal(DVec3::new(across, across, s.up));
    let error = (0..8).map(|i| (off * (extent * DVec3::new(if i & 1 == 0 { 1.0 } else { -1.0 }, if i & 2 == 0 { 1.0 } else { -1.0 }, if i & 4 == 0 { 1.0 } else { -1.0 }))).length()).fold(0.0, f64::max);
    (to, s, error)
}

/// A point carried with the ground through changes of the body's size (`SandboxWorld::resize`): kept, in f64, as where it
/// is on the field as made (`at`, the made frame's metres across it), the made ground's height there (or, off the field,
/// its own height in the made frame) and how far over the ground it is in metres. Placed from those by the stretch of the
/// moment, in one multiplication, so a point that doesn't move comes back to the same place bit for bit through any number
/// of changes, however small (a chain of f32 steps lost every change under 6e-8 and drifted). What the physics moves it by
/// between two placings is taken in as a difference, which keeps what lies under the f32's last digit.
#[derive(Clone, Copy, Debug)]
pub struct Carried {
    /// The made field it is kept on (`SandboxWorld::made_rev`): on another, it starts again from where it is.
    rev: u32,
    at: DVec2,
    z: f64,
    over: f64,
    /// Metres in one of the caller's units, and the caller's value as last placed (in its units).
    unit: f64,
    placed: Vec3,
}

impl Carried {
    /// A point at `now` (the caller's units) of a frame drawn by `s` from the made one, over the made `ground`.
    pub fn new(rev: u32, now: Vec3, unit: f64, s: Stretch, ground: &dyn Fn(f64, f64) -> Option<f64>) -> Carried {
        let p = now.as_dvec3() * unit;
        let mut c = Carried { rev, at: DVec2::new(p.x, p.y) / s.across, z: 0.0, over: 0.0, unit, placed: now };
        c.settle(p.z, s, ground);
        c
    }

    /// Its height kept from its own height now (`z`, metres in the frame drawn by `s`).
    fn settle(&mut self, z: f64, s: Stretch, ground: &dyn Fn(f64, f64) -> Option<f64>) {
        (self.z, self.over) = match ground(self.at.x, self.at.y) {
            Some(h) => (h, z - h * s.up),
            None => (z / s.up, 0.0),
        };
    }

    /// Take in what moved it since it was last placed: it is at `now` (the caller's units), the frame drawn by `s`.
    pub fn follow(&mut self, now: Vec3, s: Stretch, ground: &dyn Fn(f64, f64) -> Option<f64>) {
        if now == self.placed {
            return;
        }
        let d = (now.as_dvec3() - self.placed.as_dvec3()) * self.unit;
        self.at += DVec2::new(d.x, d.y) / s.across;
        self.settle(now.z as f64 * self.unit, s, ground);
        self.placed = now;
    }

    /// Where it is in the frame drawn by `s` (the caller's units); remembered as placed.
    pub fn place(&mut self, s: Stretch) -> Vec3 {
        let p = DVec3::new(self.at.x * s.across, self.at.y * s.across, self.z * s.up + self.over);
        self.placed = (p / self.unit).as_vec3();
        self.placed
    }

    /// Where it is in the frame drawn by `s`, metres, in f64.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn exact(&self, s: Stretch) -> DVec3 {
        DVec3::new(self.at.x * s.across, self.at.y * s.across, self.z * s.up + self.over)
    }
}

/// What `SandboxWorld::resize` did: the stretch the frame had before, how it turned (only when the body's shape changed),
/// and how far (m) the carried ground field may be from the true ground.
#[derive(Clone, Copy, Debug)]
pub struct Resized {
    pub from: Stretch,
    pub turn: Option<Mat3>,
    pub error_m: f64,
}

/// Two frames this close are one: a field made again where the last one was, carried to the size now, keeps the frame.
const SAME_FRAME_M: f64 = 1e-6;

/// Each made frame and field gets a new count, unique among every world (a point kept on one is known not to be on another).
static MADE_REVS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

fn next_made_rev() -> u32 {
    MADE_REVS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// What a prop is made of, for its sounds and how it slides and bounces (Source's `surfaceprop`, the handful the basic props use).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Surface {
    Metal,
    MetalBarrel,
    Wood,
    WoodCrate,
    Plastic,
    PlasticBarrel,
    Concrete,
    Cardboard,
    Rubber,
    Flesh,
    Glass,
}

impl Surface {
    #[cfg_attr(not(test), allow(dead_code))]
    pub const ALL: [Surface; 11] = [
        Surface::Metal,
        Surface::MetalBarrel,
        Surface::Wood,
        Surface::WoodCrate,
        Surface::Plastic,
        Surface::PlasticBarrel,
        Surface::Concrete,
        Surface::Cardboard,
        Surface::Rubber,
        Surface::Flesh,
        Surface::Glass,
    ];

    /// The game's surface property of this kind (`surfaceproperties.txt`): what it sounds like.
    pub fn prop_name(self) -> &'static str {
        match self {
            Surface::Metal => "metal",
            Surface::MetalBarrel => "metal_barrel",
            Surface::Wood => "wood",
            Surface::WoodCrate => "wood_crate",
            Surface::Plastic => "plastic",
            Surface::PlasticBarrel => "plastic_barrel",
            Surface::Concrete => "concrete",
            Surface::Cardboard => "cardboard",
            Surface::Rubber => "rubber",
            Surface::Flesh => "flesh",
            Surface::Glass => "glass",
        }
    }

    /// From a model's `surfaceprop` string.
    pub fn named(s: &str) -> Self {
        let s = s.to_ascii_lowercase();
        let has = |k: &str| s.contains(k);
        if has("barrel") && has("plastic") {
            Surface::PlasticBarrel
        } else if has("barrel") || has("canister") || has("propane") || has("oildrum") {
            Surface::MetalBarrel
        } else if has("crate") || has("wood_box") {
            Surface::WoodCrate
        } else if has("wood") {
            Surface::Wood
        } else if has("cardboard") || has("paper") {
            Surface::Cardboard
        } else if has("plastic") || has("pottery") || has("item") {
            Surface::Plastic
        } else if has("concrete") || has("rock") || has("brick") || has("boulder") || has("tile") {
            Surface::Concrete
        } else if has("rubber") || has("tire") {
            Surface::Rubber
        } else if has("flesh") || has("watermelon") || has("zombie") || has("alien") {
            Surface::Flesh
        } else if has("glass") {
            Surface::Glass
        } else {
            Surface::Metal
        }
    }

    /// Friction and bounce, roughly `surfaceproperties.txt`'s (its friction 0.8 is the default, rubber and flesh more, plastic less).
    fn contact(self) -> (f32, f32) {
        match self {
            Surface::Metal | Surface::MetalBarrel => (0.6, 0.1),
            Surface::Wood | Surface::WoodCrate => (0.75, 0.08),
            Surface::Plastic | Surface::PlasticBarrel => (0.55, 0.15),
            Surface::Concrete => (0.85, 0.02),
            Surface::Cardboard => (0.8, 0.02),
            Surface::Rubber => (0.95, 0.5),
            Surface::Flesh => (0.9, 0.05),
            Surface::Glass => (0.5, 0.05),
        }
    }
}

/// A prop's solid shape, in its own frame (metres, the model's axes).
#[derive(Clone, Debug)]
pub enum PropShape {
    /// Convex pieces as point clouds (a model's own collision pieces, or its render mesh as one).
    Hulls(Vec<Vec<Vec3>>),
    /// A box by its half sizes, centred at `centre`.
    Box { centre: Vec3, half: Vec3 },
    Ball { centre: Vec3, radius: f32 },
}

/// A piece of something that stands on the ground (a building's slice, a tree's trunk), in its own frame.
#[derive(Clone, Debug)]
pub enum SolidShape {
    /// A box by its half sizes.
    Box(Vec3),
    /// A convex piece by its corners.
    Hull(Vec<Vec3>),
    /// A cylinder along its frame's z.
    Trunk { radius: f32, half_height: f32 },
}

impl SolidShape {
    fn shared(&self) -> Option<SharedShape> {
        match self {
            SolidShape::Box(h) => Some(SharedShape::cuboid(h.x, h.y, h.z)),
            SolidShape::Hull(points) => SharedShape::convex_hull(points),
            // (Parry's cylinder stands along y.)
            SolidShape::Trunk { radius, half_height } => Some(SharedShape::compound(vec![(
                Pose3::from_parts(Vec3::ZERO, Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)),
                SharedShape::cylinder(*half_height, *radius),
            )])),
        }
    }
}

/// A solid piece in the world (`SandboxWorld::add_solid`).
pub type SolidHandle = ColliderHandle;

/// A prop's place: where it is in the local frame now and where it was a tick ago (drawn between the two).
#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub pos: Vec3,
    pub rot: Quat,
}

pub struct Prop {
    pub id: u32,
    handle: RigidBodyHandle,
    pub mass: f32,
    pub surface: Surface,
    /// Its model's own surface property (`metal_barrel`, `watermelon`...), for its sounds; `None`: its kind's.
    pub material: Option<String>,
    pub prev: Pose,
    pub now: Pose,
    /// Frozen by the player (the physics gun's right button), or because the ground under it isn't known.
    pub frozen: bool,
    out_of_range: bool,
    pub held: bool,
    /// The velocity after the last tick, for the impact sounds.
    last_vel: Vec3,
    /// Seconds until it may sound again.
    quiet: f32,
    /// Its radius round its centre of mass, metres.
    pub radius: f32,
    pub(super) snow: powder::Support,
    fluid: fluid::Float,
    /// Where it is kept on the field as made while the body changes size (`SandboxWorld::resize`).
    carried: Option<Carried>,
}

impl Prop {
    /// Visual settlement into the compressed surface, in metres. The
    /// collision solver continues to use the full frozen ground field.
    pub(crate) fn snow_sink(&self) -> f32 {
        self.snow.sink
    }

    /// Where it is drawn `t` (0..1, `Sandbox::tick_fraction`) of the way from its last tick's pose to this tick's.
    pub fn between(&self, t: f32) -> Pose {
        // (At rest exactly where it rests: between two equal poses a lerp or a slerp comes out a few bits off them, by `t`.)
        let pos = if self.prev.pos == self.now.pos { self.now.pos } else { self.prev.pos.lerp(self.now.pos, t) };
        let rot = if self.prev.rot == self.now.rot { self.now.rot } else { self.prev.rot.slerp(self.now.rot, t) };
        Pose { pos, rot }
    }
}

/// A prop hit something hard enough to hear.
#[derive(Clone, Copy, Debug)]
pub struct Impact {
    /// The prop.
    pub id: u32,
    pub at: Vec3,
    /// How fast its velocity changed in the tick, m/s.
    pub speed: f32,
    pub snow: f32,
}

/// What a ray or a hull trace met.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Met {
    Ground,
    Prop(u32),
    /// A building or a tree.
    Solid(Surface),
}

#[derive(Clone, Copy, Debug)]
pub struct RayHit {
    #[cfg_attr(not(test), allow(dead_code))]
    pub dist: f32,
    pub point: Vec3,
    pub normal: Vec3,
    pub met: Met,
}

#[derive(Clone, Copy, Debug)]
pub struct HullHit {
    pub fraction: f32,
    /// The surface's outward normal and the point of it that was touched.
    pub normal: Vec3,
    pub point: Vec3,
    pub met: Met,
}

pub struct SandboxWorld {
    /// Which world this is: one made again (for another body, or after the last was dropped) has another, so what was put
    /// in an earlier world (its prop ids start again at 1) is known not to be in this one.
    pub id: u32,
    pub frame: LocalFrame,
    world: PhysicsWorld,
    terrain: Option<(ColliderHandle, TerrainGrid)>,
    pub(super) board: Option<TerrainGrid>,
    ice_base: Option<fluid::IceBase>,
    ice: Option<fluid::Sheet>,
    frozen_sea: bool,
    player: RigidBodyHandle,
    player_collider: ColliderHandle,
    props: HashMap<u32, Prop>,
    by_collider: HashMap<ColliderHandle, u32>,
    solids: HashMap<ColliderHandle, Surface>,
    /// Counts the times every solid piece was taken out (a new frame): whoever placed them places them again.
    pub solids_cleared: u32,
    /// Counts every change of the ground field or a solid piece (the Skate 3 mod remakes its collision from them).
    pub statics_rev: u32,
    next_id: u32,
    /// Gravity down the frame's z, m/s^2.
    pub gravity: f32,
    /// The frame and the ground field as they were made, for the body at `made_size` (the field sampled at that size), and
    /// the stretch that draws them at `size`, the body's size now: `frame` and the field in use are these carried to it
    /// (`resize`), by one multiplication from what was made, so no error builds up however many small changes come.
    /// `None` sizes: not known yet (a world made by a test): the first one given is taken as it is.
    made_frame: LocalFrame,
    made_size: Option<Size>,
    made_grid: Option<TerrainGrid>,
    made_extent: DVec3,
    size: Option<Size>,
    stretch: Stretch,
    /// Counts the made frames and fields (`Carried`).
    made_rev: u32,
}

/// Where each new world's `solids_cleared` starts (a million counts apart).
static WORLD_COUNTS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// The next world's `id`.
static WORLD_IDS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

impl SandboxWorld {
    pub fn new(frame: LocalFrame, dt: f32) -> Self {
        let mut world = PhysicsWorld::new();
        world.gravity = Vec3::new(0.0, 0.0, -9.81);
        world.integration_parameters.dt = dt;
        // The player's box: moved by the port, so props bounce off him and can't sink into him.
        let (player, player_collider) = world.insert(
            RigidBodyBuilder::kinematic_position_based().translation(Vec3::new(0.0, 0.0, 1.0e4)),
            ColliderBuilder::cuboid(0.3, 0.3, 0.68).collision_groups(groups(G_PLAYER, G_PROP)).friction(0.0),
        );
        SandboxWorld {
            id: WORLD_IDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            frame,
            world,
            terrain: None,
            board: None,
            ice_base: None,
            ice: None,
            frozen_sea: false,
            player,
            player_collider,
            props: HashMap::new(),
            by_collider: HashMap::new(),
            solids: HashMap::new(),
            // Each world starts its count somewhere else, so a count kept from an earlier world never matches this one's.
            solids_cleared: WORLD_COUNTS.fetch_add(1 << 20, std::sync::atomic::Ordering::Relaxed),
            statics_rev: 0,
            next_id: 1,
            gravity: 9.81,
            made_frame: frame,
            made_size: None,
            made_grid: None,
            made_extent: DVec3::ZERO,
            size: None,
            stretch: Stretch::NONE,
            made_rev: next_made_rev(),
        }
    }

    /// The body's size the world is drawn for now.
    pub fn size(&self) -> Option<Size> {
        self.size
    }

    /// The frame and the field in use are made for the body as it is now (`size`): nothing is stretched.
    fn made_now(&mut self, size: Option<Size>) {
        self.made_frame = self.frame;
        self.made_size = size;
        self.size = size;
        if self.stretch != Stretch::NONE {
            self.made_grid = self.terrain().cloned();
            self.made_extent = self.made_grid.as_ref().map_or(DVec3::ZERO, TerrainGrid::extent);
            self.stretch = Stretch::NONE;
        }
        self.made_rev = next_made_rev();
    }

    /// The body's size the frame and the ground field in use are made for: the body as drawn now (a set-down).
    pub fn made_for(&mut self, size: Size) {
        self.made_now(Some(size));
    }

    /// Bring a point carried with the ground up to where its owner has it now (`now`, in units of `unit` metres, the
    /// frame in use): the first time, or on a field made since, it starts from there.
    pub fn follow(&self, c: Option<Carried>, now: Vec3, unit: f64) -> Carried {
        let ground = |x: f64, y: f64| self.made_grid.as_ref().and_then(|g| g.height_f64(x, y));
        match c.filter(|c| c.rev == self.made_rev) {
            Some(mut c) => {
                c.follow(now, self.stretch, &ground);
                c
            }
            None => Carried::new(self.made_rev, now, unit, self.stretch, &ground),
        }
    }

    /// Where a carried point is in the frame in use (its owner's units).
    pub fn place(&self, c: &mut Carried) -> Vec3 {
        c.place(self.stretch)
    }

    /// A point of the frame as it was drawn by `from` (m) where the ground under it has gone since (`resize`), keeping its
    /// height over it.
    pub fn carry_point(&self, p: Vec3, from: Stretch) -> Vec3 {
        let ground = |x: f64, y: f64| self.made_grid.as_ref().and_then(|g| g.height_f64(x, y));
        Carried::new(self.made_rev, p, 1.0, from, &ground).place(self.stretch)
    }

    pub fn has_ground(&self) -> bool {
        self.terrain.is_some()
    }

    pub fn terrain(&self) -> Option<&TerrainGrid> {
        self.terrain.as_ref().map(|t| &t.1)
    }

    pub fn props(&self) -> impl Iterator<Item = &Prop> {
        self.props.values()
    }

    pub fn prop(&self, id: u32) -> Option<&Prop> {
        self.props.get(&id)
    }

    pub fn prop_count(&self) -> usize {
        self.props.len()
    }

    /// Replace the ground with a field made for the body as it is now. Props and the player's feet left under the new
    /// ground are the caller's to lift (`lift_onto_ground`). (The tests' way; the game's is `replace_ground`.)
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn set_terrain(&mut self, grid: TerrainGrid) {
        self.made_extent = grid.extent();
        self.made_grid = Some(grid.clone());
        self.stretch = Stretch::NONE;
        self.made_now(self.size);
        self.install(grid);
    }

    /// The ground field in use (the made one as drawn now).
    fn install(&mut self, grid: TerrainGrid) {
        self.discard_ice();
        if let Some((h, _)) = self.terrain.take() {
            self.world.remove_collider(h);
        }
        let n = grid.n;
        // Parry's field: rows along its z, columns along its x, heights along its y. Turned a quarter about x its y is the
        // frame's up and its z the frame's south, so row i is the grid's row n-1-i.
        let heights = Array2::from_fn(n, n, |i, j| grid.heights[(n - 1 - i) * n + j]);
        let size = (n - 1) as f32 * grid.cell;
        let collider = ColliderBuilder::heightfield(heights, Vec3::new(size, 1.0, size))
            .position(Pose3::from_parts(Vec3::ZERO, Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)))
            // (The player's box too: its sweeps go by the groups; as a kinematic body it never pushes on the ground.)
            .collision_groups(groups(G_TERRAIN, G_PROP | G_HELD | G_PLAYER))
            .friction(0.9)
            .restitution(0.0);
        let h = self.world.insert_collider(collider, None);
        self.terrain = Some((h, grid));
        self.statics_rev = self.statics_rev.wrapping_add(1);
        self.world.wake_up_all(true);
        self.refresh();
    }

    /// Rays and sweeps go by the broad phase's tree, which a step updates: after anything is added, removed or moved by hand
    /// it is brought up to date at once, or the next query would not see the change (a fall through new ground).
    pub fn refresh(&mut self) {
        self.world.detect_collisions(&(), &());
    }

    /// A piece of a building or a tree at a place of the frame. The caller refreshes once it has added and removed all it
    /// means to (`refresh`). `None` if the shape can't be made.
    pub fn add_solid(&mut self, shape: &SolidShape, pos: Vec3, rot: Quat, surface: Surface) -> Option<SolidHandle> {
        let (friction, bounce) = surface.contact();
        let collider = ColliderBuilder::new(shape.shared()?)
            .position(Pose3::from_parts(pos, rot))
            .collision_groups(groups(G_SOLID, G_PROP | G_HELD | G_PLAYER))
            .friction(friction)
            .restitution(bounce);
        let h = self.world.insert_collider(collider, None);
        self.solids.insert(h, surface);
        self.statics_rev = self.statics_rev.wrapping_add(1);
        Some(h)
    }

    pub fn remove_solid(&mut self, h: SolidHandle) {
        if self.solids.remove(&h).is_some() {
            self.world.remove_collider(h);
            self.statics_rev = self.statics_rev.wrapping_add(1);
        }
    }

    /// Every solid piece out (the frame moves: they are placed again in the new one).
    pub fn clear_solids(&mut self) {
        for (h, _) in self.solids.drain() {
            self.world.remove_collider(h);
        }
        self.solids_cleared = self.solids_cleared.wrapping_add(1);
        self.statics_rev = self.statics_rev.wrapping_add(1);
    }

    /// Mean waterline for Skate and initial Sidewinder placement only.
    /// Swimming, prop contacts, shots and the player's hull all use the bed.
    pub(crate) fn board_height(&self, x: f32, y: f32) -> Option<f32> {
        if let Some(g) = &self.board {
            return g.height(x / self.stretch.across as f32, y / self.stretch.across as f32).map(|z| z * self.stretch.up as f32);
        }
        self.terrain()?.height(x, y)
    }

    pub(super) fn over_water(&self, x: f32, y: f32) -> bool {
        self.board.is_some() && self.board_height(x, y).zip(self.terrain().and_then(|g| g.height(x, y))).is_some_and(|(z, bed)| z > bed + 0.002)
    }

    pub(crate) fn board_start(&self, mut feet: Vec3) -> Vec3 {
        if self.over_water(feet.x, feet.y) && let Some(h) = self.board_height(feet.x, feet.y) {
            feet.z = feet.z.max(h);
        }
        feet
    }

    /// The ground field's and the solid pieces' triangles (frame, metres), each wound counter-clockwise seen from outside
    /// (the ground's from above): what the Skate 3 mod's simulation rides on (`skate/mod.rs`).
    pub fn static_triangles(&self) -> (Vec<Vec3>, Vec<[u32; 3]>) {
        let mut v = Vec::new();
        let mut t = Vec::new();
        if let Some((_, g)) = self.terrain.as_ref() {
            let (n, half) = (g.n, g.half());
            for iy in 0..n {
                for ix in 0..n {
                    let i = iy * n + ix;
                    let h = self.board.as_ref().map_or(g.heights[i], |sea| sea.heights[i] * self.stretch.up as f32);
                    v.push(Vec3::new(ix as f32 * g.cell - half, iy as f32 * g.cell - half, h));
                }
            }
            for iy in 0..n - 1 {
                for ix in 0..n - 1 {
                    let a = (iy * n + ix) as u32;
                    let (b, c, d) = (a + 1, a + 1 + n as u32, a + n as u32);
                    t.push([a, b, c]);
                    t.push([a, c, d]);
                }
            }
        }
        for h in self.solids.keys() {
            let Some(c) = self.world.colliders.get(*h) else { continue };
            // (A trunk is a cylinder stood up inside a compound: each part at its own pose within the collider's.)
            let parts: Vec<(Pose3, &dyn Shape)> = match c.shape().as_compound() {
                Some(compound) => compound.shapes().iter().map(|(at, s)| (*c.position() * *at, &**s as &dyn Shape)).collect(),
                None => vec![(*c.position(), c.shape())],
            };
            for (pose, shape) in parts {
            let (points, tris) = if let Some(s) = shape.as_cuboid() {
                s.to_trimesh()
            } else if let Some(s) = shape.as_convex_polyhedron() {
                s.to_trimesh()
            } else if let Some(s) = shape.as_cylinder() {
                s.to_trimesh(12)
            } else {
                continue;
            };
            let first = v.len() as u32;
            let pts: Vec<Vec3> = points.iter().map(|p| pose * Vec3::new(p.x, p.y, p.z)).collect();
            let mid = pts.iter().copied().sum::<Vec3>() / pts.len().max(1) as f32;
            v.extend_from_slice(&pts);
            for [a, b, c] in tris {
                let (pa, pb, pc) = (pts[a as usize], pts[b as usize], pts[c as usize]);
                // Outward: the pieces are convex.
                let out = (pb - pa).cross(pc - pa).dot((pa + pb + pc) / 3.0 - mid) >= 0.0;
                t.push(if out { [first + a, first + b, first + c] } else { [first + a, first + c, first + b] });
            }
            }
        }
        (v, t)
    }

    pub fn solid_count(&self) -> usize {
        self.solids.len()
    }

    /// Props sleeping against a piece that has gone must fall.
    pub fn wake_props(&mut self) {
        self.world.wake_up_all(true);
    }

    /// Would a piece at this place hold a box (the player's: its centre and half sizes)?
    pub fn solid_holds(&self, shape: &SolidShape, pos: Vec3, rot: Quat, centre: Vec3, half: Vec3) -> bool {
        let Some(s) = shape.shared() else { return false };
        rapier3d::parry::query::intersection_test(&Pose3::from_parts(pos, rot), &*s, &Pose3::from_translation(centre), &Cuboid::new(half)).is_ok_and(|i| i.intersecting)
    }

    /// A new ground field (`grid`, sampled in `frame` for the body at `size`), drawn at the body's size now, in a new frame
    /// if that moved. Finer terrain arriving changes the ground's heights (by over a hundred metres as a place first loads:
    /// a coarse node is far off the real ground): what stood or flew over the old field keeps its height over the new one,
    /// or everything would be dropped, or buried. The frame it left if it moved (a field made again where the last one
    /// was keeps the frame, and the buildings and trees in it).
    pub fn replace_ground(&mut self, frame: LocalFrame, size: Size, grid: TerrainGrid, board: Option<TerrainGrid>) -> Option<LocalFrame> {
        let now = self.size.unwrap_or(size);
        let extent = grid.extent();
        let (live, stretch, _) = carry_frame(&frame, size, now, extent);
        let drawn = if stretch == Stretch::NONE { grid.clone() } else { grid.scaled(stretch) };
        let over: Vec<(u32, f32, bool)> = match self.terrain.as_ref() {
            Some((_, old)) => self
                .props
                .values()
                .filter_map(|p| {
                    let at = self.world.bodies.get(p.handle)?.translation();
                    let h = old.height(at.x, at.y)?;
                    let bottom = self.over_water(at.x, at.y) && at.z <= h + p.radius && p.immersion() > 0.95;
                    let reference = if bottom { h } else { self.board_height(at.x, at.y)? };
                    Some((p.id, at.z - reference, bottom))
                })
                .collect(),
            None => Vec::new(),
        };
        let from = self.frame;
        let moved = (live.anchor - from.anchor).length() > SAME_FRAME_M || !live.axes.abs_diff_eq(from.axes, 1e-12);
        if moved {
            self.rebase(live);
        } else {
            self.frame = live;
        }
        for (id, agl, bottom) in over {
            let Some(p) = self.props.get_mut(&id) else { continue };
            let Some(b) = self.world.bodies.get_mut(p.handle) else { continue };
            let at = b.translation();
            let Some(bed) = drawn.height(at.x, at.y) else { continue };
            let reference = if bottom { bed } else {
                board.as_ref().and_then(|g| g.height(at.x / stretch.across as f32, at.y / stretch.across as f32))
                    .map_or(bed, |z| z * stretch.up as f32)
            };
            let dz = reference + agl - at.z;
            if dz.abs() > 0.002 {
                b.set_translation(at + Vec3::Z * dz, false);
                p.now.pos.z += dz;
                p.prev.pos.z += dz;
            }
        }
        (self.made_frame, self.made_size, self.size, self.stretch) = (frame, Some(size), Some(now), stretch);
        self.made_extent = extent;
        self.made_grid = Some(grid);
        self.board = board;
        self.made_rev = next_made_rev();
        self.install(drawn);
        moved.then_some(from)
    }

    pub fn clear_terrain(&mut self) {
        self.discard_ice();
        self.frozen_sea = false;
        if let Some((h, _)) = self.terrain.take() {
            self.world.remove_collider(h);
            self.refresh();
        }
        self.board = None;
        self.made_grid = None;
        self.made_extent = DVec3::ZERO;
        self.made_rev = next_made_rev();
    }

    /// Move the frame to `to` (the same body): everything keeps its place on the planet. (The buildings and trees are taken
    /// out: `solids.rs` places them again in the new frame.) The frame is then the made one, for the body as it is now.
    pub fn rebase(&mut self, to: LocalFrame) {
        self.discard_ice();
        self.clear_solids();
        let from = self.frame;
        let turn = (to.axes.transpose() * from.axes).as_mat3();
        let q = Quat::from_mat3(&turn);
        let shift = |p: Vec3| to.from_body(from.to_body(p.as_dvec3())).as_vec3();
        for prop in self.props.values_mut() {
            if let Some(b) = self.world.bodies.get_mut(prop.handle) {
                let pos = shift(b.translation());
                let rot = (q * *b.rotation()).normalize();
                b.set_position(Pose3::from_parts(pos, rot), false);
                b.set_linvel(turn * b.linvel(), false);
                b.set_angvel(turn * b.angvel(), false);
            }
            for pose in [&mut prop.prev, &mut prop.now] {
                pose.pos = shift(pose.pos);
                pose.rot = (q * pose.rot).normalize();
            }
            prop.last_vel = turn * prop.last_vel;
        }
        self.frame = to;
        self.made_now(self.size);
        self.refresh();
    }

    /// The body under the world is drawn at another size or shape (`throw::BodyOverrides`, maybe a little every frame): the
    /// frame and the ground field in use become the made ones carried to `now` (`carry_frame`), and every prop goes with
    /// the ground under it (`Carried`), keeping its height over it, and turns with the frame. Nothing is sampled anew, and
    /// the buildings and trees are the caller's to carry (`Solids::carry`). `None` if nothing changed.
    pub fn resize(&mut self, now: Size) -> Option<Resized> {
        let Some(made) = self.made_size else {
            (self.made_size, self.size) = (Some(now), Some(now));
            return None;
        };
        if self.size == Some(now) {
            return None;
        }
        let (to, stretch, error_m) = carry_frame(&self.made_frame, made, now, self.made_extent);
        let turn = (to.axes != self.frame.axes).then(|| (to.axes.transpose() * self.frame.axes).as_mat3());
        let followed: Vec<(u32, Carried)> =
            self.props.values().filter_map(|p| Some((p.id, self.follow(p.carried, self.world.bodies.get(p.handle)?.translation(), 1.0)))).collect();
        let from = self.stretch;
        (self.frame, self.size, self.stretch) = (to, Some(now), stretch);
        let q = turn.map(|t| Quat::from_mat3(&t));
        for (id, mut c) in followed {
            let Some(prop) = self.props.get_mut(&id) else { continue };
            let Some(b) = self.world.bodies.get_mut(prop.handle) else { continue };
            let was = b.translation();
            let pos = c.place(stretch);
            prop.carried = Some(c);
            b.set_translation(pos, false);
            for pose in [&mut prop.prev, &mut prop.now] {
                // (Where it rests, exactly where it is carried to: a sum of f32 steps would drift.)
                pose.pos = if pose.pos == was { pos } else { pose.pos + (pos - was) };
            }
            if let (Some(turn), Some(q)) = (turn, q) {
                b.set_rotation((q * *b.rotation()).normalize(), false);
                b.set_linvel(turn * b.linvel(), false);
                b.set_angvel(turn * b.angvel(), false);
                for pose in [&mut prop.prev, &mut prop.now] {
                    pose.rot = (q * pose.rot).normalize();
                }
                prop.last_vel = turn * prop.last_vel;
            }
        }
        match self.made_grid.as_ref().map(|g| g.scaled(stretch)) {
            // (It brings the queries up to date and wakes the props.)
            Some(grid) => self.install(grid),
            None => self.refresh(),
        }
        Some(Resized { from, turn, error_m })
    }

    /// A building's or a tree's piece: where it is.
    pub fn solid_pose(&self, h: SolidHandle) -> Option<(Vec3, Quat)> {
        self.world.colliders.get(h).map(|c| (c.position().translation, c.position().rotation))
    }

    /// A building's or a tree's piece moved (the ground under it moved: `Solids::carry`). The caller refreshes.
    pub fn move_solid(&mut self, h: SolidHandle, pos: Vec3, rot: Quat) {
        if let Some(c) = self.world.colliders.get_mut(h) {
            c.set_position(Pose3::from_parts(pos, rot));
            self.statics_rev = self.statics_rev.wrapping_add(1);
        }
    }

    /// How far, and which way, a box (the player's: its centre and half sizes) must move to be out of a building's or a
    /// tree's piece, with a centimetre to spare; `None` if it isn't in it.
    pub fn out_of_solid(&self, h: SolidHandle, centre: Vec3, half: Vec3) -> Option<Vec3> {
        let c = self.world.colliders.get(h)?;
        let hit = rapier3d::parry::query::contact(c.position(), c.shape(), &Pose3::from_translation(centre), &Cuboid::new(half), 0.0).ok()??;
        (hit.dist < 0.0).then(|| hit.normal1 * (0.01 - hit.dist))
    }

    /// Add a prop; `None` if its shape can't be made solid.
    pub fn spawn(&mut self, shape: &PropShape, pos: Vec3, rot: Quat, mass: f32, surface: Surface) -> Option<u32> {
        let (friction, bounce) = surface.contact();
        let shared = match shape {
            PropShape::Box { centre, half } => SharedShape::compound(vec![(Pose3::from_translation(*centre), SharedShape::cuboid(half.x, half.y, half.z))]),
            PropShape::Ball { centre, radius } => SharedShape::compound(vec![(Pose3::from_translation(*centre), SharedShape::ball(*radius))]),
            PropShape::Hulls(pieces) => {
                let hulls: Vec<_> = pieces.iter().filter(|p| p.len() >= 4).filter_map(|p| SharedShape::convex_hull(p)).map(|s| (Pose3::identity(), s)).collect();
                if hulls.is_empty() {
                    return None;
                }
                SharedShape::compound(hulls)
            }
        };
        let radius = shared.compute_local_bounding_sphere().radius();
        let body = RigidBodyBuilder::dynamic().pose(Pose3::from_parts(pos, rot)).ccd_enabled(true).linear_damping(0.02).angular_damping(0.08);
        let collider = ColliderBuilder::new(shared).mass(mass.max(0.1)).friction(friction).restitution(bounce).collision_groups(groups(G_PROP, G_TERRAIN | G_SOLID | G_PROP | G_PLAYER | G_HELD));
        let (handle, ch) = self.world.insert(body, collider);
        let id = self.next_id;
        self.next_id += 1;
        let pose = Pose { pos, rot };
        self.props.insert(id, Prop { id, handle, mass: mass.max(0.1), surface, material: None, prev: pose, now: pose, frozen: false, out_of_range: false, held: false, last_vel: Vec3::ZERO, quiet: 0.3, radius, carried: None, snow: Default::default(), fluid: Default::default() });
        self.by_collider.insert(ch, id);
        self.refresh();
        Some(id)
    }

    /// A prop's own surface property, by its model.
    pub fn set_material(&mut self, id: u32, name: &str) {
        if let Some(p) = self.props.get_mut(&id) {
            p.material = (!name.is_empty()).then(|| name.to_ascii_lowercase());
        }
    }

    pub fn remove(&mut self, id: u32) {
        if let Some(p) = self.props.remove(&id) {
            self.by_collider.retain(|_, v| *v != id);
            self.world.remove_body_with_colliders(p.handle, true);
        }
    }

    pub fn remove_all(&mut self) {
        let ids: Vec<u32> = self.props.keys().copied().collect();
        for id in ids {
            self.remove(id);
        }
    }

    fn body(&self, id: u32) -> Option<&RigidBody> {
        self.world.bodies.get(self.props.get(&id)?.handle)
    }

    fn body_mut(&mut self, id: u32) -> Option<&mut RigidBody> {
        let h = self.props.get(&id)?.handle;
        self.world.bodies.get_mut(h)
    }

    /// A prop's centre of mass and velocity, in the frame.
    pub fn motion(&self, id: u32) -> Option<(Vec3, Vec3)> {
        let b = self.body(id)?;
        Some((b.center_of_mass(), b.linvel()))
    }

    /// Whether the physics has put a prop to sleep (it rests until something wakes it).
    pub fn sleeping(&self, id: u32) -> bool {
        self.body(id).is_some_and(|b| b.is_sleeping())
    }

    /// Keep a prop from sleeping (`true`), or let the physics put it to sleep by its own rule again (`false`). Rapier lets a
    /// body sleep once its farthest point has moved under 0.05 m/s for half a second: a big, heavy prop coming down slowly
    /// onto its feet (the parked Sidewinder: 45 t, 21 m across) passes that while it is still tipping, and would sleep on two
    /// feet with the third in the air. Its owner keeps it awake only until it rests (`sidewinder::keep_in_world`).
    pub fn set_keep_awake(&mut self, id: u32, awake: bool) {
        let Some(b) = self.body_mut(id) else { return };
        let a = b.activation_mut();
        let (lin, ang) = if awake { (-1.0, -1.0) } else { (RigidBodyActivation::default_normalized_linear_threshold(), RigidBodyActivation::default_angular_threshold()) };
        if a.normalized_linear_threshold != lin {
            a.normalized_linear_threshold = lin;
            a.angular_threshold = ang;
            if awake {
                b.wake_up(true);
            }
        }
    }

    /// Where a prop touches the ground or a solid piece: the physics' own contact points (each within the engine's contact
    /// distance, `IntegrationParameters::normalized_prediction_distance`), in the prop's own frame (its pieces stand at its
    /// origin).
    pub fn ground_contacts(&self, id: u32) -> Vec<Vec3> {
        let mut out = Vec::new();
        let terrain = self.terrain.as_ref().map(|t| t.0);
        for (&c, _) in self.by_collider.iter().filter(|(_, v)| **v == id) {
            for pair in self.world.narrow_phase.contact_pairs_with(c) {
                let first = pair.collider1 == c;
                let other = if first { pair.collider2 } else { pair.collider1 };
                if Some(other) != terrain && !self.ice.as_ref().is_some_and(|s| s.owns(other)) && !self.solids.contains_key(&other) {
                    continue;
                }
                let PairContacts::Rigid(r) = &pair.contacts else { continue };
                out.extend(r.manifolds.iter().flat_map(|m| m.points.iter().map(move |p| if first { p.local_p1 } else { p.local_p2 })));
            }
        }
        out
    }

    pub fn velocity_at(&self, id: u32, point: Vec3) -> Vec3 {
        self.body(id).map_or(Vec3::ZERO, |b| b.velocity_at_point(point))
    }

    /// Push a prop: an impulse (kg m/s) at a point of the frame.
    pub fn impulse(&mut self, id: u32, impulse: Vec3, at: Vec3) {
        if self.props.get(&id).is_some_and(|p| p.frozen) {
            return;
        }
        if let Some(b) = self.body_mut(id) {
            b.apply_impulse_at_point(impulse, at, true);
        }
    }

    pub fn set_velocity(&mut self, id: u32, linear: Vec3, angular: Option<Vec3>) {
        if let Some(b) = self.body_mut(id) {
            b.set_linvel(linear, true);
            if let Some(a) = angular {
                b.set_angvel(a, true);
            }
        }
    }

    /// Freeze a prop where it is, or let it go (the physics gun's right button, and R).
    pub fn set_frozen(&mut self, id: u32, frozen: bool) {
        let Some(p) = self.props.get_mut(&id) else { return };
        p.frozen = frozen;
        let fixed = p.frozen || p.out_of_range;
        if let Some(b) = self.world.bodies.get_mut(p.handle) {
            b.set_body_type(if fixed { RigidBodyType::Fixed } else { RigidBodyType::Dynamic }, true);
        }
    }

    /// Held by a gun: it no longer hits the player, and doesn't fall.
    pub fn set_held(&mut self, id: u32, held: bool) {
        let Some(p) = self.props.get_mut(&id) else { return };
        p.held = held;
        let handle = p.handle;
        if let Some(b) = self.world.bodies.get_mut(handle) {
            b.set_gravity_scale(if held { 0.0 } else { 1.0 }, true);
            b.set_angular_damping(if held { 6.0 } else { 0.08 });
            // Switching gravity alone leaves the sleep timer expired on
            // a prop held still. Give it a full tick to start falling.
            b.wake_up(true);
        }
        let g = if held { groups(G_HELD, G_TERRAIN | G_SOLID | G_PROP | G_HELD) } else { groups(G_PROP, G_TERRAIN | G_SOLID | G_PROP | G_PLAYER | G_HELD) };
        let colliders: Vec<ColliderHandle> = self.by_collider.iter().filter(|(_, v)| **v == id).map(|(c, _)| *c).collect();
        for c in colliders {
            if let Some(co) = self.world.colliders.get_mut(c) {
                co.set_collision_groups(g);
            }
        }
    }

    /// The player's box for this tick: its bottom's middle and its size (metres).
    pub fn set_player(&mut self, origin: Vec3, half: f32, height: f32) {
        if let Some(c) = self.world.colliders.get_mut(self.player_collider) {
            let now = c.shape().as_cuboid().map(|c| c.half_extents);
            let want = Vec3::new(half, half, height * 0.5);
            if now != Some(want) {
                c.set_shape(SharedShape::cuboid(want.x, want.y, want.z));
            }
        }
        if let Some(b) = self.world.bodies.get_mut(self.player) {
            b.set_next_kinematic_translation(origin + Vec3::Z * (height * 0.5));
        }
    }

    /// A change of terrain reference can translate the player many metres
    /// in one frame. Carry the kinematic box too, so Rapier does not turn
    /// that translation into a velocity that would launch nearby props.
    pub(super) fn carry_player(&mut self, feet: Vec3, height: f32) {
        if let Some(b) = self.world.bodies.get_mut(self.player) {
            let p = feet + Vec3::Z * (height * 0.5);
            b.set_translation(p, false);
            b.set_next_kinematic_translation(p);
        }
    }

    /// Take the player's box out of the world (free flight, a mod).
    pub fn park_player(&mut self) {
        if let Some(b) = self.world.bodies.get_mut(self.player) {
            b.set_translation(Vec3::new(0.0, 0.0, 1.0e4), false);
        }
    }

    fn met(&self, c: ColliderHandle) -> Met {
        match self.by_collider.get(&c) {
            Some(id) => Met::Prop(*id),
            None => self.solids.get(&c).map_or(Met::Ground, |s| Met::Solid(*s)),
        }
    }

    /// Sweep a box of half sizes `half` with its centre from `from` to `to`, against the ground, the buildings and trees, and
    /// the props that aren't held.
    pub fn sweep_box(&self, from: Vec3, to: Vec3, half: Vec3) -> Option<HullHit> {
        let shape = Cuboid::new(half);
        let filter = QueryFilter::new().exclude_rigid_body(self.player).groups(groups(G_PLAYER, G_TERRAIN | G_SOLID | G_PROP));
        let options = ShapeCastOptions { max_time_of_impact: 1.0, target_distance: 0.0, stop_at_penetration: false, compute_impact_geometry_on_penetration: true };
        let (c, hit) = self.world.cast_shape(&Pose3::from_translation(from), to - from, &shape, options, filter)?;
        // (Rapier's query: `normal1` and `witness1` are the collider's, in the world's frame.)
        Some(HullHit { fraction: hit.time_of_impact.clamp(0.0, 1.0), normal: hit.normal1, point: hit.witness1, met: self.met(c) })
    }

    // Parry 0.31 supports shape casts and contacts against a height field,
    // but intersection_test(Cuboid, HeightField) returns Unsupported. The
    // intersection iterator silently skips that pair. Query the triangles
    // here, keeping removed cells (open leads) and both sides of the lid.
    fn box_hits_field(&self, handle: ColliderHandle, pose: &Pose3, half: Vec3) -> bool {
        let Some(c) = self.world.colliders.get(handle) else { return false };
        rapier3d::parry::query::contact(
            c.position(), c.shape(), pose, &Cuboid::new(half), 0.0,
        ).is_ok_and(|hit| hit.is_some_and(|h| h.dist <= 0.0))
    }

    /// Development measurement against the actual bed triangles. On a slope
    /// the uphill corner of the player's box can land before its centre.
    pub(super) fn bed_contact(&self, feet: Vec3, half: Vec3) -> Option<(f32, Vec3)> {
        let bed = self.world.colliders.get(self.terrain.as_ref()?.0)?;
        let pose = Pose3::from_translation(feet + Vec3::Z * half.z);
        let hit = rapier3d::parry::query::contact(
            bed.position(), bed.shape(), &pose, &Cuboid::new(half), 0.5,
        ).ok()??;
        Some((hit.dist, hit.point1))
    }

    /// Is a box at `centre` through the ground's surface?
    pub fn box_in_ground(&self, centre: Vec3, half: Vec3) -> bool {
        // Bed recovery searches upward. A diver touching a drifting sheet
        // needs clearance on the underside instead (water::clear_ice).
        self.terrain.as_ref().is_some_and(|(h, _)| self.box_hits_field(*h, &Pose3::from_translation(centre), half))
    }

    /// Is a box at `centre` inside the ground, a building, a tree or a prop?
    pub fn box_blocked(&self, centre: Vec3, half: Vec3) -> bool {
        if self.box_in_ground(centre, half)
            || (self.ice.is_some() && self.ice_span(centre, half.x.max(half.y))
                .is_some_and(|(lo, hi)| centre.z + half.z >= lo && centre.z - half.z <= hi))
        {
            return true;
        }
        self.box_hits_obstacle(Pose3::from_translation(centre), half)
    }

    /// Test a parked hull in its own axes. Its world-aligned bounds can
    /// extend through a slope even when all three feet sit flat on it.
    pub(crate) fn hull_blocked(&self, centre: Vec3, rot: Quat, half: Vec3) -> bool {
        let pose = Pose3::from_parts(centre, rot);
        self.terrain.as_ref().is_some_and(|(h, _)| self.box_hits_field(*h, &pose, half))
            || self.hull_hits_ice(&pose, half)
            || self.box_hits_obstacle(pose, half)
    }

    fn box_hits_obstacle(&self, pose: Pose3, half: Vec3) -> bool {
        let shape = Cuboid::new(half);
        let filter = QueryFilter::new().exclude_rigid_body(self.player).groups(groups(G_PLAYER, G_SOLID | G_PROP));
        self.world.intersect_shape(pose, &shape, filter).next().is_some()
    }

    /// A ray against the ground and every prop (a held one too unless `skip` names it).
    pub fn ray(&self, origin: Vec3, dir: Vec3, max: f32, skip: Option<u32>) -> Option<RayHit> {
        let mut filter = QueryFilter::new().exclude_rigid_body(self.player);
        let skip_handle = skip.and_then(|id| self.props.get(&id)).map(|p| p.handle);
        if let Some(h) = skip_handle {
            // (One exclusion at a time: the player's box is told apart by its group instead.)
            filter = QueryFilter::new().exclude_rigid_body(h).groups(groups(G_PROP | G_HELD | G_TERRAIN | G_SOLID, G_TERRAIN | G_SOLID | G_PROP | G_HELD));
        }
        let ray = Ray::new(origin, dir);
        let (c, hit) = self.world.cast_ray_and_get_normal(&ray, max, true, filter)?;
        Some(RayHit { dist: hit.time_of_impact, point: origin + dir * hit.time_of_impact, normal: hit.normal, met: self.met(c) })
    }

    /// One tick: the world steps, the props' poses move on, and what hit hard is listed.
    pub fn step(&mut self, impacts: &mut Vec<Impact>) {
        let dt = self.world.integration_parameters.dt;
        self.world.gravity = Vec3::new(0.0, 0.0, -self.gravity);
        // Off the height field nothing holds a prop up: frozen there, let go once the field covers it again.
        let reach = self.terrain.as_ref().map(|t| t.1.half() - 3.0);
        for p in self.props.values_mut() {
            let Some(b) = self.world.bodies.get_mut(p.handle) else { continue };
            let at = b.translation();
            let out = reach.is_none_or(|r| at.x.abs() > r || at.y.abs() > r);
            if out != p.out_of_range {
                p.fluid.finish_step(b);
                p.out_of_range = out;
                let fixed = p.frozen || out;
                b.set_body_type(if fixed { RigidBodyType::Fixed } else { RigidBodyType::Dynamic }, !fixed);
            }
        }
        self.world.step();
        let g = Vec3::new(0.0, 0.0, -self.gravity * dt);
        for p in self.props.values_mut() {
            let Some(b) = self.world.bodies.get_mut(p.handle) else { continue };
            p.last_vel += p.fluid.finish_step(b);
            p.prev = p.now;
            p.now = Pose { pos: b.translation(), rot: *b.rotation() };
            let v = b.linvel();
            p.quiet = (p.quiet - dt).max(0.0);
            if b.is_dynamic() && !p.held {
                // What changed its velocity beyond gravity: a hit (Source: nothing under 70 units/s is heard).
                let dv = (v - p.last_vel - g).length();
                if dv > 1.3 && p.quiet == 0.0 {
                    impacts.push(Impact { id: p.id, at: b.center_of_mass(), speed: dv, snow: 0.0 });
                    p.quiet = 0.12;
                }
            }
            p.last_vel = v;
        }
    }

    /// After new ground: nothing may be left under it (a finer node's heights can be metres off a coarser one's).
    pub fn lift_onto_ground(&mut self) {
        let Some((_, grid)) = self.terrain.as_ref() else { return };
        for p in self.props.values_mut() {
            let Some(b) = self.world.bodies.get_mut(p.handle) else { continue };
            let at = b.translation();
            let Some(h) = grid.height(at.x, at.y) else { continue };
            // (Its middle under the ground by more than it could be lying there.)
            if at.z < h - 0.05 {
                let lift = h + p.radius * 0.5 - at.z;
                b.set_translation(at + Vec3::Z * lift, true);
                p.now.pos.z += lift;
                p.prev = p.now;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::movement::{TICK, UNIT_M};

    fn frame() -> LocalFrame {
        LocalFrame::at(ObjectRef::Body(0), DVec3::ONE, DVec3::new(0.0, 0.0, 6.371e6))
    }

    fn flat(z: f32) -> TerrainGrid {
        TerrainGrid { n: 65, cell: 1.0, heights: vec![z; 65 * 65] }
    }

    #[test]
    fn uphill_support_is_above_the_centre_and_detects_penetration() {
        let mut w = SandboxWorld::new(frame(), TICK);
        let mut grid = flat(391.0);
        for (i, h) in grid.heights.iter_mut().enumerate() {
            *h += (i % grid.n) as f32 * 0.45 - 14.4;
        }
        w.set_terrain(grid);
        let half = super::super::Tracer::hull(false);
        let feet = Vec3::Z * (391.0 + 0.45 * half.x);
        let (gap, point) = w.bed_contact(feet, half).unwrap();
        assert!(gap.abs() < 0.001 && (point.z - feet.z).abs() < 0.001, "{gap} {point:?}");
        assert!((point.x - half.x).abs() < 0.001);
        assert!(feet.z - w.terrain().unwrap().height(0.0, 0.0).unwrap() > 0.13);
        assert!(w.bed_contact(feet - Vec3::Z * 0.02, half).unwrap().0 < -0.01);
        assert!(w.bed_contact(feet + Vec3::Z * 0.12, half).unwrap().0 > 0.10);
        assert!(w.bed_contact(feet + Vec3::Z, half).is_none());
    }

    #[test]
    fn the_frame_is_east_north_up() {
        // On the equator at longitude 90 W (+z in the body frame): up is +z, north +y, east -x... by the right hand: N x U.
        let f = frame();
        assert!((f.axes.z_axis - DVec3::Z).length() < 1e-12);
        assert!((f.axes.y_axis - DVec3::Y).length() < 1e-12);
        assert!((f.axes.x_axis - DVec3::Y.cross(DVec3::Z)).length() < 1e-12);
        let p = DVec3::new(3.0, -4.0, 5.0);
        assert!((f.from_body(f.to_body(p)) - p).length() < 1e-6);
        // A flattened body: up is the ellipsoid's normal, not the radius.
        let shape = DVec3::new(1.0, 0.9, 1.0);
        let at = DVec3::new(0.0, 0.5, 0.7).normalize() * shape * 6.0e6;
        let f = LocalFrame::at(ObjectRef::Body(0), shape, at);
        let radial = at.normalize();
        assert!(f.axes.z_axis.dot(radial) < 0.9999 && f.axes.z_axis.y > radial.y);
    }

    /// What the Skate 3 mod rides on: the ground and every kind of solid piece (a trunk is a compound), each triangle
    /// facing out (the simulation's triangles are one-sided).
    #[test]
    fn the_static_triangles_hold_the_ground_and_every_solid_facing_out() {
        let mut w = SandboxWorld::new(frame(), TICK);
        w.set_terrain(flat(0.0));
        let (_, ground) = w.static_triangles();
        assert_eq!(ground.len(), 64 * 64 * 2);
        let rev = w.statics_rev;
        let corners: Vec<Vec3> = [-1.0f32, 1.0].iter().flat_map(|&x| [-1.0f32, 1.0].map(move |y| (x, y))).flat_map(|(x, y)| [Vec3::new(x, y, 0.0), Vec3::new(x, y, 2.0)]).collect();
        let pieces = [
            (SolidShape::Box(Vec3::new(1.0, 2.0, 3.0)), Vec3::new(10.0, 0.0, 3.0)),
            (SolidShape::Hull(corners), Vec3::new(-10.0, 0.0, 0.0)),
            (SolidShape::Trunk { radius: 0.4, half_height: 3.0 }, Vec3::new(0.0, 10.0, 3.0)),
        ];
        for (shape, at) in &pieces {
            w.add_solid(shape, *at, Quat::from_rotation_z(0.3), Surface::Concrete).unwrap();
        }
        assert_ne!(w.statics_rev, rev);
        let (v, t) = w.static_triangles();
        let solid = &t[ground.len()..];
        // Every piece is there: a triangle near each.
        for (_, at) in &pieces {
            assert!(solid.iter().any(|tri| (v[tri[0] as usize] - *at).length() < 5.0), "no triangles near {at}");
        }
        // Facing out: away from the piece's middle.
        for tri in solid {
            let (a, b, c) = (v[tri[0] as usize], v[tri[1] as usize], v[tri[2] as usize]);
            let mid = pieces.iter().map(|p| p.1).min_by(|p, q| (*p - a).length().total_cmp(&(*q - a).length())).unwrap();
            let centre = if mid.x < -5.0 { mid + Vec3::Z } else { mid };
            assert!((b - a).cross(c - a).dot((a + b + c) / 3.0 - centre) > 0.0, "a triangle faces in");
        }
        // The ground faces up.
        let g = ground[0];
        assert!((v[g[1] as usize] - v[g[0] as usize]).cross(v[g[2] as usize] - v[g[0] as usize]).z > 0.0);
    }

    #[test]
    fn a_prop_falls_at_the_worlds_gravity_and_rests_on_the_ground() {
        let mut w = SandboxWorld::new(frame(), TICK);
        w.set_terrain(flat(2.0));
        w.gravity = 3.7;
        let shape = PropShape::Box { centre: Vec3::ZERO, half: Vec3::splat(0.25) };
        let id = w.spawn(&shape, Vec3::new(1.0, 2.0, 12.0), Quat::IDENTITY, 20.0, Surface::WoodCrate).unwrap();
        let mut impacts = Vec::new();
        // Half a second of free fall: g t^2 / 2.
        let ticks = (0.5 / TICK).round() as usize;
        for _ in 0..ticks {
            w.step(&mut impacts);
        }
        let t = ticks as f32 * TICK;
        let fallen = 12.0 - w.prop(id).unwrap().now.pos.z;
        assert!((fallen - 0.5 * 3.7 * t * t).abs() < 0.08, "fell {fallen}");
        assert!(impacts.is_empty());
        for _ in 0..600 {
            w.step(&mut impacts);
        }
        let z = w.prop(id).unwrap().now.pos.z;
        assert!((z - 2.25).abs() < 0.02, "rests at {z}");
        assert!(!impacts.is_empty(), "the landing was heard");
        // Off the field it is held, not dropped.
        let far = w.spawn(&shape, Vec3::new(200.0, 0.0, 30.0), Quat::IDENTITY, 20.0, Surface::WoodCrate).unwrap();
        for _ in 0..100 {
            w.step(&mut impacts);
        }
        assert!((w.prop(far).unwrap().now.pos.z - 30.0).abs() < 1e-3);
    }

    #[test]
    fn the_ground_field_follows_the_grid() {
        // A slope rising to the north: 0.5 m a metre.
        let n = 65;
        let mut heights = vec![0.0; n * n];
        for iy in 0..n {
            for ix in 0..n {
                heights[iy * n + ix] = (iy as f32 - 32.0) * 0.5;
            }
        }
        let grid = TerrainGrid { n, cell: 1.0, heights };
        assert!((grid.height(3.0, 10.0).unwrap() - 5.0).abs() < 1e-4);
        let mut w = SandboxWorld::new(frame(), TICK);
        w.set_terrain(grid);
        for (x, y) in [(0.0, 0.0), (5.0, 10.0), (-7.5, -12.25), (20.0, 3.3)] {
            let hit = w.ray(Vec3::new(x, y, 100.0), -Vec3::Z, 500.0, None).expect("ground");
            assert!((hit.point.z - y * 0.5).abs() < 0.01, "at {x} {y}: {}", hit.point.z);
            assert_eq!(hit.met, Met::Ground);
            // The slope's normal leans south.
            assert!(hit.normal.y < -0.3 && hit.normal.z > 0.8, "{:?}", hit.normal);
        }
        // The player's box stops on it.
        let half = Vec3::new(0.3, 0.3, 0.68);
        let hit = w.sweep_box(Vec3::new(0.0, 0.0, 10.0), Vec3::new(0.0, 0.0, -10.0), half).expect("lands");
        let z = 10.0 - 20.0 * hit.fraction;
        // Its northern edge (0.3 m north, 0.15 m higher) touches first; the normal is the slope's.
        assert!((z - (0.68 + 0.15)).abs() < 0.02, "box centre at {z}");
        assert!(hit.normal.y < -0.3 && hit.normal.z > 0.8, "{:?}", hit.normal);
    }

    #[test]
    fn carrying_the_player_with_a_beach_does_not_impart_a_velocity() {
        let mut w = SandboxWorld::new(frame(), TICK);
        let mut impacts = Vec::new();
        for z in [0., 48., -12., 0.] {
            w.set_terrain(flat(z));
            let at = Vec3::Z * z;
            w.carry_player(at, 1.4);
            w.set_player(at, 0.3, 1.4);
            w.step(&mut impacts);
            let b = w.world.bodies.get(w.player).unwrap();
            assert!((b.translation().z - z - 0.7).abs() < 1e-5);
            assert!(b.linvel().length() < 1e-4);
        }
        // Real motion still produces the contact velocity of a kinematic body.
        w.set_player(Vec3::X * 2. * TICK, 0.3, 1.4);
        w.step(&mut impacts);
        assert!((w.world.bodies.get(w.player).unwrap().linvel().x - 2.).abs() < 0.001);
    }

    #[test]
    fn new_ground_replaces_the_old_at_once() {
        // Finer terrain arrives and the field is made again, between ticks: the next sweep must meet the new one, not
        // nothing (he fell through the planet).
        let mut w = SandboxWorld::new(frame(), TICK);
        let half = Vec3::new(0.3, 0.3, 0.68);
        let mut impacts = Vec::new();
        for (i, z) in [0.0_f32, -80.0, -60.0, 5.0].into_iter().enumerate() {
            w.set_terrain(flat(z));
            let hit = w.sweep_box(Vec3::new(1.0, 1.0, z + 3.0), Vec3::new(1.0, 1.0, z - 3.0), half).unwrap_or_else(|| panic!("field {i} at {z} is not there"));
            assert!(((z + 3.0 - 6.0 * hit.fraction) - (z + 0.68)).abs() < 0.01, "field {i}");
            let ray = w.ray(Vec3::new(0.0, 0.0, 500.0), -Vec3::Z, 1000.0, None).expect("ray");
            assert!((ray.point.z - z).abs() < 0.01, "field {i}: the ray met {}", ray.point.z);
            for _ in 0..3 {
                w.step(&mut impacts);
            }
            let ray = w.ray(Vec3::new(0.0, 0.0, 500.0), -Vec3::Z, 1000.0, None).expect("ray after steps");
            assert!((ray.point.z - z).abs() < 0.01, "field {i} after steps: the ray met {}", ray.point.z);
        }
    }

    #[test]
    fn rebasing_keeps_props_where_they_are_on_the_planet() {
        let mut w = SandboxWorld::new(frame(), TICK);
        let shape = PropShape::Ball { centre: Vec3::ZERO, radius: 0.2 };
        let id = w.spawn(&shape, Vec3::new(10.0, 20.0, 3.0), Quat::from_rotation_z(0.3), 5.0, Surface::Rubber).unwrap();
        let before = w.frame.to_body(w.prop(id).unwrap().now.pos.as_dvec3());
        let to = LocalFrame::at(w.frame.obj, DVec3::ONE, w.frame.to_body(DVec3::new(40.0, -30.0, 0.0)));
        w.rebase(to);
        let after = w.frame.to_body(w.prop(id).unwrap().now.pos.as_dvec3());
        assert!((after - before).length() < 1e-3, "{}", (after - before).length());
        let p = w.prop(id).unwrap().now.pos;
        assert!((p.x + 30.0).abs() < 0.01 && (p.y - 50.0).abs() < 0.01);
    }

    /// The carry's maths (`carry_frame`, `Carried`), as `SandboxWorld::resize` uses them each frame: a point that doesn't
    /// move, on a sloped field, through a round trip of sizes in many small steps, comes back exactly; the anchor too.
    #[test]
    fn a_carried_point_comes_back_exactly_from_a_round_trip_of_sizes() {
        const R: f64 = 6.371e6;
        let made = Size { radius_m: R, shape: DVec3::new(1.0, 0.9966, 1.0) };
        let frame = LocalFrame::at(ObjectRef::Body(3), made.shape, DVec3::new(0.3, 0.6, -0.5).normalize() * R);
        let grid = TerrainGrid { n: 65, cell: 1.0, heights: (0..65 * 65).map(|i| 0.1 * ((i % 65) as f32 - 32.0) - 0.05 * ((i / 65) as f32 - 32.0)).collect() };
        let ground = |x: f64, y: f64| grid.height_f64(x, y);
        // On the field, and off it (more than 32 m out): his offset of 517 m is the reviewer's.
        for start in [Vec3::new(7.0, -4.0, 0.9), Vec3::new(-517.7328, 12.5, 3.0)] {
            let mut c = Carried::new(1, start, 1.0, Stretch::NONE, &ground);
            let mut s = Stretch::NONE;
            let sizes = (0..=600).map(|f| 1.0 + 1e-4 * f as f64 / 600.0).chain((0..=600).rev().map(|f| 1.0 + 1e-4 * f as f64 / 600.0));
            for k in sizes {
                let now = Size { radius_m: R * k, ..made };
                c.follow(c.placed, s, &ground);
                let (to, stretch, error) = carry_frame(&frame, made, now, grid.extent());
                assert_eq!(error, 0.0, "a kept shape stretches evenly");
                assert_eq!(to.anchor, frame.anchor * k);
                s = stretch;
                c.place(s);
            }
            assert_eq!(s, Stretch::NONE);
            assert!((c.exact(s) - start.as_dvec3()).length() < 1e-9, "{start}: {}", c.exact(s));
            assert_eq!(c.place(s), start);
        }
    }

    /// A million changes of a billionth of the size each are one change of a thousandth: nothing is lost under an f32's
    /// last digit (a chain of f32 steps lost all of it), and the place is the one a single step gives.
    #[test]
    fn a_million_tiny_steps_are_one_big_step() {
        let grid = TerrainGrid { n: 9, cell: 10.0, heights: (0..81).map(|i| (i % 9) as f32 * 0.5).collect() };
        let ground = |x: f64, y: f64| grid.height_f64(x, y);
        let start = Vec3::new(-23.4567, 31.25, 3.0);
        let mut chain = Carried::new(1, start, UNIT_M as f64, Stretch::NONE, &ground);
        let mut s = Stretch::NONE;
        for f in 1..=1_000_000u32 {
            chain.follow(chain.placed, s, &ground);
            let k = 1.0 + 1e-9 * f as f64;
            s = Stretch { across: k, up: k };
            chain.place(s);
        }
        let mut one = Carried::new(1, start, UNIT_M as f64, Stretch::NONE, &ground);
        let big = Stretch { across: 1.0 + 1e-3, up: 1.0 + 1e-3 };
        assert!((s.across - big.across).abs() < 1e-15);
        assert!((chain.exact(s) - one.exact(big)).length() < 1e-9, "{} against {}", chain.exact(s), one.exact(big));
        assert_eq!(chain.place(s), one.place(big));
        // And the change really happened: a thousandth of his 74 cm from the anchor.
        let moved = (one.exact(big) - Carried::new(1, start, UNIT_M as f64, Stretch::NONE, &ground).exact(Stretch::NONE)).truncate().length();
        assert!((moved - 1e-3 * start.truncate().length() as f64 * UNIT_M as f64).abs() < 1e-8, "{moved}");
    }

    /// A change of the body's shape stretches the ground unevenly: `carry_frame` says how far off a field carried so is.
    #[test]
    fn a_change_of_shape_is_measured_as_the_carry_error() {
        let made = Size { radius_m: 1.0e6, shape: DVec3::ONE };
        let frame = LocalFrame::at(ObjectRef::Body(0), made.shape, DVec3::new(0.5, 0.5, 0.5).normalize() * 1.0e6);
        let extent = DVec3::new(60.0, 60.0, 5.0);
        let (_, s, error) = carry_frame(&frame, made, Size { radius_m: 1.0e6, shape: DVec3::new(1.0, 0.99, 1.0) }, extent);
        // A hundredth flatter: the 60 m field is stretched unevenly by tens of centimetres.
        assert!(error > 0.03 && error < 2.0, "{error}");
        assert!((s.across - 1.0).abs() < 0.01 && (s.up - 1.0).abs() < 0.01);
        let (_, _, tiny) = carry_frame(&frame, made, Size { radius_m: 1.0e6, shape: DVec3::new(1.0, 1.0 - 1e-7, 1.0) }, extent);
        assert!(tiny < 1e-4, "{tiny}");
    }

    /// The world itself: a crate on the field and the field come back to where they were made after a round trip of sizes.
    #[test]
    fn a_world_resized_and_back_is_as_it_was() {
        let mut w = SandboxWorld::new(frame(), TICK);
        let size = Size { radius_m: 6.371e6, shape: DVec3::ONE };
        w.set_terrain(TerrainGrid { n: 65, cell: 1.0, heights: (0..65 * 65).map(|i| 0.05 * (i % 65) as f32).collect() });
        w.made_for(size);
        let id = w.spawn(&PropShape::Box { centre: Vec3::ZERO, half: Vec3::splat(0.25) }, Vec3::new(5.0, -3.0, 2.0), Quat::IDENTITY, 10.0, Surface::WoodCrate).unwrap();
        let (anchor, cell, heights) = (w.frame.anchor, w.terrain().unwrap().cell, w.terrain().unwrap().heights.clone());
        for k in [1.3, 0.2, 0.2000001, 7.5, 1.0] {
            assert!(w.resize(Size { radius_m: size.radius_m * k, ..size }).is_some());
            let p = w.prop(id).unwrap().now.pos;
            assert!((p.truncate() - Vec3::new(5.0, -3.0, 0.0).truncate() * k as f32).length() < 1e-4 * k as f32, "{k}: {p}");
        }
        assert!(w.resize(size).is_none(), "nothing changed");
        assert_eq!((w.frame.anchor, w.terrain().unwrap().cell), (anchor, cell));
        assert_eq!(w.terrain().unwrap().heights, heights);
        assert_eq!(w.prop(id).unwrap().now.pos, Vec3::new(5.0, -3.0, 2.0));
    }
}
