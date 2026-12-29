// SPDX-License-Identifier: MIT
//! Lets the user choose files and folders for other programs.
//!
//!     bw-files [--size WIDTHxHEIGHT] [--no-drives]
//!
//! It is always there, but has windows only while it is needed. Reading a folder can take long, on a share for example,
//! and with this program nothing else has to wait for that. Whoever wants files calls `choose-files`:
//!
//! | Name | Meaning |
//! |---|---|
//! | `id` | A number, for the answer |
//! | `kind` | `open` for files that exist, `save` for a new one, or `folder` |
//! | `title`, `accept` | Of the window, and of the button that says yes |
//! | `app` | Who wants to know, in the user's words |
//! | `folder`, `name` | Where to begin, and the name that a new file has at first |
//! | `many` | Whether the user can choose more than one |
//! | `filters`, `filter` | Types to choose from, `{name, patterns}`, and the number of the first one to use |
//! | `options` | Other questions, `{id, label, choices, chosen}`. A choice is `{id, label}`. Without any, it is `true` or `false` |
//!
//! All but the first can be left out. The program gets the call `files-chosen` later, with `id`, `paths`, `filter`, and
//! `options` with what was chosen for each id. There are no paths if the user doesn't want to. With very many, it gets
//! several calls, and all but the last have `more`. The call `forget-files` with an `id` takes a question back.
mod dialog;
mod folder;

use bw_app::{map, Call, Monitors, News, Session, Settings, Value};
use bwbus::{HAND_OVER, STAYS, SYSTEMB};
use dialog::{Answer, Dialog, Kind, Question};
use std::collections::BTreeMap;
use std::io::{Error, Result};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const CSS: &str = include_str!("files.css");
/// How often to look whether a folder was read.
const LOOK: Duration = Duration::from_millis(10);
/// How many bytes of paths go into one message. It has room for twice as much.
const MAX_PATHS: usize = 32 << 10;
const MAX_DIALOGS: usize = 8;

/// Who asked, and what they call it.
type Asker = (String, i64);

struct Files {
    s: Session,
    monitors: Monitors,
    dialogs: BTreeMap<Asker, (String, Dialog)>,
    /// Where the user was last, for each app
    last: BTreeMap<String, PathBuf>,
    size: (u32, u32),
    drives: bool,
}

impl Files {
    fn ask(&mut self, from: &str, body: &Value) -> std::result::Result<Value, String> {
        let id = body.get("id").and_then(Value::int).ok_or("there is no id")?;
        let asker = (from.to_string(), id);
        if self.dialogs.contains_key(&asker) {
            return Err("this id is in use".into());
        }
        if self.dialogs.len() >= MAX_DIALOGS {
            return Err("there are too many questions".into());
        }
        let q = Question::read(body);
        let app = if q.app.is_empty() { from.to_string() } else { q.app.clone() };
        let first = bwos::user_folders();
        let documents = if q.kind == Kind::Open { None } else { first.iter().find(|f| f.ends_with("Documents")) };
        let folders = [q.folder.as_ref(), self.last.get(&app), documents, first.first()];
        let start = folders.into_iter().flatten().find(|f| f.is_dir()).cloned().unwrap_or("/".into());
        let open = || {
            if self.dialogs.is_empty() {
                self.s.apply(Settings::load())?;
            }
            self.s.call(SYSTEMB, "tell-when-gone", map([("program", from.into())]))?;
            // Some space around it, and for the frame.
            let room = |side: u32| side.saturating_sub(40).max(1);
            let work = self.monitors.all()[0].work;
            let size = (self.size.0.min(room(work.w)), self.size.1.min(room(work.h)));
            Dialog::open(&mut self.s, q, start, size, self.drives)
        };
        let dialog = open().map_err(|e: Error| e.to_string())?;
        self.dialogs.insert(asker, (app, dialog));
        Ok(map([]))
    }

    fn call(&mut self, call: Call) -> Result<()> {
        let id = call.body.get("id").and_then(Value::int);
        let result = match (&*call.from, &*call.member) {
            (_, "choose-files") => self.ask(&call.from, &call.body),
            (from, "forget-files") => {
                self.forget(|a| a.0 == from && Some(a.1) == id)?;
                Ok(map([]))
            }
            (SYSTEMB, "gone") => {
                let program = call.body.get("program").and_then(Value::str).unwrap_or_default().to_string();
                self.forget(|a| a.0 == program)?;
                Ok(map([]))
            }
            // The user would lose what they are doing.
            (SYSTEMB, HAND_OVER) if !self.dialogs.is_empty() => Ok(map([(STAYS, "a file is being chosen".into())])),
            (_, other) => Err(format!("files has no method {other}")),
        };
        self.s.reply(&call, result)
    }

