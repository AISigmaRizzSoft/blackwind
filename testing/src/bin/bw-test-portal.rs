// SPDX-License-Identifier: MIT
//! Asks for pictures of the screen, the way apps that aren't made for BlackWind do:
//! through a desktop portal. Used by test scenarios.
//!
//!     bw-test-portal SOCKET QUESTION...
//!
//! A question is `HOW=ANSWER`. HOW is `whole`, or `choose` to let the user choose a
//! part. ANSWER is what has to come of it: `no`, or the size and the color of the
//! pixel in the middle, such as `800x600:ff0000`. `close` asks, and gives up at once.
//! `wait` waits for a second. `notify` shows a notification instead. ANSWER is then the
//! action that the user chooses, or else the number that says why it went away. `look`
//! reads how apps should look, and `changed` waits for what is different:
//! `KEY:NUMBER` or `KEY:COLOR`, with a space between several. `service:NAME` calls a
//! service twice, and ANSWER is what it says each time, or the end of the error's name.
//!
//!     bw-test-portal SOCKET --serve NAME
//!
//! Such a service. It takes a moment to begin, and says its `WAYLAND_DISPLAY` and how
//! many calls there were.
#[allow(dead_code)]
#[path = "../../../compat/dbus/src/wire.rs"]
mod wire;

use bwbus::{until_session_ends, Bus};
use std::io::{BufReader, Error, Read, Result, Write};
use std::os::unix::net::UnixStream;
use wire::{Message, Writer, CALL, ERROR, REPLY, SIGNAL};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";

struct App {
    stream: UnixStream,
    input: Vec<u8>,
    serial: u32,
}

impl App {
    fn call(&mut self, to: &str, path: &str, (interface, member): (&str, &str), args: (&str, Vec<u8>)) -> Result<()> {
        self.serial += 1;
        let m = Message {
            kind: CALL,
            serial: self.serial,
            path: path.into(),
            interface: interface.into(),
            member: member.into(),
            destination: to.into(),
            signature: args.0.into(),
            body: args.1,
            ..Default::default()
        };
        self.stream.write_all(&m.encode())
    }

    fn next(&mut self) -> Result<Message> {
        let bad = |_| Error::other("not a D-Bus message");
        loop {
            if let Some(n) = Message::length(&self.input).map_err(bad)?.filter(|n| *n <= self.input.len()) {
                let bytes: Vec<u8> = self.input.drain(..n).collect();
                return Message::parse(&bytes).map_err(bad);
            }
            let mut part = [0; 4096];
            match self.stream.read(&mut part)? {
                0 => return Err(std::io::ErrorKind::BrokenPipe.into()),
                n => self.input.extend(&part[..n]),
            }
        }
    }

    fn answer(&mut self) -> Result<Message> {
        loop {
            let m = self.next()?;
            match m.kind {
                REPLY if m.reply_to == self.serial => return Ok(m),
                ERROR if m.reply_to == self.serial => return Err(Error::other(format!("got the error {}", m.error))),
                _ => {}
            }
        }
    }

    fn ask(&mut self, choose: bool, token: &str) -> Result<String> {
        let options = Writer::default().string("").array('{', |w| {
            let w = w.entry("handle_token", "s").string(token);
            w.entry("interactive", "b").u32(choose as u32)
        });
        let method = ("org.freedesktop.portal.Screenshot", "Screenshot");
        self.call(PORTAL, PATH, method, ("sa{sv}", options.done()))?;
        let path = self.answer()?.texts().first().copied().flatten().unwrap_or_default().to_string();
        match path.starts_with(PATH) && path.ends_with(token) {
            true => Ok(path),
            false => Err(Error::other(format!("strange path {path}"))),
        }
    }

    /// What the message says at its end about a setting, with colors as in style sheets.
    fn setting(key: &str, number: Option<i64>, m: &Message) -> String {
        let part = |b: &[u8]| (f64::from_le_bytes(b.try_into().unwrap()) * 255.0).round() as i64;
        let color = |b: &[u8]| b.chunks(8).map(|c| format!("{:02x}", part(c))).collect::<String>();
        let text = number.map(|n| n.to_string());
        format!("{key}:{}", text.unwrap_or_else(|| color(&m.body[m.body.len().saturating_sub(24)..])))
    }

