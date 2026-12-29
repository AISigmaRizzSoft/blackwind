// SPDX-License-Identifier: MIT
//! Combinations of keys that do something wherever the user is. Ours come first, then apps that the user starts with
//! some, and then what apps want to have, in the order in which they asked.
use super::*;
use bwbus::shortcuts::{self, Chord, Chosen, Wanted, ALT, CTRL, SHIFT, SUPER};
use bwbus::{map, Value};

/// For all programs together, and for one of their apps
const MOST_APPS: usize = 200;
const MOST: usize = 200;
/// The longest name
const LONGEST: usize = 200;
/// So that a page of them fits in a message
const PAGE: usize = 50;

/// What an app wants.
struct Group {
    /// Who has told us, and its number for the app
    program: String,
    app: i64,
    /// What the user knows the app by, and what it is called in the settings
    name: String,
    id: String,
    /// From the shell, for the user
    first: bool,
    all: Vec<Wanted>,
}
bw_abi::keep!(struct Group { program, app, name, id, first, all with list });

mod list {
    use super::*;
    use bw_abi::{In, Keep, Out, State};

    type One = (i64, String, String, String);

    pub fn write(all: &[Wanted], out: &mut Out) -> State {
        let text = |k: &Option<Chord>| k.map_or(String::new(), |k| k.to_string());
        let all = all.iter().map(|w| (w.number, w.name.clone(), w.about.clone(), text(&w.keys)));
        all.collect::<Vec<One>>().write(out)
    }

    pub fn read(state: &State, from: &mut In) -> Result<Vec<Wanted>, String> {
        let one = |(number, name, about, keys): One| Wanted { number, name, about, keys: Chord::parse(&keys) };
        Ok(Vec::<One>::read(state, from)?.into_iter().map(one).collect())
    }
}

/// A window wants to know which keys the user presses next.
struct Recording {
    program: String,
    /// Those that are held for it
    held: BTreeSet<u32>,
}
bw_abi::keep!(struct Recording { program, held });

#[derive(Default)]
pub struct Shortcuts {
    /// What the user has chosen, see [`shortcuts`]
    chosen: Chosen,
    groups: Vec<Group>,
    /// Keys that are down for an app's shortcut: the program, its app, and the number
    down: BTreeMap<u32, (String, i64, i64)>,
    recording: Option<Recording>,
    /// Programs that hear of changes
    listeners: BTreeSet<String>,
    /// Calls that nobody answers: the program, the method, and what it is about
    posts: Vec<(String, &'static str, Value)>,
}
bw_abi::keep!(struct Shortcuts { chosen, groups, down, recording, listeners } new { posts: vec![] });

enum Found {
    Own(&'static str),
    App(String, i64, i64),
}

fn text(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::str).unwrap_or_default().chars().take(LONGEST).collect()
}

impl Shortcuts {
    fn own(&self, id: &str) -> Option<Chord> {
        shortcuts::keys_of(&self.chosen, id)
    }

    fn keys_of(&self, g: &Group, w: &Wanted) -> Option<Chord> {
        // The shell knows what the user wants.
        match g.first {
            true => w.keys,
            false => shortcuts::keys_for(&self.chosen, &shortcuts::name_for(&g.id, &w.name), w.keys),
        }
        .filter(Chord::is_possible)
    }

    fn find(&self, is: impl Fn(&Chord) -> bool) -> Option<Found> {
        if let Some(o) = shortcuts::all_own().find(|o| self.own(o.id).is_some_and(|k| is(&k))) {
            return Some(Found::Own(o.id));
        }
        let all = self.groups.iter().filter(|g| g.first).chain(self.groups.iter().filter(|g| !g.first));
        let mut all = all.flat_map(|g| g.all.iter().map(move |w| (g, w)));
        let (g, w) = all.find(|(g, w)| self.keys_of(g, w).is_some_and(|k| is(&k)))?;
        Some(Found::App(g.program.clone(), g.app, w.number))
    }

    fn tell(&mut self) {
        let all = self.listeners.iter().map(|l| (l.clone(), "shortcuts-changed", map([])));
        self.posts.extend(all);
    }

