const int MIST = 22;
const int ORBS = 9;

vec2 orbit(vec2 h, float dist, float s) { return rrPoint(s, h + dist, u.radius + dist); }
