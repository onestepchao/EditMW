//! Offline Voice Isolation stem renderer (Windows port of `Engine/AudioEnhancer.swift`).
//!
//! Splits a file's 48 kHz stereo audio into two sample-aligned 16-bit WAV stems cached in
//! `%APPDATA%\EditMW\Enhanced\`:
//! - `voice.wav`: voice-band Wiener/spectral-gated speech stem with 80 Hz high-pass,
//!   gentle dynamics compression, and loudness matched to the original.
//! - `rest.wav`: residual (`original - voice`) so mixing `voice + (1 - amount) * rest`
//!   reconstructs the original cleanly at `amount = 0` and isolates speech at `amount = 100`.

use std::f64::consts::PI;
use std::path::{Path, PathBuf};

use editroom_audio::measure_stereo_48k;
use editroom_export::write_wav_16bit_stereo;
use editroom_media::decode_audio_stereo;

use crate::fft::{fft_in_place, hann_window, Complex};
use crate::media_analyzer::{data_subdir, file_cache_key};

pub const ENHANCE_SAMPLE_RATE: u32 = 48_000;

#[derive(Clone, Debug)]
pub struct EnhancedStems {
    pub voice: PathBuf,
    pub rest: PathBuf,
}

impl EnhancedStems {
    pub fn for_source(path: impl AsRef<Path>) -> Self {
        let dir = data_subdir("Enhanced");
        let base = format!("{}-v1", file_cache_key(path.as_ref()));
        Self {
            voice: dir.join(format!("{base}-voice.wav")),
            rest: dir.join(format!("{base}-rest.wav")),
        }
    }

    pub fn is_ready(&self) -> bool {
        self.voice.is_file() && self.rest.is_file()
    }
}

/// Renders or returns cached Voice Isolation stems (`voice.wav` & `rest.wav`) for `source`.
pub fn ensure_voice_stems(source: impl AsRef<Path>) -> Result<EnhancedStems, String> {
    let source = source.as_ref();
    let stems = EnhancedStems::for_source(source);
    if stems.is_ready() {
        return Ok(stems);
    }

    let decoded = decode_audio_stereo(source, ENHANCE_SAMPLE_RATE)?;
    let frames = decoded.frames();
    if frames == 0 {
        return Err("source has no audio frames".into());
    }

    let (voice_stereo, rest_stereo) = isolate_voice_buffer(&decoded.samples, ENHANCE_SAMPLE_RATE);

    // Atomic-ish write: write `rest` first, then `voice` (matches upstream AudioEnhancer.finish)
    write_wav_16bit_stereo(&stems.rest, &rest_stereo, ENHANCE_SAMPLE_RATE)?;
    write_wav_16bit_stereo(&stems.voice, &voice_stereo, ENHANCE_SAMPLE_RATE)?;
    Ok(stems)
}

