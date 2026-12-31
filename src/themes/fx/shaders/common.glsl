// Helpers the effects' shaders and the themes' paintings share.

const float PI = 3.1415927;
const float TAU = 6.2831853;

float hash(vec2 p) {
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

float vnoise(vec2 p) {
    vec2 i = floor(p), f = fract(p);
    vec2 w = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(i), hash(i + vec2(1, 0)), w.x),
               mix(hash(i + vec2(0, 1)), hash(i + vec2(1, 1)), w.x), w.y);
}

float fbm(vec2 p) {
    float a = 0.5, s = 0.0;
    for (int i = 0; i < 3; i++) { s += a * vnoise(p); p *= 2.03; a *= 0.5; }
    return s;
}

float zig(float x, float seed) {
    float i = floor(x), f = fract(x);
    return mix(hash(vec2(i, seed)), hash(vec2(i + 1.0, seed)), f) - 0.5;
}

vec2 rot(vec2 v, float a) {
    float c = cos(a), s = sin(a);
    return vec2(c * v.x - s * v.y, s * v.x + c * v.y);
}

float backOut(float x) {
    float j = clamp(x, 0.0, 1.0) - 1.0;
    return 1.0 + 2.7 * j * j * j + 1.7 * j * j;
}

float span(float x, float a, float b) { return clamp((x - a) / (b - a), 0.0, 1.0); }

float smax(float a, float b, float k) {
    float h = clamp(0.5 + 0.5 * (a - b) / k, 0.0, 1.0);
    return mix(b, a, h) + k * h * (1.0 - h);
}

float sdUnevenCapsule(vec2 q, float r1, float r2, float h) {
    q.x = abs(q.x);
    float b = (r1 - r2) / h;
    float a = sqrt(max(0.0, 1.0 - b * b));
    float k = dot(q, vec2(-b, a));
    if (k < 0.0)
        return length(q) - r1;
    if (k > a * h)
        return length(q - vec2(0.0, h)) - r2;
    return dot(q, vec2(a, b)) - r1;
}

vec2 curl(vec2 p, float t) {
    float e = 0.05;
    vec2 q = p + vec2(0.0, t);
    float n1 = fbm(q + vec2(0, e)), n2 = fbm(q - vec2(0, e));
    float n3 = fbm(q + vec2(e, 0)), n4 = fbm(q - vec2(e, 0));
    return vec2(n1 - n2, -(n3 - n4)) / (2.0 * e);
}

float vnoise5(vec2 p) {
    vec2 i = floor(p), f = fract(p);
    vec2 w = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    return mix(mix(hash(i), hash(i + vec2(1, 0)), w.x),
               mix(hash(i + vec2(0, 1)), hash(i + vec2(1, 1)), w.x), w.y);
}

vec2 swirl(vec2 q, float t) {
    const float e = 0.08;
    vec2 a = vec2(0.0, t), b = vec2(-0.7 * t, 5.0);
    #define POT(x) (vnoise5((x) + a) + 0.15 * vnoise5((x) * 1.9 + b))
    float n1 = POT(q + vec2(0, e)), n2 = POT(q - vec2(0, e));
    float n3 = POT(q + vec2(e, 0)), n4 = POT(q - vec2(e, 0));
    #undef POT
    return vec2(n1 - n2, n4 - n3) / (2.0 * e);
}

