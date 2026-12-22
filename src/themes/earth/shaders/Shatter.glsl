// The wallpaper broken into cells round the point of impact.
// mod.rs has KX, N, CELL, CHIP_G and CHIP too.
const float N = 30.0;
const float KU = 0.72;
const float JITTER = 0.85;
const float R0 = 14.0;
const float FRONT = 0.45;
const vec2 LIGHT = vec2(-0.55, -0.83);
const float X0 = -4.0;
const float KX = 32.0;
const float CELL = 3.0;
const float CHIP_G = 64.0;
const float CHIP_X0 = -2.0;
const float CHIP = 3.0;

vec2 impact() { return size * vec2(0.5, 0.56); }

// ── Log-polar cells: x = (along the ray, around the impact), in cell units ──

vec2 warped(vec2 p) {
    vec2 d = p - impact();
    float r = length(d);
    return d + r * 0.09 * (vec2(vnoise(p / 170.0), vnoise(p / 170.0 + 7.3)) - 0.5);
}

vec2 toCells(vec2 p) {
    vec2 d = warped(p);
    float len = length(d);
    return vec2(log(max(len, R0) / R0) * N / TAU * KU, (len > 1e-4 ? atan(d.y, d.x) : 0.0) / TAU * N);
}

vec2 toScreen(vec2 x) {
    float r = R0 * exp(x.x * TAU / (N * KU));
    float a = x.y * TAU / N;
    return impact() + r * vec2(cos(a), sin(a));
}

vec2 wrapId(vec2 c) { return vec2(c.x, mod(c.y, N)); }

// ── Timing ──

float lead(float a) {
    vec2 o = vec2(cos(a), sin(a));
    return mix(0.72, 1.3, vnoise(o * 2.2 + 3.0));
}

float crackAt(float r, float a) { return FRONT * pow(max(r - R0, 0.0) / max(length(impact()), 1.0), 1.35) / lead(a); }

// ── Debris ──

vec2 puff(vec2 p, vec2 c, float r, float seed) {
    vec2 o = p - c;
    vec2 dir = o / max(length(o), 1e-3);
    float lumps = (vnoise(dir * 1.8 + seed * 9.0) - 0.5) * 0.5 * r
                + (vnoise(dir * 5.0 + seed * 3.0 + 4.0) - 0.5) * 0.2 * r;
    float d = length(o) - r - lumps;
    float body = (1.0 - smoothstep(-r * 0.45, r * 0.3, d)) * (0.65 + 0.35 * vnoise(p / 14.0 + seed * 5.0));
    return vec2(body, smoothstep(-0.7 * r, 0.9 * r, o.y + o.x * 0.4));
}

// The corners of a piece's diamond: top, left, right, bottom.
const vec2 DIAMOND[4] = vec2[](vec2(0.0, -1.0), vec2(-1.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0));
