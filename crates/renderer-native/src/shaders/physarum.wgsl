// Substrata — Physarum Slime Mold GPU Compute & Display Shader
// Up to 500,000 autonomous agents sense a ping-pong pheromone trail texture,
// steer around painted obstacles, react to cursor Vortex/Repel fields & audio FFT,
// and deposit trails into an atomic accumulation buffer diffused in a second pass.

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

struct Agent {
    pos: vec2<f32>,
    angle: f32,
    species: f32,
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
var<storage, read_write> agents: array<Agent>;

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

fn sample_trail_score(uv: vec2<f32>) -> f32 {
    let wrapped = fract(uv + vec2<f32>(1.0));
    let t = textureSampleLevel(trail_tex, lin_sampler, wrapped, 0.0).r;
    let obs = textureSampleLevel(obstacle_tex, lin_sampler, wrapped, 0.0).r;
    return t - obs * 8.0;
}

@compute @workgroup_size(256, 1, 1)
fn cs_agents(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    if (idx >= interact.active_count) {
        return;
    }

    var agent = agents[idx];
    let dims = vec2<f32>(f32(interact.sim_width), f32(interact.sim_height));
    let aspect = dims.x / max(dims.y, 1.0);
    let dt = clamp(interact.dt_sec, 0.004, 0.033);

    // Audio modulation: strictly scaled by audio_reactivity (0.0 = zero reaction to audio).
    let ar = clamp(u.audio_reactivity, 0.0, 2.0);
    let bass = clamp(u.audio_bass, 0.0, 1.0) * ar;
    let mid = clamp(u.audio_mid, 0.0, 1.0) * ar;
    let high = clamp(u.audio_high, 0.0, 1.0) * ar;

    let vf = clamp(interact.vortex_force, 0.1, 3.0);
    let sensor_angle = 0.42 + mid * 0.14 + high * 0.08;
    let sensor_dist = 0.014 + bass * 0.004;
    let turn_speed = (2.6 + mid * 0.9) * u.speed * (0.65 + 0.35 * vf);
    let move_speed = (0.11 + bass * 0.055) * u.speed * (0.55 + 0.45 * vf);

    let dir_fwd = vec2<f32>(cos(agent.angle), sin(agent.angle));
    let dir_l = vec2<f32>(cos(agent.angle - sensor_angle), sin(agent.angle - sensor_angle));
    let dir_r = vec2<f32>(cos(agent.angle + sensor_angle), sin(agent.angle + sensor_angle));

    let inv_aspect = vec2<f32>(1.0 / aspect, 1.0);
    let s_fwd = sample_trail_score(agent.pos + dir_fwd * sensor_dist * inv_aspect);
    let s_l = sample_trail_score(agent.pos + dir_l * sensor_dist * inv_aspect);
    let s_r = sample_trail_score(agent.pos + dir_r * sensor_dist * inv_aspect);

    let rnd = rand01(idx * 1664525u + u32(interact.time * 1000.0) * 1013904223u);

    if (s_fwd > s_l && s_fwd > s_r) {
        agent.angle = agent.angle + (rnd - 0.5) * 0.05;
    } else if (s_fwd < s_l && s_fwd < s_r) {
        agent.angle = agent.angle + (rnd - 0.5) * 2.0 * turn_speed * dt;
    } else if (s_l > s_r) {
        agent.angle = agent.angle - turn_speed * dt * (0.65 + 0.35 * rnd);
    } else if (s_r > s_l) {
        agent.angle = agent.angle + turn_speed * dt * (0.65 + 0.35 * rnd);
    }

    var vel = vec2<f32>(cos(agent.angle), sin(agent.angle)) * move_speed;

    // Gentle passive cursor attraction when brush mode is off.
    if (u.cursor_reactivity > 0.01 && interact.brush_mode == 0u) {
        let to_cur = (u.cursor_uv - agent.pos) * vec2<f32>(aspect, 1.0);
        let d = length(to_cur);
        if (d > 0.004 && d < 0.28) {
            let pull = exp(-d * 7.5) * 0.09 * u.cursor_reactivity;
            let tang = vec2<f32>(-to_cur.y, to_cur.x) / d;
            vel = vel + (to_cur / d * 0.55 + tang * 0.45) * pull;
        }
    }

    // Active Vortex / Repel interactive brush funnel (paint_flags bit 0 = 1u).
    if ((interact.paint_flags & 1u) != 0u && (interact.brush_mode == 1u || interact.brush_mode == 2u)) {
        let to_b = (interact.brush_uv - agent.pos) * vec2<f32>(aspect, 1.0);
        let d = max(length(to_b), 0.006);
        let rad = max(interact.brush_size * 3.4, 0.14);
        if (d < rad) {
            let falloff = pow(1.0 - d / rad, 1.4);
            let dir_n = to_b / d;
            let tang = vec2<f32>(-dir_n.y, dir_n.x);
            if (interact.brush_mode == 1u) {
                vel = vel + (dir_n * 0.42 + tang * 0.95) * falloff * 0.72 * vf;
            } else {
                vel = vel + (-dir_n * 1.15 + tang * 0.25) * falloff * 0.85 * vf;
            }
            agent.angle = atan2(vel.y, vel.x);
        }
    }

    var next_pos = agent.pos + vel * inv_aspect * dt;
    let wrapped_next = fract(next_pos + vec2<f32>(1.0));
    let obs_hit = textureSampleLevel(obstacle_tex, lin_sampler, wrapped_next, 0.0).r;

    if (obs_hit > 0.25) {
        // Compute obstacle surface normal from neighbor samples and reflect agent cleanly.
        let eps = 2.0 / dims;
        let ox = textureSampleLevel(obstacle_tex, lin_sampler, fract(wrapped_next + vec2<f32>(eps.x, 0.0)), 0.0).r
            - textureSampleLevel(obstacle_tex, lin_sampler, fract(wrapped_next - vec2<f32>(eps.x, 0.0)), 0.0).r;
        let oy = textureSampleLevel(obstacle_tex, lin_sampler, fract(wrapped_next + vec2<f32>(0.0, eps.y)), 0.0).r
            - textureSampleLevel(obstacle_tex, lin_sampler, fract(wrapped_next - vec2<f32>(0.0, eps.y)), 0.0).r;
        let g = vec2<f32>(ox, oy);
        let glen = length(g);
        if (glen > 1e-4) {
            let n = g / glen;
            let dvec = vec2<f32>(cos(agent.angle), sin(agent.angle));
            let refl = dvec - 2.0 * dot(dvec, n) * n;
            agent.angle = atan2(refl.y, refl.x) + (rnd - 0.5) * 0.35;
        } else {
            agent.angle = agent.angle + 3.1415926 + (rnd - 0.5) * 0.6;
        }
        next_pos = agent.pos;
    }

    agent.pos = fract(next_pos + vec2<f32>(1.0));
    agents[idx] = agent;

    let px = u32(clamp(agent.pos.x * dims.x, 0.0, dims.x - 1.0));
    let py = u32(clamp(agent.pos.y * dims.y, 0.0, dims.y - 1.0));
    let cell = py * interact.sim_width + px;

    // Fixed-point deposit normalized by agent density and smoothly scaled by audio reactivity.
    let density_norm = pow(clamp(interact.sim_density, 0.5, 2.0), -0.45);
    let audio_dep_scale = 1.0 + clamp(bass * 0.35 + high * 0.15, 0.0, 0.85);
    let strength = u32(clamp(
        20.0 * audio_dep_scale * density_norm * clamp(u.intensity, 0.25, 1.8),
        5.0,
        88.0
    ));
    atomicAdd(&deposit[cell], strength);
}

@compute @workgroup_size(8, 8, 1)
fn cs_diffuse(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= interact.sim_width || gid.y >= interact.sim_height) {
        return;
    }

