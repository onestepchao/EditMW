//! Port of `Model/ZoomMove.swift`: animated scale zoom and X/Y axis moves on a clip.

use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}

fn default_one() -> f64 {
    1.0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ZoomMode {
    #[serde(rename = "in")]
    ZoomIn,
    #[serde(rename = "inOut")]
    InOut,
    #[serde(rename = "out")]
    ZoomOut,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoomMove {
    pub mode: ZoomMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<f64>,
    pub p1: f64,
    pub p2: f64,
    pub p3: f64,
    pub p4: f64,
    #[serde(default = "default_true")]
    pub smooth: bool,
}

impl ZoomMove {
    pub const NEW_MODE: ZoomMode = ZoomMode::ZoomIn;

    pub fn start_scale(&self) -> f64 {
        self.from.unwrap_or(1.0)
    }

    pub fn starter(mode: ZoomMode, length: f64) -> Self {
        let m = (length * 0.25).max(0.5).min(2.0).min(length / 2.0);
        match mode {
            ZoomMode::ZoomIn => Self {
                mode,
                from: None,
                p1: 0.0,
                p2: m,
                p3: length,
                p4: length,
                smooth: true,
            },
            ZoomMode::ZoomOut => Self {
                mode,
                from: None,
                p1: 0.0,
                p2: 0.0,
                p3: length - m,
                p4: length,
                smooth: true,
            },
            ZoomMode::InOut => Self {
                mode,
                from: None,
                p1: 0.0,
                p2: m,
                p3: length - m,
                p4: length,
                smooth: true,
            },
        }
    }

    pub fn amount(&self, u: f64) -> f64 {
        match self.mode {
            ZoomMode::ZoomIn => self.ramp(u, self.p1, self.p2),
            ZoomMode::ZoomOut => 1.0 - self.ramp(u, self.p3, self.p4),
            ZoomMode::InOut => {
                if u < self.p3 {
                    self.ramp(u, self.p1, self.p2)
                } else {
                    1.0 - self.ramp(u, self.p3, self.p4)
                }
            }
        }
    }

    fn ramp(&self, u: f64, a: f64, b: f64) -> f64 {
        if b - a <= 1e-6 {
            return if u >= a { 1.0 } else { 0.0 };
        }
        let k = ((u - a) / (b - a)).clamp(0.0, 1.0);
        if self.smooth {
            k * k * (3.0 - 2.0 * k)
        } else {
            k
        }
    }

    pub fn zoomed_time(&self, length: f64) -> f64 {
        let lim = (length - 1e-3).max(0.0);
        match self.mode {
            ZoomMode::ZoomIn | ZoomMode::InOut => self.p2.clamp(0.0, lim),
            ZoomMode::ZoomOut => (self.p3 - 1e-3).clamp(0.0, lim),
        }
    }

    pub fn fit(&mut self, length: f64) {
        let c = |v: f64| v.clamp(0.0, length.max(0.0));
        self.p1 = c(self.p1);
        self.p2 = self.p1.max(c(self.p2));
        self.p3 = self.p2.max(c(self.p3));
        self.p4 = self.p3.max(c(self.p4));
    }

    pub fn shift(&mut self, d: f64, length: f64) {
        self.p1 -= d;
        self.p2 -= d;
        self.p3 -= d;
        self.p4 -= d;
        self.fit(length);
    }

    pub fn scaled(&self, from_len: f64, to_len: f64) -> Self {
        if from_len <= 0.0 || (from_len - to_len).abs() <= 1e-9 {
            return *self;
        }
        let k = to_len / from_len;
        let mut m = *self;
        m.p1 *= k;
        m.p2 *= k;
        m.p3 *= k;
        m.p4 *= k;
        m.fit(to_len);
        m
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxisMove {
    pub mode: ZoomMode,
    pub from: f64,
    pub p1: f64,
    pub p2: f64,
    pub p3: f64,
    pub p4: f64,
    #[serde(default = "default_true")]
    pub smooth: bool,
}

impl AxisMove {
    pub fn starter(mode: ZoomMode, from: f64, length: f64) -> Self {
        let z = ZoomMove::starter(mode, length);
        Self {
            mode,
            from,
            p1: z.p1,
            p2: z.p2,
            p3: z.p3,
            p4: z.p4,
            smooth: z.smooth,
        }
    }

    fn as_zoom(&self) -> ZoomMove {
        ZoomMove {
            mode: self.mode,
            from: None,
            p1: self.p1,
            p2: self.p2,
            p3: self.p3,
            p4: self.p4,
            smooth: self.smooth,
        }
    }

    pub fn amount(&self, u: f64) -> f64 {
        self.as_zoom().amount(u)
    }

    pub fn target_time(&self, length: f64) -> f64 {
        self.as_zoom().zoomed_time(length)
    }

    pub fn start_time(&self, length: f64) -> f64 {
        let lim = (length - 1e-3).max(0.0);
        match self.mode {
            ZoomMode::ZoomIn | ZoomMode::InOut => self.p1.clamp(0.0, lim),
            ZoomMode::ZoomOut => self.p4.clamp(0.0, lim),
        }
    }

    pub fn fit(&mut self, length: f64) {
        let c = |v: f64| v.clamp(0.0, length.max(0.0));
        self.p1 = c(self.p1);
        self.p2 = self.p1.max(c(self.p2));
        self.p3 = self.p2.max(c(self.p3));
        self.p4 = self.p3.max(c(self.p4));
    }

    pub fn shift(&mut self, d: f64, length: f64) {
        self.p1 -= d;
        self.p2 -= d;
        self.p3 -= d;
        self.p4 -= d;
        self.fit(length);
    }

    pub fn scaled(&self, from_len: f64, to_len: f64) -> Self {
        if from_len <= 0.0 || (from_len - to_len).abs() <= 1e-9 {
            return *self;
        }
        let k = to_len / from_len;
        let mut m = *self;
        m.p1 *= k;
        m.p2 *= k;
        m.p3 *= k;
        m.p4 *= k;
        m.fit(to_len);
        m
    }
}

/// Scale and position of a clip within the frame.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipTransform {
    #[serde(default = "default_one")]
    pub scale: f64,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<ZoomMove>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_move: Option<AxisMove>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_move: Option<AxisMove>,
}

impl Default for ClipTransform {
    fn default() -> Self {
        Self {
            scale: 1.0,
            x: 0.0,
            y: 0.0,
            zoom: None,
            x_move: None,
            y_move: None,
        }
    }
}

impl ClipTransform {
    pub const SCALE_MIN: f64 = 0.05;
    pub const SCALE_MAX: f64 = 10.0;

    pub fn is_identity(&self) -> bool {
        *self == Self::default()
    }

    pub fn fills(&self) -> bool {
        self.scale > 1.001
    }

    pub fn axis_reach(&self) -> f64 {
        if self.fills() {
            ((self.scale - 1.0) * 0.5).max(0.0)
        } else {
            (1.0 + self.scale) * 0.5
        }
    }

    pub fn clamped_axis(&self, v: f64) -> f64 {
        if !self.fills() {
            return v;
        }
        let m = (self.scale - 1.0) * 0.5;
        v.clamp(-m, m)
    }

    pub fn zoomed_offset(&self) -> (f64, f64) {
        if !self.fills() {
            return (self.x, self.y);
        }
        let m = (self.scale - 1.0) * 0.5;
        (self.x.clamp(-m, m), self.y.clamp(-m, m))
    }

    pub fn clamp_offsets(&mut self) {
        if !self.fills() {
            return;
        }
        let (cx, cy) = self.zoomed_offset();
        self.x = cx;
        self.y = cy;
        if let Some(mut xm) = self.x_move {
            xm.from = self.clamped_axis(xm.from);
            self.x_move = Some(xm);
        }
        if let Some(mut ym) = self.y_move {
            ym.from = self.clamped_axis(ym.from);
            self.y_move = Some(ym);
        }
    }

    /// The framing at `u` seconds into the clip, with any zoom or X/Y move applied.
    pub fn at(&self, u: f64) -> Option<Self> {
        if self.zoom.is_none() && self.x_move.is_none() && self.y_move.is_none() {
            let mut t = *self;
            let (ox, oy) = self.zoomed_offset();
            t.x = ox;
            t.y = oy;
            return if t.is_identity() { None } else { Some(t) };
        }
        let mut t = Self::default();
        let kz = self.zoom.map(|z| z.amount(u)).unwrap_or(1.0);
        let start_scale = self.zoom.map(|z| z.start_scale()).unwrap_or(1.0);
        t.scale = if self.zoom.is_some() {
            start_scale + (self.scale - start_scale) * kz
        } else {
            self.scale
        };
        let (ox, oy) = self.zoomed_offset();
        let offset_factor = if self.zoom.is_none() {
            1.0
        } else if start_scale > 1.001 && self.scale > 1.001 {
            (t.scale - 1.0) / (self.scale - 1.0)
        } else {
            kz
        };
        t.x = if let Some(xm) = self.x_move {
            xm.from + (ox - xm.from) * xm.amount(u)
        } else {
            ox * offset_factor
        };
        t.y = if let Some(ym) = self.y_move {
            ym.from + (oy - ym.from) * ym.amount(u)
        } else {
            oy * offset_factor
        };
        if t.fills() {
            let m = (t.scale - 1.0) * 0.5;
            t.x = t.x.clamp(-m, m);
            t.y = t.y.clamp(-m, m);
        }
        if t.is_identity() { None } else { Some(t) }
    }
}
