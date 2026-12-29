// SPDX-License-Identifier: MIT
//! Services that start when an app calls them.
//!
//! Files in `dbus-1/services` say which program has a name on the bus. systemb starts it, and what
//! apps have sent waits until the program has taken the name.
use crate::broker::{Broker, FAILED, NO_SERVICE};
use bwbus::{map, Bus, Call, Value, SYSTEMB};
use dbus_messages::{Message, Writer};
use std::collections::BTreeMap;
use std::io::{ErrorKind, Result};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

const TIMED_OUT: &str = "org.freedesktop.DBus.Error.TimedOut";
const EXITED: &str = "org.freedesktop.DBus.Error.Spawn.ChildExited";
/// Apps don't wait longer than this for an answer.
const PATIENCE: Duration = Duration::from_secs(25);
/// Messages for all that are starting.
const MAX_WAITING: usize = 1024;
/// Files larger than this aren't for services.
const MAX_FILE: u64 = 64 << 10;

struct Starting {
    since: Instant,
    /// What apps have sent to it.
    calls: Vec<(u32, Message)>,
}

bw_abi::keep!(struct Starting { since, calls });
bw_abi::keep!(struct Services { starting } new { known: BTreeMap::new(), folders: vec![] });

#[derive(Default)]
pub struct Services {
    starting: BTreeMap<String, Starting>,
    /// Commands by names, as they were when the folders had these times.
    known: BTreeMap<String, Vec<String>>,
    folders: Vec<(PathBuf, Option<SystemTime>)>,
}

/// Name and command in the file of a service.
fn parse(text: &str) -> Option<(String, Vec<String>)> {
    let lines = text.lines().map(str::trim).skip_while(|l| *l != "[D-BUS Service]").skip(1);
    let entries: BTreeMap<&str, &str> = lines
        .take_while(|l| !l.starts_with('['))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim(), v.trim()))
        .collect();
    let name = entries.get("Name").filter(|n| dbus_messages::is_bus_name(n))?;
    let command = words(entries.get("Exec")?).filter(|c| !c.is_empty())?;
    Some((name.to_string(), command))
}

/// A command as in a shell, but nothing is replaced. None if a quote has no end.
fn words(text: &str) -> Option<Vec<String>> {
    let (mut all, mut word, mut chars) = (vec![], None::<String>, text.chars());
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => all.extend(word.take()),
            '\'' => {
                let word = word.get_or_insert_default();
                loop {
                    match chars.next()? {
                        '\'' => break,
                        c => word.push(c),
                    }
                }
            }
            '"' => {
                let word = word.get_or_insert_default();
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => match chars.next()? {
                            c @ ('"' | '\\' | '$' | '`') => word.push(c),
                            c => word.extend(['\\', c]),
                        },
                        c => word.push(c),
                    }
                }
            }
            '\\' => word.get_or_insert_default().push(chars.next()?),
            c => word.get_or_insert_default().push(c),
        }
    }
    all.extend(word);
    Some(all)
}

/// Where the files are. The first one with a name counts.
fn folders() -> Vec<PathBuf> {
    let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let own = var("XDG_DATA_HOME").or_else(|| Some(var("HOME")? + "/.local/share"));
    let system = var("XDG_DATA_DIRS").unwrap_or("/usr/local/share:/usr/share".into());
    let data = own.iter().map(String::as_str).chain(system.split(':')).filter(|f| f.starts_with('/'));
    var("XDG_RUNTIME_DIR")
        .iter()
        .map(String::as_str)
        .chain(data)
        .map(|f| [f, "dbus-1/services"].iter().collect())
        .collect()
}

fn read_all(folders: &[(PathBuf, Option<SystemTime>)]) -> BTreeMap<String, Vec<String>> {
    let mut all = BTreeMap::new();
    for (folder, _) in folders {
        let files = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.path());
        let mut files: Vec<PathBuf> = files.filter(|f| f.extension().is_some_and(|e| e == "service")).collect();
        files.sort();
        let small = |f: &PathBuf| std::fs::metadata(f).is_ok_and(|m| m.is_file() && m.len() <= MAX_FILE);
        for (name, command) in
            files.iter().filter(|f| small(f)).filter_map(|f| parse(&std::fs::read_to_string(f).ok()?))
        {
            all.entry(name).or_insert(command);
        }
    }
    all
}

impl Services {
    /// Look at the files again if some have come or gone.
    fn refresh(&mut self) {
        let time = |f: &PathBuf| std::fs::metadata(f).and_then(|m| m.modified()).ok();
        let now: Vec<_> = folders().into_iter().map(|f| (f.clone(), time(&f))).collect();
        if now != self.folders {
            self.known = read_all(&now);
            self.folders = now;
        }
    }

    /// Whether to look at the time once in a while.
    pub fn waits(&self) -> bool {
        !self.starting.is_empty()
    }

