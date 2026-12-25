// SPDX-License-Identifier: MIT
//! Tray icons of apps, shown by our shell.
//!
//! Apps offer an object with properties (StatusNotifierItem), and maybe another
//! one with a menu (com.canonical.dbusmenu), and register the first here. We read
//! them, keep the shell up to date, and tell the app what the user clicked. Apps
//! may never answer, so for each there is only one question at a time.
use crate::broker::Broker;
use crate::wire::{is_path, Any, Message, Writer, REPLY};
use bwbus::{map, Bus, Call, Value, SYSTEMB};
use bwos::SharedMemory;
use std::collections::BTreeMap;
use std::io::{ErrorKind, Result};
use std::path::{Path, PathBuf};

pub const NAME: &str = "org.kde.StatusNotifierWatcher";
pub const PATH: &str = "/StatusNotifierWatcher";
const ITEM: &str = "org.kde.StatusNotifierItem";
const MENU: &str = "com.canonical.dbusmenu";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
pub const LISTEN: [&str; 2] = [ITEM, PROPERTIES];

const SHELL: &str = "shell";
const MAX_ITEMS: usize = 32;
/// The shell shows icons in this size.
const SIZE: usize = 20;
const MAX_SIDE: usize = 512;
/// Bytes of a menu on systemb's bus, about.
const MAX_MENU: usize = 40_000;
const MAX_DEPTH: usize = 8;

const INTROSPECTION: &str = r#"<node><interface name="org.kde.StatusNotifierWatcher">
<method name="RegisterStatusNotifierItem"><arg direction="in" name="service" type="s"/></method>
<method name="RegisterStatusNotifierHost"><arg direction="in" name="service" type="s"/></method>
<property name="RegisteredStatusNotifierItems" type="as" access="read"/>
<property name="IsStatusNotifierHostRegistered" type="b" access="read"/>
<property name="ProtocolVersion" type="i" access="read"/>
<signal name="StatusNotifierItemRegistered"><arg type="s"/></signal>
<signal name="StatusNotifierItemUnregistered"><arg type="s"/></signal>
<signal name="StatusNotifierHostRegistered"/>
</interface></node>"#;

#[derive(Clone, Debug, PartialEq)]
enum Icon {
    None,
    File(String),
    Pixels(usize, usize, Vec<u32>),
}

/// What the shell shows.
#[derive(Clone, Debug, PartialEq)]
struct Look {
    title: String,
    icon: Icon,
    attention: bool,
}

struct Item {
    app: u32,
    /// The name it registered.
    name: String,
    path: String,
    /// None if it wants to be hidden, or hasn't told us yet.
    look: Option<Look>,
    /// What the shell knows.
    shown: Option<Look>,
    menu: Option<String>,
    /// It has nothing but a menu.
    only_menu: bool,
    /// Whether we asked for its properties, and whether they changed since.
    asked: bool,
    changed: bool,
    /// Whether we asked for its menu.
    menu_asked: bool,
}

enum Question {
    Properties,
    /// A click at this place. Some apps don't know what to do with one.
    Activate(i64, i64),
    /// Whether the menu is ready.
    AboutToShow,
    Menu,
}

bw_abi::keep!(
    enum Icon {
        None,
        File(name),
        Pixels(w, h, pixels),
    }
);
bw_abi::keep!(struct Look { title, icon, attention });
bw_abi::keep!(struct Item { app, name, path, look, shown, menu, only_menu, asked, changed, menu_asked });
bw_abi::keep!(
    enum Question {
        Properties,
        Activate(x, y),
        AboutToShow,
        Menu,
    }
);
bw_abi::keep!(struct Tray { items, last, questions, watching, alone });

#[derive(Default)]
pub struct Tray {
    /// By the numbers that the shell knows them by.
    items: BTreeMap<i64, Item>,
    last: i64,
    /// Our calls that wait for an answer.
    questions: BTreeMap<u32, (i64, Question)>,
    /// systemb tells us when the shell leaves.
    watching: bool,
    /// The shell isn't there now.
    alone: bool,
}

