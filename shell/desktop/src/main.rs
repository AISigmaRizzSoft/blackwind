// SPDX-License-Identifier: MIT
//! The desktop: background and icons, panel, launcher, menus, Alt+Tab, and
//! notifications.
//!
//!     bw-shell [--clock TEXT]
//!
//! `--clock` shows this text in place of the time, for tests.
//!
//! It is an ordinary program with the `shell` grant, called `shell` in the
//! session file. If it fails, windows and shortcuts keep working without it.
//! Bus methods, for any program:
//!
//! - `notify {title, text, seconds, id}`: show a message for a while, 6 seconds
//!   if not given. With an `id`, a number, it replaces the caller's earlier one
//!   with the same `id`.
//! - `close-notification {id}`
//! - `settings-changed`: read the settings file again.
mod icons;

use bw_app::{map, Action, Align, Call, Id, Image, Key, Level, News, Session, Settings, Shell, SystemEvent, Value};
use icons::Icons;
use std::io::{ErrorKind, Result};
use std::time::{Duration, Instant};

const CSS: &str = include_str!("shell.css");
/// Space between things and the edge of the screen.
const GAP: i32 = 8;
const THUMBNAIL: (u32, u32) = (168, 105);
const TOAST_WIDTH: u32 = 330;
const MAX_TOASTS: usize = 4;
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// Something that can be started.
#[derive(Clone)]
struct App {
    id: String,
    name: String,
    icon: String,
    /// Only one can run, so go to its window if there is one.
    single: bool,
}

#[derive(Clone, PartialEq)]
struct Info {
    id: u32,
    title: String,
    app: String,
    focused: bool,
    minimized: bool,
    maximized: bool,
}

/// What an entry of a menu does.
#[derive(Clone)]
enum Do {
    Control(u32, &'static str),
    Start(String),
    /// Show this app on the desktop, or don't.
    Pin(String, bool),
    AskToLogOut,
    LogOut,
    Nothing,
}

struct Task {
    window: u32,
    button: Id,
    label: Id,
}

struct Panel {
    window: u32,
    start: Id,
    row: Id,
    tasks: Vec<Task>,
    clock: Id,
    more: Id,
    height: u32,
}

struct Launcher {
    window: u32,
    entry: Id,
    list: Id,
    /// What is shown, and its place in the list of apps.
    rows: Vec<(Id, usize)>,
    chosen: usize,
}

struct Menu {
    window: u32,
    entries: Vec<(Id, Do)>,
}

struct Switcher {
    window: u32,
    tiles: Vec<(u32, Id)>,
}

struct Toast {
    window: u32,
    /// Who sent it, and what they call it.
    key: Option<(String, i64)>,
    button: Id,
    until: Instant,
}

struct Desktop {
    s: Session,
    screen: (u32, u32),
    fixed_clock: Option<String>,
    icons: Icons,
    apps: Vec<App>,
    windows: Vec<Info>,
    background: u32,
    /// Icons on the desktop.
    pins: Vec<(Id, String)>,
    /// The last one clicked, for double clicks.
    clicked: Option<(Id, Instant)>,
    panel: Panel,
    launcher: Option<Launcher>,
    menu: Option<Menu>,
    switcher: Option<Switcher>,
    toasts: Vec<Toast>,
}

/// A failed call must not take the desktop down, unless the session is over.
fn soft<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == ErrorKind::Other => {
            eprintln!("shell: {e}");
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

fn text(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::str).unwrap_or_default().into()
}

fn flag(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::bool).unwrap_or(false)
}

fn number(v: &Value, key: &str) -> u32 {
    v.get(key).and_then(Value::int).and_then(|i| u32::try_from(i).ok()).unwrap_or(0)
}

impl Desktop {
    fn new(mut s: Session, screen: (u32, u32), fixed_clock: Option<String>) -> Result<Desktop> {
        let background = s.open("Desktop", screen.0, screen.1)?;
        s.place(background, Shell { level: Level::Desktop, x: 0, y: 0, keyboard: false })?;
        let window = s.open("Panel", screen.0, 1)?;
        let ui = s.ui(window);
        ui.set_class(ui.root(), "panel", true);
        let bar = ui.row(6.0);
        ui.set_expand(bar, true, true);
        ui.add(ui.root(), bar);
        let start = ui.button("Apps");
        ui.set_class(start, "start", true);
        let row = ui.row(4.0);
        ui.set_expand(row, true, false);
        let clock = ui.text("");
        ui.set_class(clock, "clock", true);
        ui.set_align(clock, Align::Fill, Align::Center);
        let more = ui.button("⋮");
        ui.set_label(more, "Session menu");
        for w in [start, row, clock, more] {
            ui.add(bar, w);
        }
        let panel = Panel { window, start, row, tasks: vec![], clock, more, height: 0 };
        let mut d = Desktop {
            s,
            screen,
            fixed_clock,
            icons: Icons::default(),
            apps: vec![],
            windows: vec![],
            background,
            pins: vec![],
            clicked: None,
            panel,
            launcher: None,
            menu: None,
            switcher: None,
            toasts: vec![],
        };
        d.read_apps()?;
        d.show_background();
        d.show_time();
        d.fit()?;
        Ok(d)
    }

