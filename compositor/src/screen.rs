// SPDX-License-Identifier: MIT
//! Software drawing onto a screen that exists only in memory.
use crate::desktop::{Look, Part};
use crate::memory::Memory;
use crate::pointer;
use bwos::SharedMemory;
use bwwm::output::BACKGROUND;
use bwwm::Shape;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
    pub fn covers(&self, o: &Rect) -> bool {
        self.x <= o.x && self.y <= o.y && self.x + self.w >= o.x + o.w && self.y + self.h >= o.y + o.h
    }
}

pub struct Screen {
    pub w: i32,
    pub h: i32,
    pixels: Vec<u32>,
    /// The last shape of the pointer, since drawing one takes a while.
    shape: Option<(Option<Shape>, Image)>,
}

/// Size, pointing pixel, and pixels.
pub type Image = ((u32, u32), (u32, u32), Vec<u32>);

/// Put a premultiplied color over another one.
pub fn over_any(top: u32, under: u32) -> u32 {
    let left = ((under >> 24) * (255 - (top >> 24)) + 127) / 255;
    ((top >> 24) + left).min(255) << 24 | over(top, under)
}

/// Put a premultiplied color over an opaque one.
fn over(top: u32, under: u32) -> u32 {
    let a = 255 - (top >> 24);
    let channel = |s: u32| {
        // The app may not have premultiplied properly, so clamp.
        ((top >> s & 255) + ((under >> s & 255) * a + 127) / 255).min(255) << s
    };
    channel(16) | channel(8) | channel(0)
}

impl Screen {
    pub fn new(w: i32, h: i32) -> Self {
        Screen { w, h, pixels: vec![BACKGROUND; (w * h) as usize], shape: None }
    }

    /// Draw windows, given from back to front.
    pub fn draw(&mut self, windows: &[Part]) {
        let list: Vec<_> = windows.iter().map(|p| (p.rect, &*p.pixels, p.alpha)).collect();
        self.draw_all(&list);
    }

    fn draw_all(&mut self, windows: &[(Rect, &Memory, bool)]) {
        let all = Rect { x: 0, y: 0, w: self.w, h: self.h };
        if !windows.iter().any(|(r, _, alpha)| !alpha && r.covers(&all)) {
            self.pixels.fill(BACKGROUND);
        }
        let mut line = vec![0; self.w as usize];
        for (i, (r, pixels, alpha)) in windows.iter().enumerate() {
            // Don't draw what nobody can see.
            if windows[i + 1..].iter().any(|(above, _, alpha)| !alpha && above.covers(r)) {
                continue;
            }
            let (left, right) = (r.x.max(0), (r.x + r.w).min(self.w));
            if left >= right {
                continue;
            }
            for y in r.y.max(0)..(r.y + r.h).min(self.h) {
                let (from_x, from_y) = ((left - r.x) as usize, (y - r.y) as usize);
                let to = (y * self.w) as usize;
                let row = &mut self.pixels[to + left as usize..to + right as usize];
                if !alpha {
                    pixels.line(r.w as usize, from_x, from_y, row);
                    continue;
                }
                let line = &mut line[..row.len()];
                pixels.line(r.w as usize, from_x, from_y, line);
                for (d, s) in row.iter_mut().zip(line) {
                    *d = match *s >> 24 {
                        0 if *s == 0 => *d,
                        255 => *s,
                        _ => over(*s, *d),
                    };
                }
            }
        }
    }

    /// A copy, with the pointer on top if there should be one.
    pub fn capture(&mut self, pointer: Option<((i32, i32), Look)>) -> std::io::Result<SharedMemory> {
        let m = SharedMemory::create(self.pixels.len() * 4)?;
        self.copy(&m, 0, pointer.as_ref());
        Ok(m)
    }

    /// The pointer as pixels.
    pub fn image(&mut self, look: &Look) -> &Image {
        let new = match (look, &self.shape) {
            (Look::Image { size, hot, pixels }, _) => (None, (*size, *hot, pixels.clone())),
            (Look::Shape(s), Some((Some(old), _))) if old == s => return &self.shape.as_ref().unwrap().1,
            (Look::Shape(s), _) => (Some(*s), pointer::picture(*s)),
        };
        &self.shape.insert(new).1
    }

    /// The same, into memory from this word on.
    pub fn copy(&mut self, to: &SharedMemory, start: usize, pointer: Option<&((i32, i32), Look)>) {
        to.copy_in(start, &self.pixels);
        let Some(((x, y), look)) = pointer else { return };
        let (size, hot, pixels) = self.image(look);
        let (size, hot, pixels) = (*size, *hot, pixels.clone());
        for (i, p) in pixels.iter().enumerate() {
            let (dx, dy) = ((i as u32 % size.0) as i32 - hot.0 as i32, (i as u32 / size.0) as i32 - hot.1 as i32);
            if (0..self.w).contains(&(x + dx)) && (0..self.h).contains(&(y + dy)) {
                let at = ((y + dy) * self.w + x + dx) as usize;
                to.store(start + at, over(*p, self.pixels[at]));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(c: u32, n: usize) -> Memory {
        let m = SharedMemory::create(n * 4).unwrap();
        m.copy_in(0, &vec![c; n]);
        Memory::Shared(m)
    }

    #[test]
    fn windows_are_clipped_and_stacked() {
        let (a, b) = (solid(1, 16), solid(2, 4));
        let picture = |x, y, w, h, pixels| (Rect { x, y, w, h }, pixels, false);
        let mut s = Screen::new(4, 3);
        s.draw_all(&[picture(-2, -2, 4, 4, &a), picture(1, 1, 2, 2, &b)]);
        let g = BACKGROUND;
        assert_eq!(s.pixels, [1, 1, g, g, 1, 2, 2, g, g, 2, 2, g]);
        s.draw_all(&[picture(9, 9, 4, 4, &a), picture(-9, 0, 4, 4, &a)]);
        assert!(s.pixels.iter().all(|p| *p == g));
    }

    #[test]
    fn transparency() {
        let all = Rect { x: 0, y: 0, w: 1, h: 1 };
        let below = solid(0x00ff00, 1);
        let mut s = Screen::new(1, 1);
        for (c, expected) in [(0, 0x00ff00), (0xff123456, 0x123456), (0x80800000, 0x807f00), (0x00ffffff, 0xffffff)] {
            let above = solid(c, 1);
            let pictures = [(&below, false), (&above, true)].map(|(pixels, alpha)| (all, pixels, alpha));
            s.draw_all(&pictures);
            assert_eq!(s.pixels[0] & 0xffffff, expected, "{c:x}");
        }
    }
}
