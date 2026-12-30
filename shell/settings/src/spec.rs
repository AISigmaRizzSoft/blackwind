// SPDX-License-Identifier: MIT
//! Files that say which settings there are. See "Settings of apps" in the README.
use std::collections::BTreeMap;
use std::path::Path;
use yaml_rust2::{Yaml, YamlLoader};

/// The page that comes first. Only our own sections can be there.
pub const MAIN: &str = "main";
/// What comes first on it, while the rest is sorted like everywhere
pub const FIRST: [&str; 3] = ["themes", "accent", "common"];

/// What the pages are made of, with their names, in the order in which they are shown
pub const TAGS: [(&str, &str); 10] = [
    (MAIN, "Main Page"),
    ("appearance", "Appearance"),
    ("apps", "Apps"),
    ("display", "Display"),
    ("input", "Input"),
    ("integration", "Integration"),
    ("privacy", "Privacy"),
    ("session", "Session"),
    ("shortcuts", "Shortcuts"),
    ("windows", "Windows"),
];
/// For what doesn't fit anywhere else
const OTHER: &str = "apps";

/// The sections that this program has in its code, with their titles
pub const UNITS: [(&str, &str); 18] = [
    ("accent", "Accent color"),
    ("app-list", "App list"),
    ("common", "Common settings"),
    ("desktop", "Desktop"),
    ("layouts", "Layouts"),
    ("lock", "Locking"),
    ("lock-keys", "After logging in"),
    ("lock-widgets", "Widgets"),
    ("login", "Login"),
    ("monitors", "Monitors"),
    ("other-apps", "Other apps"),
    ("permissions", "Permissions"),
    ("shortcuts", "Shortcuts"),
    ("style", "Style"),
    ("themes", "Global theme"),
    ("typing", "Typing"),
    ("wallpaper", "Wallpaper"),
    ("windows", "Window behavior"),
];

/// The file that may use those
const OURS: &str = "blackwind";
const STANDARD: &str = include_str!("blackwind.yaml");

const MAX_FILE: u64 = 256 << 10;
const MAX_FILES: usize = 500;
/// Of anything in a file
const MAX_PARTS: usize = 200;

#[derive(Clone, Debug, PartialEq)]
pub enum Page {
    /// One of [`TAGS`], by its id
    Tag(&'static str),
    /// A page of its own, by the id that its link has
    Sub(String),
}

/// Something that is on pages
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    /// `APP/ID`, or the name of one of [`UNITS`]
    pub id: String,
    pub title: String,
    pub on: Vec<Page>,
    pub what: What,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// One of [`UNITS`]
    Unit,
    /// A link to the page [`Page::Sub`] with the same id
    Link,
    Settings {
        app: String,
        /// The program that wants to know about changes. Empty for none.
        program: String,
        all: Vec<Setting>,
    },
    /// A file that is wrong, and why
    Broken(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub key: String,
    pub name: String,
    pub about: String,
    /// The switch that has to be on for this one to be shown. Empty for none.
    pub needs: String,
    pub kind: Kind,
    pub default: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Switch,
    Slider {
        min: i64,
        max: i64,
        step: i64,
        unit: String,
    },
    /// Values and what they are called
    Choice(Vec<(String, String)>),
    Text {
        placeholder: String,
    },
    Color,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    On(bool),
    Number(i64),
    Text(String),
}

impl Kind {
    /// The value in a file, if it is one of those that this can have
    pub fn read(&self, y: &Yaml) -> Option<Value> {
        match (self, y) {
            (Kind::Switch, Yaml::Boolean(on)) => Some(Value::On(*on)),
            (Kind::Slider { min, max, .. }, Yaml::Integer(n)) if (min..=max).contains(&n) => Some(Value::Number(*n)),
            (Kind::Choice(all), y) => {
                let is = scalar(y)?;
                all.iter().any(|(value, _)| *value == is).then_some(Value::Text(is))
            }
            (Kind::Text { .. }, y) => scalar(y).map(Value::Text),
            (Kind::Color, Yaml::String(s)) => bw_app::settings::custom_accent(s).map(Value::Text),
            _ => None,
        }
    }
}

/// Text, or what looks like something else without quotes
fn scalar(y: &Yaml) -> Option<String> {
    match y {
        Yaml::String(s) => Some(s.clone()),
        Yaml::Integer(n) => Some(n.to_string()),
        Yaml::Boolean(b) => Some(b.to_string()),
        Yaml::Real(r) => Some(r.clone()),
        _ => None,
    }
}

type Res<T> = Result<T, String>;

fn is_id(id: &str) -> bool {
    let fine = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    !id.is_empty() && id.len() <= 128 && !id.starts_with('.') && id.chars().all(fine)
}

fn known(y: &Yaml, what: &str, keys: &[&str]) -> Res<()> {
    let all = y.as_hash().ok_or_else(|| format!("{what} must have names and values"))?;
    match all.keys().find(|k| !k.as_str().is_some_and(|k| keys.contains(&k))) {
        Some(k) => Err(format!("{what} can't have \"{}\"", scalar(k).unwrap_or_default())),
        None => Ok(()),
    }
}

fn list<'a>(y: &'a Yaml, key: &str) -> Res<&'a [Yaml]> {
    match &y[key] {
        Yaml::BadValue => Ok(&[]),
        Yaml::Array(all) if all.len() <= MAX_PARTS => Ok(all),
        Yaml::Array(_) => Err(format!("{key} has more than {MAX_PARTS} entries")),
        _ => Err(format!("{key} must be a list")),
    }
}

