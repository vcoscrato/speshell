// Fire's knob: an ember, dark coal webbed with glowing cracks that roll with it. On a slider it
// burns its way along: the track behind it runs from smouldering to white hot, under low flames.
// A switch that is on is a bed of fire from end to end, which flares up under the pointer.

float tongues(float x, float up, float pitch, float seed, out float height) {
    float i = floor(x / pitch), f = fract(x / pitch);
    float h = hash(vec2(i, seed));
    height = mix(0.45, 1.0, h) * (0.8 + 0.2 * u.glow * sin(time * (7.0 + 5.0 * h) + 6.3 * h));
    float w = mix(0.75, 1.0, hash(vec2(i, seed + 3.0)));
    return 1.0 - pow(min(abs(2.0 * f - 1.0) / w, 1.0), 0.75);
}

vec4 rail(vec4 o, vec2 p) {
    float s = u.size, hb = s * 0.25, len = u.travel + s * 0.5, x = p.x + len;
    float hot = clamp(x / max(len, 1.0), 0.0, 1.0);
    float live = 0.55 + 0.45 * u.glow;
    // The flames, behind the rail: higher the nearer they are to the ember.
    float near = 1.0 - clamp((len - x) / (s * 6.0), 0.0, 1.0);
    float reach = s * 1.35 * pow(near, 1.6) * live * smoothstep(0.0, s * 0.8, x);
    float up = -p.y - hb * 0.3;
    if (reach > 0.5 && up > -hb && x > 0.0 && p.x < s * 0.2) {
        for (int k = 0; k < 2; k++) {
            float fk = float(k), h;
            float lean = 0.5 + 0.35 * clamp(u.lag / 14.0, -1.0, 1.0);
            float t = tongues(x + up * lean + fk * s * 0.21 + s * 0.05 * sin(up * 0.5 - time * 9.0), up, s * mix(0.74, 0.52, fk), fk + 1.0, h);
            float d = t * h * reach * mix(1.0, 0.62, fk) - up;
            o = over(o, k == 0 ? outer : mid, cover(d) * smoothstep(0.0, 1.5, reach));
        }
    }
    float d = sdRoundRect(vec2(p.x + len * 0.5, p.y), vec2(len * 0.5, hb), hb);
    if (p.x < 0.0) {
        float n = vnoise(vec2(x / (s * 0.62) - time * 1.2, p.y / (s * 0.5) + 3.0)) - 0.5;
        float v = hot * 1.05 + 0.12 - 0.62 * pow(abs(p.y) / hb, 1.6) + n * 0.42;
        vec3 c = mix(mix(theme.crust, edge, 0.45), edge, band(v, 0.10));
        c = mix(c, outer, band(v, 0.30));
        c = mix(c, mid, band(v, 0.60));
        c = mix(c, core, band(v, 0.88));
        o = over(o, mix(theme.crust, edge, 0.3), cover(-d));
        o = over(o, c, cover(-d - 0.9));
    }
    return o;
}

vec4 bed(vec4 o) {
    float s = u.size, on = 1.0 - u.dim, h;
    vec2 q = pos - u.body.xy, size = u.body.zw;
    // Flames stand on the switch's upper edge, lower where it curves away.
    float r = size.y * 0.5, bend = max(max(r - q.x, q.x - size.x + r), 0.0) / r;
    float rim = r - r * sqrt(max(1.0 - bend * bend, 0.0)), up = rim - q.y;
    float reach = s * 0.8 * u.glow * on * smoothstep(0.8, 0.3, bend);
    if (reach > 0.5 && up > -1.5) {
        for (int k = 0; k < 2; k++) {
            float fk = float(k), sway = s * 0.05 * sin(up * 0.5 - time * 9.0);
            float t = tongues(q.x + fk * s * 0.21 + sway, up, s * mix(0.6, 0.42, fk), fk + 1.0, h);
            o = over(o, k == 0 ? outer : mid, cover(t * h * reach * mix(1.0, 0.6, fk) - up) * smoothstep(2.0, 8.0, reach));
        }
    }
    // Inside it, tongues rise from the lower edge, hotter towards their root.
    float inside = cover(-sdRoundRect(q - size * 0.5, size * 0.5, r)) * on;
    o = over(o, outer, inside);
    up = size.y - q.y;
    for (int k = 0; k < 2; k++) {
        float fk = float(k), sway = s * 0.05 * u.glow * sin(up * 0.5 - time * 7.0);
        float t = tongues(q.x + fk * s * 0.17 + sway, up, s * mix(0.46, 0.36, fk), fk + 5.0, h);
        o = over(o, k == 0 ? mid : core, cover(t * h * size.y * mix(0.85, 0.42, fk) * mix(0.8, 1.1, u.glow) - up) * inside);
    }
    return o;
}

vec4 draw() {
    vec2 p = pos - u.center;
    float R = u.size * 0.5 - 1.0;
    vec4 o = vec4(0.0);
    o = u.body.z == 0.0 ? rail(o, p) : bed(o);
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
