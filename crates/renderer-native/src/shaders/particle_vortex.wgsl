// Substrata — Particle Vortex GPU Compute & Display Shader
// Up to 300,000 fluid particles flowing through a divergence-free curl-noise field,
// reacting to bass radial shockwaves, mid/high turbulence, Vortex/Repel funnels,
// and painted obstacle barriers.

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

struct Particle {
    pos: vec2<f32>,
    vel: vec2<f32>,
    life: f32,
    energy: f32,
    seed: f32,
    _pad: f32,
};

@group(0) @binding(0)
var<uniform> u: ShaderUniforms;

@group(0) @binding(1)
var<uniform> interact: InteractionUniforms;

@group(0) @binding(2)
var lin_sampler: sampler;

@group(0) @binding(3)
var trail_tex: texture_2d<f32>;

@group(0) @binding(4)
var obstacle_tex: texture_2d<f32>;

@group(1) @binding(0)
var<storage, read_write> particles: array<Particle>;

@group(1) @binding(1)
var<storage, read_write> deposit: array<atomic<u32>>;

@group(1) @binding(2)
var trail_out: texture_storage_2d<rgba16float, write>;

fn hash_u32(x_in: u32) -> u32 {
    var x = x_in;
    x = x ^ (x >> 16u);
    x = x * 0x7feb352du;
    x = x ^ (x >> 15u);
    x = x * 0x846ca68bu;
    x = x ^ (x >> 16u);
    return x;
}

fn rand01(seed: u32) -> f32 {
    return f32(hash_u32(seed) & 0x00FFFFFFu) / 16777216.0;
}

// Smooth trigonometric potential for fast divergence-free 2D curl-noise flow.
fn potential(p: vec2<f32>, t: f32) -> f32 {
    let a = sin(p.x * 2.1 + t * 0.45) * cos(p.y * 1.9 - t * 0.31);
    let b = sin((p.x * 1.4 - p.y * 1.7) * 2.2 - t * 0.55) * 0.55;
    let c = cos((p.x * 3.1 + p.y * 2.6) + t * 0.72) * 0.25;
    return a + b + c;
}

fn curl_field(p: vec2<f32>, t: f32) -> vec2<f32> {
    let e = 0.015;
    let dpdx = (potential(p + vec2<f32>(e, 0.0), t) - potential(p - vec2<f32>(e, 0.0), t)) / (2.0 * e);
    let dpdy = (potential(p + vec2<f32>(0.0, e), t) - potential(p - vec2<f32>(0.0, e), t)) / (2.0 * e);
    return vec2<f32>(dpdy, -dpdx);
}

