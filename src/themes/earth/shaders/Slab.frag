// The captured panel as a stone slab pushed up out of the ground: the panel, then the stones it is
// broken into, the last first, then the crumbs that fall from between them.
#define ground (panel.y + panel.w)

const int PANEL = 0, STONE = 1, CRUMB = 2;

flat varying int kind;
flat varying float age;       // of a stone's fall, 0 to 1, or how clearly a crumb shows
flat varying vec4 piece;      // a stone's site, how far it is loose, and a random number; or a crumb
flat varying vec4 rays[4];    // the cracks from the point of impact
flat varying vec4 bends;
varying vec2 whole;           // where this part of a stone was in the whole slab
varying vec4 edges0;          // how far the stone's eight neighbors are
varying vec4 edges1;

vec2 impact() { return panel.xy + panel.zw * vec2(0.5, 0.38); }

#ifdef VERTEX
const float JIT = 0.56;
const float W = 1.05;
const float CRUMB_COLUMN = 30.0;

vec2 chunkSite(vec2 cell) { return panel.xy + (cell + 0.5 + (hash2(cell) - 0.5) * JIT) * u.chunk; }

// Start on the central fault and propagate out towards the base and corners.
float chunkStart(vec2 site) {
    vec2 d = (site - impact()) / panel.zw;
    return min(1.0, length(d * vec2(1.04, 1.08)) + 0.19 * hash(site * 0.031));
}

vec4 crumb(float ci, float k, out float fade) {
    vec2 h = hash2(vec2(ci, k + 3.0));
    vec2 start = vec2((ci + h.x) * CRUMB_COLUMN, panel.y + 12.0 + h.y * (panel.w - 24.0));
    float age = (u.crumble * (1.0 + W) - chunkStart(start)) * 0.68;
    bool shows = age > 0.0 && age <= 0.75 && u.crumble < 1.0
        && start.x > panel.x + 4.0 && start.x < panel.x + panel.z - 4.0;
    fade = shows ? 1.0 - smoothstep(0.55, 0.75, age) : 0.0;
    vec2 pos = start + vec2((h.x - 0.5) * 40.0 * age, 900.0 * age * age);
    return vec4(pos, age * 9.0 + h.x * 6.0, mix(1.6, 3.4, hash(vec2(ci, k + 9.0))));
}

vec4 ray(float fi, out float bend) {
    float len = length(panel.zw) * 0.62;
    float a = 0.48 + fi * 1.52 + (hash(vec2(fi, 1.7)) - 0.5) * 0.96;
    float L = len * mix(0.62, 0.92, hash(vec2(fi, 2.9)));
    float at = L * mix(0.3, 0.55, hash(vec2(fi, 4.1)));
    bend = zig(at / 34.0, fi) * 16.0 + zig(at / 9.0, fi + 7.0) * 4.0;
    return vec4(cos(a), sin(a), L, hash(vec2(fi, 5.3)) < 0.5 ? -at : at);
}

// Distances to the cell bisectors are linear, so interpolate them across
// each moving quad instead of searching for fragments in screen space.
float side(vec2 local, vec2 site, vec2 cell) {
    vec2 delta = chunkSite(cell) - site;
    return dot(0.5 * delta - local, normalize(delta));
}

