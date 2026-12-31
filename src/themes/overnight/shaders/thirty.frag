// The same wish, come true: thirty, in New York, with the dollhouse still on the table.

float sq(float x) { return x * x; }

/// A small printed digit, a unit tall and half as wide, from its bottom left.
float digit(vec2 p, int n) {
    int on = n == 0 ? 63 : n == 2 ? 91 : n == 4 ? 102 : n == 7 ? 7 : 127;
    float d = 1e3;
    if ((on & 1) != 0) d = min(d, sdSeg(p, vec2(0.0, 1.0), vec2(0.5, 1.0)));
    if ((on & 2) != 0) d = min(d, sdSeg(p, vec2(0.5, 1.0), vec2(0.5, 0.5)));
    if ((on & 4) != 0) d = min(d, sdSeg(p, vec2(0.5, 0.5), vec2(0.5, 0.0)));
    if ((on & 8) != 0) d = min(d, sdSeg(p, vec2(0.0, 0.0), vec2(0.5, 0.0)));
    if ((on & 16) != 0) d = min(d, sdSeg(p, vec2(0.0, 0.0), vec2(0.0, 0.5)));
    if ((on & 32) != 0) d = min(d, sdSeg(p, vec2(0.0, 0.5), vec2(0.0, 1.0)));
    if ((on & 64) != 0) d = min(d, sdSeg(p, vec2(0.0, 0.5), vec2(0.5, 0.5)));
    return d - 0.10;
}

// A pile of magazines lying on the table, spines toward us.
void glossies(inout vec3 col, vec2 q, vec2 at, int count, vec3 a, vec3 b, vec3 c, vec3 paper) {
    for (int i = 0; i < count; i++) {
        float f = float(i), shift = 0.018 * (hash(vec2(f, 5.0)) - 0.5);
        vec2 p = q - at - vec2(shift, 0.0085 + 0.0165 * f);
        vec3 tone = i % 3 == 0 ? a : i % 3 == 1 ? b : c;
        put(col, tone, sdRoundRect(p, vec2(0.118, 0.0078), 0.003));
        put(col, paper, box(p, vec2(0.050, -0.0045), vec2(0.119, 0.0045)));
        put(col, paper * 0.86, max(box(p, vec2(0.050, -0.0045), vec2(0.119, 0.0045)), abs(fract(p.y / 0.003) - 0.5) * 0.003 - 0.0005));
        put(col, mix(tone, vec3(1.0), 0.75), box(p, vec2(-0.100, -0.0025), vec2(-0.055 + 0.03 * hash(vec2(f, 9.0)), 0.0025)));
    }
}

const vec3 CREAM = vec3(0.97, 0.97, 0.99), INK = vec3(0.07, 0.06, 0.11);
const vec3 SILVER = vec3(0.80, 0.81, 0.87), GREEN = vec3(0.13, 0.62, 0.52), ROSE = vec3(1.0, 0.36, 0.62);

void row(inout vec3 col, vec2 q, float wide, float base, float low, float high, float seed, vec3 dark, float glow) {
    float i = floor(q.x / wide);
    vec2 h = hash2(vec2(i, seed)), k = hash2(vec2(i, seed + 9.0));
    float w = wide * mix(0.40, 0.505, h.x), top = base + mix(low, high, h.y), x = q.x - (i + 0.5) * wide;
    float d = max(abs(x) - w, q.y - top);
    if (k.y > 0.55)
        d = min(d, max(abs(x) - w * 0.6, q.y - top - 0.018));
    if (k.y > 0.82)
        d = min(d, max(abs(x) - 0.0012, q.y - top - 0.055));
    vec3 c = x > w * 0.35 ? dark * 0.82 : dark;
    vec2 cell = vec2(w * 2.0 / floor(w * 2.0 / 0.0092), 0.0125), g = vec2(x + w, top - 0.006 - q.y) / cell, f = abs(fract(g) - 0.5) * cell;
    float on = step(1.0 - glow, hash(floor(g) + vec2(i * 7.0, seed))) * step(0.0, g.y) * step(abs(x), w - 0.001);
    vec3 lamp = hash(floor(g) + i) > 0.8 ? rgb(168, 240, 220) : rgb(255, 222, 164);
    col = mix(col, mix(c, lamp, on * fill(max(f.x - 0.0026, f.y - 0.0037))), fill(d));
}

