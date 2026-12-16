//! Built-in themes and the effects each one provides.
use std::rc::Rc;

use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::gpu::Texture;
use crate::themes::fx::item::Rect;
use crate::themes::fx::knob::{Hand, KnobEffect};
use crate::themes::fx::palette::Palette;
use crate::themes::fx::stage::Face;
use crate::themes::fx::target::{Effect, InteractionEffect, LauncherEffect};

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

            pub fn knob(self, palette: &Palette, hand: &Hand) -> Box<dyn KnobEffect> {
                match self { $(Self::$variant => Box::new($module::knob(palette, hand))),+ }
            }

            pub fn interactions(self, palette: &Palette, clock: EffectClock) -> Box<dyn InteractionEffect> {
                match self { $(Self::$variant => Box::new($module::interactions(palette, clock))),+ }
            }

            pub fn launcher_transition(self, palette: &Palette, rect: Rect, radius: f32, clock: EffectClock) -> Box<dyn LauncherEffect> {
                match self { $(Self::$variant => Box::new($module::launcher_transition(palette, rect, radius, clock))),+ }
            }

            pub fn wallpaper_transition(
                self,
                palette: &Palette,
                width: f32,
                height: f32,
                outgoing: Texture,
                incoming: &Rc<Texture>,
                clock: EffectClock,
            ) -> Box<dyn Effect> {
                match self { $(Self::$variant => Box::new($module::wallpaper_transition(palette, width, height, outgoing, incoming, clock))),+ }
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
