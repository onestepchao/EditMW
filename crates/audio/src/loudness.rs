//! Exact Rust port of `Engine/Loudness.swift` (`LoudnessMeter`: ITU-R BS.1770-4 integrated LUFS,
//! sample peak dBFS, and 4× oversampled true peak dBTP) plus offline timeline audio rendering
//! and the 4-round loudness-target gain+limiter solver from `Exporter.swift`.

use editroom_core::Project;
use editroom_media::{decode_audio_stereo, MediaStore};
use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::limiter::{PeakLimiter, TruePeakDetector, TRUE_PEAK_HALF};
use crate::mixer::TimelineMix;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoudnessResult {
    pub lufs: f64,
    pub peak_db: f64,
    pub true_peak_db: f64,
}

#[derive(Clone, Copy)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    fn new(b0: f64, b1: f64, b2: f64, a1: f64, a2: f64) -> Self {
        Self {
            b0,
            b1,
            b2,
            a1,
            a2,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    fn run(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// 48 kHz ITU-R BS.1770-4 K-weighting stage 1 (high shelf) + stage 2 (high-pass).
fn k_weighting_48k() -> [Biquad; 2] {
    [
        Biquad::new(
            1.53512485958697,
            -2.69169618940638,
            1.19839281085285,
            -1.69065929318241,
            0.73248077421585,
        ),
        Biquad::new(1.0, -2.0, 1.0, -1.99004745483398, 0.99007225036621),
    ]
}

fn power_to_lufs(power: f64) -> f64 {
    -0.691 + 10.0 * power.max(1e-12).log10()
}

fn amp_to_db(v: f32) -> f64 {
    if v > 0.0 {
        20.0 * (v as f64).log10()
    } else {
        -120.0
    }
}

/// Measures ITU-R BS.1770-4 integrated LUFS, sample peak, and true peak of interleaved stereo 48 kHz PCM,
/// optionally applying `gain_db` and a look-ahead `PeakLimiter` at `limit_db`.
pub fn measure_stereo_48k(
    samples: &[f32],
    gain_db: f64,
    limit_db: Option<f64>,
) -> Option<LoudnessResult> {
    if samples.len() < 2 {
        return None;
    }
    let gain = 10.0_f64.powf(gain_db / 20.0) as f32;
    let mut left = k_weighting_48k();
    let mut right = k_weighting_48k();

    // 100 ms steps at 48 kHz; 400 ms blocks (75% overlap) = 4 consecutive steps
    const STEP: usize = 4800;
    let mut steps: Vec<f64> = Vec::with_capacity(samples.len() / (STEP * 2) + 4);
    let mut acc = 0.0_f64;
    let mut count = 0usize;
    let mut peak = 0.0f32;
    let mut true_peak = 0.0f32;
    let mut detector = TruePeakDetector::new();
    let mut limiter = limit_db.map(PeakLimiter::new);

    let feed = |chunk: &[f32],
                left: &mut [Biquad; 2],
                right: &mut [Biquad; 2],
                detector: &mut TruePeakDetector,
                peak: &mut f32,
                true_peak: &mut f32,
                acc: &mut f64,
                count: &mut usize,
                steps: &mut Vec<f64>| {
        let mut i = 0;
        while i + 1 < chunk.len() {
            let l = chunk[i];
            let r = chunk[i + 1];
            *peak = peak.max(l.abs()).max(r.abs());
            *true_peak = true_peak.max(detector.push(l, r));
            let xl0 = left[0].run(l as f64);
            let xl = left[1].run(xl0);
            let xr0 = right[0].run(r as f64);
            let xr = right[1].run(xr0);
            *acc += xl * xl + xr * xr;
            *count += 1;
            if *count == STEP {
                steps.push(*acc / STEP as f64);
                *acc = 0.0;
                *count = 0;
            }
            i += 2;
        }
    };

    const CHUNK_SAMPLES: usize = 16_384;
    let mut scratch = Vec::with_capacity(CHUNK_SAMPLES);
    for slice in samples.chunks(CHUNK_SAMPLES) {
        scratch.clear();
        scratch.extend_from_slice(slice);
        if (gain - 1.0).abs() > 1e-6 {
            for s in &mut scratch {
                *s *= gain;
            }
        }
        if let Some(lim) = &mut limiter {
            lim.process(&mut scratch);
        }
        feed(
            &scratch,
            &mut left,
            &mut right,
            &mut detector,
            &mut peak,
            &mut true_peak,
            &mut acc,
            &mut count,
            &mut steps,
        );
    }

    // Flush limiter + true-peak detector tail
    let mut tail = limiter.as_mut().map(|l| l.flush()).unwrap_or_default();
    tail.resize(tail.len() + TRUE_PEAK_HALF * 2, 0.0);
    feed(
        &tail,
        &mut left,
        &mut right,
        &mut detector,
        &mut peak,
        &mut true_peak,
        &mut acc,
        &mut count,
        &mut steps,
    );

    if steps.len() < 4 {
        return None;
    }

    let mut blocks = Vec::with_capacity(steps.len() - 3);
    for k in 0..=(steps.len() - 4) {
        blocks.push((steps[k] + steps[k + 1] + steps[k + 2] + steps[k + 3]) * 0.25);
    }

    let absolute: Vec<f64> = blocks
        .into_iter()
        .filter(|&p| power_to_lufs(p) > -70.0)
        .collect();
    if absolute.is_empty() {
        return None;
    }
    let abs_mean = absolute.iter().sum::<f64>() / absolute.len() as f64;
    let relative_gate = power_to_lufs(abs_mean) - 10.0;
    let gated: Vec<f64> = absolute
        .into_iter()
        .filter(|&p| power_to_lufs(p) > relative_gate)
        .collect();
    if gated.is_empty() {
        return None;
    }
    let integrated = power_to_lufs(gated.iter().sum::<f64>() / gated.len() as f64);

    Some(LoudnessResult {
        lufs: integrated,
        peak_db: amp_to_db(peak),
        true_peak_db: amp_to_db(true_peak.max(peak)),
    })
}

/// Decodes an exported file to 48 kHz stereo PCM via FFmpeg and measures its final loudness.
pub fn measure_file_loudness(path: impl AsRef<Path>) -> Option<LoudnessResult> {
    let decoded = decode_audio_stereo(path, 48_000).ok()?;
    measure_stereo_48k(&decoded.samples, 0.0, None)
}

/// Renders the entire `Project` timeline audio mix offline into 48 kHz interleaved stereo float PCM
/// (including per-clip 4-stage biquad equalizers).
pub fn render_project_audio_48k(project: &Project, media: &MediaStore) -> Vec<f32> {
    let duration = project.duration();
    if duration <= 0.0 {
        return Vec::new();
    }
    let mix = TimelineMix::build(project, media, 48_000);
    let total_frames = (duration * 48_000.0).ceil() as usize;
    let mut out = vec![0.0f32; total_frames * 2];
    let mut filters = std::collections::HashMap::new();
    let mut done = 0usize;
    while done < total_frames {
        let chunk = (total_frames - done).min(4096);
        let start_sec = done as f64 / 48_000.0;
        mix.render_block_at_rate(
            start_sec,
            chunk,
            48_000,
            &mut out[done * 2..(done + chunk) * 2],
            &mut filters,
        );
        done += chunk;
    }
    out
}

/// Solves `(gain_db, limit_db)` to reach `target_lufs` without exceeding `ceiling_db` true peak
/// (exact 4-round iterative solver from `Exporter.swift` lines 155–170).
pub fn solve_loudness_target(
    samples_48k: &[f32],
    target_lufs: f64,
    ceiling_db: f64,
) -> (f64, Option<f64>) {
    let Some(first) = measure_stereo_48k(samples_48k, 0.0, None) else {
        return (0.0, None);
    };
    let mut gain = (target_lufs - first.lufs).min(40.0);
    let mut limit = None;
    if first.true_peak_db + gain > ceiling_db {
        limit = Some(ceiling_db);
        for _ in 0..4 {
            let Some(limited) = measure_stereo_48k(samples_48k, gain, Some(ceiling_db)) else {
                break;
            };
            let short = target_lufs - limited.lufs;
            gain = (gain + short).min(40.0);
            if short.abs() < 0.1 {
                break;
            }
        }
    }
    (gain, limit)
}

/// Applies `gain_db` and optional latency-compensated `PeakLimiter` at `limit_db` in place.
pub fn apply_master_loudness(samples_48k: &mut [f32], gain_db: f64, limit_db: Option<f64>) {
    let gain = 10.0_f64.powf(gain_db / 20.0) as f32;
    if (gain - 1.0).abs() > 1e-6 {
        for s in samples_48k.iter_mut() {
            *s *= gain;
        }
    }
    if let Some(ceiling) = limit_db {
        let mut lim = PeakLimiter::new(ceiling);
        lim.process_aligned(samples_48k);
    }
}
