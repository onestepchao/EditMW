//! Multi-track real-time timeline audio mixer (port of `Engine/AudioStream.swift` + ducking).
//! Mixes all audible audio tracks with track mute/solo/gain, ducking under voice track,
//! clip gain, fade-in/out curves, video-transition equal-power crossfades, speed/ramps, and reversal.

use std::collections::HashMap;
use std::sync::Arc;

use editroom_core::{db_to_linear, AudioCrossfade, Clip, ClipKind, EqualizerSpan, Project};
use editroom_media::{duck_gain, track_activity, DecodedAudio, MediaStore};
use uuid::Uuid;

use crate::equalizer::EqualizerFilter;

#[derive(Clone)]
struct MixClip {
    clip: Clip,
    track_id: Uuid,
    crossfade: AudioCrossfade,
    audio: DecodedAudio,
}

#[derive(Clone)]
struct MixTrack {
    audible: bool,
    gain: f32,
    duck_spans: Vec<(f64, f64)>,
    duck_low: f64,
    eq_spans: Vec<EqualizerSpan>,
}

/// Immutable compiled audio mix snapshot rebuilt whenever the project's audio changes.
#[derive(Clone)]
pub struct TimelineMix {
    pub sample_rate: u32,
    pub duration_sec: f64,
    track_order: Vec<Uuid>,
    tracks: HashMap<Uuid, MixTrack>,
    clips: Vec<MixClip>,
}

impl TimelineMix {
    pub fn empty(sample_rate: u32) -> Self {
        Self {
            sample_rate: sample_rate.max(1),
            duration_sec: 0.0,
            track_order: Vec::new(),
            tracks: HashMap::new(),
            clips: Vec::new(),
        }
    }

    pub fn build(project: &Project, media: &MediaStore, sample_rate: u32) -> Self {
        let sr = sample_rate.max(1);
        let (fwd_wf, rev_wf) = media.waveform_maps();
        let mut activity_cache: HashMap<Uuid, Vec<(f64, f64)>> = HashMap::new();
        let mut eq_by_track = project.equalizer_spans();

        let mut track_order = Vec::with_capacity(project.audio_tracks.len());
        let mut tracks = HashMap::with_capacity(project.audio_tracks.len());
        for t in &project.audio_tracks {
            track_order.push(t.id);
            let audible = project.is_audible(t);
            let duck_spans = if let Some(under_id) = t.duck_under {
                activity_cache
                    .entry(under_id)
                    .or_insert_with(|| track_activity(under_id, project, &fwd_wf, &rev_wf))
                    .clone()
            } else {
                Vec::new()
            };
            tracks.insert(
                t.id,
                MixTrack {
                    audible,
                    gain: db_to_linear(t.gain_db) as f32,
                    duck_spans,
                    duck_low: db_to_linear(t.duck_db),
                    eq_spans: eq_by_track.remove(&t.id).unwrap_or_default(),
                },
            );
        }

        let mut clips = Vec::new();
        for c in &project.clips {
            if c.kind != ClipKind::Audio || !c.plays_source() {
                continue;
            }
            let Some(aid) = c.asset_id else { continue };
            let Some(audio) = media.audio_buffer(aid, c.plays_backwards()) else {
                continue;
            };
            let crossfade = project.audio_crossfade(c);
            clips.push(MixClip {
                track_id: c.track_id,
                crossfade,
                audio,
                clip: c.clone(),
            });
        }

        Self {
            sample_rate: sr,
            duration_sec: project.duration(),
            track_order,
            tracks,
            clips,
        }
    }

    /// Updates track linear gains in place (for instant slider drags without full rebuild).
    pub fn set_track_gains(&mut self, gains: &HashMap<Uuid, f32>) {
        for (id, &g) in gains {
            if let Some(t) = self.tracks.get_mut(id) {
                t.gain = g;
            }
        }
    }

    /// Updates per-track equalizer spans in place (for click-free live EQ drags).
    pub fn set_equalizers(&mut self, spans: &HashMap<Uuid, Vec<EqualizerSpan>>) {
        for (id, track) in &mut self.tracks {
            track.eq_spans = spans.get(id).cloned().unwrap_or_default();
        }
    }

    pub fn uses_equalizer(&self) -> bool {
        self.tracks.values().any(|t| !t.eq_spans.is_empty())
    }

    pub fn has_audio(&self) -> bool {
        !self.clips.is_empty()
    }

    /// Samples one specific audio track at timeline time `t` (pre-EQ).
    #[inline]
    pub fn sample_track_at(&self, track_id: Uuid, t: f64) -> (f32, f32) {
        let Some(track) = self.tracks.get(&track_id) else {
            return (0.0, 0.0);
        };
        if !track.audible || track.gain <= 0.0 {
            return (0.0, 0.0);
        }
        let (mut out_l, mut out_r) = (0.0f32, 0.0f32);
        for mc in &self.clips {
            if mc.track_id != track_id {
                continue;
            }
            let active_start = mc.clip.start - mc.crossfade.lead_in;
            let active_end = mc.clip.end() + mc.crossfade.tail_out;
            if t < active_start || t >= active_end {
                continue;
            }
            let src_sec = mc.clip.source_time(t);
            if src_sec < 0.0 {
                continue;
            }
            let src_pos = src_sec * mc.audio.sample_rate as f64;
            let f0 = src_pos.floor() as usize;
            let total = mc.audio.frames();
            if f0 >= total {
                continue;
            }
            let frac = (src_pos - f0 as f64) as f32;
            let f1 = (f0 + 1).min(total - 1);
            let s = &mc.audio.samples;
            let l = s[f0 * 2] + (s[f1 * 2] - s[f0 * 2]) * frac;
            let r = s[f0 * 2 + 1] + (s[f1 * 2 + 1] - s[f0 * 2 + 1]) * frac;

            let mut gain = (db_to_linear(mc.clip.gain_db)
                * mc.clip.fade_gain(t)
                * mc.crossfade.gain(t)) as f32
                * track.gain;
            if !track.duck_spans.is_empty() {
                gain *= duck_gain(t, &track.duck_spans, track.duck_low) as f32;
            }
            out_l += l * gain;
            out_r += r * gain;
        }
        (out_l, out_r)
    }

