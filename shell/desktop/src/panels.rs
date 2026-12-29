// SPDX-License-Identifier: MIT
//! The panels: what is on them, how large they are, and where they go.
use crate::icons::Picture;
use crate::tray::Icon;
use crate::Spaces;
use crate::{map, soft, Desktop, Do, Entry, Info, GAP};
use bw_app::monitors::id_of;
use bw_app::panels::{self, Edge, On, Part};
use bw_app::{Action, Align, Id, Level, Press, Shell, Ui};
use std::io::Result;
use std::rc::Rc;

/// A part of the screen.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl From<bw_app::monitors::Place> for Area {
    fn from((x, y, w, h): bw_app::monitors::Place) -> Area {
        Area { x, y, w, h }
    }
}

impl Area {
    pub fn right(&self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub fn has(&self, x: i32, y: i32, around: i32) -> bool {
        x >= self.x - around && x < self.right() + around && y >= self.y - around && y < self.bottom() + around
    }
}

/// The button of a window.
pub struct Task {
    window: u32,
    button: Id,
    /// What is on the button: the icon and the title.
    inside: Id,
    icon: Id,
    label: Id,
    /// What the icon shows.
    picture: Picture,
}

pub enum Kind {
    Plain,
    Windows(Vec<Task>),
    /// A button for each.
    Workspaces(Vec<Id>),
    /// Buttons, and which icons they have.
    Tray(Vec<(Id, Icon)>),
}

/// A part, as it is on screen.
pub struct View {
    /// Its place in the settings. Some there can't be shown, like an app that
    /// isn't installed.
    pub at: usize,
    pub part: Part,
    pub id: Id,
    pub kind: Kind,
}

/// On one monitor. The same panel can be on several.
pub struct Panel {
    pub window: u32,
    /// Its place in the settings.
    pub which: usize,
    /// The number of the monitor.
    pub monitor: usize,
    pub edge: Edge,
    full: bool,
    hides: bool,
    /// Shows all the time while the user edits it.
    held: bool,
    pub area: Area,
    /// Holds the parts.
    pub bar: Id,
    pub views: Vec<View>,
}

/// Where something opens.
#[derive(Clone, Copy)]
pub enum Spot {
    /// With its bottom left corner here.
    Above(i32, i32),
    /// Next to a panel, in line with this part of it.
    Beside(Edge, Area),
}

/// Where to show panels, on monitors with these ids: the numbers of a panel and of a
/// monitor. The user always has one, even if none of theirs belongs on these monitors.
fn spread(panels: &[panels::Panel], ids: &[u32]) -> Vec<(usize, usize)> {
    let on = |p: &panels::Panel| match &p.monitor {
        On::Main => vec![0],
        On::All => (0..ids.len()).collect(),
        On::Only(name) => ids.iter().position(|id| *id == id_of(name)).into_iter().collect(),
    };
    let each = panels.iter().enumerate();
    let shown: Vec<_> = each.flat_map(|(i, p)| on(p).into_iter().map(move |m| (i, m))).collect();
    match shown.is_empty() {
        true => (0..panels.len()).map(|i| (i, 0)).collect(),
        false => shown,
    }
}

/// Bring the buttons for workspaces up to date.
fn show_spaces(ui: &mut Ui, row: Id, buttons: &mut Vec<Id>, spaces: Option<&Spaces>) {
    let Some(spaces) = spaces else { return };
    while buttons.len() > spaces.all.len() {
        ui.remove(buttons.pop().unwrap());
    }
    for (i, (used, calls)) in spaces.all.iter().enumerate() {
        if i == buttons.len() {
            let button = ui.button(&(i + 1).to_string());
            ui.set_label(button, &format!("Workspace {}", i + 1));
            ui.add(row, button);
            buttons.push(button);
        }
        for (class, on) in [("shown", i + 1 == spaces.shown), ("empty", !used), ("attention", *calls)] {
            ui.set_class(buttons[i], class, on);
        }
    }
}

impl Desktop {
    /// Fill the panels as the settings say.
    pub fn build_panels(&mut self) -> Result<()> {
        let all = self.s.settings().panels.clone();
        let ids: Vec<u32> = self.monitors.all().iter().map(|m| m.id).collect();
        let wanted = spread(&all, &ids);
        let editing = self.editor.is_some();
        while self.panels.len() > wanted.len() {
            let gone = self.panels.pop().unwrap();
            self.s.close(gone.window)?;
        }
        for (i, (which, monitor)) in wanted.into_iter().enumerate() {
            let panel = &all[which];
            if i == self.panels.len() {
                let window = self.s.open("Panel", 1, 1)?;
                let bar = self.s.ui(window).root();
                let (edge, area) = (panel.edge, Area::default());
                self.panels.push(Panel {
                    window,
                    which,
                    monitor,
                    edge,
                    full: true,
                    hides: false,
                    held: false,
                    area,
                    bar,
                    views: vec![],
                });
            }
            let window = self.panels[i].window;
            let vertical = panel.edge.is_vertical();
            let ui = self.s.ui(window);
            let root = ui.root();
            ui.clear(root);
            ui.set_draggable(root, editing);
            for edge in Edge::ALL {
                ui.set_class(root, edge.name(), edge == panel.edge);
            }
            for (class, on) in [
                ("panel", true),
                ("vertical", vertical),
                ("fit", !panel.full),
                ("editing", editing),
                ("selected", false),
            ] {
                ui.set_class(root, class, on);
            }
            let bar = if vertical { ui.column(6.0) } else { ui.row(6.0) };
            ui.set_expand(bar, true, true);
            ui.add(root, bar);
            let parts = panel.parts.iter().cloned().enumerate();
            let views = parts.filter_map(|(at, part)| self.view(window, bar, at, part, vertical, panel.full)).collect();
            let bw_app::panels::Panel { edge, full, hides, .. } = *panel;
            // Something else than where it is may be different.
            let same = (hides, editing) == (self.panels[i].hides, self.panels[i].held);
            let area = if same { self.panels[i].area } else { Area::default() };
            self.panels[i] = Panel { window, which, monitor, edge, full, hides, held: editing, area, bar, views };
        }
        self.show_time();
        self.show_tasks()?;
        self.show_tray()
    }

