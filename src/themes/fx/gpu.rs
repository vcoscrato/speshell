//! The effects' GL objects: programs built from the themes' shaders and reflected by
//! member name, textures, and the framebuffers layers render into. Everything lives on the
//! shell's one GL context, which must be current when these are used.
use std::{cell::RefCell, collections::HashMap, rc::Rc};

use glow::HasContext;

/// A uniform block member's type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    F32,
    I32,
    U32,
    Bool,
    Vec2,
    Vec3,
    Vec4,
    Mat4,
    Other,
}

/// A member of the shaders' uniform block (binding 0) at its std140 offset (an array's first
/// element).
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

/// A program as it built from a fragment and a vertex shader: None when it didn't.
type Built = Option<Rc<Program>>;

pub struct Gpu {
    pub gl: glow::Context,
    programs: RefCell<HashMap<(String, String), Built>>,
    garbage: RefCell<Vec<Garbage>>,
    pub linear: glow::Sampler,
    pub nearest: glow::Sampler,
    /// Linear between the two nearest mip levels, for mipmapped textures.
    pub trilinear: glow::Sampler,
    pub blank: glow::Texture,
    texture_barrier: Option<unsafe extern "system" fn()>,
}

thread_local! {
    static GPU: RefCell<Option<Rc<Gpu>>> = const { RefCell::new(None) };
    /// The program of each ShaderItem made so far, for `prewarm`.
    static WANTED: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
}

/// Notes the program a ShaderItem will draw with.
pub(crate) fn want(frag: &str, vert: &str) {
    WANTED.with(|w| {
        let mut w = w.borrow_mut();
        if !w.iter().any(|(f, v)| f == frag && v == vert) {
            w.push((frag.to_string(), vert.to_string()));
        }
    });
}

/// The effects' side of the shell's GL context, made on first use (the context must be current).
pub fn gpu() -> Rc<Gpu> {
    GPU.with(|g| g.borrow_mut().get_or_insert_with(|| Rc::new(Gpu::new())).clone())
}

/// Queues an item's buffers for deletion at the next frame.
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
    /// Has its mip levels (ShaderEffectSource.mipmap), so smooth sampling reads between them.
    pub mipmaps: bool,
}

impl Drop for Texture {
    fn drop(&mut self) {
        let mut g = vec![Garbage::Texture(self.id)];
        g.extend(self.fbo.map(Garbage::Framebuffer));
        let _ = GPU.try_with(|gpu| {
            if let Some(gpu) = gpu.borrow().as_ref() {
                gpu.garbage.borrow_mut().extend(g);
            }
        });
    }
}

/// GL state the effects change, to hand back to FemtoVG as it was.
pub struct Saved {
    framebuffer: Option<glow::Framebuffer>,
    viewport: [i32; 4],
}

