// What LauncherTransition.
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec2 origin;
    vec4 rect;
    float radius, time, open, leave, exitTime, topRuns, swags, bulbs, hangStart, hangGap;
    vec4 cWire, cWireLit, cSocket, cSocketLit, cBulb0, cBulb1, cBulb2, cBulb3, cBulb4, cGlint, cDark, cSnow;
    vec4 cSnowShade, cSnowLit;
} u;
#include "../../fx/shaders/common.glsl"

const int FAR = 64;
const int MID = 40;
const int WIRE = 560;
const int BULBS = 128;
const int PUFFS = 28;
const int NEAR = 22;
const int ROWS = 3 * (FAR + MID) + WIRE + 3 * (BULBS + 1 + BULBS + PUFFS + NEAR);

const float BULB = 12.0;
const float GLASS = 7.4;

vec2 halfSize() { return 0.5 * u.rect.zw; }
vec2 center() { return u.rect.xy + 0.5 * u.rect.zw; }
float rad() { return min(u.radius, 0.5 * min(u.rect.z, u.rect.w)); }
