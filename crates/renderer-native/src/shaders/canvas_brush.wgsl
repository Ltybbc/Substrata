// Substrata — Interactive Desktop Obstacle Brush Compute Shader
// Accumulates smooth barrier strokes along prev_brush_uv -> brush_uv into an
// Rgba16Float ping-pong mask texture, or clears the canvas when requested.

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

@group(0) @binding(0)
var<uniform> interact: InteractionUniforms;

@group(0) @binding(1)
var obstacle_src: texture_2d<f32>;

@group(0) @binding(2)
var obstacle_dst: texture_storage_2d<rgba16float, write>;

fn dist_to_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let ab = b - a;
    let len_sq = dot(ab, ab);
    if (len_sq < 1e-8) {
        return length(p - b);
    }
    let t = clamp(dot(p - a, ab) / len_sq, 0.0, 1.0);
    return length(p - (a + ab * t));
}

@compute @workgroup_size(8, 8, 1)
fn cs_brush(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= interact.sim_width || gid.y >= interact.sim_height) {
        return;
    }

    let coord = vec2<i32>(i32(gid.x), i32(gid.y));

    // Flag bit 2 (4u): Clear entire obstacle canvas.
    if ((interact.paint_flags & 4u) != 0u) {
        textureStore(obstacle_dst, coord, vec4<f32>(0.0, 0.0, 0.0, 1.0));
        return;
    }

    var mask = textureLoad(obstacle_src, coord, 0).r;

    // Flag bit 1 (2u): Paint obstacle stroke.
    if ((interact.paint_flags & 2u) != 0u) {
        let dims = vec2<f32>(f32(interact.sim_width), f32(interact.sim_height));
        let aspect = dims.x / max(dims.y, 1.0);
        let uv = (vec2<f32>(f32(gid.x), f32(gid.y)) + vec2<f32>(0.5)) / dims;

        let p = vec2<f32>(uv.x * aspect, uv.y);
        let a = vec2<f32>(interact.prev_brush_uv.x * aspect, interact.prev_brush_uv.y);
        let b = vec2<f32>(interact.brush_uv.x * aspect, interact.brush_uv.y);

        let d = dist_to_segment(p, a, b);
        let radius = max(interact.brush_size, 0.015);
        let stroke = 1.0 - smoothstep(radius * 0.45, radius, d);
        mask = clamp(max(mask, stroke), 0.0, 1.0);
    }

    textureStore(obstacle_dst, coord, vec4<f32>(mask, 0.0, 0.0, 1.0));
}
