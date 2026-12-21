//! Headless port of `Model/EditorModel.swift` and `Model/Workspace.swift`:
//! undo/redo, live-drag coalescing, editing commands, clipboard, atomic `.room` save/load,
//! autosave & crash recovery, and multi-tab workspace management.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::equalizer::Equalizer;
use crate::project::{
    ChromaKey, Clip, ClipBlend, ClipKind, ClipMask, FilmGrain, HueSaturation, LevelsAdjust,
    MagicHistoryEntry, Marker, MarkerTint, MediaAsset, MediaKind, Project, SavedDocument,
    TrackKind, TrackToken, VoiceIsolation,
};
use crate::serde_swift::now_swift_date;
use crate::zoom_move::{AxisMove, ZoomMove};

pub const STANDARD_FRAME_RATES: &[f64] = &[
    23.976, 24.0, 25.0, 29.97, 30.0, 50.0, 59.94, 60.0, 100.0, 119.88, 120.0,
];

pub fn standard_fps(fps: f64) -> f64 {
    if fps <= 1.0 {
        return 30.0;
    }
    STANDARD_FRAME_RATES
        .iter()
        .copied()
        .min_by(|a, b| (a - fps).abs().total_cmp(&(b - fps).abs()))
        .unwrap_or(30.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "camelCase")]
pub enum DragPayload {
    Asset(Uuid),
    Text,
    Solid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransformAxis {
    X,
    Y,
}

#[derive(Clone, Debug, Default)]
pub struct Clipboard {
    pub clips: Vec<Clip>,
    pub assets: Vec<MediaAsset>,
    pub track_index: HashMap<Uuid, usize>,
    pub source_slot: String,
}

/// Summary of an open editor tab sent to the UI.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TabSummary {
    pub slot: String,
    pub title: String,
    pub file_path: Option<String>,
    pub is_dirty: bool,
    pub active: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub clip_count: usize,
    pub asset_count: usize,
    pub duration_sec: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClipSection {
    Grade,
    HueSaturation,
    Levels,
    Grain,
    Mask,
    GreenScreen,
    DropShadow,
    Blend,
    VoiceIsolation,
    Equalizer,
    Playback,
    Transform,
    VideoFade,
    AudioFade,
    Solid,
    Text,
    Outline,
    Shadow,
    TitlePosition,
}

impl ClipSection {
    pub fn label(self) -> &'static str {
        match self {
            Self::Grade => "Grade",
            Self::HueSaturation => "Hue/Saturation",
            Self::Levels => "Levels",
            Self::Grain => "Grain",
            Self::Mask => "Mask",
            Self::GreenScreen => "Green Screen",
            Self::DropShadow => "Drop Shadow",
            Self::Blend => "Blend",
            Self::VoiceIsolation => "Voice Isolation",
            Self::Equalizer => "Equalizer",
            Self::Playback => "Playback",
            Self::Transform => "Transform",
            Self::VideoFade => "Video fade",
            Self::AudioFade => "Audio fade",
            Self::Solid => "Solid",
            Self::Text => "Text",
            Self::Outline => "Outline",
            Self::Shadow => "Shadow",
            Self::TitlePosition => "Title Position",
        }
    }

    pub fn accepts(self, clip: &Clip) -> bool {
        match self {
            Self::Grade | Self::HueSaturation | Self::Levels | Self::GreenScreen => {
                matches!(clip.kind, ClipKind::Video | ClipKind::Image)
            }
            Self::Grain | Self::Mask | Self::DropShadow | Self::Blend | Self::Transform => {
                clip.is_transformable()
            }
            Self::VoiceIsolation | Self::Equalizer | Self::AudioFade => clip.kind == ClipKind::Audio,
            Self::VideoFade => clip.kind != ClipKind::Audio,
            Self::Playback => clip.plays_source(),
            Self::Solid => clip.kind == ClipKind::Solid,
            Self::Text | Self::Outline | Self::Shadow | Self::TitlePosition => {
                clip.kind == ClipKind::Text
            }
        }
    }
}

#[derive(Clone, Debug)]
pub enum InspectorCopy {
    Properties {
        picture: Option<Clip>,
        sound: Option<Clip>,
    },
    Section {
        section: ClipSection,
        source: Clip,
        volume: Option<f64>,
        whole_grade: bool,
    },
}

pub struct EditorState {
    pub slot: String,
    pub project: Project,
    pub selection: HashSet<Uuid>,
    pub playhead: f64,
    pub file_path: Option<PathBuf>,
    pub is_dirty: bool,
    pub recovery_for: Option<PathBuf>,
    /// Incremented whenever a project is loaded into this tab (guards background AI sessions from editing the wrong project).
    pub projects_loaded: u64,
    undo_stack: Vec<Project>,
    redo_stack: Vec<Project>,
    redo_known: Vec<HashSet<Uuid>>,
    live_snapshot: Option<Project>,
    last_recovered: Option<Project>,
    dropped_from_disk: HashSet<Uuid>,
    importing_folders: HashSet<Uuid>,
}

impl Default for EditorState {
    fn default() -> Self {
        Self::new(String::new())
    }
}

impl EditorState {
    pub const MAX_UNDO: usize = 200;

    pub fn new(slot: impl Into<String>) -> Self {
        Self {
            slot: slot.into(),
            project: Project::default(),
            selection: HashSet::new(),
            playhead: 0.0,
            file_path: None,
            is_dirty: false,
            recovery_for: None,
            projects_loaded: 0,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            redo_known: Vec::new(),
            live_snapshot: None,
            last_recovered: None,
            dropped_from_disk: HashSet::new(),
            importing_folders: HashSet::new(),
        }
    }

    pub fn title(&self) -> String {
        self.file_path
            .as_deref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".to_string())
    }

