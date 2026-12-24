// Relâmpago's knob: on a slider an old red coupe with a bolt painted on its door, which drives
// along and turns round to go back; on a switch the emblem's bolt.
#define wall mix(theme.crust, theme.text, 0.22)

// The emblem's bolt, in its 24 px square.
const vec2 BOLT[7] = vec2[7](vec2(12.0, 1.0), vec2(21.0, 1.0), vec2(14.0, 9.0), vec2(21.0, 9.0), vec2(5.0, 24.0), vec2(9.0, 14.0), vec2(3.0, 14.0));

float sdBolt(vec2 p) {
    float d = dot(p - BOLT[0], p - BOLT[0]);
    float s = 1.0;
    for (int i = 0, j = 6; i < 7; j = i, i++) {
        vec2 e = BOLT[j] - BOLT[i], w = p - BOLT[i];
        vec2 b = w - e * clamp(dot(w, e) / dot(e, e), 0.0, 1.0);
        d = min(d, dot(b, b));
        bvec3 c = bvec3(p.y >= BOLT[i].y, p.y < BOLT[j].y, e.x * w.y > e.y * w.x);
        if (all(c) || all(not(c)))
            s = -s;
    }
    return s * sqrt(d);
}


const vec2 BODY[12] = vec2[12](vec2(-0.86, 0.17), vec2(-0.86, 0.40), vec2(-0.58, 0.45), vec2(-0.36, 0.69), vec2(0.08, 0.70), vec2(0.32, 0.47),
    vec2(0.74, 0.42), vec2(0.86, 0.33), vec2(0.88, 0.17), vec2(0.70, 0.11), vec2(-0.70, 0.11), vec2(-0.80, 0.12));
const vec2 GLASS[4] = vec2[4](vec2(-0.42, 0.47), vec2(-0.28, 0.625), vec2(0.045, 0.63), vec2(0.20, 0.47));
const vec2 DECAL[6] = vec2[6](vec2(0.40, 0.36), vec2(-0.02, 0.41), vec2(0.02, 0.31), vec2(-0.40, 0.24), vec2(0.10, 0.18), vec2(0.07, 0.275));

#define POLY(name, V, N) float name(vec2 p) { \
    float d = dot(p - V[0], p - V[0]), s = 1.0; \
    for (int i = 0, j = N - 1; i < N; j = i, i++) { \
        vec2 e = V[j] - V[i], w = p - V[i], b = w - e * clamp(dot(w, e) / dot(e, e), 0.0, 1.0); \
        d = min(d, dot(b, b)); \
        bvec3 c = bvec3(p.y >= V[i].y, p.y < V[j].y, e.x * w.y > e.y * w.x); \
        if (all(c) || all(not(c))) s = -s; \
    } \
    return s * sqrt(d); }
POLY(sdBody, BODY, 12)
POLY(sdGlass, GLASS, 4)
POLY(sdDecal, DECAL, 6)

