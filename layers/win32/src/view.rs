// SPDX-License-Identifier: MIT
//! The screen as a session sees it.
//!
//! Old games ask for a screen of 640 by 480 or less. The real one stays as it
//! is. Their session gets one of that size, which is shown as large as it fits,
//! with everything on it.
use bw32::{Monitor, Rect};
use bwwm::monitors::{Monitors, Place};

#[derive(Clone, Debug, PartialEq)]
pub struct View {
    /// None if it is the real one.
    pub mode: Option<(i32, i32)>,
    pub size: (i32, i32),
    /// The main one first, which begins at 0, 0.
    pub monitors: Vec<Monitor>,
    /// How large a pixel is on the real screen, and where the first one is on
    /// the main monitor.
    pub scale: f64,
    pub corner: (i32, i32),
    /// Where the main monitor is on the real screen, and its size there.
    pub origin: (i32, i32),
    pub real: (i32, i32),
}

bw_abi::keep!(struct View { mode, size, monitors, scale, corner, origin, real });

impl View {
    pub fn new(monitors: &Monitors, mode: Option<(i32, i32)>) -> View {
        let (left, top, width, height) = monitors.main().place();
        let (origin, real) = ((left, top), (width, height));
        let Some((w, h)) = mode else {
            let rect = |(x, y, w, h): Place| Rect::new(x - left, y - top, w, h);
            let monitors = monitors.all().iter().map(|m| Monitor { area: rect(m.place()), work: rect(m.work()) });
            return View { mode, size: real, monitors: monitors.collect(), scale: 1.0, corner: (0, 0), origin, real };
        };
        let scale = (width as f64 / w as f64).min(height as f64 / h as f64);
        let rest = |all: i32, part: i32| ((all as f64 - part as f64 * scale) / 2.0).round() as i32;
        let corner = (rest(width, w), rest(height, h));
        // A game that wants this has no use for others.
        let only = Rect::new(0, 0, w, h);
        View { mode, size: (w, h), monitors: vec![Monitor { area: only, work: only }], scale, corner, origin, real }
    }

    /// The monitor that has most of this, or is the nearest.
    pub fn monitor(&self, of: &Rect) -> &Monitor {
        let score = |m: &&Monitor| {
            let seen = m.area.meet(of);
            if !seen.is_empty() {
                return seen.width() as i64 * seen.height() as i64;
            }
            let between =
                |a: i32, b: i32, from: i32, to: i32| (from as i64 - b as i64).max(a as i64 - to as i64).max(0);
            let r = &m.area;
            -between(of.left, of.right, r.left, r.right) - between(of.top, of.bottom, r.top, r.bottom)
        };
        // The first of those that are as good.
        self.monitors.iter().rev().max_by_key(score).expect("there is always a monitor")
    }

    /// The monitor that is covered by this.
    pub fn covered(&self, by: &Rect) -> Option<Rect> {
        self.monitors.iter().map(|m| m.area).find(|a| by.covers(a))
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
        (self.origin.0 + self.corner.0 + self.grow(x), self.origin.1 + self.corner.1 + self.grow(y))
    }

    pub fn off_real(&self, x: i32, y: i32) -> (i32, i32) {
        (self.shrink(x - self.origin.0 - self.corner.0), self.shrink(y - self.origin.1 - self.corner.1))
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
    use bwwm::Area;

    #[test]
    fn modes() {
        let area = |x, y, w, h| Area { x, y, w, h };
        let one = Monitors::one(1920, 1080);
        let v = View::new(&one, None);
        assert_eq!((v.onto_real(7, 8), v.off_real(7, 8), v.pixel(9)), ((7, 8), (7, 8), 9));
        let v = View::new(&one, Some((640, 480)));
        assert_eq!((v.scale, v.corner, v.monitors[0].area), (2.25, (240, 0), Rect::new(0, 0, 640, 480)));
        assert!((0..640).all(|x| v.off_real(v.onto_real(x, 0).0, 0).0 == x));
        assert_eq!((v.pixel(0), v.pixel(1439)), (0, 639));

        // The main one is to the right of the other.
        let two = Monitors::new(&[area(1000, 0, 1920, 1080), area(0, 100, 1000, 800)]);
        let v = View::new(&two, None);
        let other = Rect::new(-1000, 100, 1000, 800);
        assert_eq!((v.onto_real(-1000, 100), v.off_real(1000, 0)), ((0, 100), (0, 0)));
        assert_eq!((v.size, v.monitors[1].area), ((1920, 1080), other));
        assert_eq!(v.monitor(&Rect::new(-300, 200, 400, 100)).area, other);
        assert_eq!(v.monitor(&Rect::new(-1500, 0, 100, 50)).area, other);
        assert_eq!(v.monitor(&Rect::new(5000, 0, 100, 50)), &v.monitors[0]);
        assert_eq!((v.covered(&other), v.covered(&Rect::new(-1000, 100, 1000, 799))), (Some(other), None));
        let v = View::new(&two, Some((960, 540)));
        assert_eq!((v.onto_real(1, 1), v.monitors.len()), ((1002, 2), 1));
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