// A tall stepped tower with a mast, lit green at the top.
void tower(inout vec3 col, vec2 q, float x, float base, float s) {
    vec2 p = vec2(abs(q.x - x), q.y - base) / s;
    float d = 1e3, px = PX;
    if (p.x > 0.2 || p.y > 1.15)
        return;
    PX = px / s;
    d = min(d, max(p.x - 0.120, p.y - 0.40));
    d = min(d, max(p.x - 0.092, p.y - 0.66));
    d = min(d, max(p.x - 0.074, p.y - 0.74));
    d = min(d, max(p.x - 0.050, p.y - 0.79));
    d = min(d, max(p.x - 0.026, p.y - 0.87));
    vec3 c = q.x > x ? rgb(54, 28, 72) : rgb(72, 42, 94);
    vec2 g = vec2(p.x / 0.0165, p.y / 0.0220), f = abs(fract(g) - 0.5) * vec2(0.0165, 0.022);
    c = mix(c, rgb(255, 214, 150), fill(max(f.x - 0.0042, f.y - 0.0068)) * step(0.38, hash(floor(g) + (q.x > x ? 5.0 : 0.0))) * step(p.y, 0.655));
    float lit = smoothstep(0.660, 0.664, p.y);
    c = mix(c, mix(rgb(34, 190, 152), rgb(200, 255, 238), smoothstep(0.66, 0.88, p.y)), lit * (0.55 + 0.45 * step(0.42, fract(p.x / 0.013))));
    put(col, c, d);
    put(col, rgb(222, 246, 242), max(p.x - 0.0065 * (1.0 - (p.y - 0.87) / 0.22), abs(p.y - 0.965) - 0.100));
    PX = px;
}

vec3 outside(vec2 q) {
    float t = (q.y - 0.42) / 0.52;
    vec3 col = mix(rgb(226, 104, 158), rgb(30, 18, 52), tiers(clamp(pow(clamp(t, 0.0, 1.0), 0.75) + 0.02 * sin(q.x * 8.0), 0.0, 1.0), 10.0));
    col = mix(col, CREAM, starField(q, 0.030, 0.45, 3.0, 0.0018, 0.0006, PX) * smoothstep(0.70, 0.82, q.y));
    vec2 m = q - vec2(1.195, 0.828);
    col = mix(col, rgb(226, 228, 244), 0.12 * fill(length(m) - 0.082) + 0.14 * fill(length(m) - 0.060));
    put(col, rgb(240, 241, 248), length(m) - 0.040);
    put(col, rgb(206, 206, 224), max(length(m) - 0.040, min(length(m - vec2(0.012, 0.010)) - 0.011, length(m + vec2(0.014, 0.012)) - 0.008)));
    row(col, q, 0.036, 0.42, 0.06, 0.20, 3.0, rgb(132, 66, 130), 0.18);
    tower(col, q, 1.435, 0.42, 0.440);
    row(col, q + 0.013, 0.050, 0.40, 0.04, 0.20, 12.0, rgb(80, 44, 98), 0.45);
    row(col, q + 0.031, 0.064, 0.36, 0.02, 0.125, 25.0, rgb(44, 24, 62), 0.60);
    return col;
}

