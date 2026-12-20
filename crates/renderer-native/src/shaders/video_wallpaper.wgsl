// Substrata — Local Video Wallpaper WGSL Shader
// Supports tightly packed BGRA/RGBA and planar NV12 (BT.709 limited-range -> RGB),
// Cover / Fit / Stretch scaling across single or unified multi-monitor canvases,
// plus brightness & saturation color grading.

struct VideoUniforms {
    uv_offset: vec2<f32>,
    uv_scale: vec2<f32>,
    video_aspect: f32,
    canvas_aspect: f32,
    scale_mode: u32,    // 0 = Cover, 1 = Fit, 2 = Stretch
    pixel_format: u32,  // 0 = BGRA8/RGBA8, 1 = NV12
    brightness: f32,
    saturation: f32,
    _pad: vec2<f32>,
};

@group(0) @binding(0)
var<uniform> u: VideoUniforms;
@group(0) @binding(1)
var video_sampler: sampler;
@group(0) @binding(2)
var tex_primary: texture_2d<f32>;
@group(0) @binding(3)
var tex_uv: texture_2d<f32>;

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

fn map_video_uv(global_uv: vec2<f32>) -> vec2<f32> {
    if (u.scale_mode == 2u) {
        return global_uv;
    }

    let safe_vid = max(u.video_aspect, 0.01);
    let safe_can = max(u.canvas_aspect, 0.01);
    let ratio = safe_can / safe_vid;
    var uv = global_uv - vec2<f32>(0.5, 0.5);

    if (u.scale_mode == 0u) {
        // Cover: crop excess axis to fill entire surface without letterboxing.
        if (ratio > 1.0) {
            uv.y = uv.y / ratio;
        } else {
            uv.x = uv.x * ratio;
        }
    } else {
        // Fit: preserve full frame with black bars outside [0..1].
        if (ratio > 1.0) {
            uv.x = uv.x * ratio;
        } else {
            uv.y = uv.y / ratio;
        }
    }

    return uv + vec2<f32>(0.5, 0.5);
}

fn nv12_to_rgb(uv: vec2<f32>) -> vec3<f32> {
    let y_sample = textureSampleLevel(tex_primary, video_sampler, uv, 0.0).r;
    let cbcr = textureSampleLevel(tex_uv, video_sampler, uv, 0.0).rg;

    // BT.709 limited-range conversion (Y in [16..235], Cb/Cr in [16..240]).
    let y = (y_sample - (16.0 / 255.0)) * 1.16438356;
    let u_c = cbcr.x - (128.0 / 255.0);
    let v_c = cbcr.y - (128.0 / 255.0);

    let r = y + 1.79274107 * v_c;
    let g = y - 0.21324861 * u_c - 0.53290933 * v_c;
    let b = y + 2.11240179 * u_c;
    return clamp(vec3<f32>(r, g, b), vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let global_uv = u.uv_offset + in.uv * u.uv_scale;
    let vid_uv = map_video_uv(global_uv);

    if (u.scale_mode == 1u) {
        if (vid_uv.x < 0.0 || vid_uv.x > 1.0 || vid_uv.y < 0.0 || vid_uv.y > 1.0) {
            return vec4<f32>(0.0, 0.0, 0.0, 1.0);
        }
    }

    let clamped_uv = clamp(vid_uv, vec2<f32>(0.0), vec2<f32>(1.0));
    var col: vec3<f32>;
    if (u.pixel_format == 1u) {
        col = nv12_to_rgb(clamped_uv);
    } else {
        col = textureSampleLevel(tex_primary, video_sampler, clamped_uv, 0.0).rgb;
    }

    // Saturation via Rec.709 luminance weights, then brightness multiplier.
    let luma = dot(col, vec3<f32>(0.2126, 0.7152, 0.0722));
    col = mix(vec3<f32>(luma), col, u.saturation);
    col = clamp(col * u.brightness, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(col, 1.0);
}
