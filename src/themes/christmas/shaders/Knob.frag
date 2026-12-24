// Christmas's slider and switch knob: a glass bauble over fairy lights.
#define cap_light mix(gold, theme.text, 0.25)
#define night_col mix(theme.crust, pine_deep, 0.3)
#define rim_col mix(theme.crust, theme.overlay0, 0.4)

const vec3 LIGHT = vec3(-0.55, -0.68, 0.48);
const float TILT = 0.38;

struct Bulb { vec2 at; float a; float l; };

Bulb sliderBulb(float i) {
    float P = u.unit * 0.64;
    if (i < 0.0)
        return Bulb(vec2(u.unit * 0.24, -u.unit * 0.04), 0.0, 0.0);
    float h = hash(vec2(i, 7.1));
    float x = (i + 0.75 + 0.5 * (hash(vec2(i, 3.3)) - 0.5)) * P;
    float y = -u.unit * 0.07 + (hash(vec2(i, 5.9)) - 0.5) * u.unit * 0.06;
    float a = (hash(vec2(i, 1.7)) - 0.5) * 1.7 + (h < 0.24 ? PI : 0.0);
    return Bulb(vec2(x, y), a, u.unit * 0.33 * mix(0.9, 1.1, hash(vec2(i, 9.4))));
}

Bulb switchBulb(float i, vec2 wh) {
    float H = wh.y;
    if (i < 0.0 || i > 3.5)
        return Bulb(vec2(i < 0.0 ? H * 0.27 : wh.x - H * 0.27, H * 0.46), 0.0, 0.0);
    float x = wh.x * (0.25 + 0.168 * i) + (hash(vec2(i, 3.3)) - 0.5) * H * 0.06;
    float a = i == 0.0 ? 0.35 : i == 1.0 ? PI + 0.4 : i == 2.0 ? -0.3 : PI - 0.35;
    return Bulb(vec2(x, H * 0.47), a, H * 0.34);
}

float wireDist(vec2 p, vec2 a, vec2 b, float sag) {
    if (p.x < a.x - 0.5 || p.x > b.x + 0.5)
        return 1e3;
    float f = clamp((p.x - a.x) / max(b.x - a.x, 1e-3), 0.0, 1.0);
    float y = mix(a.y, b.y, f) + sag * 4.0 * f * (1.0 - f);
    float slope = (b.y - a.y + sag * 4.0 * (1.0 - 2.0 * f)) / max(b.x - a.x, 1e-3);
    return abs(p.y - y) / sqrt(1.0 + slope * slope);
}

vec4 pool(vec4 o, vec2 p, Bulb b, vec3 col, float on, float inside) {
    vec2 dir = vec2(-sin(b.a), cos(b.a));
    float r = length(p - b.at - dir * b.l * 0.6);
    float k = on * mix(0.3, 1.0, inside) * (1.0 + 0.35 * u.warm);
    o = over(o, col, cover(b.l * 1.15 - r) * 0.14 * k);
    return over(o, col, cover(b.l * 0.72 - r) * 0.18 * k);
}

vec4 bulb(vec4 o, vec2 p, Bulb b, vec3 col, float on, float fat) {
    vec2 d = p - b.at;
    vec2 dir = vec2(-sin(b.a), cos(b.a));
    float along = dot(d, dir), across = dot(d, vec2(dir.y, -dir.x));
    float l = b.l;
    float sock = sdRoundRect(vec2(across, along - l * 0.15), vec2(l * 0.13, l * 0.15) * (1.0 - 0.3 * fat), l * 0.05);
    float t = clamp((along - l * 0.62) / (l * 0.4), -1.0, 1.0);
    float w = l * mix(0.3, 0.38, fat) * (1.0 - 0.38 * max(t, 0.0) * max(t, 0.0));
    float e = length(vec2(across / w, (along - l * 0.62) / (l * 0.4)));
    float g = (e - 1.0) * w;
    vec3 dark = mix(col, night_col, 0.72);
    vec3 glass = mix(dark, mix(col, theme.text, 0.15), on);
    glass = mix(glass, mix(col, theme.text, 0.65), on * band(-e, -0.5));
    vec2 gl = vec2(across + w * 0.35, along - l * 0.5);
    glass = mix(glass, mix(theme.text, dark, 0.5 * (1.0 - on)), cover(l * 0.07 + 0.25 - length(gl)) * 0.85);
    o = over(o, mix(pine, night_col, 0.25), cover(-sock));
    return over(o, glass, cover(-g));
}

