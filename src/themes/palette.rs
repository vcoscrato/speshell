//! A theme's palette, as ThemeService reads it: its theme.ini's colors merged over Cosmos's,
//! with the derived colors Theme.qml computes; and the palette other apps take, which
//! matugen renders into their themes.

use std::collections::HashMap;

use slint::Color;

use crate::themes::library::COLOR_KEYS;

/// Cosmos's colors (Gruvbox), in COLOR_KEYS's order: every theme starts from these.
const COSMOS: [&str; 20] = [
    "#282828", "#1d2021", "#1b1b1b", "#3c3836", "#504945", "#665c54", "#7c6f64", "#ebdbb2", "#bdae93", "#d5c4a1", "#fb4934", "#fe8019", "#fabd2f", "#b8bb26",
    "#8ec07c", "#83a598", "#83a598", "#d3869b", "#ebdbb2", "#fe8019",
];

#[derive(Clone)]
pub struct Palette {
    /// Every color, in COLOR_KEYS's order, as written ("#rrggbb").
    pub hex: Vec<(&'static str, String)>,
    pub colors: HashMap<String, Color>,
}

impl Palette {
    pub fn get(&self, key: &str) -> Color {
        self.colors.get(key).copied().unwrap_or(Color::from_rgb_u8(255, 0, 255))
    }

    fn hex(&self, key: &str) -> &str {
        self.hex.iter().find(|c| c.0 == key).map_or("#000000", |c| c.1.as_str())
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

/// A theme's good colors over Cosmos's, the accent its own or else its peach.
pub fn merged(theme: &[(String, String)]) -> Palette {
    let own = |key: &str| theme.iter().find(|c| c.0 == key).map(|c| c.1.clone());
    let mut hex: Vec<(&'static str, String)> = COLOR_KEYS.iter().zip(COSMOS).map(|(k, v)| (*k, own(k).unwrap_or_else(|| v.to_string()))).collect();
    let peach = hex[11].1.clone();
    hex[19].1 = own("accent").unwrap_or(peach);
    let colors = hex.iter().map(|(k, v)| (k.to_string(), color(v))).collect();
    Palette { hex, colors }
}

/// The palette of named colors, as the login screen's copy of a user's theme keeps them: the
/// good ones over Cosmos's, as a theme.ini's.
pub fn from_colors<'a>(named: impl IntoIterator<Item = (&'a str, &'a str)>) -> Palette {
    let good = |v: &str| v.len() == 7 && v.starts_with('#') && v[1..].bytes().all(|b| b.is_ascii_hexdigit());
    merged(&named.into_iter().filter(|(_, v)| good(v)).map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>())
}

pub fn alpha(c: Color, a: f32) -> Color {
    Color::from_argb_u8((a * 255.0).round() as u8, c.red(), c.green(), c.blue())
}

/// first blended amount of the way to second, opaque, as Theme.mix.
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

/// `from` moved `amount` of the way to `to`, as ThemeProvider.mix rounds it.
fn mix_hex(from: &str, to: &str, amount: f64) -> String {
    let (a, b) = (rgb(from), rgb(to));
    let channel = |i: usize| (a[i] + (b[i] - a[i]) * amount + 0.5).floor() as u8;
    format!("#{:02x}{:02x}{:02x}", channel(0), channel(1), channel(2))
}

/// The palette other apps take, as ThemeProvider.appPalette makes it and JSON.stringify
/// writes it with two spaces: Speshell's own names, each hue's tints over the base, the
/// Material roles matugen's templates use, and base16. Themes have one look, so each
/// color's dark, light, and default are the same. With whether it is dark.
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
    let mut colors: Vec<(String, String)> = p.hex.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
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
