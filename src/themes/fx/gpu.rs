//! The effects' GL objects: programs, textures, and the state every draw shares. Everything lives
//! on the shell's one GL context, which must be current when these are used.
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use glow::HasContext;

use crate::themes::fx::{Theme, shader::Source};

enum Garbage {
    Texture(glow::Texture),
    Framebuffer(glow::Framebuffer),
}

pub struct Gpu {
    pub gl: Rc<glow::Context>,
    /// By the shader's name; None for one that failed to build.
    programs: RefCell<HashMap<&'static str, Option<glow::Program>>>,
    garbage: RefCell<Vec<Garbage>>,
    linear: glow::Sampler,
    nearest: glow::Sampler,
    trilinear: glow::Sampler,
    /// No attributes: shaders work out their vertices.
    pub(super) vertices: glow::VertexArray,
    ring: RefCell<Ring>,
}

/// What draws read, written into mapped memory as they are made: a fraction of the cost of a
/// buffer upload each. The GPU reads it a few frames later, so a half is written again only
/// once the draws that read it are done.
struct Ring {
    buffer: glow::Buffer,
    memory: *mut u32,
    /// The half being written, and the words used of it.
    half: usize,
    used: usize,
    /// When each half was last left.
    left: [Option<glow::Fence>; 2],
}

impl Ring {
    const WORDS: usize = 1 << 18;
    /// 256 bytes, the coarsest offset a driver may ask of a binding.
    const ALIGN: usize = 64;

    fn new(gl: &glow::Context) -> Ring {
        let access = glow::MAP_WRITE_BIT | glow::MAP_PERSISTENT_BIT | glow::MAP_COHERENT_BIT;
        let bytes = (Self::WORDS * 4) as i32;
        unsafe {
            let buffer = gl.create_buffer().expect("buffer");
            gl.bind_buffer(glow::UNIFORM_BUFFER, Some(buffer));
            gl.buffer_storage(glow::UNIFORM_BUFFER, bytes, None, access);
            let memory = gl.map_buffer_range(glow::UNIFORM_BUFFER, 0, bytes, access).cast::<u32>();
            assert!(!memory.is_null(), "a mapped buffer");
            Ring { buffer, memory, half: 0, used: 0, left: [None, None] }
        }
    }

    fn send(&mut self, gl: &glow::Context, target: u32, index: u32, words: &[u32]) {
        const HALF: usize = Ring::WORDS / 2;
        assert!(words.len() <= HALF, "more than an effect draws");
        if self.used + words.len() > HALF {
            let next = 1 - self.half;
            unsafe {
                self.left[self.half] = gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0).ok();
                if let Some(fence) = self.left[next].take() {
                    gl.client_wait_sync(fence, glow::SYNC_FLUSH_COMMANDS_BIT, 1_000_000_000);
                    gl.delete_sync(fence);
                }
            }
            (self.half, self.used) = (next, 0);
        }
        let at = self.half * HALF + self.used;
        // SAFETY: the words fit in a half the GPU is done with, mapped as long as the buffer is.
        unsafe {
            std::ptr::copy_nonoverlapping(words.as_ptr(), self.memory.add(at), words.len());
            gl.bind_buffer_range(target, index, Some(self.buffer), (at * 4) as i32, (words.len() * 4) as i32);
        }
        self.used = (self.used + words.len()).next_multiple_of(Self::ALIGN);
    }
}

thread_local! {
    static GPU: RefCell<Option<Rc<Gpu>>> = const { RefCell::new(None) };
}

/// The effects' side of the shell's GL context, made on first use (the context must be current).
pub fn gpu() -> Rc<Gpu> {
    GPU.with(|g| g.borrow_mut().get_or_insert_with(|| Rc::new(Gpu::new())).clone())
}

/// A texture, and the framebuffer that draws into it when it is a layer.
pub struct Texture {
    id: glow::Texture,
    fbo: Option<glow::Framebuffer>,
    pub width: u32,
    pub height: u32,
    mipmaps: Cell<bool>,
}

/// A texture as a shader samples it.
#[derive(Clone, Copy)]
pub struct Sampler {
    pub(super) texture: glow::Texture,
    pub(super) filter: Filter,
}

#[derive(Clone, Copy)]
pub enum Filter {
    Nearest,
    Linear,
    Trilinear,
}

impl Texture {
    pub(super) fn surface(&self) -> Surface {
        Surface { framebuffer: self.fbo, viewport: [0, 0, self.width as i32, self.height as i32] }
    }

    pub fn smooth(&self) -> Sampler {
        Sampler { texture: self.id, filter: if self.mipmaps.get() { Filter::Trilinear } else { Filter::Linear } }
    }

    pub fn nearest(&self) -> Sampler {
        Sampler { texture: self.id, filter: Filter::Nearest }
    }