    // Finding out about the session.

    fn read_apps(&mut self) -> Result<()> {
        let mut apps = vec![];
        loop {
            let from = map([("from", (apps.len() as i64).into())]);
            let Some((page, _)) = soft(self.s.call("systemb", "apps", from))? else { break };
            let list = page.get("apps").and_then(Value::list).unwrap_or_default();
            apps.extend(list.iter().map(|a| App {
                id: text(a, "id"),
                name: text(a, "name"),
                icon: text(a, "icon"),
                single: flag(a, "single"),
            }));
            if list.is_empty() || apps.len() >= number(&page, "total") as usize {
                break;
            }
        }
        apps.sort_by_cached_key(|a| a.name.to_lowercase());
        self.apps = apps;
        Ok(())
    }

    /// Windows of apps, from back to front.
    fn read_windows(&mut self) -> Result<()> {
        let Some((list, _)) = soft(self.s.call("compositor", "windows", map([])))? else { return Ok(()) };
        let ordinary = list.list().unwrap_or_default().iter().filter(|w| flag(w, "ordinary"));
        self.windows = ordinary
            .map(|w| Info {
                id: number(w, "id"),
                title: text(w, "title"),
                app: text(w, "app"),
                focused: flag(w, "focused"),
                minimized: flag(w, "minimized"),
                maximized: flag(w, "maximized"),
            })
            .collect();
        Ok(())
    }

    /// Name and icon for a window's app.
    fn app_of(&self, w: &Info) -> (String, String) {
        match self.apps.iter().find(|a| a.id.eq_ignore_ascii_case(&w.app)) {
            Some(a) => (a.name.clone(), a.icon.clone()),
            None if w.app.is_empty() => (w.title.clone(), String::new()),
            None => (w.app.clone(), String::new()),
        }
    }

    // The background.

    fn show_background(&mut self) {
        let settings = self.s.settings().clone();
        let wallpaper = Some(&settings.wallpaper).filter(|w| !w.is_empty()).and_then(|w| {
            let image = icons::read_png(w);
            if image.is_none() {
                eprintln!("shell: can't read the wallpaper {w}");
            }
            // Once here, rather than each time something on top of it changes.
            image.map(|i| i.covering(self.screen.0 as usize, self.screen.1 as usize))
        });
        let ui = self.s.ui(self.background);
        let root = ui.root();
        ui.clear(root);
        ui.set_class(root, "desktop", true);
        self.pins.clear();
        ui.set_class(root, "wallpaper", wallpaper.is_some());
        ui.set_backdrop(root, wallpaper);
        // Columns from the top left, as many as it takes.
        let rows = (self.screen.1.saturating_sub(80) / 110).max(1) as usize;
        let columns = ui.row(4.0);
        ui.add(root, columns);
        let pinned: Vec<&App> =
            settings.desktop.iter().filter_map(|id| self.apps.iter().find(|a| a.id == *id)).collect();
        for some in pinned.chunks(rows) {
            let column = ui.column(6.0);
            ui.add(columns, column);
            for app in some {
                let button = ui.empty_button(bw_app::Press::Click);
                let inside = ui.column(5.0);
                ui.set_expand(inside, true, false);
                let icon = self.icons.widget(ui, &app.name, &app.icon, 48);
                let name = ui.short_text(&app.name);
                ui.set_align(name, Align::Center, Align::Fill);
                ui.add(inside, icon);
                ui.add(inside, name);
                ui.add(button, inside);
                ui.add(column, button);
                self.pins.push((button, app.id.clone()));
            }
        }
    }

    // The panel.

    /// Give everything the size it needs on this screen.
    fn fit(&mut self) -> Result<()> {
        let (w, h) = self.screen;
        self.s.resize(self.background, w, h)?;
        let (_, (_, wanted)) = self.s.ui(self.panel.window).wanted_size();
        self.panel.height = (wanted as u32).clamp(1, h);
        self.s.resize(self.panel.window, w, self.panel.height)?;
        let y = (h - self.panel.height) as i32;
        self.s.place(self.panel.window, Shell { level: Level::Panel, x: 0, y, keyboard: false })?;
        self.fit_tasks();
        self.place_toasts()
    }

