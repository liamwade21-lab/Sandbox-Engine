//! One collision (architecture-throw.md B3): a target and everything thrown at it, in one `UsWorld`. Starting it, adding
//! a thrown body, one frame of it (its clock, the bookkeeping, what ends it), and what it knows about its bodies after a
//! frame: which world body stands for the catalog body, which is its main body, what was thrown, what is a fragment.
//!
//! A star thrown at is a full body of its own world (`TargetSpec::make`); its override carries its light each frame. When
//! it dies (a supernova, or a collapse: the core turns the same body into a white dwarf, neutron star or black hole) its
//! override goes `gone` and what is left carries on as the collision's main body, drawn as a thrown body of its kind.
//!
//! The gas puffs of US's stellar-wind loss (fragments whose budget is `VolatileFragmentation`: a planet US's table of
//! known bodies does not hold has no magnetic field and sheds them for ever) are drawn, but they are no reason to go on:
//! they touch nothing, count for nothing in the phase and do not keep an untouched collision alive (B8, "Found by
//! P7a-game's review").

use bevy::math::{DQuat, DVec3};
use bevy::prelude::*;
use se_core::catalog::ObjectRef;
use se_core::usim::body::BudgetContext;
use se_core::usim::world::BodyEdit;
use se_core::usim::{Body, BodyId, BodyKind, FrameInput, FrameOutput, KillReason, ReportEvent, Settings, StarKind, SubstepBudget, Tags, UsWorld};

use super::make::{Make, Streams};
use super::{End, GameFrame, Kind, Phase, QuirkSet, Stats, TargetSpec, suns};
use crate::throw::clock::{self, Approach, WorldClock};
use crate::throw::frames::{self, Shown};
use crate::throw::{BodyOverride, RecordId, StarLight, tune};

/// The source of [`Collision::serial`]s.
static NEXT_SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// One collision: a target and everything thrown at it, in one world.
pub struct Collision {
    /// Its own number for the run, never given to another (a world's `BodyId`s mean something only in its own world: a
    /// new collision at the same target numbers its bodies afresh).
    pub serial: u64,
    pub target: ObjectRef,
    pub name: String,
    pub(super) world: UsWorld,
    /// The world body that stands for the catalog body; `None` once it is gone (swallowed, or a star that died).
    pub(super) target_body: Option<BodyId>,
    /// What the target was made as: a star or a black hole of the catalog, `None` for a planet. A star whose body is no
    /// longer a star has died.
    pub(super) target_kind: Option<StarKind>,
    /// The collision's main body: the target, or what swallowed it, or what a dead star left.
    pub(super) main: BodyId,
    /// Who swallowed the main body (it leaves the world at the start of the next frame), and where it was from the main
    /// body then (world m): the hand-over.
    pub(super) heir: Option<(BodyId, Option<DVec3>)>,
    /// The main body's world place after the last frame.
    pub(super) last_main_m: DVec3,
    /// Where the main body is drawn from the anchor (m): 0 while the target lives; after a takeover, where the new main
    /// body was drawn, so nothing jumps.
    pub(super) offset_m: DVec3,
    pub(super) thrown: Vec<(BodyId, Make)>,
    /// How many bodies were ever thrown at it.
    pub(super) thrown_total: u32,
    /// The bodies of the collision's first frame (the trace's `initial` column).
    pub(super) initial: Vec<BodyId>,
    /// Whether anything ever touched the target (the stellar wind's puffs aside).
    pub(super) touched: bool,
    /// The last throw, in words (for the safety net's line).
    pub(super) last_throw: String,
    pub clock: WorldClock,
    pub quirks: QuirkSet,
    pub stats: Stats,
    pub(super) record: RecordId,
    /// The target's catalog radius, which its world body was made with: also the far rule's yardstick after a takeover
    /// ([`Self::far_radius_m`]).
    pub(super) catalog_radius_m: f64,
    pub(super) shape: DVec3,
    /// The target's last turn, kept for its override once it is gone.
    pub(super) last_turn: DQuat,
    /// The frame the arrival guard began holding the clock back, while it does (`clock.rs`).
    pub(super) guard_since: Option<u64>,
    /// The lines its frames want logged, written by the bridge after the worlds have stepped (side by side, on the
    /// compute pool), in order ([`Self::take_log`]).
    log: Vec<String>,
    /// The log's contacts: the pairs of real bodies (the target, the main body, what was thrown; never a fragment) whose
    /// contact was named, each pair once; the other contacts since the last count line, and the real seconds since it
    /// (`tune::LOG_COUNT_S`).
    contacts_named: Vec<(BodyId, BodyId)>,
    contacts_counted: u64,
    contacts_since_s: f64,
    /// Which world bodies stand for which stars of the system, the suns that only shine (`suns.rs`); `None` until they
    /// are added, before the world's first frame.
    pub(super) suns: Option<Vec<suns::Lit>>,
    /// The randomness the target was made with, continued for every body made in the collision, as US's session streams
    /// are (`make.rs`): a thrown rock's height maps, a thrown star's age.
    pub(super) streams: Streams,
}

