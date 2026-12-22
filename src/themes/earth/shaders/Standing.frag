// A blow strikes the outgoing wallpaper and breaks it from the point of impact out: what still stands.
vec4 draw() {
    vec2 p = pos;
    float t = time;
    float release0 = abs(cellData(floor(texture(cell_map, uv).xy), 1).z);
    if (t >= release0)
        return vec4(0.0);
    vec2 shake = vec2(sin(t * 83.0), cos(t * 67.0)) * 5.0 * exp(-t * 11.0);
    vec4 tex = texture(source, (p + shake) / size);
    vec2 d0 = p - impact();
    float r = length(d0);
    float pxV = max(r, 1e-4) * TAU / N;
    float pxU = pxV / KU;
    vec4 crack = texture(crack_map, uv);
    float edge = crack.x;
    vec2 nrm = crack.yz;
    float crackT = crack.w;
    float open = smoothstep(crackT, crackT + 0.12, t);
    float w = clamp(pxV * 0.022, 0.7, 2.2) * (0.6 + 0.4 * open);
    vec2 sn = normalize(-(nrm.x / pxU) * d0 / max(r, 1.0) - (nrm.y / pxV) * vec2(-d0.y, d0.x) / max(r, 1.0) + 1e-5);
    float faceLit = dot(sn, -LIGHT);
    float bevel = cover(w + 1.6 - edge) * step(0.0, t - crackT);
    tex.rgb = mix(tex.rgb, faceLit > 0.0 ? crevice : lip, bevel * 0.28);
    tex.rgb = mix(tex.rgb, crevice, cover(w - edge) * step(0.0, t - crackT));
    float lift = smoothstep(release0 - 0.12, release0, t);
    tex.rgb = mix(tex.rgb, tex.rgb * 1.12 + lip * 0.04, step(0.5, lift));
    return tex;
}
