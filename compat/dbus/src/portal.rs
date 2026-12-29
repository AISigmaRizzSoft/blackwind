// SPDX-License-Identifier: MIT
//! What apps can only have if the user agrees (`org.freedesktop.portal`). So far
//! that is a picture of the screen. The shell asks the user, takes it, and tells us
//! where the file is. Apps can also read how they should look, see [`appearance`].
//!
//! An app gets the path of an object at once, and later a signal from there with the
//! answer.
use crate::appearance::{self, Look};
use crate::broker::Broker;
use crate::wire::{Message, Writer};
use bwbus::{map, Bus, Call, Value, SYSTEMB};
use std::collections::BTreeMap;
use std::io::{ErrorKind, Result};

pub const NAME: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SCREENSHOT: &str = "org.freedesktop.portal.Screenshot";
const SETTINGS: &str = "org.freedesktop.portal.Settings";
const REQUEST: &str = "org.freedesktop.portal.Request";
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
</interface></node>"#;
const REQUEST_INTROSPECTION: &str = r#"<node><interface name="org.freedesktop.portal.Request">
<method name="Close"/><signal name="Response"><arg type="u"/><arg type="a{sv}"/></signal>
</interface></node>"#;

struct Request {
    app: u32,
    path: String,
}

bw_abi::keep!(struct Request { app, path });
// An older version doesn't know whether apps have read it.
bw_abi::keep!(struct Portal { requests, last, look = None, is_read = true, listens = false });

#[derive(Default)]
pub struct Portal {
    /// By the numbers that the shell knows them by.
    requests: BTreeMap<i64, Request>,
    last: i64,
    /// What apps know.
    look: Option<Look>,
    /// Whether any app has asked for that.
    is_read: bool,
    /// The shell says when it may be different.
    listens: bool,
}

