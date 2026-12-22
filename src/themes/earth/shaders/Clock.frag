const vec2 LIGHT = vec2(-0.6, -0.8);

float sdHexagon(vec2 p, float r) {
    const vec3 k = vec3(-0.866025404, 0.5, 0.577350269);
    p = abs(p);
    p -= 2.0 * min(dot(k.xy, p), 0.0) * k.xy;
    p -= vec2(clamp(p.x, -k.z * r, k.z * r), r);
    return length(p) * sign(p.y);
}

vec3 gem(vec2 q, float r) {
    float a = atan(q.y, q.x);
    float facet = floor((a + 3.1415927) / (TAU / 6.0));
    vec2 n = vec2(cos((facet + 0.5) * TAU / 6.0 - 3.1415927), sin((facet + 0.5) * TAU / 6.0 - 3.1415927));
    float lit = dot(n, LIGHT);
    vec3 col = mix(mix(theme.accent, theme.crust, 0.45), theme.accent, band(lit, -0.4));
    col = mix(col, mix(theme.accent, theme.text, 0.45), band(lit, 0.5));
    col = mix(col, mix(theme.accent, theme.text, 0.2), 1.0 - band(length(q), r * 0.42));
    return col;
}

vec2 obelisk(vec2 q, float len, float w) {
    float y = clamp(q.y, -w, len);
    float halfWidth = q.y < 0.0 ? w : w * (1.0 - 0.75 * y / len);
    float d = max(abs(q.x) - halfWidth, max(-q.y - w, q.y - len));
    d = max(d, (abs(q.x) * 1.6 + q.y) - len);
    return vec2(d, sign(q.x));
}

vec4 draw() {
    vec2 p = local;
    float R = min(u.rect.z, u.rect.w) * 0.5 - 1.5;
    float r = length(p);
    float turn = turnOf(p);
    vec4 o = vec4(0.0);
    // ── The stone: strata bending across the disc, a few cracks through them ──
    vec2 sq = rot(p / R, -0.35);
    float strata = sq.y * 6.5 + 0.7 * sin(sq.x * 2.2 + 1.0) + 0.5 * fbm(p / R * 2.6);
    strata += 0.35 * sin(strata * 1.7);
    float layer = fract(strata);
    float which = floor(strata);
    vec3 stone = mix(theme.surface0, theme.surface2, 0.2 + 0.55 * hash(vec2(which, 3.0)));
    stone = mix(stone, theme.peach, 0.08 * step(0.6, hash(vec2(which, 7.0))));
    stone = mix(stone, mix(stone, theme.subtext1, 0.16), 1.0 - band(layer, 0.07));
    float crack = voronoiEdge(p + vec2(31.0, -12.0), R * 0.45, 1.0);
    float seam = (1.0 - smoothstep(0.0, 0.9, crack)) * smoothstep(0.55, 0.65, fbm(p / R * 2.0 + 9.0));
    stone = mix(stone, theme.crust, seam * 0.8);
    o = over(o, stone, cover(R - r));
    // ── The rim: a bevel, lit on the side toward the light ──
    float rimW = R * 0.07;
    float lit = dot(normalize(p + 1e-4), LIGHT);
    vec3 rim = mix(theme.overlay0, theme.subtext1, band(lit, 0.35) * 0.5);
    rim = mix(rim, mix(theme.overlay0, theme.crust, 0.55), band(-lit, 0.35));
    o = over(o, rim, cover(R - r) * cover(r - (R - rimW)));
    o = over(o, theme.crust, cover(1.2 - abs(r - (R - rimW))));
    o = over(o, theme.crust, cover(1.2 - abs(r - R + 0.6)));
    // ── The groove and its pebble ──
    float rS = R * 0.72;
    float gw = R * 0.03;
    float inGroove = cover(gw - abs(r - rS));
    float side = (r - rS) / gw * lit;
    vec3 groove = mix(mix(theme.surface0, theme.crust, 0.35), mix(theme.surface0, theme.subtext1, 0.18), band(side, 0.1));
    o = over(o, groove, inGroove * 0.85);
    if (u.ticking) {
        vec2 c = at(u.second, rS);
        float pr = max(gw * 1.7, 2.6);
        float d = length(p - c) - pr;
        o = over(o, theme.crust, 0.5 * cover(-(length(p - c - vec2(1.0, 1.5)) - pr)));
        o = over(o, theme.crust, cover(1.2 - d));
        float shade = dot(normalize(p - c + 1e-4), LIGHT);
        vec3 pebble = theme.yellow;
        pebble = mix(pebble, mix(theme.yellow, theme.text, 0.55), band(shade, 0.45));
        pebble = mix(pebble, mix(theme.yellow, theme.crust, 0.45), band(-shade, 0.2));
        o = over(o, pebble, cover(-d));
    }
    // ── Jade at the hours ──
    float k = floor(turn * 12.0 + 0.5);
    float quarter = step(mod(k, 3.0), 0.5);
    vec2 g = p - at(k / 12.0, R * 0.85);
    float gr = mix(R * 0.03, R * 0.052, quarter);
    float hex = sdHexagon(rot(g, k / 12.0 * TAU), gr);
    float diamond = (abs(g.x) + abs(g.y)) * 0.75 - gr * 0.72;
    float gd = mix(diamond, hex, quarter);
    o = over(o, theme.crust, cover(1.6 - gd));
    o = over(o, gem(g, gr), cover(-gd));
    // ── Hands: stone obelisks, their shadows first ──
    vec2 hq = handFrame(p, u.hour);
    float hourLen = R * 0.5, hourW = R * 0.1;
    float minuteLen = R * 0.8, minuteW = R * 0.058;
    vec2 h = obelisk(hq, hourLen, hourW);
    vec2 mq = handFrame(p, u.minute);
    vec2 m = obelisk(mq, minuteLen, minuteW);
    vec2 sh = p - vec2(1.0, 1.5) * max(1.5, R * 0.03);
    float shadow = min(obelisk(handFrame(sh, u.hour), hourLen, hourW).x,
                       obelisk(handFrame(sh, u.minute), minuteLen, minuteW).x);
    o = over(o, theme.crust, 0.65 * cover(-shadow + 1.0));
    float hLit = h.y * dot(at(u.hour + 0.25, 1.0), LIGHT);
    float mLit = m.y * dot(at(u.minute + 0.25, 1.0), LIGHT);
    vec3 hourCol = mix(mix(theme.subtext1, theme.overlay0, 0.45), mix(theme.subtext1, theme.text, 0.4), step(0.0, hLit));
    vec3 minuteCol = mix(mix(theme.accent, theme.crust, 0.22), mix(theme.accent, theme.text, 0.4), step(0.0, mLit));
    o = over(o, theme.crust, cover(1.5 - h.x));
    o = over(o, hourCol, cover(-h.x));
    o = over(o, theme.crust, cover(1.5 - m.x));
    o = over(o, minuteCol, cover(-m.x));
    // ── The jade boss ──
    float boss = r - R * 0.08;
    o = over(o, theme.crust, cover(1.4 - boss));
    o = over(o, gem(p, R * 0.08), cover(-boss));
    return o;
}
