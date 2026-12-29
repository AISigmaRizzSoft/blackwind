// SPDX-License-Identifier: MIT
//! The session broker: starts the programs in a session file, and routes calls
//! between them.
//!
//!     systemb SESSION.yaml [--debug-channel]
//!
//! With `--debug-channel`, whoever started systemb is on the bus as `debugger`
//! with the `debug` grant, which can see and control everything. The session
//! ends when that channel closes.
//!
//! systemb also keeps the list of apps a user can start. Some are programs in
//! the session file with a `launcher` name. The rest come from programs with the
//! `apps` grant, which know about apps from elsewhere:
//!
//! - `offer-apps {apps, more}`: replace the caller's list, or with `more` add to
//!   it. Each app has an `id`, a `name`, a `command` and maybe an `icon`, the
//!   path of a PNG file. `program` is the file that only this app runs, if there
//!   is one, which tells who it is when others start it. Such apps aren't on the bus. They get the environment
//!   that the session file gives the caller.
//!
//! - `start-service {id, command}`: start something in the background, with the same environment. It isn't one of the
//!   apps that the user has open, and ends after them. Then follows `service-ended {id, code}`.
//!
//! Methods for any program:
//!
//! - `ready`: programs that start after the caller can start now.
//!
//! - `who-is {process}`: which app a process belongs to: `{id, name, program}`, where the last is the file that the
//!   process runs. That is the app that was started from the list, with everything that it starts itself. But if one
//!   of its programs is what another app in the list is, such as one started in a terminal, it's that one. `id` is
//!   empty for a process that has nothing to do with this session.
//!
//! - `may {process, what}`: whether the app that the process belongs to may do something. See `permissions.rs`.
//!
//! - `permissions {from}`: what the user has decided about apps, and `tell-permissions`: call the caller's
//!   `permissions-changed` when that becomes something else.
//!
//! - `tell-when-gone {program}`: call the caller's `gone {program}` once that
//!   one has left the bus. It must be there now.
//!
//! A program should answer `hand-over`, see `bwbus::Bus::hand_over`.
//!
//! For those with the `permissions` grant, `set-permission` changes them, and `apps` below says for which there could
//! be rules. The shell may do that too.
//!
//! Methods for programs with the `shell` grant:
//!
//! - `apps {from}`: up to 100 apps starting with that one, and how many there
//!   are in total.
//! - `start-app {id}`
//! - `run-command {command}`
//! - `find-apps`: have those that offer apps look for them again, as the user wants others now.
//! - `running-apps`: the ids of those that were started and still run, the oldest first. One
//!   that was started twice is there twice. One that only opens something in another app is there as that one.
//! - `update`: have everything go on as the version that is installed now, without ending the session. When that is over,
//!   systemb calls `updated {kept, failed}` of the shell. The programs in `kept` didn't change, and with `failed`, that
//!   is why it stopped. See `update.rs`.
//! - `is-outdated`: whether another version is installed than the one that runs.
//! - `end-session`: ask apps to end, and give them a moment for that. Then end everything.
mod config;
mod identity;
mod permissions;
mod update;

use bwbus::{map, Kind, Message, Value, SYSTEMB};
use bwos::{wait, Channel, Handle, Process, Received, Wait, MAX_MESSAGE};
use config::{Program, DEBUGGER};
use identity::Identity;
use permissions::Permissions;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::Result;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A peer this far behind is stuck; dropping it protects everyone else.
const MAX_QUEUE: usize = 1024;
/// Calls from one program that another one hasn't answered. Those that wait for
/// answers never have more than one.
const MAX_UNANSWERED: usize = 256;
const MAX_APPS: usize = 256;
const MAX_OFFERS: usize = 10_000;
const RESTART_LIMIT: usize = 5;
const RESTART_WINDOW: Duration = Duration::from_secs(10);
/// How long apps have to save what they want.
const APP_TIME: Duration = Duration::from_secs(4);
/// The same for services.
const SERVICE_TIME: Duration = Duration::from_secs(1);
const SHUTDOWN_TIME: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Peer {
    /// None once disconnected.
    channel: Option<Channel>,
    queue: VecDeque<(Vec<u8>, Vec<Handle>)>,
    grants: Vec<String>,
}