    fn view(&mut self, window: u32, bar: Id, at: usize, part: Part, vertical: bool, full: bool) -> Option<View> {
        let editing = self.editor.is_some();
        let ui = self.s.ui(window);
        let mut kind = Kind::Plain;
        let id = match &part {
            Part::Launcher => {
                let start = ui.button("Apps");
                ui.set_class(start, "start", true);
                start
            }
            Part::Windows => {
                let row = if vertical { ui.column(4.0) } else { ui.row(4.0) };
                ui.set_class(row, "windows", true);
                ui.set_expand(row, !vertical && full, vertical && full);
                kind = Kind::Windows(vec![]);
                row
            }
            Part::Clock => {
                let clock = ui.text("");
                ui.set_class(clock, "clock", true);
                let across = if vertical { (Align::Center, Align::Fill) } else { (Align::Fill, Align::Center) };
                ui.set_align(clock, across.0, across.1);
                clock
            }
            Part::Session => {
                let more = ui.button("⋮");
                ui.set_label(more, "Session menu");
                more
            }
            Part::Space => {
                let space = ui.row(0.0);
                ui.set_class(space, "space", true);
                ui.set_expand(space, !vertical && full, vertical && full);
                space
            }
            Part::Tray => {
                let row = if vertical { ui.column(2.0) } else { ui.row(2.0) };
                ui.set_class(row, "tray", true);
                kind = Kind::Tray(vec![]);
                row
            }
            Part::Workspaces => {
                let row = if vertical { ui.column(2.0) } else { ui.row(2.0) };
                ui.set_class(row, "workspaces", true);
                kind = Kind::Workspaces(vec![]);
                row
            }
            Part::Audio => {
                let button = ui.button("♪");
                ui.set_label(button, "Audio (CRUDE)");
                button
            }
            Part::App(id) => {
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
                ui.add(button, icon);
                button
            }
        };
        ui.set_class(id, "part", true);
        ui.set_draggable(id, editing);
        ui.add(bar, id);
        Some(View { at, part, id, kind })
    }

