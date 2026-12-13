//! ShaderItem: Qt Quick's ShaderEffect on GL. It draws one fragment shader over its rect
//! (or a grid, as GridMesh), with uniforms set by name as QML sets properties.
use std::rc::Rc;

use glow::HasContext;

use crate::themes::fx::gpu::{self, Gpu, Kind, Member, Program, Texture};
use crate::themes::fx::palette::Color;

/// A uniform's value, converted to the member's type as Qt converts properties.
#[derive(Clone, Copy, Debug)]
pub enum Value {
    Float(f32),
    Int(i32),
    Bool(bool),
    Vec2([f32; 2]),
    Vec3([f32; 3]),
    Vec4([f32; 4]),
    Mat4([f32; 16]),
}

impl From<f32> for Value {
    fn from(v: f32) -> Self {
        Value::Float(v)
    }
}
impl From<i32> for Value {
    fn from(v: i32) -> Self {
        Value::Int(v)
    }
}
impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Value::Bool(v)
    }
}
impl From<[f32; 2]> for Value {
    fn from(v: [f32; 2]) -> Self {
        Value::Vec2(v)
    }
}
impl From<(f32, f32)> for Value {
    fn from(v: (f32, f32)) -> Self {
        Value::Vec2([v.0, v.1])
    }
}
impl From<[f32; 3]> for Value {
    fn from(v: [f32; 3]) -> Self {
        Value::Vec3(v)
    }
}
impl From<[f32; 4]> for Value {
    fn from(v: [f32; 4]) -> Self {
        Value::Vec4(v)
    }
}
/// A color goes in premultiplied, as Qt passes QColor to a vec4.
impl From<Color> for Value {
    fn from(c: Color) -> Self {
        Value::Vec4(c.premultiplied())
    }
}
/// A rect goes in as vec4(x, y, width, height), as Qt passes QRectF.
impl From<Rect> for Value {
    fn from(r: Rect) -> Self {
        Value::Vec4([r.x, r.y, r.w, r.h])
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Filter {
    Nearest,
    Linear,
    Trilinear,
}

struct Objects {
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    ibo: glow::Buffer,
    ubo: glow::Buffer,
    indices: i32,
    geometry: Option<(f32, f32, u32, u32)>,
}

pub struct ShaderItem {
    frag: String,
    vert: String,
    pub rect: Rect,
    pub visible: bool,
    pub opacity: f32,
    /// ShaderEffect.blending: premultiplied over what is there, or replace it.
    pub blending: bool,
    /// Item.rotation: degrees clockwise about the rect's center (the default transformOrigin).
    pub rotation: f32,
    /// Draw with Qt OpenGL's bottom-up Y clip orientation (row 0 at the bottom of the
    /// framebuffer), so `dFdy()` has Qt OpenGL's sign.
    pub flip_y: bool,
    grid: (u32, u32),
    program: Option<Option<Rc<Program>>>,
    ubo: Vec<u8>,
    ubo_dirty: bool,
    textures: Vec<(String, glow::Texture, Filter)>,
    objects: Option<Objects>,
}

impl ShaderItem {
    /// An item drawing the fragment shader `frag` ("cosmos/Glint.frag") with Qt's vertex shader.
    pub fn new(frag: &str) -> ShaderItem {
        Self::with_vertex(frag, "qt.vert")
    }

    pub fn with_vertex(frag: &str, vert: &str) -> ShaderItem {
        crate::themes::fx::gpu::want(frag, vert);
        ShaderItem {
            frag: frag.to_string(),
            vert: vert.to_string(),
            rect: Rect::default(),
            visible: true,
            opacity: 1.0,
            blending: true,
            rotation: 0.0,
            flip_y: false,
            grid: (1, 1),
            program: None,
            ubo: Vec::new(),
            ubo_dirty: true,
            textures: Vec::new(),
            objects: None,
        }
    }

    // Built on first use, in a frame, where the context is current.
    fn program(&mut self) -> Option<Rc<Program>> {
        if self.program.is_none() {
            let p = gpu::gpu().program(&self.frag, &self.vert);
            if let Some(p) = &p {
                self.ubo = vec![0; p.ubo_size];
            }
            self.program = Some(p);
        }
        self.program.clone().flatten()
    }

    /// GridMesh's resolution: the item drawn as nx × ny cells, for vertex shaders that move
    /// pieces on their own quads.
    pub fn grid(&mut self, nx: u32, ny: u32) -> &mut Self {
        self.grid = (nx.max(1), ny.max(1));
        self
    }

    pub fn set_rect(&mut self, x: f32, y: f32, w: f32, h: f32) -> &mut Self {
        self.rect = Rect::new(x, y, w, h);
        self
    }

    /// Sets the uniform `name` in either shader; a name neither declares is ignored, as Qt
    /// ignores properties its shaders don't read.
    pub fn set(&mut self, name: &str, value: impl Into<Value>) -> &mut Self {
        if let Some(p) = self.program()
            && let Some(m) = p.member(name)
        {
            write_member(&mut self.ubo, m, value.into(), &self.frag);
            self.ubo_dirty = true;
        }
        self
    }

    /// Binds a texture to the sampler `name`; `smooth` is linear filtering (ShaderEffectSource.smooth),
    /// between mip levels too when the texture has them (ShaderEffectSource.mipmap).
    pub fn set_texture(&mut self, name: &str, tex: &Texture, smooth: bool) -> &mut Self {
        let filter = match (smooth, tex.mipmaps) {
            (false, _) => Filter::Nearest,
            (true, false) => Filter::Linear,
            (true, true) => Filter::Trilinear,
        };
        match self.textures.iter_mut().find(|t| t.0 == name) {
            Some(t) => {
                t.1 = tex.id;
                t.2 = filter;
            }
            None => self.textures.push((name.to_string(), tex.id, filter)),
        }
        self
    }

    /// Draws the item into the bound framebuffer, which is `size` logical px; false when
    /// there is nothing to draw.
    pub(crate) fn draw(&mut self, gpu: &Gpu, size: (f32, f32), window: bool) -> bool {
        let r = self.rect;
        if !self.visible || r.w <= 0.0 || r.h <= 0.0 || self.opacity <= 0.0 {
            return false;
        }
        let Some(p) = self.program() else { return false };
        // qt_Matrix maps the item's own px to clip space with rows top first, as Qt's
        // Vulkan path and the textures' (and Slint's) top-left origin have them; `flip_y`
        // maps top to +1 (bottom-up), matching Qt OpenGL's FBO orientation and dFdy sign.
        // When drawing on the window itself, GL already expects the top at +1.
        let (sx, sy, y0) = if self.flip_y != window { (2.0 / size.0, -2.0 / size.1, 1.0) } else { (2.0 / size.0, 2.0 / size.1, -1.0) };
        let m = if self.rotation == 0.0 {
            [sx, 0.0, 0.0, 0.0, 0.0, sy, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, r.x * sx - 1.0, r.y * sy + y0, 0.0, 1.0]
        } else {
            // As Qt builds a turned item's matrix (QMatrix4x4, floats): to its place, to its
            // center, turned, and back from its center.
            let (c, s) = turn(self.rotation);
            let (ox, oy) = (r.w / 2.0, r.h / 2.0);
            let tx = (r.x + ox) + (c * -ox + -s * -oy);
            let ty = (r.y + oy) + (s * -ox + c * -oy);
            [sx * c, sy * s, 0.0, 0.0, sx * -s, sy * c, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, tx * sx - 1.0, ty * sy + y0, 0.0, 1.0]
        };
        self.set("qt_Matrix", Value::Mat4(m));
        self.set("qt_Opacity", self.opacity);
        let gl = &gpu.gl;
        unsafe {
            let o = self.objects.get_or_insert_with(|| {
                let vao = gl.create_vertex_array().expect("vao");
                let (vbo, ibo, ubo) = (gl.create_buffer().expect("vbo"), gl.create_buffer().expect("ibo"), gl.create_buffer().expect("ubo"));
                gl.bind_vertex_array(Some(vao));
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
                gl.enable_vertex_attrib_array(0);
                gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 16, 0);
                gl.enable_vertex_attrib_array(1);
                gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, 16, 8);
                gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ibo));
                Objects { vao, vbo, ibo, ubo, indices: 0, geometry: None }
            });
            gl.bind_vertex_array(Some(o.vao));
            let geometry = (r.w, r.h, self.grid.0, self.grid.1);
            if o.geometry != Some(geometry) {
                let (nx, ny) = self.grid;
                let mut v = Vec::with_capacity(((nx + 1) * (ny + 1) * 4) as usize);
                for j in 0..=ny {
                    for i in 0..=nx {
                        let (u, t) = (i as f32 / nx as f32, j as f32 / ny as f32);
                        v.extend_from_slice(&[u * r.w, t * r.h, u, t]);
                    }
                }
                // Each cell's two triangles as the strip of Qt's GridMesh (every ShaderEffect's
                // mesh, 1 × 1 by default) draws them, split from its top-left to its
                // bottom-right corner, so varyings interpolate as in Qt.
                let mut idx: Vec<u32> = Vec::with_capacity((nx * ny * 6) as usize);
                for j in 0..ny {
                    for i in 0..nx {
                        let a = j * (nx + 1) + i;
                        let b = a + nx + 1;
                        idx.extend_from_slice(&[a, b, b + 1, a, b + 1, a + 1]);
                    }
                }
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(o.vbo));
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, as_bytes(&v), glow::STATIC_DRAW);
                gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, as_bytes(&idx), glow::STATIC_DRAW);
                o.indices = idx.len() as i32;
                o.geometry = Some(geometry);
            }
            if self.ubo_dirty {
                gl.bind_buffer(glow::UNIFORM_BUFFER, Some(o.ubo));
                gl.buffer_data_u8_slice(glow::UNIFORM_BUFFER, &self.ubo, glow::DYNAMIC_DRAW);
                self.ubo_dirty = false;
            }
            gl.use_program(Some(p.id));
            gl.bind_buffer_base(glow::UNIFORM_BUFFER, 0, Some(o.ubo));
            for (name, unit) in &p.textures {
                let (tex, filter) = self.textures.iter().find(|t| &t.0 == name).map_or((gpu.blank, Filter::Linear), |t| (t.1, t.2));
                gl.active_texture(glow::TEXTURE0 + unit);
                gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                gl.bind_sampler(
                    *unit,
                    Some(match filter {
                        Filter::Nearest => gpu.nearest,
                        Filter::Linear => gpu.linear,
                        Filter::Trilinear => gpu.trilinear,
                    }),
                );
            }
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::SCISSOR_TEST);
            gl.disable(glow::STENCIL_TEST);
            gl.disable(glow::DEPTH_TEST);
            if self.blending {
                gl.enable(glow::BLEND);
                gl.blend_func_separate(glow::ONE, glow::ONE_MINUS_SRC_ALPHA, glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            } else {
                gl.disable(glow::BLEND);
            }
            gl.draw_elements(glow::TRIANGLES, o.indices, glow::UNSIGNED_INT, 0);
        }
        true
    }
}

