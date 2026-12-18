#version 440
// The captured panel as a stone slab pushed up out of the ground.
layout(location = 0) in vec4 v;
layout(location = 1) in vec4 piece;
layout(location = 2) in vec4 ray0;
layout(location = 3) in vec4 ray1;
layout(location = 4) in vec4 ray2;
layout(location = 5) in vec4 ray3;
layout(location = 6) in vec4 bends;
layout(location = 7) in vec4 edges0;
layout(location = 8) in vec4 edges1;
layout(location = 9) in float altitude;
layout(location = 0) out vec4 fragColor;
layout(binding = 1) uniform sampler2D source;
#include "LauncherTransition.glsl"

const vec2 LIGHT = vec2(-0.55, -0.83);

float slabDist(vec2 q, vec2 c) {
    float chip = (vnoise(q / 9.0) - 0.5) * 7.0 + (vnoise(q / 3.5 + 4.0) - 0.5) * 2.0;
    return sdRoundRect(q - c, u.panel.zw * 0.5, 3.0) + max(chip, 0.0);
}

vec3 stone(vec2 q, vec2 c, float d) {
    float layer = (q.y - u.panel.y) / 26.0 + 0.35 * sin(q.x / 120.0 + 1.3) + 0.5 * fbm(q / vec2(160.0, 50.0));
    float id = floor(layer);
    float hs = hash(vec2(id, 3.7));
    vec3 col = hs < 0.35 ? mix(u.cMid.rgb, u.cDark.rgb, 0.18)
             : hs < 0.75 ? u.cMid.rgb : mix(u.cMid.rgb, u.cLight.rgb, 0.16);
    col = mix(col, mix(col, u.cDark.rgb, 0.3), 1.0 - band(fract(layer), 0.06));
    vec2 gc = floor(q / 5.0);
    col = mix(col, mix(col, u.cDark.rgb, 0.22), step(0.975, hash(gc + 1.3)));
    col = mix(col, mix(col, u.cLight.rgb, 0.2), step(0.985, hash(gc + 8.1)));
    vec2 w = abs(q - c) - u.panel.zw * 0.5;
    vec2 n = w.x > w.y ? vec2(sign(q.x - c.x), 0.0) : vec2(0.0, sign(q.y - c.y));
    float facing = dot(n, LIGHT);
    float bevel = cover(5.0 + d);
    col = mix(col, facing > 0.0 ? mix(u.cMid.rgb, u.cLight.rgb, 0.7) : mix(u.cMid.rgb, u.cDark.rgb, 0.7), bevel);
    float g = abs(d + 13.0);
    col = mix(col, u.cDark.rgb, cover(1.1 - g));
    col = mix(col, mix(u.cMid.rgb, u.cLight.rgb, 0.55), cover(0.8 - abs(d + 14.8)) * step(facing, 0.0));
    col = mix(col, mix(u.cMid.rgb, u.cLight.rgb, 0.55), cover(0.8 - abs(d + 11.2)) * step(0.0, facing));
    // A recessed mountain seal at the point where the slab will split.
    vec2 seal = q - impact();
    float r = min(54.0, u.panel.w * 0.23);
    float dist = length(seal);
    float ridge = min(abs(seal.x + 0.16 * r) - 0.32 * r, abs(seal.x - 0.37 * r) - 0.08 * r);
    float peak = max(abs(seal.y - ridge) * 0.71, abs(seal.y - 0.04 * r) - 0.35 * r);
    float floorLine = max(abs(seal.y - 0.39 * r), abs(seal.x) - 0.86 * r);
    float sun = length(seal - vec2(0.29, -0.33) * r) - 0.11 * r;
    float mark = min(min(peak, floorLine), min(sun, abs(dist - r)));
    col = mix(col, u.cDark.rgb, cover(3.8 - mark));
    col = mix(col, u.cLight.rgb, cover(1.75 - mark));
    return col;
}

