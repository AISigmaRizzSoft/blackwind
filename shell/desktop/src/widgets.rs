// SPDX-License-Identifier: MIT
//! What widgets look like and do, wherever they are.
use crate::icons::Picture;
use crate::panels::{Area, Spot};
use crate::tray::Icon;
use crate::{map, soft, Desktop, Do, Entry};
use bw_app::sound::{Device, Slider};
use bw_app::symbols::Symbol;
use bw_app::widgets::{Kind, Widget};
use bw_app::{Action, Align, Id, Press, Ui};
use std::io::Result;
use std::rc::Rc;

/// How large symbols are on panels and in the quick settings.
const SMALL: f32 = 18.0;
const LARGE: f32 = 22.0;

/// What holds widgets: a panel or a place on the desktop, by its number in a list, or the quick settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Host {
    Panel(usize),
    Hub,
    /// Has only one.
    Desktop(usize),
}

/// How much room there is.
#[derive(Clone, Copy, PartialEq)]
pub enum Room {
    /// On a panel that is as long as the edge, or only as it has to be.
    Row {
        full: bool,
    },
    Column {
        full: bool,
    },
    /// Three small ones next to each other, or a wide one.
    Hub,
    /// As much as it wants.
    Desktop,
}

impl Room {
    /// Symbols are large there, and names go below them.
    fn is_large(self) -> bool {
        matches!(self, Room::Hub | Room::Desktop)
    }
}

/// The button of a window.
pub struct Task {
    pub window: u32,
    pub button: Id,
    /// What is on the button: the icon and the title.
    pub inside: Id,
    pub icon: Id,
    pub label: Id,
    /// What the icon shows.
    pub picture: Picture,
}

/// What is in a widget and changes.
pub enum Inside {
    Plain,
    Windows(Vec<Task>),
    /// A button for each.
    Workspaces(Vec<Id>),
    /// Buttons, and which icons they have.
    Tray(Vec<(Id, Icon)>),
    /// The time, and the date below it
    Clock(Id, Option<Id>),
    Audio(Slider),
}

/// A widget, as it is on screen.
pub struct View {
    /// Its place in the settings. Some there can't be shown, like an app that
    /// isn't installed.
    pub at: usize,
    pub widget: Widget,
    pub id: Id,
    /// The variant that it has here.
    pub look: &'static str,
    pub inside: Inside,
}

/// The variant that it has here.
fn look(widget: &Widget, room: Room) -> &'static str {
    let by_room = match (&widget.kind, room) {
        (Kind::Clock, Room::Row { .. }) => "date",
        (Kind::Clock, Room::Column { .. }) => "time",
        (Kind::Clock, _) => "large",
        (Kind::Audio, Room::Hub | Room::Desktop) => "speaker",
        (Kind::Audio, _) => "both",
        (_, Room::Hub | Room::Desktop) => "name",
        _ => "icon",
    };
    widget.variant_name().unwrap_or(by_room)
}

/// Whether it takes a whole row of the quick settings.
fn is_wide(widget: &Widget) -> bool {
    match widget.kind {
        Kind::Tray | Kind::Workspaces | Kind::Windows => true,
        Kind::Clock => look(widget, Room::Hub) != "time",
        Kind::Audio => look(widget, Room::Hub) != "both",
        _ => false,
    }
}

/// For those that are a button.
fn button_for(kind: &Kind) -> (Symbol, &'static str) {
    match kind {
        Kind::Session => (Symbol::More, "Session menu"),
        Kind::Hub => (Symbol::Sliders, "Quick settings"),
        Kind::Tiling => (Symbol::Tiles, "Tiling"),
        Kind::Dark => (Symbol::Moon, "Dark"),
        Kind::Screenshot => (Symbol::Camera, "Screenshot"),
        Kind::History => (Symbol::Clipboard, "Copied before"),
        Kind::Settings => (Symbol::Gear, "Settings"),
        Kind::Edit => (Symbol::Pencil, "Edit"),
        Kind::Lock => (Symbol::Lock, "Lock"),
        Kind::Restart => (Symbol::Restart, "Restart"),
        _ => (Symbol::Leave, "Log out"),
    }
}

