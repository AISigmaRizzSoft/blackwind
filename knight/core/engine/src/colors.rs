// SPDX-License-Identifier: MIT
//! The color picker: a field with all shades of one hue, and a strip with the hues.
use crate::input::Key;
use crate::paint::Canvas;
use crate::style::{Color, Style};
use crate::tree::{Id, Kind, Node, Rect, Ui};
use crate::Action;

/// Hue from 0 to 360, how much of it there is, and how light it is, both from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Hsv(pub f32, pub f32, pub f32);

impl Hsv {
    fn parts(self) -> [f32; 3] {
        let Hsv(hue, much, light) = self;
        [5.0, 3.0, 1.0].map(|n| {
            let k = (n + hue / 60.0) % 6.0;
            light - light * much * k.min(4.0 - k).clamp(0.0, 1.0)
        })
    }

    fn paint(self) -> Color {
        let [r, g, b] = self.parts();
        Color([r, g, b, 1.0])
    }

    /// 0xAARRGGBB, never transparent
    pub fn color(self) -> u32 {
        self.parts().into_iter().fold(0xff, |all, part| all << 8 | (part * 255.0).round() as u32)
    }

    /// Of this color. What that doesn't say, like the hue of gray, stays as it was.
    pub fn of(color: u32, was: Hsv) -> Hsv {
        if was.color() == color | 0xff00_0000 {
            return was;
        }
        let [r, g, b] = [16, 8, 0].map(|shift| (color >> shift & 0xff) as f32 / 255.0);
        let (most, least) = (r.max(g).max(b), r.min(g).min(b));
        let range = most - least;
        let hue = match range {
            0.0 => was.0,
            _ if most == r => (60.0 * (g - b) / range).rem_euclid(360.0),
            _ if most == g => 60.0 * (b - r) / range + 120.0,
            _ => 60.0 * (r - g) / range + 240.0,
        };
        Hsv(hue, if most == 0.0 { was.1 } else { range / most }, most)
    }
}

/// How far a point is on the way that the middle of the handle can go.
fn along(at: f32, start: f32, long: f32, handle: f32) -> f32 {
    ((at - start - handle / 2.0) / (long - handle).max(1.0)).clamp(0.0, 1.0)
}

/// The field and the strip.
fn places(n: &Node) -> (Rect, Rect) {
    let (area, strip) = (n.content(), n.part("hues"));
    let hues = Rect { x: area.x + area.w - strip.min_width, w: strip.min_width, ..area };
    (Rect { w: (area.w - strip.min_width - strip.margin.width()).max(0.0), ..area }, hues)
}

impl Ui {
    /// A field to pick a color from. Give it 0xRRGGBB.
    pub fn color_picker(&mut self, color: u32) -> Id {
        let hsv = Hsv::of(color, Hsv(0.0, 0.0, 0.0));
        self.create("colorpicker", Kind::Colors { hsv, hues: false })
    }

    /// The color of a color picker: 0xffRRGGBB. Black if it is something else.
    pub fn color(&self, id: Id) -> u32 {
        match self.node(id).kind {
            Kind::Colors { hsv, .. } => hsv.color(),
            _ => 0xff00_0000,
        }
    }

    /// Returns whether that changed it.
    pub fn set_color(&mut self, id: Id, to: u32) -> bool {
        self.sync();
        let Kind::Colors { hsv, .. } = self.node(id).kind else { return false };
        self.set_hsv(id, Hsv::of(to, hsv))
    }

    pub(crate) fn set_hsv(&mut self, id: Id, to: Hsv) -> bool {
        let Kind::Colors { hsv, .. } = &mut self.node_mut(id).kind else { return false };
        let was = std::mem::replace(hsv, to);
        if was != to {
            self.redraw = true;
            self.publish(id);
        }
        was.color() != to.color()
    }

    pub(crate) fn pick(&mut self, id: Id, to: Hsv) {
        self.sync();
        if self.set_hsv(id, to) {
            self.actions.push(Action::Changed(id));
        }
    }

