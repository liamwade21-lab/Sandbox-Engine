//! The collision sound, Universe Sandbox's one physics sound (port guide §9.2 row 17; the decompile's `audio.md`, "aud"),
//! played as US plays it: every frame each live impact of two major bodies whose impactor is denser than 2,000 kg/m³
//! gives a `Scale` from its crater's opening angle (aud §5.1); up to 15 of them are handed on, and a new sound starts when
//! fewer than 256 play and 0.05 to 0.1 s of audio time has passed since the last one started (aud §5.2, §5.3: so one
//! long contact is a train of hits that grows louder and moves to bigger clips as the crater opens). A sound plays the
//! small, medium or large clip by its `Scale`, at a random pitch of 0.8 to 1.2, placed in the direction of the struck
//! body's centre, at `Scale × fade × (1 − d / (100 R))²` times SE's "Sound effects" volume (US's own defaults to 0), and
//! fades in, pauses and stops over US's five frames (aud §5.5).
//!
//! Ours, against US (the spec's "Sound and shake"): it starts in the frame of the impact (US hands an impact on three
//! frames later and starts it 10 to 50 ms after that: pipelining of its own, not the speed of sound); no new sound while
//! the physics is frozen (paused, or time running backwards: US piles them up and bursts them on resume, aud §7 (e));
//! a sound whose struck body or collision is gone fades out and stops (aud §7 (d)); the 256 voices are a fixed pool, never
//! overshot (US's count lags a frame and can pass 256 by 14); the music's tension (aud §5.6) is US's music, which SE does
//! not have. The pitch and the throttle draw from a generator of this module's own, seeded per collision by its target's
//! name, never from a world's (that would change the physics), so a test run repeats.
//!
//! Played through `pitched_audio.rs` (two clips are at 6,210 Hz, a rate rodio's own converter is not safe at), heard by
//! the sandbox's ears (`sandbox/audio.rs` `spawn_ears`, the game's one listener, made with or without the sandbox and
//! turned with the view by `audio::play_cues`, or without the sandbox by `sandbox::ears_follow_view`). With no collision
//! and no sound playing the system returns after two tests; the clips are decoded on a thread of their own from its first
//! run (the game's first frame: 5.7 ms the first throw's frame used to spend on them).

use std::f64::consts::PI;
use std::thread::JoinHandle;

use bevy::audio::{AudioPlayer, AudioSinkPlayback, PlaybackSettings, SpatialAudioSink, Volume};
use bevy::math::{DQuat, DVec3};
use bevy::prelude::*;
use se_core::catalog::ObjectRef;
use se_core::ephemeris::Ephemeris;
use se_core::upos::UPos;
use se_core::usim::collide::ImpactEvent;
use se_core::usim::{Body, BodyId, UsWorld};

use super::assets::{USIM_SOUNDS, load_usim_sound};
use super::frames::Shown;
use super::tune;
use super::worlds::ThrowWorlds;
use crate::camera::{FlyCamera, MainCamera};
use crate::data::SeData;
use crate::pitched_audio::{PitchedSound, Wave};
use crate::sound::SoundSettings;
use crate::universe::SimTime;

// ---- US's numbers (aud §5, §6.1) ---------------------------------------------------------------------------------------

