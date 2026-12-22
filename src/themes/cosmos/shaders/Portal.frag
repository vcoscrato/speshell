vec4 draw() {
    // The wallpaper's portal is wider and throws debris.
    float width = u.outside ? 3.0 : 1.0;
    float debris = u.outside ? 1.0 : 0.0;
    vec2 p = pos;
    vec2 origin = panel.xy + panel.zw * 0.5;
    vec2 rel = p - origin;
    float d = length(rel);
    vec2 dir = rel / max(d, 1.0);
    float edge = u.circle + (vnoise(dir * 5.0 + u.circle / 40.0) - 0.5) * 3.0 * width;
    float s = u.outside ? d - edge : edge - d;
    float bend = u.lens * exp(-max(s, 0.0) / max(u.lens * 2.5, 1.0));
    vec2 sp = p + dir * bend * (u.outside ? -1.0 : 1.0);
    vec4 content = texture(source, clamp((sp - panel.xy) / panel.zw, 0.0, 1.0));
    vec2 puv = (p - panel.xy) / panel.zw;
    vec2 inset = min(puv, 1.0 - puv) * panel.zw;
    float inBox = step(0.0, min(inset.x, inset.y));
    float shape = texture(source, clamp(puv, 0.0, 1.0)).a * inBox;
    float dp = sdRoundRect(p - panel.xy - panel.zw * 0.5, panel.zw * 0.5, radius);
    float w = width;
    float fil = 0.65 * vnoise(dir * 7.0 + vec2(u.circle / 170.0, 0.0))
              + 0.35 * vnoise(dir * 19.0 - vec2(0.0, u.circle / 90.0));
    float thick = mix(1.0, 0.3 + 1.4 * fil, debris);
    float white = 1.0 - smoothstep(0.6 * w * thick, 2.4 * w * thick, abs(s));
    float glow = exp(-abs(s) / (8.0 * w * mix(1.0, 0.7 + 0.6 * fil, debris)));
    float haze = exp(-max(-s, 0.0) / (26.0 * w)) * (1.0 - smoothstep(0.0, 3.0 * w, s));
    haze *= smoothstep(0.0, 28.0 * w, min(inset.x, inset.y));
    vec4 rim = vec4(theme.pink, 1.0) * haze * 0.35;
    rim = over(rim, theme.accent, glow * 0.9);
    rim = over(rim, hot, white);
    rim *= u.ring * max(shape, 1.0 - smoothstep(0.0, 22.0 * w, dp));
    vec4 shown = content * inBox * cover(s);
    vec4 o = rim + shown * (1.0 - rim.a);
    if (u.outside && u.circle > 60.0) {
        float a = atan(rel.y, rel.x) / 6.2831853 + 0.5;
        float out_ = d - edge;
        float cell = floor(a * 64.0);
        vec3 h = vec3(hash(vec2(cell, 3.1)), hash(vec2(cell, 7.7)), hash(vec2(cell, 1.9)));
        if (h.x > 0.62) {
            float ca = (cell + 0.5 + (h.y - 0.5) * 0.5) / 64.0;
            float across = abs(fract(a - ca + 0.5) - 0.5) * 6.2831853 * d;
            float off = (0.01 + 0.05 * h.z) * u.circle;
            float len = (0.02 + 0.09 * fract(h.x * 7.31) * fract(h.z * 3.7)) * u.circle;
            float along = out_ - off;
            float t = clamp(along / len, 0.0, 1.0);
            float half_ = (0.35 + 0.55 * h.y) * w * pow(t, 1.4);
            float dist = length(vec2(across, max(along - len, 0.0)));
            float streak = cover(half_ - dist) * cover(along) * mix(0.2, 1.0, t);
            vec3 col = mix(theme.accent, hot, band(along - len + 1.5 * half_, 0.0));
            o = over(o, col, streak * u.ring * debris * shape);
        }
        float rc = floor(d / 22.0);
        float sc = floor(a * 160.0);
        vec2 hs = hash2(vec2(sc, rc));
        if (hs.x > 0.86 && d < edge) {
            float sa = (sc + 0.5 + (hs.y - 0.5) * 0.6) / 160.0 * 6.2831853 - 3.1415927;
            vec2 sp2 = origin + vec2(cos(sa), sin(sa)) * (rc + 0.5 + (hs.x - 0.93) * 4.0) * 22.0;
            vec2 sq = abs(p - sp2);
            float life = exp(-(edge - d) / (70.0 * w)) * u.ring * debris;
            float r = (0.9 + 1.2 * fract(hs.y * 5.7)) * life;
            float spark = cover(r - length(sq)) + 0.6 * cover(0.5 - min(sq.x, sq.y)) * cover(r * 3.0 - max(sq.x, sq.y));
            o = over(o, mix(hot, theme.accent, 0.3 * fract(hs.x * 11.0)), clamp(spark, 0.0, 1.0) * life);
        }
    }
    return o;
}
