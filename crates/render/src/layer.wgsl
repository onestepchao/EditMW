// Unified per-layer WGSL effects shader for EditMW (shared by Preview & Export).
// Supports: YUV (I420 / NV12, BT.709 / BT.2020, full / limited) + SourceColor (SDR / HLG / PQ / AppleLog / AppleLog2)
//         + RGBA8 texture (Text / Captions / PNG) + Solid fill
//         + 32x32x32 3D LUT (ColorGrade / BuiltInLook / .cube / HueSat / Levels)
//         + ChromaKey (Green / Blue screen + spill suppression)
//         + Rounded-Rect ClipMask (rotation, corners, inward feather, keepOutside invert)
//         + Wipe transition + Dissolve / Dip-to-Black opacity
//         + Drop Shadow pass (9-tap Poisson soft blur with offset & color)

struct LayerUniforms {
    // (x, y, w, h) in output normalized space [0, 1]
    rect: vec4<f32>,
    // x: source_mode (0=off, 1=YUV, 2=RGBA, 3=Solid)
    // y: pix_kind (0=I420, 1=NV12)
    // z: full_range (0/1)
    // w: opacity (0..1)
    flags: vec4<f32>,
    // x: source_color (0=Std, 1=HLG, 2=PQ, 3=AppleLog, 4=AppleLog2)
    // y: rotation_steps (0,1,2,3 CW 90°)
    // z: bt2020_yuv (0/1)
    // w: use_lut (0/1)
    color_rot: vec4<f32>,
    // Solid fill color OR shadow tint color
    solid_color: vec4<f32>,
    // x: chroma_on (0/1), y: chroma_blue (0/1), z: chroma_threshold (0..100), w: chroma_feather (0..100)
    chroma: vec4<f32>,
    // x: mask_on (0/1), y: mask_x (0..1), z: mask_y (0..1), w: mask_w (0..1)
    mask_a: vec4<f32>,
    // x: mask_h (0..1), y: mask_rot_rad, z: mask_corners (0..100), w: mask_feather_px
    mask_b: vec4<f32>,
    // x: mask_keep_outside (0/1), y: wipe_limit (>1 disabled, 0..1 reveal from left), z: canvas_w, w: canvas_h
    mask_c: vec4<f32>,
    // Clip's base fitted canvas rect (before transform) so mask stays anchored to picture space:
    // (x, y, w, h) in output normalized space
    clip_canvas: vec4<f32>,
    // Shadow mode: x: shadow_pass (0=normal, 1=shadow), y: offset_u, z: offset_v, w: blur_px
    shadow: vec4<f32>,
    // Log camera adjustments: x: exposure, y: temperature, z: highlights_level, w: blend_mode (0=Normal, 1..17=Photoshop modes)
    log_cam: vec4<f32>,
    // Film grain (applied BEFORE 3D LUT Grade): x: amount (0..100), y: size (0..100), z: roughness (0..100), w: chroma (0..100)
    grain: vec4<f32>,
    // x: frame_index (floor(t * 60)), yzw: reserved
    grain_seed: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: LayerUniforms;
@group(0) @binding(1) var lin_sampler: sampler;
@group(0) @binding(2) var tex_y: texture_2d<f32>;
@group(0) @binding(3) var tex_u: texture_2d<f32>;
@group(0) @binding(4) var tex_v: texture_2d<f32>;
@group(0) @binding(5) var tex_uv: texture_2d<f32>;
@group(0) @binding(6) var tex_rgba: texture_2d<f32>;
@group(0) @binding(7) var tex_lut: texture_3d<f32>;
@group(0) @binding(8) var tex_backdrop: texture_2d<f32>;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    let x = f32(i32(idx & 1u) * 4 - 1);
    let y = f32(i32(idx & 2u) * 2 - 1);
    var out: VsOut;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>((x + 1.0) * 0.5, (1.0 - y) * 0.5);
    return out;
}

fn bt709_to_linear_chan(v: f32) -> f32 {
    let x = max(v, 0.0);
    if x < 0.081 {
        return x / 4.5;
    }
    return pow((x + 0.099) / 1.099, 1.0 / 0.45);
}

fn linear_to_srgb_chan(lin: f32) -> f32 {
    let x = clamp(lin, 0.0, 1.0);
    if x <= 0.0031308 {
        return 12.92 * x;
    }
    return 1.055 * pow(x, 1.0 / 2.4) - 0.055;
}