// On the wall, framed: a cover she made, and the two bikes.
void covers(inout vec3 col, vec2 q) {
    for (int i = 0; i < 2; i++) {
        vec2 p = q - (i == 0 ? vec2(0.732, 0.785) : vec2(0.910, 0.785));
        put(col, INK, box(p - vec2(0.006, -0.008), vec2(-0.082, -0.112), vec2(0.082, 0.112)));
        put(col, SILVER, box(p, vec2(-0.082, -0.112), vec2(0.082, 0.112)));
        put(col, CREAM, box(p, vec2(-0.076, -0.106), vec2(0.076, 0.106)));
        if (i == 1) {
            snapshot(col, p, vec2(0.062, 0.078));
            continue;
        }
        put(col, rgb(255, 178, 204), box(p, vec2(-0.066, -0.096), vec2(0.066, 0.096)));
        const vec3 RED = vec3(0.77, 0.07, 0.35);
        put(col, RED, box(p, vec2(-0.056, 0.062), vec2(0.056, 0.086)));
        put(col, rgb(255, 178, 204), min(box(p, vec2(-0.045, 0.070), vec2(-0.006, 0.078)), box(p, vec2(0.004, 0.070), vec2(0.045, 0.078))));
        for (int k = 0; k < 4; k++)
            put(col, RED, box(p, vec2(k < 2 ? -0.056 : 0.018, -0.080 + 0.011 * float(k % 2)),
                              vec2(k < 2 ? -0.022 - 0.010 * float(k) : 0.056 - 0.008 * float(k % 2), -0.076 + 0.011 * float(k % 2))));
        vec2 m = p / 0.050;
        float x = abs(m.x), arch = 1.0 - x * x, top = 0.44 * arch * (0.80 + 0.35 * smoothstep(0.0, 0.32, x)), low = -0.50 * arch;
        put(col, rgb(214, 20, 92), max(m.y - top, low - m.y) * 0.040);
        put(col, rgb(108, 8, 52), (abs(m.y - 0.02 + 0.04 * cos(m.x * 5.0)) - 0.075 * arch) * 0.040 + max(0.0, x - 0.95));
        put(col, rgb(255, 190, 212), ellipse(m - vec2(-0.20, -0.27), vec2(0.20, 0.055)) * 0.050);
    }
}

// An instant photo of the birthday, kept.
void photo(inout vec3 col, vec2 q, vec2 at, float turn) {
    vec2 p = rot(q - at, -turn), h = vec2(0.062, 0.076);
    put(col, INK, box(p - vec2(0.004, -0.004), -h, h));
    put(col, vec3(1.0, 0.98, 0.95), box(p, -h, h));
    float in_ = box(p, vec2(-0.053, -0.046), vec2(0.053, 0.067));
    put(col, mix(rgb(196, 198, 214), rgb(222, 223, 234), step(0.5, fract(p.x / 0.018))), in_);
    float sag = 0.060 - 0.020 * (1.0 - sq(p.x / 0.053)), n = p.x / 0.0152, f = abs(fract(n) - 0.5);
    int k = int(mod(floor(n), 3.0));
    put(col, k == 0 ? rgb(51, 173, 150) : k == 1 ? rgb(189, 163, 235) : rgb(237, 120, 163),
        max(max(in_, f * 0.0152 - 0.0058 * (1.0 - (sag - p.y) / 0.013)), max(p.y - sag, sag - 0.013 - p.y)));
    foil(col, p, vec2(-0.023, 0.002), 0.088, 0.07, 1, rgb(4, 84, 78), rgb(34, 164, 142), rgb(218, 255, 243));
    foil(col, p, vec2(0.021, 0.003), 0.088, -0.05, 3, rgb(4, 84, 78), rgb(34, 164, 142), rgb(218, 255, 243));
    // '87, in pen.
    vec2 t = p - vec2(0.018, -0.068);
    t.x -= t.y * 0.2;
    float s = 0.0150;
    float pen = min(digit((t - vec2(0.004, 0.0)) / s, 8),
                    min(digit((t - vec2(0.017, 0.0)) / s, 7), sdSeg(t / s, vec2(-0.10, 1.05), vec2(-0.16, 0.75)) - 0.10)) * s;
    put(col, rgb(120, 62, 190), pen);
}

// Open wings set with two rows of crystals, green round teal, and blue ones down the middle.
void pendant(inout vec3 col, vec2 p, float s) {
    vec2 b = vec2(abs(p.x), p.y) / s;
    for (int i = 0; i < 2; i++) {
        float d = i == 0 ? ellipse(rot(b - vec2(0.40, -0.40), -0.80), vec2(0.45, 0.32)) : ellipse(rot(b - vec2(0.60, 0.34), 0.58), vec2(0.64, 0.42));
        put(col, rgb(86, 178, 74), max(d, -0.095 - d) * s);
        put(col, rgb(10, 122, 132), max(d + 0.085, -0.165 - d) * s);
    }
    for (int i = 0; i < 4; i++) {
        vec2 c = b - vec2(0.0, 0.30 - 0.20 * float(i));
        put(col, rgb(52, 142, 206), (length(c) - 0.110) * s);
        put(col, rgb(168, 220, 250), (length(c - vec2(0.0, 0.035)) - 0.045) * s);
    }
}

