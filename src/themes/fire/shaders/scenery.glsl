// A volcano over its lava river, by day and by night.

const vec2 CRATER = vec2(0.6, 0.62);
const float FLOOR = 0.3;

vec3 sky(float t) {
    vec3 a = either(rgb(255, 238, 202), rgb(250, 192, 98));
    vec3 b = either(rgb(253, 220, 168), rgb(242, 128, 56));
    vec3 c = either(rgb(214, 214, 190), rgb(198, 60, 42));
    vec3 d = either(rgb(136, 188, 198), rgb(118, 26, 34)), e = either(rgb(74, 144, 176), rgb(52, 14, 22));
    if (t < 0.2) return mix(a, b, t / 0.2);
    if (t < 0.45) return mix(b, c, (t - 0.2) / 0.25);
    if (t < 0.72) return mix(c, d, (t - 0.45) / 0.27);
    return mix(d, e, (t - 0.72) / 0.28);
}

float coneTop(float x) {
    float dx = x - CRATER.x;
    float h = CRATER.y + 0.006 - (dx < 0.0 ? 0.47 : 0.6) * pow(max(abs(dx + 0.004) - 0.034, 0.0), 0.68);
    h += 0.008 * (1.0 - smoothstep(-0.04, 0.02, dx));
    float dd = (dx - 0.002) / 0.024;
    h -= 0.016 * max(0.0, 1.0 - dd * dd);
    return h + (vnoise(vec2(x * 38.0, 2.0)) - 0.5) * 0.012 + (vnoise(vec2(x * 130.0, 3.0)) - 0.5) * 0.004;
}

float spurTop(float x, vec2 apex, float kl, float kr, float seed) {
    float dx = x - apex.x;
    return apex.y - (dx < 0.0 ? kl : kr) * pow(abs(dx), 1.25)
         + (vnoise(vec2(x * 44.0, seed)) - 0.5) * 0.012 + (vnoise(vec2(x * 140.0, seed + 1.0)) - 0.5) * 0.004;
}

vec3 ridges(vec2 q, vec2 apex, float freq, float seed) {
    float sc = pow(max(apex.y - q.y + 0.03, 1e-4), 0.75) / freq;
    float g = (q.x - apex.x) / sc + 0.7 * (vnoise(vec2(q.y * 6.0, seed)) - 0.5) + 0.25 * (vnoise(vec2(q.y * 19.0, seed + 2.0)) - 0.5);
    g += 0.32 * sin(g * 1.7 + seed);
    float pk = mix(0.25, 0.75, hash(vec2(floor(g), seed)));
    return vec3(g, pk, sc);
}

vec3 rockFace(vec2 q, vec2 apex, float freq, float seed, vec3 shade, vec3 mid, vec3 lit, vec3 rim, float rimAmt) {
    vec3 r = ridges(q, apex, freq, seed);
    float cell = floor(r.x), f = fract(r.x);
    float spine = (vnoise(vec2(q.y * 9.0, seed + 4.0)) - 0.5) * 0.06;
    bool sunny = q.x - apex.x > spine;
    float start = apex.y - mix(0.03, 0.2, hash(vec2(cell, seed + 3.0)));
    float open = clamp((start - q.y) / 0.1, 0.0, 1.0);
    bool started = open > 0.0;
    bool facing = started && f > mix(1.0, r.y, sqrt(open));
    vec3 c = facing ? (sunny ? lit : mid) : (sunny ? mid : shade);
    float on = step(0.5, hash(vec2(cell, seed + 7.0))) * (started ? 1.0 : 0.0);
    float pk = mix(1.0, r.y, sqrt(open));
    c = mix(c, rim, fill((f - pk) * r.z - 0.0024) * step(pk, f) * on * rimAmt);
    return c;
}

vec2 channel(vec2 q, float n) {
    vec3 r = ridges(q, CRATER, 4.5, 11.0);
    return vec2(abs(r.x - n) * r.z, CRATER.y - q.y);
}

// ── The plume: billows heaving up from the crater, leaning with the wind ──
const int PUFFS = 30;

float plumeX(float y) {
    float t = clamp((y - CRATER.y) / 0.3, 0.0, 1.2);
    return CRATER.x + 0.04 * t + 0.24 * t * t;
}
const int FRONT = 18;

vec3 puff(int i) {
    float fi = float(i);
    float t = fi / float(PUFFS - 1);
    vec2 h = hash2(vec2(fi, 41.0));
    float y = CRATER.y + 0.025 + 0.34 * t;
    float r = mix(0.026, 0.12, t) * mix(0.75, 1.2, h.y);
    vec2 c = vec2(plumeX(y) + (h.x - 0.5) * mix(0.025, 0.2, t), y);
    return vec3(c, r);
}