impl Collision {
    /// A new world holding `spec`'s target at the origin, at rest, turned and spinning as the catalog has it; its
    /// first frame runs at `speed`.
    pub(super) fn start(spec: &TargetSpec, quirks: QuirkSet, speed: f64) -> Result<Collision, String> {
        let mut streams = Streams::new(&spec.name);
        let body = spec.make(&mut streams.creation)?;
        let target_kind = StarKind::of(&body);
        let mut world = UsWorld::new(Settings::default(), quirks.quirks(), speed);
        world.watch_finite(true);
        let id = world.add_body(body).map_err(|e| format!("{} cannot be simulated: {e}", spec.name))?;
        Ok(Collision {
            serial: NEXT_SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            target: spec.obj,
            name: spec.name.clone(),
            world,
            target_body: Some(id),
            target_kind,
            main: id,
            heir: None,
            last_main_m: DVec3::ZERO,
            offset_m: DVec3::ZERO,
            thrown: Vec::new(),
            thrown_total: 0,
            initial: vec![id],
            touched: false,
            last_throw: String::new(),
            clock: WorldClock::new(spec.jd, speed),
            quirks,
            stats: Stats::default(),
            record: spec.record.clone(),
            catalog_radius_m: spec.radius_m,
            shape: spec.shape,
            last_turn: spec.orient,
            guard_since: None,
            log: Vec::new(),
            contacts_named: Vec::new(),
            contacts_counted: 0,
            contacts_since_s: 0.0,
            suns: None,
            streams,
        })
    }

    pub fn world(&mut self) -> &mut UsWorld {
        &mut self.world
    }

    /// The safety net's ending for a fault found outside the world's own step (a surface job that could not run, B5):
    /// the same line and the same restoring as a body turned non-finite.
    pub fn broken(&self, why: &str) -> End {
        End::Broken(format!(
            "throw: {}'s collision ends: {why} in its frame {} (its last throw: {}); {} is back on its catalog orbit",
            self.name, self.stats.frames, self.last_throw, self.name
        ))
    }