    fn show_time(&mut self) {
        const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        let now = self.fixed_clock.clone().unwrap_or_else(|| {
            let t = bwos::local_time();
            format!("{} {} {}  {:02}:{:02}", DAYS[t.weekday], t.day, MONTHS[t.month], t.hour, t.minute)
        });
        let ui = self.s.ui(self.panel.window);
        if ui.text_of(self.panel.clock) != now {
            ui.set_text(self.panel.clock, &now);
        }
    }

    /// Bring the window buttons up to date. Existing ones stay, so that one can
    /// change while the user is pressing it.
    fn show_tasks(&mut self) {
        let mut sorted = self.windows.clone();
        // In the order they were opened.
        sorted.sort_by_key(|w| w.id);
        let ui = self.s.ui(self.panel.window);
        self.panel.tasks.retain(|t| {
            let keep = sorted.iter().any(|w| w.id == t.window);
            if !keep {
                ui.remove(t.button);
            }
            keep
        });
        for w in &sorted {
            let (name, icon) = self.app_of(w);
            let title = if w.title.is_empty() { name.clone() } else { w.title.clone() };
            let ui = self.s.ui(self.panel.window);
            let (button, label) = match self.panel.tasks.iter().find(|t| t.window == w.id) {
                Some(t) => (t.button, t.label),
                None => {
                    let button = ui.empty_button(bw_app::Press::Click);
                    ui.set_class(button, "task", true);
                    let inside = ui.row(7.0);
                    ui.set_expand(inside, true, false);
                    let icon = self.icons.widget(ui, &name, &icon, 20);
                    let label = ui.short_text(&title);
                    ui.set_align(label, Align::Fill, Align::Center);
                    ui.add(inside, icon);
                    ui.add(inside, label);
                    ui.add(button, inside);
                    ui.add(self.panel.row, button);
                    self.panel.tasks.push(Task { window: w.id, button, label });
                    (button, label)
                }
            };
            if ui.text_of(label) != title {
                ui.set_text(label, &title);
            }
            ui.set_label(button, &title);
            ui.set_class(button, "focused", w.focused);
            ui.set_class(button, "minimized", w.minimized);
        }
        self.fit_tasks();
    }

    /// With too many windows for their titles, show only icons. Those that
    /// don't fit even so can still be reached with Alt+Tab.
    fn fit_tasks(&mut self) {
        const WITH_TITLE: f32 = 88.0;
        const ICON_ONLY: f32 = 44.0;
        self.s.layout(self.panel.window);
        let ui = self.s.ui(self.panel.window);
        let others: f32 = [self.panel.start, self.panel.clock, self.panel.more].iter().map(|w| ui.rect(*w).w).sum();
        let each = (self.screen.0 as f32 - others - 40.0) / self.panel.tasks.len().max(1) as f32;
        let room = (each * self.panel.tasks.len() as f32 / ICON_ONLY) as usize;
        for (i, t) in self.panel.tasks.iter().enumerate() {
            ui.set_visible(t.label, each >= WITH_TITLE);
            ui.set_visible(t.button, i < room);
        }
    }

    /// Top of the panel, where things above it end.
    fn floor(&self) -> i32 {
        (self.screen.1 - self.panel.height) as i32
    }

    // The launcher.

    fn open_launcher(&mut self) -> Result<()> {
        self.close_menu()?;
        self.read_apps()?;
        let height = 440.min((self.floor() - 2 * GAP).max(100) as u32);
        let width = 380.min(self.screen.0);
        let window = self.s.open("Launcher", width, height)?;
        let y = self.floor() - GAP - height as i32;
        self.s.place(window, Shell { level: Level::Overlay, x: GAP, y, keyboard: true })?;
        let ui = self.s.ui(window);
        let root = ui.root();
        ui.set_class(root, "launcher", true);
        let page = ui.column(8.0);
        ui.set_expand(page, true, true);
        let entry = ui.entry("", "Search apps");
        ui.set_label(entry, "Search apps");
        let scroll = ui.scroll();
        ui.set_expand(scroll, false, true);
        let list = ui.column(2.0);
        ui.add(scroll, list);
        ui.add(page, entry);
        ui.add(page, scroll);
        ui.add(root, page);
        ui.focus(Some(entry));
        self.launcher = Some(Launcher { window, entry, list, rows: vec![], chosen: 0 });
        self.search();
        Ok(())
    }

