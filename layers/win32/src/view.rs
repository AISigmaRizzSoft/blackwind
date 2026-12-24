// SPDX-License-Identifier: MIT
//! The screen as a session sees it.
//!
//! Old games ask for a screen of 640 by 480 or less. The real one stays as it
//! is. Their session gets one of that size, which is shown as large as it fits,
//! with everything on it.
use bw32::Rect;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// None if it is the real one.
    pub mode: Option<(i32, i32)>,
    pub size: (i32, i32),
    pub work: Rect,
    /// How large a pixel is on the real screen, and where the first one is.
    pub scale: f64,
    pub corner: (i32, i32),
}

impl View {
    pub fn new(screen: (i32, i32), work: Rect, mode: Option<(i32, i32)>) -> View {
        let Some((w, h)) = mode else { return View { mode, size: screen, work, scale: 1.0, corner: (0, 0) } };
        let scale = (screen.0 as f64 / w as f64).min(screen.1 as f64 / h as f64);
        let rest = |all: i32, part: i32| ((all as f64 - part as f64 * scale) / 2.0).round() as i32;
        let corner = (rest(screen.0, w), rest(screen.1, h));
        View { mode, size: (w, h), work: Rect::new(0, 0, w, h), scale, corner }
    }

    pub fn all(&self) -> Rect {
        Rect::new(0, 0, self.size.0, self.size.1)
    }

    /// A length on the real screen.
    pub fn grow(&self, v: i32) -> i32 {
        (v as f64 * self.scale).round() as i32
    }

    /// And back.
    pub fn shrink(&self, v: i32) -> i32 {
        (v as f64 / self.scale).round() as i32
    }

    pub fn onto_real(&self, x: i32, y: i32) -> (i32, i32) {
        (self.corner.0 + self.grow(x), self.corner.1 + self.grow(y))
    }

    pub fn off_real(&self, x: i32, y: i32) -> (i32, i32) {
        (self.shrink(x - self.corner.0), self.shrink(y - self.corner.1))
    }

    /// Which pixel a point on the real screen is in, counted from a corner.
    pub fn pixel(&self, v: i32) -> i32 {
        ((v as f64 + 0.5) / self.scale).floor() as i32
    }
}

/// A picture with alpha, `width` pixels wide.
#[derive(Default)]
pub struct Picture {
    pub pixels: Vec<u32>,
    pub width: usize,
    pub height: usize,
}

impl Picture {
    pub fn new(width: i32, height: i32) -> Picture {
        let (width, height) = (width.max(1) as usize, height.max(1) as usize);
        Picture { pixels: vec![0; width * height], width, height }
    }

    /// Draw another one into this part, in its size if that is the same. Where
    /// pixels don't fit evenly, their edges are blended, and nothing else is.
    pub fn draw_scaled(&mut self, from: &Picture, x: i32, y: i32, width: i32, height: i32) {
        let steps = |size: i32, count: usize, at: i32, limit: usize| -> Vec<(usize, usize, usize, u32)> {
            let ratio = count as f64 / size.max(1) as f64;
            let place = |i: i32| {
                let to = usize::try_from(at + i).ok().filter(|t| *t < limit)?;
                let (start, end) = (i as f64 * ratio, (i + 1) as f64 * ratio);
                let first = (start as usize).min(count - 1);
                let next = (first + 1).min(count - 1);
                // How much of it is the second one.
                let part = if end > (first + 1) as f64 { (end - (first + 1) as f64) / ratio } else { 0.0 };
                Some((to, first, next, (part.min(1.0) * 256.0).round() as u32))
            };
            (0..size).filter_map(place).collect()
        };
        let columns = steps(width, from.width, x, self.width);
        let mix = |a: u32, b: u32, part: u32| {
            if a == b || part == 0 {
                return a;
            }
            let half = |v: u32| v & 0xff00ff;
            let blend = |a: u32, b: u32| (half(a) * (256 - part) + half(b) * part) >> 8 & 0xff00ff;
            blend(a, b) | blend(a >> 8, b >> 8) << 8
        };
        for (to, first, next, down) in steps(height, from.height, y, self.height) {
            let (up, low) = (&from.pixels[first * from.width..][..from.width], &from.pixels[next * from.width..]);
            let row = &mut self.pixels[to * self.width..][..self.width];
            for (to, a, b, right) in &columns {
                row[*to] = mix(mix(up[*a], up[*b], *right), mix(low[*a], low[*b], *right), down);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes() {
        let work = Rect::new(0, 30, 1920, 1050);
        let v = View::new((1920, 1080), work, None);
        assert_eq!((v.onto_real(7, 8), v.off_real(7, 8), v.pixel(9)), ((7, 8), (7, 8), 9));
        let v = View::new((1920, 1080), work, Some((640, 480)));
        assert_eq!((v.scale, v.corner, v.work), (2.25, (240, 0), v.all()));
        assert!((0..640).all(|x| v.off_real(v.onto_real(x, 0).0, 0).0 == x));
        assert_eq!((v.pixel(0), v.pixel(1439)), (0, 639));
    }

    #[test]
    fn scaling() {
        let (a, b) = (0xff00_0000, 0xffff_ffff);
        let from = Picture { pixels: vec![a, b, b, a], width: 2, height: 2 };
        let mut to = Picture::new(6, 4);
        to.draw_scaled(&from, 1, 0, 4, 4);
        assert_eq!(to.pixels[..12], [0, a, a, b, b, 0, 0, a, a, b, b, 0]);
        // The one in the middle is half of each.
        let mut to = Picture::new(3, 1);
        to.draw_scaled(&Picture { pixels: vec![a, b], width: 2, height: 1 }, 0, 0, 3, 1);
        assert_eq!((to.pixels[0], to.pixels[1] & 0xff, to.pixels[2]), (a, 127, b));
        // Outside is no problem.
        to.draw_scaled(&from, -5, -5, 100, 100);
    }
}
