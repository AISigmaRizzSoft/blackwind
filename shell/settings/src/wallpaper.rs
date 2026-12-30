// SPDX-License-Identifier: MIT
//! The picture behind everything, chosen from the user's saved picks, installed themes and the system's. They are
//! grouped by where they are from.
use crate::{card, line};
use bw_app::{map, Action, Align, App, Id, Image, Press, Ui, Value};
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};

/// Of the pictures in the list, in pixels
const SIZE: (u32, u32) = (142, 80);
const COLUMNS: usize = 3;
const PER_PAGE: usize = 2 * COLUMNS;
/// The program that has the user choose files
pub const FILES: &str = "files";
const MAX_RECENT: usize = 24;

const OWN: &str = "Your pictures";
const INSTALLED: &str = "Installed";
const SYSTEM: &str = "System";

/// Something to choose
struct Picture {
    /// What the settings call it
    path: String,
    name: String,
}

impl Picture {
    fn file(path: &str) -> Picture {
        Picture { path: path.into(), name: path.rsplit('/').next().unwrap_or(path).into() }
    }
}

/// Those with the same origin
struct Group {
    title: String,
    all: Vec<Picture>,
    page: usize,
    /// Holds the pictures of one page.
    grid: Id,
    shown: Vec<(Id, String)>,
    back: Id,
    /// Says which page this is.
    place: Id,
    on: Id,
}

impl Group {
    fn new(ui: &mut Ui, to: Id, title: &str, all: Vec<Picture>) -> Group {
        let head = ui.row(6.0);
        ui.set_class(head, "origin", true);
        let name = ui.short_text(title);
        ui.set_class(name, "dim", true);
        ui.set_expand(name, true, false);
        ui.set_align(name, Align::Fill, Align::Center);
        let back = ui.button("‹");
        ui.set_label(back, &format!("{title}: earlier pictures"));
        let place = ui.text("");
        ui.set_align(place, Align::Fill, Align::Center);
        let on = ui.button("›");
        ui.set_label(on, &format!("{title}: more pictures"));
        for id in [name, back, place, on] {
            ui.add(head, id);
        }
        ui.add(to, head);
        let grid = ui.column(9.0);
        ui.set_class(grid, "pictures", true);
        ui.add(to, grid);
        Group { title: title.into(), all, page: 0, grid, shown: vec![], back, place, on }
    }

    /// Show the pictures of this page, empty at first.
    fn turn(&mut self, app: &mut App, used: &str) -> Result<()> {
        let ui = app.ui();
        ui.clear(self.grid);
        self.shown.clear();
        let pages = self.all.len().div_ceil(PER_PAGE);
        let on_page: Vec<_> = self.all.iter().skip(self.page * PER_PAGE).take(PER_PAGE).collect();
        for pictures in on_page.chunks(COLUMNS) {
            let row = ui.row(9.0);
            for picture in pictures {
                let button = ui.empty_button(Press::Click);
                ui.set_label(button, &picture.name);
                ui.set_class(button, "chosen", picture.path == used);
                ui.add(row, button);
                self.shown.push((button, picture.path.clone()));
            }
            ui.add(self.grid, row);
        }
        for id in [self.back, self.place, self.on] {
            ui.set_visible(id, pages > 1);
        }
        // What is below stays where it is on the last page.
        ui.set_class(self.grid, "many", pages > 1);
        ui.set_text(self.place, &format!("{} of {pages}", self.page + 1));
        ui.set_enabled(self.back, self.page > 0);
        ui.set_enabled(self.on, self.page + 1 < pages);
        for (_, path) in &self.shown {
            app.session.read_picture(path, SIZE.0, SIZE.1)?;
        }
        Ok(())
    }
}

pub struct Card {
    /// Holds the groups.
    list: Id,
    groups: Vec<Group>,
    /// Those that the system has
    system: Vec<String>,
    none: Id,
    path: Id,
    choose: Id,
    browse: Id,
    /// How often files were asked for
    questions: i64,
    /// From the entry, not known to be a picture yet.
    asked: Option<String>,
    /// The one in use. Empty for none.
    used: String,
}

/// A path that the user typed.
fn full(typed: &str) -> String {
    let typed = typed.trim();
    match (typed.strip_prefix("~/"), std::env::var("HOME")) {
        (Some(rest), Ok(home)) => format!("{home}/{rest}"),
        _ => typed.into(),
    }
}

fn history_path() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    Some(var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config")))?.join("blackwind/wallpapers"))
}

