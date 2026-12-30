// SPDX-License-Identifier: MIT
//! What apps may do: what counts for all, and rules for some. systemb keeps them.
use crate::{card, line, wallpaper::FILES};
use bw_app::{map, Action, Align, App, Id, Press, Session, Ui, Value};
use std::collections::BTreeMap;
use std::io::{ErrorKind, Result};

pub const SYSTEMB: &str = "systemb";
/// What there is to allow, as the user knows it
const ABOUT: [(&str, &str, &str); 9] = [
    ("screenshot", "Take screenshots", ""),
    ("clipboard", "Read what you copy", "While you use other apps"),
    ("microphone", "Listen to the microphone", ""),
    ("shortcuts", "Have shortcuts everywhere", "While you use other apps"),
    ("typing", "Type in other apps", "And see what you type there"),
    ("keys", "Have all keyboard shortcuts", "While you use the app"),
    ("awake", "Keep the screen on", "While you can see the app"),
    ("notifications", "Show notifications", ""),
    ("sound", "Play sound", ""),
];
const ANSWERS: [(&str, &str); 3] = [("allow", "Allow"), ("ask", "Ask"), ("deny", "Never")];
/// How many apps to suggest
const MOST_FOUND: usize = 4;

type Outcome = std::result::Result<(), String>;

#[derive(Clone, Default, PartialEq)]
struct Rule {
    kind: String,
    of: String,
    name: String,
    answers: BTreeMap<String, String>,
}

impl Rule {
    fn about(&self) -> String {
        match self.kind.as_str() {
            "app" => "App".into(),
            "starter" => "App, with all that it starts".into(),
            "package" => format!("Package {}", self.of),
            "file" => "Program".into(),
            "folder" => "All programs in this folder".into(),
            "guest" => "Windows program".into(),
            other => other.into(),
        }
    }

    fn is(&self, (kind, of): &(String, String)) -> bool {
        self.kind == *kind && self.of == *of
    }
}

/// One of the buttons for an answer
struct Choice {
    button: Id,
    /// None for all apps
    rule: Option<(String, String)>,
    what: &'static str,
    /// Empty for what counts for all
    answer: &'static str,
}

pub struct Card {
    /// Holds everything, if systemb knows about this.
    section: Id,
    /// Says that there is nothing, or that the file can't be read.
    note: Id,
    defaults: Vec<Choice>,
    /// Holds the rules.
    list: Id,
    rules: Vec<Rule>,
    /// The one that shows what it says
    unfolded: Option<(String, String)>,
    choices: Vec<Choice>,
    heads: Vec<Id>,
    removes: Vec<Id>,
    entry: Id,
    program: Id,
    folder: Id,
    /// Holds what can be added.
    found: Id,
    suggestions: Vec<(Id, String, String)>,
    /// Ids and names of those in the launcher
    apps: Vec<(String, String)>,
    /// How often files were asked for. Other pages do that too, so ours are negative.
    questions: i64,
    asks_for_folder: bool,
}

pub fn text(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::str).unwrap_or_default().into()
}

fn answers(v: Option<&Value>) -> BTreeMap<String, String> {
    match v {
        Some(Value::Map(m)) => m.iter().filter_map(|(k, v)| Some((k.clone(), v.str()?.to_string()))).collect(),
        _ => BTreeMap::new(),
    }
}

/// None if it was refused.
fn ask(session: &mut Session, to: &str, member: &str, body: Value) -> Result<std::result::Result<Value, String>> {
    match session.call(to, member, body) {
        Ok((v, _)) => Ok(Ok(v)),
        Err(e) if e.kind() == ErrorKind::Other => Ok(Err(e.to_string())),
        Err(e) => Err(e),
    }
}

/// All pages of a list
pub fn all(
    session: &mut Session,
    to: &str,
    member: &str,
    list: &str,
) -> Result<std::result::Result<(Value, Vec<Value>), String>> {
    let mut whole = vec![];
    loop {
        let v = match ask(session, to, member, map([("from", (whole.len() as i64).into())]))? {
            Ok(v) => v,
            Err(why) => return Ok(Err(why)),
        };
        let part = v.get(list).and_then(Value::list).unwrap_or_default().to_vec();
        let is_end = part.is_empty();
        whole.extend(part);
        if is_end || whole.len() as i64 >= v.get("total").and_then(Value::int).unwrap_or(0) {
            return Ok(Ok((v, whole)));
        }
    }
}

