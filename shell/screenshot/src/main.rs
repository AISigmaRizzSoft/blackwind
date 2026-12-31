// SPDX-License-Identifier: MIT
//! Takes pictures of the screen for the user.
//!
//!     bw-screenshot
//!
//! It is always there, but has windows only while it is used. The compositor says when the user wants a picture, which
//! needs the `screenshot` grant. The screen stands still then, on every monitor, and the user chooses a part
//! to save or copy, which can go from one monitor to the next, or a window. Saving asks `bw-files` where to.
//!
//! The shell has it do the same for apps that want a picture that the user chooses:
//!
//! - `choose-shot {id, app, path, rules}`: `app` is what the user knows it by. With `rules`, they can also decide that
//!   it never gets one. If the answer's `taken` is true, the user is
//!   asked. The picture is then written to `path`, and the shell is told: `shot-chosen {id, given, never}`.
//! - `forget-shot {id}` when nobody wants it any more.
mod history;
mod label;
mod layers;
mod marks;
mod options;
mod view;
mod windows;

use bw_app::keyboard::Keyboard;
use bw_app::settings::ACCENTS;
use bw_app::symbols::Symbol;
use bw_app::{map, Key, Settings, Value};
use bw_native::monitors::Monitors;
use bw_native::{Display, Event, Incoming, Kind, Level, Outgoing, Shape, Shell};
use bwbus::{Bus, Call};
use bwos::{Access, SharedMemory};
use history::{Click, Deed, Item, Look, Steps};
use label::{Labels, BUTTON};
use layers::{Hidden, Layers};
use marks::{Go, Grip, Kind as Figure, Mark, Piece, Text};
use options::{Choice, Picker, Popup, Shown};
use std::collections::{BTreeMap, VecDeque};
use std::io::{Error, ErrorKind, Result};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};
use view::{Hold, Picture, Rect, HANDLE, REACH};
use windows::THUMBNAIL;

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
/// The color around a mark that a click would select.
const HOVERED: u32 = 0xff9a_97a6;
/// Two clicks in this time are a double click.
const DOUBLE: Duration = Duration::from_millis(400);
/// What texts are copied and pasted as, best first.
const TEXT: [&str; 2] = ["text/plain;charset=utf-8", "text/plain"];
/// More than that is no text for a picture.
const MAX_PASTE: usize = 1 << 14;
/// How long another program has for what is pasted.
const PASTE_TIME: Duration = Duration::from_secs(2);
const LEFT_SHIFT: u32 = 42;
const LEFT_BUTTON: u32 = 1;
const PNG: &str = "image/png";
const SHELL: &str = "shell";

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
    /// The screen as it was, but for the windows that are left out.
    clean: Picture,
    /// The same with what was put on it.
    whole: Picture,
    marks: Vec<Rc<Mark>>,
    /// What the user did until now, and what was undone.
    steps: Steps,
    /// The last mark is still being made, and isn't in the steps.
    is_new: bool,
    /// The same without the last one, while that still changes.
    before: Option<Picture>,
    layers: Layers,
    /// The windows that are left out
    hidden: Rc<Hidden>,
    /// Small pictures of all windows, once they are needed
    thumbnails: BTreeMap<i64, Picture>,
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
        self.is_new = true;
        self.marks.push(Rc::new(mark));
    }

    /// Do something to the last one.
    fn change(&mut self, how: impl FnOnce(&mut Mark)) {
        let (Some(mark), Some(before)) = (self.marks.last_mut(), &self.before) else { return };
        let mark = Rc::make_mut(mark);
        let old = mark.bounds();
        self.whole.show(before, old, (0, 0));
        how(mark);
        mark.put_on(&mut self.whole);
        let all = old.with(mark.bounds());
        self.shade(all);
    }

    fn finish(&mut self) {
        self.before = None;
        if std::mem::take(&mut self.is_new) {
            self.did(Deed::New, self.marks.len() - 1);
        }
    }

    /// The pen went here, from where it was.
    fn draw_to(&mut self, to: (i32, i32)) {
        let Some(Mark::Pen { width, color, points }) = self.marks.last_mut().map(Rc::make_mut) else { return };
        let from = *points.last().expect("it began somewhere");
        points.push(to);
        self.whole.line(from, to, *width, *color);
        let around = Rect::between(from, to).grown(*width as i32 / 2 + 2);
        self.shade(around);
    }

    /// The window here, or the monitor if there is none, and whether it is a window.
    fn target(&self, at: (i32, i32)) -> Option<(Rect, bool)> {
        let window = self.layers.target(&self.hidden, at).map(|w| (w, true));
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
        (self.before, self.is_new) = (None, false);
        if let Some(mark) = self.marks.pop() {
            self.again(mark.bounds());
        }
    }

    /// Undo or redo until this step.
    fn go(&mut self, to: usize) {
        let (marks, hidden) = self.steps.go(to);
        self.marks = marks;
        self.leave_out(hidden);
        self.again(self.whole.whole());
    }

    /// Make the picture from all other windows.
    fn leave_out(&mut self, hidden: Rc<Hidden>) {
        if hidden != self.hidden {
            self.clean = self.layers.picture(&hidden);
            self.hidden = hidden;
        }
    }

    /// The same as a step of the user, who did something to this window.
    fn show_only(&mut self, hidden: Hidden, symbol: Symbol, name: String, id: i64) {
        self.leave_out(Rc::new(hidden));
        self.steps.add_windows(symbol, name, self.layers.place(id), self.hidden.clone());
        self.again(self.whole.whole());
    }

    /// Show this window, or what is behind it.
    fn toggle(&mut self, id: i64) {
        let mut hidden = Hidden::clone(&self.hidden);
        let shows = hidden.remove(&id) || !hidden.insert(id);
        let (symbol, did) = if shows { (Symbol::Eye, "Showed") } else { (Symbol::EyeOff, "Hid") };
        self.show_only(hidden, symbol, format!("{did} {}", self.layers.name(id)), id);
    }

    /// Leave out all but this window, or show again what could be seen at first if that is so already.
    fn isolate(&mut self, id: i64) {
        let others = self.layers.others(id);
        if *self.hidden == others {
            self.show_only(self.layers.hidden(), Symbol::Window, "All windows again".into(), id);
        } else {
            self.show_only(others, Symbol::Alone, format!("Only {}", self.layers.name(id)), id);
        }
    }

    /// Put all marks on this part again.
    fn again(&mut self, part: Rect) {
        let part = marks::put_again(&mut self.whole, &self.clean, &self.marks, part);
        self.shade(part);
    }

    /// As bright as it will be, also where the screen is darker.
    fn color_at(&self, (x, y): (i32, i32)) -> u32 {
        self.whole.solid_at((x.clamp(0, self.whole.w - 1), y.clamp(0, self.whole.h - 1)))
    }

    /// The one in front here.
    fn mark_at(&self, at: (i32, i32)) -> Option<usize> {
        self.marks.iter().rposition(|m| m.has(at))
    }

    /// Have another one in the place of this one.
    fn replace(&mut self, at: usize, mark: Rc<Mark>) {
        let part = self.marks[at].bounds().with(mark.bounds());
        self.marks[at] = mark;
        self.again(part);
    }

    fn did(&mut self, deed: Deed, at: usize) {
        self.steps.add(deed, at, &self.marks[at], &self.marks);
    }

    fn delete(&mut self, at: usize) {
        let mark = self.marks.remove(at);
        self.steps.add(Deed::Deleted, at, &mark, &self.marks);
        self.again(mark.bounds());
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
    /// What the user is asked to confirm
    question: Option<String>,
    /// The name of a button
    name: Option<(String, Rect)>,
    /// The color and size of what the tool makes
    options: Vec<Shown>,
    /// Or what is there instead
    no_options: Option<(&'static str, Rect)>,
    /// And its color
    cursor: Option<(Rect, u32)>,
    /// Chosen text
    chosen: Vec<Rect>,
    history: Vec<Item>,
}

/// A text that the user is writing or changing
struct Writing {
    /// Which mark it is
    at: usize,
    /// What it was before, if it isn't new.
    was: Option<Rc<Mark>>,
}

/// The button went down on something that sets the color or size.
struct Slide {
    choice: Choice,
    /// The place of that
    at: Rect,
    /// How far below the middle of the knob the pointer is
    off: i32,
    /// How everything was before
    sizes: Sizes,
    mark: Option<(usize, Rc<Mark>)>,
}

/// Where the pointer took a mark, what that was like, and which part of it, if not all
type Moving = ((i32, i32), Rc<Mark>, Option<Grip>);

struct Open {
    shot: Shot,
    /// Set if the picture is for an app.
    asker: Option<Asker>,
    /// The user is asked whether they really mean never, on this monitor.
    confirms: Option<usize>,
    /// One for each monitor, in the same order.
    windows: Vec<Window>,
    hold: Option<Hold>,
    /// The button that went down, until it goes up.
    pressed: Option<Button>,
    pointer: (i32, i32),
    /// Shift is down: squares are square, circles round, and lines at neat angles.
    neat: bool,
    /// Not [`Button::Save`] or [`Button::Copy`].
    tool: Button,
    /// The pointer moved since the last mark was drawn. Once for each picture is enough.
    lags: bool,
    /// The text that the user is writing.
    writes: Option<Writing>,
    /// The text that was clicked last, and when.
    clicked: Option<(usize, Instant)>,
    /// The key that types again and when, if it is still down.
    held: Option<(u32, Instant)>,
    /// What is on the screen of the open list, and around marks.
    history: Vec<Item>,
    /// The first window in the list of them
    scrolled: usize,
    /// The mark that the user clicked
    selected: Option<usize>,
    /// The selected one, or what this grip holds, goes with the pointer: from here, where it was like that.
    moves: Option<Moving>,
    /// The button went down here on the text that is written, and what the pointer goes over is chosen once it moves.
    chooses: Option<((i32, i32), bool)>,
    popup: Option<Popup>,
    /// The next click picks a color from the picture. True once the button went down.
    samples: Option<bool>,
    slides: Option<Slide>,
}

impl Open {
    fn commons(&self) -> &'static [Button] {
        match &self.asker {
            Some(asker) if asker.rules => &WITH_NEVER,
            Some(_) => &FOR_APP,
            None => &COMMONS,
        }
    }

    fn changed(&mut self) {
        self.windows.iter_mut().for_each(|w| w.stale = true);
    }

    /// Draw the last mark up to where the pointer is.
    fn catch_up(&mut self) {
        if !std::mem::take(&mut self.lags) {
            return;
        }
        let here = self.pointer;
        if let (Some((from, mark, grip)), Some(at)) = (&self.moves, self.selected) {
            let by = (here.0 - from.0, here.1 - from.1);
            // A click only selects it.
            let is_click = by.0.abs() < STILL && by.1.abs() < STILL;
            let new = match grip {
                _ if is_click => mark.clone(),
                Some(grip) => Rc::new(mark.reshaped(*grip, by, self.neat)),
                None => Rc::new(mark.moved(by)),
            };
            self.shot.replace(at, new);
            self.changed();
            return;
        }
        if self.chooses.is_some() {
            self.edit(|t| t.go_to(here, true));
            return;
        }
        self.shot.change(|m| m.end_at(here, self.neat));
        self.changed();
    }

    /// What a click would choose, if that would choose something.
    fn target(&self) -> Option<(Rect, bool)> {
        let is_free = self.shot.part.is_none() && self.hold.is_none() && self.confirms.is_none();
        let is_free = is_free && self.on_history().is_none();
        is_free.then(|| self.shot.target(self.pointer)).flatten()
    }

    /// The mark that the color and size are for, if they aren't for the next one.
    fn subject(&self) -> Option<usize> {
        self.writes.as_ref().map(|w| w.at).or(self.selected).filter(|at| *at < self.shot.marks.len())
    }

    /// The sizes that it can have. None if the tool makes nothing.
    fn sizes(&self) -> Option<std::ops::RangeInclusive<u32>> {
        match self.subject().map(|at| &*self.shot.marks[at]) {
            Some(Mark::Pen { .. } | Mark::Shape { .. }) => Some(WIDTHS),
            Some(Mark::Pixels { .. }) => Some(SQUARES),
            Some(Mark::Text(_)) => Some(LETTERS),
            None => match self.tool {
                Button::Draw | Button::Shape => Some(WIDTHS),
                Button::Text => Some(LETTERS),
                Button::Pixelate => Some(SQUARES),
                _ => None,
            },
        }
    }

    /// Whether it has a color.
    fn has_color(&self) -> bool {
        match self.subject() {
            Some(at) => self.shot.marks[at].color().is_some(),
            None => matches!(self.tool, Button::Draw | Button::Shape | Button::Text),
        }
    }

    /// Something is open that can be seen now.
    fn has_popup(&self) -> bool {
        match self.popup {
            Some(Popup::Picker) => self.has_color(),
            Some(Popup::Slider) => self.sizes().is_some(),
            None => false,
        }
    }

    /// Undo or redo until this step.
    fn go(&mut self, step: usize) {
        self.stop_writing();
        self.selected = None;
        self.shot.go(step);
        self.changed();
    }

    /// What of the selected mark a press here would take, to change its shape.
    fn grip_at(&self, buttons: &[(Button, Rect)]) -> Option<Grip> {
        let is_free = self.tool == Button::Move && self.hold.is_none() && self.moves.is_none() && self.writes.is_none();
        if !is_free || self.on_history().is_some() || buttons.iter().any(|(_, r)| r.has(self.pointer)) {
            return None;
        }
        let far = |(x, y): (i32, i32)| (x - self.pointer.0).abs().max((y - self.pointer.1).abs());
        let grips = self.shot.marks.get(self.selected?)?.grips();
        // They can be close to each other.
        let nearest = grips.into_iter().min_by_key(|(at, _)| far(*at))?;
        (far(nearest.0) < REACH).then_some(nearest.1)
    }

    /// The mark that a press here would select.
    fn edit_at(&self, buttons: &[(Button, Rect)]) -> Option<usize> {
        let is_free = matches!(self.tool, Button::Move | Button::Text) && self.hold.is_none() && self.moves.is_none();
        let is_covered = self.on_history().is_some() || buttons.iter().any(|(_, r)| r.has(self.pointer));
        // The edges of the part come first, as they are smaller.
        let on_edge = self.tool == Button::Move && matches!(Hold::at(self.shot.part, self.pointer), Hold::Edges(_));
        let can = is_free && !is_covered && !on_edge && self.shot.part.is_some();
        let here = can.then(|| self.shot.mark_at(self.pointer)).flatten();
        // The text tool is only for texts.
        here.filter(|i| self.tool == Button::Move || matches!(*self.shot.marks[*i], Mark::Text(_)))
    }

    /// What a click on the list does, if anything, if the pointer is on the list.
    fn on_history(&self) -> Option<Option<Click>> {
        let mut here = self
            .history
            .iter()
            .rev()
            .filter(|i| !matches!(i.look, Look::Around(_) | Look::Handle) && i.at.has(self.pointer));
        here.next().map(|i| i.click)
    }

    /// The user clicked this in a list.
    fn click(&mut self, click: Click) {
        if let Click::Step(step) = click {
            return self.go(step);
        }
        self.stop_writing();
        match click {
            Click::Step(_) => {}
            Click::Choose(id) => self.shot.part = self.shot.layers.place(id),
            Click::Toggle(id) => self.shot.toggle(id),
            Click::Isolate(id) => {
                self.shot.isolate(id);
                // There is nothing else to choose.
                self.shot.part = self.shot.part.or_else(|| self.shot.layers.place(id));
            }
        }
        self.changed();
    }

    /// The window in the list that the pointer is at, if a click chooses it.
    fn looks_at(&self) -> Option<Rect> {
        match self.on_history()?? {
            Click::Choose(id) => self.shot.layers.place(id),
            _ => None,
        }
    }

    fn window_list(&self, list: List) -> Option<windows::List<'_>> {
        let switches = match list {
            List::Steps => return None,
            List::Select => false,
            List::Windows => true,
        };
        let (layers, hidden, part) = (&self.shot.layers, &self.shot.hidden, self.shot.part);
        Some(windows::List { layers, hidden, switches, from: self.scrolled, part })
    }

    /// The row that this list belongs to, if that shows, and its monitor.
    fn list_row(&self, list: List, buttons: &[(Button, Rect)]) -> Option<(Rect, Rect)> {
        let own = if list == List::Steps { self.commons() } else { &MAGIC };
        let mut own = buttons.iter().filter(|(b, _)| own.contains(b)).map(|(_, r)| *r);
        let first = own.next()?;
        let monitors = &self.shot.monitors;
        let area = monitors.iter().map(|m| m.area).find(|a| a.has((first.x, first.y)));
        Some((own.fold(first, |a, r| a.with(r)), area.unwrap_or(monitors[self.shot.first].area)))
    }

    /// Do something to the text that the user is writing.
    fn edit(&mut self, how: impl FnOnce(&mut Text)) {
        let Some(at) = self.writes.as_ref().map(|w| w.at) else { return };
        let mut mark = Mark::clone(&self.shot.marks[at]);
        if let Mark::Text(t) = &mut mark {
            how(t);
        }
        self.shot.replace(at, Rc::new(mark));
        self.changed();
    }

    /// Change a text that is there already, with the cursor where the pointer is.
    fn begin_editing(&mut self, at: usize) {
        self.selected = Some(at);
        self.writes = Some(Writing { at, was: Some(self.shot.marks[at].clone()) });
        let here = self.pointer;
        self.edit(|t| t.go_to(here, false));
        self.chooses = Some((here, false));
        self.clicked = Some((at, Instant::now()));
    }

    /// Is this text the one being written?
    fn writes_here(&self) -> bool {
        self.writes.as_ref().is_some_and(|w| self.shot.marks[w.at].has(self.pointer))
    }

    /// The text is finished. False if it was a new one with nothing in it, which is gone then.
    fn stop_writing(&mut self) -> bool {
        self.held = None;
        self.chooses = None;
        let Some(Writing { at, was }) = self.writes.take() else { return true };
        self.changed();
        let Mark::Text(text) = &*self.shot.marks[at] else { return true };
        let is_empty = text.is_empty();
        match was {
            None if is_empty => {
                self.shot.discard();
                return false;
            }
            None => self.shot.finish(),
            Some(was) if is_empty => {
                self.selected = None;
                self.shot.replace(at, was);
                self.shot.delete(at);
            }
            Some(was) => {
                if matches!(&*was, Mark::Text(old) if !text.is_same(old)) {
                    self.shot.did(Deed::Edited, at);
                }
            }
        }
        true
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
    /// The lists of windows
    Select,
    Windows,
    Save,
    Copy,
    /// Let the app have it, or not.
    Give,
    Refuse,
    Never,
    /// Never, really, or not
    Confirm,
    Back,
    Choice(Choice),
}

