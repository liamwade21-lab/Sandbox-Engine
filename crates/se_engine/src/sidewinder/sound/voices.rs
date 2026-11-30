//! The mixer's voices as sound. The ship has one output on the audio device: [`ShipOutput`], an `AudioPlayer` entity
//! spawned when the first voice starts and despawned when the sound stops, whose [`OutputSource`] mixes every built voice
//! on the audio thread at the output rate (two channels, each voice through its matrix of gains: Wwise's pan rules, T5d-7).
//! The game thread hands it voices and writes each voice's controls in place ([`VoiceCtl`]: level,
//! speed, filter values, EQ bands, its emitter's place, a seek, a stop); nothing else crosses between the threads.
//!
//! A voice's recording is played by [`VoiceSource`]: cut at the media table's length and looped by starting the decoder
//! again, so a loop joins sample for sample; a recording with a loop region plays its intro once and then loops the region
//! alone (a region up to `LOOP_CACHE_S` is decoded once when the voice is built and replayed from memory, so that join is
//! exact too and the audio thread never grows a buffer); start offsets, loop counts and seeks as the mixer says.
//!
//! **Speed:** the source resamples the recording itself (linear between its frames, the speed ramped in 8 steps of 128
//! frames). (T5d: rodio 0.22's `SampleRateConverter`, which the player used before, works out `from * position` in `u32`
//! on the rates' reduced ratio, so a voice at rate x speed of 89,478 Hz or more whose rate shares no factor with the
//! output's overflows it about 0.93 s in, and its catch-up loop then runs ~2^32 times on the audio thread: the drop's 2 s
//! loop `15d19ba9` at a pitch near 2.0 stopped the game's whole output for 138-146 s in three runs out of three.
//! `rodios_converter_hangs_on_a_fast_coprime_rate_and_ours_does_not` shows both.)
//!
//! **Filters and effects:** each voice runs Wwise's low-pass and high-pass sections as Elite's own copy of the sound engine
//! does (`se_core::elite_sound::filter`: its cutoff of a 0-100 value, the Butterworth sections, the value ramped from the
//! last one to the new in 8 steps of 128 frames, bypassed at 0.1 and under, its memory cleared when it engages), at the
//! output rate after the resampling; then the effects on its way to the master, node's and buses' in signal order
//! ([`VoiceUpdate::fx`]: a linear effect on a bus gives the bus's mix what it gives each voice): a Parametric EQ's bands,
//! each section designed as the exe designs it (`filter::eq_coefs`) when its values change, its memory kept (the plug-in
//! keeps it), a band that is off passing the signal; a Guitar Distortion (`filter::Distortion`, its parameters taken once
//! a buffer of 1024 frames and ramped over it). The level comes last, as Wwise applies a voice's volume after its effects.
//! A sample at the chain's end beyond `filter::CHAIN_BOUND`, or not finite, is the guard's (below).
//!
//! **Blocks (T5d-4):** a voice is made a block of `BLOCK` frames (one ramp step) at a time and the output mixes a block at
//! a time: the controls are taken at the block's start (where the ramp's step took them before), the recording is
//! resampled into the block, then each filter and effect runs over the whole block, its state held across it
//! (`Section::run_block`, `Distortion::block`), the level last. Each sample gets the arithmetic it got frame by frame, in
//! the same order (`blocks_sound_as_frames_did` renders a supercruise entry's voices both ways); a band that is off and a
//! filter at its bypass value are skipped, as before. A Guitar Distortion is never skipped, even at a wet share of 0: its
//! DC blocker and level act on the dry signal and its wet path's bands keep their memory. A mono voice stays one channel
//! until it is mixed.
//!
//! **Virtual voices** are not built: a voice is built when the mixer reports it heard (`VoiceUpdate::start`, from where its
//! virtual behaviour says) and dropped when it goes virtual; a virtual voice costs the audio thread nothing.
//!
//! **Starts:** the voices a frame starts are built (decoder set-up, the skip to the start offset, the loop region's
//! decode: most of a start's cost) on worker threads, one batch a frame, without holding up the game thread
//! ([`Voices::start_queued`]); a batch is handed to the output whole in the frame its last voice is ready
//! ([`Voices::hand_over`]), and the output starts all of it at one output frame (a block's first), so the layers of one
//! event stay aligned sample for sample (`a_batch_starts_at_one_sample`). The delay is logged with `sw sound log on`.
//! Batches go in the order they were asked for. The voices a mixer step stops end at the frame its batch of starts begins
//! (with no starts in the step, at once), so a set handing over to another leaves no hole (`a_stop_meets_its_steps_starts`).
//!
//! **The guard:** a sample of the last stage that is not finite, or beyond the bound, becomes 0, its voice's filters start
//! from rest, and its block is counted (one log line a voice, `Voices::tell_guard`); an update whose level, speed or filter value is not finite is
//! dropped (the last value stays) and logged once a voice; a build that panics loses that voice only. `sw sound log on`
//! logs the audio thread's heartbeat once a second (`Voices::meter`: frames made, the busiest voices, frames skipped).
//!
//! **Where a voice sits (T5d-5):** a voice the mixer hands a placement (`VoiceUpdate::place`: its emitter placed by the game,
//! its sound 3D on the emitter's position) gets its emitter's place from the listener each frame (`VoiceCtl::place`, a
//! sequence lock written from the update, as its other controls are written); at each block's start it works out the
//! distance's gain, low-pass and high-pass shares, spread and pan (`se_core::elite_sound::place`), adds the filter shares
//! to the mixer's values before their ramp, and the output mixes it through the pan matrix (the distance's gain in it),
//! each gain ramped frame by frame from the last block's over the block (`mix_through`).
//!
//! **How every voice reaches the output (T5d-7):** one matrix of gains a voice (`[input channel][output channel]`), by
//! Wwise's own pan rules as Elite's exe holds them (`se_core::elite_sound::place`: the 2D or 3D panner into its route's
//! stereo or 7.1.4 layout, a 7.1.4 route down-mixed by Elite's table, all folded into the one matrix). A voice that is not
//! placed plays through the matrix the mixer hands it (`VoiceUpdate::matrix`, a voice at the listener) for its life; a
//! placed one through the matrix its place gives. The recording's own gain (`akd_gain_2`, `VoiceUpdate::media_gain`) goes
//! with the voice's level, after its filters and effects: Elite folds it into the voice's make-up gain (0x144a78c80), which
//! acts after the voice's effects (a node's Guitar Distortion is not linear, so the place matters; T5d-8). A placed voice's
//! emitter's orientation (`VoiceUpdate::orientation`, the listener's axes without one) turns its spread cloud.
//!
//! **The master's plug-in (T5d-8):** the output's sum, block by block, runs through the master bus's last plug-in
//! 0x00BA0003 (`se_core::elite_sound::master::MasterChain`: an equaliser, a 4-band compressor, the channel gains, a
//! limiter with 14 dB of make-up), after the first master limiter's output gain (in every voice's level) and before the
//! device. A new output starts it from rest, so nothing of the last ship's sound carries into the next. The frames where a
//! compressor band reduces its gain and where the limiter's peak is over its threshold are counted and logged.
//!
//! **The sub-mix (T5d-9):** the voices of one bus, `se_core::elite_sound::SUBMIX_BUS` (the supercruise layers' 12-channel
//! bus, whose compressor is the only one of the buses' that can act at the ship's levels), are not mixed straight to the
//! output: each runs its filters and the effects before the compressor (`VoiceUpdate::bus`: its node's, the buses' under
//! it), takes its gain up to the compressor's input, and is added to the bus's 12 channels by its pan gains before the
//! down-mix (`mix_rows`; a placed one's from its place, ramped as a matrix is). The output then runs Elite's own compressor
//! on that sum (`se_core::elite_sound::compressor`, linked: one detector, the power averaged over the 12 channels), folds
//! it to stereo by Elite's down-mix table, runs the effects after the compressor on the stereo (each linear and the same on
//! every channel, so folding first is exact), times the gain after it (the bus volumes above, the game's volume), and adds
//! it to the sum before the master's plug-in (`BusMix`; its controls `BusCtl`, written each frame from
//! `Mixer::bus_now`). With the compressor's gain held at 1 the output's samples are those of the voices mixed straight, to
//! float rounding (`the_sub_mix_sounds_as_its_voices_did`). A new output makes it from rest; the frames where the
//! compressor reduced the gain, and by how much at most, are counted and logged when the sound stops.
//!
//! **Tone Generators (T5d-8):** a clip of `ClipSource::Tone` plays as a recording does (its speed, filters, effects and
//! level), its samples made as it goes (`se_core::elite_sound::tone::ToneGen`, every noise voice sharing the one noise
//! state); it ends where its own play does.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{fence, AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

use bevy::audio::{AudioPlayer, AudioSource, ChannelCount, Decodable, PlaybackSettings, SampleRate, Source, Volume};
use bevy::prelude::*;
use se_core::elite_sound::compressor::{self, Compressor, CompressorCounts};
use se_core::elite_sound::data::{EqFilter, MasterSuite};
use se_core::elite_sound::filter::{self, Coefs, Distortion, Section};
use se_core::elite_sound::master::{MasterChain, MasterCounts};
use se_core::elite_sound::place::{Rows, DOWN_MIX_L, DOWN_MIX_R, LISTENER_AXES};
use se_core::elite_sound::tone::ToneGen;
use se_core::elite_sound::{BusNow, CompressorNow, DistortionNow, EqNow, FxNow, PlaceNow, Placement, VoiceUpdate, OUTPUT_RATE};

use super::load::{Clip, ClipSource};

/// The most a voice's level is set to (a guard: the mixer's gain is at most a few times unity).
const MOST_VOLUME: f32 = 4.0;
/// No seek asked.
const NO_SEEK: u64 = u64::MAX;
/// A filter value's ramp (Elite's sound engine: `DAT_145ee0a5c` steps of `DAT_145ee0a54` frames); the level ramps over
/// one step.
const RAMP_STEPS: u8 = 8;
const RAMP_FRAMES: u32 = 128;
/// The frames a voice makes at a time and the output mixes at a time: one ramp step, so every control value holds across
/// a block (the level's own ramp goes frame by frame inside it).
const BLOCK: usize = RAMP_FRAMES as usize;
/// Starts in one frame up to this many are built on one worker thread; more are shared among several.
const BUILD_ALONE: usize = 4;
/// A loop region up to this long (s) is decoded when the voice is built and replayed from memory.
const LOOP_CACHE_S: f64 = 3.0;
/// The most effects a voice runs (the shipped sounds have at most 13: `every_sounds_chain_fits`), and the words each takes
/// in its table.
pub const MAX_STAGES: usize = 16;
const STAGE_WORDS: usize = 32;
/// The output's room for voices, made when it is made (the Init bank's voice cap is 256): a voice beyond it is counted
/// and not played, never a buffer grown on the audio thread.
const MAX_ACTIVE: usize = 512;

