// Ribbons of dust trailing round the panel, far out.
const int SEGMENTS = 48;

flat varying float which;

vec2 bandRect(float fj, out float rr, out float P, out float head) {
    float dist = 95.0 + 70.0 * fj;
    vec2 hh = panel.zw * 0.5 + dist;
    rr = min(10.0 + dist * 1.8, min(hh.x, hh.y));
    P = rrPerimeter(hh, rr);
    head = -time * (26.0 - 8.0 * fj) + fj * P * 0.5;
    return hh;
}

#ifdef VERTEX
vec2 vertex() {
    float fj = float(gl_InstanceID);
    float rr, P, head;
    vec2 hh = bandRect(fj, rr, P, head);
    which = fj;
    float len = P * 0.42 * held();
    if (len <= 0.0)
        return vec2(-64.0);
    float s = head + 2.0 - (len + 4.0) * float(gl_VertexID >> 1) / float(SEGMENTS);
    vec2 b = rrPoint(s, hh, rr);
    vec2 n = (b - clamp(b, rr - hh, hh - rr)) / rr;
    return panelCenter() + b + n * mix(-62.0, 62.0, float(gl_VertexID & 1));
}
#else
vec4 draw() {
    float fj = which, visible = shown();
    float rr, P, head;
    vec2 hh = bandRect(fj, rr, P, head);
    vec2 rel = pos - panelCenter();
    float d = sdRoundRect(rel, hh, rr);
    float s = rrArc(rel, hh, rr);
    float behind = mod(head - s, P);
    float len = P * 0.42 * held();
    float tt = behind / max(len, 1.0);
    float laps = max(1.0, floor(P / 1070.0 + 0.5));
    float wave = 22.0 * sin(6.2831853 * laps * s / P - time * 0.4 + fj * 2.4);
    float wrap = smoothstep(P - 160.0, P, s);
    vec2 rq = vec2(s / 40.0 + time * 0.3, d / 18.0 + fj * 5.0);
    float rag = fbm(rq);
    if (wrap > 0.0)
        rag = mix(rag, fbm(rq - vec2(P / 40.0, 0.0)), wrap);
    rag = (rag - 0.5) * 22.0;
    float w = (16.0 + 8.0 * fj) * pow(max(sin(3.14159265 * clamp(tt, 0.0, 1.0)), 0.0), 0.7);
    float f = w + rag - abs(d - wave);
    if (f <= 0.0 || tt > 1.0)
        return vec4(0.0);
    vec2 dq = vec2(s / 90.0 - time * 0.15, d / 30.0 + fj * 3.0);
    float thick = fbm(dq);
    if (wrap > 0.0)
        thick = mix(thick, fbm(dq - vec2(P / 90.0, 0.0)), wrap);
    return vec4(stone_light, 1.0) * visible * smoothstep(0.0, 6.0, f) * smoothstep(0.2, 0.7, thick) * (0.15 - 0.04 * fj);
}
#endif
