#version 440
// Draws a captured item between two burn fronts.
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec4 rect;
    vec2 revealOrigin;
    float revealR;
    vec2 burnOrigin;
    float burnR, refill, fade, fieldScale;
    vec4 cGlow, cHot, cChar, cScorch;
    float soot;
} u;
layout(binding = 1) uniform sampler2D source;
#include "../../fx/shaders/common.glsl"

float under(float x, float edge, float aa) { return 1.0 - smoothstep(edge - aa, edge + aa, x); }

void main() {
    vec2 p = u.rect.xy + qt_TexCoord0 * u.rect.zw;
    vec4 content = texture(source, qt_TexCoord0);
    float w = 0.6 + 0.8 * vnoise(p / 45.0);
    float r = u.revealR < 1e4 ? u.revealR - burnField(p, u.revealOrigin, 1.0) : 1e5;
    float ar = max(fwidth(r), 1e-3);
    float c = burnField(p, u.burnOrigin, u.fieldScale) - u.burnR;
    float ac = max(fwidth(c), 1e-3);
    float revealed = smoothstep(-ar, ar, r);
    float kept = smoothstep(-ac, ac, c);
    float front = mix(1.0, 1.0 - kept, u.refill);
    float marks = (1.0 - u.fade) * mix(1.0, kept, u.refill);
    vec3 col = content.rgb;
    float luma = dot(col, vec3(0.299, 0.587, 0.114)) / max(content.a, 0.001);
    col = mix(col, u.cScorch.rgb * (0.55 + 0.9 * luma) * content.a, under(c, 70.0 * w, ac) * 0.8 * marks);
    float charred = max(under(r, 22.0, ar) * 0.85 * front, under(c, 22.0 * w, ac) * 0.9 * marks);
    col = mix(col, u.cChar.rgb * content.a, charred);
    col = mix(col, u.cGlow.rgb * content.a, max(under(r, 13.0, ar) * front, under(c, 9.0 * w, ac) * marks));
    col = mix(col, u.cHot.rgb * content.a, max(under(r, 4.0, ar) * front, under(c, 3.0 * w, ac) * marks));
    float visible = mix(revealed * kept, max(revealed, kept), u.refill);
    vec4 outc = vec4(col, content.a) * visible;
    if (u.soot > 0.0) {
        float back = -c / (0.7 + 0.6 * vnoise(p / 70.0 + 3.7));
        float soot = 0.45 * under(back, 34.0, ac) + 0.2 * under(back, 80.0, ac) + 0.12 * under(back, 135.0, ac);
        soot *= u.soot * (1.0 - kept);
        outc += vec4(u.cChar.rgb, 1.0) * soot * (1.0 - outc.a);
    }
    fragColor = outc * u.qt_Opacity;
}
