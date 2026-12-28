// SPDX-License-Identifier: MIT
//! Changing the panels with the mouse. Every change is used and saved at once,
//! and can be undone until the editor is closed.
use crate::panels::{Area, Spot};
use crate::Desktop;
use bw_app::monitors::id_of;
use bw_app::panels::{self, Edge, On, Panel, Part};
use bw_app::{map, Action, Align, Id, Key, Level, Press, Shell, Ui, Value};
use std::io::Result;

const MAX_UNDO: usize = 100;
/// How near a panel something has to be let go to land on it.
const NEAR: i32 = 24;

pub struct Editor {
    pub window: u32,
    area: Area,
    /// Where it was opened, to be on that monitor.
    spot: Spot,
    /// The names of the monitors, as far as they have any.
    names: Vec<Option<String>>,
    chips: Vec<(Id, Part)>,
    /// The panel, and maybe one of its parts by its place in the settings.
    selected: (usize, Option<usize>),
    undo: Vec<Vec<Panel>>,
    drag: Option<Drag>,
    w: Widgets,
}

struct Widgets {
    /// Everything about the selected panel and its selected part.
    about_panel: Id,
    panel: Id,
    edges: [Id; 4],
    /// Which monitors it is on, with a button for each choice.
    monitors: Id,
    choices: Vec<(Id, On)>,
    full: Id,
    hides: Id,
    remove_panel: Id,
    part: Id,
    earlier: Id,
    later: Id,
    remove_part: Id,
    add_panel: Id,
    undo: Id,
    reset: Id,
    done: Id,
}

#[derive(Clone)]
enum What {
    New(Part),
    Part(usize, usize),
    Panel(usize),
}

struct Drag {
    what: What,
    /// Follows the pointer and says what it is.
    ghost: u32,
    label: Id,
    /// Shows on a panel where it would go.
    marker: Option<(usize, Id)>,
    target: Target,
}

#[derive(Clone, Copy, PartialEq)]
enum Target {
    None,
    /// Before this part of the panel that is at this place on the screen.
    Place(usize, usize),
    /// Of the monitor with this number.
    Edge(Edge, usize),
}

fn name_of(part: &Part) -> &str {
    match part {
        Part::Launcher => "Apps button",
        Part::Windows => "Window list",
        Part::Clock => "Clock",
        Part::Session => "Session menu",
        Part::Space => "Space",
        Part::Tray => "Tray",
        Part::Workspaces => "Workspaces",
        Part::Audio => "Audio (CRUDE)",
        Part::App(id) => id,
    }
}

fn name_of_edge(edge: Edge) -> &'static str {
    match edge {
        Edge::Top => "Top",
        Edge::Bottom => "Bottom",
        Edge::Left => "Left",
        Edge::Right => "Right",
    }
}