/// `impactLimit`: the most impacts handed on in a frame.
const IMPACT_LIMIT: usize = 15;
/// `Sound.MaxSounds`.
const MAX_SOUNDS: usize = 256;
/// `GasSolidTransitionDensity` (kg/m³): an impactor at or below it is silent.
const GAS_SOLID_DENSITY: f64 = 2000.0;
/// `CollisionVisualsThreshold` at High effects quality (US's default on a capable card): the size gate passes every crater.
const COLLISION_VISUALS_THRESHOLD: f64 = 0.0;
/// `Scale` reaches 1 at an opening angle of 0.3π (54°).
const SCALE_DIVISOR: f64 = 0.3;
/// The clip classes: large above 0.66, medium above 0.33.
const LARGE_ABOVE: f32 = 0.66;
const MEDIUM_ABOVE: f32 = 0.33;
/// The throttle: a new sound waits for this much audio time since the last one started (drawn per call, s).
const THROTTLE_S: (f64, f64) = (0.05, 0.1);
/// `Random.Range(0.8f, 1.2f)`.
const PITCH: (f32, f32) = (0.8, 1.2);
/// `MaxDistance = BodyRadius × 100`.
const MAX_DISTANCE_RADII: f64 = 100.0;
/// The fade's step a frame (`smoothDeltaTime / (smoothDeltaTime × 5)`), and the fade below which a voice is silent.
const FADE_STEP: f32 = 0.2;
const FADE_SILENT: f32 = 1e-5;
/// The collect job's last test (always passes, `1 − near ≥ 0.3`; kept as written): the distance `near` is measured in, its
/// clamp, the bonus for an impact on screen and the bar.
const NEAR_DISTANCE_M: f64 = 1.0e8;
const NEAR_CLAMP: f64 = 0.7;
const ON_SCREEN_BONUS: f64 = 0.5;
const KEEP_ABOVE: f64 = 0.05;

/// `throw sound` keeps this many of the run's sounds (the rest are only counted).
const PLAYED_KEPT: usize = 512;

// ---- The clips ---------------------------------------------------------------------------------------------------------

/// US's three clip classes (aud §5.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Clip {
    Small,
    Medium,
    Large,
}

