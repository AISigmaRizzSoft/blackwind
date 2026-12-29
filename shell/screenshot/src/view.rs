// SPDX-License-Identifier: MIT
//! The picture, the part of it that is chosen, and how both are drawn.
use bw_native::{Shape, BOTTOM, LEFT, RIGHT, TOP};

/// How close to a handle or edge the pointer takes hold of it.
const REACH: i32 = 10;
const HANDLE: i32 = 6;

/// Pixels, 0xAARRGGBB with colors premultiplied.
#[derive(Clone)]
pub struct Picture {
    pub w: i32,
    pub h: i32,
    pub pixels: Vec<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    /// With this much more on each side.
    pub fn grown(&self, by: i32) -> Rect {
        Rect { x: self.x - by, y: self.y - by, w: self.w + 2 * by, h: self.h + 2 * by }
    }

    /// With these two points in opposite corners, both part of it.
    pub fn between((ax, ay): (i32, i32), (bx, by): (i32, i32)) -> Rect {
        Rect { x: ax.min(bx), y: ay.min(by), w: (ax - bx).abs() + 1, h: (ay - by).abs() + 1 }
    }

    pub fn right(&self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }

    /// The same, seen from this point.
    pub fn from(&self, (x, y): (i32, i32)) -> Rect {
        Rect { x: self.x - x, y: self.y - y, ..*self }
    }

    pub fn overlap(&self, o: Rect) -> Option<Rect> {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        let (w, h) = (self.right().min(o.right()) - x, self.bottom().min(o.bottom()) - y);
        (w > 0 && h > 0).then_some(Rect { x, y, w, h })
    }

    pub fn has(&self, (x, y): (i32, i32)) -> bool {
        (self.x..self.right()).contains(&x) && (self.y..self.bottom()).contains(&y)
    }

    /// Corners and the middles of the edges.
    fn handles(&self) -> [(i32, i32); 8] {
        let (l, r, t, b) = (self.x, self.right() - 1, self.y, self.bottom() - 1);
        let (cx, cy) = ((l + r) / 2, (t + b) / 2);
        [(l, t), (cx, t), (r, t), (l, cy), (r, cy), (l, b), (cx, b), (r, b)]
    }
}

fn darkened(p: u32) -> u32 {
    0xff00_0000 | (p >> 1 & 0x7f_7f7f)
}

/// What the user holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// A new part, from this corner.
    New(i32, i32),
    /// All of it, taken this far from its corner.
    Move(i32, i32),
    /// Some of its edges.
    Edges(u32),
    /// The pen: the part stays.
    Draw,
}

impl Hold {
    /// What a button that goes down here takes hold of.
    pub fn at(part: Option<Rect>, (x, y): (i32, i32)) -> Hold {
        let Some(p) = part else { return Hold::New(x, y) };
        let around = Rect { x: p.x - REACH, y: p.y - REACH, w: p.w + 2 * REACH, h: p.h + 2 * REACH };
        if !around.has((x, y)) {
            return Hold::New(x, y);
        }
        // The nearer one, if it is too small to tell them apart.
        let near = |v: i32, low: i32, high: i32, first: u32, second: u32| {
            let (a, b) = ((v - low).abs(), (v - high).abs());
            match a.min(b) <= REACH {
                true if a < b => first,
                true => second,
                false => 0,
            }
        };
        match near(x, p.x, p.right() - 1, LEFT, RIGHT) | near(y, p.y, p.bottom() - 1, TOP, BOTTOM) {
            0 => Hold::Move(x - p.x, y - p.y),
            edges => Hold::Edges(edges),
        }
    }

    pub fn shape(&self) -> Shape {
        match self {
            Hold::New(..) | Hold::Draw => Shape::Arrow,
            Hold::Move(..) => Shape::Move,
            Hold::Edges(e) => Shape::for_edges(*e),
        }
    }

    /// The part now that the pointer is here, on a picture of this size. What the user holds can be another edge
    /// afterwards, if they dragged one past the other.
    pub fn drag(&mut self, part: Option<Rect>, (x, y): (i32, i32), (w, h): (i32, i32)) -> Option<Rect> {
        let (x, y) = (x.clamp(0, w - 1), y.clamp(0, h - 1));
        match *self {
            Hold::Draw => part,
            Hold::New(ax, ay) => Some(Rect::between((ax.clamp(0, w - 1), ay.clamp(0, h - 1)), (x, y))),
            Hold::Move(dx, dy) => {
                let p = part?;
                Some(Rect { x: (x - dx).clamp(0, w - p.w), y: (y - dy).clamp(0, h - p.h), ..p })
            }
            Hold::Edges(mut e) => {
                let p = part?;
                let (mut l, mut r, mut t, mut b) = (p.x, p.right() - 1, p.y, p.bottom() - 1);
                (l, r) = (if e & LEFT != 0 { x } else { l }, if e & RIGHT != 0 { x } else { r });
                (t, b) = (if e & TOP != 0 { y } else { t }, if e & BOTTOM != 0 { y } else { b });
                if l > r {
                    e ^= if e & (LEFT | RIGHT) != 0 { LEFT | RIGHT } else { 0 };
                }
                if t > b {
                    e ^= if e & (TOP | BOTTOM) != 0 { TOP | BOTTOM } else { 0 };
                }
                *self = Hold::Edges(e);
                Some(Rect::between((l, t), (r, b)))
            }
        }
    }
}

