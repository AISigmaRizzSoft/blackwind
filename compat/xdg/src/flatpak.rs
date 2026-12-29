// SPDX-License-Identifier: MIT
//! Flatpak's own permissions, made to match what the user has decided in BlackWind.
//!
//! They are in a store that Flatpak and all portals share, so what the user decides here also counts on another
//! desktop. In a session of ours, nothing depends on it: we ask systemb ourselves.
//!
//! Only what a rule for the app says goes there, not what counts for all apps. What was there before comes back once
//! the rule is gone, unless something else has changed it since. Flatpak's overrides are in `overrides.rs`.
use crate::{apps::Apps, overrides};
use bwbus::{map, Bus, Value, SYSTEMB};
use dbus_messages::{Any, Writer, REPLY};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Result};
use std::path::{Path, PathBuf};

const STORE: &str = "org.freedesktop.impl.portal.PermissionStore";
const PATH: &str = "/org/freedesktop/impl/portal/PermissionStore";

/// Our name for something, then the table and the entry in the store, and what is there for yes and for no.
struct Entry {
    what: &'static str,
    place: (&'static str, &'static str),
    yes: &'static [&'static str],
    no: &'static [&'static str],
}

/// What we have a word for that the store doesn't have is only up to us, such as reading the clipboard.
const ENTRIES: [Entry; 5] = [
    Entry { what: "screenshot", place: ("screenshot", "screenshot"), yes: &["yes"], no: &["no"] },
    Entry { what: "notifications", place: ("notifications", "notification"), yes: &["yes"], no: &["no"] },
    // This lists what apps may hold up. Only one of these is about the screen.
    Entry {
        what: "awake",
        place: ("inhibit", "inhibit"),
        yes: &["logout", "switch", "suspend", "idle"],
        no: &["logout", "switch", "suspend"],
    },
    Entry { what: "microphone", place: ("devices", "microphone"), yes: &["yes"], no: &["no"] },
    Entry { what: "sound", place: ("devices", "speakers"), yes: &["yes"], no: &["no"] },
];

/// The app and the number in [`ENTRIES`]
type Key = (String, usize);

/// What we have put into the store, and what was there before. Nothing if it had no entry.
#[derive(Clone, PartialEq, Debug)]
struct Ours {
    set: Vec<String>,
    before: Vec<String>,
}

#[derive(Default)]
pub struct Flatpak {
    /// The rules may be others than those we know.
    is_old: bool,
    wanted: BTreeMap<Key, Vec<String>>,
    /// What we have asked the store for, by the number of the call
    asked: BTreeMap<u32, Key>,
}

bw_abi::keep!(struct Flatpak { is_old, wanted, asked });