    /// The lines its frames left to log since the last call (the bridge writes them once every world has stepped).
    pub fn take_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.log)
    }

    /// The game's date jumped to `jd` (`clock::is_date_jump`): a jump is not owed, so the world does not simulate it and
    /// drops what it was behind (`WorldClock::rebase`), and the target's turn is re-anchored to stay in step with the
    /// catalog (`catalog_turn` at a date): turned by what the catalog turns from the date the world had reached to `jd`.
    pub(in crate::throw) fn date_jumped(&mut self, jd: f64, catalog_turn: impl Fn(f64) -> DQuat) {
        let lag = self.clock.lag_s();
        let reached = self.clock.rebase(jd);
        let turned = self.target_body.and_then(|t| {
            let now = frames::to_se_turn(self.world.body(t)?.rotation.value);
            let next = catalog_turn(jd) * catalog_turn(reached).inverse() * now;
            self.world.edit(t, BodyEdit::Rotation(frames::to_world_turn(next))).ok()
        });
        let turn = if turned.is_some() { format!("; {} turned to the catalog's for the new date", self.name) } else { String::new() };
        info!(
            "throw: the date jumped {:.3} days: {}'s collision does not simulate the jump ({lag:.1} s it was behind dropped){turn}",
            jd - reached,
            self.name
        );
    }

    /// The collision's main body (the target, or what swallowed it, or what a dead star left), if it is still there.
    pub fn main_body(&mut self) -> Option<&Body> {
        let main = self.main;
        self.world().body(main)
    }

    pub fn target_alive(&self) -> bool {
        self.target_body.is_some()
    }

    /// Where the main body is drawn from the anchor (m): 0 while the target lives.
    pub fn offset_m(&self) -> DVec3 {
        self.offset_m
    }

    /// Where the collision is shown this frame, its target's catalog place being `anchor`.
    pub fn shown(&mut self, anchor: se_core::upos::UPos) -> Shown {
        let last = self.last_main_m;
        let main_m = self.main_body().map_or(last, |b| b.position.value);
        Shown { centre: anchor.offset_m(self.offset_m), main_m }
    }

    /// How many bodies were ever thrown at it.
    pub fn thrown_total(&self) -> u32 {
        self.thrown_total
    }

    /// What it is doing, for the panel: nothing has touched the target yet; something has and bodies besides the main
    /// one are left (thrown bodies merging, fragments; the stellar wind's puffs are none); or only the main body is left.
    pub fn phase(&mut self) -> Phase {
        if !self.touched {
            return Phase::OnItsWay;
        }
        let main = self.main;
        if self.world().bodies().any(|(id, b)| id != main && !b.is_light_only_sun() && !is_puff(b)) { Phase::Merging } else { Phase::Settled }
    }

    /// Whether `id` was in the collision's first frame (the trace's `initial` column).
    pub fn is_initial(&self, id: BodyId) -> bool {
        self.initial.contains(&id)
    }

    /// What `id` is, in words: the target's name, a sun's star's name, the thrown body's kind, or `fragment` (the trace's
    /// `name` column).
    pub fn label(&self, id: BodyId) -> String {
        if self.target_body == Some(id) {
            return self.name.clone();
        }
        if let Some(star) = self.sun_name(id) {
            return star.to_string();
        }
        self.thrown.iter().find(|t| t.0 == id).map_or_else(|| "fragment".to_string(), |t| t.1.name().to_string())
    }

    /// Adds `body` (made by `make` from `streams`, which the collision now continues) at a world place and velocity
    /// (US's add path: it joins at the next frame). The streams move on only once the body is in, so a refused throw
    /// changes nothing.
    pub(super) fn add(&mut self, mut body: Body, streams: Streams, make: Make, place: DVec3, velocity: DVec3) -> Result<BodyId, String> {
        body.position.value = place;
        body.velocity.value = velocity;
        let first_frame = self.stats.frames == 0;
        let id = self.world().add_body(body).map_err(|e| format!("the thrown body was refused: {e}"))?;
        self.streams = streams;
        self.thrown.push((id, make));
        self.thrown_total += 1;
        if first_frame {
            self.initial.push(id);
        }
        Ok(id)
    }

    /// Every body of the world but the target's and the suns, with what it is (bodies still waiting to join are left out):
    /// what was thrown, and the main body once it is not the target (what swallowed it, the heaviest piece left after it
    /// was destroyed, what a dead star thrown at left) are thrown bodies.
    pub fn others(&mut self) -> impl Iterator<Item = (BodyId, &Body, Kind)> {
        let Collision { world, thrown, target_body, main, .. } = self;
        let (thrown, target_body, main) = (&*thrown, *target_body, *main);
        let world = &*world;
        world.bodies().filter(move |(id, b)| Some(*id) != target_body && !b.is_pending() && !b.is_light_only_sun()).map(move |(id, b)| {
            // (The main body here is what took over from the target: whatever its kind, a body the player can aim at.)
            let kind = if thrown.iter().any(|t| t.0 == id) || id == main {
                Kind::Thrown
            } else if b.density.value <= tune::GAS_DENSITY {
                Kind::GasFragment
            } else {
                Kind::SolidFragment
            };
            (id, b, kind)
        })
    }

    /// How many of each kind [`Self::others`] has: thrown, solid fragments, gas fragments.
    pub fn counts(&mut self) -> [usize; 3] {
        let mut n = [0; 3];
        for (_, _, k) in self.others() {
            n[k as usize] += 1;
        }
        n
    }

    /// Whether a world body besides the main one counts as a body of the collision (no throw may start in or behind
    /// it): what was thrown, and any solid body at least [`tune::BIG_FRAGMENT_RADIUS_M`] big. Gas puffs never count
    /// (they swell to tens of thousands of km). Bodies still waiting to join count; bodies already being taken out do
    /// not, nor do the suns.
    fn counts_as_body(&self, id: BodyId, b: &Body) -> bool {
        let big_solid = b.radius.value >= tune::BIG_FRAGMENT_RADIUS_M && b.density.value > tune::GAS_DENSITY;
        id != self.main && b.destroy_entity.is_none() && !b.is_light_only_sun() && (big_solid || self.thrown.iter().any(|t| t.0 == id))
    }

    /// The collision's bodies besides the main one ([`Self::counts_as_body`]): their places relative to the main body (m;
    /// as drawn, the collision being shown in its frame) and their radii.
    pub fn others_round(&self) -> Vec<(DVec3, f64)> {
        let Some(pm) = self.world.body(self.main).map(|m| m.position.value) else { return Vec::new() };
        self.world.bodies().filter(|(id, b)| self.counts_as_body(*id, b)).map(|(_, b)| (b.position.value - pm, b.radius.value)).collect()
    }

    /// The arrival guard's limit for the coming frame (`clock::arrival_limit_s`), from every body the player threw that
    /// is closing on the main body (never a fragment, a gas puff or what is left of a former target: fragments falling
    /// back held a world to 3 s/s at 5,000x); `None` when none is, and always while the main body is a black hole (US's
    /// own contact rule swallows whatever crosses it).
    pub(super) fn arrival_limit(&self) -> Option<f64> {
        let m = self.world.body(self.main)?;
        if m.tags.contains(Tags::BLACK_HOLE) {
            return None;
        }
        let (pm, vm, mm, g) = (m.position.value, m.velocity.value, m.mass.value, self.world.config().g);
        let thrown = |id: BodyId, b: &Body| id != self.main && b.destroy_entity.is_none() && self.thrown.iter().any(|t| t.0 == id);
        let approaches = self.world.bodies().filter(|(id, b)| thrown(*id, b)).map(|(_, b)| Approach {
            rel_m: b.position.value - pm,
            vel_ms: b.velocity.value - vm,
            radius_m: b.radius.value,
            gm: g * (mm + b.mass.value),
        });
        clock::arrival_limit_s(m.radius.value, approaches)
    }

    /// A body's velocity relative to the main body (m/s).
    pub fn relative_velocity(&self, id: BodyId) -> Option<DVec3> {
        Some(self.world.body(id)?.velocity.value - self.world.body(self.main)?.velocity.value)
    }

    /// The target's override this frame: where `shown` puts its world body (the centre: it is the main body while it
    /// lives), turned, sized and as heavy as that body, a star with its light; gone once it is, left at its orbit's
    /// place (the anchor), so a camera following it does not jump with the hand-over.
    pub fn target_override(&mut self, shown: &Shown) -> BodyOverride {
        let (shape, catalog_radius_m, last_turn, target) = (self.shape, self.catalog_radius_m, self.last_turn, self.target_body);
        // (A black hole has no light of its own for SE to draw.)
        let star = matches!(self.target_kind, Some(StarKind::Star | StarKind::WhiteDwarf | StarKind::NeutronStar));
        match target.and_then(|id| self.world().body(id)) {
            Some(b) => BodyOverride {
                pos: shown.to_se(b.position.value),
                orient: frames::to_se_turn(b.rotation.value),
                radius_m: b.radius.value,
                shape,
                shape_frame: DQuat::IDENTITY,
                mass_kg: b.mass.value,
                gone: false,
                temperature_k: None,
                star: star.then(|| star_light(b)),
            },
            None => {
                let pos = shown.centre.offset_m(-self.offset_m);
                BodyOverride { pos, orient: last_turn, radius_m: catalog_radius_m, shape, shape_frame: DQuat::IDENTITY, mass_kg: 0.0, gone: true, temperature_k: None, star: None }
            }
        }
    }

    /// One frame: the clock says what to give the world (`clock.rs`), the world steps, then the bookkeeping. Returns the
    /// frame's output and, when the collision must end now, why: a body turned non-finite (checked before anything is
    /// read from the world), or nothing is left to do.
    pub(in crate::throw) fn run_frame(&mut self, g: &GameFrame, budget: SubstepBudget<'_>) -> (FrameOutput, Option<End>) {
        let limit = if g.frozen { None } else { self.arrival_limit() };
        let ask = self.clock.ask(g.jd, g.rate, g.frozen, g.dt, limit);
        self.note_guard(ask.guarded);
        let tick_count = g.wall_ms.unwrap_or_else(|| (self.stats.frames as i32).wrapping_mul(tune::FIXED_TICKS_PER_FRAME));
        let input =
            FrameInput { delta_time: ask.delta_time, smooth_delta_time: ask.smooth_delta_time, speed: ask.speed, budget, fps: g.fps, tick_count };
        let out = self.world().step_frame(input);
        self.clock.ran(out.advance_time);
        self.stats.frames += 1;
        self.stats.asked_s += self.world().config().desired_delta;
        let broken = self.world().bodies().find_map(|(id, b)| b.first_non_finite().map(|field| (id, field)));
        if let Some((id, field)) = broken {
            // The core's finite watch (on for every collision) says where the first non-finite number appeared.
            let first = self.world.finite_fault().map_or(String::new(), |f| {
                warn!("throw: {}'s collision: the body the watch caught, as it was: {}", self.name, f.dump);
                format!("; first seen in the world's frame {} after `{}`: body {:?}'s {}", f.frame, f.after, f.body, f.field)
            });
            let line = format!(
                "throw: {}'s collision ends: body {id:?} turned non-finite ({field} first) in its frame {} (delta time {} s, smooth {} s, \
                 speed {}, {} substeps covering {} s{first}; its last throw: {}); {} is back on its catalog orbit",
                self.name,
                self.stats.frames,
                ask.delta_time,
                ask.smooth_delta_time,
                ask.speed,
                out.step_count,
                out.advance_time,
                self.last_throw,
                self.name
            );
            return (out, Some(End::Broken(line)));
        }
        self.after_frame(g.real_dt);
        (out, self.finished().then_some(End::Done))
    }

    /// One log line when the arrival guard begins holding the clock back and one when it lets go (with the lag it
    /// leaves, which the next frames make up).
    fn note_guard(&mut self, guarded: bool) {
        let frame = self.stats.frames;
        match (self.guard_since, guarded) {
            (None, true) => {
                self.guard_since = Some(frame);
                self.log.push(format!("throw: {}'s collision, frame {frame}: the arrival guard holds its clock back (a body closes in)", self.name));
            }
            (Some(since), false) => {
                self.guard_since = None;
                self.log.push(format!(
                    "throw: {}'s collision, frame {frame}: the arrival guard lets go after {} frames, its world {:.1} s behind the game",
                    self.name,
                    frame - since,
                    self.clock.lag_s()
                ));
            }
            _ => {}
        }
    }

    /// The bookkeeping after a frame of `real_dt` real seconds: the speed it ran at, births and deaths, contacts with
    /// the target (a puff's are none) and the log's contacts, the target gone or a star target dead, the main body handed
    /// on to what swallowed it, bodies gone for good removed.
    fn after_frame(&mut self, real_dt: f32) {
        let advance = self.world().state().advance_time;
        if real_dt > 0.0 {
            self.stats.real_speed += (advance / real_dt as f64 - self.stats.real_speed) * tune::SPEED_SMOOTHING;
        }
        let (main, target, frame) = (self.main, self.target_body, self.stats.frames);
        let is_target = |id: BodyId| target == Some(id);
        let (mut births, mut deaths, mut touched, mut heir, mut target_left) = (0, 0, false, None, None);
        let Collision { world, thrown, name, shape, log, contacts_named, contacts_counted, .. } = self;
        // A contact of the target with anything but a puff.
        let touches = |a: BodyId, b: BodyId| {
            let other = if is_target(a) { b } else { a };
            (is_target(a) || is_target(b)) && !world.body(other).is_some_and(is_puff)
        };
        // A real body of the collision, whose contacts the log names (never a fragment; a body taken out this frame too).
        let real = |id: BodyId| is_target(id) || id == main || thrown.iter().any(|t| t.0 == id);
        for e in &world.report().events {
            match *e {
                ReportEvent::BodyAdded { id } if world.body(id).is_some_and(|b| b.kind == BodyKind::Fragment) => births += 1,
                ReportEvent::BodyRemoved { id, reason } => {
                    deaths += 1;
                    if is_target(id) {
                        target_left = Some(reason);
                    }
                    if thrown.iter().any(|t| t.0 == id) {
                        log.push(format!("throw: {name}'s collision, frame {frame}: a thrown body ({id:?}) left the world ({reason:?})"));
                    }
                }
                ReportEvent::ContactStarted { primary, secondary } => {
                    touched |= touches(primary, secondary);
                    let pair = (primary.min(secondary), primary.max(secondary));
                    if !(real(primary) && real(secondary)) || contacts_named.contains(&pair) {
                        *contacts_counted += 1;
                        continue;
                    }
                    contacts_named.push(pair);
                    let on = target.filter(|_| is_target(primary) || is_target(secondary)).and_then(|t| {
                        let other = if t == primary { secondary } else { primary };
                        contact_spot(world.body(t)?, world.body(other)?, *shape)
                    });
                    let on = on.map_or(String::new(), |(lat, lon, d)| {
                        format!(" on {name} at {lat:.4} {lon:.4}, its centre {:.1} km from {name}'s (world time {:.1} s)", d / 1000.0, world.state().elapsed_time)
                    });
                    log.push(format!("throw: {name}'s collision, frame {frame}: contact of {primary:?} and {secondary:?}{on}"));
                }
                ReportEvent::Absorbed { primary, secondary, .. } => {
                    touched |= touches(primary, secondary);
                    if secondary == main {
                        let gap = world.body(primary).zip(world.body(main)).map(|(h, m)| h.position.value - m.position.value);
                        heir = Some((primary, gap));
                    }
                }
                _ => {}
            }
        }
        self.stats.births += births;
        self.stats.deaths += deaths;
        self.touched |= touched;
        self.heir = heir.or(self.heir);
        if self.world().body(main).is_none() {
            self.hand_over();
        }
        if let Some(p) = self.main_body().map(|b| b.position.value) {
            self.last_main_m = p;
        }
        if let Some(t) = self.target_body {
            let kind = self.target_kind;
            match self.world().body(t).map(|b| (b.rotation.value, StarKind::of(b))) {
                Some((_, now)) if kind.is_some() && now != kind => {
                    let left = now.map_or("nothing a star", super::make::star_name);
                    self.log.push(format!("throw: {} died: what is left is a {left} (its collision goes on round it)", self.name));
                    self.target_body = None;
                    self.touched = true;
                }
                Some((r, _)) => self.last_turn = frames::to_se_turn(r),
                None => {
                    let why = target_left.map_or(String::new(), |r| format!(", {r:?}"));
                    self.log.push(format!("throw: {} is gone{why} (its collision goes on round {:?})", self.name, self.main));
                    self.target_body = None;
                    self.touched = true;
                }
            }
        }
        let Collision { world, thrown, .. } = self;
        thrown.retain(|t| world.body(t.0).is_some());
        self.count_contacts(real_dt);
        self.note_extremes(advance);
        self.remove_far();
    }

    /// The log's count of the contacts it did not name (`tune::LOG_COUNT_S`): one line at most that often, `real_dt`
    /// real seconds having passed this frame.
    fn count_contacts(&mut self, real_dt: f32) {
        self.contacts_since_s += f64::from(real_dt.max(0.0));
        if self.contacts_since_s < tune::LOG_COUNT_S {
            return;
        }
        if self.contacts_counted > 0 {
            self.log.push(format!(
                "throw: {}'s collision, frame {}: {} more contacts in the last {:.0} s (fragments, and pairs already named)",
                self.name, self.stats.frames, self.contacts_counted, self.contacts_since_s
            ));
        }
        (self.contacts_counted, self.contacts_since_s) = (0, 0.0);
    }

    /// `throw state`'s extremes: the longest frame the world was handed (`advance` s this frame) and the fastest any body
    /// has moved relative to the main body (US moves a fragment in one prediction step a frame: B3, "The catch-up is
    /// spread").
    fn note_extremes(&mut self, advance: f64) {
        self.stats.last_frame_s = advance;
        self.stats.longest_frame_s = self.stats.longest_frame_s.max(advance);
        let Some(vm) = self.main_body().map(|b| b.velocity.value) else { return };
        let others = self.world.bodies().filter(|(_, b)| !b.is_pending() && !b.is_light_only_sun());
        let fastest = others.map(|(_, b)| (b.velocity.value - vm).length()).fold(0.0, f64::max);
        self.stats.fastest_ms = self.stats.fastest_ms.max(fastest);
    }

    /// The main body left the world: what swallowed it (else the heaviest body left, never a sun) carries on as the main
    /// body, drawn where it was drawn, so nothing jumps: the offset grows by where it was from the old main body when it
    /// swallowed it (or, without that, from the old main body's last place).
    fn hand_over(&mut self) {
        let (heir, last) = (self.heir.take(), self.last_main_m);
        let world = self.world();
        let next = heir.filter(|h| world.body(h.0).is_some()).or_else(|| {
            let heaviest = world.bodies().filter(|(_, b)| !b.is_pending() && !b.is_light_only_sun()).max_by(|a, b| a.1.mass.value.total_cmp(&b.1.mass.value));
            heaviest.map(|x| (x.0, None))
        });
        let Some((n, gap)) = next else { return };
        let p = world.body(n).map_or(last, |b| b.position.value);
        self.offset_m += gap.unwrap_or(p - last);
        self.main = n;
        let (name, frame, off) = (&self.name, self.stats.frames, self.offset_m.length() / 1000.0);
        self.log.push(format!("throw: {name}'s collision, frame {frame}: its main body is now {n:?}, drawn {off:.1} km from the orbit's place"));
    }

    /// The radius the far rule measures in ([`escapes`]): the larger of the main body's (`main_radius_m`) and the
    /// radius the target had when the collision started, which a takeover leaves as it was. Decided 2026-12-07: a black
    /// hole of 14.8 km that broke Earth up and took over put the far line at 14,800 km, and 1,084 pieces were removed
    /// within 9 frames at 100x, the view left empty.
    fn far_radius_m(&self, main_radius_m: f64) -> f64 {
        main_radius_m.max(self.catalog_radius_m)
    }

    /// Thrown bodies and fragments gone for good ([`escapes`]) leave the world (never a sun, however far).
    fn remove_far(&mut self) {
        let (main, target) = (self.main, self.target_body);
        let Some(rm) = self.world.body(main).map(|m| self.far_radius_m(m.radius.value)) else { return };
        let Collision { world, thrown, stats, name, log, .. } = self;
        let Some(m) = world.body(main) else { return };
        let (pm, vm, mm, g) = (m.position.value, m.velocity.value, m.mass.value, world.config().g);
        let far: Vec<BodyId> = world
            .bodies()
            .filter(|(id, b)| {
                *id != main
                    && Some(*id) != target
                    && !b.is_pending()
                    && !b.is_light_only_sun()
                    && b.destroy_entity.is_none()
                    && escapes(b.position.value - pm, b.velocity.value - vm, g * (mm + b.mass.value), rm)
            })
            .map(|x| x.0)
            .collect();
        for id in far {
            if world.remove_body(id, KillReason::Deletion).is_ok() {
                stats.removed_far += 1;
                if let Some(i) = thrown.iter().position(|t| t.0 == id) {
                    thrown.remove(i);
                    log.push(format!(
                        "throw: {name}'s collision: a thrown body ({id:?}) missed: unbound, moving away and over {:.0} km away: removed",
                        tune::FAR_RADII * rm / 1000.0
                    ));
                }
            }
        }
    }

    /// Nothing thrown is left, no fragment, and nothing ever touched the target: nothing more can happen (the suns
    /// shining on it and the stellar wind's puffs it sheds are no reason to go on).
    fn finished(&mut self) -> bool {
        if self.touched || !self.thrown.is_empty() {
            return false;
        }
        let Some(t) = self.target_body else { return false };
        self.world().bodies().all(|(id, b)| id == t || b.is_light_only_sun() || is_puff(b))
    }
}

