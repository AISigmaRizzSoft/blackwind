// SPDX-License-Identifier: MIT
//! The picture behind everything, chosen from those of the user and the system.
use crate::{card, line};
use bw_app::{Action, Align, App, Id, Image, Press, Ui};
use std::io::Result;

/// Of the pictures in the list, in pixels
const SIZE: (u32, u32) = (142, 80);
const COLUMNS: usize = 3;
const PER_PAGE: usize = 2 * COLUMNS;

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
        let choose = ui.button("Use");
        ui.add(file, path);
        ui.add(file, choose);
        line(ui, card, "Another file", "PNG, JPEG or WebP", file);
        ui.set_label(path, "Path of a picture");
        let (all, shown, used) = (vec![], vec![], String::new());
        let card = Card { grid, all, page: 0, shown, back, place, on, none, path, choose, asked: None, used };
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
        ui.set_text(self.place, &format!("{} of {pages}", self.page + 1));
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
            let text = ui.paragraph("There are no pictures in your pictures folder.");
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
