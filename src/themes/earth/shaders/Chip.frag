// Chips thrown out as the cracks open.
flat varying vec4 chip;    // middle, size and angle
flat varying vec4 look;    // its color, and how clearly it shows

#ifdef VERTEX
vec4 chipData(int k) {
    int across = textureSize(chips, 0).x / int(CHIP);
    return texelFetch(chips, ivec2(gl_InstanceID % across * int(CHIP) + k, gl_InstanceID / across), 0);
}

vec2 vertex() {
    vec4 start = chipData(0);
    float age = time - start.z;
    float life = 0.75;
    if (start.w <= 0.0 || age < 0.0 || age > life)
        return vec2(-64.0);
    vec4 motion = chipData(1);
    vec2 middle = start.xy + motion.xy * age + vec2(0.0, 750.0) * age * age;
    chip = vec4(middle, start.w, age * motion.z);
    look = vec4(chipData(2).rgb, smoothstep(0.0, 0.06, age) * (1.0 - smoothstep(0.7, 1.0, age / life)));
    return middle + DIAMOND[gl_VertexID] * (start.w * 1.25 + 3.0) * 1.4143;
}
#else
vec4 draw() {
    float size = chip.z;
    vec2 lp = rot(pos - chip.xy, chip.w);
    float dc = max(abs(lp.x) - size, abs(lp.y) - size * 0.7);
    dc = max(dc, (lp.x + lp.y) * 0.7 - size * 0.6);
    vec3 chipCol = look.rgb * (lp.y < 0.0 ? 1.25 : 0.7);
    vec4 ch = over(vec4(0.0), crevice, cover(-dc + 1.0));
    ch = over(ch, chipCol, cover(-dc));
    return ch * look.a;
}
#endif
