// SPDX-License-Identifier: MIT
//! The steps of the user on a picture, and the list of them below the common controls.
use crate::layers::Hidden;
use crate::marks::{Kind, Mark};
use crate::view::Rect;
use bw_app::symbols::Symbol;
use std::rc::Rc;

/// What a step did to a mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deed {
    New,
    Moved,
    Resized,
    Colored,
    Edited,
    Reshaped,
    Deleted,
}

struct Step {
    symbol: Symbol,
    name: String,
    /// Where that happened
    around: Option<Rect>,
    /// The mark that got another size
    resized: Option<usize>,
    /// All marks and the windows that are left out after it
    marks: Vec<Rc<Mark>>,
    hidden: Rc<Hidden>,
}

pub struct Steps {
    /// Never empty: the first one is the picture as it was.
    all: Vec<Step>,
    now: usize,
}

impl Steps {
    pub fn new(hidden: Rc<Hidden>) -> Steps {
        let (symbol, name) = (Symbol::Camera, "As it was".into());
        let start = Step { symbol, name, around: None, resized: None, marks: vec![], hidden };
        Steps { all: vec![start], now: 0 }
    }

    /// The marks are like that now, because of what happened to this one. What was undone is gone.
    pub fn add(&mut self, deed: Deed, at: usize, mark: &Mark, marks: &[Rc<Mark>]) {
        self.all.truncate(self.now + 1);
        // Each notch of the wheel would be a step.
        let resized = (deed == Deed::Resized).then_some(at);
        let hidden = self.all[self.now].hidden.clone();
        if resized.is_some() && self.all[self.now].resized == resized {
            self.all.pop();
        }
        let (symbol, name) = about(mark);
        let name = match deed {
            Deed::New => name,
            _ if matches!(mark, Mark::Text(_)) => format!("{deed:?} {name}"),
            _ => format!("{deed:?} {}", name.to_lowercase()),
        };
        self.all.push(Step { symbol, name, around: Some(mark.outline()), resized, marks: marks.to_vec(), hidden });
        self.now = self.all.len() - 1;
    }

    /// Other windows are left out now, because of what the user did to this one.
    pub fn add_windows(&mut self, symbol: Symbol, name: String, around: Option<Rect>, hidden: Rc<Hidden>) {
        self.all.truncate(self.now + 1);
        let marks = self.all[self.now].marks.clone();
        self.all.push(Step { symbol, name: short(&name, 26), around, resized: None, marks, hidden });
        self.now = self.all.len() - 1;
    }

    /// Undo or redo until this step, and the marks and left out windows after it.
    pub fn go(&mut self, to: usize) -> (Vec<Rc<Mark>>, Rc<Hidden>) {
        self.now = to.min(self.all.len() - 1);
        let step = &self.all[self.now];
        (step.marks.clone(), step.hidden.clone())
    }

    pub fn now(&self) -> usize {
        self.now
    }

    pub fn can_undo(&self) -> bool {
        self.now > 0
    }

    pub fn can_redo(&self) -> bool {
        self.now + 1 < self.all.len()
    }
}

fn about(mark: &Mark) -> (Symbol, String) {
    match mark {
        Mark::Pen { .. } => (Symbol::Pencil, "Drawing".into()),
        Mark::Shape { kind, .. } => {
            let (symbol, name) = kind.look();
            (symbol, name.into())
        }
        Mark::Pixels { .. } => (Symbol::Pixels, "Pixels".into()),
        Mark::Text(t) => {
            let text = t.text().split_whitespace().collect::<Vec<_>>().join(" ");
            (Symbol::Text, format!("“{}”", short(&text, 14)))
        }
    }
}

/// The first letters
pub fn short(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.into(),
    }
}

