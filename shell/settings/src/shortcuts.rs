// SPDX-License-Identifier: MIT
//! Which keys do something wherever the user is: BlackWind's own, those that start an app, and those that apps want.
//! The settings only have what the user has changed.
use crate::permissions::{all, text, SYSTEMB};
use crate::{card, line};
use bw_app::keyboard::Keyboard;
use bw_app::{map, Action, Align, App, Id, Ui, Value};
use bwbus::shortcuts::{all_own, keys_for, name_of, Chord, Chosen, Key, OWN, START};
use std::io::{ErrorKind, Result};

const COMPOSITOR: &str = "compositor";
/// How many apps to suggest
const MOST_FOUND: usize = 5;

/// One that an app wants
#[derive(Clone, Default)]
struct Wish {
    id: String,
    app: String,
    about: String,
    wants: Option<Chord>,
    keys: Option<Chord>,
    /// Something else has these keys.
    taken: bool,
}

/// The buttons of one line
struct Row {
    id: String,
    keys: Id,
    /// Back to what it was, or away with it
    back: Option<Id>,
}

pub struct Card {
    keyboard: Option<Keyboard>,
    /// For each group of [`OWN`]
    own: Vec<Id>,
    starts: Id,
    entry: Id,
    /// Holds what can be added.
    found: Id,
    suggestions: Vec<(Id, String)>,
    /// Holds the whole section about apps, and only their lines
    of_apps: Id,
    list: Id,
    wishes: Vec<Wish>,
    rows: Vec<Row>,
    /// Ids and names of those in the launcher, once they were needed
    apps: Vec<(String, String)>,
    /// What the user presses keys for now
    records: Option<String>,
}

impl Card {
    /// The row goes to the top.
    pub fn new(ui: &mut Ui, page: Id, top: Id) -> Card {
        let note = ui.paragraph(
            "Click on the keys of something and press others. Backspace is for none, and Escape leaves it as it is.",
        );
        ui.set_class(note, "dim", true);
        ui.set_expand(note, true, false);
        ui.set_align(note, Align::Fill, Align::Center);
        ui.add_at(top, note, 0);
        ui.add(page, top);
        let list = |ui: &mut Ui, card: Id| {
            let list = ui.column(0.0);
            ui.set_class(list, "rules", true);
            ui.add(card, list);
            list
        };
        let own = OWN.iter().map(|(name, _)| {
            let c = card(ui, page, name);
            list(ui, c)
        });
        let own = own.collect();
        let start = card(ui, page, "Start apps");
        let starts = list(ui, start);
        ui.set_visible(starts, false);
        let entry = ui.entry("", "Name of an app");
        ui.set_align(entry, Align::Fill, Align::Center);
        line(ui, start, "New", "An app in the launcher", entry);
        ui.set_label(entry, "App to start with a shortcut");
        let found = ui.flow(6.0);
        ui.set_class(found, "found", true);
        ui.set_visible(found, false);
        ui.add(start, found);
        let of_apps = ui.column(10.0);
        ui.set_class(of_apps, "section", true);
        ui.add(page, of_apps);
        let apps = card(ui, of_apps, "Shortcuts of apps");
        let list = list(ui, apps);
        Card {
            keyboard: Keyboard::new().ok(),
            own,
            starts,
            entry,
            found,
            suggestions: vec![],
            of_apps,
            list,
            wishes: vec![],
            rows: vec![],
            apps: vec![],
            records: None,
        }
    }

    pub fn label(&self, keys: &Chord) -> String {
        self.keyboard.as_ref().map_or_else(|| keys.to_string(), |k| k.label(keys))
    }

    /// Ask what apps want.
    pub fn refresh(&mut self, app: &mut App, chosen: &Chosen) -> Result<()> {
        let known = all(&mut app.session, COMPOSITOR, "app-shortcuts", "shortcuts")?;
        app.ui().set_visible(self.of_apps, known.is_ok());
        let keys = |v: &Value, k: &str| Chord::parse(&text(v, k));
        let one = |v: &Value| Wish {
            id: text(v, "id"),
            app: text(v, "app"),
            about: text(v, "about"),
            wants: keys(v, "wants"),
            keys: keys(v, "keys"),
            taken: v.get("taken").and_then(Value::bool) == Some(true),
        };
        self.wishes = known.map(|(_, all)| all.iter().map(one).collect()).unwrap_or_default();
        self.show(app, chosen)
    }

    fn know_apps(&mut self, app: &mut App) -> Result<()> {
        if self.apps.is_empty() {
            let list = all(&mut app.session, SYSTEMB, "apps", "apps")?.map(|(_, l)| l).unwrap_or_default();
            self.apps = list.iter().map(|a| (text(a, "id"), text(a, "name"))).collect();
        }
        Ok(())
    }

    fn name_of_app<'a>(&'a self, id: &'a str) -> &'a str {
        self.apps.iter().find(|a| a.0 == id).map_or(id, |a| &a.1)
    }

