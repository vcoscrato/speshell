//! Decode one image at a time. The selected preview takes priority over visible
//! thumbnails. Match completions by source so filtering can't swap pictures.
use std::{collections::HashMap, path::PathBuf};

use crate::themes::wallpaper::Source;
use slint::{Image, Model, Rgba8Pixel, SharedPixelBuffer};

use super::{Action, Launcher, Search, launcher};

#[derive(Default)]
pub(super) struct Preview {
    wanted: Option<Source>,
    pending: bool,
    loading: bool,
    thumbnails: HashMap<PathBuf, Image>,
}

pub(super) fn preview_selected(search: &Search, index: i32) {
    let Some(l) = launcher().filter(|l| l.shown.get()) else { return };
    let wanted = search.shown.get(index as usize).and_then(|e| e.wallpaper.clone());
    let mut p = l.preview.borrow_mut();
    if p.wanted != wanted {
        p.pending = wanted.is_some();
        p.wanted = wanted;
        l.window.set_preview(Image::default());
    }
    p.load(&l, search);
}

impl Preview {
    fn next_thumbnail(&self, l: &Launcher, search: &Search) -> Option<Source> {
        for (i, entry) in search.shown.iter().enumerate() {
            let Action::Wallpaper(path) = &entry.action else { continue };
            if !l.window.invoke_row_visible(i as i32) {
                continue;
            }
            let Some(icon) = self.thumbnails.get(path) else { return Some(Source::File(path.clone())) };
            if let Some(mut row) = search.model.row_data(i)
                && row.icon != *icon
            {
                row.icon = icon.clone();
                search.model.set_row_data(i, row);
                l.need_capture.set(true);
            }
        }
        None
    }

    fn load(&mut self, l: &Launcher, search: &Search) {
        if self.loading {
            return;
        }
        let thumbnail = !self.pending;
        let source = if thumbnail { self.next_thumbnail(l, search) } else { self.wanted.clone() };
        let Some(source) = source else { return };
        self.pending = false;
        self.loading = std::thread::Builder::new()
            .name("launcher-preview".into())
            .spawn(move || {
                let (w, h) = if thumbnail { (96, 56) } else { (800, 450) };
                let pixels = source.pixels(w, h);
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(l) = launcher() else { return };
                    let mut p = l.preview.borrow_mut();
                    p.loading = false;
                    if !l.shown.get() {
                        return;
                    }
                    let image = pixels.map(|px| Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&px, w, h))).unwrap_or_default();
                    if thumbnail {
                        if let Source::File(path) = source {
                            p.thumbnails.insert(path, image);
                        }
                    } else if p.wanted.as_ref() == Some(&source) {
                        p.pending = false;
                        l.window.set_preview(image);
                        l.need_capture.set(true);
                    }
                    p.load(&l, &l.search.borrow());
                });
            })
            .is_ok();
    }

    pub fn clear(&mut self, l: &Launcher) {
        self.wanted = None;
        self.pending = false;
        self.thumbnails.clear();
        l.window.set_preview(Image::default());
    }
}
