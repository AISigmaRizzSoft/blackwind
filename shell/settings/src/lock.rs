// SPDX-License-Identifier: MIT
//! What is on the lock screen, and where: a small picture of it to drag widgets around on. Only what may be there can
//! be added, and the password can't be removed.
use crate::card;
use bw_app::panels::{On, MAX_WIDGETS};
use bw_app::widgets::{place_for, standard_lock, Kind, Placed, Widget, WHOLE};
use bw_app::{Action, Align, App, Id, Origin, Press, Ui};

/// The picture is as large as fits into this. It has to fit into a small window, too.
const MOST: (f32, f32) = (400.0, 260.0);
/// If nobody knows how large the monitor is
const USUAL: (i64, i64) = (1920, 1080);
/// How far an arrow moves something, in thousandths
const STEP: i32 = 50;

const MOVES: [(&str, &str, (i32, i32)); 4] =
    [("←", "Move left", (-1, 0)), ("→", "Move right", (1, 0)), ("↑", "Move up", (0, -1)), ("↓", "Move down", (0, 1))];

/// A monitor that is on: its name and size
type Monitor = (String, (i64, i64));

pub struct Card {
    monitors: Vec<Monitor>,
    /// The one in the picture
    shown: usize,
    /// Buttons for them, if there are several
    tabs: Id,
    tab_buttons: Vec<Id>,
    map: Id,
    /// In the order of the settings. None for those on other monitors
    tiles: Vec<Option<Id>>,
    /// Where they are in the picture
    corners: Vec<(i32, i32)>,
    /// Of the picture
    size: (i32, i32),
    scale: f32,
    selected: usize,
    /// While one is dragged: where the pointer holds it
    held: Option<(i32, i32)>,
    about: Id,
    moves: [Id; 4],
    remove: Id,
    monitor_row: Id,
    monitor_list: Id,
    monitor_choices: Vec<(Id, On)>,
    look_row: Id,
    look_choices: Id,
    looks: Vec<(Id, Option<u8>)>,
    /// And whose they are
    looks_of: Option<Kind>,
    /// What can be added
    add: Vec<(Id, Kind)>,
    reset: Id,
}

fn name_of(widget: &Widget) -> &'static str {
    match (&widget.kind, widget.variant_name()) {
        (Kind::Clock, _) => "Clock",
        (Kind::Audio, Some("microphone")) => "Microphone",
        (Kind::Audio, Some("both")) => "Audio",
        (Kind::Audio, _) => "Speaker",
        _ => "Password",
    }
}

/// How large it is in a picture of this scale, but never too small for its name. It isn't exact, because that depends
/// on the text size, too.
fn size_of(widget: &Widget, scale: f32) -> (i32, i32) {
    let ((w, h), least) = match (&widget.kind, widget.variant_name()) {
        (Kind::Clock, None | Some("large")) => ((266, 146), (80, 40)),
        (Kind::Clock, Some("time")) => ((130, 64), (80, 24)),
        (Kind::Clock, _) => ((370, 64), (80, 24)),
        (Kind::Audio, Some("both")) => ((342, 132), (104, 40)),
        (Kind::Audio, _) => ((342, 86), (104, 26)),
        _ => ((302, 92), (104, 26)),
    };
    let one = |real: i32, least: i32| ((real as f32 * scale) as i32).max(least);
    (one(w, least.0), one(h, least.1))
}

/// A row with a name, and room for buttons on the right.
fn row(ui: &mut Ui, card: Id, name: &str) -> (Id, Id) {
    let row = ui.row(16.0);
    let text = ui.text(name);
    ui.set_expand(text, true, false);
    ui.set_align(text, Align::Fill, Align::Center);
    ui.add(row, text);
    let choices = ui.flow(4.0);
    ui.set_class(choices, "choices", true);
    ui.add(row, choices);
    ui.add(card, row);
    (row, choices)
}

fn choice(ui: &mut Ui, choices: Id, name: &str) -> Id {
    let b = ui.empty_button(Press::Radio);
    let text = ui.text(name);
    ui.add(b, text);
    ui.add(choices, b);
    b
}

/// The next place in this direction.
fn step(at: i32, by: i32) -> i32 {
    match by {
        1 => (at / STEP + 1) * STEP,
        -1 => (at - 1).div_euclid(STEP) * STEP,
        _ => at,
    }
    .clamp(0, WHOLE)
}