    /// Show what there is.
    pub fn show(&mut self, app: &mut App, chosen: &Chosen) -> Result<()> {
        if chosen.keys().any(|k| k.starts_with(START)) {
            self.know_apps(app)?;
        }
        let ui = app.ui();
        // The keyboard stays where it was.
        let at = self.rows.iter().find_map(|r| {
            let is = |b| ui.focused() == Some(b);
            (is(r.keys) || r.back.is_some_and(is)).then(|| (r.id.clone(), is(r.keys)))
        });
        let lists = self.own.iter().chain([&self.starts, &self.list]);
        lists.for_each(|l| ui.clear(*l));
        let mut rows = vec![];
        for (list, (_, all)) in self.own.iter().zip(OWN) {
            for o in *all {
                let keys = keys_for(chosen, o.id, Some(o.keys));
                let back = chosen.contains_key(o.id).then_some("Reset");
                rows.push(self.row(ui, *list, o.id, (o.name, o.about), keys, back));
            }
        }
        for (id, keys) in chosen.iter().filter_map(|(k, v)| Some((k.strip_prefix(START)?, v))) {
            let name = self.name_of_app(id);
            rows.push(self.row(
                ui,
                self.starts,
                &format!("{START}{id}"),
                (name, ""),
                Chord::parse(keys),
                Some("Remove"),
            ));
        }
        ui.set_visible(self.starts, chosen.keys().any(|k| k.starts_with(START)));
        for w in &self.wishes {
            // Those of X11 apps have no names.
            let wants = w.wants.map(|k| format!("Does what {} does in this app", self.label(&k))).unwrap_or_default();
            let (name, about) = if w.about.is_empty() { (&w.app, &wants) } else { (&w.about, &w.app) };
            let about = if w.taken { format!("{about}. Something else has these keys.") } else { about.clone() };
            let back = chosen.contains_key(&w.id).then_some("Reset");
            rows.push(self.row(ui, self.list, &w.id, (name, &about), w.keys, back));
        }
        if self.wishes.is_empty() {
            let none = ui.text("No app that is open has any.");
            ui.set_class(none, "dim", true);
            ui.set_class(none, "none", true);
            ui.add(self.list, none);
        }
        if let Some((r, first)) = at.and_then(|(id, first)| Some((rows.iter().find(|r| r.id == id)?, first))) {
            ui.focus(Some(r.back.filter(|_| !first).unwrap_or(r.keys)));
        }
        self.rows = rows;
        Ok(())
    }

    fn row(
        &self,
        ui: &mut Ui,
        list: Id,
        id: &str,
        (name, about): (&str, &str),
        keys: Option<Chord>,
        back: Option<&str>,
    ) -> Row {
        let end = ui.flow(4.0);
        ui.set_align(end, Align::End, Align::Center);
        let label = match keys {
            _ if self.records.as_deref() == Some(id) => "Press keys…".into(),
            Some(k) => self.label(&k),
            None => "None".into(),
        };
        let button = ui.button(&label);
        ui.set_label(button, &format!("{name}: {label}"));
        let back = back.map(|text| {
            let b = ui.button(text);
            ui.set_label(b, &format!("{text} {name}"));
            ui.add(end, b);
            b
        });
        ui.add(end, button);
        line(ui, list, name, about, end);
        ui.set_label(end, "");
        Row { id: id.into(), keys: button, back }
    }

    fn show_found(&mut self, app: &mut App) -> Result<()> {
        let typed = app.ui().text_of(self.entry).trim().to_lowercase();
        if !typed.is_empty() {
            self.know_apps(app)?;
        }
        let ui = app.ui();
        ui.clear(self.found);
        self.suggestions.clear();
        for (id, name) in self.apps.iter().filter(|a| a.1.to_lowercase().contains(&typed)).take(MOST_FOUND) {
            let b = ui.button(name);
            ui.add(self.found, b);
            self.suggestions.push((b, id.clone()));
        }
        if self.suggestions.is_empty() {
            let none = ui.text("No app has that name.");
            ui.set_class(none, "dim", true);
            ui.add(self.found, none);
        }
        ui.set_visible(self.found, !typed.is_empty());
        if !typed.is_empty() {
            app.reveal(self.found);
        }
        Ok(())
    }

    /// Have the compositor say which keys the user presses next.
    fn record(&mut self, app: &mut App, id: String, chosen: &Chosen) -> Result<Option<String>> {
        let why = match app.session.call(COMPOSITOR, "record-shortcut", map([])) {
            Ok(_) => {
                self.records = Some(id);
                None
            }
            Err(e) if e.kind() == ErrorKind::Other => Some(format!("Can't find out which keys you press: {e}")),
            Err(e) => return Err(e),
        };
        self.show(app, chosen)?;
        Ok(why)
    }