impl Drop for ShaderItem {
    fn drop(&mut self) {
        if let Some(o) = self.objects.take() {
            gpu::discard(&[o.vbo, o.ibo, o.ubo], o.vao);
        }
    }
}

/// QMatrix4x4::rotate's cosine and sine of `degrees`, exact at the quarter turns.
fn turn(degrees: f32) -> (f32, f32) {
    match degrees {
        90.0 | -270.0 => (0.0, 1.0),
        -90.0 | 270.0 => (0.0, -1.0),
        180.0 | -180.0 => (-1.0, 0.0),
        _ => {
            let a = degrees * (std::f64::consts::PI / 180.0) as f32;
            (a.cos(), a.sin())
        }
    }
}

fn as_bytes<T: Copy>(v: &[T]) -> &[u8] {
    // SAFETY: f32 and u32 have no padding or invalid bit patterns.
    unsafe { std::slice::from_raw_parts(v.as_ptr().cast(), std::mem::size_of_val(v)) }
}

fn put(ubo: &mut [u8], offset: u32, words: &[u32]) {
    let o = offset as usize;
    if o + words.len() * 4 > ubo.len() {
        return;
    }
    for (i, w) in words.iter().enumerate() {
        ubo[o + i * 4..o + i * 4 + 4].copy_from_slice(&w.to_ne_bytes());
    }
}

