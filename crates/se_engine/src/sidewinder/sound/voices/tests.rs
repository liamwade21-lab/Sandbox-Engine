//! `voices.rs`'s tests, in a file of their own (they were over half of it).

use super::*;

/// A mono 16-bit WAV whose sample i is `i` (as a 16-bit value).
fn ramp(frames: u16) -> Clip {
    let data: Vec<u8> = (0..frames).flat_map(|i| (i as i16).to_le_bytes()).collect();
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&[1, 0, 1, 0]);
    b.extend_from_slice(&48000u32.to_le_bytes());
    b.extend_from_slice(&96000u32.to_le_bytes());
    b.extend_from_slice(&[2, 0, 16, 0]);
    b.extend_from_slice(b"data");
    b.extend_from_slice(&(data.len() as u32).to_le_bytes());
    b.extend_from_slice(&data);
    let (source, _) = crate::mods::check_wav(b).unwrap();
    Clip { source: ClipSource::Recorded(source), file: "ramp.wav".into(), frames: u64::from(frames), channels: 1, rate: 48000 }
}

/// A mono voice on both channels at full level (these tests' matrix: their samples are the voice's own).
const MONO_BOTH: [[f32; 2]; 2] = [[1.0, 1.0], [0.0, 0.0]];

/// A voice's controls at level 1 through `MONO_BOTH`, nothing else set.
fn ctl() -> Arc<VoiceCtl> {
    let mut c = VoiceCtl::idle(Arc::default());
    c.level.store(1f32.to_bits(), Ordering::Relaxed);
    c.matrix = MONO_BOTH;
    Arc::new(c)
}

fn play(start: u64, plays: Option<u32>, region: Option<(u64, u64)>, take: usize) -> Vec<i32> {
    VoiceSource::new(Arc::new(ramp(10)), ctl(), start, plays, region).take(take).map(|s| (s * 32768.0).round() as i32).collect()
}

#[test]
fn loops_join_sample_for_sample() {
    // The whole recording three times, nothing between the plays.
    assert_eq!(play(0, Some(3), None, 100), [(0..10).collect::<Vec<_>>(), (0..10).collect(), (0..10).collect()].concat());
    // From an offset, for ever.
    assert_eq!(play(7, None, None, 6), [7, 8, 9, 0, 1, 2]);
    // An intro, the region looped, the last play running out to the end.
    assert_eq!(play(0, Some(3), Some((3, 6)), 100), [0, 1, 2, 3, 4, 5, 3, 4, 5, 3, 4, 5, 6, 7, 8, 9]);
    // A region that starts past the clip is no region: the whole recording loops.
    assert_eq!(play(0, Some(2), Some((20, 30)), 100), [(0..10).collect::<Vec<_>>(), (0..10).collect()].concat());
}

/// The speed is the source's own (it hands the player the output rate, so nothing outside resamples it): a change
/// while it plays ramps in over 8 steps of 128 frames, after which the recording goes by at the new speed. (Played by
/// the player's speed, a voice kept the speed it started with: its converter is built once, the source giving no span
/// lengths.)
#[test]
fn speed_changes_while_playing_move_the_pitch() {
    let c = ctl();
    let mut src = VoiceSource::new(Arc::new(ramp(20000)), c.clone(), 0, Some(1), None);
    let first: Vec<f32> = src.by_ref().take(1000).collect();
    assert!(first.windows(2).all(|w| ((w[1] - w[0]) * 32768.0 - 1.0).abs() < 1e-3), "speed 1: a frame a frame");
    c.speed.store(2f32.to_bits(), Ordering::Relaxed);
    let later: Vec<f32> = src.by_ref().take(3000).collect();
    let step = |w: &[f32]| (w[1] - w[0]) * 32768.0;
    assert!(later[2000..].windows(2).all(|w| (step(w) - 2.0).abs() < 1e-3), "speed 2: two frames a frame");
    c.speed.store(f32::NAN.to_bits(), Ordering::Relaxed);
    let nan: Vec<f32> = src.by_ref().take(2000).collect();
    assert!(nan[1500..].windows(2).all(|w| (step(w) - 1.0).abs() < 1e-3), "a speed that is not a number plays at 1");
}

/// A filter value of 0.1 or less leaves the samples untouched; a high-pass at 100 takes a ramp's slow rise nearly out
/// once its value has ramped in (8 steps of 128 frames).
#[test]
fn filters_bypass_at_zero_and_cut_when_set() {
    let c = ctl();
    let clip = Arc::new(ramp(4000));
    let plain: Vec<f32> = VoiceSource::new(clip.clone(), c.clone(), 0, Some(1), None).collect();
    assert_eq!(plain.len(), 4000);
    assert!(plain.iter().enumerate().all(|(i, s)| (s * 32768.0).round() as usize == i));
    c.highpass.store(100f32.to_bits(), Ordering::Relaxed);
    let cut: Vec<f32> = VoiceSource::new(clip, c, 0, Some(1), None).collect();
    let late = cut[2000..].iter().map(|s| s.abs()).fold(0.0f32, f32::max);
    assert!(late < plain[2000] * 0.05, "{late}");
}

/// A voice whose filter values, speed and silence change every 800 samples (as the game writes them), random within
/// their ranges and with the edge values, NaN among them: no panic, every sample finite and bounded, and fast.
#[test]
#[ignore]
fn filters_survive_values_changing_while_playing() {
    let l = super::super::load::load().unwrap_or_else(|(f, e)| panic!("{f}: {e}"));
    let mut seed = 7u64;
    let mut rnd = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as f32 / (1u64 << 31) as f32
    };
    let edge = [0.0f32, 0.1, 0.10001, 30.0, 99.99, 100.0, f32::NAN];
    let t = std::time::Instant::now();
    let mut n = 0usize;
    for clip in l.clips.values().take(120) {
        let c = ctl();
        let mut src = VoiceSource::new(clip.clone(), c.clone(), 0, None, None);
        for _ in 0..200 {
            for (a, pick) in [(&c.lowpass, rnd()), (&c.highpass, rnd())] {
                let v = if pick < 0.3 { edge[(rnd() * edge.len() as f32) as usize % edge.len()] } else { rnd() * 100.0 };
                a.store(v.to_bits(), Ordering::Relaxed);
            }
            c.speed.store((0.25 + rnd() * 3.75).to_bits(), Ordering::Relaxed);
            for _ in 0..800 * usize::from(clip.channels) {
                let s = src.next().unwrap();
                assert!(s.is_finite() && s.abs() < 2.0, "{}: {s}", clip.file);
                n += 1;
            }
        }
    }
    eprintln!("{n} samples in {:.2} s", t.elapsed().as_secs_f64());
}

/// Every shipped recording through both filters at their extremes and a slow speed (the drop's 0.23), looped twice:
/// the samples stay finite and bounded, and a second of it takes far less than a second to make.
#[test]
#[ignore]
fn every_recording_stays_finite_through_the_filters() {
    let l = super::super::load::load().unwrap_or_else(|(f, e)| panic!("{f}: {e}"));
    for (lp, hp, sp) in [(0.0f32, 0.0f32, 1.0f32), (100.0, 77.0, 0.232), (35.0, 0.0, 1.0), (0.0, 100.0, 4.0)] {
        let t0 = std::time::Instant::now();
        for clip in l.clips.values() {
            let c = ctl();
            c.lowpass.store(lp.to_bits(), Ordering::Relaxed);
            c.highpass.store(hp.to_bits(), Ordering::Relaxed);
            c.speed.store(sp.to_bits(), Ordering::Relaxed);
            let n = (clip.frames as usize * 2).min(clip.rate as usize) * usize::from(clip.channels);
            let t = std::time::Instant::now();
            let worst = VoiceSource::new(clip.clone(), c, 0, Some(2), None).take(n).fold(0.0f32, |m, s| if s.is_finite() { m.max(s.abs()) } else { f32::INFINITY });
            assert!(worst < 4.0, "{}: {worst} at LPF {lp} HPF {hp} speed {sp}", clip.file);
            assert!(t.elapsed().as_secs_f64() < 0.5, "{}: {:?} for {n} samples", clip.file, t.elapsed());
        }
        eprintln!("LPF {lp} HPF {hp} speed {sp}: {} recordings in {:.2} s", l.clips.len(), t0.elapsed().as_secs_f64());
    }
    // The drop's cooldown blips (the speed clamped to 0.25): values ramping in from 0 while they play.
    for f in ["sfx/13a829e5.ogg", "sfx/07ad946d.ogg", "sfx/01901a52.ogg"] {
        let clip = l.clips.values().find(|c| c.file == f).unwrap();
        let c = ctl();
        c.speed.store(0.25f32.to_bits(), Ordering::Relaxed);
        let mut src = VoiceSource::new(clip.clone(), c.clone(), 0, Some(1), None);
        c.lowpass.store(35f32.to_bits(), Ordering::Relaxed);
        c.highpass.store(77f32.to_bits(), Ordering::Relaxed);
        let worst = src.by_ref().fold(0.0f32, |m, s| if s.is_finite() { m.max(s.abs()) } else { f32::INFINITY });
        assert!(worst < 1.0, "{f}: {worst}");
    }
}

// ------------------------------------------------------------------ the audio thread offline

use super::super::triggers::{stock, Call, ShipView, Triggers};
use elite_sim::drive::{Drive, ARRIVING_S, CHARGE_S, COOLDOWN_S, JUMP_CHARGE_S};
use se_core::elite_sound::{Id, Mixer, Output};
use std::collections::BTreeMap;

/// A scenario as the game runs it, offline: the triggers and the mixer a frame at a time as `drive` calls them, each
/// update applied to its voice as `apply` does (the same `VoiceCtl::write`, seeks and stops), and, with `audio`, each
/// live voice's `VoiceSource` pulled for the frame at the output rate (what the player takes from it).
struct Run {
    mixer: Mixer,
    triggers: Triggers,
    clips: HashMap<Id, Arc<Clip>>,
    audio: bool,
    /// Voice -> (emitter, source) for every playing recording (heard or virtual), the ones built (heard) and how many
    /// builds there were.
    playing: HashMap<u32, (u32, Id)>,
    built: std::collections::HashSet<u32>,
    builds: usize,
    /// Starts by source, and every start with its time.
    started: HashMap<Id, usize>,
    starts: Vec<(f64, VoiceUpdate)>,
    /// Each built voice's start and its latest update (a benchmark's snapshot).
    last: HashMap<u32, (VoiceUpdate, VoiceUpdate)>,
    sources: HashMap<u32, (VoiceSource, Arc<VoiceCtl>, f64)>,
    meter: Arc<Meter>,
    worst: f32,
    samples: u64,
    simulated: f64,
    cpu: std::time::Duration,
    most: usize,
    /// The buses' compressors' inputs, when a check watches them (`no_bus_compressor_would_act`).
    taps: Option<Taps>,
    /// Outputs fed the same voices, when a check compares them (`the_sub_mix_sounds_as_its_voices_did`).
    outputs: Option<Outputs>,
}

/// Three outputs fed every heard voice of a run as the game feeds its one (the same starts at the same output frame,
/// the same updates; stops at once in all three), each with the master's plug-in on its sum as the game's has, or
/// without it (`master`): the voices mixed straight to the output as before T5d-9 (each with its whole gain, all its effects and its folded
/// matrix: the update without its `bus`), the sub-mix with the compressor's gain held at 1, and the sub-mix with the
/// compressor as it runs. Each frame's samples compared.
struct Outputs {
    outs: Vec<(bool, Sender<BatchMsg>, OutputSource, Arc<Meter>)>,
    ctls: HashMap<u32, Vec<Arc<VoiceCtl>>>,
    batches: Vec<Vec<Ready>>,
    seq: u64,
    ctl: Arc<BusCtl>,
    written: Option<(CompressorNow, bool)>,
    fx: Vec<FxNow>,
    carry: f64,
    /// The largest difference between the straight mix and the held sub-mix, and the straight mix's peak; the largest
    /// between the straight mix and the live sub-mix; samples compared.
    worst: f32,
    worst_at: f64,
    peak: f32,
    live: f32,
    samples: u64,
    cpu: [std::time::Duration; 3],
}

impl Outputs {
    fn new(mixer: &Mixer, master: bool) -> Outputs {
        let now = mixer.bus_now().expect("the sub-mix in the data");
        let ctl = Arc::new(BusCtl::default());
        let t = SubmixTemplate { comp: Compressor::new(now.compressor).unwrap(), init: now.compressor, ctl: ctl.clone() };
        let outs = [(true, false), (false, true), (false, false)]
            .into_iter()
            .map(|(straight, unity)| {
                let (tx, rx) = channel();
                let meter = Arc::new(Meter::new());
                let mut o = OutputSource::new(rx, meter.clone(), Arc::default()).mastered(mixer.master_suite().filter(|_| master).and_then(|s| MasterChain::new(s).ok()));
                if !straight {
                    o = o.with_bus(Some(&t));
                    o.bus.as_mut().unwrap().unity = unity;
                }
                (straight, tx, o, meter)
            })
            .collect();
        Outputs { outs, ctls: HashMap::new(), batches: (0..3).map(|_| Vec::new()).collect(), seq: 0, ctl, written: None, fx: Vec::new(), carry: 0.0, worst: 0.0, worst_at: 0.0, peak: 0.0, live: 0.0, samples: 0, cpu: Default::default() }
    }

    /// The update as an output takes it: without its share of the sub-mix for the straight one.
    fn as_taken(u: &VoiceUpdate, straight: bool) -> VoiceUpdate {
        let mut u = u.clone();
        if straight {
            u.bus = None;
        }
        u
    }

    fn start(&mut self, u: &VoiceUpdate, clip: &Arc<Clip>) {
        let (frame, plays, region) = start_of(u, clip.rate).unwrap();
        let mut ctls = Vec::new();
        for ((straight, _, _, meter), batch) in self.outs.iter().zip(&mut self.batches) {
            let ctl = Arc::new(VoiceCtl::new(&Outputs::as_taken(u, *straight), 1.0, meter.clone()));
            batch.push(Ready { src: VoiceSource::new(clip.clone(), ctl.clone(), frame, plays, region), ctl: ctl.clone() });
            ctls.push(ctl);
        }
        self.stop(u.voice);
        self.ctls.insert(u.voice, ctls);
    }

    fn update(&mut self, u: &VoiceUpdate, rate: u32) {
        let Some(ctls) = self.ctls.get(&u.voice) else { return };
        for ((straight, ..), ctl) in self.outs.iter().zip(ctls) {
            let u = Outputs::as_taken(u, *straight);
            if let Some(to) = u.seek_to.filter(|t| t.is_finite()) {
                ctl.seek.store((f64::from(to.max(0.0)) * f64::from(rate)) as u64, Ordering::Relaxed);
            }
            ctl.write(&u, 1.0);
            ctl.fx.write(&u.fx);
        }
    }

    fn stop(&mut self, voice: u32) {
        for ctl in self.ctls.remove(&voice).into_iter().flatten() {
            ctl.stop.store(true, Ordering::Relaxed);
        }
    }

    /// The frame's batches handed over, the sub-mix's controls written, the frame's samples pulled from each output and
    /// compared.
    fn end_frame(&mut self, mixer: &Mixer, dt: f64) {
        self.seq += 1;
        for ((_, tx, ..), batch) in self.outs.iter().zip(&mut self.batches) {
            if !batch.is_empty() {
                tx.send((self.seq, std::mem::take(batch))).unwrap();
            }
        }
        if let Some(now) = mixer.bus_now() {
            self.ctl.update(&now, 1.0, &mut self.written, &mut self.fx);
        }
        let want = f64::from(OUTPUT_RATE) * dt + self.carry;
        let frames = want.floor();
        self.carry = want - frames;
        let n = 2 * frames as usize;
        let mut got: Vec<Vec<f32>> = Vec::new();
        for ((_, _, o, _), cpu) in self.outs.iter_mut().zip(&mut self.cpu) {
            let t = std::time::Instant::now();
            got.push(o.by_ref().take(n).collect());
            *cpu += t.elapsed();
        }
        for (i, ((a, b), c)) in got[0].iter().zip(&got[1]).zip(&got[2]).enumerate() {
            if (a - b).abs() > self.worst {
                self.worst = (a - b).abs();
                self.worst_at = (self.samples + i as u64) as f64 / 2.0 / f64::from(OUTPUT_RATE);
            }
            self.live = self.live.max((a - c).abs());
            self.peak = self.peak.max(a.abs());
        }
        self.samples += n as u64;
    }
}

