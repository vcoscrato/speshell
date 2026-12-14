//! Built-in themes and the effects each one provides.
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::gpu::Texture;
use crate::themes::fx::item::Rect;
use crate::themes::fx::knob::{Hand, KnobEffect};
use crate::themes::fx::palette::Palette;
use crate::themes::fx::stage::{BackdropStage, Face};
use crate::themes::fx::target::{Effect, InteractionEffect, LauncherEffect};

// Each module supplies the same five constructors. Wallpaper transitions
// below differ in which textures they sample.
macro_rules! themes {
    ($($variant:ident => $module:ident),+ $(,)?) => {
        use crate::themes::{$($module),+};

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Theme { $($variant),+ }

        impl Theme {
            pub fn named(name: &str) -> Option<Self> {
                match name {
                    $(stringify!($module) => Some(Self::$variant),)+
                    _ => None,
                }
            }

            pub fn id(self) -> &'static str {
                match self { $(Self::$variant => stringify!($module)),+ }
            }

            pub fn clock_face(self, palette: &Palette, x: f32, y: f32, size: f32) -> Face {
                match self { $(Self::$variant => $module::clock_face(palette, x, y, size)),+ }
            }

            pub fn backdrop(self, palette: &Palette, width: f32, height: f32) -> BackdropStage {
                match self { $(Self::$variant => $module::backdrop(palette, width, height)),+ }
            }

            pub fn knob(self, palette: &Palette, hand: &Hand) -> Box<dyn KnobEffect> {
                match self { $(Self::$variant => Box::new($module::Knob::new(palette, hand))),+ }
            }

            pub fn interactions(self, palette: &Palette, clock: EffectClock) -> Box<dyn InteractionEffect> {
                match self { $(Self::$variant => Box::new($module::Interactions::new(palette, clock))),+ }
            }

            pub fn launcher_transition(self, palette: &Palette, rect: Rect, radius: f32, clock: EffectClock) -> Box<dyn LauncherEffect> {
                match self { $(Self::$variant => Box::new($module::LauncherTransition::new(palette, rect, radius, clock))),+ }
            }
        }
    };
}

themes! {
    Cosmos => cosmos,
    Christmas => christmas,
    Air => air,
    Water => water,
    Fire => fire,
    Earth => earth,
    Relampago => relampago,
    Sugar => sugar,
}

impl Theme {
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
}