#[derive(Default)]
struct Runtime {
    process: Option<Process>,
    ready: bool,
    exit: Option<i32>,
    starts: Vec<Instant>,
    /// Which version of the program runs. See [`update::version_of`].
    file: (u64, u64),
}

/// Something to start that isn't in the session file.
struct App {
    id: String,
    name: String,
    icon: String,
    command: Vec<String>,
    /// The id of the app that this only opens something in. May be empty.
    opens_in: String,
    /// The file that this app runs and no other. May be empty.
    program: String,
}

/// What a program had started in the background.
struct Service {
    /// Who that was, until it leaves or knows that this has ended.
    from: Option<String>,
    id: String,
    process: bwos::App,
}

struct Broker {
    programs: BTreeMap<String, Program>,
    runtime: BTreeMap<String, Runtime>,
    peers: BTreeMap<String, Peer>,
    /// Apps by who offered them.
    offers: BTreeMap<String, Vec<App>>,
    /// Those that were started, with their ids. One that has ended stays as long as something that it has started.
    running: Vec<(String, bwos::App)>,
    services: Vec<Service>,
    /// Unanswered calls: caller, serial, callee.
    pending: Vec<(String, u32, String)>,
    /// Who left, or will leave, and who wants to know.
    watched: BTreeSet<(String, String)>,
    /// Set when the session should end.
    result: Option<i32>,
    /// The user wants that, so nothing is wrong and there is some time.
    logs_out: bool,
    /// The number of our last call.
    serial: u32,
    /// The user wants one.
    wants_update: bool,
    update: Option<update::Update>,
    /// Programs that offer apps, and have to do that again.
    outdated: BTreeSet<String>,
    permissions: Permissions,
    /// Who wants to know when they change
    permission_listeners: BTreeSet<String>,
}

/// Whether the app itself does, and not only something that it has started.
fn runs(app: &mut bwos::App) -> bool {
    matches!(app.exit_code(), Ok(None))
}

fn log(text: std::fmt::Arguments) {
    eprintln!("systemb: {text}");
}

/// Split a typed command into arguments. Quotes group words; no shell is run.
fn split_command(text: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut escaped = false;
    let mut started = false;
    for c in text.chars() {
        if escaped {
            word.push(c);
            escaped = false;
            started = true;
        } else if c == '\\' {
            escaped = true;
            started = true;
        } else if let Some(q) = quote {
            if c == q {
                quote = None;
            } else {
                word.push(c);
            }
        } else if c == '\'' || c == '"' {
            quote = Some(c);
            started = true;
        } else if c.is_whitespace() {
            if started {
                words.push(std::mem::take(&mut word));
                started = false;
            }
        } else {
            word.push(c);
            started = true;
        }
    }
    if escaped || quote.is_some() {
        return None;
    }
    if started {
        words.push(word);
    }
    Some(words)
}

impl Broker {
    fn new(programs: BTreeMap<String, Program>) -> Broker {
        let runtime = programs.keys().map(|n| (n.clone(), Runtime::default())).collect();
        Broker {
            programs,
            runtime,
            peers: BTreeMap::new(),
            pending: vec![],
            watched: BTreeSet::new(),
            offers: BTreeMap::new(),
            running: vec![],
            services: vec![],
            result: None,
            logs_out: false,
            serial: 0,
            wants_update: false,
            update: None,
            outdated: BTreeSet::new(),
            permissions: Permissions::new(),
            permission_listeners: BTreeSet::new(),
        }
    }

    fn start_waiting(&mut self) {
        let due: Vec<String> = self
            .programs
            .iter()
            .filter(|(n, p)| {
                let r = &self.runtime[*n];
                p.launcher.is_none()
                    && r.process.is_none()
                    && r.exit.is_none()
                    && p.after.iter().all(|a| self.runtime[a].ready)
            })
            .map(|(n, _)| n.clone())
            .collect();
        for name in due {
            self.start(&name);
        }
    }