    /// The texture as a Slint image, top row first, which Slint takes in straight alpha.
    /// Whoever holds the texture keeps it until every window showing the image has let it go.
    pub fn image(&self) -> slint::Image {
        // SAFETY: the texture is the shell's context's, which Slint draws with.
        unsafe { slint::BorrowedOpenGLTextureBuilder::new_gl_2d_rgba_texture(self.id.0, (self.width, self.height).into()) }
            .origin(slint::BorrowedOpenGLTextureOrigin::TopLeft)
            .build()
    }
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

/// A framebuffer and the part of it drawn in.
#[derive(Clone, Copy)]
pub struct Surface {
    framebuffer: Option<glow::Framebuffer>,
    viewport: [i32; 4],
}

impl Surface {
    /// A window's own framebuffer, `size` px.
    pub(super) fn window((w, h): (u32, u32)) -> Surface {
        Surface { framebuffer: None, viewport: [0, 0, w as i32, h as i32] }
    }

    /// The size of the window being drawn; None for a snapshot of one.
    pub(super) fn window_size(&self) -> Option<(u32, u32)> {
        self.framebuffer.is_none().then_some((self.viewport[2] as u32, self.viewport[3] as u32))
    }

    pub(super) fn bind(&self, gl: &glow::Context) {
        let [x, y, w, h] = self.viewport;
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, self.framebuffer);
            gl.viewport(x, y, w, h);
        }
    }
}

impl Gpu {
    fn new() -> Gpu {
        let gl = crate::platform::gl::egl().expect("the GL renderer").gl.clone();
        let sampler = |min: u32, mag: u32| unsafe {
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
        Gpu {
            programs: RefCell::default(),
            garbage: RefCell::default(),
            linear: sampler(glow::LINEAR, glow::LINEAR),
            nearest: sampler(glow::NEAREST, glow::NEAREST),
            trilinear: sampler(glow::LINEAR_MIPMAP_LINEAR, glow::LINEAR),
            vertices: unsafe { gl.create_vertex_array().expect("vertex array") },
            ring: RefCell::new(Ring::new(&gl)),
            gl,
        }
    }

    /// Compiles a theme's shaders ahead of their first use.
    pub fn prewarm(&self, theme: Theme) {
        theme.shaders().for_each(|s| _ = self.program(s));
    }

    /// Deletes every program but those of the theme `worn` and the clock faces, which the launcher
    /// samples. All themes' together take 200 MB with radeonsi.
    pub fn forget_others(&self, worn: Option<Theme>) {
        let clocks = Theme::ALL.iter().map(|t| t.clock());
        let kept: Vec<&Source> = worn.into_iter().flat_map(Theme::shaders).chain(clocks).collect();
        self.programs.borrow_mut().retain(|name, program| {
            let kept = kept.iter().any(|s| s.name == *name);
            if let Some(p) = program.filter(|_| !kept) {
                unsafe { self.gl.delete_program(p) };
            }
            kept
        });
        self.collect();
    }

    /// The shader's program, built once; None if it does not build.
    pub fn program(&self, source: &'static Source) -> Option<glow::Program> {
        *self.programs.borrow_mut().entry(source.name).or_insert_with(|| {
            let report = |e: &String| eprintln!("speshell: effect shader {}: {e}\nfiles: {}", source.name, source.legend());
            self.build(source).inspect_err(report).ok()
        })
    }

    fn build(&self, source: &Source) -> Result<glow::Program, String> {
        self.link(&source.glsl("VERTEX"), &source.glsl("FRAGMENT"))
    }

    pub(super) fn link(&self, vertex: &str, fragment: &str) -> Result<glow::Program, String> {
        let gl = &self.gl;
        unsafe {
            let program = gl.create_program()?;
            let mut log = String::new();
            for (stage, text) in [(glow::VERTEX_SHADER, vertex), (glow::FRAGMENT_SHADER, fragment)] {
                let shader = gl.create_shader(stage)?;
                gl.shader_source(shader, text);
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    log += &gl.get_shader_info_log(shader);
                }
                gl.attach_shader(program, shader);
                // Goes once the program does.
                gl.delete_shader(shader);
            }
            if log.is_empty() {
                gl.link_program(program);
                if gl.get_program_link_status(program) {
                    return Ok(program);
                }
                log = gl.get_program_info_log(program);
            }
            gl.delete_program(program);
            Err(log)
        }
    }

    pub(super) fn sampler(&self, filter: Filter) -> glow::Sampler {
        match filter {
            Filter::Nearest => self.nearest,
            Filter::Linear => self.linear,
            Filter::Trilinear => self.trilinear,
        }
    }

    /// Binds `words` where shaders read them: `target`'s binding `index`.
    pub(super) fn send(&self, target: u32, index: u32, words: &[u32]) {
        self.ring.borrow_mut().send(&self.gl, target, index, words);
    }

