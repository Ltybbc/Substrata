// Substrata — Configurable Post-FX Stack WGSL Shader
// Applied per monitor from the Rgba16Float offscreen scene buffer to the swapchain.
// Supports Chromatic Aberration, Threshold Bloom, Hue Shift, Saturation, Vignette, and Film Grain.

struct PostFxUniforms {
    resolution: vec2<f32>,
    time: f32,
    enabled: u32,
    bloom_strength: f32,
    bloom_threshold: f32,
    chromatic_aberration: f32,
    vignette: f32,
    film_grain: f32,
    hue_shift_rad: f32,
    saturation: f32,
    _pad: f32,
    sharpen_enabled: u32,
    sharpness: f32,
    half_res_bloom: u32,
    _pad2: f32,
};

@group(0) @binding(0)
var<uniform> fx: PostFxUniforms;
@group(0) @binding(1)
var src_sampler: sampler;
@group(0) @binding(2)
var src_tex: texture_2d<f32>;
@group(0) @binding(3)
var bloom_tex: texture_2d<f32>;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(-1.0,  1.0),
        vec2<f32>( 3.0,  1.0)
    );
    let p = positions[vid];
    var out: VsOut;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>((p.x + 1.0) * 0.5, (1.0 - p.y) * 0.5);
    return out;
}

