// Snowfall, fairy-light string, bulbs, snowdrift, glow and puffs around the launcher.
#define wire_col mix(pine_deep, theme.crust, 0.3)

const int FAR = 64;
const int MID = 40;
const int WIRE = 557;
const int BULBS = 128;
const int PUFFS = 28;
const int NEAR = 22;

const float BULB = 12.0;
const float GLASS = 7.4;
const float EXIT_TIME = 0.6;
const float HANG_START = 0.45;
const float HANG_TIME = 3.0;

vec2 halfSize() { return 0.5 * panel.zw; }
vec2 center() { return panel.xy + 0.5 * panel.zw; }
float rad() { return min(radius, 0.5 * min(panel.z, panel.w)); }

varying vec4 piece;
varying vec4 shape;
varying vec4 look;

#ifdef VERTEX
const float BASE = 2.6;
const float HW = 2.6;

float perim() { return rrPerimeter(halfSize(), rad()); }
float hangGap() { return HANG_TIME / max(u.top_runs + u.swags, 1.0); }

vec2 edge(float sg) {
    vec2 h = halfSize();
    float r = rad();
    return rrPoint(sg + 4.0 * (h.x - r) + 4.0 * (h.y - r) + 4.712389 * r, h, r);
}

vec2 outward(float sg) {
    vec2 t = edge(sg + 0.5) - edge(sg - 0.5);
    return normalize(vec2(t.y, -t.x) + 1e-6);
}

float topLen() { return 2.0 * (halfSize().x - rad()) + PI * rad(); }

void segment(float k, out float s0, out float len) {
    if (k < u.top_runs) {
        len = topLen() / u.top_runs;
        s0 = k * len;
    } else {
        len = (perim() - topLen()) / u.swags;
        s0 = topLen() + (k - u.top_runs) * len;
    }
}

float segmentOf(float sg) {
    float top = topLen();
    if (sg < top)
        return min(u.top_runs - 1.0, floor(sg / (top / u.top_runs)));
    return u.top_runs + clamp(floor((sg - top) / ((perim() - top) / u.swags)), 0.0, u.swags - 1.0);
}

float laid() {
    float t = (u.open - HANG_START) / hangGap();
    if (t <= 0.0)
        return 0.0;
    if (t >= u.top_runs + u.swags)
        return perim();
    float s0, len;
    segment(floor(t), s0, len);
    return s0 + len * smoothstep(0.0, 1.0, fract(t));
}

float wireOut(float sg, float front) {
    float k = segmentOf(sg);
    float s0, len;
    segment(k, s0, len);
    float span = min(front, s0 + len) - s0;
    if (k < u.top_runs || span <= 0.0)
        return BASE;
    float depth = mix(8.0, 15.0, hash(vec2(k, 3.1))) * clamp(len / 115.0, 0.55, 1.3);
    vec2 tm = edge(s0 + 0.5 * len + 0.5) - edge(s0 + 0.5 * len - 0.5);
    float skew = exp(0.5 * tm.y + 0.4 * (hash(vec2(k, 5.7)) - 0.5));
    float f = clamp((sg - s0) / span, 0.0, 1.0);
    float since = u.open - HANG_START - (k + 1.0) * hangGap();
    float hold = since < 0.0 ? 0.8 * span / len : 1.0 - 0.2 * exp(-5.0 * since) * cos(10.0 * since);
    return BASE + depth * hold * sin(PI * pow(f, skew));
}

vec2 hookFall(float j) {
    float tau = max(0.0, u.leave - 0.02 - 0.3 * j / (u.top_runs + u.swags)) * EXIT_TIME;
    return vec2(1400.0 * tau * tau, tau);
}

vec2 fallAt(float sg) {
    float k = segmentOf(sg);
    float s0, len;
    segment(k, s0, len);
    return mix(hookFall(k), hookFall(k + 1.0), clamp((sg - s0) / len, 0.0, 1.0));
}

vec2 wireAt(float sg, float front) {
    return center() + edge(sg) + outward(sg) * wireOut(sg, front) + vec2(0.0, fallAt(sg).x);
}