    fn look(&mut self) -> Result<String> {
        const SETTINGS: &str = "org.freedesktop.portal.Settings";
        const LOOK: &str = "org.freedesktop.appearance";
        let driver = "org.freedesktop.DBus";
        let rule = Writer::default().string("type='signal',interface='org.freedesktop.portal.Settings'").done();
        self.call(driver, "/org/freedesktop/DBus", (driver, "AddMatch"), ("s", rule))?;
        self.answer()?;
        let mut all = vec![];
        for key in ["color-scheme", "accent-color", "contrast", "reduced-motion"] {
            // Old and new apps ask in different ways.
            let mut same = vec![];
            for method in ["Read", "ReadOne"] {
                let w = Writer::default().string(LOOK).string(key).done();
                self.call(PORTAL, PATH, (SETTINGS, method), ("ss", w))?;
                let m = self.answer()?;
                same.push(App::setting(key, m.argument(0).and_then(|v| v.number()), &m));
            }
            let w = Writer::default().strings([LOOK].into_iter()).done();
            self.call(PORTAL, PATH, (SETTINGS, "ReadAll"), ("as", w))?;
            let answer = self.answer()?.argument(0).ok_or_else(|| Error::other("no values"))?;
            match answer.get(LOOK).get(key) {
                v if v.number().is_some() => same.push(format!("{key}:{}", v.number().unwrap())),
                // The parts of a color aren't read.
                v if v.list().len() == 3 => {}
                v => return Err(Error::other(format!("{key} is {v:?}"))),
            }
            if same.iter().any(|s| *s != same[0]) {
                return Err(Error::other(format!("not the same: {same:?}")));
            }
            all.push(same.remove(0));
        }
        Ok(all.join(" "))
    }

    fn changed(&mut self) -> Result<String> {
        loop {
            let m = self.next()?;
            if m.kind == SIGNAL && m.member == "SettingChanged" {
                let key = m.texts().get(1).copied().flatten().unwrap_or_default().to_string();
                return Ok(App::setting(&key, m.argument(2).and_then(|v| v.number()), &m));
            }
        }
    }

    /// Call it again before it has answered, as it may not even run yet.
    fn service(&mut self, name: &str) -> Result<String> {
        for _ in 0..2 {
            self.call(name, "/", (name, "Do"), ("", vec![]))?;
        }
        let mut all = vec![];
        while all.len() < 2 {
            let m = self.next()?;
            match m.kind {
                REPLY => all.push(m.texts()[0].unwrap_or_default().to_string()),
                ERROR => all.push(m.error.rsplit('.').next().unwrap_or_default().to_string()),
                _ => {}
            }
        }
        Ok(all.join(" "))
    }

    fn serve(&mut self, name: &str) -> Result<()> {
        std::thread::sleep(std::time::Duration::from_millis(300));
        let driver = "org.freedesktop.DBus";
        let args = ("su", Writer::default().string(name).u32(0).done());
        self.call(driver, "/org/freedesktop/DBus", (driver, "RequestName"), args)?;
        for n in 1.. {
            let call = loop {
                let m = self.next()?;
                if m.kind == CALL {
                    break m;
                }
            };
            let text = format!("{}:{n}", std::env::var("WAYLAND_DISPLAY").unwrap_or_default());
            self.serial += 1;
            let m = Message {
                kind: REPLY,
                serial: self.serial,
                reply_to: call.serial,
                destination: call.sender,
                signature: "s".into(),
                body: Writer::default().string(&text).done(),
                ..Default::default()
            };
            self.stream.write_all(&m.encode())?;
        }
        Ok(())
    }

    fn notify(&mut self) -> Result<String> {
        const NAME: &str = "org.freedesktop.Notifications";
        const PATH: &str = "/org/freedesktop/Notifications";
        let driver = "org.freedesktop.DBus";
        let rule = Writer::default().string("type='signal',interface='org.freedesktop.Notifications'").done();
        self.call(driver, "/org/freedesktop/DBus", (driver, "AddMatch"), ("s", rule))?;
        self.answer()?;
        let w = Writer::default().string("Some chat").u32(0).string("").string("Somebody").string("Are you there?");
        let w = w.strings(["default", "Open", "reply", "Reply", "mute", "Mute"].into_iter());
        let w = w.array('{', |w| w.entry("desktop-entry", "s").string("chat")).u32(30_000);
        self.call(NAME, PATH, (NAME, "Notify"), ("susssasa{sv}i", w.done()))?;
        let id = self.answer()?.argument(0).and_then(|n| n.number());
        let mut chosen = None;
        loop {
            let m = self.next()?;
            if m.kind != SIGNAL || m.argument(0).and_then(|n| n.number()) != id {
                continue;
            }
            match &*m.member {
                "ActionInvoked" => chosen = m.texts().get(1).copied().flatten().map(String::from),
                "NotificationClosed" => {
                    let why = m.argument(1).and_then(|n| n.number()).unwrap_or(0);
                    return Ok(chosen.unwrap_or_else(|| why.to_string()));
                }
                _ => {}
            }
        }
    }