impl Clip {
    /// The class of a `Scale` (aud §5.3).
    pub(super) fn of(scale: f32) -> Clip {
        if scale > LARGE_ABOVE {
            Clip::Large
        } else if scale > MEDIUM_ABOVE {
            Clip::Medium
        } else {
            Clip::Small
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Clip::Small => "collisionx_small_01",
            Clip::Medium => "collisionx_medium_01",
            Clip::Large => "collisionx_large_01",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// The clips, decoded on a thread from the game's first frame.
#[derive(Default)]
enum Clips {
    #[default]
    NotYet,
    Decoding(JoinHandle<Clips>),
    Ready([Wave; 3]),
    Failed,
}

impl Clips {
    /// Starts decoding them off the main thread, the first time it is asked.
    fn start(&mut self) {
        if matches!(self, Clips::NotYet) {
            *self = Clips::Decoding(std::thread::spawn(Clips::load));
        }
    }

    /// Takes the decoded clips, waiting for the thread if it is not done yet (at a collision in the first few
    /// milliseconds of the run): the sounds are the same whenever they finished.
    fn finish(&mut self) {
        if matches!(self, Clips::Decoding(_))
            && let Clips::Decoding(thread) = std::mem::take(self)
        {
            *self = thread.join().unwrap_or_else(|_| {
                warn!("throw: no collision sound this run: decoding the clips failed");
                Clips::Failed
            });
        }
    }

    /// Decodes the three clips (one log line each, as `mods sound` logs a sound); a missing or damaged one is one warning
    /// and no collision sound for the rest of the run.
    fn load() -> Clips {
        let one = |clip: Clip| -> Result<Wave, String> {
            let file = USIM_SOUNDS.iter().find(|s| s.name == clip.name()).ok_or_else(|| format!("{} is not shipped", clip.name()))?;
            let (source, facts) = load_usim_sound(file)?;
            let wave = Wave::decode(&source).ok_or_else(|| format!("{} could not be decoded", file.file))?;
            info!("throw: sound {}: decoded {} channels, {} Hz, {:.2} s, peak {:.2}", file.file, facts.channels, facts.rate, facts.seconds, facts.peak);
            Ok(wave)
        };
        match (one(Clip::Small), one(Clip::Medium), one(Clip::Large)) {
            (Ok(s), Ok(m), Ok(l)) => Clips::Ready([s, m, l]),
            (s, m, l) => {
                let why: Vec<String> = [s.err(), m.err(), l.err()].into_iter().flatten().collect();
                warn!("throw: no collision sound this run: {}", why.join("; "));
                Clips::Failed
            }
        }
    }
}

// ---- Which collision is which, frame to frame --------------------------------------------------------------------------

/// What [`StepWatch`] knows of one collision.
pub(super) struct Seen<T> {
    target: ObjectRef,
    /// Its frame count.
    pub frames: u64,
    /// This collision's number in the run: a reset and a new throw at the same target is a new number.
    pub number: u32,
    /// Its world was stepped since the last look (its frame report and impacts are this frame's).
    pub stepped: bool,
    alive: bool,
    pub data: T,
}

/// Tells collisions apart from frame to frame (`ThrowWorlds` keeps no number of its own): one that is new, one that was
/// stepped this frame (a world held for its seed is not, and its report is still the last one's), one that ended. A
/// collision's frame count only grows, so one at the same target whose count went back is a new one.
pub(super) struct StepWatch<T> {
    seen: Vec<Seen<T>>,
    next_number: u32,
}

impl<T> Default for StepWatch<T> {
    fn default() -> Self {
        Self { seen: Vec::new(), next_number: 0 }
    }
}

impl<T> StepWatch<T> {
    pub fn is_empty(&self) -> bool {
        self.seen.is_empty()
    }

    /// Before looking at this frame's collisions.
    pub fn begin(&mut self) {
        self.seen.reserve(tune::MAX_COLLISIONS);
        for s in &mut self.seen {
            s.alive = false;
            s.stepped = false;
        }
    }

    /// One of this frame's collisions, at `target` with `frames` frames run; `make` gives a new one its data.
    pub fn observe(&mut self, target: ObjectRef, frames: u64, make: impl FnOnce() -> T) -> &mut Seen<T> {
        match self.seen.iter().position(|s| s.target == target && !s.alive && frames >= s.frames) {
            Some(i) => {
                let s = &mut self.seen[i];
                s.stepped = frames > s.frames;
                s.frames = frames;
                s.alive = true;
                s
            }
            None => {
                let number = self.next_number;
                self.next_number = self.next_number.wrapping_add(1);
                let i = self.seen.len();
                self.seen.push(Seen { target, frames, number, stepped: frames > 0, alive: true, data: make() });
                &mut self.seen[i]
            }
        }
    }

    /// After this frame's collisions: those not seen have ended.
    pub fn finish(&mut self) {
        self.seen.retain(|s| s.alive);
    }

    pub fn get_mut(&mut self, number: u32) -> Option<&mut Seen<T>> {
        self.seen.iter_mut().find(|s| s.number == number)
    }
}

// ---- The generator ------------------------------------------------------------------------------------------------------

/// The pitch's and the throttle's random numbers: SplitMix64, seeded per collision by its target's name.
#[derive(Clone, Debug)]
pub(super) struct SoundRng(u64);

impl SoundRng {
    pub fn seeded(name: &str) -> SoundRng {
        // (FNV-1a of the name: the same collision gives the same sounds in every run.)
        SoundRng(name.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)))
    }

    fn next_f64(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        (z >> 11) as f64 / (1u64 << 53) as f64
    }

    fn range(&mut self, (lo, hi): (f64, f64)) -> f64 {
        lo + (hi - lo) * self.next_f64()
    }
}

/// What the sound keeps of a collision: its generator and its name (the log's).
pub(super) struct Listened {
    rng: SoundRng,
    name: String,
}

impl Listened {
    pub fn new(name: &str) -> Listened {
        Listened { rng: SoundRng::seeded(name), name: name.to_string() }
    }
}

// ---- Hearing an impact (aud §5.1) ---------------------------------------------------------------------------------------

/// One impact heard this frame (US's `ImpactAudioData`, with where its struck body is).
#[derive(Clone, Copy, Debug)]
pub(super) struct Heard {
    pub scale: f32,
    pub on_screen: bool,
    /// Its collision (its [`Seen::number`]) and struck body.
    pub collision: u32,
    pub primary: BodyId,
    /// The struck body's radius (m) and centre (SE's place).
    pub body_radius: f64,
    pub at: UPos,
}

/// The `Scale` US hears an impact at, `None` when it is silent (aud §5.1's gates, the bodies' existence aside): the struck
/// body being destroyed, either body not a major collider (every fragment), a crater under the size gate, an impactor at
/// or below 2,000 kg/m³, or no opening angle.
pub(super) fn heard_scale(p: &Body, s: &Body, imp: &ImpactEvent) -> Option<f64> {
    if p.pending_destruction.is_some() || p.major_collider.is_none() || s.major_collider.is_none() {
        return None;
    }
    let r1 = p.radius.value;
    let saturate = |x: f64| x.clamp(0.0, 1.0);
    if saturate(2.0 * imp.estimated_final_surface_radius / r1 / PI) * 2.0 < COLLISION_VISUALS_THRESHOLD || s.density.value <= GAS_SOLID_DENSITY {
        return None;
    }
    let scale = saturate(imp.opening_angle * (180.0 / PI) / 180.0 / SCALE_DIVISOR);
    // (C#'s `double.Epsilon`, the smallest subnormal; written as "not above" so a NaN is silent too.)
    (scale > f64::from_bits(1)).then_some(scale)
}

/// A body of `w` that is in the simulation (US's `BodyIndex`).
fn live(w: &UsWorld, id: BodyId) -> Option<&Body> {
    w.body(id).filter(|b| !b.is_pending())
}

/// The camera as the on-screen test needs it: place, turn, and the tangents of half its field of view across and up.
#[derive(Clone, Copy, Debug)]
pub(super) struct View {
    pub pos: UPos,
    pub rot: DQuat,
    pub tan_half: (f64, f64),
}

impl View {
    /// Whether a place is in the picture (US projects the impact point and tests the screen's rectangle; the camera looks
    /// along its -Z).
    fn on_screen(&self, at: UPos) -> bool {
        let v = self.rot.inverse() * at.delta_m(self.pos);
        let ahead = -v.z;
        ahead > 0.0 && v.x.abs() <= ahead * self.tan_half.0 && v.y.abs() <= ahead * self.tan_half.1
    }
}

/// Every impact of `w` US would hear now, its places through `shown` (aud §5.1). Only live pairs: the core does not hand
/// out a pair US has stripped while its impact decays (`UsWorld::pairs`), so a graze that has parted is silent here.
pub(super) fn collect(w: &UsWorld, number: u32, shown: &Shown, view: &View, out: &mut Vec<Heard>) {
    for (_, pe) in w.pairs() {
        let Some(imp) = pe.impact_event.as_ref() else { continue };
        let (Some(primary), Some(secondary)) = (imp.primary, imp.secondary) else { continue };
        let (Some(p), Some(s)) = (live(w, primary), live(w, secondary)) else { continue };
        let Some(scale) = heard_scale(p, s, imp) else { continue };
        let at = shown.to_se(p.position.value);
        let on_screen = view.on_screen(shown.to_se(p.position.value + imp.world_normal_initial.as_dvec3() * p.radius.value));
        // quirk kept (aud §5.1): this test always passes (`1 − near ≥ 0.3`); `near` and the bonus only matter in the sort.
        let near = (view.pos.delta_m(at).length() / NEAR_DISTANCE_M).clamp(0.0, NEAR_CLAMP);
        if !(scale + (1.0 - near) + if on_screen { ON_SCREEN_BONUS } else { 0.0 } > KEEP_ABOVE) {
            continue;
        }
        out.push(Heard { scale: scale as f32, on_screen, collision: number, primary, body_radius: p.radius.value, at });
    }
}

/// US's distance attenuation `(1 − clamp01(d / MaxDistance))²`, `MaxDistance` being 100 radii of the struck body (aud
/// §5.5; 0 at and beyond it, and for a body of no size).
pub(super) fn attenuation(d: f64, body_radius: f64) -> f32 {
    let max = body_radius * MAX_DISTANCE_RADII;
    let x = d / max;
    let x = if x.is_nan() { 1.0 } else { x.clamp(0.0, 1.0) };
    (1.0 - x).powf(2.0) as f32
}

// ---- A voice (aud §5.5) ------------------------------------------------------------------------------------------------

/// `Sound`'s states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Play,
    Pause,
    Stop,
}

