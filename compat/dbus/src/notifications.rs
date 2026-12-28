// SPDX-License-Identifier: MIT
//! Notifications of apps, shown by our shell.
use crate::broker::Broker;
use crate::wire::{Message, Writer};
use bwbus::{map, Bus, Call, Value};

pub const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

const INTROSPECTION: &str = r#"<node><interface name="org.freedesktop.Notifications">
<method name="Notify"><arg direction="in" name="app_name" type="s"/><arg direction="in" name="replaces_id" type="u"/>
<arg direction="in" name="app_icon" type="s"/><arg direction="in" name="summary" type="s"/>
<arg direction="in" name="body" type="s"/><arg direction="in" name="actions" type="as"/>
<arg direction="in" name="hints" type="a{sv}"/><arg direction="in" name="expire_timeout" type="i"/>
<arg direction="out" name="id" type="u"/></method>
<method name="CloseNotification"><arg direction="in" name="id" type="u"/></method>
<method name="GetCapabilities"><arg direction="out" type="as"/></method>
<method name="GetServerInformation"><arg direction="out" type="s"/><arg direction="out" type="s"/>
<arg direction="out" type="s"/><arg direction="out" type="s"/></method>
<signal name="ActionInvoked"><arg type="u"/><arg type="s"/></signal>
<signal name="NotificationClosed"><arg type="u"/><arg type="u"/></signal>
</interface></node>"#;

#[derive(Default)]
pub struct Notifications {
    last: u32,
}

bw_abi::keep!(struct Notifications { last });

/// Apps may send a little HTML, even though we say that we don't take it.
fn plain(text: &str) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(at) = rest.find(['<', '&']) {
        out += &rest[..at];
        rest = &rest[at..];
        let tag = rest.starts_with('<') && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/');
        let entities =
            [("&amp;", "&"), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&#39;", "'")];
        if let Some(end) = rest.find('>').filter(|_| tag) {
            rest = &rest[end + 1..];
        } else if let Some((name, c)) = entities.iter().find(|e| rest.starts_with(e.0)) {
            out += c;
            rest = &rest[name.len()..];
        } else {
            out += &rest[..1];
            rest = &rest[1..];
        }
    }
    out + rest
}

/// The parts of `Notify` that we use.
struct Request {
    id: u32,
    title: String,
    text: String,
    seconds: i64,
    /// Names and labels.
    actions: Vec<(String, String)>,
    /// The name of its `.desktop` file, which its windows usually have too.
    app: String,
}

fn read(m: &Message) -> Option<Request> {
    let mut r = m.arguments();
    let app = r.string().ok()?;
    let id = r.u32().ok()?;
    let _icon = r.string().ok()?;
    let title = [r.string().ok()?, app, "Notification"].into_iter().find(|t| !t.trim().is_empty())?;
    let text = plain(r.string().ok()?);
    let actions = m.argument(5)?;
    let actions = actions.list().chunks_exact(2).map(|a| (a[0].text().to_string(), a[1].text().to_string()));
    // Hints may hold a picture that is too large to read this way.
    let hints = m.argument(6);
    let entry = hints.as_ref().map_or("", |h| h.get("desktop-entry").text());
    let app = if entry.is_empty() { app } else { entry }.to_string();
    r.skip("as").ok()?;
    r.skip("a{sv}").ok()?;
    let seconds = match r.u32().ok()? as i32 {
        // Up to us.
        ..0 => 6,
        // Until it is clicked. We don't let them pile up forever.
        0 => 60,
        ms => (ms as i64 + 999) / 1000,
    };
    Some(Request { id, title: title.into(), text, seconds, actions: actions.take(4).collect(), app })
}

