// The launcher's piped shell border, cherries and piping bag.
#define STEM mix(theme.green, mix(theme.peach, theme.base, 0.45), 0.55)

const float OFF = 4.0;
const float SHELL = 6.5;
const float CHERRY = 8.5;

vec2 rrNormal(vec2 q, vec2 h, float r) {
    vec2 e = vec2(0.5, 0.0);
    return normalize(vec2(sdRoundRect(q + e.xy, h, r) - sdRoundRect(q - e.xy, h, r),
                          sdRoundRect(q + e.yx, h, r) - sdRoundRect(q - e.yx, h, r)) + 1e-5);
}

vec4 cherry(vec4 o, vec2 q, vec4 ch, vec2 light) {
    float k = ch.w;
    if (k <= 0.0 || length(q - ch.xy) > 40.0)
        return o;
    float fall = min(1.0, k / 0.7);
    float land = max(0.0, (k - 0.7) / 0.3);
    float z = 1.0 - fall * fall + 0.2 * sin(PI * land) * (1.0 - land);
    float own = hash(vec2(ch.z * 3.7, 4.2));
    float R = CHERRY * mix(0.86, 1.12, own) * (1.0 + 0.8 * z);
    float fade = smoothstep(0.0, 0.25, k);
    vec2 n = vec2(cos(ch.z), sin(ch.z));
    vec2 t = vec2(-n.y, n.x) * (own > 0.5 ? 1.0 : -1.0);
    vec2 sc = ch.xy - light * (1.5 + 16.0 * z);
    float soft = 1.0 + 5.0 * z;
    o = over(o, frost_shade * 0.4, 0.5 * (1.0 - 0.6 * z) * fade * (1.0 - smoothstep(-soft, soft, length(q - sc) - R)));
    vec2 pd = (q - ch.xy) / R;
    float l = length(pd);
    vec3 N = vec3(pd, sqrt(max(0.0, 1.0 - l * l)));
    float diff = max(0.0, dot(N, normalize(vec3(light, 1.1))));
    vec3 col = mix(berry_deep, berry, smoothstep(0.05, 0.8, diff));
    col = mix(col, berry_light, 0.55 * smoothstep(0.85, 1.0, diff));
    col = mix(col, theme.accent, 0.35 * smoothstep(0.6, 1.0, l) * smoothstep(0.0, 0.6, dot(pd, -light) / max(l, 1e-3)));
    vec2 dimple = n * 0.25;
    col = mix(col, berry_deep, 0.55 * (1.0 - smoothstep(0.0, 0.32, length(pd - dimple))));
    vec2 hp = pd - light * 0.42;
    float spec = 1.0 - length(vec2(dot(hp, light) / 0.11, dot(hp, vec2(-light.y, light.x)) / 0.2));
    col = mix(col, sheen, clamp(spec * R * 0.25, 0.0, 1.0));
    o = over(o, col, fade * cover(R - length(q - ch.xy)));
    float s = R / CHERRY;
    vec2 a = ch.xy + n * R * 0.25;
    vec2 m = a + n * R * 1.3;
    vec2 e = a + n * R * mix(1.8, 2.3, fract(own * 7.0)) + t * R * mix(0.5, 1.0, fract(own * 13.0));
    float d = 1e3;
    vec2 prev = a;
    for (int j = 1; j <= 4; j++) {
        float f = float(j) / 4.0;
        vec2 b = mix(mix(a, m, f), mix(m, e, f), f);
        d = min(d, sdSeg(q, prev, b));
        prev = b;
    }
    o = over(o, STEM * 0.55, fade * cover(1.3 * s - d));
    o = over(o, STEM, fade * cover(0.65 * s - d));
    return o;
}

vec4 draw() {
    vec2 p = pos;
    vec2 h = panel.zw * 0.5;
    vec2 c = panel.xy + h;
    vec2 q = p - c;
    float dr = sdRoundRect(q, h, radius);
    vec2 nrm = rrNormal(q, h, radius);
    vec2 light = normalize(vec2(-0.5, -0.85));
    // The bites cost the most, and only the border and the cherries are bitten.
    float alive = 1.0;
    if (dr > -23.0 && dr < 53.0)
        alive = cover(nearestBite(p));
    vec4 o = vec4(0.0);
    // ── The shell border, piped round to the bag ──
    float perim = rrPerimeter(h, radius);
    float v = dr - OFF;
    if (abs(v) < SHELL + 3.0 && u.pipe > 0.0) {
        float s = rrArc(q, h, radius);
        float n = floor(perim / 16.0 + 0.5);
        float P = perim / n;
        float f = fract(s / P);
        float idx = mod(floor(s / P), n);
        float w = SHELL * mix(0.88, 1.1, hash(vec2(idx, 3.1)))
                * (0.3 + 0.7 * sin(PI * pow(f, mix(0.52, 0.74, hash(vec2(idx, 5.7))))));
        float head = u.pipe * perim;
        float d = abs(v) - w;
        if (u.pipe < 1.0)
            d = max(d, s - head);
        float lit = dot(nrm, light);
        float x = v / max(w, 0.5) * sign(lit + 0.3);
        vec3 bc = mix(theme.accent, frost_shade, band(-x, 0.3));
        bc = mix(bc, frost_light, band(x, 0.4));
        bc = mix(bc, frost_shade * 0.8, band(-x, 0.8) * 0.6);
        float rib = fract(f * 3.0 + v / max(w, 0.5) * 0.45 + 0.2);
        bc = mix(bc, frost_shade, 0.45 * band(rib, 0.72) * (1.0 - band(rib, 0.9)));
        vec4 b = over(vec4(0.0), frost_shade * 0.7, cover(1.0 - d) * 0.75);
        b = over(b, bc, cover(-d));
        o = b * alive + o * (1.0 - b.a * alive);
    }
    // ── The cherries on the border ──
    if (dr > -20.0 && dr < 50.0) {
        vec4 ch = vec4(0.0);
        for (int i = 0; i < 8; i++)
            ch = cherry(ch, q, u.cherries[i], light);
        o = ch * alive + o * (1.0 - ch.a * alive);
    }
    // ── The piping bag at the head of the border, leaning back and out ──
    float bagOn = u.arrive * (1.0 - u.lift);
    if (bagOn > 0.0) {
        float head = u.pipe * perim;
        vec2 hq = rrPoint(head, h, radius);
        vec2 hn = rrNormal(hq, h, radius);
        vec2 tang = normalize(rrPoint(head + 2.0, h, radius) - rrPoint(head - 2.0, h, radius) + 1e-5);
        vec2 ax = normalize(hn * 0.8 - tang * 0.6);
        vec2 tip = c + hq + hn * (OFF + 3.0) + ax * (160.0 * (1.0 - u.arrive) + 200.0 * u.lift * u.lift);
        vec2 lq = p - tip;
        vec2 perp = vec2(ax.y, -ax.x);
        perp *= dot(perp, light) > 0.0 ? -1.0 : 1.0;
        vec2 bq = vec2(dot(lq, ax), dot(lq, perp));
        if (bq.x > -4.0 && bq.x < 130.0 && abs(bq.y) < 40.0) {
            vec4 b = pipingBag(bq, 82.0, mix(0.8, 0.3, u.pipe), 0.35) * bagOn;
            o = b + o * (1.0 - b.a);
        }
    }
    return o;
}
