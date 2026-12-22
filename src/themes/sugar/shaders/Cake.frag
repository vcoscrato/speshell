// The launcher panel while it is eaten, its bitten edges showing sponge.

vec4 draw() {
    vec2 p = pos;
    vec2 h = panel.zw * 0.5;
    vec2 c = panel.xy + h;
    float dr = sdRoundRect(p - c, h, radius);
    // Far outside first: the bites cost the most, and cover() needs its neighbours' too.
    if (dr >= 3.0)
        return vec4(0.0);
    float bd = nearestBite(p);
    float alive = cover(bd);
    if (dr >= 1.0)
        return vec4(0.0);
    vec2 puv = (p - panel.xy) / panel.zw;
    vec4 body = texture(source, puv);
    if (bd < 14.0) {
        vec2 light = normalize(vec2(-0.5, -0.85));
        float hole = step(0.8, hash(floor(p / 2.5)));
        vec3 sp = mix(sponge, sponge * 0.7, hole);
        sp = mix(sp, sponge * 0.82, band(dot(-normalize(p - c + 1e-4), light), 0.4) * 0.5);
        vec4 edge = over(vec4(0.0), sp, cover(10.0 - bd));
        edge = over(edge, cream, cover(1.3 - abs(bd - 6.0)));
        edge = over(edge, sponge * 0.5, cover(1.0 - bd) * 0.8);
        body = edge * body.a + body * (1.0 - edge.a);
    }
    return body * alive;
}
