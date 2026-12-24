// SPDX-License-Identifier: MIT
//! D-Bus for Linux apps, on top of systemb.
//!
//!     bw-dbus NAME
//!
//! Apps that aren't made for BlackWind expect a D-Bus session bus. This is one:
//! it listens at `$XDG_RUNTIME_DIR/NAME`, passes messages between apps, and
//! turns calls to the services of a desktop into calls on systemb's bus. No
//! other D-Bus daemon is needed, and nothing else in BlackWind knows D-Bus. Apps
//! find it by themselves if NAME is `bus`. Otherwise, or if there is a
//! `DBUS_SESSION_BUS_ADDRESS` from elsewhere, set that to `unix:path=...`.
//!
//! So far it provides notifications. It doesn't pass file descriptors, and
//! doesn't start services when they are called.
mod broker;
mod notifications;
mod wire;

use broker::Broker;
use bwbus::{until_session_ends, Bus};
use bwos::unix::Watch;
use bwos::{wait, Wait};
use notifications::Notifications;
use std::collections::BTreeMap;
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use wire::Message;

const MAX_APPS: usize = 512;
/// Longest line while an app introduces itself.
const MAX_LINE: usize = 4096;
/// An app that lets this much pile up isn't reading.
const MAX_QUEUED: usize = 64 << 20;

struct App {
    stream: Watch<UnixStream>,
    /// Past the introduction, so that messages follow.
    open: bool,
    /// Whether it has shown who it is.
    known: bool,
    input: Vec<u8>,
    output: Vec<u8>,
}

impl App {
    /// Read what there is. False if the app has left.
    fn read(&mut self) -> Result<bool> {
        let mut part = [0; 65536];
        match self.stream.0.read(&mut part) {
            Ok(0) => Ok(false),
            Ok(n) => {
                self.input.extend(&part[..n]);
                Ok(true)
            }
            Err(e) if [ErrorKind::WouldBlock, ErrorKind::Interrupted].contains(&e.kind()) => Ok(true),
            Err(e) => Err(e),
        }
    }

