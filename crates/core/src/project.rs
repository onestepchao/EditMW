//! Port of `Model/Project.swift`, `Model/MediaFolders.swift`, `Magic/MagicHistory.swift`, and
//! `SavedDocument` — exact `.room` JSON compatibility with macOS Editroom.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::captions::{CaptionFix, CaptionTrack};
use crate::color_grade::ColorGrade;
use crate::equalizer::Equalizer;
use crate::serde_swift::{opt_base64, opt_upper_uuid, swift_uuid_map, upper_uuid};
use crate::speed_ramp::SpeedRamp;
use crate::zoom_move::ClipTransform;

fn default_true() -> bool {
    true
}

fn default_one() -> f64 {
    1.0
}

fn default_duck_db() -> f64 {
    -12.0
}

fn default_text_string() -> String {
    "Text".to_string()
}

fn default_font_name() -> String {
    "Helvetica".to_string()
}

fn default_text_size() -> f64 {
    110.0
}

fn default_half() -> f64 {
    0.5
}

fn default_outline_width() -> f64 {
    6.0
}

fn default_shadow_opacity() -> f64 {
    0.6
}

fn default_shadow_blur() -> f64 {
    14.0
}

fn default_shadow_distance() -> f64 {
    5.0
}

fn default_clip_color() -> Rgba {
    Rgba {
        r: 0.16,
        g: 0.16,
        b: 0.2,
        a: 1.0,
    }
}

fn default_mask_size() -> f64 {
    0.6
}

fn default_levels_white() -> f64 {
    255.0
}

fn default_voice_amount() -> f64 {
    100.0
}

fn default_blend_mode() -> BlendMode {
    BlendMode::Screen
}

fn default_grain_amount() -> f64 {
    45.0
}

fn default_grain_size() -> f64 {
    30.0
}

fn default_grain_roughness() -> f64 {
    10.0
}

fn default_chroma_threshold() -> f64 {
    40.0
}

fn default_chroma_feather() -> f64 {
    10.0
}

fn default_transition_duration() -> f64 {
    0.5
}

fn default_width() -> i32 {
    1920
}

fn default_height() -> i32 {
    1080
}

fn default_fps() -> f64 {
    30.0
}

fn default_doc_version() -> i32 {
    1
}

// MARK: - Value types

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rgba {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Rgba {
    pub const WHITE: Self = Self {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 1.0,
    };
    pub const BLACK: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    };
}

