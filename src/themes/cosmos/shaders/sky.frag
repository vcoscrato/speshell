#version 440
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec2 resolution;
} u;
#include "../../fx/shaders/common.glsl"
#include "../../fx/shaders/landscape.glsl"
#include "../../fx/shaders/sky.glsl"

Air AIR = Air(rgb(255, 233, 210),
        vec3[](rgb(168, 106, 76), rgb(92, 66, 64), rgb(43, 48, 61), rgb(22, 28, 40), rgb(10, 14, 21)),
        vec3[](rgb(246, 223, 202), rgb(138, 100, 86), rgb(58, 51, 58)),
        vec3[](rgb(47, 56, 74), rgb(27, 35, 48), rgb(12, 16, 23)), rgb(169, 205, 245), true);

// A world's edge, close by.
float land(float x, int layer) {
    float f = float(layer);
#ifdef LAUNCHER
    float c = (x - aspect() * 0.42) / (aspect() * 0.75);
    return (0.34 - 0.055 * f) * (1.0 - 0.62 * c * c) + (layer == 1 ? 0.006 * vnoise(vec2(x * 14.0, 2.0)) : 0.0);
#else
    float c = x - aspect() * 0.5 + 0.3 * f;
    return (0.06 + 0.16 * sqrt(max(0.0, 1.0 - c * c / (1.9 + f))) - 0.03 * f + (layer == 1 ? 0.012 * vnoise(vec2(x * 14.0, 2.0)) : 0.0)) * SPREAD.y;
#endif
}

void planet(inout vec3 col, vec2 q, vec2 c, float r, vec3 lit, vec3 night, float bands, float tilt) {
    float e = 1.4 / u.resolution.y / r;
    vec2 p = (q - c) / r, toSun = normalize(sunAt() - c);
    vec2 b = rot(p, tilt);
    float y = b.y + 0.06 * sin(b.x * 3.0 + b.y * 5.0);
    float belts = smoothstep(0.5 - e * bands, 0.5 + e * bands, abs(fract(y * bands * 0.5 + 0.2) - 0.5) * 2.0);
    vec3 day = lit * mix(1.0, 0.80, belts);
    float dusk = 1.0 - smoothstep(1.05 - e, 1.05 + e, length(p - toSun * 0.42));
    float noon = 1.0 - smoothstep(1.05 - e, 1.05 + e, length(p - toSun * 0.68));
    vec3 k = mix(night, mix(mix(night, day, 0.55), day, noon), dusk);
    col = mix(col, k, 1.0 - smoothstep(1.0 - e, 1.0 + e, length(p)));
}

void main() {
    vec2 q = here();
    vec3 col = heaven(q, AIR);
    vec3 copper = rgb(237, 163, 120), blue = rgb(168, 204, 245), pale = rgb(245, 222, 201);
    vec3 copperNight = rgb(41, 33, 43), blueNight = rgb(23, 31, 48), paleNight = rgb(33, 33, 46);
#ifdef LAUNCHER
    planet(col, q, vec2(sunAt().x - 0.74, 0.79), 0.105, copper, copperNight, 4.2, 0.35);
    planet(col, q, vec2(sunAt().x + 0.42, 0.84), 0.065, blue, blueNight, 2.6, -0.3);
    planet(col, q, vec2(1.5, 0.86), 0.03, pale, paleNight, 1.0, 0.0);
#else
    planet(col, q, vec2(0.245, 0.70), 0.085, copper, copperNight, 4.2, 0.35);
    planet(col, q, vec2(1.415, 0.80), 0.050, blue, blueNight, 2.6, -0.3);
    planet(col, q, vec2(1.33, 0.43), 0.017, pale, paleNight, 1.0, 0.0);
#endif
    ground(col, q, AIR);
    fragColor = vec4(col, 1.0);
}
