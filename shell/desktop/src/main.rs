// SPDX-License-Identifier: MIT
//! The desktop: background and icons, panels and an editor for them, launcher,
//! menus, Alt+Tab, and notifications.
//!
//!     bw-shell [--remember NAME] [--clock TEXT]
//!
//! With `--remember`, apps that were open in the last session with that name open again,
//! if the user wants that. `--clock` shows this text in place of the time, for tests.
//!
//! It is an ordinary program with the `shell` grant, called `shell` in the
//! session file. If it fails, windows and shortcuts keep working without it.
//! Bus methods, for any program:
//!
//! - `notify {title, text, seconds, id}`: show a message for a while, 6 seconds
//!   if not given. With an `id`, a number, it replaces the caller's earlier one
//!   with the same `id`.
//!   With `actions`, a list of up to 4 `{name, label}`, there are buttons for them.
//!   The one called `default` is for a click on the text. The caller is then told
//!   what became of it: `notification-done {id, how, action}`, where `how` is
//!   `chosen`, `dismissed` or `expired`. If the user chooses something, the newest
//!   window of `app` comes to the front, if that is given.
//! - `close-notification {id}`
//! - `ask-permission {id, process, what}`: ask the user whether the app of this process may do something that
//!   systemb's `may` says to ask about. `id` is a number of the caller's choice, which is told what came of it:
//!   `permission-answer {id, allow}`. With `clipboard`, `keys`, `awake` and `notifications` as `what`.
//! - `screenshot {id, process, choose}`: a picture of the screen for the app of this process, if the user allows it.
//!   With `choose`, they choose the part. Then comes `screenshot-done {id, path}`, without a path if there is none.
//!   `forget-screenshot {id}` when it isn't wanted any more.
//! - `tray-set {id, title, attention, icon, width, height}`: show an icon in the
//!   tray, or change it. `id` is a number of the caller's choice. `icon` is the
//!   path of a PNG file. Or else shared memory comes along, with the pixels as
//!   0xAARRGGBB, premultiplied. It goes with `tray-remove {id}` and when the
//!   caller leaves the bus. The shell calls back, without waiting:
//!   `tray-click {id, menu, x, y}`, where `menu` means the right button, and the
//!   place is that of the icon on screen.
//! - `tray-menu {id, entries}`: in answer to a click, open a menu there. Entries
//!   are `{name, id, enabled, on, round, entries}`. One without a name is a line.
//!   `on` puts a mark on it, or shows that there could be one; a dot if `round`.
//!   With `entries`, it leads to more. Then follows `tray-choose {id, entry}`.
//! - `settings-changed`: read the settings file again.
//! - `tell-settings`: call the caller's `settings-changed` after that, each time.
//! - `apps-changed`: ask systemb for the apps again.
mod editor;
mod icons;
mod memory;
mod panels;
mod questions;
mod shots;
mod terminal;
mod tray;
mod update;

use bw_app::panels::Part;
use bw_app::settings::DesktopIcons;
use bw_app::{
    map, Action, Align, Call, Id, Image, Key, Level, Monitors, News, Session, Settings, Shell, SystemEvent, Ui, Value,
    CAPS_LOCK, NUM_LOCK, SCROLL_LOCK,
};
use bwbus::shortcuts::{self, Chord, Wanted};
use editor::Editor;
use icons::{Icons, Picture};
use memory::Memory;
use panels::{Area, Panel, Spot};
use questions::{Questions, Said};
use shots::Shots;
use std::collections::BTreeSet;
use std::io::{ErrorKind, Result};
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};
use tray::{Icon, Tray};
use update::Updates;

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
    /// The number of its own icon, or 0
    icon: u32,
    title: String,
    app: String,
    focused: bool,
    minimized: bool,
    maximized: bool,
    /// Those that were opened later have more.
    order: u32,
    /// It shares the room with others, instead of floating above them.
    tiled: bool,
    /// The number of its monitor.
    monitor: usize,
    /// It is on a workspace that is shown.
    shown: bool,
}

/// The workspaces of a monitor.
#[derive(Clone, Default, PartialEq)]
struct Spaces {
    /// Counted from 1.
    shown: usize,
    /// Whether the windows on that one are tiles.
    tiled: bool,
    /// Whether there are windows on each, and one of them wants to be looked at.
    all: Vec<(bool, bool)>,
}

/// What an entry of a menu does.
#[derive(Clone)]
enum Do {
    Control(u32, &'static str),
    /// Take a window to a workspace, counted from 1.
    Take(u32, usize),
    /// Have the windows on a monitor as tiles, or not.
    Tile(usize, bool),
    Start(String),
    /// Show this app on the desktop, or don't.
    Pin(String, bool),
    /// Put this app on a panel.
    Place(String),
    /// Take a part off a panel.
    Unplace(usize, usize),
    Edit,
    Lock,
    /// Go on as the installed version, without ending the session.
    Update,
    AudioMute,
    AskToLogOut,
    LogOut,
    /// Tell a program that this entry was chosen in the menu of its icon.
    Choose(Icon, i64),
    /// The last of these menus, which all lead to the next.
    Open(Vec<Rc<Vec<Entry>>>),
    Nothing,
}

/// An entry of a menu.
#[derive(Clone)]
struct Entry {
    name: String,
    what: Do,
    enabled: bool,
    /// What is in front of it. Some if there can be a mark.
    mark: Option<&'static str>,
    /// Show that it leads to another menu.
    more: bool,
}

impl Entry {
    fn new(name: &str, what: Do) -> Entry {
        Entry { name: name.into(), what, enabled: true, mark: None, more: false }
    }
}

struct Launcher {
    window: u32,
    x: i32,
    y: i32,
    entry: Id,
    list: Id,
    /// What is shown, and its place in the list of apps.
    rows: Vec<(Id, usize)>,
    chosen: usize,
}

struct Menu {
    window: u32,
    entries: Vec<(Id, Do)>,
    volume: Option<Id>,
    audio_label: Option<Id>,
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
    /// The names of actions, and what to click for them.
    actions: Vec<(Id, String)>,
    /// Whether the sender wants to know what becomes of it.
    tells: bool,
    app: String,
    until: Instant,
}

/// What a program wants to be shown.
#[derive(Default)]
struct Message<'a> {
    key: Option<(String, i64)>,
    title: &'a str,
    body: &'a str,
    seconds: u64,
    app: String,
    /// Names and labels.
    actions: Option<Vec<(String, String)>>,
}

