// SPDX-License-Identifier: MIT
//! Settings that apps have described in a file. Each app has a file for what the user chose.
use crate::spec::{Kind, Setting, Value, What};
use crate::{line, pages::Pages, reset::Reset, titled, Slider};
use bw_app::{map, Action, Align, App, Id, Press, Ui};
use std::collections::BTreeMap;
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};
use yaml_rust2::{yaml::Hash, Yaml, YamlEmitter, YamlLoader};

enum Control {
    Switch(Id),
    Slider(Slider, String),
    /// A button for each value
    Choice(Vec<(Id, String)>),
    Text(Id),
    Color {
        field: Id,
        name: Id,
    },
}

struct One {
    app: usize,
    /// By its place in [`Card::resets`]
    section: usize,
    setting: Setting,
    /// Everything about it
    rows: Vec<Id>,
    control: Control,
}

struct AppFile {
    id: String,
    /// Those that want to know about changes
    programs: Vec<String>,
    values: BTreeMap<String, Value>,
}

pub struct Card {
    apps: Vec<AppFile>,
    all: Vec<One>,
    resets: Vec<Reset>,
}

/// Where the values of an app are
fn path_of(app: &str) -> Result<PathBuf> {
    let folder = bwos::settings_folder().ok_or_else(|| Error::other("there is no folder for settings"))?;
    Ok(folder.join("apps").join(format!("{app}.yaml")))
}

/// Without a file, nothing was chosen yet.
fn read(path: &Path) -> Result<Hash> {
    let text = match std::fs::read_to_string(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Hash::new()),
        text => text?,
    };
    let docs = YamlLoader::load_from_str(&text).map_err(|e| Error::other(format!("{}: {e}", path.display())))?;
    match docs.into_iter().next() {
        None | Some(Yaml::Null) => Ok(Hash::new()),
        Some(Yaml::Hash(all)) => Ok(all),
        Some(_) => Err(Error::other(format!("{} has no names and values", path.display()))),
    }
}

/// Change one or forget it, and leave everything else in the file, also what this version of the app doesn't know.
fn write(path: &Path, key: &str, value: Option<&Value>) -> Result<()> {
    let mut all = read(path)?;
    let value = match value {
        Some(Value::On(on)) => Yaml::Boolean(*on),
        Some(Value::Number(n)) => Yaml::Integer(*n),
        Some(Value::Text(t)) => Yaml::String(t.clone()),
        None => Yaml::Null,
    };
    let key = Yaml::String(key.into());
    match value {
        Yaml::Null => drop(all.remove(&key)),
        value => drop(all.insert(key, value)),
    }
    let mut text = String::new();
    YamlEmitter::new(&mut text).dump(&Yaml::Hash(all)).map_err(Error::other)?;
    std::fs::create_dir_all(path.parent().ok_or(ErrorKind::InvalidInput)?)?;
    // Replaced in one step, so nobody reads half a file.
    let new = path.with_extension(format!("yaml.{}", std::process::id()));
    std::fs::write(&new, text + "\n")?;
    std::fs::rename(new, path)
}

impl Card {
    /// Fill the sections that belong to apps.
    pub fn new(ui: &mut Ui, pages: &Pages) -> Card {
        let mut this = Card { apps: vec![], all: vec![], resets: vec![] };
        for (section, holder) in pages.sections() {
            match &section.what {
                What::Broken(why) => {
                    let card = crate::card(ui, *holder, &section.title);
                    let text = ui.paragraph(&format!("This file with settings can't be used: {why}."));
                    ui.set_class(text, "none", true);
                    ui.add(card, text);
                }
                What::Settings { app, program, all } => {
                    let at = this.apps.iter().position(|a| a.id == *app).unwrap_or_else(|| {
                        this.apps.push(AppFile { id: app.clone(), programs: vec![], values: BTreeMap::new() });
                        this.apps.len() - 1
                    });
                    if !program.is_empty() && !this.apps[at].programs.contains(program) {
                        this.apps[at].programs.push(program.clone());
                    }
                    let (card, reset) = titled(ui, *holder, &section.title);
                    this.all.extend(all.iter().map(|s| one(ui, card, (at, this.resets.len()), s)));
                    this.resets.push(reset);
                }
                What::Unit | What::Link => {}
            }
        }
        this.load();
        this.show(ui);
        this
    }