    /// Nobody waits for these any more.
    fn forget(&mut self, is_gone: impl Fn(&Asker) -> bool) -> Result<()> {
        let gone: Vec<Asker> = self.dialogs.keys().filter(|a| is_gone(a)).cloned().collect();
        for asker in gone {
            if let Some((_, d)) = self.dialogs.remove(&asker) {
                d.end(&mut self.s)?;
            }
        }
        Ok(())
    }

    fn finish(&mut self, asker: &Asker, answer: Answer) -> Result<()> {
        let Some((app, d)) = self.dialogs.remove(asker) else { return Ok(()) };
        d.end(&mut self.s)?;
        if let Some(folder) = answer.paths.first().and_then(|p| p.parent()) {
            self.last.insert(app, folder.into());
        }
        // If it has left meanwhile, nobody wants to know.
        let mut part = vec![];
        let mut length = 0;
        for path in answer.paths.iter().filter_map(|p| p.to_str()) {
            if length + path.len() > MAX_PATHS && !part.is_empty() {
                let paths = Value::List(std::mem::take(&mut part));
                let body = map([("id", asker.1.into()), ("paths", paths), ("more", true.into())]);
                self.s.post(&asker.0, "files-chosen", body)?;
                length = 0;
            }
            length += path.len() + 16;
            part.push(path.into());
        }
        let options = answer.options.into_iter().map(|(id, chosen)| (id, chosen.as_str().into())).collect();
        let body = map([
            ("id", asker.1.into()),
            ("paths", Value::List(part)),
            ("filter", (answer.filter as i64).into()),
            ("options", Value::Map(options)),
        ]);
        self.s.post(&asker.0, "files-chosen", body)
    }

    fn news(&mut self, news: News) -> Result<()> {
        let window = match &news {
            News::Action(w, _) | News::Key(w, _) | News::Typed(w, _) | News::Close(w) => *w,
            News::Picture { path, image, .. } => {
                let s = &mut self.s;
                return self.dialogs.values_mut().try_for_each(|(_, d)| d.arrived(s, path, image.clone()));
            }
            News::System(e) => {
                self.monitors.hear(e);
                return Ok(());
            }
            _ => return Ok(()),
        };
        let Some((asker, (_, d))) = self.dialogs.iter_mut().find(|(_, (_, d))| d.has(window)) else { return Ok(()) };
        let s = &mut self.s;
        let answer = match news {
            News::Action(w, action) => d.action(s, w, action)?,
            News::Key(_, key) => d.key(s, key)?,
            News::Typed(_, text) => {
                d.typed(s, &text)?;
                None
            }
            _ => d.closes(s, window)?,
        };
        let asker = asker.clone();
        answer.map_or(Ok(()), |a| self.finish(&asker, a))
    }

    fn run(&mut self) -> Result<()> {
        self.s.ready()?;
        loop {
            let is_reading = self.dialogs.values().any(|(_, d)| d.is_reading());
            match self.s.next(is_reading.then(|| Instant::now() + LOOK))? {
                News::Call(call) => self.call(call)?,
                news => self.news(news)?,
            }
            for (_, d) in self.dialogs.values_mut() {
                d.look(&mut self.s)?;
            }
        }
    }
}

fn run() -> Result<()> {
    let (mut size, mut drives) = ((760, 520), true);
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let usage = || Error::other("usage: bw-files [--size WIDTHxHEIGHT] [--no-drives]");
        match flag.as_str() {
            "--no-drives" => drives = false,
            "--size" => {
                let value = args.next().unwrap_or_default();
                let parse = |(w, h): (&str, &str)| Some((w.parse().ok()?, h.parse().ok()?));
                size = value.split_once('x').and_then(parse).ok_or_else(usage)?;
            }
            _ => return Err(usage()),
        }
    }
    let (dialogs, last) = Default::default();
    let mut files = Files { s: Session::new(CSS)?, monitors: Monitors::default(), dialogs, last, size, drives };
    files.run()
}

fn main() -> Result<()> {
    bwbus::until_session_ends(run())
}