impl Card {
    pub fn new(ui: &mut Ui, page: Id) -> Card {
        let card = card(ui, page, "On the lock screen");
        let holder = ui.column(10.0);
        ui.set_class(holder, "map", true);
        ui.set_align(holder, Align::Center, Align::Center);
        let tabs = ui.row(4.0);
        ui.set_class(tabs, "choices", true);
        ui.set_align(tabs, Align::Center, Align::Center);
        ui.add(holder, tabs);
        let map = ui.column(0.0);
        ui.set_css_id(map, "lock-map");
        ui.add(holder, map);
        ui.add(card, holder);
        let help = ui.paragraph("Drag them to where they should be.");
        ui.set_class(help, "dim", true);
        ui.set_class(help, "help", true);
        ui.set_align(help, Align::Center, Align::Fill);
        ui.add(card, help);

        let line = ui.row(4.0);
        ui.set_class(line, "moves", true);
        let about = ui.text("");
        ui.set_expand(about, true, false);
        ui.set_align(about, Align::Fill, Align::Center);
        ui.add(line, about);
        let moves = MOVES.map(|(sign, name, _)| {
            let b = ui.button(sign);
            ui.set_label(b, name);
            ui.add(line, b);
            b
        });
        let remove = ui.button("Remove");
        ui.add(line, remove);
        ui.add(card, line);
        let (monitor_row, monitor_list) = row(ui, card, "Monitor");
        let (look_row, look_choices) = row(ui, card, "Looks like");
        let (_, choices) = row(ui, card, "Add");
        let add = [Kind::Clock, Kind::Audio].map(|kind| {
            let b = ui.button(if kind == Kind::Clock { "Clock" } else { "Audio" });
            ui.set_label(b, if kind == Kind::Clock { "Add a clock" } else { "Add audio" });
            ui.add(choices, b);
            (b, kind)
        });
        let reset = ui.button("Reset");
        ui.set_label(reset, "Reset the lock screen");
        ui.add(choices, reset);
        Card {
            monitors: vec![],
            shown: 0,
            tabs,
            tab_buttons: vec![],
            map,
            tiles: vec![],
            corners: vec![],
            size: (1, 1),
            scale: 1.0,
            selected: 0,
            held: None,
            about,
            moves,
            remove,
            monitor_row,
            monitor_list,
            monitor_choices: vec![],
            look_row,
            look_choices,
            looks: vec![],
            looks_of: None,
            add: add.into(),
            reset,
        }
    }

    /// Those that are on now, the main one first.
    pub fn set_monitors(&mut self, app: &mut App, mut monitors: Vec<Monitor>, all: &[Placed]) {
        if monitors.is_empty() {
            monitors.push((String::new(), USUAL));
        }
        if monitors == self.monitors {
            return;
        }
        let shown = self.monitors.get(self.shown).map(|m| m.0.clone());
        self.shown = monitors.iter().position(|m| Some(&m.0) == shown.as_ref()).unwrap_or(0);
        self.monitors = monitors;
        self.held = None;
        let ui = app.ui();
        ui.clear(self.tabs);
        ui.set_visible(self.tabs, self.monitors.len() > 1);
        self.tab_buttons = self.monitors.iter().map(|(name, _)| choice(ui, self.tabs, name)).collect();
        self.show(app, all);
    }

    /// Whether something is on the monitor in the picture. The password is on the main one if it is nowhere else.
    fn is_here(&self, placed: &Placed) -> bool {
        match &placed.monitor {
            On::All => true,
            On::Main => self.shown == 0,
            On::Only(name) if *name == self.monitors[self.shown].0 => true,
            On::Only(name) => {
                let is_gone = !self.monitors.iter().any(|m| m.0 == *name);
                is_gone && self.shown == 0 && placed.widget.kind == Kind::Password
            }
        }
    }

