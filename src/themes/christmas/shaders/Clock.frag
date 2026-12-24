// Christmas's clock face: an evergreen wreath seen from above.
#define night_col mix(theme.crust, theme.blue, 0.06)
#define holly_col mix(theme.green, theme.crust, 0.4)
#define holly_light mix(theme.green, theme.text, 0.25)
#define berry_light mix(theme.red, theme.text, 0.35)

const vec2 LIGHT = vec2(-0.6, -0.8);

vec2 sprig(vec2 q, float L, float W, float R) {
    float s = clamp(q.y / L, 0.0, 1.0);
    float w = W * sin(PI * pow(s, 0.75)) * (1.0 - s * 0.3);
    float teeth = fract((q.y - abs(q.x) * 1.2) / (R * 0.028));
    float edge = w * (1.0 - 0.4 * teeth);
    return vec2(min(edge - abs(q.x), min(q.y, L - q.y)), teeth);
}

vec4 sprigs(vec4 o, vec2 p, float R, float turn, float n, float layer, vec3 shade, vec3 lit, vec3 deep) {
    float k = floor(turn * n);
    vec2 sh = vec2(R * 0.025, R * 0.035);
    float cov = 0.0, shadow = 0.0;
    vec3 col = vec3(0.0);
    for (int j = -4; j <= 1; j++) {
        float i = mod(k + float(j), n);
        float h1 = hash(vec2(i, layer + 1.0));
        float h2 = hash(vec2(i, layer + 7.0));
        float h3 = hash(vec2(i, layer + 13.0));
        float a = (k + float(j) + 0.2 + 0.6 * h1) / n;
        float rb = R * mix(0.69, 0.87, h2);
        vec2 base = at(a, rb);
        vec2 tang = normalize(vec2(-base.y, base.x));
        vec2 dir = rot(tang, (h3 - 0.5) * 0.6 - (rb / R - 0.78) * 1.6);
        vec2 acr = vec2(-dir.y, dir.x);
        float L = R * mix(0.26, 0.36, hash(vec2(i, layer + 19.0)));
        float W = L * mix(0.17, 0.21, h1);
        vec2 rel = p - base;
        vec2 q = vec2(dot(rel, acr), dot(rel, dir));
        vec2 sd = sprig(q, L, W, R);
        vec2 rs = rel - sh;
        shadow = max(shadow, cover(sprig(vec2(dot(rs, acr), dot(rs, dir)), L, W, R).x));
        float c = cover(sd.x);
        vec3 sc = mix(shade, lit, step(0.0, dot(acr * sign(q.x), LIGHT)));
        sc = mix(sc, deep, 0.55 * (1.0 - band(sd.y, 0.16)) * step(R * 0.008, abs(q.x)));
        sc = mix(sc, deep, 0.6 * (1.0 - band(abs(q.x), R * 0.007)));
        col = mix(col, sc, c);
        cov = max(cov, c);
    }
    o = over(o, theme.crust, 0.45 * shadow * (1.0 - cov));
    return over(o, col, cov);
}

float holly(vec2 q, float len, float w) {
    float t = clamp(q.y / len, 0.0, 1.0);
    float bite = abs(sin(t * PI * 3.5)) * w * 0.38 * smoothstep(0.05, 0.25, t) * (1.0 - smoothstep(0.8, 0.98, t));
    return min(w * sin(PI * t) - bite - abs(q.x), min(q.y, len - q.y));
}

vec4 berry(vec4 o, vec2 p, vec2 c, float r) {
    vec2 q = (p - c) / r;
    float l = length(q);
    o = over(o, theme.crust, 0.5 * cover((1.1 - length(q - vec2(0.25, 0.35))) * r));
    vec3 col = mix(red_deep, theme.red, band(dot(q, LIGHT) + 0.55 - 0.5 * l, 0.0));
    col = mix(col, berry_light, band(dot(q, LIGHT) - 0.35, 0.0) * step(l, 0.85));
    col = mix(col, theme.text, cover((0.2 - length(q - LIGHT * 0.45)) * r));
    col = mix(col, red_deep, 0.8 * cover((0.12 - length(q + LIGHT * 0.1)) * r));
    return over(o, col, cover((1.0 - l) * r));
}

vec4 hollyLeaf(vec4 o, vec2 p, vec2 c, float a, float len, float w) {
    vec2 q = handFrame(p - c, a);
    float d = holly(q, len, w);
    float ds = holly(handFrame(p - c - vec2(len, len * 1.4) * 0.06, a), len, w);
    o = over(o, theme.crust, 0.45 * cover(ds) * (1.0 - cover(d)));
    vec2 across = rot(vec2(1.0, 0.0), a * TAU);
    vec3 col = mix(holly_col, mix(holly_col, holly_light, 0.55), step(0.0, dot(across * sign(q.x), LIGHT)));
    col = mix(col, holly_light, 0.6 * (1.0 - band(abs(q.x), len * 0.025)) * step(q.y, len * 0.85));
    return over(o, col, cover(d));
}

