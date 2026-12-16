#version 440
// Frost over the old wallpaper, thawing onto the new, read from the table the frost pass worked out.
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec2 resolution;
    float time, seed, thawEnd;
    vec4 cIce, cSnow, cShade, cGlint;
} u;
layout(binding = 1) uniform sampler2D field;
layout(binding = 2) uniform sampler2D outgoing;
layout(binding = 3) uniform sampler2D incoming;
#include "../../fx/shaders/common.glsl"

float S;
const vec2 LIGHT = vec2(-0.6, -0.8);

vec3 scatter(sampler2D img, vec2 uv, float lod) {
    vec2 o = vec2(3.0, 2.0) / u.resolution * exp2(lod - 3.0);
    return 0.5 * (textureLod(img, uv + o, lod).rgb + textureLod(img, uv - o, lod).rgb);
}

void main() {
    vec2 uv = qt_TexCoord0;
    vec2 p = uv * u.resolution;
    S = u.resolution.y / 1080.0;
    float t = u.time;
    vec2 px = 1.0 / u.resolution;
    vec4 f = texture(field, uv);
    float tf = f.r, h = f.g, tt = min(f.b + 1.0 + 0.06 * h, u.thawEnd);
    float hl = texture(field, uv + LIGHT * 1.5 * S * px).g;
    vec4 fx = texture(field, uv + vec2(4.0 * S, 0.0) * px);
    vec4 fy = texture(field, uv + vec2(0.0, 4.0 * S) * px);
    vec2 gt = vec2(fx.b - f.b, fy.b - f.b) / (4.0 * S);
    float age = t - tf;
    float melt = t - tt;
    float thick = age + 2.0 * max(t - 0.7, 0.0);
    float swap = smoothstep(0.5, 0.72, thick);
    float lod = 4.2 + log2(S);
    vec3 behind = mix(scatter(outgoing, uv, lod), scatter(incoming, uv, lod), swap);
    vec3 sharp = swap < 1.0 ? texture(outgoing, uv).rgb : vec3(0.0);
    vec3 col = mix(sharp, mix(behind, u.cIce.rgb, 0.3), 0.35 * band(age, -0.1) * (1.0 - swap));
    float dens = 0.5 + 0.14 * band(thick, 0.25) + 0.12 * band(thick, 0.6);
    vec3 frost = mix(behind, u.cIce.rgb, dens);
    float fern = band(h, 0.05);
    vec3 fc = mix(frost, u.cSnow.rgb, 0.55 + 0.25 * band(h, 0.6));
    fc = mix(fc, u.cGlint.rgb, 0.8 * band(h - hl, 0.04) * band(h, 0.3));
    fc = mix(fc, u.cShade.rgb, 0.45 * band(hl - h, 0.05));
    frost = mix(frost, fc, fern);
    frost = mix(frost, u.cGlint.rgb, 0.7 * fern * (1.0 - band(age, 0.12)));
    float cs = 44.0 * S;
    vec2 g = floor(p / cs);
    vec2 gc = (g + 0.3 + 0.4 * hash2(g + u.seed * 50.0)) * cs;
    vec4 gf = texture(field, gc * px);
    float ga = (t - gf.r) / 0.45;
    if (hash(g + u.seed * 70.0) < 0.4 && gf.g > 0.35 && ga > 0.0 && ga < 1.0 && t < gf.b + 0.95) {
        vec2 q = abs(rot(p - gc, 0.3 * hash(g + 3.0)));
        float R = mix(4.0, 9.0, hash(g + 5.0)) * S * sin(PI * ga);
        float star = pow(q.x, 0.6) + pow(q.y, 0.6) - pow(R, 0.6);
        frost = mix(frost, u.cGlint.rgb, 0.95 * cover(-star));
    }
    float gl = max(length(gt), 1e-4);
    float edge = melt / gl;
    vec3 slush = mix(texture(incoming, uv).rgb, u.cIce.rgb, 0.55);
    frost = mix(frost, slush, 0.4 * band(melt, -0.14) + 0.35 * band(melt, -0.06));
    vec2 nrm = -gt / gl;
    float wet = 1.0 - smoothstep(0.0, min(0.2, u.thawEnd + 0.12 - tt), melt);
    float clearA = cover(edge);
    float rimD = edge;
    vec2 off = nrm * 4.0 * S * wet * exp(-max(rimD, 0.0) / (8.0 * S));
    vec3 glass = texture(incoming, uv - off * px).rgb;
    glass = mix(glass, u.cIce.rgb, 0.2 * wet * (1.0 - band(rimD, 7.0 * S)) + 0.04 * wet);
    float rim = cover(1.8 * S - abs(rimD - 1.0 * S)) * wet;
    glass = mix(glass, u.cGlint.rgb, rim * (dot(nrm, LIGHT) < -0.1 ? 0.6 : 0.25));
    float frostA = cover(age);
    col = mix(col, frost, frostA);
    col = mix(col, glass, clearA * frostA + (1.0 - frostA) * swap);
    float shown = max(1.0 - clearA, wet);
    fragColor = vec4(col, 1.0) * shown * u.qt_Opacity;
}