    pub fn choose(&mut self, chosen: Option<&Value>) {
        let Some(Value::Map(m)) = chosen else { return };
        let new: Chosen = m.iter().filter_map(|(k, v)| Some((k.clone(), v.str()?.to_string()))).collect();
        if std::mem::replace(&mut self.chosen, new.clone()) != new {
            self.tell();
        }
    }

    /// What an app wants, in place of what it wanted before. Returns the keys it has now.
    pub fn want(&mut self, program: &str, first: bool, body: &Value) -> Result<Value, String> {
        let app = body.get("app").and_then(Value::int).ok_or("app must be a number")?;
        let list = body.get("shortcuts").and_then(Value::list).ok_or("shortcuts must be a list")?;
        let one = |v: &Value| Wanted {
            number: v.get("number").and_then(Value::int).unwrap_or(0),
            name: text(v, "name"),
            about: text(v, "about"),
            keys: v.get("keys").and_then(Value::str).and_then(Chord::parse),
        };
        let new = Group {
            program: program.into(),
            app,
            name: text(body, "name"),
            id: text(body, "id"),
            first,
            all: list.iter().take(MOST).map(one).collect(),
        };
        let at = self.groups.iter().position(|g| g.program == program && g.app == app);
        let keys =
            new.all.iter().map(|w| self.keys_of(&new, w).map_or(String::new(), |k| k.to_string()).as_str().into());
        let keys = Value::List(keys.collect());
        match at {
            Some(at) if new.all.is_empty() => drop(self.groups.remove(at)),
            // It keeps its place in the order.
            Some(at) => self.groups[at] = new,
            None if new.all.is_empty() => return Ok(map([("keys", keys)])),
            None if self.groups.len() >= MOST_APPS => return Err("too many apps have shortcuts".into()),
            None => {
                self.watch(program);
                self.groups.push(new);
            }
        }
        self.tell();
        Ok(map([("keys", keys)]))
    }

    /// So that we hear when it is gone.
    fn watch(&mut self, program: &str) {
        self.posts.push((bwbus::SYSTEMB.into(), "tell-when-gone", map([("program", program.into())])));
    }

    pub fn gone(&mut self, program: &str) {
        self.listeners.remove(program);
        self.recording.take_if(|r| r.program == program);
        let before = self.groups.len();
        self.groups.retain(|g| g.program != program);
        if self.groups.len() != before {
            self.tell();
        }
    }

    /// A page of what apps want. The caller hears of changes from now on.
    pub fn list(&mut self, from: usize, caller: &str) -> Value {
        if self.listeners.insert(caller.into()) {
            self.watch(caller);
        }
        let all: Vec<(&Group, &Wanted)> =
            self.groups.iter().filter(|g| !g.first).flat_map(|g| g.all.iter().map(move |w| (g, w))).collect();
        let one = |(g, w): &(&Group, &Wanted)| {
            let now = self.keys_of(g, w);
            let is_it =
                |f| matches!(f, Found::App(program, app, n) if (&*program, app, n) == (&*g.program, g.app, w.number));
            let taken = now.is_some_and(|k| !self.find(|o| o.meets(&k)).is_some_and(is_it));
            let keys = |k: Option<Chord>| Value::from(k.map_or(String::new(), |k| k.to_string()).as_str());
            map([
                ("id", shortcuts::name_for(&g.id, &w.name).as_str().into()),
                ("app", g.name.as_str().into()),
                ("about", w.about.as_str().into()),
                ("wants", keys(w.keys.filter(Chord::is_possible))),
                ("keys", keys(now)),
                ("taken", taken.into()),
            ])
        };
        let page = all.iter().skip(from).take(PAGE).map(one).collect();
        map([("total", (all.len() as i64).into()), ("shortcuts", Value::List(page))])
    }

    pub fn take_posts(&mut self) -> Vec<(String, &'static str, Value)> {
        std::mem::take(&mut self.posts)
    }
}

impl Desktop {
    /// Keys that change what this one means. Alt Gr is for writing with keys that write.
    fn held_for(&self, code: u32) -> u8 {
        let on = |k: u32, bit: u8| if self.keys.contains(&k) { bit } else { 0 };
        let right_alt = if shortcuts::is_for_typing(code) { 0 } else { on(key::ALT[1], ALT) };
        let both = |keys: [u32; 2], bit| on(keys[0], bit) | on(keys[1], bit);
        both(key::SHIFT, SHIFT) | both(key::CTRL, CTRL) | both(key::SUPER, SUPER) | on(key::ALT[0], ALT) | right_alt
    }

