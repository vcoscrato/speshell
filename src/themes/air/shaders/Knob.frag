// Air's knob: a ball of wind, arms of air spiralling in it that spin as it travels.

vec4 draw() {
    float turn = u.travel / max(u.size * 0.25, 1.0);
    vec2 p = local;
    float R = u.size * 0.5 - 1.0;
    float r = length(p);
    float a = atan(p.y, p.x);
    vec4 o = vec4(0.0);
    float k = u.glow * (1.0 - u.dim);
    for (int i = 0; i < 2; i++) {
        float fi = float(i);
        float th = mod(a - time * (5.0 + fi) - fi * 3.1415927, 6.2831853);
        float rr = R * (1.38 + 0.12 * fi);
        float along = 1.0 - th / 2.2;
        if (along > 0.0)
            o = over(o, theme.text, cover(0.3 + 0.8 * along - abs(r - rr)) * along * 0.8 * k);
    }
    float d = r - R;
    vec3 body = mix(theme.base, theme.text, 0.08);
    vec3 col = mix(body, theme.crust, 0.3 * band(dot(p, vec2(0.5, 0.8)), R * 0.3));
    vec3 arm = mix(mix(theme.text, theme.accent, 0.65 * u.glow), theme.crust, 0.45 * u.dim);
    for (int i = 0; i < 3; i++) {
        float fi = float(i);
        float th = mod(a - turn - fi * 2.0943951 + log(max(r, 0.5) / R) * 2.2, 6.2831853);
        float w = 0.5 + 0.9 * (r / R);
        col = mix(col, arm, cover(w - th * r * 0.5) * step(1.5, r));
    }
    col = mix(col, arm, cover(1.6 - r));
    o = over(o, theme.crust, cover(-d));
    o = over(o, col, cover(-d - 1.2));
    return o;
}
