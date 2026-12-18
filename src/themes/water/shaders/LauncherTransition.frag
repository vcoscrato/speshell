#version 440
// The captured panel seen through a sheet of water.
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity, time;
    vec4 rect, panel;
    vec2 origin;
    float radius, grow, settle;
    vec4 cDeep, cMid, cLight, cFoam;
} u;
layout(binding = 1) uniform sampler2D source;
#include "../../fx/shaders/common.glsl"

void main() {
    vec2 p = u.rect.xy + qt_TexCoord0 * u.rect.zw;
    vec2 c = u.panel.xy + u.panel.zw * 0.5;
    vec2 rel = p - c;
    // The incoming spiral sends a crest across the pool. Only the moving
    // crest refracts the panel. The water behind it has already cleared.
    vec2 h = u.panel.zw * 0.5;
    float reach = length(h);
    float rd = length(rel);
    vec2 dir = rel / max(rd, 1.0);
    float chop = 9.0 * sin(5.0 * dir.x + u.time * 6.0 + dir.y * 3.0)
               + 16.0 * (vnoise(rel / 48.0 - u.time) - 0.5);
    float front = rd + chop * smoothstep(0.0, 65.0, rd);
    float wake = 1.36 * u.settle * reach - front;
    float wet = 1.0 - smoothstep(-0.06 * reach, 0.22 * reach, wake);
    float wave = exp(-abs(wake) / 24.0) * sin(wake / 9.0);
    float slosh = wet * (chop + 4.0 * sin(rd / 15.0 - u.time * 8.0));
    float rectD = sdRoundRect(rel, h, u.radius) - slosh;
    float orbD = length(rel - u.origin) + chop * u.grow - u.grow * (reach + 45.0);
    float d = max(rectD, orbD);
    float aa = clamp(fwidth(d), 1e-3, 1.5);
    float inside = 1.0 - smoothstep(-aa, aa, d);
    float n1 = vnoise(p / 38.0 + vec2(u.time * 1.3, 0.0));
    float n2 = vnoise(p / 38.0 + vec2(0.0, u.time * 1.1) + 9.0);
    vec2 bend = ((vec2(n1, n2) - 0.5) * 9.0 + dir * wave * 13.0) * wet;
    vec2 uv = (p + bend - u.panel.xy) / u.panel.zw;
    vec4 content = texture(source, clamp(uv, 0.0, 1.0));
    content *= step(sdRoundRect(p + bend - c, u.panel.zw * 0.5, u.radius), 0.0);
    float depth = -d;
    vec3 water = mix(u.cMid.rgb, u.cDeep.rgb, smoothstep(30.0 - aa, 30.0 + aa, depth));
    water = mix(water, u.cLight.rgb, 1.0 - smoothstep(9.0 - aa, 9.0 + aa, depth));
    water = mix(water, u.cFoam.rgb, 1.0 - smoothstep(3.0 - aa, 3.0 + aa, depth));
    vec2 warp = vec2(fbm(p / 110.0 + vec2(u.time * 0.35, 0.0)), fbm(p / 110.0 + vec2(4.0, -u.time * 0.3))) - 0.5;
    vec2 cq = p + (vec2(n1, n2) - 0.5) * 22.0 + warp * 60.0;
    cq += (vec2(vnoise(cq / 26.0 + u.time * 0.6), vnoise(cq / 26.0 + 17.0 - u.time * 0.6)) - 0.5) * 9.0;
    vec2 c1 = voronoiGaps(cq + vec2(u.time * 14.0, -u.time * 9.0), 64.0);
    vec2 c2 = voronoiGaps(rot(cq, 0.9) - vec2(u.time * 8.0, u.time * 12.0) + 40.0, 44.0);
    float crest = n1 + n2;
    float on1 = mix(0.3, 1.0, smoothstep(0.3, 0.7, vnoise(cq / 70.0 + 3.0 + u.time * 0.3)));
    float on2 = smoothstep(0.4, 0.75, vnoise(cq / 55.0 - 7.0 - u.time * 0.25));
    float near1 = 1.0 + 1.4 * (1.0 - smoothstep(0.0, 14.0, c1.y)) + 0.5 * smoothstep(0.8, 1.4, crest);
    float near2 = 1.0 + 1.2 * (1.0 - smoothstep(0.0, 10.0, c2.y));
    float body = smoothstep(8.0, 16.0, depth);
    float glow = cover(3.0 * near1 - c1.x) * on1 * 0.22;
    float line = max(cover(1.0 * near1 - c1.x) * on1 * 0.75, cover(0.8 * near2 - c2.x) * on2 * 0.4);
    water = mix(water, u.cLight.rgb, max(glow, line) * body);
    water = mix(water, u.cFoam.rgb, cover(2.2 - c1.y) * on1 * 0.85 * body);
    // A scalloped lip and a finer second ripple follow the spreading current.
    float lip = wake + (n1 - 0.5) * 9.0;
    float rim = cover(0.8 + 3.0 * n2 - abs(lip));
    float echo = cover(1.3 - abs(lip - 14.0 - 3.0 * n2)) * smoothstep(0.28, 0.67, n1);
    float shine = smoothstep(0.0, 0.13, u.settle) * (1.0 - smoothstep(0.78, 1.0, u.settle));
    float tint = wet * min(1.0, 0.54 + 0.32 * line + 0.44 * (1.0 - smoothstep(6.0, 32.0, depth)));
    vec4 col = over(content, water, tint) * inside;
    float foam = (mix(0.18, 0.96, smoothstep(0.23, 0.74, n1)) * rim + 0.56 * echo) * shine * inside;
    col = over(col, u.cFoam.rgb, foam);

    // Small beads detach from the rim along the expanding wave.
    float angle = atan(dir.y, dir.x + 1e-5);
    float slot = (angle / TAU + 0.5) * 32.0;
    vec2 seed = hash2(vec2(floor(slot), 13.0));
    float phase = clamp((u.settle - 0.25 * seed.x) * 1.45, 0.0, 1.0);
    float spray = sin(phase * 3.14159);
    vec2 bead = vec2((fract(slot) - 0.5) * rd * TAU / 32.0,
                     (rd - (reach + 46.0) * phase - seed.y * 25.0) * 0.68);
    float size = (1.8 + 4.6 * seed.y) * spray;
    float outside = smoothstep(1.0, 8.0, rectD) * shine;
    col = over(col, u.cLight.rgb, cover(size - length(bead)) * outside);
    col = over(col, u.cFoam.rgb, cover(size * 0.46 - length(bead + vec2(0.3, 0.36) * size)) * outside);
    fragColor = col * u.qt_Opacity;
}
