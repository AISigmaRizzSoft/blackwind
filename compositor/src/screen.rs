// SPDX-License-Identifier: MIT
//! Software drawing onto a screen that exists only in memory.
use bwos::SharedMemory;

pub const BACKGROUND: u32 = 0x1b1828;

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
}

impl Screen {
    pub fn new(w: i32, h: i32) -> Self {
        Screen { w, h, pixels: vec![BACKGROUND; (w * h) as usize] }
    }

    /// Draw windows, given from back to front. All windows are opaque.
    pub fn draw(&mut self, windows: &[(Rect, &SharedMemory)]) {
        self.pixels.fill(BACKGROUND);
        for (i, (r, buffer)) in windows.iter().enumerate() {
            // Don't draw what nobody can see.
            if windows[i + 1..].iter().any(|(above, _)| above.covers(r)) {
                continue;
            }
            let (left, right) = (r.x.max(0), (r.x + r.w).min(self.w));
            if left >= right {
                continue;
            }
            for y in r.y.max(0)..(r.y + r.h).min(self.h) {
                let from = ((y - r.y) * r.w + left - r.x) as usize;
                let to = (y * self.w) as usize;
                buffer.copy_out(from, &mut self.pixels[to + left as usize..to + right as usize]);
            }
        }
    }

    pub fn capture(&self) -> std::io::Result<SharedMemory> {
        let m = SharedMemory::create(self.pixels.len() * 4)?;
        m.copy_in(0, &self.pixels);
        Ok(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_are_clipped_and_stacked() {
        let solid = |c, n: usize| {
            let m = SharedMemory::create(n * 4).unwrap();
            m.copy_in(0, &vec![c; n]);
            m
        };
        let (a, b) = (solid(1, 16), solid(2, 4));
        let mut s = Screen::new(4, 3);
        s.draw(&[(Rect { x: -2, y: -2, w: 4, h: 4 }, &a), (Rect { x: 1, y: 1, w: 2, h: 2 }, &b)]);
        let g = BACKGROUND;
        assert_eq!(s.pixels, [1, 1, g, g, 1, 2, 2, g, g, 2, 2, g]);
        s.draw(&[(Rect { x: 9, y: 9, w: 4, h: 4 }, &a), (Rect { x: -9, y: 0, w: 4, h: 4 }, &a)]);
        assert!(s.pixels.iter().all(|p| *p == g));
    }
}