    /// Alt was let go, if Alt+Tab is how the user goes through windows.
    pub(super) fn is_cycle_over(&self) -> bool {
        let needed = self.shortcuts.own("switch").map_or(0, |k| k.held & !SHIFT);
        needed == 0 || self.held_for(0) & needed != needed
    }

    /// Whether these are the keys for one of ours.
    pub(super) fn is_own(&self, id: &str, code: u32) -> bool {
        self.shortcuts.own(id).is_some_and(|k| k.held == self.held_for(code) && k.has(code))
    }

    /// A key went down. Returns whether it was for this, so that no window hears of it.
    pub(super) fn shortcut(&mut self, code: u32) -> bool {
        if self.locked || self.shortcut_of_keys(code) {
            return !self.locked;
        }
        if self.gives_all_keys() {
            return false;
        }
        let held = self.held_for(code);
        if code == key::ESCAPE && self.cycle.is_some() {
            self.end_cycle(false);
            return true;
        }
        if code == key::ESCAPE && self.is_carrying() {
            self.withdraw(Kind::Dragged);
            return true;
        }
        let is = |k: &Chord| k.held == held && k.has(code);
        // With Shift, the other way round.
        let back = held & SHIFT != 0;
        let switches = |k: Chord| back && k.held | SHIFT == held && k.has(code);
        let found = match self.shortcuts.find(is) {
            None if self.shortcuts.own("switch").is_some_and(switches) => Some(Found::Own("switch")),
            found => found,
        };
        match found {
            Some(Found::Own(id)) => self.perform(id, code, back),
            Some(Found::App(program, app, number)) => {
                self.tell_app(&program, app, number, true);
                self.shortcuts.down.insert(code, (program, app, number));
                true
            }
            None if code == key::D && held == SUPER | CTRL | ALT | SHIFT => {
                self.debug_window = !self.debug_window;
                self.dirty = true;
                true
            }
            None => false,
        }
    }

    fn tell_app(&mut self, program: &str, app: i64, number: i64, pressed: bool) {
        let body = map([("app", app.into()), ("number", number.into()), ("pressed", pressed.into())]);
        self.shortcuts.posts.push((program.into(), "shortcut", body));
    }

    /// The key of an app's shortcut went up.
    pub(super) fn end_shortcut(&mut self, code: u32) {
        if let Some((program, app, number)) = self.shortcuts.down.remove(&code) {
            self.tell_app(&program, app, number, false);
        }
    }

    /// Super was tapped by itself.
    pub(super) fn tapped_alone(&mut self) {
        let alone = Chord { held: SUPER, key: shortcuts::Key::Alone };
        match self.shortcuts.find(|k| *k == alone) {
            Some(Found::Own(id)) => drop(self.perform(id, 0, false)),
            Some(Found::App(program, app, number)) => {
                self.tell_app(&program, app, number, true);
                self.tell_app(&program, app, number, false);
            }
            None => {}
        }
    }

    /// The same as with the keys for it. False if nobody is there who could do it.
    pub fn ask_tool(&mut self, id: &str) -> bool {
        ["screenshot", "history"].contains(&id) && self.perform(id, 0, false)
    }

