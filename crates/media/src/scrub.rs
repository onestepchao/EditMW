//! Port of `Engine/ScrubCache.swift`: pre-decodes 12 fps preview-sized frames in a single forward
//! pass so timeline scrubbing composites on the GPU immediately (<5 ms), while exact 4K seeking
//! settles asynchronously once the drag pauses.

use std::path::Path;

use crate::decoder::{VideoDecoder, YuvFrame};
use crate::read_guard::PlaybackGate;

pub const SCRUB_RATE: f64 = 12.0;
pub const SCRUB_MAX_SIDE: u32 = 1280;

pub struct ScrubCache {
    frames: Vec<YuvFrame>,
    duration_sec: f64,
}

impl ScrubCache {
    /// Reads `path` sequentially start-to-end once (much faster than random GOP seeks), keeping
    /// a scaled YUV420 frame every `1 / SCRUB_RATE` seconds.
    pub fn build(path: impl AsRef<Path>) -> Result<Self, String> {
        let mut dec = VideoDecoder::open(path, false)?;
        let info = dec.info().clone();
        let (out_w, out_h) = fit_even(info.width, info.height, SCRUB_MAX_SIDE);

        let mut frames = Vec::new();
        let mut next_capture_sec = 0.0;
        let step = 1.0 / SCRUB_RATE;

        while let Some(frame) = dec.next_frame_scaled(out_w, out_h)? {
            PlaybackGate::wait_until_idle();
            if frames.is_empty() || frame.pts_sec + 0.001 >= next_capture_sec {
                frames.push(frame);
                next_capture_sec = frames.len() as f64 * step;
            }
        }

        let duration_sec = if info.duration_sec > 0.0 {
            info.duration_sec
        } else {
            frames.last().map(|f| f.pts_sec + step).unwrap_or(0.0)
        };

        Ok(Self { frames, duration_sec })
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn duration_sec(&self) -> f64 {
        self.duration_sec
    }

    /// Returns the cached frame nearest `time_sec` in O(1) (`Arc` clone, zero pixel copy).
    pub fn frame_at(&self, time_sec: f64) -> Option<YuvFrame> {
        if self.frames.is_empty() {
            return None;
        }
        let idx = ((time_sec.max(0.0) * SCRUB_RATE).round() as usize).min(self.frames.len() - 1);
        Some(self.frames[idx].clone())
    }
}

fn fit_even(w: u32, h: u32, max_side: u32) -> (u32, u32) {
    let longest = w.max(h);
    if longest <= max_side {
        return (w & !1, h & !1);
    }
    let scale = max_side as f64 / longest as f64;
    let nw = ((w as f64 * scale).round() as u32).max(2) & !1;
    let nh = ((h as f64 * scale).round() as u32).max(2) & !1;
    (nw, nh)
}
