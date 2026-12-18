// Shared geometry for the stone slab and its fragments.
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec4 rect, panel;
    float radius, ground;
    vec2 offset;
    float cracks, crumble, rows;
    vec4 cLight, cMid, cDark, cEdge;
} u;
#include "../../fx/shaders/common.glsl"

const float CHUNK = 64.0;
const float JIT = 0.9;
const float W = 0.8;
const float CRUMB_COLUMN = 30.0;
const int CRUMB_COLUMNS = 42;

vec2 chunkSite(vec2 cell) { return (cell + 0.5 + (hash2(cell) - 0.5) * JIT) * CHUNK; }

vec2 impact() { return vec2(u.panel.x + u.panel.z * 0.5, u.panel.y + u.panel.w); }


// Shed the upper stones first so the shell can show the query while the rest falls.
float chunkStart(vec2 site) {
    float depth = clamp((site.y - u.panel.y) / u.panel.w, 0.0, 1.0);
    return 0.74 * depth + 0.26 * hash(site * 0.031);
}

float chunkAge(vec2 site) { return clamp((u.crumble * (1.0 + W) - chunkStart(site)) / W, 0.0, 1.0); }

vec4 crumb(float ci, float k, out float fade) {
    vec2 h = hash2(vec2(ci, k + 3.0));
    vec2 start = vec2((ci + h.x) * CRUMB_COLUMN, u.panel.y + 12.0 + h.y * (u.panel.w - 24.0));
    float age = (u.crumble * (1.0 + W) - chunkStart(start)) * 0.9;
    bool shows = age > 0.0 && age <= 0.75 && u.crumble < 1.0
        && start.x > u.panel.x + 4.0 && start.x < u.panel.x + u.panel.z - 4.0;
    fade = shows ? 1.0 - smoothstep(0.55, 0.75, age) : 0.0;
    vec2 pos = start + vec2((h.x - 0.5) * 40.0 * age, 900.0 * age * age);
    return vec4(pos, age * 9.0 + h.x * 6.0, mix(1.6, 3.4, hash(vec2(ci, k + 9.0))));
}
