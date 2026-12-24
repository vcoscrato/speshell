// The sky over the clock, and the one in the launcher's head, which has LAUNCHER defined. A theme's
// sky.frag has its colors, by day where LIGHT is defined, and the shape of its land. The nearest
// land is the panel's own color, so the picture ends in the panel.

struct Air {
    vec3 sun;       // the sun or the moon, as two rings about it
    vec3 sky[5];    // from the horizon up
    vec3 cloud[3];  // lit, in shade, and below
    vec3 land[3];   // far, middle, near
    vec3 rim;       // the light along the land's edge
    bool stars;
};

/// How high the land stands at x in a layer, 0 the farthest and 2 the nearest.
float land(float x, int layer);

#ifdef LAUNCHER
const vec2 RINGS = vec2(0.60, 0.43), SPREAD = vec2(1.15, 0.78);
#else
const vec2 RINGS = vec2(0.545, 0.455), SPREAD = vec2(1.0, 0.74);
#endif

float aspect() { return u.resolution.x / u.resolution.y; }

// Behind the clock's dial, or the launcher's emblem.
vec2 sunAt() {
#ifdef LAUNCHER
    return vec2(aspect() - 0.60, 0.56);
#else
    return vec2(aspect() * 0.5, 0.545);
#endif
}

vec2 here() {
    vec2 px = qt_TexCoord0 * u.resolution;
    return vec2(px.x, u.resolution.y - px.y) / u.resolution.y;
}

vec3 heaven(vec2 q, Air a) {
    float ds = length(q - sunAt());
    float t = pow(q.y, 0.9) - 0.10 * exp(-ds * 3.0) + (fbm(vec2(q.x * 1.3, q.y * 4.0)) - 0.5) * 0.05;
    float f = clamp(steps(clamp(t, 0.0, 1.0), 11.0), 0.0, 0.9999) * 4.0;
    int i = int(f);
    vec3 col = mix(a.sky[i], a.sky[i + 1], f - float(i));
    if (a.stars)
        col = mix(col, rgb(255, 245, 219), starField(q, 0.045, 0.45, 3.0, 0.0045, 0.0012, 0.0012) * smoothstep(0.35, 0.7, q.y));
    col = mix(col, a.sun, 0.17 * cover(RINGS.x - ds));
    return mix(col, a.sun, 0.24 * cover(RINGS.y - ds));
}

float cloudDist(vec2 q, vec2 c, float s, float seed) {
    vec2 p = (q - c) / s;
    float d = 1e3;
    for (int i = 0; i < 6; i++) {
        float x = -0.95 + 0.38 * float(i);
        float r = (0.34 + 0.24 * hash(vec2(float(i), seed))) * (1.0 - 0.42 * abs(x));
        d = min(d, length(p - vec2(x * 0.92, r * 0.5)) - r);
    }
    return max(d, -p.y - 0.03 + 0.02 * sin(p.x * 9.0)) * s;
}

void cloud(inout vec3 col, vec2 q, Air a, vec2 c, float s, float seed, float far) {
    vec3 lit = mix(a.cloud[0], a.sky[2], far), shade = mix(a.cloud[1], a.sky[2], far), below = mix(a.cloud[2], a.sky[3], far);
    float inside = cover(-cloudDist(q, c, s, seed));
    vec2 toSun = normalize(sunAt() - c);
    float rim = inside * (1.0 - cover(-cloudDist(q + toSun * 0.055 * s, c, s, seed)));
    vec3 k = mix(shade, below, band(-(q.y - c.y) / s + 0.30 + 0.12 * vnoise(q * 9.0 + seed), 0.12));
    float puff = cover(-cloudDist(q + vec2(-0.12, 0.16) * s, c, s * 0.92, seed + 3.0));
    k = mix(k, mix(shade, lit, 0.35), puff * 0.55 * step(c.y + 0.1 * s, q.y));
    col = mix(col, mix(k, lit, rim), inside);
}

void clouds(inout vec3 col, vec2 q, Air a) {
#ifdef LAUNCHER
    float sun = sunAt().x;
    cloud(col, q, a, vec2(0.30, 0.86), 0.15, 4.0, 0.62);
    cloud(col, q, a, vec2(1.75, 0.88), 0.17, 9.0, 0.55);
    cloud(col, q, a, vec2(sun + 0.55, 0.36), 0.24, 2.0, 0.0);
    cloud(col, q, a, vec2(sun - 0.62, 0.46), 0.19, 6.0, 0.12);
#else
    float w = aspect();
    cloud(col, q, a, vec2(w * 0.13, 0.83), 0.15, 4.0, 0.62);
    cloud(col, q, a, vec2(w * 0.93, 0.88), 0.13, 9.0, 0.55);
    cloud(col, q, a, vec2(w * 0.10, 0.47), 0.21, 2.0, 0.12);
    cloud(col, q, a, vec2(w * 0.92, 0.52), 0.20, 6.0, 0.0);
#endif
}

void ground(inout vec3 col, vec2 q, Air a) {
    for (int l = 0; l < 3; l++) {
        float h = land(q.x, l), inside = cover(h - q.y);
        vec3 g = mix(a.land[l], a.land[l] * 1.12 + 0.02, band(fract((h - q.y) * 9.0), 0.5) * 0.35);
        col = mix(col, g, inside);
        col = mix(col, a.rim, inside * (1.0 - cover(h - 0.007 - q.y)) * (l == 2 ? 0.35 : 0.75));
        if (l < 2)
            col = mix(col, a.sky[1], 0.28 * inside * smoothstep(0.13, 0.02, q.y));
    }
}