    fn start(&mut self, name: &str) {
        let program = &self.programs[name];
        let runtime = self.runtime.get_mut(name).unwrap();
        runtime.starts.retain(|t| t.elapsed() < RESTART_WINDOW);
        runtime.starts.push(Instant::now());
        runtime.exit = None;
        let path = find(&program.run);
        runtime.file = update::version_of(&path);
        let started = Channel::pair().and_then(|(ours, theirs)| {
            let mut env: Vec<(&str, &str)> = program.env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            env.push(("BW_NAME", name));
            Ok((ours, Process::spawn(&path, &program.args, &env, theirs, None)?))
        });
        match started {
            Ok((ours, process)) => {
                log(format_args!("started {name}"));
                runtime.process = Some(process);
                let peer = Peer { channel: Some(ours), grants: program.grants.clone(), ..Default::default() };
                self.peers.insert(name.to_string(), peer);
            }
            Err(e) => {
                log(format_args!("can't start {name} ({}): {e}", program.run));
                self.exited(name, 127);
            }
        }
    }

    fn exited(&mut self, name: &str, code: i32) {
        log(format_args!("{name} exited with {code}"));
        self.disconnect(name);
        let program = &self.programs[name];
        let runtime = self.runtime.get_mut(name).unwrap();
        runtime.process = None;
        runtime.ready = false;
        if program.restart && code != 0 {
            if runtime.starts.iter().filter(|t| t.elapsed() < RESTART_WINDOW).count() < RESTART_LIMIT {
                return self.start(name);
            }
            log(format_args!("{name} keeps failing, giving up"));
        }
        runtime.exit = Some(code);
        if self.outdated.remove(name) && code == 0 {
            runtime.exit = None;
            return self.start_waiting();
        }
        if program.essential {
            log(format_args!("ending the session: {name} is essential"));
            self.result = Some(code);
        }
    }

    fn disconnect(&mut self, name: &str) {
        let Some(peer) = self.peers.get_mut(name) else { return };
        if peer.channel.take().is_none() {
            return;
        }
        peer.queue.clear();
        if name == DEBUGGER {
            self.result = Some(0);
        }
        // Nobody will answer these any more.
        let (gone, kept) = std::mem::take(&mut self.pending)
            .into_iter()
            .filter(|(caller, ..)| caller != name)
            .partition(|(.., callee)| callee == name);
        self.pending = kept;
        let gone: Vec<(String, u32, String)> = gone;
        for (caller, serial, callee) in gone {
            self.answer(&caller, serial, Err(format!("{callee} disconnected")));
        }
        self.watched.retain(|(_, watcher)| watcher != name);
        self.permission_listeners.remove(name);
        self.services.iter_mut().filter(|s| s.from.as_deref() == Some(name)).for_each(|s| s.from = None);
        let (told, kept) = std::mem::take(&mut self.watched).into_iter().partition(|(left, _)| left == name);
        self.watched = kept;
        let told: BTreeSet<(String, String)> = told;
        for (_, watcher) in told {
            self.tell(&watcher, "gone", map([("program", name.into())]));
        }
    }

    fn send(&mut self, to: &str, message: Message, handles: Vec<Handle>) {
        self.send_bytes(to, message.encode(), handles);
    }

    fn send_bytes(&mut self, to: &str, bytes: Vec<u8>, handles: Vec<Handle>) {
        let Some(peer) = self.peers.get_mut(to).filter(|p| p.channel.is_some()) else { return };
        peer.queue.push_back((bytes, handles));
        if peer.queue.len() > MAX_QUEUE {
            log(format_args!("dropping {to}: it stopped reading"));
            self.disconnect(to);
        } else {
            self.flush(to);
        }
    }

    fn flush(&mut self, name: &str) {
        let Some(peer) = self.peers.get_mut(name) else { return };
        let Some(channel) = &peer.channel else { return };
        while let Some((bytes, handles)) = peer.queue.front() {
            match channel.try_send(bytes, &handles.iter().collect::<Vec<_>>()) {
                Ok(true) => drop(peer.queue.pop_front()),
                Ok(false) => return,
                Err(_) => return self.disconnect(name),
            }
        }
    }

    fn answer(&mut self, to: &str, serial: u32, result: std::result::Result<Value, String>) {
        let (kind, body) = match result {
            Ok(v) => (Kind::Reply, v),
            Err(e) => (Kind::Error, e.as_str().into()),
        };
        let m = Message { kind, serial, peer: SYSTEMB.into(), member: String::new(), grants: vec![], body };
        self.send(to, m, vec![]);
    }

