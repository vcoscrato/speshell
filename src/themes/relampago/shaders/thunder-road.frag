#version 440
// Thunder road: a two-lane desert highway runs straight to the horizon at dusk.
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec2 resolution;
} u;
#include "../../fx/shaders/common.glsl"
#include "../../fx/shaders/landscape.glsl"

const float HORIZON = 0.37;

vec3 sky(float t) {
    vec3 a = rgb(255, 238, 186), b = rgb(255, 214, 142), c = rgb(166, 214, 214), d = rgb(66, 164, 206), e = rgb(24, 108, 172);
    if (t < 0.18) return mix(a, b, t / 0.18);
    if (t < 0.4) return mix(b, c, (t - 0.18) / 0.22);
    if (t < 0.68) return mix(c, d, (t - 0.4) / 0.28);
    return mix(d, e, (t - 0.68) / 0.32);
}

float boltX(float y, float x0, float x1, float y0, float y1, float amp, float seed) {
    return mix(x0, x1, (y0 - y) / (y0 - y1)) + amp * (zig(y / 0.045, seed) + 0.22 * zig(y / 0.015, seed + 3.0));
}

vec2 boltDist(vec2 p, float x0, float x1, float y0, float y1, float amp, float seed) {
    float d = 1e3;
    float k0 = floor(p.y / 0.015);
    for (int j = -2; j <= 2; j++) {
        float ya = (k0 + float(j)) * 0.015, yb = ya + 0.015;
        vec2 a = vec2(boltX(ya, x0, x1, y0, y1, amp, seed), ya);
        vec2 b = vec2(boltX(yb, x0, x1, y0, y1, amp, seed), yb);
        d = min(d, sdSeg(p, a, b));
    }
    return vec2(d, (y0 - p.y) / (y0 - y1));
}

struct Mesa { float cx; float wl; float wr; float ht; float tier; float tilt; };

Mesa mesaAt(float c, float cell, float tall, float seed) {
    Mesa m;
    float h0 = hash(vec2(c, seed)), h1 = hash(vec2(c, seed + 1.0)), h2 = hash(vec2(c, seed + 2.0));
    float h3 = hash(vec2(c, seed + 3.0)), h4 = hash(vec2(c, seed + 4.0));
    float w = cell * mix(0.08, 0.46, h1 * h1);
    m.cx = (c + 0.2 + 0.6 * h0) * cell;
    m.wl = w * mix(0.7, 1.3, h3);
    m.wr = w * mix(0.7, 1.3, h4);
    m.ht = tall * mix(0.45, 1.0, h2) * mix(1.25, 0.6, smoothstep(0.1, 0.4, w / cell));
    m.tier = hash(vec2(c, seed + 5.0)) < 0.35 ? mix(0.25, 0.5, h0) : 0.0;
    m.tilt = (hash(vec2(c, seed + 6.0)) - 0.5) * 0.25;
    if (hash(vec2(c, seed + 7.0)) < 0.25)
        m.ht = -1.0;
    return m;
}

vec2 mesaTop(Mesa m, float x) {
    float d = x - m.cx;
    float w = d < 0.0 ? m.wl : m.wr;
    float r = abs(d) / w;
    if (m.ht < 0.0 || r > 1.6)
        return vec2(-1.0, 0.0);
    float wall = 1.0 - smoothstep(0.92, 1.0, r);
    float talus = 0.42 * pow(max(0.0, 1.0 - (r - 0.9) / 0.7), 1.6) * step(0.9, r);
    float h = m.ht * max(wall * (1.0 + m.tilt * d / w), talus);
    if (m.tier > 0.0)
        h += m.ht * m.tier * (1.0 - smoothstep(0.42, 0.48, abs(d + 0.2 * w * m.tilt) / w)) * wall;
    h += (vnoise(vec2(d * 90.0, m.cx * 13.0)) - 0.5) * 0.012 * step(r, 1.0)
       + (vnoise(vec2(d * 300.0, m.cx * 7.0)) - 0.5) * 0.004;
    return vec2(h, clamp(d / w, -1.0, 1.0));
}

