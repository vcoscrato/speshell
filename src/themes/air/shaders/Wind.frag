// Wind as a real 2D flow.

vec2 cmul(vec2 a, vec2 b) { return vec2(a.x * b.x - a.y * b.y, a.x * b.y + a.y * b.x); }

float wrap(float i, float n) { return n > 0.0 ? mod(i, n) : i; }

float pnoise(float x, float n) {
    float i = floor(x), f = fract(x);
    return mix(hash(vec2(wrap(i, n), 0.7)), hash(vec2(wrap(i + 1.0, n), 0.7)), f * f * (3.0 - 2.0 * f));
}

vec4 draw() {
    vec2 p = pos;
    float keep = 1.0;
    if (u.breeze) {
        keep = cover(sdRoundRect(p - panel.xy - panel.zw * 0.5, panel.zw * 0.5, 10.0) - 2.0);
        if (keep <= 0.0)
            return vec4(0.0);
    }
    vec2 rel = p - u.center + texture(drift, uv).xy;
    vec2 z = rel / u.axes;
    float r = max(length(z), 1e-3);
    float fade = smoothstep(u.inner, u.inner + 0.2, r) * (1.0 - smoothstep(u.outer * 0.7, u.outer, r));
    if (fade <= 0.0)
        return vec4(0.0);
    float vortex = u.breeze ? -1.0 : -3.0;
    float spacing = u.breeze ? 0.08 : 0.1;
    float dash = u.breeze ? 2.6 : 2.0;
    float duty = u.breeze ? 0.4 : 0.5;
    float density = u.breeze ? 0.3 : 0.45;
    float sheet = u.breeze ? 0.16 : 0.2;
    float th = atan(z.y, z.x);
    vec2 inv = vec2(z.x, -z.y) / (r * r);
    vec2 e = vec2(cos(u.wind_angle), sin(u.wind_angle));
    vec2 eC = vec2(e.x, -e.y);
    float g = vortex * dash / 6.2831853;
    float q = u.source * spacing / 6.2831853;
    vec2 wb = u.breeze ? cmul(z, eC) + cmul(e, inv) : vec2(0.0);
    float phi = wb.x + q * log(r) - g * th;
    float psi = wb.y + g * log(r) + q * th;
    vec2 dw = (u.breeze ? eC - cmul(e, cmul(inv, inv)) : vec2(0.0)) + cmul(vec2(q, g), inv);
    float grad = length(vec2(dw.y / u.axes.x, dw.x / u.axes.y)) / spacing;
    float lv = psi / spacing;
    float k = floor(lv + 0.5);
    float dl = lv - k;
    float dist = abs(dl) / max(grad, 1e-5);
    float n = abs(u.source);
    float grp = floor(k / 3.0), j = k - 3.0 * grp;
    float gid = wrap(grp, n / 3.0);
    vec4 rnd = vec4(hash(vec2(gid, 1.7)), hash(vec2(gid, 4.3)), hash(vec2(gid, 7.9)), hash(vec2(gid, 2.6)));
    float own = hash(vec2(wrap(k, n), 5.1));
    float room = smoothstep(2.5, 6.0, 1.0 / max(grad, 1e-5) / u.line_width);
    float body = 0.0, line = 0.0, sheetA = 0.0;
    if (rnd.x < density && own < 0.85) {
        float s = phi / dash - u.travel * mix(0.8, 1.25, rnd.y) + rnd.z + 0.04 * j * (own - 0.4);
        float d = duty * mix(0.6, 1.4, rnd.w) * mix(0.7, 1.0, own);
        float t = fract(s) / d;
        if (t < 1.0) {
            float w = u.line_width * mix(0.6, 1.2, rnd.y) * (j == 1.0 ? 1.0 : 0.7)
                    * pow(t, 0.6) * pow(clamp((1.0 - t) / 0.18, 0.0, 1.0), 0.6);
            body = clamp(w - dist + 0.5, 0.0, 1.0);
            line = clamp(w + min(1.6, 0.6 * w) - dist + 0.5, 0.0, 1.0) * clamp(2.0 * w, 0.0, 1.0);
            float sw = 0.45 * pow(max(sin(3.1415927 * t), 0.0), 0.6);
            sheetA = step(0.0, dl) * clamp((sw - dl) / max(grad, 1e-5) + 0.5, 0.0, 1.0);
        }
    }
    float a0 = fade * room;
    line *= a0;
    sheetA *= a0 * sheet;
    float mistA = 0.0, mistTone = 0.0;
    if (u.mist > 0.0) {
        float x = lv / 4.0;
        float across = pnoise(x, n / 4.0) * 0.6 + pnoise(x * 2.3 + 0.37 * n, n * 2.3 / 4.0) * 0.4;
        float along = 0.5 + 0.5 * sin(6.2831853 * (phi / dash - u.travel * 0.5 + 2.0 * across));
        float m = across * along * u.mist * fade;
        mistA = band(m, 0.32) * 0.045 + band(m, 0.45) * 0.055;
        mistTone = band(m, 0.45);
    }
    vec3 col = mix(wind_rim, wind_body, mistTone) * mistA;
    float a = mistA;
    col = mix(col, mix(wind_rim, wind_body, 0.6), sheetA);
    a = sheetA + a * (1.0 - sheetA);
    vec3 lineCol = mix(wind_rim, wind_body, body);
    col = mix(col, lineCol, line);
    a = line + a * (1.0 - line);
    return vec4(col, a) * keep;
}