/// A star's light as its override carries it: the body's luminosity and surface temperature.
pub(super) fn star_light(b: &Body) -> StarLight {
    StarLight { luminosity_w: b.luminosity.map_or(0.0, |l| l.value), temperature_k: b.temperature.map_or(0.0, |t| t.surface as f64) }
}

/// A gas puff of US's stellar-wind loss: a fragment of the volatile budget (`BudgetContext::VolatileFragmentation`).
pub(super) fn is_puff(b: &Body) -> bool {
    b.lifetime.is_some_and(|l| l.budget == BudgetContext::VolatileFragmentation)
}

/// Where `other` meets `target` (whose ellipsoid's shape is `shape`): the latitude and longitude (degrees) under its
/// centre on the target as it is turned now, to compare with the panel's landing spot, and how far apart their centres
/// are (m): US also swallows a body whose predicted closest approach over the next frame lies inside the target (port
/// guide §6.1), so at a high time speed the contact can start well before the body reaches the surface.
fn contact_spot(target: &Body, other: &Body, shape: DVec3) -> Option<(f64, f64, f64)> {
    let local = frames::to_se_turn(target.rotation.value).inverse() * (other.position.value - target.position.value);
    (local.length() > 0.0).then(|| {
        let (lat, lon) = crate::throw::aim::lat_lon(local, shape * target.radius.value);
        (lat, lon, local.length())
    })
}

