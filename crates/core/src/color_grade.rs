//! Port of `Model/ColorGrade.swift`: per-clip colour correction data types and math.

use serde::{Deserialize, Serialize};

fn default_one() -> f64 {
    1.0
}

/// Wheel position inside the unit circle: x right, y down.
/// Red sits at 0°, green at 120°, blue at 240°.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WheelPoint {
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
}

impl WheelPoint {
    pub fn offset(&self) -> (f64, f64, f64) {
        let m = (self.x * self.x + self.y * self.y).sqrt().min(1.0) * 0.22;
        if m == 0.0 {
            return (0.0, 0.0, 0.0);
        }
        let a = self.y.atan2(self.x);
        let third = 2.0 * std::f64::consts::PI / 3.0;
        (m * a.cos(), m * (a - third).cos(), m * (a - 2.0 * third).cos())
    }
}

/// Per-clip colour correction: an optional look, five basic adjustments, and three tint wheels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColorGrade {
    /// A built-in look's name, or the path of a `.cube` file. `None` for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<String>,
    #[serde(default = "default_one")]
    pub look_intensity: f64,
    /// Stops, -2...2.
    #[serde(default)]
    pub exposure: f64,
    /// -50...50.
    #[serde(default)]
    pub contrast: f64,
    /// -100...100.
    #[serde(default)]
    pub saturation: f64,
    /// -50...50, negative is cooler.
    #[serde(default)]
    pub temperature: f64,
    /// -50...50, positive is toward magenta.
    #[serde(default)]
    pub tint: f64,
    #[serde(default)]
    pub shadows: WheelPoint,
    #[serde(default)]
    pub midtones: WheelPoint,
    #[serde(default)]
    pub highlights: WheelPoint,
    /// Brightness of each range, -100...100.
    #[serde(default)]
    pub shadows_level: f64,
    #[serde(default)]
    pub midtones_level: f64,
    #[serde(default)]
    pub highlights_level: f64,
    /// Switched off (Grade's eye): kept, but the clip is shown and exported without it.
    #[serde(default)]
    pub off: bool,
    /// A `.cube` look made for Log footage: an Apple Log clip's original image goes straight to it,
    /// skipping the Rec.709 pre-conversion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look_is_log: Option<bool>,
}

pub const BUILT_IN_LOOK_NAMES: &[&str] = &[
    "Warm film",
    "Golden hour",
    "Film print",
    "Teal and orange",
    "Pastel",
    "Bleach bypass",
    "Mono",
    "Cool night",
];

impl Default for ColorGrade {
    fn default() -> Self {
        Self {
            look: None,
            look_intensity: 1.0,
            exposure: 0.0,
            contrast: 0.0,
            saturation: 0.0,
            temperature: 0.0,
            tint: 0.0,
            shadows: WheelPoint::default(),
            midtones: WheelPoint::default(),
            highlights: WheelPoint::default(),
            shadows_level: 0.0,
            midtones_level: 0.0,
            highlights_level: 0.0,
            off: false,
            look_is_log: None,
        }
    }
}

impl ColorGrade {
    /// True when `look` is set and is an external `.cube` file rather than a built-in look.
    pub fn has_cube_look(&self) -> bool {
        self.look
            .as_deref()
            .is_some_and(|name| !BUILT_IN_LOOK_NAMES.contains(&name))
    }

    /// An Apple Log clip with this grade keeps its Log image for the `.cube` look.
    pub fn keeps_log(&self) -> bool {
        !self.off && self.has_cube_look() && self.look_is_log == Some(true)
    }

    /// No look and every adjustment at zero.
    pub fn is_neutral(&self) -> bool {
        let mut g = self.clone();
        if g.look.is_none() {
            g.look_intensity = 1.0;
        }
        g.off = false;
        g.look_is_log = None;
        g == Self::default()
    }

    /// A level as the even (grey) offset it adds across its range: ±100 is ±0.2.
    pub fn level_offset(level: f64) -> f64 {
        level.clamp(-100.0, 100.0) / 100.0 * 0.2
    }
}
