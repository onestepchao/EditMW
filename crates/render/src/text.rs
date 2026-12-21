//! Native Windows GDI text & dynamic caption rasterizer (port of `TextStyle` rendering and
//! `Engine/CaptionRenderer.swift`) into cached RGBA8 bitmaps for `wgpu` compositing.
//! Zero external font dependencies; supports all installed Windows system fonts + full Unicode/CJK.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::{Arc, OnceLock};

use editroom_core::{CaptionAlign, CaptionBlock, CaptionStyle, Rgba, TextStyle};
use parking_lot::Mutex;

#[derive(Clone)]
pub struct RgbaBitmap {
    pub width: u32,
    pub height: u32,
    pub data: Arc<Vec<u8>>,
}

#[derive(Clone)]
pub struct CaptionLayer {
    pub start: f64,
    pub end: f64,
    pub words: Vec<String>,
    pub lit: Option<usize>,
    /// Number of words currently visible when `style.reveals()` is true (`None` = all words visible).
    pub shown: Option<usize>,
    pub style: CaptionStyle,
}

/// Splits `CaptionBlock`s into per-word highlight/reveal `CaptionLayer`s (exact port of `CaptionRenderer.layers`).
pub fn build_caption_layers(blocks: &[CaptionBlock], style: &CaptionStyle) -> Vec<CaptionLayer> {
    let mut out = Vec::new();
    for b in blocks {
        let words: Vec<String> = b.words.iter().map(|w| w.text.clone()).collect();
        if (!style.highlight && !style.reveals()) || words.len() <= 1 {
            out.push(CaptionLayer {
                start: b.start,
                end: b.end,
                words,
                lit: if style.highlight { Some(0) } else { None },
                shown: None,
                style: style.clone(),
            });
            continue;
        }
        for (i, w) in b.words.iter().enumerate() {
            let start = (if i == 0 { b.start } else { w.start }).min(b.end);
            let end = (if i + 1 < b.words.len() {
                b.words[i + 1].start
            } else {
                b.end
            })
            .min(b.end);
            if end <= start {
                continue;
            }
            out.push(CaptionLayer {
                start,
                end,
                words: words.clone(),
                lit: if style.highlight { Some(i) } else { None },
                shown: if style.reveals() && i + 1 < words.len() {
                    Some(i + 1)
                } else {
                    None
                },
                style: style.clone(),
            });
        }
    }
    out
}

fn text_cache() -> &'static Mutex<HashMap<String, Option<RgbaBitmap>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<RgbaBitmap>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

// Direct Win32 GDI FFI for crisp anti-aliased glyph masks without extra crate features
#[repr(C)]
struct BitmapInfoHeader {
    bi_size: u32,
    bi_width: i32,
    bi_height: i32,
    bi_planes: u16,
    bi_bit_count: u16,
    bi_compression: u32,
    bi_size_image: u32,
    bi_x_pels_per_meter: i32,
    bi_y_pels_per_meter: i32,
    bi_clr_used: u32,
    bi_clr_important: u32,
}

#[repr(C)]
struct BitmapInfo {
    bmi_header: BitmapInfoHeader,
    bmi_colors: [u32; 1],
}