/// What the audio thread has done, shared by every voice: frames made (a heartbeat: written every `RAMP_FRAMES` frames)
/// and blocks in which the last stage found a sample not finite or beyond the bound (the guard acts a block at a time).
#[derive(Debug, Default)]
pub struct Meter {
    made: AtomicU64,
    bad_blocks: AtomicU64,
    /// Frames decoded and dropped to reach a seek or a loop's restart on the audio thread, and the longest such skip
    /// (microseconds).
    skipped: AtomicU64,
    longest_skip_us: AtomicU64,
    /// Voices the output had no room for.
    refused: AtomicU64,
    /// The master limiter's threshold as an output sample (`f32` bits: the threshold times the limiter's output gain and
    /// the game's volume, as the mix carries both; infinite until the game sets it), and the frames whose mix passed it:
    /// a frame counted is one where Elite's limiter would have acted (the mod builds its output gain only).
    limit: AtomicU32,
    over_limit: AtomicU64,
    /// Voice frames in which a Guitar Distortion of type Clip had a wet share over 0 (its curve is not built, a stated
    /// stand-in: `filter::DISTORTION_CLIP`): a frame counted is one where Elite's sound would differ.
    clip_unbuilt: AtomicU64,
    /// Voices or decoders the audio thread had to drop itself (the game thread's hands were full or busy).
    dropped_here: AtomicU64,
    /// The master's plug-in (`MasterChain::counts`): frames through it, frames where a compressor band reduced its gain
    /// by more than 0.01 dB (`master::REDUCED_GAIN`), frames where the limiter's peak was over its threshold, blocks its
    /// guard silenced, and each compressor band's least gain (`f32` bits; 1 while it never went under).
    master_frames: AtomicU64,
    master_compressed: AtomicU64,
    master_limited: AtomicU64,
    master_guarded: AtomicU64,
    master_least: [AtomicU32; 4],
    /// The sub-mix's compressor (`CompressorCounts`): frames through it, frames whose gain was under its gain at rest (it
    /// reduced the sub-mix), the least gain met (`f32` bits; infinite until it runs), blocks its guard silenced.
    bus_frames: AtomicU64,
    bus_reduced: AtomicU64,
    bus_least: AtomicU32,
    bus_guarded: AtomicU64,
}

impl Meter {
    fn new() -> Meter {
        Meter {
            limit: AtomicU32::new(f32::INFINITY.to_bits()),
            bus_least: AtomicU32::new(f32::INFINITY.to_bits()),
            master_least: std::array::from_fn(|_| AtomicU32::new(1f32.to_bits())),
            ..Default::default()
        }
    }
}

/// The sub-mix's controls (`se_core::elite_sound::BusNow`), written by the game each frame (`Voices::set_bus`) and read by
/// the output at each block's start: the effects after the compressor (a table as a voice's), the gain after it (the
/// mixer's, times the game's volume: `f32` bits), and the compressor's parameters and its slot on, under a sequence lock.
#[derive(Debug, Default)]
pub struct BusCtl {
    fx: FxTable,
    gain: AtomicU32,
    seq: SeqLock,
    params: [AtomicU32; 6],
}

impl BusCtl {
    /// A frame's controls (`Mixer::bus_now`): the parameters and the effects each written when they differ from what was
    /// written last (`written`, `fx`), the gain (times the game's `level`) when finite.
    fn update(&self, n: &BusNow, level: f32, written: &mut Option<(CompressorNow, bool)>, fx: &mut Vec<FxNow>) {
        if *written != Some((n.compressor, n.compressor_on)) {
            self.write_params(&n.compressor, n.compressor_on);
            *written = Some((n.compressor, n.compressor_on));
        }
        if *fx != n.fx {
            self.fx.write(&n.fx);
            fx.clone_from(&n.fx);
        }
        let g = n.gain * level;
        if g.is_finite() {
            self.gain.store(g.to_bits(), Ordering::Relaxed);
        }
    }

    fn write_params(&self, p: &CompressorNow, on: bool) {
        let w = [p.threshold_db.to_bits(), p.ratio.to_bits(), p.attack_s.to_bits(), p.release_s.to_bits(), p.output_gain.to_bits(), u32::from(on)];
        self.seq.write(|| {
            for (a, v) in self.params.iter().zip(w) {
                a.store(v, Ordering::Relaxed);
            }
        });
    }

    /// The parameters if they changed since `seen` and were read whole (Process LFE and Channel Link from `init`: the
    /// plug-in reads them at Init only), and the slot on.
    fn read_params(&self, seen: &mut u32, init: CompressorNow) -> Option<(CompressorNow, bool)> {
        self.seq.read(seen, || {
            let w = self.params.each_ref().map(|a| a.load(Ordering::Relaxed));
            let f = |i: usize| f32::from_bits(w[i]);
            (CompressorNow { threshold_db: f(0), ratio: f(1), attack_s: f(2), release_s: f(3), output_gain: f(4), ..init }, w[5] != 0)
        })
    }
}

/// A sequence lock over words the game thread writes and the audio thread reads at a ramp step: the writer makes the count
/// odd, writes, makes it even; a reader that finds it odd, or changed by the end, keeps what it had (it never waits).
#[derive(Debug, Default)]
struct SeqLock(AtomicU32);

impl SeqLock {
    fn write(&self, f: impl FnOnce()) {
        self.0.fetch_add(1, Ordering::Relaxed);
        fence(Ordering::Release);
        f();
        self.0.fetch_add(1, Ordering::Release);
    }

    /// What `f` loads, if the words changed since `seen` and were read whole (the loads, then an acquire fence, then the
    /// count again: a write that overlapped shows as a changed count).
    fn read<T>(&self, seen: &mut u32, f: impl FnOnce() -> T) -> Option<T> {
        let s0 = self.0.load(Ordering::Acquire);
        if s0 == *seen || s0 & 1 == 1 {
            return None;
        }
        let v = f();
        fence(Ordering::Acquire);
        (self.0.load(Ordering::Relaxed) == s0).then(|| {
            *seen = s0;
            v
        })
    }
}

/// A voice's effects, under a sequence lock. Each stage is `STAGE_WORDS` words: its kind (0 off, 1 EQ, 2 distortion), then
/// an EQ's three bands or a distortion's six (four words each: on and the filter, `bit 8` on and the low byte the filter's
/// index or 0xff; frequency; gain; Q), then a distortion's type, drive, tone, rectification, level and wet share.
#[derive(Debug)]
struct FxTable {
    seq: SeqLock,
    n: AtomicU32,
    stages: [[AtomicU32; STAGE_WORDS]; MAX_STAGES],
}

impl Default for FxTable {
    fn default() -> Self {
        FxTable { seq: SeqLock::default(), n: AtomicU32::new(0), stages: std::array::from_fn(|_| std::array::from_fn(|_| AtomicU32::new(0))) }
    }
}

/// A placed voice's emitter from the listener (metres, the listener's axes: x right, y up, -z ahead) and its orientation
/// (front, top, the same axes), as `f32` bits under a sequence lock: written by the game each frame from the mixer's
/// update, read by the voice at each block's start.
#[derive(Debug, Default)]
struct PlaceWords {
    seq: SeqLock,
    words: [AtomicU32; 9],
}

/// An emitter's place and orientation (front, top).
type Where = ([f32; 3], [[f32; 3]; 2]);

impl PlaceWords {
    /// A place not finite is dropped (the last one stays); an orientation not finite is the listener's.
    fn write(&self, p: [f32; 3], axes: [[f32; 3]; 2]) {
        if p.iter().all(|v| v.is_finite()) {
            let axes = if axes.iter().flatten().all(|v| v.is_finite()) { axes } else { LISTENER_AXES };
            let w = [p[0], p[1], p[2], axes[0][0], axes[0][1], axes[0][2], axes[1][0], axes[1][1], axes[1][2]];
            self.seq.write(|| {
                for (a, v) in self.words.iter().zip(w) {
                    a.store(v.to_bits(), Ordering::Relaxed);
                }
            });
        }
    }

    fn read(&self, seen: &mut u32) -> Option<Where> {
        self.seq.read(seen, || {
            let w = self.words.each_ref().map(|a| f32::from_bits(a.load(Ordering::Relaxed)));
            ([w[0], w[1], w[2]], [[w[3], w[4], w[5]], [w[6], w[7], w[8]]])
        })
    }
}

/// A band as four words.
fn band_words(b: &EqNow) -> [u32; 4] {
    [u32::from(b.on) << 8 | b.filter.map_or(0xff, |f| f as u32), b.frequency.to_bits(), b.gain_db.to_bits(), b.q.to_bits()]
}

fn band_of(w: &[u32]) -> EqNow {
    EqNow { on: w[0] & 0x100 != 0, filter: EqFilter::from_index(i64::from(w[0] & 0xff)), frequency: f32::from_bits(w[1]), gain_db: f32::from_bits(w[2]), q: f32::from_bits(w[3]) }
}

/// A stage as its words.
fn stage_words(fx: &FxNow) -> [u32; STAGE_WORDS] {
    let mut w = [0u32; STAGE_WORDS];
    match fx {
        FxNow::Off => {}
        FxNow::Eq(bands) => {
            w[0] = 1;
            for (k, b) in bands.iter().enumerate() {
                w[1 + 4 * k..5 + 4 * k].copy_from_slice(&band_words(b));
            }
        }
        FxNow::Distortion(d) => {
            w[0] = 2;
            for (k, b) in d.pre.iter().chain(&d.post).enumerate() {
                w[1 + 4 * k..5 + 4 * k].copy_from_slice(&band_words(b));
            }
            w[25..31].copy_from_slice(&[d.kind, d.drive.to_bits(), d.tone.to_bits(), d.rectification.to_bits(), d.level.to_bits(), d.wet.to_bits()]);
        }
    }
    w
}

fn stage_of(w: &[u32; STAGE_WORDS]) -> FxNow {
    let band = |k: usize| band_of(&w[1 + 4 * k..5 + 4 * k]);
    match w[0] {
        1 => FxNow::Eq(std::array::from_fn(band)),
        2 => FxNow::Distortion(DistortionNow {
            pre: std::array::from_fn(band),
            post: std::array::from_fn(|k| band(k + 3)),
            kind: w[25],
            drive: f32::from_bits(w[26]),
            tone: f32::from_bits(w[27]),
            rectification: f32::from_bits(w[28]),
            level: f32::from_bits(w[29]),
            wet: f32::from_bits(w[30]),
        }),
        _ => FxNow::Off,
    }
}

impl FxTable {
    fn write(&self, fx: &[FxNow]) {
        let n = fx.len().min(MAX_STAGES);
        self.seq.write(|| {
            for (slot, f) in self.stages.iter().zip(&fx[..n]) {
                for (a, v) in slot.iter().zip(stage_words(f)) {
                    a.store(v, Ordering::Relaxed);
                }
            }
            self.n.store(n as u32, Ordering::Relaxed);
        });
    }

    /// The stages into `out` (their count returned) if the table changed since `seen` and was read whole.
    fn read(&self, seen: &mut u32, out: &mut [FxNow; MAX_STAGES]) -> Option<usize> {
        self.seq.read(seen, || {
            let n = (self.n.load(Ordering::Relaxed) as usize).min(MAX_STAGES);
            for (o, slot) in out.iter_mut().zip(&self.stages).take(n) {
                *o = stage_of(&slot.each_ref().map(|a| a.load(Ordering::Relaxed)));
            }
            n
        })
    }
}

/// What a voice's source reads from the game while it plays.
pub struct VoiceCtl {
    /// A frame to jump to (`NO_SEEK`: none).
    seek: AtomicU64,
    /// The mixer's 0-100 low-pass and high-pass values, the playback speed and the level (the mixer's gain times the
    /// game's volume), as `f32` bits.
    lowpass: AtomicU32,
    highpass: AtomicU32,
    speed: AtomicU32,
    level: AtomicU32,
    /// Stopped: the output drops it.
    stop: AtomicBool,
    /// Stopped together with a batch of starts (its sequence number; 0 none): the output drops it at the block where that
    /// batch begins, so a stop and the starts of one mixer step meet at one sample (`Voices::start_queued`).
    stop_with: AtomicU64,
    fx: FxTable,
    /// Where it sits (`VoiceUpdate::place`, fixed for the voice's life; None: it plays through `matrix`) and its emitter's
    /// place now.
    placement: Option<Arc<Placement>>,
    place: PlaceWords,
    /// The stereo gains of a voice that is not placed (`VoiceUpdate::matrix`) and the recording's own gain
    /// (`VoiceUpdate::media_gain`), both fixed for the voice's life.
    matrix: [[f32; 2]; 2],
    media_gain: f32,
    /// A voice of the sub-mix (`VoiceUpdate::bus`, fixed for its life): its gains on the sub-mix's 12 channels (a placed
    /// voice's come from its place), and how many of its effects it runs itself (`MAX_STAGES` for any other voice: all).
    bus: Option<Rows>,
    voice_stages: usize,
    /// Blocks of this voice in which the guard found a sample not finite or beyond the bound, and the low-pass, high-pass
    /// and speed in force at the first (`f32` bits), for the one line the game thread logs.
    bad_blocks: AtomicU32,
    first_bad: [AtomicU32; 3],
    /// Frames this voice has made (as `Meter::made`).
    made: AtomicU64,
    meter: Arc<Meter>,
    /// A long loop's restart (its region not kept in memory): a decoder already at the loop's start, made off the audio
    /// thread, which the source takes at the restart (`try_lock`: it never waits), asking for the next with `wants_spare`;
    /// and the decoder it put down, for the game thread to drop.
    spare: Mutex<Option<Frames>>,
    wants_spare: AtomicBool,
    retired: Mutex<Option<Frames>>,
}

