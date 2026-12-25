// SPDX-License-Identifier: MIT
//! Windows of an earlier session. [`Desktop::describe`] says how all of them are, and
//! [`Desktop::restore`] takes that again. From then on, a window of the same app goes where
//! its predecessor was, on the same workspace, and in the same tile. Until it's there, its
//! workspace waits for it, but not forever.
//!
//! Nobody else has to understand the description:
//!
//! - `monitors`: a list with the `id` of each, the place of the workspace that it `shown`,
//!   and its `workspaces`. Of those, whether they are `tiled`, and `tiles` as in
//!   [`Tree::write`], with ids of windows.
//! - `windows`: from back to front, with `id`, `order`, `app` and `title`, and the places of its
//!   `monitor` and `workspace` in those lists. Where it is counts from the corner of the
//!   monitor, and is what it goes back to from maximized, full screen, or a tile.
use super::*;
use bwbus::{map, Value};

/// By now, the apps have opened their windows.
const PATIENCE: Duration = Duration::from_secs(180);
/// Nobody has more of them.
pub const MOST: usize = 1000;
/// In plans, instead of a layer. The rest of the key is a place in the list.
const PLAN: u32 = u32::MAX;

/// Of a window.
pub(super) struct Place {
    pub order: u32,
    pub app: String,
    pub title: String,
    pub space: u32,
    /// From the corner of the monitor.
    pub rect: Rect,
    pub fixed: bool,
    pub maximized: bool,
    pub minimized: bool,
    pub focused: bool,
    pub floats: Option<bool>,
    /// The id of the window that has it now.
    pub taken: Option<u32>,
}

pub struct Earlier {
    /// From back to front.
    pub(super) places: Vec<Place>,
    /// The tiles of each workspace.
    pub(super) plans: BTreeMap<u32, Tree>,
    pub(super) until: Instant,
}

impl Earlier {
    /// Workspaces that still wait for a window.
    pub fn spaces(&self) -> impl Iterator<Item = u32> + '_ {
        self.places.iter().filter(|p| p.taken.is_none()).map(|p| p.space)
    }

    fn rank(&self, id: u32) -> Option<usize> {
        self.places.iter().position(|p| p.taken == Some(id))
    }

    /// Instead of the id of a window that isn't there yet.
    fn id(&self, i: usize) -> u32 {
        self.places[i].taken.unwrap_or(1 << 31 | i as u32)
    }
}

fn number(v: &Value, key: &str) -> Option<i32> {
    i32::try_from(v.get(key)?.int()?).ok()
}

fn flag(v: &Value, key: &str) -> Option<bool> {
    v.get(key)?.bool()
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key).and_then(Value::list).unwrap_or_default()
}

impl Desktop {
    /// How all windows are, for [`Desktop::restore`].
    pub fn describe(&mut self) -> Value {
        self.settle_spaces();
        let at = |space: u32| self.spaces.find(space).unwrap_or_default();
        let monitor = |m: usize| {
            let one = |space: u32| {
                let mut v = map([]);
                let Value::Map(entries) = &mut v else { unreachable!() };
                if let Some(tiled) = self.spaces.chosen(space) {
                    entries.insert("tiled".into(), tiled.into());
                }
                if let Some(tiles) = self.tiles_text(space).filter(|t| !t.is_empty()) {
                    entries.insert("tiles".into(), tiles.as_str().into());
                }
                v
            };
            let shown = at(self.spaces.shown(m)).1;
            map([
                ("id", (self.ids.get(m).copied().unwrap_or(0) as i64).into()),
                ("shown", (shown as i64).into()),
                ("workspaces", Value::List(self.spaces.row(m).map(one).collect())),
            ])
        };
        let monitors = (0..self.monitors.all().len()).map(monitor).collect();
        let describe = |id: u32, p: &Place| {
            let (monitor, workspace) = at(p.space);
            let mut v = map([
                ("id", (id as i64).into()),
                ("order", (p.order as i64).into()),
                ("app", p.app.as_str().into()),
                ("title", p.title.as_str().into()),
                ("monitor", (monitor as i64).into()),
                ("workspace", (workspace as i64).into()),
                ("x", (p.rect.x as i64).into()),
                ("y", (p.rect.y as i64).into()),
                ("width", (p.rect.w as i64).into()),
                ("height", (p.rect.h as i64).into()),
                ("fixed", p.fixed.into()),
                ("maximized", p.maximized.into()),
                ("minimized", p.minimized.into()),
                ("focused", p.focused.into()),
            ]);
            if let (Value::Map(entries), Some(floats)) = (&mut v, p.floats) {
                entries.insert("floats".into(), floats.into());
            }
            v
        };
        // Those that haven't come yet, if they still may.
        let earlier = self.earlier.iter().flat_map(|e| e.places.iter().enumerate().map(|(i, p)| (e.id(i), p)));
        let mut windows: Vec<Value> = earlier.filter(|(_, p)| p.taken.is_none()).map(|(i, p)| describe(i, p)).collect();
        // They have just used a menu to log out.
        let focus = self.in_use().or(self.last_used);
        for w in self.windows.iter().filter(|w| w.is_listed() && self.leads(w.key).len() == 1) {
            let corner = self.monitor(at(w.space).0);
            let r = w.loose.or(w.restore.filter(|_| w.state != 0)).unwrap_or(w.rect);
            let place = Place {
                order: w.order,
                app: self.app(w).into(),
                title: w.record.title.clone(),
                space: w.space,
                rect: Rect { x: r.x - corner.x, y: r.y - corner.y, ..r },
                fixed: w.is_fixed(),
                maximized: w.state & MAXIMIZED != 0,
                minimized: w.minimized,
                focused: focus == Some(w.key),
                floats: w.floats,
                taken: None,
            };
            windows.push(describe(w.id, &place));
        }
        // The front ones count, if there are too many for a message.
        let windows = windows.split_off(windows.len().saturating_sub(100));
        map([("monitors", Value::List(monitors)), ("windows", Value::List(windows))])
    }

