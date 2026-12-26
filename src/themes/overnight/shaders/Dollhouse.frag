// The dollhouse on top of the launcher, its foot at the bottom of the draw. Its rooms light one by one.

void put(inout vec4 o, vec3 c, float d) { o = over(o, c, clamp(0.5 - d * u.width, 0.0, 1.0)); }

float box(vec2 p, vec2 lo, vec2 hi) { return sdRoundRect(p - (lo + hi) * 0.5, (hi - lo) * 0.5, 0.0); }

float heart(vec2 p) {
    // A unit tall, its point at the origin.
    p.x = abs(p.x);
    if (p.x + p.y > 1.0)
        return length(p - vec2(0.25, 0.75)) - 0.35355;
    vec2 e = p - vec2(0.0, 1.0), f = p - 0.5 * max(p.x + p.y, 0.0);
    return sqrt(min(dot(e, e), dot(f, f))) * sign(p.x - p.y);
}

vec4 draw() {
    // From the middle of its foot, with y up and its walls a unit apart.
    vec2 p = vec2(local.x, u.rect.w * 0.5 - local.y) / u.width;
    p.y /= 1.0 + u.squash;
    p.x += u.sway * p.y;
    vec3 trim = mix(gloss, theme.pink, 0.12), wall = mix(dial, theme.pink, 0.30), tiles = mix(theme.accent, theme.crust, 0.06);
    vec4 o = vec4(0.0);
    put(o, shade, box(p, vec2(0.235, 0.80), vec2(0.335, 1.09)));
    put(o, trim, box(p, vec2(0.218, 1.070), vec2(0.352, 1.112)));
    float slope = (abs(p.x) * 0.90 + p.y - 1.14) * 0.743, roof = max(slope, 0.61 - p.y);
    put(o, tiles, roof);
    float v = (p.y - 0.60) / 0.098, line = floor(v);
    vec2 c = vec2((fract(p.x / 0.126 + 0.5 * mod(line, 2.0)) - 0.5) * 0.126, fract(v) * 0.098 - 0.068);
    put(o, shade, max(max(abs(length(c) - 0.063) - 0.007, c.y), roof));
    put(o, trim, length(p - vec2(0.0, 0.800)) - 0.122);
    put(o, theme.accent, heart((p - vec2(0.0, 0.728)) / 0.150) * 0.150);
    put(o, trim, max(abs(slope) - 0.028, 0.575 - p.y));
    put(o, wall, box(p, vec2(-0.500, 0.0), vec2(0.500, 0.625)));
    put(o, trim, box(p, vec2(-0.530, 0.600), vec2(0.530, 0.645)));
    put(o, trim, box(p, vec2(-0.550, -0.02), vec2(0.550, 0.036)));
    bool left = p.x < 0.0, up = p.y > 0.318;
    vec2 lo = vec2(left ? -0.455 : 0.025, up ? 0.340 : 0.055), b = p - lo;
    float room = box(b, vec2(0.0), vec2(0.430, 0.240)), i = up ? (left ? 3.0 : 2.0) : (left ? 0.0 : 1.0);
    float on = smoothstep(i, i + 0.4, u.lit * 4.0);
    vec3 paper = up ? (left ? theme.sky : theme.pink) : (left ? theme.yellow : theme.teal);
    put(o, mix(mix(paper, theme.crust, 0.62), mix(paper, gloss, 0.30), on), room);
    vec3 thing = mix(shade, theme.accent, on), pale = mix(violet, gloss, 0.25 + 0.75 * on);
    float d, e;
    if (up && left) {
        d = min(sdRoundRect(b - vec2(0.205, 0.040), vec2(0.150, 0.030), 0.012), sdRoundRect(b - vec2(0.062, 0.070), vec2(0.016, 0.070), 0.010));
        e = sdRoundRect(b - vec2(0.245, 0.056), vec2(0.116, 0.036), 0.014);
    } else if (up) {
        d = min(box(b, vec2(0.090, 0.055), vec2(0.340, 0.085)), min(box(b, vec2(0.110, 0.0), vec2(0.134, 0.07)), box(b, vec2(0.296, 0.0), vec2(0.320, 0.07))));
        e = abs(length(b - vec2(0.215, 0.150)) - 0.045) - 0.013;
    } else if (left) {
        d = max(abs(b.x - 0.366) - 0.040 + (b.y - 0.110) * 0.32, abs(b.y - 0.140) - 0.032);
        e = min(sdRoundRect(b - vec2(0.180, 0.070), vec2(0.116, 0.050), 0.026), sdRoundRect(b - vec2(0.180, 0.036), vec2(0.146, 0.034), 0.016));
    } else {
        float n = clamp(floor((b.x - 0.020) / 0.048), 0.0, 4.0);
        d = max(b.y - (n + 1.0) * 0.036, max(0.020 - b.x, b.x - 0.260));
        e = box(b, vec2(0.310, 0.0), vec2(0.396, 0.160));
    }
    put(o, pale, max(d, room));
    put(o, thing, max(e, room));
    return o;
}