    /// Mixes one stereo frame at timeline time `t` seconds.
    #[inline]
    pub fn sample_at(&self, t: f64) -> (f32, f32) {
        let (mut out_l, mut out_r) = (0.0f32, 0.0f32);

        for mc in &self.clips {
            let Some(track) = self.tracks.get(&mc.track_id) else {
                continue;
            };
            if !track.audible || track.gain <= 0.0 {
                continue;
            }
            let active_start = mc.clip.start - mc.crossfade.lead_in;
            let active_end = mc.clip.end() + mc.crossfade.tail_out;
            if t < active_start || t >= active_end {
                continue;
            }

            let src_sec = mc.clip.source_time(t);
            if src_sec < 0.0 {
                continue;
            }
            let src_pos = src_sec * mc.audio.sample_rate as f64;
            let f0 = src_pos.floor() as usize;
            let total = mc.audio.frames();
            if f0 >= total {
                continue;
            }
            let frac = (src_pos - f0 as f64) as f32;
            let f1 = (f0 + 1).min(total - 1);
            let s = &mc.audio.samples;
            let l = s[f0 * 2] + (s[f1 * 2] - s[f0 * 2]) * frac;
            let r = s[f0 * 2 + 1] + (s[f1 * 2 + 1] - s[f0 * 2 + 1]) * frac;

            let mut gain = (db_to_linear(mc.clip.gain_db)
                * mc.clip.fade_gain(t)
                * mc.crossfade.gain(t)) as f32
                * track.gain;
            if !track.duck_spans.is_empty() {
                gain *= duck_gain(t, &track.duck_spans, track.duck_low) as f32;
            }
            out_l += l * gain;
            out_r += r * gain;
        }

        (out_l, out_r)
    }

    /// Renders interleaved stereo `f32` frames covering `[start_sec, start_sec + frame_count / rate)`
    /// at arbitrary output sample `rate`, running per-track 4-stage biquad equalizers (`EqualizerSpan`s).
    pub fn render_block_at_rate(
        &self,
        start_sec: f64,
        frame_count: usize,
        rate: u32,
        out_stereo: &mut [f32],
        filters: &mut HashMap<Uuid, EqualizerFilter>,
    ) {
        let sr = rate.max(1) as f64;
        let inv_sr = 1.0 / sr;
        let n = frame_count.min(out_stereo.len() / 2);
        out_stereo[..n * 2].fill(0.0);
        if n == 0 || !self.has_audio() {
            return;
        }
        if !self.uses_equalizer() && filters.values().all(|f| f.passes()) {
            for i in 0..n {
                let (l, r) = self.sample_at(start_sec + i as f64 * inv_sr);
                out_stereo[i * 2] = l;
                out_stereo[i * 2 + 1] = r;
            }
            return;
        }

        let mut track_buf = vec![0.0f32; n * 2];
        for &tid in &self.track_order {
            let Some(track) = self.tracks.get(&tid) else {
                continue;
            };
            if !track.audible || track.gain <= 0.0 {
                continue;
            }
            for i in 0..n {
                let (l, r) = self.sample_track_at(tid, start_sec + i as f64 * inv_sr);
                track_buf[i * 2] = l;
                track_buf[i * 2 + 1] = r;
            }
            let filter = filters.entry(tid).or_default();
            if !track.eq_spans.is_empty() || !filter.passes() {
                filter.process_spans(&mut track_buf, sr, start_sec, &track.eq_spans);
            }
            for s in 0..n * 2 {
                out_stereo[s] += track_buf[s];
            }
        }
    }

    /// Renders interleaved stereo `f32` frames covering `[start_sec, start_sec + frame_count / sr)`.
    pub fn render_block(&self, start_sec: f64, frame_count: usize, out_stereo: &mut [f32]) {
        let mut filters = HashMap::new();
        self.render_block_at_rate(start_sec, frame_count, self.sample_rate, out_stereo, &mut filters);
    }

    /// Pre-renders the entire timeline mix into compact `i16` stereo for instant `AudioScrubber` playback.
    pub fn render_for_scrubber(&self, scrub_rate: u32, max_seconds: f64) -> Arc<Vec<i16>> {
        if !self.has_audio() || self.duration_sec <= 0.0 || self.duration_sec > max_seconds {
            return Arc::new(Vec::new());
        }
        let frames = (self.duration_sec * scrub_rate as f64).ceil() as usize;
        let mut filters = HashMap::new();
        let mut f32_buf = vec![0.0f32; 4096 * 2];
        let mut out = Vec::with_capacity(frames * 2);
        let mut done = 0usize;
        while done < frames {
            let chunk = (frames - done).min(4096);
            let start_sec = done as f64 / scrub_rate.max(1) as f64;
            self.render_block_at_rate(start_sec, chunk, scrub_rate, &mut f32_buf[..chunk * 2], &mut filters);
            for &s in &f32_buf[..chunk * 2] {
                out.push((s.clamp(-1.0, 1.0) * 32767.0).round() as i16);
            }
            done += chunk;
        }
        Arc::new(out)
    }
}
