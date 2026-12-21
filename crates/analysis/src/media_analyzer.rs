//! Port of `Magic/MediaAnalyzer.swift`: offline clip visual quality analysis
//! (sharpness via Laplacian variance, exposure/luma, frame-to-frame motion, Hasler-Süsstrunk
//! colourfulness, skin-region face heuristic) and spectral-flux beat/bar detection for music.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use editroom_core::MediaKind;
use editroom_media::{decode_audio_stereo, grab_rgba_frame, probe_media};
use serde::{Deserialize, Serialize};

use crate::fft::{fft_in_place, hann_window, Complex};

const ANALYSIS_VERSION: u32 = 2;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClipSample {
    pub time: f64,
    /// Average brightness, `0.0..=1.0`.
    pub luma: f64,
    /// Laplacian edge variance (focus / detail).
    pub sharpness: f64,
    /// Mean absolute grayscale delta from previous sample.
    pub motion: f64,
    /// Hasler & Süsstrunk colourfulness metric (`0.0..=1.5`).
    pub color: f64,
    pub faces: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aesthetic: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub utility: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClipAnalysis {
    pub duration: f64,
    /// Unix epoch seconds if file creation/modification time is available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_unix: Option<f64>,
    pub samples: Vec<ClipSample>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MusicAnalysis {
    pub duration: f64,
    pub bpm: f64,
    pub beats: Vec<f64>,
    pub bar_phase: usize,
    pub energy: Vec<f32>,
}

impl MusicAnalysis {
    pub fn period(&self) -> f64 {
        if self.bpm > 1e-3 {
            60.0 / self.bpm
        } else {
            0.5
        }
    }

    pub fn is_bar_start(&self, beat: usize) -> bool {
        (beat as isize - self.bar_phase as isize).rem_euclid(4) == 0
    }
}

pub fn data_subdir(name: &str) -> PathBuf {
    let base = std::env::var_os("EDITMW_DATA_DIR")
        .map(PathBuf::from)
        .or_else(|| dirs::data_dir().map(|d| d.join("EditMW")))
        .unwrap_or_else(|| std::env::temp_dir().join("EditMW"));
    let dir = base.join(name);
    if fs::create_dir_all(&dir).is_ok() {
        let probe = dir.join(".editmw_write_test");
        if fs::write(&probe, b"").is_ok() {
            let _ = fs::remove_file(&probe);
            return dir;
        }
    }
    let fallback = std::env::temp_dir().join("EditMW").join(name);
    let _ = fs::create_dir_all(&fallback);
    fallback
}

pub fn file_cache_key(path: &Path) -> String {
    let meta = fs::metadata(path).ok();
    let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let mtime = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let stamp = format!("{}|{}|{}", path.display(), size, mtime);
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in stamp.as_bytes() {
        hash = (hash ^ (*b as u64)).wrapping_mul(0x100000001b3);
    }
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("media")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .take(40)
        .collect::<String>();
    format!("{stem}-{hash:016x}")
}

fn cache_path(path: &Path, kind: &str) -> PathBuf {
    data_subdir("Analysis").join(format!("{}-{kind}-v{ANALYSIS_VERSION}.json", file_cache_key(path)))
}

fn read_cache<T: for<'de> Deserialize<'de>>(p: &Path) -> Option<T> {
    let bytes = fs::read(p).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn write_cache<T: Serialize>(p: &Path, value: &T) {
    if let Ok(bytes) = serde_json::to_vec(value) {
        let _ = fs::write(p, bytes);
    }
}

struct FrameMeasure {
    prev_gray: Option<Vec<u8>>,
}

impl FrameMeasure {
    const W: usize = 160;
    const H: usize = 90;

    fn new() -> Self {
        Self { prev_gray: None }
    }

    fn sample(&mut self, w: u32, h: u32, rgba: &[u8], time: f64) -> Option<ClipSample> {
        if w == 0 || h == 0 || rgba.len() < (w * h * 4) as usize {
            return None;
        }
        let sw = Self::W;
        let sh = Self::H;
        let mut gray = vec![0u8; sw * sh];
        let mut rg = Vec::with_capacity(48 * 27);
        let mut yb = Vec::with_capacity(48 * 27);
        let mut skin_pixels = 0usize;

        for y in 0..sh {
            let sy = ((y as u64 * h as u64) / sh as u64).min(h as u64 - 1) as usize;
            for x in 0..sw {
                let sx = ((x as u64 * w as u64) / sw as u64).min(w as u64 - 1) as usize;
                let idx = (sy * w as usize + sx) * 4;
                let r = rgba[idx] as f64;
                let g = rgba[idx + 1] as f64;
                let b = rgba[idx + 2] as f64;
                let l = (0.299 * r + 0.587 * g + 0.114 * b).clamp(0.0, 255.0);
                gray[y * sw + x] = l as u8;

                // Lightweight YCbCr skin-tone cluster heuristic (central 70% frame)
                if x > sw / 7 && x < sw * 6 / 7 && y > sh / 10 && y < sh * 9 / 10 {
                    let cb = 128.0 - 0.168736 * r - 0.331264 * g + 0.5 * b;
                    let cr = 128.0 + 0.5 * r - 0.418688 * g - 0.081312 * b;
                    if l > 45.0 && (77.0..=127.0).contains(&cb) && (133.0..=173.0).contains(&cr) {
                        skin_pixels += 1;
                    }
                }
            }
        }

        // Downsampled 48x27 Hasler & Süsstrunk colourfulness
        for y in 0..27usize {
            let sy = ((y as u64 * h as u64) / 27).min(h as u64 - 1) as usize;
            for x in 0..48usize {
                let sx = ((x as u64 * w as u64) / 48).min(w as u64 - 1) as usize;
                let idx = (sy * w as usize + sx) * 4;
                let r = rgba[idx] as f64;
                let g = rgba[idx + 1] as f64;
                let b = rgba[idx + 2] as f64;
                rg.push(r - g);
                yb.push(0.5 * (r + g) - b);
            }
        }

        let luma = gray.iter().map(|&v| v as f64).sum::<f64>() / (sw * sh) as f64 / 255.0;

        // Laplacian variance for focus/sharpness
        let mut lap = Vec::with_capacity((sw - 2) * (sh - 2));
        for y in 1..(sh - 1) {
            let row = y * sw;
            for x in 1..(sw - 1) {
                let c = gray[row + x] as f64 * 4.0;
                let n = gray[row + x - 1] as f64
                    + gray[row + x + 1] as f64
                    + gray[row - sw + x] as f64
                    + gray[row + sw + x] as f64;
                lap.push(n - c);
            }
        }
        let lap_mean = lap.iter().sum::<f64>() / lap.len().max(1) as f64;
        let sharpness = lap
            .iter()
            .map(|&v| {
                let d = v - lap_mean;
                d * d
            })
            .sum::<f64>()
            / lap.len().max(1) as f64;

        let motion = if let Some(prev) = &self.prev_gray {
            let diff: u64 = gray
                .iter()
                .zip(prev.iter())
                .map(|(&a, &b)| (a as i32 - b as i32).unsigned_abs() as u64)
                .sum();
            diff as f64 / (sw * sh) as f64 / 255.0
        } else {
            0.0
        };
        self.prev_gray = Some(gray);

        let stats = |vals: &[f64]| -> (f64, f64) {
            let m = vals.iter().sum::<f64>() / vals.len().max(1) as f64;
            let var = vals
                .iter()
                .map(|&v| {
                    let d = v - m;
                    d * d
                })
                .sum::<f64>()
                / vals.len().max(1) as f64;
            (m, var.sqrt())
        };
        let (mrg, srg) = stats(&rg);
        let (myb, syb) = stats(&yb);
        let color = ((srg * srg + syb * syb).sqrt() + 0.3 * (mrg * mrg + myb * myb).sqrt()) / 110.0;

        let skin_frac = skin_pixels as f64 / (sw * sh) as f64;
        let faces = if (0.04..=0.45).contains(&skin_frac) { 1 } else { 0 };

        Some(ClipSample {
            time,
            luma,
            sharpness,
            motion,
            color: color.min(1.5),
            faces,
            aesthetic: None,
            utility: None,
        })
    }
}

/// Analyzes a video or photo offline (cached to `%APPDATA%\EditMW\Analysis`).
pub fn analyze_clip(path: impl AsRef<Path>, kind: MediaKind) -> Result<ClipAnalysis, String> {
    let path = path.as_ref();
    let cache = cache_path(path, "clip");
    if let Some(hit) = read_cache::<ClipAnalysis>(&cache) {
        return Ok(hit);
    }

    let probed = probe_media(path)?;
    let created_unix = fs::metadata(path)
        .ok()
        .and_then(|m| m.created().or_else(|_| m.modified()).ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64());

    let mut measure = FrameMeasure::new();
    let result = if kind == MediaKind::Image || probed.kind == MediaKind::Image {
        let (w, h, rgba) = grab_rgba_frame(path, &probed, 0.0, 320)?;
        let sample = measure
            .sample(w, h, &rgba, 0.0)
            .ok_or_else(|| "failed to sample image frame".to_string())?;
        ClipAnalysis {
            duration: 5.0,
            created_unix,
            samples: vec![sample],
        }
    } else {
        let duration = probed.duration_sec;
        if duration <= 0.1 {
            return Err("clip too short to analyze".into());
        }
        // Up to ~32 evenly spaced samples across the clip (fast offline analysis).
        let step = (duration / 32.0).max(0.25);
        let mut samples = Vec::new();
        let mut t = step * 0.5;
        while t < duration - 0.04 {
            if let Ok((w, h, rgba)) = grab_rgba_frame(path, &probed, t, 320) {
                if let Some(s) = measure.sample(w, h, &rgba, t) {
                    samples.push(s);
                }
            }
            t += step;
        }
        if samples.is_empty() {
            let (w, h, rgba) = grab_rgba_frame(path, &probed, 0.0, 320)?;
            if let Some(s) = measure.sample(w, h, &rgba, 0.0) {
                samples.push(s);
            }
        }
        if samples.is_empty() {
            return Err("no video frames decoded for analysis".into());
        }
        ClipAnalysis {
            duration,
            created_unix,
            samples,
        }
    };

    write_cache(&cache, &result);
    Ok(result)
}

/// Analyzes an audio file's tempo, beats, bar starts, and per-beat energy (cached on disk).
pub fn analyze_music(path: impl AsRef<Path>) -> Result<MusicAnalysis, String> {
    let path = path.as_ref();
    let cache = cache_path(path, "beat");
    if let Some(hit) = read_cache::<MusicAnalysis>(&cache) {
        return Ok(hit);
    }

    let decoded = decode_audio_stereo(path, 22_050)?;
    let frames = decoded.frames();
    let mut mono = Vec::with_capacity(frames);
    for i in 0..frames {
        mono.push(0.5 * (decoded.samples[i * 2] + decoded.samples[i * 2 + 1]));
    }
    let result = detect_beats(&mono, 22_050.0)
        .ok_or_else(|| "audio is too short or silent for beat detection".to_string())?;
    write_cache(&cache, &result);
    Ok(result)
}

/// Exact Rust port of `MediaAnalyzer.beats(_:rate:)`.
pub fn detect_beats(x: &[f32], rate: f64) -> Option<MusicAnalysis> {
    let n = 1024usize;
    let hop = 512usize;
    if x.len() <= n * 8 || (x.len() as f64) <= rate * 6.0 {
        return None;
    }

    let window = hann_window(n);
    let frames = (x.len() - n) / hop;
    let half = n / 2;
    let low_bins = ((150.0 / (rate / n as f64)) as usize).max(2).min(half);

    let mut prev = vec![0.0f32; half];
    let mut flux = vec![0.0f32; frames];
    let mut low = vec![0.0f32; frames];
    let mut rms = vec![0.0f32; frames];
    let mut buf = vec![Complex::default(); n];

    for f in 0..frames {
        let off = f * hop;
        let mut sq = 0.0f64;
        for i in 0..n {
            let v = x[off + i] * window[i];
            sq += (v as f64) * (v as f64);
            buf[i] = Complex::new(v as f64, 0.0);
        }
        rms[f] = (sq / n as f64).sqrt() as f32;
        fft_in_place(&mut buf, false);

        let mut total = 0.0f32;
        let mut bass = 0.0f32;
        for k in 1..half {
            let mag = buf[k].mag() as f32;
            let v = (100.0 * mag).ln_1p();
            let d = v - prev[k];
            if d > 0.0 {
                total += d;
                if k < low_bins {
                    bass += d;
                }
            }
            prev[k] = v;
        }
        flux[f] = total;
        low[f] = bass;
    }

    let fps = rate / hop as f64;
    let detrend = |a: &[f32]| -> Vec<f32> {
        let r = ((fps * 0.25) as usize).max(1);
        let mut prefix = vec![0.0f32; a.len() + 1];
        for i in 0..a.len() {
            prefix[i + 1] = prefix[i] + a[i];
        }
        (0..a.len())
            .map(|i| {
                let lo = i.saturating_sub(r);
                let hi = (i + r + 1).min(a.len());
                let m = (prefix[hi] - prefix[lo]) / (hi - lo).max(1) as f32;
                (a[i] - m).max(0.0)
            })
            .collect()
    };

    let env = detrend(&flux);
    let bass_env = detrend(&low);

    // Autocorrelation weighted toward 120 BPM
    let mut best_bpm = 120.0f64;
    let mut best_score = f64::NEG_INFINITY;
    let mut bpm10 = 700;
    while bpm10 <= 1800 {
        let bpm = bpm10 as f64 / 10.0;
        let lag = 60.0 / bpm * fps;
        let l0 = lag as usize;
        let frac = (lag - l0 as f64) as f32;
        if l0 + 1 < env.len() {
            let mut s = 0.0f32;
            let count = env.len() - l0 - 1;
            for i in 0..count {
                let v = env[i + l0] * (1.0 - frac) + env[i + l0 + 1] * frac;
                s += env[i] * v;
            }
            let octave = (bpm / 120.0).log2();
            let weighted = (s as f64) / (count.max(1) as f64)
                * (-0.5 * octave * octave / (0.9 * 0.9)).exp();
            if weighted > best_score {
                best_score = weighted;
                best_bpm = bpm;
            }
        }
        bpm10 += 2;
    }

    let period = 60.0 / best_bpm * fps;
    let env_top = env.iter().copied().fold(0.0f32, f32::max).max(1e-6);
    let bass_top = bass_env.iter().copied().fold(0.0f32, f32::max).max(1e-6);
    let pulse: Vec<f32> = env
        .iter()
        .zip(bass_env.iter())
        .map(|(&e, &b)| e / env_top + b / bass_top)
        .collect();

    let mut phase = 0.0f64;
    let mut phase_score = -1.0f32;
    let mut p = 0.0f64;
    while p < period {
        let mut s = 0.0f32;
        let mut t = p;
        while (t as usize) < pulse.len() {
            s += pulse[t as usize];
            t += period;
        }
        if s > phase_score {
            phase_score = s;
            phase = p;
        }
        p += 0.5;
    }

    let mut beat_frames = vec![phase];
    let mut t = phase;
    loop {
        let predicted = t + period;
        if (predicted as usize) + 1 >= pulse.len() {
            break;
        }
        let lo = (predicted - period * 0.08).max(0.0) as usize;
        let hi = ((predicted + period * 0.08) as usize).min(pulse.len() - 1);
        let mut at = predicted;
        let mut top = 0.0f32;
        for i in lo..=hi {
            if pulse[i] > top {
                top = pulse[i];
                at = i as f64;
            }
        }
        t = if top > 0.0 {
            predicted + (at - predicted) * 0.5
        } else {
            predicted
        };
        beat_frames.push(t);
    }

    if beat_frames.len() > 8 {
        let k = beat_frames.len() as f64;
        let mean_i = (k - 1.0) / 2.0;
        let mean_t = beat_frames.iter().sum::<f64>() / k;
        let mut num = 0.0;
        let mut den = 0.0;
        for (i, &b) in beat_frames.iter().enumerate() {
            let di = i as f64 - mean_i;
            num += di * (b - mean_t);
            den += di * di;
        }
        let slope = if den > 1e-12 { num / den } else { period };
        let intercept = mean_t - slope * mean_i;
        let fitted: Vec<f64> = (0..beat_frames.len())
            .map(|i| intercept + slope * i as f64)
            .collect();
        let residual = (beat_frames
            .iter()
            .zip(fitted.iter())
            .map(|(&a, &b)| (a - b) * (a - b))
            .sum::<f64>()
            / k)
            .sqrt()
            / fps;
        if residual < 0.03 {
            beat_frames = fitted.into_iter().filter(|&b| b >= 0.0).collect();
        } else {
            let orig = beat_frames.clone();
            beat_frames = (0..orig.len())
                .map(|i| {
                    let lo = i.saturating_sub(1);
                    let hi = (i + 1).min(orig.len() - 1);
                    orig[lo..=hi].iter().sum::<f64>() / (hi - lo + 1) as f64
                })
                .collect();
        }
    }

    let bpm = if beat_frames.len() > 1 {
        let avg_frames =
            (*beat_frames.last().unwrap() - beat_frames[0]) / (beat_frames.len() - 1) as f64;
        if avg_frames > 1e-6 {
            60.0 / (avg_frames / fps)
        } else {
            best_bpm
        }
    } else {
        best_bpm
    };

    let mut bar_phase = 0usize;
    let mut bar_score = -1.0f32;
    for m in 0..4 {
        let mut s = 0.0f32;
        for (i, &b) in beat_frames.iter().enumerate() {
            if i % 4 == m {
                let k = (b.round() as isize).clamp(0, (bass_env.len() - 1) as isize) as usize;
                s += bass_env[k] + 0.25 * env[k];
            }
        }
        if s > bar_score {
            bar_score = s;
            bar_phase = m;
        }
    }

    let mut energy = Vec::with_capacity(beat_frames.len());
    for (i, &b) in beat_frames.iter().enumerate() {
        let lo = (b as usize).min(rms.len());
        let hi = if i + 1 < beat_frames.len() {
            (beat_frames[i + 1] as usize).min(rms.len())
        } else {
            ((b + period) as usize).min(rms.len())
        };
        if hi > lo {
            let avg = rms[lo..hi].iter().sum::<f32>() / (hi - lo) as f32;
            energy.push(avg);
        } else {
            energy.push(0.0);
        }
    }
    let top_e = energy.iter().copied().fold(0.0f32, f32::max);
    if top_e > 0.0 {
        for e in &mut energy {
            *e /= top_e;
        }
    }

    let offset = (n / 2) as f64 / rate;
    let beats: Vec<f64> = beat_frames.into_iter().map(|b| b / fps + offset).collect();

    Some(MusicAnalysis {
        duration: x.len() as f64 / rate,
        bpm,
        beats,
        bar_phase,
        energy,
    })
}