/// What the editor calls it.
pub fn name_of(kind: &Kind) -> &str {
    match kind {
        Kind::Launcher => "Apps button",
        Kind::Windows => "Window list",
        Kind::Clock => "Clock",
        Kind::Space => "Space",
        Kind::Tray => "Tray",
        Kind::Workspaces => "Workspaces",
        Kind::Audio => "Audio",
        Kind::Password => "Password",
        Kind::App(id) => id,
        button => button_for(button).1,
    }
}

/// A button with a symbol, and maybe its name.
fn symbol_button(ui: &mut Ui, symbol: Symbol, name: &str, look: &str, room: Room) -> Id {
    let button = ui.empty_button(Press::Click);
    ui.set_label(button, name);
    let inside = if room.is_large() { ui.column(6.0) } else { ui.row(7.0) };
    ui.set_expand(inside, true, false);
    ui.set_align(inside, Align::Center, Align::Center);
    let icon = symbol.show(ui, if room.is_large() { LARGE } else { SMALL });
    ui.add(inside, icon);
    if look == "name" {
        let label = ui.short_text(name);
        ui.set_align(label, Align::Center, Align::Center);
        ui.add(inside, label);
    }
    ui.add(button, inside);
    button
}

/// All that show something, with their window, their monitor, and whether they are in a column.
macro_rules! views {
    ($desktop:expr) => {{
        let panels = $desktop.panels.iter_mut();
        let panels = panels.map(|p| (p.window, p.monitor, p.edge.is_vertical(), &mut p.views));
        let loose = $desktop.loose.iter_mut().map(|l| (l.window, l.monitor, false, &mut l.views));
        panels.chain($desktop.hub.iter_mut().map(|h| (h.window, h.monitor, false, &mut h.views))).chain(loose)
    }};
}
pub(crate) use views;