/// Folders with files of apps.
fn data_folders() -> Vec<PathBuf> {
    let set = |n: &str| std::env::var_os(n).filter(|v| !v.is_empty());
    let home =
        set("XDG_DATA_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(set("HOME")?).join(".local/share")));
    let system = set("XDG_DATA_DIRS").unwrap_or("/usr/local/share:/usr/share".into());
    home.into_iter().chain(std::env::split_paths(&system)).collect()
}

/// The PNG file for the name of an icon. `own` is a folder of the app.
fn find_icon(name: &str, own: &str, data: &[PathBuf]) -> Option<String> {
    let good = |p: &Path| p.extension().is_some_and(|e| e == "png") && p.is_file();
    if name.starts_with('/') {
        return good(Path::new(name)).then(|| name.into());
    }
    if name.is_empty() || name.contains('/') {
        return None;
    }
    // The nearest to our size first.
    let sizes = [24, 22, 32, 48, 64, 16, 128, 256, 512];
    let kinds = ["status", "apps", "panel", "devices", "actions"];
    let own = Some(PathBuf::from(own)).filter(|o| o.is_absolute());
    let file = format!("{name}.png");
    let loose = own.iter().map(|o| o.join(&file));
    let themes = own.iter().cloned().chain(data.iter().map(|d| d.join("icons")));
    let themes: Vec<PathBuf> = themes.flat_map(|t| [t.join("hicolor"), t.join("Adwaita")]).collect();
    let mut sized = vec![];
    for t in themes.iter().filter(|t| t.is_dir()) {
        for s in sizes {
            sized.extend(kinds.map(|k| t.join(format!("{s}x{s}/{k}/{file}"))));
        }
    }
    let pixmaps = data.iter().map(|d| d.join("pixmaps").join(&file));
    loose.chain(sized).chain(pixmaps).find(|p| good(p))?.to_str().map(String::from)
}

/// The best of the pictures that an app sent, each with width, height and bytes.
fn pixels(list: &Any) -> Option<Icon> {
    let side = |a: Option<&Any>| {
        a.and_then(Any::number).and_then(|n| usize::try_from(n).ok()).filter(|n| (1..=MAX_SIDE).contains(n))
    };
    let good = list.list().iter().filter_map(|p| {
        let (w, h) = (side(p.list().first())?, side(p.list().get(1))?);
        match p.list().get(2)? {
            Any::Bytes(b) if b.len() == w * h * 4 => Some((w, h, b)),
            _ => None,
        }
    });
    // Shrinking looks better than enlarging.
    let (w, h, bytes) = good.min_by_key(|(w, h, _)| match w.max(h) {
        s if *s < SIZE => (1, SIZE - s),
        s => (0, *s),
    })?;
    let pixel = |[a, r, g, b]: &[u8; 4]| {
        let c = |v: u8| (v as u32 * *a as u32 + 127) / 255;
        (*a as u32) << 24 | c(*r) << 16 | c(*g) << 8 | c(*b)
    };
    Some(Icon::Pixels(w, h, bytes.as_chunks().0.iter().map(pixel).collect()))
}

fn look(p: &Any, data: &[PathBuf]) -> Option<Look> {
    let status = p.get("Status").text();
    if status == "Passive" {
        return None;
    }
    let attention = status == "NeedsAttention";
    let own = p.get("IconThemePath").text();
    let icon = |kind: &str| {
        find_icon(p.get(&format!("{kind}Name")).text(), own, data).map(Icon::File).or_else(|| {
            let sent = p.get(&format!("{kind}Pixmap"));
            pixels(sent)
        })
    };
    let icon = attention.then(|| icon("AttentionIcon")).flatten().or_else(|| icon("Icon"));
    let id = p.get("Id").text();
    let icon = icon.or_else(|| find_icon(id, own, data).map(Icon::File)).unwrap_or(Icon::None);
    let tip = p.get("ToolTip").list().get(2).map_or("", Any::text);
    let title = [p.get("Title").text(), tip, id, "App"].into_iter().find(|t| !t.trim().is_empty())?;
    Some(Look { title: title.chars().take(100).collect(), icon, attention })
}

/// `_File` has F as its shortcut, and `__` is a line.
fn label(text: &str) -> String {
    let (mut out, mut chars) = (String::new(), text.chars());
    while let Some(c) = chars.next() {
        match c {
            '_' => out.extend(chars.next()),
            c => out.push(c),
        }
    }
    out.trim().chars().take(100).collect()
}

/// The entries of a menu for the shell. `left` is how much there is room for.
fn entries(menu: &Any, depth: usize, left: &mut usize) -> Value {
    let mut out: Vec<Value> = vec![];
    for e in menu.list().get(2).map_or(&[][..], Any::list) {
        let [id, p, ..] = e.list() else { continue };
        let on = |name: &str| p.get(name).number() != Some(0);
        if !on("visible") {
            continue;
        }
        let line = p.get("type").text() == "separator";
        let name = if line { String::new() } else { label(p.get("label").text()) };
        if name.is_empty() {
            // Neither at the start nor two in a row.
            if line && out.last().is_some_and(|l| l.get("name").is_some()) {
                out.push(map([]));
            }
            continue;
        }
        let Some(rest) = left.checked_sub(120 + name.len()) else { break };
        *left = rest;
        let mut entry = map([("name", Value::Str(name)), ("id", id.number().unwrap_or(0).into())]);
        let Value::Map(m) = &mut entry else { unreachable!() };
        if !on("enabled") {
            m.insert("enabled".into(), false.into());
        }
        let toggle = p.get("toggle-type").text();
        if ["checkmark", "radio"].contains(&toggle) {
            m.insert("on".into(), (p.get("toggle-state").number() == Some(1)).into());
            m.insert("round".into(), (toggle == "radio").into());
        }
        let more = e.list().get(2).is_some_and(|l| !l.list().is_empty());
        if depth < MAX_DEPTH && more {
            m.insert("entries".into(), entries(e, depth + 1, left));
        }
        out.push(entry);
    }
    if out.last().is_some_and(|l| l.get("name").is_none()) {
        out.pop();
    }
    Value::List(out)
}

impl Tray {
    /// An app calls us.
    pub fn call(&mut self, broker: &mut Broker, from: u32, m: &Message) {
        let texts = m.texts();
        let text = |i: usize| texts.get(i).copied().flatten().unwrap_or_default();
        let w = Writer::default;
        let all: Vec<String> = self.items.values().map(Item::full_name).collect();
        let property = |w: Writer, name: &str| match name {
            "RegisteredStatusNotifierItems" => w.strings(all.iter().map(|s| &**s)),
            "IsStatusNotifierHostRegistered" => w.u32(1),
            _ => w.u32(0),
        };
        let known = [
            ("RegisteredStatusNotifierItems", "as"),
            ("IsStatusNotifierHostRegistered", "b"),
            ("ProtocolVersion", "i"),
        ];
        match (&*m.member, &*m.signature) {
            ("RegisterStatusNotifierItem", "s") => match self.register(broker, from, text(0)) {
                Ok(name) => {
                    broker.answer(from, m, "", vec![]);
                    broker.emit(PATH, NAME, "StatusNotifierItemRegistered", "s", w().string(&name).done());
                }
                Err(e) => broker.fail(from, m, e),
            },
            // Others may show the icons too.
            ("RegisterStatusNotifierHost", "s") => broker.answer(from, m, "", vec![]),
            ("Get", "ss") => match known.iter().find(|k| k.0 == text(1)) {
                Some((name, kind)) => broker.answer(from, m, "v", property(w().signature(kind), name).done()),
                None => broker.fail(from, m, "There is no such property"),
            },
            ("GetAll", "s") => {
                let list = w().array('{', |w| known.iter().fold(w, |w, (n, kind)| property(w.entry(n, kind), n)));
                broker.answer(from, m, "a{sv}", list.done());
            }
            ("Introspect", "") => broker.answer(from, m, "s", w().string(INTROSPECTION).done()),
            ("Ping", "") => broker.answer(from, m, "", vec![]),
            _ => broker.unknown_method(from, m),
        }
    }

    /// Apps say a name on the bus, or the path of an object of their own.
    fn register(&mut self, broker: &Broker, from: u32, what: &str) -> std::result::Result<String, &'static str> {
        let (app, name, path) = if is_path(what) {
            (from, format!(":1.{from}"), what)
        } else {
            (broker.find(what).filter(|a| *a != 0).ok_or("Nobody has this name")?, what.into(), "/StatusNotifierItem")
        };
        // Again, maybe because it changed everything.
        if let Some(old) = self.items.values_mut().find(|i| i.app == app && i.path == path) {
            old.changed = true;
            return Ok(old.full_name());
        }
        if self.items.len() >= MAX_ITEMS {
            return Err("There are too many");
        }
        self.last += 1;
        let item = Item {
            app,
            name,
            path: path.into(),
            look: None,
            shown: None,
            menu: None,
            only_menu: false,
            asked: false,
            changed: true,
            menu_asked: false,
        };
        let name = item.full_name();
        self.items.insert(self.last, item);
        Ok(name)
    }

    fn ask(&mut self, broker: &mut Broker, id: i64, question: Question) {
        let Some(item) = self.items.get(&id) else { return };
        let w = Writer::default;
        let menu = item.menu.as_deref().unwrap_or("/");
        let serial = match question {
            Question::Properties => {
                broker.call(item.app, &item.path, (PROPERTIES, "GetAll"), "s", w().string(ITEM).done())
            }
            Question::Activate(x, y) => {
                let at = w().u32(x as u32).u32(y as u32).done();
                broker.call(item.app, &item.path, (ITEM, "Activate"), "ii", at)
            }
            Question::AboutToShow => broker.call(item.app, menu, (MENU, "AboutToShow"), "i", w().u32(0).done()),
            Question::Menu => {
                // Everything below the top, and all about it.
                let body = w().u32(0).u32(-1i32 as u32).strings([].into_iter()).done();
                broker.call(item.app, menu, (MENU, "GetLayout"), "iias", body)
            }
        };
        self.questions.insert(serial, (id, question));
    }

    /// Get the menu of an app, or let it open its own at this place.
    fn ask_for_menu(&mut self, broker: &mut Broker, id: i64, (x, y): (i64, i64)) {
        let Some(item) = self.items.get_mut(&id) else { return };
        if item.menu.is_none() {
            let at = Writer::default().u32(x as u32).u32(y as u32).done();
            broker.post(item.app, &item.path, (ITEM, "ContextMenu"), "ii", at);
        } else if !std::mem::replace(&mut item.menu_asked, true) {
            self.ask(broker, id, Question::AboutToShow);
        }
    }

    /// Something from systemb's bus.
    pub fn told(&mut self, broker: &mut Broker, call: &Call) {
        let number = |k: &str| call.body.get(k).and_then(Value::int).unwrap_or(0);
        let (id, at) = (number("id"), (number("x"), number("y")));
        match (&*call.from, &*call.member) {
            (SYSTEMB, "gone") => {
                self.watching = false;
                self.items.values_mut().for_each(|i| i.shown = None);
            }
            (SHELL, "tray-click") => {
                let menu = call.body.get("menu").and_then(Value::bool) == Some(true);
                match self.items.get(&id) {
                    Some(item) if !menu && !item.only_menu => {
                        self.ask(broker, id, Question::Activate(at.0, at.1));
                    }
                    _ => self.ask_for_menu(broker, id, at),
                }
            }
            (SHELL, "tray-choose") => {
                let Some(Item { app, menu: Some(menu), .. }) = self.items.get(&id) else { return };
                let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_secs() as u32;
                let w = Writer::default().u32(number("entry") as u32).string("clicked");
                broker.post(*app, menu, (MENU, "Event"), "isvu", w.signature("i").u32(0).u32(now).done());
            }
            _ => {}
        }
    }

    /// Whether to look again in a while.
    pub fn waits(&self) -> bool {
        self.alone
    }

    /// Take in what apps have sent, and let the shell know.
    pub fn follow(&mut self, broker: &mut Broker, bus: &mut Bus) -> Result<()> {
        for (serial, m) in std::mem::take(&mut broker.answers) {
            if let Some((id, question)) = self.questions.remove(&serial) {
                self.answered(broker, bus, id, question, &m)?;
            }
        }
        for (app, m) in std::mem::take(&mut broker.heard) {
            let of = |i: &&mut Item| i.app == app && i.path == m.path;
            self.items.values_mut().filter(of).for_each(|i| i.changed = true);
        }
        // Those that left, or gave up their name.
        let (here, gone) = std::mem::take(&mut self.items)
            .into_iter()
            .partition::<BTreeMap<_, _>, _>(|(_, i)| broker.find(&i.name) == Some(i.app));
        self.items = here;
        for (id, item) in gone {
            let name = Writer::default().string(&item.full_name()).done();
            broker.emit(PATH, NAME, "StatusNotifierItemUnregistered", "s", name);
            if item.shown.is_some() {
                self.shell(bus, "tray-remove", map([("id", id.into())]), None)?;
            }
        }
        let due: Vec<i64> = self.items.iter().filter(|(_, i)| i.changed && !i.asked).map(|(id, _)| *id).collect();
        for id in due {
            let item = self.items.get_mut(&id).unwrap();
            (item.asked, item.changed) = (true, false);
            self.ask(broker, id, Question::Properties);
        }
        self.show(bus)
    }

    fn answered(&mut self, broker: &mut Broker, bus: &mut Bus, id: i64, question: Question, m: &Message) -> Result<()> {
        let Some(item) = self.items.get_mut(&id) else { return Ok(()) };
        let good = m.kind == REPLY;
        match question {
            Question::Properties => {
                item.asked = false;
                let p = m.argument(0).filter(|_| good).unwrap_or(Any::Other);
                // An app that can't tell anything about it has taken it away.
                item.look = if p.list().is_empty() { None } else { look(&p, &data_folders()) };
                // Some have this one to say that there is no menu.
                item.menu = Some(p.get("Menu").text()).filter(|m| is_path(m) && *m != "/NO_DBUSMENU").map(String::from);
                item.only_menu = p.get("ItemIsMenu").number() == Some(1);
            }
            Question::Activate(..) if good => {}
            Question::Activate(x, y) => self.ask_for_menu(broker, id, (x, y)),
            // Not all know this question. Then the menu is always ready.
            Question::AboutToShow => self.ask(broker, id, Question::Menu),
            Question::Menu => {
                item.menu_asked = false;
                let Some(menu) = m.argument(1).filter(|_| good) else { return Ok(()) };
                let menu = entries(&menu, 1, &mut { MAX_MENU });
                self.shell(bus, "tray-menu", map([("id", id.into()), ("entries", menu)]), None)?;
            }
        }
        Ok(())
    }

    /// Tell the shell what is different from what it knows.
    fn show(&mut self, bus: &mut Bus) -> Result<()> {
        self.alone = false;
        for id in self.items.keys().copied().collect::<Vec<_>>() {
            let item = &self.items[&id];
            if item.look == item.shown {
                continue;
            }
            let look = item.look.clone();
            let done = match &look {
                None => self.shell(bus, "tray-remove", map([("id", id.into())]), None)?,
                Some(Look { title, icon, attention }) => {
                    let title = ("title", Value::from(&**title));
                    let base = [("id", id.into()), title, ("attention", (*attention).into())];
                    let mut body = map(base);
                    let Value::Map(all) = &mut body else { unreachable!() };
                    let mut memory = None;
                    match icon {
                        Icon::None => {}
                        Icon::File(path) => drop(all.insert("icon".into(), path.as_str().into())),
                        Icon::Pixels(w, h, pixels) => {
                            let m = SharedMemory::create(pixels.len() * 4)?;
                            pixels.iter().enumerate().for_each(|(i, p)| m.store(i, *p));
                            memory = Some(m);
                            all.insert("width".into(), (*w as i64).into());
                            all.insert("height".into(), (*h as i64).into());
                        }
                    }
                    self.shell(bus, "tray-set", body, memory.as_ref())?
                }
            };
            if !done {
                self.alone = true;
                return Ok(());
            }
            self.items.get_mut(&id).unwrap().shown = look;
        }
        Ok(())
    }

    /// False if the shell isn't there, for example because it is restarting.
    fn shell(&mut self, bus: &mut Bus, member: &str, body: Value, memory: Option<&SharedMemory>) -> Result<bool> {
        let handle = memory.map(SharedMemory::handle).transpose()?;
        let handles: Vec<_> = handle.iter().collect();
        let mut done = bus.call(SHELL, member, body, &handles).map(drop);
        if done.is_ok() && !self.watching {
            done = bus.call(SYSTEMB, "tell-when-gone", map([("program", SHELL.into())]), &[]).map(drop);
            self.watching = done.is_ok();
        }
        match done {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == ErrorKind::Other => Ok(false),
            Err(e) => Err(e),
        }
    }
}

