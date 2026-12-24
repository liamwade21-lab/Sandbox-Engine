//! The Faulcon DeLacy Sidewinder mod (`docs/spec-mods-sidewinder.md`): Elite Dangerous's starter ship, spawned from the Q
//! menu's Mods tab where the player looks, parked on its gear, a solid thing to walk round; boarded with E and flown by Elite's
//! rules (`crates/elite-sim`) in the steps that follow.
//!
//! - The parked ship's truth is its pose in its body's frame (`Parked`); everything else reads it. Near the player, with
//!   nobody in it, the ship is one prop of the sandbox's world (ARCHITECTURE.md A11: the physics gun moves it, Z undoes it)
//!   and `keep_in_world` writes `Parked` from the prop every frame; seated, the flight writes `Parked` and the ship stands in
//!   the world as solid pieces while landed. The prop is made again in a world made again (another body, or the world
//!   dropped); a rebase moves it with the other props. The solid pieces are made again after a rebase (it takes them all out).
//! - Spawning is its own request (`ShipRequest`), not "the mod on": a parked ship stays when another mod is turned on
//!   (the spec's edge cases). Boarding (E, `seat.rs`) is what turns the mod on.
//! - Its files are read on a worker thread at the first spawn (`assets::load`), checked as every mod's are
//!   (`mods::load_sidewinder`): Elite's own hull, gear, cockpit and chairs, posed by Elite's rigs (ARCHITECTURE.md A6).
//! - `parts.rs` says which pose the moving parts have; `draw.rs` draws every rig node's model with `ShipMaterial`
//!   (`material.rs`), lit by the sandbox's light records as the props are.
//! - `mouse_widget.rs` is Elite's mouse widget in the seat (the dot and the arrow of the mouse's virtual stick), measured
//!   from the recordings; `hud.rs` draws it.
//! - `dev.rs` is the mod's test commands (`--run "sw ..."`), each area's own reached from it.
//! - `convert` (tests only) makes the mod's files from Elite's files.

pub mod assets;
pub mod beam;
pub mod chair;
mod dev;
pub mod draw;
mod exposure;
pub mod facts;
pub mod hyper;
pub mod lights;
mod machines;
pub mod material;
mod mouse_widget;
pub mod panels;
pub mod parts;
pub mod hud;
pub mod hud_anchor;
pub mod pilot;
pub mod seat;
pub mod shadow;
pub mod solids;
mod tunnel;
mod sound;
pub mod ui;

#[cfg(test)]
mod convert;

pub use assets::{load, ShipShape, SidewinderAssets};
pub use dev::dev_command;
pub use pilot::MouseSetting;

use bevy::math::{DQuat, DVec3, Mat3, Vec3};
use bevy::prelude::*;
use bevy::tasks::{futures, AsyncComputeTaskPool, Task};
use se_core::catalog::ObjectRef;

use crate::mods::{ModControl, ModRegistry};
use crate::sandbox::props::Props;
use crate::sandbox::world::{PropShape, SandboxWorld, SolidHandle, SolidShape, Surface};
use crate::sandbox::Sandbox;
use crate::system::SystemBody;
use crate::terrain::Terrain;

type Sea<'a> = Option<(&'a SystemBody, &'a Terrain)>;

/// The mod's folder name and code.
pub const CODE: &str = "sidewinder";
/// The spawn rule (the spec's F1): the ship's middle at least this far ahead, at the first clear place within the farthest.
const SPAWN_NEAREST_M: f32 = 18.0;
const SPAWN_FARTHEST_M: f32 = 60.0;
const SPAWN_STEP_M: f32 = 2.0;
/// The most the ground may rise between the gear's feet for a place to count as level enough to set the ship down on.
const SPAWN_MOST_SLOPE_M: f32 = 1.5;
/// A spawn asked for while the player isn't on foot yet (the Q menu turned another mod off) waits this long at most.
const SPAWN_WAIT_S: f32 = 10.0;
/// It is in the sandbox's world (a prop, or its solid pieces while seated) while it is this near the world's anchor.
pub(super) const SOLID_REACH_M: f64 = 1500.0;

/// What the Mods row, a test command or the game asks of the ship.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShipRequest {
    /// A fresh ship where the player looks (an old one goes).
    Spawn,
    /// Fuel, hull, modules, canopy and shields back to full (the spec's D5: free, while landed).
    Restock,
    /// The ship goes.
    Remove,
}

/// The ship where it stands: its pose in its body's frame, and what it is in the sandbox's world while near (a prop with
/// nobody in it, solid pieces while seated and landed).
pub struct Parked {
    /// Which ship this is: raised once for each new ship (a spawn, one replacing the last too), never by the ship moving
    /// (carried, thrown, flown, boarded or left). What must tell a new ship from the same one reads this and nothing else.
    pub spawn: u32,
    pub obj: ObjectRef,
    /// The model's origin (between the gear's feet, on the ground), body frame, metres.
    pub pos: DVec3,
    /// Model space to the body's frame.
    pub rot: DQuat,
    solids: Vec<SolidHandle>,
    /// The world's `solids_cleared` count the pieces were added under: when it changes they are gone (a rebase).
    solids_epoch: Option<u32>,
    /// Its prop: the world's `id` and the prop's (a world made again holds no prop of the old one's).
    prop: Option<(u32, u32)>,
    /// The next prop is set down on its feet (`set_down_on_feet`): he has sat in it since the last. Cleared only once it is
    /// (`put_back`, which waits for the ground under the feet); a new ship starts without it.
    set_down: bool,
    /// Its prop has come down onto its feet since it last left the ground or was held, and the seconds it has rested on all
    /// three so far (`kept_awake`).
    down: bool,
    on_feet: f32,
}

impl Parked {
    /// Its prop, if it is in this world.
    fn prop_in(&self, world: &SandboxWorld) -> Option<u32> {
        self.prop.filter(|&(w, id)| w == world.id && world.prop(id).is_some()).map(|(_, id)| id)
    }

