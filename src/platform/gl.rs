//! Drawing Slint windows with OpenGL through EGL: one context shared by every window, a
//! wl_egl_window per layer surface. It is the default; SPESHELL_RENDERER=software draws on
//! the CPU instead, as the shell does when EGL can't start. EGL is loaded only for GL, so
//! the CPU path never maps a driver.

use std::{
    cell::{Cell, RefCell},
    ffi::{CStr, c_void},
    num::NonZeroU32,
    path::{Path, PathBuf},
    rc::Rc,
};

use glow::HasContext;
use khronos_egl as egl;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop, globals::GlobalList, protocol::wl_surface::WlSurface};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_dmabuf_feedback_v1::{self, ZwpLinuxDmabufFeedbackV1},
    zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
};

type Api = egl::DynamicInstance<egl::EGL1_4>;

pub struct Egl {
    pub(super) api: Api,
    pub(super) display: egl::Display,
    config: egl::Config,
    pub(super) context: egl::Context,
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

/// Whether windows draw with GL: EGL started.
pub fn enabled() -> bool {
    EGL.with_borrow(Option::is_some)
}

/// Desktop GL, which the themes' effect shaders are written for, unless SPESHELL_GL=es.
pub fn desktop() -> bool {
    std::env::var("SPESHELL_GL").as_deref() != Ok("es")
}

/// What the kernel tells of a graphics card, by one of its devices.
pub(super) fn device_dir(device: u64) -> PathBuf {
    format!("/sys/dev/char/{}:{}/device", libc::major(device), libc::minor(device)).into()
}

pub(super) fn is_nvidia(device: u64) -> bool {
    std::fs::read_to_string(device_dir(device).join("vendor")).is_ok_and(|vendor| vendor.trim() == "0x10de")
}

/// The device the compositor draws with, as linux-dmabuf tells.
fn main_device(conn: &Connection, globals: &GlobalList) -> Option<u64> {
    #[derive(Default)]
    struct Probe {
        device: Option<u64>,
        done: bool,
    }
    impl Dispatch<ZwpLinuxDmabufFeedbackV1, ()> for Probe {
        fn event(probe: &mut Self, _: &ZwpLinuxDmabufFeedbackV1, event: zwp_linux_dmabuf_feedback_v1::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
            match event {
                zwp_linux_dmabuf_feedback_v1::Event::MainDevice { device } => probe.device = device.first_chunk().map(|id| u64::from_ne_bytes(*id)),
                zwp_linux_dmabuf_feedback_v1::Event::Done => probe.done = true,
                _ => {}
            }
        }
    }
    delegate_noop!(Probe: ignore ZwpLinuxDmabufV1);
    let mut queue = conn.new_event_queue::<Probe>();
    let qh = queue.handle();
    let dmabuf: ZwpLinuxDmabufV1 = globals.bind(&qh, 4..=5, ()).ok()?;
    let feedback = dmabuf.get_default_feedback(&qh, ());
    let mut probe = Probe::default();
    while !probe.done && queue.blocking_dispatch(&mut probe).is_ok() {}
    feedback.destroy();
    dmabuf.destroy();
    probe.device
}

/// Points glvnd at the driver of the GPU the compositor draws with, unless the user chose one, so
/// the shell loads only that vendor's EGL: on a hybrid laptop composited on the iGPU, NVIDIA's
/// library stays unloaded and its GPU asleep.
fn pick_vendor(conn: &Connection, globals: &GlobalList) {
    if std::env::var_os("__EGL_VENDOR_LIBRARY_FILENAMES").is_some() {
        return;
    }
    let Some(device) = main_device(conn, globals) else { return };
    let json = if is_nvidia(device) { "10_nvidia.json" } else { "50_mesa.json" };
    let path = format!("/usr/share/glvnd/egl_vendor.d/{json}");
    if Path::new(&path).exists() {
        eprintln!("speshell: EGL from {json}, for the card the compositor draws with");
        // SAFETY: at startup, before libEGL loads and before any thread reads the environment.
        unsafe { std::env::set_var("__EGL_VENDOR_LIBRARY_FILENAMES", path) };
    }
}

/// The address of a GL function, null where there is none.
fn function(api: &Api, name: &CStr) -> *const c_void {
    name.to_str().ok().and_then(|name| api.get_proc_address(name)).map_or(std::ptr::null(), |f| f as *const c_void)
}

/// Starts EGL on the Wayland display, once, unless the CPU is to draw. Until it has, there is no GL.
pub(super) fn start(conn: &Connection, globals: &GlobalList) -> Result<(), String> {
    if std::env::var("SPESHELL_RENDERER").as_deref() == Ok("software") {
        return Ok(());
    }
    pick_vendor(conn, globals);
    let api = unsafe { Api::load_required() }.map_err(|e| format!("libEGL: {e}"))?;
    let display = unsafe { api.get_display(conn.backend().display_ptr() as egl::NativeDisplayType) }.ok_or("no EGL display")?;
    api.initialize(display).map_err(|e| format!("initialize: {e}"))?;
    let (config, context) = make_context(&api, display).inspect_err(|_| {
        let _ = api.terminate(display);
    })?;
    let gl = unsafe { glow::Context::from_loader_function_cstr(|name| function(&api, name)) };
    let gl = Rc::new(gl);
    EGL.set(Some(Rc::new(Egl { api, display, config, context, gl, bound: Cell::new(Some(None)), back_pending: Cell::new(false) })));
    Ok(())
}

/// A context for all of the windows, current without a surface, and the config they share.
fn make_context(api: &Api, display: egl::Display) -> Result<(egl::Config, egl::Context), String> {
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
}

pub fn egl() -> Option<Rc<Egl>> {
    EGL.with_borrow(Clone::clone)
}

/// A texture of the shell's context, which Slint draws with too, for an image of it.
pub fn borrow(texture: glow::Texture, size: (u32, u32)) -> slint::BorrowedOpenGLTextureBuilder {
    // SAFETY: the texture is the context's.
    unsafe { slint::BorrowedOpenGLTextureBuilder::new_gl_2d_rgba_texture(texture.0, size.into()) }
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
pub(super) fn release_compiler() {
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
    pub(super) fn new(wl_surface: &WlSurface, w: u32, h: u32) -> Option<Self> {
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

pub(super) type Slot = Rc<RefCell<Option<Target>>>;

/// What Slint's FemtoVG renderer calls for its window.
pub(super) struct Context {
    egl: Rc<Egl>,
    target: Slot,
}

impl Context {
    pub(super) fn new(target: Slot) -> Option<Self> {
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
    fn get_proc_address(&self, name: &CStr) -> *const c_void {
        function(&self.egl.api, name)
    }
}
