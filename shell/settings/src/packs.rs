// SPDX-License-Identifier: MIT
//! Global themes to choose from, and installing and removing any in the Cliché format.
use crate::{line, wallpaper::FILES};
use bw_app::{map, Action, Align, App, Id, Image, Press, Ui, Value};
use cliche::{Checked, Pack, Theme, GLOBAL, WALLPAPERS};
use std::collections::BTreeMap;
use std::io::{Error, ErrorKind, Result};
use std::path::Path;
use std::sync::mpsc::{channel, Receiver, TryRecvError};

/// Of the image that stands for a theme, in pixels
const SIZE: (u32, u32) = (142, 80);
const COLUMNS: usize = 3;
/// Other pages ask for files too, with smaller numbers.
const FIRST_QUESTION: i64 = 1 << 32;

type Outcome = std::result::Result<(), String>;

/// What the user is asked right now
enum Asked {
    /// Whether to install it
    Install {
        checked: Box<Checked>,
        /// The parts that would come with it
        parts: Vec<(Id, String)>,
    },
    /// Whether to use it
    Use {
        /// What the settings call it
        wallpaper: Option<String>,
        /// The switch for the color
        accent: Option<(Id, String)>,
    },
}

/// One that is installed, with its buttons
struct Row {
    id: String,
    /// Shows its parts.
    change: Option<Id>,
    remove: Id,
}

/// What a click led to
#[derive(Default)]
pub struct Change {
    pub accent: Option<String>,
    pub wallpaper: Option<String>,
    /// Themes were installed or removed, so there may be other wallpapers.
    pub themes: bool,
}

/// A global theme to choose
#[derive(Clone, PartialEq)]
enum Choice {
    /// Parts of different ones, or something that isn't from a theme. It is there while it is in use.
    Custom,
    /// BlackWind without any
    BlackWind,
    /// One that is installed, by its id
    Theme(String),
}

pub struct Card {
    /// Holds the global themes.
    grid: Id,
    choices: Vec<(Id, Choice)>,
    /// Their images' places and paths, and those that were read
    images: Vec<(Id, String)>,
    read: BTreeMap<String, Image>,
    /// The wallpaper in use, as the settings call it
    wallpaper: String,
    /// The last tile, which installs a file
    file: Id,
    folder: Id,
    /// Holds the question.
    question: Id,
    yes: Id,
    no: Id,
    asked: Option<Asked>,
    /// The question's image, and its path
    image: Option<(Id, String)>,
    /// Holds what is installed.
    list: Id,
    rows: Vec<Row>,
    /// The theme that shows its parts
    unfolded: Option<String>,
    /// Their switches
    parts: Vec<(Id, String)>,
    questions: i64,
    /// A large theme takes a while to look at.
    checking: Option<Receiver<Result<Checked>>>,
}

fn dim(ui: &mut Ui, to: Id, text: &str) {
    let text = ui.paragraph(text);
    ui.set_class(text, "dim", true);
    ui.add(to, text);
}

/// The kind, as the user knows it
fn kind(theme: &Theme) -> &str {
    match &*theme.kind {
        GLOBAL => "Global theme",
        WALLPAPERS => "Wallpapers",
        other => other,
    }
}

/// Who made it, which version it is, and its license
fn about(theme: &Theme) -> String {
    let version = (!theme.version.is_empty()).then(|| format!("version {}", theme.version));
    let all =
        [Some(kind(theme).to_string()), Some(format!("by {}", theme.author)), version, Some(theme.license.clone())];
    all.into_iter().flatten().collect::<Vec<_>>().join(", ")
}

impl Card {
    pub fn new(ui: &mut Ui, card: Id) -> Card {
        let grid = ui.column(9.0);
        ui.set_class(grid, "looks", true);
        ui.add(card, grid);
        let question = ui.column(9.0);
        ui.set_class(question, "question", true);
        ui.set_visible(question, false);
        ui.add(card, question);
        let list = ui.column(0.0);
        ui.set_class(list, "rules", true);
        ui.add(card, list);
        let folder = ui.button("Folder…");
        ui.set_align(folder, Align::End, Align::Center);
        line(ui, card, "Install from a folder", "For themes that aren't in a ZIP or TAR file", folder);
        // Never clicked before there is a question
        let none = question;
        Card {
            grid,
            choices: vec![],
            images: vec![],
            read: BTreeMap::new(),
            wallpaper: String::new(),
            file: none,
            folder,
            question,
            yes: none,
            no: none,
            asked: None,
            image: None,
            list,
            rows: vec![],
            unfolded: None,
            parts: vec![],
            questions: FIRST_QUESTION,
            checking: None,
        }
    }

