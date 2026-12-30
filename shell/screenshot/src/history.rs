// SPDX-License-Identifier: MIT
//! An experiment: different ways to show what was done to a picture and to go back. F1 to F5 switch between them. They
//! all belong to the row of common controls below the chosen part.
use crate::label::BUTTON;
use crate::marks::Mark;
use crate::view::Rect;
use crate::Shot;
use bw_app::symbols::Symbol;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// Only undo and redo
    Buttons,
    /// All steps with their names
    List,
    /// Points between undo and redo, to drag along
    Line,
    /// Small pictures of the steps
    Strip,
    /// Not steps, but what is on the picture. Each can be hidden alone.
    Things,
}

impl Style {
    pub const ALL: [(Style, &'static str); 5] = [
        (Style::Buttons, "F1 Buttons"),
        (Style::List, "F2 List"),
        (Style::Line, "F3 Timeline"),
        (Style::Strip, "F4 Filmstrip"),
        (Style::Things, "F5 Things"),
    ];

    /// Has something that the button for the history shows and hides.
    pub fn has_panel(self) -> bool {
        matches!(self, Style::List | Style::Strip | Style::Things)
    }
}

/// What a click does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// This many steps are done, and the rest undone.
    Go(usize),
    /// Hide this mark, or show it again.
    Hide(usize),
    Style(Style),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Past,
    Now,
    /// Undone or hidden
    Off,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Look {
    /// The panel under the others
    Back,
    Row(Symbol, String, State),
    /// A point of the timeline
    Dot(State),
    /// The picture after this many steps, in this version of them
    Small(usize, u32, State),
    Label(String, State),
    /// Around what the pointer is on in the list
    Around,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub look: Look,
    pub at: Rect,
    pub act: Option<Act>,
}

const GAP: i32 = 8;
const ROW: (i32, i32) = (210, 28);
/// The most rows at once.
const ROWS: usize = 8;

fn about(mark: &Mark) -> (Symbol, String) {
    match mark {
        Mark::Pen { .. } => (Symbol::Pencil, "Drawing".into()),
        Mark::Shape { kind, .. } => {
            let (symbol, name) = kind.look();
            (symbol, name.into())
        }
        Mark::Pixels { .. } => (Symbol::Pixels, "Pixelated".into()),
        Mark::Text(t) => {
            let text = t.text().split_whitespace().collect::<Vec<_>>().join(" ");
            let short: String = text.chars().take(18).collect();
            let end = if short.len() < text.len() { "…" } else { "" };
            (Symbol::Text, if short.is_empty() { "Text".into() } else { format!("“{short}{end}”") })
        }
    }
}

/// The first of `room` steps to show if there are `all`, with `now` as near to the middle as possible.
pub fn first(now: usize, all: usize, room: usize) -> usize {
    now.saturating_sub(room / 2).min(all.saturating_sub(room))
}

/// How wide the timeline in the row is, in a screen as wide as that.
pub fn line_width(shot: &Shot, screen: i32) -> i32 {
    let points = shot.marks.len() + shot.undone.len() + 1;
    (points as i32 * 22 + 14).clamp(80, (screen - 5 * (BUTTON + 10)).clamp(80, 420))
}

/// The step at this place of the timeline.
pub fn at_line(shot: &Shot, line: Rect, x: i32) -> usize {
    let points = (shot.marks.len() + shot.undone.len() + 1) as i32;
    ((x - line.x) * points / line.w.max(1)).clamp(0, points - 1) as usize
}

/// All that the style shows besides the buttons. `row` is the common controls, `line` where the timeline is in it.
pub fn items(
    shot: &Shot,
    style: Style,
    panel: bool,
    (row, line): (Rect, Option<Rect>),
    area: Rect,
    pointer: (i32, i32),
    small: (i32, i32),
) -> Vec<Item> {
    let (now, all) = (shot.marks.len(), shot.marks.len() + shot.undone.len());
    let marks = || shot.marks.iter().chain(shot.undone.iter().rev());
    let step = |n: usize| match n {
        0 => (Symbol::Camera, "As it was".to_string()),
        n => marks().nth(n - 1).map(about).expect("there are that many"),
    };
    let state = |n: usize| match n.cmp(&now) {
        std::cmp::Ordering::Less => State::Past,
        std::cmp::Ordering::Equal => State::Now,
        std::cmp::Ordering::Greater => State::Off,
    };
    let item = |look, at, act| Item { look, at, act };
    // Below the row, or above it if there is no room.
    let place = |w: i32, h: i32| {
        let below = row.bottom() + GAP;
        let y = if below + h <= area.bottom() { below } else { (row.y - GAP - h).max(area.y) };
        Rect { x: (row.x + (row.w - w) / 2).clamp(area.x, (area.right() - w).max(area.x)), y, w, h }
    };
    // Rows in a panel, and the marks that they are about.
    let rows = |rows: Vec<(Look, Act, Option<&Mark>)>| {
        let back = place(ROW.0 + 12, rows.len() as i32 * ROW.1 + 12);
        let mut items = vec![item(Look::Back, back, None)];
        for (i, (look, act, mark)) in rows.into_iter().enumerate() {
            let at = Rect { x: back.x + 6, y: back.y + 6 + i as i32 * ROW.1, w: ROW.0, h: ROW.1 };
            if let Some(m) = mark.filter(|_| at.has(pointer)) {
                items.insert(0, item(Look::Around, m.bounds(), None));
            }
            items.push(item(look, at, Some(act)));
        }
        items
    };

    let mut items = match style {
        Style::List if panel => {
            let from = first(now, all + 1, ROWS);
            let steps = (from..=all).take(ROWS).map(|n| {
                let (symbol, name) = step(n);
                (Look::Row(symbol, name, state(n)), Act::Go(n), n.checked_sub(1).and_then(|n| marks().nth(n)))
            });
            rows(steps.collect())
        }
        Style::Things if panel => {
            // What is in front comes first.
            let things = shot.marks.iter().enumerate().rev().take(ROWS).map(|(i, m)| {
                let (symbol, name) = about(m);
                let state = if shot.hidden.contains(&i) { State::Off } else { State::Past };
                (Look::Row(symbol, name, state), Act::Hide(i), Some(m))
            });
            let things = things.collect::<Vec<_>>();
            if things.is_empty() {
                let at = place(ROW.0 + 12, ROW.1 + 12);
                vec![item(Look::Back, at, None), item(Look::Label("Nothing on it yet".into(), State::Past), at, None)]
            } else {
                rows(things)
            }
        }
        Style::Strip if panel => {
            let room = ((area.w - 40) / (small.0 + GAP)).max(1) as usize;
            let from = first(now, all + 1, room);
            let shown = (all + 1 - from).min(room);
            let back = place(shown as i32 * (small.0 + GAP) + GAP, small.1 + 2 * GAP);
            let mut items = vec![item(Look::Back, back, None)];
            items.extend((from..from + shown).map(|n| {
                let x = back.x + GAP + (n - from) as i32 * (small.0 + GAP);
                let at = Rect { x, y: back.y + GAP, w: small.0, h: small.1 };
                item(Look::Small(n, shot.version, state(n)), at, Some(Act::Go(n)))
            }));
            items
        }
        Style::Line => line.map_or(vec![], |line| {
            let points = all as i32 + 1;
            let mut items = vec![item(Look::Back, line, None)];
            items.extend((0..points).map(|n| {
                let x = line.x + n * line.w / points;
                let at = Rect { x, w: line.x + (n + 1) * line.w / points - x, ..line };
                item(Look::Dot(state(n as usize)), at, Some(Act::Go(n as usize)))
            }));
            if line.has(pointer) {
                let n = at_line(shot, line, pointer.0);
                let (w, h) = (150, 28);
                let x =
                    (items[n + 1].at.x + items[n + 1].at.w / 2 - w / 2).clamp(area.x, (area.right() - w).max(area.x));
                let at = Rect { x, y: (line.y - GAP - h).max(area.y), w, h };
                items.extend([item(Look::Back, at, None), item(Look::Label(step(n).1, State::Past), at, None)]);
            }
            items
        }),
        _ => vec![],
    };

    // Only for the experiment: which one this is.
    let (w, h) = (104, 28);
    let x = area.x + (area.w - Style::ALL.len() as i32 * w) / 2;
    let bar = Rect { x: x - 6, y: area.y + 8, w: Style::ALL.len() as i32 * w + 12, h: h + 12 };
    items.push(item(Look::Back, bar, None));
    items.extend(Style::ALL.iter().enumerate().map(|(i, (s, name))| {
        let at = Rect { x: x + i as i32 * w, y: bar.y + 6, w, h };
        item(
            Look::Label(name.to_string(), if *s == style { State::Now } else { State::Past }),
            at,
            Some(Act::Style(*s)),
        )
    }));
    items
}

#[cfg(test)]
mod tests {
    #[test]
    fn choosing_steps() {
        assert_eq!(super::first(0, 3, 8), 0);
        assert_eq!(super::first(2, 3, 8), 0);
        assert_eq!(super::first(10, 20, 8), 6);
        assert_eq!(super::first(19, 20, 8), 12);
    }
}
