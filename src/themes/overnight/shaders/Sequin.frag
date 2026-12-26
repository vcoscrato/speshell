// The sequins on the move: one strip each. They come in as glitter and flip over to the panel;
// leaving, they flip back, let go and flutter down.
varying vec2 face;
flat varying vec2 home;
flat varying float tilt;
flat varying float glitter;
flat varying float show;
flat varying float kind;
flat varying float axis;    // the way it flips over

#ifdef VERTEX
vec2 vertex() {
    vec2 cell = vec2(gl_InstanceID % int(u.columns), gl_InstanceID / int(u.columns)), k = progress(cell);
    home = middle(cell);
    face = vec2(gl_VertexID >> 1, gl_VertexID & 1) * 2.0 - 1.0;
    float h = hash(cell + u.seed + 3.0), g = hash(cell + u.seed + 8.0);
    kind = hash(cell + 21.0);
    axis = hash(cell + 33.0) * PI;
    vec2 at_ = home;
    float size = u.cell * 0.60, spin = 0.0;
    show = 0.0;
    if (k.x >= 1.0 && k.y > 0.0) {
        float t = k.y, gone = max(0.0, t - 0.22) / 0.78;
        tilt = cos(t * PI * mix(3.0, 6.0, h));
        glitter = t < 0.5 / mix(3.0, 6.0, h) ? 0.0 : 1.0;
        vec2 away = (home - panel.zw * 0.5) / panel.w;
        at_ += vec2(away.x * 90.0 + (g - 0.5) * 90.0 + 16.0 * sin(t * 8.0 + h * 9.0), away.y * 40.0 - 80.0 * h) * gone + vec2(0.0, 230.0 * gone * gone);
        size *= mix(1.0, 0.55, gone);
        spin = (g - 0.5) * 7.0 * gone;
        show = 1.0 - smoothstep(0.62, 1.0, t);
    } else if (k.x > 0.0 && k.x < 1.0) {
        float t = k.x, land = 1.0 - pow(1.0 - min(1.0, t / 0.55), 3.0);
        at_ += vec2((g - 0.5) * 60.0, -70.0 * h - 14.0) * (1.0 - land);
        float turn = smoothstep(0.35, 1.0, t) * PI;
        tilt = -cos(turn) * (t < 0.35 ? cos((0.35 - t) * 22.0) : 1.0);
        glitter = turn < PI * 0.5 ? 1.0 : 0.0;
        size *= min(1.0, t / 0.22);
        show = min(1.0, t / 0.12) * caught();
    }
    if (show <= 0.0)
        return vec2(-1e4);
    return panel.xy + at_ + rot(face * size * vec2(1.0, max(abs(tilt), 0.08)), axis + spin);
}
#else
vec4 draw() {
    float r = length(face), round_ = 1.0 - smoothstep(0.86, 1.0, r);
    if (glitter < 0.5) {
        vec2 p = home + rot(face, axis) * u.cell * 0.60;
        if (p.x < 0.0 || p.y < 0.0 || p.x > panel.z || p.y > panel.w)
            return vec4(0.0);
        vec4 c = texture(source, p / panel.zw);
        float shine = pow(1.0 - abs(tilt), 3.0);
        return vec4(mix(c.rgb, gloss * c.a, 0.55 * shine), c.a) * round_ * show;
    }
    vec3 tone = kind < 0.50 ? theme.accent : kind < 0.72 ? violet : kind < 0.88 ? theme.teal : theme.yellow;
    // A dished disc with a hole at its top, bright on the side to the light.
    float lit = dot(rot(face, axis), vec2(-0.6, -0.8));
    vec3 c = mix(tone, theme.crust, 0.35 * (1.0 - smoothstep(-0.9, 0.1, lit)));
    c = mix(c, gloss, 0.45 * smoothstep(0.35, 0.9, lit) + 0.75 * pow(abs(tilt), 10.0) * step(0.55, kind * 1.7 - floor(kind * 1.7)));
    c = mix(c, theme.crust, 0.6 * (1.0 - smoothstep(0.10, 0.17, length(face - vec2(0.0, -0.55)))));
    return vec4(c, 1.0) * round_ * show;
}
#endif
