// SPDX-License-Identifier: MIT
//! Takes pictures of the screen for the user.
//!
//!     bw-screenshot
//!
//! It is always there, but has windows only while it is used. The compositor says when the user wants a picture, which
//! needs the `screenshot` grant. The screen stands still then, on every monitor, and the user chooses a part
//! to save or copy, which can go from one monitor to the next, or a window. Saving asks `bw-files` where to.
mod history;
mod label;
mod marks;
mod view;

use bw_app::keyboard::Keyboard;
use bw_app::settings::ACCENTS;
use bw_app::symbols::Symbol;
use bw_app::{map, Key, Settings, Value};
use bw_native::monitors::Monitors;
use bw_native::{Display, Event, Kind, Level, Outgoing, Shape, Shell};
use bwbus::{Bus, Call};
use bwos::{Access, SharedMemory};
use history::{Act, Item, Look, State, Style};
use label::{Labels, BUTTON};
use marks::{Kind as Figure, Mark, Text};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Error, Result};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};
use view::{Hold, Picture, Rect};

/// How thick lines can be, how large letters, and how wide the squares that hide something.
const WIDTHS: std::ops::RangeInclusive<u32> = 1..=96;
const LETTERS: std::ops::RangeInclusive<u32> = 10..=96;
const SQUARES: std::ops::RangeInclusive<u32> = 4..=96;
/// A pointer that moves less than this while a button is down is a click.
const STILL: i32 = 5;
/// When a key that is held types again, and how often.
const REPEAT_DELAY: Duration = Duration::from_millis(500);
const REPEAT_EVERY: Duration = Duration::from_millis(33);
/// The color of what can't be used now.
const OFF: u32 = 0xff5b_5866;
const LEFT_BUTTON: u32 = 1;
const PNG: &str = "image/png";

/// A monitor, and what it showed, darker.
struct Monitor {
    /// Where it is on the screen.
    area: Rect,
    /// With what was drawn on it, darker too.
    dark: Picture,
    /// One more whenever something is drawn on it.
    version: u32,
}

/// What the user is working on. Positions are on the screen.
struct Shot {
    /// The screen as it was.
    clean: Picture,
    /// The same with what was put on it.
    whole: Picture,
    marks: Vec<Mark>,
    /// Those that were undone, the last one first.
    undone: Vec<Mark>,
    /// What was undone before the last one began, in case that comes to nothing.
    spare: Vec<Mark>,
    /// Which of them can't be seen.
    hidden: BTreeSet<usize>,
    /// One more whenever there are other steps.
    version: u32,
    /// The same without the last one, while that still changes.
    before: Option<Picture>,
    /// Where windows are, front to back.
    windows: Vec<Rect>,
    /// Where the pointer was.
    pointer: (i32, i32),
    monitors: Vec<Monitor>,
    /// The one that had the pointer.
    first: usize,
    part: Option<Rect>,
}

impl Shot {
    /// Begin something new. With `changes`, it can be another one until [`Shot::finish`].
    fn put(&mut self, mark: Mark, changes: bool) {
        self.before = changes.then(|| self.whole.clone());
        mark.put_on(&mut self.whole);
        self.shade(mark.bounds());
        self.hidden.retain(|i| *i < self.marks.len());
        self.spare = std::mem::take(&mut self.undone);
        self.version += 1;
        self.marks.push(mark);
    }

    /// Do something to the last one.
    fn change(&mut self, how: impl FnOnce(&mut Mark)) {
        let (Some(mark), Some(before)) = (self.marks.last_mut(), &self.before) else { return };
        let old = mark.bounds();
        self.whole.show(before, old, (0, 0));
        how(mark);
        mark.put_on(&mut self.whole);
        let all = old.with(mark.bounds());
        self.shade(all);
    }

    fn finish(&mut self) {
        self.before = None;
        self.version += 1;
    }

    /// The pen went here, from where it was.
    fn draw_to(&mut self, to: (i32, i32)) {
        let Some(Mark::Pen { width, color, points }) = self.marks.last_mut() else { return };
        let from = *points.last().expect("it began somewhere");
        points.push(to);
        self.whole.line(from, to, *width, *color);
        let around = Rect::between(from, to).grown(*width as i32 / 2 + 2);
        self.shade(around);
    }

    /// The window here, or the monitor if there is none, and whether it is a window.
    fn target(&self, at: (i32, i32)) -> Option<(Rect, bool)> {
        let window =
            self.windows.iter().find(|w| w.has(at)).and_then(|w| self.whole.whole().overlap(*w)).map(|w| (w, true));
        window.or_else(|| self.monitors.iter().map(|m| m.area).find(|a| a.has(at)).map(|a| (a, false)))
    }

    /// What is on the darker monitors, again for this part of the screen.
    fn shade(&mut self, part: Rect) {
        for m in &mut self.monitors {
            let at = (m.area.x, m.area.y);
            if m.area.overlap(part).is_some() {
                m.dark.shade(&self.whole, part.from(at), at);
                m.version += 1;
            }
        }
    }

    /// Take the last one back as if it had never begun.
    fn discard(&mut self) {
        self.finish();
        self.marks.pop();
        self.undone = std::mem::take(&mut self.spare);
        self.again();
    }

    /// Undo or redo until this many are done.
    fn go(&mut self, to: usize) {
        self.before = None;
        let to = to.min(self.marks.len() + self.undone.len());
        if to == self.marks.len() {
            return;
        }
        while self.marks.len() > to {
            self.undone.extend(self.marks.pop());
        }
        while self.marks.len() < to {
            self.marks.extend(self.undone.pop());
        }
        self.again();
    }