    /// Deletes what effects dropped since the last frame.
    pub fn collect(&self) {
        for g in self.garbage.borrow_mut().drain(..) {
            unsafe {
                match g {
                    Garbage::Texture(t) => self.gl.delete_texture(t),
                    Garbage::Framebuffer(f) => self.gl.delete_framebuffer(f),
                }
            }
        }
    }

    /// A texture of premultiplied RGBA8 rows, top row first.
    pub fn texture_rgba(&self, pixels: &[u8], width: u32, height: u32) -> Texture {
        self.texture(width, height, glow::RGBA8, glow::UNSIGNED_BYTE, Some(pixels))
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
    #[cfg(feature = "paint")]
    pub fn read_rgba(&self, target: &Texture, out: &mut [u8]) {
        let saved = self.save();
        unsafe {
            target.surface().bind(&self.gl);
            self.gl.pixel_store_i32(glow::PACK_ALIGNMENT, 4);
            self.gl.read_pixels(0, 0, target.width as i32, target.height as i32, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(out)));
        }
        self.restore(saved);
    }

    /// A texture to draw into: RGBA8, or RGBA16F for float tables and HDR straight-alpha.
    pub fn layer(&self, width: u32, height: u32, float: bool) -> Texture {
        let (internal, ty) = if float { (glow::RGBA16F, glow::HALF_FLOAT) } else { (glow::RGBA8, glow::UNSIGNED_BYTE) };
        self.framed(self.texture(width.max(1), height.max(1), internal, ty, None))
    }

    /// An RGBA32F layer for tables holding screen-space coordinates or velocities.
    pub fn layer_f32(&self, width: u32, height: u32) -> Texture {
        self.framed(self.texture(width.max(1), height.max(1), glow::RGBA32F, glow::FLOAT, None))
    }

    fn texture(&self, width: u32, height: u32, internal: u32, ty: u32, pixels: Option<&[u8]>) -> Texture {
        let (gl, data) = (&self.gl, glow::PixelUnpackData::Slice(pixels));
        unsafe {
            let id = gl.create_texture().expect("texture");
            gl.bind_texture(glow::TEXTURE_2D, Some(id));
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
            gl.tex_image_2d(glow::TEXTURE_2D, 0, internal as i32, width as i32, height as i32, 0, glow::RGBA, ty, data);
            // For Slint, which samples it without a sampler object.
            for (p, v) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, p, v as i32);
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            Texture { id, fbo: None, width, height, mipmaps: Cell::new(false) }
        }
    }

    fn framed(&self, mut texture: Texture) -> Texture {
        let gl = &self.gl;
        unsafe {
            let previous = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            let fbo = gl.create_framebuffer().expect("framebuffer");
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(texture.id), 0);
            gl.bind_framebuffer(glow::FRAMEBUFFER, previous);
            texture.fbo = Some(fbo);
        }
        texture
    }

    pub fn generate_mipmaps(&self, tex: &Texture) {
        if tex.mipmaps.replace(true) {
            return;
        }
        unsafe {
            self.gl.bind_texture(glow::TEXTURE_2D, Some(tex.id));
            self.gl.generate_mipmap(glow::TEXTURE_2D);
            self.gl.bind_texture(glow::TEXTURE_2D, None);
        }
    }

    /// Copies one surface to another of its size.
    pub(super) fn copy(&self, from: Surface, to: Surface) {
        let [x, y, w, h] = from.viewport;
        unsafe {
            self.gl.disable(glow::SCISSOR_TEST);
            self.gl.blit_named_framebuffer(from.framebuffer, to.framebuffer, x, y, w, h, x, y, w, h, glow::COLOR_BUFFER_BIT, glow::NEAREST);
        }
    }

    /// Where FemtoVG is drawing, to hand back to it with `restore`.
    pub fn save(&self) -> Surface {
        unsafe {
            let framebuffer = self.gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            let mut viewport = [0; 4];
            self.gl.get_parameter_i32_slice(glow::VIEWPORT, &mut viewport);
            Surface { framebuffer, viewport }
        }
    }

    /// Hands the context back to FemtoVG, which sets the rest of its state each frame.
    pub fn restore(&self, surface: Surface) {
        let gl = &self.gl;
        surface.bind(gl);
        unsafe {
            gl.use_program(None);
            gl.bind_vertex_array(None);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            gl.bind_buffer_base(glow::UNIFORM_BUFFER, 0, None);
            gl.bind_buffer_base(glow::UNIFORM_BUFFER, 1, None);
            for unit in 0..8 {
                gl.bind_sampler(unit, None);
            }
            gl.active_texture(glow::TEXTURE0);
            gl.enable(glow::BLEND);
        }
    }
}
