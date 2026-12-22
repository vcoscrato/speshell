// A crack along the ground line with cel-shaded dust puffs billowing along it, then the rock chips flung
// from it.
#define dirt mix(stone_mid, stone_light, 0.55)
#define soil mix(theme.base, theme.peach, 0.1)

const int PUFFS = 9;
#define origin (panel.xy + panel.zw * vec2(0.5, 1.0))
#define spread (panel.z * 0.5)

flat varying vec4 chip;    // middle, angle and size, 0 for the crack and its dust
flat varying float fade;
flat varying vec3 puffs[PUFFS];

float grown() { return 1.0 - pow(1.0 - u.dust, 2.5); }

#ifdef VERTEX
vec3 puff(float fi) {
    float grow = grown();
    float x = origin.x + (fi / 8.0 - 0.5) * 2.0 * spread + (hash(vec2(fi, 4.0)) - 0.5) * 60.0;
    float r = mix(8.0, 20.0 + 26.0 * hash(vec2(fi, 5.0)), grow);
    return vec3(x + (x - origin.x) * 0.35 * grow, origin.y - r * 0.4 - 46.0 * grow * hash(vec2(fi, 6.0)), r);
}

vec4 chipAt(float fi) {
    vec2 h = hash2(vec2(fi, 9.0));
    vec2 start = vec2(origin.x + (h.x - 0.5) * 1.6 * u.crack_len, origin.y);
    vec2 vel = vec2((h.x - 0.5) * 420.0, -380.0 - 260.0 * h.y);
    vec2 pos = start + vel * u.burst + vec2(0.0, 1400.0) * u.burst * u.burst * 0.5;
    return vec4(pos, u.burst * (h.y - 0.5) * 16.0, 4.0 + 8.0 * hash(vec2(fi, 11.0)));
}

vec2 vertex() {
    vec4 box = vec4(0.0);
    chip = vec4(0.0);
    if (gl_InstanceID > 0) {
        chip = chipAt(float(gl_InstanceID - 1));
        fade = 1.0 - smoothstep(0.8, 1.2, u.burst);
        if (u.burst > 0.0 && u.burst < 1.2)
            box = vec4(chip.xy - 20.0, chip.xy + 20.0);
    } else {
        bool dusty = u.dust > 0.0 && u.dust < 1.0;
        float w = max(u.crack_len, dusty ? 1.35 * spread + 110.0 : 0.0);
        if (dusty || u.crack_open > 0.0)
            box = vec4(origin.x - w, origin.y - (dusty ? 130.0 : 24.0), origin.x + w, origin.y + (dusty ? 48.0 : 24.0));
        for (int i = 0; i < PUFFS; i++)
            puffs[i] = puff(float(i));
    }
    box = vec4(max(box.xy, u.rect.xy), min(box.zw, u.rect.xy + u.rect.zw));
    if (box.z <= box.x || box.w <= box.y)
        return vec2(-64.0);
    return mix(box.xy, box.zw, vec2(gl_VertexID & 1, gl_VertexID >> 1));
}
#else
void addPuff(vec2 p, vec3 c, float fi, float grow, inout float cover_, inout float shade) {
    vec2 rel = p - c.xy;
    float r = c.z;
    if (dot(rel, rel) > pow(r * 1.32 + 4.0, 2.0))
        return;
    float ang = atan(rel.y, rel.x);
    float lumps = (vnoise(vec2(ang * 2.2 + fi * 7.0, grow)) - 0.5) * 0.45 * r
                + (vnoise(vec2(ang * 6.0 + fi * 3.0, 0.0)) - 0.5) * 0.18 * r;
    float d = length(rel) - r - lumps;
    float k = cover(-d);
    cover_ = max(cover_, k);
    shade = max(shade, k * cover(rel.y - r * 0.2));
}

vec4 rockChip(vec2 p) {
    float ang = chip.z, size = chip.w;
    vec2 lp = mat2(cos(ang), -sin(ang), sin(ang), cos(ang)) * (p - chip.xy);
    float d = max(max(abs(lp.x) - size, abs(lp.y) - size * 0.7), (lp.x + lp.y) * 0.75 - size * 0.55);
    float face = cover(-d) * fade;
    float rim = cover(-d + 1.5) * fade;
    vec3 col = mix(soil * rim, lp.y < 0.0 ? dirt : stone_mid, face);
    return vec4(col, rim);
}

vec4 draw() {
    vec2 p = pos;
    if (chip.w > 0.0)
        return rockChip(p);
    vec3 col = vec3(0.0);
    float a = 0.0;
    if (u.dust > 0.0 && u.dust < 1.0) {
        float cover_ = 0.0, shade = 0.0;
        float grow = grown();
        for (int i = 0; i < PUFFS; i++)
            addPuff(p, puffs[i], float(i), grow, cover_, shade);
        float thin = 1.0 - smoothstep(0.3, 0.75, u.dust);
        a = cover_ * thin * 0.55;
        col = mix(dirt, stone_mid, shade) * a;
    }
    float dx = abs(p.x - origin.x);
    if (abs(p.y - origin.y) < 24.0 && dx < u.crack_len) {
        float along = clamp(1.0 - dx / max(u.crack_len, 1.0), 0.0, 1.0);
        float seamY = origin.y + (vnoise(vec2(p.x / 26.0, 1.0)) - 0.5) * 9.0 + (vnoise(vec2(p.x / 8.0, 2.0)) - 0.5) * 4.0;
        float w = u.crack_open * 5.0 * pow(along, 0.4);
        float shut = smoothstep(0.0, 0.15, u.crack_open);
        float seam = cover(w - abs(p.y - seamY)) * step(0.001, along) * shut;
        float lip = cover(w + 2.0 * u.crack_open - abs(p.y - seamY - 2.0)) * step(0.001, along) * (1.0 - seam) * shut;
        col = mix(col, dirt, lip * 0.8);
        a = max(a, lip * 0.8);
        col = mix(col, soil, seam);
        a = max(a, seam);
    }
    return vec4(col, a);
}
#endif