/// The compressors on the shipped sounds' buses that are not built (`se_core::elite_sound`'s docs: all but the
/// sub-mix's, aa299971's, built in T5d-9 and run here as the output runs it) and their thresholds as the banks hold them
/// at DynamicRange's default (T5d-2's `re/elite/work/sound/t5d2/bus_fx.json`: each `Wwise Compressor` in a bus slot the
/// ship's events reach, its block's threshold plus its curve on parameter 0 at the default; bypassed slots left out:
/// 13d02225's). The seven on 12-channel buses (25b1912f, 34b88e1e, 80c77eb0, 94f4d066, b28d0893, b804e991, and 87de5a42,
/// which no ship event reaches) read their bus's power averaged over 12 channels; here every one is read in stereo, on
/// the safe side (T5g-2 section 5: 7.8 dB higher for a point source ahead). With them the three the ship UI's events
/// reach that no ship event does (US1: 20b49439, 52bcab2d, d424e3b1, each the Compressor 72391599 in slot 3, -25 dB
/// with no curve on it: the shipped `sounds.json`), watched by `no_bus_compressor_would_act_on_the_ui`.
const COMPRESSORS: &[(u32, u32, f64)] = &[
    (0x180710c3, 3, -18.0),
    (0x20b49439, 3, -25.0),
    (0x25b1912f, 3, -20.0),
    (0x34b88e1e, 1, -44.6),
    (0x368d104e, 0, -25.0),
    (0x52bcab2d, 3, -25.0),
    (0x722bdfeb, 0, -17.0),
    (0x80c77eb0, 3, -17.0),
    (0x8ad0fcab, 3, -17.0),
    (0x8f2aa457, 3, -18.0),
    (0x94f4d066, 3, -15.0),
    (0x964c90e0, 3, -13.22),
    (0x987ecc5e, 3, -25.0),
    (0xa1542164, 3, -13.22),
    (0xa9952ab4, 3, -20.0),
    (0xb28d0893, 3, -17.0),
    (0xb7a6077a, 0, -17.0),
    (0xb804e991, 3, -17.0),
    (0xbfd4c387, 3, -12.0),
    (0xd424e3b1, 3, -25.0),
    (0xd4fc004a, 1, -17.0),
];

/// What reaches each compressor: the voices on its bus's way summed in stereo through their matrices, each less the
/// gain it takes after the compressor's slot (`Mixer::gains_after_slots`), and the loudest mean square over a frame
/// (10 ms) so far, against the threshold. (The effects after the slot shape a voice's output as well as scale it:
/// only their output levels are taken back out, so a band they cut reads low here.)
/// And the sub-mix's compressor run as the output runs it, on its voices summed in its 12 channels (`TAP_STRIDE` frames
/// apart: a frame of the run is at most that long), its detector's loudest reading and when.
struct Taps {
    sums: Vec<Vec<[f32; 2]>>,
    loudest: Vec<(f64, f64)>,
    bus: (Compressor, Vec<f32>, usize),
    bus_loudest: (f32, f64),
}

const TAP_STRIDE: usize = 4096;

impl Taps {
    fn new(mixer: &Mixer) -> Taps {
        let comp = Compressor::new(mixer.bus_now().expect("the sub-mix in the data").compressor).unwrap();
        Taps {
            sums: vec![Vec::new(); COMPRESSORS.len()],
            loudest: vec![(f64::NEG_INFINITY, 0.0); COMPRESSORS.len()],
            bus: (comp, vec![0.0; compressor::CHANNELS * TAP_STRIDE], 0),
            bus_loudest: (f32::NEG_INFINITY, 0.0),
        }
    }

    /// A sub-mix voice's frame (`ch` channels interleaved: its samples up to the compressor) added to the sub-mix.
    fn add_bus(&mut self, buf: &[f32], ch: usize, rows: &Rows) {
        let (_, sum, n) = &mut self.bus;
        let frames = (buf.len() / ch).min(TAP_STRIDE);
        *n = (*n).max(frames);
        for (i, f) in buf.chunks_exact(ch).take(frames).enumerate() {
            for c in 0..compressor::LFE {
                sum[c * TAP_STRIDE + i] += f[0] * rows[0][c] + if ch > 1 { f[1] * rows[1][c] } else { 0.0 };
            }
        }
    }

    /// A voice's frame (`ch` channels interleaved) added at each compressor on its way.
    fn add(&mut self, buf: &[f32], ch: usize, m: [[f32; 2]; 2], after: &[(Id, [f64; 4])]) {
        for (k, (bus, slot, _)) in COMPRESSORS.iter().enumerate() {
            let Some((_, g)) = after.iter().find(|(b, _)| b.0 == *bus) else { continue };
            let undo = 10f64.powf(-g[*slot as usize] / 20.0) as f32;
            let sum = &mut self.sums[k];
            let n = buf.len() / ch;
            if sum.len() < n {
                sum.resize(n, [0.0; 2]);
            }
            for (f, s) in sum.iter_mut().zip(buf.chunks_exact(ch)) {
                let r = if ch > 1 { s[1] } else { 0.0 };
                f[0] += (s[0] * m[0][0] + r * m[1][0]) * undo;
                f[1] += (s[0] * m[0][1] + r * m[1][1]) * undo;
            }
        }
    }

    /// The frame's sums read and cleared (the sub-mix's through its compressor).
    fn end_frame(&mut self, at: f64) {
        let (comp, sum, n) = &mut self.bus;
        comp.process(sum, TAP_STRIDE, *n);
        sum.fill(0.0);
        *n = 0;
        if comp.level_db() > self.bus_loudest.0 {
            self.bus_loudest = (comp.level_db(), at);
        }
        for (sum, loudest) in self.sums.iter_mut().zip(&mut self.loudest) {
            if !sum.is_empty() {
                let ms = sum.iter().map(|f| f64::from(f[0]).powi(2) + f64::from(f[1]).powi(2)).sum::<f64>() / (2 * sum.len()) as f64;
                let db = 10.0 * ms.max(1e-30).log10();
                if db > loudest.0 {
                    *loudest = (db, at);
                }
            }
            sum.clear();
        }
    }
}

impl Run {
    fn new(audio: bool) -> Run {
        let l = super::super::load::load().unwrap_or_else(|(f, e)| panic!("{f}: {e}"));
        Run {
            mixer: super::super::ui::mixer(l.bank.clone(), 1),
            triggers: Triggers::default(),
            clips: l.clips,
            audio,
            playing: HashMap::new(),
            built: Default::default(),
            builds: 0,
            started: HashMap::new(),
            starts: Vec::new(),
            last: HashMap::new(),
            sources: HashMap::new(),
            meter: Arc::default(),
            worst: 0.0,
            samples: 0,
            simulated: 0.0,
            cpu: std::time::Duration::ZERO,
            most: 0,
            taps: None,
            outputs: None,
        }
    }

    fn frame(&mut self, v: &ShipView) {
        let mut calls = Vec::new();
        self.triggers.step(v, &mut calls);
        for c in &calls {
            match c {
                Call::Post(n, e) => {
                    let _ = self.mixer.post(n, e.id());
                }
                Call::State(g, s) => self.mixer.set_state(g, s),
                Call::Gp(n, x) => self.mixer.set_game_parameter(n, *x, None),
            }
        }
        for u in self.mixer.step(v.dt as f32).to_vec() {
            let finite = [u.gain, u.pitch, u.lowpass, u.highpass].iter().all(|x| x.is_finite());
            assert!(finite || u.stop, "an update not finite at {:.2} s: {u:?}", self.simulated);
            let Output::Audio { source } = u.output else { continue };
            let Some(clip) = self.clips.get(&source).cloned() else { continue };
            // (As `apply`: a voice gone virtual is dropped, built again from its next start.)
            if u.stop || u.virtual_voice {
                if let Some(o) = &mut self.outputs {
                    o.stop(u.voice);
                }
                if u.stop {
                    self.playing.remove(&u.voice);
                } else {
                    self.playing.insert(u.voice, (u.emitter, source));
                }
                if self.built.remove(&u.voice) {
                    self.sources.remove(&u.voice);
                }
                self.last.remove(&u.voice);
                continue;
            }
            if u.start.is_some() {
                self.playing.insert(u.voice, (u.emitter, source));
                self.built.insert(u.voice);
                self.builds += 1;
                *self.started.entry(source).or_default() += 1;
                self.starts.push((self.simulated, u.clone()));
                self.last.insert(u.voice, (u.clone(), u.clone()));
                if let Some(o) = &mut self.outputs {
                    o.start(&u, &clip);
                }
                if self.audio {
                    let (frame, plays, region) = start_of(&u, clip.rate).unwrap();
                    let ctl = Arc::new(VoiceCtl::new(&u, 1.0, self.meter.clone()));
                    self.sources.insert(u.voice, (VoiceSource::new(clip, ctl.clone(), frame, plays, region), ctl, 0.0));
                }
                continue;
            }
            self.playing.insert(u.voice, (u.emitter, source));
            if let Some((_, now)) = self.last.get_mut(&u.voice) {
                now.clone_from(&u);
            }
            if let Some(o) = &mut self.outputs {
                o.update(&u, clip.rate);
            }
            if let Some((_, ctl, _)) = self.sources.get(&u.voice) {
                if let Some(to) = u.seek_to.filter(|t| t.is_finite()) {
                    ctl.seek.store((f64::from(to.max(0.0)) * f64::from(clip.rate)) as u64, Ordering::Relaxed);
                }
                ctl.write(&u, 1.0);
                ctl.fx.write(&u.fx);
            }
        }
        self.most = self.most.max(self.playing.len());
        if let Some(o) = &mut self.outputs {
            o.end_frame(&self.mixer, v.dt);
        }
        if self.audio {
            let t = std::time::Instant::now();
            let mut ended = Vec::new();
            let mut tap = Vec::new();
            for (id, (src, ctl, carry)) in &mut self.sources {
                let want = f64::from(OUTPUT_RATE) * v.dt + *carry;
                let frames = want.floor();
                *carry = want - frames;
                tap.clear();
                for _ in 0..frames as u64 * u64::from(src.clip.channels) {
                    match src.next() {
                        Some(s) => {
                            assert!(s.is_finite() && s.abs() <= 4.0, "voice {id} {}: {s}", src.clip.file);
                            self.worst = self.worst.max(s.abs());
                            self.samples += 1;
                            tap.push(s);
                        }
                        None => {
                            ended.push(*id);
                            break;
                        }
                    }
                }
                if let Some(t) = &mut self.taps {
                    let ch = usize::from(src.clip.channels.max(1));
                    match &ctl.bus {
                        Some(rows) => t.add_bus(&tap, ch, rows),
                        None => t.add(&tap, ch, ctl.matrix, &self.mixer.gains_after_slots(*id)),
                    }
                }
            }
            if let Some(t) = &mut self.taps {
                t.end_frame(self.simulated);
            }
            for id in ended {
                self.sources.remove(&id);
            }
            self.cpu += t.elapsed();
        }
        self.simulated += v.dt;
    }

    fn hold(&mut self, v: &ShipView, seconds: f64) {
        for _ in 0..(seconds / v.dt).round() as usize {
            self.frame(v);
        }
    }

    /// A drive state that changes over its seconds, a frame at a time.
    fn ramp(&mut self, v: &ShipView, seconds: f64, at: impl Fn(f64) -> Drive) {
        let mut w = v.clone();
        for i in 0..(seconds / v.dt).round() as usize {
            w.drive = at(i as f64 * v.dt);
            self.frame(&w);
        }
    }

    /// The playing recordings by emitter and source, sorted.
    fn set(&self) -> Vec<(u32, Id)> {
        let mut s: Vec<_> = self.playing.values().copied().collect();
        s.sort_by_key(|(e, i)| (*e, i.0));
        s
    }

    fn flying() -> ShipView {
        let mut v = ShipView::at_rest();
        v.dt = 0.01;
        v.gear_down = false;
        v.motion = stock(2.0, [0.0, 0.0, -100.0]);
        v
    }

    /// Charge, supercruise for `cruise` seconds, drop and wait out the drive's cooldown and `after` seconds more.
    fn supercruise_trip(&mut self, cruise: f64, after: f64) {
        let v = Run::flying();
        self.ramp(&v, CHARGE_S, Drive::Charging);
        let mut sc = v.clone();
        sc.mode = 2;
        sc.drive = Drive::Supercruise;
        self.hold(&sc, cruise);
        self.drop_out(after);
    }

    fn drop_out(&mut self, after: f64) {
        let v = Run::flying();
        self.ramp(&v, ARRIVING_S, |t| Drive::Arriving(ARRIVING_S - t));
        self.ramp(&v, COOLDOWN_S, |t| Drive::Cooldown(COOLDOWN_S - t));
        self.hold(&v, after);
    }

    /// A hyperspace jump from normal space: the charge, the tunnel, arriving in supercruise, then the drop.
    fn jump_trip(&mut self, after: f64) {
        let v = Run::flying();
        self.ramp(&v, JUMP_CHARGE_S, Drive::JumpCharging);
        let mut tunnel = v.clone();
        tunnel.mode = 3;
        tunnel.drive = Drive::Tunnel;
        self.hold(&tunnel, 6.0);
        let mut arrived = v.clone();
        arrived.mode = 2;
        self.ramp(&arrived, 10.0, |t| Drive::Arrived(10.0 - t));
        let mut sc = arrived;
        sc.drive = Drive::Supercruise;
        self.hold(&sc, 5.0);
        self.drop_out(after);
    }
}

/// The supercruise entry and drop the reviewer's recording went silent after (the cockpit's cooldown blips at speed
/// 0.25 with low-pass 35 and high-pass 77, the drive's layers at 0.2-0.6, ~90 voices), run through the very sources
/// the audio thread runs, by the parameters the mixer gives them frame by frame, at their real rates: no panic, every
/// sample finite and within 4, and far less audio-thread time than the seconds simulated.
#[test]
#[ignore]
fn a_drop_plays_through_the_audio_threads_sources() {
    let mut r = Run::new(true);
    r.hold(&Run::flying(), 5.0);
    r.supercruise_trip(20.0, 15.0);
    let share = r.cpu.as_secs_f64() / r.simulated;
    eprintln!(
        "{:.0} s simulated, {} samples, worst {:.3}, most {} voices, audio-thread share {:.3} ({:.2} s)",
        r.simulated,
        r.samples,
        r.worst,
        r.most,
        share,
        r.cpu.as_secs_f64()
    );
    assert_eq!(r.meter.bad_blocks.load(Ordering::Relaxed), 0);
    assert!(share < 0.25, "the sources alone take {share:.2} of real time");
}

/// Supercruise round trips and a hyperspace jump end with the same objects playing on the same emitters as the first
/// round trip did (the transition handles' ends: `audio_mode_transitions`), and the voices never pile up. (By
/// object, the Play actions' targets: the recordings under a random container change with its picks.)
///
/// Two silent objects do grow, as Elite's own banks make them: `boost_origin_internal` (posted by
/// `ShipOrigin_b_sidewinder_internal`, each time the drive loops start) plays the continuous switch container
/// `1223e7e9` (on switch BOOST: Idle plays nothing) that no event of the banks stops, one more per return to normal
/// space; and `Front_Right_SharedCockpit_e` PLAYS the container `06a62f20` (a switch with nothing on its default)
/// where its `_b` does too and the other positions' `_e` stop theirs, two more per change of the shared set. Their
/// voices are bounded by the playback limit above them (`0890e5f7`: 3) and the boost's warm-up is checked below.
#[test]
#[ignore]
fn round_trips_leave_the_same_voices_playing() {
    let steady = |v: Vec<(u32, Id)>| -> Vec<(u32, Id)> { v.into_iter().filter(|x| !GROWING.contains(x)).collect() };
    let mut r = Run::new(false);
    r.hold(&Run::flying(), 5.0);
    let (before, before_voices) = (r.mixer.playing_objects(), r.set().len());
    r.supercruise_trip(10.0, 5.0);
    let (first, first_voices) = (steady(r.mixer.playing_objects()), r.set().len());
    let diff = |a: &[(u32, Id)], b: &[(u32, Id)]| -> Vec<(u32, Id)> { b.iter().filter(|x| !a.contains(x)).copied().collect() };
    eprintln!("before the first trip {} objects ({before_voices} voices), after it {} ({first_voices} voices): new {:?}", before.len(), first.len(), diff(&before, &first));
    let mut most = 0;
    for k in 2..=20 {
        r.supercruise_trip(10.0, 5.0);
        let now = steady(r.mixer.playing_objects());
        assert_eq!(now, first, "after supercruise trip {k}: new {:?}, gone {:?}", diff(&first, &now), diff(&now, &first));
        most = most.max(r.set().len());
    }
    r.jump_trip(5.0);
    let now = steady(r.mixer.playing_objects());
    assert_eq!(now, first, "after a hyperspace jump and the drop: new {:?}, gone {:?}", diff(&first, &now), diff(&now, &first));
    // (A random sequence's gaps make the count at an instant differ by a few; the pile-up was 10 to 88 in one trip.)
    assert!(most <= first_voices + 8, "voices pile up: {first_voices} after the first trip, {most} later");
    // The boost after 21 returns starts as many voices as after one (the grown containers add nothing heard).
    let boost_starts = |r: &mut Run| {
        let before: usize = r.started.values().sum();
        let mut v = Run::flying();
        v.boost = 1;
        r.hold(&v, 1.0);
        r.started.values().sum::<usize>() - before
    };
    let late = boost_starts(&mut r);
    let mut fresh = Run::new(false);
    fresh.hold(&Run::flying(), 5.0);
    fresh.supercruise_trip(10.0, 5.0);
    let early = boost_starts(&mut fresh);
    eprintln!("after 20 trips and a jump: {} voices (at most {most} between trips); the boost's warm-up starts {late} voices (after one trip {early})", r.set().len());
    assert!(late <= early + 3, "the boost grew: {early} voices after one trip, {late} after 21");
}

