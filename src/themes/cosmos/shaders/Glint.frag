// A star glint: a round core with a soft halo and four tapering rays, two long and two short.

float rays(vec2 q, float len) {
    vec2 a = abs(q);
    return exp(-a.y * 90.0) * max(0.0, 1.0 - a.x / len) + exp(-a.x * 90.0) * max(0.0, 1.0 - a.y / len);
}

vec4 draw() {
    vec2 q = uv * 2.0 - 1.0;
    float d = length(q);
    float c = cos(u.spin), s = sin(u.spin);
    vec2 r = vec2(c * q.x - s * q.y, s * q.x + c * q.y);
    vec2 r45 = vec2(r.x - r.y, r.x + r.y) * 0.7071068;
    float k = u.k;
    float core = 1.0 - smoothstep(0.05 * k, 0.09 * k + 0.01, d);
    float halo = exp(-d * d / max(0.06 * k * k, 1e-4)) * 0.6;
    float ray = rays(r, 0.95 * k) + 0.5 * rays(r45, 0.45 * k);
    float glow = clamp(halo + ray, 0.0, 1.0) * k;
    float white = clamp(core + ray * ray * 0.6, 0.0, 1.0) * k;
    vec4 col = vec4(theme.yellow, 1.0) * glow;
    col = over(col, hot, white);
    return col;
}
