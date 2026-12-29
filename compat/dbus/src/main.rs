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
//! So far it provides notifications, the tray, and pictures of the screen. Installed services start when they
//! are called. That needs the `apps` grant, and they get the environment that the session file sets for this
//! program, so that is the place for `WAYLAND_DISPLAY`.
mod appearance;
mod broker;
mod notifications;
mod portal;
mod services;
mod tray;
mod wire;

use broker::Broker;
use bw_abi::keep;
use bwbus::{until_session_ends, Bus, Call, HAND_OVER, SYSTEMB};
use bwos::gpu::{read_with_handles, write_with_handles};
use bwos::unix::Watch;
use bwos::{wait, Wait};
use notifications::Notifications;
use portal::Portal;
use services::Services;
use std::collections::{BTreeMap, VecDeque};
use std::io::{Error, ErrorKind, Result};
use std::os::fd::OwnedFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;
use tray::Tray;
use wire::{Handles, Message};

const MAX_APPS: usize = 512;
/// How often to look whether the shell is back.
const RETRY: Duration = Duration::from_secs(1);
/// Longest line while an app introduces itself.
const MAX_LINE: usize = 4096;
/// Handles that wait for the rest of their message, or for an app to take them.
const MAX_HANDLES: usize = 64;
/// An app that lets this much pile up isn't reading.
const MAX_QUEUED: usize = 64 << 20;

struct App {
    stream: Watch<UnixStream>,
    /// Past the introduction, so that messages follow.
    open: bool,
    /// Whether it has shown who it is.
    known: bool,
    /// Whether it wants handles.
    takes_handles: bool,
    input: Vec<u8>,
    /// What came with the input, in order.
    handles: Vec<OwnedFd>,
    output: Vec<u8>,
    /// What goes with the output, and at which byte.
    passed: VecDeque<(usize, Handles)>,
}

impl App {
    fn new(stream: UnixStream) -> App {
        App {
            stream: Watch(stream),
            open: false,
            known: false,
            takes_handles: false,
            input: vec![],
            handles: vec![],
            output: vec![],
            passed: VecDeque::new(),
        }
    }

    /// Send a message to the app, once it reads.
    fn queue(&mut self, bytes: Vec<u8>, handles: Handles) {
        if !handles.0.is_empty() {
            self.passed.push_back((self.output.len(), handles));
        }
        self.output.extend(bytes);
    }

