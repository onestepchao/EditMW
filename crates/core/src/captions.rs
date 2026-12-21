//! Port of `Model/Captions.swift`: caption track, styling, word fixes, and block models.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::project::{Rgba, TextShadow};

fn default_caption_size() -> f64 {
    64.0
}

fn default_caption_y() -> f64 {
    0.78
}

fn default_true() -> bool {
    true
}

fn default_white() -> Rgba {
    Rgba::WHITE
}

fn default_highlight() -> Rgba {
    Rgba {
        r: 1.0,
        g: 0.84,
        b: 0.25,
        a: 1.0,
    }
}

fn default_black() -> Rgba {
    Rgba::BLACK
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CaptionAlign {
    Left,
    #[default]
    Center,
    Right,
}

impl CaptionAlign {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
        }
    }

    pub fn from_key(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "left" => Some(Self::Left),
            "center" | "centre" => Some(Self::Center),
            "right" => Some(Self::Right),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionTrack {
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub style: CaptionStyle,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionStyle {
    #[serde(default = "default_caption_size")]
    pub size: f64,
    #[serde(default = "default_caption_y")]
    pub y: f64,
    #[serde(default = "default_true")]
    pub highlight: bool,
    #[serde(default = "default_white")]
    pub text_color: Rgba,
    #[serde(default = "default_highlight")]
    pub highlight_color: Rgba,
    #[serde(default = "default_true")]
    pub outline: bool,
    #[serde(default = "default_black")]
    pub outline_color: Rgba,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracking: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<TextShadow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<CaptionAlign>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reveal: Option<bool>,
}

impl Default for CaptionStyle {
    fn default() -> Self {
        Self {
            size: default_caption_size(),
            y: default_caption_y(),
            highlight: true,
            text_color: default_white(),
            highlight_color: default_highlight(),
            outline: true,
            outline_color: default_black(),
            font_name: None,
            bold: None,
            tracking: None,
            shadow: None,
            align: None,
            x: None,
            reveal: None,
        }
    }
}

impl CaptionStyle {
    pub const SIZE_MIN: f64 = 28.0;
    pub const SIZE_MAX: f64 = 400.0;
    pub const TRACKING_MIN: f64 = -50.0;
    pub const TRACKING_MAX: f64 = 100.0;

    pub fn is_bold(&self) -> bool {
        self.bold.unwrap_or(true)
    }

    pub fn alignment(&self) -> CaptionAlign {
        self.align.unwrap_or(CaptionAlign::Center)
    }

    pub fn resting_across(align: CaptionAlign) -> f64 {
        match align {
            CaptionAlign::Left => 0.07,
            CaptionAlign::Center => 0.5,
            CaptionAlign::Right => 0.93,
        }
    }

    pub fn across(&self) -> f64 {
        self.x.unwrap_or_else(|| Self::resting_across(self.alignment()))
    }

    pub fn reveals(&self) -> bool {
        self.reveal == Some(true)
    }

    pub fn shows_shadow(&self) -> bool {
        self.shadow.is_some_and(|s| s.on)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionFix {
    pub start: f64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CaptionWord {
    pub start: f64,
    pub end: f64,
    pub text: String,
    pub source: f64,
    pub covers: Vec<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CaptionBlock {
    pub clip_id: Uuid,
    pub asset_id: Uuid,
    pub start: f64,
    pub end: f64,
    pub words: Vec<CaptionWord>,
}

impl CaptionBlock {
    pub fn id(&self) -> String {
        let mut buf = Uuid::encode_buffer();
        let upper = self.clip_id.hyphenated().encode_upper(&mut buf);
        let first_src = self.words.first().map(|w| w.source).unwrap_or(0.0);
        format!("{upper}@{}", (first_src * 1000.0) as i64)
    }

    pub fn text(&self) -> String {
        self.words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn covered(&self) -> Vec<f64> {
        let mut out = Vec::new();
        for w in &self.words {
            for &c in &w.covers {
                if out.last().copied() != Some(c) && !out.contains(&c) {
                    out.push(c);
                }
            }
        }
        out
    }
}
