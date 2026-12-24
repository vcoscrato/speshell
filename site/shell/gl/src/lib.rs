//! What the theme engine finds as `glow`: OpenGL 4.4 as it uses it, on WebGL 2. Buffers it keeps mapped are kept
//! here and sent as they are bound; a storage buffer, which WebGL lacks, is a uniform buffer that holds so many
//! draws at a time; and shaders are rewritten for GLSL ES.
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
};

use webgl::HasContext as _;
pub use webgl::{
    ARRAY_BUFFER, BACK, BLEND, CLAMP_TO_EDGE, COLOR_ATTACHMENT0, COLOR_BUFFER_BIT, CULL_FACE, DEPTH_TEST, DRAW_FRAMEBUFFER_BINDING, FLOAT, FRAGMENT_SHADER,
    FRAMEBUFFER, HALF_FLOAT, LINEAR, LINEAR_MIPMAP_LINEAR, MAP_COHERENT_BIT, MAP_PERSISTENT_BIT, MAP_WRITE_BIT, NEAREST, ONE, ONE_MINUS_SRC_ALPHA,
    PACK_ALIGNMENT, READ_FRAMEBUFFER_BINDING, RENDERER, RGBA, RGBA8, RGBA16F, RGBA32F, SCISSOR_TEST, SHADER_STORAGE_BUFFER, STENCIL_TEST,
    SYNC_FLUSH_COMMANDS_BIT, SYNC_GPU_COMMANDS_COMPLETE, TEXTURE_2D, TEXTURE_MAG_FILTER, TEXTURE_MIN_FILTER, TEXTURE_WRAP_S, TEXTURE_WRAP_T, TEXTURE0,
    TRIANGLE_STRIP, UNIFORM_BUFFER, UNPACK_ALIGNMENT, UNSIGNED_BYTE, VERSION, VERTEX_SHADER, VIEWPORT,
};
pub use webgl::{PixelPackData, PixelUnpackData, Program, Sampler, Shader, Texture, VertexArray};

/// How many draws of a kind go in one call: what fits the 16 KB a uniform block may always have.
const MANY: usize = 48;
/// The uniform buffers taken in turn, so that none is written while the GPU still reads it.
const BUFFERS: usize = 32;
const BUFFER_BYTES: i32 = 16384;

pub trait HasContext {}
impl HasContext for Context {}

#[derive(Clone, Copy)]
pub struct Buffer;
#[derive(Clone, Copy)]
pub struct Fence;
pub struct NativeUniformLocation(pub u32);

/// One made here, or one of Slint's, which draws on the same canvas.
#[derive(Clone, Copy, PartialEq)]
pub enum Framebuffer {
    Ours(webgl::Framebuffer),
    Theirs(usize),
}

struct Linked {
    view: Option<webgl::UniformLocation>,
    straight: Option<webgl::UniformLocation>,
}

pub struct Context {
    gl: webgl::Context,
    raw: web_sys::WebGl2RenderingContext,
    /// The framebuffers handed out, for `Framebuffer::Theirs`.
    theirs: RefCell<Vec<web_sys::WebGlFramebuffer>>,
    /// The mapped buffer.
    memory: RefCell<Vec<u32>>,
    buffers: Vec<webgl::Buffer>,
    turn: Cell<usize>,
    linked: RefCell<HashMap<Program, Linked>>,
    current: Cell<Option<Program>>,
    /// The names of the samplers a shader declares, and a program's shaders do, in order.
    declared: RefCell<HashMap<Shader, Vec<String>>>,
    samplers: RefCell<HashMap<Program, Vec<String>>>,
    /// Where in memory the draws of the next call are, while they are many.
    many: Cell<Option<(usize, usize)>>,
}

impl Context {
    pub fn new(context: web_sys::WebGl2RenderingContext) -> Context {
        // Float tables: most of the effects' layers.
        let _ = context.get_extension("EXT_color_buffer_float");
        let _ = context.get_extension("EXT_float_blend");
        let _ = context.get_extension("OES_texture_float_linear");
        let gl = webgl::Context::from_webgl2_context(context.clone());
        let buffer = |_| unsafe {
            let b = gl.create_buffer().expect("buffer");
            gl.bind_buffer(UNIFORM_BUFFER, Some(b));
            gl.buffer_data_size(UNIFORM_BUFFER, BUFFER_BYTES, webgl::DYNAMIC_DRAW);
            b
        };
        let buffers: Vec<_> = (0..BUFFERS).map(buffer).collect();
        // WebGL draws nothing with a block that has no buffer, whether the draw reads it or not.
        (0..3).for_each(|block| unsafe { gl.bind_buffer_base(UNIFORM_BUFFER, block, Some(buffers[0])) });
        Context {
            gl,
            raw: context,
            theirs: RefCell::default(),
            memory: RefCell::default(),
            buffers,
            turn: Cell::new(0),
            linked: RefCell::default(),
            current: Cell::new(None),
            declared: RefCell::default(),
            samplers: RefCell::default(),
            many: Cell::new(None),
        }
    }

