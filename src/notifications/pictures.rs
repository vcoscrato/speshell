//! The picture of a notification, and the app it came from.

use std::{collections::HashSet, path::PathBuf, rc::Rc, time::Duration};

use slint::Image;

use super::{Note, State, refresh, server::Picture, with};
use crate::core::{
    apps::{self, App},
    compositor, icon_theme, paths,
    pictures::{self, Decoded},
    spawn,
};

/// How large they are kept, and how many.
const PICTURE: u32 = 64;
const PICTURES_KEPT: usize = 256;

/// The app a notification came from, once it is found.
pub(super) fn entry(state: &State, n: &Note) -> Option<Rc<App>> {
    if n.notice() {
        return None;
    }
    n.names.iter().find_map(|name| state.entries.get(name).cloned().flatten()).filter(|e| e.id != "speshell")
}

fn resolve(name: &str) -> Option<PathBuf> {
    match paths::from_file_url(name) {
        Some(path) => Some(path).filter(|p| p.is_file()),
        None => icon_theme::find(name, apps::ICON_PX, None),
    }
}

fn load_pixels(width: u32, height: u32, rowstride: usize, alpha: bool, data: &[u8]) -> Option<Decoded> {
    let channels = if alpha { 4 } else { 3 };
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for row in data.chunks(rowstride).take(height as usize) {
        for px in row[..(width as usize * channels).min(row.len())].chunks_exact(channels) {
            rgba.extend_from_slice(&px[..3]);
            rgba.push(if alpha { px[3] } else { 255 });
        }
    }
    Some(pictures::pixels(image::RgbaImage::from_raw(width, height, rgba)?, PICTURE))
}

/// Finds the first of these there is, for the notification with that key. A lower rank goes before a higher one.
pub(super) fn fetch(key: &str, sources: Vec<Picture>, rank: u8) {
    if sources.is_empty() {
        return;
    }
    let slot = (key.to_string(), rank);
    if let Some(Picture::Named(name)) = sources.first()
        && let Some(image) = with(|s| s.pictures.get(name).cloned())
    {
        with(|s| s.fetching.remove(&slot));
        return set(key, image, rank);
    }
    let fetch = {
        let slot = slot.clone();
        spawn(async move {
            let found = blocking::unblock(move || {
                sources.iter().find_map(|source| match source {
                    Picture::Pixels { width, height, rowstride, alpha, data } => load_pixels(*width, *height, *rowstride, *alpha, data).map(|f| (None, f)),
                    Picture::Named(name) => resolve(name).and_then(|p| pictures::decode_file(&p, PICTURE)).map(|f| (Some(name.clone()), f)),
                })
            })
            .await;
            with(|s| s.fetching.remove(&slot));
            let Some((name, Some(image))) = found.map(|(name, decoded)| (name, decoded.into_image())) else { return };
            if let Some(name) = name {
                with(|s| {
                    if s.pictures.len() >= PICTURES_KEPT {
                        s.pictures.clear();
                    }
                    s.pictures.insert(name, image.clone())
                });
            }
            set(&slot.0, image, rank);
        })
    };
    with(|s| s.fetching.insert(slot, fetch));
}

fn set(key: &str, image: Image, rank: u8) {
    let changed = with(|s| {
        let mut changed = false;
        for n in s.history.iter_mut().filter(|n| n.key == key).chain(s.toasts.iter_mut().filter(|t| t.note.key == key).map(|t| &mut t.note)) {
            if n.picture.as_ref().is_none_or(|(_, r)| rank <= *r) {
                n.picture = Some((image.clone(), rank));
                changed = true;
            }
        }
        changed
    });
    if changed {
        refresh(key);
    }
}

/// Looks up the apps behind names that are new.
pub(super) fn find_entries(names: &[String]) {
    let new: Vec<String> = with(|s| {
        let new: Vec<_> = names.iter().filter(|n| !s.entries.contains_key(*n)).cloned().collect();
        s.entries.extend(new.iter().map(|n| (n.clone(), None)));
        new
    });
    if new.is_empty() {
        return;
    }
    let _ = slint::spawn_local(async move {
        let apps = apps::current().await;
        for name in new {
            match apps::match_entry(&apps, &name) {
                Some(i) => found_entry(name, apps[i].clone()),
                // It may be installed later.
                None => with(|s| _ = s.entries.remove(&name)),
            }
        }
    });
}

fn found_entry(name: String, found: App) {
    let keys: Vec<(String, Option<String>)> = with(|s| {
        s.entries.insert(name.clone(), Some(Rc::new(found)));
        let mut seen = HashSet::new();
        s.history
            .iter()
            .chain(s.toasts.iter().map(|t| &t.note))
            .filter(|n| n.names.contains(&name) && seen.insert(n.key.clone()))
            .map(|n| (n.key.clone(), entry(s, n).filter(|_| n.picture.is_none()).map(|e| e.icon.clone()).filter(|i| !i.is_empty())))
            .collect()
    });
    for (key, icon) in keys {
        refresh(&key);
        if let Some(icon) = icon {
            fetch(&key, vec![Picture::Named(icon)], 1);
        }
    }
}

/// Brings an app forward. After an action it has a moment to come by itself, and is only launched when it hides in the tray.
pub(super) fn go_to(app: Rc<App>, after_action: bool) {
    let _ = slint::spawn_local(async move {
        let classes: Vec<String> = [app.id.clone(), app.wm_class.clone()].into_iter().filter(|c| !c.is_empty()).collect();
        if compositor::focus_app(&classes).await {
            return;
        }
        if !after_action {
            app.launch();
            return;
        }
        async_io::Timer::after(Duration::from_millis(1500)).await;
        if compositor::focus_app(&classes).await {
            return;
        }
        if crate::bar::tray::is_hidden_app(&app).await {
            app.launch();
        }
    });
}
