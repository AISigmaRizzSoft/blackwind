// SPDX-License-Identifier: MIT
//! The picture, the part of it that is chosen, and how both are drawn.
use bw_native::{Shape, BOTTOM, LEFT, RIGHT, TOP};

/// How close to a handle or edge the pointer takes hold of it.
pub const REACH: i32 = 10;
pub const HANDLE: i32 = 6;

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

    /// The smallest one with both in it.
    pub fn with(&self, o: Rect) -> Rect {
        let last = (self.right().max(o.right()) - 1, self.bottom().max(o.bottom()) - 1);
        Rect::between((self.x.min(o.x), self.y.min(o.y)), last)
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

/// A pixel as it shows here on the screen. What is transparent shows as squares, as in other programs for pictures.
fn solid(p: u32, (x, y): (i32, i32)) -> u32 {
    if p >> 24 == 0xff {
        return p;
    }
    over(p, if (x >> 3 ^ y >> 3) & 1 == 0 { 0xffff_ffff } else { 0xffcc_cccc })
}

/// Put a premultiplied color on another one, in the same way as the compositor.
fn over(top: u32, under: u32) -> u32 {
    let rest = 255 - (top >> 24);
    let part = |s: u32| ((top >> s & 255) + ((under >> s & 255) * rest + 127) / 255).min(255) << s;
    part(24) | part(16) | part(8) | part(0)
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
    /// A pen or the like: the part stays.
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

    /// Turned to the right
    pub fn turned(&self) -> Picture {
        let from = |i: i32| self.pixels[((self.h - 1 - i % self.h) * self.w + i / self.h) as usize];
        Picture { w: self.h, h: self.w, pixels: (0..self.w * self.h).map(from).collect() }
    }

    /// Put a line of premultiplied pixels on it, which has to be inside.
    pub fn blend(&mut self, line: &[u32], (x, y): (i32, i32)) {
        for (d, s) in self.row(x, y, line.len() as i32).iter_mut().zip(line) {
            *d = match *s >> 24 {
                0 if *s == 0 => *d,
                255 => *s,
                _ => over(*s, *d),
            };
        }
    }

    /// A pixel as it shows on the screen
    pub fn solid_at(&self, (x, y): (i32, i32)) -> u32 {
        solid(self.pixels[(y * self.w + x) as usize], (x, y))
    }

    /// This part of it on the screen, darker
    pub fn darker(&self, r: Rect) -> Picture {
        let mut dark = Picture::empty(r.w, r.h);
        dark.shade(self, dark.whole(), (r.x, r.y));
        dark
    }

    /// Make this part ours darker, as `from` has it at `(dx, dy)` further on.
    pub fn shade(&mut self, from: &Picture, r: Rect, (dx, dy): (i32, i32)) {
        self.show_solid(from, r, (dx, dy));
        let Some(r) = self.whole().overlap(r) else { return };
        for y in r.y..r.bottom() {
            self.row(r.x, y, r.w).iter_mut().for_each(|p| *p = darkened(*p));
        }
    }

    /// Like [`Picture::show`], as it shows on the screen
    pub fn show_solid(&mut self, from: &Picture, r: Rect, (dx, dy): (i32, i32)) {
        self.show(from, r, (dx, dy));
        let Some(r) = self.whole().overlap(r) else { return };
        for y in r.y..r.bottom() {
            for (x, p) in (r.x..).zip(self.row(r.x, y, r.w)) {
                *p = solid(*p, (x + dx, y + dy));
            }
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

    /// Paint what is less than half a pixel from a shape. `off` says how far a point is outside of it, or
    /// something less if it is far away.
    fn paint(&mut self, around: Rect, color: u32, off: impl Fn(f32, f32) -> f32) {
        let Some(r) = self.whole().overlap(around) else { return };
        for y in r.y..r.bottom() {
            let mut next = r.x;
            while next < r.right() {
                let (x, off) = (next, off(next as f32, y as f32));
                // Nothing can be nearer than that.
                next += (off as i32).max(1);
                let cover = (0.5 - off).clamp(0.0, 1.0);
                if cover > 0.0 {
                    let under = &mut self.pixels[(y * self.w + x) as usize];
                    let mix = |shift: u32| {
                        let (new, old) = ((color >> shift & 0xff) as f32, (*under >> shift & 0xff) as f32);
                        ((old + (new - old) * cover).round() as u32) << shift
                    };
                    *under = mix(24) | mix(16) | mix(8) | mix(0);
                }
            }
        }
    }

    /// A line with round ends, this thick.
    pub fn line(&mut self, a: (i32, i32), b: (i32, i32), width: u32, color: u32) {
        let half = width as f32 / 2.0;
        let around = Rect::between(a, b).grown(half.ceil() as i32 + 1);
        let (ax, ay) = (a.0 as f32, a.1 as f32);
        let (dx, dy) = (b.0 as f32 - ax, b.1 as f32 - ay);
        let long = dx * dx + dy * dy;
        self.paint(around, color, |x, y| {
            let (px, py) = (x - ax, y - ay);
            // The nearest point of the line.
            let t = if long == 0.0 { 0.0 } else { ((px * dx + py * dy) / long).clamp(0.0, 1.0) };
            (px - t * dx).hypot(py - t * dy) - half
        });
    }

    /// The largest one that fits in there, as a line this thick.
    pub fn ellipse(&mut self, r: Rect, width: u32, color: u32) {
        let (a, b) = ((r.w - 1) as f32 / 2.0, (r.h - 1) as f32 / 2.0);
        if a < 1.0 || b < 1.0 {
            return self.line((r.x, r.y), (r.right() - 1, r.bottom() - 1), width, color);
        }
        let (cx, cy, half) = (r.x as f32 + a, r.y as f32 + b, width as f32 / 2.0);
        self.paint(r.grown(half.ceil() as i32 + 1), color, |x, y| {
            let (x, y) = ((x - cx) / a, (y - cy) / b);
            // How far from the middle, where 1 is on the line, and how fast that changes here.
            let far = x.hypot(y);
            // The rest is only right close to the line.
            let least = (far - 1.0).abs() * a.min(b) - half;
            if least > 2.0 {
                return least;
            }
            let change = (x / a).hypot(y / b).max(1e-6);
            (far * (far - 1.0) / change).abs() - half
        });
    }

    /// Squares with this side in one color each, instead of what is there. They are on a grid of the whole picture, so
    /// that they stay the same while the part changes. A square that is only partly in there still has the color of all
    /// that it would cover, as less of it would say more about single pixels.
    pub fn pixelate(&mut self, r: Rect, side: i32) {
        let Some(r) = self.whole().overlap(r) else { return };
        let (from, corner) = self.clone_part(Rect::between(
            (r.x / side * side, r.y / side * side),
            ((r.right() - 1) / side * side + side - 1, (r.bottom() - 1) / side * side + side - 1),
        ));
        for top in (corner.1..r.bottom()).step_by(side as usize) {
            for left in (corner.0..r.right()).step_by(side as usize) {
                let block = Rect { x: left, y: top, w: side, h: side };
                let there = from.whole().overlap(block.from(corner)).expect("it begins there");
                let (mut sums, count) = ([0u64; 4], (there.w * there.h) as u64);
                for y in there.y..there.bottom() {
                    let at = (y * from.w + there.x) as usize;
                    for p in &from.pixels[at..at + there.w as usize] {
                        [24, 16, 8, 0].iter().zip(&mut sums).for_each(|(shift, s)| *s += u64::from(p >> shift & 0xff));
                    }
                }
                let [alpha, red, green, blue] = sums.map(|s| (s / count) as u32);
                self.fill(
                    block.overlap(r).unwrap_or(Rect { w: 0, ..block }),
                    alpha << 24 | red << 16 | green << 8 | blue,
                );
            }
        }
    }

    /// A copy of what there is of this part, and where that begins.
    fn clone_part(&self, r: Rect) -> (Picture, (i32, i32)) {
        let r = self.whole().overlap(r).unwrap_or(Rect { x: 0, y: 0, w: 0, h: 0 });
        (self.cut(r), (r.x, r.y))
    }

    /// An outline to point with, and its middle, from how far a point is from it. It reaches this far from the middle.
    fn outline(reach: f32, color: u32, off: impl Fn(f32, f32) -> f32) -> (Picture, (u32, u32)) {
        let middle = reach.ceil() as i32 + 2;
        let mut picture = Picture::empty(2 * middle + 1, 2 * middle + 1);
        for (i, p) in picture.pixels.iter_mut().enumerate() {
            let off = off((i as i32 % picture.w - middle) as f32, (i as i32 / picture.w - middle) as f32);
            // Dark outside of the color, so that it shows on anything.
            if off <= 0.7 {
                *p = color;
            } else if off <= 1.7 {
                *p = 0xa000_0000;
            }
        }
        (picture, (middle as u32, middle as u32))
    }

    /// A ring as wide as the pen.
    pub fn ring(width: u32, color: u32) -> (Picture, (u32, u32)) {
        let radius = (width as f32 / 2.0).max(2.0);
        Self::outline(radius, color, |x, y| (x.hypot(y) - radius).abs())
    }

    /// A square with this side.
    pub fn square(side: u32, color: u32) -> (Picture, (u32, u32)) {
        let half = (side as f32 / 2.0).max(2.0);
        Self::outline(half, color, |x, y| (x.abs().max(y.abs()) - half).abs())
    }

    /// A cross with a ring around it: this color above, and the one that it would be instead of below. The gray around
    /// both makes them look the same on anything.
    pub fn sample(new: u32, old: u32) -> (Picture, (u32, u32)) {
        const MIDDLE: i32 = 60;
        let mut picture = Picture::empty(2 * MIDDLE + 1, 2 * MIDDLE + 1);
        for (i, p) in picture.pixels.iter_mut().enumerate() {
            let (x, y) = ((i as i32 % picture.w - MIDDLE) as f32, (i as i32 / picture.w - MIDDLE) as f32);
            let far = x.hypot(y);
            // The picked pixel itself has to be seen.
            let (across, along) = (x.abs().min(y.abs()), x.abs().max(y.abs()));
            let layers = [
                (far - 46.5).abs() - 12.5,
                (far - 46.5).abs() - 11.5,
                (far - 42.5).abs() - 6.5,
                (across - 1.5).max((along - 8.0).abs() - 5.0),
                (across - 0.5).max((along - 8.0).abs() - 4.0),
            ];
            let color = if y < 0.0 { new } else { old };
            for (off, color) in layers.into_iter().zip([0xff20_2020, 0xff80_8080, color, 0xff00_0000, 0xffff_ffff]) {
                let cover = (0.5 - off).clamp(0.0, 1.0);
                let mix = |shift: u32| {
                    let (new, old) = ((color >> shift & 0xff) as f32, (*p >> shift & 0xff) as f32);
                    ((new * cover + old * (1.0 - cover)).round() as u32) << shift
                };
                *p = mix(24) | mix(16) | mix(8) | mix(0);
            }
        }
        (picture, (MIDDLE as u32, MIDDLE as u32))
    }

    /// A line as high as letters, with ends like that of an I.
    pub fn bar(height: u32, color: u32) -> (Picture, (u32, u32)) {
        let half = height as f32 / 2.0;
        Self::outline(half, color, |x, y| {
            let line = x.abs().max(y.abs() - half);
            let ends = (y.abs() - half).abs().max(x.abs() - 3.0);
            line.min(ends)
        })
    }

    pub fn fill(&mut self, r: Rect, color: u32) {
        let (x, y) = (r.x.max(0), r.y.max(0));
        let (w, h) = (r.right().min(self.w) - x, r.bottom().min(self.h) - y);
        for y in y..y + h.max(0) {
            if w > 0 {
                self.row(x, y, w).fill(color);
            }
        }
    }

    /// Lighten this part, for text that is chosen.
    pub fn tint(&mut self, r: Rect) {
        let Some(r) = self.whole().overlap(r) else { return };
        for y in r.y..r.bottom() {
            for p in self.row(r.x, y, r.w) {
                let mix = |shift: u32| ((*p >> shift & 0xff) * 2 / 3 + 0xff / 3) << shift;
                *p = 0xff00_0000 | mix(16) | mix(8) | mix(0);
            }
        }
    }

    /// A handle
    pub fn dot(&mut self, (cx, cy): (i32, i32), color: u32) {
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

    /// As a PNG, with transparency only if there is any.
    pub fn png(&self) -> std::io::Result<Vec<u8>> {
        let is_solid = self.pixels.iter().all(|p| p >> 24 == 0xff);
        let color = |p: &u32| [(p >> 16) as u8, (p >> 8) as u8, *p as u8];
        let bytes: Vec<u8> = if is_solid {
            self.pixels.iter().flat_map(color).collect()
        } else {
            let whole = |p: &u32| {
                let alpha = p >> 24;
                // Not premultiplied there
                let [r, g, b] = color(p)
                    .map(|v| (u32::from(v) * 255 + alpha / 2).checked_div(alpha).map_or(0, |v| v.min(255) as u8));
                [r, g, b, alpha as u8]
            };
            self.pixels.iter().flat_map(whole).collect()
        };
        let mut out = vec![];
        let mut e = png::Encoder::new(&mut out, self.w as u32, self.h as u32);
        e.set_color(if is_solid { png::ColorType::Rgb } else { png::ColorType::Rgba });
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
    fn sampling() {
        let (p, (x, y)) = Picture::sample(0xffff_0000, 0xff00_00ff);
        let at = |dx: i32, dy: i32| p.pixels[((y as i32 + dy) * p.w + x as i32 + dx) as usize];
        assert_eq!((at(0, -42), at(0, 42), at(55, 0)), (0xffff_0000, 0xff00_00ff, 0xff80_8080));
        // Nothing is on the pixel in the middle, and a pointer can't be larger than that.
        assert!(at(0, 0) == 0 && at(20, 20) == 0 && p.w <= 128);
    }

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
        assert_eq!((at(5, 5), at(10, 6), at(3, 5), at(10, 9)), (0xffff_ffff, 0xffff_ffff, 0x8080_8080, 0));
        // Off the picture, nothing happens.
        p.line((-50, -50), (-40, -40), 8, 0xffff_ffff);
    }

    #[test]
    fn pixelating() {
        let mut p = Picture { w: 8, h: 4, pixels: (0..32).map(|i| 0xff00_0000 | (i % 8 * 8)).collect() };
        p.pixelate(Rect { x: 2, y: 1, w: 3, h: 9 }, 4);
        // Twice the average of a whole square, and nothing outside.
        assert_eq!(p.pixels[..8], [0, 8, 16, 24, 32, 40, 48, 56].map(|v| 0xff00_0000 | v));
        assert_eq!(p.pixels[8..16], [0, 8, 12, 12, 44, 40, 48, 56].map(|v| 0xff00_0000 | v));
    }

    #[test]
    fn turning() {
        let p = Picture { w: 3, h: 2, pixels: vec![1, 2, 3, 4, 5, 6] }.turned();
        assert_eq!((p.w, p.h, p.pixels), (2, 3, vec![4, 1, 5, 2, 6, 3]));
    }

    #[test]
    fn transparency() {
        let mut p = Picture { w: 2, h: 1, pixels: vec![0, 0x8080_0000] };
        // The squares are only on the screen.
        assert_eq!((p.solid_at((0, 0)), p.solid_at((1, 0))), (0xffff_ffff, 0xffff_7f7f));
        assert_eq!(p.darker(p.whole()).pixels, [0xff7f_7f7f, 0xff7f_3f3f]);
        let read = |p: &Picture| {
            let png = p.png().unwrap();
            let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
            let mut bytes = vec![0; reader.output_buffer_size().unwrap()];
            let info = reader.next_frame(&mut bytes).unwrap();
            (info.color_type, bytes)
        };
        assert_eq!(read(&p), (png::ColorType::Rgba, vec![0, 0, 0, 0, 255, 0, 0, 128]));
        p.blend(&[0xff01_0203, 0xff04_0506], (0, 0));
        assert_eq!(read(&p), (png::ColorType::Rgb, vec![1, 2, 3, 4, 5, 6]));
    }

    #[test]
    fn parts() {
        let whole = Picture { w: 4, h: 3, pixels: (0..12).collect() };
        assert_eq!(whole.cut(Rect { x: 1, y: 1, w: 2, h: 2 }).pixels, [5, 6, 9, 10]);
    }
}