vec4 bow(vec4 o, vec2 p, vec2 c, float s) {
    vec2 q = (p - c) / s;
    float tails = 1e3;
    for (int i = 0; i < 2; i++) {
        float side = i == 0 ? -1.0 : 1.0;
        vec2 tq = vec2(q.x * side, q.y) - vec2(0.03, 0.02);
        vec2 dir = normalize(vec2(0.42, 0.9));
        vec2 lq = vec2(dot(tq, vec2(dir.y, -dir.x)), dot(tq, dir));
        float len = 0.72 + 0.08 * float(i);
        float hw = mix(0.1, 0.14, lq.y / len);
        float notch = len - 0.12 * (1.0 - abs(lq.x) / hw);
        tails = min(tails, -min(hw - abs(lq.x), min(lq.y, notch - lq.y)));
    }
    o = over(o, theme.crust, 0.45 * cover(-(tails - 0.05) * s));
    o = over(o, mix(red_deep, theme.red, 0.3 + 0.5 * step(q.x, 0.0)), cover(-tails * s));
    float loops = 1e3, hollow = 1e3;
    for (int i = 0; i < 2; i++) {
        float side = i == 0 ? -1.0 : 1.0;
        vec2 lq = rot(vec2(q.x * side, q.y) - vec2(0.4, -0.12), -0.3 + 0.1 * float(i));
        float e = (length(lq / vec2(0.4, 0.26)) - 1.0) * 0.26;
        loops = min(loops, e);
        hollow = min(hollow, (length((lq - vec2(-0.03, 0.05)) / vec2(0.22, 0.09)) - 1.0) * 0.09);
    }
    o = over(o, theme.crust, 0.45 * cover(-(loops - 0.04) * s));
    vec3 ribbon = mix(red_deep, theme.red, band(-q.y + 0.02, 0.0));
    ribbon = mix(ribbon, berry_light, 0.8 * band(-q.y - 0.24, 0.0));
    o = over(o, ribbon, cover(-loops * s));
    o = over(o, mix(red_deep, theme.crust, 0.4), cover(-hollow * s));
    float knot = sdRoundRect(q - vec2(0.0, -0.05), vec2(0.12, 0.13), 0.07);
    o = over(o, red_deep, cover(-(knot - 0.03) * s));
    o = over(o, mix(theme.red, berry_light, band(-q.x - q.y * 0.5 - 0.05, 0.0)), cover(-knot * s));
    return o;
}

float hand(vec2 q, float len, float w, float waist, float tail) {
    float t = q.y / len;
    float hw = w * (t < waist ? mix(0.55, 1.0, sin(t / waist * PI * 0.5)) : pow(max(1.0 - t, 0.0) / (1.0 - waist), 0.8));
    return q.y < 0.0 ? min(w * 0.55 - abs(q.x), q.y + tail) : min(hw - abs(q.x), len - q.y);
}

float star(vec2 q, float r) {
    float a = abs(mod(atan(q.x, q.y) + PI / 5.0, TAU / 5.0) - PI / 5.0);
    vec2 f = length(q) * vec2(sin(a), cos(a));
    vec2 tip = vec2(0.0, r);
    vec2 notch = 0.45 * r * vec2(sin(PI / 5.0), cos(PI / 5.0));
    vec2 e = notch - tip;
    return -sdSeg(f, tip, notch) * sign(e.x * (f.y - tip.y) - e.y * (f.x - tip.x));
}

vec3 gilt(vec2 q, float turn) {
    vec2 across = rot(vec2(1.0, 0.0), turn * TAU);
    return mix(gold_deep, gold, 0.2 + 0.8 * step(0.0, dot(across * sign(q.x), LIGHT)));
}