    /// Read what there is. False if the app has left.
    fn read(&mut self) -> Result<bool> {
        let mut part = [0; 65536];
        match read_with_handles(&self.stream.0, &mut part, &mut self.handles) {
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
            // Handles go with the first byte of what is written at once.
            let next = |i: usize| self.passed.get(i).map_or(self.output.len(), |p| p.0);
            let now = !self.passed.is_empty() && next(0) == done;
            let (handles, end) = if now { (&self.passed[0].1 .0[..], next(1)) } else { (&[][..], next(0)) };
            match write_with_handles(&self.stream.0, &self.output[done..end], handles) {
                Ok(n) => {
                    done += n;
                    if now && n > 0 {
                        self.passed.pop_front();
                    }
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        self.output.drain(..done);
        self.passed.iter_mut().for_each(|p| p.0 -= done);
        let handles: usize = self.passed.iter().map(|p| p.1 .0.len()).sum();
        if self.output.len() > MAX_QUEUED || handles > MAX_HANDLES {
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
                (Some("NEGOTIATE_UNIX_FD"), ..) if self.known => {
                    self.takes_handles = true;
                    "AGREE_UNIX_FD".into()
                }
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
        let mut m = Message::parse(&self.input[..n]).map_err(bad)?;
        self.input.drain(..n);
        // They come no later than the end of their message.
        let count = m.expects as usize;
        if count > self.handles.len() || count > 0 && !self.takes_handles {
            return Err(Error::other("didn't send the handles that it announced"));
        }
        m.handles = Handles(Rc::new(self.handles.drain(..count).collect()));
        Ok(Some(m))
    }
}

keep!(struct App { stream, open, known, takes_handles, input, handles, output, passed });
keep!(struct Server { id, broker, apps, last, notifications, tray, portal, services = Services::default() });

/// All that the next version of this program has to know.
struct Whole {
    bus: Bus,
    /// By which systemb has asked for it.
    call: Call,
    listener: Watch<UnixListener>,
    server: Server,
}
keep!(struct Whole { bus, call, listener, server });

const SERVICES: [&str; 3] = [notifications::NAME, tray::NAME, portal::NAME];

struct Server {
    id: String,
    broker: Broker,
    apps: BTreeMap<u32, App>,
    /// The number of the last one.
    last: u32,
    notifications: Notifications,
    tray: Tray,
    portal: Portal,
    services: Services,
}

impl Server {
    /// Handle what an app sent. False if it has left.
    fn serve(&mut self, id: u32) -> Result<bool> {
        let app = self.apps.get_mut(&id).unwrap();
        if !app.read()? {
            return Ok(false);
        }
        app.introduce(&self.id)?;
        if app.takes_handles {
            self.broker.takes_handles(id);
        }
        while app.open {
            let Some(m) = app.message()? else { break };
            if !self.broker.receive(id, m) {
                return Err(Error::other("didn't say hello"));
            }
        }
        if app.handles.len() > MAX_HANDLES {
            return Err(Error::other("sent handles without messages"));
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
        loop {
            for (from, m) in std::mem::take(&mut self.broker.calls) {
                if m.path == tray::PATH {
                    self.tray.call(&mut self.broker, from, &m);
                } else if portal::is_ours(&m.path) {
                    self.portal.call(&mut self.broker, bus, from, &m)?;
                } else {
                    self.notifications.call(&mut self.broker, bus, from, &m)?;
                }
            }
            self.tray.follow(&mut self.broker, bus)?;
            self.portal.follow(&mut self.broker, bus)?;
            self.services.follow(&mut self.broker, bus)?;
            if self.broker.out.is_empty() && self.broker.calls.is_empty() {
                return Ok(());
            }
            for (to, bytes, handles) in std::mem::take(&mut self.broker.out) {
                if let Some(app) = self.apps.get_mut(&to) {
                    app.queue(bytes, handles);
                }
            }
            for id in self.apps.keys().copied().collect::<Vec<_>>() {
                if let Err(e) = self.apps.get_mut(&id).unwrap().write() {
                    self.drop_app(id, Some(e));
                }
            }
        }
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

fn begin() -> Result<(Bus, Watch<UnixListener>, Server)> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [name] = &args[..] else { return Err(Error::other("usage: bw-dbus NAME")) };
    let mut bus = Bus::connect()?;
    let listener = Watch(listen(&socket_path(name)?)?);
    // Only has to be different from other buses.
    let id = format!("{:032x}", std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_nanos());
    let broker = Broker::new(&id, &SERVICES, &tray::LISTEN);
    let s = Server {
        id,
        broker,
        apps: BTreeMap::new(),
        last: 0,
        notifications: Notifications::default(),
        tray: Tray::default(),
        portal: Portal::default(),
        services: Services::default(),
    };
    bus.ready()?;
    Ok((bus, listener, s))
}

fn run(earlier: Option<Whole>) -> Result<()> {
    let (mut bus, mut listener, mut s) = match earlier {
        Some(mut w) => {
            w.bus.took_over(&w.call)?;
            w.server.broker.provide(&SERVICES);
            (w.bus, w.listener, w.server)
        }
        None => begin()?,
    };
    loop {
        let mut hands_over = None;
        while let Some(call) = bus.next_call()? {
            if call.member == HAND_OVER && call.from == SYSTEMB {
                hands_over = Some(call);
                continue;
            }
            bus.reply(&call, Ok((bwbus::map([]), vec![])))?;
            s.notifications.told(&mut s.broker, &call);
            s.tray.told(&mut s.broker, &call);
            s.portal.told(&mut s.broker, &call);
            s.services.told(&mut s.broker, &call);
        }
        s.deliver(&mut bus)?;
        if let Some(call) = hands_over {
            let all = Whole { bus, call, listener, server: s };
            all.bus.hand_over(&all.call, &all)?;
            // It didn't work.
            (bus, listener, s) = (all.bus, all.listener, all.server);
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
        let ready = wait(&sources, (s.tray.waits() || s.portal.waits() || s.services.waits()).then_some(RETRY))?;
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
                    s.last = s.last.checked_add(1).ok_or_else(|| Error::other("too many connections"))?;
                    s.broker.join(s.last, user, process);
                    s.apps.insert(s.last, App::new(stream));
                }
            }
        }
        s.deliver(&mut bus)?;
    }
}

fn main() -> Result<()> {
    let earlier = bw_abi::take_over::<Whole>();
    until_session_ends(run(earlier))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    /// An app that has connected, and its end.
    fn connected(hello: &[u8]) -> (App, UnixStream) {
        let (ours, theirs) = UnixStream::pair().unwrap();
        ours.set_nonblocking(true).unwrap();
        let mut app = App::new(ours);
        write_with_handles(&theirs, hello, &[]).unwrap();
        app.read().unwrap();
        app.introduce("0").unwrap();
        assert!(app.open);
        app.write().unwrap();
        let mut answer = [0; 100];
        read_with_handles(&theirs, &mut answer, &mut vec![]).unwrap();
        (app, theirs)
    }

    fn file(path: &str) -> OwnedFd {
        std::fs::File::open(path).unwrap().into()
    }

    fn number(h: &OwnedFd) -> u64 {
        std::fs::File::from(h.try_clone().unwrap()).metadata().unwrap().rdev()
    }

    #[test]
    fn handles_stay_with_their_message() {
        let introduction = b"\0AUTH EXTERNAL 30\r\nNEGOTIATE_UNIX_FD\r\nBEGIN\r\n";
        let (mut app, theirs) = connected(introduction);
        let message = |expects| {
            let (path, interface, member) = ("/a".into(), "a.b".into(), "C".into());
            Message { kind: wire::SIGNAL, serial: 1, path, interface, member, expects, ..Default::default() }.encode()
        };
        let files = ["/dev/null", "/dev/zero", "/dev/full"];
        // The first one comes in two parts.
        write_with_handles(&theirs, &message(1)[..20], &[file(files[0])]).unwrap();
        app.read().unwrap();
        assert!(app.message().unwrap().is_none());
        write_with_handles(&theirs, &[&message(1)[20..], &message(0)].concat(), &[]).unwrap();
        write_with_handles(&theirs, &message(2), &[file(files[1]), file(files[2])]).unwrap();
        (0..3).for_each(|_| assert!(app.read().unwrap()));
        let got: Vec<Message> = std::iter::from_fn(|| app.message().unwrap()).collect();
        assert_eq!(got.iter().map(|m| m.handles.0.len()).collect::<Vec<_>>(), [1, 0, 2]);

        // And on to another app.
        let (mut other, theirs) = connected(introduction);
        got.iter().for_each(|m| other.queue(m.encode(), m.handles.clone()));
        other.write().unwrap();
        assert!(other.passed.is_empty() && other.output.is_empty());
        let (mut bytes, mut handles) = (Vec::<u8>::new(), vec![]);
        while bytes.len() < got.iter().map(|m| m.encode().len()).sum() {
            let mut part = [0; 1000];
            let n = read_with_handles(&theirs, &mut part, &mut handles).unwrap();
            bytes.extend(&part[..n]);
        }
        assert_eq!(bytes, got.iter().flat_map(|m| m.encode()).collect::<Vec<u8>>());
        let numbers: Vec<u64> = handles.iter().map(number).collect();
        assert_eq!(numbers, files.map(|f| number(&file(f))));
    }

    #[test]
    fn missing_handles() {
        let (mut app, theirs) = connected(b"\0AUTH EXTERNAL 30\r\nNEGOTIATE_UNIX_FD\r\nBEGIN\r\n");
        let m = Message { kind: wire::REPLY, serial: 1, reply_to: 1, expects: 1, ..Default::default() };
        write_with_handles(&theirs, &m.encode(), &[]).unwrap();
        app.read().unwrap();
        assert!(app.message().is_err());
    }
}