    fn step(&mut self, by: isize) {
        self.go(self.marks.len().saturating_add_signed(by));
    }

    fn hide(&mut self, at: usize) {
        if !self.hidden.remove(&at) {
            self.hidden.insert(at);
        }
        self.version += 1;
        self.again();
    }

    /// Put all of them on it again.
    fn again(&mut self) {
        self.whole = self.clean.clone();
        let seen = self.marks.iter().enumerate().filter(|(i, _)| !self.hidden.contains(i));
        seen.for_each(|(_, m)| m.put_on(&mut self.whole));
        self.shade(self.whole.whole());
    }

    /// Small pictures of the part after each step.
    fn small(&self, size: (i32, i32)) -> Vec<Picture> {
        let Some(part) = self.part else { return vec![] };
        let mut p = self.clean.clone();
        let mut all = vec![p.small(part, size)];
        for (i, m) in self.marks.iter().chain(self.undone.iter().rev()).enumerate() {
            if !self.hidden.contains(&i) {
                m.put_on(&mut p);
            }
            all.push(p.small(part, size));
        }
        all
    }
}

/// The window that covers one monitor.
struct Window {
    id: u32,
    /// It shows something else than it should.
    stale: bool,
    /// What it showed when it was last drawn.
    drawn: Option<Shows>,
}

/// What is on a window.
#[derive(PartialEq)]
struct Shows {
    /// The part, whether it is as bright as before, and whether it can be taken by its handles
    part: Option<(Rect, bool, bool)>,
    /// Of the pixels
    version: u32,
    buttons: Vec<(Symbol, u32, Rect)>,
    /// The name of a button
    name: Option<(&'static str, Rect)>,
    cursor: Option<Rect>,
    history: Vec<Item>,
}

/// Where the buttons are.
#[derive(Default)]
struct Places {
    buttons: Vec<(Button, Rect)>,
    /// The common controls below the part
    row: Option<Rect>,
    /// The timeline, if it is in that
    line: Option<Rect>,
}

struct Open {
    shot: Shot,
    /// One for each monitor, in the same order.
    windows: Vec<Window>,
    hold: Option<Hold>,
    /// The button that went down, until it goes up.
    pressed: Option<Button>,
    pointer: (i32, i32),
    /// Not [`Button::Save`] or [`Button::Copy`].
    tool: Button,
    /// The pointer moved since the last mark was drawn. Once for each picture is enough.
    lags: bool,
    /// The last mark is a text that the user is writing.
    writes: bool,
    /// The key that types again and when, if it is still down.
    held: Option<(u32, Instant)>,
    /// What is on the screen of the history.
    history: Vec<Item>,
    /// The small pictures, and the part and version that they are of.
    small: (Option<(Rect, u32)>, Vec<Picture>),
    /// The button went down on the timeline, which is here.
    scrubs: Option<Rect>,
}

impl Open {
    fn changed(&mut self) {
        self.windows.iter_mut().for_each(|w| w.stale = true);
    }

    /// Draw the last mark up to where the pointer is.
    fn catch_up(&mut self) {
        if !std::mem::take(&mut self.lags) {
            return;
        }
        let here = self.pointer;
        self.shot.change(|m| {
            if let Mark::Shape { to, .. } | Mark::Pixels { to, .. } = m {
                *to = here;
            }
        });
        self.changed();
    }

    /// What a click would choose, if that would choose something.
    fn target(&self) -> Option<(Rect, bool)> {
        let is_free = self.shot.part.is_none() && self.hold.is_none();
        is_free.then(|| self.shot.target(self.pointer)).flatten()
    }

    /// What a click on the history does here, or only that there is something of it.
    fn on_history(&self) -> Option<Option<Act>> {
        let mut here = self.history.iter().rev().filter(|i| i.look != Look::Around && i.at.has(self.pointer));
        here.next().map(|i| i.act)
    }

    fn stop_writing(&mut self) {
        self.held = None;
        if !std::mem::take(&mut self.writes) {
            return;
        }
        let is_empty = matches!(self.shot.marks.last(), Some(Mark::Text(t)) if t.is_empty());
        if is_empty {
            self.shot.discard();
        }
        self.shot.finish();
        self.changed();
    }

