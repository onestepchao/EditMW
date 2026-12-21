//! Port of `Model/Equalizer.swift`: per-clip 3-band equalizer + 80 Hz rumble cut and presets.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::project::{ClipKind, Project};

fn default_true() -> bool {
    true
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EqualizerBand {
    pub hz: f64,
    pub db: f64,
    pub q: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EqualizerPreset {
    ClearerVoice,
    BackgroundMusic,
    Fuller,
    Crisper,
    PhoneCall,
}

impl EqualizerPreset {
    pub const ALL: &'static [Self] = &[
        Self::ClearerVoice,
        Self::BackgroundMusic,
        Self::Fuller,
        Self::Crisper,
        Self::PhoneCall,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::ClearerVoice => "Clearer Voice",
            Self::BackgroundMusic => "Background Music",
            Self::Fuller => "Fuller",
            Self::Crisper => "Crisper",
            Self::PhoneCall => "Phone Call",
        }
    }

    /// Key used by MCP agents (`clearer_voice`, `background_music`, etc.).
    pub fn key(self) -> &'static str {
        match self {
            Self::ClearerVoice => "clearer_voice",
            Self::BackgroundMusic => "background_music",
            Self::Fuller => "fuller",
            Self::Crisper => "crisper",
            Self::PhoneCall => "phone_call",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        let norm = key.trim().to_ascii_lowercase().replace([' ', '-'], "_");
        Self::ALL.iter().copied().find(|p| {
            p.key() == norm
                || match (p, norm.as_str()) {
                    (Self::ClearerVoice, "clearervoice") => true,
                    (Self::BackgroundMusic, "backgroundmusic") => true,
                    (Self::PhoneCall, "phonecall") => true,
                    _ => false,
                }
        })
    }

    pub fn equalizer(self) -> Equalizer {
        match self {
            Self::ClearerVoice => Equalizer::with_bands(-2.0, 1.5, 2.5, true),
            Self::BackgroundMusic => Equalizer::with_bands(1.0, -4.0, 1.5, false),
            Self::Fuller => Equalizer::with_bands(3.0, -1.0, -3.0, false),
            Self::Crisper => Equalizer::with_bands(-1.0, 1.0, 4.0, false),
            Self::PhoneCall => Equalizer::with_bands(-12.0, 4.0, -12.0, true),
        }
    }
}

/// A clip's equalizer: Bass, Mid and Treble, each boosted or cut, and a low cut under the rumble.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Equalizer {
    #[serde(default = "default_true")]
    pub on: bool,
    #[serde(default)]
    pub cut_rumble: bool,
    #[serde(default)]
    pub bass: f64,
    #[serde(default)]
    pub mid: f64,
    #[serde(default)]
    pub treble: f64,
}

impl Default for Equalizer {
    fn default() -> Self {
        Self {
            on: true,
            cut_rumble: false,
            bass: 0.0,
            mid: 0.0,
            treble: 0.0,
        }
    }
}

impl<'de> Deserialize<'de> for Equalizer {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Raw {
            #[serde(default = "default_true")]
            on: bool,
            #[serde(default)]
            cut_rumble: bool,
            #[serde(default)]
            bass: f64,
            #[serde(default)]
            mid: f64,
            #[serde(default)]
            treble: f64,
        }
        let raw = Raw::deserialize(deserializer)?;
        Ok(Self {
            on: raw.on,
            cut_rumble: raw.cut_rumble,
            bass: raw.bass.clamp(Self::DB_MIN, Self::DB_MAX),
            mid: raw.mid.clamp(Self::DB_MIN, Self::DB_MAX),
            treble: raw.treble.clamp(Self::DB_MIN, Self::DB_MAX),
        })
    }
}

impl Equalizer {
    pub const DB_MIN: f64 = -12.0;
    pub const DB_MAX: f64 = 12.0;
    pub const RUMBLE_HZ: f64 = 80.0;
    pub const RUMBLE_Q: f64 = 0.71;
    pub const BAND_COUNT: usize = 3;

    pub fn with_bands(bass: f64, mid: f64, treble: f64, cut_rumble: bool) -> Self {
        Self {
            on: true,
            cut_rumble,
            bass: bass.clamp(Self::DB_MIN, Self::DB_MAX),
            mid: mid.clamp(Self::DB_MIN, Self::DB_MAX),
            treble: treble.clamp(Self::DB_MIN, Self::DB_MAX),
        }
    }

    pub fn bands(&self) -> [EqualizerBand; 3] {
        [
            EqualizerBand {
                hz: 150.0,
                db: self.bass,
                q: 0.7,
            },
            EqualizerBand {
                hz: 1000.0,
                db: self.mid,
                q: 0.7,
            },
            EqualizerBand {
                hz: 5000.0,
                db: self.treble,
                q: 0.7,
            },
        ]
    }

    /// True when enabled and either `cut_rumble` is on or a band is non-zero.
    pub fn is_active(&self) -> bool {
        self.on && (self.cut_rumble || self.bands().iter().any(|b| b.db.abs() > 0.001))
    }

    pub fn preset(&self) -> Option<EqualizerPreset> {
        let mut norm = *self;
        norm.on = true;
        EqualizerPreset::ALL
            .iter()
            .copied()
            .find(|p| {
                let target = p.equalizer();
                norm.cut_rumble == target.cut_rumble
                    && (norm.bass - target.bass).abs() < 1e-6
                    && (norm.mid - target.mid).abs() < 1e-6
                    && (norm.treble - target.treble).abs() < 1e-6
            })
    }
}

/// A clip's equalizer over its stretch of the timeline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EqualizerSpan {
    pub start: f64,
    pub end: f64,
    pub eq: Equalizer,
}

impl Project {
    /// True if any audio clip has an active equalizer.
    pub fn uses_equalizer(&self) -> bool {
        self.clips
            .iter()
            .any(|c| c.kind == ClipKind::Audio && c.eq.is_some_and(|e| e.is_active()))
    }

    /// Active equalizers by audio track, sorted in timeline order.
    pub fn equalizer_spans(&self) -> HashMap<Uuid, Vec<EqualizerSpan>> {
        let mut out: HashMap<Uuid, Vec<EqualizerSpan>> = HashMap::new();
        for c in &self.clips {
            if c.kind == ClipKind::Audio {
                if let Some(eq) = c.eq {
                    if eq.is_active() {
                        out.entry(c.track_id).or_default().push(EqualizerSpan {
                            start: c.start,
                            end: c.end(),
                            eq,
                        });
                    }
                }
            }
        }
        for spans in out.values_mut() {
            spans.sort_by(|a, b| a.start.total_cmp(&b.start));
        }
        out
    }
}
