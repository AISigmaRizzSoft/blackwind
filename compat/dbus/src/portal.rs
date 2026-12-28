// SPDX-License-Identifier: MIT
//! What apps can only have if the user agrees (`org.freedesktop.portal`). So far
//! that is a picture of the screen. The shell asks the user, takes it, and tells us
//! where the file is.
//!
//! An app gets the path of an object at once, and later a signal from there with the
//! answer.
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
bw_abi::keep!(struct Portal { requests, last });

#[derive(Default)]
pub struct Portal {
    /// By the numbers that the shell knows them by.
    requests: BTreeMap<i64, Request>,
    last: i64,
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

/// The selected accent, as the sRGB triple required by the Settings portal.
fn accent_rgb(accent: &str) -> (f64, f64, f64) {
    let hex = bw_app::settings::ACCENTS.iter().find(|(name, _)| *name == accent).map_or_else(
        || bw_app::settings::custom_accent(accent).unwrap_or_else(|| bw_app::settings::ACCENTS[0].1.into()),
        |(_, color)| (*color).into(),
    );
    let byte = |at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap_or(0) as f64 / 255.0;
    (byte(1), byte(3), byte(5))
}

fn write_accent(w: Writer, color: (f64, f64, f64)) -> Writer {
    w.structure().f64(color.0).f64(color.1).f64(color.2)
}

fn includes_namespace(requested: &[String], namespace: &str) -> bool {
    requested.is_empty()
        || requested.iter().any(|name| {
            name.strip_suffix(".*").map_or(name == namespace, |prefix| {
                namespace == prefix || namespace.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('.'))
            })
        })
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
            ("ReadOne", "ss") if m.interface == SETTINGS => {
                let namespace = text(0);
                let key = text(1);
                if namespace == "org.freedesktop.appearance" && ["color-scheme", "accent-color"].contains(&key) {
                    let settings = bw_app::Settings::load();
                    let value = if key == "color-scheme" {
                        w().signature("u").u32(if settings.dark { 1 } else { 2 })
                    } else {
                        write_accent(w().signature("(ddd)"), accent_rgb(&settings.accent))
                    };
                    broker.answer(from, m, "v", value.done());
                } else {
                    broker.fail(from, m, "There is no such setting");
                }
            }
            ("Read", "ss") if m.interface == SETTINGS => {
                let texts = m.texts();
                let namespace = texts.first().copied().flatten().unwrap_or_default();
                let key = texts.get(1).copied().flatten().unwrap_or_default();
                if namespace == "org.freedesktop.appearance" && ["color-scheme", "accent-color"].contains(&key) {
                    let settings = bw_app::Settings::load();
                    let value = if key == "color-scheme" {
                        w().signature("v").signature("u").u32(if settings.dark { 1 } else { 2 })
                    } else {
                        write_accent(w().signature("v").signature("(ddd)"), accent_rgb(&settings.accent))
                    };
                    broker.answer(from, m, "v", value.done());
                } else {
                    broker.fail(from, m, "There is no such setting");
                }
            }
            ("ReadAll", "as") if m.interface == SETTINGS => {
                let namespaces = m
                    .argument(0)
                    .map(|a| a.list().iter().map(|n| n.text().to_owned()).collect::<Vec<_>>())
                    .unwrap_or_default();
                let selected = includes_namespace(&namespaces, "org.freedesktop.appearance");
                let settings = bw_app::Settings::load();
                let body = w()
                    .array('{', |w| {
                        if selected {
                            w.structure().string("org.freedesktop.appearance").array('{', |w| {
                                let w = w.entry("color-scheme", "u").u32(if settings.dark { 1 } else { 2 });
                                write_accent(w.entry("accent-color", "(ddd)"), accent_rgb(&settings.accent))
                            })
                        } else {
                            w
                        }
                    })
                    .done();
                broker.answer(from, m, "a{sa{sv}}", body);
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
                let all: Vec<i64> = self.requests.keys().copied().collect();
                all.into_iter().for_each(|id| self.respond(broker, id, None));
            }
            (SHELL, "screenshot-done") => {
                let id = call.body.get("id").and_then(Value::int).unwrap_or(0);
                let path = call.body.get("path").and_then(Value::str).filter(|p| !p.is_empty());
                self.respond(broker, id, path);
            }
            _ => {}
        }
    }

    /// Nobody waits for the questions of apps that have left.
    pub fn follow(&mut self, broker: &Broker, bus: &mut Bus) -> Result<()> {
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

    #[test]
    fn read_all_namespace_filter() {
        let appearance = "org.freedesktop.appearance";
        assert!(includes_namespace(&[], appearance));
        assert!(includes_namespace(&[appearance.into()], appearance));
        assert!(includes_namespace(&["org.freedesktop.appearance.*".into()], appearance));
        assert!(includes_namespace(&["org.freedesktop.*".into()], appearance));
        assert!(!includes_namespace(&["org.freedesktop.portal.*".into()], appearance));
    }
}
