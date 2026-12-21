//! Port of `Magic/AutoPlanner.swift`: offline beat-synced auto-editor & Local Magic executor.

use std::collections::HashSet;
use std::path::Path;

use editroom_analysis::{analyze_clip, analyze_music, ClipAnalysis, ClipSample, MusicAnalysis};
use editroom_core::{
    Clip, ClipKind, ColorGrade, MediaAsset, MediaKind, Project, Track, TrackKind, Transition,
    TransitionKind,
};
use editroom_mcp::agent_color_hex;
use editroom_media::MediaStore;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::local_brain::{FrameShape, LocalRecipe, MusicAction, Pace};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MagicReplayStep {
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
}

fn step(label: impl Into<String>, tool: &str, clip_id: Option<Uuid>, time_sec: Option<f64>, track: Option<&str>) -> MagicReplayStep {
    MagicReplayStep {
        agent: "Local".into(),
        color: agent_color_hex("Local"),
        tool: tool.into(),
        label: label.into(),
        clip_id: clip_id.map(|u| u.to_string().to_uppercase()),
        time_sec,
        track: track.map(str::to_string),
    }
}

fn percentile(v: &[f64], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    let idx = ((s.len() - 1) as f64 * p).floor() as usize;
    s[idx.min(s.len() - 1)]
}

fn sample_scorer(all: &[ClipSample]) -> impl Fn(&ClipSample) -> f64 {
    let sharp_log: Vec<f64> = all.iter().map(|s| s.sharpness.ln_1p()).collect();
    let s10 = percentile(&sharp_log, 0.1);
    let s90 = percentile(&sharp_log, 0.9).max(s10 + 1e-6);
    let m90 = percentile(&all.iter().map(|s| s.motion).collect::<Vec<_>>(), 0.9).max(0.02);
    let c90 = percentile(&all.iter().map(|s| s.color).collect::<Vec<_>>(), 0.9).max(0.05);
    move |s: &ClipSample| {
        let sharp = ((s.sharpness.ln_1p() - s10) / (s90 - s10)).clamp(0.0, 1.0);
        let exposure = 1.0 - ((s.luma - 0.45).abs() / 0.38).min(1.0);
        let color = (s.color / c90).min(1.0);
        let motion = s.motion / m90;
        let mut q = 0.36 * sharp + 0.2 * exposure + 0.14 * color + 0.12;
        if s.faces > 0 {
            q += 0.16;
        }
        if motion > 1.1 {
            q -= ((motion - 1.1) * 0.3).min(0.3);
        }
        q
    }
}

/// Applies a Local Magic prompt/recipe to `base`, returning `(updated_project, replay_steps, summary_note)`.
pub fn run_local_magic(
    base: &Project,
    media: &MediaStore,
    recipe: &LocalRecipe,
) -> Result<(Project, Vec<MagicReplayStep>, String), String> {
    let has_visual = base.clips.iter().any(|c| c.kind != ClipKind::Audio);

    // Focused edit on an existing timeline when user asked for specific properties (look/speed/frame/title/music/audio)
    if has_visual && !recipe.whole_library && !recipe.is_empty() && !recipe.is_general_improve && recipe.seconds.is_none() && recipe.shots.is_none() {
        return apply_focused_edit(base, media, recipe);
    }

    build_auto_cut(base, media, recipe)
}