    let w = i32(interact.sim_width);
    let h = i32(interact.sim_height);
    let cx = i32(gid.x);
    let cy = i32(gid.y);

    // 3x3 weighted diffusion across ping-pong trail texture.
    var sum = 0.0;
    var sum_species = 0.0;
    for (var dy = -1; dy <= 1; dy = dy + 1) {
        for (var dx = -1; dx <= 1; dx = dx + 1) {
            let sx = (cx + dx + w) % w;
            let sy = (cy + dy + h) % h;
            let val = textureLoad(trail_tex, vec2<i32>(sx, sy), 0);
            let wt = select(select(1.0, 1.5, dx == 0 || dy == 0), 2.5, dx == 0 && dy == 0);
            sum = sum + val.r * wt;
            sum_species = sum_species + val.g * wt;
        }
    }
    let diffused = sum / 12.5;
    let diff_g = sum_species / 12.5;

    let cell = gid.y * interact.sim_width + gid.x;
    let raw_dep = atomicExchange(&deposit[cell], 0u);
    let dep = f32(raw_dep) * 0.0060;

    let ar = clamp(u.audio_reactivity, 0.0, 2.0);
    let bass = clamp(u.audio_bass, 0.0, 1.0) * ar;
    let high = clamp(u.audio_high, 0.0, 1.0) * ar;

