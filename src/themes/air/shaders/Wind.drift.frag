#version 440
// The smooth turbulence that bends the whole of Wind.
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity, time;
    vec2 area, origin, center, axes;
    float turbulence;
} u;
#include "../../fx/shaders/common.glsl"

void main() {
    vec2 rel = u.origin + qt_TexCoord0 * u.area - u.center;
    fragColor = vec4(swirl(rel / (1.6 * min(u.axes.x, u.axes.y)), u.time * 0.3) * u.turbulence, 0.0, 1.0);
}
