#version 440
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity, time;
    vec2 offset, resolution;
    vec4 cCore, cMid, cOuter, cEdge, cBack, cBackHot;
} u;
layout(binding = 1) uniform sampler2D state;
#include "../../fx/shaders/common.glsl"

void main() {
    vec2 p = u.offset + qt_TexCoord0 * u.resolution;
    vec4 s = texture(state, qt_TexCoord0);
    float detail = 0.0;
    if (max(s.r, s.a) > 0.1)
        detail = fbm(vec2(p.x / 22.0, p.y / 30.0 + u.time * 3.0)) - 0.5;
    float thin = 1.0 - smoothstep(0.15, 0.55, s.r);
    float cold = 1.0 - smoothstep(0.0, 0.25, s.g);
    float fuel = s.r - 0.2 * cold;
    float f = fuel + detail * mix(0.04, 0.16, thin);
    float life = 0.2 + (fuel - 0.2) * 0.8 / (clamp(s.b, 0.47, 1.0) - 0.2);
    float h = s.g;
    float a = band(f, 0.20);
    vec4 col = mix(u.cEdge, u.cOuter, band(f, 0.235));
    col = mix(col, u.cMid, band(h, 0.5) * band(life, 0.42));
    col = mix(col, u.cCore, band(h, 0.78) * band(life, 0.62));
    float fb = s.a + detail * mix(0.06, 0.2, 1.0 - smoothstep(0.15, 0.55, s.a));
    float ab = band(fb, 0.20);
    vec4 back = vec4(mix(u.cBack.rgb, u.cBackHot.rgb, band(fb, 0.5)), 1.0) * ab;
    fragColor = over(back, col.rgb, a) * u.qt_Opacity;
}
