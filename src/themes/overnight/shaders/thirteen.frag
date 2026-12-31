// Her thirteenth birthday, in 1987: a dollhouse made by hand, and the wish coming off its roof.

// ── A two-tier birthday cake on a stand, its foot at the origin ──

void cake(inout vec3 col, vec2 q, vec2 at, vec3 ice, vec3 drip, vec3 trim, vec3 stand) {
    vec2 p = q - at;
    if (abs(p.x) > 0.24 || p.y < -0.02 || p.y > 0.36)
        return;
    vec3 shade = mix(ice, drip, 0.30) * 0.92;
    put(col, stand * 0.80, max(abs(p.x) - 0.022 - 0.045 * pow(clamp(1.0 - p.y / 0.045, 0.0, 1.0), 3.0), abs(p.y - 0.022) - 0.024));
    put(col, stand, sdRoundRect(p - vec2(0.0, 0.050), vec2(0.176, 0.0065), 0.006));
    for (int i = 0; i < 2; i++) {
        float w = i == 0 ? 0.150 : 0.100, lo = i == 0 ? 0.056 : 0.142, hi = i == 0 ? 0.142 : 0.214;
        float tier = sdRoundRect(p - vec2(0.0, (lo + hi) * 0.5), vec2(w, (hi - lo) * 0.5), 0.010);
        put(col, ice, tier);
        put(col, shade, max(tier, w * 0.45 - p.x));
        put(col, mix(ice, vec3(1.0), 0.55), max(tier, abs(p.x + w * 0.76) - w * 0.055));
        float x = p.x / w * 4.5, lobe = abs(fract(x) - 0.5) * 2.0;
        float len = 0.016 + 0.024 * hash(vec2(floor(x), float(i) + 2.0));
        float run = hi - len * sqrt(max(0.0, 1.0 - lobe * lobe)) - 0.009;
        put(col, drip, max(tier, run - p.y));
        put(col, mix(drip, vec3(1.0), 0.45), max(max(tier, run + 0.004 - p.y), abs(p.y - hi + 0.006) - 0.0022));
        float b = (floor(p.x / 0.0150) + 0.5) * 0.0150;
        put(col, trim, max(length(vec2(p.x - b, p.y - lo - 0.005)) - 0.0068, abs(p.x) - w));
        put(col, mix(trim, vec3(1.0), 0.5), max(length(vec2(p.x - b + 0.0018, p.y - lo - 0.0072)) - 0.0022, abs(p.x) - w));
    }
}

void candles(inout vec3 col, vec2 q, vec2 at, int count, vec3 a, vec3 b) {
    vec2 p = q - at;
    for (int i = 0; i < count; i++) {
        float f = count == 1 ? 0.0 : float(i) / float(count - 1) * 2.0 - 1.0;
        vec2 c = p - vec2(f * 0.088, 0.206 + 0.009 * (i % 2 == 0 ? 1.0 : 0.0));
        if (abs(c.x) > 0.02 || c.y > 0.09)
            continue;
        float stick = max(abs(c.x) - 0.0034, abs(c.y - 0.021) - 0.021);
        vec3 wax = i % 2 == 0 ? a : b;
        put(col, mix(wax, vec3(1.0), 0.75 * step(0.5, fract((c.y + c.x * 1.2) / 0.012))), stick);
        vec2 w = c - vec2(0.0, 0.053);
        col = mix(col, vec3(1.0, 0.88, 0.55), 0.35 * fill(length(w) - 0.0145));
        float flame = length(vec2(w.x * (1.0 + max(0.0, w.y) * 70.0), w.y * 0.62)) - 0.0056;
        put(col, vec3(1.0, 0.70, 0.22), flame);
        put(col, vec3(1.0, 0.96, 0.74), length(vec2(w.x * 1.5, (w.y + 0.002) * 0.9)) - 0.0034);
    }
}

