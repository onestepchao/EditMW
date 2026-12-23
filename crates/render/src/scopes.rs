//! Video scopes trace computation (port of `Engine/VideoScopes.swift`).
//! Computes Waveform, RGB Parade, and Vectorscope from finished preview RGBA8 frames.
//! Samples a 256×144 grid and emits 3 stacked 256×256 8-bit grayscale traces (196,608 bytes).

pub const SCOPE_SIDE: usize = 256;
pub const SCOPE_PLANE_SIZE: usize = SCOPE_SIDE * SCOPE_SIDE;
pub const SCOPE_TOTAL_BYTES: usize = SCOPE_PLANE_SIZE * 3;

/// Red's and blue's share of brightness, out of 256 (green has the rest):
/// Rec.2020 in HDR, else Rec.709.
#[inline(always)]
pub fn luma_weights(hdr: bool) -> (i32, i32) {
    if hdr {
        (67, 15)
    } else {
        (54, 19)
    }
}

/// Where a colour (0..=255 per channel) falls: brightness `y`, and `(column, row)` in the vectorscope.
#[inline(always)]
pub fn place_color(r: i32, g: i32, b: i32, weights: (i32, i32)) -> (usize, usize, usize) {
    let (wr, wb) = weights;
    let y = (wr * r + (256 - wr - wb) * g + wb * b) >> 8;
    let col = (128 + (b - y) * 128 / (256 - wb)).clamp(0, 255) as usize;
    let row = (127 - (r - y) * 128 / (256 - wr)).clamp(0, 255) as usize;
    (y.clamp(0, 255) as usize, col, row)
}

#[inline(always)]
fn hit(out: &mut [u8], idx: usize, more: u8) {
    let v = out[idx];
    out[idx] = if v == 0 { 80 } else { v.saturating_add(more) };
}

/// Reads 256 × 144 points spread over an RGBA8 frame of `(width, height)` and returns
/// 3 stacked 256 × 256 grayscale traces: `[waveform, parade, vectorscope]`.
pub fn compute_video_scopes(rgba: &[u8], width: u32, height: u32, hdr: bool) -> Option<Vec<u8>> {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return None;
    }
    let weights = luma_weights(hdr);
    let mut out = vec![0u8; SCOPE_TOTAL_BYTES];
    let stride = w * 4;

    for sy in 0..144usize {
        let py = (2 * sy + 1) * h / 288;
        let row_off = py.min(h - 1) * stride;
        for x in 0..SCOPE_SIDE {
            let px = (2 * x + 1) * w / 512;
            let off = row_off + px.min(w - 1) * 4;
            let r = rgba[off] as i32;
            let g = rgba[off + 1] as i32;
            let b = rgba[off + 2] as i32;
            let (y, col, row) = place_color(r, g, b, weights);

            // Plane 0: Waveform (luma)
            hit(&mut out, (255 - y) * SCOPE_SIDE + x, 20);

            // Plane 1: RGB Parade (3 horizontal thirds)
            let third = SCOPE_PLANE_SIZE + x / 3;
            hit(&mut out, third + (255 - r as usize) * SCOPE_SIDE, 20);
            hit(&mut out, third + (255 - g as usize) * SCOPE_SIDE + 85, 20);
            hit(&mut out, third + (255 - b as usize) * SCOPE_SIDE + 170, 20);

            // Plane 2: Vectorscope
            hit(&mut out, SCOPE_PLANE_SIZE * 2 + row * SCOPE_SIDE + col, 3);
        }
    }

    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_waveform_parade_and_vectorscope_for_solid_frame() {
        // 4x4 pure red frame
        let mut rgba = vec![0u8; 4 * 4 * 4];
        for px in rgba.chunks_exact_mut(4) {
            px[0] = 200;
            px[1] = 20;
            px[2] = 10;
            px[3] = 255;
        }
        let traces = compute_video_scopes(&rgba, 4, 4, false).expect("valid scopes");
        assert_eq!(traces.len(), SCOPE_TOTAL_BYTES);

        let (y, col, row) = place_color(200, 20, 10, luma_weights(false));
        // Waveform plane has hits at row (255 - y)
        assert!(traces[(255 - y) * SCOPE_SIDE + 10] > 0);
        // Parade plane has red hits in first third, green in middle third, blue in right third
        assert!(traces[SCOPE_PLANE_SIZE + (255 - 200) * SCOPE_SIDE + 10] > 0);
        assert!(traces[SCOPE_PLANE_SIZE + (255 - 20) * SCOPE_SIDE + 85 + 10] > 0);
        assert!(traces[SCOPE_PLANE_SIZE + (255 - 10) * SCOPE_SIDE + 170 + 10] > 0);
        // Vectorscope plane has hit at (row, col)
        assert!(traces[SCOPE_PLANE_SIZE * 2 + row * SCOPE_SIDE + col] > 0);
    }

    #[test]
    fn rejects_empty_or_truncated_buffer() {
        assert!(compute_video_scopes(&[], 0, 0, false).is_none());
        assert!(compute_video_scopes(&[0u8; 10], 4, 4, false).is_none());
    }
}
