// SPDX-License-Identifier: MIT
//! What apps may do: the rules of the user, and what counts without one.
//!
//! systemb only knows the answer. Whoever holds something back asks for it with `may`, and has the shell ask the user
//! if that is the answer. Kept in `blackwind/permissions.yaml` in the configuration folder:
//!
//!     defaults: {clipboard: deny}
//!     rules:
//!       - app: org.mozilla.firefox
//!         screenshot: allow
//!       - folder: /home/me/Games
//!         awake: deny
//!
//! What a version doesn't know in there stays, but has no effect.
use crate::{log, update, Broker};
use bwbus::{map, Value};
use std::collections::BTreeMap;
use std::io::{Error, Result};
use std::path::{Path, PathBuf};
use yaml_rust2::{yaml::Hash, Yaml, YamlEmitter, YamlLoader};

pub const ALLOW: &str = "allow";
pub const ASK: &str = "ask";
pub const DENY: &str = "deny";

/// What there is to allow, with what counts for apps without a rule: asking for what could spy on the user.
const ALL: [(&str, &str); 9] = [
    ("screenshot", ASK),
    ("clipboard", ASK),
    ("microphone", ASK),
    ("shortcuts", ASK),
    ("typing", ASK),
    ("keys", ALLOW),
    ("awake", ALLOW),
    ("notifications", ALLOW),
    ("sound", ALLOW),
];

/// What a rule can be for. For one process, the first that has a rule counts.
///
/// - `file`: a program, by its whole path
/// - `guest`: a program that runs in something like Wine, by the name of its file
/// - `package`: an app that the system confines, by its name there
/// - `app`: an app of the launcher, by its id
/// - `folder`: all programs in it and below
/// - `starter`: an app and all that it starts, even other apps
pub const KINDS: [&str; 6] = ["file", "guest", "package", "app", "folder", "starter"];

const MAX_RULES: usize = 500;
/// So that a page of them fits in a message.
const LONGEST: usize = 500;
const PAGE: usize = 50;

type Answers = BTreeMap<String, String>;
/// The kind of a rule, and what it would be for
type Subject = (&'static str, String);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rule {
    pub kind: String,
    pub of: String,
    pub answers: Answers,
}

#[derive(Default)]
pub struct Permissions {
    file: Option<PathBuf>,
    /// Which version of the file this is
    version: (u64, u64),
    defaults: Answers,
    rules: Vec<Rule>,
    /// Why the file can't be used. It isn't written then, as that would lose what is in it.
    broken: Option<String>,
}

fn is_answer(text: &str) -> bool {
    [ALLOW, ASK, DENY].contains(&text)
}

fn answers(y: &Yaml) -> Answers {
    let one =
        |(k, v): (&Yaml, &Yaml)| Some((k.as_str()?.to_string(), v.as_str().filter(|v| is_answer(v))?.to_string()));
    y.as_hash().map(|h| h.iter().filter_map(one).collect()).unwrap_or_default()
}

fn parse(text: &str) -> std::result::Result<(Answers, Vec<Rule>), String> {
    let docs = YamlLoader::load_from_str(text).map_err(|e| e.to_string())?;
    let Some(doc) = docs.first() else { return Ok(Default::default()) };
    if doc.as_hash().is_none() && !doc.is_null() {
        return Err("it should have defaults and rules".into());
    }
    let one = |y: &Yaml| {
        let (kind, of) = KINDS.iter().find_map(|k| Some((*k, y[*k].as_str()?)))?;
        let answers = answers(y).into_iter().filter(|(k, _)| k != kind).collect();
        (!of.is_empty()).then(|| Rule { kind: kind.into(), of: of.into(), answers })
    };
    let rules = doc["rules"].as_vec().map(|l| l.iter().filter_map(one).take(MAX_RULES).collect());
    Ok((answers(&doc["defaults"]), rules.unwrap_or_default()))
}

