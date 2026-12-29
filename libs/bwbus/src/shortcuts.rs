// SPDX-License-Identifier: MIT
//! Combinations of keys that do something wherever the user is: BlackWind's own, and those that apps want to have.
//!
//! The compositor watches for them. The user's choices are pairs of texts in the settings, which the shell passes on to
//! it: what for, and which keys, or nothing for none. What for is one of [`OWN`] by its id, `start:` with the id of an
//! app to start, or [`name_for`] something of an app.
use crate::{map, Bus, Value, SYSTEMB};
use std::collections::BTreeMap;
use std::fmt;
use std::io::{ErrorKind, Result};

pub const SHIFT: u8 = 1;
pub const ALT: u8 = 2;
pub const CTRL: u8 = 4;
pub const SUPER: u8 = 8;
const HELD: [(u8, &str); 4] = [(SUPER, "Super"), (CTRL, "Ctrl"), (ALT, "Alt"), (SHIFT, "Shift")];

/// Before the id of an app that the user wants to start
pub const START: &str = "start:";
const COMPOSITOR: &str = "compositor";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Key {
    /// By its place on the keyboard, as an evdev code. Names are those of a US keyboard.
    Code(u32),
    /// Any of 1 to 0
    Numbers,
    /// Any of the four
    Arrows,
    /// Super, tapped by itself
    Alone,
}

/// Keys that are held, and one that goes down then. As text: `Super+Shift+Q`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Chord {
    pub held: u8,
    pub key: Key,
}

const NAMES: &[(u32, &str)] = &[
    (1, "Escape"),
    (12, "Minus"),
    (13, "Equal"),
    (14, "Backspace"),
    (15, "Tab"),
    (26, "BracketLeft"),
    (27, "BracketRight"),
    (28, "Enter"),
    (39, "Semicolon"),
    (40, "Quote"),
    (41, "Backquote"),
    (43, "Backslash"),
    (51, "Comma"),
    (52, "Period"),
    (53, "Slash"),
    (57, "Space"),
    (58, "CapsLock"),
    (69, "NumLock"),
    (70, "ScrollLock"),
    (96, "KeypadEnter"),
    (99, "Print"),
    (102, "Home"),
    (103, "Up"),
    (104, "PageUp"),
    (105, "Left"),
    (106, "Right"),
    (107, "End"),
    (108, "Down"),
    (109, "PageDown"),
    (110, "Insert"),
    (111, "Delete"),
    (113, "Mute"),
    (114, "VolumeDown"),
    (115, "VolumeUp"),
    (119, "Pause"),
    (127, "Menu"),
    (163, "NextTrack"),
    (164, "PlayPause"),
    (165, "PreviousTrack"),
    (166, "Stop"),
    (200, "Play"),
    (201, "PauseTrack"),
    (224, "BrightnessDown"),
    (225, "BrightnessUp"),
    (248, "MuteMicrophone"),
];
/// Letters and numbers, from the first code on
const ROWS: [(u32, &str); 4] = [(2, "1234567890"), (16, "QWERTYUIOP"), (30, "ASDFGHJKL"), (44, "ZXCVBNM")];
/// Function keys, from the first number on: how many, and the code of the first
const FUNCTIONS: [(u32, u32, u32); 3] = [(1, 10, 59), (11, 2, 87), (13, 12, 183)];

/// What the key is called, if we have a name for it.
pub fn name_of(code: u32) -> Option<String> {
    let letter = ROWS.iter().find_map(|(first, row)| row.chars().nth(code.checked_sub(*first)? as usize));
    let function = || {
        let one = |(n, count, first): &(u32, u32, u32)| code.checked_sub(*first).filter(|i| i < count).map(|i| n + i);
        FUNCTIONS.iter().find_map(one).map(|n| format!("F{n}"))
    };
    let named = || NAMES.iter().find(|(c, _)| *c == code).map(|(_, n)| n.to_string());
    letter.map(String::from).or_else(function).or_else(named)
}

