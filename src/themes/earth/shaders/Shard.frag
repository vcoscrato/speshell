// The shards as they fall, the first over the rest.
flat varying vec4 place;    // the pivot, and how far it has moved
flat varying vec4 turn;     // scale, angle, how far through its fall, and its reach
flat varying vec2 group;    // which shard

#ifdef VERTEX
vec2 vertex() {
    vec2 c = cellAt(texelFetch(order, ivec2(gl_InstanceID, 0), 0).x);
    vec4 shard = cellData(c, 1), more = cellData(c, 2);
    vec2 pivot = shard.xy;
    float tau = time - abs(shard.z);
    float k = tau / abs(shard.w);
    if (tau < 0.0 || k >= 1.0 || c.x != floor(more.z))
        return vec2(-64.0);
    float extent = length(pivot - impact()) * TAU / N * (shard.w < 0.0 ? 1.6 : 1.0);
    float s;
    vec2 off = shardOffset(pivot, k, s);
    place = vec4(pivot, off);
    turn = vec4(s, -more.x * k * k, k, extent);
    group = more.zw;
    return pivot + off + DIAMOND[gl_VertexID] * (s * (extent * 1.5 + 6.0) + 1.0) * 1.4143;
}
#else
vec4 draw() {
    vec2 pivot = place.xy;
    float s = turn.x, k = turn.z;
    vec2 q = pivot + rot(pos - pivot - place.zw, turn.y) / s;
    if (distance(q, pivot) > turn.w * 1.5 + 6.0 || texture(cell_map, q / size).xy != group)
        discard;
    vec4 tex = texture(source, q / size);
    tex.rgb *= mix(1.0, 0.8, step(0.2, k)) * mix(1.0, 0.82, step(0.55, k));
    vec4 rim = texture(crack_map, q / size);
    float e = rim.x;
    vec2 en = rim.yz;
    vec2 qd = q - impact();
    float qV = max(length(qd), 1e-4) * TAU / N, qU = qV / KU;
    vec2 sn = normalize((en.x / qU) * qd + (en.y / qV) * vec2(-qd.y, qd.x) + 1e-5);
    float facing = dot(sn, LIGHT);
    float thick = clamp(qV * 0.1, 2.0, 11.0) * smoothstep(0.0, 0.25, k);
    float es = e * s;
    tex.rgb = mix(tex.rgb, mix(tex.rgb, crevice, 0.65), cover(thick * smoothstep(0.0, 0.6, -facing) - es));
    tex.rgb = mix(tex.rgb, mix(tex.rgb, lip, 0.6), cover(max(2.0, thick * 0.6) * smoothstep(0.0, 0.6, facing) - es));
    tex.rgb = mix(tex.rgb, crevice, cover(1.3 - es));
    return tex * (1.0 - smoothstep(0.85, 1.0, k));
}
#endif