    /// Take waiting messages from one peer, a limited number so that a busy
    /// peer can't starve the rest.
    fn read(&mut self, name: &str) {
        for _ in 0..64 {
            let Some(channel) = self.peers.get(name).and_then(|p| p.channel.as_ref()) else { return };
            match channel.recv() {
                Ok(Received::Message(bytes, handles)) => match Message::decode(&bytes) {
                    Some(m) => self.route(name, m, handles),
                    None => {
                        log(format_args!("dropping {name}: it sent a malformed message"));
                        return self.disconnect(name);
                    }
                },
                Ok(Received::Empty) => return,
                Ok(Received::Closed) | Err(_) => return self.disconnect(name),
            }
        }
    }

    fn route(&mut self, from: &str, mut m: Message, handles: Vec<Handle>) {
        let to = std::mem::replace(&mut m.peer, from.to_string());
        if m.kind != Kind::Call {
            // Only the program that was asked may answer, and only once.
            if let Some(i) = self.pending.iter().position(|(a, s, b)| *a == to && *s == m.serial && b == from) {
                self.pending.swap_remove(i);
                if to == SYSTEMB {
                    return self.answered(from, &m);
                }
                m.grants.clear();
                let bytes = m.encode();
                if bytes.len() > MAX_MESSAGE {
                    return self.answer(&to, m.serial, Err("answer too large".into()));
                }
                self.send_bytes(&to, bytes, handles);
            }
            return;
        }
        if to == SYSTEMB {
            let result = self.serve(from, &m.member, &m.body);
            return self.answer(from, m.serial, result);
        }
        if self.peers.get(&to).is_none_or(|p| p.channel.is_none()) {
            return self.answer(from, m.serial, Err(format!("{to} is not running")));
        }
        if self.pending.iter().filter(|(a, ..)| a == from).count() >= MAX_QUEUE {
            return self.answer(from, m.serial, Err("too many unanswered calls".into()));
        }
        if self.pending.iter().filter(|(a, _, b)| a == from && *b == to).count() >= MAX_UNANSWERED {
            return self.answer(from, m.serial, Err(format!("{to} doesn't answer")));
        }
        m.grants = self.peers[from].grants.clone();
        // The sender's name and grants were added here, so a message that
        // reached us may no longer fit. That is the sender's problem.
        let bytes = m.encode();
        if bytes.len() > MAX_MESSAGE {
            return self.answer(from, m.serial, Err("message too large".into()));
        }
        self.pending.push((from.to_string(), m.serial, to.clone()));
        self.send_bytes(&to, bytes, handles);
    }

    /// Call a program without waiting for what it says.
    fn tell(&mut self, to: &str, member: &str, body: Value) {
        let (peer, member) = (SYSTEMB.into(), member.into());
        self.send(to, Message { kind: Kind::Call, serial: 0, peer, member, grants: vec![], body }, vec![]);
    }

    fn has_grant(&self, name: &str, grant: &str) -> bool {
        self.peers.get(name).is_some_and(|p| p.grants.iter().any(|g| g == grant))
    }

    /// Those that offer apps say what there is, and then most of them have nothing more to do.
    fn find_apps(&mut self) {
        for (name, p) in self.programs.iter().filter(|(_, p)| p.grants.iter().any(|g| g == "apps")) {
            let Some(r) = self.runtime.get_mut(name).filter(|_| p.launcher.is_none()) else { continue };
            if r.exit == Some(0) {
                r.exit = None;
            } else if r.process.is_some() {
                // It is at it, or about to end, but may have looked at something old.
                self.outdated.insert(name.clone());
            }
        }
        self.start_waiting();
    }

    fn offer_apps(&mut self, from: &str, body: &Value) -> std::result::Result<Value, String> {
        let mut new = vec![];
        for a in body.get("apps").and_then(Value::list).ok_or("apps is missing")? {
            let text = |k| a.get(k).and_then(Value::str).unwrap_or_default().to_string();
            let words = a.get("command").and_then(Value::list).unwrap_or_default();
            let command: Vec<String> = words.iter().filter_map(|w| Some(w.str()?.to_string())).collect();
            // It is only for those that are started in another way, so no reason to refuse the app.
            let program = Some(text("program")).filter(|p| p.len() <= 500).unwrap_or_default();
            let app = App {
                id: text("id"),
                name: text("name"),
                icon: text("icon"),
                command,
                opens_in: text("opens-in"),
                program,
            };
            if app.id.is_empty() || app.name.is_empty() || app.command.is_empty() {
                return Err("an app needs an id, a name and a command".into());
            }
            // So that a page of them always fits in a message.
            if app.id.len() + app.name.len() + app.icon.len() + app.opens_in.len() > 500 {
                return Err(format!("{}: texts are too long", app.id));
            }
            new.push(app);
        }
        let list = self.offers.entry(from.to_string()).or_default();
        if body.get("more").and_then(Value::bool) != Some(true) {
            list.clear();
        }
        if list.len() + new.len() > MAX_OFFERS {
            return Err("too many apps".into());
        }
        list.extend(new);
        Ok(map([]))
    }

