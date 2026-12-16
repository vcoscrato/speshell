// What the earth wallpaper transition's falling pieces share: WallpaperTransition.
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec2 resolution, center;
    float time, reach, kind, slots;
    vec2 chipGrid;
    vec4 cCrack, cLip, cDust, cDustShade;
} u;
layout(binding = 1) uniform sampler2D source;
layout(binding = 2) uniform sampler2D cells;
layout(binding = 3) uniform sampler2D chips;
layout(binding = 4) uniform sampler2D cellMap;
layout(binding = 5) uniform sampler2D crackMap;
layout(binding = 6) uniform sampler2D order;
#include "Shatter.glsl"

vec4 cellData(vec2 c, float k) {
    vec2 w = wrapId(c);
    float col = clamp(w.x - X0, 0.0, KX - 1.0) * CELL + k;
    return textureLod(cells, vec2((col + 0.5) / (KX * CELL), (w.y + 0.5) / N), 0.0);
}

vec4 chipData(vec2 c, float k) {
    vec2 i = c - CHIP_X0;
    return textureLod(chips, vec2((i.x * CHIP + k + 0.5) / (u.chipGrid.x * CHIP), (i.y + 0.5) / u.chipGrid.y), 0.0);
}

vec2 shardOffset(vec2 pivot, float k, out float s) {
    vec2 pd = pivot - u.center;
    float pr = length(pd);
    float cell = pr * TAU / N;
    float kk = min(k, 1.0);
    float rise = sin(clamp(kk / 0.18, 0.0, 1.0) * 3.1415927) * 0.1;
    float fall = pow(max(kk - 0.12, 0.0) / 0.88, 2.0) * 2.0;
    s = 1.0 - 0.14 * k - 0.86 * smoothstep(0.6, 1.0, k);
    return vec2(0.0, (fall - rise) * cell) + pd / max(pr, 1.0) * cell * 0.25 * kk;
}