// A proof from the fashion pages: a party dress of our own, and a butterfly on a chain.
void proof(inout vec3 col, vec2 q, vec2 at, float turn) {
    vec2 p = rot(q - at, -turn), h = vec2(0.152, 0.202);
    put(col, INK, box(p - vec2(0.009, -0.005), -h, h));
    put(col, rgb(247, 247, 251), box(p, -h, h));
    vec2 c = abs(p) - h + 0.014;
    put(col, rgb(96, 92, 122), max(min(abs(c.x), abs(c.y)) - 0.0008, max(abs(c.x), abs(c.y)) - 0.012));
    // 2004, and a few lines.
    vec2 t = p - vec2(-0.128, 0.150);
    float s = 0.0185, d = 1e3;
    for (int i = 0; i < 4; i++)
        d = min(d, digit((t - vec2(0.0155 * float(i), 0.0)) / s, i == 0 ? 2 : i == 3 ? 4 : 0) * s);
    put(col, rgb(16, 128, 110), d);
    for (int i = 0; i < 4; i++)
        put(col, rgb(96, 92, 122), box(p, vec2(-0.128, 0.132 - 0.011 * float(i)),
                                       vec2(-0.074 - 0.009 * float(i % 2) - 0.006 * float(i / 3), 0.1355 - 0.011 * float(i))));
    // ── The hanger ──
    vec2 g = p - vec2(-0.008, 0.0);
    put(col, rgb(140, 142, 162), min(sdSeg(vec2(abs(g.x), g.y), vec2(0.0, 0.158), vec2(0.050, 0.132)),
                                     sdSeg(g, vec2(0.0, 0.158), vec2(0.0, 0.168))) - 0.0020);
    put(col, rgb(140, 142, 162), max(abs(length(g - vec2(0.004, 0.176)) - 0.0085) - 0.0018, min(-g.x, g.y - 0.176) * 1.0));
    // ── The dress ──
    float down = clamp((0.040 - g.y) / 0.185, 0.0, 1.0);
    float wide = g.y > 0.040 ? mix(0.031, 0.043, (g.y - 0.040) / 0.075) : 0.031 + 0.086 * pow(down, 0.80);
    float hem = -0.128 + 0.16 * g.x + 0.0045 * sin(g.x * 105.0), neck = 0.098 + 0.017 * sin(min(abs(g.x) / 0.043, 1.0) * PI);
    float dress = max(abs(g.x) - wide, max(hem - g.y, g.y - neck)) * 0.85;
    dress = min(dress, sdSeg(vec2(abs(g.x), g.y), vec2(0.030, 0.105), vec2(0.036, 0.140)) - 0.0034);
    float ring = length(g - vec2(-0.150, 0.190)) / 0.0290 + 0.30 * sin(g.x * 22.0), id = mod(floor(ring), 5.0), f = fract(ring);
    vec3 cloth = id < 1.0 ? rgb(104, 212, 168)
            : id < 2.0 ? rgb(164, 198, 236)
            : id < 3.0 ? rgb(122, 26, 50)
            : id < 4.0 ? rgb(162, 112, 214)
            : rgb(40, 172, 160);
    vec3 next = id < 1.0 ? rgb(164, 198, 236)
            : id < 2.0 ? rgb(122, 26, 50)
            : id < 3.0 ? rgb(162, 112, 214)
            : id < 4.0 ? rgb(40, 172, 160)
            : rgb(104, 212, 168);
    cloth = mix(cloth, next, clamp((f - 1.0) * 0.029 / PX + 1.0, 0.0, 1.0));
    float pleat = fract(g.x / wide * 2.6 + 0.2);
    cloth *= 1.0 - 0.14 * step(0.62, pleat) * step(g.y, 0.036);
    put(col, cloth, dress);
    put(col, rgb(255, 250, 240), max(dress, abs(g.y - 0.040) - 0.0030));
    // ── The chain, over the margin ──
    for (int i = 0; i < 40; i++) {
        float x = (float(i) + 0.5) / 20.0 - 1.0;
        put(col, i % 2 == 0 ? rgb(96, 164, 228) : rgb(124, 196, 104), length(p - vec2(0.099 + 0.031 * x, 0.052 + 0.146 * pow(abs(x), 1.7))) - 0.0022);
    }
    pendant(col, p - vec2(0.099, 0.024), 0.036);
}