#[repr(C)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct Size {
    cx: i32,
    cy: i32,
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateCompatibleDC(hdc: isize) -> isize;
    fn DeleteDC(hdc: isize) -> i32;
    fn CreateDIBSection(
        hdc: isize,
        pbmi: *const BitmapInfo,
        usage: u32,
        ppv_bits: *mut *mut u8,
        h_section: isize,
        offset: u32,
    ) -> isize;
    fn SelectObject(hdc: isize, h: isize) -> isize;
    fn DeleteObject(ho: isize) -> i32;
    fn CreateFontW(
        c_height: i32,
        c_width: i32,
        c_escapement: i32,
        c_orientation: i32,
        c_weight: i32,
        b_italic: u32,
        b_underline: u32,
        b_strike_out: u32,
        i_char_set: u32,
        i_out_precision: u32,
        i_clip_precision: u32,
        i_quality: u32,
        i_pitch_and_family: u32,
        psz_face_name: *const u16,
    ) -> isize;
    fn SetBkMode(hdc: isize, mode: i32) -> i32;
    fn SetTextColor(hdc: isize, color: u32) -> u32;
    fn SetTextCharacterExtra(hdc: isize, extra: i32) -> i32;
    fn GetTextExtentPoint32W(hdc: isize, lp_string: *const u16, c: i32, psizl: *mut Size) -> i32;
    fn TextOutW(hdc: isize, x: i32, y: i32, lp_string: *const u16, c: i32) -> i32;
    fn GdiFlush() -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn DrawTextW(
        hdc: isize,
        lpch_text: *const u16,
        cch_text: i32,
        lprc: *mut Rect,
        format: u32,
    ) -> i32;
}

const TRANSPARENT: i32 = 1;
const ANTIALIASED_QUALITY: u32 = 4;
const FW_NORMAL: i32 = 400;
const FW_BOLD: i32 = 700;
const FW_HEAVY: i32 = 900;
const DT_CENTER: u32 = 0x0001;
const DT_WORDBREAK: u32 = 0x0010;
const DT_CALCRECT: u32 = 0x0400;
const DT_NOPREFIX: u32 = 0x0800;

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn map_font_name(name: &str) -> &str {
    match name.trim() {
        "" | "Helvetica" | "Helvetica Neue" | "SF Pro" | "SF Pro Display" | ".AppleSystemUIFont" => {
            "Segoe UI"
        }
        "Menlo" | "SF Mono" => "Cascadia Mono",
        "Georgia" => "Georgia",
        other => other,
    }
}

/// Rasterizes white anti-aliased text onto a black 32-bit DIB and returns a single-channel alpha mask [0..255].
fn rasterize_text_mask(
    text: &str,
    font_name: &str,
    px_height: i32,
    weight: i32,
    tracking_px: i32,
    width: u32,
    height: u32,
    center_x: i32,
    center_y: i32,
    max_text_w: i32,
) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || text.is_empty() {
        return None;
    }
    unsafe {
        let hdc = CreateCompatibleDC(0);
        if hdc == 0 {
            return None;
        }
        let bmi = BitmapInfo {
            bmi_header: BitmapInfoHeader {
                bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                bi_width: width as i32,
                bi_height: -(height as i32), // top-down DIB
                bi_planes: 1,
                bi_bit_count: 32,
                bi_compression: 0,
                bi_size_image: 0,
                bi_x_pels_per_meter: 0,
                bi_y_pels_per_meter: 0,
                bi_clr_used: 0,
                bi_clr_important: 0,
            },
            bmi_colors: [0],
        };
        let mut bits: *mut u8 = std::ptr::null_mut();
        let hbm = CreateDIBSection(hdc, &bmi, 0, &mut bits, 0, 0);
        if hbm == 0 || bits.is_null() {
            DeleteDC(hdc);
            return None;
        }
        let old_bm = SelectObject(hdc, hbm);
        let byte_len = (width * height * 4) as usize;
        std::ptr::write_bytes(bits, 0, byte_len);

        let face_w = to_wide(map_font_name(font_name));
        let hfont = CreateFontW(
            -px_height.max(8),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            1, // DEFAULT_CHARSET
            0,
            0,
            ANTIALIASED_QUALITY,
            0,
            face_w.as_ptr(),
        );
        let old_font = SelectObject(hdc, hfont);
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, 0x00FF_FFFF); // white
        if tracking_px != 0 {
            SetTextCharacterExtra(hdc, tracking_px);
        }

        let text_w: Vec<u16> = OsStr::new(text).encode_wide().collect();
        let mut calc = Rect {
            left: 0,
            top: 0,
            right: max_text_w.max(32),
            bottom: height as i32,
        };
        DrawTextW(
            hdc,
            text_w.as_ptr(),
            text_w.len() as i32,
            &mut calc,
            DT_CENTER | DT_WORDBREAK | DT_NOPREFIX | DT_CALCRECT,
        );
        let tw = (calc.right - calc.left).max(1);
        let th = (calc.bottom - calc.top).max(1);
        let left = center_x - tw / 2;
        let top = center_y - th / 2;
        let mut draw_rect = Rect {
            left,
            top,
            right: left + tw + 4,
            bottom: top + th + 4,
        };
        DrawTextW(
            hdc,
            text_w.as_ptr(),
            text_w.len() as i32,
            &mut draw_rect,
            DT_CENTER | DT_WORDBREAK | DT_NOPREFIX,
        );
        GdiFlush();

        let slice = std::slice::from_raw_parts(bits, byte_len);
        let mut mask = vec![0u8; (width * height) as usize];
        for i in 0..mask.len() {
            // Luminance of rendered white text gives crisp anti-aliased alpha
            let b = slice[i * 4] as u16;
            let g = slice[i * 4 + 1] as u16;
            let r = slice[i * 4 + 2] as u16;
            mask[i] = ((r + g * 2 + b) / 4) as u8;
        }

        SelectObject(hdc, old_font);
        DeleteObject(hfont);
        SelectObject(hdc, old_bm);
        DeleteObject(hbm);
        DeleteDC(hdc);
        Some(mask)
    }
}