    /// Bring everything up to date with the settings.
    pub fn show(&mut self, app: &mut App, all: &[Placed]) {
        let focused = app.ui().focused();
        let on_tile = self.tiles.iter().any(|t| t.is_some() && *t == focused);
        if !all.get(self.selected).is_some_and(|p| self.is_here(p)) {
            self.selected = all.iter().position(|p| self.is_here(p)).unwrap_or(0);
        }
        let (w, h) = self.monitors[self.shown].1;
        self.scale = (MOST.0 / w.max(1) as f32).min(MOST.1 / h.max(1) as f32);
        self.size = ((w as f32 * self.scale) as i32, (h as f32 * self.scale) as i32);
        let ui = app.ui();
        for (i, b) in self.tab_buttons.iter().enumerate() {
            ui.set_on(*b, i == self.shown);
        }
        ui.clear(self.map);
        self.tiles.clear();
        for (i, placed) in all.iter().enumerate() {
            if !self.is_here(placed) {
                self.tiles.push(None);
                continue;
            }
            let name = name_of(&placed.widget);
            let tile = ui.empty_button(Press::Click);
            let text = ui.short_text(name);
            ui.set_expand(text, true, true);
            ui.set_align(text, Align::Center, Align::Center);
            ui.set_max_width(text, size_of(&placed.widget, self.scale).0 as f32 - 6.0);
            ui.add(tile, text);
            ui.set_label(tile, name);
            ui.set_class(tile, "tile", true);
            ui.set_class(tile, "chosen", i == self.selected);
            ui.set_css_id(tile, &format!("lock-{i}"));
            ui.set_draggable(tile, true);
            ui.set_align(tile, Align::Start, Align::Fill);
            ui.add(self.map, tile);
            self.tiles.push(Some(tile));
        }
        self.show_details(ui, all);
        self.corners = all.iter().map(|p| p.corner(self.size, size_of(&p.widget, self.scale))).collect();
        self.place_tiles(ui, all);
        // The keyboard stays with the one that was moved.
        if on_tile {
            ui.focus(self.tiles.get(self.selected).copied().flatten());
        } else if focused.is_some() && ui.focused().is_none() {
            ui.focus(Some(self.moves[0]));
        }
    }

    fn show_details(&mut self, ui: &mut Ui, all: &[Placed]) {
        let Some(placed) = all.get(self.selected) else { return };
        ui.set_text(self.about, name_of(&placed.widget));
        ui.set_enabled(self.remove, placed.widget.kind != Kind::Password);
        for (b, (_, _, (x, y))) in self.moves.iter().zip(MOVES) {
            ui.set_enabled(*b, (step(placed.at.0, x), step(placed.at.1, y)) != placed.at);
        }
        for (b, _) in &self.add {
            ui.set_enabled(*b, all.len() < MAX_WIDGETS);
        }
        ui.set_enabled(self.reset, *all != standard_lock());

        // Only made anew if they are others, so that the keyboard can stay on them.
        let names = self.monitors.iter().map(|m| On::Only(m.0.clone()));
        let mut choices: Vec<On> = [On::All, On::Main].into_iter().chain(names).collect();
        if !choices.contains(&placed.monitor) {
            choices.push(placed.monitor.clone());
        }
        ui.set_visible(self.monitor_row, self.monitors.len() > 1 || choices.len() > 3);
        if !choices.iter().eq(self.monitor_choices.iter().map(|(_, on)| on)) {
            ui.clear(self.monitor_list);
            let name = |on: &On| match on {
                On::All => "All".to_string(),
                On::Main => "Main".to_string(),
                On::Only(name) => name.clone(),
            };
            self.monitor_choices =
                choices.into_iter().map(|on| (choice(ui, self.monitor_list, &name(&on)), on)).collect();
        }
        for (b, on) in &self.monitor_choices {
            ui.set_on(*b, *on == placed.monitor);
        }

        let variants = placed.widget.kind.variants();
        // Not hidden, because everything would jump then.
        ui.set_enabled(self.look_row, !variants.is_empty());
        if self.looks_of.as_ref() != Some(&placed.widget.kind) {
            self.looks_of = Some(placed.widget.kind.clone());
            ui.clear(self.look_choices);
            let named = variants.iter().enumerate().map(|(i, (id, name))| {
                // Nothing opens there, so both are in one.
                (Some(i as u8), if *id == "both" { "Both" } else { *name })
            });
            self.looks = std::iter::once((None, "Automatic"))
                .chain(named)
                .map(|(variant, name)| (choice(ui, self.look_choices, name), variant))
                .collect();
        }
        for (b, variant) in &self.looks {
            ui.set_on(*b, *variant == placed.widget.variant);
        }
    }

