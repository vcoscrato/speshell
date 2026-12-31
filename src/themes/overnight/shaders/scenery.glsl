// The dollhouse and what stands about it, in both paintings.

void put(inout vec3 col, vec3 c, float d) { col = mix(col, c, fill(d)); }

float box(vec2 p, vec2 lo, vec2 hi) {
    vec2 h = (hi - lo) * 0.5;
    return sdRoundRect(p - lo - h, h, 0.0);
}

float ellipse(vec2 p, vec2 r) { return (length(p / r) - 1.0) * min(r.x, r.y); }

/// In n flat bands, without the screen derivatives that `steps` takes.
float tiers(float x, float n) {
    float v = clamp(x, 0.0, 1.0) * n;
    return (floor(v) + clamp((fract(v) - 1.0) / (PX * 3.0 * n) + 1.0, 0.0, 1.0)) / n;
}

void butterfly(inout vec3 col, vec2 p, float s, vec3 wing, vec3 spot, vec3 body) {
    vec2 b = vec2(abs(p.x), p.y) / s;
    float d = min(ellipse(rot(b - vec2(0.49, 0.32), 0.65), vec2(0.60, 0.37)), ellipse(rot(b - vec2(0.33, -0.34), -0.75), vec2(0.42, 0.28)));
    put(col, wing, d * s);
    put(col, spot, ellipse(rot(b - vec2(0.62, 0.42), 0.65), vec2(0.27, 0.15)) * s);
    put(col, spot, ellipse(rot(b - vec2(0.44, -0.40), -0.75), vec2(0.16, 0.10)) * s);
    put(col, body, (sdSeg(b, vec2(0.0, -0.45), vec2(0.0, 0.40)) - 0.075) * s);
    put(col, body, (sdSeg(b, vec2(0.0, 0.40), vec2(0.20, 0.78)) - 0.035) * s);
}

void bike(inout vec3 col, vec2 p, float s, vec3 paint, vec3 ink) {
    vec2 b = p / s;
    vec2 w = vec2(abs(b.x) - 1.15, b.y);
    put(col, ink, (abs(length(w) - 0.80) - 0.09) * s);
    float f = min(sdSeg(b, vec2(-1.15, 0.0), vec2(-0.35, 1.05)), sdSeg(b, vec2(-0.35, 1.05), vec2(0.75, 1.0)));
    f = min(f, min(sdSeg(b, vec2(0.70, 1.45), vec2(1.15, 0.0)), sdSeg(b, vec2(-0.45, 1.30), vec2(0.0, 0.0))));
    f = min(f, min(sdSeg(b, vec2(0.0), vec2(0.75, 1.0)), sdSeg(b, vec2(-1.15, 0.0), vec2(0.0))));
    put(col, paint, (f - 0.11) * s);
    put(col, ink, (min(sdSeg(b, vec2(-0.72, 1.36), vec2(-0.20, 1.36)), sdSeg(b, vec2(0.68, 1.48), vec2(1.12, 1.56))) - 0.10) * s);
}

/// Two bikes left at a garden fence.
void snapshot(inout vec3 col, vec2 p, vec2 h) {
    float d = box(p, -h, h);
    put(col, mix(rgb(255, 226, 206), rgb(134, 200, 240), tiers(p.y / h.y * 0.5 + 0.5, 6.0)), d);
    put(col, rgb(255, 240, 170), max(length(p - vec2(-0.030, 0.045)) - 0.013, d));
    put(col, rgb(120, 190, 130), max(d, p.y - 0.006 - 0.012 * abs(sin(p.x * 70.0))));
    vec3 in_ = col;
    float post = p.x / 0.0145, f = abs(fract(post) - 0.5);
    put(in_, vec3(1.0, 0.98, 0.94), min(max((f - 0.33) * 0.0145, max(p.y - 0.012 + 0.012 * f, -0.045 - p.y)),
                                        min(abs(p.y + 0.004), abs(p.y + 0.030)) - 0.0028));
    put(in_, rgb(150, 206, 112), p.y + 0.040);
    bike(in_, p - vec2(-0.027, -0.040), 0.0150, rgb(240, 70, 136), rgb(70, 24, 60));
    bike(in_, p - vec2(0.026, -0.050), 0.0150, rgb(38, 160, 168), rgb(70, 24, 60));
    col = mix(col, in_, fill(d));
}