    pub fn is_blank(&self) -> bool {
        self.file_path.is_none()
            && self.project.clips.is_empty()
            && self.project.assets.is_empty()
            && !self.is_dirty
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty() || self.live_snapshot.is_some()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn recovery_file_path(&self, recovery_dir: &Path) -> PathBuf {
        let name = if self.slot.is_empty() {
            "recovery.room".to_string()
        } else {
            format!("recovery-{}.room", self.slot)
        };
        recovery_dir.join(name)
    }

    // MARK: - Mutation & Undo / Redo

    fn sync_selection_after_project_change(&mut self) {
        if self.selection.is_empty() {
            return;
        }
        let locked: HashSet<Uuid> = self
            .project
            .video_tracks
            .iter()
            .chain(self.project.audio_tracks.iter())
            .filter(|t| t.locked)
            .map(|t| t.id)
            .collect();
        let existing: HashSet<Uuid> = self.project.clips.iter().map(|c| c.id).collect();
        self.selection.retain(|id| {
            existing.contains(id)
                && self
                    .project
                    .clip(*id)
                    .is_some_and(|c| !locked.contains(&c.track_id))
        });
    }

    /// One undoable change.
    pub fn mutate(&mut self, body: impl FnOnce(&mut Project)) {
        self.commit_live();
        let mut p = self.project.clone();
        body(&mut p);
        p.sanitize();
        if p == self.project {
            return;
        }
        self.undo_stack.push(self.project.clone());
        if self.undo_stack.len() > Self::MAX_UNDO {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
        self.redo_known.clear();
        self.project = p;
        self.is_dirty = true;
        self.sync_selection_after_project_change();
    }

    /// Amends the previous undo step so a single Undo reverts both changes together.
    pub fn amend_last_step(&mut self, body: impl FnOnce(&mut Project)) {
        self.commit_live();
        if self.undo_stack.is_empty() {
            self.mutate(body);
            return;
        }
        let mut p = self.project.clone();
        body(&mut p);
        p.sanitize();
        if p == self.project {
            return;
        }
        self.redo_stack.clear();
        self.redo_known.clear();
        self.project = p;
        self.is_dirty = true;
        self.sync_selection_after_project_change();
    }

    /// Continuous change (drag, slider): coalesces into a single undo step on `commit_live()`.
    pub fn live(&mut self, body: impl FnOnce(&mut Project)) {
        let mut p = self.project.clone();
        body(&mut p);
        if p == self.project {
            return;
        }
        if self.live_snapshot.is_none() {
            self.live_snapshot = Some(self.project.clone());
        }
        self.project = p;
        self.is_dirty = true;
        self.sync_selection_after_project_change();
    }

    /// Discards an uncommitted live edit without creating an undo entry.
    pub fn discard_live(&mut self) {
        if let Some(snapshot) = self.live_snapshot.take() {
            self.project = snapshot;
            self.sync_selection_after_project_change();
        }
    }

    /// Commits a coalesced live edit onto the undo stack.
    /// If any clip was moved or resized onto another clip on the same track, the colliding
    /// clip is automatically moved to a free track of the same kind (creating one if needed).
    pub fn commit_live(&mut self) {
        if let Some(snapshot) = self.live_snapshot.take() {
            if snapshot != self.project {
                let moved_ids: HashSet<Uuid> = self
                    .project
                    .clips
                    .iter()
                    .filter(|c| match snapshot.clip(c.id) {
                        Some(old) => {
                            old.track_id != c.track_id
                                || (old.start - c.start).abs() > 1e-6
                                || (old.duration - c.duration).abs() > 1e-6
                        }
                        None => true,
                    })
                    .map(|c| c.id)
                    .collect();
                if !moved_ids.is_empty() {
                    self.project.separate_track_overlaps(&moved_ids);
                }
                self.undo_stack.push(snapshot);
                if self.undo_stack.len() > Self::MAX_UNDO {
                    self.undo_stack.remove(0);
                }
                self.redo_stack.clear();
                self.redo_known.clear();
            }
        }
    }

    pub fn undo(&mut self) -> bool {
        self.commit_live();
        let Some(mut prev) = self.undo_stack.pop() else {
            return false;
        };
        self.redo_stack.push(self.project.clone());
        self.redo_known
            .push(prev.assets.iter().map(|a| a.id).collect());

        // Library imports/relinks are preserved across undo, while deleted assets return.
        prev.assets = Self::restoring_assets(&prev.assets, &self.project.assets);
        let used_then: HashSet<Uuid> = prev.clips.iter().filter_map(|c| c.asset_id).collect();
        prev.assets
            .retain(|a| !(self.dropped_from_disk.contains(&a.id) && !used_then.contains(&a.id)));
        Self::keep_folders(&mut prev, &self.project, &self.importing_folders);
        prev.magic_history = self.project.magic_history.clone();

        self.project = prev;
        self.is_dirty = true;
        self.sync_selection_after_project_change();
        true
    }

    pub fn redo(&mut self) -> bool {
        self.commit_live();
        let Some(mut next) = self.redo_stack.pop() else {
            return false;
        };
        let known = self.redo_known.pop().unwrap_or_default();
        self.undo_stack.push(self.project.clone());

        let next_ids: HashSet<Uuid> = next.assets.iter().map(|a| a.id).collect();
        let deleted: HashSet<Uuid> = known.difference(&next_ids).copied().collect();
        next.assets = self
            .project
            .assets
            .iter()
            .filter(|a| !deleted.contains(&a.id))
            .cloned()
            .collect();
        Self::keep_folders(&mut next, &self.project, &self.importing_folders);
        next.magic_history = self.project.magic_history.clone();

        self.project = next;
        self.is_dirty = true;
        self.sync_selection_after_project_change();
        true
    }

    fn restoring_assets(earlier: &[MediaAsset], now: &[MediaAsset]) -> Vec<MediaAsset> {
        let current: HashMap<Uuid, &MediaAsset> = now.iter().map(|a| (a.id, a)).collect();
        let earlier_ids: HashSet<Uuid> = earlier.iter().map(|a| a.id).collect();
        let mut out: Vec<MediaAsset> = earlier
            .iter()
            .map(|a| (*current.get(&a.id).unwrap_or(&a)).clone())
            .collect();
        for a in now {
            if !earlier_ids.contains(&a.id) {
                out.push(a.clone());
            }
        }
        out
    }

    fn keep_folders(p: &mut Project, now: &Project, importing: &HashSet<Uuid>) {
        let mut folders = now.folders.clone().unwrap_or_default();
        if let Some(pf) = &p.folders {
            for f in pf {
                if !folders.iter().any(|x| x.id == f.id) {
                    folders.push(f.clone());
                }
            }
        }
        p.folders = if folders.is_empty() { None } else { Some(folders) };
        let mut hidden: HashSet<String> = p.hidden_media.clone().unwrap_or_default().into_iter().collect();
        if let Some(nh) = &now.hidden_media {
            hidden.extend(nh.iter().cloned());
        }
        let mut hidden_vec: Vec<String> = hidden.into_iter().collect();
        hidden_vec.sort();
        p.hidden_media = if hidden_vec.is_empty() { None } else { Some(hidden_vec) };
        p.prune_folders(importing);
    }

    // MARK: - Editing Commands

    pub fn payload_duration(&self, payload: DragPayload) -> f64 {
        if let DragPayload::Asset(id) = payload {
            if let Some(a) = self.project.asset(Some(id)) {
                if a.kind != MediaKind::Image {
                    return (1.0 / self.project.fps)
                        .max((a.duration * self.project.fps + 1e-6).floor() / self.project.fps);
                }
            }
        }
        5.0
    }

    pub fn make_clips(
        &self,
        payload: DragPayload,
        start: f64,
        video_track: Uuid,
        audio_track: Uuid,
    ) -> Vec<Clip> {
        let dur = self.payload_duration(payload);
        match payload {
            DragPayload::Solid => vec![Clip::new(video_track, ClipKind::Solid, None, start, dur)],
            DragPayload::Text => vec![Clip::new(video_track, ClipKind::Text, None, start, dur)],
            DragPayload::Asset(id) => {
                let Some(a) = self.project.asset(Some(id)) else {
                    return Vec::new();
                };
                match a.kind {
                    MediaKind::Image => {
                        vec![Clip::new(video_track, ClipKind::Image, Some(id), start, dur)]
                    }
                    MediaKind::Audio => {
                        vec![Clip::new(audio_track, ClipKind::Audio, Some(id), start, dur)]
                    }
                    MediaKind::Video => {
                        let mut v = Clip::new(video_track, ClipKind::Video, Some(id), start, dur);
                        if !a.has_audio {
                            return vec![v];
                        }
                        let link = Uuid::new_v4();
                        v.link_id = Some(link);
                        let mut au = Clip::new(audio_track, ClipKind::Audio, Some(id), start, dur);
                        au.link_id = Some(link);
                        vec![v, au]
                    }
                }
            }
        }
    }

    pub fn insert(&mut self, clips: Vec<Clip>) {
        if clips.is_empty() {
            return;
        }
        let ids: HashSet<Uuid> = clips.iter().map(|c| c.id).collect();
        self.mutate(|p| {
            p.clips.extend(clips);
            p.materialize_tokens();
            p.resolve_overlaps(&ids);
        });
        self.selection = ids;
    }

    pub fn add_at_playhead(&mut self, payload: DragPayload) {
        let dur = self.payload_duration(payload);
        if matches!(payload, DragPayload::Text | DragPayload::Solid) {
            let a_track = self
                .project
                .audio_tracks
                .first()
                .map(|t| t.id)
                .unwrap_or(TrackToken::NEW_AUDIO);
            let clips = if let Some((track, start)) =
                self.project.first_free_video_spot(self.playhead, dur)
            {
                self.make_clips(payload, start, track, a_track)
            } else {
                self.make_clips(payload, self.playhead, TrackToken::NEW_VIDEO, TrackToken::NEW_AUDIO)
            };
            self.insert(clips);
            return;
        }
        let start = self.playhead;
        let v = self
            .project
            .free_track(TrackKind::Video, start, dur)
            .unwrap_or(TrackToken::NEW_VIDEO);
        let a = self
            .project
            .free_track(TrackKind::Audio, start, dur)
            .unwrap_or(TrackToken::NEW_AUDIO);
        let clips = self.make_clips(payload, start, v, a);
        self.insert(clips);
    }

    pub fn delete_selection(&mut self, ripple: bool) {
        if self.selection.is_empty() {
            return;
        }
        let ids = self.project.unlocked(&self.project.linked(&self.selection));
        if ids.is_empty() {
            return;
        }
        self.mutate(|p| p.remove(&ids, ripple));
    }

    pub fn split_at_playhead(&mut self) -> HashSet<Uuid> {
        let t = self.playhead;
        let under: Vec<Uuid> = self
            .project
            .clips
            .iter()
            .filter(|c| c.start < t && c.end() > t)
            .map(|c| c.id)
            .collect();
        let selected: Vec<Uuid> = under
            .iter()
            .copied()
            .filter(|id| self.selection.contains(id))
            .collect();
        let seeds: HashSet<Uuid> = if selected.is_empty() { under } else { selected }
            .into_iter()
            .collect();
        let targets = self.project.unlocked(&self.project.linked(&seeds));
        if targets.is_empty() {
            return HashSet::new();
        }
        let mut created = HashSet::new();
        self.mutate(|p| created = p.split(&targets, t));
        created
    }

    pub fn split_clip(&mut self, id: Uuid, t: f64) -> HashSet<Uuid> {
        let single: HashSet<Uuid> = [id].into_iter().collect();
        let targets = self.project.unlocked(&self.project.linked(&single));
        let mut created = HashSet::new();
        self.mutate(|p| created = p.split(&targets, t));
        created
    }

    pub fn ripple_trim_range(&self, head: bool) -> Option<(f64, f64, HashSet<Uuid>)> {
        let t = self.playhead;
        let p = &self.project;
        let under: Vec<&Clip> = p
            .clips
            .iter()
            .filter(|c| c.start < t && c.end() > t && !p.is_locked(c.track_id))
            .collect();
        let selected: Vec<&Clip> = under
            .iter()
            .copied()
            .filter(|c| self.selection.contains(&c.id))
            .collect();
        let tracks: HashSet<Uuid> = if selected.is_empty() {
            p.video_tracks
                .iter()
                .chain(p.audio_tracks.iter())
                .map(|tr| tr.id)
                .collect()
        } else {
            let seeds: HashSet<Uuid> = selected.iter().map(|c| c.id).collect();
            let linked = p.linked(&seeds);
            p.clips
                .iter()
                .filter(|c| linked.contains(&c.id))
                .map(|c| c.track_id)
                .collect()
        };
        let edges: Vec<&Clip> = under
            .into_iter()
            .filter(|c| tracks.contains(&c.track_id))
            .collect();
        if edges.is_empty() {
            return None;
        }
        let (a, b) = if head {
            (edges.iter().map(|c| c.start).reduce(f64::max)?, t)
        } else {
            (t, edges.iter().map(|c| c.end()).reduce(f64::min)?)
        };
        if b - a < 0.5 / p.fps {
            return None;
        }
        let open_tracks: HashSet<Uuid> = tracks
            .into_iter()
            .filter(|&id| !p.is_locked(id))
            .collect();
        Some((a, b, open_tracks))
    }

    pub fn ripple_trim(&mut self, head: bool) {
        let Some((a, b, tracks)) = self.ripple_trim_range(head) else {
            return;
        };
        self.mutate(|p| p.ripple_remove(a, b, &tracks));
        if head {
            self.playhead = a;
        }
    }

    pub fn detach_audio(&mut self) {
        let ids = self.selection.clone();
        self.mutate(|p| p.unlink(&ids));
    }

    pub fn freeze_frame(&mut self, hold: f64) -> Option<Uuid> {
        let t = self.project.snap_frame(self.playhead);
        let target = self
            .project
            .clips
            .iter()
            .find(|c| {
                self.selection.contains(&c.id)
                    && c.kind == ClipKind::Video
                    && !c.is_freeze()
                    && !self.project.is_locked(c.track_id)
                    && t >= c.start
                    && t < c.end()
            })?
            .clone();

        let mut source = target.source_time(t);
        if target.plays_backwards() {
            if let Some(len) = self.project.asset(target.asset_id).map(|a| a.duration) {
                source = (len - source - 0.001).max(0.0);
            }
        }
        let mut made = None;
        self.mutate(|p| {
            let single: HashSet<Uuid> = [target.id].into_iter().collect();
            let group = p.linked(&single);
            p.split(&group, t);
            let tracks: HashSet<Uuid> = p
                .clips
                .iter()
                .filter(|c| group.contains(&c.id))
                .map(|c| c.track_id)
                .collect();
            let shifting_seeds: HashSet<Uuid> = p
                .clips
                .iter()
                .filter(|c| tracks.contains(&c.track_id) && c.start >= t - 1e-6)
                .map(|c| c.id)
                .collect();
            let shifting = p.unlocked(&p.linked(&shifting_seeds));
            for c in &mut p.clips {
                if shifting.contains(&c.id) {
                    c.start += hold;
                }
            }
            let mut f = Clip::new(target.track_id, ClipKind::Video, target.asset_id, t, hold);
            f.source_start = source;
            f.freeze = Some(true);
            f.grade = target.grade.clone();
            f.transform = target.transform;
            let fid = f.id;
            p.clips.push(f);
            let mut keep = shifting;
            keep.insert(fid);
            p.resolve_overlaps(&keep);
            made = Some(fid);
        });
        if let Some(id) = made {
            self.selection = [id].into_iter().collect();
        }
        made
    }

    pub fn reverse_targets(&self) -> Vec<Clip> {
        let unlocked_sel = self.project.unlocked(&self.selection);
        let ids = self.project.unlocked(&self.project.linked(&unlocked_sel));
        self.project
            .clips
            .iter()
            .filter(|c| ids.contains(&c.id) && c.plays_source())
            .cloned()
            .collect()
    }

    pub fn reverse_title(&self) -> &'static str {
        let clips = self.reverse_targets();
        if clips.is_empty() || clips.iter().all(|c| !c.is_reversed()) {
            "Reverse"
        } else if clips.iter().all(|c| c.is_reversed()) {
            "Play Forwards"
        } else {
            "Toggle Reverse"
        }
    }

    /// Reflects the selected multi-clip range in time while keeping track assignments, gaps,
    /// linked offsets, and interior transitions intact.
    pub fn mirrored_selection(&self) -> Option<HashMap<Uuid, Clip>> {
        let ids = self.project.linked(&self.selection);
        if ids.len() <= 1 || self.project.unlocked(&ids) != ids {
            return None;
        }
        let clips: Vec<Clip> = self
            .project
            .clips
            .iter()
            .filter(|c| ids.contains(&c.id))
            .cloned()
            .collect();
        let first = clips.iter().map(|c| c.start).reduce(f64::min)?;
        let last = clips.iter().map(|c| c.end()).reduce(f64::max)?;
        let mut changes: HashMap<Uuid, Clip> = HashMap::new();
        let mut moved = false;
        for mut clip in clips.clone() {
            let start = first + (last - clip.end());
            if (start - clip.start).abs() > 1e-6 {
                moved = true;
            }
            clip.start = start;
            changes.insert(clip.id, clip);
        }
        if !moved || !self.project.fits(&changes) {
            return None;
        }
        for clip in &clips {
            if clip.transition_in.is_some() {
                if let Some(ch) = changes.get_mut(&clip.id) {
                    ch.transition_in = None;
                }
            }
        }
        for clip in &clips {
            let Some(tr) = clip.transition_in else { continue };
            if let Some(before) = self.project.previous_touching(clip) {
                if ids.contains(&before.id) {
                    if let Some(ch) = changes.get_mut(&before.id) {
                        ch.transition_in = Some(tr);
                    }
                    continue;
                }
            }
            let at_cut = changes
                .values()
                .find(|c| c.track_id == clip.track_id && (c.start - clip.start).abs() < 1e-6)
                .map(|c| c.id);
            if let Some(cid) = at_cut {
                if let Some(ch) = changes.get_mut(&cid) {
                    ch.transition_in = Some(tr);
                }
            } else if let Some(ch) = changes.get_mut(&clip.id) {
                ch.transition_in = Some(tr);
            }
        }
        Some(changes)
    }

    pub fn can_reverse_as_group(&self) -> bool {
        self.selection.len() > 1 && self.mirrored_selection().is_some()
    }

    pub fn reverse_selection(&mut self) {
        self.reverse_selection_grouped(false);
    }

    pub fn reverse_selection_grouped(&mut self, as_group: bool) {
        let targets = self.reverse_targets();
        let changes: HashMap<Uuid, Clip> = if as_group {
            let Some(moved) = self.mirrored_selection() else {
                return;
            };
            moved
        } else {
            if targets.is_empty() {
                return;
            }
            HashMap::new()
        };
        let ids: HashSet<Uuid> = targets.iter().map(|c| c.id).collect();
        self.mutate(|p| {
            for i in 0..p.clips.len() {
                let id = p.clips[i].id;
                if let Some(moved) = changes.get(&id) {
                    p.clips[i] = moved.clone();
                }
                if !ids.contains(&id) {
                    continue;
                }
                let m = p.clips[i].clone();
                if let Some(from) = m.reversed_from {
                    p.clips[i].asset_id = Some(from.asset_id);
                    p.clips[i].source_start = from.source_start;
                    p.clips[i].reversed_from = None;
                } else if let Some(length) = p.asset(m.asset_id).map(|a| a.duration) {
                    p.clips[i].source_start = (length - (m.source_start + m.source_length())).max(0.0);
                    p.clips[i].ramp = m.ramp.map(|r| r.mirrored(length));
                    p.clips[i].reversed = if m.plays_backwards() { None } else { Some(true) };
                }
            }
        });
    }

    // MARK: - Inspector Copy / Paste & Effect Reset

    fn properties_source(&self) -> Option<(Option<Clip>, Option<Clip>)> {
        let group = self.project.linked(&self.selection);
        let picked: Vec<Clip> = self
            .project
            .clips
            .iter()
            .filter(|c| group.contains(&c.id))
            .cloned()
            .collect();
        if picked.is_empty() || picked.len() > 2 {
            return None;
        }
        if picked.len() == 2
            && (picked[0].link_id.is_none() || picked[0].link_id != picked[1].link_id)
        {
            return None;
        }
        let picture = picked.iter().find(|c| c.kind != ClipKind::Audio).cloned();
        let sound = picked.iter().find(|c| c.kind == ClipKind::Audio).cloned();
        Some((picture, sound))
    }

    pub fn can_copy_properties(&self) -> bool {
        self.properties_source().is_some()
    }

    pub fn copy_properties(&self) -> Option<InspectorCopy> {
        let (picture, sound) = self.properties_source()?;
        Some(InspectorCopy::Properties { picture, sound })
    }

    pub fn can_paste_properties(&self, copied: Option<&InspectorCopy>) -> bool {
        let Some(InspectorCopy::Properties { picture, sound }) = copied else {
            return false;
        };
        let ids = self.project.unlocked(&self.selection);
        self.project.clips.iter().any(|c| {
            ids.contains(&c.id)
                && if c.kind == ClipKind::Audio {
                    sound.is_some()
                } else {
                    picture.is_some()
                }
        })
    }

    pub fn paste_properties(&mut self, copied: &InspectorCopy) -> bool {
        let InspectorCopy::Properties { picture, sound } = copied else {
            return false;
        };
        let ids = self.project.unlocked(&self.selection);
        if ids.is_empty() {
            return false;
        }
        self.mutate(|p| {
            for c in &mut p.clips {
                if !ids.contains(&c.id) {
                    continue;
                }
                if c.kind == ClipKind::Audio {
                    let Some(s) = sound else { continue };
                    c.gain_db = s.gain_db;
                    c.fade_in = s.fade_in.min(c.duration);
                    c.fade_out = s.fade_out.min(c.duration);
                    c.fade_in_curve = s.fade_in_curve;
                    c.fade_out_curve = s.fade_out_curve;
                    c.voice_isolation = s.voice_isolation;
                    c.eq = s.eq;
                } else if let Some(s) = picture {
                    c.fade_in = s.fade_in.min(c.duration);
                    c.fade_out = s.fade_out.min(c.duration);
                    c.fade_in_curve = s.fade_in_curve;
                    c.fade_out_curve = s.fade_out_curve;
                    if c.is_transformable() && s.is_transformable() {
                        c.transform = s.transform;
                        c.mask = s.mask;
                        c.grain = s.grain;
                        c.blend = s.blend;
                        c.drop_shadow = s.drop_shadow;
                    }
                    let footage = matches!(c.kind, ClipKind::Video | ClipKind::Image);
                    if footage && matches!(s.kind, ClipKind::Video | ClipKind::Image) {
                        c.grade = s.grade.clone();
                        c.hue_saturation = s.hue_saturation.clone();
                        c.levels = s.levels;
                        c.green_screen = s.green_screen;
                    }
                    if c.kind == ClipKind::Solid && s.kind == ClipKind::Solid {
                        c.color = s.color;
                    }
                    if c.kind == ClipKind::Text && s.kind == ClipKind::Text {
                        let words = c.text.string.clone();
                        c.text = s.text.clone();
                        c.text.string = words;
                    }
                }
            }
        });
        true
    }

    pub fn copy_section(&self, section: ClipSection, clip_id: Uuid) -> Option<InspectorCopy> {
        let source = self.project.clip(clip_id)?.clone();
        let volume = if section == ClipSection::Playback {
            if source.kind == ClipKind::Audio {
                Some(source.gain_db)
            } else {
                source.link_id.and_then(|l| {
                    self.project
                        .clips
                        .iter()
                        .find(|c| c.link_id == Some(l) && c.kind == ClipKind::Audio)
                        .map(|c| c.gain_db)
                })
            }
        } else {
            None
        };
        Some(InspectorCopy::Section {
            section,
            source,
            volume,
            whole_grade: false,
        })
    }

    pub fn copy_grade(&self) -> Option<InspectorCopy> {
        let ids = self.project.unlocked(&self.selection);
        let gradable: Vec<&Clip> = self
            .project
            .clips
            .iter()
            .filter(|c| ids.contains(&c.id) && ClipSection::Grade.accepts(c))
            .collect();
        if gradable.len() != 1 {
            return None;
        }
        Some(InspectorCopy::Section {
            section: ClipSection::Grade,
            source: gradable[0].clone(),
            volume: None,
            whole_grade: true,
        })
    }

    pub fn pasteable_section(&self, copied: Option<&InspectorCopy>) -> Option<ClipSection> {
        let Some(InspectorCopy::Section { section, .. }) = copied else {
            return None;
        };
        let ids = self.project.unlocked(&self.selection);
        let accepts = self
            .project
            .clips
            .iter()
            .any(|c| ids.contains(&c.id) && section.accepts(c));
        if accepts { Some(*section) } else { None }
    }

    pub fn paste_section(&mut self, copied: &InspectorCopy, sticky: bool) -> bool {
        let InspectorCopy::Section {
            section,
            source,
            volume,
            whole_grade,
        } = copied
        else {
            return false;
        };
        let unlocked = self.project.unlocked(&self.selection);
        let ids: HashSet<Uuid> = self
            .project
            .clips
            .iter()
            .filter(|c| unlocked.contains(&c.id) && section.accepts(c))
            .map(|c| c.id)
            .collect();
        if ids.is_empty() {
            return false;
        }
        if *section == ClipSection::Playback {
            let group = self.project.unlocked(&self.project.linked(&ids));
            let speed = source.speed;
            let vol = *volume;
            self.mutate(|p| {
                p.retime(&group, sticky, |c| {
                    c.speed = speed;
                    c.ramp = None;
                });
                if let Some(v) = vol {
                    for c in &mut p.clips {
                        if group.contains(&c.id) && c.kind == ClipKind::Audio {
                            c.gain_db = v;
                        }
                    }
                }
            });
            return true;
        }
        let src = source.clone();
        let sec = *section;
        let wg = *whole_grade;
        self.mutate(|p| {
            for c in &mut p.clips {
                if !ids.contains(&c.id) {
                    continue;
                }
                match sec {
                    ClipSection::Grade => {
                        c.grade = src.grade.clone();
                        if wg {
                            c.hue_saturation = src.hue_saturation.clone();
                            c.levels = src.levels;
                        }
                    }
                    ClipSection::HueSaturation => c.hue_saturation = src.hue_saturation.clone(),
                    ClipSection::Levels => c.levels = src.levels,
                    ClipSection::Grain => c.grain = src.grain,
                    ClipSection::Mask => c.mask = src.mask,
                    ClipSection::GreenScreen => c.green_screen = src.green_screen,
                    ClipSection::DropShadow => c.drop_shadow = src.drop_shadow,
                    ClipSection::Blend => c.blend = src.blend,
                    ClipSection::VoiceIsolation => c.voice_isolation = src.voice_isolation,
                    ClipSection::Equalizer => c.eq = src.eq,
                    ClipSection::Transform => c.transform = src.transform,
                    ClipSection::VideoFade | ClipSection::AudioFade => {
                        c.fade_in = src.fade_in.min(c.duration);
                        c.fade_out = src.fade_out.min(c.duration);
                        c.fade_in_curve = src.fade_in_curve;
                        c.fade_out_curve = src.fade_out_curve;
                    }
                    ClipSection::Solid => c.color = src.color,
                    ClipSection::Text => {
                        c.text.font_name = src.text.font_name.clone();
                        c.text.bold = src.text.bold;
                        c.text.size = src.text.size;
                        c.text.color = src.text.color;
                        c.text.tracking = src.text.tracking;
                    }
                    ClipSection::Outline => c.text.outline = src.text.outline.clone(),
                    ClipSection::Shadow => c.text.shadow = src.text.shadow,
                    ClipSection::TitlePosition => {
                        c.text.x = src.text.x;
                        c.text.y = src.text.y;
                    }
                    ClipSection::Playback => {}
                }
            }
        });
        true
    }

    pub fn reset_all_effects(&mut self) {
        let ids = self.project.unlocked(&self.project.linked(&self.selection));
        if ids.is_empty() {
            return;
        }
        self.mutate(|p| {
            for c in &mut p.clips {
                if !ids.contains(&c.id) {
                    continue;
                }
                c.transform = None;
                c.fade_in = 0.0;
                c.fade_out = 0.0;
                c.fade_in_curve = None;
                c.fade_out_curve = None;
                c.gain_db = 0.0;
                if c.grade.is_some() {
                    c.grade = None;
                }
                if c.hue_saturation.is_some() {
                    c.hue_saturation = Some(HueSaturation::default());
                }
                if c.levels.is_some() {
                    c.levels = Some(LevelsAdjust::default());
                }
                if c.mask.is_some() {
                    c.mask = Some(ClipMask::default());
                }
                if c.green_screen.is_some() {
                    c.green_screen = Some(ChromaKey::default());
                }
                if c.grain.is_some() {
                    c.grain = Some(FilmGrain::default());
                }
                if c.blend.is_some() {
                    c.blend = Some(ClipBlend::default());
                }
                if c.voice_isolation.is_some() {
                    c.voice_isolation = Some(VoiceIsolation::default());
                }
                if c.eq.is_some() {
                    c.eq = Some(Equalizer::default());
                }
            }
        });
    }

    pub fn remove_all_effects(&mut self) {
        let ids = self.project.unlocked(&self.project.linked(&self.selection));
        if ids.is_empty() {
            return;
        }
        self.mutate(|p| {
            for c in &mut p.clips {
                if !ids.contains(&c.id) {
                    continue;
                }
                c.grade = None;
                c.hue_saturation = None;
                c.levels = None;
                c.mask = None;
                c.green_screen = None;
                c.grain = None;
                c.blend = None;
                c.drop_shadow = None;
                c.voice_isolation = None;
                c.eq = None;
            }
        });
    }

    pub fn delete_gap(&mut self, track: Uuid, t: f64) {
        let Some((start, end)) = self.project.gap(track, t) else {
            return;
        };
        self.mutate(|p| {
            p.pull_left(track, end, end - start);
        });
    }

    pub fn close_all_gaps(&mut self, tracks: Option<Vec<Uuid>>) {
        let chosen = tracks.unwrap_or_else(|| {
            let selected: HashSet<Uuid> = self
                .project
                .clips
                .iter()
                .filter(|c| self.selection.contains(&c.id))
                .map(|c| c.track_id)
                .collect();
            if selected.is_empty() {
                self.project
                    .video_tracks
                    .iter()
                    .chain(self.project.audio_tracks.iter())
                    .map(|t| t.id)
                    .collect()
            } else {
                selected.into_iter().collect()
            }
        });
        self.mutate(|p| {
            for t in chosen {
                p.close_all_gaps(t);
            }
        });
    }

    pub fn toggle_zoom(&mut self, ids: &[Uuid]) {
        let clips: Vec<Clip> = ids
            .iter()
            .filter_map(|&id| self.project.clip(id).cloned())
            .filter(|c| c.is_transformable())
            .collect();
        if clips.is_empty() {
            return;
        }
        let all_on = clips.iter().all(|c| c.transform.and_then(|t| t.zoom).is_some());
        let set: HashSet<Uuid> = clips.iter().map(|c| c.id).collect();
        self.mutate(|p| {
            for c in &mut p.clips {
                if !set.contains(&c.id) {
                    continue;
                }
                if all_on {
                    if let Some(tr) = &mut c.transform {
                        tr.zoom = None;
                        if tr.is_identity() {
                            c.transform = None;
                        }
                    }
                } else if c.transform.and_then(|t| t.zoom).is_none() {
                    let mut tr = c.transform.unwrap_or_default();
                    if tr.scale <= 1.01 {
                        tr.scale = 2.0;
                    }
                    tr.zoom = Some(ZoomMove::starter(ZoomMove::NEW_MODE, c.duration));
                    c.transform = Some(tr);
                }
            }
        });
    }

    pub fn toggle_axis_move(&mut self, axis: TransformAxis, ids: &[Uuid]) {
        let clips: Vec<Clip> = ids
            .iter()
            .filter_map(|&id| self.project.clip(id).cloned())
            .filter(|c| c.is_transformable())
            .collect();
        if clips.is_empty() {
            return;
        }
        let has = |c: &Clip| match axis {
            TransformAxis::X => c.transform.and_then(|t| t.x_move).is_some(),
            TransformAxis::Y => c.transform.and_then(|t| t.y_move).is_some(),
        };
        let all_on = clips.iter().all(has);
        let set: HashSet<Uuid> = clips.iter().map(|c| c.id).collect();
        self.mutate(|p| {
            for c in &mut p.clips {
                if !set.contains(&c.id) {
                    continue;
                }
                if all_on {
                    if let Some(tr) = &mut c.transform {
                        match axis {
                            TransformAxis::X => tr.x_move = None,
                            TransformAxis::Y => tr.y_move = None,
                        }
                        if tr.is_identity() {
                            c.transform = None;
                        }
                    }
                } else if !has(c) {
                    let mut tr = c.transform.unwrap_or_default();
                    let cur = match axis {
                        TransformAxis::X => tr.x,
                        TransformAxis::Y => tr.y,
                    };
                    let reach = tr.axis_reach();
                    if cur.abs() < 1e-4 && reach > 1e-4 {
                        let nudge = if tr.fills() {
                            -(0.25_f64.min(reach * 0.5))
                        } else {
                            0.25_f64.min(reach * 0.5)
                        };
                        match axis {
                            TransformAxis::X => tr.x = nudge,
                            TransformAxis::Y => tr.y = nudge,
                        }
                    }
                    let mv = AxisMove::starter(ZoomMove::NEW_MODE, 0.0, c.duration);
                    match axis {
                        TransformAxis::X => tr.x_move = Some(mv),
                        TransformAxis::Y => tr.y_move = Some(mv),
                    }
                    c.transform = Some(tr);
                }
            }
        });
    }

    // MARK: - Markers & In/Out

    pub fn add_marker(&mut self, time: f64, name: impl Into<String>, tint: MarkerTint) -> Uuid {
        let m = Marker::new(time.max(0.0), name, tint);
        let id = m.id;
        self.mutate(|p| {
            p.markers.get_or_insert_with(Vec::new).push(m);
        });
        id
    }

    pub fn delete_marker(&mut self, id: Uuid) {
        self.mutate(|p| {
            if let Some(ms) = &mut p.markers {
                ms.retain(|m| m.id != id);
                if ms.is_empty() {
                    p.markers = None;
                }
            }
        });
    }

    pub fn set_in_point(&mut self, time: Option<f64>) {
        self.mutate(|p| p.in_point = time.map(|t| t.max(0.0)));
    }

    pub fn set_out_point(&mut self, time: Option<f64>) {
        self.mutate(|p| p.out_point = time.map(|t| t.max(0.0)));
    }

    pub fn add_magic_prompt(&mut self, text: &str, tab: &str) {
        let t = text.trim();
        if t.is_empty() {
            return;
        }
        let mut list = self.project.magic_history.clone().unwrap_or_default();
        list.retain(|e| e.text != t);
        list.insert(
            0,
            MagicHistoryEntry {
                text: t.to_string(),
                tab: tab.to_string(),
                date: now_swift_date(),
            },
        );
        list.truncate(20);
        self.project.magic_history = Some(list);
        self.is_dirty = true;
    }

    // MARK: - Clipboard & Duplicate

    fn selected_for_copy(&self) -> Vec<Clip> {
        let ids = self.project.unlocked(&self.project.linked(&self.selection));
        self.project
            .clips
            .iter()
            .filter(|c| ids.contains(&c.id))
            .cloned()
            .collect()
    }

    pub fn copy_selection(&self) -> Option<Clipboard> {
        let clips = self.selected_for_copy();
        let t0 = clips.iter().map(|c| c.start).reduce(f64::min)?;
        let mut used: HashSet<Uuid> = clips.iter().filter_map(|c| c.asset_id).collect();
        used.extend(clips.iter().filter_map(|c| c.reversed_from.map(|r| r.asset_id)));
        let mut track_index = HashMap::new();
        for c in &clips {
            if let Some(idx) = self.project.track_index(c.track_id, c.kind.track_kind()) {
                track_index.insert(c.id, idx);
            }
        }
        let rel_clips = clips
            .into_iter()
            .map(|mut c| {
                c.start -= t0;
                c
            })
            .collect();
        let assets = self
            .project
            .assets
            .iter()
            .filter(|a| used.contains(&a.id))
            .cloned()
            .collect();
        Some(Clipboard {
            clips: rel_clips,
            assets,
            track_index,
            source_slot: self.slot.clone(),
        })
    }

    pub fn placed(&self, clips: &[Clip], at: f64) -> Vec<Clip> {
        let mut links: HashMap<Uuid, Uuid> = HashMap::new();
        clips
            .iter()
            .map(|orig| {
                let mut c = orig.clone();
                c.id = Uuid::new_v4();
                if let Some(l) = c.link_id {
                    let mapped = *links.entry(l).or_insert_with(Uuid::new_v4);
                    c.link_id = Some(mapped);
                }
                c.start += at;
                let is_token =
                    c.track_id == TrackToken::NEW_VIDEO || c.track_id == TrackToken::NEW_AUDIO;
                if !is_token
                    && (self.project.track(c.track_id).is_none()
                        || self.project.is_locked(c.track_id))
                {
                    let kind = c.kind.track_kind();
                    c.track_id = self
                        .project
                        .tracks(kind)
                        .iter()
                        .find(|t| !t.locked)
                        .map(|t| t.id)
                        .unwrap_or(match kind {
                            TrackKind::Video => TrackToken::NEW_VIDEO,
                            TrackKind::Audio => TrackToken::NEW_AUDIO,
                        });
                }
                c
            })
            .collect()
    }

    pub fn paste(&mut self, board: &Clipboard) {
        if board.clips.is_empty() {
            return;
        }
        if board.source_slot == self.slot {
            let copies = self.placed(&board.clips, self.playhead);
            let end = copies.iter().map(|c| c.end()).reduce(f64::max);
            self.insert(copies);
            if let Some(e) = end {
                self.playhead = e;
            }
            return;
        }

        self.commit_live();
        let mut asset_map = HashMap::new();
        let mut added = Vec::new();
        for a in &board.assets {
            if let Some(here) = self
                .project
                .assets
                .iter()
                .find(|x| x.id == a.id || x.path == a.path)
            {
                asset_map.insert(a.id, here.id);
            } else {
                added.push(a.clone());
                asset_map.insert(a.id, a.id);
            }
        }
        let remapped: Vec<Clip> = board
            .clips
            .iter()
            .map(|orig| {
                let mut c = orig.clone();
                if let Some(id) = c.asset_id {
                    c.asset_id = Some(*asset_map.get(&id).unwrap_or(&id));
                }
                if let Some(r) = &mut c.reversed_from {
                    r.asset_id = *asset_map.get(&r.asset_id).unwrap_or(&r.asset_id);
                }
                let kind = c.kind.track_kind();
                let tracks = self.project.tracks(kind);
                if let Some(&idx) = board.track_index.get(&orig.id) {
                    if idx < tracks.len() && !tracks[idx].locked {
                        c.track_id = tracks[idx].id;
                        return c;
                    }
                }
                c.track_id = match kind {
                    TrackKind::Video => TrackToken::NEW_VIDEO,
                    TrackKind::Audio => TrackToken::NEW_AUDIO,
                };
                c
            })
            .collect();

        let copies = self.placed(&remapped, self.playhead);
        let ids: HashSet<Uuid> = copies.iter().map(|c| c.id).collect();
        let end = copies.iter().map(|c| c.end()).reduce(f64::max);
        self.mutate(|p| {
            p.assets.extend(added);
            p.clips.extend(copies);
            p.materialize_tokens();
            p.resolve_overlaps(&ids);
        });
        self.selection = ids;
        if let Some(e) = end {
            self.playhead = e;
        }
    }

    pub fn duplicate_selection(&mut self) {
        let clips = self.selected_for_copy();
        let Some(t0) = clips.iter().map(|c| c.start).reduce(f64::min) else {
            return;
        };
        let Some(t1) = clips.iter().map(|c| c.end()).reduce(f64::max) else {
            return;
        };
        let rel: Vec<Clip> = clips
            .into_iter()
            .map(|mut c| {
                c.start -= t0;
                c
            })
            .collect();
        let copies = self.placed(&rel, t1);
        self.insert(copies);
    }

    // MARK: - Persistence, Autosave & Recovery

    pub fn save_to(&mut self, path: &Path, recovery_dir: Option<&Path>) -> Result<(), String> {
        self.commit_live();
        let mut saved = self.project.clone();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                saved.stamp_relative_paths(parent);
            }
        }
        let doc = SavedDocument::new(saved);
        let json = doc.to_json_pretty().map_err(|e| e.to_string())?;
        atomic_write(path, json.as_bytes())?;

