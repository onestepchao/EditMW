//! Full 44-tool MCP catalog & executor (port of `MCP/MCPTools.swift` and `MCP/MediaDownload.swift`).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use editroom_analysis::{
    analyze_clip, analyze_music, analyze_scene_tags, ensure_voice_stems, load_cached_scene_tags,
    load_cached_transcript, load_note, save_note, transcribe_file, ClipSample, Transcript,
};
use editroom_audio::LoudnessResult;
use editroom_core::{
    standard_fps, AxisMove, BlendMode, CaptionAlign, Clip, ClipKind, ClipTransform, ColorGrade,
    Equalizer, EqualizerPreset, HueRange, HueSaturation, Marker, MarkerTint, MediaAsset, MediaKind,
    Project, Rgba, TextStyle, Track, TrackKind, Transition, TransitionKind, VoiceIsolation,
    ZoomMode, ZoomMove,
};
use editroom_export::{ExportCodec, ExportFormat, ExportQuality, ExportSettings, ExportShape};
use editroom_media::{is_supported_media_path, probe_media};
use editroom_render::{built_in_look_names, CubeLut};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::contact_sheet::make_contact_sheet_png;
use crate::draft::McpDraft;

pub const MCP_INSTRUCTIONS: &str = "\
EditMW (Windows port of Editroom) is a video editor. Times are in seconds. Video tracks are V1, V2, ... \
(V1 is the bottom; higher tracks cover lower ones) and audio tracks are A1, A2, .... A video with sound is \
placed as a linked pair: moving, trimming or deleting either moves both. Placing, moving or trimming a clip, \
title or solid over another on the same track overwrites what's underneath. Start with get_project and \
list_media; analyze_media finds a clip's best moments or a song's beats; look_at_media shows you a clip or \
photo, and get_frame shows you the cut; search_media finds shots by what they show or what's said. After \
looking at a clip, save what you saw with note_media; list_media gives those notes back next time. Each \
edit is shown with your own cursor and can be undone with history. auto_edit builds a whole cut on its own, \
and export delivers it to a file (vertical, square or portrait too, at a loudness target).";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCursorEvent {
    pub seq: u64,
    pub agent: String,
    pub color: String,
    pub tool: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_sec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<String>,
    pub timestamp_unix: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportStatusSummary {
    pub file: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loudness: Option<LoudnessResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_lufs: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Host application backend trait implemented by `src-tauri` (and by in-memory mocks in tests).
pub trait McpBackend: Send + Sync {
    fn title(&self) -> String;
    fn file_path(&self) -> Option<PathBuf>;
    fn project_snapshot(&self) -> (Project, f64);
    fn mutate_project(&self, f: Box<dyn FnOnce(&mut Project) + Send>) -> Result<Project, String>;
    fn undo(&self) -> Result<usize, String>;
    fn redo(&self) -> Result<usize, String>;
    fn import_files(&self, paths: &[PathBuf]) -> Result<Vec<MediaAsset>, String>;
    fn save_project(&self) -> Result<(), String>;
    /// Saves to an explicit path (Save As) or the current path when `path` is `None`.
    fn save_project_as(&self, path: Option<PathBuf>, overwrite: bool) -> Result<PathBuf, String> {
        let _ = overwrite;
        if let Some(p) = path {
            self.save_project()?;
            Ok(p)
        } else {
            self.save_project()?;
            self.file_path()
                .ok_or_else(|| "This project has never been saved; give a path.".into())
        }
    }
    /// Starts an empty project (in the front tab if blank, else a new tab), optionally saving to `save_path`.
    fn new_project(&self, _save_path: Option<PathBuf>, _overwrite: bool) -> Result<(String, Option<PathBuf>), String> {
        Err("new_project is not supported in this host.".into())
    }
    /// Opens an existing `.room` project (bringing its tab to the front if already open).
    /// Returns `(title, missing_media_names)`.
    fn open_project(&self, _path: PathBuf) -> Result<(String, Vec<String>), String> {
        Err("open_project is not supported in this host.".into())
    }
    /// Identifies the active project `(tab_slot, projects_loaded)` to prevent background AI edits
    /// from mutating the wrong project after the user switches tabs (`57d7453`).
    fn tab_identity(&self) -> (String, u64) {
        (String::new(), 0)
    }
    fn playback_control(&self, action: &str, time_sec: Option<f64>) -> Result<(f64, bool), String>;
    fn render_frame_png(
        &self,
        project: &Project,
        time_sec: f64,
        max_side: u32,
    ) -> Result<Vec<u8>, String>;
    fn start_export(&self, settings: ExportSettings, output_path: PathBuf) -> Result<String, String>;
    fn export_status(&self) -> Vec<ExportStatusSummary>;
    fn auto_edit(&self) -> Result<Project, String>;
    fn prepare_reversed_audio(&self, _asset_id: Uuid) {}
    fn record_cursor(&self, _event: AgentCursorEvent) {}
}

pub fn agent_color_hex(name: &str) -> String {
    match name {
        "Claude" => "#D97757".into(),
        "Codex" | "ChatGPT" => "#10A37F".into(),
        "Antigravity" | "Gemini" => "#4285F4".into(),
        "Local" => "#8B5CF6".into(),
        _ => "#3B82F6".into(),
    }
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn rgba_hex(c: Rgba) -> String {
    format!(
        "#{:02X}{:02X}{:02X}",
        (c.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.b.clamp(0.0, 1.0) * 255.0).round() as u8
    )
}

fn parse_hex_color(v: Option<&Value>) -> Result<Option<Rgba>, String> {
    let Some(s) = v.and_then(|x| x.as_str()).map(str::trim) else {
        return Ok(None);
    };
    let h = s.strip_prefix('#').unwrap_or(s);
    if h.len() != 6 {
        return Err("Colors are hex, like #FF4A1C.".into());
    }
    let n = u32::from_str_radix(h, 16).map_err(|_| "Colors are hex, like #FF4A1C.".to_string())?;
    Ok(Some(Rgba {
        r: ((n >> 16) & 255) as f64 / 255.0,
        g: ((n >> 8) & 255) as f64 / 255.0,
        b: (n & 255) as f64 / 255.0,
        a: 1.0,
    }))
}

fn arg_f64(args: &Value, key: &str) -> Option<f64> {
    args.get(key).and_then(|v| v.as_f64().or_else(|| v.as_i64().map(|i| i as f64)))
}

fn req_f64(args: &Value, key: &str) -> Result<f64, String> {
    arg_f64(args, key).ok_or_else(|| format!("{key} is needed, in seconds."))
}

fn arg_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(|v| v.as_str())
}

fn arg_bool(args: &Value, key: &str) -> Option<bool> {
    args.get(key).and_then(|v| v.as_bool())
}

fn track_name(id: Uuid, p: &Project) -> String {
    if let Some(i) = p.track_index(id, TrackKind::Video) {
        return format!("V{}", i + 1);
    }
    if let Some(i) = p.track_index(id, TrackKind::Audio) {
        return format!("A{}", i + 1);
    }
    "?".into()
}

fn resolve_track(name: &str, p: &Project, kind: TrackKind) -> Result<Uuid, String> {
    let n = name.trim().to_uppercase();
    let prefix = match kind {
        TrackKind::Video => 'V',
        TrackKind::Audio => 'A',
    };
    let Some(rest) = n.strip_prefix(prefix) else {
        return Err(format!(
            "{name} isn't a {} track.",
            if kind == TrackKind::Video { "video (V1, V2...)" } else { "audio (A1, A2...)" }
        ));
    };
    let idx: usize = rest
        .parse()
        .ok()
        .filter(|&i| i >= 1)
        .ok_or_else(|| format!("Invalid track {name}."))?;
    let tracks = p.tracks(kind);
    if idx > tracks.len() {
        return Err(format!(
            "There's no {n}; there are {}. add_track adds one.",
            tracks.len()
        ));
    }
    if tracks[idx - 1].locked {
        return Err(format!("{n} is locked."));
    }
    Ok(tracks[idx - 1].id)
}

fn resolve_asset<'a>(args: &Value, p: &'a Project) -> Result<&'a MediaAsset, String> {
    let s = arg_str(args, "asset_id").ok_or_else(|| "asset_id is needed (see list_media).".to_string())?;
    let up = s.to_uppercase();
    p.assets
        .iter()
        .find(|a| a.id.to_string().to_uppercase() == up || a.name.eq_ignore_ascii_case(s))
        .ok_or_else(|| format!("No library item with id {s}. list_media has them."))
}

fn resolve_clip<'a>(args: &Value, p: &'a Project) -> Result<&'a Clip, String> {
    let s = arg_str(args, "clip_id").ok_or_else(|| "clip_id is needed (see get_project).".to_string())?;
    let id = Uuid::parse_str(s).map_err(|_| format!("Invalid clip_id {s}."))?;
    let c = p
        .clip(id)
        .ok_or_else(|| format!("No clip with id {s}. get_project has them."))?;
    if p.is_locked(c.track_id) {
        return Err("That clip is on a locked track.".into());
    }
    Ok(c)
}

fn clip_json(c: &Clip, p: &Project) -> Value {
    let mut d = serde_json::Map::new();
    d.insert("id".into(), json!(c.id.to_string().to_uppercase()));
    d.insert("name".into(), json!(p.clip_name(c)));
    d.insert("kind".into(), json!(c.kind));
    d.insert("track".into(), json!(track_name(c.track_id, p)));
    d.insert("start".into(), json!(round3(c.start)));
    d.insert("end".into(), json!(round3(c.end())));
    d.insert("duration".into(), json!(round3(c.duration)));
    if c.kind.uses_source() {
        d.insert("source_start".into(), json!(round3(c.source_start)));
        d.insert(
            "asset_id".into(),
            json!(c
                .asset_id
                .map(|id| id.to_string().to_uppercase())
                .unwrap_or_default()),
        );
    }
    if (c.speed - 1.0).abs() > 1e-6 {
        d.insert("speed".into(), json!(c.speed));
    }
    if let Some(r) = c.ramp {
        d.insert(
            "speed_ramp".into(),
            json!({
                "from": round3(r.in_to),
                "to": round3(r.out_from),
                "ease_in": round3(r.in_to - r.in_from),
                "ease_out": round3(r.out_to - r.out_from),
                "start_speed": r.start_speed,
                "end_speed": r.end_speed,
            }),
        );
    }
    if c.plays_backwards() {
        d.insert("reversed".into(), json!(true));
    }
    if c.is_freeze() {
        d.insert("freeze_frame".into(), json!(true));
    }
    if let Some(link) = c.link_id {
        if let Some(other) = p.clips.iter().find(|o| o.link_id == Some(link) && o.id != c.id) {
            d.insert("linked_to".into(), json!(other.id.to_string().to_uppercase()));
        }
    }
    if c.kind == ClipKind::Audio || c.gain_db.abs() > 1e-6 {
        d.insert("gain_db".into(), json!(round3(c.gain_db)));
    }
    if c.fade_in > 0.0 {
        d.insert("fade_in".into(), json!(round3(c.fade_in)));
    }
    if c.fade_out > 0.0 {
        d.insert("fade_out".into(), json!(round3(c.fade_out)));
    }
    if let Some(t) = c.transition_in {
        d.insert(
            "transition_in".into(),
            json!({ "kind": t.kind, "duration": round3(t.duration) }),
        );
    }
    if c.kind == ClipKind::Text {
        d.insert("text".into(), json!(c.text.string));
        d.insert(
            "style".into(),
            json!({
                "font": if c.text.font_name.is_empty() { "System" } else { &c.text.font_name },
                "size": round3(c.text.size),
                "bold": c.text.bold,
                "color": rgba_hex(c.text.color),
                "x": round3(c.text.x),
                "y": round3(c.text.y),
            }),
        );
    }
    if c.kind == ClipKind::Solid {
        d.insert("color".into(), json!(rgba_hex(c.color)));
    }
    if let Some(tf) = c.transform {
        if !tf.is_identity() {
            d.insert(
                "transform".into(),
                json!({ "scale": round3(tf.scale), "x": round3(tf.x), "y": round3(tf.y) }),
            );
        }
    }
    if let Some(m) = c.mask {
        d.insert(
            "mask".into(),
            json!({
                "on": m.on, "x": round3(m.x), "y": round3(m.y),
                "width": round3(m.width), "height": round3(m.height),
                "feather": round3(m.feather), "corners": round3(m.corners),
                "shadow": round3(m.shadow.unwrap_or(0.0)),
            }),
        );
    }
    if let Some(k) = c.green_screen {
        d.insert(
            "green_screen".into(),
            json!({
                "on": k.on,
                "screen": if k.blue { "blue" } else { "green" },
                "threshold": round3(k.threshold),
                "feather": round3(k.feather),
            }),
        );
    }
    if let Some(vi) = c.voice_isolation {
        d.insert(
            "voice_isolation".into(),
            json!({ "on": vi.on, "amount": round3(vi.amount) }),
        );
    }
    if let Some(eq) = c.eq {
        let mut ed = serde_json::Map::new();
        ed.insert("on".into(), json!(eq.on));
        ed.insert("cut_rumble".into(), json!(eq.cut_rumble));
        ed.insert("bass".into(), json!(round3(eq.bass)));
        ed.insert("mid".into(), json!(round3(eq.mid)));
        ed.insert("treble".into(), json!(round3(eq.treble)));
        if let Some(pr) = eq.preset() {
            ed.insert("preset".into(), json!(pr.key()));
        }
        d.insert("eq".into(), Value::Object(ed));
    }
    if let Some(gr) = c.grain {
        d.insert(
            "grain".into(),
            json!({
                "on": gr.on,
                "amount": round3(gr.amount),
                "size": round3(gr.size),
                "roughness": round3(gr.roughness),
                "chroma": round3(gr.colour()),
            }),
        );
    }
    if let Some(bl) = c.blend {
        d.insert(
            "blend".into(),
            json!({
                "on": bl.on,
                "mode": bl.mode.key(),
                "opacity": round3(bl.opacity),
            }),
        );
    }
    if let Some(g) = &c.grade {
        let mut gd = serde_json::Map::new();
        if let Some(lk) = &g.look {
            gd.insert("look".into(), json!(lk));
        }
        if g.look_is_log == Some(true) {
            gd.insert("look_is_log".into(), json!(true));
        }
        if (g.look_intensity - 1.0).abs() > 1e-6 {
            gd.insert("look_intensity".into(), json!(round3(g.look_intensity)));
        }
        if g.off {
            gd.insert("enabled".into(), json!(false));
        }
        for (k, v) in [
            ("exposure", g.exposure),
            ("contrast", g.contrast),
            ("saturation", g.saturation),
            ("temperature", g.temperature),
            ("tint", g.tint),
            ("shadows_level", g.shadows_level),
            ("midtones_level", g.midtones_level),
            ("highlights_level", g.highlights_level),
        ] {
            if v.abs() > 1e-6 {
                gd.insert(k.into(), json!(round3(v)));
            }
        }
        d.insert("grade".into(), Value::Object(gd));
    }
    Value::Object(d)
}

fn clips_json(ids: &[Uuid], p: &Project) -> Value {
    let arr: Vec<Value> = ids
        .iter()
        .filter_map(|id| p.clip(*id))
        .map(|c| clip_json(c, p))
        .collect();
    Value::Array(arr)
}

/// Reports clips that were shortened, split, or removed by an overwrite edit (`a0f9e9d`).
fn compute_overwrote(before: &Project, after: &Project, kept: &HashSet<Uuid>) -> Vec<Value> {
    let mut out = Vec::new();
    for orig in &before.clips {
        if kept.contains(&orig.id) {
            continue;
        }
        match after.clip(orig.id) {
            None => {
                out.push(json!({
                    "id": orig.id.to_string().to_uppercase(),
                    "name": before.clip_name(orig),
                    "track": track_name(orig.track_id, before),
                    "was": [round3(orig.start), round3(orig.end())],
                    "removed": true,
                }));
            }
            Some(now) => {
                if (now.start - orig.start).abs() > 1e-4 || (now.end() - orig.end()).abs() > 1e-4 {
                    out.push(json!({
                        "id": orig.id.to_string().to_uppercase(),
                        "name": before.clip_name(orig),
                        "track": track_name(orig.track_id, before),
                        "was": [round3(orig.start), round3(orig.end())],
                        "now": [round3(now.start), round3(now.end())],
                    }));
                }
            }
        }
    }
    out
}

