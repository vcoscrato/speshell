//! Fixed input sequences for the slider, switch and pick reference frames.
use super::{Color, EffectClock, Frame, Palette, Path, Rect, Texture, Theme, capture, frames, gpu, premul, render, timed};
use crate::themes::fx::{InteractionEffect, item::ShaderItem, knob::KnobEffect};
/// fx-check's mock controls: rounded rectangles, filled and outlined, drawn in groups
/// between the knobs as the scenes stack them.
#[derive(Default)]
struct Rects {
    items: Vec<ShaderItem>,
    used: usize,
}

/// A mock control's rectangle: its place, radius, border width, fill, and border color.
type Mock = (Rect, f32, f32, Color, Color);

impl Rects {
    fn draw(&mut self, frame: &mut Frame, list: &[Mock]) {
        while self.items.len() < self.used + list.len() {
            self.items.push(ShaderItem::new("rect.frag"));
        }
        let start = self.used;
        self.used += list.len();
        let mut items: Vec<&mut ShaderItem> = Vec::new();
        for (item, (r, radius, border, fill, stroke)) in self.items[start..self.used].iter_mut().zip(list) {
            item.set_rect(r.x, r.y, r.w, r.h).set("size", (r.w, r.h)).set("radius", *radius).set("border", *border).set("fill", *fill).set("stroke", *stroke);
            items.push(item);
        }
        frame.draw(&mut items);
    }
}

/// One frame of a controls scene: the mock in groups, a knob after each of the first ones
/// (its square's top-left on the frame), and the interactions over everything.
struct ControlsFrame<'a> {
    rects: &'a mut Rects,
    groups: Vec<Vec<Mock>>,
    knobs: Vec<(&'a mut dyn KnobEffect, (f32, f32))>,
    fx: &'a mut dyn InteractionEffect,
}

impl ControlsFrame<'_> {
    fn render(&mut self, frame: &mut Frame) {
        self.rects.used = 0;
        for (i, group) in self.groups.iter().enumerate() {
            self.rects.draw(frame, group);
            if let Some((knob, at)) = self.knobs.get_mut(i) {
                knob.render(frame, *at);
            }
        }
        self.fx.render(frame);
    }
}

/// What the shell draws for the controls each frame, on the GPU: each live knob into its own
/// texture and the interactions into their window's picture (a 1920 × 1080 one, the most a
/// window takes at 1080p), each turned into straight alpha after.
struct ShellCost {
    knob_textures: Vec<Option<Texture>>,
    overlay: Texture,
}

impl ShellCost {
    fn new() -> ShellCost {
        Self { knob_textures: Vec::new(), overlay: gpu().layer(1920, 1080, true) }
    }

    fn draw(&mut self, knobs: &mut [&mut dyn KnobEffect], fx: &mut dyn InteractionEffect, offset: (f32, f32)) -> Option<std::time::Duration> {
        use crate::themes::controls;
        let gpu = gpu();
        self.knob_textures.resize_with(knobs.len(), || None);
        let mut sized = Vec::new();
        for (knob, tex) in knobs.iter().zip(self.knob_textures.iter_mut()) {
            let (at, (w, h)) = controls::frame_for(knob.bounds(), 1.0);
            if !tex.as_ref().is_some_and(|t| t.width >= w && t.height >= h) {
                *tex = Some(gpu.layer(w.next_multiple_of(16), h.next_multiple_of(16), true));
            }
            sized.push(at);
        }
        let (overlay, textures) = (&self.overlay, &self.knob_textures);
        timed(|| {
            for ((knob, tex), at) in knobs.iter_mut().zip(textures.iter()).zip(sized) {
                let t = tex.as_ref().expect("made above");
                controls::render_knob(&mut **knob, t, (t.width as f32, t.height as f32), 1.0, at, true);
            }
            let saved = gpu.save();
            let size = (overlay.width as f32, overlay.height as f32);
            let mut frame = Frame::new(&gpu, overlay, size, 1.0);
            frame.draw(&mut []);
            frame.size = (size.0 - offset.0 * 2.0, size.1 - offset.1 * 2.0);
            fx.render(&mut frame);
            frame.size = size;
            gpu.unpremultiply(&mut frame, overlay, size);
            gpu.restore(saved);
        })
    }
}

