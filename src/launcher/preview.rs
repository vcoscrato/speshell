//! Decode one picture at a time. The selected preview takes priority over visible
//! thumbnails. Match completions by source so filtering can't swap pictures.
use std::{collections::HashMap, path::PathBuf, rc::Rc};

use slint::{Image, Model, Rgba8Pixel, SharedPixelBuffer};

use crate::LauncherWindow;
use crate::themes::{
    fx,
    wallpaper::{self, Source},
};

use super::{Launcher, Search, launcher};

/// A picture the preview shows.
#[derive(Clone, PartialEq)]
pub(super) enum Picture {
    /// A wallpaper, cropped to fill.
    Wallpaper(Source),
    /// A picture shown whole, such as a copied image.
    Whole(PathBuf),
}

enum Job {
    Thumbnail(PathBuf),
    Preview(Picture),
}

impl Job {
    /// Its pixels as RGBA rows, and their size; slow, for a thread.
    fn decode(&self) -> Option<(Vec<u8>, u32, u32)> {
        match self {
            Job::Thumbnail(path) => Some((wallpaper::decode_cover(path, 96, 56)?, 96, 56)),
            Job::Preview(Picture::Wallpaper(source)) => Some((source.pixels(800, 450)?, 800, 450)),
            Job::Preview(Picture::Whole(path)) => {
                let picture = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?.thumbnail(800, 450).to_rgba8();
                let (w, h) = picture.dimensions();
                Some((picture.into_raw(), w, h))
            }
        }
    }
}

pub(super) type Face = (fx::Theme, fx::palette::Palette);

// The picker has its own clock texture. It never changes the desktop's palette or face.
pub(super) fn attach_face(window: &LauncherWindow) -> fx::host::HostHandle {
    let (_, handle) = fx::host::attach_clock_face(
        window,
        |w, image| w.set_preview_face(image),
        |_| {
            let l = launcher()?;
            let (theme, palette) = *l.preview.borrow().face.as_deref()?;
            Some((theme, palette, 96.0))
        },
        |_| true,
    );
    handle
}

#[derive(Default)]
pub(super) struct Preview {
    face: Option<Rc<Face>>,
    wanted: Option<Picture>,
    pending: bool,
    loading: bool,
    thumbnails: HashMap<PathBuf, Image>,
}

pub(super) fn preview_selected(search: &Search, index: i32) {
    let Some(l) = launcher().filter(|l| l.shown.get()) else { return };
    let entry = search.shown.get(index as usize);
    let wanted = entry.and_then(|e| e.picture.clone());
    let mut p = l.preview.borrow_mut();
    p.face = entry.and_then(|e| e.face.clone());
    l.window.set_has_preview_face(p.face.is_some());
    if p.wanted != wanted {
        p.pending = wanted.is_some();
        p.wanted = wanted;
        l.window.set_preview(Image::default());
    }
    p.load(&l, search);
}

impl Preview {
    fn next_thumbnail(&self, l: &Launcher, search: &Search) -> Option<PathBuf> {
        for (i, entry) in search.shown.iter().enumerate() {
            let Some(path) = &entry.thumbnail else { continue };
            if !l.window.invoke_row_visible(i as i32) {
                continue;
            }
            let Some(icon) = self.thumbnails.get(path) else { return Some(path.clone()) };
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
        let job = if self.pending { self.wanted.clone().map(Job::Preview) } else { self.next_thumbnail(l, search).map(Job::Thumbnail) };
        let Some(job) = job else { return };
        self.pending = false;
        self.loading = std::thread::Builder::new()
            .name("launcher-preview".into())
            .spawn(move || {
                let pixels = job.decode();
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(l) = launcher() else { return };
                    let mut p = l.preview.borrow_mut();
                    p.loading = false;
                    if !l.shown.get() {
                        return;
                    }
                    let image = pixels.map(|(px, w, h)| Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&px, w, h))).unwrap_or_default();
                    match job {
                        Job::Thumbnail(path) => {
                            p.thumbnails.insert(path, image);
                        }
                        Job::Preview(picture) if p.wanted.as_ref() == Some(&picture) => {
                            l.window.set_preview(image);
                            l.need_capture.set(true);
                        }
                        Job::Preview(_) => {}
                    }
                    p.load(&l, &l.search.borrow());
                });
            })
            .is_ok();
    }

    pub fn clear(&mut self, l: &Launcher) {
        self.face = None;
        self.wanted = None;
        self.pending = false;
        self.thumbnails.clear();
        l.window.set_preview(Image::default());
    }
}
