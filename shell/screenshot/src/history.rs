// SPDX-License-Identifier: MIT
//! The steps of the user on a picture, and the list of them below the common controls.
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
    /// The mark that it changed, and where that was.
    about: Option<(Deed, usize, Rect)>,
    /// All marks after it
    marks: Vec<Rc<Mark>>,
}

pub struct Steps {
    /// Never empty: the first one is the picture as it was.
    all: Vec<Step>,
    now: usize,
}

impl Steps {
    pub fn new() -> Steps {
        let start = Step { symbol: Symbol::Camera, name: "As it was".into(), about: None, marks: vec![] };
        Steps { all: vec![start], now: 0 }
    }

    /// The marks are like that now, because of what happened to this one. What was undone is gone.
    pub fn add(&mut self, deed: Deed, at: usize, mark: &Mark, marks: &[Rc<Mark>]) {
        self.all.truncate(self.now + 1);
        // Each notch of the wheel would be a step.
        let again = self.all[self.now].about.is_some_and(|(d, i, _)| (d, i) == (Deed::Resized, at));
        if deed == Deed::Resized && again {
            self.all.pop();
        }
        let (symbol, name) = about(mark);
        let name = match deed {
            Deed::New => name,
            _ if matches!(mark, Mark::Text(_)) => format!("{deed:?} {name}"),
            _ => format!("{deed:?} {}", name.to_lowercase()),
        };
        self.all.push(Step { symbol, name, about: Some((deed, at, mark.outline())), marks: marks.to_vec() });
        self.now = self.all.len() - 1;
    }

    /// Undo or redo until this step, and the marks after it.
    pub fn go(&mut self, to: usize) -> Vec<Rc<Mark>> {
        self.now = to.min(self.all.len() - 1);
        self.all[self.now].marks.clone()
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
            let short: String = text.chars().take(14).collect();
            let end = if short.len() < text.len() { "…" } else { "" };
            (Symbol::Text, format!("“{short}{end}”"))
        }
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
    /// The step that a click goes to
    pub step: Option<usize>,
}

const GAP: i32 = 8;
const ROW: (i32, i32) = (230, 28);
/// The most rows at once.
const ROWS: usize = 10;

/// The first of `room` steps to show if there are `all`, with `now` as near to the middle as possible.
fn first(now: usize, all: usize, room: usize) -> usize {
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

    let mut items = vec![Item { look: Look::Back, at: back, step: None }];
    for (i, step) in steps.all.iter().enumerate().skip(from).take(shown) {
        let at = Rect { x: back.x + 6, y: back.y + 6 + (i - from) as i32 * ROW.1, w: ROW.0, h: ROW.1 };
        if let Some((_, _, around)) = step.about.filter(|_| at.has(pointer)) {
            // Under the list.
            items.insert(0, Item { look: Look::Around(0xffff_ffff), at: around, step: None });
        }
        let state = match i.cmp(&steps.now) {
            std::cmp::Ordering::Less => State::Past,
            std::cmp::Ordering::Equal => State::Now,
            std::cmp::Ordering::Greater => State::Undone,
        };
        items.push(Item { look: Look::Row(step.symbol, step.name.clone(), state), at, step: Some(i) });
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
        let mut s = Steps::new();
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
        assert!(!s.can_redo() && s.go(2).len() == 1 && s.can_redo() && s.can_undo());
        assert!(s.go(0).is_empty() && !s.can_undo());

        // The wheel makes only one step, and what was undone is gone.
        let now = s.go(1);
        s.add(Deed::Resized, 0, &now[0], &now);
        s.add(Deed::Resized, 0, &now[0], &now);
        assert_eq!((s.now, s.all.len()), (2, 3));
        s.go(9);
        assert_eq!(s.now, 2);
    }
}