fn build(ui: &mut Ui) -> (Vec<(Id, Part)>, Widgets) {
    let root = ui.root();
    ui.set_class(root, "editor", true);
    let page = ui.column(12.0);
    ui.set_expand(page, true, true);
    ui.add(root, page);
    let dim = |ui: &mut Ui, text: &str| {
        let t = ui.text(text);
        ui.set_class(t, "dim", true);
        t
    };
    let title = ui.text("Edit panels");
    ui.set_class(title, "title", true);
    ui.add(page, title);
    for line in [
        "Drag these onto a panel, and drag parts off a panel to remove them.",
        "Drag a panel itself to move it to another edge.",
    ] {
        let line = dim(ui, line);
        ui.add(page, line);
    }
    let mut chips = vec![];
    // All in one row wouldn't fit on a small monitor.
    for parts in Part::PLAIN.chunks(4) {
        let row = ui.row(6.0);
        for (_, part) in parts {
            let chip = ui.button(name_of(part));
            ui.set_draggable(chip, true);
            ui.add(row, chip);
            chips.push((chip, part.clone()));
        }
        ui.add(page, row);
    }

    let line = |ui: &mut Ui, card: Id| {
        let row = ui.row(6.0);
        let name = ui.text("");
        ui.set_class(name, "name", true);
        ui.set_expand(name, true, false);
        ui.set_align(name, Align::Fill, Align::Center);
        ui.add(row, name);
        ui.add(card, row);
        (row, name)
    };
    let buttons = |ui: &mut Ui, row: Id, names: [&str; 3]| {
        names.map(|n| {
            let b = ui.button(n);
            ui.add(row, b);
            b
        })
    };
    let card = ui.column(0.0);
    ui.set_class(card, "card", true);
    ui.add(page, card);
    let (first, panel) = line(ui, card);
    let edges = Edge::ALL.map(|e| {
        let b = ui.empty_button(Press::Radio);
        let label = ui.text(name_of_edge(e));
        ui.add(b, label);
        ui.add(first, b);
        b
    });
    let (monitors, about) = line(ui, card);
    ui.set_text(about, "Monitor");
    let (second, whole) = line(ui, card);
    ui.set_text(whole, "Along the whole edge");
    let full = ui.switch(true);
    ui.set_label(full, "Along the whole edge");
    ui.add(second, full);
    let remove_panel = ui.button("Remove panel");
    ui.add(second, remove_panel);
    let (hiding, about) = line(ui, card);
    ui.set_text(about, "Hide until the pointer is at the edge");
    let hides = ui.switch(false);
    ui.set_label(hides, "Hide until the pointer is at the edge");
    ui.add(hiding, hides);
    let (third, part) = line(ui, card);
    let [earlier, later, remove_part] = buttons(ui, third, ["Earlier", "Later", "Remove"]);

    let end = ui.row(6.0);
    ui.add(page, end);
    let [add_panel, undo, reset] = buttons(ui, end, ["Add panel", "Undo", "Reset"]);
    let gap = ui.row(0.0);
    ui.set_expand(gap, true, false);
    ui.add(end, gap);
    let done = ui.button("Done");
    ui.set_class(done, "suggested", true);
    ui.add(end, done);
    let w = Widgets {
        about_panel: card,
        panel,
        edges,
        monitors,
        choices: vec![],
        full,
        hides,
        remove_panel,
        part,
        earlier,
        later,
        remove_part,
        add_panel,
        undo,
        reset,
        done,
    };
    (chips, w)
}

impl Desktop {
    pub fn open_editor(&mut self) -> Result<()> {
        if self.editor.is_some() {
            return Ok(());
        }
        self.close_launcher()?;
        let window = self.s.open("Edit panels", 1, 1)?;
        let (chips, w) = build(self.s.ui(window));
        let area = Area::default();
        let (spot, names) = (self.spot, vec![]);
        self.editor =
            Some(Editor { window, area, spot, names, chips, selected: (0, None), undo: vec![], drag: None, w });
        self.read_names();
        self.build_panels()?;
        self.show_editor()
    }

    pub fn close_editor(&mut self) -> Result<()> {
        self.stop_dragging()?;
        let Some(e) = self.editor.take() else { return Ok(()) };
        self.s.close(e.window)?;
        self.build_panels()
    }

    /// Ask what the monitors are called, which only the user has to know.
    pub fn read_names(&mut self) {
        let Some(e) = &mut self.editor else { return };
        // In a window on another desktop there is no such program.
        let list = self.s.call("screen", "monitors", map([])).map(|r| r.0).unwrap_or(Value::List(vec![]));
        let names = list.list().unwrap_or_default().iter().filter_map(|m| m.get("name")?.str());
        let names: Vec<&str> = names.collect();
        let name = |id: u32| names.iter().find(|n| id_of(n) == id).map(|n| n.to_string());
        e.names = self.monitors.all().iter().map(|m| name(m.id)).collect();
    }