    /// Give every panel its size and place. The first ones get the corners, and
    /// short ones never cut anything off the long ones.
    pub fn arrange(&mut self) -> Result<()> {
        let screens: Vec<Area> = self.monitors.all().iter().map(|m| Area::from(m.place())).collect();
        self.clear.clear();
        let mut works = vec![];
        for (monitor, screen) in screens.into_iter().enumerate() {
            works.push(self.arrange_on(monitor, screen)?);
        }
        let old = std::mem::replace(&mut self.work, works);
        if old != self.work {
            self.show_icons();
        }
        // The rest is on the main one.
        if old.first() != self.work.first() {
            self.place_toasts()?;
        }
        Ok(())
    }

    /// Returns what windows can use.
    fn arrange_on(&mut self, monitor: usize, screen: Area) -> Result<Area> {
        let Area { w: sw, h: sh, .. } = screen;
        let mut free = screen;
        // Those that hide go on top of windows, next to the ones that stay.
        let mut work = None;
        let mut order: Vec<usize> = (0..self.panels.len()).filter(|i| self.panels[*i].monitor == monitor).collect();
        order.sort_by_key(|i| (self.panels[*i].hides, !self.panels[*i].full));
        for i in order {
            let Panel { window, edge, full, hides, held, .. } = self.panels[i];
            if hides {
                work.get_or_insert(free);
            }
            let vertical = edge.is_vertical();
            self.fit_tasks(i, if vertical { free.h } else { free.w });
            let (_, (w, h)) = self.s.ui(window).wanted_size();
            let size = |wanted: f32, room: i32, all: bool| if all { room } else { (wanted as i32).min(room) }.max(1);
            // It must never cover everything.
            let w = size(w, if vertical { sw / 3 } else { free.w }, !vertical && full);
            let h = size(h, if vertical { free.h } else { sh / 3 }, vertical && full);
            let (mut x, mut y) = (free.x + (free.w - w) / 2, free.y + (free.h - h) / 2);
            match edge {
                Edge::Top => {
                    y = free.y;
                    (free.y, free.h) = (free.y + h, free.h - h);
                }
                Edge::Bottom => {
                    y = free.bottom() - h;
                    free.h -= h;
                }
                Edge::Left => {
                    x = free.x;
                    (free.x, free.w) = (free.x + w, free.w - w);
                }
                Edge::Right => {
                    x = free.right() - w;
                    free.w -= w;
                }
            }
            (free.w, free.h) = (free.w.max(1), free.h.max(1));
            let area = Area { x, y, w, h };
            if std::mem::replace(&mut self.panels[i].area, area) != area {
                self.s.resize(window, w as u32, h as u32)?;
                let hides = if hides { edge.bit() } else { 0 };
                self.s.place(window, Shell { level: Level::Panel, x, y, keyboard: false, hides, held })?;
            }
        }
        self.clear.push(free);
        Ok(work.unwrap_or(free))
    }

    pub fn show_time(&mut self) {
        const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        let now = self.fixed_clock.clone().unwrap_or_else(|| {
            let t = bwos::local_time();
            format!("{} {} {}  {:02}:{:02}", DAYS[t.weekday], t.day, MONTHS[t.month], t.hour, t.minute)
        });
        for p in &self.panels {
            // There is no room for the date at the side.
            let text = if p.edge.is_vertical() { now.rsplit("  ").next().unwrap_or(&now) } else { &now };
            let ui = self.s.ui(p.window);
            for v in p.views.iter().filter(|v| v.part == Part::Clock) {
                if ui.text_of(v.id) != text {
                    ui.set_text(v.id, text);
                }
            }
        }
    }