void coupe(inout vec3 col, vec2 q, vec2 at) {
    vec2 p = q - at;
    put(col, SILVER, max(abs(p.x) - 0.0022 - 0.030 * pow(clamp(1.0 - p.y / 0.030, 0.0, 1.0), 6.0), abs(p.y - 0.040) - 0.040));
    float bowl_ = max(ellipse(p - vec2(0.0, 0.122), vec2(0.046, 0.044)), p.y - 0.122);
    col = mix(col, SILVER, 0.35 * fill(bowl_));
    put(col, rgb(255, 212, 140), max(bowl_ + 0.0035, p.y - 0.112));
    put(col, rgb(255, 240, 200), max(bowl_ + 0.0035, abs(p.y - 0.111) - 0.0015));
    for (int i = 0; i < 9; i++) {
        vec2 h = hash2(vec2(float(i), 40.0));
        put(col, CREAM, length(p - vec2((h.x - 0.5) * 0.05, 0.088 + 0.045 * h.y)) - 0.0017);
    }
    put(col, CREAM, max(abs(bowl_) - 0.0010, 0.112 - p.y));
}

void lipstick(inout vec3 col, vec2 q, vec2 at) {
    vec2 p = q - at;
    put(col, rgb(232, 22, 92), max(box(p, vec2(-0.0125, 0.06), vec2(0.0125, 0.118)), p.y - 0.106 - p.x * 0.85));
    put(col, rgb(255, 120, 164), max(box(p, vec2(-0.0095, 0.06), vec2(-0.0055, 0.118)), p.y - 0.102 - p.x * 0.85));
    put(col, SILVER, box(p, vec2(-0.0155, 0.040), vec2(0.0155, 0.070)));
    put(col, CREAM, box(p, vec2(-0.0110, 0.040), vec2(-0.0060, 0.070)));
    put(col, INK, box(p, vec2(-0.0190, 0.0), vec2(0.0190, 0.044)));
    put(col, rgb(74, 70, 100), box(p, vec2(-0.0140, 0.003), vec2(-0.0095, 0.041)));
}

// A flip phone standing open.
void flip(inout vec3 col, vec2 q, vec2 at) {
    vec2 p = q - at;
    put(col, rgb(150, 153, 174), sdRoundRect(p - vec2(0.0, 0.034), vec2(0.030, 0.034), 0.007));
    for (int y = 0; y < 4; y++)
        for (int x = 0; x < 3; x++)
            put(col, rgb(238, 240, 247), sdRoundRect(p - vec2(-0.016 + 0.016 * float(x), 0.012 + 0.0115 * float(y)), vec2(0.0055, 0.0034), 0.0012));
    vec2 l = p - vec2(0.004, 0.108);
    put(col, rgb(196, 199, 214), sdRoundRect(l, vec2(0.030, 0.038), 0.008));
    put(col, INK, sdRoundRect(l - vec2(0.0, 0.002), vec2(0.024, 0.027), 0.003));
    put(col, rgb(96, 214, 184), sdRoundRect(l - vec2(0.0, 0.002), vec2(0.0215, 0.0245), 0.002));
    put(col, rgb(196, 250, 232), max(sdRoundRect(l - vec2(0.0, 0.002), vec2(0.0215, 0.0245), 0.002), abs(l.y - l.x - 0.010) - 0.0045));
    put(col, SILVER, sdRoundRect(p - vec2(0.002, 0.069), vec2(0.028, 0.0045), 0.004));
}

