#version 440
layout(location = 0) in vec4 qt_Vertex;
layout(location = 1) in vec2 qt_MultiTexCoord0;
layout(location = 0) out vec4 v;
layout(location = 1) out vec4 piece;
layout(location = 2) out vec4 ray0;
layout(location = 3) out vec4 ray1;
layout(location = 4) out vec4 ray2;
layout(location = 5) out vec4 ray3;
layout(location = 6) out vec4 bends;
layout(location = 7) out vec4 edges0;
layout(location = 8) out vec4 edges1;
layout(location = 9) out float altitude;
#define VERTEX_SHADER
#include "LauncherTransition.glsl"

vec4 ray(float fi, out float bend) {
    float len = length(u.panel.zw) * 0.62;
    float a = 0.48 + fi * 1.52 + (hash(vec2(fi, 1.7)) - 0.5) * 0.96;
    float L = len * mix(0.62, 0.92, hash(vec2(fi, 2.9)));
    float at = L * mix(0.3, 0.55, hash(vec2(fi, 4.1)));
    bend = zig(at / 34.0, fi) * 16.0 + zig(at / 9.0, fi + 7.0) * 4.0;
    return vec4(cos(a), sin(a), L, hash(vec2(fi, 5.3)) < 0.5 ? -at : at);
}

// Distances to the cell bisectors are linear, so interpolate them across
// each moving quad instead of searching for fragments in screen space.
float side(vec2 local, vec2 site, vec2 cell) {
    vec2 delta = chunkSite(cell) - site;
    return dot(0.5 * delta - local, normalize(delta));
}

void main() {
    float row = floor(qt_MultiTexCoord0.y * (u.rows - 1.0) + 0.5);
    float slot = floor(row / 4.0);
    float corner = row - slot * 4.0;
    vec4 box = u.rect.xyxy + vec4(0.0, 0.0, u.rect.zw);
    v = vec4(0.0);
    piece = vec4(0.0);
    ray0 = ray1 = ray2 = ray3 = vec4(0.0);
    bends = vec4(0.0);
    edges0 = edges1 = vec4(0.0);
    vec2 site = vec2(0.0), cell = vec2(0.0), center = vec2(0.0);
    float angle = 0.0, scale = 1.0;
    if (slot > 0.5 && slot <= u.count) {
        ray0 = ray(0.0, bends.x);
        ray1 = ray(1.0, bends.y);
        ray2 = ray(2.0, bends.z);
        ray3 = ray(3.0, bends.w);
        float n = u.count - slot;
        cell = vec2(mod(n, u.columns), floor(n / u.columns)) - 1.0;
        site = chunkSite(cell);
        float delta = u.crumble * (1.0 + W) - chunkStart(site);
        float age = clamp(delta / W, 0.0, 1.0);
        vec2 rnd = hash2(cell + 4.7);
        vec2 dir = (site - impact()) / u.panel.zw;
        // The initial impulse fans the pieces apart. Gravity takes over and
        // the upper pieces tumble in front of the lower ones.
        vec2 velocity = vec2(dir.x * 252.0 + 55.0 * (rnd.x - 0.5), -56.0 + 90.0 * dir.y);
        center = site + u.offset + age * (velocity + vec2(0.0, age * (u.panel.w + 170.0)));
        angle = (rnd.y - 0.5) * 4.8 * age;
        scale = 1.0 - 0.48 * age * age;
        float extent = u.chunk * 1.14 * scale;
        box = age < 1.0 && center.y - extent < u.ground ? vec4(center - extent, center + extent) : vec4(0.0);
        v.zw = vec2(2.0, age);
        piece = vec4(site, smoothstep(-0.18, 0.06, delta) * u.cracks, rnd.x);
    } else if (slot > u.count) {
        float n = slot - u.count - 1.0;
        float k = mod(n, 2.0);
        float fade;
        vec4 c = crumb(floor(u.panel.x / CRUMB_COLUMN) + floor(n / 2.0), k, fade);
        c.xy += u.offset;
        float e = (c.w + 2.4) * 1.4143 + 1.0;
        box = fade > 0.0 && c.y - e < u.ground ? vec4(c.xy - e, c.xy + e) : vec4(0.0);
        v = vec4(0.0, 0.0, 1.0, fade);
        piece = c;
    }
    float x = corner < 0.5 ? box.x : (corner > 2.5 ? box.z : mix(box.x, box.z, qt_MultiTexCoord0.x));
    vec2 p = box.z > box.x ? vec2(x, corner < 1.5 ? box.y : box.w) : vec2(-64.0);
    altitude = u.ground - p.y;
    v.xy = p;
    if (v.z > 1.5) {
        vec2 l = rot(p - center, -angle) / scale;
        v.xy = l + site;
        edges0 = vec4(side(l, site, cell + vec2(-1, -1)), side(l, site, cell + vec2(0, -1)),
                      side(l, site, cell + vec2(1, -1)), side(l, site, cell + vec2(1, 0)));
        edges1 = vec4(side(l, site, cell + vec2(1, 1)), side(l, site, cell + vec2(0, 1)),
                      side(l, site, cell + vec2(-1, 1)), side(l, site, cell + vec2(-1, 0)));
    }
    gl_Position = u.qt_Matrix * vec4(p - u.rect.xy, 0.0, qt_Vertex.w);
}
