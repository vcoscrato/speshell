#version 440
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec2 center;
    float reach, which;
} u;
layout(binding = 1) uniform sampler2D cells;
layout(binding = 2) uniform sampler2D ranks;
#include "Shatter.glsl"

const int CELLS = 960;

float releaseOf(float i) {
    float col = mod(i, KX) * CELL + 1.0;
    return abs(texture(cells, vec2((col + 0.5) / (KX * CELL), (floor(i / KX) + 0.5) / N)).z);
}

void main() {
    float i = floor(qt_TexCoord0.x * float(CELLS));
    float found = 0.0;
    if (u.which < 0.5) {
        float mine = releaseOf(i);
        for (int j = 0; j < CELLS; j++) {
            float other = releaseOf(float(j));
            if (other > mine || (other == mine && float(j) < i))
                found += 1.0;
        }
    } else {
        for (int j = 0; j < CELLS; j++) {
            if (texture(ranks, vec2((float(j) + 0.5) / float(CELLS), 0.5)).x == i)
                found = float(j);
        }
    }
    fragColor = vec4(found, 0.0, 0.0, 1.0);
}
