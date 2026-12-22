// How many shards fall later than each cell's.
float releaseOf(float i) { return abs(cellData(cellAt(i), 1).z); }

vec4 draw() {
    float i = floor(uv.x * u.rect.z);
    float mine = releaseOf(i), found = 0.0;
    for (int j = 0; j < int(u.rect.z); j++) {
        float other = releaseOf(float(j));
        if (other > mine || (other == mine && float(j) < i))
            found += 1.0;
    }
    return vec4(found, 0.0, 0.0, 1.0);
}
