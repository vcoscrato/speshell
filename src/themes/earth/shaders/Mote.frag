// Motes of dust rising past the launcher, in front.
flat varying vec4 middle;    // its middle, size and angle
flat varying float alpha;

#ifdef VERTEX
vec2 vertex() {
    float fi = float(gl_InstanceID);
    vec3 r = vec3(hash(vec2(fi, 51.3)), hash(vec2(fi, 52.9)), hash(vec2(fi, 54.1)));
    float life = mix(3.5, 6.5, r.z);
    float age = fract(time / life + r.y);
    float x = panel.x - 180.0 + r.x * (panel.z + 360.0) + 14.0 * sin(time * (0.6 + r.z) + fi);
    float y = ground + 40.0 - age * (panel.w + 200.0) * mix(0.6, 1.0, r.z);
    float fade = smoothstep(0.0, 0.15, age) * (1.0 - smoothstep(0.7, 1.0, age));
    alpha = fade * 0.8 * held();
    middle = vec4(x, y, mix(1.5, 3.2, r.y), time * 1.5 + fi);
    float e = middle.z * 1.42 + 2.0;
    return alpha > 0.0 ? cornerOf(vec4(middle.xy - e, middle.xy + e)) : vec2(-64.0);
}
#else
vec4 draw() {
    vec2 o = rot(middle.w) * (pos - middle.xy);
    return vec4(stone_light, 1.0) * cover(middle.z - max(abs(o.x), abs(o.y))) * alpha * shown();
}
#endif
