//! Writes a test clip whose colours are known exactly: six flat patches (grey, white, red, green,
//! blue, skin) plus a small moving square. Port of the Mac's `scripts/make-test-clip.swift`: the
//! frames are made here, exactly as there, and handed to ffmpeg (on PATH, or `FFMPEG`) as raw YUV.
//!
//! Usage: make-test-clip <out.mov> <sdr|hlg|pq|applelog> <hevc8|hevc10|h264|prores422hq> <w> <h> <fps> <seconds>
//!
//! Apple Log has no tag ffmpeg can write, so those clips are tagged BT.2020 / BT.709 transfer and
//! are only useful where the test says which curve to expect.

use std::io::{BufWriter, Write};
use std::process::{Command, Stdio};

/// Patches in sRGB 0...255.
const PATCHES: [(f64, f64, f64); 6] = [
    (118.0, 118.0, 118.0),
    (235.0, 235.0, 235.0),
    (200.0, 40.0, 40.0),
    (40.0, 170.0, 60.0),
    (40.0, 60.0, 200.0),
    (224.0, 172.0, 105.0),
];

const M709_TO_2020: [[f64; 3]; 3] = [[0.6274, 0.3293, 0.0433], [0.0691, 0.9195, 0.0114], [0.0164, 0.0880, 0.8956]];

