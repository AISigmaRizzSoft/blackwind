// SPDX-License-Identifier: MIT
//! What the user puts on a picture. Positions are on the picture.
use crate::view::{Picture, Rect};
use bw_app::symbols::Symbol;
use bwtext::{Fit, Font, Fonts, Ink};

type Point = (i32, i32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Rectangle,
    Ellipse,
    Arrow,
    Line,
}

impl Kind {
    pub fn next(self) -> Kind {
        match self {
            Kind::Rectangle => Kind::Ellipse,
            Kind::Ellipse => Kind::Arrow,
            Kind::Arrow => Kind::Line,
            Kind::Line => Kind::Rectangle,
        }
    }

    pub fn look(self) -> (Symbol, &'static str) {
        match self {
            Kind::Rectangle => (Symbol::Rectangle, "Rectangle"),
            Kind::Ellipse => (Symbol::Ellipse, "Ellipse"),
            Kind::Arrow => (Symbol::Arrow, "Arrow"),
            Kind::Line => (Symbol::Line, "Line"),
        }
    }
}

pub enum Mark {
    /// What the pen drew in one go
    Pen {
        width: u32,
        color: u32,
        points: Vec<Point>,
    },
    Shape {
        kind: Kind,
        width: u32,
        color: u32,
        from: Point,
        to: Point,
    },
    /// Squares with this side instead of the pixels
    Pixels {
        side: u32,
        from: Point,
        to: Point,
    },
    Text(Text),
}

pub struct Text {
    fonts: Fonts,
    text: String,
    size: f32,
    color: u32,
    /// Its corner
    at: Point,
    laid: bwtext::Text,
}

impl Text {
    /// The first line will be in the middle of this height.
    pub fn new(fonts: &Fonts, size: u32, color: u32, (x, y): Point) -> Text {
        let laid = lay_out(fonts, "", size as f32);
        let mut t = Text { fonts: fonts.clone(), text: String::new(), size: size as f32, color, at: (x, y), laid };
        t.at.1 -= t.line_height() as i32 / 2;
        t
    }

    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn write(&mut self, more: &str) {
        self.text.push_str(more);
        self.laid = lay_out(&self.fonts, &self.text, self.size);
    }

    pub fn take_back(&mut self) {
        self.text.pop();
        self.write("");
    }

    pub fn resize(&mut self, size: u32) {
        self.size = size as f32;
        self.write("");
    }

    fn line_height(&self) -> f32 {
        self.fonts.line_height(&font(self.size))
    }

    /// Where the next letter goes: a thin line.
    pub fn cursor(&self) -> Rect {
        let last = self.text.rsplit('\n').next().unwrap_or_default();
        let x = lay_out(&self.fonts, last, self.size).cursor(last.len());
        let (above, high) = (self.text.matches('\n').count() as f32, self.line_height());
        Rect { x: self.at.0 + x.round() as i32, y: self.at.1 + (above * high) as i32, w: 2, h: high.ceil() as i32 }
    }
}

fn font(size: f32) -> Font {
    Font { size, weight: 700, ..Font::default() }
}

fn lay_out(fonts: &Fonts, text: &str, size: f32) -> bwtext::Text {
    fonts.lay_out(text, &[], &font(size), None, Fit::default())
}

/// The two ends of an arrow's head, next to its tip.
fn head((ax, ay): Point, (bx, by): Point, width: u32) -> [Point; 2] {
    let (dx, dy) = ((ax - bx) as f32, (ay - by) as f32);
    let long = dx.hypot(dy);
    let size = (10.0 + 3.0 * width as f32).min(long);
    let back = dy.atan2(dx);
    [-0.5, 0.5].map(|turn| {
        let (sin, cos) = (back + turn as f32).sin_cos();
        (bx + (size * cos).round() as i32, by + (size * sin).round() as i32)
    })
}

