// A switch that is on: a sky of stars from end to end, which twinkle under the pointer.
vec4 stars(vec4 o) {
    vec2 q = pos - u.body.xy, size = u.body.zw;
    float inside = cover(-sdRoundRect(q - size * 0.5, size * 0.5, size.y * 0.5)) * (1.0 - u.dim);
    float cloud = vnoise(q / size.y * vec2(1.7, 2.6) + vec2(3.0, 1.0));
    o = over(o, mix(theme.accent, theme.red, 0.55), band(cloud, 0.55) * inside * 0.55);
    for (int i = 0; i < 14; i++) {
        float fi = float(i), h = hash(vec2(fi, 4.0));
        vec2 at = size * vec2((fi + 0.2 + 0.6 * hash(vec2(fi, 2.0))) / 14.0, 0.12 + 0.76 * hash(vec2(fi, 9.0)));
        float twinkle = 1.0 - u.glow * (0.5 + 0.5 * sin(time * 5.0 + h * 20.0)) * 0.8;
        o = over(o, theme.text, cover(mix(0.5, 1.15, h) - length(q - at)) * twinkle * inside);
    }
    return o;
}

vec4 draw() {
    bool slider = u.body.z == 0.0;
    vec3 stripe = mix(theme.peach, theme.crust, 0.3);
    float turn = u.travel / max(u.size * 0.5, 1.0);
    vec2 p = local;
    float R = u.size * 0.5 + 0.5;
    vec4 o = vec4(0.0);
    p = pos - u.center;
    // ── A soft tail along the track, from nothing at its start to the planet ──
    float len = u.travel + u.size * 0.5, xs = p.x + len;
    if (!slider)
        o = stars(o);
    if (slider && xs > 0.5 && p.x < 0.0) {
        float rail = sdRoundRect(vec2(xs - len * 0.5 - 5.0, p.y), vec2(len * 0.5 + 5.0, 4.3), 4.3);
        o = over(o, mix(theme.base, theme.surface2, 0.5), cover(-rail));
        float f = clamp(xs / len, 0.0, 1.0);
        float grow = pow(f, 1.25), flow = 0.5 * sin(xs * 0.09 - time * 3.0) * f;
        float y = abs(p.y + flow);
        vec3 ember = mix(theme.accent, theme.red, 0.55);
        o = over(o, mix(ember, theme.crust, 0.3), cover(mix(1.2, R * 0.86, grow) - y) * mix(0.25, 0.75, f));
        o = over(o, mix(ember, theme.accent, f), cover(mix(0.6, R * 0.52, grow) - y) * mix(0.15, 0.9, f));
        o = over(o, mix(theme.accent, theme.text, 0.6), cover(mix(0.0, R * 0.2, grow) - y) * mix(0.0, 0.8, f * f));
        for (int i = 0; i < 9; i++) {
            float h = hash(vec2(float(i), 4.0));
            vec2 at = vec2(len * (0.08 + 0.84 * hash(vec2(float(i), 2.0))), (hash(vec2(float(i), 9.0)) - 0.5) * R * 1.7);
            float tw = 0.65 + 0.35 * sin(time * 5.0 + h * 20.0);
            o = over(o, theme.text, cover(mix(0.45, 0.95, h) - length(vec2(xs, p.y) - at)) * tw * 0.85);
        }
    }
    vec2 rq = vec2(p.x * 0.94 + p.y * 0.34, -p.x * 0.34 + p.y * 0.94);
    float ringD = abs(length(rq * vec2(1.0, 3.2)) - R * 1.55) / 1.6;
    float ring = cover(1.0 - ringD) * max(u.glow, 0.85) * (1.0 - u.dim);
    float front = step(0.0, rq.y);
    float m = turn * 0.6 + 0.8;
    vec2 moon = vec2(cos(m), sin(m) * 0.38) * R * 1.75;
    moon = vec2(moon.x * 0.94 - moon.y * 0.34, moon.x * 0.34 + moon.y * 0.94);
    bool moonBehind = sin(m) < 0.0;
    float md = length(p - moon) - R * 0.3;
    vec3 moonCol = mix(theme.text, theme.crust, 0.45 * band(dot(p - moon, vec2(0.6, 0.8)), 0.0));
    if (moonBehind) {
        o = over(o, theme.crust, cover(-md));
        o = over(o, moonCol, cover(-md - 1.0));
    }
    o = over(o, theme.subtext1, ring * (1.0 - front));
    float d = length(p) - R;
    float c = cos(turn), s = sin(turn);
    vec2 q = mat2(c, -s, s, c) * p;
    float bands = sin(q.y / R * 2.6 + 0.4 + 0.9 * sin(q.x / R * 1.6));
    vec3 col = mix(theme.accent, stripe, band(bands, 0.45));
    col = mix(col, theme.text, 0.35 * band(-dot(p, vec2(0.6, 0.8)), R * 0.45));
    col = mix(col, theme.crust, 0.55 * band(dot(p, vec2(0.6, 0.8)), R * 0.25));
    col = mix(col, theme.crust, 0.45 * u.dim);
    float limb = band(-dot(p / R, vec2(0.6, 0.8)) - 0.35, 0.0) * (1.0 - cover(-d - 2.6));
    col = mix(col, theme.text, 0.6 * limb * (1.0 - u.dim));
    o = over(o, theme.crust, cover(-d));
    o = over(o, col, cover(-d - 1.4));
    o = over(o, theme.subtext1, ring * front);
    if (!moonBehind) {
        o = over(o, theme.crust, cover(-md));
        o = over(o, moonCol, cover(-md - 1.0));
    }
    return o;
}
