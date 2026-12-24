// Tyre smoke stays grey whatever colour the panels are.
vec3 dust(float dark) {
    vec3 c = mix(theme.rosewater, theme.crust, dark);
    return mix(vec3(dot(c, vec3(0.30, 0.59, 0.11))), c, 0.22);
}
#define smoke_light dust(0.08)
#define smoke_shade dust(0.42)

float ink(float R) { return clamp(R * 0.045, 1.0, 3.5); }

vec4 inked(vec4 under, float d, vec3 fill, float ow, float a) {
    vec4 c = over(under, theme.crust, cover(ow - d) * a);
    return over(c, fill, cover(-d) * a);
}

// A hot fleck of metal: a hairline streak, pointed at both ends, or a pinprick. White, then orange as it cools.
vec4 spark(vec2 p, float R) {
    float cool = smoothstep(0.35, 1.0, u.age), len = R * mix(1.0, 0.45, u.age);
    float fleck = step(u.seed, 0.3);
    float x = p.x / len;
    float w = 0.95 * (1.0 - 0.45 * cool);
    float point = max(1.0 - x * x, 0.0);
    float d = mix(max(abs(p.y) - w * point, abs(p.x) - len), length(p) - 0.95 * w, fleck);
    vec3 hot = mix(core, vec3(1.0), 0.6);
    vec3 col = mix(theme.peach, mix(theme.yellow, hot, smoothstep(-0.2, 0.5, mix(x, 0.6, fleck))), 1.0 - 0.8 * cool);
    float halo = exp(-max(d, 0.0) * 0.8) * 0.3 * mix(point, 1.0, fleck);
    vec4 c = over(vec4(0.0), theme.yellow, halo * (1.0 - cool));
    return over(c, col, cover(-d) * (1.0 - smoothstep(0.82, 1.0, u.age)));
}

vec4 smoke(vec2 p, float R) {
    float grow = mix(0.35, 1.0, backOut(u.age / 0.4));
    vec2 q = p + vec2(0.0, R * 0.22 * u.age);
    float apart = 0.2 * smoothstep(0.35, 1.0, u.age);
    float d = 1e3;
    vec2 lc = vec2(0.0);
    float lr = 1.0;
    for (int i = 0; i < 7; i++) {
        float fi = float(i);
        vec2 h = hash2(vec2(fi, u.seed * 13.0));
        float a = TAU * (u.seed + fi / 6.0) + 0.8 * (h.x - 0.5);
        vec2 c = i == 6 ? vec2(0.0, -R * 0.05) : vec2(cos(a), sin(a) * 0.72) * R * (mix(0.3, 0.42, h.y) + apart) * grow;
        float r = R * grow * (i == 6 ? 0.42 : mix(0.2, 0.32, h.y))
                * (1.0 - smoothstep(mix(0.5, 0.85, h.x), 1.0, u.age));
        float di = length(q - c) - r;
        if (di < d) {
            d = di;
            lc = c;
            lr = max(r, 1.0);
        }
    }
    if (d > ink(R) * 1.5)
        return vec4(0.0);
    float lit = dot((q - lc) / lr, vec2(-0.4, -0.92));
    vec3 col = mix(mix(smoke_shade, smoke_light, 0.4), smoke_light, band(lit, -0.3));
    col = mix(col, mix(smoke_light, core, 0.4), band(lit, 0.55));
    vec4 c = over(vec4(0.0), mix(smoke_shade, theme.crust, 0.45), cover(ink(R) * 0.8 - d));
    return over(c, col, cover(-d)) * 0.94;
}

vec4 starburst(vec2 p, float R, float age, float seed) {
    float s = mix(0.2, 1.0, backOut(age / 0.18)) * (1.0 - smoothstep(0.55, 1.0, age));
    if (s < 0.02)
        return vec4(0.0);
    float n = R > 40.0 ? 11.0 : 8.0;
    vec2 q = rot(p, 0.25 * age + seed * 6.0) / s;
    float d0 = starDist(q, n, R * 0.5, R * 0.98, seed);
    float d1 = starDist(rot(q, 0.5 * TAU / n), n, R * 0.34, R * 0.7, seed + 1.0);
    float d2 = starDist(q, n, R * 0.18, R * 0.36, seed + 2.0);
    vec4 c = inked(vec4(0.0), d0 * s, theme.accent, ink(R), 1.0);
    c = over(c, theme.yellow, cover(-d1 * s));
    return over(c, core, cover(-d2 * s));
}

vec2 boltKink(float i, float y0, float y1, float amp, float seed, float n) {
    if (i < 0.5 || i > n - 0.5)
        return vec2(0.0, i < 0.5 ? y0 : y1);
    float f = (i + 0.4 * (hash(vec2(i, seed + 1.0)) - 0.5)) / n;
    float side = (mod(i + floor(seed * 2.0), 2.0) * 2.0 - 1.0) * (hash(vec2(i, seed + 2.0)) < 0.2 ? -1.0 : 1.0);
    float lean = (hash(vec2(seed, 9.0)) - 0.5) * amp * 1.4 * sin(PI * f);
    return vec2(side * amp * mix(0.3, 1.0, hash(vec2(i, seed))) + lean, mix(y0, y1, f));
}

