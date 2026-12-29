// SPDX-License-Identifier: MIT
//! Pixels, and the drawing of the core protocol.
use crate::region::{Rect, Region};
use bw_abi::keep;
use std::cell::RefCell;
use std::rc::Rc;
use x11rb_protocol::protocol::xproto::{ArcMode, FillRule, GX};

/// One word for each pixel, whatever the depth.
pub struct Surface {
    pub w: i32,
    pub h: i32,
    pub depth: u8,
    pub pixels: Vec<u32>,
    /// Where the graphics card draws it.
    pub buffer: Option<Rc<bwos::gpu::GraphicsMemory>>,
    /// For windows: a picture that goes to the screen without a copy, over the
    /// pixels here.
    pub inlay: Option<crate::gpu::Inlay>,
    /// For windows: from which line to which one something was drawn since this was
    /// last looked at.
    pub touched: std::ops::Range<i32>,
}

keep!(struct Surface { w, h, depth, pixels, buffer } new { inlay: None, touched: 0..0 });

/// What a freed pixmap may still be used for, such as a window's background,
/// keeps it alive.
pub type Shared = Rc<RefCell<Surface>>;

pub fn depth_mask(depth: u8) -> u32 {
    if depth >= 32 {
        u32::MAX
    } else {
        (1 << depth) - 1
    }
}

impl Surface {
    pub fn new(w: i32, h: i32, depth: u8) -> Surface {
        Surface { w, h, depth, pixels: vec![0; w as usize * h as usize], buffer: None, inlay: None, touched: 0..0 }
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.w, self.h)
    }

    pub fn row(&self, y: i32) -> &[u32] {
        let w = self.w as usize;
        &self.pixels[y as usize * w..][..w]
    }

    /// Lines will change without [`Surface::row_mut`].
    pub fn touch(&mut self, from: i32, to: i32) {
        let t = &self.touched;
        self.touched = if t.is_empty() { from..to } else { t.start.min(from)..t.end.max(to) };
    }

    pub fn row_mut(&mut self, y: i32) -> &mut [u32] {
        self.touch(y, y + 1);
        let w = self.w as usize;
        &mut self.pixels[y as usize * w..][..w]
    }

    pub fn get(&self, x: i32, y: i32) -> u32 {
        self.pixels[y as usize * self.w as usize + x as usize]
    }

    /// A part of the surface. What is outside stays zero.
    pub fn part(&self, r: Rect) -> Surface {
        let mut out = Surface::new(r.w(), r.h(), self.depth);
        let m = r.meet(&self.bounds());
        for y in m.y0..m.y1 {
            if m.x0 < m.x1 {
                let from = &self.row(y)[m.x0 as usize..m.x1 as usize];
                out.row_mut(y - r.y0)[(m.x0 - r.x0) as usize..][..from.len()].copy_from_slice(from);
            }
        }
        out
    }
}

