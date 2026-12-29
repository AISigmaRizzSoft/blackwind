// SPDX-License-Identifier: MIT
//! Changing the panels and the quick settings with the mouse. Every change is used and saved at once,
//! and can be undone until the editor is closed.
use crate::panels::{Area, Spot};
use crate::widgets::{name_of, Host};
use crate::{widgets_in, Desktop, GAP};
use bw_app::monitors::id_of;
use bw_app::panels::{self, Edge, On, Panel, MAX_WIDGETS};
use bw_app::widgets::{self, Kind, Widget};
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
    chips: Vec<(Id, Kind)>,
    /// The panel or the quick settings, and maybe one of the widgets there, by their places in the settings.
    selected: (Host, Option<usize>),
    undo: Vec<Layout>,
    drag: Option<Drag>,
    w: Widgets,
}

/// What can be changed here.
#[derive(Clone, PartialEq)]
struct Layout {
    panels: Vec<Panel>,
    hub: Vec<Widget>,
}

struct Widgets {
    /// Everything about what is selected.
    card: Id,
    /// About a panel, and about a widget
    panel_rows: [Id; 4],
    widget_rows: [Id; 2],
    panel: Id,
    edges: [Id; 4],
    /// Which monitors it is on, with a button for each choice.
    monitors: Id,
    choices: Vec<(Id, On)>,
    full: Id,
    hides: Id,
    remove_panel: Id,
    widget: Id,
    /// How it can look, or None to go by the room.
    looks: Vec<(Id, Option<u8>)>,
    earlier: Id,
    later: Id,
    remove_widget: Id,
    add_panel: Id,
    undo: Id,
    reset: Id,
    done: Id,
}

#[derive(Clone)]
enum What {
    New(Kind),
    /// A widget, by its place in the settings
    Widget(Host, usize),
    Panel(usize),
}

struct Drag {
    what: What,
    /// Follows the pointer and says what it is.
    ghost: u32,
    label: Id,
    /// Shows on a panel where it would go. In the quick settings, the widget there shows that.
    marker: Option<(usize, Id)>,
    target: Target,
}

#[derive(Clone, Copy, PartialEq)]
enum Target {
    None,
    /// Before this widget. The panel is the one at this place on the screen.
    Place(Host, usize),
    /// Of the monitor with this number.
    Edge(Edge, usize),
}

fn name_of_edge(edge: Edge) -> &'static str {
    match edge {
        Edge::Top => "Top",
        Edge::Bottom => "Bottom",
        Edge::Left => "Left",
        Edge::Right => "Right",
    }
}

fn build(ui: &mut Ui) -> (Vec<(Id, Kind)>, Widgets) {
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
    let title = ui.text("Edit widgets");
    ui.set_class(title, "title", true);
    ui.add(page, title);
    for line in [
        "Drag these onto a panel, or off it to remove them.",
        "Click one to change it, or drag a whole panel to move it.",
    ] {
        let line = dim(ui, line);
        ui.add(page, line);
    }
    let mut chips = vec![];
    let all = ui.flow(6.0);
    ui.set_class(all, "chips", true);
    for (_, kind) in Kind::PLAIN {
        let chip = ui.button(name_of(&kind));
        ui.set_draggable(chip, true);
        ui.add(all, chip);
        chips.push((chip, kind));
    }
    ui.add(page, all);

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
    let (third, widget) = line(ui, card);
    let (looks, about) = line(ui, card);
    ui.set_text(about, "Looks like");
    let [earlier, later, remove_widget] = buttons(ui, third, ["Earlier", "Later", "Remove"]);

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
        card,
        panel_rows: [first, monitors, second, hiding],
        widget_rows: [third, looks],
        panel,
        edges,
        monitors,
        choices: vec![],
        full,
        hides,
        remove_panel,
        widget,
        looks: vec![],
        earlier,
        later,
        remove_widget,
        add_panel,
        undo,
        reset,
        done,
    };
    (chips, w)
}

impl Layout {
    fn standard() -> Layout {
        Layout { panels: panels::standard(), hub: widgets::standard_hub() }
    }

    /// The widgets of a panel that is there, or those in the quick settings.
    fn of(&mut self, host: Host) -> &mut Vec<Widget> {
        match host {
            Host::Panel(i) => &mut self.panels[i].widgets,
            Host::Hub => &mut self.hub,
        }
    }
}

