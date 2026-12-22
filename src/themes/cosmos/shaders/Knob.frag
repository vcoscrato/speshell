vec4 draw() {
    vec3 stripe = mix(theme.peach, theme.crust, 0.3);
    float turn = u.travel / max(u.size * 0.5, 1.0);
    vec2 p = local;
    float R = u.size * 0.5 + 0.5;
    vec4 o = vec4(0.0);
    vec2 rq = vec2(p.x * 0.94 + p.y * 0.34, -p.x * 0.34 + p.y * 0.94);
    float ringD = abs(length(rq * vec2(1.0, 3.2)) - R * 1.55) / 1.6;
    float ring = cover(1.0 - ringD) * u.glow * (1.0 - u.dim);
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
