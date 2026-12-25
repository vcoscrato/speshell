//! The pictures a theme's version has for the heads of the clock, launcher and weather panels,
//! loaded when a panel first shows one.
use std::{cell::RefCell, collections::BTreeMap};

use super::{
    library::{Library, Version},
    palette::{self, Palette},
};
use crate::{
    Sky,
    core::{pictures, windows},
};

#[derive(Default)]
struct Worn {
    paths: BTreeMap<&'static str, std::path::PathBuf>,
    /// The light and the dark color to write on a picture with.
    inks: [slint::Color; 2],
    loaded: BTreeMap<&'static str, Sky>,
}

thread_local! {
    static WORN: RefCell<Worn> = RefCell::default();
}

const PLACES: [&str; 3] = ["clock", "launcher", "weather"];

pub(super) fn wear(library: &Library, id: &str, version: Version, palette: &Palette) {
    let paths = PLACES.into_iter().filter_map(|place| Some((place, library.sky(id, version, place)?))).collect();
    WORN.set(Worn { paths, inks: palette.inks(), loaded: BTreeMap::new() });
    // A new name has the panels ask again.
    let name = slint::format!("{id} {}", version.name());
    windows::publish("theme.skies", move |w| w.global::<crate::Skies>().set_worn(name.clone()));
}

pub(super) fn start() {
    windows::publish("theme.sky", |w| w.global::<crate::Skies>().on_of(|_, place| sky(&place)));
}

fn sky(place: &str) -> Sky {
    WORN.with_borrow_mut(|worn| {
        let Some((&place, path)) = worn.paths.get_key_value(place) else { return Sky::default() };
        if let Some(sky) = worn.loaded.get(place) {
            return sky.clone();
        }
        let Some(sky) = load(path, worn.inks) else { return Sky::default() };
        worn.loaded.insert(place, sky.clone());
        sky
    })
}

fn load(path: &std::path::Path, inks: [slint::Color; 2]) -> Option<Sky> {
    let picture = pictures::open(path)?;
    let pixels = picture.to_rgb8()?;
    let (w, h) = (pixels.width() as usize, pixels.height() as usize);
    // The words are at the left, off the ground.
    let (mut sum, mut count) = ([0u64; 3], 0u64);
    for y in (h / 20..h * 13 / 20).step_by(8) {
        for pixel in pixels.as_slice()[y * w + w / 20..y * w + w / 2].iter().step_by(8) {
            sum = [sum[0] + pixel.r as u64, sum[1] + pixel.g as u64, sum[2] + pixel.b as u64];
            count += 1;
        }
    }
    let [r, g, b] = sum.map(|s| (s / count.max(1)) as u8);
    let ink = palette::ink_on(slint::Color::from_rgb_u8(r, g, b), inks);
    Some(Sky { picture, ink, shown: true })
}
