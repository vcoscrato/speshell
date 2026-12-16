//! The effects' GL objects: programs built from the themes' shaders and reflected by
//! member name, textures, shared unit-quad geometry, and framebuffers. Everything lives on
//! the shell's one GL context, which must be current when these are used.
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use glow::HasContext;

use crate::themes::fx::{Frame, item::ShaderItem};

/// A uniform block member's type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    F32,
    Vec2,
    Vec4,
    Mat4,
    Other,
}

/// A member of the shaders' uniform block (binding 0) at its std140 offset.
#[derive(Clone, Debug)]
pub struct Member {
    pub name: String,
    pub offset: u32,
    pub kind: Kind,
}

pub struct Program {
    pub id: glow::Program,
    pub ubo_size: usize,
    pub members: Vec<Member>,
    /// Each sampler and the texture unit its layout binding names.
    pub textures: Vec<(String, u32)>,
}

impl Program {
    pub fn member(&self, name: &str) -> Option<&Member> {
        self.members.iter().find(|m| m.name == name)
    }
}

enum Garbage {
    Texture(glow::Texture),
    Framebuffer(glow::Framebuffer),
    Buffer(glow::Buffer),
    VertexArray(glow::VertexArray),
}

type Built = Option<Rc<Program>>;

pub struct Gpu {
    pub gl: Rc<glow::Context>,
    programs: RefCell<HashMap<&'static str, Built>>,
    garbage: RefCell<Vec<Garbage>>,
    pub linear: glow::Sampler,
    pub nearest: glow::Sampler,
    pub trilinear: glow::Sampler,
    pub blank: glow::Texture,
    pub(crate) quad_vao: glow::VertexArray,
    pub(crate) ubo: glow::Buffer,
    straight: RefCell<ShaderItem>,
    texture_barrier: Option<unsafe extern "system" fn()>,
}

thread_local! {
    static GPU: RefCell<Option<Rc<Gpu>>> = const { RefCell::new(None) };
}

/// The effects' side of the shell's GL context, made on first use (the context must be current).
pub fn gpu() -> Rc<Gpu> {
    GPU.with(|g| g.borrow_mut().get_or_insert_with(|| Rc::new(Gpu::new())).clone())
}

/// Queues a custom mesh's buffers for deletion at the next frame.
pub(crate) fn discard(buffers: &[glow::Buffer], vao: glow::VertexArray) {
    let _ = GPU.try_with(|gpu| {
        if let Some(gpu) = gpu.borrow().as_ref() {
            let mut g = gpu.garbage.borrow_mut();
            g.extend(buffers.iter().map(|b| Garbage::Buffer(*b)));
            g.push(Garbage::VertexArray(vao));
        }
    });
}

/// A texture, and the framebuffer that draws into it when it is a layer.
pub struct Texture {
    pub id: glow::Texture,
    pub fbo: Option<glow::Framebuffer>,
    pub width: u32,
    pub height: u32,
    pub mipmaps: Cell<bool>,
}

impl Drop for Texture {
    fn drop(&mut self) {
        let _ = GPU.try_with(|gpu| {
            if let Some(gpu) = gpu.borrow().as_ref() {
                let mut g = gpu.garbage.borrow_mut();
                g.push(Garbage::Texture(self.id));
                g.extend(self.fbo.map(Garbage::Framebuffer));
            }
        });
    }
}

/// GL state the effects change, to hand back to FemtoVG as it was.
pub struct Saved {
    framebuffer: Option<glow::Framebuffer>,
    viewport: [i32; 4],
}

impl Saved {
    pub(super) fn bind(&self, gpu: &Gpu) {
        unsafe {
            gpu.gl.bind_framebuffer(glow::FRAMEBUFFER, self.framebuffer);
            gpu.gl.viewport(self.viewport[0], self.viewport[1], self.viewport[2], self.viewport[3]);
        }
    }
}

