// Bands the simulated flames into flat colors: those in front, over those behind them.
#define behind_cool mix(edge, outer, 0.3)
#define behind_hot mix(outer, mid, 0.3)

vec4 draw() {
    vec2 p = pos;
    vec4 s = texture(state, uv);
    float detail = 0.0;
    if (max(s.r, s.a) > 0.1)
        detail = fbm(vec2(p.x / 22.0, p.y / 30.0 + time * 3.0)) - 0.5;
    float thin = 1.0 - smoothstep(0.15, 0.55, s.r);
    float cold = 1.0 - smoothstep(0.0, 0.25, s.g);
    float fuel = s.r - 0.2 * cold;
    float f = fuel + detail * mix(0.04, 0.16, thin);
    float life = 0.2 + (fuel - 0.2) * 0.8 / (clamp(s.b, 0.47, 1.0) - 0.2);
    float h = s.g;
    float a = band(f, 0.20);
    vec3 col = mix(edge, outer, band(f, 0.235));
    col = mix(col, mid, band(h, 0.5) * band(life, 0.42));
    col = mix(col, core, band(h, 0.78) * band(life, 0.62));
    float fb = s.a + detail * mix(0.06, 0.2, 1.0 - smoothstep(0.15, 0.55, s.a));
    float ab = band(fb, 0.20);
    vec4 back = vec4(mix(behind_cool, behind_hot, band(fb, 0.5)), 1.0) * ab;
    vec4 flames = over(back, col, a);
    // Resolve the panel edge at output resolution, independent of the
    // simulation grid. The moving burn front can still cross the panel.
    if (u.clip) {
        vec2 halfSize = panel.zw * 0.5;
        float d = sdRoundRect(p - panel.xy - halfSize, halfSize, radius);
        flames *= smoothstep(-0.5, 0.5, d);
    }
    return flames;
}