impl Picture {
    pub fn empty(w: i32, h: i32) -> Picture {
        Picture { w, h, pixels: vec![0; (w * h).max(0) as usize] }
    }

    pub fn whole(&self) -> Rect {
        Rect { x: 0, y: 0, w: self.w, h: self.h }
    }

    /// A copy of this part, which has to be inside.
    pub fn cut(&self, r: Rect) -> Picture {
        let rows = self.pixels.chunks(self.w as usize).skip(r.y as usize).take(r.h as usize);
        let pixels = rows.flat_map(|row| &row[r.x as usize..r.right() as usize]).copied().collect();
        Picture { w: r.w, h: r.h, pixels }
    }

    pub fn darker(&self) -> Picture {
        let pixels = self.pixels.iter().map(|p| darkened(*p)).collect();
        Picture { pixels, ..*self }
    }

    /// Make this part ours darker, as `from` has it at `(dx, dy)` further on.
    pub fn shade(&mut self, from: &Picture, r: Rect, (dx, dy): (i32, i32)) {
        self.show(from, r, (dx, dy));
        let Some(r) = self.whole().overlap(r) else { return };
        for y in r.y..r.bottom() {
            self.row(r.x, y, r.w).iter_mut().for_each(|p| *p = darkened(*p));
        }
    }

    fn row(&mut self, x: i32, y: i32, w: i32) -> &mut [u32] {
        let at = (y * self.w + x) as usize;
        &mut self.pixels[at..at + w as usize]
    }

    /// This part of ours, as `from` has it at `(dx, dy)` further on. Any of it may be outside.
    pub fn show(&mut self, from: &Picture, r: Rect, (dx, dy): (i32, i32)) {
        let there = from.whole().from((dx, dy));
        let Some(r) = self.whole().overlap(r).and_then(|r| r.overlap(there)) else { return };
        for y in r.y..r.bottom() {
            let at = ((y + dy) * from.w + r.x + dx) as usize;
            self.row(r.x, y, r.w).copy_from_slice(&from.pixels[at..at + r.w as usize]);
        }
    }