/// A clip's samples as a voice reads them, interleaved: a recording's decoder, or a Tone Generator playing (the noise
/// state shared by every noise voice).
pub enum Frames {
    Recorded(<AudioSource as Decodable>::Decoder),
    Tone(ToneGen, Arc<AtomicU32>),
}

impl Frames {
    /// The clip from its start; a Tone Generator plays `loops` times its period (0: for ever), as its sound's loop count
    /// tells the plug-in (`GetNumLoops`).
    fn of(clip: &Clip, loops: u16) -> Frames {
        match &clip.source {
            ClipSource::Recorded(a) => Frames::Recorded(a.decoder()),
            ClipSource::Tone(p, noise) => Frames::Tone(ToneGen::new(p, clip.rate, loops), noise.clone()),
        }
    }
}

impl Iterator for Frames {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        match self {
            Frames::Recorded(d) => d.next(),
            Frames::Tone(g, noise) => {
                let mut s = noise.load(Ordering::Relaxed);
                let y = g.next(&mut s);
                noise.store(s, Ordering::Relaxed);
                y
            }
        }
    }
}

impl VoiceCtl {
    fn idle(meter: Arc<Meter>) -> VoiceCtl {
        VoiceCtl {
            seek: AtomicU64::new(NO_SEEK),
            lowpass: AtomicU32::new(0),
            highpass: AtomicU32::new(0),
            speed: AtomicU32::new(1f32.to_bits()),
            level: AtomicU32::new(0),
            stop: AtomicBool::new(false),
            stop_with: AtomicU64::new(0),
            fx: FxTable::default(),
            placement: None,
            place: PlaceWords::default(),
            matrix: [[0.0; 2]; 2],
            media_gain: 1.0,
            bus: None,
            voice_stages: MAX_STAGES,
            bad_blocks: AtomicU32::new(0),
            first_bad: Default::default(),
            made: AtomicU64::new(0),
            meter,
            spare: Mutex::new(None),
            wants_spare: AtomicBool::new(false),
            retired: Mutex::new(None),
        }
    }

    fn new(u: &VoiceUpdate, level: f32, meter: Arc<Meter>) -> VoiceCtl {
        let mut c = VoiceCtl::idle(meter);
        c.write(u, level);
        c.fx.write(&u.fx);
        c.placement = u.place.clone();
        if let Some(p) = u.position {
            c.place.write(p, u.orientation.unwrap_or(LISTENER_AXES));
        }
        // (Values not finite play nothing: a matrix of zeros, a gain of 1.)
        c.matrix = if u.matrix.iter().flatten().all(|g| g.is_finite()) { u.matrix } else { [[0.0; 2]; 2] };
        c.media_gain = if u.media_gain.is_finite() { u.media_gain } else { 1.0 };
        if let Some(b) = &u.bus {
            c.bus = Some(if b.rows.iter().flatten().all(|g| g.is_finite()) { b.rows } else { [[0.0; 12]; 2] });
            c.voice_stages = b.stages.min(MAX_STAGES);
        }
        c
    }

    /// The update's filter values, speed and level; a value that is not finite is dropped (the last one stays). False if
    /// one was dropped.
    fn write(&self, u: &VoiceUpdate, level: f32) -> bool {
        let mut all = true;
        for (a, v) in [(&self.lowpass, u.lowpass), (&self.highpass, u.highpass), (&self.speed, speed(u)), (&self.level, volume(u, level).unwrap_or(f32::NAN))] {
            if v.is_finite() {
                a.store(v.to_bits(), Ordering::Relaxed);
            } else {
                all = false;
            }
        }
        all
    }
}

/// A low-pass or high-pass section's state on one voice: its value moving to the latest in `RAMP_STEPS` steps. A section
/// going from bypassed to running starts from rest (Elite's sound engine clears a filter's memory when its bypass changes:
/// `FUN_144ac2bf0`'s +0xe flag). It runs at the output rate, after the speed's resampling, as Wwise's voice filters do.
struct Filter {
    highpass: bool,
    now: f32,
    from: f32,
    to: f32,
    step: u8,
    coefs: Option<Coefs>,
    channels: Vec<Section>,
}

impl Filter {
    fn new(highpass: bool, value: f32, channels: u16) -> Filter {
        let value = finite_value(value);
        let mut f = Filter { highpass, now: value, from: value, to: value, step: RAMP_STEPS, coefs: None, channels: vec![Section::default(); usize::from(channels.max(1))] };
        f.design();
        f
    }

    /// The section for the value now (None: bypassed, the value and its target both at most 0.1).
    fn design(&mut self) {
        let was = self.coefs.is_some();
        self.coefs = filter::cutoff(self.now.max(self.to), self.highpass, OUTPUT_RATE).and_then(|_| {
            let hz = filter::cutoff(self.now, self.highpass, OUTPUT_RATE).unwrap_or(if self.highpass { 1.0 } else { OUTPUT_RATE * filter::MOST_SHARE });
            filter::coefs(hz, self.highpass, OUTPUT_RATE)
        });
        if !was && self.coefs.is_some() {
            self.clear();
        }
    }

    fn clear(&mut self) {
        self.channels.iter_mut().for_each(|s| *s = Section::default());
    }

    /// One ramp step: a new target starts a ramp from where it is.
    fn tick(&mut self, target: f32) {
        let target = finite_value(target);
        if target != self.to {
            (self.from, self.to) = (self.now, target);
            self.step = 0;
        }
        if self.step < RAMP_STEPS {
            self.step += 1;
            self.now = self.from + (self.to - self.from) * f32::from(self.step) / f32::from(RAMP_STEPS);
            self.design();
        }
    }

    /// The first `n` frames of a block (the channels apart, `BLOCK` apart) in place; a bypassed filter leaves them.
    fn run_block(&mut self, buf: &mut [f32], n: usize) {
        let Some(co) = &self.coefs else { return };
        for (s, chan) in self.channels.iter_mut().zip(buf.chunks_mut(BLOCK)) {
            s.run_block(co, &mut chan[..n]);
        }
    }
}

/// One EQ band on a voice: its values as last read, its section (None: off, or values the design leaves out) and one
/// memory a channel, kept across changes as the plug-in keeps it.
struct EqStage {
    now: EqNow,
    coefs: Option<Coefs>,
    channels: Vec<Section>,
}

impl EqStage {
    fn set(&mut self, b: EqNow) {
        if b == self.now {
            return;
        }
        self.now = b;
        self.coefs = match (b.on, b.filter) {
            (true, Some(f)) => filter::eq_coefs(f, b.frequency, b.gain_db, b.q, OUTPUT_RATE),
            _ => None,
        };
    }
}

/// One effect on a voice: what it runs now, a Parametric EQ's three bands and a Guitar Distortion, both made when the voice
/// is built (so a change of kind allocates nothing); a change of kind starts the new one from rest.
struct Stage {
    now: FxNow,
    bands: [EqStage; 3],
    dist: Distortion,
}

impl Stage {
    fn new(channels: usize) -> Stage {
        Stage {
            now: FxNow::Off,
            bands: std::array::from_fn(|_| EqStage { now: EqNow::OFF, coefs: None, channels: vec![Section::default(); channels] }),
            dist: Distortion::new(channels, OUTPUT_RATE),
        }
    }

    fn set(&mut self, fx: FxNow) {
        if fx == self.now {
            return;
        }
        if std::mem::discriminant(&fx) != std::mem::discriminant(&self.now) {
            self.clear();
        }
        self.now = fx;
        match fx {
            FxNow::Eq(bands) => {
                for (stage, b) in self.bands.iter_mut().zip(bands) {
                    stage.set(b);
                }
            }
            FxNow::Distortion(d) => self.dist.set(&d),
            FxNow::Off => {}
        }
    }

    fn clear(&mut self) {
        self.bands.iter_mut().for_each(|b| b.channels.iter_mut().for_each(|c| *c = Section::default()));
        self.dist.reset();
    }

    /// The first `n` frames of a block of `channels` channels (each `BLOCK` apart) in place: each band that has a section
    /// over the frames (a band that is off is skipped, as the plug-in skips it), or the distortion over them.
    fn run_block(&mut self, buf: &mut [f32], channels: usize, n: usize) {
        match self.now {
            FxNow::Eq(_) => {
                for b in &mut self.bands {
                    let Some(co) = &b.coefs else { continue };
                    for (s, chan) in b.channels.iter_mut().zip(buf.chunks_mut(BLOCK)).take(channels) {
                        s.run_block(co, &mut chan[..n]);
                    }
                }
            }
            FxNow::Distortion(_) => self.dist.block(buf, channels, BLOCK, n),
            FxNow::Off => {}
        }
    }

    /// The frames since the last call in which this stage was a Clip with a wet share over 0 (`Distortion::take_unbuilt`).
    fn take_unbuilt(&mut self) -> u64 {
        self.dist.take_unbuilt()
    }
}

/// A voice's speed moving to the latest in `RAMP_STEPS` steps, as its filter values do.
struct SpeedRamp {
    now: f32,
    from: f32,
    to: f32,
    step: u8,
}

impl SpeedRamp {
    fn tick(&mut self, target: f32) {
        let target = finite_speed(target);
        if target != self.to {
            (self.from, self.to) = (self.now, target);
            self.step = 0;
        }
        if self.step < RAMP_STEPS {
            self.step += 1;
            self.now = self.from + (self.to - self.from) * f32::from(self.step) / f32::from(RAMP_STEPS);
        }
    }
}

/// A placed voice's distance and pan (`VoiceCtl::placement`, `se_core::elite_sound::place`): the place last read and what
/// it gives (the distance's filter shares, added to the voice's values at each block's start), and the pan matrix (the
/// distance's gain in it) of the last block and of this one, which the output ramps between over the block.
struct Placed {
    data: Arc<Placement>,
    seen: u32,
    now: PlaceNow,
    from: [[f32; 2]; 2],
    /// A voice of the sub-mix: its 12-channel gains at the last block's place and at this one's (the distance's gain in
    /// them), ramped between as the matrix is.
    rows: Option<(Rows, Rows)>,
}

impl Placed {
    fn new(data: Arc<Placement>, ctl: &VoiceCtl, channels: usize) -> Placed {
        let mut seen = u32::MAX;
        let (rel, axes) = ctl.place.read(&mut seen).unwrap_or(([0.0; 3], LISTENER_AXES));
        let now = data.at(rel, axes, channels);
        let rows = ctl.bus.map(|_| {
            let r = data.rows_at(rel, axes, channels);
            (r, r)
        });
        Placed { data, seen, now, from: now.matrix, rows }
    }

    /// A block's start: the place read if it changed, the last block's matrix (and rows) kept to ramp from.
    fn step(&mut self, ctl: &VoiceCtl, channels: usize) {
        self.from = self.now.matrix;
        if let Some(r) = &mut self.rows {
            r.0 = r.1;
        }
        if let Some((rel, axes)) = ctl.place.read(&mut self.seen) {
            self.now = self.data.at(rel, axes, channels);
            if let Some(r) = &mut self.rows {
                r.1 = self.data.rows_at(rel, axes, channels);
            }
        }
    }
}

