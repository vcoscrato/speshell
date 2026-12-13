//! Straight-alpha sRGB colors for the theme shaders.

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

/// Shader inputs derived from the same colors as the Slint windows.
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

impl From<&crate::themes::palette::Palette> for Palette {
    fn from(palette: &crate::themes::palette::Palette) -> Self {
        let get = |key: &str| {
            let c = palette.get(key);
            Color::rgba(c.red() as f32 / 255.0, c.green() as f32 / 255.0, c.blue() as f32 / 255.0, 1.0)
        };
        let yellow = get("yellow");
        Self {
            bg: get("base"),
            mantle: get("mantle"),
            crust: get("crust"),
            card: get("surface0"),
            card_hover: get("surface1"),
            surface2: get("surface2"),
            overlay: get("overlay0"),
            text: get("text"),
            subtext: get("subtext0"),
            subtext_bright: get("subtext1"),
            accent: get("accent"),
            pink: get("pink"),
            success: get("green"),
            warning: yellow,
            error: get("red"),
            teal: get("teal"),
            sky: get("sky"),
            blue: get("blue"),
            peach: get("peach"),
            yellow,
            rosewater: get("rosewater"),
        }
    }
}
