#version 440
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec2 resolution;
} u;
#include "../../fx/shaders/common.glsl"
#include "../../fx/shaders/landscape.glsl"
#include "../../fx/shaders/sky.glsl"

#ifdef LIGHT
Air AIR = Air(rgb(255, 250, 232),
        vec3[](rgb(240, 238, 248), rgb(224, 216, 242), rgb(202, 200, 238), rgb(166, 190, 230), rgb(134, 174, 222)),
        vec3[](rgb(255, 255, 255), rgb(226, 226, 238), rgb(196, 190, 220)),
        vec3[](rgb(96, 184, 160), rgb(132, 204, 166), rgb(236, 235, 243)), rgb(250, 250, 254), false);

// Trees behind a street, its lawns, and the panel's edge.
float land(float x, int layer) {
    x *= SPREAD.x;
    float h = layer == 0 ? 0.225 + 0.05 * vnoise(vec2(x * 7.0, 2.0)) + 0.022 * abs(sin(x * 19.0)) : layer == 1 ? 0.140 + 0.004 * sin(x * 5.0) : 0.085 + 0.010 * sin(x * 2.4);
    return h * SPREAD.y;
}

float slab(vec2 p, vec2 lo, vec2 hi) { return sdRoundRect(p - (lo + hi) * 0.5, (hi - lo) * 0.5, 0.0); }

// The houses along it, each with a gable, a door and a garden fence.
void street(inout vec3 col, vec2 q) {
    float wide = 0.300 / SPREAD.x, i = floor(q.x / wide), k = mod(i, 4.0), s = 0.092 * SPREAD.y;
    vec2 p = vec2(q.x - (i + 0.5) * wide, q.y - 0.128 * SPREAD.y) / s;
    float px = PX;
    PX = px / s;
    vec3 wall = k < 1.0 ? rgb(255, 238, 196) : k < 2.0 ? rgb(255, 208, 190) : k < 3.0 ? rgb(200, 226, 246) : rgb(226, 212, 246);
    vec3 roof = k < 1.0 ? rgb(196, 108, 128) : k < 2.0 ? rgb(142, 104, 150) : k < 3.0 ? rgb(118, 114, 172) : rgb(40, 140, 124);
    if (mod(i, 2.0) > 0.5)
        p.x = -p.x;
    col = mix(col, wall, fill(slab(p, vec2(-1.05, 0.0), vec2(1.05, 0.64))));
    col = mix(col, roof, fill(max(max(abs(p.x) + (p.y - 0.60) * 0.75 - 1.18, 0.60 - p.y), p.y - 1.02)));
    col = mix(col, roof * 0.85, fill(slab(p, vec2(0.52, 0.95), vec2(0.72, 1.28))));
    float g = abs(p.x + 0.44);
    col = mix(col, roof, fill(max(p.y - 0.80 - (0.50 - g) * 0.85, 0.64 - p.y)));
    col = mix(col, wall, fill(max(g - 0.44, max(-p.y, p.y - 0.70 - (0.44 - g) * 0.85))));
    col = mix(col, k < 2.0 ? rgb(51, 173, 150) : rgb(237, 120, 163), fill(slab(p, vec2(0.24, 0.0), vec2(0.50, 0.46))));
    col = mix(col, rgb(255, 250, 246), fill(min(slab(p, vec2(-0.68, 0.18), vec2(-0.20, 0.50)), slab(p, vec2(0.66, 0.18), vec2(0.94, 0.48)))));
    col = mix(col, rgb(126, 184, 220), fill(max(min(slab(p, vec2(-0.63, 0.23), vec2(-0.25, 0.45)), slab(p, vec2(0.71, 0.23), vec2(0.89, 0.43))), 0.03 - abs(p.x + 0.44))));
    PX = px;
    float post = q.x * SPREAD.x / 0.026, up = q.y - 0.128 * SPREAD.y;
    float fence = min(max((abs(fract(post) - 0.5) - 0.30) * 0.026, up - 0.030 + 0.012 * abs(fract(post) - 0.5)), abs(up - 0.014) - 0.004);
    col = mix(col, rgb(255, 252, 248), fill(fence));
    float h = land(q.x, 2);
    col = mix(col, AIR.rim, fill(q.y - h));
    col = mix(col, AIR.land[2], fill(q.y - h + 0.005));
}
#else
Air AIR = Air(rgb(232, 234, 248),
        vec3[](rgb(226, 104, 158), rgb(162, 64, 128), rgb(102, 44, 104), rgb(62, 32, 80), rgb(34, 20, 52)),
        vec3[](rgb(226, 226, 238), rgb(168, 138, 178), rgb(112, 80, 132)),
        vec3[](rgb(28, 104, 98), rgb(16, 66, 68), rgb(41, 29, 45)), rgb(112, 226, 194), true);

// The near rooftops, which the panel begins under.
float land(float x, int layer) { return (0.085 + 0.010 * sin(x * 2.4)) * SPREAD.y; }

// Rows of buildings with lit windows. Their walls are too steep for the shared ground's edges.
void city(inout vec3 col, vec2 q) {
    for (int l = 0; l < 2; l++) {
        float wide = (l == 0 ? 0.062 : 0.088) / SPREAD.x, i = floor(q.x / wide);
        vec2 h = hash2(vec2(i, float(l) + 3.0));
        float x = q.x - (i + 0.5) * wide, w = wide * mix(0.40, 0.505, h.x);
        float top = (l == 0 ? 0.20 + 0.19 * h.y : 0.13 + 0.17 * h.y) * SPREAD.y;
        float d = max(abs(x) - w, q.y - top);
        if (h.x > 0.55)
            d = min(d, min(max(abs(x) - w * 0.55, q.y - top - 0.020), max(abs(x) - 0.0016, q.y - top - 0.055)));
        vec3 c = AIR.land[l] * (x > w * 0.4 ? 0.84 : 1.0);
        vec2 cell = vec2(w * 2.0 / floor(w * 2.0 / 0.0135), 0.019), g = vec2(x + w, top - 0.010 - q.y) / cell, f = (abs(fract(g) - 0.5)) * cell;
        float on = step(l == 0 ? 0.80 : 0.55, hash(floor(g) + i * 5.0)) * step(0.0, g.y) * step(abs(x), w);
        c = mix(c, rgb(255, 210, 140), fill(max(f.x - 0.0036, f.y - 0.0056)) * on * (l == 0 ? 0.6 : 1.0));
        c = mix(c, AIR.rim, (1.0 - fill(d + 0.0024)) * 0.6);
        c = mix(c, AIR.sky[1], 0.35 * (1.0 - smoothstep(0.04, 0.17, q.y)));
        col = mix(col, c, fill(d));
    }
    float h = land(q.x, 2);
    col = mix(col, AIR.rim, fill(q.y - h));
    col = mix(col, AIR.land[2], fill(q.y - h + 0.005));
}
#endif

void main() {
    vec2 q = here();
    vec3 col = heaven(q, AIR);
    clouds(col, q, AIR);
#ifdef LIGHT
    ground(col, q, AIR);
    PX = 0.75 / u.resolution.y;
    street(col, q);
#else
    PX = 0.75 / u.resolution.y;
    city(col, q);
#endif
    fragColor = vec4(col, 1.0);
}