impl Gpu {
    fn new() -> Gpu {
        let egl = crate::platform::gl::egl().expect("the GL renderer");
        let gl = egl.gl.clone();
        unsafe {
            let sampler = |min: u32, mag: u32| {
                let s = gl.create_sampler().expect("sampler");
                for (p, v) in [
                    (glow::TEXTURE_MIN_FILTER, min),
                    (glow::TEXTURE_MAG_FILTER, mag),
                    (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                    (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
                ] {
                    gl.sampler_parameter_i32(s, p, v as i32);
                }
                s
            };
            let (linear, nearest, trilinear) =
                (sampler(glow::LINEAR, glow::LINEAR), sampler(glow::NEAREST, glow::NEAREST), sampler(glow::LINEAR_MIPMAP_LINEAR, glow::LINEAR));
            let blank = upload_rgba8(&gl, 1, 1, &[0, 0, 0, 0]);

            // Shared unit-quad geometry (0..1 in both pos and uv) for all 1×1 qt.vert items.
            let (quad_vao, quad_vbo, quad_ibo, ubo) = (
                gl.create_vertex_array().expect("quad vao"),
                gl.create_buffer().expect("quad vbo"),
                gl.create_buffer().expect("quad ibo"),
                gl.create_buffer().expect("ubo"),
            );
            let verts: [f32; 16] = [0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0];
            let idx: [u32; 6] = [0, 2, 3, 0, 3, 1];
            gl.bind_vertex_array(Some(quad_vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(quad_vbo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, as_bytes(&verts), glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 16, 0);
            gl.enable_vertex_attrib_array(1);
            gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, 16, 8);
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(quad_ibo));
            gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, as_bytes(&idx), glow::STATIC_DRAW);
            gl.bind_vertex_array(None);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);

            // Core in GL 4.5; glow doesn't wrap it.
            let texture_barrier =
                egl.api.get_proc_address("glTextureBarrier").map(|f| std::mem::transmute::<extern "system" fn(), unsafe extern "system" fn()>(f));
            Gpu {
                gl,
                programs: RefCell::new(HashMap::new()),
                garbage: RefCell::new(Vec::new()),
                linear,
                nearest,
                trilinear,
                blank,
                quad_vao,
                ubo,
                straight: RefCell::new(ShaderItem::new("unpremultiply.frag").blending(false)),
                texture_barrier,
            }
        }
    }

    /// Makes what was drawn into a texture readable by the next draw into that same texture.
    pub fn texture_barrier(&self) {
        if let Some(f) = self.texture_barrier {
            unsafe { f() }
        }
    }

    /// Turns a premultiplied half-float target into straight alpha in place for Slint.
    pub fn unpremultiply(&self, frame: &mut Frame, target: &Texture, size: (f32, f32)) {
        self.texture_barrier();
        let mut item = self.straight.borrow_mut();
        item.set_rect(0.0, 0.0, size.0, size.1).set_texture("source", target, false);
        frame.draw(&mut [&mut *item]);
    }

    /// Compiles every effect shader for theme `id` (plus shared passes) ahead of first use.
    pub fn prewarm_theme(&self, id: &str) -> usize {
        let prefix = format!("{id}/");
        let shared = ["unpremultiply.frag", "copy.frag"].into_iter();
        let theme = super::SHADERS.iter().map(|s| s.0).filter(|n| n.starts_with(&prefix) && n.ends_with(".frag") && !super::is_painting(n));
        shared.chain(theme).filter(|frag| self.program(frag).is_some()).count()
    }

    /// Deletes the programs nothing holds but this cache. Returns the count deleted.
    pub fn forget_unused(&self) -> usize {
        let mut programs = self.programs.borrow_mut();
        let before = programs.len();
        programs.retain(|_, p| match p {
            Some(p) if Rc::strong_count(p) > 1 => true,
            Some(p) => {
                unsafe { self.gl.delete_program(p.id) };
                false
            }
            None => false,
        });
        drop(programs);
        self.collect();
        before - self.programs.borrow().len()
    }

    /// Build each program once per context and cache failed builds too.
    pub fn program(&self, frag: &'static str) -> Option<Rc<Program>> {
        if let Some(p) = self.programs.borrow().get(frag) {
            return p.clone();
        }
        let vert = super::vertex_shader(frag);
        let built = match unsafe { self.build(frag, vert) } {
            Ok(p) => Some(Rc::new(p)),
            Err(e) => {
                eprintln!("speshell: effect shader {frag} + {vert}: {e}");
                None
            }
        };
        self.programs.borrow_mut().insert(frag, built.clone());
        built
    }

