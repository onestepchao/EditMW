//! Port of waveform peaks + `Engine/Loudness.swift`'s `AudioLevels` (envelope dB, peak dB,
//! voice activity spans, and ducking gain).

use std::collections::HashMap;

use editroom_core::{db_to_linear, Clip, ClipKind, Project};
use serde::Serialize;
use uuid::Uuid;

use crate::decoder::DecodedAudio;

pub const DEFAULT_PEAKS_PER_SECOND: f64 = 100.0;

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Waveform {
    pub peaks_per_second: f64,
    pub peaks: Vec<f32>,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
}

impl Waveform {
    pub fn from_audio(audio: &DecodedAudio, peaks_per_second: f64) -> Self {
        let pps = peaks_per_second.max(1.0);
        let frames = audio.frames();
        if frames == 0 || audio.sample_rate == 0 {
            return Self {
                peaks_per_second: pps,
                ..Default::default()
            };
        }
        let step = ((audio.sample_rate as f64) / pps).max(1.0);
        let buckets = ((frames as f64) / step).ceil() as usize;
        let mut peaks = Vec::with_capacity(buckets);
        let mut left = Vec::with_capacity(buckets);
        let mut right = Vec::with_capacity(buckets);

        for b in 0..buckets {
            let start = (b as f64 * step) as usize;
            let end = (((b + 1) as f64 * step).ceil() as usize).min(frames);
            let (mut pl, mut pr) = (0.0f32, 0.0f32);
            for f in start..end {
                pl = pl.max(audio.samples[f * 2].abs());
                pr = pr.max(audio.samples[f * 2 + 1].abs());
            }
            left.push(pl);
            right.push(pr);
            peaks.push(pl.max(pr));
        }

        Self {
            peaks_per_second: pps,
            peaks,
            left,
            right,
        }
    }

    pub fn reversed(&self) -> Self {
        let mut peaks = self.peaks.clone();
        let mut left = self.left.clone();
        let mut right = self.right.clone();
        peaks.reverse();
        left.reverse();
        right.reverse();
        Self {
            peaks_per_second: self.peaks_per_second,
            peaks,
            left,
            right,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.peaks.is_empty()
    }
}

/// Typical level in dB over a clip's source range, ignoring near-silence (`AudioLevels.envelopeDB`).
pub fn envelope_db(clip: &Clip, wf: &Waveform) -> Option<f64> {
    if wf.peaks.is_empty() {
        return None;
    }
    let lo = (clip.source_start * wf.peaks_per_second).max(0.0) as usize;
    let hi = (((clip.source_start + clip.source_length()) * wf.peaks_per_second) as usize)
        .min(wf.peaks.len());
    if hi <= lo {
        return None;
    }
    let (mut sum, mut n) = (0.0, 0usize);
    for &p in &wf.peaks[lo..hi] {
        if p > 0.003 {
            let v = p as f64;
            sum += v * v;
            n += 1;
        }
    }
    if n == 0 {
        None
    } else {
        Some(10.0 * (sum / n as f64).log10())
    }
}

/// Loudest peak in dB over a clip's source range (`AudioLevels.peakDB`).
pub fn peak_db(clip: &Clip, wf: &Waveform) -> Option<f64> {
    if wf.peaks.is_empty() {
        return None;
    }
    let lo = (clip.source_start * wf.peaks_per_second).max(0.0) as usize;
    let hi = (((clip.source_start + clip.source_length()) * wf.peaks_per_second) as usize)
        .min(wf.peaks.len());
    if hi <= lo {
        return None;
    }
    let peak = wf.peaks[lo..hi].iter().copied().fold(0.0f32, f32::max);
    if peak > 0.0 {
        Some(20.0 * (peak as f64).log10())
    } else {
        None
    }
}

/// Stretches of time where `track_id` has sound, for ducking another track under it.
pub fn track_activity(
    track_id: Uuid,
    project: &Project,
    waveforms: &HashMap<Uuid, Waveform>,
    reversed_waveforms: &HashMap<Uuid, Waveform>,
) -> Vec<(f64, f64)> {
    let mut spans = Vec::new();
    let step = 0.05;
    for c in &project.clips {
        if c.track_id != track_id || c.kind != ClipKind::Audio {
            continue;
        }
        let Some(aid) = c.asset_id else { continue };
        let wf = if c.plays_backwards() {
            reversed_waveforms.get(&aid)
        } else {
            waveforms.get(&aid)
        };
        let Some(wf) = wf else { continue };
        if wf.peaks.is_empty() {
            continue;
        }
        let mut open: Option<f64> = None;
        let mut t = c.start;
        while t < c.end() {
            let src = c.source_time(t);
            let lo = (src * wf.peaks_per_second).max(0.0) as usize;
            let hi = ((c.source_time(t + step) * wf.peaks_per_second) as usize)
                .min(wf.peaks.len().saturating_sub(1));
            let mut peak = 0.0f32;
            if hi >= lo && lo < wf.peaks.len() {
                for &p in &wf.peaks[lo..=hi] {
                    peak = peak.max(p);
                }
            }
            let active = (peak as f64) * db_to_linear(c.gain_db) * c.fade_gain(t) > 0.03;
            if active && open.is_none() {
                open = Some(t);
            }
            if !active {
                if let Some(s) = open.take() {
                    spans.push((s, t));
                }
            }
            t += step;
        }
        if let Some(s) = open {
            spans.push((s, c.end()));
        }
    }

    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for s in spans {
        if let Some(last) = merged.last_mut() {
            if s.0 - last.1 < 0.35 {
                last.1 = last.1.max(s.1);
                continue;
            }
        }
        merged.push(s);
    }
    merged
}

/// Ducking gain at timeline time `t` (`attack = 0.15s`, `release = 0.50s`).
pub fn duck_gain(t: f64, spans: &[(f64, f64)], low: f64) -> f64 {
    let (attack, release) = (0.15, 0.5);
    let mut g = 1.0_f64;
    for &(start, end) in spans {
        if t < start - attack || t > end + release {
            continue;
        }
        let f = if t < start {
            (start - t) / attack
        } else if t > end {
            (t - end) / release
        } else {
            0.0
        };
        g = g.min(low + (1.0 - low) * f);
    }
    g
}
