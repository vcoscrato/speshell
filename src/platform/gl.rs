//! Drawing Slint windows with OpenGL through EGL: one context shared by every window, a
//! wl_egl_window per layer surface. It is the default; SPESHELL_RENDERER=software draws on
//! the CPU instead, as the shell does when EGL can't start. EGL is loaded only for GL, so
//! the CPU path never maps a driver.

use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    num::NonZeroU32,
    os::fd::{FromRawFd, OwnedFd},
    rc::Rc,
};

use glow::HasContext;
use khronos_egl as egl;

pub struct Egl {
    pub api: egl::DynamicInstance<egl::EGL1_4>,
    pub display: egl::Display,
    pub config: egl::Config,
    pub context: egl::Context,
    pub gl: Rc<glow::Context>,
    /// The surface the context is current with, `Some(None)` for none; `None` when unknown,
    /// after a failed switch. Only this module makes the context current, so it stays true.
    bound: Cell<Option<Option<egl::Surface>>>,
    /// Whether the bound window's back buffer still has to be selected for drawing.
    back_pending: Cell<bool>,
}

impl Egl {
    /// Makes the context current with `surface`, or with none, unless it already is.
    fn bind(&self, surface: Option<egl::Surface>) -> Result<(), egl::Error> {
        if self.bound.get() == Some(surface) {
            return Ok(());
        }
        if let Err(e) = self.api.make_current(self.display, surface, surface, Some(self.context)) {
            self.bound.set(None);
            return Err(e);
        }
        self.bound.set(Some(surface));
        // A desktop GL context first made current without a surface can keep GL_NONE for
        // both buffers on NVIDIA, even after binding a window.
        self.back_pending.set(surface.is_some() && !self.gl.version().is_embedded);
        Ok(())
    }

    /// Selects the bound window's back buffer, once, when the default framebuffer is bound:
    /// a snapshot's offscreen framebuffer must stay bound for overlays drawn there, and
    /// selecting BACK on it would be an error.
    fn select_back(&self) {
        if !self.back_pending.get() {
            return;
        }
        let gl = &self.gl;
        // SAFETY: the context is current with a window surface (`bind` set `back_pending`).
        unsafe {
            let draw = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            let read = gl.get_parameter_framebuffer(glow::READ_FRAMEBUFFER_BINDING);
            if draw.is_none() && read.is_none() {
                gl.draw_buffer(glow::BACK);
                gl.read_buffer(glow::BACK);
                self.back_pending.set(false);
            }
        }
    }
}

thread_local! {
    static EGL: RefCell<Option<Rc<Egl>>> = const { RefCell::new(None) };
}

/// Whether to try GL: unless SPESHELL_RENDERER=software asks for the CPU.
pub fn wanted() -> bool {
    std::env::var("SPESHELL_RENDERER").as_deref() != Ok("software")
}

/// Whether windows draw with GL: EGL started.
pub fn enabled() -> bool {
    EGL.with(|e| e.borrow().is_some())
}

/// Desktop GL, which the themes' effect shaders are written for, unless SPESHELL_GL=es.
pub fn desktop() -> bool {
    std::env::var("SPESHELL_GL").as_deref() != Ok("es")
}

