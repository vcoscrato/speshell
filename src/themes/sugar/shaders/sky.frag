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
Air AIR = Air(rgb(255, 251, 230),
        vec3[](rgb(255, 236, 210), rgb(255, 210, 207), rgb(243, 182, 211), rgb(195, 164, 223), rgb(143, 140, 210)),
        vec3[](rgb(255, 245, 234), rgb(251, 180, 208), rgb(169, 166, 228)),
        vec3[](rgb(242, 169, 196), rgb(249, 205, 214), rgb(255, 245, 234)), rgb(255, 240, 220), false);
#else
Air AIR = Air(rgb(255, 240, 216),
        vec3[](rgb(217, 138, 166), rgb(150, 96, 138), rgb(95, 66, 114), rgb(60, 43, 82), rgb(39, 27, 56)),
        vec3[](rgb(249, 211, 220), rgb(154, 106, 148), rgb(92, 65, 104)),
        vec3[](rgb(122, 74, 90), rgb(78, 47, 51), rgb(47, 28, 26)), rgb(249, 185, 204), true);
#endif

// Hills of cream.
float land(float x, int layer) {
    float f = float(layer);
    x *= SPREAD.x;
    return (0.06 + 0.05 * (2.0 - f) + 0.10 * billows(x + f * 2.3, 1.7, 12.0 + f)) * SPREAD.y;
}

void main() {
    vec2 q = here();
    vec3 col = heaven(q, AIR);
    clouds(col, q, AIR);
    ground(col, q, AIR);
    fragColor = vec4(col, 1.0);
}