    /// Bring the window buttons up to date. Existing ones stay, so that one can
    /// change while the user is pressing it.
    pub fn show_tasks(&mut self) -> Result<()> {
        let mut sorted = self.windows.clone();
        // In the order they were opened.
        sorted.sort_by_key(|w| w.order);
        sorted.retain(|w| w.shown);
        let all: Vec<(Info, (String, Picture))> = sorted.into_iter().map(|w| (w.clone(), self.app_of(&w))).collect();
        let has_list = |p: &Panel| p.views.iter().any(|v| v.part == Part::Windows);
        let lists: Vec<usize> = self.panels.iter().filter(|p| has_list(p)).map(|p| p.monitor).collect();
        for p in &mut self.panels {
            let ui = self.s.ui(p.window);
            // Those on monitors without a list are on every list.
            let is_mine = |w: &Info| w.monitor == p.monitor || !lists.contains(&w.monitor);
            let (sorted, apps): (Vec<&Info>, Vec<_>) =
                all.iter().filter(|(w, _)| is_mine(w)).map(|(w, app)| (w, app)).unzip();
            for v in &mut p.views {
                if let Kind::Workspaces(buttons) = &mut v.kind {
                    show_spaces(ui, v.id, buttons, self.spaces.get(p.monitor));
                }
                let Kind::Windows(tasks) = &mut v.kind else { continue };
                tasks.retain(|t| {
                    let keep = sorted.iter().any(|w| w.id == t.window);
                    if !keep {
                        ui.remove(t.button);
                    }
                    keep
                });
                for (i, (w, (name, picture))) in sorted.iter().zip(apps.iter().copied()).enumerate() {
                    let title = if w.title.is_empty() { name } else { &w.title };
                    let (button, label) = match tasks.iter().find(|t| t.window == w.id) {
                        Some(t) => (t.button, t.label),
                        None => {
                            let button = ui.empty_button(Press::Click);
                            ui.set_class(button, "task", true);
                            let inside = ui.row(7.0);
                            ui.set_expand(inside, true, false);
                            let icon = self.icons.of_window(ui, name, picture, 20);
                            ui.set_expand(icon, p.edge.is_vertical(), false);
                            let label = ui.short_text(title);
                            ui.set_align(label, Align::Fill, Align::Center);
                            ui.add(inside, icon);
                            ui.add(inside, label);
                            ui.add(button, inside);
                            ui.add_at(v.id, button, i);
                            let picture = picture.clone();
                            tasks.push(Task { window: w.id, button, inside, icon, label, picture });
                            (button, label)
                        }
                    };
                    // Apps may change it, and some say only after a while who they are.
                    if let Some(t) = tasks.iter_mut().find(|t| t.window == w.id && t.picture != *picture) {
                        ui.remove(t.icon);
                        t.icon = self.icons.of_window(ui, name, picture, 20);
                        ui.set_expand(t.icon, p.edge.is_vertical(), false);
                        ui.add_at(t.inside, t.icon, 0);
                        t.picture = picture.clone();
                    }
                    if ui.text_of(label) != title {
                        ui.set_text(label, title);
                    }
                    ui.set_label(button, title);
                    ui.set_class(button, "focused", w.focused);
                    ui.set_class(button, "minimized", w.minimized);
                }
            }
        }
        self.arrange()
    }