    /// Start what apps want to talk to, and hand over what has waited.
    pub fn follow(&mut self, broker: &mut Broker, bus: &mut Bus) -> Result<()> {
        for (from, m) in std::mem::take(&mut broker.wanted) {
            if m.member == "ListActivatableNames" && broker.is_for_driver(&m) {
                self.refresh();
                broker.list(from, &m, self.known.keys());
                continue;
            }
            let name = broker.wanted_name(&m);
            // It may have come meanwhile.
            if broker.find(&name).is_some() {
                broker.deliver_late(from, m);
                continue;
            }
            if self.starting.values().map(|s| s.calls.len()).sum::<usize>() >= MAX_WAITING {
                broker.refuse(from, &m, FAILED, "Too many calls wait for services");
                continue;
            }
            if let Some(s) = self.starting.get_mut(&name) {
                s.calls.push((from, m));
                continue;
            }
            if broker.is_reserved(&name) {
                // Not one of these. It is about to come back.
                self.starting.insert(name, Starting { since: Instant::now(), calls: vec![(from, m)] });
                continue;
            }
            self.refresh();
            let Some(command) = self.known.get(&name) else {
                broker.refuse(from, &m, NO_SERVICE, &format!("The name {name} is not on the bus"));
                continue;
            };
            let folder = std::env::var("XDG_RUNTIME_DIR").ok();
            if !is_safe(folder.as_deref(), std::env::var_os("BLACKWIND_KEEPS_MOUNTS").is_some()) {
                eprintln!("dbus: {name} can only start after logging in again");
                broker.refuse(from, &m, NO_SERVICE, &format!("The service {name} can't be started"));
                continue;
            }
            let command = Value::List(command.iter().map(|w| w.as_str().into()).collect());
            let body = map([("id", name.as_str().into()), ("command", command)]);
            match bus.call(SYSTEMB, "start-service", body, &[]) {
                Ok(_) => {
                    self.starting.insert(name, Starting { since: Instant::now(), calls: vec![(from, m)] });
                }
                Err(e) if e.kind() == ErrorKind::Other => {
                    eprintln!("dbus: can't start {name}: {e}");
                    broker.refuse(from, &m, NO_SERVICE, &format!("The service {name} can't be started"));
                }
                Err(e) => return Err(e),
            }
        }
        let is_over = |(name, s): (&String, &Starting)| {
            (broker.find(name).is_some() || s.since.elapsed() > PATIENCE).then(|| name.clone())
        };
        let over: Vec<String> = self.starting.iter().filter_map(is_over).collect();
        for name in over {
            let calls = self.starting.remove(&name).unwrap().calls;
            if broker.find(&name).is_some() {
                calls.into_iter().for_each(|(from, m)| broker.deliver_late(from, m));
            } else {
                eprintln!("dbus: {name} should have come, but isn't on the bus");
                refuse_all(broker, calls, TIMED_OUT, &format!("The service {name} didn't come to the bus"));
            }
        }
        Ok(())
    }

    /// systemb says when one has ended.
    pub fn told(&mut self, broker: &mut Broker, call: &Call) {
        if (&*call.from, &*call.member) != (SYSTEMB, "service-ended") {
            return;
        }
        let name = call.body.get("id").and_then(Value::str).unwrap_or_default();
        let code = call.body.get("code").and_then(Value::int).unwrap_or(0);
        // Without an error, another process may go on in its place.
        if code == 0 || broker.find(name).is_some() {
            return;
        }
        if let Some(s) = self.starting.remove(name) {
            eprintln!("dbus: {name} exited with {code}");
            refuse_all(broker, s.calls, EXITED, &format!("The service {name} exited with {code}"));
        }
    }
}

/// Older versions of `start.sh` empty the session's folder at the end, with all that services have mounted there. One
/// of those still runs if BlackWind was updated without logging out.
fn is_safe(folder: Option<&str>, keeps_mounts: bool) -> bool {
    let name = folder.and_then(|f| f.trim_end_matches('/').rsplit('/').next()).unwrap_or_default();
    keeps_mounts || !name.starts_with("blackwind-")
}

fn refuse_all(broker: &mut Broker, calls: Vec<(u32, Message)>, error: &str, text: &str) {
    calls.into_iter().filter(|(from, _)| broker.is_here(*from)).collect::<Vec<_>>().into_iter().for_each(
        |(from, m)| {
            broker.refuse(from, &m, error, text);
        },
    );
}

/// The answer when a service was asked for by name, and has come.
pub fn has_started() -> Vec<u8> {
    Writer::default().u32(1).done()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files() {
        let file = |exec: &str| {
            format!(
                "# About it\n[Other]\nName=no\n[D-BUS Service]\n Name = a.b \nExec={exec}\nUser=root\n[More]\nExec=no"
            )
        };
        let command = |exec: &str| parse(&file(exec)).map(|(name, command)| (name, command.join("|")));
        assert_eq!(command("/usr/bin/a --b"), Some(("a.b".into(), "/usr/bin/a|--b".into())));
        assert_eq!(command(r#"  a 'b  c'"d\"\e" "" f\ g "#).unwrap().1, r#"a|b  cd"\e||f g"#);
        for bad in ["", "  ", "'a", "\"a", "a\\"] {
            assert_eq!(command(bad), None, "{bad}");
        }
        for bad in ["", "[D-BUS Service]\nName=a.b", "[D-BUS Service]\nExec=a", "[D-BUS Service]\nName=a\nExec=a"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn old_sessions() {
        let ours = Some("/run/user/1000/blackwind-Ab12Cd/");
        assert!(is_safe(ours, true) && !is_safe(ours, false));
        assert!(is_safe(Some("/run/user/1000"), false) && is_safe(None, false));
    }

    #[test]
    fn the_first_folder_counts() {
        let dir = std::env::temp_dir().join(format!("bw-services-{}", std::process::id()));
        for (folder, file, exec) in [("1", "x.service", "one"), ("2", "a.b.service", "two"), ("2", "c", "three")] {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
            std::fs::write(dir.join(folder).join(file), format!("[D-BUS Service]\nName=a.b\nExec={exec}")).unwrap();
        }
        let all = read_all(&["none", "1", "2"].map(|f| (dir.join(f), None)));
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(all, BTreeMap::from([("a.b".into(), vec!["one".into()])]));
    }
}