/// A voice's low-pass and high-pass values now: the mixer's, plus a placed voice's distance shares (the sections clamp the
/// sum to 0-100, as the mixer clamps an unplaced voice's).
fn filter_targets(ctl: &VoiceCtl, placed: Option<&Placed>) -> [f32; 2] {
    let [lp, hp] = [&ctl.lowpass, &ctl.highpass].map(|a| f32::from_bits(a.load(Ordering::Relaxed)));
    match placed {
        Some(p) => [lp + p.now.lowpass, hp + p.now.highpass],
        None => [lp, hp],
    }
}

/// A filter value as the sections take it: one that is not a number is 0 (bypassed).
fn finite_value(v: f32) -> f32 {
    if v.is_finite() { v.clamp(0.0, 100.0) } else { 0.0 }
}

/// A speed as the resampler takes it (`speed`'s range; one that is not a number is 1).
fn finite_speed(s: f32) -> f32 {
    if s.is_finite() { s.clamp(0.25, 4.0) } else { 1.0 }
}

/// The samples of a voice, at the output rate: the clip from `start_frame`, cut at `clip.frames`, again and again while
/// plays are left, resampled by its speed (linear between the recording's frames), then through its two filters and its
/// effects. Everything it holds is made when it is built, on a worker thread. On the audio thread it allocates only what
/// the Vorbis decoder does per packet (the decoding library's own buffers, a packet's worth) and, for a seek backwards
/// (a Seek action), the decoder made again; a long loop's restart takes a decoder made off the thread (`VoiceCtl::spare`)
/// and a source that ends is handed back to the game thread to be dropped (`OutputSource`).
pub struct VoiceSource {
    clip: Arc<Clip>,
    ctl: Arc<VoiceCtl>,
    dec: Frames,
    /// A Tone Generator's loop count (its own play's end; 0 for ever): the decoder made again for a seek back plays it.
    loops: u16,
    /// The next frame of the recording to hand out, and the decoder's own position (they differ while the loop region
    /// plays from memory).
    frame: u64,
    dec_at: u64,
    /// The loop region's samples (decoded when built, for a region up to `LOOP_CACHE_S`), and whether it plays from them
    /// now.
    looped: Vec<f32>,
    from_cache: bool,
    plays_left: Option<u32>,
    /// Where a play ends and where the next starts (the loop region, or the whole recording).
    end: u64,
    restart: u64,
    /// The two recording frames the output lies between, and where between (0 to 1).
    cur: Vec<f32>,
    nxt: Vec<f32>,
    phase: f64,
    /// The block made last (`BLOCK` frames a channel, the channels one after another: a mono voice stays one channel until
    /// it is mixed), its frames, and the sample the iterator hands out next.
    buf: Vec<f32>,
    made: usize,
    pos: usize,
    speed: SpeedRamp,
    filters: [Filter; 2],
    /// The effects (room for `MAX_STAGES`, `stages_n` of them in use), the table's sequence last read and a scratch copy.
    stages: Vec<Stage>,
    stages_n: usize,
    fx_seen: u32,
    fx_read: Box<[FxNow; MAX_STAGES]>,
    /// The level now and where its ramp goes (over one step).
    level: f32,
    level_to: f32,
    level_step: f32,
    /// Where it sits (None: it plays through the matrix its update gave, `VoiceCtl::matrix`).
    placed: Option<Placed>,
    /// The last play is over: nothing more to hand out.
    over: bool,
    /// Built and handed over: skips from here on are the audio thread's (`Meter::skipped`).
    built: bool,
}

impl VoiceSource {
    fn new(clip: Arc<Clip>, ctl: Arc<VoiceCtl>, start_frame: u64, plays: Option<u32>, region: Option<(u64, u64)>) -> VoiceSource {
        // (A Tone Generator loops itself, as the plug-in plays its loop count: the source plays it once, to its own end.)
        let (loops, plays) = match clip.source {
            ClipSource::Tone(..) => (plays.map_or(0, |n| n.clamp(1, u32::from(u16::MAX)) as u16), Some(1)),
            ClipSource::Recorded(_) => (1, plays),
        };
        let dec = Frames::of(&clip, loops);
        // (A region that starts past the clip, or ends before it starts, is no region: the whole recording loops.)
        let (restart, end) = region.map(|(a, b)| (a, b.min(clip.frames))).filter(|(a, b)| a < b).unwrap_or((0, clip.frames));
        let ch = usize::from(clip.channels.max(1));
        let speed = finite_speed(f32::from_bits(ctl.speed.load(Ordering::Relaxed)));
        let level = f32::from_bits(ctl.level.load(Ordering::Relaxed));
        let level = if level.is_finite() { level } else { 0.0 };
        let placed = ctl.placement.clone().map(|p| Placed::new(p, &ctl, ch));
        let [lp, hp] = filter_targets(&ctl, placed.as_ref());
        let filters = [Filter::new(false, lp, clip.channels), Filter::new(true, hp, clip.channels)];
        let stages = (0..MAX_STAGES).map(|_| Stage::new(ch)).collect();
        let mut s = VoiceSource {
            clip,
            ctl,
            dec,
            loops,
            frame: 0,
            dec_at: 0,
            looped: Vec::new(),
            from_cache: false,
            plays_left: plays,
            end,
            restart,
            cur: vec![0.0; ch],
            nxt: vec![0.0; ch],
            phase: 0.0,
            buf: vec![0.0; ch * BLOCK],
            made: 0,
            pos: 0,
            speed: SpeedRamp { now: speed, from: speed, to: speed, step: RAMP_STEPS },
            filters,
            stages,
            stages_n: 0,
            fx_seen: u32::MAX,
            fx_read: Box::new([FxNow::Off; MAX_STAGES]),
            level,
            level_to: level,
            level_step: 0.0,
            placed,
            over: false,
            built: false,
        };
        s.read_fx();
        s.cache_loop();
        s.skip_to(start_frame.min(s.clip.frames.saturating_sub(1)));
        if s.long_loop() {
            let spare = spare_decoder(&s.clip, s.restart);
            if let Ok(mut slot) = s.ctl.spare.lock() {
                *slot = Some(spare);
            }
        }
        let mut first = std::mem::take(&mut s.cur);
        s.over = !s.read_frame(&mut first);
        s.cur = first;
        let mut second = std::mem::take(&mut s.nxt);
        if !s.over && !s.read_frame(&mut second) {
            second.iter_mut().for_each(|x| *x = 0.0);
        }
        s.nxt = second;
        s.built = true;
        s
    }

