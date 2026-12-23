// Kadr Studio — Unsharp Mask + 12 active Visual FX:
// 1=Glitch, 2=ChromaticAberration, 3=VHS, 4=FilmGrain, 5=Flash, 6=Blur, 7=ZoomPulse, 8=Shake,
// 9=Halation, 10=PrismSplit, 11=VignettePulse, 12=RetroScanlines.

struct SharpenFxUniform {
    // (sharpen_amount, fx_type, fx_intensity, fx_speed)
    params0: vec4<f32>,
    // (time_sec, frame_index, inv_width, inv_height)
    params1: vec4<f32>,
};

@group(0) @binding(0) var tex_src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> params: SharpenFxUniform;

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

fn hash11(p: f32) -> f32 {
    var x = fract(p * 0.1031);
    x = x * (x + 33.33);
    x = x * (x + x);
    return fract(x);
}

fn noise21(px: vec2<u32>, frame_idx: u32) -> f32 {
    var n = px.x * 0x9e3779b9u + px.y * 0x85ebca6bu + frame_idx * 0xc2b2ae35u;
    n = n ^ (n >> 16u);
    n = n * 0x7feb352du;
    n = n ^ (n >> 15u);
    return (f32(n) / 4294967295.0) * 2.0 - 1.0;
}

fn sample_clamped(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(tex_src, samp, clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0);
}