    fn close_launcher(&mut self) -> Result<()> {
        self.launcher.take().map_or(Ok(()), |l| self.s.close(l.window))
    }

    /// Show what matches the text.
    fn search(&mut self) {
        let Some(l) = &mut self.launcher else { return };
        let ui = self.s.ui(l.window);
        let wanted = ui.text_of(l.entry).trim().to_lowercase();
        // Names starting with it, then words starting with it, then the rest.
        let rank = |a: &App| {
            let name = a.name.to_lowercase();
            let at = name.find(&wanted)?;
            Some(if at == 0 {
                0
            } else if name[..at].ends_with(|c: char| !c.is_alphanumeric()) {
                1
            } else {
                2
            })
        };
        let mut found: Vec<_> = self.apps.iter().enumerate().filter_map(|(i, a)| Some((rank(a)?, i))).collect();
        found.sort();
        ui.clear(l.list);
        l.rows.clear();
        l.chosen = 0;
        for (_, i) in found {
            let app = &self.apps[i];
            let button = ui.empty_button(bw_app::Press::Click);
            let inside = ui.row(11.0);
            ui.set_expand(inside, true, false);
            let icon = self.icons.widget(ui, &app.name, &app.icon, 32);
            let name = ui.short_text(&app.name);
            ui.set_align(name, Align::Fill, Align::Center);
            ui.add(inside, icon);
            ui.add(inside, name);
            ui.add(button, inside);
            ui.add(l.list, button);
            l.rows.push((button, i));
        }
        if l.rows.is_empty() {
            let none = ui.text(if self.apps.is_empty() { "No apps" } else { "Nothing found" });
            ui.set_class(none, "dim", true);
            ui.set_align(none, Align::Center, Align::Fill);
            ui.add(l.list, none);
        }
        self.choose(0);
    }

    fn choose(&mut self, by: i32) {
        let Some(l) = &mut self.launcher else { return };
        if l.rows.is_empty() {
            return;
        }
        l.chosen = (l.chosen as i32 + by).clamp(0, l.rows.len() as i32 - 1) as usize;
        self.s.layout(l.window);
        let ui = self.s.ui(l.window);
        for (i, (row, _)) in l.rows.iter().enumerate() {
            ui.set_class(*row, "chosen", i == l.chosen);
        }
        ui.reveal(l.rows[l.chosen].0);
    }

    fn start(&mut self, id: &str) -> Result<()> {
        self.close_launcher()?;
        let Some(app) = self.apps.iter().find(|a| a.id == id).cloned() else { return Ok(()) };
        if let Some(w) = self.windows.iter().find(|w| app.single && w.app == app.id) {
            return self.control(w.id, "activate");
        }
        match self.s.call("systemb", "start-app", map([("id", id.into())])) {
            Err(e) if e.kind() == ErrorKind::Other => {
                let reason = e.to_string();
                let mut rest = reason.chars();
                let first = rest.next().into_iter().flat_map(char::to_uppercase);
                let reason: String = first.chain(rest).collect();
                self.notify(None, &format!("Can't start {}", app.name), &format!("{reason}."), 10)
            }
            r => r.map(drop),
        }
    }

    // Menus.

    /// Open a menu with its bottom left corner here, or as near as it fits.
    fn open_menu(&mut self, x: i32, y: i32, entries: Vec<(&str, Do)>) -> Result<()> {
        self.close_menu()?;
        let window = self.s.open("Menu", 1, 1)?;
        let ui = self.s.ui(window);
        ui.set_class(ui.root(), "menu", true);
        let mut list = vec![];
        for (name, what) in entries {
            let button = ui.empty_button(bw_app::Press::Click);
            let label = ui.text(name);
            ui.add(button, label);
            ui.add(ui.root(), button);
            list.push((button, what));
        }
        let (_, (w, h)) = ui.wanted_size();
        ui.focus(list.first().map(|e| e.0));
        let w = w.max(150.0);
        self.s.resize(window, w as u32, h as u32)?;
        let x = x.min(self.screen.0 as i32 - w as i32 - GAP).max(0);
        let y = (y - h as i32).clamp(0, (self.floor() - h as i32).max(0));
        self.s.place(window, Shell { level: Level::Overlay, x, y, keyboard: true })?;
        self.menu = Some(Menu { window, entries: list });
        Ok(())
    }

    fn close_menu(&mut self) -> Result<()> {
        self.menu.take().map_or(Ok(()), |m| self.s.close(m.window))
    }

    /// Left edge of a widget on the panel.
    fn panel_x(&mut self, id: Id) -> i32 {
        self.s.layout(self.panel.window);
        self.s.ui(self.panel.window).rect(id).x as i32
    }

