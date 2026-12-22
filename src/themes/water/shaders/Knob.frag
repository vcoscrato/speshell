vec4 draw() {
    vec2 p = local;
    float R = u.size * 0.5 - 1.0;
    vec4 o = vec4(0.0);
    float rr = R * (1.35 + 0.12 * sin(time * 6.0));
    o = over(o, theme.sky, cover(0.8 - abs(length(p * vec2(1.0, 1.15)) - rr)) * 0.6 * u.glow * (1.0 - u.dim));
    float stretch = clamp(u.lag / 14.0, -1.0, 1.0);
    float s = abs(stretch) * 0.35;
    vec2 q = p / vec2(1.0 + s, 1.0 - s * 0.5);
    q.x += sign(stretch) * s * R * 0.5 * smoothstep(-R, R, -p.x * sign(stretch));
    float d = length(q) - R;
    vec3 water = mix(theme.accent, theme.crust, 0.35 * u.dim);
    vec3 col = mix(water, mix(water, theme.crust, 0.45), band(q.y + q.x * 0.3, R * 0.35));
    col = mix(col, mix(water, theme.sky, 0.5), band(-q.y - q.x * 0.4, R * 0.45));
    col = mix(col, theme.text, cover(R * 0.22 - length(q + vec2(R * 0.38, R * 0.4))));
    o = over(o, theme.crust, cover(-d));
    o = over(o, col, cover(-d - 1.2));
    return o;
}
