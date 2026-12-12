//! The palette effects take every color from, by Theme.qml's names, and the color
//! helpers of common/Colors.js.

/// A color with straight alpha, channels 0..1 as QColor's (sRGB-encoded, as Qt blends).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const fn rgba(r: f32, g: f32, b: f32, a: f32) -> Color {
        Color { r, g, b, a }
    }

    /// "#rrggbb" or "#aarrggbb", as Qt.color reads them.
    pub fn hex(s: &str) -> Option<Color> {
        let h = s.trim().strip_prefix('#')?;
        let v = u32::from_str_radix(h, 16).ok()?;
        let c = |shift: u32| ((v >> shift) & 0xff) as f32 / 255.0;
        match h.len() {
            6 => Some(Color::rgba(c(16), c(8), c(0), 1.0)),
            8 => Some(Color::rgba(c(16), c(8), c(0), c(24))),
            _ => None,
        }
    }

    pub fn premultiplied(&self) -> [f32; 4] {
        [self.r * self.a, self.g * self.a, self.b * self.a, self.a]
    }

    /// Qt.lighter(c, factor): brighter in HSV value, losing saturation past white.
    pub fn lighter(&self, factor: f32) -> Color {
        let (h, mut s, v) = rgb_to_hsv(self.r, self.g, self.b);
        let mut v = v * factor;
        if v > 1.0 {
            s = (s - (v - 1.0)).max(0.0);
            v = 1.0;
        }
        let (r, g, b) = hsv_to_rgb(h, s, v);
        Color::rgba(r, g, b, self.a)
    }
}

/// Colors.mix: a blended toward b by t (0..1), opaque.
pub fn mix(a: Color, b: Color, t: f32) -> Color {
    Color::rgba(a.r + (b.r - a.r) * t, a.g + (b.g - a.g) * t, a.b + (b.b - a.b) * t, 1.0)
}

/// Colors.alpha: c with alpha a.
pub fn alpha(c: Color, a: f32) -> Color {
    Color { a, ..c }
}

fn rgb_to_hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let s = if max > 0.0 { d / max } else { 0.0 };
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, s, max)
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (f32, f32, f32) {
    let h6 = h.rem_euclid(1.0) * 6.0;
    let i = h6.floor();
    let f = h6 - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    match i as i32 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    }
}

/// The active palette, by Theme.qml's names.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub bg: Color,
    pub mantle: Color,
    pub crust: Color,
    pub card: Color,
    pub card_hover: Color,
    pub surface2: Color,
    pub overlay: Color,
    pub text: Color,
    pub subtext: Color,
    pub subtext_bright: Color,
    pub accent: Color,
    pub pink: Color,
    pub success: Color,
    pub warning: Color,
    pub error: Color,
    pub teal: Color,
    pub sky: Color,
    pub blue: Color,
    pub peach: Color,
    pub yellow: Color,
    pub rosewater: Color,
}

impl Default for Palette {
    fn default() -> Self {
        Palette::cosmos()
    }
}

impl Palette {
    /// Cosmos's palette (Colors.fallback), which every theme starts from.
    pub fn cosmos() -> Palette {
        Palette::from_ini("")
    }

    /// The palette of a theme.ini's [Colors] (by its names: base, surface0, red, ...),
    /// Cosmos filling the gaps, the accent falling back to peach, as Theme.qml merges it.
    pub fn from_ini(ini: &str) -> Palette {
        let mut keys: Vec<(&str, Color)> = Vec::new();
        let mut section = "";
        for line in ini.lines() {
            let line = line.trim();
            if let Some(s) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = s;
            } else if section == "Colors"
                && let Some((k, v)) = line.split_once('=')
                && let Some(c) = Color::hex(v.split_whitespace().next().unwrap_or(""))
            {
                keys.push((k.trim(), c));
            }
        }
        let get = |k: &str, fallback: &str| keys.iter().rev().find(|(n, _)| *n == k).map(|(_, c)| *c).unwrap_or_else(|| Color::hex(fallback).unwrap());
        let peach = get("peach", "#fe8019");
        let yellow = get("yellow", "#fabd2f");
        Palette {
            bg: get("base", "#282828"),
            mantle: get("mantle", "#1d2021"),
            crust: get("crust", "#1b1b1b"),
            card: get("surface0", "#3c3836"),
            card_hover: get("surface1", "#504945"),
            surface2: get("surface2", "#665c54"),
            overlay: get("overlay0", "#7c6f64"),
            text: get("text", "#ebdbb2"),
            subtext: get("subtext0", "#bdae93"),
            subtext_bright: get("subtext1", "#d5c4a1"),
            accent: keys.iter().rev().find(|(n, _)| *n == "accent").map(|(_, c)| *c).unwrap_or(peach),
            pink: get("pink", "#d3869b"),
            success: get("green", "#b8bb26"),
            warning: yellow,
            error: get("red", "#fb4934"),
            teal: get("teal", "#8ec07c"),
            sky: get("sky", "#83a598"),
            blue: get("blue", "#83a598"),
            peach,
            yellow,
            rosewater: get("rosewater", "#ebdbb2"),
        }
    }

    pub fn load(path: &std::path::Path) -> std::io::Result<Palette> {
        Ok(Palette::from_ini(&std::fs::read_to_string(path)?))
    }
}