/// Empty if there is none.
fn text(y: &Yaml, key: &str) -> Res<String> {
    match &y[key] {
        Yaml::BadValue => Ok(String::new()),
        other => scalar(other).ok_or_else(|| format!("{key} must be text")),
    }
}

fn needed(y: &Yaml, key: &str, of: &str) -> Res<String> {
    Some(text(y, key)?).filter(|t| !t.trim().is_empty()).ok_or_else(|| format!("{of} has no {key}"))
}

fn id(y: &Yaml, key: &str, of: &str) -> Res<String> {
    let id = needed(y, key, of)?;
    is_id(&id).then_some(id).ok_or_else(|| format!("{of}: {key} can only have letters, digits, \".\", \"_\" and \"-\""))
}

/// Unknown ones count as [`OTHER`], since a later version may know them.
fn tags(app: &str, y: &Yaml) -> Res<Vec<Page>> {
    let mut on = vec![];
    for tag in list(y, "tags")? {
        let tag = tag.as_str().ok_or("tags must be text")?;
        let known = TAGS.iter().find(|(id, _)| *id == tag && (tag != MAIN || app == OURS)).map_or(OTHER, |(id, _)| id);
        if !on.contains(&Page::Tag(known)) {
            on.push(Page::Tag(known));
        }
    }
    Ok(on)
}

fn setting(y: &Yaml) -> Res<Setting> {
    let key = id(y, "key", "a setting")?;
    let kind = needed(y, "type", &key)?;
    let more: &[&str] = match kind.as_str() {
        "slider" => &["min", "max", "step", "unit"],
        "choice" => &["choices"],
        "text" => &["placeholder"],
        _ => &[],
    };
    known(y, &key, &[&["key", "name", "about", "if", "type", "default"], more].concat())?;
    let number = |name: &str| y[name].as_i64().ok_or_else(|| format!("{key}: {name} must be a whole number"));
    let kind = match kind.as_str() {
        "switch" => Kind::Switch,
        "slider" => {
            let step = if y["step"].is_badvalue() { 1 } else { number("step")? };
            let (min, max) = (number("min")?, number("max")?);
            // Sliders count with floating point.
            let fits = |n: i64| n.unsigned_abs() < 1 << 50;
            if min >= max || step < 1 || !fits(min) || !fits(max) || step > max - min {
                return Err(format!("{key}: min, max and step don't fit together"));
            }
            Kind::Slider { min, max, step, unit: text(y, "unit")? }
        }
        "choice" => {
            let mut all: Vec<(String, String)> = vec![];
            for c in list(y, "choices")? {
                let (value, name) = match scalar(c) {
                    Some(value) => (value.clone(), value),
                    None => {
                        known(c, "a choice", &["value", "name"])?;
                        (needed(c, "value", "a choice")?, needed(c, "name", "a choice")?)
                    }
                };
                if all.iter().any(|(v, _)| *v == value) {
                    return Err(format!("{key}: {value} is there twice"));
                }
                all.push((value, name));
            }
            if all.len() < 2 {
                return Err(format!("{key} needs at least two choices"));
            }
            Kind::Choice(all)
        }
        "text" => Kind::Text { placeholder: text(y, "placeholder")? },
        "color" => Kind::Color,
        other => return Err(format!("{key}: there is no type \"{other}\"")),
    };
    let default = kind.read(&y["default"]).ok_or_else(|| format!("{key}: default is missing or doesn't fit"))?;
    Ok(Setting { name: needed(y, "name", &key)?, about: text(y, "about")?, needs: text(y, "if")?, key, kind, default })
}