bool bulb(float i, float front, out vec2 b, out vec2 dir, out vec4 state) {
    b = vec2(0.0);
    dir = vec2(0.0, 1.0);
    state = vec4(0.0);
    if (i >= u.bulbs)
        return false;
    float sg = (i + 0.5 + 0.3 * (hash(vec2(i, 1.9)) - 0.5)) * perim() / u.bulbs;
    if (front < sg + 0.5)
        return false;
    b = wireAt(sg, front);
    vec2 t = normalize(wireAt(sg + 0.6, front) - wireAt(sg - 0.6, front) + 1e-6);
    vec2 out_ = vec2(t.y, -t.x);
    dir = sg < topLen() ? out_ : normalize(out_ + vec2(0.0, 0.85));
    vec2 fall = fallAt(sg);
    dir = normalize(mix(dir, vec2(0.0, 1.0), smoothstep(0.0, 0.18, fall.y)) + 1e-6);
    dir = rot(dir, 0.42 * (hash(vec2(i, 2.3)) - 0.5) + 9.0 * (hash(vec2(i, 6.1)) - 0.5) * fall.y);
    float k = segmentOf(sg);
    float s0, len;
    segment(k, s0, len);
    float on = HANG_START + (k + 1.0) * hangGap() + 0.05 + 0.3 * (sg - s0) / len;
    float lit = smoothstep(on, on + 0.16, u.open);
    float flash = 1.0 + 0.7 * lit * exp(-4.0 * max(0.0, u.open - on - 0.16));
    float w = mix(0.6, 1.4, hash(vec2(i, 7.3)));
    float tw = 0.86 + 0.14 * sin(time * w + TAU * hash(vec2(i, 8.9)))
             - 0.3 * smoothstep(0.93, 1.0, sin(time * w * 0.37 + TAU * hash(vec2(i, 4.4))));
    lit *= 1.0 - smoothstep(0.0, 0.05, fall.y);
    state = vec4(mix(0.9, 1.08, hash(vec2(i, 9.7))), lit * tw * flash, mod(i, 5.0), 1.0 - smoothstep(0.12, 0.28, fall.y));
    return true;
}

vec2 quad(vec2 a, vec2 b, vec2 c, vec2 d) {
    return gl_VertexID == 0 ? a : gl_VertexID == 1 ? b : gl_VertexID == 2 ? c : d;
}

vec2 square(vec2 m, float h) { return quad(m - h, m + vec2(-h, h), m + vec2(h, -h), m + h); }

vec4 flake(float j, float layer, out float alpha) {
    vec4 rnd = vec4(hash(vec2(j, 11.3 + layer)), hash(vec2(j, 12.7 + layer)), hash(vec2(j, 13.9 + layer)), hash(vec2(j, 15.1 + layer)));
    vec2 lo = panel.xy - vec2(170.0, 190.0);
    vec2 area = panel.zw + vec2(340.0, 340.0);
    float speed = (layer < 0.5 ? 15.0 : layer < 1.5 ? 26.0 : 44.0) * mix(0.8, 1.25, rnd.x);
    float y = mod(rnd.y * area.y + speed * time, area.y);
    float wind = (0.5 + 0.5 * layer) * (4.0 * time + 26.0 * sin(0.15 * time + 1.0));
    float sway = mix(2.0, 6.0 + 3.0 * layer, rnd.z) * sin(time * mix(0.5, 1.2, rnd.w) + TAU * rnd.x);
    float x = mod(rnd.z * area.x + wind + sway, area.x);
    vec2 c = lo + vec2(x, y);
    float d = sdRoundRect(c - center(), halfSize(), rad());
    float appear = 0.35 + 2.2 * hash(vec2(j, 17.3 + layer));
    alpha = (1.0 - smoothstep(60.0, 155.0, d)) * smoothstep(appear, appear + 0.7, u.open) * (1.0 - smoothstep(0.0, 0.4, u.leave))
          * (layer < 0.5 ? 0.42 : layer < 1.5 ? 0.7 : 0.92);
    float sz = layer < 0.5 ? mix(0.8, 1.35, rnd.w) : layer < 1.5 ? mix(1.3, 2.1, rnd.w) : mix(2.8, 4.0, rnd.w);
    return vec4(c, sz, rnd.y * TAU + time * (rnd.x - 0.5) * 0.9);
}