    /// The loop region decoded into memory, for a voice that loops a region up to `LOOP_CACHE_S` (done when it is built,
    /// on the worker thread). The decoder is left at the region's end.
    fn cache_loop(&mut self) {
        let looping = self.plays_left != Some(1);
        let len = self.end - self.restart;
        if !looping || len as f64 > f64::from(self.clip.rate) * LOOP_CACHE_S {
            return;
        }
        let ch = usize::from(self.clip.channels.max(1));
        let mut buf = Vec::with_capacity(len as usize * ch);
        self.skip_to(self.restart);
        'frames: while self.dec_at < self.end {
            for _ in 0..ch {
                match self.dec.next() {
                    Some(x) => buf.push(x),
                    None => break 'frames,
                }
            }
            self.dec_at += 1;
        }
        if buf.len() == len as usize * ch {
            self.looped = buf;
        }
        self.frame = self.dec_at;
    }

    /// It loops from the decoder, its region not kept in memory: each restart takes a spare decoder.
    fn long_loop(&self) -> bool {
        self.plays_left != Some(1) && self.looped.is_empty()
    }

    /// A long loop's restart: the spare decoder taken if it is there (the one put down goes to the game thread to drop, or
    /// is dropped here if its slot is still full); else the decoder made again here (`skip_to`, counted as a skip).
    fn restart_loop(&mut self) {
        let spare = self.ctl.spare.try_lock().ok().and_then(|mut s| s.take());
        let Some(dec) = spare else {
            self.skip_to(self.restart);
            return;
        };
        let old = std::mem::replace(&mut self.dec, dec);
        match self.ctl.retired.try_lock() {
            Ok(mut slot) if slot.is_none() => *slot = Some(old),
            _ => {
                self.ctl.meter.dropped_here.fetch_add(1, Ordering::Relaxed);
                drop(old);
            }
        }
        self.dec_at = self.restart;
        self.frame = self.restart;
        self.from_cache = false;
        self.ctl.wants_spare.store(true, Ordering::Release);
    }

    /// The decoder back to the clip's start and on to `frame` (decoded and dropped: exact to the sample).
    fn skip_to(&mut self, frame: u64) {
        let started = std::time::Instant::now();
        let from = self.dec_at;
        if frame < self.dec_at {
            self.dec = Frames::of(&self.clip, self.loops);
            self.dec_at = 0;
        }
        let ch = u64::from(self.clip.channels);
        'frames: while self.dec_at < frame {
            for _ in 0..ch {
                if self.dec.next().is_none() {
                    self.dec_at = self.clip.frames;
                    break 'frames;
                }
            }
            self.dec_at += 1;
        }
        self.frame = self.dec_at;
        self.from_cache = false;
        if !self.built {
            return;
        }
        let m = &self.ctl.meter;
        m.skipped.fetch_add(self.dec_at.saturating_sub(from.min(self.dec_at)), Ordering::Relaxed);
        m.longest_skip_us.fetch_max(started.elapsed().as_micros() as u64, Ordering::Relaxed);
    }

    /// The recording's next frame into `buf` (a seek asked first; at a play's end the loop's start, or false once the
    /// last play is over). A decoder that ends inside a frame leaves the rest silent and ends the play.
    fn read_frame(&mut self, buf: &mut [f32]) -> bool {
        let seek = self.ctl.seek.swap(NO_SEEK, Ordering::Relaxed);
        if seek != NO_SEEK {
            self.skip_to(seek.min(self.clip.frames.saturating_sub(1)));
        }
        // The end of a play: the last one plays the recording out, the others go back to the loop's start.
        let last = matches!(self.plays_left, Some(n) if n <= 1);
        if self.frame >= if last { self.clip.frames } else { self.end } {
            match self.plays_left {
                Some(n) if n <= 1 => return false,
                Some(n) => self.plays_left = Some(n - 1),
                None => {}
            }
            if !self.looped.is_empty() {
                self.frame = self.restart;
                self.from_cache = true;
            } else {
                self.restart_loop();
                if self.frame >= self.clip.frames {
                    // (The loop's start lies past what the decoder holds: nothing left to loop.)
                    return false;
                }
            }
        }
        if self.from_cache || (!self.looped.is_empty() && (self.restart..self.end).contains(&self.frame) && self.frame != self.dec_at) {
            let i = (self.frame.saturating_sub(self.restart) as usize).saturating_mul(buf.len());
            if let Some(s) = self.looped.get(i..i + buf.len()).filter(|_| self.frame >= self.restart && self.frame < self.end) {
                buf.copy_from_slice(s);
                self.frame += 1;
                self.from_cache = true;
                return true;
            }
            // (Past the region, the last play's tail: the decoder goes on from where the frame is.)
            if self.dec_at != self.frame {
                self.skip_to(self.frame);
            }
            self.from_cache = false;
        }
        let mut ended = false;
        for x in buf.iter_mut() {
            *x = if ended { 0.0 } else { self.dec.next().unwrap_or_else(|| {
                ended = true;
                0.0
            }) };
        }
        // (A Tone Generator ends on a frame's edge, its play over: no frame of silence after it.)
        if ended && matches!(self.dec, Frames::Tone(..)) {
            return false;
        }
        self.frame = if ended { self.clip.frames } else { self.frame + 1 };
        self.dec_at = self.frame;
        true
    }

    /// The effects' table read if it changed: each stage given its values (a band's section redesigned where its values
    /// changed, a distortion's taken at its next buffer). A voice of the sub-mix runs only those before the compressor.
    fn read_fx(&mut self) {
        if let Some(n) = self.ctl.fx.read(&mut self.fx_seen, &mut self.fx_read) {
            let n = n.min(self.ctl.voice_stages);
            for (stage, f) in self.stages.iter_mut().zip(self.fx_read.iter()).take(n) {
                stage.set(*f);
            }
            self.stages_n = n;
        }
    }

    /// A ramp step's controls taken (at each block's start: the speed, the place, the filter values and the effects step
    /// on, the level's ramp to the latest set over the block).
    fn step_controls(&mut self) {
        self.speed.tick(f32::from_bits(self.ctl.speed.load(Ordering::Relaxed)));
        if let Some(p) = &mut self.placed {
            p.step(&self.ctl, self.cur.len());
        }
        for (f, t) in self.filters.iter_mut().zip(filter_targets(&self.ctl, self.placed.as_ref())) {
            f.tick(t);
        }
        self.read_fx();
        let to = f32::from_bits(self.ctl.level.load(Ordering::Relaxed));
        if to.is_finite() {
            self.level = self.level_to;
            self.level_to = to.clamp(0.0, MOST_VOLUME);
            self.level_step = (self.level_to - self.level) / RAMP_FRAMES as f32;
        }
    }

    /// The recording's frame pair moved on until the output's position lies between them (the end of the last play sets
    /// `over`; the frame then made is the last).
    fn advance(&mut self) {
        while self.phase >= 1.0 {
            std::mem::swap(&mut self.cur, &mut self.nxt);
            let mut next = std::mem::take(&mut self.nxt);
            if !self.read_frame(&mut next) {
                self.over = true;
                next.iter_mut().for_each(|x| *x = 0.0);
            }
            self.nxt = next;
            self.phase -= 1.0;
            if self.over {
                self.phase = 0.0;
                break;
            }
        }
    }

    /// The next block into `self.buf`: its frame count, `BLOCK` while the voice plays, fewer in the block where it ends,
    /// then 0. One block is one ramp step: the controls are taken at its start, the recording is resampled into it (linear
    /// between its frames), then each filter and each effect runs over the whole block in turn, the level last, frame by
    /// frame (each sample gets the arithmetic the frame-at-a-time chain gave it, in the same order, so the same bits:
    /// `blocks_sound_as_frames_did`). The guard acts at the block's end: a bad sample is 0 and the chain starts again from
    /// rest for the next block.
    fn make_block(&mut self) -> usize {
        if self.over {
            return 0;
        }
        self.step_controls();
        let ch = self.cur.len();
        let inc = f64::from(self.clip.rate) / f64::from(OUTPUT_RATE) * f64::from(self.speed.now);
        let gain = self.ctl.media_gain;
        let mut n = 0;
        while n < BLOCK && !self.over {
            self.advance();
            let k = self.phase as f32;
            for (c, (a, b)) in self.cur.iter().zip(&self.nxt).enumerate() {
                self.buf[c * BLOCK + n] = a + (b - a) * k;
            }
            self.phase += inc;
            n += 1;
        }
        for f in &mut self.filters {
            f.run_block(&mut self.buf, n);
        }
        for stage in &mut self.stages[..self.stages_n] {
            stage.run_block(&mut self.buf, ch, n);
            let unbuilt = stage.take_unbuilt();
            if unbuilt > 0 {
                self.ctl.meter.clip_unbuilt.fetch_add(unbuilt, Ordering::Relaxed);
            }
        }
        let mut bad = false;
        // (The level, and the recording's own gain with it: Elite's make-up gain, after the effects.)
        for i in 0..n {
            self.level += self.level_step;
            for c in 0..ch {
                let y = &mut self.buf[c * BLOCK + i];
                *y = if y.is_finite() && y.abs() <= filter::CHAIN_BOUND { *y * self.level * gain } else {
                    bad = true;
                    0.0
                };
            }
        }
        if bad {
            self.not_finite();
        }
        self.ctl.meter.made.fetch_add(n as u64, Ordering::Relaxed);
        self.ctl.made.fetch_add(n as u64, Ordering::Relaxed);
        n
    }

    /// The guard of the last stage: a block with a sample that is not finite or beyond `filter::CHAIN_BOUND` has it as 0,
    /// the voice's filters and effects start again from rest, and it is counted (the values in force at the first are kept
    /// for the game thread's log line).
    #[cold]
    fn not_finite(&mut self) {
        self.filters.iter_mut().for_each(Filter::clear);
        self.stages.iter_mut().for_each(Stage::clear);
        self.ctl.meter.bad_blocks.fetch_add(1, Ordering::Relaxed);
        if self.ctl.bad_blocks.fetch_add(1, Ordering::Relaxed) == 0 {
            let now = [self.filters[0].now, self.filters[1].now, self.speed.now];
            for (a, v) in self.ctl.first_bad.iter().zip(now) {
                a.store(v.to_bits(), Ordering::Relaxed);
            }
        }
    }
}

/// A voice alone as a source of its own (its samples interleaved, at the output rate): what the tests pull.
impl Iterator for VoiceSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let ch = self.cur.len().max(1);
        if self.pos >= self.made * ch {
            self.made = self.make_block();
            self.pos = 0;
            if self.made == 0 {
                return None;
            }
        }
        let (i, c) = (self.pos / ch, self.pos % ch);
        self.pos += 1;
        Some(self.buf[c * BLOCK + i])
    }
}

impl Source for VoiceSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        ChannelCount::new(self.clip.channels.max(1)).unwrap_or(ChannelCount::MIN)
    }

    /// Always the output rate: the speed is applied here, so the player converts nothing for it.
    fn sample_rate(&self) -> SampleRate {
        SampleRate::new(OUTPUT_RATE as u32).unwrap_or(SampleRate::MIN)
    }

    fn total_duration(&self) -> Option<std::time::Duration> {
        None
    }
}

/// A voice ready for the output: its source and its controls.
pub struct Ready {
    src: VoiceSource,
    ctl: Arc<VoiceCtl>,
}

/// What the output hands back to the game thread to drop: voices that ended (a decoder and up to a megabyte of loop
/// region each) and the batches' emptied lists. The room is made with it; the game thread empties it every frame.
#[derive(Default)]
pub struct Returned {
    voices: Vec<Ready>,
    batches: Vec<Vec<Ready>>,
}

impl Returned {
    fn with_room() -> Returned {
        Returned { voices: Vec::with_capacity(MAX_ACTIVE), batches: Vec::with_capacity(MAX_ACTIVE) }
    }
}

/// A batch of starts as the output receives it: its sequence number (from 1, in the order asked for) and its voices.
type BatchMsg = (u64, Vec<Ready>);

/// The sub-mix ([`se_core::elite_sound::SUBMIX_BUS`], T5d-9) inside the output: its voices summed in its 12 channels
/// (`mix_rows`), each after its own filters, the effects before the compressor and its gain up to the compressor; the
/// compressor on that sum (Elite's own, `se_core::elite_sound::compressor`); the sum folded to stereo by Elite's down-mix
/// table; the effects after the compressor on the stereo (each linear and the same on every channel, so folding first is
/// exact: the bank refuses any other); the gain after the compressor (the bus volumes above it and the game's volume),
/// ramped as a voice's level; added to the output's sum before the master's plug-in. Made with the output, from rest; it
/// allocates nothing on the audio thread.
struct BusMix {
    ctl: Arc<BusCtl>,
    comp: Compressor,
    /// The parameters it was made with (Process LFE and Channel Link stay these), and the slot on.
    init: CompressorNow,
    on: bool,
    params_seen: u32,
    /// This block's sum (`CHANNELS` channels, `BLOCK` apart) and its stereo fold (two channels, `BLOCK` apart).
    sum: Vec<f32>,
    folded: Vec<f32>,
    /// The down-mix's coefficients (`DOWN_MIX_L`, `DOWN_MIX_R` in `f32`).
    fold: [[f32; 11]; 2],
    stages: Vec<Stage>,
    stages_n: usize,
    fx_seen: u32,
    fx_read: Box<[FxNow; MAX_STAGES]>,
    level: f32,
    level_to: f32,
    level_step: f32,
    /// A voice has mixed into it since the output began (until then nothing runs).
    live: bool,
    /// The compressor's counts last added to the meter.
    told: CompressorCounts,
    /// Tests: the compressor's gain held at 1 (the sub-mix's other stages alone, against the voices mixed straight).
    #[cfg(test)]
    unity: bool,
}

impl BusMix {
    fn new(comp: &Compressor, init: CompressorNow, ctl: Arc<BusCtl>) -> BusMix {
        let mut comp = comp.clone();
        comp.reset();
        let told = comp.counts();
        let level = f32::from_bits(ctl.gain.load(Ordering::Relaxed));
        let level = if level.is_finite() { level.clamp(0.0, MOST_VOLUME) } else { 0.0 };
        BusMix {
            ctl,
            comp,
            init,
            on: true,
            params_seen: u32::MAX,
            sum: vec![0.0; compressor::CHANNELS * BLOCK],
            folded: vec![0.0; 2 * BLOCK],
            fold: [DOWN_MIX_L.map(|k| k as f32), DOWN_MIX_R.map(|k| k as f32)],
            stages: (0..MAX_STAGES).map(|_| Stage::new(2)).collect(),
            stages_n: 0,
            fx_seen: u32::MAX,
            fx_read: Box::new([FxNow::Off; MAX_STAGES]),
            level,
            level_to: level,
            level_step: 0.0,
            live: false,
            told,
            #[cfg(test)]
            unity: false,
        }
    }

    /// One block, once its voices are in `sum`: the controls taken (the compressor's parameters for its next buffer, the
    /// effects after it, the gain's ramp to the latest), the compressor, the fold, the effects, the gain frame by frame;
    /// added to the output's stereo `mix`; `sum` cleared. A sample at the end not finite, or beyond `filter::CHAIN_BOUND`, is
    /// 0 and the effects start from rest (counted with the voices' guard). Until a voice has mixed into it, only the
    /// controls are taken, the gain held at the latest (its first block starts there, as a new voice starts at its level).
    fn mix_into(&mut self, mix: &mut [f32; 2 * BLOCK], meter: &Meter) {
        if let Some((p, on)) = self.ctl.read_params(&mut self.params_seen, self.init) {
            self.comp.set(p);
            self.on = on;
        }
        if let Some(n) = self.ctl.fx.read(&mut self.fx_seen, &mut self.fx_read) {
            for (stage, f) in self.stages.iter_mut().zip(self.fx_read.iter()).take(n) {
                stage.set(*f);
            }
            self.stages_n = n;
        }
        let to = f32::from_bits(self.ctl.gain.load(Ordering::Relaxed));
        if to.is_finite() {
            self.level = if self.live { self.level_to } else { to.clamp(0.0, MOST_VOLUME) };
            self.level_to = to.clamp(0.0, MOST_VOLUME);
            self.level_step = (self.level_to - self.level) / RAMP_FRAMES as f32;
        }
        if !self.live {
            return;
        }
        #[cfg(test)]
        let run = self.on && !self.unity;
        #[cfg(not(test))]
        let run = self.on;
        if run {
            self.comp.process(&mut self.sum, BLOCK, BLOCK);
        }
        for i in 0..BLOCK {
            let (mut l, mut r) = (0.0f32, 0.0f32);
            for c in 0..compressor::LFE {
                let x = self.sum[c * BLOCK + i];
                l += x * self.fold[0][c];
                r += x * self.fold[1][c];
            }
            self.folded[i] = l;
            self.folded[BLOCK + i] = r;
        }
        for stage in &mut self.stages[..self.stages_n] {
            stage.run_block(&mut self.folded, 2, BLOCK);
            let unbuilt = stage.take_unbuilt();
            if unbuilt > 0 {
                meter.clip_unbuilt.fetch_add(unbuilt, Ordering::Relaxed);
            }
        }
        let mut bad = false;
        for (i, f) in mix.chunks_exact_mut(2).enumerate() {
            self.level += self.level_step;
            for (c, m) in f.iter_mut().enumerate() {
                let y = self.folded[c * BLOCK + i];
                if y.is_finite() && y.abs() <= filter::CHAIN_BOUND {
                    *m += y * self.level;
                } else {
                    bad = true;
                }
            }
        }
        if bad {
            self.stages.iter_mut().for_each(Stage::clear);
            meter.bad_blocks.fetch_add(1, Ordering::Relaxed);
        }
        self.sum.fill(0.0);
        let now = self.comp.counts();
        for (a, d) in [(&meter.bus_frames, now.frames - self.told.frames), (&meter.bus_reduced, now.reduced - self.told.reduced), (&meter.bus_guarded, now.guarded - self.told.guarded)] {
            if d > 0 {
                a.fetch_add(d, Ordering::Relaxed);
            }
        }
        if now.least_gain < self.told.least_gain {
            meter.bus_least.fetch_min(now.least_gain.to_bits(), Ordering::Relaxed);
        }
        self.told = now;
    }
}

