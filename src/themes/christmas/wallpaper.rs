//! christmas/WallpaperTransition.qml on common/WallpaperStage.qml: frost creeps over the
//! old wallpaper from the screen's edges and corners in feathery fronds, paling it, until
//! the window is frosted over; then it thaws from several warm spots, as under breath, its
//! edges wet, onto the new wallpaper, crisp once dry.
//!
//! Where frost reaches and when it thaws is worked out once, into a table of half floats
//! (WallpaperTransition.frost.frag), that the shader drawing each frame reads.
use crate::themes::fx::clock::EffectClock;
use crate::themes::fx::gpu::Texture;
use crate::themes::fx::item::ShaderItem;
use crate::themes::fx::palette::{Color, Palette};
use crate::themes::fx::target::{Effect, Frame};

const GROW_END: f32 = 0.85;
const THAW_END: f32 = 1.82;
const DURATION: f64 = 1.94;

/// What the QML picks at random for each transition: the frost's `seed`, and the warm
/// spots as (x, y, start, reach), in fractions of the screen and seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Picks {
    pub seed: f64,
    pub spots: Vec<[f64; 4]>,
}

impl Picks {
    /// One spot to a share of the width, at random heights and starts; the first open as
    /// the last frost comes in, the rest just after, some weaker than others.
    pub fn random() -> Picks {
        let random = crate::themes::fx::random;
        let seed = random();
        let n = 5 + usize::from(random() < 0.5);
        // The slots in a random order (the QML sorts by a random comparison).
        let mut order: Vec<usize> = (0..n).collect();
        for i in (1..n).rev() {
            order.swap(i, (random() * (i + 1) as f64) as usize);
        }
        let spots = order
            .iter()
            .enumerate()
            .map(|(i, &slot)| {
                [(slot as f64 + 0.2 + 0.6 * random()) / n as f64, 0.2 + 0.6 * random(), 0.8 + 0.08 * i as f64 + 0.06 * random(), 0.55 + 0.6 * random()]
            })
            .collect();
        Picks { seed, spots }
    }
}

pub struct WallpaperTransition {
    pub clock: EffectClock,
    done: bool,
    // The screen's size, which the spots, their reach, and the table follow, as the QML's
    // bindings follow its width and height.
    width: f32,
    height: f32,
    seed: f32,
    picks: Vec<[f64; 4]>,
    // The warm spots in px and seconds, as the QML's vector4ds hold them, and the
    // furthest any point lies from them, in their reaches.
    spots: [[f32; 4]; 6],
    thaw_scale: f32,
    colors: [(&'static str, Color); 4],
    outgoing: Texture,
    incoming: Texture,
    // The table, at the screen's size but at most 1080 rows, made on the first frame at
    // each size.
    field: Option<Texture>,
    frost_pass: ShaderItem,
    item: ShaderItem,
}

impl WallpaperTransition {
    /// From the old wallpaper to the new, both `width` × `height` logical px pictures
    /// (the old one captured as the change starts); `clock` carries the user's speed and
    /// the power mode's frame rate.
    pub fn new(t: &Palette, width: f32, height: f32, outgoing: Texture, incoming: Texture, picks: &Picks, clock: EffectClock) -> WallpaperTransition {
        let mut frost_pass = ShaderItem::new("christmas/WallpaperTransition.frost.frag");
        frost_pass.blending = false;
        let mut transition = WallpaperTransition {
            clock,
            done: false,
            width,
            height,
            seed: picks.seed as f32,
            picks: picks.spots.clone(),
            spots: [[0.0; 4]; 6],
            thaw_scale: 0.0,
            colors: [("cIce", super::ice(t)), ("cSnow", super::snow(t)), ("cShade", super::snow_shade(t)), ("cGlint", t.text)],
            outgoing,
            incoming,
            field: None,
            frost_pass,
            item: ShaderItem::new("christmas/WallpaperTransition.frag"),
        };
        transition.place(width, height);
        transition
    }

    /// The spots and their reach on a screen `width` × `height` logical px; the table is
    /// worked out again for it.
    fn place(&mut self, width: f32, height: f32) {
        let (w, h) = (width as f64, height as f64);
        let mut spots = [[0.0f32; 4]; 6];
        for (s, p) in spots.iter_mut().zip(&self.picks) {
            *s = [(p[0] * w) as f32, (p[1] * h) as f32, p[2] as f32, (p[3] * h) as f32];
        }
        let n = self.picks.len().min(6);
        let mut far: f64 = 0.1;
        for y in 0..=12 {
            for x in 0..=20 {
                let (px, py) = (x as f64 / 20.0 * w, y as f64 / 12.0 * h);
                let near = spots[..n].iter().map(|s| (px - s[0] as f64).hypot(1.6 * (py - s[1] as f64)) / s[3] as f64).fold(f64::INFINITY, f64::min);
                far = far.max(near);
            }
        }
        (self.width, self.height) = (width, height);
        self.spots = spots;
        self.thaw_scale = far as f32;
        self.field = None;
    }

    fn field_size(&self) -> (f32, f32) {
        let scale = (1080.0 / self.height.max(1.0)).min(1.0);
        ((self.width * scale).ceil().max(1.0), (self.height * scale).ceil().max(1.0))
    }
}

impl Effect for WallpaperTransition {
    fn advance(&mut self, real_dt: f64) {
        if self.clock.advance(real_dt) <= 0.0 || self.done {
            return;
        }
        // finished() once the clock has run the duration.
        if self.clock.clock >= DURATION {
            self.done = true;
        }
    }

    fn set_frame_rate(&mut self, fps: u32) {
        self.clock.frame_rate = fps;
    }

    fn render(&mut self, frame: &mut Frame) {
        if frame.size != (self.width, self.height) {
            self.place(frame.size.0, frame.size.1);
        }
        let (w, h) = (self.width, self.height);
        if !self.outgoing.mipmaps {
            // Both pictures are scattered behind the frost: read from blurred mips.
            frame.gpu.generate_mipmaps(&mut self.outgoing);
            frame.gpu.generate_mipmaps(&mut self.incoming);
        }
        if self.field.is_none() {
            let (fw, fh) = self.field_size();
            // A texel to each of the table's points at any scale, as its ShaderEffectSource's
            // textureSize asks: Qt doesn't scale a textureSize that is set.
            let field = frame.gpu.layer(fw as u32, fh as u32, true);
            let f = &mut self.frost_pass;
            f.set_rect(0.0, 0.0, fw, fh)
                .set("resolution", (w, h))
                .set("seed", self.seed)
                .set("growEnd", GROW_END)
                .set("thawEnd", THAW_END)
                .set("thawScale", self.thaw_scale);
            for (i, s) in self.spots.iter().enumerate() {
                f.set(&format!("spot{i}"), *s);
            }
            frame.draw_into(&field, (fw, fh), &mut [&mut self.frost_pass]);
            self.field = Some(field);
        }
        let i = &mut self.item;
        if let Some(field) = &self.field {
            i.set_texture("field", field, true);
        }
        i.set_texture("outgoing", &self.outgoing, true)
            .set_texture("incoming", &self.incoming, true)
            .set_rect(0.0, 0.0, w, h)
            .set("resolution", (w, h))
            .set("time", self.clock.clock as f32)
            .set("seed", self.seed)
            .set("thawEnd", THAW_END);
        for (name, c) in self.colors {
            i.set(name, c);
        }
        frame.draw(&mut [&mut self.item]);
    }

    fn animating(&self) -> bool {
        !self.done
    }

    fn finished(&self) -> bool {
        self.done
    }
}