    /// Make the editor match the panels, and keep it in the middle.
    pub fn show_editor(&mut self) -> Result<()> {
        let panels = self.s.settings().panels.clone();
        let Some(e) = &mut self.editor else { return Ok(()) };
        // What was selected may be gone.
        e.selected.0 = e.selected.0.min(panels.len().saturating_sub(1));
        let panel = panels.get(e.selected.0);
        let part = e.selected.1.and_then(|i| panel?.parts.get(i));
        if part.is_none() {
            e.selected.1 = None;
        }
        let ui = self.s.ui(e.window);
        ui.set_visible(e.w.about_panel, panel.is_some());
        if let Some(p) = panel {
            ui.set_text(e.w.panel, &format!("{} panel", name_of_edge(p.edge)));
            ui.set_on(e.w.edges[Edge::ALL.iter().position(|x| *x == p.edge).unwrap()], true);
            ui.set_on(e.w.full, p.full);
            ui.set_on(e.w.hides, p.hides);
        }
        // The one it is on is there even if it isn't connected.
        let mut choices = vec![On::All, On::Main];
        choices.extend(e.names.iter().flatten().cloned().map(On::Only));
        choices.extend(panel.map(|p| p.monitor.clone()).filter(|on| !choices.contains(on)));
        ui.set_visible(e.w.monitors, self.monitors.all().len() > 1 || choices.len() > 3);
        if !e.w.choices.iter().map(|c| &c.1).eq(&choices) {
            for (old, _) in e.w.choices.drain(..) {
                ui.remove(old);
            }
            for on in choices {
                let button = ui.empty_button(Press::Radio);
                let label = ui.text(match &on {
                    On::All => "All",
                    On::Main => "Main",
                    On::Only(name) => name,
                });
                ui.add(button, label);
                ui.add(e.w.monitors, button);
                e.w.choices.push((button, on));
            }
        }
        if let Some((button, _)) = e.w.choices.iter().find(|c| Some(&c.1) == panel.map(|p| &p.monitor)) {
            ui.set_on(*button, true);
        }
        let app = |id: &String| self.apps.iter().find(|a| a.id == *id).map(|a| a.name.as_str());
        let name = match part {
            Some(Part::App(id)) => app(id).unwrap_or(id),
            Some(part) => name_of(part),
            None => "Click a part to select it",
        };
        ui.set_text(e.w.part, name);
        let (at, count) = (e.selected.1.unwrap_or(0), panel.map_or(0, |p| p.parts.len()));
        ui.set_enabled(e.w.earlier, part.is_some() && at > 0);
        ui.set_enabled(e.w.later, part.is_some() && at + 1 < count);
        ui.set_enabled(e.w.remove_part, part.is_some());
        ui.set_enabled(e.w.add_panel, panels::has_room(&panels));
        ui.set_enabled(e.w.undo, !e.undo.is_empty());
        ui.set_enabled(e.w.reset, panels != panels::standard());
        let (_, (w, h)) = ui.wanted_size();
        let (w, h) = (w as i32, h as i32);
        let (Spot::Above(x, y) | Spot::Beside(_, Area { x, y, .. })) = e.spot;
        let room = self.clear[self.monitors.at(x, y)];
        let area = Area { x: room.x + (room.w - w) / 2, y: room.y + (room.h - h) / 2, w, h };
        if std::mem::replace(&mut e.area, area) != area {
            self.s.resize(e.window, w as u32, h as u32)?;
            self.s.place(
                e.window,
                Shell { level: Level::Overlay, x: area.x, y: area.y, keyboard: true, hides: 0, held: false },
            )?;
        }
        for p in &self.panels {
            let ui = self.s.ui(p.window);
            ui.set_class(ui.root(), "selected", e.selected == (p.which, None));
            for v in &p.views {
                ui.set_class(v.id, "selected", e.selected == (p.which, Some(v.at)));
            }
        }
        Ok(())
    }

    /// Use other panels from now on.
    fn set_panels(&mut self, new: Vec<Panel>) -> Result<()> {
        self.save_settings(|s| s.panels = new)?;
        self.show_editor()
    }

    fn change(&mut self, change: impl FnOnce(&mut Vec<Panel>)) -> Result<()> {
        let old = self.s.settings().panels.clone();
        let mut new = old.clone();
        change(&mut new);
        if new == old {
            return self.show_editor();
        }
        if let Some(e) = &mut self.editor {
            e.undo.push(old);
            if e.undo.len() > MAX_UNDO {
                e.undo.remove(0);
            }
        }
        self.set_panels(new)
    }

    fn select(&mut self, panel: usize, part: Option<usize>) {
        if let Some(e) = &mut self.editor {
            e.selected = (panel, part);
        }
    }

