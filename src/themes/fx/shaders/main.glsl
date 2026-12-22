// Both stages' main(), after the theme's files.
#ifdef VERTEX
void main() {
#ifdef MANY
    u = draws[gl_InstanceID];
#endif
#ifdef MESH
    vec2 p = vertex();
    uv = (p - u.rect.xy) / u.rect.zw;
#else
    // A strip whose triangles meet from the rectangle's top left to its bottom right.
    uv = vec2(gl_VertexID >> 1, 1 - (gl_VertexID & 1));
    vec2 p = u.rect.xy + uv * u.rect.zw;
    if (u.facing != vec2(1.0, 0.0)) {
        vec2 o = (uv - 0.5) * u.rect.zw;
        p = u.rect.xy + u.rect.zw * 0.5 + vec2(u.facing.x * o.x - u.facing.y * o.y, u.facing.y * o.x + u.facing.x * o.y);
    }
#endif
    gl_Position = vec4(p * view.xy + view.zw, 0.0, 1.0);
}
#else
layout(location = 0) out vec4 color;
void main() {
    vec4 c = draw() * u.opacity;
    // Half floats top out at 65504.
    color = !straight ? c : c.a > 1e-4 ? vec4(min(c.rgb / c.a, 65000.0), c.a) : vec4(0.0);
}
#endif
