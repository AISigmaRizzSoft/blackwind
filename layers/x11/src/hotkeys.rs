// SPDX-License-Identifier: MIT
//! Shortcuts that apps have everywhere: keys that they grab on the root window. The compositor watches for them, and only
//! for those that nobody needs for typing, or an app could read what is typed elsewhere.
use crate::input::Grab;
use crate::server::*;
use bwbus::shortcuts::{self, Chord, Key, Wanted, ALT, CTRL, SHIFT, SUPER};
use bwbus::{Bus, Call, May, Value};
use std::collections::BTreeMap;
use x11rb_protocol::protocol::xproto::*;

/// Caps Lock and Num Lock. Apps grab everything with and without them.
const LOCKS: u16 = 2 | 16;
const ANY: u16 = 0x8000;
const MEANS: [(u16, u8); 4] = [(1, SHIFT), (4, CTRL), (8, ALT), (64, SUPER)];

#[derive(Default)]
pub struct Hotkeys {
    /// What the compositor knows of, by app: the numbers of the shortcuts
    told: BTreeMap<u32, Vec<i64>>,
    /// Something may be different now.
    pub changed: bool,
}
bw_abi::keep!(struct Hotkeys { told, changed });

impl Hotkeys {
    /// The version before didn't tell the compositor.
    pub fn earlier() -> Hotkeys {
        Hotkeys { changed: true, ..Default::default() }
    }
}

/// The keys of a grab, if an app may have them everywhere.
fn chord((code, modifiers): (u8, u16)) -> Option<Chord> {
    // With any others means without, too.
    let modifiers = if modifiers == ANY { 0 } else { modifiers & !LOCKS };
    let held = MEANS.iter().filter(|(m, _)| modifiers & m != 0).fold(0, |all, (_, h)| all | h);
    let is_known = MEANS.iter().fold(0, |all, (m, _)| all | m) | modifiers == 0x4d;
    let chord = Chord::new(held, u32::from(code).checked_sub(8).filter(|c| *c > 0)?);
    Some(chord).filter(|c| is_known && c.is_possible())
}

/// It says which keys these are, so we don't have to remember.
fn number(c: &Chord) -> i64 {
    let Key::Code(code) = c.key else { return 0 };
    i64::from(code) << 8 | i64::from(c.held)
}

impl Server {
    /// Tell the compositor which shortcuts apps have everywhere.
    pub fn update_hotkeys(&mut self, bus: &mut Bus) {
        if !std::mem::take(&mut self.hotkeys.changed) {
            return;
        }
        let mut all: BTreeMap<u32, Vec<Chord>> = BTreeMap::new();
        for (client, keys) in self.global_grabs() {
            let chords = all.entry(client).or_default();
            if let Some(c) = chord(keys).filter(|c| !chords.contains(c)) {
                chords.push(c);
            }
        }
        all.retain(|_, chords| !chords.is_empty());
        for c in self.hotkeys.told.keys() {
            all.entry(*c).or_default();
        }
        for (client, mut chords) in all {
            let process = self.clients.get(&client).map_or(0, |c| c.process);
            if !chords.is_empty() {
                match self.used.permits.may(bus, client, process, "shortcuts") {
                    Ok(May::Yes) => {}
                    Ok(_) => chords.clear(),
                    Err(e) => {
                        self.sent::<()>(Err(e));
                        return;
                    }
                }
            }
            let numbers: Vec<i64> = chords.iter().map(number).collect();
            if self.hotkeys.told.get(&client).map_or(&[][..], |t| t) == numbers {
                continue;
            }
            // They have no names. What they were made for is the next best.
            let one =
                |c: &Chord| Wanted { number: number(c), name: c.to_string(), about: String::new(), keys: Some(*c) };
            let wanted: Vec<Wanted> = chords.iter().map(one).collect();
            match shortcuts::want(bus, client.into(), process, &wanted) {
                Ok(_) if numbers.is_empty() => drop(self.hotkeys.told.remove(&client)),
                // An older compositor refuses. Then they only work in the app, as before.
                Ok(_) => drop(self.hotkeys.told.insert(client, numbers)),
                Err(e) => {
                    self.sent::<()>(Err(e));
                    return;
                }
            }
        }
    }

    /// The compositor calls. True if it was about this.
    pub fn hotkey_told(&mut self, call: &Call) -> bool {
        if call.from != "compositor" || call.member != "shortcut" {
            return false;
        }
        let int = |k| call.body.get(k).and_then(Value::int);
        let (Some(client), Some(number)) = (int("app").and_then(|a| u32::try_from(a).ok()), int("number")) else {
            return true;
        };
        let pressed = call.body.get("pressed").and_then(Value::bool) == Some(true);
        let locks = self.input.keymap.active() & LOCKS;
        let fits = |g: &(u32, (u8, u16))| g.0 == client && chord(g.1).is_some_and(|c| self::number(&c) == number);
        let mut all: Vec<(u8, u16)> = self.global_grabs().filter(fits).map(|g| g.1).collect();
        // The user may have chosen other keys, but the app hears of its own ones. Which locks are on doesn't matter to
        // the user, so it hears of what it knows.
        all.sort_by_key(|(_, m)| *m != ANY && m & LOCKS != locks);
        let Some((code, modifiers)) = all.first().copied() else { return true };
        let state = if modifiers == ANY { locks } else { modifiers };
        let Some(grab) = self.global_grab(client, code, modifiers) else { return true };
        self.press_grabbed(grab, code, state, pressed);
        true
    }

    fn press_grabbed(&mut self, grab: Grab, code: u8, state: u16, pressed: bool) {
        let (kind, mask) = match pressed {
            true => (KEY_PRESS_EVENT, EventMask::KEY_PRESS),
            false => (KEY_RELEASE_EVENT, EventMask::KEY_RELEASE),
        };
        let e = self.input_event(kind, code, ROOT, ROOT, self.time(), state);
        self.deliver_grabbed(grab, e, mask.into(), ROOT, ROOT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn possible() {
        let is = |code, modifiers| chord((code, modifiers)).map(|c| c.to_string());
        assert_eq!(is(33, 4 | 8 | 16).as_deref(), Some("Ctrl+Alt+P"));
        assert_eq!(is(172, ANY).as_deref(), Some("PlayPause"));
        assert_eq!(is(33, 64 | 1).as_deref(), Some("Super+Shift+P"));
        // For typing, all keys, a modifier we have no name for, and a modifier alone
        assert_eq!([is(33, 0), is(33, ANY), is(33, 1), is(0, 4), is(33, 4 | 128)], [None, None, None, None, None]);
    }
}
