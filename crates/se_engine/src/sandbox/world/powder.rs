//! Snow under solid props. The height field alone is allowed to make a
//! mark. A hit between two props, or one on a roof, has no ground contact.

use super::*;
use crate::sandbox::{Mode, Sandbox, movement::TICK};
use crate::terrain::snow::{self, SnowSurface, Trail};

const MAX_PATCHES: usize = 12;

#[derive(Default)]
pub(in crate::sandbox) struct Support {
    pub(in crate::sandbox) sink: f32,
    pieces: Vec<Piece>,
    pads: Vec<(Vec3, Vec2)>,
    last: u64,
    heard: u64,
    resting: bool,
}

struct Piece {
    id: u32,
    tick: u64,
    at: DVec3,
    last_contact: DVec3,
    half: Vec2,
    last_half: Vec2,
    travel: f32,
    pressed: u64,
    trail: Trail,
}

impl Piece {
    // A solver can alternate the supporting edge from tick to tick
    // while an object tips. Do not spend the whole tile's history on
    // that one spot. A larger face can still settle there immediately.
    fn needs_pad(&self, tick: u64, half: Vec2, distance: f32) -> bool {
        // Combine a succession of changing edges over 75 ms. Fast
        // travel still leaves a continuous rut via Trail::drag.
        if tick < self.pressed + 5 && self.travel < 0.6 {
            return false;
        }
        let grew = (half - self.half).max_element() > 0.05
            && half.x * half.y > self.half.x * self.half.y * 1.3;
        let spacing = (0.55 * half.max(self.half).max_element()).clamp(0.07, 0.35);
        grew || (distance >= spacing && self.travel >= 0.75 * spacing)
    }
}

// The centre of support can jump from a corner to the middle of a
// face as a box settles. The body never slid that distance. Only join
// contacts that could have travelled with the rigid piece in one tick.
fn shifted_support(travel: f32, shift: f32, before: Vec2, after: Vec2) -> bool {
    shift > 1.5 * travel + 0.028 || (after - before).abs().max_element() > 0.05
}

/// Bounds of the actual contacts of a convex piece, in a horizontal
/// frame that turns with the model. Keep separate chair legs separate.
#[derive(Clone, Copy, Default)]
struct Patch {
    id: u32,
    lo: Vec2,
    hi: Vec2,
    z: f32,
    gear: bool,
    normal: Vec3,
    round: bool,
    ball_radius: f32,
}

