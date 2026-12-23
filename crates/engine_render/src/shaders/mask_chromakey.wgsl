// Kadr Studio — Parametric SDF Masks (Linear, Mirror, Radial, Rect, Heart, Star) +
// YCbCr Chroma Key (intensity, smooth, spill suppression) + Auto Cutout alpha mask.

struct MaskChromaUniform {
    // (mask_type, invert, feather, corner_radius)
    mask_meta: vec4<f32>,
    // (center_x, center_y, scale_x, scale_y)
    mask_rect: vec4<f32>,
    // (cos_rot, sin_rot, cutout_inv_w, cutout_inv_h)
    mask_rot: vec4<f32>,
    // (key_r_srgb, key_g_srgb, key_b_srgb, chroma_enabled)
    chroma_color: vec4<f32>,
    // (intensity, smooth, spill, _pad)
    chroma_params: vec4<f32>,
    // (cutout_enabled, cutout_feather, cutout_expand, cutout_invert)
    cutout_params: vec4<f32>,
};

@group(0) @binding(0) var tex_src: texture_2d<f32>;
@group(0) @binding(1) var tex_cutout: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var<uniform> params: MaskChromaUniform;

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

fn linear_to_srgb_ch(c: f32) -> f32 {
    let x = clamp(c, 0.0, 1.0);
    if (x <= 0.0031308) {
        return x * 12.92;
    }
    return 1.055 * pow(x, 1.0 / 2.4) - 0.055;
}

fn srgb_to_linear_ch(c: f32) -> f32 {
    let x = clamp(c, 0.0, 1.0);
    if (x <= 0.04045) {
        return x / 12.92;
    }
    return pow((x + 0.055) / 1.055, 2.4);
}

fn rgb_to_ycbcr(rgb: vec3<f32>) -> vec3<f32> {
    let y = 0.2126 * rgb.r + 0.7152 * rgb.g + 0.0722 * rgb.b;
    let cb = (rgb.b - y) / 1.8556;
    let cr = (rgb.r - y) / 1.5748;
    return vec3<f32>(y, cb, cr);
}

fn sdf_rounded_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let cr = min(r, min(b.x, b.y));
    let q = abs(p) - b + vec2<f32>(cr);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - cr;
}

fn sdf_heart(p_in: vec2<f32>) -> f32 {
    var p = vec2<f32>(abs(p_in.x), -p_in.y + 0.5);
    if (p.y + p.x > 1.0) {
        let d = p - vec2<f32>(0.25, 0.75);
        return sqrt(max(dot(d, d), 0.0)) - sqrt(2.0) * 0.25;
    }
    let a = p - vec2<f32>(0.0, 1.0);
    let m = 0.5 * max(p.x + p.y, 0.0);
    let b = p - vec2<f32>(m, m);
    let dist_sq = min(dot(a, a), dot(b, b));
    return sqrt(max(dist_sq, 0.0)) * sign(p.x - p.y);
}

fn sdf_star5(p_in: vec2<f32>, r: f32, rf: f32) -> f32 {
    let k1 = vec2<f32>(0.80901699, -0.58778525);
    let k2 = vec2<f32>(-k1.x, k1.y);
    var p = vec2<f32>(abs(p_in.x), -p_in.y);
    p = p - 2.0 * max(dot(k1, p), 0.0) * k1;
    p = p - 2.0 * max(dot(k2, p), 0.0) * k2;
    p.x = abs(p.x);
    p.y = p.y - r;
    let ba = rf * vec2<f32>(-k1.y, k1.x) - vec2<f32>(0.0, 1.0);
    let h = clamp(dot(p, ba) / max(dot(ba, ba), 1e-6), 0.0, r);
    return length(p - ba * h) * sign(p.y * ba.x - p.x * ba.y);
}