    unsafe fn build(&self, frag: &str, vert: &str) -> Result<Program, String> {
        let gl = &self.gl;
        let fs = super::shader_source(frag).ok_or("no such shader")?;
        // Each stage can declare its own view of binding 0; GL links blocks by name, so the
        // vertex stage gets its own block name over the same binding.
        let vs = super::shader_source(vert).ok_or("no such vertex shader")?.replacen("uniform buf", "uniform buf_vertex", 1);
        unsafe {
            let program = gl.create_program()?;
            let mut shaders = Vec::new();
            let cleanup = |shaders: &[glow::Shader], delete_prog: bool| {
                for &s in shaders {
                    gl.detach_shader(program, s);
                    gl.delete_shader(s);
                }
                if delete_prog {
                    gl.delete_program(program);
                }
            };
            for (kind, src) in [(glow::VERTEX_SHADER, vs.as_str()), (glow::FRAGMENT_SHADER, fs)] {
                let s = gl.create_shader(kind).inspect_err(|_| cleanup(&shaders, true))?;
                gl.shader_source(s, src);
                gl.compile_shader(s);
                if !gl.get_shader_compile_status(s) {
                    let log = gl.get_shader_info_log(s);
                    gl.delete_shader(s);
                    cleanup(&shaders, true);
                    return Err(log);
                }
                gl.attach_shader(program, s);
                shaders.push(s);
            }
            gl.link_program(program);
            cleanup(&shaders, false);
            if !gl.get_program_link_status(program) {
                let log = gl.get_program_info_log(program);
                gl.delete_program(program);
                return Err(log);
            }
            let mut ubo_size = 0;
            let mut blocks = Vec::new();
            for block in ["buf", "buf_vertex"] {
                if let Some(i) = gl.get_uniform_block_index(program, block) {
                    ubo_size = ubo_size.max(gl.get_active_uniform_block_parameter_i32(program, i, glow::UNIFORM_BLOCK_DATA_SIZE) as usize);
                    gl.uniform_block_binding(program, i, 0);
                    blocks.push(i as i32);
                }
            }
            let mut members: Vec<Member> = Vec::new();
            let mut textures = Vec::new();
            for i in 0..gl.get_active_uniforms(program) {
                let Some(u) = gl.get_active_uniform(program, i) else { continue };
                if u.utype == glow::SAMPLER_2D {
                    if let Some(loc) = gl.get_uniform_location(program, &u.name) {
                        let mut unit = [0i32];
                        gl.get_uniform_i32(program, &loc, &mut unit);
                        textures.push((u.name.trim_end_matches("[0]").to_string(), unit[0] as u32));
                    }
                    continue;
                }
                let block = gl.get_active_uniforms_parameter(program, &[i], glow::UNIFORM_BLOCK_INDEX)[0];
                if !blocks.contains(&block) {
                    continue;
                }
                let name = u.name.split_once('.').map_or(u.name.as_str(), |(_, m)| m).trim_end_matches("[0]").to_string();
                if members.iter().any(|m| m.name == name) {
                    continue;
                }
                let offset = gl.get_active_uniforms_parameter(program, &[i], glow::UNIFORM_OFFSET)[0] as u32;
                let kind = match u.utype {
                    glow::FLOAT => Kind::F32,
                    glow::FLOAT_VEC2 => Kind::Vec2,
                    glow::FLOAT_VEC4 => Kind::Vec4,
                    glow::FLOAT_MAT4 => Kind::Mat4,
                    _ => Kind::Other,
                };
                members.push(Member { name, offset, kind });
            }
            Ok(Program { id: program, ubo_size: ubo_size.max(16), members, textures })
        }
    }

    /// Deletes what effects dropped since the last frame.
    pub fn collect(&self) {
        for g in self.garbage.borrow_mut().drain(..) {
            unsafe {
                match g {
                    Garbage::Texture(t) => self.gl.delete_texture(t),
                    Garbage::Framebuffer(f) => self.gl.delete_framebuffer(f),
                    Garbage::Buffer(b) => self.gl.delete_buffer(b),
                    Garbage::VertexArray(v) => self.gl.delete_vertex_array(v),
                }
            }
        }
    }

    /// A texture of premultiplied RGBA8 rows, top row first.
    pub fn texture_rgba(&self, pixels: &[u8], width: u32, height: u32) -> Texture {
        let id = unsafe { upload_rgba8(&self.gl, width, height, pixels) };
        Texture { id, fbo: None, width, height, mipmaps: Cell::new(false) }
    }

