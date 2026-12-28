//! Colors shared by Slint, the theme effects, the greeter and matugen.
use std::sync::LazyLock;

use serde_json::{Map, Value, json};
use slint::Color;

use crate::core::settings::Ini;

/// Declares the palette by the names theme.ini, matugen and the effects' shaders give its colors.
macro_rules! palette {
    ($($name:ident)+) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq)]
        pub struct Palette { $(pub $name: Color),+ }

        impl Palette {
            pub fn colors(&self) -> impl Iterator<Item = (&'static str, Color)> {
                [$((stringify!($name), self.$name)),+].into_iter()
            }

            fn color_mut(&mut self, name: &str) -> Option<&mut Color> {
                match name {
                    $(stringify!($name) => Some(&mut self.$name),)+
                    _ => None,
                }
            }
        }

        /// The palette as the effects' shaders see it: `theme.accent`.
        pub const GLSL: &str = concat!("struct Palette { ", $("vec3 ", stringify!($name), "; ",)+ "};");
    };
}

palette! {
    base mantle crust surface0 surface1 surface2 overlay0 text subtext0 subtext1
    red peach yellow green teal sky blue pink rosewater accent highlight mark
}

static COSMOS: LazyLock<Palette> = LazyLock::new(|| {
    let mut cosmos = Palette::default();
    for (name, value, _) in Ini::read(include_str!("../../shell/themes/cosmos/theme.ini")).section("Colors") {
        if let (Some(color), Some(value)) = (cosmos.color_mut(name), parse_hex(value)) {
            *color = value;
        }
    }
    cosmos
});

pub(super) fn known(name: &str) -> bool {
    Palette::default().color_mut(name).is_some()
}

/// A color written as #rrggbb.
pub fn parse_hex(text: &str) -> Option<Color> {
    let digits = text.strip_prefix('#').filter(|d| d.len() == 6 && d.bytes().all(|b| b.is_ascii_hexdigit()))?;
    u32::from_str_radix(digits, 16).ok().map(|n| Color::from_argb_encoded(0xff00_0000 | n))
}

fn hex(c: Color) -> String {
    format!("#{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue())
}

/// The palette with these colors, and Cosmos's where one is missing. The accent follows peach; the
/// highlight, for words in the accent on a panel, follows the accent; and the mark, for small
/// things that stand out beside the accent, the sky.
pub fn from_colors<'a>(named: impl IntoIterator<Item = (&'a str, &'a str)>) -> Palette {
    let (mut palette, mut accent, mut highlight, mut mark) = (*COSMOS, None, None, None);
    for (name, value) in named {
        if let (Some(color), Some(value)) = (palette.color_mut(name), parse_hex(value)) {
            *color = value;
            match name {
                "accent" => accent = Some(value),
                "peach" => accent = accent.or(Some(value)),
                "highlight" => highlight = Some(value),
                "mark" => mark = Some(value),
                _ => {}
            }
        }
    }
    palette.accent = accent.unwrap_or(palette.accent);
    palette.highlight = highlight.unwrap_or_else(|| readable(palette.accent, palette.base, palette.text));
    palette.mark = mark.unwrap_or_else(|| readable(palette.sky, palette.base, palette.text));
    palette
}

/// The color, or the nearest one toward the text that reads on the panel.
fn readable(color: Color, base: Color, text: Color) -> Color {
    (0..10).map(|i| mix(color, text, i as f32 / 10.0)).find(|c| contrast(*c, base) >= 4.5).unwrap_or(text)
}

const WHITE: Color = Color::from_rgb_u8(255, 255, 255);

impl Palette {
    /// Whether it writes dark on light.
    pub fn is_light(&self) -> bool {
        luminance(self.base) > luminance(self.text)
    }

    /// What is written on a fill of the accent.
    fn on_accent(&self) -> Color {
        readable_on(self.accent, if self.is_light() { mix(self.base, WHITE, 0.75) } else { self.crust }, self.text)
    }