/// Why a voice ended (the log).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ended {
    Played,
    OutOfRange,
    BodyGone,
    CollisionGone,
}

impl Ended {
    fn words(self) -> &'static str {
        match self {
            Ended::Played => "played to its end",
            Ended::OutOfRange => "out of range: beyond 100 radii of its body",
            Ended::BodyGone => "dropped: its struck body is gone",
            Ended::CollisionGone => "dropped: its collision ended",
        }
    }
}

/// Where a voice's struck body is this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Place {
    At(UPos),
    BodyGone,
    CollisionGone,
}

/// One playing sound.
#[derive(Clone, Copy, Debug)]
pub(super) struct Voice {
    /// Its number in the run (the log's).
    pub n: u64,
    pub entity: Option<Entity>,
    pub collision: u32,
    pub primary: BodyId,
    pub clip: Clip,
    /// US's `Volume`: the `Scale`.
    pub volume: f32,
    pub max_distance: f64,
    /// Its struck body's last place.
    pub at: UPos,
    /// Where its body is this frame (set before [`Voice::step`]).
    pub place: Place,
    fade: f32,
    state: State,
    ended: Option<Ended>,
    /// Its sink is paused (it fades out first).
    pub paused: bool,
    /// Its sink has been seen: from then on a sink with nothing left to play means the clip ended.
    pub sink_seen: bool,
}

