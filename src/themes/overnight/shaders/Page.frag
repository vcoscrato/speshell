// The old wallpaper as a glossy magazine's page, turned from its bottom right corner. It lies flat
// ahead of the fold, rolls round it, and comes down over itself with its back up.

float sq(float x) { return x * x; }

float inside(vec2 p) {
    vec2 d = min(p, size - p);
    return min(d.x, d.y);
}

vec4 front(vec2 p) { return texture(source, clamp(p / size, 0.0, 1.0)); }

// The next page of the magazine: a pale print, with a halftone, a masthead and a painted mouth.
vec3 back(vec2 p) {
    float s = size.y;
    vec3 c = dial;
    vec2 g = rot(p, 0.785) / (s * 0.012), f = fract(g) - 0.5;
    float wash = smoothstep(0.1, 1.0, dot(p / size, vec2(0.35, 0.75)));
    c = mix(c, mix(theme.accent, dial, 0.55), clamp((0.46 * sqrt(wash) - length(f)) * s * 0.012 + 0.5, 0.0, 1.0) * step(0.02, wash));
    // A masthead's bars, and a painted mouth across the page.
    vec2 m = p - size * vec2(0.5, 0.0);
    float n = m.x / (s * 0.17), bar = max(abs(m.y - s * 0.17) - s * 0.075, max(abs(m.x) - s * 0.595, (abs(fract(n) - 0.5) - 0.38) * s * 0.17));
    c = mix(c, theme.accent, clamp(0.5 - bar, 0.0, 1.0));
    vec2 l = (p - size * vec2(0.76, 0.66)) / (s * 0.21);
    float x = abs(l.x), arch = 1.0 - x * x, up = -0.44 * arch * (0.80 + 0.35 * smoothstep(0.0, 0.32, x)), low = 0.50 * arch;
    c = mix(c, rose, clamp(0.5 - max(up - l.y, l.y - low) * s * 0.17, 0.0, 1.0));
    c = mix(c, mix(rose, theme.crust, 0.5), clamp(0.5 - (abs(l.y + 0.02 - 0.04 * cos(l.x * 5.0)) - 0.075 * arch) * s * 0.19, 0.0, 1.0) * step(x, 1.0));
    return mix(c, gloss, 0.7 * clamp(0.5 - (length((l - vec2(-0.20, 0.27)) / vec2(0.20, 0.055)) - 1.0) * s * 0.011, 0.0, 1.0));
}

vec4 draw() {
    vec2 way = normalize(vec2(-1.0, -0.42)), corner = size;
    float across = dot(-size, way), rho = size.y * 0.115;
    float fold = mix(-rho * 0.2, across + rho * 1.05, u.turn);
    float s = dot(pos - corner, way), calm = 1.0 - smoothstep(0.80, 1.0, u.turn);
    vec4 o = vec4(0.0);
    // ── The page still flat ──
    if (s > fold)
        o = front(pos);
    // ── What lies behind the roll is the new wallpaper, in its shadow ──
    float behind = fold - rho - s;
    if (behind > 0.0)
        return vec4(0.0, 0.0, 0.0, 0.42 * exp(-behind / (rho * 0.45)) * calm);
    // ── The side of the roll that still faces up, seen where the page has run out over it ──
    float lift = clamp((fold - s) / rho, 0.0, 1.0), theta = asin(lift);
    if (s <= fold) {
        vec2 p = pos + way * (fold - rho * theta - s);
        vec4 c = front(p);
        c.rgb *= 1.0 - 0.45 * lift;
        o = c * clamp(inside(p) + 0.5, 0.0, 1.0);
        if (o.a < 1.0)
            o += vec4(0.0, 0.0, 0.0, 0.42 * calm) * (1.0 - o.a);
    }
    // ── Its back, on the roll's top and then flat over the page ──
    float on = s > fold ? 2.0 * fold - PI * rho - s : fold - rho * (PI - theta);
    vec2 p = pos + way * (on - s);
    float edge = inside(p);
    o = vec4(o.rgb * (1.0 - 0.38 * exp(-max(0.0, -edge) / (rho * 0.35)) * step(edge, 0.0) * step(-rho * 2.0, edge)), o.a);
    if (edge < -0.5)
        return o;
    vec3 c = back(p);
    float round_ = s > fold ? 0.0 : lift;
    c *= 1.0 - 0.50 * round_ * round_;
    float past = (s - fold) / rho;
    c = mix(c, gloss, 0.60 * exp(-sq((past + 0.42) / 0.20)) + 0.12 * exp(-sq((past - 0.9) / 0.5)));
    c *= 1.0 - 0.10 * smoothstep(0.2, 1.4, past) * (1.0 - smoothstep(1.4, 5.0, past));
    return over(o, c, clamp(edge + 0.5, 0.0, 1.0));
}
