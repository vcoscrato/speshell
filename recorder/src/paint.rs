//! Draws a picture over the places on the video's frame, in the recorder's GL context.
use std::{ffi::c_void, os::fd::AsRawFd, ptr::null_mut, sync::Arc};

use glow::HasContext;
use khronos_egl as egl;

use crate::{behind::Picture, scene::Scene};

// EGL_EXT_image_dma_buf_import and its modifiers.
const LINUX_DMA_BUF: u32 = 0x3270;
const DRM_FOURCC: usize = 0x3271;
const PLANE_FD: usize = 0x3272;
const PLANE_OFFSET: usize = 0x3273;
const PLANE_PITCH: usize = 0x3274;
const PLANE_MODIFIER_LO: usize = 0x3443;
const PLANE_MODIFIER_HI: usize = 0x3444;

type ImageTarget = extern "system" fn(u32, *const c_void);

pub struct Painter {
    egl: egl::DynamicInstance<egl::EGL1_5>,
    gl: glow::Context,
    image_target: ImageTarget,
    /// The pictures there are, to read from.
    known: Vec<(Arc<Picture>, glow::Framebuffer, glow::Texture, egl::Image)>,
}

impl Painter {
    pub fn new() -> Option<Self> {
        // SAFETY: loads the system's EGL, which the recorder has in use.
        let egl = unsafe { egl::DynamicInstance::<egl::EGL1_5>::load_required() }.ok()?;
        // SAFETY: the recorder's context is current, and the functions are its own.
        let gl = unsafe { glow::Context::from_loader_function(|name| egl.get_proc_address(name).map_or(null_mut(), |f| f as *mut c_void)) };
        let image_target = egl.get_proc_address("glEGLImageTargetTexture2DOES")?;
        // SAFETY: its signature in GL_OES_EGL_image.
        let image_target = unsafe { std::mem::transmute::<extern "system" fn(), ImageTarget>(image_target) };
        Some(Self { egl, gl, image_target, known: Vec::new() })
    }

    pub fn paint(&mut self, scene: &Scene, picture: &Arc<Picture>, frame: (u32, u32)) {
        // SAFETY: GL calls in the recorder's current context, which is given back as it was.
        unsafe {
            let onto = self.gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            let clipped = self.gl.is_enabled(glow::SCISSOR_TEST);
            self.gl.disable(glow::SCISSOR_TEST);
            if let Some(from) = self.source(picture) {
                self.gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(from));
                for place in &scene.places {
                    let Some(([sx, sy, sr, sb], [x, y, r, b])) = scene.part(*place, picture.size, frame) else { continue };
                    let filter = if (sr - sx, sb - sy) == (r - x, b - y) { glow::NEAREST } else { glow::LINEAR };
                    self.gl.blit_framebuffer(sx, sy, sr, sb, x, y, r, b, glow::COLOR_BUFFER_BIT, filter);
                }
            }
            if clipped {
                self.gl.enable(glow::SCISSOR_TEST);
            }
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, onto);
        }
    }

    unsafe fn source(&mut self, picture: &Arc<Picture>) -> Option<glow::Framebuffer> {
        if let Some((_, from, ..)) = self.known.iter().find(|(p, ..)| Arc::ptr_eq(p, picture)) {
            return Some(*from);
        }
        let display = self.egl.get_current_display()?;
        // SAFETY: as in `paint`.
        unsafe {
            // Those of a screen's earlier size.
            for (_, from, texture, image) in self.known.extract_if(.., |(p, ..)| p.size != picture.size) {
                self.gl.delete_framebuffer(from);
                self.gl.delete_texture(texture);
                let _ = self.egl.destroy_image(display, image);
            }
            let attributes = [
                [egl::WIDTH as usize, picture.size.0 as usize],
                [egl::HEIGHT as usize, picture.size.1 as usize],
                [DRM_FOURCC, gbm::Format::Argb8888 as usize],
                [PLANE_FD, picture.fd.as_raw_fd() as usize],
                [PLANE_OFFSET, picture.offset as usize],
                [PLANE_PITCH, picture.stride as usize],
                [PLANE_MODIFIER_LO, (picture.modifier & 0xffff_ffff) as usize],
                [PLANE_MODIFIER_HI, (picture.modifier >> 32) as usize],
            ];
            let attributes: Vec<usize> = attributes.into_iter().flatten().chain([egl::NONE as usize]).collect();
            let (context, buffer) = (egl::Context::from_ptr(null_mut()), egl::ClientBuffer::from_ptr(null_mut()));
            let image = self.egl.create_image(display, context, LINUX_DMA_BUF, buffer, &attributes).ok()?;
            let texture = self.gl.create_texture().ok()?;
            self.gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            (self.image_target)(glow::TEXTURE_2D, image.as_ptr());
            self.gl.bind_texture(glow::TEXTURE_2D, None);
            let from = self.gl.create_framebuffer().ok()?;
            self.gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(from));
            self.gl.framebuffer_texture_2d(glow::READ_FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(texture), 0);
            self.known.push((picture.clone(), from, texture, image));
            Some(from)
        }
    }
}
