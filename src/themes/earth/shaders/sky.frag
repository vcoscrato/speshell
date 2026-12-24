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
Air AIR = Air(rgb(255, 248, 220),
        vec3[](rgb(255, 227, 154), rgb(246, 203, 124), rgb(220, 215, 160), rgb(163, 197, 160), rgb(111, 167, 159)),
        vec3[](rgb(255, 243, 207), rgb(217, 207, 156), rgb(169, 177, 132)),
        vec3[](rgb(123, 163, 108), rgb(165, 189, 142), rgb(211, 220, 191)), rgb(230, 220, 140), false);
#else
Air AIR = Air(rgb(245, 236, 203),
        vec3[](rgb(125, 133, 96), rgb(84, 102, 90), rgb(58, 77, 78), rgb(39, 55, 62), rgb(26, 38, 45)),
        vec3[](rgb(217, 211, 176), rgb(118, 130, 111), rgb(73, 86, 72)),
        vec3[](rgb(99, 95, 66), rgb(76, 68, 51), rgb(58, 48, 34)), rgb(184, 178, 122), true);
#endif

// Pillars of stone over the fields.
float land(float x, int layer) {
    float f = float(layer), pillar = 0.0, cell = 0.17 + 0.05 * f;
    x *= SPREAD.x;
    for (int k = -1; k <= 1; k++) {
        float c = floor(x / cell) + float(k), h = hash(vec2(c, 7.0 + f));
        float middle = (c + 0.2 + 0.6 * hash(vec2(c, 3.0 + f))) * cell;
        float d = abs(x - middle) / (cell * mix(0.28, 0.55, h));
        if (d < 1.0)
            pillar = max(pillar, (0.12 + 0.24 * h) * sqrt(1.0 - pow(d, 2.8)));
    }
    return (0.08 + (layer == 2 ? 0.02 * vnoise(vec2(x * 5.0, 1.0)) : pillar * (1.0 - 0.12 * f))) * SPREAD.y;
}

void main() {
    vec2 q = here();
    vec3 col = heaven(q, AIR);
    clouds(col, q, AIR);
    ground(col, q, AIR);
    fragColor = vec4(col, 1.0);
}