// A page she has cut out of a magazine, and what she wants from it.
void clipping(inout vec3 col, vec2 q, vec2 at, float turn) {
    const vec3 RED = vec3(0.86, 0.10, 0.40), PEN = vec3(0.46, 0.27, 0.86);
    vec2 p = rot(q - at, -turn), h = vec2(0.086, 0.106);
    put(col, vec3(0.58, 0.55, 0.70), box(p - vec2(0.006, -0.004), -h, h));
    put(col, vec3(1.0, 0.98, 0.92), box(p, -h, h));
    put(col, RED, box(p, vec2(-0.074, 0.078), vec2(0.022, 0.094)));
    float s = 0.098;
    vec2 n = p - vec2(0.0, 0.016);
    put(col, RED, (min(bone((n + vec2(0.034, 0.0)) / s, 3), bone((n - vec2(0.032, 0.0)) / s, 0)) - 0.082) * s);
    // Ringed twice, in a hurry.
    float a = atan(n.y, n.x);
    vec2 r = vec2(0.078, 0.058) * (1.0 + 0.045 * sin(a * 2.0 + 0.7) + 0.02 * sin(a * 3.0));
    put(col, PEN, abs((length(n / r) - 1.0) * 0.062) - 0.0021);
    vec2 r2 = vec2(0.074, 0.060) * (1.0 + 0.05 * sin(a * 2.0 + 2.4));
    put(col, PEN, max(abs((length((n - vec2(0.002, 0.001)) / r2) - 1.0) * 0.062) - 0.0018, n.x - n.y * 0.4 - 0.030));
    for (int i = 0; i < 3; i++)
        put(col, vec3(0.42, 0.16, 0.33), box(p, vec2(-0.074, -0.066 - 0.013 * float(i)), vec2(0.030 - 0.022 * float(i), -0.061 - 0.013 * float(i))));
    butterfly(col, rot(p - vec2(0.056, 0.082), 0.25), 0.024, vec3(1.0, 0.35, 0.62), vec3(1.0, 0.82, 0.40), vec3(0.42, 0.16, 0.33));
}

void present(inout vec3 col, vec2 q, vec2 at, vec2 h, vec3 paper, vec3 bow, bool dots) {
    vec2 p = q - at;
    float d = box(p, vec2(-h.x, 0.0), vec2(h.x, h.y));
    put(col, paper, d);
    if (dots) {
        vec2 g = p / 0.022, id = floor(g);
        put(col, mix(paper, vec3(1.0), 0.65), max(d, length((fract(g + vec2(0.5 * mod(id.y, 2.0), 0.0)) - 0.5) * 0.022) - 0.0042));
    }
    put(col, paper * 0.82, max(d, h.x * 0.55 - p.x));
    put(col, bow, box(p, vec2(-0.010, 0.0), vec2(0.010, h.y)));
    float lid = box(p, vec2(-h.x - 0.005, h.y - 0.020), vec2(h.x + 0.005, h.y + 0.004));
    put(col, mix(paper, vec3(1.0), 0.22), lid);
    put(col, bow, max(lid, abs(p.x) - 0.011));
    vec2 b = vec2(abs(p.x), p.y - h.y - 0.018);
    float loop = ellipse(rot(b - vec2(0.021, 0.002), -0.45), vec2(0.021, 0.0125));
    put(col, bow, loop);
    put(col, bow * 0.72, ellipse(rot(b - vec2(0.023, 0.003), -0.45), vec2(0.011, 0.0055)));
    put(col, mix(bow, vec3(1.0), 0.25), length(b - vec2(0.0, -0.004)) - 0.0085);
}

const vec3 ROSE = vec3(1.0, 0.42, 0.64), CREAM = vec3(0.98, 0.98, 0.99), INK = vec3(0.21, 0.17, 0.32);
const vec3 LEMON = vec3(0.97, 0.85, 0.56), MINT = vec3(0.20, 0.68, 0.59), SILVER = vec3(0.80, 0.81, 0.87), LILAC = vec3(0.74, 0.64, 0.92);

/// Foil fringe, hung from `top`: thin strips, each twisting to and from the light.
void tinsel(inout vec3 col, vec2 q, float top, float hem) {
    float x = q.x + 0.0016 * sin(q.y * 13.0 + q.x * 9.0), n = x / 0.0078, id = floor(n), f = abs(fract(n) - 0.5);
    vec2 h = hash2(vec2(id, 4.0));
    float end = hem + 0.050 * h.x * h.x, d = max(q.y - top, end - q.y);
    if (d > PX)
        return;
    float lit = 0.66 * vnoise(vec2(id * 3.7, q.y * mix(3.0, 8.0, h.y) + 40.0 * h.x)) + 0.20 * h.y + 0.14 * (0.5 + 0.5 * sin(q.x * 52.0));
    vec3 c = mix(rgb(146, 149, 172), rgb(224, 226, 236), tiers(lit * 1.7, 4.0));
    c = mix(c, vec3(1.0), smoothstep(0.56, 0.59, lit));
    // A little of the room's colors in it.
    c = mix(c, h.x > 0.5 ? LILAC : MINT, 0.16 * step(0.70, h.y));
    c *= 1.0 - 0.12 * smoothstep(0.34, 0.46, f);
    put(col, c, d);
}

