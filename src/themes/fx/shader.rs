//! What a theme tells its shaders, declared once: `shaders!` makes a Rust struct of a shader's
//! parameters, and the GLSL struct the shader reads them from as `u`.
use crate::themes::{
    fx::{Rect, gpu::Sampler},
    palette::{self, Palette},
};

/// A color as shaders take it, each channel from 0 to 1.
#[derive(Clone, Copy)]
pub struct Tone([f32; 3]);

impl From<slint::Color> for Tone {
    fn from(c: slint::Color) -> Tone {
        Tone([c.red(), c.green(), c.blue()].map(|v| v as f32 / 255.0))
    }
}

pub fn mix(a: impl Into<Tone>, b: impl Into<Tone>, amount: f32) -> Tone {
    let (Tone(a), Tone(b)) = (a.into(), b.into());
    Tone(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * amount))
}

/// Brighter by `factor` in HSV value, losing saturation past white.
pub fn lighter(c: impl Into<Tone>, factor: f32) -> Tone {
    let Tone(c) = c.into();
    let top = c.into_iter().fold(0.0, f32::max);
    let depth = top - c.into_iter().fold(1.0, f32::min);
    let (mut saturation, mut value) = (if top > 0.0 { depth / top } else { 0.0 }, top * factor);
    if value > 1.0 {
        (saturation, value) = ((saturation - (value - 1.0)).max(0.0), 1.0);
    }
    // How far each channel is below the top one keeps the hue.
    Tone(c.map(|v| value * (1.0 - saturation * if depth > 0.0 { (top - v) / depth } else { 0.0 })))
}

/// The colors a theme mixes for itself from the palette, which its shaders read by name.
pub struct Colors {
    pub names: &'static [&'static str],
    pub mix: fn(&Palette) -> Vec<Tone>,
}

/// A value a shader can be told.
pub trait Param {
    const GLSL: &'static str;
    const LEN: usize = 1;
    fn pack(&self, out: &mut Packed);
}

/// Values as a shader's buffer holds them, and the textures it samples.
#[derive(Default)]
pub struct Packed {
    pub words: Vec<u32>,
    pub samplers: Vec<Sampler>,
}

impl Packed {
    /// Adds a float, vec2 or vec4 at a multiple of its own size, where std140 and std430 both
    /// look for it.
    fn push<const N: usize>(&mut self, value: [f32; N]) {
        self.align(N);
        self.words.extend(value.map(f32::to_bits));
    }

    fn align(&mut self, words: usize) {
        self.words.resize(self.words.len().next_multiple_of(words), 0);
    }

    /// Adds a `Draw`: where it goes, then its parameters. Its longest member is a vec4, so an
    /// array has one at every multiple of four words.
    pub fn draw(&mut self, rect: Rect, rotation: f32, opacity: f32, base: &impl Params, own: &impl Params) {
        rect.pack(self);
        self.push(match rotation {
            0.0 => [1.0, 0.0],
            90.0 | -270.0 => [0.0, 1.0],
            -90.0 | 270.0 => [0.0, -1.0],
            180.0 | -180.0 => [-1.0, 0.0],
            degrees => [degrees.to_radians().cos(), degrees.to_radians().sin()],
        });
        self.push([opacity]);
        self.samplers.clear();
        base.pack(self);
        own.pack(self);
        self.align(4);
    }
}

macro_rules! param {
    ($($ty:ty: $glsl:literal => |$v:ident, $out:ident| $pack:expr;)+) => {
        $(impl Param for $ty {
            const GLSL: &'static str = $glsl;
            fn pack(&self, $out: &mut Packed) {
                let $v = *self;
                $pack;
            }
        })+
    };
}

param! {
    f32: "float" => |v, out| out.push([v]);
    bool: "bool" => |v, out| out.words.push(u32::from(v));
    (f32, f32): "vec2" => |v, out| out.push([v.0, v.1]);
    [f32; 4]: "vec4" => |v, out| out.push(v);
    Rect: "vec4" => |v, out| out.push([v.x, v.y, v.w, v.h]);
    Sampler: "sampler2D" => |v, out| out.samplers.push(v);
    // Each vec3 takes a vec4's place.
    Tone: "vec3" => |v, out| out.push([v.0[0], v.0[1], v.0[2], 1.0]);
    Palette: "Palette" => |v, out| v.colors().for_each(|(_, c)| Tone::from(c).pack(out));
}

