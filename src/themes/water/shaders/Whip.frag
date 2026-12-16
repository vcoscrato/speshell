#version 440
// A waterbending whip: a stream of water along a spiral into (or out of) a center.
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity, time;
    vec2 resolution, center;
    float r0, k, th0, spin, head, len, tubeWidth;
    vec4 cDeep, cMid, cLight, cFoam;
} u;
#include "../../fx/shaders/common.glsl"

float arcTo(float v) { return sqrt(1.0 + u.k * u.k) * u.r0 / u.k * (exp(-u.k * v) - exp(-u.k * u.head)); }

vec2 spiralAt(float v) {
    float th = u.th0 + u.spin * v;
    return u.center + u.r0 * exp(-u.k * v) * vec2(cos(th), sin(th));
}

vec2 tangentAt(float v) {
    float th = u.th0 + u.spin * v;
    return normalize(vec2(-u.k * cos(th) - u.spin * sin(th), -u.k * sin(th) + u.spin * cos(th)));
}

float strand(float v, float sd, float L, inout float n, inout float behind, inout float wide) {
    float W = u.tubeWidth;
    float b = arcTo(v);
    if (b < 0.0 || b > L || abs(sd) > 2.5 * W + 4.0)
        return -1e3;
    float t = u.time;
    float tt = b / max(L, 1.0);
    float nose = sqrt(clamp(b / (1.05 * W), 0.0, 1.0));
    float bulb = 1.0 + 0.24 * exp(-b / (1.8 * W)) * (1.0 + 0.35 * sin(t * 12.0));
    float taper = pow(1.0 - smoothstep(0.2, 1.02, tt), 0.75);
    float swell = 1.0 + 0.2 * sin(b / (2.1 * W) - t * 4.0)
                + 0.32 * (vnoise(vec2(b / (1.4 * W) - t * 2.6, 3.0)) - 0.5);
    float pinch = smoothstep(0.5, 0.95, tt);
    float beadPhase = b / (0.26 * W) + 3.0 * vnoise(vec2(b / (1.3 * W), 11.0)) - t * 7.0;
    float beads = 1.0 - pinch * (0.55 + 0.45 * pinch) * (0.5 + 0.5 * sin(beadPhase));
    float w = W * nose * bulb * taper * swell * beads;
    float off = W * (0.06 + 0.4 * tt * tt) * sin(b / (2.6 * W) - t * 10.0)
              + (vnoise(vec2(b / (3.0 * W) + t * 0.8, 7.0)) - 0.5) * 0.4 * W * tt;
    float dd = sd - off;
    float f = w - abs(dd);
    n = dd / max(w, 1.0);
    behind = b;
    wide = w;
    return f;
}

float droplet(vec2 p, vec2 q, vec2 dir, float stretch, float size) {
    vec2 rel = p - q;
    vec2 loc = vec2(dot(rel, dir) / stretch, dot(rel, vec2(-dir.y, dir.x)));
    return size - length(loc);
}

