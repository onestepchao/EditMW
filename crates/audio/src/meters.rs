//! Exact port of `Engine/Meters.swift`: per-track and master L/R dBFS meters read from waveform
//! peaks at the playhead, with smooth falling release, 0.5s peak hold, and 0 dBFS clip indicator.

use std::collections::HashMap;
use std::time::Instant;

use editroom_core::{db_to_linear, ClipKind, Project};
use editroom_media::MediaStore;
use serde::Serialize;
use uuid::Uuid;

pub const METER_FLOOR: f64 = -60.0;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeterReading {
    pub level: f64,
    pub peak: f64,
    pub clipped: bool,
}

impl Default for MeterReading {
    fn default() -> Self {
        Self {
            level: METER_FLOOR,
            peak: METER_FLOOR,
            clipped: false,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeterSnapshot {
    pub tracks: HashMap<String, MeterReading>,
    pub master: MeterReading,
    pub master_left: MeterReading,
    pub master_right: MeterReading,
}

pub struct MeterState {
    tracks: HashMap<Uuid, MeterReading>,
    master: MeterReading,
    master_left: MeterReading,
    master_right: MeterReading,
    hold_until: HashMap<Uuid, f64>,
    master_hold: f64,
    left_hold: f64,
    right_hold: f64,
    origin: Instant,
    idle_zeroed: bool,
}

impl Default for MeterState {
    fn default() -> Self {
        Self::new()
    }
}

impl MeterState {
    const RELEASE: f64 = 4.0;
    const PEAK_HOLD: f64 = 0.5;
    const PEAK_FALL: f64 = 2.0;

    pub fn new() -> Self {
        Self {
            tracks: HashMap::new(),
            master: MeterReading::default(),
            master_left: MeterReading::default(),
            master_right: MeterReading::default(),
            hold_until: HashMap::new(),
            master_hold: 0.0,
            left_hold: 0.0,
            right_hold: 0.0,
            origin: Instant::now(),
            idle_zeroed: true,
        }
    }

    pub fn update(&mut self, project: &Project, media: &MediaStore, t: f64, playing: bool) {
        if !playing {
            if self.idle_zeroed {
                return;
            }
            self.idle_zeroed = true;
            for v in self.tracks.values_mut() {
                *v = MeterReading::default();
            }
            self.master = MeterReading::default();
            self.master_left = MeterReading::default();
            self.master_right = MeterReading::default();
            return;
        }
        self.idle_zeroed = false;
        let now = self.origin.elapsed().as_secs_f64();

        let any_solo = project.audio_tracks.iter().any(|tr| tr.solo);
        let mut audible_tracks: HashMap<Uuid, f64> = HashMap::new();
        for tr in &project.audio_tracks {
            if !tr.muted && (!any_solo || tr.solo) {
                audible_tracks.insert(tr.id, db_to_linear(tr.gain_db));
            }
        }

        let mut levels: HashMap<Uuid, (f64, f64, f64)> = HashMap::new();
        if !audible_tracks.is_empty() {
            for c in &project.clips {
                if c.kind != ClipKind::Audio || t < c.start || t >= c.end() {
                    continue;
                }
                if !audible_tracks.contains_key(&c.track_id) {
                    continue;
                }
                let Some(aid) = c.asset_id else { continue };
                let Some(wf) = media.waveform(aid, c.plays_backwards()) else {
                    continue;
                };
                if wf.peaks.is_empty() {
                    continue;
                }
                let src = c.source_time(t);
                let hi = ((src * wf.peaks_per_second) as usize).min(wf.peaks.len() - 1);
                let lo = ((src - 0.03 * c.speed_at_source(src)).max(0.0) * wf.peaks_per_second) as usize;
                if hi < lo {
                    continue;
                }
                let (mut p, mut pl, mut pr) = (0.0f32, 0.0f32, 0.0f32);
                for i in lo..=hi {
                    p = p.max(wf.peaks[i]);
                    if i < wf.left.len() {
                        pl = pl.max(wf.left[i]);
                    }
                    if i < wf.right.len() {
                        pr = pr.max(wf.right[i]);
                    }
                }
                let g = db_to_linear(c.gain_db) * c.fade_gain(t);
                let entry = levels.entry(c.track_id).or_insert((0.0, 0.0, 0.0));
                entry.0 = entry.0.max(p as f64 * g);
                entry.1 = entry.1.max(pl as f64 * g);
                entry.2 = entry.2.max(pr as f64 * g);
            }
        }

        let (mut power, mut power_l, mut power_r) = (0.0, 0.0, 0.0);
        let mut next_tracks = HashMap::with_capacity(project.audio_tracks.len());
        for tr in &project.audio_tracks {
            let (mut l, mut ll, mut lr) = (0.0, 0.0, 0.0);
            if let (Some(&tg), Some(&(p, pl, pr))) = (audible_tracks.get(&tr.id), levels.get(&tr.id)) {
                l = p * tg;
                ll = pl * tg;
                lr = pr * tg;
            }
            power += l * l;
            power_l += ll * ll;
            power_r += lr * lr;
            let hold = self.hold_until.entry(tr.id).or_insert(0.0);
            let old = self.tracks.get(&tr.id).copied().unwrap_or_default();
            next_tracks.insert(tr.id, Self::advance(old, Self::db(l), hold, now));
        }

        let sum = |p: f64| if p > 0.0 { (10.0 * p.log10()).max(METER_FLOOR) } else { METER_FLOOR };
        self.master = Self::advance(self.master, sum(power), &mut self.master_hold, now);
        self.master_left = Self::advance(self.master_left, sum(power_l), &mut self.left_hold, now);
        self.master_right = Self::advance(self.master_right, sum(power_r), &mut self.right_hold, now);
        self.tracks = next_tracks;
    }

    pub fn snapshot(&self) -> MeterSnapshot {
        let tracks = self
            .tracks
            .iter()
            .map(|(id, &r)| {
                let mut buf = Uuid::encode_buffer();
                (id.hyphenated().encode_upper(&mut buf).to_string(), r)
            })
            .collect();
        MeterSnapshot {
            tracks,
            master: self.master,
            master_left: self.master_left,
            master_right: self.master_right,
        }
    }

    pub fn master(&self) -> MeterReading {
        self.master
    }

    fn advance(old: MeterReading, reading: f64, hold: &mut f64, now: f64) -> MeterReading {
        let mut r = old;
        r.level = reading.max((old.level - Self::RELEASE).max(METER_FLOOR));
        if reading >= old.peak {
            r.peak = reading;
            *hold = now + Self::PEAK_HOLD;
        } else if now > *hold {
            r.peak = (old.peak - Self::PEAK_FALL).max(METER_FLOOR);
        }
        r.clipped = reading >= -0.1;
        r
    }

    fn db(linear: f64) -> f64 {
        if linear > 0.0 {
            (20.0 * linear.log10()).max(METER_FLOOR)
        } else {
            METER_FLOOR
        }
    }
}
