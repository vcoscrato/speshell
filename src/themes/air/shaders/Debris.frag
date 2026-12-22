// Specks of dust and leaves circling with the wind, each in a diamond of its own that fits it.
const int DUST = 24;
#define leaf_back mix(theme.accent, theme.crust, 0.25)
#define outline mix(theme.crust, theme.accent, 0.3)

flat varying vec4 piece;    // center, angle, and 1 for a leaf
flat varying vec3 shape;    // length, a leaf's angle, and its flip

#ifdef VERTEX
vec4 traits(float seed) {
    return vec4(hash(vec2(seed, 1.3)), hash(vec2(seed, 2.9)), hash(vec2(seed, 4.1)), hash(vec2(seed, 6.7)));
}

float progress(vec4 rnd, float rate) {
    return u.head * rate * mix(0.75, 1.3, rnd.x) - 1.5 * rnd.y
         + 0.45 * sin(time * mix(0.7, 1.6, rnd.z) + 6.2831853 * rnd.w);
}

vec3 orbit(float seed, vec4 rnd, float uu) {
    float th = 6.2831853 * rnd.w + u.spin * uu;
    float R = u.r0 * mix(0.8, 1.3, rnd.z) * (1.0 + 0.12 * sin(uu * 1.7 + rnd.x * 6.0));
    vec2 at = u.center + R * vec2(cos(th), sin(th))
            + u.turbulence * vec2(sin(time * 1.3 + seed * 2.1) + 0.5 * sin(time * 2.9 + seed * 5.3),
                                  cos(time * 1.1 + seed * 3.7) + 0.5 * cos(time * 3.3 + seed * 1.9));
    return vec3(at, th + u.spin * 1.5707963);
}

vec2 vertex() {
    float half_size;
    if (gl_InstanceID < DUST) {
        float i = float(gl_InstanceID), seed = i + 100.0;
        if (i >= u.dust)
            return vec2(-64.0);
        vec4 rnd = traits(seed);
        shape = vec3(mix(7.0, 20.0, hash(vec2(i, 9.1))), 0.0, 0.0);
        piece = vec4(orbit(seed, rnd, progress(rnd, 1.6)), 0.0);
        half_size = shape.x + 4.0;
    } else {
        float i = float(gl_InstanceID - DUST);
        if (i >= u.leaves)
            return vec2(-64.0);
        vec4 rnd = traits(i);
        vec3 o = orbit(i, rnd, progress(rnd, 1.0));
        float turning = o.z + time * mix(-4.5, 4.5, hash(vec2(i, 3.3))) + 6.2831853 * hash(vec2(i, 8.8));
        float flip = cos(time * mix(2.0, 5.5, hash(vec2(i, 5.5))) + i * 1.7);
        shape = vec3(u.leaf_size * mix(0.7, 1.2, hash(vec2(i, 7.7))), turning, flip);
        piece = vec4(o, 1.0);
        half_size = shape.x * 1.4832 + 1.0;
    }
    // Top, left, right, bottom.
    const vec2 CORNERS[4] = vec2[](vec2(0.0, -1.0), vec2(-1.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0));
    return piece.xy + CORNERS[gl_VertexID] * half_size * 1.4143;
}
#else
vec4 draw() {
    float keep = 1.0;
    if (u.mask.z > 0.0)
        keep = cover(sdRoundRect(pos - u.mask.xy - u.mask.zw * 0.5, u.mask.zw * 0.5, u.mask_radius) - 2.0);
    vec2 rel = pos - piece.xy;
    if (piece.w < 0.5) {
        vec2 dir = vec2(cos(piece.z), sin(piece.z));
        float along = dot(rel, dir), across = abs(dot(rel, vec2(-dir.y, dir.x)));
        float w = 1.8 * clamp(0.5 + along / shape.x, 0.15, 1.0);
        float d = max(abs(along) - shape.x, 0.0);
        return vec4(theme.rosewater, 1.0) * cover(w - length(vec2(d, across))) * 0.75 * keep;
    }
    float L = shape.x, ang = shape.y, flip = shape.z;
    float thin = max(abs(flip), 0.16);
    vec2 q = vec2(cos(ang) * rel.x + sin(ang) * rel.y, -sin(ang) * rel.x + cos(ang) * rel.y);
    float W = L * 0.45;
    float x = q.x / L;
    float edge = (W * (1.0 - x * x) - abs(q.y) / thin) * thin;
    edge = min(edge, (1.0 - abs(x)) * L * 0.6);
    float stem = 0.9 - length(vec2(max(q.x - L * 1.3, 0.0) + max(L * 0.95 - q.x, 0.0), q.y));
    float body = cover(edge);
    float drawn = max(cover(edge + 1.6), cover(stem));
    vec3 face = flip > 0.0 ? theme.accent : leaf_back;
    face = mix(face, mix(face, theme.text, 0.28), cover(q.y * sign(flip) - W * 0.25 * (1.0 - x * x)));
    face = mix(face, outline, cover(0.8 - abs(q.y)) * step(abs(q.x), L * 0.85) * thin);
    return vec4(mix(outline, face, body), 1.0) * drawn * keep;
}
#endif