/// A line for each thing that can be allowed.
fn choices(ui: &mut Ui, to: Id, rule: Option<&Rule>) -> Vec<Choice> {
    let mut made = vec![];
    for (what, name, about) in ABOUT {
        let row = ui.flow(4.0);
        ui.set_class(row, "choices", true);
        ui.set_align(row, Align::End, Align::Center);
        for (answer, label) in rule.map(|_| ("", "As all apps")).into_iter().chain(ANSWERS) {
            let button = ui.empty_button(Press::Radio);
            let label = ui.text(label);
            ui.add(button, label);
            ui.add(row, button);
            made.push(Choice { button, rule: rule.map(|r| (r.kind.clone(), r.of.clone())), what, answer });
        }
        line(ui, to, name, if rule.is_some() { "" } else { about }, row);
    }
    made
}

fn mark(ui: &mut Ui, choices: &[Choice], answers: &BTreeMap<String, String>) {
    for c in choices {
        ui.set_on(c.button, answers.get(c.what).map_or("", String::as_str) == c.answer);
    }
}

/// What a rule could be for, from what the user typed: its kind, what it is for, and what the button says.
fn suggest(typed: &str, apps: &[(String, String)], is_folder: impl Fn(&str) -> bool) -> Vec<[String; 3]> {
    let typed = typed.trim();
    let one = |kind: &str, of: &str, label: String| [kind.to_string(), of.to_string(), label];
    if typed.starts_with('/') {
        return vec![match is_folder(typed) {
            true => one("folder", typed, "All programs in this folder".into()),
            false => one("file", typed, "This program".into()),
        }];
    }
    let small = typed.to_lowercase();
    if small.len() > 4 && small.ends_with(".exe") {
        let name = typed.rsplit(['\\', '/']).next().unwrap_or(typed);
        return vec![one("guest", name, format!("Windows program {name}"))];
    }
    if typed.is_empty() {
        return vec![];
    }
    let is_it = |a: &&(String, String)| a.1.to_lowercase().contains(&small) || a.0.to_lowercase() == small;
    let found = apps.iter().filter(is_it).take(MOST_FOUND);
    let both = |(id, name): &(String, String)| {
        [one("app", id, name.clone()), one("starter", id, format!("{name}, with all that it starts"))]
    };
    found.flat_map(both).collect()
}

impl Card {
    pub fn new(ui: &mut Ui, page: Id) -> Card {
        let note = ui.paragraph("");
        ui.set_class(note, "dim", true);
        ui.add(page, note);
        let section = ui.column(10.0);
        ui.set_class(section, "section", true);
        ui.add(page, section);
        let everyone = card(ui, section, "All apps");
        let defaults = choices(ui, everyone, None);
        let special = card(ui, section, "Rules for some");
        let list = ui.column(0.0);
        ui.set_class(list, "rules", true);
        ui.add(special, list);
        let new = card(ui, section, "New rule");
        let row = ui.row(6.0);
        ui.set_align(row, Align::Fill, Align::Center);
        let entry = ui.entry("", "Firefox, /usr/bin/grim, game.exe");
        ui.set_expand(entry, true, false);
        let [program, folder] = ["Program…", "Folder…"].map(|n| ui.button(n));
        for id in [entry, program, folder] {
            ui.add(row, id);
        }
        line(ui, new, "For", "An app or a file", row);
        ui.set_label(entry, "What the rule is for");
        let found = ui.flow(6.0);
        ui.set_class(found, "found", true);
        ui.set_visible(found, false);
        ui.add(new, found);
        Card {
            section,
            note,
            defaults,
            list,
            rules: vec![],
            unfolded: None,
            choices: vec![],
            heads: vec![],
            removes: vec![],
            entry,
            program,
            folder,
            found,
            suggestions: vec![],
            apps: vec![],
            questions: 0,
            asks_for_folder: false,
        }
    }

    /// Ask what there is.
    pub fn refresh(&mut self, app: &mut App) -> Result<()> {
        let known = all(&mut app.session, SYSTEMB, "permissions", "rules")?;
        app.ui().set_visible(self.section, known.is_ok());
        let Ok((v, rules)) = known else {
            // In a window on another desktop, for example.
            app.ui().set_text(self.note, "There is nothing here that could hold apps back.");
            return Ok(());
        };
        let broken = text(&v, "broken");
        app.ui().set_text(
            self.note,
            &match broken.is_empty() {
                true => "This is about what apps ask BlackWind for. It doesn't lock them in, so it is no help against \
                         programs that want to harm you."
                    .to_string(),
                false => format!("Nothing can be changed, as blackwind/permissions.yaml can't be read: {broken}"),
            },
        );
        mark(app.ui(), &self.defaults, &answers(v.get("defaults")));
        let one = |r: &Value| Rule {
            kind: text(r, "kind"),
            of: text(r, "of"),
            name: text(r, "name"),
            answers: answers(r.get("answers")),
        };
        self.rules = rules.iter().map(one).collect();
        self.show_rules(app.ui());
        Ok(())
    }