float plumeDist(vec2 q, int from) {
    float d = 1e5;
    for (int i = from; i < PUFFS; i++) {
        vec3 o = puff(PUFFS - 1 - i);
        d = min(d, length(q - o.xy) - o.z);
    }
    if (from == 0) {
        float t = clamp((q.y - CRATER.y) / 0.3, 0.0, 1.2);
        d = min(d, abs(q.x - plumeX(q.y)) - mix(0.012, 0.09, t));
    }
    return smax(d, CRATER.y - 0.004 - q.y, 0.01);
}

// ── The river: from the pool at the volcano's foot it swings across the valley and
//    toward the viewer, widening as it nears ──
const int RIVER = 48;

vec2 rp(int i) {
    if (i <= 0) return vec2(0.58, 0.297);
    if (i == 1) return vec2(0.7, 0.285);
    if (i == 2) return vec2(0.9, 0.264);
    if (i == 3) return vec2(1.02, 0.234);
    if (i == 4) return vec2(0.93, 0.186);
    if (i == 5) return vec2(0.78, 0.124);
    if (i == 6) return vec2(0.83, 0.052);
    if (i == 7) return vec2(1.02, -0.02);
    return vec2(1.14, -0.08);
}

vec2 riverPoint(float t) {
    float s = clamp(t, 0.0, 0.9999) * 8.0;
    int i = int(floor(s));
    float f = fract(s);
    vec2 p0 = rp(i - 1), p1 = rp(i), p2 = rp(i + 1), p3 = rp(i + 2);
    return 0.5 * (2.0 * p1 + (p2 - p0) * f + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * f * f + (3.0 * p1 - p0 - 3.0 * p2 + p3) * f * f * f);
}

float riverWidth(float y) { return 0.004 + 0.07 * pow(clamp((FLOOR - y) / FLOOR, 0.0, 1.2), 1.5); }

vec3 temple(vec3 col, vec2 q, vec2 base, float s) {
    vec3 wall = either(rgb(126, 58, 52), rgb(36, 13, 16));
    vec3 roof = either(rgb(142, 30, 32), rgb(104, 22, 24));
    vec3 roofLit = either(rgb(202, 52, 40), rgb(150, 38, 30));
    vec3 trim = either(rgb(248, 196, 92), rgb(240, 172, 74));
    vec3 glow = either(rgb(255, 222, 158), rgb(255, 190, 96));
    vec2 p = (q - base) / s;
    if (abs(p.x) > 4.0 || p.y < -0.2 || p.y > 6.5)
        return col;
    float e = PX / s;
    float wallTop = p.y - 0.42 - 0.12 * step(0.5, fract(p.x * 2.2));
    float wallIn = (1.0 - smoothstep(-e, e, abs(p.x) - 3.6)) * smoothstep(-e, e, p.y) * (1.0 - smoothstep(-e, e, wallTop));
    col = mix(col, wall, wallIn);
    col = mix(col, glow, (1.0 - smoothstep(-e, e, abs(p.x) - 0.14)) * (1.0 - smoothstep(-e, e, p.y - 0.3)) * wallIn);
    for (int w = -1; w <= 1; w++) {
        float fw = float(w);
        vec2 o = p - vec2(fw * 2.2, 0.35);
        int tiers = w == 0 ? 4 : 2;
        float sc = w == 0 ? 1.0 : 0.72;
        for (int i = 0; i < 4; i++) {
            if (i >= tiers)
                break;
            float fi = float(i);
            float y0 = fi * 0.95 * sc;
            float ww = (1.0 - 0.2 * fi) * sc;
            float ax = abs(o.x);
            float hall = (1.0 - smoothstep(-e, e, ax - ww)) * smoothstep(-e, e, o.y - y0) * (1.0 - smoothstep(-e, e, o.y - y0 - 0.5 * sc));
            col = mix(col, wall, hall);
            float wx = fract(o.x / (0.3 * sc) + 0.5) - 0.5;
            float win = (1.0 - smoothstep(-e, e, abs(wx) - 0.08)) * (1.0 - smoothstep(-e, e, abs(o.y - y0 - 0.24 * sc) - 0.11 * sc))
                    * (1.0 - smoothstep(-e, e, ax - ww + 0.12));
            col = mix(col, glow, hall * win);
            float ry = o.y - (y0 + 0.46 * sc);
            float rw = (ww + 0.4 * sc) - ry * 1.7;
            float eave = 0.2 * sc * pow(clamp(ax / (ww + 0.4 * sc), 0.0, 1.0), 5.0);
            float roofIn = (1.0 - smoothstep(-e, e, ax - rw)) * smoothstep(-e, e, ry - eave) * (1.0 - smoothstep(-e, e, ry - 0.34 * sc));
            col = mix(col, o.x < 0.0 ? roofLit : roof, roofIn);
            col = mix(col, trim, roofIn * (1.0 - smoothstep(-e * 1.5, e * 1.5, abs(ry - eave - 0.035) - 0.03)));
        }
    }
    float ty = p.y - 4.05;
    float tw = 0.11 * clamp(1.0 - ty / 1.1, 0.0, 1.0);
    col = mix(col, roof, (1.0 - smoothstep(-e, e, abs(p.x) - tw)) * smoothstep(-e, e, ty) * (1.0 - smoothstep(-e, e, ty - 1.1)));
    col = mix(col, trim, 1.0 - smoothstep(-e, e, length(p - vec2(0.0, 5.25)) - 0.09));
    return col;
}

