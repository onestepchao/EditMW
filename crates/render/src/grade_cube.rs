//! Exact Rust port of `Model/ColorGrade.swift` (`GradeRecipe`, `BuiltInLook`, `LookMath`,
//! `CubeLUT`, `GradeCube`) and `Engine/ClipEffects.swift` (`HueSaturation` + `LevelsAdjust`).
//!
//! Bakes an entire clip's color pipeline (Look / `.cube` LUT + basic adjustments + 3 color wheels
//! + Hue/Saturation + Levels) into a single cached 32×32×32 RGBA8 3D LUT texture for single-tap
//! hardware trilinear sampling in `wgpu`.

use std::collections::HashMap;
use std::f64::consts::PI;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use editroom_core::{ColorGrade, HueRange, HueSaturation, LevelsAdjust};
use parking_lot::Mutex;

pub const LUT_DIM: u32 = 32;

type Rgb = (f64, f64, f64);

fn clamp01(x: f64) -> f64 {
    x.clamp(0.0, 1.0)
}

fn luma(c: Rgb) -> f64 {
    0.2126 * c.0 + 0.7152 * c.1 + 0.0722 * c.2
}

fn each(c: Rgb, f: impl Fn(f64) -> f64) -> Rgb {
    (f(c.0), f(c.1), f(c.2))
}

/// Exact port of `GradeRecipe` from `ColorGrade.swift`.
#[derive(Clone, Copy)]
struct GradeRecipe {
    exposure: f64,
    contrast: f64,
    saturation: f64,
    temperature: f64,
    tint: f64,
    shadows: Rgb,
    midtones: Rgb,
    highlights: Rgb,
    lift: Rgb,
    fade: f64,
    custom: Option<fn(Rgb) -> Rgb>,
}

impl Default for GradeRecipe {
    fn default() -> Self {
        Self {
            exposure: 0.0,
            contrast: 0.0,
            saturation: 0.0,
            temperature: 0.0,
            tint: 0.0,
            shadows: (0.0, 0.0, 0.0),
            midtones: (0.0, 0.0, 0.0),
            highlights: (0.0, 0.0, 0.0),
            lift: (0.0, 0.0, 0.0),
            fade: 0.0,
            custom: None,
        }
    }
}

impl GradeRecipe {
    fn apply(&self, rgb: Rgb) -> Rgb {
        if let Some(f) = self.custom {
            return f(rgb);
        }
        let (mut r, mut g, mut b) = rgb;
        let gain = 2.0_f64.powf(self.exposure);
        r *= gain;
        g *= gain;
        b *= gain;
        let t = self.temperature / 50.0 * 0.12;
        let ti = self.tint / 50.0 * 0.10;
        r += t;
        b -= t;
        g -= ti;
        let l = (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 1.0);
        let sh = 1.0 - l;
        let mid = 4.0 * l * (1.0 - l);
        r += self.shadows.0 * sh + self.midtones.0 * mid + self.highlights.0 * l + self.lift.0;
        g += self.shadows.1 * sh + self.midtones.1 * mid + self.highlights.1 * l + self.lift.1;
        b += self.shadows.2 * sh + self.midtones.2 * mid + self.highlights.2 * l + self.lift.2;
        let k = 1.0 + self.contrast / 50.0 * 0.6;
        r = (r - 0.5) * k + 0.5;
        g = (g - 0.5) * k + 0.5;
        b = (b - 0.5) * k + 0.5;
        if self.fade != 0.0 {
            r = r * (1.0 - self.fade) + self.fade;
            g = g * (1.0 - self.fade) + self.fade;
            b = b * (1.0 - self.fade) + self.fade;
        }
        let l2 = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let s = 1.0 + self.saturation / 100.0;
        (l2 + (r - l2) * s, l2 + (g - l2) * s, l2 + (b - l2) * s)
    }
}

// MARK: - LookMath (exact port of ColorGrade.swift)

fn look_contrast(c: Rgb, k: f64) -> Rgb {
    each(c, |x| {
        let x = clamp01(x);
        let s = x * x * (3.0 - 2.0 * x);
        clamp01(x + k * (s - x) * 2.0)
    })
}

fn look_fade(c: Rgb, f: f64) -> Rgb {
    each(c, |x| f + (1.0 - f) * x)
}

fn look_saturate(c: Rgb, s: f64) -> Rgb {
    let l = luma(c);
    each(c, |x| clamp01(l + s * (x - l)))
}

fn look_add(c: Rgb, t: Rgb, w: f64) -> Rgb {
    (
        clamp01(c.0 + t.0 * w),
        clamp01(c.1 + t.1 * w),
        clamp01(c.2 + t.2 * w),
    )
}