/// The key with this name, in any case.
pub fn code_of(name: &str) -> Option<u32> {
    if let Some(n) = name.strip_prefix("Key").and_then(|n| n.parse().ok()) {
        return (1..=767).contains(&n).then_some(n);
    }
    (1..=255).find(|c| name_of(*c).is_some_and(|n| n.eq_ignore_ascii_case(name)))
}

/// Whether it writes something, maybe together with Alt Gr.
pub fn is_for_typing(code: u32) -> bool {
    matches!(code, 2..=13 | 16..=27 | 30..=41 | 43..=53 | 57 | 86 | 89 | 124)
}

/// Whether it may be used without holding another key, as it doesn't write or move anything.
fn is_special(code: u32) -> bool {
    let is_function = FUNCTIONS.iter().any(|(_, count, first)| (*first..first + count).contains(&code));
    is_function || matches!(code, 99 | 113..=116 | 119 | 120 | 128..=178 | 181 | 182 | 200..=248)
}

impl Chord {
    pub fn new(held: u8, code: u32) -> Chord {
        Chord { held, key: Key::Code(code) }
    }

    pub fn parse(text: &str) -> Option<Chord> {
        let mut parts: Vec<&str> = text.split('+').map(str::trim).collect();
        let last = parts.pop()?;
        let modifier = |t: &str| HELD.iter().find(|(_, n)| n.eq_ignore_ascii_case(t)).map(|(bit, _)| *bit);
        let held = parts.into_iter().try_fold(0, |all, p| Some(all | modifier(p)?))?;
        if let Some(bit) = modifier(last) {
            return Some(Chord { held: held | bit, key: Key::Alone });
        }
        let key = match last.to_ascii_lowercase().as_str() {
            "numbers" => Key::Numbers,
            "arrows" => Key::Arrows,
            _ => Key::Code(code_of(last)?),
        };
        Some(Chord { held, key })
    }

    /// With other names for keys, such as what is on them in the user's layout.
    pub fn text(&self, name: impl Fn(u32) -> Option<String>) -> String {
        let mut parts: Vec<String> =
            HELD.iter().filter(|(bit, _)| self.held & bit != 0).map(|(_, n)| n.to_string()).collect();
        parts.extend(match self.key {
            Key::Code(c) => Some(name(c).or_else(|| name_of(c)).unwrap_or_else(|| format!("Key{c}"))),
            Key::Numbers => Some("Numbers".into()),
            Key::Arrows => Some("Arrows".into()),
            Key::Alone => None,
        });
        parts.join("+")
    }

    /// Whether typing or using apps can go on with this taken away.
    pub fn is_possible(&self) -> bool {
        match self.key {
            Key::Alone => self.held == SUPER,
            Key::Code(c) => self.held & !SHIFT != 0 || is_special(c),
            _ => self.held & !SHIFT != 0,
        }
    }

    pub fn has(&self, code: u32) -> bool {
        match self.key {
            Key::Code(c) => c == code,
            Key::Numbers => (2..=11).contains(&code),
            Key::Arrows => [103, 105, 106, 108].contains(&code),
            Key::Alone => false,
        }
    }

    /// Whether some keys would mean both.
    pub fn meets(&self, other: &Chord) -> bool {
        let is_in = |a: &Chord, b: &Chord| matches!(a.key, Key::Code(c) if b.has(c));
        self.held == other.held && (self.key == other.key || is_in(self, other) || is_in(other, self))
    }
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.text(|_| None))
    }
}

/// Something that BlackWind does itself.
pub struct Own {
    pub id: &'static str,
    /// What the user knows it by
    pub name: &'static str,
    pub about: &'static str,
    pub keys: Chord,
}

const fn own(id: &'static str, name: &'static str, held: u8, key: Key) -> Own {
    Own { id, name, about: "", keys: Chord { held, key } }
}

const fn with(own: Own, about: &'static str) -> Own {
    Own { about, ..own }
}