    fn show_rules(&mut self, ui: &mut Ui) {
        // The keyboard stays where it was.
        let buttons = |c: &Card| -> Vec<Id> {
            let all = c.heads.iter().chain(&c.removes).copied();
            all.chain(c.choices.iter().map(|c| c.button)).collect()
        };
        let at = buttons(self).iter().position(|b| ui.focused() == Some(*b));
        ui.clear(self.list);
        (self.heads, self.removes, self.choices) = Default::default();
        for r in &self.rules {
            let is_open = self.unfolded.as_ref().is_some_and(|u| r.is(u));
            let end = ui.row(4.0);
            ui.set_align(end, Align::End, Align::Center);
            let head = ui.button(if is_open { "Close" } else { "Change" });
            ui.set_label(head, &format!("{} {}", if is_open { "Close" } else { "Change" }, r.name));
            let remove = ui.button("Remove");
            ui.set_label(remove, &format!("Remove {}", r.name));
            ui.add(end, head);
            ui.add(end, remove);
            let says = ABOUT.iter().filter_map(|(what, name, _)| {
                let answer = r.answers.get(*what)?;
                let (_, answer) = ANSWERS.iter().find(|(a, _)| a == answer)?;
                Some(format!("{name}: {}", answer.to_lowercase()))
            });
            let says: Vec<String> = says.collect();
            let about = match says.is_empty() {
                true => r.about(),
                false => format!("{}. {}", r.about(), says.join(", ")),
            };
            line(ui, self.list, &r.name, &about, end);
            ui.set_label(end, "");
            self.heads.push(head);
            self.removes.push(remove);
            if is_open {
                let inside = ui.column(0.0);
                ui.set_class(inside, "inside", true);
                ui.add(self.list, inside);
                self.choices = choices(ui, inside, Some(r));
                mark(ui, &self.choices, &r.answers);
            }
        }
        if self.rules.is_empty() {
            let none = ui.paragraph("None yet. When an app asks and you say Always or Never, it comes here.");
            ui.set_class(none, "dim", true);
            ui.set_class(none, "none", true);
            ui.add(self.list, none);
        }
        let now = buttons(self);
        if let Some(b) = at.and_then(|at| now.get(at).or(now.last())) {
            ui.focus(Some(*b));
        }
    }

    fn show_found(&mut self, app: &mut App) -> Result<()> {
        let typed = app.ui().text_of(self.entry).to_string();
        if self.apps.is_empty() && !typed.is_empty() {
            let list = all(&mut app.session, SYSTEMB, "apps", "apps")?.map(|(_, l)| l).unwrap_or_default();
            self.apps = list.iter().map(|a| (text(a, "id"), text(a, "name"))).collect();
        }
        let ui = app.ui();
        ui.clear(self.found);
        self.suggestions.clear();
        for [kind, of, label] in suggest(&typed, &self.apps, |p| std::path::Path::new(p).is_dir()) {
            let b = ui.button(&label);
            ui.add(self.found, b);
            self.suggestions.push((b, kind, of));
        }
        if self.suggestions.is_empty() {
            let none = ui.text("No app has that name.");
            ui.set_class(none, "dim", true);
            ui.add(self.found, none);
        }
        ui.set_visible(self.found, !typed.trim().is_empty());
        if !typed.trim().is_empty() {
            app.reveal(self.found);
        }
        Ok(())
    }

