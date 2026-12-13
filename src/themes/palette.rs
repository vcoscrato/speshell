//! Colors shared by Slint, the theme effects, the greeter and matugen.

use std::{rc::Rc, sync::LazyLock};

use slint::Color;

use crate::core::settings::Ini;

// The shipped palette defines both the accepted names and their defaults, even if
// a user overrides Cosmos or the installed theme folder is missing.
static COSMOS: LazyLock<Ini> = LazyLock::new(|| Ini::read(include_str!("../../shell/themes/cosmos/theme.ini")));

pub(super) fn known(key: &str) -> bool {
    !COSMOS.value("Colors", key).is_empty()
}

pub(super) fn valid_hex(value: &str) -> bool {
    value.len() == 7 && value.starts_with('#') && value[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

struct Swatch {
    key: &'static str,
    hex: String,
    color: Color,
}

#[derive(Clone)]
pub struct Palette(Rc<[Swatch]>);

impl Palette {
    pub fn get(&self, key: &str) -> Color {
        self.0.iter().find(|c| c.key == key).map_or(Color::from_rgb_u8(255, 0, 255), |c| c.color)
    }

    fn hex(&self, key: &str) -> &str {
        self.0.iter().find(|c| c.key == key).map_or("#000000", |c| &c.hex)
    }
}

fn rgb(hex: &str) -> [f64; 3] {
    let n = u32::from_str_radix(hex.get(1..7).unwrap_or("000000"), 16).unwrap_or(0);
    [((n >> 16) & 255) as f64, ((n >> 8) & 255) as f64, (n & 255) as f64]
}

fn color(hex: &str) -> Color {
    let [r, g, b] = rgb(hex);
    Color::from_rgb_u8(r as u8, g as u8, b as u8)
}

/// A theme or greeter snapshot overrides the shipped colors. When the accent is
/// omitted it follows the theme's peach, including a custom peach.
pub fn from_colors<'a>(named: impl IntoIterator<Item = (&'a str, &'a str)>) -> Palette {
    let colors: Vec<_> = named.into_iter().filter(|(_, v)| valid_hex(v)).collect();
    let own = |key: &str| colors.iter().find(|(k, _)| *k == key).map(|(_, value)| *value);
    let swatches = COSMOS.section("Colors").map(|(key, default, _)| {
        let fallback = if key == "accent" { own("peach").unwrap_or(default) } else { default };
        let hex = own(key).unwrap_or(fallback);
        Swatch { key, hex: hex.into(), color: color(hex) }
    });
    Palette(swatches.collect())
}

pub fn alpha(c: Color, a: f32) -> Color {
    Color::from_argb_u8((a * 255.0).round() as u8, c.red(), c.green(), c.blue())
}

/// An opaque blend from the first color to the second.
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

/// WCAG contrast ratio of two colors, 1 to 21.
fn contrast(a: Color, b: Color) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Of `first` and `second`, the one that reads better on `fill`; `first` on a tie.
pub fn readable_on(fill: Color, first: Color, second: Color) -> Color {
    if contrast(fill, first) >= contrast(fill, second) { first } else { second }
}

/// Applies a palette to the UI's Theme global.
pub fn apply(theme: &crate::Theme, p: &Palette) {
    let overlay = p.get("overlay0");
    let accent = p.get("accent");
    let surface2 = p.get("surface2");
    let crust = p.get("crust");
    let text = p.get("text");
    theme.set_bg(p.get("base"));
    theme.set_mantle(p.get("mantle"));
    theme.set_crust(crust);
    theme.set_card(p.get("surface0"));
    theme.set_card_hover(p.get("surface1"));
    theme.set_surface2(surface2);
    theme.set_overlay(overlay);
    theme.set_text(text);
    theme.set_subtext(p.get("subtext0"));
    theme.set_subtext_bright(p.get("subtext1"));
    theme.set_accent(accent);
    theme.set_text_on_accent(readable_on(accent, crust, text));
    theme.set_success(p.get("green"));
    theme.set_warning(p.get("yellow"));
    theme.set_error(p.get("red"));
    theme.set_sky(p.get("sky"));
    theme.set_control_fill(alpha(overlay, 0.12));
    theme.set_control_border(alpha(overlay, 0.24));
    theme.set_selected_fill(alpha(accent, 0.12));
    theme.set_selected_border(alpha(accent, 0.45));
    theme.set_separator(alpha(surface2, 0.72));
    theme.set_frame(mix(surface2, overlay, 0.12));
    theme.set_track_fill(alpha(surface2, 0.5));
    theme.set_dim(alpha(crust, 0.30));
}

/// Blend in double precision to keep the exported palette stable.
fn mix_hex(from: &str, to: &str, amount: f64) -> String {
    let (a, b) = (rgb(from), rgb(to));
    let channel = |i: usize| (a[i] + (b[i] - a[i]) * amount + 0.5).floor() as u8;
    format!("#{:02x}{:02x}{:02x}", channel(0), channel(1), channel(2))
}

/// Export named colors, tints, Material roles and base16 for matugen. Each theme
/// has a single palette, so dark, light and default all use the same values.
pub fn app_palette(p: &Palette) -> (String, bool) {
    let h = |key: &str| p.hex(key).to_string();
    let dark = luminance(p.get("base")) < 0.5;
    // The palette's ends, for text on filled colors.
    let deep = if dark { h("crust") } else { h("text") };
    let bright = if dark { h("text") } else { h("base") };
    let on = |fill: &str| if contrast(color(fill), color(&bright)) >= contrast(color(fill), color(&deep)) { bright.clone() } else { deep.clone() };
    let mut roles: Vec<(String, String)> = [
        ("source_color", h("accent")),
        ("surface_tint", h("accent")),
        ("primary", h("accent")),
        ("secondary", h("blue")),
        ("tertiary", h("pink")),
        ("error", h("red")),
        ("background", h("base")),
        ("surface", h("base")),
        ("surface_dim", h("base")),
        ("surface_bright", h("surface1")),
        ("surface_container_lowest", h("crust")),
        ("surface_container_low", h("mantle")),
        ("surface_container", h("surface0")),
        ("surface_container_high", h("surface1")),
        ("surface_container_highest", h("surface2")),
        ("surface_variant", h("surface0")),
        ("on_background", h("text")),
        ("on_surface", h("text")),
        ("on_surface_variant", h("subtext0")),
        ("outline", h("overlay0")),
        ("outline_variant", h("surface1")),
        ("inverse_surface", h("text")),
        ("inverse_on_surface", h("base")),
        ("inverse_primary", mix_hex(&h("accent"), &deep, 0.4)),
        ("shadow", "#000000".into()),
        ("scrim", "#000000".into()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    for role in ["primary", "secondary", "tertiary", "error"] {
        let fill = roles.iter().find(|r| r.0 == role).map(|r| r.1.clone()).unwrap_or_default();
        roles.push((format!("on_{role}"), on(&fill)));
        roles.push((format!("{role}_container"), mix_hex(&h("base"), &fill, 0.3)));
        roles.push((format!("on_{role}_container"), h("text")));
        if role != "error" {
            roles.push((format!("{role}_fixed"), mix_hex(&fill, &h("text"), 0.6)));
            roles.push((format!("{role}_fixed_dim"), mix_hex(&fill, &h("text"), 0.3)));
            roles.push((format!("on_{role}_fixed"), deep.clone()));
            roles.push((format!("on_{role}_fixed_variant"), mix_hex(&deep, &fill, 0.4)));
        }
    }
    let mut colors: Vec<(String, String)> = p.0.iter().map(|c| (c.key.to_string(), c.hex.clone())).collect();
    for hue in ["red", "peach", "yellow", "green", "teal", "sky", "blue", "pink", "accent"] {
        for percent in [15, 30, 50] {
            colors.push((format!("{hue}_{percent}"), mix_hex(&h("base"), &h(hue), percent as f64 / 100.0)));
        }
    }
    colors.extend(roles);
    let base16: Vec<(String, String)> = [
        "base",
        "mantle",
        "surface0",
        "surface1",
        "surface2",
        "text",
        "rosewater",
        "subtext1",
        "red",
        "peach",
        "yellow",
        "green",
        "teal",
        "blue",
        "pink",
        "accent",
    ]
    .iter()
    .enumerate()
    .map(|(i, k)| (format!("base0{i:x}"), h(k)))
    .collect();
    let entry = |(name, hex): &(String, String)| {
        format!(
            "    \"{name}\": {{\n      \"default\": {{\n        \"color\": \"{hex}\"\n      }},\n      \"dark\": {{\n        \"color\": \"{hex}\"\n      }},\n      \"light\": {{\n        \"color\": \"{hex}\"\n      }}\n    }}"
        )
    };
    let block = |list: &[(String, String)]| list.iter().map(entry).collect::<Vec<_>>().join(",\n");
    let mode = if dark { "dark" } else { "light" };
    let text = format!(
        "{{\n  \"mode\": \"{mode}\",\n  \"is_dark_mode\": {dark},\n  \"colors\": {{\n{}\n  }},\n  \"base16\": {{\n{}\n  }}\n}}",
        block(&colors),
        block(&base16)
    );
    (text, dark)
}