fn apply_unsharp(uv: vec2<f32>, amount: f32) -> vec4<f32> {
    let center = sample_clamped(uv);
    if (amount <= 1e-5) {
        return center;
    }
    let texel = params.params1.zw;
    let blur = (
        sample_clamped(uv + vec2<f32>(texel.x, 0.0)) +
        sample_clamped(uv - vec2<f32>(texel.x, 0.0)) +
        sample_clamped(uv + vec2<f32>(0.0, texel.y)) +
        sample_clamped(uv - vec2<f32>(0.0, texel.y))
    ) * 0.25;
    let sharpened = max(center.rgb + (center.rgb - blur.rgb) * amount * 1.8, vec3<f32>(0.0));
    return vec4<f32>(sharpened, center.a);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let sharpen = params.params0.x;
    let fx_type = u32(round(params.params0.y));
    let intensity = clamp(params.params0.z, 0.0, 1.0);
    let speed = max(params.params0.w, 0.05);
    let t = params.params1.x * speed;
    let texel = params.params1.zw;

    var uv = in.uv;
    if (fx_type == 7u && intensity > 1e-4) {
        // Zoom Pulse
        let pulse = 1.0 + sin(t * 6.2831853) * 0.14 * intensity;
        uv = (uv - vec2<f32>(0.5)) / pulse + vec2<f32>(0.5);
    } else if (fx_type == 8u && intensity > 1e-4) {
        // Camera Shake
        let dx = (hash11(floor(t * 24.0)) - 0.5) * 0.05 * intensity;
        let dy = (hash11(floor(t * 24.0) + 17.3) - 0.5) * 0.05 * intensity;
        uv = uv + vec2<f32>(dx, dy);
    }

    var col = apply_unsharp(uv, sharpen);
    if (fx_type == 0u || intensity <= 1e-4) {
        return col;
    }

    switch (fx_type) {
        case 1u: {
            // Glitch: horizontal slice tearing + RGB split
            let band = floor(uv.y * 28.0);
            let trigger = step(0.65, hash11(band + floor(t * 14.0)));
            let shift = (hash11(band * 3.1 + floor(t * 20.0)) - 0.5) * 0.08 * intensity * trigger;
            let split = 0.015 * intensity;
            let r = sample_clamped(vec2<f32>(uv.x + shift + split, uv.y)).r;
            let g = sample_clamped(vec2<f32>(uv.x + shift, uv.y)).g;
            let b = sample_clamped(vec2<f32>(uv.x + shift - split, uv.y)).b;
            col = vec4<f32>(r, g, b, col.a);
        }
        case 2u: {
            // Chromatic Aberration (radial)
            let dir = uv - vec2<f32>(0.5);
            let off = dir * 0.025 * intensity;
            let r = sample_clamped(uv + off).r;
            let b = sample_clamped(uv - off).b;
            col = vec4<f32>(r, col.g, b, col.a);
        }
        case 3u: {
            // VHS: scanlines, slight chroma wobble, subtle tracking noise
            let wobble = sin(uv.y * 180.0 + t * 18.0) * 0.0025 * intensity;
            let base = sample_clamped(vec2<f32>(uv.x + wobble, uv.y));
            let scan = 1.0 - 0.14 * intensity * (0.5 + 0.5 * sin(uv.y * 720.0));
            let chroma_r = sample_clamped(vec2<f32>(uv.x + wobble + 0.004 * intensity, uv.y)).r;
            let static_n = noise21(vec2<u32>(u32(in.pos.x), u32(in.pos.y)), u32(params.params1.y)) * 0.04 * intensity;
            col = vec4<f32>(clamp(vec3<f32>(mix(base.r, chroma_r, 0.5), base.g, base.b) * scan + vec3<f32>(static_n), vec3<f32>(0.0), vec3<f32>(1.0)), col.a);
        }
        case 4u: {
            // Film Grain FX
            let n = noise21(vec2<u32>(u32(in.pos.x), u32(in.pos.y)), u32(params.params1.y));
            col = vec4<f32>(clamp(col.rgb + vec3<f32>(n * 0.10 * intensity), vec3<f32>(0.0), vec3<f32>(1.0)), col.a);
        }
        case 5u: {
            // Flash (exposure pulse toward white)
            let flash = pow(0.5 + 0.5 * cos(t * 6.2831853), 2.0) * intensity;
            col = vec4<f32>(mix(col.rgb, vec3<f32>(1.0), flash * 0.85), col.a);
        }
        case 6u: {
            // 9-tap separable-approximated Gaussian blur
            let rad = intensity * 6.0;
            var acc = vec3<f32>(0.0);
            var wsum = 0.0;
            for (var dy: i32 = -2; dy <= 2; dy = dy + 1) {
                for (var dx: i32 = -2; dx <= 2; dx = dx + 1) {
                    let w = exp(-0.22 * f32(dx * dx + dy * dy));
                    acc = acc + sample_clamped(uv + vec2<f32>(f32(dx), f32(dy)) * texel * rad).rgb * w;
                    wsum = wsum + w;
                }
            }
            col = vec4<f32>(acc / max(wsum, 1e-4), col.a);
        }
        case 9u: {
            // Halation: warm red/orange film glow bleeding around bright highlights
            let rad = 2.0 + intensity * 7.0;
            var halo = vec3<f32>(0.0);
            var wsum = 0.0;
            for (var dy: i32 = -2; dy <= 2; dy = dy + 1) {
                for (var dx: i32 = -2; dx <= 2; dx = dx + 1) {
                    let s = sample_clamped(uv + vec2<f32>(f32(dx), f32(dy)) * texel * rad).rgb;
                    let luma = dot(s, vec3<f32>(0.2126, 0.7152, 0.0722));
                    let bright = max(luma - 0.55, 0.0);
                    let w = exp(-0.18 * f32(dx * dx + dy * dy));
                    halo = halo + s * bright * w;
                    wsum = wsum + w;
                }
            }
            let glow = (halo / max(wsum, 1e-4)) * vec3<f32>(1.45, 0.52, 0.18) * intensity * 1.8;
            col = vec4<f32>(clamp(col.rgb + glow, vec3<f32>(0.0), vec3<f32>(1.0)), col.a);
        }
        case 10u: {
            // PrismSplit: tri-axis angular spectral dispersion
            let ang = t * 0.9;
            let off_r = vec2<f32>(cos(ang), sin(ang)) * 0.022 * intensity;
            let off_g = vec2<f32>(cos(ang + 2.0943951), sin(ang + 2.0943951)) * 0.022 * intensity;
            let off_b = vec2<f32>(cos(ang + 4.1887902), sin(ang + 4.1887902)) * 0.022 * intensity;
            let r = sample_clamped(uv + off_r).r;
            let g = sample_clamped(uv + off_g).g;
            let b = sample_clamped(uv + off_b).b;
            col = vec4<f32>(mix(col.rgb, vec3<f32>(r, g, b), 0.85), col.a);
        }
        case 11u: {
            // VignettePulse: rhythmic breathing dark radial vignette
            let pulse = 0.5 + 0.5 * sin(t * 6.2831853);
            let d = length(uv - vec2<f32>(0.5)) * 1.4142135;
            let vig = smoothstep(0.28, 1.0, d);
            let gain = clamp(1.0 - vig * intensity * (0.45 + 0.50 * pulse), 0.05, 1.0);
            col = vec4<f32>(col.rgb * gain, col.a);
        }
        case 12u: {
            // RetroScanlines: CRT phosphor grille + rolling bright bar
            let scan = 1.0 - 0.28 * intensity * (0.5 + 0.5 * sin(uv.y * 540.0));
            let grille = 1.0 - 0.12 * intensity * (0.5 + 0.5 * sin(uv.x * 960.0));
            let bar_y = fract(t * 0.35);
            let dy_bar = (uv.y - bar_y) * 16.0;
            let bar = exp(-(dy_bar * dy_bar)) * 0.14 * intensity;
            let tint = mix(vec3<f32>(1.0), vec3<f32>(1.06, 0.98, 0.86), intensity * 0.6);
            col = vec4<f32>(clamp(col.rgb * scan * grille * tint + vec3<f32>(bar), vec3<f32>(0.0), vec3<f32>(1.0)), col.a);
        }
        default: {}
    }

    return col;
}
