// What every effect's shader starts with, after what shader.rs writes from the Rust declarations:
// the Palette, the Scene (its members plain names: theme, panel, size, radius, time, scale and the
// theme's own colors), the Draw and its textures. common.glsl and the theme's files follow. A
// theme's file draws with
//     vec4 draw()      the color at this pixel, premultiplied by its alpha
// and, to place vertices of its own instead of filling the draw's rectangle, has
//     vec2 vertex()    where vertex gl_VertexID of piece gl_InstanceID goes on the frame
// Such a file is built for both stages: vertex() goes inside #ifdef VERTEX, draw() in its #else,
// and what one hands the other is declared once, before them, as `varying` or `flat varying`.

layout(location = 0) uniform vec4 view;      // logical pixels to clip space: a scale, then a shift
layout(location = 1) uniform bool straight;  // for Slint's images, whose alpha is straight

#ifdef VERTEX
#define varying out
#else
#define varying in
#endif

// The draw's own values. Where one call draws many, each hands its own to its pixels: a buffer read
// at every pixel costs far more.
#ifdef MANY
#ifdef VERTEX
layout(std430, binding = 0) readonly buffer Draws { Draw draws[]; };
#endif
flat varying Draw u;
#else
layout(std140, binding = 1) uniform Draws { Draw u; };
#endif

varying vec2 uv;    // 0 to 1 across the draw's rectangle
#ifndef VERTEX
vec2 local = (uv - 0.5) * u.rect.zw;      // logical pixels from the rectangle's center
vec2 pos = u.rect.xy + uv * u.rect.zw;    // logical pixels on the frame
#endif