@compute @workgroup_size(256, 1, 1)
fn cs_particles(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    if (idx >= interact.active_count) {
        return;
    }

    var pt = particles[idx];
    let dims = vec2<f32>(f32(interact.sim_width), f32(interact.sim_height));
    let aspect = dims.x / max(dims.y, 1.0);
    let inv_aspect = vec2<f32>(1.0 / aspect, 1.0);
    let dt = clamp(interact.dt_sec, 0.004, 0.033);

    let bass = u.audio_bass * u.audio_reactivity;
    let mid = u.audio_mid * u.audio_reactivity;
    let high = u.audio_high * u.audio_reactivity;

    let vf = clamp(interact.vortex_force, 0.1, 3.0);
    let centered = (pt.pos - vec2<f32>(0.5)) * vec2<f32>(aspect, 1.0);
    let flow_scale = 2.6 + mid * 1.4;
    var force = curl_field(centered * flow_scale, interact.time * 0.65 * u.speed) * (0.24 + mid * 0.26) * vf;

    // Subtle global orbital swirl around center so the composition feels alive.
    let r = max(length(centered), 0.02);
    let radial_dir = centered / r;
    let swirl_dir = vec2<f32>(-radial_dir.y, radial_dir.x);
    force = force + (swirl_dir * (0.14 * u.speed * vf) - radial_dir * (0.04 * (r - 0.35)));

    // Audio bass radial shockwave impulses.
    if (bass > 0.08) {
        let wave_r = fract(interact.time * 0.55) * 0.95;
        let ring_pulse = exp(-abs(r - wave_r) * 14.0);
        force = force + radial_dir * (bass * 0.95 * (0.35 + ring_pulse));
    }

    // Gentle passive cursor swirl when brush mode is off.
    if (u.cursor_reactivity > 0.01 && interact.brush_mode == 0u) {
        let to_cur = (u.cursor_uv - pt.pos) * vec2<f32>(aspect, 1.0);
        let cd = max(length(to_cur), 0.012);
        if (cd < 0.34) {
            let pull = exp(-cd * 6.5) * 0.55 * u.cursor_reactivity;
            let n = to_cur / cd;
            let tang = vec2<f32>(-n.y, n.x);
            force = force + (n * 0.35 + tang * 0.85) * pull;
        }
    }

    // Active Vortex / Repel interactive brush funnel (paint_flags bit 0 = 1u).
    if ((interact.paint_flags & 1u) != 0u && (interact.brush_mode == 1u || interact.brush_mode == 2u)) {
        let to_b = (interact.brush_uv - pt.pos) * vec2<f32>(aspect, 1.0);
        let bd = max(length(to_b), 0.01);
        let rad = max(interact.brush_size * 4.0, 0.16);
        if (bd < rad) {
            let falloff = pow(1.0 - bd / rad, 1.25);
            let n = to_b / bd;
            let tang = vec2<f32>(-n.y, n.x);
            if (interact.brush_mode == 1u) {
                force = force + (n * 0.85 + tang * 1.45) * falloff * 2.2 * vf;
            } else {
                force = force + (-n * 2.1 + tang * 0.35) * falloff * 2.3 * vf;
            }
        }
    }

    pt.vel = (pt.vel + force * dt * 2.4) * pow(0.92, dt * 60.0);
    let spd = length(pt.vel);
    let max_spd = 0.65 + bass * 0.35;
    if (spd > max_spd) {
        pt.vel = pt.vel * (max_spd / spd);
    }

    var next_pos = pt.pos + pt.vel * inv_aspect * dt * u.speed;
    let wrapped_next = fract(next_pos + vec2<f32>(1.0));
    let obs_hit = textureSampleLevel(obstacle_tex, lin_sampler, wrapped_next, 0.0).r;

    if (obs_hit > 0.25) {
        let eps = 2.0 / dims;
        let ox = textureSampleLevel(obstacle_tex, lin_sampler, fract(wrapped_next + vec2<f32>(eps.x, 0.0)), 0.0).r
            - textureSampleLevel(obstacle_tex, lin_sampler, fract(wrapped_next - vec2<f32>(eps.x, 0.0)), 0.0).r;
        let oy = textureSampleLevel(obstacle_tex, lin_sampler, fract(wrapped_next + vec2<f32>(0.0, eps.y)), 0.0).r
            - textureSampleLevel(obstacle_tex, lin_sampler, fract(wrapped_next - vec2<f32>(0.0, eps.y)), 0.0).r;
        let g = vec2<f32>(ox, oy);
        let glen = length(g);
        if (glen > 1e-4) {
            let n = g / glen;
            pt.vel = (pt.vel - 2.0 * dot(pt.vel, n) * n) * 0.86;
        } else {
            pt.vel = -pt.vel * 0.82;
        }
        next_pos = pt.pos;
    }

    pt.pos = fract(next_pos + vec2<f32>(1.0));
    pt.energy = clamp(spd * 2.8 + bass * 0.35 + high * 0.2, 0.0, 2.0);
    pt.life = pt.life - dt * (0.06 + pt.seed * 0.08);

    if (pt.life <= 0.0) {
        let s = idx * 747796405u + u32(interact.time * 1000.0) * 2891336453u;
        pt.pos = vec2<f32>(rand01(s), rand01(s + 17u));
        pt.vel = vec2<f32>(0.0, 0.0);
        pt.life = 0.65 + rand01(s + 31u) * 0.7;
    }

    particles[idx] = pt;

    let px = u32(clamp(pt.pos.x * dims.x, 0.0, dims.x - 1.0));
    let py = u32(clamp(pt.pos.y * dims.y, 0.0, dims.y - 1.0));
    let cell = py * interact.sim_width + px;

    let dep = u32(clamp((22.0 + pt.energy * 36.0 + high * 18.0) * u.intensity, 6.0, 220.0));
    atomicAdd(&deposit[cell], dep);
}

