//! Port of `Engine/MediaStore.swift`: probing, importing, thumbnails, waveforms, reversed audio,
//! scrub caches, hover strips, and still-image frame caching for every imported `MediaAsset`.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, CString};
use std::path::Path;
use std::sync::Arc;

use editroom_core::{MediaAsset, MediaKind};
use parking_lot::RwLock;
use serde::Serialize;
use uuid::Uuid;

use crate::decoder::{decode_audio_stereo, DecodedAudio, VideoDecoder, YuvFrame};
use crate::reverser::reverse_audio_stereo;
use crate::scrub::ScrubCache;
use crate::scrub_strips::{encode_rgba_png, fit_even, rotate_rgba8, ScrubStrip};
use crate::source_color::{CameraAdjust, SourceColor};
use crate::waveform::{Waveform, DEFAULT_PEAKS_PER_SECOND};

#[repr(C)]
#[derive(Default)]
struct ErProbeInfo {
    kind: c_int,
    coded_width: c_int,
    coded_height: c_int,
    display_width: c_int,
    display_height: c_int,
    rotation_deg: c_int,
    fps: f64,
    duration_sec: f64,
    has_audio: c_int,
    audio_sample_rate: c_int,
    color_trc: c_int,
    color_primaries: c_int,
    color_space: c_int,
    color_range: c_int,
    is_apple_log: c_int,
    has_alpha: c_int,
}

unsafe extern "C" {
    fn er_probe_media(path: *const c_char, out: *mut ErProbeInfo) -> c_int;
    fn er_grab_rgba_frame(
        path: *const c_char,
        target_sec: f64,
        out_w: c_int,
        out_h: c_int,
        out_rgba: *mut u8,
    ) -> c_int;
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbedMedia {
    pub kind: MediaKind,
    pub coded_width: i32,
    pub coded_height: i32,
    pub width: i32,
    pub height: i32,
    pub rotation_deg: i32,
    pub fps: f64,
    pub duration_sec: f64,
    pub has_audio: bool,
    pub audio_sample_rate: u32,
    pub source_color: SourceColor,
    pub is_bt2020: bool,
    pub has_alpha: bool,
}

/// 判断路径扩展名是否属于可导入的音视频/图片。
pub fn is_supported_media_path(path: impl AsRef<Path>) -> bool {
    path.as_ref()
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| {
            let lower = ext.to_ascii_lowercase();
            crate::SUPPORTED_MEDIA_EXTENSIONS
                .iter()
                .any(|ok| *ok == lower)
        })
        .unwrap_or(false)
}

/// 非媒体文件直接拒绝，避免 FFmpeg 把 JSON 误当成 TED 字幕去解析。
pub fn ensure_supported_media_path(path: &Path) -> Result<(), String> {
    if is_supported_media_path(path) {
        Ok(())
    } else {
        Err(format!("unsupported media file: {}", path.display()))
    }
}

/// Probes any video, audio, or still image file using FFmpeg.
pub fn probe_media(path: impl AsRef<Path>) -> Result<ProbedMedia, String> {
    let path_ref = path.as_ref();
    ensure_supported_media_path(path_ref)?;
    let path_str = path_ref
        .to_str()
        .ok_or_else(|| format!("non-UTF8 path: {}", path_ref.display()))?;
    let c_path = CString::new(path_str).map_err(|e| e.to_string())?;
    let mut raw = ErProbeInfo::default();

    let rc = unsafe { er_probe_media(c_path.as_ptr(), &mut raw) };
    if rc < 0 {
        return Err(format!("could not probe {} (code {rc})", path_ref.display()));
    }

    let kind = match raw.kind {
        1 => MediaKind::Audio,
        2 => MediaKind::Image,
        _ => MediaKind::Video,
    };
    let name = path_ref
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let source_color = SourceColor::from_ffmpeg_tags(raw.color_trc, raw.is_apple_log, &name);
    // AVCOL_SPC_BT2020_NCL = 9, AVCOL_SPC_BT2020_CL = 10, AVCOL_PRI_BT2020 = 9
    let is_bt2020 = raw.color_space == 9 || raw.color_space == 10 || raw.color_primaries == 9 || !source_color.is_standard();

    Ok(ProbedMedia {
        kind,
        coded_width: raw.coded_width,
        coded_height: raw.coded_height,
        width: raw.display_width,
        height: raw.display_height,
        rotation_deg: raw.rotation_deg,
        fps: raw.fps,
        duration_sec: raw.duration_sec.max(0.0),
        has_audio: raw.has_audio != 0,
        audio_sample_rate: raw.audio_sample_rate.max(0) as u32,
        source_color,
        is_bt2020,
        has_alpha: raw.has_alpha != 0,
    })
}