    /// Where on the screen this is, if the window is ours.
    fn on_screen(&self, window: u32, (x, y): (i32, i32)) -> Option<(i32, i32)> {
        let at = self.windows.iter().position(|w| w.id == window)?;
        let area = self.shot.monitors[at].area;
        Some((area.x + x, area.y + y))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
    Move,
    Draw,
    Text,
    Shape,
    Pixelate,
    Undo,
    Redo,
    History,
    Save,
    Copy,
}

/// From top to bottom.
const TOOLS: [Button; 5] = [Button::Move, Button::Draw, Button::Text, Button::Shape, Button::Pixelate];

impl Button {
    /// With what the shape tool draws.
    fn look(self, figure: Figure) -> (Symbol, &'static str) {
        match self {
            Button::Move => (Symbol::Move, "Move"),
            Button::Draw => (Symbol::Pencil, "Draw"),
            Button::Text => (Symbol::Text, "Text"),
            Button::Shape => figure.look(),
            Button::Pixelate => (Symbol::Pixels, "Pixelate"),
            Button::Undo => (Symbol::Undo, "Undo"),
            Button::Redo => (Symbol::Redo, "Redo"),
            Button::History => (Symbol::History, "History"),
            Button::Save => (Symbol::Save, "Save"),
            Button::Copy => (Symbol::Clipboard, "Copy"),
        }
    }
}

/// What the pointer looks like: a shape, or something with this size.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pointer {
    Shape(Shape),
    Ring(u32),
    Bar(u32),
    Square(u32),
}

/// What the tools do, which the wheel and further clicks on them change.
struct Sizes {
    /// Of lines
    width: u32,
    letters: u32,
    squares: u32,
    figure: Figure,
}

struct Tool {
    bus: Bus,
    display: Display,
    monitors: Monitors,
    labels: Labels,
    accent: u32,
    open: Option<Open>,
    shape: Pointer,
    keyboard: Keyboard,
    sizes: Sizes,
    /// Which locks are on, for typing.
    locks: u32,
    /// Turns of the wheel that didn't make a notch yet.
    turned: i32,
    /// Those that the user is choosing a file for.
    saving: BTreeMap<i64, Shot>,
    asked: i64,
    /// How to show the history, if at all, and whether its panel is there.
    style: Option<Style>,
    panel: bool,
    /// What was copied, and its number.
    copied: (u32, Rc<Vec<u8>>),
    outgoing: Outgoing,
}

/// The color of the chosen tool: the accent, lighter and with its hue a little further toward cyan.
fn selected(accent: u32) -> u32 {
    let [r, g, b] = [16, 8, 0].map(|shift| (accent >> shift & 0xff) as f32 / 255.0);
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let (light, range) = ((most + least) / 2.0, most - least);
    let hue = match range {
        0.0 => 0.0,
        _ if most == r => 60.0 * (g - b) / range,
        _ if most == g => 60.0 * (b - r) / range + 120.0,
        _ => 60.0 * (r - g) / range + 240.0,
    };
    let full = if range == 0.0 { 0.0 } else { range / (1.0 - (2.0 * light - 1.0).abs()) };
    let (hue, light) = ((hue - 8.0).rem_euclid(360.0), (light + 0.08).min(0.9));
    let chroma = (1.0 - (2.0 * light - 1.0).abs()) * full;
    let part = |n: f32| {
        let k = (n + hue / 30.0) % 12.0;
        let v = light - chroma / 2.0 * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0);
        (v * 255.0).round().clamp(0.0, 255.0) as u32
    };
    0xff00_0000 | part(0.0) << 16 | part(8.0) << 8 | part(4.0)
}

/// The user's accent color, as pixels have it.
fn accent(settings: &Settings) -> u32 {
    let named = ACCENTS.iter().find(|(name, _)| *name == settings.accent).map(|(_, color)| *color);
    let color = named.unwrap_or(if settings.accent.starts_with('#') { &settings.accent } else { ACCENTS[0].1 });
    0xff00_0000 | u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0x8b6cff)
}

impl Tool {
    /// The screen as it is now.
    fn take(&mut self) -> Result<Shot> {
        let (about, handles) = self.bus.call("compositor", "screenshot", map([]), &[])?;
        let number = |key: &str| about.get(key).and_then(Value::int).and_then(|n| i32::try_from(n).ok()).unwrap_or(0);
        let (w, h) = (number("width"), number("height"));
        let handle = handles.into_iter().next().ok_or_else(|| Error::other("the compositor sent no picture"))?;
        let memory = SharedMemory::open(handle, Access::ReadOnly)?;
        let mut whole = Picture::empty(w, h);
        if whole.pixels.is_empty() || memory.words() < whole.pixels.len() {
            return Err(Error::other("the compositor sent a part of a picture"));
        }
        memory.copy_out(0, &mut whole.pixels);
        whole.pixels.iter_mut().for_each(|p| *p |= 0xff00_0000);
        let pointer = (number("x"), number("y"));
        let first = self.monitors.at(pointer.0, pointer.1);
        let place = |w: &Value| {
            let number = |key: &str| i32::try_from(w.get(key).and_then(Value::int)?).ok();
            Some(Rect { x: number("x")?, y: number("y")?, w: number("width")?, h: number("height")? })
        };
        let windows = about.get("windows").and_then(Value::list).unwrap_or_default().iter().filter_map(place).collect();
        let areas = self.monitors.all().iter().map(|m| {
            let (x, y, w, h) = m.place();
            Rect { x, y, w, h }
        });
        let monitors = areas
            .filter(|a| whole.whole().overlap(*a) == Some(*a))
            .map(|area| Monitor { area, dark: whole.cut(area).darker(), version: 0 })
            .collect::<Vec<_>>();
        if monitors.is_empty() {
            return Err(Error::other("the picture doesn't fit the monitors"));
        }
        let first = first.min(monitors.len() - 1);
        let clean = whole.clone();
        Ok(Shot {
            clean,
            whole,
            marks: vec![],
            undone: vec![],
            spare: vec![],
            hidden: BTreeSet::new(),
            version: 0,
            before: None,
            windows,
            pointer,
            monitors,
            first,
            part: None,
        })
    }

    fn open(&mut self, shot: Shot) -> Result<()> {
        self.accent = accent(&Settings::load());
        let mut windows = vec![];
        for (i, m) in shot.monitors.iter().enumerate() {
            let id = self.display.create("Screenshot", m.area.w as u32, m.area.h as u32)?;
            let (x, y) = (m.area.x, m.area.y);
            let keyboard = i == shot.first;
            self.display.place(id, Shell { level: Level::Overlay, x, y, keyboard, hides: 0, held: false })?;
            windows.push(Window { id, stale: true, drawn: None });
        }
        let pointer = shot.pointer;
        let (hold, pressed, held, tool) = (None, None, None, Button::Move);
        self.open = Some(Open {
            shot,
            windows,
            hold,
            pressed,
            pointer,
            tool,
            lags: false,
            writes: false,
            held,
            history: vec![],
            small: (None, vec![]),
            scrubs: None,
        });
        Ok(())
    }