vec2 vertex() {
    int id = gl_InstanceID;
    float front = laid();
    piece = vec4(0.0);
    shape = vec4(0.0);
    look = vec4(-1.0, 0.0, 0.0, 0.0);
    if (id < FAR + MID) {
        float layer = id < FAR ? 0.0 : 1.0;
        float alpha;
        vec4 f = flake(float(id < FAR ? id : id - FAR), layer, alpha);
        if (alpha <= 0.0)
            return vec2(-64.0);
        piece = f;
        look = vec4(0.0, alpha, layer, 0.0);
        return square(f.xy, f.z + 1.5);
    }
    id -= FAR + MID;
    if (id < WIRE) {
        if (front <= 0.5)
            return vec2(-64.0);
        float pLen = perim();
        if (float(id) / float(WIRE) * pLen >= front)
            return vec2(-64.0);
        float sg = min(float(id + ((gl_VertexID & 1) == 0 ? 1 : 0)) / float(WIRE) * pLen, front);
        vec2 w = wireAt(sg, front);
        vec2 t = normalize(wireAt(sg + 0.6, front) - wireAt(sg - 0.6, front) + 1e-6);
        float side = gl_VertexID < 2 ? -1.0 : 1.0;
        piece = vec4(sg, 0.0, 0.0, 0.0);
        shape = vec4(side, 0.0, 0.0, 0.0);
        look = vec4(1.0, 1.0 - smoothstep(0.1, 0.26, fallAt(sg).y), 0.0, 0.0);
        return w + vec2(-t.y, t.x) * side * HW;
    }
    id -= WIRE;
    vec2 b, dir;
    vec4 state;
    if (id < BULBS) {
        if (!bulb(float(id), front, b, dir, state))
            return vec2(-64.0);
        vec2 n = vec2(-dir.y, dir.x) * 3.6 * state.x;
        vec2 tip = b + dir * (BULB + 1.0) * state.x;
        vec2 root = b - dir;
        piece = vec4(b, dir);
        shape = state;
        look = vec4(2.0, 0.0, 0.0, 0.0);
        return quad(root - n, root + n, tip - n, tip + n);
    }
    id -= BULBS;
    if (id < 1) {
        if (!(u.open > 0.8 && u.leave < 0.45))
            return vec2(-64.0);
        vec2 a = panel.xy + vec2(-4.0, -30.0), d = panel.xy + vec2(panel.z + 4.0, 7.0);
        look = vec4(3.0, 0.0, 0.0, 0.0);
        return quad(a, vec2(a.x, d.y), vec2(d.x, a.y), d);
    }
    id -= 1;
    if (id < BULBS) {
        if (!bulb(float(id), front, b, dir, state) || state.y <= 0.01)
            return vec2(-64.0);
        vec2 g = b + dir * GLASS * state.x;
        float R = 21.0 * state.x;
        piece = vec4(g, R, 0.0);
        shape = state;
        look = vec4(4.0, 0.0, 0.0, 0.0);
        return square(g, R);
    }
    id -= BULBS;
    if (id < PUFFS) {
        float j = float(id);
        float tau = u.leave * EXIT_TIME - 0.06 * hash(vec2(j, 1.1));
        float life = mix(0.28, 0.42, hash(vec2(j, 7.7)));
        float grown = smoothstep(1.0, 8.0, u.open);
        if (!(tau > 0.0 && tau < life && grown > 0.05))
            return vec2(-64.0);
        vec2 h = halfSize();
        float x = mix(-1.0, 1.0, hash(vec2(j, 2.2))) * (h.x - rad());
        vec2 start = vec2(center().x + x, panel.y - 2.0 - 7.0 * grown * hash(vec2(j, 3.3)));
        vec2 v = vec2(sign(x) * mix(20.0, 110.0, hash(vec2(j, 4.4))) + (hash(vec2(j, 8.8)) - 0.5) * 70.0,
                      -mix(70.0, 200.0, hash(vec2(j, 5.5))));
        vec2 c = start + v * (1.0 - exp(-5.0 * tau)) / 5.0 + vec2(0.0, 140.0 * tau * tau);
        float s = mix(1.5, 3.6, hash(vec2(j, 6.6))) * (1.0 + 1.4 * tau / life) * mix(0.6, 1.0, grown);
        piece = vec4(c, s, 0.0);
        look = vec4(5.0, pow(1.0 - tau / life, 1.5) * grown, 0.0, 0.0);
        return square(c, s + 1.5);
    }
    id -= PUFFS;
    float alpha;
    vec4 f = flake(float(id), 2.0, alpha);
    if (alpha <= 0.0)
        return vec2(-64.0);
    piece = f;
    look = vec4(0.0, alpha, 2.0, 0.0);
    return square(f.xy, f.z + 1.5);
}
#else
const vec2 LIGHT = vec2(-0.55, -0.83);

