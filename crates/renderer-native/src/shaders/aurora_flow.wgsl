// Substrata — Aurora Flow WGSL Shader
// Multi-layered domain-warped FBM aurora curtains with seamless 2D Simplex Noise,
// cursor ripple & audio reactivity.

struct ShaderUniforms {
    palette: array<vec4<f32>, 4>,
    uv_offset: vec2<f32>,
    uv_scale: vec2<f32>,
    cursor_uv: vec2<f32>,
    resolution: vec2<f32>,
    time: f32,
    aspect: f32,
    speed: f32,
    intensity: f32,
    cursor_reactivity: f32,
    audio_reactivity: f32,
    audio_bass: f32,
    audio_mid: f32,
    audio_high: f32,
    audio_overall: f32,
    monitor_index: u32,
    _pad: f32,
    spectrum: array<vec4<f32>, 16>,
    custom_params: array<vec4<f32>, 4>,
};

@group(0) @binding(0)
var<uniform> u: ShaderUniforms;

struct InteractionUniforms {
    brush_uv: vec2<f32>,
    prev_brush_uv: vec2<f32>,
    brush_mode: u32,
    paint_flags: u32,
    brush_size: f32,
    sim_density: f32,
    dt_sec: f32,
    time: f32,
    sim_width: u32,
    sim_height: u32,
    active_count: u32,
    overlay_opacity: f32,
    vortex_force: f32,
    _pad2: u32,
};

@group(1) @binding(0)
var<uniform> interact: InteractionUniforms;

@group(1) @binding(1)
var interact_sampler: sampler;

@group(1) @binding(2)
var obstacle_tex: texture_2d<f32>;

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
    // Map clip space (-1..1, top=+1) to top-left UV (0..1, top=0).
    out.uv = vec2<f32>((p.x + 1.0) * 0.5, (1.0 - p.y) * 0.5);
    return out;
}

// Continuous mod-289 helpers (safe across 0.0 and negative coordinates without seams).
fn mod289_v2(x: vec2<f32>) -> vec2<f32> {
    return x - floor(x * (1.0 / 289.0)) * 289.0;
}

fn mod289_v3(x: vec3<f32>) -> vec3<f32> {
    return x - floor(x * (1.0 / 289.0)) * 289.0;
}

fn permute_v3(x: vec3<f32>) -> vec3<f32> {
    return mod289_v3(((x * 34.0) + vec3<f32>(10.0)) * x);
}

// Seamless C3-continuous 2D Simplex Noise (triangular lattice, zero rectangular grid seams).
fn snoise2(v: vec2<f32>) -> f32 {
    let C = vec4<f32>(
        0.211324865405187,   // (3.0 - sqrt(3.0)) / 6.0
        0.366025403784439,   // 0.5 * (sqrt(3.0) - 1.0)
        -0.577350269189626,  // -1.0 + 2.0 * C.x
        0.024390243902439    // 1.0 / 41.0
    );

    // First simplex corner
    var i = floor(v + vec2<f32>(dot(v, C.yy)));
    let x0 = v - i + vec2<f32>(dot(i, C.xx));

    // Determine simplex triangle (i1 = (1,0) if x0.x > x0.y else (0,1))
    let i1 = select(vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), x0.x > x0.y);
    var x12 = x0.xyxy + C.xxzz;
    x12 = vec4<f32>(x12.xy - i1, x12.zw);

    // Permutations wrapped cleanly via floor-based mod289
    i = mod289_v2(i);
    let p = permute_v3(
        permute_v3(vec3<f32>(i.y) + vec3<f32>(0.0, i1.y, 1.0)) + vec3<f32>(i.x) + vec3<f32>(0.0, i1.x, 1.0)
    );

    var m = max(
        vec3<f32>(0.5) - vec3<f32>(dot(x0, x0), dot(x12.xy, x12.xy), dot(x12.zw, x12.zw)),
        vec3<f32>(0.0)
    );
    m = m * m;
    m = m * m;

    // Gradients from 41 points on a line, mapped onto a diamond
    let x = 2.0 * fract(p * C.www) - vec3<f32>(1.0);
    let h = abs(x) - vec3<f32>(0.5);
    let ox = floor(x + vec3<f32>(0.5));
    let a0 = x - ox;

    // Normalize gradients implicitly
    m = m * (vec3<f32>(1.79284291400159) - 0.85373472095314 * (a0 * a0 + h * h));

    // Compute final noise value at P
    let g0 = a0.x * x0.x + h.x * x0.y;
    let g1 = a0.y * x12.x + h.y * x12.y;
    let g2 = a0.z * x12.z + h.z * x12.w;
    return 130.0 * dot(m, vec3<f32>(g0, g1, g2));
}

