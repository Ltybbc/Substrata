// Substrata — Bioluminescent Field WGSL Shader
// Deep organic field of glowing particles, cellular filaments, cursor gravity, and audio pulse.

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
    out.uv = vec2<f32>((p.x + 1.0) * 0.5, (1.0 - p.y) * 0.5);
    return out;
}

fn hash22(p: vec2<f32>) -> vec2<f32> {
    let p3 = fract(vec3<f32>(p.x, p.y, p.x) * vec3<f32>(0.1031, 0.1030, 0.0973));
    let p3d = p3 + dot(p3, p3.yzx + 33.33);
    return fract((p3d.xx + p3d.yz) * p3d.zy);
}

fn sample_spectrum(x: f32) -> f32 {
    let idx = clamp(i32(x * 63.0), 0, 63);
    let v = u.spectrum[idx / 4];
    let comp = idx % 4;
    if (comp == 0) { return v.x; }
    if (comp == 1) { return v.y; }
    if (comp == 2) { return v.z; }
    return v.w;
}

struct FieldSample {
    dist_min: f32,
    edge: f32,
    cell_seed: f32,
};

fn bio_layer(uv: vec2<f32>, scale: f32, t: f32, cursor_p: vec2<f32>) -> FieldSample {
    let gv = uv * scale;
    let id = floor(gv);
    let f = fract(gv);

    var d1 = 8.0;
    var d2 = 8.0;
    var best_seed = 0.0;

    for (var dy = -1; dy <= 1; dy = dy + 1) {
        for (var dx = -1; dx <= 1; dx = dx + 1) {
            let neighbor = vec2<f32>(f32(dx), f32(dy));
            let cell_id = id + neighbor;
            let rnd = hash22(cell_id);

            // Organic orbital drift per node.
            var node = neighbor + 0.5 + 0.36 * sin(t * (0.6 + rnd.x * 0.8) + rnd * 6.2831);

            // Gravitational pull + swirl toward cursor in scaled space.
            let world_node = (id + node) / scale;
            let to_cur = cursor_p - world_node;
            let c_len = length(to_cur);
            let pull = exp(-c_len * 2.8) * 0.32 * u.cursor_reactivity;
            let swirl = vec2<f32>(-to_cur.y, to_cur.x) * pull * 0.5;
            node = node + (to_cur * pull + swirl) * scale;

            let diff = node - f;
            let dist = length(diff);
            if (dist < d1) {
                d2 = d1;
                d1 = dist;
                best_seed = rnd.x;
            } else if (dist < d2) {
                d2 = dist;
            }
        }
    }

    var res: FieldSample;
    res.dist_min = d1;
    res.edge = d2 - d1;
    res.cell_seed = best_seed;
    return res;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let global_uv = u.uv_offset + in.uv * u.uv_scale;
    let t = u.time * u.speed * 0.55;

    var p = vec2<f32>((global_uv.x - 0.5) * u.aspect, global_uv.y - 0.5);
    let cursor_p = vec2<f32>((u.cursor_uv.x - 0.5) * u.aspect, u.cursor_uv.y - 0.5);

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

    let spec = sample_spectrum(clamp(global_uv.x, 0.0, 1.0));
    let audio_pulse = (u.audio_bass * 0.5 + u.audio_mid * 0.35 + spec * 0.3) * u.audio_reactivity;

    // Two parallax cellular layers: deep filaments + bright foreground spores.
    let layer_far = bio_layer(p + vec2<f32>(t * 0.03, -t * 0.02), 3.4, t * 0.7, cursor_p);
    let layer_near = bio_layer(p + vec2<f32>(-t * 0.045, t * 0.025), 6.2, t * 1.05, cursor_p);

    let c_bg = u.palette[0].rgb;
    let c_primary = u.palette[1].rgb;
    let c_highlight = u.palette[2].rgb;
    let c_accent = u.palette[3].rgb;

    var col = c_bg * (0.85 + 0.25 * (1.0 - length(p) * 0.5));

    // Glowing neural/mycelial filaments along Voronoi cell edges.
    let filament_far = exp(-layer_far.edge * (11.0 - min(audio_pulse, 1.2) * 2.5));
    let filament_near = exp(-layer_near.edge * 16.0);

    // Bioluminescent particle cores.
    let pulse_far = 0.7 + 0.3 * sin(u.time * 1.6 + layer_far.cell_seed * 12.0);
    let pulse_near = 0.65 + 0.35 * sin(u.time * 2.4 + layer_near.cell_seed * 19.0);
    let core_far = exp(-layer_far.dist_min * (8.5 - u.audio_mid * u.audio_reactivity * 2.0)) * pulse_far;
    let core_near = exp(-layer_near.dist_min * (13.0 - u.audio_high * u.audio_reactivity * 3.0)) * pulse_near;

    let energy = (1.0 + audio_pulse * 0.9) * u.intensity;
    col = col + c_primary * (filament_far * 0.52 * energy);
    col = col + c_accent * (filament_near * 0.36 * (1.0 + u.audio_bass * u.audio_reactivity * 0.8) * u.intensity);
    col = col + c_highlight * (core_far * 0.85 * energy + core_near * 1.15 * energy);

    // Cursor gravitational energy lens.
    let c_dist = length(p - cursor_p);
    let lens = exp(-c_dist * 4.5) * 0.35 * u.cursor_reactivity;
    col = col + mix(c_highlight, c_accent, 0.5) * lens;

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

    col = col / (vec3<f32>(1.0) + col * 0.32);
    return vec4<f32>(col, 1.0);
}
