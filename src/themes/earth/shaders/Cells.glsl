// Texel `k` of what Cells.frag's table holds of a cell.
vec4 cellData(vec2 c, int k) {
    return texelFetch(cells, ivec2(clamp(c.x - X0, 0.0, KX - 1.0) * CELL + float(k), wrapId(c).y), 0);
}

vec2 cellAt(float i) { return vec2(mod(i, KX) + X0, floor(i / KX)); }

vec2 shardOffset(vec2 pivot, float k, out float s) {
    vec2 pd = pivot - impact();
    float pr = length(pd);
    float cell = pr * TAU / N;
    float kk = min(k, 1.0);
    float rise = sin(clamp(kk / 0.18, 0.0, 1.0) * 3.1415927) * 0.1;
    float fall = pow(max(kk - 0.12, 0.0) / 0.88, 2.0) * 2.0;
    s = 1.0 - 0.14 * k - 0.86 * smoothstep(0.6, 1.0, k);
    return vec2(0.0, (fall - rise) * cell) + pd / max(pr, 1.0) * cell * 0.25 * kk;
}
