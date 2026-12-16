#version 440
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
} u;
layout(binding = 1) uniform sampler2D source;

void main() {
    vec4 c = texelFetch(source, ivec2(gl_FragCoord.xy), 0);
    fragColor = c.a > 1e-4 ? vec4(min(c.rgb / c.a, vec3(65000.0)), c.a) : vec4(0.0);
}
