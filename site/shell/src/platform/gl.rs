//! The one WebGL context every window and effect draws with.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, WebGl2RenderingContext, WebGlContextAttributes};

pub struct Egl {
    pub gl: Rc<glow::Context>,
}

/// A window's picture, on the canvas they share.
pub struct Target;

impl Target {
    pub fn present(&self, draw: impl FnOnce()) -> Result<(), ()> {
        draw();
        Ok(())
    }
}

struct Shared {
    canvas: HtmlCanvasElement,
    egl: Rc<Egl>,
}

thread_local! {
    static SHARED: RefCell<Option<Shared>> = const { RefCell::new(None) };
    static SIZE: Cell<(u32, u32)> = const { Cell::new((0, 0)) };
}

/// Starts WebGL 2; false when the browser has none.
pub fn init() -> bool {
    let document = web_sys::window().and_then(|w| w.document()).expect("a page");
    let canvas: HtmlCanvasElement = document.create_element("canvas").expect("a canvas").unchecked_into();
    // As FemtoVG asks for it, since it is made only once.
    let wanted = WebGlContextAttributes::new();
    wanted.set_stencil(true);
    wanted.set_antialias(false);
    wanted.set_depth(false);
    // Drawn without a graphics card, it would crawl.
    wanted.set_fail_if_major_performance_caveat(true);
    let context = canvas.get_context_with_context_options("webgl2", &wanted).ok().flatten().and_then(|c| c.dyn_into::<WebGl2RenderingContext>().ok());
    let Some(context) = context else { return false };
    SHARED.set(Some(Shared { canvas, egl: Rc::new(Egl { gl: Rc::new(glow::Context::new(context)) }) }));
    true
}

pub(super) fn canvas() -> HtmlCanvasElement {
    SHARED.with_borrow(|s| s.as_ref().expect("started").canvas.clone())
}

/// Makes room for a window of this size.
pub(super) fn fit(w: u32, h: u32) {
    let (had_w, had_h) = SIZE.get();
    if w > had_w || h > had_h {
        let size = (w.max(had_w), h.max(had_h));
        SIZE.set(size);
        let canvas = canvas();
        canvas.set_width(size.0);
        canvas.set_height(size.1);
    }
}

/// Copies the picture just drawn, in the shared canvas's bottom left, to a window's own.
pub(super) fn copy_to(picture: &CanvasRenderingContext2d, w: u32, h: u32) {
    let (w, h, top) = (f64::from(w), f64::from(h), f64::from(SIZE.get().1.saturating_sub(h)));
    // In place of the last picture, not over it.
    let _ = picture.set_global_composite_operation("copy");
    let _ = picture.draw_image_with_html_canvas_element_and_sw_and_sh_and_dx_and_dy_and_dw_and_dh(&canvas(), 0.0, top, w, h, 0.0, 0.0, w, h);
}

pub fn egl() -> Option<Rc<Egl>> {
    SHARED.with_borrow(|s| s.as_ref().map(|s| s.egl.clone()))
}

pub fn enabled() -> bool {
    true
}

pub fn desktop() -> bool {
    true
}

pub fn make_current() {}

/// A texture of the shell's context, for an image of it.
pub fn borrow(texture: glow::Texture, size: (u32, u32)) -> slint::BorrowedOpenGLTextureBuilder {
    slint::BorrowedOpenGLTextureBuilder::new_webgl_2d_rgba_texture(egl().expect("started").gl.handle(texture), size.into())
}
