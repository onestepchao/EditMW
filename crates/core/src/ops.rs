//! Port of `Project` queries and edit mutations from `Model/Project.swift`, `Model/Captions.swift`,
//! and `Model/MediaFolders.swift`.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use uuid::Uuid;

use crate::captions::{CaptionBlock, CaptionFix, CaptionTrack};
use crate::project::{
    AudioCrossfade, Clip, ClipKind, Marker, MediaAsset, MediaFolder, Project, Track, TrackKind,
    TrackToken, TransitionEdge, TransitionKind, TransitionPlan,
};
use crate::speed_ramp::SpeedRamp;

impl Project {
    pub fn duration(&self) -> f64 {
        self.clips.iter().fold(0.0_f64, |acc, c| acc.max(c.end()))
    }

    pub fn aspect(&self) -> f64 {
        self.width as f64 / self.height.max(1) as f64
    }

    pub fn snap_frame(&self, t: f64) -> f64 {
        (t * self.fps).round() / self.fps
    }

    pub fn asset(&self, id: Option<Uuid>) -> Option<&MediaAsset> {
        let id = id?;
        self.assets.iter().find(|a| a.id == id)
    }

    pub fn clip(&self, id: Uuid) -> Option<&Clip> {
        self.clips.iter().find(|c| c.id == id)
    }

    pub fn clip_index(&self, id: Uuid) -> Option<usize> {
        self.clips.iter().position(|c| c.id == id)
    }

    pub fn track(&self, id: Uuid) -> Option<&Track> {
        self.video_tracks
            .iter()
            .chain(self.audio_tracks.iter())
            .find(|t| t.id == id)
    }

    pub fn is_locked(&self, track_id: Uuid) -> bool {
        self.track(track_id).is_some_and(|t| t.locked)
    }

    /// Drops clips on locked tracks.
    pub fn unlocked(&self, ids: &HashSet<Uuid>) -> HashSet<Uuid> {
        let locked: HashSet<Uuid> = self
            .video_tracks
            .iter()
            .chain(self.audio_tracks.iter())
            .filter(|t| t.locked)
            .map(|t| t.id)
            .collect();
        if locked.is_empty() {
            return ids.clone();
        }
        self.clips
            .iter()
            .filter(|c| ids.contains(&c.id) && !locked.contains(&c.track_id))
            .map(|c| c.id)
            .collect()
    }

    /// Whether an audio track is heard, taking mute and solo into account.
    pub fn is_audible(&self, track: &Track) -> bool {
        if track.muted {
            return false;
        }
        !self.audio_tracks.iter().any(|t| t.solo) || track.solo
    }

    pub fn tracks(&self, kind: TrackKind) -> &[Track] {
        match kind {
            TrackKind::Video => &self.video_tracks,
            TrackKind::Audio => &self.audio_tracks,
        }
    }

    pub fn track_index(&self, id: Uuid, kind: TrackKind) -> Option<usize> {
        self.tracks(kind).iter().position(|t| t.id == id)
    }

    pub fn clip_name(&self, clip: &Clip) -> String {
        match clip.kind {
            ClipKind::Text => {
                let s = clip.text.string.replace('\n', " ");
                if s.is_empty() { "Text".to_string() } else { s }
            }
            ClipKind::Solid => "Solid".to_string(),
            _ => self
                .asset(clip.asset_id)
                .map(|a| a.name.clone())
                .unwrap_or_else(|| "Missing".to_string()),
        }
    }

    /// Expands a set of clip IDs to include everything linked to them.
    pub fn linked(&self, ids: &HashSet<Uuid>) -> HashSet<Uuid> {
        let links: HashSet<Uuid> = self
            .clips
            .iter()
            .filter(|c| ids.contains(&c.id))
            .filter_map(|c| c.link_id)
            .collect();
        if links.is_empty() {
            return ids.clone();
        }
        let mut out = ids.clone();
        for c in &self.clips {
            if let Some(l) = c.link_id {
                if links.contains(&l) {
                    out.insert(c.id);
                }
            }
        }
        out
    }

    pub fn source_limit(&self, clip: &Clip) -> Option<f64> {
        if !clip.plays_source() {
            return None;
        }
        self.asset(clip.asset_id).map(|a| a.duration)
    }

    pub fn marker_list(&self) -> Vec<Marker> {
        let mut out = self.markers.clone().unwrap_or_default();
        out.sort_by(|a, b| a.time.total_cmp(&b.time));
        out
    }

    /// The in/out range, if set and at least 1 frame long.
    pub fn play_range(&self) -> Option<(f64, f64)> {
        if self.in_point.is_none() && self.out_point.is_none() {
            return None;
        }
        let a = self.in_point.unwrap_or(0.0);
        let b = self.out_point.unwrap_or_else(|| self.duration());
        let lo = a.min(b);
        let hi = a.max(b);
        if hi - lo >= 1.0 / self.fps {
            Some((lo, hi))
        } else {
            None
        }
    }

    /// Just the in/out range, moved to start at zero.
    pub fn cropped(&self, start: f64, end: f64) -> Project {
        let mut p = self.clone();
        let all: HashSet<Uuid> = p.clips.iter().map(|c| c.id).collect();
        p.split(&all, start);
        let all2: HashSet<Uuid> = p.clips.iter().map(|c| c.id).collect();
        p.split(&all2, end);
        p.clips
            .retain(|c| !(c.end() <= start + 1e-6 || c.start >= end - 1e-6));
        for c in &mut p.clips {
            c.start -= start;
        }
        p.markers = p.markers.map(|ms| {
            ms.into_iter()
                .filter(|m| m.time >= start && m.time <= end)
                .map(|mut m| {
                    m.time -= start;
                    m
                })
                .collect()
        });
        p.in_point = None;
        p.out_point = None;
        p
    }

