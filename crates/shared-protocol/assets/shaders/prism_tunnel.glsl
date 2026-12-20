// @name Prism Tunnel
// @param twist_amount: float(0.0..4.0 = 1.6) "Twist Amount"
// @param ring_density: float(2.0..14.0 = 6.5) "Ring Density"
// @param audio_boost: float(0.0..2.5 = 1.2) "Audio Boost"
// @param accent_hue: color(#a855f7) "Prism Accent"

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 res = max(iResolution.xy, vec2(1.0));
    vec2 uv = (fragCoord - 0.5 * res) / res.y;

    float r = max(length(uv), 0.002);
    float angle = atan(uv.y, uv.x);

    float spec = texture(iChannel0, vec2(clamp(abs(angle) / 3.14159, 0.0, 1.0), 0.25)).r;
    float wave = (texture(iChannel0, vec2(fract(angle / 6.28318 + 0.5), 0.75)).r - 0.5) * 2.0;

    float depth = 0.6 / r + iTime * 0.85;
    float twisted = angle + depth * 0.28 * twist_amount;
    float rings = sin(depth * ring_density + spec * 4.0 * audio_boost);
    float petals = cos(twisted * 6.0) * 0.5 + 0.5;

    float glow = exp(-abs(rings) * 3.0) * (0.55 + petals * 0.65);
    float waveRing = exp(-abs(r - (0.34 + wave * 0.08 * audio_boost)) * 28.0);

    vec3 bg = vec3(0.02, 0.025, 0.06);
    vec3 prism = 0.5 + 0.5 * cos(6.28318 * (depth * 0.12 + vec3(0.0, 0.33, 0.67)));
    vec3 col = bg + mix(prism, accent_hue.rgb, 0.45) * glow * (0.65 + spec * 0.8 * audio_boost);
    col += mix(vec3(0.25, 0.90, 0.98), accent_hue.rgb, 0.35) * waveRing * 0.9;
    col *= smoothstep(0.0, 0.14, r);

    col = col / (vec3(1.0) + col * 0.38);
    fragColor = vec4(col, 1.0);
}