/// A voice's first `n` frames (`ch` channels, `BLOCK` apart in `b`) added to the sub-mix's channels (`BLOCK` apart in
/// `sum`) through its 12-channel gains, each ramped frame by frame from the last block's to this one's over a ramp step as
/// `mix_through` ramps a matrix (the same at both ends for a voice not placed: the ramp adds exactly 0). The LFE gets
/// nothing (no gain reaches it) and a channel the voice gives nothing is skipped.
fn mix_rows(sum: &mut [f32], b: &[f32], ch: usize, n: usize, from: &Rows, to: &Rows) {
    for c in 0..compressor::LFE {
        for k in 0..ch.min(2) {
            let (g, h) = (from[k][c], to[k][c]);
            if g == 0.0 && h == 0.0 {
                continue;
            }
            let d = (h - g) / RAMP_FRAMES as f32;
            for (i, (o, x)) in sum[c * BLOCK..c * BLOCK + n].iter_mut().zip(&b[k * BLOCK..k * BLOCK + n]).enumerate() {
                *o += x * (g + d * (i + 1) as f32);
            }
        }
    }
}

/// The ship's output: every built voice mixed at the output rate into two channels, a block (`BLOCK` frames) at a time.
/// Batches of voices arrive whole through `rx` and start together at a block's first frame, and the voices stopped with
/// them (`VoiceCtl::stop_with`) end there. On the audio thread it allocates nothing of its own (its lists' room is made
/// with it), never blocks (`try_recv`, `try_lock`), and drops nothing it can hand back: what ends waits in `held` and goes
/// to `returned` when its lock is free (a full list drops the rest here, counted in `Meter::dropped_here`). The channel
/// itself frees a block of its own every 31 batches received (the standard library's list channel).
pub struct OutputSource {
    rx: Receiver<BatchMsg>,
    active: Vec<Ready>,
    held: Returned,
    returned: Arc<Mutex<Returned>>,
    /// The block being handed out, its frames' two channels interleaved, and the next sample of it.
    mix: [f32; 2 * BLOCK],
    pos: usize,
    /// The newest batch begun.
    begun: u64,
    meter: Arc<Meter>,
    /// The master's plug-in on the sum (None: the data holds none, or it is bypassed).
    master: Option<Box<MasterChain>>,
    /// The sub-mix (None: the data holds none).
    bus: Option<Box<BusMix>>,
}

impl OutputSource {
    fn new(rx: Receiver<BatchMsg>, meter: Arc<Meter>, returned: Arc<Mutex<Returned>>) -> OutputSource {
        OutputSource { rx, active: Vec::with_capacity(MAX_ACTIVE), held: Returned::with_room(), returned, mix: [0.0; 2 * BLOCK], pos: 2 * BLOCK, begun: 0, meter, master: None, bus: None }
    }

    /// The output with the sub-mix (its compressor from rest, its controls `ctl`).
    fn with_bus(mut self, bus: Option<&SubmixTemplate>) -> OutputSource {
        self.bus = bus.map(|b| Box::new(BusMix::new(&b.comp, b.init, b.ctl.clone())));
        self
    }

    /// The output with the master's plug-in on its sum (made from rest).
    fn mastered(mut self, master: Option<MasterChain>) -> OutputSource {
        self.master = master.map(|mut m| {
            m.reset();
            Box::new(m)
        });
        self
    }

    /// A voice that ended, or a spent batch list, kept to hand back (dropped here only if the room is full).
    fn hold_voice(&mut self, r: Ready) {
        if self.held.voices.len() < self.held.voices.capacity() {
            self.held.voices.push(r);
        } else {
            self.meter.dropped_here.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn hold_batch(&mut self, b: Vec<Ready>) {
        if self.held.batches.len() < self.held.batches.capacity() {
            self.held.batches.push(b);
        } else {
            self.meter.dropped_here.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// What is held handed to the game thread, as much as its room takes, if its lock is free now.
    fn hand_back(&mut self) {
        if self.held.voices.is_empty() && self.held.batches.is_empty() {
            return;
        }
        let Ok(mut r) = self.returned.try_lock() else { return };
        while r.voices.len() < r.voices.capacity() {
            let Some(v) = self.held.voices.pop() else { break };
            r.voices.push(v);
        }
        while r.batches.len() < r.batches.capacity() {
            let Some(b) = self.held.batches.pop() else { break };
            r.batches.push(b);
        }
    }

    /// One output block: the batches that arrived join first (all of a batch at its first frame), then every voice adds its
    /// block through its matrix (`mix_through`), or a voice of the sub-mix into the sub-mix (`mix_rows`), which then joins
    /// the sum (`BusMix::mix_into`); a voice stopped (at once, or with a
    /// batch now begun) or over is held to be handed back. Each frame whose mix passes the limiter's threshold is counted;
    /// then the sum goes through the master's plug-in, its counts added to the meter's.
    fn mix_block(&mut self) {
        while let Ok((seq, mut batch)) = self.rx.try_recv() {
            self.begun = self.begun.max(seq);
            while let Some(r) = batch.pop() {
                if r.ctl.stop.load(Ordering::Relaxed) {
                    self.hold_voice(r);
                } else if self.active.len() < MAX_ACTIVE {
                    self.active.push(r);
                } else {
                    self.meter.refused.fetch_add(1, Ordering::Relaxed);
                    self.hold_voice(r);
                }
            }
            self.hold_batch(batch);
        }
        self.mix.fill(0.0);
        let mut i = 0;
        while i < self.active.len() {
            let r = &mut self.active[i];
            let with = r.ctl.stop_with.load(Ordering::Relaxed);
            let stopped = r.ctl.stop.load(Ordering::Relaxed) || (with != 0 && with <= self.begun);
            let n = if stopped { 0 } else { r.src.make_block() };
            let (b, ch) = (&r.src.buf, r.src.cur.len());
            match (r.ctl.bus, &mut self.bus) {
                (Some(rows), Some(bus)) => {
                    let (from, to) = r.src.placed.as_ref().and_then(|p| p.rows).unwrap_or((rows, rows));
                    mix_rows(&mut bus.sum, b, ch, n, &from, &to);
                    bus.live = true;
                }
                // (A voice of the sub-mix in an output without one, never made so: straight through its matrix.)
                _ => {
                    let (from, to) = r.src.placed.as_ref().map_or((r.ctl.matrix, r.ctl.matrix), |p| (p.from, p.now.matrix));
                    mix_through(&mut self.mix, b, ch, n, from, to);
                }
            }
            if n < BLOCK {
                let done = self.active.swap_remove(i);
                self.hold_voice(done);
                continue;
            }
            i += 1;
        }
        if let Some(bus) = &mut self.bus {
            bus.mix_into(&mut self.mix, &self.meter);
        }
        let limit = f32::from_bits(self.meter.limit.load(Ordering::Relaxed));
        let over = self.mix.chunks_exact(2).filter(|f| f[0].abs() > limit || f[1].abs() > limit).count();
        if over > 0 {
            self.meter.over_limit.fetch_add(over as u64, Ordering::Relaxed);
        }
        if let Some(m) = &mut self.master {
            let was = m.counts();
            m.process(&mut self.mix);
            let now = m.counts();
            let me = &self.meter;
            for (a, d) in [
                (&me.master_frames, now.frames - was.frames),
                (&me.master_compressed, now.compressed - was.compressed),
                (&me.master_limited, now.limited - was.limited),
                (&me.master_guarded, now.guarded - was.guarded),
            ] {
                if d > 0 {
                    a.fetch_add(d, Ordering::Relaxed);
                }
            }
            for ((a, g), w) in me.master_least.iter().zip(now.least_gain).zip(was.least_gain) {
                if g < w {
                    a.fetch_min(g.to_bits(), Ordering::Relaxed);
                }
            }
        }
        self.pos = 0;
        self.hand_back();
    }
}

/// A voice's first `n` frames (`ch` channels, `BLOCK` apart in `b`) added to the stereo mix through its matrix (`[input
/// channel][output channel]`), each gain ramped frame by frame from the last block's matrix to this one's over a ramp step,
/// so a moving emitter or a turning head never steps a gain (a voice not placed has the same matrix at both ends: the ramp
/// adds exactly 0, the same bits as a fixed gain).
fn mix_through(mix: &mut [f32; 2 * BLOCK], b: &[f32], ch: usize, n: usize, from: [[f32; 2]; 2], to: [[f32; 2]; 2]) {
    let d = |c: usize, o: usize| (to[c][o] - from[c][o]) / RAMP_FRAMES as f32;
    let (d00, d01, d10, d11) = (d(0, 0), d(0, 1), d(1, 0), d(1, 1));
    for (i, f) in mix.chunks_exact_mut(2).take(n).enumerate() {
        let k = (i + 1) as f32;
        let l = b[i];
        f[0] += l * (from[0][0] + d00 * k);
        f[1] += l * (from[0][1] + d01 * k);
        if ch > 1 {
            let r = b[BLOCK + i];
            f[0] += r * (from[1][0] + d10 * k);
            f[1] += r * (from[1][1] + d11 * k);
        }
    }
}

impl Iterator for OutputSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.pos == self.mix.len() {
            self.mix_block();
        }
        let s = self.mix[self.pos];
        self.pos += 1;
        Some(s)
    }
}

impl Source for OutputSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        ChannelCount::new(2).unwrap_or(ChannelCount::MIN)
    }

    /// The output rate: every voice is resampled to it by its own source, so the player converts nothing.
    fn sample_rate(&self) -> SampleRate {
        SampleRate::new(OUTPUT_RATE as u32).unwrap_or(SampleRate::MIN)
    }

    fn total_duration(&self) -> Option<std::time::Duration> {
        None
    }
}

/// The ship's output as a Bevy audio asset: the source made with it, taken by the first `decoder` call.
#[derive(Asset, TypePath, Clone)]
pub struct ShipOutput {
    ready: Arc<Mutex<Option<OutputSource>>>,
}

impl Decodable for ShipOutput {
    type Decoder = OutputSource;

    fn decoder(&self) -> OutputSource {
        self.ready.lock().ok().and_then(|mut r| r.take()).unwrap_or_else(|| OutputSource::new(channel().1, Arc::new(Meter::new()), Arc::default()))
    }
}