/// Whether a body at `r` from the main body, moving at `v` relative to it, is gone for good: unbound from it (`gm`: G
/// times both masses), moving away from it, and more than [`tune::FAR_RADII`] times `far_radius_m` away (the collision's
/// yardstick, `Collision::far_radius_m`: the main body's radius, or the first target's when that is larger).
pub fn escapes(r: DVec3, v: DVec3, gm: f64, far_radius_m: f64) -> bool {
    let d = r.length();
    d > tune::FAR_RADII * far_radius_m && r.dot(v) > 0.0 && 0.5 * v.length_squared() > gm / d
}

#[cfg(test)]
mod tests {
    use se_core::usim::{self, RockMix};

    use super::super::tests::{JD0, spec};
    use super::*;

    /// The heaviest piece left after the target is destroyed takes over as main body and, whatever its kind, is a thrown
    /// body: drawn as one and aimed at (`click.rs` aims at `Kind::Thrown`). The review: "Earth gone; main body 2.27e24
    /// kg; thrown 0, solid fragments 1".
    #[test]
    fn a_piece_that_takes_over_is_a_body_to_aim_at() {
        let mut c = Collision::start(&spec(3, "Earth", 5.972e24, 6.371e6), QuirkSet::Game, 600.0).unwrap();
        let g = |n: f64| GameFrame { jd: JD0 + n * 10.0 / 86_400.0, rate: 600.0, frozen: false, dt: 1.0 / 60.0, real_dt: 1.0 / 60.0, fps: 60.0, wall_ms: None };
        // A piece nobody threw (as a fragment is), far out.
        let mut piece = usim::rock(1.0e6, RockMix::Rock, true, None).unwrap();
        piece.position.value = DVec3::new(3.0e7, 0.0, 0.0);
        let id = c.world().add_body(piece).unwrap();
        c.run_frame(&g(1.0), SubstepBudget::Unbudgeted);
        assert_eq!(c.others().find(|o| o.0 == id).map(|o| o.2), Some(Kind::SolidFragment));
        // The target destroyed: the piece carries on as the main body, a thrown body.
        let target = c.target_body.unwrap();
        c.world().remove_body(target, KillReason::Explosion).unwrap();
        c.run_frame(&g(2.0), SubstepBudget::Unbudgeted);
        assert!(!c.target_alive() && c.main == id, "{:?}", c.take_log());
        assert_eq!(c.others().find(|o| o.0 == id).map(|o| o.2), Some(Kind::Thrown));
        assert_eq!(c.counts(), [1, 0, 0]);
    }