    pub fn snap_targets(&self, excluding: &HashSet<Uuid>) -> Vec<f64> {
        let mut out = vec![0.0];
        if let Some(markers) = &self.markers {
            out.extend(markers.iter().map(|m| m.time));
        }
        if let Some(i) = self.in_point {
            out.push(i);
        }
        if let Some(o) = self.out_point {
            out.push(o);
        }
        for c in &self.clips {
            if !excluding.contains(&c.id) {
                out.push(c.start);
                out.push(c.end());
            }
        }
        out
    }

    /// Sorted, de-duplicated edit points for playhead jumping.
    pub fn edit_points(&self) -> Vec<f64> {
        let mut pts = vec![0.0];
        for c in &self.clips {
            pts.push(c.start);
            pts.push(c.end());
        }
        if let Some(ms) = &self.markers {
            for m in ms {
                pts.push(m.time);
            }
        }
        pts.sort_by(|a, b| a.total_cmp(b));
        pts.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
        pts
    }

    /// Allowed delta range `(lo, hi)` for dragging a clip edge.
    pub fn trim_limits(&self, c: &Clip, left: bool, excluding: &HashSet<Uuid>) -> (f64, f64) {
        let others: Vec<&Clip> = self
            .clips
            .iter()
            .filter(|o| o.track_id == c.track_id && !excluding.contains(&o.id) && o.id != c.id)
            .collect();
        let min_dur = Self::MIN_CLIP.max(1.0 / self.fps);
        if left {
            let prev_end = others
                .iter()
                .filter(|o| o.end() <= c.start + 1e-6)
                .map(|o| o.end())
                .fold(0.0_f64, f64::max);
            let mut lo = prev_end - c.start;
            if c.plays_source() {
                lo = lo.max(-c.timeline_span(0.0, c.source_start));
            }
            let hi = c.duration - min_dur;
            (lo.min(hi), hi)
        } else {
            let next_start = others
                .iter()
                .filter(|o| o.start >= c.end() - 1e-6)
                .map(|o| o.start)
                .fold(f64::INFINITY, f64::min);
            let mut hi = next_start - c.end();
            if let Some(limit) = self.source_limit(c) {
                hi = hi.min(c.timeline_span(c.source_start, limit) - c.duration);
            }
            let lo = min_dur - c.duration;
            (lo, lo.max(hi))
        }
    }

    /// First unlocked track of a kind empty across `[start, start + duration]`.
    pub fn free_track(&self, kind: TrackKind, start: f64, duration: f64) -> Option<Uuid> {
        for t in self.tracks(kind) {
            if t.locked {
                continue;
            }
            let busy = self.clips.iter().any(|c| {
                c.track_id == t.id && c.start < start + duration - 1e-6 && c.end() > start + 1e-6
            });
            if !busy {
                return Some(t.id);
            }
        }
        None
    }

    /// Moves any overlapping clips on unlocked tracks to the first free unlocked track of the
    /// same kind (creating a new track if none is free), without trimming or deleting any clip.
    ///
    /// Clips in `prefer_moving` (e.g. just dragged or trimmed onto an existing clip) are moved
    /// before stationary clips. Returns the number of clips reassigned to another track.
    pub fn separate_track_overlaps(&mut self, prefer_moving: &HashSet<Uuid>) -> usize {
        let eps = 1e-6;
        let mut moved = 0usize;

        for kind in [TrackKind::Video, TrackKind::Audio] {
            let locked_ids: HashSet<Uuid> = self
                .tracks(kind)
                .iter()
                .filter(|t| t.locked)
                .map(|t| t.id)
                .collect();
            let track_ids: Vec<Uuid> = self.tracks(kind).iter().map(|t| t.id).collect();

            let mut to_move: Vec<(usize, f64, f64)> = Vec::new();
            for tid in track_ids {
                if locked_ids.contains(&tid) {
                    continue;
                }
                let mut indices: Vec<usize> = self
                    .clips
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| c.track_id == tid)
                    .map(|(i, _)| i)
                    .collect();
                if indices.len() < 2 {
                    continue;
                }
                // Stationary clips keep their track first; among equals, earlier clip wins.
                indices.sort_by(|&ia, &ib| {
                    let a = &self.clips[ia];
                    let b = &self.clips[ib];
                    let am = prefer_moving.contains(&a.id);
                    let bm = prefer_moving.contains(&b.id);
                    am.cmp(&bm)
                        .then_with(|| a.start.total_cmp(&b.start))
                        .then_with(|| a.id.cmp(&b.id))
                });
                let mut kept: Vec<(f64, f64)> = Vec::with_capacity(indices.len());
                for idx in indices {
                    let s = self.clips[idx].start;
                    let e = self.clips[idx].end();
                    let overlaps = kept.iter().any(|&(ks, ke)| s < ke - eps && e > ks + eps);
                    if overlaps {
                        to_move.push((idx, s, e));
                    } else {
                        kept.push((s, e));
                    }
                }
            }

            if to_move.is_empty() {
                continue;
            }
            // Place colliding clips in deterministic timeline order.
            to_move.sort_by(|a, b| {
                a.1.total_cmp(&b.1)
                    .then_with(|| self.clips[a.0].id.cmp(&self.clips[b.0].id))
            });
            for (idx, s, e) in to_move {
                let dur = (e - s).max(0.0);
                let orig_track = self.clips[idx].track_id;
                let dest = self
                    .tracks(kind)
                    .iter()
                    .find(|t| {
                        t.id != orig_track
                            && !t.locked
                            && !self.clips.iter().enumerate().any(|(ci, c)| {
                                ci != idx
                                    && c.track_id == t.id
                                    && c.start < s + dur - eps
                                    && c.end() > s + eps
                            })
                    })
                    .map(|t| t.id)
                    .unwrap_or_else(|| self.add_track(kind));
                if self.clips[idx].track_id != dest {
                    self.clips[idx].track_id = dest;
                    moved += 1;
                }
            }
        }