impl Desktop {
    /// Make a widget and add it to a bar in this window. None if there is nothing to show.
    pub fn view(&mut self, window: u32, bar: Id, at: usize, widget: Widget, room: Room) -> Option<View> {
        let editing = self.editor.is_some();
        let ui = self.s.ui(window);
        let vertical = matches!(room, Room::Column { .. });
        let line = |ui: &mut Ui, gap| if vertical { ui.column(gap) } else { ui.row(gap) };
        // Takes what is left.
        let grow = (room == Room::Row { full: true }, room == Room::Column { full: true });
        let look = look(&widget, room);
        let mut inside = Inside::Plain;
        let id = match &widget.kind {
            Kind::Launcher => {
                let start = ui.button("Apps");
                ui.set_class(start, "start", true);
                start
            }
            Kind::Windows => {
                let row = line(ui, 4.0);
                ui.set_class(row, "windows", true);
                ui.set_expand(row, grow.0, grow.1);
                inside = Inside::Windows(vec![]);
                row
            }
            Kind::Clock => {
                let time = ui.text("");
                let mut date = None;
                let clock = if look == "large" {
                    let both = ui.column(0.0);
                    ui.set_class(both, "large", true);
                    let day = *date.insert(ui.text(""));
                    ui.set_class(time, "time", true);
                    ui.set_class(day, "dim", true);
                    for text in [time, day] {
                        ui.set_align(text, Align::Center, Align::Center);
                        ui.add(both, text);
                    }
                    both
                } else {
                    time
                };
                ui.set_class(clock, "clock", true);
                let across = if vertical { (Align::Center, Align::Fill) } else { (Align::Fill, Align::Center) };
                let across = if room.is_large() { (Align::Center, Align::Center) } else { across };
                ui.set_align(clock, across.0, across.1);
                inside = Inside::Clock(time, date);
                clock
            }
            Kind::Space => {
                let space = ui.row(0.0);
                ui.set_class(space, "space", true);
                ui.set_expand(space, grow.0, grow.1);
                space
            }
            Kind::Tray => {
                let row = line(ui, 2.0);
                ui.set_class(row, "tray", true);
                inside = Inside::Tray(vec![]);
                row
            }
            Kind::Workspaces => {
                let row = line(ui, 2.0);
                ui.set_class(row, "workspaces", true);
                inside = Inside::Workspaces(vec![]);
                row
            }
            Kind::Audio if look == "both" => {
                symbol_button(ui, Symbol::Speaker, "Sound", if room.is_large() { "name" } else { "icon" }, room)
            }
            Kind::Audio => {
                let device = if look == "speaker" { Device::Speaker } else { Device::Microphone };
                if vertical {
                    // A slider that lies down would be too wide, so it is in a popup.
                    symbol_button(ui, device.symbol(false), device.name(), "icon", room)
                } else {
                    let (row, slider) = Slider::new(ui, device, room.is_large());
                    inside = Inside::Audio(slider);
                    row
                }
            }
            Kind::App(id) => {
                let app = self.apps.iter().find(|a| a.id == *id);
                if app.is_none() && !editing {
                    return None;
                }
                let (name, icon) = app.map_or((id.as_str(), ""), |a| (&a.name, &a.icon));
                let button = ui.empty_button(Press::Click);
                ui.set_class(button, "app", true);
                ui.set_label(button, name);
                let icon = self.icons.widget(ui, name, icon, 20);
                ui.set_expand(icon, true, false);
                if room.is_large() {
                    let both = ui.column(6.0);
                    ui.set_expand(both, true, false);
                    ui.set_align(both, Align::Center, Align::Center);
                    let label = ui.short_text(name);
                    ui.set_align(label, Align::Center, Align::Center);
                    ui.add(both, icon);
                    ui.add(both, label);
                    ui.add(button, both);
                } else {
                    ui.add(button, icon);
                }
                button
            }
            kind => {
                let (symbol, name) = button_for(kind);
                symbol_button(ui, symbol, name, look, room)
            }
        };
        if room.is_large() {
            ui.set_class(id, if is_wide(&widget) { "wide" } else { "small" }, true);
        }
        ui.set_class(id, "part", true);
        ui.set_draggable(id, editing);
        ui.add(bar, id);
        Some(View { at, widget, id, look, inside })
    }

    pub fn views(&self, host: Host) -> &[View] {
        match host {
            Host::Panel(i) => &self.panels[i].views,
            Host::Hub => self.hub.as_ref().map_or(&[], |h| &h.views),
            Host::Desktop(i) => &self.loose[i].views,
        }
    }

    /// The same one by its place in the settings.
    pub fn in_settings(&self, host: Host) -> Host {
        match host {
            Host::Panel(i) => Host::Panel(self.panels[i].which),
            Host::Hub => Host::Hub,
            Host::Desktop(i) => Host::Desktop(self.loose[i].which),
        }
    }

    /// The window of a host, and the number of its monitor
    pub fn place_of(&self, host: Host) -> (u32, usize) {
        match host {
            Host::Panel(i) => (self.panels[i].window, self.panels[i].monitor),
            Host::Hub => self.hub.as_ref().map_or((0, 0), |h| (h.window, h.monitor)),
            Host::Desktop(i) => (self.loose[i].window, self.loose[i].monitor),
        }
    }

    /// Where all of a host is on screen.
    pub fn whole(&self, host: Host) -> Area {
        match host {
            Host::Panel(i) => self.panels[i].area,
            Host::Hub => self.hub.as_ref().map_or(Area::default(), |h| h.area),
            Host::Desktop(i) => self.loose[i].area,
        }
    }

    /// Where something in a host is on screen.
    pub fn area_of(&mut self, host: Host, id: Id) -> Area {
        let (window, _) = self.place_of(host);
        let area = self.whole(host);
        self.s.layout(window);
        let r = self.s.ui(window).rect(id);
        Area { x: area.x + r.x as i32, y: area.y + r.y as i32, w: r.w as i32, h: r.h as i32 }
    }

