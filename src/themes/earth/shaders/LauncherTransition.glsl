// Shared geometry for the stone slab and its fragments.
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec4 rect, panel;
    float radius, ground;
    vec2 offset;
    float cracks, crumble, rows, columns, count, chunk;
    vec4 cLight, cMid, cDark, cEdge;
} u;
#include "../../fx/shaders/common.glsl"

const float JIT = 0.56;
const float W = 1.05;
const float CRUMB_COLUMN = 30.0;

vec2 chunkSite(vec2 cell) { return u.panel.xy + (cell + 0.5 + (hash2(cell) - 0.5) * JIT) * u.chunk; }

vec2 impact() { return u.panel.xy + u.panel.zw * vec2(0.5, 0.38); }

// Start on the central fault and propagate out towards the base and corners.
float chunkStart(vec2 site) {
    vec2 d = (site - impact()) / u.panel.zw;
    return min(1.0, length(d * vec2(1.04, 1.08)) + 0.19 * hash(site * 0.031));
}

vec4 crumb(float ci, float k, out float fade) {
    vec2 h = hash2(vec2(ci, k + 3.0));
    vec2 start = vec2((ci + h.x) * CRUMB_COLUMN, u.panel.y + 12.0 + h.y * (u.panel.w - 24.0));
    float age = (u.crumble * (1.0 + W) - chunkStart(start)) * 0.68;
    bool shows = age > 0.0 && age <= 0.75 && u.crumble < 1.0
        && start.x > u.panel.x + 4.0 && start.x < u.panel.x + u.panel.z - 4.0;
    fade = shows ? 1.0 - smoothstep(0.55, 0.75, age) : 0.0;
    vec2 pos = start + vec2((h.x - 0.5) * 40.0 * age, 900.0 * age * age);
    return vec4(pos, age * 9.0 + h.x * 6.0, mix(1.6, 3.4, hash(vec2(ci, k + 9.0))));
}
