// Kadr Studio — Alpha compositing shader for rasterized text & stickers with opacity & drop shadow.

struct TextOverlayUniform {
    // (opacity, shadow_enabled, shadow_offset_u, shadow_offset_v)
    params0: vec4<f32>,
    // Linear RGBA shadow color
    shadow_color: vec4<f32>,
};

@group(0) @binding(0) var tex_base: texture_2d<f32>;
@group(0) @binding(1) var tex_overlay: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var<uniform> params: TextOverlayUniform;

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

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    var dst = textureSampleLevel(tex_base, samp, in.uv, 0.0);
    let opacity = clamp(params.params0.x, 0.0, 1.0);

    // Optional soft drop shadow under the overlay.
    if (params.params0.y > 0.5) {
        let sh_uv = in.uv - params.params0.zw;
        if (sh_uv.x >= 0.0 && sh_uv.x <= 1.0 && sh_uv.y >= 0.0 && sh_uv.y <= 1.0) {
            let sh_a = textureSampleLevel(tex_overlay, samp, sh_uv, 0.0).a
                * params.shadow_color.a
                * opacity;
            dst = vec4<f32>(
                mix(dst.rgb, params.shadow_color.rgb, clamp(sh_a, 0.0, 1.0)),
                sh_a + dst.a * (1.0 - sh_a),
            );
        }
    }

    let fg = textureSampleLevel(tex_overlay, samp, in.uv, 0.0);
    let fg_a = clamp(fg.a * opacity, 0.0, 1.0);
    let out_rgb = mix(dst.rgb, fg.rgb, fg_a);
    let out_a = fg_a + dst.a * (1.0 - fg_a);
    return vec4<f32>(out_rgb, out_a);
}