vec4 car(vec4 o, vec2 p) {
    float s = u.size * 1.16, ground = s * 0.34;
    float face = abs(u.face) < 0.16 ? 0.16 * (u.face < 0.0 ? -1.0 : 1.0) : u.face;
    float lean = clamp(u.lag / 26.0, -1.0, 1.0);
    vec2 c = vec2(p.x / face, ground - p.y) / s;
    // The body squats on its rear wheels as it pulls away; the wheels stay on the ground.
    vec2 b = rot(c - vec2(0.0, 0.14), 0.075 * abs(lean)) + vec2(0.0, 0.14);
    vec3 red = car_red, deep = mix(red, theme.crust, 0.38), lite = mix(red, theme.rosewater, 0.38);
    float body = (sdBody(b) - 0.018) * s;
    float wing = max(abs(b.y - 0.60 - 0.10 * b.x) - 0.030, abs(b.x + 0.80) - 0.135) * s;
    float strut = max(abs(b.x + 0.76) - 0.028, abs(b.y - 0.50) - 0.09) * s;
    float wheel = min(length(c - vec2(-0.50, 0.155)), length(c - vec2(0.50, 0.155))) * s - s * 0.168;
    float all_ = min(min(body, wing), min(wheel, strut));
    o = over(o, theme.rosewater, cover(1.9 - all_));
    o = over(o, theme.crust, cover(0.9 - all_));
    o = over(o, deep, cover(-strut));
    vec3 paint = mix(red, lite, band(b.y, 0.385) * (1.0 - band(b.y, 0.50)) * step(0.22, b.x) + band(b.y, 0.655));
    paint = mix(paint, deep, 1.0 - band(b.y, 0.185));
    o = over(o, paint, cover(-body));
    float glass = sdGlass(b) * s;
    vec3 pane = mix(mix(theme.crust, theme.sky, 0.45), mix(theme.sky, theme.rosewater, 0.5), band(b.x * 0.7 + b.y - 0.52, 0.0) * (1.0 - band(b.x * 0.7 + b.y - 0.64, 0.0)));
    o = over(o, pane, cover(-glass) * band(abs(b.x + 0.14), 0.022));
    float decal = sdDecal(b) * s;
    o = over(o, theme.peach, cover(0.55 - decal) * cover(-body));
    o = over(o, theme.yellow, cover(-decal));
    o = over(o, core, cover(s * 0.055 - length(b - vec2(0.80, 0.335)) * s));
    o = over(o, theme.peach, cover(-(max(abs(b.x + 0.845) - 0.03, abs(b.y - 0.345) - 0.045)) * s));
    o = over(o, red, cover(-wing));
    for (int i = 0; i < 2; i++) {
        vec2 w = (c - vec2(i == 0 ? -0.50 : 0.50, 0.155)) * s;
        float r = s * 0.168;
        o = over(o, theme.crust, cover(r - length(w)));
        vec2 q = rot(w * vec2(1.0, -1.0), -u.travel / r * sign(u.face));
        float a = abs(mod(atan(q.y, q.x) + TAU / 6.0, TAU / 3.0) - TAU / 6.0) * length(q);
        o = over(o, mix(theme.crust, theme.rosewater, 0.35), cover(r * 0.62 - length(w)));
        o = over(o, theme.rosewater, cover(min(r * 0.62 - length(w), r * 0.17 - a)));
        o = over(o, theme.rosewater, cover(r * 0.2 - length(w)));
    }
    return o;
}

vec4 draw() {
    vec2 p = pos - u.center;
    vec4 o = vec4(0.0);
    if (u.slider) {
        // ── The rail: one smooth stroke from yellow to orange, with a glint running along it ──
        float hb = u.size * 0.22, len = u.travel + u.size * 0.5, x = p.x + len;
        float rail = sdRoundRect(vec2(p.x + len * 0.5, p.y), vec2(len * 0.5, hb), hb);
        if (p.x < 0.0) {
            vec3 c = mix(theme.yellow, theme.peach, smoothstep(0.15, 1.0, x / max(len, 1.0)));
            c = mix(c, mix(c, car_red, 0.42), band(p.y, hb * 0.30));
            float run = (x - fract(time * 0.8) * (len + u.size * 5.0)) / (u.size * 2.5);
            float glint = smoothstep(-1.0, 0.0, run) * (1.0 - smoothstep(-0.05, 0.05, run)) * u.glow;
            float line = max(abs(p.y + hb * 0.42) - max(0.5, hb * 0.14), max(hb - x, x - len + hb));
            c = mix(c, core, cover(-line) * (0.45 + 0.55 * glint));
            o = over(o, c, cover(-rail));
        }
        return car(o, p);
    }
    float R = u.size * 0.5 - 1.0, ink = max(1.0, R * 0.11), live = u.glow * (1.0 - u.dim);
    float k = u.size * 1.42 / 24.0;
    vec2 w = rot(p, -0.12) / k + vec2(12.0, 12.2);
    float d = sdBolt(w) * k;
    float under = band((w.y - 14.0) + (w.x - 3.0) * (5.0 / 18.0), 0.0);
    vec3 col = mix(mix(theme.yellow, wall, 0.72 * u.dim), mix(theme.peach, wall, 0.78 * u.dim), under);
    if (live > 0.0)
        o = over(o, theme.yellow, 0.22 * live * cover(ink * 3.0 - d));
    o = over(o, theme.crust, cover(ink * 1.25 - d));
    return over(o, col, cover(-d));
}
