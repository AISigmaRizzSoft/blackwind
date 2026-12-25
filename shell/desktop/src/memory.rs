// SPDX-License-Identifier: MIT
//! Opens the apps again that were open in the last session. While the session runs, a file
//! says which those are, together with what the compositor says about windows. It's never
//! long out of date, so this works after a power cut too.
//!
//! An app could end the session as soon as it starts. So that the user isn't locked out by
//! that, the file is marked until it is clear that all is well. If the mark is still there
//! the next time, nothing opens by itself.
use super::*;
use std::path::PathBuf;
use yaml_rust2::{Yaml, YamlLoader};

const VERSION: i64 = 1;
/// After something has changed.
const SOON: Duration = Duration::from_secs(2);
/// Nobody tells us where windows were moved to.
const OFTEN: Duration = Duration::from_secs(60);
/// A session that has lasted this long works.
const TRIAL: Duration = Duration::from_secs(20);
/// Apps that aren't offered by then don't exist any more.
const PATIENCE: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct Memory {
    /// None if this session isn't to be remembered.
    file: Option<PathBuf>,
    /// What is in it.
    saved: String,
    due: Option<Instant>,
    /// Still to be started, and until when they may turn up.
    waiting: Vec<String>,
    until: Option<Instant>,
    trial: Option<Instant>,
    /// The user has logged out, so windows close.
    ends: bool,
}

/// What the file says.
struct Past {
    apps: Vec<String>,
    windows: Value,
    trial: bool,
}

fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c.is_control() => out += &format!("\\u{:04x}", c as u32),
            c => out.push(c),
        }
    }
    out + "\""
}

fn write(v: &Value) -> String {
    let join = |all: Vec<String>| all.join(", ");
    match v {
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Str(s) => quote(s),
        Value::List(l) => format!("[{}]", join(l.iter().map(write).collect())),
        Value::Map(m) => {
            format!("{{{}}}", join(m.iter().map(|(k, v)| format!("{}: {}", quote(k), write(v))).collect()))
        }
    }
}

/// None for what can't be sent.
fn read(y: &Yaml) -> Option<Value> {
    Some(match y {
        Yaml::Boolean(b) => (*b).into(),
        Yaml::Integer(i) => (*i).into(),
        Yaml::String(s) => s.as_str().into(),
        Yaml::Array(l) => Value::List(l.iter().map(read).collect::<Option<_>>()?),
        Yaml::Hash(m) => {
            Value::Map(m.iter().map(|(k, v)| Some((k.as_str()?.to_string(), read(v)?))).collect::<Option<_>>()?)
        }
        _ => return None,
    })
}

fn parse(text: &str) -> Option<Past> {
    let y = YamlLoader::load_from_str(text).ok()?.into_iter().next()?;
    if y["version"].as_i64() != Some(VERSION) {
        return None;
    }
    let apps = y["apps"].as_vec()?.iter().filter_map(|a| Some(a.as_str()?.to_string())).collect();
    Some(Past { apps, windows: read(&y["windows"])?, trial: y["trial"].as_bool() == Some(true) })
}

fn compose(apps: &[String], windows: &Value, trial: bool) -> String {
    let apps: Vec<String> = apps.iter().map(|a| quote(a)).collect();
    let trial = if trial { "trial: true\n" } else { "" };
    format!("version: {VERSION}\n{trial}apps: [{}]\nwindows: {}\n", apps.join(", "), write(windows))
}

/// The file for sessions with this name.
pub fn file(name: &str) -> Result<PathBuf> {
    let is_plain = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if !is_plain {
        return Err(std::io::Error::other("the name of a session is made of letters, digits and -"));
    }
    Ok(bwos::state_folder()?.join(format!("session-{name}.yaml")))
}

impl Memory {
    pub fn new(file: Option<PathBuf>) -> Memory {
        Memory { file, ..Default::default() }
    }

    pub fn due(&self) -> Option<Instant> {
        [self.due, self.trial, self.until].into_iter().flatten().min().filter(|_| self.file.is_some() && !self.ends)
    }

    /// Windows have come, gone or changed.
    pub fn changed(&mut self) {
        let soon = Instant::now() + SOON;
        self.due = Some(self.due.map_or(soon, |d| d.min(soon)));
    }

    fn save(&mut self, text: String) {
        let Some(file) = self.file.as_ref().filter(|_| text != self.saved) else { return };
        // Replaced in one step, so that a power cut leaves one of them.
        let new = file.with_extension("new");
        let written = std::fs::File::create(&new).and_then(|mut f| {
            std::io::Write::write_all(&mut f, text.as_bytes())?;
            f.sync_all()?;
            std::fs::rename(&new, file)
        });
        match written {
            Ok(()) => self.saved = text,
            Err(e) => {
                eprintln!("shell: can't remember this session: {}: {e}", file.display());
                self.file = None;
            }
        }
    }
}

