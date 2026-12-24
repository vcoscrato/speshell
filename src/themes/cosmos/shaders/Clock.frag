// Cosmos's clock face: an orrery seen from above.

float sparkle(vec2 q, float r) {
    vec2 a = pow(abs(q) / r + 1e-4, vec2(2.0 / 3.0));
    return (1.0 - (a.x + a.y)) * r * 0.6;
}

vec4 planet(vec4 o, vec2 p, vec2 c, float r, vec3 body, vec3 bands, float spin) {
    vec2 q = p - c;
    float d = length(q) - r;
    vec2 b = rot(q, spin);
    float stripes = sin(b.y / r * 4.5 + 1.4 * sin(b.x / r * 2.2 + spin));
    vec3 col = mix(body, bands, band(stripes, 0.3));
    vec2 toSun = -normalize(c);
    float lit = dot(q / r, toSun);
    col = mix(col, theme.text, 0.32 * band(lit, 0.55));
    col = mix(col, theme.crust, 0.62 * band(-lit, 0.1));
    o = over(o, theme.crust, cover(-d + 1.0));
    return over(o, col, cover(-d - 0.6));
}

vec4 draw() {
    vec2 p = local;
    float R = u.rect.z * 0.5 - 1.5;
    float r = length(p);
    vec4 o = vec4(0.0);
    // ── The dial: space, darker to the rim, warmed by the sun's light at the middle ──
    vec3 sky = mix(theme.mantle, theme.crust, band(r, R * 0.62) * 0.55);
    sky = mix(sky, mix(theme.mantle, theme.accent, 0.08), 1.0 - band(r, R * 0.27));
    vec2 n = rot(p / R, 0.65);
    float dy = (n.y + 0.18 * sin(n.x * 2.3)) / 0.24;
    float lane = exp(-dy * dy);
    float cloud = fbm(p / R * 3.1 + 7.0) * lane;
    sky = mix(sky, theme.pink, 0.13 * band(cloud, 0.3));
    sky = mix(sky, theme.pink, 0.12 * band(cloud, 0.46));
    o = over(o, sky, cover(R - r));
    vec2 cell = floor(p / 11.0);
    float h = hash(cell);
    vec2 star = (cell + 0.2 + 0.6 * vec2(h, hash(cell + 3.1))) * 11.0;
    float twinkle = 0.55 + 0.45 * sin(time * (1.0 + 2.0 * h) + h * 40.0);
    float dust = step(0.72, h) * cover(0.9 - length(p - star)) * twinkle * (1.0 - band(r, R - 3.0));
    o = over(o, theme.text, dust * 0.55);
    // ── Orbits: the hour's, the minute's, and the comet's, a minute dot each on the last ──
    float rH = R * 0.36, rM = R * 0.62, rS = R * 0.83;
    float orbits = min(min(abs(r - rH), abs(r - rM)), abs(r - rS));
    o = over(o, theme.subtext0, 0.22 * cover(0.6 - orbits));
    float minuteDot = length(p - at(floor(turnOf(p) * 60.0 + 0.5) / 60.0, rS));
    o = over(o, theme.subtext0, 0.45 * cover(1.1 - minuteDot));
    // ── Hour stars ──
    float k = floor(turnOf(p) * 12.0 + 0.5);
    bool quarter = mod(k, 3.0) < 0.5;
    vec2 mark = at(k / 12.0, R * 0.92);
    float size = quarter ? R * 0.075 : R * 0.045;
    float s = sparkle(p - mark, size);
    o = over(o, theme.crust, cover(s + 0.8));
    o = over(o, quarter ? theme.text : theme.subtext0, cover(s));
    // ── The comet: a head on the outer orbit and a tail back along it ──
    if (u.ticking) {
        vec2 head = at(u.second, rS);
        float behind = fract(u.second - turnOf(p) + 1.0);
        float tail = 1.0 - behind / 0.09;
        float width = 1.0 + 3.2 * tail;
        float onTail = step(0.0, tail) * cover(width - abs(r - rS)) * tail * tail;
        o = over(o, theme.sky, 0.7 * onTail);
        o = over(o, theme.text, 0.6 * onTail * band(tail, 0.75));
        float hd = length(p - head);
        o = over(o, theme.sky, 0.35 * cover(R * 0.06 - hd));
        o = over(o, theme.text, cover(R * 0.032 - hd));
    }
    // ── Tethers, sun to planet ──
    vec2 hourAt = at(u.hour, rH);
    vec2 minuteAt = at(u.minute, rM);
    float sunR = R * 0.13;
    float th = sdSeg(p, at(u.hour, sunR + 2.0), at(u.hour, rH - R * 0.1));
    float tm = sdSeg(p, at(u.minute, sunR + 2.0), at(u.minute, rM - R * 0.08));
    o = over(o, theme.peach, 0.85 * cover(1.6 - th));
    o = over(o, theme.sky, 0.85 * cover(1.1 - tm));
    // ── The minute's giant, its ring tilted: the far half behind it, the near in front ──
    float rMp = R * 0.085;
    vec2 q = p - minuteAt;
    vec2 rq = rot(q, -0.45);
    float ringD = abs(length(rq * vec2(1.0, 3.0)) - rMp * 1.75) / 1.5;
    float ring = cover(1.3 - ringD);
    float front = step(0.0, rq.y);
    o = over(o, theme.subtext0, ring * (1.0 - front));
    o = planet(o, p, minuteAt, rMp, theme.sky, theme.teal, u.minute * TAU * 2.0);
    o = over(o, theme.subtext0, ring * front);
    // ── The hour's planet ──
    o = planet(o, p, hourAt, R * 0.075, theme.red, theme.peach, u.hour * TAU * 3.0);
    // ── Gargantua at the middle: its light bent over and under it, its disc across the front ──
    float H = sunR * 1.12;
    vec2 g = rot(p, -0.33);
    vec3 ember = mix(theme.accent, theme.red, 0.6);
    vec3 pale = mix(theme.yellow, theme.text, 0.45);
    float wob = H * 0.04 * sin(atan(g.y, g.x) * 3.0 + time * 0.4);
    o = over(o, theme.accent, 0.10 * cover(H * 2.1 - r));
    float lens = length(p + vec2(0.0, H * 0.1));
    o = over(o, mix(ember, theme.crust, 0.35), cover(H * 1.5 + wob - lens));
    o = over(o, ember, cover(H * 1.38 + wob - lens));
    o = over(o, theme.accent, cover(H * 1.24 - lens));
    o = over(o, pale, cover(H * 1.08 - lens));
    o = over(o, vec3(0.012, 0.016, 0.025), cover(H * 0.93 - r));
    float ax = abs(g.x) / (H * 2.75), thin = max(0.0, 1.0 - pow(ax, 1.4));
    float dy2 = abs(g.y - H * 0.16);
    o = over(o, mix(ember, theme.crust, 0.45), cover(H * 0.34 * thin - dy2) * step(ax, 1.0));
    o = over(o, ember, cover(H * 0.24 * thin - dy2) * step(ax, 0.96));
    o = over(o, theme.accent, cover(H * 0.15 * thin - dy2) * step(ax, 0.85));
    o = over(o, pale, cover(H * 0.07 * thin - dy2) * step(ax, 0.7));
    // ── The rim ──
    o = over(o, theme.surface2, cover(1.4 - abs(r - R + 0.7)));
    return o;
}