    /// None if it wasn't for this. Otherwise the choices may be different ones now, and there may be something to say.
    pub fn action(&mut self, app: &mut App, action: &Action, chosen: &mut Chosen) -> Result<Option<Option<String>>> {
        let id = match action {
            Action::Changed(id) if *id == self.entry => {
                self.show_found(app)?;
                return Ok(Some(None));
            }
            Action::Clicked(id) => *id,
            _ => return Ok(None),
        };
        if let Some(what) = self.rows.iter().find(|r| r.keys == id).map(|r| r.id.clone()) {
            return self.record(app, what, chosen).map(Some);
        }
        if let Some(what) = self.rows.iter().find(|r| r.back == Some(id)).map(|r| r.id.clone()) {
            // What it had at first may be in use by now.
            let first = all_own().find(|o| o.id == what).map(|o| o.keys);
            let first = first.or_else(|| self.wishes.iter().find(|w| w.id == what).and_then(|w| w.wants));
            if let Some(why) = first.and_then(|k| self.in_use(&k, &what, chosen)) {
                return Ok(Some(Some(why)));
            }
            chosen.remove(&what);
            return Ok(Some(None));
        }
        if let Some(what) = self.suggestions.iter().find(|s| s.0 == id).map(|s| format!("{START}{}", s.1)) {
            // It has its own line once it has keys.
            chosen.entry(what.clone()).or_default();
            app.ui().set_text(self.entry, "");
            self.show_found(app)?;
            let why = self.record(app, what.clone(), chosen)?;
            if why.is_some() {
                chosen.remove(&what);
                self.show(app, chosen)?;
            }
            return Ok(Some(why));
        }
        Ok(None)
    }

    /// Who else has these keys, as something to tell the user.
    fn in_use(&self, keys: &Chord, what: &str, chosen: &Chosen) -> Option<String> {
        let meets = |k: Option<Chord>| k.is_some_and(|k| k.meets(keys));
        let own = || all_own().find(|o| o.id != what && meets(keys_for(chosen, o.id, Some(o.keys))));
        let start = || {
            let mut all = chosen.iter().filter_map(|(k, v)| Some((k.strip_prefix(START)?, Chord::parse(v))));
            all.find(|(id, k)| what.strip_prefix(START) != Some(id) && meets(*k)).map(|(id, _)| id)
        };
        let wish = || self.wishes.iter().find(|w| w.id != what && !w.taken && meets(w.keys));
        let who = own().map(|o| format!("“{}”", o.name));
        let who = who.or_else(|| start().map(|id| format!("starting {}", self.name_of_app(id))));
        let who = who.or_else(|| wish().map(|w| w.app.clone()))?;
        Some(format!("{} is for {who}. Change that first.", self.label(keys)))
    }

    /// The user has pressed these, or none. Returns what there is to say.
    pub fn recorded(&mut self, body: &Value, chosen: &mut Chosen) -> Option<String> {
        let what = self.records.take()?;
        let result = match Chord::parse(&text(body, "keys")) {
            Some(keys) => self.choose(&what, keys, chosen),
            None => Ok(()),
        };
        // Without keys, there is nothing that starts it.
        if what.starts_with(START) && chosen.get(&what).is_some_and(String::is_empty) {
            chosen.remove(&what);
        }
        result.err()
    }

    fn choose(&self, what: &str, keys: Chord, chosen: &mut Chosen) -> std::result::Result<(), String> {
        let own = all_own().find(|o| o.id == what);
        let wants = self.wishes.iter().find(|w| w.id == what).and_then(|w| w.wants);
        let name = match keys {
            Chord { held: 0, key: Key::Code(c) } => name_of(c).unwrap_or_default(),
            _ => String::new(),
        };
        if ["Backspace", "Delete"].contains(&&*name) {
            if what == "keys" {
                return Err("This one has to stay, or an app could keep the keyboard for itself.".into());
            }
            chosen.insert(what.into(), String::new());
            return Ok(());
        }
        // Some are for several keys at once.
        let keys = match own.map(|o| o.keys.key) {
            Some(kind @ (Key::Arrows | Key::Numbers)) => {
                let all = Chord { held: keys.held, key: kind };
                if !matches!(keys.key, Key::Code(c) if all.has(c)) {
                    let which = if kind == Key::Arrows { "arrow" } else { "number" };
                    return Err(format!("This is for all {which} keys. Press one of them, together with others."));
                }
                all
            }
            _ => keys,
        };
        if !keys.is_possible() {
            let label = self.label(&keys);
            return Err(format!("{label} is needed for other things. Hold Super, Ctrl or Alt too."));
        }
        if let Some(why) = self.in_use(&keys, what, chosen) {
            return Err(why);
        }
        match own.map(|o| o.keys).or(wants) == Some(keys) {
            true => drop(chosen.remove(what)),
            false => drop(chosen.insert(what.into(), keys.to_string())),
        }
        Ok(())
    }
}
