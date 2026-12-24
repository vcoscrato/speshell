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
Air AIR = Air(rgb(255, 243, 214),
        vec3[](rgb(239, 220, 184), rgb(220, 217, 211), rgb(204, 208, 210), rgb(185, 191, 194), rgb(165, 172, 176)),
        vec3[](rgb(255, 255, 255), rgb(236, 238, 238), rgb(192, 197, 200)),
        vec3[](rgb(150, 156, 159), rgb(168, 172, 174), rgb(187, 189, 190)), rgb(255, 255, 255), false);
#else
Air AIR = Air(rgb(243, 233, 208),
        vec3[](rgb(106, 103, 99), rgb(80, 82, 84), rgb(62, 64, 67), rgb(47, 49, 52), rgb(34, 36, 39)),
        vec3[](rgb(211, 212, 212), rgb(123, 126, 128), rgb(77, 80, 83)),
        vec3[](rgb(85, 88, 90), rgb(64, 66, 68), rgb(43, 44, 45)), rgb(217, 203, 165), true);
#endif

// Banks of cloud, one behind the other.
float land(float x, int layer) {
    float f = float(layer);
    x *= SPREAD.x;
    return (0.10 + 0.055 * (2.0 - f) + 0.07 * billows(x + f * 1.7, 2.6 + f, 5.0 + f)) * SPREAD.y;
}

void main() {
    vec2 q = here();
    vec3 col = heaven(q, AIR);
    clouds(col, q, AIR);
    ground(col, q, AIR);
    fragColor = vec4(col, 1.0);
}