/// A file with this name
fn parse(app: &str, source: &str) -> Res<Vec<Section>> {
    let docs = YamlLoader::load_from_str(source).map_err(|e| e.to_string())?;
    let y = docs.first().ok_or("it is empty")?;
    known(y, "the file", &["name", "program", "sections", "subpages"])?;
    let (name, program) = (text(y, "name")?, text(y, "program")?);
    let mut all = vec![];
    for s in list(y, "sections")? {
        all.push(section(app, &name, &program, s, None)?);
    }
    for sub in list(y, "subpages")? {
        let short = id(sub, "id", "a subpage")?;
        known(sub, &short, &["id", "title", "tags", "sections"])?;
        let id = format!("{app}/{short}");
        for s in list(sub, "sections")? {
            all.push(section(app, &name, &program, s, Some(&id))?);
        }
        all.push(Section { title: needed(sub, "title", &short)?, on: tags_or_other(app, sub)?, what: What::Link, id });
    }
    let mut keys = vec![];
    for (i, s) in all.iter().enumerate() {
        if all[..i].iter().any(|t| t.id == s.id) {
            return Err(format!("{} is there twice", s.id));
        }
        if let What::Settings { all, .. } = &s.what {
            for (i, one) in all.iter().enumerate() {
                if keys.contains(&&one.key) {
                    return Err(format!("{} is there twice", one.key));
                }
                keys.push(&one.key);
                let is_switch = |s: &Setting| s.key == one.needs && s.kind == Kind::Switch;
                if !one.needs.is_empty() && !all[..i].iter().any(is_switch) {
                    return Err(format!("{}: \"if\" needs a switch above it in the same section", one.key));
                }
            }
        }
    }
    Ok(all)
}

/// Whoever forgets the tags wants it to be shown.
fn tags_or_other(app: &str, y: &Yaml) -> Res<Vec<Page>> {
    if y["tags"].is_badvalue() {
        return Ok(vec![Page::Tag(OTHER)]);
    }
    tags(app, y)
}

fn section(app: &str, name: &str, program: &str, y: &Yaml, sub: Option<&str>) -> Res<Section> {
    let mut on = if sub.is_some() { tags(app, y)? } else { tags_or_other(app, y)? };
    on.extend(sub.map(|s| Page::Sub(s.into())));
    if !y["shell-unit"].is_badvalue() {
        let unit = needed(y, "shell-unit", "a section")?;
        known(y, &unit, &["shell-unit", "tags"])?;
        if app != OURS {
            return Err("shell-unit is only for BlackWind's own settings".into());
        }
        let (id, title) = UNITS.iter().find(|(id, _)| *id == unit).ok_or(format!("there is no shell-unit {unit}"))?;
        return Ok(Section { id: id.to_string(), title: title.to_string(), on, what: What::Unit });
    }
    let short = id(y, "id", "a section")?;
    known(y, &short, &["id", "title", "tags", "settings"])?;
    let all = list(y, "settings")?.iter().map(setting).collect::<Res<_>>()?;
    let mut title = needed(y, "title", &short)?;
    // On a page with those of others, it has to say whose it is.
    if sub.is_none() && !name.is_empty() && title != name {
        title = format!("{name}: {title}");
    }
    let what = What::Settings { app: app.into(), program: program.into(), all };
    Ok(Section { id: format!("{app}/{short}"), title, on, what })
}