fn decode_hlg_chan(v: f32) -> f32 {
    let a = 0.17883277;
    let b = 0.28466892;
    let c = 0.55991073;
    var e: f32;
    if v <= 0.5 {
        e = v * v / 3.0;
    } else {
        e = (exp((v - c) / a) + b) / 12.0;
    }
    return e / 0.2647;
}

fn decode_pq_chan(v: f32) -> f32 {
    let m1 = 0.1593017578125;
    let m2 = 78.84375;
    let c1 = 0.8359375;
    let c2 = 18.8515625;
    let c3 = 18.6875;
    let p = pow(max(v, 0.0), 1.0 / m2);
    let y = pow(max(p - c1, 0.0) / max(c2 - c3 * p, 1e-6), 1.0 / m1);
    return y * (10000.0 / 203.0);
}

fn decode_apple_log_chan(v: f32) -> f32 {
    let r0 = -0.05641088;
    let rt = 0.01;
    let c = 47.28711236;
    let b = 0.00964052;
    let g = 0.08550479;
    let be = 0.69336945;
    let pt = c * (rt - r0) * (rt - r0);
    if v >= pt {
        return pow(2.0, (v - be) / g) - b;
    }
    if v > 0.0 {
        return sqrt(v / c) + r0;
    }
    return r0;
}

fn roll_off(col: vec3<f32>, knee: f32) -> vec3<f32> {
    let peak = max(col.r, max(col.g, col.b));
    if peak <= knee {
        return col;
    }
    let s = (knee + (1.0 - knee) * (1.0 - exp(-(peak - knee) / (1.0 - knee)))) / peak;
    return col * s;
}

fn yuv_to_srgb(y_raw: f32, u_raw: f32, v_raw: f32, full_range: bool, bt2020: bool, source_color: u32) -> vec3<f32> {
    var y: f32;
    var cb: f32;
    var cr: f32;
    if full_range {
        y = y_raw;
        cb = u_raw - (128.0 / 255.0);
        cr = v_raw - (128.0 / 255.0);
    } else {
        y = (y_raw - (16.0 / 255.0)) * (255.0 / 219.0);
        cb = (u_raw - (128.0 / 255.0)) * (255.0 / 224.0);
        cr = (v_raw - (128.0 / 255.0)) * (255.0 / 224.0);
    }

    var enc: vec3<f32>;
    if bt2020 {
        let r = y + 1.4746 * cr;
        let g = y - 0.164553 * cb - 0.571353 * cr;
        let b = y + 1.8814 * cb;
        enc = clamp(vec3<f32>(r, g, b), vec3<f32>(0.0), vec3<f32>(1.0));
    } else {
        let r = y + 1.5748 * cr;
        let g = y - 0.187324 * cb - 0.468124 * cr;
        let b = y + 1.8556 * cb;
        enc = clamp(vec3<f32>(r, g, b), vec3<f32>(0.0), vec3<f32>(1.0));
    }

    if source_color == 5u {
        // Apple Log kept raw for a Log-targeted .cube LUT (upstream dd91233)
        return enc;
    }

    if source_color == 0u {
        return vec3<f32>(
            linear_to_srgb_chan(bt709_to_linear_chan(enc.r)),
            linear_to_srgb_chan(bt709_to_linear_chan(enc.g)),
            linear_to_srgb_chan(bt709_to_linear_chan(enc.b)),
        );
    }

    var lin_src: vec3<f32>;
    if source_color == 1u {
        lin_src = vec3<f32>(decode_hlg_chan(enc.r), decode_hlg_chan(enc.g), decode_hlg_chan(enc.b));
    } else if source_color == 2u {
        lin_src = vec3<f32>(decode_pq_chan(enc.r), decode_pq_chan(enc.g), decode_pq_chan(enc.b));
    } else {
        lin_src = vec3<f32>(
            decode_apple_log_chan(enc.r),
            decode_apple_log_chan(enc.g),
            decode_apple_log_chan(enc.b),
        );
    }

    var c: vec3<f32>;
    if source_color == 4u {
        c = vec3<f32>(
            1.5646848 * lin_src.r - 0.4530764 * lin_src.g - 0.1116084 * lin_src.b,
            -0.2587091 * lin_src.r + 1.2414842 * lin_src.g + 0.0172249 * lin_src.b,
            -0.0091202 * lin_src.r - 0.1160472 * lin_src.g + 1.1251674 * lin_src.b,
        );
    } else {
        c = vec3<f32>(
            1.6604910 * lin_src.r - 0.5876411 * lin_src.g - 0.0728499 * lin_src.b,
            -0.1245505 * lin_src.r + 1.1328999 * lin_src.g - 0.0083494 * lin_src.b,
            -0.0181508 * lin_src.r - 0.1005789 * lin_src.g + 1.1187297 * lin_src.b,
        );
    }
    c = max(c, vec3<f32>(0.0));

    let is_hdr = (source_color == 1u || source_color == 2u);
    if is_hdr {
        let lum = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
        if lum > 1e-6 {
            let mapped_lum = 0.317 * pow(lum, 0.88) + 0.0143 * min(1.0, lum / 0.02);
            let sc = mapped_lum / lum;
            c = c * sc;
            let grey = lum * sc;
            c = vec3<f32>(grey) + (c - vec3<f32>(grey)) * 0.88;
        }
        c = roll_off(c, 0.85);
    } else {
        // Apple Log camera adjustments in linear light before roll-off
        if abs(u.log_cam.x) > 1e-4 {
            c = c * pow(2.0, u.log_cam.x);
        }
        if abs(u.log_cam.y) > 1e-4 {
            let t = u.log_cam.y / 50.0 * 0.15;
            c = vec3<f32>(c.r * (1.0 + t), c.g, c.b * (1.0 - t));
        }
        if abs(u.log_cam.z) > 1e-4 {
            let hi = u.log_cam.z / 100.0;
            let knee_adj = clamp(0.90 + hi * 0.08, 0.55, 0.98);
            c = roll_off(max(c, vec3<f32>(0.0)), knee_adj);
        } else {
            c = roll_off(c, 0.90);
        }
    }

    return vec3<f32>(
        linear_to_srgb_chan(c.r),
        linear_to_srgb_chan(c.g),
        linear_to_srgb_chan(c.b),
    );
}