impl Default for Rgba {
    fn default() -> Self {
        Self::WHITE
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TrackKind {
    Video,
    Audio,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    #[serde(with = "upper_uuid")]
    pub id: Uuid,
    pub kind: TrackKind,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub muted: bool,
    #[serde(default, rename = "gainDB")]
    pub gain_db: f64,
    #[serde(default)]
    pub solo: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "opt_upper_uuid")]
    pub duck_under: Option<Uuid>,
    #[serde(default = "default_duck_db", rename = "duckDB")]
    pub duck_db: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Track {
    pub fn new(kind: TrackKind) -> Self {
        Self {
            id: Uuid::new_v4(),
            kind,
            hidden: false,
            muted: false,
            gain_db: 0.0,
            solo: false,
            locked: false,
            duck_under: None,
            duck_db: -12.0,
            name: None,
        }
    }

    /// Names the track without surrounding whitespace; a blank string leaves it unnamed.
    pub fn rename(&mut self, new_name: &str) {
        let trimmed = new_name.trim();
        self.name = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClipKind {
    Video,
    Audio,
    Image,
    Solid,
    Text,
}

impl ClipKind {
    pub fn track_kind(self) -> TrackKind {
        if self == Self::Audio {
            TrackKind::Audio
        } else {
            TrackKind::Video
        }
    }

    pub fn uses_source(self) -> bool {
        matches!(self, Self::Video | Self::Audio)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextOutline {
    #[serde(default = "default_true")]
    pub on: bool,
    #[serde(default = "Rgba::black")]
    pub color: Rgba,
    #[serde(default = "default_outline_width")]
    pub width: f64,
}

impl Rgba {
    fn black() -> Self {
        Self::BLACK
    }
}

impl Default for TextOutline {
    fn default() -> Self {
        Self {
            on: true,
            color: Rgba::BLACK,
            width: 6.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextShadow {
    #[serde(default = "default_true")]
    pub on: bool,
    #[serde(default = "Rgba::black")]
    pub color: Rgba,
    #[serde(default = "default_shadow_opacity")]
    pub opacity: f64,
    #[serde(default = "default_shadow_blur")]
    pub blur: f64,
    #[serde(default = "default_shadow_distance")]
    pub distance: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
}

impl Default for TextShadow {
    fn default() -> Self {
        Self {
            on: true,
            color: Rgba::BLACK,
            opacity: 0.6,
            blur: 14.0,
            distance: 5.0,
            angle: None,
        }
    }
}

impl TextShadow {
    /// Offset at `scale` points per point, in y-up coordinates (matches Mac Core Graphics).
    pub fn offset(&self, scale: f64) -> (f64, f64) {
        match self.angle {
            None => (0.0, -self.distance * scale),
            Some(deg) => {
                let a = deg * std::f64::consts::PI / 180.0;
                (a.sin() * self.distance * scale, a.cos() * self.distance * scale)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextStyle {
    #[serde(default = "default_text_string")]
    pub string: String,
    #[serde(default = "default_font_name")]
    pub font_name: String,
    #[serde(default = "default_true")]
    pub bold: bool,
    #[serde(default = "default_text_size")]
    pub size: f64,
    #[serde(default)]
    pub color: Rgba,
    #[serde(default = "default_half")]
    pub x: f64,
    #[serde(default = "default_half")]
    pub y: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<TextOutline>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<TextShadow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracking: Option<f64>,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            string: "Text".to_string(),
            font_name: "Helvetica".to_string(),
            bold: true,
            size: 110.0,
            color: Rgba::WHITE,
            x: 0.5,
            y: 0.5,
            outline: None,
            shadow: None,
            tracking: None,
        }
    }
}

impl TextStyle {
    pub fn shows_outline(&self) -> bool {
        self.outline.as_ref().is_some_and(|o| o.on && o.width > 0.0)
    }

    pub fn shows_shadow(&self) -> bool {
        self.shadow.as_ref().is_some_and(|s| s.on)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FadeCurve {
    #[default]
    Linear,
    EaseIn,
    EaseOut,
    Smooth,
}

impl FadeCurve {
    pub fn label(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::EaseIn => "Exponential",
            Self::EaseOut => "Logarithmic",
            Self::Smooth => "S-Curve",
        }
    }

    pub fn apply(self, x: f64) -> f64 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Self::Linear => x,
            Self::EaseIn => x * x * x,
            Self::EaseOut => 1.0 - (1.0 - x).powi(3),
            Self::Smooth => x * x * (3.0 - 2.0 * x),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AudioCrossfade {
    pub lead_in: f64,
    pub tail_out: f64,
    pub fade_in: Option<(f64, f64, bool)>,
    pub fade_out: Option<(f64, f64, bool)>,
}

impl AudioCrossfade {
    pub fn is_none(&self) -> bool {
        self.fade_in.is_none() && self.fade_out.is_none()
    }

    pub fn gain(&self, t: f64) -> f64 {
        let mut g = 1.0_f64;
        if let Some((start, end, power)) = self.fade_in {
            if end - start > 1e-6 {
                let k = ((t - start) / (end - start)).clamp(0.0, 1.0);
                g = g.min(if power { (k * std::f64::consts::FRAC_PI_2).sin() } else { k });
            }
        }
        if let Some((start, end, power)) = self.fade_out {
            if end - start > 1e-6 {
                let k = ((end - t) / (end - start)).clamp(0.0, 1.0);
                g = g.min(if power { (k * std::f64::consts::FRAC_PI_2).sin() } else { k });
            }
        }
        g
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TransitionKind {
    #[default]
    Dissolve,
    DipToBlack,
    Wipe,
}

impl TransitionKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Dissolve => "Dissolve",
            Self::DipToBlack => "Dip to Black",
            Self::Wipe => "Wipe",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Transition {
    #[serde(default)]
    pub kind: TransitionKind,
    #[serde(default = "default_transition_duration")]
    pub duration: f64,
}

impl Default for Transition {
    fn default() -> Self {
        Self {
            kind: TransitionKind::Dissolve,
            duration: 0.5,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransitionEdge {
    pub start: f64,
    pub end: f64,
    pub kind: TransitionKind,
}

impl TransitionEdge {
    pub fn progress(&self, t: f64) -> f64 {
        ((t - self.start) / (self.end - self.start).max(1e-6)).clamp(0.0, 1.0)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TransitionPlan {
    pub lead_in: f64,
    pub tail_out: f64,
    pub reveal: Option<TransitionEdge>,
    pub conceal: Option<TransitionEdge>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReverseSource {
    #[serde(rename = "assetID", with = "upper_uuid")]
    pub asset_id: Uuid,
    pub source_start: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipMask {
    #[serde(default = "default_true")]
    pub on: bool,
    #[serde(default = "default_half")]
    pub x: f64,
    #[serde(default = "default_half")]
    pub y: f64,
    #[serde(default = "default_mask_size")]
    pub width: f64,
    #[serde(default = "default_mask_size")]
    pub height: f64,
    #[serde(default)]
    pub rotation: f64,
    #[serde(default)]
    pub feather: f64,
    #[serde(default)]
    pub corners: f64,
    #[serde(default)]
    pub keep_outside: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<f64>,
}

impl Default for ClipMask {
    fn default() -> Self {
        Self {
            on: true,
            x: 0.5,
            y: 0.5,
            width: 0.6,
            height: 0.6,
            rotation: 0.0,
            feather: 0.0,
            corners: 0.0,
            keep_outside: false,
            shadow: None,
        }
    }
}

impl ClipMask {
    pub fn drop_shadow(&self) -> Option<TextShadow> {
        let s = self.shadow.filter(|&v| v > 0.0)?;
        let k = s.min(100.0) / 100.0;
        Some(TextShadow {
            on: true,
            color: Rgba::BLACK,
            opacity: 0.8 * k,
            blur: 12.0 + 48.0 * k,
            distance: 4.0 + 14.0 * k,
            angle: None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HueRange {
    Master,
    Reds,
    Yellows,
    Greens,
    Cyans,
    Blues,
    Magentas,
}

impl HueRange {
    pub fn hue(self) -> Option<f64> {
        match self {
            Self::Master => None,
            Self::Reds => Some(0.0),
            Self::Yellows => Some(60.0),
            Self::Greens => Some(120.0),
            Self::Cyans => Some(180.0),
            Self::Blues => Some(240.0),
            Self::Magentas => Some(300.0),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HueShift {
    #[serde(default)]
    pub hue: f64,
    #[serde(default)]
    pub saturation: f64,
    #[serde(default)]
    pub lightness: f64,
}

impl HueShift {
    pub fn is_zero(&self) -> bool {
        self.hue == 0.0 && self.saturation == 0.0 && self.lightness == 0.0
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HueSaturation {
    #[serde(default = "default_true")]
    pub on: bool,
    #[serde(default)]
    pub shifts: BTreeMap<HueRange, HueShift>,
}

impl Default for HueSaturation {
    fn default() -> Self {
        Self {
            on: true,
            shifts: BTreeMap::new(),
        }
    }
}

impl HueSaturation {
    pub fn shift(&self, r: HueRange) -> HueShift {
        self.shifts.get(&r).copied().unwrap_or_default()
    }

    pub fn is_neutral(&self) -> bool {
        self.shifts.values().all(HueShift::is_zero)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LevelsAdjust {
    #[serde(default = "default_true")]
    pub on: bool,
    #[serde(default)]
    pub black: f64,
    #[serde(default = "default_levels_white")]
    pub white: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midtones: Option<f64>,
}

impl Default for LevelsAdjust {
    fn default() -> Self {
        Self {
            on: true,
            black: 0.0,
            white: 255.0,
            midtones: None,
        }
    }
}

impl LevelsAdjust {
    pub const MIDTONE_MIN: f64 = 0.01;
    pub const MIDTONE_MAX: f64 = 9.99;

    pub fn gamma(&self) -> f64 {
        self.midtones.unwrap_or(1.0).clamp(Self::MIDTONE_MIN, Self::MIDTONE_MAX)
    }

    pub fn is_neutral(&self) -> bool {
        self.black <= 0.0 && self.white >= 255.0 && (self.gamma() - 1.0).abs() < 0.005
    }

    pub fn mid_point(&self) -> f64 {
        self.black + (self.white - self.black) * 0.5_f64.powf(self.gamma())
    }

    pub fn mid_range(&self) -> (f64, f64) {
        let gap = 2.0_f64.min((self.white - self.black) / 4.0);
        (self.black + gap, self.white - gap)
    }

    pub fn midtones_at(&self, x: f64) -> Option<f64> {
        let (lo, hi) = self.mid_range();
        let x = x.clamp(lo, hi);
        if (x - (self.black + self.white) * 0.5).abs() <= 0.5 {
            return None;
        }
        let u = (x - self.black) / (self.white - self.black).max(1e-6);
        Some((u.ln() / 0.5_f64.ln()).clamp(Self::MIDTONE_MIN, Self::MIDTONE_MAX))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceIsolation {
    #[serde(default = "default_true")]
    pub on: bool,
    #[serde(default = "default_voice_amount")]
    pub amount: f64,
}

impl Default for VoiceIsolation {
    fn default() -> Self {
        Self {
            on: true,
            amount: 100.0,
        }
    }
}

impl VoiceIsolation {
    pub fn mix(&self) -> (f64, f64) {
        (1.0, 1.0 - self.amount.clamp(0.0, 100.0) / 100.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BlendMode {
    Normal,
    Darken,
    Multiply,
    ColorBurn,
    LinearBurn,
    Lighten,
    Screen,
    ColorDodge,
    Add,
    Overlay,
    SoftLight,
    HardLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl Default for BlendMode {
    fn default() -> Self {
        Self::Screen
    }
}

impl BlendMode {
    pub const ALL: &'static [Self] = &[
        Self::Normal,
        Self::Darken,
        Self::Multiply,
        Self::ColorBurn,
        Self::LinearBurn,
        Self::Lighten,
        Self::Screen,
        Self::ColorDodge,
        Self::Add,
        Self::Overlay,
        Self::SoftLight,
        Self::HardLight,
        Self::Difference,
        Self::Exclusion,
        Self::Hue,
        Self::Saturation,
        Self::Color,
        Self::Luminosity,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Darken => "Darken",
            Self::Multiply => "Multiply",
            Self::ColorBurn => "Color Burn",
            Self::LinearBurn => "Linear Burn",
            Self::Lighten => "Lighten",
            Self::Screen => "Screen",
            Self::ColorDodge => "Color Dodge",
            Self::Add => "Add",
            Self::Overlay => "Overlay",
            Self::SoftLight => "Soft Light",
            Self::HardLight => "Hard Light",
            Self::Difference => "Difference",
            Self::Exclusion => "Exclusion",
            Self::Hue => "Hue",
            Self::Saturation => "Saturation",
            Self::Color => "Color",
            Self::Luminosity => "Luminosity",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Darken => "darken",
            Self::Multiply => "multiply",
            Self::ColorBurn => "color_burn",
            Self::LinearBurn => "linear_burn",
            Self::Lighten => "lighten",
            Self::Screen => "screen",
            Self::ColorDodge => "color_dodge",
            Self::Add => "add",
            Self::Overlay => "overlay",
            Self::SoftLight => "soft_light",
            Self::HardLight => "hard_light",
            Self::Difference => "difference",
            Self::Exclusion => "exclusion",
            Self::Hue => "hue",
            Self::Saturation => "saturation",
            Self::Color => "color",
            Self::Luminosity => "luminosity",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        let norm = key.trim().to_ascii_lowercase().replace([' ', '-'], "_");
        Self::ALL.iter().copied().find(|m| {
            m.key() == norm
                || m.key().replace('_', "") == norm.replace('_', "")
        })
    }

    /// Integer code passed to the WGSL composite shader (`0 = Normal`).
    pub fn shader_code(self) -> u32 {
        match self {
            Self::Normal => 0,
            Self::Darken => 1,
            Self::Multiply => 2,
            Self::ColorBurn => 3,
            Self::LinearBurn => 4,
            Self::Lighten => 5,
            Self::Screen => 6,
            Self::ColorDodge => 7,
            Self::Add => 8,
            Self::Overlay => 9,
            Self::SoftLight => 10,
            Self::HardLight => 11,
            Self::Difference => 12,
            Self::Exclusion => 13,
            Self::Hue => 14,
            Self::Saturation => 15,
            Self::Color => 16,
            Self::Luminosity => 17,
        }
    }
}

/// How a clip's picture combines with the tracks under it (`ClipBlend` in `Project.swift`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipBlend {
    #[serde(default = "default_true")]
    pub on: bool,
    #[serde(default = "default_blend_mode")]
    pub mode: BlendMode,
    #[serde(default = "default_voice_amount")]
    pub opacity: f64,
}

impl Default for ClipBlend {
    fn default() -> Self {
        Self {
            on: true,
            mode: BlendMode::Screen,
            opacity: 100.0,
        }
    }
}

impl ClipBlend {
    pub fn is_neutral(&self) -> bool {
        self.mode == BlendMode::Normal && self.opacity >= 100.0
    }
}

/// Film grain (`FilmGrain` in `Project.swift`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilmGrain {
    #[serde(default = "default_true")]
    pub on: bool,
    #[serde(default = "default_grain_amount")]
    pub amount: f64,
    #[serde(default = "default_grain_size")]
    pub size: f64,
    #[serde(default = "default_grain_roughness")]
    pub roughness: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chroma: Option<f64>,
}

impl Default for FilmGrain {
    fn default() -> Self {
        Self {
            on: true,
            amount: 45.0,
            size: 30.0,
            roughness: 10.0,
            chroma: None,
        }
    }
}

impl FilmGrain {
    pub fn colour(&self) -> f64 {
        self.chroma.unwrap_or(10.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChromaKey {
    #[serde(default = "default_true")]
    pub on: bool,
    #[serde(default)]
    pub blue: bool,
    #[serde(default = "default_chroma_threshold")]
    pub threshold: f64,
    #[serde(default = "default_chroma_feather")]
    pub feather: f64,
}

impl Default for ChromaKey {
    fn default() -> Self {
        Self {
            on: true,
            blue: false,
            threshold: 40.0,
            feather: 10.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Clip {
    #[serde(with = "upper_uuid")]
    pub id: Uuid,
    #[serde(rename = "trackID", with = "upper_uuid")]
    pub track_id: Uuid,
    pub kind: ClipKind,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "assetID", with = "opt_upper_uuid")]
    pub asset_id: Option<Uuid>,
    pub start: f64,
    pub duration: f64,
    #[serde(default)]
    pub source_start: f64,
    #[serde(default = "default_one")]
    pub speed: f64,
    #[serde(default)]
    pub fade_in: f64,
    #[serde(default)]
    pub fade_out: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_in_curve: Option<FadeCurve>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_out_curve: Option<FadeCurve>,
    #[serde(default, rename = "gainDB")]
    pub gain_db: f64,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "linkID", with = "opt_upper_uuid")]
    pub link_id: Option<Uuid>,
    #[serde(default = "default_clip_color")]
    pub color: Rgba,
    #[serde(default)]
    pub text: TextStyle,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<ColorGrade>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transform: Option<ClipTransform>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition_in: Option<Transition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freeze: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reversed_from: Option<ReverseSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reversed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ramp: Option<SpeedRamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captioned: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<ClipMask>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub green_screen: Option<ChromaKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop_shadow: Option<TextShadow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hue_saturation: Option<HueSaturation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub levels: Option<LevelsAdjust>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grain: Option<FilmGrain>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<ClipBlend>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_isolation: Option<VoiceIsolation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eq: Option<Equalizer>,
}

impl Clip {
    pub fn new(track_id: Uuid, kind: ClipKind, asset_id: Option<Uuid>, start: f64, duration: f64) -> Self {
        Self {
            id: Uuid::new_v4(),
            track_id,
            kind,
            asset_id,
            start,
            duration,
            source_start: 0.0,
            speed: 1.0,
            fade_in: 0.0,
            fade_out: 0.0,
            fade_in_curve: None,
            fade_out_curve: None,
            gain_db: 0.0,
            link_id: None,
            color: default_clip_color(),
            text: TextStyle::default(),
            grade: None,
            transform: None,
            transition_in: None,
            freeze: None,
            reversed_from: None,
            reversed: None,
            ramp: None,
            captioned: None,
            mask: None,
            green_screen: None,
            drop_shadow: None,
            hue_saturation: None,
            levels: None,
            grain: None,
            blend: None,
            voice_isolation: None,
            eq: None,
        }
    }

    pub fn is_freeze(&self) -> bool {
        self.freeze == Some(true)
    }

    pub fn plays_backwards(&self) -> bool {
        self.reversed == Some(true)
    }

    pub fn is_reversed(&self) -> bool {
        self.plays_backwards() || self.reversed_from.is_some()
    }

    pub fn plays_source(&self) -> bool {
        self.kind.uses_source() && !self.is_freeze()
    }

    pub fn is_transformable(&self) -> bool {
        matches!(self.kind, ClipKind::Video | ClipKind::Image | ClipKind::Solid)
    }

    pub fn end(&self) -> f64 {
        self.start + self.duration
    }

    pub fn in_curve(&self) -> FadeCurve {
        self.fade_in_curve.unwrap_or(FadeCurve::Linear)
    }

    pub fn out_curve(&self) -> FadeCurve {
        self.fade_out_curve.unwrap_or(FadeCurve::Linear)
    }

    pub fn fade_gain(&self, t: f64) -> f64 {
        let mut g = 1.0_f64;
        if self.fade_in > 0.0 {
            g = g.min(self.in_curve().apply((t - self.start) / self.fade_in));
        }
        if self.fade_out > 0.0 {
            g = g.min(self.out_curve().apply((self.end() - t) / self.fade_out));
        }
        g.clamp(0.0, 1.0)
    }

    pub fn clamp_fades(&mut self) {
        self.fade_in = self.fade_in.clamp(0.0, self.duration.max(0.0));
        self.fade_out = self.fade_out.clamp(0.0, (self.duration - self.fade_in).max(0.0));
    }

    pub fn is_ramped(&self) -> bool {
        self.ramp.is_some() && self.plays_source()
    }

    pub fn speed_at_source(&self, s: f64) -> f64 {
        match (self.ramp, self.plays_source()) {
            (Some(ramp), true) => ramp.speed(s, self.speed),
            _ => self.speed,
        }
    }

    pub fn source_time(&self, t: f64) -> f64 {
        match (self.ramp, self.plays_source()) {
            (Some(ramp), true) => ramp.source(self.source_start, t - self.start, self.speed),
            _ => self.source_start + (t - self.start) * self.speed,
        }
    }

    pub fn source_length(&self) -> f64 {
        if self.is_ramped() {
            self.source_time(self.end()) - self.source_start
        } else {
            self.duration * self.speed
        }
    }

    pub fn timeline_span(&self, s0: f64, s1: f64) -> f64 {
        match (self.ramp, self.plays_source()) {
            (Some(ramp), true) => ramp.span(s0, s1, self.speed),
            _ => (s1 - s0) / self.speed,
        }
    }

    pub fn speed_range(&self) -> (f64, f64) {
        match (self.ramp, self.plays_source()) {
            (Some(ramp), true) => ramp.extremes(self.speed),
            _ => (self.speed, self.speed),
        }
    }

    pub fn retime<F, S>(&mut self, snap: S, minimum: f64, change: F)
    where
        F: FnOnce(&mut Clip),
        S: Fn(f64) -> f64,
    {
        if !self.plays_source() {
            change(self);
            return;
        }
        let s0 = self.source_start;
        let len = self.source_length();
        change(self);
        self.duration = snap(self.timeline_span(s0, s0 + len)).max(minimum);
        self.clamp_fades();
    }

    pub fn trim_head(&mut self, t: f64) {
        let d = t - self.start;
        let new_source = self.source_time(t);
        self.start = t;
        self.duration -= d;
        if self.plays_source() {
            self.source_start = new_source.max(0.0);
        }
        self.clamp_fades();
        let len = self.duration;
        if let Some(tr) = &mut self.transform {
            if let Some(z) = &mut tr.zoom {
                z.shift(d, len);
            }
            if let Some(xm) = &mut tr.x_move {
                xm.shift(d, len);
            }
            if let Some(ym) = &mut tr.y_move {
                ym.shift(d, len);
            }
        }
    }

    pub fn trim_tail(&mut self, t: f64) {
        self.duration = t - self.start;
        self.clamp_fades();
        let len = self.duration;
        if let Some(tr) = &mut self.transform {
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MediaKind {
    Video,
    Audio,
    Image,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaAsset {
    #[serde(with = "upper_uuid")]
    pub id: Uuid,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playable_path: Option<String>,
    pub name: String,
    pub kind: MediaKind,
    pub duration: f64,
    pub width: i32,
    pub height: i32,
    pub fps: f64,
    pub has_audio: bool,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "opt_base64")]
    pub bookmark: Option<Vec<u8>>,
}

impl MediaAsset {
    pub fn effective_path(&self) -> &str {
        self.playable_path.as_deref().unwrap_or(&self.path)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaFolder {
    #[serde(with = "upper_uuid")]
    pub id: Uuid,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "opt_base64")]
    pub bookmark: Option<Vec<u8>>,
}

impl MediaFolder {
    pub fn new(path: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            path: path.into(),
            relative_path: None,
            bookmark: None,
        }
    }

    pub fn name(&self) -> String {
        Path::new(&self.path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    pub fn contains(folder: &str, file: &str) -> bool {
        let f = normalize_slash(folder);
        let p = normalize_slash(file);
        let f_trim = f.trim_end_matches('/');
        p == f_trim || p.starts_with(&format!("{f_trim}/"))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MagicHistoryEntry {
    pub text: String,
    pub tab: String,
    /// Apple Reference Date (`timeIntervalSinceReferenceDate`: seconds since 2001-01-01 UTC).
    pub date: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MarkerTint {
    White,
    #[default]
    Yellow,
    Green,
    Blue,
    Purple,
    Red,
}

impl MarkerTint {
    pub fn hex(self) -> u32 {
        match self {
            Self::White => 0xEDEDEA,
            Self::Yellow => 0xF2B33D,
            Self::Green => 0x6CC08B,
            Self::Blue => 0x5B9BF0,
            Self::Purple => 0xB07CF0,
            Self::Red => 0xF0503C,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Marker {
    #[serde(with = "upper_uuid")]
    pub id: Uuid,
    pub time: f64,
    pub name: String,
    #[serde(default)]
    pub tint: MarkerTint,
}

impl Marker {
    pub fn new(time: f64, name: impl Into<String>, tint: MarkerTint) -> Self {
        Self {
            id: Uuid::new_v4(),
            time,
            name: name.into(),
            tint,
        }
    }
}

pub struct TrackToken;

impl TrackToken {
    /// Placeholder track IDs used while a drag targets a track that doesn't exist yet.
    pub const NEW_VIDEO: Uuid = Uuid::from_u128(0x0000_0000_0000_0000_0000_0000_0000_00A1);
    pub const NEW_AUDIO: Uuid = Uuid::from_u128(0x0000_0000_0000_0000_0000_0000_0000_00A2);
}

// MARK: - Project & SavedDocument

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    #[serde(default = "default_width")]
    pub width: i32,
    #[serde(default = "default_height")]
    pub height: i32,
    #[serde(default = "default_fps")]
    pub fps: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hdr: Option<bool>,
    #[serde(default)]
    pub settings_locked: bool,
    /// Index 0 is the bottom-most video track (V1).
    #[serde(default)]
    pub video_tracks: Vec<Track>,
    /// Index 0 is the top-most audio track (A1).
    #[serde(default)]
    pub audio_tracks: Vec<Track>,
    #[serde(default)]
    pub clips: Vec<Clip>,
    #[serde(default)]
    pub assets: Vec<MediaAsset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markers: Option<Vec<Marker>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_point: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out_point: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub magic_history: Option<Vec<MagicHistoryEntry>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captions: Option<CaptionTrack>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "swift_uuid_map")]
    pub caption_fixes: Option<BTreeMap<Uuid, Vec<CaptionFix>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folders: Option<Vec<MediaFolder>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden_media: Option<Vec<String>>,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            fps: 30.0,
            hdr: None,
            settings_locked: false,
            video_tracks: vec![Track::new(TrackKind::Video), Track::new(TrackKind::Video)],
            audio_tracks: vec![Track::new(TrackKind::Audio), Track::new(TrackKind::Audio)],
            clips: Vec::new(),
            assets: Vec::new(),
            export_name: None,
            export_dir: None,
            markers: None,
            in_point: None,
            out_point: None,
            magic_history: None,
            captions: None,
            caption_fixes: None,
            folders: None,
            hidden_media: None,
        }
    }
}

impl Project {
    pub const MIN_CLIP: f64 = 1.0 / 60.0;

    pub fn is_hdr(&self) -> bool {
        self.hdr == Some(true)
    }

    /// Records where each media file and linked folder sits relative to `project_dir`, using `/`
    /// separators so Mac and Windows projects find moved media identically.
    pub fn stamp_relative_paths(&mut self, project_dir: &Path) {
        for asset in &mut self.assets {
            if let Some(rel) = relative_slash_path(project_dir, Path::new(&asset.path)) {
                asset.relative_path = Some(rel);
            }
        }
        if let Some(folders) = &mut self.folders {
            for folder in folders {
                if let Some(rel) = relative_slash_path(project_dir, Path::new(&folder.path)) {
                    folder.relative_path = Some(rel);
                }
            }
        }
    }

    /// Points assets whose saved absolute path does not exist (e.g. a `.room` project moved from
    /// macOS to Windows or copied to another folder) at the matching `relativePath` next to
    /// `project_dir`. Returns how many assets were relinked.
    pub fn resolve_moved_media(&mut self, project_dir: &Path) -> usize {
        let mut found = 0;

        if let Some(folders) = self.folders.clone() {
            for f in folders {
                if !Path::new(&f.path).is_dir() {
                    if let Some(rel) = &f.relative_path {
                        let candidate = join_relative_portable(project_dir, rel);
                        if candidate.is_dir() {
                            let cand_str = candidate.to_string_lossy().into_owned();
                            self.move_paths(&f.path, &cand_str);
                        }
                    }
                }
            }
        }

        for asset in &mut self.assets {
            if !Path::new(&asset.path).exists() {
                if let Some(rel) = &asset.relative_path {
                    let candidate = join_relative_portable(project_dir, rel);
                    if candidate.exists() {
                        asset.path = candidate.to_string_lossy().into_owned();
                        // Clear stale macOS `playablePath` if it doesn't exist here.
                        if let Some(pp) = &asset.playable_path {
                            if !Path::new(pp).exists() {
                                asset.playable_path = None;
                            }
                        }
                        found += 1;
                    }
                }
            }
        }

        found
    }

    /// Updates folder, asset, and hidden paths when a linked folder moves on disk.
    pub fn move_paths(&mut self, old: &str, new: &str) {
        let old_norm = normalize_slash(old);
        let old_trim = old_norm.trim_end_matches('/');
        let new_trim = new.trim_end_matches(['/', '\\']);

        let moved = |p: &str| -> Option<String> {
            let pn = normalize_slash(p);
            if pn == old_trim {
                return Some(new_trim.to_string());
            }
            let prefix = format!("{old_trim}/");
            if let Some(rest) = pn.strip_prefix(&prefix) {
                let joined = Path::new(new_trim).join(rest.replace('/', std::path::MAIN_SEPARATOR_STR));
                return Some(joined.to_string_lossy().into_owned());
            }
            None
        };

        if let Some(folders) = &mut self.folders {
            for f in folders {
                if let Some(m) = moved(&f.path) {
                    f.path = m;
                }
            }
        }
        for a in &mut self.assets {
            if let Some(m) = moved(&a.path) {
                a.path = m;
            }
        }
        if let Some(hidden) = &mut self.hidden_media {
            for h in hidden {
                if let Some(m) = moved(h) {
                    *h = m;
                }
            }
        }
    }
}

/// Top-level wrapper written to `.room` and `.cutplay` files (`EditorModel.swift` line 46).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedDocument {
    #[serde(default = "default_doc_version")]
    pub version: i32,
    pub project: Project,
}

impl SavedDocument {
    pub fn new(project: Project) -> Self {
        Self { version: 1, project }
    }

    pub fn to_json_pretty(&self) -> Result<String, serde_json::Error> {
        crate::serde_swift::to_sorted_pretty_json(self)
    }

    pub fn from_json_str(s: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(s)
    }
}

// MARK: - Path helpers

pub(crate) fn normalize_slash(p: &str) -> String {
    p.replace('\\', "/")
}

fn clean_components(path: &Path) -> Vec<Component<'_>> {
    let mut out = Vec::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.last(), Some(Component::Normal(_))) {
                    out.pop();
                } else {
                    out.push(c);
                }
            }
            other => out.push(other),
        }
    }
    out
}

fn components_equal(a: &Component<'_>, b: &Component<'_>) -> bool {
    #[cfg(windows)]
    {
        a.as_os_str().to_string_lossy().eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

/// Computes a `/` separated relative path from `base_dir` to `file_path`.
/// Returns `None` if the two paths are on different Windows drive letters / prefixes.
pub fn relative_slash_path(base_dir: &Path, file_path: &Path) -> Option<String> {
    let base = clean_components(base_dir);
    let file = clean_components(file_path);

    // On Windows, cannot construct a relative path across different drive letters (e.g. C: vs D:).
    match (base.first(), file.first()) {
        (Some(Component::Prefix(a)), Some(Component::Prefix(b))) => {
            if !components_equal(&Component::Prefix(*a), &Component::Prefix(*b)) {
                return None;
            }
        }
        (Some(Component::Prefix(_)), _) | (_, Some(Component::Prefix(_))) => return None,
        _ => {}
    }

    let mut shared = 0;
    while shared < base.len() && shared < file.len() && components_equal(&base[shared], &file[shared]) {
        shared += 1;
    }

    let mut parts: Vec<String> = vec!["..".to_string(); base.len() - shared];
    for c in &file[shared..] {
        if let Component::Normal(s) = c {
            parts.push(s.to_string_lossy().into_owned());
        }
    }
    Some(parts.join("/"))
}

fn join_relative_portable(base_dir: &Path, rel: &str) -> PathBuf {
    let mut out = base_dir.to_path_buf();
    for part in rel.replace('\\', "/").split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            out.pop();
        } else {
            out.push(part);
        }
    }
    out
}

// MARK: - Timecode & dB helpers

pub struct Timecode;

impl Timecode {
    pub fn full(t: f64, fps: f64) -> String {
        let f = fps.round().max(1.0) as i64;
        let total = (t.max(0.0) * fps).round() as i64;
        let frames = total % f;
        let secs = total / f;
        let s = secs % 60;
        let m = (secs / 60) % 60;
        let h = secs / 3600;
        format!("{h:02}:{m:02}:{s:02}:{frames:02}")
    }

    pub fn simple(t: f64) -> String {
        let cs = (t.max(0.0) * 100.0).round() as i64;
        let c = cs % 100;
        let secs = cs / 100;
        let s = secs % 60;
        let m = (secs / 60) % 60;
        let h = secs / 3600;
        if h > 0 {
            format!("{h}:{m:02}:{s:02}.{c:02}")
        } else {
            format!("{m}:{s:02}.{c:02}")
        }
    }

    pub fn short(t: f64) -> String {
        let secs = t.max(0.0).round() as i64;
        let s = secs % 60;
        let m = (secs / 60) % 60;
        let h = secs / 3600;
        if h > 0 {
            format!("{h}:{m:02}:{s:02}")
        } else {
            format!("{m}:{s:02}")
        }
    }

    pub fn parse(s: &str, fps: f64, simple_mode: bool) -> Option<f64> {
        let f = fps.round().max(1.0) as i64;
        let text = s.trim();
        if text.is_empty() {
            return None;
        }
        if simple_mode && is_simple_time(text) {
            let total = text
                .split(':')
                .try_fold(0.0_f64, |acc, part| part.parse::<f64>().ok().map(|v| acc * 60.0 + v))?;
            return Some(total);
        }

        let mut parts: Vec<i64> = Vec::new();
        if text.contains([':', ';', '.']) {
            let comps: Vec<&str> = text.split([':', ';', '.']).collect();
            if comps.is_empty() || comps.len() > 4 {
                return None;
            }
            for c in comps {
                let v = c.parse::<i64>().ok()?;
                if v < 0 {
                    return None;
                }
                parts.push(v);
            }
        } else {
            if !text.chars().all(|c| c.is_ascii_digit()) || text.len() > 8 {
                return None;
            }
            let bytes = text.as_bytes();
            let mut end = bytes.len();
            while end > 0 {
                let start = end.saturating_sub(2);
                let chunk = std::str::from_utf8(&bytes[start..end]).ok()?;
                parts.insert(0, chunk.parse::<i64>().ok()?);
                end = start;
            }
        }
        parts.reverse();
        while parts.len() < 4 {
            parts.push(0);
        }
        let frames = ((parts[3] * 60 + parts[2]) * 60 + parts[1]) * f + parts[0];
        Some(frames as f64 / fps)
    }
}

fn is_simple_time(text: &str) -> bool {
    let parts: Vec<&str> = text.split(':').collect();
    if parts.is_empty() || parts.len() > 3 {
        return false;
    }
    for (i, part) in parts.iter().enumerate() {
        let is_last = i + 1 == parts.len();
        if is_last {
            let mut dot = part.split('.');
            let whole = dot.next().unwrap_or("");
            let frac = dot.next();
            if dot.next().is_some() || whole.is_empty() || !whole.chars().all(|c| c.is_ascii_digit()) {
                return false;
            }
            if i > 0 && whole.len() > 2 {
                return false;
            }
            if let Some(fr) = frac {
                if fr.is_empty() || !fr.chars().all(|c| c.is_ascii_digit()) {
                    return false;
                }
            }
        } else {
            if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()) || (i > 0 && part.len() > 2) {
                return false;
            }
        }
    }
    true
}

pub fn db_to_linear(db: f64) -> f64 {
    if db <= -59.5 {
        0.0
    } else {
        10.0_f64.powf(db / 20.0)
    }
}

pub fn format_db(db: f64) -> String {
    if db <= -59.5 {
        return "−∞ dB".to_string();
    }
    let v = (db * 10.0).round() / 10.0;
    let sign = if v > 0.0 {
        "+"
    } else if v < 0.0 {
        "−"
    } else {
        ""
    };
    format!("{sign}{:.1} dB", v.abs())
}
