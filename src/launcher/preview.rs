//! Decode at most one wallpaper at a time. Skip intermediate selections when
//! arrow keys repeat, and never show a late image under a different title.
use crate::themes::wallpaper::Source;
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

use super::{Launcher, Search, launcher};

#[derive(Default)]
pub(super) struct Preview {
    wanted: Option<Source>,
    loading: bool,
}

pub(super) fn preview_selected(search: &Search, index: i32) {
    let Some(l) = launcher().filter(|l| l.shown.get()) else { return };
    let wanted = search.shown.get(index as usize).and_then(|e| e.wallpaper.clone());
    let mut p = l.preview.borrow_mut();
    if p.wanted != wanted {
        p.wanted = wanted;
        l.window.set_preview(Image::default());
        p.load();
    }
}

impl Preview {
    fn load(&mut self) {
        if self.loading {
            return;
        }
        let Some(source) = self.wanted.clone() else { return };
        self.loading = std::thread::Builder::new()
            .name("launcher-preview".into())
            .spawn(move || {
                const W: u32 = 800;
                const H: u32 = 450;
                let pixels = source.pixels(W, H);
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(l) = launcher() else { return };
                    let mut p = l.preview.borrow_mut();
                    p.loading = false;
                    if p.wanted.as_ref() != Some(&source) {
                        p.load();
                    } else if let Some(pixels) = pixels {
                        l.window.set_preview(Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&pixels, W, H)));
                        l.need_capture.set(true);
                    }
                });
            })
            .is_ok();
    }

    pub fn clear(&mut self, l: &Launcher) {
        self.wanted = None;
        l.window.set_preview(Image::default());
    }
}
