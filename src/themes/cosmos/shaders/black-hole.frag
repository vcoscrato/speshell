#version 440
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec2 resolution;
} u;
#include "../../fx/shaders/common.glsl"

// A black hole with a thin disc of hot gas about it, above a world lit by the disc. Each pixel's
// ray is bent as the hole's mass bends light, so the disc's far side shows over and under it.

vec3 rgb(float r, float g, float b) { return vec3(r, g, b) / 255.0; }

float dustNoise(vec2 p) {
    float a = 0.5, s = 0.0;
    for (int i = 0; i < 4; i++) {
        s += a * vnoise(p);
        p = p * 2.03 + 7.1;
        a *= 0.5;
    }
    return s;
}

const float INNER = 2.25, OUTER = 11.5;  // the disc, in the hole's radii

float streaks(float r, float phi, float k, float seed) {
    float seam = smoothstep(PI - 0.9, PI, phi);
    return mix(dustNoise(vec2(r * k, phi * 0.9 + seed)), dustNoise(vec2(r * k, (phi - TAU) * 0.9 + seed)), seam);
}

vec3 heat(float v) {
    const vec3 TONES[8] = vec3[](vec3(38, 18, 17), vec3(74, 34, 25), vec3(120, 56, 36), vec3(170, 88, 54),
                                 vec3(210, 126, 84), vec3(238, 168, 128), vec3(255, 214, 180), vec3(255, 244, 232));
    return TONES[int(clamp(v, 0.0, 0.999) * 8.0)] / 255.0;
}

vec4 disc(float r, float phi, float front) {
    float t = (r - INNER) / (OUTER - INNER);
    if (t < 0.0 || t > 1.0)
        return vec4(0.0);
    float ph = mod(phi + 1.6 * log(r) + PI, TAU) - PI;
    float wide = streaks(r, ph, 2.1, 3.0), fine = streaks(r, ph, 6.5, 9.0);
    float v = 1.01 - 0.95 * pow(t, 0.62) + (wide - 0.47) * 0.95 + (fine - 0.47) * 0.38 + 0.13 * cos(phi - 2.6) - 0.15 * front;
    float inside = step(t * 1.25 - 0.42, streaks(r, ph, 2.8, 21.0) * 1.05) * step(0.012, t + 0.02 * fine);
    return vec4(heat(v), inside * (t > 0.72 ? 0.92 : 1.0));
}

vec3 stars(vec3 col, vec2 q, float size, float keep, float seed, float largest) {
    vec2 g = floor(q / size);
    if (hash(g + seed + 3.7) > keep)
        return col;
    vec2 c = (g + 0.2 + 0.6 * vec2(hash(g + seed), hash(g + seed + 17.3))) * size;
    float h = hash(g + seed + 9.1), r = largest * mix(0.35, 1.0, h * h);
    vec3 tint = h < 0.6 ? rgb(246, 238, 230) : h < 0.82 ? rgb(169, 205, 245) : rgb(238, 176, 136);
    return mix(col, tint, (1.0 - smoothstep(r - 0.0005, r + 0.0005, length(q - c))) * mix(0.45, 1.0, h));
}

vec3 glint(vec3 col, vec2 q, vec2 c, float r, vec3 tint) {
    vec2 d = abs(q - c);
    float l = length(q - c), ray = r * 7.0;
    col = mix(col, tint, step(l, r * 3.0) * 0.12);
    float rays = max(step(d.y, r * 0.22 * (1.0 - d.x / ray)) * step(d.x, ray), step(d.x, r * 0.22 * (1.0 - d.y / ray)) * step(d.y, ray));
    return mix(mix(col, rgb(246, 238, 230), rays), rgb(255, 250, 244), step(l, r));
}

vec3 space(vec2 q, vec2 hole) {
    vec2 along = rot(q - hole, 0.33);
    float n = dustNoise(q * 1.5 + 4.0) * 0.75 + dustNoise(q * 4.0) * 0.25;
    float b = floor((n * 1.15 - length(q - hole) * 0.16 + 0.08) * 7.0) / 7.0;
    vec3 col = mix(rgb(8, 11, 17), rgb(27, 36, 51), clamp(b * 1.35, 0.0, 1.0));
    // Copper dust along the disc.
    float dust = dustNoise(vec2(along.x * 0.9 + 2.0, along.y * 3.2)) - abs(along.y) * 0.85 - 0.20;
    col = mix(col, rgb(46, 28, 28), step(0.10, dust) * 0.55);
    col = mix(col, rgb(70, 38, 32), step(0.19, dust) * 0.5);
    col = stars(col, q, 0.022, 0.30, 1.0, 0.0011);
    col = stars(col, q, 0.05, 0.35, 5.0, 0.0018);
    col = stars(col, q, 0.13, 0.4, 11.0, 0.0027);
    vec3 warm = rgb(238, 176, 136), cold = rgb(169, 205, 245);
    col = glint(col, q, vec2(0.21, 0.80), 0.0034, warm);
    col = glint(col, q, vec2(0.43, 0.35), 0.0026, cold);
    col = glint(col, q, vec2(1.62, 0.88), 0.0036, cold);
    col = glint(col, q, vec2(0.10, 0.50), 0.0024, cold);
    return glint(col, q, vec2(0.62, 0.93), 0.0024, warm);
}