// ── Foil balloons in the shape of digits, a unit tall ──

float bowl(vec2 p, float r) {
    // The upper half of a 3, open to the left.
    if (p.x < 0.0 && p.y < -0.3735 * p.x)
        return min(length(p - vec2(-0.937, 0.35) * r), length(p - vec2(0.0, -r)));
    return abs(length(p) - r);
}

float bone(vec2 p, int n) {
    if (n == 1)
        return min(sdSeg(p, vec2(0.05, -0.36), vec2(0.05, 0.36)), sdSeg(p, vec2(0.05, 0.36), vec2(-0.13, 0.22)));
    if (n == 3) {
        float a = bowl(p - vec2(0.0, 0.18), 0.18), b = bowl(vec2(p.x, -p.y) - vec2(0.0, 0.18), 0.18);
        float k = max(0.07 - abs(a - b), 0.0) / 0.07;
        return max(min(a, b) - k * k * 0.0175, 0.0);
    }
    return abs(sdRoundRect(p, vec2(0.20, 0.36), 0.20));
}

void foil(inout vec3 col, vec2 q, vec2 at, float s, float turn, int which, vec3 deep, vec3 mid, vec3 lit) {
    vec2 p = rot(q - at, -turn) / s;
    if (abs(p.x) > 0.6 || abs(p.y) > 0.75)
        return;
    const float R = 0.135, E = 0.004;
    float d = bone(p, which), k = clamp(d / R, 0.0, 1.0);
    vec2 g = vec2(bone(p + vec2(E, 0.0), which) - d, bone(p + vec2(0.0, E), which) - d);
    g /= max(length(g), 1e-5);
    // Puckered along the seam, as foil is.
    float along = atan(p.y, p.x) * 17.0 + p.y * 34.0;
    float edge = d - R - 0.0035 * sin(along);
    vec3 n = vec3(g * k, sqrt(max(0.0, 1.0 - k * k)));
    float l = dot(n, normalize(vec3(-0.55, 0.65, 0.52)));
    vec3 c = mix(deep, mid, smoothstep(-0.08, 0.02, l + 0.03 * sin(along)));
    // What it mirrors: the dark of the room under the bright of the window.
    c = mix(c, mix(deep, mid, 0.45), smoothstep(0.26, 0.31, l + 0.02 * sin(along)) * (1.0 - smoothstep(0.42, 0.47, l)));
    c = mix(c, mix(mid, lit, 0.45), smoothstep(0.52, 0.58, l));
    c = mix(c, lit, smoothstep(0.86, 0.89, l));
    c = mix(c, mix(mid, lit, 0.5), (1.0 - smoothstep(-0.56, -0.50, l)) * 0.8);
    c = mix(c, deep, smoothstep(0.86, 0.95, k) * 0.5);
    col = mix(col, c, 1.0 - smoothstep(-PX / s, PX / s, edge));
}

void ribbonTo(inout vec3 col, vec2 q, vec2 a, vec2 b, vec3 c) {
    float t = clamp((q.y - b.y) / (a.y - b.y), 0.0, 1.0);
    float x = mix(b.x, a.x, t) + 0.010 * sin(t * 13.0) * t * (1.0 - t) * 4.0;
    put(col, c, max(abs(q.x - x) - 0.0013, max(q.y - a.y, b.y - q.y)));
}

// ── The wish: dust off the dollhouse's roof, up round the balloons and out over the window ──

vec2 wishAt(float t) {
    return vec2(0.800 - 0.60 * sin(t * 4.3) * smoothstep(0.0, 0.30, t) * (1.0 - 0.35 * t) + 0.72 * smoothstep(0.55, 1.0, t),
                0.600 + 0.39 * t + 0.045 * sin(t * 7.0));
}