void main() {
    vec2 p = qt_TexCoord0 * u.resolution;
    float W = u.tubeWidth;
    float t = u.time;
    float L = max(arcTo(u.head - u.len), 0.0);
    vec2 q = p + (vec2(vnoise(p / 40.0 + t * 1.5), vnoise(p / 40.0 - t * 1.5)) - 0.5) * 5.0;
    vec4 sp = spiralCoord(q, u.center, u.r0, u.k, u.th0, u.spin, 0.0);
    float r = length(q - u.center);
    float nrm = sqrt(1.0 + u.k * u.k);
    float n = 0.0, behind = 0.0, w = 0.0, n2 = 0.0, behind2 = 0.0, w2 = 0.0;
    float field = strand(sp.y, sp.w, L, n, behind, w);
    float v2 = sp.y - TAU * sign(u.k) * sign(sp.w);
    float f2 = strand(v2, (r - u.r0 * exp(-u.k * v2)) / nrm, L, n2, behind2, w2);
    if (f2 > field) {
        field = f2;
        n = n2;
        behind = behind2;
        w = w2;
    }
    float inside = cover(field - 0.6);
    float rim = cover(field + min(2.0, 0.5 * w) - 0.6);
    // ── Droplets and spray ──
    float drops = -1e3;
    float grown = clamp(L / (3.0 * W), 0.0, 1.0);
    float tailV = u.head - u.len;
    float tailR = u.r0 * exp(-u.k * tailV);
    vec2 tailDir = tangentAt(tailV);
    for (int i = 0; i < 6 && distance(p, spiralAt(tailV)) < 190.0; i++) {
        float fi = float(i);
        float cyc = t * (1.5 + 0.5 * hash(vec2(fi, 4.0))) + hash(vec2(fi, 1.0));
        float ph = fract(cyc);
        float seed = floor(cyc);
        vec3 rnd = vec3(hash(vec2(seed, fi + 0.3)), hash(vec2(seed + 0.7, fi)), hash(vec2(fi, seed + 2.1)));
        float lagPx = 6.0 + ph * (25.0 + 85.0 * rnd.x);
        float v = tailV - lagPx / max(tailR * nrm, 1.0);
        vec2 dp = spiralAt(v);
        dp += normalize(dp - u.center + 1e-3) * (rnd.y - 0.3) * ph * 46.0;
        float size = mix(1.8, 0.24 * W, rnd.z) * smoothstep(0.0, 0.18, ph) * pow(1.0 - ph, 0.8) * grown;
        drops = max(drops, droplet(p, dp, tailDir, 1.0 + 0.5 * (1.0 - ph), size));
    }
    vec2 headPos = spiralAt(u.head);
    vec2 headDir = tangentAt(u.head);
    vec2 out_ = normalize(headPos - u.center + 1e-3);
    for (int i = 0; i < 5 && distance(p, headPos) < 100.0; i++) {
        float fi = float(i);
        float cyc = t * (2.6 + 0.8 * hash(vec2(fi, 8.0))) + hash(vec2(fi, 5.0));
        float ph = fract(cyc);
        float seed = floor(cyc);
        vec3 rnd = vec3(hash(vec2(seed, fi + 9.1)), hash(vec2(seed + 3.3, fi)), hash(vec2(fi, seed + 6.2)));
        float side = rnd.y < 0.72 ? 1.0 : -1.0;
        vec2 dp = headPos - headDir * (0.2 * W + ph * (14.0 + 40.0 * rnd.x))
                + out_ * side * (0.55 * W + ph * (8.0 + 26.0 * rnd.y));
        float size = mix(1.4, 3.4, rnd.z) * smoothstep(0.0, 0.12, ph) * (1.0 - ph) * grown;
        drops = max(drops, droplet(p, dp, headDir, 1.4, size));
    }
    float dropIn = cover(drops), dropRim = cover(drops + 1.3);
    // ── Shading: flat bands across the stream ──
    vec3 col = u.cMid.rgb;
    col = mix(col, u.cDeep.rgb, cover(-n - 0.35));
    col = mix(col, u.cLight.rgb, cover(n - 0.2) * cover(0.78 - n));
    float streak = 0.18 * smoothstep(0.38, 0.72, vnoise(vec2(behind / 27.0 - t * 1.5, 2.0)));
    col = mix(col, u.cFoam.rgb, cover(streak - 0.03 - abs(n - 0.5 - 0.08 * sin(behind / 29.0))));
    col = mix(col, u.cFoam.rgb, cover(0.5 * W - behind - 0.35 * W * n * n) * cover(0.85 - abs(n)));
    vec3 rimCol = u.cDeep.rgb * 0.7;
    vec3 outCol = mix(rimCol, col, inside);
    vec3 dropCol = mix(rimCol, u.cLight.rgb, dropIn);
    outCol = mix(dropCol, outCol, rim);
    float a = max(rim, dropRim);
    fragColor = vec4(outCol * a, a) * u.qt_Opacity;
}
