#version 440
// Draws the captured panel wound into a vortex.
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec4 area, rect;
    vec2 center;
    float wind, spin, reach;
    vec4 cRing;
} u;
layout(binding = 1) uniform sampler2D source;
#include "../../fx/shaders/common.glsl"

void main() {
    vec2 p = u.area.xy + qt_TexCoord0 * u.area.zw;
    vec2 rel = p - u.center;
    float r = length(rel);
    // Unroll from the top. The sheet can flutter below the stationary text.
    float depth = clamp((p.y - u.rect.y) / u.rect.w, 0.0, 1.0);
    float curl = smoothstep(0.36, 0.80, u.wind) + (1.0 - smoothstep(0.36, 0.80, u.wind)) * smoothstep(0.15, 0.9, depth);
    float a = u.wind * curl * 2.4 * u.spin * exp(-r / (0.6 * u.reach));
    vec2 q = mat2(cos(a), -sin(a), sin(a), cos(a)) * rel;
    vec2 uv = (u.center + q - u.rect.xy) / u.rect.zw;
    vec4 content = texture(source, uv);
    content *= step(0.0, uv.x) * step(uv.x, 1.0) * step(0.0, uv.y) * step(uv.y, 1.0);
    vec2 dir = rel / max(r, 1.0);
    float wobble = (vnoise(dir * 1.6 + vec2(u.wind * 2.0, 3.0)) - 0.5) * 0.3 * u.reach;
    float edge = (1.0 - u.wind * mix(0.56, 1.0, curl)) * (u.reach * 1.3 + 60.0) - 30.0 + wobble;
    float x = edge - r;
    float aa = fwidth(x) + 1e-3;
    float shown = smoothstep(-aa, aa, x);
    float ring = (1.0 - smoothstep(6.0 - aa, 6.0 + aa, x)) * shown;
    vec4 col = mix(content, u.cRing * content.a, ring * 0.85);
    fragColor = col * shown * u.qt_Opacity;
}
