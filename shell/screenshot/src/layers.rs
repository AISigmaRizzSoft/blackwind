// SPDX-License-Identifier: MIT
//! The windows that the picture is made of. The user can leave some out, and what was behind them shows. Where nothing
//! is left, it is transparent.
use crate::view::{Picture, Rect};
use bw_app::Value;
use bwos::SharedMemory;
use std::collections::{BTreeMap, BTreeSet};

/// The ids of windows
pub type Hidden = BTreeSet<i64>;

struct Layer {
    id: i64,
    /// The window that a menu belongs to, or itself
    of: i64,
    name: String,
    /// It could be seen.
    shown: bool,
    /// A click on it chooses it, instead of its monitor.
    is_target: bool,
    rect: Rect,
    alpha: bool,
    /// Where its pixels are, on the screen and in the memory
    at: Rect,
    start: usize,
}

pub struct Layers {
    memory: SharedMemory,
    /// Back to front
    all: Vec<Layer>,
    size: (i32, i32),
}

/// What the user knows it as
fn name(level: &str, title: &str, app: &str) -> String {
    match title {
        "Desktop" if level == "desktop" => "Wallpaper".into(),
        "" if app.is_empty() => "Window".into(),
        "" => app.into(),
        _ => title.into(),
    }
}

fn read(v: &Value, start: usize) -> Option<Layer> {
    let place = |key: &str| {
        let r = v.get(key)?;
        let one = |key: &str| i32::try_from(r.get(key).and_then(Value::int)?).ok();
        Some(Rect { x: one("x")?, y: one("y")?, w: one("width")?, h: one("height")? })
    };
    let text = |key: &str| v.get(key).and_then(Value::str).unwrap_or_default();
    let flag = |key: &str| v.get(key).and_then(Value::bool) == Some(true);
    let (id, level) = (v.get("id").and_then(Value::int)?, text("level"));
    Some(Layer {
        id,
        of: v.get("of").and_then(Value::int).unwrap_or(id),
        name: name(level, text("title"), text("app")),
        shown: flag("shown"),
        is_target: ["app", "panel"].contains(&level) && !flag("passive"),
        rect: place("place")?,
        alpha: flag("alpha"),
        at: place("pixels")?,
        start,
    })
}

impl Layers {
    /// From what the compositor says about them. None if that doesn't fit.
    pub fn new(memory: SharedMemory, windows: &[Value], (w, h): (i32, i32)) -> Option<Layers> {
        let (mut all, mut start) = (vec![], 0);
        let screen = Rect { x: 0, y: 0, w, h };
        for v in windows {
            let layer = read(v, start)?;
            if screen.overlap(layer.at) != Some(layer.at) {
                return None;
            }
            start += layer.at.w as usize * layer.at.h as usize;
            all.push(layer);
        }
        (start <= memory.words()).then_some(Layers { memory, all, size: (w, h) })
    }

    /// Those that couldn't be seen
    pub fn hidden(&self) -> Hidden {
        self.all.iter().filter(|l| l.id == l.of && !l.shown).map(|l| l.id).collect()
    }

    /// All but this one
    pub fn others(&self, id: i64) -> Hidden {
        self.ids().filter(|i| *i != id).collect()
    }