vec3 ashBank(vec3 col, vec2 q, int k, float hb, float heat, float sunLit) {
    float fk = float(k);
    float inBank = cover(q.y - hb);
    vec3 body = k == 0 ? rgb(88, 24, 28) : k == 1 ? rgb(62, 18, 24) : rgb(40, 12, 17);
    vec3 lit = mix(k == 0 ? rgb(146, 44, 36) : k == 1 ? rgb(112, 32, 32) : rgb(84, 24, 26), rgb(206, 80, 42), heat * (1.0 - 0.25 * fk));
    lit = mix(lit, rgb(234, 124, 62), sunLit * (1.0 - 0.45 * fk));
    vec3 rim = mix(rgb(212, 90, 46), rgb(255, 176, 90), max(heat, sunLit) * (1.0 - 0.3 * fk));
    float hu = hb + 0.016 + 0.022 * billows(q.x + fk * 5.3, 6.0 + fk * 2.0, 80.0 + fk);
    vec3 c = mix(lit, body, cover(q.y - hu));
    c = mix(c, rim, 1.0 - cover(q.y - hb - 0.0035));
    return mix(col, c, inBank);
}

float bankEdge(float x, int k) {
    float fk = float(k);
    float x0 = k == 0 ? 0.15 : k == 1 ? -0.3 : 1.05;
    float x1 = k == 0 ? 2.0 : k == 1 ? 1.25 : 2.0;
    float base = (k == 0 ? 0.775 : k == 1 ? 0.83 : 0.885) + 0.05 * (fbm(vec2(x * 0.9, fk * 7.0 + 1.0)) - 0.5);
    float dp = (x - plumeX(0.92)) / 0.28;
    base -= (0.06 - 0.012 * fk) * exp(-dp * dp);
    base += 0.22 * ((1.0 - smoothstep(x0 - 0.05, x0 + 0.25, x)) + smoothstep(x1 - 0.25, x1 + 0.05, x));
    return base - (0.05 - 0.006 * fk) * billows(x + fk * 3.1, 2.8 + 1.0 * fk, 70.0 + fk);
}

#ifdef LIGHT
// A maple in autumn red, its crown in two tones.
vec3 maple(vec3 col, vec2 q, vec2 b, float s, float sd, vec3 lit, vec3 shade) {
    vec2 p = (q - b) / s;
    col = mix(col, col * 0.72, solid((1.0 - length((p + vec2(0.55, 0.04)) / vec2(1.0, 0.16))) * 0.16 * s));
    if (abs(p.x) > 1.4 || p.y < -0.2 || p.y > 2.6)
        return col;
    float e = s;
    col = mix(col, rgb(70, 42, 44), solid((0.09 - abs(p.x - 0.05 * p.y)) * e) * solid(p.y * e) * solid((1.2 - p.y) * e));
    float d = 1e3, dl = 1e3;
    for (int i = 0; i < 6; i++) {
        vec2 h = hash2(vec2(float(i), sd));
        vec2 c = vec2((h.x - 0.5) * 1.35, 0.78 + 0.85 * h.y * (1.0 - 1.2 * abs(h.x - 0.5)));
        float r = 0.40 + 0.2 * hash(vec2(float(i), sd + 4.0));
        d = min(d, length(p - c) - r);
        dl = min(dl, length(p - c - vec2(0.13, 0.15)) - r * 0.72);
    }
    d += 0.10 * (vnoise(p * 7.0 + sd) - 0.5);
    col = mix(col, shade, solid(-d * e));
    return mix(col, lit, solid(-(dl + 0.16 * (vnoise(p * 6.0 + sd) - 0.5)) * e) * solid(-d * e));
}

