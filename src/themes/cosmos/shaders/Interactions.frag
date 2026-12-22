vec4 mote(vec2 p, float R) {
    float twinkle = 0.55 + 0.45 * sin(u.age * 30.0 + u.seed * 50.0);
    float r = R * (0.45 + 0.4 * twinkle);
    vec3 col = mix(theme.text, theme.accent, step(0.6, u.seed) * 0.6);
    return vec4(col, 1.0) * cover(r - length(p)) * (1.0 - u.age) * (0.5 + 0.5 * twinkle);
}

vec4 glint(vec2 p, float R) {
    float k = sin(PI * pow(u.age, 0.6));
    float c = cos(u.seed * 3.0 + u.age), s = sin(u.seed * 3.0 + u.age);
    vec2 q = mat2(c, s, -s, c) * p;
    vec2 a = abs(q);
    float len = R * k;
    float ray = max(cover(1.1 - a.y * (1.0 + 3.0 * a.x / max(len, 1.0))) * step(a.x, len),
                    cover(1.1 - a.x * (1.0 + 3.0 * a.y / max(len, 1.0))) * step(a.y, len));
    float core = cover(R * 0.18 * k + 0.6 - length(p));
    vec4 o = over(vec4(0.0), theme.accent, ray * k);
    o = over(o, hot, max(core, ray * step(length(q), len * 0.45)) * k);
    o = over(o, theme.accent, cover(R * 0.5 * k - length(p)) * 0.18 * k);
    return o;
}

vec4 star(vec4 o, vec2 p, float r, float b, float rays) {
    vec2 a = abs(p);
    float ray = rays * max(cover(0.7 - a.y * (1.0 + 2.5 * a.x / r)) * step(a.x, r * 3.2),
                           cover(0.7 - a.x * (1.0 + 2.5 * a.y / r)) * step(a.y, r * 3.2));
    o = over(o, theme.pink, cover(r * 2.6 - length(p)) * 0.16 * b);
    o = over(o, theme.accent, ray * b);
    return over(o, hot, cover(r - length(p)) * b);
}

float offControl(vec2 p) {
    if (u.keep_off.z <= 0.0)
        return 1e3;
    vec2 h = u.keep_off.zw * 0.5;
    vec2 d = abs(p - u.keep_off.xy - h) - h;
    return length(max(d, 0.0)) + min(max(d.x, d.y), 0.0);
}

vec4 constellation(vec2 p, float R) {
    vec2 pos[6];
    pos[0] = vec2(0.0);
    vec2 ac = u.keep_off.xy + u.keep_off.zw * 0.5;
    float a = u.seed * TAU;
    if (u.keep_off.z > 0.0 && length(ac) > 2.0)
        a = atan(-ac.y, -ac.x) + (u.seed - 0.5) * 1.4;
    for (int i = 1; i < 6; i++) {
        vec2 from = i == 5 ? pos[2] : pos[i - 1];
        a += (hash(vec2(u.seed, float(i))) - 0.5) * (i == 1 ? 0.8 : 2.6) + (i == 5 ? 1.9 : 0.0);
        float stepLen = R * (0.3 + 0.2 * hash(vec2(float(i), u.seed)));
        vec2 next = from + stepLen * vec2(cos(a), sin(a) * 0.72);
        if (next.y < 4.0 - u.room) {
            a = -a;
            next = from + stepLen * vec2(cos(a), sin(a) * 0.72);
        }
        float inside = offControl(next);
        if (inside < 8.0) {
            vec2 h = u.keep_off.zw * 0.5, o = next - u.keep_off.xy - h;
            vec2 gap = h - abs(o);
            bool up = o.y < 0.0 && u.room < h.y - o.y + 10.0;
            if (gap.x < gap.y || up)
                next.x = u.keep_off.x + h.x + sign(o.x + 1e-3) * (h.x + 8.0 + 6.0 * hash(vec2(float(i), u.seed + 3.0)));
            else
                next.y = u.keep_off.y + h.y + sign(o.y + 1e-3) * (h.y + 8.0 + 6.0 * hash(vec2(float(i), u.seed + 3.0)));
            a = atan(next.y - from.y, next.x - from.x);
        }
        float len = length(next);
        pos[i] = len > R * 0.9 ? next * R * 0.9 / len : next;
    }
    float fade = 1.0 - smoothstep(0.62, 1.0, u.age);
    vec4 o = vec4(0.0);
    for (int i = 1; i < 6; i++) {
        float t0 = 0.04 + float(i) * 0.075;
        float k = clamp((u.age - t0 + 0.075) / 0.075, 0.0, 1.0);
        if (k <= 0.0)
            continue;
        vec2 from = i == 5 ? pos[2] : pos[i - 1];
        vec2 to = mix(from, pos[i], k);
        float d = sdSeg(p, from, to);
        float onIt = 1.0 - 0.75 * (1.0 - smoothstep(-2.0, 2.0, offControl(p)));
        o = over(o, mix(theme.accent, theme.text, 0.4), cover(0.75 - d) * 0.75 * fade * onIt);
    }
    for (int i = 0; i < 6; i++) {
        float t0 = 0.04 + float(i) * 0.075;
        float since = u.age - t0;
        if (since < 0.0)
            continue;
        float h = hash(vec2(u.seed * 7.0, float(i)));
        float flare = 1.0 + 1.2 * exp(-since * 30.0);
        float twinkle = 0.75 + 0.25 * sin(u.age * 38.0 + h * 40.0);
        float r = (1.5 + 1.3 * h) * (i == 0 ? 1.3 : 1.0) * mix(1.0, flare, 0.5);
        float b = min(1.0, fade * twinkle * flare);
        float rays = step(0.55, h) + (i == 0 ? 1.0 : 0.0);
        if (i == 0 && u.keep_off.z > 0.0) {
            b *= 1.0 - 0.7 * smoothstep(0.1, 0.3, since);
            rays = 0.0;
        }
        o = star(o, p - pos[i], r, b, rays);
    }
    return o;
}

vec4 draw() {
    vec2 p = local;
    float R = u.rect.z * 0.5 - 1.0;
    vec4 c = u.kind < 0.5 ? mote(p, R) : u.kind < 1.5 ? glint(p, R) : constellation(p, R);
    return c;
}