vec4 draw() {
    vec2 p = local;
    float R = min(u.rect.z, u.rect.w) * 0.5 - 1.5;
    float r = length(p);
    float turn = turnOf(p);
    vec4 o = vec4(0.0);
    // ── The wreath's shadow on the panel, and the night inside it ──
    o = over(o, theme.crust, 0.4 * cover(R * 0.97 - length(p - vec2(R * 0.025, R * 0.04))));
    vec3 night = mix(night_col, theme.crust, 0.3 * band(length(p - vec2(R * 0.04, R * 0.06)), R * 0.5));
    if (dot(theme.base, vec3(0.3, 0.59, 0.11)) > 0.5)
        night = mix(mix(theme.base, theme.sky, 0.16), theme.text, 0.35 * band(R * 0.5 - length(p - vec2(R * 0.04, R * 0.06)), 0.0));
    o = over(o, night, cover(R * 0.7 - r));
    if (r < R * 0.68) {
        for (int i = 0; i < 6; i++) {
            float fi = float(i);
            float span = R * 1.7;
            float x = R * (fi / 5.0 - 0.5) * 0.95 + R * 0.08 * (hash(vec2(fi, 1.0)) - 0.5);
            float y = mod(hash(vec2(fi, 2.0)) * span + time * R * mix(0.02, 0.035, hash(vec2(fi, 3.0))), span) - span * 0.5;
            vec2 q = p - vec2(x + R * 0.03 * sin(time * 0.4 + fi * 2.0), y);
            float L = R * mix(0.025, 0.045, hash(vec2(fi, 4.0)));
            float ang = atan(q.y, q.x) + fi + time * 0.2;
            float arm = abs(fract(ang / TAU * 6.0 + 0.5) - 0.5) / 6.0 * TAU;
            float d = max(length(q) * sin(arm) - max(0.45, R * 0.005), length(q) - L);
            o = over(o, snow, 0.7 * cover(-d));
        }
    }
    // ── The wreath: a dark bed, then three layers of sprigs ──
    o = over(o, mix(pine_deep, theme.crust, 0.3), cover(R * 0.15 - abs(r - R * 0.8)));
    vec3 pineMid = mix(pine, pine_light, 0.45);
    o = sprigs(o, p, R, turn, 34.0, 0.0, pine_deep, pine, theme.crust);
    o = sprigs(o, p, R, turn, 38.0, 1.0, pine, pineMid, pine_deep);
    o = sprigs(o, p, R, turn, 41.0, 2.0, mix(pine, pineMid, 0.5), pine_light, pine);
    // ── Holly and berries at the hours, more at the quarters; a bow at six ──
    float hr = floor(turn * 12.0 + 0.5);
    for (int k = -1; k <= 1; k++) {
        float h = mod(hr + float(k), 12.0);
        if (h == 6.0)
            continue;
        float a = h / 12.0;
        vec2 c = at(a, R * 0.8);
        float lean = (hash(vec2(h, 31.0)) - 0.5) * 0.08;
        if (mod(h, 3.0) < 0.5) {
            o = hollyLeaf(o, p, c, a + 0.2 + lean, R * 0.22, R * 0.075);
            o = hollyLeaf(o, p, c, a - 0.2 + lean, R * 0.2, R * 0.07);
            o = berry(o, p, c + at(a + 0.25, R * 0.045), R * 0.058);
            o = berry(o, p, c + at(a - 0.25, R * 0.045), R * 0.052);
            o = berry(o, p, c + at(a + 0.5, R * 0.045), R * 0.055);
        } else {
            o = hollyLeaf(o, p, c, a + (hash(vec2(h, 37.0)) < 0.5 ? 0.22 : -0.22) + lean, R * 0.15, R * 0.052);
            o = berry(o, p, c + at(a + 0.3, R * 0.022), R * 0.048);
            o = berry(o, p, c + at(a - 0.2, R * 0.03), R * 0.042);
        }
    }
    if (turn > 0.36 && turn < 0.64)
        o = bow(o, p, at(0.5, R * 0.82), R * 0.36);
    // ── The bead of light with the seconds, inside the wreath ──
    float rB = R * 0.6;
    if (u.ticking) {
        float S = floor(u.second * 60.0 + 0.5);
        for (int j = 1; j <= 3; j++) {
            float b = max(0.0, 1.0 - (float(j) - 1.0 + clamp(u.since_tick, 0.0, 1.0)) / 3.0);
            o = over(o, glow, 0.8 * b * cover(R * 0.016 - length(p - at((S - float(j)) / 60.0, rB))));
        }
        float d = length(p - at(u.second, rB));
        float flare = 1.0 - smoothstep(0.0, 0.35, u.since_tick);
        o = over(o, gold, (0.14 + 0.18 * flare) * cover(R * (0.06 + 0.03 * flare) - d));
        o = over(o, glow, (0.25 + 0.3 * flare) * cover(R * 0.042 - d));
        o = over(o, mix(glow, theme.text, 0.5 + 0.5 * flare), cover(R * 0.026 - d));
    }
    // ── Gilt hands, their shadows first: a short broad hour hand, and a long slender
    // minute hand with a star at its tip ──
    vec2 sh = vec2(R * 0.025, R * 0.035);
    vec2 hq = handFrame(p, u.hour);
    vec2 mq = handFrame(p, u.minute);
    vec2 sq = mq - vec2(0.0, R * 0.7);
    float hd = hand(hq, R * 0.46, R * 0.075, 0.32, R * 0.1);
    float md = hand(mq, R * 0.66, R * 0.028, 0.15, R * 0.14);
    float sd = star(sq, R * 0.085);
    vec2 hqs = handFrame(p - sh, u.hour);
    vec2 mqs = handFrame(p - sh, u.minute);
    float shd = max(max(hand(hqs, R * 0.46, R * 0.075, 0.32, R * 0.1), hand(mqs, R * 0.66, R * 0.028, 0.15, R * 0.14)),
                    star(mqs - vec2(0.0, R * 0.7), R * 0.085));
    o = over(o, theme.crust, 0.5 * cover(shd));
    o = over(o, gilt(mq, u.minute), cover(md));
    o = over(o, gilt(sq, u.minute), cover(sd));
    o = over(o, gilt(hq, u.hour), cover(hd));
    o = over(o, gold_deep, cover(R * 0.065 - r));
    o = over(o, gold, cover(R * 0.05 - r));
    o = over(o, theme.text, 0.8 * cover(R * 0.018 - length(p - vec2(-R * 0.015, -R * 0.02))));
    return o;
}