pub fn recent(current: &str) -> Vec<String> {
    let text = history_path().and_then(|path| std::fs::read_to_string(path).ok()).unwrap_or_default();
    let mut paths = vec![];
    for path in text.lines().map(str::trim).filter(|path| path.starts_with('/')) {
        if !paths.iter().any(|old| old == path) {
            paths.push(path.to_string());
        }
        if paths.len() == MAX_RECENT {
            break;
        }
    }
    if current.starts_with('/') && !paths.iter().any(|path| path == current) {
        paths.insert(0, current.into());
        paths.truncate(MAX_RECENT);
    }
    paths
}

fn save_recent(paths: &[String]) -> Result<()> {
    let path = history_path().ok_or_else(|| Error::other("there is no home folder"))?;
    let folder = path.parent().ok_or_else(|| Error::other("can't find the settings folder"))?;
    std::fs::create_dir_all(folder)?;
    let next = path.with_extension(format!("{}", std::process::id()));
    std::fs::write(&next, paths.join("\n") + "\n")?;
    std::fs::rename(next, path)
}

impl Card {
    pub fn new(ui: &mut Ui, page: Id) -> Card {
        let card = card(ui, page, "Wallpaper");
        let list = ui.column(0.0);
        ui.add(card, list);
        let below = ui.row(0.0);
        ui.set_class(below, "moves", true);
        let space = ui.row(0.0);
        ui.set_expand(space, true, false);
        let none = ui.button("No picture");
        ui.add(below, space);
        ui.add(below, none);
        ui.add(card, below);

        let file = ui.row(6.0);
        ui.set_align(file, Align::Fill, Align::Center);
        let path = ui.entry("", "~/picture.jpg");
        let browse = ui.button("Browse…");
        let choose = ui.button("Use");
        ui.add(file, path);
        ui.add(file, browse);
        ui.add(file, choose);
        line(ui, card, "Another file", "PNG, JPEG, WebP, GIF or SVG", file);
        ui.set_label(path, "Path of a picture");

        let (groups, system, used) = (vec![], vec![], String::new());
        Card { list, groups, system, none, path, choose, browse, questions: 0, asked: None, used }
    }

    /// Mark the one in use.
    pub fn show(&mut self, ui: &mut Ui, used: &str) {
        self.used = used.into();
        for (id, path) in self.groups.iter().flat_map(|g| &g.shown) {
            ui.set_class(*id, "chosen", path == used);
        }
        ui.set_enabled(self.none, !used.is_empty());
    }

    /// The user's own among these
    fn own(&self, paths: Vec<String>) -> Vec<String> {
        paths.into_iter().filter(|p| !self.system.contains(p)).collect()
    }

    /// Keep a newly chosen picture in the recent list.
    pub fn remember(&mut self, app: &mut App, path: &str, previous: &str) -> Result<()> {
        // Those of themes and the system have their own place.
        let mut all = self.own(recent(previous));
        let is_own = path.starts_with('/') && !self.system.iter().any(|p| p == path);
        if is_own {
            all.retain(|old| old != path);
            all.insert(0, path.into());
        }
        all.truncate(MAX_RECENT);
        save_recent(&all)?;
        self.used = path.into();
        match self.groups.iter_mut().find(|g| g.title == OWN) {
            _ if !is_own => Ok(()),
            Some(group) => {
                group.all = all.iter().map(|p| Picture::file(p)).collect();
                group.page = 0;
                group.turn(app, path)
            }
            None => self.list(app),
        }
    }

    /// The system's were found.
    pub fn found(&mut self, app: &mut App, system: Vec<String>) -> Result<()> {
        if system == self.system {
            return Ok(());
        }
        self.system = system;
        self.list(app)
    }

    /// Show all there are, beginning where the one in use is.
    pub fn list(&mut self, app: &mut App) -> Result<()> {
        let mut all = vec![(OWN.to_string(), vec![])];
        all[0].1 = self.own(recent(&self.used)).iter().map(|p| Picture::file(p)).collect();
        all.push((INSTALLED.into(), vec![]));
        let mut wallpapers = cliche::wallpapers();
        for pack in cliche::installed() {
            let start = format!("{}/", pack.theme.id);
            let (of_it, others) = wallpapers.into_iter().partition(|w| w.reference.starts_with(&start));
            wallpapers = others;
            let of_it = Vec::into_iter(of_it).map(|w: cliche::Wallpaper| Picture {
                name: format!("{}, by {}", w.name, w.author),
                path: w.reference,
            });
            match &*pack.theme.kind {
                cliche::GLOBAL => all.push((pack.theme.name, of_it.collect())),
                _ => all[1].1.extend(of_it),
            }
        }
        all.push((SYSTEM.into(), self.system.iter().map(|p| Picture::file(p)).collect()));
        all.retain(|g| !g.1.is_empty());

        let ui = app.ui();
        ui.clear(self.list);
        self.groups.clear();
        if all.is_empty() {
            let text = ui.paragraph("No wallpapers yet. Use Browse to choose one.");
            ui.set_class(text, "dim", true);
            ui.set_class(text, "none", true);
            ui.add(self.list, text);
        }
        for (title, pictures) in all {
            let mut group = Group::new(app.ui(), self.list, &title, pictures);
            group.page = group.all.iter().position(|p| p.path == self.used).unwrap_or(0) / PER_PAGE;
            group.turn(app, &self.used)?;
            self.groups.push(group);
        }
        let used = self.used.clone();
        self.show(app.ui(), &used);
        Ok(())
    }

