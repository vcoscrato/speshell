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
Air AIR = Air(rgb(255, 251, 232),
        vec3[](rgb(234, 244, 250), rgb(207, 227, 240), rgb(180, 210, 232), rgb(152, 192, 222), rgb(127, 173, 210)),
        vec3[](rgb(255, 255, 255), rgb(240, 247, 251), rgb(185, 209, 226)),
        vec3[](rgb(127, 168, 200), rgb(180, 207, 226), rgb(219, 232, 241)), rgb(255, 255, 255), false);
#else
Air AIR = Air(rgb(242, 251, 255),
        vec3[](rgb(63, 143, 154), rgb(39, 98, 138), rgb(22, 63, 107), rgb(13, 40, 80), rgb(8, 22, 51)),
        vec3[](rgb(223, 244, 255), rgb(111, 164, 201), rgb(58, 102, 148)),
        vec3[](rgb(122, 166, 204), rgb(42, 82, 122), rgb(11, 33, 56)), rgb(214, 239, 255), true);
#endif

// Ice floes under peaks of snow.
float land(float x, int layer) {
    float f = float(layer);
    x *= SPREAD.x;
    return (0.10 + 0.05 * (2.0 - f) + 0.13 * ridge(x + f * 3.1, 2.4, 9.0 + f) * (layer == 2 ? 0.45 : 1.0)) * SPREAD.y;
}

void main() {
    vec2 q = here();
    vec3 col = heaven(q, AIR);
    clouds(col, q, AIR);
    ground(col, q, AIR);
    fragColor = vec4(col, 1.0);
}