/// All of them, in groups with a heading.
pub const OWN: &[(&str, &[Own])] = &[
    (
        "BlackWind",
        &[
            own("launcher", "Open the launcher", SUPER, Key::Alone),
            own("terminal", "Open a terminal", SUPER, Key::Code(28)),
            own("history", "Show what was copied before", SUPER, Key::Code(46)),
            own("screenshot", "Take a screenshot", 0, Key::Code(99)),
            own("lock", "Lock the screen", SUPER, Key::Code(38)),
            with(
                own("keys", "Take the keyboard back", SUPER, Key::Code(1)),
                "From an app that has all shortcuts, or give it again",
            ),
        ],
    ),
    (
        "Windows",
        &[
            with(own("switch", "Go to the next window", ALT, Key::Code(15)), "With Shift, the previous one"),
            own("look", "Go to the window in a direction", SUPER, Key::Arrows),
            own("shift", "Move the window in a direction", SUPER | SHIFT, Key::Arrows),
            own("close", "Close", SUPER, Key::Code(16)),
            own("maximize", "Maximize or restore", SUPER, Key::Code(50)),
            own("minimize", "Minimize", SUPER, Key::Code(35)),
            own("tile", "Tile the windows, or let them float", SUPER, Key::Code(21)),
            own("float", "Let one window float, or not", SUPER, Key::Code(34)),
            own("turn", "Tiles next to or above each other", SUPER, Key::Code(24)),
        ],
    ),
    (
        "Workspaces",
        &[
            with(own("workspace", "Go to a workspace", SUPER, Key::Numbers), "0 is for the last one"),
            own("workspace-along", "Take the window to a workspace", SUPER | SHIFT, Key::Numbers),
            own("workspace-next", "Go to the next or previous one", SUPER | CTRL, Key::Arrows),
            own("workspace-next-along", "Take the window there", SUPER | CTRL | SHIFT, Key::Arrows),
        ],
    ),
];

pub fn all_own() -> impl Iterator<Item = &'static Own> {
    OWN.iter().flat_map(|(_, all)| all.iter())
}

/// What the user has chosen, by what it is for
pub type Chosen = BTreeMap<String, String>;

/// The keys for something. What can't be read or used counts as not chosen.
pub fn keys_for(chosen: &Chosen, id: &str, standard: Option<Chord>) -> Option<Chord> {
    match chosen.get(id).map(String::as_str) {
        Some("") => None,
        Some(text) => Chord::parse(text).filter(Chord::is_possible).or(standard),
        None => standard,
    }
}

/// The same for one of [`OWN`].
pub fn keys_of(chosen: &Chosen, id: &str) -> Option<Chord> {
    keys_for(chosen, id, all_own().find(|o| o.id == id).map(|o| o.keys))
}

/// What the user's choice is for if it is about something of an app.
pub fn name_for(app: &str, name: &str) -> String {
    format!("app:{app}/{name}")
}

/// Something that an app wants to do wherever the user is.
#[derive(Clone, Debug, PartialEq)]
pub struct Wanted {
    /// The compositor calls `shortcut {app, number, pressed}` with it.
    pub number: i64,
    /// The app's own name for it, which stays the same
    pub name: String,
    /// What the user should know it by
    pub about: String,
    /// Which keys the app would like
    pub keys: Option<Chord>,
}

/// What to call `want-shortcuts` of the compositor with. `id` and `name` are of the app.
pub fn request(app: i64, id: &str, name: &str, all: &[Wanted]) -> Value {
    let one = |w: &Wanted| {
        let keys = w.keys.map_or(String::new(), |k| k.to_string());
        map([
            ("number", w.number.into()),
            ("name", (&*w.name).into()),
            ("about", (&*w.about).into()),
            ("keys", (&*keys).into()),
        ])
    };
    map([
        ("app", app.into()),
        ("id", id.into()),
        ("name", name.into()),
        ("shortcuts", Value::List(all.iter().map(one).collect())),
    ])
}