fn caption_style_json(s: &editroom_core::CaptionStyle) -> Value {
    let mut d = serde_json::Map::new();
    d.insert("size".into(), json!(round3(s.size)));
    d.insert("position".into(), json!(round3(s.y)));
    d.insert("x".into(), json!(round3(s.across())));
    d.insert("align".into(), json!(s.alignment().as_str()));
    d.insert("highlight".into(), json!(s.highlight));
    d.insert("reveal".into(), json!(s.reveals()));
    d.insert("text_color".into(), json!(rgba_hex(s.text_color)));
    d.insert("highlight_color".into(), json!(rgba_hex(s.highlight_color)));
    d.insert("outline".into(), json!(s.outline));
    d.insert("outline_color".into(), json!(rgba_hex(s.outline_color)));
    if let Some(f) = &s.font_name {
        d.insert("font".into(), json!(f));
    }
    d.insert("bold".into(), json!(s.is_bold()));
    if let Some(tr) = s.tracking {
        d.insert("tracking".into(), json!(round3(tr)));
    }
    if let Some(sh) = s.shadow {
        d.insert(
            "shadow".into(),
            json!({
                "on": sh.on,
                "color": rgba_hex(sh.color),
                "opacity": round3(sh.opacity),
                "blur": round3(sh.blur),
                "distance": round3(sh.distance),
            }),
        );
    }
    Value::Object(d)
}

fn asset_json(a: &MediaAsset) -> Value {
    let mut d = serde_json::Map::new();
    d.insert("id".into(), json!(a.id.to_string().to_uppercase()));
    d.insert("name".into(), json!(a.name));
    d.insert("kind".into(), json!(a.kind));
    d.insert("path".into(), json!(a.path));
    if a.kind != MediaKind::Image {
        d.insert("duration".into(), json!(round3(a.duration)));
    }
    if a.kind != MediaKind::Audio {
        d.insert("width".into(), json!(a.width));
        d.insert("height".into(), json!(a.height));
    }
    if a.kind == MediaKind::Video {
        d.insert("fps".into(), json!(round3(a.fps)));
        d.insert("has_audio".into(), json!(a.has_audio));
    }
    let path = Path::new(a.effective_path());
    if let Some(tags) = load_cached_scene_tags(path) {
        let top = tags.top(8);
        if !top.is_empty() {
            d.insert("shows".into(), json!(top));
        }
    }
    if let Some(note) = load_note(path) {
        d.insert("notes".into(), json!(note.text));
    }
    if let Some(tr) = load_cached_transcript(path) {
        d.insert("speech".into(), json!(!tr.is_empty()));
        if !tr.is_empty() {
            let txt = tr.text();
            let preview: String = txt.chars().take(120).collect();
            d.insert("says".into(), json!(preview));
        }
    }
    Value::Object(d)
}

pub fn project_json(p: &Project, title: &str, playhead: f64) -> Value {
    let mut tracks = Vec::new();
    for (i, t) in p.video_tracks.iter().enumerate().rev() {
        let mut obj = json!({
            "name": format!("V{}", i + 1),
            "kind": "video",
            "hidden": t.hidden,
            "locked": t.locked,
        });
        if let Some(lbl) = &t.name {
            if !lbl.is_empty() {
                obj["label"] = json!(lbl);
            }
        }
        tracks.push(obj);
    }
    for (i, t) in p.audio_tracks.iter().enumerate() {
        let mut obj = json!({
            "name": format!("A{}", i + 1),
            "kind": "audio",
            "muted": t.muted,
            "solo": t.solo,
            "locked": t.locked,
            "gain_db": round3(t.gain_db),
        });
        if let Some(lbl) = &t.name {
            if !lbl.is_empty() {
                obj["label"] = json!(lbl);
            }
        }
        tracks.push(obj);
    }

    let mut sorted_clips = p.clips.clone();
    sorted_clips.sort_by(|a, b| {
        (track_name(a.track_id, p), a.start.to_bits())
            .cmp(&(track_name(b.track_id, p), b.start.to_bits()))
    });
    let clips: Vec<Value> = sorted_clips.iter().map(|c| clip_json(c, p)).collect();
    let markers: Vec<Value> = p
        .marker_list()
        .into_iter()
        .map(|m| {
            json!({
                "id": m.id.to_string().to_uppercase(),
                "time": round3(m.time),
                "name": m.name,
                "color": m.tint,
            })
        })
        .collect();
    let in_out = p
        .play_range()
        .map(|(a, b)| json!({ "in": round3(a), "out": round3(b) }))
        .unwrap_or(Value::Null);
    let captions = p
        .captions
        .as_ref()
        .map(|c| {
            json!({
                "hidden": c.hidden,
                "size": c.style.size,
                "position": c.style.y,
                "highlight": c.style.highlight,
                "clip_ids": p.captioned_clips().into_iter().map(|cl| cl.id.to_string().to_uppercase()).collect::<Vec<_>>(),
            })
        })
        .unwrap_or(Value::Null);

    json!({
        "name": title,
        "sequence": {
            "width": p.width,
            "height": p.height,
            "fps": p.fps,
            "hdr": p.is_hdr(),
            "duration": round3(p.duration()),
        },
        "playhead": round3(playhead),
        "tracks": tracks,
        "clips": clips,
        "markers": markers,
        "in_out": in_out,
        "captions": captions,
    })
}

fn tool_def(
    name: &str,
    title: &str,
    description: &str,
    props: Value,
    required: &[&str],
    read_only: bool,
) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": props,
            "required": required,
        },
        "annotations": {
            "readOnlyHint": read_only,
            "destructiveHint": false,
            "openWorldHint": false,
        }
    })
}

fn s_prop(desc: &str) -> Value {
    json!({ "type": "string", "description": desc })
}
fn n_prop(desc: &str) -> Value {
    json!({ "type": "number", "description": desc })
}
fn b_prop(desc: &str) -> Value {
    json!({ "type": "boolean", "description": desc })
}
fn i_prop(desc: &str) -> Value {
    json!({ "type": "integer", "description": desc })
}

/// Complete 47-tool MCP schema list (1:1 parity with upstream `MCPTools.swift` v1.3.12 / main).
pub fn tool_definitions() -> Vec<Value> {
    vec![
        tool_def("get_project", "Get project", "The sequence (size, frame rate, length), tracks, and every clip with its id, track, times, source, grade, sound and transition.", json!({}), &[], true),
        tool_def("list_media", "List media", "Everything in the library: id, name, kind (video, audio, image), length, size, frame rate, what it shows, speech info, and saved notes.", json!({}), &[], true),
        tool_def("import_media", "Import media", "Adds files to the library (and reloads any previously offline files that are back on disk).", json!({ "paths": { "type": "array", "items": { "type": "string" }, "description": "Absolute file paths." } }), &["paths"], false),
        tool_def("download_media", "Download media", "Downloads one royalty-free audio file via https and adds it to the library.", json!({ "url": s_prop("https link to audio file"), "name": s_prop("Track name"), "source_page": s_prop("Source URL"), "licence": s_prop("Licence terms") }), &["url", "source_page", "licence"], false),
        tool_def("analyze_media", "Analyze media", "For video/photo: best moments scored for focus, exposure, color and steadiness. For audio: BPM, beats, and bar starts.", json!({ "asset_id": s_prop("Library item id"), "moment_length": n_prop("Moment length in seconds (default 2)") }), &["asset_id"], true),
        tool_def("get_transcript", "Get transcript", "Speech transcript with sentences, pauses, and optional word timings.", json!({ "asset_id": s_prop("Library item id"), "words": b_prop("Include word-level timings") }), &["asset_id"], true),
        tool_def("look_at_media", "Look at media", "Returns a photo or video contact sheet grid marked with timestamps.", json!({ "asset_id": s_prop("Library item id"), "frames": i_prop("Number of frames (default 6, max 12)"), "times": { "type": "array", "items": { "type": "number" }, "description": "Explicit timestamps in seconds" } }), &["asset_id"], true),
        tool_def("note_media", "Note what's in media", "Saves notes about a library item for future list_media calls.", json!({ "asset_id": s_prop("Library item id"), "notes": s_prop("Description with timestamps") }), &["asset_id", "notes"], false),
        tool_def("get_frame", "Get frame", "Renders the timeline cut at a time (default: playhead) as PNG.", json!({ "time": n_prop("Timeline seconds") }), &[], true),
        tool_def("add_clip", "Add clip", "Places a library item on the timeline. A video with sound brings its linked audio on an audio track that's free there (creating a new track if none is free). Reports any overwritten clips.", json!({ "asset_id": s_prop("Library item id"), "start": n_prop("Timeline start"), "track": s_prop("V1, V2... or A1, A2..."), "source_start": n_prop("Source offset"), "duration": n_prop("Clip duration") }), &["asset_id"], false),
        tool_def("add_title", "Add title", "Adds a text title clip. Reports any overwritten clips.", json!({ "text": s_prop("Title text"), "start": n_prop("Start time"), "duration": n_prop("Duration (default 3)"), "track": s_prop("Video track") }), &["text"], false),
        tool_def("move_clip", "Move clip", "Moves a clip (and linked partner) in time and optionally to another track. Reports any overwritten clips.", json!({ "clip_id": s_prop("Clip id"), "start": n_prop("New start"), "track": s_prop("Optional new track") }), &["clip_id", "start"], false),
        tool_def("trim_clip", "Trim clip", "Trims a clip's start and/or end edge (and linked partner). Reports any overwritten clips.", json!({ "clip_id": s_prop("Clip id"), "start": n_prop("New start"), "end": n_prop("New end") }), &["clip_id"], false),
        tool_def("set_speed", "Set speed", "Changes playback speed (0.05..100) of a clip and its linked sound.", json!({ "clip_id": s_prop("Clip id"), "speed": n_prop("Speed multiplier") }), &["clip_id", "speed"], false),
        tool_def("set_speed_ramp", "Set speed ramp", "Applies or removes a variable speed ramp over source time.", json!({ "clip_id": s_prop("Clip id"), "speed": n_prop("Target speed"), "from": n_prop("Source time start"), "to": n_prop("Source time end"), "ease": n_prop("Ease seconds"), "around": n_prop("Speed outside ramp"), "remove": b_prop("Remove ramp") }), &["clip_id"], false),
        tool_def("set_captions", "Set captions", "Enables, styles (font, size, bold, tracking, colors, outline, shadow, align, x, position, highlight, reveal), or removes timed captions on clips.", json!({ "clip_ids": { "type": "array", "items": { "type": "string" } }, "remove": b_prop("Remove captions"), "font": s_prop("Font family or 'system'"), "bold": b_prop("Bold face"), "size": n_prop("Font size 28..400"), "tracking": n_prop("Letter spacing -50..100"), "align": { "type": "string", "enum": ["left", "center", "right"] }, "x": n_prop("Horizontal position 0..1"), "position": n_prop("Vertical position 0.05..0.95"), "highlight": b_prop("Highlight active word"), "reveal": b_prop("Reveal words as said"), "text_color": s_prop("Hex color"), "highlight_color": s_prop("Hex color"), "outline": b_prop("Outline on/off"), "outline_color": s_prop("Hex color"), "shadow": { "type": "object" }, "hidden": b_prop("Hide captions") }), &[], false),
        tool_def("split_clip", "Split clip", "Splits a clip (and linked clip) at timeline time `at`.", json!({ "clip_id": s_prop("Clip id"), "at": n_prop("Split time") }), &["clip_id", "at"], false),
        tool_def("delete_clips", "Delete clips", "Deletes clips (and linked partners). With ripple, closes the gap on those clips' tracks only; use remove_range to cut a time span across all tracks.", json!({ "clip_ids": { "type": "array", "items": { "type": "string" } }, "ripple": b_prop("Close gap on those clips' own tracks") }), &["clip_ids"], false),
        tool_def("remove_range", "Remove a stretch of time", "Removes [start, end] from the sequence and closes the gap across every unlocked track (or only the given tracks), keeping everything after it in sync.", json!({ "start": n_prop("Range start in seconds"), "end": n_prop("Range end in seconds"), "tracks": { "type": "array", "items": { "type": "string" }, "description": "Optional track names (V1, A1...). Defaults to all unlocked tracks." } }), &["start", "end"], false),
        tool_def("set_grade", "Grade", "Sets Color Grade (look, .cube LUT, look_is_log, exposure, contrast, saturation, temp, tint, levels, enabled).", json!({ "clip_ids": { "type": "array", "items": { "type": "string" } }, "look": s_prop("Built-in look, .cube path, or none"), "look_intensity": n_prop("0..1"), "look_is_log": b_prop("True if .cube LUT expects raw Apple Log"), "exposure": n_prop("-2..2"), "contrast": n_prop("-50..50"), "saturation": n_prop("-100..100"), "temperature": n_prop("-50..50"), "tint": n_prop("-50..50"), "shadows_level": n_prop("-100..100"), "midtones_level": n_prop("-100..100"), "highlights_level": n_prop("-100..100"), "enabled": b_prop("Enable or bypass grade") }), &["clip_ids"], false),
        tool_def("list_looks", "List looks", "Returns built-in color looks for set_grade.", json!({}), &[], true),
        tool_def("set_audio", "Set level and fades", "Sets clip gain_db (-60..12), fade_in, and/or fade_out.", json!({ "clip_id": s_prop("Clip id"), "gain_db": n_prop("Gain in dB"), "fade_in": n_prop("Fade in sec"), "fade_out": n_prop("Fade out sec") }), &["clip_id"], false),
        tool_def("set_transition", "Set transition", "Sets dissolve, dipToBlack, wipe, or none transition on a cut.", json!({ "clip_id": s_prop("Second clip id"), "kind": { "type": "string", "enum": ["dissolve", "dipToBlack", "wipe", "none"] }, "duration": n_prop("Duration sec (default 0.5)") }), &["clip_id", "kind"], false),
        tool_def("add_track", "Add track", "Adds an empty video or audio track.", json!({ "kind": { "type": "string", "enum": ["video", "audio"] } }), &["kind"], false),
        tool_def("set_sequence", "Set sequence", "Sets sequence width, height, fps, and HDR mode.", json!({ "width": i_prop("Width"), "height": i_prop("Height"), "fps": n_prop("Frame rate"), "hdr": b_prop("HDR HLG mode") }), &[], false),
        tool_def("playback", "Playback", "Play, pause, or seek the playhead.", json!({ "action": { "type": "string", "enum": ["play", "pause", "seek"] }, "time": n_prop("Seek seconds") }), &["action"], false),
        tool_def("history", "Undo or redo", "Undoes or redoes the last change.", json!({ "action": { "type": "string", "enum": ["undo", "redo"] } }), &["action"], false),
        tool_def("auto_edit", "Auto edit", "Builds a complete beat-synced cut from the media library.", json!({}), &[], false),
        tool_def("new_project", "New project", "Starts an empty project in a tab of its own (or reuses the front tab if empty). Optionally saves it to `path` straight away.", json!({ "path": s_prop("Optional .room file path to save right away"), "overwrite": b_prop("Overwrite existing file at path") }), &[], false),
        tool_def("open_project", "Open project", "Opens an EditMW / Editroom `.room` project in a tab (or focuses it if already open) and reports any missing media.", json!({ "path": s_prop("Absolute path to .room or .cutplay file") }), &["path"], false),
        tool_def("save_project", "Save project", "Saves the current project to its file, or to a new `.room` file when `path` is given.", json!({ "path": s_prop("Optional destination .room file path"), "overwrite": b_prop("Allow overwriting an existing file at path") }), &[], false),
        tool_def("export", "Export", "Exports the timeline to MP4 or WAV with optional crop, loudness target, and range.", json!({ "name": s_prop("Output filename"), "format": { "type": "string", "enum": ["video", "audio"] }, "shape": { "type": "string", "enum": ["original", "vertical", "square", "portrait"] }, "height": i_prop("Output height"), "codec": { "type": "string", "enum": ["h264", "hevc"] }, "quality": { "type": "string", "enum": ["high", "web"] }, "include_audio": b_prop("Include audio"), "loudness": n_prop("LUFS target"), "range_only": b_prop("Export in/out only"), "reframe_x": n_prop("0..1"), "reframe_y": n_prop("0..1"), "wait": b_prop("Wait for completion") }), &[], false),
        tool_def("export_status", "Export status", "Lists current and recent export jobs.", json!({}), &[], true),
        tool_def("search_media", "Search media", "Searches media library by visual tags (`shows`) and/or spoken transcript (`said`).", json!({ "shows": s_prop("Visual keywords"), "said": s_prop("Spoken words") }), &[], true),
        tool_def("set_marker", "Set marker", "Adds or edits a timeline marker.", json!({ "marker_id": s_prop("Existing marker id"), "time": n_prop("Marker time"), "name": s_prop("Label"), "color": s_prop("white, yellow, green, blue, purple, red") }), &[], false),
        tool_def("delete_markers", "Delete markers", "Deletes markers by id or all markers.", json!({ "marker_ids": { "type": "array", "items": { "type": "string" } }, "all": b_prop("Delete all markers") }), &[], false),
        tool_def("set_in_out", "Set in and out", "Sets or clears the timeline in/out range.", json!({ "in": n_prop("In time"), "out": n_prop("Out time"), "clear": b_prop("Clear range") }), &[], false),
        tool_def("set_effects", "Effects", "Configures hue_saturation, levels, grain, blend, mask, green_screen, voice_isolation, and equalizer (`eq`) on a clip.", json!({ "clip_id": s_prop("Clip id"), "hue_saturation": { "type": "object" }, "levels": { "type": "object" }, "grain": { "type": "object" }, "blend": { "type": "object" }, "mask": { "type": "object" }, "green_screen": { "type": "object" }, "voice_isolation": { "type": "object" }, "eq": { "description": "Equalizer preset name or { on, preset, cut_rumble, bass, mid, treble, remove }" } }), &["clip_id"], false),
        tool_def("set_transform", "Transform", "Sets scale, x/y position, focus point, and zoom/pan/tilt animations.", json!({ "clip_id": s_prop("Clip id"), "scale": n_prop("Scale"), "x": n_prop("X offset"), "y": n_prop("Y offset"), "focus_x": n_prop("0..1"), "focus_y": n_prop("0..1"), "zoom": s_prop("in, in_out, out, off"), "zoom_from": n_prop("Start scale"), "zoom_seconds": n_prop("Move duration"), "zoom_start": n_prop("Move start"), "zoom_smooth": b_prop("Eased"), "x_move": s_prop("in, in_out, out, off"), "y_move": s_prop("in, in_out, out, off"), "reset": b_prop("Reset transform") }), &["clip_id"], false),
        tool_def("set_title_style", "Title style", "Styles one or more title clips (text, font, size, bold, color, position, outline, shadow, tracking).", json!({ "clip_id": s_prop("Title clip id"), "clip_ids": { "type": "array", "items": { "type": "string" } }, "text": s_prop("Text"), "font": s_prop("Font family"), "size": n_prop("Font size"), "bold": b_prop("Bold"), "color": s_prop("Hex color"), "x": n_prop("0..1"), "y": n_prop("0..1"), "outline": b_prop("Outline on/off"), "outline_color": s_prop("Hex"), "outline_width": n_prop("Width"), "shadow": b_prop("Shadow on/off"), "shadow_color": s_prop("Hex"), "shadow_opacity": n_prop("0..1"), "shadow_blur": n_prop("Blur"), "shadow_distance": n_prop("Distance"), "shadow_angle": n_prop("Angle"), "tracking": n_prop("Letter spacing") }), &[], false),
        tool_def("freeze_frame", "Freeze frame", "Splits a video clip and inserts a held freeze frame.", json!({ "clip_id": s_prop("Video clip id"), "at": n_prop("Split time"), "seconds": n_prop("Hold length (default 2)") }), &["clip_id"], false),
        tool_def("reverse_clip", "Reverse clip", "Toggles backwards playback on a clip and its linked audio.", json!({ "clip_id": s_prop("Clip id") }), &["clip_id"], false),
        tool_def("detach_audio", "Detach audio", "Unlinks a video clip from its audio partner.", json!({ "clip_id": s_prop("Clip id") }), &["clip_id"], false),
        tool_def("duplicate_clip", "Duplicate clip", "Copies a clip (and linked partner) to another start time. Reports any overwritten clips.", json!({ "clip_id": s_prop("Clip id"), "start": n_prop("Target start") }), &["clip_id"], false),
        tool_def("set_track", "Set track", "Changes a track's label, hidden, muted, solo, locked, or gain_db.", json!({ "track": s_prop("V1, A1..."), "label": s_prop("Track label"), "hidden": b_prop("Hide video track"), "muted": b_prop("Mute audio"), "solo": b_prop("Solo audio"), "locked": b_prop("Lock track"), "gain_db": n_prop("Audio track gain") }), &["track"], false),
        tool_def("add_solid", "Add solid", "Adds a solid color clip. Reports any overwritten clips.", json!({ "color": s_prop("Hex color"), "start": n_prop("Start"), "duration": n_prop("Duration"), "track": s_prop("Video track") }), &[], false),
        tool_def("set_solid_color", "Solid color", "Changes a solid clip's color.", json!({ "clip_id": s_prop("Solid clip id"), "color": s_prop("Hex color") }), &["clip_id", "color"], false),
    ]
}

