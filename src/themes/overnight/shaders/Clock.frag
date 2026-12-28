// Overnight's clock face: a girl's foil watch, its dial papered like her bedroom. Its two numerals stand where they are true:
// 13 at one o'clock, and 30 at half past.
const vec2 LIGHT = vec2(-0.6, -0.8);

float ringArc(vec2 p, float r) {
    // The upper bowl of a 3, open to the left.
    if (p.x < 0.0 && p.y > -0.45 * r)
        return min(length(p - vec2(-0.893, -0.45) * r), length(p - vec2(0.0, r)));
    return abs(length(p) - r);
}

float one(vec2 p, float h) {
    return min(sdSeg(p, vec2(0.0, -h), vec2(0.0, h)), sdSeg(p, vec2(0.0, -h), vec2(-0.42, -0.62) * h));
}

float three(vec2 p, float h) { return ringArc(vec2(p.x, -abs(p.y)) + vec2(0.0, h * 0.5), h * 0.5); }

float nought(vec2 p, float h) { return abs(sdRoundRect(p, vec2(0.55, 1.0) * h, 0.55 * h)); }

float baton(vec2 q, float from, float to, float w) { return sdSeg(q, vec2(0.0, from), vec2(0.0, to)) - w; }

vec4 draw() {
    vec2 p = local;
    float R = u.rect.z * 0.5 - 1.5, r = length(p), lit = dot(p / R, LIGHT);
    vec4 o = vec4(0.0);
    // ── The case, a fat ring of metal, which catches the light on two sides ──
    float sheen = dot(normalize(p + 1e-4), LIGHT);
    vec3 shell = mix(shade, theme.accent, smoothstep(0.0, 0.7, abs(sheen)));
    shell = mix(shell, gloss, (sheen > 0.0 ? 0.45 : 0.22) * smoothstep(0.80, 1.0, abs(sheen)));
    float tube = (r / R - 0.915) / 0.085;
    shell = mix(shell, gloss, 0.75 * smoothstep(0.35, 0.95, lit) * (1.0 - smoothstep(0.10, 0.45, abs(tube - 0.1))));
    o = over(o, shade, cover(R - r));
    o = over(o, shell, cover(R - 0.8 - r));
    o = over(o, theme.crust, cover(R * 0.845 - r));
    o = over(o, silver, cover(R * 0.830 - r));
    float F = R * 0.785;
    o = over(o, dial, cover(F - r));
    // ── The bedroom's stripes, and a heart ──
    float in_ = cover(F - r);
    o = over(o, mix(violet, dial, 0.76), in_ * cover((0.25 - abs(fract(p.x / (R * 0.26)) - 0.5)) * R * 0.26));
    vec2 v = vec2(abs(p.x), -p.y) / (R * 0.66) + vec2(0.0, 0.56);
    vec2 e = v - vec2(0.0, 1.0), k = v - 0.5 * max(v.x + v.y, 0.0);
    float love = v.x + v.y > 1.0 ? length(v - vec2(0.25, 0.75)) - 0.35355 : sqrt(min(dot(e, e), dot(k, k))) * sign(v.x - v.y);
    o = over(o, mix(violet, dial, 0.35), in_ * cover(-love * R * 0.66));
    // ── Marks at the other hours ──
    float turn = turnOf(p), hour = mod(floor(turn * 12.0 + 0.5), 12.0);
    vec2 m = handFrame(p, hour / 12.0);
    float quarter = step(mod(hour, 3.0), 0.5), mark = cover(-baton(m, R * mix(0.665, 0.610, quarter), R * 0.705, R * mix(0.018, 0.032, quarter)));
    o = over(o, theme.crust, hour == 1.0 || hour == 6.0 ? 0.0 : mark);
    float w = R * 0.023, h = R * 0.100;
    vec2 a = p - at(1.0 / 12.0, R * 0.600), b = p - at(0.5, R * 0.610);
    o = over(o, theme.crust, cover(w - min(one(a + vec2(h * 0.95, 0.0), h), three(a - vec2(h * 0.55, 0.0), h))));
    o = over(o, theme.crust, cover(w - min(three(b + vec2(h * 0.90, 0.0), h), nought(b - vec2(h * 0.85, 0.0), h))));
    // ── The hands, their shadows first ──
    vec2 sh = vec2(R * 0.018, R * 0.028);
    float under = min(baton(handFrame(p - sh, u.hour), 0.0, R * 0.36, R * 0.050), baton(handFrame(p - sh, u.minute), 0.0, R * 0.58, R * 0.036));
    o = over(o, theme.crust, 0.22 * in_ * cover(-under));
    vec2 hq = handFrame(p, u.hour), mq = handFrame(p, u.minute);
    o = over(o, theme.crust, cover(-baton(hq, 0.0, R * 0.36, R * 0.050)));
    o = over(o, silver, cover(-baton(hq, R * 0.15, R * 0.35, R * 0.018)));
    o = over(o, theme.crust, cover(-baton(mq, 0.0, R * 0.58, R * 0.036)));
    o = over(o, theme.teal, cover(-baton(mq, R * 0.18, R * 0.57, R * 0.012)));
    if (u.ticking) {
        vec2 s = handFrame(p, u.second);
        o = over(o, rose, cover(-baton(s, -R * 0.16, R * 0.66, max(0.6, R * 0.010))));
        o = over(o, rose, cover(R * 0.048 - length(s - vec2(0.0, R * 0.40))));
    }
    o = over(o, rose, cover(R * 0.062 - r));
    o = over(o, dial, cover(R * 0.024 - r));
    // ── The crystal's shine ──
    float arc = smoothstep(0.70, 0.95, dot(normalize(p + 1e-4), LIGHT)) * cover(R * 0.020 - abs(r - F * 0.93));
    return over(o, gloss, 0.65 * arc);
}