vec2 vertex() {
    vec2 corner = vec2(gl_VertexID & 1, gl_VertexID >> 1);
    int stones = int(u.columns * u.rows);
    if (gl_InstanceID == 0) {
        kind = PANEL;
        return u.rect.xy + corner * u.rect.zw;
    }
    if (gl_InstanceID > stones) {
        kind = CRUMB;
        float n = float(gl_InstanceID - stones - 1);
        piece = crumb(floor(panel.x / CRUMB_COLUMN) + floor(n / 2.0), mod(n, 2.0), age);
        piece.xy += u.offset;
        float e = (piece.w + 2.4) * 1.4143 + 1.0;
        return age > 0.0 && piece.y - e < ground ? piece.xy + (2.0 * corner - 1.0) * e : vec2(-64.0);
    }
    kind = STONE;
    for (int i = 0; i < 4; i++)
        rays[i] = ray(float(i), bends[i]);
    float n = float(stones - gl_InstanceID);
    vec2 cell = vec2(mod(n, u.columns), floor(n / u.columns)) - 1.0;
    vec2 site = chunkSite(cell);
    float delta = u.crumble * (1.0 + W) - chunkStart(site);
    age = clamp(delta / W, 0.0, 1.0);
    vec2 rnd = hash2(cell + 4.7);
    vec2 dir = (site - impact()) / panel.zw;
    // The initial impulse fans the pieces apart. Gravity takes over and
    // the upper pieces tumble in front of the lower ones.
    vec2 velocity = vec2(dir.x * 252.0 + 55.0 * (rnd.x - 0.5), -56.0 + 90.0 * dir.y);
    vec2 center = site + u.offset + age * (velocity + vec2(0.0, age * (panel.w + 170.0)));
    float angle = (rnd.y - 0.5) * 4.8 * age;
    float shrunk = 1.0 - 0.48 * age * age;
    float extent = u.chunk * 1.14 * shrunk;
    piece = vec4(site, smoothstep(-0.18, 0.06, delta) * u.cracks, rnd.x);
    vec2 turned = (2.0 * corner - 1.0) * extent;
    vec2 l = rot(turned, -angle) / shrunk;
    whole = l + site;
    edges0 = vec4(side(l, site, cell + vec2(-1, -1)), side(l, site, cell + vec2(0, -1)),
                  side(l, site, cell + vec2(1, -1)), side(l, site, cell + vec2(1, 0)));
    edges1 = vec4(side(l, site, cell + vec2(1, 1)), side(l, site, cell + vec2(0, 1)),
                  side(l, site, cell + vec2(-1, 1)), side(l, site, cell + vec2(-1, 0)));
    return age < 1.0 && center.y - extent < ground ? center + turned : vec2(-64.0);
}
#else
const vec2 LIGHT = vec2(-0.55, -0.83);

float slabDist(vec2 q, vec2 c) {
    float chip = (vnoise(q / 9.0) - 0.5) * 7.0 + (vnoise(q / 3.5 + 4.0) - 0.5) * 2.0;
    return sdRoundRect(q - c, panel.zw * 0.5, 3.0) + max(chip, 0.0);
}

vec3 stone(vec2 q, vec2 c, float d) {
    float layer = (q.y - panel.y) / 26.0 + 0.35 * sin(q.x / 120.0 + 1.3) + 0.5 * fbm(q / vec2(160.0, 50.0));
    float id = floor(layer);
    float hs = hash(vec2(id, 3.7));
    vec3 col = hs < 0.35 ? mix(stone_mid, stone_dark, 0.18)
             : hs < 0.75 ? stone_mid : mix(stone_mid, stone_light, 0.16);
    col = mix(col, mix(col, stone_dark, 0.3), 1.0 - band(fract(layer), 0.06));
    vec2 gc = floor(q / 5.0);
    col = mix(col, mix(col, stone_dark, 0.22), step(0.975, hash(gc + 1.3)));
    col = mix(col, mix(col, stone_light, 0.2), step(0.985, hash(gc + 8.1)));
    vec2 w = abs(q - c) - panel.zw * 0.5;
    vec2 n = w.x > w.y ? vec2(sign(q.x - c.x), 0.0) : vec2(0.0, sign(q.y - c.y));
    float facing = dot(n, LIGHT);
    float bevel = cover(5.0 + d);
    col = mix(col, facing > 0.0 ? mix(stone_mid, stone_light, 0.7) : mix(stone_mid, stone_dark, 0.7), bevel);
    float g = abs(d + 13.0);
    col = mix(col, stone_dark, cover(1.1 - g));
    col = mix(col, mix(stone_mid, stone_light, 0.55), cover(0.8 - abs(d + 14.8)) * step(facing, 0.0));
    col = mix(col, mix(stone_mid, stone_light, 0.55), cover(0.8 - abs(d + 11.2)) * step(0.0, facing));
    // A recessed mountain seal at the point where the slab will split.
    vec2 seal = q - impact();
    float r = min(54.0, panel.w * 0.23);
    float dist = length(seal);
    float ridge = min(abs(seal.x + 0.16 * r) - 0.32 * r, abs(seal.x - 0.37 * r) - 0.08 * r);
    float peak = max(abs(seal.y - ridge) * 0.71, abs(seal.y - 0.04 * r) - 0.35 * r);
    float floorLine = max(abs(seal.y - 0.39 * r), abs(seal.x) - 0.86 * r);
    float sun = length(seal - vec2(0.29, -0.33) * r) - 0.11 * r;
    float mark = min(min(peak, floorLine), min(sun, abs(dist - r)));
    col = mix(col, stone_dark, cover(3.8 - mark));
    col = mix(col, stone_light, cover(1.75 - mark));
    return col;
}

