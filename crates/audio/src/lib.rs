//! Multi-track audio playback clock, live timeline mixing, instant audio scrubbing, and dBFS meters
//! (ports of `Engine/AudioStream.swift`, `Engine/AudioScrubber.swift`, `Engine/Meters.swift`).

pub mod equalizer;
pub mod limiter;
pub mod loudness;
pub mod meters;
pub mod mixer;
pub mod scrubber;

pub use equalizer::{BiquadCoeffs, EqualizerFilter};
pub use limiter::{PeakLimiter, TruePeakDetector, TRUE_PEAK_HALF};
pub use loudness::{
    apply_master_loudness, measure_file_loudness, measure_stereo_48k, render_project_audio_48k,
    solve_loudness_target, LoudnessResult,
};
pub use meters::{MeterReading, MeterSnapshot, MeterState, METER_FLOOR};
pub use mixer::TimelineMix;
pub use scrubber::{ScrubberState, SCRUB_SAMPLE_RATE, SCRUB_SNIPPET_SEC};

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use editroom_core::{EqualizerSpan, Project};
use editroom_media::{DecodedAudio, MediaStore};
use parking_lot::Mutex;
use uuid::Uuid;

struct ClockShared {
    playing: AtomicBool,
    looping: AtomicBool,
    sample_rate: u32,
    cursor_frames: AtomicU64,
    total_frames: AtomicU64,
    loop_start_frames: AtomicU64,
    loop_end_frames: AtomicU64,
    anchor: Mutex<(Instant, f64)>,
    clip: Mutex<Option<DecodedAudio>>,
    mix: Mutex<Option<TimelineMix>>,
    eq_filters: Mutex<HashMap<Uuid, EqualizerFilter>>,
    scrubber: Mutex<ScrubberState>,
    has_hw_stream: AtomicBool,
}

impl ClockShared {
    /// Returns `(start_frame, end_frame)` for playback/looping clamped to `[0, total]`.
    fn effective_bounds(&self, total: u64) -> (u64, u64) {
        let total = total.max(1);
        let raw_start = self.loop_start_frames.load(Ordering::Relaxed);
        let raw_end = self.loop_end_frames.load(Ordering::Relaxed);
        let end = if raw_end > 0 { raw_end.min(total) } else { total };
        let start = raw_start.min(end);
        if end > start {
            (start, end)
        } else {
            (0, total)
        }
    }
}

/// Master audio output & sample-accurate playback clock supporting both single-clip mode and
/// full multi-track `Project` `TimelineMix` + instant `AudioScrubber` snippets.
pub struct AudioEngine {
    shared: Arc<ClockShared>,
    device_name: String,
    _keepalive_tx: std::sync::mpsc::Sender<()>,
}

impl AudioEngine {
    pub fn new(duration_sec: f64) -> Self {
        let default_rate = 48_000u32;
        let shared = Arc::new(ClockShared {
            playing: AtomicBool::new(false),
            looping: AtomicBool::new(false),
            sample_rate: default_rate,
            cursor_frames: AtomicU64::new(0),
            total_frames: AtomicU64::new((duration_sec.max(0.1) * default_rate as f64) as u64),
            loop_start_frames: AtomicU64::new(0),
            loop_end_frames: AtomicU64::new(0),
            anchor: Mutex::new((Instant::now(), 0.0)),
            clip: Mutex::new(None),
            mix: Mutex::new(None),
            eq_filters: Mutex::new(HashMap::new()),
            scrubber: Mutex::new(ScrubberState::default()),
            has_hw_stream: AtomicBool::new(false),
        });

        let (keep_tx, keep_rx) = std::sync::mpsc::channel::<()>();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<(String, u32)>();
        let shared_bg = Arc::clone(&shared);

        std::thread::Builder::new()
            .name("editroom-audio".into())
            .spawn(move || match start_cpal_stream(Arc::clone(&shared_bg)) {
                Ok((stream, name, rate)) => {
                    shared_bg.has_hw_stream.store(true, Ordering::SeqCst);
                    let _ = ready_tx.send((name, rate));
                    let _ = keep_rx.recv();
                    drop(stream);
                }
                Err(reason) => {
                    let _ = ready_tx.send((format!("wall-clock fallback ({reason})"), default_rate));
                    let _ = keep_rx.recv();
                }
            })
            .expect("spawn audio thread");

        let (device_name, _actual_rate) = ready_rx
            .recv()
            .unwrap_or_else(|_| ("wall-clock fallback".into(), default_rate));

        Self {
            shared,
            device_name,
            _keepalive_tx: keep_tx,
        }
    }

    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    pub fn sample_rate(&self) -> u32 {
        self.shared.sample_rate
    }

