// The launcher's panel as a cloth of sequins, one to each cell of a honeycomb.

/// The middle of a cell, from the panel's top left.
vec2 middle(vec2 cell) { return vec2(cell.x + 0.5 * mod(cell.y, 2.0), cell.y * 0.866) * u.cell; }

vec2 cellAt(vec2 p) {
    float row = floor(p.y / (u.cell * 0.866) + 0.5), best = 1e9;
    vec2 cell = vec2(0.0);
    for (float y = row - 1.0; y <= row + 1.0; y++) {
        vec2 c = vec2(floor(p.x / u.cell - 0.5 * mod(y, 2.0) + 0.5), y);
        vec2 d = p - middle(c);
        if (dot(d, d) < best) {
            best = dot(d, d);
            cell = c;
        }
    }
    return cell;
}

/// The head of the panel, with the search, which is there from the start.
const float HEAD = 150.0;

/// When a cell's turn comes, 0 to 1: down from the head, in uneven drifts.
float turnTo(vec2 cell) {
    vec2 d = middle(cell) - vec2(panel.z * 0.3, HEAD);
    float far = length(d / vec2(1.6, 1.0)) / max(length(vec2(panel.z * 0.44, panel.w - HEAD)), 1.0);
    return clamp(0.62 * far + 0.26 * vnoise(middle(cell) / 58.0 + u.seed * 40.0) + 0.12 * hash(cell + u.seed), 0.0, 1.0);
}

/// How far a cell has come in, and how far it has gone. One still on its way in as the panel closes
/// never lands: it is to fade by `caught`.
vec2 progress(vec2 cell) {
    float t = turnTo(cell);
    if (middle(cell).y < HEAD)
        return vec2(1.0, clamp((u.leave - t * 0.50) / 0.50, 0.0, 1.0));
    return clamp((vec2(u.enter, u.leave) - t * vec2(0.62, 0.50)) / vec2(0.38, 0.50), 0.0, 1.0);
}

float caught() { return 1.0 - smoothstep(0.0, 0.3, u.leave); }