impl Mark {
    /// All that it may change.
    pub fn bounds(&self) -> Rect {
        match self {
            Mark::Pen { width, points, .. } => {
                let start = points.first().map_or(Rect::between((0, 0), (0, 0)), |p| Rect::between(*p, *p));
                points.iter().fold(start, |all, p| all.with(Rect::between(*p, *p))).grown(*width as i32 / 2 + 2)
            }
            Mark::Shape { kind, width, from, to, .. } => {
                // The head of a short arrow is wider than it is long.
                let head = if *kind == Kind::Arrow { 10 + 3 * *width as i32 } else { 0 };
                Rect::between(*from, *to).grown(*width as i32 / 2 + 2 + head)
            }
            Mark::Pixels { from, to, .. } => Rect::between(*from, *to),
            Mark::Text(t) => {
                let (w, h) = t.laid.size();
                let all = Rect { x: t.at.0, y: t.at.1, w: w.ceil() as i32 + 1, h: h.ceil() as i32 + 1 };
                // Some letters reach out of their line.
                all.with(t.cursor()).grown(t.size as i32 / 2)
            }
        }
    }

    pub fn put_on(&self, p: &mut Picture) {
        match self {
            Mark::Pen { width, color, points } => {
                points.windows(2).for_each(|pair| p.line(pair[0], pair[1], *width, *color));
            }
            Mark::Shape { kind, width, color, from, to } => match kind {
                Kind::Line => p.line(*from, *to, *width, *color),
                Kind::Arrow => {
                    p.line(*from, *to, *width, *color);
                    head(*from, *to, *width).into_iter().for_each(|end| p.line(*to, end, *width, *color));
                }
                Kind::Rectangle => {
                    let corners = [*from, (to.0, from.1), *to, (from.0, to.1), *from];
                    corners.windows(2).for_each(|c| p.line(c[0], c[1], *width, *color));
                }
                Kind::Ellipse => p.ellipse(Rect::between(*from, *to), *width, *color),
            },
            Mark::Pixels { side, from, to } => p.pixelate(Rect::between(*from, *to), *side as i32),
            Mark::Text(t) => {
                let color = [16, 8, 0, 24].map(|s| (t.color >> s & 255) as f32 / 255.0);
                let ink = Ink { x: t.at.0 as f32, y: t.at.1 as f32, color, ..Ink::default() };
                let width = p.w as usize;
                t.laid.draw(&mut p.pixels, width, &ink, &[]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: u32 = 0xffff_ffff;

    /// Nothing may change out of its bounds: what is there would stay when it goes.
    #[test]
    fn staying_in_bounds() {
        let shape = |kind, from, to| Mark::Shape { kind, width: 7, color: WHITE, from, to };
        let mut text = Text::new(&Fonts::built_in(), 20, WHITE, (40, 50));
        text.write("Wj\nfÄg");
        let marks = [
            shape(Kind::Rectangle, (30, 40), (90, 60)),
            shape(Kind::Ellipse, (90, 60), (30, 40)),
            shape(Kind::Ellipse, (50, 40), (50, 60)),
            shape(Kind::Arrow, (30, 40), (90, 60)),
            shape(Kind::Arrow, (50, 50), (52, 50)),
            shape(Kind::Line, (30, 40), (90, 60)),
            Mark::Pen { width: 5, color: WHITE, points: vec![(30, 30), (60, 70), (80, 20)] },
            Mark::Text(text),
        ];
        for (i, mark) in marks.iter().enumerate() {
            let mut p = Picture::empty(130, 120);
            mark.put_on(&mut p);
            let (w, bounds) = (p.w, mark.bounds());
            let changed = p.pixels.iter().enumerate().filter(|(_, p)| **p != 0);
            let places: Vec<_> = changed.map(|(i, _)| (i as i32 % w, i as i32 / w)).collect();
            assert!(places.len() > 20 && places.iter().all(|at| bounds.has(*at)), "mark {i}: {}", places.len());
        }
    }

    #[test]
    fn writing() {
        let mut t = Text::new(&Fonts::built_in(), 20, WHITE, (10, 50));
        let start = t.cursor();
        assert!(t.is_empty() && start.x == 10 && start.has((10, 50)));
        t.write("a ");
        let after = t.cursor();
        assert!(!t.is_empty() && after.x > start.x + 6 && after.y == start.y);
        t.write("\n");
        assert_eq!((t.cursor().x, t.cursor().y > start.y), (10, true));
        t.take_back();
        assert_eq!(t.cursor(), after);
    }
}
