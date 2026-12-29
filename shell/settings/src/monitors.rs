// SPDX-License-Identifier: MIT
//! The part of the window about monitors: a map of them to drag them around on.
//! It is only there if there are several.
use crate::{card, line};
use bw_app::{map, Action, Align, App, Id, Origin, Press, Session, Ui, Value};

/// The map takes at most this much space.
const MAP: (f32, f32) = (420.0, 170.0);
/// And one monitor at most this width.
const TILE: f32 = 150.0;

#[derive(Clone, Debug, PartialEq)]
struct Monitor {
    name: String,
    size: (i64, i64),
    row: i64,
    main: bool,
    on: bool,
}

/// Where a monitor would go: into a row, or between two if that isn't there yet,
/// before the one with this number.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Target {
    row: i64,
    is_new: bool,
    before: Option<usize>,
}

pub struct Card {
    section: Id,
    map: Id,
    /// One for each monitor.
    tiles: Vec<Id>,
    /// The widgets of the rows, from the top.
    rows: Vec<Id>,
    /// Shows where the one that is dragged would go.
    marker: Option<(Target, Id)>,
    selected: String,
    about: Id,
    /// To the left, right, up and down.
    moves: [Id; 4],
    main: Id,
    on: Id,
    /// From left to right.
    monitors: Vec<Monitor>,
}

const MOVES: [(&str, &str); 4] = [("←", "Move left"), ("→", "Move right"), ("↑", "Move up"), ("↓", "Move down")];

fn read(list: &Value) -> Vec<Monitor> {
    let one = |v: &Value| {
        Some(Monitor {
            name: v.get("name")?.str()?.into(),
            size: (v.get("width")?.int()?.max(1), v.get("height")?.int()?.max(1)),
            row: v.get("row")?.int()?,
            main: v.get("main")?.bool()?,
            on: v.get("on")?.bool()?,
        })
    };
    list.list().unwrap_or_default().iter().filter_map(one).collect()
}

/// Number the rows from zero.
fn count_rows(all: &mut [Monitor]) -> i64 {
    let mut rows: Vec<i64> = all.iter().map(|m| m.row).collect();
    rows.sort();
    rows.dedup();
    all.iter_mut().for_each(|m| m.row = rows.iter().position(|r| *r == m.row).unwrap() as i64);
    rows.len() as i64
}

/// Take one somewhere else.
fn put(all: &[Monitor], which: usize, to: Target) -> Vec<Monitor> {
    let mut new = all.to_vec();
    if to.is_new {
        new.iter_mut().filter(|m| m.row >= to.row).for_each(|m| m.row += 1);
    }
    let mut m = new.remove(which);
    m.row = to.row;
    // Without one to be before, it is the last of all.
    let at = to.before.map_or(new.len(), |b| b - (b > which) as usize);
    new.insert(at, m);
    count_rows(&mut new);
    new
}

/// What the arrows do. None if there is nothing in that direction.
fn step(all: &[Monitor], which: usize, direction: usize) -> Option<Vec<Monitor>> {
    let me = &all[which];
    let same = |m: &Monitor| m.row == me.row;
    let mut new = all.to_vec();
    match direction {
        0 => new.swap(which, (0..which).rev().find(|i| same(&all[*i]))?),
        1 => new.swap(which, (which + 1..all.len()).find(|i| same(&all[*i]))?),
        _ => {
            let last = all.iter().map(|m| m.row).max()?;
            let (at_end, by) = if direction == 2 { (me.row == 0, -1) } else { (me.row == last, 1) };
            // One that is alone there can't get any further.
            if at_end && all.iter().filter(|m| same(m)).count() == 1 {
                return None;
            }
            new[which].row += by;
        }
    }
    count_rows(&mut new);
    Some(new)
}

