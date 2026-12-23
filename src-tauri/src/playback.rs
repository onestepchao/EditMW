//! Project-driven multi-track playback engine (port of `Engine/PlaybackEngine.swift`).
//! Shares 100% of `editroom-render`'s `SceneRenderer` + `resolve_project_scene` pipeline with
//! `editroom-export`, so live preview renders all ColorGrade / BuiltInLook / `.cube` LUTs,
//! Hue/Sat, Levels, ChromaKey, ClipMask, DropShadow, Transitions (Dissolve/DipToBlack/Wipe),
//! Text clips, Captions, Speed/Ramp, Freeze, Reverse, Rotation, and HDR/Log SourceColor identically.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use editroom_analysis::load_cached_transcript;
use editroom_audio::{AudioEngine, MeterSnapshot, MeterState};
use editroom_core::{BlendMode, CaptionBlock, CaptionWord, ClipKind, MediaAsset, Project};
use editroom_media::{MediaStore, PlaybackGate, VideoDecoder};
use editroom_render::{
    build_caption_layers, compute_video_scopes, resolve_project_scene, CaptionLayer, ReframeWindow,
    SceneRenderer,
};
use parking_lot::Mutex;
use uuid::Uuid;

pub struct ProjectPlayback {
    pub media: Arc<MediaStore>,
    pub audio: Arc<AudioEngine>,
    meters: Mutex<MeterState>,
    project: Mutex<Project>,
    caption_layers: Mutex<Vec<CaptionLayer>>,
    /// Optional hovered blend-mode preview `(clip_id, mode)` from the Inspector (`6451a9d`).
    blend_preview: Mutex<Option<(Uuid, BlendMode)>>,
    decoders: Mutex<HashMap<Uuid, VideoDecoder>>,
    renderer: Mutex<Option<SceneRenderer>>,
    /// 串行后台索引队列，避免每个视频各开一条解码线程。
    index_tx: Mutex<Sender<Uuid>>,
    /// 串行化整段混音重建，避免多次编辑同时重混。
    sync_lock: Mutex<()>,
    /// Video scopes (Waveform / RGB Parade / Vectorscope): off by default, zero work when hidden.
    scopes_enabled: AtomicBool,
    latest_scopes: Mutex<Option<Vec<u8>>>,
    last_scope_at: Mutex<Option<Instant>>,
}

impl ProjectPlayback {
    pub fn new() -> Self {
        let media = Arc::new(MediaStore::new(48_000));
        let audio = Arc::new(AudioEngine::new(4.0));
        let (index_tx, index_rx) = mpsc::channel::<Uuid>();
        let media_bg = Arc::clone(&media);
        std::thread::Builder::new()
            .name("media-index".into())
            .spawn(move || {
                while let Ok(id) = index_rx.recv() {
                    PlaybackGate::wait_until_idle();
                    let _ = media_bg.build_scrub_cache(id);
                    PlaybackGate::wait_until_idle();
                    let _ = media_bg.build_scrub_strip(id);
                }
            })
            .expect("spawn media-index worker");
        Self {
            media,
            audio,
            meters: Mutex::new(MeterState::new()),
            project: Mutex::new(Project::default()),
            caption_layers: Mutex::new(Vec::new()),
            blend_preview: Mutex::new(None),
            decoders: Mutex::new(HashMap::new()),
            renderer: Mutex::new(None),
            index_tx: Mutex::new(index_tx),
            sync_lock: Mutex::new(()),
            scopes_enabled: AtomicBool::new(false),
            latest_scopes: Mutex::new(None),
            last_scope_at: Mutex::new(None),
        }
    }

    pub fn import_file(&self, path: &Path, existing_id: Option<Uuid>) -> Result<MediaAsset, String> {
        let asset = self.media.import_file(path, existing_id)?;
        // 视频 scrub 缓存改走单线程队列，打开大工程时不再瞬间拉起上百条解码线程。
        if asset.kind == editroom_core::MediaKind::Video {
            let _ = self.index_tx.lock().send(asset.id);
        }
        Ok(asset)
    }

    /// Re-syncs audio mix, scrubber buffer, duration, and active project snapshot after any edit.
    pub fn sync_project(&self, project: &Project) {
        let _guard = self.sync_lock.lock();
        for c in &project.clips {
            if c.kind == ClipKind::Audio && c.plays_backwards() {
                if let Some(aid) = c.asset_id {
                    self.media.prepare_reversed_audio(aid);
                }
            }
        }
        *self.project.lock() = project.clone();
        self.audio.set_duration(project.duration().max(0.05));
        self.audio.set_loop_range(project.in_point, project.out_point);
        self.audio.load_project_mix(project, &self.media);
        self.set_caption_layers(rebuild_caption_layers(project));
    }