float bolt(vec2 p, float y0, float y1, float amp, float w0, float w1, float seed, float n) {
    float d = 1e3;
    vec2 prev = vec2(0.0, y0);
    for (int i = 1; i <= 8; i++) {
        float fi = float(i);
        if (fi > n)
            break;
        vec2 cur = boltKink(fi, y0, y1, amp, seed, n);
        vec2 pa = p - prev, ba = cur - prev;
        float h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
        float t = (mix(prev.y, cur.y, h) - y0) / (y1 - y0);
        d = min(d, length(pa - ba * h) - mix(w0, w1, t));
        prev = cur;
    }
    return d;
}

vec4 boltOver(vec4 under, float d, float ow, float w, float on) {
    vec4 c = over(under, theme.crust, cover(ow - d) * on);
    c = over(c, theme.yellow, cover(-d) * on);
    return over(c, core, cover(-d - w * 0.55) * on);
}

float flicker(float fadeFrom, float fadeTo) {
    float k = (u.age - fadeFrom) / (fadeTo - fadeFrom);
    return step(u.age, fadeFrom) + step(fadeFrom, u.age) * step(k, 1.0) * step(0.5, fract(k * 2.0 + 0.25));
}

vec4 strike(vec2 p, float R, bool burst) {
    float hole = burst ? min(R * 0.3, 20.0) * 0.55 : 0.0;
    float tip = -R + (R - hole) * smoothstep(0.0, 0.07, u.age);
    float n = R > 90.0 ? 8.0 : 5.0;
    float amp = R * (R > 90.0 ? 0.05 : 0.09);
    if (length(p) > min(R * 0.3, 20.0) * 2.3 && (p.y > tip + R * 0.3 || abs(p.x) > R * 0.62))
        return vec4(0.0);
    float on = flicker(0.36, 0.7);
    float w0 = clamp(R * 0.045, 1.5, 6.5);
    float ow = ink(R);
    float seed = u.seed * 10.0;
    float d = bolt(p, -R, 0.0, amp, w0, w0 * 0.3, seed, n);
    d += 1.3 * (w0 + ow) * (1.0 - smoothstep(-R * 0.97, -R * 0.75, p.y));
    for (int i = 0; i < 2; i++) {
        float k = floor(mix(2.0, 3.99, hash(vec2(seed, 4.0)))) + 3.0 * float(i);
        if (k > n - 2.0)
            break;
        vec2 f0 = boltKink(k, -R, 0.0, amp, seed, n);
        float side = f0.x < boltKink(k - 1.0, -R, 0.0, amp, seed, n).x ? -1.0 : 1.0;
        float a = mix(0.75, 1.05, hash(vec2(seed, k + 2.0)));
        float c = cos(a), s = side * sin(a);
        vec2 f = mat2(c, s, -s, c) * (p - f0);
        float fl = R * mix(0.16, 0.26, hash(vec2(seed, k)));
        d = min(d, bolt(f, 0.0, fl, fl * 0.18, w0 * 0.45, 0.2, seed + 7.0 + k, 3.0));
    }
    d = max(d, p.y - tip);
    vec4 c = boltOver(vec4(0.0), d, ow, w0, on);
    if (burst && u.age > 0.06) {
        float k = clamp((u.age - 0.06) / 0.5, 0.0, 1.0);
        float up = mix(0.45, 1.0, 1.0 - smoothstep(0.6, 1.7, abs(atan(p.x, -p.y))));
        vec4 s = starburst(p / up, min(R * 0.3, 20.0), k, u.seed + 3.0);
        float l = length(p);
        s = over(s * cover(l - hole), theme.crust, cover(ink(R) * 0.5 - abs(l - hole)) * step(0.01, s.a));
        c = s + c * (1.0 - s.a);
    }
    return c;
}

vec4 glint(vec2 p, float R) {
    float s = R * backOut(u.age / 0.25) * (1.0 - smoothstep(0.4, 1.0, u.age));
    if (s < 0.5)
        return vec4(0.0);
    vec2 q = abs(rot(p, 0.6 * u.age)) / s;
    float f = sqrt(q.x) + sqrt(q.y) - 1.0;
    float d = f * s * 0.45;
    vec4 c = over(vec4(0.0), theme.yellow, cover(1.2 - d));
    return over(c, core, cover(-d));
}

vec4 draw() {
    vec2 p = local;
    float R = u.rect.z * 0.5 - 1.0;
    return u.kind < 0.5 ? spark(p, R) : u.kind < 1.5 ? smoke(p, R) : u.kind < 2.5 ? starburst(p, R, u.age, u.seed)
           : u.kind < 3.5 ? strike(p, R, true) : u.kind < 4.5 ? glint(p, R)
           : strike(p, R, false);
}
