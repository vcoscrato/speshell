// Draws a captured item between two burn fronts.
#define singed mix(theme.crust, theme.peach, 0.3)
#define charcoal mix(theme.crust, theme.red, u.soot ? 0.1 : 0.2)

float under(float x, float edge, float aa) { return 1.0 - smoothstep(edge - aa, edge + aa, x); }

vec4 draw() {
    vec2 p = pos;
    vec4 content = texture(source, uv);
    float w = 0.6 + 0.8 * vnoise(p / 45.0);
    float r = u.reveal_r < 1e4 ? u.reveal_r - burnField(p, u.reveal_origin, 1.0) : 1e5;
    float ar = max(fwidth(r), 1e-3);
    float c = burnField(p, u.burn_origin, u.soot ? 4.0 : 1.0) - u.burn_r;
    float ac = max(fwidth(c), 1e-3);
    float revealed = smoothstep(-ar, ar, r);
    float kept = smoothstep(-ac, ac, c);
    float refill = float(u.refill);
    float front = mix(1.0, 1.0 - kept, refill);
    float marks = (1.0 - u.fade) * mix(1.0, kept, refill);
    vec3 col = content.rgb;
    float luma = dot(col, vec3(0.299, 0.587, 0.114)) / max(content.a, 0.001);
    col = mix(col, singed * (0.55 + 0.9 * luma) * content.a, under(c, 70.0 * w, ac) * 0.8 * marks);
    float charred = max(under(r, 22.0, ar) * 0.85 * front, under(c, 22.0 * w, ac) * 0.9 * marks);
    col = mix(col, charcoal * content.a, charred);
    col = mix(col, theme.peach * content.a, max(under(r, 13.0, ar) * front, under(c, 9.0 * w, ac) * marks));
    col = mix(col, core * content.a, max(under(r, 4.0, ar) * front, under(c, 3.0 * w, ac) * marks));
    float visible = mix(revealed * kept, max(revealed, kept), refill);
    vec4 outc = vec4(col, content.a) * visible;
    if (u.soot) {
        float back = -c / (0.7 + 0.6 * vnoise(p / 70.0 + 3.7));
        float soot = 0.45 * under(back, 34.0, ac) + 0.2 * under(back, 80.0, ac) + 0.12 * under(back, 135.0, ac);
        soot *= 1.0 - kept;
        outc += vec4(charcoal, 1.0) * soot * (1.0 - outc.a);
    }
    return outc;
}
