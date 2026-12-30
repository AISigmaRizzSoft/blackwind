// SPDX-License-Identifier: MIT
//! Unified widgets: ones with the same name, in any window of a program, are one and the same to the user. They show the
//! same text, value or state, have the same classes, and focusing one focuses all of them. Where the pointer is, and
//! what is pressed, stays with each.
//!
//! A window takes up what happened in another at its next event or layout, so whoever draws only has to lay out all of
//! them before looking which need painting.
use crate::colors::Hsv;
use crate::tree::{Id, Kind, Ui};
use crate::States;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

thread_local! {
    static GROUPS: RefCell<HashMap<String, Weak<RefCell<Group>>>> = Default::default();
    static STAMP: Cell<u64> = const { Cell::new(0) };
}

/// Later ones are larger.
fn stamp() -> u64 {
    STAMP.with(|s| {
        s.set(s.get() + 1);
        s.get()
    })
}

#[derive(Clone, Default)]
enum Content {
    #[default]
    None,
    Text(String),
    Field {
        text: String,
        preedit: (String, usize),
        cursor: usize,
        anchor: usize,
    },
    On(bool),
    Value(f64),
    Color(Hsv),
}

#[derive(Clone, Default)]
struct Shared {
    content: Content,
    classes: Vec<String>,
    disabled: bool,
}

#[derive(Default)]
struct Group {
    /// When it last changed.
    version: u64,
    shared: Shared,
    /// Set while it is focused: since when, and whether that shows.
    focus: Option<(u64, bool)>,
}

pub(crate) struct Member {
    id: Id,
    group: Rc<RefCell<Group>>,
    /// The version that this window has.
    seen: u64,
}

impl Ui {
    /// Make a widget one with all others of this name. It takes on what they have, unless it is the first.
    pub fn unify(&mut self, id: Id, name: &str) {
        self.sync();
        self.node(id);
        self.unified.retain(|m| m.id != id);
        let found = GROUPS.with_borrow_mut(|groups| {
            groups.retain(|_, g| g.strong_count() > 0);
            groups.get(name).and_then(Weak::upgrade)
        });
        match found {
            Some(group) => {
                self.unified.push(Member { id, group, seen: 0 });
                self.sync();
            }
            None => {
                let group = Rc::new(RefCell::new(Group::default()));
                GROUPS.with_borrow_mut(|groups| groups.insert(name.into(), Rc::downgrade(&group)));
                self.unified.push(Member { id, group, seen: 0 });
                self.publish(id);
                if self.focused() == Some(id) {
                    self.publish_focus(id, true);
                }
            }
        }
    }

    /// Whether another window has changed something that this one doesn't have yet.
    pub(crate) fn is_behind(&self) -> bool {
        self.unified.iter().any(|m| self.exists(m.id) && m.group.borrow().version != m.seen)
    }

    /// Tell the others what a widget is like now. [`Ui::sync`] has to come before whatever changed it, so that nothing
    /// old is told.
    pub(crate) fn publish(&mut self, id: Id) {
        if self.syncing || !self.unified.iter().any(|m| m.id == id) {
            return;
        }
        let node = self.node(id);
        let content = match &node.kind {
            Kind::Label { text, .. } => Content::Text(text.clone()),
            Kind::Entry(f) => {
                let (text, preedit) = (f.text.clone(), f.preedit.clone());
                Content::Field { text, preedit, cursor: f.cursor, anchor: f.anchor }
            }
            Kind::Switch { on } | Kind::Button { on, .. } => Content::On(*on),
            Kind::Slider { value, .. } => Content::Value(*value),
            Kind::Colors { hsv, .. } => Content::Color(*hsv),
            _ => Content::None,
        };
        let shared = Shared { content, classes: node.classes.clone(), disabled: !node.enabled() };
        for m in self.unified.iter_mut().filter(|m| m.id == id) {
            let mut group = m.group.borrow_mut();
            group.shared = shared.clone();
            group.version = stamp();
            m.seen = group.version;
        }
    }

    pub(crate) fn publish_focus(&mut self, id: Id, focused: bool) {
        if self.syncing {
            return;
        }
        let shows = self.show_focus;
        for m in self.unified.iter_mut().filter(|m| m.id == id) {
            let mut group = m.group.borrow_mut();
            group.version = stamp();
            group.focus = focused.then_some((group.version, shows));
            m.seen = group.version;
        }
    }