    pub fn has_hardware_output(&self) -> bool {
        self.shared.has_hw_stream.load(Ordering::Relaxed)
    }

    pub fn set_duration(&self, duration_sec: f64) {
        let frames = ((duration_sec.max(0.05) * self.shared.sample_rate as f64) as u64).max(1);
        self.shared.total_frames.store(frames, Ordering::SeqCst);
        let cur = self.shared.cursor_frames.load(Ordering::Relaxed);
        if cur > frames {
            self.shared.cursor_frames.store(frames, Ordering::SeqCst);
            let sec = frames as f64 / self.shared.sample_rate as f64;
            *self.shared.anchor.lock() = (Instant::now(), sec);
        }
    }

    pub fn set_clip(&self, clip: DecodedAudio, timeline_duration_sec: Option<f64>) {
        let dur = timeline_duration_sec.unwrap_or_else(|| clip.duration_sec());
        self.set_duration(dur);
        *self.shared.clip.lock() = Some(clip);
    }

    /// Rebuilds the live multi-track audio mix and pre-renders the `AudioScrubber` buffer from `project`.
    pub fn load_project_mix(&self, project: &Project, media: &MediaStore) {
        let mix = TimelineMix::build(project, media, self.shared.sample_rate);
        if mix.duration_sec > 0.0 {
            self.set_duration(mix.duration_sec);
        }
        self.shared.scrubber.lock().load_mix(&mix);
        *self.shared.mix.lock() = Some(mix);
    }

    /// Instant track gain update while playing (no glitch or rebuild).
    pub fn set_track_gains(&self, gains: &HashMap<Uuid, f32>) {
        if let Some(mix) = self.shared.mix.lock().as_mut() {
            mix.set_track_gains(gains);
        }
    }

    /// Instant per-clip equalizer span update while playing (smooth ~3 ms glide, zero clicks).
    pub fn set_equalizers(&self, spans: &HashMap<Uuid, Vec<EqualizerSpan>>) {
        if let Some(mix) = self.shared.mix.lock().as_mut() {
            mix.set_equalizers(spans);
        }
    }

    pub fn set_looping(&self, looping: bool) {
        let pos = self.position_sec();
        self.shared.looping.store(looping, Ordering::SeqCst);
        let frame = (pos * self.shared.sample_rate as f64) as u64;
        self.shared.cursor_frames.store(frame, Ordering::SeqCst);
        *self.shared.anchor.lock() = (Instant::now(), pos);
    }

    pub fn is_looping(&self) -> bool {
        self.shared.looping.load(Ordering::Relaxed)
    }

    /// Sets optional In/Out playback bounds (`None` uses the full timeline `[0, duration]`).
    /// If currently looping past the new end bound, wraps immediately into `[start, end)`.
    pub fn set_loop_range(&self, start_sec: Option<f64>, end_sec: Option<f64>) {
        let sr = self.shared.sample_rate as f64;
        let sf = start_sec.map(|s| (s.max(0.0) * sr) as u64).unwrap_or(0);
        let ef = end_sec.map(|e| (e.max(0.0) * sr) as u64).unwrap_or(0);
        self.shared.loop_start_frames.store(sf, Ordering::SeqCst);
        self.shared.loop_end_frames.store(ef, Ordering::SeqCst);

        if self.is_playing() && self.is_looping() {
            let total = self.shared.total_frames.load(Ordering::Relaxed).max(1);
            let (ls, le) = self.shared.effective_bounds(total);
            let cur = self.shared.cursor_frames.load(Ordering::Relaxed);
            if le > ls && cur >= le {
                let wrapped = ls + (cur - ls) % (le - ls);
                self.shared.cursor_frames.store(wrapped, Ordering::SeqCst);
                *self.shared.anchor.lock() = (Instant::now(), wrapped as f64 / sr);
            }
        }
    }