impl Desktop {
    /// With this selected
    pub fn open_editor(&mut self, place: Host) -> Result<()> {
        if self.editor.is_some() {
            self.select(place, None);
            return self.show_editor();
        }
        self.close_hub()?;
        self.close_launcher()?;
        let window = self.s.open("Edit widgets", 1, 1)?;
        let (chips, w) = build(self.s.ui(window));
        let area = Area::default();
        let (spot, names) = (self.spot, vec![]);
        self.editor =
            Some(Editor { window, area, spot, names, chips, selected: (place, None), undo: vec![], drag: None, w });
        self.read_names();
        self.build_panels()?;
        self.show_editor()
    }

    pub fn close_editor(&mut self) -> Result<()> {
        self.stop_dragging()?;
        let Some(e) = self.editor.take() else { return Ok(()) };
        self.s.close(e.window)?;
        self.close_hub()?;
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
        let mut settings = self.s.settings().clone();
        let layout = Layout { panels: settings.panels.clone(), hub: settings.hub.clone() };
        let panels = &layout.panels;
        let Some(e) = &mut self.editor else { return Ok(()) };
        // What was selected may be gone.
        if let Host::Panel(i) = &mut e.selected.0 {
            *i = (*i).min(panels.len().saturating_sub(1));
        }
        let there = widgets_in(&mut settings, e.selected.0).cloned().unwrap_or_default();
        let widget = e.selected.1.and_then(|i| there.get(i));
        if widget.is_none() {
            e.selected.1 = None;
        }
        // The quick settings are open while they or their button are selected.
        let shows_hub = e.selected.0 == Host::Hub || widget.is_some_and(|w| w.kind == Kind::Hub);
        if shows_hub != self.hub.is_some() {
            if !shows_hub {
                self.close_hub()?;
            } else {
                self.open_hub(None)?;
            }
        }
        let Some(e) = &mut self.editor else { return Ok(()) };
        let panel = match e.selected.0 {
            Host::Panel(i) => panels.get(i),
            Host::Hub => None,
        };
        let ui = self.s.ui(e.window);
        let about_panel = panel.is_some() && widget.is_none();
        ui.set_visible(e.w.card, about_panel || widget.is_some());
        e.w.panel_rows.iter().for_each(|row| ui.set_visible(*row, about_panel));
        e.w.widget_rows.iter().for_each(|row| ui.set_visible(*row, widget.is_some()));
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
        ui.set_visible(e.w.monitors, about_panel && (self.monitors.all().len() > 1 || choices.len() > 3));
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
        if let Some(w) = widget {
            let app = self.apps.iter().find(|a| matches!(&w.kind, Kind::App(id) if *id == a.id));
            ui.set_text(e.w.widget, app.map_or(name_of(&w.kind), |a| &a.name));
            for (old, _) in e.w.looks.drain(..) {
                ui.remove(old);
            }
            let variants = w.kind.variants();
            ui.set_visible(e.w.widget_rows[1], !variants.is_empty());
            let names = variants.iter().zip(0..).map(|((_, name), i)| (*name, Some(i)));
            for (name, variant) in std::iter::once(("Automatic", None)).chain(names) {
                let button = ui.empty_button(Press::Radio);
                let label = ui.text(name);
                ui.add(button, label);
                ui.add(e.w.widget_rows[1], button);
                ui.set_on(button, variant == w.variant);
                e.w.looks.push((button, variant));
            }
        }
        let at = e.selected.1.unwrap_or(0);
        ui.set_enabled(e.w.earlier, at > 0);
        ui.set_enabled(e.w.later, at + 1 < there.len());
        ui.set_enabled(e.w.add_panel, panels::has_room(panels));
        ui.set_enabled(e.w.undo, !e.undo.is_empty());
        ui.set_enabled(e.w.reset, layout != Layout::standard());
        let (_, (w, h)) = ui.wanted_size();
        let (w, h) = (w as i32, h as i32);
        let (Spot::Above(x, y) | Spot::Beside(_, Area { x, y, .. })) = e.spot;
        let room = self.clear[self.monitors.at(x, y)];
        let mut area = Area { x: room.x + (room.w - w) / 2, y: room.y + (room.h - h) / 2, w, h };
        // Beside the quick settings, as far as there is room.
        if let Some(hub) = self
            .hub
            .as_ref()
            .map(|h| h.area)
            .filter(|h| h.x < area.right() && area.x < h.right() && h.y < area.bottom())
        {
            let (left, right) = (hub.x - GAP - w, hub.right() + GAP);
            area.x = if hub.x - room.x > room.right() - hub.right() {
                left.max(room.x)
            } else {
                right.min(room.right() - w)
            };
        }
        if std::mem::replace(&mut e.area, area) != area {
            self.s.resize(e.window, w as u32, h as u32)?;
            self.s.place(
                e.window,
                Shell { level: Level::Overlay, x: area.x, y: area.y, keyboard: true, hides: 0, held: false },
            )?;
        }
        let selected = e.selected;
        for (host, window, views) in self.hosts() {
            let ui = self.s.ui(window);
            ui.set_class(ui.root(), "selected", selected == (host, None));
            for (at, id) in views {
                ui.set_class(id, "selected", selected == (host, Some(at)));
            }
        }
        Ok(())
    }

