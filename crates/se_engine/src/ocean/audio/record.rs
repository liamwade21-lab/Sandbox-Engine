//! Optional test tap before device resampling. Only the game thread owns a
//! file. Swapping the two buffers keeps disk latency out of the callback.

use super::synth::RATE;
use std::fs::File;
use std::io::{self, Seek, Write};
use std::sync::{Arc, Mutex, atomic::{AtomicU32, Ordering}};

const WINDOW: usize = 4 * RATE * 4;
pub(super) const MAX_BYTES: usize = 4 * RATE * 600;

pub(super) struct Tap {
    data: Mutex<Vec<u8>>,
    lost: AtomicU32,
}

impl Tap {
    pub fn record(&self, block: &[[f32; 2]]) {
        if let Ok(mut next) = self.data.try_lock()
            && next.len() + 4 * block.len() <= WINDOW
        {
            for &x in block.iter().flatten() {
                next.extend_from_slice(&((x * 32767.0).round() as i16).to_le_bytes());
            }
        } else {
            self.lost.fetch_add(block.len() as u32, Ordering::Relaxed);
        }
    }
}

pub(super) struct Recorder {
    pub tap: Arc<Tap>,
    file: File,
    data: Vec<u8>,
    bytes: usize,
    failed: bool,
}

fn header(bytes: u32) -> [u8; 44] {
    let mut h = [0u8; 44];
    h[..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&(36 + bytes).to_le_bytes());
    h[8..16].copy_from_slice(b"WAVEfmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..24].copy_from_slice(&[1, 0, 2, 0]); // PCM, stereo
    h[24..28].copy_from_slice(&(RATE as u32).to_le_bytes());
    h[28..32].copy_from_slice(&(4 * RATE as u32).to_le_bytes());
    h[32..36].copy_from_slice(&[4, 0, 16, 0]);
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&bytes.to_le_bytes());
    h
}

impl Recorder {
    pub fn new(path: &std::ffi::OsStr) -> io::Result<Self> {
        let mut file = File::create_new(path)?;
        file.write_all(&header(0))?;
        Ok(Self {
            tap: Arc::new(Tap { data: Mutex::new(Vec::with_capacity(WINDOW)), lost: AtomicU32::new(0) }),
            file,
            data: Vec::with_capacity(WINDOW),
            bytes: 0,
            failed: false,
        })
    }

    pub fn save(&mut self) -> io::Result<u32> {
        if self.failed || self.bytes >= MAX_BYTES {
            return Ok(0);
        }
        if let Ok(mut pending) = self.tap.data.lock() {
            std::mem::swap(&mut self.data, &mut pending);
        }
        if !self.data.is_empty() {
            self.failed = true;
            self.data.truncate(MAX_BYTES - self.bytes);
            self.file.write_all(&self.data)?;
            self.bytes += self.data.len();
            self.file.rewind()?;
            self.file.write_all(&header(self.bytes as u32))?;
            self.file.seek(io::SeekFrom::End(0))?;
            self.data.clear();
            self.failed = false;
        }
        Ok(self.tap.lost.swap(0, Ordering::Relaxed))
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.save();
    }
}