    fn carry_out(&mut self, what: Do) -> Result<()> {
        match what {
            Do::Control(id, action) => self.control(id, action),
            Do::Start(id) => self.start(&id),
            Do::Pin(id, on) => {
                // The settings window may have changed something since.
                let mut settings = Settings::load();
                settings.desktop.retain(|a| *a != id);
                if on {
                    settings.desktop.push(id);
                }
                if let Err(e) = settings.save() {
                    self.notify(None, "Can't save the settings", &e.to_string(), 10)?;
                }
                self.use_settings(settings)
            }
            Do::AskToLogOut => {
                let x = self.panel_x(self.panel.more);
                let entries = vec![("Stay", Do::Nothing), ("Close everything and log out", Do::LogOut)];
                self.open_menu(x, self.floor() - GAP, entries)
            }
            Do::LogOut => soft(self.s.call("systemb", "end-session", map([]))).map(drop),
            Do::Nothing => Ok(()),
        }
    }

    fn control(&mut self, id: u32, action: &str) -> Result<()> {
        // The window may have closed already, which is fine.
        let body = map([("id", (id as i64).into()), ("action", action.into())]);
        soft(self.s.call("compositor", "control", body)).map(drop)
    }

    // Alt+Tab.

    fn switch(&mut self, id: u32, done: bool) -> Result<()> {
        if done {
            return self.switcher.take().map_or(Ok(()), |s| self.s.close(s.window));
        }
        if self.switcher.is_none() {
            self.close_menu()?;
            self.close_launcher()?;
            self.read_windows()?;
        }
        if self.switcher.as_ref().is_none_or(|s| s.tiles.iter().all(|t| t.0 != id)) {
            // The first time, or it is on another page.
            let old = self.switcher.take();
            self.open_switcher(id)?;
            old.map_or(Ok(()), |s| self.s.close(s.window))?;
        }
        let Some(switcher) = &self.switcher else { return Ok(()) };
        let ui = self.s.ui(switcher.window);
        for (window, tile) in &switcher.tiles {
            ui.set_class(*tile, "chosen", *window == id);
        }
        Ok(())
    }

    fn thumbnail(&mut self, id: u32) -> Result<Option<Image>> {
        let size = |v: u32| Value::from(v as i64);
        let body = map([("id", size(id)), ("width", size(THUMBNAIL.0)), ("height", size(THUMBNAIL.1))]);
        let Some((size, mut handles)) = soft(self.s.call("compositor", "thumbnail", body))? else { return Ok(None) };
        let (w, h) = (number(&size, "width") as usize, number(&size, "height") as usize);
        let Some(handle) = handles.pop() else { return Ok(None) };
        let memory = bwos::SharedMemory::open(handle, bwos::Access::ReadOnly)?;
        if memory.words() < w * h {
            return Ok(None);
        }
        let mut pixels = vec![0; w * h];
        memory.copy_out(0, &mut pixels);
        Ok(Image::new(w, h, pixels))
    }

    /// Show the page with this window.
    fn open_switcher(&mut self, id: u32) -> Result<()> {
        let window = self.s.open("Switcher", 1, 1)?;
        let columns = ((self.screen.0 as usize).saturating_sub(60) / (THUMBNAIL.0 as usize + 24)).max(1);
        let rows = (self.floor() as usize / (THUMBNAIL.1 as usize + 60)).max(1);
        // In front first, like Alt+Tab goes through them.
        let mut list: Vec<Info> = self.windows.iter().rev().cloned().collect();
        let at = list.iter().position(|w| w.id == id).unwrap_or(0);
        list = list.chunks(columns * rows).nth(at / (columns * rows)).unwrap_or_default().to_vec();
        let grid = self.s.ui(window).column(6.0);
        let ui = self.s.ui(window);
        ui.set_class(ui.root(), "switcher", true);
        ui.add(ui.root(), grid);
        let mut tiles = vec![];
        for some in list.chunks(columns) {
            let row = self.s.ui(window).row(6.0);
            self.s.ui(window).add(grid, row);
            for w in some {
                let image = self.thumbnail(w.id)?;
                let (name, icon) = self.app_of(w);
                let ui = self.s.ui(window);
                let tile = ui.empty_button(bw_app::Press::Click);
                let inside = ui.column(7.0);
                let title = ui.row(7.0);
                let icon = self.icons.widget(ui, &name, &icon, 20);
                let label = ui.short_text(if w.title.is_empty() { &name } else { &w.title });
                ui.set_align(label, Align::Fill, Align::Center);
                ui.set_max_width(label, THUMBNAIL.0 as f32 - 27.0);
                ui.set_expand(label, true, false);
                ui.add(title, icon);
                ui.add(title, label);
                let nothing = || Image::new(1, 1, vec![0]).unwrap();
                let image = ui.image(image.unwrap_or_else(nothing), THUMBNAIL.0 as f32, THUMBNAIL.1 as f32);
                ui.add(inside, image);
                ui.add(inside, title);
                ui.add(tile, inside);
                ui.add(row, tile);
                tiles.push((w.id, tile));
            }
        }
        let (_, (w, h)) = self.s.ui(window).wanted_size();
        self.s.resize(window, w as u32, h as u32)?;
        let (x, y) = ((self.screen.0 as i32 - w as i32) / 2, (self.floor() - h as i32) / 2);
        self.s.place(window, Shell { level: Level::Overlay, x, y, keyboard: false })?;
        self.switcher = Some(Switcher { window, tiles });
        Ok(())
    }

