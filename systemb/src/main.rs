// SPDX-License-Identifier: MIT
//! The session broker: starts the programs in a session file, and routes calls
//! between them.
//!
//!     systemb SESSION.yaml [--debug-channel]
//!
//! With `--debug-channel`, whoever started systemb is on the bus as `debugger`
//! with the `debug` grant, which can see and control everything. The session
//! ends when that channel closes.
mod config;

use bwbus::{map, Kind, Message, Value, SYSTEMB};
use bwos::{wait, Channel, Handle, Process, Received, Wait, MAX_MESSAGE};
use config::{Program, DEBUGGER};
use std::collections::{BTreeMap, VecDeque};
use std::io::Result;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A peer this far behind is stuck; dropping it protects everyone else.
const MAX_QUEUE: usize = 1024;
const RESTART_LIMIT: usize = 5;
const RESTART_WINDOW: Duration = Duration::from_secs(10);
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
}

struct Broker {
    programs: BTreeMap<String, Program>,
    runtime: BTreeMap<String, Runtime>,
    peers: BTreeMap<String, Peer>,
    /// Unanswered calls: caller, serial, callee.
    pending: Vec<(String, u32, String)>,
    /// Set when the session should end.
    result: Option<i32>,
}

fn log(text: std::fmt::Arguments) {
    eprintln!("systemb: {text}");
}

impl Broker {
    fn start_waiting(&mut self) {
        let due: Vec<String> = self
            .programs
            .iter()
            .filter(|(n, p)| {
                let r = &self.runtime[*n];
                r.process.is_none() && r.exit.is_none() && p.after.iter().all(|a| self.runtime[a].ready)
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
        let started = Channel::pair().and_then(|(ours, theirs)| {
            let mut env: Vec<(&str, &str)> = program.env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            env.push(("BW_NAME", name));
            Ok((ours, Process::spawn(&find(&program.run), &program.args, &env, theirs, None)?))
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
        if program.restart && code != 0 && code != 127 {
            if runtime.starts.iter().filter(|t| t.elapsed() < RESTART_WINDOW).count() < RESTART_LIMIT {
                return self.start(name);
            }
            log(format_args!("{name} keeps failing, giving up"));
        }
        runtime.exit = Some(code);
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
            let result = self.serve(from, &m.member);
            return self.answer(from, m.serial, result);
        }
        if self.peers.get(&to).is_none_or(|p| p.channel.is_none()) {
            return self.answer(from, m.serial, Err(format!("{to} is not running")));
        }
        if self.pending.iter().filter(|(a, ..)| a == from).count() >= MAX_QUEUE {
            return self.answer(from, m.serial, Err("too many unanswered calls".into()));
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

    fn serve(&mut self, from: &str, member: &str) -> std::result::Result<Value, String> {
        match member {
            "ready" => {
                if let Some(r) = self.runtime.get_mut(from) {
                    r.ready = true;
                    self.start_waiting();
                }
                Ok(map([]))
            }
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
            "programs" => Err("needs the debug grant".into()),
            _ => Err(format!("systemb has no method {member}")),
        }
    }

    fn turn(&mut self) -> Result<()> {
        let peers: Vec<String> =
            self.peers.iter().filter(|(_, p)| p.channel.is_some()).map(|(n, _)| n.clone()).collect();
        let running: Vec<String> =
            self.runtime.iter().filter(|(_, r)| r.process.is_some()).map(|(n, _)| n.clone()).collect();
        let waits: Vec<Wait> = peers
            .iter()
            .map(|n| (&self.peers[n]).into())
            .chain(running.iter().map(|n| Wait::read(self.runtime[n].process.as_ref().unwrap())))
            .collect();
        let ready = wait(&waits, None)?;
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
        Ok(())
    }
}

impl<'a> From<&'a Peer> for Wait<'a> {
    fn from(p: &'a Peer) -> Self {
        Wait { source: p.channel.as_ref().expect("connected"), writable: !p.queue.is_empty() }
    }
}

/// Programs shipped with BlackWind sit beside systemb; others come from PATH.
fn find(run: &str) -> PathBuf {
    let beside = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join(run)));
    beside.filter(|p| !run.contains('/') && p.is_file()).unwrap_or_else(|| Path::new(run).to_path_buf())
}

fn run() -> std::result::Result<i32, String> {
    let (mut file, mut debug) = (None, false);
    for a in std::env::args().skip(1) {
        match a.as_str() {
            "--debug-channel" => debug = true,
            _ if a.starts_with('-') || file.is_some() => return Err(format!("unexpected argument {a}")),
            _ => file = Some(a),
        }
    }
    let file = file.ok_or("usage: systemb SESSION.yaml [--debug-channel]")?;
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?;
    let programs = config::parse(&text).map_err(|e| format!("{file}: {e}"))?;
    let runtime = programs.keys().map(|n| (n.clone(), Runtime::default())).collect();
    let mut b = Broker { programs, runtime, peers: BTreeMap::new(), pending: vec![], result: None };
    if debug {
        let channel = Channel::inherited().map_err(|e| format!("--debug-channel: {e}"))?;
        log(format_args!("debugging is on: this session can be watched and controlled"));
        let peer = Peer { channel: Some(channel), grants: vec!["debug".into()], ..Default::default() };
        b.peers.insert(DEBUGGER.into(), peer);
    }
    b.start_waiting();
    while b.result.is_none() && (debug || b.runtime.values().any(|r| r.process.is_some())) {
        b.turn().map_err(|e| e.to_string())?;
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