float kindled(float i) {
    float t = u.kindle - (0.04 + 0.46 * hash(vec2(i, 2.2)));
    return t < 0.0 ? 0.0 : t < 0.07 ? 1.0 : t < 0.15 ? 0.25 : 1.0;
}


// A sprig of fir as the wreath clock has them, lying along the track.
vec2 sprig(vec2 q, float L, float W) {
    float s = clamp(q.y / L, 0.0, 1.0);
    float w = W * sin(PI * pow(s, 0.75)) * (1.0 - s * 0.3);
    float teeth = fract((q.y - abs(q.x) * 1.7) / (u.unit * 0.085));
    return vec2(min(w * (1.0 - 0.55 * teeth) - abs(q.x), min(q.y, L - q.y)), teeth);
}

vec4 garland(vec4 o, vec2 q, float len, float layer, float gap, vec3 shade, vec3 lit, vec3 deep) {
    float k = floor(q.x / gap);
    for (int j = -3; j <= 1; j++) {
        float i = k + float(j);
        float h1 = hash(vec2(i, layer + 1.0)), h2 = hash(vec2(i, layer + 7.0)), h3 = hash(vec2(i, layer + 13.0));
        vec2 base = vec2((i + 0.6 * h1) * gap, (h2 - 0.5) * u.unit * 0.2);
        float L = u.unit * mix(0.95, 1.3, h3), W = L * mix(0.125, 0.155, h1);
        if (base.x < -u.unit * 0.1 || base.x + L > len + u.unit * 0.7)
            continue;
        float a = (h3 - 0.5) * 0.5 + (h2 - 0.5) * 0.62;
        vec2 dir = vec2(cos(a), sin(a)), acr = vec2(-dir.y, dir.x), rel = q - base;
        vec2 f = vec2(dot(rel, acr), dot(rel, dir));
        vec2 sd = sprig(f, L, W);
        vec3 c = mix(shade, lit, step(0.0, -dot(acr * sign(f.x), vec2(0.6, 0.8))));
        c = mix(c, deep, 0.5 * (1.0 - band(sd.y, 0.16)));
        c = mix(c, deep, 0.6 * (1.0 - band(abs(f.x), 0.35)));
        o = over(o, theme.crust, 0.35 * cover(sd.x + 0.9));
        o = over(o, c, cover(sd.x));
    }
    return o;
}

float starDist(vec2 q, float r) {
    float a = abs(mod(atan(q.x, q.y) + PI / 5.0, TAU / 5.0) - PI / 5.0);
    vec2 f = length(q) * vec2(sin(a), cos(a));
    vec2 tip = vec2(0.0, r);
    vec2 notch = 0.5 * r * vec2(sin(PI / 5.0), cos(PI / 5.0));
    vec2 e = notch - tip;
    return -sdSeg(f, tip, notch) * sign(e.x * (f.y - tip.y) - e.y * (f.x - tip.x));
}

// The gilt star from the clock's minute hand and the top of the tree, rolling along.
vec4 bauble(vec4 o, vec2 p) {
    float R = u.size * (u.body.z > 0.0 ? 0.62 : 0.68);
    vec2 q = rot(p, -u.turn) * vec2(1.0, -1.0);
    float on = u.body.z > 0.0 ? u.lit : 1.0;
    if (u.warm > 0.0) {
        o = over(o, glow, cover(R * 1.75 - length(p)) * 0.1 * u.warm);
        o = over(o, glow, cover(R * 1.35 - length(p)) * 0.16 * u.warm);
    }
    float d = starDist(q, R);
    float a = mod(atan(q.x, q.y) + PI / 5.0, TAU / 5.0) - PI / 5.0;
    float ridge = atan(q.x, q.y) - a;
    float face = ridge + (a > 0.0 ? 1.0 : -1.0) * PI * 0.5;
    vec2 n = rot(vec2(sin(face), -cos(face)), u.turn);
    vec3 bright = mix(mix(gold, theme.text, 0.3), pine_deep, 0.45 * (1.0 - on));
    vec3 dull = mix(mix(gold, theme.peach, 0.35), theme.crust, 0.34 + 0.25 * (1.0 - on));
    vec3 c = mix(dull, bright, step(0.0, dot(n, vec2(-0.6, -0.8))));
    o = over(o, mix(theme.crust, pine_deep, 0.35), cover(d + max(1.1, R * 0.13)));
    return over(o, c, cover(d));
}