    fn tiles_text(&self, space: u32) -> Option<String> {
        let tree = self.trees.get(&space);
        if let Some(e) = &self.earlier {
            // With the gaps for those that aren't there yet.
            if let Some(plan) = e.plans.get(&space).filter(|_| self.is_as_planned(space, tree)) {
                return Some(plan.write(|k| Some(e.id(k.1 as usize))));
            }
        }
        Some(tree?.write(|k| self.find(k).map(|w| w.id)))
    }

    /// Have windows go where they were. That works only once, when a session has just
    /// started, and says whether it did.
    pub fn restore(&mut self, was: &Value) -> bool {
        if std::mem::replace(&mut self.restored, true) {
            return false;
        }
        self.settle_spaces();
        let monitors = list(was, "monitors");
        let mut spaces: Vec<Vec<u32>> = vec![];
        for m in monitors.iter().take(MOST) {
            let id = m.get("id").and_then(Value::int).and_then(|i| u32::try_from(i).ok()).unwrap_or(0);
            let shown = number(m, "shown").and_then(|s| usize::try_from(s).ok()).unwrap_or(0);
            let tiled: Vec<Option<bool>> = list(m, "workspaces").iter().take(MOST).map(|s| flag(s, "tiled")).collect();
            spaces.push(self.spaces.recall(&self.ids, id, shown, &tiled));
        }
        let (mut places, mut ids) = (vec![], BTreeMap::new());
        for w in list(was, "windows").iter().take(MOST) {
            let place = |key| number(w, key).and_then(|i| usize::try_from(i).ok());
            let space = place("monitor").and_then(|m| spaces.get(m)?.get(place("workspace")?));
            let text = |key| w.get(key).and_then(Value::str).unwrap_or_default().to_string();
            // Limited, so that sums stay harmless.
            let side = |key| number(w, key).map(|v| v.clamp(-(MAX_SIZE as i32), MAX_SIZE as i32));
            let (Some(space), Some(x), Some(y), Some(width), Some(height)) =
                (space, side("x"), side("y"), side("width"), side("height"))
            else {
                continue;
            };
            let on = |key| flag(w, key).unwrap_or(false);
            if let Some(id) = w.get("id").and_then(Value::int).and_then(|i| u32::try_from(i).ok()) {
                ids.insert(id, places.len() as u32);
            }
            places.push(Place {
                order: number(w, "order").map_or(0, |o| o.max(0) as u32),
                app: text("app"),
                title: text("title"),
                space: *space,
                rect: Rect { x, y, w: width.max(1), h: height.max(1) },
                fixed: on("fixed"),
                maximized: on("maximized"),
                minimized: on("minimized"),
                focused: on("focused"),
                floats: flag(w, "floats"),
                taken: None,
            });
        }
        // Count from 0 again, so that new windows come after them.
        let mut order: Vec<usize> = (0..places.len()).collect();
        order.sort_by_key(|i| places[*i].order);
        order.into_iter().enumerate().for_each(|(o, i)| places[i].order = o as u32);
        let mut plans = BTreeMap::new();
        for (m, spaces) in monitors.iter().zip(&spaces) {
            for (s, space) in list(m, "workspaces").iter().zip(spaces) {
                let tree = s.get("tiles").and_then(Value::str).and_then(Tree::read);
                let place = |k: Key| ids.get(&k.1).filter(|i| places[**i as usize].space == *space);
                plans.extend(tree.map(|t| (*space, t.with(|k| Some((PLAN, *place(k)?))))));
            }
        }
        self.earlier = Some(Earlier { places, plans, until: Instant::now() + PATIENCE });
        self.settle_spaces();
        self.changed = true;
        self.dirty = true;
        // Another workspace may be shown now.
        self.set_focus(self.top());
        true
    }

    /// When to stop waiting.
    pub fn forgets_at(&self) -> Option<Instant> {
        self.earlier.as_ref().map(|e| e.until)
    }