/// What a voice's sink is told this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct VoiceOut {
    /// The volume to set (`None`: left as it is, US's `return` before writing it).
    pub volume: Option<f32>,
    /// It is done: free it.
    pub done: Option<Ended>,
}

impl Voice {
    fn new(n: u64, h: &Heard, clip: Clip) -> Voice {
        Voice {
            n,
            entity: None,
            collision: h.collision,
            primary: h.primary,
            clip,
            volume: h.scale.clamp(0.0, 1.0),
            max_distance: h.body_radius * MAX_DISTANCE_RADII,
            at: h.at,
            place: Place::At(h.at),
            fade: 0.0,
            state: State::Play,
            ended: None,
            paused: false,
            sink_seen: false,
        }
    }

    /// `Sound.LateUpdate` (aud §5.5) for a frame: `finished` its clip has played out, `effects` SE's volume. A voice whose
    /// body or collision is gone stops (the fix of aud §7 (d)); while `frozen` it fades out and pauses, and plays on after.
    pub(super) fn step(&mut self, cam: UPos, frozen: bool, finished: bool, effects: f32) -> VoiceOut {
        match self.place {
            Place::At(p) => self.at = p,
            Place::BodyGone | Place::CollisionGone if self.state != State::Stop => {
                self.state = State::Stop;
                self.ended = Some(if self.place == Place::BodyGone { Ended::BodyGone } else { Ended::CollisionGone });
            }
            _ => {}
        }
        let d = cam.delta_m(self.at).length();
        let att = attenuation(d, self.max_distance / MAX_DISTANCE_RADII) * effects;
        let keep = VoiceOut { volume: None, done: None };
        let target = match self.state {
            State::Play => {
                if finished {
                    self.fade = 0.0;
                    self.state = State::Stop;
                    self.ended = Some(Ended::Played);
                    return keep;
                }
                if d > self.max_distance {
                    self.state = State::Stop;
                    self.ended = Some(Ended::OutOfRange);
                    return keep;
                }
                if frozen {
                    self.state = State::Pause;
                    return keep;
                }
                1.0
            }
            State::Pause => {
                if self.fade < FADE_SILENT {
                    self.paused = true;
                }
                if !frozen {
                    self.state = State::Play;
                    self.paused = false;
                    return keep;
                }
                0.0
            }
            State::Stop => {
                if self.fade < FADE_SILENT {
                    return VoiceOut { volume: Some(0.0), done: Some(self.ended.unwrap_or(Ended::Played)) };
                }
                0.0
            }
        };
        let volume = self.volume * self.fade * att;
        // (`Mathf.MoveTowards`: the target itself once within a step.)
        self.fade = if (target - self.fade).abs() <= FADE_STEP { target } else { self.fade + FADE_STEP.copysign(target - self.fade) };
        VoiceOut { volume: Some(volume), done: None }
    }
}