        if let Some(rdir) = recovery_dir {
            let _ = fs::remove_file(self.recovery_file_path(rdir));
        }
        self.recovery_for = None;
        self.last_recovered = None;
        self.file_path = Some(path.to_path_buf());
        self.is_dirty = false;
        Ok(())
    }

    pub fn open_from(&mut self, path: &Path) -> Result<usize, String> {
        let data = fs::read_to_string(path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        let mut doc = SavedDocument::from_json_str(&data)
            .map_err(|e| format!("failed to parse {}: {e}", path.display()))?;
        let relinked = if let Some(parent) = path.parent() {
            doc.project.resolve_moved_media(parent)
        } else {
            0
        };
        self.load(doc.project, Some(path.to_path_buf()));
        Ok(relinked)
    }

    pub fn load(&mut self, project: Project, path: Option<PathBuf>) {
        self.commit_live();
        self.projects_loaded = self.projects_loaded.wrapping_add(1);
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.redo_known.clear();
        self.selection.clear();
        self.playhead = 0.0;
        self.project = project;
        self.file_path = path;
        self.is_dirty = false;
        self.recovery_for = None;
        self.last_recovered = None;
    }

    /// Mirrors `EditorModel.autosaveNow()`: saves in place if `autosave_enabled` and backed by a
    /// file, otherwise writes an atomic recovery snapshot inside `recovery_dir`.
    pub fn autosave_now(&mut self, recovery_dir: &Path, autosave_enabled: bool) -> Result<bool, String> {
        self.commit_live();
        if let Some(path) = self.file_path.clone() {
            if autosave_enabled {
                if !self.is_dirty {
                    return Ok(false);
                }
                self.save_to(&path, Some(recovery_dir))?;
                return Ok(true);
            }
            if !self.is_dirty || self.last_recovered.as_ref() == Some(&self.project) {
                return Ok(false);
            }
            let rec = self.recovery_file_path(recovery_dir);
            let json = SavedDocument::new(self.project.clone())
                .to_json_pretty()
                .map_err(|e| e.to_string())?;
            atomic_write(&rec, json.as_bytes())?;
            self.last_recovered = Some(self.project.clone());
            self.recovery_for = Some(path);
            return Ok(true);
        }

        let rec = self.recovery_file_path(recovery_dir);
        if self.project.clips.is_empty() && self.project.assets.is_empty() {
            let _ = fs::remove_file(&rec);
            self.last_recovered = None;
            return Ok(false);
        }
        if !self.is_dirty || self.last_recovered.as_ref() == Some(&self.project) {
            return Ok(false);
        }
        let json = SavedDocument::new(self.project.clone())
            .to_json_pretty()
            .map_err(|e| e.to_string())?;
        atomic_write(&rec, json.as_bytes())?;
        self.last_recovered = Some(self.project.clone());
        self.recovery_for = None;
        Ok(true)
    }

    /// Restores unsaved changes from `recovery_dir`, optionally anchored to `original_file`.
    pub fn restore_recovery(
        &mut self,
        recovery_dir: &Path,
        original_file: Option<&Path>,
    ) -> Result<bool, String> {
        let rec = self.recovery_file_path(recovery_dir);
        if !rec.exists() {
            return Ok(false);
        }
        let data = fs::read_to_string(&rec).map_err(|e| e.to_string())?;
        let mut doc = SavedDocument::from_json_str(&data).map_err(|e| e.to_string())?;
        if let Some(orig) = original_file {
            if let Some(parent) = orig.parent() {
                doc.project.resolve_moved_media(parent);
            }
        }
        let restored = doc.project.clone();
        self.load(doc.project, original_file.map(Path::to_path_buf));
        self.last_recovered = Some(restored);
        self.recovery_for = original_file.map(Path::to_path_buf);
        self.is_dirty = true;
        Ok(true)
    }

    pub fn drop_unsaved(&mut self, recovery_dir: &Path) {
        let _ = fs::remove_file(self.recovery_file_path(recovery_dir));
        self.recovery_for = None;
        self.last_recovered = None;
        self.is_dirty = false;
    }
}