fn write(defaults: &Answers, rules: &[Rule]) -> String {
    let text = |t: &str| Yaml::String(t.into());
    let hash = |a: &Answers| a.iter().map(|(k, v)| (text(k), text(v))).collect::<Hash>();
    let rules = rules.iter().map(|r| {
        let mut h = Hash::from_iter([(text(&r.kind), text(&r.of))]);
        h.extend(hash(&r.answers));
        Yaml::Hash(h)
    });
    let all = [(text("defaults"), Yaml::Hash(hash(defaults))), (text("rules"), Yaml::Array(rules.collect()))];
    let mut out = String::new();
    YamlEmitter::new(&mut out).dump(&Yaml::Hash(all.into_iter().collect())).expect("a string takes anything");
    out + "\n"
}

impl Permissions {
    pub fn new() -> Permissions {
        Permissions { file: bwos::settings_folder().map(|f| f.join("permissions.yaml")), ..Default::default() }
    }

    /// The user may have changed the file by hand.
    fn refresh(&mut self) {
        let Some(file) = &self.file else { return };
        let version = update::version_of(file);
        if version == self.version {
            return;
        }
        self.version = version;
        self.broken = None;
        let read = match std::fs::read_to_string(file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Default::default()),
            r => r.map_err(|e| e.to_string()).and_then(|t| parse(&t)),
        };
        match read {
            Ok((defaults, rules)) => (self.defaults, self.rules) = (defaults, rules),
            Err(e) => {
                // Those from before still count, so that a mistake doesn't allow anything.
                log(format_args!("{}: {e}", file.display()));
                self.broken = Some(e);
            }
        }
    }

    fn save(&mut self) -> Result<()> {
        let file = self.file.as_ref().ok_or_else(|| Error::other("there is no home folder"))?;
        let folder = file.parent().ok_or_else(|| Error::other("there is no folder for it"))?;
        std::fs::create_dir_all(folder)?;
        // Replaced in one step, so nobody reads half a file.
        let new = folder.join(format!("permissions.yaml.{}", std::process::id()));
        std::fs::write(&new, write(&self.defaults, &self.rules))?;
        std::fs::rename(&new, file)?;
        self.version = update::version_of(file);
        Ok(())
    }

    fn default(&self, what: &str) -> Option<&str> {
        let (_, usual) = ALL.iter().find(|(name, _)| *name == what)?;
        Some(self.defaults.get(what).map_or(usual, String::as_str))
    }

    /// The rule for this that says something about it
    fn rule(&self, what: &str, (kind, of): &Subject) -> Option<&str> {
        let is_for = |r: &&Rule| {
            r.kind == *kind
                && match *kind {
                    "folder" => Path::new(of).starts_with(&r.of) && Path::new(of) != Path::new(&r.of),
                    "guest" => r.of.eq_ignore_ascii_case(of),
                    _ => r.of == *of,
                }
        };
        let all = self.rules.iter().filter(is_for).filter_map(|r| Some((r.of.len(), r.answers.get(what)?)));
        // The innermost folder. Others are there once.
        all.max_by_key(|(length, _)| *length).map(|(_, a)| a.as_str())
    }

    fn may(&self, what: &str, subjects: &[Subject]) -> Option<&str> {
        let usual = self.default(what)?;
        Some(subjects.iter().find_map(|s| self.rule(what, s)).unwrap_or(usual))
    }
}

impl Broker {
    /// What a rule for this process could be about, the first being the most important one, and what to make one for if
    /// the user wants the same answer always.
    fn subjects_of(&self, process: u32) -> (Vec<Subject>, Option<Subject>) {
        let mut all = vec![];
        let (mut app, mut package) = (None, None);
        for p in std::iter::once(process).chain(bwos::starters_of(process)) {
            let one = self.is_one(p);
            if app.is_none() {
                let file = crate::identity::file_of(p);
                let guest = bwos::guest_of(p);
                let confined = bwos::package_of(p);
                let there = |kind, of: &str| (!of.is_empty()).then(|| (kind, of.to_string()));
                all.extend(there("file", &file));
                all.extend(guest.map(|g| ("guest", g)));
                all.extend(confined.iter().map(|c| ("package", c.clone())));
                all.extend(one.iter().map(|(id, _)| ("app", id.clone())));
                all.extend(there("folder", &file));
                package = package.or(confined);
            }
            all.extend(one.iter().map(|(id, _)| ("starter", id.clone())));
            app = app.or(one.map(|(id, _)| id));
        }
        let of = match (package, app) {
            (Some(p), _) => Some(("package", p)),
            (_, Some(a)) if !a.starts_with("command:") => Some(("app", a)),
            _ => all.iter().find(|(kind, _)| *kind == "file").cloned(),
        };
        (all, of.filter(|(_, of)| of.len() <= LONGEST))
    }

