// SPDX-License-Identifier: MIT
//! Every window with its own pixels, for the screenshot tool: it can leave out some of them, and show what is behind.
//!
//! TODO: once windows can be drawn lazily, hand over what they are drawn from instead of pixels, so that a picture can
//! have any size, and text in it stays text.
use super::{Desktop, Part, Window};
use crate::screen::{over_any, Rect};
use bwbus::{map, Value};
use bwos::SharedMemory;
use bwwm::Level;

/// A window as it is on the screen, or would be if nothing hid it
pub struct Separate {
    about: Value,
    parts: Vec<Part>,
    /// The part of the screen that its pixels are for
    pub at: Rect,
}

fn overlap(a: Rect, b: Rect) -> Option<Rect> {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    let (w, h) = ((a.x + a.w).min(b.x + b.w) - x, (a.y + a.h).min(b.y + b.h) - y);
    (w > 0 && h > 0).then_some(Rect { x, y, w, h })
}

impl Separate {
    fn words(&self) -> usize {
        self.at.w as usize * self.at.h as usize
    }

    pub fn parts(&self) -> &[Part] {
        &self.parts
    }

    /// Its pixels, premultiplied and with all that is in it
    fn copy(&self, to: &SharedMemory, start: usize) {
        let (at, wide) = (self.at, self.at.w as usize);
        let (mut row, mut line) = (vec![0; wide], vec![0; wide]);
        for y in 0..at.h {
            row.fill(0);
            for p in &self.parts {
                let Some(r) = overlap(p.rect, Rect { y: at.y + y, h: 1, ..at }) else { continue };
                let line = &mut line[..r.w as usize];
                p.pixels.line(p.rect.w as usize, (r.x - p.rect.x) as usize, (r.y - p.rect.y) as usize, line);
                for (d, s) in row[(r.x - at.x) as usize..].iter_mut().zip(line) {
                    *d = if p.alpha { over_any(*s, *d) } else { *s | 0xff00_0000 };
                }
            }
            to.copy_in(start + y as usize * wide, &row);
        }
    }
}

impl Desktop {
    /// All windows, back to front, also those that can't be seen now.
    pub fn separate(&self) -> Vec<Separate> {
        let (w, h) = self.monitors.around();
        let screen = Rect { x: 0, y: 0, w, h };
        self.windows.iter().filter(|w| self.is_present(w.key.0)).filter_map(|w| self.separated(w, screen)).collect()
    }

    fn separated(&self, w: &Window, screen: Rect) -> Option<Separate> {
        // A panel that is behind its edge is where it would be.
        let shown = !self.is_away(w);
        let parts = if shown { w.moved_parts() } else { w.parts() };
        let at = overlap(parts[0].rect, screen)?;
        let level = match w.record.shell.map(|s| s.level) {
            None => "app",
            Some(Level::Desktop) => "desktop",
            Some(Level::Panel) => "panel",
            Some(Level::Overlay) => "overlay",
        };
        let of = self.find(self.root(w.key)).map_or(w.id, |w| w.id);
        let place = |r: Rect| map([("x", r.x), ("y", r.y), ("width", r.w), ("height", r.h)].map(int));
        let about = map([
            ("id", i64::from(w.id).into()),
            // The window that a menu belongs to
            ("of", i64::from(of).into()),
            ("title", w.record.title.as_str().into()),
            ("app", self.app(w).into()),
            ("level", level.into()),
            ("passive", w.record.passive.into()),
            ("shown", shown.into()),
            // It hides nothing behind it only if it has transparency.
            ("alpha", parts[0].alpha.into()),
            ("place", place(w.rect)),
            ("pixels", place(at)),
        ]);
        Some(Separate { about, parts, at })
    }
}

fn int((key, v): (&'static str, i32)) -> (&'static str, Value) {
    (key, i64::from(v).into())
}

/// The pixels of all, one after the other, and what they are of.
pub fn together(all: &[Separate]) -> std::io::Result<(Value, SharedMemory)> {
    let words: usize = all.iter().map(Separate::words).sum();
    let memory = SharedMemory::create(words.max(1) * 4)?;
    let mut start = 0;
    for one in all {
        one.copy(&memory, start);
        start += one.words();
    }
    Ok((Value::List(all.iter().map(|s| s.about.clone()).collect()), memory))
}
