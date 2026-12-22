// The light above the burning rim.
vec4 draw() {
    vec2 p = uv * u.rect.zw;
    vec2 h = panel.zw * 0.5;
    vec2 rel = pos - panel.xy - h;
    float d = sdRoundRect(rel, h, radius);
    vec2 q = abs(rel) - h + radius;
    float facing = rel.y < 0.0 ? (q.x > 0.0 && q.y > 0.0 ? q.y / length(q) : step(q.x, q.y)) : 0.0;
    if (d <= 0.0 || facing <= 0.0) {
        return vec4(0.0);
    }
    float along = smoothstep(-16.0, 40.0, h.x - abs(rel.x)) * smoothstep(0.0, 0.8, facing);
    float flicker = 0.65 + 0.35 * vnoise(vec2(p.x / 60.0, time * 1.3)) + 0.15 * vnoise(vec2(p.x / 23.0, time * 3.1));
    float reach = u.reach * (0.55 + 0.45 * flicker);
    float a = pow(max(0.0, 1.0 - d / reach), 2.4) * along * flicker * u.strength * 0.4;
    return vec4(theme.peach * a, a * 0.35);
}