    /// Without menus, front to back
    pub fn ids(&self) -> impl Iterator<Item = i64> + '_ {
        self.all.iter().rev().filter(|l| l.id == l.of).map(|l| l.id)
    }

    fn find(&self, id: i64) -> Option<&Layer> {
        self.all.iter().find(|l| l.id == id)
    }

    pub fn name(&self, id: i64) -> &str {
        self.find(id).map_or("", |l| &l.name)
    }

    /// As much of its place as is on the screen
    pub fn place(&self, id: i64) -> Option<Rect> {
        Rect { x: 0, y: 0, w: self.size.0, h: self.size.1 }.overlap(self.find(id)?.rect)
    }

    /// A menu shows if it did, and only with its window.
    fn shown<'a>(&'a self, hidden: &'a Hidden) -> impl DoubleEndedIterator<Item = &'a Layer> {
        self.all.iter().filter(|l| !hidden.contains(&l.of) && (l.shown || l.id == l.of))
    }

    /// The window or menu that a click here chooses
    pub fn target(&self, hidden: &Hidden, at: (i32, i32)) -> Option<Rect> {
        let rect = self.shown(hidden).rev().find(|l| l.is_target && l.rect.has(at))?.rect;
        Rect { x: 0, y: 0, w: self.size.0, h: self.size.1 }.overlap(rect)
    }

    /// The screen without these
    pub fn picture(&self, hidden: &Hidden) -> Picture {
        let mut picture = Picture::empty(self.size.0, self.size.1);
        let shown: Vec<&Layer> = self.shown(hidden).collect();
        for (i, l) in shown.iter().enumerate() {
            // Nobody would see it.
            if shown[i + 1..].iter().any(|o| !o.alpha && o.at.overlap(l.at) == Some(l.at)) {
                continue;
            }
            let mut line = vec![0; l.at.w as usize];
            for y in 0..l.at.h {
                self.memory.copy_out(l.start + (y * l.at.w) as usize, &mut line);
                picture.blend(&line, (l.at.x, l.at.y + y));
            }
        }
        picture
    }

    /// Small pictures of all in the list, at most this large
    pub fn thumbnails(&self, (w, h): (i32, i32)) -> BTreeMap<i64, Picture> {
        self.all.iter().filter(|l| l.id == l.of).map(|l| (l.id, self.thumbnail(l, w, h))).collect()
    }

    fn thumbnail(&self, l: &Layer, w: i32, h: i32) -> Picture {
        // A few samples for each pixel are enough.
        const SAMPLES: i32 = 4;
        let scale = (w as f32 / l.at.w as f32).min(h as f32 / l.at.h as f32).min(1.0);
        let side = |v: i32| ((v as f32 * scale) as i32).max(1);
        let mut small = Picture::empty(side(l.at.w), side(l.at.h));
        let (tall, wide) = (small.h * SAMPLES, small.w * SAMPLES);
        let mut sums = vec![[0; 4]; small.pixels.len()];
        let mut line = vec![0; l.at.w as usize];
        let from = |i: i32, of: i32, all: i32| (i64::from(i) * i64::from(all) / i64::from(of)) as usize;
        for y in 0..tall {
            self.memory.copy_out(l.start + from(y, tall, l.at.h) * line.len(), &mut line);
            for x in 0..wide {
                let p = line[from(x, wide, l.at.w)];
                let sum = &mut sums[(y / SAMPLES * small.w + x / SAMPLES) as usize];
                (0..4).for_each(|i| sum[i] += p >> (8 * i) & 0xff);
            }
        }
        let count = (SAMPLES * SAMPLES) as u32;
        for (p, sum) in small.pixels.iter_mut().zip(sums) {
            *p = (0..4).fold(0, |all, i| all | (sum[i] / count) << (8 * i));
        }
        small
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bw_app::map;

    fn place(r: Rect) -> Value {
        map([("x", r.x), ("y", r.y), ("width", r.w), ("height", r.h)].map(|(k, v)| (k, i64::from(v).into())))
    }

    fn window(id: i64, of: i64, r: Rect, level: &str, shown: bool, alpha: bool) -> Value {
        map([
            ("id", id.into()),
            ("of", of.into()),
            ("title", (if level == "desktop" { "Desktop" } else { "" }).into()),
            ("app", "app".into()),
            ("level", level.into()),
            ("shown", shown.into()),
            ("alpha", alpha.into()),
            ("place", place(r)),
            ("pixels", place(r)),
        ])
    }

    #[test]
    fn leaving_out() {
        let all = Rect { x: 0, y: 0, w: 2, h: 1 };
        let right = Rect { x: 1, w: 1, ..all };
        let windows = [
            window(1, 1, all, "desktop", true, false),
            window(2, 2, right, "app", true, false),
            window(3, 2, right, "app", true, true),
            window(4, 4, all, "app", false, false),
        ];
        let memory = SharedMemory::create(24).unwrap();
        let (wall, own, menu, away) = (0xff00_0001, 0xff00_0002, 0x8000_0080, 0xff00_0004);
        memory.copy_in(0, &[wall, wall, own, menu, away, away]);
        let l = Layers::new(memory, &windows, (2, 1)).unwrap();
        let with = |hidden: &[i64]| l.picture(&hidden.iter().copied().collect()).pixels;
        // As it was, without the minimized one
        assert_eq!(l.hidden(), [4].into());
        assert_eq!(with(&[4]), [wall, 0xff00_0081]);
        // The menu goes with its window, and what was behind it shows.
        assert_eq!(with(&[2, 4]), [wall, wall]);
        assert_eq!(with(&[1, 4]), [0, 0xff00_0081]);
        assert_eq!(with(&[1, 2, 4]), [0, 0]);
        assert_eq!(with(&[1, 2]), [away, away]);
        assert_eq!((l.ids().collect::<Vec<_>>(), l.others(2)), (vec![4, 2, 1], [1, 4].into()));
        assert_eq!((l.name(1), l.name(2)), ("Wallpaper", "app"));
        // Only the monitor is behind it.
        assert_eq!((l.target(&[4].into(), (1, 0)), l.target(&[2, 4].into(), (1, 0))), (Some(right), None));
        assert_eq!(l.thumbnails((9, 9))[&1].pixels, [wall, wall]);
        // More than there is
        let memory = SharedMemory::create(4).unwrap();
        assert!(Layers::new(memory, &windows, (2, 1)).is_none());
    }
}