    /// `answer`, the app's `name`, and in `kind` and `of` what [`Broker::set_permission`] needs if the user wants the
    /// same always. Those are empty if there is no way to know the app again.
    pub fn may(&mut self, body: &Value) -> std::result::Result<Value, String> {
        let what = body.get("what").and_then(Value::str).unwrap_or_default();
        let process = body.get("process").and_then(Value::int).and_then(|p| u32::try_from(p).ok());
        let process = process.ok_or("process is missing")?;
        self.permissions.refresh();
        let (subjects, of) = self.subjects_of(process);
        let answer = self.permissions.may(what, &subjects).ok_or_else(|| format!("there is no permission {what}"))?;
        let (kind, of) = of.as_ref().map_or(("", ""), |(k, o)| (*k, o));
        let name = self.who_is(process).name;
        Ok(map([("answer", answer.into()), ("name", name.as_str().into()), ("kind", kind.into()), ("of", of.into())]))
    }

    /// The defaults and a page of the rules, with names for the user.
    pub fn permissions(&mut self, body: &Value) -> std::result::Result<Value, String> {
        self.permissions.refresh();
        let start = body.get("from").and_then(Value::int).unwrap_or(0).max(0) as usize;
        let p = &self.permissions;
        let answers = |a: &Answers| Value::Map(a.iter().map(|(k, v)| (k.clone(), v.as_str().into())).collect());
        let rules = p.rules.iter().skip(start).take(PAGE).map(|r| {
            let name = match r.kind.as_str() {
                "app" | "starter" | "package" => self.name_of_app(&r.of),
                _ => None,
            };
            let name = name.unwrap_or_else(|| r.of.clone());
            map([
                ("kind", r.kind.as_str().into()),
                ("of", r.of.as_str().into()),
                ("name", name.as_str().into()),
                ("answers", answers(&r.answers)),
            ])
        });
        let defaults = ALL.iter().map(|(what, _)| (what.to_string(), p.default(what).unwrap_or(ASK).into()));
        Ok(map([
            ("defaults", Value::Map(defaults.collect())),
            ("rules", Value::List(rules.collect())),
            ("total", (p.rules.len() as i64).into()),
            ("broken", p.broken.as_deref().unwrap_or_default().into()),
        ]))
    }

    /// `{kind, of, what, answer}`: change a rule, or make it. Without an answer, it says nothing about this any more,
    /// and without `what` it is only made. Without a kind, this is for all apps that have no rule. With `remove`, the
    /// rule goes.
    pub fn set_permission(&mut self, body: &Value) -> std::result::Result<Value, String> {
        let text = |k| body.get(k).and_then(Value::str).unwrap_or_default();
        let (kind, of, what, answer) = (text("kind"), text("of"), text("what"), text("answer"));
        if !(answer.is_empty() || is_answer(answer)) {
            return Err(format!("{answer} is no answer"));
        }
        if !(what.is_empty() && !kind.is_empty() || ALL.iter().any(|(name, _)| *name == what)) {
            return Err(format!("there is no permission {what}"));
        }
        self.permissions.refresh();
        let p = &mut self.permissions;
        if let Some(why) = &p.broken {
            return Err(format!("permissions.yaml can't be read: {why}"));
        }
        let before = (p.defaults.clone(), p.rules.clone());
        let answers = if kind.is_empty() {
            &mut p.defaults
        } else {
            let is_path = !["file", "folder"].contains(&kind) || Path::new(of).is_absolute();
            if !KINDS.contains(&kind) || of.is_empty() || of.len() > LONGEST || !is_path {
                return Err("a rule needs something that it is for".into());
            }
            let of = if kind == "folder" && of.len() > 1 { of.trim_end_matches('/') } else { of };
            let at = p.rules.iter().position(|r| r.kind == kind && r.of == of);
            if body.get("remove").and_then(Value::bool) == Some(true) {
                p.rules.remove(at.ok_or("there is no such rule")?);
                return self.changed(before);
            }
            let at = match at {
                Some(at) => at,
                None if p.rules.len() >= MAX_RULES => return Err("there are too many rules".into()),
                None => {
                    p.rules.push(Rule { kind: kind.into(), of: of.into(), ..Default::default() });
                    p.rules.len() - 1
                }
            };
            &mut p.rules[at].answers
        };
        match answer {
            _ if what.is_empty() => {}
            "" => drop(answers.remove(what)),
            a => drop(answers.insert(what.into(), a.into())),
        }
        self.changed(before)
    }