    /// The global theme that all parts in use are from. So far, wallpapers are the only kind that can be used.
    fn current(&self, packs: &[Pack]) -> Choice {
        let id = self.wallpaper.split('/').next().unwrap_or_default();
        match packs.iter().any(|p| p.theme.id == id && p.theme.kind == GLOBAL) {
            _ if self.wallpaper.is_empty() => Choice::BlackWind,
            true => Choice::Theme(id.into()),
            false => Choice::Custom,
        }
    }

    /// Show the global themes with the one that goes with this wallpaper.
    pub fn show(&mut self, app: &mut App, wallpaper: &str) -> Result<()> {
        self.wallpaper = wallpaper.into();
        let packs = cliche::installed();
        let current = self.current(&packs);
        let mut all = vec![];
        if current == Choice::Custom {
            all.push((Choice::Custom, "Custom".to_string(), wallpaper.to_string()));
        }
        all.push((Choice::BlackWind, "BlackWind".into(), String::new()));
        for Pack { theme, .. } in packs {
            if theme.kind == GLOBAL && theme.problem.is_empty() {
                all.push((Choice::Theme(theme.id), theme.name, theme.thumbnail));
            }
        }
        let ui = app.ui();
        ui.clear(self.grid);
        self.choices.clear();
        self.images.clear();
        let mut tiles = vec![];
        for (choice, name, image) in all {
            let button = ui.empty_button(Press::Click);
            ui.set_label(button, &name);
            ui.set_class(button, "chosen", choice == current);
            // Until there is an image
            ui.set_class(button, "plain", true);
            if let Some(read) = self.read.get(&image) {
                ui.set_backdrop(button, Some(read.clone()));
            }
            self.choices.push((button, choice));
            if !image.is_empty() {
                self.images.push((button, image));
            }
            tiles.push((button, name));
        }
        self.file = ui.empty_button(Press::Click);
        ui.set_label(self.file, "Install a theme");
        ui.set_enabled(self.file, self.checking.is_none());
        let plus = ui.text("+");
        ui.set_class(plus, "plus", true);
        ui.set_expand(plus, true, true);
        ui.set_align(plus, Align::Center, Align::Center);
        ui.add(self.file, plus);
        tiles.push((self.file, "Install…".into()));
        for some in tiles.chunks(COLUMNS) {
            let row = ui.row(9.0);
            for (button, name) in some {
                let tile = ui.column(6.0);
                let name = ui.short_text(name);
                ui.set_align(name, Align::Center, Align::Center);
                ui.add(tile, *button);
                ui.add(tile, name);
                ui.add(row, tile);
            }
            ui.add(self.grid, row);
        }
        for (_, path) in self.images.iter().filter(|i| !self.read.contains_key(&i.1)) {
            app.session.read_picture(path, SIZE.0, SIZE.1)?;
        }
        Ok(())
    }

    /// Show what is installed.
    pub fn list(&mut self, ui: &mut Ui) {
        // An update may have changed them.
        self.read.clear();
        ui.clear(self.list);
        self.rows.clear();
        self.parts.clear();
        for Pack { theme, parts } in cliche::installed() {
            let buttons = ui.row(6.0);
            ui.set_align(buttons, Align::End, Align::Center);
            let is_fine = theme.problem.is_empty();
            let is_open = self.unfolded.as_ref() == Some(&theme.id);
            let change = (!parts.is_empty()).then(|| {
                let says = if is_open { "Close" } else { "Change" };
                let b = ui.button(says);
                ui.set_label(b, &format!("{says} {}", theme.name));
                ui.add(buttons, b);
                b
            });
            let remove = ui.button("Remove");
            ui.set_label(remove, &format!("Remove {}", theme.name));
            ui.add(buttons, remove);
            let says = if is_fine { about(&theme) } else { format!("Can't be used: {}", theme.problem) };
            line(ui, self.list, &theme.name, &says, buttons);
            ui.set_label(buttons, "");
            self.rows.push(Row { id: theme.id, change, remove });
            if !is_open {
                continue;
            }
            let inside = ui.column(0.0);
            ui.set_class(inside, "inside", true);
            ui.add(self.list, inside);
            for part in parts {
                let is_fine = part.problem.is_empty();
                let switch = ui.switch(is_fine && !part.disabled);
                let name = if part.name.is_empty() { &part.id } else { &part.name };
                let says = if is_fine { about(&part) } else { format!("Can't be used: {}", part.problem) };
                line(ui, inside, name, &says, switch);
                ui.set_enabled(switch, is_fine);
                self.parts.push((switch, part.id));
            }
        }
        ui.set_visible(self.list, !self.rows.is_empty());
    }

