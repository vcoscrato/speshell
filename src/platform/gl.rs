//! Drawing Slint windows with OpenGL through EGL: one context shared by every window, a
//! wl_egl_window per layer surface. It is the default; SPESHELL_RENDERER=software draws on
//! the CPU instead, as the shell does when EGL can't start. EGL is loaded only for GL, so
//! the CPU path never maps a driver.

use std::{cell::RefCell, ffi::c_void, num::NonZeroU32, rc::Rc};

use glow::HasContext;
use khronos_egl as egl;

pub struct Egl {
    pub api: egl::DynamicInstance<egl::EGL1_4>,
    pub display: egl::Display,
    pub config: egl::Config,
    pub context: egl::Context,
    pub gl: Rc<glow::Context>,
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
    EGL.set(Some(Rc::new(Egl { api, display, config, context, gl: Rc::new(gl) })));
    Ok(())
}

pub fn egl() -> Option<Rc<Egl>> {
    EGL.with(|e| e.borrow().clone())
}

/// Makes the context current if it isn't, without a surface.
pub fn make_current() {
    if let Some(e) = egl()
        && e.api.get_current_context() != Some(e.context)
    {
        let _ = e.api.make_current(e.display, None, None, Some(e.context));
    }
}

/// A layer surface's EGL window, while the surface exists.
pub struct Target {
    egl: Rc<Egl>,
    window: wayland_egl::WlEglSurface,
    surface: egl::Surface,
}

impl Target {
    pub fn new(wl_surface: &wayland_client::protocol::wl_surface::WlSurface, w: u32, h: u32) -> Option<Self> {
        use wayland_client::Proxy;
        let egl = egl()?;
        let window = wayland_egl::WlEglSurface::new(wl_surface.id(), w.max(1) as i32, h.max(1) as i32).ok()?;
        let surface = unsafe { egl.api.create_window_surface(egl.display, egl.config, window.ptr() as egl::NativeWindowType, None) }.ok()?;
        Some(Self { egl, window, surface })
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        let _ = self.egl.api.make_current(self.egl.display, None, None, Some(self.egl.context));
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
        let surface = self.target.borrow().as_ref().map(|t| t.surface);
        self.egl.api.make_current(self.egl.display, surface, surface, Some(self.egl.context))?;
        if surface.is_some() {
            // A desktop GL context first made current without a surface can keep
            // GL_NONE for both buffers on NVIDIA, even after binding a window.
            let gl = &self.egl.gl;
            if !gl.version().is_embedded {
                // SAFETY: the window is current. Select its back buffer before
                // Slint draws, without changing any offscreen framebuffer's state.
                unsafe {
                    // Slint also makes this context current for its after-rendering hook.
                    // A snapshot's framebuffer must remain bound for overlays drawn there.
                    if gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING).is_none() {
                        gl.draw_buffer(glow::BACK);
                        gl.read_buffer(glow::BACK);
                    }
                }
            }
            let _ = self.egl.api.swap_interval(self.egl.display, 0);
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