    let obs = textureLoad(obstacle_tex, vec2<i32>(cx, cy), 0).r;
    let decay = 0.912 - clamp(bass * 0.008, 0.0, 0.018);
    let next_trail = clamp((diffused + dep) * decay, 0.0, 3.6) * (1.0 - smoothstep(0.22, 0.45, obs));
    let next_g = clamp((diff_g + dep * (0.32 + 0.32 * clamp(high, 0.0, 1.2))) * 0.895, 0.0, 2.4)
        * (1.0 - smoothstep(0.22, 0.45, obs));

    textureStore(trail_out, vec2<i32>(cx, cy), vec4<f32>(next_trail, next_g, obs, 1.0));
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
    let trail_sample = textureSampleLevel(trail_tex, lin_sampler, global_uv, 0.0);
    let obs = textureSampleLevel(obstacle_tex, lin_sampler, global_uv, 0.0).r;

    let d = log(1.0 + trail_sample.r * (0.78 + u.intensity * 0.42)) * 1.42;
    let shimmer = clamp(trail_sample.g, 0.0, 1.0);
    let ar = clamp(u.audio_reactivity, 0.0, 2.0);
    let audio_flash = clamp(u.audio_bass * 0.28 + u.audio_high * 0.14, 0.0, 0.55) * ar;

    let c_bg = u.palette[0].rgb;
    let c_primary = u.palette[1].rgb;
    let c_highlight = u.palette[2].rgb;
    let c_accent = u.palette[3].rgb;

    let t1 = smoothstep(0.08, 0.72, d);
    let t2 = smoothstep(0.55, 1.55, d);
    let t3 = smoothstep(1.15, 2.35, d);

    var col = mix(c_bg * 0.85, c_primary, t1);
    col = mix(col, c_highlight, t2 * (0.78 + 0.22 * shimmer));
    col = col + c_accent * (t3 * (0.40 + audio_flash * 0.45) * u.intensity);

    // Subtle organic ambient glow around painted obstacles.
    let eps = vec2<f32>(0.0022, 0.0038);
    let o_edge = abs(
        textureSampleLevel(obstacle_tex, lin_sampler, global_uv + vec2<f32>(eps.x, 0.0), 0.0).r -
        textureSampleLevel(obstacle_tex, lin_sampler, global_uv - vec2<f32>(eps.x, 0.0), 0.0).r
    ) + abs(
        textureSampleLevel(obstacle_tex, lin_sampler, global_uv + vec2<f32>(0.0, eps.y), 0.0).r -
        textureSampleLevel(obstacle_tex, lin_sampler, global_uv - vec2<f32>(0.0, eps.y), 0.0).r
    );
    let obs_body = smoothstep(0.20, 0.55, obs);
    col = mix(col, vec3<f32>(0.08, 0.11, 0.16), obs_body * 0.82);
    col = col + mix(c_highlight, c_accent, 0.45) * (o_edge * 0.95);

    // Translucent brush cursor ring when interactive painting is enabled.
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

    col = col / (vec3<f32>(1.0) + col * 0.42);
    return vec4<f32>(col, 1.0);
}

@fragment
fn fs_overlay(in: VsOut) -> @location(0) vec4<f32> {
    let global_uv = u.uv_offset + in.uv * u.uv_scale;
    let trail_sample = textureSampleLevel(trail_tex, lin_sampler, global_uv, 0.0);
    let d = log(1.0 + trail_sample.r * (0.78 + u.intensity * 0.42)) * 1.42;
    let shimmer = clamp(trail_sample.g, 0.0, 1.0);
    let ar = clamp(u.audio_reactivity, 0.0, 2.0);
    let audio_flash = clamp(u.audio_bass * 0.28 + u.audio_high * 0.14, 0.0, 0.55) * ar;

    let c_primary = u.palette[1].rgb;
    let c_highlight = u.palette[2].rgb;
    let c_accent = u.palette[3].rgb;

    let mask = smoothstep(0.10, 0.85, d);
    let t2 = smoothstep(0.55, 1.55, d);
    let t3 = smoothstep(1.15, 2.35, d);

    var col = mix(c_primary, c_highlight, t2 * (0.78 + 0.22 * shimmer));
    col = col + c_accent * (t3 * (0.45 + audio_flash * 0.45) * u.intensity);
    col = col / (vec3<f32>(1.0) + col * 0.35);

    let alpha = clamp(mask * clamp(interact.overlay_opacity, 0.0, 1.0), 0.0, 1.0);
    return vec4<f32>(col * alpha, alpha);
}