/// Grabs a single colour-converted, orientation-corrected RGBA8 frame.
pub fn grab_rgba_frame(
    path: impl AsRef<Path>,
    probed: &ProbedMedia,
    at_sec: f64,
    max_side: u32,
) -> Result<(u32, u32, Vec<u8>), String> {
    if probed.kind == MediaKind::Audio {
        return Err("audio files have no picture frame".into());
    }
    let path_ref = path.as_ref();
    ensure_supported_media_path(path_ref)?;
    let path_str = path_ref
        .to_str()
        .ok_or_else(|| format!("non-UTF8 path: {}", path_ref.display()))?;
    let c_path = CString::new(path_str).map_err(|e| e.to_string())?;

    let (sw, sh) = fit_even(
        probed.coded_width.max(2) as u32,
        probed.coded_height.max(2) as u32,
        max_side,
    );
    let mut rgba = vec![0u8; (sw * sh * 4) as usize];
    let rc = unsafe { er_grab_rgba_frame(c_path.as_ptr(), at_sec, sw as c_int, sh as c_int, rgba.as_mut_ptr()) };
    if rc < 0 {
        return Err(format!("failed to grab frame from {}", path_ref.display()));
    }
    probed
        .source_color
        .apply_to_rgba8_in_place(&mut rgba, CameraAdjust::default());
    Ok(rotate_rgba8(sw, sh, &rgba, probed.rotation_deg))
}

/// Grabs a single colour-converted, orientation-corrected RGBA8 thumbnail encoded as PNG.
pub fn grab_thumbnail_png(
    path: impl AsRef<Path>,
    probed: &ProbedMedia,
    at_sec: f64,
    max_side: u32,
) -> Result<(u32, u32, Vec<u8>), String> {
    let (rw, rh, rot) = grab_rgba_frame(path, probed, at_sec, max_side)?;
    let png = encode_rgba_png(rw, rh, &rot)?;
    Ok((rw, rh, png))
}

/// Encodes an RGBA8 buffer as a PNG byte vector.
pub fn encode_png_rgba(w: u32, h: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    encode_rgba_png(w, h, rgba)
}

#[derive(Clone)]
pub struct MediaRuntime {
    pub asset: MediaAsset,
    pub probed: ProbedMedia,
    pub thumbnail_png: Option<Arc<Vec<u8>>>,
    pub still_frame: Option<YuvFrame>,
    pub audio: Option<DecodedAudio>,
    pub reversed_audio: Option<DecodedAudio>,
    pub waveform: Option<Arc<Waveform>>,
    pub reversed_waveform: Option<Arc<Waveform>>,
    pub scrub_cache: Option<Arc<ScrubCache>>,
    pub scrub_strip: Option<Arc<ScrubStrip>>,
}

/// Thread-safe runtime cache of all imported media assets (mirror of `MediaStore.swift`).
pub struct MediaStore {
    sample_rate: u32,
    entries: RwLock<HashMap<Uuid, MediaRuntime>>,
}

impl Default for MediaStore {
    fn default() -> Self {
        Self::new(48_000)
    }
}

impl MediaStore {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate,
            entries: RwLock::new(HashMap::new()),
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Probes `path`, creates a `MediaAsset` (or registers under `existing_id`), decodes its
    /// audio & waveform, grabs its thumbnail (or still YUV frame), and inserts it into the store.
    pub fn import_file(
        &self,
        path: impl AsRef<Path>,
        existing_id: Option<Uuid>,
    ) -> Result<MediaAsset, String> {
        let path_ref = path.as_ref();
        ensure_supported_media_path(path_ref)?;
        let probed = probe_media(path_ref)?;
        let name = path_ref
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Media".to_string());

        let asset = MediaAsset {
            id: existing_id.unwrap_or_else(Uuid::new_v4),
            path: path_ref.to_string_lossy().into_owned(),
            relative_path: None,
            playable_path: None,
            name,
            kind: probed.kind,
            duration: probed.duration_sec,
            width: probed.width,
            height: probed.height,
            fps: if probed.fps > 0.5 { probed.fps } else { 30.0 },
            has_audio: probed.has_audio,
            bookmark: None,
        };

        let thumbnail_png = if probed.kind != MediaKind::Audio {
            let t = if probed.kind == MediaKind::Video {
                (probed.duration_sec * 0.1).min(0.5)
            } else {
                0.0
            };
            grab_thumbnail_png(path_ref, &probed, t, 320)
                .ok()
                .map(|(_, _, bytes)| Arc::new(bytes))
        } else {
            None
        };

        let still_frame = if probed.kind == MediaKind::Image {
            VideoDecoder::open(path_ref, false)
                .ok()
                .and_then(|mut dec| {
                    let (w, h) = fit_even(
                        probed.coded_width.max(2) as u32,
                        probed.coded_height.max(2) as u32,
                        3840,
                    );
                    dec.next_frame_scaled(w, h).ok().flatten()
                })
        } else {
            None
        };

        let (audio, waveform) = if probed.has_audio {
            match decode_audio_stereo(path_ref, self.sample_rate) {
                Ok(decoded) => {
                    let wf = Arc::new(Waveform::from_audio(&decoded, DEFAULT_PEAKS_PER_SECOND));
                    (Some(decoded), Some(wf))
                }
                Err(_) => (None, None),
            }
        } else {
            (None, None)
        };

        let runtime = MediaRuntime {
            asset: asset.clone(),
            probed,
            thumbnail_png,
            still_frame,
            audio,
            reversed_audio: None,
            waveform,
            reversed_waveform: None,
            scrub_cache: None,
            scrub_strip: None,
        };

        self.entries.write().insert(asset.id, runtime);
        Ok(asset)
    }