/// Points glvnd at the driver of the GPU the compositor draws with (linux-dmabuf's main
/// device), unless the user chose one, so the shell loads only that vendor's EGL: on a
/// hybrid laptop composited on the iGPU, NVIDIA's library stays unloaded and its GPU asleep.
pub fn pick_vendor(conn: &wayland_client::Connection, globals: &wayland_client::globals::GlobalList) {
    use wayland_client::{Dispatch, QueueHandle};
    use wayland_protocols::wp::linux_dmabuf::zv1::client::{
        zwp_linux_dmabuf_feedback_v1::{self, ZwpLinuxDmabufFeedbackV1},
        zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
    };
    #[derive(Default)]
    struct Probe {
        device: Option<u64>,
        done: bool,
    }
    impl Dispatch<ZwpLinuxDmabufV1, ()> for Probe {
        fn event(
            _: &mut Self,
            _: &ZwpLinuxDmabufV1,
            _: <ZwpLinuxDmabufV1 as wayland_client::Proxy>::Event,
            _: &(),
            _: &wayland_client::Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    impl Dispatch<ZwpLinuxDmabufFeedbackV1, ()> for Probe {
        fn event(
            state: &mut Self,
            _: &ZwpLinuxDmabufFeedbackV1,
            event: zwp_linux_dmabuf_feedback_v1::Event,
            _: &(),
            _: &wayland_client::Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                zwp_linux_dmabuf_feedback_v1::Event::MainDevice { device } => {
                    state.device = device.get(..8).and_then(|b| b.try_into().ok()).map(u64::from_ne_bytes);
                }
                zwp_linux_dmabuf_feedback_v1::Event::Done => state.done = true,
                _ => {}
            }
        }
    }
    if std::env::var_os("__EGL_VENDOR_LIBRARY_FILENAMES").is_some() {
        return;
    }
    let mut queue = conn.new_event_queue::<Probe>();
    let qh = queue.handle();
    let Ok(dmabuf) = globals.bind::<ZwpLinuxDmabufV1, Probe, ()>(&qh, 4..=5, ()) else { return };
    let feedback = dmabuf.get_default_feedback(&qh, ());
    let mut probe = Probe::default();
    while !probe.done {
        if queue.blocking_dispatch(&mut probe).is_err() {
            break;
        }
    }
    feedback.destroy();
    dmabuf.destroy();
    let Some(dev) = probe.device else { return };
    let vendor = std::fs::read_to_string(format!("/sys/dev/char/{}:{}/device/vendor", libc::major(dev), libc::minor(dev))).unwrap_or_default();
    let json = if vendor.trim() == "0x10de" { "10_nvidia.json" } else { "50_mesa.json" };
    let path = format!("/usr/share/glvnd/egl_vendor.d/{json}");
    if std::path::Path::new(&path).exists() {
        eprintln!("speshell: the compositor draws on GPU {}; EGL from {json}", vendor.trim());
        // SAFETY: at startup, before libEGL loads and before any thread reads the environment.
        unsafe { std::env::set_var("__EGL_VENDOR_LIBRARY_FILENAMES", path) };
    }
}

/// Starts EGL on the Wayland display, once; until it has, windows draw on the CPU.
pub fn init(wl_display: *mut c_void) -> Result<(), String> {
    let api = unsafe { egl::DynamicInstance::<egl::EGL1_4>::load_required() }.map_err(|e| format!("libEGL: {e}"))?;
    let display = unsafe { api.get_display(wl_display as egl::NativeDisplayType) }.ok_or("no EGL display")?;
    api.initialize(display).map_err(|e| format!("initialize: {e}"))?;
    let res = (|| {
        let desktop = desktop();
        api.bind_api(if desktop { egl::OPENGL_API } else { egl::OPENGL_ES_API }).map_err(|e| format!("bind API: {e}"))?;
        let attrs = [
            egl::SURFACE_TYPE,
            egl::WINDOW_BIT,
            egl::RENDERABLE_TYPE,
            if desktop { egl::OPENGL_BIT } else { egl::OPENGL_ES3_BIT },
            egl::RED_SIZE,
            8,
            egl::GREEN_SIZE,
            8,
            egl::BLUE_SIZE,
            8,
            egl::ALPHA_SIZE,
            8,
            egl::STENCIL_SIZE,
            8,
            egl::NONE,
        ];
        let config = api.choose_first_config(display, &attrs).ok().flatten().ok_or("no EGL config")?;
        const CONTEXT_MINOR_VERSION: i32 = 0x30FB;
        const CONTEXT_OPENGL_PROFILE_MASK: i32 = 0x30FD;
        const CONTEXT_OPENGL_CORE_PROFILE_BIT: i32 = 1;
        let context_attrs: &[i32] = if desktop {
            &[egl::CONTEXT_MAJOR_VERSION, 4, CONTEXT_MINOR_VERSION, 5, CONTEXT_OPENGL_PROFILE_MASK, CONTEXT_OPENGL_CORE_PROFILE_BIT, egl::NONE]
        } else {
            &[egl::CONTEXT_MAJOR_VERSION, 3, egl::NONE]
        };
        let context = api.create_context(display, config, None, context_attrs).map_err(|e| format!("context: {e}"))?;
        if let Err(e) = api.make_current(display, None, None, Some(context)) {
            let _ = api.destroy_context(display, context);
            return Err(format!("make current: {e}"));
        }
        Ok((config, context))
    })();
    let (config, context) = match res {
        Ok(ok) => ok,
        Err(e) => {
            let _ = api.terminate(display);
            return Err(e);
        }
    };
    let gl = unsafe {
        glow::Context::from_loader_function_cstr(|name| {
            name.to_str().ok().and_then(|n| api.get_proc_address(n)).map_or(std::ptr::null(), |f| f as *const c_void)
        })
    };
    let gl = Rc::new(gl);
    EGL.set(Some(Rc::new(Egl { api, display, config, context, gl, bound: Cell::new(Some(None)), back_pending: Cell::new(false) })));
    Ok(())
}

pub fn egl() -> Option<Rc<Egl>> {
    EGL.with(|e| e.borrow().clone())
}

/// A texture of the shell's context, which Slint draws with too, for an image of it.
pub fn borrow(texture: glow::Texture, size: (u32, u32)) -> slint::BorrowedOpenGLTextureBuilder {
    // SAFETY: the texture is the context's.
    unsafe { slint::BorrowedOpenGLTextureBuilder::new_gl_2d_rgba_texture(texture.0, size.into()) }
}

/// Memory of the graphics card, for another program to draw into.
pub struct Export {
    pub fd: OwnedFd,
    pub modifier: u64,
    pub stride: u32,
    pub offset: u32,
}

/// A texture's memory as a dmabuf; None where the driver can't, or keeps it in several parts. The context must be current.
pub fn export(texture: glow::Texture) -> Option<Export> {
    type Create = extern "system" fn(*mut c_void, *mut c_void, u32, *mut c_void, *const i32) -> *mut c_void;
    type Destroy = extern "system" fn(*mut c_void, *mut c_void) -> u32;
    type Query = extern "system" fn(*mut c_void, *mut c_void, *mut i32, *mut i32, *mut u64) -> u32;
    type Get = extern "system" fn(*mut c_void, *mut c_void, *mut i32, *mut i32, *mut i32) -> u32;
    const GL_TEXTURE_2D: u32 = 0x30B1;
    let egl = egl()?;
    let offered = egl.api.query_string(Some(egl.display), egl::EXTENSIONS).ok()?.to_str().ok()?;
    if !["EGL_KHR_gl_texture_2D_image", "EGL_MESA_image_dma_buf_export"].iter().all(|e| offered.split(' ').any(|o| o == *e)) {
        return None;
    }
    let find = |name| egl.api.get_proc_address(name);
    let (display, context) = (egl.display.as_ptr(), egl.context.as_ptr());
    let (mut parts, mut modifier) = (0, 0);
    let (mut fd, mut stride, mut offset) = (-1, 0, 0);
    // SAFETY: the extensions have these functions, with these signatures, and the image is of a texture of the current context.
    // Only an image in one part is asked for its descriptor, so there is room for what comes.
    unsafe {
        let create: Create = std::mem::transmute(find("eglCreateImageKHR")?);
        let destroy: Destroy = std::mem::transmute(find("eglDestroyImageKHR")?);
        let query: Query = std::mem::transmute(find("eglExportDMABUFImageQueryMESA")?);
        let get: Get = std::mem::transmute(find("eglExportDMABUFImageMESA")?);
        let image = create(display, context, GL_TEXTURE_2D, texture.0.get() as usize as *mut c_void, std::ptr::null());
        if image.is_null() {
            return None;
        }
        let got = query(display, image, std::ptr::null_mut(), &mut parts, &mut modifier) != 0
            && parts == 1
            && get(display, image, &mut fd, &mut stride, &mut offset) != 0;
        destroy(display, image);
        (got && fd >= 0).then(|| Export { fd: OwnedFd::from_raw_fd(fd), modifier, stride: stride as u32, offset: offset as u32 })
    }
}

/// Makes the context current if it isn't, without a surface.
pub fn make_current() {
    EGL.with(|e| {
        if let Some(e) = &*e.borrow()
            && e.bound.get().is_none()
        {
            let _ = e.bind(None);
        }
    });
}

/// Frees what the driver keeps between compiling shaders, which it makes again when it needs it.
pub fn release_compiler() {
    let Some(egl) = egl() else { return };
    make_current();
    if let Some(release) = egl.api.get_proc_address("glReleaseShaderCompiler") {
        release();
        // Mesa may call it on a thread of its own.
        unsafe { egl.gl.finish() };
    }
}

/// A layer surface's EGL window, while the surface exists.
pub struct Target {
    egl: Rc<Egl>,
    window: wayland_egl::WlEglSurface,
    surface: egl::Surface,
    /// Whether vsync is off for it: the swap interval belongs to the surface.
    unpaced: Cell<bool>,
}

impl Target {
    pub fn new(wl_surface: &wayland_client::protocol::wl_surface::WlSurface, w: u32, h: u32) -> Option<Self> {
        use wayland_client::Proxy;
        let egl = egl()?;
        let window = wayland_egl::WlEglSurface::new(wl_surface.id(), w.max(1) as i32, h.max(1) as i32).ok()?;
        let surface = unsafe { egl.api.create_window_surface(egl.display, egl.config, window.ptr() as egl::NativeWindowType, None) }.ok()?;
        Some(Self { egl, window, surface, unpaced: Cell::new(false) })
    }

    fn make_current(&self) -> Result<(), egl::Error> {
        // Slint asks before every frame and again for its after-rendering hook, when a
        // snapshot's framebuffer may be bound: already current costs nothing and changes nothing.
        if self.egl.bound.get() == Some(Some(self.surface)) && !self.egl.back_pending.get() {
            return Ok(());
        }
        self.egl.bind(Some(self.surface))?;
        self.egl.select_back();
        if !self.unpaced.replace(true) {
            let _ = self.egl.api.swap_interval(self.egl.display, 0);
        }
        Ok(())
    }

    /// Shows a frame that `draw` draws without Slint.
    pub fn present(&self, draw: impl FnOnce()) -> Result<(), egl::Error> {
        self.make_current()?;
        draw();
        self.egl.api.swap_buffers(self.egl.display, self.surface)
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        // Unbind first if it may be current: EGL only defers destroying a current surface,
        // and a later surface must never alias the handle `bound` still names.
        if self.egl.bound.get().is_none_or(|b| b == Some(self.surface)) {
            let _ = self.egl.bind(None);
        }
        let _ = self.egl.api.destroy_surface(self.egl.display, self.surface);
    }
}

pub type Slot = Rc<RefCell<Option<Target>>>;

/// What Slint's FemtoVG renderer calls for its window.
pub struct Context {
    egl: Rc<Egl>,
    target: Slot,
}

impl Context {
    pub fn new(target: Slot) -> Option<Self> {
        Some(Self { egl: egl()?, target })
    }
}

type Error = Box<dyn std::error::Error + Send + Sync>;

unsafe impl slint::platform::femtovg_renderer::OpenGLInterface for Context {
    fn ensure_current(&self) -> Result<(), Error> {
        match self.target.borrow().as_ref() {
            Some(target) => target.make_current()?,
            None => self.egl.bind(None)?,
        }
        Ok(())
    }
    fn swap_buffers(&self) -> Result<(), Error> {
        if let Some(t) = self.target.borrow().as_ref() {
            self.egl.api.swap_buffers(self.egl.display, t.surface)?;
        }
        Ok(())
    }
    fn resize(&self, width: NonZeroU32, height: NonZeroU32) -> Result<(), Error> {
        if let Some(t) = self.target.borrow().as_ref() {
            t.window.resize(width.get() as i32, height.get() as i32, 0, 0);
        }
        Ok(())
    }
    fn get_proc_address(&self, name: &std::ffi::CStr) -> *const c_void {
        name.to_str().ok().and_then(|n| self.egl.api.get_proc_address(n)).map_or(std::ptr::null(), |f| f as *const c_void)
    }
}