fn is_id(id: &str) -> bool {
    id.contains('.') && id.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// What the user has of Flatpak
fn own_folder() -> Option<PathBuf> {
    let own = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
    Some(own.or_else(|| Some(bwos::home_folder()?.join(".local/share")))?.join("flatpak"))
}

/// Apps for which both the microphone and playing sound have the answer no
fn silent(wanted: &BTreeMap<Key, Vec<String>>) -> BTreeSet<String> {
    let is_denied = |app: &str, what: &str| {
        let e = ENTRIES.iter().position(|e| e.what == what).expect("it is in the list");
        wanted.get(&(app.to_string(), e)).is_some_and(|l| l == ENTRIES[e].no)
    };
    wanted.keys().map(|(app, _)| app).filter(|a| is_denied(a, "microphone") && is_denied(a, "sound")).cloned().collect()
}

/// Whether a Flatpak with this id is installed. Its entry in the launcher has the same.
fn is_installed(id: &str) -> bool {
    let all = own_folder().into_iter().chain([PathBuf::from("/var/lib/flatpak")]);
    is_id(id) && all.into_iter().any(|f| f.join("app").join(id).is_dir())
}

fn parse(text: &str) -> BTreeMap<Key, Ours> {
    let words = |t: &str| t.split(',').filter(|w| !w.is_empty()).map(String::from).collect();
    let one = |line: &str| {
        let mut parts = line.split('\t');
        let (app, what) = (parts.next()?, parts.next()?);
        let entry = ENTRIES.iter().position(|e| e.what == what)?;
        Some(((app.into(), entry), Ours { set: words(parts.next()?), before: words(parts.next()?) }))
    };
    text.lines().filter_map(one).collect()
}

fn write(ours: &BTreeMap<Key, Ours>) -> String {
    let one = |((app, e), o): (&Key, &Ours)| {
        format!("{app}\t{}\t{}\t{}\n", ENTRIES[*e].what, o.set.join(","), o.before.join(","))
    };
    ours.iter().map(one).collect()
}

/// What to put into the store, where an empty list is for no entry, and what is ours then.
type Next = (Option<Vec<String>>, Option<Ours>);

fn decide(wanted: Option<&Vec<String>>, ours: Option<&Ours>, now: Vec<String>) -> Next {
    // If it isn't, somebody else has decided something since.
    let still = ours.filter(|o| o.set == now);
    match (wanted, ours) {
        (None, _) => (still.map(|o| o.before.clone()), None),
        // It stays, even if somebody else has changed it.
        (Some(w), Some(o)) if o.set == *w => (None, ours.cloned()),
        (Some(w), _) => {
            let before = still.map_or(now, |o| o.before.clone());
            (Some(w.clone()), Some(Ours { set: w.clone(), before }))
        }
    }
}

impl Flatpak {
    fn file() -> Result<PathBuf> {
        Ok(bwos::state_folder()?.join("flatpak-permissions"))
    }

    fn ours() -> BTreeMap<Key, Ours> {
        let text = Flatpak::file().and_then(std::fs::read_to_string);
        text.map(|t| parse(&t)).unwrap_or_default()
    }

    fn save(file: &Path, ours: &BTreeMap<Key, Ours>) -> Result<()> {
        // Replaced in one step, so that it is never lost.
        let new = file.with_extension("new");
        std::fs::write(&new, write(ours))?;
        std::fs::rename(new, file)
    }

    /// Have systemb tell us about changes. This also looks at what there is.
    pub fn begin(&mut self, bus: &mut Bus) -> Result<()> {
        self.is_old = true;
        match bus.call(SYSTEMB, "tell-permissions", map([]), &[]) {
            Err(e) if e.kind() != ErrorKind::Other => Err(e),
            _ => Ok(()),
        }
    }

    pub fn changed(&mut self) {
        self.is_old = true;
    }

    /// What the rules say about Flatpaks. None if systemb doesn't tell.
    fn read_rules(bus: &mut Bus) -> Result<Option<BTreeMap<Key, Vec<String>>>> {
        let mut wanted = BTreeMap::new();
        let mut from = 0;
        loop {
            let v = match bus.call(SYSTEMB, "permissions", map([("from", from.into())]), &[]) {
                Ok((v, _)) => v,
                Err(e) if e.kind() == ErrorKind::Other => return Ok(None),
                Err(e) => return Err(e),
            };
            let rules = v.get("rules").and_then(Value::list).unwrap_or_default();
            for r in rules {
                let text = |v: &Value, k: &str| v.get(k).and_then(Value::str).unwrap_or_default().to_string();
                let (kind, of) = (text(r, "kind"), text(r, "of"));
                if !(kind == "package" && is_id(&of) || kind == "app" && is_installed(&of)) {
                    continue;
                }
                for (e, entry) in ENTRIES.iter().enumerate() {
                    let list = match r.get("answers").map(|a| text(a, entry.what)).as_deref() {
                        Some("allow") => entry.yes,
                        Some("deny") => entry.no,
                        // No entry is what makes portals ask.
                        _ => continue,
                    };
                    let list = list.iter().map(|l| l.to_string()).collect();
                    // As in systemb, a rule for the package counts more.
                    match kind == "package" {
                        true => drop(wanted.insert((of.clone(), e), list)),
                        false => drop(wanted.entry((of.clone(), e)).or_insert(list)),
                    }
                }
            }
            from += rules.len() as i64;
            if rules.is_empty() || from >= v.get("total").and_then(Value::int).unwrap_or(0) {
                return Ok(Some(wanted));
            }
        }
    }

    pub fn follow(&mut self, apps: &mut Apps, bus: &mut Bus) -> Result<()> {
        if std::mem::take(&mut self.is_old) {
            if let Some(wanted) = Flatpak::read_rules(bus)? {
                if let (Some(folder), Ok(memory)) = (own_folder(), Flatpak::file()) {
                    let memory = memory.with_file_name("flatpak-overrides");
                    if let Err(e) = overrides::apply(&silent(&wanted), &folder, &memory) {
                        eprintln!("xdg: can't change Flatpak's overrides: {e}");
                    }
                }
                let ours = Flatpak::ours();
                let is_done = |k: &&Key| ours.get(*k).map(|o| &o.set) == wanted.get(*k);
                let all: BTreeSet<&Key> = wanted.keys().chain(ours.keys()).filter(|k| !is_done(k)).collect();
                self.asked = all
                    .into_iter()
                    .map(|key| {
                        let ((table, id), app) = (ENTRIES[key.1].place, &key.0);
                        let body = Writer::default().string(table).string(id).string(app).done();
                        (apps.call_service(STORE, PATH, (STORE, "GetPermission"), "sss", body), key.clone())
                    })
                    .collect();
                self.wanted = wanted;
            }
        }
        if self.asked.is_empty() {
            return Ok(());
        }
        for i in (0..apps.answers.len()).rev() {
            let Some(key) = self.asked.remove(&apps.answers[i].0) else { continue };
            let (_, m) = apps.answers.remove(i);
            // This is an error if there is no such entry, but also without a store.
            if m.kind != REPLY && !m.error.ends_with(".NotFound") {
                continue;
            }
            let now: Vec<String> = match m.argument(0) {
                Some(a) if m.kind == REPLY => a.list().iter().map(|a: &Any| a.text().into()).collect(),
                _ => vec![],
            };
            let mut ours = Flatpak::ours();
            let (list, new) = decide(self.wanted.get(&key), ours.get(&key), now);
            match new {
                Some(new) => drop(ours.insert(key.clone(), new)),
                None => drop(ours.remove(&key)),
            }
            // First of all, so that we never forget what was there.
            if let Err(e) = Flatpak::file().and_then(|f| Flatpak::save(&f, &ours)) {
                eprintln!("xdg: can't remember Flatpak permissions: {e}");
                continue;
            }
            let Some(list) = list else { continue };
            let ((table, id), app) = (ENTRIES[key.1].place, &key.0);
            let place = Writer::default().string(table);
            if list.is_empty() {
                let body = place.string(id).string(app).done();
                apps.call_service(STORE, PATH, (STORE, "DeletePermission"), "sss", body);
            } else {
                let body = place.u32(1).string(id).string(app).strings(list.iter().map(String::as_str)).done();
                apps.call_service(STORE, PATH, (STORE, "SetPermission"), "sbssas", body);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn puts_back_what_was_there() {
        let list = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let (yes, no) = (list(&["yes"]), list(&["no"]));
        let ours = |set: &Vec<String>, before: &Vec<String>| Ours { set: set.clone(), before: before.clone() };
        // A rule comes, changes and goes.
        let first = decide(Some(&no), None, yes.clone());
        assert_eq!(first, (Some(no.clone()), Some(ours(&no, &yes))));
        let second = decide(Some(&yes), first.1.as_ref(), no.clone());
        assert_eq!(second, (Some(yes.clone()), Some(ours(&yes, &yes))));
        assert_eq!(decide(None, first.1.as_ref(), no.clone()), (Some(yes.clone()), None));
        // There was nothing before.
        assert_eq!(decide(None, Some(&ours(&no, &vec![])), no.clone()), (Some(vec![]), None));
        // Somebody else had another idea.
        assert_eq!(decide(None, first.1.as_ref(), yes.clone()), (None, None));
        assert_eq!(decide(Some(&no), first.1.as_ref(), yes.clone()), (None, first.1.clone()));
    }

    #[test]
    fn remembers() {
        let ours = Ours { set: vec!["logout".into(), "idle".into()], before: vec![] };
        let all = BTreeMap::from([(("org.example.App".to_string(), 2), ours)]);
        assert_eq!(parse(&write(&all)), all);
        assert!(is_id("org.example.App") && !is_id("foot") && !is_id("a.b\tc") && !is_id("../a"));
    }
}
