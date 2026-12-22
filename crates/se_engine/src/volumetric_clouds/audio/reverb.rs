//! Early paths stay distinct. The late field is an eight-line scattering network.
//! In the lossless case each pass conserves energy (a Householder reflection).
//! Differently sized lines use their own loss for the same decay time. Treble dies first.

const LENGTHS: [usize; 8] = [1489, 1867, 2131, 2557, 2927, 3301, 3739, 4211];

struct Line {
    data: Box<[f32]>,
    pos: usize,
    filtered: f32,
    loss: f32,
}

pub(super) struct Tail {
    lines: [Line; 8],
    pole: f32,
    decay: f32,
    remaining: usize,
}

impl Default for Tail {
    fn default() -> Self {
        Self {
            lines: LENGTHS.map(|n| Line { data: vec![0.0; n].into(), pos: 0, filtered: 0.0, loss: 0.0 }),
            pole: 0.0,
            decay: 0.0,
            remaining: 0,
        }
    }
}

impl Tail {
    pub fn clear(&mut self) {
        if self.remaining > 0 {
            for line in &mut self.lines {
                line.data.fill(0.0);
                line.filtered = 0.0;
            }
            self.remaining = 0;
        }
    }

    pub fn set(&mut self, enclosure: f32, distance: f32, damping: f32) {
        self.tune(0.96 + 2.3 * enclosure + 1.05 * distance, 0.34 - 0.21 * distance - 0.058 * damping);
    }

    pub fn ambient(&mut self, enclosure: f32, damping: f32) {
        self.tune(0.34 + 1.18 * enclosure, 0.43 - 0.22 * damping);
    }

    fn tune(&mut self, rt60: f32, pole: f32) {
        self.pole = pole;
        if (self.decay - rt60).abs() > 0.008 {
            self.decay = rt60;
            for l in &mut self.lines {
                l.loss = (-6.907_755 * l.data.len() as f32 / (super::mixer::RATE as f32 * rt60)).exp();
            }
        }
    }

    #[inline]
    pub fn step(&mut self, input: f32) -> [f32; 2] {
        if input.abs() > 1e-6 {
            self.remaining = (self.decay * 1.55 * super::mixer::RATE as f32) as usize;
        } else if self.remaining == 0 {
            return [0.0; 2];
        } else if self.remaining == 1 {
            self.clear();
            return [0.0; 2];
        } else {
            self.remaining -= 1;
        }
        let mut y = [0.0; 8];
        let mut twice_mean = 0.0;
        for (sample, l) in y.iter_mut().zip(&mut self.lines) {
            l.filtered += self.pole * (l.data[l.pos] - l.filtered);
            *sample = l.filtered;
            twice_mean += *sample;
        }
        twice_mean *= 0.25;
        // Orthogonal input, left and right vectors, with no duplicated dry signal.
        let drive = input * 0.353_553_38;
        for (i, l) in self.lines.iter_mut().enumerate() {
            l.data[l.pos] = l.loss * (twice_mean - y[i]) + if i & 1 == 0 { drive } else { -drive };
            l.pos += 1;
            if l.pos == l.data.len() {
                l.pos = 0;
            }
        }
        [(y[0] + y[1] - y[2] - y[3] + y[4] + y[5] - y[6] - y[7]) * 0.68, (y[0] + y[1] + y[2] + y[3] - y[4] - y[5] - y[6] - y[7]) * 0.68]
    }
}
