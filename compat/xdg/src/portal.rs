// SPDX-License-Identifier: MIT
//! What apps can only have if the user agrees (`org.freedesktop.portal`): a picture
//! of the screen, for which the shell asks, and files, for which `bw-files` does, see
//! [`files`]. Apps can also read how they should look, see [`appearance`],
//! keep the screen from locking, see [`awake`], and have shortcuts, see [`hotkeys`].
//!
//! An app gets the path of an object at once, and later a signal from there with the
//! answer.
use crate::appearance::{self, Look};
use crate::apps::Apps;
use crate::awake::{self, Awake};
use crate::files::{self, Files};
use crate::hotkeys::{self, Hotkeys};
use bwbus::{map, Bus, Call, Permits, Value, SYSTEMB};
use dbus_messages::{Any, Message, Writer};
use std::collections::BTreeMap;
use std::io::{ErrorKind, Result};

pub const NAME: &str = "org.freedesktop.portal.Desktop";
pub const PATH: &str = "/org/freedesktop/portal/desktop";
const SCREENSHOT: &str = "org.freedesktop.portal.Screenshot";
const SETTINGS: &str = "org.freedesktop.portal.Settings";
pub const REQUEST: &str = "org.freedesktop.portal.Request";
const SHELL: &str = "shell";
const MAX_REQUESTS: usize = 32;

const INTROSPECTION: &str = r#"<node><interface name="org.freedesktop.portal.Screenshot">
<method name="Screenshot"><arg direction="in" name="parent_window" type="s"/>
<arg direction="in" name="options" type="a{sv}"/><arg direction="out" name="handle" type="o"/></method>
<property name="version" type="u" access="read"/>
</interface><interface name="org.freedesktop.DBus.Properties">
<method name="Get"><arg direction="in" type="s"/><arg direction="in" type="s"/><arg direction="out" type="v"/></method>
<method name="GetAll"><arg direction="in" type="s"/><arg direction="out" type="a{sv}"/></method>
</interface><interface name="org.freedesktop.portal.Settings">
<method name="Read"><arg direction="in" type="s"/><arg direction="in" type="s"/><arg direction="out" type="v"/></method>
<method name="ReadOne"><arg direction="in" type="s"/><arg direction="in" type="s"/><arg direction="out" type="v"/></method>
<method name="ReadAll"><arg direction="in" type="as"/><arg direction="out" type="a{sa{sv}}"/></method>
<property name="version" type="u" access="read"/>
<signal name="SettingChanged"><arg type="s"/><arg type="s"/><arg type="v"/></signal>
</interface><interface name="org.freedesktop.portal.FileChooser">
<method name="OpenFile"><arg direction="in" name="parent_window" type="s"/><arg direction="in" name="title" type="s"/>
<arg direction="in" name="options" type="a{sv}"/><arg direction="out" name="handle" type="o"/></method>
<method name="SaveFile"><arg direction="in" name="parent_window" type="s"/><arg direction="in" name="title" type="s"/>
<arg direction="in" name="options" type="a{sv}"/><arg direction="out" name="handle" type="o"/></method>
<method name="SaveFiles"><arg direction="in" name="parent_window" type="s"/><arg direction="in" name="title" type="s"/>
<arg direction="in" name="options" type="a{sv}"/><arg direction="out" name="handle" type="o"/></method>
<property name="version" type="u" access="read"/>
</interface><interface name="org.freedesktop.portal.Inhibit">
<method name="Inhibit"><arg direction="in" name="window" type="s"/><arg direction="in" name="flags" type="u"/>
<arg direction="in" name="options" type="a{sv}"/><arg direction="out" name="handle" type="o"/></method>
<property name="version" type="u" access="read"/>
</interface><interface name="org.freedesktop.portal.GlobalShortcuts">
<method name="CreateSession"><arg direction="in" name="options" type="a{sv}"/>
<arg direction="out" name="handle" type="o"/></method>
<method name="BindShortcuts"><arg direction="in" name="session_handle" type="o"/>
<arg direction="in" name="shortcuts" type="a(sa{sv})"/><arg direction="in" name="parent_window" type="s"/>
<arg direction="in" name="options" type="a{sv}"/><arg direction="out" name="request_handle" type="o"/></method>
<method name="ListShortcuts"><arg direction="in" name="session_handle" type="o"/>
<arg direction="in" name="options" type="a{sv}"/><arg direction="out" name="request_handle" type="o"/></method>
<signal name="Activated"><arg type="o"/><arg type="s"/><arg type="t"/><arg type="a{sv}"/></signal>
<signal name="Deactivated"><arg type="o"/><arg type="s"/><arg type="t"/><arg type="a{sv}"/></signal>
<property name="version" type="u" access="read"/>
</interface></node>"#;
const REQUEST_INTROSPECTION: &str = r#"<node><interface name="org.freedesktop.portal.Request">
<method name="Close"/><signal name="Response"><arg type="u"/><arg type="a{sv}"/></signal>
</interface></node>"#;