        moved
    }

    /// Earliest spot at or after `time` on an unlocked video track that fits `duration`.
    pub fn first_free_video_spot(&self, time: f64, duration: f64) -> Option<(Uuid, f64)> {
        let mut best: Option<(Uuid, f64)> = None;
        for t in &self.video_tracks {
            if t.locked {
                continue;
            }
            let mut here: Vec<&Clip> = self.clips.iter().filter(|c| c.track_id == t.id).collect();
            here.sort_by(|a, b| a.start.total_cmp(&b.start));
            let mut candidates = vec![time];
            candidates.extend(here.iter().map(|c| c.end()).filter(|&e| e > time));
            candidates.sort_by(|a, b| a.total_cmp(b));
            for start in candidates {
                let busy = here
                    .iter()
                    .any(|c| c.start < start + duration - 1e-6 && c.end() > start + 1e-6);
                if !busy {
                    if best.is_none() || start < best.unwrap().1 - 1e-9 {
                        best = Some((t.id, start));
                    }
                    break;
                }
            }
        }
        best
    }

    // MARK: - Mutations

    pub fn add_track(&mut self, kind: TrackKind) -> Uuid {
        let t = Track::new(kind);
        let id = t.id;
        match kind {
            TrackKind::Video => self.video_tracks.push(t),
            TrackKind::Audio => self.audio_tracks.push(t),
        }
        id
    }

    pub fn remove_track(&mut self, id: Uuid) {
        if let Some(i) = self.video_tracks.iter().position(|t| t.id == id) {
            if self.video_tracks.len() > 1 {
                self.video_tracks.remove(i);
                self.clips.retain(|c| c.track_id != id);
            }
        } else if let Some(i) = self.audio_tracks.iter().position(|t| t.id == id) {
            if self.audio_tracks.len() > 1 {
                self.audio_tracks.remove(i);
                self.clips.retain(|c| c.track_id != id);
            }
        }
    }

    pub fn update_track(&mut self, id: Uuid, body: impl FnOnce(&mut Track)) {
        if let Some(t) = self.video_tracks.iter_mut().find(|t| t.id == id) {
            body(t);
            return;
        }
        if let Some(t) = self.audio_tracks.iter_mut().find(|t| t.id == id) {
            body(t);
        }
    }

    /// Replaces placeholder track tokens (`TrackToken::NEW_VIDEO` / `NEW_AUDIO`) with new tracks.
    pub fn materialize_tokens(&mut self) {
        let mut new_v: Option<Uuid> = None;
        let mut new_a: Option<Uuid> = None;
        for i in 0..self.clips.len() {
            if self.clips[i].track_id == TrackToken::NEW_VIDEO {
                let id = *new_v.get_or_insert_with(|| self.add_track(TrackKind::Video));
                self.clips[i].track_id = id;
            } else if self.clips[i].track_id == TrackToken::NEW_AUDIO {
                let id = *new_a.get_or_insert_with(|| self.add_track(TrackKind::Audio));
                self.clips[i].track_id = id;
            }
        }
    }

    /// Overwrite edit: `keeping` clips win; anything underneath is trimmed, split or removed.
    pub fn resolve_overlaps(&mut self, keeping: &HashSet<Uuid>) {
        let eps = 1e-6;
        let mut rights: HashMap<Uuid, (Uuid, f64, f64)> = HashMap::new();
        let keepers: Vec<Clip> = self
            .clips
            .iter()
            .filter(|c| keeping.contains(&c.id))
            .cloned()
            .collect();

        for m in &keepers {
            let mut result = Vec::with_capacity(self.clips.len() + 1);
            for mut c in self.clips.drain(..) {
                if keeping.contains(&c.id)
                    || c.track_id != m.track_id
                    || c.end() <= m.start + eps
                    || c.start >= m.end() - eps
                {
                    result.push(c);
                    continue;
                }
                let head = c.start < m.start - eps;
                let tail = c.end() > m.end() + eps;
                if head && tail {
                    let mut right = c.clone();
                    right.id = Uuid::new_v4();
                    right.link_id = None;
                    if let Some(link) = c.link_id {
                        rights.insert(right.id, (link, m.start, m.end()));
                    }
                    right.fade_in = 0.0;
                    right.trim_head(m.end());
                    c.fade_out = 0.0;
                    c.trim_tail(m.start);
                    result.push(c);
                    result.push(right);
                } else if head {
                    c.trim_tail(m.start);
                    result.push(c);
                } else if tail {
                    c.trim_head(m.end());
                    result.push(c);
                }
            }
            self.clips = result;
        }

        // Re-link right-hand video+audio partners split together at the exact same cut span.
        let mut groups: HashMap<String, Vec<Uuid>> = HashMap::new();
        for (cid, (link, from, to)) in &rights {
            let key = format!(
                "{}|{}|{}",
                link,
                (from * 1000.0).round() as i64,
                (to * 1000.0).round() as i64
            );
            groups.entry(key).or_default().push(*cid);
        }
        for pieces in groups.values() {
            let kinds: HashSet<TrackKind> = pieces
                .iter()
                .filter_map(|pid| self.clip(*pid).map(|c| c.kind.track_kind()))
                .collect();
            if pieces.len() > 1 && kinds.len() > 1 {
                let link = Uuid::new_v4();
                for pid in pieces {
                    if let Some(i) = self.clip_index(*pid) {
                        self.clips[i].link_id = Some(link);
                    }
                }
            }
        }
    }

    /// Splits clips at `t`. Returns IDs of the newly created right-hand pieces.
    pub fn split(&mut self, ids: &HashSet<Uuid>, t: f64) -> HashSet<Uuid> {
        let min_dur = 0.5 / self.fps;
        let mut created = HashSet::new();
        let mut link_map: HashMap<Uuid, Uuid> = HashMap::new();
        // Stable iteration order over existing clips so behaviour is deterministic
        let order: Vec<Uuid> = self
            .clips
            .iter()
            .filter(|c| ids.contains(&c.id))
            .map(|c| c.id)
            .collect();

        for id in order {
            let Some(i) = self.clip_index(id) else {
                continue;
            };
            let c = self.clips[i].clone();
            if !(t > c.start + min_dur && t < c.end() - min_dur) {
                continue;
            }
            let mut right = c.clone();
            right.id = Uuid::new_v4();
            right.fade_in = 0.0;
            right.trim_head(t);
            if let Some(l) = c.link_id {
                let mapped = *link_map.entry(l).or_insert_with(Uuid::new_v4);
                right.link_id = Some(mapped);
            }
            self.clips[i].fade_out = 0.0;
            self.clips[i].trim_tail(t);
            created.insert(right.id);
            self.clips.push(right);
        }
        created
    }

    pub fn remove(&mut self, ids: &HashSet<Uuid>, ripple: bool) {
        let mut removed: Vec<Clip> = self
            .clips
            .iter()
            .filter(|c| ids.contains(&c.id))
            .cloned()
            .collect();
        removed.sort_by(|a, b| b.start.total_cmp(&a.start));
        self.clips.retain(|c| !ids.contains(&c.id));
        if !ripple {
            return;
        }
        for r in &removed {
            for c in &mut self.clips {
                if c.track_id == r.track_id && c.start >= r.end() - 1e-6 {
                    c.start = (c.start - r.duration).max(0.0);
                }
            }
        }
    }

    /// Takes `[a, b]` out of `tracks` and closes the gap across unlocked tracks.
    pub fn ripple_remove(&mut self, a: f64, b: f64, tracks: &HashSet<Uuid>) {
        let tracks: HashSet<Uuid> = tracks
            .iter()
            .copied()
            .filter(|&id| !self.is_locked(id))
            .collect();
        let gap = b - a;
        if gap <= 1e-9 || tracks.is_empty() {
            return;
        }
        let cross_a: HashSet<Uuid> = self
            .clips
            .iter()
            .filter(|c| tracks.contains(&c.track_id) && c.start < a && c.end() > a)
            .map(|c| c.id)
            .collect();
        self.split(&cross_a, a);
        let cross_b: HashSet<Uuid> = self
            .clips
            .iter()
            .filter(|c| tracks.contains(&c.track_id) && c.start < b && c.end() > b)
            .map(|c| c.id)
            .collect();
        self.split(&cross_b, b);

        let eps = 0.5 / self.fps;
        self.clips
            .retain(|c| !(tracks.contains(&c.track_id) && c.start >= a - eps && c.end() <= b + eps));
        for c in &mut self.clips {
            if tracks.contains(&c.track_id) && c.start >= b - eps {
                c.start = (c.start - gap).max(0.0);
            }
        }
    }

    pub fn set_speed(&mut self, ids: &HashSet<Uuid>, speed: f64, sticky: bool) {
        let speed = speed.clamp(0.05, 100.0);
        self.retime(ids, sticky, |c| c.speed = speed);
    }

    pub fn set_ramp(
        &mut self,
        ids: &HashSet<Uuid>,
        speed: f64,
        points: (f64, f64, f64, f64),
        start: f64,
        end: f64,
        sticky: bool,
    ) {
        let clamp = |v: f64| v.clamp(0.05, 100.0);
        self.retime(ids, sticky, |c| {
            let s0 = c.source_start;
            let s1 = s0 + c.source_length();
            c.speed = clamp(speed);
            c.ramp = SpeedRamp::drawn(s0, s1, points, clamp(start), clamp(end), c.speed);
        });
    }

    pub fn retime<F>(&mut self, ids: &HashSet<Uuid>, sticky: bool, mut change: F)
    where
        F: FnMut(&mut Clip),
    {
        if sticky {
            let mut plain = self.clone();
            plain.retime(ids, false, change);
            let mut edited = HashMap::new();
            for c in plain.clips {
                if ids.contains(&c.id) {
                    edited.insert(c.id, c);
                }
            }
            let carried = self.carried(&edited);
            for c in &mut self.clips {
                if let Some(updated) = edited.get(&c.id).or_else(|| carried.get(&c.id)) {
                    *c = updated.clone();
                }
            }
            return;
        }

        let all_tracks: Vec<Uuid> = self
            .video_tracks
            .iter()
            .chain(self.audio_tracks.iter())
            .map(|t| t.id)
            .collect();
        let fps = self.fps;
        let snap = |t: f64| (t * fps).round() / fps;

        for track_id in all_tracks {
            let mut order: Vec<usize> = (0..self.clips.len())
                .filter(|&i| self.clips[i].track_id == track_id)
                .collect();
            order.sort_by(|&a, &b| self.clips[a].start.total_cmp(&self.clips[b].start));
            if !order
                .iter()
                .any(|&i| ids.contains(&self.clips[i].id) && self.clips[i].plays_source())
            {
                continue;
            }
            let mut shift = 0.0;
            let mut prev_end = 0.0;
            for i in order {
                let mut c = self.clips[i].clone();
                if ids.contains(&c.id) && c.plays_source() {
                    let before = c.duration;
                    c.retime(snap, 1.0 / fps, &mut change);
                    if let Some(limit) = self.source_limit(&c) {
                        if !c.is_ramped() && c.source_start + c.source_length() > limit + 1e-6 {
                            c.duration = snap(c.timeline_span(c.source_start, limit)).max(1.0 / fps);
                        }
                    }
                    c.start += shift;
                    shift += c.duration - before;
                } else if ids.contains(&c.id) {
                    c.start += shift;
                }
                c.start = c.start.max(prev_end);
                prev_end = c.end();
                self.clips[i] = c;
            }
        }
    }

    /// Sticky edges: clips touching edited clips' ends (and their linked partners) ride along.
    pub fn carried(&self, edited: &HashMap<Uuid, Clip>) -> HashMap<Uuid, Clip> {
        let touch = 0.5 / self.fps;
        let mut out: HashMap<Uuid, Clip> = HashMap::new();
        let mut queue: VecDeque<(Uuid, f64, f64)> = VecDeque::new();
        for (&id, e) in edited {
            if let Some(o) = self.clip(id) {
                queue.push_back((o.track_id, o.end(), e.end()));
            }
        }
        while let Some((track, old_end, new_end)) = queue.pop_front() {
            let shift = new_end - old_end;
            if shift.abs() <= 1e-9 || self.is_locked(track) {
                continue;
            }
            let following: Vec<&Clip> = self
                .clips
                .iter()
                .filter(|c| c.track_id == track && c.start >= old_end - touch)
                .collect();
            let Some(nearest) = following.iter().map(|c| c.start).reduce(f64::min) else {
                continue;
            };
            if following
                .iter()
                .any(|c| edited.contains_key(&c.id) && c.start <= nearest + 1e-9)
            {
                continue;
            }
            for c in following {
                if edited.contains_key(&c.id) || c.start > nearest + 1e-9 {
                    continue;
                }
                let touching = (c.start - old_end).abs() <= touch;
                let run_into = shift > 0.0 && c.start < new_end - 1e-9;
                if !touching && !run_into {
                    continue;
                }
                let s = new_end - c.start;
                let single: HashSet<Uuid> = [c.id].into_iter().collect();
                for id in self.linked(&single) {
                    if edited.contains_key(&id) {
                        continue;
                    }
                    let Some(orig) = self.clip(id) else {
                        continue;
                    };
                    if let Some(already) = out.get(&id) {
                        if already.start >= orig.start + s - 1e-9 {
                            continue;
                        }
                    }
                    let mut m = orig.clone();
                    m.start += s;
                    let m_end = m.end();
                    let m_track = m.track_id;
                    out.insert(id, m);
                    queue.push_back((m_track, orig.end(), m_end));
                }
            }
        }
        out
    }

    /// True when applying `changed` leaves nothing before zero and no track overlaps.
    pub fn fits(&self, changed: &HashMap<Uuid, Clip>) -> bool {
        if changed.values().any(|c| c.start < -1e-9) {
            return false;
        }
        let mut by_track: HashMap<Uuid, Vec<Clip>> = HashMap::new();
        for c in &self.clips {
            let eff = changed.get(&c.id).unwrap_or(c).clone();
            by_track.entry(eff.track_id).or_default().push(eff);
        }
        for group in by_track.values_mut() {
            group.sort_by(|a, b| a.start.total_cmp(&b.start));
            for pair in group.windows(2) {
                let (a, b) = (&pair[0], &pair[1]);
                if (changed.contains_key(&a.id) || changed.contains_key(&b.id))
                    && a.end() > b.start + 1e-6
                {
                    return false;
                }
            }
        }
        true
    }

    /// Stationary clip edges blocking `changed` from fitting without overlap.
    pub fn trim_blockers(&self, changed: &HashMap<Uuid, Clip>) -> Vec<(Uuid, bool)> {
        let mut blockers = Vec::new();
        let mut seen = HashSet::new();
        let mut by_track: HashMap<Uuid, Vec<Clip>> = HashMap::new();
        for c in &self.clips {
            let eff = changed.get(&c.id).unwrap_or(c).clone();
            by_track.entry(eff.track_id).or_default().push(eff);
        }
        for group in by_track.values_mut() {
            group.sort_by(|a, b| a.start.total_cmp(&b.start));
            for pair in group.windows(2) {
                let (a, b) = (&pair[0], &pair[1]);
                if !(changed.contains_key(&a.id) || changed.contains_key(&b.id))
                    || a.end() <= b.start + 1e-6
                {
                    continue;
                }
                if !changed.contains_key(&a.id) {
                    if seen.insert(a.id) {
                        blockers.push((a.id, true));
                    }
                } else if !changed.contains_key(&b.id) {
                    if seen.insert(b.id) {
                        blockers.push((b.id, false));
                    }
                } else {
                    if seen.insert(a.id) {
                        blockers.push((a.id, true));
                    }
                    if seen.insert(b.id) {
                        blockers.push((b.id, false));
                    }
                }
            }
        }
        blockers
    }

    // MARK: - Transitions

    pub fn previous_touching(&self, c: &Clip) -> Option<&Clip> {
        let tol = 0.5 / self.fps;
        self.clips.iter().find(|o| {
            o.id != c.id
                && o.track_id == c.track_id
                && o.kind != ClipKind::Audio
                && (o.end() - c.start).abs() <= tol
        })
    }

    pub fn next_touching(&self, c: &Clip) -> Option<&Clip> {
        let tol = 0.5 / self.fps;
        self.clips.iter().find(|o| {
            o.id != c.id
                && o.track_id == c.track_id
                && o.kind != ClipKind::Audio
                && (o.start - c.end()).abs() <= tol
        })
    }

    fn head_room(&self, c: &Clip) -> f64 {
        if c.plays_source() {
            c.timeline_span(0.0, c.source_start)
        } else {
            f64::INFINITY
        }
    }

    fn tail_room(&self, c: &Clip) -> f64 {
        if !c.plays_source() {
            return f64::INFINITY;
        }
        let Some(limit) = self.source_limit(c) else {
            return f64::INFINITY;
        };
        c.timeline_span(c.source_start + c.source_length(), limit).max(0.0)
    }

    pub fn transition_span(&self, a: &Clip, b: &Clip) -> Option<(f64, f64, bool)> {
        let t = b.transition_in?;
        if b.kind == ClipKind::Audio || a.kind == ClipKind::Audio {
            return None;
        }
        let cut = b.start;
        let frame = 1.0 / self.fps;
        if t.kind == TransitionKind::DipToBlack {
            let d = t.duration.min(2.0 * a.duration).min(2.0 * b.duration);
            return if d >= frame {
                Some((cut - d * 0.5, cut + d * 0.5, false))
            } else {
                None
            };
        }
        let want = t.duration.min(a.duration).min(b.duration);
        let head = self.head_room(b);
        let tail = self.tail_room(a);
        if head >= want {
            return Some((cut - want, cut, true));
        }
        if tail >= want {
            return Some((cut, cut + want, false));
        }
        let d = head.max(tail);
        if d < frame {
            return None;
        }
        if head >= tail {
            Some((cut - d, cut, true))
        } else {
            Some((cut, cut + d, false))
        }
    }

    pub fn make_room_for_transitions(&mut self, ids: &HashSet<Uuid>) {
        let frame = 1.0 / self.fps;
        let mut sorted: Vec<Uuid> = ids.iter().copied().collect();
        sorted.sort_by(|&a, &b| {
            let sa = self.clip(a).map(|c| c.start).unwrap_or(0.0);
            let sb = self.clip(b).map(|c| c.start).unwrap_or(0.0);
            sb.total_cmp(&sa)
        });
        for id in sorted {
            let Some(b) = self.clip(id).cloned() else {
                continue;
            };
            let Some(t) = b.transition_in else { continue };
            if t.kind == TransitionKind::DipToBlack
                || !b.plays_source()
                || b.is_ramped()
                || self.is_locked(b.track_id)
            {
                continue;
            }
            let Some(a) = self.previous_touching(&b).cloned() else {
                continue;
            };
            let want = t.duration.min(a.duration).min(b.duration - frame);
            let head = self.head_room(&b);
            let tail = self.tail_room(&a);
            if want <= head.max(tail) + 1e-6 {
                continue;
            }
            let need = self.snap_frame(want - head);
            if need <= 1e-9 || b.duration - need < frame {
                continue;
            }
            let single: HashSet<Uuid> = [b.id].into_iter().collect();
            let group = self.linked(&single);
            let old_end = b.end();
            for c in &mut self.clips {
                if group.contains(&c.id) && c.plays_source() && !c.is_ramped() {
                    c.source_start += need * c.speed;
                    c.duration -= need;
                    c.clamp_fades();
                }
            }
            self.pull_left(b.track_id, old_end, need);
        }
    }

    pub fn audio_crossfade(&self, c: &Clip) -> AudioCrossfade {
        let mut x = AudioCrossfade::default();
        if c.kind != ClipKind::Audio
            || c.link_id.is_none()
            || c.is_ramped()
            || c.plays_backwards()
            || !c.plays_source()
        {
            return x;
        }
        let link = c.link_id.unwrap();
        let tol = 0.5 / self.fps;
        let picture = |l: Uuid| {
            self.clips
                .iter()
                .find(|k| k.link_id == Some(l) && k.kind == ClipKind::Video)
        };
        let sound = |v: &Clip| {
            let vl = v.link_id?;
            self.clips
                .iter()
                .find(|k| k.link_id == Some(vl) && k.kind == ClipKind::Audio && k.track_id == c.track_id)
        };
        let Some(v) = picture(link) else { return x };

        if (v.start - c.start).abs() <= tol {
            if let Some(a) = self.previous_touching(v) {
                if let Some(a_sound) = sound(a) {
                    if (a_sound.end() - c.start).abs() <= tol && !a_sound.is_ramped() {
                        if let (Some((s_start, s_end, from_head)), Some(t)) =
                            (self.transition_span(a, v), v.transition_in)
                        {
                            if t.kind == TransitionKind::DipToBlack {
                                x.fade_in = Some((c.start, s_end.min(c.end()), false));
                            } else {
                                let lead = if from_head {
                                    (v.start - s_start).min(self.head_room(c)).max(0.0)
                                } else {
                                    0.0
                                };
                                x.lead_in = lead;
                                x.fade_in = Some((c.start - x.lead_in, s_end.min(c.end()), true));
                            }
                        }
                    }
                }
            }
        }

        if (v.end() - c.end()).abs() <= tol {
            if let Some(b) = self.next_touching(v) {
                if let Some(b_sound) = sound(b) {
                    if (b_sound.start - c.end()).abs() <= tol && !b_sound.is_ramped() {
                        if let (Some((s_start, s_end, from_head)), Some(t)) =
                            (self.transition_span(v, b), b.transition_in)
                        {
                            if t.kind == TransitionKind::DipToBlack {
                                x.fade_out = Some((s_start.max(c.start), c.end(), false));
                            } else {
                                let tail = if from_head {
                                    0.0
                                } else {
                                    (s_end - v.end()).min(self.tail_room(c)).max(0.0)
                                };
                                x.tail_out = tail;
                                x.fade_out = Some((s_start.max(c.start), c.end() + x.tail_out, true));
                            }
                        }
                    }
                }
            }
        }
        x
    }

    pub fn transition_plan(&self, c: &Clip) -> TransitionPlan {
        if c.kind == ClipKind::Audio {
            return TransitionPlan::default();
        }
        self.transition_plan_with_neighbors(c, self.previous_touching(c), self.next_touching(c))
    }

    pub fn transition_plan_with_neighbors(
        &self,
        c: &Clip,
        prev: Option<&Clip>,
        nxt: Option<&Clip>,
    ) -> TransitionPlan {
        let mut plan = TransitionPlan::default();
        if c.kind == ClipKind::Audio {
            return plan;
        }
        if let (Some(a), Some(t)) = (prev, c.transition_in) {
            if let Some((s_start, s_end, from_head)) = self.transition_span(a, c) {
                if t.kind == TransitionKind::DipToBlack {
                    plan.reveal = Some(TransitionEdge {
                        start: c.start,
                        end: s_end,
                        kind: t.kind,
                    });
                } else {
                    plan.reveal = Some(TransitionEdge {
                        start: s_start,
                        end: s_end,
                        kind: t.kind,
                    });
                    if from_head {
                        plan.lead_in = c.start - s_start;
                    }
                }
            }
        }
        if let Some(b) = nxt {
            if let (Some(t), Some((s_start, s_end, from_head))) =
                (b.transition_in, self.transition_span(c, b))
            {
                if t.kind == TransitionKind::DipToBlack {
                    plan.conceal = Some(TransitionEdge {
                        start: s_start,
                        end: c.end(),
                        kind: t.kind,
                    });
                } else if !from_head {
                    plan.tail_out = s_end - c.end();
                }
            }
        }
        plan
    }

    // MARK: - Gaps

    pub fn gap(&self, track: Uuid, t: f64) -> Option<(f64, f64)> {
        let here: Vec<&Clip> = self.clips.iter().filter(|c| c.track_id == track).collect();
        if here.iter().any(|c| t >= c.start && t < c.end()) {
            return None;
        }
        let before = here
            .iter()
            .filter(|c| c.end() <= t + 1e-9)
            .map(|c| c.end())
            .fold(0.0_f64, f64::max);
        let after = here
            .iter()
            .filter(|c| c.start >= t - 1e-9)
            .map(|c| c.start)
            .reduce(f64::min)?;
        if after - before > 1e-6 {
            Some((before, after))
        } else {
            None
        }
    }

    pub fn pull_left(&mut self, track: Uuid, from_time: f64, amount: f64) -> f64 {
        if self.is_locked(track) || amount <= 1e-9 {
            return 0.0;
        }
        let seeds: HashSet<Uuid> = self
            .clips
            .iter()
            .filter(|c| c.track_id == track && c.start >= from_time - 1e-6)
            .map(|c| c.id)
            .collect();
        let movers = self.unlocked(&self.linked(&seeds));
        if movers.is_empty() {
            return 0.0;
        }
        let moved = |d: f64| -> HashMap<Uuid, Clip> {
            let mut out = HashMap::new();
            for c in &self.clips {
                if movers.contains(&c.id) {
                    let mut m = c.clone();
                    m.start -= d;
                    out.insert(c.id, m);
                }
            }
            out
        };
        let mut d = amount;
        if !self.fits(&moved(d)) {
            let (mut ok, mut bad) = (0.0, d);
            for _ in 0..30 {
                let mid = (ok + bad) * 0.5;
                if self.fits(&moved(mid)) {
                    ok = mid;
                } else {
                    bad = mid;
                }
            }
            let snapped = self.snap_frame(ok);
            d = if snapped <= ok + 1e-9 { snapped } else { ok };
            if !self.fits(&moved(d)) {
                d = ok;
            }
        }
        if d <= 1e-9 {
            return 0.0;
        }
        for (id, c) in moved(d) {
            if let Some(i) = self.clip_index(id) {
                self.clips[i] = c;
            }
        }
        d
    }

    pub fn close_all_gaps(&mut self, track: Uuid) {
        for _ in 0..500 {
            let mut here: Vec<Clip> = self
                .clips
                .iter()
                .filter(|c| c.track_id == track)
                .cloned()
                .collect();
            here.sort_by(|a, b| a.start.total_cmp(&b.start));
            let Some(pair) = here.windows(2).find(|w| w[1].start - w[0].end() > 1e-6) else {
                return;
            };
            let shift = pair[1].start - pair[0].end();
            if self.pull_left(track, pair[1].start, shift) < 1e-9 {
                return;
            }
        }
    }

    pub fn unlink(&mut self, ids: &HashSet<Uuid>) {
        let all = self.linked(ids);
        for c in &mut self.clips {
            if all.contains(&c.id) {
                c.link_id = None;
            }
        }
    }

    pub fn fit_clips_to_media(&mut self, media_ids: &HashSet<Uuid>) {
        let mut gone = HashSet::new();
        for i in 0..self.clips.len() {
            let c = self.clips[i].clone();
            let Some(aid) = c.asset_id else { continue };
            if !media_ids.contains(&aid) {
                continue;
            }
            let Some(limit) = self.source_limit(&c) else {
                continue;
            };
            if limit <= 0.0 || c.source_start + c.source_length() <= limit + 1e-4 {
                continue;
            }
            if c.source_start >= limit - 1e-3 {
                gone.insert(c.id);
                continue;
            }
            let (mut lo, mut hi) = (c.start, c.end());
            for _ in 0..40 {
                let m = (lo + hi) * 0.5;
                if c.source_time(m) < limit {
                    lo = m;
                } else {
                    hi = m;
                }
            }
            self.clips[i].trim_tail(lo);
        }
        self.clips.retain(|c| !gone.contains(&c.id));
    }

    // MARK: - Captions

    pub fn captioned_clips(&self) -> Vec<&Clip> {
        if self.captions.is_none() {
            return Vec::new();
        }
        self.clips
            .iter()
            .filter(|c| {
                c.captioned == Some(true)
                    && c.kind == ClipKind::Audio
                    && c.plays_source()
                    && !c.plays_backwards()
            })
            .collect()
    }

    pub fn caption_targets(&self, ids: &HashSet<Uuid>) -> HashSet<Uuid> {
        let group = self.linked(ids);
        self.clips
            .iter()
            .filter(|c| group.contains(&c.id) && c.kind == ClipKind::Audio && c.plays_source())
            .map(|c| c.id)
            .collect()
    }

    pub fn default_caption_targets(&self) -> HashSet<Uuid> {
        let voices: HashSet<Uuid> = self
            .audio_tracks
            .iter()
            .filter_map(|t| t.duck_under)
            .collect();
        self.clips
            .iter()
            .filter(|c| {
                c.kind == ClipKind::Audio
                    && c.plays_source()
                    && self.asset(c.asset_id).is_some_and(|a| {
                        a.kind == crate::project::MediaKind::Video || voices.contains(&c.track_id)
                    })
            })
            .map(|c| c.id)
            .collect()
    }

    pub fn add_captions(&mut self, ids: &HashSet<Uuid>) {
        if self.captions.is_none() {
            self.captions = Some(CaptionTrack::default());
        }
        for c in &mut self.clips {
            if ids.contains(&c.id) {
                c.captioned = Some(true);
            }
        }
    }

    pub fn remove_captions(&mut self, ids: &HashSet<Uuid>) {
        for c in &mut self.clips {
            if ids.contains(&c.id) {
                c.captioned = None;
            }
        }
        if !self.clips.iter().any(|c| c.captioned == Some(true)) {
            self.remove_caption_track();
            return;
        }
        let still: HashSet<Uuid> = self
            .clips
            .iter()
            .filter(|c| c.captioned == Some(true))
            .filter_map(|c| c.asset_id)
            .collect();
        if let Some(fixes) = &mut self.caption_fixes {
            fixes.retain(|k, _| still.contains(k));
            if fixes.is_empty() {
                self.caption_fixes = None;
            }
        }
    }

    pub fn remove_caption_track(&mut self) {
        self.captions = None;
        self.caption_fixes = None;
        for c in &mut self.clips {
            c.captioned = None;
        }
    }

    pub fn set_caption_text(&mut self, block: &CaptionBlock, text: &str) {
        let new_words: Vec<&str> = text.split_whitespace().collect();
        let said = block.covered();
        let fixes = self
            .caption_fixes
            .get_or_insert_with(BTreeMap::new)
            .entry(block.asset_id)
            .or_default();

        let mut set_word = |source: f64, t: String, merged: bool| {
            fixes.retain(|f| (f.start - source).abs() >= 0.0005);
            fixes.push(CaptionFix {
                start: source,
                text: t,
                merged: if merged { Some(true) } else { None },
            });
        };

        if new_words.is_empty() {
            for s in said {
                set_word(s, String::new(), false);
            }
        } else if new_words.len() == said.len() {
            for (s, t) in said.into_iter().zip(new_words) {
                set_word(s, t.to_string(), false);
            }
        } else {
            let joined = new_words.join(" ");
            for (i, s) in said.into_iter().enumerate() {
                set_word(s, if i == 0 { joined.clone() } else { String::new() }, i > 0);
            }
        }
        fixes.sort_by(|a, b| a.start.total_cmp(&b.start));
    }

    // MARK: - Folders & Sanitize

    pub fn prune_folders(&mut self, keeping: &HashSet<Uuid>) {
        if let Some(folders) = self.folders.take() {
            let kept: Vec<MediaFolder> = folders
                .into_iter()
                .filter(|f| {
                    keeping.contains(&f.id)
                        || self
                            .assets
                            .iter()
                            .any(|a| MediaFolder::contains(&f.path, &a.path))
                })
                .collect();
            self.folders = if kept.is_empty() { None } else { Some(kept) };
        }
    }

    pub fn sanitize(&mut self) {
        let track_ids: HashSet<Uuid> = self
            .video_tracks
            .iter()
            .chain(self.audio_tracks.iter())
            .map(|t| t.id)
            .collect();
        self.clips
            .retain(|c| track_ids.contains(&c.track_id) && c.duration > 1e-6);
        for c in &mut self.clips {
            c.start = c.start.max(0.0);
            c.clamp_fades();
            let len = c.duration;
            if let Some(tr) = &mut c.transform {
                if let Some(z) = &mut tr.zoom {
                    z.fit(len);
                }
                if let Some(xm) = &mut tr.x_move {
                    xm.fit(len);
                }
                if let Some(ym) = &mut tr.y_move {
                    ym.fit(len);
                }
            }
        }
        if self.captions.is_some() && !self.clips.iter().any(|c| c.captioned == Some(true)) {
            self.captions = None;
            self.caption_fixes = None;
        }
    }
}
