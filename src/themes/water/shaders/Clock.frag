// Water's clock face: a sunlit pool with hour drops, expanding second rings and current hands.

float drop(vec2 q, float r) {
    float tip = r * 1.9;
    float rise = clamp(q.y / tip, 0.0, 1.0);
    float body = mix(length(q) - r, abs(q.x) / (1.0 - rise) - r, step(0.0, q.y));
    return max(body, q.y - tip);
}

vec2 current(vec2 q, float len, float w) {
    float y = clamp(q.y, 0.0, len);
    float halfWidth = w * mix(1.0, 0.55, y / len);
    float d = length(vec2(q.x, q.y - y)) - halfWidth;
    return vec2(d, q.x / halfWidth);
}

vec4 draw() {
    vec2 p = local;
    float R = u.rect.z * 0.5 - 1.5;
    float r = length(p);
    float turn = turnOf(p);
    vec4 o = vec4(0.0);
    // By day the pool is ice: a pale face with navy hands, so it reads against a pale panel.
    bool day = dot(theme.base, vec3(0.3, 0.59, 0.11)) > 0.5;
    vec3 navy = mix(theme.accent, theme.crust, 0.66), ice = mix(theme.base, vec3(1.0), 0.72);
    // ── The pool: shallows at the rim, deep at the middle ──
    vec3 water = mix(theme.crust, deep, 0.3);
    water = mix(water, mix(theme.crust, deep, 0.45), band(r, R * 0.42));
    water = mix(water, mix(theme.crust, deep, 0.62), band(r, R * 0.68));
    water = mix(water, mix(theme.crust, mid, 0.7), band(r, R * 0.9));
    if (day) {
        water = ice;
        water = mix(water, mix(ice, theme.sky, 0.10), band(r, R * 0.42));
        water = mix(water, mix(ice, theme.sky, 0.22), band(r, R * 0.68));
    }
    float tm = time;
    vec2 warp = vec2(vnoise(p / (R * 0.5) + vec2(tm * 0.12, 0.0)), vnoise(p / (R * 0.5) + vec2(4.0, -tm * 0.1))) - 0.5;
    vec2 cq = p + R * 0.05 * vec2(sin(p.y / (R * 0.17) + tm * 0.7), cos(p.x / (R * 0.15) - tm * 0.6)) + warp * R * 0.25;
    cq += (vec2(vnoise(cq / (R * 0.15) + tm * 0.2), vnoise(cq / (R * 0.15) + 17.0 - tm * 0.2)) - 0.5) * R * 0.05;
    vec2 c1 = voronoiGaps(cq + vec2(tm * 3.0, -tm * 2.0), R * 0.26);
    vec2 c2 = voronoiGaps(rot(cq, 1.1) - vec2(tm * 2.0, tm * 2.6) + 50.0, R * 0.19);
    float px = max(R / 100.0, 0.7);
    float on1 = mix(0.25, 1.0, smoothstep(0.3, 0.7, vnoise(cq / (R * 0.22) + 3.0 + tm * 0.05)));
    float on2 = smoothstep(0.4, 0.75, vnoise(cq / (R * 0.18) - 7.0 - tm * 0.04));
    float shallows = 0.35 + 0.65 * smoothstep(R * 0.15, R * 0.9, r);
    float near1 = 1.0 + 1.4 * (1.0 - smoothstep(0.0, 12.0 * px, c1.y));
    float near2 = 1.0 + 1.2 * (1.0 - smoothstep(0.0, 9.0 * px, c2.y));
    float glow = cover(2.4 * px * near1 - c1.x) * on1 * 0.1;
    float line = max(cover(0.8 * px * near1 - c1.x) * on1 * 0.3, cover(0.6 * px * near2 - c2.x) * on2 * 0.17);
    float knot = cover(1.6 * px - c1.y) * on1 * 0.42;
    water = mix(water, day ? theme.accent : theme.sky, max(max(glow, line), knot) * shallows * (day ? 0.75 : 1.0));
    o = over(o, water, cover(R - r));
    if (day) {
        o = over(o, theme.accent, cover(R * 0.040 - abs(r - R + R * 0.040)));
        o = over(o, navy, cover(R * 0.012 - abs(r - R + R * 0.012)));
    } else {
        o = over(o, theme.sky, 0.35 * cover(R * 0.035 - abs(r - R + R * 0.035)));
        o = over(o, theme.surface2, cover(1.4 - abs(r - R + 0.7)));
    }
    // ── Drops at the hours ──
    float k = floor(turn * 12.0 + 0.5);
    float quarter = step(mod(k, 3.0), 0.5);
    vec2 mq = handFrame(p - at(k / 12.0, R * 0.85), k / 12.0);
    float dr = drop(vec2(mq.x, -mq.y), mix(R * 0.028, R * 0.042, quarter) * (day ? 1.12 : 1.0));
    o = over(o, theme.crust, day ? 0.0 : 0.6 * cover(1.4 - dr));
    vec3 dropCol = mix(theme.sky, foam, 0.6 * band(-mq.x - mq.y * 0.4, R * 0.012));
    vec3 dayDrop = mix(quarter > 0.5 ? navy : theme.accent, theme.sky, 0.45 * band(-mq.x - mq.y * 0.4, R * 0.012));
    o = over(o, day ? dayDrop : mix(theme.teal, dropCol, 0.4 + 0.6 * quarter), cover(-dr));
    // ── The second's drop and the rings it leaves ──
    float rS = R * 0.71;
    if (u.ticking) {
        float dot60 = length(p - at(floor(turn * 60.0 + 0.5) / 60.0, rS));
        o = over(o, theme.sky, 0.3 * cover(1.0 - dot60));
        vec2 landed = at(u.second, rS);
        float d = length(p - landed);
        for (int i = 0; i < 3; i++) {
            float age = u.since_tick + float(i);
            float ringR = age * R * 0.2;
            float fade = clamp(1.0 - age / 2.6, 0.0, 1.0);
            vec2 from = at(u.second - float(i) / 60.0, rS);
            float ring = abs(length(p - from) - ringR);
            o = over(o, day ? theme.accent : foam, fade * fade * 0.55 * cover(1.1 - ring) * cover(R - r));
        }
        float splash = clamp(1.0 - u.since_tick / 0.3, 0.0, 1.0);
        o = over(o, theme.sky, cover(R * (0.03 + 0.03 * splash) - d) * 0.5);
        o = over(o, day ? theme.accent : foam, cover(R * 0.024 - d));
    }
    // ── Hands: glassy currents, lit along one side ──
    vec2 hq = handFrame(p, u.hour);
    vec2 h = current(hq, R * 0.48, R * (day ? 0.066 : 0.055));
    vec2 mq2 = handFrame(p, u.minute);
    vec2 m = current(mq2, R * 0.78, R * (day ? 0.044 : 0.035));
    float shadow = min(current(handFrame(p - vec2(1.5, 3.0), u.hour), R * 0.48, R * 0.055).x,
                       current(handFrame(p - vec2(1.5, 3.0), u.minute), R * 0.78, R * 0.035).x);
    o = over(o, theme.crust, (day ? 0.18 : 0.45) * cover(-shadow));
    vec3 hourCol = mix(theme.teal, foam, band(-h.y, 0.25) * 0.8);
    hourCol = mix(hourCol, deep, band(h.y, 0.55) * 0.5);
    if (day)
        hourCol = mix(navy, theme.accent, band(-h.y, 0.15));
    o = over(o, day ? navy : theme.crust, cover(1.0 - h.x));
    o = over(o, hourCol, cover(-h.x));
    vec3 minuteCol = mix(theme.sky, foam, band(-m.y, 0.25) * 0.85);
    minuteCol = mix(minuteCol, mid, band(m.y, 0.55) * 0.5);
    if (day)
        minuteCol = mix(theme.accent, theme.sky, 0.75 * band(-m.y, 0.15));
    o = over(o, day ? navy : theme.crust, cover(1.0 - m.x));
    o = over(o, minuteCol, cover(-m.x));
    // ── The whirlpool at the center ──
    float hubR = R * 0.085;
    float swirl = sin(atan(p.y, p.x) * 3.0 + log(max(r, 1.0)) * 7.0 - time * 1.6);
    vec3 hub = mix(deep, theme.sky, band(swirl, 0.35));
    hub = mix(hub, theme.crust, 1.0 - band(r, hubR * 0.35));
    if (day)
        hub = mix(navy, theme.sky, band(swirl, 0.35));
    o = over(o, day ? navy : foam, cover(hubR + 1.6 - r));
    o = over(o, hub, cover(hubR - r));
    return o;
}