struct Request {
    app: u32,
    path: String,
    /// If it is about files
    files: Option<Files>,
}

bw_abi::keep!(struct Request { app, path, files = None });
bw_abi::keep!(struct Portal { requests, last, look, listens, hotkeys = Hotkeys::default() });

#[derive(Default)]
pub struct Portal {
    /// By the numbers that the shell knows them by.
    requests: BTreeMap<i64, Request>,
    last: i64,
    /// What apps know.
    look: Option<Look>,
    /// The shell says when it may be different.
    listens: bool,
    hotkeys: Hotkeys,
}

pub fn is_ours(path: &str) -> bool {
    path.strip_prefix(PATH).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The versions of what we have.
fn version(interface: &str) -> Option<u32> {
    match interface {
        SCREENSHOT | SETTINGS => Some(2),
        files::INTERFACE => Some(4),
        // Later ones also tell apps about the session.
        awake::PORTAL | hotkeys::INTERFACE | hotkeys::SESSION => Some(1),
        _ => None,
    }
}

/// A path as the address of a file.
pub fn address(path: &str) -> String {
    let one = |b: u8| match b {
        b'/' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
        b if b.is_ascii_alphanumeric() => (b as char).to_string(),
        b => format!("%{b:02X}"),
    };
    "file://".to_string() + &path.bytes().map(one).collect::<String>()
}

/// The user should know this app again. What it says about itself isn't asked.
fn name_of(bus: &mut Bus, process: u32) -> Result<String> {
    let name = match bus.call(SYSTEMB, "who-is", map([("process", i64::from(process).into())]), &[]) {
        Ok((v, _)) => v.get("name").and_then(Value::str).map(String::from),
        Err(e) if e.kind() == ErrorKind::Other => None,
        Err(e) => return Err(e),
    };
    Ok(name.filter(|n| !n.is_empty()).unwrap_or("an app".into()))
}

impl Portal {
    pub fn call(&mut self, apps: &mut Apps, bus: &mut Bus, awake: &mut Awake, from: u32, m: &Message) -> Result<()> {
        let w = Writer::default;
        let texts = m.texts();
        let text = |i: usize| texts.get(i).and_then(|t| t.as_deref()).unwrap_or_default();
        if self.hotkeys.is_session(from, &m.path) {
            return self.hotkeys.call_session(apps, bus, from, m);
        }
        if m.path != PATH {
            let of = |(_, r): &(&i64, &Request)| r.app == from && r.path == m.path;
            let id = self.requests.iter().find(of).map(|(id, _)| *id);
            match (&*m.interface, &*m.member) {
                (REQUEST | "", "Close") if id.is_some() => {
                    apps.answer(from, m, "", vec![]);
                    self.forget(bus, id.unwrap())?;
                }
                (REQUEST | "", "Close") if awake.close(from, &m.path) => apps.answer(from, m, "", vec![]),
                (REQUEST | "", "Close") if self.hotkeys.close_request(from, &m.path) => {
                    apps.answer(from, m, "", vec![])
                }
                (_, "Introspect") => apps.answer(from, m, "s", w().string(REQUEST_INTROSPECTION).done()),
                _ => apps.unknown_method(from, m),
            }
            return Ok(());
        }
        match (&*m.member, &*m.signature) {
            ("ReadOne" | "Read", "ss") if m.interface == SETTINGS => {
                let look = self.look.get_or_insert_with(Look::load);
                match look.get(text(1)).filter(|_| text(0) == appearance::NAMESPACE) {
                    Some(s) => {
                        // The older one has it in one more wrapping.
                        let w = if m.member == "Read" { w().signature("v") } else { w() };
                        apps.answer(from, m, "v", s.write(w.signature(s.kind())).done());
                    }
                    None => apps.fail(from, m, "There is no such setting"),
                }
            }
            ("ReadAll", "as") if m.interface == SETTINGS => {
                let look = self.look.get_or_insert_with(Look::load);
                let names = m.argument(0).map(|a| a.list().iter().map(|n| n.text().to_owned()).collect::<Vec<_>>());
                let all = |w: Writer| look.all().iter().fold(w, |w, (key, s)| s.write(w.entry(key, s.kind())));
                let body = w().array('{', |w| match appearance::is_wanted(&names.unwrap_or_default()) {
                    true => w.structure().string(appearance::NAMESPACE).array('{', all),
                    false => w,
                });
                apps.answer(from, m, "a{sa{sv}}", body.done());
            }
            ("Screenshot", "sa{sv}") if [SCREENSHOT, ""].contains(&&*m.interface) => {
                self.screenshot(apps, bus, from, m)?
            }
            ("OpenFile" | "SaveFile" | "SaveFiles", "ssa{sv}") if [files::INTERFACE, ""].contains(&&*m.interface) => {
                self.choose_files(apps, bus, from, m)?
            }
            ("Inhibit", "sua{sv}") if [awake::PORTAL, ""].contains(&&*m.interface) => {
                let path = self.path_for(from, &m.argument(2).unwrap_or(Any::Other));
                if awake.has(&path) || self.requests.values().any(|r| r.path == path) {
                    apps.fail(from, m, "This handle_token is in use");
                } else if let Err(e) = awake.request(bus, from, &path, m)? {
                    apps.fail(from, m, e);
                } else {
                    apps.answer(from, m, "o", w().string(&path).done());
                    // It has begun, and lasts until the app closes this.
                    apps.emit_to(from, &path, (REQUEST, "Response"), "ua{sv}", w().u32(0).array('{', |w| w).done());
                }
            }
            ("CreateSession", "a{sv}") | ("BindShortcuts", "oa(sa{sv})sa{sv}") | ("ListShortcuts", "oa{sv}")
                if [hotkeys::INTERFACE, ""].contains(&&*m.interface) =>
            {
                let options = m.argument(match &*m.member {
                    "CreateSession" => 0,
                    "BindShortcuts" => 3,
                    _ => 1,
                });
                let request = self.path_for(from, &options.unwrap_or(Any::Other));
                self.hotkeys.call(apps, bus, from, m, &request)?;
            }
            // Apps look for other portals like this, and do without if there is an error.
            ("Get", "ss") => match version(text(0)).filter(|_| text(1) == "version") {
                Some(v) => apps.answer(from, m, "v", w().signature("u").u32(v).done()),
                None => apps.fail(from, m, "There is no such property"),
            },
            ("GetAll", "s") => match version(text(0)) {
                Some(v) => apps.answer(from, m, "a{sv}", w().array('{', |w| w.entry("version", "u").u32(v)).done()),
                None => apps.fail(from, m, "There is no such interface"),
            },
            ("Introspect", "") => apps.answer(from, m, "s", w().string(INTROSPECTION).done()),
            ("Ping", "") => apps.answer(from, m, "", vec![]),
            _ => apps.unknown_method(from, m),
        }
        Ok(())
    }

    /// Where the answer to a new request will come from.
    fn path_for(&mut self, from: u32, options: &Any) -> String {
        self.last += 1;
        let good =
            |t: &&str| !t.is_empty() && t.len() < 200 && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        // The app chooses the end, so that it can listen before it asks.
        let token = Some(options.get("handle_token").text()).filter(good).map(String::from);
        let token = token.unwrap_or_else(|| format!("blackwind{}", self.last));
        format!("{PATH}/request/1_{from}/{token}")
    }

    /// Tell the app where the answer will come from. Returns our number for that, unless something is wrong.
    fn begin(&mut self, apps: &mut Apps, from: u32, m: &Message, options: &Any, files: Option<Files>) -> Option<i64> {
        if self.requests.len() >= MAX_REQUESTS {
            apps.fail(from, m, "There are too many requests");
            return None;
        }
        let path = self.path_for(from, options);
        if self.requests.values().any(|r| r.path == path) {
            apps.fail(from, m, "This handle_token is in use");
            return None;
        }
        apps.answer(from, m, "o", Writer::default().string(&path).done());
        self.requests.insert(self.last, Request { app: from, path, files });
        Some(self.last)
    }

    /// Have a program ask the user.
    fn ask(&mut self, apps: &mut Apps, bus: &mut Bus, id: i64, program: &str, member: &str, body: Value) -> Result<()> {
        let watch = map([("program", program.into())]);
        let asked = bus.call(SYSTEMB, "tell-when-gone", watch, &[]).and_then(|_| bus.call(program, member, body, &[]));
        match asked {
            Ok(_) => Ok(()),
            // The other one is for a question that is too long.
            Err(e) if [ErrorKind::Other, ErrorKind::InvalidInput].contains(&e.kind()) => {
                eprintln!("xdg: can't {member}: {e}");
                self.refuse(apps, id);
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    fn screenshot(&mut self, apps: &mut Apps, bus: &mut Bus, from: u32, m: &Message) -> Result<()> {
        let options = m.argument(1).unwrap_or(Any::Other);
        let Some(id) = self.begin(apps, from, m, &options, None) else { return Ok(()) };
        let choose = options.get("interactive").number() == Some(1);
        // The shell finds out who that is, and what the user has decided about it.
        let process = i64::from(apps.process(from)?);
        let body = map([("id", id.into()), ("process", process.into()), ("choose", choose.into())]);
        self.ask(apps, bus, id, SHELL, "screenshot", body)
    }

    fn choose_files(&mut self, apps: &mut Apps, bus: &mut Bus, from: u32, m: &Message) -> Result<()> {
        let options = m.argument(2).unwrap_or(Any::Other);
        let files = Files::read(&m.member, &options);
        let app = name_of(bus, apps.process(from)?)?;
        let mut body = files.question(&m.text(1), &app, &options);
        let Some(id) = self.begin(apps, from, m, &options, Some(files)) else { return Ok(()) };
        if let Value::Map(b) = &mut body {
            b.insert("id".into(), id.into());
        }
        self.ask(apps, bus, id, files::PROGRAM, "choose-files", body)
    }

    fn forget(&mut self, bus: &mut Bus, id: i64) -> Result<()> {
        let body = map([("id", id.into())]);
        match self.requests.remove(&id) {
            Some(Request { files: Some(_), .. }) => bus.post(files::PROGRAM, "forget-files", body),
            _ => bus.post(SHELL, "forget-screenshot", body),
        }
    }

    /// The user said no, or can't be asked.
    fn refuse(&mut self, apps: &mut Apps, id: i64) {
        match self.requests.get_mut(&id).and_then(|r| r.files.as_mut()) {
            Some(files) => {
                // It may have begun to answer.
                *files = Files::default();
                self.respond_files(apps, id, &map([]));
            }
            None => self.respond(apps, id, None),
        }
    }

    fn respond_files(&mut self, apps: &mut Apps, id: i64, answer: &Value) {
        let Some(r) = self.requests.remove(&id) else { return };
        if let Some(files) = &r.files {
            apps.emit_to(r.app, &r.path, (REQUEST, "Response"), "ua{sv}", files.response(answer));
        }
    }

    fn respond(&mut self, apps: &mut Apps, id: i64, path: Option<&str>) {
        let Some(r) = self.requests.remove(&id) else { return };
        // 1: the user said no.
        let w = Writer::default().u32(path.is_none() as u32);
        let results = |w: Writer| path.into_iter().fold(w, |w, p| w.entry("uri", "s").string(&address(p)));
        apps.emit_to(r.app, &r.path, (REQUEST, "Response"), "ua{sv}", w.array('{', results).done());
    }

    /// Something from systemb's bus.
    pub fn told(&mut self, apps: &mut Apps, call: &Call) {
        self.hotkeys.told(apps, call);
        match (&*call.from, &*call.member) {
            // It has forgotten what it was asked.
            (SYSTEMB, "gone") => {
                let is_files = call.body.get("program").and_then(Value::str) == Some(files::PROGRAM);
                self.listens &= is_files;
                let lost = self.requests.iter().filter(|(_, r)| r.files.is_some() == is_files);
                let lost: Vec<i64> = lost.map(|(id, _)| *id).collect();
                lost.into_iter().for_each(|id| self.refuse(apps, id));
            }
            (files::PROGRAM, "files-chosen") => {
                let id = call.body.get("id").and_then(Value::int).unwrap_or(0);
                let files = self.requests.get_mut(&id).and_then(|r| r.files.as_mut());
                if files.is_some_and(|f| f.hear(&call.body)) {
                    self.respond_files(apps, id, &call.body);
                }
            }
            (SHELL, "screenshot-done") => {
                let id = call.body.get("id").and_then(Value::int).unwrap_or(0);
                let path = call.body.get("path").and_then(Value::str).filter(|p| !p.is_empty());
                self.respond(apps, id, path);
            }
            (SHELL, "settings-changed") => self.look_again(apps),
            _ => {}
        }
    }

    fn look_again(&mut self, apps: &mut Apps) {
        let new = Look::load();
        let Some(old) = self.look.replace(new.clone()) else { return };
        for (key, s) in new.changes(&old) {
            let w = Writer::default().string(appearance::NAMESPACE).string(key).signature(s.kind());
            apps.emit(PATH, SETTINGS, "SettingChanged", "ssv", s.write(w).done());
        }
    }

    /// Whether to try again in a while. Apps may have read it before this program crashed, so it always listens.
    pub fn waits(&self) -> bool {
        !self.listens
    }

    /// Hear of changes from the shell, again if it was restarted.
    fn listen(&mut self, apps: &mut Apps, bus: &mut Bus) -> Result<()> {
        let watch = map([("program", SHELL.into())]);
        let asked = bus
            .call(SHELL, "tell-settings", map([]), &[])
            .and_then(|_| bus.call(SYSTEMB, "tell-when-gone", watch, &[]));
        match asked {
            Ok(_) => {
                self.listens = true;
                // It may have happened meanwhile.
                self.look_again(apps);
                Ok(())
            }
            Err(e) if e.kind() == ErrorKind::Other => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Nobody waits for the questions of apps that have left.
    pub fn follow(&mut self, apps: &mut Apps, bus: &mut Bus, permits: &mut Permits) -> Result<()> {
        self.hotkeys.follow(apps, bus, permits)?;
        if self.waits() {
            self.listen(apps, bus)?;
        }
        let gone = |(id, r): (&i64, &Request)| (!apps.is_here(r.app)).then_some(*id);
        let gone: Vec<i64> = self.requests.iter().filter_map(gone).collect();
        gone.into_iter().try_for_each(|id| self.forget(bus, id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(address("/run/a b/é%.png"), "file:///run/a%20b/%C3%A9%25.png");
        assert!(is_ours(PATH) && is_ours(&format!("{PATH}/request/1_2/a")) && !is_ours(&format!("{PATH}s")));
    }
}