impl Patch {
    fn contacts(prop: &Prop, rigid: &ContactPair, colliders: &ColliderSet, terrain: ColliderHandle, out: &mut [Patch; MAX_PATCHES]) -> (usize, Vec3) {
        let PairContacts::Rigid(pair) = &rigid.contacts else { return (0, Vec3::ZERO) };
        let first = rigid.collider1 == terrain;
        let rot = prop.now.rot;
        let gear = !prop.snow.pads.is_empty() && (rot * Vec3::Y).z > 0.75;
        let axis = if gear { rot * Vec3::NEG_Z } else if (rot * Vec3::X).z.abs() < 0.72 { rot * Vec3::X } else { rot * Vec3::Y };
        let along = axis.with_z(0.0).normalize_or(Vec3::X);
        let across = Vec3::Z.cross(along);
        let mut count = 0;
        for m in &pair.manifolds {
            if m.data.normal.z.abs() < 0.42 {
                continue;
            }
            // Rapier merges parallel contacts for the solver and clears
            // the source solver_contacts. The original points keep each
            // piece's identity. Apply BOTH subshape and collider poses.
            let to_world = |h: ColliderHandle, sub: Option<&Pose3>| {
                let parent = *colliders[h].position();
                sub.map_or(parent, |s| parent * *s)
            };
            let a_pose = to_world(rigid.collider1, m.subshape_pos1());
            let b_pose = to_world(rigid.collider2, m.subshape_pos2());
            for contact in &m.points {
                let (a, b) = (a_pose * contact.local_p1, b_pose * contact.local_p2);
                let p = if first { a } else { b };
                // A bounce can already have separated the two colliders by
                // the end of this tick. Keep the actual impact impulse.
                if contact.data.impulse <= 0.0 && contact.dist > 0.003 && (b - a).dot(m.data.normal) > 0.005 {
                    continue;
                }
                let local = p - prop.now.pos;
                let xy = Vec2::new(local.dot(across), local.dot(along));
                // The parked ship is a single rigid body. Only mark a
                // foot whose own pad has made contact with the terrain.
                let pad = gear.then(|| {
                    let q = rot.inverse() * local;
                    prop.snow.pads.iter().enumerate().find(|(_, (foot, half))| {
                        let d = q - *foot;
                        d.y.abs() < 0.16 && d.x.abs() < half.x + 0.10 && d.z.abs() < half.y + 0.10
                    })
                }).flatten();
                let id = pad.map_or(if first { m.subshape2 } else { m.subshape1 }, |(i, _)| u32::MAX - i as u32);
                if let Some(patch) = out[..count].iter_mut().find(|c| c.id == id) {
                    if !patch.gear {
                        patch.lo = patch.lo.min(xy);
                        patch.hi = patch.hi.max(xy);
                    }
                } else if count < out.len() {
                    let (lo, hi) = if let Some((_, (foot, half))) = pad {
                        let q = rot * *foot;
                        let centre = Vec2::new(q.dot(across), q.dot(along));
                        (centre - *half, centre + *half)
                    } else {
                        (xy, xy)
                    };
                    let normal = if first { m.data.normal } else { -m.data.normal };
                    out[count] = Patch { id, lo, hi, z: p.z, gear: pad.is_some(), normal, ..Patch::default() };
                    count += 1;
                }
            }
        }
        let collider = &colliders[if first { rigid.collider2 } else { rigid.collider1 }];
        if let Some(parts) = collider.shape().as_compound() {
            for patch in &mut out[..count] {
                if let Some((pose, shape)) = parts.shapes().get(patch.id as usize) {
                    patch.footprint(prop, pose, &**shape, across, along);
                }
            }
        }
        (count, along)
    }

    // A resting hull can report a single corner, even on flat ground.
    // Use its actual supporting face within the top layer of powder.
    // Taking the entire object's radius would make chair feet enormous.
    fn footprint(&mut self, prop: &Prop, pose: &Pose3, shape: &dyn Shape, across: Vec3, along: Vec3) {
        if let Some(ball) = shape.as_ball() {
            self.round = true;
            self.ball_radius = ball.radius;
            return;
        }
        let corners;
        let vertices = if let Some(hull) = shape.as_convex_polyhedron() {
            hull.points()
        } else if let Some(cube) = shape.as_cuboid() {
            corners = std::array::from_fn::<_, 8, _>(|i| {
                let sign = |bit: usize| if i & bit == 0 { -1.0 } else { 1.0 };
                cube.half_extents * Vec3::new(sign(1), sign(2), sign(4))
            });
            &corners
        } else {
            return;
        };
        let normal = prop.now.rot.inverse() * self.normal;
        let project = |&v: &Vec3| (*pose * v).dot(normal);
        let Some((lowest, bottom)) = vertices.iter().map(|v| (v, project(v))).min_by(|a, b| a.1.total_cmp(&b.1)) else { return };
        let mut count = 0;
        let mut lo = Vec2::splat(f32::MAX);
        let mut hi = Vec2::splat(f32::MIN);
        let mut diag = f32::MIN;
        for v in vertices {
            // Include the part of a slanted face within the powder. This
            // lets a crate roll onto an edge without its footprint popping
            // between a whole face and a single solver point.
            let rise = project(v) - bottom;
            let support = if rise > 0.026 {
                lowest.lerp(*v, 0.026 / rise)
            } else {
                count += 1;
                *v
            };
            let q = prop.now.rot * (*pose * support);
            let xy = Vec2::new(q.dot(across), q.dot(along));
            lo = lo.min(xy);
            hi = hi.max(xy);
            diag = diag.max(xy.x + xy.y);
        }
        self.lo = lo;
        self.hi = hi;
        // A cylinder has no corner at the meeting of its two extrema.
        // An upright drum can also have a coarse collision proxy.
        let span = hi - lo;
        let barrel = matches!(prop.surface, Surface::MetalBarrel | Surface::PlasticBarrel)
            && (prop.now.rot * Vec3::Z).z.abs() > 0.90;
        self.round = barrel || (count >= 6 && hi.x + hi.y - diag > span.min_element() * 0.09);
    }
}