    pub fn write_texture(&self, tex: &Texture, pixels: &[u8]) {
        let data = glow::PixelUnpackData::Slice(Some(pixels));
        unsafe {
            self.gl.bind_texture(glow::TEXTURE_2D, Some(tex.id));
            self.gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
            self.gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, tex.width as i32, tex.height as i32, glow::RGBA, glow::UNSIGNED_BYTE, data);
            self.gl.bind_texture(glow::TEXTURE_2D, None);
        }
    }

    /// Reads premultiplied RGBA8 pixels out of a framebuffer-backed texture.
    pub fn read_rgba(&self, target: &Texture, out: &mut [u8]) {
        let saved = self.save();
        unsafe {
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, target.fbo);
            self.gl.pixel_store_i32(glow::PACK_ALIGNMENT, 4);
            self.gl.read_pixels(0, 0, target.width as i32, target.height as i32, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(out)));
        }
        self.restore(saved);
    }

    /// A texture items draw into: RGBA8, or RGBA16F for float tables and HDR straight-alpha.
    pub fn layer(&self, width: u32, height: u32, float: bool) -> Texture {
        let (internal, ty) = if float { (glow::RGBA16F, glow::HALF_FLOAT) } else { (glow::RGBA8, glow::UNSIGNED_BYTE) };
        self.layer_with(width, height, internal, ty)
    }

    /// An RGBA32F layer for tables holding screen-space coordinates or velocities.
    pub fn layer_f32(&self, width: u32, height: u32) -> Texture {
        self.layer_with(width, height, glow::RGBA32F, glow::FLOAT)
    }

    fn layer_with(&self, width: u32, height: u32, internal: u32, ty: u32) -> Texture {
        let (w, h) = (width.max(1), height.max(1));
        unsafe {
            let gl = &self.gl;
            let id = gl.create_texture().expect("texture");
            gl.bind_texture(glow::TEXTURE_2D, Some(id));
            gl.tex_image_2d(glow::TEXTURE_2D, 0, internal as i32, w as i32, h as i32, 0, glow::RGBA, ty, glow::PixelUnpackData::Slice(None));
            for (p, v) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, p, v as i32);
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            let previous = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            let fbo = gl.create_framebuffer().expect("framebuffer");
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(id), 0);
            gl.bind_framebuffer(glow::FRAMEBUFFER, previous);
            Texture { id, fbo: Some(fbo), width: w, height: h, mipmaps: Cell::new(false) }
        }
    }

    pub fn generate_mipmaps(&self, tex: &Texture) {
        if tex.mipmaps.get() {
            return;
        }
        unsafe {
            self.gl.bind_texture(glow::TEXTURE_2D, Some(tex.id));
            self.gl.generate_mipmap(glow::TEXTURE_2D);
            self.gl.bind_texture(glow::TEXTURE_2D, None);
        }
        tex.mipmaps.set(true);
    }

    pub fn save(&self) -> Saved {
        unsafe {
            let framebuffer = self.gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            let mut viewport = [0; 4];
            self.gl.get_parameter_i32_slice(glow::VIEWPORT, &mut viewport);
            Saved { framebuffer, viewport }
        }
    }

    /// Hands the context back to FemtoVG, which sets the rest of its state each frame.
    pub fn restore(&self, s: Saved) {
        s.bind(self);
        unsafe {
            let gl = &self.gl;
            gl.use_program(None);
            gl.bind_vertex_array(None);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            gl.bind_buffer_base(glow::UNIFORM_BUFFER, 0, None);
            for unit in 0..8 {
                gl.bind_sampler(unit, None);
            }
            gl.active_texture(glow::TEXTURE0);
            gl.enable(glow::BLEND);
        }
    }
}

unsafe fn upload_rgba8(gl: &glow::Context, width: u32, height: u32, pixels: &[u8]) -> glow::Texture {
    let data = glow::PixelUnpackData::Slice(Some(pixels));
    unsafe {
        let id = gl.create_texture().expect("texture");
        gl.bind_texture(glow::TEXTURE_2D, Some(id));
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
        gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, width as i32, height as i32, 0, glow::RGBA, glow::UNSIGNED_BYTE, data);
        gl.bind_texture(glow::TEXTURE_2D, None);
        id
    }
}

pub(crate) fn as_bytes<T: Copy>(v: &[T]) -> &[u8] {
    // SAFETY: f32 and u32 have no padding or invalid bit patterns.
    unsafe { std::slice::from_raw_parts(v.as_ptr().cast(), std::mem::size_of_val(v)) }
}
