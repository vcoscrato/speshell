//! Pictures in the graphics card's memory, which programs and libraries share as dmabufs.

use std::{
    ffi::c_void,
    mem::transmute,
    os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd},
    ptr::{null, null_mut},
    rc::Rc,
};

use glow::HasContext;
use khronos_egl as egl;
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1;

use super::gl::{self, Egl};

/// A picture in the graphics card's memory, for others to draw into or read.
pub(super) struct Memory {
    pub(super) fd: OwnedFd,
    pub(super) modifier: u64,
    pub(super) stride: u32,
    pub(super) offset: u32,
}

impl Memory {
    /// Tells the compositor of it, for a buffer.
    pub(super) fn describe(&self, params: &ZwpLinuxBufferParamsV1) {
        params.add(self.fd.as_fd(), 0, self.offset, self.stride, (self.modifier >> 32) as u32, self.modifier as u32);
    }
}

/// Gives `with` an EGL image of `source`, which is gone after; None where the driver can't make one.
///
/// # Safety
/// `source` is what `target` stands for, of `context` where it needs one, and `attributes` is null or ends with `NONE`.
unsafe fn with_image<T>(
    egl: &Egl,
    context: *mut c_void,
    target: u32,
    source: *mut c_void,
    attributes: *const i32,
    with: impl FnOnce(*mut c_void) -> Option<T>,
) -> Option<T> {
    type Create = extern "system" fn(*mut c_void, *mut c_void, u32, *mut c_void, *const i32) -> *mut c_void;
    type Destroy = extern "system" fn(*mut c_void, *mut c_void) -> u32;
    let display = egl.display.as_ptr();
    // SAFETY: EGL's image extension has these functions, with these signatures.
    let (create, destroy) = unsafe {
        let create: Create = transmute(egl.api.get_proc_address("eglCreateImageKHR")?);
        let destroy: Destroy = transmute(egl.api.get_proc_address("eglDestroyImageKHR")?);
        (create, destroy)
    };
    let image = create(display, context, target, source, attributes);
    if image.is_null() {
        return None;
    }
    let made = with(image);
    destroy(display, image);
    made
}

/// A texture's memory as a dmabuf; None where the driver can't, or keeps it in several parts. The context must be current.
pub(super) fn export(texture: glow::Texture) -> Option<Memory> {
    type Query = extern "system" fn(*mut c_void, *mut c_void, *mut i32, *mut i32, *mut u64) -> u32;
    type Get = extern "system" fn(*mut c_void, *mut c_void, *mut i32, *mut i32, *mut i32) -> u32;
    const GL_TEXTURE_2D: u32 = 0x30B1;
    let egl = gl::egl()?;
    let offered = egl.api.query_string(Some(egl.display), egl::EXTENSIONS).ok()?.to_str().ok()?;
    if !["EGL_KHR_gl_texture_2D_image", "EGL_MESA_image_dma_buf_export"].iter().all(|e| offered.split(' ').any(|o| o == *e)) {
        return None;
    }
    let find = |name| egl.api.get_proc_address(name);
    let display = egl.display.as_ptr();
    let source = texture.0.get() as usize as *mut c_void;
    // SAFETY: the extensions have these functions, with these signatures, and the texture is of the current context.
    // Only an image in one part is asked for its descriptor, so there is room for what comes.
    unsafe {
        let query: Query = transmute(find("eglExportDMABUFImageQueryMESA")?);
        let get: Get = transmute(find("eglExportDMABUFImageMESA")?);
        with_image(&egl, egl.context.as_ptr(), GL_TEXTURE_2D, source, null(), |image| {
            let (mut parts, mut modifier) = (0, 0);
            let (mut fd, mut stride, mut offset) = (-1, 0, 0);
            let got =
                query(display, image, null_mut(), &mut parts, &mut modifier) != 0 && parts == 1 && get(display, image, &mut fd, &mut stride, &mut offset) != 0;
            (got && fd >= 0).then(|| Memory { fd: OwnedFd::from_raw_fd(fd), modifier, stride: stride as u32, offset: offset as u32 })
        })
    }
}

/// A picture that another program or library shares, for GL to copy from and to.
pub(super) struct Sheet {
    pub(super) memory: Memory,
    pub(super) size: (u32, u32),
    egl: Rc<Egl>,
    framebuffer: glow::Framebuffer,
    renderbuffer: glow::Renderbuffer,
}

impl Sheet {
    /// None where the driver can't draw into it. The context must be current.
    pub(super) fn new(memory: Memory, format: u32, size: (u32, u32)) -> Option<Self> {
        type Store = extern "system" fn(u32, *mut c_void);
        const LINUX_DMA_BUF: u32 = 0x3270;
        let [width, height, fourcc, fd]: [i32; 4] = [0x3057, 0x3056, 0x3271, 0x3272];
        let [offset, pitch, modifier_low, modifier_high]: [i32; 4] = [0x3273, 0x3274, 0x3443, 0x3444];
        let egl = gl::egl()?;
        let attributes = [
            (width, size.0 as i32),
            (height, size.1 as i32),
            (fourcc, format as i32),
            (fd, memory.fd.as_raw_fd()),
            (offset, memory.offset as i32),
            (pitch, memory.stride as i32),
            (modifier_low, memory.modifier as i32),
            (modifier_high, (memory.modifier >> 32) as i32),
        ];
        let attributes: Vec<i32> = attributes.into_iter().flat_map(|(name, value)| [name, value]).chain([egl::NONE]).collect();
        let gl = &egl.gl;
        // SAFETY: the extension has this function, with this signature. The attributes end as they have to, and the
        // descriptor is open. What the image is of lives on in the renderbuffer.
        unsafe {
            let store: Store = transmute(egl.api.get_proc_address("glEGLImageTargetRenderbufferStorageOES")?);
            let (renderbuffer, framebuffer) = with_image(&egl, null_mut(), LINUX_DMA_BUF, null_mut(), attributes.as_ptr(), |image| {
                let (renderbuffer, framebuffer) = (gl.create_renderbuffer().ok()?, gl.create_framebuffer().ok()?);
                gl.bind_renderbuffer(glow::RENDERBUFFER, Some(renderbuffer));
                store(glow::RENDERBUFFER, image);
                Some((renderbuffer, framebuffer))
            })?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::RENDERBUFFER, Some(renderbuffer));
            let works = gl.check_framebuffer_status(glow::FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE;
            let sheet = Self { memory, size, egl: egl.clone(), framebuffer, renderbuffer };
            works.then_some(sheet)
        }
    }

    /// Fills another with part of this one: left, top, width and height. It is there for others once this returns.
    pub(super) fn copy(&self, (x, y, w, h): (u32, u32, u32, u32), to: &Sheet) {
        let gl = &self.egl.gl;
        let [left, top, right, bottom, across, down] = [x, y, x + w, y + h, to.size.0, to.size.1].map(|v| v as i32);
        // SAFETY: both framebuffers are the context's, and complete.
        unsafe {
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.framebuffer));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(to.framebuffer));
            gl.blit_framebuffer(left, top, right, bottom, 0, 0, across, down, glow::COLOR_BUFFER_BIT, glow::LINEAR);
            gl.finish();
        }
    }
}

impl Drop for Sheet {
    fn drop(&mut self) {
        // SAFETY: both are the context's, and nothing else has them.
        unsafe {
            self.egl.gl.delete_framebuffer(self.framebuffer);
            self.egl.gl.delete_renderbuffer(self.renderbuffer);
        }
    }
}