impl Desktop {
    /// The session has just started, or only the shell again.
    pub fn open_again(&mut self) -> Result<()> {
        let Some(file) = &self.memory.file else { return Ok(()) };
        let text = std::fs::read_to_string(file).unwrap_or_default();
        let past = parse(&text).filter(|p| self.s.settings().reopen && !p.apps.is_empty());
        let failed = past.as_ref().is_some_and(|p| p.trial);
        let past = past.filter(|p| !p.trial);
        self.memory.changed();
        // Only the first time, so that nothing opens twice if the shell crashes.
        let windows = past.as_ref().map_or(map([]), |p| p.windows.clone());
        let Some((answer, _)) = soft(self.s.call("compositor", "restore", map([("session", windows)])))? else {
            return Ok(());
        };
        if !flag(&answer, "first") {
            return Ok(());
        }
        if failed {
            let why = "The last session ended right after they were. You can start them yourself.";
            return self.notify(None, "Your apps weren't opened", why, 15);
        }
        let Some(past) = past else { return Ok(()) };
        self.memory.save(compose(&past.apps, &past.windows, true));
        let now = Instant::now();
        (self.memory.trial, self.memory.until) = (Some(now + TRIAL), Some(now + PATIENCE));
        self.memory.waiting = past.apps;
        self.start_waiting()
    }

    /// Start those that are known by now.
    pub fn start_waiting(&mut self) -> Result<()> {
        let known = |id: &String| self.apps.iter().any(|a| a.id == *id);
        let (now, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.memory.waiting).into_iter().partition(known);
        self.memory.waiting = later;
        for id in now {
            soft(self.s.call("systemb", "start-app", map([("id", id.as_str().into())])))?;
        }
        Ok(())
    }

    pub fn remember(&mut self) -> Result<()> {
        if self.memory.due().is_none_or(|t| t > Instant::now()) {
            return Ok(());
        }
        let is_over = |t: Option<Instant>| t.is_none_or(|t| t <= Instant::now());
        if is_over(self.memory.trial) {
            self.memory.trial = None;
        }
        if is_over(self.memory.until) {
            self.memory.until = None;
            for id in std::mem::take(&mut self.memory.waiting) {
                eprintln!("shell: {id} was open in the last session, but there is no such app now");
            }
        }
        self.memory.due = Some(Instant::now() + OFTEN);
        self.write_down()
    }

    fn write_down(&mut self) -> Result<()> {
        if !self.s.settings().reopen {
            // Nothing of it stays.
            if let Some(file) = &self.memory.file {
                let _ = std::fs::remove_file(file);
            }
            self.memory.saved.clear();
            return Ok(());
        }
        let Some((windows, _)) = soft(self.s.call("compositor", "session", map([])))? else { return Ok(()) };
        let Some((running, _)) = soft(self.s.call("systemb", "running-apps", map([])))? else { return Ok(()) };
        let running = running.list().unwrap_or_default().iter().filter_map(|a| Some(a.str()?.to_string()));
        let mut apps: Vec<String> = running.collect();
        // Those that something else has started, as far as they are apps that we can start.
        for w in windows.get("windows").and_then(Value::list).unwrap_or_default() {
            let name = text(w, "app");
            let id = self.apps.iter().find(|a| a.id.eq_ignore_ascii_case(&name)).map(|a| &a.id);
            apps.extend(id.filter(|id| !apps.contains(id)).cloned());
        }
        apps.extend(self.memory.waiting.iter().cloned());
        self.memory.save(compose(&apps, &windows, self.memory.trial.is_some()));
        Ok(())
    }

    pub fn log_out(&mut self) -> Result<()> {
        if self.memory.file.is_some() {
            self.memory.trial = None;
            self.write_down()?;
        }
        // Apps close now, and that's not how it should be the next time.
        self.memory.ends = true;
        self.memory.ends = soft(self.s.call("systemb", "end-session", map([])))?.is_some();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_in_the_file() {
        let window = map([("title", "a \"b\" \\ é: #\n".into()), ("x", (-5).into()), ("fixed", true.into())]);
        let windows = map([("windows", Value::List(vec![window])), ("y", Value::List(vec![]))]);
        let apps = ["foot".to_string(), "yes: 1".into(), "foot".into()];
        for trial in [false, true] {
            let p = parse(&compose(&apps, &windows, trial)).unwrap();
            assert_eq!((&p.apps[..], &p.windows, p.trial), (&apps[..], &windows, trial));
        }
        for wrong in
            ["", "version: 2\napps: []\nwindows: {}", "version: 1\napps: []", "version: 1\napps: 1\nwindows: {}", "\""]
        {
            assert!(parse(wrong).is_none(), "{wrong}");
        }
        assert!(file("").is_err() && file("../x").is_err());
    }
}
