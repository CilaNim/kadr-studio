// Kadr Studio — YUV (NV12 / I420) BT.709 / BT.601 -> Linear RGB shader.

struct YuvUniform {
    // 0 = NV12 (UV interleaved in plane_u.rg), 1 = I420 (plane_u.r, plane_v.r)
    fmt: u32,
    // 0 = BT.709, 1 = BT.601
    color_space: u32,
    // 0 = limited range (16..235 / 16..240), 1 = full range (0..255)
    full_range: u32,
    _pad: u32,
};

@group(0) @binding(0) var tex_y: texture_2d<f32>;
@group(0) @binding(1) var tex_u: texture_2d<f32>;
@group(0) @binding(2) var tex_v: texture_2d<f32>;
@group(0) @binding(3) var samp: sampler;
@group(0) @binding(4) var<uniform> params: YuvUniform;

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

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let y_raw = textureSampleLevel(tex_y, samp, in.uv, 0.0).r;
    var u_raw: f32;
    var v_raw: f32;
    if (params.fmt == 0u) {
        let uv_samp = textureSampleLevel(tex_u, samp, in.uv, 0.0).rg;
        u_raw = uv_samp.x;
        v_raw = uv_samp.y;
    } else {
        u_raw = textureSampleLevel(tex_u, samp, in.uv, 0.0).r;
        v_raw = textureSampleLevel(tex_v, samp, in.uv, 0.0).r;
    }

    var y_val: f32;
    var cb: f32;
    var cr: f32;
    if (params.full_range == 1u) {
        y_val = y_raw;
        cb = u_raw - 0.5;
        cr = v_raw - 0.5;
    } else {
        y_val = clamp((y_raw - 16.0 / 255.0) * (255.0 / 219.0), 0.0, 1.0);
        cb = (u_raw - 128.0 / 255.0) * (255.0 / 224.0);
        cr = (v_raw - 128.0 / 255.0) * (255.0 / 224.0);
    }

    var r: f32;
    var g: f32;
    var b: f32;
    if (params.color_space == 0u) {
        // BT.709
        r = y_val + 1.5748 * cr;
        g = y_val - 0.187324 * cb - 0.468124 * cr;
        b = y_val + 1.8556 * cb;
    } else {
        // BT.601
        r = y_val + 1.402 * cr;
        g = y_val - 0.344136 * cb - 0.714136 * cr;
        b = y_val + 1.772 * cb;
    }

    let lin = vec3<f32>(
        srgb_to_linear_ch(r),
        srgb_to_linear_ch(g),
        srgb_to_linear_ch(b),
    );
    return vec4<f32>(lin, 1.0);
}