    /// The browser's own handle, for Slint.
    pub fn handle(&self, texture: Texture) -> web_sys::WebGlTexture {
        self.gl.as_web_gl_texture(texture).expect("a texture")
    }

    fn send(&self, index: u32, words: &[u32]) {
        let turn = (self.turn.get() + 1) % BUFFERS;
        self.turn.set(turn);
        // SAFETY: any four bytes are a word.
        let bytes = unsafe { std::slice::from_raw_parts(words.as_ptr().cast::<u8>(), words.len() * 4) };
        unsafe {
            self.gl.bind_buffer_base(UNIFORM_BUFFER, index, Some(self.buffers[turn]));
            self.gl.buffer_sub_data_u8_slice(UNIFORM_BUFFER, 0, bytes);
        }
    }
}

/// GLSL 4.40 as shader.rs puts it together, for WebGL: bindings are set from outside, a global can't start from
/// an input, and each stage says how precise its numbers are.
fn translate(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 512);
    for line in text.lines() {
        if line.starts_with("#version") {
            out += "#version 300 es\nprecision highp float;\nprecision highp int;\nprecision highp sampler2D;\n";
            continue;
        }
        let mut line = line.replace(
            "layout(std430, binding = 0) readonly buffer Draws { Draw draws[]; };",
            &format!("layout(std140) uniform Many {{ Draw draws[{MANY}]; }};"),
        );
        for binding in [
            "layout(location = 0) uniform",
            "layout(location = 1) uniform",
            "layout(binding = 0) uniform",
            "layout(binding = 1) uniform",
            "layout(binding = 2) uniform",
            "layout(binding = 3) uniform",
            "layout(binding = 4) uniform",
            "layout(binding = 5) uniform",
        ] {
            line = line.replace(binding, "uniform");
        }
        line = line.replace("layout(std140, binding = 0)", "layout(std140)").replace("layout(std140, binding = 1)", "layout(std140)");
        if let Some(at) = line.find("//") {
            line.truncate(at);
        }
        if line.starts_with("vec2 local =") {
            line = "vec2 local;".into();
        } else if line.starts_with("vec2 pos =") {
            line = "vec2 pos;".into();
        } else if line.contains("vec4 c = draw() * u.opacity;") {
            line = "    local = (uv - 0.5) * u.rect.zw;\n    pos = u.rect.xy + uv * u.rect.zw;\n    vec4 c = draw() * u.opacity;".into();
        }
        out += &line;
        out.push('\n');
    }
    out
}

#[allow(clippy::missing_safety_doc)]
impl Context {
    pub unsafe fn create_buffer(&self) -> Result<Buffer, String> {
        Ok(Buffer)
    }

    pub unsafe fn bind_buffer(&self, target: u32, buffer: Option<Buffer>) {
        if buffer.is_none() {
            unsafe { self.gl.bind_buffer(target, None) };
        }
    }

    pub unsafe fn buffer_storage(&self, _: u32, bytes: i32, _: Option<&[u8]>, _: u32) {
        *self.memory.borrow_mut() = vec![0; bytes as usize / 4];
    }

    pub unsafe fn map_buffer_range(&self, _: u32, _: i32, _: i32, _: u32) -> *mut u8 {
        self.memory.borrow_mut().as_mut_ptr().cast()
    }

    pub unsafe fn bind_buffer_range(&self, target: u32, index: u32, _: Option<Buffer>, offset: i32, bytes: i32) {
        let (from, words) = (offset as usize / 4, bytes as usize / 4);
        if target == SHADER_STORAGE_BUFFER {
            self.many.set(Some((from, words)));
        } else {
            self.send(index, &self.memory.borrow()[from..from + words]);
        }
    }

    /// Those bound stay: nothing else here has uniform buffers.
    pub unsafe fn bind_buffer_base(&self, _: u32, _: u32, _: Option<Buffer>) {}

    pub unsafe fn fence_sync(&self, _: u32, _: u32) -> Result<Fence, String> {
        Ok(Fence)
    }