vec4 draw() {
    vec2 p = pos - u.center;
    vec4 o = vec4(0.0);
    if (u.body.z <= 0.0) {
        // ── A slider: a fir garland from the track's start, strung with small lights ──
        float xs = p.x + u.back;
        float hb = u.unit * 0.23;
        float rib = sdRoundRect(vec2(p.x + u.back * 0.5, p.y), vec2(u.back * 0.5 + 0.5, hb), hb);
        if (xs > -u.unit * 0.6 && p.x < u.unit * 0.4 && abs(p.y) < u.unit) {
            vec2 ps = vec2(xs, p.y);
            if (p.x < 0.0)
                o = over(o, mix(pine_deep, theme.crust, 0.3), cover(-rib));
            vec3 mid = mix(pine, pine_light, 0.45);
            o = garland(o, ps, u.back, 0.0, u.unit * 0.34, pine_deep, pine, theme.crust);
            o = garland(o, ps + vec2(3.0, 0.0), u.back, 4.0, u.unit * 0.3, pine_deep, pine, theme.crust);
            o = garland(o, ps, u.back, 1.0, u.unit * 0.3, pine, mid, pine_deep);
            o = garland(o, ps, u.back, 2.0, u.unit * 0.5, mix(pine, mid, 0.5), pine_light, pine);
            float P = u.unit * 1.05;
            float i0 = floor(xs / P);
            for (int j = -1; j <= 1; j++) {
                float i = i0 + float(j);
                vec2 at = vec2((i + 0.6) * P, (mod(i, 2.0) - 0.5) * u.unit * 0.2 + (hash(vec2(i, 5.9)) - 0.5) * u.unit * 0.08);
                if (i < 0.0 || at.x > u.back - u.unit * 0.45)
                    continue;
                vec3 c = bulbColor(i);
                float r = length(ps - at), b = u.unit * 0.135;
                o = over(o, c, cover(b * 3.0 - r) * (0.13 + 0.08 * u.warm));
                o = over(o, theme.crust, cover(b + 0.9 - r) * 0.55);
                o = over(o, mix(c, theme.text, 0.12), cover(b - r));
                o = over(o, mix(c, theme.text, 0.75), cover(b * 0.42 - length(ps - at + b * 0.3)));
            }
        }
    } else {
        // ── A switch: a dark capsule strung with four bulbs ──
        vec2 wh = u.body.zw;
        vec2 s = pos - u.body.xy;
        float H = wh.y;
        float cap = sdRoundRect(s - wh * 0.5, wh * 0.5 + 0.5, H * 0.5 + 0.5);
        o = over(o, rim_col, cover(-cap));
        o = over(o, night_col, cover(-cap - max(0.8, H * 0.05)));
        float inside = cover(-cap - 1.0);
        for (int j = 0; j < 4; j++) {
            float i = float(j);
            o = pool(o, s, switchBulb(i, wh), bulbColor(i + 1.0), u.lit * kindled(i) * 1.4, inside);
        }
        float wd = 1e3;
        for (int j = -1; j < 4; j++) {
            float i = float(j);
            wd = min(wd, wireDist(s, switchBulb(i, wh).at, switchBulb(i + 1.0, wh).at, H * (0.05 + 0.03 * mod(i + 2.0, 2.0))));
        }
        o = over(o, pine, cover(max(0.45, H * 0.035) - wd));
        for (int j = 0; j < 2; j++)
            o = over(o, mix(pine, night_col, 0.3), cover(H * 0.07 + 0.3 - length(s - switchBulb(float(j) * 5.0 - 1.0, wh).at)));
        for (int j = 0; j < 4; j++) {
            float i = float(j);
            o = bulb(o, s, switchBulb(i, wh), bulbColor(i + 1.0), u.lit * kindled(i), 1.0);
        }
    }
    return bauble(o, p);
}