    /// What came of it, in the words of the arguments.
    fn result(&mut self, path: &str) -> Result<String> {
        let m = loop {
            let m = self.next()?;
            if m.kind == SIGNAL && m.path == path && m.member == "Response" {
                break m;
            }
        };
        let results = m.argument(1).ok_or_else(|| Error::other("no results"))?;
        let uri = results.get("uri").text();
        match m.argument(0).and_then(|n| n.number()) {
            Some(0) => {}
            Some(1) if uri.is_empty() => return Ok("no".into()),
            other => return Err(Error::other(format!("response {other:?} with {uri:?}"))),
        }
        let file = uri.strip_prefix("file://").ok_or_else(|| Error::other(format!("strange address {uri}")))?;
        let mut reader = png::Decoder::new(BufReader::new(std::fs::File::open(file)?)).read_info()?;
        let mut bytes = vec![0; reader.output_buffer_size().ok_or_else(|| Error::other("too large"))?];
        let info = reader.next_frame(&mut bytes)?;
        std::fs::remove_file(file)?;
        let at = ((info.height / 2 * info.width + info.width / 2) * 3) as usize;
        let [r, g, b] = [bytes[at], bytes[at + 1], bytes[at + 2]];
        Ok(format!("{}x{}:{r:02x}{g:02x}{b:02x}", info.width, info.height))
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let folder = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    let name = args.first().ok_or_else(|| Error::other("usage: bw-test-portal SOCKET QUESTION..."))?;
    let mut stream = UnixStream::connect(format!("{folder}/{name}"))?;
    stream.write_all(b"\0AUTH EXTERNAL\r\nDATA\r\nBEGIN\r\n")?;
    let mut lines = 0;
    while lines < 2 {
        let mut byte = [0];
        stream.read_exact(&mut byte)?;
        lines += (byte[0] == b'\n') as usize;
    }
    let mut app = App { stream, input: vec![], serial: 0 };
    let driver = "org.freedesktop.DBus";
    app.call(driver, "/org/freedesktop/DBus", (driver, "Hello"), ("", vec![]))?;
    app.answer()?;
    if let [_, serve, name] = &args[..] {
        if serve == "--serve" {
            return app.serve(name);
        }
    }
    Bus::connect()?.ready()?;
    // Apps ask for this first, to see what there is.
    let version = Writer::default().string("org.freedesktop.portal.Screenshot").string("version").done();
    app.call(PORTAL, PATH, ("org.freedesktop.DBus.Properties", "Get"), ("ss", version))?;
    if app.answer()?.argument(0).and_then(|v| v.number()) != Some(2) {
        return Err(Error::other("wrong version"));
    }
    for (i, question) in args[1..].iter().enumerate() {
        if question == "wait" {
            std::thread::sleep(std::time::Duration::from_secs(1));
            continue;
        }
        let (how, expected) = question.split_once('=').unwrap_or((question, ""));
        let service = how.strip_prefix("service:");
        if ["notify", "look", "changed"].contains(&how) || service.is_some() {
            let got = match how {
                _ if service.is_some() => app.service(service.unwrap())?,
                "notify" => app.notify()?,
                "look" => app.look()?,
                _ => app.changed()?,
            };
            if got != expected {
                return Err(Error::other(format!("question {i} led to {got}, not {expected}")));
            }
            continue;
        }
        let path = app.ask(how == "choose", &format!("question{i}"))?;
        if how == "close" {
            app.call(PORTAL, &path, ("org.freedesktop.portal.Request", "Close"), ("", vec![]))?;
            app.answer()?;
            continue;
        }
        let got = app.result(&path)?;
        if got != expected {
            return Err(Error::other(format!("question {i} led to {got}, not {expected}")));
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    until_session_ends(run())
}