    /// Where something opens that belongs to a widget.
    pub fn beside(&mut self, host: Host, id: Id) -> Spot {
        let along = self.area_of(host, id);
        let i = match host {
            Host::Panel(i) => i,
            Host::Hub => return Spot::Above(along.x, along.y),
            Host::Desktop(i) => return self.beside_loose(i, along),
        };
        let crate::panels::Panel { edge, area, .. } = self.panels[i];
        // In line with the widget, and clear of the whole panel.
        Spot::Beside(
            edge,
            if edge.is_vertical() {
                Area { y: along.y, h: along.h, ..area }
            } else {
                Area { x: along.x, w: along.w, ..area }
            },
        )
    }

    /// Light up what is on.
    pub fn show_states(&mut self) {
        let dark = self.s.settings().dark;
        for (window, monitor, _, views) in views!(self) {
            let tiled = self.spaces.get(monitor).is_some_and(|s| s.tiled);
            for v in views {
                let on = match v.widget.kind {
                    Kind::Tiling => tiled,
                    Kind::Dark => dark,
                    _ => continue,
                };
                self.s.ui(window).set_class(v.id, "on", on);
            }
        }
    }

    /// Something was done to a widget, or to something in it.
    pub fn widget_action(&mut self, host: Host, action: Action) -> Result<()> {
        let (window, monitor) = self.place_of(host);
        let sliders = self.views(host).iter().filter_map(|v| match v.inside {
            Inside::Audio(slider) => Some(slider),
            _ => None,
        });
        if self.sound_action(window, sliders.collect(), &action)? {
            return Ok(());
        }
        let (Action::Clicked(id) | Action::Menu(id)) = action else { return Ok(()) };
        let menu = matches!(action, Action::Menu(_));
        let mut trays = self.views(host).iter().filter_map(|v| match &v.inside {
            Inside::Tray(icons) => icons.iter().find(|(button, _)| *button == id),
            _ => None,
        });
        if let Some((_, icon)) = trays.next().cloned() {
            let spot = self.beside(host, id);
            return self.tray_clicked(icon, menu, spot);
        }
        for v in self.views(host) {
            if let Inside::Workspaces(buttons) = &v.inside {
                let Some(i) = buttons.iter().position(|b| *b == id).filter(|_| !menu) else { continue };
                let body = map([("monitor", (monitor as i64).into()), ("workspace", (i as i64 + 1).into())]);
                return soft(self.s.call("compositor", "show-workspace", body)).map(drop);
            }
            if let Inside::Windows(tasks) = &v.inside {
                let Some(t) = tasks.iter().find(|t| t.button == id) else { continue };
                let window = t.window;
                return self.task_clicked(host, id, window, menu);
            }
        }
        let Some(v) = self.views(host).iter().find(|v| v.id == id) else { return Ok(()) };
        let (at, widget) = (v.at, v.widget.clone());
        let spot = self.beside(host, id);
        let place = self.in_settings(host);
        if menu {
            let mut entries = vec![];
            if let Kind::App(app) = widget.kind {
                entries.push(("Open", Do::Start(app)));
                let name = match host {
                    Host::Panel(_) => "Remove from panel",
                    Host::Hub => "Remove",
                    Host::Desktop(_) => "Remove from desktop",
                };
                entries.push((name, Do::Unplace(place, at)));
            } else {
                let name = if host == Host::Hub { "Edit quick settings…" } else { "Edit widgets…" };
                entries.push((name, Do::Edit(place)));
            }
            return self.open_menu(spot, entries);
        }
        let what = match widget.kind {
            Kind::Launcher if self.launcher.is_some() => return self.close_launcher(),
            Kind::Launcher => return self.open_launcher(Some(spot)),
            Kind::Hub if self.hub.is_some() => return self.close_hub(),
            Kind::Hub => return self.open_hub(Some(spot)),
            Kind::Session => {
                let entries = self.session_entries(monitor);
                return self.open_menu(spot, entries);
            }
            Kind::Audio => {
                let devices = match widget.variant_name() {
                    Some("speaker") => vec![Device::Speaker],
                    Some("microphone") => vec![Device::Microphone],
                    _ => vec![Device::Speaker, Device::Microphone],
                };
                return self.open_audio(spot, &devices);
            }
            // These show whether they are on, so they stay.
            Kind::Tiling => {
                let tiled = self.spaces.get(monitor).is_some_and(|s| s.tiled);
                return self.carry_out(Do::Tile(monitor, !tiled));
            }
            Kind::Dark => return self.save_settings(|s| s.dark = !s.dark),
            Kind::LogOut => {
                self.spot = spot;
                return self.carry_out(Do::AskToLogOut);
            }
            Kind::Screenshot => Do::Tool("screenshot"),
            Kind::History => Do::Tool("history"),
            Kind::Settings => Do::Start("settings".into()),
            Kind::Edit => Do::Edit(place),
            Kind::Lock => Do::Lock,
            Kind::Restart => Do::Update,
            Kind::App(app) => Do::Start(app),
            Kind::Windows | Kind::Clock | Kind::Space | Kind::Tray | Kind::Workspaces | Kind::Password => return Ok(()),
        };
        self.close_hub()?;
        self.carry_out(what)
    }

