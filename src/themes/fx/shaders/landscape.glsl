// What every painting starts with, after common.glsl. The theme's own files follow: scenery.glsl, with what its paintings
// share, and the painting's NAME.frag. A place drawn both by day and by night is all in scenery.glsl. Behind the panels it is
// sky.glsl and the theme's sky.frag. One of them has
//     vec3 paint(vec2 q)    the color at q, from the bottom left, in heights of the picture

layout(location = 0) uniform vec2 resolution;

float aspect;  // how wide the picture is, in heights
float PX;      // a pixel, or what edges are smoothed over

// One by day, the other by night.
#ifdef LIGHT
#define either(day, night) (day)
#else
#define either(day, night) (night)
#endif

float fill(float d) { return 1.0 - smoothstep(-PX, PX, d); }

float solid(float d) { return smoothstep(-PX, PX, d); }

float steps(float t, float n) {
    float k = 0.0;
    for (int i = 1; i < 16; i++) {
        if (float(i) >= n)
            break;
        k += band(t, float(i) / n);
    }
    return k / (n - 1.0);
}

float starField(vec2 q, float size, float keep, float seed, float maxR, float minR, float aa) {
    vec2 g = floor(q / size);
    vec2 h = hash2(g + seed);
    if (hash(g + seed + 3.7) > keep)
        return 0.0;
    vec2 c = (g + 0.2 + 0.6 * h) * size;
    float r = max(minR, maxR * mix(0.25, 1.0, h.x * h.y));
    return smoothstep(-aa, aa, r - length(q - c)) * mix(0.45, 1.0, h.y);
}

float below(float h, float y) { return cover(h - y); }

float ridge(float x, float freq, float seed) {
    float n = 1.0 - abs(2.0 * vnoise(vec2(x * freq, seed)) - 1.0);
    return 0.65 * n * n + 0.35 * fbm(vec2(x * freq * 2.3, seed + 5.0));
}

float lobes(float x, float freq, float seed) {
    float s = x * freq + 0.6 * vnoise(vec2(x * freq * 0.5, seed));
    float cell = floor(s);
    float f = fract(s) * 2.0 - 1.0;
    return sqrt(max(0.0, 1.0 - f * f)) * mix(0.45, 1.0, hash(vec2(cell, seed)));
}

float billows(float x, float freq, float seed) {
    return max(lobes(x, freq, seed), 0.55 * lobes(x + 0.37 / freq, freq * 2.3, seed + 11.0) + 0.3);
}

vec3 rgb(float r, float g, float b) { return vec3(r, g, b) / 255.0; }

// Fair-weather clouds: one body on a flat base, lit from the sun's side.
float cumulusD(vec2 q, vec2 c, float s, float sd) {
    vec2 p = (q - c) / s;
    float d = 1e3;
    for (int i = 0; i < 9; i++) {
        float f = float(i), x = -1.0 + 0.25 * f;
        vec2 h = hash2(vec2(f, sd));
        float r = (0.16 + 0.26 * h.x) * (1.0 - 0.62 * x * x) + 0.05;
        d = min(d, length(p - vec2(x + 0.08 * (h.y - 0.5), r * (0.55 + 0.5 * h.y))) - r);
    }
    return max(d, -p.y + 0.02 * sin(p.x * 11.0 + sd)) * s;
}

vec3 cumulus(vec3 col, vec2 q, vec2 c, float s, float sd, vec2 sun, vec3 lit, vec3 mid, vec3 shade) {
    float d = cumulusD(q, c, s, sd);
    if (d > 0.01)
        return col;
    vec2 L = normalize(sun - c);
    vec3 k = mix(mid, shade, (1.0 - solid(q.y - c.y - s * (0.10 + 0.05 * vnoise(q * 16.0 + sd)))));
    k = mix(k, lit, 1.0 - solid(-cumulusD(q + L * 0.075 * s, c, s, sd)));
    k = mix(k, mix(mid, lit, 0.55), solid(-cumulusD((q - c) * vec2(1.35, 1.5) + c + vec2(0.12, -0.02) * s, c, s, sd + 5.0))
            * solid(q.y - c.y - 0.13 * s) * 0.8);
    return mix(col, k, solid(-d));
}

float hawk(vec2 q, vec2 c, float s, float ph) {
    vec2 p = (q - c) / s;
    float ax = abs(p.x);
    if (ax > 1.0)
        return 0.0;
    float y = (0.5 * sin(ph) + 0.25) * ax - 0.35 * ax * ax;
    return solid(((0.16 * (1.0 - ax) + 0.04) - abs(p.y - y)) * s);
}