    // Notifications.

    fn notify(&mut self, key: Option<(String, i64)>, title: &str, body: &str, seconds: u64) -> Result<()> {
        // Nobody reads more than this in a corner of the screen.
        let cut = |t: &str, n: usize| t.chars().take(n).collect::<String>();
        let window = self.s.open("Notification", TOAST_WIDTH, 1)?;
        let ui = self.s.ui(window);
        ui.set_class(ui.root(), "toast", true);
        let page = ui.column(4.0);
        ui.set_expand(page, true, true);
        ui.add(ui.root(), page);
        let top = ui.row(8.0);
        let heading = ui.short_text(&cut(title, 200));
        ui.set_class(heading, "heading", true);
        ui.set_expand(heading, true, false);
        ui.set_align(heading, Align::Fill, Align::Center);
        let button = ui.button("✕");
        ui.set_class(button, "flat", true);
        ui.set_label(button, "Dismiss");
        ui.add(top, heading);
        ui.add(top, button);
        ui.add(page, top);
        if !body.is_empty() {
            let body = ui.paragraph(&cut(body, 400));
            ui.add(page, body);
        }
        let height = ui.height_for(TOAST_WIDTH as f32);
        self.s.resize(window, TOAST_WIDTH, height as u32)?;
        let new = Toast { window, key, button, until: Instant::now() + Duration::from_secs(seconds) };
        match self.toasts.iter_mut().find(|t| new.key.is_some() && t.key == new.key) {
            Some(old) => {
                let old = std::mem::replace(old, new);
                self.s.close(old.window)?;
            }
            None => self.toasts.push(new),
        }
        if self.toasts.len() > MAX_TOASTS {
            self.s.close(self.toasts.remove(0).window)?;
        }
        self.place_toasts()
    }

    fn place_toasts(&mut self) -> Result<()> {
        let mut y = GAP;
        for t in &self.toasts {
            let (w, h) = self.s.size(t.window);
            let x = self.screen.0 as i32 - w as i32 - GAP;
            self.s.place(t.window, Shell { level: Level::Overlay, x, y, keyboard: false })?;
            y += h as i32 + GAP;
        }
        Ok(())
    }

    fn drop_toasts(&mut self, gone: impl Fn(&Toast) -> bool) -> Result<()> {
        let (gone, kept): (Vec<Toast>, Vec<Toast>) = std::mem::take(&mut self.toasts).into_iter().partition(gone);
        self.toasts = kept;
        gone.iter().try_for_each(|t| self.s.close(t.window))?;
        if gone.is_empty() {
            Ok(())
        } else {
            self.place_toasts()
        }
    }

    // What happens.

    fn use_settings(&mut self, settings: Settings) -> Result<()> {
        self.s.apply(settings)?;
        self.show_background();
        self.fit()
    }

    fn call(&mut self, call: Call) -> Result<()> {
        // Answer first: nobody should wait for us to draw.
        let answer = match call.member.as_str() {
            "notify" if text(&call.body, "title").is_empty() => Err("title must be text".into()),
            "notify" | "close-notification" | "settings-changed" => Ok(map([])),
            m => Err(format!("shell has no method {m}")),
        };
        let good = answer.is_ok();
        let key = call.body.get("id").and_then(Value::int).map(|id| (call.from.clone(), id));
        self.s.reply(&call, answer)?;
        match call.member.as_str() {
            "notify" if good => {
                let seconds = call.body.get("seconds").and_then(Value::int).unwrap_or(6).clamp(1, 60);
                self.notify(key, &text(&call.body, "title"), &text(&call.body, "text"), seconds as u64)
            }
            "close-notification" => self.drop_toasts(|t| key.is_some() && t.key == key),
            "settings-changed" => self.use_settings(Settings::load()),
            _ => Ok(()),
        }
    }

