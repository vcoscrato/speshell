#version 440
// Qt Quick's default ShaderEffect vertex shader: the item's quad (or grid) in its own
// pixels, placed by qt_Matrix, with qt_TexCoord0 running 0..1 across it.
layout(location = 0) in vec4 qt_Vertex;
layout(location = 1) in vec2 qt_MultiTexCoord0;
layout(location = 0) out vec2 qt_TexCoord0;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
} u;
out gl_PerVertex { vec4 gl_Position; };

void main() {
    qt_TexCoord0 = qt_MultiTexCoord0;
    gl_Position = u.qt_Matrix * qt_Vertex;
}