/// From top to bottom.
const TOOLS: [Button; 5] = [Button::Move, Button::Draw, Button::Text, Button::Shape, Button::Pixelate];

/// Above the part, from left to right
const MAGIC: [Button; 2] = [Button::Select, Button::Windows];

/// A list that a button opens and closes. There is only one at a time.
#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    Steps,
    /// Of windows to choose one
    Select,
    /// Of windows to show and hide
    Windows,
}

/// The common controls, from left to right.
const COMMONS: [Button; 5] = [Button::Undo, Button::Redo, Button::History, Button::Save, Button::Copy];

/// The same for a picture that an app gets.
const FOR_APP: [Button; 5] = [Button::Undo, Button::Redo, Button::History, Button::Refuse, Button::Give];

/// And if the user can decide it for good.
const WITH_NEVER: [Button; 6] =
    [Button::Undo, Button::Redo, Button::History, Button::Never, Button::Refuse, Button::Give];

/// What is where the options would be while there are none. The first one that isn't longer than the part, or the last.
const NO_OPTIONS: [&str; 4] =
    ["Use a tool to see its properties here", "Tool properties here", "Tool properties", "Tool\nproperties"];

/// The buttons with text are this large.
const WIDE: (i32, i32) = (110, 36);

/// An app that wants the picture
struct Asker {
    /// What the shell calls it
    id: i64,
    /// What the user knows it by
    app: String,
    /// Where the picture has to go
    path: PathBuf,
    /// The user can decide that it never gets one.
    rules: bool,
}