    fn system(&mut self, event: SystemEvent) -> Result<()> {
        match event {
            SystemEvent::WindowsChanged => {
                self.read_windows()?;
                self.show_tasks();
            }
            SystemEvent::Switch { id, done } => self.switch(id, done)?,
            SystemEvent::Launcher if self.launcher.is_some() => self.close_launcher()?,
            SystemEvent::Launcher => self.open_launcher()?,
            SystemEvent::Screen { width, height } if (width, height) != self.screen => {
                self.screen = (width, height);
                self.close_menu()?;
                self.close_launcher()?;
                self.show_background();
                self.fit()?;
            }
            _ => {}
        }
        Ok(())
    }

    fn action(&mut self, window: u32, action: Action) -> Result<()> {
        if window == self.panel.window {
            return self.panel_action(action);
        }
        if window == self.background {
            return self.background_action(action);
        }
        if let Some(l) = self.launcher.as_ref().filter(|l| l.window == window) {
            let app = |row: Option<&(Id, usize)>| row.map(|(_, i)| self.apps[*i].id.clone());
            let of = |id: Id| app(l.rows.iter().find(|r| r.0 == id));
            match action {
                Action::Changed(_) => self.search(),
                Action::Submitted(_) => {
                    if let Some(id) = app(l.rows.get(l.chosen)) {
                        self.start(&id)?;
                    }
                }
                Action::Clicked(id) => {
                    if let Some(id) = of(id) {
                        self.start(&id)?;
                    }
                }
                Action::Menu(id) => {
                    if let Some(app) = of(id) {
                        let pinned = self.s.settings().desktop.contains(&app);
                        let name = if pinned { "Remove from desktop" } else { "Add to desktop" };
                        let y = self.s.ui(window).rect(id).y as i32;
                        let top = self.floor() - GAP - self.s.size(window).1 as i32;
                        let entries = vec![("Open", Do::Start(app.clone())), (name, Do::Pin(app, !pinned))];
                        self.open_menu(GAP + 60, top + y + 90, entries)?;
                    }
                }
                _ => {}
            }
        } else if let Some(m) = self.menu.as_ref().filter(|m| m.window == window) {
            if let Action::Clicked(id) = action {
                let what = m.entries.iter().find(|e| e.0 == id).map(|e| e.1.clone());
                self.close_menu()?;
                self.close_launcher()?;
                self.carry_out(what.unwrap_or(Do::Nothing))?;
            }
        } else if let Some(s) = self.switcher.as_ref().filter(|s| s.window == window) {
            if let Action::Clicked(id) = action {
                if let Some((w, _)) = s.tiles.iter().find(|t| t.1 == id) {
                    self.control(*w, "activate")?;
                }
            }
        } else if let Action::Clicked(id) = action {
            self.drop_toasts(|t| t.window == window && t.button == id)?;
        }
        Ok(())
    }

    fn panel_action(&mut self, action: Action) -> Result<()> {
        let find = |d: &Desktop, id: Id| {
            let task = d.panel.tasks.iter().find(|t| t.button == id)?;
            d.windows.iter().find(|w| w.id == task.window).cloned()
        };
        match action {
            Action::Clicked(id) if id == self.panel.start => {
                if self.launcher.is_some() {
                    self.close_launcher()
                } else {
                    self.open_launcher()
                }
            }
            Action::Clicked(id) if id == self.panel.more => {
                let x = self.panel_x(id);
                let mut entries = vec![];
                if self.apps.iter().any(|a| a.id == "settings") {
                    entries.push(("Settings", Do::Start("settings".into())));
                }
                entries.push(("Log out…", Do::AskToLogOut));
                self.open_menu(x, self.floor() - GAP, entries)
            }
            Action::Clicked(id) => match find(self, id) {
                Some(w) if w.focused => self.control(w.id, "minimize"),
                Some(w) => self.control(w.id, "activate"),
                None => Ok(()),
            },
            Action::Menu(id) => {
                let Some(w) = find(self, id) else { return Ok(()) };
                let x = self.panel_x(id);
                let front = if w.minimized {
                    ("Show", Do::Control(w.id, "activate"))
                } else {
                    ("Minimize", Do::Control(w.id, "minimize"))
                };
                let size = if w.maximized { "Restore size" } else { "Maximize" };
                let entries = vec![front, (size, Do::Control(w.id, "maximize")), ("Close", Do::Control(w.id, "close"))];
                self.open_menu(x, self.floor() - GAP, entries)
            }
            _ => Ok(()),
        }
    }