    fn close(&mut self) -> Result<Option<Shot>> {
        let Some(mut open) = self.open.take() else { return Ok(None) };
        open.stop_writing();
        open.shot.pointer = open.pointer;
        for w in &open.windows {
            self.display.destroy(w.id)?;
        }
        self.shape = Pointer::Shape(Shape::Arrow);
        self.turned = 0;
        Ok(Some(open.shot))
    }

    /// Where the buttons are: Save and Copy below the part, the tools left of it. Inside of it if there is no room.
    fn places(shot: &Shot, style: Option<Style>) -> Places {
        const GAP: i32 = 10;
        let Some(p) = shot.part else { return Places::default() };
        // The monitor that has this point of the part.
        let on = |point: (i32, i32)| {
            let monitors = &shot.monitors;
            let under = monitors.iter().find(|m| m.area.has(point));
            let area = under.or_else(|| monitors.iter().find(|m| m.area.overlap(p).is_some()));
            area.unwrap_or(&monitors[shot.first]).area
        };

        // As many as that in a row.
        let long = |n: usize| n as i32 * (BUTTON + GAP) - GAP;
        let area = on((p.x + p.w / 2, p.bottom() - 1));
        // The common controls. None is where the timeline goes.
        let mut row = vec![Some(Button::Save), Some(Button::Copy)];
        if let Some(style) = style {
            let middle = match style {
                Style::Line => vec![Some(Button::Undo), None, Some(Button::Redo)],
                _ if style.has_panel() => vec![Some(Button::Undo), Some(Button::Redo), Some(Button::History)],
                _ => vec![Some(Button::Undo), Some(Button::Redo)],
            };
            row.splice(0..0, middle);
        }
        let wide = |b: &Option<Button>| b.map_or(history::line_width(shot, area.w), |_| BUTTON);
        let all = row.iter().map(|b| wide(b) + GAP).sum::<i32>() - GAP;
        let x = (p.x + (p.w - all) / 2).clamp(area.x, (area.right() - all).max(area.x));
        let below = p.bottom() + GAP;
        let y = if below + BUTTON <= area.bottom() { below } else { (p.bottom() - GAP - BUTTON).max(area.y) };
        let at = |x, y| Rect { x, y, w: BUTTON, h: BUTTON };
        let (mut buttons, mut line, mut next) = (vec![], None, x);
        for b in &row {
            let place = Rect { w: wide(b), ..at(next, y) };
            next = place.right() + GAP;
            match b {
                Some(b) => buttons.push((*b, place)),
                None => line = Some(place),
            }
        }
        let commons = buttons.len();
        let mut row = Rect { w: all, ..at(x, y) };

        let high = long(TOOLS.len());
        let area = on((p.x, p.y + p.h / 2));
        let left = p.x - GAP - BUTTON;
        let x = if left >= area.x { left } else { p.x + GAP };
        let y = (p.y + (p.h - high) / 2).clamp(area.y, (area.bottom() - high).max(area.y));
        buttons.extend(TOOLS.iter().enumerate().map(|(i, tool)| (*tool, at(x, y + i as i32 * (BUTTON + GAP)))));
        // In a corner of the screen, both can be in the same place.
        let tools = Rect { h: high, ..at(x, y) };
        if let Some(both) = tools.overlap(row) {
            let by = both.w + GAP;
            let commons = buttons[..commons].iter_mut().map(|(_, r)| r);
            commons.chain(&mut line).chain([&mut row]).for_each(|r| r.x += by);
        }
        Places { buttons, row: Some(row), line }
    }

    /// The name of the button under the pointer, and where to show it: away from the part if there is room.
    fn name(&mut self, open: &Open, buttons: &[(Button, Rect)]) -> Option<(&'static str, Rect)> {
        const GAP: i32 = 8;
        let (button, r) = buttons.iter().find(|(_, r)| r.has(open.pointer))?;
        let area = open.shot.monitors.iter().map(|m| m.area).find(|a| a.has(open.pointer))?;
        let name = button.look(self.sizes.figure).1;
        let (w, h) = { (self.labels.name(name).w, self.labels.name(name).h) };
        let (x, y) = if TOOLS.contains(button) {
            let left = r.x - GAP - w;
            (if left >= area.x { left } else { r.right() + GAP }, r.y + (r.h - h) / 2)
        } else {
            let below = r.bottom() + GAP;
            (r.x + (r.w - w) / 2, if below + h <= area.bottom() { below } else { r.y - GAP - h })
        };
        Some((name, Rect { x: x.clamp(area.x, (area.right() - w).max(area.x)), y, w, h }))
    }

