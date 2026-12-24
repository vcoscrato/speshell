#version 440
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec2 resolution;
} u;
#include "../../fx/shaders/common.glsl"
#include "../../fx/shaders/landscape.glsl"

vec3 sky(float t) {
    vec3 a = rgb(150, 164, 178), b = rgb(104, 120, 142), c = rgb(66, 80, 106);
    vec3 d = rgb(38, 48, 74), e = rgb(20, 25, 44);
    if (t < 0.25) return mix(a, b, t / 0.25);
    if (t < 0.5) return mix(b, c, (t - 0.25) / 0.25);
    if (t < 0.75) return mix(c, d, (t - 0.5) / 0.25);
    return mix(d, e, (t - 0.75) / 0.25);
}

vec3 spire(vec3 col, vec2 q, float c, float top, float w, float plateau, float seed,
           vec3 lit, vec3 shade, vec3 rim) {
    float dx = q.x - c + (vnoise(vec2(q.y * 9.0, seed)) - 0.5) * w * 0.35;
    float side = max(abs(dx) - plateau, 0.0) / w;
    float h = top - pow(side, 1.5) * 0.9 * top + (vnoise(vec2(q.x * 80.0, seed)) - 0.5) * 0.006;
    float inside = below(h, q.y) * cover(1.0 - side);
    if (inside <= 0.0)
        return col;
    float ridgeLine = (vnoise(vec2(q.y * 14.0, seed + 1.0)) - 0.5) * w * 0.5;
    vec3 rock = mix(lit, shade, fill(ridgeLine - dx));
    float strata = vnoise(vec2(q.x * 8.0, q.y * 70.0 + seed));
    rock = mix(rock, shade * 0.8, band(strata, 0.78) * 0.7);
    float sideEdge = min(pow(max(top - q.y, 0.0) / (0.9 * top), 1.0 / 1.5), 1.0);
    rock = mix(rock, rim, cover(0.0035 - (sideEdge - side) * w) * step(dx, 0.0));
    return mix(col, rock, inside);
}

vec3 temple(vec3 col, vec2 q, vec2 base, float s, vec3 wall, vec3 wallShade, vec3 roof,
            vec3 roofLit, vec3 glow) {
    vec2 p = (q - base) / s;
    float ax = abs(p.x);
    for (int i = 0; i < 2; i++) {
        float fi = float(i);
        float y0 = fi * 0.9;
        float ww = 0.9 - 0.42 * fi;
        float wallIn = cover(ww - ax) * cover(p.y - y0) * cover(y0 + 0.45 - p.y);
        col = mix(col, p.x < -ww * 0.15 ? wall : wallShade, wallIn);
        float wx = fract(p.x / 0.3 + 0.5) - 0.5;
        float win = cover(0.11 - abs(wx)) * cover(0.12 - abs(p.y - y0 - 0.22)) * cover(ww - 0.12 - ax);
        col = mix(col, glow, wallIn * win);
        float ry = p.y - (y0 + 0.4);
        float rw = (ww + 0.38) - ry * 1.15;
        float eave = 0.16 * pow(clamp(ax / (ww + 0.38), 0.0, 1.0), 6.0);
        float roofIn = cover(rw - ax) * cover(ry - eave) * cover(0.36 - ry);
        col = mix(col, p.x < 0.0 ? roofLit : roof, roofIn);
    }
    float ty = p.y - 1.66;
    float tw = 0.2 * pow(clamp(1.0 - ty / 1.5, 0.0, 1.0), 1.3);
    col = mix(col, p.x < 0.0 ? roofLit : roof, cover(tw - ax) * cover(ty) * cover(1.5 - ty));
    col = mix(col, glow, cover(0.07 - length(p - vec2(0.0, 3.2))));
    for (int k = 0; k < 2; k++) {
        float sx = k == 0 ? -1.0 : 1.0;
        vec2 o = p - vec2(sx * 0.95, 0.8);
        float cw = 0.12 * clamp(1.0 - o.y / 0.8, 0.0, 1.0);
        col = mix(col, sx < 0.0 ? roofLit : roof, cover(cw - abs(o.x)) * cover(o.y) * cover(0.8 - o.y));
    }
    return col;
}