    /// Apps may change their files too.
    fn load(&mut self) {
        for (i, app) in self.apps.iter_mut().enumerate() {
            let file = path_of(&app.id).and_then(|p| read(&p)).unwrap_or_else(|e| {
                eprintln!("bw-settings: {e}");
                Hash::new()
            });
            app.values.clear();
            for one in self.all.iter().filter(|one| one.app == i) {
                let chosen = file.get(&Yaml::String(one.setting.key.clone())).and_then(|y| one.setting.kind.read(y));
                let value = chosen.unwrap_or_else(|| one.setting.default.clone());
                app.values.insert(one.setting.key.clone(), value);
            }
        }
    }

    fn show(&self, ui: &mut Ui) {
        for (i, reset) in self.resets.iter().enumerate() {
            let is_changed = |one: &One| self.apps[one.app].values[&one.setting.key] != one.setting.default;
            reset.show(ui, self.all.iter().any(|one| one.section == i && is_changed(one)));
        }
        for one in &self.all {
            let values = &self.apps[one.app].values;
            let is_shown = one.setting.needs.is_empty() || values.get(&one.setting.needs) == Some(&Value::On(true));
            for row in &one.rows {
                ui.set_visible(*row, is_shown);
            }
            match (&one.control, &values[&one.setting.key]) {
                (Control::Switch(id), Value::On(on)) => ui.set_on(*id, *on),
                (Control::Slider(slider, unit), Value::Number(n)) => slider.show(ui, *n, unit),
                (Control::Choice(all), Value::Text(is)) => {
                    all.iter().for_each(|(id, value)| ui.set_on(*id, value == is));
                }
                (Control::Text(id), Value::Text(text)) => {
                    // Not while the user types in it.
                    if ui.text_of(*id) != *text {
                        ui.set_text(*id, text);
                    }
                }
                (Control::Color { field, name }, Value::Text(color)) => {
                    ui.set_color(*field, u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0));
                    ui.set_text(*name, color);
                }
                _ => {}
            }
        }
    }

    fn reset(&mut self, app: &mut App, section: usize) -> Result<()> {
        let mut at = 0;
        for one in self.all.iter().filter(|one| one.section == section) {
            at = one.app;
            write(&path_of(&self.apps[at].id)?, &one.setting.key, None)?;
        }
        self.changed(app, at);
        Ok(())
    }

    fn changed(&mut self, app: &mut App, at: usize) {
        self.load();
        self.show(app.ui());
        for program in &self.apps[at].programs {
            // It may not run.
            drop(app.session.post(program, "settings-changed", map([])));
        }
    }

    /// None if it was about something else.
    pub fn action(&mut self, app: &mut App, action: &Action) -> Option<std::result::Result<(), String>> {
        let failed = |e| format!("Can't save it: {e}");
        if let Action::Clicked(id) = *action {
            let (i, yes) = self.resets.iter().enumerate().find_map(|(i, r)| Some((i, r.clicked(app.ui(), id)?)))?;
            return Some(if yes { self.reset(app, i).map_err(failed) } else { Ok(()) });
        }
        let (Action::Toggled(id, _) | Action::Changed(id)) = *action else { return None };
        let ui = app.ui();
        let (one, value) = self.all.iter().find_map(|one| {
            let value = match &one.control {
                Control::Switch(switch) if *switch == id => Value::On(ui.is_on(id)),
                Control::Slider(s, _) if s.slider == id => Value::Number(ui.value(id).round() as i64),
                Control::Choice(all) => Value::Text(all.iter().find(|(b, _)| *b == id)?.1.clone()),
                Control::Text(entry) if *entry == id => Value::Text(ui.text_of(id).to_string()),
                Control::Color { field, .. } if *field == id => {
                    Value::Text(format!("#{:06X}", ui.color(id) & 0xff_ffff))
                }
                _ => return None,
            };
            Some((one, value))
        })?;
        let (at, key) = (one.app, &one.setting.key);
        let saved = path_of(&self.apps[at].id).and_then(|p| write(&p, key, Some(&value)));
        self.changed(app, at);
        Some(saved.map_err(failed))
    }
}

