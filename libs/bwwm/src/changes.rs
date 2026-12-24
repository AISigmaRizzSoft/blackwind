// SPDX-License-Identifier: MIT
//! What has to be drawn again, so that nothing else is.
use crate::output::Picture;
use crate::Area;
use bwos::paint::Place;
use bwos::SharedMemory;

/// More separate places than this aren't worth the trouble.
const MOST: usize = 8;

/// Parts of the screen that look different now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    everywhere: bool,
    /// They may overlap.
    places: Vec<Place>,
}

fn edges(p: &Place) -> [i64; 4] {
    let (x, y) = (p.x as i64, p.y as i64);
    [x, y, x + p.width as i64, y + p.height as i64]
}

fn place([x0, y0, x1, y1]: [i64; 4]) -> Place {
    Place { x: x0 as i32, y: y0 as i32, width: (x1 - x0) as u32, height: (y1 - y0) as u32 }
}

/// Where two places overlap.
pub fn meet(a: &Place, b: &Place) -> Option<Place> {
    let (a, b) = (edges(a), edges(b));
    let m = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    (m[0] < m[2] && m[1] < m[3]).then(|| place(m))
}

impl Changes {
    pub fn everywhere() -> Changes {
        Changes { everywhere: true, places: vec![] }
    }

    pub fn is_empty(&self) -> bool {
        !self.everywhere && self.places.is_empty()
    }

    fn add(&mut self, p: Place) {
        if p.width > 0 && p.height > 0 && !self.places.contains(&p) {
            self.places.push(p);
        }
    }

    pub fn extend(&mut self, more: &Changes) {
        self.everywhere |= more.everywhere;
        more.places.iter().for_each(|p| self.add(*p));
    }

    /// The parts of a screen with this size.
    pub fn within(&self, width: u32, height: u32) -> Vec<Place> {
        let all = Place { x: 0, y: 0, width, height };
        if self.everywhere {
            return vec![all];
        }
        let places: Vec<Place> = self.places.iter().filter_map(|p| meet(p, &all)).collect();
        if places.len() <= MOST {
            return places;
        }
        let around =
            places.iter().map(edges).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
        around.map(place).into_iter().collect()
    }

    /// From one scene to the next.
    pub fn between(old: &[Picture], new: &[Picture]) -> Changes {
        let find = |list: &[Picture], p: &Picture| list.iter().find(|o| o.key() == p.key()).copied();
        // Those in both, which should come in the same order.
        let before = old.iter().filter(|p| find(new, p).is_some()).map(Picture::key);
        let after = new.iter().filter(|p| find(old, p).is_some()).map(Picture::key);
        if !before.eq(after) {
            return Changes::everywhere();
        }
        let mut changes = Changes::default();
        old.iter().filter(|p| find(new, p).is_none()).for_each(|p| changes.add(p.place()));
        for p in new {
            let Some(o) = find(old, p) else {
                changes.add(p.place());
                continue;
            };
            if (o.place(), o.alpha) != (p.place(), p.alpha) {
                changes.add(o.place());
                changes.add(p.place());
            } else if (o.buffer, o.version) != (p.buffer, p.version) {
                changes.add(if p.follows(o.version) { p.changed_place() } else { p.place() });
            }
        }
        changes
    }
}

impl Picture {
    /// The same one in another scene.
    fn key(&self) -> (u32, bool) {
        (self.window, self.inlay)
    }

    pub fn place(&self) -> Place {
        Place { x: self.x, y: self.y, width: self.width, height: self.height }
    }

    fn changed_place(&self) -> Place {
        let c = self.changed;
        Place { x: self.x + c.x as i32, y: self.y + c.y as i32, width: c.w, height: c.h }
    }

    /// Whether only [`Picture::changed`] is different from that version.
    pub fn follows(&self, version: u32) -> bool {
        !self.inlay && self.version == version.wrapping_add(1)
    }
}

/// Which part of a window's memory will be different with these pixels at this
/// place. The window has lines of this width. None if there is no difference.
pub fn difference(memory: &SharedMemory, width: usize, at: Area, pixels: &[u32]) -> Option<Area> {
    let mut line = vec![0; at.w as usize];
    let (mut left, mut right, mut top, mut bottom) = (at.w, 0, None, 0);
    for (y, row) in (at.y..).zip(pixels.chunks_exact(at.w as usize)) {
        memory.copy_out(y as usize * width + at.x as usize, &mut line);
        if line == row {
            continue;
        }
        let differs = |(a, b): (&u32, &u32)| a != b;
        let first = line.iter().zip(row).position(differs).unwrap_or(0) as u32;
        let last = line.iter().zip(row).rposition(differs).unwrap_or(0) as u32;
        (left, right) = (left.min(first), right.max(last + 1));
        (top, bottom) = (top.or(Some(y)), y + 1);
    }
    let y = top?;
    Some(Area { x: at.x + left, y, w: right - left, h: bottom - y })
}

