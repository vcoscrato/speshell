// The ember that lights the panel, and its burst of sparks.
float disc(float r, float radius) {
    float aa = fwidth(r) * 0.75 + 0.3;
    return 1.0 - smoothstep(radius - aa, radius + aa, r);
}

vec4 draw() {
    vec2 q = local;
    float k = clamp(u.age / u.ignite, 0.0, 1.0);
    float out_ = clamp((u.age - u.ignite) / 0.12, 0.0, 1.0);
    float grow = 1.0 - (1.0 - k) * (1.0 - k);
    float R = mix(8.0, 26.0, grow) * sqrt(1.0 - out_) * (1.0 + 0.07 * sin(u.age * 41.0));
    vec2 e = vec2(q.x, q.y * (q.y < 0.0 ? 0.72 : 1.0));
    vec2 dir = e / max(length(e), 1e-3);
    float r = length(e) * (1.0 + 0.32 * (vnoise(dir * 2.2 + vec2(7.0, u.age * 9.0)) - 0.5));
    vec4 col = vec4(0.0);
    float glowR = mix(8.0, 26.0, grow) * mix(1.6, 2.4, grow);
    float glow = (disc(length(q), glowR) * 0.7 + disc(length(q), glowR * 0.7) * 0.3) * (1.0 - out_) * (1.0 - out_);
    col = vec4(theme.peach * 0.3, 0.08) * glow;
    col = over(col, edge, disc(r, R * 1.18));
    col = over(col, outer, disc(r, R));
    col = over(col, mid, disc(r, R * 0.74));
    col = over(col, core, disc(r, R * mix(0.3, 0.46, k + out_)));
    for (int i = 0; i < 16; i++) {
        float fi = float(i);
        float born = u.ignite * (0.15 + 0.8 * hash(vec2(fi, 3.1)));
        float life = 0.18 + 0.12 * hash(vec2(fi, 8.7));
        float t = u.age - born;
        if (t < 0.0 || t > life)
            continue;
        float a = -1.5708 + (hash(vec2(fi, 1.3)) - 0.5) * 2.6;
        float speed = 310.0 + 460.0 * hash(vec2(fi, 5.9));
        float s = t / life;
        vec2 at = vec2(cos(a), sin(a)) * speed * t * (1.0 - 0.45 * s) - vec2(0.0, 40.0 * t * t);
        float size = mix(2.4, 0.8, s);
        float d = length(q - at);
        vec3 c = s < 0.4 ? core : (s < 0.75 ? mid : outer);
        col = over(col, c, disc(d, size));
    }
    return col;
}