    /// Put the tiles where they belong. They are in a column, but each takes no height there, so that all of them count
    /// from its top.
    fn place_tiles(&self, ui: &mut Ui, all: &[Placed]) {
        let (w, h) = self.size;
        let mut css = format!("#lock-map {{ min-width: {w}px; min-height: {h}px }}\n");
        for (i, ((x, y), placed)) in self.corners.iter().zip(all).enumerate() {
            let (w, h) = size_of(&placed.widget, self.scale);
            let below = -(y + h);
            css += &format!("#lock-{i} {{ min-width: {w}px; min-height: {h}px; margin: {y}px 0 {below}px {x}px }}\n");
        }
        ui.set_css(Origin::Extra(1), &css);
    }

    /// Whether this was about the lock screen. If so, `all` is how the user wants it now.
    pub fn action(&mut self, app: &mut App, action: &Action, all: &mut Vec<Placed>) -> bool {
        let tile = |id: &Id| self.tiles.iter().position(|t| *t == Some(*id));
        match action {
            Action::Drag(id, x, y) | Action::Drop(id, x, y) => {
                let Some(i) = tile(id).filter(|i| *i < all.len()) else { return false };
                let ui = app.ui();
                let (map, its) = (ui.rect(self.map), ui.rect(*id));
                let size = size_of(&all[i].widget, self.scale);
                let (x, y) = (*x as i32, *y as i32);
                // The pointer may have left it by the time that this is known to be dragging.
                let (hx, hy) = *self
                    .held
                    .get_or_insert(((x - its.x as i32).clamp(0, size.0), (y - its.y as i32).clamp(0, size.1)));
                let corner = (x - hx - map.x as i32, y - hy - map.y as i32);
                let mut placed = all[i].clone();
                placed.at = place_for(corner, self.size, size);
                self.corners[i] = placed.corner(self.size, size);
                if matches!(action, Action::Drop(..)) {
                    self.held = None;
                    self.selected = i;
                    all[i] = placed;
                } else {
                    self.place_tiles(app.ui(), all);
                    return true;
                }
            }
            Action::Clicked(id) => {
                if let Some(i) = tile(id) {
                    self.selected = i;
                } else if let Some(i) = self.moves.iter().position(|m| m == id) {
                    let Some(p) = all.get_mut(self.selected) else { return true };
                    let (_, _, (x, y)) = MOVES[i];
                    p.at = (step(p.at.0, x), step(p.at.1, y));
                } else if *id == self.remove {
                    if all.get(self.selected).is_some_and(|p| p.widget.kind != Kind::Password) {
                        all.remove(self.selected);
                    }
                } else if *id == self.reset {
                    *all = standard_lock();
                } else if let Some((_, kind)) = self.add.iter().find(|(b, _)| b == id) {
                    // In the upper left corner, where most have nothing.
                    let new = Placed { monitor: On::All, ..Placed::new(kind.clone().into(), (0, 0)) };
                    self.selected = all.len();
                    all.push(new);
                } else {
                    return false;
                }
            }
            Action::Toggled(id, _) => {
                if let Some(i) = self.tab_buttons.iter().position(|b| b == id) {
                    self.shown = i;
                } else if let Some((_, on)) = self.monitor_choices.iter().find(|(b, _)| b == id) {
                    let Some(p) = all.get_mut(self.selected) else { return true };
                    p.monitor = on.clone();
                    // Go along with it.
                    if !self.is_here(p) {
                        let there = |m: &Monitor| *on == On::Only(m.0.clone());
                        self.shown = self.monitors.iter().position(there).unwrap_or(0);
                    }
                } else if let Some((_, variant)) = self.looks.iter().find(|(b, _)| b == id) {
                    let Some(p) = all.get_mut(self.selected) else { return true };
                    p.widget.variant = *variant;
                } else {
                    return false;
                }
            }
            _ => return false,
        }
        self.show(app, all);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps() {
        assert_eq!([step(0, 1), step(49, 1), step(50, 1), step(990, 1), step(1000, 1)], [50, 50, 100, 1000, 1000]);
        assert_eq!([step(0, -1), step(49, -1), step(50, -1), step(51, -1), step(1000, -1)], [0, 0, 0, 50, 950]);
        assert_eq!(step(123, 0), 123);
    }
}