    /// The sun and moon among the panels' weather, as deep a yellow as shows there.
    fn sun(&self) -> Color {
        let deeper = (0..10).map(|i| i as f32 / 10.0);
        let mut yellows = deeper.clone().map(|by| mix(self.yellow, self.peach, by)).chain(deeper.map(|by| mix(self.peach, self.text, by)));
        yellows.find(|c| contrast(*c, self.base) >= 1.9).unwrap_or(self.text)
    }

    fn cloud(&self) -> Color {
        match luminance(self.base) {
            _ if !self.is_light() => self.text,
            // White shows on a mid tone, but not on a pale one.
            base if base < 0.6 => mix(self.base, WHITE, 0.82),
            _ => mix(mix(self.surface2, self.overlay0, 0.5), self.sky, 0.4),
        }
    }

    /// The light and the dark color to write on a picture with.
    pub fn inks(&self) -> [Color; 2] {
        if self.is_light() { [WHITE, self.text] } else { [self.text, self.crust] }
    }

    /// The palette as the effects paint with it. They draw things, which have dark outlines and
    /// white highlights whatever the panels' colors.
    pub fn for_effects(&self) -> Palette {
        if !self.is_light() {
            return *self;
        }
        let ink = self.text;
        Palette {
            crust: mix(Color::from_rgb_u8(0, 0, 0), ink, 0.72),
            overlay0: mix(ink, self.surface2, 0.62),
            subtext0: mix(WHITE, self.surface2, 0.65),
            subtext1: mix(WHITE, self.surface2, 0.3),
            text: WHITE,
            ..*self
        }
    }
}

pub fn alpha(c: Color, a: f32) -> Color {
    Color::from_argb_u8((a * 255.0).round() as u8, c.red(), c.green(), c.blue())
}

pub fn mix(first: Color, second: Color, amount: f32) -> Color {
    let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * amount).round() as u8;
    Color::from_rgb_u8(m(first.red(), second.red()), m(first.green(), second.green()), m(first.blue(), second.blue()))
}