/// Tell the compositor what an app wants, in place of what it wanted before. `app` is the caller's number for it, and
/// `process` one of its processes. Returns the keys that it has for each, or None if it is refused.
pub fn want(bus: &mut Bus, app: i64, process: u32, all: &[Wanted]) -> Result<Option<Vec<Option<Chord>>>> {
    let mut ask = |to: &str, member: &str, body: Value| match bus.call(to, member, body, &[]) {
        Ok((v, _)) => Ok(Some(v)),
        Err(e) if e.kind() == ErrorKind::Other => Ok(None),
        Err(e) => Err(e),
    };
    let who = match all.is_empty() {
        true => None,
        false => ask(SYSTEMB, "who-is", map([("process", i64::from(process).into())]))?,
    };
    let of = |k: &str| who.as_ref().and_then(|w| w.get(k)).and_then(Value::str).unwrap_or_default().to_string();
    let (id, name, program) = (of("id"), of("name"), of("program"));
    let body = request(app, if id.is_empty() { &program } else { &id }, &name, all);
    let Some(answer) = ask(COMPOSITOR, "want-shortcuts", body)? else { return Ok(None) };
    let keys = answer.get("keys").and_then(Value::list).unwrap_or_default();
    Ok(Some(keys.iter().map(|k| Chord::parse(k.str()?)).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts() {
        for c in 1..=255 {
            if let Some(n) = name_of(c) {
                assert_eq!(code_of(&n), Some(c), "{n}");
            }
        }
        let same = |t: &str| Chord::parse(t).map(|c| c.to_string());
        for t in ["Super", "Super+Ctrl+Alt+Shift+Q", "Print", "Super+Numbers", "Ctrl+Arrows", "Alt+F13", "Key250"] {
            assert_eq!(same(t).as_deref(), Some(t));
        }
        assert_eq!(same(" shift + super+q").as_deref(), Some("Super+Shift+Q"));
        for t in ["", "Q+Super", "Super+", "Hyper+Q", "Key0", "Key9999", "+"] {
            assert_eq!(same(t), None, "{t}");
        }
    }

    #[test]
    fn possible() {
        let is = |t: &str| Chord::parse(t).unwrap().is_possible();
        assert!(["Super", "Super+Q", "Alt+Q", "F5", "Shift+Print", "PlayPause", "Ctrl+Numbers"].into_iter().all(is));
        let not = ["Q", "Shift+Q", "Ctrl", "Super+Shift", "Enter", "Shift+Arrows", "Numbers", "Space", "Delete"];
        assert!(!not.into_iter().any(is));
        assert!(all_own().all(|o| o.keys.is_possible()));
    }

    #[test]
    fn meeting() {
        let meet = |a: &str, b: &str| Chord::parse(a).unwrap().meets(&Chord::parse(b).unwrap());
        assert!(meet("Super+1", "Super+Numbers") && meet("Super+Arrows", "Super+Up") && meet("Super", "Super"));
        assert!(
            !meet("Super+1", "Super+Shift+Numbers") && !meet("Super+Q", "Super+Arrows") && !meet("Super", "Super+Q")
        );
        let own: Vec<&Own> = all_own().collect();
        for (i, a) in own.iter().enumerate() {
            assert!(own[..i].iter().all(|b| a.id != b.id && !a.keys.meets(&b.keys)), "{}", a.id);
        }
    }

    #[test]
    fn choices() {
        let chosen = [("close", "Super+W"), ("lock", ""), ("tile", "Y"), ("turn", "nonsense")];
        let chosen: Chosen = chosen.into_iter().map(|(a, b)| (a.into(), b.into())).collect();
        let of = |id| keys_of(&chosen, id).map(|c| c.to_string());
        assert_eq!(of("close").as_deref(), Some("Super+W"));
        assert_eq!((of("lock"), of("nothing")), (None, None));
        assert_eq!((of("tile").as_deref(), of("turn").as_deref()), (Some("Super+Y"), Some("Super+O")));
    }
}
