//! earth/Boulders.qml: rocks held aloft around the open launcher, drawn back to front in
//! three GridMesh passes sharing Boulders.vert — two dust bands and 14 far stones, 7
//! boulders, and 26 rising motes.
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::palette::Color;

// Rows of vertices for each pass (Boulders.qml / Boulders.glsl):
// four per piece, and SEGMENTS + 3 (48 + 3) per dust band.
const FAR_ROWS: u32 = 2 * (48 + 3) + 4 * 14;
const ROCK_ROWS: u32 = 4 * 7;
const MOTE_ROWS: u32 = 4 * 26;

const PASS_SPECS: [(f32, u32); 3] = [(0.0, FAR_ROWS), (1.0, ROCK_ROWS), (2.0, MOTE_ROWS)];

pub struct BouldersParams {
    pub visible: bool,
    pub rect: Rect,
    pub time: f32,
    pub panel: Rect,
    pub ground: f32,
    pub lift: f32,
    pub fall: f32,
}

pub struct Boulders {
    colors: [(&'static str, Color); 4],
    pub items: [ShaderItem; 3],
}

impl Boulders {
    pub fn new(colors: [(&'static str, Color); 4]) -> Boulders {
        let mut far = ShaderItem::with_vertex("earth/Boulders.frag", "earth/Boulders.vert");
        far.grid(1, FAR_ROWS - 1);
        let mut rocks = ShaderItem::with_vertex("earth/Boulders.rock.frag", "earth/Boulders.vert");
        rocks.grid(1, ROCK_ROWS - 1);
        let mut motes = ShaderItem::with_vertex("earth/Boulders.frag", "earth/Boulders.vert");
        motes.grid(1, MOTE_ROWS - 1);
        Boulders { colors, items: [far, rocks, motes] }
    }

    pub fn prepare(&mut self, p: &BouldersParams) {
        for (item, (kind, rows)) in self.items.iter_mut().zip(PASS_SPECS) {
            item.visible = p.visible;
            if !p.visible {
                continue;
            }
            item.set_rect(p.rect.x, p.rect.y, p.rect.w, p.rect.h)
                .set("kind", kind)
                .set("rows", rows as f32)
                .set("time", p.time)
                .set("rect", p.rect)
                .set("panel", p.panel)
                .set("ground", p.ground)
                .set("lift", p.lift)
                .set("fall", p.fall);
            for (name, c) in self.colors {
                item.set(name, c);
            }
        }
    }
}