void house(inout vec3 col, vec2 q, vec2 at, float s, vec3 wall, vec3 roof, vec3 door) {
    vec2 p = (q - at) / s;
    if (abs(p.x) > 1.4 || p.y < 0.0 || p.y > 1.7)
        return;
    float px = PX;
    PX = px / s;
    put(col, wall, box(p, vec2(-1.0, 0.0), vec2(1.0, 0.62)));
    put(col, roof, max(max(abs(p.x) + (p.y - 0.58) * 0.75 - 1.12, 0.58 - p.y), p.y - 0.98));
    put(col, roof * 0.85, box(p, vec2(0.50, 0.9), vec2(0.68, 1.22)));
    put(col, wall * 0.96 + 0.03, max(abs(p.x + 0.42) - 0.46, max(-p.y, p.y - 0.70 - (0.46 - abs(p.x + 0.42)) * 0.85)));
    put(col, roof, abs(p.y - 0.70 - (0.52 - abs(p.x + 0.42)) * 0.85) * 0.76 - 0.045 + max(0.0, abs(p.x + 0.42) - 0.52));
    put(col, door, box(p, vec2(0.26, 0.0), vec2(0.50, 0.44)));
    for (int i = 0; i < 2; i++) {
        vec2 w = p - vec2(i == 0 ? -0.42 : 0.78, 0.33);
        float hw = i == 0 ? 0.24 : 0.13;
        put(col, CREAM, box(w, vec2(-hw, -0.14), vec2(hw, 0.14)));
        put(col, rgb(126, 176, 214), max(box(w, vec2(-hw + 0.03, -0.11), vec2(hw - 0.03, 0.11)), 0.014 - min(abs(w.x), abs(w.y))));
    }
    PX = px;
}

vec3 outside(vec2 q) {
    float t = (q.y - 0.50) / 0.45;
    vec3 col = mix(rgb(255, 236, 218), rgb(122, 194, 240), tiers(clamp(t + 0.03 * sin(q.x * 9.0), 0.0, 1.0), 8.0));
    float ds = length(q - vec2(1.520, 0.835));
    col = mix(col, rgb(255, 248, 214), 0.35 * fill(ds - 0.090) + 0.35 * fill(ds - 0.062));
    put(col, rgb(255, 238, 160), ds - 0.040);
    for (int i = 0; i < 3; i++) {
        vec2 c = i == 0 ? vec2(1.190, 0.840) : i == 1 ? vec2(1.400, 0.755) : vec2(1.600, 0.720);
        vec2 p = (q - c) / (i == 0 ? 1.0 : 0.75);
        float d = min(min(length(p - vec2(-0.030, 0.006)) - 0.019, length(p - vec2(0.004, 0.016)) - 0.027), length(p - vec2(0.036, 0.004)) - 0.017);
        put(col, CREAM, max(d, -p.y - 0.006));
    }
    put(col, rgb(150, 206, 170), q.y - 0.548 - 0.022 * vnoise(vec2(q.x * 16.0, 2.0)) - 0.012 * abs(sin(q.x * 44.0)));
    put(col, rgb(166, 216, 130), q.y - 0.505);
    house(col, q, vec2(1.150, 0.487), 0.074, rgb(255, 238, 196), rgb(196, 108, 112), MINT);
    house(col, q, vec2(1.560, 0.487), 0.074, rgb(196, 224, 244), rgb(126, 118, 170), ROSE);
    house(col, q, vec2(1.355, 0.472), 0.098, rgb(255, 214, 190), rgb(150, 96, 124), LEMON);
    for (int i = 0; i < 3; i++) {
        vec2 p = q - (i == 0 ? vec2(1.245, 0.470) : i == 1 ? vec2(1.478, 0.470) : vec2(1.640, 0.460));
        put(col, rgb(142, 96, 90), box(p, vec2(-0.004, 0.0), vec2(0.004, 0.06)));
        float d = min(min(length(p - vec2(-0.018, 0.072)) - 0.022, length(p - vec2(0.018, 0.074)) - 0.021), length(p - vec2(0.0, 0.096)) - 0.025);
        put(col, rgb(92, 172, 126), d);
        put(col, rgb(142, 206, 140), max(d, length(p - vec2(-0.010, 0.106)) - 0.026));
    }
    put(col, rgb(136, 200, 112), q.y - 0.472);
    float road = q.y - 0.432 - 0.004 * sin(q.x * 6.0);
    put(col, rgb(236, 224, 220), road - 0.008);
    put(col, rgb(166, 158, 184), road);
    float picket = max(abs(fract(q.x / 0.020) - 0.5) * 0.020 - 0.0066, q.y - 0.418 - 0.006 * (1.0 - abs(fract(q.x / 0.020) - 0.5) * 2.0));
    put(col, CREAM, min(picket, abs(q.y - 0.402) - 0.004));
    return col;
}

