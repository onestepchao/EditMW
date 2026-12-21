//! Port of `Engine/AudioScrubber.swift`: instant low-latency (~10 ms) audio scrubbing from a
//! pre-rendered stereo mix buffer with anti-click fade-in/out envelopes.

use std::sync::Arc;

use crate::mixer::TimelineMix;

pub const SCRUB_SNIPPET_SEC: f64 = 0.08;
pub const SCRUB_SAMPLE_RATE: u32 = 32_000;
pub const SCRUB_MAX_SECONDS: f64 = 45.0 * 60.0;

pub struct ScrubberState {
    samples: Arc<Vec<i16>>,
    read_frame: usize,
    remaining: usize,
    fade_in: usize,
}

impl Default for ScrubberState {
    fn default() -> Self {
        Self {
            samples: Arc::new(Vec::new()),
            read_frame: 0,
            remaining: 0,
            fade_in: 0,
        }
    }
}

impl ScrubberState {
    pub fn load_mix(&mut self, mix: &TimelineMix) {
        self.samples = mix.render_for_scrubber(SCRUB_SAMPLE_RATE, SCRUB_MAX_SECONDS);
        self.remaining = 0;
    }

    pub fn is_ready(&self) -> bool {
        !self.samples.is_empty()
    }

    pub fn trigger_at(&mut self, time_sec: f64) {
        self.read_frame = (time_sec.max(0.0) * SCRUB_SAMPLE_RATE as f64) as usize;
        self.remaining = (SCRUB_SNIPPET_SEC * SCRUB_SAMPLE_RATE as f64) as usize;
        self.fade_in = 0;
    }

    pub fn silence(&mut self) {
        self.remaining = 0;
    }

    /// Mixes scrub burst audio into an interleaved output buffer at `dev_rate` Hz.
    pub fn render_into(&mut self, out: &mut [f32], channels: usize, dev_rate: u32) {
        if channels == 0 {
            return;
        }
        let out_frames = out.len() / channels;
        if self.remaining == 0 || self.samples.is_empty() {
            out.fill(0.0);
            return;
        }

        let total = self.samples.len() / 2;
        let step = SCRUB_SAMPLE_RATE as f64 / dev_rate.max(1) as f64;
        let mut frac_pos = self.read_frame as f64;

        for i in 0..out_frames {
            let pos = frac_pos as usize;
            let (l, r) = if self.remaining > 0 && pos < total {
                let mut g = 1.0f32;
                if self.fade_in < 96 {
                    g = self.fade_in as f32 / 96.0;
                    self.fade_in += 1;
                }
                if self.remaining < 160 {
                    g *= self.remaining as f32 / 160.0;
                }
                let ls = self.samples[pos * 2] as f32 / 32768.0 * g;
                let rs = self.samples[pos * 2 + 1] as f32 / 32768.0 * g;
                self.remaining = self.remaining.saturating_sub(1);
                frac_pos += step;
                (ls, rs)
            } else {
                (0.0, 0.0)
            };
            for ch in 0..channels {
                out[i * channels + ch] = if ch == 0 { l } else if ch == 1 { r } else { 0.0 };
            }
        }
        self.read_frame = frac_pos as usize;
    }

    /// Peak level `0..=1` around `time_sec`, matching `AudioScrubber.peak(at:seconds:)`.
    pub fn peak_at(&self, time_sec: f64, seconds: f64) -> f32 {
        let a = (time_sec.max(0.0) * SCRUB_SAMPLE_RATE as f64) as usize * 2;
        let b = (a + (seconds.max(0.001) * SCRUB_SAMPLE_RATE as f64) as usize * 2)
            .min(self.samples.len());
        if a >= b {
            return 0.0;
        }
        let mut m = 0i32;
        for &s in &self.samples[a..b] {
            m = m.max((s as i32).abs());
        }
        (m as f32 / 32768.0).min(1.0)
    }
}
