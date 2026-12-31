// A painting's last file, for both stages.
#ifdef VERTEX
layout(location = 0) out vec2 place;

void main() {
    place = vec2(gl_VertexID >> 1, 1 - (gl_VertexID & 1));
    gl_Position = vec4(place * 2.0 - 1.0, 0.0, 1.0);
}
#else
layout(location = 0) in vec2 place;
layout(location = 0) out vec4 color;

void main() {
    aspect = resolution.x / resolution.y;
    PX = 1.0 / resolution.y;
    vec2 px = place * resolution;
    color = vec4(paint(vec2(px.x, resolution.y - px.y) / resolution.y), 1.0);
}
#endif
