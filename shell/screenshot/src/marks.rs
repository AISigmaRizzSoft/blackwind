// SPDX-License-Identifier: MIT
//! What the user puts on a picture. Positions are on the picture.
use crate::view::{Picture, Rect};
use bw_native::{BOTTOM, LEFT, RIGHT, TOP};
use bwtext::{Fit, Font, Fonts, Ink, Motion, Span};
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

/// One of the two points that a shape is made of
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    From,
    To,
}

/// Where a shape can be taken to change it: at which point's place from the left and from the top, if at any.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grip {
    x: Option<End>,
    y: Option<End>,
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
    /// Of each byte of the text. All bytes of a letter have the same one.
    colors: Vec<u32>,
    size: f32,
    /// Of the next letter
    color: u32,
    /// Its corner
    at: Point,
    laid: bwtext::Text,
    /// Where the next letter goes, in bytes
    next: usize,
    /// The other end of what is chosen, if something is
    other: usize,
}

/// Letters with their colors, to put into a text
#[derive(Clone, Default)]
pub struct Piece {
    text: String,
    colors: Vec<u32>,
}

impl Piece {
    pub fn text(&self) -> &str {
        &self.text
    }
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
        let laid = lay_out(fonts, "", &[], size as f32);
        let mut t = Text {
            fonts: fonts.clone(),
            text: String::new(),
            colors: vec![],
            size: size as f32,
            color,
            at: (x, y),
            laid,
            next: 0,
            other: 0,
        };
        t.at.1 -= t.line_height() as i32 / 2;
        t
    }

    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    fn lay_out(&mut self) {
        self.laid = lay_out(&self.fonts, &self.text, &self.colors, self.size);
    }

    /// What is chosen, which can be nothing.
    fn range(&self) -> std::ops::Range<usize> {
        self.next.min(self.other)..self.next.max(self.other)
    }

    pub fn chosen(&self) -> Piece {
        Piece { text: self.text[self.range()].into(), colors: self.colors[self.range()].into() }
    }

    /// Of what is chosen, or of the next letter.
    pub fn color(&self) -> u32 {
        self.colors[self.range()].first().copied().unwrap_or(self.color)
    }

    /// Color what is chosen, or else the next letters. True if something was chosen.
    pub fn paint(&mut self, color: u32) -> bool {
        let range = self.range();
        self.color = color;
        self.colors[range.clone()].fill(color);
        self.lay_out();
        !range.is_empty()
    }

    fn paint_all(&mut self, color: u32) {
        self.color = color;
        self.colors.fill(color);
        self.lay_out();
    }

    /// The next letter is like the one before it.
    fn take_color(&mut self) {
        let near = self.next.saturating_sub(1);
        self.color = self.colors.get(near).copied().unwrap_or(self.color);
    }

    /// Write this where the cursor is, instead of what is chosen.
    pub fn write(&mut self, more: &str) {
        self.put(&Piece { text: more.into(), colors: vec![self.color(); more.len()] });
    }

    /// The same with colors of its own.
    pub fn put(&mut self, more: &Piece) {
        self.color = self.color();
        let range = self.range();
        self.next = range.start + more.text.len();
        self.other = self.next;
        self.text.replace_range(range.clone(), &more.text);
        self.colors.splice(range, more.colors.iter().copied());
        self.lay_out();
    }

    /// Remove what is chosen, or the letter before the cursor.
    pub fn take_back(&mut self) {
        let color = self.color();
        if self.next == self.other {
            let last = self.text[..self.next].chars().next_back();
            self.other = self.next - last.map_or(0, char::len_utf8);
        }
        self.write("");
        self.color = color;
    }

    /// Remove what is chosen, or the letter after the cursor.
    pub fn delete(&mut self) {
        let color = self.color();
        if self.next == self.other {
            self.step(Go::Right);
        }
        self.write("");
        self.color = color;
    }

    pub fn choose_all(&mut self) {
        (self.other, self.next) = (0, self.text.len());
    }

    /// Choose the word at the cursor, or what is between words.
    pub fn choose_word(&mut self) {
        let (_, start, line) = self.line();
        let end = start + line.len();
        let kind = |c: char| (c.is_alphanumeric() || c == '_', c.is_whitespace());
        let (before, after) = (&self.text[start..self.next], &self.text[self.next..end]);
        // At the end of a line it is the last one.
        let Some(at) = after.chars().next().or(before.chars().next_back()).map(kind) else { return };
        let long = |c: &char| kind(*c) == at;
        let (left, right) = (before.chars().rev().take_while(long), after.chars().take_while(long));
        let (left, right) = (left.map(char::len_utf8).sum::<usize>(), right.map(char::len_utf8).sum::<usize>());
        (self.other, self.next) = (self.next - left, self.next + right);
    }

    /// Where what is chosen is.
    pub fn boxes(&self) -> Vec<Rect> {
        let (range, high) = (self.range(), self.line_height());
        let (mut start, mut all) = (0, vec![]);
        for (i, line) in self.text.split('\n').enumerate() {
            let end = start + line.len();
            let (from, to) = (range.start.max(start), range.end.min(end));
            let laid = lay_out(&self.fonts, line, &self.colors[start..end], self.size);
            let mut parts = if from < to { laid.between(from - start, to - start) } else { vec![] };
            if range.start <= end && range.end > end {
                // The end of the line is chosen too.
                parts.push((laid.cursor(line.len()), self.size / 3.0));
            }
            let y = self.at.1 + (i as f32 * high) as i32;
            let bottom = self.at.1 + ((i + 1) as f32 * high) as i32;
            all.extend(parts.into_iter().map(|(x, w)| {
                let (left, right) = (x.round() as i32, (x + w).round() as i32);
                Rect { x: self.at.0 + left, y, w: right - left, h: bottom - y }
            }));
            start = end + 1;
        }
        all
    }

    /// The line with the cursor: its number, where it starts, and what is in it.
    fn line(&self) -> (usize, usize, &str) {
        let start = self.text[..self.next].rfind('\n').map_or(0, |i| i + 1);
        let line = self.text[start..].split('\n').next().unwrap_or_default();
        (self.text[..start].matches('\n').count(), start, line)
    }

    /// Move the cursor, and choose what it goes over if it `chooses`.
    pub fn go(&mut self, to: Go, chooses: bool) {
        let range = self.range();
        match to {
            // Out of what is chosen, to that side.
            Go::Left if !chooses && !range.is_empty() => self.next = range.start,
            Go::Right if !chooses && !range.is_empty() => self.next = range.end,
            _ => self.step(to),
        }
        if !chooses {
            self.other = self.next;
        }
        self.take_color();
    }

    fn step(&mut self, to: Go) {
        let (number, start, line) = self.line();
        let (end, at) = (start + line.len(), self.next - start);
        let along = |motion| {
            let there = start + lay_out(&self.fonts, line, &self.colors[start..end], self.size).moved(at, motion);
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
                return self.go_to((c.x, (c.y as f32 + high / 2.0 + by) as i32), true);
            }
        };
    }

    /// Move the cursor to this point of the picture.
    pub fn go_to(&mut self, (x, y): Point, chooses: bool) {
        let Some((line, at)) = self.laid.hit((x - self.at.0) as f32, (y - self.at.1) as f32) else { return };
        let start = self.text.split('\n').take(line).map(|l| l.len() + 1).sum::<usize>();
        self.next = (start + at).min(self.text.len());
        if !chooses {
            self.other = self.next;
        }
        self.take_color();
    }

    /// It says the same, looks the same and is in the same place.
    pub fn is_same(&self, other: &Text) -> bool {
        self.text == other.text && self.colors == other.colors && self.size == other.size && self.at == other.at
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
        let colors = &self.colors[start..start + line.len()];
        let x = lay_out(&self.fonts, line, colors, self.size).cursor(self.next - start);
        let (above, high) = (number as f32, self.line_height());
        Rect { x: self.at.0 + x.round() as i32, y: self.at.1 + (above * high) as i32, w: 2, h: high.ceil() as i32 }
    }
}