    /// The far rule after a black hole has broken Earth up and taken over (14.8 km across): measured in Earth's radius,
    /// the larger, not the hole's. A piece 100,000 km out and leaving fast is kept; one 7,000,000 km out is removed.
    #[test]
    fn the_far_rule_after_a_hole_takes_over_keeps_the_debris() {
        let mut c = Collision::start(&spec(3, "Earth", 5.972e24, 6.371e6), QuirkSet::Game, 600.0).unwrap();
        let g = |n: f64| GameFrame { jd: JD0 + n * 10.0 / 86_400.0, rate: 600.0, frozen: false, dt: 1.0 / 60.0, real_dt: 1.0 / 60.0, fps: 60.0, wall_ms: None };
        let mut hole = usim::database_to_black_hole(5.0 * tune::US_SOLAR_MASS_KG).unwrap();
        hole.position.value = DVec3::new(0.0, 2.0e7, 0.0);
        let hole = c.world().add_body(hole).unwrap();
        // Both pieces leave the hole at 10,000 km/s, far past its escape speed at either distance.
        let mut pieces = Vec::new();
        for d in [1.0e8, 7.0e9] {
            let mut piece = usim::rock(1.0e5, RockMix::Rock, true, None).unwrap();
            piece.position.value = DVec3::new(d, 2.0e7, 0.0);
            piece.velocity.value = DVec3::new(1.0e7, 0.0, 0.0);
            pieces.push(c.world().add_body(piece).unwrap());
        }
        c.run_frame(&g(1.0), SubstepBudget::Unbudgeted);
        let target = c.target_body.unwrap();
        c.world().remove_body(target, KillReason::Explosion).unwrap();
        c.run_frame(&g(2.0), SubstepBudget::Unbudgeted);
        assert!(!c.target_alive() && c.main == hole, "{:?}", c.take_log());
        assert!(c.main_body().unwrap().radius.value < 1.0e5, "the hole is the main body");
        assert!(c.world().body(pieces[0]).is_some(), "the piece 100,000 km out is kept");
        assert!(c.world().body(pieces[1]).is_none() && c.stats.removed_far == 1, "the piece 7,000,000 km out is removed");
    }
}