// ---- Handing on (aud §5.2, §5.3) ---------------------------------------------------------------------------------------

/// A sound to start this frame.
#[derive(Clone, Copy, Debug)]
pub(super) struct Start {
    pub heard: Heard,
    pub clip: Clip,
    pub pitch: f32,
    /// From the camera to the struck body's centre (m).
    pub distance_m: f64,
}

/// The voices and US's throttle.
#[derive(Default)]
pub(super) struct Mixer {
    /// [`MAX_SOUNDS`] slots, made at the first collision.
    pub voices: Vec<Option<Voice>>,
    /// Audio time (s) and when the last sound started.
    clock: f64,
    last_played: f64,
    next_n: u64,
    /// This frame's starts (kept, so a frame allocates nothing).
    pub starts: Vec<Start>,
}

impl Mixer {
    fn ready(&mut self) {
        if self.voices.is_empty() {
            self.voices = vec![None; MAX_SOUNDS];
            self.starts.reserve(IMPACT_LIMIT);
            self.last_played = f64::NEG_INFINITY;
        }
    }

    pub fn active(&self) -> usize {
        self.voices.iter().filter(|v| v.is_some()).count()
    }

    /// `ProcessImpacts` and `SpawnCollisionSound` for a frame of `dt` audio seconds: the heard impacts sorted when more
    /// than 15 (on screen first, then the loudest), the first 15 each a sound if the pool has room and the throttle lets
    /// it, drawing from its collision's generator in `rngs`; `effects_on` SE's volume is above 0. Fills [`Self::starts`]
    /// (a start beyond its body's 100 radii is not made, but counts for the throttle as US's does, killed on its first
    /// frame). Nothing while the physics is `frozen` (the fix of aud §7 (e)).
    pub(super) fn hand_on(&mut self, dt: f64, frozen: bool, heard: &mut [Heard], cam: UPos, effects_on: bool, rngs: &mut StepWatch<Listened>) {
        self.ready();
        self.clock += dt;
        self.starts.clear();
        if frozen {
            return;
        }
        if heard.len() > IMPACT_LIMIT {
            heard.sort_unstable_by(|a, b| b.on_screen.cmp(&a.on_screen).then(b.scale.total_cmp(&a.scale)));
        }
        let active = self.active();
        let (mut made, mut started) = (0, false);
        for h in heard.iter().take(IMPACT_LIMIT) {
            // (C#'s `float.Epsilon`.)
            if h.scale <= f32::from_bits(1) || !effects_on {
                continue;
            }
            let Some(rng) = rngs.get_mut(h.collision).map(|s| &mut s.data.rng) else { continue };
            if active + made < MAX_SOUNDS && self.last_played < self.clock - rng.range(THROTTLE_S) {
                let pitch = rng.range((f64::from(PITCH.0), f64::from(PITCH.1))) as f32;
                started = true;
                let distance_m = cam.delta_m(h.at).length();
                if distance_m <= h.body_radius * MAX_DISTANCE_RADII {
                    self.starts.push(Start { heard: *h, clip: Clip::of(h.scale), pitch, distance_m });
                    made += 1;
                }
            }
        }
        if started {
            self.last_played = self.clock;
        }
    }

    /// Puts a start in a free slot; its number.
    fn place(&mut self, s: &Start, entity: Entity) -> u64 {
        let n = self.next_n;
        self.next_n += 1;
        let mut v = Voice::new(n, &s.heard, s.clip);
        v.entity = Some(entity);
        if let Some(slot) = self.voices.iter_mut().find(|v| v.is_none()) {
            *slot = Some(v);
        }
        n
    }
}

// ---- The game side ------------------------------------------------------------------------------------------------------

