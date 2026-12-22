#version 440
// Fills the picture for a theme's painting, whose own header takes its input by this name.
layout(location = 0) out vec2 qt_TexCoord0;

void main() {
    qt_TexCoord0 = vec2(gl_VertexID >> 1, 1 - (gl_VertexID & 1));
    gl_Position = vec4(qt_TexCoord0 * 2.0 - 1.0, 0.0, 1.0);
}