    pub fn editor_action(&mut self, action: Action) -> Result<()> {
        let Some(e) = &mut self.editor else { return Ok(()) };
        let (panel, part) = e.selected;
        let window = e.window;
        let origin = (e.area.x, e.area.y);
        let chip = |id: Id| e.chips.iter().find(|c| c.0 == id).map(|c| c.1.clone());
        match action {
            Action::Drag(id, x, y) => {
                let Some(part) = chip(id) else { return Ok(()) };
                self.drag(What::New(part), window, x as i32 + origin.0, y as i32 + origin.1)
            }
            Action::Drop(..) => self.drop_dragged(),
            Action::Toggled(id, on) if id == e.w.full => self.change(|all| {
                if let Some(p) = all.get_mut(panel) {
                    p.full = on;
                }
            }),
            Action::Toggled(id, on) if id == e.w.hides => self.change(|all| {
                if let Some(p) = all.get_mut(panel) {
                    p.hides = on;
                }
            }),
            Action::Toggled(id, _) if e.w.choices.iter().any(|c| c.0 == id) => {
                let on = e.w.choices.iter().find(|c| c.0 == id).map(|c| c.1.clone()).unwrap_or_default();
                self.change(|all| {
                    if let Some(p) = all.get_mut(panel) {
                        p.monitor = on;
                    }
                })
            }
            Action::Toggled(id, _) => {
                let Some(i) = e.w.edges.iter().position(|b| *b == id) else { return Ok(()) };
                self.change(|all| {
                    if let Some(p) = all.get_mut(panel) {
                        p.edge = Edge::ALL[i];
                    }
                })
            }
            Action::Clicked(id) if id == e.w.done => self.close_editor(),
            Action::Clicked(id) if id == e.w.undo => {
                let old = e.undo.pop();
                e.selected.1 = None;
                old.map_or(Ok(()), |old| self.set_panels(old))
            }
            Action::Clicked(id) if id == e.w.reset => {
                e.selected = (0, None);
                self.change(|all| *all = panels::standard())
            }
            Action::Clicked(id) if id == e.w.add_panel => {
                let used = |e: &Edge| self.panels.iter().any(|p| p.monitor == 0 && p.edge == *e);
                let edge = Edge::ALL.into_iter().find(|e| !used(e)).unwrap_or(Edge::Top);
                self.select(self.s.settings().panels.len(), None);
                self.change(|all| all.push(Panel { edge, monitor: On::Main, full: true, hides: false, parts: vec![] }))
            }
            Action::Clicked(id) if id == e.w.remove_panel => {
                e.selected.1 = None;
                self.change(|all| {
                    if panel < all.len() {
                        all.remove(panel);
                    }
                })
            }
            Action::Clicked(id) => {
                if let Some(new) = chip(id) {
                    let count = self.s.settings().panels.get(panel).map_or(0, |p| p.parts.len());
                    self.select(panel, Some(count));
                    return self.change(|all| {
                        if let Some(p) = all.get_mut(panel).filter(|p| p.has_room()) {
                            p.parts.push(new);
                        }
                    });
                }
                let Some(at) = part else { return Ok(()) };
                let to = match id {
                    _ if id == e.w.remove_part => {
                        e.selected.1 = None;
                        return self.change(|all| drop(all[panel].parts.remove(at)));
                    }
                    _ if id == e.w.earlier && at > 0 => at - 1,
                    _ if id == e.w.later => at + 1,
                    _ => return Ok(()),
                };
                self.select(panel, Some(to));
                self.change(|all| {
                    if to < all[panel].parts.len() {
                        all[panel].parts.swap(at, to);
                    }
                })
            }
            _ => Ok(()),
        }
    }

    /// Something was done to a panel while editing.
    pub fn edit_panel(&mut self, panel: usize, action: Action) -> Result<()> {
        let p = &self.panels[panel];
        let part = |id: Id| p.views.iter().find(|v| v.id == id).map(|v| v.at);
        match action {
            Action::Clicked(id) => {
                let (which, part) = (p.which, part(id));
                self.select(which, part);
                self.show_editor()
            }
            Action::Drag(id, x, y) => {
                let what = part(id).map_or(What::Panel(p.which), |at| What::Part(p.which, at));
                let (window, x, y) = (p.window, x as i32 + p.area.x, y as i32 + p.area.y);
                self.drag(what, window, x, y)
            }
            Action::Drop(..) => self.drop_dragged(),
            _ => Ok(()),
        }
    }

    /// Escape gives up what is being dragged, or else closes the editor.
    pub fn editor_key(&mut self, key: Key) -> Result<()> {
        match key {
            Key::Escape if self.editor.as_ref().is_some_and(|e| e.drag.is_some()) => self.stop_dragging(),
            Key::Escape => self.close_editor(),
            _ => Ok(()),
        }
    }

    // Dragging.

