// Kadr Studio — 13 active Transitions + 11 Blend Modes compositor shader.

struct TransitionCompositeUniform {
    // (mode: 0=blend, 1=transition; blend_mode; transition_type; progress)
    params0: vec4<f32>,
    // (direction_rad, overlay_opacity, inv_width, inv_height)
    params1: vec4<f32>,
};

@group(0) @binding(0) var tex_a: texture_2d<f32>;
@group(0) @binding(1) var tex_b: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var<uniform> params: TransitionCompositeUniform;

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

fn sample_a(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(tex_a, samp, clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0);
}

fn sample_b(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(tex_b, samp, clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0);
}

fn blend_channel(base: f32, top: f32, mode: u32) -> f32 {
    let b = clamp(base, 0.0, 1.0);
    let t = clamp(top, 0.0, 1.0);
    switch (mode) {
        case 0u: { return t; } // Normal
        case 1u: { return min(b, t); } // Darken
        case 2u: { return b * t; } // Multiply
        case 3u: {
            if (t <= 1e-5) { return 0.0; }
            return 1.0 - min(1.0, (1.0 - b) / t);
        } // ColorBurn
        case 4u: { return max(b, t); } // Lighten
        case 5u: { return 1.0 - (1.0 - b) * (1.0 - t); } // Screen
        case 6u: {
            if (b < 0.5) { return 2.0 * b * t; }
            return 1.0 - 2.0 * (1.0 - b) * (1.0 - t);
        } // Overlay
        case 7u: {
            if (t < 0.5) {
                return 2.0 * b * t + b * b * (1.0 - 2.0 * t);
            }
            return sqrt(max(b, 0.0)) * (2.0 * t - 1.0) + 2.0 * b * (1.0 - t);
        } // SoftLight
        case 8u: {
            if (t < 0.5) { return 2.0 * b * t; }
            return 1.0 - 2.0 * (1.0 - b) * (1.0 - t);
        } // HardLight
        case 9u: { return abs(b - t); } // Difference
        case 10u: { return b + t - 2.0 * b * t; } // Exclusion
        default: { return t; }
    }
}

fn eval_blend(base: vec4<f32>, top: vec4<f32>, mode: u32, opacity: f32) -> vec4<f32> {
    let eff_a = clamp(top.a * opacity, 0.0, 1.0);
    let blended = vec3<f32>(
        blend_channel(base.r, top.r, mode),
        blend_channel(base.g, top.g, mode),
        blend_channel(base.b, top.b, mode),
    );
    let out_rgb = mix(base.rgb, blended, eff_a);
    let out_a = eff_a + base.a * (1.0 - eff_a);
    return vec4<f32>(out_rgb, out_a);
}

