const vec2 LIGHT = vec2(-0.55, -0.83);

// The stones the boulder leaves standing along a slider's track, each of its own size and lean.
vec4 stones(vec4 o, vec2 p) {
    float s = u.size, len = u.travel + s * 0.5, x = p.x + len, ground = s * 0.27;
    float bed = sdRoundRect(vec2(p.x + len * 0.5, p.y), vec2(len * 0.5, s * 0.23), s * 0.23);
    vec3 rock = mix(theme.overlay0, theme.peach, 0.16), pale = mix(rock, theme.subtext1, 0.52), dark = mix(rock, theme.crust, 0.36);
    if (p.x < 0.0)
        o = over(o, mix(stone_edge, dark, 0.35), cover(-bed));
    #define EDGE(i) (((i) + 0.52 * (hash(vec2(i, 21.0)) - 0.5)) * P)
    float P = s * 0.66, k = floor(x / P);
    for (int j = -2; j <= 2; j++) {
        float i = k + float(j);
        vec2 h = hash2(vec2(i, 3.0)), g = hash2(vec2(i, 11.0));
        float mx = 0.5 * (EDGE(i) + EDGE(i + 1.0));
        if (i < 0.0 || mx > len - s * 0.12)
            continue;
        float up = smoothstep(0.0, 1.0, (len - s * 0.12 - mx) / (s * 1.15));
        float tall = s * mix(0.42, 0.92, h.y * h.y) * mix(0.12, 1.0, backOut(up)), w = 0.5 * (EDGE(i + 1.0) - EDGE(i)) * 1.03;
        vec2 q = rot(vec2(x - mx, p.y - ground), 0.5 * (1.0 - up) + 0.20 * (g.y - 0.5));
        float peak = w * 0.9 * (h.x - 0.5);
        float top = -tall + max((q.x - peak) * mix(0.10, 0.75, g.x), (peak - q.x) * mix(0.75, 0.10, g.x));
        float side = abs(q.x) - w - q.y * 0.07;
        float d = max(max(side, top - q.y), q.y - s * 0.03);
        o = over(o, stone_edge, cover(1.0 - d));
        vec3 c = mix(rock, dark, band(q.x + q.y * 0.18, w * mix(0.20, 0.42, g.y)));
        c = mix(c, mix(c, stone_edge, 0.4), band(q.y, -tall * 0.24) * step(0.45, g.x));
        c = mix(c, pale, band(top + s * 0.105 - q.y, 0.0));
        float split = abs(q.x + w * 0.22 + 0.30 * (q.y + tall * 0.5)) - 0.45;
        c = mix(c, stone_edge, cover(-split) * step(0.72, h.x) * band(q.y, -tall * 0.72) * 0.8);
        o = over(o, c, cover(-d));
    }
    return o;
}

vec4 draw() {
    vec2 p = pos - u.center;
    float R = u.size * (u.size > 15.0 ? 0.60 : 0.5) - 1.0;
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
    vec3 stone = mix(mix(theme.overlay0, theme.peach, 0.16), theme.crust, 0.25 * u.dim);
    vec3 side = lit > 0.3 ? mix(stone, theme.subtext1, 0.55) : lit > -0.35 ? stone : mix(stone, theme.crust, 0.5);
    float top = band(-d, R * 0.42);
    vec3 col = mix(side, mix(stone, theme.subtext1, 0.3), top);
    // Two cracks and a pale fleck roll with it, so its turning shows.
    float crack = min(sdSeg(q, vec2(-0.75, -0.15) * R, vec2(-0.12, 0.08) * R), sdSeg(q, vec2(-0.12, 0.08) * R, vec2(0.10, 0.62) * R)) - max(0.5, R * 0.055);
    col = mix(col, mix(stone, theme.crust, 0.62), cover(-crack));
    col = mix(col, mix(stone, theme.subtext1, 0.62), cover(R * 0.13 - length((q - vec2(0.36, -0.30) * R) * vec2(0.8, 1.2))));
    vec4 o = vec4(0.0);
    if (u.size > 15.0 && u.dim < 0.5)
        o = stones(o, p);
    o = over(o, theme.crust, cover(-d));
    o = over(o, col, cover(-d - 1.3));
    return o;
}