    pub unsafe fn client_wait_sync(&self, _: Fence, _: u32, _: i32) -> u32 {
        0
    }

    pub unsafe fn delete_sync(&self, _: Fence) {}

    pub unsafe fn shader_source(&self, shader: Shader, text: &str) {
        let text = translate(text);
        let names = text.lines().filter_map(|l| l.strip_prefix("uniform sampler2D ")).map(|l| l.trim_end_matches([';', ' ']).to_string());
        self.declared.borrow_mut().insert(shader, names.collect());
        unsafe { self.gl.shader_source(shader, &text) };
    }

    pub unsafe fn link_program(&self, program: Program) {
        unsafe {
            self.gl.link_program(program);
            if !self.gl.get_program_link_status(program) {
                return;
            }
            for (block, index) in [("Scene", 0), ("Draws", 1), ("Many", 2)] {
                if let Some(at) = self.gl.get_uniform_block_index(program, block) {
                    self.gl.uniform_block_binding(program, at, index);
                }
            }
            let at = |name| self.gl.get_uniform_location(program, name);
            self.linked.borrow_mut().insert(program, Linked { view: at("view"), straight: at("straight") });
            // The samplers take their units in the order shader.rs declares them.
            self.gl.use_program(Some(program));
            let samplers = self.samplers.borrow_mut().remove(&program).unwrap_or_default();
            for (unit, name) in samplers.iter().enumerate() {
                self.gl.uniform_1_i32(at(name).as_ref(), unit as i32);
            }
            self.gl.use_program(self.current.get());
        }
    }

    pub unsafe fn delete_program(&self, program: Program) {
        self.linked.borrow_mut().remove(&program);
        unsafe { self.gl.delete_program(program) };
    }

    pub unsafe fn use_program(&self, program: Option<Program>) {
        self.current.set(program);
        unsafe { self.gl.use_program(program) };
    }

    fn uniform(&self, at: &NativeUniformLocation, set: impl FnOnce(&webgl::UniformLocation)) {
        let linked = self.linked.borrow();
        let Some(program) = self.current.get().and_then(|p| linked.get(&p)) else { return };
        if let Some(at) = if at.0 == 0 { &program.view } else { &program.straight } {
            set(at);
        }
    }

    pub unsafe fn uniform_4_f32_slice(&self, at: Option<&NativeUniformLocation>, v: &[f32]) {
        self.uniform(at.expect("a location"), |at| unsafe { self.gl.uniform_4_f32_slice(Some(at), v) });
    }

    pub unsafe fn uniform_1_i32(&self, at: Option<&NativeUniformLocation>, v: i32) {
        self.uniform(at.expect("a location"), |at| unsafe { self.gl.uniform_1_i32(Some(at), v) });
    }

    pub unsafe fn draw_arrays_instanced(&self, mode: u32, first: i32, vertices: i32, count: i32) {
        let Some((from, words)) = self.many.take() else {
            unsafe { self.gl.draw_arrays_instanced(mode, first, vertices, count) };
            return;
        };
        let each = words / count as usize;
        for start in (0..count as usize).step_by(MANY) {
            let some = MANY.min(count as usize - start);
            self.send(2, &self.memory.borrow()[from + start * each..from + (start + some) * each]);
            unsafe { self.gl.draw_arrays_instanced(mode, first, vertices, some as i32) };
        }
    }

    pub unsafe fn create_framebuffer(&self) -> Result<Framebuffer, String> {
        unsafe { self.gl.create_framebuffer() }.map(Framebuffer::Ours)
    }

    pub unsafe fn delete_framebuffer(&self, framebuffer: Framebuffer) {
        if let Framebuffer::Ours(framebuffer) = framebuffer {
            unsafe { self.gl.delete_framebuffer(framebuffer) };
        }
    }

    pub unsafe fn bind_framebuffer(&self, target: u32, framebuffer: Option<Framebuffer>) {
        match framebuffer {
            Some(Framebuffer::Theirs(n)) => self.raw.bind_framebuffer(target, self.theirs.borrow().get(n)),
            Some(Framebuffer::Ours(framebuffer)) => unsafe { self.gl.bind_framebuffer(target, Some(framebuffer)) },
            None => unsafe { self.gl.bind_framebuffer(target, None) },
        }
    }