fn eval_mask_sdf(uv: vec2<f32>) -> f32 {
    let m_type = u32(round(params.mask_meta.x));
    if (m_type == 0u) {
        return -1.0;
    }
    let d = uv - params.mask_rect.xy;
    let c = params.mask_rot.x;
    let s = params.mask_rot.y;
    let rot = vec2<f32>(c * d.x + s * d.y, -s * d.x + c * d.y);
    let half_sz = max(params.mask_rect.zw, vec2<f32>(1e-4));

    switch (m_type) {
        case 1u: {
            // Linear half-plane
            return rot.y;
        }
        case 2u: {
            // Mirror band
            return abs(rot.y) - half_sz.y;
        }
        case 3u: {
            // Radial ellipse
            return (length(rot / half_sz) - 1.0) * min(half_sz.x, half_sz.y);
        }
        case 4u: {
            // Rounded rectangle
            return sdf_rounded_box(rot, half_sz, params.mask_meta.w);
        }
        case 5u: {
            // Heart
            let scale = min(half_sz.x, half_sz.y);
            return sdf_heart(rot / max(scale, 1e-4)) * scale;
        }
        case 6u: {
            // 5-point star
            let scale = min(half_sz.x, half_sz.y);
            return sdf_star5(rot / max(scale, 1e-4), 0.85, 0.45) * scale;
        }
        default: {
            return -1.0;
        }
    }
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    var col = textureSampleLevel(tex_src, samp, in.uv, 0.0);

    // 1. SDF Mask alpha
    let m_type = u32(round(params.mask_meta.x));
    if (m_type != 0u) {
        let dist = eval_mask_sdf(in.uv);
        let feather = max(params.mask_meta.z, 1e-4);
        var mask_a = 1.0 - smoothstep(-feather, feather, dist);
        if (params.mask_meta.y > 0.5) {
            mask_a = 1.0 - mask_a;
        }
        col.a = col.a * mask_a;
    }

    // 2. YCbCr Chroma Key + spill suppression
    if (params.chroma_color.w > 0.5) {
        let srgb = vec3<f32>(
            linear_to_srgb_ch(col.r),
            linear_to_srgb_ch(col.g),
            linear_to_srgb_ch(col.b),
        );
        let px_yc = rgb_to_ycbcr(srgb);
        let key_yc = rgb_to_ycbcr(params.chroma_color.rgb);
        let dist = length(px_yc.yz - key_yc.yz);
        let thresh = max(params.chroma_params.x, 0.001) * 0.65;
        let sm = max(params.chroma_params.y, 0.001) * 0.35;
        let key_alpha = smoothstep(thresh, thresh + sm, dist);
        col.a = col.a * key_alpha;

        // Spill suppression along key chroma direction.
        let spill = params.chroma_params.z;
        if (spill > 1e-4) {
            let spill_factor = (1.0 - smoothstep(thresh, thresh + sm * 2.5, dist)) * spill;
            let luma = 0.2126 * srgb.r + 0.7152 * srgb.g + 0.0722 * srgb.b;
            let despilled = mix(srgb, vec3<f32>(luma), clamp(spill_factor, 0.0, 1.0));
            col.r = srgb_to_linear_ch(despilled.r);
            col.g = srgb_to_linear_ch(despilled.g);
            col.b = srgb_to_linear_ch(despilled.b);
        }
    }

    // 3. Auto Cutout alpha mask (5-tap expand/contract + feather ramp + invert)
    if (params.cutout_params.x > 0.5) {
        let feather = clamp(params.cutout_params.y, 0.0, 1.0);
        let expand = clamp(params.cutout_params.z, -1.0, 1.0);
        let inv_w = select(1.0 / 512.0, params.mask_rot.z, params.mask_rot.z > 1e-6);
        let inv_h = select(1.0 / 512.0, params.mask_rot.w, params.mask_rot.w > 1e-6);
        let rad = vec2<f32>(inv_w, inv_h) * (1.0 + abs(expand) * 4.0);

        let c = textureSampleLevel(tex_cutout, samp, clamp(in.uv, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).r;
        let n0 = textureSampleLevel(tex_cutout, samp, clamp(in.uv + vec2<f32>(rad.x, 0.0), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).r;
        let n1 = textureSampleLevel(tex_cutout, samp, clamp(in.uv - vec2<f32>(rad.x, 0.0), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).r;
        let n2 = textureSampleLevel(tex_cutout, samp, clamp(in.uv + vec2<f32>(0.0, rad.y), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).r;
        let n3 = textureSampleLevel(tex_cutout, samp, clamp(in.uv - vec2<f32>(0.0, rad.y), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).r;

        let dilated = max(c, max(max(n0, n1), max(n2, n3)));
        let eroded = min(c, min(min(n0, n1), min(n2, n3)));
        let morph = select(eroded, dilated, expand >= 0.0);
        var cut_a = mix(c, morph, clamp(abs(expand) * 1.25, 0.0, 1.0));

        if (feather > 1e-4) {
            let avg = (c * 2.0 + n0 + n1 + n2 + n3) / 6.0;
            cut_a = mix(cut_a, avg, feather);
            let center_t = clamp(0.5 - expand * 0.25, 0.05, 0.95);
            let half_w = max(feather * 0.45, 0.001);
            cut_a = smoothstep(center_t - half_w, center_t + half_w, cut_a);
        } else if (abs(expand) > 1e-4) {
            let edge = clamp(0.5 - expand * 0.25, 0.05, 0.95);
            cut_a = smoothstep(edge - 0.04, edge + 0.04, cut_a);
        }

        if (params.cutout_params.w > 0.5) {
            cut_a = 1.0 - cut_a;
        }
        col.a = col.a * clamp(cut_a, 0.0, 1.0);
    }

    return col;
}