float crack(vec2 o, vec4 ray, float bend0, float fi, float grow) {
    vec2 dir = ray.xy;
    float L = ray.z;
    vec2 side = vec2(-dir.y, dir.x);
    float along = dot(o, dir);
    float across = dot(o, side);
    float reach = L * grow;
    if (along < -12.0 || along > reach + 12.0 || abs(across) > 24.0 + 0.3 * reach)
        return 1e3;
    float bend = (zig(along / 34.0, fi) * 16.0 + zig(along / 9.0, fi + 7.0) * 4.0) * smoothstep(0.0, 18.0, along);
    float main_ = along > 0.0 && along < reach ? abs(across - bend) : 1e3;
    float d = main_ - 1.4 * (1.0 - along / max(L, 1.0));
    float at = abs(ray.w);
    vec2 bdir = mat2(0.7648422, 0.6442177 * sign(ray.w), -0.6442177 * sign(ray.w), 0.7648422) * dir;
    vec2 bo = o - dir * at - side * bend0;
    float bal = dot(bo, bdir);
    float bac = dot(bo, vec2(-bdir.y, bdir.x)) - zig(bal / 20.0, fi + 3.0) * 8.0 * smoothstep(0.0, 10.0, bal);
    float breach = (reach - at) * 0.6;
    if (bal > 0.0 && bal < breach)
        d = min(d, abs(bac) - 0.6 * (1.0 - bal / max(L * 0.6, 1.0)));
    return d;
}

float landingCracks(vec2 q, float grow) {
    vec2 o = q - impact();
    return min(min(crack(o, ray0, bends.x, 0.0, grow), crack(o, ray1, bends.y, 1.0, grow)),
               min(crack(o, ray2, bends.z, 2.0, grow), crack(o, ray3, bends.w, 3.0, grow)));
}

vec4 crumbAt(vec2 p) {
    vec2 o = rot(p - piece.xy, piece.z);
    float dc = max(max(abs(o.x), abs(o.y) * 1.3), (o.x + o.y) * 0.8) - piece.w;
    vec4 col = over(vec4(0.0), u.cEdge.rgb, cover(-dc + 0.9) * v.w);
    return over(col, o.y < 0.0 ? mix(u.cMid.rgb, u.cLight.rgb, 0.5) : u.cMid.rgb, cover(-dc) * v.w);
}

void main() {
    float aboveGround = smoothstep(-0.75, 0.75, altitude);
    vec2 c = u.panel.xy + u.panel.zw * 0.5;
    if (v.z < 0.5) {
        vec2 q = v.xy - u.offset;
        float d = sdRoundRect(q - c, u.panel.zw * 0.5, u.radius);
        fragColor = texture(source, clamp((q - u.panel.xy) / u.panel.zw, 0.0, 1.0)) * cover(-d) * aboveGround * u.qt_Opacity;
        return;
    }
    if (v.z < 1.5) {
        fragColor = crumbAt(v.xy) * aboveGround * u.qt_Opacity;
        return;
    }
    vec4 pair = min(edges0, edges1);
    float edge = min(min(pair.x, pair.y), min(pair.z, pair.w));
    if (edge < 0.0 || altitude < -1.0) discard;
    vec2 q = v.xy;
    float d = slabDist(q, c);
    if (d > 1.5) discard;
    vec3 sc = stone(q, c, d);
    float crackD = u.cracks > 0.0 ? landingCracks(q, u.cracks) : 1e3;
    sc = mix(sc, u.cLight.rgb, cover(2.6 - crackD) * 0.36);
    sc = mix(sc, u.cEdge.rgb, cover(1.1 - crackD));
    // Chiseled faces catch light on the upper left. The opposite edge
    // darkens as the pieces turn and the slab loses its flat silhouette.
    float open = piece.z;
    float facing = dot(q - piece.xy, LIGHT);
    float bevel = cover(2.0 + 5.0 * open - edge);
    vec3 face = mix(sc, u.cDark.rgb, v.w * 0.48 + 0.14 * piece.w);
    vec3 bevelCol = facing > 0.0 ? u.cLight.rgb : u.cDark.rgb;
    face = mix(face, bevelCol, 0.76 * bevel);
    face = mix(face, u.cEdge.rgb, cover(1.05 - edge));
    float alpha = cover(-d) * aboveGround * (1.0 - smoothstep(0.82, 1.0, v.w));
    fragColor = vec4(mix(sc, face, open), 1.0) * alpha * u.qt_Opacity;
}