void posters(inout vec3 col, vec2 q) {
    // Two bikes, and a heart, taped to the wall.
    vec2 p = rot(q - vec2(0.752, 0.785), 0.035);
    put(col, rgb(172, 164, 200), box(p - vec2(0.005, -0.006), vec2(-0.078, -0.100), vec2(0.078, 0.092)));
    put(col, CREAM, box(p, vec2(-0.078, -0.100), vec2(0.078, 0.092)));
    snapshot(col, p - vec2(0.0, 0.004), vec2(0.068, 0.078));
    put(col, mix(LEMON, CREAM, 0.35), box(rot(p - vec2(0.0, 0.092), 0.12), vec2(-0.026, -0.009), vec2(0.026, 0.009)));
    vec2 k = rot(q - vec2(0.915, 0.800), -0.05);
    put(col, rgb(172, 164, 200), box(k - vec2(0.004, -0.005), vec2(-0.060, -0.075), vec2(0.060, 0.075)));
    put(col, MINT, box(k, vec2(-0.060, -0.075), vec2(0.060, 0.075)));
    put(col, CREAM, heart((k + vec2(0.0, 0.046)) / 0.086) * 0.086 - 0.006);
    put(col, ROSE, heart((k + vec2(0.0, 0.046)) / 0.086) * 0.086);
}

// A push-button telephone with its curly cord, which goes round behind it.
void phone(inout vec3 col, vec2 q, vec2 at) {
    vec2 p = q - at;
    vec3 body = rgb(52, 176, 152), dark = rgb(20, 116, 104);
    for (int i = 0; i < 46; i++) {
        float t = float(i) / 45.0;
        vec2 c = vec2(-0.066, 0.036) + vec2(-0.066 * sin(t * PI), 0.030 * cos(t * PI));
        put(col, dark, abs(length(p - c) - 0.0050) - 0.0013);
    }
    put(col, dark, sdRoundRect(vec2(abs(p.x) - 0.040, p.y - 0.064), vec2(0.011, 0.014), 0.003));
    float base = max(abs(p.x) - 0.076 + p.y * 0.42, abs(p.y - 0.030) - 0.030);
    put(col, body, base);
    put(col, dark, max(base, p.y - 0.006));
    for (int y = 0; y < 4; y++)
        for (int x = 0; x < 3; x++)
            put(col, CREAM, sdRoundRect(p - vec2(-0.017 + 0.017 * float(x), 0.0145 + 0.0112 * float(y)), vec2(0.0058, 0.0037), 0.0015));
    float bar = max(length((p - vec2(0.0, 0.038)) / vec2(1.0, 0.62)) - 0.082, 0.064 - p.y);
    bar = min(max(bar, -(length((p - vec2(0.0, 0.024)) / vec2(1.0, 0.62)) - 0.074)),
              sdRoundRect(vec2(abs(p.x) - 0.066, p.y - 0.070), vec2(0.019, 0.013), 0.007));
    put(col, mix(body, vec3(1.0), 0.18), bar);
}