float glint(vec2 p, float r) {
    p = abs(p) / r;
    return (sqrt(p.x) + sqrt(p.y) - 1.0) * r * 0.4;
}

void fleck(inout vec3 col, vec2 q, vec2 at, float r, vec2 g, int i, vec3 a, vec3 b) {
    vec2 p = q - at;
    if (dot(p, p) > r * r * 4.0)
        return;
    vec3 tone = i % 5 < 3 ? a : i % 5 == 3 ? vec3(0.94, 0.98, 1.0) : b;
    vec2 t = rot(p, g.x * TAU), e = abs(vec2(t.x, t.y / mix(0.4, 1.0, g.y)));
    put(col, mix(tone, tone * 0.74, step(0.0, t.x)), max(e.x * 0.866 + e.y * 0.5, e.y) - r);
}

void wish(inout vec3 col, vec2 q, vec2 to, vec2 by, vec3 glow, vec3 a, vec3 b) {
    // Thick at the roof, thinner and finer as it goes.
    for (int i = 0; i < 330; i++) {
        float f = float(i);
        vec2 h = hash2(vec2(f, 3.1)), g = hash2(vec2(f, 8.7));
        float t = pow(h.x, 1.45) * 0.94;
        float side = (g.x + g.y - 1.0) * mix(0.022, 0.070, smoothstep(0.0, 0.45, t)) * (1.0 - 0.5 * smoothstep(0.6, 0.94, t));
        vec2 way = wishAt(t + 0.01) - wishAt(t);
        fleck(col, q, wishAt(t) + normalize(vec2(-way.y, way.x)) * side, mix(0.0018, 0.0074, h.y * h.y) * (1.0 - 0.55 * t), g, i, a, b);
    }
    // A thread of it goes to what she wished for.
    for (int i = 0; i < 74; i++) {
        float f = float(i);
        vec2 h = hash2(vec2(f, 51.0)), g = hash2(vec2(f, 57.0));
        float t = (f + h.x) / 74.0;
        vec2 o = mix(mix(vec2(0.800, 0.612), by, t), mix(by, to, t), t);
        fleck(col, q, o + (g - 0.5) * 0.014, mix(0.0014, 0.0040, h.y * h.y), g, i % 5 == 4 ? 0 : i, a, b);
    }
    // What has settled on the roof, and what is still falling round the house.
    for (int i = 0; i < 120; i++) {
        float f = float(i);
        vec2 h = hash2(vec2(f, 21.3)), g = hash2(vec2(f, 33.9));
        float x = (h.x - 0.5) * 0.44, roof = 0.612 - abs(x) * 0.90;
        float y = i < 86 ? roof - 0.055 * g.y * g.y : mix(0.215, roof + 0.04, g.x);
        if (i >= 86)
            x = (h.x < 0.5 ? -1.0 : 1.0) * mix(0.10, 0.225, g.y);
        fleck(col, q, vec2(0.800 + x, y), mix(0.0016, 0.0050, h.y * h.y), g, i, a, b);
    }
    for (int i = 0; i < 9; i++) {
        float t = (float(i) + 0.8) / 10.5;
        vec2 way = normalize(wishAt(t + 0.01) - wishAt(t));
        put(col, vec3(1.0, 0.99, 0.95), glint(q - wishAt(t) - vec2(-way.y, way.x) * (i % 2 == 0 ? 0.030 : -0.026), i % 3 == 0 ? 0.021 : 0.014));
    }
    // The brightest of it, where it starts.
    vec2 p = q - vec2(0.800, 0.622);
    col = mix(col, glow, 0.30 * fill(length(p) - 0.062) + 0.30 * fill(length(p) - 0.036));
    put(col, vec3(1.0, 0.99, 0.94), glint(p, 0.060));
    put(col, vec3(1.0, 0.99, 0.94), glint(rot(p, 0.785), 0.034));
}

// ── The dollhouse: open at the front, made by hand, four rooms and an attic ──

struct House { vec3 wall, roof, trim, bed, vanity, parlor, hall, ink; };

