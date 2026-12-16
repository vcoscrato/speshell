#version 440
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec2 area, center;
    vec4 body;
    float size, unit, back, turn, warm, lit, kindle;
    vec4 cBall, cBallLight, cBallShade, cBallDeep, cBand, cBandShade, cCap, cCapLight, cSheen, cGlow, cNight;
    vec4 cRim, cWire, cBulb0, cBulb1, cBulb2, cBulb3, cBulb4;
} u;
#include "../../fx/shaders/common.glsl"

const vec3 LIGHT = vec3(-0.55, -0.68, 0.48);
const float TILT = 0.38;

vec3 bulbColor(float i) {
    float k = mod(i, 5.0);
    return k < 0.5 ? u.cBulb0.rgb : k < 1.5 ? u.cBulb1.rgb : k < 2.5 ? u.cBulb2.rgb : k < 3.5 ? u.cBulb3.rgb : u.cBulb4.rgb;
}

struct Bulb { vec2 at; float a; float l; };

Bulb sliderBulb(float i) {
    float P = u.unit * 0.64;
    if (i < 0.0)
        return Bulb(vec2(u.unit * 0.24, -u.unit * 0.04), 0.0, 0.0);
    float h = hash(vec2(i, 7.1));
    float x = (i + 0.75 + 0.5 * (hash(vec2(i, 3.3)) - 0.5)) * P;
    float y = -u.unit * 0.07 + (hash(vec2(i, 5.9)) - 0.5) * u.unit * 0.06;
    float a = (hash(vec2(i, 1.7)) - 0.5) * 1.7 + (h < 0.24 ? PI : 0.0);
    return Bulb(vec2(x, y), a, u.unit * 0.33 * mix(0.9, 1.1, hash(vec2(i, 9.4))));
}

Bulb switchBulb(float i, vec2 wh) {
    float H = wh.y;
    if (i < 0.0 || i > 3.5)
        return Bulb(vec2(i < 0.0 ? H * 0.27 : wh.x - H * 0.27, H * 0.46), 0.0, 0.0);
    float x = wh.x * (0.25 + 0.168 * i) + (hash(vec2(i, 3.3)) - 0.5) * H * 0.06;
    float a = i == 0.0 ? 0.35 : i == 1.0 ? PI + 0.4 : i == 2.0 ? -0.3 : PI - 0.35;
    return Bulb(vec2(x, H * 0.47), a, H * 0.34);
}

float wireDist(vec2 p, vec2 a, vec2 b, float sag) {
    if (p.x < a.x - 0.5 || p.x > b.x + 0.5)
        return 1e3;
    float f = clamp((p.x - a.x) / max(b.x - a.x, 1e-3), 0.0, 1.0);
    float y = mix(a.y, b.y, f) + sag * 4.0 * f * (1.0 - f);
    float slope = (b.y - a.y + sag * 4.0 * (1.0 - 2.0 * f)) / max(b.x - a.x, 1e-3);
    return abs(p.y - y) / sqrt(1.0 + slope * slope);
}

vec4 pool(vec4 o, vec2 p, Bulb b, vec3 col, float on, float inside) {
    vec2 dir = vec2(-sin(b.a), cos(b.a));
    float r = length(p - b.at - dir * b.l * 0.6);
    float k = on * mix(0.3, 1.0, inside) * (1.0 + 0.35 * u.warm);
    o = over(o, col, cover(b.l * 1.15 - r) * 0.14 * k);
    return over(o, col, cover(b.l * 0.72 - r) * 0.18 * k);
}

vec4 bulb(vec4 o, vec2 p, Bulb b, vec3 col, float on, float fat) {
    vec2 d = p - b.at;
    vec2 dir = vec2(-sin(b.a), cos(b.a));
    float along = dot(d, dir), across = dot(d, vec2(dir.y, -dir.x));
    float l = b.l;
    float sock = sdRoundRect(vec2(across, along - l * 0.15), vec2(l * 0.13, l * 0.15) * (1.0 - 0.3 * fat), l * 0.05);
    float t = clamp((along - l * 0.62) / (l * 0.4), -1.0, 1.0);
    float w = l * mix(0.3, 0.38, fat) * (1.0 - 0.38 * max(t, 0.0) * max(t, 0.0));
    float e = length(vec2(across / w, (along - l * 0.62) / (l * 0.4)));
    float g = (e - 1.0) * w;
    vec3 dark = mix(col, u.cNight.rgb, 0.72);
    vec3 glass = mix(dark, mix(col, u.cSheen.rgb, 0.15), on);
    glass = mix(glass, mix(col, u.cSheen.rgb, 0.65), on * band(-e, -0.5));
    vec2 gl = vec2(across + w * 0.35, along - l * 0.5);
    glass = mix(glass, mix(u.cSheen.rgb, dark, 0.5 * (1.0 - on)), cover(l * 0.07 + 0.25 - length(gl)) * 0.85);
    o = over(o, mix(u.cWire.rgb, u.cNight.rgb, 0.25), cover(-sock));
    return over(o, glass, cover(-g));
}

