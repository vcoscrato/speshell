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
Air AIR = Air(rgb(255, 248, 224),
        vec3[](rgb(247, 234, 216), rgb(227, 235, 236), rgb(203, 223, 228), rgb(178, 208, 217), rgb(152, 191, 204)),
        vec3[](rgb(255, 255, 255), rgb(244, 248, 249), rgb(192, 210, 216)),
        vec3[](rgb(95, 143, 128), rgb(165, 195, 186), rgb(234, 241, 239)), rgb(255, 255, 255), false);
#else
Air AIR = Air(rgb(253, 245, 220),
        vec3[](rgb(92, 133, 135), rgb(60, 103, 108), rgb(38, 76, 82), rgb(23, 53, 59), rgb(13, 33, 38)),
        vec3[](rgb(238, 246, 243), rgb(136, 169, 172), rgb(79, 117, 124)),
        vec3[](rgb(100, 135, 141), rgb(29, 74, 72), rgb(12, 43, 44)), rgb(234, 244, 241), true);
#endif

// Firs in the snow.
float land(float x, int layer) {
    float f = float(layer), cell = 0.11 + 0.04 * f;
    x *= SPREAD.x;
    float h = hash(vec2(floor(x / cell), 5.0 + f)), y = 1.0 - abs(fract(x / cell) - 0.5) * 2.0;
    float fir = floor(y * 4.0) / 4.0 * 0.35 + y * 0.65;
    return (0.08 + 0.02 * vnoise(vec2(x * 4.0, f)) + (layer == 2 ? 0.0 : (0.10 + 0.13 * h) * fir * step(0.25, h))) * SPREAD.y;
}

void main() {
    vec2 q = here();
    vec3 col = heaven(q, AIR);
    clouds(col, q, AIR);
    ground(col, q, AIR);
    fragColor = vec4(col, 1.0);
}
