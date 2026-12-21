//! Port of `Engine/ScrubCache.swift`: pre-decodes preview-sized frames in a single forward pass
//! so timeline scrubbing composites on the GPU immediately (<5 ms), while exact 4K seeking
//! settles asynchronously once the drag pauses.
//!
//! Memory is strictly bounded (`SCRUB_MAX_BYTES` and `SCRUB_MAX_FRAMES`): longer clips
//! automatically widen their sampling interval so importing long footage never exhausts RAM.

use std::path::Path;

use crate::decoder::{VideoDecoder, YuvFrame};
use crate::read_guard::PlaybackGate;

pub const SCRUB_RATE: f64 = 12.0;
pub const SCRUB_MAX_SIDE: u32 = 1280;
/// Hard cap on cached frames per asset (~256 MB worst case at 1280×720 YUV420).
pub const SCRUB_MAX_FRAMES: usize = 240;
/// Hard memory cap per asset in bytes (192 MiB).
pub const SCRUB_MAX_BYTES: usize = 192 * 1024 * 1024;

pub struct ScrubCache {
    frames: Vec<YuvFrame>,
    duration_sec: f64,
    step_sec: f64,
}

impl ScrubCache {
    /// Reads `path` sequentially start-to-end once (much faster than random GOP seeks), keeping
    /// a bounded set of scaled YUV420 frames evenly covering the clip's duration.
    pub fn build(path: impl AsRef<Path>) -> Result<Self, String> {
        let mut dec = VideoDecoder::open(path, false)?;
        let info = dec.info().clone();
        let (out_w, out_h) = fit_even(info.width, info.height, SCRUB_MAX_SIDE);

        let est_frame_bytes = ((out_w as usize) * (out_h as usize) * 3) / 2 + 1;
        let max_by_bytes = (SCRUB_MAX_BYTES / est_frame_bytes.max(1)).max(16);
        let frame_cap = SCRUB_MAX_FRAMES.min(max_by_bytes);

        let known_dur = info.duration_sec;
        let base_step = 1.0 / SCRUB_RATE;
        let mut step_sec = if known_dur > 0.0 {
            base_step.max(known_dur / frame_cap as f64)
        } else {
            base_step
        };

        let mut frames = Vec::new();
        let mut next_capture_sec = 0.0;

        while let Some(frame) = dec.next_frame_scaled(out_w, out_h)? {
            PlaybackGate::wait_until_idle();
            if frames.is_empty() || frame.pts_sec + 0.001 >= next_capture_sec {
                frames.push(frame);
                // If duration was unknown and we hit the cap, thin existing frames in half
                // and double the step size so memory stays strictly bounded.
                if frames.len() >= frame_cap && known_dur <= 0.0 {
                    let mut thinned = Vec::with_capacity(frames.len() / 2 + 1);
                    for (i, f) in frames.into_iter().enumerate() {
                        if i % 2 == 0 {
                            thinned.push(f);
                        }
                    }
                    frames = thinned;
                    step_sec *= 2.0;
                }
                next_capture_sec = frames.len() as f64 * step_sec;
                if frames.len() >= frame_cap && known_dur > 0.0 {
                    break;
                }
            }
        }

        let duration_sec = if known_dur > 0.0 {
            known_dur
        } else {
            frames.last().map(|f| f.pts_sec + step_sec).unwrap_or(0.0)
        };

        Ok(Self {
            frames,
            duration_sec,
            step_sec,
        })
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
        let step = self.step_sec.max(1e-6);
        let idx = ((time_sec.max(0.0) / step).round() as usize).min(self.frames.len() - 1);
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
