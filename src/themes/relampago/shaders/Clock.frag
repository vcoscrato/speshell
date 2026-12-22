// Relâmpago's clock face: a racing tachometer.

float needle(vec2 q, float len, float w) {
    float tail = w * 3.0;
    float t = clamp((q.y + tail) / (len + tail), 0.0, 1.0);
    float halfWidth = mix(w, w * 0.22, t);
    return max(abs(q.x) - halfWidth, max(-q.y - tail, q.y - len));
}

vec4 draw() {
    vec2 p = local;
    float R = min(u.rect.z, u.rect.w) * 0.5 - 1.5;
    float r = length(p);
    float turn = turnOf(p);
    vec4 o = vec4(0.0);
    // ── The bezel and the asphalt dial ──
    float dialR = R * 0.9;
    vec3 bezel = mix(theme.surface2, theme.crust, band(dot(normalize(p + 1e-4), vec2(0.6, 0.8)), 0.0) * 0.5);
    o = over(o, bezel, cover(R - r));
    o = over(o, theme.crust, cover(1.2 - abs(r - dialR)));
    float grain = hash(floor(p / 1.5));
    vec3 asphalt = mix(theme.base, theme.crust, 0.35 * band(r, dialR * 0.6));
    asphalt = mix(asphalt, mix(asphalt, theme.overlay0, 0.22), step(0.965, grain));
    o = over(o, asphalt, cover(dialR - 0.6 - r));
    // ── The redline, fifty to sixty ──
    float red = step(50.0 / 60.0, turn) * cover(R * 0.07 - abs(r - dialR * 0.93));
    o = over(o, theme.accent, 0.85 * red);
    // ── Ticks: a minute each, bold at the hours, longest at the quarters ──
    float minute = floor(turn * 60.0 + 0.5);
    float isHour = step(mod(minute, 5.0), 0.5);
    float isQuarter = step(mod(minute, 15.0), 0.5);
    vec2 tq = handFrame(p, minute / 60.0);
    float tickLen = mix(mix(R * 0.05, R * 0.11, isHour), R * 0.16, isQuarter);
    float tickW = mix(R * 0.007, mix(R * 0.018, R * 0.026, isQuarter), isHour);
    float outer = dialR * 0.97;
    float tick = max(abs(tq.x) - tickW, abs(tq.y - (outer - tickLen * 0.5)) - tickLen * 0.5);
    vec3 tickCol = mix(theme.overlay0, theme.text, isHour);
    o = over(o, tickCol, cover(-tick));
    // ── The bolt: struck from the cap to the second's tick, crackling till the next ──
    if (u.ticking) {
        vec2 bq = handFrame(p, u.second);
        vec2 q = vec2(bq.y, bq.x);
        float flicker = floor(time * 18.0);
        float seed = u.second_index * 7.0 + flicker * 0.37;
        float len = dialR * 0.83;
        float d = boltDist(q - vec2(R * 0.08, 0.0), R * 0.075, R * 0.03, seed);
        d = max(d, max(R * 0.08 - q.x, q.x - len));
        float strength = 0.75 + 0.25 * hash(vec2(flicker, 3.0));
        o = over(o, theme.peach, 0.35 * strength * cover(R * 0.03 - d));
        o = over(o, theme.yellow, strength * cover(R * 0.016 - d));
        o = over(o, core, cover(R * 0.006 - d));
        float spark = length(p - at(u.second, len));
        o = over(o, theme.yellow, 0.5 * cover(R * 0.04 - spark));
        o = over(o, core, cover(R * 0.018 - spark));
    }
    // ── Needles, their shadows first ──
    vec2 hq = handFrame(p, u.hour);
    float h = needle(hq, dialR * 0.52, R * 0.045);
    vec2 mq = handFrame(p, u.minute);
    float m = needle(mq, dialR * 0.84, R * 0.035);
    float shadow = min(needle(handFrame(p - vec2(2.0, 3.0), u.hour), dialR * 0.52, R * 0.045),
                       needle(handFrame(p - vec2(2.0, 3.0), u.minute), dialR * 0.84, R * 0.035));
    o = over(o, theme.crust, 0.6 * cover(-shadow));
    vec3 hourCol = mix(theme.text, mix(theme.text, theme.overlay0, 0.45), step(0.0, hq.x));
    o = over(o, theme.crust, cover(1.2 - h));
    o = over(o, hourCol, cover(-h));
    vec3 minuteCol = mix(theme.accent, mix(theme.accent, theme.crust, 0.35), step(0.0, mq.x));
    o = over(o, theme.crust, cover(1.2 - m));
    o = over(o, minuteCol, cover(-m));
    // ── The checkered cap ──
    float capR = R * 0.1;
    vec2 cq = rot(p, 0.785) / (capR * 0.42);
    float checker = mod(floor(cq.x) + floor(cq.y), 2.0);
    vec3 cap = mix(theme.crust, theme.text, checker);
    o = over(o, theme.crust, cover(capR + 1.6 - r));
    o = over(o, theme.surface2, cover(capR + 0.4 - r));
    o = over(o, cap, cover(capR - 1.2 - r));
    return o;
}
