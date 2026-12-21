//! Hardware-accelerated video/audio exporter and FCPXML 1.10 exporter
//! (ports of `Engine/Exporter.swift` and `Engine/FCPXMLExporter.swift`).
//!
//! Uses only LGPL FFmpeg dynamic libraries (NVENC / QSV / AMF / MediaFoundation / OpenH264 / AAC)
//! and shares 100% of `editroom-render`'s `wgpu` effects compositor with live preview.

pub mod fcpxml;

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use editroom_audio::{
    apply_master_loudness, measure_file_loudness, render_project_audio_48k, solve_loudness_target,
    LoudnessResult,
};
use editroom_core::Project;
use editroom_media::{MediaStore, VideoDecoder};
use editroom_render::{resolve_project_scene, CaptionLayer, ReframeWindow, SceneRenderer};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use fcpxml::{export_fcpxml, generate_fcpxml};

extern "C" {
    fn er_export_open_mp4(
        path: *const c_char,
        width: c_int,
        height: c_int,
        fps_num: c_int,
        fps_den: c_int,
        codec_hevc: c_int,
        hdr_hlg: c_int,
        video_bitrate: i64,
        include_audio: c_int,
        audio_bitrate: i64,
        out_encoder_name: *mut c_char,
        out_encoder_cap: c_int,
    ) -> *mut c_void;

    fn er_export_write_video_rgba(w: *mut c_void, rgba: *const u8, frame_index: i64) -> c_int;
    fn er_export_write_audio_f32(w: *mut c_void, samples: *const f32, num_frames: c_int) -> c_int;
    fn er_export_finish(w: *mut c_void) -> c_int;
    fn er_export_abort(w: *mut c_void);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExportFormat {
    #[default]
    Mp4,
    Wav,
    Fcpxml,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExportCodec {
    #[default]
    H264,
    Hevc,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExportQuality {
    #[default]
    High,
    Web,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExportShape {
    #[default]
    Original,
    #[serde(rename = "16:9")]
    Widescreen,
    #[serde(rename = "9:16")]
    Vertical,
    #[serde(rename = "1:1")]
    Square,
    #[serde(rename = "4:5")]
    Portrait,
}

impl ExportShape {
    /// Target height / width ratio, or `None` for the sequence's native aspect.
    pub fn tallness(self) -> Option<f64> {
        match self {
            Self::Original => None,
            Self::Widescreen => Some(9.0 / 16.0),
            Self::Vertical => Some(16.0 / 9.0),
            Self::Square => Some(1.0),
            Self::Portrait => Some(5.0 / 4.0),
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_reframe() -> [f64; 2] {
    [0.5, 0.5]
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportSettings {
    #[serde(default)]
    pub format: ExportFormat,
    /// Output height (or short side for vertical/portrait crops); `None` keeps sequence resolution.
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub codec: ExportCodec,
    #[serde(default)]
    pub quality: ExportQuality,
    #[serde(default = "default_true")]
    pub include_audio: bool,
    /// Optional ITU-R BS.1770 target integrated loudness in LUFS (e.g., -14, -16, -23).
    #[serde(default)]
    pub loudness: Option<f64>,
    #[serde(default)]
    pub shape: ExportShape,
    /// Crop center `(x, y)` in `0.0..=1.0` when `shape` crops the sequence.
    #[serde(default = "default_reframe")]
    pub reframe: [f64; 2],
    /// When true and the timeline has an In/Out range, exports only that sub-range.
    #[serde(default)]
    pub range_only: bool,
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self {
            format: ExportFormat::Mp4,
            height: None,
            codec: ExportCodec::H264,
            quality: ExportQuality::High,
            include_audio: true,
            loudness: None,
            shape: ExportShape::Original,
            reframe: [0.5, 0.5],
            range_only: false,
        }
    }
}

impl ExportSettings {
    pub fn file_extension(&self) -> &'static str {
        match self.format {
            ExportFormat::Mp4 => "mp4",
            ExportFormat::Wav => "wav",
            ExportFormat::Fcpxml => "fcpxml",
        }
    }

    /// True-peak ceiling for loudness-targeted exports (`-1.1 dBTP` WAV, `-1.5 dBTP` MP4/AAC headroom).
    pub fn ceiling_db(&self) -> f64 {
        match self.format {
            ExportFormat::Wav => -1.1,
            _ => -1.5,
        }
    }

    pub fn effective_project(&self, project: &Project) -> Project {
        if self.range_only {
            if let Some((start, end)) = project.play_range() {
                return project.cropped(start, end);
            }
        }
        project.clone()
    }

    pub fn render_size(&self, project: &Project) -> (u32, u32) {
        let even = |v: f64| -> u32 { (((v / 2.0).round() * 2.0) as u32).max(16) };
        if let Some(tall) = self.shape.tallness() {
            if tall >= 1.0 {
                // Tall or square shape: `height` names the short side (width)
                let short = self
                    .height
                    .unwrap_or_else(|| project.width.min(project.height).max(16) as u32)
                    as f64;
                return (even(short), even(short * tall));
            } else {
                // Widescreen 16:9: `height` names vertical pixels
                let h = self.height.unwrap_or(project.height.max(16) as u32) as f64;
                return (even(h / tall), even(h));
            }
        }
        let h = self.height.unwrap_or(project.height.max(16) as u32) as f64;
        let w = h * project.width.max(2) as f64 / project.height.max(2) as f64;
        (even(w), even(h))
    }

    pub fn video_bitrate(&self, width: u32, height: u32, fps: f64) -> i64 {
        let mut bpp = match self.quality {
            ExportQuality::High => 0.20,
            ExportQuality::Web => 0.085,
        };
        if self.codec == ExportCodec::Hevc {
            bpp *= 0.62;
        }
        ((width as f64) * (height as f64) * fps.min(60.0) * bpp).round() as i64
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
    pub output_path: String,
    pub format: ExportFormat,
    pub width: u32,
    pub height: u32,
    pub duration_sec: f64,
    pub encoder: String,
    pub loudness: Option<LoudnessResult>,
    pub file_bytes: u64,
}

fn fps_to_rational(fps: f64) -> (i32, i32) {
    let presets = [
        (23.976, 24000, 1001),
        (24.0, 24, 1),
        (25.0, 25, 1),
        (29.97, 30000, 1001),
        (30.0, 30, 1),
        (50.0, 50, 1),
        (59.94, 60000, 1001),
        (60.0, 60, 1),
        (120.0, 120, 1),
    ];
    for (p, n, d) in presets {
        if (fps - p).abs() < 0.05 {
            return (n, d);
        }
    }
    ((fps.round().max(1.0) as i32), 1)
}

/// Writes interleaved stereo float32 PCM (`-1.0..=1.0`) to a standard 48 kHz 16-bit stereo RIFF WAV file.
pub fn write_wav_16bit_stereo(
    path: impl AsRef<Path>,
    samples_f32: &[f32],
    sample_rate: u32,
) -> Result<(), String> {
    let file = File::create(path).map_err(|e| format!("create wav failed: {e}"))?;
    let mut w = BufWriter::new(file);
    let num_channels: u16 = 2;
    let bits_per_sample: u16 = 16;
    let byte_rate: u32 = sample_rate * num_channels as u32 * (bits_per_sample as u32 / 8);
    let block_align: u16 = num_channels * (bits_per_sample / 8);
    let data_bytes: u32 = (samples_f32.len() * 2) as u32;
    let riff_size: u32 = 36 + data_bytes;

    w.write_all(b"RIFF").map_err(|e| e.to_string())?;
    w.write_all(&riff_size.to_le_bytes()).map_err(|e| e.to_string())?;
    w.write_all(b"WAVE").map_err(|e| e.to_string())?;
    w.write_all(b"fmt ").map_err(|e| e.to_string())?;
    w.write_all(&16u32.to_le_bytes()).map_err(|e| e.to_string())?;
    w.write_all(&1u16.to_le_bytes()).map_err(|e| e.to_string())?; // PCM
    w.write_all(&num_channels.to_le_bytes()).map_err(|e| e.to_string())?;
    w.write_all(&sample_rate.to_le_bytes()).map_err(|e| e.to_string())?;
    w.write_all(&byte_rate.to_le_bytes()).map_err(|e| e.to_string())?;
    w.write_all(&block_align.to_le_bytes()).map_err(|e| e.to_string())?;
    w.write_all(&bits_per_sample.to_le_bytes()).map_err(|e| e.to_string())?;
    w.write_all(b"data").map_err(|e| e.to_string())?;
    w.write_all(&data_bytes.to_le_bytes()).map_err(|e| e.to_string())?;

    for &s in samples_f32 {
        let clamped = s.clamp(-1.0, 1.0);
        let i = (clamped * 32767.0).round() as i16;
        w.write_all(&i.to_le_bytes()).map_err(|e| e.to_string())?;
    }
    w.flush().map_err(|e| e.to_string())?;
    Ok(())
}

/// Executes a full offline export of `project` to `output_path`, reporting progress in `0.0..=1.0`.
pub fn export_project(
    whole_project: &Project,
    media: &MediaStore,
    settings: &ExportSettings,
    output_path: impl AsRef<Path>,
    caption_layers: &[CaptionLayer],
    cancel: &AtomicBool,
    on_progress: impl Fn(f64),
) -> Result<ExportResult, String> {
    let out_path: PathBuf = output_path.as_ref().to_path_buf();
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("create output dir failed: {e}"))?;
        }
    }

    let project = settings.effective_project(whole_project);
    let duration = project.duration();
    if project.clips.is_empty() || duration <= 0.0 {
        return Err("The timeline is empty.".into());
    }

    // Ensure reversed audio buffers are ready before mixing
    for c in &project.clips {
        if c.kind == editroom_core::ClipKind::Audio && c.plays_backwards() {
            if let Some(aid) = c.asset_id {
                media.prepare_reversed_audio(aid);
            }
        }
    }

    on_progress(0.01);

    // 1. FCPXML 1.10 Export
    if settings.format == ExportFormat::Fcpxml {
        let title = out_path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".into());
        export_fcpxml(&project, &title, &out_path)?;
        let bytes = std::fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
        on_progress(1.0);
        return Ok(ExportResult {
            output_path: out_path.to_string_lossy().into_owned(),
            format: ExportFormat::Fcpxml,
            width: project.width.max(0) as u32,
            height: project.height.max(0) as u32,
            duration_sec: duration,
            encoder: "fcpxml-1.10".into(),
            loudness: None,
            file_bytes: bytes,
        });
    }

    // 2. Render Audio Mix & Optional Loudness Normalization (used by both WAV and MP4)
    let wants_audio = settings.format == ExportFormat::Wav || settings.include_audio;
    let mut audio_pcm = if wants_audio {
        render_project_audio_48k(&project, media)
    } else {
        Vec::new()
    };
    let has_audible_audio = audio_pcm.iter().any(|&s| s.abs() > 1e-6);

    if settings.format == ExportFormat::Wav {
        if audio_pcm.is_empty() || !has_audible_audio {
            return Err("There is no audible audio on the timeline.".into());
        }
        on_progress(0.25);
        if let Some(target_lufs) = settings.loudness {
            let (gain_db, limit_db) =
                solve_loudness_target(&audio_pcm, target_lufs, settings.ceiling_db());
            apply_master_loudness(&mut audio_pcm, gain_db, limit_db);
        }
        if cancel.load(Ordering::Relaxed) {
            return Err("Export cancelled".into());
        }
        on_progress(0.75);
        write_wav_16bit_stereo(&out_path, &audio_pcm, 48_000)?;
        let reached = if settings.loudness.is_some() {
            measure_file_loudness(&out_path)
        } else {
            None
        };
        let bytes = std::fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
        on_progress(1.0);
        return Ok(ExportResult {
            output_path: out_path.to_string_lossy().into_owned(),
            format: ExportFormat::Wav,
            width: 0,
            height: 0,
            duration_sec: duration,
            encoder: "pcm_s16le".into(),
            loudness: reached,
            file_bytes: bytes,
        });
    }

    // 3. MP4 Video (+ optional AAC Audio) Export
    if wants_audio && has_audible_audio {
        if let Some(target_lufs) = settings.loudness {
            let (gain_db, limit_db) =
                solve_loudness_target(&audio_pcm, target_lufs, settings.ceiling_db());
            apply_master_loudness(&mut audio_pcm, gain_db, limit_db);
        }
    }
    on_progress(0.08);

    let (out_w, out_h) = settings.render_size(&project);
    let fps = project.fps.max(1.0);
    let (fps_num, fps_den) = fps_to_rational(fps);
    let total_frames = ((duration * fps).round() as usize).max(1);
    let use_hevc = settings.codec == ExportCodec::Hevc || project.is_hdr();
    let bitrate = settings.video_bitrate(out_w, out_h, fps);
    let audio_bitrate = match settings.quality {
        ExportQuality::High => 256_000,
        ExportQuality::Web => 192_000,
    };

    let out_str = out_path
        .to_str()
        .ok_or_else(|| format!("non-UTF8 output path: {}", out_path.display()))?;
    let c_path = CString::new(out_str).map_err(|e| e.to_string())?;
    let mut enc_buf = [0i8; 64];

    let include_audio_stream = wants_audio && !audio_pcm.is_empty();
    let writer = unsafe {
        er_export_open_mp4(
            c_path.as_ptr(),
            out_w as c_int,
            out_h as c_int,
            fps_num as c_int,
            fps_den as c_int,
            if use_hevc { 1 } else { 0 },
            if project.is_hdr() { 1 } else { 0 },
            bitrate,
            if include_audio_stream { 1 } else { 0 },
            audio_bitrate,
            enc_buf.as_mut_ptr(),
            enc_buf.len() as c_int,
        )
    };
    if writer.is_null() {
        return Err("Failed to initialize FFmpeg MP4 hardware/software encoder.".into());
    }
    let encoder_name = unsafe { CStr::from_ptr(enc_buf.as_ptr()) }
        .to_string_lossy()
        .into_owned();

    let reframe = ReframeWindow::compute(
        project.width.max(2) as f64,
        project.height.max(2) as f64,
        out_w as f64,
        out_h as f64,
        (settings.reframe[0], settings.reframe[1]),
    );

    let mut renderer = match SceneRenderer::new() {
        Ok(r) => r,
        Err(e) => {
            unsafe { er_export_abort(writer) };
            let _ = std::fs::remove_file(&out_path);
            return Err(e);
        }
    };
    let mut decoders: HashMap<Uuid, VideoDecoder> = HashMap::new();
    let total_audio_frames = audio_pcm.len() / 2;
    let mut audio_cursor_frames = 0usize;
    let mut last_valid_rgba: Option<Vec<u8>> = None;

    for frame_idx in 0..total_frames {
        if cancel.load(Ordering::Relaxed) {
            unsafe { er_export_abort(writer) };
            let _ = std::fs::remove_file(&out_path);
            return Err("Export cancelled".into());
        }

        // Exact frame timestamp (`resolve_project_scene` applies CUT_TOLERANCE only to layer selection).
        let t = (frame_idx as f64) / fps;
        let layers = resolve_project_scene(
            &project,
            media,
            &mut decoders,
            t,
            out_w,
            out_h,
            reframe,
            false, // export always decodes full-quality exact frames
            caption_layers,
        );
        let rgba = match renderer.render_rgba(out_w, out_h, [0.0, 0.0, 0.0, 1.0], &layers) {
            Ok(px) => {
                last_valid_rgba = Some(px.clone());
                px
            }
            Err(e) => {
                // Resilient export fallback (`f4c78d0`): try reinitializing renderer or holding last good frame
                if let Ok(mut fresh) = SceneRenderer::new() {
                    if let Ok(px) = fresh.render_rgba(out_w, out_h, [0.0, 0.0, 0.0, 1.0], &layers) {
                        renderer = fresh;
                        last_valid_rgba = Some(px.clone());
                        px
                    } else if let Some(prev) = last_valid_rgba.clone() {
                        prev
                    } else {
                        unsafe { er_export_abort(writer) };
                        let _ = std::fs::remove_file(&out_path);
                        return Err(e);
                    }
                } else if let Some(prev) = last_valid_rgba.clone() {
                    prev
                } else {
                    unsafe { er_export_abort(writer) };
                    let _ = std::fs::remove_file(&out_path);
                    return Err(e);
                }
            }
        };

        let rc = unsafe { er_export_write_video_rgba(writer, rgba.as_ptr(), frame_idx as i64) };
        if rc < 0 {
            unsafe { er_export_abort(writer) };
            let _ = std::fs::remove_file(&out_path);
            return Err(format!("FFmpeg video encode failed (code {rc})"));
        }

        // Interleave matching audio slice up to this frame's end timestamp
        if include_audio_stream {
            let target_audio = (((frame_idx + 1) as f64 / fps) * 48_000.0)
                .round()
                .min(total_audio_frames as f64) as usize;
            if target_audio > audio_cursor_frames {
                let slice = &audio_pcm[audio_cursor_frames * 2..target_audio * 2];
                let nf = target_audio - audio_cursor_frames;
                let arc = unsafe { er_export_write_audio_f32(writer, slice.as_ptr(), nf as c_int) };
                if arc < 0 {
                    unsafe { er_export_abort(writer) };
                    let _ = std::fs::remove_file(&out_path);
                    return Err(format!("FFmpeg audio encode failed (code {arc})"));
                }
                audio_cursor_frames = target_audio;
            }
        }

        on_progress(0.08 + 0.86 * ((frame_idx + 1) as f64 / total_frames as f64));
    }

    // Write any remaining audio frames
    if include_audio_stream && audio_cursor_frames < total_audio_frames {
        let slice = &audio_pcm[audio_cursor_frames * 2..total_audio_frames * 2];
        let nf = total_audio_frames - audio_cursor_frames;
        let _ = unsafe { er_export_write_audio_f32(writer, slice.as_ptr(), nf as c_int) };
    }

    let fin_rc = unsafe { er_export_finish(writer) };
    if fin_rc < 0 {
        let _ = std::fs::remove_file(&out_path);
        return Err(format!("FFmpeg finalize MP4 failed (code {fin_rc})"));
    }

    let reached = if include_audio_stream && settings.loudness.is_some() {
        measure_file_loudness(&out_path)
    } else {
        None
    };
    let bytes = std::fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
    on_progress(1.0);

    Ok(ExportResult {
        output_path: out_path.to_string_lossy().into_owned(),
        format: ExportFormat::Mp4,
        width: out_w,
        height: out_h,
        duration_sec: duration,
        encoder: encoder_name,
        loudness: reached,
        file_bytes: bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use editroom_core::{
        CaptionBlock, CaptionStyle, CaptionWord, ChromaKey, Clip, ClipKind, ClipMask, ColorGrade,
        Marker, MarkerTint, Rgba, TextOutline, TextShadow, TextStyle, Track, TrackKind,
        Transition, TransitionKind,
    };
    use editroom_media::probe_media;
    use editroom_render::build_caption_layers;

    fn tests_media_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/media")
    }

    #[test]
    fn selftest_p5_effects_mp4_hw_export_lufs_aspect_range_wav_and_fcpxml() {
        let media_dir = tests_media_dir();
        let vid_path = media_dir.join("sdr_h264_1080p30.mov");
        let audio_path = media_dir.join("tone_220hz_-6db.wav");
        assert!(vid_path.exists(), "missing {}", vid_path.display());
        assert!(audio_path.exists(), "missing {}", audio_path.display());

        let store = MediaStore::new(48_000);
        let a_vid = store.import_file(&vid_path, None).expect("import video");
        let a_wav = store.import_file(&audio_path, None).expect("import wav");

        let mut p = Project::default();
        p.width = 1280;
        p.height = 720;
        p.fps = 30.0;
        p.assets.push(a_vid.clone());
        p.assets.push(a_wav.clone());
        let v1 = p.video_tracks[0].id;
        let v2 = p.video_tracks[1].id;
        let a1 = p.audio_tracks[0].id;

        // V1: Clip 1 (0..1.5s, graded with Warm film + exposure) -> Clip 2 (1.5..3.0s, Wipe transition + Mono look)
        let mut c1 = Clip::new(v1, ClipKind::Video, Some(a_vid.id), 0.0, 1.5);
        let mut g1 = ColorGrade::default();
        g1.look = Some("Warm film".into());
        g1.exposure = 0.2;
        c1.grade = Some(g1);

        let mut c2 = Clip::new(v1, ClipKind::Video, Some(a_vid.id), 1.5, 1.5);
        c2.source_start = 1.0;
        c2.transition_in = Some(Transition {
            kind: TransitionKind::Wipe,
            duration: 0.4,
        });
        let mut g2 = ColorGrade::default();
        g2.look = Some("Mono".into());
        c2.grade = Some(g2);

        // V2: Masked + drop-shadowed green solid (keyed partially) & a Text clip
        let mut c_solid = Clip::new(v2, ClipKind::Solid, None, 0.2, 1.0);
        c_solid.color = Rgba {
            r: 0.1,
            g: 0.85,
            b: 0.15,
            a: 1.0,
        };
        c_solid.mask = Some(ClipMask {
            on: true,
            x: 0.5,
            y: 0.5,
            width: 0.5,
            height: 0.5,
            rotation: 10.0,
            feather: 8.0,
            corners: 25.0,
            keep_outside: false,
            shadow: Some(50.0),
        });
        c_solid.green_screen = Some(ChromaKey {
            on: true,
            blue: false,
            threshold: 45.0,
            feather: 15.0,
        });

        let mut c_text = Clip::new(v2, ClipKind::Text, None, 1.4, 1.4);
        c_text.text = TextStyle {
            string: "EditMW P5".into(),
            font_name: "Segoe UI".into(),
            bold: true,
            size: 96.0,
            color: Rgba::WHITE,
            x: 0.5,
            y: 0.25,
            outline: Some(TextOutline::default()),
            shadow: Some(TextShadow::default()),
            tracking: None,
        };

        // A1: Audio tone at -12 dB gain (needs +LUFS boost to reach -14 LUFS)
        let mut c_aud = Clip::new(a1, ClipKind::Audio, Some(a_wav.id), 0.0, 3.0);
        c_aud.gain_db = -12.0;

        p.clips.extend([c1, c2, c_solid, c_text, c_aud]);
        p.markers = Some(vec![Marker::new(1.5, "Cut Point", MarkerTint::Yellow)]);
        p.in_point = Some(0.5);
        p.out_point = Some(2.0);

        // Dynamic word-highlighted caption layer
        let cap_blocks = vec![CaptionBlock {
            clip_id: Uuid::new_v4(),
            asset_id: a_vid.id,
            start: 0.2,
            end: 2.5,
            words: vec![
                CaptionWord {
                    text: "Hello".into(),
                    start: 0.2,
                    end: 1.2,
                    source: 0.2,
                    covers: vec![0.2],
                },
                CaptionWord {
                    text: "EditMW".into(),
                    start: 1.2,
                    end: 2.5,
                    source: 1.2,
                    covers: vec![1.2],
                },
            ],
        }];
        let cap_layers = build_caption_layers(&cap_blocks, &CaptionStyle::default());

        let tmp = std::env::temp_dir().join(format!("editmw_p5_test_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let cancel = AtomicBool::new(false);

        // 1) Full MP4 H.264 HW Export with -14 LUFS target
        let mp4_path = tmp.join("full_lufs.mp4");
        let mp4_settings = ExportSettings {
            format: ExportFormat::Mp4,
            height: Some(360),
            codec: ExportCodec::H264,
            quality: ExportQuality::High,
            include_audio: true,
            loudness: Some(-14.0),
            shape: ExportShape::Original,
            reframe: [0.5, 0.5],
            range_only: false,
        };
        let res = export_project(&p, &store, &mp4_settings, &mp4_path, &cap_layers, &cancel, |_| {})
            .expect("MP4 export should succeed");
        assert!(res.file_bytes > 5_000, "MP4 too small: {}", res.file_bytes);
        assert_eq!((res.width, res.height), (640, 360));
        let probed_mp4 = probe_media(&mp4_path).expect("probe exported MP4");
        assert_eq!((probed_mp4.width, probed_mp4.height), (640, 360));
        assert!(probed_mp4.has_audio);
        assert!(
            (probed_mp4.duration_sec - 3.0).abs() < 0.25,
            "MP4 duration {:.2}s",
            probed_mp4.duration_sec
        );
        let lufs = res.loudness.expect("measured MP4 loudness");
        assert!(
            (lufs.lufs - (-14.0)).abs() <= 0.5,
            "MP4 loudness {:.2} LUFS outside -14.0 ±0.5 LU (encoder={})",
            lufs.lufs,
            res.encoder
        );
        assert!(
            lufs.true_peak_db <= -0.5,
            "MP4 true peak {:.2} dBTP too hot",
            lufs.true_peak_db
        );

        // 2) Vertical 9:16 Aspect Crop + In/Out Range-Only Export (0.5..2.0s => 1.5s)
        let vert_path = tmp.join("vertical_range.mp4");
        let vert_settings = ExportSettings {
            format: ExportFormat::Mp4,
            height: Some(360),
            codec: ExportCodec::H264,
            quality: ExportQuality::Web,
            include_audio: true,
            loudness: None,
            shape: ExportShape::Vertical,
            reframe: [0.35, 0.5],
            range_only: true,
        };
        let vres = export_project(&p, &store, &vert_settings, &vert_path, &cap_layers, &cancel, |_| {})
            .expect("vertical range MP4 export");
        assert_eq!((vres.width, vres.height), (360, 640));
        let probed_vert = probe_media(&vert_path).expect("probe vertical MP4");
        assert_eq!((probed_vert.width, probed_vert.height), (360, 640));
        assert!(
            (probed_vert.duration_sec - 1.5).abs() < 0.25,
            "range-only duration should be ~1.5s, got {:.2}s",
            probed_vert.duration_sec
        );

        // 3) WAV 16-bit Export with -16 LUFS target
        let wav_path = tmp.join("mix_lufs16.wav");
        let wav_settings = ExportSettings {
            format: ExportFormat::Wav,
            loudness: Some(-16.0),
            ..Default::default()
        };
        let wres = export_project(&p, &store, &wav_settings, &wav_path, &[], &cancel, |_| {})
            .expect("WAV export");
        let wlufs = wres.loudness.expect("WAV loudness");
        assert!(
            (wlufs.lufs - (-16.0)).abs() <= 0.3,
            "WAV loudness {:.2} LUFS outside -16.0 ±0.3 LU",
            wlufs.lufs
        );

        // 4) FCPXML 1.10 Export
        let xml_path = tmp.join("timeline.fcpxml");
        let xml_settings = ExportSettings {
            format: ExportFormat::Fcpxml,
            ..Default::default()
        };
        export_project(&p, &store, &xml_settings, &xml_path, &[], &cancel, |_| {})
            .expect("FCPXML export");
        let xml_text = std::fs::read_to_string(&xml_path).unwrap();
        assert!(xml_text.contains("<fcpxml version=\"1.10\">"));
        assert!(xml_text.contains("<spine>"));
        assert!(xml_text.contains("Cross Dissolve"));
        assert!(xml_text.contains("EditMW P5"));
        assert!(xml_text.contains("Cut Point"));
        assert!(xml_text.contains("file:///"));

        let _ = Track::new(TrackKind::Video);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