    /// With too many windows for their titles, show only icons. Those that
    /// don't fit even so can still be reached with Alt+Tab.
    fn fit_tasks(&mut self, panel: usize, length: i32) {
        const WITH_TITLE: f32 = 88.0;
        const ICON_ONLY: f32 = 44.0;
        let p = &self.panels[panel];
        let vertical = p.edge.is_vertical();
        self.s.layout(p.window);
        let ui = self.s.ui(p.window);
        let (mut others, mut lists) = (0.0, 0.0);
        for v in &p.views {
            let r = ui.rect(v.id);
            match v.part {
                Part::Windows => lists += 1.0,
                Part::Space => others += 16.0,
                _ => others += if vertical { r.h } else { r.w },
            }
        }
        let gaps = 22.0 + 6.0 * p.views.len().saturating_sub(1) as f32;
        for v in &p.views {
            let Kind::Windows(tasks) = &v.kind else { continue };
            let space = (length as f32 - others - gaps) / lists;
            let each = space / tasks.len().max(1) as f32;
            let room = (each * tasks.len() as f32 / ICON_ONLY) as usize;
            for (i, t) in tasks.iter().enumerate() {
                ui.set_visible(t.label, each >= WITH_TITLE && !vertical);
                ui.set_visible(t.button, i < room);
            }
        }
    }

    pub fn panel_of(&self, window: u32) -> Option<usize> {
        self.panels.iter().position(|p| p.window == window)
    }

    /// Where a widget of a panel is on screen.
    pub fn area_of(&mut self, panel: usize, id: Id) -> Area {
        let Panel { window, area, .. } = self.panels[panel];
        self.s.layout(window);
        let r = self.s.ui(window).rect(id);
        Area { x: area.x + r.x as i32, y: area.y + r.y as i32, w: r.w as i32, h: r.h as i32 }
    }