pub fn is_ours(path: &str) -> bool {
    path.strip_prefix(PATH).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// A path as the address of a file.
fn address(path: &str) -> String {
    let one = |b: u8| match b {
        b'/' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
        b if b.is_ascii_alphanumeric() => (b as char).to_string(),
        b => format!("%{b:02X}"),
    };
    "file://".to_string() + &path.bytes().map(one).collect::<String>()
}

/// The user should know this program again. What it says about itself isn't asked.
fn name_of(process: u32) -> String {
    let file = std::fs::read_link(format!("/proc/{process}/exe")).ok();
    let name = file.as_ref().and_then(|f| f.file_name()?.to_str());
    // After an update, the file that runs is gone.
    name.map_or("an app", |n| n.strip_suffix(" (deleted)").unwrap_or(n)).into()
}

impl Portal {
    pub fn call(&mut self, broker: &mut Broker, bus: &mut Bus, from: u32, m: &Message) -> Result<()> {
        let w = Writer::default;
        let texts = m.texts();
        let text = |i: usize| texts.get(i).copied().flatten().unwrap_or_default();
        if m.path != PATH {
            let of = |(_, r): &(&i64, &Request)| r.app == from && r.path == m.path;
            let id = self.requests.iter().find(of).map(|(id, _)| *id);
            match (&*m.interface, &*m.member) {
                (REQUEST | "", "Close") if id.is_some() => {
                    broker.answer(from, m, "", vec![]);
                    self.forget(bus, id.unwrap())?;
                }
                (_, "Introspect") => broker.answer(from, m, "s", w().string(REQUEST_INTROSPECTION).done()),
                _ => broker.unknown_method(from, m),
            }
            return Ok(());
        }
        match (&*m.member, &*m.signature) {
            ("Get", "ss") if text(0) == SETTINGS && text(1) == "version" => {
                broker.answer(from, m, "v", w().signature("u").u32(2).done());
            }
            ("GetAll", "s") if text(0) == SETTINGS => {
                broker.answer(from, m, "a{sv}", w().array('{', |w| w.entry("version", "u").u32(2)).done());
            }
            ("ReadOne" | "Read", "ss") if m.interface == SETTINGS => {
                self.is_read = true;
                let look = self.look.get_or_insert_with(Look::load);
                match look.get(text(1)).filter(|_| text(0) == appearance::NAMESPACE) {
                    Some(s) => {
                        // The older one has it in one more wrapping.
                        let w = if m.member == "Read" { w().signature("v") } else { w() };
                        broker.answer(from, m, "v", s.write(w.signature(s.kind())).done());
                    }
                    None => broker.fail(from, m, "There is no such setting"),
                }
            }
            ("ReadAll", "as") if m.interface == SETTINGS => {
                self.is_read = true;
                let look = self.look.get_or_insert_with(Look::load);
                let names = m.argument(0).map(|a| a.list().iter().map(|n| n.text().to_owned()).collect::<Vec<_>>());
                let all = |w: Writer| look.all().iter().fold(w, |w, (key, s)| s.write(w.entry(key, s.kind())));
                let body = w().array('{', |w| match appearance::is_wanted(&names.unwrap_or_default()) {
                    true => w.structure().string(appearance::NAMESPACE).array('{', all),
                    false => w,
                });
                broker.answer(from, m, "a{sa{sv}}", body.done());
            }
            ("Screenshot", "sa{sv}") if [SCREENSHOT, ""].contains(&&*m.interface) => {
                self.screenshot(broker, bus, from, m)?
            }
            ("Get", "ss") if (text(0), text(1)) == (SCREENSHOT, "version") => {
                broker.answer(from, m, "v", w().signature("u").u32(2).done());
            }
            // Apps look for other portals like this, and do without if there is an error.
            ("Get", "ss") => broker.fail(from, m, "There is no such property"),
            ("GetAll", "s") if text(0) == SCREENSHOT => {
                broker.answer(from, m, "a{sv}", w().array('{', |w| w.entry("version", "u").u32(2)).done());
            }
            ("GetAll", "s") => broker.fail(from, m, "There is no such interface"),
            ("Introspect", "") => broker.answer(from, m, "s", w().string(INTROSPECTION).done()),
            ("Ping", "") => broker.answer(from, m, "", vec![]),
            _ => broker.unknown_method(from, m),
        }
        Ok(())
    }

    fn screenshot(&mut self, broker: &mut Broker, bus: &mut Bus, from: u32, m: &Message) -> Result<()> {
        if self.requests.len() >= MAX_REQUESTS {
            broker.fail(from, m, "There are too many requests");
            return Ok(());
        }
        let options = m.argument(1);
        let option = |name: &str| options.as_ref().map(|o| o.get(name));
        self.last += 1;
        let good =
            |t: &&str| !t.is_empty() && t.len() < 200 && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        // The app chooses the end, so that it can listen before it asks.
        let token = option("handle_token").map(|t| t.text().to_string()).filter(|t| good(&&**t));
        let token = token.unwrap_or(format!("blackwind{}", self.last));
        let path = format!("{PATH}/request/1_{from}/{token}");
        if self.requests.values().any(|r| r.path == path) {
            broker.fail(from, m, "This handle_token is in use");
            return Ok(());
        }
        broker.answer(from, m, "o", Writer::default().string(&path).done());
        self.requests.insert(self.last, Request { app: from, path });
        let choose = option("interactive").and_then(|i| i.number()) == Some(1);
        let app = name_of(broker.process(from));
        let body = map([("id", self.last.into()), ("app", app.as_str().into()), ("choose", choose.into())]);
        let watch = map([("program", SHELL.into())]);
        let asked =
            bus.call(SYSTEMB, "tell-when-gone", watch, &[]).and_then(|_| bus.call(SHELL, "screenshot", body, &[]));
        match asked {
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::Other => {
                eprintln!("dbus: no screenshot for {app}: {e}");
                self.respond(broker, self.last, None);
            }
            Err(e) => return Err(e),
        }
        Ok(())
    }

    fn forget(&mut self, bus: &mut Bus, id: i64) -> Result<()> {
        self.requests.remove(&id);
        bus.post(SHELL, "forget-screenshot", map([("id", id.into())]))
    }

    fn respond(&mut self, broker: &mut Broker, id: i64, path: Option<&str>) {
        let Some(r) = self.requests.remove(&id) else { return };
        // 1: the user said no.
        let w = Writer::default().u32(path.is_none() as u32);
        let results = |w: Writer| path.into_iter().fold(w, |w, p| w.entry("uri", "s").string(&address(p)));
        broker.emit_to(r.app, &r.path, (REQUEST, "Response"), "ua{sv}", w.array('{', results).done());
    }

    /// Something from systemb's bus.
    pub fn told(&mut self, broker: &mut Broker, call: &Call) {
        match (&*call.from, &*call.member) {
            // It has forgotten what it was asked.
            (SYSTEMB, "gone") => {
                self.listens = false;
                let all: Vec<i64> = self.requests.keys().copied().collect();
                all.into_iter().for_each(|id| self.respond(broker, id, None));
            }
            (SHELL, "screenshot-done") => {
                let id = call.body.get("id").and_then(Value::int).unwrap_or(0);
                let path = call.body.get("path").and_then(Value::str).filter(|p| !p.is_empty());
                self.respond(broker, id, path);
            }
            (SHELL, "settings-changed") => self.look_again(broker),
            _ => {}
        }
    }

    fn look_again(&mut self, broker: &mut Broker) {
        let new = Look::load();
        let Some(old) = self.look.replace(new.clone()) else { return };
        for (key, s) in new.changes(&old) {
            let w = Writer::default().string(appearance::NAMESPACE).string(key).signature(s.kind());
            broker.emit(PATH, SETTINGS, "SettingChanged", "ssv", s.write(w).done());
        }
    }

    /// Whether to try again in a while.
    pub fn waits(&self) -> bool {
        self.is_read && !self.listens
    }

    /// Hear of changes from the shell, again if it was restarted.
    fn listen(&mut self, broker: &mut Broker, bus: &mut Bus) -> Result<()> {
        let watch = map([("program", SHELL.into())]);
        let asked = bus
            .call(SHELL, "tell-settings", map([]), &[])
            .and_then(|_| bus.call(SYSTEMB, "tell-when-gone", watch, &[]));
        match asked {
            Ok(_) => {
                self.listens = true;
                // It may have happened meanwhile.
                self.look_again(broker);
                Ok(())
            }
            Err(e) if e.kind() == ErrorKind::Other => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Nobody waits for the questions of apps that have left.
    pub fn follow(&mut self, broker: &mut Broker, bus: &mut Bus) -> Result<()> {
        if self.waits() {
            self.listen(broker, bus)?;
        }
        let gone = |(id, r): (&i64, &Request)| (!broker.is_here(r.app)).then_some(*id);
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
