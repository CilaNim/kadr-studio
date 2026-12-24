// Kadr Studio — Unified Color Grade pass:
// Bradford WB + Exposure + S-curve Contrast + Highlights/Shadows + Brightness +
// Saturation/Vibrance (skin-protected) + 1D RGBA16F Curves LUT + 8-ch smoothstep HSL +
// 3D .cube LUT trilinear lookup + Fade + Vignette + deterministic Film Grain + bypass.

struct ColorGradeUniform {
    // (exposure, contrast, brightness, saturation)
    adjust0: vec4<f32>,
    // (vibrance, temperature, tint, highlights)
    adjust1: vec4<f32>,
    // (shadows, fade, vignette, grain)
    adjust2: vec4<f32>,
    // (lut_intensity, lut_enabled, bypass, frame_index)
    flags: vec4<f32>,
    // (curves_enabled, hsl_enabled, lut_size, aspect_ratio)
    flags2: vec4<f32>,
    // 8 channels packed as 2 vec4s each
    hsl_hue: array<vec4<f32>, 2>,
    hsl_sat: array<vec4<f32>, 2>,
    hsl_lum: array<vec4<f32>, 2>,
};

@group(0) @binding(0) var tex_src: texture_2d<f32>;
@group(0) @binding(1) var tex_curves: texture_2d<f32>;
@group(0) @binding(2) var tex_lut3d: texture_3d<f32>;
@group(0) @binding(3) var samp: sampler;
@group(0) @binding(4) var<uniform> params: ColorGradeUniform;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    let x = f32((idx << 1u) & 2u);
    let y = f32(idx & 2u);
    var out: VsOut;
    out.uv = vec2<f32>(x, 1.0 - y);
    out.pos = vec4<f32>(x * 2.0 - 1.0, y * 2.0 - 1.0, 0.0, 1.0);
    return out;
}

fn srgb_to_linear_ch(c: f32) -> f32 {
    let x = clamp(c, 0.0, 1.0);
    if (x <= 0.04045) {
        return x / 12.92;
    }
    return pow((x + 0.055) / 1.055, 2.4);
}

fn linear_to_srgb_ch(c: f32) -> f32 {
    let x = clamp(c, 0.0, 1.0);
    if (x <= 0.0031308) {
        return x * 12.92;
    }
    return 1.055 * pow(x, 1.0 / 2.4) - 0.055;
}

fn rec709_luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn hue_distance_deg(a: f32, b: f32) -> f32 {
    var d = (a - b) - 360.0 * floor((a - b + 180.0) / 360.0);
    if (d > 180.0) {
        d = d - 360.0;
    }
    if (d < -180.0) {
        d = d + 360.0;
    }
    return d;
}

fn rgb_to_hsl(rgb: vec3<f32>) -> vec3<f32> {
    let r = clamp(rgb.r, 0.0, 1.0);
    let g = clamp(rgb.g, 0.0, 1.0);
    let b = clamp(rgb.b, 0.0, 1.0);
    let max_c = max(max(r, g), b);
    let min_c = min(min(r, g), b);
    let l = 0.5 * (max_c + min_c);
    let d = max_c - min_c;
    if (d < 1e-6) {
        return vec3<f32>(0.0, 0.0, l);
    }
    var s: f32;
    if (l > 0.5) {
        s = d / max(2.0 - max_c - min_c, 1e-6);
    } else {
        s = d / max(max_c + min_c, 1e-6);
    }
    var h: f32;
    if (abs(max_c - r) < 1e-6) {
        var seg = (g - b) / d;
        if (g < b) {
            seg = seg + 6.0;
        }
        h = seg * 60.0;
    } else if (abs(max_c - g) < 1e-6) {
        h = ((b - r) / d + 2.0) * 60.0;
    } else {
        h = ((r - g) / d + 4.0) * 60.0;
    }
    h = h - 360.0 * floor(h / 360.0);
    return vec3<f32>(h, clamp(s, 0.0, 1.0), clamp(l, 0.0, 1.0));
}