    /// Its own velocity (body frame, m/s): its prop's in the sandbox's world, at rest without one (`Pilot::boarding`).
    pub fn velocity(&self, world: Option<&SandboxWorld>) -> DVec3 {
        world.and_then(|w| Some(w.frame.axes * w.motion(self.prop_in(w)?)?.1.as_dvec3())).unwrap_or(DVec3::ZERO)
    }
}

#[derive(Resource, Default)]
pub struct Sidewinder {
    pub parked: Option<Parked>,
    loading: Option<Task<Result<assets::Loaded, crate::mods::FileFault>>>,
    /// A spawn waiting for the files or for the player to be on foot, and for how long it has waited.
    want_spawn: Option<f32>,
    /// The ships spawned so far (the last one's `Parked::spawn`).
    spawns: u32,
}

/// The model's axes in the sandbox's local frame (x east, y north, z up) for a ship whose nose points along `nose` (taken
/// across `up`) and whose up is `up`: model X right, Y up, -Z the nose.
fn model_axes(nose: Vec3, up: Vec3) -> Mat3 {
    let f = (nose - up * nose.dot(up)).normalize_or(up.any_orthonormal_vector());
    let right = f.cross(up);
    Mat3::from_cols(right, up, -f)
}

/// The up of the ground under the feet: the normal of the plane through the three ground points (`Vec3::Z` with fewer).
fn feet_up(ground: &[Vec3]) -> Vec3 {
    let [a, b, c] = ground else { return Vec3::Z };
    let n = (*b - *a).cross(*c - *a).normalize_or(Vec3::Z);
    if n.z < 0.0 { -n } else { n }
}

/// The middle of the feet (model space).
fn feet_mid(shape: &ShipShape) -> Vec3 {
    shape.feet.iter().copied().sum::<Vec3>() / shape.feet.len().max(1) as f32
}

/// The ship set down on its feet: its up the ground's under them (`ground`, local frame, the feet's order), its nose along
/// `nose` across it, the feet's middle (`feet_mid`, model space) on the ground's. Its origin and axes.
fn stand_on(ground: &[Vec3], nose: Vec3, feet_mid: Vec3) -> (Vec3, Mat3) {
    let axes = model_axes(nose, feet_up(ground));
    (ground.iter().copied().sum::<Vec3>() / ground.len().max(1) as f32 - axes * feet_mid, axes)
}