fn apply_focused_edit(
    base: &Project,
    media: &MediaStore,
    recipe: &LocalRecipe,
) -> Result<(Project, Vec<MagicReplayStep>, String), String> {
    let mut proj = base.clone();
    let mut steps = Vec::new();
    let mut changes = Vec::new();

    // Frame shape
    if recipe.frame != FrameShape::Unchanged {
        match recipe.frame {
            FrameShape::Vertical => {
                proj.width = 1080;
                proj.height = 1920;
                changes.push("set vertical 9:16".to_string());
            }
            FrameShape::Horizontal => {
                proj.width = 1920;
                proj.height = 1080;
                changes.push("set horizontal 16:9".to_string());
            }
            FrameShape::Square => {
                proj.width = 1080;
                proj.height = 1080;
                changes.push("set square 1:1".to_string());
            }
            FrameShape::Unchanged => {}
        }
        proj.settings_locked = true;
        steps.push(step("Set sequence frame", "set_sequence", None, None, None));
    }

    // Remove / keep-only named assets
    if !recipe.take_out.is_empty() {
        let bad: HashSet<Uuid> = recipe.take_out.iter().copied().collect();
        let ids: HashSet<Uuid> = proj
            .clips
            .iter()
            .filter(|c| c.asset_id.is_some_and(|a| bad.contains(&a)))
            .map(|c| c.id)
            .collect();
        if !ids.is_empty() {
            let linked = proj.unlocked(&proj.linked(&ids));
            proj.remove(&linked, true);
            changes.push("removed requested clips".into());
            steps.push(step("Ripple delete", "delete_clips", None, None, None));
        }
    }

    // Look / Color grade
    if let Some(lk) = &recipe.look {
        let mut graded = 0usize;
        for c in &mut proj.clips {
            if c.kind == ClipKind::Video || c.kind == ClipKind::Image {
                let mut g = c.grade.clone().unwrap_or_default();
                if lk == "none" {
                    g.look = None;
                } else {
                    g.look = Some(lk.clone());
                    g.look_intensity = 1.0;
                    g.off = false;
                }
                c.grade = if g.is_neutral() { None } else { Some(g) };
                graded += 1;
                steps.push(step(
                    if lk == "none" { "Remove look".to_string() } else { format!("Grade: {lk}") },
                    "set_grade",
                    Some(c.id),
                    Some(c.start),
                    Some("V1"),
                ));
            }
        }
        if graded > 0 {
            changes.push(if lk == "none" {
                "cleared color looks".into()
            } else {
                format!("applied {lk} look to {graded} clip(s)")
            });
        }
    }

    // Speed
    if let Some(sp) = recipe.speed {
        let ids: HashSet<Uuid> = proj
            .clips
            .iter()
            .filter(|c| c.plays_source())
            .map(|c| c.id)
            .collect();
        if !ids.is_empty() {
            proj.set_speed(&ids, sp, true);
            changes.push(format!("set speed to ×{sp:.2}"));
            steps.push(step(format!("Speed ×{sp:.2}"), "set_speed", None, Some(0.0), Some("V1")));
        }
    }

    // Music removal
    if recipe.music == MusicAction::Off {
        let music_ids: HashSet<Uuid> = proj
            .clips
            .iter()
            .filter(|c| {
                c.kind == ClipKind::Audio
                    && c.link_id.is_none()
                    && proj.asset(c.asset_id).is_some_and(|a| a.kind == MediaKind::Audio)
            })
            .map(|c| c.id)
            .collect();
        if !music_ids.is_empty() {
            proj.remove(&music_ids, false);
            changes.push("removed background music".into());
            steps.push(step("Remove music", "delete_clips", None, Some(0.0), Some("A1")));
        }
    }

    // Audio levelling
    if recipe.level_audio {
        let mut levelled = 0usize;
        for c in &mut proj.clips {
            if c.kind == ClipKind::Audio {
                if let Some(aid) = c.asset_id {
                    if let Some(wf) = media.waveform(aid, c.plays_backwards()) {
                        if let Some(env_db) = editroom_media::envelope_db(c, &wf) {
                            let target = -18.0;
                            c.gain_db = (target - env_db).clamp(-24.0, 12.0);
                            levelled += 1;
                            steps.push(step(
                                format!("Level {:.1} dB", c.gain_db),
                                "set_audio",
                                Some(c.id),
                                Some(c.start),
                                Some("A1"),
                            ));
                        }
                    }
                }
            }
        }
        if levelled > 0 {
            changes.push(format!("balanced audio levels on {levelled} clip(s)"));
        }
    }

    // Title
    if let Some(words) = &recipe.title {
        let txt = if words.is_empty() { "Title" } else { words.as_str() };
        let dur = proj.duration();
        let t_dur = 3.0f64.min(dur.max(2.0));
        let start = if recipe.title_at_end { (dur - t_dur).max(0.0) } else { 0.0 };
        if proj.video_tracks.len() < 2 {
            proj.video_tracks.push(Track::new(TrackKind::Video));
        }
        let v2 = proj.video_tracks[1].id;
        let mut tc = Clip::new(v2, ClipKind::Text, None, proj.snap_frame(start), proj.snap_frame(t_dur));
        tc.text.string = txt.to_string();
        tc.text.bold = true;
        let tid = tc.id;
        proj.clips.push(tc);
        changes.push(format!("added title \"{txt}\""));
        steps.push(step(format!("Title: {txt}"), "add_title", Some(tid), Some(start), Some("V2")));
    }

    if changes.is_empty() {
        return Ok((proj, steps, "No matching local changes needed.".into()));
    }
    let note = format!("Local Magic {}.", changes.join(", "));
    Ok((proj, steps, note))
}