fn rotate_uv(uv: vec2<f32>, rot_steps: u32) -> vec2<f32> {
    if rot_steps == 1u {
        return vec2<f32>(uv.y, 1.0 - uv.x);
    }
    if rot_steps == 2u {
        return vec2<f32>(1.0 - uv.x, 1.0 - uv.y);
    }
    if rot_steps == 3u {
        return vec2<f32>(1.0 - uv.y, uv.x);
    }
    return uv;
}

fn sd_rounded_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0))) - r;
}

fn eval_mask_alpha(vp_uv: vec2<f32>) -> f32 {
    if u.mask_a.x < 0.5 {
        return 1.0;
    }
    let cc = u.clip_canvas;
    // Map output uv into the clip's own canvas coordinate space [0..1]
    let muv = (vp_uv - cc.xy) / max(cc.zw, vec2<f32>(1e-5));
    let px = vec2<f32>(muv.x * u.mask_c.z, muv.y * u.mask_c.w);
    let center = vec2<f32>(u.mask_a.y * u.mask_c.z, u.mask_a.z * u.mask_c.w);
    let half_size = vec2<f32>(
        max(1.0, u.mask_a.w * u.mask_c.z * 0.5),
        max(1.0, u.mask_b.x * u.mask_c.w * 0.5),
    );
    let rel = px - center;
    let ca = cos(-u.mask_b.y);
    let sa = sin(-u.mask_b.y);
    let rot_p = vec2<f32>(rel.x * ca - rel.y * sa, rel.x * sa + rel.y * ca);
    let rad = min(half_size.x, half_size.y) * clamp(u.mask_b.z / 100.0, 0.0, 1.0);
    let d = sd_rounded_box(rot_p, half_size, rad);

    let feather = max(0.75, u.mask_b.w);
    // Inward feathering: 1 deep inside, fades to 0 at boundary (matching ClipEffects.swift)
    var inside = 1.0 - smoothstep(-feather, 0.75, d);
    if u.mask_c.x > 0.5 {
        inside = 1.0 - inside;
    }
    return clamp(inside, 0.0, 1.0);
}