float kindled(float i) {
    float t = u.kindle - (0.04 + 0.46 * hash(vec2(i, 2.2)));
    return t < 0.0 ? 0.0 : t < 0.07 ? 1.0 : t < 0.15 ? 0.25 : 1.0;
}

vec4 bauble(vec4 o, vec2 p) {
    float R = u.size * 0.41;
    float r = length(p);
    if (u.warm > 0.0) {
        o = over(o, u.cGlow.rgb, cover(R * 1.8 - r) * 0.1 * u.warm);
        o = over(o, u.cGlow.rgb, cover(R * 1.42 - r) * 0.16 * u.warm);
    }
    vec2 q = rot(p, -u.turn);
    vec3 L = normalize(LIGHT);
    // ── The glass ──
    float d = r - R;
    if (d < 1.5) {
        vec3 n = vec3(p / R, sqrt(max(0.0, 1.0 - r * r / (R * R))));
        float dif = dot(n, L);
        vec3 c = u.cBall.rgb;
        c = mix(c, u.cBallShade.rgb, band(-dif, 0.12));
        c = mix(c, u.cBallDeep.rgb, band(-dif, 0.5));
        c = mix(c, u.cBallLight.rgb, band(dif, 0.72));
        float bounce = band(r / R, 0.8) * band(dot(p / max(r, 1e-3), vec2(0.62, 0.78)), 0.6);
        c = mix(c, u.cBallShade.rgb, bounce * 0.8);
        vec3 nb = vec3(rot(n.xy, -u.turn), n.z);
        float lat = dot(nb, vec3(0.0, -cos(TILT), sin(TILT)));
        float lon = atan(nb.x, dot(nb, vec3(0.0, sin(TILT), cos(TILT))));
        float bw = 0.19;
        vec3 bc = mix(u.cBand.rgb, u.cBandShade.rgb, band(-dif, 0.12));
        bc = mix(bc, mix(u.cBand.rgb, u.cSheen.rgb, 0.45), band(dif, 0.72));
        float cell = abs(fract(lon / (TAU / 11.0)) - 0.5) * 2.0;
        float gem = cover((0.55 - cell - abs(lat) / bw * 0.7) * R * 0.28);
        bc = mix(bc, mix(u.cBallDeep.rgb, u.cBall.rgb, band(dif, 0.12) * 0.6), gem);
        float faceOn = smoothstep(0.0, 0.25, n.z);
        c = mix(c, bc, cover((bw - abs(lat)) * R) * faceOn);
        c = mix(c, bc, cover((0.035 - abs(abs(lat) - bw - 0.09)) * R) * faceOn);
        vec3 Hv = normalize(L + vec3(0.0, 0.0, 1.0));
        float sp = dot(n, Hv);
        c = mix(c, u.cSheen.rgb, band(sp, 0.968));
        c = mix(c, mix(c, u.cSheen.rgb, 0.7), cover(R * 0.075 - length(p - R * vec2(-0.12, -0.12))));
        c = mix(c, u.cGlow.rgb, 0.2 * u.warm * (1.0 - band(-dif, 0.12)));
        o = over(o, c, cover(-d));
    }
    // ── The cap, crimped round the neck, and the wire loop it hangs by ──
    float capD = sdRoundRect(q - vec2(0.0, -R * 1.0), vec2(R * 0.26 + min(0.0, q.y + R) * 0.08, R * 0.19), R * 0.07);
    float loopD = abs(length(q - vec2(0.0, -R * 1.3)) - R * 0.12) - max(0.35, R * 0.04);
    if (min(capD, loopD) < 1.5) {
        vec2 lq = rot(vec2(L.x, L.y), -u.turn);
        float side = q.x / (R * 0.26) * sign(-lq.x + 1e-4);
        vec3 cc = mix(u.cCap.rgb, u.cCapLight.rgb, band(side, 0.15) * smoothstep(-0.6, 0.2, -lq.y + abs(lq.x)));
        cc = mix(cc, mix(u.cCap.rgb, u.cBallDeep.rgb, 0.5), band(-side, 0.55));
        float crimp = abs(fract((q.y + R * 1.19) / (R * 0.19)) - 0.5);
        cc = mix(cc, mix(u.cCap.rgb, u.cBallDeep.rgb, 0.45), cover((0.12 - crimp) * R * 0.19) * step(q.y, -R * 0.85));
        o = over(o, mix(u.cCap.rgb, u.cBallDeep.rgb, 0.4), cover(-loopD) * smoothstep(5.0, 9.0, R));
        o = over(o, cc, cover(-capD));
    }
    return o;
}