impl Kind {
    pub fn look(self) -> (Symbol, &'static str) {
        match self {
            Kind::Rectangle => (Symbol::Rectangle, "Rectangle"),
            Kind::Ellipse => (Symbol::Ellipse, "Ellipse"),
            Kind::Arrow => (Symbol::Arrow, "Arrow"),
            Kind::Line => (Symbol::Line, "Line"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Past,
    Now,
    Undone,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Look {
    /// The panel under the others
    Back,
    Row(Symbol, String, State),
    /// A window: its name, whether it is in the picture, and whether the pointer is there
    Window(String, bool, bool),
    /// A small picture of it
    Thumbnail(i64),
    /// Something to click, and whether it is on
    Switch(Symbol, bool),
    /// Around a mark, in this color
    Around(u32),
    /// Something to take a mark by, in the middle of this place
    Handle,
}

/// Something to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub look: Look,
    pub at: Rect,
    pub click: Option<Click>,
}

/// What a click on it does
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    /// Go to this step.
    Step(usize),
    /// Choose the place of this window.
    Choose(i64),
    /// Show it or leave it out.
    Toggle(i64),
    /// Leave out all others.
    Isolate(i64),
}

const GAP: i32 = 8;
const ROW: (i32, i32) = (230, 28);
/// The most rows at once.
const ROWS: usize = 10;

/// The first of `room` steps to show if there are `all`, with `now` as near to the middle as possible.
pub fn first(now: usize, all: usize, room: usize) -> usize {
    now.saturating_sub(room / 2).min(all.saturating_sub(room))
}

/// The list, below the row of buttons on this monitor, or above it if there is no room.
pub fn list(steps: &Steps, row: Rect, area: Rect, pointer: (i32, i32)) -> Vec<Item> {
    let from = first(steps.now, steps.all.len(), ROWS);
    let shown = steps.all.len().min(ROWS);
    let (w, h) = (ROW.0 + 12, shown as i32 * ROW.1 + 12);
    let below = row.bottom() + GAP;
    let y = if below + h <= area.bottom() { below } else { (row.y - GAP - h).max(area.y) };
    let back = Rect { x: (row.x + (row.w - w) / 2).clamp(area.x, (area.right() - w).max(area.x)), y, w, h };

    let mut items = vec![Item { look: Look::Back, at: back, click: None }];
    for (i, step) in steps.all.iter().enumerate().skip(from).take(shown) {
        let at = Rect { x: back.x + 6, y: back.y + 6 + (i - from) as i32 * ROW.1, w: ROW.0, h: ROW.1 };
        if let Some(around) = step.around.filter(|_| at.has(pointer)) {
            // Under the list.
            items.insert(0, Item { look: Look::Around(0xffff_ffff), at: around, click: None });
        }
        let state = match i.cmp(&steps.now) {
            std::cmp::Ordering::Less => State::Past,
            std::cmp::Ordering::Equal => State::Now,
            std::cmp::Ordering::Greater => State::Undone,
        };
        items.push(Item { look: Look::Row(step.symbol, step.name.clone(), state), at, click: Some(Click::Step(i)) });
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choosing_steps() {
        assert_eq!(first(0, 3, 8), 0);
        assert_eq!(first(2, 3, 8), 0);
        assert_eq!(first(10, 20, 8), 6);
        assert_eq!(first(19, 20, 8), 12);
    }

    #[test]
    fn steps() {
        let line = |x| Rc::new(Mark::Shape { kind: Kind::Line, width: 3, color: 0, from: (x, 0), to: (x, 9) });
        let mut s = Steps::new(Rc::default());
        let mut now = vec![line(1)];
        s.add(Deed::New, 0, &now[0], &now);
        now[0] = line(2);
        s.add(Deed::Moved, 0, &now[0], &now);
        let old = now.remove(0);
        s.add(Deed::Deleted, 0, &old, &now);
        assert_eq!(
            s.all.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["As it was", "Line", "Moved line", "Deleted line"]
        );
        assert!(!s.can_redo() && s.go(2).0.len() == 1 && s.can_redo() && s.can_undo());
        assert!(s.go(0).0.is_empty() && !s.can_undo());

        // The wheel makes only one step, and what was undone is gone.
        let now = s.go(1).0;
        s.add(Deed::Resized, 0, &now[0], &now);
        s.add(Deed::Resized, 0, &now[0], &now);
        assert_eq!((s.now, s.all.len()), (2, 3));
        s.go(9);
        assert_eq!(s.now, 2);

        // Windows and marks don't change each other.
        s.add_windows(Symbol::Eye, "Only one".into(), None, Rc::new([7].into()));
        s.add(Deed::Moved, 0, &now[0], &now);
        assert_eq!((s.go(3).0.len(), s.go(3).1.len(), s.go(4).1.len(), s.go(2).1.len()), (1, 1, 1, 0));
    }
}
