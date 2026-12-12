#version 440
// fx-check's mock controls: a rounded rectangle, filled and outlined, as a QML Rectangle.
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec2 size;
    float radius;
    float border;
    vec4 fill;
    vec4 stroke;
} u;

void main() {
    vec2 h = u.size * 0.5;
    vec2 p = (qt_TexCoord0 - 0.5) * u.size;
    float r = min(u.radius, min(h.x, h.y));
    vec2 q = abs(p) - h + r;
    float d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
    float inside = clamp(0.5 - d, 0.0, 1.0);
    float ring = u.border > 0.0 ? clamp(d + u.border + 0.5, 0.0, 1.0) : 0.0;
    fragColor = mix(u.fill, u.stroke, ring) * inside * u.qt_Opacity;
}
