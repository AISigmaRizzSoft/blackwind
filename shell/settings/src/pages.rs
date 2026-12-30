// SPDX-License-Identifier: MIT
//! Which sections are on which page, and the bar on the left that leads there. All of them are in one column, as they
//! are in the same order on every page.
use crate::search::{self, To};
use crate::spec::{on_page, Page, Part, Section, What, MAIN, TAGS};
use bw_app::symbols::Symbol;
use bw_app::{Action, Align, App, Id, Press, Ui};

/// In a window that is less wide than this, the bar on the left only has symbols until it's needed. Then it takes all
/// of the window. It has to be more than the least that both of them need, or no window would be narrow.
fn narrow(text_size: i64) -> u32 {
    (240 + 34 * text_size) as u32
}

const SYMBOL: f32 = 20.0;

fn symbol_of(tag: &str) -> Symbol {
    match tag {
        MAIN => Symbol::Sliders,
        "appearance" => Symbol::Palette,
        "display" => Symbol::Monitor,
        "input" => Symbol::Keyboard,
        "integration" => Symbol::Plug,
        "privacy" => Symbol::Lock,
        "session" => Symbol::Session,
        "shortcuts" => Symbol::Keys,
        "windows" => Symbol::Window,
        _ => Symbol::Apps,
    }
}

fn link(ui: &mut Ui, title: &str) -> Id {
    let link = ui.empty_button(Press::Click);
    ui.set_class(link, "link", true);
    ui.set_label(link, title);
    let row = ui.row(8.0);
    ui.set_expand(row, true, false);
    ui.set_align(row, Align::Fill, Align::Center);
    let name = ui.short_text(title);
    ui.set_expand(name, true, false);
    let arrow = ui.text("›");
    ui.add(row, name);
    ui.add(row, arrow);
    ui.add(link, row);
    link
}

/// What is above some sections that belong together
fn group(ui: &mut Ui, title: &str) -> Id {
    let row = ui.row(10.0);
    ui.set_class(row, "group", true);
    if !title.is_empty() {
        let name = ui.text(title);
        ui.add(row, name);
    }
    let rule = ui.row(0.0);
    ui.set_class(rule, "rule", true);
    ui.set_expand(rule, true, false);
    ui.set_align(rule, Align::Fill, Align::Center);
    ui.add(row, rule);
    row
}

/// The bar on the left
struct Bar {
    all: Id,
    /// Shows or hides the names.
    menu: Id,
    entry: Id,
    /// Stands for the entry while there are no names.
    find: Id,
    /// Holds the list of pages.
    places: Id,
    list: Id,
    names: Vec<Id>,
    /// Holds what was found, instead of the list.
    results: Id,
    found: Id,
    hits: Vec<(Id, To)>,
    is_open: bool,
    is_narrow: bool,
    /// Next to it
    content: Id,
}

impl Bar {
    fn new(ui: &mut Ui, content: Id) -> Bar {
        let all = ui.column(2.0);
        ui.set_class(all, "side", true);
        let symbol = |ui: &mut Ui, symbol: Symbol, label: &str| {
            let button = ui.empty_button(Press::Click);
            ui.set_class(button, "symbol-button", true);
            ui.set_align(button, Align::Start, Align::Center);
            ui.set_label(button, label);
            let picture = symbol.show(ui, SYMBOL);
            ui.add(button, picture);
            button
        };
        let top = ui.row(6.0);
        ui.set_class(top, "top", true);
        let menu = symbol(ui, Symbol::Menu, "Menu");
        let entry = ui.entry("", "Search");
        ui.set_label(entry, "Search");
        ui.set_align(entry, Align::Fill, Align::Center);
        ui.add(top, menu);
        ui.add(top, entry);
        ui.add(all, top);
        let find = symbol(ui, Symbol::Search, "Search");
        ui.add(all, find);
        let scroll = |ui: &mut Ui| {
            let (scroll, column) = (ui.scroll(), ui.column(2.0));
            ui.set_expand(scroll, false, true);
            ui.add(scroll, column);
            ui.add(all, scroll);
            (scroll, column)
        };
        let (places, list) = scroll(ui);
        let (results, found) = scroll(ui);
        ui.set_visible(results, false);
        let (names, hits) = (vec![], vec![]);
        Bar {
            all,
            menu,
            entry,
            find,
            places,
            list,
            names,
            results,
            found,
            hits,
            is_open: true,
            is_narrow: false,
            content,
        }
    }