    /// What an app that was started runs as: whatever was opened in another one may be closed long before that.
    fn stays_as<'a>(&'a self, id: &'a str) -> &'a str {
        let app = self.offers.values().flatten().find(|a| a.id == id);
        app.map(|a| a.opens_in.as_str()).filter(|other| !other.is_empty()).unwrap_or(id)
    }

    fn start_app(&mut self, id: &str) -> std::result::Result<Value, String> {
        if let Some(program) = self.programs.get(id).filter(|p| p.launcher.is_some()) {
            if let Some(a) = program.after.iter().find(|a| !self.runtime[*a].ready) {
                return Err(format!("{a} is not running"));
            }
            if self.runtime[id].process.is_none() {
                self.start(id);
            }
            // Otherwise it is running already, which is fine.
            return match self.runtime[id].exit {
                Some(_) => Err(format!("{} was not found or can't be run", self.programs[id].run)),
                None => Ok(map([])),
            };
        }
        let is_full = self.count_running() >= MAX_APPS;
        let found = self.offers.iter().find_map(|(from, l)| Some((from, l.iter().find(|a| a.id == id)?)));
        let (from, app) = found.ok_or("there is no such app")?;
        if is_full {
            return Err("too many apps are running".into());
        }
        let env = self.programs.get(from).map(|p| p.env.clone()).unwrap_or_default();
        let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let (program, args) = app.command.split_first().unwrap();
        let process = bwos::App::spawn(program, args, &env).map_err(|e| format!("{program}: {e}"))?;
        self.running.push((id.into(), process));
        log(format_args!("started app {id}"));
        Ok(map([]))
    }

    fn start_service(&mut self, from: &str, body: &Value) -> std::result::Result<Value, String> {
        let id = body.get("id").and_then(Value::str).filter(|i| !i.is_empty() && i.len() <= 500);
        let id = id.ok_or("a service needs an id")?;
        let words = body.get("command").and_then(Value::list).unwrap_or_default();
        let words: Vec<String> = words.iter().filter_map(|w| Some(w.str()?.to_string())).collect();
        let (program, args) = words.split_first().ok_or("a service needs a command")?;
        if self.services.iter_mut().filter_map(|s| s.process.exit_code().ok()?.is_none().then_some(())).count()
            >= MAX_APPS
        {
            return Err("too many services are running".into());
        }
        let env = self.programs.get(from).map(|p| p.env.clone()).unwrap_or_default();
        let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let process = bwos::App::spawn(program, args, &env).map_err(|e| format!("{program}: {e}"))?;
        self.services.push(Service { from: Some(from.into()), id: id.into(), process });
        log(format_args!("started service {id}"));
        Ok(map([]))
    }

    /// How many apps the user has open. What others have left behind doesn't count.
    fn count_running(&mut self) -> usize {
        self.running.iter_mut().filter_map(|(_, a)| runs(a).then_some(())).count()
    }

    /// Say which services have exited, and forget them once nothing of them is left.
    fn end_services(&mut self) {
        let over = self.services.iter_mut().filter_map(|s| {
            let code = s.process.exit_code().unwrap_or(Some(1))?;
            Some((s.from.take()?, s.id.clone(), code))
        });
        let over: Vec<_> = over.collect();
        self.services.retain_mut(|s| s.process.is_there());
        for (from, id, code) in over {
            self.tell(&from, "service-ended", map([("id", (&*id).into()), ("code", (code as i64).into())]));
        }
    }

