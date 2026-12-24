//! Optional offline water stem for the first "ocean sequence" in a run.
//! The audio device keeps its own clock. Render a second instance from the
//! game's pre-device inputs so a slow screenshot never stretches a splash.

use super::{BLOCK, Input, RATE, Synth, record};
use crate::ocean::dev::{Sequence, capture_sequence};
use crate::universe::TimingMode;
use bevy::prelude::*;
use std::ffi::OsString;

pub(super) fn install(app: &mut App) {
    let Some(path) = std::env::var_os("SE_OCEAN_FRAME_WAV").filter(|s| !s.is_empty()) else { return };
    app.insert_resource(Capture { path: Some(path), input: Input::default(), active: None })
        .add_systems(Last, render.before(capture_sequence));
}

#[derive(Resource)]
pub(super) struct Capture {
    path: Option<OsString>,
    pub(super) input: Input,
    active: Option<(FrameMix, record::Recorder)>,
}

struct FrameMix {
    synth: Synth,
    pending: Input,
    tick: u32,
    ticks: u32,
    fps: f64,
    written: usize,
}

impl FrameMix {
    fn new(ticks: u32, fps: f64) -> Self {
        Self { synth: Synth::default(), pending: Input::default(), tick: 0, ticks, fps, written: 0 }
    }

    fn samples(&self, tick: u32) -> usize {
        (tick as f64 * RATE as f64 / self.fps).round() as usize
    }

    // As with the device stream, the next block boundary takes the new
    // controls. The final block alone may be short. Accumulate from tick zero
    // to prevent drift at fractional frame rates or non-integer block sizes.
    fn step(&mut self, input: Input, mut write: impl FnMut(&[[f32; 2]])) {
        self.pending.merge(input);
        self.tick += 1;
        let end = self.samples(self.ticks);
        let target = self.samples(self.tick);
        let mut block = [[0.0; 2]; BLOCK];
        while self.written < target {
            self.synth.render(self.pending.scene, &self.pending.hits[..self.pending.count], &mut block);
            self.pending.count = 0;
            let n = (end - self.written).min(BLOCK);
            write(&block[..n]);
            self.written += n;
        }
    }
}

fn render(mut capture: ResMut<Capture>, sequence: Res<Sequence>, mode: Res<TimingMode>) {
    // Taking the input lets dry land, a menu or a muted frame write silence.
    let input = std::mem::take(&mut capture.input);
    if let Some(ticks) = sequence.audio_span() && let Some(path) = capture.path.take() {
        if mode.real_time || !mode.fps.is_finite() {
            warn!("ocean audio: use timing frame FPS for a sequence WAV");
            return;
        }
        let mix = FrameMix::new(ticks, mode.fps.max(1.0));
        if mix.samples(ticks) > record::MAX_BYTES / 4 {
            warn!("ocean audio: sequence WAV exceeds ten minutes, skipping");
            return;
        }
        match record::Recorder::new(&path) {
            Ok(file) => {
                info!("ocean audio: frame WAV {path:?} starts at image 0, {ticks} ticks at {} fps", mix.fps);
                capture.active = Some((mix, file));
            }
            Err(e) => warn!("ocean audio: cannot create sequence WAV {path:?}: {e}"),
        }
    }
    let Some((mix, file)) = &mut capture.active else { return };
    let before = mix.written;
    mix.step(input, |block| file.tap.record(block));
    let done = mix.tick == mix.ticks;
    if done || before / (RATE / 4) != mix.written / (RATE / 4) {
        match file.save() {
            Ok(0) => {}
            Ok(n) => warn!("ocean audio: sequence WAV lost {n} samples"),
            Err(e) => {
                warn!("ocean audio: sequence WAV write failed: {e}");
                capture.active = None;
                return;
            }
        }
    }
    if done {
        info!("ocean audio: frame WAV complete, {} stereo sample frames at {RATE} Hz", mix.written);
        capture.active = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{Fluid, Scene, Splash};

    #[test]
    fn frame_wav_stays_aligned_at_fractional_rates_and_in_silence() {
        for fps in [24., 60., 59.94, 144., 480.] {
            let mut mix = FrameMix::new(113, fps);
            let mut samples = 0;
            for tick in 1..=113 {
                mix.step(Input::default(), |block| {
                    assert!(block.iter().all(|&frame| frame == [0.0; 2]));
                    samples += block.len();
                });
                assert!(samples >= mix.samples(tick) && samples - mix.samples(tick) < BLOCK);
            }
            assert_eq!(samples, (113. * 48_000. / fps).round() as usize);
        }
    }

    #[test]
    fn frame_wav_uses_the_same_blocks_and_triggers_each_hit_once() {
        let scene = Scene {
            generation: 1, master: 0.5, ambience: 1.0, sea: 0.25,
            fluid: Fluid { gravity: 9.81, density: 1025.0, pressure: 101_325.0, tension: 0.072, viscosity: 0.001, sound_m_s: 1480.0 },
            ..default()
        };
        let mut input = Input { scene, ..default() };
        input.add(Splash { gain: 1.0, radius: 0.3, thump: 1.0, fall_s: 0.2, froth: 1.0, treble: 1.0, ..default() });
        let mut mix = FrameMix::new(5, 60.);
        let mut output = Vec::new();
        for _ in 0..5 {
            mix.step(input, |b| output.extend_from_slice(b));
            input.count = 0;
        }
        assert_eq!(output.len(), 4000);
        assert!(output.iter().any(|v| v[0].abs() > 0.001));
        let mut reference = Synth::default();
        let mut block = [[0.; 2]; BLOCK];
        for (i, chunk) in output.chunks(BLOCK).enumerate() {
            reference.render(scene, &input.hits[..usize::from(i == 0)], &mut block);
            assert_eq!(chunk, &block[..chunk.len()]);
        }
    }
}
