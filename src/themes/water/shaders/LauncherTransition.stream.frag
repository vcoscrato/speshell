#version 440
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity, time;
    vec4 rect, panel;
    float radius, gap, flow, speed, tubeWidth;
    vec4 cDeep, cMid, cLight, cFoam;
} u;
layout(binding = 1) uniform sampler2D dropTable;
#include "../../fx/shaders/common.glsl"
#include "Streams.glsl"

float droplet(vec2 p, vec2 q, vec2 v, float size) {
    float sp = length(v);
    vec2 dir = sp > 1.0 ? v / sp : vec2(1.0, 0.0);
    float stretch = 1.0 + clamp(sp / 260.0, 0.0, 1.2);
    vec2 rel = p - q;
    vec2 loc = vec2(dot(rel, dir) / stretch, dot(rel, vec2(-dir.y, dir.x)));
    return size - length(loc);
}

void main() {
    vec2 p = u.rect.xy + qt_TexCoord0 * u.rect.zw;
    vec2 c = u.panel.xy + u.panel.zw * 0.5;
    vec2 h = u.panel.zw * 0.5 + u.gap;
    float r = u.radius + u.gap;
    float P = rrPerimeter(h, r);
    vec2 rel = p - c;
    float s = rrArc(rel, h, r);
    float d0 = sdRoundRect(rel, h, r);
    float t = u.time;
    float w0 = u.tubeWidth * mix(0.5, 1.0, u.flow);
    // ── The streams ──
    float field = -1e3, rimField = -1e3, n = 0.0, along = 0.0, own = 0.0, wOwn = 0.0, thickOwn = 1.0;
    for (int i = 0; i < STREAMS && d0 > -u.gap - 6.0; i++) {
        float fi = float(i);
        vec2 hv = streamHead(fi, t, P);
        float vRel = hv.y / u.speed;
        float len = P * 0.27 * u.flow * mix(0.65, 1.0, clamp(vRel, 0.0, 1.6));
        float thick = w0 * clamp(inversesqrt(max(len, 1.0) / (P * 0.27 * max(u.flow, 0.05))), 0.85, 1.25);
        float behind = mod(hv.x - s, P);
        if (behind > len + 3.0 * thick)
            continue;
        float tt = behind / max(len, 1.0);
        float bulb = 1.0 + 0.4 * exp(-behind / (2.2 * thick)) * (1.0 + 0.3 * sin(t * 13.0 + fi * 2.0));
        float pinch = mix(0.12, 1.0, smoothstep(0.4, 0.95, tt)) * (1.0 + 0.9 * smoothstep(0.8, 1.0, tt));
        float beadPhase = behind / 8.5 + 2.5 * vnoise(vec2(behind / 40.0, fi * 5.0 + 1.0)) - t * 4.0 + fi * 3.0;
        float beads = 1.0 - 0.5 * pinch * (0.5 + 0.5 * sin(beadPhase));
        float swell = 1.0 + 0.2 * sin(behind / 41.0 + t * 2.3 + fi * 5.0)
                    + 0.3 * (vnoise(vec2(behind / 26.0 - t * 1.7, fi * 7.0 + 2.0)) - 0.5);
        float w = thick * sqrt(clamp(behind / (1.2 * thick), 0.0, 1.0))
                * pow(1.0 - smoothstep(0.3, 1.0, tt), 0.65) * bulb * beads * swell;
        float waveSpeed = 210.0;
        float tr = t - behind / waveSpeed;
        float crack = pow(0.5 + 0.5 * sin(tr * 0.47 + fi * 2.9), 10.0);
        float amp = (2.0 + 8.0 * tt) * (1.0 + 2.2 * crack);
        float off = amp * sin((behind - waveSpeed * t) / 31.0 + fi * 1.3)
                  + (vnoise(vec2(behind / 70.0 - t * 0.9, fi * 13.0)) - 0.5) * 12.0 * (0.3 + tt);
        off = max(off, w - u.gap + 2.0);
        float dd = d0 - off;
        float f = w - abs(dd);
        if (f > field) {
            n = dd / max(w, 1.0);
            along = behind;
            own = fi;
            wOwn = w;
            thickOwn = thick;
        }
        field = smax(field, f, 5.0);
        rimField = smax(rimField, f + min(2.0, 0.5 * w) - 0.6, 5.0);
    }
    float inside = cover(field - 0.6);
    float rim = cover(rimField);
    // ── Droplets ──
    float drops = -1e3;
    for (int i = 0; i < STREAMS * DROPS; i++) {
        float x = (float(i) + 0.5) / float(STREAMS * DROPS);
        vec4 d = texture(dropTable, vec2(x, 0.25));
        vec2 rel = p - d.xy;
        float reach = 2.2 * (d.z + 3.0);
        if (d.z <= 0.0 || dot(rel, rel) > reach * reach)
            continue;
        drops = max(drops, droplet(p, d.xy, texture(dropTable, vec2(x, 0.75)).xy, d.z));
    }
    float dropIn = cover(drops), dropRim = cover(drops + 1.5);
    // ── Shading: flat bands across the tube ──
    vec3 col = u.cMid.rgb;
    col = mix(col, u.cDeep.rgb, cover(n - 0.38));
    col = mix(col, u.cLight.rgb, cover(-n - 0.12) * cover(0.86 + n));
    float streak = 0.2 * smoothstep(0.45, 0.75, vnoise(vec2(along / 19.0, own * 9.0)));
    col = mix(col, u.cFoam.rgb, cover(streak - 0.03 - abs(n + 0.48 + 0.14 * sin(along / 23.0))));
    vec2 id = vec2(floor(along / 15.0), own);
    vec2 bub = vec2((fract(along / 15.0) - 0.5) * 15.0, (n - (hash(id) - 0.5) * 0.9) * wOwn);
    float bubble = step(0.7, hash(id + 3.3)) * step(5.0, wOwn);
    col = mix(col, u.cFoam.rgb, bubble * cover(1.7 - length(bub)));
    col = mix(col, u.cFoam.rgb, cover(0.75 * thickOwn - along - 3.0 * n * n) * cover(0.8 - abs(n)));
    vec3 dropCol = mix(u.cDeep.rgb * 0.7, u.cLight.rgb, dropIn);
    vec3 outCol = mix(u.cDeep.rgb * 0.7, col, inside);
    float waterA = rim;
    outCol = mix(dropCol, outCol, waterA);
    float alpha = max(waterA, dropRim);
    fragColor = vec4(outCol * alpha, alpha) * u.qt_Opacity;
}