float panelDist(vec2 q) { return sdRoundRect(q - center(), halfSize(), rad()); }

vec4 flakeColor() {
    vec2 d = pos - piece.xy;
    float R = piece.z;
    float a;
    if (look.z < 1.5) {
        a = cover(R - length(d));
    } else {
        vec2 q = rot(d, piece.w);
        float ang = mod(atan(q.y, q.x), PI / 3.0) - PI / 6.0;
        vec2 s = length(q) * vec2(cos(ang), abs(sin(ang)));
        float arm = sdSeg(s, vec2(0.0), vec2(R, 0.0));
        float twig = sdSeg(s, vec2(0.55 * R, 0.0), vec2(0.8 * R, 0.3 * R));
        a = max(cover(0.55 - min(arm, twig)), cover(0.75 - length(q)));
    }
    vec3 col = look.z < 0.5 ? mix(snow, snow_shade, 0.4) : snow;
    return vec4(col, 1.0) * a * look.y * cover(panelDist(pos) - 0.5);
}

vec4 wireColor() {
    float across = abs(shape.x) * 2.6;
    float strand = fract(piece.x / 3.2 + shape.x * 0.6);
    vec3 col = mix(wire_col, pine, 0.7 * band(strand, 0.5) * (1.0 - band(strand, 0.85)));
    return vec4(col, 1.0) * cover(1.15 - across) * look.y;
}

vec4 bulbColorAt() {
    vec2 dir = piece.zw, n = vec2(-dir.y, dir.x);
    float s = shape.x;
    vec2 rel = (pos - piece.xy) / s;
    vec2 q = vec2(dot(rel, n), dot(rel, dir));
    vec3 col = bulbColor(shape.z);
    float lit = clamp(shape.y, 0.0, 1.4);
    vec4 o = vec4(0.0);
    float sock = max(abs(q.x) - mix(1.8, 2.25, clamp(q.y / 3.8, 0.0, 1.0)), max(-0.4 - q.y, q.y - 3.9));
    vec3 sc = mix(pine_deep, pine_light, band(-dot(n, LIGHT) * q.x, 0.6) * 0.8);
    sc = mix(sc, theme.crust, 0.5 * cover(0.45 - abs(q.y - 2.3)));
    o = over(o, sc, cover(-sock));
    float g = sdUnevenCapsule(q - vec2(0.0, 6.2), 2.9, 0.95, 4.6);
    vec3 dim = mix(col, theme.crust, 0.55);
    vec3 gc = mix(dim, col, smoothstep(0.0, 0.6, lit));
    vec2 m = piece.xy + dir * GLASS * s;
    float side = dot(pos - m, LIGHT) / s;
    gc = mix(gc, mix(gc, theme.crust, 0.4), band(-side, 1.3));
    gc = mix(gc, mix(col, theme.text, 0.55), lit * 0.8 * cover(-1.3 - g));
    vec2 hp = rel - (dir * 6.6 + LIGHT * 1.35);
    float hl = length(vec2(dot(hp, dir) / 1.9, dot(hp, n) / 0.65));
    gc = mix(gc, theme.text, 0.85 * cover(1.0 - hl));
    o = over(o, gc, cover(-g));
    return o * shape.w;
}