    /// Triggers an 80 ms scrub sound snippet at `time_sec` (only audible while paused).
    pub fn scrub_sound_at(&self, time_sec: f64) {
        if !self.is_playing() {
            self.shared.scrubber.lock().trigger_at(time_sec);
        }
    }

    pub fn scrubber_peak_at(&self, time_sec: f64, seconds: f64) -> f32 {
        self.shared.scrubber.lock().peak_at(time_sec, seconds)
    }

    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(Ordering::Relaxed)
    }

    pub fn play(&self) {
        self.shared.scrubber.lock().silence();
        for f in self.shared.eq_filters.lock().values_mut() {
            f.reset();
        }
        let pos = self.position_sec();
        *self.shared.anchor.lock() = (Instant::now(), pos);
        self.shared.playing.store(true, Ordering::SeqCst);
    }

    pub fn pause(&self) {
        let pos = self.position_sec();
        self.shared.playing.store(false, Ordering::SeqCst);
        let frame = (pos * self.shared.sample_rate as f64) as u64;
        self.shared.cursor_frames.store(frame, Ordering::SeqCst);
        *self.shared.anchor.lock() = (Instant::now(), pos);
    }

    pub fn seek(&self, time_sec: f64) {
        let dur = self.duration_sec();
        let clamped = time_sec.clamp(0.0, dur.max(0.0));
        let frame = (clamped * self.shared.sample_rate as f64) as u64;
        self.shared.cursor_frames.store(frame, Ordering::SeqCst);
        *self.shared.anchor.lock() = (Instant::now(), clamped);
        for f in self.shared.eq_filters.lock().values_mut() {
            f.reset();
        }
    }

    pub fn duration_sec(&self) -> f64 {
        self.shared.total_frames.load(Ordering::Relaxed) as f64 / self.shared.sample_rate as f64
    }

    pub fn position_sec(&self) -> f64 {
        let sr = self.shared.sample_rate as f64;
        let total = self.shared.total_frames.load(Ordering::Relaxed).max(1);
        let dur = (total as f64 / sr).max(0.001);
        if !self.shared.playing.load(Ordering::Relaxed) {
            return (self.shared.cursor_frames.load(Ordering::Relaxed) as f64 / sr).min(dur);
        }

        let (ls_f, le_f) = self.shared.effective_bounds(total);
        let ls = ls_f as f64 / sr;
        let le = (le_f as f64 / sr).max(ls + 0.001);

        let (anchor_inst, anchor_sec) = *self.shared.anchor.lock();
        let elapsed = anchor_inst.elapsed().as_secs_f64();
        let mut t = anchor_sec + elapsed;
        if self.shared.looping.load(Ordering::Relaxed) {
            // Smooth wrap without end-of-loop playhead flicker on silent timelines (upstream d340ae4, b8a8599)
            if t >= le {
                t = ls + (t - ls).rem_euclid(le - ls);
            }
        } else if t >= le {
            t = le;
        }
        t
    }
}

