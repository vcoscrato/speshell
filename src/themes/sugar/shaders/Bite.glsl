// Signed distance to the bites taken out of the launcher panel.

float biteDist(vec2 p, vec4 b) {
    if (b.z < 0.5)
        return 1e3;
    vec2 d = p - b.xy;
    float n = max(6.0, floor(b.z / 8.0));
    float a = atan(d.y, d.x);
    float amp = min(6.0, b.z * 0.09);
    return length(d) - b.z - amp * abs(sin(a * n * 0.5 + b.w));
}

float nearestBite(vec2 p) {
    return min(min(biteDist(p, u.bites[0]), biteDist(p, u.bites[1])),
               min(biteDist(p, u.bites[2]), biteDist(p, u.bites[3])));
}