    fn draw(&mut self) -> Result<()> {
        let Some(mut open) = self.open.take() else { return Ok(()) };
        open.catch_up();
        // They would be in the way while the part changes.
        let places = if open.hold.is_none() { Self::places(&open.shot, self.style) } else { Places::default() };
        open.history = self.history(&mut open, &places);
        let buttons = places.buttons;
        let name = self.name(&open, &buttons);
        // Without a part, the one that a click would choose. Only the move tool takes hold of it.
        let part = open.shot.part.map(|p| (p, true, open.tool == Button::Move));
        let part = part.or(open.target().map(|(t, is_window)| (t, is_window, false)));
        let cursor = match open.shot.marks.last() {
            Some(Mark::Text(t)) if open.writes => Some(t.cursor()),
            _ => None,
        };
        for (i, (w, m)) in open.windows.iter_mut().zip(&open.shot.monitors).enumerate() {
            if !w.stale {
                continue;
            }
            let corner = (m.area.x, m.area.y);
            let buttons = buttons.iter().filter(|(_, at)| m.area.overlap(*at).is_some()).map(|(button, at)| {
                let color = match button {
                    Button::Undo if open.shot.marks.is_empty() => OFF,
                    Button::Redo if open.shot.undone.is_empty() => OFF,
                    Button::History if self.panel => selected(self.accent),
                    _ if *button == open.tool => selected(self.accent),
                    _ => self.accent,
                };
                (button.look(self.sizes.figure).0, color, at.from(corner))
            });
            let shows = Shows {
                // With room for the handles.
                part: part
                    .filter(|(p, ..)| m.area.grown(8).overlap(*p).is_some())
                    .map(|(p, b, h)| (p.from(corner), b, h)),
                version: m.version,
                buttons: buttons.collect(),
                name: name.filter(|(_, at)| m.area.overlap(*at).is_some()).map(|(n, at)| (n, at.from(corner))),
                cursor: cursor.map(|c| c.from(corner)),
                history: (open.history.iter().filter(|i| m.area.overlap(i.at).is_some()))
                    .map(|i| Item { at: i.at.from(corner), ..i.clone() })
                    .collect(),
            };
            let hint = open.shot.part.is_none() && i == open.shot.first;
            // Drawing a whole monitor again for nothing would slow down the others.
            if w.drawn.as_ref() == Some(&shows) {
                w.stale = false;
                continue;
            }
            let mut frame = m.dark.clone();
            if let Some((part, is_bright, handles)) = shows.part {
                if is_bright {
                    frame.show(&open.shot.whole, part, corner);
                }
                frame.frame(part, self.accent, handles);
            }
            if let Some(cursor) = shows.cursor {
                frame.fill(cursor, self.accent);
            }
            for (symbol, color, at) in &shows.buttons {
                frame.put(self.labels.button(*symbol, *color), (at.x, at.y));
            }
            for Item { look, at, .. } in &shows.history {
                let (corner, size) = ((at.x, at.y), (at.w, at.h));
                match look {
                    Look::Back => frame.put(self.labels.back(at.w, at.h), corner),
                    Look::Row(symbol, text, state) => {
                        frame.put(self.labels.row(Some(*symbol), text, *state, self.accent, size), corner);
                    }
                    Look::Label(text, state) => {
                        frame.put(self.labels.row(None, text, *state, self.accent, size), corner);
                    }
                    Look::Dot(state) => {
                        let middle = (at.x + at.w / 2, at.y + at.h / 2);
                        let (width, color) = match state {
                            State::Past => (8, self.accent),
                            State::Now => (16, 0xffff_ffff),
                            State::Off => (8, OFF),
                        };
                        frame.line(middle, middle, width, color);
                    }
                    Look::Small(n, _, state) => {
                        let Some(small) = open.small.1.get(*n) else { continue };
                        if *state == State::Off {
                            frame.put(&small.darker(), corner);
                        } else {
                            frame.put(small, corner);
                        }
                        if *state == State::Now {
                            frame.frame(*at, self.accent, false);
                        }
                    }
                    Look::Around => frame.frame(*at, 0xffff_ffff, false),
                }
            }
            if let Some((name, at)) = shows.name {
                frame.put(self.labels.name(name), (at.x, at.y));
            }
            if hint {
                let hint = self.labels.hint("Click a window, or drag over an area\nEsc to cancel");
                frame.put(hint, ((frame.w - hint.w) / 2, (frame.h - hint.h) / 2));
            }
            w.stale = !self.display.draw(w.id, &frame.pixels)?;
            if !w.stale {
                // One with the hint has to be drawn again once it goes.
                w.drawn = (!hint).then_some(shows);
            }
        }
        self.open = Some(open);
        Ok(())
    }

    /// All that shows the history.
    fn history(&mut self, open: &mut Open, places: &Places) -> Vec<Item> {
        let (Some(style), Some(part), Some(row)) = (self.style, open.shot.part, places.row) else { return vec![] };
        // It keeps the shape of the part.
        let scale = (112.0 / part.w as f32).min(70.0 / part.h as f32);
        let size = |of: i32| ((of as f32 * scale) as i32).max(8);
        let size = (size(part.w), size(part.h));
        let key = Some((part, open.shot.version));
        if style == Style::Strip && open.shot.before.is_none() && open.small.0 != key {
            open.small = (key, open.shot.small(size));
        }
        let monitors = &open.shot.monitors;
        let area = monitors.iter().map(|m| m.area).find(|a| a.has((row.x, row.y)));
        let area = area.unwrap_or(monitors[open.shot.first].area);
        history::items(&open.shot, style, self.panel, (row, places.line), area, open.pointer, size)
    }

    /// Show the history in this way, or not at all if it is so already.
    fn show_history(&mut self, style: Style) {
        self.style = (self.style != Some(style)).then_some(style);
        self.panel = true;
        self.open.iter_mut().for_each(Open::changed);
    }

    /// What a button that goes down here takes hold of, if not of a button on the screen.
    fn hold_at(open: &Open) -> Hold {
        match open.tool {
            Button::Move => Hold::at(open.shot.part, open.pointer),
            // The others work anywhere.
            _ => Hold::Draw,
        }
    }