    /// The button went down here: on the field, or on the strip?
    pub(crate) fn hold_color(&mut self, id: Id, x: f32, y: f32) {
        let (field, strip) = places(self.node(id));
        if let Kind::Colors { hues, .. } = &mut self.node_mut(id).kind {
            *hues = x > (field.x + field.w + strip.x) / 2.0;
        }
        self.drag_color(id, x, y);
    }

    pub(crate) fn drag_color(&mut self, id: Id, x: f32, y: f32) {
        let n = self.node(id);
        let Kind::Colors { hsv, hues } = n.kind else { return };
        let ((field, _), handle) = (places(n), n.part("handle").min_width);
        let down = along(y, field.y, field.h, handle);
        let to = if hues {
            Hsv(down * 360.0, hsv.1, hsv.2)
        } else {
            Hsv(hsv.0, along(x, field.x, field.w, handle), 1.0 - down)
        };
        self.pick(id, to);
    }

    /// The arrows go over the field, and Page Up and Down over the strip.
    pub(crate) fn color_key(&mut self, id: Id, key: Key) -> bool {
        const STEP: f32 = 0.02;
        let Kind::Colors { hsv: Hsv(hue, much, light), .. } = self.node(id).kind else { return false };
        let part = |v: f32| v.clamp(0.0, 1.0);
        let to = match key {
            Key::Left => Hsv(hue, part(much - STEP), light),
            Key::Right => Hsv(hue, part(much + STEP), light),
            Key::Up => Hsv(hue, much, part(light + STEP)),
            Key::Down => Hsv(hue, much, part(light - STEP)),
            Key::PageUp => Hsv((hue - 6.0).max(0.0), much, light),
            Key::PageDown => Hsv((hue + 6.0).min(360.0), much, light),
            _ => return false,
        };
        self.pick(id, to);
        true
    }
}

pub(crate) fn paint(n: &Node, now: Hsv, canvas: &mut Canvas, clip: Rect) {
    let (field, strip) = places(n);
    let handle = n.part("handle");
    let (size, scale) = (handle.min_width, canvas.scale);
    let along = |at: f32, start: f32, long: f32| along(at, start * scale, long * scale, size * scale);
    canvas.colors(field, n.part("field"), clip, |x, y| {
        Hsv(now.0, along(x, field.x, field.w), 1.0 - along(y, field.y, field.h)).paint()
    });
    canvas.colors(strip, n.part("hues"), clip, |_, y| Hsv(along(y, strip.y, strip.h) * 360.0, 1.0, 1.0).paint());
    let at = |part: f32, start: f32, long: f32| start + part * (long - size).max(0.0);
    let middle = strip.x + (strip.w - size) / 2.0;
    for (x, y, hsv) in [
        (at(now.1, field.x, field.w), at(1.0 - now.2, field.y, field.h), now),
        (middle, at(now.0 / 360.0, strip.y, strip.h), Hsv(now.0, 1.0, 1.0)),
    ] {
        let look = Style { background: hsv.paint(), ..Style::clone(handle) };
        canvas.decorate(Rect { x, y, w: size, h: size }, &look, clip, &|_| None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors() {
        let black = Hsv(0.0, 0.0, 0.0);
        for color in [0xff8b_6cff, 0xffff_0000, 0xff00_ff01, 0xff8a_5a3c, 0xff39_49ab, 0xffec_407a, 0xffff_ffff] {
            assert_eq!(Hsv::of(color, black).color(), color, "{color:x}");
        }
        assert_eq!(Hsv(360.0, 1.0, 1.0).color(), 0xffff_0000);
        // Gray and black have no hue of their own.
        let blue = Hsv(240.0, 0.5, 0.5);
        assert_eq!(Hsv::of(0x80_8080, blue).0, 240.0);
        assert_eq!(Hsv::of(0, blue), Hsv(240.0, 0.5, 0.0));
    }
}