/// Every sample rate and channel count among the shipped recordings, 10 s each through a source whose speed (0.05 to
/// 8, the player's range clamped), filter values (0 to 100, jumps and ramps) and silence change as fast as the game
/// writes them, loop regions at their edges and starts at the end: no panic, every sample finite and within 4. And
/// the values the game hands Bevy: volume and speed not finite are dropped, never passed on.
#[test]
#[ignore]
fn sources_survive_any_values() {
    let l = super::super::load::load().unwrap_or_else(|(f, e)| panic!("{f}: {e}"));
    let mut kinds: BTreeMap<(u32, u16), Arc<Clip>> = BTreeMap::new();
    for c in l.clips.values() {
        kinds.entry((c.rate, c.channels)).or_insert_with(|| c.clone());
    }
    let mut seed = 11u64;
    let mut rnd = move || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as f32 / (1u64 << 31) as f32
    };
    for ((rate, ch), clip) in &kinds {
        let n = clip.frames;
        for (start, region) in [(0, None), (n - 1, None), (0, Some((0, n))), (0, Some((n - 1, n))), (0, Some((n / 2, n / 2 + 1))), (n - 1, Some((0, 1)))] {
            let c = ctl();
            let mut src = VoiceSource::new(clip.clone(), c.clone(), start, None, region);
            let (mut lp, mut hp) = (0.0f32, 0.0f32);
            let mut made = 0u64;
            while made < u64::from(*rate) * 10 * u64::from(*ch) {
                // A jump, a ramp step or an edge value, every 128 to 800 frames.
                let pick = rnd();
                lp = if pick < 0.2 {
                    [0.0, 0.1, 0.10001, 30.0, 100.0][(rnd() * 5.0) as usize % 5]
                } else if pick < 0.6 {
                    (lp + (rnd() - 0.5) * 10.0).clamp(0.0, 100.0)
                } else {
                    rnd() * 100.0
                };
                hp = if rnd() < 0.3 { rnd() * 100.0 } else { (hp + (rnd() - 0.5) * 10.0).clamp(0.0, 100.0) };
                c.lowpass.store(lp.to_bits(), Ordering::Relaxed);
                c.highpass.store(hp.to_bits(), Ordering::Relaxed);
                c.speed.store(finite_speed(0.05 + rnd() * 7.95).to_bits(), Ordering::Relaxed);
                for _ in 0..(128 + (rnd() * 672.0) as u64) * u64::from(*ch) {
                    let s = src.next().expect("a looping source never ends");
                    assert!(s.is_finite() && s.abs() <= 4.0, "{} ({rate} Hz, {ch} ch, start {start}, region {region:?}): {s}", clip.file);
                    made += 1;
                }
            }
        }
        eprintln!("{rate} Hz {ch} ch ({}): 6 loop and start cases, 10 s each", clip.file);
    }
    // What `apply` hands Bevy and the sources.
    let update = |gain: f32, pitch: f32, lowpass: f32, highpass: f32| VoiceUpdate {
        voice: 1,
        output: Output::Audio { source: Id(1) },
        emitter: 0,
        position: None,
        orientation: None,
        place: None,
        matrix: MONO_BOTH,
        media_gain: 1.0,
        start: None,
        stop: false,
        seek_to: None,
        gain,
        volume_db: 0.0,
        fade: 1.0,
        pitch,
        pitch_cents: 0.0,
        lowpass,
        highpass,
        lowpass_hz: None,
        highpass_hz: None,
        virtual_voice: false,
        fx: Vec::new(),
        bus: None,
    };
    let mut u = update(f32::NAN, f32::INFINITY, f32::NAN, 50.0);
    assert_eq!(volume(&u, 1.0), None);
    u.gain = f32::NEG_INFINITY;
    assert_eq!(volume(&u, 1.0), None);
    u.gain = -1.0;
    assert_eq!(volume(&u, 1.0), Some(0.0));
    assert!(!speed(&u).is_finite());
    let c = VoiceCtl::new(&update(1.0, 1.0, 0.0, 0.0), 1.0, Arc::default());
    assert!(!c.write(&u, 1.0), "a value not finite is reported");
    assert_eq!(f32::from_bits(c.lowpass.load(Ordering::Relaxed)), 0.0, "and dropped: the last one stays");
    assert_eq!(f32::from_bits(c.highpass.load(Ordering::Relaxed)), 50.0);
    assert_eq!(f32::from_bits(c.speed.load(Ordering::Relaxed)), 1.0);
}

/// A batch handed to the output as `hand_over` hands it.
fn send_batch(tx: &Sender<BatchMsg>, batch: Vec<Ready>) {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    tx.send((SEQ.fetch_add(1, Ordering::Relaxed), batch)).unwrap();
}

/// A mono 16-bit WAV clip of the given samples at 48 kHz.
fn wav(samples: &[i16]) -> Clip {
    wav_of(samples, 1)
}

/// A 16-bit WAV clip at 48 kHz of `channels` channels, the samples interleaved.
fn wav_of(samples: &[i16], channels: u16) -> Clip {
    let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&[1, 0]);
    b.extend_from_slice(&channels.to_le_bytes());
    b.extend_from_slice(&48000u32.to_le_bytes());
    b.extend_from_slice(&(96000 * u32::from(channels)).to_le_bytes());
    b.extend_from_slice(&(2 * channels).to_le_bytes());
    b.extend_from_slice(&[16, 0]);
    b.extend_from_slice(b"data");
    b.extend_from_slice(&(data.len() as u32).to_le_bytes());
    b.extend_from_slice(&data);
    let (source, _) = crate::mods::check_wav(b).unwrap();
    Clip { source: ClipSource::Recorded(source), file: "click.wav".into(), frames: (samples.len() / usize::from(channels)) as u64, channels, rate: 48000 }
}

/// Two voices built apart (as two worker threads build them) and handed over as one batch while the output is already
/// playing start at the same output frame, the next block's first: a click of +0.25 in one and +0.5 in the other add
/// up to 0.75 in a single frame, and nothing of either comes before it.
#[test]
fn a_batch_starts_at_one_sample() {
    let (tx, rx) = channel();
    let mut out = OutputSource::new(rx, Arc::new(Meter::new()), Arc::default());
    let early: Vec<f32> = out.by_ref().take(2 * 333).collect();
    assert!(early.iter().all(|s| *s == 0.0), "silent with no voice");
    let wait = (BLOCK - 333 % BLOCK) % BLOCK;
    let early: Vec<f32> = out.by_ref().take(2 * wait).collect();
    assert!(early.iter().all(|s| *s == 0.0), "the rest of the block already mixed");
    let click = |v: i16| {
        let c = Arc::new(wav(&[v, 0, 0, 0, 0, 0, 0, 0]));
        let ctl = ctl();
        Ready { src: VoiceSource::new(c, ctl.clone(), 0, Some(1), None), ctl }
    };
    let batch = std::thread::scope(|s| {
        let a = s.spawn(|| click(8192));
        let b = s.spawn(|| click(16384));
        vec![a.join().unwrap(), b.join().unwrap()]
    });
    send_batch(&tx, batch);
    let after: Vec<f32> = out.by_ref().take(2 * 20).collect();
    let left: Vec<f32> = after.iter().step_by(2).copied().collect();
    assert_eq!(left[0], 0.75, "both clicks in the batch's first frame: {left:?}");
    assert!(left[1..].iter().all(|s| *s == 0.0), "{left:?}");
    assert_eq!(after[1], 0.75, "a mono voice on both channels at full level");
}

/// A stop posted in the same mixer step as starts ends its voice where that step's batch begins, however long the
/// batch takes to build: a loop stopped and another started in one step (a supercruise entry's kind) leave no zero
/// frame between them, the old one sounding up to the frame the new one starts. Stopped at once, as before T5d-4, the
/// same pair leaves a hole as long as the build (shown too). On the game side a step's stops take its batch, or end at
/// once when the step has no starts.
#[test]
fn a_stop_meets_its_steps_starts() {
    let dc = |v: i16| Arc::new(wav(&vec![v; 4800]));
    let looped = |clip: Arc<Clip>| {
        let ctl = ctl();
        Ready { src: VoiceSource::new(clip, ctl.clone(), 0, None, None), ctl }
    };
    for with_batch in [true, false] {
        let (tx, rx) = channel();
        let mut out = OutputSource::new(rx, Arc::new(Meter::new()), Arc::default());
        let a = looped(dc(8192));
        let a_ctl = a.ctl.clone();
        tx.send((1, vec![a])).unwrap();
        let mut got: Vec<f32> = out.by_ref().take(2 * 1000).collect();
        // The step: the old loop stops, the new one's start goes to be built as batch 2, ready 600 frames (12.5 ms) on.
        if with_batch {
            a_ctl.stop_with.store(2, Ordering::Relaxed);
        } else {
            a_ctl.stop.store(true, Ordering::Relaxed);
        }
        got.extend(out.by_ref().take(2 * 600));
        tx.send((2, vec![looped(dc(16384))])).unwrap();
        got.extend(out.by_ref().take(2 * 1000));
        let left: Vec<f32> = got.iter().step_by(2).copied().collect();
        let holes = left.iter().filter(|s| **s == 0.0).count();
        let first_new = left.iter().position(|s| *s == 0.5).unwrap();
        if with_batch {
            assert_eq!(holes, 0, "no frame between the stop and the starts is silent");
            assert!(left[..first_new].iter().all(|s| *s == 0.25) && left[first_new..].iter().all(|s| *s == 0.5), "the old voice up to the frame the new one starts, never both");
            assert_eq!(first_new % BLOCK, 0, "at a block's first frame");
        } else {
            assert!(holes >= 600 - BLOCK, "stopped at once: a hole of {holes} frames");
        }
        eprintln!("{}: {holes} silent frames, the new voice from frame {first_new}", if with_batch { "stopped with the batch" } else { "stopped at once" });
    }
    // The game side.
    let clip = dc(1);
    for with in [Some(5), None] {
        let (mut v, ctl) = stopped_voice(&clip);
        assert!(!ctl.stop.load(Ordering::Relaxed) && ctl.stop_with.load(Ordering::Relaxed) == 0, "nothing ends before the step's starts are known");
        v.settle_stops(with);
        assert_eq!((ctl.stop.load(Ordering::Relaxed), ctl.stop_with.load(Ordering::Relaxed)), (with.is_none(), with.unwrap_or(0)));
    }
}

/// Voice 7's start (a loop of source 1) or its stop, not placed, at level 1.
fn plain_update(stop: bool) -> VoiceUpdate {
    VoiceUpdate {
        voice: 7,
        output: Output::Audio { source: Id(1) },
        emitter: 0,
        position: None,
        orientation: None,
        place: None,
        matrix: MONO_BOTH,
        media_gain: 1.0,
        start: (!stop).then_some(se_core::elite_sound::VoiceStart { offset: 0.0, looping: true, loop_count: None, loop_region: None }),
        stop,
        seek_to: None,
        gain: 1.0,
        volume_db: 0.0,
        fade: 1.0,
        pitch: 1.0,
        pitch_cents: 0.0,
        lowpass: 0.0,
        highpass: 0.0,
        lowpass_hz: None,
        highpass_hz: None,
        virtual_voice: false,
        fx: Vec::new(),
        bus: None,
    }
}

/// The game side with voice 7 started and then stopped in the next mixer step (its stop not yet settled), and its
/// controls.
fn stopped_voice(clip: &Arc<Clip>) -> (Voices, Arc<VoiceCtl>) {
    let mut v = Voices::default();
    v.apply(&plain_update(false), Some(clip), 1.0, &mut |_| {});
    let ctl = v.playing[&7].ctl.clone();
    v.queued.clear();
    v.apply(&plain_update(true), Some(clip), 1.0, &mut |_| {});
    (v, ctl)
}

/// The last review's finding: a voice stopped with a batch that is not handed over yet waits for it in `waiting`, so
/// leaving the seat meanwhile (`stop_all`) stops it too (before, it was in neither list and sounded on until the output
/// went, 0.5 s later); a batch that never finishes building holds the stop at most `STOP_WAIT_S`; a batch handed over
/// with no output to take it stops its waiting voices at once.
#[test]
fn stops_waiting_for_a_batch_are_never_lost() {
    let clip = Arc::new(wav(&[1; 480]));
    // Leaving before the batch is handed over.
    let (mut v, ctl) = stopped_voice(&clip);
    v.settle_stops(Some(3));
    assert_eq!(v.waiting.len(), 1);
    let mut queue = bevy::ecs::world::CommandQueue::default();
    let world = World::new();
    v.stop_all(&mut Commands::new(&mut queue, &world));
    assert!(ctl.stop.load(Ordering::Relaxed) && v.waiting.is_empty(), "stop_all reaches the voice waiting for its batch");
    // A build that never returns: the stop waits its bound, then acts.
    let (mut v, ctl) = stopped_voice(&clip);
    let (hold, never) = std::sync::mpsc::channel::<()>();
    v.building.push_back(Batch { seq: 3, parts: vec![std::thread::spawn(move || { let _ = never.recv(); Vec::new() })], asked: std::time::Instant::now(), count: 1 });
    v.settle_stops(Some(3));
    let t0 = std::time::Instant::now();
    assert!(v.hand_over().is_empty(), "the batch is still building");
    v.expire_stops(t0);
    assert!(!ctl.stop.load(Ordering::Relaxed), "within its bound the stop still waits for the batch");
    v.expire_stops(t0 + std::time::Duration::from_secs_f64(STOP_WAIT_S + 0.01));
    assert!(ctl.stop.load(Ordering::Relaxed) && v.waiting.is_empty(), "past it the voice stops at once");
    drop(hold);
    // A batch handed over with no output: its waiting voices stop at once.
    let (mut v, ctl) = stopped_voice(&clip);
    v.building.push_back(Batch { seq: 4, parts: vec![std::thread::spawn(Vec::new)], asked: std::time::Instant::now(), count: 0 });
    v.settle_stops(Some(4));
    while v.hand_over().is_empty() {
        std::thread::yield_now();
    }
    assert!(ctl.stop.load(Ordering::Relaxed) && v.waiting.is_empty());
}

/// A voice through `p`, of a steady level 1 (its matrix the one at the listener), placed at `at` when given.
fn voice_through(clip: &Arc<Clip>, p: Placement, at: Option<[f32; 3]>, media_gain: f32) -> Ready {
    let mut c = VoiceCtl::idle(Arc::default());
    c.level.store(1f32.to_bits(), Ordering::Relaxed);
    c.matrix = p.listener_matrix(usize::from(clip.channels));
    c.media_gain = media_gain;
    if let Some(at) = at {
        c.placement = Some(Arc::new(p));
        c.place.write(at, LISTENER_AXES);
    }
    let ctl = Arc::new(c);
    Ready { src: VoiceSource::new(clip.clone(), ctl.clone(), 0, None, None), ctl }
}

/// The first `frames` frames the output makes of one voice.
fn mixed(r: Ready, frames: usize) -> Vec<f32> {
    let (tx, rx) = channel();
    let o = OutputSource::new(rx, Arc::new(Meter::new()), Arc::default());
    send_batch(&tx, vec![r]);
    o.take(2 * frames).collect()
}

