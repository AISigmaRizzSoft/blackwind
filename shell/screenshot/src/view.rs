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

/// What the user holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// A new part, from this corner.
    New(i32, i32),
    /// All of it, taken this far from its corner.
    Move(i32, i32),
    /// Some of its edges.
    Edges(u32),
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
            Hold::New(..) => Shape::Arrow,
            Hold::Move(..) => Shape::Move,
            Hold::Edges(e) => Shape::for_edges(*e),
        }
    }

    /// The part now that the pointer is here, on a picture of this size. What the user holds can be another edge
    /// afterwards, if they dragged one past the other.
    pub fn drag(&mut self, part: Option<Rect>, (x, y): (i32, i32), (w, h): (i32, i32)) -> Option<Rect> {
        let (x, y) = (x.clamp(0, w - 1), y.clamp(0, h - 1));
        match *self {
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
        let pixels = self.pixels.iter().map(|p| 0xff00_0000 | (p >> 1 & 0x7f_7f7f)).collect();
        Picture { pixels, ..*self }
    }

    fn row(&mut self, x: i32, y: i32, w: i32) -> &mut [u32] {
        let at = (y * self.w + x) as usize;
        &mut self.pixels[at..at + w as usize]
    }

    /// The part of `from`, which has the same size, in place of ours. Any of it may be outside.
    pub fn show(&mut self, from: &Picture, r: Rect) {
        let Some(r) = self.whole().overlap(r) else { return };
        for y in r.y..r.bottom() {
            let at = (y * self.w + r.x) as usize;
            self.row(r.x, y, r.w).copy_from_slice(&from.pixels[at..at + r.w as usize]);
        }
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

    /// A line around the part, and its handles.
    pub fn frame(&mut self, r: Rect, color: u32) {
        for side in [
            Rect { h: 2, y: r.y - 1, ..r },
            Rect { h: 2, y: r.bottom() - 1, ..r },
            Rect { w: 2, x: r.x - 1, ..r },
            Rect { w: 2, x: r.right() - 1, ..r },
        ] {
            self.fill(side, color);
        }
        r.handles().into_iter().for_each(|h| self.dot(h, color));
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
    fn parts() {
        let whole = Picture { w: 4, h: 3, pixels: (0..12).collect() };
        assert_eq!(whole.cut(Rect { x: 1, y: 1, w: 2, h: 2 }).pixels, [5, 6, 9, 10]);
    }
}