    /// Have the user choose a file. The answer comes as a call, see [`Card::chosen`].
    fn browse(&mut self, app: &mut App) -> Result<std::result::Result<(), String>> {
        self.questions += 1;
        let patterns = ["*.png", "*.jpg", "*.jpeg", "*.webp", "*.gif", "*.svg"].map(Value::from).to_vec();
        let filter = map([("name", "Pictures".into()), ("patterns", Value::List(patterns))]);
        let own = bwos::picture_folders().into_iter().find(|f| f.is_dir()).unwrap_or_default();
        let folder = Path::new(&self.used).parent().filter(|f| f.is_dir()).unwrap_or(&own);
        let body = map([
            ("id", self.questions.into()),
            ("title", "Choose a wallpaper".into()),
            ("accept", "Use".into()),
            ("folder", folder.to_str().unwrap_or_default().into()),
            ("filters", Value::List(vec![filter])),
        ]);
        // Only the last question counts.
        app.session.post(FILES, "forget-files", map([("id", (self.questions - 1).into())]))?;
        match app.session.call(FILES, "choose-files", body) {
            Ok(_) => Ok(Ok(())),
            Err(e) if e.kind() == ErrorKind::Other => Ok(Err(format!("Can't ask for a file: {e}"))),
            Err(e) => Err(e),
        }
    }

    /// The answer to that. The file isn't known to be a picture yet.
    pub fn chosen(&mut self, app: &mut App, answer: &Value) -> Result<()> {
        let path = answer.get("paths").and_then(Value::list).and_then(|p| p.first()).and_then(Value::str);
        if let (Some(path), Some(true)) = (path, answer.get("id").and_then(Value::int).map(|i| i == self.questions)) {
            app.session.read_picture(path, SIZE.0, SIZE.1)?;
            self.asked = Some(path.into());
        }
        Ok(())
    }

    /// A picture was read, or can't be. Returns the one from the entry, or what is
    /// wrong with it.
    pub fn arrived(
        &mut self,
        ui: &mut Ui,
        path: String,
        image: Option<Image>,
    ) -> Option<std::result::Result<String, String>> {
        for (group, button) in self.groups.iter().flat_map(|g| g.shown.iter().map(move |s| (g, s))) {
            if button.1 != path {
                continue;
            }
            let button = &button.0;
            ui.clear(*button);
            match &image {
                Some(_) => ui.set_backdrop(*button, image.clone()),
                None => {
                    let name = group.all.iter().find(|p| p.path == path).map_or("", |p| &p.name);
                    let name = ui.short_text(name);
                    ui.set_class(name, "short", true);
                    ui.set_align(name, Align::Center, Align::Center);
                    ui.set_expand(name, false, true);
                    ui.add(*button, name);
                    ui.set_enabled(*button, false);
                }
            }
        }
        self.asked.take_if(|a| *a == path)?;
        if image.is_none() {
            return Some(Err(format!("Can't read {path}. It has to be a PNG, JPEG, WebP, GIF or SVG picture.")));
        }
        ui.set_text(self.path, "");
        Some(Ok(path))
    }

    /// Returns the picture to use from now on.
    pub fn action(&mut self, app: &mut App, action: &Action) -> Result<Option<std::result::Result<String, String>>> {
        let Action::Clicked(id) = *action else { return Ok(None) };
        if id == self.none {
            return Ok(Some(Ok(String::new())));
        }
        if id == self.browse {
            return Ok(self.browse(app)?.err().map(Err));
        }
        if id == self.choose {
            let path = full(app.ui().text_of(self.path));
            if !path.starts_with('/') {
                return Ok(Some(Err("Type the whole path, beginning with / or ~/".into())));
            }
            app.session.read_picture(&path, SIZE.0, SIZE.1)?;
            self.asked = Some(path);
        } else if let Some(group) = self.groups.iter_mut().find(|g| g.back == id || g.on == id) {
            group.page = if id == group.on { group.page + 1 } else { group.page.saturating_sub(1) };
            group.turn(app, &self.used)?;
        }
        Ok(self.groups.iter().flat_map(|g| &g.shown).find(|s| s.0 == id).map(|s| Ok(s.1.clone())))
    }
}
