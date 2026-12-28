#version 440
// The same wish, come true: thirty, in New York, with the dollhouse still on the table.
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec2 resolution;
} u;
#include "../../fx/shaders/common.glsl"
#include "../../fx/shaders/landscape.glsl"

void put(inout vec3 col, vec3 c, float d) { col = mix(col, c, fill(d)); }

float box(vec2 p, vec2 lo, vec2 hi) {
    vec2 h = (hi - lo) * 0.5;
    return sdRoundRect(p - lo - h, h, 0.0);
}

float ellipse(vec2 p, vec2 r) { return (length(p / r) - 1.0) * min(r.x, r.y); }

float sq(float x) { return x * x; }

/// In n flat bands, without the screen derivatives that `steps` takes.
float tiers(float x, float n) {
    float v = clamp(x, 0.0, 1.0) * n;
    return (floor(v) + clamp((fract(v) - 1.0) / (PX * 3.0 * n) + 1.0, 0.0, 1.0)) / n;
}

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
    put(in_, vec3(1.0, 0.98, 0.94), min(max((f - 0.33) * 0.0145, max(p.y - 0.012 + 0.012 * f, -0.045 - p.y)), min(abs(p.y + 0.004), abs(p.y + 0.030)) - 0.0028));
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
    return vec2(0.800 - 0.60 * sin(t * 4.3) * smoothstep(0.0, 0.30, t) * (1.0 - 0.35 * t) + 0.72 * smoothstep(0.55, 1.0, t), 0.600 + 0.39 * t + 0.045 * sin(t * 7.0));
}

float heart(vec2 p) {
    // A unit tall, its point at the origin.
    p.x = abs(p.x);
    if (p.x + p.y > 1.0)
        return length(p - vec2(0.25, 0.75)) - 0.35355;
    vec2 e = p - vec2(0.0, 1.0), f = p - 0.5 * max(p.x + p.y, 0.0);
    return sqrt(min(dot(e, e), dot(f, f))) * sign(p.x - p.y);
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
        float t = pow(h.x, 1.45) * 0.94, side = (g.x + g.y - 1.0) * mix(0.022, 0.070, smoothstep(0.0, 0.45, t)) * (1.0 - 0.5 * smoothstep(0.6, 0.94, t));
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
    put(col, h.roof, heart((p - vec2(0.0, 0.752)) / 0.110) * 0.110);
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
        put(col, h.roof, heart((b - vec2(0.320, 0.140)) / 0.052) * 0.052);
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
            put(col, RED, box(p, vec2(k < 2 ? -0.056 : 0.018, -0.080 + 0.011 * float(k % 2)), vec2(k < 2 ? -0.022 - 0.010 * float(k) : 0.056 - 0.008 * float(k % 2), -0.076 + 0.011 * float(k % 2))));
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
    put(col, k == 0 ? rgb(51, 173, 150) : k == 1 ? rgb(189, 163, 235) : rgb(237, 120, 163), max(max(in_, f * 0.0152 - 0.0058 * (1.0 - (sag - p.y) / 0.013)), max(p.y - sag, sag - 0.013 - p.y)));
    foil(col, p, vec2(-0.023, 0.002), 0.088, 0.07, 1, rgb(4, 84, 78), rgb(34, 164, 142), rgb(218, 255, 243));
    foil(col, p, vec2(0.021, 0.003), 0.088, -0.05, 3, rgb(4, 84, 78), rgb(34, 164, 142), rgb(218, 255, 243));
    // '87, in pen.
    vec2 t = p - vec2(0.018, -0.068);
    t.x -= t.y * 0.2;
    float s = 0.0150;
    float pen = min(digit((t - vec2(0.004, 0.0)) / s, 8), min(digit((t - vec2(0.017, 0.0)) / s, 7), sdSeg(t / s, vec2(-0.10, 1.05), vec2(-0.16, 0.75)) - 0.10)) * s;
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
        put(col, rgb(96, 92, 122), box(p, vec2(-0.128, 0.132 - 0.011 * float(i)), vec2(-0.074 - 0.009 * float(i % 2) - 0.006 * float(i / 3), 0.1355 - 0.011 * float(i))));
    // ── The hanger ──
    vec2 g = p - vec2(-0.008, 0.0);
    put(col, rgb(140, 142, 162), min(sdSeg(vec2(abs(g.x), g.y), vec2(0.0, 0.158), vec2(0.050, 0.132)), sdSeg(g, vec2(0.0, 0.158), vec2(0.0, 0.168))) - 0.0020);
    put(col, rgb(140, 142, 162), max(abs(length(g - vec2(0.004, 0.176)) - 0.0085) - 0.0018, min(-g.x, g.y - 0.176) * 1.0));
    // ── The dress ──
    float down = clamp((0.040 - g.y) / 0.185, 0.0, 1.0), wide = g.y > 0.040 ? mix(0.031, 0.043, (g.y - 0.040) / 0.075) : 0.031 + 0.086 * pow(down, 0.80);
    float hem = -0.128 + 0.16 * g.x + 0.0045 * sin(g.x * 105.0), neck = 0.098 + 0.017 * sin(min(abs(g.x) / 0.043, 1.0) * PI);
    float dress = max(abs(g.x) - wide, max(hem - g.y, g.y - neck)) * 0.85;
    dress = min(dress, sdSeg(vec2(abs(g.x), g.y), vec2(0.030, 0.105), vec2(0.036, 0.140)) - 0.0034);
    float ring = length(g - vec2(-0.150, 0.190)) / 0.0290 + 0.30 * sin(g.x * 22.0), id = mod(floor(ring), 5.0), f = fract(ring);
    vec3 cloth = id < 1.0 ? rgb(104, 212, 168) : id < 2.0 ? rgb(164, 198, 236) : id < 3.0 ? rgb(122, 26, 50) : id < 4.0 ? rgb(162, 112, 214) : rgb(40, 172, 160);
    vec3 next = id < 1.0 ? rgb(164, 198, 236) : id < 2.0 ? rgb(122, 26, 50) : id < 3.0 ? rgb(162, 112, 214) : id < 4.0 ? rgb(40, 172, 160) : rgb(104, 212, 168);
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

void main() {
    PX = 0.75 / u.resolution.y;
    vec2 px = qt_TexCoord0 * u.resolution;
    vec2 q = vec2(px.x, u.resolution.y - px.y) / u.resolution.y;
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
    dollhouse(col, q, vec2(0.800, TOP), 0.360, House(rgb(126, 88, 138), rgb(226, 48, 118), rgb(222, 222, 236), rgb(255, 206, 150), rgb(236, 196, 206), rgb(255, 190, 120), rgb(255, 216, 168), INK));
    photo(col, q, vec2(1.040, TOP + 0.080), -0.13);
    proof(col, q, vec2(1.310, TOP + 0.206), 0.05);
    flip(col, q, vec2(1.600, TOP));
    wish(col, q, vec2(1.045, 0.372), vec2(1.020, 0.620), rgb(226, 240, 255), rgb(202, 208, 224), rgb(78, 216, 176));
    fragColor = vec4(col, 1.0);
}