/// Fast circular morphological dilation on an alpha mask to create crisp rounded text outlines.
fn dilate_mask(mask: &[u8], w: usize, h: usize, radius: i32) -> Vec<u8> {
    if radius <= 0 {
        return mask.to_vec();
    }
    let r = radius.min(24);
    let r2 = r * r;
    let mut offsets: Vec<(i32, i32)> = Vec::new();
    for dy in -r..=r {
        for dx in -r..=r {
            if dx * dx + dy * dy <= r2 {
                offsets.push((dx, dy));
            }
        }
    }
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let v = mask[row + x];
            if v == 0 {
                continue;
            }
            for &(dx, dy) in &offsets {
                let nx = x as i32 + dx;
                let ny = y as i32 + dy;
                if nx >= 0 && ny >= 0 && (nx as usize) < w && (ny as usize) < h {
                    let dst = &mut out[ny as usize * w + nx as usize];
                    if v > *dst {
                        *dst = v;
                    }
                }
            }
        }
    }
    out
}

/// Fast 2-pass separable box blur (approximating Gaussian) for soft text shadows.
fn blur_mask(mask: &[u8], w: usize, h: usize, radius: usize) -> Vec<u8> {
    if radius == 0 || w == 0 || h == 0 {
        return mask.to_vec();
    }
    let r = radius.min(32);
    let mut tmp = vec![0u8; w * h];
    let mut out = vec![0u8; w * h];
    // Horizontal
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let lo = x.saturating_sub(r);
            let hi = (x + r).min(w - 1);
            let mut sum = 0u32;
            for kx in lo..=hi {
                sum += mask[row + kx] as u32;
            }
            tmp[row + x] = (sum / (hi - lo + 1) as u32) as u8;
        }
    }
    // Vertical
    for y in 0..h {
        let lo = y.saturating_sub(r);
        let hi = (y + r).min(h - 1);
        let denom = (hi - lo + 1) as u32;
        for x in 0..w {
            let mut sum = 0u32;
            for ky in lo..=hi {
                sum += tmp[ky * w + x] as u32;
            }
            out[y * w + x] = (sum / denom) as u8;
        }
    }
    out
}