vec3 balloon(vec3 col, vec2 q, vec2 c, float s) {
    vec2 p = (q - c) / s;
    if (abs(p.x) > 1.2 || p.y < -2.6 || p.y > 1.2)
        return col;
    float body = p.y > -0.35 ? length(p) - 1.0 : abs(p.x) - mix(0.24, 0.937, smoothstep(-1.45, -0.35, p.y) * 0.75 + 0.25 * (p.y + 1.45) / 1.1);
    body = max(body, -1.42 - p.y);
    float across = p.x / max(sqrt(max(1.0 - p.y * p.y * step(-0.35, p.y), 0.02)) * (p.y < -0.35 ? mix(0.26, 1.0, (p.y + 1.45) / 1.1) : 1.0), 0.05);
    float gore = fract(asin(clamp(across, -1.0, 1.0)) * 1.6 + 0.25);
    vec3 k = mix(rgb(196, 44, 38), rgb(162, 30, 34), smoothstep(0.47, 0.53, gore));
    k = mix(k, k * 0.74, 1.0 - smoothstep(-0.38, -0.32, across));
    k = mix(k, rgb(246, 190, 86), solid((0.10 - abs(p.y - 0.02 - 0.05 * across * across)) * s));
    k = mix(k, rgb(74, 30, 34), solid((-1.22 - p.y) * s));
    col = mix(col, k, solid(-body * s));
    float rope = min(abs(p.x - 0.2 - (p.y + 1.42) * 0.05), abs(p.x + 0.2 + (p.y + 1.42) * 0.05));
    col = mix(col, rgb(74, 42, 44), solid((0.03 - rope) * s) * solid((-1.42 - p.y) * s) * solid((p.y + 2.0) * s));
    float basket = max(abs(p.x) - 0.24, abs(p.y + 2.12) - 0.17);
    col = mix(col, rgb(112, 70, 52), solid(-basket * s));
    return mix(col, rgb(246, 190, 86), solid((0.03 - abs(p.y + 1.98)) * s) * solid((0.27 - abs(p.x)) * s));
}
#endif

