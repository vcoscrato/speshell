// What the stones, dust and motes round the open launcher share.
#define ground (panel.y + panel.w)

float held() { return clamp(u.lift * 1.4, 0.0, 1.0) * (1.0 - u.fall); }

vec2 panelCenter() { return panel.xy + panel.zw * 0.5; }

mat2 rot(float a) {
    float cs = cos(a), sn = sin(a);
    return mat2(cs, sn, -sn, cs);
}

#ifdef VERTEX
// A corner of `box`, by its left top and right bottom.
vec2 cornerOf(vec4 box) { return mix(box.xy, box.zw, vec2(gl_VertexID & 1, gl_VertexID >> 1)); }
#else
vec4 chip(vec2 o, float size, float ang, float seed, vec2 light, vec3 lit, vec3 shade) {
    vec2 lp = rot(ang) * o;
    float d = -1e3;
    for (int k = 0; k < 5; k++) {
        float fk = float(k);
        float th = (fk + 0.4 * hash(vec2(seed, fk))) * 1.2566371;
        d = max(d, dot(lp, vec2(cos(th), sin(th))) - size * (0.8 + 0.35 * hash(vec2(fk, seed))));
    }
    vec3 c = mix(shade, lit, cover(dot(o, light) / max(size, 1.0) + 0.1));
    return vec4(mix(stone_edge, c, cover(-d - 1.0)), cover(-d + 0.6));
}

// Only outside the panel, and inside the draw's rectangle.
float shown() {
    vec2 inside = step(0.0, uv) * step(uv, vec2(1.0));
    return cover(sdRoundRect(pos - panelCenter(), panel.zw * 0.5, 10.0) - 2.0) * inside.x * inside.y;
}
#endif