fn look_split(c: Rgb, shadows: Rgb, highlights: Rgb) -> Rgb {
    let l = clamp01(luma(c));
    look_add(look_add(c, shadows, (1.0 - l) * (1.0 - l)), highlights, l * l)
}

fn to_hsv(c: Rgb) -> (f64, f64, f64) {
    let mx = c.0.max(c.1).max(c.2);
    let mn = c.0.min(c.1).min(c.2);
    let d = mx - mn;
    let mut h = 0.0;
    if d > 1e-6 {
        if (mx - c.0).abs() < 1e-12 {
            h = 60.0 * (((c.1 - c.2) / d) % 6.0);
        } else if (mx - c.1).abs() < 1e-12 {
            h = 60.0 * ((c.2 - c.0) / d + 2.0);
        } else {
            h = 60.0 * ((c.0 - c.1) / d + 4.0);
        }
    }
    if h < 0.0 {
        h += 360.0;
    }
    (h, if mx > 0.0 { d / mx } else { 0.0 }, mx)
}

fn from_hsv(h: f64, s: f64, v: f64) -> Rgb {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    if h < 60.0 {
        (c + m, x + m, m)
    } else if h < 120.0 {
        (x + m, c + m, m)
    } else if h < 180.0 {
        (m, c + m, x + m)
    } else if h < 240.0 {
        (m, x + m, c + m)
    } else if h < 300.0 {
        (x + m, m, c + m)
    } else {
        (c + m, m, x + m)
    }
}

fn hue_band(c: Rgb, center: f64, width: f64, shift: f64, sat: f64, value: f64) -> Rgb {
    let (mut h, mut s, mut v) = to_hsv(c);
    let mut d = (h - center).abs();
    if d > 180.0 {
        d = 360.0 - d;
    }
    if d >= width {
        return c;
    }
    let w = (0.5 + 0.5 * (d / width * PI).cos()) * (s * 2.5).min(1.0);
    h = (h + shift * w + 360.0) % 360.0;
    s = clamp01(s * (1.0 + (sat - 1.0) * w));
    v = clamp01(v * (1.0 + (value - 1.0) * w));
    from_hsv(h, s, v)
}

fn look_film_print(c: Rgb) -> Rgb {
    const P: [f64; 20] = [
        0.1260, 0.0872, 0.1130, 0.9273, 4.3723, 1.1754, -6.7912, 0.8993, -3.0058, 1.0943, -0.2338,
        -0.1982, -0.2908, -0.1016, -0.0275, -0.0710, 0.1846, 0.8248, 1.0324, 1.0304,
    ];
    let mut c = look_add(each(c, clamp01), (P[0], P[1], P[2]), 1.0);
    c = each(c, |x| clamp01(x).powf(P[3]));
    c = hue_band(c, 28.0, 22.0, P[4], P[5], 1.0);
    c = hue_band(c, 110.0, 60.0, P[6], P[7], 1.0);
    c = hue_band(c, 210.0, 45.0, P[8], P[9], 1.0);
    c = look_split(c, (P[10], P[11], P[12]), (P[13], P[14], P[15]));
    c = look_contrast(c, P[16]);
    c = look_saturate(c, P[17]);
    c = hue_band(c, 356.0, 20.0, 0.0, P[18], P[19]);
    look_fade(c, 0.035)
}

fn look_golden_hour(c: Rgb) -> Rgb {
    let c = look_split(c, (-0.012, 0.0, 0.03), (0.085, 0.04, -0.06));
    let c = look_contrast(c, 0.08);
    look_saturate(c, 1.08)
}

fn look_bleach_bypass(c: Rgb) -> Rgb {
    let c = look_saturate(each(c, clamp01), 0.42);
    let c = look_contrast(c, 0.42);
    look_add(c, (-0.01, 0.0, 0.008), 1.0)
}

fn look_pastel(c: Rgb) -> Rgb {
    let c = each(c, |x| clamp01(x).powf(0.8));
    let c = look_contrast(c, -0.36);
    let c = look_fade(c, 0.14);
    let c = look_split(c, (0.03, 0.0, 0.05), (0.01, 0.0, 0.012));
    look_saturate(c, 0.8)
}

pub fn built_in_look_names() -> &'static [&'static str] {
    &[
        "Warm film",
        "Golden hour",
        "Film print",
        "Teal and orange",
        "Pastel",
        "Bleach bypass",
        "Mono",
        "Cool night",
    ]
}