    /// False if nobody is there who could do it. Then apps get the key.
    fn perform(&mut self, id: &str, code: u32, back: bool) -> bool {
        let next = key::ON.contains(&code);
        let edge = match code {
            key::UP => TOP,
            key::DOWN => BOTTOM,
            key::LEFT => LEFT,
            _ => RIGHT,
        };
        match id {
            "launcher" => self.tell_shell(Event::Launcher),
            "lock" => {
                if let Err(why) = self.lock() {
                    eprintln!("compositor: can't lock: {why}");
                }
            }
            "terminal" if self.has_shell() => self.tell_shell(Event::Terminal),
            "screenshot" => return self.tell_tools(|l| l.screenshot, Event::Screenshot),
            "history" => {
                let (x, y) = self.pointer;
                return self.tell_tools(|l| l.history, Event::History { x, y });
            }
            "switch" => self.switch(back),
            "close" => {
                if let Some(k) = self.focus {
                    self.send(k, Event::Close { window: k.1 });
                }
            }
            "maximize" => {
                if let Some(w) = self.focus.and_then(|k| self.find(k)) {
                    self.set_state(w.key, if w.state == 0 { MAXIMIZED } else { 0 });
                }
            }
            "minimize" => {
                if let Some(k) = self.focus {
                    self.minimize(k);
                }
            }
            "workspace" => self.go(number_on(code), true, false),
            "workspace-along" => self.go(number_on(code), true, true),
            "workspace-next" => self.go(None, next, false),
            "workspace-next-along" => self.go(None, next, true),
            "tile" => {
                let monitor = self.monitors.at(self.pointer.0, self.pointer.1);
                self.set_tiled(monitor, !self.is_tiled(self.spaces.shown(monitor)));
            }
            "float" => self.in_use().into_iter().for_each(|k| self.toggle_floating(k)),
            "turn" => {
                if let Some(k) = self.in_use().filter(|k| self.has_tile(*k)) {
                    let space = self.space_of(k);
                    self.trees.get_mut(&space).into_iter().for_each(|t| t.turn(k));
                }
            }
            "look" => self.look(edge),
            "shift" => self.shift(edge),
            _ => return false,
        }
        true
    }

    /// Without the tool, there is nobody to tell.
    fn tell_tools(&mut self, which: impl Fn(&Layer) -> bool, event: Event) -> bool {
        let all = self.layers.iter().filter(|(_, l)| which(l) && l.gone.is_none());
        let ids: Vec<u32> = all.map(|(id, _)| *id).collect();
        ids.iter().for_each(|id| self.send((*id, 0), event));
        !ids.is_empty()
    }

    /// Go on to the next window. It is chosen when the keys are let go.
    fn switch(&mut self, back: bool) {
        if self.cycle.is_none() {
            let here = self.windows.iter().rev().filter(|w| w.is_listed() && !self.is_elsewhere(w));
            let mut all: Vec<Key> = here.map(|w| w.key).collect();
            // The one in use comes first, even if it isn't in front.
            all.sort_by_key(|k| Some(*k) != self.focus);
            self.cycle = Some((all, 0));
        }
        let Some((order, at)) = &mut self.cycle else { return };
        // Some may have closed since.
        let exists = |k: &Key| self.windows.iter().any(|w| w.key == *k);
        *at = order.iter().take(*at).filter(|k| exists(k)).count();
        order.retain(exists);
        if !order.is_empty() {
            *at = (*at + if back { order.len() - 1 } else { 1 }) % order.len();
            let next = order[*at];
            let id = self.find(next).map_or(0, |w| w.id);
            if self.has_shell() {
                // It shows a menu, and the switch happens at the end.
                self.tell_shell(Event::Switch { id, done: false });
            } else {
                self.activate(next);
            }
        }
        // Keys that nothing is held for.
        if self.is_cycle_over() {
            self.end_cycle(true);
        }
    }

    /// The next keys are for a program that has the keyboard, which could hear most of them anyway. It gets
    /// `shortcut-recorded`, with the keys, or without if the user pressed Escape.
    pub fn record_shortcut(&mut self, program: &str) -> Result<(), String> {
        if self.focus_of() != Some(program) || self.locked {
            return Err("it has to have the keyboard".into());
        }
        self.shortcuts.recording = Some(Recording { program: program.into(), held: BTreeSet::new() });
        Ok(())
    }

    fn focus_of(&self) -> Option<&str> {
        Some(self.layers.get(&self.focus?.0)?.name.as_str())
    }

    fn end_recording(&mut self, keys: Option<Chord>) {
        let Some(r) = self.shortcuts.recording.take() else { return };
        let body = keys.map_or(map([]), |k| map([("keys", k.to_string().as_str().into())]));
        self.shortcuts.posts.push((r.program, "shortcut-recorded", body));
    }