fn luminance(c: Color) -> f64 {
    let lin = |v: u8| {
        let s = v as f64 / 255.0;
        if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(c.red()) + 0.7152 * lin(c.green()) + 0.0722 * lin(c.blue())
}

fn contrast(a: Color, b: Color) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// The one of two `inks`, light and dark, for a picture of this average color. Light words read on a
/// brighter picture than their contrast says.
pub fn ink_on(picture: Color, inks: [Color; 2]) -> Color {
    inks[(luminance(picture) > 0.4) as usize]
}

pub fn readable_on(fill: Color, first: Color, second: Color) -> Color {
    if contrast(fill, first) >= contrast(fill, second) { first } else { second }
}

/// Names the Theme global's colors once: what each is in a palette, and its setter.
macro_rules! roles {
    ($p:ident, $reads:ident; $($set:ident => $color:expr),+ $(,)?) => {
        const ROLES: usize = [$(stringify!($set)),+].len();

        /// What a palette gives each of the Theme global's colors.
        pub fn roles($p: &Palette) -> Roles {
            let $reads = |color| readable(color, $p.base, $p.text);
            [$($color),+]
        }

        pub fn apply(theme: &crate::Theme, roles: &Roles) {
            let mut roles = roles.iter();
            $(theme.$set(*roles.next().expect("a color for each role"));)+
        }
    };
}

pub type Roles = [Color; ROLES];

roles! { p, reads;
    set_bg => p.base, set_mantle => p.mantle, set_crust => p.crust, set_card => p.surface0,
    set_card_hover => p.surface1, set_surface2 => p.surface2, set_overlay => p.overlay0, set_text => p.text,
    set_subtext => p.subtext0, set_subtext_bright => p.subtext1,
    set_card_subtext => readable(p.subtext0, p.surface0, p.text), set_accent => p.accent,
    set_highlight => p.highlight, set_mark => p.mark, set_sun => p.sun(), set_cloud => p.cloud(), set_text_on_accent => p.on_accent(),
    set_success => reads(p.green), set_warning => reads(p.yellow), set_error => reads(p.red),
    set_control_fill => alpha(p.surface2, 0.4), set_track_fill => alpha(p.surface2, 0.5), set_hairline => p.surface2,
    set_shadow => if p.is_light() { alpha(p.text, 0.36) } else { alpha(Color::from_rgb_u8(0, 0, 0), 0.45) }, set_dim => alpha(p.crust, 0.30),
}

/// The colors `t` of the way from some to others.
pub fn blend(from: &Roles, to: &Roles, t: f32) -> Roles {
    std::array::from_fn(|i| to[i].mix(&from[i], t))
}

/// Export named colors, tints, Material roles and base16 for matugen.
pub fn app_palette(p: &Palette) -> (String, bool) {
    let dark = !p.is_light();
    let deep = if dark { p.crust } else { p.text };
    let bright = if dark { p.text } else { p.base };
    // Apps write in the hues, which on a light panel only read once deepened.
    let hue = |c: Color| if dark { c } else { readable(c, p.base, p.text) };
    let slot = |c: Color| json!({ "default": { "color": hex(c) }, "dark": { "color": hex(c) }, "light": { "color": hex(c) } });

    let mut colors: Map<String, Value> = p.colors().map(|(name, c)| (name.into(), slot(c))).collect();
    let mut set = |name: String, c: Color| colors.insert(name, slot(c));
    for (name, hue) in p.colors() {
        if ["red", "peach", "yellow", "green", "teal", "sky", "blue", "pink", "accent"].contains(&name) {
            for percent in [15, 30, 50] {
                set(format!("{name}_{percent}"), mix(p.base, hue, percent as f32 / 100.0));
            }
        }
    }
    for (role, c) in [
        // Chromium darkens a tab strip that a white tab wouldn't show on, and turns cream orange.
        ("frame", if contrast(p.base, WHITE) < 1.3 { p.surface0 } else { p.base }),
        ("source_color", p.accent),
        ("surface_tint", p.accent),
        ("background", p.base),
        ("surface", p.base),
        ("surface_dim", p.base),
        ("surface_bright", p.surface1),
        ("surface_container_lowest", p.crust),
        ("surface_container_low", p.mantle),
        ("surface_container", p.surface0),
        ("surface_container_high", p.surface1),
        ("surface_container_highest", p.surface2),
        ("surface_variant", p.surface0),
        ("on_background", p.text),
        ("on_surface", p.text),
        ("on_surface_variant", p.subtext0),
        ("outline", p.overlay0),
        ("outline_variant", p.surface1),
        ("inverse_surface", p.text),
        ("inverse_on_surface", p.base),
        ("inverse_primary", mix(p.accent, deep, 0.4)),
        ("shadow", Color::from_rgb_u8(0, 0, 0)),
        ("scrim", Color::from_rgb_u8(0, 0, 0)),
    ] {
        set(role.into(), c);
    }
    for (role, fill) in [("primary", p.accent), ("secondary", p.blue), ("tertiary", p.pink), ("error", p.red)] {
        set(role.into(), fill);
        set(format!("on_{role}"), readable_on(fill, bright, deep));
        set(format!("{role}_container"), mix(p.base, fill, 0.3));
        set(format!("on_{role}_container"), p.text);
        if role != "error" {
            set(format!("{role}_fixed"), mix(fill, p.text, 0.6));
            set(format!("{role}_fixed_dim"), mix(fill, p.text, 0.3));
            set(format!("on_{role}_fixed"), deep);
            set(format!("on_{role}_fixed_variant"), mix(deep, fill, 0.4));
        }
    }
    let base16 = [
        p.base,
        p.mantle,
        p.surface0,
        p.surface1,
        p.surface2,
        p.text,
        p.rosewater,
        p.subtext1,
        hue(p.red),
        hue(p.peach),
        hue(p.yellow),
        hue(p.green),
        hue(p.teal),
        hue(p.blue),
        hue(p.pink),
        hue(p.accent),
    ];
    let base16: Map<String, Value> = base16.iter().enumerate().map(|(i, c)| (format!("base0{i:x}"), slot(*c))).collect();
    let root = json!({ "mode": if dark { "dark" } else { "light" }, "is_dark_mode": dark, "colors": colors, "base16": base16 });
    (serde_json::to_string_pretty(&root).unwrap_or_default(), dark)
}