    /// The panels and the quick settings, by their places in the settings, with their windows, and the places
    /// and ids of their widgets
    #[allow(clippy::type_complexity)]
    fn hosts(&self) -> Vec<(Host, u32, Vec<(usize, Id)>)> {
        let panels = self.panels.iter().map(|p| (Host::Panel(p.which), p.window, &p.views));
        let all = panels.chain(self.hub.iter().map(|h| (Host::Hub, h.window, &h.views)));
        all.map(|(host, window, views)| (host, window, views.iter().map(|v| (v.at, v.id)).collect())).collect()
    }

    /// Have them like this from now on.
    fn use_layout(&mut self, new: Layout) -> Result<()> {
        self.save_settings(|s| (s.panels, s.hub) = (new.panels, new.hub))?;
        self.show_editor()
    }

    fn change_panels(&mut self, change: impl FnOnce(&mut Vec<Panel>)) -> Result<()> {
        self.change(|all| change(&mut all.panels))
    }

    fn change(&mut self, change: impl FnOnce(&mut Layout)) -> Result<()> {
        let s = self.s.settings();
        let old = Layout { panels: s.panels.clone(), hub: s.hub.clone() };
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
        self.use_layout(new)
    }

    fn select(&mut self, place: Host, widget: Option<usize>) {
        if let Some(e) = &mut self.editor {
            e.selected = (place, widget);
        }
    }

    pub fn editor_action(&mut self, action: Action) -> Result<()> {
        let Some(e) = &mut self.editor else { return Ok(()) };
        let (host, widget) = e.selected;
        let panel = if let Host::Panel(i) = host { i } else { 0 };
        let window = e.window;
        let origin = (e.area.x, e.area.y);
        let chip = |id: Id| e.chips.iter().find(|c| c.0 == id).map(|c| c.1.clone());
        match action {
            Action::Drag(id, x, y) => {
                let Some(kind) = chip(id) else { return Ok(()) };
                self.drag(What::New(kind), window, x as i32 + origin.0, y as i32 + origin.1)
            }
            Action::Drop(..) => self.drop_dragged(),
            Action::Toggled(id, on) if id == e.w.full => self.change_panels(|all| {
                if let Some(p) = all.get_mut(panel) {
                    p.full = on;
                }
            }),
            Action::Toggled(id, on) if id == e.w.hides => self.change_panels(|all| {
                if let Some(p) = all.get_mut(panel) {
                    p.hides = on;
                }
            }),
            Action::Toggled(id, _) if e.w.choices.iter().any(|c| c.0 == id) => {
                let on = e.w.choices.iter().find(|c| c.0 == id).map(|c| c.1.clone()).unwrap_or_default();
                self.change_panels(|all| {
                    if let Some(p) = all.get_mut(panel) {
                        p.monitor = on;
                    }
                })
            }
            Action::Toggled(id, _) if e.w.looks.iter().any(|l| l.0 == id) => {
                let variant = e.w.looks.iter().find(|l| l.0 == id).and_then(|l| l.1);
                self.change(|all| {
                    if let Some(w) = widget.and_then(|at| all.of(host).get_mut(at)) {
                        w.variant = variant;
                    }
                })
            }
            Action::Toggled(id, _) => {
                let Some(i) = e.w.edges.iter().position(|b| *b == id) else { return Ok(()) };
                self.change_panels(|all| {
                    if let Some(p) = all.get_mut(panel) {
                        p.edge = Edge::ALL[i];
                    }
                })
            }
            Action::Clicked(id) if id == e.w.done => self.close_editor(),
            Action::Clicked(id) if id == e.w.undo => {
                let old = e.undo.pop();
                e.selected.1 = None;
                old.map_or(Ok(()), |old| self.use_layout(old))
            }
            Action::Clicked(id) if id == e.w.reset => {
                e.selected.1 = None;
                self.change(|all| *all = Layout::standard())
            }
            Action::Clicked(id) if id == e.w.add_panel => {
                let used = |e: &Edge| self.panels.iter().any(|p| p.monitor == 0 && p.edge == *e);
                let edge = Edge::ALL.into_iter().find(|e| !used(e)).unwrap_or(Edge::Top);
                self.select(Host::Panel(self.s.settings().panels.len()), None);
                let new = Panel { edge, monitor: On::Main, full: true, hides: false, widgets: vec![] };
                self.change_panels(|all| all.push(new))
            }
            Action::Clicked(id) if id == e.w.remove_panel => {
                e.selected.1 = None;
                self.change_panels(|all| {
                    if panel < all.len() {
                        all.remove(panel);
                    }
                })
            }
            Action::Clicked(id) => {
                if let Some(kind) = chip(id) {
                    let count = self.hosts().iter().find(|h| h.0 == host).map_or(0, |_| {
                        let s = self.s.settings();
                        if host == Host::Hub {
                            s.hub.len()
                        } else {
                            s.panels[panel].widgets.len()
                        }
                    });
                    if host == Host::Hub && !kind.fits_hub() {
                        return Ok(());
                    }
                    self.select(host, Some(count));
                    return self.change(|all| {
                        if count < MAX_WIDGETS && panel < all.panels.len() {
                            all.of(host).push(kind.into());
                        }
                    });
                }
                let Some(at) = widget else { return Ok(()) };
                let to = match id {
                    _ if id == e.w.remove_widget => {
                        e.selected.1 = None;
                        return self.change(|all| drop(all.of(host).remove(at)));
                    }
                    _ if id == e.w.earlier && at > 0 => at - 1,
                    _ if id == e.w.later => at + 1,
                    _ => return Ok(()),
                };
                self.select(host, Some(to));
                self.change(|all| {
                    if to < all.of(host).len() {
                        all.of(host).swap(at, to);
                    }
                })
            }
            _ => Ok(()),
        }
    }

