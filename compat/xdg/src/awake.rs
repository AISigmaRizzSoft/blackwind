// SPDX-License-Identifier: MIT
//! Apps that keep the screen from locking, such as those that show a film. They ask through `org.freedesktop.ScreenSaver`
//! or the portal `org.freedesktop.portal.Inhibit`, and it lasts until they take it back or leave the bus.
//!
//! The compositor is told again and again, so that nothing stays if this program crashes.
use crate::apps::Apps;
use bwbus::{map, Bus};
use dbus_messages::{Any, Message, Writer};
use std::io::{ErrorKind, Result};
use std::time::{Duration, Instant};

pub const NAME: &str = "org.freedesktop.ScreenSaver";
/// Apps use either.
const PATHS: [&str; 2] = ["/ScreenSaver", "/org/freedesktop/ScreenSaver"];
pub const PORTAL: &str = "org.freedesktop.portal.Inhibit";
/// What a portal request may be about: the screen. The others are logging out, changing users, and going to sleep, over
/// which we have no say.
const IDLE: i64 = 8;

/// For how many seconds the compositor is asked each time, and when to ask again.
const LEASE: i64 = 30;
const RENEW: Duration = Duration::from_secs(20);
/// For one app, and all together.
const MOST_EACH: usize = 32;
const MOST: usize = 256;

const INTROSPECTION: &str = r#"<node><interface name="org.freedesktop.ScreenSaver">
<method name="Inhibit"><arg direction="in" name="application_name" type="s"/>
<arg direction="in" name="reason_for_inhibit" type="s"/><arg direction="out" name="cookie" type="u"/></method>
<method name="UnInhibit"><arg direction="in" name="cookie" type="u"/></method>
<method name="SimulateUserActivity"/>
</interface></node>"#;

/// The number of what an app has now, or why it can't.
type Answer = std::result::Result<u32, &'static str>;

/// Something that an app has asked for.
struct Hold {
    app: u32,
    cookie: u32,
    /// Of the portal's request, if it came that way.
    path: String,
    /// Whether it is about the screen.
    screen: bool,
}
bw_abi::keep!(struct Hold { app, cookie, path, screen });

#[derive(Default)]
pub struct Awake {
    holds: Vec<Hold>,
    last: u32,
    /// When the compositor was last asked, if it still has to stay awake.
    asked: Option<Instant>,
    /// Start the time until it locks from the beginning.
    poked: bool,
    /// It has refused, which was said already.
    refused: bool,
}
bw_abi::keep!(struct Awake { holds, last, asked, poked, refused });

pub fn is_ours(path: &str) -> bool {
    PATHS.contains(&path)
}

/// Whether a request to the portal is about the screen. It could also be about logging out.
pub fn is_about_screen(m: &Message) -> bool {
    m.argument(1).as_ref().and_then(Any::number).unwrap_or(0) & IDLE != 0
}

impl Awake {
    pub fn call(&mut self, apps: &mut Apps, bus: &mut Bus, from: u32, m: &Message) -> Result<()> {
        let w = Writer::default;
        match (&*m.member, &*m.signature) {
            ("Inhibit", "ss") => match self.begin(bus, from, String::new(), true)? {
                Ok(cookie) => apps.answer(from, m, "u", w().u32(cookie).done()),
                Err(e) => apps.fail(from, m, e),
            },
            ("UnInhibit", "u") => {
                let cookie = m.argument(0).and_then(|n| n.number()).unwrap_or(0);
                match self.end(|h| h.app == from && i64::from(h.cookie) == cookie && h.path.is_empty()) {
                    true => apps.answer(from, m, "", vec![]),
                    false => apps.fail(from, m, "There is no such request"),
                }
            }
            // Older players do this every now and then.
            ("SimulateUserActivity", "") => {
                self.poked = true;
                apps.answer(from, m, "", vec![]);
            }
            ("Introspect", "") => apps.answer(from, m, "s", w().string(INTROSPECTION).done()),
            ("Ping", "") => apps.answer(from, m, "", vec![]),
            _ => apps.unknown_method(from, m),
        }
        Ok(())
    }

    /// The portal has given an app this path for its request. The inner error is a refusal.
    pub fn request(&mut self, bus: &mut Bus, from: u32, path: &str, m: &Message) -> Result<Answer> {
        self.begin(bus, from, path.into(), is_about_screen(m))
    }

