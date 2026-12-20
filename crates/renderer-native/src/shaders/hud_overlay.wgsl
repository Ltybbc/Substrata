// Substrata — Desktop HUD Overlay Shader (WGSL)
// Mode 0: Textured rounded glass card (Clock/Date, Now Playing, System Monitor).
// Mode 1: Procedural GPU Mini-Spectrum with frosted rounded backdrop and live bars.

struct HudUniforms {
    rect_uv: vec4<f32>,          // (left, top, width, height) in [0..1]
    accent_primary: vec4<f32>,
    accent_secondary: vec4<f32>,
    opacity: f32,
    mode: u32,                   // 0 = texture card, 1 = mini-spectrum, 2 = mood & live wave
    bar_count: u32,
    time_sec: f32,
    spectrum: array<vec4<f32>, 16>,
};

@group(0) @binding(0)
var<uniform> u: HudUniforms;
@group(0) @binding(1)
var hud_sampler: sampler;
@group(0) @binding(2)
var hud_tex: texture_2d<f32>;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) local_uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    // Triangle-list quad (6 vertices).
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );
    let local = corners[vid];
    let screen_uv = u.rect_uv.xy + local * u.rect_uv.zw;
    let ndc = vec2<f32>(screen_uv.x * 2.0 - 1.0, 1.0 - screen_uv.y * 2.0);

    var out: VsOut;
    out.pos = vec4<f32>(ndc, 0.0, 1.0);
    out.local_uv = local;
    return out;
}

fn sd_rounded_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r, r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn sample_spectrum(idx: u32) -> f32 {
    let clamped = min(idx, 63u);
    let v = u.spectrum[clamped / 4u];
    let lane = clamped % 4u;
    if (lane == 0u) { return v.x; }
    if (lane == 1u) { return v.y; }
    if (lane == 2u) { return v.z; }
    return v.w;
}

