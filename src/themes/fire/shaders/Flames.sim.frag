#version 440
// Low-resolution flame simulation.
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity, time, dt, emit, frontFuel;
    vec2 offset, resolution;
    vec4 panel;
    float radius;
    vec2 origin;
    float burnR, burnStep, fieldScale, clearBehind, trail, layered, sparse, kindle, douse;
} u;
layout(binding = 1) uniform sampler2D state;
#include "../../fx/shaders/common.glsl"

void main() {
    vec2 uv = qt_TexCoord0;
    vec2 p = u.offset + uv * u.resolution;
    vec2 c = u.panel.xy + u.panel.zw * 0.5;
    float d = sdRoundRect(p - c, u.panel.zw * 0.5, u.radius);
    vec4 here = texture(state, uv);
    float lift = sqrt(u.fieldScale) * (1.0 + 0.7 * u.sparse);
    float rooted = u.emit > 0.0 ? mix(0.3, 1.0, smoothstep(4.0, 50.0, d)) : 1.0;
    vec2 v = vec2(0.0, (-100.0 - 230.0 * here.g) * lift)
           + (curl(p / 190.0, u.time * 0.5) * (60.0 + 90.0 * (1.0 - here.g))
           + curl(p / 70.0, u.time * 1.4) * 60.0 * (1.2 - here.g)) * rooted;
    vec4 prev = texture(state, uv - v * u.dt / u.resolution);
    float back = 0.0;
    if (u.layered > 0.5) {
        vec2 vb = vec2(0.0, -115.0) + curl(p / 120.0 + 9.7, u.time * 0.6) * 75.0 * rooted;
        back = texture(state, uv - vb * u.dt / u.resolution).a;
        back = max(back * exp(-0.5 * u.dt) - 1.25 * u.dt, 0.0);
    }
    float dens = max(prev.r * exp(-0.6 * u.dt) - 1.15 * u.dt, 0.0);
    float heat = max(prev.g - 2.2 * u.dt, 0.0);
    float bf = burnField(p, u.origin, u.fieldScale);
    float spent = u.trail > 0.0 ? smoothstep(u.trail * 0.4, u.trail, u.burnR - bf) : 0.0;
    dens = max(dens - 5.0 * spent * u.dt, 0.0) * exp(-5.0 * spent * u.dt);
    heat = max(heat - 4.0 * spent * u.dt, 0.0);
    float doused = u.douse * smoothstep(-4.0, 8.0, d) * (1.0 + d / 16.0) * u.dt;
    dens = max(dens - 3.0 * doused, 0.0);
    back = max(back - 3.0 * doused, 0.0);
    float dr = d + (vnoise(p / 13.0 + vec2(0.0, u.time * 0.7)) - 0.5) * 8.0;
    float rim = (1.0 - smoothstep(3.0, 14.0, d)) * smoothstep(-1.0, 4.0, dr);
    vec2 rel = p - c;
    vec2 q = abs(rel) - u.panel.zw * 0.5 + u.radius;
    float facing = rel.y < 0.0 ? (q.x > 0.0 && q.y > 0.0 ? q.y / length(q) : step(q.x, q.y)) : 0.0;
    float topBias = smoothstep(0.45, 0.95, facing);
    float s = p.x + (p.y - u.panel.y) * sign(p.x - c.x);
    float base = rim * topBias * mix(1.0, smoothstep(0.0, 40.0, u.burnR - bf), u.kindle);
    float bed = 0.25 + 0.09 * vnoise(vec2(s / 15.0, u.time * 2.2));
    float peaks = vnoise(vec2(s / 17.0, u.time * 1.2)) * 0.7 + vnoise(vec2(s / 7.0, u.time * 2.8)) * 0.3;
    float tongues = smoothstep(0.45, 0.85, peaks) * (0.3 + 0.7 * vnoise(vec2(s / 61.0 + 3.0, u.time * 0.45)));
    tongues *= 0.55 + 0.45 * smoothstep(0.2, 0.75, vnoise(vec2(s / 5.0, u.time * 3.6)));
    float src = base * (bed * smoothstep(0.0, 0.5, u.emit) + 0.62 * tongues * u.emit);
    float srcHeat = base * min(1.0, 0.52 + 0.65 * tongues) * min(1.0, 2.0 * u.emit);
    float strength = base * (bed + 0.62 * tongues);
    if (u.layered > 0.5) {
        float far = vnoise(vec2(s / 19.0 + 11.0, u.time * 0.8)) * 0.7 + vnoise(vec2(s / 8.0 + 5.0, u.time * 2.1)) * 0.3;
        float farTongues = smoothstep(0.48, 0.85, far) * (0.45 + 0.55 * vnoise(vec2(s / 47.0 + 8.0, u.time * 0.35)));
        back = max(back, base * (0.22 + 0.7 * farTongues) * u.emit);
    }
    float sparse = max(smoothstep(1.5, 4.0, u.fieldScale), u.sparse);
    float ahead = bf - u.burnR + 6.0;
    float onFront = (1.0 - smoothstep(4.0, 26.0, max(ahead, -ahead - u.burnStep))) * (1.0 - smoothstep(2.0, 10.0, dr));
    float grain = mix(1.0, 1.35, sparse);
    float patches = vnoise(p / (vec2(20.0, 34.0) * grain) + vec2(0.0, u.time * 0.9)) * 0.7
                  + vnoise(p / (vec2(8.0, 15.0) * grain) - vec2(0.0, u.time * 2.0)) * 0.3;
    float frontJets = smoothstep(mix(0.38, 0.45, sparse), mix(0.68, 0.7, sparse), patches);
    float frontSrc = onFront * (mix(0.25, 0.16, sparse) + mix(0.75, 0.84, sparse) * frontJets) * u.frontFuel;
    if (frontSrc > src) {
        src = frontSrc;
        srcHeat = onFront * (0.25 + 0.6 * frontJets) * u.frontFuel;
        strength = u.frontFuel;
    }
    float caught = smoothstep(-0.03, 0.03, src - dens);
    float carried = mix(prev.b, strength, caught);
    dens = max(dens, src);
    heat = max(heat, srcHeat);
    float reach = mix(12.0, 2.0, step(1e-3, u.emit));
    float behind = u.clearBehind * (1.0 - smoothstep(-8.0, reach, dr)) * smoothstep(35.0, 75.0, u.burnR - bf);
    dens *= 1.0 - behind;
    heat *= 1.0 - behind;
    back *= 1.0 - behind;
    fragColor = vec4(dens, heat, carried, back);
}