impl Notifications {
    pub fn call(&mut self, broker: &mut Broker, bus: &mut Bus, from: u32, m: &Message) -> std::io::Result<()> {
        let w = Writer::default;
        match (&*m.member, &*m.signature) {
            ("Notify", "susssasa{sv}i") => {
                let Some(request) = read(m) else {
                    broker.unknown_method(from, m);
                    return Ok(());
                };
                let id = match request.id {
                    0 => {
                        self.last = self.last.checked_add(1).unwrap_or(1);
                        self.last
                    }
                    old => old,
                };
                let cut = |t: &str, n: usize| Value::Str(t.chars().take(n).collect());
                // A name that is too long to come back whole is of no use.
                let good = request.actions.iter().filter(|a| a.0.len() <= 500);
                let actions = good.map(|(name, label)| map([("name", cut(name, 500)), ("label", cut(label, 100))]));
                let shown = map([
                    ("actions", Value::List(actions.collect())),
                    ("app", cut(&request.app, 200)),
                    ("id", (id as i64).into()),
                    // The shell cuts them anyway. Messages can't be of any length.
                    ("title", cut(&request.title, 500)),
                    ("text", cut(&request.text, 2000)),
                    ("seconds", request.seconds.into()),
                ]);
                match self.shell(bus, "notify", shown)? {
                    Ok(()) => broker.answer(from, m, "u", w().u32(id).done()),
                    Err(e) => broker.fail(from, m, &e),
                }
            }
            ("CloseNotification", "u") => {
                let id = m.arguments().u32().unwrap_or(0);
                match self.shell(bus, "close-notification", map([("id", (id as i64).into())]))? {
                    Ok(()) => {
                        broker.answer(from, m, "", vec![]);
                        // 3: closed by a call.
                        broker.emit(PATH, NAME, "NotificationClosed", "uu", w().u32(id).u32(3).done());
                    }
                    Err(e) => broker.fail(from, m, &e),
                }
            }
            ("GetCapabilities", "") => {
                broker.answer(from, m, "as", w().strings(["actions", "body"].into_iter()).done())
            }
            ("GetServerInformation", "") => {
                let version = env!("CARGO_PKG_VERSION");
                let body = w().string("BlackWind").string("BlackWind").string(version).string("1.2").done();
                broker.answer(from, m, "ssss", body);
            }
            ("Introspect", "") => broker.answer(from, m, "s", w().string(INTROSPECTION).done()),
            ("Ping", "") => broker.answer(from, m, "", vec![]),
            _ => broker.unknown_method(from, m),
        }
        Ok(())
    }

    /// The shell says what became of one.
    pub fn told(&mut self, broker: &mut Broker, call: &Call) {
        if (&*call.from, &*call.member) != ("shell", "notification-done") {
            return;
        }
        let text = |name| call.body.get(name).and_then(Value::str).unwrap_or_default();
        let id = call.body.get("id").and_then(Value::int).unwrap_or(0) as u32;
        let w = || Writer::default().u32(id);
        if text("how") == "chosen" {
            broker.emit(PATH, NAME, "ActionInvoked", "us", w().string(text("action")).done());
        }
        let why = if text("how") == "expired" { 1 } else { 2 };
        broker.emit(PATH, NAME, "NotificationClosed", "uu", w().u32(why).done());
    }

    /// The inner error is a refusal. The shell may be restarting, for example.
    fn shell(&self, bus: &mut Bus, member: &str, body: Value) -> std::io::Result<Result<(), String>> {
        match bus.call("shell", member, body, &[]) {
            Ok(_) => Ok(Ok(())),
            Err(e) if e.kind() == std::io::ErrorKind::Other => Ok(Err(e.to_string())),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn markup() {
        let cases = [
            ("<b>a</b> &lt;b&gt; &amp;amp; <img src=\"x\"/>é", "a <b> &amp; é"),
            ("1 < 2 & 3 > 2", "1 < 2 & 3 > 2"),
            ("<b", "<b"),
            ("&<", "&<"),
        ];
        for (from, to) in cases {
            assert_eq!(super::plain(from), to);
        }
    }
}
