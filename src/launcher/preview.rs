//! Decode one picture at a time. The selected preview takes priority over visible
//! thumbnails. Match completions by source so filtering can't swap pictures.
use std::{collections::HashMap, path::PathBuf, time::Duration};

use slint::{Image, Model, Rgba8Pixel, SharedPixelBuffer};

use crate::themes::{
    self,
    fx::{self, Look},
    wallpaper::{self, Source},
};
use crate::{LauncherResult, LauncherWindow};

use super::{
    Launcher, Search, launcher,
    search::{Action, Entry},
};

/// A picture the preview shows.
#[derive(Clone, PartialEq)]
pub(super) enum Picture {
    /// A wallpaper, cropped to fill.
    Wallpaper(Source),
    /// A picture shown whole, such as a copied image.
    Whole(PathBuf),
}

enum Job {
    /// The picture of a row, cut to a size.
    Thumbnail(PathBuf, (u32, u32)),
    Preview(Picture),
}

impl Job {
    /// Its pixels as RGBA rows, and their size; slow, for a thread.
    fn decode(&self) -> Option<(Vec<u8>, u32, u32)> {
        match self {
            &Job::Thumbnail(ref path, (w, h)) => Some((wallpaper::decode_cover(path, w, h)?, w, h)),
            Job::Preview(Picture::Wallpaper(source)) => Some((source.pixels(800, 450)?, 800, 450)),
            Job::Preview(Picture::Whole(path)) => {
                let picture = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?.thumbnail(800, 450).to_rgba8();
                let (w, h) = picture.dimensions();
                Some((picture.into_raw(), w, h))
            }
        }
    }
}

const DIAL: f32 = 96.0;

fn wants_faces() -> bool {
    themes::effects_can_draw() && themes::draws_wallpaper() && fx::host::frame_rate().is_some()
}

// Warm one dial per idle tick. The palette only supplies uniforms, so
// all previews using the same effect can share a program. Battery saver
// draws no effects, so warming waits until effects resume.
pub(super) fn warm_faces() {
    if !wants_faces() {
        return;
    }
    let Some(l) = launcher() else { return };
    let p = l.preview.borrow();
    if p.warmup.running() || p.warmed == fx::Theme::ALL.len() {
        return;
    }
    p.warmup.start(slint::TimerMode::Repeated, Duration::from_millis(120), || {
        let Some(l) = launcher() else { return };
        let mut p = l.preview.borrow_mut();
        if !wants_faces() {
            p.warmup.stop();
            return;
        }
        if !themes::can_prewarm() {
            return;
        }
        fx::host::prewarm_clock(Look { theme: fx::Theme::ALL[p.warmed], palette: themes::active().palette }, DIAL);
        p.warmed += 1;
        if p.warmed == fx::Theme::ALL.len() {
            p.warmup.stop();
        }
    });
}

// The picker has its own clock texture. It never changes the desktop's palette or face.
pub(super) fn attach_face(window: &LauncherWindow) -> fx::host::HostHandle {
    fx::host::attach_clock_image(
        window,
        DIAL,
        |w, image| w.set_preview_face(image),
        || {
            let l = launcher()?;
            let p = l.preview.borrow();
            p.face.as_ref().map(|_| p.faces)
        },
        || {
            let l = launcher()?;
            l.preview.borrow().face
        },
    )
}

#[derive(Default)]
pub(super) struct Preview {
    warmup: slint::Timer,
    /// How many themes' faces have been drawn once.
    warmed: usize,
    face: Option<Look>,
    // Counts the faces shown, so the clock knows when to change without comparing palettes.
    faces: u64,
    wanted: Option<Picture>,
    pending: bool,
    loading: bool,
    thumbnails: HashMap<PathBuf, Image>,
    // The selected theme and its immediate neighbors, in decode priority order.
    nearby: Vec<(Picture, Option<Image>)>,
}

/// Where a row has its picture: in place of its icon, or a theme's sky for its preview.
fn slot<'a>(row: &'a mut LauncherResult, entry: &Entry) -> &'a mut Image {
    if matches!(entry.action, Action::Theme(_)) { &mut row.sky } else { &mut row.icon }
}

fn thumbnail_size(entry: &Entry) -> (u32, u32) {
    if matches!(entry.action, Action::Theme(_)) { (248, 148) } else { (112, 66) }
}

/// Gives new rows the thumbnails already decoded, so refiltering never blanks them.
pub(super) fn reuse_thumbnails(rows: &mut [LauncherResult], shown: &[Entry]) {
    let Some(l) = launcher() else { return };
    let Ok(p) = l.preview.try_borrow() else { return };
    for (row, entry) in rows.iter_mut().zip(shown) {
        if let Some(picture) = entry.thumbnail.as_ref().and_then(|path| p.thumbnails.get(path)) {
            *slot(row, entry) = picture.clone();
        }
    }
}