/// Compacting powder takes energy from a rolling or sliding object. Leave
/// the normal load, gravity and the solver's sleeping decision alone.
fn resistance(body: &mut RigidBody, amount: f32, gravity: f32, new: bool) {
    let v = body.linvel();
    let speed = v.truncate().length();
    let drag = amount * gravity * TICK * 0.19;
    let keep = 1.0 - (drag / speed.max(0.05)).min(1.0);
    let bounce = if new && v.z > 0.0 { 1.0 - 0.65 * amount } else { 1.0 };
    body.set_linvel(Vec3::new(v.x * keep, v.y * keep, v.z * bounce), false);
    body.set_angvel(body.angvel() * (keep.max(0.88) * (1.0 - amount * TICK * 0.6)), false);
}

impl SandboxWorld {
    pub(crate) fn landing_pads(&mut self, id: u32, feet: &[Vec3], sizes: &[Vec2]) {
        if let Some(p) = self.props.get_mut(&id) {
            p.snow.pads = feet.iter().copied().zip(sizes.iter().copied()).collect();
        }
    }

    pub(in crate::sandbox) fn snow_step(&mut self, surface: SnowSurface, sb: &mut Sandbox, impacts: &mut [Impact]) {
        let Some((terrain, _)) = &self.terrain else { return };
        let tick = sb.ticks;
        let mut patches = [Patch::default(); MAX_PATCHES];
        for prop in self.props.values_mut() {
            let Some(body) = self.world.bodies.get(prop.handle) else { continue };
            if body.is_sleeping() || prop.frozen || prop.out_of_range {
                prop.snow.resting = !prop.snow.pieces.is_empty();
                continue;
            }
            let pair = body.colliders().first().and_then(|h| self.world.narrow_phase.contact_pair(*h, *terrain));
            let (n, along) = pair.map_or((0, Vec3::X), |pair| Patch::contacts(prop, pair, &self.world.colliders, *terrain, &mut patches));
            let snow = &mut prop.snow;
            // The solver can leave a prop asleep for minutes. Waking
            // it to pick it up is not another landing. Keep the last
            // pad, but do not connect motion across a freeze or rebase.
            if std::mem::take(&mut snow.resting) {
                snow.last = tick.saturating_sub(1);
                for piece in &mut snow.pieces {
                    piece.tick = snow.last;
                    piece.trail.end();
                }
            }
            if n == 0 {
                snow.sink = 0.0;
                if tick > snow.last + 3 {
                    snow.pieces.clear();
                }
                continue;
            }
            let new = snow.pieces.is_empty() || tick > snow.last + 3;
            let hit = impacts.iter_mut().find(|i| i.id == prop.id);
            let speed = body.linvel().truncate().length();
            let spin = body.angvel().length() * prop.radius;
            let travel = (prop.now.pos - prop.prev.pos).length() + spin * TICK;
            let strike = hit.as_ref().map_or(0.0, |i| i.speed);
            let load = (prop.mass * self.gravity / (n as f32 * 100.0)).max(0.01).powf(0.20);
            let force = (load * 0.66 + strike * 0.072).clamp(0.30, 1.62);
            let mut amount = 0.0_f32;
            let mut sound_at = prop.now.pos;
            let mut changed = false;
            let across = Vec3::Z.cross(along);
            // A parked ship rocks across its pads as it settles. Remember
            // the last stamp on each foot while the others are supporting
            // it, but always break its trail when the foot is lifted.
            let pads = snow.pads.len() as u32;
            snow.pieces.retain(|s| u32::MAX - s.id < pads || tick <= s.tick + 4);
            for patch in &patches[..n] {
                let xy = patch.lo.midpoint(patch.hi);
                let point = (prop.now.pos + across * xy.x + along * xy.y).with_z(patch.z);
                let here = self.frame.to_body(point.as_dvec3());
                let Some(spot) = surface.at(here) else { continue };
                amount = amount.max(spot.amount);
                let half = (patch.hi - patch.lo) * 0.5;
                // A curved prop can have a single point in the solver. Its
                // contact grows as it sinks into the top few cm of snow.
                let point_contact = half.max_element() < 0.005;
                let round = patch.round || point_contact;
                let half = if patch.ball_radius > 0.0 {
                    Vec2::splat((2.0 * patch.ball_radius * 0.027 * force).sqrt().clamp(0.026, 0.185))
                } else {
                    half.max(Vec2::splat(0.025))
                };
                let previous = snow.pieces.iter_mut().find(|p| p.id == patch.id);
                let fresh = previous.is_none();
                let piece = if let Some(p) = previous {
                    p
                } else {
                    if snow.pieces.len() == MAX_PATCHES {
                        continue;
                    }
                    snow.pieces.push(Piece {
                        id: patch.id, tick, at: spot.dir, last_contact: spot.dir, half, last_half: half,
                        travel: 0.0, pressed: tick, trail: Trail::default(),
                    });
                    snow.pieces.last_mut().unwrap()
                };
                let scale = surface.shape * surface.terrain.radius;
                let movement = (spot.dir - piece.at) * scale;
                let distance = movement.length() as f32;
                let shift = ((spot.dir - piece.last_contact) * scale).length() as f32;
                piece.travel += travel;
                let stamp = fresh || piece.needs_pad(tick, half, distance);
                let interrupted = fresh || tick > piece.tick + 1 || distance > 2.5
                    || shifted_support(travel, shift, piece.last_half, half);
                if interrupted {
                    piece.trail.end();
                }
                piece.tick = tick;
                piece.last_contact = spot.dir;
                piece.last_half = half;
                let moving = speed > 0.11 || spin > 0.12;
                let mut drew = false;
                if moving || interrupted {
                    // Project the support across the direction of travel.
                    let dir = self.frame.axes.transpose() * movement.normalize_or_zero();
                    let width = if round || distance < 0.001 {
                        half.min_element()
                    } else {
                        (half.x * dir.dot(along.as_dvec3()).abs() as f32 + half.y * dir.dot(across.as_dvec3()).abs() as f32).max(0.02)
                    };
                    drew = piece.trail.drag(&mut sb.tracks, surface, spot, width, force * 0.91);
                }
                if stamp {
                    piece.at = spot.dir;
                    piece.half = half;
                    piece.travel = 0.0;
                    piece.pressed = tick;
                    if !round || !drew {
                        let bevel = if round { half.min_element() } else { 0.15 * half.min_element() };
                        surface.pad(&mut sb.tracks, spot, self.frame.axes * along.as_dvec3(), half, bevel, force);
                    }
                }
                if stamp || drew {
                    if (fresh && strike > 0.9) || (drew && speed > 1.5 && tick % 7 == 0) {
                        let energy = if fresh { (0.5 + strike * 0.16).min(2.4) } else { 0.40 };
                        sb.spray.kick(surface, here, half.max_element(), spot.amount * energy, self.gravity);
                    }
                    if snow::trace() {
                        let kind = if patch.gear { "gear" } else if drew { "drag" } else { "prop" };
                        bevy::log::info!("snow: {kind} {} part {} at {point:.3} half {half:.3} force {force:.2}", prop.id, patch.id);
                    }
                    changed = true;
                    sound_at = point;
                }
            }
            snow.sink = 0.035 * amount * force;
            if amount == 0.0 {
                snow.pieces.clear();
                continue;
            }
            snow.last = tick;
            if let Some(hit) = hit {
                hit.snow = amount;
            }
            if !prop.held && snow.pads.is_empty() {
                resistance(&mut self.world.bodies[prop.handle], amount, self.gravity, new);
            }
            if sb.mode == Mode::Walk && (new || changed && (speed > 0.3 || strike > 1.3)) && (snow.heard == 0 || tick >= snow.heard + 15) {
                let gain = (0.12 + 0.09 * load + 0.075 * strike + 0.02 * speed).min(0.85);
                let pitch = (1.04 - 0.15 * load).clamp(0.60, 1.05);
                sb.crunch(tick % 2 == 0, amount, gain, pitch, Some(sound_at));
                snow.heard = tick;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terrain::snow::test_patch;

    fn setup(centre: DVec3) -> (SandboxWorld, Sandbox) {
        let frame = LocalFrame::at(ObjectRef::Body(3), DVec3::ONE, centre);
        let mut w = SandboxWorld::new(frame, TICK);
        w.set_terrain(TerrainGrid { n: 65, cell: 1.0, heights: vec![0.0; 65 * 65] });
        w.park_player();
        let mut sb = Sandbox::default();
        sb.mode = Mode::Walk;
        (w, sb)
    }

    fn advance(w: &mut SandboxWorld, sb: &mut Sandbox, t: &crate::terrain::Terrain, steps: usize) -> Vec<Impact> {
        let surface = SnowSurface { body: w.frame.obj, shape: DVec3::ONE, terrain: t };
        let mut impacts = vec![];
        for _ in 0..steps {
            sb.ticks += 1;
            let start = impacts.len();
            w.step(&mut impacts);
            w.snow_step(surface, sb, &mut impacts[start..]);
        }
        impacts
    }

    fn crate_above(w: &mut SandboxWorld) -> u32 {
        let shape = PropShape::Box { centre: Vec3::ZERO, half: Vec3::splat(0.4) };
        w.spawn(&shape, Vec3::Z * 2.5, Quat::IDENTITY, 30.0, Surface::WoodCrate).unwrap()
    }

    #[test]
    fn snow_drag_requires_motion_and_does_not_join_opposite_corners_of_a_tipping_crate() {
        let corner = Vec2::splat(0.025);
        let base = Vec2::splat(0.38);
        assert!(shifted_support(0.005, 0.54, corner, base));
        assert!(shifted_support(0.004, 0.72, corner, corner));
        assert!(!shifted_support(0.092, 0.092, base, base));
        assert!(!shifted_support(0.05, 0.05, Vec2::splat(0.1), Vec2::splat(0.098)));
    }

    #[test]
    fn snow_on_a_tilting_crate_supports_part_of_the_face_without_repeating_a_stamp() {
        let (_, centre) = test_patch(1.0);
        let (mut w, _) = setup(centre);
        let id = crate_above(&mut w);
        let prop = w.props.get_mut(&id).unwrap();
        let shape = Cuboid::new(Vec3::splat(0.4));
        let mut patch = Patch { normal: Vec3::Z, ..Patch::default() };
        prop.now.rot = Quat::from_rotation_y(0.1);
        patch.footprint(prop, &Pose3::identity(), &shape, Vec3::Y, Vec3::X);
        let edge = (patch.hi - patch.lo) * 0.5;
        assert!((edge.x - 0.4).abs() < 0.002 && (0.12..0.15).contains(&edge.y), "{edge:?}");
        let mut piece = Piece {
            id: 0, tick: 1, at: centre, last_contact: centre, half: edge, last_half: edge,
            travel: 0.005, pressed: 1, trail: Trail::default(),
        };
        assert!(!piece.needs_pad(6, edge, 0.48));
        assert!(!piece.needs_pad(2, Vec2::splat(0.4), 0.0));
        assert!(piece.needs_pad(6, Vec2::splat(0.4), 0.0));
        piece.travel = 0.5;
        assert!(piece.needs_pad(6, edge, 0.48));
    }

    #[test]
    fn snow_is_pressed_and_heard_on_impact_but_never_in_the_air_or_again_at_rest() {
        let (t, centre) = test_patch(1.0);
        let (mut w, mut sb) = setup(centre);
        let id = crate_above(&mut w);
        w.set_frozen(id, true);
        advance(&mut w, &mut sb, &t, 80);
        w.set_frozen(id, false);
        w.set_held(id, true);
        advance(&mut w, &mut sb, &t, 80);
        w.set_held(id, false);
        advance(&mut w, &mut sb, &t, 22);
        assert!(sb.tracks.is_empty() && sb.cues.is_empty());
        let hits = advance(&mut w, &mut sb, &t, 140);
        assert!(hits.iter().any(|i| i.id == id && i.snow > 0.95),
            "hits {hits:?}, marks {}, cues {}, pose {:?}", sb.tracks.len(), sb.cues.len(), w.prop(id).unwrap().now.pos);
        assert!(sb.cues.iter().any(|c| c.at.is_some_and(|p| p.z.abs() < 0.05)));
        assert!(sb.spray.active());
        let snow = &w.prop(id).unwrap().snow;
        assert!(snow.sink > 0.0 && snow.sink < 0.06);
        assert_eq!(snow.pieces.len(), 1);
        assert!(snow.pieces[0].half.abs_diff_eq(Vec2::splat(0.4), 0.01));
        let settled = (sb.tracks.len(), sb.cues.len());
        assert!((1..=3).contains(&settled.0));
        advance(&mut w, &mut sb, &t, 200);
        w.wake_props();
        advance(&mut w, &mut sb, &t, 8);
        assert_eq!((sb.tracks.len(), sb.cues.len()), settled);
    }

    #[test]
    fn no_snow_response_on_dry_ground_or_on_a_platform_above_powder() {
        for roof in [true, false] {
            let (t, centre) = test_patch(if roof { 1.0 } else { 0.0 });
            let (mut w, mut sb) = setup(centre);
            if roof {
                w.add_solid(&SolidShape::Box(Vec3::new(4.0, 4.0, 0.1)), Vec3::Z, Quat::IDENTITY, Surface::Concrete).unwrap();
            }
            let id = crate_above(&mut w);
            let hits = advance(&mut w, &mut sb, &t, 190);
            assert!(!hits.is_empty() && hits.iter().all(|hit| hit.snow == 0.0));
            assert!(sb.tracks.is_empty() && sb.cues.is_empty() && !sb.spray.active());
            assert_eq!(w.prop(id).unwrap().snow.sink, 0.0);
        }
    }

    #[test]
    fn rolling_prop_slows_and_leaves_a_snow_track() {
        let run = |amount| {
            let (t, centre) = test_patch(amount);
            let (mut w, mut sb) = setup(centre);
            let ball = PropShape::Ball { centre: Vec3::ZERO, radius: 0.25 };
            let id = w.spawn(&ball, Vec3::Z * 0.25, Quat::IDENTITY, 3.0, Surface::Rubber).unwrap();
            w.set_velocity(id, Vec3::X * 4.0, Some(Vec3::Y * 16.0));
            advance(&mut w, &mut sb, &t, 90);
            if amount > 0.0 {
                let half = w.prop(id).unwrap().snow.pieces[0].half;
                assert!(half.x > 0.055 && half.x < 0.18 && half.x == half.y, "{half:?}");
            }
            (w.prop(id).unwrap().now.pos.x, sb.tracks.len())
        };
        let (snow, marks) = run(1.0);
        let (dry, clean) = run(0.0);
        assert!(snow > 1.0 && dry > snow + 0.5, "{snow} vs {dry}");
        assert!(marks >= 2 && clean == 0, "{marks} vs {clean}");
    }

    #[test]
    fn a_chair_compresses_the_snow_under_each_leg_and_not_under_its_seat() {
        let (t, centre) = test_patch(1.0);
        let (mut w, mut sb) = setup(centre);
        let legs = (0..4).map(|leg| {
            let sign = |v: i32, bit: i32| if v & bit == 0 { -1.0 } else { 1.0 };
            let offset = Vec3::new(0.22 * sign(leg, 1), 0.21 * sign(leg, 2), 0.0);
            (0..8).map(|i| offset + Vec3::new(0.02 * sign(i, 1), 0.03 * sign(i, 2), 0.29 * sign(i, 4))).collect()
        }).collect();
        let id = w.spawn(&PropShape::Hulls(legs), Vec3::Z * 0.30, Quat::from_rotation_z(0.7), 10.0, Surface::Wood).unwrap();
        advance(&mut w, &mut sb, &t, 160);
        let pieces = &w.prop(id).unwrap().snow.pieces;
        assert_eq!(pieces.len(), 4);
        assert!(pieces.iter().all(|p| p.half.max_element() <= 0.04));
        assert_eq!(sb.tracks.len(), 4);
    }
}