    /// Have the user choose a file or folder. The answer comes as a call, see [`Card::chosen`].
    fn browse(&mut self, app: &mut App, is_folder: bool) -> Result<Outcome> {
        self.questions += 1;
        let mut body = map([
            ("id", self.questions.into()),
            ("title", if is_folder { "Choose the folder of a theme" } else { "Choose a theme" }.into()),
            ("kind", if is_folder { "folder" } else { "open" }.into()),
            ("accept", "Choose".into()),
        ]);
        let patterns = ["*.zip", "*.tar", "*.tar.gz", "*.tgz"].map(Value::from).to_vec();
        let themes = map([("name", "Themes".into()), ("patterns", Value::List(patterns))]);
        let all = map([("name", "All files".into()), ("patterns", Value::List(vec!["*".into()]))]);
        if let (Value::Map(m), false) = (&mut body, is_folder) {
            m.insert("filters".into(), Value::List(vec![themes, all]));
        }
        app.session.post(FILES, "forget-files", map([("id", (self.questions - 1).into())]))?;
        match app.session.call(FILES, "choose-files", body) {
            Ok(_) => Ok(Ok(())),
            Err(e) if e.kind() == ErrorKind::Other => Ok(Err(format!("Can't ask for a file: {e}"))),
            Err(e) => Err(e),
        }
    }

    /// The answer to that, or false if it is for someone else.
    pub fn chosen(&mut self, app: &mut App, answer: &Value) -> bool {
        let id = answer.get("id").and_then(Value::int).unwrap_or(0);
        if id < FIRST_QUESTION {
            return false;
        }
        let path = answer.get("paths").and_then(Value::list).and_then(|p| p.first()).and_then(Value::str);
        if let (Some(path), true) = (path, id == self.questions) {
            self.close(app.ui());
            let (tell, checking) = channel();
            let path = path.to_string();
            std::thread::spawn(move || {
                if let Err(unwanted) = tell.send(cliche::check(&path)) {
                    drop(unwanted.0.map(|c| cliche::forget(&c.place)));
                }
            });
            self.checking = Some(checking);
            dim(app.ui(), self.question, "Looking at the theme…");
            app.ui().set_visible(self.question, true);
            self.enable(app.ui(), false);
        }
        true
    }

    fn enable(&self, ui: &mut Ui, on: bool) {
        for id in [self.file, self.folder] {
            ui.set_enabled(id, on);
        }
    }

    /// Whether to look every moment if a theme has been checked.
    pub fn is_busy(&self) -> bool {
        self.checking.is_some()
    }

    /// Ask about the theme once it has been checked. None if there is nothing new.
    pub fn poll(&mut self, app: &mut App) -> Result<Option<Outcome>> {
        let Some(checking) = &self.checking else { return Ok(None) };
        let checked = match checking.try_recv() {
            Err(TryRecvError::Empty) => return Ok(None),
            Err(TryRecvError::Disconnected) => Err(Error::other("it broke the reader")),
            Ok(checked) => checked,
        };
        self.checking = None;
        self.close(app.ui());
        self.enable(app.ui(), true);
        Ok(Some(match checked {
            Ok(c) => {
                self.ask_install(app, c)?;
                Ok(())
            }
            Err(e) => Err(format!("This theme can't be installed: {e}")),
        }))
    }

    /// Forget the question.
    pub fn close(&mut self, ui: &mut Ui) {
        if let Some(Asked::Install { checked, .. }) = self.asked.take() {
            cliche::forget(&checked.place);
        }
        self.image = None;
        ui.clear(self.question);
        ui.set_visible(self.question, false);
        (self.yes, self.no) = (self.question, self.question);
    }

    /// The beginning of a question: the theme's image and what it is.
    fn begin(&mut self, app: &mut App, theme: &Theme, title: &str) -> Result<()> {
        let ui = app.ui();
        let head = ui.row(12.0);
        ui.add(self.question, head);
        if !theme.thumbnail.is_empty() {
            let image = ui.text("");
            ui.set_class(image, "thumbnail", true);
            ui.set_align(image, Align::Start, Align::Center);
            ui.add(head, image);
            self.image = Some((image, theme.thumbnail.clone()));
        }
        let texts = ui.column(3.0);
        ui.set_expand(texts, true, false);
        ui.set_align(texts, Align::Fill, Align::Center);
        ui.add(head, texts);
        let title = ui.paragraph(title);
        ui.set_class(title, "title", true);
        ui.add(texts, title);
        dim(ui, texts, &about(theme));
        if !theme.thumbnail.is_empty() {
            app.session.read_picture(&theme.thumbnail, SIZE.0, SIZE.1)?;
        }
        Ok(())
    }

