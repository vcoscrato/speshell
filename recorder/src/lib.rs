//! A plugin of `gpu-screen-recorder` that leaves the shell out of the video, while it stays on the screen. The recorder
//! takes the picture the screen shows. Over the places where the shell has something, this draws what is behind it, which
//! it has the compositor draw apart.
//!
//! `SPESHELL_UNSEEN` names the socket it listens at, and `SPESHELL_UNSEEN_SCENE` has the first [`Scene`]. The shell sends
//! the next ones, a line each, and has a line back once the video goes by it.

mod behind;
mod paint;
mod scene;

use std::{
    ffi::{c_char, c_void},
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixListener,
    sync::Arc,
    time::Duration,
};

use behind::Behind;
use paint::Painter;
use scene::Scene;

/// How long the shell waits at most to show something.
const PATIENCE: Duration = Duration::from_millis(80);
/// How long a frame of the video waits for a picture as new as itself.
const FRESH: Duration = Duration::from_millis(6);

// As /usr/include/gsr/plugin.h has them.
#[repr(C)]
pub struct InitParams {
    width: u32,
    height: u32,
    fps: u32,
    color_depth: u32,
    graphics_api: u32,
}

#[repr(C)]
pub struct DrawParams {
    width: u32,
    height: u32,
}

#[repr(C)]
pub struct InitReturn {
    name: *const c_char,
    version: u32,
    userdata: *mut c_void,
    draw: Option<unsafe extern "C" fn(*const DrawParams, *mut c_void)>,
    is_damaged: Option<unsafe extern "C" fn(*mut c_void) -> bool>,
    clear_damage: Option<unsafe extern "C" fn(*mut c_void)>,
}

struct Plugin {
    behind: Arc<Behind>,
    painter: Option<Painter>,
}

/// # Safety
/// The recorder calls it, with `ret` to be filled in.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gsr_plugin_init(_: *const InitParams, ret: *mut InitReturn) -> bool {
    let behind = Arc::new(Behind::default());
    if let Some(scene) = std::env::var("SPESHELL_UNSEEN_SCENE").ok().and_then(|line| Scene::read(&line)) {
        let drawing = behind.clone();
        std::thread::spawn(move || {
            if let Err(e) = drawing.keep_drawing() {
                eprintln!("speshell: the shell shows in this video: {e}");
            }
            drawing.give_up();
        });
        // The first frame has it already.
        behind.change(scene, PATIENCE * 5);
        listen(&behind);
    }
    let plugin = Box::into_raw(Box::new(Plugin { behind, painter: None }));
    // SAFETY: the recorder's own, to be filled in.
    unsafe {
        ret.write(InitReturn { name: c"speshell".as_ptr(), version: 1, userdata: plugin.cast(), draw: Some(draw), is_damaged: None, clear_damage: None });
    }
    true
}

/// Goes by what the shell says is where.
fn listen(behind: &Arc<Behind>) {
    let Ok(path) = std::env::var("SPESHELL_UNSEEN") else { return };
    let _ = std::fs::remove_file(&path);
    let listener = match UnixListener::bind(&path) {
        Ok(listener) => listener,
        Err(e) => return eprintln!("speshell: {path}: {e}"),
    };
    let behind = behind.clone();
    std::thread::spawn(move || {
        for mut shell in listener.incoming().flatten() {
            let mut line = String::new();
            let _ = shell.set_read_timeout(Some(PATIENCE));
            if BufReader::new(&shell).read_line(&mut line).is_ok()
                && let Some(scene) = Scene::read(&line)
            {
                behind.change(scene, PATIENCE);
                let _ = shell.write_all(b"ok\n");
            }
        }
    });
}

/// Draws on a frame of the video, in the recorder's GL context.
unsafe extern "C" fn draw(params: *const DrawParams, plugin: *mut c_void) {
    // SAFETY: what `gsr_plugin_init` made, and the recorder calls from one thread.
    let (params, plugin) = unsafe { (&*params, &mut *plugin.cast::<Plugin>()) };
    let Some((scene, picture)) = plugin.behind.picture(FRESH) else { return };
    if plugin.painter.is_none() {
        plugin.painter = Painter::new();
    }
    if let Some(painter) = &mut plugin.painter {
        painter.paint(&scene, &picture, (params.width, params.height));
    }
}

/// The recorder is about to end, and the threads with it.
#[unsafe(no_mangle)]
pub extern "C" fn gsr_plugin_deinit(_: *mut c_void) {
    if let Ok(path) = std::env::var("SPESHELL_UNSEEN") {
        let _ = std::fs::remove_file(path);
    }
}