/// Windows with two buffers draw in the one at the back. It lacks what changed
/// last, which this copies from the one in front. Then comes [`write`].
pub fn catch_up(front: &SharedMemory, back: &SharedMemory, width: usize, behind: Area) {
    let mut line = vec![0; behind.w as usize];
    for y in behind.y..behind.y + behind.h {
        let start = y as usize * width + behind.x as usize;
        front.copy_out(start, &mut line);
        back.copy_in(start, &line);
    }
}

/// Put the part that changes there, out of the pixels for this place.
pub fn write(back: &SharedMemory, width: usize, changed: Area, at: Area, pixels: &[u32]) {
    for y in changed.y..changed.y + changed.h {
        let from = ((y - at.y) * at.w + changed.x - at.x) as usize;
        back.copy_in(y as usize * width + changed.x as usize, &pixels[from..][..changed.w as usize]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(window: u32, version: u32, x: i32) -> Picture {
        let changed = Area { x: 1, y: 2, w: 3, h: 4 };
        let (width, height) = (20, 10);
        Picture { buffer: version % 2, version, x, y: 5, width, height, alpha: false, window, inlay: false, changed }
    }

    fn at(x: i32, y: i32, width: u32, height: u32) -> Place {
        Place { x, y, width, height }
    }

    #[test]
    fn only_what_changed() {
        let (a, b) = (picture(1, 7, 0), picture(2, 1, 50));
        let places = |old: &[Picture], new: &[Picture]| Changes::between(old, new).within(100, 100);
        assert!(Changes::between(&[a, b], &[a, b]).is_empty());
        // The next version, and one after we missed some.
        assert_eq!(places(&[a, b], &[picture(1, 8, 0), b]), [at(1, 7, 3, 4)]);
        assert_eq!(places(&[a, b], &[picture(1, 9, 0), b]), [at(0, 5, 20, 10)]);
        let inlay = |v| Picture { inlay: true, ..picture(1, v, 0) };
        assert_eq!(places(&[inlay(7)], &[inlay(8)]), [at(0, 5, 20, 10)]);
        // Moved, partly beside the screen.
        assert_eq!(places(&[a, b], &[a, picture(2, 1, 90)]), [at(50, 5, 20, 10), at(90, 5, 10, 10)]);
        // Gone, new, and in another order.
        assert_eq!(places(&[a, b], &[b]), [at(0, 5, 20, 10)]);
        assert_eq!(places(&[b], &[a, b]), [at(0, 5, 20, 10)]);
        assert_eq!(places(&[a, b], &[b, a]), [at(0, 0, 100, 100)]);
        // Many places become one around them.
        let many: Vec<Picture> = (0..20).map(|i| picture(i, 1, i as i32 * 2)).collect();
        assert_eq!(places(&[], &many), [at(0, 5, 58, 10)]);
    }

    #[test]
    fn two_buffers_in_turns() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |n: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 16) as u32 % n
        };
        let buffers = [0, 1].map(|_| SharedMemory::create(9 * 7 * 4).unwrap());
        let (mut wanted, mut front, mut behind) = (vec![0u32; 63], 0, None);
        for _ in 0..2000 {
            let (x, y) = (next(9), next(7));
            let at = Area { x, y, w: 1 + next(9 - x), h: 1 + next(7 - y) };
            // Often the same as before.
            let pixels: Vec<u32> = (0..at.w * at.h).map(|_| (next(6) == 0) as u32).collect();
            let changed = difference(&buffers[front], 9, at, &pixels);
            write_all(&mut wanted, at, &pixels);
            if let Some(changed) = changed {
                let back = &buffers[front ^ 1];
                catch_up(&buffers[front], back, 9, behind.unwrap_or(Area { x: 0, y: 0, w: 9, h: 7 }));
                write(back, 9, changed, at, &pixels);
                (front, behind) = (front ^ 1, Some(changed));
            }
            let mut got = vec![0; 63];
            buffers[front].copy_out(0, &mut got);
            assert_eq!(got, wanted);
        }
    }

    fn write_all(to: &mut [u32], at: Area, pixels: &[u32]) {
        for (i, p) in pixels.iter().enumerate() {
            to[((at.y + i as u32 / at.w) * 9 + at.x + i as u32 % at.w) as usize] = *p;
        }
    }
}
