//! The built-in themes and the effects each one provides.

/// Makes `Theme` from the list in themes/mod.rs: each theme's name, folder and wallpaper painting.
macro_rules! themes {
    ($($variant:ident => $module:ident, $painting:literal;)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Theme { $($variant),+ }

        impl Theme {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            pub fn named(name: &str) -> Option<Self> {
                match name {
                    $(stringify!($module) => Some(Self::$variant),)+
                    _ => None,
                }
            }

            pub fn id(self) -> &'static str {
                match self { $(Self::$variant => stringify!($module)),+ }
            }

            /// Its mark, an SVG picture.
            fn emblem(self) -> &'static [u8] {
                match self { $(Self::$variant => include_bytes!(concat!(stringify!($module), "/emblem.svg"))),+ }
            }

            /// Its shaders and the ones all themes share.
            pub fn shaders(self) -> impl Iterator<Item = &'static fx::shader::Source> {
                let own = match self { $(Self::$variant => $module::SHADERS),+ };
                fx::SHADERS.iter().chain(own).copied()
            }

            /// Its clock face's shader.
            pub fn clock(self) -> &'static fx::shader::Source {
                match self { $(Self::$variant => <$module::Clock as fx::Shader>::SOURCE),+ }
            }

            /// Its wallpaper painting's name and shader.
            #[cfg(feature = "paint")]
            pub fn painting(self) -> (&'static str, &'static str) {
                match self { $(Self::$variant => ($painting, include_str!(concat!(stringify!($module), "/shaders/", $painting, ".frag")))),+ }
            }

            /// The colors it mixes for itself.
            pub fn colors(self) -> &'static fx::shader::Colors {
                match self { $(Self::$variant => &$module::COLORS),+ }
            }

            pub fn knob(self, hand: &fx::knob::Hand) -> Box<dyn fx::knob::KnobEffect> {
                match self { $(Self::$variant => Box::new($module::knob(hand))),+ }
            }
        }

        /// A theme's effects in a palette's colors.
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct Look {
            pub theme: Theme,
            pub palette: palette::Palette,
        }

        impl Look {
            pub fn clock_face(self, x: f32, y: f32, size: f32) -> fx::stage::Face {
                match self.theme { $(Theme::$variant => fx::stage::Face::new::<$module::Clock>(self, x, y, size)),+ }
            }

            pub fn interactions(self, clock: fx::clock::EffectClock) -> Box<dyn fx::InteractionEffect> {
                match self.theme { $(Theme::$variant => Box::new($module::interactions(self, clock))),+ }
            }

            pub fn launcher_transition(self, rect: fx::Rect, radius: f32, clock: fx::clock::EffectClock) -> Box<dyn fx::LauncherEffect> {
                match self.theme { $(Theme::$variant => Box::new(fx::stage::Launcher::new(self, rect, radius, $module::launcher_transition(rect, radius, clock)))),+ }
            }

            pub fn wallpaper_transition(
                self,
                size: (f32, f32),
                outgoing: fx::Texture,
                incoming: &Rc<fx::Texture>,
                clock: fx::clock::EffectClock,
            ) -> Box<dyn fx::Effect> {
                match self.theme { $(Theme::$variant => Box::new(fx::stage::Wallpaper::new(self, $module::wallpaper_transition(size, outgoing, incoming, clock)))),+ }
            }
        }
    };
}
pub(crate) use themes;