fn start_cpal_stream(shared: Arc<ClockShared>) -> Result<(cpal::Stream, String, u32), String> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| "no default audio output device".to_string())?;
    let name = device.name().unwrap_or_else(|_| "Default Output".into());
    let supported = device
        .default_output_config()
        .map_err(|e| format!("default_output_config: {e}"))?;

    let channels = supported.channels() as usize;
    let dev_rate = supported.sample_rate().0;
    let sample_format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();

    let err_fn = |err| eprintln!("cpal stream error: {err}");

    let stream = match sample_format {
        cpal::SampleFormat::F32 => device
            .build_output_stream(
                &config,
                move |out: &mut [f32], _| render_audio_f32(&shared, out, channels, dev_rate),
                err_fn,
                None,
            )
            .map_err(|e| e.to_string())?,
        cpal::SampleFormat::I16 => device
            .build_output_stream(
                &config,
                move |out: &mut [i16], _| {
                    let frames = out.len() / channels.max(1);
                    let mut tmp = vec![0.0f32; frames * 2];
                    render_audio_f32(&shared, &mut tmp, 2, dev_rate);
                    for f in 0..frames {
                        let l = (tmp[f * 2].clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                        let r = (tmp[f * 2 + 1].clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                        for ch in 0..channels {
                            out[f * channels + ch] = if ch % 2 == 0 { l } else { r };
                        }
                    }
                },
                err_fn,
                None,
            )
            .map_err(|e| e.to_string())?,
        other => return Err(format!("unsupported sample format {other:?}")),
    };

    stream.play().map_err(|e| e.to_string())?;
    Ok((stream, name, dev_rate))
}

fn render_audio_f32(shared: &ClockShared, out: &mut [f32], channels: usize, dev_rate: u32) {
    if channels == 0 {
        return;
    }
    let out_frames = out.len() / channels;
    if !shared.playing.load(Ordering::Relaxed) {
        if let Some(mut scrub) = shared.scrubber.try_lock() {
            scrub.render_into(out, channels, dev_rate);
        } else {
            out.fill(0.0);
        }
        return;
    }

    let total = shared.total_frames.load(Ordering::Relaxed).max(1);
    let looping = shared.looping.load(Ordering::Relaxed);
    let (loop_start, loop_end) = shared.effective_bounds(total);
    let loop_span = (loop_end - loop_start).max(1);
    let step_ratio = shared.sample_rate as f64 / dev_rate.max(1) as f64;
    let cur = shared.cursor_frames.load(Ordering::Relaxed);
    let inv_sr = 1.0 / shared.sample_rate as f64;

    if let Some(mix_guard) = shared.mix.try_lock() {
        if let Some(mix) = mix_guard.as_ref() {
            let mut eq_guard = shared.eq_filters.try_lock();
            if mix.uses_equalizer() && eq_guard.is_some() {
                let filters = eq_guard.as_mut().unwrap();
                let mut stereo = vec![0.0f32; out_frames * 2];
                let mut done = 0usize;
                while done < out_frames {
                    let raw_at = cur + ((done as f64) * step_ratio).round() as u64;
                    let cur_at = if raw_at >= loop_end {
                        if looping {
                            loop_start + (raw_at - loop_start) % loop_span
                        } else {
                            break;
                        }
                    } else {
                        raw_at
                    };
                    let frames_left_before_wrap =
                        (((loop_end - cur_at) as f64 / step_ratio).ceil() as usize).max(1);
                    let chunk = (out_frames - done).min(frames_left_before_wrap);
                    if cur_at == loop_start && done > 0 {
                        for f in filters.values_mut() {
                            f.reset();
                        }
                    }
                    mix.render_block_at_rate(
                        cur_at as f64 * inv_sr,
                        chunk,
                        dev_rate,
                        &mut stereo[done * 2..(done + chunk) * 2],
                        filters,
                    );
                    done += chunk;
                }
                for i in 0..out_frames {
                    let lc = stereo[i * 2].clamp(-1.0, 1.0);
                    let rc = stereo[i * 2 + 1].clamp(-1.0, 1.0);
                    for ch in 0..channels {
                        out[i * channels + ch] = if ch == 0 { lc } else if ch == 1 { rc } else { 0.0 };
                    }
                }
            } else {
                for i in 0..out_frames {
                    let raw_frame = cur + (i as f64 * step_ratio) as u64;
                    let (lc, rc) = if raw_frame >= loop_end && !looping {
                        (0.0, 0.0)
                    } else {
                        let frame = if raw_frame >= loop_end {
                            loop_start + (raw_frame - loop_start) % loop_span
                        } else {
                            raw_frame
                        };
                        let (l, r) = mix.sample_at(frame as f64 * inv_sr);
                        (l.clamp(-1.0, 1.0), r.clamp(-1.0, 1.0))
                    };
                    for ch in 0..channels {
                        out[i * channels + ch] = if ch == 0 { lc } else if ch == 1 { rc } else { 0.0 };
                    }
                }
            }
            advance_cursor(shared, cur, out_frames, step_ratio, total);
            return;
        }
    }

    // Legacy single-clip fallback (P1 testbed)
    let clip_guard = shared.clip.try_lock();
    let samples = clip_guard.as_ref().and_then(|g| g.as_ref().map(|c| &c.samples));
    for i in 0..out_frames {
        let raw_frame = cur + (i as f64 * step_ratio) as u64;
        let (l, r) = if raw_frame >= loop_end && !looping {
            (0.0, 0.0)
        } else {
            let src_frame = if raw_frame >= loop_end {
                loop_start + (raw_frame - loop_start) % loop_span
            } else {
                raw_frame
            };
            if let Some(buf) = samples {
                let idx = (src_frame as usize) * 2;
                if idx + 1 < buf.len() {
                    (buf[idx] * 0.25, buf[idx + 1] * 0.25)
                } else {
                    (0.0, 0.0)
                }
            } else {
                (0.0, 0.0)
            }
        };
        for ch in 0..channels {
            out[i * channels + ch] = if ch == 0 { l } else if ch == 1 { r } else { 0.0 };
        }
    }
    advance_cursor(shared, cur, out_frames, step_ratio, total);
}

fn advance_cursor(shared: &ClockShared, mut cur: u64, out_frames: usize, step_ratio: f64, total: u64) {
    let (loop_start, loop_end) = shared.effective_bounds(total);
    let loop_span = (loop_end - loop_start).max(1);
    let advance = ((out_frames as f64) * step_ratio).round() as u64;
    cur += advance;
    if shared.looping.load(Ordering::Relaxed) {
        if cur >= loop_end {
            cur = loop_start + (cur - loop_start) % loop_span;
        }
    } else if cur >= loop_end {
        cur = loop_end;
        shared.playing.store(false, Ordering::SeqCst);
    }
    shared.cursor_frames.store(cur, Ordering::Release);
    let sec = cur as f64 / shared.sample_rate as f64;
    if let Some(mut anc) = shared.anchor.try_lock() {
        *anc = (Instant::now(), sec);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use editroom_core::{Clip, ClipKind, Project};
    use std::path::PathBuf;
    use std::time::Duration;

    fn media_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/media")
    }

    #[test]
    fn audio_clock_advances_and_seeks() {
        let engine = AudioEngine::new(4.0);
        engine.seek(1.25);
        assert!((engine.position_sec() - 1.25).abs() < 0.02);
        engine.play();
        std::thread::sleep(Duration::from_millis(120));
        let pos = engine.position_sec();
        engine.pause();
        assert!(pos > 1.32 && pos < 1.50, "expected clock ~1.37s, got {pos:.3}s");
    }

    #[test]
    fn silent_loop_and_toggle_loop_behave_cleanly() {
        // Silent timeline (no mix loaded) with short In/Out loop range
        let engine = AudioEngine::new(2.0);
        engine.set_loop_range(Some(0.5), Some(0.75));
        engine.set_looping(true);
        engine.seek(0.6);
        engine.play();
        // Wait > 1 full loop round (250ms) and confirm position stays inside [0.5, 0.75]
        std::thread::sleep(Duration::from_millis(320));
        let looped_pos = engine.position_sec();
        assert!(
            (0.5..=0.76).contains(&looped_pos),
            "expected silent loop position in [0.5, 0.75], got {looped_pos:.3}"
        );

        // Turn loop OFF while playing: should stop at out point instead of wrapping
        engine.set_looping(false);
        std::thread::sleep(Duration::from_millis(320));
        let stopped_pos = engine.position_sec();
        assert!(
            (stopped_pos - 0.75).abs() < 0.03,
            "expected playback to stop at 0.75s with loop off, got {stopped_pos:.3}"
        );
        engine.pause();

        // Shorten duration while playing (edit during playback) then pause & seek
        engine.set_loop_range(None, None);
        engine.seek(1.5);
        engine.play();
        engine.set_duration(1.0);
        engine.pause();
        assert!(engine.position_sec() <= 1.001);
        engine.seek(0.25);
        assert!((engine.position_sec() - 0.25).abs() < 0.02);
    }

    #[test]
    fn multitrack_mix_mute_solo_ducking_scrubber_and_meters() {
        let dir = media_dir();
        let wav = dir.join("tone_220hz_-6db.wav");
        let m4a = dir.join("pinknoise.m4a");
        if !wav.exists() || !m4a.exists() {
            return;
        }
        let store = MediaStore::new(48_000);
        let a_tone = store.import_file(&wav, None).expect("import tone");
        let a_noise = store.import_file(&m4a, None).expect("import noise");

        let mut p = Project::default();
        let t1 = p.audio_tracks[0].id; // A1: voice/tone at 2.0..5.0s
        let t2 = p.audio_tracks[1].id; // A2: music/noise at 0.0..6.0s, ducking -12 dB under A1!
        p.audio_tracks[1].duck_under = Some(t1);
        p.audio_tracks[1].duck_db = -12.0;
        p.assets.push(a_tone.clone());
        p.assets.push(a_noise.clone());

        p.clips.push(Clip::new(t1, ClipKind::Audio, Some(a_tone.id), 2.0, 3.0));
        p.clips.push(Clip::new(t2, ClipKind::Audio, Some(a_noise.id), 0.0, 6.0));

        // 1) Multi-track mix + ducking check
        let mix = TimelineMix::build(&p, &store, 48_000);
        assert!(mix.has_audio());
        let mut blk_unducked = vec![0.0f32; 4800 * 2];
        mix.render_block(0.5, 4800, &mut blk_unducked);
        let rms = |s: &[f32]| (s.iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>() / s.len() as f64).sqrt();
        let noise_rms_unducked = rms(&blk_unducked);
        assert!(noise_rms_unducked > 0.02, "expected audible noise at t=0.5s");

        // Mute A1 so only ducked A2 is measured at t=3.0s (duck_under still senses A1's clip waveform!)
        p.audio_tracks[0].muted = true;
        let mix_duck_check = TimelineMix::build(&p, &store, 48_000);
        let mut blk_ducked = vec![0.0f32; 4800 * 2];
        mix_duck_check.render_block(3.0, 4800, &mut blk_ducked);
        let noise_rms_ducked = rms(&blk_ducked);
        assert!(
            noise_rms_ducked < noise_rms_unducked * 0.45,
            "expected -12 dB ducking at t=3.0s: unducked={noise_rms_unducked:.4}, ducked={noise_rms_ducked:.4}"
        );

        // 2) Solo A1 (unmuted) silences A2 at t=0.5s
        p.audio_tracks[0].muted = false;
        p.audio_tracks[0].solo = true;
        let mix_solo = TimelineMix::build(&p, &store, 48_000);
        let mut blk_solo_gap = vec![0.0f32; 2400 * 2];
        mix_solo.render_block(0.5, 2400, &mut blk_solo_gap);
        assert!(rms(&blk_solo_gap) < 1e-6, "A2 must be silenced while A1 is soloed");

        // 3) AudioScrubber pre-renders and matches tone waveform peak at t=3.0s (silence at t=0.5s)
        let engine = AudioEngine::new(6.0);
        engine.load_project_mix(&p, &store);
        let raw_peak = store
            .waveform(a_tone.id, false)
            .map(|w| w.peaks.iter().copied().fold(0.0f32, f32::max))
            .unwrap();
        let p_tone = engine.scrubber_peak_at(3.0, 0.1);
        let p_gap = engine.scrubber_peak_at(0.5, 0.1);
        assert!(
            (p_tone - raw_peak).abs() < 0.005,
            "scrubber peak {p_tone:.4} should match raw peak {raw_peak:.4}"
        );
        assert!(p_gap < 1e-4, "silence outside soloed A1 was {p_gap}");

        // 4) Meters dBFS reading matches expected tone dBFS at t=3.0s and drops to floor when paused
        let expected_db = 20.0 * (raw_peak as f64).log10();
        let mut meters = MeterState::new();
        meters.update(&p, &store, 3.0, true);
        let master = meters.master();
        assert!(
            (master.level - expected_db).abs() < 1.0,
            "expected ~{expected_db:.2} dBFS, got {:.2} dBFS",
            master.level
        );
        assert!(!master.clipped);
        meters.update(&p, &store, 3.0, false);
        assert_eq!(meters.master().level, METER_FLOOR);
    }

    #[test]
    fn bs1770_lufs_and_true_peak_limiter_hit_target() {
        // 3s stereo 1 kHz sine at -20 dBFS peak (expected BS.1770 integrated loudness ≈ -20.69 LUFS
        // because stereo 0 dBFS 1 kHz sine has K-weighted power = 1.0 -> -0.691 LUFS).
        let sr = 48_000usize;
        let frames = sr * 3;
        let amp = 0.1f32; // -20 dBFS
        let mut pcm = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let phase = 2.0 * std::f32::consts::PI * 1000.0 * (i as f32) / (sr as f32);
            // Add hot short spikes every 0.5s to exercise the true-peak limiter during loudness boost
            let spike = if i % (sr / 2) == 1000 { 0.75 } else { 0.0 };
            let v = (phase.sin() * amp + spike).clamp(-0.99, 0.99);
            pcm.push(v);
            pcm.push(v);
        }

        let initial = measure_stereo_48k(&pcm, 0.0, None).expect("initial LUFS");
        assert!(
            initial.lufs > -22.0 && initial.lufs < -19.0,
            "unexpected initial LUFS: {:.2}",
            initial.lufs
        );

        let target = -14.0;
        let ceiling = -1.1;
        let (gain_db, limit_db) = solve_loudness_target(&pcm, target, ceiling);
        assert!(limit_db.is_some(), "spikes should activate true-peak limiter");

        apply_master_loudness(&mut pcm, gain_db, limit_db);
        let after = measure_stereo_48k(&pcm, 0.0, None).expect("after LUFS");
        assert!(
            (after.lufs - target).abs() <= 0.35,
            "expected ~{target} LUFS (±0.35), got {:.2} LUFS",
            after.lufs
        );
        assert!(
            after.true_peak_db <= ceiling + 0.15,
            "true peak {:.2} dBTP exceeded ceiling {ceiling} dBTP",
            after.true_peak_db
        );
    }

    #[test]
    fn equalizer_low_cut_mid_boost_and_bypass_match_spec() {
        use editroom_core::Equalizer;

        let sr = 48_000.0f64;
        let frames = 4800usize; // 100ms
        let gen_sine = |freq: f64| -> Vec<f32> {
            let mut out = Vec::with_capacity(frames * 2);
            for i in 0..frames {
                let s = (2.0 * std::f64::consts::PI * freq * (i as f64) / sr).sin() as f32 * 0.25;
                out.push(s);
                out.push(s);
            }
            out
        };
        let steady_rms = |buf: &[f32]| -> f64 {
            // Skip first 20ms of filter warm-up
            let slice = &buf[960 * 2..];
            (slice.iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>() / slice.len() as f64).sqrt()
        };

        // 1) Bypass / flat EQ leaves 1 kHz sine identical
        let raw_1k = gen_sine(1000.0);
        let mut flat = raw_1k.clone();
        let mut eq_flat = EqualizerFilter::new();
        eq_flat.process_spans(&mut flat, sr, 0.0, &[]);
        assert!((steady_rms(&flat) - steady_rms(&raw_1k)).abs() < 1e-6);

        // 2) Low Cut (80 Hz 2nd-order HPF) significantly attenuates 40 Hz rumble
        let raw_40 = gen_sine(40.0);
        let mut cut = raw_40.clone();
        let mut eq_cut = EqualizerFilter::new();
        let spans_cut = vec![EqualizerSpan {
            start: 0.0,
            end: 1.0,
            eq: Equalizer {
                on: true,
                cut_rumble: true,
                bass: 0.0,
                mid: 0.0,
                treble: 0.0,
            },
        }];
        eq_cut.process_spans(&mut cut, sr, 0.0, &spans_cut);
        assert!(
            steady_rms(&cut) < steady_rms(&raw_40) * 0.4,
            "80 Hz HPF should attenuate 40 Hz: in={:.4}, out={:.4}",
            steady_rms(&raw_40),
            steady_rms(&cut)
        );

        // 3) +12 dB Mid peaking bell at 1 kHz boosts 1 kHz sine by ~4x (~+12 dB)
        let mut boosted = raw_1k.clone();
        let mut eq_mid = EqualizerFilter::new();
        let spans_mid = vec![EqualizerSpan {
            start: 0.0,
            end: 1.0,
            eq: Equalizer {
                on: true,
                cut_rumble: false,
                bass: 0.0,
                mid: 12.0,
                treble: 0.0,
            },
        }];
        eq_mid.process_spans(&mut boosted, sr, 0.0, &spans_mid);
        let ratio = steady_rms(&boosted) / steady_rms(&raw_1k);
        assert!(
            ratio > 3.2 && ratio < 4.5,
            "+12 dB mid boost should yield ~3.98x gain at 1 kHz, got {ratio:.2}x"
        );
    }
}
