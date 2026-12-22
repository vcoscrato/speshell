// The cells by their ranks, to draw those that fall first over the rest.
vec4 draw() {
    float i = floor(uv.x * u.rect.z);
    float found = 0.0;
    for (int j = 0; j < int(u.rect.z); j++) {
        if (texelFetch(ranks, ivec2(j, 0), 0).x == i)
            found = float(j);
    }
    return vec4(found, 0.0, 0.0, 1.0);
}