vec3 paint(vec2 q) {
    PX = 0.75 / resolution.y;
    // ── The wall: striped paper with little hearts ──
    float s = q.x / 0.0741, id = floor(s);
    vec3 col = mix(rgb(216, 217, 230), rgb(230, 231, 240), step(0.5, fract(s)));
    vec2 g = vec2(fract(s) - 0.75, fract(q.y / 0.092 + 0.5 * mod(id, 2.0)) - 0.5) * vec2(0.0741, 0.092);
    put(col, rgb(196, 182, 226), heart(g / 0.0145 + vec2(0.0, 0.5)) * 0.0145);
    // ── Sun from the window lies over the wall ──
    float beam = (q.x - 1.05) + (0.80 - q.y) * 0.9;
    col = mix(col, rgb(255, 238, 214), 0.30 * step(q.x, 1.05) * fill(abs(beam + 0.36) - 0.10));
    posters(col, q);
    if (q.x > PANE0.x - 0.03 && q.y > PANE0.y - 0.06) {
        if (box(q, PANE0, PANE1) < PX)
            col = outside(q);
        frame(col, q, CREAM, rgb(186, 184, 208), 1.0);
    }
    curtain(col, q, -1.0, rgb(188, 166, 228), rgb(158, 134, 206), rgb(222, 208, 246), 1.0);
    curtain(col, q, 1.0, rgb(188, 166, 228), rgb(158, 134, 206), rgb(222, 208, 246), 1.0);
    put(col, rgb(168, 170, 188), sdSeg(q, vec2(0.985, 0.972), vec2(1.730, 0.972)) - 0.0065);
    put(col, rgb(168, 170, 188), min(length(q - vec2(0.982, 0.972)), length(q - vec2(1.733, 0.972))) - 0.013);
    // ── Tinsel and flags, on a string from corner to corner ──
    float sag = 0.955 - 0.105 * 4.0 * (q.x / 0.98) * (1.0 - q.x / 0.98);
    if (q.x < 0.98) {
        if (q.x < 0.655)
            tinsel(col, q, sag, 0.300);
        put(col, INK * 1.3, abs(q.y - sag) - 0.0011);
        float n = q.x / 0.070, f = fract(n) - 0.5;
        int k = int(mod(floor(n), 5.0));
        vec3 tone = k == 0 ? MINT : k == 1 ? LILAC : k == 2 ? ROSE : k == 3 ? CREAM : rgb(120, 206, 190);
        put(col, tone, max(abs(f) * 0.070 - 0.027 * (1.0 - (sag - q.y) / 0.056), max(q.y - sag, sag - 0.056 - q.y)));
    }
    // ── The dresser ──
    const float TOP = 0.205;
    put(col, rgb(150, 144, 182), q.y - TOP - 0.004);
    put(col, rgb(250, 250, 253), q.y - TOP);
    put(col, rgb(204, 202, 220), q.y - TOP + 0.024);
    put(col, rgb(232, 231, 241), q.y - TOP + 0.030);
    vec2 dr = vec2(fract(q.x / 0.593) * 0.593 - 0.2965, q.y - 0.075);
    float drawer = sdRoundRect(dr, vec2(0.272, 0.078), 0.008);
    put(col, rgb(200, 198, 218), abs(drawer) - 0.0022);
    put(col, rgb(241, 241, 248), drawer + 0.004);
    put(col, rgb(20, 122, 108), length(dr - vec2(0.0, 0.010)) - 0.0145);
    put(col, rgb(48, 178, 154), length(dr - vec2(-0.0015, 0.012)) - 0.0110);
    put(col, rgb(214, 255, 242), length(dr - vec2(-0.004, 0.015)) - 0.0040);
    // ── Balloons, tied to the presents ──
    ribbonTo(col, q, vec2(0.205, 0.460), vec2(0.215, 0.32), INK);
    ribbonTo(col, q, vec2(0.468, 0.465), vec2(0.345, 0.29), INK);
    foil(col, q, vec2(0.200, 0.665), 0.440, 0.07, 1, rgb(4, 84, 78), rgb(34, 164, 142), rgb(218, 255, 243));
    foil(col, q, vec2(0.462, 0.680), 0.440, -0.06, 3, rgb(4, 84, 78), rgb(34, 164, 142), rgb(218, 255, 243));
    clipping(col, q, vec2(0.502, TOP + 0.112), 0.09);
    present(col, q, vec2(0.215, TOP), vec2(0.088, 0.095), MINT, ROSE, true);
    present(col, q, vec2(0.345, TOP), vec2(0.058, 0.064), LILAC, SILVER, false);
    dollhouse(col, q, vec2(0.800, TOP), 0.360, House(rgb(236, 234, 245), rgb(240, 84, 142), vec3(1.0, 1.0, 1.0), rgb(188, 214, 240),
                                                     rgb(220, 206, 244), rgb(250, 228, 176), rgb(166, 220, 204), INK));
    cake(col, q, vec2(1.300, TOP), rgb(255, 250, 242), ROSE, rgb(255, 219, 107), rgb(206, 232, 240));
    candles(col, q, vec2(1.300, TOP), 13, ROSE, rgb(133, 199, 245));
    phone(col, q, vec2(1.640, TOP));
    wish(col, q, vec2(0.560, 0.368), vec2(0.640, 0.560), rgb(236, 246, 255), rgb(38, 168, 144), rgb(168, 130, 230));
    return col;
}