struct Background {
    window: u32,
    area: Area,
    /// In this size.
    wallpaper: Option<Image>,
}

struct Desktop {
    /// Programs that want to know when the settings change.
    listeners: Vec<String>,
    /// Says where the keys of a layout are.
    keyboard: Option<bw_app::keyboard::Keyboard>,
    s: Session,
    monitors: Monitors,
    /// The main one, which has the icons and what comes by itself.
    screen: Area,
    fixed_clock: Option<String>,
    icons: Icons,
    apps: Vec<App>,
    windows: Vec<Info>,
    /// For each monitor.
    spaces: Vec<Spaces>,
    /// The same.
    backgrounds: Vec<Background>,
    /// Icons on the desktop, with their windows.
    pins: Vec<(u32, Id, String)>,
    /// The last one clicked, for double clicks.
    clicked: Option<(u32, Id, Instant)>,
    /// The picture that was asked for, and whether it can be shown.
    wallpaper: Option<(String, bool)>,
    panels: Vec<Panel>,
    /// What they leave to windows, for each monitor.
    work: Vec<Area>,
    /// The same without those that hide, for what must not be behind one.
    clear: Vec<Area>,
    editor: Option<Editor>,
    launcher: Option<Launcher>,
    menu: Option<Menu>,
    /// Where the last one opened.
    spot: Spot,
    switcher: Option<Switcher>,
    toasts: Vec<Toast>,
    tray: Tray,
    shots: Shots,
    questions: Questions,
    memory: Memory,
    updates: Updates,
}

/// Pixels that came in answer to a call.
fn picture(mut handles: Vec<bwos::Handle>, w: u32, h: u32) -> Result<Option<Image>> {
    let (w, h) = (w as usize, h as usize);
    let Some(handle) = handles.pop() else { return Ok(None) };
    let memory = bwos::SharedMemory::open(handle, bwos::Access::ReadOnly)?;
    if memory.words() < w * h {
        return Ok(None);
    }
    let mut pixels = vec![0; w * h];
    memory.copy_out(0, &mut pixels);
    Ok(Image::new(w, h, pixels))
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

/// Those of a monitor, as the compositor lists them.
fn spaces_of(row: &Value) -> &[Value] {
    row.get("workspaces").and_then(Value::list).unwrap_or_default()
}

fn flag(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::bool).unwrap_or(false)
}

fn number(v: &Value, key: &str) -> u32 {
    v.get(key).and_then(Value::int).and_then(|i| u32::try_from(i).ok()).unwrap_or(0)
}

impl Desktop {
    fn audio_status() -> Option<(u8, bool)> {
        let out = Command::new("wpctl").args(["get-volume", "@DEFAULT_AUDIO_SINK@"]).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let line = String::from_utf8_lossy(&out.stdout);
        let mut words = line.split_whitespace();
        words.next()?;
        let volume = (words.next()?.parse::<f64>().ok()? * 100.0).round().clamp(0.0, 150.0) as u8;
        Some((volume, line.contains("[MUTED]")))
    }

    fn audio_text(status: Option<(u8, bool)>) -> String {
        match status {
            None => "Volume unavailable (wpctl)".into(),
            Some((_, true)) => "Muted".into(),
            Some((v, false)) => format!("Volume: {v}%"),
        }
    }

    fn audio_set(args: &[&str]) -> Result<()> {
        match Command::new("wpctl").args(args).status() {
            Ok(status) if status.success() => Ok(()),
            Ok(_) => {
                eprintln!("shell: wpctl failed");
                Ok(())
            }
            Err(e) => {
                eprintln!("shell: can't run wpctl: {e}");
                Ok(())
            }
        }
    }

