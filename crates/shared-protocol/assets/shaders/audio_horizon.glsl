/*{
  "DESCRIPTION": "Audio Horizon",
  "CREDIT": "Substrata",
  "INPUTS": [
    {
      "NAME": "horizonHeight",
      "LABEL": "Horizon Height",
      "TYPE": "float",
      "MIN": 0.2,
      "MAX": 0.8,
      "DEFAULT": 0.46
    },
    {
      "NAME": "waveGain",
      "LABEL": "Waveform Gain",
      "TYPE": "float",
      "MIN": 0.1,
      "MAX": 2.5,
      "DEFAULT": 1.1
    },
    {
      "NAME": "showGrid",
      "LABEL": "Perspective Grid",
      "TYPE": "bool",
      "DEFAULT": true
    },
    {
      "NAME": "sunColor",
      "LABEL": "Sun Color",
      "TYPE": "color",
      "DEFAULT": [0.98, 0.42, 0.28, 1.0]
    }
  ]
}*/

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 res = max(iResolution.xy, vec2(1.0));
    vec2 uv = fragCoord / res;
    float aspect = res.x / res.y;
    vec2 p = (uv - vec2(0.5, horizonHeight)) * vec2(aspect, 1.0);

    float fftLow = texture(iChannel0, vec2(0.08, 0.25)).r;
    float fftMid = texture(iChannel0, vec2(0.32, 0.25)).r;
    float wave = (texture(iChannel0, vec2(uv.x, 0.75)).r - 0.5) * 2.0;

    // Deep twilight sky gradient.
    vec3 skyTop = vec3(0.03, 0.04, 0.10);
    vec3 skyMid = vec3(0.10, 0.06, 0.20);
    vec3 col = mix(skyMid, skyTop, clamp((uv.y - horizonHeight) * 2.2, 0.0, 1.0));

    // Glowing audio-reactive horizon sun.
    float sunDist = length(p - vec2(0.0, 0.16));
    float sunBody = smoothstep(0.24 + fftLow * 0.04, 0.22 + fftLow * 0.04, sunDist);
    float stripes = smoothstep(0.15, 0.55, sin(p.y * 68.0 - iTime * 1.4) * 0.5 + 0.5);
    float sunMask = sunBody * mix(1.0, stripes, smoothstep(0.22, -0.02, p.y));
    vec3 sunGrad = mix(sunColor.rgb * 0.65, vec3(1.0, 0.90, 0.62), clamp(p.y * 3.0 + 0.45, 0.0, 1.0));
    col += sunGrad * sunMask * 1.25;
    col += sunColor.rgb * exp(-sunDist * 3.8) * (0.45 + fftLow * 0.45);

    // Subtle waveform ribbon right along the horizon.
    float waveY = horizonHeight + wave * 0.08 * waveGain;
    float waveGlow = exp(-abs(uv.y - waveY) * 90.0);
    col += mix(vec3(0.20, 0.92, 0.96), sunColor.rgb, 0.35) * waveGlow * 1.3;

    // Perspective synth grid below the horizon.
    if (uv.y < horizonHeight) {
        float depth = max(horizonHeight - uv.y, 0.004);
        float z = 0.22 / depth;
        vec2 gridUv = vec2((uv.x - 0.5) * aspect * z, z + iTime * 1.8);
        vec2 g = abs(fract(gridUv - 0.5) - 0.5);
        float line = smoothstep(0.045, 0.008, min(g.x, g.y));
        float floorFade = smoothstep(0.0, 0.35, horizonHeight - uv.y);
        float fftBar = texture(iChannel0, vec2(abs(uv.x - 0.5) * 1.8, 0.25)).r;
        vec3 floorCol = vec3(0.03, 0.02, 0.06);
        if (showGrid) {
            floorCol += vec3(0.18, 0.85, 0.95) * line * (0.55 + fftBar * 0.8) * (1.0 - floorFade * 0.55);
        }
        floorCol += sunColor.rgb * exp(-depth * 14.0) * (0.42 + fftMid * 0.4);
        col = mix(col, floorCol, smoothstep(horizonHeight, horizonHeight - 0.015, uv.y));
    }

    // Gentle cursor glow when moving mouse.
    vec2 mUv = iMouse.xy / res;
    if (length(iMouse.xy) > 1.0) {
        float md = length((uv - mUv) * vec2(aspect, 1.0));
        col += vec3(0.35, 0.88, 1.0) * exp(-md * 9.0) * 0.22;
    }

    col = col / (vec3(1.0) + col * 0.35);
    fragColor = vec4(col, 1.0);
}