fn text_content(s: impl Into<String>) -> Vec<Value> {
    vec![json!({ "type": "text", "text": s.into() })]
}

fn json_content(v: &Value) -> Vec<Value> {
    text_content(serde_json::to_string_pretty(v).unwrap_or_else(|_| "{}".into()))
}

fn emit_cursor(
    backend: &dyn McpBackend,
    who: &str,
    tool: &str,
    label: &str,
    clip_id: Option<Uuid>,
    time_sec: Option<f64>,
    track: Option<String>,
) {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    backend.record_cursor(AgentCursorEvent {
        seq: 0,
        agent: who.to_string(),
        color: agent_color_hex(who),
        tool: tool.to_string(),
        label: label.to_string(),
        clip_id: clip_id.map(|u| u.to_string().to_uppercase()),
        time_sec,
        track,
        timestamp_unix: ts,
    });
}

fn apply_mutation<F>(
    backend: &dyn McpBackend,
    draft: Option<&Arc<Mutex<McpDraft>>>,
    who: &str,
    tool: &str,
    label: &str,
    clip_id: Option<Uuid>,
    time_sec: Option<f64>,
    track: Option<String>,
    f: F,
) -> Result<Project, String>
where
    F: FnOnce(&mut Project) + Send + 'static,
{
    if let Some(d) = draft {
        let mut guard = d.lock();
        guard.mutate(tool, label, clip_id, time_sec, track, f);
        Ok(guard.project.clone())
    } else {
        let proj = backend.mutate_project(Box::new(f))?;
        emit_cursor(backend, who, tool, label, clip_id, time_sec, track);
        Ok(proj)
    }
}

fn current_project(
    backend: &dyn McpBackend,
    draft: Option<&Arc<Mutex<McpDraft>>>,
) -> (Project, f64) {
    if let Some(d) = draft {
        let g = d.lock();
        (g.project.clone(), g.playhead)
    } else {
        backend.project_snapshot()
    }
}

fn score_samples(all: &[ClipSample]) -> impl Fn(&ClipSample) -> f64 {
    let mut sharp: Vec<f64> = all.iter().map(|s| s.sharpness.ln_1p()).collect();
    let mut motion: Vec<f64> = all.iter().map(|s| s.motion).collect();
    let mut color: Vec<f64> = all.iter().map(|s| s.color).collect();
    let pct = |v: &mut Vec<f64>, p: f64| -> f64 {
        v.sort_by(|a, b| a.total_cmp(b));
        if v.is_empty() {
            0.0
        } else {
            let idx = ((v.len() - 1) as f64 * p).floor() as usize;
            v[idx.min(v.len() - 1)]
        }
    };
    let s10 = pct(&mut sharp, 0.1);
    let s90 = pct(&mut sharp, 0.9).max(s10 + 1e-6);
    let m90 = pct(&mut motion, 0.9).max(0.02);
    let c90 = pct(&mut color, 0.9).max(0.05);
    move |s: &ClipSample| {
        let sh = ((s.sharpness.ln_1p() - s10) / (s90 - s10)).clamp(0.0, 1.0);
        let exp = 1.0 - ((s.luma - 0.45).abs() / 0.38).min(1.0);
        let col = (s.color / c90).min(1.0);
        let mot = s.motion / m90;
        let mut q = 0.36 * sh + 0.2 * exp + 0.14 * col + 0.12;
        if s.faces > 0 {
            q += 0.16;
        }
        if mot > 1.1 {
            q -= ((mot - 1.1) * 0.3).min(0.3);
        }
        q
    }
}

fn transcript_json(t: &Transcript, a: &MediaAsset, include_words: bool) -> Value {
    if t.is_empty() {
        return json!({
            "asset_id": a.id.to_string().to_uppercase(),
            "name": a.name,
            "duration": round3(a.duration),
            "status": "no_speech",
            "note": "Nobody talks in it (or only music or noise)."
        });
    }
    let sentences: Vec<Value> = t
        .sentences(0.8)
        .into_iter()
        .map(|s| json!({ "start": round3(s.start), "end": round3(s.end), "text": s.text }))
        .collect();
    let talk = t.speech(0.45);
    let mut pauses = Vec::new();
    let mut at = 0.0;
    for (s, e) in talk {
        if s - at >= 0.5 {
            pauses.push(json!({ "start": round3(at), "end": round3(s) }));
        }
        at = e;
    }
    if a.duration - at >= 0.5 {
        pauses.push(json!({ "start": round3(at), "end": round3(a.duration) }));
    }
    let mut out = json!({
        "asset_id": a.id.to_string().to_uppercase(),
        "name": a.name,
        "duration": round3(a.duration),
        "status": "ready",
        "language": t.language,
        "sentences": sentences,
        "pauses": pauses,
    });
    if include_words {
        out["words"] = json!(t
            .words
            .iter()
            .map(|w| json!([round3(w.start), round3(w.end), w.text]))
            .collect::<Vec<_>>());
    }
    out
}