    /// 拖动滑杆时只更新预览用工程快照，不重混整段音频、不重绘 scrubber。
    pub fn sync_project_live(&self, project: &Project) {
        let _guard = self.sync_lock.lock();
        *self.project.lock() = project.clone();
        self.audio.set_duration(project.duration().max(0.05));
        self.audio.set_loop_range(project.in_point, project.out_point);
        self.set_caption_layers(rebuild_caption_layers(project));
    }

    pub fn set_caption_layers(&self, layers: Vec<CaptionLayer>) {
        *self.caption_layers.lock() = layers;
    }

    /// Sets or clears a live hovered blend-mode preview in the Inspector without mutating undo history (`6451a9d`).
    pub fn set_blend_preview(&self, preview: Option<(Uuid, BlendMode)>) {
        *self.blend_preview.lock() = preview;
    }

    /// Flushes cached video decoder state after releasing a trim during playback (`2b4a00f`, `9dc3204`)
    /// so no stale pre-trim frames appear in the viewer.
    pub fn flush_decoders(&self) {
        self.decoders.lock().clear();
    }

    /// Frame-accurate timeline timestamp (`a61e0dc`).
    pub fn snap_time(&self, time_sec: f64) -> f64 {
        let p = self.project.lock();
        let dur = p.duration();
        let snapped = p.snap_frame(time_sec.max(0.0));
        if dur > 0.0 {
            snapped.min(dur)
        } else {
            snapped
        }
    }

    pub fn set_looping(&self, looping: bool) {
        let p = self.project.lock();
        self.audio.set_loop_range(p.in_point, p.out_point);
        drop(p);
        self.audio.set_looping(looping);
    }

    pub fn set_playing(&self, playing: bool) {
        let was_playing = self.audio.is_playing();
        if playing && !was_playing {
            let aligned = self.snap_time(self.audio.position_sec());
            self.audio.seek(aligned);
            PlaybackGate::begin_playback();
            self.audio.play();
        } else if !playing && was_playing {
            self.audio.pause();
            PlaybackGate::end_playback();
            let p = self.project.lock().clone();
            self.meters
                .lock()
                .update(&p, &self.media, self.audio.position_sec(), false);
        }
    }

    pub fn scrub(&self, time_sec: f64, audible: bool) {
        if self.audio.is_playing() {
            self.set_playing(false);
        }
        let snapped = self.snap_time(time_sec);
        self.audio.seek(snapped);
        if audible {
            self.audio.scrub_sound_at(snapped);
        }
    }

    pub fn seek(&self, time_sec: f64) {
        let snapped = self.snap_time(time_sec);
        self.audio.seek(snapped);
    }

    pub fn position_sec(&self) -> f64 {
        self.audio.position_sec()
    }

    pub fn is_playing(&self) -> bool {
        self.audio.is_playing()
    }

    pub fn update_and_read_meters(&self) -> MeterSnapshot {
        let p = self.project.lock().clone();
        let t = self.audio.position_sec();
        let playing = self.audio.is_playing();
        let mut m = self.meters.lock();
        m.update(&p, &self.media, t, playing);
        m.snapshot()
    }

    /// Enables or disables video scopes measurement. When disabled, clears cached traces immediately.
    pub fn set_scopes_enabled(&self, enabled: bool) {
        self.scopes_enabled.store(enabled, Ordering::Relaxed);
        if !enabled {
            *self.latest_scopes.lock() = None;
            *self.last_scope_at.lock() = None;
        }
    }

    /// Returns the latest computed 3-plane 256×256 grayscale video scopes buffer, or empty when hidden.
    pub fn latest_scopes(&self) -> Vec<u8> {
        if !self.scopes_enabled.load(Ordering::Relaxed) {
            return Vec::new();
        }
        self.latest_scopes.lock().clone().unwrap_or_default()
    }

