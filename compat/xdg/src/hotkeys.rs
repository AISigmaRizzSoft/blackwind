// SPDX-License-Identifier: MIT
//! Shortcuts that apps have everywhere: the portal `org.freedesktop.portal.GlobalShortcuts`. Apps begin a session, and say
//! once what they want to do in it. The user has to allow it, and can choose other keys in the settings.
use crate::apps::Apps;
use crate::portal::{PATH, REQUEST};
use bw_app::keyboard::Keyboard;
use bwbus::shortcuts::{self, code_of, Chord, Wanted, ALT, CTRL, SHIFT, SUPER};
use bwbus::{Bus, Call, May, Permits, Value};
use dbus_messages::{Any, Message, Writer};
use std::io::Result;

pub const INTERFACE: &str = "org.freedesktop.portal.GlobalShortcuts";
pub const SESSION: &str = "org.freedesktop.portal.Session";
/// For one app, and all together
const MOST_EACH: usize = 16;
const MOST: usize = 200;
const MOST_SHORTCUTS: usize = 200;
/// What was wrong, for apps that hear it only later
const REFUSED: u32 = 1;
const FAILED: u32 = 2;

pub const INTROSPECTION: &str = r#"<node><interface name="org.freedesktop.portal.Session">
<method name="Close"/><signal name="Closed"><arg type="a{sv}"/></signal>
<property name="version" type="u" access="read"/></interface></node>"#;

struct Session {
    app: u32,
    path: String,
    /// The compositor knows it by this.
    number: i64,
    /// An app says only once what it wants.
    is_bound: bool,
    all: Vec<Shortcut>,
    /// The paths of requests that wait for the user
    waiting: Vec<String>,
}
bw_abi::keep!(struct Session { app, path, number, is_bound, all, waiting });

struct Shortcut {
    name: String,
    about: String,
    /// What the app would like, and what it has
    wants: String,
    keys: String,
}
bw_abi::keep!(struct Shortcut { name, about, wants, keys });

#[derive(Default)]
pub struct Hotkeys {
    sessions: Vec<Session>,
    last: i64,
}
bw_abi::keep!(struct Hotkeys { sessions, last });

/// Keys as the specification for shortcuts writes them, such as `CTRL+ALT+a`.
fn trigger(text: &str, key_with: impl Fn(u32) -> Option<u32>) -> Option<Chord> {
    let (modifiers, key) = match text.strip_suffix("++") {
        Some(rest) => (rest, "plus"),
        None => text.rsplit_once('+').unwrap_or(("", text)),
    };
    let held = modifiers.split('+').filter(|m| !m.is_empty()).try_fold(0, |all, m| {
        Some(
            all | match m.to_ascii_uppercase().as_str() {
                "SHIFT" => SHIFT,
                "CTRL" => CTRL,
                "ALT" => ALT,
                "LOGO" => SUPER,
                // Whether it is on makes no difference.
                "NUM" => 0,
                _ => return None,
            },
        )
    })?;
    // The names are those of X11. For letters, they are the letter, and the user's layout says where it is.
    let mut letters = key.chars();
    let symbol = match (letters.next(), letters.next()) {
        (Some(c @ '!'..='~'), None) => Some(c.to_ascii_lowercase() as u32),
        _ => None,
    };
    let other = match key {
        "Return" => "Enter",
        "space" => "Space",
        "BackSpace" => "Backspace",
        "Prior" | "Page_Up" => "PageUp",
        "Next" | "Page_Down" => "PageDown",
        "minus" => "Minus",
        "equal" | "plus" => "Equal",
        "comma" => "Comma",
        "period" => "Period",
        "slash" => "Slash",
        "backslash" => "Backslash",
        "semicolon" => "Semicolon",
        "apostrophe" => "Quote",
        "grave" => "Backquote",
        "bracketleft" => "BracketLeft",
        "bracketright" => "BracketRight",
        "XF86AudioPlay" => "PlayPause",
        "XF86AudioPause" => "PauseTrack",
        "XF86AudioNext" => "NextTrack",
        "XF86AudioPrev" => "PreviousTrack",
        "XF86AudioStop" => "Stop",
        "XF86AudioMute" => "Mute",
        "XF86AudioMicMute" => "MuteMicrophone",
        "XF86AudioRaiseVolume" => "VolumeUp",
        "XF86AudioLowerVolume" => "VolumeDown",
        other => other,
    };
    let code = symbol.and_then(key_with).or_else(|| code_of(other))?;
    Some(Chord::new(held, code)).filter(Chord::is_possible)
}

