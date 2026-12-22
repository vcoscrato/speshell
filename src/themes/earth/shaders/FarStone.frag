// Small dark stones circling slowly, well behind the boulders.
flat varying vec4 stone;    // middle, size and angle
flat varying vec2 look;     // a seed, and how clearly it shows

#ifdef VERTEX
vec2 vertex() {
    float fi = float(gl_InstanceID);
    vec3 r = vec3(hash(vec2(fi, 31.1)), hash(vec2(fi, 32.7)), hash(vec2(fi, 35.3)));
    float dist = mix(70.0, 200.0, r.x);
    vec2 hh = panel.zw * 0.5 + dist;
    float rr = min(10.0 + dist * 1.8, min(hh.x, hh.y));
    float P = rrPerimeter(hh, rr);
    vec2 at = panelCenter() + rrPoint(r.y * P - time * mix(9.0, 20.0, r.z), hh, rr);
    at.y += 5.0 * sin(time * 1.1 + fi * 1.7);
    float appear = smoothstep(0.0, 1.0, clamp(u.lift * 1.8 - 0.05 * fi, 0.0, 1.0));
    float drop = clamp(u.fall * 1.6 - 0.05 * fi, 0.0, 1.0);
    at.y += drop * drop * 260.0;
    stone = vec4(at, max(0.0, mix(3.5, 8.0, r.z * r.z) * appear * (1.0 - drop)), time * mix(-1.2, 1.2, r.x) + fi);
    look = vec2(fi + 40.0, mix(0.55, 0.85, r.z));
    float e = stone.z * 1.6 + 2.0;
    return stone.z > 0.0 ? cornerOf(vec4(at - e, at + e)) : vec2(-64.0);
}
#else
vec4 draw() {
    vec4 c = chip(pos - stone.xy, stone.z, stone.w, look.x, normalize(vec2(-0.45, -1.0)),
                  mix(stone_mid, stone_dark, 0.35), mix(stone_dark, stone_edge, 0.3));
    return vec4(c.rgb, 1.0) * c.a * look.y * shown();
}
#endif
