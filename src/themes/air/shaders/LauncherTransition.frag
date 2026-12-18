#version 440
// A pair of tapered gusts expose the still panel as they spiral out into the wind.
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec4 area, rect;
    vec2 center;
    float opening, spin;
    vec4 cRing, cShade, cSun;
} u;
layout(binding = 1) uniform sampler2D source;
#include "../../fx/shaders/common.glsl"

void main() {
    vec2 p = u.area.xy + qt_TexCoord0 * u.area.zw;
    vec2 rel = p - u.center;
    vec2 uv = rel / u.rect.zw + 0.5;
    vec4 content = texture(source, clamp(uv, 0.0, 1.0));
    if (any(greaterThan(abs(uv - 0.5), vec2(0.5)))) content = vec4(0.0);

    // Measure the gust in elliptical coordinates, but keep its ink strokes in pixels.
    vec2 axes = u.rect.zw * 0.5;
    vec2 z = rel / axes;
    float r = length(z);
    float travel = u.opening * (1.85 - 0.85 * u.opening);
    vec2 dir = rot(z / max(r, 0.001), -u.spin + 0.86 * r + 0.6);
    float sweep = 2.0 * dir.x * dir.y;
    float taper = smoothstep(-0.78, 0.96, dir.x * dir.x - dir.y * dir.y);
    float edge = travel * (1.83 + 0.25 * sweep + 0.055 * dir.x) - 0.045;
    float d = (edge - r) / max(length(z / axes) / max(r, 0.001), 0.001);
    float strength = smoothstep(0.0, 0.34, travel) * (1.0 - smoothstep(0.70, 1.0, travel));
    float width = (0.5 + 22.0 * taper) * strength;
    float ink = cover(width - abs(d)) * strength;
    // A veil of light catches the first sweep before the eye clears.
    float clear = smoothstep(0.07, 0.64, travel);
    vec4 col = content * cover(d) * clear;
    float veil = (1.0 - clear) * smoothstep(0.02, 0.25, travel);
    col = over(col, mix(u.cShade.rgb, u.cRing.rgb, 0.6), cover(d) * veil * 0.42);
    col = over(col, u.cShade.rgb, ink * (0.22 + 0.34 * taper));
    col = over(col, mix(u.cSun.rgb, u.cRing.rgb, taper), cover(width * 0.32 - abs(d - 0.18 * width)) * strength * 0.92);
    col = over(col, u.cRing.rgb, cover(0.3 + 2.4 * taper - abs(d - 0.83 * width)) * strength * sqrt(taper));
    float wisp = abs(d + 1.7 * width + 10.0 * sweep);
    col = over(col, u.cRing.rgb, cover(2.2 * taper - wisp) * taper * strength);
    fragColor = col * u.qt_Opacity;
}