    /// Take up what happened in other windows.
    pub(crate) fn sync(&mut self) {
        if self.syncing || self.unified.is_empty() {
            return;
        }
        self.syncing = true;
        let mut members = std::mem::take(&mut self.unified);
        members.retain(|m| self.exists(m.id));
        for m in &mut members {
            let group = m.group.borrow();
            if group.version != m.seen {
                m.seen = group.version;
                let shared = group.shared.clone();
                drop(group);
                self.take_on(m.id, shared);
            }
        }
        self.unified = members;
        // Whichever was focused last. It may not be in this window's tree yet, so this is looked at every time.
        let wanted = self.unified.iter().filter_map(|m| m.group.borrow().focus.map(|(at, shows)| (at, shows, m.id)));
        match wanted.max_by_key(|w| w.0) {
            Some((_, shows, id)) if self.can_use(id) => {
                if self.focused() != Some(id) || self.show_focus != shows {
                    self.show_focus = shows;
                    self.focus(Some(id));
                }
            }
            Some(_) => {}
            None => {
                if self.focused().is_some_and(|f| self.unified.iter().any(|m| m.id == f)) {
                    self.focus(None);
                }
            }
        }
        self.syncing = false;
    }

    fn take_on(&mut self, id: Id, shared: Shared) {
        if self.node(id).classes != shared.classes {
            self.node_mut(id).classes = shared.classes;
            self.mark(id);
        }
        self.set_state(id, States::DISABLED, shared.disabled);
        // What is of another kind has nothing to take from this.
        match shared.content {
            Content::Text(new) => {
                if matches!(&self.node(id).kind, Kind::Label { text, .. } if *text != new) {
                    self.set_text(id, &new);
                }
            }
            Content::Field { text, preedit, cursor, anchor } => {
                let Kind::Entry(f) = &mut self.node_mut(id).kind else { return };
                (f.text, f.preedit, f.cursor, f.anchor) = (text, preedit, cursor, anchor);
                self.text_changed(id);
            }
            Content::On(new) => {
                if matches!(self.node(id).kind, Kind::Switch { .. } | Kind::Button { .. }) && self.is_on(id) != new {
                    self.set_on(id, new);
                }
            }
            Content::Value(to) => {
                self.set_value(id, to);
            }
            Content::Color(to) => {
                self.set_hsv(id, to);
            }
            Content::None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{Event, Fonts, Id, Key, Modifiers, Ui};
    use std::path::Path;

    fn window(fonts: &Fonts) -> (Ui, Id, Id, Id) {
        let mut ui = Ui::new(fonts.clone(), "Test");
        let (row, entry, other) = (ui.row(0.0), ui.entry("", ""), ui.button("Other"));
        ui.set_focusable(row, true);
        for id in [row, entry, other] {
            ui.add(ui.root(), id);
        }
        ui.unify(row, "row");
        ui.unify(entry, "entry");
        ui.layout(100.0, 100.0);
        (ui, row, entry, other)
    }

    #[test]
    fn one_in_all_windows() {
        let fonts = Fonts::in_folder(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../testing/fonts"));
        let (mut a, row_a, entry_a, other_a) = window(&fonts);
        let (mut b, row_b, entry_b, other_b) = window(&fonts);

        a.focus(Some(entry_a));
        a.event(Event::Text("hi".into()));
        assert!(b.needs_paint());
        b.layout(100.0, 100.0);
        assert_eq!((b.text_of(entry_b), b.focused()), ("hi", Some(entry_b)));

        // Going on in the other one.
        b.event(Event::Text("!".into()));
        b.set_class(row_b, "marked", true);
        a.layout(100.0, 100.0);
        assert_eq!(a.text_of(entry_a), "hi!");
        assert!(a.node(row_a).classes.iter().any(|c| c == "marked"));

        // To a widget that isn't unified: nothing is focused elsewhere.
        a.focus(Some(other_a));
        b.layout(100.0, 100.0);
        assert_eq!(b.focused(), None);
        b.focus(Some(other_b));
        b.focus(Some(row_b));
        a.layout(100.0, 100.0);
        assert_eq!(a.focused(), Some(row_a));
        // It takes the focus, but no keys.
        assert!(!a.event(Event::Key { key: Key::Enter, modifiers: Modifiers::default(), repeat: false }));

        // A window that comes later joins them.
        let (c, row_c, entry_c, _) = window(&fonts);
        assert_eq!((c.text_of(entry_c), c.focused()), ("hi!", Some(row_c)));
    }
}
