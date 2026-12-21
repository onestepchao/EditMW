struct LayerParams {
    // Normalized rect inside the preview viewport: (x, y, w, h) in [0, 1]
    rect: vec4<f32>,
    // x = enabled (0=off, 1=video, 2=solid), y = pix_kind (0=I420, 1=NV12), z = full_range (0/1), w = opacity (0..1)
    flags: vec4<f32>,
    // x = source_color (0=Std, 1=HLG, 2=PQ, 3=AppleLog, 4=AppleLog2), y = rotation_steps (0,1,2,3 CW 90°), z = bt2020_yuv (0/1), w = reserved
    color_rot: vec4<f32>,
    // Solid fill RGBA (used when flags.x > 1.5)
    solid_color: vec4<f32>,
};

struct Uniforms {
    viewport: vec4<f32>,
    bg_and_mode: vec4<f32>,
    layer0: LayerParams,
    layer1: LayerParams,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var lin_sampler: sampler;

@group(0) @binding(2) var l0_y: texture_2d<f32>;
@group(0) @binding(3) var l0_u: texture_2d<f32>;
@group(0) @binding(4) var l0_v: texture_2d<f32>;
@group(0) @binding(5) var l0_uv: texture_2d<f32>;

@group(0) @binding(6) var l1_y: texture_2d<f32>;
@group(0) @binding(7) var l1_u: texture_2d<f32>;
@group(0) @binding(8) var l1_v: texture_2d<f32>;
@group(0) @binding(9) var l1_uv: texture_2d<f32>;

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

fn srgb_to_linear_chan(c: f32) -> f32 {
    if c <= 0.04045 {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn maybe_srgb_encode(rgb: vec3<f32>, surface_is_srgb: bool) -> vec3<f32> {
    if surface_is_srgb {
        return vec3<f32>(
            srgb_to_linear_chan(rgb.r),
            srgb_to_linear_chan(rgb.g),
            srgb_to_linear_chan(rgb.b),
        );
    }
    return rgb;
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
        // BT.2020 NCL (Kr = 0.2627, Kb = 0.0593)
        let r = y + 1.4746 * cr;
        let g = y - 0.164553 * cb - 0.571353 * cr;
        let b = y + 1.8814 * cb;
        enc = clamp(vec3<f32>(r, g, b), vec3<f32>(0.0), vec3<f32>(1.0));
    } else {
        // BT.709 (Kr = 0.2126, Kb = 0.0722)
        let r = y + 1.5748 * cr;
        let g = y - 0.187324 * cb - 0.468124 * cr;
        let b = y + 1.8556 * cb;
        enc = clamp(vec3<f32>(r, g, b), vec3<f32>(0.0), vec3<f32>(1.0));
    }

    if source_color == 0u {
        return vec3<f32>(
            linear_to_srgb_chan(bt709_to_linear_chan(enc.r)),
            linear_to_srgb_chan(bt709_to_linear_chan(enc.g)),
            linear_to_srgb_chan(bt709_to_linear_chan(enc.b)),
        );
    }

    // Decode transfer curve into linear scene light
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

    // Convert primaries to linear Rec.709
    var c: vec3<f32>;
    if source_color == 4u {
        // Apple Wide Gamut -> Rec.709
        c = vec3<f32>(
            1.5646848 * lin_src.r - 0.4530764 * lin_src.g - 0.1116084 * lin_src.b,
            -0.2587091 * lin_src.r + 1.2414842 * lin_src.g + 0.0172249 * lin_src.b,
            -0.0091202 * lin_src.r - 0.1160472 * lin_src.g + 1.1251674 * lin_src.b,
        );
    } else {
        // Rec.2020 -> Rec.709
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
        c = roll_off(c, 0.90);
    }

    return vec3<f32>(
        linear_to_srgb_chan(c.r),
        linear_to_srgb_chan(c.g),
        linear_to_srgb_chan(c.b),
    );
}

fn rotate_uv(uv: vec2<f32>, rot_steps: u32) -> vec2<f32> {
    if rot_steps == 1u {
        // 90° CW display -> sample (v, 1 - u)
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

fn sample_layer0(vp_uv: vec2<f32>) -> vec4<f32> {
    let mode = u.layer0.flags.x;
    if mode < 0.5 {
        return vec4<f32>(0.0);
    }
    let r = u.layer0.rect;
    if vp_uv.x < r.x || vp_uv.y < r.y || vp_uv.x > (r.x + r.z) || vp_uv.y > (r.y + r.w) {
        return vec4<f32>(0.0);
    }
    if mode > 1.5 {
        return vec4<f32>(u.layer0.solid_color.rgb, clamp(u.layer0.flags.w * u.layer0.solid_color.a, 0.0, 1.0));
    }
    let raw_uv = (vp_uv - r.xy) / max(r.zw, vec2<f32>(1e-5));
    let luv = rotate_uv(raw_uv, u32(u.layer0.color_rot.y + 0.5));
    let y_val = textureSampleLevel(l0_y, lin_sampler, luv, 0.0).r;
    var u_val: f32;
    var v_val: f32;
    if u.layer0.flags.y > 0.5 {
        let uv_pair = textureSampleLevel(l0_uv, lin_sampler, luv, 0.0).rg;
        u_val = uv_pair.r;
        v_val = uv_pair.g;
    } else {
        u_val = textureSampleLevel(l0_u, lin_sampler, luv, 0.0).r;
        v_val = textureSampleLevel(l0_v, lin_sampler, luv, 0.0).r;
    }
    let rgb = yuv_to_srgb(
        y_val,
        u_val,
        v_val,
        u.layer0.flags.z > 0.5,
        u.layer0.color_rot.z > 0.5,
        u32(u.layer0.color_rot.x + 0.5),
    );
    return vec4<f32>(rgb, clamp(u.layer0.flags.w, 0.0, 1.0));
}

fn sample_layer1(vp_uv: vec2<f32>) -> vec4<f32> {
    let mode = u.layer1.flags.x;
    if mode < 0.5 {
        return vec4<f32>(0.0);
    }
    let r = u.layer1.rect;
    if vp_uv.x < r.x || vp_uv.y < r.y || vp_uv.x > (r.x + r.z) || vp_uv.y > (r.y + r.w) {
        return vec4<f32>(0.0);
    }
    if mode > 1.5 {
        return vec4<f32>(u.layer1.solid_color.rgb, clamp(u.layer1.flags.w * u.layer1.solid_color.a, 0.0, 1.0));
    }
    let raw_uv = (vp_uv - r.xy) / max(r.zw, vec2<f32>(1e-5));
    let luv = rotate_uv(raw_uv, u32(u.layer1.color_rot.y + 0.5));
    let y_val = textureSampleLevel(l1_y, lin_sampler, luv, 0.0).r;
    var u_val: f32;
    var v_val: f32;
    if u.layer1.flags.y > 0.5 {
        let uv_pair = textureSampleLevel(l1_uv, lin_sampler, luv, 0.0).rg;
        u_val = uv_pair.r;
        v_val = uv_pair.g;
    } else {
        u_val = textureSampleLevel(l1_u, lin_sampler, luv, 0.0).r;
        v_val = textureSampleLevel(l1_v, lin_sampler, luv, 0.0).r;
    }
    let rgb = yuv_to_srgb(
        y_val,
        u_val,
        v_val,
        u.layer1.flags.z > 0.5,
        u.layer1.color_rot.z > 0.5,
        u32(u.layer1.color_rot.x + 0.5),
    );
    return vec4<f32>(rgb, clamp(u.layer1.flags.w, 0.0, 1.0));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let surface_is_srgb = u.bg_and_mode.w > 0.5;
    let vp = u.viewport;
    if in.uv.x < vp.x || in.uv.y < vp.y || in.uv.x > (vp.x + vp.z) || in.uv.y > (vp.y + vp.w) {
        let bg = maybe_srgb_encode(u.bg_and_mode.rgb, surface_is_srgb);
        return vec4<f32>(bg, 1.0);
    }

    let vp_uv = (in.uv - vp.xy) / max(vp.zw, vec2<f32>(1e-5));
    var col = vec3<f32>(0.0, 0.0, 0.0);

    let c0 = sample_layer0(vp_uv);
    col = mix(col, c0.rgb, c0.a);

    let c1 = sample_layer1(vp_uv);
    col = mix(col, c1.rgb, c1.a);

    let out_rgb = maybe_srgb_encode(col, surface_is_srgb);
    return vec4<f32>(out_rgb, 1.0);
}