impl Card {
    pub fn new(ui: &mut Ui, page: Id) -> Card {
        let section = ui.column(10.0);
        ui.set_class(section, "section", true);
        ui.set_visible(section, false);
        ui.add(page, section);
        let card = card(ui, section, "Monitors");
        let map = ui.column(4.0);
        ui.set_class(map, "map", true);
        ui.set_align(map, Align::Center, Align::Center);
        ui.add(card, map);
        let help = ui.paragraph("Drag them to where they stand on your desk.");
        ui.set_class(help, "dim", true);
        ui.set_class(help, "help", true);
        ui.set_align(help, Align::Center, Align::Fill);
        ui.add(card, help);

        let row = ui.row(4.0);
        ui.set_class(row, "moves", true);
        let about = ui.text("");
        ui.set_expand(about, true, false);
        ui.set_align(about, Align::Fill, Align::Center);
        ui.add(row, about);
        let moves = MOVES.map(|(sign, name)| {
            let b = ui.button(sign);
            ui.set_label(b, name);
            ui.add(row, b);
            b
        });
        ui.add(card, row);
        let main = ui.switch(false);
        line(ui, card, "Main monitor", "The panels are on this one.", main);
        let on = ui.switch(true);
        line(ui, card, "Use this monitor", "", on);
        let (tiles, rows, monitors, selected) = (vec![], vec![], vec![], String::new());
        Card { section, map, tiles, rows, marker: None, selected, about, moves, main, on, monitors }
    }

    /// Ask what there is.
    pub fn refresh(&mut self, app: &mut App) {
        // In a window on another desktop there is no such program.
        let list = app.session.call("screen", "monitors", map([])).map(|r| read(&r.0)).unwrap_or_default();
        self.show(app.ui(), list);
    }

    /// Names and sizes of those that are on, the main one first
    pub fn in_use(&self) -> Vec<(String, (i64, i64))> {
        let mut on: Vec<_> = self.monitors.iter().filter(|m| m.on).collect();
        on.sort_by_key(|m| !m.main);
        on.into_iter().map(|m| (m.name.clone(), m.size)).collect()
    }

    fn arrange(&mut self, session: &mut Session, new: &[Monitor]) -> std::io::Result<Vec<Monitor>> {
        let one = |m: &Monitor| {
            map([("name", m.name.as_str().into()), ("row", m.row.into()), ("main", m.main.into()), ("on", m.on.into())])
        };
        let body = map([("monitors", Value::List(new.iter().map(one).collect()))]);
        Ok(read(&session.call("screen", "arrange", body)?.0))
    }

    fn current(&self) -> Option<usize> {
        self.monitors.iter().position(|m| m.name == self.selected)
    }

    fn show(&mut self, ui: &mut Ui, mut list: Vec<Monitor>) {
        let rows = count_rows(&mut list);
        ui.set_visible(self.section, list.len() > 1);
        if !list.iter().any(|m| m.name == self.selected) {
            self.selected = list.iter().find(|m| m.main).map(|m| m.name.clone()).unwrap_or_default();
        }
        if list != self.monitors {
            // The keyboard stays where it was.
            let focused =
                self.tiles.iter().position(|t| ui.focused() == Some(*t)).map(|i| self.monitors[i].name.clone());
            self.monitors = list;
            self.draw_map(ui, rows);
            if let Some(i) = focused.and_then(|n| self.monitors.iter().position(|m| m.name == n)) {
                ui.focus(Some(self.tiles[i]));
            }
        }
        for (tile, m) in self.tiles.iter().zip(&self.monitors) {
            ui.set_class(*tile, "chosen", m.name == self.selected);
        }
        let Some(i) = self.current() else { return };
        let m = &self.monitors[i];
        let focused = ui.focused();
        ui.set_text(self.about, &m.name);
        for (d, b) in self.moves.iter().enumerate() {
            ui.set_enabled(*b, step(&self.monitors, i, d).is_some());
        }
        // There always has to be one.
        ui.set_on(self.main, m.main);
        ui.set_enabled(self.main, m.on && !m.main);
        ui.set_on(self.on, m.on);
        ui.set_enabled(self.on, !m.on || self.monitors.iter().filter(|m| m.on).count() > 1);
        // The keyboard doesn't stay on what can't be used any more.
        if focused.is_some() && ui.focused().is_none() {
            ui.focus(Some(self.tiles[i]));
        }
    }