fn built_in_look(name: &str) -> Option<GradeRecipe> {
    match name {
        "Warm film" => Some(GradeRecipe {
            contrast: 8.0,
            saturation: -8.0,
            temperature: 18.0,
            lift: (0.02, 0.0, -0.02),
            fade: 0.03,
            ..Default::default()
        }),
        "Golden hour" => Some(GradeRecipe {
            custom: Some(look_golden_hour),
            ..Default::default()
        }),
        "Film print" => Some(GradeRecipe {
            custom: Some(look_film_print),
            ..Default::default()
        }),
        "Teal and orange" => Some(GradeRecipe {
            contrast: 12.0,
            saturation: 10.0,
            shadows: (-0.05, 0.01, 0.05),
            highlights: (0.06, 0.01, -0.05),
            ..Default::default()
        }),
        "Pastel" => Some(GradeRecipe {
            custom: Some(look_pastel),
            ..Default::default()
        }),
        "Bleach bypass" => Some(GradeRecipe {
            custom: Some(look_bleach_bypass),
            ..Default::default()
        }),
        "Mono" => Some(GradeRecipe {
            contrast: 14.0,
            saturation: -100.0,
            ..Default::default()
        }),
        "Cool night" => Some(GradeRecipe {
            exposure: -0.25,
            contrast: 6.0,
            saturation: -15.0,
            temperature: -22.0,
            ..Default::default()
        }),
        "Faded" => Some(GradeRecipe {
            contrast: -18.0,
            saturation: -20.0,
            fade: 0.07,
            ..Default::default()
        }),
        _ => None,
    }
}

/// 3D lookup table parsed from a `.cube` file (Resolve / Adobe standard).
#[derive(Clone)]
pub struct CubeLut {
    pub size: usize,
    values: Vec<f32>,
}

