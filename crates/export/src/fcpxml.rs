//! Exact Rust port of `Engine/FCPXMLExporter.swift`:
//! Exports an EditMW / Editroom `Project` as Final Cut Pro XML (FCPXML 1.10),
//! compatible with Final Cut Pro and DaVinci Resolve.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use editroom_core::{Clip, ClipKind, Marker, MediaAsset, MediaKind, Project, Track, Transition};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rational {
    num: i64,
    den: i64,
}

impl Rational {
    fn new(n: i64, d: i64) -> Self {
        let d = d.max(1);
        let g = gcd(n.unsigned_abs(), d as u64) as i64;
        Self {
            num: n / g,
            den: d / g,
        }
    }

    fn seconds(self) -> f64 {
        self.num as f64 / self.den as f64
    }

    fn fcpxml(self) -> String {
        if self.num == 0 {
            "0s".to_string()
        } else if self.den == 1 {
            format!("{}s", self.num)
        } else {
            format!("{}/{}s", self.num, self.den)
        }
    }

    fn frame_duration(fps: f64) -> Self {
        const CANDIDATES: &[(f64, i64, i64)] = &[
            (23.976, 1001, 24000),
            (24.0, 100, 2400),
            (25.0, 100, 2500),
            (29.97, 1001, 30000),
            (30.0, 100, 3000),
            (50.0, 100, 5000),
            (59.94, 1001, 60000),
            (60.0, 100, 6000),
            (120.0, 100, 12000),
        ];
        for &(cand, n, d) in CANDIDATES {
            if (cand - fps).abs() < 0.05 {
                return Self::new(n, d);
            }
        }
        let r = fps.round().max(1.0) as i64;
        Self::new(100, r * 100)
    }

    fn from_seconds(s: f64) -> Self {
        Self::new((s * 60000.0).round() as i64, 60000)
    }

    fn add(self, r: Self) -> Self {
        Self::new(self.num * r.den + r.num * self.den, self.den * r.den)
    }

    fn sub(self, r: Self) -> Self {
        Self::new(self.num * r.den - r.num * self.den, self.den * r.den)
    }
}

impl Ord for Rational {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.num as i128 * other.den as i128).cmp(&(other.num as i128 * self.den as i128))
    }
}

impl PartialOrd for Rational {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a.max(1)
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn fmt_num(v: f64) -> String {
    let rounded = (v * 1000.0).round() / 1000.0;
    if (rounded - rounded.round()).abs() < 1e-6 {
        return format!("{}", rounded.round() as i64);
    }
    let s = format!("{rounded:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn fmt_fps(fps: f64) -> String {
    if (fps - fps.round()).abs() < 0.01 {
        format!("{}", fps.round() as i64)
    } else {
        format!("{fps:.2}")
    }
}

fn path_to_file_url(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let mut encoded = String::with_capacity(normalized.len() + 16);
    if normalized.starts_with('/') {
        encoded.push_str("file://");
    } else {
        encoded.push_str("file:///");
    }
    for b in normalized.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' | b':' => {
                encoded.push(b as char);
            }
            _ => encoded.push_str(&format!("%{b:02X}")),
        }
    }
    encoded
}

/// Writes UTF-8 FCPXML 1.10 to `path`.
pub fn export_fcpxml(project: &Project, title: &str, path: impl AsRef<Path>) -> Result<(), String> {
    let xml = generate_fcpxml(project, title);
    std::fs::write(path, xml.as_bytes()).map_err(|e| format!("write FCPXML failed: {e}"))
}