fn noise2(p: vec2<f32>) -> f32 {
    return clamp(snoise2(p) * 0.5 + 0.5, 0.0, 1.0);
}

// Integer bit-mixing cell hash for starfield (immune to zero-crossing/axis artifacts).
fn hash21_cell(cell: vec2<f32>) -> f32 {
    let ix = bitcast<u32>(i32(cell.x));
    let iy = bitcast<u32>(i32(cell.y));
    var h = (ix * 0x9E3779B1u) ^ (iy * 0x85EBCA77u);
    h = (h ^ (h >> 16u)) * 0x7FEB352Du;
    h = (h ^ (h >> 15u)) * 0x846CA68Bu;
    h = h ^ (h >> 16u);
    return f32(h & 0x00FFFFFFu) / 16777216.0;
}

fn fbm(p_in: vec2<f32>) -> f32 {
    var p = p_in;
    var val = 0.0;
    var amp = 0.52;
    let rot = mat2x2<f32>(0.80, -0.60, 0.60, 0.80);
    for (var i = 0; i < 5; i = i + 1) {
        val = val + amp * noise2(p);
        p = rot * p * 2.02 + vec2<f32>(13.1, 7.7);
        amp = amp * 0.5;
    }
    return val;
}

fn sample_spectrum_bin(idx: i32) -> f32 {
    let clamped = clamp(idx, 0, 63);
    let v = u.spectrum[clamped / 4];
    let comp = clamped % 4;
    if (comp == 0) { return v.x; }
    if (comp == 1) { return v.y; }
    if (comp == 2) { return v.z; }
    return v.w;
}