    /// The pointer holds this at a point of the screen.
    fn drag(&mut self, what: What, from: u32, x: i32, y: i32) -> Result<()> {
        let Some(e) = &self.editor else { return Ok(()) };
        if e.drag.is_none() {
            let ghost = self.s.open("Dragged", 1, 1)?;
            let ui = self.s.ui(ghost);
            ui.set_class(ui.root(), "ghost", true);
            let label = ui.text("");
            ui.add(ui.root(), label);
            let source = match what {
                What::Part(_, at) => {
                    let panel = self.panels.iter().find(|p| p.window == from);
                    panel.and_then(|p| p.views.iter().find(|v| v.at == at)).map(|v| v.id)
                }
                _ => None,
            };
            if let Some(id) = source {
                self.s.ui(from).set_class(id, "dragged", true);
            }
            let drag = Drag { what: what.clone(), ghost, label, marker: None, target: Target::None };
            self.editor.as_mut().unwrap().drag = Some(drag);
        }
        let target = match &what {
            What::Panel(p) => self.edge_at(*p, x, y),
            _ => self.place_at(x, y),
        };
        let panels = &self.s.settings().panels;
        let text = match (&what, target) {
            (What::Panel(p), Target::Edge(edge, monitor)) => {
                let on = self.moved_to(&panels[*p].monitor, monitor);
                match (on == panels[*p].monitor, edge == panels[*p].edge) {
                    (true, true) => "Panel".to_string(),
                    (true, false) => format!("Panel to the {}", edge.name()),
                    (false, _) => {
                        let name = self.name_of_monitor(monitor).map_or("", String::as_str);
                        format!("Panel to the {} of {name}", edge.name())
                    }
                }
            }
            (What::Part(p, at), Target::None | Target::Place(..)) => {
                let part = &panels[*p].parts[*at];
                let app = self.apps.iter().find(|a| matches!(part, Part::App(id) if *id == a.id));
                let name = app.map_or(name_of(part), |a| &a.name);
                if target == Target::None {
                    format!("Remove {name}")
                } else {
                    name.to_string()
                }
            }
            (What::New(part), Target::None | Target::Place(..)) => name_of(part).to_string(),
            (What::Panel(_), _) | (_, Target::Edge(..)) => String::new(),
        };
        self.mark(target)?;
        let Some(d) = self.editor.as_mut().and_then(|e| e.drag.as_mut()) else { return Ok(()) };
        d.target = target;
        let ui = self.s.ui(d.ghost);
        if ui.text_of(d.label) != text {
            ui.set_text(d.label, &text);
            let (_, (w, h)) = ui.wanted_size();
            self.s.resize(d.ghost, w as u32, h as u32)?;
        }
        let (w, h) = self.s.size(d.ghost);
        // Beside the pointer, on the side with room.
        let beside = |at: i32, size: u32, start: i32, end: i32| {
            if at + 14 + size as i32 <= end {
                at + 14
            } else {
                (at - 14 - size as i32).max(start)
            }
        };
        let on = Area::from(self.monitors.all()[self.monitors.at(x, y)].place());
        let (x, y) = (beside(x, w, on.x, on.right()), beside(y, h, on.y, on.bottom()));
        self.s.place(d.ghost, Shell { level: Level::Overlay, x, y, keyboard: false, hides: 0, held: false })
    }

    fn name_of_monitor(&self, monitor: usize) -> Option<&String> {
        self.editor.as_ref()?.names.get(monitor)?.as_ref()
    }

    /// Where a panel belongs after the user dropped it on this monitor.
    fn moved_to(&self, from: &On, monitor: usize) -> On {
        match (from, self.name_of_monitor(monitor)) {
            (On::All, _) | (_, None) => from.clone(),
            (On::Main, _) if monitor == 0 => On::Main,
            (_, Some(name)) => On::Only(name.clone()),
        }
    }

    /// The nearest edge, for this panel.
    fn edge_at(&self, panel: usize, x: i32, y: i32) -> Target {
        let mut monitor = self.monitors.at(x, y);
        let here = |p: &&crate::panels::Panel| p.which == panel;
        if self.name_of_monitor(monitor).is_none() && !self.panels.iter().filter(here).any(|p| p.monitor == monitor) {
            // It can't go there. Take the side that is next to it.
            monitor = self.panels.iter().find(here).map_or(0, |p| p.monitor);
        }
        let on = Area::from(self.monitors.all()[monitor].place());
        Target::Edge(Desktop::nearest_edge(on, x, y), monitor)
    }

