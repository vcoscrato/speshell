#version 440
// Her thirteenth birthday, in 1987: a dollhouse made by hand, and the wish coming off its roof.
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
    bar = min(max(bar, -(length((p - vec2(0.0, 0.024)) / vec2(1.0, 0.62)) - 0.074)), sdRoundRect(vec2(abs(p.x) - 0.066, p.y - 0.070), vec2(0.019, 0.013), 0.007));
    put(col, mix(body, vec3(1.0), 0.18), bar);
}

void main() {
    PX = 0.75 / u.resolution.y;
    vec2 px = qt_TexCoord0 * u.resolution;
    vec2 q = vec2(px.x, u.resolution.y - px.y) / u.resolution.y;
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
    dollhouse(col, q, vec2(0.800, TOP), 0.360, House(rgb(236, 234, 245), rgb(240, 84, 142), vec3(1.0, 1.0, 1.0), rgb(188, 214, 240), rgb(220, 206, 244), rgb(250, 228, 176), rgb(166, 220, 204), INK));
    cake(col, q, vec2(1.300, TOP), rgb(255, 250, 242), ROSE, rgb(255, 219, 107), rgb(206, 232, 240));
    candles(col, q, vec2(1.300, TOP), 13, ROSE, rgb(133, 199, 245));
    phone(col, q, vec2(1.640, TOP));
    wish(col, q, vec2(0.560, 0.368), vec2(0.640, 0.560), rgb(236, 246, 255), rgb(38, 168, 144), rgb(168, 130, 230));
    fragColor = vec4(col, 1.0);
}
