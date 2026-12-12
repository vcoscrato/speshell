//! air/Debris.qml: leaves and dust carried around a center by the wind, each piece on its
//! own diamond of the GridMesh strip (Debris.vert / Debris.frag).
use crate::themes::fx::item::{Rect, ShaderItem};
use crate::themes::fx::palette::{Color, Palette, mix};

// Three rows of vertices for each of up to 24 specks and 16 leaves (Debris.glsl).
const ROWS: u32 = 3 * (24 + 16);

pub struct DebrisParams {
    pub visible: bool,
    pub opacity: f32,
    pub time: f32,
    pub center: (f64, f64),
    pub leaves: f32,
    pub dust: f32,
    pub r0: f64,
    pub spin: f32,
    pub head: f32,
    pub leaf_size: f64,
    pub turbulence: f64,
    pub mask: Rect,
    pub mask_radius: f32,
}

pub struct Debris {
    colors: [(&'static str, Color); 5],
    pub item: ShaderItem,
}

impl Debris {
    pub fn new(t: &Palette) -> Debris {
        let mut item = ShaderItem::with_vertex("air/Debris.frag", "air/Debris.vert");
        item.grid(1, ROWS - 1);
        Debris {
            colors: [
                ("cLeaf", t.accent),
                ("cLeafBack", mix(t.accent, t.crust, 0.25)),
                ("cOutline", mix(t.crust, t.accent, 0.3)),
                ("cDust", t.rosewater),
                ("cGlint", t.text),
            ],
            item,
        }
    }

    pub fn prepare(&mut self, p: &DebrisParams) {
        self.item.visible = p.visible && p.opacity > 0.0;
        self.item.opacity = p.opacity;
        if !self.item.visible {
            return;
        }
        let extent = p.r0 * 1.46 + 1.5 * p.turbulence + 1.6 * p.leaf_size + 22.0;
        let (x, y) = ((p.center.0 - extent) as f32, (p.center.1 - extent) as f32);
        let size = (2.0 * extent) as f32;
        self.item
            .set_rect(x, y, size, size)
            .set("time", p.time)
            .set("origin", (x, y))
            .set("center", (p.center.0 as f32, p.center.1 as f32))
            .set("leaves", p.leaves)
            .set("dust", p.dust)
            .set("r0", p.r0 as f32)
            .set("spin", p.spin)
            .set("head", p.head)
            .set("leafSize", p.leaf_size as f32)
            .set("turbulence", p.turbulence as f32)
            .set("mask", p.mask)
            .set("maskRadius", p.mask_radius);
        for (name, c) in self.colors {
            self.item.set(name, c);
        }
    }
}