    pub fn beside(&mut self, panel: usize, id: Id) -> Spot {
        let along = self.area_of(panel, id);
        let Panel { edge, area, .. } = self.panels[panel];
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

    /// What panels leave free on the monitor where this is.
    pub fn clear_at(&self, spot: Spot) -> Area {
        let (Spot::Above(x, y) | Spot::Beside(_, Area { x, y, .. })) = spot;
        self.clear[self.monitors.at(x, y)]
    }

    /// The top left corner for something of this size, as near as it fits.
    pub fn corner(&self, spot: Spot, (w, h): (i32, i32)) -> (i32, i32) {
        let work = self.clear_at(spot);
        let (x, y) = match spot {
            Spot::Above(x, y) => (x, y - h),
            // At the pointer.
            Spot::Beside(Edge::Top, a) if a.w == 0 => (a.x, a.bottom() + GAP),
            Spot::Beside(Edge::Bottom, a) => (a.right() - w, a.y - GAP - h),
            Spot::Beside(Edge::Top, a) => (a.right() - w, a.bottom() + GAP),
            Spot::Beside(Edge::Left, a) => (a.right() + GAP, a.bottom() - h),
            Spot::Beside(Edge::Right, a) => (a.x - GAP - w, a.bottom() - h),
        };
        (x.min(work.right() - w - GAP).max(work.x + GAP), y.min(work.bottom() - h - GAP).max(work.y + GAP))
    }

    /// Center a popup over its panel part, keeping it inside the monitor.
    pub fn centered_corner(&self, spot: Spot, (w, h): (i32, i32)) -> (i32, i32) {
        let work = self.clear_at(spot);
        let (x, y) = match spot {
            Spot::Above(x, y) => (x - w / 2, y - h),
            Spot::Beside(edge, a) => {
                let center = if edge.is_vertical() { a.y + a.h / 2 } else { a.x + a.w / 2 };
                let along = if edge.is_vertical() { center - h / 2 } else { center - w / 2 };
                match edge {
                    Edge::Bottom => (along, a.y - GAP - h),
                    Edge::Top => (along, a.bottom() + GAP),
                    Edge::Left => (a.right() + GAP, along),
                    Edge::Right => (a.x - GAP - w, along),
                }
            }
        };
        (
            x.clamp(work.x + GAP, (work.right() - w - GAP).max(work.x + GAP)),
            y.clamp(work.y + GAP, (work.bottom() - h - GAP).max(work.y + GAP)),
        )
    }

    pub fn panel_action(&mut self, panel: usize, action: Action) -> Result<()> {
        let (Action::Clicked(id) | Action::Menu(id)) = action else { return Ok(()) };
        let menu = matches!(action, Action::Menu(_));
        let root = self.s.ui(self.panels[panel].window).root();
        if menu && id == root {
            let (x, y) = self.s.ui(self.panels[panel].window).pointer();
            let Panel { area, edge, .. } = self.panels[panel];
            let at = Area { x: area.x + x as i32, y: area.y + y as i32, w: 0, h: 0 };
            let at = if edge.is_vertical() { Area { y: at.y, h: 0, ..area } } else { Area { x: at.x, w: 0, ..area } };
            return self.open_menu(Spot::Beside(edge, at), vec![("Edit panels…", Do::Edit)]);
        }
        let mut trays = self.panels[panel].views.iter().filter_map(|v| match &v.kind {
            Kind::Tray(icons) => icons.iter().find(|(button, _)| *button == id),
            _ => None,
        });
        if let Some((_, icon)) = trays.next().cloned() {
            let spot = self.beside(panel, id);
            return self.tray_clicked(icon, menu, spot);
        }
        for v in &self.panels[panel].views {
            if let Kind::Workspaces(buttons) = &v.kind {
                let Some(i) = buttons.iter().position(|b| *b == id).filter(|_| !menu) else { continue };
                let on = self.panels[panel].monitor as i64;
                let body = map([("monitor", on.into()), ("workspace", (i as i64 + 1).into())]);
                return soft(self.s.call("compositor", "show-workspace", body)).map(drop);
            }
            if let Kind::Windows(tasks) = &v.kind {
                let Some(t) = tasks.iter().find(|t| t.button == id) else { continue };
                let Some(w) = self.windows.iter().find(|w| w.id == t.window).cloned() else { return Ok(()) };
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
                let spot = self.beside(panel, id);
                return self.open_path(spot, vec![Rc::new(entries)]);
            }
        }
        let Some(v) = self.panels[panel].views.iter().find(|v| v.id == id) else { return Ok(()) };
        let (at, part) = (v.at, v.part.clone());
        let spot = self.beside(panel, id);
        match part {
            Part::Launcher if !menu && self.launcher.is_some() => self.close_launcher(),
            Part::Launcher if !menu => self.open_launcher(Some(spot)),
            Part::Session if !menu => {
                let entries = self.session_entries(self.panels[panel].monitor);
                self.open_menu(spot, entries)
            }
            Part::Audio => self.open_audio(spot),
            Part::App(app) if !menu => self.start(&app),
            Part::App(app) => {
                let entries =
                    vec![("Open", Do::Start(app)), ("Remove from panel", Do::Unplace(self.panels[panel].which, at))];
                self.open_menu(spot, entries)
            }
            _ => self.open_menu(spot, vec![("Edit panels…", Do::Edit)]),
        }
    }

    pub fn session_entries(&self, monitor: usize) -> Vec<(&'static str, Do)> {
        let mut entries = vec![];
        if self.apps.iter().any(|a| a.id == "settings") {
            entries.push(("Settings", Do::Start("settings".into())));
        }
        entries.push(("Edit panels…", Do::Edit));
        let tiled = self.spaces.get(monitor).is_some_and(|s| s.tiled);
        entries.push((if tiled { "Float windows" } else { "Tile windows" }, Do::Tile(monitor, !tiled)));
        entries.push(("Lock screen", Do::Lock));
        entries.push(("Restart BlackWind", Do::Update));
        entries.push(("Log out…", Do::AskToLogOut));
        entries
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitors() {
        let on = |monitor: &str| panels::Panel { monitor: On::named(monitor), ..panels::standard().remove(0) };
        let ids = [id_of("B"), id_of("A")];
        assert_eq!(spread(&[on("all"), on("main"), on("A")], &ids), [(0, 0), (0, 1), (1, 0), (2, 1)]);
        assert_eq!(spread(&[on("gone"), on("A")], &ids), [(1, 1)]);
        assert_eq!(spread(&[on("gone"), on("A")], &[0]), [(0, 0), (1, 0)]);
        assert_eq!(spread(&[], &ids), []);
    }
}