fn font(size: f32) -> Font {
    Font { size, weight: 700, ..Font::default() }
}

fn lay_out(fonts: &Fonts, text: &str, colors: &[u32], size: f32) -> bwtext::Text {
    let mut start = 0;
    let runs = colors.chunk_by(|a, b| a == b).map(|run| {
        start += run.len();
        Span { range: start - run.len()..start, color: Some(run[0]), ..Span::default() }
    });
    fonts.lay_out(text, &runs.collect::<Vec<_>>(), &font(size), None, Fit::default())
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

fn scaled(v: i32, by: i32, of: i32) -> i32 {
    (v as f32 * by as f32 / of as f32).round() as i32
}

/// The corner of what has these proportions, begins at the first point, and reaches as far as the second one.
fn in_shape(from: Point, to: Point, (w, h): Point) -> Point {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let (x, y) = (dx.abs(), dy.abs());
    let is_wide = i64::from(x) * i64::from(h) >= i64::from(y) * i64::from(w);
    let (x, y) = if is_wide { (x, scaled(h, x, w)) } else { (scaled(w, y, h), y) };
    (from.0 + if dx < 0 { -x } else { x }, from.1 + if dy < 0 { -y } else { y })
}

/// The point nearest to the second one that is at a multiple of 15 degrees from the first one.
fn at_neat_angle(from: Point, to: Point) -> Point {
    const STEP: f32 = std::f32::consts::PI / 12.0;
    let (dx, dy) = ((to.0 - from.0) as f32, (to.1 - from.1) as f32);
    let (sin, cos) = ((dy.atan2(dx) / STEP).round() * STEP).sin_cos();
    let long = dx * cos + dy * sin;
    (from.0 + (long * cos).round() as i32, from.1 + (long * sin).round() as i32)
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

    /// It has two ends instead of corners.
    pub fn is_line(&self) -> bool {
        matches!(self, Mark::Shape { kind: Kind::Line | Kind::Arrow, .. })
    }

    /// Where it can be taken to change its shape, and where on the picture that is.
    pub fn grips(&self) -> Vec<(Point, Grip)> {
        let (Mark::Shape { from, to, .. } | Mark::Pixels { from, to, .. }) = self else { return vec![] };
        if self.is_line() {
            return [(*from, End::From), (*to, End::To)].map(|(p, e)| (p, Grip { x: Some(e), y: Some(e) })).to_vec();
        }
        // The nearer one to the left or top, and the other one.
        let ends = |from: i32, to: i32| if from <= to { (End::From, End::To) } else { (End::To, End::From) };
        let ((left, right), (top, bottom)) = (ends(from.0, to.0), ends(from.1, to.1));
        let r = self.outline();
        // No room for those in the middle of short sides.
        let sides = |start: i32, long: i32, a: End, b: End| {
            let all = [(start, Some(a)), (start + long / 2, None), (start + long - 1, Some(b))];
            all.into_iter().filter(move |(_, end)| end.is_some() || long >= 60)
        };
        let columns = sides(r.x, r.w, left, right).collect::<Vec<_>>();
        let rows = sides(r.y, r.h, top, bottom);
        let all =
            rows.flat_map(|(y, down)| columns.iter().map(move |(x, along)| ((*x, y), Grip { x: *along, y: down })));
        all.filter(|(_, g)| g.x.is_some() || g.y.is_some()).collect()
    }

    /// What is being made ends here now. If it is `neat`, squares are square, circles round, and lines at neat angles.
    pub fn end_at(&mut self, at: Point, neat: bool) {
        let is_line = self.is_line();
        if let Mark::Shape { from, to, .. } | Mark::Pixels { from, to, .. } = self {
            *to = match neat {
                true if is_line => at_neat_angle(*from, at),
                true => in_shape(*from, at, (1, 1)),
                false => at,
            };
        }
    }

    /// The same with what this grip holds this far away. If it is `neat`, lines are at neat angles, and everything else
    /// keeps its proportions.
    pub fn reshaped(&self, grip: Grip, (dx, dy): Point, neat: bool) -> Mark {
        let is_line = self.is_line();
        let mut new = self.clone();
        let (Mark::Shape { from, to, .. } | Mark::Pixels { from, to, .. }) = &mut new else { return new };
        let (w, h) = ((to.0 - from.0).abs(), (to.1 - from.1).abs());
        // The one that is held, and the one that stays.
        let (x, stays_x) = if grip.x == Some(End::From) { (&mut from.0, &mut to.0) } else { (&mut to.0, &mut from.0) };
        let (y, stays_y) = if grip.y == Some(End::From) { (&mut from.1, &mut to.1) } else { (&mut to.1, &mut from.1) };
        let there = (*x + if grip.x.is_some() { dx } else { 0 }, *y + if grip.y.is_some() { dy } else { 0 });
        let stays = (*stays_x, *stays_y);
        // What has no width or height has no proportions either.
        let keeps = neat && w > 0 && h > 0;
        (*x, *y) = match (grip.x, grip.y) {
            _ if neat && is_line => at_neat_angle(stays, there),
            (Some(_), Some(_)) if keeps => in_shape(stays, there, (w, h)),
            _ => there,
        };
        // From a side, it grows to both sides of the middle.
        let around = |a: &mut i32, b: &mut i32, long: i32| {
            let (low, high) = if a <= b { (a, b) } else { (b, a) };
            *low = (*low + *high - long).div_euclid(2);
            *high = *low + long;
        };
        match (grip.x, grip.y) {
            (Some(_), None) if keeps => around(y, stays_y, scaled(h, (*x - stays.0).abs(), w)),
            (None, Some(_)) if keeps => around(x, stays_x, scaled(w, (*y - stays.1).abs(), h)),
            _ => {}
        }
        new
    }

    /// The edges of it that this grip is at, for the pointer. None for the end of a line.
    pub fn edges(&self, grip: Grip) -> u32 {
        if self.is_line() {
            return 0;
        }
        let r = self.outline();
        let Some(((x, y), _)) = self.grips().into_iter().find(|(_, g)| *g == grip) else { return 0 };
        let along = [(x == r.x, LEFT), (x == r.right() - 1, RIGHT)];
        let down = [(y == r.y, TOP), (y == r.bottom() - 1, BOTTOM)];
        along.into_iter().chain(down).filter(|(is, _)| *is).fold(0, |all, (_, edge)| all | edge)
    }

    /// How thick its lines are, or how large its letters or squares.
    pub fn size(&self) -> u32 {
        match self {
            Mark::Pen { width, .. } | Mark::Shape { width, .. } => *width,
            Mark::Pixels { side, .. } => *side,
            Mark::Text(t) => t.size as u32,
        }
    }

    /// A text can have others too.
    pub fn color(&self) -> Option<u32> {
        match self {
            Mark::Pen { color, .. } | Mark::Shape { color, .. } => Some(*color),
            Mark::Pixels { .. } => None,
            Mark::Text(t) => Some(t.colors.first().copied().unwrap_or(t.color)),
        }
    }

    pub fn paint(&mut self, new: u32) {
        match self {
            Mark::Pen { color, .. } | Mark::Shape { color, .. } => *color = new,
            Mark::Pixels { .. } => {}
            Mark::Text(t) => t.paint_all(new),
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
                // All letters have a color of their own.
                let ink = Ink { x: t.at.0 as f32, y: t.at.1 as f32, ..Ink::default() };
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
        let go = |t: &mut Text, all: &[Go]| all.iter().for_each(|to| t.go(*to, false));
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
        t.go_to((0, 50), false);
        t.write("O");
        t.go_to((900, 50), false);
        t.write(".");
        assert_eq!(t.text(), "One two!xf.");
    }

    #[test]
    fn taking_shapes_by_grips() {
        let shape = |kind, from, to| Mark::Shape { kind, width: 4, color: WHITE, from, to };
        // Drawn from the right to the left
        let r = shape(Kind::Rectangle, (120, 20), (20, 100));
        let grips = r.grips();
        assert_eq!(grips.len(), 8);
        let ((x, y), corner) = grips[0];
        assert!((x, y) == (r.outline().x, r.outline().y) && r.edges(corner) == LEFT | TOP);
        // It goes past the other corner, and is another one then.
        let new = r.reshaped(corner, (150, 10), false);
        assert_eq!(new.outline(), Rect::between((120, 30), (170, 100)).grown(6));
        assert_eq!(new.edges(corner), RIGHT | TOP);
        // Sides move only in one direction.
        let (_, side) = grips.iter().find(|(_, g)| r.edges(*g) == BOTTOM).unwrap();
        assert_eq!(r.reshaped(*side, (99, 9), false).outline(), Rect::between((20, 20), (120, 109)).grown(6));
        // A small one has only corners, a line has ends, and a text nothing.
        assert_eq!(shape(Kind::Ellipse, (0, 0), (30, 30)).grips().len(), 4);
        let line = shape(Kind::Arrow, (0, 0), (90, 50));
        assert_eq!(line.grips().iter().map(|g| g.0).collect::<Vec<_>>(), [(0, 0), (90, 50)]);
        assert_eq!(line.reshaped(line.grips()[1].1, (-9, 5), false).grips()[1].0, (81, 55));
        assert!(Mark::Text(Text::new(&Fonts::built_in(), 20, WHITE, (0, 0))).grips().is_empty());
    }

    #[test]
    fn coloring() {
        const RED: u32 = 0xffff_0000;
        const BLUE: u32 = 0xff00_00ff;
        let mut t = Text::new(&Fonts::built_in(), 20, WHITE, (0, 0));
        t.write("añb");
        // Only the one in the middle, which has two bytes.
        t.go(Go::Left, false);
        t.go(Go::Left, true);
        assert!(t.paint(RED) && t.color() == RED);
        assert_eq!(t.colors, [WHITE, RED, RED, WHITE]);
        let red = t.chosen();
        // What is written next is like what is before it, unless the user wants something else.
        t.go(Go::Right, false);
        t.write("1");
        assert!(!t.paint(BLUE));
        t.take_back();
        t.write("2");
        assert_eq!((t.text(), &t.colors[..]), ("añ2b", &[WHITE, RED, RED, BLUE, WHITE][..]));
        // Pieces keep their colors, and all of it can have one.
        t.go(Go::End, false);
        t.put(&red);
        t.write("c");
        assert_eq!((t.text(), &t.colors[5..]), ("añ2bñc", &[RED, RED, WHITE][..]));
        let mut mark = Mark::Text(t);
        mark.paint(BLUE);
        assert!(mark.color() == Some(BLUE) && matches!(&mark, Mark::Text(t) if t.colors == [BLUE; 8]));
    }

    #[test]
    fn choosing() {
        let mut t = Text::new(&Fonts::built_in(), 20, WHITE, (10, 50));
        t.write("one two\nfä");
        assert!(t.chosen().text().is_empty() && t.boxes().is_empty());
        t.go(Go::Left, true);
        assert_eq!(t.chosen().text(), "ä");
        t.write("ed");
        // Over the end of a line, which is chosen as well
        [Go::Home, Go::Left, Go::Left].iter().for_each(|to| t.go(*to, *to != Go::Home));
        assert_eq!((t.chosen().text(), t.boxes().len()), ("o\n", 2));
        t.go(Go::Right, false);
        assert_eq!((t.chosen().text(), t.cursor().x), ("", 10));
        t.go(Go::Up, false);
        t.go(Go::RightWord, true);
        t.go(Go::Left, false);
        t.write(".");
        assert_eq!(t.text(), ".one two\nfed");

        t.go_to((900, 50), false);
        t.choose_word();
        assert_eq!(t.chosen().text(), "two");
        let all = t.boxes();
        assert!(all.len() == 1 && all[0].x > 10 && all[0].right() - t.cursor().x <= 1, "{all:?}");
        t.take_back();
        t.choose_word();
        assert_eq!(t.chosen().text(), " ");
        t.delete();
        t.go_to((900, 50), true);
        t.choose_all();
        assert_eq!((t.chosen().text(), t.boxes().len()), (".one\nfed", 3));
        t.write("");
        t.choose_word();
        assert!(t.is_empty() && t.chosen().text().is_empty());
    }

    /// With Shift
    #[test]
    fn neatly() {
        let shape = |kind, to| Mark::Shape { kind, width: 2, color: WHITE, from: (100, 100), to };
        let ends = |m: &Mark| match m {
            Mark::Shape { from, to, .. } | Mark::Pixels { from, to, .. } => (*from, *to),
            _ => unreachable!(),
        };
        let made = |mut m: Mark, at| {
            m.end_at(at, true);
            ends(&m).1
        };
        // The longer side counts, in all four directions.
        let square = |at| made(shape(Kind::Ellipse, (0, 0)), at);
        assert_eq!(
            [(150, 120), (80, 130), (30, 95), (140, 60)].map(square),
            [(150, 150), (70, 130), (30, 30), (140, 60)]
        );
        assert_eq!(made(Mark::Pixels { side: 8, from: (100, 100), to: (0, 0) }, (100, 60)), (140, 60));
        let line = |at| made(shape(Kind::Arrow, (0, 0)), at);
        assert_eq!(
            [(200, 104), (97, 20), (150, 146), (100, 100)].map(line),
            [(200, 100), (100, 20), (148, 148), (100, 100)]
        );
        assert_eq!(line((187, 150)), (187, 150), "30 degrees");

        // By a corner, a side, and past the other side: always twice as wide as high.
        let wide = shape(Kind::Rectangle, (180, 140));
        let grip = |x, y| Grip { x, y };
        let (low, right) = (grip(Some(End::To), Some(End::To)), grip(Some(End::To), None));
        assert_eq!(ends(&wide.reshaped(low, (20, 1), true)), ((100, 100), (200, 150)));
        assert_eq!(ends(&wide.reshaped(low, (-100, 0), true)), ((100, 100), (20, 140)));
        assert_eq!(ends(&wide.reshaped(right, (40, 77), true)), ((100, 90), (220, 150)));
        let up = grip(Some(End::From), Some(End::From));
        assert_eq!(ends(&wide.reshaped(up, (0, -20), true)), ((60, 80), (180, 140)));
        // A flat one has no proportions to keep.
        let flat = shape(Kind::Rectangle, (180, 100));
        assert_eq!(ends(&flat.reshaped(low, (5, 9), true)).1, (185, 109));
        let slope = shape(Kind::Line, (150, 150));
        let start = grip(Some(End::From), Some(End::From));
        assert_eq!(ends(&slope.reshaped(start, (0, 47), true)), ((100, 150), (150, 150)));
    }
}
