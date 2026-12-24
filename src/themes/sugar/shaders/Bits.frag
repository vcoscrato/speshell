float ink(float R) { return clamp(R * 0.08, 1.0, 2.5); }

vec4 inked(vec4 under, float d, vec3 fill, float ow, float a) {
    vec4 c = over(under, theme.crust, cover(ow - d) * a * 0.45);
    return over(c, fill, cover(-d) * a);
}

vec4 sparkle(vec2 p, float R) {
    float s = R * backOut(u.age / 0.25) * (1.0 - smoothstep(0.4, 1.0, u.age));
    if (s < 0.5)
        return vec4(0.0);
    vec2 q = abs(rot(p, 0.8 * u.age + u.seed)) / s;
    float d = (sqrt(q.x) + sqrt(q.y) - 1.0) * s * 0.45;
    vec4 c = over(vec4(0.0), frost_light, cover(1.2 - d) * 0.8);
    return over(c, sheen, cover(-d));
}

vec4 sift(vec2 p, float R) {
    vec4 c = vec4(0.0);
    vec2 hz = p - vec2(0.0, -R * 0.62 + R * 0.35 * u.age);
    float haze = exp(-dot(hz, hz) / (R * R * 0.09)) * 0.55 * (1.0 - smoothstep(0.2, 0.9, u.age));
    c = over(c, mix(theme.accent, cream, 0.72), haze);
    float gr = max(0.8, R * 0.036);
    vec3 rim = mix(theme.accent, cream, 0.25);
    for (int i = 0; i < 64; i++) {
        float fi = float(i);
        vec4 h = vec4(hash(vec2(fi, u.seed)), hash(vec2(fi, u.seed + 1.3)), hash(vec2(fi, u.seed + 2.7)), hash(vec2(fi, u.seed + 4.1)));
        float t = u.age - h.z * 0.35;
        if (t <= 0.0)
            continue;
        float fade = smoothstep(0.0, 0.06, t) * (1.0 - smoothstep(0.35, 0.62, t));
        vec2 g = vec2((h.x - 0.5) * R * 0.62 + (h.y - 0.5) * R * 1.3 * t + R * 0.04 * sin(t * 9.0 + fi),
                      -R * 0.7 + h.w * R * 0.12 + R * mix(1.6, 2.4, h.y) * t);
        float r = gr * mix(0.7, 1.3, h.w);
        c = over(c, rim, cover(r + 0.75 - length(p - g)) * fade * 0.8);
        c = over(c, mix(cream, sheen, h.x), cover(r - length(p - g)) * fade);
        if (h.w > 0.8) {
            float tw = (1.0 - smoothstep(0.0, 0.1, abs(t - 0.28)));
            vec2 q = abs(p - g) / (r * 4.5 * tw + 1e-3);
            c = over(c, sheen, cover((1.0 - sqrt(q.x) - sqrt(q.y)) * r * 2.0) * tw);
        }
    }
    return c;
}

vec4 puff(vec2 p, float R) {
    float grow = mix(0.3, 1.0, backOut(u.age / 0.3)) * (1.0 - 0.8 * smoothstep(0.4, 1.0, u.age));
    vec2 q = p + vec2(0.0, R * 0.2 * u.age);
    float d = 1e3;
    vec2 lc = vec2(0.0);
    float lr = 1.0;
    for (int i = 0; i < 5; i++) {
        float fi = float(i);
        float a = TAU * (u.seed + fi / 4.0) + 0.6 * hash(vec2(fi, u.seed + 3.0));
        vec2 c = i == 4 ? vec2(0.0) : vec2(cos(a), sin(a) * 0.75) * R * 0.36 * grow;
        float r = R * grow * (i == 4 ? 0.48 : mix(0.28, 0.42, hash(vec2(fi, u.seed))));
        float di = length(q - c) - r;
        if (di < d) {
            d = di;
            lc = c;
            lr = r;
        }
    }
    float lit = dot((q - lc) / lr, vec2(-0.45, -0.9));
    vec3 col = mix(mix(cream, frost_shade, 0.3), cream, band(lit, -0.3));
    col = mix(col, sheen, band(lit, 0.55));
    float fade = 1.0 - smoothstep(0.8, 1.0, u.age);
    vec4 c = over(vec4(0.0), col, cover(-d) * 0.9 * fade);
    for (int i = 0; i < 7; i++) {
        float fi = float(i);
        float a = TAU * hash(vec2(fi, u.seed + 9.0));
        vec2 g = vec2(cos(a), sin(a)) * R * mix(0.5, 0.95, hash(vec2(fi, u.seed + 4.0))) * mix(0.6, 1.0, u.age);
        c = over(c, sheen, cover(max(0.6, R * 0.05) * (1.0 - u.age) - length(p - g)) * fade);
    }
    return c;
}

vec4 crumb(vec2 p, float R) {
    float s = 1.0 - smoothstep(0.75, 1.0, u.age);
    if (s < 0.05)
        return vec4(0.0);
    vec2 q = p / s;
    float a = atan(q.y, q.x);
    float r = R * 0.8 * (1.0 + 0.16 * sin(a * 3.0 + u.seed * 9.0) + 0.1 * sin(a * 5.0 + u.seed * 4.0));
    float d = (length(q) - r) * s;
    vec3 col = mix(sponge, mix(sponge, theme.crust, 0.25), band(q.y, R * 0.15));
    col = mix(col, mix(sponge, theme.crust, 0.4), cover(R * 0.09 - length(q - vec2(R * 0.2, R * 0.1))));
    col = mix(col, mix(sponge, theme.crust, 0.4), cover(R * 0.07 - length(q + vec2(R * 0.25, -R * 0.2))));
    if (u.seed > 0.5)
        col = mix(col, theme.accent, band(-q.y, R * 0.18));
    return inked(vec4(0.0), d, col, ink(R) * 0.8, 1.0);
}

vec4 draw() {
    vec2 p = local;
    float R = u.rect.z * 0.5 - 1.0;
    return u.kind < 0.5 ? sparkle(p, R) : u.kind < 1.5 ? sift(p, R) : u.kind < 2.5 ? puff(p, R) : crumb(p, R);
}