float saguaro(vec2 q, vec2 b, float h, float seed) {
    vec2 p = q - b;
    float w = h * 0.075;
    float d = sdSeg(p, vec2(0.0, -w), vec2(0.0, h - w)) - w;
    for (int i = 0; i < 2; i++) {
        float side = i == 0 ? -1.0 : 1.0;
        if (seed > 2.5 && hash(vec2(seed, float(i))) < 0.3)
            continue;
        float ay = h * mix(0.3, 0.5, hash(vec2(seed, float(i) + 4.0)));
        float ax = side * h * mix(0.2, 0.27, hash(vec2(seed, float(i) + 6.0)));
        float top = ay + h * mix(0.2, 0.36, hash(vec2(seed, float(i) + 8.0)));
        float aw = w * 0.78;
        float elbow = abs(ax) * 0.45;
        float arm = min(sdSeg(p, vec2(0.0, ay), vec2(ax - side * elbow, ay)),
                        sdSeg(p, vec2(ax, ay + elbow), vec2(ax, top)));
        vec2 e = p - vec2(ax - side * elbow, ay + elbow);
        if (e.y < 0.0 && e.x * side > 0.0)
            arm = min(arm, abs(length(e) - elbow));
        d = min(d, arm - aw);
    }
    return d;
}

// ── The storm's tower of billows (see stormDist) ──
const int PUFFS = 34;
const int MID = 11;
const int FRONT = 22;

float stormTop(float x) { return 0.95 - 0.27 * smoothstep(0.4, 0.8, x); }

float stormBelly(float x) { return 0.6 + 0.012 * vnoise(vec2(x * 9.0, 1.0)) - 0.007 * lobes(x, 11.0, 3.0); }

vec3 stormPuff(int i) {
    float fi = float(i);
    float t = 1.0 - fi / float(PUFFS - 1);
    float x = mix(-0.08, 0.72, hash(vec2(fi, 11.0)));
    float r = mix(0.06, 0.11, hash(vec2(fi, 13.0))) * mix(1.0, 0.55, smoothstep(0.3, 0.78, x)) * mix(0.8, 1.0, t);
    float y = mix(0.6 + r * 0.35, stormTop(x) - r * 0.75, t);
    return vec3(x, y, r);
}

float stormDist(vec2 q, int from) {
    float d = 1e5;
    if (from == 0) {
        d = max(q.y - stormTop(q.x) + 0.06, q.x - 0.68);
        for (int k = 0; k < 18; k++) {
            vec2 h = hash2(vec2(float(k), 31.0));
            float x = mix(-0.06, 0.76, (float(k) + 0.2 + 0.6 * h.x) / 18.0);
            float r = mix(0.03, 0.055, h.y) * mix(1.0, 0.65, smoothstep(0.3, 0.78, x));
            d = min(d, length(q - vec2(x, stormTop(x) - r * 0.9)) - r);
        }
    }
    for (int i = from; i < PUFFS; i++) {
        vec3 o = stormPuff(i);
        d = min(d, length(q - o.xy) - o.z);
    }
    return smax(d, stormBelly(q.x) - q.y, 0.02);
}

float solid(float d) { return smoothstep(-PX, PX, d); }
float box(vec2 p, vec2 c, vec2 h, float r) { vec2 d = abs(p - c) - h + r; return length(max(d, 0.0)) + min(max(d.x, d.y), 0.0) - r; }

