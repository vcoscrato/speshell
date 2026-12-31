Air AIR = Air(rgb(255, 251, 224),
        vec3[](rgb(255, 240, 189), rgb(223, 236, 207), rgb(174, 223, 217), rgb(134, 205, 215), rgb(102, 185, 205)),
        vec3[](rgb(255, 255, 255), rgb(255, 243, 220), rgb(220, 203, 171)),
        vec3[](rgb(207, 106, 53), rgb(233, 167, 70), rgb(192, 22, 28)), rgb(255, 230, 179), false);

// Mesas in the desert.
float land(float x, int layer) {
    float f = float(layer);
    x *= SPREAD.x;
    float n = vnoise(vec2(x * 2.3 + f * 4.0, 3.0 + f)), m = vnoise(vec2(x * 7.0 + f * 4.0, 8.0));
    float mesa = layer == 2 ? 0.0 : 0.17 * smoothstep(0.55, 0.6, n) + 0.05 * smoothstep(0.5, 0.54, m) * smoothstep(0.45, 0.5, n);
    return (0.10 + mesa + 0.006 * vnoise(vec2(x * 30.0, 2.0))) * SPREAD.y;
}

vec3 paint(vec2 q) { return panorama(q, AIR); }