    /// The button of a window.
    fn task_clicked(&mut self, host: Host, id: Id, window: u32, menu: bool) -> Result<()> {
        let Some(w) = self.windows.iter().find(|w| w.id == window).cloned() else { return Ok(()) };
        if !menu {
            return self.control(w.id, if w.focused { "minimize" } else { "activate" });
        }
        let front = if w.minimized {
            ("Show", Do::Control(w.id, "activate"))
        } else {
            ("Minimize", Do::Control(w.id, "minimize"))
        };
        let size = if w.maximized { "Restore size" } else { "Maximize" };
        let mut entries = vec![Entry::new(front.0, front.1), Entry::new(size, Do::Control(w.id, "maximize"))];
        if let Some(spaces) = self.spaces.get(w.monitor) {
            let to = |i: usize| Entry {
                enabled: i != spaces.shown,
                ..Entry::new(&format!("Workspace {i}"), Do::Take(w.id, i))
            };
            let list = Rc::new((1..=spaces.all.len()).map(to).collect::<Vec<_>>());
            entries.push(Entry { more: true, ..Entry::new("Move to", Do::Open(vec![list])) });
        }
        if w.tiled || self.spaces.get(w.monitor).is_some_and(|s| s.tiled && w.shown && !w.minimized) {
            entries.push(Entry::new(if w.tiled { "Float" } else { "Tile" }, Do::Control(w.id, "float")));
        }
        entries.push(Entry::new("Close", Do::Control(w.id, "close")));
        let spot = self.beside(host, id);
        self.open_path(spot, vec![Rc::new(entries)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variants_go_by_the_room() {
        let (row, column) = (Room::Row { full: true }, Room::Column { full: false });
        let clock = Widget::from(Kind::Clock);
        assert_eq!([row, column, Room::Hub].map(|r| look(&clock, r)), ["date", "time", "large"]);
        assert_eq!([row, column, Room::Hub].map(|r| look(&clock.clone().with("time"), r)), ["time"; 3]);
        assert_eq!([row, Room::Hub].map(|r| look(&Kind::Audio.into(), r)), ["both", "speaker"]);
        assert_eq!([row, Room::Hub].map(|r| look(&Kind::Lock.into(), r)), ["icon", "name"]);
        assert!(is_wide(&clock) && !is_wide(&clock.with("time")) && !is_wide(&Kind::Lock.into()));
        // All names that variants have here are ones they have in files.
        for (_, kind) in Kind::PLAIN.into_iter().filter(|(_, k)| !k.variants().is_empty()) {
            for room in [row, column, Room::Hub] {
                let name = look(&kind.clone().into(), room);
                assert!(kind.variants().iter().any(|(n, _)| *n == name), "{kind:?} {name}");
            }
        }
    }
}