    /// Make the pointer look like what a press would do.
    fn show_pointer(&mut self) -> Result<()> {
        let Some(open) = self.open.take() else { return Ok(()) };
        let buttons = Self::places(&open.shot, self.style).buttons;
        let hold = open.hold.or_else(|| {
            let on_button = buttons.iter().any(|(_, r)| r.has(open.pointer)) || open.on_history().is_some();
            (!on_button).then(|| Self::hold_at(&open))
        });
        let tool = open.tool;
        self.open = Some(open);
        let pointer = match hold {
            Some(Hold::Draw) => match tool {
                Button::Text => Pointer::Bar(self.sizes.letters),
                Button::Pixelate => Pointer::Square(self.sizes.squares),
                _ => Pointer::Ring(self.sizes.width),
            },
            Some(hold) => Pointer::Shape(hold.shape()),
            None => Pointer::Shape(Shape::Arrow),
        };
        if std::mem::replace(&mut self.shape, pointer) != pointer {
            let (picture, middle) = match pointer {
                Pointer::Shape(shape) => return self.display.pointer(shape),
                Pointer::Ring(width) => Picture::ring(width, self.accent),
                Pointer::Bar(height) => Picture::bar(height, self.accent),
                Pointer::Square(side) => Picture::square(side, self.accent),
            };
            self.display.pointer_image(&picture.pixels, (picture.w as u32, picture.h as u32), middle)?;
        }
        Ok(())
    }

    /// The pointer moved.
    fn point(&mut self) -> Result<()> {
        let Some(open) = &mut self.open else { return Ok(()) };
        if let Some(line) = open.scrubs {
            open.shot.go(history::at_line(&open.shot, line, open.pointer.0));
            open.changed();
            return Ok(());
        }
        match &mut open.hold {
            Some(Hold::Draw) => {
                if open.tool == Button::Draw {
                    open.shot.draw_to(open.pointer);
                    open.changed();
                } else {
                    open.lags = true;
                }
            }
            Some(hold) => {
                let size = (open.shot.whole.w, open.shot.whole.h);
                let part = hold.drag(open.shot.part, open.pointer, size);
                if part != open.shot.part {
                    open.shot.part = part;
                    open.changed();
                }
            }
            // It can be on another button or window now. Drawing finds out.
            None => open.changed(),
        }
        self.show_pointer()
    }

    fn press(&mut self, pressed: bool) -> Result<()> {
        let Some(mut open) = self.open.take() else { return Ok(()) };
        let Places { buttons, line, .. } = Self::places(&open.shot, self.style);
        if !pressed && open.scrubs.take().is_some() {
            self.open = Some(open);
            return self.show_pointer();
        }
        if let Some(act) = open.on_history().filter(|_| pressed) {
            open.stop_writing();
            match act {
                Some(Act::Go(n)) => {
                    open.shot.go(n);
                    open.scrubs = line.filter(|l| l.has(open.pointer));
                }
                Some(Act::Hide(i)) => open.shot.hide(i),
                _ => {}
            }
            open.changed();
            self.open = Some(open);
            if let Some(Act::Style(style)) = act {
                self.style = Some(style);
                self.panel = true;
            }
            return self.show_pointer();
        }
        let on = buttons.iter().find(|(_, r)| r.has(open.pointer)).map(|(b, _)| *b);
        if pressed {
            open.pressed = on;
            if open.writes && on.is_none_or(|b| b != Button::Text) {
                open.stop_writing();
            } else if on.is_none() && open.tool == Button::Text {
                let text = Text::new(&self.labels.fonts, self.sizes.letters, self.accent, open.pointer);
                open.shot.put(Mark::Text(text), true);
                open.writes = true;
                open.changed();
            } else if on.is_none() {
                let hold = Self::hold_at(&open);
                match hold {
                    Hold::New(..) => open.shot.part = None,
                    Hold::Draw => {
                        let (from, to) = (open.pointer, open.pointer);
                        let (width, color) = (self.sizes.width, self.accent);
                        let mark = match open.tool {
                            Button::Shape => Mark::Shape { kind: self.sizes.figure, width, color, from, to },
                            Button::Pixelate => Mark::Pixels { side: self.sizes.squares, from, to },
                            // A press alone makes a dot.
                            _ => Mark::Pen { width, color, points: vec![from, to] },
                        };
                        open.shot.put(mark, open.tool != Button::Draw);
                    }
                    _ => {}
                }
                open.hold = Some(hold);
                open.changed();
            }
            self.open = Some(open);
            return Ok(());
        }
        let clicked = open.pressed.take().filter(|b| on == Some(*b));
        open.catch_up();
        match open.hold.take() {
            Some(Hold::New(..)) if open.shot.part.is_none_or(|p| p.w <= STILL && p.h <= STILL) => {
                open.shot.part = open.shot.target(open.pointer).map(|(r, _)| r);
                open.changed();
            }
            // A click makes no shape.
            Some(Hold::Draw) if matches!(open.shot.marks.last(), Some(Mark::Shape { from, to, .. } | Mark::Pixels { from, to, .. }) if from == to) =>
            {
                open.shot.discard();
                open.changed();
            }
            Some(_) => {
                open.shot.finish();
                open.changed();
            }
            None => {}
        }
        if let Some(tool) = clicked.filter(|b| TOOLS.contains(b)) {
            if tool == Button::Shape && open.tool == tool {
                self.sizes.figure = self.sizes.figure.next();
            }
            open.tool = tool;
            open.changed();
        }
        match clicked {
            Some(Button::Undo) => open.shot.step(-1),
            Some(Button::Redo) => open.shot.step(1),
            Some(Button::History) => self.panel = !self.panel,
            _ => {}
        }
        open.changed();
        self.open = Some(open);
        match clicked {
            Some(Button::Copy) => self.copy(),
            Some(Button::Save) => self.save(),
            _ => self.show_pointer(),
        }
    }

