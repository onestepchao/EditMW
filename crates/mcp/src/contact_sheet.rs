//! Port of `MCP/ContactSheet.swift`: builds a grid contact sheet PNG from a video
//! (or a resized PNG of a photo) with `0.0s` timestamps burned into each tile's top-left corner.

use std::path::Path;

use editroom_core::MediaKind;
use editroom_media::{encode_png_rgba, grab_rgba_frame, probe_media};

/// Builds a PNG contact sheet for an AI agent (`look_at_media`).
/// Returns `(png_bytes, sampled_times_sec)`.
pub fn make_contact_sheet_png(
    path: impl AsRef<Path>,
    kind: MediaKind,
    duration: f64,
    frames: usize,
    times: Option<&[f64]>,
) -> Result<(Vec<u8>, Vec<f64>), String> {
    let path = path.as_ref();
    let probed = probe_media(path)?;
    if kind == MediaKind::Image || probed.kind == MediaKind::Image {
        let (w, h, rgba) = grab_rgba_frame(path, &probed, 0.0, 768)?;
        let png = encode_png_rgba(w, h, &rgba)?;
        return Ok((png, Vec::new()));
    }
    if kind == MediaKind::Audio || probed.kind == MediaKind::Audio {
        return Err("audio files have no picture frames".into());
    }
    let dur = duration.max(probed.duration_sec);
    if dur <= 0.0 {
        return Err("video has zero duration".into());
    }

    let wanted: Vec<f64> = if let Some(ts) = times.filter(|t| !t.is_empty()) {
        ts.iter()
            .take(12)
            .map(|&t| t.clamp(0.0, (dur - 0.05).max(0.0)))
            .collect()
    } else {
        let n = frames.clamp(1, 12);
        (0..n).map(|i| (i as f64 + 0.5) * dur / n as f64).collect()
    };

    let mut sampled: Vec<(f64, u32, u32, Vec<u8>)> = Vec::with_capacity(wanted.len());
    for t in wanted {
        if let Ok((w, h, rgba)) = grab_rgba_frame(path, &probed, t, 320) {
            sampled.push((t, w, h, rgba));
        }
    }
    if sampled.is_empty() {
        return Err("failed to decode frames for contact sheet".into());
    }

    let count = sampled.len();
    let cols = if count <= 4 {
        count
    } else if count <= 6 {
        3
    } else {
        4
    };
    let rows = (count + cols - 1) / cols;
    let cell_w = sampled[0].1 as usize;
    let cell_h = sampled[0].2 as usize;
    let gap = 4usize;

    let total_w = cols * cell_w + (cols.saturating_sub(1)) * gap;
    let total_h = rows * cell_h + (rows.saturating_sub(1)) * gap;
    let mut canvas = vec![26u8; total_w * total_h * 4];
    for px in canvas.chunks_exact_mut(4) {
        px[3] = 255;
    }

    for (idx, (t, fw, fh, rgba)) in sampled.iter().enumerate() {
        let col = idx % cols;
        let row = idx / cols;
        let ox = col * (cell_w + gap);
        let oy = row * (cell_h + gap);

        // Aspect-fit frame into cell
        let sx = cell_w as f64 / (*fw).max(1) as f64;
        let sy = cell_h as f64 / (*fh).max(1) as f64;
        let scale = sx.min(sy);
        let dw = ((*fw as f64 * scale).round() as usize).clamp(1, cell_w);
        let dh = ((*fh as f64 * scale).round() as usize).clamp(1, cell_h);
        let dx0 = ox + (cell_w - dw) / 2;
        let dy0 = oy + (cell_h - dh) / 2;

        for dy in 0..dh {
            let src_y = ((dy * (*fh as usize)) / dh).min(*fh as usize - 1);
            for dx in 0..dw {
                let src_x = ((dx * (*fw as usize)) / dw).min(*fw as usize - 1);
                let s_idx = (src_y * (*fw as usize) + src_x) * 4;
                let d_idx = ((dy0 + dy) * total_w + (dx0 + dx)) * 4;
                canvas[d_idx..d_idx + 4].copy_from_slice(&rgba[s_idx..s_idx + 4]);
            }
        }

        // Draw crisp timestamp badge in top-left of cell (`1.5s`)
        let label = format!("{:.1}s", t);
        draw_badge(&mut canvas, total_w, total_h, ox + 4, oy + 4, &label);
    }

    let png = encode_png_rgba(total_w as u32, total_h as u32, &canvas)?;
    let out_times = sampled.into_iter().map(|(t, _, _, _)| t).collect();
    Ok((png, out_times))
}

fn draw_badge(canvas: &mut [u8], cw: usize, ch: usize, x0: usize, y0: usize, text: &str) {
    let scale = 2usize;
    let char_w = 6 * scale;
    let pad_x = 4usize;
    let pad_y = 3usize;
    let bw = text.len() * char_w + pad_x * 2;
    let bh = 7 * scale + pad_y * 2;

    // Translucent black pill
    for y in y0..(y0 + bh).min(ch) {
        for x in x0..(x0 + bw).min(cw) {
            let i = (y * cw + x) * 4;
            canvas[i] = (canvas[i] as u16 * 35 / 100) as u8;
            canvas[i + 1] = (canvas[i + 1] as u16 * 35 / 100) as u8;
            canvas[i + 2] = (canvas[i + 2] as u16 * 35 / 100) as u8;
        }
    }

    for (ci, ch_val) in text.chars().enumerate() {
        let glyph = glyph_5x7(ch_val);
        let gx0 = x0 + pad_x + ci * char_w;
        let gy0 = y0 + pad_y;
        for (ry, &bits) in glyph.iter().enumerate() {
            for rx in 0..5usize {
                if (bits >> (4 - rx)) & 1 != 0 {
                    for sy in 0..scale {
                        for sx in 0..scale {
                            let px = gx0 + rx * scale + sx;
                            let py = gy0 + ry * scale + sy;
                            if px < cw && py < ch {
                                let i = (py * cw + px) * 4;
                                canvas[i] = 255;
                                canvas[i + 1] = 255;
                                canvas[i + 2] = 255;
                                canvas[i + 3] = 255;
                            }
                        }
                    }
                }
            }
        }
    }
}

fn glyph_5x7(c: char) -> [u8; 7] {
    match c {
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
        's' | 'S' => [0b00000, 0b00000, 0b01111, 0b10000, 0b01110, 0b00001, 0b11110],
        _ => [0; 7],
    }
}