float bird(vec2 q, vec2 c, float s, float ph) {
    vec2 p = (q - c) / s;
    float ax = abs(p.x);
    if (ax > 1.0)
        return 0.0;
    float y = (0.5 * sin(ph) + 0.2) * ax - 0.35 * ax * ax;
    return cover((0.14 * (1.0 - ax) + 0.04) - abs(p.y - y)) ;
}

vec3 leaf(vec3 col, vec2 q, vec2 c, float s, float a, vec3 lit, vec3 shade) {
    vec2 p = rot(q - c, a) / s;
    float d = length(p * vec2(1.0, 2.6)) - 1.0;
    if (d > 0.3)
        return col;
    return mix(col, p.y > 0.0 ? lit : shade, cover(-d * s));
}


float solid(float d) { return smoothstep(-PX, PX, d); }

// A flying bison: broad body, paddle tail and three of its six legs.
float bison(vec2 q, vec2 c, float s) {
    vec2 p = rot(q - c, 0.10) / s;
    if (abs(p.x) > 2.4 || abs(p.y) > 1.2)
        return 0.0;
    float d = length((p - vec2(0.0, 0.04)) / vec2(1.10, 0.52)) - 1.0;
    d = min(d * 0.50, length((p - vec2(1.06, -0.04)) / vec2(0.40, 0.40)) * 0.40 - 0.40);
    d = min(d, sdSeg(p, vec2(1.16, 0.28), vec2(1.36, 0.52)) - 0.055);
    d = min(d, sdSeg(p, vec2(0.92, 0.32), vec2(0.86, 0.56)) - 0.055);
    d = min(d, max(sdSeg(p, vec2(-0.9, 0.04), vec2(-1.45, 0.18)) - 0.17, -1.0));
    d = min(d, length(rot(p - vec2(-1.78, 0.26), 0.30) / vec2(0.60, 0.27)) * 0.27 - 0.27);
    for (int i = 0; i < 3; i++) {
        float x = -0.62 + 0.62 * float(i);
        d = min(d, sdSeg(p, vec2(x, -0.30), vec2(x - 0.10, -0.60)) - 0.13);
    }
    d = min(d, max(abs(p.x + 0.05) - 0.44 - 0.4 * (p.y - 0.56), abs(p.y - 0.60) - 0.10));
    return solid(-d * s);
}

vec3 lantern(vec3 col, vec2 q, vec2 c, float s, float a) {
    vec2 p = rot(q - c, a) / s;
    float r = length(p);
    col = mix(col, mix(col, rgb(255, 180, 90), 0.0), solid((2.5 - r) * s));
    col = mix(col, mix(col, rgb(255, 196, 116), 0.20), solid((1.75 - r) * s));
    float w = 0.62 + 0.16 * p.y - 0.16 * smoothstep(0.55, 1.0, p.y);
    float d = max(abs(p.x) - w, abs(p.y) - 0.92);
    vec3 k = mix(rgb(255, 226, 150), rgb(246, 150, 74), smoothstep(-0.35, -0.25, p.y) * 0.45 + smoothstep(0.35, 0.45, p.y) * 0.45);
    k = mix(k, rgb(190, 92, 54), 1.0 - smoothstep(-0.86, -0.78, p.y));
    return mix(col, k, solid(-d * s));
}