    fn end(&mut self, app: &mut App, yes: &str) {
        let ui = app.ui();
        let buttons = ui.row(6.0);
        ui.set_align(buttons, Align::End, Align::Center);
        (self.no, self.yes) = (ui.button("Cancel"), ui.button(yes));
        ui.set_class(self.yes, "main", true);
        ui.add(buttons, self.no);
        ui.add(buttons, self.yes);
        ui.add(self.question, buttons);
        ui.set_visible(self.question, true);
        self.reveal(app);
    }

    /// Scroll to the question, if there is one.
    pub fn reveal(&self, app: &mut App) {
        if self.yes != self.question {
            app.reveal(self.yes);
        }
    }

    fn ask_install(&mut self, app: &mut App, checked: Checked) -> Result<()> {
        let Pack { theme, parts: all } = &checked.new;
        self.begin(app, theme, &format!("Install {}?", theme.name))?;
        let ui = app.ui();
        if let Some(Pack { theme: old, .. }) = &checked.old {
            // Anyone can make a theme with this id.
            let text = match &*old.problem {
                "" => format!("It replaces {}: {}", old.name, about(old)),
                _ => format!("It replaces {}, which can't be used", old.id),
            };
            let replaces = ui.paragraph(&text);
            ui.set_class(replaces, "experimental", true);
            ui.add(self.question, replaces);
        }
        for text in &theme.warnings {
            dim(ui, self.question, text);
        }
        let mut parts = vec![];
        for part in all {
            if !part.problem.is_empty() {
                dim(ui, self.question, &format!("{} can't be used: {}", part.id, part.problem));
                continue;
            }
            // An update leaves off what was off.
            let old = checked.old.iter().flat_map(|o| &o.parts);
            let switch = ui.switch(!old.into_iter().any(|o| o.id == part.id && o.disabled));
            line(ui, self.question, &part.name, &about(part), switch);
            parts.push((switch, part.id.clone()));
        }
        let yes = if checked.old.is_some() { "Replace" } else { "Install" };
        self.asked = Some(Asked::Install { checked: Box::new(checked), parts });
        self.end(app, yes);
        Ok(())
    }

    fn ask_use(&mut self, app: &mut App, id: &str) -> Result<Outcome> {
        self.close(app.ui());
        let Some(pack) = cliche::installed().into_iter().find(|p| p.theme.id == id) else {
            return Ok(Err("This theme isn't installed any more".into()));
        };
        self.begin(app, &pack.theme, &format!("Use {}?", pack.theme.name))?;
        let start = format!("{id}/");
        let mut wallpapers = cliche::wallpapers();
        wallpapers.retain(|w| w.reference.starts_with(&start));
        let about = if wallpapers.len() > 1 { "Its others are in the list of wallpapers" } else { "" };
        let wallpaper = wallpapers.into_iter().next();
        let ui = app.ui();
        if let Some(w) = &wallpaper {
            let name = ui.text(&w.name);
            line(ui, self.question, "Wallpaper", about, name);
        }
        let accent = (!pack.theme.accent.is_empty()).then(|| {
            let both = ui.row(9.0);
            ui.set_align(both, Align::End, Align::Center);
            let color = ui.text("");
            ui.set_class(color, "suggested-accent", true);
            let switch = ui.switch(false);
            ui.add(both, color);
            ui.add(both, switch);
            line(ui, self.question, "Its accent color", "Instead of yours", both);
            ui.set_label(both, "");
            ui.set_label(switch, "Its accent color");
            (switch, pack.theme.accent)
        });
        if wallpaper.is_none() && accent.is_none() {
            dim(ui, self.question, "It has nothing that BlackWind can use yet.");
        }
        self.asked = Some(Asked::Use { wallpaper: wallpaper.map(|w| w.reference), accent });
        self.end(app, "Use");
        Ok(Ok(()))
    }

    /// The style of the color in the question
    pub fn css(&self) -> String {
        match &self.asked {
            Some(Asked::Use { accent: Some((_, color)), .. }) => {
                format!(".suggested-accent {{ background: {color} }}\n")
            }
            _ => String::new(),
        }
    }

    /// An image was read. It may be for someone else.
    pub fn arrived(&mut self, ui: &mut Ui, path: &str, image: &Option<Image>) {
        for (button, _) in self.images.iter().filter(|i| i.1 == path) {
            ui.set_backdrop(*button, image.clone());
            if let Some(image) = image {
                self.read.insert(path.into(), image.clone());
            }
        }
        if let Some((id, _)) = self.image.as_ref().filter(|i| i.1 == path) {
            ui.set_backdrop(*id, image.clone());
            ui.set_visible(*id, image.is_some());
        }
    }