impl Gpu {
    fn new() -> Gpu {
        let egl = crate::platform::gl::egl().expect("the GL renderer");
        let gl = unsafe {
            glow::Context::from_loader_function_cstr(|name| {
                name.to_str().ok().and_then(|n| egl.api.get_proc_address(n)).map_or(std::ptr::null(), |f| f as *const std::ffi::c_void)
            })
        };
        unsafe {
            let sampler = |min: u32, mag: u32| {
                let s = gl.create_sampler().expect("sampler");
                gl.sampler_parameter_i32(s, glow::TEXTURE_MIN_FILTER, min as i32);
                gl.sampler_parameter_i32(s, glow::TEXTURE_MAG_FILTER, mag as i32);
                gl.sampler_parameter_i32(s, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
                gl.sampler_parameter_i32(s, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
                s
            };
            let (linear, nearest) = (sampler(glow::LINEAR, glow::LINEAR), sampler(glow::NEAREST, glow::NEAREST));
            let trilinear = sampler(glow::LINEAR_MIPMAP_LINEAR, glow::LINEAR);
            let blank = gl.create_texture().expect("texture");
            gl.bind_texture(glow::TEXTURE_2D, Some(blank));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                1,
                1,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&[0, 0, 0, 0])),
            );
            gl.bind_texture(glow::TEXTURE_2D, None);
            // Core in GL 4.5; glow doesn't wrap it.
            let texture_barrier =
                egl.api.get_proc_address("glTextureBarrier").map(|f| std::mem::transmute::<extern "system" fn(), unsafe extern "system" fn()>(f));
            Gpu { gl, programs: RefCell::new(HashMap::new()), garbage: RefCell::new(Vec::new()), linear, nearest, trilinear, blank, texture_barrier }
        }
    }

    /// Makes what was drawn into a texture readable by the next draw into that same texture.
    pub fn texture_barrier(&self) {
        if let Some(f) = self.texture_barrier {
            unsafe { f() }
        }
    }

    /// Builds the program of every ShaderItem made so far, so that no first frame waits on
    /// the driver compiling one (a third of a second after a driver update). The count built.
    pub fn prewarm(&self) -> usize {
        let wanted = WANTED.with(|w| w.borrow().clone());
        wanted.iter().filter(|(frag, vert)| self.program(frag, vert).is_some()).count()
    }

    /// Deletes the programs nothing holds but this cache, as a theme's once the shell wears
    /// another, and forgets what prewarm wanted. The count deleted.
    pub fn forget_unused(&self) -> usize {
        WANTED.with(|w| w.borrow_mut().clear());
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

    /// The program of a fragment and a vertex shader, built once; None if it doesn't build.
    pub fn program(&self, frag: &str, vert: &str) -> Option<Rc<Program>> {
        let key = (frag.to_string(), vert.to_string());
        if let Some(p) = self.programs.borrow().get(&key) {
            return p.clone();
        }
        let built = match unsafe { self.build(frag, vert) } {
            Ok(p) => Some(Rc::new(p)),
            Err(e) => {
                eprintln!("speshell: effect shader {frag} + {vert}: {e}");
                None
            }
        };
        self.programs.borrow_mut().insert(key, built.clone());
        built
    }

    unsafe fn build(&self, frag: &str, vert: &str) -> Result<Program, String> {
        let gl = &self.gl;
        let fs = crate::themes::fx::shader_source(frag).ok_or("no such shader")?;
        // Qt lets each stage declare its own view of the block at binding 0; GL links blocks
        // by name, so the vertex stage's gets a name of its own over the same buffer.
        let vs = crate::themes::fx::shader_source(vert).ok_or("no such vertex shader")?.replacen("uniform buf", "uniform buf_vertex", 1);
        unsafe {
            let program = gl.create_program()?;
            let mut shaders = Vec::new();
            for (kind, src) in [(glow::VERTEX_SHADER, vs.as_str()), (glow::FRAGMENT_SHADER, fs)] {
                let s = gl.create_shader(kind)?;
                gl.shader_source(s, src);
                gl.compile_shader(s);
                if !gl.get_shader_compile_status(s) {
                    let log = gl.get_shader_info_log(s);
                    gl.delete_shader(s);
                    gl.delete_program(program);
                    return Err(log);
                }
                gl.attach_shader(program, s);
                shaders.push(s);
            }
            gl.link_program(program);
            for s in shaders {
                gl.detach_shader(program, s);
                gl.delete_shader(s);
            }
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
                    glow::INT => Kind::I32,
                    glow::UNSIGNED_INT => Kind::U32,
                    glow::BOOL => Kind::Bool,
                    glow::FLOAT_VEC2 => Kind::Vec2,
                    glow::FLOAT_VEC3 => Kind::Vec3,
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
        unsafe {
            let id = self.gl.create_texture().expect("texture");
            self.gl.bind_texture(glow::TEXTURE_2D, Some(id));
            self.gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
            self.gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                width as i32,
                height as i32,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(pixels)),
            );
            self.gl.bind_texture(glow::TEXTURE_2D, None);
            Texture { id, fbo: None, width, height, mipmaps: false }
        }
    }

    pub fn write_texture(&self, tex: &Texture, pixels: &[u8]) {
        unsafe {
            self.gl.bind_texture(glow::TEXTURE_2D, Some(tex.id));
            self.gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
            self.gl.tex_sub_image_2d(
                glow::TEXTURE_2D,
                0,
                0,
                0,
                tex.width as i32,
                tex.height as i32,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(pixels)),
            );
            self.gl.bind_texture(glow::TEXTURE_2D, None);
        }
    }

    /// A texture items draw into (an effect's picture, or a layer later items sample):
    /// RGBA8, or RGBA16F for float tables.
    pub fn layer(&self, width: u32, height: u32, float: bool) -> Texture {
        let (internal, ty) = if float { (glow::RGBA16F, glow::HALF_FLOAT) } else { (glow::RGBA8, glow::UNSIGNED_BYTE) };
        self.layer_with(width, height, internal, ty)
    }

    /// An RGBA32F layer (ShaderEffectSource.RGBA32F), for tables holding screen-space
    /// coordinates or velocities that need full 32-bit float precision.
    pub fn layer_f32(&self, width: u32, height: u32) -> Texture {
        self.layer_with(width, height, glow::RGBA32F, glow::FLOAT)
    }

    fn layer_with(&self, width: u32, height: u32, internal: u32, ty: u32) -> Texture {
        unsafe {
            let gl = &self.gl;
            let id = gl.create_texture().expect("texture");
            gl.bind_texture(glow::TEXTURE_2D, Some(id));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                internal as i32,
                width.max(1) as i32,
                height.max(1) as i32,
                0,
                glow::RGBA,
                ty,
                glow::PixelUnpackData::Slice(None),
            );
            // Slint samples it with these, as no sampler object is bound then.
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
            gl.bind_texture(glow::TEXTURE_2D, None);
            let previous = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            let fbo = gl.create_framebuffer().expect("framebuffer");
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(id), 0);
            gl.bind_framebuffer(glow::FRAMEBUFFER, previous);
            Texture { id, fbo: Some(fbo), width: width.max(1), height: height.max(1), mipmaps: false }
        }
    }

    /// Makes (or remakes, after its picture changed) a texture's mip levels from its
    /// full-size picture, as Qt does for a ShaderEffectSource with `mipmap: true`.
    pub fn generate_mipmaps(&self, tex: &mut Texture) {
        unsafe {
            self.gl.bind_texture(glow::TEXTURE_2D, Some(tex.id));
            self.gl.generate_mipmap(glow::TEXTURE_2D);
            self.gl.bind_texture(glow::TEXTURE_2D, None);
        }
        tex.mipmaps = true;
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
        unsafe {
            let gl = &self.gl;
            gl.bind_framebuffer(glow::FRAMEBUFFER, s.framebuffer);
            gl.viewport(s.viewport[0], s.viewport[1], s.viewport[2], s.viewport[3]);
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