impl Button {
    /// With what the shape tool draws.
    fn look(self, figure: Figure) -> Option<(Symbol, &'static str)> {
        Some(match self {
            Button::Move => (Symbol::Move, "Select and move"),
            Button::Draw => (Symbol::Pencil, "Draw"),
            Button::Text => (Symbol::Text, "Text"),
            Button::Shape => figure.look(),
            Button::Pixelate => (Symbol::Pixels, "Pixelate"),
            Button::Undo => (Symbol::Undo, "Undo"),
            Button::Redo => (Symbol::Redo, "Redo"),
            Button::History => (Symbol::History, "History"),
            Button::Select => (Symbol::Window, "Select window"),
            Button::Windows => (Symbol::Eye, "Show and hide windows"),
            Button::Save => (Symbol::Save, "Save"),
            Button::Copy => (Symbol::Clipboard, "Copy"),
            Button::Give => (Symbol::Check, "Give"),
            Button::Refuse => (Symbol::Cross, "Give nothing"),
            Button::Never => (Symbol::Never, "Never"),
            Button::Confirm | Button::Back | Button::Choice(_) => return None,
        })
    }

    fn list(self) -> Option<List> {
        match self {
            Button::History => Some(List::Steps),
            Button::Select => Some(List::Select),
            Button::Windows => Some(List::Windows),
            _ => None,
        }
    }
}

/// What the pointer looks like: a shape, or something with this size.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pointer {
    Shape(Shape),
    /// With a color
    Ring(u32, u32),
    Bar(u32, u32),
    /// The color here, and the one that it would be instead of
    Sample(u32, u32),
    Square(u32),
}

