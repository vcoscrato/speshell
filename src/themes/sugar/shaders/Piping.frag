// Sugar's slider knob: frosting piped along the track, a piping bag and an offset spatula.
#define HANDLE mix(theme.peach, theme.base, 0.45)

vec3 frostTone(vec3 base, vec3 lite, vec3 shade, float v) {
    vec3 c = mix(base, shade, band(v, 0.3));
    c = mix(c, lite, band(-v, 0.4));
    return mix(c, shade * 0.8, band(v, 0.8) * 0.6);
}

vec4 pearl(vec4 o, vec2 p, vec2 c, float r) {
    vec2 d = (p - c) / r;
    float l = length(d);
    vec3 pc = mix(sheen, metal_shade, 0.15 + 0.45 * band(dot(d, normalize(vec2(0.5, 0.8))), 0.2));
    pc = mix(pc, sheen, cover((0.32 - length(d + vec2(0.35, 0.35))) * r));
    return over(o, pc, cover((1.0 - l) * r));
}

vec4 draw() {
    float k = u.size;
    vec2 p = uv * u.rect.zw - vec2(u.back + k * 0.3, k * 3.2);
    float xs = p.x + u.back;
    vec4 o = vec4(0.0);
    float aa = 0.8;
    // ── The piped border, from the track's start to the kiss ──
    float H = k * 0.3;
    if (xs > -H && p.x < k * 0.2 && abs(p.y) < H * 1.4) {
        float P = max(6.0, k * 0.5);
        float i = floor(xs / P);
        float f = fract(xs / P);
        float w = H * (0.3 + 0.7 * sin(PI * pow(f, 0.62)));
        float d = max(max(abs(p.y) - w, -xs), p.x);
        float v = p.y / max(w, 0.5);
        vec3 c = frostTone(theme.accent, frost_light, frost_shade, v);
        float rib = fract(f * 2.0 - v * 0.35 + 0.15);
        c = mix(c, frost_shade, 0.45 * band(rib, 0.7) * (1.0 - band(rib, 0.9)));
        o = over(o, frost_shade * 0.75, cover(aa - d) * 0.8);
        o = over(o, c, cover(-d));
        if (mod(i, 3.0) < 0.5 && (i + 1.0) * P < u.back - k * 0.3)
            o = pearl(o, p, vec2((i + 0.55) * P - u.back, -w * 0.15), max(1.2, k * 0.1));
    }
    // ── The kiss at the knob: a dome drawn up into a curling peak ──
    {
        float R = k * 0.42 * mix(1.0, 0.7, u.scrape * u.near) * (1.0 + 0.1 * u.squeeze);
        vec2 dc = vec2(0.0, R * 0.05);
        float dd = length((p - dc) / vec2(1.0, 0.86)) * 0.93 - R;
        dd = max(dd, p.y - R * 0.55);
        vec2 a = dc + vec2(0.0, -R * 0.4), b = dc + vec2(-R * 0.45, -R * 1.55);
        vec2 pa = p - a, ba = b - a;
        float h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
        vec2 bend = vec2(-R * 0.25 * h * h, 0.0);
        float dp = length(pa - ba * h - bend) - mix(R * 0.55, R * 0.06, pow(h, 0.8));
        float d = min(dd, dp);
        float hk = R * 0.3;
        float m = clamp(0.5 + 0.5 * (dp - dd) / hk, 0.0, 1.0);
        d = mix(dp, dd, m) - hk * m * (1.0 - m);
        if (d < aa + 1.0) {
            vec2 n = (p - dc - vec2(-R * 0.1, -R * 0.35)) / (R * 1.2);
            float v = clamp(dot(n, normalize(vec2(0.45, 0.9))) * 1.4, -1.0, 1.0);
            vec3 c = frostTone(theme.accent, frost_light, frost_shade, v);
            vec2 tq = p - (b + bend);
            float rib = fract(atan(tq.x, tq.y) / PI * 3.5 + 0.5);
            c = mix(c, frost_shade, 0.5 * band(rib, 0.72) * (1.0 - band(rib, 0.9)) * smoothstep(R * 0.2, R * 0.6, length(tq)));
            o = over(o, frost_shade * 0.75, cover(aa - d) * 0.8);
            o = over(o, c, cover(-d));
        }
    }
    // ── The bag, come down onto the kiss, leaning back over the border ──
    float bagOn = u.near * (1.0 - u.scrape);
    if (bagOn > 0.01) {
        float K = k * 1.75;
        float R = k * 0.42;
        vec2 tip = vec2(-R * 0.4, -R * 1.45 - (1.0 - bagOn) * k * 0.8 + k * 0.06 * u.squeeze);
        float ang = -2.2 + 0.12 * u.lag;
        vec2 ax = vec2(cos(ang), sin(ang));
        vec2 q = p - tip;
        vec2 b = vec2(dot(q, ax), dot(q, vec2(ax.y, -ax.x)));
        vec4 bag = pipingBag(b, K, 0.72 - 0.15 * u.squeeze, u.squeeze);
        o = bag * bagOn + o * (1.0 - bag.a * bagOn);
    }
    // ── The offset spatula, scraping back, its blade's tip on the track ──
    float spatOn = u.near * u.scrape;
    if (spatOn > 0.01) {
        vec2 tip = vec2(k * 0.2, k * 0.2 - (1.0 - spatOn) * k * 0.8);
        float ang = -0.95 - 0.08 * u.lag;
        vec2 ax = vec2(cos(ang), sin(ang));
        vec2 q = p - tip;
        vec2 b = vec2(dot(q, ax), dot(q, vec2(ax.y, -ax.x)));
        float bw = k * 0.3;
        float blade = sdSeg(b, vec2(bw, 0.0), vec2(k * 1.35, 0.0)) - bw;
        float neck = sdSeg(b, vec2(k * 1.4, 0.0), vec2(k * 1.7, -k * 0.22)) - k * 0.07;
        float handle = sdSeg(b, vec2(k * 1.75, -k * 0.22), vec2(k * 2.6, -k * 0.22)) - k * 0.16;
        vec4 s = vec4(0.0);
        if (min(min(blade, neck), handle) < aa + 1.0) {
            float vb = clamp(b.y / bw, -1.0, 1.0);
            vec3 mc = mix(metal, metal_shade, band(vb, 0.3) * 0.55);
            mc = mix(mc, sheen, cover(max(0.6, k * 0.04) - abs(vb + 0.55) * bw) * 0.9);
            s = over(s, metal_shade, cover(aa - blade) * 0.8);
            s = over(s, mc, cover(-blade));
            s = over(s, mix(metal, metal_shade, 0.4), cover(-neck));
            float vh = clamp((b.y + k * 0.22) / (k * 0.16), -1.0, 1.0);
            vec3 hc = mix(HANDLE, HANDLE * 0.62, band(vh, 0.3));
            hc = mix(hc, mix(HANDLE, sheen, 0.35), band(-vh, 0.55));
            hc = mix(hc, metal, cover(k * 0.06 - length(b - vec2(k * 2.05, -k * 0.22))));
            hc = mix(hc, metal, cover(k * 0.06 - length(b - vec2(k * 2.35, -k * 0.22))));
            s = over(s, HANDLE * 0.5, cover(aa - handle) * 0.8);
            s = over(s, hc, cover(-handle));
            vec2 hq = b - vec2(k * 0.42, bw * 0.1);
            float hp = length(hq / vec2(1.3, 0.85)) - k * 0.3 - k * 0.04 * sin(atan(hq.y, hq.x) * 5.0);
            vec3 fc = frostTone(theme.accent, frost_light, frost_shade, clamp(hq.y / (k * 0.3), -1.0, 1.0));
            s = over(s, frost_shade * 0.75, cover(aa - hp) * cover(-blade + 0.5) * 0.8);
            s = over(s, fc, cover(-hp) * cover(-blade + 0.5));
        }
        o = s * spatOn + o * (1.0 - s.a * spatOn);
    }
    return o;
}