/// Where a voice's start puts it: the frame, how many plays (None: for ever) and the looped region.
fn start_of(u: &VoiceUpdate, rate: u32) -> Option<(u64, Option<u32>, Option<(u64, u64)>)> {
    let start = u.start?;
    let plays = if start.looping { start.loop_count } else { Some(1) };
    let frame = (f64::from(start.offset.max(0.0)) * f64::from(rate)) as u64;
    Some((frame, plays, if start.looping { start.loop_region } else { None }))
}

/// Where a voice's loop restarts (frames): its region's start, as `VoiceSource::new` takes the region.
fn loop_restart(region: Option<(u64, u64)>, frames: u64) -> u64 {
    region.map(|(a, b)| (a, b.min(frames))).filter(|(a, b)| a < b).map_or(0, |(a, _)| a)
}

/// The output's entity.
#[derive(Component)]
pub struct ShipVoice;

/// The voices built or being built (the mixer's id to their controls and recording), this frame's starts, the batches on
/// worker threads and the output.
pub struct Voices {
    playing: HashMap<u32, Playing>,
    queued: Vec<Queued>,
    /// Voices stopped in this mixer step (or gone virtual, or replaced): they end with this step's starts if it has any,
    /// else at once (`start_queued`).
    stopping: Vec<Arc<VoiceCtl>>,
    /// Voices stopped with a batch not yet handed to the output: its sequence number and when (`settle_stops`). They stay
    /// here until the batch goes (the output then ends them where it begins), so a stop of everything meanwhile reaches
    /// them too (`stop_all`); one whose batch is not handed over within `STOP_WAIT_S` stops at once (`expire_stops`).
    waiting: Vec<(u64, Arc<VoiceCtl>, std::time::Instant)>,
    building: VecDeque<Batch>,
    /// The next batch's sequence number.
    next_batch: u64,
    output: Option<(Entity, Sender<BatchMsg>)>,
    meter: Arc<Meter>,
    /// What the output hands back, taken here every frame by swapping in `spare` (emptied, its room kept: nothing is
    /// allocated for it frame to frame).
    returned: Arc<Mutex<Returned>>,
    spare: Returned,
    /// Voices whose long loop asked for a spare decoder, being made on worker threads.
    spares: Vec<std::thread::JoinHandle<()>>,
    /// The output stopped: its entity, despawned `RETIRE_S` later (the output hands back what ends every frame, so by then
    /// its voices are back here to be dropped).
    retiring: Option<(Entity, std::time::Instant)>,
    /// The master's plug-in each new output runs on its sum (made once, from the data), and the frames through it when its
    /// counts were last logged.
    master: Option<MasterChain>,
    master_told: u64,
    /// The sub-mix each new output makes (None: the data holds none), what was last written to its controls, and the
    /// frames through its compressor when its counts were last logged.
    bus: Option<SubmixTemplate>,
    bus_written: Option<(CompressorNow, bool)>,
    bus_fx: Vec<FxNow>,
    bus_told: u64,
}

/// The sub-mix as each new output makes it: its compressor as Init made it from the data's parameters (reset in each new
/// output), those parameters, and the controls the game writes each frame.
struct SubmixTemplate {
    comp: Compressor,
    init: CompressorNow,
    ctl: Arc<BusCtl>,
}

impl Default for Voices {
    fn default() -> Self {
        Voices {
            playing: HashMap::new(),
            queued: Vec::new(),
            stopping: Vec::new(),
            waiting: Vec::new(),
            building: VecDeque::new(),
            next_batch: 1,
            output: None,
            meter: Arc::new(Meter::new()),
            returned: Arc::new(Mutex::new(Returned::with_room())),
            spare: Returned::with_room(),
            spares: Vec::new(),
            retiring: None,
            master: None,
            master_told: 0,
            bus: None,
            bus_written: None,
            bus_fx: Vec::new(),
            bus_told: 0,
        }
    }
}

/// The master's counts are logged at most this often (frames of output: 30 s), and when the sound stops.
const MASTER_TELL_FRAMES: u64 = 30 * OUTPUT_RATE as u64;

/// How long a stopped output is kept for its voices to come back before it is despawned.
const RETIRE_S: f64 = 0.5;
/// The longest a stop waits for the batch it is to meet (ours: about ten times the slowest hand-over measured, 28 ms in
/// T5d-4's acceptance run); past it the voice stops at once, so a build that never returns holds no stop for ever.
const STOP_WAIT_S: f64 = 0.25;

struct Playing {
    ctl: Arc<VoiceCtl>,
    clip: Arc<Clip>,
    /// The effects last written (the table is written only when they change).
    fx: Vec<FxNow>,
    /// The guard's lines already logged for this voice: an update not finite, a sample not finite.
    told_update: bool,
    told_sample: bool,
    /// The voice's frame count at the last `meter`.
    made_seen: u64,
    /// Where its loop restarts (frames), for a spare decoder.
    restart: u64,
}

/// A start waiting for `start_queued`.
struct Queued {
    voice: u32,
    clip: Arc<Clip>,
    ctl: Arc<VoiceCtl>,
    start_frame: u64,
    plays: Option<u32>,
    region: Option<(u64, u64)>,
}

/// One frame's starts on worker threads: its sequence number, the threads, when asked, and how many.
struct Batch {
    seq: u64,
    parts: Vec<std::thread::JoinHandle<Vec<Option<Ready>>>>,
    asked: std::time::Instant,
    count: usize,
}

/// A voice's speed (a pitch that is not finite gives NaN: the callers drop it).
fn speed(u: &VoiceUpdate) -> f32 {
    if u.pitch.is_finite() { u.pitch.clamp(0.25, 4.0) } else { f32::NAN }
}

/// A voice's level: the mixer's gain (silent while virtual) times the game's volume; None if it is not finite. A voice of
/// the sub-mix: its gain up to the compressor alone (the rest, the game's volume with it, is the sub-mix's).
fn volume(u: &VoiceUpdate, level: f32) -> Option<f32> {
    if u.virtual_voice {
        return Some(0.0);
    }
    let v = u.bus.map_or(u.gain * level, |b| b.gain);
    v.is_finite().then(|| v.clamp(0.0, MOST_VOLUME))
}

/// A decoder at `frame` of the clip (decoded and dropped up to it), made off the audio thread (a recording's: a Tone
/// Generator never loops on a spare).
fn spare_decoder(clip: &Clip, frame: u64) -> Frames {
    let mut dec = Frames::of(clip, 1);
    let samples = frame * u64::from(clip.channels.max(1));
    for _ in 0..samples {
        if dec.next().is_none() {
            break;
        }
    }
    dec
}

/// Builds one voice; a build that panics gives None (that voice is lost, the others of its batch go on).
fn build(q: &Queued) -> Option<Ready> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Ready { src: VoiceSource::new(q.clip.clone(), q.ctl.clone(), q.start_frame, q.plays, q.region), ctl: q.ctl.clone() })).ok()
}