// --- Film Grain (exact WGSL port of ClipEffects.grain, applied BEFORE 3D LUT Grade) ---
fn pcg_hash(v_in: u32) -> u32 {
    let state = v_in * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn rand01(ix: i32, iy: i32, seed: u32) -> f32 {
    let h = pcg_hash(u32(ix) ^ pcg_hash(u32(iy) ^ pcg_hash(seed)));
    return f32(h & 0x00FFFFFFu) / 16777215.0;
}

fn smooth_clump(px: vec2<f32>, cell_size: f32, seed: u32) -> f32 {
    // Rotate coordinate grid per frame seed so grain never slides directionally across frames
    let h_ang = pcg_hash(seed ^ 0x9E3779B9u);
    let ang = (f32(h_ang & 0xFFFFu) / 65536.0) * 6.2831853;
    let ca = cos(ang);
    let sa = sin(ang);
    let ox = f32((h_ang >> 16u) & 0xFFFu);
    let oy = f32(pcg_hash(seed ^ 0x5151u) & 0xFFFu);
    let p = (vec2<f32>(px.x * ca - px.y * sa, px.x * sa + px.y * ca) + vec2<f32>(ox, oy)) / max(cell_size, 1.0);
    let i = vec2<i32>(floor(p));
    let f = fract(p);
    let u_f = f * f * (3.0 - 2.0 * f);

    // Difference of two independent value-noise fields gives zero-mean symmetric clump distribution
    let a00 = rand01(i.x, i.y, seed) - rand01(i.x, i.y, seed ^ 0x632BE59Bu);
    let a10 = rand01(i.x + 1, i.y, seed) - rand01(i.x + 1, i.y, seed ^ 0x632BE59Bu);
    let a01 = rand01(i.x, i.y + 1, seed) - rand01(i.x, i.y + 1, seed ^ 0x632BE59Bu);
    let a11 = rand01(i.x + 1, i.y + 1, seed) - rand01(i.x + 1, i.y + 1, seed ^ 0x632BE59Bu);
    return mix(mix(a00, a10, u_f.x), mix(a01, a11, u_f.x), u_f.y);
}

fn apply_film_grain(rgb: vec3<f32>, vp_uv: vec2<f32>) -> vec3<f32> {
    let amount = clamp(u.grain.x / 100.0, 0.0, 1.0);
    if amount <= 0.0001 {
        return rgb;
    }
    let canvas_w = max(u.mask_c.z, 1.0);
    let canvas_h = max(u.mask_c.w, 1.0);
    let k = canvas_h / 1080.0;
    let exact = (0.8 + clamp(u.grain.y / 100.0, 0.0, 1.0) * 0.8) * k;
    let cell = max(1.0, exact);
    let rough = clamp(u.grain.z / 100.0, 0.0, 1.0);
    let chroma = clamp(u.grain.w / 100.0, 0.0, 1.0);
    let frame_seed = pcg_hash(u32(max(0.0, u.grain_seed.x)) + 1u);
    let px = vec2<f32>(vp_uv.x * canvas_w, vp_uv.y * canvas_h);

    let fine = smooth_clump(px, cell, frame_seed);
    var lum_noise = fine;
    if rough > 0.001 {
        let coarse = smooth_clump(px, cell * 1.8, frame_seed ^ 0x51515151u);
        lum_noise = mix(fine, coarse, rough);
    }
    let even = 1.0 / max(0.5, sqrt((1.0 - rough) * (1.0 - rough) + rough * rough));
    let g = even * amount * 0.26 * min(1.0, exact);
    var delta = vec3<f32>(lum_noise * g);

    if chroma > 0.001 {
        let c = chroma * g * 0.8;
        let dr = smooth_clump(px, cell, frame_seed ^ 0x31310001u);
        let dg = smooth_clump(px, cell, frame_seed ^ 0x31310002u);
        let db = smooth_clump(px, cell, frame_seed ^ 0x31310003u);
        delta = delta + vec3<f32>((dr - dg) * c, (dg - db) * c, (db - dr) * c);
    }

    // Midtone-weighted film response: full in midtones, ~0.30 in deep shadows, ~0.225 in highlights
    let y = clamp(dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722)), 0.0, 1.0);
    let weight = (0.3 + 0.7 * 4.0 * y * (1.0 - y)) * (1.0 - 0.25 * y);
    return clamp(rgb + delta * weight, vec3<f32>(0.0), vec3<f32>(1.0));
}

// --- 18 Photoshop Blend Modes (gamma-encoded sRGB space, matching Core Image CI*BlendMode) ---
fn blend_lum(c: vec3<f32>) -> f32 {
    return 0.3 * c.r + 0.59 * c.g + 0.11 * c.b;
}

