// Overnight's thumb: a mirror ball, which rolls as it goes, its tiles flashing as they come round to
// the light. Under the pointer it is brighter, with a glint.
const vec3 LIGHT = vec3(-0.50, -0.62, 0.60);
const float ROWS = 7.0;

vec4 draw() {
    float R = u.size * 0.5, roll = u.travel / R;
    vec2 p = (pos - u.center) / R;
    float r = length(p);
    vec4 o = vec4(0.0);
    o = over(o, theme.crust, 0.40 * (1.0 - smoothstep(-1.0, 1.6, (length(p - vec2(0.04, 0.10)) - 1.0) * R)));
    // ── The tile here, and which way it faces ──
    float lat = asin(clamp(p.y, -1.0, 1.0)), v = (lat / PI + 0.5) * ROWS, row = min(floor(v), ROWS - 1.0);
    float up = ((row + 0.5) / ROWS - 0.5) * PI, count = floor(ROWS * 2.0 * cos(up) + 0.5);
    float lon = asin(clamp(p.x / max(cos(lat), 1e-3), -1.0, 1.0)), w = (lon - roll) / TAU * count, column = floor(w);
    float turn = (column + 0.5) / count * TAU + roll;
    vec3 n = vec3(cos(up) * sin(turn), sin(up), cos(up) * cos(turn));
    vec2 h = hash2(vec2(mod(column, count), row + 2.0));
    float lit = dot(n, normalize(LIGHT)) + 0.35 * (h.x - 0.5) + 0.22 * u.glow;
    vec3 c = mix(mix(silver, theme.crust, 0.62), silver, smoothstep(-0.25, 0.40, lit));
    // What it mirrors: the room's colors, and now and then the light.
    vec3 room = h.y < 0.22 ? theme.accent : h.y < 0.38 ? rose : h.y < 0.50 ? violet : c;
    c = mix(c, room, 0.60);
    c = mix(c, gloss, max(smoothstep(0.58, 0.95, lit), 0.9 * pow(max(0.0, cos(turn * 2.0 + h.x * TAU)), 24.0)));
    // ── The gaps between the tiles, and the ball's round side ──
    vec2 gap = (0.5 - abs(fract(vec2(w, v)) - 0.5)) * R * vec2(TAU / count * cos(up) * cos(lon), PI / ROWS * cos(lat));
    c = mix(c, theme.crust, 0.42 * (1.0 - smoothstep(0.10, 0.60, min(gap.x, gap.y))));
    c = mix(c, theme.crust, 0.40 * smoothstep(0.72, 1.0, r));
    o = over(o, mix(c, theme.overlay0, 0.60 * u.dim), cover((1.0 - r) * R));
    vec2 g = abs(p - vec2(-0.42, -0.48)) / max(0.80 * u.glow * (1.0 - u.dim), 1e-3);
    return over(o, gloss, u.glow * cover((1.0 - sqrt(g.x) - sqrt(g.y)) * R * 0.36));
}