    /// The wheel turned: what the tool makes gets larger or smaller.
    fn turn(&mut self, by: i32) -> Result<()> {
        let Some(open) = &mut self.open else { return Ok(()) };
        // The wheel over the history goes through it.
        let row = Self::places(&open.shot, self.style).row.filter(|_| self.style.is_some());
        if open.hold.is_none() && (open.on_history().is_some() || row.is_some_and(|r| r.has(open.pointer))) {
            self.turned += by;
            let notches = self.turned / 120;
            self.turned -= notches * 120;
            if notches != 0 {
                open.stop_writing();
                open.shot.step(notches as isize);
                open.changed();
            }
            return Ok(());
        }
        let (size, range) = match open.tool {
            Button::Draw | Button::Shape => (&mut self.sizes.width, WIDTHS),
            Button::Text => (&mut self.sizes.letters, LETTERS),
            Button::Pixelate => (&mut self.sizes.squares, SQUARES),
            _ => return Ok(()),
        };
        self.turned += by;
        // 120 is one notch, and up is negative.
        let notches = self.turned / 120;
        self.turned -= notches * 120;
        for _ in 0..notches.unsigned_abs() {
            // Larger steps for larger ones.
            let step = (*size / 6).max(1);
            let new = if notches < 0 { *size + step } else { size.saturating_sub(step) };
            *size = new.clamp(*range.start(), *range.end());
        }
        let new = *size;
        // Also what is being made just now.
        if notches != 0 && open.shot.before.is_some() {
            open.shot.change(|m| match m {
                Mark::Shape { width, .. } => *width = new,
                Mark::Pixels { side, .. } => *side = new,
                Mark::Text(t) => t.resize(new),
                Mark::Pen { .. } => {}
            });
            open.changed();
        }
        self.show_pointer()
    }

    /// A key for the text that is being written. False if it isn't for that.
    fn write(&mut self, code: u32) -> bool {
        let Some(open) = self.open.as_mut().filter(|o| o.writes) else { return false };
        let stroke = self.keyboard.stroke(code);
        let more = match stroke.key {
            Some(Key::Escape) => {
                open.stop_writing();
                return true;
            }
            Some(Key::Letter(_)) => return false,
            Some(Key::Backspace) => None,
            Some(Key::Enter) => Some("\n".to_string()),
            _ if stroke.text.is_empty() => return true,
            _ => Some(stroke.text),
        };
        open.shot.change(|m| {
            if let Mark::Text(t) = m {
                match &more {
                    Some(more) => t.write(more),
                    None => t.take_back(),
                }
            }
        });
        open.changed();
        true
    }

    /// The key that is held types again.
    fn repeat(&mut self) {
        let due = self.open.as_ref().and_then(|o| o.held).filter(|(_, at)| *at <= Instant::now());
        if let Some((code, _)) = due {
            self.write(code);
            if let Some(held) = self.open.as_mut().and_then(|o| o.held.as_mut()) {
                held.1 = Instant::now() + REPEAT_EVERY;
            }
        }
    }

