// The part of the panel whose sequins lie flat, or nearly.

vec4 draw() {
    vec2 p = pos - panel.xy, k = progress(cellAt(p));
    if (k.x < 1.0)
        k.y = 0.0;
    // It shows through as they come round, so that no holes are left between them.
    float shown = smoothstep(0.62, 0.92, k.x) * (k.x < 1.0 ? caught() : 1.0) * smoothstep(0.0, 0.12, u.enter);
    return k.y > 0.0 ? vec4(0.0) : texture(source, p / panel.zw) * shown;
}
