//! The themes whose effects are ported, by the name SPESHELL_FX gives: each one's parts,
//! as EffectsService loads a theme's LauncherTransition.qml, Clock.qml, and Backdrop.qml.
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::gpu::Texture;
use crate::themes::fx::item::Rect;
use crate::themes::fx::knob::{Hand, KnobEffect};
use crate::themes::fx::palette::Palette;
use crate::themes::fx::target::{ClockEffect, Effect, InteractionEffect, LauncherEffect};
use crate::themes::{air, christmas, cosmos, earth, fire, relampago, sugar, water};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Cosmos,
    Christmas,
    Air,
    Water,
    Fire,
    Earth,
    Relampago,
    Sugar,
}

impl Theme {
    pub fn named(name: &str) -> Option<Theme> {
        match name {
            "cosmos" => Some(Theme::Cosmos),
            "christmas" => Some(Theme::Christmas),
            "air" => Some(Theme::Air),
            "water" => Some(Theme::Water),
            "fire" => Some(Theme::Fire),
            "earth" => Some(Theme::Earth),
            "relampago" => Some(Theme::Relampago),
            "sugar" => Some(Theme::Sugar),
            _ => None,
        }
    }

    /// The theme's folder under shell/themes.
    pub fn id(self) -> &'static str {
        match self {
            Theme::Cosmos => "cosmos",
            Theme::Christmas => "christmas",
            Theme::Air => "air",
            Theme::Water => "water",
            Theme::Fire => "fire",
            Theme::Earth => "earth",
            Theme::Relampago => "relampago",
            Theme::Sugar => "sugar",
        }
    }

    pub fn launcher_transition(self, palette: &Palette, panel_rect: Rect, panel_radius: f32, clock: EffectClock) -> Box<dyn LauncherEffect> {
        match self {
            Theme::Cosmos => Box::new(cosmos::LauncherTransition::new(palette, panel_rect, panel_radius, clock)),
            Theme::Christmas => Box::new(christmas::LauncherTransition::new(palette, panel_rect, panel_radius, clock)),
            Theme::Air => Box::new(air::LauncherTransition::new(palette, panel_rect, clock)),
            Theme::Water => Box::new(water::LauncherTransition::new(palette, panel_rect, panel_radius, clock)),
            Theme::Fire => Box::new(fire::LauncherTransition::new(palette, panel_rect, panel_radius, clock)),
            Theme::Earth => Box::new(earth::LauncherTransition::new(palette, panel_rect, panel_radius, clock)),
            Theme::Relampago => Box::new(relampago::LauncherTransition::new(palette, panel_rect, panel_radius, clock)),
            Theme::Sugar => Box::new(sugar::LauncherTransition::new(palette, panel_rect, panel_radius, clock)),
        }
    }

    /// A clock face whose square sits at `x`, `y` on its target, `size` px wide.
    pub fn clock_face(self, palette: &Palette, x: f32, y: f32, size: f32) -> Box<dyn ClockEffect> {
        match self {
            Theme::Cosmos => Box::new(cosmos::clock_face(palette, x, y, size)),
            Theme::Christmas => Box::new(christmas::clock_face(palette, x, y, size)),
            Theme::Air => Box::new(air::clock_face(palette, x, y, size)),
            Theme::Water => Box::new(water::clock_face(palette, x, y, size)),
            Theme::Fire => Box::new(fire::clock_face(palette, x, y, size)),
            Theme::Earth => Box::new(earth::clock_face(palette, x, y, size)),
            Theme::Relampago => Box::new(relampago::clock_face(palette, x, y, size)),
            Theme::Sugar => Box::new(sugar::clock_face(palette, x, y, size)),
        }
    }

    /// The theme's wallpaper transition over a screen `width` × `height` logical px: it carries
    /// `outgoing` away over the new wallpaper drawn beneath it, which some of them sample too
    /// (`incoming`, made only for those). It is finished once the old wallpaper is gone.
    pub fn wallpaper_transition(
        self,
        palette: &Palette,
        width: f32,
        height: f32,
        outgoing: Texture,
        incoming: impl FnOnce() -> Texture,
        clock: EffectClock,
    ) -> Box<dyn Effect> {
        match self {
            Theme::Cosmos => Box::new(cosmos::WallpaperTransition::new(palette, width, height, outgoing, clock)),
            Theme::Christmas => Box::new(christmas::WallpaperTransition::new(palette, width, height, outgoing, incoming(), &christmas::Picks::random(), clock)),
            Theme::Air => Box::new(air::WallpaperTransition::new(palette, width, height, outgoing, clock)),
            Theme::Water => Box::new(water::WallpaperTransition::new(palette, width, height, outgoing, incoming(), clock)),
            Theme::Fire => Box::new(fire::WallpaperTransition::new(palette, width, height, outgoing, clock)),
            Theme::Earth => Box::new(earth::WallpaperTransition::new(palette, width, height, outgoing, clock)),
            Theme::Relampago => Box::new(relampago::WallpaperTransition::new(palette, width, height, outgoing, clock)),
            Theme::Sugar => Box::new(sugar::WallpaperTransition::new(palette, width, height, outgoing, clock)),
        }
    }

    /// The knob on a slider's or a switch's thumb, as `hand` has the control at first.
    pub fn knob(self, palette: &Palette, hand: &Hand) -> Box<dyn KnobEffect> {
        match self {
            Theme::Cosmos => Box::new(cosmos::Knob::new(palette, hand)),
            Theme::Christmas => Box::new(christmas::Knob::new(palette, hand)),
            Theme::Air => Box::new(air::Knob::new(palette, hand)),
            Theme::Water => Box::new(water::Knob::new(palette, hand)),
            Theme::Fire => Box::new(fire::Knob::new(palette, hand)),
            Theme::Earth => Box::new(earth::Knob::new(palette, hand)),
            Theme::Relampago => Box::new(relampago::Knob::new(palette, hand)),
            Theme::Sugar => Box::new(sugar::Knob::new(palette, hand)),
        }
    }

    /// The effects on the controls of a window, their clock made like `clock`.
    pub fn interactions(self, palette: &Palette, clock: EffectClock) -> Box<dyn InteractionEffect> {
        match self {
            Theme::Cosmos => Box::new(cosmos::Interactions::new(palette, clock)),
            Theme::Christmas => Box::new(christmas::Interactions::new(palette, clock)),
            Theme::Air => Box::new(air::Interactions::new(palette, clock)),
            Theme::Water => Box::new(water::Interactions::new(palette, clock)),
            Theme::Fire => Box::new(fire::Interactions::new(palette, clock)),
            Theme::Earth => Box::new(earth::Interactions::new(palette, clock)),
            Theme::Relampago => Box::new(relampago::Interactions::new(palette, clock)),
            Theme::Sugar => Box::new(sugar::Interactions::new(palette, clock)),
        }
    }

    pub fn backdrop(self, palette: &Palette, width: f32, height: f32) -> Box<dyn Effect> {
        match self {
            Theme::Cosmos => Box::new(cosmos::backdrop(palette, width, height)),
            Theme::Christmas => Box::new(christmas::backdrop(palette, width, height)),
            Theme::Air => Box::new(air::backdrop(palette, width, height)),
            Theme::Water => Box::new(water::backdrop(palette, width, height)),
            Theme::Fire => Box::new(fire::backdrop(palette, width, height)),
            Theme::Earth => Box::new(earth::backdrop(palette, width, height)),
            Theme::Relampago => Box::new(relampago::backdrop(palette, width, height)),
            Theme::Sugar => Box::new(sugar::backdrop(palette, width, height)),
        }
    }
}