/// The GPU times of a scene's phases: (name, from, to) in seconds, and the times seen.
struct Phases {
    phases: Vec<(&'static str, f32, f32, Vec<std::time::Duration>)>,
}

impl Phases {
    fn new(phases: &[(&'static str, f32, f32)]) -> Phases {
        Phases { phases: phases.iter().map(|(n, a, b)| (*n, *a, *b, Vec::new())).collect() }
    }

    fn add(&mut self, t: f32, gpu: Option<std::time::Duration>) {
        let Some(g) = gpu else { return };
        if let Some(p) = self.phases.iter_mut().find(|p| t >= p.1 && t < p.2) {
            p.3.push(g);
        }
    }

    fn report(&self) -> String {
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
        let lines: Vec<String> = self
            .phases
            .iter()
            .filter(|p| !p.3.is_empty())
            .map(|(n, a, b, times)| {
                let mean = times.iter().sum::<std::time::Duration>() / times.len() as u32;
                let max = times.iter().max().copied().unwrap_or_default();
                format!("  {n} ({a:.2}-{b:.2} s): GPU {:.3} ms a frame on average, {:.3} ms at most", ms(mean), ms(max))
            })
            .collect();
        let worst = self.phases.iter().flat_map(|p| p.3.iter()).max().copied().unwrap_or_default();
        format!("GPU per frame by phase, knobs and interactions as the shell draws them:\n{}\nworst {:.3} ms", lines.join("\n"), ms(worst))
    }
}

/// Smoothstep easing for the controls scene.
fn ease(a: f32, b: f32, t0: f32, t1: f32, t: f32) -> f32 {
    let k = ((t - t0) / (t1 - t0)).clamp(0.0, 1.0);
    a + (b - a) * k * k * (3.0 - 2.0 * k)
}

/// `fx-check controls THEME out=DIR [speed=K]` renders a 420 × 420 panel with a
/// slider dragged and let go twice, another stepped by the wheel, an audio device and a
/// segment picked, a switch turned on and off, and a square button picked, the theme's
/// knobs on the thumbs and its interactions over all; the frames at the preview's strip
/// times, and the GPU's time for every frame, by phase.
pub(super) fn controls_scene(theme: Theme, p: &Palette, out: &Path, speed: f32) -> Result<String, String> {
    use crate::themes::fx::knob::Hand;
    use crate::themes::fx::palette::alpha;
    let (w, h) = (420, 420);
    let target = gpu().layer(w, h, false);
    let base = premul(p.bg).repeat((w * h) as usize);
    let clear = alpha(p.bg, 0.0);
    let wanted = frames(&[0.6, 1.0, 1.25, 1.6, 2.15, 2.45, 2.95, 3.45, 4.05, 4.45]);
    let end = 4.4 + 0.6 / speed.max(0.01);
    let fx_clock = EffectClock::new(0, speed);
    let mut fx = theme.interactions(p, fx_clock);
    let hand = |size: f32, travel: f32, hovered: bool, pressed: bool, pointer: (f32, f32)| Hand {
        size,
        travel,
        checked: true,
        hovered,
        pressed,
        pointer,
        switch_area: None,
    };
    let volume_at = |t: f32| if t < 1.2 { ease(0.2, 0.85, 0.3, 1.1, t) } else { ease(0.85, 0.45, 1.3, 1.6, t) };
    let dragging = |t: f32| (t > 0.25 && t < 1.15) || (t > 1.25 && t < 1.65);
    let brightness_at = |t: f32| 0.4 + 0.05 * [1.8, 1.9, 2.0, 2.1].iter().filter(|s| t >= **s).count() as f32;
    let volume_knob = |t: f32| {
        let size = if dragging(t) { 20.0 } else { 18.0 };
        (size, volume_at(t) * (300.0 - size))
    };
    // The volume slider's pointer x, in the slider's coordinates.
    let volume_pointer = |t: f32, knob_x: f32| {
        if t < 0.3 {
            ease(knob_x + 180.0, knob_x + 9.0, 0.0, 0.28, t)
        } else if t < 1.75 {
            knob_x + 9.0
        } else {
            ease(knob_x + 9.0, knob_x + 190.0, 1.75, 2.05, t)
        }
    };
    let (size0, x0) = volume_knob(0.0);
    let mut volume = theme.knob(p, &hand(size0, x0, true, false, (volume_pointer(0.0, x0) - x0, 10.0 - (10.0 - size0 / 2.0))));
    let mut brightness = theme.knob(p, &hand(18.0, brightness_at(0.0) * 282.0, false, false, (230.0 - brightness_at(0.0) * 282.0, 9.0)));
    let switch_hand = |on: bool, x: f32, hovered: bool| Hand {
        size: 14.0,
        travel: x,
        checked: on,
        hovered,
        pressed: false,
        pointer: (18.0 - x, 7.0),
        switch_area: Some(Rect::new(-x, -3.0, 36.0, 20.0)),
    };
    let mut switch = theme.knob(p, &switch_hand(false, 3.0, false));
    for k in [&mut volume, &mut brightness, &mut switch] {
        k.set_frame_rate(0);
    }
    let mut rects = Rects::default();
    let mut cost = ShellCost::new();
    let mut phases = Phases::new(&[
        ("drag", 0.25, 1.15),
        ("let go", 1.15, 1.25),
        ("drag again, let go", 1.25, 1.8),
        ("wheel", 1.8, 2.3),
        ("device picked", 2.3, 2.8),
        ("segment picked", 2.8, 3.3),
        ("switch on, off", 3.3, 4.3),
        ("button picked", 4.3, 6.0),
    ]);
    let (mut last_volume, mut last_brightness) = (x0, brightness_at(0.0) * 282.0);
    let mut switch_on = false;
    let mut switch_at = -10.0;
    let mut done = [false; 7];
    let mut log = Vec::new();
    let n_end = (end * 60.0).ceil() as u32;
    for n in 1..=n_end.max(wanted.iter().max().copied().unwrap_or(0) * 2) {
        let t = n as f32 / 60.0;
        // The script, as ControlsScene's onPreviewTimeChanged plays it.
        let (vs, vx) = volume_knob(t);
        let center = (80.0 + vx + vs / 2.0, 50.0);
        if dragging(t) && vx != last_volume {
            fx.slide(center, vx - last_volume);
        }
        last_volume = vx;
        let mut once = |i: usize, at: f32| {
            let fire = t >= at && !done[i];
            if fire {
                done[i] = true;
            }
            fire
        };
        if once(0, 1.15) {
            fx.release(center);
        }
        if once(1, 1.65) {
            fx.release(center);
        }
        let bx = brightness_at(t) * 282.0;
        if bx != last_brightness {
            fx.slide((80.0 + bx + 9.0, 290.0), bx - last_brightness);
        }
        last_brightness = bx;
        let pick_middle = |fx: &mut Box<dyn InteractionEffect>, r: Rect| fx.pick(r, (r.x + r.w / 2.0, r.y + r.h / 2.0));
        if once(2, 2.3) {
            pick_middle(&mut fx, Rect::new(88.0, 114.0, 14.0, 14.0));
        }
        if once(3, 2.8) {
            pick_middle(&mut fx, Rect::new(230.0, 162.0, 74.0, 26.0));
        }
        if once(4, 3.3) {
            fx.toggle(Rect::new(80.0, 220.0, 36.0, 20.0), true);
        }
        if once(5, 3.9) {
            fx.toggle(Rect::new(80.0, 220.0, 36.0, 20.0), false);
        }
        if once(6, 4.3) {
            pick_middle(&mut fx, Rect::new(11.0, 330.0, 38.0, 38.0));
        }
        let on = (3.3..3.9).contains(&t);
        if on != switch_on {
            switch_on = on;
            switch_at = t;
        }
        let k = ((t - switch_at) / 0.18).min(1.0);
        let thumb_x = if switch_on { 3.0 + 16.0 * k } else { 19.0 - 16.0 * k.max(0.0) };
        // The knobs follow their controls, and every effect steps a virtual 1/60 s.
        volume.set(&hand(vs, vx, t < 2.1, dragging(t), (volume_pointer(t, vx) - vx, vs / 2.0)));
        brightness.set(&hand(18.0, bx, t > 1.7 && t < 2.3, false, (230.0 - bx, 9.0)));
        switch.set(&switch_hand(switch_on, thumb_x, t > 3.1 && t < 4.25));
        for k in [&mut volume, &mut brightness, &mut switch] {
            k.advance(1.0 / 60.0);
        }
        fx.advance(1.0 / 60.0);
        phases.add(t, cost.draw(&mut [&mut *volume, &mut *switch, &mut *brightness], &mut *fx, (16.0, 16.0)));
        if n % 2 == 1 || !wanted.contains(&(n / 2)) {
            continue;
        }
        let picked = t >= 4.3;
        let groups = vec![
            vec![
                (
                    Rect::new(11.0, 330.0, 38.0, 38.0),
                    3.0,
                    1.0,
                    alpha(p.accent, if picked { 0.12 } else { 0.0 }),
                    alpha(p.accent, if picked { 0.45 } else { 0.0 }),
                ),
                (Rect::new(21.0, 340.0, 18.0, 18.0), 4.0, 2.0, clear, if picked { p.accent } else { p.subtext }),
                (Rect::new(80.0, 46.0, 300.0, 8.0), 4.0, 0.0, alpha(p.surface2, 0.5), clear),
                (Rect::new(80.0, 46.0, volume_at(t) * 300.0, 8.0), 4.0, 0.0, p.accent, clear),
            ],
            vec![
                (Rect::new(88.0, 84.0, 14.0, 14.0), 7.0, 2.0, if t < 2.3 { p.accent } else { clear }, p.accent),
                (Rect::new(88.0, 114.0, 14.0, 14.0), 7.0, 2.0, if t >= 2.3 { p.accent } else { clear }, p.accent),
                (Rect::new(80.0, 160.0, 300.0, 30.0), 5.0, 1.0, alpha(p.overlay, 0.08), alpha(p.overlay, 0.24)),
                (Rect::new(82.0 + if t >= 2.8 { 148.0 } else { 0.0 }, 162.0, 74.0, 26.0), 3.0, 1.0, alpha(p.accent, 0.2), p.accent),
                (Rect::new(80.0, 220.0, 36.0, 20.0), 10.0, 0.0, if switch_on { p.accent } else { alpha(p.surface2, 0.4) }, clear),
            ],
            vec![
                (Rect::new(80.0, 286.0, 300.0, 8.0), 4.0, 0.0, alpha(p.surface2, 0.5), clear),
                (Rect::new(80.0, 286.0, brightness_at(t) * 300.0, 8.0), 4.0, 0.0, p.yellow, clear),
            ],
        ];
        let knobs: Vec<(&mut dyn KnobEffect, (f32, f32))> =
            vec![(&mut *volume, (80.0 + vx, 50.0 - vs / 2.0)), (&mut *switch, (80.0 + thumb_x, 223.0)), (&mut *brightness, (80.0 + bx, 281.0))];
        render(&target, &base, |frame| ControlsFrame { rects: &mut rects, groups, knobs, fx: &mut *fx }.render(frame));
        log.push(capture(&target, out, n)?);
    }
    log.push(phases.report());
    Ok(log.join("\n"))
}

/// `fx-check picks THEME out=DIR [speed=K]` renders a 420 × 300 scene with a bar's clock clicked
/// near its end, a bar icon, a panel's row clicked on its label, and a square button, the
/// theme's pick effect from each click; the frames at the preview's strip times and around
/// each later pick, and the GPU's time for every frame, by phase.
pub(super) fn picks_scene(theme: Theme, p: &Palette, out: &Path, speed: f32) -> Result<String, String> {
    use crate::themes::fx::palette::alpha;
    let (w, h) = (420, 300);
    let target = gpu().layer(w, h, false);
    let mut base = premul(p.bg).repeat((w * h) as usize);
    fill_bar(&mut base, w, 40, premul(p.mantle));
    let clear = alpha(p.bg, 0.0);
    let wanted = frames(&[0.33, 0.37, 0.42, 0.5, 0.6, 0.75, 0.95, 1.3, 1.5, 2.2, 2.4, 3.1, 3.3]);
    let end = 3.0 + 0.9 / speed.max(0.01);
    let mut fx = theme.interactions(p, EffectClock::new(0, speed));
    let clock = Rect::new(112.0, 5.0, 168.0, 30.0);
    let bell = Rect::new(338.0, 5.0, 30.0, 30.0);
    let row = Rect::new(70.0, 120.0, 320.0, 30.0);
    let button = Rect::new(9.0, 200.0, 38.0, 38.0);
    let script = [(0.3, clock, 0.82, 0.5), (1.2, bell, 0.4, 0.6), (2.1, row, 0.22, 0.5), (3.0, button, 0.5, 0.5)];
    let mut done = [false; 4];
    let mut rects = Rects::default();
    let mut cost = ShellCost::new();
    let mut phases = Phases::new(&[("clock picked", 0.3, 1.2), ("bar icon picked", 1.2, 2.1), ("row picked", 2.1, 3.0), ("button picked", 3.0, 5.0)]);
    let mut log = Vec::new();
    for n in 1..=((end * 60.0).ceil() as u32).max(wanted.iter().max().copied().unwrap_or(0) * 2) {
        let t = n as f32 / 60.0;
        for (i, (at, r, u, v)) in script.iter().enumerate() {
            if t >= *at && !done[i] {
                done[i] = true;
                fx.pick(*r, (r.x + r.w * u, r.y + r.h * v));
            }
        }
        fx.advance(1.0 / 60.0);
        phases.add(t, cost.draw(&mut [], &mut *fx, (0.0, 0.0)));
        if n % 2 == 1 || !wanted.contains(&(n / 2)) {
            continue;
        }
        let lit = |at: f32| if t >= at { alpha(p.accent, 0.14) } else { clear };
        let on = |i: usize| if t >= 2.1 { i == 1 } else { i == 0 };
        let mut group = vec![
            (Rect::new(12.0, 16.0, 8.0, 8.0), 4.0, 0.0, p.surface2, clear),
            (Rect::new(26.0, 16.0, 22.0, 8.0), 4.0, 0.0, p.accent, clear),
            (Rect::new(54.0, 16.0, 8.0, 8.0), 4.0, 0.0, p.surface2, clear),
            (Rect::new(68.0, 16.0, 8.0, 8.0), 4.0, 0.0, p.surface2, clear),
            (clock, 4.0, if t >= 0.3 { 1.0 } else { 0.0 }, lit(0.3), alpha(p.accent, 0.5)),
            (bell, 4.0, 0.0, lit(1.2), clear),
            (Rect::new(346.0, 13.0, 14.0, 14.0), 7.0, 2.0, clear, p.text),
            (Rect::new(384.0, 13.0, 14.0, 14.0), 3.0, 2.0, clear, p.subtext),
            (button, 3.0, 1.0, alpha(p.accent, if t >= 3.0 { 0.12 } else { 0.0 }), alpha(p.accent, if t >= 3.0 { 0.45 } else { 0.0 })),
            (Rect::new(19.0, 210.0, 18.0, 18.0), 4.0, 2.0, clear, if t >= 3.0 { p.accent } else { p.subtext }),
        ];
        for i in 0..3 {
            let y = 84.0 + i as f32 * 36.0;
            group.push((Rect::new(70.0, y, 320.0, 30.0), 4.0, 0.0, if on(i) { alpha(p.accent, 0.1) } else { clear }, clear));
            group.push((Rect::new(80.0, y + 8.0, 14.0, 14.0), 7.0, 2.0, if on(i) { p.accent } else { clear }, p.accent));
        }
        render(&target, &base, |frame| ControlsFrame { rects: &mut rects, groups: vec![group], knobs: Vec::new(), fx: &mut *fx }.render(frame));
        log.push(capture(&target, out, n)?);
    }
    log.push(phases.report());
    Ok(log.join("\n"))
}

/// The bar's color over the top `height` rows of `base` (`width` px wide).
fn fill_bar(base: &mut [u8], width: u32, height: u32, c: [u8; 4]) {
    for px in base[..(width * height * 4) as usize].as_chunks_mut::<4>().0 {
        px.copy_from_slice(&c);
    }
}