impl<const N: usize> Param for [[f32; 4]; N] {
    const GLSL: &'static str = "vec4";
    const LEN: usize = N;
    fn pack(&self, out: &mut Packed) {
        self.iter().for_each(|v| out.push(*v));
    }
}

/// A parameter as GLSL declares it.
pub struct Field {
    pub glsl: &'static str,
    pub name: &'static str,
    pub len: usize,
}

/// A group of parameters.
pub trait Params {
    const FIELDS: &'static [Field];
    fn pack(&self, out: &mut Packed);
}

impl Params for () {
    const FIELDS: &'static [Field] = &[];
    fn pack(&self, _: &mut Packed) {}
}

/// Declares groups of parameters.
macro_rules! params {
    ($($(#[$doc:meta])* $name:ident { $($(#[$about:meta])* $field:ident: $ty:ty),* $(,)? })+) => { $(
        $(#[$doc])*
        #[derive(Clone, Copy)]
        pub struct $name { $($(#[$about])* pub $field: $ty),* }

        impl $crate::themes::fx::shader::Params for $name {
            const FIELDS: &'static [$crate::themes::fx::shader::Field] = &[$($crate::themes::fx::shader::Field {
                glsl: <$ty as $crate::themes::fx::shader::Param>::GLSL,
                name: stringify!($field),
                len: <$ty as $crate::themes::fx::shader::Param>::LEN,
            }),*];
            fn pack(&self, _out: &mut $crate::themes::fx::shader::Packed) {
                $($crate::themes::fx::shader::Param::pack(&self.$field, _out);)*
            }
        }
    )+ };
}
pub(crate) use params;

params! {
    /// What every shader can read, the same all through an effect's frame. The theme's own colors
    /// follow it.
    Scene {
        theme: Palette,
        /// What the effect plays on: the launcher's panel, or the whole frame.
        panel: Rect,
        /// The frame's size.
        size: (f32, f32),
        /// The panel's corners.
        radius: f32,
        /// The effect's clock, in seconds.
        time: f32,
        /// Physical pixels to a logical one.
        scale: f32,
    }
}

/// A shader, as the parameters a theme draws it with. Those the engine sets for all of a kind
/// (a clock's hands, a particle's age) are its `Base`.
pub trait Shader: Params + Sized {
    type Base: Params;
    const SOURCE: &'static Source;

    fn at(self, rect: Rect) -> Sprite<Self>
    where
        Self: Shader<Base = ()>,
    {
        self.with((), rect)
    }

    fn with(self, base: Self::Base, rect: Rect) -> Sprite<Self> {
        Sprite { rect, rotation: 0.0, opacity: 1.0, base, own: self }
    }
}

/// A shader drawn over a rectangle.
pub struct Sprite<S: Shader> {
    pub rect: Rect,
    /// Degrees clockwise about the rectangle's center.
    pub rotation: f32,
    pub opacity: f32,
    pub base: S::Base,
    pub own: S,
}

impl<S: Shader> Sprite<S> {
    pub(super) fn shows(&self) -> bool {
        self.rect.w > 0.0 && self.rect.h > 0.0 && self.opacity > 0.0
    }

    pub fn rotated(self, rotation: f32) -> Self {
        Self { rotation, ..self }
    }

    pub fn opacity(self, opacity: f32) -> Self {
        Self { opacity, ..self }
    }
}

/// A shader's files, in order, and the parameters they read.
pub struct Source {
    pub name: &'static str,
    pub files: &'static [(&'static str, &'static str)],
    pub params: [&'static [Field]; 2],
    /// Whether one draw call may draw it many times.
    pub many: bool,
    /// The names of its theme's own colors.
    pub colors: &'static [&'static str],
}

/// Declares a theme's shaders, each `Name: Base = "part.glsl" "Name.frag" { field: type }` from the
/// files in its `shaders` folder, and `SHADERS`, all of them, to compile ahead and to check.
/// `Name[many]` is for one drawn many times at once, by `draw_all`. First come the `colors` the theme
/// mixes for itself, each of which may use those before it.
macro_rules! shaders {
    (colors($theme:ident) { $($(#[$about:meta])* $color:ident = $mix:expr;)+ } $($shaders:tt)+) => {
        pub const COLORS: $crate::themes::fx::shader::Colors = $crate::themes::fx::shader::Colors {
            names: &[$(stringify!($color)),+],
            mix: |$theme| {
                $(let $color = $mix;)+
                vec![$($color),+]
            },
        };
        $crate::themes::fx::shader::shaders! { @list COLORS.names, $($shaders)+ }
    };
    (@list $colors:expr, $($(#[$doc:meta])* $name:ident $([$many:ident])? $(: $base:ty)? = $($file:literal)+ { $($(#[$about:meta])* $field:ident: $ty:ty),* $(,)? })+) => {
        $crate::themes::fx::shader::params! { $($(#[$doc])* $name { $($(#[$about])* $field: $ty),* })+ }
        $(impl $crate::themes::fx::shader::Shader for $name {
            type Base = $crate::themes::fx::shader::shaders!(@base $($base)?);
            const SOURCE: &'static $crate::themes::fx::shader::Source = &$crate::themes::fx::shader::Source {
                name: concat!(module_path!(), "::", stringify!($name)),
                files: &[$(($file, include_str!(concat!("shaders/", $file)))),+],
                params: [<Self::Base as $crate::themes::fx::shader::Params>::FIELDS, <Self as $crate::themes::fx::shader::Params>::FIELDS],
                many: $crate::themes::fx::shader::shaders!(@many $($many)?),
                colors: $colors,
            };
        })+
        #[allow(dead_code)] // The diagnostics' own are neither.
        pub const SHADERS: &[&$crate::themes::fx::shader::Source] = &[$(<$name as $crate::themes::fx::shader::Shader>::SOURCE),+];
    };
    (@many) => { false };
    (@many many) => { true };
    (@base) => { () };
    (@base $base:ty) => { $base };
    ($($shaders:tt)+) => { $crate::themes::fx::shader::shaders! { @list &[], $($shaders)+ } };
}
pub(crate) use shaders;

impl Source {
    /// A stage's whole text: the structs the declarations make, the prelude, the shared helpers
    /// and the shader's own files, numbered for the compiler's errors.
    pub fn glsl(&self, stage: &str) -> String {
        let (samplers, values): (Vec<&Field>, Vec<&Field>) = self.params.into_iter().flatten().partition(|f| f.glsl == Sampler::GLSL);
        let kind = if self.places() { "#define MESH\n" } else { "" }.to_string() + if self.many { "#define MANY\n" } else { "" };
        let mut text = format!(
            "#version 440\n#define {stage}\n{kind}{}\nlayout(std140, binding = 0) uniform Scene {{ {}{}}};\nstruct Draw {{ vec4 rect; vec2 facing; float opacity; {}}};\n",
            palette::GLSL,
            declare(Scene::FIELDS),
            self.colors.iter().map(|name| format!("vec3 {name}; ")).collect::<String>(),
            declare(values),
        );
        for (unit, sampler) in samplers.into_iter().enumerate() {
            text += &format!("layout(binding = {unit}) uniform {}\n", declare([sampler]));
        }
        for (i, (file, part)) in self.parts().enumerate() {
            // A rectangle's vertices need nothing of the theme's.
            if stage == "FRAGMENT" || self.places() || !self.files.iter().any(|f| f.0 == file) {
                text += &format!("#line 1 {i}\n{part}\n");
            }
        }
        text
    }

    /// Whether it places vertices of its own.
    fn places(&self) -> bool {
        self.files.iter().any(|f| f.1.contains("vec2 vertex()"))
    }

    fn parts(&self) -> impl Iterator<Item = (&'static str, &'static str)> {
        let before = [("prelude.glsl", include_str!("shaders/prelude.glsl")), ("common.glsl", include_str!("shaders/common.glsl"))];
        before.into_iter().chain(self.files.iter().copied()).chain([("main.glsl", include_str!("shaders/main.glsl"))])
    }

    /// The files by the numbers the compiler's errors give them.
    pub fn legend(&self) -> String {
        self.parts().enumerate().map(|(i, (file, _))| format!("{i} {file}")).collect::<Vec<_>>().join(", ")
    }
}

fn declare<'a>(fields: impl IntoIterator<Item = &'a Field>) -> String {
    let field = |f: &Field| if f.len > 1 { format!("{} {}[{}]; ", f.glsl, f.name, f.len) } else { format!("{} {}; ", f.glsl, f.name) };
    fields.into_iter().map(field).collect()
}
