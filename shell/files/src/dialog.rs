// SPDX-License-Identifier: MIT
//! One question and its window, laid out like the classic one of Windows: where to look at the top, places on the left,
//! and the name and type of the file below the list.
use crate::folder::{self, Column, Item};
use bw_app::{Action, Align, Id, Image, Key, Press, Session, Ui, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Result;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// More rows would make it slow. The user can type a part of the name instead.
const MAX_ROWS: usize = 400;
/// Of small pictures, in pixels
const PICTURE: (u32, u32) = (128, 96);
/// Two clicks within this time are a double click.
const DOUBLE: Duration = Duration::from_millis(400);
/// A click on the button of a menu closes it first, and must not open it again.
const JUST_NOW: Duration = Duration::from_millis(400);
/// The user has to have seen that a file would be replaced.
const TOO_FAST: Duration = Duration::from_millis(500);
/// A folder that takes longer than this gets a note.
const SLOW: Duration = Duration::from_millis(300);
const MAX_TEXT: usize = 80;
const MAX_LIST: usize = 64;
/// A type such as text can have hundreds.
const MAX_PATTERNS: usize = 1000;
/// As [`Session::modifiers`] has them
const SHIFT: u32 = 1;
const CTRL: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Open,
    Save,
    Folder,
}

struct Filter {
    name: String,
    patterns: Vec<String>,
}

/// Something else that the program wants to know, such as the encoding.
struct Choice {
    id: String,
    label: String,
    /// Their ids and names. Without any, it is yes or no: `true` or `false`.
    choices: Vec<(String, String)>,
    chosen: String,
}

pub struct Question {
    pub kind: Kind,
    pub app: String,
    title: String,
    accept: String,
    name: String,
    pub folder: Option<PathBuf>,
    many: bool,
    filters: Vec<Filter>,
    filter: usize,
    options: Vec<Choice>,
}

/// Other programs choose these, and they have to stay readable.
fn short(v: Option<&Value>) -> String {
    v.and_then(Value::str).unwrap_or_default().chars().filter(|c| !c.is_control()).take(MAX_TEXT).collect()
}

fn list<'v>(v: &'v Value, name: &str) -> impl Iterator<Item = &'v Value> {
    v.get(name).and_then(Value::list).unwrap_or_default().iter().take(MAX_LIST)
}

impl Question {
    pub fn read(v: &Value) -> Question {
        let kind = match v.get("kind").and_then(Value::str) {
            Some("save") => Kind::Save,
            Some("folder") => Kind::Folder,
            _ => Kind::Open,
        };
        let text = |v: &Value, name: &str| v.get(name).and_then(Value::str).unwrap_or_default().to_string();
        let or = |text: String, other: &str| if text.is_empty() { other.into() } else { text };
        let (title, accept) = match kind {
            Kind::Open => ("Open", "Open"),
            Kind::Save => ("Save as", "Save"),
            Kind::Folder => ("Choose a folder", "Choose"),
        };
        let filter = |f: &Value| {
            let patterns = f
                .get("patterns")
                .and_then(Value::list)
                .unwrap_or_default()
                .iter()
                .take(MAX_PATTERNS)
                .filter_map(|p| Some(p.str()?.to_string()));
            Filter { name: short(f.get("name")), patterns: patterns.collect() }
        };
        let choice = |c: &Value| Choice {
            id: text(c, "id"),
            label: short(c.get("label")),
            choices: list(c, "choices").map(|c| (text(c, "id"), short(c.get("label")))).collect(),
            chosen: text(c, "chosen"),
        };
        let filters: Vec<Filter> = list(v, "filters").map(filter).collect();
        let at = v.get("filter").and_then(Value::int).and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
        let name = text(v, "name");
        Question {
            kind,
            app: short(v.get("app")),
            title: or(short(v.get("title")), title),
            accept: or(short(v.get("accept")), accept),
            // It is a name, not a place.
            name: name.rsplit('/').next().unwrap_or_default().chars().filter(|c| !c.is_control()).collect(),
            folder: Some(PathBuf::from(text(v, "folder"))).filter(|f| f.is_absolute()),
            many: v.get("many").and_then(Value::bool) == Some(true) && kind != Kind::Save,
            filter: if at < filters.len() { at } else { 0 },
            filters,
            options: list(v, "options").map(choice).collect(),
        }
    }

    fn patterns(&self) -> &[String] {
        self.filters.get(self.filter).map_or(&[], |f| &f.patterns)
    }

    fn has(&self, item: &Item) -> bool {
        let patterns = self.patterns();
        match item.is_folder {
            true => true,
            false if self.kind == Kind::Folder => false,
            false => patterns.is_empty() || patterns.iter().any(|p| folder::is_like(&item.name, p)),
        }
    }

    /// What names should end with, if that is clear.
    fn ending(&self) -> Option<&str> {
        self.patterns().first().and_then(|p| folder::ending(p))
    }
}

pub struct Answer {
    /// None if the user doesn't want to.
    pub paths: Vec<PathBuf>,
    pub filter: usize,
    pub options: Vec<(String, String)>,
}

/// What a menu is for.
#[derive(Clone)]
enum Of {
    Folder(Vec<PathBuf>),
    Filter,
    Option(usize),
}

struct Menu {
    window: u32,
    /// Opened it.
    button: Id,
    of: Of,
    items: Vec<Id>,
    /// Chosen with the keyboard
    at: usize,
}

