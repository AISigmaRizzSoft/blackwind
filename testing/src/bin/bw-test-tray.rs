// SPDX-License-Identifier: MIT
//! Two icons in the tray, the way apps that aren't made for BlackWind have them:
//! over D-Bus. Used by test scenarios.
//!
//!     bw-test-tray SOCKET
//!
//! The first icon sends its pixels. A click changes its color. The second one is
//! a file, and can't do anything with a click but show its menu, like those of
//! many apps. Both have the same menu.
use bwbus::{until_session_ends, Bus};
use bwos::{unix::Watch, wait, Wait};
use dbus_messages::{Message, Writer, CALL, ERROR, NO_REPLY, SIGNAL};
use std::io::{Error, Read, Result, Write};
use std::os::unix::net::UnixStream;

const DBUS: &str = "org.freedesktop.DBus";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const ITEM: &str = "org.kde.StatusNotifierItem";
const FIRST: &str = "/StatusNotifierItem";
const SECOND: &str = "/org/example/second";
const SIDE: u32 = 44;

struct App {
    bus: Bus,
    stream: UnixStream,
    input: Vec<u8>,
    serial: u32,
    clicks: usize,
    attention: bool,
    away: bool,
}

/// What an entry of a menu says about itself.
enum About<'a> {
    Text(&'a str, &'a str),
    Number(&'a str, u32),
}
use About::{Number, Text};

/// An entry, with those below it.
fn entry(w: Writer, id: u32, about: &[About], below: impl FnOnce(Writer) -> Writer) -> Writer {
    let about = |w: Writer| {
        about.iter().fold(w, |w, a| match a {
            Text(name, text) => w.entry(name, "s").string(text),
            Number(name, n) if *name == "toggle-state" => w.entry(name, "i").u32(*n),
            Number(name, n) => w.entry(name, "b").u32(*n),
        })
    };
    w.structure().u32(id).array('{', about).array('v', below)
}

impl App {
    fn send(&mut self, m: Message) -> Result<()> {
        self.serial += 1;
        self.stream.write_all(&Message { serial: self.serial, ..m }.encode())
    }

    fn call(&mut self, to: &str, path: &str, member: &str, text: Option<&str>) -> Result<()> {
        self.send(Message {
            kind: CALL,
            path: path.into(),
            interface: to.into(),
            member: member.into(),
            destination: to.into(),
            signature: text.map_or("", |_| "s").into(),
            body: text.map_or(vec![], |t| Writer::default().string(t).done()),
            ..Default::default()
        })
    }

    fn register(&mut self) -> Result<()> {
        for path in [FIRST, SECOND] {
            self.call(WATCHER, "/StatusNotifierWatcher", "RegisterStatusNotifierItem", Some(path))?;
        }
        Ok(())
    }

    fn changed(&mut self, what: &str) -> Result<()> {
        for path in [FIRST, SECOND] {
            let (interface, member) = (ITEM.into(), what.into());
            self.send(Message { kind: SIGNAL, path: path.into(), interface, member, ..Default::default() })?;
        }
        Ok(())
    }

    fn next(&mut self) -> Result<Message> {
        let bad = |_| Error::other("not a D-Bus message");
        loop {
            if let Some(m) = Message::next(&mut self.input).map_err(bad)? {
                return Ok(m);
            }
            while let Some(call) = self.bus.next_call()? {
                self.bus.reply(&call, Err("no methods here".into()))?;
            }
            if !wait(&[Wait::read(&Watch(&self.stream)), Wait::read(self.bus.source())], None)?[0] {
                continue;
            }
            let mut part = [0; 4096];
            match self.stream.read(&mut part)? {
                0 => return Err(std::io::ErrorKind::BrokenPipe.into()),
                n => self.input.extend(&part[..n]),
            }
        }
    }

    fn properties(&self, path: &str) -> Vec<u8> {
        let status = if self.attention && path == SECOND { "NeedsAttention" } else { "Active" };
        let texts = [("Id", "test"), ("Status", status)];
        let own = std::env::current_dir().unwrap_or_default().join("testing/linux-apps/icons");
        let own = own.to_str().unwrap_or_default();
        let color = [[255, 0xff, 0xb0, 0x20], [255, 0x30, 0xd0, 0x80]][self.clicks % 2];
        let disk = |i: u32| {
            let (x, y) = ((i % SIDE) as f32 - 21.5, (i / SIDE) as f32 - 21.5);
            if x.hypot(y) < 21.0 {
                color
            } else {
                [0; 4]
            }
        };
        let pixels = |w: Writer| (0..SIDE * SIDE).flat_map(disk).fold(w, Writer::byte);
        let all = Writer::default().array('{', |w| {
            let w = texts.iter().fold(w, |w, (n, t)| w.entry(n, "s").string(t)).entry("Menu", "o").string("/menu");
            if path == SECOND {
                let w = w.entry("Title", "s").string("Second");
                w.entry("IconName", "s").string("bw-test-terminal").entry("IconThemePath", "s").string(own)
            } else {
                let list = |w: Writer| w.structure().u32(SIDE).u32(SIDE).array('y', pixels);
                w.entry("Title", "s").string("First").entry("IconPixmap", "a(iiay)").array('(', list)
            }
        });
        all.done()
    }