fn sample_spectrum(x: f32) -> f32 {
    let pos = clamp(x, 0.0, 1.0) * 63.0;
    let idx0 = i32(floor(pos));
    let idx1 = min(idx0 + 1, 63);
    let frac = pos - f32(idx0);
    return mix(sample_spectrum_bin(idx0), sample_spectrum_bin(idx1), frac);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let global_uv = u.uv_offset + in.uv * u.uv_scale;
    let t = u.time * u.speed * 0.28;

    // Aspect-corrected coordinate space centered vertically.
    var p = vec2<f32>((global_uv.x - 0.5) * u.aspect, global_uv.y - 0.5);
    let cursor_p = vec2<f32>((u.cursor_uv.x - 0.5) * u.aspect, u.cursor_uv.y - 0.5);

    // Cursor gentle ripple & displacement.
    let to_cursor = p - cursor_p;
    let c_dist = length(to_cursor);
    let ripple = sin(c_dist * 18.0 - u.time * 3.5) * exp(-c_dist * 3.2);
    let push_dir = select(vec2<f32>(0.0, 0.0), to_cursor / c_dist, c_dist > 0.0005);
    p = p + push_dir * (ripple * 0.045 * u.cursor_reactivity);

    // Interactive Vortex / Repel brush funnel distortion on aurora flow field.
    if ((interact.paint_flags & 1u) != 0u && (interact.brush_mode == 1u || interact.brush_mode == 2u)) {
        let brush_p = vec2<f32>((interact.brush_uv.x - 0.5) * u.aspect, interact.brush_uv.y - 0.5);
        let to_b = p - brush_p;
        let bd = length(to_b);
        let rad = max(interact.brush_size * 3.8, 0.16);
        if (bd > 0.001 && bd < rad) {
            let fall = pow(1.0 - bd / rad, 1.5);
            let dir_b = to_b / bd;
            let tang = vec2<f32>(-dir_b.y, dir_b.x);
            if (interact.brush_mode == 1u) {
                p = p + (tang * 0.16 - dir_b * 0.08) * fall;
            } else {
                p = p + dir_b * (0.18 * fall);
            }
        }
    }

    // Domain-warping layers for silky aurora curtains.
    let warp_a = vec2<f32>(
        fbm(p * 1.45 + vec2<f32>(t * 0.65, -t * 0.22)),
        fbm(p * 1.45 + vec2<f32>(-t * 0.41, t * 0.37) + vec2<f32>(4.2, 1.8))
    );
    let warp_b = vec2<f32>(
        fbm(p * 2.1 + warp_a * 1.8 + vec2<f32>(t * 0.25, 2.7)),
        fbm(p * 2.1 + warp_a * 1.8 + vec2<f32>(-t * 0.3, -1.9))
    );

    let spec = sample_spectrum(clamp(global_uv.x, 0.0, 1.0));
    let audio_boost = (u.audio_bass * 0.45 + u.audio_mid * 0.35 + spec * 0.25) * u.audio_reactivity;

    // Vertical curtain ribbons (smooth absolute distance avoids V-cusp horizontal creases).
    let curtain_wave = sin(p.x * 2.4 + warp_b.x * 4.5 + t * 0.8) * 0.22;
    let dy1 = p.y + 0.05 - curtain_wave + (warp_a.y - 0.5) * 0.35;
    let band_y = sqrt(dy1 * dy1 + 0.0025);
    let curtain_1 = exp(-band_y * (4.6 - min(audio_boost, 1.5) * 1.2));

    let dy2 = p.y - 0.14 + cos(p.x * 1.8 - t * 0.55 + warp_a.x * 3.1) * 0.18;
    let band_y2 = sqrt(dy2 * dy2 + 0.0025);
    let curtain_2 = exp(-band_y2 * 6.0) * (0.65 + 0.35 * warp_b.y);

    // Subtle vertical ray striations inside the aurora.
    let rays = 0.72 + 0.28 * noise2(vec2<f32>(p.x * 22.0 + warp_a.x * 5.0, p.y * 2.5 - t * 1.4));

    let c_bg = u.palette[0].rgb;
    let c_primary = u.palette[1].rgb;
    let c_highlight = u.palette[2].rgb;
    let c_accent = u.palette[3].rgb;

    // Deep atmospheric sky gradient.
    var col = mix(c_bg * 0.65, c_bg * 1.35, clamp(1.0 - global_uv.y, 0.0, 1.0));

    // Blend primary & highlight curtains.
    let energy = (1.0 + audio_boost * 0.85) * u.intensity;
    col = col + c_primary * (curtain_1 * 0.95 * rays * energy);
    col = col + c_highlight * (pow(curtain_1, 1.7) * 0.75 * rays * energy);
    col = col + c_accent * (curtain_2 * 0.68 * (1.0 + u.audio_high * u.audio_reactivity * 0.9) * u.intensity);

    // Cursor soft bioluminescent halo.
    let cursor_glow = exp(-c_dist * 5.5) * 0.28 * u.cursor_reactivity * (1.0 + u.audio_overall * 0.5);
    col = col + mix(c_highlight, c_accent, 0.4) * cursor_glow;

    // Faint twinkling starfield in upper sky.
    let star_grid = floor(p * 42.0);
    let star_rnd = hash21_cell(star_grid);
    if (star_rnd > 0.986) {
        let cell_uv = fract(p * 42.0) - vec2<f32>(0.5);
        let star_d = length(cell_uv);
        let twinkle = 0.55 + 0.45 * sin(u.time * (2.0 + star_rnd * 4.0) + star_rnd * 40.0);
        let star = smoothstep(0.18, 0.02, star_d) * twinkle * (0.45 + u.audio_high * 0.35);
        col = col + vec3<f32>(0.85, 0.92, 1.0) * star;
    }

    // Subtle frosted overlay for painted obstacle barriers & cursor ring.
    let obs = textureSampleLevel(obstacle_tex, interact_sampler, global_uv, 0.0).r;
    if (obs > 0.05) {
        let eps = vec2<f32>(0.0022, 0.0038);
        let o_edge = abs(
            textureSampleLevel(obstacle_tex, interact_sampler, global_uv + vec2<f32>(eps.x, 0.0), 0.0).r -
            textureSampleLevel(obstacle_tex, interact_sampler, global_uv - vec2<f32>(eps.x, 0.0), 0.0).r
        ) + abs(
            textureSampleLevel(obstacle_tex, interact_sampler, global_uv + vec2<f32>(0.0, eps.y), 0.0).r -
            textureSampleLevel(obstacle_tex, interact_sampler, global_uv - vec2<f32>(0.0, eps.y), 0.0).r
        );
        col = mix(col, vec3<f32>(0.06, 0.09, 0.14), smoothstep(0.2, 0.55, obs) * 0.78);
        col = col + mix(c_highlight, c_accent, 0.4) * (o_edge * 0.9);
    }
    if (interact.brush_mode != 0u) {
        let bp = vec2<f32>(global_uv.x * u.aspect, global_uv.y);
        let bb = vec2<f32>(interact.brush_uv.x * u.aspect, interact.brush_uv.y);
        let ring_d = length(bp - bb);
        let radius = max(interact.brush_size, 0.02);
        let ring = exp(-abs(ring_d - radius) * 180.0);
        let ring_col = select(
            select(vec3<f32>(0.25, 0.85, 0.95), vec3<f32>(0.98, 0.45, 0.35), interact.brush_mode == 2u),
            vec3<f32>(0.95, 0.92, 0.82),
            interact.brush_mode == 3u
        );
        col = col + ring_col * ring * 0.6;
    }

    // Soft tone-mapping to keep highlights smooth on HDR/SDR desktops.
    col = col / (vec3<f32>(1.0) + col * 0.35);
    return vec4<f32>(col, 1.0);
}
