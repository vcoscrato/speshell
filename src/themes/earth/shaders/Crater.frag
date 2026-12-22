// The crater: a burst of dust at the point of impact, over everything else.

vec4 draw() {
    float kc = time / 0.9;
    vec2 pf = puff(pos, impact() + vec2(0.0, -24.0 * kc), 20.0 + 70.0 * sqrt(kc), 0.37);
    float k = pf.x * 0.5 * pow(max(1.0 - kc, 0.0), 1.3);
    return vec4(mix(dust_light, dust_shade, pf.y), 1.0) * k;
}