/// The end of a path that the app may choose
fn token(options: &Any, name: &str) -> Option<String> {
    let good = |t: &&str| !t.is_empty() && t.len() < 200 && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    Some(options.get(name).text()).filter(good).map(String::from)
}

fn respond(apps: &mut Apps, app: u32, path: &str, code: u32, results: impl FnOnce(Writer) -> Writer) {
    let body = Writer::default().u32(code).array('{', results).done();
    apps.emit_to(app, path, (REQUEST, "Response"), "ua{sv}", body);
}

fn listed(w: Writer, s: &Session) -> Writer {
    let one = |w: Writer, k: &Shortcut| {
        let about = |w: Writer| {
            let w = w.entry("description", "s").string(&k.about);
            w.entry("trigger_description", "s").string(&k.keys)
        };
        w.structure().string(&k.name).array('{', about)
    };
    w.entry("shortcuts", "a(sa{sv})").array('(', |w| s.all.iter().fold(w, one))
}

impl Hotkeys {
    pub fn is_session(&self, from: u32, path: &str) -> bool {
        self.sessions.iter().any(|s| s.app == from && s.path == path)
    }

    /// A call to the portal. Its answers come from `request`, the path of which is told right away.
    pub fn call(&mut self, apps: &mut Apps, bus: &mut Bus, from: u32, m: &Message, request: &str) -> Result<()> {
        if &*m.member == "CreateSession" {
            let options = m.argument(0).unwrap_or(Any::Other);
            let end = token(&options, "session_handle_token").unwrap_or_else(|| format!("blackwind{}", self.last + 1));
            let path = format!("{PATH}/session/1_{from}/{end}");
            let mine = self.sessions.iter().filter(|s| s.app == from).count();
            if self.is_session(from, &path) || mine >= MOST_EACH || self.sessions.len() >= MOST {
                apps.fail(from, m, "There is such a session, or there are too many");
                return Ok(());
            }
            self.last += 1;
            let (all, waiting) = Default::default();
            self.sessions.push(Session { app: from, path, number: self.last, is_bound: false, all, waiting });
            apps.answer(from, m, "o", Writer::default().string(request).done());
            let path = &self.sessions.last().expect("it was just added").path;
            respond(apps, from, request, 0, |w| w.entry("session_handle", "s").string(path));
            return Ok(());
        }
        let session = m.text(0);
        let Some(s) = self.sessions.iter_mut().find(|s| s.app == from && s.path == session) else {
            apps.fail(from, m, "There is no such session");
            return Ok(());
        };
        if &*m.member == "BindShortcuts" {
            if s.is_bound {
                apps.fail(from, m, "This session has its shortcuts already");
                return Ok(());
            }
            let list = m.argument(1).unwrap_or(Any::Other);
            let keyboard = Keyboard::new().ok();
            let one = |k: &Any| {
                let about = k.list().get(1).unwrap_or(&Any::Other);
                let wants =
                    trigger(about.get("preferred_trigger").text(), |symbol| keyboard.as_ref()?.key_with(symbol));
                Shortcut {
                    name: k.list().first().map_or("", Any::text).into(),
                    about: about.get("description").text().into(),
                    wants: wants.map_or(String::new(), |k| k.to_string()),
                    keys: String::new(),
                }
            };
            s.all = list.list().iter().take(MOST_SHORTCUTS).map(one).collect();
            s.is_bound = true;
            // The answer comes once the user has decided.
            s.waiting.push(request.into());
            apps.answer(from, m, "o", Writer::default().string(request).done());
            return Ok(());
        }
        apps.answer(from, m, "o", Writer::default().string(request).done());
        // The user may have chosen others meanwhile.
        if s.is_bound && s.waiting.is_empty() && !s.all.is_empty() {
            tell(s, bus, apps.process(from)?)?;
        }
        respond(apps, from, request, 0, |w| listed(w, s));
        Ok(())
    }

    /// The app doesn't want to know the answer any more.
    pub fn close_request(&mut self, from: u32, path: &str) -> bool {
        let mut mine = self.sessions.iter_mut().filter(|s| s.app == from);
        let found = mine.find_map(|s| Some((s.waiting.iter().position(|w| w == path)?, s)));
        found.map(|(at, s)| s.waiting.remove(at)).is_some()
    }