    /// Evaluates all visible tracks & effects in `project` at timeline time `t` and renders an
    /// RGBA8 preview packet `[width_u32_le, height_u32_le, RGBA8...]` via `SceneRenderer`.
    pub fn render_project_frame(
        &self,
        t: f64,
        out_w: u32,
        out_h: u32,
        prefer_scrub_cache: bool,
    ) -> Result<Vec<u8>, String> {
        let mut project = self.project.lock().clone();
        let hdr = project.hdr == Some(true);
        if let Some((cid, mode)) = *self.blend_preview.lock() {
            if let Some(c) = project.clips.iter_mut().find(|c| c.id == cid) {
                let mut b = c.blend.unwrap_or_default();
                b.on = true;
                b.mode = mode;
                c.blend = Some(b);
            }
        }
        let captions = self.caption_layers.lock().clone();
        let mut decoders = self.decoders.lock();
        let layers = resolve_project_scene(
            &project,
            &self.media,
            &mut decoders,
            t,
            out_w,
            out_h,
            ReframeWindow::IDENTITY,
            prefer_scrub_cache,
            &captions,
        );
        drop(decoders);

        let mut rend_guard = self.renderer.lock();
        if rend_guard.is_none() {
            *rend_guard = Some(SceneRenderer::new()?);
        }
        let renderer = rend_guard.as_mut().unwrap();
        let bg = 10.0 / 255.0; // #0A0A0A
        let packet = renderer.render_packet(out_w, out_h, [bg, bg, bg, 1.0], &layers)?;

        if self.scopes_enabled.load(Ordering::Relaxed) && packet.len() >= 8 {
            let mut last_at = self.last_scope_at.lock();
            let should_compute = prefer_scrub_cache
                || last_at
                    .map(|prev| prev.elapsed() >= Duration::from_millis(66))
                    .unwrap_or(true);
            if should_compute {
                *last_at = Some(Instant::now());
                drop(last_at);
                if let Some(traces) = compute_video_scopes(&packet[8..], out_w, out_h, hdr) {
                    *self.latest_scopes.lock() = Some(traces);
                }
            }
        }

        Ok(packet)
    }