float sdRoundRect(vec2 p, vec2 halfSize, float r) {
    vec2 q = abs(p) - halfSize + r;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

float sdSeg(vec2 p, vec2 a, vec2 b) {
    vec2 pa = p - a, ba = b - a;
    return length(pa - ba * clamp(dot(pa, ba) / max(dot(ba, ba), 1e-8), 0.0, 1.0));
}

float sdLeaf(vec2 p, float r, float d) {
    p = abs(p);
    float b = sqrt(r * r - d * d);
    return ((p.y - b) * d > p.x * b) ? length(p - vec2(0.0, b)) : length(p - vec2(-d, 0.0)) - r;
}

// A heart a unit tall, its point at the origin.
float sdHeart(vec2 p) {
    p.x = abs(p.x);
    if (p.x + p.y > 1.0)
        return length(p - vec2(0.25, 0.75)) - 0.35355;
    vec2 e = p - vec2(0.0, 1.0), f = p - 0.5 * max(p.x + p.y, 0.0);
    return sqrt(min(dot(e, e), dot(f, f))) * sign(p.x - p.y);
}

vec2 boltCorner(float k, float P, float A, float seed) {
    return vec2((k + 0.4 * (hash(vec2(k, seed + 5.0)) - 0.5)) * P,
                (mod(k, 2.0) * 2.0 - 1.0) * mix(0.3, 1.0, hash(vec2(k, seed))) * A);
}

float boltDist(vec2 q, float P, float A, float seed) {
    float i = floor(q.x / P);
    float d = 1e3;
    for (int k = -1; k <= 1; k++) {
        float c = i + float(k);
        d = min(d, sdSeg(q, boltCorner(c, P, A, seed), boltCorner(c + 1.0, P, A, seed)));
    }
    return d;
}

#ifndef VERTEX
float band(float v, float t) {
    float w = fwidth(v) * 0.75;
    return smoothstep(t - w, t + w, v);
}
#endif

vec4 over(vec4 under, vec3 col, float a) { return vec4(col, 1.0) * a + under * (1.0 - a); }

float burnField(vec2 p, vec2 origin, float scale) {
    vec2 q = (p - origin) * vec2(0.85, 1.15);
    float warp = (fbm(p / (55.0 * scale)) - 0.5) * 110.0 * scale + (vnoise(p / 14.0) - 0.5) * 18.0;
    return length(q) + warp;
}

vec4 spiralCoord(vec2 p, vec2 c, float r0, float k, float th0, float spin, float wobble) {
    vec2 rel = p - c;
    float r = max(length(rel), 1.0);
    float base = (atan(rel.y, rel.x) - th0) * spin;
    float uR = log(r0 / r) / k;
    float turned = base + round((uR - base) / 6.2831853) * 6.2831853;
    float R = r0 * exp(-k * turned) * (1.0 + wobble * sin(turned * 1.7 + th0 * 3.0));
    float sd = (r - R) / sqrt(1.0 + k * k);
    return vec4(abs(sd), turned, R, sd);
}

#ifndef VERTEX
float cover(float s) {
    float aa = clamp(fwidth(s), 1e-3, 1.5);
    return smoothstep(-aa, aa, s);
}
#endif

vec2 hash2(vec2 p) { return vec2(hash(p), hash(p + 17.31)); }

vec2 voronoiSite(vec2 p, float size, float jitter) {
    vec2 g = floor(p / size);
    vec2 best = vec2(0.0);
    float bestD = 1e9;
    for (int y = -1; y <= 1; y++)
        for (int x = -1; x <= 1; x++) {
            vec2 cell = g + vec2(x, y);
            vec2 site = (cell + 0.5 + (hash2(cell) - 0.5) * jitter) * size;
            float d = dot(p - site, p - site);
            if (d < bestD) { bestD = d; best = site; }
        }
    return best;
}

float voronoiEdge(vec2 p, float size, float jitter) {
    vec2 a = voronoiSite(p, size, jitter);
    vec2 g = floor(p / size);
    float edge = 1e9;
    for (int y = -1; y <= 1; y++)
        for (int x = -1; x <= 1; x++) {
            vec2 cell = g + vec2(x, y);
            vec2 b = (cell + 0.5 + (hash2(cell) - 0.5) * jitter) * size;
            if (dot(b - a, b - a) < 1.0)
                continue;
            edge = min(edge, dot((a + b) * 0.5 - p, normalize(b - a)));
        }
    return edge;
}

vec2 voronoiGaps(vec2 p, float size) {
    vec2 g = floor(p / size);
    float d1 = 1e9, d2 = 1e9, d3 = 1e9;
    for (int y = -1; y <= 1; y++)
        for (int x = -1; x <= 1; x++) {
            vec2 cell = g + vec2(x, y);
            float d = length(p - (cell + hash2(cell)) * size);
            if (d < d1) { d3 = d2; d2 = d1; d1 = d; }
            else if (d < d2) { d3 = d2; d2 = d; }
            else d3 = min(d3, d);
        }
    return vec2(d2 - d1, d3 - d1);
}

float rrPerimeter(vec2 h, float r) { return 4.0 * (h.x + h.y - 2.0 * r) + 6.2831853 * r; }

float rrArc(vec2 p, vec2 h, float r) {
    float a = h.x - r, b = h.y - r, q = 1.5707963 * r;
    if (abs(p.x) <= a)
        return p.y < 0.0 ? p.x + a : 3.0 * a + 2.0 * q + 2.0 * b - p.x;
    if (abs(p.y) <= b)
        return p.x > 0.0 ? 2.0 * a + q + p.y + b : 4.0 * a + 3.0 * q + 3.0 * b - p.y;
    if (p.x > 0.0) {
        if (p.y < 0.0) { vec2 v = p - vec2(a, -b); return 2.0 * a + r * atan(v.x, -v.y); }
        vec2 v = p - vec2(a, b);
        return 2.0 * a + q + 2.0 * b + r * atan(v.y, v.x);
    }
    if (p.y > 0.0) { vec2 v = p - vec2(-a, b); return 4.0 * a + 2.0 * q + 2.0 * b + r * atan(-v.x, v.y); }
    vec2 v = p - vec2(-a, -b);
    return 4.0 * a + 3.0 * q + 4.0 * b + r * atan(-v.y, -v.x);
}

vec2 rrPoint(float s, vec2 h, float r) {
    float a = h.x - r, b = h.y - r, q = 1.5707963 * r;
    s = mod(s, rrPerimeter(h, r));
    if (s < 2.0 * a) return vec2(s - a, -h.y);
    s -= 2.0 * a;
    if (s < q) { float f = s / r; return vec2(a, -b) + r * vec2(sin(f), -cos(f)); }
    s -= q;
    if (s < 2.0 * b) return vec2(h.x, s - b);
    s -= 2.0 * b;
    if (s < q) { float f = s / r; return vec2(a, b) + r * vec2(cos(f), sin(f)); }
    s -= q;
    if (s < 2.0 * a) return vec2(a - s, h.y);
    s -= 2.0 * a;
    if (s < q) { float f = s / r; return vec2(-a, b) + r * vec2(-sin(f), cos(f)); }
    s -= q;
    if (s < 2.0 * b) return vec2(-h.x, b - s);
    s -= 2.0 * b;
    float f = s / r;
    return vec2(-a, -b) + r * vec2(-cos(f), -sin(f));
}

// ── Clock faces: angles as turns clockwise from twelve, with y down ──

vec2 at(float turn, float r) {
    float a = turn * TAU;
    return vec2(sin(a), -cos(a)) * r;
}

float turnOf(vec2 p) { return fract(atan(p.x, -p.y) / TAU + 1.0); }

vec2 handFrame(vec2 p, float turn) { return rot(p, -turn * TAU) * vec2(1.0, -1.0); }
