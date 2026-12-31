// The bolt that splits the old wallpaper, as Tear.frag's table holds it: its x at each row of pixels
// in the first row, then two texels a fork and two an ember. Embers.frag sorts the embers by band.
const int FORKS = 4;
const int EMBERS = 32;
const float BAND = 16.0;
const int SLOTS = 8;
const float REACH = 16.0;

// A fork's texel or an ember's.
vec4 traits(sampler2D tear, int i) { return texelFetch(tear, ivec2(i, 1), 0); }

// How far each half is flung, `split` of the way through.
float gapAt(float split) { return size.x * 0.72 * pow(split, 2.1); }
