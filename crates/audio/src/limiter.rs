//! Exact Rust port of `Engine/Limiter.swift`:
//! - `TruePeakDetector`: ITU-R BS.1770 4× oversampled true-peak detector (16-tap Hann-windowed sinc)
//! - `PeakLimiter`: 5 ms look-ahead stereo true-peak limiter at 48 kHz with smooth moving-average
//!   attack and 80 ms exponential release.

use std::collections::VecDeque;
use std::f64::consts::PI;
use std::sync::OnceLock;

/// Taps on each side of the inter-sample gap (total 2 * HALF = 16 taps).
pub const TRUE_PEAK_HALF: usize = 8;
const TAPS: usize = TRUE_PEAK_HALF * 2;

fn sinc_phases() -> &'static [[f32; TAPS]; 3] {
    static PHASES: OnceLock<[[f32; TAPS]; 3]> = OnceLock::new();
    PHASES.get_or_init(|| {
        let mut out = [[0.0f32; TAPS]; 3];
        let fracs = [0.25_f64, 0.5, 0.75];
        for (pi, &p) in fracs.iter().enumerate() {
            let mut c = [0.0_f64; TAPS];
            let mut sum = 0.0_f64;
            for (idx, j) in (-(TRUE_PEAK_HALF as isize - 1)..=(TRUE_PEAK_HALF as isize)).enumerate() {
                let x = p - j as f64;
                let sinc = (PI * x).sin() / (PI * x);
                let w = 0.5 + 0.5 * (PI * x / (TRUE_PEAK_HALF as f64 + 0.5)).cos();
                c[idx] = sinc * w;
                sum += c[idx];
            }
            for idx in 0..TAPS {
                out[pi][idx] = (c[idx] / sum) as f32;
            }
        }
        out
    })
}

/// Finds the 4× oversampled true peak of stereo 48 kHz audio (BS.1770 inter-sample peaks).
#[derive(Clone)]
pub struct TruePeakDetector {
    left: [f32; TAPS],
    right: [f32; TAPS],
    head: usize,
}

impl Default for TruePeakDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl TruePeakDetector {
    pub fn new() -> Self {
        Self {
            left: [0.0; TAPS],
            right: [0.0; TAPS],
            head: 0,
        }
    }

    /// Feeds the next stereo frame and returns the peak (including 3 sub-sample gaps)
    /// for the frame `TRUE_PEAK_HALF` frames behind.
    #[inline]
    pub fn push(&mut self, l: f32, r: f32) -> f32 {
        self.left[self.head] = l;
        self.right[self.head] = r;
        self.head = (self.head + 1) % TAPS;

        let at = (self.head + TRUE_PEAK_HALF - 1) % TAPS;
        let mut peak = self.left[at].abs().max(self.right[at].abs());
        let phases = sinc_phases();
        for c in phases {
            let mut a = 0.0f32;
            let mut b = 0.0f32;
            for j in 0..TAPS {
                let k = (self.head + j) % TAPS;
                a += c[j] * self.left[k];
                b += c[j] * self.right[k];
            }
            peak = peak.max(a.abs()).max(b.abs());
        }
        peak
    }
}

/// 5 ms look-ahead stereo true-peak limiter at 48 kHz (exact port of `Limiter.swift`).
pub struct PeakLimiter {
    pub ceiling: f32,
    ahead: usize,
    release: f64,
    detector: TruePeakDetector,
    delay_l: Vec<f32>,
    delay_r: Vec<f32>,
    delay_head: usize,
    window: VecDeque<(usize, f32)>,
    frame: usize,
    held: Vec<f64>,
    held_head: usize,
    held_sum: f64,
    gain: f64,
}

impl PeakLimiter {
    pub fn new(ceiling_db: f64) -> Self {
        let ceiling = 10.0_f64.powf(ceiling_db / 20.0) as f32;
        let ahead = 240; // 5 ms at 48 kHz
        let total = TRUE_PEAK_HALF + ahead;
        Self {
            ceiling,
            ahead,
            release: (-1.0_f64 / (0.08 * 48_000.0)).exp(),
            detector: TruePeakDetector::new(),
            delay_l: vec![0.0; total],
            delay_r: vec![0.0; total],
            delay_head: 0,
            window: VecDeque::with_capacity(ahead + 4),
            frame: 0,
            held: vec![1.0; ahead],
            held_head: 0,
            held_sum: ahead as f64,
            gain: 1.0,
        }
    }

    pub fn latency(&self) -> usize {
        TRUE_PEAK_HALF + self.ahead
    }

    /// Limits interleaved stereo `[L, R, L, R, ...]` in place. Output lags input by `latency()` frames.
    pub fn process(&mut self, samples: &mut [f32]) {
        let mut i = 0;
        while i + 1 < samples.len() {
            let (l, r) = self.step(samples[i], samples[i + 1]);
            samples[i] = l;
            samples[i + 1] = r;
            i += 2;
        }
    }

    /// Flushes the remaining `latency()` frames still buffered inside the limiter.
    pub fn flush(&mut self) -> Vec<f32> {
        let mut out = vec![0.0f32; self.latency() * 2];
        self.process(&mut out);
        out
    }

    /// Processes an entire stereo buffer in-place without changing its length (compensates latency).
    pub fn process_aligned(&mut self, samples: &mut [f32]) {
        let total_frames = samples.len() / 2;
        if total_frames == 0 {
            return;
        }
        let lat = self.latency();
        let mut padded = Vec::with_capacity((total_frames + lat) * 2);
        padded.extend_from_slice(samples);
        padded.resize((total_frames + lat) * 2, 0.0);
        self.process(&mut padded);
        samples.copy_from_slice(&padded[lat * 2..(lat + total_frames) * 2]);
    }

    #[inline]
    fn step(&mut self, l: f32, r: f32) -> (f32, f32) {
        let peak = self.detector.push(l, r);
        let allowed = if peak > self.ceiling {
            self.ceiling / peak
        } else {
            1.0
        };
        while let Some(&(_, g)) = self.window.back() {
            if g >= allowed {
                self.window.pop_back();
            } else {
                break;
            }
        }
        self.window.push_back((self.frame, allowed));
        while let Some(&(at, _)) = self.window.front() {
            if at + self.ahead + 1 <= self.frame {
                self.window.pop_front();
            } else {
                break;
            }
        }
        self.frame += 1;

        let low = self.window.front().map(|&(_, g)| g as f64).unwrap_or(1.0);
        self.held_sum += low - self.held[self.held_head];
        self.held[self.held_head] = low;
        self.held_head = (self.held_head + 1) % self.held.len();
        let target = (self.held_sum / self.held.len() as f64).min(1.0);
        self.gain = if target < self.gain {
            target
        } else {
            target - (target - self.gain) * self.release
        };

        let out_l = self.delay_l[self.delay_head];
        let out_r = self.delay_r[self.delay_head];
        self.delay_l[self.delay_head] = l;
        self.delay_r[self.delay_head] = r;
        self.delay_head = (self.delay_head + 1) % self.delay_l.len();

        let g = self.gain as f32;
        (
            (out_l * g).clamp(-self.ceiling, self.ceiling),
            (out_r * g).clamp(-self.ceiling, self.ceiling),
        )
    }
}