    /// The one bound, to bind again after.
    pub unsafe fn get_parameter_framebuffer(&self, what: u32) -> Option<Framebuffer> {
        let bound = self.raw.get_parameter(what).ok().filter(|b| !b.is_null())?;
        let mut theirs = self.theirs.borrow_mut();
        let known = theirs.iter().position(|f| AsRef::<web_sys::wasm_bindgen::JsValue>::as_ref(f) == &bound);
        Some(Framebuffer::Theirs(known.unwrap_or_else(|| {
            // Those deleted since make room.
            let free = theirs.iter().position(|f| !self.raw.is_framebuffer(Some(f)));
            let n = free.unwrap_or(theirs.len());
            let bound = web_sys::wasm_bindgen::JsCast::unchecked_into(bound);
            if n == theirs.len() {
                theirs.push(bound)
            } else {
                theirs[n] = bound
            }
            n
        })))
    }

    pub unsafe fn blit_named_framebuffer(
        &self,
        from: Option<Framebuffer>,
        to: Option<Framebuffer>,
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
        u0: i32,
        v0: i32,
        u1: i32,
        v1: i32,
        mask: u32,
        filter: u32,
    ) {
        unsafe {
            let (read, draw) = (self.get_parameter_framebuffer(READ_FRAMEBUFFER_BINDING), self.get_parameter_framebuffer(DRAW_FRAMEBUFFER_BINDING));
            self.bind_framebuffer(webgl::READ_FRAMEBUFFER, from);
            self.bind_framebuffer(webgl::DRAW_FRAMEBUFFER, to);
            self.gl.blit_framebuffer(x0, y0, x1, y1, u0, v0, u1, v1, mask, filter);
            self.bind_framebuffer(webgl::READ_FRAMEBUFFER, read);
            self.bind_framebuffer(webgl::DRAW_FRAMEBUFFER, draw);
        }
    }

    pub unsafe fn get_parameter_i32_slice(&self, what: u32, out: &mut [i32]) {
        unsafe { self.gl.get_parameter_i32_slice(what, out) };
    }

    pub unsafe fn attach_shader(&self, program: Program, shader: Shader) {
        // Both stages declare the same ones.
        self.samplers.borrow_mut().insert(program, self.declared.borrow_mut().remove(&shader).unwrap_or_default());
        unsafe { self.gl.attach_shader(program, shader) };
    }
}

/// What WebGL has as it is.
macro_rules! same {
    ($($name:ident($($arg:ident: $ty:ty),*) $(-> $out:ty)?;)+) => {
        #[allow(clippy::missing_safety_doc, clippy::too_many_arguments)]
        impl Context {
            $(pub unsafe fn $name(&self, $($arg: $ty),*) $(-> $out)? {
                unsafe { self.gl.$name($($arg),*) }
            })+
        }
    };
}

same! {
    active_texture(unit: u32);
    bind_sampler(unit: u32, sampler: Option<Sampler>);
    bind_texture(target: u32, texture: Option<Texture>);
    bind_vertex_array(vertices: Option<VertexArray>);
    blend_func(from: u32, to: u32);
    clear(mask: u32);
    clear_color(r: f32, g: f32, b: f32, a: f32);
    compile_shader(shader: Shader);
    create_program() -> Result<Program, String>;
    create_sampler() -> Result<Sampler, String>;
    create_shader(kind: u32) -> Result<Shader, String>;
    create_texture() -> Result<Texture, String>;
    create_vertex_array() -> Result<VertexArray, String>;
    delete_shader(shader: Shader);
    delete_texture(texture: Texture);
    disable(what: u32);
    enable(what: u32);
    framebuffer_texture_2d(target: u32, attachment: u32, kind: u32, texture: Option<Texture>, level: i32);
    generate_mipmap(target: u32);
    get_parameter_string(what: u32) -> String;
    get_program_info_log(program: Program) -> String;
    get_program_link_status(program: Program) -> bool;
    get_shader_compile_status(shader: Shader) -> bool;
    get_shader_info_log(shader: Shader) -> String;
    pixel_store_i32(what: u32, value: i32);
    read_pixels(x: i32, y: i32, w: i32, h: i32, format: u32, kind: u32, out: PixelPackData);
    sampler_parameter_i32(sampler: Sampler, what: u32, value: i32);
    tex_image_2d(target: u32, level: i32, internal: i32, w: i32, h: i32, border: i32, format: u32, kind: u32, pixels: PixelUnpackData);
    tex_parameter_i32(target: u32, what: u32, value: i32);
    tex_sub_image_2d(target: u32, level: i32, x: i32, y: i32, w: i32, h: i32, format: u32, kind: u32, pixels: PixelUnpackData);
    viewport(x: i32, y: i32, w: i32, h: i32);
}