vec3 hole(vec3 col, vec2 q, vec2 center) {
    const float FAR = 24.0, TILT = 0.155;
    vec2 s = rot(q - center, 0.33) / 1.52;
    vec3 p = vec3(0.0, FAR * sin(TILT), -FAR * cos(TILT));
    vec3 ahead = normalize(-p), side = vec3(1.0, 0.0, 0.0), up = cross(ahead, side);
    vec3 v = normalize(ahead + s.x * side + s.y * up);
    float h2 = dot(cross(p, v), cross(p, v)), nearest = 1e3;
    bool caught = false;
    vec4 gas = vec4(0.0);
    for (int i = 0; i < 340; i++) {
        float r = length(p);
        nearest = min(nearest, r);
        if (r < 1.02) {
            caught = true;
            break;
        }
        if (r > FAR + 2.0 && dot(p, v) > 0.0)
            break;
        float dt = clamp(r * 0.055, 0.03, 0.9);
        vec3 middle = p + v * dt * 0.5, vm = v - 0.75 * h2 * p / pow(r, 5.0) * dt;
        vec3 next = p + vm * dt;
        v -= 1.5 * h2 * middle / pow(length(middle), 5.0) * dt;
        if (p.y * next.y < 0.0) {
            vec3 x = mix(p, next, p.y / (p.y - next.y));
            float away = length(x.xz);
            vec4 d = disc(away, atan(x.z, x.x), smoothstep(-0.15, 0.95, -x.z / away));
            gas += (1.0 - gas.a) * d.a * vec4(d.rgb, 1.0);
            if (gas.a > 0.99)
                break;
        }
        p = next;
    }
    vec3 behind = caught ? rgb(4, 5, 8) : nearest < 1.72 ? rgb(255, 236, 216) : col;
    if (!caught && gas.a < 0.5) {
        float b = sqrt(h2);
        behind = mix(behind, rgb(238, 164, 124), 0.10 * step(b, 3.6) + 0.07 * step(b, 4.4) + 0.05 * step(b, 5.6));
    }
    return behind * (1.0 - gas.a) + gas.rgb;
}

vec3 world(vec3 col, vec2 q, float aspect) {
    const float R = 2.24;
    vec2 w = q - vec2(aspect * 0.93, -2.02);
    float d = length(w) - R, around = atan(w.x, w.y), lit = exp(-pow((around + 0.24) / 0.34, 2.0));
    if (d > 0.0) {
        col = mix(col, rgb(30, 52, 82), 0.50 * step(d, 0.022 + 0.075 * lit));
        col = mix(col, rgb(62, 103, 150), 0.55 * step(d, 0.012 + 0.040 * lit));
        col = mix(col, rgb(140, 190, 232), 0.75 * step(d, 0.005 + 0.018 * lit));
        return mix(col, rgb(244, 250, 255), step(d, 0.0012 + 0.0062 * lit));
    }
    float deep = -d, x = around * R;
    float cloud = dustNoise(vec2(x * 5.0, deep * 26.0 + x * 3.0)) * 0.7 + dustNoise(vec2(x * 16.0, deep * 60.0)) * 0.3;
    float v = 0.62 * exp(-deep * 7.0) * (0.35 + 0.65 * lit) + (cloud - 0.45) * (0.85 * exp(-deep * 3.0) + 0.15);
    const vec3 TONES[7] = vec3[](vec3(9, 14, 22), vec3(17, 27, 42), vec3(30, 47, 71), vec3(58, 84, 116),
                                 vec3(112, 146, 182), vec3(196, 220, 240), vec3(196, 220, 240));
    return mix(TONES[int(clamp(v, 0.0, 0.99) * 7.0)] / 255.0, rgb(200, 226, 246), step(deep, 0.0025 + 0.004 * lit));
}

void main() {
    float aspect = u.resolution.x / u.resolution.y;
    vec2 q = vec2(qt_TexCoord0.x * aspect, 1.0 - qt_TexCoord0.y), center = vec2(aspect * 0.56, 0.60);
    vec3 col = hole(space(q, center), q, center);
    fragColor = vec4(world(col, q, aspect), 1.0);
}
