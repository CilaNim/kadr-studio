// Kadr Studio — TRS transform, rotate, mirror, flip, crop, aspect fit & canvas background shader.

struct TransformUniform {
    // Inverse 2x2 matrix (m00, m01, m10, m11)
    inv_mat: vec4<f32>,
    // (translate_x, translate_y, mirror_sign_x, flip_sign_y)
    translate_flags: vec4<f32>,
    // (crop_left, crop_top, crop_right, crop_bottom)
    crop: vec4<f32>,
    // (src_aspect, dst_aspect, opacity, bg_mode: 0=solid, 1=gradient, 2=blur)
    aspect_meta: vec4<f32>,
    bg_color_a: vec4<f32>,
    bg_color_b: vec4<f32>,
};

@group(0) @binding(0) var tex_src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> params: TransformUniform;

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

fn sample_blurred_bg(uv: vec2<f32>) -> vec4<f32> {
    let step_uv = vec2<f32>(0.012, 0.012);
    var acc = vec4<f32>(0.0);
    for (var dy: i32 = -2; dy <= 2; dy = dy + 1) {
        for (var dx: i32 = -2; dx <= 2; dx = dx + 1) {
            let offset = vec2<f32>(f32(dx), f32(dy)) * step_uv;
            acc = acc + textureSampleLevel(tex_src, samp, clamp(uv + offset, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0);
        }
    }
    return vec4<f32>(acc.rgb / 25.0, 1.0);
}

fn compute_bg(uv: vec2<f32>) -> vec4<f32> {
    let bg_mode = i32(round(params.aspect_meta.w));
    if (bg_mode == 1) {
        return mix(params.bg_color_a, params.bg_color_b, clamp(uv.y, 0.0, 1.0));
    }
    if (bg_mode == 2) {
        return sample_blurred_bg(uv);
    }
    return params.bg_color_a;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let bg = compute_bg(in.uv);
    let dst_aspect = max(params.aspect_meta.y, 1e-4);
    let centered = in.uv - vec2<f32>(0.5, 0.5) - params.translate_flags.xy;
    let aspect_pt = vec2<f32>(centered.x * dst_aspect, centered.y);

    let local = vec2<f32>(
        params.inv_mat.x * aspect_pt.x + params.inv_mat.y * aspect_pt.y,
        params.inv_mat.z * aspect_pt.x + params.inv_mat.w * aspect_pt.y,
    );

    let src_aspect = max(params.aspect_meta.x, 1e-4);
    var src_uv = vec2<f32>(local.x / src_aspect, local.y);
    src_uv.x = src_uv.x * params.translate_flags.z;
    src_uv.y = src_uv.y * params.translate_flags.w;
    src_uv = src_uv + vec2<f32>(0.5, 0.5);

    if (src_uv.x < params.crop.x || src_uv.x > params.crop.z || src_uv.y < params.crop.y || src_uv.y > params.crop.w) {
        return bg;
    }

    let span = max(params.crop.zw - params.crop.xy, vec2<f32>(1e-4));
    let remapped = (src_uv - params.crop.xy) / span;
    if (remapped.x < 0.0 || remapped.x > 1.0 || remapped.y < 0.0 || remapped.y > 1.0) {
        return bg;
    }

    let fg = textureSampleLevel(tex_src, samp, remapped, 0.0);
    let alpha = clamp(fg.a * params.aspect_meta.z, 0.0, 1.0);
    return vec4<f32>(mix(bg.rgb, fg.rgb, alpha), max(bg.a, alpha));
}
