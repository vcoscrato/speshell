//! NVIDIA's CUDA, which GStreamer's encoders for its cards work with. It waits for the card by asking it over and over,
//! which takes a core while a game keeps the card busy. Here it sleeps instead.

use std::{ffi::c_void, ptr::null_mut};

use gstreamer::{self as gst, glib::translate::from_glib_full};
use libloading::{Library, Symbol};

/// CUDA's `CU_CTX_SCHED_BLOCKING_SYNC`.
const SLEEP: u32 = 4;

/// What makes the encoders of the first card sleep, for the pipeline they are in. None where that isn't possible.
pub fn patient() -> Option<gst::Context> {
    type Make = unsafe extern "C" fn(u32) -> *mut c_void;
    type Enter = unsafe extern "C" fn(*mut c_void) -> i32;
    type Leave = unsafe extern "C" fn(*mut *mut c_void) -> i32;
    type Offer = unsafe extern "C" fn(*mut c_void) -> *mut gst::ffi::GstContext;
    type SetFlags = unsafe extern "C" fn(u32) -> i32;
    // SAFETY: the libraries have these functions, with these signatures, and are the ones the encoders load too. The
    // context is GStreamer's own, which what it is offered in keeps.
    unsafe {
        let (gst_cuda, cuda) = (Library::new("libgstcuda-1.0.so.0").ok()?, Library::new("libcuda.so.1").ok()?);
        let load: Symbol<unsafe extern "C" fn() -> i32> = gst_cuda.get(b"gst_cuda_load_library").ok()?;
        let make: Symbol<Make> = gst_cuda.get(b"gst_cuda_context_new").ok()?;
        let enter: Symbol<Enter> = gst_cuda.get(b"gst_cuda_context_push").ok()?;
        let leave: Symbol<Leave> = gst_cuda.get(b"gst_cuda_context_pop").ok()?;
        let offer: Symbol<Offer> = gst_cuda.get(b"gst_context_new_cuda_context").ok()?;
        let set_flags: Symbol<SetFlags> = cuda.get(b"cuCtxSetFlags").ok()?;
        if load() == 0 {
            return None;
        }
        let context = make(0);
        if context.is_null() {
            return None;
        }
        if enter(context) != 0 {
            set_flags(SLEEP);
            leave(null_mut());
        }
        let offered = offer(context);
        gst::glib::gobject_ffi::g_object_unref(context.cast());
        // What came from them has to find them still there.
        std::mem::forget((gst_cuda, cuda));
        Some(from_glib_full(offered))
    }
}