vec3 paint(vec2 q) {
    vec2 sun = vec2(aspect * 0.8, 0.47), high = vec2(aspect * 0.86, 0.83);
    float ds = length(q - either(high, sun));
    // ── Sky: flat bands, bowing up round the sun ──
    float t = clamp((q.y - FLOOR) / (1.0 - FLOOR), 0.0, 1.0);
    t = pow(t, 0.8) - 0.12 * exp(-ds * 2.8) + (fbm(vec2(q.x * 1.2, q.y * 4.0)) - 0.5) * 0.04;
    vec3 col = sky(steps(clamp(t, 0.0, 1.0), 11.0));
    col = mix(col, mix(col, either(rgb(255, 250, 230), rgb(255, 176, 84)), either(0.22, 0.16)), cover(either(0.21, 0.24) - ds));
    col = mix(col, mix(col, either(rgb(255, 250, 230), rgb(255, 192, 104)), either(0.35, 0.28)), cover(either(0.135, 0.158) - ds));
    col = mix(col, either(rgb(255, 240, 190), rgb(255, 184, 92)), cover(either(0.076, 0.102) - ds));
    col = mix(col, either(rgb(255, 252, 236), rgb(255, 226, 160)), cover(either(0.060, 0.074) - ds));
    float slit = band(fbm(vec2(q.x * 2.6, q.y * 38.0) + vec2(3.0, 0.0)), 0.62) * smoothstep(0.43, 0.46, q.y) * (1.0 - smoothstep(0.6, 0.64, q.y));
    vec3 slitC = either(rgb(255, 250, 236), mix(rgb(150, 40, 36), rgb(232, 110, 56), exp(-abs(q.x - sun.x) * 3.0)));
    col = mix(col, slitC, slit * either(0.75, 0.85));
    // ── The ash ceiling, far banks first; the plume heaves up in front of them
    //    and into the nearest ──
    float heat = exp(-abs(q.x - plumeX(0.85)) * 1.8);
    float sunLit = exp(-abs(q.x - sun.x) * 2.4);
#ifdef LIGHT
    vec3 cl = rgb(255, 252, 242), cm = rgb(238, 232, 222), cs = rgb(190, 206, 212);
    col = cumulus(col, q, vec2(0.17, 0.80), 0.15, 2.0, high, cl, cm, cs);
    col = cumulus(col, q, vec2(0.05, 0.62), 0.09, 7.0, high, cl, cm, cs);
    col = cumulus(col, q, vec2(aspect * 0.63, 0.90), 0.13, 4.0, high, cl, cm, cs);
    col = cumulus(col, q, vec2(aspect * 0.985, 0.60), 0.12, 9.0, high, cl, cm, cs);
    col = cumulus(col, q, vec2(aspect * 0.60, 0.53), 0.06, 12.0, high, cl, cm, cs);
#else
    col = mix(col, rgb(30, 10, 14), cover(q.y - 0.94 - 0.03 * billows(q.x, 2.0, 66.0)));
    col = ashBank(col, q, 0, bankEdge(q.x, 0), heat, sunLit);
    col = ashBank(col, q, 1, bankEdge(q.x, 1), heat, sunLit);
#endif
    float dAll = plumeDist(q, 0);
    if (dAll < PX * 2.0) {
        vec2 toLight = normalize(either(high, CRATER) - q);
        float warm = 1.0 - smoothstep(0.68, 0.95, q.y);
        vec3 pDark = mix(either(rgb(176, 186, 194), rgb(40, 13, 18)), either(rgb(186, 172, 166), rgb(58, 18, 22)), warm);
        vec3 pMid = mix(either(rgb(214, 216, 214), rgb(70, 21, 25)), either(rgb(222, 206, 192), rgb(120, 36, 30)), warm);
        vec3 pLit = mix(either(rgb(242, 238, 228), rgb(132, 40, 32)), either(rgb(250, 232, 206), rgb(222, 96, 46)), warm);
        vec3 pRim = either(rgb(255, 253, 246), mix(rgb(204, 86, 44), rgb(255, 184, 90), warm));
        int from = plumeDist(q, FRONT) < 0.0 ? FRONT : 0;
        float lb = from == 0 ? 0.04 : 0.024;
        float dl = min(plumeDist(q + toLight * lb, from), plumeDist(q + toLight * lb * 0.6, from) + lb * 0.4);
        float dsh = plumeDist(q - toLight * 0.05, 0);
        vec3 sc = pMid;
        sc = mix(sc, pDark, 1.0 - fill(dsh));
        if (from == 0)
            sc = mix(sc, mix(sc, pDark, 0.6), fill(plumeDist(q + toLight * 0.009, FRONT)));
        sc = mix(sc, pLit, 1.0 - fill(dl));
        float toward = 1.0 - fill(plumeDist(q + toLight * 0.006, 0));
        sc = mix(sc, pRim, (1.0 - fill(dAll + 0.003)) * toward);
        col = mix(col, sc, fill(dAll));
    }
    vec2 fq = (q - CRATER - vec2(0.002, -0.004)) / vec2(0.014, 0.034);
    float tongue = length(vec2(fq.x * (1.0 + fq.y), fq.y)) - 1.0 + 0.8 * (vnoise(vec2(q.x * 160.0, q.y * 40.0)) - 0.5);
    float fl = fill(tongue * 0.02) * step(CRATER.y - 0.01, q.y);
    col = mix(col, rgb(240, 110, 46), fl);
    col = mix(col, rgb(255, 206, 110), fl * fill((tongue + 0.45) * 0.02));
#ifndef LIGHT
    col = ashBank(col, q, 2, bankEdge(q.x, 2), heat, sunLit);
#endif
    // ── Far ranges, hazed with the dusk, rimmed toward the sun ──
    for (int k = 0; k < 2; k++) {
        float fk = float(k);
        float h = FLOOR + 0.03 - 0.012 * fk + (0.075 - 0.02 * fk) * ridge(q.x + fk * 4.0, 2.4 + fk, 50.0 + fk);
        h -= 0.05 * exp(-abs(q.x - sun.x) * 6.0) * (1.0 - fk);
        vec3 c = k == 0 ? either(rgb(168, 194, 196), rgb(196, 86, 56)) : either(rgb(126, 158, 152), rgb(140, 46, 40));
        vec3 rim = k == 0 ? either(rgb(214, 224, 212), rgb(244, 150, 80)) : either(rgb(184, 200, 172), rgb(220, 104, 58));
        col = mix(col, mix(rim, c, cover(h - 0.004 - q.y)), below(h, q.y));
    }
    // ── The volcano: the cone, a shoulder on its right flank and a crag on its
    //    left, each cut by ridges ──
    float cone = below(coneTop(q.x), q.y);
    if (cone > 0.0) {
        vec3 c = rockFace(q, CRATER, 3.4, 11.0, either(rgb(88, 52, 56), rgb(44, 14, 19)), either(rgb(124, 74, 66), rgb(70, 22, 24)),
                          either(rgb(180, 114, 84), rgb(112, 34, 30)), either(rgb(240, 186, 130), rgb(232, 112, 56)), 1.0);
#ifdef LIGHT
        float moss = FLOOR + 0.035 + 0.05 * vnoise(vec2(q.x * 26.0, 4.0)) + 0.03 * vnoise(vec2(q.x * 90.0, 7.0));
        c = mix(c, q.x - CRATER.x > (vnoise(vec2(q.y * 9.0, 15.0)) - 0.5) * 0.06 ? rgb(150, 156, 84) : rgb(104, 122, 74), cover(moss - q.y));
#endif
        for (int i = 0; i < 3; i++) {
            float n = i == 0 ? 0.0 : i == 1 ? -1.0 : 1.0;
            vec3 r = ridges(q, CRATER, 3.4, 11.0);
            float d = abs(r.x - n) * r.z;
            float drop = CRATER.y - q.y;
            float stop = i == 2 ? 0.17 : 1.0;
            float w = (i == 0 ? 0.003 + 0.013 * drop : 0.0022 + 0.008 * drop) * (1.0 - smoothstep(stop - 0.05, stop, drop));
            float on = step(0.012, drop);
            c = mix(c, rgb(210, 84, 44), fill(d - w - 0.004) * on);
            c = mix(c, rgb(66, 19, 20), fill(d - w - 0.0016) * on);
            c = mix(c, rgb(232, 84, 38), fill(d - w) * on);
            c = mix(c, rgb(250, 140, 52), fill(d - w * 0.55) * on);
            c = mix(c, rgb(255, 210, 112), fill(d - w * 0.2) * on);
        }
        col = mix(col, c, cone);
    }
    vec2 shoulder = vec2(0.87, 0.452), crag = vec2(0.3, 0.488);
    float sh = spurTop(q.x, shoulder, 2.3, 1.3, 20.0);
    float inSh = below(sh, q.y);
    if (inSh > 0.0) {
        vec3 c = rockFace(q, shoulder, 4.0, 21.0, either(rgb(98, 60, 58), rgb(52, 16, 20)),
                          either(rgb(138, 84, 68), rgb(84, 26, 26)), either(rgb(194, 126, 90), rgb(128, 40, 32)),
                          either(rgb(248, 200, 142), rgb(244, 140, 72)), 1.0);
        c = mix(c, either(rgb(244, 196, 140), rgb(236, 128, 64)), 1.0 - below(sh - 0.004, q.y));
        col = mix(col, c, inSh);
    }
    float cr = spurTop(q.x, crag, 2.0, 2.1, 30.0);
    float inCr = below(cr, q.y);
    if (inCr > 0.0) {
        vec3 c = rockFace(q, crag, 4.0, 31.0, either(rgb(76, 46, 52), rgb(36, 12, 16)), either(rgb(110, 66, 62), rgb(56, 18, 21)),
                          either(rgb(162, 102, 78), rgb(92, 28, 26)), either(rgb(230, 174, 120), rgb(214, 96, 50)), 1.0);
        c = mix(c, either(rgb(232, 178, 124), rgb(200, 84, 46)), (1.0 - below(cr - 0.004, q.y)) * step(crag.x - 0.02, q.x));
        col = mix(col, c, inCr);
    }
    // ── The cliff across the valley, the temple on it against the sun ──
    float cliffTop = 0.372 - 0.03 * smoothstep(1.58, 1.68, q.x) + (vnoise(vec2(q.x * 30.0, 6.0)) - 0.5) * 0.008;
    float face = 1.24 + (0.372 - q.y) * 0.3 + (vnoise(vec2(q.y * 40.0, 8.0)) - 0.5) * 0.02;
    float cliff = below(cliffTop, q.y) * cover(q.x - face);
    if (cliff > 0.0) {
        float cv = vnoise(vec2(q.x * 26.0, q.y * 4.0));
        vec3 cc = mix(either(rgb(150, 98, 78), rgb(40, 13, 16)), either(rgb(118, 74, 66), rgb(30, 10, 13)), band(cv, 0.55));
#ifdef LIGHT
        cc = mix(cc, rgb(96, 60, 58), cover(vnoise(vec2(q.x * 90.0, q.y * 9.0)) - 0.72));
        cc = mix(cc, rgb(116, 134, 74), 1.0 - below(cliffTop - 0.010 - 0.014 * vnoise(vec2(q.x * 70.0, 1.0)), q.y));
#else
        cc = mix(cc, rgb(200, 84, 46), 1.0 - cover(q.x - face - 0.004));
#endif
        cc = mix(cc, either(rgb(178, 184, 100), rgb(232, 132, 66)), 1.0 - below(cliffTop - 0.004, q.y));
        col = mix(col, cc, cliff);
    }
    col = temple(col, q, vec2(sun.x + 0.01, cliffTop - 0.002), 0.04);
    // ── The valley floor, banded by distance, lit by the river in steps ──
    float floorTop = FLOOR + 0.006 * lobes(q.x, 7.0, 5.0);
    float ground = below(floorTop, q.y);
    if (ground > 0.0) {
        float best = 1e3, rd = 1.0, rw = 0.01, along = 0.0, alongAt = 0.0;
        vec2 a = riverPoint(0.0);
        for (int i = 1; i <= RIVER; i++) {
            vec2 b = riverPoint(float(i) / float(RIVER));
            vec2 ab = b - a;
            float h = clamp(dot(q - a, ab) / dot(ab, ab), 0.0, 1.0);
            vec2 c = a + ab * h;
            float wm = riverWidth(c.y);
            float d = length(q - c);
            if (d / wm < best) {
                best = d / wm;
                rd = d;
                rw = wm;
                alongAt = along + length(ab) * h / wm;
            }
            along += length(ab) / riverWidth((a.y + b.y) * 0.5);
            a = b;
        }
        vec2 pool = (q - vec2(0.565, FLOOR - 0.003)) / vec2(0.08, 0.006);
        float pd = (length(pool) - 1.0) * 0.006;
        float dist = clamp((FLOOR - q.y) / FLOOR, 0.0, 1.0);
        vec3 g = mix(either(rgb(206, 190, 118), rgb(96, 32, 30)), either(rgb(128, 126, 70), rgb(38, 13, 16)), steps(pow(dist, 0.7), 5.0));
        float glowD = min((rd - rw) / (0.008 + 0.03 * dist), pd / 0.006);
#ifdef LIGHT
        g = mix(g, g * 0.90, band(vnoise(vec2(q.x * 14.0 / (0.2 + dist), pow(dist, 0.6) * 46.0)), 0.62));
        g = mix(g, rgb(150, 118, 78), 1.0 - smoothstep(0.96, 1.04, glowD));
#endif
        g = mix(g, either(rgb(104, 72, 62), rgb(112, 36, 30)), 1.0 - band(glowD, either(0.45, 1.0)));
#ifndef LIGHT
        g = mix(g, rgb(168, 56, 36), 1.0 - band(glowD, 0.45));
#endif
        col = mix(col, g, ground);
        float s = min(best, length(pool));
        float wob = (vnoise(vec2(alongAt * 1.4, 3.0)) - 0.5) * 0.3;
        float sw = min(best, 0.45 + 0.55 * length(pool)) + wob;
        vec3 lava = rgb(226, 74, 36);
        lava = mix(lava, rgb(248, 130, 48), 1.0 - band(sw, 0.62));
        lava = mix(lava, rgb(255, 200, 100), 1.0 - band(sw, 0.28));
        vec2 pp = vec2(alongAt * 1.6, s * 2.2);
        float edge = voronoiEdge(pp, 1.0, 0.85);
        float plates = band(edge, 0.09) * band(s + 0.25 * vnoise(pp * 0.7), 0.45);
        lava = mix(lava, either(rgb(92, 60, 58), rgb(74, 22, 20)), plates);
        lava = mix(lava, either(rgb(132, 88, 74), rgb(150, 46, 30)), plates * either(band(edge, 0.24), 1.0 - band(edge, 0.16)));
        lava = mix(lava, either(rgb(82, 52, 52), rgb(64, 18, 18)), band(s, 0.9));
        col = mix(col, lava, (1.0 - band(s, 1.0)) * ground);
    }
#ifdef LIGHT
    for (int i = 0; i < 44; i++) {
        float fi = float(i);
        vec2 h = hash2(vec2(floor(fi / 2.6), 23.0));
        h.x = fract(h.x + 0.07 * (hash(vec2(fi, 3.0)) - 0.5));
        float dep = pow(1.0 - fi / 43.0, 1.25);
        float y = mix(0.03, FLOOR - 0.012, dep);
        float x = h.x < 0.42 ? mix(0.02, 0.60, h.x / 0.42) : mix(1.16, aspect, (h.x - 0.42) / 0.58);
        if (x > 0.42 && x < 0.62 && y < 0.2) x -= 0.2;
        bool green = hash(vec2(fi, 31.0)) < 0.34;
        col = maple(col, q, vec2(x, y), mix(0.032, 0.0075, dep) * mix(0.8, 1.25, h.y), fi + 2.0,
                    green ? rgb(152, 164, 84) : h.y < 0.5 ? rgb(226, 92, 52) : rgb(240, 138, 62),
                    green ? rgb(98, 118, 68) : rgb(170, 44, 42));
    }
    col = balloon(col, q, vec2(aspect * 0.665, 0.70), 0.043);
    col = balloon(col, q, vec2(aspect * 0.735, 0.565), 0.017);
    for (int i = 0; i < 6; i++) {
        float fi = float(i);
        col = mix(col, rgb(92, 60, 62), hawk(q, vec2(aspect * 0.13 + 0.045 * fi,
                                                     0.70 + 0.018 * abs(fi - 2.0) + 0.02 * hash(vec2(fi, 5.0))),
                                                     mix(0.008, 0.013, hash(vec2(fi, 9.0))), fi * 1.7));
    }
#endif
    // ── Foreground: crags on either side, rimmed by the river's light ──
    float fc = 0.25 * pow(max(1.0 - q.x / 0.62, 0.0), 1.3) + 0.035 * ridge(q.x, 5.0, 91.0) * step(q.x, 0.6) - 0.02;
    float inFc = below(fc, q.y);
    if (inFc > 0.0) {
        vec3 c = rockFace(q, vec2(0.06, 0.27), 5.0, 93.0, either(rgb(72, 44, 50), rgb(24, 9, 11)),
                          either(rgb(98, 60, 58), rgb(36, 12, 14)), either(rgb(142, 90, 72), rgb(58, 18, 18)),
                          either(rgb(226, 168, 116), rgb(206, 88, 46)), 1.0);
#ifdef LIGHT
        c = mix(c, rgb(104, 122, 68), 1.0 - below(fc - 0.014 - 0.02 * vnoise(vec2(q.x * 50.0, 1.0)), q.y));
#endif
        c = mix(c, either(rgb(170, 178, 94), rgb(214, 92, 48)), 1.0 - below(fc - 0.005, q.y));
        col = mix(col, c, inFc);
    }
    float rc = 0.17 * pow(max(1.0 - (aspect - q.x) / 0.42, 0.0), 1.2) + 0.03 * ridge(q.x, 6.0, 95.0) * step(aspect - 0.42, q.x) - 0.015;
    float inRc = below(rc, q.y);
    if (inRc > 0.0) {
        vec3 c = rockFace(q, vec2(aspect - 0.04, 0.18), 5.0, 97.0, either(rgb(72, 44, 50), rgb(24, 9, 11)),
                          either(rgb(98, 60, 58), rgb(36, 12, 14)), either(rgb(142, 90, 72), rgb(58, 18, 18)),
                          either(rgb(226, 168, 116), rgb(206, 88, 46)), 1.0);
#ifdef LIGHT
        c = mix(c, rgb(104, 122, 68), 1.0 - below(rc - 0.014 - 0.02 * vnoise(vec2(q.x * 50.0, 1.0)), q.y));
#endif
        c = mix(c, either(rgb(170, 178, 94), rgb(214, 92, 48)), 1.0 - below(rc - 0.005, q.y));
        col = mix(col, c, inRc);
    }
    // ── Embers drifting up from the lava with the wind, small far off and large
    //    near, thickest over the river and the crater ──
    for (int i = 0; i < either(22, 110); i++) {
        float fi = float(i);
        vec2 h = hash2(vec2(fi, 4.2));
        float near = pow(hash(vec2(fi, 9.0)), 3.0);
        float rise = h.y * h.y;
        vec2 src = i < 40 ? vec2(CRATER.x, CRATER.y) : riverPoint(hash(vec2(fi, 6.0)));
        vec2 e = src + vec2((h.x - 0.35) * 0.5 + rise * 0.4, rise * (i < 40 ? 0.3 : 0.5));
        if (i >= 90)
            e = vec2(h.x * aspect, 0.05 + 0.6 * h.y);
        float r = mix(0.0013, 0.0065, near);
        float d = length((q - e) * vec2(1.0, mix(1.0, 0.6, near)));
        float fade = 1.0 - 0.6 * rise;
        col = mix(col, rgb(240, 110, 48), fill(d - r) * fade);
        col = mix(col, rgb(255, 212, 132), fill(d - r * 0.5) * fade);
    }
    return col;
}