// An old coupe somebody painted red, with a bolt by hand and a wing from another car.
vec3 racer(vec3 col, vec2 p, float s) {
    if (abs(p.x) > 0.8 || p.y < -0.1 || p.y > 0.9)
        return col;
    vec3 red = rgb(222, 34, 36), deep = rgb(164, 20, 30), lite = rgb(248, 82, 62);
    for (int i = 0; i < 2; i++)
        col = mix(col, rgb(34, 32, 38), solid(-box(p, vec2((float(i) * 2.0 - 1.0) * 0.34, 0.09), vec2(0.075, 0.10), 0.03) * s));
    float cab = max(box(p, vec2(0.0, 0.46), vec2(0.33, 0.17), 0.07), abs(p.x) - 0.36 + (p.y - 0.36) * 0.42);
    col = mix(col, deep, solid(-cab * s));
    float glass = max(box(p, vec2(0.0, 0.46), vec2(0.26, 0.105), 0.03), abs(p.x) - 0.29 + (p.y - 0.36) * 0.42);
    col = mix(col, mix(rgb(70, 132, 164), rgb(150, 206, 220), step(0.10, p.x * 0.8 + p.y - 0.36)), solid(-glass * s));
    float tub = box(p, vec2(0.0, 0.25), vec2(0.45, 0.145), 0.07);
    col = mix(col, red, solid(-tub * s));
    col = mix(col, lite, solid(-tub * s) * solid((p.y - 0.352) * s));
    col = mix(col, deep, solid(-tub * s) * solid((0.165 - p.y) * s));
    col = mix(col, rgb(236, 232, 224), solid(-box(p, vec2(0.0, 0.135), vec2(0.43, 0.026), 0.02) * s));
    for (int i = 0; i < 2; i++) {
        float sx = float(i) * 2.0 - 1.0;
        col = mix(col, rgb(255, 196, 52), solid(-box(p, vec2(sx * 0.345, 0.262), vec2(0.07, 0.036), 0.012) * s));
        col = mix(col, rgb(255, 104, 60), solid(-box(p, vec2(sx * 0.372, 0.262), vec2(0.036, 0.036), 0.012) * s));
        col = mix(col, deep, solid(-box(p, vec2(sx * 0.27, 0.45), vec2(0.022, 0.13), 0.0) * s));
    }
    vec2 b = rot(p - vec2(0.0, 0.262), 0.10);
    float up = max(abs(b.x + 0.020 - b.y * 0.55) - 0.040 - 0.10 * (0.09 - b.y) * 0.3, abs(b.y - 0.036) - 0.050);
    float dn = max(abs(b.x - 0.026 - b.y * 0.55) - 0.030 - 0.22 * (b.y + 0.09), abs(b.y + 0.040) - 0.052);
    col = mix(col, rgb(255, 150, 40), solid(-(min(up, dn) - 0.012) * s));
    col = mix(col, rgb(255, 224, 72), solid(-min(up, dn) * s));
    for (int i = 0; i < 2; i++)
        col = mix(col, deep, solid(-box(p, vec2((float(i) * 2.0 - 1.0) * 0.25, 0.47), vec2(0.02, 0.10), 0.0) * s));
    col = mix(col, red, solid(-box(p, vec2(0.0, 0.595), vec2(0.47, 0.040), 0.018) * s));
    col = mix(col, lite, solid(-box(p, vec2(0.0, 0.620), vec2(0.47, 0.014), 0.010) * s));
    float chk = mod(floor(p.x / 0.047) + floor((p.y - 0.556) / 0.036), 2.0);
    return mix(col, mix(rgb(40, 38, 44), rgb(252, 248, 240), chk), solid(-box(p, vec2(0.0, 0.592), vec2(0.188, 0.036), 0.0) * s));
}