    pub fn get(&self, id: Uuid) -> Option<MediaRuntime> {
        self.entries.read().get(&id).cloned()
    }

    pub fn contains(&self, id: Uuid) -> bool {
        self.entries.read().contains_key(&id)
    }

    /// Ensures reversed stereo PCM & reversed waveform are ready for `id`.
    pub fn prepare_reversed_audio(&self, id: Uuid) -> bool {
        let maybe_audio = {
            let guard = self.entries.read();
            let Some(rt) = guard.get(&id) else {
                return false;
            };
            if rt.reversed_audio.is_some() {
                return true;
            }
            rt.audio.clone()
        };
        let Some(audio) = maybe_audio else {
            return false;
        };
        let rev_audio = reverse_audio_stereo(&audio);
        let rev_wf = Arc::new(Waveform::from_audio(&rev_audio, DEFAULT_PEAKS_PER_SECOND));
        if let Some(rt) = self.entries.write().get_mut(&id) {
            rt.reversed_audio = Some(rev_audio);
            rt.reversed_waveform = Some(rev_wf);
            true
        } else {
            false
        }
    }

    /// Builds `ScrubCache` (12 fps up to 1280px) for a video asset, yielding to active playback.
    pub fn build_scrub_cache(&self, id: Uuid) -> Result<Arc<ScrubCache>, String> {
        let path = {
            let guard = self.entries.read();
            let rt = guard.get(&id).ok_or_else(|| "asset not found".to_string())?;
            if let Some(c) = &rt.scrub_cache {
                return Ok(Arc::clone(c));
            }
            if rt.probed.kind != MediaKind::Video {
                return Err("not a video asset".into());
            }
            rt.asset.effective_path().to_string()
        };
        let cache = Arc::new(ScrubCache::build(&path)?);
        if let Some(rt) = self.entries.write().get_mut(&id) {
            rt.scrub_cache = Some(Arc::clone(&cache));
        }
        Ok(cache)
    }

    /// Builds `ScrubStrip` (hover-scrub library thumbnails, 24..=120 frames, max 480px) for `id`.
    pub fn build_scrub_strip(&self, id: Uuid) -> Result<Arc<ScrubStrip>, String> {
        let (path, color, rot) = {
            let guard = self.entries.read();
            let rt = guard.get(&id).ok_or_else(|| "asset not found".to_string())?;
            if let Some(s) = &rt.scrub_strip {
                return Ok(Arc::clone(s));
            }
            if rt.probed.kind != MediaKind::Video {
                return Err("not a video asset".into());
            }
            (
                rt.asset.effective_path().to_string(),
                rt.probed.source_color,
                rt.probed.rotation_deg,
            )
        };
        let strip = Arc::new(ScrubStrip::build(&path, color, rot)?);
        if let Some(rt) = self.entries.write().get_mut(&id) {
            rt.scrub_strip = Some(Arc::clone(&strip));
        }
        Ok(strip)
    }

    pub fn waveform(&self, id: Uuid, reversed: bool) -> Option<Arc<Waveform>> {
        let guard = self.entries.read();
        let rt = guard.get(&id)?;
        if reversed {
            rt.reversed_waveform.clone().or_else(|| rt.waveform.as_ref().map(|w| Arc::new(w.reversed())))
        } else {
            rt.waveform.clone()
        }
    }

    pub fn audio_buffer(&self, id: Uuid, reversed: bool) -> Option<DecodedAudio> {
        if reversed {
            let has_rev = self
                .entries
                .read()
                .get(&id)
                .is_some_and(|rt| rt.reversed_audio.is_some());
            if !has_rev {
                self.prepare_reversed_audio(id);
            }
            self.entries.read().get(&id).and_then(|rt| rt.reversed_audio.clone())
        } else {
            self.entries.read().get(&id).and_then(|rt| rt.audio.clone())
        }
    }

    pub fn waveform_maps(&self) -> (HashMap<Uuid, Waveform>, HashMap<Uuid, Waveform>) {
        let guard = self.entries.read();
        let mut fwd = HashMap::new();
        let mut rev = HashMap::new();
        for (&id, rt) in guard.iter() {
            if let Some(w) = &rt.waveform {
                fwd.insert(id, (**w).clone());
            }
            if let Some(rw) = &rt.reversed_waveform {
                rev.insert(id, (**rw).clone());
            } else if let Some(w) = &rt.waveform {
                rev.insert(id, w.reversed());
            }
        }
        (fwd, rev)
    }
}