    /// Something was done to a panel or the quick settings while editing.
    pub fn edit_widgets(&mut self, host: Host, action: Action) -> Result<()> {
        let widget = |id: Id| self.views(host).iter().find(|v| v.id == id).map(|v| v.at);
        let (place, window, area) = match (host, &self.hub) {
            (Host::Panel(i), _) => (Host::Panel(self.panels[i].which), self.panels[i].window, self.panels[i].area),
            (Host::Hub, Some(h)) => (host, h.window, h.area),
            (Host::Hub, None) => return Ok(()),
        };
        match action {
            Action::Clicked(id) => {
                let widget = widget(id);
                self.select(place, widget);
                self.show_editor()
            }
            Action::Drag(id, x, y) => {
                let what = match (widget(id), place) {
                    (Some(at), _) => What::Widget(place, at),
                    (None, Host::Panel(i)) => What::Panel(i),
                    (None, Host::Hub) => return Ok(()),
                };
                self.drag(what, window, x as i32 + area.x, y as i32 + area.y)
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
                What::Widget(_, at) => {
                    let host = self.hosts().into_iter().find(|h| h.1 == from);
                    host.and_then(|h| h.2.into_iter().find(|v| v.0 == at)).map(|v| v.1)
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
            What::New(kind) => self.place_at(kind, x, y),
            What::Widget(host, at) => {
                let kind = widgets_in(&mut self.s.settings().clone(), *host).map(|all| all[*at].kind.clone());
                kind.map_or(Target::None, |kind| self.place_at(&kind, x, y))
            }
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
            (What::Widget(host, at), Target::None | Target::Place(..)) => {
                let mut settings = self.s.settings().clone();
                let kind = widgets_in(&mut settings, *host).map_or(Kind::Space, |all| all[*at].kind.clone());
                let app = self.apps.iter().find(|a| matches!(&kind, Kind::App(id) if *id == a.id));
                let name = app.map_or(name_of(&kind), |a| &a.name);
                if target == Target::None {
                    format!("Remove {name}")
                } else {
                    name.to_string()
                }
            }
            (What::New(kind), Target::None | Target::Place(..)) => name_of(kind).to_string(),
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

    /// Where a widget would go in the quick settings. They are in rows.
    fn place_in_hub(&mut self, x: i32, y: i32) -> Target {
        let views: Vec<(usize, Id)> = self.views(Host::Hub).iter().map(|v| (v.at, v.id)).collect();
        for (at, id) in views {
            let a = self.area_of(Host::Hub, id);
            let wide = a.w > self.hub.as_ref().map_or(0, |h| h.area.w) / 2;
            let first = if wide { y < a.y + a.h / 2 } else { x < a.x + a.w / 2 && y < a.bottom() };
            if y < a.y || first {
                return Target::Place(Host::Hub, at);
            }
        }
        Target::Place(Host::Hub, self.s.settings().hub.len())
    }

    fn place_at(&mut self, kind: &Kind, x: i32, y: i32) -> Target {
        if self.hub.as_ref().is_some_and(|h| h.area.has(x, y, 0)) {
            return if kind.fits_hub() { self.place_in_hub(x, y) } else { Target::None };
        }
        let near = |around| self.panels.iter().position(|p| p.area.has(x, y, around));
        let Some(panel) = near(0).or_else(|| near(NEAR)) else { return Target::None };
        let vertical = self.panels[panel].edge.is_vertical();
        let views: Vec<(usize, Id)> = self.panels[panel].views.iter().map(|v| (v.at, v.id)).collect();
        for (at, id) in &views {
            let a = self.area_of(Host::Panel(panel), *id);
            if if vertical { y < a.y + a.h / 2 } else { x < a.x + a.w / 2 } {
                return Target::Place(Host::Panel(panel), *at);
            }
        }
        let count = self.s.settings().panels[self.panels[panel].which].widgets.len();
        Target::Place(Host::Panel(panel), count)
    }

    /// Show where it would go.
    fn mark(&mut self, target: Target) -> Result<()> {
        let Some(d) = self.editor.as_mut().and_then(|e| e.drag.as_mut()).filter(|d| d.target != target) else {
            return Ok(());
        };
        if let Some((panel, marker)) = d.marker.take() {
            self.s.ui(self.panels[panel].window).remove(marker);
        }
        if let Some(h) = &self.hub {
            let ui = self.s.ui(h.window);
            let last = h.views.last().map(|v| v.id);
            for v in &h.views {
                ui.set_class(v.id, "before", target == Target::Place(Host::Hub, v.at));
                let after = matches!(target, Target::Place(Host::Hub, at) if at > v.at && last == Some(v.id));
                ui.set_class(v.id, "after", after);
            }
        }
        if let Target::Place(Host::Panel(panel), at) = target {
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
        for (_, window, views) in self.hosts() {
            let ui = self.s.ui(window);
            ui.stop_drag();
            for (_, id) in views {
                ui.set_class(id, "dragged", false);
            }
        }
        Ok(())
    }

    fn drop_dragged(&mut self) -> Result<()> {
        let Some(d) = self.editor.as_ref().and_then(|e| e.drag.as_ref()) else { return Ok(()) };
        let (what, mut target) = (d.what.clone(), d.target);
        // From here on, this is about the settings.
        if let Target::Place(Host::Panel(panel), _) = &mut target {
            *panel = self.panels[*panel].which;
        }
        self.stop_dragging()?;
        match (what, target) {
            (What::Panel(p), Target::Edge(edge, monitor)) => {
                self.select(Host::Panel(p), None);
                let on = self.moved_to(&self.s.settings().panels[p].monitor, monitor);
                self.change_panels(|all| (all[p].edge, all[p].monitor) = (edge, on))
            }
            (What::New(kind), Target::Place(host, at)) => {
                self.select(host, Some(at));
                self.change(|all| {
                    if all.of(host).len() < MAX_WIDGETS {
                        all.of(host).insert(at, kind.into());
                    }
                })
            }
            (What::Widget(host, at), Target::None) => {
                self.select(host, None);
                self.change(|all| drop(all.of(host).remove(at)))
            }
            (What::Widget(from, at), Target::Place(host, mut to)) => {
                let mut settings = self.s.settings().clone();
                let full = widgets_in(&mut settings, host).is_none_or(|all| all.len() >= MAX_WIDGETS);
                if from == host && at < to {
                    to -= 1;
                } else if from != host && full {
                    return Ok(());
                }
                self.select(host, Some(to));
                self.change(|all| {
                    let widget = all.of(from).remove(at);
                    all.of(host).insert(to, widget);
                })
            }
            _ => Ok(()),
        }
    }
}