float crack(vec2 o, vec4 ray, float bend0, float fi, float grow) {
    vec2 dir = ray.xy;
    float L = ray.z;
    vec2 side = vec2(-dir.y, dir.x);
    float along = dot(o, dir);
    float across = dot(o, side);
    float reach = L * grow;
    if (along < -12.0 || along > reach + 12.0 || abs(across) > 24.0 + 0.3 * reach)
        return 1e3;
    float bend = (zig(along / 34.0, fi) * 16.0 + zig(along / 9.0, fi + 7.0) * 4.0) * smoothstep(0.0, 18.0, along);
    float main_ = along > 0.0 && along < reach ? abs(across - bend) : 1e3;
    float d = main_ - 1.4 * (1.0 - along / max(L, 1.0));
    float at = abs(ray.w);
    vec2 bdir = mat2(0.7648422, 0.6442177 * sign(ray.w), -0.6442177 * sign(ray.w), 0.7648422) * dir;
    vec2 bo = o - dir * at - side * bend0;
    float bal = dot(bo, bdir);
    float bac = dot(bo, vec2(-bdir.y, bdir.x)) - zig(bal / 20.0, fi + 3.0) * 8.0 * smoothstep(0.0, 10.0, bal);
    float breach = (reach - at) * 0.6;
    if (bal > 0.0 && bal < breach)
        d = min(d, abs(bac) - 0.6 * (1.0 - bal / max(L * 0.6, 1.0)));
    return d;
}

float landingCracks(vec2 q, float grow) {
    vec2 o = q - impact();
    return min(min(crack(o, rays[0], bends.x, 0.0, grow), crack(o, rays[1], bends.y, 1.0, grow)),
               min(crack(o, rays[2], bends.z, 2.0, grow), crack(o, rays[3], bends.w, 3.0, grow)));
}

vec4 crumbAt(vec2 p) {
    vec2 o = rot(p - piece.xy, piece.z);
    float dc = max(max(abs(o.x), abs(o.y) * 1.3), (o.x + o.y) * 0.8) - piece.w;
    vec4 col = over(vec4(0.0), stone_edge, cover(-dc + 0.9) * age);
    return over(col, o.y < 0.0 ? mix(stone_mid, stone_light, 0.5) : stone_mid, cover(-dc) * age);
}

vec4 draw() {
    float altitude = ground - pos.y;
    float aboveGround = smoothstep(-0.75, 0.75, altitude);
    vec2 c = panel.xy + panel.zw * 0.5;
    if (kind == PANEL) {
        vec2 q = pos - u.offset;
        float d = sdRoundRect(q - c, panel.zw * 0.5, radius);
        return texture(source, clamp((q - panel.xy) / panel.zw, 0.0, 1.0)) * cover(-d) * aboveGround;
    }
    if (kind == CRUMB)
        return crumbAt(pos) * aboveGround;
    vec4 pair = min(edges0, edges1);
    float edge = min(min(pair.x, pair.y), min(pair.z, pair.w));
    if (edge < 0.0 || altitude < -1.0) discard;
    vec2 q = whole;
    float d = slabDist(q, c);
    if (d > 1.5) discard;
    vec3 sc = stone(q, c, d);
    float crackD = u.cracks > 0.0 ? landingCracks(q, u.cracks) : 1e3;
    sc = mix(sc, stone_light, cover(2.6 - crackD) * 0.36);
    sc = mix(sc, stone_edge, cover(1.1 - crackD));
    // Chiseled faces catch light on the upper left. The opposite edge
    // darkens as the pieces turn and the slab loses its flat silhouette.
    float open = piece.z;
    float facing = dot(q - piece.xy, LIGHT);
    float bevel = cover(2.0 + 5.0 * open - edge);
    vec3 face = mix(sc, stone_dark, age * 0.48 + 0.14 * piece.w);
    vec3 bevelCol = facing > 0.0 ? stone_light : stone_dark;
    face = mix(face, bevelCol, 0.76 * bevel);
    face = mix(face, stone_edge, cover(1.05 - edge));
    float alpha = cover(-d) * aboveGround * (1.0 - smoothstep(0.82, 1.0, age));
    return vec4(mix(sc, face, open), 1.0) * alpha;
}
#endif