/// Where the ship goes for a spawn (the spec's F1): along the view, its middle 18 to 60 m ahead, level enough, clear of the
/// ground, buildings and props; nose towards the player; set down on its three feet (its up the ground's under them), so it
/// stands where it is put and nothing drops or rocks. The model's origin and its axes in the local frame.
fn spawn_place(sb: &Sandbox, shape: &ShipShape, sea: Sea<'_>) -> Result<(Vec3, Mat3), &'static str> {
    let world = sb.world.as_ref().ok_or("not on the ground")?;
    world.terrain().ok_or("the ground isn't ready")?;
    let ahead = Vec3::new(sb.forward.x, sb.forward.y, 0.0).normalize_or(Vec3::new(sb.yaw.cos(), sb.yaw.sin(), 0.0));
    let level = model_axes(-ahead, Vec3::Z);
    let centre = (shape.lo + shape.hi) * 0.5;
    let mut d = SPAWN_NEAREST_M;
    while d <= SPAWN_FARTHEST_M {
        // The model's middle (its box's, on the plan) this far ahead.
        let mid = Vec3::new(sb.eye.x, sb.eye.y, 0.0) + ahead * d;
        let origin = mid - level * Vec3::new(centre.x, 0.0, centre.z);
        let ground: Option<Vec<Vec3>> = shape.feet.iter().map(|f| {
            let p = origin + level * *f;
            // Over water, put the ship at the waterline and let the
            // unattended hull find its draft under buoyancy.
            world.landing_height(p.x, p.y, sea).map(|h| Vec3::new(p.x, p.y, h))
        }).collect();
        d += SPAWN_STEP_M;
        let Some(ground) = ground else { continue };
        let (top, low) = ground.iter().fold((f32::MIN, f32::MAX), |(a, b), g| (a.max(g.z), b.min(g.z)));
        if top - low > SPAWN_MOST_SLOPE_M {
            continue;
        }
        let (at, axes) = stand_on(&ground, -ahead, feet_mid(shape));
        // Keep 30 cm over the gear, measured along the ship's up.
        let lo = Vec3::new(shape.lo.x, shape.feet.iter().map(|f| f.y).fold(f32::MIN, f32::max) + 0.3, shape.lo.z);
        let centre = at + axes * ((lo + shape.hi) * 0.5);
        if world.hull_blocked(centre, Quat::from_mat3(&axes).normalize(), (shape.hi - lo) * 0.5) {
            continue;
        }
        return Ok((at, axes));
    }
    Err("There is no room for the ship here")
}

/// Where the ship stands in the world's frame: its origin and its turn from model space.
fn local_pose(world: &SandboxWorld, p: &Parked) -> (Vec3, Quat) {
    (world.frame.from_body(p.pos).as_vec3(), (world.frame.rotation().inverse() * p.rot).normalize().as_quat())
}

/// Takes the ship's solid pieces out of the world if they are still in it (the caller refreshes the world's query tree).
fn drop_solids(world: &mut SandboxWorld, p: &mut Parked) {
    if p.solids_epoch.take() == Some(world.solids_cleared) {
        for h in p.solids.drain(..) {
            world.remove_solid(h);
        }
    }
    p.solids.clear();
}

/// Takes the ship's prop out of the world if it is in it, and a gun holding it lets go (the caller refreshes the world's
/// query tree).
fn drop_prop(world: &mut SandboxWorld, held: &mut Option<u32>, p: &mut Parked) {
    if let Some(id) = p.prop_in(world) {
        world.remove(id);
        if *held == Some(id) {
            *held = None;
        }
    }
    p.prop = None;
}

/// Takes the ship out of the sandbox's world, whatever it is there (its prop or its solid pieces): it goes, or another
/// takes its place.
fn take_out(sb: &mut Sandbox, p: &mut Parked) {
    match sb.world.as_mut() {
        Some(world) => {
            drop_prop(world, &mut sb.held, p);
            drop_solids(world, p);
            world.wake_props();
            world.refresh();
        }
        None => {
            p.solids.clear();
            p.solids_epoch = None;
            p.prop = None;
        }
    }
}

/// The ship as one prop of the world where `Parked` has it, at rest, of the flight's own mass (`Pilot::mass_t`).
fn add_prop(world: &mut SandboxWorld, p: &mut Parked, shape: &ShipShape, mass_kg: f32) {
    // (A new prop comes down onto its feet before it may sleep: `kept_awake`.)
    p.down = false;
    p.on_feet = 0.0;
    let (at, rot) = local_pose(world, p);
    p.prop = world.spawn(&PropShape::Hulls(shape.hulls.clone()), at, rot, mass_kg, Surface::Metal).map(|id| (world.id, id));
    match p.prop {
        Some((_, id)) => {
            world.landing_pads(id, &shape.feet, &shape.pad_sizes);
            info!("sidewinder: a prop of the sandbox's world (prop {id}, {mass_kg:.0} kg) at {:.2} {:.2} {:.2} m", at.x, at.y, at.z);
        }
        None => warn!("sidewinder: its pieces make no prop"),
    }
}

/// The ship's prop put back where `Parked` has it (`add_prop`), and whether it was. Out of the seat (`Parked::set_down`) it
/// is set down on its feet first (`set_down_on_feet`), and it WAITS for the ground (ARCHITECTURE.md A12): until the
/// sandbox's ground field reaches under every foot (on the release frame it is still round where he last walked; the
/// sandbox moves it to where he is set down) nothing is made, the flag stays and the ship is in the world as nothing, drawn
/// where `Parked` has it. Made at the flown pose, it dropped and slid.
fn put_back(world: &mut SandboxWorld, p: &mut Parked, shape: &ShipShape, mass_kg: f32, sea: Sea<'_>) -> bool {
    if p.set_down {
        let Some((pos, rot)) = set_down_on_feet(world, p, shape, sea) else { return false };
        (p.pos, p.rot) = (pos, rot);
        p.set_down = false;
    }
    add_prop(world, p, shape, mass_kg);
    true
}

/// `Parked` from its prop's pose this frame, between the prop's last two ticks as the props are drawn (`props::place_props`).
fn follow_prop(world: &SandboxWorld, id: u32, t: f32, p: &mut Parked) {
    let Some(pose) = world.prop(id).map(|prop| prop.between(t)) else { return };
    p.pos = world.frame.to_body(pose.pos.as_dvec3());
    p.rot = (world.frame.rotation() * pose.rot.as_dquat()).normalize();
}

/// Puts the ship's solid pieces in the sandbox's world where it stands (and refreshes the world's query tree).
fn add_solids(world: &mut SandboxWorld, p: &mut Parked, shape: &ShipShape) {
    let (at, rot) = local_pose(world, p);
    for pts in &shape.hulls {
        if let Some(h) = world.add_solid(&SolidShape::Hull(pts.clone()), at, rot, Surface::Metal) {
            p.solids.push(h);
        }
    }
    p.solids_epoch = Some(world.solids_cleared);
    world.wake_props();
    world.refresh();
}

/// The Mods row's, the keys' and the test commands' asks; the files read on a worker thread at the first spawn.
#[allow(clippy::too_many_arguments)]
fn handle_requests(
    mut commands: Commands,
    time: Res<Time<Real>>,
    mut ship: ResMut<Sidewinder>,
    mut sb: ResMut<Sandbox>,
    mut control: ResMut<ModControl>,
    mut reg: ResMut<ModRegistry>,
    assets: Option<Res<SidewinderAssets>>,
    mut msg: ResMut<crate::messages::Messages>,
    mut pilot: Option<ResMut<pilot::Pilot>>,
    mut seat: ResMut<seat::Seat>,
    mut props: ResMut<Props>,
    bodies: Query<(&SystemBody, &Terrain)>,
) {
    let ship = &mut *ship;
    // The files, once read.
    if let Some(task) = ship.loading.as_mut() {
        if let Some(done) = futures::check_ready(task) {
            ship.loading = None;
            match done {
                Ok(assets::Loaded { assets: a, build }) => {
                    let r = &a.rig;
                    let draws: usize = r.nodes.iter().filter_map(|n| n.model).map(|m| r.models[m].draws.len()).sum();
                    info!(
                        "sidewinder: files read ({} rig nodes, {} models, {draws} draws, {} textures; rest height {:.3} m, {} solid pieces, feet {:?}; {} key bindings)",
                        r.nodes.len(),
                        r.models.len(),
                        build.images.len(),
                        r.space.lift,
                        a.shape.hulls.len(),
                        a.shape.feet,
                        a.keys.actions.len()
                    );
                    commands.insert_resource(a);
                    commands.insert_resource(build);
                }
                Err((grey, why)) => {
                    warn!("sidewinder: {grey}: {why}");
                    reg.mark(CODE, grey);
                    msg.show("The Sidewinder's files are missing or damaged".to_string());
                    ship.want_spawn = None;
                }
            }
            return; // (the resource arrives next frame)
        }
    }
    match control.ship_request.take() {
        Some(ShipRequest::Spawn) => {
            ship.want_spawn = Some(0.0);
            if !(sb.walking() && sb.placed && sb.world.is_some()) {
                info!("sidewinder: the spawn waits for the player to be on foot (at most {SPAWN_WAIT_S} s)");
            }
            if assets.is_none() && ship.loading.is_none() {
                let needs = reg.mods.iter().find(|m| m.code == CODE).map(|m| m.needs.clone());
                match needs {
                    Some(needs) => {
                        info!("sidewinder: reading its files");
                        ship.loading = Some(AsyncComputeTaskPool::get().spawn(async move { crate::mods::load_sidewinder(CODE, &needs) }));
                    }
                    None => {
                        msg.show("The Sidewinder mod isn't installed".to_string());
                        ship.want_spawn = None;
                    }
                }
            }
        }
        // (Seated, the seat is released first and takes the ship: `seat::seat_camera`, later this frame.)
        Some(ShipRequest::Remove) if seat.seated => seat.request_remove(),
        Some(ShipRequest::Remove) => {
            if let Some(mut p) = ship.parked.take() {
                take_out(&mut sb, &mut p);
                info!("sidewinder: removed");
            }
        }
        Some(ShipRequest::Restock) => {
            if ship.parked.is_some() {
                if let Some(pl) = pilot.as_mut() {
                    pl.restock();
                }
                msg.show("Refuelled, repaired and restocked".to_string());
                info!("sidewinder: restocked");
            }
        }
        None => {}
    }
    if let (Some(waited), Some(a)) = (ship.want_spawn, assets.as_ref()) {
        if !(sb.walking() && sb.placed && sb.world.is_some()) {
            let waited = waited + time.delta_secs();
            ship.want_spawn = (waited < SPAWN_WAIT_S).then_some(waited);
            if ship.want_spawn.is_none() {
                msg.show("Spawn the Sidewinder while on foot".to_string());
                info!("sidewinder: no spawn: the player isn't on foot");
            }
            return;
        }
        ship.want_spawn = None;
        // The ship being replaced mustn't stand in the new one's way: out of the world first (`take_out` refreshes the
        // world's query tree). If there is no room it stays, and `keep_in_world` puts it back this frame.
        if let Some(old) = ship.parked.as_mut() {
            take_out(&mut sb, old);
        }
        let sea = sb.world.as_ref().and_then(|w| bodies.iter().find(|(b, t)| b.obj == w.frame.obj && t.sea.is_some()));
        match spawn_place(&sb, &a.shape, sea) {
            Ok((at, axes)) => {
                let world = sb.world.as_ref().unwrap();
                let pos = world.frame.to_body(at.as_dvec3());
                let rot = (world.frame.rotation() * DQuat::from_mat3(&axes.as_dmat3())).normalize();
                info!("sidewinder: spawned at {:.1} {:.1} {:.1} m in the sandbox's frame, {:.0} m away", at.x, at.y, at.z, (at - sb.eye).truncate().length());
                if ship.parked.is_some() {
                    ui::new_ship(&mut commands);
                }
                ship.spawns += 1;
                ship.parked = Some(Parked { spawn: ship.spawns, obj: world.frame.obj, pos, rot, solids: Vec::new(), solids_epoch: None, prop: None, set_down: false, down: false, on_feet: 0.0 });
                if let Some(pl) = pilot.as_mut() {
                    pl.fresh_ship();
                }
                // Z takes it back as it does a prop (the ship it replaced leaves the list).
                props.ship_spawned();
                sb.cues.push(crate::sandbox::audio::Cue::ui(crate::sandbox::audio::WAVE_CLICK));
            }
            Err(why) => {
                msg.show(why.to_string());
                info!("sidewinder: no spawn: {why}");
            }
        }
    }
    control.ship_parked = ship.parked.is_some();
}

/// The parked ship in the sandbox's world while it is near (ARCHITECTURE.md A11). Nobody in it: one prop, and `Parked`
/// follows the prop every frame (the only writer of it then). Seated and landed: its solid pieces (the flight writes
/// `Parked`); flying, nothing (it moves). Boarding takes the prop out where `Parked` last had it, getting out puts it back
/// there at rest, set down on its feet once the ground field reaches under them (`put_back`). What is missing is put back where `Parked` says: the solid pieces after a rebase took them out, the prop in
/// a world made again (a rebase moves it with the other props).
#[allow(clippy::too_many_arguments)]
fn keep_in_world(mut ship: ResMut<Sidewinder>, mut sb: ResMut<Sandbox>, assets: Option<Res<SidewinderAssets>>,
    seat: Res<seat::Seat>, pilot: Res<pilot::Pilot>, time: Res<Time<Real>>, mut waited: Local<u32>,
    bodies: Query<(&SystemBody, &Terrain)>) {
    let (Some(p), Some(assets)) = (ship.parked.as_mut(), assets) else { return };
    let sb = &mut *sb;
    let t = sb.tick_fraction();
    let Some(world) = sb.world.as_mut() else {
        p.solids.clear();
        p.solids_epoch = None;
        p.prop = None;
        return;
    };
    // (Near by the pose `Parked` had: after a set-down across the planet the prop stands where f32 can't hold its place, and it
    // is taken out unread.)
    let near = world.frame.obj == p.obj && world.frame.from_body(p.pos).length() < SOLID_REACH_M;
    let prop = p.prop_in(world);
    if let (Some(id), true, false) = (prop, near, seat.seated) {
        follow_prop(world, id, t, p);
    }
    let want_prop = near && !seat.seated;
    // (Seated, the next prop is the one he gets out to: set down on its feet, as a spawn sets it down.)
    if seat.seated {
        p.set_down = true;
        *waited = 0;
    }
    // (Boarded and not yet flown, it may be hanging in the air: no pieces until the flight says it stands landed.)
    let want_solids = near && seat.seated && pilot.landed && pilot.boarded.is_none();
    if p.solids_epoch != Some(world.solids_cleared) {
        p.solids.clear();
        p.solids_epoch = None;
    }
    let mut taken = false;
    match (want_solids, p.solids_epoch.is_some()) {
        (true, false) => add_solids(world, p, &assets.shape),
        (false, true) => {
            drop_solids(world, p);
            taken = true;
        }
        _ => {}
    }
    match (want_prop, prop) {
        (true, None) => {
            let pending = p.set_down;
            let sea = bodies.iter().find(|(b, t)| b.obj == world.frame.obj && t.sea.is_some());
            if put_back(world, p, &assets.shape, (pilot.mass_t() * 1000.0) as f32, sea) {
                if pending {
                    info!("sidewinder: set down on its feet, after {} frames waiting for the ground under them", *waited);
                }
                *waited = 0;
            } else {
                *waited += 1;
            }
        }
        (false, Some(_)) => {
            drop_prop(world, &mut sb.held, p);
            taken = true;
        }
        _ => {}
    }
    if taken {
        // (What leant on it falls.)
        world.wake_props();
        world.refresh();
    }
    if let (true, Some(id)) = (want_prop, p.prop_in(world)) {
        if let Some(f) = footing(world, id, &assets.shape) {
            let awake = kept_awake(&mut p.down, &mut p.on_feet, &f, assets.shape.feet.len(), sb.held == Some(id), time.delta_secs());
            world.set_keep_awake(id, awake);
        }
    }
}

/// What the ship as a prop stands on, by the physics' own contacts: whether it is upright (within the touchdown's own
/// tilt), on how many of its feet it rests (each contact counted for the foot nearest it on the plan), and whether it
/// touches the ground at all.
struct Footing {
    upright: bool,
    feet: usize,
    touching: bool,
}

fn footing(world: &SandboxWorld, id: u32, shape: &ShipShape) -> Option<Footing> {
    let prop = world.prop(id)?;
    let tilt = (prop.now.rot * Vec3::Y).z.clamp(-1.0, 1.0).acos().to_degrees();
    let contacts = world.ground_contacts(id);
    let mut resting = vec![false; shape.feet.len()];
    for c in &contacts {
        let plan = |f: &Vec3| (f.x - c.x).powi(2) + (f.z - c.z).powi(2);
        if let Some(i) = (0..shape.feet.len()).min_by(|a, b| plan(&shape.feet[*a]).total_cmp(&plan(&shape.feet[*b]))) {
            resting[i] = true;
        }
    }
    Some(Footing { upright: f64::from(tilt) <= elite_sim::landing::TOUCHDOWN_TILT_DEG, feet: resting.iter().filter(|r| **r).count(), touching: !contacts.is_empty() })
}

/// Whether the ship's prop is kept from sleeping (`SandboxWorld::set_keep_awake`): only while it is coming down onto its
/// feet, from when it leaves the ground or a gun takes it until it has rested on all three for as long as the physics
/// wants a body still before it sleeps (`RigidBodyActivation::default_time_until_sleep`: a bounce that touches all three
/// for a moment is not resting), or come to rest on its side or back. `down` is that state and `on_feet` the seconds on
/// all three so far, kept between frames (`Parked`); `dt` the seconds since the last call. Then it sleeps by the physics'
/// own rule as any prop does: a foot rocking off its contact for a moment doesn't keep it awake again (awake on uneven
/// ground it creeps downhill).
fn kept_awake(down: &mut bool, on_feet: &mut f32, f: &Footing, feet: usize, held: bool, dt: f32) -> bool {
    if held || !f.touching {
        *down = false;
        *on_feet = 0.0;
    } else if !f.upright {
        *down = true;
    } else if f.feet == feet {
        *on_feet += dt;
        *down |= *on_feet >= rapier3d::prelude::RigidBodyActivation::default_time_until_sleep();
    } else {
        *on_feet = 0.0;
    }
    !*down
}

/// The ship set down where it stands on the sandbox's ground field under its feet, its heading kept (`stand_on`): getting
/// out puts the prop down as a spawn does, not at the flight's pose (level to the radial), which would drop and tip it on a
/// slope. None where the field doesn't reach under every foot.
fn set_down_on_feet(world: &SandboxWorld, p: &Parked, shape: &ShipShape, sea: Sea<'_>) -> Option<(DVec3, DQuat)> {
    let (at, rot) = local_pose(world, p);
    let ground: Option<Vec<Vec3>> = shape.feet.iter().map(|f| {
        let q = at + rot * *f;
        world.landing_height(q.x, q.y, sea).map(|h| Vec3::new(q.x, q.y, h))
    }).collect();
    let (at, axes) = stand_on(&ground?, rot * Vec3::NEG_Z, feet_mid(shape));
    Some((world.frame.to_body(at.as_dvec3()), (world.frame.rotation() * DQuat::from_mat3(&axes.as_dmat3())).normalize()))
}

/// Something for `handle_requests` to do: a request, the files being read or a spawn waiting.
fn asked(control: Res<ModControl>, ship: Res<Sidewinder>) -> bool {
    control.ship_request.is_some() || ship.loading.is_some() || ship.want_spawn.is_some()
}

pub struct SidewinderPlugin;

impl Plugin for SidewinderPlugin {
    fn build(&self, app: &mut App) {
        // (The mouse's sensitivity is a setting: there whether the mod or the sandbox is on or not, as `settings.rs` saves it.)
        app.init_resource::<Sidewinder>().init_resource::<MouseSetting>();
        if !crate::sandbox::enabled() {
            return;
        }
        draw::build(app);
        beam::build(app);
        shadow::build(app);
        tunnel::build(app);
        app.init_resource::<seat::Seat>()
            .init_resource::<seat::BoardPrompt>()
            // E at the ship and the seat's keys: after the frame's input, before the sandbox's reader takes E as "use".
            .add_systems(
                PreUpdate,
                (seat::board, seat::take_keys).chain().run_if(resource_exists::<SidewinderAssets>).after(bevy::input::InputSystems).after(crate::viltrumite::dev_keys).before(crate::sandbox::read_input),
            )
            // The seat writes the camera with the camera's own motion, after the sandbox's frame (which leaves first person the
            // frame he boards), before the hero's and before the camera's transform is set.
            .init_resource::<pilot::Pilot>()
            .init_resource::<pilot::PilotKeys>()
            .init_resource::<panels::Panels>()
            .add_systems(
                PostUpdate,
                (pilot::follow_gone_body, hyper::tunnel, pilot::fly, seat::seat_camera)
                    .chain()
                    .run_if(resource_exists::<SidewinderAssets>)
                    .in_set(crate::universe::UniverseSet::Camera)
                    .after(crate::sandbox::sandbox_step)
                    .before(crate::viltrumite::hero::hero_move)
                    .before(crate::camera::sync_camera_transform),
            )
            // Elite's field of view in the seat's view: inside the set that makes the view's matrices, so after everything
            // that writes the projection before it (the flight's, the sandbox's first-person view), and before the capture
            // views copy it.
            .add_systems(
                PostUpdate,
                seat::seat_fov
                    .run_if(resource_exists::<SidewinderAssets>)
                    .in_set(bevy::camera::CameraUpdateSystems)
                    .before(bevy::render::camera::camera_system)
                    .before(crate::capture::follow_main),
            )
            .add_systems(Update, seat::fade_clock.run_if(resource_exists::<SidewinderAssets>))
            .add_systems(bevy_egui::EguiPrimaryContextPass, (seat::draw_prompt, hud::draw_hud).run_if(resource_exists::<SidewinderAssets>).in_set(crate::skin::UiSet::Draw))
            // The HUD draws with the head's turn the seat wrote the camera with this frame: egui's pass (which runs the HUD)
            // after `seat_camera`.
            .configure_sets(PostUpdate, bevy_egui::EguiPostUpdateSet::EndPass.after(seat::seat_camera));
        // (The spec's C20: never spawned, nothing of the mod runs. Its systems wait for a request, then for its files.)
        // (After the sandbox's requests: its undo and Clean up ask for the ship's removal, done the same frame.)
        app.add_systems(Update, handle_requests.run_if(asked).after(crate::sandbox::props::handle_requests))
            // After the sandbox's frame (its ticks; its world may have been rebased) and after the seat's (boarding and getting
            // out are settled, the flight has written `Parked`), before anything reads `Parked` (`draw.rs`'s chain is after it).
            .add_systems(PostUpdate, keep_in_world.run_if(resource_exists::<SidewinderAssets>).after(crate::sandbox::sandbox_step).after(seat::seat_camera));
        sound::plugin(app);
        // Elite's own UI movies in the cockpit (on unless `SE_SW_UI=0`; with it 0 the plugin adds only `ui::UiLive`).
        ui::plugin(app);
        // The pilot chair's pose: from this frame's facts, for the parked ship.
        app.init_resource::<chair::ChairPose>().add_systems(PostUpdate, chair::update.run_if(resource_exists::<SidewinderAssets>).after(facts::update));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::world::{LocalFrame, Met, TerrainGrid};

    /// A world of `rise_e`, `rise_n` (m a metre, east and north) and the ship's pieces.
    fn sloped(rise_e: f32, rise_n: f32) -> (SandboxWorld, TerrainGrid, std::sync::Arc<ShipShape>) {
        let read = crate::sidewinder::assets::test_read;
        let shape = assets::load(&read).unwrap_or_else(|(f, why)| panic!("{f}: {why}")).assets.shape;
        let frame = LocalFrame::at(ObjectRef::Body(0), DVec3::ONE, DVec3::new(0.0, 0.0, 6.371e6));
        let mut w = SandboxWorld::new(frame, crate::sandbox::movement::TICK);
        let (n, cell) = (161, 0.75);
        let half = (n - 1) as f32 * cell * 0.5;
        let heights = (0..n * n).map(|i| ((i % n) as f32 * cell - half) * rise_e + ((i / n) as f32 * cell - half) * rise_n).collect();
        w.set_terrain(TerrainGrid { n, cell, heights });
        let grid = w.terrain().unwrap().clone();
        (w, grid, shape)
    }

    /// Steps the world `secs` with the ship's rule for sleeping (`kept_awake`) as `keep_in_world` applies it; the pose
    /// after `early` seconds and at the end.
    fn settle(w: &mut SandboxWorld, id: u32, shape: &ShipShape, early: f32, secs: f32) -> (crate::sandbox::world::Pose, crate::sandbox::world::Pose) {
        let mut impacts = Vec::new();
        let mut first = w.prop(id).unwrap().now;
        let (mut down, mut on_feet) = (false, 0.0);
        for k in 0..(secs / crate::sandbox::movement::TICK) as usize {
            let f = footing(w, id, shape).unwrap();
            let awake = kept_awake(&mut down, &mut on_feet, &f, shape.feet.len(), false, crate::sandbox::movement::TICK);
            w.set_keep_awake(id, awake);
            w.step(&mut impacts);
            if k == (early / crate::sandbox::movement::TICK) as usize {
                first = w.prop(id).unwrap().now;
            }
        }
        (first, w.prop(id).unwrap().now)
    }

    fn feet_over(grid: &TerrainGrid, shape: &ShipShape, p: crate::sandbox::world::Pose) -> Vec<f32> {
        shape.feet.iter().map(|f| { let q = p.pos + p.rot * *f; q.z - grid.height(q.x, q.y).unwrap() }).collect()
    }

    /// The parked ship as a prop stands on its three feet where a spawn sets it down (`stand_on`), on flat ground and on
    /// slopes as steep as the spawn allows across and along it, and then holds still: the pose after 5 s and after 120 s agree
    /// to the millimetre and it sleeps (ARCHITECTURE.md A11; the review's 0.47 m foot was a prop asleep part-way through
    /// settling, its 0.2 m in 52 s a prop never let sleep).
    #[test]
    fn the_ship_stands_on_its_three_feet_and_holds_still() {
        // (Rise east, rise north, m a metre: the spawn's 1.5 m between the feet is about 1:6 along the ship, 1:7 across it.)
        for (rise_e, rise_n) in [(0.0f32, 0.0f32), (0.0, 0.16), (0.0, -0.16), (0.14, 0.0), (0.1, 0.1)] {
            let (mut w, grid, shape) = sloped(rise_e, rise_n);
            let level = model_axes(Vec3::Y, Vec3::Z);
            let ground: Vec<Vec3> = shape.feet.iter().map(|f| { let p = level * *f; Vec3::new(p.x, p.y, grid.height(p.x, p.y).unwrap()) }).collect();
            let (at, axes) = stand_on(&ground, Vec3::Y, feet_mid(&shape));
            let id = w.spawn(&PropShape::Hulls(shape.hulls.clone()), at, Quat::from_mat3(&axes), 45200.0, Surface::Metal).unwrap();
            let (early, end) = settle(&mut w, id, &shape, 5.0, 120.0);
            let feet = feet_over(&grid, &shape, end);
            assert!(feet.iter().all(|h| h.abs() < 0.02), "slope {rise_e} {rise_n}: the feet {feet:?} m over the ground");
            assert!((end.pos - early.pos).length() < 0.001, "slope {rise_e} {rise_n}: crept {} m from 5 s to 120 s", (end.pos - early.pos).length());
            assert!(w.sleeping(id), "slope {rise_e} {rise_n}: not asleep at 120 s");
        }
    }

    /// Dropped level onto a 1:8 slope across it (one rear foot and the front over the ground: as a thrown ship lands), it
    /// comes down onto all three feet, then sleeps and holds still; it is not put to sleep on two.
    #[test]
    fn a_ship_coming_down_onto_its_feet_is_not_put_to_sleep_on_two() {
        let (mut w, grid, shape) = sloped(0.125, 0.0);
        let level = model_axes(Vec3::Y, Vec3::Z);
        let top = shape.feet.iter().map(|f| { let p = level * *f; grid.height(p.x, p.y).unwrap() }).fold(f32::MIN, f32::max);
        let id = w.spawn(&PropShape::Hulls(shape.hulls.clone()), Vec3::new(0.0, 0.0, top), Quat::from_mat3(&level), 45200.0, Surface::Metal).unwrap();
        let (early, end) = settle(&mut w, id, &shape, 60.0, 120.0);
        let feet = feet_over(&grid, &shape, end);
        assert!(feet.iter().all(|h| h.abs() < 0.02), "the feet {feet:?} m over the ground");
        assert!((end.pos - early.pos).length() < 0.001 && w.sleeping(id), "crept {} m from 60 s to 120 s", (end.pos - early.pos).length());
    }

    #[test]
    fn ocean_tilted_spawn_clears_the_slope_but_respects_obstructions() {
        // The Antarctic snow course slopes down ~4 cm/m along the ship.
        // Its ten-metre wings give the enclosing AABB a buried corner.
        let (mut w, grid, shape) = sloped(-0.041, 0.014);
        let mut sb = Sandbox::default();
        sb.forward = Vec3::X;
        sb.world = Some(w);
        let (at, axes) = spawn_place(&sb, &shape, None).unwrap();
        assert!((at.x - SPAWN_NEAREST_M).abs() < 2.0);
        for f in &shape.feet {
            let p = at + axes * *f;
            assert!((p.z - grid.height(p.x, p.y).unwrap()).abs() < 0.002);
        }
        w = sb.world.take().unwrap();
        let centre = at + axes * ((shape.lo + shape.hi) * 0.5);
        let half = (axes.x_axis.abs() * (shape.hi.x - shape.lo.x)
            + axes.y_axis.abs() * (shape.hi.y - shape.lo.y)
            + axes.z_axis.abs() * (shape.hi.z - shape.lo.z)) * 0.5;
        assert!(w.box_in_ground(centre + Vec3::Z * 0.3, half));
        w.add_solid(&crate::sandbox::world::SolidShape::Box(Vec3::new(31., 3., 5.)),
            Vec3::new(35., 0., 0.), Quat::IDENTITY, Surface::Metal).unwrap();
        w.refresh();
        sb.world = Some(w);
        assert!(spawn_place(&sb, &shape, None).is_err(), "spawned inside a building");
        sb.world = Some(sloped(0.42, 0.).0);
        assert!(spawn_place(&sb, &shape, None).is_err(), "accepted a steep slope");
    }

    #[test]
    fn ocean_spawn_and_release_start_on_the_surface_not_the_seabed() {
        let (mut w, surface, shape) = sloped(0., 0.);
        let mut bed = surface.clone();
        bed.heights.fill(-180.);
        let frame = w.frame;
        let size = crate::sandbox::world::Size { radius_m: 6.371e6, shape: DVec3::ONE };
        w.replace_ground(frame, size, bed, Some(surface.clone()));
        let mut sb = Sandbox::default();
        sb.world = Some(w);
        let (at, axes) = spawn_place(&sb, &shape, None).unwrap();
        let mut w = sb.world.take().unwrap();
        let rot = (frame.rotation() * DQuat::from_mat3(&axes.as_dmat3())).normalize();
        let pos = frame.to_body(at.as_dvec3());
        let mut p = Parked { spawn: 1, obj: frame.obj, pos, rot, solids: Vec::new(), solids_epoch: None, prop: None, set_down: true, down: false, on_feet: 0. };
        assert!(shape.feet.iter().all(|f| (at + axes * *f).z.abs() < 0.005));
        assert!(put_back(&mut w, &mut p, &shape, 45200., None));
        let made = w.prop(p.prop_in(&w).unwrap()).unwrap().now;
        assert!(feet_over(&surface, &shape, made).iter().all(|h| h.abs() < 0.005));
    }

    /// Boarding and getting out landed hand the ship over as `keep_in_world` does (its prop out, its solid pieces in while
    /// seated, then the pieces out and a prop put back set down on its feet): the prop he gets out to is one the physics gun's
    /// ray meets as it met the spawned one, neither frozen nor held, and it comes to rest and sleeps (ARCHITECTURE.md A11).
    /// The places are the game's (task B2's runs): the ship's origin 13.2 m west of where he is set down, its nose south. From
    /// there a ray 2 degrees down passes under the belly between the legs to the ground: aim up at the hull to grab it.
    #[test]
    fn the_ship_he_gets_out_to_is_the_prop_a_spawn_makes() {
        let (mut w, grid, shape) = sloped(0.0, 0.0);
        let level = model_axes(Vec3::NEG_Y, Vec3::Z);
        let ground: Vec<Vec3> = shape.feet.iter().map(|f| { let p = Vec3::new(-13.22, 0.2, 0.0) + level * *f; Vec3::new(p.x, p.y, grid.height(p.x, p.y).unwrap()) }).collect();
        let (at, axes) = stand_on(&ground, Vec3::NEG_Y, feet_mid(&shape));
        let (pos, rot) = (w.frame.to_body(at.as_dvec3()), (w.frame.rotation() * DQuat::from_mat3(&axes.as_dmat3())).normalize());
        let mut p = Parked { spawn: 1, obj: w.frame.obj, pos, rot, solids: Vec::new(), solids_epoch: None, prop: None, set_down: false, down: false, on_feet: 0.0 };
        // His eyes where he is set down (Source's 64 units over his feet), looking west (yaw 180) `pitch` degrees up; the
        // physics gun's reach (`weapons::num::PHYS_REACH`).
        let eye = Vec3::new(0.0, 0.0, crate::sandbox::movement::VIEW_Z * crate::sandbox::movement::UNIT_M);
        let aim = |w: &SandboxWorld, pitch: f32| w.ray(eye, Vec3::new(-pitch.to_radians().cos(), 0.0, pitch.to_radians().sin()), 70.0, None).map(|h| h.met);
        add_prop(&mut w, &mut p, &shape, 45200.0);
        let spawned = p.prop_in(&w).expect("the spawn's prop");
        assert_eq!(aim(&w, 15.0), Some(Met::Prop(spawned)), "the spawned ship");
        // Boarded and landed: the prop out, the solid pieces in.
        let mut held = None;
        drop_prop(&mut w, &mut held, &mut p);
        add_solids(&mut w, &mut p, &shape);
        assert_eq!(aim(&w, 15.0), Some(Met::Solid(Surface::Metal)), "seated: its solid pieces");
        // Out, landed: the pieces out, the prop back on its feet.
        p.set_down = true;
        drop_solids(&mut w, &mut p);
        w.refresh();
        assert!(put_back(&mut w, &mut p, &shape, 45200.0, None) && !p.set_down, "the ground is under its feet");
        let out = p.prop_in(&w).expect("the prop he gets out to");
        assert!(out != spawned && w.prop(spawned).is_none() && w.props().count() == 1, "one prop, the new one");
        assert_eq!(aim(&w, 15.0), Some(Met::Prop(out)), "the ship he got out to");
        assert_eq!(aim(&w, -2.0), Some(Met::Ground), "2 degrees down, under the belly");
        let prop = w.prop(out).unwrap();
        assert!(!prop.frozen && !prop.held, "frozen {} held {}", prop.frozen, prop.held);
        let (early, end) = settle(&mut w, out, &shape, 5.0, 120.0);
        let feet = feet_over(&grid, &shape, end);
        assert!(feet.iter().all(|h| h.abs() < 0.02) && (end.pos - early.pos).length() < 0.001 && w.sleeping(out), "the feet {feet:?} m over the ground");
    }

    /// Out after a flight, the put-down waits for the ground (ARCHITECTURE.md A12): the ship hovering 1.5 m up, its nose
    /// 6 degrees down, 111 m east of where the ground field still lies (where he last walked), is not made a prop and its put-down
    /// stays pending, its pose untouched; once the field is round where he is set down beside it (the sandbox's rebase), it
    /// is made on its feet there, and neither drops nor slides: it rests where it was put and sleeps.
    #[test]
    fn the_put_down_after_a_flight_waits_for_the_ground_under_its_feet() {
        let (mut w, _, shape) = sloped(0.0, 0.0);
        let axes = Mat3::from_rotation_y(6f32.to_radians()) * model_axes(Vec3::X, Vec3::Z);
        let flown = Vec3::new(111.0, 0.0, 1.5);
        let (pos, rot) = (w.frame.to_body(flown.as_dvec3()), (w.frame.rotation() * DQuat::from_mat3(&axes.as_dmat3())).normalize());
        let mut p = Parked { spawn: 1, obj: w.frame.obj, pos, rot, solids: Vec::new(), solids_epoch: None, prop: None, set_down: true, down: false, on_feet: 0.0 };
        // The release frame: the field is round the old spot, the feet off it.
        assert!(!put_back(&mut w, &mut p, &shape, 45200.0, None), "made a prop with no ground under its feet");
        assert!(p.set_down && p.prop.is_none() && w.props().count() == 0 && p.pos == pos && p.rot == rot, "the put-down must wait, the pose untouched");
        // The sandbox sets him down beside it: a new field round there.
        let frame = LocalFrame::at(w.frame.obj, DVec3::ONE, w.frame.to_body(DVec3::new(108.0, -4.0, 0.0)));
        w.clear_terrain();
        w.rebase(frame);
        w.set_terrain(TerrainGrid { n: 161, cell: 0.75, heights: vec![0.0; 161 * 161] });
        let grid = w.terrain().unwrap().clone();
        assert!(put_back(&mut w, &mut p, &shape, 45200.0, None) && !p.set_down, "the ground is under its feet now");
        let id = p.prop_in(&w).expect("its prop");
        let made = w.prop(id).unwrap().now;
        let feet = feet_over(&grid, &shape, made);
        assert!(feet.iter().all(|h| h.abs() < 0.005), "made with the feet {feet:?} m over the ground");
        assert!((made.rot * Vec3::Y).z > 0.9999, "made tilted {} degrees", (made.rot * Vec3::Y).z.acos().to_degrees());
        let (early, end) = settle(&mut w, id, &shape, 5.0, 60.0);
        assert!((end.pos - made.pos).length() < 0.01 && (end.pos - early.pos).length() < 0.001 && w.sleeping(id), "moved {} m from where it was put", (end.pos - made.pos).length());
    }
}
