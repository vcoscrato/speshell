vec4 draw() {
    vec2 h = u.rect.zw * 0.5;
    float d = sdRoundRect(local, h, min(u.corner, min(h.x, h.y)));
    float ring = u.border > 0.0 ? clamp(d + u.border + 0.5, 0.0, 1.0) : 0.0;
    return mix(u.fill, u.stroke, ring) * clamp(0.5 - d, 0.0, 1.0);
}