    fn key(&mut self, window: u32, code: u32, pressed: bool) -> Result<()> {
        if !pressed {
            self.keyboard.update(code, false);
            if let Some(open) = &mut self.open {
                open.held.take_if(|h| h.0 == code);
            }
            return Ok(());
        }
        // F1 to F5
        if let (true, Some((style, _))) = (self.is_ours(window), Style::ALL.get(code.wrapping_sub(59) as usize)) {
            self.show_history(*style);
            return self.show_pointer();
        }
        if self.is_ours(window) && self.write(code) {
            self.keyboard.update(code, true);
            let repeats = self.keyboard.repeats(code);
            if let Some(open) = self.open.as_mut().filter(|o| o.writes) {
                open.held = repeats.then(|| (code, Instant::now() + REPEAT_DELAY));
            }
            return Ok(());
        }
        // A modifier affects the keys after it, not itself.
        let stroke = self.keyboard.stroke(code);
        self.keyboard.update(code, true);
        if !self.is_ours(window) {
            return Ok(());
        }
        match stroke.key {
            Some(Key::Escape) => {
                self.close()?;
            }
            Some(Key::Letter(letter @ ('z' | 'y'))) if stroke.modifiers.ctrl => {
                if let Some(open) = self.open.as_mut().filter(|o| o.hold.is_none()) {
                    let steps = open.shot.marks.len();
                    open.stop_writing();
                    // An empty text is gone by that alone.
                    if open.shot.marks.len() == steps {
                        let redoes = letter == 'y' || stroke.modifiers.shift;
                        open.shot.step(if redoes { 1 } else { -1 });
                    }
                    open.changed();
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn copy(&mut self) -> Result<()> {
        let Some(open) = &self.open else { return Ok(()) };
        let Some(part) = open.shot.part else { return Ok(()) };
        self.copied = (self.copied.0.wrapping_add(1).max(1), Rc::new(open.shot.whole.cut(part).png()?));
        // While our window still has the keyboard: only then may we.
        self.display.offer(Kind::Copied, self.copied.0, &[PNG.to_string()])?;
        self.close()?;
        Ok(())
    }

    fn save(&mut self) -> Result<()> {
        // The question belongs in front, and this covers everything.
        let Some(shot) = self.close()? else { return Ok(()) };
        let folder = folder();
        if let Err(e) = std::fs::create_dir_all(&folder) {
            eprintln!("bw-screenshot: can't make {}: {e}", folder.display());
        }
        let now = bwos::local_time();
        let name = format!(
            "Screenshot {}-{:02}-{:02} {:02}.{:02}.{:02}.png",
            now.year,
            now.month + 1,
            now.day,
            now.hour,
            now.minute,
            now.second
        );
        self.asked += 1;
        let filter = map([("name", "PNG image".into()), ("patterns", Value::List(vec!["*.png".into()]))]);
        let body = map([
            ("id", self.asked.into()),
            ("kind", "save".into()),
            ("app", "Screenshot".into()),
            ("title", "Save screenshot".into()),
            ("folder", folder.to_string_lossy().as_ref().into()),
            ("name", name.as_str().into()),
            ("filters", Value::List(vec![filter])),
        ]);
        match self.bus.call("files", "choose-files", body, &[]) {
            Ok(_) => {
                self.saving.insert(self.asked, shot);
                Ok(())
            }
            // Better there than nowhere.
            Err(e) => {
                eprintln!("bw-screenshot: nothing can ask where to save: {e}");
                write(&shot, folder.join(name));
                Ok(())
            }
        }
    }

    fn call(&mut self, call: Call) -> Result<()> {
        if call.from != "files" || call.member != "files-chosen" {
            return self.bus.reply(&call, Err("no such method".into()));
        }
        self.bus.reply(&call, Ok((map([]), vec![])))?;
        let id = call.body.get("id").and_then(Value::int).unwrap_or(0);
        let Some(shot) = self.saving.remove(&id) else { return Ok(()) };
        let path = call.body.get("paths").and_then(Value::list).and_then(|p| p.first()).and_then(Value::str);
        match path {
            Some(path) => write(&shot, path.into()),
            // Not saved after all. It is still there, unless another one is by now.
            None if self.open.is_none() => self.open(shot)?,
            None => {}
        }
        Ok(())
    }

    fn event(&mut self, event: Event) -> Result<()> {
        if self.monitors.hear(&event) {
            // The picture is of monitors that aren't like that any more.
            self.close()?;
            return Ok(());
        }
        match event {
            Event::Screenshot if self.open.is_none() => match self.take() {
                Ok(shot) => self.open(shot)?,
                Err(e) => eprintln!("bw-screenshot: {e}"),
            },
            Event::PointerMove { window, x, y } => {
                if let Some(at) = self.open.as_ref().and_then(|o| o.on_screen(window, (x, y))) {
                    self.open.as_mut().expect("it is there").pointer = at;
                    self.point()?;
                }
            }
            Event::Button { window, button: LEFT_BUTTON, pressed, x, y } => {
                if let Some(at) = self.open.as_ref().and_then(|o| o.on_screen(window, (x, y))) {
                    self.open.as_mut().expect("it is there").pointer = at;
                    self.press(pressed)?;
                }
            }
            Event::Scroll { window, y, .. } if self.is_ours(window) => self.turn(y)?,
            Event::Key { window, code, pressed } => self.key(window, code, pressed)?,
            Event::Held { code, .. } => self.keyboard.update(code, true),
            Event::Locks { on } => {
                self.locks = on;
                self.keyboard.set_locks(on);
            }
            Event::Focus { .. } => {
                self.keyboard.reset();
                self.keyboard.set_locks(self.locks);
                if let Some(open) = &mut self.open {
                    open.held = None;
                }
            }
            Event::Close { window } if self.is_ours(window) => {
                self.close()?;
            }
            Event::Cancelled { kind: Kind::Copied, source } if source == self.copied.0 => self.copied.1 = Rc::default(),
            _ => {}
        }
        Ok(())
    }

    fn is_ours(&self, window: u32) -> bool {
        self.open.as_ref().is_some_and(|o| o.windows.iter().any(|w| w.id == window))
    }

    fn run(&mut self) -> Result<()> {
        self.bus.ready()?;
        loop {
            self.outgoing.go_on();
            while let Some(event) = self.display.next_event()? {
                self.event(event)?;
            }
            while let Some(paste) = self.display.next_paste() {
                if paste.source == self.copied.0 {
                    self.outgoing.send(paste.to, self.copied.1.clone());
                }
            }
            while let Some(call) = self.bus.next_call()? {
                self.call(call)?;
            }
            self.repeat();
            self.draw()?;
            let next =
                self.open.as_ref().and_then(|o| o.held).map(|(_, at)| at.saturating_duration_since(Instant::now()));
            self.display.wait_with(&self.bus, self.outgoing.waits().collect(), next)?;
        }
    }
}

/// Where pictures are saved, unless the user says otherwise.
fn folder() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/".into())).join("Pictures/Screenshots")
}

fn write(shot: &Shot, path: PathBuf) {
    let Some(part) = shot.part else { return };
    if let Err(e) = shot.whole.cut(part).png().and_then(|png| std::fs::write(&path, png)) {
        eprintln!("bw-screenshot: can't save {}: {e}", path.display());
    }
}

fn start() -> Result<()> {
    let mut bus = Bus::connect()?;
    let display = Display::open(&mut bus)?;
    let mut tool = Tool {
        bus,
        display,
        monitors: Monitors::default(),
        labels: Labels::new(),
        accent: 0,
        open: None,
        shape: Pointer::Shape(Shape::Arrow),
        keyboard: Keyboard::new()?,
        sizes: Sizes { width: 4, letters: 24, squares: 12, figure: Figure::Rectangle },
        locks: 0,
        turned: 0,
        saving: BTreeMap::new(),
        asked: 0,
        style: None,
        panel: true,
        copied: (0, Rc::default()),
        outgoing: Outgoing::default(),
    };
    tool.run()
}

fn main() {
    if let Err(e) = start() {
        eprintln!("bw-screenshot: {e}");
        std::process::exit(1);
    }
}