pub(super) fn preview_selected(search: &Search, index: i32) {
    let Some(l) = launcher().filter(|l| l.shown.get()) else { return };
    let entry = search.shown.get(index as usize);
    let wanted = entry.and_then(|e| e.picture.clone());
    let mut p = l.preview.borrow_mut();
    // An early open can beat warm-up. Use DesktopSample's plain hands for
    // cold dials instead of blocking a launcher frame on the driver.
    let face = entry.and_then(|e| e.face).filter(|look| fx::Theme::ALL[..p.warmed].contains(&look.theme));
    if face != p.face {
        p.faces += 1;
    }
    p.face = face;
    l.window.set_has_preview_face(p.face.is_some());
    if entry.is_some_and(|e| matches!(e.action, Action::Theme(_))) && wanted.is_some() {
        let n = search.shown.len();
        let i = index as usize;
        let pictures = [i, (i + 1) % n, (i + n - 1) % n].into_iter().filter_map(|j| search.shown[j].picture.clone());
        p.keep_nearby(pictures);
    } else {
        p.nearby.clear();
    }
    if p.wanted != wanted {
        let cached = p.nearby.first().and_then(|(_, image)| image.clone());
        p.pending = wanted.is_some() && cached.is_none();
        p.wanted = wanted;
        l.window.set_preview(cached.unwrap_or_default());
        l.need_capture.set(true);
    }
    p.load(&l, search);
}

impl Preview {
    fn keep_nearby(&mut self, pictures: impl Iterator<Item = Picture>) {
        let mut old = std::mem::take(&mut self.nearby);
        for picture in pictures {
            if self.nearby.iter().any(|(key, _)| *key == picture) {
                continue;
            }
            let image = old.iter_mut().find(|(key, _)| *key == picture).and_then(|(_, image)| image.take());
            self.nearby.push((picture, image));
        }
    }

    fn next_thumbnail(&self, l: &Launcher, search: &Search) -> Option<Job> {
        for (i, entry) in search.shown.iter().enumerate() {
            let Some(path) = &entry.thumbnail else { continue };
            if !l.window.invoke_row_visible(i as i32) {
                continue;
            }
            let Some(picture) = self.thumbnails.get(path) else { return Some(Job::Thumbnail(path.clone(), thumbnail_size(entry))) };
            if let Some(mut row) = search.model.row_data(i)
                && *slot(&mut row, entry) != *picture
            {
                *slot(&mut row, entry) = picture.clone();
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
        let job = if self.pending {
            self.wanted.clone().map(Job::Preview)
        } else if let Some(job) = self.next_thumbnail(l, search) {
            Some(job)
        } else {
            self.nearby.iter().find(|(_, image)| image.is_none()).map(|(key, _)| Job::Preview(key.clone()))
        };
        let Some(job) = job else { return };
        self.pending = false;
        self.loading = std::thread::Builder::new()
            .name("launcher-preview".into())
            .spawn(move || {
                let pixels = job.decode().map(|(px, w, h)| SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&px, w, h));
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(l) = launcher() else { return };
                    let mut p = l.preview.borrow_mut();
                    p.loading = false;
                    if !l.shown.get() {
                        return;
                    }
                    let image = pixels.map(Image::from_rgba8).unwrap_or_default();
                    match job {
                        Job::Thumbnail(path, _) => {
                            p.thumbnails.insert(path, image);
                        }
                        Job::Preview(picture) => {
                            if let Some((_, slot)) = p.nearby.iter_mut().find(|(key, _)| *key == picture) {
                                *slot = Some(image.clone());
                            }
                            if p.wanted.as_ref() == Some(&picture) {
                                p.pending = false;
                                l.window.set_preview(image);
                                l.need_capture.set(true);
                            }
                        }
                    }
                    p.load(&l, &l.search.borrow());
                });
            })
            .is_ok();
    }

    pub fn clear(&mut self, l: &Launcher) {
        if self.face.take().is_some() {
            self.faces += 1;
        }
        self.wanted = None;
        self.pending = false;
        self.nearby.clear();
        self.thumbnails.clear();
        l.window.set_preview(Image::default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighboring_wallpapers_follow_their_source_when_the_list_changes() {
        let mut p = Preview::default();
        let wall = |name: &str| Picture::Wallpaper(Source::File(name.into()));
        p.keep_nearby(["fire", "air", "water"].into_iter().map(wall));
        p.nearby[1].1 = Some(Image::default());

        // A filtered two-row list has the same neighbor in both directions.
        p.keep_nearby(["air", "earth", "earth"].into_iter().map(wall));
        assert_eq!(p.nearby.len(), 2);
        assert!(p.nearby[0].0 == wall("air") && p.nearby[0].1.is_some());
        assert!(p.nearby[1].0 == wall("earth") && p.nearby[1].1.is_none());
    }
}