    fn draw_map(&mut self, ui: &mut Ui, rows: i64) {
        ui.clear(self.map);
        self.marker = None;
        let in_row = |r: i64| self.monitors.iter().filter(move |m| m.row == r);
        let widest = (0..rows).map(|r| in_row(r).map(|m| m.size.0).sum::<i64>()).max().unwrap_or(1);
        let height: i64 = (0..rows).map(|r| in_row(r).map(|m| m.size.1).max().unwrap_or(0)).sum();
        let scale = (MAP.0 / widest as f32).min(MAP.1 / height.max(1) as f32);
        let scale = self.monitors.iter().map(|m| TILE / m.size.0 as f32).fold(scale, f32::min);
        self.rows = (0..rows)
            .map(|_| {
                let row = ui.row(4.0);
                ui.set_align(row, Align::Center, Align::Fill);
                ui.add(self.map, row);
                row
            })
            .collect();
        self.tiles.clear();
        let mut sizes = String::new();
        for m in &self.monitors {
            let tile = ui.empty_button(Press::Click);
            ui.set_class(tile, "monitor", true);
            ui.set_class(tile, "off", !m.on);
            ui.set_align(tile, Align::Fill, Align::Center);
            ui.set_draggable(tile, true);
            // In the middle of something that is as large as the monitor.
            let size = |s: i64, room: f32| (s as f32 * scale - room).max(1.0);
            let texts = ui.column(0.0);
            ui.set_expand(texts, true, true);
            ui.set_align(texts, Align::Center, Align::Center);
            let state = match m {
                Monitor { on: false, .. } => "Off".into(),
                Monitor { main: true, .. } => "Main".into(),
                _ => format!("{} × {}", m.size.0, m.size.1),
            };
            for (text, class) in [(m.name.as_str(), "name"), (&state, "dim")] {
                let text = ui.short_text(text);
                ui.set_class(text, class, true);
                ui.set_align(text, Align::Center, Align::Fill);
                ui.set_max_width(text, size(m.size.0, 14.0));
                ui.add(texts, text);
            }
            let n = self.tiles.len();
            ui.set_css_id(tile, &format!("monitor-{n}"));
            let (w, h) = (size(m.size.0, 0.0), size(m.size.1, 0.0));
            sizes += &format!("#monitor-{n} {{ min-width: {w}px; min-height: {h}px }}\n");
            ui.set_label(tile, &format!("{}, {state}", m.name));
            ui.add(tile, texts);
            ui.add(self.rows[m.row as usize], tile);
            self.tiles.push(tile);
        }
        ui.set_css(Origin::Extra(0), &sizes);
    }

    /// Where one would go if it was let go here.
    fn target(&self, ui: &Ui, x: f32, y: f32) -> Target {
        let count = self.rows.len() as i64;
        let new = |row: i64| Target { row, is_new: true, before: None };
        let rects: Vec<_> = self.rows.iter().map(|r| ui.rect(*r)).collect();
        // The outer quarters are for new rows, and so is everything beyond them.
        if rects.first().is_none_or(|r| y < r.y + r.h / 4.0) {
            return new(0);
        }
        if rects.last().is_none_or(|r| y > r.y + r.h * 0.75) {
            return new(count);
        }
        let row = rects.iter().position(|r| y < r.y + r.h).unwrap_or(rects.len() - 1) as i64;
        let after = |i: &usize| {
            let r = ui.rect(self.tiles[*i]);
            x < r.x + r.w / 2.0
        };
        let before = (0..self.tiles.len()).filter(|i| self.monitors[*i].row == row).find(after);
        Target { row, is_new: false, before }
    }