    fn background_action(&mut self, action: Action) -> Result<()> {
        let app = |d: &Desktop, id: Id| d.pins.iter().find(|p| p.0 == id).map(|p| p.1.clone());
        match action {
            Action::Clicked(id) => {
                let twice = self.clicked.take().is_some_and(|(last, at)| last == id && at.elapsed() < DOUBLE_CLICK);
                if !twice {
                    self.clicked = Some((id, Instant::now()));
                } else if let Some(app) = app(self, id) {
                    self.start(&app)?;
                }
                Ok(())
            }
            Action::Menu(id) => {
                let Some(app) = app(self, id) else { return Ok(()) };
                let r = self.s.ui(self.background).rect(id);
                let entries = vec![("Open", Do::Start(app.clone())), ("Remove from desktop", Do::Pin(app, false))];
                self.open_menu((r.x + r.w) as i32, (r.y + r.h) as i32, entries)
            }
            _ => Ok(()),
        }
    }

    fn key(&mut self, window: u32, key: Key) -> Result<()> {
        if self.launcher.as_ref().is_some_and(|l| l.window == window) {
            match key {
                Key::Escape => self.close_launcher()?,
                Key::Down => self.choose(1),
                Key::Up => self.choose(-1),
                Key::PageDown => self.choose(8),
                Key::PageUp => self.choose(-8),
                _ => {}
            }
        } else if let Some(m) = self.menu.as_ref().filter(|m| m.window == window) {
            let n = m.entries.len();
            let ui = self.s.ui(window);
            let at = m.entries.iter().position(|e| Some(e.0) == ui.focused()).unwrap_or(0);
            match key {
                Key::Escape => self.close_menu()?,
                Key::Down => ui.focus(Some(m.entries[(at + 1) % n].0)),
                Key::Up => ui.focus(Some(m.entries[(at + n - 1) % n].0)),
                _ => {}
            }
        }
        Ok(())
    }

    /// Menus and the launcher close when the user turns to something else.
    fn left(&mut self, pressed_on: Option<u32>) -> Result<()> {
        // The button that opens the launcher also closes it.
        let of_launcher = [Some(self.panel.window), self.menu.as_ref().map(|m| m.window)].contains(&pressed_on);
        if !of_launcher && self.launcher.as_ref().is_some_and(|l| Some(l.window) != pressed_on) {
            self.close_launcher()?;
        }
        if self.menu.as_ref().is_some_and(|m| Some(m.window) != pressed_on) {
            self.close_menu()?;
        }
        Ok(())
    }

    fn run(&mut self) -> Result<()> {
        self.s.ready()?;
        loop {
            // Until the next minute, or a notification has been there long enough.
            let minute = Duration::from_secs(60 - bwos::local_time().second.min(59) as u64);
            let clock = self.fixed_clock.is_none().then(|| Instant::now() + minute);
            let until = self.toasts.iter().map(|t| t.until).chain(clock).min();
            match self.s.next(until)? {
                News::Action(w, a) => self.action(w, a)?,
                News::Key(w, k) => self.key(w, k)?,
                News::Press(w) => self.left(Some(w))?,
                News::Focus(w, false) => {
                    let menu = self.menu.as_ref().map(|m| m.window);
                    // A menu of the launcher leaves it open.
                    if menu == Some(w) || menu.is_none() && self.launcher.as_ref().is_some_and(|l| l.window == w) {
                        self.close_menu()?;
                        self.close_launcher()?;
                    }
                }
                News::Focus(..) => {}
                News::Close(w) => {
                    if self.launcher.as_ref().is_some_and(|l| l.window == w) {
                        self.close_launcher()?;
                    } else if self.menu.as_ref().is_some_and(|m| m.window == w) {
                        self.close_menu()?;
                    }
                }
                News::System(e) => self.system(e)?,
                News::Call(c) => self.call(c)?,
                News::Time => {}
            }
            self.show_time();
            let now = Instant::now();
            self.drop_toasts(|t| t.until <= now)?;
        }
    }
}

fn run() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let clock = match (args.next().as_deref(), args.next()) {
        (None, _) => None,
        (Some("--clock"), Some(text)) => Some(text),
        _ => return Err(std::io::Error::other("usage: bw-shell [--clock TEXT]")),
    };
    let mut s = Session::new(CSS)?;
    // Sent before anything else.
    let screen = loop {
        if let News::System(SystemEvent::Screen { width, height }) = s.next(None)? {
            break (width, height);
        }
    };
    Desktop::new(s, screen, clock)?.run()
}

fn main() -> Result<()> {
    bwbus::until_session_ends(run())
}