/// A placed voice of a steady level as the output mixes it, its emitter moved each block (as the game writes it each
/// frame) from hard left to hard right round the front, on a stereo route (T5g's planar panner): fully left at -90
/// degrees, 0.7071 / 0.7071 straight ahead, fully right at +90, and no gain ever steps by more than 1 % from one frame
/// to the next (each is ramped over its block). Straight ahead, a placed mono voice gives exactly the samples a voice
/// not positioned in space gives (2D, direct assignment: 0.7071 on both).
#[test]
fn a_moving_emitter_pans_smoothly() {
    use se_core::elite_sound::Route;
    let level = 0.25f32;
    let clip = Arc::new(wav(&vec![(level * 32768.0) as i16; 48000]));
    let spatial = || Placement::routed(Route::default(), true, None);
    let (tx, rx) = channel();
    let mut out = OutputSource::new(rx, Arc::new(Meter::new()), Arc::default());
    let r = voice_through(&clip, spatial(), Some([-3.0, 0.0, 0.0]), 1.0);
    let moving = r.ctl.clone();
    send_batch(&tx, vec![r]);
    let mut got: Vec<f32> = Vec::new();
    let blocks = 60;
    for k in 0..=blocks {
        // Round the front at 3 m: from -90 to +90 degrees.
        let a = (-90.0 + 180.0 * k as f32 / blocks as f32).to_radians();
        moving.place.write([3.0 * a.sin(), 0.0, -3.0 * a.cos()], LISTENER_AXES);
        got.extend(out.by_ref().take(2 * BLOCK));
    }
    got.extend(out.by_ref().take(4 * BLOCK));
    let gains: Vec<[f32; 2]> = got.chunks_exact(2).map(|f| [f[0] / level, f[1] / level]).collect();
    let first = gains[BLOCK];
    let last = *gains.last().unwrap();
    assert!((first[0] - 1.0).abs() < 1e-3 && first[1].abs() < 1e-3, "hard left first: {first:?}");
    assert!(last[0].abs() < 1e-3 && (last[1] - 1.0).abs() < 1e-3, "hard right last: {last:?}");
    let mid = gains[gains.len() / 2 - BLOCK];
    let h = std::f32::consts::FRAC_1_SQRT_2;
    assert!((mid[0] - h).abs() < 0.1 && (mid[1] - h).abs() < 0.1, "near the middle: {mid:?}");
    let step = gains.windows(2).map(|w| (w[1][0] - w[0][0]).abs().max((w[1][1] - w[0][1]).abs())).fold(0.0f32, f32::max);
    assert!(step <= 0.01, "a gain stepped by {step} in one frame");
    // Straight ahead: the same bits as a voice not positioned in space.
    let bits = |v: Vec<f32>| v.into_iter().map(f32::to_bits).collect::<Vec<u32>>();
    let ahead = bits(mixed(voice_through(&clip, spatial(), Some([0.0, 0.0, -2.0]), 1.0), 4 * BLOCK));
    let flat = bits(mixed(voice_through(&clip, Placement::routed(Route::default(), false, None), None, 1.0), 4 * BLOCK));
    assert_eq!(ahead, flat);
    assert_eq!(f32::from_bits(flat[2 * BLOCK]), level * 0.70710677);
}

/// A stereo voice with a place but no spatialisation keeps both its channels (the T5d-5 review: a placed voice's matrix
/// was a mono one whatever its channels, so a stereo one lost its right channel), on either route.
#[test]
fn a_placed_stereo_voice_keeps_both_channels() {
    use se_core::elite_sound::{Layout, Route};
    let (l, r) = (0.25f32, -0.5f32);
    let frames: Vec<i16> = (0..4800).flat_map(|_| [(l * 32768.0) as i16, (r * 32768.0) as i16]).collect();
    let clip = Arc::new(wav_of(&frames, 2));
    for layout in [Layout::Stereo, Layout::Height714] {
        let p = Placement::routed(Route { layout, ..Route::default() }, false, None);
        let got = mixed(voice_through(&clip, p, Some([-4.0, 0.0, -1.0]), 1.0), 4 * BLOCK);
        assert!(got.chunks_exact(2).all(|f| f[0] == l && f[1] == r), "{layout:?}: {:?}", &got[..4]);
    }
}

/// Only the frame rate changing (the game writing a still emitter's place every block, every fourth, or once) changes
/// nothing the output makes: the same bits, on a 7.1.4 route.
#[test]
fn the_frame_rate_changes_nothing() {
    use se_core::elite_sound::{Layout, Route};
    let clip = Arc::new(wav(&(0..9600).map(|i| ((f64::from(i) * 0.05).sin() * 8000.0) as i16).collect::<Vec<_>>()));
    let at = [2.0, -1.0, -3.0];
    let runs: Vec<Vec<u32>> = [1, 4, 1000]
        .iter()
        .map(|every| {
            let r = voice_through(&clip, Placement::routed(Route { layout: Layout::Height714, ..Route::default() }, true, None), Some(at), 1.0);
            let ctl = r.ctl.clone();
            let (tx, rx) = channel();
            let mut o = OutputSource::new(rx, Arc::new(Meter::new()), Arc::default());
            send_batch(&tx, vec![r]);
            let mut got = Vec::new();
            for k in 0..32 {
                if k % every == 0 {
                    ctl.place.write(at, LISTENER_AXES);
                }
                got.extend(o.by_ref().take(2 * BLOCK).map(f32::to_bits));
            }
            got
        })
        .collect();
    assert!(runs.windows(2).all(|w| w[0] == w[1]));
    assert!(runs[0].iter().any(|b| *b != 0));
}

/// The recording's own gain (`akd_gain_2`) goes with the voice's level, after its effects (Elite's make-up gain,
/// 0x144a78c80): with a Guitar Distortion on the voice, the recording goes into the distortion as it is and 1.414 x what
/// the distortion makes of it comes out, which is not what 1.414 x the recording would make.
#[test]
fn the_recordings_gain_comes_after_the_effects() {
    let tone: Vec<i16> = (0..4800).map(|i| ((std::f64::consts::TAU * 440.0 * f64::from(i) / 48000.0).sin() * 12000.0) as i16).collect();
    let clip = Arc::new(wav(&tone));
    let d = DistortionNow { pre: [EqNow::OFF; 3], post: [EqNow::OFF; 3], kind: filter::DISTORTION_OVERDRIVE, drive: 60.0, tone: 50.0, rectification: 0.0, level: 1.0, wet: 100.0 };
    let g = std::f32::consts::SQRT_2;
    let c = ctl();
    let mut c = Arc::into_inner(c).unwrap();
    c.media_gain = g;
    c.fx.write(&[FxNow::Distortion(d)]);
    let got: Vec<f32> = VoiceSource::new(clip, Arc::new(c), 0, Some(1), None).collect();
    let run = |pre: f32, post: f32| -> Vec<f32> {
        let mut p = Distortion::new(1, OUTPUT_RATE);
        p.set(&d);
        tone.iter().map(|s| {
            let mut f = [f32::from(*s) / 32768.0 * pre];
            p.frame(&mut f);
            f[0] * post
        }).collect()
    };
    let (before, after) = (run(g, 1.0), run(1.0, g));
    assert!(got.iter().zip(&after).all(|(a, b)| (a - b).abs() < 1e-6), "the gain comes after the distortion");
    assert!(got.iter().zip(&before).any(|(a, b)| (a - b).abs() > 1e-3), "and the order matters");
}

/// A Tone Generator voice plays the generator's samples (at speed 1 the resampler takes each frame as it is), to the
/// generator's own end; its noise state is the clip's, shared.
#[test]
fn a_tone_generator_voice_plays_the_generators_samples() {
    use se_core::elite_sound::tone::{ToneParams, NOISE_SEED};
    let p = ToneParams::from_block("000010c100007a4400007a4400000000000000000000000000000000000000000004000000010000000000803f000000000000000000004040000000000000003f04000000").unwrap();
    let noise = Arc::new(AtomicU32::new(NOISE_SEED));
    let clip = Arc::new(Clip { source: ClipSource::Tone(p, noise.clone()), file: "tone".into(), frames: u64::MAX, channels: 1, rate: 48000 });
    let got: Vec<f32> = VoiceSource::new(clip, ctl(), 0, Some(1), None).collect();
    let mut g = ToneGen::new(&p, 48000, 1);
    let mut seed = NOISE_SEED;
    let want: Vec<f32> = std::iter::from_fn(|| g.next(&mut seed)).collect();
    assert_eq!(got.len(), 168_000);
    assert!(got == want, "the generator's samples");
    assert_eq!(noise.load(Ordering::Relaxed), seed, "the shared noise state moved on with it");
}

/// The ship's data: the master's plug-in is handed to the voices and runs on the output's sum (the output's samples are
/// the chain's of the plain mix, bit for bit), a new output starting it from rest; the four Tone Generators are clips
/// and play their lengths.
#[test]
#[ignore]
fn the_ships_master_plug_in_and_tones_play() {
    let l = super::super::load::load().unwrap_or_else(|(f, e)| panic!("{f}: {e}"));
    let m = se_core::elite_sound::Mixer::new(l.bank.clone(), 1);
    let suite = m.master_suite().expect("the master's plug-in in the data");
    let tone: Vec<i16> = (0..48000).map(|i| ((std::f64::consts::TAU * 440.0 * f64::from(i) / 48000.0).sin() * 3000.0) as i16).collect();
    let clip = Arc::new(wav(&tone));
    let render = |master: Option<MasterChain>| -> Vec<f32> {
        let (tx, rx) = channel();
        let o = OutputSource::new(rx, Arc::new(Meter::new()), Arc::default()).mastered(master);
        let c = ctl();
        send_batch(&tx, vec![Ready { src: VoiceSource::new(clip.clone(), c.clone(), 0, Some(1), None), ctl: c }]);
        o.take(2 * 40_000).collect()
    };
    let chain = MasterChain::new(suite).unwrap();
    let mut want = render(None);
    chain.clone().process(&mut want);
    assert!(render(Some(chain.clone())) == want, "the output's samples are the chain's");
    assert!(render(Some(chain)) == want, "a second output starts from rest");
    let v = Voices::with_master(Some(suite));
    assert!(v.master.is_some());
    for (src, frames) in [(0x11681f29u32, 408_000usize), (0x37399b95, 192_000), (0x12cbc351, 168_000)] {
        let c = l.clips.get(&se_core::elite_sound::Id(src)).unwrap_or_else(|| panic!("tone {src:08x}"));
        assert!(matches!(c.source, ClipSource::Tone(..)));
        assert_eq!(VoiceSource::new(c.clone(), ctl(), 0, Some(1), None).count(), frames, "{src:08x}");
    }
    assert!(l.clips.contains_key(&se_core::elite_sound::Id(0x28952f3b)));
    // The canopy's breach (CockpitCrack_Blowout, as the triggers set it) under the cockpit's bed: its switch containers
    // pick the 6 kHz sine (06afcec2) and the noise burst (0d487521), heard voices played through their clips.
    let mut m = se_core::elite_sound::Mixer::new(l.bank.clone(), 1);
    m.set_state("CockpitCrack", "CockpitCrack_Blowout");
    m.post("Front_Centre_SharedCockpit_b", 1).unwrap();
    let mut heard = std::collections::BTreeMap::new();
    for k in 0..30 {
        for u in m.step(if k == 0 { 0.0 } else { 1.0 / 60.0 }) {
            if let se_core::elite_sound::Output::Synth { source } = u.output {
                heard.entry(source.0).or_insert((20.0 * u.gain.max(1e-9).log10(), u.virtual_voice, u.start.is_some()));
            }
        }
    }
    eprintln!("Tone Generators the breach starts (source: gain dB, virtual, started): {heard:x?}");
    assert!(heard.contains_key(&0x11681f29) && heard.contains_key(&0x37399b95), "{heard:x?}");
}

/// What the master's plug-in costs the audio thread (CPU ms a second of audio): 30 looping voices of the longest
/// recordings mixed by the output with and without it, three rounds alternated, and the chain alone on a second of
/// noise. `cargo test -p se_engine --profile agent master_chain_cost -- --ignored --nocapture`.
#[test]
#[ignore]
fn master_chain_cost() {
    let l = super::super::load::load().unwrap_or_else(|(f, e)| panic!("{f}: {e}"));
    let m = se_core::elite_sound::Mixer::new(l.bank.clone(), 1);
    let chain = MasterChain::new(m.master_suite().expect("the master's plug-in")).unwrap();
    let mut clips: Vec<Arc<Clip>> = l.clips.values().filter(|c| matches!(c.source, ClipSource::Recorded(_))).cloned().collect();
    clips.sort_by_key(|c| (std::cmp::Reverse(c.frames * u64::from(c.channels)), c.file.clone()));
    let secs = 10usize;
    let render = |master: Option<MasterChain>| -> f64 {
        let (tx, rx) = channel();
        let o = OutputSource::new(rx, Arc::new(Meter::new()), Arc::default()).mastered(master);
        let batch = clips.iter().take(30).map(|c| {
            let k = ctl();
            Ready { src: VoiceSource::new(c.clone(), k.clone(), 0, None, None), ctl: k }
        });
        send_batch(&tx, batch.collect());
        let t = std::time::Instant::now();
        let s: f32 = o.take(2 * 48_000 * secs).map(f32::abs).sum();
        std::hint::black_box(s);
        t.elapsed().as_secs_f64() * 1000.0 / secs as f64
    };
    for round in 1..=3 {
        let (a, b) = (render(None), render(Some(chain.clone())));
        eprintln!("round {round}: 30 voices {a:.1} ms a second of audio without the master's plug-in, {b:.1} with it ({:+.1})", b - a);
    }
    let mut c = chain.clone();
    let mut buf: Vec<f32> = (0..2 * 48_000 * secs).map(|i| (((i * 7919) % 2000) as f32 / 1000.0 - 1.0) * 0.05).collect();
    let t = std::time::Instant::now();
    for part in buf.chunks_mut(2 * BLOCK) {
        c.process(part);
    }
    eprintln!("the chain alone: {:.2} ms a second of audio", t.elapsed().as_secs_f64() * 1000.0 / secs as f64);
    std::hint::black_box(&buf);
}

/// The block path against the frame-at-a-time path it replaced (kept here only): a supercruise entry's heard voices
/// with their chains (`supercruise_entry`: filters, EQ bands, distortions, mono and stereo, loops) rendered for 4 s of
/// audio both ways and mixed in the same order give the same samples (the largest difference is printed: float noise
/// at most, from a voice's removal reordering the sum a few frames apart; it is 0 while no voice ends).
#[test]
#[ignore]
fn blocks_sound_as_frames_did() {
    // The old path: a frame through the chain, a sample a channel (the code before T5d-4).
    fn old_frame(s: &mut VoiceSource, since_step: &mut u32, out: &mut Vec<f32>) -> bool {
        if s.over {
            return false;
        }
        if *since_step == 0 {
            s.step_controls();
        }
        *since_step = (*since_step + 1) % RAMP_FRAMES;
        s.advance();
        let k = s.phase as f32;
        s.level += s.level_step;
        let mut work: Vec<f32> = s.cur.iter().zip(&s.nxt).map(|(a, b)| (a + (b - a) * k) * s.ctl.media_gain).collect();
        for (c, x) in work.iter_mut().enumerate() {
            for f in &mut s.filters {
                if let (Some(co), Some(sec)) = (&f.coefs, f.channels.get_mut(c)) {
                    *x = sec.run(co, *x);
                }
            }
        }
        for stage in &mut s.stages[..s.stages_n] {
            match stage.now {
                FxNow::Eq(_) => {
                    for (c, y) in work.iter_mut().enumerate() {
                        for b in &mut stage.bands {
                            if let (Some(co), Some(sec)) = (&b.coefs, b.channels.get_mut(c)) {
                                *y = sec.run(co, *y);
                            }
                        }
                    }
                }
                FxNow::Distortion(_) => stage.dist.frame(&mut work),
                FxNow::Off => {}
            }
        }
        out.clear();
        out.extend(work.iter().map(|y| if y.is_finite() && y.abs() <= filter::CHAIN_BOUND { y * s.level } else { 0.0 }));
        s.phase += f64::from(s.clip.rate) / f64::from(OUTPUT_RATE) * f64::from(s.speed.now);
        true
    }
    let set = supercruise_entry(80);
    let meter = Arc::new(Meter::new());
    let frames = 48000 * 4;
    let mut old: Vec<(VoiceSource, u32, bool)> = set.iter().map(|(c, s, u)| (built(c, s, u, &meter).src, 0, true)).collect();
    let mut want = vec![0.0f32; 2 * frames];
    let mut o = Vec::new();
    for f in want.chunks_exact_mut(2) {
        for (s, since, live) in &mut old {
            if *live && old_frame(s, since, &mut o) {
                // (Through the voice's matrix, as `mix_through` does it.)
                let m = s.ctl.matrix;
                f[0] += o[0] * m[0][0];
                f[1] += o[0] * m[0][1];
                if let Some(r) = o.get(1) {
                    f[0] += r * m[1][0];
                    f[1] += r * m[1][1];
                }
            } else {
                *live = false;
            }
        }
    }
    let (tx, rx) = channel();
    let mut out = OutputSource::new(rx, meter.clone(), Arc::default());
    // (The output pops a batch from its end: reversed, it keeps the set's order, as the old mix above has it.)
    send_batch(&tx, set.iter().rev().map(|(c, s, u)| built(c, s, u, &meter)).collect());
    let got: Vec<f32> = out.by_ref().take(2 * frames).collect();
    let worst = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    let same = got.iter().zip(&want).filter(|(a, b)| a.to_bits() == b.to_bits()).count();
    let peak = want.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    eprintln!("{} voices, {frames} frames: {same} of {} samples the same bits, the largest difference {worst:e} (the mix's peak {peak:.3})", set.len(), got.len());
    assert!(worst <= peak * 1e-6, "the block path differs by {worst}");
}

