//! Colors shared by Slint, the theme effects, the greeter and matugen.
use std::{rc::Rc, sync::LazyLock};

use serde_json::{Map, Value, json};
use slint::Color;

use crate::core::settings::Ini;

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

pub fn readable_on(fill: Color, first: Color, second: Color) -> Color {
    if contrast(fill, first) >= contrast(fill, second) { first } else { second }
}

pub fn apply(theme: &crate::Theme, p: &Palette) {
    let (overlay, accent, surface2, crust, text) = (p.get("overlay0"), p.get("accent"), p.get("surface2"), p.get("crust"), p.get("text"));
    crate::slint_set!(theme,
        set_bg => p.get("base"), set_mantle => p.get("mantle"), set_crust => crust, set_card => p.get("surface0"),
        set_card_hover => p.get("surface1"), set_surface2 => surface2, set_overlay => overlay, set_text => text,
        set_subtext => p.get("subtext0"), set_subtext_bright => p.get("subtext1"), set_accent => accent,
        set_text_on_accent => readable_on(accent, crust, text), set_success => p.get("green"), set_warning => p.get("yellow"),
        set_error => p.get("red"), set_sky => p.get("sky"), set_control_fill => alpha(overlay, 0.12),
        set_control_border => alpha(overlay, 0.24), set_selected_fill => alpha(accent, 0.12),
        set_selected_border => alpha(accent, 0.45), set_separator => alpha(surface2, 0.72),
        set_frame => mix(surface2, overlay, 0.12), set_track_fill => alpha(surface2, 0.5), set_dim => alpha(crust, 0.30),
    );
}

fn mix_hex(from: &str, to: &str, amount: f64) -> String {
    let (a, b) = (rgb(from), rgb(to));
    let ch = |i: usize| (a[i] + (b[i] - a[i]) * amount + 0.5).floor() as u8;
    format!("#{:02x}{:02x}{:02x}", ch(0), ch(1), ch(2))
}

/// Export named colors, tints, Material roles and base16 for matugen.
pub fn app_palette(p: &Palette) -> (String, bool) {
    let h = |key: &str| p.hex(key).to_string();
    let dark = luminance(p.get("base")) < 0.5;
    let deep = if dark { h("crust") } else { h("text") };
    let bright = if dark { h("text") } else { h("base") };
    let on = |fill: &str| if contrast(color(fill), color(&bright)) >= contrast(color(fill), color(&deep)) { bright.clone() } else { deep.clone() };
    let slot = |hex: String| json!({ "default": { "color": hex }, "dark": { "color": hex }, "light": { "color": hex } });

    let mut colors = Map::new();
    for c in p.0.iter() {
        colors.insert(c.key.into(), slot(c.hex.clone()));
    }
    for hue in ["red", "peach", "yellow", "green", "teal", "sky", "blue", "pink", "accent"] {
        for percent in [15, 30, 50] {
            colors.insert(format!("{hue}_{percent}"), slot(mix_hex(&h("base"), &h(hue), percent as f64 / 100.0)));
        }
    }
    for (k, src) in [
        ("source_color", "accent"),
        ("surface_tint", "accent"),
        ("primary", "accent"),
        ("secondary", "blue"),
        ("tertiary", "pink"),
        ("error", "red"),
        ("background", "base"),
        ("surface", "base"),
        ("surface_dim", "base"),
        ("surface_bright", "surface1"),
        ("surface_container_lowest", "crust"),
        ("surface_container_low", "mantle"),
        ("surface_container", "surface0"),
        ("surface_container_high", "surface1"),
        ("surface_container_highest", "surface2"),
        ("surface_variant", "surface0"),
        ("on_background", "text"),
        ("on_surface", "text"),
        ("on_surface_variant", "subtext0"),
        ("outline", "overlay0"),
        ("outline_variant", "surface1"),
        ("inverse_surface", "text"),
        ("inverse_on_surface", "base"),
    ] {
        colors.insert(k.into(), slot(h(src)));
    }
    colors.insert("inverse_primary".into(), slot(mix_hex(&h("accent"), &deep, 0.4)));
    colors.insert("shadow".into(), slot("#000000".into()));
    colors.insert("scrim".into(), slot("#000000".into()));
    for (role, src) in [("primary", "accent"), ("secondary", "blue"), ("tertiary", "pink"), ("error", "red")] {
        let fill = h(src);
        colors.insert(format!("on_{role}"), slot(on(&fill)));
        colors.insert(format!("{role}_container"), slot(mix_hex(&h("base"), &fill, 0.3)));
        colors.insert(format!("on_{role}_container"), slot(h("text")));
        if role != "error" {
            colors.insert(format!("{role}_fixed"), slot(mix_hex(&fill, &h("text"), 0.6)));
            colors.insert(format!("{role}_fixed_dim"), slot(mix_hex(&fill, &h("text"), 0.3)));
            colors.insert(format!("on_{role}_fixed"), slot(deep.clone()));
            colors.insert(format!("on_{role}_fixed_variant"), slot(mix_hex(&deep, &fill, 0.4)));
        }
    }
    const BASE16: [&str; 16] = [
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
    ];
    let base16: Map<String, Value> = BASE16.iter().enumerate().map(|(i, k)| (format!("base0{i:x}"), slot(h(k)))).collect();
    let root = json!({ "mode": if dark { "dark" } else { "light" }, "is_dark_mode": dark, "colors": colors, "base16": base16 });
    (serde_json::to_string_pretty(&root).unwrap_or_default(), dark)
}