    fn menu(&self) -> Vec<u8> {
        let next = |w: Writer| w.signature("(ia{sv}av)");
        let none = |w| w;
        let line = |w, id| entry(next(w), id, &[Text("type", "separator")], none);
        let round = |w, id, name, on: bool| {
            let about = [Text("label", name), Text("toggle-type", "radio"), Number("toggle-state", on as u32)];
            entry(next(w), id, &about, none)
        };
        let status = |w| round(round(w, 21, "Here", !self.away), 22, "Away", self.away);
        let all = |w| {
            let mark = Number("toggle-state", self.attention as u32);
            let w = entry(next(w), 1, &[Text("label", "_Attention"), Text("toggle-type", "checkmark"), mark], none);
            let w = entry(next(w), 2, &[Text("label", "Status"), Text("children-display", "submenu")], status);
            let w = entry(next(w), 3, &[Text("label", "Updates"), Number("enabled", 0)], none);
            let w = entry(next(w), 4, &[Text("label", "Secret"), Number("visible", 0)], none);
            entry(next(line(w, 5)), 6, &[Text("label", "Quit")], none)
        };
        entry(Writer::default().u32(1), 0, &[], all).done()
    }

    /// False to quit.
    fn serve(&mut self, m: Message) -> Result<bool> {
        let mut answer = Message { kind: dbus_messages::REPLY, reply_to: m.serial, ..Default::default() };
        answer.destination = m.sender.clone();
        let mut on = true;
        match &*m.member {
            "GetAll" => (answer.signature, answer.body) = ("a{sv}".into(), self.properties(&m.path)),
            "Activate" if m.path == FIRST => {
                self.clicks += 1;
                self.changed("NewIcon")?;
            }
            "GetLayout" => (answer.signature, answer.body) = ("u(ia{sv}av)".into(), self.menu()),
            "Event" => match m.argument(0).and_then(|n| n.number()) {
                Some(1) => {
                    self.attention = !self.attention;
                    self.changed("NewStatus")?;
                }
                Some(n @ 21..=22) => self.away = n == 22,
                Some(6) => on = false,
                _ => {}
            },
            _ => {
                answer.kind = ERROR;
                answer.error = "org.freedesktop.DBus.Error.UnknownMethod".into();
            }
        }
        if m.flags & NO_REPLY == 0 {
            self.send(answer)?;
        }
        Ok(on)
    }
}

fn run() -> Result<()> {
    let bus = Bus::connect()?;
    let socket = std::env::args().nth(1).ok_or_else(|| Error::other("usage: bw-test-tray SOCKET"))?;
    let folder = std::env::var("XDG_RUNTIME_DIR").map_err(Error::other)?;
    let mut stream = UnixStream::connect(std::path::Path::new(&folder).join(socket))?;
    stream.write_all(b"\0AUTH EXTERNAL 30\r\nBEGIN\r\n")?;
    let mut line = vec![];
    while !line.ends_with(b"\r\n") {
        let mut byte = [0];
        stream.read_exact(&mut byte)?;
        line.extend(byte);
    }
    let mut app = App { bus, stream, input: vec![], serial: 0, clicks: 0, attention: false, away: false };
    app.call(DBUS, "/org/freedesktop/DBus", "Hello", None)?;
    let watch = format!("type='signal',member='NameOwnerChanged',arg0='{WATCHER}'");
    app.call(DBUS, "/org/freedesktop/DBus", "AddMatch", Some(&watch))?;
    app.register()?;
    app.bus.ready()?;
    loop {
        let m = app.next()?;
        if m.kind == ERROR {
            return Err(Error::other(m.error));
        }
        // As toolkits do when the tray comes back.
        if m.member == "NameOwnerChanged" && !m.text(2).is_empty() {
            app.register()?;
        }
        if m.kind == CALL && !app.serve(m)? {
            return Ok(());
        }
    }
}

fn main() -> Result<()> {
    until_session_ends(run())
}
