// SPDX-License-Identifier: MIT
//! Software drawing onto a screen that exists only in memory.
use crate::desktop::{Look, Part};
use crate::memory::Memory;
use crate::pointer;
use bwos::SharedMemory;
use bwwm::changes::Changes;
use bwwm::output::{Picture, BACKGROUND};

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
    pub pixels: Vec<u32>,
    /// What they show, if that is known.
    shows: Option<Vec<Picture>>,
    /// The last shape of the pointer, since drawing one takes a while.
    shape: Option<(Look, Image)>,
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
        Screen { w, h, pixels: vec![BACKGROUND; (w * h) as usize], shows: None, shape: None }
    }

    /// Draw windows, given from back to front.
    pub fn draw(&mut self, windows: &[Part]) {
        self.shows = None;
        self.update(windows);
    }

    /// The same, but only what changed since. Returns whether anything did.
    pub fn update(&mut self, windows: &[Part]) -> bool {
        let seen = self.seen(windows);
        // Versions are enough to know them by.
        let new: Vec<Picture> = seen.iter().map(|p| p.picture(0)).collect();
        let changes = self.shows.as_ref().map_or_else(Changes::everywhere, |old| Changes::between(old, &new));
        let list: Vec<_> = seen.iter().map(|p| (p.rect, &*p.pixels, p.alpha)).collect();
        for p in changes.within(self.w as u32, self.h as u32) {
            self.draw_all(&list, Rect { x: p.x, y: p.y, w: p.width as i32, h: p.height as i32 });
        }
        self.shows = Some(new);
        !changes.is_empty()
    }

    /// Those that aren't beside the screen or behind another one.
    pub fn seen<'a>(&self, parts: &'a [Part]) -> Vec<&'a Part> {
        let is_seen = |i: &usize| {
            let r = parts[*i].rect;
            let beside = r.x >= self.w || r.y >= self.h || r.x + r.w <= 0 || r.y + r.h <= 0;
            !beside && !parts[i + 1..].iter().any(|above| !above.alpha && above.rect.covers(&r))
        };
        (0..parts.len()).filter(is_seen).map(|i| &parts[i]).collect()
    }

    /// Draw this part of the screen, which must not be larger.
    fn draw_all(&mut self, windows: &[(Rect, &Memory, bool)], all: Rect) {
        if !windows.iter().any(|(r, _, alpha)| !alpha && r.covers(&all)) {
            for y in all.y..all.y + all.h {
                self.pixels[(y * self.w + all.x) as usize..][..all.w as usize].fill(BACKGROUND);
            }
        }
        let mut line = vec![0; self.w as usize];
        for (i, (r, pixels, alpha)) in windows.iter().enumerate() {
            // Don't draw what nobody can see.
            if windows[i + 1..].iter().any(|(above, _, alpha)| !alpha && above.covers(r)) {
                continue;
            }
            let (left, right) = (r.x.max(all.x), (r.x + r.w).min(all.x + all.w));
            if left >= right {
                continue;
            }
            for y in r.y.max(all.y)..(r.y + r.h).min(all.y + all.h) {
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
        if self.shape.as_ref().is_some_and(|(old, _)| old == look) {
            return &self.shape.as_ref().unwrap().1;
        }
        let image = match look {
            Look::Shape(shape) => pointer::picture(*shape),
            Look::Image { size, hot, pixels } => (*size, *hot, pixels.clone()),
            Look::Large { factor, look } => {
                let base = match look.as_ref() {
                    Look::Shape(shape) => pointer::picture(*shape),
                    Look::Image { size, hot, pixels } => (*size, *hot, pixels.clone()),
                    Look::Large { .. } => unreachable!("pointer magnification is not nested"),
                };
                magnify(base, *factor)
            }
        };
        &self.shape.insert((look.clone(), image)).1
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

fn magnify(((w, h), (hot_x, hot_y), pixels): Image, factor: u32) -> Image {
    let scale = factor.max(1000);
    let size = |n: u32| ((u64::from(n) * u64::from(scale) + 500) / 1000).min(u64::from(u32::MAX)) as u32;
    let (width, height) = (size(w), size(h));
    let mut enlarged = vec![0; width as usize * height as usize];
    for y in 0..height {
        let source_y = (u64::from(y) * 1000 / u64::from(scale)).min(u64::from(h.saturating_sub(1))) as usize;
        for x in 0..width {
            let source_x = (u64::from(x) * 1000 / u64::from(scale)).min(u64::from(w.saturating_sub(1))) as usize;
            enlarged[y as usize * width as usize + x as usize] = pixels[source_y * w as usize + source_x];
        }
    }
    ((width, height), (size(hot_x), size(hot_y)), enlarged)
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
        let all = Rect { x: 0, y: 0, w: 4, h: 3 };
        s.draw_all(&[picture(-2, -2, 4, 4, &a), picture(1, 1, 2, 2, &b)], all);
        let g = BACKGROUND;
        assert_eq!(s.pixels, [1, 1, g, g, 1, 2, 2, g, g, 2, 2, g]);
        // Only a part.
        s.draw_all(&[picture(0, 0, 4, 4, &a)], Rect { x: 1, y: 2, w: 2, h: 1 });
        assert_eq!(s.pixels, [1, 1, g, g, 1, 2, 2, g, g, 1, 1, g]);
        s.draw_all(&[picture(9, 9, 4, 4, &a), picture(-9, 0, 4, 4, &a)], all);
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
            s.draw_all(&pictures, all);
            assert_eq!(s.pixels[0] & 0xffffff, expected, "{c:x}");
        }
    }
}
