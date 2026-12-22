// The old wallpaper split by lightning, like a cartoon.

const float STRIKE = 0.08;
const float IMPACT = 0.06;

float tearAt(float row) { return texelFetch(tear, ivec2(clamp(row, 0.0, size.y + 1.0), 0), 0).x; }

float tearX(float y) {
    float i = floor(y - 0.5);
    return mix(tearAt(i), tearAt(i + 1.0), y - 0.5 - i);
}

vec4 traits(int i) { return texelFetch(tear, ivec2(i, 1), 0); }

vec4 draw() {
    vec2 p = pos;
    float t = u.progress;
    float W = size.x, H = size.y;
    float s = u.split;
    float gap = gapAt(s);
    float tilt = 0.12 * pow(s, 1.6);
    float heat = 1.0 - span(t, 0.3, 0.95);
    float jolt = exp(-max(t - STRIKE, 0.0) * 28.0) * step(STRIKE, t);
    vec2 shake = 9.0 * jolt * vec2(sin(t * 260.0), cos(t * 190.0 + 1.0));
    float tx = tearX(p.y);
    vec4 col = vec4(0.0);
    // ── Arcs of electricity snapping across the gap as it opens, under the halves,
    //    which cover their ends ──
    if (s > 0.0 && s < 0.4) {
        float flick = floor(t * 1.15 * 22.0);
        for (int i = 0; i < 3; i++) {
            float fi = float(i);
            float y0 = H * (0.18 + 0.3 * fi + 0.12 * hash(vec2(fi, u.seed * 31.0)));
            if (abs(p.y - y0) > 46.0 || abs(p.x - tx) > gap + 60.0)
                continue;
            float x = p.x - tx;
            float f = clamp(x / (gap + 60.0) * 0.5 + 0.5, 0.0, 1.0);
            #define ARC(x) (y0 - 18.0 * sin(PI * f) + 26.0 * zig((x) / 31.0, flick + fi * 7.0) * sin(PI * f) \
                + 7.0 * zig((x) / 9.0, flick + fi * 7.0 + 3.0))
            float ay = ARC(x);
            float ay2 = ARC(x + 1.0);
            #undef ARC
            float d = abs(p.y - ay) / sqrt(1.0 + (ay2 - ay) * (ay2 - ay));
            float on = step(0.25, hash(vec2(flick, fi + 5.0))) * (1.0 - smoothstep(0.25, 0.4, s));
            float w = 1.6 * (1.0 - s * 2.0);
            col = over(col, theme.crust, cover(w + 2.5 - d) * on);
            col = over(col, theme.yellow, cover(w + 1.2 - d) * on);
            col = over(col, core, cover(w - d) * on);
        }
    }
    // ── Each half, flung out and tipping about its bottom outer corner, its torn edge
    //    a band of heat that narrows and cools from white-hot to red ──
    for (int side = 0; side < 2; side++) {
        float dir = side == 0 ? -1.0 : 1.0;
        vec2 pivot = vec2(side == 0 ? 0.0 : W, H);
        vec2 src = pivot + rot(p - vec2(dir * gap, 0.0) - shake - pivot, -dir * tilt);
        float ex = tearX(src.y);
        float slope = tearX(src.y + 1.0) - ex;
        float own = (side == 0 ? ex - src.x : src.x - ex) / sqrt(1.0 + slope * slope);
        if (own > -2.0) {
            vec4 half_ = texture(source, clamp(src / size, vec2(0.0), vec2(1.0))) * cover(own);
            if (s > 0.0) {
                float ink = 2.5 * smoothstep(0.0, 0.05, s);
                float soot = 1.0 - smoothstep(0.0, 12.0 + 22.0 * vnoise(vec2(src.y / 23.0, float(side) * 9.0)), own - ink);
                half_.rgb = mix(half_.rgb, theme.crust * half_.a, soot * 0.55 * smoothstep(0.0, 0.08, s));
                float hw = ink + 10.0 * heat;
                vec3 hot = mix(theme.accent, theme.peach, band(heat, 0.35));
                hot = mix(hot, theme.yellow, band(heat, 0.6) * (1.0 - band(own, ink + 4.5 * heat)));
                hot = mix(hot, core, band(heat, 0.8) * (1.0 - band(own, ink + 1.8 * heat)));
                half_.rgb = mix(half_.rgb, hot * half_.a, cover(hw - own) * step(0.02, heat));
                half_.rgb = mix(half_.rgb, theme.crust * half_.a, cover(ink - own));
            }
            col = half_ + col * (1.0 - half_.a);
        }
        float burst = 1.0 - smoothstep(0.08, 0.2, s);
        if (own < 0.0 && s > 0.0 && burst > 0.0) {
            float rowH = 30.0;
            float row = floor(src.y / rowH);
            vec3 h = vec3(hash(vec2(row, 7.0 + float(side))), hash(vec2(row, 9.0 + float(side))),
                          hash(vec2(row, 11.0 + float(side))));
            if (h.x < 0.32) {
                float back = -own - 2.0;
                float len = (30.0 + 260.0 * s) * mix(0.4, 1.0, h.y) * burst;
                float w = mix(1.6, 3.2, h.z) * burst;
                float cy = (row + 0.5 + 0.4 * (h.y - 0.5)) * rowH;
                float taper = mix(1.0, 0.12, clamp(back / max(len, 1.0), 0.0, 1.0));
                float d = length(vec2(back - clamp(back, 0.0, len), src.y - cy)) - w * taper;
                vec3 dc = h.z < 0.55 ? theme.yellow : theme.peach;
                vec4 dsh = over(vec4(0.0), theme.crust, cover(1.5 - d));
                dsh = over(dsh, dc, cover(-d));
                col = dsh * (1.0 - col.a) + col;
            }
        }
    }
    // ── Sparks spilling into the gap, carried apart and falling ──
    if (s > 0.0 && s < 0.32 && abs(p.x - tx) < gap + 0.3 * W) {
        int band_ = int(p.y / BAND);
        for (int i = 0; i < SLOTS; i++) {
            vec4 e = texelFetch(embers, ivec2(band_, 2 * i), 0);
            if (e.z < 0.0)
                break;
            if (abs(p.y - e.y) > REACH)
                continue;
            vec4 lt = texelFetch(embers, ivec2(band_, 2 * i + 1), 0);
            float r = e.z;
            vec2 tail = e.xy - lt.zw * r * 3.6;
            vec2 pa = p - tail, ba = e.xy - tail;
            float k = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-4), 0.0, 1.0);
            float d = length(pa - ba * k) - r * mix(0.15, 0.75, k * k);
            vec3 ec = mix(theme.peach, theme.yellow, lt.y);
            ec = mix(ec, core, step(0.8, k));
            col = mix(col, vec4(theme.crust, 1.0), cover(1.2 - d) * lt.x);
            col = mix(col, vec4(ec, 1.0), cover(-d) * lt.x);
        }
    }
    // ── The impact frame: for an instant as it lands, the picture printed in comic
    //    dots, then a flash that dies ──
    if (t > STRIKE && t < STRIKE + IMPACT) {
        float lum = dot(col.rgb, vec3(0.3, 0.55, 0.15)) / max(col.a, 1e-3);
        vec2 q = rot(p, 0.785) / 9.0;
        float r = 0.66 * sqrt(clamp(1.08 - lum * 1.25, 0.0, 1.0));
        float dot_ = cover((r - length(fract(q) - 0.5)) * 9.0);
        col.rgb = mix(mix(theme.yellow, core, 0.55), theme.crust, dot_) * col.a;
    }
    float flash = step(STRIKE + IMPACT, t) * (1.0 - smoothstep(STRIKE + IMPACT, 0.22, t));
    col.rgb = mix(col.rgb, core * col.a, 0.22 * flash);
    // ── A comic starburst where it lands, popping out and shrinking away ──
    float kb = span(t, STRIKE * 0.9, 0.5);
    if (kb > 0.0 && kb < 1.0) {
        float sc = backOut(kb / 0.25) * (1.0 - smoothstep(0.5, 1.0, kb));
        float R = H * 0.3 * max(sc, 0.01);
        vec2 q = rot(p - vec2(tearX(H), H), 0.4 * kb);
        if (length(q) < R * 1.05) {
            float d0 = starDist(q, 12.0, R * 0.5, R, 1.0);
            float d1 = starDist(rot(q, 0.5 * TAU / 12.0), 12.0, R * 0.34, R * 0.7, 2.0);
            float d2 = starDist(q, 12.0, R * 0.18, R * 0.38, 3.0);
            vec4 b = over(vec4(0.0), theme.crust, cover(3.0 - d0));
            b = over(b, theme.accent, cover(-d0));
            b = over(b, theme.yellow, cover(-d1));
            b = over(b, core, cover(-d2));
            col = b + col * (1.0 - b.a);
        }
    }
    // ── The bolt, striking down, holding, and blinking out: fat and tapering, outlined
    //    in ink, in a glow of two flat rings; jagged forks splay off it ──
    float on = (1.0 - step(0.45, t)) * max(step(t, 0.3), step(0.5, fract((t - 0.3) / 0.15 * 2.0 + 0.25)));
    float tip = H * min(1.0, t / STRIKE);
    if (on > 0.0 && p.y < tip + 30.0 && abs(p.x - tx) < 320.0) {
        float y0 = floor(p.y / 24.0) * 24.0 - 72.0;
        vec2 prev = vec2(tearAt(max(y0, 0.0)), y0);
        float dm = 1e5;
        for (int k = 1; k <= 7; k++) {
            float yk = y0 + float(k) * 24.0;
            vec2 cur = vec2(tearAt(clamp(yk, 0.0, H)), yk);
            dm = min(dm, sdSeg(p, prev, cur));
            prev = cur;
        }
        float w = mix(22.0, 9.0, p.y / H) * (1.0 - 0.55 * s);
        float d = dm - w;
        float wb = w;
        {
            for (int i = 0; i < FORKS; i++) {
                vec4 f0 = traits(2 * i);
                if (p.y < f0.y - 30.0)
                    continue;
                vec4 f1 = traits(2 * i + 1);
                float len = f1.w - f0.y;
                float fw = 8.0 * (1.0 - 0.55 * s);
                float df = min(min(sdSeg(p, f0.xy, f0.zw), sdSeg(p, f0.zw, f1.xy)), sdSeg(p, f1.xy, f1.zw));
                float fd = df - fw * mix(1.0, 0.1, clamp((p.y - f0.y) / max(len, 1.0), 0.0, 1.0));
                if (fd < d) {
                    d = fd;
                    wb = fw;
                }
            }
        }
        d = max(d, p.y - tip);
        float inner = -d / wb;
        float ring = cover(34.0 - d) * 0.35 + cover(15.0 - d) * 0.4;
        col.rgb += (col.rgb * 0.8 + theme.yellow * 0.1 * col.a) * ring * on;
        col.rgb = min(col.rgb, vec3(col.a));
        vec4 b = over(vec4(0.0), theme.crust, cover(3.5 - d));
        b = over(b, theme.peach, cover(-d));
        b = over(b, theme.yellow, cover(inner - 0.28) * cover(-d));
        b = over(b, core, cover(inner - 0.62) * cover(-d));
        col = b * on + col * (1.0 - b.a * on);
    }
    return col;
}