    fn add(&mut self, ui: &mut Ui, tag: &str, name: &str) -> Id {
        let button = ui.empty_button(Press::Click);
        ui.set_label(button, name);
        let row = ui.row(10.0);
        let symbol = symbol_of(tag).show(ui, SYMBOL);
        let text = ui.short_text(name);
        ui.set_align(text, Align::Fill, Align::Center);
        ui.add(row, symbol);
        ui.add(row, text);
        ui.add(button, row);
        ui.add(self.list, button);
        self.names.push(text);
        button
    }

    fn open(&mut self, ui: &mut Ui, on: bool) {
        self.is_open = on;
        let fills = on && self.is_narrow;
        ui.set_class(self.all, "strip", !on);
        ui.set_class(self.all, "fills", fills);
        ui.set_expand(self.all, fills, true);
        // What is in the bar would make it wider too.
        ui.set_expand(self.entry, fills, false);
        ui.set_visible(self.content, !fills);
        for id in self.names.iter().chain([&self.entry]) {
            ui.set_visible(*id, on);
        }
        ui.set_visible(self.find, !on);
        let finds = on && !ui.text_of(self.entry).trim().is_empty();
        ui.set_visible(self.results, finds);
        ui.set_visible(self.places, !finds);
    }

    fn set_width(&mut self, ui: &mut Ui, width: u32, text_size: i64) {
        let is_narrow = width < narrow(text_size);
        if is_narrow != self.is_narrow {
            self.is_narrow = is_narrow;
            self.open(ui, !is_narrow);
        }
    }

    /// Show what goes with the text in the entry.
    fn search(&mut self, ui: &mut Ui, sections: &[(Section, Id)]) {
        ui.clear(self.found);
        self.hits.clear();
        let typed = ui.text_of(self.entry).to_string();
        for hit in search::find(ui, sections, &typed) {
            let button = ui.empty_button(Press::Click);
            ui.set_label(button, &format!("{}, {}", hit.name, hit.place));
            ui.set_class(button, "hit", true);
            let texts = ui.column(0.0);
            for (text, is_dim) in [(&hit.name, false), (&hit.place, true)] {
                let text = ui.short_text(text);
                ui.set_class(text, "dim", is_dim);
                ui.add(texts, text);
            }
            ui.add(button, texts);
            ui.add(self.found, button);
            self.hits.push((button, hit.to));
        }
        if self.hits.is_empty() {
            let nothing = ui.paragraph("Nothing found");
            ui.set_class(nothing, "nothing", true);
            ui.add(self.found, nothing);
        }
        self.open(ui, true);
    }
}

pub struct Pages {
    bar: Bar,
    /// Of those pages that have something on them
    tabs: Vec<(Id, Page)>,
    back: Id,
    title: Id,
    /// Holds both
    header: Id,
    /// Each with what holds it
    sections: Vec<(Section, Id)>,
    /// What is above the sections of apps
    apps: Id,
    links: Vec<(Id, To)>,
    shown: Page,
    /// Where the back button leads
    before: Option<Page>,
    /// What has the keyboard although it isn't a control
    begins: Option<Id>,
    /// The line that the user looked for
    marked: Option<Id>,
}