@compute @workgroup_size(8, 8, 1)
fn cs_trail_fade(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= interact.sim_width || gid.y >= interact.sim_height) {
        return;
    }

    let w = i32(interact.sim_width);
    let h = i32(interact.sim_height);
    let cx = i32(gid.x);
    let cy = i32(gid.y);

    var blur = 0.0;
    var energy_blur = 0.0;
    for (var dy = -1; dy <= 1; dy = dy + 1) {
        for (var dx = -1; dx <= 1; dx = dx + 1) {
            let sx = (cx + dx + w) % w;
            let sy = (cy + dy + h) % h;
            let val = textureLoad(trail_tex, vec2<i32>(sx, sy), 0);
            let wt = select(select(0.8, 1.4, dx == 0 || dy == 0), 3.6, dx == 0 && dy == 0);
            blur = blur + val.r * wt;
            energy_blur = energy_blur + val.g * wt;
        }
    }
    blur = blur / 12.4;
    energy_blur = energy_blur / 12.4;

    let cell = gid.y * interact.sim_width + gid.x;
    let raw_dep = atomicExchange(&deposit[cell], 0u);
    let dep = f32(raw_dep) * 0.0095;

    let obs = textureLoad(obstacle_tex, vec2<i32>(cx, cy), 0).r;
    let keep = (1.0 - smoothstep(0.22, 0.45, obs));
    let ar = clamp(u.audio_reactivity, 0.0, 2.0);
    let next_r = clamp((blur + dep) * 0.935, 0.0, 7.0) * keep;
    let next_g = clamp((energy_blur + dep * (0.55 + clamp(u.audio_mid, 0.0, 1.0) * ar * 0.65)) * 0.91, 0.0, 5.0) * keep;

    textureStore(trail_out, vec2<i32>(cx, cy), vec4<f32>(next_r, next_g, obs, 1.0));
}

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

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let global_uv = u.uv_offset + in.uv * u.uv_scale;
    let s = textureSampleLevel(trail_tex, lin_sampler, global_uv, 0.0);
    let obs = textureSampleLevel(obstacle_tex, lin_sampler, global_uv, 0.0).r;

    let d = clamp(s.r * (0.75 + u.intensity * 0.45), 0.0, 5.0);
    let energy = clamp(s.g * 0.65, 0.0, 1.0);

    let c_bg = u.palette[0].rgb;
    let c_primary = u.palette[1].rgb;
    let c_highlight = u.palette[2].rgb;
    let c_accent = u.palette[3].rgb;

    var col = c_bg * (0.88 + 0.18 * (1.0 - length(global_uv - vec2<f32>(0.5))));
    col = col + c_primary * (smoothstep(0.02, 0.55, d) * 0.85 * u.intensity);
    col = col + mix(c_highlight, c_accent, energy) * (pow(clamp(d * 0.55, 0.0, 1.8), 1.35) * (0.72 + u.audio_high * u.audio_reactivity * 0.55) * u.intensity);

    // Subtle frosted edge highlight for painted obstacles.
    let eps = vec2<f32>(0.0022, 0.0038);
    let o_edge = abs(
        textureSampleLevel(obstacle_tex, lin_sampler, global_uv + vec2<f32>(eps.x, 0.0), 0.0).r -
        textureSampleLevel(obstacle_tex, lin_sampler, global_uv - vec2<f32>(eps.x, 0.0), 0.0).r
    ) + abs(
        textureSampleLevel(obstacle_tex, lin_sampler, global_uv + vec2<f32>(0.0, eps.y), 0.0).r -
        textureSampleLevel(obstacle_tex, lin_sampler, global_uv - vec2<f32>(0.0, eps.y), 0.0).r
    );
    let obs_body = smoothstep(0.20, 0.55, obs);
    col = mix(col, vec3<f32>(0.07, 0.10, 0.16), obs_body * 0.84);
    col = col + mix(c_highlight, c_accent, 0.5) * (o_edge * 0.95);

    if (interact.brush_mode != 0u) {
        let p = vec2<f32>(global_uv.x * u.aspect, global_uv.y);
        let b = vec2<f32>(interact.brush_uv.x * u.aspect, interact.brush_uv.y);
        let dist = length(p - b);
        let radius = max(interact.brush_size, 0.02);
        let ring = exp(-abs(dist - radius) * 180.0);
        let ring_col = select(
            select(vec3<f32>(0.25, 0.85, 0.95), vec3<f32>(0.98, 0.45, 0.35), interact.brush_mode == 2u),
            vec3<f32>(0.95, 0.92, 0.82),
            interact.brush_mode == 3u
        );
        col = col + ring_col * ring * 0.65;
    }

    col = col / (vec3<f32>(1.0) + col * 0.34);
    return vec4<f32>(col, 1.0);
}

@fragment
fn fs_overlay(in: VsOut) -> @location(0) vec4<f32> {
    let global_uv = u.uv_offset + in.uv * u.uv_scale;
    let s = textureSampleLevel(trail_tex, lin_sampler, global_uv, 0.0);
    let d = clamp(s.r * (0.75 + u.intensity * 0.45), 0.0, 5.0);
    let energy = clamp(s.g * 0.65, 0.0, 1.0);

    let c_primary = u.palette[1].rgb;
    let c_highlight = u.palette[2].rgb;
    let c_accent = u.palette[3].rgb;

    let mask = smoothstep(0.03, 0.65, d);
    var col = c_primary * (smoothstep(0.02, 0.55, d) * 0.90 * u.intensity);
    col = col + mix(c_highlight, c_accent, energy) * (pow(clamp(d * 0.55, 0.0, 1.8), 1.35) * (0.75 + u.audio_high * u.audio_reactivity * 0.55) * u.intensity);
    col = col / (vec3<f32>(1.0) + col * 0.30);

    let alpha = clamp(mask * clamp(interact.overlay_opacity, 0.0, 1.0), 0.0, 1.0);
    return vec4<f32>(col * alpha, alpha);
}