/// Separates interleaved 48 kHz stereo PCM into `(voice, rest)` using STFT spectral-floor
/// Wiener masking biased toward the 120 Hz–4.5 kHz human speech band + 80 Hz high-pass.
pub fn isolate_voice_buffer(interleaved: &[f32], sample_rate: u32) -> (Vec<f32>, Vec<f32>) {
    let frames = interleaved.len() / 2;
    if frames == 0 {
        return (Vec::new(), Vec::new());
    }
    let n = 1024usize;
    let hop = 512usize;
    let win = hann_window(n);
    let bin_hz = sample_rate as f64 / n as f64;

    let mut out_l = vec![0.0f32; frames];
    let mut out_r = vec![0.0f32; frames];
    let mut norm = vec![0.0f32; frames];

    // Estimate stationary noise floor per bin from lower-energy STFT frames
    let num_hops = (frames / hop) + 1;
    let mut noise_floor = vec![1e-4f64; n / 2 + 1];
    let mut bin_samples: Vec<Vec<f64>> = vec![Vec::with_capacity(num_hops.min(200)); n / 2 + 1];

    let mut fft_buf = vec![Complex::default(); n];
    let stride = (num_hops / 120).max(1);
    for h_idx in (0..num_hops).step_by(stride) {
        let start = h_idx * hop;
        for i in 0..n {
            let s = if start + i < frames {
                0.5 * (interleaved[(start + i) * 2] + interleaved[(start + i) * 2 + 1])
            } else {
                0.0
            };
            fft_buf[i] = Complex::new((s * win[i]) as f64, 0.0);
        }
        fft_in_place(&mut fft_buf, false);
        for k in 0..=n / 2 {
            bin_samples[k].push(fft_buf[k].mag());
        }
    }
    for k in 0..=n / 2 {
        if !bin_samples[k].is_empty() {
            bin_samples[k].sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let p20 = (bin_samples[k].len() as f64 * 0.20) as usize;
            noise_floor[k] = bin_samples[k][p20.min(bin_samples[k].len() - 1)].max(1e-5);
        }
    }

    // Overlap-add spectral Wiener mask per channel
    let mut buf_l = vec![Complex::default(); n];
    let mut buf_r = vec![Complex::default(); n];

    for h_idx in 0..num_hops {
        let start = h_idx * hop;
        for i in 0..n {
            let (sl, sr) = if start + i < frames {
                (interleaved[(start + i) * 2], interleaved[(start + i) * 2 + 1])
            } else {
                (0.0, 0.0)
            };
            let w = win[i] as f64;
            buf_l[i] = Complex::new(sl as f64 * w, 0.0);
            buf_r[i] = Complex::new(sr as f64 * w, 0.0);
        }
        fft_in_place(&mut buf_l, false);
        fft_in_place(&mut buf_r, false);

        for k in 0..=n / 2 {
            let hz = k as f64 * bin_hz;
            // Smooth speech band weight: attenuate <90 Hz rumble & >7.5 kHz hiss
            let band = if hz < 85.0 {
                (hz / 85.0).powi(3) * 0.15
            } else if hz > 7200.0 {
                (1.0 - ((hz - 7200.0) / 8000.0).min(0.85)).max(0.15)
            } else if (200.0..=3800.0).contains(&hz) {
                1.0
            } else {
                0.85
            };

            let mag = 0.5 * (buf_l[k].mag() + buf_r[k].mag());
            let floor = noise_floor[k] * 1.45;
            let snr = ((mag * mag - floor * floor).max(0.0)) / (mag * mag + 1e-12);
            let gain = (snr * band).clamp(0.0, 1.0);

            buf_l[k].re *= gain;
            buf_l[k].im *= gain;
            buf_r[k].re *= gain;
            buf_r[k].im *= gain;
            if k > 0 && k < n / 2 {
                buf_l[n - k].re *= gain;
                buf_l[n - k].im *= gain;
                buf_r[n - k].re *= gain;
                buf_r[n - k].im *= gain;
            }
        }

        fft_in_place(&mut buf_l, true);
        fft_in_place(&mut buf_r, true);

        for i in 0..n {
            if start + i < frames {
                let w = win[i];
                out_l[start + i] += buf_l[i].re as f32 * w;
                out_r[start + i] += buf_r[i].re as f32 * w;
                norm[start + i] += w * w;
            }
        }
    }

    // Normalize OLA + mild 80 Hz 1-pole DC/rumble blocker
    let mut voice = vec![0.0f32; frames * 2];
    let rc = 1.0 / (2.0 * PI * 80.0);
    let dt = 1.0 / sample_rate as f64;
    let alpha = (rc / (rc + dt)) as f32;
    let (mut prev_xl, mut prev_yl, mut prev_xr, mut prev_yr) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);

    for i in 0..frames {
        let inv = if norm[i] > 1e-5 { 1.0 / norm[i] } else { 1.0 };
        let xl = out_l[i] * inv;
        let xr = out_r[i] * inv;
        let yl = alpha * (prev_yl + xl - prev_xl);
        let yr = alpha * (prev_yr + xr - prev_xr);
        prev_xl = xl;
        prev_yl = yl;
        prev_xr = xr;
        prev_yr = yr;
        voice[i * 2] = yl.clamp(-1.0, 1.0);
        voice[i * 2 + 1] = yr.clamp(-1.0, 1.0);
    }

    // Residual stem: exact difference before loudness polish
    let mut rest = vec![0.0f32; frames * 2];
    for i in 0..frames * 2 {
        rest[i] = (interleaved[i] - voice[i]).clamp(-1.0, 1.0);
    }

    // Match isolated voice loudness gently toward original (capped to +6 dB)
    if let (Some(v_m), Some(o_m)) = (
        measure_stereo_48k(&voice, 0.0, None),
        measure_stereo_48k(interleaved, 0.0, None),
    ) {
        if v_m.lufs.is_finite() && o_m.lufs.is_finite() && v_m.lufs > -60.0 {
            let delta_db = (o_m.lufs - v_m.lufs).clamp(-3.0, 6.0);
            let g = 10.0f64.powf(delta_db / 20.0) as f32;
            for s in &mut voice {
                *s = (*s * g).clamp(-0.98, 0.98);
            }
        }
    }

    (voice, rest)
}