    pub fn call_session(&mut self, apps: &mut Apps, bus: &mut Bus, from: u32, m: &Message) -> Result<()> {
        match &*m.member {
            "Close" => {
                apps.answer(from, m, "", vec![]);
                let at = self.sessions.iter().position(|s| s.app == from && s.path == m.path);
                at.map_or(Ok(()), |at| end(&self.sessions.remove(at), bus))
            }
            "Introspect" => {
                apps.answer(from, m, "s", Writer::default().string(INTROSPECTION).done());
                Ok(())
            }
            _ => {
                apps.unknown_method(from, m);
                Ok(())
            }
        }
    }

    /// Go on where the user has decided, and forget apps that have left.
    pub fn follow(&mut self, apps: &mut Apps, bus: &mut Bus, permits: &mut Permits) -> Result<()> {
        for s in self.sessions.extract_if(.., |s| !apps.is_here(s.app)) {
            end(&s, bus)?;
        }
        for s in self.sessions.iter_mut().filter(|s| !s.waiting.is_empty()) {
            let process = apps.process(s.app)?;
            let code = match permits.may(bus, s.app, process, "shortcuts")? {
                May::Wait => continue,
                May::No => REFUSED,
                May::Yes if tell(s, bus, process)? => 0,
                May::Yes => FAILED,
            };
            if code != 0 {
                s.all.clear();
            }
            for path in std::mem::take(&mut s.waiting) {
                respond(apps, s.app, &path, code, |w| if code == 0 { listed(w, s) } else { w });
            }
        }
        Ok(())
    }

    /// The compositor says that the user pressed some keys, or let go of them.
    pub fn told(&mut self, apps: &mut Apps, call: &Call) {
        if call.from != "compositor" || call.member != "shortcut" {
            return;
        }
        let int = |k| call.body.get(k).and_then(Value::int);
        let Some(s) = self.sessions.iter().find(|s| Some(s.number) == int("app")) else { return };
        let Some(k) = int("number").and_then(|n| s.all.get(usize::try_from(n).ok()?)) else { return };
        let pressed = call.body.get("pressed").and_then(Value::bool) == Some(true);
        let member = if pressed { "Activated" } else { "Deactivated" };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let w = Writer::default().string(&s.path).string(&k.name).u64(now.as_millis() as u64);
        apps.emit_to(s.app, PATH, (INTERFACE, member), "osta{sv}", w.array('{', |w| w).done());
    }
}

/// Tell the compositor what a session is for. False if it refuses.
fn tell(s: &mut Session, bus: &mut Bus, process: u32) -> Result<bool> {
    let one = |(k, number): (&Shortcut, i64)| Wanted {
        number,
        name: k.name.clone(),
        about: if k.about.is_empty() { k.name.clone() } else { k.about.clone() },
        keys: Chord::parse(&k.wants),
    };
    let all: Vec<Wanted> = s.all.iter().zip(0..).map(one).collect();
    let Some(keys) = shortcuts::want(bus, s.number, process, &all)? else { return Ok(false) };
    for (k, now) in s.all.iter_mut().zip(keys) {
        k.keys = now.map_or(String::new(), |k| k.to_string());
    }
    Ok(true)
}

fn end(s: &Session, bus: &mut Bus) -> Result<()> {
    shortcuts::want(bus, s.number, 0, &[]).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triggers() {
        // As if A and Q had changed places
        let layout = |symbol| if symbol == 'q' as u32 { Some(30) } else { None };
        let of = |text| trigger(text, layout).map(|c| c.to_string());
        assert_eq!(of("CTRL+ALT+q").as_deref(), Some("Ctrl+Alt+A"));
        assert_eq!(of("LOGO+SHIFT+Return").as_deref(), Some("Super+Shift+Enter"));
        assert_eq!((of("F5").as_deref(), of("XF86AudioPlay").as_deref()), (Some("F5"), Some("PlayPause")));
        assert_eq!((of("CTRL++").as_deref(), of("CTRL+plus").as_deref()), (Some("Ctrl+Equal"), Some("Ctrl+Equal")));
        assert_eq!([of("a"), of(""), of("HYPER+a"), of("CTRL+nothing"), of("CTRL+")], [None, None, None, None, None]);
    }
}