fn one(ui: &mut Ui, card: Id, (app, section): (usize, usize), s: &Setting) -> One {
    let mut rows = vec![];
    let control = match &s.kind {
        Kind::Switch => {
            let switch = ui.switch(false);
            rows.push(line(ui, card, &s.name, &s.about, switch));
            Control::Switch(switch)
        }
        Kind::Slider { min, max, step, unit } => {
            let slider = Slider::new(ui, card, (&s.name, &s.about), *min..=*max, *step as f64);
            rows.push(slider.row);
            Control::Slider(slider, unit.clone())
        }
        Kind::Choice(all) => {
            // Many of them need room of their own.
            let is_short = all.len() <= 3;
            let choices = if is_short { ui.row(4.0) } else { ui.flow(4.0) };
            ui.set_align(choices, if is_short { Align::End } else { Align::Fill }, Align::Center);
            let buttons = all.iter().map(|(value, name)| {
                let button = ui.empty_button(Press::Radio);
                let label = ui.text(name);
                ui.add(button, label);
                ui.set_label(button, name);
                ui.add(choices, button);
                (button, value.clone())
            });
            let buttons = buttons.collect();
            if is_short {
                rows.push(line(ui, card, &s.name, &s.about, choices));
            } else {
                rows.push(below(ui, card, s, choices).0);
            }
            Control::Choice(buttons)
        }
        Kind::Text { placeholder } => {
            let entry = ui.entry("", placeholder);
            ui.set_align(entry, Align::Fill, Align::Center);
            rows.push(line(ui, card, &s.name, &s.about, entry));
            Control::Text(entry)
        }
        Kind::Color => {
            let field = ui.color_picker(0);
            let (row, name) = below(ui, card, s, field);
            rows.push(row);
            Control::Color { field, name }
        }
    };
    One { app, section, setting: s.clone(), rows, control }
}

/// Like [`line`], but with the control under the text. Returns also a place for its value.
fn below(ui: &mut Ui, card: Id, s: &Setting, control: Id) -> (Id, Id) {
    let all = ui.column(8.0);
    let value = ui.text("");
    ui.set_align(value, Align::End, Align::Center);
    line(ui, all, &s.name, &s.about, value);
    ui.set_label(control, &s.name);
    ui.add(all, control);
    ui.add(card, all);
    (all, value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files() {
        let dir = std::env::temp_dir().join(format!("bw-settings-apps-{}", std::process::id()));
        let path = dir.join("apps/org.example.app.yaml");
        assert!(read(&path).unwrap().is_empty());
        let odd = Value::Text("a: \"b\"\n# c".into());
        write(&path, "text", Some(&odd)).unwrap();
        write(&path, "yes", Some(&Value::Text("true".into()))).unwrap();
        write(&path, "on", Some(&Value::On(true))).unwrap();
        write(&path, "on", Some(&Value::On(false))).unwrap();
        write(&path, "gone", Some(&Value::Number(1))).unwrap();
        write(&path, "gone", None).unwrap();
        let all = read(&path).unwrap();
        assert_eq!(all.len(), 3);
        let get = |k: &str| &all[&Yaml::String(k.into())];
        let text = Kind::Text { placeholder: String::new() };
        assert_eq!(text.read(get("text")), Some(odd));
        assert_eq!(*get("yes"), Yaml::String("true".into()));
        assert_eq!(*get("on"), Yaml::Boolean(false));
        // Nothing is lost if someone else wrote something strange.
        std::fs::write(&path, "just text").unwrap();
        assert!(write(&path, "on", Some(&Value::On(true))).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "just text");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