fn luma709(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn extract_bright(c: vec3<f32>, threshold: f32) -> vec3<f32> {
    let l = luma709(c);
    let soft = max(l - threshold, 0.0) / max(l, 1e-4);
    return max(c, vec3<f32>(0.0)) * soft;
}

fn rotate_hue(col: vec3<f32>, angle: f32) -> vec3<f32> {
    if (abs(angle) <= 0.0005) {
        return col;
    }
    let k = vec3<f32>(0.57735027); // 1.0 / sqrt(3.0)
    let cos_a = cos(angle);
    let sin_a = sin(angle);
    return col * cos_a + cross(k, col) * sin_a + k * dot(k, col) * (1.0 - cos_a);
}

fn hash12(p: vec2<f32>) -> f32 {
    let p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    let p3b = p3 + dot(p3, vec3<f32>(p3.y + 33.33, p3.z + 33.33, p3.x + 33.33));
    return fract((p3b.x + p3b.y) * p3b.z);
}

// AMD CAS / FSR 1.0 RCAS-style 5-tap Contrast Adaptive Sharpening.
fn apply_cas(uv: vec2<f32>, center_col: vec3<f32>, sharpness: f32) -> vec3<f32> {
    let texel = vec2<f32>(1.0) / max(fx.resolution, vec2<f32>(1.0));
    let n = textureSampleLevel(src_tex, src_sampler, clamp(uv + vec2<f32>(0.0, -texel.y), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb;
    let s = textureSampleLevel(src_tex, src_sampler, clamp(uv + vec2<f32>(0.0,  texel.y), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb;
    let w = textureSampleLevel(src_tex, src_sampler, clamp(uv + vec2<f32>(-texel.x, 0.0), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb;
    let e = textureSampleLevel(src_tex, src_sampler, clamp(uv + vec2<f32>( texel.x, 0.0), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb;

    let mn = min(min(min(n, s), min(w, e)), center_col);
    let mx = max(max(max(n, s), max(w, e)), center_col);
    let amp = clamp(min(mn, vec3<f32>(1.0) - mx) / max(mx, vec3<f32>(1e-4)), vec3<f32>(0.0), vec3<f32>(1.0));
    let peak = -1.0 / mix(8.0, 5.0, clamp(sharpness, 0.0, 1.0));
    let weight = sqrt(amp) * peak;
    let rcp = vec3<f32>(1.0) / max(vec3<f32>(1.0) + 4.0 * weight, vec3<f32>(1e-4));
    let out_col = (center_col + (n + s + w + e) * weight) * rcp;
    return clamp(out_col, vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_bloom_threshold(in: VsOut) -> @location(0) vec4<f32> {
    let uv = clamp(in.uv, vec2<f32>(0.0), vec2<f32>(1.0));
    let texel = vec2<f32>(1.0) / max(fx.resolution, vec2<f32>(1.0));
    let thresh = clamp(fx.bloom_threshold, 0.1, 1.2);
    var acc = extract_bright(textureSampleLevel(src_tex, src_sampler, uv, 0.0).rgb, thresh) * 0.28;
    acc = acc + extract_bright(textureSampleLevel(src_tex, src_sampler, clamp(uv + vec2<f32>( texel.x * 2.0, 0.0), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb, thresh) * 0.18;
    acc = acc + extract_bright(textureSampleLevel(src_tex, src_sampler, clamp(uv + vec2<f32>(-texel.x * 2.0, 0.0), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb, thresh) * 0.18;
    acc = acc + extract_bright(textureSampleLevel(src_tex, src_sampler, clamp(uv + vec2<f32>(0.0,  texel.y * 2.0), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb, thresh) * 0.18;
    acc = acc + extract_bright(textureSampleLevel(src_tex, src_sampler, clamp(uv + vec2<f32>(0.0, -texel.y * 2.0), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb, thresh) * 0.18;
    return vec4<f32>(acc, 1.0);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let uv = clamp(in.uv, vec2<f32>(0.0), vec2<f32>(1.0));
    if (fx.enabled == 0u) {
        let raw = textureSampleLevel(src_tex, src_sampler, uv, 0.0).rgb;
        return vec4<f32>(clamp(raw, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
    }

    let center = uv - vec2<f32>(0.5);
    let ca_amt = clamp(fx.chromatic_aberration, 0.0, 1.0);
    var col: vec3<f32>;

    if (ca_amt > 0.0005) {
        let offset = center * (ca_amt * 0.018);
        let r = textureSampleLevel(src_tex, src_sampler, clamp(uv + offset, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).r;
        let g = textureSampleLevel(src_tex, src_sampler, uv, 0.0).g;
        let b = textureSampleLevel(src_tex, src_sampler, clamp(uv - offset, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).b;
        col = vec3<f32>(r, g, b);
    } else {
        col = textureSampleLevel(src_tex, src_sampler, uv, 0.0).rgb;
    }

    // Bloom glow: sample pre-computed half-res bloom texture when enabled, else 12-tap dual-ring.
    let bloom_str = clamp(fx.bloom_strength, 0.0, 1.5);
    if (bloom_str > 0.001) {
        if (fx.half_res_bloom != 0u) {
            let glow = textureSampleLevel(bloom_tex, src_sampler, uv, 0.0).rgb;
            col = col + glow * bloom_str;
        } else {
            let texel = vec2<f32>(1.0) / max(fx.resolution, vec2<f32>(1.0));
            let thresh = clamp(fx.bloom_threshold, 0.1, 1.2);
            var glow = vec3<f32>(0.0);

            let r1 = texel * 5.5;
            let r2 = texel * 13.5;

            // Inner 4-tap axial ring
            glow = glow + extract_bright(textureSampleLevel(src_tex, src_sampler, clamp(uv + vec2<f32>( r1.x, 0.0), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb, thresh) * 0.11;
            glow = glow + extract_bright(textureSampleLevel(src_tex, src_sampler, clamp(uv + vec2<f32>(-r1.x, 0.0), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb, thresh) * 0.11;
            glow = glow + extract_bright(textureSampleLevel(src_tex, src_sampler, clamp(uv + vec2<f32>(0.0,  r1.y), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb, thresh) * 0.11;
            glow = glow + extract_bright(textureSampleLevel(src_tex, src_sampler, clamp(uv + vec2<f32>(0.0, -r1.y), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb, thresh) * 0.11;

            // Inner 4-tap diagonal ring
            let d1 = r1 * 0.7071;
            glow = glow + extract_bright(textureSampleLevel(src_tex, src_sampler, clamp(uv + vec2<f32>( d1.x,  d1.y), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb, thresh) * 0.085;
            glow = glow + extract_bright(textureSampleLevel(src_tex, src_sampler, clamp(uv + vec2<f32>(-d1.x,  d1.y), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb, thresh) * 0.085;
            glow = glow + extract_bright(textureSampleLevel(src_tex, src_sampler, clamp(uv + vec2<f32>( d1.x, -d1.y), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb, thresh) * 0.085;
            glow = glow + extract_bright(textureSampleLevel(src_tex, src_sampler, clamp(uv + vec2<f32>(-d1.x, -d1.y), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb, thresh) * 0.085;

            // Outer 4-tap halo ring
            let d2 = r2 * 0.7071;
            glow = glow + extract_bright(textureSampleLevel(src_tex, src_sampler, clamp(uv + vec2<f32>( d2.x,  d2.y), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb, thresh) * 0.055;
            glow = glow + extract_bright(textureSampleLevel(src_tex, src_sampler, clamp(uv + vec2<f32>(-d2.x,  d2.y), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb, thresh) * 0.055;
            glow = glow + extract_bright(textureSampleLevel(src_tex, src_sampler, clamp(uv + vec2<f32>( d2.x, -d2.y), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb, thresh) * 0.055;
            glow = glow + extract_bright(textureSampleLevel(src_tex, src_sampler, clamp(uv + vec2<f32>(-d2.x, -d2.y), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb, thresh) * 0.055;

            col = col + glow * bloom_str;
        }
    }

    // Soft highlight roll-off to keep HDR bloom lush instead of hard clipping.
    col = col / (vec3<f32>(1.0) + max(col - vec3<f32>(1.0), vec3<f32>(0.0)) * 0.5);

    // Hue shift & Rec.709 saturation adjustment.
    col = rotate_hue(col, fx.hue_shift_rad);
    let l = luma709(col);
    col = mix(vec3<f32>(l), col, clamp(fx.saturation, 0.0, 2.0));

    // Smooth radial vignette darkening.
    let vig = clamp(fx.vignette, 0.0, 1.0);
    if (vig > 0.001) {
        let dist = length(center * vec2<f32>(1.15, 1.0));
        let mask = 1.0 - smoothstep(0.32, 0.92, dist) * vig * 0.85;
        col = col * mask;
    }

    // Subtle animated zero-mean film grain.
    let grain_amt = clamp(fx.film_grain, 0.0, 0.5);
    if (grain_amt > 0.001) {
        let phase = fract(fx.time * 13.73) * 197.0;
        let noise = hash12(uv * fx.resolution + vec2<f32>(phase, phase * 0.618)) - 0.5;
        col = col + vec3<f32>(noise * grain_amt * 0.18);
    }

    // Optional AMD CAS / RCAS sharpening pass.
    if (fx.sharpen_enabled != 0u) {
        col = apply_cas(uv, col, fx.sharpness);
    }

    return vec4<f32>(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