/// A voice's effects run after its filters, each the exe's: a voice with one EQ band (a peak of -6 dB at 1 kHz) gives
/// what that section gives the recording; a band that is off, or a table read half-written, changes nothing; a Guitar
/// Distortion stage gives what `filter::Distortion` gives, and its values cross the table whole.
#[test]
fn a_voices_effects_shape_it() {
    let tone: Vec<i16> = (0..9600).map(|i| ((std::f64::consts::TAU * 1000.0 * f64::from(i) / 48000.0).sin() * 16000.0) as i16).collect();
    let clip = Arc::new(wav(&tone));
    let peak = EqNow { on: true, filter: Some(EqFilter::PeakingEq), frequency: 1000.0, gain_db: -6.0, q: 1.0 };
    let c = ctl();
    c.fx.write(&[FxNow::Eq([EqNow::OFF, peak, EqNow::OFF])]);
    let shaped: Vec<f32> = VoiceSource::new(clip.clone(), c, 0, Some(1), None).collect();
    let co = filter::eq_coefs(EqFilter::PeakingEq, 1000.0, -6.0, 1.0, OUTPUT_RATE).unwrap();
    let mut sec = Section::default();
    let expected: Vec<f32> = tone.iter().map(|s| sec.run(&co, f32::from(*s) / 32768.0)).collect();
    assert_eq!(shaped.len(), expected.len());
    assert!(shaped.iter().zip(&expected).all(|(a, b)| (a - b).abs() < 1e-6), "the band is the exe's section");
    let rms = |v: &[f32]| (v[4800..].iter().map(|x| f64::from(*x).powi(2)).sum::<f64>() / 4800.0).sqrt();
    let plain: Vec<f32> = VoiceSource::new(clip.clone(), ctl(), 0, Some(1), None).collect();
    let db = 20.0 * (rms(&shaped) / rms(&plain)).log10();
    assert!((db + 6.0).abs() < 0.1, "-6 dB at the peak: {db:.2}");
    let off = ctl();
    off.fx.write(&[FxNow::Eq([EqNow { on: false, ..peak }; 3]), FxNow::Off]);
    let untouched: Vec<f32> = VoiceSource::new(clip.clone(), off, 0, Some(1), None).collect();
    assert_eq!(untouched, plain);
    // A distortion: the voice's stage is the filter's processor, sample for sample.
    let d = DistortionNow { pre: [peak, EqNow::OFF, EqNow::OFF], post: [EqNow::OFF; 3], kind: filter::DISTORTION_OVERDRIVE, drive: 30.0, tone: 40.0, rectification: 20.0, level: 0.8, wet: 48.0 };
    let dc = ctl();
    dc.fx.write(&[FxNow::Distortion(d)]);
    let distorted: Vec<f32> = VoiceSource::new(clip, dc, 0, Some(1), None).collect();
    let mut p = Distortion::new(1, OUTPUT_RATE);
    p.set(&d);
    let want: Vec<f32> = tone.iter().map(|s| {
        let mut f = [f32::from(*s) / 32768.0];
        p.frame(&mut f);
        f[0]
    }).collect();
    assert!(distorted.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-6), "the stage is the processor");
    // (A reader that meets the table mid-write keeps what it had; a distortion's values cross it whole.)
    let t = FxTable::default();
    t.write(&[FxNow::Eq([peak; 3]), FxNow::Distortion(d)]);
    let mut seen = 0;
    let mut out = [FxNow::Off; MAX_STAGES];
    assert_eq!(t.read(&mut seen, &mut out), Some(2));
    assert_eq!((out[0], out[1]), (FxNow::Eq([peak; 3]), FxNow::Distortion(d)));
    assert_eq!(t.read(&mut seen, &mut out), None, "unchanged");
    t.seq.0.fetch_add(1, Ordering::AcqRel);
    assert_eq!(t.read(&mut seen, &mut out), None, "being written");
}

/// The sub-mix in the output, on a made-up voice (a 1 kHz tone, mono, on FL and FR at 0.7071 as a voice at the listener
/// on a 7.1.4 route is, through Elite's fold to 0.7071 on each side): with the compressor's gain held at 1 the samples
/// are the voice mixed straight through its folded matrix, times the gain after the compressor; quiet, the compressor
/// gives its gain at rest and counts nothing; 17 dB over its threshold it reduces and counts; a second output starts
/// from rest; the voice runs only its effects before the compressor.
#[test]
fn the_sub_mix_mixes_its_voices_and_compresses_their_sum() {
    let tone: Vec<i16> = (0..48000).map(|i| ((std::f64::consts::TAU * 1000.0 * f64::from(i) / 48000.0).sin() * 20000.0) as i16).collect();
    let clip = Arc::new(wav(&tone));
    let p = CompressorNow { threshold_db: -35.5, ratio: 20.0, attack_s: 0.001, release_s: 0.2, output_gain: 1.0, process_lfe: true, channel_link: true };
    let ctl = Arc::new(BusCtl::default());
    let now = BusNow { compressor: p, compressor_on: true, fx: Vec::new(), gain: 0.5 };
    ctl.update(&now, 1.0, &mut None, &mut Vec::new());
    let t = SubmixTemplate { comp: Compressor::new(p).unwrap(), init: p, ctl };
    let mut rows = [[0.0f32; 12]; 2];
    rows[0][0] = std::f32::consts::FRAC_1_SQRT_2;
    rows[0][1] = std::f32::consts::FRAC_1_SQRT_2;
    let render = |level: f32, bus: bool, unity: bool| -> (Vec<f32>, Arc<Meter>) {
        let (tx, rx) = channel();
        let meter = Arc::new(Meter::new());
        let mut o = OutputSource::new(rx, meter.clone(), Arc::default());
        if bus {
            o = o.with_bus(Some(&t));
            o.bus.as_mut().unwrap().unity = unity;
        }
        let mut c = VoiceCtl::idle(meter.clone());
        c.level.store(level.to_bits(), Ordering::Relaxed);
        c.matrix = [[std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2], [0.0, 0.0]];
        if bus {
            c.bus = Some(rows);
            c.voice_stages = 0;
        }
        let c = Arc::new(c);
        // (An EQ after the compressor in the voice's table: run only when the voice is mixed straight.)
        c.fx.write(&[FxNow::Eq([EqNow { on: true, filter: Some(EqFilter::PeakingEq), frequency: 1000.0, gain_db: -6.0, q: 1.0 }, EqNow::OFF, EqNow::OFF])]);
        send_batch(&tx, vec![Ready { src: VoiceSource::new(clip.clone(), c.clone(), 0, Some(1), None), ctl: c }]);
        (o.take(2 * 40_000).collect(), meter)
    };
    let (straight, _) = render(0.5, false, false);
    let plain = plain_mix(&clip);
    let (held, _) = render(1.0, true, true);
    let worst = held.iter().zip(&plain).map(|(a, b)| (a - b * 0.5).abs()).fold(0.0f32, f32::max);
    assert!(worst < 1e-6, "held: the voice through its folded matrix times the gain after: {worst}");
    assert!(straight.iter().zip(&held).any(|(a, b)| (a - b).abs() > 1e-3), "mixed straight, the voice ran the EQ the sub-mix leaves to the bus");
    // Quiet (-60 dB): the gain at rest, nothing counted.
    let (quiet, m) = render(0.001, true, false);
    let (quiet_held, _) = render(0.001, true, true);
    let r = quiet.iter().zip(&quiet_held).filter(|(_, b)| b.abs() > 1e-6).map(|(a, b)| a / b).fold(0.0f32, f32::max);
    assert!((r / compressor::rest_gain() - 1.0).abs() < 1e-4, "quiet: {r}");
    assert_eq!(m.bus_reduced.load(Ordering::Relaxed), 0);
    assert!(m.bus_frames.load(Ordering::Relaxed) >= 40_000);
    // Loud: its 12-channel reading about 17 dB over the threshold (-18 dB): about 16 dB down once settled, counted.
    let (loud, m) = render(1.0, true, false);
    let (loud_held, _) = render(1.0, true, true);
    let rms = |v: &[f32]| (v[60_000..].iter().map(|x| f64::from(*x).powi(2)).sum::<f64>() / 20_000.0).sqrt();
    let down = 20.0 * (rms(&loud_held) / rms(&loud)).log10();
    let reduced = m.bus_reduced.load(Ordering::Relaxed);
    let most = CompressorCounts { frames: 0, reduced: 0, least_gain: f32::from_bits(m.bus_least.load(Ordering::Relaxed)), guarded: 0 }.most_db();
    eprintln!("the made-up voice 17 dB over: {down:.2} dB down, {reduced} frames reduced, {most:.2} dB at most");
    assert!(down > 10.0 && reduced > 30_000 && most > 10.0);
    // A second output starts from rest: the same samples.
    assert_eq!(render(1.0, true, false).0, loud);
}

/// The made-up voice of `the_sub_mix_mixes_its_voices_and_compresses_their_sum` mixed straight, at level 1, through
/// 0.7071 on each side (what its rows fold to) and no effect.
fn plain_mix(clip: &Arc<Clip>) -> Vec<f32> {
    let (tx, rx) = channel();
    let o = OutputSource::new(rx, Arc::new(Meter::new()), Arc::default());
    let mut c = VoiceCtl::idle(Arc::default());
    c.level.store(1f32.to_bits(), Ordering::Relaxed);
    c.matrix = [[std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2], [0.0, 0.0]];
    let c = Arc::new(c);
    send_batch(&tx, vec![Ready { src: VoiceSource::new(clip.clone(), c.clone(), 0, Some(1), None), ctl: c }]);
    o.take(2 * 40_000).collect()
}

/// The shipped data's sub-mix: the supercruise layers' bus aa299971, its compressor 87c72d00 in slot 3 (-35.5 dB,
/// 20:1, 1 ms, 0.2 s, 0 dB, linked, LFE counted), after it the EQs of 6642f59a, 8033014d and 13d02225 and the master's
/// limiter and plug-in; and for every voice of it the mixer hands out (every shipped event posted at once), its gain up
/// to the compressor times the gain after it is its whole gain, and it runs fewer effects than its way holds.
#[test]
fn the_shipped_sub_mix_is_the_supercruise_bus() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/mods/sidewinder/sounds.json");
    let bank = Arc::new(se_core::elite_sound::parse_sounds(&std::fs::read(path).unwrap()).unwrap());
    let sub = bank.submix().expect("a sub-mix in the shipped data");
    assert_eq!((sub.bus.0, sub.slot, sub.effect.0), (0xaa29_9971, 3, 0x87c7_2d00));
    let after: Vec<u32> = sub.after.iter().map(|s| s.effect.0).collect();
    let sounds = bank.file.objects.keys().filter(|id| bank.submix_stages(**id).is_some()).count();
    eprintln!("{sounds} Sounds mix into the sub-mix; after the compressor: {:x?}", sub.after.iter().map(|s| (s.holder.0, s.slot, s.effect.0)).collect::<Vec<_>>());
    assert!(after.starts_with(&[0x42f4_430c, 0x032f_2e08, 0xe10a_083f]), "{after:x?}");
    let mut m = Mixer::new(bank.clone(), 1);
    let now = m.bus_now().unwrap();
    let p = now.compressor;
    assert_eq!((p.threshold_db, p.ratio, p.attack_s, p.release_s, p.output_gain, p.process_lfe, p.channel_link), (-35.5, 20.0, 0.001, 0.2, 1.0, true, true));
    assert!(now.compressor_on && now.gain.is_finite() && now.gain > 0.0);
    for name in bank.file.ship_events.clone() {
        let _ = m.post(&name, 1);
    }
    let mut seen = 0;
    for _ in 0..30 {
        let updates = m.step(0.05).to_vec();
        let after = m.bus_now().unwrap().gain;
        for u in updates {
            let Some(b) = &u.bus else { continue };
            seen += 1;
            assert!(b.stages < u.fx.len() || u.fx.is_empty(), "voice {}: {} of {} effects on the voice", u.voice, b.stages, u.fx.len());
            assert!((b.gain * after - u.gain).abs() <= 1e-5 * u.gain.max(1e-6), "voice {}: {} x {after} against {}", u.voice, b.gain, u.gain);
        }
    }
    eprintln!("{seen} updates of voices of the sub-mix checked");
    assert!(seen > 0);
}

/// Every shipped sound's effects fit a voice's table, and the largest gain its chain can give a full-scale input (the
/// positive gains of every EQ band and output level on its way, at their clamps where a curve sets them; a distortion's
/// level times the larger of its dry path and twice its wet path's bands; the filters' overshoot as 6 dB) stays far
/// under the chain's guard (`filter::CHAIN_BOUND`), so the guard cannot mute a legitimate boost.
#[test]
fn every_sounds_chain_fits() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/mods/sidewinder/sounds.json");
    let bank = se_core::elite_sound::parse_sounds(&std::fs::read(path).unwrap()).unwrap();
    let most = bank.file.objects.keys().map(|id| bank.fx_stages(*id).len()).max().unwrap_or(0);
    use se_core::elite_sound::data::{Accumulation, EqBand, Effect};
    // The most a parameter reaches: its block value, or its curves' most (an exclusive curve's, or the block value plus
    // each additive curve's most), held to the plug-in's clamp.
    let reach = |e: &Effect, p: u32, base: f64, hi: f64| {
        let curves: Vec<_> = e.rtpc.iter().filter(|r| r.param_id == p).collect();
        let top = |r: &&se_core::elite_sound::data::Rtpc| r.points.iter().map(|q| q.y).fold(f64::MIN, f64::max);
        let v = match curves.iter().find(|r| r.accumulation == Accumulation::Exclusive) {
            Some(r) => top(r),
            None => base + curves.iter().map(top).sum::<f64>(),
        };
        if curves.is_empty() { v } else { v.min(hi) }
    };
    let band_db = |e: &Effect, b: &EqBand, p: u32, hi: f64| {
        let shaping = matches!(b.filter, EqFilter::PeakingEq | EqFilter::LowShelf | EqFilter::HiShelf) || e.rtpc.iter().any(|r| r.param_id == p);
        let on = b.on || e.rtpc.iter().any(|r| r.param_id == p + 4);
        if on && shaping { reach(e, p + 1, b.gain_db, hi).max(0.0) } else { 0.0 }
    };
    let mut worst = (0.0f64, se_core::elite_sound::Id(0));
    for id in bank.file.objects.keys() {
        let mut db = 6.0;
        for st in bank.fx_stages(*id) {
            let Some(e) = bank.file.effects.get(&st.effect) else { continue };
            if let Some(eq) = &e.eq {
                db += eq.bands.iter().enumerate().map(|(k, b)| band_db(e, b, 5 * k as u32, 24.0)).sum::<f64>();
                db += reach(e, 15, eq.output_level_db, 24.0).max(0.0);
            }
            if let Some(d) = &e.distortion {
                let at = |k: usize| ((k / 3) * 30 + (k % 3) * 10) as u32;
                let pre: f64 = d.pre_eq.iter().enumerate().map(|(k, b)| band_db(e, b, at(k), 48.0)).sum();
                let post: f64 = d.post_eq.iter().enumerate().map(|(k, b)| band_db(e, b, at(k + 3), 48.0)).sum();
                let wet = 6.0 + post + if d.distortion == filter::DISTORTION_NONE { pre } else { 0.0 };
                db += wet.max(0.0) + reach(e, 64, d.output_level_db, 24.0).max(0.0);
            }
            if let Some(l) = &e.limiter {
                db += reach(e, 4, l.output_level_db, 24.0).max(0.0);
            }
        }
        if db > worst.0 {
            worst = (db, *id);
        }
    }
    let bound = 20.0 * f64::from(filter::CHAIN_BOUND).log10();
    eprintln!("the most effects on a shipped sound's way: {most}; the largest chain gain {:.1} dB ({}), the guard at {bound:.0} dB", worst.0, worst.1);
    assert!(most <= MAX_STAGES, "{most} stages");
    assert!(worst.0 + 12.0 < bound, "{} can reach {:.1} dB", worst.1, worst.0);
}