impl CubeLut {
    pub fn from_file(path: impl AsRef<Path>) -> Option<Self> {
        let bytes = std::fs::read(path).ok()?;
        let text = match std::str::from_utf8(&bytes) {
            Ok(s) => s.to_string(),
            Err(_) => bytes.iter().map(|&b| b as char).collect(),
        };
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Option<Self> {
        let mut size = 0usize;
        let mut values: Vec<f32> = Vec::new();
        for raw in text.lines() {
            let line = raw.split('#').next().unwrap_or("");
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.is_empty() {
                continue;
            }
            if parts[0] == "LUT_3D_SIZE" && parts.len() > 1 {
                size = parts[1].parse::<usize>().unwrap_or(0);
                values.reserve(size * size * size * 3);
            } else if parts.len() == 3 {
                if let (Ok(r), Ok(g), Ok(b)) = (
                    parts[0].parse::<f32>(),
                    parts[1].parse::<f32>(),
                    parts[2].parse::<f32>(),
                ) {
                    values.push(r);
                    values.push(g);
                    values.push(b);
                }
            }
        }
        if size < 2 || size > 256 || values.len() != size * size * size * 3 {
            return None;
        }
        Some(Self { size, values })
    }

    pub fn sample(&self, rgb: Rgb) -> Rgb {
        let n = (self.size - 1) as f64;
        let split = |v: f64| -> (usize, usize, f64) {
            let p = v.clamp(0.0, 1.0) * n;
            let i = (p as usize).min(self.size - 2);
            (i, i + 1, p - i as f64)
        };
        let (r0, r1, fr) = split(rgb.0);
        let (g0, g1, fg) = split(rgb.1);
        let (b0, b1, fb) = split(rgb.2);
        let at = |r: usize, g: usize, b: usize, c: usize| -> f64 {
            self.values[((b * self.size + g) * self.size + r) * 3 + c] as f64
        };
        let mut out = [0.0; 3];
        for c in 0..3 {
            let c00 = at(r0, g0, b0, c) * (1.0 - fr) + at(r1, g0, b0, c) * fr;
            let c10 = at(r0, g1, b0, c) * (1.0 - fr) + at(r1, g1, b0, c) * fr;
            let c01 = at(r0, g0, b1, c) * (1.0 - fr) + at(r1, g0, b1, c) * fr;
            let c11 = at(r0, g1, b1, c) * (1.0 - fr) + at(r1, g1, b1, c) * fr;
            out[c] = (c00 * (1.0 - fg) + c10 * fg) * (1.0 - fb)
                + (c01 * (1.0 - fg) + c11 * fg) * fb;
        }
        (out[0], out[1], out[2])
    }
}

// MARK: - Hue/Saturation + Levels (exact port of ClipEffects.swift)

fn rgb_to_hsl(c: Rgb) -> (f64, f64, f64) {
    let mx = c.0.max(c.1).max(c.2);
    let mn = c.0.min(c.1).min(c.2);
    let l = (mx + mn) * 0.5;
    if mx - mn <= 1e-9 {
        return (0.0, 0.0, l);
    }
    let d = mx - mn;
    let s = if l > 0.5 {
        d / (2.0 - mx - mn)
    } else {
        d / (mx + mn)
    };
    let mut h = if (mx - c.0).abs() < 1e-12 {
        (c.1 - c.2) / d + if c.1 < c.2 { 6.0 } else { 0.0 }
    } else if (mx - c.1).abs() < 1e-12 {
        (c.2 - c.0) / d + 2.0
    } else {
        (c.0 - c.1) / d + 4.0
    };
    h *= 60.0;
    (h, s, l)
}

fn hsl_to_rgb(h: f64, s: f64, l: f64) -> Rgb {
    if s <= 1e-9 {
        return (l, l, l);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let f = |mut t: f64| -> f64 {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    let hh = h / 360.0;
    (f(hh + 1.0 / 3.0), f(hh), f(hh - 1.0 / 3.0))
}

fn apply_hue_saturation(c: Rgb, hs: &HueSaturation) -> Rgb {
    let (mut h, mut s, mut l) = rgb_to_hsl(c);
    let (mut dh, mut ds, mut dl) = (0.0, 0.0, 0.0);
    const ALL_RANGES: [HueRange; 7] = [
        HueRange::Master,
        HueRange::Reds,
        HueRange::Yellows,
        HueRange::Greens,
        HueRange::Cyans,
        HueRange::Blues,
        HueRange::Magentas,
    ];
    for range in ALL_RANGES {
        let shift = hs.shift(range);
        if shift.is_zero() {
            continue;
        }
        let mut w = 1.0;
        if let Some(centre) = range.hue() {
            let d = (((h - centre + 540.0).rem_euclid(360.0)) - 180.0).abs();
            w = if d <= 15.0 {
                1.0
            } else if d >= 45.0 {
                0.0
            } else {
                1.0 - (d - 15.0) / 30.0
            };
            if w <= 0.0 {
                continue;
            }
        }
        dh += shift.hue * w;
        ds += shift.saturation / 100.0 * w;
        dl += shift.lightness / 100.0 * w;
    }
    ds = ds.clamp(-1.0, 1.0);
    dl = dl.clamp(-1.0, 1.0);
    h = (h + dh).rem_euclid(360.0);
    s = if ds < 0.0 {
        s * (1.0 + ds)
    } else {
        s + (1.0 - s) * ds
    };
    l = if dl < 0.0 {
        l * (1.0 + dl)
    } else {
        l + (1.0 - l) * dl
    };
    hsl_to_rgb(h, clamp01(s), clamp01(l))
}

fn apply_levels(c: Rgb, lv: &LevelsAdjust) -> Rgb {
    let lo = lv.black / 255.0;
    let hi = (lv.white / 255.0).max(lo + 1.0 / 255.0);
    let power = 1.0 / lv.gamma();
    let map = |v: f64| ((v - lo) / (hi - lo)).clamp(0.0, 1.0).powf(power);
    (map(c.0), map(c.1), map(c.2))
}

fn apply_grade_pixel(mut c: Rgb, g: &ColorGrade, file_lut: Option<&CubeLut>, skip_log_camera: bool) -> Rgb {
    if let Some(look_name) = g.look.as_deref() {
        let strength = g.look_intensity.clamp(0.0, 1.0);
        if strength > 0.0 {
            let looked = if let Some(recipe) = built_in_look(look_name) {
                Some(recipe.apply(c))
            } else {
                file_lut.map(|lut| lut.sample(c))
            };
            if let Some(out) = looked {
                c = (
                    c.0 + (out.0 - c.0) * strength,
                    c.1 + (out.1 - c.1) * strength,
                    c.2 + (out.2 - c.2) * strength,
                );
            }
        }
    }

    let sh_w = g.shadows.offset();
    let mid_w = g.midtones.offset();
    let hi_w = g.highlights.offset();
    let sh_l = ColorGrade::level_offset(g.shadows_level);
    let mid_l = ColorGrade::level_offset(g.midtones_level);
    let hi_l = if skip_log_camera {
        0.0
    } else {
        ColorGrade::level_offset(g.highlights_level)
    };

    let recipe = GradeRecipe {
        exposure: if skip_log_camera { 0.0 } else { g.exposure },
        contrast: g.contrast,
        saturation: g.saturation,
        temperature: if skip_log_camera { 0.0 } else { g.temperature },
        tint: g.tint,
        shadows: (sh_w.0 + sh_l, sh_w.1 + sh_l, sh_w.2 + sh_l),
        midtones: (mid_w.0 + mid_l, mid_w.1 + mid_l, mid_w.2 + mid_l),
        highlights: (hi_w.0 + hi_l, hi_w.1 + hi_l, hi_w.2 + hi_l),
        lift: (0.0, 0.0, 0.0),
        fade: 0.0,
        custom: None,
    };
    recipe.apply(c)
}

fn cube_cache() -> &'static Mutex<HashMap<String, Arc<Vec<u8>>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<Vec<u8>>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn file_lut_cache() -> &'static Mutex<HashMap<String, Option<Arc<CubeLut>>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<Arc<CubeLut>>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn load_file_lut(path: &str) -> Option<Arc<CubeLut>> {
    let mut cache = file_lut_cache().lock();
    if let Some(hit) = cache.get(path) {
        return hit.clone();
    }
    let loaded = CubeLut::from_file(path).map(Arc::new);
    if cache.len() > 24 {
        cache.clear();
    }
    cache.insert(path.to_string(), loaded.clone());
    loaded
}

/// Evaluates `grade` + `hue_saturation` + `levels` into a cached 32×32×32 RGBA8 3D LUT.
/// Returns `None` if all three are absent / disabled / neutral (so the GPU skips LUT lookup).
pub fn bake_combined_lut(
    grade: Option<&ColorGrade>,
    hue_sat: Option<&HueSaturation>,
    levels: Option<&LevelsAdjust>,
    skip_log_camera: bool,
) -> Option<Arc<Vec<u8>>> {
    let g = grade.filter(|g| !g.off && !g.is_neutral());
    let hs = hue_sat.filter(|h| h.on && !h.is_neutral());
    let lv = levels.filter(|l| l.on && !l.is_neutral());
    if g.is_none() && hs.is_none() && lv.is_none() {
        return None;
    }

    let key = serde_json::to_string(&(g, hs, lv, skip_log_camera)).unwrap_or_default();
    {
        let cache = cube_cache().lock();
        if let Some(hit) = cache.get(&key) {
            return Some(Arc::clone(hit));
        }
    }

    let file_lut = g
        .and_then(|gr| gr.look.as_deref())
        .filter(|name| built_in_look(name).is_none())
        .and_then(load_file_lut);

    let n = LUT_DIM as usize;
    let denom = (n - 1) as f64;
    let mut out = vec![0u8; n * n * n * 4];

    for b in 0..n {
        let bf = b as f64 / denom;
        for g_idx in 0..n {
            let gf = g_idx as f64 / denom;
            for r in 0..n {
                let mut c: Rgb = (r as f64 / denom, gf, bf);
                if let Some(gr) = g {
                    c = apply_grade_pixel(c, gr, file_lut.as_deref(), skip_log_camera);
                }
                if let Some(h) = hs {
                    c = apply_hue_saturation(c, h);
                }
                if let Some(l) = lv {
                    c = apply_levels(c, l);
                }
                let idx = ((b * n + g_idx) * n + r) * 4;
                out[idx] = (c.0.clamp(0.0, 1.0) * 255.0).round() as u8;
                out[idx + 1] = (c.1.clamp(0.0, 1.0) * 255.0).round() as u8;
                out[idx + 2] = (c.2.clamp(0.0, 1.0) * 255.0).round() as u8;
                out[idx + 3] = 255;
            }
        }
    }

    let arc = Arc::new(out);
    let mut cache = cube_cache().lock();
    if cache.len() > 64 {
        cache.clear();
    }
    cache.insert(key, Arc::clone(&arc));
    Some(arc)
}

/// Returns a neutral 32×32×32 identity 3D LUT texture (used as default binding when a layer has no grade).
pub fn identity_lut() -> &'static [u8] {
    static ID: OnceLock<Vec<u8>> = OnceLock::new();
    ID.get_or_init(|| {
        let n = LUT_DIM as usize;
        let denom = (n - 1) as f64;
        let mut out = vec![0u8; n * n * n * 4];
        for b in 0..n {
            for g in 0..n {
                for r in 0..n {
                    let idx = ((b * n + g) * n + r) * 4;
                    out[idx] = ((r as f64 / denom) * 255.0).round() as u8;
                    out[idx + 1] = ((g as f64 / denom) * 255.0).round() as u8;
                    out[idx + 2] = ((b as f64 / denom) * 255.0).round() as u8;
                    out[idx + 3] = 255;
                }
            }
        }
        out
    })
}