void dollhouse(inout vec3 col, vec2 q, vec2 at, float s, House h) {
    vec2 p = (q - at) / s;
    if (abs(p.x) > 0.70 || p.y < -0.02 || p.y > 1.25)
        return;
    float px = PX;
    PX = px / s;
    put(col, h.wall * 0.80, box(p, vec2(0.235, 0.80), vec2(0.335, 1.11)));
    put(col, h.trim, box(p, vec2(0.220, 1.085), vec2(0.350, 1.125)));
    // The roof, in rows of scallops.
    float slope = (abs(p.x) * 0.90 + p.y - 1.14) * 0.743, roof = max(slope, 0.61 - p.y);
    put(col, h.roof, roof);
    float v = (p.y - 0.60) / 0.072, line = floor(v);
    vec2 c = vec2((fract(p.x / 0.092 + 0.5 * mod(line, 2.0)) - 0.5) * 0.092, fract(v) * 0.072 - 0.050);
    put(col, h.roof * 0.80, max(max(abs(length(c) - 0.046) - 0.0045, c.y), roof));
    put(col, h.trim, length(p - vec2(0.0, 0.805)) - 0.112);
    put(col, h.vanity, length(p - vec2(0.0, 0.805)) - 0.092);
    put(col, h.roof, sdHeart((p - vec2(0.0, 0.752)) / 0.110) * 0.110);
    // The gable's boards, with a scalloped edge.
    float board = max(abs(slope) - 0.020, 0.585 - p.y);
    put(col, h.trim, min(board, max(length(vec2((fract(abs(p.x) / 0.058) - 0.5) * 0.058, slope + 0.026)) - 0.022, 0.61 - p.y)));
    put(col, h.wall, box(p, vec2(-0.500, 0.0), vec2(0.500, 0.625)));
    put(col, h.trim, box(p, vec2(-0.525, 0.605), vec2(0.525, 0.640)));
    put(col, h.trim, box(p, vec2(-0.545, -0.005), vec2(0.545, 0.030)));
    // ── The rooms ──
    vec2 lo = vec2(p.x < 0.0 ? -0.462 : 0.018, p.y < 0.318 ? 0.045 : 0.338), hi = lo + vec2(0.444, 0.250);
    float room = box(p, lo, hi);
    bool left = p.x < 0.0, up = p.y > 0.318;
    vec3 paper = up ? (left ? h.bed : h.vanity) : (left ? h.parlor : h.hall);
    put(col, paper, room);
    put(col, mix(paper, vec3(1.0), 0.28), max(room, (abs(fract(p.x / 0.055) - 0.5) - 0.22) * 0.055));
    put(col, paper * 0.80, max(room, p.y - lo.y - 0.022));
    put(col, paper * 0.72, max(room, hi.y - 0.012 - p.y));
    vec2 b = p - vec2(lo.x, lo.y + 0.012);
    if (up && left) {
        put(col, h.trim, sdRoundRect(b - vec2(0.062, 0.070), vec2(0.014, 0.070), 0.010));
        put(col, h.trim, sdRoundRect(b - vec2(0.205, 0.046), vec2(0.150, 0.020), 0.010));
        put(col, h.roof, sdRoundRect(b - vec2(0.245, 0.050), vec2(0.116, 0.032), 0.014));
        put(col, vec3(1.0), sdRoundRect(b - vec2(0.106, 0.076), vec2(0.032, 0.016), 0.012));
        put(col, h.trim, box(b, vec2(0.270, 0.125), vec2(0.370, 0.205)));
        put(col, h.roof, sdHeart((b - vec2(0.320, 0.140)) / 0.052) * 0.052);
    } else if (up) {
        put(col, h.trim, box(b, vec2(0.110, 0.0), vec2(0.128, 0.075)));
        put(col, h.trim, box(b, vec2(0.300, 0.0), vec2(0.318, 0.075)));
        put(col, h.trim, box(b, vec2(0.095, 0.058), vec2(0.333, 0.084)));
        put(col, h.roof, length(b - vec2(0.214, 0.148)) - 0.060);
        put(col, mix(h.vanity, vec3(1.0), 0.75), length(b - vec2(0.214, 0.148)) - 0.046);
        put(col, h.parlor, box(b, vec2(0.128, 0.084), vec2(0.144, 0.112)));
        put(col, h.bed * 0.8, box(b, vec2(0.292, 0.084), vec2(0.306, 0.122)));
    } else if (left) {
        put(col, h.roof, sdRoundRect(b - vec2(0.190, 0.066), vec2(0.120, 0.050), 0.026));
        put(col, h.roof * 0.86, sdRoundRect(b - vec2(0.190, 0.040), vec2(0.150, 0.026), 0.016));
        put(col, h.ink, box(b, vec2(0.376, 0.0), vec2(0.382, 0.120)));
        put(col, h.trim, max(abs(b.x - 0.379) - 0.036 + (b.y - 0.110) * 0.32, abs(b.y - 0.140) - 0.030));
    } else {
        // Stairs up to the bedrooms.
        float step_ = clamp(floor((b.x - 0.020) / 0.034), 0.0, 7.0);
        put(col, h.trim, max(max(b.y - (step_ + 1.0) * 0.0255, -b.y), max(0.020 - b.x, b.x - 0.292)));
        put(col, h.trim * 0.82, max(max(abs(b.y - (step_ + 1.0) * 0.0255 + 0.004) - 0.004, -b.y), max(0.020 - b.x, b.x - 0.292)));
        put(col, h.ink, max(abs(b.y - 0.066 - b.x * 0.75) - 0.005, max(0.020 - b.x, b.x - 0.200)));
        put(col, h.parlor, box(b, vec2(0.325, 0.0), vec2(0.410, 0.160)));
        put(col, h.trim, length(b - vec2(0.342, 0.078)) - 0.008);
    }
    PX = px;
}