    /// Change something. An empty kind is for all apps.
    fn set(&mut self, app: &mut App, (kind, of): (&str, &str), more: &[(&'static str, Value)]) -> Result<Outcome> {
        let rule = [("kind", kind.into()), ("of", of.into())].into_iter().chain(more.iter().cloned());
        let body = Value::Map(rule.map(|(k, v)| (k.to_string(), v)).collect());
        let done = ask(&mut app.session, SYSTEMB, "set-permission", body)?;
        self.refresh(app)?;
        Ok(done.map(drop))
    }

    fn add(&mut self, app: &mut App, kind: &str, of: &str) -> Result<Outcome> {
        self.unfolded = Some((kind.into(), of.into()));
        let done = self.set(app, (kind, of), &[])?;
        app.ui().set_text(self.entry, "");
        self.show_found(app)?;
        if let Some(c) = self.choices.first() {
            let button = c.button;
            app.ui().focus(Some(button));
            app.reveal(button);
        }
        Ok(done)
    }

    fn browse(&mut self, app: &mut App, folder: bool) -> Result<Outcome> {
        let forget = map([("id", (-self.questions).into())]);
        app.session.post(FILES, "forget-files", forget)?;
        self.questions += 1;
        self.asks_for_folder = folder;
        let (kind, title, begin) = match folder {
            true => ("folder", "Choose a folder with programs", ""),
            false => ("open", "Choose a program", "/usr/bin"),
        };
        let body = map([
            ("id", (-self.questions).into()),
            ("kind", kind.into()),
            ("title", title.into()),
            ("accept", "Choose".into()),
            ("folder", begin.into()),
        ]);
        match app.session.call(FILES, "choose-files", body) {
            Ok(_) => Ok(Ok(())),
            Err(e) if e.kind() == ErrorKind::Other => Ok(Err(format!("Can't ask for a file: {e}"))),
            Err(e) => Err(e),
        }
    }

    /// The answer to that. None if it was for another page.
    pub fn chosen(&mut self, app: &mut App, answer: &Value) -> Result<Option<Outcome>> {
        if self.questions == 0 || answer.get("id").and_then(Value::int) != Some(-self.questions) {
            return Ok(None);
        }
        let path = answer.get("paths").and_then(Value::list).and_then(|p| p.first()).and_then(Value::str);
        let Some(path) = path else { return Ok(Some(Ok(()))) };
        // The system knows programs by where they really are.
        let real = std::fs::canonicalize(path).ok().and_then(|p| p.to_str().map(String::from));
        let kind = if self.asks_for_folder { "folder" } else { "file" };
        self.add(app, kind, &real.unwrap_or(path.into())).map(Some)
    }

    /// None if it has nothing to do with this page.
    pub fn action(&mut self, app: &mut App, action: &Action) -> Result<Option<Outcome>> {
        let id = match *action {
            Action::Toggled(id, _) => {
                let Some(c) = self.defaults.iter().chain(&self.choices).find(|c| c.button == id) else {
                    return Ok(None);
                };
                let (kind, of) = c.rule.clone().unwrap_or_default();
                let more = [("what", c.what.into()), ("answer", c.answer.into())];
                return self.set(app, (&kind, &of), &more).map(Some);
            }
            Action::Changed(id) if id == self.entry => {
                self.show_found(app)?;
                return Ok(Some(Ok(())));
            }
            Action::Clicked(id) => id,
            _ => return Ok(None),
        };
        if let Some(i) = self.heads.iter().position(|h| *h == id) {
            let r = &self.rules[i];
            let this = (r.kind.clone(), r.of.clone());
            self.unfolded = (self.unfolded.as_ref() != Some(&this)).then_some(this);
            self.show_rules(app.ui());
        } else if let Some(i) = self.removes.iter().position(|h| *h == id) {
            let r = self.rules[i].clone();
            return self.set(app, (&r.kind, &r.of), &[("remove", true.into())]).map(Some);
        } else if let Some((_, kind, of)) = self.suggestions.iter().find(|s| s.0 == id).cloned() {
            let real = match kind.as_str() {
                "file" | "folder" => std::fs::canonicalize(&of).ok().and_then(|p| p.to_str().map(String::from)),
                _ => None,
            };
            return self.add(app, &kind, &real.unwrap_or(of)).map(Some);
        } else if id == self.program || id == self.folder {
            return self.browse(app, id == self.folder).map(Some);
        } else {
            return Ok(None);
        }
        Ok(Some(Ok(())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions() {
        let apps = [("org.x.Fire".to_string(), "Firefox".to_string()), ("foot".into(), "Foot".into())];
        let of = |typed: &str| {
            let all = suggest(typed, &apps, |p| p == "/opt/games");
            all.into_iter().map(|[kind, of, _]| format!("{kind} {of}")).collect::<Vec<_>>()
        };
        assert_eq!(of(" fire"), ["app org.x.Fire", "starter org.x.Fire"]);
        assert_eq!(of("FO").len(), 4);
        assert_eq!(
            (of("/opt/games"), of("/usr/bin/x")),
            (vec!["folder /opt/games".into()], vec!["file /usr/bin/x".into()])
        );
        assert_eq!(of("C:\\Games\\My game.exe"), ["guest My game.exe"]);
        assert!(of("").is_empty() && of("nothing").is_empty());
    }
}