impl Pages {
    pub fn new(ui: &mut Ui, sections: Vec<Section>) -> Pages {
        let both = ui.row(0.0);
        ui.set_expand(both, true, true);
        ui.add(ui.root(), both);
        let content = ui.column(0.0);
        ui.set_expand(content, true, true);
        let mut bar = Bar::new(ui, content);
        ui.add(both, bar.all);
        ui.add(both, content);
        let mut tabs = vec![];
        for (id, name) in TAGS {
            let page = Page::Tag(id);
            if sections.iter().any(|s| s.on.contains(&page)) {
                tabs.push((bar.add(ui, id, name), page));
            }
        }
        bar.open(ui, true);

        let scroll = ui.scroll();
        ui.set_expand(scroll, true, true);
        ui.add(content, scroll);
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
                let link = link(ui, &section.title);
                ui.add(holder, link);
                links.push((link, To::Page(Page::Sub(section.id.clone()))));
            }
            if section.what == What::Group {
                let group = group(ui, &section.title);
                ui.add(holder, group);
            }
            held.push((section, holder));
        }
        let apps = group(ui, "Apps");
        ui.add(column, apps);
        let mut pages = Pages {
            bar,
            tabs,
            back,
            title,
            header,
            sections: held,
            apps,
            links,
            shown: Page::Tag(MAIN),
            before: None,
            begins: None,
            marked: None,
        };
        let first = pages.tabs.first().map_or(Page::Tag(MAIN), |t| t.1.clone());
        pages.select(ui, first);
        pages
    }

    /// Where the section with this id has to be
    pub fn holder(&self, id: &str) -> Id {
        self.sections.iter().find(|(s, _)| s.id == id).expect("all of ours are there").1
    }

    /// Where something can go that is on all pages
    pub fn content(&self) -> Id {
        self.bar.content
    }

    /// Returns whether there is little room.
    pub fn set_width(&mut self, ui: &mut Ui, width: u32, text_size: i64) -> bool {
        self.bar.set_width(ui, width, text_size);
        self.bar.is_narrow
    }

    /// Add something that leads to a section, unless that is on no page.
    pub fn link(&mut self, ui: &mut Ui, to: Id, name: &str, section: &str) {
        if self.sections.iter().any(|(s, _)| s.id == section && !s.on.is_empty()) {
            let link = link(ui, name);
            ui.add(to, link);
            self.links.push((link, To::Section(section.into(), None)));
        }
    }

    /// What is on this page, in order
    fn parts(&self, page: &Page) -> Vec<Part> {
        on_page(&self.sections.iter().map(|s| &s.0).collect::<Vec<_>>(), page)
    }

    fn on(&self, page: &Page) -> Vec<Id> {
        self.parts(page).into_iter().map(|p| self.holder_of(p)).collect()
    }

    fn holder_of(&self, part: Part) -> Id {
        match part {
            Part::At(i) | Part::Bare(i) => self.sections[i].1,
            Part::Apps => self.apps,
        }
    }

    /// The header that has to be seen too when this section is shown
    fn above(&self, holder: Id) -> Option<Id> {
        let parts = self.parts(&self.shown);
        let at = parts.iter().position(|p| self.holder_of(*p) == holder)?;
        match parts[at] {
            Part::Bare(_) => {
                let header = parts[..at].iter().rev().find(|p| !matches!(p, Part::Bare(_)));
                Some(header.map_or(self.title, |p| self.holder_of(*p)))
            }
            // With the way back, if that's all that is above it
            _ => (at == 0 && matches!(self.shown, Page::Sub(_))).then_some(self.title),
        }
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
            Page::Group(_) => "",
        };
        ui.set_text(self.title, title);
        ui.set_visible(self.back, matches!(page, Page::Sub(_)));
        // The first page needs no name.
        ui.set_visible(self.header, page != Page::Tag(MAIN));
        let parts = self.parts(&page);
        let on = self.on(&page);
        ui.set_visible(self.apps, on.contains(&self.apps));
        for (i, (section, holder)) in self.sections.iter().enumerate() {
            ui.set_visible(*holder, on.contains(holder));
            if section.bare {
                // Its title comes first, maybe within something else.
                let mut title = *holder;
                while let Some(first) = ui.children(title).first() {
                    title = *first;
                }
                if title != *holder {
                    ui.set_visible(title, !parts.contains(&Part::Bare(i)));
                }
            }
        }
        for (i, holder) in on.into_iter().enumerate() {
            ui.move_to(holder, i + 1);
        }
        self.shown = page;
    }

    /// Show a page from its beginning.
    fn open(&mut self, app: &mut App, page: Page) {
        self.uncover(app.ui());
        // Back leads out of the subpages.
        if matches!((&page, &self.shown), (Page::Sub(_), Page::Tag(_))) {
            self.before = Some(self.shown.clone());
        }
        self.select(app.ui(), page);
        app.reveal(self.top());
    }

    /// What the page begins with
    fn top(&self) -> Id {
        match self.shown {
            Page::Tag(MAIN) => self.on(&self.shown).first().copied().unwrap_or(self.title),
            _ => self.title,
        }
    }

    /// Take away what is in the way of the page.
    fn uncover(&mut self, ui: &mut Ui) {
        if self.bar.is_narrow && self.bar.is_open {
            self.bar.open(ui, false);
        }
        self.mark(ui, None);
    }

    fn mark(&mut self, ui: &mut Ui, line: Option<Id>) {
        for (id, on) in [(self.marked, false), (line, true)] {
            if let Some(id) = id.filter(|id| ui.exists(*id)) {
                ui.set_class(id, "marked", on);
            }
        }
        self.marked = line;
    }

    /// Show something that was found.
    fn go(&mut self, app: &mut App, to: To) {
        match to {
            To::Page(page) => {
                self.open(app, page);
                self.begin(app.ui(), self.top());
            }
            To::Section(id, line) => {
                if self.show(app, &id).is_err() {
                    return;
                }
                if let Some(line) = line.filter(|l| app.ui().exists(*l)) {
                    app.reveal(line);
                    self.begin(app.ui(), line);
                    self.mark(app.ui(), Some(line));
                }
            }
        }
    }

    /// Escape was pressed. Forget what the user looks for.
    pub fn escape(&mut self, ui: &mut Ui) {
        if self.bar.is_open && !ui.text_of(self.bar.entry).is_empty() {
            ui.set_text(self.bar.entry, "");
            self.bar.open(ui, true);
            ui.focus(Some(self.bar.entry));
        }
    }

    /// Show a page, a subpage or a section by its id, and let the keyboard begin there.
    pub fn show(&mut self, app: &mut App, id: &str) -> Result<(), String> {
        if let Some((tag, _)) = TAGS.iter().find(|(tag, _)| *tag == id) {
            self.open(app, Page::Tag(tag));
            self.begin(app.ui(), self.top());
            return Ok(());
        }
        if self.sections.iter().any(|(s, _)| s.id == id && s.what == What::Link) {
            self.go(app, To::Page(Page::Sub(id.into())));
            return Ok(());
        }
        let found =
            self.sections.iter().find(|(s, _)| s.id == id).ok_or_else(|| format!("there is no section {id}"))?;
        let holder = found.1;
        let on = found.0.on.first().cloned().ok_or_else(|| format!("{id} is on no page"))?;
        self.uncover(app.ui());
        let found = self.sections.iter().find(|(s, _)| s.id == id).expect("it was there");
        if !found.0.on.contains(&self.shown) {
            self.open(app, on);
        }
        let last = self.on(&self.shown).last().copied();
        // From below, so that its beginning is at the top.
        app.reveal(last.unwrap_or(holder));
        app.reveal(holder);
        if let Some(above) = self.above(holder) {
            app.reveal(above);
        }
        self.begin(app.ui(), holder);
        Ok(())
    }

    /// Tab goes on from here.
    pub fn begin(&mut self, ui: &mut Ui, at: Id) {
        if let Some(old) = self.begins.replace(at).filter(|old| ui.exists(*old)) {
            ui.set_focusable(old, false);
        }
        ui.set_focusable(at, true);
        ui.focus(Some(at));
    }

    /// Returns whether it was about something here.
    pub fn action(&mut self, app: &mut App, action: &Action) -> bool {
        let hit = |id: Id| self.bar.hits.iter().find(|h| h.0 == id).map(|h| h.1.clone());
        match *action {
            Action::Clicked(id) if id == self.bar.menu => self.bar.open(app.ui(), !self.bar.is_open),
            Action::Clicked(id) if id == self.bar.find => {
                self.bar.open(app.ui(), true);
                app.ui().focus(Some(self.bar.entry));
            }
            Action::Changed(id) if id == self.bar.entry => self.bar.search(app.ui(), &self.sections),
            Action::Submitted(id) if id == self.bar.entry => {
                if let Some((_, to)) = self.bar.hits.first().cloned() {
                    self.go(app, to);
                }
            }
            Action::Clicked(id) => {
                if let Some(to) = hit(id) {
                    self.go(app, to);
                    return true;
                }
                if let Some((_, to)) = self.links.iter().find(|(link, _)| *link == id) {
                    match to.clone() {
                        To::Page(page) => self.open(app, page),
                        to => self.go(app, to),
                    }
                    return true;
                }
                let to = match self.tabs.iter().find(|(button, _)| *button == id) {
                    Some((_, page)) => page.clone(),
                    None if id == self.back => self.before.clone().unwrap_or(self.tabs[0].1.clone()),
                    None => return false,
                };
                self.open(app, to);
            }
            _ => return false,
        }
        true
    }
}