// The window's opening, and where its curtains hang.
const vec2 PANE0 = vec2(1.075, 0.375), PANE1 = vec2(1.640, 0.925);

void frame(inout vec3 col, vec2 q, vec3 wood, vec3 dark, float bars) {
    float hole = box(q, PANE0, PANE1), rim = box(q, PANE0 - 0.022, PANE1 + 0.022);
    put(col, wood, max(rim, -hole));
    put(col, dark, max(abs(hole - 0.0015) - 0.0015, rim));
    if (bars > 0.5) {
        float m = min(abs(q.x - (PANE0.x + PANE1.x) * 0.5) - 0.0065, abs(q.y - 0.655) - 0.0085);
        put(col, wood, max(m, hole));
        put(col, dark, max(abs(q.y - 0.6455) - 0.0014, hole));
    }
    put(col, wood, box(q, vec2(PANE0.x - 0.045, PANE0.y - 0.040), vec2(PANE1.x + 0.045, PANE0.y - 0.016)));
    put(col, dark, box(q, vec2(PANE0.x - 0.045, PANE0.y - 0.045), vec2(PANE1.x + 0.045, PANE0.y - 0.040)));
}

void curtain(inout vec3 col, vec2 q, float side, vec3 cloth, vec3 fold, vec3 lit, float sheer) {
    float hem = side < 0.0 ? PANE0.x : PANE1.x, y = clamp((q.y - 0.28) / 0.69, 0.0, 1.0);
    // Gathered at a tie two fifths of the way up.
    float tie = 0.40, wide = 0.145 * (0.42 + 0.58 * pow(abs(y - tie) / (y > tie ? 1.0 - tie : tie), 0.75));
    float x = (q.x - hem) * -side + 0.075;
    float d = max(max(-x, x - wide), max(0.28 + 0.006 * sin(q.x * 90.0) - q.y, q.y - 0.968));
    float u_ = x / wide, pleat = fract(u_ * 5.0 + 0.15 * sin(y * 7.0));
    vec3 c = mix(cloth, fold, smoothstep(0.55, 0.62, pleat));
    c = mix(c, lit, 1.0 - smoothstep(0.05, 0.10, abs(pleat - 0.22)));
    col = mix(col, c, fill(d) * sheer);
    put(col, lit, max(d, abs(q.y - 0.28 - 0.69 * tie) - 0.010));
}
