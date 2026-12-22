// Fire's knob: an ember, dark coal webbed with glowing cracks that roll with it.

vec4 draw() {
    vec2 p = pos - u.center;
    float R = u.size * 0.5 - 1.0;
    vec4 o = vec4(0.0);
    float f = u.glow * (1.0 - u.dim);
    if (f > 0.01) {
        float H = R * (1.6 + 0.35 * sin(time * 13.0) + 0.2 * sin(time * 29.0)) * f;
        float t = clamp(-p.y / max(H, 1.0), 0.0, 1.0);
        float sway = (clamp(u.lag / -12.0, -1.0, 1.0) * 0.9 + 0.18 * sin(t * 4.0 - time * 16.0)) * R * t * t;
        float hw = R * 0.75 * pow(1.0 - t, 0.8);
        float d = max(max(abs(p.x - sway) - hw, -p.y - H), p.y - R * 0.3);
        float inside = clamp(-d / max(hw, 1.0), 0.0, 1.0);
        o = over(o, edge, cover(-d));
        o = over(o, outer, cover(-d - 1.0));
        o = over(o, mid, band(inside, 0.4) * step(p.y, 0.0));
        o = over(o, core, band(inside, 0.72) * step(p.y, 0.0));
    }
    float turn = u.travel / max(u.size * 0.5, 1.0);
    float c = cos(turn), s = sin(turn);
    vec2 q = mat2(c, -s, s, c) * p;
    float d = length(p) - R;
    float crack = voronoiEdge(q + 40.0, R * 0.9, 0.9);
    float heat = mix(0.55, 1.0, u.glow) * (1.0 - 0.7 * u.dim);
    vec3 coal = mix(theme.crust, edge, 0.35);
    coal = mix(coal, theme.crust, band(dot(p, vec2(0.5, 0.8)), R * 0.25));
    coal = mix(coal, theme.subtext0, 0.55 * u.dim);
    vec3 col = coal;
    col = mix(col, outer, (1.0 - smoothstep(0.6, 1.6, crack)) * heat);
    col = mix(col, mid, (1.0 - smoothstep(0.2, 0.9, crack)) * heat * heat);
    col = mix(col, core, (1.0 - smoothstep(0.0, 0.5, crack)) * u.glow * (1.0 - u.dim));
    o = over(o, edge * 0.5, cover(-d));
    o = over(o, col, cover(-d - 1.2));
    return o;
}
