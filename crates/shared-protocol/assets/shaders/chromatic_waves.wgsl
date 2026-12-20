// @name Chromatic Waves
// @param wave_freq: float(1.0..12.0 = 4.2) "Wave Frequency"
// @param ribbon_glow: float(0.2..2.5 = 1.15) "Ribbon Glow"
// @param mirror_y: bool(false) "Mirror Vertically"
// @param tint_color: color(#38bdf8) "Accent Tint"

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let global_uv = u.uv_offset + in.uv * u.uv_scale;
    var uv = global_uv;
    if (param_mirror_y()) {
        uv.y = abs(uv.y - 0.5) * 2.0;
    }

    let aspect = max(u.aspect, 0.01);
    let p = vec2<f32>((uv.x - 0.5) * aspect, uv.y - 0.5);
    let cursor_p = vec2<f32>((u.cursor_uv.x - 0.5) * aspect, u.cursor_uv.y - 0.5);
    let c_dist = length(p - cursor_p);

    let freq = param_wave_freq();
    let glow_gain = param_ribbon_glow();
    let tint = param_tint_color().rgb;
    let t = u.time * u.speed * 0.45;
    let spec = sample_spectrum(clamp(global_uv.x, 0.0, 1.0));
    let audio = (u.audio_bass * 0.55 + u.audio_mid * 0.3 + spec * 0.35) * u.audio_reactivity;

    var col = u.palette[0].rgb * (0.7 + 0.5 * (1.0 - global_uv.y));

    for (var i = 0; i < 4; i = i + 1) {
        let fi = f32(i);
        let phase = t * (0.7 + fi * 0.22) + fi * 1.4;
        let wave = sin(p.x * freq + phase + sin(p.x * (freq * 0.45) - t * 0.6) * 0.65)
            * (0.14 + audio * 0.14)
            + (fi - 1.5) * 0.095;
        let ripple = sin(c_dist * 14.0 - u.time * 3.0) * exp(-c_dist * 3.5) * 0.06 * u.cursor_reactivity;
        let d = abs(p.y - wave - ripple);
        let line = exp(-d * (28.0 - min(audio, 1.0) * 8.0)) * glow_gain;
        let pal_col = mix(u.palette[1 + (i % 3)].rgb, tint, 0.35 + 0.15 * sin(fi + t));
        col = col + pal_col * line * (0.48 + audio * 0.35) * u.intensity;
    }

    let obs = textureSampleLevel(obstacle_tex, interact_sampler, global_uv, 0.0).r;
    if (obs > 0.05) {
        col = mix(col, vec3<f32>(0.05, 0.08, 0.12), smoothstep(0.2, 0.6, obs) * 0.72);
    }

    col = col / (vec3<f32>(1.0) + col * 0.35);
    return vec4<f32>(col, 1.0);
}