/// Multi-tab workspace managing open `EditorState` instances (port of `Model/Workspace.swift`).
pub struct WorkspaceState {
    pub tabs: Vec<EditorState>,
    pub active_index: usize,
    pub clipboard: Clipboard,
    pub inspector_copy: Option<InspectorCopy>,
    pub recovery_dir: PathBuf,
    pub autosave_enabled: bool,
}

impl WorkspaceState {
    pub fn new(recovery_dir: PathBuf) -> Self {
        Self {
            tabs: vec![EditorState::new("")],
            active_index: 0,
            clipboard: Clipboard::default(),
            inspector_copy: None,
            recovery_dir,
            autosave_enabled: true,
        }
    }

    pub fn active(&self) -> &EditorState {
        &self.tabs[self.active_index]
    }

    pub fn active_mut(&mut self) -> &mut EditorState {
        &mut self.tabs[self.active_index]
    }

    pub fn select(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active_index = index;
        }
    }

    /// Reorders tabs without suspending or changing which project is active.
    pub fn move_tab(&mut self, from_index: usize, to_index: usize) -> bool {
        if self.tabs.len() <= 1
            || from_index >= self.tabs.len()
            || to_index >= self.tabs.len()
            || from_index == to_index
        {
            return false;
        }
        let active_slot = self.tabs[self.active_index].slot.clone();
        let tab = self.tabs.remove(from_index);
        self.tabs.insert(to_index, tab);
        if let Some(new_active) = self.tabs.iter().position(|t| t.slot == active_slot) {
            self.active_index = new_active;
        }
        true
    }

    /// Ensures an empty tab is in front (reusing the active tab if already blank, else creating a new tab).
    pub fn empty_tab(&mut self) -> usize {
        if !self.active().is_blank() {
            self.new_tab()
        } else {
            self.active_index
        }
    }

    pub fn tab_holding(&self, path: &Path) -> Option<usize> {
        let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        self.tabs.iter().position(|t| {
            t.file_path
                .as_deref()
                .map(|p| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()) == canonical)
                .unwrap_or(false)
        })
    }

    pub fn new_tab(&mut self) -> usize {
        let slot = Uuid::new_v4().simple().to_string()[..8].to_uppercase();
        let at = (self.active_index + 1).min(self.tabs.len());
        self.tabs.insert(at, EditorState::new(slot));
        self.active_index = at;
        at
    }

    pub fn open_project(&mut self, path: &Path) -> Result<usize, String> {
        let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if let Some(existing) = self.tabs.iter().position(|t| {
            t.file_path
                .as_deref()
                .map(|p| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()) == canonical)
                .unwrap_or(false)
        }) {
            self.active_index = existing;
            return Ok(0);
        }
        if !self.active().is_blank() {
            self.new_tab();
        }
        let found = self.active_mut().open_from(path)?;
        if self
            .active_mut()
            .project
            .separate_track_overlaps(&HashSet::new())
            > 0
        {
            self.active_mut().is_dirty = true;
        }
        Ok(found)
    }

    pub fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        let rdir = self.recovery_dir.clone();
        if self.tabs.len() == 1 {
            self.tabs[0].drop_unsaved(&rdir);
            self.tabs[0].load(Project::default(), None);
            return;
        }
        self.tabs[index].drop_unsaved(&rdir);
        self.tabs.remove(index);
        if self.active_index >= self.tabs.len() {
            self.active_index = self.tabs.len() - 1;
        }
    }

    pub fn autosave_all(&mut self) -> Result<usize, String> {
        let rdir = self.recovery_dir.clone();
        let enabled = self.autosave_enabled;
        let mut count = 0;
        for tab in &mut self.tabs {
            if tab.autosave_now(&rdir, enabled)? {
                count += 1;
            }
        }
        Ok(count)
    }

    pub fn summaries(&self) -> Vec<TabSummary> {
        self.tabs
            .iter()
            .enumerate()
            .map(|(i, tab)| TabSummary {
                slot: tab.slot.clone(),
                title: tab.title(),
                file_path: tab
                    .file_path
                    .as_deref()
                    .map(|p| p.to_string_lossy().into_owned()),
                is_dirty: tab.is_dirty,
                active: i == self.active_index,
                can_undo: tab.can_undo(),
                can_redo: tab.can_redo(),
                clip_count: tab.project.clips.len(),
                asset_count: tab.project.assets.len(),
                duration_sec: tab.project.duration(),
            })
            .collect()
    }
}

/// Atomic file write (writes temp sibling in the same directory then renames into place).
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    let tmp = path.with_extension(format!(
        "{}.tmp.{}",
        path.extension().and_then(|s| s.to_str()).unwrap_or("room"),
        Uuid::new_v4().simple()
    ));
    fs::write(&tmp, bytes).map_err(|e| format!("write {} failed: {e}", tmp.display()))?;
    // On Windows, `fs::rename` fails if destination already exists on older FS layers,
    // so replace safely if rename reports AlreadyExists / PermissionDenied.
    if let Err(e) = fs::rename(&tmp, path) {
        if path.exists() {
            let _ = fs::remove_file(path);
            fs::rename(&tmp, path).map_err(|e2| {
                let _ = fs::remove_file(&tmp);
                format!("rename {} -> {} failed: {e2}", tmp.display(), path.display())
            })?;
        } else {
            let _ = fs::remove_file(&tmp);
            return Err(format!("rename {} -> {} failed: {e}", tmp.display(), path.display()));
        }
    }
    Ok(())
}