fn eval_transition(uv: vec2<f32>, t_type: u32, p_raw: f32, dir_rad: f32) -> vec4<f32> {
    let p = clamp(p_raw, 0.0, 1.0);
    let dir = vec2<f32>(cos(dir_rad), sin(dir_rad));
    let texel = params.params1.zw;

    switch (t_type) {
        case 1u: {
            // Dissolve
            return mix(sample_a(uv), sample_b(uv), p);
        }
        case 2u: {
            // BlackFade
            if (p < 0.5) {
                return vec4<f32>(sample_a(uv).rgb * (1.0 - p * 2.0), 1.0);
            }
            return vec4<f32>(sample_b(uv).rgb * ((p - 0.5) * 2.0), 1.0);
        }
        case 3u: {
            // WhiteFade
            if (p < 0.5) {
                return vec4<f32>(mix(sample_a(uv).rgb, vec3<f32>(1.0), p * 2.0), 1.0);
            }
            return vec4<f32>(mix(vec3<f32>(1.0), sample_b(uv).rgb, (p - 0.5) * 2.0), 1.0);
        }
        case 4u: {
            // ZoomIn
            let sa = 1.0 + p * 0.85;
            let sb = 0.55 + p * 0.45;
            let uv_a = (uv - vec2<f32>(0.5)) / sa + vec2<f32>(0.5);
            let uv_b = (uv - vec2<f32>(0.5)) / sb + vec2<f32>(0.5);
            return mix(sample_a(uv_a), sample_b(uv_b), smoothstep(0.2, 0.8, p));
        }
        case 5u: {
            // ZoomOut
            let sa = max(1.0 - p * 0.45, 0.1);
            let sb = 1.85 - p * 0.85;
            let uv_a = (uv - vec2<f32>(0.5)) / sa + vec2<f32>(0.5);
            let uv_b = (uv - vec2<f32>(0.5)) / sb + vec2<f32>(0.5);
            return mix(sample_a(uv_a), sample_b(uv_b), smoothstep(0.2, 0.8, p));
        }
        case 6u: {
            // Slide
            let uv_a = uv + dir * p;
            let uv_b = uv - dir * (1.0 - p);
            if (uv_b.x >= 0.0 && uv_b.x <= 1.0 && uv_b.y >= 0.0 && uv_b.y <= 1.0) {
                return sample_b(uv_b);
            }
            return sample_a(uv_a);
        }
        case 7u: {
            // Wipe
            let proj = dot(uv - vec2<f32>(0.5), dir) + 0.5;
            let edge = smoothstep(p - 0.04, p + 0.04, proj);
            return mix(sample_b(uv), sample_a(uv), edge);
        }
        case 8u: {
            // Blur dissolve
            let rad = sin(p * 3.14159265) * 8.0;
            var a_acc = vec3<f32>(0.0);
            var b_acc = vec3<f32>(0.0);
            for (var i: i32 = -2; i <= 2; i = i + 1) {
                let off = vec2<f32>(f32(i) * rad * texel.x, 0.0);
                a_acc = a_acc + sample_a(uv + off).rgb;
                b_acc = b_acc + sample_b(uv + off).rgb;
            }
            return vec4<f32>(mix(a_acc, b_acc, p) * 0.2, 1.0);
        }
        case 9u: {
            // Glitch: horizontal slice tearing + RGB split
            let amp = sin(p * 3.14159265) * 0.055;
            let band = floor(uv.y * 24.0);
            let wave = sin(band * 17.3 + p * 45.0) * amp;
            let src_uv = vec2<f32>(uv.x + wave, uv.y);
            let a = vec3<f32>(
                sample_a(src_uv + vec2<f32>(amp * 0.5, 0.0)).r,
                sample_a(src_uv).g,
                sample_a(src_uv - vec2<f32>(amp * 0.5, 0.0)).b,
            );
            let b = vec3<f32>(
                sample_b(src_uv - vec2<f32>(amp * 0.5, 0.0)).r,
                sample_b(src_uv).g,
                sample_b(src_uv + vec2<f32>(amp * 0.5, 0.0)).b,
            );
            return vec4<f32>(mix(a, b, smoothstep(0.3, 0.7, p)), 1.0);
        }
        case 10u: {
            // Shake: damped directional camera shake cut
            let env = sin(p * 3.14159265);
            let off = vec2<f32>(sin(p * 62.0), cos(p * 49.0)) * 0.055 * env;
            let a_col = sample_a(uv + off).rgb;
            let b_col = sample_b(uv - off).rgb;
            return vec4<f32>(mix(a_col, b_col, smoothstep(0.35, 0.65, p)), 1.0);
        }
        case 11u: {
            // Spin: counter-rotating zoom vortex between A and B
            let env = sin(p * 3.14159265);
            let ang_a = p * 3.14159265;
            let ang_b = (p - 1.0) * 3.14159265;
            let scale = 1.0 + env * 0.65;
            let d = (uv - vec2<f32>(0.5)) / scale;
            let ca = cos(ang_a);
            let sa = sin(ang_a);
            let cb = cos(ang_b);
            let sb = sin(ang_b);
            let uv_a = vec2<f32>(d.x * ca - d.y * sa, d.x * sa + d.y * ca) + vec2<f32>(0.5);
            let uv_b = vec2<f32>(d.x * cb - d.y * sb, d.x * sb + d.y * cb) + vec2<f32>(0.5);
            return mix(sample_a(uv_a), sample_b(uv_b), smoothstep(0.25, 0.75, p));
        }
        case 12u: {
            // RadialWipe: clock-hand angular sweep starting from 12 o'clock
            let d = uv - vec2<f32>(0.5);
            let raw_ang = atan2(d.x, -d.y);
            let norm_ang = select(raw_ang, raw_ang + 6.2831853, raw_ang < 0.0) / 6.2831853;
            let edge = smoothstep(p - 0.03, p + 0.03, norm_ang);
            return mix(sample_b(uv), sample_a(uv), edge);
        }
        case 13u: {
            // CrossZoom: radial zoom-blur blend from frame center
            let strength = sin(p * 3.14159265) * 0.25;
            let to_center = vec2<f32>(0.5) - uv;
            var a_acc = vec3<f32>(0.0);
            var b_acc = vec3<f32>(0.0);
            var wsum = 0.0;
            for (var i: i32 = 0; i < 6; i = i + 1) {
                let f = f32(i) / 5.0;
                let w = 1.0 - f * 0.45;
                let suv = uv + to_center * f * strength;
                a_acc = a_acc + sample_a(suv).rgb * w;
                b_acc = b_acc + sample_b(suv).rgb * w;
                wsum = wsum + w;
            }
            return vec4<f32>(mix(a_acc, b_acc, smoothstep(0.2, 0.8, p)) / max(wsum, 1e-4), 1.0);
        }
        default: {
            if (p < 0.5) { return sample_a(uv); }
            return sample_b(uv);
        }
    }
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let mode = u32(round(params.params0.x));
    if (mode == 1u) {
        return eval_transition(
            in.uv,
            u32(round(params.params0.z)),
            params.params0.w,
            params.params1.x,
        );
    }
    let base = sample_a(in.uv);
    let top = sample_b(in.uv);
    return eval_blend(base, top, u32(round(params.params0.y)), params.params1.y);
}