    /// Renders any `Project` (live or hidden Magic draft) at `t` as a PNG for MCP `get_frame`.
    pub fn render_snapshot_png(
        &self,
        project: &Project,
        t: f64,
        max_side: u32,
    ) -> Result<Vec<u8>, String> {
        let aspect = (project.width.max(1) as f64) / (project.height.max(1) as f64);
        let (out_w, out_h) = if aspect >= 1.0 {
            let w = (max_side & !1).max(32);
            let h = (((w as f64 / aspect).round() as u32) & !1).max(32);
            (w, h)
        } else {
            let h = (max_side & !1).max(32);
            let w = (((h as f64 * aspect).round() as u32) & !1).max(32);
            (w, h)
        };
        let captions = self.caption_layers.lock().clone();
        let mut decoders = self.decoders.lock();
        let layers = resolve_project_scene(
            project,
            &self.media,
            &mut decoders,
            t,
            out_w,
            out_h,
            ReframeWindow::IDENTITY,
            false,
            &captions,
        );
        drop(decoders);

        let mut rend_guard = self.renderer.lock();
        if rend_guard.is_none() {
            *rend_guard = Some(SceneRenderer::new()?);
        }
        let renderer = rend_guard.as_mut().unwrap();
        let rgba = renderer.render_rgba(out_w, out_h, [0.0, 0.0, 0.0, 1.0], &layers)?;
        editroom_media::encode_png_rgba(out_w, out_h, &rgba)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use editroom_core::{DragPayload, EditorState};
    use std::path::PathBuf;

    #[test]
    fn project_playback_imports_mxf_hlg_portrait_photo_reverse_freeze_and_renders() {
        let media_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/media");
        let pb = ProjectPlayback::new();

        let a_mxf = pb
            .import_file(&media_dir.join("broadcast_mpeg2_1080p25.mxf"), None)
            .expect("import mxf");
        let a_hlg = pb
            .import_file(&media_dir.join("hlg_hevc10_1080p30.mov"), None)
            .expect("import hlg");
        let a_port = pb
            .import_file(&media_dir.join("portrait_rot90_1080x1920.mov"), None)
            .expect("import portrait");
        let a_img = pb
            .import_file(&media_dir.join("photo_4032x3024.jpg"), None)
            .expect("import photo");

        let mut ed = EditorState::new("p3");
        ed.project.assets.push(a_mxf.clone());
        ed.project.assets.push(a_hlg.clone());
        ed.project.assets.push(a_port.clone());
        ed.project.assets.push(a_img.clone());

        // Place MXF at 0..3s and reverse it
        ed.playhead = 0.0;
        ed.add_at_playhead(DragPayload::Asset(a_mxf.id));
        ed.reverse_selection();

        // Place HLG at 3..7s, Portrait at 7..11s, Photo at 11..16s
        ed.playhead = 3.0;
        ed.add_at_playhead(DragPayload::Asset(a_hlg.id));
        ed.playhead = 7.0;
        ed.add_at_playhead(DragPayload::Asset(a_port.id));
        ed.playhead = 11.0;
        ed.add_at_playhead(DragPayload::Asset(a_img.id));

        // Insert a 1.5s freeze frame inside the HLG clip
        ed.playhead = 4.0;
        let hlg_clip_id = ed
            .project
            .clips
            .iter()
            .find(|c| c.asset_id == Some(a_hlg.id) && c.kind == ClipKind::Video)
            .unwrap()
            .id;
        ed.selection = [hlg_clip_id].into_iter().collect();
        assert!(ed.freeze_frame(1.5).is_some());

        pb.sync_project(&ed.project);

        // Render frames from every section (reversed MXF, HLG freeze, rotated portrait, still photo)
        for &t in &[1.0, 4.5, 9.0, 13.0] {
            let pkt = pb
                .render_project_frame(t, 640, 360, false)
                .unwrap_or_else(|e| panic!("render at t={t}: {e}"));
            assert_eq!(pkt.len(), 8 + 640 * 360 * 4);
            let non_bg = pkt[8..]
                .chunks_exact(4)
                .filter(|px| px[0] > 30 || px[1] > 30 || px[2] > 30)
                .count();
            assert!(
                non_bg > 10_000,
                "rendered frame at t={t} looked empty (non_bg={non_bg})"
            );
        }

        // Scrubbing inside MXF audio produces live meter signal
        pb.audio.seek(1.0);
        pb.set_playing(true);
        let meters = pb.update_and_read_meters();
        assert!(meters.master.level > editroom_audio::METER_FLOOR);
        pb.set_playing(false);
    }
}

fn rebuild_caption_layers(project: &Project) -> Vec<CaptionLayer> {
    let hidden = project.captions.as_ref().is_some_and(|c| c.hidden);
    if hidden {
        return Vec::new();
    }
    let style = project
        .captions
        .as_ref()
        .map(|c| c.style.clone())
        .unwrap_or_default();
    let mut blocks = Vec::new();
    for clip in &project.clips {
        if clip.captioned != Some(true) {
            continue;
        }
        let Some(aid) = clip.asset_id else { continue };
        let Some(asset) = project.asset(Some(aid)) else { continue };
        let Some(tr) = load_cached_transcript(Path::new(&asset.path)) else {
            continue;
        };
        let fixes = project
            .caption_fixes
            .as_ref()
            .and_then(|m| m.get(&aid));
        let src_start = clip.source_start;
        let src_end = clip.source_start + clip.duration * clip.speed.abs().max(0.05);
        let mut current_words: Vec<CaptionWord> = Vec::new();
        let flush = |words: &mut Vec<CaptionWord>, out: &mut Vec<CaptionBlock>| {
            if words.is_empty() {
                return;
            }
            let start = words.first().unwrap().start;
            let end = words.last().unwrap().end;
            out.push(CaptionBlock {
                clip_id: clip.id,
                asset_id: aid,
                start,
                end,
                words: std::mem::take(words),
            });
        };
        for w in &tr.words {
            if w.end <= src_start || w.start >= src_end {
                continue;
            }
            let mut text = w.text.clone();
            if let Some(list) = fixes {
                if let Some(fix) = list.iter().find(|f| (f.start - w.start).abs() < 0.04) {
                    if fix.merged == Some(true) || fix.text.is_empty() {
                        continue;
                    }
                    text = fix.text.clone();
                }
            }
            let speed = clip.speed.abs().max(0.05);
            let t0 = (clip.start + (w.start - src_start).max(0.0) / speed).min(clip.end());
            let t1 = (clip.start + (w.end - src_start).max(0.0) / speed).min(clip.end());
            if t1 <= t0 {
                continue;
            }
            if let Some(prev) = current_words.last() {
                if t0 - prev.end > 0.7 || current_words.len() >= 6 {
                    flush(&mut current_words, &mut blocks);
                }
            }
            current_words.push(CaptionWord {
                start: t0,
                end: t1,
                text,
                source: w.start,
                covers: vec![w.start],
            });
        }
        flush(&mut current_words, &mut blocks);
    }
    if blocks.is_empty() {
        return Vec::new();
    }
    build_caption_layers(&blocks, &style)
}