/// Generates a complete FCPXML 1.10 document string (exact port of `FCPXMLExporter.generate`).
pub fn generate_fcpxml(project: &Project, title: &str) -> String {
    let seq_name = if title.trim().is_empty() {
        "Untitled"
    } else {
        title
    };
    let seq_fd = Rational::frame_duration(project.fps);
    let total_dur = project.duration().max(seq_fd.seconds());
    let total_frames = ((total_dur / seq_fd.seconds()).round() as i64).max(1);
    let seq_duration = Rational::new(total_frames * seq_fd.num, seq_fd.den);

    // Pair linked video + audio clips with matching timing so they emit as one `<asset-clip>`
    let mut linked_audio_by_video: HashMap<Uuid, &Clip> = HashMap::new();
    let mut consumed_audio_ids: HashSet<Uuid> = HashSet::new();
    let audio_clips: Vec<&Clip> = project
        .clips
        .iter()
        .filter(|c| c.kind == ClipKind::Audio)
        .collect();
    for v in project.clips.iter().filter(|c| c.kind == ClipKind::Video) {
        let (Some(link), Some(aid)) = (v.link_id, v.asset_id) else {
            continue;
        };
        if let Some(a) = audio_clips.iter().copied().find(|a| {
            a.link_id == Some(link)
                && a.asset_id == Some(aid)
                && !consumed_audio_ids.contains(&a.id)
                && (a.start - v.start).abs() < 1e-4
                && (a.duration - v.duration).abs() < 1e-4
                && (a.source_start - v.source_start).abs() < 1e-4
                && (a.speed - v.speed).abs() < 1e-4
                && a.plays_backwards() == v.plays_backwards()
                && !a.is_freeze()
                && !v.is_freeze()
        }) {
            linked_audio_by_video.insert(v.id, a);
            consumed_audio_ids.insert(a.id);
        }
    }

    let video_track_idx: HashMap<Uuid, usize> = project
        .video_tracks
        .iter()
        .enumerate()
        .map(|(i, t)| (t.id, i))
        .collect();
    let audio_track_idx: HashMap<Uuid, usize> = project
        .audio_tracks
        .iter()
        .enumerate()
        .map(|(i, t)| (t.id, i))
        .collect();
    let video_track_by_id: HashMap<Uuid, &Track> =
        project.video_tracks.iter().map(|t| (t.id, t)).collect();
    let audio_track_by_id: HashMap<Uuid, &Track> =
        project.audio_tracks.iter().map(|t| (t.id, t)).collect();

    let mut next_res_id = 2usize;
    let mut alloc_id = || {
        let id = format!("r{next_res_id}");
        next_res_id += 1;
        id
    };

    let used_asset_ids: HashSet<Uuid> = project.clips.iter().filter_map(|c| c.asset_id).collect();
    let mut used_assets: Vec<&MediaAsset> = Vec::new();
    let mut asset_res_id: HashMap<Uuid, String> = HashMap::new();
    let mut asset_fmt_id: HashMap<Uuid, String> = HashMap::new();
    for asset in &project.assets {
        if !used_asset_ids.contains(&asset.id) {
            continue;
        }
        used_assets.push(asset);
        if matches!(asset.kind, MediaKind::Video | MediaKind::Image) {
            if asset.width == project.width
                && asset.height == project.height
                && (asset.fps - project.fps).abs() < 0.05
            {
                asset_fmt_id.insert(asset.id, "r1".to_string());
            } else {
                asset_fmt_id.insert(asset.id, alloc_id());
            }
        }
        asset_res_id.insert(asset.id, alloc_id());
    }

    let needs_dissolve = project.clips.iter().any(|c| c.transition_in.is_some());
    let needs_title = project.clips.iter().any(|c| c.kind == ClipKind::Text);
    let needs_solid = project.clips.iter().any(|c| c.kind == ClipKind::Solid);
    let dissolve_id = needs_dissolve.then(&mut alloc_id);
    let title_id = needs_title.then(&mut alloc_id);
    let solid_id = needs_solid.then(&mut alloc_id);

    let v1_id = project.video_tracks.first().map(|t| t.id);
    let mut v1_clips: Vec<&Clip> = project
        .clips
        .iter()
        .filter(|c| c.kind != ClipKind::Audio && Some(c.track_id) == v1_id)
        .collect();
    v1_clips.sort_by(|a, b| a.start.total_cmp(&b.start));

    let mut connected: Vec<(&Clip, i32)> = Vec::new();
    for clip in &project.clips {
        if clip.kind == ClipKind::Audio {
            if consumed_audio_ids.contains(&clip.id) {
                continue;
            }
            let idx = *audio_track_idx.get(&clip.track_id).unwrap_or(&0) as i32;
            connected.push((clip, -(idx + 1)));
        } else if Some(clip.track_id) != v1_id {
            let idx = *video_track_idx.get(&clip.track_id).unwrap_or(&1) as i32;
            connected.push((clip, idx.max(1)));
        }
    }
    connected.sort_by(|a, b| {
        if (a.0.start - b.0.start).abs() > 1e-6 {
            a.0.start.total_cmp(&b.0.start)
        } else {
            a.1.cmp(&b.1)
        }
    });

    let snap = |seconds: f64| -> Rational {
        let frames = (seconds.max(0.0) / seq_fd.seconds()).round() as i64;
        Rational::new(frames * seq_fd.num, seq_fd.den)
    };

    struct SpineSegment<'a> {
        offset: Rational,
        duration: Rational,
        clip: Option<&'a Clip>,
        transition_in: Option<Transition>,
        children: Vec<(&'a Clip, i32)>,
        markers: Vec<&'a Marker>,
    }

    let mut segments: Vec<SpineSegment<'_>> = Vec::new();
    let mut cursor = Rational::new(0, seq_fd.den);
    for clip in v1_clips {
        let start = snap(clip.start);
        let min_end = Rational::new(start.num + seq_fd.num, seq_fd.den);
        let end = min_end.max(snap(clip.end()));
        if start > cursor {
            segments.push(SpineSegment {
                offset: cursor,
                duration: start.sub(cursor),
                clip: None,
                transition_in: None,
                children: Vec::new(),
                markers: Vec::new(),
            });
            cursor = start;
        }
        let actual_start = start.max(cursor);
        let dur = seq_fd.max(end.sub(actual_start));
        let trans = if clip.transition_in.is_some()
            && segments.last().is_some_and(|s| s.clip.is_some())
        {
            clip.transition_in
        } else {
            None
        };
        segments.push(SpineSegment {
            offset: actual_start,
            duration: dur,
            clip: Some(clip),
            transition_in: trans,
            children: Vec::new(),
            markers: Vec::new(),
        });
        cursor = actual_start.add(dur);
    }
    if cursor < seq_duration {
        segments.push(SpineSegment {
            offset: cursor,
            duration: seq_duration.sub(cursor),
            clip: None,
            transition_in: None,
            children: Vec::new(),
            markers: Vec::new(),
        });
    }
    if segments.is_empty() {
        segments.push(SpineSegment {
            offset: Rational::new(0, seq_fd.den),
            duration: seq_duration,
            clip: None,
            transition_in: None,
            children: Vec::new(),
            markers: Vec::new(),
        });
    }

    for item in connected {
        let t = snap(item.0.start);
        let idx = segments
            .iter()
            .rposition(|s| s.offset <= t)
            .unwrap_or(0);
        segments[idx].children.push(item);
    }

    if let Some(markers) = &project.markers {
        let mut sorted: Vec<&Marker> = markers.iter().collect();
        sorted.sort_by(|a, b| a.time.total_cmp(&b.time));
        for m in sorted {
            let t = snap(m.time);
            let idx = segments
                .iter()
                .rposition(|s| s.offset <= t)
                .unwrap_or(0);
            segments[idx].markers.push(m);
        }
    }

    let emit_clip = |clip: &Clip,
                     offset: Rational,
                     duration: Rational,
                     lane: Option<i32>,
                     nested_xml: &str,
                     indent: &str|
     -> String {
        let lane_attr = lane
            .map(|l| format!(" lane=\"{l}\""))
            .unwrap_or_default();
        let enabled_attr = if clip.kind == ClipKind::Audio {
            let audible = audio_track_by_id
                .get(&clip.track_id)
                .map(|t| project.is_audible(t))
                .unwrap_or(true);
            if audible { "" } else { " enabled=\"0\"" }
        } else {
            let hidden = video_track_by_id
                .get(&clip.track_id)
                .is_some_and(|t| t.hidden);
            if hidden { " enabled=\"0\"" } else { "" }
        };

        let mut inner = String::new();
        if clip.is_transformable() {
            if let Some(tr) = clip.transform.filter(|t| !t.is_identity()) {
                let aspect = project.width as f64 / project.height.max(1) as f64;
                let px = tr.x * 100.0 * aspect;
                let py = -tr.y * 100.0;
                inner.push_str(&format!(
                    "{indent}    <adjust-transform position=\"{} {}\" scale=\"{} {}\"/>\n",
                    fmt_num(px),
                    fmt_num(py),
                    fmt_num(tr.scale),
                    fmt_num(tr.scale)
                ));
            }
        }
        if clip.is_freeze() || (clip.plays_source() && (clip.speed - 1.0).abs() > 1e-4) {
            let src_start = Rational::from_seconds(clip.source_start);
            let src_end = if clip.is_freeze() {
                src_start
            } else {
                Rational::from_seconds(clip.source_start + clip.duration * clip.speed)
            };
            inner.push_str(&format!("{indent}    <timeMap>\n"));
            inner.push_str(&format!(
                "{indent}        <timept time=\"0s\" value=\"{}\" interp=\"smooth2\"/>\n",
                src_start.fcpxml()
            ));
            inner.push_str(&format!(
                "{indent}        <timept time=\"{}\" value=\"{}\" interp=\"smooth2\"/>\n",
                duration.fcpxml(),
                src_end.fcpxml()
            ));
            inner.push_str(&format!("{indent}    </timeMap>\n"));
        }

        let append_vol = |inner: &mut String, gain_db: f64, muted: bool| {
            if muted {
                inner.push_str(&format!("{indent}    <adjust-volume amount=\"-96dB\"/>\n"));
            } else if gain_db.abs() > 0.05 {
                inner.push_str(&format!(
                    "{indent}    <adjust-volume amount=\"{}dB\"/>\n",
                    fmt_num(gain_db)
                ));
            }
        };

        match clip.kind {
            ClipKind::Text => {
                let ref_id = title_id.as_deref().unwrap_or("rTitle");
                let uid_str = clip.id.to_string().to_uppercase();
                let style_id = format!("ts_{}", &uid_str[..8]);
                let text = xml_escape(&clip.text.string);
                let font = xml_escape(if clip.text.font_name.is_empty() {
                    "Helvetica"
                } else {
                    &clip.text.font_name
                });
                let size = fmt_num(clip.text.size);
                let col = format!(
                    "{} {} {} {}",
                    fmt_num(clip.text.color.r),
                    fmt_num(clip.text.color.g),
                    fmt_num(clip.text.color.b),
                    fmt_num(clip.text.color.a)
                );
                let bold_attr = if clip.text.bold { " bold=\"1\"" } else { "" };
                let mut out = format!(
                    "{indent}<title ref=\"{ref_id}\"{lane_attr} offset=\"{}\" name=\"{text}\" duration=\"{}\" start=\"0s\"{enabled_attr}>\n",
                    offset.fcpxml(),
                    duration.fcpxml()
                );
                out.push_str(&format!("{indent}    <text>\n"));
                out.push_str(&format!(
                    "{indent}        <text-style ref=\"{style_id}\">{text}</text-style>\n"
                ));
                out.push_str(&format!("{indent}    </text>\n"));
                out.push_str(&format!("{indent}    <text-style-def id=\"{style_id}\">\n"));
                out.push_str(&format!(
                    "{indent}        <text-style font=\"{font}\" fontSize=\"{size}\" fontColor=\"{col}\"{bold_attr} alignment=\"center\"/>\n"
                ));
                out.push_str(&format!("{indent}    </text-style-def>\n"));
                out.push_str(&inner);
                out.push_str(nested_xml);
                out.push_str(&format!("{indent}</title>\n"));
                out
            }
            ClipKind::Solid => {
                let ref_id = solid_id.as_deref().unwrap_or("rSolid");
                let col = format!(
                    "{} {} {} {}",
                    fmt_num(clip.color.r),
                    fmt_num(clip.color.g),
                    fmt_num(clip.color.b),
                    fmt_num(clip.color.a)
                );
                let mut out = format!(
                    "{indent}<video ref=\"{ref_id}\"{lane_attr} offset=\"{}\" name=\"Solid\" duration=\"{}\" start=\"0s\"{enabled_attr}>\n",
                    offset.fcpxml(),
                    duration.fcpxml()
                );
                out.push_str(&format!(
                    "{indent}    <param name=\"Color\" key=\"9999/999166631/999166633/5/999166635\" value=\"{col}\"/>\n"
                ));
                out.push_str(&inner);
                out.push_str(nested_xml);
                out.push_str(&format!("{indent}</video>\n"));
                out
            }
            ClipKind::Image => {
                let (Some(aid), Some(ref_id), Some(asset)) = (
                    clip.asset_id,
                    clip.asset_id.and_then(|id| asset_res_id.get(&id)),
                    project.asset(clip.asset_id),
                ) else {
                    return format!(
                        "{indent}<gap offset=\"{}\" duration=\"{}\"/>\n",
                        offset.fcpxml(),
                        duration.fcpxml()
                    );
                };
                let _ = aid;
                let name = xml_escape(&asset.name);
                if inner.is_empty() && nested_xml.is_empty() {
                    format!(
                        "{indent}<video ref=\"{ref_id}\"{lane_attr} offset=\"{}\" name=\"{name}\" duration=\"{}\" start=\"0s\"{enabled_attr}/>\n",
                        offset.fcpxml(),
                        duration.fcpxml()
                    )
                } else {
                    format!(
                        "{indent}<video ref=\"{ref_id}\"{lane_attr} offset=\"{}\" name=\"{name}\" duration=\"{}\" start=\"0s\"{enabled_attr}>\n{inner}{nested_xml}{indent}</video>\n",
                        offset.fcpxml(),
                        duration.fcpxml()
                    )
                }
            }
            ClipKind::Video => {
                let (Some(aid), Some(ref_id), Some(asset)) = (
                    clip.asset_id,
                    clip.asset_id.and_then(|id| asset_res_id.get(&id)),
                    project.asset(clip.asset_id),
                ) else {
                    return format!(
                        "{indent}<gap offset=\"{}\" duration=\"{}\"/>\n",
                        offset.fcpxml(),
                        duration.fcpxml()
                    );
                };
                let name = xml_escape(&asset.name);
                let src_start = if clip.is_freeze() {
                    Rational::new(0, seq_fd.den)
                } else {
                    snap(clip.source_start)
                };
                let tag = if let Some(la) = linked_audio_by_video.get(&clip.id) {
                    let tr = audio_track_by_id.get(&la.track_id).copied();
                    let audible = tr.map(|t| project.is_audible(t)).unwrap_or(true);
                    let total_db = la.gain_db + tr.map(|t| t.gain_db).unwrap_or(0.0);
                    append_vol(&mut inner, total_db, !audible);
                    "asset-clip"
                } else if !asset.has_audio {
                    "asset-clip"
                } else {
                    "video"
                };
                let fmt_attr = asset_fmt_id
                    .get(&aid)
                    .map(|f| format!(" format=\"{f}\""))
                    .unwrap_or_default();
                if inner.is_empty() && nested_xml.is_empty() {
                    format!(
                        "{indent}<{tag} ref=\"{ref_id}\"{lane_attr} offset=\"{}\" name=\"{name}\" duration=\"{}\" start=\"{}\"{fmt_attr}{enabled_attr}/>\n",
                        offset.fcpxml(),
                        duration.fcpxml(),
                        src_start.fcpxml()
                    )
                } else {
                    format!(
                        "{indent}<{tag} ref=\"{ref_id}\"{lane_attr} offset=\"{}\" name=\"{name}\" duration=\"{}\" start=\"{}\"{fmt_attr}{enabled_attr}>\n{inner}{nested_xml}{indent}</{tag}>\n",
                        offset.fcpxml(),
                        duration.fcpxml(),
                        src_start.fcpxml()
                    )
                }
            }
            ClipKind::Audio => {
                let (Some(ref_id), Some(asset)) = (
                    clip.asset_id.and_then(|id| asset_res_id.get(&id)),
                    project.asset(clip.asset_id),
                ) else {
                    return String::new();
                };
                let name = xml_escape(&asset.name);
                let src_start = snap(clip.source_start);
                let tr = audio_track_by_id.get(&clip.track_id).copied();
                let audible = tr.map(|t| project.is_audible(t)).unwrap_or(true);
                let total_db = clip.gain_db + tr.map(|t| t.gain_db).unwrap_or(0.0);
                append_vol(&mut inner, total_db, !audible);
                let tag = if asset.kind == MediaKind::Audio {
                    "asset-clip"
                } else {
                    "audio"
                };
                if inner.is_empty() && nested_xml.is_empty() {
                    format!(
                        "{indent}<{tag} ref=\"{ref_id}\"{lane_attr} offset=\"{}\" name=\"{name}\" duration=\"{}\" start=\"{}\" role=\"dialogue\"{enabled_attr}/>\n",
                        offset.fcpxml(),
                        duration.fcpxml(),
                        src_start.fcpxml()
                    )
                } else {
                    format!(
                        "{indent}<{tag} ref=\"{ref_id}\"{lane_attr} offset=\"{}\" name=\"{name}\" duration=\"{}\" start=\"{}\" role=\"dialogue\"{enabled_attr}>\n{inner}{nested_xml}{indent}</{tag}>\n",
                        offset.fcpxml(),
                        duration.fcpxml(),
                        src_start.fcpxml()
                    )
                }
            }
        }
    };

    // Assemble XML document
    let mut xml = String::with_capacity(4096);
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str("<!DOCTYPE fcpxml>\n");
    xml.push_str("<fcpxml version=\"1.10\">\n");
    xml.push_str("    <resources>\n");
    let color_space = if project.is_hdr() {
        "9-18-9 (Rec. 2020 HLG)"
    } else {
        "1-1-1 (Rec. 709)"
    };
    xml.push_str(&format!(
        "        <format id=\"r1\" name=\"FFVideoFormat{}p{}\" frameDuration=\"{}\" width=\"{}\" height=\"{}\" colorSpace=\"{color_space}\"/>\n",
        project.height,
        fmt_fps(project.fps),
        seq_fd.fcpxml(),
        project.width,
        project.height
    ));

    for asset in &used_assets {
        let Some(fid) = asset_fmt_id.get(&asset.id) else {
            continue;
        };
        if fid == "r1" {
            continue;
        }
        let fd = Rational::frame_duration(if asset.fps > 0.0 {
            asset.fps
        } else {
            project.fps
        });
        xml.push_str(&format!(
            "        <format id=\"{fid}\" frameDuration=\"{}\" width=\"{}\" height=\"{}\"/>\n",
            fd.fcpxml(),
            asset.width.max(2),
            asset.height.max(2)
        ));
    }

    for asset in &used_assets {
        let Some(rid) = asset_res_id.get(&asset.id) else {
            continue;
        };
        let src = xml_escape(&path_to_file_url(asset.effective_path()));
        let name = xml_escape(&asset.name);
        let dur = if asset.kind == MediaKind::Image {
            Rational::new(0, seq_fd.den)
        } else {
            snap(asset.duration.max(seq_fd.seconds()))
        };
        let has_video = matches!(asset.kind, MediaKind::Video | MediaKind::Image);
        let has_audio = asset.kind == MediaKind::Audio || asset.has_audio;
        let mut attrs = format!(
            "id=\"{rid}\" name=\"{name}\" start=\"0s\" duration=\"{}\"",
            dur.fcpxml()
        );
        if has_video {
            attrs.push_str(" hasVideo=\"1\"");
            if let Some(fid) = asset_fmt_id.get(&asset.id) {
                attrs.push_str(&format!(" format=\"{fid}\""));
            }
        }
        if has_audio {
            attrs.push_str(" hasAudio=\"1\" audioSources=\"1\" audioChannels=\"2\" audioRate=\"48000\"");
        }
        xml.push_str(&format!("        <asset {attrs}>\n"));
        xml.push_str(&format!(
            "            <media-rep kind=\"original-media\" src=\"{src}\"/>\n"
        ));
        xml.push_str("        </asset>\n");
    }

    if let Some(id) = &dissolve_id {
        xml.push_str(&format!(
            "        <effect id=\"{id}\" name=\"Cross Dissolve\" uid=\"FxPlug:4731E73A-8DAC-4113-9A30-AE85B1761265\"/>\n"
        ));
    }
    if let Some(id) = &title_id {
        xml.push_str(&format!(
            "        <effect id=\"{id}\" name=\"Basic Title\" uid=\".../Titles.localized/Bumper:Opener.localized/Basic Title.localized/Basic Title.moti\"/>\n"
        ));
    }
    if let Some(id) = &solid_id {
        xml.push_str(&format!(
            "        <effect id=\"{id}\" name=\"Custom\" uid=\".../Generators.localized/Solids.localized/Custom.localized/Custom.motn\"/>\n"
        ));
    }

    xml.push_str("    </resources>\n");
    xml.push_str("    <library>\n");
    xml.push_str(&format!("        <event name=\"{}\">\n", xml_escape(seq_name)));
    xml.push_str(&format!("            <project name=\"{}\">\n", xml_escape(seq_name)));
    xml.push_str(&format!(
        "                <sequence format=\"r1\" duration=\"{}\" tcStart=\"0s\" tcFormat=\"NDF\" audioLayout=\"stereo\" audioRate=\"48k\">\n",
        seq_duration.fcpxml()
    ));
    xml.push_str("                    <spine>\n");

    for seg in &segments {
        if let (Some(trans), Some(did)) = (seg.transition_in, &dissolve_id) {
            let t_dur = seq_fd.max(snap(trans.duration));
            let half = Rational::new(t_dur.num / 2, t_dur.den);
            let t_off = Rational::new(0, seq_fd.den).max(seg.offset.sub(half));
            xml.push_str(&format!(
                "                        <transition name=\"Cross Dissolve\" offset=\"{}\" duration=\"{}\">\n",
                t_off.fcpxml(),
                t_dur.fcpxml()
            ));
            xml.push_str(&format!(
                "                            <filter-video ref=\"{did}\" name=\"Cross Dissolve\"/>\n"
            ));
            xml.push_str("                        </transition>\n");
        }

        let seg_local_start = match seg.clip {
            Some(c) if c.kind == ClipKind::Video && !c.is_freeze() => snap(c.source_start),
            _ => Rational::new(0, seq_fd.den),
        };

        let mut nested = String::new();
        for &(child, lane) in &seg.children {
            let rel_off = seg_local_start.add(snap(child.start).sub(seg.offset));
            let child_dur = seq_fd.max(snap(child.duration));
            nested.push_str(&emit_clip(
                child,
                rel_off,
                child_dur,
                Some(lane),
                "",
                "                            ",
            ));
        }
        for m in &seg.markers {
            let m_start = seg_local_start.add(snap(m.time).sub(seg.offset));
            let label = if m.name.is_empty() { "Marker" } else { &m.name };
            nested.push_str(&format!(
                "                            <marker start=\"{}\" duration=\"{}\" value=\"{}\"/>\n",
                m_start.fcpxml(),
                seq_fd.fcpxml(),
                xml_escape(label)
            ));
        }

        if let Some(clip) = seg.clip {
            xml.push_str(&emit_clip(
                clip,
                seg.offset,
                seg.duration,
                None,
                &nested,
                "                        ",
            ));
        } else if nested.is_empty() {
            xml.push_str(&format!(
                "                        <gap name=\"Gap\" offset=\"{}\" duration=\"{}\" start=\"0s\"/>\n",
                seg.offset.fcpxml(),
                seg.duration.fcpxml()
            ));
        } else {
            xml.push_str(&format!(
                "                        <gap name=\"Gap\" offset=\"{}\" duration=\"{}\" start=\"0s\">\n",
                seg.offset.fcpxml(),
                seg.duration.fcpxml()
            ));
            xml.push_str(&nested);
            xml.push_str("                        </gap>\n");
        }
    }

    xml.push_str("                    </spine>\n");
    xml.push_str("                </sequence>\n");
    xml.push_str("            </project>\n");
    xml.push_str("        </event>\n");
    xml.push_str("    </library>\n");
    xml.push_str("</fcpxml>\n");
    xml
}