    /// A line with round ends, this thick.
    pub fn line(&mut self, a: (i32, i32), b: (i32, i32), width: u32, color: u32) {
        let half = width as f32 / 2.0;
        let reach = half.ceil() as i32 + 1;
        let (from, to) = (Rect::between(a, b), self.whole());
        let around = Rect { x: from.x - reach, y: from.y - reach, w: from.w + 2 * reach, h: from.h + 2 * reach };
        let Some(r) = to.overlap(around) else { return };
        let (ax, ay) = (a.0 as f32, a.1 as f32);
        let (dx, dy) = (b.0 as f32 - ax, b.1 as f32 - ay);
        let long = dx * dx + dy * dy;
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                let (px, py) = (x as f32 - ax, y as f32 - ay);
                // The nearest point of the line.
                let t = if long == 0.0 { 0.0 } else { ((px * dx + py * dy) / long).clamp(0.0, 1.0) };
                let cover = (half + 0.5 - (px - t * dx).hypot(py - t * dy)).clamp(0.0, 1.0);
                if cover > 0.0 {
                    let under = &mut self.pixels[(y * self.w + x) as usize];
                    let mix = |shift: u32| {
                        let (new, old) = ((color >> shift & 0xff) as f32, (*under >> shift & 0xff) as f32);
                        ((old + (new - old) * cover).round() as u32) << shift
                    };
                    *under = 0xff00_0000 | mix(16) | mix(8) | mix(0);
                }
            }
        }
    }

    /// A ring as wide as the pen, to point with, and its middle.
    pub fn ring(width: u32, color: u32) -> (Picture, (u32, u32)) {
        let radius = (width as f32 / 2.0).max(2.0);
        let middle = radius.ceil() as i32 + 2;
        let mut ring = Picture::empty(2 * middle + 1, 2 * middle + 1);
        for (i, p) in ring.pixels.iter_mut().enumerate() {
            let (x, y) = ((i as i32 % ring.w - middle) as f32, (i as i32 / ring.w - middle) as f32);
            let off = (x.hypot(y) - radius).abs();
            // Dark outside of the color, so that it shows on anything.
            if off <= 0.7 {
                *p = color;
            } else if off <= 1.7 {
                *p = 0xa000_0000;
            }
        }
        (ring, (middle as u32, middle as u32))
    }

    fn fill(&mut self, r: Rect, color: u32) {
        let (x, y) = (r.x.max(0), r.y.max(0));
        let (w, h) = (r.right().min(self.w) - x, r.bottom().min(self.h) - y);
        for y in y..y + h.max(0) {
            if w > 0 {
                self.row(x, y, w).fill(color);
            }
        }
    }

    fn dot(&mut self, (cx, cy): (i32, i32), color: u32) {
        for y in -HANDLE..=HANDLE {
            let half = f64::from(HANDLE * HANDLE - y * y).sqrt() as i32;
            self.fill(Rect { x: cx - half, y: cy + y, w: 2 * half + 1, h: 1 }, color);
        }
    }

    /// A line around the part, and its handles if it can be taken by them.
    pub fn frame(&mut self, r: Rect, color: u32, handles: bool) {
        for side in [
            Rect { h: 2, y: r.y - 1, ..r },
            Rect { h: 2, y: r.bottom() - 1, ..r },
            Rect { w: 2, x: r.x - 1, ..r },
            Rect { w: 2, x: r.right() - 1, ..r },
        ] {
            self.fill(side, color);
        }
        r.handles().into_iter().filter(|_| handles).for_each(|h| self.dot(h, color));
    }

    /// Put another picture on this one, with its corner here.
    pub fn put(&mut self, other: &Picture, (x, y): (i32, i32)) {
        for (i, p) in other.pixels.iter().enumerate() {
            let at = (x + i as i32 % other.w, y + i as i32 / other.w);
            if !self.whole().has(at) {
                continue;
            }
            let under = &mut self.pixels[(at.1 * self.w + at.0) as usize];
            let rest = 255 - (p >> 24);
            let mix = |shift: u32| ((p >> shift & 0xff) + (*under >> shift & 0xff) * rest / 255).min(255) << shift;
            *under = 0xff00_0000 | mix(16) | mix(8) | mix(0);
        }
    }

    /// As a PNG, without transparency.
    pub fn png(&self) -> std::io::Result<Vec<u8>> {
        let bytes: Vec<u8> = self.pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
        let mut out = vec![];
        let mut e = png::Encoder::new(&mut out, self.w as u32, self.h as u32);
        e.set_color(png::ColorType::Rgb);
        e.set_compression(png::Compression::Fast);
        let mut writer = e.write_header().map_err(std::io::Error::other)?;
        writer.write_image_data(&bytes).map_err(std::io::Error::other)?;
        writer.finish().map_err(std::io::Error::other)?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holding() {
        let part = Some(Rect { x: 100, y: 100, w: 201, h: 101 });
        assert_eq!(Hold::at(None, (5, 6)), Hold::New(5, 6));
        assert_eq!(Hold::at(part, (50, 50)), Hold::New(50, 50));
        assert_eq!(Hold::at(part, (150, 130)), Hold::Move(50, 30));
        assert_eq!(Hold::at(part, (98, 103)), Hold::Edges(LEFT | TOP));
        assert_eq!(Hold::at(part, (200, 205)), Hold::Edges(BOTTOM));
    }

    #[test]
    fn dragging() {
        let size = (640, 400);
        let mut new = Hold::New(50, 60);
        assert_eq!(new.drag(None, (10, 900), size), Some(Rect { x: 10, y: 60, w: 41, h: 340 }));
        let part = Some(Rect { x: 100, y: 100, w: 50, h: 50 });
        assert_eq!(Hold::Move(10, 10).drag(part, (639, 0), size), Some(Rect { x: 590, y: 0, w: 50, h: 50 }));
        // Past the other edge, the pointer holds that one.
        let mut edge = Hold::Edges(LEFT);
        assert_eq!(edge.drag(part, (200, 0), size), Some(Rect { x: 149, y: 100, w: 52, h: 50 }));
        assert_eq!(edge, Hold::Edges(RIGHT));
    }

    #[test]
    fn lines() {
        let mut p = Picture::empty(20, 10);
        p.line((5, 5), (14, 5), 4, 0xffff_ffff);
        let at = |x: usize, y: usize| p.pixels[y * 20 + x];
        assert_eq!((at(5, 5), at(10, 6), at(3, 5), at(10, 9)), (0xffff_ffff, 0xffff_ffff, 0xff80_8080, 0));
        // Off the picture, nothing happens.
        p.line((-50, -50), (-40, -40), 8, 0xffff_ffff);
    }

    #[test]
    fn parts() {
        let whole = Picture { w: 4, h: 3, pixels: (0..12).collect() };
        assert_eq!(whole.cut(Rect { x: 1, y: 1, w: 2, h: 2 }).pixels, [5, 6, 9, 10]);
    }
}