/// What the tools do, which the options, the wheel and further clicks on them change.
#[derive(Clone, Copy)]
struct Sizes {
    /// The accent color if there is none
    color: Option<u32>,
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
    picker: Picker,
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
    /// The one that is there
    lists: Option<List>,
    /// What was copied, and its number.
    copied: (u32, Rc<Vec<u8>>),
    outgoing: Outgoing,
    /// The same, if it is a text and nobody has copied something since.
    ours: Option<Piece>,
    /// What can be pasted: the offer and its format.
    offered: Option<(u32, &'static str)>,
    /// What is being pasted, and when we stop waiting for it.
    pasting: Option<(Incoming, Instant)>,
    /// What happened since then. It belongs after it.
    waiting: VecDeque<Event>,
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

/// Another size after the wheel turned that far.
fn resized(mut size: u32, notches: i32, range: std::ops::RangeInclusive<u32>) -> u32 {
    for _ in 0..notches.unsigned_abs() {
        // Larger steps for larger ones.
        let step = (size / 6).max(1);
        let new = if notches < 0 { size + step } else { size.saturating_sub(step) };
        size = new.clamp(*range.start(), *range.end());
    }
    size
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
        let (about, handles) = self.bus.call("compositor", "screenshot", map([("separate", true.into())]), &[])?;
        let number = |key: &str| about.get(key).and_then(Value::int).and_then(|n| i32::try_from(n).ok()).unwrap_or(0);
        let (w, h) = (number("width"), number("height"));
        let handle = handles.into_iter().next().ok_or_else(|| Error::other("the compositor sent no picture"))?;
        let memory = SharedMemory::open(handle, Access::ReadOnly)?;
        if w <= 0 || h <= 0 {
            return Err(Error::other("the compositor sent no size"));
        }
        let windows = about.get("windows").and_then(Value::list).unwrap_or_default();
        let layers = Layers::new(memory, windows, (w, h))
            .ok_or_else(|| Error::other("the compositor sent windows that don't fit"))?;
        let hidden = Rc::new(layers.hidden());
        let whole = layers.picture(&hidden);
        let pointer = (number("x"), number("y"));
        let first = self.monitors.at(pointer.0, pointer.1);
        let areas = self.monitors.all().iter().map(|m| {
            let (x, y, w, h) = m.place();
            Rect { x, y, w, h }
        });
        let monitors = areas
            .filter(|a| whole.whole().overlap(*a) == Some(*a))
            .map(|area| Monitor { area, dark: whole.darker(area), version: 0 })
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
            steps: Steps::new(hidden.clone()),
            is_new: false,
            before: None,
            layers,
            hidden,
            thumbnails: BTreeMap::new(),
            pointer,
            monitors,
            first,
            part: None,
        })
    }

    fn open(&mut self, shot: Shot, asker: Option<Asker>) -> Result<()> {
        let accent = accent(&Settings::load());
        if std::mem::replace(&mut self.accent, accent) != accent {
            self.picker = Picker::new(&self.labels.fonts, accent);
        }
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
            asker,
            confirms: None,
            windows,
            hold,
            pressed,
            pointer,
            neat: false,
            tool,
            lags: false,
            writes: None,
            clicked: None,
            held,
            history: vec![],
            scrolled: 0,
            selected: None,
            moves: None,
            chooses: None,
            popup: None,
            samples: None,
            slides: None,
        });
        Ok(())
    }

    fn close(&mut self) -> Result<Option<Shot>> {
        let Some(mut open) = self.open.take() else { return Ok(None) };
        open.stop_writing();
        open.shot.pointer = open.pointer;
        if let Some(asker) = &open.asker {
            self.tell_shell(asker.id, false, false)?;
        }
        for w in &open.windows {
            self.display.destroy(w.id)?;
        }
        self.shape = Pointer::Shape(Shape::Arrow);
        self.turned = 0;
        self.lists.take_if(|l| *l != List::Steps);
        Ok(Some(open.shot))
    }

    fn tell_shell(&mut self, id: i64, given: bool, never: bool) -> Result<()> {
        self.bus.post(SHELL, "shot-chosen", map([("id", id.into()), ("given", given.into()), ("never", never.into())]))
    }

    /// Let the app have the picture.
    fn give(&mut self) -> Result<()> {
        let Some(asker) = self.open.as_mut().and_then(|o| o.asker.take()) else { return Ok(()) };
        let given = self.close()?.is_some_and(|shot| write(&shot, asker.path));
        self.tell_shell(asker.id, given, false)
    }

    /// The app gets nothing, now and later.
    fn never(&mut self) -> Result<()> {
        let Some(asker) = self.open.as_mut().and_then(|o| o.asker.take()) else { return Ok(()) };
        self.close()?;
        self.tell_shell(asker.id, false, true)
    }

    /// Where the buttons are: the common controls below the part, the tools left of it, and what is for windows above it.
    /// Inside of it if there is no room.
    fn buttons(open: &Open) -> Vec<(Button, Rect)> {
        let shot = &open.shot;
        const GAP: i32 = 10;
        let middle = |i: usize| {
            let m = shot.monitors[i].area;
            (m.x + m.w / 2, m.y + m.h / 2)
        };
        if let Some((x, y)) = open.confirms.map(middle) {
            let at = |x| Rect { x, y: y + GAP, w: WIDE.0, h: WIDE.1 };
            return vec![(Button::Back, at(x - GAP / 2 - WIDE.0)), (Button::Confirm, at(x + GAP / 2))];
        }
        let Some(p) = shot.part else {
            // Under the question. Without an app, there is none.
            let (x, y) = middle(shot.first);
            let at = |x| Rect { x, y: y + 56, w: BUTTON, h: BUTTON };
            let mut buttons = match &open.asker {
                Some(a) if a.rules => {
                    vec![(Button::Never, at(x - GAP / 2 - BUTTON)), (Button::Refuse, at(x + GAP / 2))]
                }
                Some(_) => vec![(Button::Refuse, at(x - BUTTON / 2))],
                None => vec![],
            };
            let above = |i: i32| Rect { y: y - 56 - BUTTON, ..at(x - BUTTON - GAP / 2 + i * (BUTTON + GAP)) };
            buttons.extend((0..).zip(MAGIC).map(|(i, b)| (b, above(i))));
            return buttons;
        };
        let commons = open.commons();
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
        let x = (p.x + (p.w - long(commons.len())) / 2).clamp(area.x, (area.right() - long(commons.len())).max(area.x));
        let below = p.bottom() + GAP;
        let y = if below + BUTTON <= area.bottom() { below } else { (p.bottom() - GAP - BUTTON).max(area.y) };
        let at = |x, y| Rect { x, y, w: BUTTON, h: BUTTON };
        let common = commons.iter().enumerate().map(|(i, b)| (*b, at(x + i as i32 * (BUTTON + GAP), y)));
        let mut buttons = common.collect::<Vec<_>>();
        let row = Rect { w: long(commons.len()), ..at(x, y) };

        let high = long(TOOLS.len());
        let area = on((p.x, p.y + p.h / 2));
        let left = p.x - GAP - BUTTON;
        let x = if left >= area.x { left } else { p.x + GAP };
        let y = (p.y + (p.h - high) / 2).clamp(area.y, (area.bottom() - high).max(area.y));
        buttons.extend(TOOLS.iter().enumerate().map(|(i, tool)| (*tool, at(x, y + i as i32 * (BUTTON + GAP)))));
        // With a small part, or in a corner of the screen, both can be in the same place.
        let tools = Rect { h: high, ..at(x, y) };
        if tools.overlap(row).is_some() {
            let right = tools.right() + GAP;
            let x = if right + row.w <= area.right() { right } else { tools.x - GAP - row.w };
            let by = x - row.x;
            buttons[..commons.len()].iter_mut().for_each(|(_, r)| r.x += by);
        }
        let row = Rect { x: buttons[0].1.x, ..row };
        let mut taken = buttons.iter().map(|(_, r)| *r).collect::<Vec<_>>();
        if open.sizes().is_some() {
            let area = on((p.right() - 1, p.y + p.h / 2));
            let place = |popup| options::place(p, area, row, tools, open.has_color(), popup);
            taken.extend(place(None).into_iter().map(|(_, at)| at));
            // The picker can be on others.
            buttons.splice(..0, place(open.popup).into_iter().map(|(choice, at)| (Button::Choice(choice), at)));
        }

        let wide = long(MAGIC.len());
        let area = on((p.x + p.w / 2, p.y));
        let most = (area.right() - wide).max(area.x);
        let middle = (p.x + (p.w - wide) / 2).clamp(area.x, most);
        let rows = [p.y - GAP - BUTTON, p.y + GAP, p.bottom() + 2 * GAP + BUTTON].into_iter();
        // As near to the middle as the others let it be
        let steps =
            (0..=area.w / 8).flat_map(|i| [middle + 8 * i, middle - 8 * i]).filter(|x| (area.x..=most).contains(x));
        let places = rows.flat_map(|y| steps.clone().map(move |x| Rect { w: wide, ..at(x, y) }));
        let is_free = |r: &Rect| {
            r.y >= area.y && r.bottom() <= area.bottom() && taken.iter().all(|t| t.grown(GAP / 2).overlap(*r).is_none())
        };
        let first = places.into_iter().find(is_free).unwrap_or(at(middle, p.y.max(area.y)));
        buttons.extend((0..).zip(MAGIC).map(|(i, b)| (b, at(first.x + i * (BUTTON + GAP), first.y))));
        buttons
    }

    /// The name of the button under the pointer, and where to show it: away from the part if there is room.
    fn name(&mut self, open: &Open, buttons: &[(Button, Rect)]) -> Option<(String, Rect)> {
        const GAP: i32 = 8;
        let hovered = buttons.iter().find(|(_, r)| r.has(open.pointer));
        // Who gets the picture shows all the time, unless something else is there.
        let give =
            buttons.iter().find(|(b, _)| *b == Button::Give).filter(|_| !open.has_popup() && self.lists.is_none());
        let (button, r) = hovered.or(give)?;
        let area = open.shot.monitors.iter().map(|m| m.area).find(|a| a.overlap(*r).is_some())?;
        let name = match button {
            Button::Confirm | Button::Back => return None,
            _ if open.slides.is_some() => return None,
            // It would be on the list.
            _ if button.list().is_some() && button.list() == self.lists => return None,
            // They could be on what is open.
            Button::Choice(_) if open.popup.is_some() => return None,
            Button::Choice(Choice::Color) => "Color",
            Button::Choice(Choice::Eyedropper) => "Pick from the picture",
            Button::Choice(Choice::Size) => {
                if open.sizes() == Some(WIDTHS) {
                    "Thickness"
                } else {
                    "Size"
                }
            }
            _ => button.look(self.sizes.figure)?.1,
        };
        let name = match &open.asker {
            Some(asker) if *button == Button::Give => format!("Give to {}", asker.app),
            Some(asker) if *button == Button::Never => format!("Never give {} a picture", asker.app),
            _ => name.to_string(),
        };
        let (w, h) = { (self.labels.name(&name).w, self.labels.name(&name).h) };
        let (x, y) = if TOOLS.contains(button) {
            let left = r.x - GAP - w;
            (if left >= area.x { left } else { r.right() + GAP }, r.y + (r.h - h) / 2)
        } else if matches!(button, Button::Choice(_)) {
            let right = r.right() + GAP;
            (if right + w <= area.right() { right } else { r.x - GAP - w }, r.y + (r.h - h) / 2)
        } else if MAGIC.contains(button) {
            let above = r.y - GAP - h;
            (r.x + (r.w - w) / 2, if above >= area.y { above } else { r.bottom() + GAP })
        } else {
            let below = r.bottom() + GAP;
            (r.x + (r.w - w) / 2, if below + h <= area.bottom() { below } else { r.y - GAP - h })
        };
        Some((name, Rect { x: x.clamp(area.x, (area.right() - w).max(area.x)), y, w, h }))
    }

    /// What to say instead of showing options, and where
    fn no_options(&mut self, open: &Open, buttons: &[(Button, Rect)]) -> Option<(&'static str, Rect)> {
        let part = open.shot.part.filter(|_| open.sizes().is_none())?;
        let (row, _) = open.list_row(List::Steps, buttons)?;
        let mut tools = buttons.iter().filter(|(b, _)| TOOLS.contains(b)).map(|(_, r)| *r);
        let tools = tools.next().map(|first| tools.fold(first, |a, r| a.with(r)))?;
        let others = buttons.iter().map(|(_, r)| *r).collect::<Vec<_>>();
        let right = (part.right() - 1, part.y + part.h / 2);
        let mut areas = open.shot.monitors.iter().map(|m| m.area);
        let area = areas.clone().find(|a| a.has(right)).or_else(|| areas.find(|a| a.overlap(part).is_some()))?;
        let mut size = |text| {
            let p = self.labels.turned(text);
            (p.w, p.h)
        };
        let text = NO_OPTIONS.into_iter().find(|t| size(t).1 <= part.h).unwrap_or(NO_OPTIONS[3]);
        let (w, h) = size(text);
        // In the middle of where buttons would be
        let at = options::column(part, area, row, tools, &others, (w.max(BUTTON), h));
        Some((text, Rect { x: at.x + (at.w - w) / 2, w, ..at }))
    }

    /// The color of what is selected, or of what the tool makes.
    fn color(&self, open: &Open) -> u32 {
        let own = open.subject().and_then(|at| match &*open.shot.marks[at] {
            Mark::Text(t) if open.writes.is_some() => Some(t.color()),
            mark => mark.color(),
        });
        own.or(self.sizes.color).unwrap_or(self.accent)
    }

    fn size(&self, open: &Open) -> u32 {
        match (open.subject(), open.tool) {
            (Some(at), _) => open.shot.marks[at].size(),
            (_, Button::Text) => self.sizes.letters,
            (_, Button::Pixelate) => self.sizes.squares,
            _ => self.sizes.width,
        }
    }

    fn set_color(&mut self, color: u32) {
        let Some(open) = &mut self.open else { return };
        let mut is_next = open.subject().is_none();
        if open.writes.is_some() {
            open.edit(|t| is_next = !t.paint(color));
        } else if let Some(at) = open.subject().filter(|at| open.shot.marks[*at].color() != Some(color)) {
            let mut mark = Mark::clone(&open.shot.marks[at]);
            mark.paint(color);
            open.shot.replace(at, Rc::new(mark));
        }
        if is_next {
            // It goes on following the setting then.
            self.sizes.color = Some(color).filter(|c| *c != self.accent);
        }
        open.changed();
    }

    fn set_size(&mut self, size: u32) {
        let Some(open) = &mut self.open else { return };
        if open.writes.is_some() {
            open.edit(|t| t.resize(size));
            self.sizes.letters = size;
        } else if let Some(at) = open.subject() {
            if open.shot.marks[at].size() != size {
                let mut mark = Mark::clone(&open.shot.marks[at]);
                mark.resize(size);
                open.shot.replace(at, Rc::new(mark));
            }
        } else {
            match open.tool {
                Button::Draw | Button::Shape => self.sizes.width = size,
                Button::Text => self.sizes.letters = size,
                Button::Pixelate => self.sizes.squares = size,
                _ => {}
            }
        }
        open.changed();
    }

    /// The button went down on one of the options.
    fn choose(&mut self, choice: Choice, at: Rect) -> Result<()> {
        let Some(open) = &self.open else { return Ok(()) };
        let mark = open.subject().map(|i| (i, open.shot.marks[i].clone()));
        let (color, size, here) = (self.color(open), self.size(open), open.pointer);
        let knob =
            open.sizes().filter(|_| choice == Choice::Slider).and_then(|s| options::on_knob(at, size, &s, here.1));
        let sizes = self.sizes;
        let Some(open) = &mut self.open else { return Ok(()) };
        (open.held, open.chooses, open.clicked, open.pressed) = (None, None, None, None);
        match choice {
            Choice::Color => {
                open.popup = if open.popup == Some(Popup::Picker) { None } else { Some(Popup::Picker) };
                open.changed();
                return Ok(());
            }
            Choice::Size => {
                open.popup = if open.popup == Some(Popup::Slider) { None } else { Some(Popup::Slider) };
                open.changed();
                return Ok(());
            }
            Choice::Eyedropper => {
                open.samples = Some(false);
                open.changed();
                return self.show_pointer();
            }
            _ => {}
        }
        // What is taken by its knob stays until the pointer moves.
        open.lags = knob.is_none();
        open.slides = Some(Slide { choice, at, off: knob.unwrap_or(0), sizes, mark });
        if choice == Choice::Picker {
            open.lags = false;
            // It may have been opened just now, and not be drawn yet.
            self.picker.show(color);
            if let Some(color) = self.picker.point((here.0 - at.x, here.1 - at.y), Some(true)) {
                self.set_color(color);
            }
        }
        self.slide();
        Ok(())
    }

    /// Set what the pointer is at, if it holds a slider.
    fn slide(&mut self) {
        let Some(open) = self.open.as_mut().filter(|o| o.slides.is_some()) else { return };
        if !std::mem::take(&mut open.lags) {
            return;
        }
        let here = open.pointer;
        let Some(Slide { choice, at, off, .. }) = open.slides else { return };
        match (choice, open.sizes()) {
            (Choice::Slider, Some(sizes)) => self.set_size(options::size_at(at, here.1 - off, &sizes)),
            (Choice::Picker, _) => {
                if let Some(color) = self.picker.point((here.0 - at.x, here.1 - at.y), None) {
                    self.set_color(color);
                }
            }
            _ => {}
        }
    }

    /// The button went up again, or Esc puts all back.
    fn stop_sliding(&mut self, back: bool) -> Result<()> {
        self.slide();
        let picker = self.open.as_ref().and_then(|o| Some((o.pointer, o.slides.as_ref()?)));
        if let Some(((x, y), Slide { choice: Choice::Picker, at, .. })) = picker {
            // A swatch is chosen when the button goes up.
            if let Some(color) = self.picker.point((x - at.x, y - at.y), Some(false)) {
                self.set_color(color);
            }
        }
        let Some(open) = &mut self.open else { return Ok(()) };
        let Some(Slide { choice, sizes, mark, .. }) = open.slides.take() else { return Ok(()) };
        if back {
            self.sizes = sizes;
            if let Some((at, was)) = mark {
                open.shot.replace(at, was);
            }
        } else if let Some((at, was)) = mark {
            // For a text that is being written, it is part of that step.
            if open.writes.is_none() && !Rc::ptr_eq(&was, &open.shot.marks[at]) {
                open.shot.did(if choice == Choice::Slider { Deed::Resized } else { Deed::Colored }, at);
            }
        }
        open.changed();
        self.show_pointer()
    }

    /// Take the color that is at the pointer.
    fn sample(&mut self) -> Result<()> {
        let Some(open) = &mut self.open else { return Ok(()) };
        open.samples = None;
        let color = open.shot.color_at(open.pointer);
        let mark = open.subject().map(|i| (i, open.shot.marks[i].clone()));
        let at = Rect::between(open.pointer, open.pointer);
        // As if it was one of the swatches.
        open.lags = false;
        open.slides = Some(Slide { choice: Choice::Eyedropper, at, off: 0, sizes: self.sizes, mark });
        self.set_color(color);
        self.stop_sliding(false)
    }

    fn draw(&mut self) -> Result<()> {
        self.slide();
        // Once for each picture is enough.
        if self.open.as_mut().is_some_and(|o| o.samples.is_some() && std::mem::take(&mut o.lags)) {
            self.show_pointer()?;
        }
        let Some(mut open) = self.open.take() else { return Ok(()) };
        open.catch_up();
        // They would be in the way while the part changes, or over a color that the user wants.
        let samples = open.samples.is_some();
        let is_free = open.hold.is_none() && open.moves.is_none() && !samples;
        let buttons = if is_free { Self::buttons(&open) } else { vec![] };
        if self.lists.is_some_and(|l| l != List::Steps) && open.shot.thumbnails.is_empty() {
            open.shot.thumbnails = open.shot.layers.thumbnails(THUMBNAIL);
        }
        open.history = if samples { vec![] } else { self.history(&open, &buttons) };
        let name = self.name(&open, &buttons);
        let no_options = self.no_options(&open, &buttons);
        // Without a part, the one that a click would choose. Only the move tool takes hold of it.
        let part = open.shot.part.map(|p| (p, true, open.tool == Button::Move && !samples));
        let part = part.or(open.looks_at().map(|p| (p, true, false)));
        let part = part.or(open
            .target()
            .filter(|_| !buttons.iter().any(|(_, r)| r.has(open.pointer)))
            .map(|(t, is_window)| (t, is_window, false)));
        let written = open.writes.as_ref().and_then(|w| match &*open.shot.marks[w.at] {
            Mark::Text(t) => Some(t),
            _ => None,
        });
        let (color, size, sizes) = (self.color(&open), self.size(&open), open.sizes().unwrap_or(WIDTHS));
        let popup = open.popup;
        if popup == Some(Popup::Picker) {
            self.picker.show(color);
        }
        let version = self.picker.version;
        // What is in front is the last to be drawn.
        let options = buttons.iter().rev().filter_map(|(button, at)| match *button {
            Button::Choice(choice) => {
                let is_open = match popup {
                    Some(Popup::Picker) => choice == Choice::Color,
                    Some(Popup::Slider) => choice == Choice::Size,
                    None => false,
                };
                Some(Shown { choice, at: *at, color, is_open, version, size, sizes: sizes.clone() })
            }
            _ => None,
        });
        let options = options.collect::<Vec<_>>();
        let (cursor, chosen) = (written.map(Text::cursor), written.map(Text::boxes).unwrap_or_default());
        let all = &buttons;
        for (i, (w, m)) in open.windows.iter_mut().zip(&open.shot.monitors).enumerate() {
            if !w.stale {
                continue;
            }
            let corner = (m.area.x, m.area.y);
            let buttons = buttons.iter().filter(|(_, at)| m.area.overlap(*at).is_some()).filter_map(|(button, at)| {
                let color = match button {
                    Button::Undo if !open.shot.steps.can_undo() && open.writes.is_none() => OFF,
                    Button::Redo if !open.shot.steps.can_redo() => OFF,
                    _ if button.list().is_some() && button.list() == self.lists => selected(self.accent),
                    _ if *button == open.tool => selected(self.accent),
                    _ => self.accent,
                };
                Some((button.look(self.sizes.figure)?.0, color, at.from(corner)))
            });
            let shows = Shows {
                // With room for the handles.
                part: part
                    .filter(|(p, ..)| m.area.grown(8).overlap(*p).is_some())
                    .map(|(p, b, h)| (p.from(corner), b, h)),
                version: m.version,
                buttons: buttons.collect(),
                question: open.confirms.filter(|on| *on == i).and(open.asker.as_ref()).map(|a| a.app.clone()),
                name: name
                    .as_ref()
                    .filter(|(_, at)| m.area.overlap(*at).is_some())
                    .map(|(n, at)| (n.clone(), at.from(corner))),
                options: (options.iter().filter(|o| m.area.overlap(o.at).is_some()))
                    .map(|o| Shown { at: o.at.from(corner), ..o.clone() })
                    .collect(),
                no_options: no_options
                    .filter(|(_, at)| m.area.overlap(*at).is_some())
                    .map(|(text, at)| (text, at.from(corner))),
                cursor: cursor.map(|c| (c.from(corner), color)),
                chosen: chosen.iter().map(|r| r.from(corner)).collect(),
                history: (open.history.iter().filter(|i| m.area.overlap(i.at).is_some()))
                    .map(|i| Item { at: i.at.from(corner), ..i.clone() })
                    .collect(),
            };
            let hint = open.shot.part.is_none() && open.confirms.is_none() && i == open.shot.first;
            // Drawing a whole monitor again for nothing would slow down the others.
            if w.drawn.as_ref() == Some(&shows) {
                w.stale = false;
                continue;
            }
            let mut frame = m.dark.clone();
            if let Some((part, is_bright, handles)) = shows.part {
                if is_bright {
                    frame.show_solid(&open.shot.whole, part, corner);
                }
                frame.frame(part, self.accent, handles);
            }
            shows.chosen.iter().for_each(|r| frame.tint(*r));
            if let Some((cursor, color)) = shows.cursor {
                frame.fill(cursor, color);
            }
            for Item { look, at, .. } in &shows.history {
                match look {
                    Look::Around(color) => frame.frame(*at, *color, false),
                    Look::Handle => frame.dot((at.x + at.w / 2, at.y + at.h / 2), 0xffff_ffff),
                    _ => {}
                }
            }
            if let Some((text, at)) = shows.no_options {
                frame.put(self.labels.turned(text), (at.x, at.y));
            }
            for (symbol, color, at) in &shows.buttons {
                frame.put(self.labels.button(*symbol, *color), (at.x, at.y));
            }
            let bright = selected(self.accent);
            shows
                .options
                .iter()
                .for_each(|o| o.draw(&mut frame, &mut self.labels, &self.picker.picture, self.accent, bright));
            for Item { look, at, .. } in &shows.history {
                match look {
                    Look::Back => frame.put(self.labels.back(at.w, at.h), (at.x, at.y)),
                    Look::Row(symbol, text, state) => {
                        frame.put(self.labels.row(*symbol, text, *state, self.accent, (at.w, at.h)), (at.x, at.y));
                    }
                    Look::Window(text, shows, hovered) => {
                        frame.put(self.labels.window(text, *shows, *hovered, (at.w, at.h)), (at.x, at.y));
                    }
                    Look::Thumbnail(id) => {
                        if let Some(p) = open.shot.thumbnails.get(id) {
                            frame.put(p, (at.x + (at.w - p.w) / 2, at.y + (at.h - p.h) / 2));
                        }
                    }
                    Look::Switch(symbol, on) => {
                        let color = on.then_some(self.accent);
                        frame.put(self.labels.switch(*symbol, color, at.w), (at.x, at.y));
                    }
                    Look::Around(_) | Look::Handle => {}
                }
            }
            if let Some(app) = &shows.question {
                let text = format!(
                    "Never give {app} a picture?\nIt can't ask you again. To change that,\ngo to Permissions in Settings."
                );
                let text = self.labels.plain(&text).clone();
                let (x, y) = (frame.w / 2, frame.h / 2);
                let (w, top) = (text.w.max(2 * WIDE.0 + 10) + 48, y - text.h - 24);
                let high = y + 10 + WIDE.1 + 20 - top;
                frame.put(self.labels.back(w, high), (x - w / 2, top));
                frame.put(&text, (x - text.w / 2, top + 18));
                for (button, at) in all.iter().map(|(b, at)| (*b, at.from(corner))) {
                    let (text, color) = if button == Button::Back { ("Go back", OFF) } else { ("Never", self.accent) };
                    frame.put(self.labels.wide(text, color, WIDE), (at.x, at.y));
                }
            }
            if let Some((name, at)) = &shows.name {
                frame.put(self.labels.name(name), (at.x, at.y));
            }
            if hint {
                let hint = match &open.asker {
                    Some(asker) => format!(
                        "Give {} a picture of the screen?\nClick a window, or drag over an area\nEsc to give it nothing",
                        asker.app
                    ),
                    None => "Click a window, or drag over an area\nEsc to cancel".into(),
                };
                let hint = self.labels.hint(&hint);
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

    /// What the open list shows, and what is around marks.
    fn history(&self, open: &Open, buttons: &[(Button, Rect)]) -> Vec<Item> {
        let marks = &open.shot.marks;
        let around = |i: usize, color| marks.get(i).map(|m| (Look::Around(color), m.outline()));
        // While a text is written, a click elsewhere only ends it.
        let hovered = open
            .edit_at(buttons)
            .filter(|i| Some(*i) != open.selected && open.writes.is_none())
            .and_then(|i| around(i, HOVERED));
        // The handles at its ends say enough about a line.
        let boxed = open.selected.filter(|i| marks.get(*i).is_some_and(|m| !m.is_line()));
        let selected = boxed.and_then(|i| around(i, 0xffff_ffff));
        let grips = open.selected.filter(|_| open.tool == Button::Move).and_then(|i| marks.get(i)).map(|m| m.grips());
        let handles = grips.into_iter().flatten().map(|((x, y), _)| {
            let side = 2 * HANDLE + 1;
            (Look::Handle, Rect { x: x - HANDLE, y: y - HANDLE, w: side, h: side })
        });
        let items = hovered.into_iter().chain(selected).chain(handles).map(|(look, at)| Item { look, at, click: None });
        let mut items = items.collect::<Vec<_>>();
        let place = self.lists.and_then(|list| Some((list, open.list_row(list, buttons)?)));
        if let Some((list, (row, area))) = place {
            items.extend(match open.window_list(list) {
                Some(windows) => windows.items(row, area, open.pointer),
                // Without a part, one of the buttons can be there, but nothing was done yet.
                None if open.shot.part.is_none() => vec![],
                None => history::list(&open.shot.steps, row, area, open.pointer),
            });
        }
        items
    }

    /// What a button that goes down here takes hold of, if not of a button on the screen.
    fn hold_at(open: &Open) -> Hold {
        match open.tool {
            Button::Move => Hold::at(open.shot.part, open.pointer),
            // The others work anywhere.
            _ => Hold::Draw,
        }
    }

    fn has_shift(&mut self) -> bool {
        // Every key knows which others are down.
        self.keyboard.stroke(LEFT_SHIFT).modifiers.shift
    }

    /// A shape that is on its way changes right when Shift goes down or up.
    fn heed_shift(&mut self) {
        let neat = self.has_shift();
        if let Some(open) = self.open.as_mut().filter(|o| o.neat != neat) {
            open.neat = neat;
            open.lags |= open.hold.is_some() || open.moves.is_some();
        }
    }

    /// The text that a press here with Shift takes along.
    fn movable_text(&mut self, open: &Open, buttons: &[(Button, Rect)]) -> Option<usize> {
        if !self.has_shift() || buttons.iter().any(|(_, r)| r.has(open.pointer)) {
            return None;
        }
        let written = open.writes.as_ref().map(|w| w.at).filter(|_| open.writes_here());
        written.or_else(|| open.edit_at(buttons).filter(|_| open.tool == Button::Text))
    }

    /// Make the pointer look like what a press would do.
    fn show_pointer(&mut self) -> Result<()> {
        // It stays the same while something else follows it.
        let Some(open) = self.open.take_if(|o| o.slides.is_none()) else { return Ok(()) };
        let buttons = Self::buttons(&open);
        let on_button = buttons.iter().any(|(_, r)| r.has(open.pointer)) || open.on_history().is_some();
        let on_text = open.writes_here() && open.hold.is_none() && !on_button;
        // The shape of the mark can have turned around on the way.
        let grip = open.moves.as_ref().and_then(|m| m.2).or_else(|| open.grip_at(&buttons));
        let mark = open.selected.and_then(|i| open.shot.marks.get(i));
        let edges = grip.zip(mark).map(|(g, m)| m.edges(g));
        let on_edit = open.moves.is_some()
            || open.tool == Button::Move && open.edit_at(&buttons).is_some()
            || self.movable_text(&open, &buttons).is_some();
        let hold = open.hold.or_else(|| (!on_button).then(|| Self::hold_at(&open)));
        let (tool, color) = (open.tool, self.color(&open));
        let confirms = open.confirms.is_some();
        let sample = open.samples.map(|_| open.shot.color_at(open.pointer));
        // Of the text here, or of the next one
        let letters = if on_text { self.size(&open) } else { self.sizes.letters };
        self.open = Some(open);
        let pointer = match hold {
            _ if confirms => Pointer::Shape(Shape::Arrow),
            _ if sample.is_some() => Pointer::Sample(sample.unwrap_or(color), color),
            _ if edges.is_some_and(|e| e != 0) => Pointer::Shape(Shape::for_edges(edges.unwrap_or(0))),
            _ if edges.is_some() => Pointer::Shape(Shape::Cross),
            _ if on_edit => Pointer::Shape(Shape::Move),
            _ if on_text => Pointer::Bar(letters, color),
            Some(Hold::Draw) => match tool {
                Button::Text => Pointer::Bar(letters, color),
                Button::Pixelate => Pointer::Square(self.sizes.squares),
                _ => Pointer::Ring(self.sizes.width, color),
            },
            Some(hold) => Pointer::Shape(hold.shape()),
            None => Pointer::Shape(Shape::Arrow),
        };
        if std::mem::replace(&mut self.shape, pointer) != pointer {
            let (picture, middle) = match pointer {
                Pointer::Shape(shape) => return self.display.pointer(shape),
                Pointer::Ring(width, color) => Picture::ring(width, color),
                Pointer::Bar(height, color) => Picture::bar(height, color),
                Pointer::Sample(new, old) => Picture::sample(new, old),
                Pointer::Square(side) => Picture::square(side, self.accent),
            };
            self.display.pointer_image(&picture.pixels, (picture.w as u32, picture.h as u32), middle)?;
        }
        Ok(())
    }

    /// Ask whether they really mean never.
    fn confirm(&mut self) {
        let Some(open) = &mut self.open else { return };
        let monitors = &open.shot.monitors;
        open.confirms = Some(monitors.iter().position(|m| m.area.has(open.pointer)).unwrap_or(open.shot.first));
        open.popup = None;
        open.changed();
    }

    /// The pointer moved.
    fn point(&mut self) -> Result<()> {
        let Some(open) = &mut self.open else { return Ok(()) };
        if open.slides.is_some() || open.samples.is_some() {
            open.lags = true;
            return Ok(());
        }
        if open.moves.is_some() {
            open.lags = true;
            return self.show_pointer();
        }
        if let Some((from, goes)) = &mut open.chooses {
            // The hand can shake a little in a click.
            *goes |= (open.pointer.0 - from.0).abs().max((open.pointer.1 - from.1).abs()) >= STILL;
            open.lags |= *goes;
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
        if !pressed && self.open.as_ref().is_some_and(|o| o.slides.is_some()) {
            return self.stop_sliding(false);
        }
        if let Some(down) = self.open.as_mut().and_then(|o| o.samples.as_mut()) {
            // The button that began it goes up too.
            let was = std::mem::replace(down, pressed);
            return if was && !pressed { self.sample() } else { Ok(()) };
        }
        let Some(mut open) = self.open.take() else { return Ok(()) };
        let buttons = Self::buttons(&open);
        if open.confirms.is_some() {
            let on = buttons.iter().find(|(_, r)| r.has(open.pointer)).map(|(b, _)| *b);
            // Both the press and the release have to be on it.
            let was = std::mem::replace(&mut open.pressed, on.filter(|_| pressed));
            let clicked = on.filter(|b| !pressed && was == Some(*b));
            if clicked == Some(Button::Back) {
                open.confirms = None;
                open.changed();
            }
            self.open = Some(open);
            return if clicked == Some(Button::Confirm) { self.never() } else { self.show_pointer() };
        }
        if let Some(click) = open.on_history().filter(|_| pressed) {
            if let Some(click) = click {
                open.click(click);
                self.lists.take_if(|l| *l == List::Select);
            }
            self.open = Some(open);
            return self.show_pointer();
        }
        let on = buttons.iter().find(|(_, r)| r.has(open.pointer)).map(|(b, _)| *b);
        if pressed && on != Some(Button::Select) {
            self.lists.take_if(|l| *l == List::Select);
        }
        if let (true, Some(Button::Choice(choice))) = (pressed, on) {
            let at = buttons.iter().find(|(b, _)| Some(*b) == on).map(|(_, r)| *r);
            self.open = Some(open);
            return at.map_or(Ok(()), |at| self.choose(choice, at));
        }
        if pressed {
            open.pressed = on;
            // Only if the last click was on the same one.
            let last = open.clicked.take().filter(|(_, when)| when.elapsed() < DOUBLE).map(|(at, _)| at);
            if let (Some(grip), Some(at)) = (open.grip_at(&buttons), open.selected) {
                open.moves = Some((open.pointer, open.shot.marks[at].clone(), Some(grip)));
                open.changed();
            } else if self.movable_text(&open, &buttons).is_some() {
                // The one that is being written stays so. Another one ends it, which can change their numbers.
                if !open.writes_here() {
                    open.stop_writing();
                }
                if let Some(at) = self.movable_text(&open, &buttons) {
                    open.selected = Some(at);
                    open.moves = Some((open.pointer, open.shot.marks[at].clone(), None));
                }
                open.changed();
            } else if on.is_none() && open.writes_here() {
                let (here, at) = (open.pointer, open.writes.as_ref().map(|w| w.at));
                open.edit(|t| t.go_to(here, false));
                if last.is_some() && last == at {
                    open.edit(Text::choose_word);
                } else {
                    open.clicked = at.map(|at| (at, Instant::now()));
                }
                open.chooses = Some((here, false));
            } else if open.writes.is_some() && on.is_none_or(|b| b != Button::Text) {
                open.stop_writing();
            } else if let Some(at) = open.edit_at(&buttons).filter(|at| open.tool == Button::Text || last == Some(*at))
            {
                open.stop_writing();
                match *open.shot.marks[at] {
                    Mark::Text(_) => open.begin_editing(at),
                    _ => open.moves = Some((open.pointer, open.shot.marks[at].clone(), None)),
                }
            } else if on.is_none() && open.tool == Button::Text {
                let color = self.sizes.color.unwrap_or(self.accent);
                let text = Text::new(&self.labels.fonts, self.sizes.letters, color, open.pointer);
                open.selected = None;
                open.shot.put(Mark::Text(text), false);
                open.writes = Some(Writing { at: open.shot.marks.len() - 1, was: None });
                open.changed();
            } else if let Some(at) = open.edit_at(&buttons) {
                open.selected = Some(at);
                open.clicked = Some((at, Instant::now()));
                open.moves = Some((open.pointer, open.shot.marks[at].clone(), None));
                open.changed();
            } else if on.is_none() {
                open.selected = None;
                let hold = Self::hold_at(&open);
                match hold {
                    Hold::New(..) => open.shot.part = None,
                    Hold::Draw => {
                        let (from, to) = (open.pointer, open.pointer);
                        let (width, color) = (self.sizes.width, self.sizes.color.unwrap_or(self.accent));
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
        open.chooses = None;
        if let (Some((_, was, grip)), Some(at)) = (open.moves.take(), open.selected) {
            // For a text that is still being written, that is part of the same step.
            if open.writes.is_none() && !Rc::ptr_eq(&was, &open.shot.marks[at]) {
                open.shot.did(if grip.is_some() { Deed::Reshaped } else { Deed::Moved }, at);
            }
            open.changed();
        }
        match open.hold.take() {
            Some(Hold::New(..)) if open.shot.part.is_none_or(|p| p.w <= STILL && p.h <= STILL) => {
                open.shot.part = open.shot.target(open.pointer).map(|(r, _)| r);
                open.changed();
            }
            // A click makes no shape.
            Some(Hold::Draw) if matches!(open.shot.marks.last().map(|m| &**m), Some(Mark::Shape { from, to, .. } | Mark::Pixels { from, to, .. }) if from == to) =>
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
            open.selected = None;
            open.changed();
        }
        match clicked {
            Some(Button::Undo) => open.go(open.shot.steps.now().saturating_sub(1)),
            Some(Button::Redo) => open.go(open.shot.steps.now() + 1),
            _ => {}
        }
        if let Some(list) = clicked.and_then(Button::list) {
            self.lists = if self.lists == Some(list) { None } else { Some(list) };
            open.scrolled = 0;
        }
        open.changed();
        self.open = Some(open);
        match clicked {
            Some(Button::Copy) => self.copy(),
            Some(Button::Save) => self.save(),
            Some(Button::Give) => self.give(),
            Some(Button::Never) => {
                self.confirm();
                self.show_pointer()
            }
            Some(Button::Refuse) => self.close().map(drop),
            _ => self.show_pointer(),
        }
    }

    /// The wheel turned: what the tool makes gets larger or smaller.
    fn turn(&mut self, by: i32) -> Result<()> {
        let Some(open) = self.open.as_mut().filter(|o| o.confirms.is_none()) else { return Ok(()) };
        self.turned += by;
        // 120 is one notch, and up is negative.
        let notches = self.turned / 120;
        self.turned -= notches * 120;
        if notches == 0 {
            return Ok(());
        }
        if open.on_history().is_some() {
            let list = self.lists.filter(|l| *l != List::Steps);
            if let Some((list, (row, area))) = list.and_then(|l| Some((l, open.list_row(l, &Self::buttons(open))?))) {
                open.scrolled = open.window_list(list).map_or(0, |l| l.scrolled(notches, row, area));
                open.changed();
                return self.show_pointer();
            }
            open.stop_writing();
            open.go(open.shot.steps.now().saturating_add_signed(notches as isize));
            return Ok(());
        }
        if open.moves.is_some() || open.slides.is_some() || open.samples.is_some() {
            return Ok(());
        }
        let Some(sizes) = open.sizes() else { return Ok(()) };
        let subject = open.subject().filter(|_| open.writes.is_none());
        let new = resized(self.open.as_ref().map_or(0, |o| self.size(o)), notches, sizes);
        self.set_size(new);
        let Some(open) = &mut self.open else { return Ok(()) };
        if let Some(at) = subject {
            open.shot.did(Deed::Resized, at);
        } else if open.shot.before.is_some() {
            // Also what is being made just now.
            open.shot.change(|m| m.resize(new));
        }
        self.show_pointer()
    }

    /// A key for the text that is being written. False if it isn't for that.
    fn write(&mut self, code: u32) -> bool {
        let Some(open) = self.open.as_mut().filter(|o| o.writes.is_some()) else { return false };
        let stroke = self.keyboard.stroke(code);
        // It can't change while it is on its way. Esc puts it back.
        if open.moves.is_some() {
            if let (Some(Key::Escape), Some((_, was, _)), Some(at)) =
                (stroke.key, open.moves.take_if(|_| stroke.key == Some(Key::Escape)), open.selected)
            {
                open.shot.replace(at, was);
                open.lags = false;
                open.changed();
            }
            return true;
        }
        let ctrl = stroke.modifiers.ctrl;
        let go = match stroke.key {
            Some(Key::Escape) => {
                open.stop_writing();
                return true;
            }
            Some(Key::Letter(_)) => return false,
            Some(Key::Backspace) => {
                open.edit(Text::take_back);
                return true;
            }
            Some(Key::Delete) => {
                open.edit(Text::delete);
                return true;
            }
            Some(Key::Left) => Some(if ctrl { Go::LeftWord } else { Go::Left }),
            Some(Key::Right) => Some(if ctrl { Go::RightWord } else { Go::Right }),
            Some(Key::Up) => Some(Go::Up),
            Some(Key::Down) => Some(Go::Down),
            Some(Key::Home) => Some(Go::Home),
            Some(Key::End) => Some(Go::End),
            _ => None,
        };
        let more = if stroke.key == Some(Key::Enter) { "\n" } else { &stroke.text };
        match go {
            Some(go) => open.edit(|t| t.go(go, stroke.modifiers.shift)),
            None if more.is_empty() => {}
            None => open.edit(|t| t.write(more)),
        }
        true
    }

    /// Ctrl with A, C, X or V while a text is written. False for all else.
    fn clip(&mut self, code: u32) -> Result<bool> {
        let Some(open) = self.open.as_mut().filter(|o| o.writes.is_some() && o.moves.is_none()) else {
            return Ok(false);
        };
        let stroke = self.keyboard.stroke(code);
        let Some(Key::Letter(letter)) = stroke.key.filter(|_| stroke.modifiers.ctrl) else { return Ok(false) };
        match letter {
            'a' => open.edit(Text::choose_all),
            'c' | 'x' => {
                let mut piece = Piece::default();
                open.edit(|t| {
                    piece = t.chosen();
                    if letter == 'x' && !piece.text().is_empty() {
                        t.write("");
                    }
                });
                if !piece.text().is_empty() {
                    self.offer(piece.text().into(), &TEXT)?;
                    self.ours = Some(piece);
                }
            }
            'v' => {
                if let Some(piece) = &self.ours {
                    open.edit(|t| t.put(piece));
                } else if let Some((offer, format)) = self.offered {
                    let (text, to) = Incoming::new(MAX_PASTE)?;
                    self.display.paste(offer, format, &to)?;
                    self.pasting = Some((text, Instant::now() + PASTE_TIME));
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// What was asked for has come, or won't.
    fn paste(&mut self) {
        let Some((text, until)) = &mut self.pasting else { return };
        if !text.go_on() && *until > Instant::now() {
            return;
        }
        let bytes = text.take();
        self.pasting = None;
        // The end may be cut off in the middle of a letter.
        let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
        let text = text.trim_end_matches('\u{fffd}').replace('\t', "    ");
        let text = text.chars().filter(|c| *c == '\n' || !c.is_control()).collect::<String>();
        if let Some(open) = self.open.as_mut().filter(|_| !text.is_empty()) {
            open.edit(|t| t.write(&text));
        }
    }

    /// Have this ready for pasting. Only while our window has the keyboard.
    fn offer(&mut self, data: Vec<u8>, formats: &[&str]) -> Result<()> {
        self.copied = (self.copied.0.wrapping_add(1).max(1), Rc::new(data));
        self.ours = None;
        let formats = formats.iter().map(|f| f.to_string()).collect::<Vec<_>>();
        self.display.offer(Kind::Copied, self.copied.0, &formats)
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
            // Shift changes what a press does.
            self.show_pointer()?;
            if let Some(open) = &mut self.open {
                open.held.take_if(|h| h.0 == code);
            }
            return Ok(());
        }
        let escapes = self.keyboard.stroke(code).key == Some(Key::Escape);
        if self.open.as_ref().is_some_and(|o| o.slides.is_some()) {
            self.keyboard.update(code, true);
            return if escapes { self.stop_sliding(true) } else { Ok(()) };
        }
        if let Some(open) = self.open.as_mut().filter(|o| o.samples.is_some()) {
            if escapes {
                open.samples = None;
                open.changed();
            }
            self.keyboard.update(code, true);
            return self.show_pointer();
        }
        if let Some(open) = self.open.as_mut().filter(|o| o.confirms.is_some()) {
            if escapes {
                open.confirms = None;
                open.changed();
            }
            self.keyboard.update(code, true);
            return self.show_pointer();
        }
        if let Some(open) = self.open.as_mut().filter(|o| escapes && o.has_popup()) {
            open.popup = None;
            open.changed();
            self.keyboard.update(code, true);
            return self.show_pointer();
        }
        if escapes && self.lists.is_some_and(|l| l != List::Steps) {
            self.lists = None;
            self.open.iter_mut().for_each(Open::changed);
            self.keyboard.update(code, true);
            return self.show_pointer();
        }
        if self.is_ours(window) && self.clip(code)? {
            self.keyboard.update(code, true);
            return Ok(());
        }
        if self.is_ours(window) && self.write(code) {
            self.keyboard.update(code, true);
            let repeats = self.keyboard.repeats(code);
            if let Some(open) = self.open.as_mut().filter(|o| o.writes.is_some()) {
                open.held = repeats.then(|| (code, Instant::now() + REPEAT_DELAY));
            }
            return self.show_pointer();
        }
        // A modifier affects the keys after it, not itself.
        let stroke = self.keyboard.stroke(code);
        self.keyboard.update(code, true);
        if !self.is_ours(window) {
            return Ok(());
        }
        match stroke.key {
            Some(Key::Escape) => match self.open.as_mut().filter(|o| o.selected.is_some()) {
                Some(open) => {
                    // Back to where it was, if it is on its way.
                    if let (Some(at), Some((_, was, _))) = (open.selected.take(), open.moves.take()) {
                        open.shot.replace(at, was);
                    }
                    open.lags = false;
                    open.changed();
                }
                None => {
                    self.close()?;
                }
            },
            Some(Key::Delete | Key::Backspace) => {
                if let Some(open) = self.open.as_mut().filter(|o| o.moves.is_none()) {
                    if let Some(at) = open.selected.take() {
                        open.shot.delete(at);
                        open.changed();
                    }
                }
            }
            Some(Key::Letter(letter @ ('z' | 'y'))) if stroke.modifiers.ctrl => {
                if let Some(open) = self.open.as_mut().filter(|o| o.hold.is_none() && o.moves.is_none()) {
                    // An empty text is gone by that alone.
                    if open.stop_writing() {
                        let redoes = letter == 'y' || stroke.modifiers.shift;
                        open.go(open.shot.steps.now().saturating_add_signed(if redoes { 1 } else { -1 }));
                    }
                    open.changed();
                }
            }
            _ => {}
        }
        self.show_pointer()
    }

    fn copy(&mut self) -> Result<()> {
        let Some(open) = &self.open else { return Ok(()) };
        let Some(part) = open.shot.part else { return Ok(()) };
        let picture = open.shot.whole.cut(part).png()?;
        self.offer(picture, &[PNG])?;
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
        match (call.from.as_str(), call.member.as_str()) {
            ("files", "files-chosen") => {}
            (SHELL, "choose-shot") => return self.choose_shot(call),
            (SHELL, "forget-shot") => {
                self.bus.reply(&call, Ok((map([]), vec![])))?;
                let id = call.body.get("id").and_then(Value::int);
                let is_this = |o: &Open| o.asker.as_ref().is_some_and(|a| Some(a.id) == id);
                return if self.open.as_ref().is_some_and(is_this) { self.close().map(drop) } else { Ok(()) };
            }
            ("systemb", "gone") => {
                self.bus.reply(&call, Ok((map([]), vec![])))?;
                // Without the shell, nobody waits for the picture.
                let shell_left = call.body.get("program").and_then(Value::str) == Some(SHELL);
                if shell_left && self.open.as_ref().is_some_and(|o| o.asker.is_some()) {
                    self.close()?;
                }
                return Ok(());
            }
            _ => return self.bus.reply(&call, Err("no such method".into())),
        }
        self.bus.reply(&call, Ok((map([]), vec![])))?;
        let id = call.body.get("id").and_then(Value::int).unwrap_or(0);
        let Some(shot) = self.saving.remove(&id) else { return Ok(()) };
        let path = call.body.get("paths").and_then(Value::list).and_then(|p| p.first()).and_then(Value::str);
        match path {
            Some(path) => drop(write(&shot, path.into())),
            // Not saved after all. It is still there, unless another one is by now.
            None if self.open.is_none() => self.open(shot, None)?,
            None => {}
        }
        Ok(())
    }

    /// An app wants a picture. The shell knows that it may ask.
    fn choose_shot(&mut self, call: Call) -> Result<()> {
        let one = |key: &str| call.body.get(key).and_then(Value::str).filter(|v| !v.is_empty()).map(String::from);
        let id = call.body.get("id").and_then(Value::int);
        let (Some(id), Some(app), Some(path)) = (id, one("app"), one("path")) else {
            return self.bus.reply(&call, Err("it needs id, app and path".into()));
        };
        let rules = call.body.get("rules").and_then(Value::bool) == Some(true);
        // The user may be making one already.
        let taken = self.open.is_none();
        self.bus.reply(&call, Ok((map([("taken", taken.into())]), vec![])))?;
        if !taken {
            return Ok(());
        }
        match self.bus.call("systemb", "tell-when-gone", map([("program", SHELL.into())]), &[]) {
            Err(e) if e.kind() != ErrorKind::Other => return Err(e),
            _ => {}
        }
        match self.take() {
            Ok(shot) => self.open(shot, Some(Asker { id, app, path: path.into(), rules })),
            Err(e) => {
                eprintln!("bw-screenshot: {e}");
                self.tell_shell(id, false, false)
            }
        }
    }

    fn event(&mut self, event: Event) -> Result<()> {
        if self.monitors.hear(&event) {
            // The picture is of monitors that aren't like that any more.
            self.close()?;
            return Ok(());
        }
        match event {
            Event::Screenshot if self.open.is_none() => match self.take() {
                Ok(shot) => self.open(shot, None)?,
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
            Event::Key { window, code, pressed } => {
                self.key(window, code, pressed)?;
                self.heed_shift();
            }
            Event::Held { code, .. } => {
                self.keyboard.update(code, true);
                self.heed_shift();
            }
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
                self.heed_shift();
            }
            Event::Close { window } if self.is_ours(window) => {
                self.close()?;
            }
            Event::Offer { kind: Kind::Copied, offer, .. } => {
                let formats = self.display.formats(Kind::Copied, offer).unwrap_or_default();
                self.offered = TEXT.into_iter().find(|t| formats.iter().any(|f| f == t)).map(|t| (offer, t));
            }
            Event::Cancelled { kind: Kind::Copied, source } if source == self.copied.0 => {
                (self.copied.1, self.ours) = (Rc::default(), None);
            }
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
            self.paste();
            while self.pasting.is_none() {
                let Some(event) = self.waiting.pop_front() else { break };
                self.event(event)?;
            }
            while let Some(event) = self.display.next_event()? {
                if self.pasting.is_some() {
                    self.waiting.push_back(event);
                } else {
                    self.event(event)?;
                }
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
            let held = self.open.as_ref().and_then(|o| o.held).map(|(_, at)| at);
            let next = held.into_iter().chain(self.pasting.as_ref().map(|p| p.1)).min();
            let more = self.outgoing.waits().chain(self.pasting.as_ref().map(|p| p.0.wait())).collect();
            self.display.wait_with(&self.bus, more, next.map(|at| at.saturating_duration_since(Instant::now())))?;
        }
    }
}

/// Where pictures are saved, unless the user says otherwise.
fn folder() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/".into())).join("Pictures/Screenshots")
}

fn write(shot: &Shot, path: PathBuf) -> bool {
    let Some(part) = shot.part else { return false };
    if let Err(e) = shot.whole.cut(part).png().and_then(|png| std::fs::write(&path, png)) {
        eprintln!("bw-screenshot: can't save {}: {e}", path.display());
        return false;
    }
    true
}

fn start() -> Result<()> {
    let mut bus = Bus::connect()?;
    let display = Display::open(&mut bus)?;
    let labels = Labels::new();
    let mut tool = Tool {
        bus,
        display,
        monitors: Monitors::default(),
        picker: Picker::new(&labels.fonts, 0),
        labels,
        accent: 0,
        open: None,
        shape: Pointer::Shape(Shape::Arrow),
        keyboard: Keyboard::new()?,
        sizes: Sizes { color: None, width: 4, letters: 24, squares: 12, figure: Figure::Rectangle },
        locks: 0,
        turned: 0,
        saving: BTreeMap::new(),
        asked: 0,
        lists: None,
        copied: (0, Rc::default()),
        outgoing: Outgoing::default(),
        ours: None,
        offered: None,
        pasting: None,
        waiting: VecDeque::new(),
    };
    tool.run()
}

fn main() {
    if let Err(e) = start() {
        eprintln!("bw-screenshot: {e}");
        std::process::exit(1);
    }
}