    /// All windows are there, or it's too late for them.
    pub(super) fn forget_earlier(&mut self) {
        let is_over = |e: &Earlier| e.places.iter().all(|p| p.taken.is_some()) || Instant::now() >= e.until;
        if self.earlier.as_ref().is_some_and(is_over) {
            self.earlier = None;
            self.changed = true;
        }
    }

    /// Put a new window where the one before it was. Says whether there was one.
    pub(super) fn recall(&mut self, key: Key) -> bool {
        let Some(w) = self.find(key).filter(|w| w.is_listed() && w.record.owner.is_none()) else { return false };
        let Some(e) = self.earlier.as_ref().filter(|e| e.rank(w.id).is_none()) else { return false };
        let app = self.app(w);
        let mine = |p: &&Place| p.taken.is_none() && p.app == app;
        let same = |p: &Place| mine(&p) && p.title == w.record.title;
        let i = e.places.iter().position(same).or_else(|| e.places.iter().position(|p| mine(&p)));
        let Some((i, p)) = i.map(|i| (i, &e.places[i])) else { return false };
        let Some((monitor, _)) = self.spaces.find(p.space) else { return false };
        let (all, work, now) = (self.monitor(monitor), self.work(monitor), w.rect);
        // Some apps show a small one first, and that isn't it yet.
        let is_first = w.is_fixed() && !p.fixed;
        let mut r = Rect { x: all.x + p.rect.x, y: all.y + p.rect.y, ..p.rect };
        if w.is_fixed() {
            (r.w, r.h) = (now.w, now.h);
        } else {
            let least = w.least();
            (r.w, r.h) = (r.w.min(all.w).max(least.0), r.h.min(all.h).max(least.1));
        }
        if is_first {
            (r.x, r.y) = (work.x + (work.w - r.w) / 2, work.y + (work.h - r.h) / 2);
        } else {
            (r.x, r.y) = self.reachable(r);
        }
        let (space, floats, focused) = (p.space, p.floats, p.focused);
        let (maximized, minimized) = (p.maximized && !is_first, p.minimized && !is_first);
        let (id, order) = (w.id, p.order);
        // The user may have turned to something else meanwhile.
        let takes_focus = match self.focus.and_then(|f| self.find(f)) {
            None => true,
            Some(f) => focused && e.rank(f.id).is_some(),
        };
        let above = self.windows.iter().position(|o| e.rank(o.id).is_some_and(|r| r > i));

        let Some(w) = self.find_mut(key) else { return false };
        w.space = space;
        w.calls = false;
        (w.rect.x, w.rect.y) = (r.x, r.y);
        if !is_first {
            (w.floats, w.order) = (floats, order);
        }
        if w.state != 0 {
            w.restore = Some(r);
        } else if (r.w, r.h) != (now.w, now.h) {
            (w.want, w.place, w.asked) = (Some((r.w, r.h)), Some((r.x, r.y)), None);
        }
        if self.is_tiled(space) && self.find(key).is_some_and(|w| self.can_tile(w)) {
            // It gets the right one before it shows. Until then it mustn't count as floating.
            self.find_mut(key).into_iter().for_each(|w| (w.tile, w.loose) = (Some(r), Some(r)));
        }
        if maximized && self.find(key).is_some_and(|w| w.state == 0) {
            self.set_state(key, MAXIMIZED);
            self.find_mut(key).into_iter().for_each(|w| w.restore = Some(r));
        } else {
            self.ask(key);
        }
        if !is_first {
            if let Some(e) = &mut self.earlier {
                e.places[i].taken = Some(id);
            }
        }
        // Behind those that were in front of it.
        let from = self.windows.iter().position(|w| w.key == key);
        if let (Some(to), Some(from)) = (above, from) {
            if to < from {
                self.windows[to..=from].rotate_right(1);
            }
        }
        self.restack();
        if minimized {
            self.minimize(key);
        } else if takes_focus && self.find(key).is_some_and(|w| self.is_here(w)) {
            self.set_focus(Some(key));
        }
        self.changed = true;
        self.dirty = true;
        true
    }

    /// The window that has a place in the plan.
    fn planned(&self, place: Key) -> Option<Key> {
        let id = self.earlier.as_ref()?.places.get(place.1 as usize)?.taken?;
        self.windows.iter().find(|w| w.id == id).map(|w| w.key)
    }

    fn is_as_planned(&self, space: u32, tree: Option<&Tree>) -> bool {
        let Some(plan) = self.earlier.as_ref().and_then(|e| e.plans.get(&space)) else { return false };
        let empty = Tree::default();
        let tree = tree.unwrap_or(&empty);
        plan.with(|p| self.planned(p).filter(|k| tree.has(*k))).is_like(tree)
    }

    /// The tiles of a workspace with some new windows, if they are still as planned.
    pub(super) fn follow_plan(&self, space: u32, tree: &Tree, new: &[Key]) -> Option<Tree> {
        let plan = self.earlier.as_ref()?.plans.get(&space).filter(|_| self.is_as_planned(space, Some(tree)))?;
        Some(plan.with(|p| self.planned(p).filter(|k| tree.has(*k) || new.contains(k))))
    }
}