    /// Save it, and tell those that want to know.
    fn changed(&mut self, before: (Answers, Vec<Rule>)) -> std::result::Result<Value, String> {
        if let Err(e) = self.permissions.save() {
            (self.permissions.defaults, self.permissions.rules) = before;
            return Err(format!("can't save permissions.yaml: {e}"));
        }
        for name in self.permission_listeners.clone() {
            self.tell(&name, "permissions-changed", map([]));
        }
        Ok(map([]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Permissions {
        let (defaults, rules) = parse(text).unwrap();
        Permissions { defaults, rules, ..Default::default() }
    }

    #[test]
    fn the_most_exact_rule_counts() {
        let p = read(
            "defaults: {keys: ask, awake: nonsense}\n\
             rules:\n\
             - {file: /usr/bin/grim, screenshot: allow}\n\
             - {app: foot, screenshot: deny, clipboard: allow}\n\
             - {folder: /home/me/Games, awake: deny}\n\
             - {folder: /home/me/Games/good, awake: allow}\n\
             - {guest: Game.exe, notifications: deny}\n\
             - {later: than this version}\n",
        );
        let of = |kind, of: &str| (kind, of.to_string());
        let foot =
            [of("file", "/usr/bin/foot"), of("app", "foot"), of("folder", "/usr/bin/foot"), of("starter", "foot")];
        let grim = [&[of("file", "/usr/bin/grim"), of("folder", "/usr/bin/grim")][..], &foot].concat();
        let game = |f: &str| [of("file", f), of("folder", f)];
        let is = |what: &str, all: &[Subject]| p.may(what, all).unwrap().to_string();
        assert_eq!((is("screenshot", &grim), is("screenshot", &foot)), (ALLOW.into(), DENY.into()));
        assert_eq!((is("clipboard", &grim), is("clipboard", &[])), (ALLOW.into(), ASK.into()));
        assert_eq!((is("keys", &foot), is("awake", &foot)), (ASK.into(), ALLOW.into()));
        assert_eq!(is("awake", &game("/home/me/Games/x/a")), DENY);
        assert_eq!(is("awake", &game("/home/me/Games/good/a")), ALLOW);
        assert_eq!(is("awake", &game("/home/me/Gamesome/a")), ALLOW);
        assert_eq!(is("notifications", &[of("guest", "game.EXE")]), DENY);
        assert_eq!(p.may("fly", &foot), None);
    }

    #[test]
    fn files() {
        let p = read("rules:\n- {app: 'a: \"b\" #', keys: deny, camera: ask}\n- {folder: 'yes'}\n");
        assert_eq!((p.rules.len(), p.rules[0].answers.len()), (2, 2));
        assert_eq!(parse(&write(&p.defaults, &p.rules)).unwrap(), (p.defaults, p.rules));
        assert_eq!(parse("").unwrap(), Default::default());
        assert!(parse("[a").is_err() && parse("words").is_err());
    }
}
