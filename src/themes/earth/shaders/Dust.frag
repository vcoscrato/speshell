// The dust a shard crumbles into as it falls, drifting up where it stood, behind the shards still falling.
flat varying vec4 cloud;    // middle, radius and a random number
flat varying float age;

#ifdef VERTEX
vec2 vertex() {
    vec2 c = cellAt(float(gl_InstanceID));
    vec4 shard = cellData(c, 1);
    vec2 pivot = shard.xy;
    float dur = abs(shard.w);
    float tau = time - abs(shard.z);
    age = (tau - dur * 0.62) / 0.55;
    if (shard.z >= 0.0 || age <= 0.0 || age >= 1.0)
        return vec2(-64.0);
    float extent = length(pivot - impact()) * TAU / N * (shard.w < 0.0 ? 1.6 : 1.0);
    float s;
    vec2 off = shardOffset(pivot, tau / dur, s);
    float r = min(extent * 0.42, 44.0) * (0.7 + 0.6 * sqrt(age));
    cloud = vec4(pivot + off * 0.85 - vec2(0.0, 20.0 * age), r, cellData(c, 2).y);
    return cloud.xy + DIAMOND[gl_VertexID] * (r * 1.65 + 2.0) * 1.4143;
}
#else
vec4 draw() {
    vec2 pf = puff(pos, cloud.xy, cloud.z, cloud.w);
    float k = pf.x * 0.4 * pow(max(1.0 - age, 0.0), 1.3);
    return vec4(mix(dust_light, dust_shade, pf.y), 1.0) * k;
}
#endif
