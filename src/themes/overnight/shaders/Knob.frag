// Overnight's thumb: a rosette of icing, which rolls as it goes. On a slider under the pointer, a
// birthday candle stands in it, alight.

vec4 draw() {
    float s = u.size, R = s * 0.5;
    vec2 p = pos - u.center;
    float r = length(p), angle = u.travel / (s * 0.5), a = atan(p.y, p.x) - angle;
    vec4 o = vec4(0.0);
    // Eight folds, wound in toward the middle.
    float fold = a * 8.0 + r / R * 2.6, edge = R * (0.93 + 0.07 * cos(fold));
    o = over(o, theme.crust, 0.35 * (1.0 - smoothstep(-1.0, 1.6, length(p - vec2(0.4, 1.0)) - R)));
    vec3 ice = mix(theme.accent, gloss, 0.34 + 0.30 * smoothstep(-0.2, 0.7, cos(fold)));
    ice = mix(ice, shade, 0.45 * smoothstep(0.1, 1.0, dot(p / R, vec2(0.6, 0.8))));
    ice = mix(ice, gloss, 0.55 * (1.0 - smoothstep(R * 0.05, R * 0.20, length(p + R * vec2(0.34, 0.40)))));
    o = over(o, mix(ice, theme.overlay0, 0.65 * u.dim), cover(edge - r));
    if (u.body.z > 0.0 || u.glow <= 0.0)
        return over(o, mix(theme.yellow, theme.subtext0, u.dim), cover(R * 0.22 - r));
    // ── The candle, up out of the middle ──
    float len = s * 1.15 * u.glow, w = max(1.6, s * 0.13);
    vec2 c = vec2(p.x, -p.y);
    vec4 k = vec4(0.0);
    float stick = max(abs(c.x) - w, max(-c.y, c.y - len));
    k = over(k, theme.crust, 0.45 * cover(0.8 - stick));
    float stripe = fract((c.y + c.x * 0.8) / (s * 0.30) + angle * 0.4);
    k = over(k, mix(gloss, theme.accent, step(0.5, stripe)), cover(-stick));
    vec2 f = c - vec2(0.0, len + s * 0.24);
    f.x -= 0.10 * s * sin(angle * 1.7) * clamp(f.y / s + 0.2, 0.0, 1.0);
    k = over(k, theme.yellow, 0.22 * cover(s * 0.36 - length(f)));
    k = over(k, theme.peach, cover(s * 0.15 - length(vec2(f.x * (1.0 + 1.6 * max(0.0, f.y) / (s * 0.25)), f.y * 0.62))));
    k = over(k, mix(theme.yellow, gloss, 0.55), cover(s * 0.085 - length(vec2(f.x * 1.2, (f.y + s * 0.05) * 0.8))));
    return k * u.glow + o * (1.0 - k.a * u.glow);
}