    fn mark(&mut self, ui: &mut Ui, target: Option<Target>) {
        if self.marker.map(|m| m.0) == target {
            return;
        }
        if let Some((_, old)) = self.marker.take() {
            ui.remove(old);
        }
        let Some(t) = target else { return };
        let marker = ui.row(0.0);
        ui.set_class(marker, if t.is_new { "new-row" } else { "place" }, true);
        if t.is_new {
            ui.add_at(self.map, marker, t.row as usize);
        } else {
            let row = self.monitors.iter().enumerate().filter(|(_, m)| m.row == t.row);
            let at = row.take_while(|(i, _)| Some(*i) != t.before).count();
            ui.add_at(self.rows[t.row as usize], marker, at);
        }
        self.marker = Some((t, marker));
    }

    /// Whether this was about monitors, and what went wrong.
    pub fn action(&mut self, app: &mut App, action: &Action) -> Option<Result<(), String>> {
        let tile = |id: &Id| self.tiles.iter().position(|t| t == id);
        let mut new = self.monitors.clone();
        match action {
            Action::Clicked(id) => {
                if let Some(i) = tile(id) {
                    self.selected = self.monitors[i].name.clone();
                } else {
                    let direction = self.moves.iter().position(|m| m == id)?;
                    new = step(&self.monitors, self.current()?, direction).unwrap_or(new);
                }
            }
            Action::Toggled(id, on) if *id == self.main => {
                let i = self.current()?;
                if *on {
                    new.iter_mut().enumerate().for_each(|(n, m)| m.main = n == i);
                }
            }
            Action::Toggled(id, on) if *id == self.on => new[self.current()?].on = *on,
            Action::Drag(id, x, y) => {
                tile(id)?;
                let target = self.target(app.ui(), *x, *y);
                self.mark(app.ui(), Some(target));
                return Some(Ok(()));
            }
            Action::Drop(id, x, y) => {
                let i = tile(id)?;
                let target = self.target(app.ui(), *x, *y);
                self.mark(app.ui(), None);
                self.selected = self.monitors[i].name.clone();
                new = put(&self.monitors, i, target);
            }
            _ => return None,
        }
        let mut result = Ok(());
        if new != self.monitors {
            match self.arrange(&mut app.session, &new) {
                Ok(list) => new = list,
                Err(e) => {
                    result = Err(format!("Can't move the monitors: {e}"));
                    new = self.monitors.clone();
                }
            }
        }
        self.show(app.ui(), new);
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitors(rows: &[(&str, i64)]) -> Vec<Monitor> {
        let one = |(n, row): &(&str, i64)| Monitor {
            name: n.to_string(),
            size: (100, 100),
            row: *row,
            main: false,
            on: true,
        };
        rows.iter().map(one).collect()
    }

    fn says(all: &[Monitor]) -> String {
        all.iter().map(|m| format!("{}{}", m.name, m.row)).collect()
    }

    #[test]
    fn arrows() {
        let all = monitors(&[("a", 0), ("b", 0), ("c", 0)]);
        let go = |all: &[Monitor], which, d| step(all, which, d).map(|n| says(&n)).unwrap_or_default();
        assert_eq!([go(&all, 0, 0), go(&all, 2, 0), go(&all, 0, 1), go(&all, 2, 1)], ["", "a0c0b0", "b0a0c0", ""]);
        assert_eq!([go(&all, 1, 2), go(&all, 1, 3)], ["a1b0c1", "a0b1c0"]);
        let up = step(&all, 1, 2).unwrap();
        assert_eq!([go(&up, 1, 2), go(&up, 1, 3), go(&up, 0, 1), go(&up, 0, 2)], ["", "a0b0c0", "c1b0a1", "a0b0c1"]);
    }

    #[test]
    fn dragging() {
        let all = monitors(&[("a", 0), ("b", 0), ("c", 1)]);
        let to = |which, row, is_new, before| says(&put(&all, which, Target { row, is_new, before }));
        assert_eq!(to(1, 0, false, Some(0)), "b0a0c1");
        assert_eq!(to(0, 0, false, None), "b0c1a0");
        assert_eq!(to(0, 0, false, Some(0)), "a0b0c1");
        assert_eq!(to(2, 0, false, Some(1)), "a0c0b0");
        assert_eq!(to(0, 0, true, None), "b1c2a0");
        assert_eq!(to(2, 2, true, None), "a0b0c1");
    }
}