void main() {
    vec2 px = qt_TexCoord0 * u.resolution;
    vec2 q = vec2(px.x, u.resolution.y - px.y) / u.resolution.y;
    float aspect = u.resolution.x / u.resolution.y;
    PX = 1.0 / u.resolution.y;
    vec2 sun = vec2(aspect * 0.31, 0.70);
    float ds = length(q - sun);
    float t = clamp((q.y - 0.36) / 0.64, 0.0, 1.0);
    t = pow(t, 0.75) - 0.12 * exp(-ds * 3.0) + (fbm(vec2(q.x * 1.2, q.y * 4.0)) - 0.5) * 0.04;
    vec3 col = sky(steps(clamp(t, 0.0, 1.0), 11.0));
    col = mix(col, rgb(255, 250, 232), starField(q, 0.040, 0.42, 3.0, 0.0024, 0.0006, PX) * smoothstep(0.52, 0.74, q.y));
    col = mix(col, rgb(206, 220, 240), starField(q + 3.0, 0.017, 0.30, 8.0, 0.0011, 0.0004, PX) * smoothstep(0.50, 0.80, q.y) * 0.8);
    float ang = atan(q.y - sun.y, q.x - sun.x);
    float rays = band(vnoise(vec2(ang * 7.0, 3.0)) + 0.15 * vnoise(vec2(ang * 23.0, 8.0)), 0.66);
    col = mix(col, rgb(200, 214, 232), rays * 0.0 * exp(-ds * 2.2) * cover(q.y - 0.36));
    float env = smoothstep(0.5, 0.62, q.y) * (1.0 - smoothstep(0.88, 0.98, q.y));
    float n = fbm(vec2(q.x * 1.4, q.y * 13.0) + vec2(4.0, 1.0)) + 0.25 * vnoise(vec2(q.x * 6.0, q.y * 40.0));
    float nLow = fbm(vec2(q.x * 1.4, (q.y + 0.009) * 13.0) + vec2(4.0, 1.0)) + 0.25 * vnoise(vec2(q.x * 6.0, (q.y + 0.009) * 40.0));
    float streak = band(n * env, 0.585) * smoothstep(0.10, 0.17, ds);
    float warm = exp(-abs(q.x - sun.x) * 1.4);
    col = mix(col, mix(rgb(52, 63, 90), rgb(92, 106, 132), warm), streak);
    col = mix(col, mix(rgb(120, 136, 160), rgb(214, 222, 228), warm), streak * (1.0 - band(nLow * env, 0.585)));
    col = mix(col, mix(col, rgb(206, 218, 232), 0.10), cover(0.30 - ds));
    col = mix(col, mix(col, rgb(222, 230, 238), 0.16), cover(0.19 - ds));
    vec2 mq = (q - sun) / 0.108;
    vec3 moon = mix(rgb(246, 243, 228), rgb(220, 218, 206), band(fbm(mq * 1.7 + 5.0) + 0.12 * mq.x, 0.50));
    moon = mix(moon, rgb(202, 202, 194), band(fbm(mq * 1.7 + 5.0) + 0.12 * mq.x, 0.60) * 0.8);
    col = mix(col, moon, solid(0.108 - ds));
    col = mix(col, rgb(30, 35, 54), bison(q, sun + vec2(0.012, -0.004), 0.040));
    col = mix(col, rgb(34, 41, 63), bison(q, sun + vec2(0.23, 0.085), 0.021));
    col = mix(col, rgb(40, 48, 72), bison(q, sun + vec2(0.31, 0.038), 0.014));
    for (int i = 0; i < 0; i++) {
        float fi = float(i);
        vec2 b = sun + vec2(0.1 + 0.035 * fi + 0.02 * hash(vec2(fi, 2.0)), 0.13 + 0.022 * abs(fi - 4.0) + 0.02 * hash(vec2(fi, 5.0)));
        col = mix(col, rgb(84, 56, 78), bird(q, b, mix(0.006, 0.01, hash(vec2(fi, 9.0))), fi * 1.7));
    }
    col = spire(col, q, aspect * 0.08, 0.5, 0.035, 0.004, 1.0, rgb(98, 114, 138), rgb(82, 97, 121), rgb(164, 178, 196));
    col = spire(col, q, aspect * 0.47, 0.44, 0.03, 0.003, 2.0, rgb(108, 124, 147), rgb(92, 107, 131), rgb(178, 190, 204));
    col = spire(col, q, aspect * 0.93, 0.52, 0.04, 0.004, 3.0, rgb(90, 105, 130), rgb(76, 90, 115), rgb(156, 170, 190));
    float tg = length((q - vec2(aspect * 0.74, 0.79)) * vec2(1.0, 0.9));
    col = mix(col, mix(col, rgb(236, 206, 158), 0.10), cover(0.150 - tg));
    col = mix(col, mix(col, rgb(236, 206, 158), 0.12), cover(0.100 - tg));
    float h0 = 0.36 + 0.02 * billows(q.x, 11.0, 1.0);
    float h1 = 0.32 + 0.035 * billows(q.x + 0.3, 6.5, 2.0);
    float rimSun = exp(-abs(q.x - sun.x) * 1.8);
    col = mix(col, rgb(140, 154, 171), below(h0, q.y));
    col = mix(col, rgb(114, 129, 151), below(h1, q.y));
    col = mix(col, mix(rgb(166, 180, 196), rgb(232, 236, 234), rimSun), below(h1, q.y) * (1.0 - below(h1 - 0.006, q.y)));
    vec3 lit = rgb(86, 98, 122), shade = rgb(37, 43, 65), rim = rgb(206, 216, 222);
    float mainX = aspect * 0.74;
    col = spire(col, q, aspect * 0.635, 0.6, 0.05, 0.006, 4.0, lit, shade, rim);
    col = spire(col, q, aspect * 0.85, 0.66, 0.055, 0.008, 5.0, lit, shade, rim);
    col = spire(col, q, mainX, 0.74, 0.075, 0.062, 6.0, lit, shade, rim);
    col = temple(col, q, vec2(mainX, 0.737), 0.056, rgb(142, 152, 170), rgb(78, 86, 110),
                 rgb(27, 47, 70), rgb(66, 104, 134), rgb(255, 208, 116));
    vec2 fa = vec2(aspect * 0.635 + 0.004, 0.6), fb = vec2(mainX - 0.062, 0.73);
    float ft = (q.x - fa.x) / (fb.x - fa.x);
    if (ft > 0.0 && ft < 1.0) {
        float ly = mix(fa.y, fb.y, ft) - 0.05 * 4.0 * ft * (1.0 - ft);
        col = mix(col, rgb(22, 26, 42), fill(abs(q.y - ly) - 0.0012));
        float slot = floor((q.x - fa.x) / 0.011);
        float fx = (q.x - fa.x) - (slot + 0.5) * 0.011;
        float fl = 1.0 - abs(fx) / 0.0042;
        float flag = fill(-fl * 0.0042) * fill(q.y - ly) * fill((ly - 0.013 * fl) - q.y);
        int ci = int(mod(slot, 5.0));
        vec3 fc = ci == 0 ? rgb(168, 116, 66) : ci == 1 ? rgb(156, 160, 168) : ci == 2 ? rgb(72, 112, 148)
                : ci == 3 ? rgb(120, 66, 66) : rgb(172, 146, 86);
        col = mix(col, fc, flag * step(0.04, ft) * step(ft, 0.96));
    }
    float h2 = 0.27 + 0.045 * billows(q.x + 0.7, 4.2, 3.0);
    float h3 = 0.17 + 0.06 * billows(q.x + 1.3, 2.8, 4.0);
    float h4 = 0.05 + 0.08 * billows(q.x + 2.1, 1.9, 5.0);
    col = mix(col, rgb(90, 104, 128), below(h2, q.y));
    col = mix(col, mix(rgb(134, 149, 171), rgb(208, 217, 222), rimSun), below(h2, q.y) * (1.0 - below(h2 - 0.008, q.y)));
    float u2 = h2 - 0.05 + 0.03 * billows(q.x + 5.1, 6.0, 13.0);
    col = mix(col, rgb(77, 90, 114), below(u2, q.y) * below(h2, q.y));
    col = mix(col, rgb(60, 72, 96), below(h3, q.y));
    col = mix(col, mix(rgb(100, 114, 138), rgb(160, 173, 188), rimSun), below(h3, q.y) * (1.0 - below(h3 - 0.01, q.y)));
    float u3 = h3 - 0.06 + 0.04 * billows(q.x + 3.3, 4.4, 14.0);
    col = mix(col, rgb(51, 62, 85), below(u3, q.y));
    col = mix(col, rgb(39, 48, 69), below(h4, q.y));
    col = mix(col, rgb(82, 95, 118), below(h4, q.y) * (1.0 - below(h4 - 0.012, q.y)));
    float u4 = h4 - 0.07 + 0.05 * billows(q.x + 7.7, 3.0, 15.0);
    col = mix(col, rgb(31, 38, 57), below(u4, q.y));
    float ledge = 0.2 - pow(max(q.x - 0.05, 0.0) / 0.42, 1.6) * 0.2 + (vnoise(vec2(q.x * 40.0, 3.0)) - 0.5) * 0.012;
    col = mix(col, rgb(17, 20, 33), below(ledge, q.y) * cover(0.5 - q.x));
    col = mix(col, rgb(96, 110, 132), below(ledge, q.y) * (1.0 - below(ledge - 0.006, q.y)) * cover(0.5 - q.x));
    float ty = (q.y - 0.17) / 0.3;
    if (ty > 0.0 && ty < 1.0) {
        float tx = 0.15 + 0.11 * ty * ty + 0.015 * sin(ty * 7.0);
        col = mix(col, rgb(15, 18, 30), fill(abs(q.x - tx) - mix(0.012, 0.003, ty)));
    }
    for (int i = 0; i < 4; i++) {
        float fi = float(i);
        float at = 0.42 + 0.18 * fi;
        vec2 base = vec2(0.15 + 0.11 * at * at + 0.015 * sin(at * 7.0), 0.17 + 0.3 * at);
        float reach = 0.075 - 0.012 * fi;
        float bt = clamp((q.x - base.x) / reach, 0.0, 1.0);
        float by = base.y + 0.012 * bt;
        col = mix(col, rgb(15, 18, 30), cover(0.0025 * (1.0 - 0.6 * bt) - abs(q.y - by)) * step(base.x, q.x) * step(q.x, base.x + reach));
        float clump = 1e3;
        for (int k = 0; k < 3; k++) {
            float fk = float(k);
            vec2 c = base + vec2((0.25 + 0.33 * fk) * reach, 0.013 + 0.004 * fk);
            vec2 p = (q - c) / vec2(reach * (0.42 - 0.06 * fk), 0.017 - 0.002 * fk);
            clump = min(clump, length(p) - 1.0 + 0.45 * (vnoise(vec2(q.x * 70.0, q.y * 30.0 + fi * 5.0 + fk)) - 0.5));
        }
        col = mix(col, rgb(25, 34, 48), cover(-clump));
        col = mix(col, rgb(86, 106, 122), cover(-clump - 0.25) * cover(q.y - base.y - 0.016));
    }
    for (int i = 0; i < 17; i++) {
        float fi = float(i);
        vec2 h = hash2(vec2(fi, 16.1));
        float near = pow(hash(vec2(fi, 7.0)), 1.6);
        vec2 c = i < 11 ? vec2(mainX - 0.10 - 0.62 * h.x, mix(0.36, 0.72, h.y) - 0.10 * h.x) : vec2(aspect * (0.80 + 0.19 * h.x), 0.36 + 0.42 * h.y);
        col = lantern(col, q, c, mix(0.0065, 0.018, near), (h.x - 0.5) * 0.3);
    }
    for (int i = 0; i < 0; i++) {
        float fi = float(i);
        vec2 h = hash2(vec2(fi, 6.1));
        vec2 c = vec2(0.22 + h.x * (aspect - 0.3), 0.1 + 0.55 * h.y * (1.0 - 0.6 * h.x));
        float s = mix(0.004, 0.009, hash(vec2(fi, 3.0)));
        col = leaf(col, q, c, s, h.x * 9.0 + fi, rgb(246, 168, 66), rgb(196, 106, 52));
    }
    fragColor = vec4(col, 1.0);
}