float edgeY(float x, vec2 h, float r) {
    float d = min(max(abs(x) - (h.x - r), 0.0), r);
    return -(h.y - r) - sqrt(max(0.0, r * r - d * d));
}

vec4 driftColor() {
    vec2 h = halfSize();
    float r = rad();
    vec2 q = pos - center();
    float gone = 1.0 - smoothstep(0.0, 0.3, u.leave);
    float ye = edgeY(q.x, h, r);
    float envX = 1.0 - smoothstep(h.x - r - 6.0, h.x - 1.0, abs(q.x));
    const float S = 18.0;
    float k0 = floor(q.x / S);
    float d = 1e3;
    vec2 own = vec2(0.0);
    float ownR = 1.0;
    for (int i = -1; i <= 1; i++) {
        float k = k0 + float(i);
        float xk = (k + 0.5 + 0.55 * (hash(vec2(k, 1.7)) - 0.5)) * S;
        float Rk = mix(7.0, 13.0, hash(vec2(k, 2.9)));
        float t0 = 0.9 + 2.6 * hash(vec2(k, 4.3));
        float g = smoothstep(t0, t0 + 4.5 + 4.0 * hash(vec2(k, 6.1)), u.open);
        float envK = 1.0 - smoothstep(h.x - r - 6.0, h.x - 1.0, abs(xk));
        float Hk = mix(5.0, 11.0, hash(vec2(k, 8.3))) * g * envK * gone;
        vec2 ck = vec2(xk, edgeY(xk, h, r) - Hk + Rk);
        float dk = length(q - ck) - Rk;
        if (dk < d) {
            d = dk;
            own = ck;
            ownR = Rk;
        }
    }
    float grown = smoothstep(1.0, 8.0, u.open) * envX * gone;
    float top = min(d, (ye - 4.0 * grown) - q.y);
    float lip = 1.6 * grown;
    float body = max(top, q.y - (ye + lip));
    float a = cover(-body);
    vec3 col = snow;
    float depthIn = max(0.0, ye - q.y);
    col = mix(col, snow_shade, 0.55 * band(dot((q - own) / ownR, vec2(0.75, 0.66)), 0.5));
    col = mix(col, snow_shade, cover(q.y - ye + 0.4));
    col = mix(col, theme.text, cover(1.4 + top) * step(0.6, depthIn));
    vec4 o = vec4(col, 1.0) * a;
    float sh = cover(q.y - (ye + lip)) * cover(ye + lip + 1.3 - q.y) * cover(-top + 0.5) * 0.35 * smoothstep(0.1, 0.4, grown);
    return over(o, theme.crust, sh * (1.0 - a));
}

vec4 glowColor() {
    float dist = length(pos - piece.xy);
    float R = piece.z * (0.9 + 0.1 * min(shape.y, 1.0));
    float l = clamp(shape.y, 0.0, 1.6);
    float a = 0.04 * cover(R - dist) + 0.07 * cover(0.62 * R - dist) + 0.12 * cover(0.38 * R - dist);
    vec3 col = mix(bulbColor(shape.z), theme.text, 0.12);
    return vec4(col, 1.0) * a * l * shape.w * cover(panelDist(pos) - 0.5);
}

vec4 puffColor() {
    float a = cover(piece.z - length(pos - piece.xy));
    return vec4(snow, 1.0) * a * look.y * 0.85 * cover(panelDist(pos) - 0.5);
}

vec4 draw() {
    float kind = look.x;
    if (kind < -0.5)
        discard;
    if (kind < 0.5)
        return flakeColor();
    if (kind < 1.5)
        return wireColor();
    if (kind < 2.5)
        return bulbColorAt();
    if (kind < 3.5)
        return driftColor();
    if (kind < 4.5)
        return glowColor();
    return puffColor();
}
#endif