vec3 paint(vec2 q) {
    PX = 0.75 / resolution.y;
    // ── The wall: panelled, and lit by a lamp from the left ──
    float glow = length((q - vec2(0.05, 0.62)) / vec2(1.35, 1.0));
    vec3 col = mix(rgb(150, 36, 92), rgb(72, 16, 58), tiers(clamp(glow, 0.0, 1.0), 8.0));
    vec2 pn = vec2(fract((q.x + 0.02) / 0.500) * 0.500 - 0.250, q.y - 0.640);
    float mould = sdRoundRect(pn, vec2(0.222, 0.300), 0.004);
    if (q.x < 1.0) {
        put(col, col * 0.78, abs(mould) - 0.0030);
        put(col, col * 1.22, abs(mould + 0.0055) - 0.0016);
    }
    covers(col, q);
    if (q.x > PANE0.x - 0.03 && q.y > PANE0.y - 0.06) {
        if (box(q, PANE0, PANE1) < PX)
            col = outside(q);
        frame(col, q, rgb(38, 13, 36), rgb(196, 190, 210), 0.0);
        put(col, rgb(38, 13, 36), max(min(abs(q.x - 1.282), abs(q.x - 1.560)) - 0.0040, box(q, PANE0, PANE1)));
    }
    curtain(col, q, -1.0, rgb(142, 144, 166), rgb(92, 92, 118), rgb(226, 229, 240), 0.96);
    curtain(col, q, 1.0, rgb(142, 144, 166), rgb(92, 92, 118), rgb(226, 229, 240), 0.96);
    put(col, SILVER, sdSeg(q, vec2(0.985, 0.972), vec2(1.730, 0.972)) - 0.0055);
    // ── The table: black glass, with the lights in it ──
    const float TOP = 0.205;
    put(col, rgb(200, 204, 220), q.y - TOP - 0.003);
    if (q.y < TOP) {
        float deep = TOP - q.y;
        vec3 glass = mix(rgb(62, 30, 58), rgb(22, 11, 26), tiers(clamp(deep / 0.20, 0.0, 1.0), 6.0));
        glass = mix(glass, rgb(190, 196, 216), 0.30 * exp(-sq((q.x - 0.34) / 0.20)) * exp(-deep * 9.0));
        glass = mix(glass, rgb(255, 214, 190), 0.22 * exp(-sq((q.x - 0.800) / 0.17)) * exp(-deep * 11.0));
        glass = mix(glass, rgb(70, 200, 168), 0.20 * exp(-sq((q.x - 1.30) / 0.20)) * exp(-deep * 7.0));
        put(col, glass, q.y - TOP);
        put(col, rgb(112, 62, 98), abs(q.y - 0.030) - 0.0014);
    }
    // ── Balloons ──
    ribbonTo(col, q, vec2(0.196, 0.450), vec2(0.250, TOP), SILVER);
    ribbonTo(col, q, vec2(0.490, 0.465), vec2(0.262, TOP), SILVER);
    foil(col, q, vec2(0.192, 0.665), 0.440, 0.06, 3, rgb(66, 68, 90), rgb(176, 180, 197), rgb(255, 255, 255));
    foil(col, q, vec2(0.492, 0.680), 0.440, -0.05, 0, rgb(66, 68, 90), rgb(176, 180, 197), rgb(255, 255, 255));
    glossies(col, q, vec2(0.245, TOP), 5, ROSE, SILVER, GREEN, CREAM);
    lipstick(col, q, vec2(0.445, TOP));
    coupe(col, q, vec2(0.545, TOP));
    dollhouse(col, q, vec2(0.800, TOP), 0.360, House(rgb(126, 88, 138), rgb(226, 48, 118), rgb(222, 222, 236), rgb(255, 206, 150),
                                                     rgb(236, 196, 206), rgb(255, 190, 120), rgb(255, 216, 168), INK));
    photo(col, q, vec2(1.040, TOP + 0.080), -0.13);
    proof(col, q, vec2(1.310, TOP + 0.206), 0.05);
    flip(col, q, vec2(1.600, TOP));
    wish(col, q, vec2(1.045, 0.372), vec2(1.020, 0.620), rgb(226, 240, 255), rgb(202, 208, 224), rgb(78, 216, 176));
    return col;
}