/// The files in these folders, by their names. One in an earlier folder counts instead of those in later ones.
fn read(folders: &[impl AsRef<Path>]) -> BTreeMap<String, Res<String>> {
    let mut files = BTreeMap::new();
    for entry in folders.iter().filter_map(|f| std::fs::read_dir(f).ok()).flatten().flatten() {
        let path = entry.path();
        let name = path.file_stem().and_then(|n| n.to_str()).unwrap_or_default().to_string();
        let is_ours = path.extension().is_some_and(|e| e == "yaml") && is_id(&name);
        if !is_ours || files.contains_key(&name) || files.len() == MAX_FILES {
            continue;
        }
        // Anything but a file could keep us waiting forever.
        let text = match std::fs::metadata(&path) {
            Ok(about) if about.is_file() && about.len() <= MAX_FILE => std::fs::read_to_string(&path),
            Ok(_) => Err(std::io::Error::other("it is not a small file")),
            Err(e) => Err(e),
        };
        files.insert(name, text.map_err(|e| e.to_string()));
    }
    files
}

/// All sections there are, in the order in which they are shown
pub fn all(folders: &[impl AsRef<Path>]) -> Vec<Section> {
    let mut all: Vec<Section> = vec![];
    for (app, text) in read(folders) {
        match text.and_then(|t| parse(&app, &t)) {
            Ok(sections) => all.extend(sections),
            Err(why) => {
                eprintln!("bw-settings: {app}.yaml: {why}");
                let (id, title) = (format!("{app}/"), format!("{app}.yaml"));
                all.push(Section { id, title, on: vec![Page::Tag(OTHER)], what: What::Broken(why) });
            }
        }
    }
    // Those that the user's file doesn't know, or all of them
    for section in parse(OURS, STANDARD).expect("our own file is right") {
        if !all.iter().any(|s| s.id == section.id) {
            all.push(section);
        }
    }
    // The user's file may have taken all from one of our subpages.
    let used: Vec<Page> = all.iter().flat_map(|s| s.on.clone()).collect();
    all.retain(|s| s.what != What::Link || used.contains(&Page::Sub(s.id.clone())));
    all.sort_by_cached_key(|s| (s.title.to_lowercase(), s.id.clone()));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles<'a>(all: &'a [Section], page: &Page) -> Vec<&'a str> {
        all.iter().filter(|s| s.on.contains(page)).map(|s| &*s.title).collect()
    }

    fn why(text: &str) -> String {
        parse("app", text).unwrap_err()
    }

    #[test]
    fn our_own() {
        let none: [&str; 0] = [];
        let all = all(&none);
        // Two are links to subpages.
        assert_eq!(all.len(), UNITS.len() + 2);
        assert_eq!(titles(&all, &Page::Sub("blackwind/lock-screen".into())), ["Locking", "Widgets"]);
        assert_eq!(titles(&all, &Page::Tag("input")), ["After logging in", "Typing"]);
        assert!(titles(&all, &Page::Tag("session")).contains(&"After logging in"));
        assert!(titles(&all, &Page::Tag(OTHER)).is_empty());
        assert!(TAGS[1..].is_sorted_by_key(|t| t.1) && UNITS.is_sorted_by_key(|u| u.0));
    }

    #[test]
    fn folders() {
        let dir = std::env::temp_dir().join(format!("bw-settings-spec-{}", std::process::id()));
        let [own, system] = ["own", "system"].map(|f| dir.join(f));
        std::fs::create_dir_all(&own).unwrap();
        std::fs::create_dir_all(&system).unwrap();
        // The user has moved one of ours, and hidden another.
        let ours = "sections: [{shell-unit: typing, tags: [session, unheard-of]}, {shell-unit: windows, tags: []}, \
             {shell-unit: lock, tags: [session]}, {shell-unit: lock-widgets, tags: [session]}]";
        std::fs::write(own.join("blackwind.yaml"), ours).unwrap();
        std::fs::write(own.join("a.yaml"), "sections: [{id: x, title: Mine}]").unwrap();
        std::fs::write(system.join("a.yaml"), "sections: [{id: x, title: Theirs}]").unwrap();
        std::fs::write(system.join("b.yaml"), "sections: 5").unwrap();
        std::fs::write(system.join("c.txt"), "x").unwrap();
        let all = all(&[&own, &system]);
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(all.len(), UNITS.len() + 3);
        assert_eq!(titles(&all, &Page::Tag("input")), ["After logging in"]);
        assert_eq!(titles(&all, &Page::Tag(OTHER)), ["b.yaml", "Mine", "Typing"]);
        assert!(!all.iter().any(|s| s.id == "blackwind/lock-screen"));
        assert!(all.iter().any(|s| s.id == "blackwind/wallpaper"));
        assert!(all.iter().find(|s| s.id == "windows").unwrap().on.is_empty());
        assert!(all.iter().any(|s| s.what == What::Broken("sections must be a list".into())));
    }

    #[test]
    fn of_an_app() {
        let all = parse(
            "app",
            "
name: Editor
program: editor
sections:
  - id: view
    title: View
    tags: [appearance, session, appearance]
    settings:
      - {key: wrap, name: Wrap lines, type: switch, default: true}
      - {key: width, name: Width, if: wrap, type: slider, min: 40, max: 200, step: 10, unit: letters, default: 80}
      - {key: tab, name: Tab, type: choice, choices: [2, 4, {value: 8, name: Eight}], default: 4}
subpages:
  - id: more
    title: Editor
    tags: [windows]
    sections: [{id: colors, title: Colors, settings: [{key: c, name: C, type: color, default: '#aabbcc'}]}]
",
        )
        .unwrap();
        assert_eq!(titles(&all, &Page::Tag("appearance")), ["Editor: View"]);
        assert_eq!(titles(&all, &Page::Tag("windows")), ["Editor"]);
        // The first page isn't for apps.
        assert_eq!(tags("app", &YamlLoader::load_from_str("tags: [main]").unwrap()[0]), Ok(vec![Page::Tag(OTHER)]));
        assert_eq!(titles(&all, &Page::Sub("app/more".into())), ["Colors"]);
        let What::Settings { all: settings, program, .. } = &all[0].what else { panic!() };
        assert!(program == "editor" && settings[1].needs == "wrap");
        assert_eq!(settings[1].default, Value::Number(80));
        assert_eq!(settings[2].default, Value::Text("4".into()));
        assert_eq!(settings[1].kind.read(&Yaml::Integer(201)), None);
        let What::Settings { all: settings, .. } = &all[1].what else { panic!() };
        assert_eq!(settings[0].default, Value::Text("#AABBCC".into()));
    }

    #[test]
    fn wrong() {
        let one = |s: &str| why(&format!("sections: [{{id: a, title: A, settings: [{s}]}}]"));
        assert_eq!(why("sections: [{shell-unit: typing}]"), "shell-unit is only for BlackWind's own settings");
        assert_eq!(why("sections: [{title: A}]"), "a section has no id");
        assert_eq!(why("sections: [{id: a/b, title: A}]").split(':').next(), Some("a section"));
        assert_eq!(why("sections: [{id: a, title: A}, {id: a, title: B}]"), "app/a is there twice");
        assert_eq!(one("{key: k, name: K, type: dial, default: 1}"), "k: there is no type \"dial\"");
        assert_eq!(one("{key: k, name: K, type: switch, default: 1}"), "k: default is missing or doesn't fit");
        assert_eq!(one("{key: k, name: K, type: switch, default: true, min: 1}"), "k can't have \"min\"");
        let slider = one("{key: k, name: K, type: slider, min: 5, max: 5, default: 5}");
        assert_eq!(slider, "k: min, max and step don't fit together");
        let needs = one("{key: k, name: K, type: switch, default: true, if: other}");
        assert_eq!(needs, "k: \"if\" needs a switch above it in the same section");
        assert!(parse("app", "a: [").is_err() && parse("app", "").is_err());
    }
}
