const vec2 LIGHT = vec2(-0.55, -0.83);

vec4 draw() {
    vec2 p = pos - u.center;
    float R = u.size * 0.5 - 1.0;
    float turn = u.travel / max(u.size * 0.5, 1.0);
    float c = cos(turn), s = sin(turn);
    vec2 q = mat2(c, -s, s, c) * p;
    float d = -1e9;
    vec2 face = vec2(0.0);
    for (int i = 0; i < 7; i++) {
        float fi = float(i);
        float a = 6.2831853 * (fi + 0.5 * (hash(vec2(fi, 4.0)) - 0.5)) / 7.0;
        vec2 n = vec2(cos(a), sin(a));
        float h = R * (0.84 + 0.16 * hash(vec2(fi, 9.0)));
        float e = dot(q, n) - h;
        if (e > d) { d = e; face = n; }
    }
    vec2 n = mat2(c, s, -s, c) * face;
    float lit = dot(n, LIGHT);
    vec3 stone = mix(theme.overlay0, theme.crust, 0.25 * u.dim);
    vec3 side = lit > 0.3 ? mix(stone, theme.subtext1, 0.55) : lit > -0.35 ? stone : mix(stone, theme.crust, 0.5);
    float top = band(-d, R * 0.42);
    vec3 col = mix(side, mix(stone, theme.subtext1, 0.3), top);
    float vein = abs(q.y - 0.35 * q.x + R * 0.15 + 1.5 * sin(q.x * 0.9)) - 0.6 - 0.5 * u.glow;
    col = mix(col, mix(theme.accent, theme.text, 0.25 * u.glow), cover(-vein) * (0.55 + 0.45 * u.glow) * (1.0 - u.dim));
    vec4 o = vec4(theme.crust, 1.0) * cover(-d);
    o = vec4(col, 1.0) * cover(-d - 1.3) + o * (1.0 - cover(-d - 1.3));
    return o;
}
