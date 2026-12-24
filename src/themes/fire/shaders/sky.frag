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
Air AIR = Air(rgb(255, 240, 184),
        vec3[](rgb(255, 182, 72), rgb(238, 112, 48), rgb(194, 60, 37), rgb(124, 31, 30), rgb(63, 16, 22)),
        vec3[](rgb(255, 180, 94), rgb(142, 44, 34), rgb(79, 21, 24)),
        vec3[](rgb(125, 35, 29), rgb(90, 21, 24), rgb(74, 14, 18)), rgb(255, 138, 48), false);
#else
Air AIR = Air(rgb(255, 217, 160),
        vec3[](rgb(194, 54, 31), rgb(138, 32, 24), rgb(86, 21, 20), rgb(46, 14, 16), rgb(22, 9, 11)),
        vec3[](rgb(224, 96, 58), rgb(94, 28, 25), rgb(46, 16, 18)),
        vec3[](rgb(77, 22, 21), rgb(45, 18, 19), rgb(27, 18, 19)), rgb(255, 106, 58), true);
#endif

// A volcano over low ridges.
float land(float x, int layer) {
    float f = float(layer);
    x *= SPREAD.x;
    float cone = layer == 0 ? 0.42 * pow(max(0.0, 1.0 - abs(x - 1.45) / 0.62), 1.35) : 0.0;
    cone = min(cone, 0.30 + 0.012 * vnoise(vec2(x * 60.0, 1.0)));
    return max(cone, 0.07 + 0.10 * ridge(x + f * 2.0, 1.6, 3.0 + f) - 0.02 * f) * SPREAD.y;
}

void main() {
    vec2 q = here();
    vec3 col = heaven(q, AIR);
    clouds(col, q, AIR);
    ground(col, q, AIR);
    fragColor = vec4(col, 1.0);
}