fn composite_mask_over(dst: &mut [u8], mask: &[u8], color: Rgba, extra_alpha: f32) {
    let sr = (color.r.clamp(0.0, 1.0) * 255.0) as f32;
    let sg = (color.g.clamp(0.0, 1.0) * 255.0) as f32;
    let sb = (color.b.clamp(0.0, 1.0) * 255.0) as f32;
    let ca = (color.a.clamp(0.0, 1.0) as f32) * extra_alpha;
    for (i, &m) in mask.iter().enumerate() {
        if m == 0 {
            continue;
        }
        let sa = (m as f32 / 255.0) * ca;
        let idx = i * 4;
        let da = dst[idx + 3] as f32 / 255.0;
        let out_a = sa + da * (1.0 - sa);
        if out_a > 1e-5 {
            let dr = dst[idx] as f32;
            let dg = dst[idx + 1] as f32;
            let db = dst[idx + 2] as f32;
            dst[idx] = ((sr * sa + dr * da * (1.0 - sa)) / out_a).clamp(0.0, 255.0) as u8;
            dst[idx + 1] = ((sg * sa + dg * da * (1.0 - sa)) / out_a).clamp(0.0, 255.0) as u8;
            dst[idx + 2] = ((sb * sa + db * da * (1.0 - sa)) / out_a).clamp(0.0, 255.0) as u8;
            dst[idx + 3] = (out_a * 255.0).clamp(0.0, 255.0) as u8;
        }
    }
}

/// Renders a `TextStyle` clip into a cached full-canvas straight-alpha RGBA8 bitmap.
pub fn render_text_clip(style: &TextStyle, canvas_w: u32, canvas_h: u32) -> Option<RgbaBitmap> {
    if style.string.trim().is_empty() || canvas_w == 0 || canvas_h == 0 {
        return None;
    }
    let key = format!(
        "text:{canvas_w}x{canvas_h}:{}",
        serde_json::to_string(style).unwrap_or_default()
    );
    {
        let cache = text_cache().lock();
        if let Some(hit) = cache.get(&key) {
            return hit.clone();
        }
    }

    let scale = canvas_h as f64 / 1080.0;
    let px_h = (style.size * scale).round().max(10.0) as i32;
    let cx = (style.x.clamp(0.0, 1.0) * canvas_w as f64).round() as i32;
    let cy = (style.y.clamp(0.0, 1.0) * canvas_h as f64).round() as i32;
    let max_w = (canvas_w as f64 * 0.90).round() as i32;
    let weight = if style.bold { FW_BOLD } else { FW_NORMAL };
    let tracking_px = style
        .tracking
        .map(|tr| ((tr / 100.0) * px_h as f64).round() as i32)
        .unwrap_or(0);

    let fill_mask = rasterize_text_mask(
        &style.string,
        &style.font_name,
        px_h,
        weight,
        tracking_px,
        canvas_w,
        canvas_h,
        cx,
        cy,
        max_w,
    )?;

    let w = canvas_w as usize;
    let h = canvas_h as usize;
    let mut rgba = vec![0u8; w * h * 4];

    let outline_mask = style.outline.as_ref().filter(|o| o.on && o.width > 0.0).map(|o| {
        let rad = ((o.width * scale * 0.5).round() as i32).max(1);
        (o.color, dilate_mask(&fill_mask, w, h, rad))
    });

    // 1. Optional Drop Shadow
    if let Some(sh) = style.shadow.as_ref().filter(|s| s.on && s.opacity > 0.001) {
        let base_mask = outline_mask
            .as_ref()
            .map(|(_, m)| m.as_slice())
            .unwrap_or(&fill_mask);
        let (ox_up, oy_up) = sh.offset(scale);
        let dx = ox_up.round() as i32;
        let dy = (-oy_up).round() as i32; // convert y-up CoreGraphics offset to y-down screen offset
        let mut shifted = vec![0u8; w * h];
        for y in 0..h {
            let sy = y as i32 - dy;
            if sy < 0 || sy as usize >= h {
                continue;
            }
            for x in 0..w {
                let sx = x as i32 - dx;
                if sx >= 0 && (sx as usize) < w {
                    shifted[y * w + x] = base_mask[sy as usize * w + sx as usize];
                }
            }
        }
        let blur_r = ((sh.blur * scale * 0.35).round() as usize).min(20);
        let blurred = blur_mask(&shifted, w, h, blur_r);
        composite_mask_over(&mut rgba, &blurred, sh.color, sh.opacity as f32);
    }

    // 2. Optional Outline
    if let Some((col, ref mask)) = outline_mask {
        composite_mask_over(&mut rgba, mask, col, 1.0);
    }

    // 3. Fill
    composite_mask_over(&mut rgba, &fill_mask, style.color, 1.0);

    let bmp = Some(RgbaBitmap {
        width: canvas_w,
        height: canvas_h,
        data: Arc::new(rgba),
    });

    let mut cache = text_cache().lock();
    if cache.len() > 200 {
        cache.clear();
    }
    cache.insert(key, bmp.clone());
    bmp
}