    /// Whether this key was for that.
    pub(super) fn record_key(&mut self, code: u32, pressed: bool) -> bool {
        let Some(r) = &self.shortcuts.recording else { return false };
        if self.locked || self.focus_of() != Some(&r.program) {
            self.end_recording(None);
            return false;
        }
        let is_modifier = key::MODIFIERS.contains(&code);
        if !pressed {
            // It may have gone down before.
            let r = self.shortcuts.recording.as_mut().filter(|r| r.held.contains(&code));
            let Some(r) = r else { return false };
            let was_alone = r.held.len() == 1;
            r.held.clear();
            if was_alone && key::SUPER.contains(&code) {
                self.end_recording(Some(Chord { held: SUPER, key: shortcuts::Key::Alone }));
            }
            return true;
        }
        if is_modifier {
            self.shortcuts.recording.iter_mut().for_each(|r| r.held.extend([code]));
        } else {
            let chord = Chord::new(self.held_for(code), code);
            self.end_recording(Some(chord).filter(|c| *c != Chord::new(0, key::ESCAPE)));
        }
        true
    }
}

fn number_on(code: u32) -> Option<usize> {
    Some(code.checked_sub(key::ONE)? as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wants(app: i64, id: &str, all: &[(&str, &str)]) -> Value {
        let one = |(i, (name, keys)): (usize, &(&str, &str))| {
            map([("number", (i as i64).into()), ("name", (*name).into()), ("keys", (*keys).into())])
        };
        let list = Value::List(all.iter().enumerate().map(one).collect());
        map([("app", app.into()), ("id", id.into()), ("name", id.into()), ("shortcuts", list)])
    }

    fn who(s: &Shortcuts, keys: &str) -> String {
        let keys = Chord::parse(keys).unwrap();
        match s.find(|k| k.meets(&keys)) {
            Some(Found::Own(id)) => id.into(),
            Some(Found::App(program, app, n)) => format!("{program} {app} {n}"),
            None => String::new(),
        }
    }

    #[test]
    fn order() {
        let mut s = Shortcuts::default();
        s.want("x11", false, &wants(1, "music", &[("play", "Super+Q"), ("next", "Ctrl+Alt+N"), ("bad", "N")])).unwrap();
        s.want("x11", false, &wants(2, "chat", &[("talk", "Ctrl+Alt+N"), ("none", "")])).unwrap();
        assert_eq!([who(&s, "Super+Q"), who(&s, "Ctrl+Alt+N"), who(&s, "N")], ["close", "x11 1 1", ""]);
        s.want("shell", true, &wants(0, "", &[("start:foot", "Ctrl+Alt+N")])).unwrap();
        assert_eq!(who(&s, "Ctrl+Alt+N"), "shell 0 0");
        // The user gives them to somebody else.
        let chosen = map([
            ("close", "".into()),
            ("app:chat/none", "Super+T".into()),
            ("app:chat/talk", "F9".into()),
            ("app:music/next", "".into()),
        ]);
        s.choose(Some(&chosen));
        assert_eq!([who(&s, "Super+Q"), who(&s, "Super+T"), who(&s, "F9")], ["x11 1 0", "x11 2 1", "x11 2 0"]);
        s.gone("shell");
        assert_eq!(who(&s, "Ctrl+Alt+N"), "");
        s.want("x11", false, &wants(1, "music", &[])).unwrap();
        assert_eq!(who(&s, "Super+Q"), "");
    }

    #[test]
    fn listed() {
        let mut s = Shortcuts::default();
        s.want("x11", false, &wants(1, "music", &[("play", "Super+Q"), ("next", "Alt+N")])).unwrap();
        s.want("shell", true, &wants(0, "", &[("start:foot", "Alt+F")])).unwrap();
        let v = s.list(0, "settings");
        let all = v.get("shortcuts").and_then(Value::list).unwrap();
        let taken: Vec<_> =
            all.iter().map(|a| (text(a, "id"), a.get("taken").and_then(Value::bool).unwrap())).collect();
        assert_eq!(taken, [("app:music/play".to_string(), true), ("app:music/next".to_string(), false)]);
        s.take_posts();
        s.want("x11", false, &wants(1, "music", &[])).unwrap();
        assert!(s.take_posts().iter().any(|p| p.0 == "settings" && p.1 == "shortcuts-changed"));
    }
}
