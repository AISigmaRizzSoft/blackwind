// SPDX-License-Identifier: MIT
//! Going on as the versions of all programs that are installed now, while the session runs.
//!
//! systemb begins with itself, so that a new version of it does the rest. Then it asks the programs one after the other,
//! first those that others wait for. One that can't go on as its new version is started again if that is fine after a
//! crash as well. Others stay as they are until the next session.
use super::*;
use bw_abi::{keep, In, Keep, Out, State};
use bwbus::{HAND_OVER, STAYS, TOOK_OVER};
use std::time::UNIX_EPOCH;

/// How long a program may take to become its next version, or to be ready again.
const PATIENCE: Duration = Duration::from_secs(10);

pub struct Update {
    todo: VecDeque<String>,
    now: Option<Step>,
    /// Programs that are still the old version.
    kept: Vec<String>,
    failed: Option<String>,
}
keep!(struct Update { todo, now, kept, failed });

struct Step {
    program: String,
    /// Of the call that it hasn't answered. None if it was started again.
    asked: Option<u32>,
    until: Instant,
}
keep!(struct Step { program, asked, until });

keep!(struct Runtime { process, ready, exit, starts, file = (0, 0) });
keep!(struct Service { from, id, process });
keep!(struct App { id, name, icon, command, opens_in = String::new() });
keep!(struct Peer { channel, queue, grants });

/// All but what is in the session file, which may be a new one.
impl Keep for Broker {
    fn write(&self, out: &mut Out) -> State {
        let of = |(k, v): (&str, State)| (k.to_string(), v);
        let all = [
            ("runtime", self.runtime.write(out)),
            ("peers", self.peers.write(out)),
            ("offers", self.offers.write(out)),
            ("running", self.running.write(out)),
            ("services", self.services.write(out)),
            ("pending", self.pending.write(out)),
            ("watched", self.watched.write(out)),
            ("serial", self.serial.write(out)),
        ];
        State::Map(all.into_iter().map(of).collect())
    }

    fn read(state: &State, from: &mut In) -> std::result::Result<Self, String> {
        let programs = read_session(&arguments()?.0)?;
        let mut b = Broker::new(programs);
        fn get<T: Keep>(state: &State, name: &str, from: &mut In) -> std::result::Result<T, String> {
            bw_abi::field(state.get(name), name, from)
        }
        b.runtime.extend(get::<BTreeMap<String, Runtime>>(state, "runtime", from)?);
        b.peers = get(state, "peers", from)?;
        b.offers = get(state, "offers", from)?;
        b.running = get(state, "running", from)?;
        // Older versions had none.
        if state.get("services").is_some() {
            b.services = get(state, "services", from)?;
        }
        b.pending = get(state, "pending", from)?;
        b.watched = get(state, "watched", from)?;
        b.serial = get(state, "serial", from)?;
        for (name, p) in &b.programs {
            if let Some(peer) = b.peers.get_mut(name) {
                peer.grants = p.grants.clone();
            }
        }
        Ok(b)
    }
}

/// To notice that a file was replaced: its size, and when it was written.
pub fn version_of(path: &Path) -> (u64, u64) {
    let about = std::fs::metadata(path).ok();
    let time = about.as_ref().and_then(|a| a.modified().ok()?.duration_since(UNIX_EPOCH).ok());
    (about.map_or(0, |a| a.len()), time.map_or(0, |t| t.as_nanos() as u64))
}

impl Broker {
    /// Whether a program that runs isn't the installed version.
    pub fn is_outdated(&self) -> bool {
        let is_old = |(name, r): (&String, &Runtime)| {
            let installed = version_of(&find(&self.programs[name].run));
            r.process.is_some() && ![r.file, installed].contains(&(0, 0)) && r.file != installed
        };
        self.runtime.iter().any(is_old)
    }

    pub fn serve_update(&mut self, member: &str) -> std::result::Result<Value, String> {
        if member == "is-outdated" {
            return Ok(self.is_outdated().into());
        }
        if self.wants_update || self.update.is_some() {
            return Err("an update is going on".into());
        }
        self.wants_update = true;
        Ok(map([]))
    }

    /// Become the installed version of systemb, which goes on in [`Broker::took_over`]. If that isn't possible,
    /// everything stays as it is.
    pub fn start_update(&mut self) {
        self.wants_update = false;
        let why = match bwos::successor::own_path() {
            Some(path) => bw_abi::hand_over(&path, self),
            None => std::io::Error::other("can't find out where this program is"),
        };
        log(format_args!("can't go on as another version: {why}"));
        self.update = Some(Update { todo: VecDeque::new(), now: None, kept: vec![], failed: Some(why.to_string()) });
    }

    /// This is the new version.
    pub fn took_over(&mut self) {
        log(format_args!("systemb goes on as the installed version"));
        let gone: Vec<String> = self.runtime.keys().filter(|n| !self.programs.contains_key(*n)).cloned().collect();
        for name in gone {
            log(format_args!("ending {name}, which isn't in the session file any more"));
            self.disconnect(&name);
            self.runtime.remove(&name);
            self.offers.remove(&name);
        }
        // Those that others wait for come first.
        let mut todo: Vec<String> = vec![];
        while todo.len() < self.programs.len() {
            let is_next = |n: &&String| !todo.contains(*n) && self.programs[*n].after.iter().all(|a| todo.contains(a));
            let next: Vec<String> = self.programs.keys().filter(is_next).cloned().collect();
            todo.extend(next);
        }
        todo.retain(|n| self.runtime[n].process.is_some() && self.programs[n].launcher.is_none());
        self.update = Some(Update { todo: todo.into(), now: None, kept: vec![], failed: None });
        self.start_waiting();
    }

