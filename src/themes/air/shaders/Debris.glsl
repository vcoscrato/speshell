// What Debris.
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity, time;
    vec2 origin, center;
    float leaves, dust, r0, spin, head, leafSize, turbulence;
    vec4 mask;
    float maskRadius;
    vec4 cLeaf, cLeafBack, cOutline, cDust, cGlint;
} u;
#include "../../fx/shaders/common.glsl"

const int DUST = 24;
const int LEAVES = 16;

vec4 traits(float seed) {
    return vec4(hash(vec2(seed, 1.3)), hash(vec2(seed, 2.9)), hash(vec2(seed, 4.1)), hash(vec2(seed, 6.7)));
}

float progress(vec4 rnd, float rate) {
    return u.head * rate * mix(0.75, 1.3, rnd.x) - 1.5 * rnd.y
         + 0.45 * sin(u.time * mix(0.7, 1.6, rnd.z) + 6.2831853 * rnd.w);
}

vec3 orbit(float seed, vec4 rnd, float uu, float th) {
    float R = u.r0 * mix(0.8, 1.3, rnd.z) * (1.0 + 0.12 * sin(uu * 1.7 + rnd.x * 6.0));
    vec2 pos = u.center + R * vec2(cos(th), sin(th))
             + u.turbulence * vec2(sin(u.time * 1.3 + seed * 2.1) + 0.5 * sin(u.time * 2.9 + seed * 5.3),
                                   cos(u.time * 1.1 + seed * 3.7) + 0.5 * cos(u.time * 3.3 + seed * 1.9));
    return vec3(pos, th + u.spin * 1.5707963);
}