fn sample_spectrum_smooth(u_x: f32) -> f32 {
    let fx = clamp(u_x, 0.0, 1.0) * 63.0;
    let i0 = u32(floor(fx));
    let i1 = min(i0 + 1u, 63u);
    let frac = fx - floor(fx);
    let t = frac * frac * (3.0 - 2.0 * frac);
    return mix(sample_spectrum(i0), sample_spectrum(i1), t);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    if (u.mode == 0u) {
        let tex_col = textureSampleLevel(hud_tex, hud_sampler, in.local_uv, 0.0);
        return tex_col * u.opacity;
    }

    if (u.mode == 2u) {
        // Mode 2: Mood & Live Wave card (premultiplied texture + live GPU waveform ribbon).
        let base = textureSampleLevel(hud_tex, hud_sampler, in.local_uv, 0.0);
        var out_rgb = base.rgb;
        var out_a = base.a;

        let x0 = 0.048;
        let x1 = 0.952;
        let y0 = 0.555;
        let y1 = 0.885;
        if (in.local_uv.x > x0 && in.local_uv.x < x1 && in.local_uv.y > y0 && in.local_uv.y < y1) {
            let ux = (in.local_uv.x - x0) / (x1 - x0);
            let uy = (in.local_uv.y - y0) / (y1 - y0) * 2.0 - 1.0; // -1 top .. +1 bottom
            let spec_amp = clamp(sample_spectrum_smooth(ux), 0.0, 1.0);
            let edge_env = smoothstep(0.0, 0.08, ux) * smoothstep(1.0, 0.92, ux);
            let idle_wave = 0.12 * sin(ux * 14.0 - u.time_sec * 2.1);
            let carrier =
                0.55 * sin(ux * 22.0 - u.time_sec * 3.4) +
                0.30 * sin(ux * 41.0 + u.time_sec * 2.5) +
                0.15 * cos(ux * 11.0 - u.time_sec * 1.4);
            let wave_y = (idle_wave + carrier * spec_amp * 0.78) * edge_env;
            let wave_y2 = (idle_wave * 0.7 + sin(ux * 18.0 + u.time_sec * 2.2) * spec_amp * 0.48) * edge_env;

            let d1 = abs(uy - wave_y);
            let d2 = abs(uy - wave_y2);
            let core1 = smoothstep(0.09, 0.015, d1);
            let glow1 = exp(-d1 * 7.5) * (0.28 + spec_amp * 0.34);
            let core2 = smoothstep(0.07, 0.015, d2) * 0.55;
            let fill = smoothstep(abs(wave_y) + 0.02, abs(wave_y) - 0.04, abs(uy)) * (0.12 + spec_amp * 0.16);

            let wave_col = mix(u.accent_primary.rgb, u.accent_secondary.rgb, ux);
            let src_a = clamp((fill + glow1 * 0.6 + core1 * 0.95 + core2 * 0.65) * edge_env, 0.0, 1.0);
            let src_rgb = wave_col * (1.0 + core1 * 0.35) * src_a;
            // Premultiplied src-over composite.
            out_rgb = src_rgb + out_rgb * (1.0 - src_a);
            out_a = src_a + out_a * (1.0 - src_a);
        }
        return vec4<f32>(out_rgb, out_a) * u.opacity;
    }

    // Mode 1: Procedural frosted Mini-Spectrum widget.
    let aspect = 4.79; // 460 / 96
    let p = vec2<f32>((in.local_uv.x - 0.5) * aspect, in.local_uv.y - 0.5);
    let half_size = vec2<f32>(aspect * 0.5, 0.5);
    let d = sd_rounded_box(p, half_size - vec2<f32>(0.015), 0.16);
    if (d > 0.02) {
        discard;
    }

    let bg_alpha = smoothstep(0.015, -0.01, d);
    let border = exp(-abs(d) * 140.0) * 0.34;
    var rgb = vec3<f32>(0.04, 0.055, 0.09);
    var alpha = bg_alpha * 0.58;

    // Subtle glass border highlight.
    rgb = mix(rgb, vec3<f32>(0.78, 0.88, 1.0), border);
    alpha = max(alpha, border * bg_alpha);

    // 32 smooth live bars padded horizontally & vertically.
    let pad_x = 0.045;
    let pad_y = 0.18;
    if (in.local_uv.x > pad_x && in.local_uv.x < 1.0 - pad_x && in.local_uv.y > pad_y && in.local_uv.y < 1.0 - pad_y) {
        let bx = (in.local_uv.x - pad_x) / (1.0 - 2.0 * pad_x);
        let by = 1.0 - (in.local_uv.y - pad_y) / (1.0 - 2.0 * pad_y); // 0 bottom -> 1 top
        let bars = f32(max(u.bar_count, 8u));
        let f_idx = bx * bars;
        let bar_i = u32(floor(f_idx));
        let cell_x = fract(f_idx);

        // Average adjacent pair from 64 FFT bands.
        let s0 = sample_spectrum(bar_i * 2u);
        let s1 = sample_spectrum(bar_i * 2u + 1u);
        let amp = clamp(max(0.05, (s0 + s1) * 0.5), 0.05, 1.0);

        let bar_half_w = 0.32;
        let dx = abs(cell_x - 0.5);
        if (dx < bar_half_w) {
            let cap = smoothstep(amp + 0.025, amp - 0.02, by);
            let side = smoothstep(bar_half_w, bar_half_w - 0.07, dx);
            let mask = cap * side;
            if (mask > 0.01) {
                let grad_t = clamp(by / max(amp, 0.08), 0.0, 1.0);
                let bar_col = mix(u.accent_primary.rgb, u.accent_secondary.rgb, grad_t);
                rgb = mix(rgb, bar_col * 1.18, mask);
                alpha = max(alpha, mask * 0.96);
            }
        }
    }

    let out_a = clamp(alpha * u.opacity, 0.0, 1.0);
    return vec4<f32>(rgb * out_a, out_a);
}