/// What happened to a voice this frame, for the log.
pub enum Event<'a> {
    Started(&'a VoiceUpdate, &'a str),
    Stopped(&'a VoiceUpdate),
    /// Gone virtual: dropped until it is heard again.
    Virtual(&'a VoiceUpdate),
    /// No recording for its source (not shipped or refused).
    Silent(&'a VoiceUpdate),
}

impl Voices {
    /// The voices of a sound whose master bus runs the plug-in 0x00BA0003 (`Mixer::master_suite`; None: none). A block the
    /// chain cannot run (the bank's load refuses those) leaves it out, with a warning.
    pub fn with_master(suite: Option<&MasterSuite>) -> Voices {
        let master = suite.and_then(|s| MasterChain::new(s).map_err(|e| warn!("sidewinder sound: the master's plug-in is left out: {e}")).ok());
        Voices { master, ..Voices::default() }
    }

    /// With the sub-mix (`Mixer::bus_now`; None: the data holds none): its compressor made by Init from the data's
    /// parameters (the bank refuses one Init cannot make: this warning is for a file that slipped past it).
    pub fn with_bus(mut self, now: Option<BusNow>) -> Voices {
        self.bus = now.and_then(|n| match Compressor::new(n.compressor) {
            Ok(comp) => Some(SubmixTemplate { comp, init: n.compressor, ctl: Arc::new(BusCtl::default()) }),
            Err(e) => {
                warn!("sidewinder sound: the sub-mix is left out: its compressor {e}");
                None
            }
        });
        self
    }

    /// The sub-mix's controls for this frame (`Mixer::bus_now`), each written when it changed; `level` maps the mixer's
    /// gain to the output's level, as a voice's (`apply`).
    pub fn set_bus(&mut self, now: Option<&BusNow>, level: f32) {
        if let (Some(t), Some(n)) = (&self.bus, now) {
            t.ctl.update(n, level, &mut self.bus_written, &mut self.bus_fx);
        }
    }

    /// The sub-mix's compressor so far: frames through it, frames it reduced the gain on, the most it reduced (dB under its
    /// gain at rest; 0 if it never did), blocks its guard silenced.
    pub fn bus_counts(&self) -> (u64, u64, f32, u64) {
        let m = &self.meter;
        let least = f32::from_bits(m.bus_least.load(Ordering::Relaxed));
        let most = CompressorCounts { frames: 0, reduced: 0, least_gain: least.min(compressor::rest_gain()), guarded: 0 }.most_db();
        (m.bus_frames.load(Ordering::Relaxed), m.bus_reduced.load(Ordering::Relaxed), most, m.bus_guarded.load(Ordering::Relaxed))
    }

    /// One line of the sub-mix compressor's counts (when they moved on since the last): the answer to whether it acts.
    fn tell_bus(&mut self) {
        let (frames, reduced, most, guarded) = self.bus_counts();
        if self.bus.is_none() || frames == self.bus_told {
            return;
        }
        self.bus_told = frames;
        info!(
            "sidewinder sound: the sub-mix's compressor (bus {}) so far: {frames} frames ({:.1} s), reducing the gain on {reduced} ({:.2} %), by {most:.2} dB at most, {guarded} blocks guarded",
            se_core::elite_sound::SUBMIX_BUS,
            frames as f64 / f64::from(OUTPUT_RATE),
            100.0 * reduced as f64 / frames.max(1) as f64
        );
    }

    pub fn count(&self) -> usize {
        self.playing.len()
    }

    /// The master's plug-in so far: frames through it, frames a compressor band reduced, frames its limiter acted on,
    /// blocks its guard silenced.
    pub fn master_counts(&self) -> [u64; 4] {
        let m = &self.meter;
        [&m.master_frames, &m.master_compressed, &m.master_limited, &m.master_guarded].map(|a| a.load(Ordering::Relaxed))
    }

    /// One line of the master's counts (when they moved on since the last).
    fn tell_master(&mut self) {
        let [frames, compressed, limited, guarded] = self.master_counts();
        if self.master.is_none() || frames == self.master_told {
            return;
        }
        self.master_told = frames;
        let pct = |n: u64| 100.0 * n as f64 / frames.max(1) as f64;
        let least = self.meter.master_least.each_ref().map(|a| f32::from_bits(a.load(Ordering::Relaxed)));
        let most = MasterCounts { least_gain: least, ..MasterCounts::default() }.most_db();
        info!(
            "sidewinder sound: the master's plug-in so far: {frames} frames ({:.1} s), a compressor band reducing by over 0.01 dB on {compressed} ({:.2} %), the bands' largest reductions {:.2} / {:.2} / {:.2} / {:.2} dB, the limiter over its threshold on {limited} ({:.3} %), {guarded} blocks guarded",
            frames as f64 / f64::from(OUTPUT_RATE),
            pct(compressed),
            most[0],
            most[1],
            most[2],
            most[3],
            pct(limited)
        );
    }

    /// Starts queued this frame.
    pub fn queued(&self) -> usize {
        self.queued.len()
    }

    /// Every voice stopped at once (the playing ones, this step's stopped ones and those waiting for their batch): each is
    /// told to stop, so the output hands it back to be dropped here, and the output is despawned `RETIRE_S` later
    /// (`service`); batches still building are dropped when done. A new start meanwhile makes a new output.
    pub fn stop_all(&mut self, commands: &mut Commands) {
        self.tell_master();
        self.tell_bus();
        for ctl in self.playing.values().map(|p| &p.ctl).chain(&self.stopping).chain(self.waiting.iter().map(|w| &w.1)) {
            ctl.stop.store(true, Ordering::Relaxed);
        }
        self.stopping.clear();
        self.waiting.clear();
        if let Some((e, _)) = self.output.take() {
            if let Some((old, _)) = self.retiring.replace((e, std::time::Instant::now())) {
                commands.entity(old).try_despawn();
            }
        }
        self.playing.clear();
        self.queued.clear();
        self.building.clear();
    }

    /// Once a frame, playing or not: what the output handed back dropped here, the spare decoders long loops asked for
    /// made on worker threads (and the ones they put down dropped), a stopped output despawned once its voices are back,
    /// stops that waited too long for their batch acted on.
    pub fn service(&mut self, commands: &mut Commands) {
        self.expire_stops(std::time::Instant::now());
        if self.meter.master_frames.load(Ordering::Relaxed) >= self.master_told + MASTER_TELL_FRAMES {
            self.tell_master();
        }
        if self.meter.bus_frames.load(Ordering::Relaxed) >= self.bus_told + MASTER_TELL_FRAMES {
            self.tell_bus();
        }
        if let Ok(mut r) = self.returned.lock() {
            std::mem::swap(&mut *r, &mut self.spare);
        }
        self.spare.voices.clear();
        self.spare.batches.clear();
        if let Some((e, at)) = self.retiring {
            if at.elapsed().as_secs_f64() > RETIRE_S {
                commands.entity(e).try_despawn();
                self.retiring = None;
            }
        }
        self.spares.retain(|t| !t.is_finished());
        for p in self.playing.values() {
            let retired = p.ctl.retired.try_lock().ok().and_then(|mut r| r.take());
            drop(retired);
            if p.ctl.wants_spare.swap(false, Ordering::AcqRel) {
                let (ctl, clip) = (p.ctl.clone(), p.clip.clone());
                let restart = p.restart;
                self.spares.push(std::thread::spawn(move || {
                    let dec = spare_decoder(&clip, restart);
                    if let Ok(mut s) = ctl.spare.lock() {
                        *s = Some(dec);
                    }
                }));
            }
        }
    }

    /// Frames the master limiter would have acted on so far, and the threshold the output compares with (an output sample:
    /// the limiter's threshold times its output gain and the game's volume).
    pub fn set_limit(&self, limiter: Option<se_core::elite_sound::LimiterNow>, level: f32) {
        let v = limiter.map_or(f32::INFINITY, |l| 10f32.powf((l.threshold_db + l.output_db) / 20.0) * level);
        self.meter.limit.store(v.to_bits(), Ordering::Relaxed);
    }

    pub fn over_limit(&self) -> (u64, u64) {
        (self.meter.over_limit.load(Ordering::Relaxed), self.meter.dropped_here.load(Ordering::Relaxed))
    }

    /// Voice frames in which a Clip distortion had a wet share over 0 (`Meter::clip_unbuilt`): 0 means its stand-in was
    /// exact throughout.
    pub fn clip_unbuilt(&self) -> u64 {
        self.meter.clip_unbuilt.load(Ordering::Relaxed)
    }

    /// One mixer update: queue its voice's start, update it in place, drop it when it goes virtual or stop it (at this
    /// step's starts: `start_queued`). `level` maps the mixer's gain to the output's level.
    pub fn apply<'a>(&mut self, u: &'a VoiceUpdate, clip: Option<&'a Arc<Clip>>, level: f32, log: &mut impl FnMut(Event<'a>)) {
        if u.stop || u.virtual_voice {
            if let Some(p) = self.playing.remove(&u.voice) {
                self.stopping.push(p.ctl);
                log(if u.stop { Event::Stopped(u) } else { Event::Virtual(u) });
            }
            self.queued.retain(|q| q.voice != u.voice);
            return;
        }
        if u.start.is_some() {
            let Some((c, (start_frame, plays, region))) = clip.and_then(|c| Some((c, start_of(u, c.rate)?))) else {
                log(Event::Silent(u));
                return;
            };
            log(Event::Started(u, &c.file));
            let ctl = Arc::new(VoiceCtl::new(u, level, self.meter.clone()));
            if let Some(old) = self.playing.insert(u.voice, Playing { ctl: ctl.clone(), clip: c.clone(), fx: u.fx.clone(), told_update: false, told_sample: false, made_seen: 0, restart: loop_restart(region, c.frames) }) {
                self.stopping.push(old.ctl);
            }
            self.queued.retain(|q| q.voice != u.voice);
            self.queued.push(Queued { voice: u.voice, clip: c.clone(), ctl, start_frame, plays, region });
            return;
        }
        let Some(p) = self.playing.get_mut(&u.voice) else { return };
        if let (Some(_), Some(at)) = (&p.ctl.placement, u.position) {
            p.ctl.place.write(at, u.orientation.unwrap_or(LISTENER_AXES));
        }
        if let Some(to) = u.seek_to.filter(|t| t.is_finite()) {
            p.ctl.seek.store((f64::from(to.max(0.0)) * f64::from(p.clip.rate)) as u64, Ordering::Relaxed);
        }
        if p.fx != u.fx {
            p.ctl.fx.write(&u.fx);
            p.fx.clone_from(&u.fx);
        }
        if !p.ctl.write(u, level) && !std::mem::replace(&mut p.told_update, true) {
            warn!(
                "sidewinder sound: voice {} {}: an update not finite (gain {}, pitch {}, low-pass {}, high-pass {}) dropped, the last values kept",
                u.voice, p.clip.file, u.gain, u.pitch, u.lowpass, u.highpass
            );
        }
    }

    /// The frame's queued starts sent to worker threads as one batch (shared among a few threads when there are more than
    /// `BUILD_ALONE`); the game thread does not wait for them. The output is spawned with the first start. The voices this
    /// mixer step stopped end where the batch begins (T5d-4: stopped at once, they left a hole of the batch's build time,
    /// 6 to 13 ms, at every supercruise entry); with no starts in the step they stop at once.
    pub fn start_queued(&mut self, commands: &mut Commands, outputs: &mut Assets<ShipOutput>) {
        if self.queued.is_empty() {
            self.settle_stops(None);
            return;
        }
        let seq = self.next_batch;
        self.next_batch += 1;
        self.settle_stops(Some(seq));
        if self.output.is_none() {
            let (tx, rx) = channel();
            let source = OutputSource::new(rx, self.meter.clone(), self.returned.clone()).mastered(self.master.clone()).with_bus(self.bus.as_ref());
            let h = outputs.add(ShipOutput { ready: Arc::new(Mutex::new(Some(source))) });
            let e = commands.spawn((ShipVoice, AudioPlayer(h), PlaybackSettings::ONCE.with_volume(Volume::Linear(1.0)))).id();
            self.output = Some((e, tx));
        }
        let jobs = std::mem::take(&mut self.queued);
        let count = jobs.len();
        let threads = if count <= BUILD_ALONE { 1 } else { std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(2, 8) };
        let per = count.div_ceil(threads);
        let mut parts = Vec::new();
        let mut jobs = jobs.into_iter().peekable();
        while jobs.peek().is_some() {
            let part: Vec<Queued> = jobs.by_ref().take(per).collect();
            parts.push(std::thread::spawn(move || part.iter().map(build).collect()));
        }
        self.building.push_back(Batch { seq, parts, asked: std::time::Instant::now(), count });
    }

    /// This step's stopped voices told when to end: with the batch `with` (where it begins; kept in `waiting` until it is
    /// handed over), or at once.
    fn settle_stops(&mut self, with: Option<u64>) {
        let now = std::time::Instant::now();
        for ctl in self.stopping.drain(..) {
            match with {
                Some(seq) => {
                    ctl.stop_with.store(seq, Ordering::Relaxed);
                    self.waiting.push((seq, ctl, now));
                }
                None => ctl.stop.store(true, Ordering::Relaxed),
            }
        }
    }

    /// The stops that waited `STOP_WAIT_S` for their batch made at once (a build that never returns holds none for ever).
    fn expire_stops(&mut self, now: std::time::Instant) {
        self.waiting.retain(|(_, ctl, at)| {
            let late = now.saturating_duration_since(*at).as_secs_f64() >= STOP_WAIT_S;
            if late {
                ctl.stop.store(true, Ordering::Relaxed);
            }
            !late
        });
    }

    /// The batches whose voices are all built handed to the output, in the order they were asked for. Returns, for each
    /// batch handed over, its size and how long it waited (for the log).
    pub fn hand_over(&mut self) -> Vec<(usize, f64)> {
        let mut done = Vec::new();
        while self.building.front().is_some_and(|b| b.parts.iter().all(|t| t.is_finished())) {
            let Some(b) = self.building.pop_front() else { break };
            let mut ready = Vec::with_capacity(b.count);
            let mut lost = 0;
            for t in b.parts {
                match t.join() {
                    Ok(v) => {
                        lost += v.iter().filter(|r| r.is_none()).count();
                        ready.extend(v.into_iter().flatten());
                    }
                    Err(_) => lost += 1,
                }
            }
            if lost > 0 {
                warn!("sidewinder sound: {lost} of {} starts could not be built (they stay silent)", b.count);
            }
            let sent = self.output.as_ref().is_some_and(|(_, tx)| tx.send((b.seq, ready)).is_ok());
            // (The stops waiting for this batch are the output's now; with no output to take it they stop at once.)
            self.waiting.retain(|(seq, ctl, _)| {
                if *seq > b.seq {
                    return true;
                }
                if !sent {
                    ctl.stop.store(true, Ordering::Relaxed);
                }
                false
            });
            done.push((b.count, b.asked.elapsed().as_secs_f64()));
        }
        done
    }

    /// Frames the audio thread has made and blocks in which the guard acted, since the voices began; frames skipped and the
    /// longest skip (us) since the last call; voices refused for want of room so far; the voices that made the most frames
    /// since the last call (id, file, frames, speed).
    pub fn meter(&mut self) -> (u64, u64, u64, u64, u64, Vec<(u32, String, u64, f32)>) {
        let m = &self.meter;
        let mut top: Vec<(u32, String, u64, f32)> = self
            .playing
            .iter_mut()
            .map(|(id, p)| {
                let made = p.ctl.made.load(Ordering::Relaxed);
                let d = made - std::mem::replace(&mut p.made_seen, made);
                (*id, p.clip.file.clone(), d, f32::from_bits(p.ctl.speed.load(Ordering::Relaxed)))
            })
            .collect();
        top.sort_by_key(|t| std::cmp::Reverse(t.2));
        top.truncate(3);
        (
            m.made.load(Ordering::Relaxed),
            m.bad_blocks.load(Ordering::Relaxed),
            m.skipped.swap(0, Ordering::Relaxed),
            m.longest_skip_us.swap(0, Ordering::Relaxed),
            m.refused.load(Ordering::Relaxed),
            top,
        )
    }

    /// The guard's one line a voice: the first sample of it the last stage found not finite.
    pub fn tell_guard(&mut self) {
        for (id, p) in &mut self.playing {
            let n = p.ctl.bad_blocks.load(Ordering::Relaxed);
            if n > 0 && !std::mem::replace(&mut p.told_sample, true) {
                let [lp, hp, sp] = p.ctl.first_bad.each_ref().map(|a| f32::from_bits(a.load(Ordering::Relaxed)));
                warn!("sidewinder sound: voice {id} {}: a sample not finite replaced by 0 and its filters reset (speed {sp:.3}, low-pass {lp:.1}, high-pass {hp:.1}; {n} blocks so far)", p.clip.file);
            }
        }
    }
}

#[cfg(test)]
mod tests;
