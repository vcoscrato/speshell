// The smooth turbulence that bends the whole of Wind.

vec4 draw() {
    vec2 rel = u.field.xy + uv * u.field.zw - u.center;
    return vec4(swirl(rel / (1.6 * min(u.axes.x, u.axes.y)), time * 0.3) * u.turbulence, 0.0, 1.0);
}
