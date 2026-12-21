//! Port of `Engine/ScrubStrips.swift`: small hover-scrub preview frames (24..=120 frames,
//! up to 480 px on the longest side) generated in a single forward pass while yielding to
//! active playback via `PlaybackGate`.

use std::path::Path;

use crate::decoder::VideoDecoder;
use crate::read_guard::PlaybackGate;
use crate::source_color::{CameraAdjust, SourceColor};

pub const STRIP_MAX_SIDE: u32 = 480;

#[derive(Clone)]
pub struct StripFrame {
    pub width: u32,
    pub height: u32,
    pub png_bytes: Vec<u8>,
}

#[derive(Clone)]
pub struct ScrubStrip {
    pub frames: Vec<StripFrame>,
}

impl ScrubStrip {
    /// Matches `ScrubStrips.count(for:)` (`24..=120`, 4 frames per second of duration).
    pub fn target_count(duration_sec: f64) -> usize {
        ((duration_sec * 4.0) as usize).clamp(24, 120)
    }

    pub fn build(
        path: impl AsRef<Path>,
        color: SourceColor,
        rotation_deg: i32,
    ) -> Result<Self, String> {
        let path_ref = path.as_ref();
        let mut dec = VideoDecoder::open(path_ref, false)?;
        let info = dec.info().clone();
        let dur = info.duration_sec.max(0.05);
        let n = Self::target_count(dur);

        // Fit coded frame to 480px max side
        let (sw, sh) = fit_even(info.width, info.height, STRIP_MAX_SIDE);
        let mut frames = Vec::with_capacity(n);

        // Stream in a single sequential pass, sampling evenly by timestamp so memory stays bounded
        // to at most `n` small thumbnails (never buffering the entire video in RAM).
        let encode_strip_frame = |f: &crate::decoder::YuvFrame| -> Result<StripFrame, String> {
            let mut rgba = if f.kind == crate::decoder::PixelKind::Rgba {
                // Transparent clips hover-scrub on black, not white (upstream 8addb8b).
                let mut out = f.data.as_ref().clone();
                for px in out.chunks_exact_mut(4) {
                    let a = px[3] as u32;
                    px[0] = ((px[0] as u32 * a + 127) / 255) as u8;
                    px[1] = ((px[1] as u32 * a + 127) / 255) as u8;
                    px[2] = ((px[2] as u32 * a + 127) / 255) as u8;
                    px[3] = 255;
                }
                out
            } else {
                yuv_i420_to_rgba8(
                    f.width,
                    f.height,
                    f.y_plane(),
                    f.u_or_uv_plane(),
                    f.v_plane().unwrap_or(&[]),
                    f.full_range,
                )
            };
            color.apply_to_rgba8_in_place(&mut rgba, CameraAdjust::default());
            let (rw, rh, rot_rgba) = rotate_rgba8(f.width, f.height, &rgba, rotation_deg);
            let png_bytes = encode_rgba_png(rw, rh, &rot_rgba)?;
            Ok(StripFrame {
                width: rw,
                height: rh,
                png_bytes,
            })
        };

        let known_dur = info.duration_sec;
        if known_dur > 0.0 {
            let step = known_dur / n.max(1) as f64;
            let mut next_sec = 0.0;
            while let Some(f) = dec.next_frame_scaled(sw, sh)? {
                PlaybackGate::wait_until_idle();
                if frames.is_empty() || f.pts_sec + 0.001 >= next_sec {
                    frames.push(encode_strip_frame(&f)?);
                    next_sec = frames.len() as f64 * step;
                    if frames.len() >= n {
                        break;
                    }
                }
            }
        } else {
            // Unknown duration fallback: keep at most 2×n evenly thinned frames in memory.
            let mut kept = Vec::with_capacity(n * 2);
            let mut stride = 1usize;
            let mut seen = 0usize;
            while let Some(f) = dec.next_frame_scaled(sw, sh)? {
                PlaybackGate::wait_until_idle();
                if seen % stride == 0 {
                    kept.push(f);
                    if kept.len() >= n * 2 {
                        let mut thinned = Vec::with_capacity(n);
                        for (i, item) in kept.into_iter().enumerate() {
                            if i % 2 == 0 {
                                thinned.push(item);
                            }
                        }
                        kept = thinned;
                        stride *= 2;
                    }
                }
                seen += 1;
            }
            if kept.is_empty() {
                return Err("no video frames for scrub strip".into());
            }
            let out_n = n.min(kept.len());
            for i in 0..out_n {
                let frac = i as f64 / (out_n.saturating_sub(1).max(1)) as f64;
                let idx = ((frac * (kept.len() - 1) as f64).round() as usize)
                    .min(kept.len() - 1);
                frames.push(encode_strip_frame(&kept[idx])?);
            }
        }

        if frames.is_empty() {
            return Err("no video frames for scrub strip".into());
        }

        Ok(Self { frames })
    }