fn srgb_to_linear(v: f64) -> f64 {
    let c = v / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn oetf(curve: &str, e: f64) -> f64 {
    match curve {
        "hlg" => {
            let x = e.max(0.0) * 0.2647; // SDR white sits at 75% HLG (BT.2408)
            if x <= 1.0 / 12.0 { (3.0 * x).sqrt() } else { 0.17883277 * (12.0 * x - 0.28466892).ln() + 0.55991073 }
        }
        "pq" => {
            let y = e.max(0.0) * 203.0 / 10000.0;
            let (m1, m2, c1, c2, c3) = (0.1593017578125, 78.84375, 0.8359375, 18.8515625, 18.6875);
            let p = y.powf(m1);
            ((c1 + c2 * p) / (1.0 + c3 * p)).powf(m2)
        }
        "applelog" => {
            let (r0, rt, c, b, g, be) = (-0.05641088, 0.01, 47.28711236, 0.00964052, 0.08550479, 0.69336945);
            if e >= rt {
                g * (e + b).log2() + be
            } else if e >= r0 {
                c * (e - r0) * (e - r0)
            } else {
                0.0
            }
        }
        _ => {
            // BT.709
            let x = e.max(0.0);
            if x < 0.018 { 4.5 * x } else { 1.099 * x.powf(0.45) - 0.099 }
        }
    }
}

/// R'G'B' -> Y'CbCr code values, BT.2020 or BT.709 non-constant luminance, video range.
fn ycc(curve: &str, wide: bool, ten_bit: bool, rgb: (f64, f64, f64)) -> (u16, u16, u16) {
    let mut lin = [srgb_to_linear(rgb.0), srgb_to_linear(rgb.1), srgb_to_linear(rgb.2)];
    if wide {
        let m = M709_TO_2020;
        lin = [0, 1, 2].map(|i| m[i][0] * lin[0] + m[i][1] * lin[1] + m[i][2] * lin[2]);
    }
    let (r, g, b) = (oetf(curve, lin[0]), oetf(curve, lin[1]), oetf(curve, lin[2]));
    let (kr, kb) = if wide { (0.2627, 0.0593) } else { (0.2126, 0.0722) };
    let y = kr * r + (1.0 - kr - kb) * g + kb * b;
    let cb = (b - y) / (2.0 * (1.0 - kb));
    let cr = (r - y) / (2.0 * (1.0 - kr));
    let s = if ten_bit { 4.0 } else { 1.0 };
    let max = if ten_bit { 1023.0 } else { 255.0 };
    let q = |v: f64| v.round().clamp(0.0, max) as u16;
    (q(16.0 * s + 219.0 * s * y), q(128.0 * s + 224.0 * s * cb), q(128.0 * s + 224.0 * s * cr))
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() != 8 {
        eprintln!("usage: make-test-clip <out.mov> <sdr|hlg|pq|applelog> <hevc8|hevc10|h264|prores422hq> <w> <h> <fps> <seconds>");
        std::process::exit(2);
    }
    let (out, curve, codec) = (&a[1], a[2].as_str(), a[3].as_str());
    let w: usize = a[4].parse().expect("width");
    let h: usize = a[5].parse().expect("height");
    let fps: usize = a[6].parse().expect("fps");
    let secs: f64 = a[7].parse().expect("seconds");

    let wide = curve != "sdr";
    let ten_bit = codec != "hevc8" && codec != "h264";
    let codes: Vec<_> = PATCHES.iter().map(|&p| ycc(curve, wide, ten_bit, p)).collect();
    let white = ycc(curve, wide, ten_bit, (255.0, 255.0, 255.0));

    let (prim, matrix) = if wide { ("bt2020", "bt2020nc") } else { ("bt709", "bt709") };
    let trc = match curve {
        "hlg" => "arib-std-b67",
        "pq" => "smpte2084",
        _ => "bt709",
    };
    let pix_in = if ten_bit { "yuv420p10le" } else { "yuv420p" };
    let size = format!("{w}x{h}");
    let rate = fps.to_string();

    let mut args: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", pix_in, "-s", &size, "-r", &rate, "-i", "-"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let push = |args: &mut Vec<String>, xs: &[&str]| args.extend(xs.iter().map(|s| s.to_string()));
    match codec {
        "h264" => push(&mut args, &["-c:v", "libx264", "-preset", "medium", "-crf", "12", "-pix_fmt", "yuv420p"]),
        "prores422hq" => push(&mut args, &["-c:v", "prores_ks", "-profile:v", "3", "-pix_fmt", "yuv422p10le"]),
        _ => {
            let x265 = format!("log-level=error:colorprim={prim}:transfer={trc}:colormatrix={matrix}");
            push(&mut args, &["-c:v", "libx265", "-crf", "12", "-tag:v", "hvc1", "-pix_fmt", if ten_bit { "yuv420p10le" } else { "yuv420p" }]);
            push(&mut args, &["-x265-params", &x265]);
        }
    }
    push(&mut args, &["-color_range", "tv", "-color_primaries", prim, "-color_trc", trc, "-colorspace", matrix, out]);

    let ffmpeg = std::env::var("FFMPEG").unwrap_or_else(|_| "ffmpeg".into());
    let mut child = Command::new(&ffmpeg).args(&args).stdin(Stdio::piped()).spawn().unwrap_or_else(|e| {
        eprintln!("couldn't start {ffmpeg}: {e}");
        std::process::exit(1);
    });

    {
        let mut pipe = BufWriter::with_capacity(1 << 20, child.stdin.take().unwrap());
        let frames = (secs * fps as f64) as usize;
        let sq = h / 8;
        let sq_y = h - sq - 4;
        let write = |v: u16, pipe: &mut BufWriter<_>| {
            let r = if ten_bit { pipe.write_all(&v.to_le_bytes()) } else { pipe.write_all(&[v as u8]) };
            r.expect("ffmpeg stopped reading");
        };
        for f in 0..frames {
            let sq_x = (f * 7) % (w - sq).max(1);
            let code = |x: usize, y: usize| {
                if x >= sq_x && x < sq_x + sq && y >= sq_y && y < sq_y + sq { white } else { codes[(x * 6 / w).min(5)] }
            };
            for y in 0..h {
                for x in 0..w {
                    write(code(x, y).0, &mut pipe);
                }
            }
            for plane in 0..2 {
                for y in 0..h / 2 {
                    for x in 0..w / 2 {
                        let c = code(x * 2, y * 2);
                        write(if plane == 0 { c.1 } else { c.2 }, &mut pipe);
                    }
                }
            }
        }
        pipe.flush().expect("ffmpeg stopped reading");
    }
    let status = child.wait().expect("ffmpeg");
    let name = std::path::Path::new(out).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if status.success() {
        println!("wrote {name}");
    } else {
        eprintln!("FAILED {name}");
        std::process::exit(1);
    }
}