fn clip_color(c_in: vec3<f32>) -> vec3<f32> {
    var c = c_in;
    let l = blend_lum(c);
    let n = min(c.r, min(c.g, c.b));
    let x = max(c.r, max(c.g, c.b));
    if n < 0.0 && (l - n) > 1e-6 {
        c = vec3<f32>(l) + ((c - vec3<f32>(l)) * l) / (l - n);
    }
    if x > 1.0 && (x - l) > 1e-6 {
        c = vec3<f32>(l) + ((c - vec3<f32>(l)) * (1.0 - l)) / (x - l);
    }
    return clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn set_lum(c: vec3<f32>, l: f32) -> vec3<f32> {
    let d = l - blend_lum(c);
    return clip_color(c + vec3<f32>(d));
}

fn blend_sat(c: vec3<f32>) -> f32 {
    return max(c.r, max(c.g, c.b)) - min(c.r, min(c.g, c.b));
}

fn set_sat_chan(c_min: f32, c_mid: f32, c_max: f32, s: f32) -> vec3<f32> {
    if c_max > c_min + 1e-6 {
        return vec3<f32>(0.0, ((c_mid - c_min) * s) / (c_max - c_min), s);
    }
    return vec3<f32>(0.0);
}

fn set_sat(c: vec3<f32>, s: f32) -> vec3<f32> {
    if c.r <= c.g {
        if c.g <= c.b {
            let r = set_sat_chan(c.r, c.g, c.b, s);
            return vec3<f32>(r.x, r.y, r.z);
        } else if c.r <= c.b {
            let r = set_sat_chan(c.r, c.b, c.g, s);
            return vec3<f32>(r.x, r.z, r.y);
        } else {
            let r = set_sat_chan(c.b, c.r, c.g, s);
            return vec3<f32>(r.y, r.z, r.x);
        }
    } else {
        if c.r <= c.b {
            let r = set_sat_chan(c.g, c.r, c.b, s);
            return vec3<f32>(r.y, r.x, r.z);
        } else if c.g <= c.b {
            let r = set_sat_chan(c.g, c.b, c.r, s);
            return vec3<f32>(r.z, r.x, r.y);
        } else {
            let r = set_sat_chan(c.b, c.g, c.r, s);
            return vec3<f32>(r.z, r.y, r.x);
        }
    }
}

fn soft_light_chan(b: f32, s: f32) -> f32 {
    if s <= 0.5 {
        return b - (1.0 - 2.0 * s) * b * (1.0 - b);
    }
    var d: f32;
    if b <= 0.25 {
        d = ((16.0 * b - 12.0) * b + 4.0) * b;
    } else {
        d = sqrt(b);
    }
    return b + (2.0 * s - 1.0) * (d - b);
}

fn apply_blend_mode(cb: vec3<f32>, cs: vec3<f32>, mode: u32) -> vec3<f32> {
    switch mode {
        case 1u: { return min(cb, cs); } // Darken
        case 2u: { return cb * cs; } // Multiply
        case 3u: { // Color Burn
            return vec3<f32>(
                select(1.0 - min(1.0, (1.0 - cb.r) / max(cs.r, 1e-5)), 0.0, cs.r <= 1e-5),
                select(1.0 - min(1.0, (1.0 - cb.g) / max(cs.g, 1e-5)), 0.0, cs.g <= 1e-5),
                select(1.0 - min(1.0, (1.0 - cb.b) / max(cs.b, 1e-5)), 0.0, cs.b <= 1e-5),
            );
        }
        case 4u: { return max(cb + cs - vec3<f32>(1.0), vec3<f32>(0.0)); } // Linear Burn
        case 5u: { return max(cb, cs); } // Lighten
        case 6u: { return cb + cs - cb * cs; } // Screen
        case 7u: { // Color Dodge
            return vec3<f32>(
                select(min(1.0, cb.r / max(1.0 - cs.r, 1e-5)), 1.0, cs.r >= 1.0 - 1e-5),
                select(min(1.0, cb.g / max(1.0 - cs.g, 1e-5)), 1.0, cs.g >= 1.0 - 1e-5),
                select(min(1.0, cb.b / max(1.0 - cs.b, 1e-5)), 1.0, cs.b >= 1.0 - 1e-5),
            );
        }
        case 8u: { return min(cb + cs, vec3<f32>(1.0)); } // Add (Linear Dodge)
        case 9u: { // Overlay
            return select(1.0 - 2.0 * (1.0 - cb) * (1.0 - cs), 2.0 * cb * cs, cb <= vec3<f32>(0.5));
        }
        case 10u: { // Soft Light
            return vec3<f32>(soft_light_chan(cb.r, cs.r), soft_light_chan(cb.g, cs.g), soft_light_chan(cb.b, cs.b));
        }
        case 11u: { // Hard Light
            return select(1.0 - 2.0 * (1.0 - cb) * (1.0 - cs), 2.0 * cb * cs, cs <= vec3<f32>(0.5));
        }
        case 12u: { return abs(cb - cs); } // Difference
        case 13u: { return cb + cs - 2.0 * cb * cs; } // Exclusion
        case 14u: { return set_lum(set_sat(cs, blend_sat(cb)), blend_lum(cb)); } // Hue
        case 15u: { return set_lum(set_sat(cb, blend_sat(cs)), blend_lum(cb)); } // Saturation
        case 16u: { return set_lum(cs, blend_lum(cb)); } // Color
        case 17u: { return set_lum(cb, blend_lum(cs)); } // Luminosity
        default: { return cs; }
    }
}

fn sample_layer_at(vp_uv: vec2<f32>) -> vec4<f32> {
    let mode = u.flags.x;
    if mode < 0.5 {
        return vec4<f32>(0.0);
    }

    // Horizontal Wipe transition
    if u.mask_c.y <= 1.001 {
        let edge = 1.5 / max(u.mask_c.z, 1.0);
        if vp_uv.x > u.mask_c.y + edge {
            return vec4<f32>(0.0);
        }
    }

    let r = u.rect;
    if vp_uv.x < r.x || vp_uv.y < r.y || vp_uv.x > (r.x + r.z) || vp_uv.y > (r.y + r.w) {
        return vec4<f32>(0.0);
    }

    var rgb: vec3<f32>;
    var alpha: f32 = 1.0;

    if mode > 2.5 {
        // Solid fill
        rgb = u.solid_color.rgb;
        alpha = u.solid_color.a;
    } else if mode > 1.5 {
        // RGBA8 straight-alpha texture (Text / Captions / Alpha video / PNG)
        let raw_uv = (vp_uv - r.xy) / max(r.zw, vec2<f32>(1e-5));
        let luv = rotate_uv(raw_uv, u32(u.color_rot.y + 0.5));
        let texel = textureSampleLevel(tex_rgba, lin_sampler, luv, 0.0);
        let sc = u32(u.color_rot.x + 0.5);
        if sc == 0u || sc == 5u {
            rgb = texel.rgb;
        } else {
            // Apply HDR/Log transfer if an alpha clip carries HDR/Log tags
            var lin_src: vec3<f32>;
            if sc == 1u {
                lin_src = vec3<f32>(decode_hlg_chan(texel.r), decode_hlg_chan(texel.g), decode_hlg_chan(texel.b));
            } else if sc == 2u {
                lin_src = vec3<f32>(decode_pq_chan(texel.r), decode_pq_chan(texel.g), decode_pq_chan(texel.b));
            } else {
                lin_src = vec3<f32>(decode_apple_log_chan(texel.r), decode_apple_log_chan(texel.g), decode_apple_log_chan(texel.b));
            }
            let c = roll_off(max(lin_src, vec3<f32>(0.0)), 0.90);
            rgb = vec3<f32>(linear_to_srgb_chan(c.r), linear_to_srgb_chan(c.g), linear_to_srgb_chan(c.b));
        }
        alpha = texel.a;
    } else {
        // YUV video / still frame
        let raw_uv = (vp_uv - r.xy) / max(r.zw, vec2<f32>(1e-5));
        let luv = rotate_uv(raw_uv, u32(u.color_rot.y + 0.5));
        let y_val = textureSampleLevel(tex_y, lin_sampler, luv, 0.0).r;
        var u_val: f32;
        var v_val: f32;
        if u.flags.y > 0.5 {
            let uv_pair = textureSampleLevel(tex_uv, lin_sampler, luv, 0.0).rg;
            u_val = uv_pair.r;
            v_val = uv_pair.g;
        } else {
            u_val = textureSampleLevel(tex_u, lin_sampler, luv, 0.0).r;
            v_val = textureSampleLevel(tex_v, lin_sampler, luv, 0.0).r;
        }
        rgb = yuv_to_srgb(
            y_val,
            u_val,
            v_val,
            u.flags.z > 0.5,
            u.color_rot.z > 0.5,
            u32(u.color_rot.x + 0.5),
        );
    }

    // 0. Film Grain BEFORE Grade (upstream 5fe41d8: warm grade warms grain, contrast shapes it)
    if u.grain.x > 0.001 {
        rgb = apply_film_grain(rgb, vp_uv);
    }

    // 1. Combined 3D LUT (ColorGrade + BuiltInLook / .cube + Hue/Saturation + Levels)
    if u.color_rot.w > 0.5 {
        // Scale & bias to texel centers of 32^3 3D texture
        let lut_uv = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * (31.0 / 32.0) + vec3<f32>(0.5 / 32.0);
        rgb = textureSampleLevel(tex_lut, lin_sampler, lut_uv, 0.0).rgb;
    }

    // 2. Chroma Key (Green / Blue screen + spill suppression — exact port of ClipEffects.swift)
    if u.chroma.x > 0.5 {
        let is_blue = u.chroma.y > 0.5;
        let low = 0.32 * (1.0 - u.chroma.z / 100.0) + 0.02;
        let width = 0.01 + (u.chroma.w / 100.0) * 0.30;
        let screen = select(rgb.g, rgb.b, is_blue);
        let others = select(max(rgb.r, rgb.b), max(rgb.r, rgb.g), is_blue);
        let amount = screen - others;
        let gone = smoothstep(low, low + width, amount);
        let key_a = 1.0 - gone;
        let spill = select(0.0, smoothstep(0.0, low + width, amount), amount > 0.0);
        let cleaned = screen - (screen - others) * spill;
        if is_blue {
            rgb.b = cleaned;
        } else {
            rgb.g = cleaned;
        }
        alpha = alpha * key_a;
    }

    // 3. Rounded-Rect Mask
    alpha = alpha * eval_mask_alpha(vp_uv);

    // 4. Wipe transition soft edge
    if u.mask_c.y <= 1.001 {
        let edge = 1.5 / max(u.mask_c.z, 1.0);
        alpha = alpha * (1.0 - smoothstep(u.mask_c.y - edge, u.mask_c.y + edge, vp_uv.x));
    }

    return vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), clamp(alpha * u.flags.w, 0.0, 1.0));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    if u.shadow.x > 0.5 {
        // Drop-shadow pass: 9-tap soft Poisson disk sampling of layer alpha shifted by (-offset)
        let base_uv = in.uv - vec2<f32>(u.shadow.y, u.shadow.z);
        let r_uv = vec2<f32>(
            u.shadow.w / max(u.mask_c.z, 1.0),
            u.shadow.w / max(u.mask_c.w, 1.0),
        );
        let offsets = array<vec2<f32>, 9>(
            vec2<f32>(0.0, 0.0),
            vec2<f32>(1.0, 0.0),
            vec2<f32>(-1.0, 0.0),
            vec2<f32>(0.0, 1.0),
            vec2<f32>(0.0, -1.0),
            vec2<f32>(0.707, 0.707),
            vec2<f32>(-0.707, 0.707),
            vec2<f32>(0.707, -0.707),
            vec2<f32>(-0.707, -0.707),
        );
        let weights = array<f32, 9>(0.24, 0.11, 0.11, 0.11, 0.11, 0.08, 0.08, 0.08, 0.08);
        var sum_a: f32 = 0.0;
        for (var i: i32 = 0; i < 9; i = i + 1) {
            let s = sample_layer_at(base_uv + offsets[i] * r_uv);
            sum_a = sum_a + s.a * weights[i];
        }
        let a = clamp(sum_a * u.solid_color.a, 0.0, 1.0);
        return vec4<f32>(u.solid_color.rgb, a);
    }

    let s = sample_layer_at(in.uv);
    let blend_mode = u32(u.log_cam.w + 0.5);
    if blend_mode > 0u && s.a > 0.0 {
        let cb = textureSampleLevel(tex_backdrop, lin_sampler, in.uv, 0.0).rgb;
        let blended = apply_blend_mode(cb, s.rgb, blend_mode);
        return vec4<f32>(clamp(blended, vec3<f32>(0.0), vec3<f32>(1.0)), s.a);
    }
    return s;
}
