// SPDX-License-Identifier: MIT
//! The picture behind everything, chosen from the user's saved picks and installed themes.
use crate::{card, line};
use bw_app::{map, Action, Align, App, Id, Image, Press, Ui, Value};
use std::collections::BTreeMap;
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};

/// Of the pictures in the list, in pixels
const SIZE: (u32, u32) = (142, 80);
const COLUMNS: usize = 3;
const PER_PAGE: usize = 2 * COLUMNS;
/// The program that has the user choose files
pub const FILES: &str = "files";
const MAX_RECENT: usize = 24;

pub struct Card {
    /// Holds the pictures of one page.
    grid: Id,
    all: Vec<String>,
    page: usize,
    shown: Vec<(Id, String)>,
    /// What those of themes are called
    names: BTreeMap<String, String>,
    back: Id,
    /// Says which page this is.
    place: Id,
    on: Id,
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
        let grid = ui.column(9.0);
        ui.set_class(grid, "pictures", true);
        let looking = ui.text("Looking for pictures…");
        ui.set_class(looking, "dim", true);
        ui.add(grid, looking);
        ui.add(card, grid);

        let pages = ui.row(6.0);
        ui.set_class(pages, "moves", true);
        let back = ui.button("‹");
        ui.set_label(back, "Earlier pictures");
        let place = ui.text("");
        ui.set_align(place, Align::Fill, Align::Center);
        let on = ui.button("›");
        ui.set_label(on, "More pictures");
        let space = ui.row(0.0);
        ui.set_expand(space, true, false);
        let none = ui.button("No picture");
        for id in [back, place, on, space, none] {
            ui.add(pages, id);
        }
        ui.add(card, pages);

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

        let (all, shown, used) = (vec![], vec![], String::new());
        let card = Card {
            grid,
            all,
            page: 0,
            shown,
            names: BTreeMap::new(),
            back,
            place,
            on,
            none,
            path,
            choose,
            browse,
            questions: 0,
            asked: None,
            used,
        };
        card.show_pages(ui);
        card
    }

    fn show_pages(&self, ui: &mut Ui) {
        let pages = self.all.len().div_ceil(PER_PAGE);
        for id in [self.back, self.place, self.on] {
            ui.set_visible(id, pages > 1);
        }
        // The buttons below stay where they are on the last page.
        ui.set_class(self.grid, "many", pages > 1);
        let place = if pages == 0 { String::new() } else { format!("{} of {pages}", self.page + 1) };
        ui.set_text(self.place, &place);
        ui.set_enabled(self.back, self.page > 0);
        ui.set_enabled(self.on, self.page + 1 < pages);
    }

    /// Mark the one in use.
    pub fn show(&mut self, ui: &mut Ui, used: &str) {
        self.used = used.into();
        for (id, path) in &self.shown {
            ui.set_class(*id, "chosen", path == used);
        }
        ui.set_enabled(self.none, !used.is_empty());
    }

    /// Keep a newly chosen picture in the recent list.
    pub fn remember(&mut self, app: &mut App, path: &str, previous: &str) -> Result<()> {
        let mut all = recent(previous);
        // Those of themes have their own place.
        let is_own = path.starts_with('/');
        if is_own {
            all.retain(|old| old != path);
            all.insert(0, path.into());
        }
        all.truncate(MAX_RECENT);
        save_recent(&all)?;
        if !is_own {
            return Ok(());
        }
        self.page = 0;
        self.all = self.with_themes(all);
        self.turn(app)
    }

    /// The user's own, and then those of installed themes
    fn with_themes(&mut self, mut own: Vec<String>) -> Vec<String> {
        let themes = cliche::wallpapers();
        own.extend(themes.iter().map(|w| w.reference.clone()));
        self.names = themes.into_iter().map(|w| (w.reference, format!("{}, by {}", w.name, w.author))).collect();
        own
    }

    fn name(&self, path: &str) -> String {
        self.names.get(path).cloned().unwrap_or_else(|| path.rsplit('/').next().unwrap_or(path).into())
    }

    /// Show all there are, beginning where the one in use is.
    pub fn list(&mut self, app: &mut App) -> Result<()> {
        let all = self.with_themes(recent(&self.used));
        self.page = all.iter().position(|p| *p == self.used).unwrap_or(0) / PER_PAGE;
        self.all = all;
        self.turn(app)
    }

    /// Show the pictures of this page, empty at first.
    fn turn(&mut self, app: &mut App) -> Result<()> {
        let ui = app.ui();
        ui.clear(self.grid);
        self.shown.clear();
        if self.all.is_empty() {
            let text = ui.paragraph("No saved wallpapers yet. Use Browse to choose one.");
            ui.set_class(text, "dim", true);
            ui.add(self.grid, text);
        }
        let on_page = self.all.iter().skip(self.page * PER_PAGE).take(PER_PAGE);
        for paths in on_page.collect::<Vec<_>>().chunks(COLUMNS) {
            let row = ui.row(9.0);
            for path in paths {
                let button = ui.empty_button(Press::Click);
                ui.set_label(button, &self.name(path));
                ui.add(row, button);
                self.shown.push((button, path.to_string()));
            }
            ui.add(self.grid, row);
        }
        self.show_pages(ui);
        let used = self.used.clone();
        self.show(ui, &used);
        for (_, path) in &self.shown {
            app.session.read_picture(path, SIZE.0, SIZE.1)?;
        }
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
        if let Some((button, _)) = self.shown.iter().find(|s| s.1 == path) {
            ui.clear(*button);
            match &image {
                Some(_) => ui.set_backdrop(*button, image.clone()),
                None => {
                    let name = ui.short_text(&self.name(&path));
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
        } else if id == self.back || id == self.on {
            self.page = if id == self.on { self.page + 1 } else { self.page.saturating_sub(1) };
            self.turn(app)?;
        }
        Ok(self.shown.iter().find(|s| s.0 == id).map(|s| Ok(s.1.clone())))
    }
}