    fn run_command(&mut self, command: &str) -> std::result::Result<Value, String> {
        let provider = self
            .offers
            .keys()
            .find(|from| self.peers.get(*from).is_some_and(|peer| peer.grants.iter().any(|g| g == "apps")))
            .and_then(|from| self.programs.get(from));
        let env_source = provider.or_else(|| {
            self.programs.values().find(|p| p.env.contains_key("WAYLAND_DISPLAY") || p.env.contains_key("DISPLAY"))
        });
        let words = split_command(command).ok_or("couldn't parse command")?;
        let (program, args) = words.split_first().ok_or("command is empty")?;
        let env = env_source.map(|p| p.env.clone()).unwrap_or_default();
        let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        if self.count_running() >= MAX_APPS {
            return Err("too many apps are running".into());
        }
        let process = bwos::App::spawn(program, args, &env).map_err(|e| format!("{program}: {e}"))?;
        self.running.push((format!("command:{program}"), process));
        log(format_args!("started command {program}"));
        Ok(map([]))
    }

    fn serve(&mut self, from: &str, member: &str, body: &Value) -> std::result::Result<Value, String> {
        match member {
            "ready" => {
                if let Some(r) = self.runtime.get_mut(from) {
                    r.ready = true;
                    self.start_waiting();
                }
                Ok(map([]))
            }
            "tell-when-gone" => {
                let program = body.get("program").and_then(Value::str).unwrap_or_default();
                if self.peers.get(program).is_none_or(|p| p.channel.is_none()) {
                    return Err(format!("{program} is not running"));
                }
                self.watched.insert((program.into(), from.into()));
                Ok(map([]))
            }
            "who-is" => {
                let process = body.get("process").and_then(Value::int).and_then(|p| u32::try_from(p).ok());
                let Identity { id, name, program } = self.who_is(process.ok_or("process is missing")?);
                Ok(map([("id", (&*id).into()), ("name", (&*name).into()), ("program", (&*program).into())]))
            }
            "may" => self.may(body),
            "permissions" => self.permissions(body),
            "tell-permissions" => {
                self.permission_listeners.insert(from.into());
                Ok(map([]))
            }
            "set-permission" if ["permissions", "shell", "debug"].iter().any(|g| self.has_grant(from, g)) => {
                self.set_permission(body)
            }
            "set-permission" => Err("needs the permissions grant".into()),
            "programs" if self.peers[from].grants.iter().any(|g| g == "debug") => Ok(Value::Map(
                self.runtime
                    .iter()
                    .map(|(n, r)| {
                        let state = match (&r.process, r.exit) {
                            (Some(_), _) if r.ready => "ready",
                            (Some(_), _) => "starting",
                            (None, Some(_)) => "exited",
                            (None, None) => "waiting",
                        };
                        let mut v = map([("state", state.into()), ("starts", (r.starts.len() as i64).into())]);
                        if let (Value::Map(m), Some(code)) = (&mut v, r.exit) {
                            m.insert("code".into(), (code as i64).into());
                        }
                        (n.clone(), v)
                    })
                    .collect(),
            )),
            // As if it had crashed.
            "kill" if self.has_grant(from, "debug") => {
                let name = body.get("name").and_then(Value::str).unwrap_or_default();
                let running = self.runtime.get_mut(name).and_then(|r| r.process.take());
                drop(running.ok_or_else(|| format!("{name} is not running"))?);
                self.exited(name, 128 + 9);
                Ok(map([]))
            }
            "programs" | "kill" => Err("needs the debug grant".into()),
            "offer-apps" if self.has_grant(from, "apps") => self.offer_apps(from, body),
            "start-service" if self.has_grant(from, "apps") => self.start_service(from, body),
            "offer-apps" | "start-service" => Err("needs the apps grant".into()),
            "update" | "is-outdated" if self.has_grant(from, "debug") => self.serve_update(member),
            "apps" | "start-app" | "run-command" | "find-apps" | "running-apps" | "end-session" | "update"
            | "is-outdated"
                if !(self.has_grant(from, "shell") || member == "apps" && self.has_grant(from, "permissions")) =>
            {
                Err("needs the shell grant".into())
            }
            "apps" => {
                let own =
                    self.programs.iter().filter_map(|(n, p)| Some((n.as_str(), p.launcher.as_deref()?, "", true)));
                let offered =
                    self.offers.values().flatten().map(|a| (a.id.as_str(), a.name.as_str(), a.icon.as_str(), false));
                let all: Vec<_> = own.chain(offered).collect();
                let start = body.get("from").and_then(Value::int).unwrap_or(0).clamp(0, all.len() as i64) as usize;
                let list = all[start..].iter().take(100).map(|(id, name, icon, single)| {
                    let text = |t: &str| Value::from(t);
                    map([("id", text(id)), ("name", text(name)), ("icon", text(icon)), ("single", (*single).into())])
                });
                Ok(map([("total", (all.len() as i64).into()), ("apps", Value::List(list.collect()))]))
            }
            "start-app" => self.start_app(body.get("id").and_then(Value::str).unwrap_or_default()),
            "run-command" => self.run_command(body.get("command").and_then(Value::str).unwrap_or_default()),
            "find-apps" => {
                self.find_apps();
                Ok(map([]))
            }
            "running-apps" => {
                let open: Vec<String> =
                    self.running.iter_mut().filter_map(|(id, a)| runs(a).then(|| id.clone())).collect();
                let is_running =
                    |(n, p): &(&String, &Program)| p.launcher.is_some() && self.runtime[*n].process.is_some();
                let own = self.programs.iter().filter(is_running).map(|(n, _)| n.as_str());
                let mut room = MAX_MESSAGE / 2;
                let fits = |id: &&str| {
                    room = room.saturating_sub(id.len() + 16);
                    room > 0
                };
                let all = own.chain(open.iter().map(|id| self.stays_as(id)));
                Ok(Value::List(all.take_while(fits).map(Value::from).collect()))
            }
            "update" | "is-outdated" => self.serve_update(member),
            "end-session" => {
                (self.result, self.logs_out) = (Some(0), true);
                Ok(map([]))
            }
            _ => Err(format!("systemb has no method {member}")),
        }
    }

