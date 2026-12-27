// SPDX-License-Identifier: MIT
//! The picture behind everything, chosen from built-ins and the user's saved picks.
use crate::{card, line};
use bw_app::{Action, Align, App, Id, Image, Press, Ui};
use std::io::{Error, Result};
use std::path::{Path, PathBuf};

/// Of the pictures in the list, in pixels
const SIZE: (u32, u32) = (142, 80);
const COLUMNS: usize = 3;
const PER_PAGE: usize = 2 * COLUMNS;
const MAX_RECENT: usize = 24;

enum BrowseEntry {
    Folder(PathBuf),
    Picture(PathBuf),
}

pub struct Card {
    /// Holds the pictures of one page.
    grid: Id,
    all: Vec<String>,
    page: usize,
    shown: Vec<(Id, String)>,
    back: Id,
    /// Says which page this is.
    place: Id,
    on: Id,
    none: Id,
    path: Id,
    choose: Id,
    browse: Id,
    browser: Id,
    folder: Id,
    up: Id,
    done: Id,
    items: Id,
    entries: Vec<(Id, BrowseEntry)>,
    browse_path: PathBuf,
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
    if !current.is_empty() && !paths.iter().any(|path| path == current) {
        paths.insert(0, current.into());
        paths.truncate(MAX_RECENT);
    }
    paths
}

fn save_recent(paths: &[String]) -> Result<()> {
    let path = history_path().ok_or_else(|| Error::other("neither XDG_CONFIG_HOME nor HOME is set"))?;
    let folder = path.parent().ok_or_else(|| Error::other("can't find the settings folder"))?;
    std::fs::create_dir_all(folder)?;
    let next = path.with_extension(format!("{}", std::process::id()));
    std::fs::write(&next, paths.join("\n") + "\n")?;
    std::fs::rename(next, path)
}

fn home_pictures() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let pictures = home.join("Pictures");
    if pictures.is_dir() {
        pictures
    } else {
        home
    }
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
        line(ui, card, "Another file", "PNG, JPEG or WebP", file);
        ui.set_label(path, "Path of a picture");

        let browser = ui.column(5.0);
        ui.set_class(browser, "browser", true);
        ui.set_visible(browser, false);
        let location = ui.row(6.0);
        let folder = ui.short_text("");
        ui.set_expand(folder, true, false);
        ui.set_align(folder, Align::Fill, Align::Center);
        let up = ui.button("Up");
        let done = ui.button("Done");
        for id in [folder, up, done] {
            ui.add(location, id);
        }
        ui.add(browser, location);
        let items = ui.scroll();
        ui.set_class(items, "browser-items", true);
        ui.set_expand(items, true, false);
        ui.add(browser, items);
        ui.add(card, browser);
        let (all, shown, used) = (vec![], vec![], String::new());
        let card = Card {
            grid,
            all,
            page: 0,
            shown,
            back,
            place,
            on,
            none,
            path,
            choose,
            browse,
            browser,
            folder,
            up,
            done,
            items,
            entries: vec![],
            browse_path: home_pictures(),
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
        if !path.is_empty() {
            all.retain(|old| old != path);
            all.insert(0, path.into());
        }
        all.truncate(MAX_RECENT);
        save_recent(&all)?;
        self.page = 0;
        self.all = all;
        self.turn(app)
    }

    /// These are all there are. Begin where the one in use is.
    pub fn list(&mut self, app: &mut App, all: Vec<String>) -> Result<()> {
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
                ui.set_label(button, path.rsplit('/').next().unwrap_or(path));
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

    fn browse(&mut self, app: &mut App) -> Result<()> {
        let mut folders = vec![];
        let mut pictures = vec![];
        let result = std::fs::read_dir(&self.browse_path);
        match result {
            Ok(items) => {
                for item in items.flatten() {
                    let path = item.path();
                    if path.is_dir() {
                        folders.push(path);
                    } else if path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| ["png", "jpg", "jpeg", "webp"].iter().any(|ok| e.eq_ignore_ascii_case(ok)))
                    {
                        pictures.push(path);
                    }
                }
            }
            Err(e) => {
                let ui = app.ui();
                ui.clear(self.items);
                let error = ui.paragraph(&format!("Can't open this folder: {e}"));
                ui.set_class(error, "dim", true);
                ui.add(self.items, error);
                return Ok(());
            }
        }
        folders.sort_by_key(|path| path.file_name().unwrap_or_default().to_string_lossy().to_lowercase());
        pictures.sort_by_key(|path| path.file_name().unwrap_or_default().to_string_lossy().to_lowercase());
        let ui = app.ui();
        ui.set_text(self.folder, &self.browse_path.to_string_lossy());
        ui.set_enabled(self.up, self.browse_path.parent().is_some());
        ui.clear(self.items);
        self.entries.clear();
        let mut all = folders.into_iter().map(|path| (path, true)).collect::<Vec<_>>();
        all.extend(pictures.into_iter().map(|path| (path, false)));
        for (path, is_folder) in all {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let button = ui.button(if is_folder { format!("{name} /") } else { name.into_owned() }.as_str());
            ui.set_align(button, Align::Fill, Align::Center);
            ui.add(self.items, button);
            self.entries.push((button, if is_folder { BrowseEntry::Folder(path) } else { BrowseEntry::Picture(path) }));
        }
        if self.entries.is_empty() {
            let empty = ui.paragraph("No folders or supported pictures here.");
            ui.set_class(empty, "dim", true);
            ui.add(self.items, empty);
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
                    let name = ui.short_text(path.rsplit('/').next().unwrap_or(&path));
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
            return Some(Err(format!("Can't read {path}. It has to be a PNG, JPEG or WebP picture.")));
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
            self.browse_path = home_pictures();
            app.ui().set_visible(self.browser, true);
            self.browse(app)?;
            return Ok(None);
        }
        if id == self.done {
            app.ui().set_visible(self.browser, false);
            return Ok(None);
        }
        if id == self.up {
            if let Some(parent) = self.browse_path.parent().map(Path::to_path_buf) {
                self.browse_path = parent;
                self.browse(app)?;
            }
            return Ok(None);
        }
        if let Some((_, entry)) = self.entries.iter().find(|(button, _)| *button == id) {
            match entry {
                BrowseEntry::Folder(path) => {
                    self.browse_path = path.clone();
                    self.browse(app)?;
                }
                BrowseEntry::Picture(path) => {
                    let path = path.to_string_lossy().into_owned();
                    app.ui().set_text(self.path, &path);
                    app.ui().set_visible(self.browser, false);
                    app.session.read_picture(&path, SIZE.0, SIZE.1)?;
                    self.asked = Some(path);
                }
            }
            return Ok(None);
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
