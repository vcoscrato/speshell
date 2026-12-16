//! A fragment shader drawn over a rectangle or grid, with uniforms set by name.
use std::rc::Rc;

use glow::HasContext;

use crate::themes::fx::gpu::{self, Gpu, Kind, Member, Program, Texture, as_bytes};
use crate::themes::fx::palette::Color;

/// A uniform's value.
#[derive(Clone, Copy, Debug)]
pub enum Value {
    Float(f32),
    Vec2([f32; 2]),
    Vec4([f32; 4]),
    Mat4([f32; 16]),
}

macro_rules! from_value {
    ($($ty:ty => |$v:ident| $expr:expr),+ $(,)?) => {
        $(impl From<$ty> for Value {
            fn from($v: $ty) -> Self { $expr }
        })+
    };
}

from_value! {
    f32 => |v| Value::Float(v),
    bool => |v| Value::Float(if v { 1.0 } else { 0.0 }),
    [f32; 2] => |v| Value::Vec2(v),
    (f32, f32) => |v| Value::Vec2([v.0, v.1]),
    [f32; 4] => |v| Value::Vec4(v),
    Color => |c| Value::Vec4(c.premultiplied()),
    Rect => |r| Value::Vec4([r.x, r.y, r.w, r.h]),
}

/// Sets multiple uniforms on a `ShaderItem` (returns `&mut ShaderItem`).
#[macro_export]
macro_rules! fx_set {
    ($item:expr, $($k:expr => $v:expr),+ $(,)?) => { ($item)$(.set($k, $v))+ };
}