    fn turn(&mut self, time: Option<Duration>) -> Result<()> {
        let peers: Vec<String> =
            self.peers.iter().filter(|(_, p)| p.channel.is_some()).map(|(n, _)| n.clone()).collect();
        let running: Vec<String> =
            self.runtime.iter().filter(|(_, r)| r.process.is_some()).map(|(n, _)| n.clone()).collect();
        let waits: Vec<Wait> = peers
            .iter()
            .map(|n| (&self.peers[n]).into())
            .chain(running.iter().map(|n| Wait::read(self.runtime[n].process.as_ref().unwrap())))
            .chain(self.running.iter().map(|(_, a)| Wait::read(a)))
            .chain(self.services.iter().map(|s| Wait::read(&s.process)))
            .collect();
        let due = self.update_due().map(|t| t.saturating_duration_since(Instant::now()));
        let ready = wait(&waits, time.into_iter().chain(due).min())?;
        for (name, _) in peers.iter().zip(&ready).filter(|(_, r)| **r) {
            self.flush(name);
            self.read(name);
        }
        for (name, _) in running.iter().zip(&ready[peers.len()..]).filter(|(_, r)| **r) {
            // Skip a program that was replaced while handling messages above.
            let code = self.runtime.get_mut(name).unwrap().process.as_mut().map(|p| p.exit_code()).transpose()?;
            if let Some(Some(code)) = code {
                // Deliver anything it said before exiting.
                self.read(name);
                self.exited(name, code);
            }
        }
        // Forget apps that have exited. Asking for the code first is what tells when something is left.
        self.running.retain_mut(|(_, a)| runs(a) || a.is_there());
        self.end_services();
        self.go_on_updating();
        Ok(())
    }

    /// Apps end while everything that they need is still there.
    fn close_apps(&mut self) -> Result<()> {
        self.running.iter_mut().for_each(|(_, a)| a.ask_to_end());
        let deadline = Instant::now() + APP_TIME;
        while self.count_running() > 0 && Instant::now() < deadline {
            self.turn(Some(deadline.saturating_duration_since(Instant::now())))?;
        }
        for (id, _) in self.running.iter_mut().filter_map(|(id, a)| runs(a).then_some((id, ()))) {
            log(format_args!("not waiting for {id} any longer"));
        }
        // What apps have saved last may still be on its way.
        self.services.iter_mut().for_each(|s| s.process.ask_to_end());
        let deadline = Instant::now() + SERVICE_TIME;
        while self.services.iter_mut().any(|s| runs(&mut s.process)) && Instant::now() < deadline {
            self.turn(Some(deadline.saturating_duration_since(Instant::now())))?;
        }
        Ok(())
    }