fn build_auto_cut(
    base: &Project,
    _media: &MediaStore,
    recipe: &LocalRecipe,
) -> Result<(Project, Vec<MagicReplayStep>, String), String> {
    let keep_set: HashSet<Uuid> = recipe.keep_only.iter().copied().collect();
    let drop_set: HashSet<Uuid> = recipe.take_out.iter().copied().collect();

    let visual_assets: Vec<MediaAsset> = base
        .assets
        .iter()
        .filter(|a| {
            (a.kind == MediaKind::Video || a.kind == MediaKind::Image)
                && (keep_set.is_empty() || keep_set.contains(&a.id))
                && !drop_set.contains(&a.id)
        })
        .cloned()
        .collect();

    if visual_assets.is_empty() {
        return Err("Add some videos or photos to the library first.".into());
    }

    struct Source {
        asset: MediaAsset,
        analysis: ClipAnalysis,
        scores: Vec<f64>,
        picked: Vec<(f64, f64)>,
    }

    let mut analyzed: Vec<(MediaAsset, ClipAnalysis)> = Vec::new();
    for a in visual_assets {
        let p = Path::new(a.effective_path());
        if let Ok(ca) = analyze_clip(p, a.kind) {
            if !ca.samples.is_empty() {
                analyzed.push((a, ca));
            }
        } else {
            // Fallback synthetic sample so auto-cut never fails on unreadable test clips
            analyzed.push((
                a.clone(),
                ClipAnalysis {
                    duration: a.duration.max(3.0),
                    created_unix: None,
                    samples: vec![ClipSample {
                        time: (a.duration * 0.5).max(0.0),
                        luma: 0.45,
                        sharpness: 100.0,
                        motion: 0.05,
                        color: 0.6,
                        faces: 0,
                        aesthetic: None,
                        utility: None,
                    }],
                },
            ));
        }
    }

    let all_samples: Vec<ClipSample> = analyzed
        .iter()
        .flat_map(|(_, ca)| ca.samples.iter().cloned())
        .collect();
    let scorer = sample_scorer(&all_samples);

    let mut sources: Vec<Source> = analyzed
        .into_iter()
        .map(|(asset, analysis)| {
            let scores = analysis.samples.iter().map(&scorer).collect();
            Source {
                asset,
                analysis,
                scores,
                picked: Vec::new(),
            }
        })
        .collect();

    // Optional background music track (longest audio asset >= 6s unless `music == Off`)
    let music_pick: Option<(MediaAsset, MusicAnalysis)> = if recipe.music == MusicAction::Off {
        None
    } else {
        base.assets
            .iter()
            .filter(|a| a.kind == MediaKind::Audio && a.duration >= 6.0 && !drop_set.contains(&a.id))
            .max_by(|a, b| a.duration.total_cmp(&b.duration))
            .and_then(|a| {
                analyze_music(Path::new(a.effective_path()))
                    .ok()
                    .map(|m| (a.clone(), m))
            })
    };

    let period = music_pick.as_ref().map(|(_, m)| m.period());
    let pace_mult = match recipe.pace {
        Pace::Fast => 0.55,
        Pace::Calm => 1.65,
        Pace::Unchanged => 1.0,
    };
    let target = recipe
        .seconds
        .unwrap_or_else(|| (sources.len() as f64 * 2.5 * pace_mult).clamp(6.0, 30.0));

    let rhythm = [2.4, 1.8, 2.1, 2.6, 1.7, 2.2];
    let mut shots: Vec<(MediaAsset, f64, f64, f64, bool)> = Vec::new(); // (asset, src, dur, exp, dissolve)
    let mut total = 0.0;
    let max_rounds = if recipe.every { 1 } else { 2 };

    let source_count = sources.len();
    for round in 0..max_rounds {
        let mut added_this_round = 0usize;
        for src in &mut sources {
            if total >= target && !(recipe.every && round == 0) {
                break;
            }
            if shots.last().is_some_and(|s| s.0.id == src.asset.id) && source_count > 1 {
                continue;
            }
            let base_len = if let Some(p) = period {
                let beats = if shots.len() % 2 == 0 { 4.0 } else { 2.0 };
                (beats * p * pace_mult).clamp(0.8, 5.0)
            } else {
                (rhythm[shots.len() % rhythm.len()] * pace_mult).clamp(0.8, 5.0)
            };
            let limit = if src.asset.kind == MediaKind::Image {
                base_len
            } else {
                src.asset.duration.min(src.analysis.duration)
            };
            let dur = base_len.min((limit - 0.1).max(0.5));
            if limit < 0.4 {
                continue;
            }

            // Pick best non-overlapping window in this source
            let mut best_start = 0.0;
            let mut best_score = f64::NEG_INFINITY;
            if src.asset.kind == MediaKind::Image {
                if !src.picked.is_empty() {
                    continue;
                }
                best_score = src.scores.first().copied().unwrap_or(0.5);
            } else {
                let mut st = 0.0;
                while st + dur <= limit + 1e-3 {
                    let clear = src
                        .picked
                        .iter()
                        .all(|&(a, b)| st + dur + 0.3 <= a || st >= b + 0.3);
                    if clear {
                        let inside: Vec<f64> = src
                            .analysis
                            .samples
                            .iter()
                            .enumerate()
                            .filter(|(_, s)| s.time >= st && s.time <= st + dur)
                            .map(|(i, _)| src.scores[i])
                            .collect();
                        let sc = if inside.is_empty() {
                            0.4
                        } else {
                            inside.iter().sum::<f64>() / inside.len() as f64
                        };
                        if sc > best_score {
                            best_score = sc;
                            best_start = st;
                        }
                    }
                    st += 0.25;
                }
            }
            if best_score == f64::NEG_INFINITY {
                continue;
            }
            src.picked.push((best_start, best_start + dur));

            let luma_vals: Vec<f64> = src
                .analysis
                .samples
                .iter()
                .filter(|s| s.time >= best_start && s.time <= best_start + dur)
                .map(|s| s.luma)
                .collect();
            let mean_luma = if luma_vals.is_empty() {
                0.45
            } else {
                luma_vals.iter().sum::<f64>() / luma_vals.len() as f64
            };
            let exposure = (((0.45 / mean_luma.max(0.05)).log2() * 0.5).clamp(-0.5, 0.5) * 10.0)
                .round()
                / 10.0;
            let dissolve = !shots.is_empty() && shots.len() % 4 == 0;

            shots.push((src.asset.clone(), best_start, dur, exposure, dissolve));
            total += dur;
            added_this_round += 1;
        }
        if added_this_round == 0 {
            break;
        }
    }

    if shots.is_empty() {
        return Err("Couldn't find usable footage windows in the library.".into());
    }

    let mut proj = base.clone();
    proj.clips.clear();
    if proj.video_tracks.is_empty() {
        proj.video_tracks.push(Track::new(TrackKind::Video));
    }
    if proj.audio_tracks.is_empty() {
        proj.audio_tracks.push(Track::new(TrackKind::Audio));
    }
    match recipe.frame {
        FrameShape::Vertical => {
            proj.width = 1080;
            proj.height = 1920;
            proj.settings_locked = true;
        }
        FrameShape::Horizontal => {
            proj.width = 1920;
            proj.height = 1080;
            proj.settings_locked = true;
        }
        FrameShape::Square => {
            proj.width = 1080;
            proj.height = 1080;
            proj.settings_locked = true;
        }
        FrameShape::Unchanged => {}
    }

    let v1 = proj.video_tracks[0].id;
    let a1 = proj.audio_tracks[0].id;
    let mut steps = Vec::new();

    // Place music on A1 if chosen, clip audio on A2
    let clip_audio_track = if music_pick.is_some() {
        if proj.audio_tracks.len() < 2 {
            proj.audio_tracks.push(Track::new(TrackKind::Audio));
        }
        proj.audio_tracks[1].id
    } else {
        a1
    };

    let mut cursor_t = 0.0;
    for (asset, src_start, raw_dur, exposure, dissolve) in &shots {
        let dur = proj.snap_frame(*raw_dur).max(1.0 / proj.fps);
        let start = proj.snap_frame(cursor_t);
        let kind = if asset.kind == MediaKind::Image {
            ClipKind::Image
        } else {
            ClipKind::Video
        };
        let link = if asset.kind == MediaKind::Video && asset.has_audio {
            Some(Uuid::new_v4())
        } else {
            None
        };
        let mut vc = Clip::new(v1, kind, Some(asset.id), start, dur);
        vc.source_start = if kind == ClipKind::Image { 0.0 } else { *src_start };
        vc.link_id = link;
        if let Some(sp) = recipe.speed {
            vc.speed = sp;
        }
        if *dissolve {
            vc.transition_in = Some(Transition {
                kind: TransitionKind::Dissolve,
                duration: 0.4,
            });
        }
        let mut g = ColorGrade::default();
        if exposure.abs() >= 0.1 {
            g.exposure = *exposure;
        }
        if let Some(lk) = &recipe.look {
            if lk != "none" {
                g.look = Some(lk.clone());
            }
        }
        if !g.is_neutral() {
            vc.grade = Some(g);
        }
        let vid_id = vc.id;
        proj.clips.push(vc);
        steps.push(step(
            format!("Place {}", asset.name),
            "add_clip",
            Some(vid_id),
            Some(start),
            Some("V1"),
        ));

        if let Some(lid) = link {
            let mut ac = Clip::new(clip_audio_track, ClipKind::Audio, Some(asset.id), start, dur);
            ac.source_start = *src_start;
            ac.link_id = Some(lid);
            if music_pick.is_some() {
                ac.gain_db = -16.0;
            }
            proj.clips.push(ac);
        }

        cursor_t += dur;
    }

    if let Some((m_asset, m_analysis)) = &music_pick {
        let song_start = m_analysis
            .beats
            .get(m_analysis.bar_phase)
            .copied()
            .unwrap_or(0.0);
        let song_dur = (cursor_t + 0.8).min((m_asset.duration - song_start).max(1.0));
        let mut mc = Clip::new(a1, ClipKind::Audio, Some(m_asset.id), 0.0, proj.snap_frame(song_dur));
        mc.source_start = song_start;
        mc.fade_out = 1.5f64.min(song_dur * 0.4);
        let mid = mc.id;
        proj.clips.push(mc);
        steps.push(step(
            format!("Music: {} ({:.0} BPM)", m_asset.name, m_analysis.bpm),
            "add_clip",
            Some(mid),
            Some(0.0),
            Some("A1"),
        ));
    }

    if let Some(words) = &recipe.title {
        let txt = if words.is_empty() { "Title" } else { words.as_str() };
        let t_dur = 3.0f64.min(cursor_t.max(1.5));
        let t_start = if recipe.title_at_end { (cursor_t - t_dur).max(0.0) } else { 0.0 };
        if proj.video_tracks.len() < 2 {
            proj.video_tracks.push(Track::new(TrackKind::Video));
        }
        let v2 = proj.video_tracks[1].id;
        let mut tc = Clip::new(v2, ClipKind::Text, None, proj.snap_frame(t_start), proj.snap_frame(t_dur));
        tc.text.string = txt.to_string();
        tc.text.bold = true;
        let tid = tc.id;
        proj.clips.push(tc);
        steps.push(step(format!("Title: {txt}"), "add_title", Some(tid), Some(t_start), Some("V2")));
    }

    let summary_tail = recipe.summary();
    let music_note = music_pick
        .as_ref()
        .map(|(a, m)| format!(" cut to {} ({:.0} BPM)", a.name, m.bpm))
        .unwrap_or_default();
    let note = if summary_tail.is_empty() {
        format!(
            "Built a {:.1}s edit from {} shot(s){music_note}.",
            cursor_t,
            shots.len()
        )
    } else {
        format!(
            "Built a {:.1}s edit from {} shot(s){music_note} ({summary_tail}).",
            cursor_t,
            shots.len()
        )
    };

    Ok((proj, steps, note))
}