void main() {
    vec2 px = qt_TexCoord0 * u.resolution;
    vec2 q = vec2(px.x, u.resolution.y - px.y) / u.resolution.y;
    PX = 1.0 / u.resolution.y;
    float aspect = u.resolution.x / u.resolution.y;
    vec2 sun = vec2(aspect * 0.80, 0.80);
    float ds = length(q - sun);
    float vpx = aspect * 0.5;
    // ── Sky: flat dusk bands bowing up around the sun, stars overhead ──
    float t = clamp((q.y - HORIZON) / (1.0 - HORIZON), 0.0, 1.0);
    t = pow(t, 0.85) - 0.12 * exp(-ds * 2.6) + (fbm(vec2(q.x * 1.1, q.y * 3.0)) - 0.5) * 0.05;
    vec3 col = sky(steps(clamp(t, 0.0, 1.0), 11.0));
    for (int i = 0; i < 2; i++) {
        vec2 cell = floor(q * (90.0 + 70.0 * float(i)));
        vec2 h = hash2(cell + float(i) * 17.0);
        vec2 sp = (cell + 0.2 + 0.6 * h) / (90.0 + 70.0 * float(i));
        float tw = hash(cell + 3.1);
        float star = cover(mix(0.0006, 0.0014, tw) - length(q - sp)) * step(0.93, h.x) * smoothstep(0.78, 0.95, q.y);
        col = mix(col, rgb(255, 238, 214), star * 0.0);
    }
    col = mix(col, mix(col, rgb(255, 250, 226), 0.24), cover(0.20 - ds));
    col = mix(col, mix(col, rgb(255, 250, 226), 0.38), cover(0.13 - ds));
    col = mix(col, rgb(255, 232, 148), cover(0.078 - ds));
    float disk = cover(0.062 - ds);
    vec3 sunCol = mix(rgb(255, 252, 230), rgb(255, 252, 230), steps(clamp((sun.y + 0.06 - q.y) / 0.12, 0.0, 1.0), 3.0));
    col = mix(col, sunCol, disk);
    float slit = band(fbm(vec2(q.x * 3.0, q.y * 46.0)), 0.6) * smoothstep(HORIZON + 0.01, HORIZON + 0.03, q.y)
               * (1.0 - smoothstep(HORIZON + 0.13, HORIZON + 0.16, q.y));
    col = mix(col, rgb(255, 250, 230), slit * 0.85);
    // ── The thunderstorm: a cumulonimbus of billows heaped over the left, flat
    //    within where the bolt leaves it ──
    float bx0 = 0.5;
    float base = 0.6 + 0.012 * vnoise(vec2(q.x * 9.0, 1.0));
    float storm = 0.0;
    float aTop = 0.992 + 0.008 * vnoise5(vec2(q.x * 4.0, 7.0)) - 0.035 * smoothstep(0.7, 1.45, q.x);
    float aBot = 0.885 + 0.075 * smoothstep(0.35, 1.45, q.x) - 0.016 * billows(q.x, 9.0, 21.0);
    float anvil = cover(q.y - aBot) * cover(aTop - q.y);
    if (anvil > 0.0) {
        float v = (q.y - aBot) / max(aTop - aBot, 1e-3);
        float wisp = (vnoise5(vec2(q.x * 7.0, q.y * 40.0)) - 0.5) * 0.25;
        vec3 ac = mix(rgb(206, 222, 230), rgb(172, 196, 212), band(v + wisp, 0.35));
        ac = mix(ac, rgb(150, 178, 200), band(v + wisp, 0.75));
        ac = mix(ac, rgb(244, 246, 242), cover(0.007 - (q.y - aBot)));
        ac = mix(ac, rgb(255, 252, 238), cover(0.0025 - (q.y - aBot)) * smoothstep(0.3, 1.0, q.x));
        col = mix(col, ac, anvil);
        storm = anvil;
    }
    float dAll = stormDist(q, 0);
    if (dAll < PX * 2.0) {
        vec2 toSun = normalize(vec2(1.0, 0.45));
        float warm = 1.0 - smoothstep(0.62, 0.9, q.y);
        vec3 dark = mix(rgb(112, 134, 156), rgb(88, 106, 130), warm);
        vec3 midc = mix(rgb(170, 190, 204), rgb(134, 154, 172), warm);
        vec3 litc = mix(rgb(230, 236, 234), rgb(206, 214, 214), warm);
        vec3 rimc = rgb(255, 254, 244);
        vec2 on = vec2(-1.0);
        for (int i = 0; i < PUFFS; i++) {
            vec3 o = stormPuff(i);
            if (length(q - o.xy) < o.z)
                on = o.xy;
        }
        float glow = exp(-length((on - vec2(bx0, 0.62)) * vec2(1.0, 1.4)) * 6.0);
        float g1 = step(0.4, glow), g2 = step(0.68, glow);
        dark = mix(mix(dark, rgb(104, 118, 136), g1), rgb(160, 154, 134), g2);
        midc = mix(mix(midc, rgb(156, 168, 176), g1), rgb(222, 208, 158), g2);
        litc = mix(mix(litc, rgb(222, 224, 214), g1), rgb(255, 242, 184), g2);
        int from = stormDist(q, FRONT) < 0.0 ? FRONT : stormDist(q, MID) < 0.0 ? MID : 0;
        float lb = from == 0 ? 0.022 : 0.014;
        float dl = min(stormDist(q + toSun * lb, from), stormDist(q + toSun * lb * 0.6, from) + lb * 0.4);
        float dsh = stormDist(q - toSun * 0.04, 0);
        vec3 sc = midc;
        sc = mix(sc, dark, 1.0 - fill(dsh));
        if (from < FRONT)
            sc = mix(sc, mix(sc, dark, 0.6), fill(stormDist(q + toSun * 0.008, from == 0 ? MID : FRONT)));
        sc = mix(sc, litc, 1.0 - fill(dl));
        float sunward = 1.0 - fill(stormDist(q + toSun * 0.006, 0));
        sc = mix(sc, rimc, (1.0 - fill(dAll + 0.003)) * sunward);
        float tower = fill(dAll);
        col = mix(col, sc, tower);
        storm = max(storm, tower);
    }
    float belly = stormBelly(q.x);
    col = mix(col, rgb(66, 82, 106), fill(q.y - belly - 0.006) * fill(belly - q.y) * fill(dAll));
    // ── Mesas and buttes, far to near, losing their dusk haze as they come closer.
    //    around the sun and the road. ──
    for (int layer = 0; layer < 3; layer++) {
        float fl = float(layer);
        float cell = 0.32 + 0.24 * fl;
        float tall = 0.05 + 0.055 * fl;
        float seed = 31.0 + fl * 9.0;
        float lx = q.x + fl * 5.3;
        vec3 shade = layer == 0 ? rgb(202, 142, 126) : layer == 1 ? rgb(162, 66, 52) : rgb(138, 44, 38);
        vec3 mid = layer == 0 ? rgb(224, 164, 132) : layer == 1 ? rgb(200, 88, 58) : rgb(188, 70, 44);
        vec3 lit = layer == 0 ? rgb(244, 196, 148) : layer == 1 ? rgb(238, 140, 78) : rgb(238, 126, 60);
        vec3 rim = layer == 0 ? rgb(254, 226, 178) : rgb(255, 216, 142);
        float baseY = HORIZON - 0.004 * fl;
        float yb = q.y - baseY;
        float g = floor(lx / cell);
        for (int k = -2; k <= 2; k++) {
            float c = g + float(k);
            Mesa m = mesaAt(c, cell, tall, seed);
            float sx = m.cx - fl * 5.3;
            m.ht *= mix(0.62, 1.0, smoothstep(0.05, 0.22, abs(sx - aspect * 0.70)));
            m.ht *= mix(0.0, 1.0, smoothstep(0.06, 0.2, abs(sx - vpx)));
            vec2 mt = mesaTop(m, lx);
            float f = mt.x - yb;
            // The edge's softness, from the rock's own slope: a screen derivative breaks where a mesa ends.
            float soft = PX + min(abs(mesaTop(m, lx + PX).x - mt.x), 0.02);
            if (f < -soft)
                continue;
            float side = sign(sun.x - sx);
            float l = mt.y * side + (vnoise(vec2(lx * 120.0, q.y * 20.0)) - 0.5) * 0.35;
            vec3 tc = mix(shade, mid, band(l, -0.35));
            tc = mix(tc, lit, band(l, 0.45));
            float strata = fract(yb / (0.012 + 0.004 * fl) + 0.3 * vnoise(vec2(lx * 30.0, c)));
            tc = mix(tc, tc * 0.82, band(strata, 0.7) * step(0.0, f - 0.006) * (layer > 0 ? 0.8 : 0.4));
            tc = mix(tc, rim, cover(0.003 - f) * step(0.3, mt.y * side));
            col = mix(col, tc, smoothstep(-soft, soft, f));
        }
        col = mix(col, rgb(252, 214, 160), below(baseY + 0.01 + 0.012 * billows(q.x + fl * 2.0, 5.0, 60.0 + fl), q.y) * (0.35 - 0.1 * fl));
    }
    // ── The bolt: a fat cartoon bolt from the cloud base down to the plain in front
    //    orange edge, in two flat rings of glow ──
    float boltTop = base;
    float bx1 = aspect * 0.235;
    vec2 bolt = boltDist(q, bx0, bx1, boltTop, HORIZON - 0.012, 0.075, 1.0);
    float run = boltTop - HORIZON + 0.012;
    float bwid = mix(0.0085, 0.005, clamp(bolt.y, 0.0, 1.0));
    float bw = min(bwid - bolt.x, min(bolt.y + 0.1, 1.0 - bolt.y) * run);
    for (int i = 0; i < 3; i++) {
        float fi = float(i);
        float yb = boltTop - (0.12 + 0.26 * fi + 0.06 * hash(vec2(fi, 21.0))) * (boltTop - HORIZON);
        yb = floor(yb / 0.045 + 0.5) * 0.045;
        float len = 0.035 + 0.04 * hash(vec2(fi, 22.0));
        float x = boltX(yb, bx0, bx1, boltTop, HORIZON - 0.012, 0.075, 1.0);
        float side = x > mix(bx0, bx1, (boltTop - yb) / (boltTop - HORIZON + 0.012)) ? 1.0 : -1.0;
        float xb = x - 0.024 * (zig(yb / 0.045, 7.0 + fi) + 0.22 * zig(yb / 0.015, 10.0 + fi));
        vec2 br = boltDist(q, xb, xb + side * len * 0.9, yb, yb - len, 0.024, 7.0 + fi);
        float w = 0.004 * (1.0 - clamp(br.y, 0.0, 1.0)) + 0.0004;
        float fw = min(w - br.x, min(br.y, 1.0 - br.y) * len);
        if (fw > bw) {
            bw = fw;
            bwid = w;
        }
    }
    float bd = -bw;
    float clear = 1.0 - fill(dAll);
    col = mix(col, mix(col, rgb(255, 170, 80), 0.3), cover(bwid * 3.2 - bd) * clear);
    col = mix(col, mix(col, rgb(255, 206, 110), 0.45), cover(bwid * 1.4 - bd) * clear);
    col = mix(col, rgb(255, 128, 40), cover(-bd) * clear);
    col = mix(col, rgb(255, 214, 60), cover(-bd - bwid * 0.3) * clear);
    col = mix(col, rgb(255, 252, 232), cover(-bd - bwid * 0.62) * clear);
    float strike = exp(-length((q - vec2(bx1, HORIZON)) * vec2(1.0, 4.0)) * 18.0);
    // ── The desert plain, banded by distance, with scrub and the strike's flash ──
    if (q.y < HORIZON) {
        float z = 1.0 / max(HORIZON - q.y, 1e-4);
        float dist = clamp((HORIZON - q.y) / HORIZON, 0.0, 1.0);
        vec3 ground = mix(rgb(222, 128, 86), rgb(206, 112, 78), steps(pow(dist / 0.15, 0.6), 3.0));
        for (int k = 0; k < 3; k++) {
            float fk = float(k);
            float d0 = k == 0 ? 0.15 : k == 1 ? 0.38 : 0.68;
            float amp = mix(0.012, 0.055, fk * 0.5);
            float f = mix(5.0, 2.6, fk * 0.5);
            #define CREST(x) (HORIZON * (1.0 - d0) + amp * (0.55 * sin((x) * f + fk * 2.1) \
                + 0.45 * vnoise5(vec2((x) * f * 1.9 + fk * 7.3, fk * 3.0)) - 0.2))
            float crest = CREST(q.x);
            float inBank = fill(q.y - crest);
            if (inBank > 0.0) {
                float sunward = 1.0 - smoothstep(-0.25, 0.0, (CREST(q.x + 0.01) - crest) / 0.01 * sign(sun.x - q.x));
                float face = (crest - q.y) / (HORIZON * mix(0.1, 0.26, fk * 0.5));
                vec3 bc = k == 0 ? rgb(236, 164, 104) : k == 1 ? rgb(222, 138, 82) : rgb(204, 112, 66);
                bc = mix(bc, bc * 0.88, band(face, 0.55));
                vec3 rim = mix(rgb(250, 198, 132), rgb(255, 218, 150), exp(-abs(q.x - sun.x) * 1.4));
                float rw = mix(0.002, 0.005, fk * 0.5) * mix(0.6, 2.6, sunward);
                bc = mix(bc, rim, 1.0 - band(crest - q.y, rw));
                ground = mix(ground, bc, inBank);
            }
            #undef CREST
        }
        float dune = vnoise(vec2(q.x * z * 0.12, z * 0.25));
        ground = mix(ground, ground * 0.92, band(dune, 0.6));
        vec2 sc = vec2(q.x * z * 0.9, z * 1.2);
        vec2 cell = floor(sc);
        vec2 h = hash2(cell + 9.0);
        vec2 c = cell + 0.25 + 0.5 * h;
        float tuft = cover(0.1 - length((sc - c) * vec2(1.0, 1.4))) * step(0.6, hash(cell + 2.0));
        ground = mix(ground, rgb(132, 136, 74), tuft * 0.8);
        ground = mix(ground, rgb(255, 214, 140), strike * 0.8);
        col = mix(col, ground, cover(HORIZON - q.y));
        // ── The road: straight to the horizon, edge lines and a dashed center line ──
        float halfW = 0.52 * (HORIZON - q.y) + 0.0006;
        float rx = (q.x - vpx) / halfW;
        float road = cover((1.0 - abs(rx)) * halfW);
        vec3 asphalt = mix(rgb(104, 98, 102), rgb(66, 62, 70), steps(dist, 4.0));
        asphalt = mix(asphalt, rgb(232, 178, 136), (1.0 - smoothstep(0.0, 0.35, dist)) * 0.5);
        asphalt = mix(asphalt, asphalt * 0.82, band(vnoise(vec2(rx * 6.0, z * 0.6)), 0.66) * 0.7);
        float lineW = 0.022;
        float edge = band(abs(rx), 0.9) * (1.0 - band(abs(rx), 0.9 + lineW * 1.6));
        asphalt = mix(asphalt, rgb(255, 250, 238), edge * 0.95);
        float dash = step(0.45, fract(z * 0.55));
        float center = (1.0 - band(abs(rx), lineW)) * dash;
        asphalt = mix(asphalt, rgb(255, 200, 44), center);
        const float CAR = 0.36;
        float along = smoothstep(CAR, CAR + 0.05, dist) * (1.0 - smoothstep(0.55, 0.95, dist));
        for (int i = 0; i < 3; i++) {
            float lane = i == 0 ? 0.36 : i == 1 ? 0.64 : 0.5;
            float w = i == 2 ? 0.014 : 0.02;
            float trail = i == 2 ? 0.0 : (1.0 - band(abs(rx - lane), w * 1.5)) * along;
            asphalt = mix(asphalt, rgb(40, 36, 42), trail * 0.75);
            asphalt = mix(asphalt, mix(asphalt, rgb(255, 120, 80), 0.0), (1.0 - band(abs(rx - lane), w * 3.0)) * along * 0.35);
        }
        float shoulder = cover((1.18 - abs(rx)) * halfW) * (1.0 - road);
        col = mix(col, mix(rgb(226, 156, 106), rgb(178, 104, 72), steps(dist, 3.0)), shoulder);
        col = mix(col, asphalt, road);
        float cy = HORIZON - CAR * HORIZON;
        float cw = 0.52 * CAR * HORIZON;
        vec2 cq = vec2(q.x - (vpx + 0.5 * cw), q.y - cy);
        col = mix(col, rgb(52, 48, 54), fill(-(1.0 - length((cq - vec2(-0.05 * cw, -0.02 * cw)) / vec2(0.56 * cw, 0.07 * cw))) * 0.05 * cw) * 0.7);
        for (int i = 0; i < 7; i++) {
            float fi = float(i);
            vec2 h = hash2(vec2(fi, 61.0));
            float side = i < 4 ? -1.0 : 1.0;
            vec2 c = vec2(side * cw * (0.52 + 0.24 * h.x + 0.10 * mod(fi, 4.0)), cw * (0.02 + 0.10 * h.y));
            col = mix(col, mix(rgb(246, 206, 154), rgb(255, 234, 196), h.y), cover(cw * (0.07 + 0.08 * h.x) - length(cq - c)) * 0.9);
        }
        col = racer(col, cq / cw, cw);
    }
    // ── Telephone poles marching along the left side, two wires sagging between
    //    the ends of their crossarms ──
    for (int i = 0; i < 10; i++) {
        float zi = 1.8 + float(i) * 1.5;
        float dy = 1.0 / zi;
        float x = vpx - 0.52 * dy * 2.1;
        float h = 0.75 * dy;
        float w = max(0.0008, 0.008 * dy);
        float top = HORIZON - dy + h;
        float pole = cover(w - abs(q.x - x)) * cover(q.y - (HORIZON - dy)) * cover(top - q.y);
        float arm = cover(w * 0.7 - abs(q.y - (top - 0.06 * h))) * cover(h * 0.16 - abs(q.x - x));
        col = mix(col, rgb(104, 62, 52), max(pole, arm));
        float zn = zi + 1.5, dn = 1.0 / zn;
        float xn = vpx - 0.52 * dn * 2.1;
        float tn = HORIZON - dn + 0.75 * dn;
        for (int k = 0; k < 2; k++) {
            float e = k == 0 ? -1.0 : 1.0;
            float xa = x + e * h * 0.14, xb = xn + e * 0.75 * dn * 0.14;
            float s = (q.x - xa) / (xb - xa);
            if (s > 0.0 && s < 1.0) {
                float wy = mix(top - 0.06 * h, tn - 0.06 * 0.75 * dn, s) - 0.05 * (dy - dn) * 4.0 * s * (1.0 - s);
                col = mix(col, rgb(104, 62, 52), solid(max(0.0005, 0.0011 * dy) - abs(q.y - wy)));
            }
        }
    }
    // ── A roadside stop on the right: a low diner with a lit band of windows, and
    //    a neon arrow on a tall post pointing at it, a bolt on its board ──
    {
        float dy = 0.075;
        vec2 b = vec2(vpx + 0.52 * dy * 1.6, HORIZON - dy);
        float bw = 0.11, bh = 0.03;
        vec2 d = q - b;
        float diner = cover(d.x) * cover(bw - d.x) * cover(d.y) * cover(bh - d.y);
        float roof = cover(0.004 - abs(d.y - bh)) * cover(d.x + 0.004) * cover(bw + 0.004 - d.x);
        col = mix(col, rgb(250, 240, 220), diner);
        col = mix(col, rgb(74, 176, 186), diner * cover(0.0085 - d.y));
        float win = step(0.3, fract(d.x / 0.014)) * cover(d.y - 0.009) * cover(0.021 - d.y) * diner;
        col = mix(col, rgb(70, 116, 140), win);
        col = mix(col, rgb(214, 38, 40), roof);
        col = mix(col, rgb(140, 76, 58), cover(-d.y) * smoothstep(-0.012, 0.0, d.y) * cover(d.x) * cover(bw - d.x) * 0.35);
        vec2 sp = vec2(b.x + bw + 0.035, b.y);
        float post = cover(0.0022 - abs(q.x - sp.x)) * cover(q.y - sp.y) * cover(sp.y + 0.14 - q.y);
        col = mix(col, rgb(110, 70, 60), post);
        vec2 a = q - vec2(sp.x - 0.05, sp.y + 0.12);
        float board = max(abs(a.y) - 0.02, max(-a.x, a.x - 0.09));
        float head = max(abs(a.y) - (a.x + 0.04), a.x);
        float arrowD = min(board, head);
        col = mix(col, rgb(255, 96, 80), 0.0 * exp(-max(arrowD, 0.0) / 0.008) * cover(arrowD));
        col = mix(col, rgb(208, 32, 38), cover(-arrowD));
        col = mix(col, rgb(255, 246, 224), cover(0.0018 - abs(arrowD + 0.0035)));
        float bulbs = cover(0.0022 - length(vec2(fract(a.x / 0.011) * 0.011 - 0.0055, abs(a.y) - 0.0145))) * step(0.004, a.x) * step(a.x, 0.086);
        col = mix(col, rgb(255, 232, 150), bulbs);
        vec2 bp = a - vec2(0.046, 0.0);
        float upper = max(abs(bp.x - 0.002 - (bp.y - 0.006) * 0.6) - 0.0032, abs(bp.y - 0.005) - 0.007);
        float lower = max(abs(bp.x + 0.002 - (bp.y + 0.006) * 0.6) - 0.0032, abs(bp.y + 0.005) - 0.007);
        float boltSign = cover(-min(upper, lower));
        col = mix(col, rgb(255, 222, 80), boltSign);
    }
    // ── Saguaros: a few out in the scrub, two big ones near ──
    for (int i = 0; i < 7; i++) {
        float fi = float(i);
        float dy = i == 0 ? 0.3 : i == 1 ? 0.28 : 0.02 + 0.05 * hash(vec2(fi, 3.0));
        float side = i == 1 ? 1.0 : -1.0;
        float off = i == 0 ? 5.0 : i == 1 ? 3.2 : 4.5 + 6.0 * hash(vec2(fi, 5.0));
        vec2 b = vec2(vpx + side * 0.52 * dy * off, HORIZON - dy);
        float h = 1.0 * dy * (i < 2 ? 1.1 : 0.9);
        float d = saguaro(q, b, h, fi + 1.0);
        float rib = i < 2 ? step(0.70, fract((q.x - b.x) / (h * 0.036) + 0.5)) : 0.0;
        vec3 cc = i < 2 ? mix(rgb(44, 96, 62), rgb(34, 78, 54), rib) : rgb(92, 128, 78);
        col = mix(col, cc, cover(-d));
        float lit = saguaro(q + vec2(-0.012 * h, 0.0), b, h, fi + 1.0);
        col = mix(col, i < 2 ? rgb(104, 158, 82) : rgb(150, 176, 98), cover(-d) * cover(lit) * 0.9);
    }
    // ── Dust in the warm air, lit by the sun low over the plain ──
    for (int i = 0; i < 46; i++) {
        vec2 h = hash2(vec2(float(i), 4.7));
        vec2 f = vec2(h.x * aspect, HORIZON - 0.1 + 0.32 * h.y);
        float near = hash(vec2(float(i), 2.0));
        col = mix(col, rgb(255, 244, 214), cover(mix(0.0012, 0.0032, near) - length(q - f)) * 0.75);
    }
    fragColor = vec4(col, 1.0);
}