fn hue_to_rgb(p: f32, q: f32, t_in: f32) -> f32 {
    var t = t_in;
    if (t < 0.0) {
        t = t + 1.0;
    }
    if (t > 1.0) {
        t = t - 1.0;
    }
    if (t < 1.0 / 6.0) {
        return p + (q - p) * 6.0 * t;
    }
    if (t < 0.5) {
        return q;
    }
    if (t < 2.0 / 3.0) {
        return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
    }
    return p;
}

fn hsl_to_rgb(hsl: vec3<f32>) -> vec3<f32> {
    let h = (hsl.x - 360.0 * floor(hsl.x / 360.0)) / 360.0;
    let s = clamp(hsl.y, 0.0, 1.0);
    let l = clamp(hsl.z, 0.0, 1.0);
    if (s < 1e-6) {
        return vec3<f32>(l);
    }
    var q: f32;
    if (l < 0.5) {
        q = l * (1.0 + s);
    } else {
        q = l + s - l * s;
    }
    let p = 2.0 * l - q;
    return vec3<f32>(
        hue_to_rgb(p, q, h + 1.0 / 3.0),
        hue_to_rgb(p, q, h),
        hue_to_rgb(p, q, h - 1.0 / 3.0),
    );
}

fn get_ch(arr: array<vec4<f32>, 2>, i: u32) -> f32 {
    let v = select(arr[0u], arr[1u], (i >> 2u) != 0u);
    switch (i & 3u) {
        case 0u: { return v.x; }
        case 1u: { return v.y; }
        case 2u: { return v.z; }
        default: { return v.w; }
    }
}

fn apply_bradford_wb(rgb: vec3<f32>, temperature: f32, tint: f32) -> vec3<f32> {
    let l = 0.3139902 * rgb.r + 0.6395129 * rgb.g + 0.0464976 * rgb.b;
    let m = 0.1553724 * rgb.r + 0.7578945 * rgb.g + 0.0867014 * rgb.b;
    let s = 0.0177524 * rgb.r + 0.1094421 * rgb.g + 0.8725692 * rgb.b;

    let l2 = l * max(1.0 + temperature * 0.24 + tint * 0.08, 0.2);
    let m2 = m * max(1.0 - tint * 0.16, 0.2);
    let s2 = s * max(1.0 - temperature * 0.32 + tint * 0.08, 0.2);

    return vec3<f32>(
        max(5.4722121 * l2 - 4.6419601 * m2 + 0.1696371 * s2, 0.0),
        max(-1.1252419 * l2 + 2.2931709 * m2 - 0.1678952 * s2, 0.0),
        max(0.0298016 * l2 - 0.1931807 * m2 + 1.1636479 * s2, 0.0),
    );
}

fn apply_hsl_8ch(srgb: vec3<f32>) -> vec3<f32> {
    var centers = array<f32, 8>(0.0, 30.0, 60.0, 120.0, 180.0, 240.0, 275.0, 320.0);
    let hsl = rgb_to_hsl(srgb);
    let sat_mask = smoothstep(0.0, 0.12, hsl.y);

    var dh = 0.0;
    var ds = 0.0;
    var dl = 0.0;
    for (var i: u32 = 0u; i < 8u; i = i + 1u) {
        let prev = centers[(i + 7u) % 8u];
        let curr = centers[i];
        let next = centers[(i + 1u) % 8u];
        let span_l = max(abs(hue_distance_deg(curr, prev)), 25.0);
        let span_r = max(abs(hue_distance_deg(next, curr)), 25.0);
        let d = hue_distance_deg(hsl.x, curr);
        var w: f32;
        if (d <= 0.0) {
            w = 1.0 - smoothstep(0.0, span_l, -d);
        } else {
            w = 1.0 - smoothstep(0.0, span_r, d);
        }
        dh = dh + w * get_ch(params.hsl_hue, i) * 30.0;
        ds = ds + w * get_ch(params.hsl_sat, i);
        dl = dl + w * get_ch(params.hsl_lum, i);
    }

    let h_out = hsl.x + dh * sat_mask;
    let s_out = clamp(hsl.y * (1.0 + ds * sat_mask), 0.0, 1.0);
    let l_delta = dl * sat_mask * 0.35;
    var l_out: f32;
    if (l_delta >= 0.0) {
        l_out = hsl.z + (1.0 - hsl.z) * l_delta;
    } else {
        l_out = hsl.z * (1.0 + l_delta);
    }
    return hsl_to_rgb(vec3<f32>(h_out, s_out, clamp(l_out, 0.0, 1.0)));
}