    pub fn frame_at_fraction(&self, fraction: f64) -> Option<&StripFrame> {
        if self.frames.is_empty() {
            return None;
        }
        let idx = ((fraction.clamp(0.0, 1.0) * (self.frames.len() - 1) as f64).round() as usize)
            .min(self.frames.len() - 1);
        Some(&self.frames[idx])
    }
}

pub(crate) fn fit_even(w: u32, h: u32, max_side: u32) -> (u32, u32) {
    let longest = w.max(h);
    if longest <= max_side {
        return ((w.max(2)) & !1, (h.max(2)) & !1);
    }
    let scale = max_side as f64 / longest as f64;
    let nw = ((w as f64 * scale).round() as u32).max(2) & !1;
    let nh = ((h as f64 * scale).round() as u32).max(2) & !1;
    (nw, nh)
}

pub(crate) fn yuv_i420_to_rgba8(
    w: u32,
    h: u32,
    y_plane: &[u8],
    u_plane: &[u8],
    v_plane: &[u8],
    full_range: bool,
) -> Vec<u8> {
    let uw = (w / 2) as usize;
    let mut out = vec![255u8; (w * h * 4) as usize];
    for py in 0..h as usize {
        for px in 0..w as usize {
            let yr = y_plane[py * w as usize + px] as f64 / 255.0;
            let ur = u_plane[(py / 2) * uw + (px / 2)] as f64 / 255.0;
            let vr = v_plane[(py / 2) * uw + (px / 2)] as f64 / 255.0;
            let (y, cb, cr) = if full_range {
                (yr, ur - 128.0 / 255.0, vr - 128.0 / 255.0)
            } else {
                (
                    (yr - 16.0 / 255.0) * (255.0 / 219.0),
                    (ur - 128.0 / 255.0) * (255.0 / 224.0),
                    (vr - 128.0 / 255.0) * (255.0 / 224.0),
                )
            };
            let r = (y + 1.5748 * cr).clamp(0.0, 1.0);
            let g = (y - 0.187324 * cb - 0.468124 * cr).clamp(0.0, 1.0);
            let b = (y + 1.8556 * cb).clamp(0.0, 1.0);
            let i = (py * w as usize + px) * 4;
            out[i] = (r * 255.0).round() as u8;
            out[i + 1] = (g * 255.0).round() as u8;
            out[i + 2] = (b * 255.0).round() as u8;
            out[i + 3] = 255;
        }
    }
    out
}

pub(crate) fn rotate_rgba8(w: u32, h: u32, src: &[u8], deg: i32) -> (u32, u32, Vec<u8>) {
    match deg.rem_euclid(360) {
        90 => {
            let (nw, nh) = (h, w);
            let mut out = vec![0u8; src.len()];
            for y in 0..h {
                for x in 0..w {
                    let nx = h - 1 - y;
                    let ny = x;
                    let si = ((y * w + x) * 4) as usize;
                    let di = ((ny * nw + nx) * 4) as usize;
                    out[di..di + 4].copy_from_slice(&src[si..si + 4]);
                }
            }
            (nw, nh, out)
        }
        180 => {
            let mut out = vec![0u8; src.len()];
            for y in 0..h {
                for x in 0..w {
                    let si = ((y * w + x) * 4) as usize;
                    let di = (((h - 1 - y) * w + (w - 1 - x)) * 4) as usize;
                    out[di..di + 4].copy_from_slice(&src[si..si + 4]);
                }
            }
            (w, h, out)
        }
        270 => {
            let (nw, nh) = (h, w);
            let mut out = vec![0u8; src.len()];
            for y in 0..h {
                for x in 0..w {
                    let nx = y;
                    let ny = w - 1 - x;
                    let si = ((y * w + x) * 4) as usize;
                    let di = ((ny * nw + nx) * 4) as usize;
                    out[di..di + 4].copy_from_slice(&src[si..si + 4]);
                }
            }
            (nw, nh, out)
        }
        _ => (w, h, src.to_vec()),
    }
}

pub(crate) fn encode_rgba_png(w: u32, h: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(rgba).map_err(|e| e.to_string())?;
    }
    Ok(out)
}