/// The Guitar Distortions the data puts on buses (the GUI bus 368d104e, the Voice bus d4fc004a) are not linear, so per
/// voice they would be wrong where they distort: but their wet share is 0 at their game parameters' defaults, and
/// nothing the ship does sets those (a flight with every trigger: the boost, flight assist, supercruise trips, a jump),
/// so where the mod plays them each is its output level and DC blocker alone, linear, and per voice is exact.
#[test]
#[ignore]
fn every_effect_on_a_bus_is_linear_where_it_acts() {
    let mut r = Run::new(false);
    let mut v = Run::flying();
    r.hold(&v, 3.0);
    v.flight_assist = false;
    r.hold(&v, 1.0);
    v.flight_assist = true;
    v.boost = 2;
    r.hold(&v, 2.0);
    v.boost = 0;
    r.hold(&v, 1.0);
    r.supercruise_trip(5.0, 3.0);
    r.jump_trip(3.0);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/mods/sidewinder/sounds.json");
    let bank = se_core::elite_sound::parse_sounds(&std::fs::read(path).unwrap()).unwrap();
    let mut checked = 0;
    for (sound, _) in bank.file.objects.iter().filter(|(_, o)| matches!(o, se_core::elite_sound::Object::Sound(_))) {
        for st in bank.fx_stages(*sound).iter().filter(|st| st.on_bus) {
            let Some(e) = bank.file.effects.get(&st.effect).filter(|e| e.distortion.is_some()) else { continue };
            let d = e.distortion.as_ref().unwrap();
            let mut wet = d.wet_dry;
            for c in e.rtpc.iter().filter(|c| c.param_id == se_core::elite_sound::GD_PARAM_WET) {
                let def = bank.file.game_syncs.game_parameters.get(&c.game_parameter.id).map_or(0.0, |g| g.default);
                let now = f64::from(r.mixer.game_parameter_id(c.game_parameter.id, None));
                assert!((now - def).abs() < 1e-6, "{}: game parameter {} was set ({now}, default {def})", st.effect, c.game_parameter.id);
                wet += se_core::elite_sound::curve::eval(&c.points, c.scaling, def);
            }
            assert!(wet.abs() < 1e-9, "the distortion {} on bus {} has a wet share of {wet} where the mod plays it", st.effect, st.holder);
            checked += 1;
        }
    }
    eprintln!("{checked} sound ways through a bus's distortion, each at a wet share of 0");
    assert!(checked > 0);
}

/// The two silent objects Elite's own banks grow (`round_trips_leave_the_same_voices_playing`): by emitter and object.
const GROWING: [(u32, Id); 2] = [(0x100, Id(0x1223_e7e9)), (0x205, Id(0x06a6_2f20))];