fn write_member(ubo: &mut [u8], m: &Member, v: Value, shader: &str) {
    let f = |x: f32| x.to_bits();
    match (m.kind, v) {
        (Kind::F32, Value::Float(x)) => put(ubo, m.offset, &[f(x)]),
        (Kind::F32, Value::Int(x)) => put(ubo, m.offset, &[f(x as f32)]),
        (Kind::F32, Value::Bool(x)) => put(ubo, m.offset, &[f(x as u8 as f32)]),
        (Kind::I32 | Kind::U32 | Kind::Bool, Value::Int(x)) => put(ubo, m.offset, &[x as u32]),
        (Kind::I32 | Kind::U32 | Kind::Bool, Value::Bool(x)) => put(ubo, m.offset, &[x as u32]),
        (Kind::Bool, Value::Float(x)) => put(ubo, m.offset, &[(x != 0.0) as u32]),
        (Kind::I32 | Kind::U32, Value::Float(x)) => put(ubo, m.offset, &[x as i32 as u32]),
        (Kind::Vec2, Value::Vec2(a)) => put(ubo, m.offset, &a.map(f)),
        (Kind::Vec3, Value::Vec3(a)) => put(ubo, m.offset, &a.map(f)),
        (Kind::Vec4, Value::Vec4(a)) => put(ubo, m.offset, &a.map(f)),
        (Kind::Vec3, Value::Vec4(a)) => put(ubo, m.offset, &[f(a[0]), f(a[1]), f(a[2])]),
        (Kind::Mat4, Value::Mat4(a)) => put(ubo, m.offset, &a.map(f)),
        _ => {
            if cfg!(debug_assertions) {
                eprintln!("speshell-fx: {shader}: {} is {:?}, given {v:?}", m.name, m.kind);
            }
        }
    }
}