/// A folder that is being read, by a thread since it may be slow.
struct Reading {
    items: Receiver<Result<Vec<Item>>>,
    since: Instant,
    noted: bool,
    /// What to choose in it
    then: Option<String>,
}

struct Making {
    row: Id,
    name: Id,
    create: Id,
}

enum Widget {
    Switch(Id),
    Menu { button: Id, label: Id },
}

pub struct Dialog {
    window: u32,
    q: Question,
    folder: PathBuf,
    reading: Option<Reading>,
    items: Vec<Item>,
    /// Rows and the items they are about, by number
    rows: Vec<(Id, usize)>,
    chosen: BTreeSet<usize>,
    /// Where a range begins
    anchor: usize,
    clicked: Option<(usize, Instant)>,
    by: (Column, bool),
    /// What the user types to find something
    find: String,
    /// The text that we put in the entry for what is chosen
    put: String,
    /// A file that would be replaced, and since when the user can know
    replaces: Option<(PathBuf, Instant)>,
    /// By name, with None for those that can't be read. Only in the view that has them.
    pictures: BTreeMap<String, Option<Image>>,
    asked: Option<PathBuf>,
    menu: Option<Menu>,
    closed: Option<(Id, Instant)>,
    places: Vec<(Id, PathBuf)>,
    making: Making,
    options: Vec<Widget>,
    close: Id,
    look_in: Id,
    look_in_text: Id,
    up: Id,
    new: Id,
    tiles: Id,
    hidden: Id,
    columns: Id,
    heads: [(Id, Id, Column, &'static str); 3],
    scroll: Id,
    status: Id,
    name: Id,
    kind: Id,
    kind_text: Id,
    accept: Id,
    accept_text: Id,
    cancel: Id,
}

/// A button that opens a menu, and its text.
fn drop_button(ui: &mut Ui) -> (Id, Id) {
    let button = ui.empty_button(Press::Click);
    ui.set_class(button, "drop", true);
    ui.set_expand(button, true, false);
    let text = ui.short_text("");
    ui.set_expand(text, true, false);
    let arrow = ui.text("▾");
    ui.add(button, text);
    ui.add(button, arrow);
    (button, text)
}

fn left_button(ui: &mut Ui, text: &str) -> Id {
    let button = ui.empty_button(Press::Click);
    let label = ui.short_text(text);
    ui.set_expand(label, true, false);
    ui.add(button, label);
    ui.set_label(button, text);
    button
}

fn icon(ui: &mut Ui, is_folder: bool) -> Id {
    let icon = ui.column(0.0);
    ui.set_class(icon, "icon", true);
    ui.set_align(icon, Align::Center, Align::Center);
    let parts: &[&str] = if is_folder { &["tab", "body"] } else { &["sheet"] };
    for part in parts {
        let id = ui.row(0.0);
        ui.set_class(id, part, true);
        ui.set_align(id, if is_folder { Align::Start } else { Align::Center }, Align::Start);
        ui.add(icon, id);
    }
    icon
}

/// A file with its picture, or what stands for one.
fn tile(ui: &mut Ui, name: &str, image: Option<Image>, is_folder: bool) -> Id {
    let tile = ui.column(4.0);
    let picture = ui.row(0.0);
    ui.set_class(picture, "picture", true);
    if image.is_some() {
        ui.set_backdrop(picture, image);
    } else {
        let icon = icon(ui, is_folder);
        ui.set_expand(icon, true, true);
        ui.add(picture, icon);
    }
    let text = ui.short_text(name);
    ui.set_max_width(text, PICTURE.0 as f32);
    ui.set_align(text, Align::Center, Align::Center);
    ui.add(tile, picture);
    ui.add(tile, text);
    tile
}

/// What the user calls a folder.
fn name_of(folder: &Path) -> String {
    match folder.file_name() {
        _ if bwos::home_folder().is_some_and(|h| h == folder) => "Home".into(),
        Some(name) => name.to_string_lossy().into_owned(),
        None => "Computer".into(),
    }
}

impl Dialog {
    pub fn open(s: &mut Session, q: Question, start: PathBuf, room: (u32, u32), drives: bool) -> Result<Dialog> {
        let title = if q.app.is_empty() { q.title.clone() } else { format!("{} · {}", q.title, q.app) };
        let window = s.open(&title, room.0, room.1)?;
        s.keep_above(window)?;
        let ui = s.ui(window);
        let header = ui.row(8.0);
        ui.set_class(header, "headerbar", true);
        let text = ui.short_text(&title);
        ui.set_expand(text, true, false);
        ui.set_align(text, Align::Fill, Align::Center);
        let close = ui.button("✕");
        ui.set_class(close, "flat", true);
        ui.set_label(close, "Close");
        ui.add(header, text);
        ui.add(header, close);
        ui.add(ui.root(), header);
        let page = ui.column(10.0);
        ui.set_class(page, "page", true);
        ui.set_expand(page, true, true);
        ui.add(ui.root(), page);

        // Where to look.
        let label = |ui: &mut Ui, text: &str| {
            let id = ui.text(text);
            ui.set_class(id, "label", true);
            ui.set_align(id, Align::Fill, Align::Center);
            id
        };
        let top = ui.row(6.0);
        let look = label(ui, if q.kind == Kind::Save { "Save in:" } else { "Look in:" });
        let (look_in, look_in_text) = drop_button(ui);
        let up = ui.button("↑");
        ui.set_label(up, "To the folder above");
        let new = ui.button("New folder");
        ui.set_visible(new, q.kind != Kind::Open);
        let tiles = ui.empty_button(Press::Toggle);
        let text = ui.text("Pictures");
        ui.add(tiles, text);
        ui.set_label(tiles, "Show pictures");
        ui.set_visible(tiles, q.kind != Kind::Folder);
        for id in [look, look_in, up, new, tiles] {
            ui.add(top, id);
        }
        ui.add(page, top);

        let row = ui.row(6.0);
        let (text, name) = (label(ui, "New folder:"), ui.entry("", "Name"));
        ui.set_expand(name, true, false);
        let create = ui.button("Create");
        for id in [text, name, create] {
            ui.add(row, id);
        }
        ui.set_visible(row, false);
        ui.add(page, row);
        let making = Making { row, name, create };

        let middle = ui.row(10.0);
        ui.set_expand(middle, true, true);
        ui.add(page, middle);
        let side = ui.column(2.0);
        ui.set_class(side, "places", true);
        ui.add(middle, side);
        let mut places = vec![];
        let drives = if drives { bwos::drives() } else { vec![] };
        for path in bwos::user_folders().into_iter().chain([PathBuf::from("/")]).chain(drives) {
            let button = left_button(ui, &name_of(&path));
            ui.set_max_width(button, 180.0);
            ui.add(side, button);
            places.push((button, path));
        }
        let space = ui.column(0.0);
        ui.set_expand(space, false, true);
        ui.add(side, space);
        let hidden = ui.empty_button(Press::Toggle);
        let text = ui.text("Hidden files");
        ui.add(hidden, text);
        ui.set_label(hidden, "Hidden files");
        ui.add(side, hidden);

        let all = ui.column(0.0);
        ui.set_class(all, "list", true);
        ui.set_expand(all, true, true);
        ui.add(middle, all);
        let columns = ui.row(0.0);
        ui.set_class(columns, "columns", true);
        ui.add(all, columns);
        let heads = [(Column::Name, "Name", ""), (Column::Size, "Size", "size"), (Column::Changed, "Changed", "time")];
        let heads = heads.map(|(column, text, class)| {
            let button = ui.empty_button(Press::Click);
            let label = ui.text(text);
            match class {
                "" => ui.set_expand(button, true, false),
                class => ui.set_class(label, class, true),
            }
            ui.set_label(button, &format!("Sort by {}", text.to_lowercase()));
            ui.add(button, label);
            ui.add(columns, button);
            (button, label, column, text)
        });
        let scroll = ui.scroll();
        ui.set_expand(scroll, true, true);
        ui.add(all, scroll);

        // What else the program asks.
        let mut options = vec![];
        for o in &q.options {
            let row = ui.row(6.0);
            let text = ui.text(&o.label);
            ui.set_align(text, Align::Fill, Align::Center);
            ui.add(row, text);
            if o.choices.is_empty() {
                let switch = ui.switch(o.chosen == "true");
                ui.set_label(switch, &o.label);
                ui.add(row, switch);
                options.push(Widget::Switch(switch));
            } else {
                let (button, label) = drop_button(ui);
                ui.set_label(button, &o.label);
                ui.add(row, button);
                options.push(Widget::Menu { button, label });
            }
            ui.add(page, row);
        }

        let status = ui.paragraph("");
        ui.set_visible(status, false);
        ui.add(page, status);
        let line = ui.row(6.0);
        let text = label(ui, if q.kind == Kind::Folder { "Folder:" } else { "File name:" });
        let name = ui.entry("", "");
        ui.set_label(name, if q.kind == Kind::Folder { "Folder" } else { "File name" });
        ui.set_expand(name, true, false);
        let wide = |ui: &mut Ui, text: &str| {
            let button = ui.empty_button(Press::Click);
            ui.set_class(button, "wide", true);
            let label = ui.text(text);
            ui.set_expand(label, true, false);
            ui.set_align(label, Align::Center, Align::Center);
            ui.add(button, label);
            (button, label)
        };
        let (accept, accept_text) = wide(ui, &q.accept);
        ui.set_class(accept, "suggested", true);
        for id in [text, name, accept] {
            ui.add(line, id);
        }
        ui.add(page, line);
        let line = ui.row(6.0);
        let text = label(ui, if q.kind == Kind::Save { "Save as type:" } else { "Files of type:" });
        let (kind, kind_text) = drop_button(ui);
        let space = ui.row(0.0);
        ui.set_expand(space, true, false);
        // Without a choice, there is nothing to show.
        let has_types = !q.filters.is_empty();
        ui.set_visible(text, has_types);
        ui.set_visible(kind, has_types);
        ui.set_visible(space, !has_types);
        let (cancel, _) = wide(ui, "Cancel");
        for id in [text, kind, space, cancel] {
            ui.add(line, id);
        }
        ui.add(page, line);

        let mut d = Dialog {
            window,
            folder: start.clone(),
            reading: None,
            items: vec![],
            rows: vec![],
            chosen: BTreeSet::new(),
            anchor: 0,
            clicked: None,
            by: (Column::Name, false),
            find: String::new(),
            put: String::new(),
            replaces: None,
            pictures: BTreeMap::new(),
            asked: None,
            menu: None,
            closed: None,
            places,
            making,
            options,
            close,
            look_in,
            look_in_text,
            up,
            new,
            tiles,
            hidden,
            columns,
            heads,
            scroll,
            status,
            name,
            kind,
            kind_text,
            accept,
            accept_text,
            cancel,
            q,
        };
        // Whoever looks only for pictures wants to see them.
        let ui = s.ui(window);
        let example = |p: &String| p.replace(['*', '?'], "x");
        let patterns: Vec<String> = d.q.patterns().iter().map(example).collect();
        let is_picture = |name: &String| {
            let ending = name.to_lowercase();
            [".png", ".jpg", ".jpeg", ".webp"].iter().any(|e| ending.ends_with(e))
        };
        ui.set_on(d.tiles, patterns.iter().any(is_picture) && d.q.kind == Kind::Open);
        ui.set_text(d.name, &d.q.name);
        ui.focus(Some(d.name));
        d.choose_stem(ui);
        d.show_texts(ui);
        d.go(s, start, None);
        Ok(d)
    }

    pub fn has(&self, window: u32) -> bool {
        self.window == window || self.menu.as_ref().is_some_and(|m| m.window == window)
    }

    pub fn end(mut self, s: &mut Session) -> Result<()> {
        self.close_menu(s)?;
        s.close(self.window)
    }

    /// When to look again whether a folder was read.
    pub fn is_reading(&self) -> bool {
        self.reading.is_some()
    }

    /// Everything before the ending, so that typing replaces only that.
    fn choose_stem(&self, ui: &mut Ui) {
        use bw_app::Modifiers;
        let mut key = |key, shift| {
            ui.event(bw_app::Event::Key { key, modifiers: Modifiers { shift, ..Default::default() }, repeat: false });
        };
        let ending = self.q.name.rfind('.').filter(|at| *at > 0).map_or(0, |at| self.q.name[at..].chars().count());
        key(Key::End, false);
        (0..ending).for_each(|_| key(Key::Left, false));
        key(Key::Home, true);
    }

    fn show_texts(&self, ui: &mut Ui) {
        ui.set_text(self.look_in_text, &name_of(&self.folder));
        ui.set_label(self.look_in, &format!("Folder {}", self.folder.display()));
        ui.set_enabled(self.up, self.folder.parent().is_some());
        for (id, path) in &self.places {
            ui.set_class(*id, "chosen", *path == self.folder);
        }
        if let Some(f) = self.q.filters.get(self.q.filter) {
            ui.set_text(self.kind_text, &f.name);
        }
        for (o, w) in self.q.options.iter().zip(&self.options) {
            if let Widget::Menu { label, .. } = w {
                let text = o.choices.iter().find(|c| c.0 == o.chosen).map_or("", |c| &c.1);
                ui.set_text(*label, text);
            }
        }
        for (_, label, column, text) in self.heads {
            let arrow = if self.by.1 { " ▾" } else { " ▴" };
            ui.set_text(label, &format!("{text}{}", if self.by.0 == column { arrow } else { "" }));
        }
    }

    fn say(&mut self, ui: &mut Ui, text: &str) {
        ui.set_text(self.status, text);
        ui.set_visible(self.status, !text.is_empty());
        self.replaces = None;
        ui.set_text(self.accept_text, &self.q.accept);
    }

    /// Look into a folder, and then choose this.
    fn go(&mut self, s: &mut Session, to: PathBuf, then: Option<String>) {
        let (tell, items) = channel();
        let path = to.clone();
        std::thread::spawn(move || tell.send(folder::read(&path)));
        self.reading = Some(Reading { items, since: Instant::now(), noted: false, then });
        self.folder = to;
        self.items.clear();
        self.pictures.clear();
        self.chosen.clear();
        self.clicked = None;
        self.find.clear();
        let ui = s.ui(self.window);
        // What was typed or chosen was about the last one, but a new file keeps its name.
        if self.q.kind != Kind::Save {
            ui.set_text(self.name, "");
        }
        self.put.clear();
        ui.set_visible(self.making.row, false);
        self.say(ui, "");
        self.show_texts(ui);
    }

    /// See whether the folder was read.
    pub fn look(&mut self, s: &mut Session) -> Result<()> {
        let Some(r) = &mut self.reading else { return Ok(()) };
        let result = match r.items.try_recv() {
            Err(TryRecvError::Empty) => {
                if !r.noted && r.since.elapsed() > SLOW {
                    r.noted = true;
                    self.note(s, "Looking…");
                }
                return Ok(());
            }
            Err(TryRecvError::Disconnected) => Err(std::io::Error::other("reading it broke off")),
            Ok(result) => result,
        };
        let then = self.reading.take().and_then(|r| r.then);
        match result {
            Ok(items) => self.items = items,
            Err(e) => {
                self.note(s, "");
                let text = format!("Can't open this folder: {e}");
                self.say(s.ui(self.window), &text);
                return Ok(());
            }
        }
        folder::sort(&mut self.items, self.by.0, self.by.1);
        self.show_list(s)?;
        if let Some(i) = then.and_then(|name| self.items.iter().position(|i| i.name == name)) {
            self.choose(s, i, 0);
        }
        Ok(())
    }

    /// Show a text instead of files.
    fn note(&mut self, s: &mut Session, text: &str) {
        let ui = s.ui(self.window);
        ui.clear(self.scroll);
        self.rows.clear();
        let note = ui.paragraph(text);
        ui.set_class(note, "note", true);
        ui.add(self.scroll, note);
    }

    fn show_list(&mut self, s: &mut Session) -> Result<()> {
        let ui = s.ui(self.window);
        let (tiles, hidden) = (ui.is_on(self.tiles), ui.is_on(self.hidden) || self.find.starts_with('.'));
        ui.set_visible(self.columns, !tiles);
        let is_shown = |i: &&(usize, &Item)| {
            let item = i.1;
            (hidden || !item.name.starts_with('.')) && self.q.has(item) && folder::is_wanted(&item.name, &self.find)
        };
        let shown: Vec<(usize, &Item)> = self.items.iter().enumerate().collect();
        let shown: Vec<(usize, &Item)> = shown.iter().filter(is_shown).copied().collect();
        ui.clear(self.scroll);
        self.rows.clear();
        let all = ui.column(0.0);
        ui.set_class(all, "rows", true);
        let holder = if tiles { ui.flow(4.0) } else { ui.column(0.0) };
        ui.add(all, holder);
        ui.add(self.scroll, all);
        for (i, item) in shown.iter().take(MAX_ROWS) {
            // They are one stop for Tab, but how they look is up to us.
            let row = ui.empty_button(Press::Radio);
            ui.set_label(row, &item.name);
            if tiles {
                ui.set_class(row, "tile", true);
                let image = self.pictures.get(&item.name).cloned().flatten();
                let tile = tile(ui, &item.name, image, item.is_folder);
                ui.add(row, tile);
            } else {
                let (name, icon) = (ui.short_text(&item.name), icon(ui, item.is_folder));
                let start = ui.row(8.0);
                ui.set_expand(start, true, false);
                ui.set_expand(name, true, false);
                ui.set_align(name, Align::Fill, Align::Center);
                ui.add(start, icon);
                ui.add(start, name);
                let size = ui.text(&if item.is_folder { String::new() } else { folder::size_text(item.size) });
                ui.set_class(size, "size", true);
                let time = ui.text(&item.changed.map(folder::time_text).unwrap_or_default());
                ui.set_class(time, "time", true);
                for id in [start, size, time] {
                    ui.add(row, id);
                }
            }
            ui.add(holder, row);
            self.rows.push((row, *i));
        }
        let text = match shown.len() {
            0 if self.q.kind == Kind::Folder && self.find.is_empty() => "There are no folders in here.".into(),
            0 => "Nothing to show.".into(),
            n if n > MAX_ROWS => format!("The first {MAX_ROWS} of {n}. Type a part of the name to find others."),
            _ => String::new(),
        };
        if !text.is_empty() {
            let note = ui.paragraph(&text);
            ui.set_class(note, "note", true);
            ui.add(all, note);
        }
        self.show_chosen(ui);
        self.next_picture(s)
    }

    fn show_chosen(&self, ui: &mut Ui) {
        for (id, i) in &self.rows {
            ui.set_class(*id, "chosen", self.chosen.contains(i));
        }
    }

    /// Read one picture at a time, those that the user sees first.
    fn next_picture(&mut self, s: &mut Session) -> Result<()> {
        if self.asked.is_some() || !s.ui(self.window).is_on(self.tiles) {
            return Ok(());
        }
        s.layout(self.window);
        let ui = s.ui(self.window);
        let view = ui.rect(self.scroll);
        let is_seen = |r: Id| {
            let r = ui.rect(r);
            r.y < view.y + view.h && r.y + r.h > view.y
        };
        let is_missing = |r: &&(Id, usize)| {
            let item = &self.items[r.1];
            item.is_picture() && !self.pictures.contains_key(&item.name)
        };
        let missing: Vec<&(Id, usize)> = self.rows.iter().filter(is_missing).collect();
        let Some(next) = missing.iter().find(|r| is_seen(r.0)).or(missing.first()) else { return Ok(()) };
        let path = self.folder.join(&self.items[next.1].name);
        s.read_picture(&path.to_string_lossy(), PICTURE.0, PICTURE.1)?;
        self.asked = Some(path);
        Ok(())
    }

    pub fn arrived(&mut self, s: &mut Session, path: &str, image: Option<Image>) -> Result<()> {
        let Some(path) = self.asked.take_if(|a| a.as_path() == Path::new(path)) else { return Ok(()) };
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        // It may be one from the last folder.
        if path.parent() == Some(&self.folder) {
            let ui = s.ui(self.window);
            if let (Some((row, _)), Some(image)) =
                (self.rows.iter().find(|(_, i)| self.items[*i].name == name), image.clone())
            {
                ui.clear(*row);
                let tile = tile(ui, name, Some(image), false);
                ui.add(*row, tile);
            }
            self.pictures.insert(name.into(), image);
        }
        self.next_picture(s)
    }

    /// As if the user clicked it while these modifiers were down.
    fn choose(&mut self, s: &mut Session, i: usize, modifiers: u32) {
        let place = |i: usize| self.rows.iter().position(|r| r.1 == i);
        if self.q.many && modifiers & SHIFT != 0 {
            if let (Some(a), Some(b)) = (place(self.anchor), place(i)) {
                self.chosen = self.rows[a.min(b)..=a.max(b)].iter().map(|r| r.1).collect();
            }
        } else {
            if !(self.q.many && modifiers & CTRL != 0) {
                self.chosen = BTreeSet::from([i]);
            } else if !self.chosen.remove(&i) {
                self.chosen.insert(i);
            }
            self.anchor = i;
        }
        let ui = s.ui(self.window);
        self.say(ui, "");
        self.show_chosen(ui);
        let wants_folders = self.q.kind == Kind::Folder;
        let names = self.chosen.iter().map(|i| &self.items[*i]).filter(|i| i.is_folder == wants_folders);
        let names: Vec<&str> = names.map(|i| &*i.name).collect();
        if !names.is_empty() || self.q.kind != Kind::Save {
            self.put = if names.is_empty() { String::new() } else { folder::quoted(&names) };
            ui.set_text(self.name, &self.put);
        }
        // Keys are for the list now.
        ui.focus(None);
        if let Some((row, _)) = self.rows.iter().find(|r| r.1 == i) {
            let row = *row;
            s.layout(self.window);
            s.ui(self.window).reveal(row);
        }
    }

    fn move_by(&mut self, s: &mut Session, by: isize) {
        if self.rows.is_empty() {
            return;
        }
        let edge = if by < 0 { self.chosen.first() } else { self.chosen.last() };
        let at = edge.and_then(|c| self.rows.iter().position(|r| r.1 == *c));
        let last = self.rows.len() - 1;
        let to = at.map_or(if by < 0 { last } else { 0 }, |at| at.saturating_add_signed(by).min(last));
        self.choose(s, self.rows[to].1, 0);
    }

    fn up(&mut self, s: &mut Session) {
        if let Some(above) = self.folder.parent().map(Path::to_path_buf) {
            let from = self.folder.file_name().map(|n| n.to_string_lossy().into_owned());
            self.go(s, above, from);
        }
    }

    fn answer(&self, ui: &Ui, paths: Vec<PathBuf>) -> Option<Answer> {
        let option = |(o, w): (&Choice, &Widget)| {
            let chosen = match w {
                Widget::Switch(id) => ui.is_on(*id).to_string(),
                Widget::Menu { .. } => o.chosen.clone(),
            };
            (o.id.clone(), chosen)
        };
        let options = self.q.options.iter().zip(&self.options).map(option).collect();
        Some(Answer { paths, filter: self.q.filter, options })
    }

    /// The user agrees with what is chosen or typed.
    fn accept(&mut self, s: &mut Session) -> Option<Answer> {
        let typed = s.ui(self.window).text_of(self.name).trim().to_string();
        let chosen: Vec<Item> = self.chosen.iter().map(|i| self.items[*i].clone()).collect();
        // A folder is to go into, unless one is wanted.
        if let ([one], true) = (&chosen[..], self.q.kind != Kind::Folder) {
            if one.is_folder {
                let to = self.folder.join(&one.name);
                self.go(s, to, None);
                return None;
            }
        }
        let names = if !chosen.is_empty() && typed == self.put {
            // Whatever is in their names.
            let fits = |i: &&Item| i.is_folder == (self.q.kind == Kind::Folder);
            chosen.iter().filter(fits).map(|i| i.name.clone()).collect()
        } else {
            folder::names(&typed)
        };
        if self.q.kind == Kind::Folder && names.is_empty() {
            return self.answer(s.ui(self.window), vec![self.folder.clone()]);
        }
        let home = bwos::home_folder();
        let paths: Vec<PathBuf> = names.iter().map(|n| folder::meant(n, &self.folder, home.as_deref())).collect();
        match (&paths[..], self.q.kind) {
            ([], _) => None,
            ([one], Kind::Open | Kind::Save) if one.is_dir() => {
                self.go(s, one.clone(), None);
                if self.q.kind == Kind::Save {
                    s.ui(self.window).set_text(self.name, "");
                }
                None
            }
            ([one], Kind::Save) => self.save(s, one.clone(), typed.ends_with('/')),
            (all, kind) => {
                if !self.q.many && all.len() > 1 {
                    self.say(s.ui(self.window), "Only one can be chosen.");
                    return None;
                }
                let is_there = |p: &PathBuf| if kind == Kind::Folder { p.is_dir() } else { p.exists() };
                let Some(missing) = all.iter().position(|p| !is_there(p)) else {
                    return self.answer(s.ui(self.window), paths);
                };
                // A part of the name is enough if there is only one like that.
                if let ([(_, only)], [_]) = (&self.rows[..], all) {
                    let item = self.items[*only].clone();
                    if item.is_folder && kind != Kind::Folder {
                        let to = self.folder.join(&item.name);
                        self.go(s, to, None);
                        return None;
                    }
                    return self.answer(s.ui(self.window), vec![self.folder.join(&item.name)]);
                }
                let text = format!("There is no {} here.", names[missing]);
                self.say(s.ui(self.window), &text);
                None
            }
        }
    }

    fn save(&mut self, s: &mut Session, mut path: PathBuf, wants_folder: bool) -> Option<Answer> {
        if let (None, Some(ending), false) = (path.extension(), self.q.ending(), path.exists()) {
            path.as_mut_os_string().push(ending);
        }
        let ui = s.ui(self.window);
        let above = path.parent().unwrap_or(&path);
        if wants_folder || !above.is_dir() {
            let text = format!("There is no folder {}.", if wants_folder { &path } else { above }.display());
            self.say(ui, &text);
            return None;
        }
        if path.is_dir() {
            self.go(s, path, None);
            return None;
        }
        match &self.replaces {
            // Even a link that leads nowhere is something.
            _ if path.symlink_metadata().is_err() => return self.answer(ui, vec![path]),
            Some((known, since)) if *known == path => {
                return if since.elapsed() < TOO_FAST { None } else { self.answer(ui, vec![path]) };
            }
            _ => {}
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        self.say(ui, &format!("{name} is already there. Replacing it deletes what is in it now."));
        ui.set_text(self.accept_text, "Replace");
        self.replaces = Some((path, Instant::now()));
        None
    }

    fn create(&mut self, s: &mut Session) {
        let ui = s.ui(self.window);
        let name = ui.text_of(self.making.name).trim().to_string();
        if name.is_empty() {
            return;
        }
        if name.contains('/') || [".", ".."].contains(&&*name) {
            return self.say(ui, "A folder can't have this name.");
        }
        let path = self.folder.join(&name);
        match std::fs::create_dir(&path) {
            Ok(()) => self.go(s, path, None),
            Err(e) => self.say(ui, &format!("Can't create {name}: {e}")),
        }
    }

    fn use_filter(&mut self, s: &mut Session, new: usize) -> Result<()> {
        let old = self.q.ending().map(String::from);
        self.q.filter = new;
        let ui = s.ui(self.window);
        if let (Kind::Save, Some(old), Some(new)) = (self.q.kind, old, self.q.ending()) {
            let changed = ui.text_of(self.name).strip_suffix(&old).map(|stem| format!("{stem}{new}"));
            if let Some(name) = changed {
                ui.set_text(self.name, &name);
            }
        }
        self.chosen.clear();
        self.say(ui, "");
        self.show_texts(ui);
        self.show_list(s)
    }

    // Menus.

    fn close_menu(&mut self, s: &mut Session) -> Result<()> {
        let Some(m) = self.menu.take() else { return Ok(()) };
        self.closed = Some((m.button, Instant::now()));
        s.close(m.window)
    }

    fn open_menu(&mut self, s: &mut Session, button: Id, of: Of) -> Result<()> {
        if self.closed.take().is_some_and(|(b, at)| b == button && at.elapsed() < JUST_NOW) {
            return Ok(());
        }
        self.close_menu(s)?;
        let (labels, at): (Vec<String>, usize) = match &of {
            Of::Folder(all) => {
                let own = self.places.len();
                let label = |(i, p): (usize, &PathBuf)| {
                    // The way to this folder, and then other places.
                    let deep = if i + own < all.len() { p.components().count() - 1 } else { 0 };
                    format!("{}{}", "    ".repeat(deep.min(8)), name_of(p))
                };
                (all.iter().enumerate().map(label).collect(), all.len() - own - 1)
            }
            Of::Filter => (self.q.filters.iter().map(|f| f.name.clone()).collect(), self.q.filter),
            Of::Option(i) => {
                let o = &self.q.options[*i];
                let at = o.choices.iter().position(|c| c.0 == o.chosen).unwrap_or(0);
                (o.choices.iter().map(|c| c.1.clone()).collect(), at)
            }
        };
        s.layout(self.window);
        let r = s.ui(self.window).rect(button);
        let size = (r.w as u32, 1);
        let window = s.open_popup(self.window, (r.x as i32, (r.y + r.h) as i32 + 2), size)?;
        let ui = s.ui(window);
        ui.set_class(ui.root(), "menu", true);
        let mut items = vec![];
        for text in &labels {
            let item = left_button(ui, text);
            ui.add(ui.root(), item);
            items.push(item);
        }
        ui.set_class(items[at], "at", true);
        let height = ui.height_for(r.w).ceil();
        s.resize(window, size.0, height as u32)?;
        // Those at the bottom go up, as there is no room below them on many screens.
        if !matches!(of, Of::Folder(_)) {
            s.move_popup(window, (r.x as i32, (r.y - height) as i32 - 2))?;
        }
        self.menu = Some(Menu { window, button, of, items, at });
        Ok(())
    }

    fn open_folders(&mut self, s: &mut Session) -> Result<()> {
        let mut all: Vec<PathBuf> = self.folder.ancestors().map(Path::to_path_buf).collect();
        all.reverse();
        all.extend(self.places.iter().map(|p| p.1.clone()));
        self.open_menu(s, self.look_in, Of::Folder(all))
    }

    fn take_from_menu(&mut self, s: &mut Session, at: usize) -> Result<()> {
        let Some(of) = self.menu.as_ref().map(|m| m.of.clone()) else { return Ok(()) };
        self.close_menu(s)?;
        self.closed = None;
        match of {
            Of::Folder(all) => self.go(s, all[at].clone(), None),
            Of::Filter => self.use_filter(s, at)?,
            Of::Option(i) => {
                let o = &mut self.q.options[i];
                o.chosen = o.choices[at].0.clone();
                self.show_texts(s.ui(self.window));
            }
        }
        Ok(())
    }

    /// The user clicked somewhere else, or wants the window closed.
    pub fn closes(&mut self, s: &mut Session, window: u32) -> Result<Option<Answer>> {
        if window == self.window {
            return Ok(self.answer(s.ui(window), vec![]));
        }
        self.close_menu(s)?;
        Ok(None)
    }

    // What the user does.

    pub fn key(&mut self, s: &mut Session, key: Key) -> Result<Option<Answer>> {
        if let Some(m) = &mut self.menu {
            let last = m.items.len() - 1;
            let to = match key {
                Key::Escape => {
                    self.close_menu(s)?;
                    return Ok(None);
                }
                Key::Enter => {
                    let at = m.at;
                    self.take_from_menu(s, at)?;
                    return Ok(None);
                }
                Key::Up => m.at.saturating_sub(1),
                Key::Down => (m.at + 1).min(last),
                _ => return Ok(None),
            };
            let ui = s.ui(m.window);
            ui.set_class(m.items[m.at], "at", false);
            ui.set_class(m.items[to], "at", true);
            m.at = to;
            return Ok(None);
        }
        match key {
            Key::Escape => return Ok(self.answer(s.ui(self.window), vec![])),
            Key::Enter => return Ok(self.accept(s)),
            Key::Backspace => self.up(s),
            Key::Up => self.move_by(s, -1),
            Key::Down => self.move_by(s, 1),
            _ => {}
        }
        Ok(None)
    }

    /// Text while the list has the keyboard.
    pub fn typed(&mut self, s: &mut Session, text: &str) -> Result<()> {
        // The name of a new file stays.
        if self.q.kind == Kind::Save || self.menu.is_some() || text.trim().is_empty() {
            return Ok(());
        }
        let ui = s.ui(self.window);
        ui.set_text(self.name, text);
        ui.focus(Some(self.name));
        ui.event(bw_app::Event::Key { key: Key::End, modifiers: Default::default(), repeat: false });
        self.finds(s)
    }

    /// The text of the entry is another one.
    fn finds(&mut self, s: &mut Session) -> Result<()> {
        self.chosen.clear();
        let ui = s.ui(self.window);
        let text = ui.text_of(self.name).trim().to_string();
        self.say(ui, "");
        // Only a name can be found here, not a path or several names.
        let is_name = self.q.kind != Kind::Save && !text.contains(['/', '"']) && !text.starts_with('~');
        let find = if is_name { text } else { String::new() };
        if find != self.find && self.reading.is_none() {
            self.find = find;
            return self.show_list(s);
        }
        self.show_chosen(ui);
        Ok(())
    }

    pub fn action(&mut self, s: &mut Session, window: u32, action: Action) -> Result<Option<Answer>> {
        if let Some(m) = self.menu.as_ref().filter(|m| m.window == window) {
            if let Action::Clicked(id) = action {
                if let Some(at) = m.items.iter().position(|i| *i == id) {
                    self.take_from_menu(s, at)?;
                }
            }
            return Ok(None);
        }
        match action {
            // Enter is for the menu while there is one.
            Action::Submitted(_) | Action::Clicked(_) if self.menu.is_some() => return self.key(s, Key::Enter),
            Action::Clicked(id) if id == self.close || id == self.cancel => {
                return Ok(self.answer(s.ui(self.window), vec![]));
            }
            Action::Clicked(id) if id == self.accept => return Ok(self.accept(s)),
            Action::Submitted(id) if id == self.name => return Ok(self.accept(s)),
            Action::Changed(id) if id == self.name => self.finds(s)?,
            Action::Clicked(id) if id == self.up => self.up(s),
            Action::Clicked(id) if id == self.look_in => self.open_folders(s)?,
            Action::Clicked(id) if id == self.kind => self.open_menu(s, id, Of::Filter)?,
            Action::Clicked(id) if id == self.new => {
                let ui = s.ui(self.window);
                ui.set_text(self.making.name, "");
                ui.set_visible(self.making.row, true);
                ui.focus(Some(self.making.name));
            }
            Action::Clicked(id) if id == self.making.create => self.create(s),
            Action::Submitted(id) if id == self.making.name => self.create(s),
            Action::Toggled(id, _) if id == self.tiles || id == self.hidden => self.show_list(s)?,
            Action::Toggled(id, _) => {
                let Some(i) = self.rows.iter().find(|r| r.0 == id).map(|r| r.1) else { return Ok(None) };
                // It was a click. What is chosen isn't up to the button.
                s.ui(self.window).set_on(id, false);
                let modifiers = s.modifiers();
                let plain = modifiers & (SHIFT | CTRL) == 0;
                let before = self.clicked.replace((i, Instant::now()));
                self.choose(s, i, modifiers);
                if plain && before.is_some_and(|(b, at)| b == i && at.elapsed() < DOUBLE) {
                    self.clicked = None;
                    if self.items[i].is_folder {
                        let to = self.folder.join(&self.items[i].name);
                        self.go(s, to, None);
                    } else {
                        return Ok(self.accept(s));
                    }
                }
            }
            Action::Clicked(id) => {
                if let Some((_, _, column, _)) = self.heads.iter().find(|h| h.0 == id) {
                    self.by = (*column, self.by.0 == *column && !self.by.1);
                    // They are numbers, which are others now.
                    self.chosen.clear();
                    folder::sort(&mut self.items, self.by.0, self.by.1);
                    self.show_texts(s.ui(self.window));
                    self.show_list(s)?;
                } else if let Some((_, path)) = self.places.iter().find(|p| p.0 == id) {
                    let to = path.clone();
                    self.go(s, to, None);
                } else if let Some(i) =
                    self.options.iter().position(|w| matches!(w, Widget::Menu { button, .. } if *button == id))
                {
                    self.open_menu(s, id, Of::Option(i))?;
                }
            }
            _ => {}
        }
        Ok(None)
    }
}