fn grain_noise(px: vec2<u32>, frame_idx: u32) -> f32 {
    var n = px.x * 0x9e3779b9u + px.y * 0x85ebca6bu + frame_idx * 0xc2b2ae35u;
    n = n ^ (n >> 16u);
    n = n * 0x7feb352du;
    n = n ^ (n >> 15u);
    n = n * 0x846ca68bu;
    n = n ^ (n >> 16u);
    return (f32(n) / 4294967295.0) * 2.0 - 1.0;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let base = textureSampleLevel(tex_src, samp, in.uv, 0.0);
    if (params.flags.z > 0.5) {
        return base;
    }

    var rgb = max(base.rgb, vec3<f32>(0.0));

    // 1. Bradford white balance
    let temp = params.adjust1.y;
    let tint = params.adjust1.z;
    if (abs(temp) > 1e-6 || abs(tint) > 1e-6) {
        rgb = apply_bradford_wb(rgb, temp, tint);
    }

    // 2. Exposure (EV)
    if (abs(params.adjust0.x) > 1e-6) {
        rgb = rgb * exp2(clamp(params.adjust0.x, -3.0, 3.0));
    }

    // 3. S-curve Contrast around 0.18 middle grey
    if (abs(params.adjust0.y) > 1e-6) {
        let k = max(1.0 + clamp(params.adjust0.y, -0.99, 1.0) * 1.1, 0.15);
        rgb = clamp(0.18 * pow(max(rgb / 0.18, vec3<f32>(1e-6)), vec3<f32>(k)), vec3<f32>(0.0), vec3<f32>(4.0));
    }

    // 4. Highlights & Shadows (Rec.709 linear luma)
    let highs = params.adjust1.w;
    let shads = params.adjust2.x;
    if (abs(highs) > 1e-6 || abs(shads) > 1e-6) {
        let l = rec709_luma(rgb);
        let sh_w = 1.0 - smoothstep(0.0, 0.55, l);
        let hi_w = smoothstep(0.45, 1.0, l);
        rgb = rgb * max(1.0 + shads * 0.55 * sh_w + highs * 0.55 * hi_w, 0.1);
    }

    // 5. Brightness midtone gamma
    if (abs(params.adjust0.z) > 1e-6) {
        let gamma = exp2(-clamp(params.adjust0.z, -1.0, 1.0) * 0.75);
        rgb = pow(max(rgb, vec3<f32>(0.0)), vec3<f32>(gamma));
    }

    // 6. Saturation & skin-tone-protected Vibrance
    let srgb_skin = vec3<f32>(
        linear_to_srgb_ch(rgb.r),
        linear_to_srgb_ch(rgb.g),
        linear_to_srgb_ch(rgb.b),
    );
    if (abs(params.adjust0.w) > 1e-6) {
        let l = rec709_luma(rgb);
        rgb = max(mix(vec3<f32>(l), rgb, max(1.0 + params.adjust0.w, 0.0)), vec3<f32>(0.0));
    }
    if (abs(params.adjust1.x) > 1e-6) {
        let max_c = max(max(rgb.r, rgb.g), rgb.b);
        let min_c = min(min(rgb.r, rgb.g), rgb.b);
        let chroma = clamp(max_c - min_c, 0.0, 1.0);
        let skin_hsl = rgb_to_hsl(srgb_skin);
        let hue_w = 1.0 - smoothstep(12.0, 42.0, abs(hue_distance_deg(skin_hsl.x, 25.0)));
        let sat_w = smoothstep(0.10, 0.28, skin_hsl.y) * (1.0 - smoothstep(0.68, 0.90, skin_hsl.y));
        let lum_w = smoothstep(0.12, 0.28, skin_hsl.z) * (1.0 - smoothstep(0.82, 0.96, skin_hsl.z));
        let protect = 1.0 - clamp(hue_w * sat_w * lum_w, 0.0, 1.0) * 0.75;
        let vib = params.adjust1.x * (1.0 - chroma) * protect;
        let l2 = rec709_luma(rgb);
        rgb = max(mix(vec3<f32>(l2), rgb, 1.0 + vib), vec3<f32>(0.0));
    }

    // 7. sRGB perceptual Curves, HSL & 3D LUT
    var srgb = vec3<f32>(
        linear_to_srgb_ch(rgb.r),
        linear_to_srgb_ch(rgb.g),
        linear_to_srgb_ch(rgb.b),
    );

    if (params.flags2.x > 0.5) {
        let mr = textureSampleLevel(tex_curves, samp, vec2<f32>(srgb.r, 0.5), 0.0).r;
        let mg = textureSampleLevel(tex_curves, samp, vec2<f32>(srgb.g, 0.5), 0.0).r;
        let mb = textureSampleLevel(tex_curves, samp, vec2<f32>(srgb.b, 0.5), 0.0).r;
        srgb.r = textureSampleLevel(tex_curves, samp, vec2<f32>(mr, 0.5), 0.0).g;
        srgb.g = textureSampleLevel(tex_curves, samp, vec2<f32>(mg, 0.5), 0.0).b;
        srgb.b = textureSampleLevel(tex_curves, samp, vec2<f32>(mb, 0.5), 0.0).a;
    }

    if (params.flags2.y > 0.5) {
        srgb = apply_hsl_8ch(srgb);
    }

    if (params.flags.y > 0.5 && params.flags.x > 1e-6) {
        let lut_sz = max(params.flags2.z, 2.0);
        let scale = (lut_sz - 1.0) / lut_sz;
        let offset = 0.5 / lut_sz;
        let lut_coord = clamp(srgb, vec3<f32>(0.0), vec3<f32>(1.0)) * scale + vec3<f32>(offset);
        let lut_col = textureSampleLevel(tex_lut3d, samp, lut_coord, 0.0).rgb;
        srgb = mix(srgb, lut_col, clamp(params.flags.x, 0.0, 1.0));
    }

    // 8. Fade black lift
    let fade = params.adjust2.y;
    if (fade > 1e-6) {
        let lift = clamp(fade, 0.0, 1.0) * 0.22;
        srgb = vec3<f32>(lift) + srgb * (1.0 - lift * 0.75);
    }

    var out_rgb = vec3<f32>(
        srgb_to_linear_ch(srgb.r),
        srgb_to_linear_ch(srgb.g),
        srgb_to_linear_ch(srgb.b),
    );

    // 9. Aspect-ratio-aware elliptical vignette
    let vig_amt = params.adjust2.z;
    if (abs(vig_amt) > 1e-6) {
        let aspect = max(params.flags2.w, 0.25);
        let dv = in.uv - vec2<f32>(0.5);
        let scaled = vec2<f32>(dv.x * aspect, dv.y);
        let norm = max(0.5 * sqrt(aspect * aspect + 1.0), 1e-4);
        let d = length(scaled) / norm;
        let vig = smoothstep(0.35, 1.05, d);
        out_rgb = out_rgb * clamp(1.0 - vig_amt * 0.85 * vig, 0.0, 2.0);
    }

    // 10. Deterministic midtone-blended frame-seeded Film Grain
    let grain = params.adjust2.w;
    if (grain > 1e-6) {
        let mid_w = clamp(1.0 - abs(2.0 * rec709_luma(out_rgb) - 1.0), 0.15, 1.0);
        let n = grain_noise(vec2<u32>(u32(in.pos.x), u32(in.pos.y)), u32(params.flags.w));
        out_rgb = out_rgb + vec3<f32>(n * grain * 0.06 * mid_w);
    }

    out_rgb = clamp(out_rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(out_rgb, base.a);
}
