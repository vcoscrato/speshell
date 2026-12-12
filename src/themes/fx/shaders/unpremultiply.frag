#version 440
// Slint shows a borrowed texture as straight alpha and multiplies the alpha in itself,
// so an effect's premultiplied picture is divided back, in place: each fragment reads
// only the texel it writes. The picture is half floats, so light brighter than its alpha
// (premultiplied colour above alpha, as a glow adds) divides to more than 1 and keeps it.
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
} u;
layout(binding = 1) uniform sampler2D source;

void main() {
    vec4 c = texelFetch(source, ivec2(gl_FragCoord.xy), 0);
    fragColor = c.a > 0.0 ? vec4(c.rgb / c.a, c.a) : vec4(0.0);
}