    /// When to stop waiting for a program.
    pub fn update_due(&self) -> Option<Instant> {
        self.update.as_ref()?.now.as_ref().map(|s| s.until)
    }

    /// Take the next steps, if nothing has to be waited for.
    pub fn go_on_updating(&mut self) {
        while let Some(update) = &mut self.update {
            if let Some(step) = &update.now {
                let runtime = &self.runtime[&step.program];
                let is_over = Instant::now() >= step.until;
                match step.asked {
                    // It has ended meanwhile, so if it runs now that is the new version.
                    _ if runtime.process.is_none() => update.now = None,
                    Some(_) if is_over => self.refused("it doesn't answer", true),
                    None if is_over || runtime.ready => update.now = None,
                    _ => return,
                }
                continue;
            }
            match update.todo.pop_front() {
                Some(name) if self.runtime[&name].process.is_none() => {}
                Some(name) => self.ask(&name),
                None => return self.end_update(),
            }
        }
    }

    fn ask(&mut self, name: &str) {
        self.serial = self.serial.wrapping_add(1);
        let program = find(&self.programs[name].run);
        // One of ours. Others are found by their name.
        let is_there = !program.is_absolute() || version_of(&program) != (0, 0);
        let body = map([("program", program.to_string_lossy().as_ref().into())]);
        let step = Step { program: name.into(), asked: Some(self.serial), until: Instant::now() + PATIENCE };
        if let Some(update) = &mut self.update {
            update.now = Some(step);
        }
        if !is_there {
            return self.refused("it isn't installed any more", false);
        }
        self.pending.push((SYSTEMB.into(), self.serial, name.into()));
        let (peer, member) = (SYSTEMB.into(), HAND_OVER.into());
        self.send(name, Message { kind: Kind::Call, serial: self.serial, peer, member, grants: vec![], body }, vec![]);
    }

    /// A program has answered a call of ours.
    pub fn answered(&mut self, from: &str, m: &Message) {
        let Some(Update { now, .. }) = &mut self.update else { return };
        if now.as_ref().is_none_or(|s| s.program != from || s.asked != Some(m.serial)) {
            return;
        }
        if m.kind == Kind::Reply && m.body.get(TOOK_OVER).and_then(Value::bool) == Some(true) {
            log(format_args!("{from} goes on as the installed version"));
            *now = None;
            let file = version_of(&find(&self.programs[from].run));
            self.runtime.get_mut(from).into_iter().for_each(|r| r.file = file);
        } else {
            let stays = m.body.get(STAYS).and_then(Value::str);
            self.refused(stays.or(m.body.str()).unwrap_or("it doesn't know how"), stays.is_none());
        }
    }

    /// The program that was asked last can't go on as another version.
    fn refused(&mut self, why: &str, may_restart: bool) {
        let Some(update) = &mut self.update else { return };
        let Some(step) = update.now.take() else { return };
        let name = step.program;
        if may_restart && self.programs[&name].restart {
            log(format_args!("starting {name} again as the installed version"));
            // Nothing is wrong with it.
            let runtime = self.runtime.get_mut(&name).unwrap();
            runtime.starts.clear();
            runtime.process = None;
            update.now = Some(Step { program: name.clone(), asked: None, until: Instant::now() + PATIENCE });
            return self.exited(&name, 128 + 9);
        }
        log(format_args!("{name} stays the version that it is: {why}"));
        // New programs may need this one to be new too.
        let program = &self.programs[&name];
        let is_needed = program.essential && program.after.is_empty();
        update.kept.push(name);
        if is_needed {
            update.failed = Some(why.into());
            update.kept.extend(update.todo.drain(..));
        }
    }

    fn end_update(&mut self) {
        let Some(update) = self.update.take() else { return };
        // Those that stay old are known now.
        let files = self.programs.iter().map(|(n, p)| (n.clone(), version_of(&find(&p.run))));
        for (name, file) in files.collect::<Vec<_>>() {
            self.runtime.get_mut(&name).into_iter().for_each(|r| r.file = file);
        }
        // These say what apps there are, and then most of them have nothing more to do. The list may be another one now.
        for (name, p) in self.programs.iter().filter(|(_, p)| p.grants.iter().any(|g| g == "apps")) {
            if let Some(r) = self.runtime.get_mut(name).filter(|r| r.exit == Some(0) && p.launcher.is_none()) {
                r.exit = None;
            }
        }
        self.start_waiting();
        let kept = Value::List(update.kept.iter().map(|k| k.as_str().into()).collect());
        let mut body = map([("kept", kept)]);
        if let (Value::Map(b), Some(why)) = (&mut body, &update.failed) {
            b.insert("failed".into(), why.as_str().into());
        }
        log(format_args!("the update is over"));
        let shells: Vec<String> = self.peers.keys().filter(|n| self.has_grant(n, "shell")).cloned().collect();
        for name in shells {
            let (peer, member, body) = (SYSTEMB.into(), "updated".into(), body.clone());
            self.send(&name, Message { kind: Kind::Call, serial: 0, peer, member, grants: vec![], body }, vec![]);
        }
    }
}