/// A long session (the review's finding): supercruise round trips with a boost after each, through the real triggers
/// and mixer, and the voices built as the game builds them (heard ones only). After 50 and 500 trips the voices playing
/// (heard or virtual), the voices built (heard) and a boost's builds stay what they were after the first trip, within a
/// few voices, and the frame's cost (the triggers and the mixer, median over 2 s) stays bounded; the silent objects the
/// banks grow (`GROWING`, four a trip) are printed: they cost no voice.
#[test]
#[ignore]
fn a_long_session_stays_bounded() {
    let mut r = Run::new(false);
    let mut v = Run::flying();
    v.dt = 1.0 / 60.0;
    r.hold(&v, 5.0);
    let step_ms = |r: &mut Run, v: &ShipView, secs: f64| {
        let mut t = Vec::new();
        for _ in 0..(secs / v.dt).round() as usize {
            let t0 = std::time::Instant::now();
            r.frame(v);
            t.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
        t.sort_by(f64::total_cmp);
        t[t.len() / 2]
    };
    // After the first trip: (voices playing, voices built, a boost's builds, the frame's median ms).
    let mut first: Option<(usize, usize, usize, f64)> = None;
    for trip in 1..=500 {
        r.supercruise_trip(2.0, 1.0);
        let builds = r.builds;
        let mut b = Run::flying();
        b.dt = v.dt;
        b.boost = 2;
        r.hold(&b, 0.5);
        let boost_builds = r.builds - builds;
        let boost_voices = r.playing.len();
        b.boost = 0;
        r.hold(&b, 0.5);
        if [1, 50, 500].contains(&trip) {
            let ms = step_ms(&mut r, &v, 2.0);
            let objects = r.mixer.playing_objects();
            let idle = objects.iter().filter(|o| GROWING.contains(o)).count();
            eprintln!(
                "after {trip} trips: {} objects playing ({idle} of them the banks' growing silent ones), {} voices ({} built), a boost built {boost_builds} voices with {boost_voices} voices in all; frame (triggers + mixer) median {ms:.3} ms",
                objects.len(),
                r.playing.len(),
                r.built.len()
            );
            let now = (r.playing.len(), r.built.len(), boost_builds, ms);
            match first {
                None => first = Some(now),
                Some(f) => {
                    assert!(now.0 <= f.0 + 8 && now.1 <= f.1 + 8, "after {trip} trips {} voices playing, {} built (after the first {}, {})", now.0, now.1, f.0, f.1);
                    assert!(now.2 <= f.2 + 3, "a boost builds {} voices after {trip} trips, {} after the first", now.2, f.2);
                    // (The banks' idle objects cost the mixer's walk a little each: T5d-4 measured 0.42 ms after one
                    // trip and 0.83 ms after 500. Bounded here: at most three times the first trip's, and under a
                    // quarter of a 60 Hz frame.)
                    assert!(now.3 <= 3.0 * f.3 && now.3 < 4.0, "the frame takes {:.3} ms after {trip} trips, {:.3} after the first", now.3, f.3);
                }
            }
        }
    }
}

/// Decision 6 of T5d-7: the buses' compressors stay unbuilt while none would act (all but the sub-mix's, built in
/// T5d-9). A whole flight offline, every voice through its matrix and its recording's gain (at rest, full throttle,
/// the boost through its states, flight assist off and on, the gear's cues all at once on an emitter at the listener,
/// which is louder than their places, a supercruise trip and a hyperspace jump): each unbuilt compressor's input, read
/// in stereo (the safe side for the 12-channel ones), against its threshold. Prints the table and what the sub-mix's
/// compressor did on the same flight; fails if an unbuilt one would act.
#[test]
#[ignore]
fn no_bus_compressor_would_act() {
    let mut r = Run::new(true);
    r.taps = Some(Taps::new(&r.mixer));
    let mut v = Run::flying();
    v.throttle = 0.0;
    r.hold(&v, 2.0);
    v.throttle = 1.0;
    r.hold(&v, 3.0);
    for (state, secs) in [(1, 0.6), (2, 2.0), (3, 1.0), (0, 0.5)] {
        v.boost = state;
        r.hold(&v, secs);
    }
    for fa in [false, true] {
        v.flight_assist = fa;
        r.hold(&v, 1.0);
    }
    for name in [
        "SideWinder_Rear_Deploy_Motor01_b_landinggear",
        "SideWinder_Rear_Deploy_Motor02_b_landinggear",
        "SideWinder_Rear_Deploy_Door_Hinge_b_landinggear",
        "Sidewinder_Deploy_Motor01_b_landinggear",
        "DoorOpen_Rear_b_sidewinder_external",
        "LandingGearLower_b_sidewinder",
    ] {
        let _ = r.mixer.post(name, 0x1000);
    }
    r.hold(&v, 3.0);
    r.supercruise_trip(5.0, 2.0);
    r.jump_trip(2.0);
    let t = r.taps.take().unwrap();
    let mut acting = Vec::new();
    eprintln!("bus      slot threshold  loudest input (10 ms mean square, stereo)  at");
    for ((bus, slot, threshold), (db, at)) in COMPRESSORS.iter().zip(&t.loudest) {
        eprintln!("{bus:08x} {slot}    {threshold:+7.2}    {db:+7.2} dB ({:+.2} under)  {at:.2} s", threshold - db);
        if db > threshold {
            acting.push(format!("{bus:08x}"));
        }
    }
    let c = t.bus.0.counts();
    eprintln!(
        "the sub-mix's compressor (aa299971, built): {} frames, reducing on {} ({:.2} %), by {:.2} dB at most; its detector's loudest reading {:+.2} dB at {:.2} s",
        c.frames,
        c.reduced,
        100.0 * c.reduced as f64 / c.frames.max(1) as f64,
        c.most_db(),
        t.bus_loudest.0,
        t.bus_loudest.1
    );
    assert!(acting.is_empty(), "compressors that would act: {acting:?}");
}

/// US1: no unbuilt bus compressor would act on the ship UI's sounds. Every event of the shipped file outside its ship
/// and open lists (the UI's, and the events they post) posted alone on the UI's emitter over the cockpit at rest (the
/// triggers' beds playing), each in a fresh mixer, 2.5 s of frames, every heard voice fed to the taps
/// (`Taps`, as `no_bus_compressor_would_act`): the loudest 10 ms mean square at each compressor on its way against its
/// threshold.
#[test]
#[ignore]
fn no_bus_compressor_would_act_on_the_ui() {
    use super::super::ui::EMITTER;
    let mut r = Run::new(true);
    r.taps = Some(Taps::new(&r.mixer));
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/mods/sidewinder/sounds.json");
    let bank = Arc::new(se_core::elite_sound::parse_sounds(&std::fs::read(path).unwrap()).unwrap());
    let listed: std::collections::HashSet<Id> = bank.file.ship_events.iter().chain(&bank.file.open_events).map(|n| se_core::elite_sound::event_id(n)).collect();
    let ui: Vec<Id> = bank.file.events.keys().copied().filter(|id| !listed.contains(id)).collect();
    let v = ShipView::at_rest();
    let mut loudest_event = vec![(f64::NEG_INFINITY, Id(0)); COMPRESSORS.len()];
    for (k, id) in ui.iter().enumerate() {
        r.mixer = super::super::ui::mixer(bank.clone(), 1 + k as u64);
        r.triggers = Triggers::default();
        r.sources.clear();
        r.playing.clear();
        r.built.clear();
        r.last.clear();
        r.frame(&v);
        let before: Vec<f64> = r.taps.as_ref().unwrap().loudest.iter().map(|l| l.0).collect();
        r.mixer.post(&format!("event_{id}"), EMITTER).unwrap();
        r.hold(&v, 2.5);
        for (i, (now, was)) in r.taps.as_ref().unwrap().loudest.iter().zip(before).enumerate() {
            if now.0 > was {
                loudest_event[i] = (now.0, *id);
            }
        }
    }
    let t = r.taps.take().unwrap();
    let mut acting = Vec::new();
    eprintln!("{} events posted; bus      slot threshold  loudest input (10 ms mean square, stereo), by the event", ui.len());
    for ((bus, slot, threshold), (db, id)) in COMPRESSORS.iter().zip(&loudest_event) {
        if db.is_finite() {
            let name = bank.file.names.get(id).cloned().unwrap_or_else(|| id.to_string());
            eprintln!("{bus:08x} {slot}    {threshold:+7.2}    {db:+7.2} dB ({:+.2} under) {name}", threshold - db);
            if db > threshold {
                acting.push(format!("{bus:08x} by {name}"));
            }
        }
    }
    drop(t);
    assert!(acting.is_empty(), "compressors that would act: {acting:?}");
}

/// Decision 4 of T5d-9: the sub-mix changes nothing but what its compressor does. A scripted flight (3 s in normal
/// space at full throttle, the charge, 30 s of supercruise, the drop, its cooldown and 3 s more) through the real
/// triggers and mixer, every heard voice fed to three outputs (`Outputs`): the voices mixed straight (as before T5d-9),
/// the sub-mix with the compressor's gain held at 1, and the sub-mix as it runs. The held one gives the straight one's
/// samples to float rounding (the largest difference printed against the peak); the live one's difference and its
/// compressor's counts are what the compressor does; each output's CPU time a second of audio. Then the same with the
/// master's plug-in on each output (as the game's has): its counts the same for all three.
#[test]
#[ignore]
fn the_sub_mix_sounds_as_its_voices_did() {
    let o = sub_mix_flight(false);
    assert!(o.worst <= o.peak * 1e-5, "the held sub-mix differs by {} (peak {})", o.worst, o.peak);
    let o = sub_mix_flight(true);
    let master = |k: usize| [&o.outs[k].3.master_frames, &o.outs[k].3.master_compressed, &o.outs[k].3.master_limited].map(|a| a.load(Ordering::Relaxed));
    eprintln!("with the master's plug-in (frames, a compressor band reducing, the limiter over): straight {:?}, held {:?}, live {:?}", master(0), master(1), master(2));
    assert_eq!(master(0), master(1), "the master's plug-in acts as it did on the straight mix");
}

/// The flight of `the_sub_mix_sounds_as_its_voices_did` through the three outputs (the master's plug-in on them or
/// not), its numbers printed.
fn sub_mix_flight(master: bool) -> Outputs {
    let mut r = Run::new(false);
    r.outputs = Some(Outputs::new(&r.mixer, master));
    let mut v = Run::flying();
    v.throttle = 1.0;
    r.hold(&v, 3.0);
    r.ramp(&v, CHARGE_S, Drive::Charging);
    let mut sc = v.clone();
    sc.mode = 2;
    sc.drive = Drive::Supercruise;
    r.hold(&sc, 30.0);
    r.ramp(&v, ARRIVING_S, |t| Drive::Arriving(ARRIVING_S - t));
    r.ramp(&v, COOLDOWN_S, |t| Drive::Cooldown(COOLDOWN_S - t));
    r.hold(&v, 3.0);
    let o = r.outputs.take().unwrap();
    let m = &o.outs[2].3;
    let least = f32::from_bits(m.bus_least.load(Ordering::Relaxed)).min(compressor::rest_gain());
    let most = CompressorCounts { frames: 0, reduced: 0, least_gain: least, guarded: 0 }.most_db();
    let (frames, reduced) = (m.bus_frames.load(Ordering::Relaxed), m.bus_reduced.load(Ordering::Relaxed));
    let secs = o.samples as f64 / 2.0 / f64::from(OUTPUT_RATE);
    let db = |x: f32| 20.0 * f64::from(x.max(1e-30)).log10();
    eprintln!(
        "{}{secs:.1} s of audio, {} samples: the straight mix's peak {:.4} ({:+.2} dBFS); the held sub-mix differs by {:e} at most ({:+.1} dB under the peak, at {:.3} s), the live one by {:e} ({:+.1} dB)",
        if master { "with the master's plug-in: " } else { "" },
        o.samples,
        o.peak,
        db(o.peak),
        o.worst,
        db(o.worst) - db(o.peak),
        o.worst_at,
        o.live,
        db(o.live) - db(o.peak)
    );
    eprintln!(
        "the live compressor: {frames} frames, reducing on {reduced} ({:.2} %), by {most:.2} dB at most, {} blocks guarded; CPU ms a second of audio: straight {:.1}, held {:.1}, live {:.1}",
        100.0 * reduced as f64 / frames.max(1) as f64,
        m.bus_guarded.load(Ordering::Relaxed),
        o.cpu[0].as_secs_f64() * 1000.0 / secs,
        o.cpu[1].as_secs_f64() * 1000.0 / secs,
        o.cpu[2].as_secs_f64() * 1000.0 / secs
    );
    assert!(o.peak > 0.0 && frames > 0, "the run played nothing through the sub-mix");
    o
}

/// T5d-7's table: what each voice's matrix (Wwise's pan rules, at the listener, as every emitter but the legs' is) and
/// its recording's own gain change in level against the player before them (a mono voice at 1.0 on both channels, a
/// stereo one 1:1, no recording gain), for every Sound the shipped events reach, by class (route, channels, the
/// recording's gain, panner): mono exactly, stereo from the recording's own samples (the first 30 s: the L / R
/// correlation counts), as T5g-2's `classes.py` did with the studies' models.
#[test]
#[ignore]
fn level_change_by_class() {
    use se_core::elite_sound::{Layout, Object, Panner};
    let l = super::super::load::load().unwrap_or_else(|(f, e)| panic!("{f}: {e}"));
    let bank = l.bank.clone();
    let mut mixer = Mixer::new(bank.clone(), 1);
    let mut todo: Vec<Id> = bank.file.ship_events.iter().chain(&bank.file.open_events).filter_map(|n| bank.event(n)).flat_map(|e| e.actions.iter().copied()).collect();
    let mut seen = std::collections::HashSet::new();
    let mut sounds = Vec::new();
    while let Some(id) = todo.pop() {
        if !seen.insert(id) {
            continue;
        }
        match bank.object(id) {
            Some(Object::Action(a)) if a.kind == se_core::elite_sound::data::ActionKind::Play => todo.push(a.target),
            Some(Object::Sound(s)) if bank.file.media.contains_key(&s.source_id) => sounds.push((id, s.source_id)),
            Some(Object::RanSeqCntr(c)) => todo.extend(&c.children),
            Some(Object::LayerCntr(c)) => todo.extend(&c.children),
            Some(Object::SwitchCntr(c)) => todo.extend(c.children.iter().chain(c.switches.iter().flat_map(|s| s.nodes.iter()))),
            _ => {}
        }
    }
    let mut classes: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for (id, src) in &sounds {
        let media = &bank.file.media[src];
        let p = mixer.placement_of(*id);
        let ch = media.channels as usize;
        let g = f64::from(media.akd_gain_2.map_or(1.0, |g| g as f32));
        let m = p.listener_matrix(ch).map(|r| r.map(|x| f64::from(x) * g));
        let change = if ch == 1 {
            10.0 * ((m[0][0].powi(2) + m[0][1].powi(2)) / 2.0).log10()
        } else {
            let Some(clip) = l.clips.get(src) else { continue };
            let (mut old, mut new) = (0.0f64, 0.0f64);
            let mut dec = Frames::of(clip, 1);
            for _ in 0..(clip.frames as usize).min(48000 * 30) {
                let (Some(a), Some(b)) = (dec.next(), dec.next()) else { break };
                let (a, b) = (f64::from(a), f64::from(b));
                old += a * a + b * b;
                new += (a * m[0][0] + b * m[1][0]).powi(2) + (a * m[0][1] + b * m[1][1]).powi(2);
            }
            if old <= 0.0 {
                continue;
            }
            10.0 * (new / old).log10()
        };
        let r = p.route;
        let kind = if p.pan { "3D" } else if r.panner == Panner::BalanceFade { "2D balance-fade" } else { "2D direct" };
        let key = format!("{:5} {:6} akd {:6} {}", if r.layout == Layout::Height714 { "7.1.4" } else { "2.0" }, if ch == 1 { "mono" } else { "stereo" }, if g > 1.2 { "1.414" } else { "1/none" }, kind);
        classes.entry(key).or_default().push(change);
    }
    eprintln!("{} Sound objects with recordings on the shipped events' paths", sounds.len());
    for (k, mut v) in classes {
        v.sort_by(f64::total_cmp);
        eprintln!("{k:40} n {:3}  median {:+6.2}  min {:+6.2}  max {:+6.2}", v.len(), v[v.len() / 2], v[0], v[v.len() - 1]);
    }
}

/// The cues the level table measures, as the mixer starts them from the state of the user's recordings (at rest,
/// engines on, ENG 4 pips for the boost): each voice's recording, gain, pitch and filter values. For
/// `re/elite/work/sound/t5d/mfit.py`.
#[test]
#[ignore]
fn cue_levels() {
    let mut r = Run::new(false);
    let mut v = Run::flying();
    v.motion = Default::default();
    v.gear_down = false;
    r.hold(&v, 5.0);
    let cue = |r: &mut Run, name: &str, v: &ShipView, secs: f64| {
        let from = r.starts.len();
        r.hold(v, secs);
        for (t, u) in &r.starts[from..] {
            eprintln!("{name}: +{:.3} s source {:08x} gain {:.2} dB pitch {:.4} low-pass {:.1} high-pass {:.1}{}", t - r.simulated + secs, match u.output { Output::Audio { source } | Output::Rumble { source } | Output::Synth { source } => source.0 }, 20.0 * u.gain.max(1e-9).log10(), u.pitch, u.lowpass, u.highpass, if u.virtual_voice { " virtual" } else { "" });
        }
    };
    v.flight_assist = false;
    cue(&mut r, "flight assist off", &v, 3.0);
    v.flight_assist = true;
    cue(&mut r, "flight assist on", &v, 3.0);
    v.pips = [1.0, 4.0, 1.0];
    cue(&mut r, "pips", &v, 2.0);
    for (stage, secs) in [(1u8, 0.6), (2, 2.0), (3, 3.0), (0, 2.0)] {
        v.boost = stage;
        cue(&mut r, &format!("boost stage {stage}"), &v, secs);
    }
}

/// A loop too long to keep in memory restarts on the spare decoder made off the audio thread (no frame decoded and
/// dropped there, the join still sample for sample, the old decoder put down for the game thread, a new spare asked);
/// a voice that ends and a spent batch list go back to the game thread instead of being dropped on the audio thread;
/// the frames over the limiter's threshold are counted.
#[test]
fn long_loops_restart_on_a_spare_and_what_ends_goes_back() {
    let n = (LOOP_CACHE_S * 48000.0) as usize + 4800;
    let samples: Vec<i16> = (0..n).map(|i| (i % 30000) as i16).collect();
    let clip = Arc::new(wav(&samples));
    let c = ctl();
    let mut src = VoiceSource::new(clip.clone(), c.clone(), 0, None, None);
    assert!(src.looped.is_empty() && c.spare.lock().unwrap().is_some(), "a long loop gets a spare when built");
    let got: Vec<i32> = src.by_ref().take(n + 10).map(|s| (s * 32768.0).round() as i32).collect();
    assert_eq!(got[n - 1], ((n - 1) % 30000) as i32);
    assert_eq!(&got[n..n + 10], &(0..10).collect::<Vec<i32>>()[..], "the restart joins sample for sample");
    assert_eq!(c.meter.skipped.load(Ordering::Relaxed), 0, "nothing decoded and dropped on the audio thread");
    assert!(c.spare.lock().unwrap().is_none() && c.retired.lock().unwrap().is_some() && c.wants_spare.load(Ordering::Relaxed));
    // What ends goes back.
    let (tx, rx) = channel();
    let returned = Arc::new(Mutex::new(Returned::with_room()));
    let meter = Arc::new(Meter::new());
    meter.limit.store(0.5f32.to_bits(), Ordering::Relaxed);
    let mut out = OutputSource::new(rx, meter.clone(), returned.clone());
    let click = {
        let ctl = ctl();
        Ready { src: VoiceSource::new(Arc::new(wav(&[30000, 0, 0, 0])), ctl.clone(), 0, Some(1), None), ctl }
    };
    send_batch(&tx, vec![click]);
    let _: Vec<f32> = out.by_ref().take(2 * 20).collect();
    let r = returned.lock().unwrap();
    assert_eq!((r.voices.len(), r.batches.len()), (1, 1), "the ended voice and its batch's list are handed back");
    assert_eq!(meter.over_limit.load(Ordering::Relaxed), 1, "one frame over the threshold");
    assert_eq!(meter.dropped_here.load(Ordering::Relaxed), 0);
}

/// The audio thread's cost: 50 voices (the longest shipped recordings, looping) with 12 EQ stages of three peaking bands
/// each, mixed by the output for 10 s of audio; the CPU time per second of audio. Then the same with a Guitar Distortion
/// stage added to each (the drive layers' 02382a72 at full wet share: its six bands, the Overdrive, the rectifier).
#[test]
#[ignore]
fn fifty_voices_cost() {
    let l = super::super::load::load().unwrap_or_else(|(f, e)| panic!("{f}: {e}"));
    let mut clips: Vec<Arc<Clip>> = l.clips.values().cloned().collect();
    clips.sort_by_key(|c| (std::cmp::Reverse(c.frames * u64::from(c.channels)), c.file.clone()));
    let eqs: Vec<FxNow> = (0..12).map(|k| FxNow::Eq(std::array::from_fn(|i| EqNow { on: true, filter: Some(EqFilter::PeakingEq), frequency: 100.0 + 300.0 * (3 * k + i) as f32, gain_db: -3.0, q: 1.0 }))).collect();
    let band = |filter, gain_db, frequency| EqNow { on: true, filter: Some(filter), frequency, gain_db, q: 1.0 };
    let gd = FxNow::Distortion(DistortionNow {
        pre: [band(EqFilter::LowShelf, 12.5, 462.0), band(EqFilter::PeakingEq, -2.0, 5200.0), band(EqFilter::HiShelf, -2.0, 1500.0)],
        post: [band(EqFilter::PeakingEq, 3.0, 892.0), band(EqFilter::PeakingEq, -2.5, 5234.0), band(EqFilter::HiShelf, -3.0, 5522.0)],
        kind: filter::DISTORTION_OVERDRIVE,
        drive: 29.0,
        tone: 35.0,
        rectification: 29.0,
        level: 1.0,
        wet: 48.0,
    });
    let with_gd: Vec<FxNow> = std::iter::once(gd).chain(eqs.iter().copied()).collect();
    for (name, stages) in [("12 EQ stages each", &eqs), ("12 EQ stages and a Guitar Distortion each", &with_gd)] {
        let (tx, rx) = channel();
        let mut out = OutputSource::new(rx, Arc::new(Meter::new()), Arc::default());
        let batch: Vec<Ready> = clips.iter().take(50).map(|c| {
            let ctl = ctl();
            ctl.fx.write(stages);
            Ready { src: VoiceSource::new(c.clone(), ctl.clone(), 0, None, None), ctl }
        }).collect();
        send_batch(&tx, batch);
        let t = std::time::Instant::now();
        let n = out.by_ref().take(48000 * 2 * 10).filter(|s| s.is_finite()).count();
        let ms = t.elapsed().as_secs_f64() * 1000.0 / 10.0;
        eprintln!("50 voices, {name}: {ms:.1} ms of CPU per second of audio ({n} samples)");
    }
}

/// The heard voices of a real supercruise entry, as the game builds them: the triggers and the mixer through 5 s of
/// flight, the charge and 0.5 s of supercruise; each built voice's recording, its start and its latest update (gain,
/// pitch, filter values, effects), sorted by voice. Taken round to `n` (the set again from its start) for a benchmark.
fn supercruise_entry(n: usize) -> Vec<(Arc<Clip>, VoiceUpdate, VoiceUpdate)> {
    let mut r = Run::new(false);
    let v = Run::flying();
    r.hold(&v, 5.0);
    r.ramp(&v, CHARGE_S, Drive::Charging);
    let mut sc = v.clone();
    sc.mode = 2;
    sc.drive = Drive::Supercruise;
    r.hold(&sc, 0.5);
    let mut ids: Vec<u32> = r.last.keys().copied().collect();
    ids.sort_unstable();
    let set: Vec<_> = ids
        .iter()
        .filter_map(|id| {
            let (start, now) = r.last[id].clone();
            let Output::Audio { source } = start.output else { return None };
            Some((r.clips.get(&source)?.clone(), start, now))
        })
        .collect();
    set.iter().cycle().take(n).cloned().collect()
}

/// One voice of a snapshot built as the game builds it: its controls from the latest update, its source from the start.
fn built(clip: &Arc<Clip>, start: &VoiceUpdate, now: &VoiceUpdate, meter: &Arc<Meter>) -> Ready {
    let (frame, plays, region) = start_of(start, clip.rate).unwrap();
    let ctl = Arc::new(VoiceCtl::new(now, 1.0, meter.clone()));
    Ready { src: VoiceSource::new(clip.clone(), ctl.clone(), frame, plays, region), ctl }
}

/// The audio thread's cost on the ship's own chains: 80 voices of a supercruise entry (its heard voices taken round to
/// 80: `supercruise_entry`) mixed by the output for 10 s of audio, in CPU time per second of audio; the stages the
/// voices really run are counted (EQ bands with a section, distortions). Each case twice, alternated: the voices mixed
/// straight (as before T5d-9: their updates without their share of the sub-mix) and through the sub-mix.
#[test]
#[ignore]
fn supercruise_voices_cost() {
    let set = supercruise_entry(80);
    let distinct = set.iter().map(|(_, s, _)| s.voice).collect::<std::collections::HashSet<_>>().len();
    let bands: usize = set.iter().map(|(_, _, u)| u.fx.iter().map(|f| match f { FxNow::Eq(b) => b.iter().filter(|b| b.on).count(), _ => 0 }).sum::<usize>()).sum();
    let dists = set.iter().map(|(_, _, u)| u.fx.iter().filter(|f| matches!(f, FxNow::Distortion(_))).count()).sum::<usize>();
    let mono = set.iter().filter(|(c, _, _)| c.channels == 1).count();
    // (Then every voice placed, as a gear motor's cue is: panned, with its attenuation `258639ce`'s curves, its emitter
    // moving round the head every block: the positioning's cost on top.)
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/mods/sidewinder/sounds.json");
    let bank = se_core::elite_sound::parse_sounds(&std::fs::read(path).unwrap()).unwrap();
    let Some(se_core::elite_sound::Object::Attenuation(att)) = bank.file.objects.get(&Id(0x2586_39ce)) else { panic!("no attenuation 258639ce") };
    let placement = Arc::new(Placement::new(true, Some(att)).unwrap());
    let now = Mixer::new(Arc::new(bank), 1).bus_now().expect("the sub-mix in the data");
    let ctl = Arc::new(BusCtl::default());
    ctl.update(&now, 1.0, &mut None, &mut Vec::new());
    let template = SubmixTemplate { comp: Compressor::new(now.compressor).unwrap(), init: now.compressor, ctl };
    let in_bus = set.iter().filter(|(_, _, u)| u.bus.is_some()).count();
    for (placed, submix) in [(false, false), (false, true), (false, false), (false, true), (true, false), (true, true)] {
        let meter = Arc::new(Meter::new());
        let (tx, rx) = channel();
        let mut out = OutputSource::new(rx, meter.clone(), Arc::default()).with_bus(submix.then_some(&template));
        let batch: Vec<Ready> = set
            .iter()
            .map(|(c, s, u)| {
                let mut u = u.clone();
                if placed {
                    u.place = Some(placement.clone());
                    u.position = Some([-3.0, -1.0, 2.0]);
                }
                if !submix {
                    u.bus = None;
                }
                built(c, s, &u, &meter)
            })
            .collect();
        let ctls: Vec<Arc<VoiceCtl>> = batch.iter().map(|r| r.ctl.clone()).collect();
        send_batch(&tx, batch);
        let t = std::time::Instant::now();
        let mut n = 0;
        for k in 0..48000 * 10 / BLOCK {
            if placed {
                let a = k as f32 * 0.01;
                ctls.iter().for_each(|c| c.place.write([4.0 * a.sin(), -1.0, -4.0 * a.cos()], LISTENER_AXES));
            }
            n += out.by_ref().take(2 * BLOCK).filter(|s| s.is_finite()).count();
        }
        let ms = t.elapsed().as_secs_f64() * 1000.0 / 10.0;
        eprintln!(
            "80 voices of a supercruise entry ({distinct} distinct, {mono} mono, {in_bus} of the sub-mix; {bands} EQ bands switched on, {dists} distortions){}{}: {ms:.1} ms of CPU per second of audio ({n} samples)",
            if placed { ", every voice placed and moving" } else { "" },
            if submix { ", through the sub-mix" } else { ", mixed straight" }
        );
    }
}

/// The dropout's cause, shown on the player's own sample rate converter (rodio 0.22's `SampleRateConverter`, reached
/// here through `Source::mix`, which converts its second input to the first's rate as the player's mixer does): it
/// reduces the rates' ratio to `from / to` and works out `from * position` in `u32`. A voice at rate x speed of at least
/// 89,478 Hz whose rate shares no factor with 48,000 (here `15d19ba9`, the 2 s loop the drop starts at about 2.0, at
/// 1190 cents: 95,447 Hz) overflows it after ~0.93 s of output, and its catch-up loop then runs ~2^32 times on the audio
/// thread: the game's whole output stopped for 138-146 s (three runs). With the speed applied inside `VoiceSource`
/// (the output rate handed over) the same voice passes straight through.
#[test]
#[ignore]
fn rodios_converter_hangs_on_a_fast_coprime_rate_and_ours_does_not() {
    let l = super::super::load::load().unwrap_or_else(|(f, e)| panic!("{f}: {e}"));
    let clip = l.clips.values().find(|c| c.file == "sfx/15d19ba9.ogg").unwrap().clone();
    let carrier = l.clips.values().find(|c| c.rate == 48000).unwrap().clone();
    let speed = 2f32.powf(1190.0 / 1200.0);
    let pull = |name: &'static str, src: Box<dyn Source<Item = f32> + Send>| {
        let (tx, rx) = std::sync::mpsc::channel();
        let lead = VoiceSource::new(carrier.clone(), ctl(), 0, None, None);
        std::thread::spawn(move || {
            // Two seconds at 48 kHz stereo.
            let n = lead.mix(src).take(48000 * 2 * 2).count();
            let _ = tx.send(n);
        });
        let r = rx.recv_timeout(std::time::Duration::from_secs(20));
        eprintln!("{name}: {r:?}");
        r.is_ok()
    };
    // The player's way, as the game had it: the recording at its own rate with no span lengths (as the old source
    // gave none: the converter is never rebuilt), the speed outside.
    struct NoSpans<S>(S);
    impl<S: Iterator<Item = f32>> Iterator for NoSpans<S> {
        type Item = f32;
        fn next(&mut self) -> Option<f32> {
            self.0.next()
        }
    }
    impl<S: Source<Item = f32>> Source for NoSpans<S> {
        fn current_span_len(&self) -> Option<usize> {
            None
        }
        fn channels(&self) -> ChannelCount {
            self.0.channels()
        }
        fn sample_rate(&self) -> SampleRate {
            self.0.sample_rate()
        }
        fn total_duration(&self) -> Option<std::time::Duration> {
            None
        }
    }
    let ClipSource::Recorded(rec) = &clip.source else { unreachable!() };
    let theirs = pull("the player's speed", Box::new(NoSpans(rec.decoder()).speed(speed)));
    // Ours: the source resamples, the converter is a pass-through.
    let c = ctl();
    c.speed.store(speed.to_bits(), Ordering::Relaxed);
    let ours = pull("the source's own speed", Box::new(VoiceSource::new(clip.clone(), c, 0, None, None)));
    assert!(ours, "our source must pass through");
    assert!(!theirs, "rodio's converter was expected to hang (rodio fixed? then the note in voices.rs is history)");
}