    /// Closing the bus tells programs to exit. Kill those that don't.
    fn shut_down(&mut self) -> Result<()> {
        self.peers.clear();
        let deadline = Instant::now() + SHUTDOWN_TIME;
        for (name, r) in &mut self.runtime {
            let Some(process) = &mut r.process else { continue };
            wait(&[Wait::read(process)], Some(deadline.saturating_duration_since(Instant::now())))?;
            if process.exit_code()?.is_none() {
                log(format_args!("killing {name}: it ignored the end of the session"));
            }
            r.process = None; // kills it if still running
        }
        // Apps exit when the layer they were connected to is gone.
        let services = std::mem::take(&mut self.services).into_iter().map(|s| s.process);
        for mut app in std::mem::take(&mut self.running).into_iter().map(|(_, app)| app).chain(services) {
            // Not for what it has left behind. That may be meant to stay.
            if !runs(&mut app) {
                continue;
            }
            wait(&[Wait::read(&app)], Some(deadline.saturating_duration_since(Instant::now())))?;
        }
        Ok(())
    }
}

impl<'a> From<&'a Peer> for Wait<'a> {
    fn from(p: &'a Peer) -> Self {
        Wait { source: p.channel.as_ref().expect("connected"), readable: true, writable: !p.queue.is_empty() }
    }
}

/// The folder of systemb and the other programs shipped with BlackWind.
fn own_folder() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.to_path_buf())
}

/// Our own programs come first, others are found through PATH.
fn find(run: &str) -> PathBuf {
    let ours = own_folder().map(|f| f.join(run));
    ours.filter(|p| !run.contains('/') && p.is_file()).unwrap_or_else(|| Path::new(run).to_path_buf())
}

/// Let everything in the session find our programs, so that installing them
/// needs no change to the system's PATH. Last, so they never hide another's.
fn extend_path() {
    let Some(ours) = own_folder() else { return };
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut all: Vec<PathBuf> = std::env::split_paths(&path).filter(|p| !p.as_os_str().is_empty()).collect();
    if !all.contains(&ours) {
        all.push(ours);
        if let Ok(path) = std::env::join_paths(all) {
            std::env::set_var("PATH", path);
        }
    }
}

/// The session file, and whether to debug.
fn arguments() -> std::result::Result<(String, bool), String> {
    let (mut file, mut debug) = (None, false);
    for a in std::env::args().skip(1) {
        match a.as_str() {
            "--debug-channel" => debug = true,
            _ if a.starts_with('-') || file.is_some() => return Err(format!("unexpected argument {a}")),
            _ => file = Some(a),
        }
    }
    Ok((file.ok_or("usage: systemb SESSION.yaml [--debug-channel]")?, debug))
}

fn read_session(file: &str) -> std::result::Result<BTreeMap<String, Program>, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    config::parse(&text).map_err(|e| format!("{file}: {e}"))
}

fn run() -> std::result::Result<i32, String> {
    let earlier = bw_abi::take_over::<Broker>();
    let (file, debug) = arguments()?;
    let is_new = earlier.is_none();
    let mut b = match earlier {
        Some(b) => b,
        None => Broker::new(read_session(&file)?),
    };
    extend_path();
    if is_new && debug {
        let channel = Channel::inherited().map_err(|e| format!("--debug-channel: {e}"))?;
        log(format_args!("debugging is on: this session can be watched and controlled"));
        let peer = Peer { channel: Some(channel), grants: vec!["debug".into()], ..Default::default() };
        b.peers.insert(DEBUGGER.into(), peer);
    }
    if is_new {
        b.start_waiting();
    } else {
        b.took_over();
        b.go_on_updating();
    }
    while b.result.is_none() && (debug || b.runtime.values().any(|r| r.process.is_some())) {
        b.turn(None).map_err(|e| e.to_string())?;
        if b.wants_update && b.result.is_none() {
            b.start_update();
            b.go_on_updating();
        }
    }
    if b.logs_out {
        b.close_apps().map_err(|e| e.to_string())?;
    }
    b.shut_down().map_err(|e| e.to_string())?;
    Ok(b.result.unwrap_or(0))
}

fn main() {
    std::process::exit(run().unwrap_or_else(|e| {
        log(format_args!("{e}"));
        2
    }));
}