impl Item {
    /// How others know it.
    fn full_name(&self) -> String {
        format!("{}{}", self.name, self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(t: &str) -> Any {
        Any::Text(t.into())
    }

    fn all(pairs: &[(&str, Any)]) -> Any {
        Any::List(pairs.iter().map(|(n, v)| Any::List(vec![text(n), v.clone()])).collect())
    }

    #[test]
    fn labels() {
        for (from, to) in [("_File", "File"), ("a__b", "a_b"), ("Quit_", "Quit"), (" é ", "é"), ("", "")] {
            assert_eq!(label(from), to);
        }
    }

    #[test]
    fn pictures() {
        let picture = |side: i64, bytes: usize| {
            Any::List(vec![Any::Number(side), Any::Number(side), Any::Bytes([128, 255, 0, 2].repeat(bytes / 4))])
        };
        let best = |sides: &[i64]| {
            let list = sides.iter().map(|s| picture(*s, (s * s * 4) as usize)).collect();
            pixels(&Any::List(list)).map(|i| if let Icon::Pixels(w, ..) = i { w } else { 0 })
        };
        assert_eq!((best(&[16, 64, 22, 32]), best(&[8, 16]), best(&[])), (Some(22), Some(16), None));
        let Some(Icon::Pixels(.., p)) = pixels(&Any::List(vec![picture(1, 4)])) else { panic!() };
        assert_eq!(p, [0x80800001]);
        for wrong in [picture(2, 12), picture(0, 0), picture(-1, 4), picture(1 << 40, 4), Any::List(vec![]), text("x")]
        {
            assert_eq!(pixels(&Any::List(vec![wrong])), None);
        }
    }

    #[test]
    fn looks() {
        let status = |s: &str, more: &[(&str, Any)]| look(&all(&[&[("Status", text(s))], more].concat()), &[]);
        assert_eq!(status("Passive", &[("Title", text("a"))]), None);
        let tip = Any::List(vec![text(""), Any::List(vec![]), text("Tip"), text("")]);
        let l = status("NeedsAttention", &[("Id", text("id")), ("Title", text(" ")), ("ToolTip", tip)]).unwrap();
        assert_eq!((&*l.title, l.attention, l.icon), ("Tip", true, Icon::None));
        assert_eq!(status("", &[]).unwrap().title, "App");
    }

    #[test]
    fn menus() {
        let entry =
            |id: i64, p: &[(&str, Any)], below: Vec<Any>| Any::List(vec![Any::Number(id), all(p), Any::List(below)]);
        let line = || entry(9, &[("type", text("separator"))], vec![]);
        let (no, yes) = (Any::Number(0), Any::Number(1));
        let below = entry(3, &[("label", text("Below")), ("enabled", no.clone())], vec![]);
        let list = vec![
            line(),
            entry(1, &[("label", text("On")), ("toggle-type", text("radio")), ("toggle-state", yes)], vec![]),
            line(),
            line(),
            entry(4, &[("label", text("Hidden")), ("visible", no)], vec![]),
            entry(2, &[("label", text("More"))], vec![below]),
            line(),
            text("nonsense"),
        ];
        let below = map([("name", "Below".into()), ("id", 3.into()), ("enabled", false.into())]);
        let good = Value::List(vec![
            map([("name", "On".into()), ("id", 1.into()), ("on", true.into()), ("round", true.into())]),
            map([]),
            map([("name", "More".into()), ("id", 2.into()), ("entries", Value::List(vec![below]))]),
        ]);
        assert_eq!(entries(&entry(0, &[], list), 1, &mut 10_000), good);
        // Too many are cut off.
        let many = (0..5000).map(|i| entry(i, &[("label", text(&"é".repeat(300)))], vec![])).collect();
        let cut = entries(&entry(0, &[], many), 1, &mut { MAX_MENU });
        let size: usize = cut.list().unwrap().iter().map(|e| e.get("name").unwrap().str().unwrap().len() + 120).sum();
        assert!((20_000..=MAX_MENU).contains(&size), "{size}");
    }
}