/// Renders a dynamic caption with balanced multi-line wrapping, font/weight/tracking, alignment,
/// x/y position, soft shadow, rounded outline, active-word highlight, and words-as-said reveal
/// (exact port of `Engine/CaptionRenderer.swift`).
pub fn render_caption_bitmap(
    words: &[String],
    lit: Option<usize>,
    shown: Option<usize>,
    style: &CaptionStyle,
    out_w: u32,
    out_h: u32,
) -> Option<RgbaBitmap> {
    if words.is_empty() || out_w == 0 || out_h == 0 {
        return None;
    }
    let key = format!(
        "cap:{out_w}x{out_h}:{:?}:{:?}:{:?}:{}",
        words,
        lit,
        shown,
        serde_json::to_string(style).unwrap_or_default()
    );
    {
        let cache = text_cache().lock();
        if let Some(hit) = cache.get(&key) {
            return hit.clone();
        }
    }

    let min_side = out_w.min(out_h) as f64;
    let scale = min_side / 1080.0;
    let px_h = (style.size * scale).round().max(12.0) as i32;
    let cy = (style.y.clamp(0.0, 1.0) * out_h as f64).round() as i32;
    let w = out_w as usize;
    let h = out_h as usize;

    let font_face = style.font_name.as_deref().unwrap_or("");
    let weight = if font_face.trim().is_empty() {
        if style.is_bold() { FW_HEAVY } else { FW_NORMAL }
    } else if style.is_bold() {
        FW_BOLD
    } else {
        FW_NORMAL
    };
    let tracking_px = style
        .tracking
        .map(|tr| ((tr / 100.0) * px_h as f64).round() as i32)
        .unwrap_or(0);

    let mut word_masks: Vec<(bool, Vec<u8>)> = Vec::with_capacity(words.len());
    unsafe {
        let hdc = CreateCompatibleDC(0);
        if hdc == 0 {
            return None;
        }
        let face_w = to_wide(map_font_name(font_face));
        let hfont = CreateFontW(
            -px_h,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            1,
            0,
            0,
            ANTIALIASED_QUALITY,
            0,
            face_w.as_ptr(),
        );
        let old_font = SelectObject(hdc, hfont);
        if tracking_px != 0 {
            SetTextCharacterExtra(hdc, tracking_px);
        }
        let space_px = ((px_h as f64 * 0.34).round() as i32 + tracking_px).max(4);
        let mut widths = Vec::with_capacity(words.len());
        let mut line_h = px_h;
        for word in words {
            let ww: Vec<u16> = OsStr::new(word).encode_wide().collect();
            let mut sz = Size { cx: 0, cy: 0 };
            GetTextExtentPoint32W(hdc, ww.as_ptr(), ww.len() as i32, &mut sz);
            widths.push(sz.cx.max(1));
            line_h = line_h.max(sz.cy);
        }
        SelectObject(hdc, old_font);
        DeleteObject(hfont);
        DeleteDC(hdc);

        // Greedy word-wrap helper returning lines of word indices and max line width
        let wrap_at = |limit: i32| -> (Vec<Vec<usize>>, i32) {
            let mut lines: Vec<Vec<usize>> = Vec::new();
            let mut cur: Vec<usize> = Vec::new();
            let mut cur_w = 0i32;
            let mut max_line_w = 0i32;
            for (i, &ww) in widths.iter().enumerate() {
                let add = if cur.is_empty() { ww } else { space_px + ww };
                if !cur.is_empty() && cur_w + add > limit {
                    max_line_w = max_line_w.max(cur_w);
                    lines.push(cur);
                    cur = vec![i];
                    cur_w = ww;
                } else {
                    cur.push(i);
                    cur_w += add;
                }
            }
            if !cur.is_empty() {
                max_line_w = max_line_w.max(cur_w);
                lines.push(cur);
            }
            (lines, max_line_w)
        };

        // Balanced wrapping (upstream 306cada): narrowest width keeping the same number of lines
        // so wrapped captions split into even lines rather than leaving one word alone below.
        let max_limit = ((out_w as f64 * 0.86).round() as i32).max(64);
        let (initial_lines, _) = wrap_at(max_limit);
        let (lines, block_w) = if initial_lines.len() > 1 {
            let target_count = initial_lines.len();
            let mut lo = widths.iter().copied().max().unwrap_or(32);
            let mut hi = max_limit;
            for _ in 0..10 {
                let mid = (lo + hi) / 2;
                let (cand, _) = wrap_at(mid);
                if cand.len() <= target_count {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            wrap_at(hi)
        } else {
            let (_, bw) = wrap_at(max_limit);
            (initial_lines, bw)
        };

        let total_h = (lines.len() as i32) * line_h;
        let align = style.alignment();
        let ax = (style.across() * out_w as f64).round() as i32;
        let mut block_left = match align {
            CaptionAlign::Left => ax,
            CaptionAlign::Center => ax - block_w / 2,
            CaptionAlign::Right => ax - block_w,
        };
        block_left = block_left.clamp(4, (out_w as i32 - block_w - 4).max(4));
        let block_top = (cy - total_h / 2).clamp(4, (out_h as i32 - total_h - 4).max(4));

        for (line_idx, line_words) in lines.iter().enumerate() {
            let line_w: i32 = line_words.iter().map(|&wi| widths[wi]).sum::<i32>()
                + space_px * (line_words.len().saturating_sub(1) as i32);
            let mut cursor_x = match align {
                CaptionAlign::Left => block_left,
                CaptionAlign::Center => block_left + (block_w - line_w) / 2,
                CaptionAlign::Right => block_left + (block_w - line_w),
            };
            let top_y = block_top + (line_idx as i32) * line_h;
            for &wi in line_words {
                let is_visible = shown.map(|n| wi < n).unwrap_or(true);
                if is_visible {
                    let mask = rasterize_single_word(
                        &words[wi],
                        font_face,
                        weight,
                        tracking_px,
                        px_h,
                        out_w,
                        out_h,
                        cursor_x,
                        top_y,
                    )?;
                    word_masks.push((lit == Some(wi), mask));
                }
                cursor_x += widths[wi] + space_px;
            }
        }
    }

    let mut combined_mask = vec![0u8; w * h];
    for (_, m) in &word_masks {
        for i in 0..combined_mask.len() {
            if m[i] > combined_mask[i] {
                combined_mask[i] = m[i];
            }
        }
    }

    let outline_mask = if style.outline {
        let rad = ((px_h as f64 * 0.11).round() as i32).max(2);
        Some(dilate_mask(&combined_mask, w, h, rad))
    } else {
        None
    };

    let mut rgba = vec![0u8; w * h * 4];

    // 1. Optional unified shadow behind letters + outline together
    if let Some(sh) = style.shadow.filter(|s| s.on && s.opacity > 0.001) {
        let base_mask = outline_mask.as_deref().unwrap_or(&combined_mask);
        let (ox_up, oy_up) = sh.offset(scale);
        let dx = ox_up.round() as i32;
        let dy = (-oy_up).round() as i32;
        let mut shifted = vec![0u8; w * h];
        for y in 0..h {
            let sy = y as i32 - dy;
            if sy < 0 || sy as usize >= h {
                continue;
            }
            for x in 0..w {
                let sx = x as i32 - dx;
                if sx >= 0 && (sx as usize) < w {
                    shifted[y * w + x] = base_mask[sy as usize * w + sx as usize];
                }
            }
        }
        let blur_r = ((sh.blur * scale * 0.35).round() as usize).min(20);
        let blurred = blur_mask(&shifted, w, h, blur_r);
        composite_mask_over(&mut rgba, &blurred, sh.color, sh.opacity as f32);
    }

    // 2. Optional Outline
    if let Some(ref outline) = outline_mask {
        composite_mask_over(&mut rgba, outline, style.outline_color, 1.0);
    }

    // 3. Per-word fill (with active word highlight)
    for (is_lit, m) in &word_masks {
        let col = if *is_lit {
            style.highlight_color
        } else {
            style.text_color
        };
        composite_mask_over(&mut rgba, m, col, 1.0);
    }

    let bmp = Some(RgbaBitmap {
        width: out_w,
        height: out_h,
        data: Arc::new(rgba),
    });
    let mut cache = text_cache().lock();
    if cache.len() > 200 {
        cache.clear();
    }
    cache.insert(key, bmp.clone());
    bmp
}

#[allow(clippy::too_many_arguments)]
fn rasterize_single_word(
    word: &str,
    font_name: &str,
    weight: i32,
    tracking_px: i32,
    px_h: i32,
    width: u32,
    height: u32,
    x: i32,
    y: i32,
) -> Option<Vec<u8>> {
    unsafe {
        let hdc = CreateCompatibleDC(0);
        if hdc == 0 {
            return None;
        }
        let bmi = BitmapInfo {
            bmi_header: BitmapInfoHeader {
                bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                bi_width: width as i32,
                bi_height: -(height as i32),
                bi_planes: 1,
                bi_bit_count: 32,
                bi_compression: 0,
                bi_size_image: 0,
                bi_x_pels_per_meter: 0,
                bi_y_pels_per_meter: 0,
                bi_clr_used: 0,
                bi_clr_important: 0,
            },
            bmi_colors: [0],
        };
        let mut bits: *mut u8 = std::ptr::null_mut();
        let hbm = CreateDIBSection(hdc, &bmi, 0, &mut bits, 0, 0);
        if hbm == 0 || bits.is_null() {
            DeleteDC(hdc);
            return None;
        }
        let old_bm = SelectObject(hdc, hbm);
        let byte_len = (width * height * 4) as usize;
        std::ptr::write_bytes(bits, 0, byte_len);

        let face_w = to_wide(map_font_name(font_name));
        let hfont = CreateFontW(
            -px_h.max(8),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            1,
            0,
            0,
            ANTIALIASED_QUALITY,
            0,
            face_w.as_ptr(),
        );
        let old_font = SelectObject(hdc, hfont);
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, 0x00FF_FFFF);
        if tracking_px != 0 {
            SetTextCharacterExtra(hdc, tracking_px);
        }

        let ww: Vec<u16> = OsStr::new(word).encode_wide().collect();
        TextOutW(hdc, x, y, ww.as_ptr(), ww.len() as i32);
        GdiFlush();

        let slice = std::slice::from_raw_parts(bits, byte_len);
        let mut mask = vec![0u8; (width * height) as usize];
        for i in 0..mask.len() {
            let b = slice[i * 4] as u16;
            let g = slice[i * 4 + 1] as u16;
            let r = slice[i * 4 + 2] as u16;
            mask[i] = ((r + g * 2 + b) / 4) as u8;
        }

        SelectObject(hdc, old_font);
        DeleteObject(hfont);
        SelectObject(hdc, old_bm);
        DeleteObject(hbm);
        DeleteDC(hdc);
        Some(mask)
    }
}
