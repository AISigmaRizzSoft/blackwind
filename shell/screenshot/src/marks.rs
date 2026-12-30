// SPDX-License-Identifier: MIT
//! What the user puts on a picture. Positions are on the picture.
use crate::view::{Picture, Rect};
use bwtext::{Fit, Font, Fonts, Ink, Motion};
use std::rc::Rc;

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
}

#[derive(Clone)]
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

#[derive(Clone)]
pub struct Text {
    fonts: Fonts,
    text: String,
    size: f32,
    color: u32,
    /// Its corner
    at: Point,
    laid: bwtext::Text,
    /// Where the next letter goes, in bytes
    next: usize,
}

/// Where the cursor of a text can go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Go {
    Left,
    Right,
    LeftWord,
    RightWord,
    Up,
    Down,
    /// To the start or end of the line
    Home,
    End,
}

impl Text {
    /// The first line will be in the middle of this height.
    pub fn new(fonts: &Fonts, size: u32, color: u32, (x, y): Point) -> Text {
        let laid = lay_out(fonts, "", size as f32);
        let mut t =
            Text { fonts: fonts.clone(), text: String::new(), size: size as f32, color, at: (x, y), laid, next: 0 };
        t.at.1 -= t.line_height() as i32 / 2;
        t
    }

    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
    }

    pub fn size(&self) -> u32 {
        self.size as u32
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    fn lay_out(&mut self) {
        self.laid = lay_out(&self.fonts, &self.text, self.size);
    }

    /// Write this where the cursor is.
    pub fn write(&mut self, more: &str) {
        self.text.insert_str(self.next, more);
        self.next += more.len();
        self.lay_out();
    }

    /// Remove the letter before the cursor.
    pub fn take_back(&mut self) {
        if let Some(last) = self.text[..self.next].chars().next_back() {
            self.next -= last.len_utf8();
            self.text.remove(self.next);
            self.lay_out();
        }
    }

    /// Remove the letter after the cursor.
    pub fn delete(&mut self) {
        let from = self.next;
        self.go(Go::Right);
        self.text.replace_range(from..self.next, "");
        self.next = from;
        self.lay_out();
    }

    /// The line with the cursor: its number, where it starts, and what is in it.
    fn line(&self) -> (usize, usize, &str) {
        let start = self.text[..self.next].rfind('\n').map_or(0, |i| i + 1);
        let line = self.text[start..].split('\n').next().unwrap_or_default();
        (self.text[..start].matches('\n').count(), start, line)
    }

    /// Move the cursor.
    pub fn go(&mut self, to: Go) {
        let (number, start, line) = self.line();
        let (end, at) = (start + line.len(), self.next - start);
        let along = |motion| {
            let there = start + lay_out(&self.fonts, line, self.size).moved(at, motion);
            // Past an end of the line is the next one.
            match motion {
                Motion::Left | Motion::LeftWord if self.next == start => start.saturating_sub(1),
                Motion::Right | Motion::RightWord if self.next == end => (end + 1).min(self.text.len()),
                _ => there,
            }
        };
        self.next = match to {
            Go::Left => along(Motion::Left),
            Go::Right => along(Motion::Right),
            Go::LeftWord => along(Motion::LeftWord),
            Go::RightWord => along(Motion::RightWord),
            Go::Home => start,
            Go::End => end,
            Go::Up if number == 0 => 0,
            Go::Down if end == self.text.len() => end,
            Go::Up | Go::Down => {
                let (c, high) = (self.cursor(), self.line_height());
                let by = if to == Go::Up { -high } else { high };
                return self.go_to((c.x, (c.y as f32 + high / 2.0 + by) as i32));
            }
        };
    }

    /// Move the cursor to this point of the picture.
    pub fn go_to(&mut self, (x, y): Point) {
        let Some((line, at)) = self.laid.hit((x - self.at.0) as f32, (y - self.at.1) as f32) else { return };
        let start = self.text.split('\n').take(line).map(|l| l.len() + 1).sum::<usize>();
        self.next = (start + at).min(self.text.len());
    }

    /// It says the same, looks the same and is in the same place.
    pub fn is_same(&self, other: &Text) -> bool {
        self.text == other.text && self.size == other.size && self.at == other.at
    }

    pub fn resize(&mut self, size: u32) {
        self.size = size as f32;
        self.lay_out();
    }

    fn line_height(&self) -> f32 {
        self.fonts.line_height(&font(self.size))
    }

    /// Where the next letter goes: a thin line.
    pub fn cursor(&self) -> Rect {
        let (number, start, line) = self.line();
        let x = lay_out(&self.fonts, line, self.size).cursor(self.next - start);
        let (above, high) = (number as f32, self.line_height());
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

/// How far this is from the line between two points.
fn away((x, y): Point, (ax, ay): Point, (bx, by): Point) -> f32 {
    let (dx, dy) = ((bx - ax) as f32, (by - ay) as f32);
    let (px, py) = ((x - ax) as f32, (y - ay) as f32);
    let along = ((px * dx + py * dy) / (dx * dx + dy * dy).max(1.0)).clamp(0.0, 1.0);
    (px - along * dx).hypot(py - along * dy)
}

/// Make this part of a picture new after marks changed there. Returns what is new, which can be more of it.
pub fn put_again(p: &mut Picture, clean: &Picture, marks: &[Rc<Mark>], part: Rect) -> Rect {
    // All that lies on each other there has to be put on it again in the same order.
    let mut all = part;
    loop {
        let more = marks.iter().map(|m| m.reach()).filter(|r| r.overlap(all).is_some()).fold(all, |a, r| a.with(r));
        if more == all {
            break;
        }
        all = more;
    }
    p.show(clean, all, (0, 0));
    marks.iter().filter(|m| m.reach().overlap(all).is_some()).for_each(|m| m.put_on(p));
    all
}

impl Mark {
    /// Is this on it? Only on the line of shapes, as there is something else inside.
    pub fn has(&self, at: Point) -> bool {
        const REACH: f32 = 6.0;
        let near = |width: u32, points: &[Point]| {
            points.windows(2).any(|p| away(at, p[0], p[1]) <= width as f32 / 2.0 + REACH)
        };
        match self {
            Mark::Pen { width, points, .. } => near(*width, points),
            Mark::Shape { kind, width, from, to, .. } => match kind {
                Kind::Line | Kind::Arrow => near(*width, &[*from, *to]),
                Kind::Rectangle => near(*width, &[*from, (to.0, from.1), *to, (from.0, to.1), *from]),
                Kind::Ellipse => {
                    // Enough points of it for any size.
                    let middle = ((from.0 + to.0) as f32 / 2.0, (from.1 + to.1) as f32 / 2.0);
                    let (a, b) = ((from.0 - to.0) as f32 / 2.0, (from.1 - to.1) as f32 / 2.0);
                    let point = |i: i32| {
                        let (sin, cos) = (i as f32 / 64.0 * std::f32::consts::TAU).sin_cos();
                        ((middle.0 + a * cos).round() as i32, (middle.1 + b * sin).round() as i32)
                    };
                    near(*width, &(0..=64).map(point).collect::<Vec<_>>())
                }
            },
            Mark::Pixels { .. } | Mark::Text(_) => self.outline().has(at),
        }
    }

    /// The same, this far away.
    pub fn moved(&self, (dx, dy): Point) -> Mark {
        let by = |p: &mut Point| *p = (p.0 + dx, p.1 + dy);
        let mut new = self.clone();
        match &mut new {
            Mark::Pen { points, .. } => points.iter_mut().for_each(by),
            Mark::Shape { from, to, .. } | Mark::Pixels { from, to, .. } => [from, to].into_iter().for_each(by),
            Mark::Text(t) => by(&mut t.at),
        }
        new
    }

    /// How thick its lines are, or how large its letters or squares.
    pub fn size(&self) -> u32 {
        match self {
            Mark::Pen { width, .. } | Mark::Shape { width, .. } => *width,
            Mark::Pixels { side, .. } => *side,
            Mark::Text(t) => t.size as u32,
        }
    }

    pub fn resize(&mut self, size: u32) {
        match self {
            Mark::Pen { width, .. } | Mark::Shape { width, .. } => *width = size,
            Mark::Pixels { side, .. } => *side = size,
            Mark::Text(t) => t.resize(size),
        }
    }

    /// What to show around it.
    pub fn outline(&self) -> Rect {
        match self {
            Mark::Shape { width, from, to, .. } => Rect::between(*from, *to).grown(*width as i32 / 2 + 4),
            Mark::Text(t) => {
                let (w, h) = t.laid.size();
                Rect { x: t.at.0, y: t.at.1, w: w.ceil() as i32, h: h.ceil() as i32 }.grown(3)
            }
            _ => self.bounds(),
        }
    }

    /// All that it may change or depends on.
    fn reach(&self) -> Rect {
        match self {
            // It is about all of the squares that it cuts.
            Mark::Pixels { side, .. } => self.bounds().grown(*side as i32),
            _ => self.bounds(),
        }
    }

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

    /// It has to look as if all were put on the picture from the start.
    #[test]
    fn changing_a_mark_under_others() {
        let mut clean = Picture::empty(200, 160);
        clean
            .pixels
            .iter_mut()
            .enumerate()
            .for_each(|(i, p)| *p = 0xff00_0000 | (i as u32).wrapping_mul(0x9e37_79b9) >> 8);
        let shape = |kind, from, to| Mark::Shape { kind, width: 5, color: WHITE, from, to };
        let mut marks = [
            shape(Kind::Ellipse, (20, 20), (90, 80)),
            Mark::Pixels { side: 12, from: (60, 30), to: (121, 71) },
            shape(Kind::Line, (110, 60), (150, 90)),
            shape(Kind::Rectangle, (170, 130), (190, 150)),
            Mark::Pixels { side: 9, from: (140, 80), to: (160, 100) },
        ]
        .map(Rc::new)
        .to_vec();
        let all = |marks: &[Rc<Mark>]| {
            let mut p = clean.clone();
            marks.iter().for_each(|m| m.put_on(&mut p));
            p.pixels
        };
        let mut p = clean.clone();
        put_again(&mut p, &clean, &marks, clean.whole());
        assert!(p.pixels == all(&marks));
        for i in 0..marks.len() {
            let old = marks[i].bounds();
            marks[i] = Rc::new(marks[i].moved((-7, 11)));
            let part = old.with(marks[i].bounds());
            put_again(&mut p, &clean, &marks, part);
            assert!(p.pixels == all(&marks), "mark {i}");
        }
        let old = marks.remove(1);
        put_again(&mut p, &clean, &marks, old.bounds());
        assert!(p.pixels == all(&marks));
    }

    #[test]
    fn pointing_at_marks() {
        let shape = |kind| Mark::Shape { kind, width: 4, color: WHITE, from: (20, 20), to: (120, 80) };
        for kind in [Kind::Rectangle, Kind::Ellipse] {
            assert!(shape(kind).has((70, 20)) && shape(kind).has((121, 50)) && !shape(kind).has((70, 50)));
        }
        assert!(shape(Kind::Rectangle).has((20, 20)) && !shape(Kind::Ellipse).has((20, 20)));
        assert!(shape(Kind::Line).has((70, 52)) && !shape(Kind::Line).has((20, 80)));
        assert!(Mark::Pixels { side: 8, from: (20, 20), to: (120, 80) }.has((70, 50)));
        assert!(shape(Kind::Line).moved((100, 0)).has((170, 52)));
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

    #[test]
    fn moving_the_cursor() {
        let mut t = Text::new(&Fonts::built_in(), 20, WHITE, (10, 50));
        t.write("one two\nfä");
        let go = |t: &mut Text, all: &[Go]| all.iter().for_each(|to| t.go(*to));
        go(&mut t, &[Go::Left, Go::Left]);
        t.write("x");
        assert_eq!(t.text(), "one two\nxfä");
        // Over the ends of lines, and not out of the text
        go(&mut t, &[Go::Home, Go::Left]);
        t.write("!");
        go(&mut t, &[Go::LeftWord, Go::Home, Go::Left, Go::Up]);
        t.delete();
        assert_eq!(t.text(), "ne two!\nxfä");
        go(&mut t, &[Go::Down, Go::End, Go::Right, Go::Down]);
        t.take_back();
        t.delete();
        assert_eq!(t.text(), "ne two!\nxf");
        // A line's end is something to delete as well.
        go(&mut t, &[Go::Up, Go::End]);
        t.delete();
        assert_eq!(t.text(), "ne two!xf");
        // At a point: the start, and far to the right
        t.go_to((0, 50));
        t.write("O");
        t.go_to((900, 50));
        t.write(".");
        assert_eq!(t.text(), "One two!xf.");
    }
}
