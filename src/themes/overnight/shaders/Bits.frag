// Wishing dust, each flake tumbling as it falls and flashing as it catches the light; its glints;
// and hearts, stars and sweets.

vec3 toneOf(float seed) {
    int i = int(fract(seed * 7.31) * 4.99);
    return i == 0 ? theme.accent : i == 1 ? theme.teal : i == 2 ? theme.yellow : i == 3 ? violet : theme.pink;
}

vec4 draw() {
    float R = u.rect.z * 0.5, fade = 1.0 - smoothstep(0.70, 1.0, u.age);
    vec2 p = local;
    vec3 tone = toneOf(u.seed);
    if (u.kind < 0.5) {
        // A hexagon turning about its own middle.
        float turn = u.seed * 40.0 + u.age * mix(9.0, 20.0, fract(u.seed * 13.7)), face = cos(turn);
        vec2 q = vec2(p.x, p.y / max(abs(face), 0.12)) / (R * 0.8);
        q = abs(q);
        float d = (max(q.x * 0.866 + q.y * 0.5, q.y) - 0.86) * R * 0.8 * max(abs(face), 0.3);
        float flash = pow(max(0.0, cos(turn * 1.0 + 0.5)), 14.0);
        vec3 c = mix(mix(tone, theme.crust, face < 0.0 ? 0.30 : 0.0), gloss, flash);
        return over(vec4(0.0), c, cover(-d) * fade);
    }
    if (u.kind < 1.5) {
        float s = R * backOut(u.age / 0.3) * (1.0 - smoothstep(0.35, 1.0, u.age));
        if (s < 0.5)
            return vec4(0.0);
        vec2 q = abs(p) / s;
        float d = (sqrt(q.x) + sqrt(q.y) - 1.0) * s * 0.45;
        vec4 o = over(vec4(0.0), theme.accent, 0.7 * cover(1.2 - d));
        return over(o, gloss, cover(-d));
    }
    float s = R * 0.72 * backOut(u.age / 0.18), d;
    int shape = int(fract(u.seed * 3.7) * 2.99);
    if (shape == 0) {
        vec2 h = vec2(abs(p.x), -p.y) / (s * 1.7) + vec2(0.0, 0.55);
        vec2 e = h - vec2(0.0, 1.0), f = h - 0.5 * max(h.x + h.y, 0.0);
        d = h.x + h.y > 1.0 ? length(h - vec2(0.25, 0.75)) - 0.35355 : sqrt(min(dot(e, e), dot(f, f))) * sign(h.x - h.y);
        d *= s * 1.7;
    } else if (shape == 1) {
        float a = abs(fract(atan(p.x, -p.y) / TAU * 5.0 + 0.5) - 0.5) * TAU / 5.0;
        vec2 h = length(p) * vec2(cos(a), sin(a)), tip = vec2(s, 0.0), dent = s * 0.45 * vec2(cos(PI / 5.0), sin(PI / 5.0));
        vec2 along = dent - tip;
        d = dot(h - tip, normalize(vec2(-along.y, along.x))) * -1.0;
    } else {
        // Wrapped, its ends twisted.
        d = min(length(p) - s * 0.52, max(abs(p.y) - (abs(p.x) - s * 0.36) * 0.75, abs(p.x) - s));
        tone = mix(tone, gloss, 0.75 * step(0.5, fract((p.x + p.y) / (s * 0.42))) * step(length(p), s * 0.52));
    }
    return over(vec4(0.0), tone, cover(-d) * fade);
}