    fn write(&mut self) -> Result<()> {
        let mut done = 0;
        while done < self.output.len() {
            match self.stream.0.write(&self.output[done..]) {
                Ok(n) => done += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        self.output.drain(..done);
        if self.output.len() > MAX_QUEUED {
            return Err(Error::other("doesn't read its messages"));
        }
        Ok(())
    }

    /// The introduction is lines of text. Who may connect is up to the folder
    /// of the socket and the check when accepting, so anything goes here.
    fn introduce(&mut self, id: &str) -> Result<()> {
        while !self.open {
            let Some(end) = self.input.windows(2).position(|w| w == b"\r\n") else {
                return if self.input.len() > MAX_LINE { Err(Error::other("not D-Bus")) } else { Ok(()) };
            };
            let line: Vec<u8> = self.input.drain(..end + 2).collect();
            // The first line has a zero in front.
            let line = String::from_utf8_lossy(&line).trim_matches(['\0', '\r', '\n']).to_string();
            let mut words = line.split_ascii_whitespace();
            let answer = match (words.next(), words.next(), words.next()) {
                // It may tell us who it is right away, or wait to be asked.
                (Some("AUTH"), Some("EXTERNAL"), None) => "DATA".into(),
                (Some("AUTH"), Some("EXTERNAL"), Some(_)) | (Some("DATA"), ..) => {
                    self.known = true;
                    format!("OK {id}")
                }
                (Some("AUTH" | "CANCEL" | "ERROR"), ..) => {
                    self.known = false;
                    "REJECTED EXTERNAL".into()
                }
                (Some("BEGIN"), ..) if self.known => {
                    self.open = true;
                    break;
                }
                (Some("BEGIN"), ..) => return Err(Error::other("didn't say who it is")),
                // NEGOTIATE_UNIX_FD, for one.
                _ => "ERROR".into(),
            };
            self.output.extend(format!("{answer}\r\n").as_bytes());
        }
        Ok(())
    }

    /// The next complete message.
    fn message(&mut self) -> Result<Option<Message>> {
        let bad = |_| Error::other("sent an invalid message");
        let Some(n) = Message::length(&self.input).map_err(bad)?.filter(|n| *n <= self.input.len()) else {
            return Ok(None);
        };
        let m = Message::parse(&self.input[..n]).map_err(bad)?;
        self.input.drain(..n);
        Ok(Some(m))
    }
}

struct Server {
    id: String,
    broker: Broker,
    apps: BTreeMap<u32, App>,
    notifications: Notifications,
}

impl Server {
    /// Handle what an app sent. False if it has left.
    fn serve(&mut self, id: u32) -> Result<bool> {
        let app = self.apps.get_mut(&id).unwrap();
        if !app.read()? {
            return Ok(false);
        }
        app.introduce(&self.id)?;
        while app.open {
            let Some(m) = app.message()? else { break };
            if !self.broker.receive(id, m) {
                return Err(Error::other("didn't say hello"));
            }
        }
        Ok(true)
    }

    fn drop_app(&mut self, id: u32, why: Option<Error>) {
        if let Some(why) = why.filter(|w| ![ErrorKind::BrokenPipe, ErrorKind::ConnectionReset].contains(&w.kind())) {
            eprintln!("dbus: closed the connection of app {id}: {why}");
        }
        self.apps.remove(&id);
        self.broker.leave(id);
    }

    /// Do what the messages led to, until there is nothing more.
    fn deliver(&mut self, bus: &mut Bus) -> Result<()> {
        while !self.broker.calls.is_empty() || !self.broker.out.is_empty() {
            for (from, m) in std::mem::take(&mut self.broker.calls) {
                self.notifications.call(&mut self.broker, bus, from, &m)?;
            }
            for (to, bytes) in std::mem::take(&mut self.broker.out) {
                if let Some(app) = self.apps.get_mut(&to) {
                    app.output.extend(bytes);
                }
            }
            for id in self.apps.keys().copied().collect::<Vec<_>>() {
                if let Err(e) = self.apps.get_mut(&id).unwrap().write() {
                    self.drop_app(id, Some(e));
                }
            }
        }
        Ok(())
    }
}

fn socket_path(name: &str) -> Result<PathBuf> {
    let folder = std::env::var_os("XDG_RUNTIME_DIR").ok_or_else(|| Error::other("XDG_RUNTIME_DIR is not set"))?;
    Ok(Path::new(&folder).join(name))
}

fn listen(path: &Path) -> Result<UnixListener> {
    let fail = |e: Error| Error::other(format!("{}: {e}", path.display()));
    if UnixStream::connect(path).is_ok() {
        return Err(fail(ErrorKind::AddrInUse.into()));
    }
    // Left over from one that crashed.
    if std::fs::symlink_metadata(path).is_ok_and(|m| std::os::unix::fs::FileTypeExt::is_socket(&m.file_type())) {
        std::fs::remove_file(path).map_err(fail)?;
    }
    let listener = UnixListener::bind(path).map_err(fail)?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [name] = &args[..] else { return Err(Error::other("usage: bw-dbus NAME")) };
    let mut bus = Bus::connect()?;
    let listener = Watch(listen(&socket_path(name)?)?);
    // Only has to be different from other buses.
    let id = format!("{:032x}", std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_nanos());
    let broker = Broker::new(&id, &[notifications::NAME]);
    let mut s = Server { id, broker, apps: BTreeMap::new(), notifications: Notifications::default() };
    let mut last = 0u32;
    bus.ready()?;
    loop {
        while let Some(call) = bus.next_call()? {
            bus.reply(&call, Err("no methods here".into()))?;
        }
        let ids: Vec<u32> = s.apps.keys().copied().collect();
        let mut sources = vec![Wait::read(bus.source())];
        sources.extend(s.apps.values().map(|a| Wait {
            source: &a.stream,
            readable: true,
            writable: !a.output.is_empty(),
        }));
        if s.apps.len() < MAX_APPS {
            sources.push(Wait::read(&listener));
        }
        let ready = wait(&sources, None)?;
        for (id, _) in ids.iter().zip(&ready[1..]).filter(|(_, r)| **r) {
            let result = s.serve(*id).and_then(|here| {
                if here {
                    s.apps.get_mut(id).unwrap().write()?;
                }
                Ok(here)
            });
            // What it sent before leaving still counts.
            s.deliver(&mut bus)?;
            match result {
                Ok(true) => {}
                Ok(false) => s.drop_app(*id, None),
                Err(e) => s.drop_app(*id, Some(e)),
            }
        }
        if ready.get(ids.len() + 1) == Some(&true) {
            if let Ok((stream, _)) = listener.0.accept() {
                let (user, process) = bwos::unix::peer(&stream)?;
                if user == bwos::unix::user() {
                    stream.set_nonblocking(true)?;
                    last = last.checked_add(1).ok_or_else(|| Error::other("too many connections"))?;
                    s.broker.join(last, user, process);
                    let app = App { stream: Watch(stream), open: false, known: false, input: vec![], output: vec![] };
                    s.apps.insert(last, app);
                }
            }
        }
        s.deliver(&mut bus)?;
    }
}

fn main() -> Result<()> {
    until_session_ends(run())
}