/// Executes any of the 44 MCP tools against the live backend or isolated Magic draft.
pub fn call_tool(
    name: &str,
    args: &Value,
    backend: &dyn McpBackend,
    client_name: &str,
    draft: Option<&Arc<Mutex<McpDraft>>>,
) -> Result<Vec<Value>, String> {
    if let Some(d) = draft {
        d.lock().called(name);
    }
    let (p, playhead) = current_project(backend, draft);

    match name {
        "get_project" => Ok(json_content(&project_json(&p, &backend.title(), playhead))),

        "list_media" => {
            let items: Vec<Value> = p.assets.iter().map(asset_json).collect();
            Ok(json_content(&Value::Array(items)))
        }

        "list_looks" => Ok(json_content(&json!(built_in_look_names()))),

        "import_media" => {
            if draft.is_some() {
                return Err("import_media isn't available while making a Magic edit.".into());
            }
            let raw_paths = args
                .get("paths")
                .and_then(|v| v.as_array())
                .ok_or_else(|| "paths array is required.".to_string())?;
            let paths: Vec<PathBuf> = raw_paths
                .iter()
                .filter_map(|v| v.as_str())
                .map(PathBuf::from)
                .collect();
            for path in &paths {
                if !path.exists() {
                    return Err(format!("No file at {}", path.display()));
                }
                if !is_supported_media_path(path) {
                    return Err(format!(
                        "{} is not a supported media file.",
                        path.display()
                    ));
                }
            }
            let imported = backend.import_files(&paths)?;
            emit_cursor(backend, client_name, name, "Import media", None, None, None);
            Ok(json_content(&json!({
                "imported": imported.iter().map(asset_json).collect::<Vec<_>>(),
                "failed": paths.len().saturating_sub(imported.len()),
            })))
        }

        "download_media" => {
            let link = arg_str(args, "url")
                .map(str::trim)
                .filter(|s| s.starts_with("https://"))
                .ok_or_else(|| "url is needed: an https link to an audio file.".to_string())?;
            let folder = backend
                .file_path()
                .and_then(|f| f.parent().map(|d| d.join("Downloaded Music")))
                .unwrap_or_else(|| editroom_analysis::data_subdir("Downloaded Music"));
            fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            let raw_name = arg_str(args, "name").unwrap_or("Music");
            let clean_name: String = raw_name
                .chars()
                .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { ' ' })
                .collect::<String>()
                .trim()
                .chars()
                .take(80)
                .collect();
            let base = if clean_name.is_empty() { "Music".to_string() } else { clean_name };
            let ext = ["mp3", "m4a", "aac", "wav", "flac"]
                .iter()
                .find(|&&e| link.to_lowercase().contains(&format!(".{e}")))
                .copied()
                .unwrap_or("mp3");
            let mut dest = folder.join(format!("{base}.{ext}"));
            let mut idx = 2u32;
            while dest.exists() {
                dest = folder.join(format!("{base} {idx}.{ext}"));
                idx += 1;
            }
            let status = Command::new("curl.exe")
                .args(["-fsSL", "--max-time", "120", "-A", "EditMW", "-o"])
                .arg(&dest)
                .arg(link)
                .status()
                .map_err(|e| format!("failed to run curl.exe: {e}"))?;
            if !status.success() || !dest.is_file() {
                let _ = fs::remove_file(&dest);
                return Err("Could not download audio from that URL.".into());
            }
            let probed = probe_media(&dest).map_err(|_| {
                let _ = fs::remove_file(&dest);
                "Downloaded file is not valid audio EditMW can play.".to_string()
            })?;
            if !probed.has_audio || probed.duration_sec < 1.0 {
                let _ = fs::remove_file(&dest);
                return Err("Downloaded file has no playable audio track.".into());
            }
            let note = format!(
                "{}\n  File: {link}\n  Found on: {}\n  Licence: {}\n\n",
                dest.file_name().and_then(|s| s.to_str()).unwrap_or("audio"),
                arg_str(args, "source_page").unwrap_or("not given"),
                arg_str(args, "licence").unwrap_or("not given")
            );
            let _ = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(folder.join("Sources.txt"))
                .and_then(|mut f| std::io::Write::write_all(&mut f, note.as_bytes()));
            let imported = backend.import_files(std::slice::from_ref(&dest))?;
            let asset = imported
                .into_iter()
                .next()
                .ok_or_else(|| "Downloaded audio, but could not add to library.".to_string())?;
            if let Some(d) = draft {
                d.lock().add_asset(asset.clone());
            }
            let mut added = asset_json(&asset);
            added["saved_to"] = json!(dest.to_string_lossy());
            Ok(json_content(&json!({
                "added": added,
                "note": "In the library now; add it with add_clip."
            })))
        }

        "analyze_media" => {
            let asset = resolve_asset(args, &p)?;
            let path = Path::new(asset.effective_path());
            if asset.kind == MediaKind::Audio {
                let m = analyze_music(path)?;
                let bars: Vec<f64> = (0..m.beats.len())
                    .filter(|&i| m.is_bar_start(i))
                    .take(80)
                    .map(|i| round3(m.beats[i]))
                    .collect();
                return Ok(json_content(&json!({
                    "bpm": round3(m.bpm),
                    "beat_length": round3(m.period()),
                    "beat_count": m.beats.len(),
                    "first_beat": round3(m.beats.first().copied().unwrap_or(0.0)),
                    "bar_starts": bars,
                })));
            }
            let ca = analyze_clip(path, asset.kind)?;
            let moment_len = arg_f64(args, "moment_length").unwrap_or(2.0).max(0.25);
            let scorer = score_samples(&ca.samples);
            let scores: Vec<f64> = ca.samples.iter().map(&scorer).collect();
            let limit = ca.duration.min(asset.duration.max(ca.duration));
            let len = moment_len.min(limit.max(0.25));
            let mut windows: Vec<(f64, f64, usize)> = Vec::new();
            let mut st = 0.0;
            while st + len <= limit + 1e-6 {
                let inside: Vec<usize> = ca
                    .samples
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.time >= st && s.time <= st + len)
                    .map(|(i, _)| i)
                    .collect();
                if !inside.is_empty() {
                    let vals: Vec<f64> = inside.iter().map(|&i| scores[i]).collect();
                    let avg = vals.iter().sum::<f64>() / vals.len() as f64;
                    let mn = vals.iter().copied().fold(f64::INFINITY, f64::min);
                    let faces = inside.iter().map(|&i| ca.samples[i].faces).max().unwrap_or(0);
                    windows.push((st, avg * 0.75 + mn * 0.25, faces));
                }
                st += 0.25;
            }
            windows.sort_by(|a, b| b.1.total_cmp(&a.1));
            let mut picked: Vec<(f64, f64, f64, usize)> = Vec::new();
            for (w0, sc, fc) in windows {
                if picked.len() >= 5 {
                    break;
                }
                if picked.iter().all(|&(a, b, _, _)| w0 + len <= a || w0 >= b) {
                    picked.push((w0, w0 + len, sc, fc));
                }
            }
            let mean_luma =
                ca.samples.iter().map(|s| s.luma).sum::<f64>() / ca.samples.len().max(1) as f64;
            Ok(json_content(&json!({
                "duration": round3(limit),
                "best_moments": picked.into_iter().map(|(a, b, sc, fc)| json!({
                    "start": round3(a), "end": round3(b), "score": round3(sc), "faces": fc
                })).collect::<Vec<_>>(),
                "average_brightness": round3(mean_luma),
                "has_faces": ca.samples.iter().any(|s| s.faces > 0),
            })))
        }

        "get_transcript" => {
            let asset = resolve_asset(args, &p)?;
            if asset.kind == MediaKind::Image || (asset.kind == MediaKind::Video && !asset.has_audio) {
                return Ok(json_content(&json!({
                    "asset_id": asset.id.to_string().to_uppercase(),
                    "status": "no_sound",
                    "note": format!("{} has no sound.", asset.name),
                })));
            }
            let path = Path::new(asset.effective_path());
            match transcribe_file(path, None)? {
                Some(t) => Ok(json_content(&transcript_json(
                    &t,
                    asset,
                    arg_bool(args, "words").unwrap_or(false),
                ))),
                None => Ok(json_content(&json!({
                    "asset_id": asset.id.to_string().to_uppercase(),
                    "status": "unavailable",
                    "note": "Offline whisper-cli + ggml model not installed in %APPDATA%\\EditMW\\Models (or place a sidecar .srt beside the media).",
                }))),
            }
        }

        "look_at_media" => {
            let asset = resolve_asset(args, &p)?;
            if asset.kind == MediaKind::Audio {
                return Err(format!(
                    "{} is sound only; analyze_media finds its beats.",
                    asset.name
                ));
            }
            let frames = args
                .get("frames")
                .and_then(|v| v.as_u64())
                .unwrap_or(6) as usize;
            let times: Option<Vec<f64>> = args.get("times").and_then(|v| v.as_array()).map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_f64().or_else(|| x.as_i64().map(|i| i as f64)))
                    .collect()
            });
            let (png, got_times) = make_contact_sheet_png(
                asset.effective_path(),
                asset.kind,
                asset.duration,
                frames,
                times.as_deref(),
            )?;
            let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
            let note = if asset.kind == MediaKind::Image {
                format!("{}, a photo.", asset.name)
            } else {
                let ts = got_times
                    .iter()
                    .map(|t| format!("{t:.1}s"))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "{}, {:.3}s long. Frames at {}, left to right, top to bottom.",
                    asset.name, asset.duration, ts
                )
            };
            let saved = load_note(asset.effective_path())
                .map(|n| format!(" Saved notes: {}", n.text))
                .unwrap_or_else(|| " Save what you see with note_media.".into());
            Ok(vec![
                json!({ "type": "image", "data": b64, "mimeType": "image/png" }),
                json!({ "type": "text", "text": format!("{note}{saved}") }),
            ])
        }

        "note_media" => {
            let asset = resolve_asset(args, &p)?;
            let notes = arg_str(args, "notes")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Give notes: what's in it, with times.".to_string())?;
            save_note(asset.effective_path(), notes, Some(client_name));
            Ok(text_content(format!(
                "Saved. list_media will show it with {}.",
                asset.name
            )))
        }

        "get_frame" => {
            if p.clips.is_empty() {
                return Err("The timeline is empty.".into());
            }
            let t = arg_f64(args, "time").unwrap_or(playhead).max(0.0);
            let png = backend.render_frame_png(&p, t, 640)?;
            let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
            Ok(vec![
                json!({ "type": "image", "data": b64, "mimeType": "image/png" }),
                json!({ "type": "text", "text": format!("Frame at {}s.", round3(t)) }),
            ])
        }

        "add_clip" => {
            let asset = resolve_asset(args, &p)?.clone();
            let audio_only = asset.kind == MediaKind::Audio;
            let track_str = arg_str(args, "track").unwrap_or(if audio_only { "A1" } else { "V1" });
            let track_id = resolve_track(
                track_str,
                &p,
                if audio_only { TrackKind::Audio } else { TrackKind::Video },
            )?;
            let default_start = p
                .clips
                .iter()
                .filter(|c| c.track_id == track_id)
                .map(|c| c.end())
                .fold(0.0_f64, f64::max);
            let start = p.snap_frame(arg_f64(args, "start").unwrap_or(default_start).max(0.0));
            let source_start = if asset.kind == MediaKind::Image {
                0.0
            } else {
                arg_f64(args, "source_start").unwrap_or(0.0).max(0.0)
            };
            if asset.kind != MediaKind::Image && source_start >= asset.duration - 0.05 {
                return Err(format!(
                    "source_start is past the end of {} ({}s).",
                    asset.name,
                    round3(asset.duration)
                ));
            }
            let rest = if asset.kind == MediaKind::Image {
                5.0
            } else {
                (asset.duration - source_start).max(1.0 / p.fps)
            };
            let duration = p
                .snap_frame(
                    arg_f64(args, "duration")
                        .unwrap_or(rest)
                        .clamp(1.0 / p.fps, if asset.kind == MediaKind::Image { 3600.0 } else { rest }),
                )
                .max(1.0 / p.fps);

            let mut new_clips = Vec::new();
            let link = if asset.kind == MediaKind::Video && asset.has_audio {
                Some(Uuid::new_v4())
            } else {
                None
            };
            let main_kind = match asset.kind {
                MediaKind::Video => ClipKind::Video,
                MediaKind::Audio => ClipKind::Audio,
                MediaKind::Image => ClipKind::Image,
            };
            let mut primary = Clip::new(track_id, main_kind, Some(asset.id), start, duration);
            primary.source_start = source_start;
            primary.link_id = link;
            let primary_id = primary.id;
            new_clips.push(primary);

            let mut needs_audio_track = false;
            if let Some(lid) = link {
                // Keep a video's linked sound off busy audio tracks (`6abf060`): pick a free unlocked
                // audio track across `[start, start + duration]`, or create a new audio track if all are busy.
                let a_tid = p
                    .audio_tracks
                    .iter()
                    .find(|t| {
                        !t.locked
                            && !p.clips.iter().any(|c| {
                                c.track_id == t.id
                                    && c.start < start + duration - 1e-6
                                    && c.end() > start + 1e-6
                            })
                    })
                    .map(|t| t.id);
                let audio_tid = match a_tid {
                    Some(tid) => tid,
                    None => {
                        needs_audio_track = true;
                        Uuid::new_v4()
                    }
                };
                let mut ac = Clip::new(audio_tid, ClipKind::Audio, Some(asset.id), start, duration);
                ac.source_start = source_start;
                ac.link_id = Some(lid);
                new_clips.push(ac);
            }

            let added_ids: Vec<Uuid> = new_clips.iter().map(|c| c.id).collect();
            let kept_set: HashSet<Uuid> = added_ids.iter().copied().collect();
            let label = format!("Place {}", asset.name);
            let tname = track_name(track_id, &p);
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                &label,
                Some(primary_id),
                Some(start),
                Some(tname),
                move |q| {
                    if needs_audio_track {
                        let mut tr = Track::new(TrackKind::Audio);
                        if let Some(ac) = new_clips.last() {
                            tr.id = ac.track_id;
                        }
                        q.audio_tracks.push(tr);
                    }
                    let keep: HashSet<Uuid> = new_clips.iter().map(|c| c.id).collect();
                    q.clips.extend(new_clips);
                    q.resolve_overlaps(&keep);
                },
            )?;
            let added_out: Vec<Value> = added_ids
                .iter()
                .filter_map(|id| after.clip(*id))
                .map(|c| {
                    json!({
                        "id": c.id.to_string().to_uppercase(),
                        "track": track_name(c.track_id, &after),
                        "start": round3(c.start),
                        "end": round3(c.end()),
                    })
                })
                .collect();
            let overwrote = compute_overwrote(&p, &after, &kept_set);
            let mut resp = json!({ "added": added_out });
            if !overwrote.is_empty() {
                resp["overwrote"] = Value::Array(overwrote);
            }
            Ok(json_content(&resp))
        }

        "add_title" => {
            let words = arg_str(args, "text")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "The title needs some text.".to_string())?
                .to_string();
            let start = p.snap_frame(arg_f64(args, "start").unwrap_or(0.0).max(0.0));
            let duration = p.snap_frame(arg_f64(args, "duration").unwrap_or(3.0).max(1.0 / p.fps));
            let mut new_track: Option<Track> = None;
            let track_id = if let Some(tn) = arg_str(args, "track") {
                resolve_track(tn, &p, TrackKind::Video)?
            } else if let Some(free) = p.video_tracks.iter().skip(1).find(|t| {
                !t.locked
                    && !p
                        .clips
                        .iter()
                        .any(|c| c.track_id == t.id && c.start < start + duration && c.end() > start)
            }) {
                free.id
            } else {
                let tr = Track::new(TrackKind::Video);
                let id = tr.id;
                new_track = Some(tr);
                id
            };
            let mut clip = Clip::new(track_id, ClipKind::Text, None, start, duration);
            clip.text.string = words.clone();
            let cid = clip.id;
            let kept_set: HashSet<Uuid> = [cid].into_iter().collect();
            let label = format!("Title: {words}");
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                &label,
                Some(cid),
                Some(start),
                Some(if new_track.is_some() {
                    format!("V{}", p.video_tracks.len() + 1)
                } else {
                    track_name(track_id, &p)
                }),
                move |q| {
                    if let Some(tr) = new_track {
                        q.video_tracks.push(tr);
                    }
                    let keep: HashSet<Uuid> = [cid].into_iter().collect();
                    q.clips.push(clip);
                    q.resolve_overlaps(&keep);
                },
            )?;
            let c = after.clip(cid).ok_or_else(|| "title clip missing".to_string())?;
            let overwrote = compute_overwrote(&p, &after, &kept_set);
            let mut resp = json!({
                "added": {
                    "id": c.id.to_string().to_uppercase(),
                    "track": track_name(c.track_id, &after),
                    "start": round3(c.start),
                    "end": round3(c.end()),
                }
            });
            if !overwrote.is_empty() {
                resp["overwrote"] = Value::Array(overwrote);
            }
            Ok(json_content(&resp))
        }

        "move_clip" => {
            let c = resolve_clip(args, &p)?.clone();
            let new_start = p.snap_frame(req_f64(args, "start")?.max(0.0));
            let new_track = if let Some(tn) = arg_str(args, "track") {
                Some(resolve_track(tn, &p, c.kind.track_kind())?)
            } else {
                None
            };
            let ids: HashSet<Uuid> = p.unlocked(&p.linked(&[c.id].into_iter().collect()));
            let kept_set = ids.clone();
            let id_vec: Vec<Uuid> = ids.iter().copied().collect();
            let dt = new_start - c.start;
            let tname = new_track
                .map(|tid| track_name(tid, &p))
                .unwrap_or_else(|| track_name(c.track_id, &p));
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                "Move clip",
                Some(c.id),
                Some(new_start),
                Some(tname),
                move |q| {
                    for cl in &mut q.clips {
                        if ids.contains(&cl.id) {
                            cl.start = (cl.start + dt).max(0.0);
                            if cl.id == c.id {
                                if let Some(tid) = new_track {
                                    cl.track_id = tid;
                                }
                            }
                        }
                    }
                    q.resolve_overlaps(&ids);
                },
            )?;
            let overwrote = compute_overwrote(&p, &after, &kept_set);
            if overwrote.is_empty() {
                Ok(json_content(&clips_json(&id_vec, &after)))
            } else {
                Ok(json_content(&json!({
                    "clips": clips_json(&id_vec, &after),
                    "overwrote": overwrote,
                })))
            }
        }

        "trim_clip" => {
            let c = resolve_clip(args, &p)?.clone();
            let ids: HashSet<Uuid> = p.unlocked(&p.linked(&[c.id].into_iter().collect()));
            let kept_set = ids.clone();
            let id_vec: Vec<Uuid> = ids.iter().copied().collect();
            let mut new_start = c.start;
            let mut new_end = c.end();
            if let Some(s) = arg_f64(args, "start") {
                let earliest = if c.plays_source() {
                    c.start - c.timeline_span(0.0, c.source_start)
                } else {
                    0.0
                };
                new_start = p.snap_frame(s.max(earliest.max(0.0)));
            }
            if let Some(e) = arg_f64(args, "end") {
                let latest = if c.plays_source() {
                    p.source_limit(&c)
                        .map(|lim| c.start + c.timeline_span(c.source_start, lim))
                        .unwrap_or(f64::INFINITY)
                } else {
                    f64::INFINITY
                };
                new_end = p.snap_frame(e.min(latest));
            }
            if new_end - new_start < 1.0 / p.fps {
                return Err("That would leave the clip with no length.".into());
            }
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                "Trim clip",
                Some(c.id),
                Some(new_start),
                Some(track_name(c.track_id, &p)),
                move |q| {
                    for cl in &mut q.clips {
                        if ids.contains(&cl.id) {
                            if (new_start - c.start).abs() > 1e-6 {
                                cl.trim_head(new_start);
                            }
                            if (new_end - c.end()).abs() > 1e-6 {
                                cl.trim_tail(new_end);
                            }
                        }
                    }
                    q.resolve_overlaps(&ids);
                },
            )?;
            let overwrote = compute_overwrote(&p, &after, &kept_set);
            if overwrote.is_empty() {
                Ok(json_content(&clips_json(&id_vec, &after)))
            } else {
                Ok(json_content(&json!({
                    "clips": clips_json(&id_vec, &after),
                    "overwrote": overwrote,
                })))
            }
        }

        "set_speed" => {
            let c = resolve_clip(args, &p)?.clone();
            if !c.plays_source() {
                return Err("Only video and sound clips have a speed.".into());
            }
            let speed = req_f64(args, "speed")?.clamp(0.05, 100.0);
            let ids = p.unlocked(&p.linked(&[c.id].into_iter().collect()));
            let id_vec: Vec<Uuid> = ids.iter().copied().collect();
            let label = format!("Speed ×{speed:.2}");
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                &label,
                Some(c.id),
                Some(c.start),
                Some(track_name(c.track_id, &p)),
                move |q| q.set_speed(&ids, speed, true),
            )?;
            Ok(json_content(&clips_json(&id_vec, &after)))
        }

        "set_speed_ramp" => {
            let c = resolve_clip(args, &p)?.clone();
            if !c.plays_source() {
                return Err("Only video and sound clips have a speed.".into());
            }
            let ids = p.unlocked(&p.linked(&[c.id].into_iter().collect()));
            let id_vec: Vec<Uuid> = ids.iter().copied().collect();
            if arg_bool(args, "remove") == Some(true) {
                let after = apply_mutation(
                    backend,
                    draft,
                    client_name,
                    name,
                    "Remove speed ramp",
                    Some(c.id),
                    Some(c.start),
                    Some(track_name(c.track_id, &p)),
                    move |q| q.retime(&ids, true, |cl| cl.ramp = None),
                )?;
                return Ok(json_content(&clips_json(&id_vec, &after)));
            }
            let speed = req_f64(args, "speed")?.clamp(0.05, 100.0);
            let s0 = c.source_start;
            let len = c.source_length().max(1e-6);
            let s1 = s0 + len;
            let ease = arg_f64(args, "ease").unwrap_or(0.4).max(0.04);
            let around = arg_f64(args, "around").unwrap_or(1.0).clamp(0.05, 100.0);
            let from = arg_f64(args, "from").map(|v| v.clamp(s0, s1));
            let to = arg_f64(args, "to").map(|v| v.clamp(from.unwrap_or(s0), s1));
            if from.is_none() && to.is_none() {
                return Err("Give from and/or to (seconds in file).".into());
            }
            let frac = |s: f64| ((s - s0) / len).clamp(0.0, 1.0);
            let mut pts = (0.0, 0.0, 1.0, 1.0);
            if let Some(f) = from {
                if f > s0 + 1e-3 {
                    pts.0 = frac(f - ease);
                    pts.1 = frac(f);
                }
            }
            if let Some(t) = to {
                if t < s1 - 1e-3 {
                    pts.2 = frac(t);
                    pts.3 = frac(t + ease);
                }
            }
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                "Speed ramp",
                Some(c.id),
                Some(c.start),
                Some(track_name(c.track_id, &p)),
                move |q| q.set_ramp(&ids, speed, pts, around, around, true),
            )?;
            Ok(json_content(&clips_json(&id_vec, &after)))
        }

        "set_captions" => {
            let given: HashSet<Uuid> = args
                .get("clip_ids")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().and_then(|s| Uuid::parse_str(s).ok()))
                        .collect()
                })
                .unwrap_or_default();
            if arg_bool(args, "remove") == Some(true) {
                let targets = p.caption_targets(&given);
                let clear_all = given.is_empty();
                let after = apply_mutation(
                    backend,
                    draft,
                    client_name,
                    name,
                    "Remove captions",
                    None,
                    None,
                    None,
                    move |q| {
                        if clear_all {
                            q.remove_caption_track();
                        } else {
                            q.remove_captions(&targets);
                        }
                    },
                )?;
                return Ok(json_content(&json!({ "captions": after.captions })));
            }
            let targets = p.unlocked(&if given.is_empty() {
                if p.captions.is_none() {
                    p.default_caption_targets()
                } else {
                    HashSet::new()
                }
            } else {
                p.caption_targets(&given)
            });
            let size = arg_f64(args, "size").map(|v| v.clamp(28.0, 400.0));
            let position = arg_f64(args, "position").map(|v| v.clamp(0.05, 0.95));
            let x_val = arg_f64(args, "x").map(|v| v.clamp(0.0, 1.0));
            let align_val = match arg_str(args, "align") {
                None => None,
                Some(s) => Some(
                    CaptionAlign::from_key(s)
                        .ok_or_else(|| "align is left, center or right.".to_string())?,
                ),
            };
            let font_val = arg_str(args, "font").map(|f| {
                if f.trim().is_empty() || f.eq_ignore_ascii_case("system") {
                    None
                } else {
                    Some(f.trim().to_string())
                }
            });
            let bold_val = arg_bool(args, "bold");
            let tracking_val = arg_f64(args, "tracking").map(|v| v.clamp(-50.0, 100.0));
            let reveal_val = arg_bool(args, "reveal");
            let text_color = parse_hex_color(args.get("text_color"))?;
            let highlight_color = parse_hex_color(args.get("highlight_color"))?;
            let outline_on = arg_bool(args, "outline");
            let outline_color = parse_hex_color(args.get("outline_color"))?;
            let shadow_arg = args.get("shadow").cloned();
            let highlight = arg_bool(args, "highlight");
            let hidden = arg_bool(args, "hidden");
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                "Captions",
                targets.iter().next().copied(),
                None,
                None,
                move |q| {
                    if !targets.is_empty() || q.captions.is_none() {
                        q.add_captions(&targets);
                    }
                    if let Some(cap) = q.captions.as_mut() {
                        if let Some(s) = size { cap.style.size = s; }
                        if let Some(y) = position { cap.style.y = y; }
                        if let Some(x) = x_val { cap.style.x = Some(x); }
                        if let Some(a) = align_val { cap.style.align = Some(a); }
                        if let Some(f) = font_val { cap.style.font_name = f; }
                        if let Some(b) = bold_val { cap.style.bold = Some(b); }
                        if let Some(tr) = tracking_val {
                            cap.style.tracking = if tr.abs() < 1e-6 { None } else { Some(tr) };
                        }
                        if let Some(r) = reveal_val {
                            cap.style.reveal = if r { Some(true) } else { None };
                        }
                        if let Some(tc) = text_color { cap.style.text_color = tc; }
                        if let Some(hc) = highlight_color { cap.style.highlight_color = hc; }
                        if let Some(o) = outline_on { cap.style.outline = o; }
                        if let Some(oc) = outline_color { cap.style.outline_color = oc; }
                        if let Some(sh_v) = shadow_arg {
                            if sh_v.as_bool() == Some(false) {
                                cap.style.shadow = None;
                            } else if let Some(o) = sh_v.as_object() {
                                let mut sh = cap.style.shadow.unwrap_or_default();
                                sh.on = o.get("on").and_then(|x| x.as_bool()).unwrap_or(true);
                                if let Ok(Some(col)) = parse_hex_color(o.get("color")) { sh.color = col; }
                                if let Some(op) = o.get("opacity").and_then(|x| x.as_f64()) { sh.opacity = op.clamp(0.0, 1.0); }
                                if let Some(bl) = o.get("blur").and_then(|x| x.as_f64()) { sh.blur = bl.clamp(0.0, 60.0); }
                                if let Some(d) = o.get("distance").and_then(|x| x.as_f64()) { sh.distance = d.clamp(0.0, 60.0); }
                                if let Some(a) = o.get("angle").and_then(|x| x.as_f64()) { sh.angle = Some(a.rem_euclid(360.0)); }
                                cap.style.shadow = Some(sh);
                            }
                        }
                        if let Some(h) = highlight { cap.style.highlight = h; }
                        if let Some(hid) = hidden { cap.hidden = hid; }
                    }
                },
            )?;
            Ok(json_content(&json!({
                "captions": after.captions.as_ref().map(|c| json!({
                    "hidden": c.hidden,
                    "style": caption_style_json(&c.style),
                })),
                "clip_ids": after.captioned_clips().into_iter().map(|c| c.id.to_string().to_uppercase()).collect::<Vec<_>>(),
            })))
        }

        "split_clip" => {
            let c = resolve_clip(args, &p)?.clone();
            let at = p.snap_frame(req_f64(args, "at")?);
            if !(at > c.start + 0.5 / p.fps && at < c.end() - 0.5 / p.fps) {
                return Err(format!(
                    "{}s isn't inside the clip ({}-{}).",
                    round3(at),
                    round3(c.start),
                    round3(c.end())
                ));
            }
            let ids = p.unlocked(&p.linked(&[c.id].into_iter().collect()));
            let left_ids: Vec<Uuid> = ids.iter().copied().collect();
            let right_ids = Arc::new(Mutex::new(Vec::<Uuid>::new()));
            let right_clone = Arc::clone(&right_ids);
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                "Split clip",
                Some(c.id),
                Some(at),
                Some(track_name(c.track_id, &p)),
                move |q| {
                    let created = q.split(&ids, at);
                    *right_clone.lock() = created.into_iter().collect();
                },
            )?;
            let r_vec = right_ids.lock().clone();
            Ok(json_content(&json!({
                "left": clips_json(&left_ids, &after),
                "right": clips_json(&r_vec, &after),
            })))
        }

        "delete_clips" => {
            let raw = args
                .get("clip_ids")
                .and_then(|v| v.as_array())
                .ok_or_else(|| "clip_ids array is required.".to_string())?;
            let mut ids = HashSet::new();
            for item in raw {
                let s = item.as_str().ok_or_else(|| "clip_ids must be strings".to_string())?;
                let id = Uuid::parse_str(s).map_err(|_| format!("Invalid clip id {s}."))?;
                if p.clip(id).is_none() {
                    return Err(format!("No clip with id {s}."));
                }
                ids.insert(id);
            }
            let all = p.unlocked(&p.linked(&ids));
            if all.is_empty() {
                return Err("Nothing to delete (locked tracks?).".into());
            }
            let count = all.len();
            let ripple = arg_bool(args, "ripple").unwrap_or(false);
            let first = all.iter().next().copied();
            apply_mutation(
                backend,
                draft,
                client_name,
                name,
                if ripple { "Ripple delete" } else { "Delete clips" },
                first,
                None,
                None,
                move |q| q.remove(&all, ripple),
            )?;
            Ok(text_content(format!(
                "Deleted {count} clip{}.",
                if count == 1 { "" } else { "s" }
            )))
        }

        "remove_range" => {
            let start = p.snap_frame(req_f64(args, "start")?.max(0.0));
            let end = p.snap_frame(req_f64(args, "end")?.max(0.0));
            if end - start < 0.5 / p.fps {
                return Err("end must be after start by at least one frame.".into());
            }
            let target_tracks: HashSet<Uuid> =
                if let Some(arr) = args.get("tracks").and_then(|v| v.as_array()) {
                    let mut out = HashSet::new();
                    for item in arr {
                        let tn = item
                            .as_str()
                            .ok_or_else(|| "tracks must be track names like V1, A1.".to_string())?;
                        let up = tn.trim().to_uppercase();
                        let kind = if up.starts_with('V') {
                            TrackKind::Video
                        } else if up.starts_with('A') {
                            TrackKind::Audio
                        } else {
                            return Err(format!("Unknown track {tn}."));
                        };
                        out.insert(resolve_track(&up, &p, kind)?);
                    }
                    out
                } else {
                    p.video_tracks
                        .iter()
                        .chain(p.audio_tracks.iter())
                        .filter(|t| !t.locked)
                        .map(|t| t.id)
                        .collect()
                };
            if target_tracks.is_empty() {
                return Err("No unlocked tracks to edit.".into());
            }
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                &format!("Remove {:.2}s–{:.2}s", start, end),
                None,
                Some(start),
                None,
                move |q| q.ripple_remove(start, end, &target_tracks),
            )?;
            Ok(json_content(&json!({
                "removed": [round3(start), round3(end)],
                "duration": round3(after.duration()),
                "clip_count": after.clips.len(),
            })))
        }

        "set_grade" => {
            let raw_ids: Vec<String> = if let Some(arr) = args.get("clip_ids").and_then(|v| v.as_array()) {
                arr.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()
            } else if let Some(single) = arg_str(args, "clip_id") {
                vec![single.to_string()]
            } else {
                Vec::new()
            };
            if raw_ids.is_empty() {
                return Err("clip_ids is required.".into());
            }
            let mut targets = Vec::new();
            for s in &raw_ids {
                let id = Uuid::parse_str(s).map_err(|_| format!("Invalid clip id {s}."))?;
                let c = p.clip(id).ok_or_else(|| format!("No clip with id {s}."))?;
                if c.kind != ClipKind::Video && c.kind != ClipKind::Image {
                    return Err(format!("{} cannot be color graded.", p.clip_name(c)));
                }
                targets.push(id);
            }
            let look_arg = arg_str(args, "look").map(str::to_string);
            if let Some(lk) = &look_arg {
                if !lk.eq_ignore_ascii_case("none") {
                    let is_builtin = built_in_look_names()
                        .iter()
                        .any(|b| b.eq_ignore_ascii_case(lk))
                        || lk.eq_ignore_ascii_case("faded");
                    if !is_builtin {
                        let lut_path = Path::new(lk);
                        if !lut_path.is_file() || CubeLut::from_file(lut_path).is_none() {
                            return Err(format!(
                                "No look called {lk}. list_looks has the built-in ones, or give a valid .cube file path."
                            ));
                        }
                    }
                }
            }
            let look_intensity = arg_f64(args, "look_intensity").map(|v| v.clamp(0.0, 1.0));
            let look_is_log = arg_bool(args, "look_is_log");
            let exposure = arg_f64(args, "exposure").map(|v| v.clamp(-2.0, 2.0));
            let contrast = arg_f64(args, "contrast").map(|v| v.clamp(-50.0, 50.0));
            let saturation = arg_f64(args, "saturation").map(|v| v.clamp(-100.0, 100.0));
            let temperature = arg_f64(args, "temperature").map(|v| v.clamp(-50.0, 50.0));
            let tint = arg_f64(args, "tint").map(|v| v.clamp(-50.0, 50.0));
            let shadows = arg_f64(args, "shadows_level").map(|v| v.clamp(-100.0, 100.0));
            let midtones = arg_f64(args, "midtones_level").map(|v| v.clamp(-100.0, 100.0));
            let highlights = arg_f64(args, "highlights_level").map(|v| v.clamp(-100.0, 100.0));
            let enabled = arg_bool(args, "enabled");

            let label = match &look_arg {
                Some(lk) if !lk.eq_ignore_ascii_case("none") => format!("Grade: {lk}"),
                _ => "Color grade".into(),
            };
            let target_ids = targets.clone();
            let first = targets.first().copied();
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                &label,
                first,
                first.and_then(|id| p.clip(id).map(|c| c.start)),
                None,
                move |q| {
                    for id in &target_ids {
                        if let Some(i) = q.clip_index(*id) {
                            let mut g = q.clips[i].grade.clone().unwrap_or_else(ColorGrade::default);
                            if let Some(lk) = &look_arg {
                                if lk.eq_ignore_ascii_case("none") {
                                    g.look = None;
                                } else if let Some(b) = built_in_look_names()
                                    .iter()
                                    .find(|b| b.eq_ignore_ascii_case(lk))
                                {
                                    g.look = Some((*b).to_string());
                                } else {
                                    g.look = Some(lk.clone());
                                }
                            }
                            if let Some(v) = look_intensity {
                                g.look_intensity = v;
                            }
                            if let Some(v) = look_is_log {
                                g.look_is_log = if v { Some(true) } else { None };
                            }
                            if let Some(v) = exposure {
                                g.exposure = v;
                            }
                            if let Some(v) = contrast {
                                g.contrast = v;
                            }
                            if let Some(v) = saturation {
                                g.saturation = v;
                            }
                            if let Some(v) = temperature {
                                g.temperature = v;
                            }
                            if let Some(v) = tint {
                                g.tint = v;
                            }
                            if let Some(v) = shadows {
                                g.shadows_level = v;
                            }
                            if let Some(v) = midtones {
                                g.midtones_level = v;
                            }
                            if let Some(v) = highlights {
                                g.highlights_level = v;
                            }
                            if let Some(en) = enabled {
                                g.off = !en;
                            }
                            q.clips[i].grade = if g.is_neutral() { None } else { Some(g) };
                        }
                    }
                },
            )?;
            Ok(json_content(&clips_json(&targets, &after)))
        }

        "set_audio" => {
            let c = resolve_clip(args, &p)?.clone();
            let gain = arg_f64(args, "gain_db").map(|v| v.clamp(-60.0, 12.0));
            let fi = arg_f64(args, "fade_in").map(|v| v.clamp(0.0, c.duration));
            let fo = arg_f64(args, "fade_out").map(|v| v.clamp(0.0, c.duration));
            if gain.is_none() && fi.is_none() && fo.is_none() {
                return Err("Give gain_db, fade_in or fade_out.".into());
            }
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                "Audio levels",
                Some(c.id),
                Some(c.start),
                Some(track_name(c.track_id, &p)),
                move |q| {
                    if let Some(i) = q.clip_index(c.id) {
                        if let Some(g) = gain {
                            q.clips[i].gain_db = g;
                        }
                        if let Some(v) = fi {
                            q.clips[i].fade_in = v;
                        }
                        if let Some(v) = fo {
                            q.clips[i].fade_out = v;
                        }
                        q.clips[i].clamp_fades();
                    }
                },
            )?;
            Ok(json_content(&clips_json(&[c.id], &after)))
        }

        "set_transition" => {
            let c = resolve_clip(args, &p)?.clone();
            let kind_str = arg_str(args, "kind").unwrap_or("dissolve");
            let trans = if kind_str == "none" {
                None
            } else {
                let kind = match kind_str {
                    "dissolve" => TransitionKind::Dissolve,
                    "dipToBlack" => TransitionKind::DipToBlack,
                    "wipe" => TransitionKind::Wipe,
                    _ => return Err("kind is dissolve, dipToBlack, wipe or none.".into()),
                };
                if !p.clips.iter().any(|o| {
                    o.track_id == c.track_id && o.id != c.id && (o.end() - c.start).abs() < 1e-3
                }) {
                    return Err("Nothing ends where this clip starts on its track.".into());
                }
                let dur = arg_f64(args, "duration").unwrap_or(0.5).max(0.04);
                Some(Transition { kind, duration: dur })
            };
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                &format!("Transition: {kind_str}"),
                Some(c.id),
                Some(c.start),
                Some(track_name(c.track_id, &p)),
                move |q| {
                    if let Some(i) = q.clip_index(c.id) {
                        q.clips[i].transition_in = trans;
                    }
                },
            )?;
            Ok(json_content(&clips_json(&[c.id], &after)))
        }

        "add_track" => {
            let kind = if arg_str(args, "kind") == Some("audio") {
                TrackKind::Audio
            } else {
                TrackKind::Video
            };
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                "Add track",
                None,
                None,
                None,
                move |q| {
                    let t = Track::new(kind);
                    match kind {
                        TrackKind::Video => q.video_tracks.push(t),
                        TrackKind::Audio => q.audio_tracks.push(t),
                    }
                },
            )?;
            let count = after.tracks(kind).len();
            Ok(text_content(format!(
                "Added {}{count}.",
                if kind == TrackKind::Video { "V" } else { "A" }
            )))
        }

        "set_sequence" => {
            let w = args.get("width").and_then(|v| v.as_u64()).map(|v| v as i32);
            let h = args.get("height").and_then(|v| v.as_u64()).map(|v| v as i32);
            if let (Some(wv), Some(hv)) = (w, h) {
                if !(16..=8192).contains(&wv) || !(16..=8192).contains(&hv) {
                    return Err("Width and height are 16..8192.".into());
                }
            }
            let fps = arg_f64(args, "fps").map(standard_fps);
            let hdr = arg_bool(args, "hdr");
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                "Sequence settings",
                None,
                None,
                None,
                move |q| {
                    if let (Some(wv), Some(hv)) = (w, h) {
                        q.width = wv;
                        q.height = hv;
                    }
                    if let Some(f) = fps {
                        q.fps = f;
                    }
                    if let Some(hd) = hdr {
                        q.hdr = if hd { Some(true) } else { None };
                    }
                    q.settings_locked = true;
                },
            )?;
            Ok(json_content(&json!({
                "width": after.width,
                "height": after.height,
                "fps": after.fps,
                "hdr": after.is_hdr(),
            })))
        }

        "playback" => {
            let action = arg_str(args, "action").ok_or_else(|| "action is play, pause or seek.".to_string())?;
            if let Some(d) = draft {
                let mut g = d.lock();
                if action == "seek" {
                    g.playhead = req_f64(args, "time")?.max(0.0);
                }
                return Ok(text_content(format!(
                    "Playhead at {:.3}s. Playback is off while making a Magic edit; use get_frame to see the cut.",
                    g.playhead
                )));
            }
            let t = if action == "seek" {
                Some(req_f64(args, "time")?.max(0.0))
            } else {
                None
            };
            let (pos, playing) = backend.playback_control(action, t)?;
            Ok(text_content(format!(
                "Playhead at {:.3}s, {}.",
                pos,
                if playing { "playing" } else { "paused" }
            )))
        }

        "history" => {
            let action = arg_str(args, "action").ok_or_else(|| "action is undo or redo.".to_string())?;
            if let Some(d) = draft {
                let mut g = d.lock();
                let ok = match action {
                    "undo" => g.undo(),
                    "redo" => g.redo(),
                    _ => return Err("action is undo or redo.".into()),
                };
                if !ok {
                    return Err(format!("Nothing to {action}."));
                }
                return Ok(text_content(format!(
                    "Done. {} clips on the timeline.",
                    g.project.clips.len()
                )));
            }
            let count = match action {
                "undo" => backend.undo()?,
                "redo" => backend.redo()?,
                _ => return Err("action is undo or redo.".into()),
            };
            emit_cursor(backend, client_name, name, action, None, None, None);
            Ok(text_content(format!("Done. {count} clips on the timeline.")))
        }

        "auto_edit" => {
            if draft.is_some() {
                return Err("auto_edit isn't available while making a Magic edit.".into());
            }
            let proj = backend.auto_edit()?;
            emit_cursor(backend, client_name, name, "Auto edit", None, Some(0.0), None);
            Ok(json_content(&project_json(&proj, &backend.title(), 0.0)))
        }

        "new_project" => {
            if draft.is_some() {
                return Err("new_project isn't available while making a Magic edit.".into());
            }
            let save_path = arg_str(args, "path").map(PathBuf::from);
            let overwrite = arg_bool(args, "overwrite").unwrap_or(false);
            let (title, saved) = backend.new_project(save_path, overwrite)?;
            emit_cursor(backend, client_name, name, "New project", None, None, None);
            Ok(json_content(&json!({
                "name": title,
                "path": saved.map(|p| p.to_string_lossy().into_owned()),
            })))
        }

        "open_project" => {
            if draft.is_some() {
                return Err("open_project isn't available while making a Magic edit.".into());
            }
            let raw = arg_str(args, "path")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "path is required.".to_string())?;
            let path = PathBuf::from(raw);
            let (title, missing) = backend.open_project(path)?;
            let (after, ph) = current_project(backend, None);
            let mut resp = json!({
                "name": title,
                "project": project_json(&after, &title, ph),
            });
            if !missing.is_empty() {
                resp["missing_media"] = json!(missing);
            }
            Ok(json_content(&resp))
        }

        "save_project" => {
            if draft.is_some() {
                return Err("save_project isn't available while making a Magic edit.".into());
            }
            let path = arg_str(args, "path").map(PathBuf::from);
            let overwrite = arg_bool(args, "overwrite").unwrap_or(false);
            let saved = backend.save_project_as(path, overwrite)?;
            Ok(json_content(&json!({
                "saved": true,
                "path": saved.to_string_lossy(),
            })))
        }

        "export" => {
            if draft.is_some() {
                return Err("export isn't available while making a Magic edit.".into());
            }
            if p.clips.is_empty() {
                return Err("The timeline is empty.".into());
            }
            let mut s = ExportSettings::default();
            if arg_str(args, "format") == Some("audio") {
                s.format = ExportFormat::Wav;
            }
            if let Some(sh) = arg_str(args, "shape") {
                s.shape = match sh {
                    "original" => ExportShape::Original,
                    "vertical" | "9:16" => ExportShape::Vertical,
                    "square" | "1:1" => ExportShape::Square,
                    "portrait" | "4:5" => ExportShape::Portrait,
                    "16:9" | "widescreen" => ExportShape::Widescreen,
                    _ => return Err("shape is original, vertical, square or portrait.".into()),
                };
            }
            if let Some(h) = args.get("height").and_then(|v| v.as_u64()) {
                if !(144..=4320).contains(&h) {
                    return Err("height is 144..4320.".into());
                }
                s.height = Some(h as u32);
            }
            if arg_str(args, "codec") == Some("hevc") {
                s.codec = ExportCodec::Hevc;
            }
            if arg_str(args, "quality") == Some("web") {
                s.quality = ExportQuality::Web;
            }
            if let Some(ia) = arg_bool(args, "include_audio") {
                s.include_audio = ia;
            }
            if let Some(lufs) = arg_f64(args, "loudness") {
                if !(-40.0..=-5.0).contains(&lufs) {
                    return Err("loudness is a LUFS target, -40..-5.".into());
                }
                s.loudness = Some(lufs);
            }
            if arg_bool(args, "range_only") == Some(true) {
                if p.play_range().is_none() {
                    return Err("There's no in/out range; set_in_out sets one.".into());
                }
                s.range_only = true;
            }
            s.reframe = [
                arg_f64(args, "reframe_x").unwrap_or(0.5).clamp(0.0, 1.0),
                arg_f64(args, "reframe_y").unwrap_or(0.5).clamp(0.0, 1.0),
            ];

            let dir = p
                .export_dir
                .as_ref()
                .map(PathBuf::from)
                .filter(|d| d.is_dir())
                .or_else(|| backend.file_path().and_then(|f| f.parent().map(Path::to_path_buf)))
                .or_else(dirs::desktop_dir)
                .unwrap_or_else(std::env::temp_dir);
            let raw_base = arg_str(args, "name")
                .or(p.export_name.as_deref())
                .unwrap_or("EditMW_Export");
            let base: String = raw_base
                .chars()
                .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') { '-' } else { c })
                .collect();
            let ext = s.file_extension();
            let mut out_path = dir.join(format!("{base}.{ext}"));
            let mut n = 2u32;
            while out_path.exists() {
                out_path = dir.join(format!("{base} {n}.{ext}"));
                n += 1;
            }
            let started_path = backend.start_export(s, out_path)?;
            if arg_bool(args, "wait") == Some(true) {
                for _ in 0..480 {
                    std::thread::sleep(std::time::Duration::from_millis(250));
                    let list = backend.export_status();
                    if let Some(st) = list.iter().find(|x| x.file == started_path) {
                        if st.status != "running" && st.status != "waiting" {
                            return Ok(json_content(&json!(st)));
                        }
                    }
                }
            }
            Ok(json_content(&json!({ "file": started_path, "status": "started" })))
        }

        "export_status" => {
            let items = backend.export_status();
            Ok(json_content(&json!({ "exports": items })))
        }

        "search_media" => {
            let shows = arg_str(args, "shows").unwrap_or("").trim().to_lowercase();
            let said = arg_str(args, "said").unwrap_or("").trim().to_string();
            if shows.is_empty() && said.is_empty() {
                return Err("Give shows and/or said.".into());
            }
            let stop: HashSet<&str> = ["a", "an", "the", "of", "in", "on", "at", "with"]
                .into_iter()
                .collect();
            let words: Vec<&str> = shows
                .split_whitespace()
                .filter(|w| !stop.contains(w))
                .collect();
            let mut found = Vec::new();
            for a in &p.assets {
                let path = Path::new(a.effective_path());
                let mut hit = json!({
                    "asset_id": a.id.to_string().to_uppercase(),
                    "name": a.name,
                });
                if !words.is_empty() {
                    let tags = load_cached_scene_tags(path)
                        .or_else(|| analyze_scene_tags(path, a.kind));
                    let note_txt = load_note(path).map(|n| n.text.to_lowercase()).unwrap_or_default();
                    let name_low = a.name.to_lowercase();
                    let all_match = words.iter().all(|w| {
                        name_low.contains(w)
                            || note_txt.contains(w)
                            || tags.as_ref().is_some_and(|t| t.shows(w, false))
                    });
                    if !all_match {
                        continue;
                    }
                    if let Some(t) = &tags {
                        let matched: Vec<Value> = words
                            .iter()
                            .flat_map(|w| t.matching(w))
                            .map(|tg| json!({ "tag": tg.name, "times": tg.times.into_iter().take(8).map(round3).collect::<Vec<_>>() }))
                            .collect();
                        if !matched.is_empty() {
                            hit["shows"] = json!(matched);
                        }
                    }
                }
                if !said.is_empty() {
                    if a.kind == MediaKind::Image {
                        continue;
                    }
                    let Some(tr) = load_cached_transcript(path) else {
                        continue;
                    };
                    let places = tr.occurrences(&said);
                    if places.is_empty() {
                        continue;
                    }
                    hit["said"] = json!(places
                        .into_iter()
                        .take(10)
                        .map(|o| json!({ "start": round3(o.start), "end": round3(o.end), "words": o.context }))
                        .collect::<Vec<_>>());
                }
                found.push(hit);
            }
            Ok(json_content(&json!({
                "found": found,
                "times": "Seconds in each file, like source_start."
            })))
        }

        "set_marker" => {
            let tint = match arg_str(args, "color") {
                None => None,
                Some("white") => Some(MarkerTint::White),
                Some("yellow") | Some("amber") => Some(MarkerTint::Yellow),
                Some("green") => Some(MarkerTint::Green),
                Some("blue") => Some(MarkerTint::Blue),
                Some("purple") | Some("violet") => Some(MarkerTint::Purple),
                Some("red") => Some(MarkerTint::Red),
                Some(other) => return Err(format!("Unknown marker color {other}.")),
            };
            let time = arg_f64(args, "time").map(|t| p.snap_frame(t.max(0.0)));
            let label = arg_str(args, "name").map(str::to_string);
            let marker_id = if let Some(mid_str) = arg_str(args, "marker_id") {
                let id = Uuid::parse_str(mid_str).map_err(|_| format!("Invalid marker_id {mid_str}."))?;
                if !p.marker_list().iter().any(|m| m.id == id) {
                    return Err(format!("No marker {mid_str}."));
                }
                apply_mutation(
                    backend,
                    draft,
                    client_name,
                    name,
                    "Update marker",
                    None,
                    time,
                    None,
                    move |q| {
                        if let Some(ms) = q.markers.as_mut() {
                            if let Some(m) = ms.iter_mut().find(|x| x.id == id) {
                                if let Some(t) = time {
                                    m.time = t;
                                }
                                if let Some(l) = label {
                                    m.name = l;
                                }
                                if let Some(ti) = tint {
                                    m.tint = ti;
                                }
                            }
                        }
                    },
                )?;
                id
            } else {
                let t = time.ok_or_else(|| "time is needed for a new marker.".to_string())?;
                let id = Uuid::new_v4();
                let m = Marker {
                    id,
                    time: t,
                    name: label.unwrap_or_else(|| format!("Marker {}", p.marker_list().len() + 1)),
                    tint: tint.unwrap_or(MarkerTint::Yellow),
                };
                apply_mutation(
                    backend,
                    draft,
                    client_name,
                    name,
                    &format!("Marker: {}", m.name),
                    None,
                    Some(t),
                    None,
                    move |q| {
                        q.markers.get_or_insert_with(Vec::new).push(m);
                    },
                )?;
                id
            };
            let (after, _) = current_project(backend, draft);
            let m = after
                .marker_list()
                .into_iter()
                .find(|x| x.id == marker_id)
                .ok_or_else(|| "marker not found".to_string())?;
            Ok(json_content(&json!({
                "id": m.id.to_string().to_uppercase(),
                "time": round3(m.time),
                "name": m.name,
                "color": m.tint,
            })))
        }

        "delete_markers" => {
            let ids: HashSet<Uuid> = if arg_bool(args, "all") == Some(true) {
                p.marker_list().into_iter().map(|m| m.id).collect()
            } else {
                args.get("marker_ids")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().and_then(|s| Uuid::parse_str(s).ok()))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            if ids.is_empty() {
                return Err("Give marker_ids, or all: true.".into());
            }
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                "Delete markers",
                None,
                None,
                None,
                move |q| {
                    if let Some(ms) = q.markers.as_mut() {
                        ms.retain(|m| !ids.contains(&m.id));
                        if ms.is_empty() {
                            q.markers = None;
                        }
                    }
                },
            )?;
            let left = after.marker_list().len();
            Ok(text_content(format!(
                "{left} marker{} left.",
                if left == 1 { "" } else { "s" }
            )))
        }

        "set_in_out" => {
            if arg_bool(args, "clear") == Some(true) {
                apply_mutation(
                    backend,
                    draft,
                    client_name,
                    name,
                    "Clear in/out",
                    None,
                    None,
                    None,
                    |q| {
                        q.in_point = None;
                        q.out_point = None;
                    },
                )?;
                return Ok(text_content("No in/out range."));
            }
            let in_pt = arg_f64(args, "in").map(|t| p.snap_frame(t.max(0.0)));
            let out_pt = arg_f64(args, "out").map(|t| p.snap_frame(t.max(0.0)));
            if in_pt.is_none() && out_pt.is_none() {
                return Err("Give in and/or out, or clear: true.".into());
            }
            if let (Some(i), Some(o)) = (in_pt, out_pt) {
                if o <= i {
                    return Err("out has to be after in.".into());
                }
            }
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                "Set in/out",
                None,
                in_pt.or(out_pt),
                None,
                move |q| {
                    if let Some(i) = in_pt {
                        q.in_point = Some(i);
                        if q.out_point.is_some_and(|o| o <= i) {
                            q.out_point = None;
                        }
                    }
                    if let Some(o) = out_pt {
                        q.out_point = Some(o);
                        if q.in_point.is_some_and(|i| i >= o) {
                            q.in_point = None;
                        }
                    }
                },
            )?;
            let r = after.play_range();
            Ok(json_content(&json!({
                "in": r.map(|(a, _)| round3(a)),
                "out": r.map(|(_, b)| round3(b)),
            })))
        }

        "set_effects" => {
            let c = resolve_clip(args, &p)?.clone();
            let removes = |v: Option<&Value>| {
                v.is_some_and(|x| {
                    x.as_bool() == Some(false)
                        || x.get("remove").and_then(|r| r.as_bool()) == Some(true)
                })
            };

            let mut voice_updates: Vec<(Uuid, Option<VoiceIsolation>)> = Vec::new();
            if let Some(vi_arg) = args.get("voice_isolation") {
                let sounds: Vec<&Clip> = if c.kind == ClipKind::Audio {
                    vec![&c]
                } else {
                    p.clips
                        .iter()
                        .filter(|o| o.kind == ClipKind::Audio && o.link_id.is_some() && o.link_id == c.link_id)
                        .collect()
                };
                if sounds.is_empty() {
                    return Err(format!("{} has no sound to enhance.", p.clip_name(&c)));
                }
                for snd in sounds {
                    let next = if removes(Some(vi_arg)) {
                        None
                    } else if let Some(obj) = vi_arg.as_object() {
                        let mut v = snd.voice_isolation.unwrap_or_default();
                        v.on = obj.get("on").and_then(|x| x.as_bool()).unwrap_or(true);
                        if let Some(am) = obj.get("amount").and_then(|x| x.as_f64()) {
                            v.amount = am.clamp(0.0, 100.0);
                        }
                        if v.on {
                            if let Some(a) = p.asset(snd.asset_id) {
                                let _ = ensure_voice_stems(a.effective_path());
                            }
                        }
                        Some(v)
                    } else {
                        snd.voice_isolation
                    };
                    voice_updates.push((snd.id, next));
                }
            }

            let mut eq_updates: Vec<(Uuid, Option<Equalizer>)> = Vec::new();
            if let Some(eq_arg) = args.get("eq") {
                let sounds: Vec<&Clip> = if c.kind == ClipKind::Audio {
                    vec![&c]
                } else {
                    p.clips
                        .iter()
                        .filter(|o| o.kind == ClipKind::Audio && o.link_id.is_some() && o.link_id == c.link_id)
                        .collect()
                };
                if sounds.is_empty() {
                    return Err(format!("{} has no sound to equalize.", p.clip_name(&c)));
                }
                for snd in sounds {
                    let next = if removes(Some(eq_arg)) {
                        None
                    } else if let Some(preset_str) = eq_arg.as_str() {
                        let preset = EqualizerPreset::from_key(preset_str)
                            .ok_or_else(|| format!("Unknown equalizer preset {preset_str}."))?;
                        Some(preset.equalizer())
                    } else if let Some(obj) = eq_arg.as_object() {
                        let mut e = if let Some(ps) = obj.get("preset").and_then(|x| x.as_str()) {
                            EqualizerPreset::from_key(ps)
                                .ok_or_else(|| format!("Unknown equalizer preset {ps}."))?
                                .equalizer()
                        } else {
                            snd.eq.unwrap_or_default()
                        };
                        e.on = obj.get("on").and_then(|x| x.as_bool()).unwrap_or(true);
                        if let Some(cr) = obj.get("cut_rumble").and_then(|x| x.as_bool()) { e.cut_rumble = cr; }
                        if let Some(b) = obj.get("bass").and_then(|x| x.as_f64()) { e.bass = b.clamp(-12.0, 12.0); }
                        if let Some(m) = obj.get("mid").and_then(|x| x.as_f64()) { e.mid = m.clamp(-12.0, 12.0); }
                        if let Some(tr) = obj.get("treble").and_then(|x| x.as_f64()) { e.treble = tr.clamp(-12.0, 12.0); }
                        Some(e)
                    } else {
                        snd.eq
                    };
                    eq_updates.push((snd.id, next));
                }
            }

            if c.kind == ClipKind::Audio {
                if voice_updates.is_empty() && eq_updates.is_empty() {
                    return Err("Sound takes voice_isolation and/or eq; visual effects are for pictures.".into());
                }
                let lbl = if !eq_updates.is_empty() && voice_updates.is_empty() {
                    "Equalizer"
                } else {
                    "Audio Effects"
                };
                let after = apply_mutation(
                    backend,
                    draft,
                    client_name,
                    name,
                    lbl,
                    Some(c.id),
                    Some(c.start),
                    Some(track_name(c.track_id, &p)),
                    move |q| {
                        for (sid, val) in voice_updates {
                            if let Some(i) = q.clip_index(sid) {
                                q.clips[i].voice_isolation = val;
                            }
                        }
                        for (sid, val) in eq_updates {
                            if let Some(i) = q.clip_index(sid) {
                                q.clips[i].eq = val;
                            }
                        }
                    },
                )?;
                return Ok(json_content(&clips_json(&[c.id], &after)));
            }

            if !c.is_transformable() {
                return Err("Titles use set_title_style.".into());
            }

            let mut grain = c.grain;
            if let Some(v) = args.get("grain") {
                if removes(Some(v)) {
                    grain = None;
                } else if let Some(o) = v.as_object() {
                    let mut g = grain.unwrap_or_default();
                    g.on = o.get("on").and_then(|x| x.as_bool()).unwrap_or(true);
                    if let Some(a) = o.get("amount").and_then(|x| x.as_f64()) { g.amount = a.clamp(0.0, 100.0); }
                    if let Some(sz) = o.get("size").and_then(|x| x.as_f64()) { g.size = sz.clamp(0.0, 100.0); }
                    if let Some(r) = o.get("roughness").and_then(|x| x.as_f64()) { g.roughness = r.clamp(0.0, 100.0); }
                    if let Some(ch) = o.get("chroma").and_then(|x| x.as_f64()) { g.chroma = Some(ch.clamp(0.0, 100.0)); }
                    grain = Some(g);
                }
            }

            let mut blend = c.blend;
            if let Some(v) = args.get("blend") {
                if removes(Some(v)) {
                    blend = None;
                } else if let Some(mode_s) = v.as_str() {
                    let mode = BlendMode::from_key(mode_s)
                        .ok_or_else(|| format!("Unknown blend mode {mode_s}."))?;
                    let mut b = blend.unwrap_or_default();
                    b.on = true;
                    b.mode = mode;
                    blend = Some(b);
                } else if let Some(o) = v.as_object() {
                    let mut b = blend.unwrap_or_default();
                    b.on = o.get("on").and_then(|x| x.as_bool()).unwrap_or(true);
                    if let Some(ms) = o.get("mode").and_then(|x| x.as_str()) {
                        b.mode = BlendMode::from_key(ms)
                            .ok_or_else(|| format!("Unknown blend mode {ms}."))?;
                    }
                    if let Some(op) = o.get("opacity").and_then(|x| x.as_f64()) {
                        b.opacity = op.clamp(0.0, 100.0);
                    }
                    blend = Some(b);
                }
            }

            let mut mask = c.mask;
            if let Some(v) = args.get("mask") {
                if removes(Some(v)) {
                    mask = None;
                } else if let Some(o) = v.as_object() {
                    let mut m = mask.unwrap_or_default();
                    m.on = o.get("on").and_then(|x| x.as_bool()).unwrap_or(true);
                    if let Some(x) = o.get("x").and_then(|x| x.as_f64()) { m.x = x.clamp(-1.0, 2.0); }
                    if let Some(y) = o.get("y").and_then(|x| x.as_f64()) { m.y = y.clamp(-1.0, 2.0); }
                    if let Some(w) = o.get("width").and_then(|x| x.as_f64()) { m.width = w.clamp(0.02, 2.0); }
                    if let Some(h) = o.get("height").and_then(|x| x.as_f64()) { m.height = h.clamp(0.02, 2.0); }
                    if let Some(f) = o.get("feather").and_then(|x| x.as_f64()) { m.feather = f.clamp(0.0, 200.0); }
                    if let Some(co) = o.get("corners").and_then(|x| x.as_f64()) { m.corners = co.clamp(0.0, 100.0); }
                    if let Some(sh) = o.get("shadow").and_then(|x| x.as_f64()) { m.shadow = Some(sh.clamp(0.0, 100.0)); }
                    if let Some(rot) = o.get("rotation").and_then(|x| x.as_f64()) { m.rotation = rot; }
                    if let Some(inv) = o.get("keep_outside").and_then(|x| x.as_bool()) { m.keep_outside = inv; }
                    mask = Some(m);
                }
            }

            let mut key = c.green_screen;
            if let Some(v) = args.get("green_screen") {
                if removes(Some(v)) {
                    key = None;
                } else if let Some(o) = v.as_object() {
                    let mut k = key.unwrap_or_default();
                    k.on = o.get("on").and_then(|x| x.as_bool()).unwrap_or(true);
                    if let Some(sc) = o.get("screen").and_then(|x| x.as_str()) {
                        k.blue = sc.eq_ignore_ascii_case("blue");
                    }
                    if let Some(th) = o.get("threshold").and_then(|x| x.as_f64()) { k.threshold = th.clamp(0.0, 100.0); }
                    if let Some(fe) = o.get("feather").and_then(|x| x.as_f64()) { k.feather = fe.clamp(0.0, 100.0); }
                    key = Some(k);
                }
            }

            let mut hue_sat = c.hue_saturation.clone();
            if let Some(v) = args.get("hue_saturation") {
                if removes(Some(v)) {
                    hue_sat = None;
                } else if let Some(o) = v.as_object() {
                    let mut hs = hue_sat.unwrap_or_else(HueSaturation::default);
                    hs.on = o.get("on").and_then(|x| x.as_bool()).unwrap_or(true);
                    let range = match o.get("range").and_then(|x| x.as_str()).unwrap_or("master") {
                        "reds" => HueRange::Reds,
                        "yellows" => HueRange::Yellows,
                        "greens" => HueRange::Greens,
                        "cyans" => HueRange::Cyans,
                        "blues" => HueRange::Blues,
                        "magentas" => HueRange::Magentas,
                        _ => HueRange::Master,
                    };
                    let mut sh = hs.shifts.get(&range).copied().unwrap_or_default();
                    if let Some(h) = o.get("hue").and_then(|x| x.as_f64()) { sh.hue = h.clamp(-180.0, 180.0); }
                    if let Some(s) = o.get("saturation").and_then(|x| x.as_f64()) { sh.saturation = s.clamp(-100.0, 100.0); }
                    if let Some(l) = o.get("lightness").and_then(|x| x.as_f64()) { sh.lightness = l.clamp(-100.0, 100.0); }
                    if sh.is_zero() {
                        hs.shifts.remove(&range);
                    } else {
                        hs.shifts.insert(range, sh);
                    }
                    hue_sat = Some(hs);
                }
            }

            let mut levels = c.levels;
            if let Some(v) = args.get("levels") {
                if removes(Some(v)) {
                    levels = None;
                } else if let Some(o) = v.as_object() {
                    let mut lv = levels.unwrap_or_default();
                    lv.on = o.get("on").and_then(|x| x.as_bool()).unwrap_or(true);
                    if let Some(b) = o.get("black").and_then(|x| x.as_f64()) { lv.black = b.clamp(0.0, 254.0); }
                    if let Some(w) = o.get("white").and_then(|x| x.as_f64()) { lv.white = w.clamp(1.0, 255.0); }
                    if lv.white <= lv.black { lv.white = (lv.black + 1.0).min(255.0); }
                    if let Some(m) = o.get("midtones").and_then(|x| x.as_f64()) {
                        let ratio = ((m - lv.black) / (lv.white - lv.black).max(1.0)).clamp(0.05, 0.95);
                        lv.midtones = Some(ratio);
                    }
                    levels = Some(lv);
                }
            }

            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                "Effects",
                Some(c.id),
                Some(c.start),
                Some(track_name(c.track_id, &p)),
                move |q| {
                    if let Some(i) = q.clip_index(c.id) {
                        q.clips[i].mask = mask;
                        q.clips[i].green_screen = key;
                        q.clips[i].hue_saturation = hue_sat;
                        q.clips[i].levels = levels;
                        q.clips[i].grain = grain;
                        q.clips[i].blend = blend;
                    }
                    for (sid, val) in voice_updates {
                        if let Some(i) = q.clip_index(sid) {
                            q.clips[i].voice_isolation = val;
                        }
                    }
                    for (sid, val) in eq_updates {
                        if let Some(i) = q.clip_index(sid) {
                            q.clips[i].eq = val;
                        }
                    }
                },
            )?;
            Ok(json_content(&clips_json(&[c.id], &after)))
        }

        "set_transform" => {
            let c = resolve_clip(args, &p)?.clone();
            if !c.is_transformable() {
                return Err("Only video, photo, or solid clips can be transformed.".into());
            }
            let mut tf = if arg_bool(args, "reset") == Some(true) {
                ClipTransform::default()
            } else {
                c.transform.unwrap_or_default()
            };
            if let Some(s) = arg_f64(args, "scale") {
                tf.scale = s.clamp(ClipTransform::SCALE_MIN, ClipTransform::SCALE_MAX);
            }
            if let Some(x) = arg_f64(args, "x") { tf.x = x.clamp(-5.0, 5.0); }
            if let Some(y) = arg_f64(args, "y") { tf.y = y.clamp(-5.0, 5.0); }
            if let Some(z) = arg_str(args, "zoom") {
                match z {
                    "off" => tf.zoom = None,
                    "in" | "in_out" | "out" => {
                        let mode = match z {
                            "in" => ZoomMode::ZoomIn,
                            "out" => ZoomMode::ZoomOut,
                            _ => ZoomMode::InOut,
                        };
                        if arg_f64(args, "scale").is_none() && tf.scale <= 1.01 {
                            tf.scale = 2.0;
                        }
                        let mut mv = ZoomMove::starter(mode, c.duration);
                        let span = arg_f64(args, "zoom_seconds")
                            .map(|v| v.clamp(0.05, if mode == ZoomMode::InOut { c.duration / 2.0 } else { c.duration }))
                            .unwrap_or(if mv.p2 > mv.p1 { mv.p2 - mv.p1 } else { mv.p4 - mv.p3 });
                        let start = arg_f64(args, "zoom_start");
                        match mode {
                            ZoomMode::ZoomIn => { mv.p1 = start.unwrap_or(0.0); mv.p2 = mv.p1 + span; mv.p3 = c.duration; mv.p4 = c.duration; }
                            ZoomMode::ZoomOut => { mv.p1 = 0.0; mv.p2 = 0.0; mv.p3 = start.unwrap_or(c.duration - span); mv.p4 = mv.p3 + span; }
                            ZoomMode::InOut => { mv.p1 = start.unwrap_or(0.0); mv.p2 = mv.p1 + span; mv.p3 = mv.p2.max(c.duration - span); mv.p4 = c.duration; }
                        }
                        if let Some(sm) = arg_bool(args, "zoom_smooth") { mv.smooth = sm; }
                        if let Some(fr) = arg_f64(args, "zoom_from") {
                            let cl = fr.clamp(ClipTransform::SCALE_MIN, ClipTransform::SCALE_MAX);
                            mv.from = if (cl - 1.0).abs() < 1e-4 { None } else { Some(cl) };
                        }
                        mv.fit(c.duration);
                        tf.zoom = Some(mv);
                    }
                    _ => return Err("zoom is in, in_out, out or off.".into()),
                }
            }
            if let Some(fx) = arg_f64(args, "focus_x") {
                tf.x = (-(fx.clamp(0.0, 1.0) - 0.5) * tf.scale).clamp(-5.0, 5.0);
            }
            if let Some(fy) = arg_f64(args, "focus_y") {
                tf.y = (-(fy.clamp(0.0, 1.0) - 0.5) * tf.scale).clamp(-5.0, 5.0);
            }
            for (prefix, is_x) in [("x", true), ("y", false)] {
                if let Some(m) = arg_str(args, &format!("{prefix}_move")) {
                    let parsed = match m {
                        "off" => None,
                        "in" | "in_out" | "out" => {
                            let mode = match m {
                                "in" => ZoomMode::ZoomIn,
                                "out" => ZoomMode::ZoomOut,
                                _ => ZoomMode::InOut,
                            };
                            let from = arg_f64(args, &format!("{prefix}_from")).unwrap_or(0.0);
                            let mut am = AxisMove::starter(mode, from, c.duration);
                            if let Some(sm) = arg_bool(args, &format!("{prefix}_smooth")) { am.smooth = sm; }
                            am.fit(c.duration);
                            Some(am)
                        }
                        _ => return Err(format!("{prefix}_move is in, in_out, out or off.")),
                    };
                    if is_x { tf.x_move = parsed; } else { tf.y_move = parsed; }
                }
            }
            tf.clamp_offsets();
            let final_tf = if tf.is_identity() { None } else { Some(tf) };
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                "Transform",
                Some(c.id),
                Some(c.start),
                Some(track_name(c.track_id, &p)),
                move |q| {
                    if let Some(i) = q.clip_index(c.id) {
                        q.clips[i].transform = final_tf;
                    }
                },
            )?;
            Ok(json_content(&clips_json(&[c.id], &after)))
        }

        "set_title_style" => {
            let mut raw_ids: Vec<String> = args
                .get("clip_ids")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            if raw_ids.is_empty() {
                if let Some(s) = arg_str(args, "clip_id") {
                    raw_ids.push(s.to_string());
                }
            }
            if raw_ids.is_empty() {
                return Err("clip_id or clip_ids is needed.".into());
            }
            let mut ids = Vec::new();
            for s in &raw_ids {
                let id = Uuid::parse_str(s).map_err(|_| format!("Invalid clip id {s}."))?;
                let c = p.clip(id).ok_or_else(|| format!("No clip {s}."))?;
                if c.kind != ClipKind::Text {
                    return Err(format!("{} isn't a title.", p.clip_name(c)));
                }
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            let text_val = arg_str(args, "text").map(str::to_string);
            let font_val = arg_str(args, "font").map(|f| {
                if f.eq_ignore_ascii_case("system") { String::new() } else { f.to_string() }
            });
            let color_val = parse_hex_color(args.get("color"))?;
            let size_val = arg_f64(args, "size").map(|v| v.clamp(12.0, 600.0));
            let bold_val = arg_bool(args, "bold");
            let x_val = arg_f64(args, "x").map(|v| v.clamp(0.0, 1.0));
            let y_val = arg_f64(args, "y").map(|v| v.clamp(0.0, 1.0));
            let tracking_val = arg_f64(args, "tracking").map(|v| v.clamp(-50.0, 100.0));
            let outline_on = arg_bool(args, "outline");
            let outline_color = parse_hex_color(args.get("outline_color"))?;
            let outline_width = arg_f64(args, "outline_width").map(|v| v.clamp(1.0, 40.0));
            let shadow_on = arg_bool(args, "shadow");
            let shadow_color = parse_hex_color(args.get("shadow_color"))?;
            let shadow_opacity = arg_f64(args, "shadow_opacity").map(|v| v.clamp(0.0, 1.0));
            let shadow_blur = arg_f64(args, "shadow_blur").map(|v| v.clamp(0.0, 60.0));
            let shadow_dist = arg_f64(args, "shadow_distance").map(|v| v.clamp(0.0, 60.0));
            let shadow_angle = arg_f64(args, "shadow_angle").map(|a| a.rem_euclid(360.0));

            let ids_clone = ids.clone();
            let first = ids.first().copied();
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                "Title style",
                first,
                first.and_then(|id| p.clip(id).map(|c| c.start)),
                None,
                move |q| {
                    for id in &ids_clone {
                        if let Some(i) = q.clip_index(*id) {
                            let ts: &mut TextStyle = &mut q.clips[i].text;
                            if let Some(t) = &text_val { ts.string = t.clone(); }
                            if let Some(f) = &font_val { ts.font_name = f.clone(); }
                            if let Some(c) = color_val { ts.color = c; }
                            if let Some(s) = size_val { ts.size = s; }
                            if let Some(b) = bold_val { ts.bold = b; }
                            if let Some(x) = x_val { ts.x = x; }
                            if let Some(y) = y_val { ts.y = y; }
                            if let Some(tr) = tracking_val { ts.tracking = if tr == 0.0 { None } else { Some(tr) }; }
                            if outline_on.is_some() || outline_color.is_some() || outline_width.is_some() {
                                let mut o = ts.outline.clone().unwrap_or_default();
                                o.on = outline_on.unwrap_or(true);
                                if let Some(oc) = outline_color { o.color = oc; }
                                if let Some(ow) = outline_width { o.width = ow; }
                                ts.outline = Some(o);
                            }
                            if shadow_on.is_some() || shadow_color.is_some() || shadow_opacity.is_some()
                                || shadow_blur.is_some() || shadow_dist.is_some() || shadow_angle.is_some()
                            {
                                let mut sh = ts.shadow.clone().unwrap_or_default();
                                sh.on = shadow_on.unwrap_or(true);
                                if let Some(sc) = shadow_color { sh.color = sc; }
                                if let Some(so) = shadow_opacity { sh.opacity = so; }
                                if let Some(sb) = shadow_blur { sh.blur = sb; }
                                if let Some(sd) = shadow_dist { sh.distance = sd; }
                                if let Some(sa) = shadow_angle { sh.angle = Some(sa); }
                                ts.shadow = Some(sh);
                            }
                        }
                    }
                },
            )?;
            Ok(json_content(&clips_json(&ids, &after)))
        }

        "freeze_frame" => {
            let c = resolve_clip(args, &p)?.clone();
            if c.kind != ClipKind::Video || c.is_freeze() {
                return Err("Freeze frames are made from a video clip.".into());
            }
            let at = p.snap_frame(arg_f64(args, "at").unwrap_or(c.start + c.duration * 0.5));
            if !(at > c.start && at < c.end()) {
                return Err("at must be inside the clip.".into());
            }
            let hold = arg_f64(args, "seconds").unwrap_or(2.0).max(1.0 / p.fps);
            let mut src = c.source_time(at);
            if c.plays_backwards() {
                if let Some(len) = p.asset(c.asset_id).map(|a| a.duration) {
                    src = (len - src - 0.001).max(0.0);
                }
            }
            let made_id = Uuid::new_v4();
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                "Freeze frame",
                Some(made_id),
                Some(at),
                Some(track_name(c.track_id, &p)),
                move |q| {
                    let group = q.linked(&[c.id].into_iter().collect());
                    q.split(&group, at);
                    let tracks: HashSet<Uuid> = q
                        .clips
                        .iter()
                        .filter(|x| group.contains(&x.id))
                        .map(|x| x.track_id)
                        .collect();
                    let seeds: HashSet<Uuid> = q
                        .clips
                        .iter()
                        .filter(|x| tracks.contains(&x.track_id) && x.start >= at - 1e-6)
                        .map(|x| x.id)
                        .collect();
                    let shifting = q.unlocked(&q.linked(&seeds));
                    for cl in &mut q.clips {
                        if shifting.contains(&cl.id) {
                            cl.start += hold;
                        }
                    }
                    let mut f = Clip::new(c.track_id, ClipKind::Video, c.asset_id, at, hold);
                    f.id = made_id;
                    f.source_start = src;
                    f.freeze = Some(true);
                    f.grade = c.grade.clone();
                    f.transform = c.transform;
                    q.clips.push(f);
                    let mut keep = shifting;
                    keep.insert(made_id);
                    q.resolve_overlaps(&keep);
                },
            )?;
            Ok(json_content(&clips_json(&[made_id], &after)))
        }

        "reverse_clip" => {
            let c = resolve_clip(args, &p)?.clone();
            if !c.plays_source() || c.reversed_from.is_some() {
                return Err("Only video and sound from a file can be reversed.".into());
            }
            let group = p.unlocked(&p.linked(&[c.id].into_iter().collect()));
            let group_vec: Vec<Uuid> = group.iter().copied().collect();
            let backwards = !c.plays_backwards();
            if backwards {
                for m in &p.clips {
                    if group.contains(&m.id) && m.kind == ClipKind::Audio {
                        if let Some(aid) = m.asset_id {
                            backend.prepare_reversed_audio(aid);
                        }
                    }
                }
            }
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                if backwards { "Reverse" } else { "Forwards" },
                Some(c.id),
                Some(c.start),
                Some(track_name(c.track_id, &p)),
                move |q| {
                    let asset_durs: HashMap<Uuid, f64> =
                        q.assets.iter().map(|a| (a.id, a.duration)).collect();
                    for cl in &mut q.clips {
                        if group.contains(&cl.id) && cl.plays_source() && cl.reversed_from.is_none() {
                            if let Some(len) = cl.asset_id.and_then(|id| asset_durs.get(&id).copied()) {
                                cl.source_start = (len - (cl.source_start + cl.source_length())).max(0.0);
                                cl.ramp = cl.ramp.map(|r| r.mirrored(len));
                                cl.reversed = if backwards { Some(true) } else { None };
                            }
                        }
                    }
                },
            )?;
            Ok(json_content(&clips_json(&group_vec, &after)))
        }

        "detach_audio" => {
            let c = resolve_clip(args, &p)?.clone();
            if c.link_id.is_none() {
                return Err("That clip isn't linked to anything.".into());
            }
            let group = p.linked(&[c.id].into_iter().collect());
            let group_vec: Vec<Uuid> = group.iter().copied().collect();
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                "Detach audio",
                Some(c.id),
                Some(c.start),
                Some(track_name(c.track_id, &p)),
                move |q| q.unlink(&group),
            )?;
            Ok(json_content(&clips_json(&group_vec, &after)))
        }

        "duplicate_clip" => {
            let c = resolve_clip(args, &p)?.clone();
            let group_ids = p.linked(&[c.id].into_iter().collect());
            let group: Vec<Clip> = p
                .clips
                .iter()
                .filter(|x| group_ids.contains(&x.id))
                .cloned()
                .collect();
            let t0 = group.iter().map(|x| x.start).fold(f64::INFINITY, f64::min);
            let default_at = group.iter().map(|x| x.end()).fold(0.0_f64, f64::max);
            let at = p.snap_frame(arg_f64(args, "start").unwrap_or(default_at).max(0.0));
            let mut links: HashMap<Uuid, Uuid> = HashMap::new();
            let copies: Vec<Clip> = group
                .into_iter()
                .map(|mut orig| {
                    orig.id = Uuid::new_v4();
                    if let Some(l) = orig.link_id {
                        orig.link_id = Some(*links.entry(l).or_insert_with(Uuid::new_v4));
                    }
                    orig.start = at + (orig.start - t0);
                    orig
                })
                .collect();
            let copy_ids: Vec<Uuid> = copies.iter().map(|x| x.id).collect();
            let kept_set: HashSet<Uuid> = copy_ids.iter().copied().collect();
            let first = copy_ids.first().copied();
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                "Duplicate clip",
                first,
                Some(at),
                Some(track_name(c.track_id, &p)),
                move |q| {
                    let keep: HashSet<Uuid> = copies.iter().map(|x| x.id).collect();
                    q.clips.extend(copies);
                    q.resolve_overlaps(&keep);
                },
            )?;
            let overwrote = compute_overwrote(&p, &after, &kept_set);
            if overwrote.is_empty() {
                Ok(json_content(&clips_json(&copy_ids, &after)))
            } else {
                Ok(json_content(&json!({
                    "clips": clips_json(&copy_ids, &after),
                    "overwrote": overwrote,
                })))
            }
        }

        "set_track" => {
            let tn = arg_str(args, "track").ok_or_else(|| "track is needed (V1, A1...).".to_string())?;
            let up = tn.trim().to_uppercase();
            let kind = if up.starts_with('V') {
                TrackKind::Video
            } else if up.starts_with('A') {
                TrackKind::Audio
            } else {
                return Err(format!("Unknown track {tn}."));
            };
            let idx: usize = up[1..]
                .parse()
                .ok()
                .filter(|&i| i >= 1 && i <= p.tracks(kind).len())
                .ok_or_else(|| format!("There's no {tn}."))?;
            let tid = p.tracks(kind)[idx - 1].id;
            let label = arg_str(args, "label").map(str::to_string);
            let hidden = arg_bool(args, "hidden");
            let muted = arg_bool(args, "muted");
            let solo = arg_bool(args, "solo");
            let locked = arg_bool(args, "locked");
            let gain = arg_f64(args, "gain_db").map(|v| v.clamp(-60.0, 12.0));
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                &format!("Track {up}"),
                None,
                None,
                Some(up.clone()),
                move |q| {
                    let edit = |t: &mut Track| {
                        if let Some(l) = &label {
                            t.name = if l.trim().is_empty() { None } else { Some(l.trim().to_string()) };
                        }
                        if let Some(v) = hidden { t.hidden = v; }
                        if let Some(v) = muted { t.muted = v; }
                        if let Some(v) = solo { t.solo = v; }
                        if let Some(v) = locked { t.locked = v; }
                        if let Some(v) = gain { t.gain_db = v; }
                    };
                    if let Some(t) = q.video_tracks.iter_mut().find(|t| t.id == tid) { edit(t); }
                    if let Some(t) = q.audio_tracks.iter_mut().find(|t| t.id == tid) { edit(t); }
                },
            )?;
            let tr = &after.tracks(kind)[idx - 1];
            Ok(json_content(&json!({
                "track": up,
                "label": tr.name.clone().unwrap_or_default(),
                "hidden": tr.hidden,
                "muted": tr.muted,
                "solo": tr.solo,
                "locked": tr.locked,
                "gain_db": round3(tr.gain_db),
            })))
        }

        "add_solid" => {
            let color = parse_hex_color(args.get("color"))?.unwrap_or(Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 });
            let start = p.snap_frame(arg_f64(args, "start").unwrap_or(0.0).max(0.0));
            let duration = p.snap_frame(arg_f64(args, "duration").unwrap_or(3.0).max(1.0 / p.fps));
            let mut new_track: Option<Track> = None;
            let track_id = if let Some(tn) = arg_str(args, "track") {
                resolve_track(tn, &p, TrackKind::Video)?
            } else if let Some(free) = p.video_tracks.iter().find(|t| {
                !t.locked
                    && !p
                        .clips
                        .iter()
                        .any(|c| c.track_id == t.id && c.start < start + duration && c.end() > start)
            }) {
                free.id
            } else {
                let tr = Track::new(TrackKind::Video);
                let id = tr.id;
                new_track = Some(tr);
                id
            };
            let mut solid = Clip::new(track_id, ClipKind::Solid, None, start, duration);
            solid.color = color;
            let sid = solid.id;
            let kept_set: HashSet<Uuid> = [sid].into_iter().collect();
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                "Add solid",
                Some(sid),
                Some(start),
                None,
                move |q| {
                    if let Some(tr) = new_track {
                        q.video_tracks.push(tr);
                    }
                    let keep: HashSet<Uuid> = [sid].into_iter().collect();
                    q.clips.push(solid);
                    q.resolve_overlaps(&keep);
                },
            )?;
            let overwrote = compute_overwrote(&p, &after, &kept_set);
            if overwrote.is_empty() {
                Ok(json_content(&clips_json(&[sid], &after)))
            } else {
                Ok(json_content(&json!({
                    "clips": clips_json(&[sid], &after),
                    "overwrote": overwrote,
                })))
            }
        }

        "set_solid_color" => {
            let c = resolve_clip(args, &p)?.clone();
            if c.kind != ClipKind::Solid {
                return Err("That clip isn't a solid.".into());
            }
            let color = parse_hex_color(args.get("color"))?
                .ok_or_else(|| "color is needed, like #000000.".to_string())?;
            let after = apply_mutation(
                backend,
                draft,
                client_name,
                name,
                "Solid color",
                Some(c.id),
                Some(c.start),
                Some(track_name(c.track_id, &p)),
                move |q| {
                    if let Some(i) = q.clip_index(c.id) {
                        q.clips[i].color = color;
                    }
                },
            )?;
            Ok(json_content(&clips_json(&[c.id], &after)))
        }

        _ => Err(format!("No tool called {name}.")),
    }
}