/// One sound of the run, for `throw sound`.
#[derive(Clone, Debug)]
struct Played {
    n: u64,
    clip: Clip,
    scale: f32,
    /// Its volume at full fade, SE's volume included.
    gain: f32,
    pitch: f32,
    distance_m: f64,
    collision: String,
    frame: u64,
}

/// The collision sound's state.
#[derive(Resource, Default)]
pub(super) struct CollisionSounds {
    clips: Clips,
    watch: StepWatch<Listened>,
    mixer: Mixer,
    heard: Vec<Heard>,
    played: Vec<Played>,
    played_total: u64,
}

/// Marks a collision sound's voice.
#[derive(Component)]
pub(super) struct CollisionVoice;

/// Each frame after the bridge: hears every stepped collision's impacts, starts what US would start, and moves, fades,
/// pauses and ends the voices playing.
#[allow(clippy::too_many_arguments)]
pub(super) fn play_sounds(
    mut sounds: ResMut<CollisionSounds>,
    mut worlds: ResMut<ThrowWorlds>,
    data: Res<SeData>,
    sim: Res<SimTime>,
    time: Res<Time>,
    cam: Res<FlyCamera>,
    settings: Res<SoundSettings>,
    projection: Query<&Projection, With<MainCamera>>,
    mut pitched: ResMut<Assets<PitchedSound>>,
    mut voices: Query<(Option<&mut SpatialAudioSink>, &mut Transform), With<CollisionVoice>>,
    mut commands: Commands,
) {
    let s = &mut *sounds;
    s.clips.start();
    if worlds.is_empty() && s.watch.is_empty() && s.mixer.active() == 0 {
        return;
    }
    s.clips.finish();
    // (As the bridge's `GameFrame`: paused or running backwards, the worlds are frozen.)
    let frozen = sim.paused || !(sim.rate > 0.0);
    let view = View { pos: cam.pos, rot: cam.rot, tan_half: tan_half(projection.single().ok()) };
    let eph = Ephemeris::new(&data.catalog);
    s.heard.clear();
    for v in s.mixer.voices.iter_mut().flatten() {
        v.place = Place::CollisionGone;
    }
    s.watch.begin();
    for c in worlds.iter_mut() {
        let seen = s.watch.observe(c.target, c.stats.frames, || Listened::new(&c.name));
        let (number, stepped) = (seen.number, seen.stepped);
        let shown = c.shown(eph.position(c.target, sim.jd));
        let w = c.world();
        if stepped {
            collect(w, number, &shown, &view, &mut s.heard);
        }
        for v in s.mixer.voices.iter_mut().flatten().filter(|v| v.collision == number) {
            v.place = live(w, v.primary).filter(|b| b.pending_destruction.is_none()).map_or(Place::BodyGone, |b| Place::At(shown.to_se(b.position.value)));
        }
    }
    s.watch.finish();
    // The voices playing (US's `LateUpdate`), then this frame's starts.
    let effects = settings.volume.max(0.0);
    let (mut paused, mut resumed) = (0, 0);
    for slot in s.mixer.voices.iter_mut() {
        let Some(v) = slot.as_mut() else { continue };
        let mut sink = v.entity.and_then(|e| voices.get_mut(e).ok());
        let has_sink = sink.as_ref().is_some_and(|(k, _)| k.is_some());
        if has_sink && !v.sink_seen {
            v.sink_seen = true;
            info!("throw: sound #{} {} is playing", v.n, v.clip.name());
        }
        let finished = v.sink_seen && sink.as_ref().is_none_or(|(k, _)| k.as_ref().is_none_or(|k| k.empty()));
        let was = v.paused;
        let out = v.step(cam.pos, frozen, finished, effects);
        match (was, v.paused) {
            (false, true) => paused += 1,
            (true, false) => resumed += 1,
            _ => {}
        }
        if let Some((k, tf)) = sink.as_mut() {
            let dir = cam.pos.delta_m(v.at).try_normalize().unwrap_or(DVec3::ZERO).as_vec3() * tune::VOICE_DIST_M;
            if tf.translation != dir {
                tf.translation = dir;
            }
            if let Some(k) = k.as_mut() {
                if let Some(vol) = out.volume {
                    k.set_volume(Volume::Linear(vol * tune::SPATIAL_MAKE_UP));
                }
                if v.paused != k.is_paused() {
                    if v.paused { k.pause() } else { k.play() }
                }
            }
        }
        if let Some(why) = out.done {
            info!("throw: sound #{} {} finished ({})", v.n, v.clip.name(), why.words());
            if let Some(e) = v.entity {
                commands.entity(e).try_despawn();
            }
            *slot = None;
        }
    }
    if paused + resumed > 0 {
        info!("throw: {paused} collision sounds paused, {resumed} play on (the physics is {})", if frozen { "frozen" } else { "running" });
    }
    let Clips::Ready(waves) = &s.clips else { return };
    s.mixer.hand_on(time.delta_secs_f64(), frozen, &mut s.heard, cam.pos, effects > 0.0, &mut s.watch);
    for i in 0..s.mixer.starts.len() {
        let st = s.mixer.starts[i];
        let dir = cam.pos.delta_m(st.heard.at).try_normalize().unwrap_or(DVec3::ZERO).as_vec3() * tune::VOICE_DIST_M;
        let h = pitched.add(PitchedSound::once(&waves[st.clip.index()], st.pitch));
        let e = commands
            .spawn((
                CollisionVoice,
                AudioPlayer(h),
                // (Silent at first: US's first frame is at fade 0.)
                PlaybackSettings::ONCE.with_volume(Volume::Linear(0.0)).with_spatial(true),
                Transform::from_translation(dir),
                GlobalTransform::from_translation(dir),
            ))
            .id();
        let n = s.mixer.place(&st, e);
        let gain = st.heard.scale * attenuation(st.distance_m, st.heard.body_radius) * effects;
        let (collision, frame) = s.watch.get_mut(st.heard.collision).map_or_else(Default::default, |c| (c.data.name.clone(), c.frames));
        info!(
            "throw: sound #{n} {} started: {collision}'s collision frame {frame}, scale {:.3}, volume {gain:.3} at full fade (effects {effects:.2}), pitch {:.3}, {:.1} km from the struck body's centre (100 radii: {:.1} km)",
            st.clip.name(),
            st.heard.scale,
            st.pitch,
            st.distance_m / 1000.0,
            st.heard.body_radius * MAX_DISTANCE_RADII / 1000.0
        );
        s.played_total += 1;
        if s.played.len() < PLAYED_KEPT {
            s.played.push(Played { n, clip: st.clip, scale: st.heard.scale, gain, pitch: st.pitch, distance_m: st.distance_m, collision, frame });
        }
    }
}

/// The tangents of half the main camera's field of view across and up.
fn tan_half(p: Option<&Projection>) -> (f64, f64) {
    let (fov, aspect) = match p {
        Some(Projection::Perspective(p)) => (p.fov, p.aspect_ratio),
        _ => (60f32.to_radians(), 16.0 / 9.0),
    };
    let up = f64::from(fov * 0.5).tan();
    (up * f64::from(aspect), up)
}

/// `throw sound`: every collision sound this run started, with its clip, volume, pitch and distance.
pub(super) fn log_played(world: &mut World) {
    let s = world.resource::<CollisionSounds>();
    info!("throw: sound: {} collision sounds started this run, {} playing now", s.played_total, s.mixer.active());
    for p in &s.played {
        info!(
            "throw: sound #{} {}: {}'s collision frame {}, scale {:.3}, volume {:.3}, pitch {:.3}, {:.1} km",
            p.n,
            p.clip.name(),
            p.collision,
            p.frame,
            p.scale,
            p.gain,
            p.pitch,
            p.distance_m / 1000.0
        );
    }
    if s.played_total > s.played.len() as u64 {
        info!("throw: sound: (the first {} listed)", s.played.len());
    }
}

#[cfg(test)]
mod tests;