    fn open_audio(&mut self, spot: Spot) -> Result<()> {
        self.close_menu()?;
        let status = Self::audio_status();
        let window = self.s.open("Audio (CRUDE)", 260, 160)?;
        let ui = self.s.ui(window);
        ui.set_class(ui.root(), "menu", true);
        ui.set_class(ui.root(), "audio", true);
        let page = ui.column(8.0);
        ui.add(ui.root(), page);
        let title = ui.text("Audio · CRUDE");
        ui.add(page, title);
        let value = Self::audio_text(status);
        let label = ui.text(&value);
        ui.add(page, label);
        let slider = ui.slider(0.0, 150.0, 1.0, status.map_or(50.0, |(v, _)| v as f64));
        ui.set_label(slider, "Volume");
        ui.set_enabled(slider, status.is_some());
        ui.add(page, slider);
        let row = ui.row(8.0);
        let mute = ui.button(if status.is_some_and(|(_, m)| m) { "Unmute" } else { "Mute" });
        ui.set_label(mute, "Toggle mute");
        ui.add(row, mute);
        ui.add(page, row);
        let (_, (w, h)) = ui.wanted_size();
        let (x, y) = self.centered_corner(spot, (w as i32, h as i32));
        self.s.place(window, Shell { level: Level::Overlay, x, y, keyboard: true, hides: 0, held: false })?;
        self.menu =
            Some(Menu { window, entries: vec![(mute, Do::AudioMute)], volume: Some(slider), audio_label: Some(label) });
        self.spot = spot;
        Ok(())
    }
    fn new(s: Session, monitors: Monitors, fixed_clock: Option<String>, memory: Memory) -> Result<Desktop> {
        let screen = Area::from(monitors.main().place());
        let mut d = Desktop {
            listeners: vec![],
            keyboard: bw_app::keyboard::Keyboard::new().ok(),
            s,
            monitors,
            screen,
            fixed_clock,
            icons: Icons::default(),
            apps: vec![],
            windows: vec![],
            spaces: vec![],
            backgrounds: vec![],
            pins: vec![],
            clicked: None,
            wallpaper: None,
            panels: vec![],
            work: vec![screen],
            clear: vec![screen],
            editor: None,
            launcher: None,
            menu: None,
            spot: Spot::Above(0, 0),
            switcher: None,
            toasts: vec![],
            tray: Tray::default(),
            shots: Shots::default(),
            questions: Questions::default(),
            memory,
            updates: Updates::default(),
        };
        d.tell_habits()?;
        d.read_apps()?;
        d.place_backgrounds()?;
        d.show_background()?;
        d.build_panels()?;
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
                icon: number(w, "icon"),
                title: text(w, "title"),
                app: text(w, "app"),
                focused: flag(w, "focused"),
                minimized: flag(w, "minimized"),
                maximized: flag(w, "maximized"),
                order: number(w, "order"),
                tiled: flag(w, "tiled"),
                monitor: number(w, "monitor") as usize,
                shown: flag(w, "shown"),
            })
            .collect();
        self.read_icons()?;
        let Some((rows, _)) = soft(self.s.call("compositor", "workspaces", map([])))? else { return Ok(()) };
        let one = |s: &Value| (flag(s, "used"), flag(s, "calls"));
        let row = |r: &Value| Spaces {
            shown: number(r, "shown") as usize,
            tiled: spaces_of(r).get(number(r, "shown").saturating_sub(1) as usize).is_some_and(|s| flag(s, "tiled")),
            all: spaces_of(r).iter().map(one).collect(),
        };
        self.spaces = rows.list().unwrap_or_default().iter().map(row).collect();
        Ok(())
    }

    /// Get those that windows have of their own, if they are new.
    fn read_icons(&mut self) -> Result<()> {
        let all: Vec<(u32, u32)> = self.windows.iter().filter(|w| w.icon != 0).map(|w| (w.id, w.icon)).collect();
        self.icons.keep(&all.iter().map(|(_, icon)| *icon).collect::<Vec<_>>());
        for (id, icon) in all {
            if self.icons.knows(icon) {
                continue;
            }
            // It may be closed by now.
            let body = map([("id", (id as i64).into())]);
            let Some((about, handles)) = soft(self.s.call("compositor", "icon", body))? else { continue };
            let side = number(&about, "side");
            // Or have another one, which comes with the next change.
            if let Some(image) = picture(handles, side, side)?.filter(|_| number(&about, "icon") == icon) {
                self.icons.learn(icon, image);
            }
        }
        Ok(())
    }

    /// Name and icon for a window.
    fn app_of(&self, w: &Info) -> (String, Picture) {
        let own = if self.icons.knows(w.icon) { w.icon } else { 0 };
        let app = self.apps.iter().find(|a| a.id.eq_ignore_ascii_case(&w.app));
        let name = match app {
            Some(a) => &a.name,
            None if w.app.is_empty() => &w.title,
            None => &w.app,
        };
        (name.clone(), Picture { own, path: app.map(|a| a.icon.clone()).unwrap_or_default() })
    }

    // The background.

    /// One for each monitor.
    fn place_backgrounds(&mut self) -> Result<()> {
        let areas: Vec<Area> = self.monitors.all().iter().map(|m| Area::from(m.place())).collect();
        for b in self.backgrounds.drain(areas.len().min(self.backgrounds.len())..) {
            self.s.close(b.window)?;
        }
        for (i, area) in areas.into_iter().enumerate() {
            let (w, h) = (area.w as u32, area.h as u32);
            if i == self.backgrounds.len() {
                let window = self.s.open("Desktop", w, h)?;
                self.backgrounds.push(Background { window, area: Area::default(), wallpaper: None });
            }
            let Background { window, area: old, .. } = self.backgrounds[i];
            if old == area {
                continue;
            }
            if old != Area::default() && (old.w, old.h) != (area.w, area.h) {
                self.s.resize(window, w, h)?;
            }
            self.s.place(
                window,
                Shell { level: Level::Desktop, x: area.x, y: area.y, keyboard: false, hides: 0, held: false },
            )?;
            self.backgrounds[i].area = area;
        }
        // Read the picture again, for the right sizes.
        self.wallpaper = None;
        Ok(())
    }

    fn show_background(&mut self) -> Result<()> {
        let path = self.s.settings().wallpaper.clone();
        if self.wallpaper.as_ref().map(|w| &w.0) != Some(&path) {
            // The old one stays until the new one is there.
            let sizes: BTreeSet<_> = self.backgrounds.iter().map(|b| (b.area.w as u32, b.area.h as u32)).collect();
            for (w, h) in sizes.into_iter().filter(|_| !path.is_empty()) {
                self.s.read_picture(&path, w, h)?;
            }
            let good = !path.is_empty();
            if !good {
                self.backgrounds.iter_mut().for_each(|b| b.wallpaper = None);
            }
            self.wallpaper = Some((path, good));
        }
        // Black until then, not the theme's background for a moment.
        let expected = self.wallpaper.as_ref().is_some_and(|w| w.1);
        for b in &self.backgrounds {
            let ui = self.s.ui(b.window);
            let root = ui.root();
            ui.set_class(root, "desktop", true);
            ui.set_class(root, "wallpaper", b.wallpaper.is_some() || expected);
            ui.set_backdrop(root, b.wallpaper.clone());
        }
        self.show_icons();
        Ok(())
    }

    /// The wallpaper was read, for all monitors of this size.
    fn use_wallpaper(&mut self, path: String, size: (u32, u32), image: Option<Image>) {
        let Some((_, good)) = self.wallpaper.as_mut().filter(|w| w.0 == path) else { return };
        *good = image.is_some();
        if image.is_none() {
            eprintln!("shell: can't read the wallpaper {path}");
        }
        for b in self.backgrounds.iter_mut().filter(|b| (b.area.w as u32, b.area.h as u32) == size) {
            b.wallpaper = image.clone();
            let ui = self.s.ui(b.window);
            let root = ui.root();
            ui.set_class(root, "wallpaper", image.is_some());
            ui.set_backdrop(root, image.clone());
        }
    }

    fn show_icons(&mut self) {
        self.pins.clear();
        let shown = match self.s.settings().desktop_icons {
            DesktopIcons::Nowhere => 0,
            DesktopIcons::Main => 1,
            DesktopIcons::All => self.backgrounds.len(),
        };
        for monitor in 0..self.backgrounds.len() {
            let ui = self.s.ui(self.backgrounds[monitor].window);
            ui.clear(ui.root());
            if monitor < shown {
                self.show_icons_on(monitor);
            }
        }
    }

    fn show_icons_on(&mut self, monitor: usize) {
        let desktop = self.s.settings().desktop.clone();
        let Background { window, area, .. } = self.backgrounds[monitor];
        // The panels of a new monitor come after this, and then it is done again.
        let work = self.work.get(monitor).copied().unwrap_or(area);
        let ui = self.s.ui(window);
        let root = ui.root();
        let (beside, above) = (work.x - area.x, work.y - area.y);
        // Clear of the panels.
        let room = |ui: &mut Ui, w: i32, h: i32| ui.image(Image::new(1, 1, vec![0]).unwrap(), w as f32, h as f32);
        if above > 0 {
            let above = room(ui, 1, above);
            ui.add(root, above);
        }
        let columns = ui.row(4.0);
        if beside > 0 {
            let beside = room(ui, beside, 1);
            ui.add(columns, beside);
        }
        ui.add(root, columns);
        // Columns from the top left, as many as it takes.
        let rows = ((work.h - 40).max(0) / 110).max(1) as usize;
        let pinned: Vec<&App> = desktop.iter().filter_map(|id| self.apps.iter().find(|a| a.id == *id)).collect();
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
                self.pins.push((window, button, app.id.clone()));
            }
        }
    }

    // The launcher.

    /// By its button on a panel, if there is one.
    fn open_launcher(&mut self, by: Option<Spot>) -> Result<()> {
        self.close_menu()?;
        self.read_apps()?;
        // On the monitor that the user is at, by its button if there is one.
        let monitor = if by.is_some() { 0 } else { self.pointer_monitor()? };
        let button = self
            .panels
            .iter()
            .enumerate()
            .filter(|(_, p)| p.monitor == monitor)
            .find_map(|(i, p)| Some((i, p.views.iter().find(|v| v.part == Part::Launcher)?.id)));
        let by = by.or_else(|| button.map(|(i, id)| self.beside(i, id)));
        let room = by.map_or(self.clear[monitor], |spot| self.clear_at(spot));
        let height = 440.min((room.h - 2 * GAP).max(100) as u32);
        let width = 380.min(room.w as u32);
        let (w, h) = (width as i32, height as i32);
        let (x, y) = match by {
            Some(spot) => self.corner(spot, (w, h)),
            None => (room.x + (room.w - w) / 2, room.y + (room.h - h) / 2),
        };
        let window = self.s.open("Launcher", width, height)?;
        self.s.place(window, Shell { level: Level::Overlay, x, y, keyboard: true, hides: 0, held: false })?;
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
        self.launcher = Some(Launcher { window, x, y, entry, list, rows: vec![], chosen: 0 });
        self.search();
        Ok(())
    }

    fn pointer_monitor(&mut self) -> Result<usize> {
        let Some((rows, _)) = soft(self.s.call("compositor", "workspaces", map([])))? else { return Ok(0) };
        let at = rows.list().unwrap_or_default().iter().position(|r| flag(r, "pointer"));
        Ok(at.filter(|m| *m < self.clear.len()).unwrap_or(0))
    }

    fn close_launcher(&mut self) -> Result<()> {
        self.launcher.take().map_or(Ok(()), |l| self.s.close(l.window))
    }

    /// Show what matches the text.
    fn search(&mut self) {
        let Some(l) = &mut self.launcher else { return };
        let ui = self.s.ui(l.window);
        let wanted = ui.text_of(l.entry).trim().to_lowercase();
        let query = ui.text_of(l.entry).trim().to_string();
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
            let none = ui.text(if query.is_empty() {
                if self.apps.is_empty() {
                    "No apps"
                } else {
                    "Nothing found"
                }
            } else {
                "Run command"
            });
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
                self.notify(&format!("Can't start {}", app.name), &format!("{reason}."), 10)
            }
            r => r.map(drop),
        }
    }

    // Menus.

    fn open_menu(&mut self, spot: Spot, entries: Vec<(&str, Do)>) -> Result<()> {
        self.show_menu(spot, &entries.into_iter().map(|(name, what)| Entry::new(name, what)).collect::<Vec<_>>())
    }

    fn show_menu(&mut self, spot: Spot, entries: &[Entry]) -> Result<()> {
        self.close_menu()?;
        self.tray.asked = None;
        let window = self.s.open("Menu", 1, 1)?;
        let room = self.clear_at(spot).h;
        let ui = self.s.ui(window);
        ui.set_class(ui.root(), "menu", true);
        let page = ui.column(0.0);
        ui.set_expand(page, true, false);
        let mut list = vec![];
        let marks = entries.iter().any(|e| e.mark.is_some());
        for e in entries {
            if e.name.is_empty() {
                let line = ui.row(0.0);
                ui.set_class(line, "line", true);
                ui.add(page, line);
                continue;
            }
            let button = ui.empty_button(bw_app::Press::Click);
            let inside = ui.row(8.0);
            ui.set_expand(inside, true, false);
            if marks {
                let mark = ui.text(e.mark.unwrap_or_default());
                ui.set_class(mark, "mark", true);
                ui.add(inside, mark);
            }
            let label = ui.text(&e.name);
            ui.set_expand(label, true, false);
            ui.add(inside, label);
            if e.more {
                let more = ui.text("›");
                ui.add(inside, more);
            }
            ui.set_label(button, &e.name);
            ui.add(button, inside);
            ui.add(page, button);
            ui.set_enabled(button, e.enabled);
            if e.enabled {
                list.push((button, e.what.clone()));
            }
        }
        let scroll = ui.scroll();
        ui.set_expand(scroll, true, true);
        ui.add(scroll, page);
        ui.add(ui.root(), scroll);
        let (_, (w, h)) = ui.wanted_size();
        let h = h.min((room - 2 * GAP).max(100) as f32);
        ui.focus(list.first().map(|e| e.0));
        let w = w.max(150.0);
        self.s.resize(window, w as u32, h as u32)?;
        let (x, y) = self.corner(spot, (w as i32, h as i32));
        self.s.place(window, Shell { level: Level::Overlay, x, y, keyboard: true, hides: 0, held: false })?;
        self.menu = Some(Menu { window, entries: list, volume: None, audio_label: None });
        self.spot = spot;
        Ok(())
    }

    fn close_menu(&mut self) -> Result<()> {
        self.menu.take().map_or(Ok(()), |m| self.s.close(m.window))
    }

    fn carry_out(&mut self, what: Do) -> Result<()> {
        match what {
            Do::Control(id, action) => self.control(id, action),
            Do::Take(id, to) => {
                let body = map([("id", (id as i64).into()), ("workspace", (to as i64).into())]);
                soft(self.s.call("compositor", "move-to-workspace", body)).map(drop)
            }
            Do::Start(id) => self.start(&id),
            Do::Pin(id, on) => self.save_settings(|s| {
                s.desktop.retain(|a| *a != id);
                if on {
                    s.desktop.push(id);
                }
            }),
            Do::Place(id) => self.save_settings(|s| {
                // After the launcher's button, where it was found.
                let place = |p: &bw_app::panels::Panel| p.parts.iter().position(|x| *x == Part::Launcher);
                let at = s.panels.iter().enumerate().find_map(|(i, p)| Some((i, place(p)? + 1))).unwrap_or((0, 0));
                if let Some(p) = s.panels.get_mut(at.0).filter(|p| p.has_room()) {
                    p.parts.insert(at.1, Part::App(id));
                }
            }),
            Do::Unplace(panel, at) => self.save_settings(|s| {
                if let Some(p) = s.panels.get_mut(panel).filter(|p| matches!(p.parts.get(at), Some(Part::App(_)))) {
                    p.parts.remove(at);
                }
            }),
            Do::Tile(monitor, tiled) => {
                let body = map([("monitor", (monitor as i64).into()), ("tiled", tiled.into())]);
                soft(self.s.call("compositor", "tile", body)).map(drop)
            }
            Do::Edit => self.open_editor(),
            Do::Lock => match self.s.call("compositor", "lock", map([])) {
                Err(e) if e.kind() == ErrorKind::Other => {
                    eprintln!("shell: can't lock the screen: {e}");
                    let why = "No program is running that could ask for the password. The session's log may say why.";
                    self.notify("The screen can't be locked", why, 8)
                }
                r => r.map(drop),
            },
            Do::AskToLogOut => {
                let entries = vec![("Stay", Do::Nothing), ("Close everything and log out", Do::LogOut)];
                self.open_menu(self.spot, entries)
            }
            Do::Update => soft(self.s.call("systemb", "update", map([]))).map(drop),
            Do::AudioMute => Self::audio_set(&["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"]),
            Do::LogOut => self.log_out(),
            Do::Choose(icon, entry) => {
                let body = map([("id", icon.id.into()), ("entry", entry.into())]);
                self.s.post(&icon.owner, "tray-choose", body)
            }
            Do::Open(path) => self.open_path(self.spot, path),
            Do::Nothing => Ok(()),
        }
    }

    fn save_settings(&mut self, change: impl FnOnce(&mut Settings)) -> Result<()> {
        // The settings window may have changed something since.
        let mut settings = Settings::load();
        change(&mut settings);
        if let Err(e) = settings.save() {
            self.notify("Can't save the settings", &e.to_string(), 10)?;
        }
        self.use_settings(settings)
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
        let Some((size, handles)) = soft(self.s.call("compositor", "thumbnail", body))? else { return Ok(None) };
        picture(handles, number(&size, "width"), number(&size, "height"))
    }

    /// Show the page with this window.
    fn open_switcher(&mut self, id: u32) -> Result<()> {
        let window = self.s.open("Switcher", 1, 1)?;
        let columns = ((self.work[0].w as usize).saturating_sub(60) / (THUMBNAIL.0 as usize + 24)).max(1);
        let rows = (self.work[0].h as usize / (THUMBNAIL.1 as usize + 60)).max(1);
        // The one in use, then those in front, like Alt+Tab goes through them.
        let mut list: Vec<Info> = self.windows.iter().rev().filter(|w| w.shown).cloned().collect();
        list.sort_by_key(|w| !w.focused);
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
                let icon = self.icons.of_window(ui, &name, &icon, 20);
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
        let (x, y) =
            (self.work[0].x + (self.work[0].w - w as i32) / 2, self.work[0].y + (self.work[0].h - h as i32) / 2);
        self.s.place(window, Shell { level: Level::Overlay, x, y, keyboard: false, hides: 0, held: false })?;
        self.switcher = Some(Switcher { window, tiles });
        Ok(())
    }

    // Notifications.

    fn notify(&mut self, title: &str, body: &str, seconds: u64) -> Result<()> {
        self.show_message(Message { title, body, seconds, ..Default::default() })
    }

    /// A window gets all keys, also those of our shortcuts, or not any more.
    fn tell_keys(&mut self, id: u32, on: bool) -> Result<()> {
        self.read_windows()?;
        let Some(w) = self.windows.iter().find(|w| w.id == id) else { return Ok(()) };
        let app = self.apps.iter().find(|a| a.id.eq_ignore_ascii_case(&w.app));
        let name = app.map(|a| a.name.clone()).unwrap_or_else(|| w.title.clone());
        let keys = self.keys_of("keys");
        let (title, body) = match (on, keys) {
            (true, Some(k)) => (
                format!("{name} gets all keys"),
                format!("Shortcuts such as Alt+Tab don't work in it. Press {k} to have them back."),
            ),
            (true, None) => (format!("{name} gets all keys"), "Shortcuts such as Alt+Tab don't work in it.".into()),
            (false, Some(k)) => ("Shortcuts work again".into(), format!("Press {k} to give all keys to {name}.")),
            (false, None) => return Ok(()),
        };
        // The next one takes the place of this one.
        let key = Some(("compositor".into(), id.into()));
        self.show_message(Message { key, title: &title, body: &body, seconds: 8, ..Default::default() })
    }

    fn show_message(&mut self, m: Message) -> Result<()> {
        let Message { key, title, body, seconds, app, actions } = m;
        let (tells, offers) = (actions.is_some(), actions.unwrap_or_default());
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
        let body = (!body.is_empty()).then(|| ui.paragraph(&cut(body, 400)));
        let mut actions = vec![];
        if let Some((name, label)) = offers.iter().find(|o| o.0 == "default") {
            let area = ui.empty_button(bw_app::Press::Click);
            ui.set_class(area, "flat", true);
            ui.set_label(area, if label.is_empty() { title } else { label });
            ui.set_expand(area, true, false);
            let inside = ui.column(4.0);
            ui.set_expand(inside, true, false);
            ui.add(inside, heading);
            body.into_iter().for_each(|b| ui.add(inside, b));
            ui.add(area, inside);
            ui.add(top, area);
            ui.set_align(button, Align::Fill, Align::Start);
            ui.add(top, button);
            ui.add(page, top);
            actions.push((area, name.clone()));
        } else {
            ui.add(top, heading);
            ui.add(top, button);
            ui.add(page, top);
            body.into_iter().for_each(|b| ui.add(page, b));
        }
        let others: Vec<_> = offers.iter().filter(|o| o.0 != "default" && !o.1.is_empty()).take(3).collect();
        if !others.is_empty() {
            let row = ui.row(6.0);
            for (name, label) in others {
                let b = ui.button(&cut(label, 30));
                ui.set_expand(b, true, false);
                ui.add(row, b);
                actions.push((b, name.clone()));
            }
            ui.add(page, row);
        }
        let height = ui.height_for(TOAST_WIDTH as f32);
        self.s.resize(window, TOAST_WIDTH, height as u32)?;
        let new =
            Toast { window, key, button, actions, tells, app, until: Instant::now() + Duration::from_secs(seconds) };
        match self.toasts.iter_mut().find(|t| new.key.is_some() && t.key == new.key) {
            Some(old) => {
                let old = std::mem::replace(old, new);
                self.s.close(old.window)?;
            }
            None => self.toasts.push(new),
        }
        if self.toasts.len() > MAX_TOASTS {
            let old = self.toasts.remove(0);
            self.s.close(old.window)?;
            self.tell_sender(&old, "expired", "")?;
        }
        self.place_toasts()
    }

    fn place_toasts(&mut self) -> Result<()> {
        let mut y = self.work[0].y + GAP;
        for t in &self.toasts {
            let (w, h) = self.s.size(t.window);
            let x = self.work[0].right() - w as i32 - GAP;
            self.s.place(t.window, Shell { level: Level::Overlay, x, y, keyboard: false, hides: 0, held: false })?;
            y += h as i32 + GAP;
        }
        Ok(())
    }

    fn tell_sender(&mut self, t: &Toast, how: &str, action: &str) -> Result<()> {
        let Some((sender, id)) = t.key.as_ref().filter(|_| t.tells) else { return Ok(()) };
        let body = map([("id", (*id).into()), ("how", how.into()), ("action", action.into())]);
        self.s.post(sender, "notification-done", body)
    }

    /// The user clicked on something in a notification.
    fn toast_clicked(&mut self, window: u32, id: Id) -> Result<()> {
        let Some(at) = self.toasts.iter().position(|t| t.window == window) else { return Ok(()) };
        let action = self.toasts[at].actions.iter().find(|a| a.0 == id).map(|a| a.1.clone());
        if action.is_none() && self.toasts[at].button != id {
            return Ok(());
        }
        let t = self.toasts.remove(at);
        self.s.close(t.window)?;
        self.place_toasts()?;
        let Some(action) = action else { return self.tell_sender(&t, "dismissed", "") };
        self.tell_sender(&t, "chosen", &action)?;
        let its = self.windows.iter().filter(|w| !t.app.is_empty() && w.app.eq_ignore_ascii_case(&t.app));
        match its.max_by_key(|w| w.order).map(|w| w.id) {
            Some(w) => self.control(w, "activate"),
            None => Ok(()),
        }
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
        // It may be about something that is gone now.
        self.stop_dragging()?;
        let other_apps = settings.xdg_apps != self.s.settings().xdg_apps;
        self.s.apply(settings)?;
        if other_apps {
            // We hear about it when they are there.
            soft(self.s.call("systemb", "find-apps", map([])))?;
        }
        self.memory.changed();
        self.tell_habits()?;
        self.show_background()?;
        self.build_panels()?;
        self.listeners.iter().try_for_each(|l| self.s.post(l, "settings-changed", map([])))?;
        self.show_editor()
    }

    /// What the compositor does itself, but the user chooses.
    fn tell_habits(&mut self) -> Result<()> {
        let s = self.s.settings();
        // Layouts can have them elsewhere, or have something else there.
        let key = |lock| Value::from(self.keyboard.as_ref().map_or(0, |k| k.lock_key(lock)) as i64);
        let all = [(s.caps_lock, CAPS_LOCK), (s.num_lock, NUM_LOCK), (s.scroll_lock, SCROLL_LOCK)];
        let locks = all.iter().filter(|(on, _)| *on).fold(0, |all, (_, lock)| all | lock);
        let body = map([
            ("swap-escape", s.swap_escape.into()),
            ("caps-key", key(CAPS_LOCK)),
            ("num-key", key(NUM_LOCK)),
            ("scroll-key", key(SCROLL_LOCK)),
            ("locks", (locks as i64).into()),
            ("hover", s.hover.into()),
            ("hover-delay", s.hover_delay.into()),
            ("hover-margin", s.hover_margin.into()),
            ("lock-after", (s.lock_after * 60).into()),
            ("lock-asleep", s.lock_asleep.into()),
            ("tiling", s.tiling.into()),
            ("shortcuts", Value::Map(s.shortcuts.iter().map(|(k, v)| (k.clone(), v.as_str().into())).collect())),
        ]);
        soft(self.s.call("compositor", "habits", body))?;
        // Those that start an app come to us.
        let starts = self.starts().into_iter().zip(0..).map(|((app, keys), number)| Wanted {
            number,
            name: app,
            about: String::new(),
            keys: Some(keys),
        });
        let body = shortcuts::request(0, "", "", &starts.collect::<Vec<_>>());
        soft(self.s.call("compositor", "want-shortcuts", body)).map(drop)
    }

    /// The apps that the user starts with a shortcut
    fn starts(&self) -> Vec<(String, Chord)> {
        let one = |(k, v): (&String, &String)| Some((k.strip_prefix(shortcuts::START)?.to_string(), Chord::parse(v)?));
        self.s.settings().shortcuts.iter().filter_map(one).collect()
    }

    /// The user pressed one of those.
    fn start_by_keys(&mut self, body: &Value) -> Result<()> {
        let number = body.get("number").and_then(Value::int).and_then(|n| usize::try_from(n).ok());
        match number.and_then(|n| self.starts().into_iter().nth(n)) {
            Some((app, _)) if flag(body, "pressed") => self.start(&app),
            _ => Ok(()),
        }
    }

    /// The keys for something, as the user knows them
    fn keys_of(&self, id: &str) -> Option<String> {
        let keys = shortcuts::keys_of(&self.s.settings().shortcuts, id)?;
        Some(self.keyboard.as_ref().map_or_else(|| keys.to_string(), |k| k.label(&keys)))
    }

    fn call(&mut self, call: Call) -> Result<()> {
        // Answer first: nobody should wait for us to draw.
        let answer = match call.member.as_str() {
            "notify" if text(&call.body, "title").is_empty() => Err("title must be text".into()),
            "notify" | "close-notification" | "settings-changed" | "tell-settings" | "apps-changed" => Ok(map([])),
            "tray-set" => tray::check(&call.body).map(|_| map([])),
            "updated" if call.from != "systemb" => Err("only systemb knows that".into()),
            "shortcut" if call.from != "compositor" => Err("only the compositor knows that".into()),
            "shortcut"
            | "updated"
            | "tray-remove"
            | "tray-menu"
            | "gone"
            | "ask-permission"
            | "permissions-changed" => Ok(map([])),
            "screenshot" if call.body.get("id").and_then(Value::int).is_none() => Err("id must be a number".into()),
            "screenshot" | "forget-screenshot" => Ok(map([])),
            m => Err(format!("shell has no method {m}")),
        };
        let good = answer.is_ok();
        let key = call.body.get("id").and_then(Value::int).map(|id| (call.from.clone(), id));
        self.s.reply(&call, answer)?;
        match call.member.as_str() {
            "notify" if good => {
                let seconds = call.body.get("seconds").and_then(Value::int).unwrap_or(6).clamp(1, 60);
                let one = |a: &Value| (text(a, "name"), text(a, "label"));
                let actions = call.body.get("actions").and_then(Value::list);
                self.show_message(Message {
                    key,
                    title: &text(&call.body, "title"),
                    body: &text(&call.body, "text"),
                    seconds: seconds as u64,
                    app: text(&call.body, "app"),
                    actions: actions.map(|l| l.iter().take(4).map(one).collect()),
                })
            }
            "close-notification" => self.drop_toasts(|t| key.is_some() && t.key == key),
            "tray-set" if good => self.tray_set(call),
            "tray-remove" => self.tray_remove(|i| Some((i.owner.clone(), i.id)) == key),
            "tray-menu" => self.tray_menu(key, &call.body),
            "gone" if call.from == "systemb" => {
                let left = text(&call.body, "program");
                self.tray_remove(|i| i.owner == left)?;
                self.listeners.retain(|l| *l != left);
                self.forget_questions(&left)?;
                self.forget_shot(|s| s.0 == left)
            }
            "screenshot" if good => {
                let app = match text(&call.body, "app") {
                    app if app.is_empty() => call.from.clone(),
                    app => app,
                };
                // So that it goes away when the program does.
                soft(self.s.call("systemb", "tell-when-gone", map([("program", call.from.as_str().into())])))?;
                let process = call.body.get("process").and_then(Value::int);
                self.ask_for_shot(key.expect("it was checked"), app, process, flag(&call.body, "choose"))
            }
            "ask-permission" => {
                soft(self.s.call("systemb", "tell-when-gone", map([("program", call.from.as_str().into())])))?;
                self.ask_permission(call.from, &call.body)
            }
            "permissions-changed" if call.from == "systemb" => self.check_question(),
            "forget-screenshot" => self.forget_shot(|s| key.as_ref() == Some(s)),
            "shortcut" if good => self.start_by_keys(&call.body),
            "updated" if good => self.updated(&call.body),
            "settings-changed" => self.use_settings(Settings::load()),
            "tell-settings" => {
                if !self.listeners.contains(&call.from) {
                    // So that it is forgotten when it goes.
                    soft(self.s.call("systemb", "tell-when-gone", map([("program", call.from.as_str().into())])))?;
                    self.listeners.push(call.from);
                }
                Ok(())
            }
            "apps-changed" => {
                self.stop_dragging()?;
                self.read_apps()?;
                self.start_waiting()?;
                self.show_icons();
                self.build_panels()?;
                self.show_editor()
            }
            _ => Ok(()),
        }
    }

    fn system(&mut self, event: SystemEvent) -> Result<()> {
        match event {
            SystemEvent::WindowsChanged => {
                self.read_windows()?;
                self.memory.changed();
                self.show_tasks()?;
            }
            SystemEvent::Switch { id, done } => self.switch(id, done)?,
            SystemEvent::Terminal => self.start_terminal()?,
            SystemEvent::KeysTaken { id, on } => self.tell_keys(id, on)?,
            SystemEvent::Launcher if self.launcher.is_some() => self.close_launcher()?,
            SystemEvent::Launcher => self.open_launcher(None)?,
            SystemEvent::Monitor { .. } if self.monitors.hear(&event) => {
                self.screen = Area::from(self.monitors.main().place());
                self.close_menu()?;
                self.close_launcher()?;
                self.stop_dragging()?;
                self.place_backgrounds()?;
                self.show_background()?;
                self.read_names();
                self.build_panels()?;
                self.show_editor()?;
            }
            _ => {}
        }
        Ok(())
    }

    fn action(&mut self, window: u32, action: Action) -> Result<()> {
        if self.editor.as_ref().is_some_and(|e| e.window == window) {
            return self.editor_action(action);
        }
        if self.shots.window() == Some(window) {
            return self.shot_action(action);
        }
        if self.questions.window() == Some(window) {
            return self.question_action(action);
        }
        if let Some(panel) = self.panel_of(window) {
            return match self.editor {
                Some(_) => self.edit_panel(panel, action),
                None => self.panel_action(panel, action),
            };
        }
        if let Some(i) = self.backgrounds.iter().position(|b| b.window == window) {
            return self.background_action(i, action);
        }
        if let Some(l) = self.launcher.as_ref().filter(|l| l.window == window) {
            let app = |row: Option<&(Id, usize)>| row.map(|(_, i)| self.apps[*i].id.clone());
            let (left, top) = (l.x, l.y);
            let spot = |y: i32| Spot::Above(left + 60, top + y + 90);
            let of = |id: Id| app(l.rows.iter().find(|r| r.0 == id));
            match action {
                Action::Changed(_) => self.search(),
                Action::Submitted(_) => {
                    if let Some(id) = app(l.rows.get(l.chosen)) {
                        self.start(&id)?;
                    } else {
                        let command = self.s.ui(window).text_of(l.entry).trim().to_string();
                        if !command.is_empty() {
                            self.close_launcher()?;
                            soft(self.s.call("systemb", "run-command", map([("command", command.as_str().into())])))?;
                        }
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
                        let mut entries = vec![("Open", Do::Start(app.clone()))];
                        if self.s.settings().desktop_icons != DesktopIcons::Nowhere {
                            entries.push((name, Do::Pin(app.clone(), !pinned)));
                        }
                        if !self.panels.is_empty() {
                            entries.push(("Add to panel", Do::Place(app)));
                        }
                        self.open_menu(spot(y), entries)?;
                    }
                }
                _ => {}
            }
        } else if let Some(m) = self.menu.as_ref().filter(|m| m.window == window) {
            let volume = m.volume;
            let audio_label = m.audio_label;
            match action {
                Action::Changed(id) if Some(id) == volume => {
                    let value = self.s.ui(window).value(id).round().clamp(0.0, 150.0) as u8;
                    let target = format!("{value}%");
                    Self::audio_set(&["set-volume", "@DEFAULT_AUDIO_SINK@", &target])?;
                    if let Some(label) = audio_label {
                        // What it really is now, which may still be muted.
                        self.s.ui(window).set_text(label, &Self::audio_text(Self::audio_status()));
                    }
                }
                Action::Clicked(id) => {
                    let what = m.entries.iter().find(|e| e.0 == id).map(|e| e.1.clone());
                    if matches!(&what, Some(Do::AudioMute)) {
                        Self::audio_set(&["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"])?;
                        if let Some(label) = audio_label {
                            let status = Self::audio_status();
                            let value = Self::audio_text(status);
                            self.s.ui(window).set_text(label, &value);
                            self.s
                                .ui(window)
                                .set_label(id, if status.is_some_and(|(_, muted)| muted) { "Unmute" } else { "Mute" });
                        }
                        return Ok(());
                    }
                    self.close_menu()?;
                    self.close_launcher()?;
                    self.carry_out(what.unwrap_or(Do::Nothing))?;
                }
                _ => {}
            }
        } else if let Some(s) = self.switcher.as_ref().filter(|s| s.window == window) {
            if let Action::Clicked(id) = action {
                if let Some((w, _)) = s.tiles.iter().find(|t| t.1 == id) {
                    self.control(*w, "activate")?;
                }
            }
        } else if let Action::Clicked(id) = action {
            self.toast_clicked(window, id)?;
        }
        Ok(())
    }

    fn background_action(&mut self, background: usize, action: Action) -> Result<()> {
        let Background { window, area: on, .. } = self.backgrounds[background];
        let app = |d: &Desktop, id: Id| d.pins.iter().find(|p| (p.0, p.1) == (window, id)).map(|p| p.2.clone());
        match action {
            Action::Clicked(id) => {
                let twice = self
                    .clicked
                    .take()
                    .is_some_and(|(w, last, at)| (w, last) == (window, id) && at.elapsed() < DOUBLE_CLICK);
                if !twice {
                    self.clicked = Some((window, id, Instant::now()));
                } else if let Some(app) = app(self, id) {
                    self.start(&app)?;
                }
                Ok(())
            }
            Action::Menu(id) => {
                let Some(app) = app(self, id) else {
                    let (x, y) = self.s.ui(window).pointer();
                    // Below the pointer, like everywhere else.
                    let at = Area { x: on.x + x as i32, y: on.y + y as i32 - GAP, w: 0, h: 0 };
                    let entries = self.session_entries(self.monitors.at(on.x, on.y));
                    return self.open_menu(Spot::Beside(bw_app::panels::Edge::Top, at), entries);
                };
                let r = self.s.ui(window).rect(id);
                let entries = vec![("Open", Do::Start(app.clone())), ("Remove from desktop", Do::Pin(app, false))];
                self.open_menu(Spot::Above(on.x + (r.x + r.w) as i32, on.y + (r.y + r.h) as i32), entries)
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
            let n = m.entries.len().max(1);
            let ui = self.s.ui(window);
            let at = m.entries.iter().position(|e| Some(e.0) == ui.focused()).unwrap_or(0);
            match key {
                Key::Escape => self.close_menu()?,
                Key::Down => ui.focus(m.entries.get((at + 1) % n).map(|e| e.0)),
                Key::Up => ui.focus(m.entries.get((at + n - 1) % n).map(|e| e.0)),
                _ => {}
            }
        } else if self.editor.as_ref().is_some_and(|e| e.window == window) {
            self.editor_key(key)?;
        } else if self.shots.window() == Some(window) {
            self.shot_key(key)?;
        } else if self.questions.window() == Some(window) {
            self.question_key(key)?;
        }
        Ok(())
    }

    /// Menus and the launcher close when the user turns to something else.
    fn left(&mut self, pressed_on: Option<u32>) -> Result<()> {
        self.tray.asked = None;
        // The button that opens the launcher also closes it.
        let of_launcher = pressed_on.is_some_and(|w| self.panel_of(w).is_some())
            || pressed_on.is_some() && pressed_on == self.menu.as_ref().map(|m| m.window);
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
        // Apps may need the shell.
        self.open_again()?;
        loop {
            // Until the next minute, or a notification has been there long enough.
            let minute = Duration::from_secs(60 - bwos::local_time().second.min(59) as u64);
            let clock = self.fixed_clock.is_none().then(|| Instant::now() + minute);
            let until = self.toasts.iter().map(|t| t.until).chain(clock).chain(self.shots.due());
            let until = until.chain(self.memory.due()).chain(self.updates_due()).min();
            match self.s.next(until)? {
                News::Action(w, a) => self.action(w, a)?,
                News::Key(w, k) => self.key(w, k)?,
                News::Press(w) => {
                    if self.shots.window() == Some(w) {
                        self.shot_pressed();
                    }
                    self.left(Some(w))?
                }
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
                    } else if self.editor.as_ref().is_some_and(|e| e.window == w) {
                        self.close_editor()?;
                    } else if self.shots.window() == Some(w) {
                        self.end_shot(Said::No)?;
                    } else if self.questions.window() == Some(w) {
                        self.end_question(Said::No)?;
                    }
                }
                News::System(e) => self.system(e)?,
                News::Call(c) => self.call(c)?,
                News::Picture { path, size, image } => self.use_wallpaper(path, size, image),
                News::Typed(..) | News::Pictures(_) | News::Time => {}
            }
            self.finish_shots()?;
            self.remember()?;
            self.look_for_update()?;
            self.show_time();
            let now = Instant::now();
            if self.toasts.iter().any(|t| t.until <= now) {
                let (old, kept): (Vec<Toast>, Vec<Toast>) =
                    std::mem::take(&mut self.toasts).into_iter().partition(|t| t.until <= now);
                self.toasts = kept;
                for t in old {
                    self.s.close(t.window)?;
                    self.tell_sender(&t, "expired", "")?;
                }
                self.place_toasts()?;
            }
        }
    }
}

fn run() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let (mut clock, mut memory) = (None, Memory::default());
    while let Some(flag) = args.next() {
        match (flag.as_str(), args.next()) {
            ("--clock", Some(text)) => clock = Some(text),
            ("--remember", Some(name)) => memory = Memory::new(Some(memory::file(&name)?)),
            _ => return Err(std::io::Error::other("usage: bw-shell [--remember NAME] [--clock TEXT]")),
        }
    }
    let mut s = Session::new(CSS)?;
    // Sent before anything else.
    let mut monitors = Monitors::default();
    loop {
        match s.next(None)? {
            News::System(SystemEvent::Screen { .. }) => break,
            News::System(e) => drop(monitors.hear(&e)),
            _ => {}
        }
    }
    Desktop::new(s, monitors, clock, memory)?.run()
}

fn main() -> Result<()> {
    bwbus::until_session_ends(run())
}