/// What fills an area.
pub enum Paint<'a> {
    Color(u32),
    /// Repeated, with a corner at this point.
    Tile(&'a Surface, i32, i32),
    /// The first color where the bitmap is set, the second elsewhere.
    Stipple(&'a Surface, i32, i32, u32, Option<u32>),
}

/// The parts of a graphics context that say how to put a pixel.
#[derive(Clone, Copy)]
pub struct Mode {
    pub function: GX,
    pub planes: u32,
}

keep!(struct Mode { function as u32, planes });

impl Mode {
    pub const COPY: Mode = Mode { function: GX::COPY, planes: u32::MAX };

    fn put(&self, new: u32, old: u32) -> u32 {
        let v = match self.function {
            GX::CLEAR => 0,
            GX::AND => new & old,
            GX::AND_REVERSE => new & !old,
            GX::AND_INVERTED => !new & old,
            GX::NOOP => old,
            GX::XOR => new ^ old,
            GX::OR => new | old,
            GX::NOR => !(new | old),
            GX::EQUIV => !(new ^ old),
            GX::INVERT => !old,
            GX::OR_REVERSE => new | !old,
            GX::COPY_INVERTED => !new,
            GX::OR_INVERTED => !new | old,
            GX::NAND => !(new & old),
            GX::SET => u32::MAX,
            _ => new,
        };
        (v & self.planes) | (old & !self.planes)
    }
}

/// Fill rectangles, once where they overlap or not is up to the caller.
pub fn fill(to: &mut Surface, clip: &Region, rects: &[Rect], paint: &Paint, mode: Mode) {
    let (bounds, limit) = (to.bounds(), depth_mask(to.depth));
    let plain = mode.function == GX::COPY && mode.planes & limit == limit;
    for r in rects {
        for c in clip.rects() {
            let m = r.meet(c).meet(&bounds);
            if m.is_empty() {
                continue;
            }
            for y in m.y0..m.y1 {
                let row = &mut to.row_mut(y)[m.x0 as usize..m.x1 as usize];
                match paint {
                    Paint::Color(c) if plain => row.fill(c & limit),
                    Paint::Color(c) => row.iter_mut().for_each(|p| *p = mode.put(*c, *p) & limit),
                    Paint::Tile(t, ox, oy) => {
                        let from = t.row((y - oy).rem_euclid(t.h));
                        for (i, p) in row.iter_mut().enumerate() {
                            let v = from[(m.x0 + i as i32 - ox).rem_euclid(t.w) as usize];
                            *p = mode.put(v, *p) & limit;
                        }
                    }
                    Paint::Stipple(s, ox, oy, on, off) => {
                        let from = s.row((y - oy).rem_euclid(s.h));
                        for (i, p) in row.iter_mut().enumerate() {
                            let set = from[(m.x0 + i as i32 - ox).rem_euclid(s.w) as usize] & 1 != 0;
                            if let Some(v) = if set { Some(*on) } else { *off } {
                                *p = mode.put(v, *p) & limit;
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Copy `from`, whose corner goes to `x`, `y`.
pub fn copy(to: &mut Surface, clip: &Region, from: &Surface, x: i32, y: i32, mode: Mode) {
    let limit = depth_mask(to.depth);
    let all = to.bounds().meet(&from.bounds().moved(x, y));
    let plain = mode.function == GX::COPY && mode.planes & limit == limit && from.depth == to.depth;
    for c in clip.rects() {
        let m = c.meet(&all);
        if m.is_empty() {
            continue;
        }
        for ty in m.y0..m.y1 {
            let source = &from.row(ty - y)[(m.x0 - x) as usize..(m.x1 - x) as usize];
            let row = &mut to.row_mut(ty)[m.x0 as usize..m.x1 as usize];
            if plain {
                row.copy_from_slice(source);
            } else {
                row.iter_mut().zip(source).for_each(|(p, v)| *p = mode.put(*v, *p) & limit);
            }
        }
    }
}

// Shapes, as rectangles that don't overlap.

/// A line one pixel wide. Without `last` the final point is left out.
pub fn thin_line(out: &mut Vec<Rect>, (x0, y0): (i32, i32), (x1, y1): (i32, i32), last: bool, area: Rect) {
    let (dx, dy) = ((x1 - x0).abs(), (y1 - y0).abs());
    if dy == 0 || dx == 0 {
        // Without the last point, which end is missing depends on the direction.
        let cut = |a: i32, b: i32| {
            let b = if last { b } else { b - (b - a).signum() };
            (a.min(b), a.max(b) + 1)
        };
        if !last && dx + dy == 0 {
            return;
        }
        let r = if dy == 0 {
            let (a, b) = cut(x0, x1);
            Rect { x0: a, y0, x1: b, y1: y0 + 1 }
        } else {
            let (a, b) = cut(y0, y1);
            Rect { x0, y0: a, x1: x0 + 1, y1: b }
        };
        out.extend(Some(r.meet(&area)).filter(|r| !r.is_empty()));
        return;
    }
    let (sx, sy) = ((x1 - x0).signum(), (y1 - y0).signum());
    let (long, short) = (dx.max(dy) as i64, dx.min(dy) as i64);
    // Only as far as it can be seen.
    let (from, sign, low, high) = if dx >= dy { (x0, sx, area.x0, area.x1) } else { (y0, sy, area.y0, area.y1) };
    let (start, end) = if sign > 0 { (low - from, high - from) } else { (from - high + 1, from - low + 1) };
    for i in (start as i64).max(0)..(long + last as i64).min(end as i64) {
        // To the nearest pixel, and in the middle to the later one.
        let j = (2 * i * short + long) / (2 * long);
        let (a, b) = if dx >= dy { (i, j) } else { (j, i) };
        let (x, y) = (x0 + sx * a as i32, y0 + sy * b as i32);
        if area.contains(x, y) {
            out.push(Rect::new(x, y, 1, 1));
        }
    }
}

pub type Point = (f64, f64);

/// The pixels whose centers are inside of a polygon.
pub fn polygon(out: &mut Vec<Rect>, outlines: &[Vec<Point>], rule: FillRule, within: Rect) {
    // Where the edges cross the middle of rows, and which way they go.
    let mut crossings: Vec<(i32, f64, i32)> = vec![];
    for line in outlines {
        for (i, a) in line.iter().enumerate() {
            let b = line[(i + 1) % line.len()];
            let row = |y: f64| (y - 0.5).ceil().clamp(within.y0 as f64, within.y1.max(within.y0) as f64) as i32;
            for y in row(a.1.min(b.1))..row(a.1.max(b.1)) {
                let x = a.0 + (y as f64 + 0.5 - a.1) / (b.1 - a.1) * (b.0 - a.0);
                crossings.push((y, x, if b.1 > a.1 { 1 } else { -1 }));
            }
        }
    }
    crossings.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    // It is back at zero at the end of each row, as outlines are closed.
    let mut winding = 0;
    for pair in crossings.windows(2) {
        winding += pair[0].2;
        let inside = if rule == FillRule::WINDING { winding != 0 } else { winding % 2 != 0 };
        let edge = |x: f64| (x - 0.5).ceil().clamp(within.x0 as f64, within.x1 as f64) as i32;
        let r = Rect { x0: edge(pair[0].1), y0: pair[0].0, x1: edge(pair[1].1), y1: pair[0].0 + 1 };
        if inside && !r.is_empty() {
            out.push(r);
        }
    }
}

/// Points along an arc, in 64ths of a degree counted from the right against the
/// clock.
pub fn arc(x: f64, y: f64, w: f64, h: f64, from: i32, by: i32) -> Vec<Point> {
    let by = by.clamp(-360 * 64, 360 * 64);
    let steps = ((w.max(h) * by.abs() as f64 / (360.0 * 64.0) * 2.0) as i32).clamp(8, 4000);
    let angle = |i: i32| ((from as f64 + by as f64 * i as f64 / steps as f64) / 64.0).to_radians();
    (0..=steps).map(|i| (x + w / 2.0 * (1.0 + angle(i).cos()), y + h / 2.0 * (1.0 - angle(i).sin()))).collect()
}

/// The part of an ellipse that `PolyFillArc` fills.
pub fn filled_arc(x: f64, y: f64, w: f64, h: f64, from: i32, by: i32, mode: ArcMode) -> Vec<Point> {
    let mut points = arc(x, y, w, h, from, by);
    if mode == ArcMode::PIE_SLICE && by.abs() < 360 * 64 {
        points.push((x + w / 2.0, y + h / 2.0));
    }
    points
}

/// A wide line as an outline to fill. `round` caps and joins with a circle,
/// otherwise `longer` is how far to go past the ends.
pub fn wide_line(a: Point, b: Point, width: f64, longer: (f64, f64)) -> Vec<Point> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = dx.hypot(dy);
    let (ux, uy) = if length > 0.0 { (dx / length, dy / length) } else { (1.0, 0.0) };
    let a = (a.0 - ux * longer.0, a.1 - uy * longer.0);
    let b = (b.0 + ux * longer.1, b.1 + uy * longer.1);
    let (nx, ny) = (-uy * width / 2.0, ux * width / 2.0);
    vec![(a.0 + nx, a.1 + ny), (b.0 + nx, b.1 + ny), (b.0 - nx, b.1 - ny), (a.0 - nx, a.1 - ny)]
}

/// Where the outer sides of two lines meet at `b`, unless that is too far away.
pub fn miter(a: Point, b: Point, c: Point, width: f64) -> Option<Vec<Point>> {
    let unit = |p: Point, q: Point| {
        let (dx, dy) = (q.0 - p.0, q.1 - p.1);
        let l = dx.hypot(dy);
        (l > 0.0).then(|| (dx / l, dy / l))
    };
    let (u, v) = (unit(a, b)?, unit(b, c)?);
    let turn = u.0 * v.1 - u.1 * v.0;
    let side = -turn.signum() * width / 2.0;
    let p = (b.0 - u.1 * side, b.1 + u.0 * side);
    let q = (b.0 - v.1 * side, b.1 + v.0 * side);
    // The limit of the protocol is an angle of 11 degrees.
    let cos = u.0 * v.0 + u.1 * v.1;
    if turn.abs() < 1e-9 || cos < -(11f64.to_radians().cos()) {
        return Some(vec![b, p, q]);
    }
    let t = ((q.0 - p.0) * v.1 - (q.1 - p.1) * v.0) / turn;
    Some(vec![b, p, (p.0 + u.0 * t, p.1 + u.1 * t), q])
}

// Images as they come and go over the connection: least significant bit and
// byte first, with rows padded to 32 bits.

pub fn bits_per_pixel(depth: u8) -> usize {
    match depth {
        1 => 1,
        2..=8 => 8,
        9..=16 => 16,
        _ => 32,
    }
}

pub fn stride(w: usize, bits: usize) -> usize {
    (w * bits).div_ceil(32) * 4
}

/// None if there are too few bytes.
pub fn read_image(bytes: &[u8], w: usize, h: usize, left: usize, depth: u8) -> Option<Surface> {
    let bits = bits_per_pixel(depth);
    let row = stride(w + left, bits);
    let bytes = bytes.get(..row.checked_mul(h)?)?;
    let mut out = Surface::new(w as i32, h as i32, depth);
    if w == 0 || h == 0 {
        return Some(out);
    }
    for (to, from) in out.pixels.chunks_mut(w).zip(bytes.chunks(row)) {
        match bits {
            1 => {
                to.iter_mut().enumerate().for_each(|(i, p)| *p = (from[(i + left) / 8] >> ((i + left) % 8) & 1) as u32)
            }
            8 => to.iter_mut().zip(from).for_each(|(p, b)| *p = *b as u32),
            16 => to.iter_mut().zip(from.as_chunks().0).for_each(|(p, b)| *p = u16::from_le_bytes(*b) as u32),
            _ => to.iter_mut().zip(from.as_chunks().0).for_each(|(p, b)| *p = u32::from_le_bytes(*b)),
        }
    }
    let limit = depth_mask(depth);
    if limit != u32::MAX && bits > 1 {
        out.pixels.iter_mut().for_each(|p| *p &= limit);
    }
    Some(out)
}

pub fn write_image(s: &Surface, planes: u32) -> Vec<u8> {
    let bits = bits_per_pixel(s.depth);
    let w = s.w as usize;
    let mut out = Vec::with_capacity(stride(w, bits) * s.h as usize);
    for row in s.pixels.chunks(w.max(1)) {
        match bits {
            1 => {
                let bit = |c: &[u32]| c.iter().enumerate().fold(0u8, |a, (i, p)| a | ((p & planes & 1) as u8) << i);
                out.extend(row.chunks(8).map(bit));
            }
            8 => out.extend(row.iter().map(|p| (p & planes) as u8)),
            16 => out.extend(row.iter().flat_map(|p| ((p & planes) as u16).to_le_bytes())),
            _ => out.extend(row.iter().flat_map(|p| (p & planes).to_le_bytes())),
        }
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

/// One plane after the other, the highest first.
pub fn write_planes(s: &Surface, planes: u32) -> Vec<u8> {
    let plane = |b: u8| Surface { pixels: s.pixels.iter().map(|p| p >> b & 1).collect(), ..Surface::new(s.w, s.h, 1) };
    (0..s.depth).rev().filter(|b| planes >> b & 1 != 0).flat_map(|b| write_image(&plane(b), 1)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_leave_out_the_last_point() {
        let points = |a, b, last| {
            let mut out = vec![];
            thin_line(&mut out, a, b, last, Rect::new(-50, -50, 100, 100));
            let mut p: Vec<_> =
                out.iter().flat_map(|r| (r.x0..r.x1).flat_map(|x| (r.y0..r.y1).map(move |y| (x, y)))).collect();
            p.sort();
            p
        };
        assert_eq!(points((3, 1), (1, 1), false), [(2, 1), (3, 1)]);
        assert_eq!(points((1, 1), (1, 3), false), [(1, 1), (1, 2)]);
        assert_eq!(points((1, 1), (1, 1), true), [(1, 1)]);
        assert_eq!(points((1, 1), (1, 1), false), []);
        assert_eq!(points((0, 0), (4, 2), true).len(), 5);
    }

    #[test]
    fn images() {
        for depth in [1, 8, 16, 24, 32] {
            let pixels: Vec<u32> = (0..35).map(|i: u32| i.wrapping_mul(0x9e3779b9) & depth_mask(depth)).collect();
            let s = Surface { w: 7, h: 5, depth, pixels, ..Surface::new(7, 5, depth) };
            let bytes = write_image(&s, u32::MAX);
            assert_eq!(read_image(&bytes, 7, 5, 0, depth).unwrap().pixels, s.pixels);
            assert!(read_image(&bytes[1..], 7, 5, 0, depth).is_none());
        }
    }
}