    fn nearest_edge(on: Area, x: i32, y: i32) -> Edge {
        let Area { w, h, .. } = on;
        let (x, y) = ((x - on.x).clamp(0, w), (y - on.y).clamp(0, h));
        // Relative to the size, or a wide screen would hardly have sides.
        let far = |e: &Edge| match e {
            Edge::Top => y * w,
            Edge::Bottom => (h - y) * w,
            Edge::Left => x * h,
            Edge::Right => (w - x) * h,
        };
        Edge::ALL.into_iter().min_by_key(far).unwrap()
    }

    fn place_at(&mut self, x: i32, y: i32) -> Target {
        let near = |around| self.panels.iter().position(|p| p.area.has(x, y, around));
        let Some(panel) = near(0).or_else(|| near(NEAR)) else { return Target::None };
        let vertical = self.panels[panel].edge.is_vertical();
        let views: Vec<(usize, Id)> = self.panels[panel].views.iter().map(|v| (v.at, v.id)).collect();
        for (at, id) in &views {
            let a = self.area_of(panel, *id);
            if if vertical { y < a.y + a.h / 2 } else { x < a.x + a.w / 2 } {
                return Target::Place(panel, *at);
            }
        }
        Target::Place(panel, self.s.settings().panels[self.panels[panel].which].parts.len())
    }

    /// Show where it would go.
    fn mark(&mut self, target: Target) -> Result<()> {
        let Some(d) = self.editor.as_mut().and_then(|e| e.drag.as_mut()).filter(|d| d.target != target) else {
            return Ok(());
        };
        if let Some((panel, marker)) = d.marker.take() {
            self.s.ui(self.panels[panel].window).remove(marker);
        }
        if let Target::Place(panel, at) = target {
            let p = &self.panels[panel];
            let ui = self.s.ui(p.window);
            let marker = ui.row(0.0);
            ui.set_class(marker, "marker", true);
            let before = p.views.iter().position(|v| v.at >= at).unwrap_or(p.views.len());
            ui.add_at(p.bar, marker, before);
            d.marker = Some((panel, marker));
        }
        // It takes a little room itself.
        self.arrange()
    }

    /// Forget what is being dragged.
    pub fn stop_dragging(&mut self) -> Result<()> {
        self.mark(Target::None)?;
        let Some(e) = &mut self.editor else { return Ok(()) };
        let Some(d) = e.drag.take() else { return Ok(()) };
        self.s.ui(e.window).stop_drag();
        self.s.close(d.ghost)?;
        for p in &self.panels {
            let ui = self.s.ui(p.window);
            ui.stop_drag();
            for v in &p.views {
                ui.set_class(v.id, "dragged", false);
            }
        }
        Ok(())
    }

    fn drop_dragged(&mut self) -> Result<()> {
        let Some(d) = self.editor.as_ref().and_then(|e| e.drag.as_ref()) else { return Ok(()) };
        let (what, mut target) = (d.what.clone(), d.target);
        // From here on, this is about the settings.
        if let Target::Place(panel, _) = &mut target {
            *panel = self.panels[*panel].which;
        }
        self.stop_dragging()?;
        match (what, target) {
            (What::Panel(p), Target::Edge(edge, monitor)) => {
                self.select(p, None);
                let on = self.moved_to(&self.s.settings().panels[p].monitor, monitor);
                self.change(|all| (all[p].edge, all[p].monitor) = (edge, on))
            }
            (What::New(part), Target::Place(p, at)) => {
                self.select(p, Some(at));
                self.change(|all| {
                    if all[p].has_room() {
                        all[p].parts.insert(at, part);
                    }
                })
            }
            (What::Part(p, at), Target::None) => {
                self.select(p, None);
                self.change(|all| drop(all[p].parts.remove(at)))
            }
            (What::Part(from, at), Target::Place(p, mut to)) => {
                if from == p && at < to {
                    to -= 1;
                } else if from != p && !self.s.settings().panels[p].has_room() {
                    return Ok(());
                }
                self.select(p, Some(to));
                self.change(|all| {
                    let part = all[from].parts.remove(at);
                    all[p].parts.insert(to, part);
                })
            }
            _ => Ok(()),
        }
    }
}
