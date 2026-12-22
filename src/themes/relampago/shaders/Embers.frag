vec4 traits(int i) { return texelFetch(tear, ivec2(i, 1), 0); }

// Which embers each band of the frame shows, so most pixels skip the rest: a column a band, two rows
// an ember. One that is not there has a negative radius.
vec4 draw() {
    float row = floor(uv.y * float(2 * SLOTS));
    float slot = floor(row / 2.0);
    float top = floor(uv.x * u.rect.z) * BAND, bottom = top + BAND;
    float gap = gapAt(u.split);
    float found = 0.0;
    for (int i = 0; i < EMBERS; i++) {
        vec4 h = traits(2 * FORKS + 2 * i);
        float rate = mix(0.8, 1.6, h.z);
        float age = u.split * rate;
        float ey = h.x + 260.0 * age * age - 60.0 * age;
        if (ey + REACH < top || ey - REACH > bottom)
            continue;
        if (found == slot) {
            float life = 1.0 - smoothstep(0.12, 0.32, u.split);
            vec2 vel = vec2(gap * 2.1 / max(u.split, 1e-3) * h.y, (520.0 * age - 60.0) * rate);
            return mod(row, 2.0) < 0.5
                ? vec4(traits(2 * FORKS + 2 * i + 1).x + gap * h.y, ey, mix(3.0, 6.0, h.z) * life, 1.0)
                : vec4(life, h.w, normalize(vel + vec2(0.0, 1e-3)));
        }
        found += 1.0;
    }
    return vec4(0.0, 0.0, -1.0, 0.0);
}
