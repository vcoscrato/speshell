// A whirlwind eye opens at the center and widens until the outgoing wallpaper is gone.

vec4 draw() {
    vec2 center = size * vec2(0.5, 0.55);
    vec2 rel = pos - center;
    float r = length(rel);
    vec2 dir = rel / max(r, 1.0);
    float eye = max(u.eye, 1.0);
    vec2 arm = rot(dir, 1.6 * log(max(r, 1.0) / eye) - 0.9 * time);
    float tear = fbm(arm * 2.3 + 7.0) - 0.5 + 0.45 * (vnoise(arm * 7.0 + 3.0) - 0.5);
    float rim = eye * (1.0 + 0.12 * (vnoise(dir * 1.5 + 4.0) - 0.5)) + tear * min(0.3 * eye + 6.0, 110.0);
    float out_ = r - rim;
    float k = exp(-max(out_, 0.0) / (0.35 * max(u.eye, 120.0)));
    float a = u.twist * k;
    float smear = 0.035 * u.twist * k * k;
    vec4 col = vec4(0.0);
    for (int i = 0; i < 3; i++) {
        float ai = a + smear * float(i);
        vec2 q = mat2(cos(ai), -sin(ai), sin(ai), cos(ai)) * rel;
        col += texture(source, (center + q) / size) * (i == 0 ? 0.5 : 0.25);
    }
    float aa = clamp(fwidth(out_), 1e-3, 1.5);
    float haze = 1.0 - smoothstep(40.0 - aa, 40.0 + aa, out_);
    float band1 = 1.0 - smoothstep(16.0 - aa, 16.0 + aa, out_);
    float band2 = 1.0 - smoothstep(6.0 - aa, 6.0 + aa, out_);
    col.rgb = mix(col.rgb, theme.rosewater * col.a, haze * 0.35);
    col.rgb = mix(col.rgb, mix(theme.rosewater, theme.sky, 0.25) * col.a, band1 * 0.55);
    col.rgb = mix(col.rgb, theme.text * col.a, band2 * 0.9);
    return col * smoothstep(-aa, aa, out_);
}