    /// None if it was something else.
    pub fn action(&mut self, app: &mut App, action: &Action) -> Result<Option<std::result::Result<Change, String>>> {
        if let Action::Toggled(id, on) = *action {
            if let Some((_, part)) = self.parts.iter().find(|p| p.0 == id) {
                let global = self.unfolded.as_deref().unwrap_or_default();
                let done = cliche::disable(global, part, !on).map_err(|e| format!("Can't change it: {e}"));
                if done.is_err() {
                    app.ui().set_on(id, !on);
                }
                return Ok(Some(done.map(|()| Change { themes: true, ..Default::default() })));
            }
        }
        let Action::Clicked(id) = *action else {
            // Switches in the question count when it is answered.
            return Ok(self.is_ours(action).then(|| Ok(Change::default())));
        };
        let nothing = |o: Outcome| Some(o.map(|()| Change::default()));
        if id == self.file || id == self.folder {
            return self.browse(app, id == self.folder).map(nothing);
        }
        if self.asked.is_some() && id == self.no {
            self.close(app.ui());
            return Ok(nothing(Ok(())));
        }
        if self.asked.is_some() && id == self.yes {
            return self.answer(app).map(Some);
        }
        if let Some(row) = self.rows.iter().find(|r| r.change == Some(id)) {
            self.unfolded = Some(row.id.clone()).filter(|id| self.unfolded.as_ref() != Some(id));
            let theme = row.id.clone();
            let ui = app.ui();
            self.list(ui);
            // The keyboard stays where it was.
            ui.focus(self.rows.iter().find(|r| r.id == theme).and_then(|r| r.change));
            return Ok(nothing(Ok(())));
        }
        if let Some((_, choice)) = self.choices.iter().find(|c| c.0 == id) {
            return match choice.clone() {
                Choice::Theme(theme) => self.ask_use(app, &theme).map(nothing),
                Choice::Custom => Ok(nothing(Ok(()))),
                Choice::BlackWind => {
                    self.close(app.ui());
                    Ok(Some(Ok(Change { wallpaper: Some(String::new()), ..Default::default() })))
                }
            };
        }
        let Some(theme) = self.rows.iter().find(|r| r.remove == id).map(|r| r.id.clone()) else { return Ok(None) };
        self.close(app.ui());
        let gone = cliche::remove(&theme).map_err(|e| format!("Can't remove it: {e}"));
        self.list(app.ui());
        Ok(Some(gone.map(|()| Change { themes: true, ..Default::default() })))
    }

    fn is_ours(&self, action: &Action) -> bool {
        let Action::Toggled(id, _) = action else { return false };
        match &self.asked {
            Some(Asked::Install { parts, .. }) => parts.iter().any(|p| p.0 == *id),
            Some(Asked::Use { accent, .. }) => accent.as_ref().is_some_and(|a| a.0 == *id),
            None => false,
        }
    }

    fn answer(&mut self, app: &mut App) -> Result<std::result::Result<Change, String>> {
        match self.asked.take() {
            Some(Asked::Install { checked, parts }) => {
                let disabled: Vec<String> =
                    parts.into_iter().filter(|p| !app.ui().is_on(p.0)).map(|(_, id)| id).collect();
                let done = cliche::install(&checked.place, &disabled);
                if done.is_err() {
                    cliche::forget(&checked.place);
                }
                self.close(app.ui());
                self.list(app.ui());
                if let Err(e) = done {
                    return Ok(Err(format!("Can't install it: {e}")));
                }
                // Those of other kinds are used one by one.
                if checked.new.theme.kind == GLOBAL {
                    if let Err(why) = self.ask_use(app, &checked.new.theme.id)? {
                        return Ok(Err(why));
                    }
                }
                Ok(Ok(Change { themes: true, ..Default::default() }))
            }
            Some(Asked::Use { wallpaper, accent }) => {
                let accent = accent.filter(|a| app.ui().is_on(a.0)).map(|(_, color)| color);
                self.close(app.ui());
                Ok(Ok(Change { accent, wallpaper, themes: false }))
            }
            None => Ok(Ok(Change::default())),
        }
    }
}

/// Whether a wallpaper belongs to a theme that is gone, or has no such picture any more.
pub fn is_gone(wallpaper: &str) -> bool {
    !wallpaper.is_empty() && !Path::new(wallpaper).is_absolute() && cliche::wallpaper(wallpaper).is_err()
}