    /// Apps have other ways to ask, which they only try if this one fails. So don't promise what we can't do, as in a
    /// session without the grant for it.
    fn begin(&mut self, bus: &mut Bus, app: u32, path: String, screen: bool) -> Result<Answer> {
        let Some(cookie) = self.add(app, path, screen) else { return Ok(Err("There are too many requests")) };
        if screen {
            self.asked = None;
            self.tell(bus)?;
            if self.refused {
                self.end(|h| h.cookie == cookie);
                return Ok(Err("The screen can't be kept from locking"));
            }
        }
        Ok(Ok(cookie))
    }

    pub fn has(&self, path: &str) -> bool {
        self.holds.iter().any(|h| h.path == path)
    }

    /// The app closes its request to the portal. False if it isn't one of these.
    pub fn close(&mut self, from: u32, path: &str) -> bool {
        self.end(|h| h.app == from && h.path == path)
    }

    fn add(&mut self, app: u32, path: String, screen: bool) -> Option<u32> {
        if self.holds.len() >= MOST || self.holds.iter().filter(|h| h.app == app).count() >= MOST_EACH {
            return None;
        }
        // Never 0, and none that is in use.
        loop {
            self.last = self.last.checked_add(1).unwrap_or(1);
            if self.holds.iter().all(|h| h.cookie != self.last) {
                break;
            }
        }
        self.holds.push(Hold { app, cookie: self.last, path, screen });
        Some(self.last)
    }

    fn end(&mut self, which: impl Fn(&Hold) -> bool) -> bool {
        let at = self.holds.iter().position(which);
        at.map(|at| self.holds.remove(at)).is_some()
    }

    /// For how long to tell the compositor now, if at all. 0 is no longer.
    fn news(&mut self, now: Instant) -> Option<i64> {
        let poked = std::mem::take(&mut self.poked);
        if self.holds.iter().any(|h| h.screen) {
            if self.asked.is_some_and(|at| now < at + RENEW) {
                return None;
            }
            self.asked = Some(now);
            return Some(LEASE);
        }
        (self.asked.take().is_some() || poked).then_some(0)
    }

    /// How long nothing has to be done.
    pub fn patience(&self) -> Option<Duration> {
        self.asked.map(|at| (at + RENEW).saturating_duration_since(Instant::now()))
    }

    pub fn follow(&mut self, apps: &Apps, bus: &mut Bus) -> Result<()> {
        self.holds.retain(|h| apps.is_here(h.app));
        self.tell(bus)
    }

    fn tell(&mut self, bus: &mut Bus) -> Result<()> {
        let Some(seconds) = self.news(Instant::now()) else { return Ok(()) };
        match bus.call("compositor", "stay-awake", map([("seconds", seconds.into())]), &[]) {
            Ok(_) => self.refused = false,
            // It may be starting again.
            Err(e) if e.kind() == ErrorKind::Other => {
                if !std::mem::replace(&mut self.refused, true) {
                    eprintln!("xdg: can't keep the screen from locking: {e}");
                }
            }
            Err(e) => return Err(e),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leases() {
        let (mut a, now) = (Awake::default(), Instant::now());
        assert_eq!(a.news(now), None);
        let first = a.add(1, String::new(), true).unwrap();
        let second = a.add(2, "/a".into(), true).unwrap();
        assert!(first != second && a.has("/a"));
        assert_eq!((a.news(now), a.news(now + RENEW / 2)), (Some(LEASE), None));
        assert_eq!(a.news(now + RENEW), Some(LEASE));
        // Only one's own.
        assert!(!a.close(1, "/a") && a.close(2, "/a") && !a.close(2, "/a"));
        assert_eq!(a.news(now + RENEW), None);
        assert!(a.end(|h| h.cookie == first));
        assert_eq!((a.news(now + RENEW), a.news(now + RENEW)), (Some(0), None));
        // One that isn't about the screen.
        a.add(1, "/b".into(), false).unwrap();
        assert_eq!(a.news(now), None);
        a.poked = true;
        assert_eq!((a.news(now), a.news(now)), (Some(0), None));
    }

    #[test]
    fn limits() {
        let mut a = Awake { last: u32::MAX - 1, ..Default::default() };
        assert_eq!([1, 1, 1].map(|app| a.add(app, String::new(), true)), [Some(u32::MAX), Some(1), Some(2)]);
        a.last = 0;
        assert_eq!(a.add(1, String::new(), true), Some(3));
        let more = (0..MOST).filter(|_| a.add(1, String::new(), true).is_some()).count();
        assert_eq!(more, MOST_EACH - 4);
        assert!(a.add(2, String::new(), true).is_some());
    }
}