void main() {
    vec2 px = qt_TexCoord0 * u.area;
    vec2 p = px - u.center;
    vec4 o = vec4(0.0);
    if (u.body.z <= 0.0) {
        // ── A slider: the ribbon of lights from the track's start ──
        float xs = p.x + u.back;
        float hb = u.unit * 0.25;
        vec2 rq = vec2(p.x + u.back * 0.5, p.y);
        float rib = sdRoundRect(rq, vec2(u.back * 0.5 + 0.5, hb), hb);
        if (xs > -u.unit * 0.6 && p.x < 0.0 && abs(p.y) < u.unit * 0.9) {
            o = over(o, u.cNight.rgb, cover(-rib));
            float inside = cover(-rib);
            float P = u.unit * 0.64;
            float i0 = floor(xs / P);
            for (int j = -2; j <= 2; j++) {
                float i = i0 + float(j);
                if (i < 0.0)
                    continue;
                Bulb b = sliderBulb(i);
                if (b.at.x < u.back)
                    o = pool(o, p + vec2(u.back, 0.0), b, bulbColor(i), u.lit, inside);
            }
            vec2 ps = vec2(xs, p.y);
            float wd = 1e3;
            for (int j = -2; j <= 1; j++) {
                float i = i0 + float(j);
                if (i < -1.0)
                    continue;
                Bulb a = sliderBulb(i), b = sliderBulb(i + 1.0);
                if (xs >= a.at.x - 0.5 && xs <= b.at.x + 0.5)
                    wd = min(wd, wireDist(ps, a.at, b.at, u.unit * mix(0.06, 0.11, hash(vec2(i, 4.4)))));
            }
            float ww = max(0.45, u.unit * 0.04);
            o = over(o, u.cWire.rgb, cover(ww - wd) * step(u.unit * 0.24, xs));
            float plug = sdRoundRect(ps - vec2(u.unit * 0.2, -u.unit * 0.04), vec2(u.unit * 0.09, u.unit * 0.1), u.unit * 0.04);
            o = over(o, mix(u.cWire.rgb, u.cNight.rgb, 0.3), cover(-plug));
            for (int j = -1; j <= 1; j++) {
                float i = i0 + float(j);
                if (i < 0.0)
                    continue;
                Bulb b = sliderBulb(i);
                if (b.at.x < u.back)
                    o = bulb(o, ps, b, bulbColor(i), u.lit, 0.0);
            }
        }
    } else {
        // ── A switch: a dark capsule strung with four bulbs ──
        vec2 wh = u.body.zw;
        vec2 s = px - u.body.xy;
        float H = wh.y;
        float cap = sdRoundRect(s - wh * 0.5, wh * 0.5 + 0.5, H * 0.5 + 0.5);
        o = over(o, u.cRim.rgb, cover(-cap));
        o = over(o, u.cNight.rgb, cover(-cap - max(0.8, H * 0.05)));
        float inside = cover(-cap - 1.0);
        for (int j = 0; j < 4; j++) {
            float i = float(j);
            o = pool(o, s, switchBulb(i, wh), bulbColor(i + 1.0), u.lit * kindled(i) * 1.4, inside);
        }
        float wd = 1e3;
        for (int j = -1; j < 4; j++) {
            float i = float(j);
            wd = min(wd, wireDist(s, switchBulb(i, wh).at, switchBulb(i + 1.0, wh).at, H * (0.05 + 0.03 * mod(i + 2.0, 2.0))));
        }
        o = over(o, u.cWire.rgb, cover(max(0.45, H * 0.035) - wd));
        for (int j = 0; j < 2; j++)
            o = over(o, mix(u.cWire.rgb, u.cNight.rgb, 0.3), cover(H * 0.07 + 0.3 - length(s - switchBulb(float(j) * 5.0 - 1.0, wh).at)));
        for (int j = 0; j < 4; j++) {
            float i = float(j);
            o = bulb(o, s, switchBulb(i, wh), bulbColor(i + 1.0), u.lit * kindled(i), 1.0);
        }
    }
    o = bauble(o, p);
    fragColor = o * u.qt_Opacity;
}