/// Attaches multiple static uniforms on a `ShaderItem` builder (returns `ShaderItem`).
#[macro_export]
macro_rules! fx_with {
    ($item:expr, $($k:expr => $v:expr),+ $(,)?) => { ($item)$(.with($k, $v))+ };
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

struct Mesh {
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    ibo: glow::Buffer,
    indices: i32,
    geometry: Option<(f32, f32, u32, u32)>,
}

pub struct ShaderItem {
    frag: &'static str,
    pub rect: Rect,
    pub visible: bool,
    pub opacity: f32,
    /// Premultiplied over what is there, or replace it.
    pub blending: bool,
    /// Degrees clockwise about the rect's center.
    pub rotation: f32,
    grid: (u32, u32),
    program: Option<Option<Rc<Program>>>,
    ubo: Vec<u8>,
    /// Static uniforms applied once when the program first links (safe before GL is current).
    static_uniforms: Vec<(&'static str, Value)>,
    textures: Vec<(String, glow::Texture, Filter)>,
    /// Allocated only for non-unit meshes or custom vertex shaders; 1×1 qt.vert items share Gpu::quad_vao.
    mesh: Option<Mesh>,
}

impl ShaderItem {
    pub fn new(frag: &'static str) -> ShaderItem {
        ShaderItem {
            frag,
            rect: Rect::default(),
            visible: true,
            opacity: 1.0,
            blending: true,
            rotation: 0.0,
            grid: (1, 1),
            program: None,
            ubo: Vec::new(),
            static_uniforms: Vec::new(),
            textures: Vec::new(),
            mesh: None,
        }
    }

    pub fn blending(mut self, blending: bool) -> Self {
        self.blending = blending;
        self
    }

    pub fn grid_size(mut self, nx: u32, ny: u32) -> Self {
        self.grid = (nx.max(1), ny.max(1));
        self
    }

    /// Queues a static uniform to apply once the shader links (does not require GL to be current).
    pub fn with(mut self, name: &'static str, value: impl Into<Value>) -> Self {
        self.static_uniforms.push((name, value.into()));
        self
    }

    pub fn with_colors(mut self, colors: impl IntoIterator<Item = (&'static str, Color)>) -> Self {
        self.static_uniforms.extend(colors.into_iter().map(|(n, c)| (n, c.into())));
        self
    }

    // Built on first use, in a frame, where the context is current.
    fn program(&mut self) -> Option<Rc<Program>> {
        if self.program.is_none() {
            let p = gpu::gpu().program(self.frag);
            if let Some(p) = &p {
                self.ubo = vec![0; p.ubo_size];
                for (name, value) in std::mem::take(&mut self.static_uniforms) {
                    if let Some(m) = p.member(name) {
                        write_member(&mut self.ubo, m, value, self.frag);
                    }
                }
            }
            self.program = Some(p);
        }
        self.program.clone().flatten()
    }

    pub fn grid(&mut self, nx: u32, ny: u32) -> &mut Self {
        self.grid = (nx.max(1), ny.max(1));
        self
    }

    pub fn set_rect(&mut self, x: f32, y: f32, w: f32, h: f32) -> &mut Self {
        self.rect = Rect::new(x, y, w, h);
        self
    }

    pub fn set_box(&mut self, r: Rect) -> &mut Self {
        self.rect = r;
        self
    }

    pub fn set_source(&mut self, tex: Option<&Texture>) -> &mut Self {
        if let Some(t) = tex {
            self.set_texture("source", t, true);
        }
        self
    }

    /// Sets the uniform `name` in either shader; a name neither declares is ignored.
    pub fn set(&mut self, name: &str, value: impl Into<Value>) -> &mut Self {
        if let Some(p) = self.program()
            && let Some(m) = p.member(name)
        {
            write_member(&mut self.ubo, m, value.into(), self.frag);
        }
        self
    }

    /// Binds a texture to the sampler `name`.
    pub fn set_texture(&mut self, name: &str, tex: &Texture, smooth: bool) -> &mut Self {
        let filter = match (smooth, tex.mipmaps.get()) {
            (false, _) => Filter::Nearest,
            (true, false) => Filter::Linear,
            (true, true) => Filter::Trilinear,
        };
        match self.textures.iter_mut().find(|t| t.0 == name) {
            Some(t) => (t.1, t.2) = (tex.id, filter),
            None => self.textures.push((name.to_string(), tex.id, filter)),
        }
        self
    }

    /// Draws the item into the bound framebuffer (`size` logical px).
    pub(crate) fn draw(&mut self, gpu: &Gpu, size: (f32, f32), window: bool) {
        let r = self.rect;
        if !self.visible || r.w <= 0.0 || r.h <= 0.0 || self.opacity <= 0.0 {
            return;
        }
        let Some(p) = self.program() else { return };
        let (sx, sy, y0) = if window { (2.0 / size.0, -2.0 / size.1, 1.0) } else { (2.0 / size.0, 2.0 / size.1, -1.0) };
        let unit_quad = self.grid == (1, 1) && super::vertex_shader(self.frag) == "qt.vert";
        let (sw, sh) = if unit_quad { (r.w, r.h) } else { (1.0, 1.0) };
        let m = if self.rotation == 0.0 {
            [sx * sw, 0.0, 0.0, 0.0, 0.0, sy * sh, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, r.x * sx - 1.0, r.y * sy + y0, 0.0, 1.0]
        } else {
            let (c, s) = turn(self.rotation);
            let (ox, oy) = (r.w / 2.0, r.h / 2.0);
            let tx = (r.x + ox) + (c * -ox - s * -oy);
            let ty = (r.y + oy) + (s * -ox + c * -oy);
            [sx * c * sw, sy * s * sw, 0.0, 0.0, sx * -s * sh, sy * c * sh, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, tx * sx - 1.0, ty * sy + y0, 0.0, 1.0]
        };
        if let Some(mem) = p.member("qt_Matrix") {
            write_member(&mut self.ubo, mem, Value::Mat4(m), self.frag);
        }
        if let Some(mem) = p.member("qt_Opacity") {
            write_member(&mut self.ubo, mem, Value::Float(self.opacity), self.frag);
        }
        let gl = &gpu.gl;
        unsafe {
            let indices = if unit_quad {
                gl.bind_vertex_array(Some(gpu.quad_vao));
                6
            } else {
                let o = self.mesh.get_or_insert_with(|| {
                    let vao = gl.create_vertex_array().expect("vao");
                    let (vbo, ibo) = (gl.create_buffer().expect("vbo"), gl.create_buffer().expect("ibo"));
                    gl.bind_vertex_array(Some(vao));
                    gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
                    gl.enable_vertex_attrib_array(0);
                    gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 16, 0);
                    gl.enable_vertex_attrib_array(1);
                    gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, 16, 8);
                    gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ibo));
                    Mesh { vao, vbo, ibo, indices: 0, geometry: None }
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
                o.indices
            };
            gl.bind_buffer(glow::UNIFORM_BUFFER, Some(gpu.ubo));
            gl.buffer_data_u8_slice(glow::UNIFORM_BUFFER, &self.ubo, glow::STREAM_DRAW);
            gl.use_program(Some(p.id));
            gl.bind_buffer_base(glow::UNIFORM_BUFFER, 0, Some(gpu.ubo));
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
            gl.draw_elements(glow::TRIANGLES, indices, glow::UNSIGNED_INT, 0);
        }
    }
}

impl Drop for ShaderItem {
    fn drop(&mut self) {
        if let Some(o) = self.mesh.take() {
            gpu::discard(&[o.vbo, o.ibo], o.vao);
        }
    }
}

fn turn(degrees: f32) -> (f32, f32) {
    match degrees {
        90.0 | -270.0 => (0.0, 1.0),
        -90.0 | 270.0 => (0.0, -1.0),
        180.0 | -180.0 => (-1.0, 0.0),
        _ => {
            let a = degrees.to_radians();
            (a.cos(), a.sin())
        }
    }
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
    let f = f32::to_bits;
    match (m.kind, v) {
        (Kind::F32, Value::Float(x)) => put(ubo, m.offset, &[f(x)]),
        (Kind::Vec2, Value::Vec2(a)) => put(ubo, m.offset, &a.map(f)),
        (Kind::Vec4, Value::Vec4(a)) => put(ubo, m.offset, &a.map(f)),
        (Kind::Mat4, Value::Mat4(a)) => put(ubo, m.offset, &a.map(f)),
        _ => {
            if cfg!(debug_assertions) {
                eprintln!("speshell-fx: {shader}: {} is {:?}, given {v:?}", m.name, m.kind);
            }
        }
    }
}
