// SPDX-License-Identifier: MIT
//! Which sections are on which page. All of them are in one column, as they are in the same order on every page.
use crate::spec::{Page, Section, What, TAGS};
use bw_app::{Align, App, Id, Press, Ui};

pub struct Pages {
    /// Of those pages that have something on them
    tabs: Vec<(Id, Page)>,
    back: Id,
    title: Id,
    /// Each with what holds it
    sections: Vec<(Section, Id)>,
    links: Vec<(Id, Page)>,
    shown: Page,
    /// Where the back button leads
    before: Option<Page>,
    /// What has the keyboard although it isn't a control
    begins: Option<Id>,
}

impl Pages {
    pub fn new(ui: &mut Ui, sections: Vec<Section>, first: Page) -> Pages {
        // In a narrow window, such as a tile, they take several rows.
        let row = ui.flow(4.0);
        ui.set_class(row, "tabs", true);
        ui.add(ui.root(), row);
        let mut tabs = vec![];
        for (id, name) in TAGS {
            let page = Page::Tag(id);
            if !sections.iter().any(|s| s.on.contains(&page)) {
                continue;
            }
            let button = ui.button(name);
            ui.set_align(button, Align::Center, Align::Center);
            ui.set_label(button, name);
            ui.add(row, button);
            tabs.push((button, page));
        }

        let scroll = ui.scroll();
        ui.set_expand(scroll, true, true);
        ui.add(ui.root(), scroll);
        let column = ui.column(10.0);
        ui.set_class(column, "page", true);
        ui.add(scroll, column);
        let header = ui.row(8.0);
        ui.set_class(header, "page-title", true);
        let back = ui.button("‹");
        ui.set_label(back, "Back");
        let title = ui.text("");
        ui.set_class(title, "title", true);
        ui.set_align(title, Align::Fill, Align::Center);
        ui.add(header, back);
        ui.add(header, title);
        ui.add(column, header);

        let mut links = vec![];
        let mut held = vec![];
        for section in sections {
            let holder = ui.column(10.0);
            ui.set_class(holder, "section", true);
            ui.add(column, holder);
            if section.what == What::Link {
                let link = ui.empty_button(Press::Click);
                ui.set_class(link, "link", true);
                ui.set_label(link, &section.title);
                let row = ui.row(8.0);
                ui.set_expand(row, true, false);
                ui.set_align(row, Align::Fill, Align::Center);
                let name = ui.short_text(&section.title);
                ui.set_expand(name, true, false);
                ui.add(row, name);
                let arrow = ui.text("›");
                ui.add(row, arrow);
                ui.add(link, row);
                ui.add(holder, link);
                links.push((link, Page::Sub(section.id.clone())));
            }
            held.push((section, holder));
        }
        let mut pages =
            Pages { tabs, back, title, sections: held, links, shown: first.clone(), before: None, begins: None };
        pages.select(ui, first);
        pages
    }

    /// Where the section with this id has to be
    pub fn holder(&self, id: &str) -> Id {
        self.sections.iter().find(|(s, _)| s.id == id).expect("all of ours are there").1
    }

    pub fn sections(&self) -> impl Iterator<Item = &(Section, Id)> {
        self.sections.iter()
    }

    fn select(&mut self, ui: &mut Ui, page: Page) {
        for (button, tab) in &self.tabs {
            ui.set_class(*button, "current", *tab == page);
        }
        let title = match &page {
            Page::Tag(tag) => TAGS.iter().find(|(id, _)| id == tag).map_or("", |(_, name)| name),
            Page::Sub(id) => self.sections.iter().find(|(s, _)| s.id == *id).map_or("", |(s, _)| &s.title),
        };
        ui.set_text(self.title, title);
        ui.set_visible(self.back, matches!(page, Page::Sub(_)));
        for (section, holder) in &self.sections {
            ui.set_visible(*holder, section.on.contains(&page));
        }
        self.shown = page;
    }

    /// Show a page from its beginning.
    fn open(&mut self, app: &mut App, page: Page) {
        self.before = matches!(page, Page::Sub(_)).then(|| self.shown.clone());
        self.select(app.ui(), page);
        app.reveal(self.title);
    }

    /// Show a page or a section by its id, and let the keyboard begin there.
    pub fn show(&mut self, app: &mut App, id: &str) -> Result<(), String> {
        if let Some((tag, _)) = TAGS.iter().find(|(tag, _)| *tag == id) {
            self.open(app, Page::Tag(tag));
            self.begin(app.ui(), self.title);
            return Ok(());
        }
        let found =
            self.sections.iter().find(|(s, _)| s.id == id).ok_or_else(|| format!("there is no section {id}"))?;
        let holder = found.1;
        let on = found.0.on.first().cloned().ok_or_else(|| format!("{id} is on no page"))?;
        if !found.0.on.contains(&self.shown) {
            self.open(app, on);
        }
        let last = self.sections.iter().rev().find(|(s, _)| s.on.contains(&self.shown)).map(|(_, holder)| *holder);
        // From below, so that its beginning is at the top.
        app.reveal(last.unwrap_or(holder));
        app.reveal(holder);
        self.begin(app.ui(), holder);
        Ok(())
    }

    /// Tab goes on from here.
    fn begin(&mut self, ui: &mut Ui, at: Id) {
        if let Some(old) = self.begins.replace(at) {
            ui.set_focusable(old, false);
        }
        ui.set_focusable(at, true);
        ui.focus(Some(at));
    }

    /// Returns whether it was one of the buttons here.
    pub fn clicked(&mut self, app: &mut App, id: Id) -> bool {
        let to = match self.tabs.iter().chain(&self.links).find(|(button, _)| *button == id) {
            Some((_, page)) => page.clone(),
            None if id == self.back => self.before.clone().unwrap_or(self.tabs[0].1.clone()),
            None => return false,
        };
        self.open(app, to);
        true
    }
}
