vec4 panelAt(vec2 q) {
    vec2 at = q / panel.zw;
    vec4 c = texture(source, at);
    return c * step(0.0, at.x) * step(at.x, 1.0) * step(0.0, at.y) * step(at.y, 1.0);
}

float runStart(float k, float P) { return (k + 0.3 * (hash(vec2(k, 11.0)) - 0.5)) * P; }

vec4 draw() {
    float smear = min(abs(u.speed) * 0.05, 420.0), heat = min(abs(u.speed) / 1600.0, 1.0);
    vec2 q = pos - panel.xy - vec2(u.drive, 0.0);
    float sx = 1.0 + u.stretch, sy = 1.0 / sx;
    q.x = panel.z * 0.5 + (q.x - panel.z * 0.5) / sx;
    q.y = panel.w - (panel.w - q.y) / sy;
    q.x += u.lean * (q.y / panel.w - 0.5) * 2.0;
    vec4 col = panelAt(q);
    float H = panel.w;
    if (smear > 8.0 && heat > 0.0) {
        float s = u.speed >= 0.0 ? -q.x : q.x - panel.z;
        float L = smear * 1.15;
        if (s > -4.0 && s < L) {
            float t = clamp(s / L, 0.0, 1.0);
            float rowH = H / 5.0;
            float row = floor(q.y / rowH);
            float reach = L * mix(0.55, 1.0, hash(vec2(row, 3.0)));
            float top = H * (0.06 + 0.3 * t * t);
            float body = max(top - q.y, q.y - H * (1.0 - 0.04 * t));
            float split = t > 0.45 ? max(abs(q.y - (row + 0.5) * rowH) - rowH * 0.36, s - reach) : -1e3;
            float d = max(max(body, split), -s);
            float a = min(1.0, heat * 1.4);
            vec4 st = over(vec4(0.0), theme.crust, cover(2.5 - d));
            vec3 paint = theme.accent;
            paint = mix(paint, theme.accent * 0.62, band(q.y, H * 0.8));
            float gloss = cover(H * 0.035 - abs(q.y - (top + H * 0.09))) * (1.0 - smoothstep(0.3, 0.7, t));
            paint = mix(paint, mix(theme.accent, core, 0.75), gloss);
            st = over(st, paint, cover(-d));
            float P = max(L / 3.2, 30.0);
            float th = H * 0.11 * pow(1.0 - t, 0.7);
            float A = th * 0.6;
            float i = floor(s / P);
            float dd = 1e3, yy = 0.0;
            for (int j = -1; j <= 1; j++) {
                float k = i + float(j);
                float x0 = runStart(k, P), x1 = runStart(k + 1.0, P);
                float f = (s - x0) / (x1 - x0);
                float y = q.y - H * 0.55 - A * (2.0 * f - 1.0);
                float dk = max((abs(y) - th) / sqrt(1.0 + 4.0 * A * A / ((x1 - x0) * (x1 - x0))),
                               max(x0 - s, s - x1));
                if (dk < dd) {
                    dd = dk;
                    yy = y;
                }
            }
            dd = max(dd, -s);
            vec3 bc = mix(theme.yellow, theme.peach, band(yy, th * 0.25));
            st = over(st, theme.crust, cover(2.5 - dd));
            st = over(st, bc, cover(-dd));
            st = over(st, core, cover(-dd - 2.5) * band(-yy, th * 0.35));
            col = col + st * a * (1.0 - col.a);
        }
    }
    return col;
}