/// The bank's own gains for one started voice of `sound` (dB), worked out from the data apart from the mixer: the
/// volume and make-up gain of every node up its chain and their additive curves on them at the parameters' values now,
/// the voice and bus volumes of every bus up its output bus's chain and their curves, the loudness normalisation where
/// the node in force normalises, the Parametric EQs' output levels on its way and the master limiter's output level.
/// Returns the sum, the range its nodes' randomisers add to it (each play draws in it) and its parts as text.
fn bank_gain_db(m: &Mixer, bank: &se_core::elite_sound::SoundBank, sound: se_core::elite_sound::Id, src: se_core::elite_sound::Id, emitter: u32) -> (f64, (f64, f64), String) {
    use se_core::elite_sound::data::{Accumulation, Object, RtpcType};
    let num = |p: &se_core::elite_sound::data::Props, k: &str| p.get(k).and_then(|v| v.num()).unwrap_or(0.0);
    let curves = |rtpc: &[se_core::elite_sound::data::Rtpc], keys: &[&str]| -> f64 {
        rtpc.iter()
            .filter(|r| r.rtpc_type == RtpcType::GameParameter && r.accumulation == Accumulation::Additive && keys.contains(&r.param.as_str()))
            .map(|r| se_core::elite_sound::curve::eval(&r.points, r.scaling, f64::from(m.game_parameter_id(r.game_parameter.id, Some(emitter)))))
            .sum()
    };
    let (mut nodes, mut node_curves, mut random) = (0.0, 0.0, (0.0, 0.0));
    let chain = bank.chain(sound);
    for n in chain.iter().filter_map(|a| bank.object(*a).and_then(Object::node)) {
        nodes += num(&n.props, "Volume") + num(&n.props, "MakeUpGain");
        node_curves += curves(&n.rtpc, &["Volume", "MakeUpGain"]);
        for r in ["Volume", "MakeUpGain"].iter().filter_map(|k| n.ranged.get(*k)) {
            random.0 += r.min;
            random.1 += r.max;
        }
    }
    let (mut buses, mut bus_curves) = (0.0, 0.0);
    for b in bank.output_bus(sound).map(|b| bank.bus_chain(b).to_vec()).unwrap_or_default() {
        if let Some(Object::Bus(b)) = bank.object(b) {
            buses += ["Volume", "BusVolume", "OutputBusVolume"].iter().map(|k| num(&b.props, k)).sum::<f64>();
            bus_curves += curves(&b.rtpc, &["Volume", "BusVolume", "OutputBusVolume"]);
        }
    }
    let force = chain.iter().filter_map(|a| bank.object(*a).and_then(Object::node)).find(|n| n.adv.override_analysis).or_else(|| chain.last().and_then(|a| bank.object(*a).and_then(Object::node)));
    let norm = match (force.is_some_and(|n| n.adv.normalize_loudness), bank.file.media.get(&src).and_then(|x| x.loudness_gain)) {
        (true, Some(g)) if g > 0.0 => 20.0 * g.log10(),
        _ => 0.0,
    };
    let eqs: f64 = bank.fx_stages(sound).iter().filter_map(|s| bank.file.effects.get(&s.effect)).filter_map(|e| e.eq.as_ref().map(|q| q.output_level_db)).sum();
    let limiter = m.master_limiter().map_or(0.0, |l| f64::from(l.output_db));
    let sum = nodes + node_curves + buses + bus_curves + norm + eqs + limiter;
    (sum, random, format!("nodes {nodes:+.2} (randomised by {:+.2} to {:+.2}), their curves {node_curves:+.2}, buses {buses:+.2}, their curves {bus_curves:+.2}, loudness {norm:+.2}, EQs {eqs:+.2}, limiter {limiter:+.2}", random.0, random.1))
}

/// US1's offline check on the built code: each UI case resolved through the shipped tables (`ui.rs`) and posted on the
/// UI's emitter in a fresh mixer of the shipped data, its voices played by the output sources with the master chain as
/// the game plays them (`Outputs`, level 1: a mixer gain of 1 is full scale, as `mod.rs` `LEVEL` sets at the default
/// volume), 8 seeds (the random containers' picks), at `PlayerInSeat` 1 (the bank's default, seated) and 0. For each
/// voice: the mixer's volume against the bank's own gains (`bank_gain_db`, within 0.01 dB), the recording's peak and
/// RMS, and the output's peak. Beside each case the reference: what Elite plays against this output, left / right, as
/// the US1 review measured it (the shipped recordings cross-correlated with Elite's own loopback recording of session
/// ui1 at the logged key presses, `.optimize/scratch/run/us1_review/` `xcorr_all.txt`; "Elite minus port", the port's
/// level the unplaced voice through the master chain's linear part). Which keyword each key press plays is the
/// movies' code's, confirmed by that correlation (the review): a row moved plays `focusChanged`, a tab `tabChanged`, a
/// row selected `popUpShowBegin` (the pop-up opens: `PopUpShow_b`), the pop-up's button `select` (`Select_b`); opening
/// a panel plays `showBegin`, then its show effect's sounds, then `showEnd` (only `showBegin` here, the one measured);
/// closing it `hide`. Every one of them is posted with no source (`Content.as`, the item renderers: one argument). A
/// begin / end pair (`TargetScan_b` / `_e`): the loop plays until the end stops it. Prints its table (`--nocapture`).
#[test]
#[ignore]
fn ui_offline_check_on_the_built_code() {
    use super::super::ui::{Resolved, UiSounds, EMITTER};
    use se_core::elite_sound::{Mixer, Output};
    let l = super::super::load::load().unwrap_or_else(|(f, e)| panic!("{f}: {e}"));
    let tables = l.tables.expect("ui/sound_tables.json read");
    let bank = l.bank.clone();
    // (The Sound objects an event plays, through its Play and PlayEvent actions and the containers' children: several
    // Sounds share a recording, each with its own chain.)
    fn sounds_under(bank: &se_core::elite_sound::SoundBank, event: se_core::elite_sound::Id, out: &mut Vec<se_core::elite_sound::Id>) {
        use se_core::elite_sound::data::{ActionKind, Object};
        fn node(bank: &se_core::elite_sound::SoundBank, id: se_core::elite_sound::Id, out: &mut Vec<se_core::elite_sound::Id>) {
            match bank.object(id) {
                Some(Object::Sound(_)) => out.push(id),
                Some(Object::RanSeqCntr(c)) => c.children.iter().for_each(|k| node(bank, *k, out)),
                Some(Object::SwitchCntr(c)) => c.children.iter().for_each(|k| node(bank, *k, out)),
                Some(Object::LayerCntr(c)) => c.children.iter().for_each(|k| node(bank, *k, out)),
                _ => {}
            }
        }
        for a in bank.file.events.get(&event).map(|e| e.actions.clone()).unwrap_or_default() {
            match bank.object(a) {
                Some(Object::Action(x)) if x.kind == ActionKind::Play => node(bank, x.target, out),
                Some(Object::Action(x)) if x.kind == ActionKind::PlayEvent => sounds_under(bank, x.target, out),
                _ => {}
            }
        }
    }
    let peaks: HashMap<se_core::elite_sound::Id, (f32, f64)> = l
        .clips
        .iter()
        .filter_map(|(id, c)| match &c.source {
            ClipSource::Recorded(a) => {
                let (_, facts) = crate::mods::check_sound(a.bytes.to_vec()).or_else(|_| crate::mods::check_wav(a.bytes.to_vec())).ok()?;
                Some((*id, (facts.peak, bank.file.media.get(id).and_then(|m| m.rms).unwrap_or(0.0))))
            }
            ClipSource::Tone(..) => None,
        })
        .collect();
    let db = |x: f64| if x > 0.0 { 20.0 * x.log10() } else { f64::NEG_INFINITY };
    // (The measured trim's cases: Elite plays the file's mono signal (L+R)/2 at the voice's scalar gain less 7.9 +- 0.4 dB
    // on both sides (`ui::BUS_TRIMS`); `Some(db)`: what each of their voices on bus 9f83e9e8 must give against that
    // template. `None`: not through it, the route's matrix as before.)
    let cases: &[(&str, &str, &str, Option<f64>)] = &[
        ("CockpitExternalPanel", "showBegin", "open the left panel: Elite minus port +2.1 / -2.3 dB", None),
        ("CockpitExternalPanel", "hide", "close the left panel (4 presses): +2.3 / -2.9 dB", None),
        ("CockpitExternalPanel", "focusChanged", "row move (about 30): -7.5 to -8.5 / -8.0 to -8.4 dB, the stereo file as one signal (L+R)/2", Some(-7.9)),
        ("CockpitExternalPanel", "tabChanged", "tab change (6): -7.5 to -7.7 / -6.9 to -7.3 dB", Some(-7.9)),
        ("CockpitExternalPanel", "popUpShowBegin", "row select, the pop-up opens (5): -7.69 / -7.69 dB", Some(-7.9)),
        ("CockpitExternalPanel", "select", "the pop-up's button (4): -7.6 / -7.3 dB", Some(-7.9)),
        ("CockpitInternalPanel2", "showBegin", "open the right panel: -0.6 / +0.8 dB", None),
        ("CockpitInternalPanel2", "hide", "close the right panel: -0.6 / +0.6 dB", None),
    ];
    let dt = 1.0 / 60.0;
    let mut worst_gap = 0.0f64;
    for seated in [1.0f32, 0.0] {
        eprintln!("== PlayerInSeat {seated}");
        for (iface, name, measured, trimmed) in cases {
            let mut q = UiSounds::default();
            q.play(iface, name, None);
            let req = q.take().remove(0);
            let Resolved::Event(event) = req.resolve(Some(&tables), |e| bank.event(e).is_some()) else { panic!("{iface} {name}: no event") };
            let mut played = Vec::new();
            sounds_under(&bank, se_core::elite_sound::event_id(&event), &mut played);
            let sound_of = |src: se_core::elite_sound::Id| played.iter().copied().find(|s| matches!(bank.object(*s), Some(se_core::elite_sound::data::Object::Sound(x)) if x.source_id == src));
            let mut outs = Vec::new();
            for seed in 1..=8u64 {
                let mut m = super::super::ui::mixer(bank.clone(), seed);
                m.set_game_parameter("PlayerInSeat", seated, None);
                m.step(dt as f32);
                let mut o = Outputs::new(&m, true);
                m.post(&event, EMITTER).unwrap();
                for k in 0..150 {
                    let step = if k == 0 { 0.0 } else { dt };
                    for u in m.step(step as f32).to_vec() {
                        let Output::Audio { source } = u.output else { continue };
                        let Some(clip) = l.clips.get(&source) else { continue };
                        if u.stop || u.virtual_voice {
                            o.stop(u.voice);
                        } else if u.start.is_some() {
                            o.start(&u, clip);
                            if seed == 1 {
                                let snd = sound_of(source).unwrap();
                                let (want, (lo, hi), parts) = bank_gain_db(&m, &bank, snd, source, EMITTER);
                                let v = f64::from(u.volume_db);
                                // (Outside the randomisers' range: by how much.)
                                worst_gap = worst_gap.max((want + lo - v).max(v - want - hi).max(0.0));
                                let (pk, rms) = peaks.get(&source).copied().unwrap_or((0.0, 0.0));
                                // Each side against the mono template (L+R)/2 at the voice's scalar gain: `matrix[0][o] +
                                // matrix[1][o]` (a stereo file; the route's own matrix gives 1.110 + 0.322 = +3.12 dB);
                                // and how alike the two inputs feed it.
                                let m = u.matrix;
                                let stereo = clip.channels > 1;
                                let side = |o: usize| if stereo { 20.0 * f64::from(m[0][o] + m[1][o]).log10() } else { 20.0 * f64::from(m[0][o]).log10() };
                                let alike = |o: usize| if stereo { f64::from(m[0][o].min(m[1][o]) / m[0][o].max(m[1][o])) } else { 1.0 };
                                let through = bank.output_bus(snd).is_some_and(|b| bank.bus_chain(b).contains(&se_core::elite_sound::Id(0x9f83_e9e8)));
                                eprintln!("    against (L+R)/2 x its gain: L {:+.2} R {:+.2} dB, inputs alike L {:.2} R {:.2}{}", side(0), side(1), alike(0), alike(1), if through { " (through 9f83e9e8)" } else { "" });
                                match trimmed {
                                    Some(want) if through => {
                                        assert!((side(0) - want).abs() <= 0.4 && (side(1) - want).abs() <= 0.4 && alike(0) > 0.999 && alike(1) > 0.999, "{event}: not the measured fold");
                                    }
                                    _ => assert!(!through || trimmed.is_some(), "{event} passes the trimmed bus"),
                                }
                                eprintln!(
                                    "  {iface} {name} -> {event}: voice {} {}: recording peak {:.1} dBFS, RMS {:.1} dBFS; mixer {:.2} dB, the bank's gains {want:.2} dB ({parts}); recording's own gain x{:.3}",
                                    u.voice,
                                    clip.file,
                                    db(f64::from(pk)),
                                    db(rms),
                                    u.volume_db,
                                    u.media_gain
                                );
                            }
                        } else {
                            o.update(&u, clip.rate);
                        }
                    }
                    o.end_frame(&m, step);
                }
                outs.push(db(f64::from(o.peak)));
            }
            let (lo, hi) = outs.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(*x), b.max(*x)));
            eprintln!("  {iface} {name} -> {event}: output peak {lo:.1} to {hi:.1} dBFS over 8 seeds (master chain on); reference: {measured}");
        }
    }
    eprintln!("largest gap between the mixer's volume and the bank's gains with their randomisers' range: {worst_gap:.4} dB");
    assert!(worst_gap < 0.01, "the mixer's volume differs from the bank's gains by {worst_gap} dB");
    // The begin / end pair: TargetScan_b's loop plays 2 s, TargetScan_e stops it.
    let mut m = Mixer::new(bank.clone(), 1);
    let mut q = UiSounds::default();
    q.post("TargetScan_b");
    let begin = q.take().remove(0);
    let Resolved::Event(b) = begin.resolve(Some(&tables), |e| bank.event(e).is_some()) else { panic!("TargetScan_b") };
    m.post(&b, EMITTER).unwrap();
    let mut looping = std::collections::BTreeSet::new();
    for _ in 0..120 {
        for u in m.step(dt as f32) {
            if u.start.is_some_and(|s| s.looping) && !u.stop {
                looping.insert(u.voice);
            }
            if u.stop {
                looping.remove(&u.voice);
            }
        }
    }
    assert!(!looping.is_empty(), "TargetScan_b starts a loop");
    let playing = looping.len();
    m.post("TargetScan_e", EMITTER).unwrap();
    for _ in 0..180 {
        for u in m.step(dt as f32) {
            if u.stop {
                looping.remove(&u.voice);
            }
        }
    }
    eprintln!("TargetScan_b: {playing} looping voice(s) after 2 s; after TargetScan_e and 3 s: {} still playing", looping.len());
    assert!(looping.is_empty(), "TargetScan_e stops the loop");
}
