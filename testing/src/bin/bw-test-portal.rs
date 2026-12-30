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
//! action that the user chooses, or else the number that says why it went away, or `no` if it is refused. `look`
//! reads how apps should look, and `changed` waits for what is different:
//! `files:METHOD:OPTION,...` asks for files, and ANSWER is their paths with a space between
//! them, below the folder in `TEST_FILES`, or `no`, and then what else was chosen.
//! `KEY:NUMBER` or `KEY:COLOR`, with a space between several. `service:NAME` calls a
//! service twice, and ANSWER is what it says each time, or the end of the error's name. `awake:HOW:SECONDS` keeps the
//! screen from locking for this long, HOW being `saver`, `portal`, or `logout`, which isn't about the screen and stays. ANSWER is `no` if that must fail.
//! `keys:NAME@TRIGGER,...` wants to have shortcuts, and ANSWER is `NAME:KEYS`, with a space between several, or `no`.
//! `pressed` waits for one of them, and ANSWER is its name.
//!
//!     bw-test-portal SOCKET --serve NAME
//!
//! Such a service. It takes a moment to begin, and says its `WAYLAND_DISPLAY` and how
//! many calls there were.
use bwbus::{until_session_ends, Bus};
use dbus_messages::{Message, Writer, CALL, ERROR, REPLY, SIGNAL};
use std::io::{BufReader, Error, Read, Result, Write};
use std::os::unix::net::UnixStream;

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
            if let Some(m) = Message::next(&mut self.input).map_err(bad)? {
                return Ok(m);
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
        let path = self.answer()?.text(0);
        match path.starts_with(PATH) && path.ends_with(token) {
            true => Ok(path),
            false => Err(Error::other(format!("strange path {path}"))),
        }
    }

    fn files(&mut self, how: &str, token: &str) -> Result<String> {
        const CHOOSER: &str = "org.freedesktop.portal.FileChooser";
        let folder = std::env::var("TEST_FILES").map_err(Error::other)?;
        let (method, options) = how.split_once(':').unwrap_or((how, ""));
        let has = |name: &str| options.split(',').any(|o| o == name);
        let bytes = |w: Writer, text: &str| w.array('y', |w| text.bytes().chain([0]).fold(w, Writer::byte));
        let filter = |w: Writer, name: &str, all: &[(u32, &str)]| {
            let w = w.structure().string(name);
            w.array('(', |w| all.iter().fold(w, |w, (kind, p)| w.structure().u32(*kind).string(p)))
        };
        const PICTURES: &[(u32, &str)] = &[(1, "image/png"), (0, "*.[jJ][pP][gG]")];
        let body = Writer::default().string("").string("Files, please").array('{', |w| {
            let mut w = w.entry("handle_token", "s").string(token);
            w = bytes(w.entry("current_folder", "ay"), &folder);
            for (name, on) in [("multiple", has("many")), ("directory", has("folder"))] {
                w = w.entry(name, "b").u32(on as u32);
            }
            if has("types") {
                w = w.entry("filters", "a(sa(us))").array('(', |w| {
                    let w = filter(w, "Text", &[(0, "*.txt")]);
                    filter(filter(w, "Pictures", PICTURES), "All files", &[(0, "*")])
                });
            }
            if has("pictures") {
                w = filter(w.entry("current_filter", "(sa(us))"), "Pictures", PICTURES);
            }
            if has("options") {
                w = w.entry("choices", "a(ssa(ss)s)").array('(', |w| {
                    let w = w.structure().string("encoding").string("Encoding").array('(', |w| {
                        let w = w.structure().string("utf8").string("Unicode");
                        w.structure().string("latin1").string("Western")
                    });
                    let w = w.string("utf8").structure().string("backup").string("Keep a backup");
                    w.array('(', |w| w).string("true")
                });
            }
            if has("name") {
                w = w.entry("current_name", "s").string("letter.txt");
            }
            if method == "SaveFiles" {
                w = w.entry("files", "aay").array('a', |w| bytes(bytes(w, "notes 2.txt"), "new.txt"));
            }
            w
        });
        self.call(PORTAL, PATH, (CHOOSER, method), ("ssa{sv}", body.done()))?;
        let path = self.answer()?.text(0);
        let m = self.response(&path)?;
        let results = m.argument(1).ok_or_else(|| Error::other("no results"))?;
        if m.argument(0).and_then(|n| n.number()) == Some(1) {
            return Ok("no".into());
        }
        let start = format!("file://{folder}/");
        let short = |uri: &str| uri.strip_prefix(&start).unwrap_or(uri).to_string();
        let mut all: Vec<String> = results.get("uris").list().iter().map(|u| short(u.text())).collect();
        all.extend(results.get("current_filter").list().first().map(|n| n.text().to_string()));
        for c in results.get("choices").list() {
            all.push(c.list().iter().map(|t| t.text()).collect::<Vec<_>>().join(":"));
        }
        Ok(all.join(" "))
    }

    /// The end of a request.
    fn response(&mut self, path: &str) -> Result<Message> {
        loop {
            let m = self.next()?;
            if m.kind == SIGNAL && m.path == path && m.member == "Response" {
                return Ok(m);
            }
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

    fn awake(&mut self, how: &str, token: &str) -> Result<()> {
        const SAVER: &str = "org.freedesktop.ScreenSaver";
        const INHIBIT: &str = "org.freedesktop.portal.Inhibit";
        let (how, seconds) = how.split_once(':').ok_or_else(|| Error::other("for how long?"))?;
        let wait = || std::thread::sleep(std::time::Duration::from_secs(seconds.parse().unwrap_or(0)));
        if how == "saver" {
            let path = "/org/freedesktop/ScreenSaver";
            let w = Writer::default().string("Test").string("A film").done();
            self.call(SAVER, path, (SAVER, "Inhibit"), ("ss", w))?;
            let cookie = self.answer()?.argument(0).and_then(|n| n.number()).unwrap_or(0) as u32;
            wait();
            // Only the right one counts, and only once.
            for (cookie, good) in [(cookie + 1, false), (cookie, true), (cookie, false)] {
                self.call(SAVER, "/ScreenSaver", (SAVER, "UnInhibit"), ("u", Writer::default().u32(cookie).done()))?;
                if self.answer().is_ok() != good {
                    return Err(Error::other(format!("ending {cookie} should be {good}")));
                }
            }
            return Ok(());
        }
        let flags = if how == "portal" { 8 | 4 } else { 1 };
        let options = |w: Writer| w.entry("handle_token", "s").string(token);
        let w = Writer::default().string("").u32(flags).array('{', options).done();
        self.call(PORTAL, PATH, (INHIBIT, "Inhibit"), ("sua{sv}", w))?;
        let path = self.answer()?.text(0);
        if self.response(&path)?.argument(0).and_then(|n| n.number()) != Some(0) {
            return Err(Error::other("the portal said no"));
        }
        wait();
        if how == "portal" {
            self.call(PORTAL, &path, ("org.freedesktop.portal.Request", "Close"), ("", vec![]))?;
            self.answer()?;
        }
        Ok(())
    }

    fn shortcuts(&mut self, all: &str, token: &str) -> Result<String> {
        const SHORTCUTS: &str = "org.freedesktop.portal.GlobalShortcuts";
        let options = |w: Writer| {
            let w = w.entry("handle_token", "s").string(token);
            w.entry("session_handle_token", "s").string("mine")
        };
        let args = ("a{sv}", Writer::default().array('{', options).done());
        self.call(PORTAL, PATH, (SHORTCUTS, "CreateSession"), args)?;
        let path = self.answer()?.text(0);
        let session = self.response(&path)?.argument(1).map(|r| r.get("session_handle").text().to_string());
        let session = session.filter(|s| s.ends_with("/mine")).ok_or_else(|| Error::other("no session"))?;
        let one = |w: Writer, k: &str| {
            let (name, trigger) = k.split_once('@').unwrap_or((k, ""));
            let about = |w: Writer| {
                let w = w.entry("description", "s").string(&format!("Test: {name}"));
                w.entry("preferred_trigger", "s").string(trigger)
            };
            w.structure().string(name).array('{', about)
        };
        let w = Writer::default().string(&session).array('(', |w| all.split(',').fold(w, one));
        let w = w.string("").array('{', |w| w.entry("handle_token", "s").string("bind")).done();
        self.call(PORTAL, PATH, (SHORTCUTS, "BindShortcuts"), ("oa(sa{sv})sa{sv}", w.clone()))?;
        let path = self.answer()?.text(0);
        let m = self.response(&path)?;
        match m.argument(0).and_then(|n| n.number()) {
            Some(0) => {}
            Some(1) => return Ok("no".into()),
            other => return Err(Error::other(format!("response {other:?}"))),
        }
        // Only once
        self.call(PORTAL, PATH, (SHORTCUTS, "BindShortcuts"), ("oa(sa{sv})sa{sv}", w))?;
        if self.answer().is_ok() {
            return Err(Error::other("they could be bound twice"));
        }
        let results = m.argument(1).ok_or_else(|| Error::other("no results"))?;
        let list = results.get("shortcuts").list().iter();
        let texts = list.map(|k| {
            let about = k.list().get(1).map(|a| a.get("trigger_description").text().to_string());
            format!("{}:{}", k.list().first().map_or("", |n| n.text()), about.unwrap_or_default())
        });
        Ok(texts.collect::<Vec<_>>().join(" "))
    }

    fn pressed(&mut self) -> Result<String> {
        let mut down = None;
        loop {
            let m = self.next()?;
            match &*m.member {
                "Activated" if m.kind == SIGNAL => down = Some(m.text(1)),
                "Deactivated" if m.kind == SIGNAL && down == Some(m.text(1)) => return Ok(m.text(1)),
                _ => {}
            }
        }
    }

    fn changed(&mut self) -> Result<String> {
        loop {
            let m = self.next()?;
            if m.kind == SIGNAL && m.member == "SettingChanged" {
                let key = m.text(1);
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
                REPLY => all.push(m.text(0)),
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
                "ActionInvoked" => chosen = Some(m.text(1)),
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
        let m = self.response(path)?;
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

    /// Ask them one after the other.
    fn questions(&mut self, all: &[String]) -> Result<()> {
        for (i, question) in all.iter().enumerate() {
            if question == "wait" {
                std::thread::sleep(std::time::Duration::from_secs(1));
                continue;
            }
            let (how, expected) = question.split_once('=').unwrap_or((question, ""));
            let service = how.strip_prefix("service:");
            if let Some(how) = how.strip_prefix("awake:") {
                match self.awake(how, &format!("question{i}")) {
                    Err(_) if expected == "no" => {}
                    Ok(()) if expected == "no" => return Err(Error::other(format!("question {i} was allowed"))),
                    other => other?,
                }
                continue;
            }
            if let Some(how) = how.strip_prefix("files:") {
                let got = self.files(how, &format!("question{i}"))?;
                if got != expected {
                    return Err(Error::other(format!("question {i} led to {got}, not {expected}")));
                }
                continue;
            }
            if how == "pressed" || how.starts_with("keys:") {
                let got = match how.strip_prefix("keys:") {
                    Some(all) => self.shortcuts(all, &format!("question{i}"))?,
                    None => self.pressed()?,
                };
                if got != expected {
                    return Err(Error::other(format!("question {i} led to {got}, not {expected}")));
                }
                continue;
            }
            if ["notify", "look", "changed"].contains(&how) || service.is_some() {
                let got = match how {
                    _ if service.is_some() => self.service(service.unwrap())?,
                    // The user may not allow it.
                    "notify" => self.notify().or_else(|e| if expected == "no" { Ok("no".into()) } else { Err(e) })?,
                    "look" => self.look()?,
                    _ => self.changed()?,
                };
                if got != expected {
                    return Err(Error::other(format!("question {i} led to {got}, not {expected}")));
                }
                continue;
            }
            let path = self.ask(how.ends_with("choose"), &format!("question{i}"))?;
            if how.starts_with("close") {
                self.call(PORTAL, &path, ("org.freedesktop.portal.Request", "Close"), ("", vec![]))?;
                self.answer()?;
                continue;
            }
            let got = self.result(&path)?;
            if got != expected {
                return Err(Error::other(format!("question {i} led to {got}, not {expected}")));
            }
        }
        Ok(())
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
    if args[1..].iter().all(|q| q == "wait" || q.starts_with("service:")) {
        return app.questions(&args[1..]);
    }
    let version = Writer::default().string("org.freedesktop.portal.Screenshot").string("version").done();
    app.call(PORTAL, PATH, ("org.freedesktop.DBus.Properties", "Get"), ("ss", version))?;
    if app.answer()?.argument(0).and_then(|v| v.number()) != Some(2) {
        return Err(Error::other("wrong version"));
    }
    app.questions(&args[1..])
}

fn main() -> Result<()> {
    until_session_ends(run())
}
