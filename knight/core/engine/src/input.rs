// SPDX-License-Identifier: MIT
//! Pointer, keyboard and text input.
use crate::css::States;
use crate::text;
use crate::tree::{Field, Id, Kind, Press, Rect, Ui};
use cosmic_text::{Buffer, Cursor, Motion};
pub use knight::{Action, Event, Key, Modifiers, TextInput};

/// Entries hold a single line without control characters.
pub(crate) fn one_line(text: &str) -> String {
    let bad = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
    text.chars().filter(|c| !bad(*c) || c.is_whitespace()).map(|c| if bad(c) { ' ' } else { c }).collect()
}

/// How far the pointer has to move to drag something, in pixels.
const DRAG_FROM: f32 = 5.0;

/// Longest text an entry takes, in bytes.
const MAX_TEXT: usize = 64 * 1024;

impl Field {
    pub fn selection(&self) -> std::ops::Range<usize> {
        self.cursor.min(self.anchor)..self.cursor.max(self.anchor)
    }

    /// The text with the preedit in it, and the cursor's position there.
    pub fn shown(&self) -> (String, usize) {
        let mut text = self.text.clone();
        text.insert_str(self.cursor, &self.preedit.0);
        (text, self.cursor + self.preedit.1)
    }

    /// What the user sees of it, and where a byte position is in that.
    pub fn looks(&self) -> String {
        let shown = self.shown().0;
        match self.hidden {
            Some(c) => shown.chars().map(|_| c).collect(),
            None => shown,
        }
    }

    pub fn place(&self, at: usize) -> usize {
        match self.hidden {
            Some(c) => self.shown().0[..at].chars().count() * c.len_utf8(),
            None => at,
        }
    }

    fn unplace(&self, at: usize) -> usize {
        let Some(c) = self.hidden else { return at };
        let shown = self.shown().0;
        shown.char_indices().nth(at / c.len_utf8()).map_or(shown.len(), |(i, _)| i)
    }

    fn replace(&mut self, range: std::ops::Range<usize>, new: &str) {
        self.text.replace_range(range.clone(), new);
        self.cursor = range.start + new.len();
        self.anchor = self.cursor;
    }
}

/// Right-to-left text starts at the right edge if there is room.
pub(crate) fn text_left(area: Rect, lines: &Buffer) -> f32 {
    let room = area.w - text::size(lines).0;
    let rtl = lines.is_rtl(0) == Some(true);
    area.x + if rtl && room > 0.0 && lines.size().0.is_none() { room } else { 0.0 }
}

/// How wide the part next to a scroll bar is that belongs to it.
const BAR: f32 = 12.0;
/// How short it can be, so that it can be found and grabbed.
const SHORTEST: f32 = 28.0;

/// Where the bar of something is that shows this part of its content.
pub(crate) fn scroll_bar(area: Rect, offset: f32, content: f32) -> Option<Rect> {
    let h = bar_height(area, content);
    let y = area.y + offset / (content - area.h) * (area.h - h);
    (content > area.h).then_some(Rect { x: area.x + area.w - 6.0, y: y + 2.0, w: 4.0, h: h - 4.0 })
}

fn bar_height(area: Rect, content: f32) -> f32 {
    (area.h * area.h / content).max(SHORTEST).min(area.h)
}

/// Room for exactly one line, in the middle of where it goes.
pub(crate) fn line_in(area: Rect, lines: &Buffer) -> Rect {
    let h = text::size(lines).1;
    Rect { y: area.y + ((area.h - h) / 2.0).floor(), h, ..area }
}

/// Where the cursor is, from the start of the line.
pub(crate) fn cursor_x(lines: &Buffer, at: usize) -> f32 {
    lines.layout_runs().next().and_then(|r| r.cursor_position(&Cursor::new(0, at))).unwrap_or(0.0)
}

impl Ui {
    /// Handle an event. For keys, returns whether it was used.
    pub fn event(&mut self, event: Event) -> bool {
        self.sync();
        match event {
            Event::PointerMove { x, y } => self.pointer_at(Some((x, y))),
            Event::PointerLeave => {
                self.scrolling = None;
                self.pointer_at(None);
            }
            Event::Button { button: 1, pressed, x, y } => {
                self.pointer_at(Some((x, y)));
                if pressed {
                    self.press(x, y);
                } else {
                    self.release(x, y);
                }
            }
            Event::Button { button: 3, pressed: true, x, y } => {
                self.pointer_at(Some((x, y)));
                let id = self.control_at(x, y).unwrap_or(self.root());
                if self.can_use(id) {
                    self.actions.push(Action::Menu(id));
                }
            }
            Event::Button { .. } => {}
            Event::Scroll { y } => {
                let above = self.hover.map(|h| self.ancestors(h)).unwrap_or_default();
                return above.into_iter().any(|id| self.scroll_by(id, y));
            }
            Event::Key { key, modifiers, repeat } => return self.key(key, modifiers, repeat),
            Event::Text(text) => {
                let Some(id) = self.focused_entry() else { return false };
                self.insert(id, &text);
            }
            Event::Preedit(text, cursor) => {
                let Some(id) = self.focused_entry() else { return false };
                let text = one_line(&text);
                let cursor = if text.is_char_boundary(cursor) { cursor } else { text.len() };
                let f = self.field(id);
                if f.preedit != (text.clone(), cursor) {
                    f.preedit = (text, cursor);
                    self.edited(id);
                }
            }
            Event::WindowFocus(on) => self.set_state(self.root(), States::BACKDROP, !on),
        }
        true
    }

    /// What happened since the last call.
    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.actions)
    }

    /// Whether the user can see and operate a widget.
    pub(crate) fn can_use(&self, id: Id) -> bool {
        self.ancestors(id).last() == Some(&self.root()) && self.shows(id)
    }
    /// The same in any tree: a toolkit has one for each of its windows.
    pub(crate) fn shows(&self, id: Id) -> bool {
        self.ancestors(id).iter().all(|a| self.node(*a).visible && self.node(*a).enabled())
    }

    /// Whether the pointer is on text that can be edited.
    pub fn points_at_text(&self) -> bool {
        self.hover.is_some_and(|h| self.ancestors(h).iter().any(|a| matches!(self.node(*a).kind, Kind::Entry(_))))
    }

    fn is_control(&self, id: Id) -> bool {
        let node = self.node(id);
        node.focusable
            || matches!(node.kind, Kind::Button { .. } | Kind::Switch { .. } | Kind::Slider { .. } | Kind::Entry(_))
    }

    // Pointer.

    /// The innermost widget at a point.
    fn find(&self, x: f32, y: f32) -> Option<Id> {
        let mut id = self.root();
        if !self.node(id).rect.contains(x, y) {
            return None;
        }
        loop {
            let n = self.node(id);
            if matches!(n.kind, Kind::Scroll { .. }) && !n.content().contains(x, y) {
                return Some(id);
            }
            let hit = |c: &&Id| self.node(**c).visible && self.node(**c).rect.contains(x, y);
            match n.children.iter().rev().find(hit) {
                Some(c) => id = *c,
                None => return Some(id),
            }
        }
    }

    /// The button, entry or other thing to use at a point.
    pub fn control_at(&self, x: f32, y: f32) -> Option<Id> {
        self.ancestors(self.find(x, y)?).into_iter().find(|id| self.is_control(*id))
    }

    fn hover_over(&mut self, new: Option<Id>) {
        if new != self.hover {
            let old = std::mem::replace(&mut self.hover, new);
            for (id, on) in [(old, false), (new, true)] {
                for id in id.map(|id| self.ancestors(id)).unwrap_or_default() {
                    self.set_state(id, States::HOVER, on);
                }
            }
        }
    }

    /// Widgets may have moved while the pointer rests.
    pub(crate) fn hover_again(&mut self) {
        if self.hover.is_some() && self.grab.is_none() {
            self.hover_over(self.find(self.pointer.0, self.pointer.1));
        }
    }

    fn pointer_at(&mut self, at: Option<(f32, f32)>) {
        self.pointer = at.unwrap_or(self.pointer);
        self.hover_over(at.and_then(|(x, y)| self.find(x, y)));
        if let (Some((id, from)), Some((_, y))) = (self.scrolling, at) {
            return self.drag_bar(id, y - from);
        }
        let (Some(grab), Some((x, y))) = (self.grab, at) else { return };
        if let Some((from_x, from_y, moving)) = &mut self.drag {
            // A click is never quite still.
            *moving |= (x - *from_x).hypot(y - *from_y) >= DRAG_FROM;
            if *moving {
                self.actions.push(Action::Drag(grab, x, y));
            }
            return;
        }
        match self.node(grab).kind {
            Kind::Slider { .. } => self.drag_slider(grab, x),
            Kind::Entry(_) => {
                let to = self.position_at(grab, x);
                self.move_cursor(grab, to, true);
            }
            _ => {}
        }
    }

    fn press(&mut self, x: f32, y: f32) {
        self.show_focus = false;
        self.drag = None;
        let over = self.find(x, y).map(|id| self.ancestors(id)).unwrap_or_default();
        if let Some((id, bar)) = over.iter().find_map(|a| Some((*a, self.bar_at(*a, x)?))) {
            // Beside it, its middle goes there.
            let from = if y >= bar.y && y < bar.y + bar.h { y - bar.y } else { bar.h / 2.0 };
            self.scrolling = Some((id, from));
            return self.drag_bar(id, y - from);
        }
        if let Some(id) = over.into_iter().find(|a| self.node(*a).draggable && self.can_use(*a)) {
            self.focus(Some(id));
            self.grab = Some(id);
            self.drag = Some((x, y, false));
            return self.set_state(id, States::ACTIVE, true);
        }
        let Some(id) = self.control_at(x, y) else {
            let above = self.find(x, y).map(|id| self.ancestors(id)).unwrap_or_default();
            if above.iter().any(|a| self.node(*a).classes.iter().any(|c| c == "headerbar")) {
                self.actions.push(Action::MoveWindow);
            }
            return;
        };
        if !self.can_use(id) {
            return;
        }
        self.focus(Some(id));
        self.grab = Some(id);
        self.set_state(id, States::ACTIVE, true);
        match self.node(id).kind {
            Kind::Slider { .. } => self.drag_slider(id, x),
            Kind::Entry(_) => {
                let to = self.position_at(id, x);
                self.move_cursor(id, to, false);
            }
            _ => {}
        }
    }

    /// The scroll bar of a widget, if this is where it moves.
    fn bar_at(&self, id: Id, x: f32) -> Option<Rect> {
        let (n, area) = (self.node(id), self.node(id).content());
        let Kind::Scroll { offset, content } = n.kind else { return None };
        scroll_bar(area, offset, content).filter(|_| x >= area.x + area.w - BAR && self.can_use(id))
    }

    /// Scroll so that the bar begins here.
    fn drag_bar(&mut self, id: Id, top: f32) {
        let area = self.node(id).content();
        let Kind::Scroll { offset, content } = self.node(id).kind else { return };
        let room = (area.h - bar_height(area, content)).max(1.0);
        self.scroll_by(id, (top - 2.0 - area.y) / room * (content - area.h) - offset);
    }

    fn release(&mut self, x: f32, y: f32) {
        if self.scrolling.take().is_some() {
            return;
        }
        let Some(id) = self.grab.take() else { return };
        self.set_state(id, States::ACTIVE, false);
        if let Some((_, _, moved)) = self.drag.take() {
            return self.actions.push(if moved { Action::Drop(id, x, y) } else { Action::Clicked(id) });
        }
        if self.control_at(x, y) == Some(id) {
            self.activate(id);
        }
    }

    /// Do what a click on this widget does.
    pub(crate) fn activate(&mut self, id: Id) {
        match self.node(id).kind {
            Kind::Button { press: Press::Click, .. } => self.actions.push(Action::Clicked(id)),
            // Pressing the chosen one of a group doesn't let go of it.
            Kind::Button { press: Press::Radio, on: true } => {}
            Kind::Button { on, .. } | Kind::Switch { on } => {
                self.set_on(id, !on);
                self.actions.push(Action::Toggled(id, !on));
            }
            _ => {}
        }
    }

    /// Forget about what is being dragged.
    pub fn stop_drag(&mut self) {
        if self.drag.take().is_some() {
            if let Some(id) = self.grab.take() {
                self.set_state(id, States::ACTIVE, false);
            }
        }
    }

    /// Where the pointer was last.
    pub fn pointer(&self) -> (f32, f32) {
        self.pointer
    }

    fn drag_slider(&mut self, id: Id, x: f32) {
        let n = self.node(id);
        let Kind::Slider { min, max, .. } = n.kind else { return };
        let (area, handle) = (n.content(), n.part("slider").min_width);
        let part = ((x - area.x - handle / 2.0) / (area.w - handle).max(1.0)).clamp(0.0, 1.0);
        self.slide(id, min + (max - min) * part as f64);
    }

    pub(crate) fn slide(&mut self, id: Id, to: f64) {
        if self.set_value(id, to) {
            self.actions.push(Action::Changed(id));
        }
    }

    fn scroll_by(&mut self, id: Id, by: f32) -> bool {
        let h = self.node(id).content().h;
        let Kind::Scroll { offset, content } = &mut self.node_mut(id).kind else { return false };
        let to = (*offset + by).clamp(0.0, (*content - h).max(0.0));
        let moved = to != *offset;
        *offset = to;
        self.relayout |= moved;
        moved
    }

    // Focus.

    pub fn focused(&self) -> Option<Id> {
        self.focus
    }

    /// Give a control the keyboard.
    pub fn focus(&mut self, to: Option<Id>) {
        self.sync();
        let to = to.filter(|id| self.is_control(*id) && self.can_use(*id));
        let old = self.focus;
        if let Some(old) = old {
            for s in [States::FOCUS, States::FOCUS_VISIBLE] {
                self.set_state(old, s, false);
            }
            self.ancestors(old).into_iter().for_each(|a| self.set_state(a, States::FOCUS_WITHIN, false));
            if to != self.focus && self.focused_entry().is_some() {
                self.field(old).preedit = Default::default();
                self.edited(old);
            }
        }
        self.focus = to;
        if let Some(new) = to {
            self.set_state(new, States::FOCUS, true);
            self.set_state(new, States::FOCUS_VISIBLE, self.show_focus);
            self.ancestors(new).into_iter().for_each(|a| self.set_state(a, States::FOCUS_WITHIN, true));
        }
        if let Some(old) = old.filter(|old| Some(*old) != to && self.exists(*old)) {
            self.publish_focus(old, false);
        }
        if let Some(new) = to {
            self.publish_focus(new, true);
        }
    }

    /// Everything Tab stops at, in order.
    fn stops(&self) -> Vec<Id> {
        let (mut list, mut todo) = (vec![], vec![self.root()]);
        while let Some(id) = todo.pop() {
            let n = self.node(id);
            if !n.visible || !n.enabled() {
                continue;
            }
            // A group is one stop: the chosen one, or else the first.
            let skip = matches!(n.kind, Kind::Button { press: Press::Radio, on: false }) && {
                let group: Vec<Id> = self.radio_group(id).into_iter().filter(|g| self.can_use(*g)).collect();
                *group.iter().find(|g| self.is_on(**g)).unwrap_or(&group[0]) != id
            };
            if self.is_control(id) && !skip {
                list.push(id);
            }
            todo.extend(n.children.iter().rev());
        }
        list
    }

    fn focus_from_keyboard(&mut self, id: Id) {
        self.show_focus = true;
        self.focus(Some(id));
        self.reveal(id);
    }

    /// Scroll so that a widget can be seen.
    pub fn reveal(&mut self, id: Id) {
        let r = self.node(id).rect;
        for a in self.ancestors(id) {
            if let Kind::Scroll { .. } = self.node(a).kind {
                let view = self.node(a).content();
                let (above, below) = (r.y - view.y - 8.0, r.y + r.h + 8.0 - view.y - view.h);
                self.scroll_by(a, if above < 0.0 { above } else { below.max(0.0) });
            }
        }
    }

    // Keyboard.

    fn key(&mut self, key: Key, m: Modifiers, repeat: bool) -> bool {
        if let Key::Tab = key {
            let stops = self.stops();
            if stops.is_empty() || m.ctrl || m.alt {
                return false;
            }
            let last = stops.len() - 1;
            // One of a group that isn't the stop counts as the stop.
            let group = self.focus.map(|f| self.radio_group(f)).unwrap_or_default();
            let at = stops
                .iter()
                .position(|s| Some(*s) == self.focus || group.contains(s) && group.contains(&self.focus.unwrap()));
            let next = match (at, m.shift) {
                (None, false) => 0,
                (None, true) => last,
                (Some(i), false) => (i + 1) % (last + 1),
                (Some(i), true) => (i + last) % (last + 1),
            };
            self.focus_from_keyboard(stops[next]);
            return true;
        }
        let Some(id) = self.focus else { return self.page(self.root(), key) };
        let used = match self.node(id).kind {
            Kind::Entry(_) => self.edit(id, key, m),
            _ if m.ctrl || m.alt => false,
            Kind::Slider { min, max, step, value } => {
                let to = match key {
                    Key::Left | Key::Down => value - step,
                    Key::Right | Key::Up => value + step,
                    Key::PageDown => value - (max - min) / 10.0,
                    Key::PageUp => value + (max - min) / 10.0,
                    Key::Home => min,
                    Key::End => max,
                    _ => return false,
                };
                self.slide(id, to);
                true
            }
            Kind::Button { .. } | Kind::Switch { .. } => match key {
                Key::Enter | Key::Space => {
                    if !repeat {
                        self.activate(id);
                    }
                    true
                }
                Key::Left | Key::Up | Key::Right | Key::Down => {
                    self.move_in_group(id, matches!(key, Key::Right | Key::Down))
                }
                _ => false,
            },
            // Only focusable: the keys are for the program.
            _ => false,
        };
        used || self.page(id, key)
    }

    /// Choose the next one of a radio group.
    fn move_in_group(&mut self, id: Id, forward: bool) -> bool {
        if !matches!(self.node(id).kind, Kind::Button { press: Press::Radio, .. }) {
            return false;
        }
        let group: Vec<Id> = self.radio_group(id).into_iter().filter(|g| self.can_use(*g)).collect();
        let i = group.iter().position(|g| *g == id).unwrap_or(0);
        let n = group.len().max(1);
        let to = group[(i + if forward { 1 } else { n - 1 }) % n];
        if to != id {
            self.focus_from_keyboard(to);
            self.activate(to);
        }
        true
    }

    fn page(&mut self, from: Id, key: Key) -> bool {
        // Without focus, scroll whatever comes first.
        let mut list = self.ancestors(from);
        let mut below = vec![from];
        while let Some(id) = below.pop() {
            below.extend(self.node(id).children.iter().rev());
            list.push(id);
        }
        let Some(id) = list.into_iter().find(|id| matches!(self.node(*id).kind, Kind::Scroll { .. })) else {
            return false;
        };
        let page = self.node(id).content().h * 0.9;
        match key {
            Key::PageDown => self.scroll_by(id, page),
            Key::PageUp => self.scroll_by(id, -page),
            _ => false,
        }
    }

    // Entries.

    pub(crate) fn end_preedit(&mut self, id: Id) {
        if matches!(self.node(id).kind, Kind::Entry(_)) {
            self.field(id).preedit = Default::default();
            self.edited(id);
        }
    }

    fn field(&mut self, id: Id) -> &mut Field {
        match &mut self.node_mut(id).kind {
            Kind::Entry(f) => f,
            _ => unreachable!("not an entry"),
        }
    }

    fn focused_entry(&self) -> Option<Id> {
        self.focus.filter(|f| matches!(self.node(*f).kind, Kind::Entry(_)))
    }

    /// Something about the text or cursor changed.
    pub(crate) fn edited(&mut self, id: Id) {
        self.node_mut(id).lines = None;
        self.redraw = true;
        self.show_cursor();
        self.publish(id);
    }

    pub(crate) fn lay_out_entry(&mut self, id: Id) {
        let n = self.node(id);
        if let (Kind::Entry(f), None) = (&n.kind, &n.lines) {
            let (text, style) = (f.looks(), n.style.clone());
            let lines = self.fonts.get().layout(&text, &[], &style, None);
            self.node_mut(id).lines = Some((None, lines));
        }
    }

    /// Move the focused entry's text so that the cursor is visible.
    pub(crate) fn show_cursor(&mut self) {
        let Some(id) = self.focused_entry() else { return };
        self.lay_out_entry(id);
        let n = self.node(id);
        let (area, lines) = (n.content(), &n.lines.as_ref().unwrap().1);
        let Kind::Entry(f) = &n.kind else { return };
        let (x, width) = (cursor_x(lines, f.place(f.shown().1)), text::size(lines).0);
        // Room for the cursor itself at the end.
        let most = (width + 2.0 - area.w).max(0.0);
        let to = f.scroll.clamp((x + 2.0 - area.w).clamp(0.0, x.max(0.0)), x.max(0.0)).min(most);
        self.field(id).scroll = to;
    }

    pub(crate) fn insert(&mut self, id: Id, text: &str) {
        let mut text = one_line(text);
        let f = self.field(id);
        f.preedit = Default::default();
        let range = f.selection();
        let mut room = MAX_TEXT.saturating_sub(f.text.len() - range.len()).min(text.len());
        while !text.is_char_boundary(room) {
            room -= 1;
        }
        text.truncate(room);
        let changed = !text.is_empty();
        if changed {
            f.replace(range, &text);
        }
        self.edited(id);
        if changed {
            self.actions.push(Action::Changed(id));
        }
    }

    pub(crate) fn position_at(&mut self, id: Id, x: f32) -> usize {
        self.lay_out_entry(id);
        let n = self.node(id);
        let lines = &n.lines.as_ref().unwrap().1;
        let Kind::Entry(f) = &n.kind else { return 0 };
        let at = lines.hit(x - text_left(n.content(), lines) + f.scroll, 0.0).map_or(0, |c| c.index);
        let at = f.unplace(at);
        // The laid out text may have a preedit in it.
        let at = if at > f.cursor { at.saturating_sub(f.preedit.0.len()).max(f.cursor) } else { at };
        at.min(f.text.len())
    }

    pub(crate) fn move_cursor(&mut self, id: Id, to: usize, select: bool) {
        let f = self.field(id);
        let before = (f.cursor, f.anchor);
        if !std::mem::take(&mut f.preedit).0.is_empty() {
            self.node_mut(id).lines = None;
        }
        let f = self.field(id);
        f.cursor = to;
        if !select {
            f.anchor = to;
        }
        if before != (f.cursor, f.anchor) {
            self.redraw = true;
            self.publish(id);
        }
        self.show_cursor();
    }

    /// Where a movement from the cursor ends.
    fn target(&mut self, id: Id, motion: Motion) -> usize {
        self.lay_out_entry(id);
        // Where words are is a secret too.
        let motion = match (motion, self.field(id).hidden) {
            (Motion::LeftWord | Motion::PreviousWord, Some(_)) => return 0,
            (Motion::RightWord | Motion::NextWord, Some(_)) => return self.field(id).text.len(),
            (m, _) => m,
        };
        let f = self.field(id);
        let from = Cursor::new(0, f.place(f.cursor));
        // Taken out, since the fonts are needed too.
        let mut lines = self.node_mut(id).lines.take().unwrap();
        let to = lines.1.cursor_motion(&mut self.fonts.get().system, from, None, motion);
        self.node_mut(id).lines = Some(lines);
        let f = self.field(id);
        f.unplace(to.map_or(from.index, |(c, _)| c.index)).min(f.text.len())
    }

    pub(crate) fn edit(&mut self, id: Id, key: Key, m: Modifiers) -> bool {
        if m.alt {
            return false;
        }
        // Positions are in the finished text only.
        if !std::mem::take(&mut self.field(id).preedit).0.is_empty() {
            self.edited(id);
        }
        let selection = self.field(id).selection();
        let selected = self.field(id).text[selection.clone()].to_string();
        let end = self.field(id).text.len();
        let motion = match key {
            Key::Left if m.ctrl => Motion::LeftWord,
            Key::Right if m.ctrl => Motion::RightWord,
            Key::Left => Motion::Left,
            Key::Right => Motion::Right,
            Key::Backspace if m.ctrl => Motion::PreviousWord,
            Key::Delete if m.ctrl => Motion::NextWord,
            Key::Backspace => Motion::Previous,
            Key::Delete => Motion::Next,
            Key::Home | Key::End => {
                self.move_cursor(id, if key == Key::Home { 0 } else { end }, m.shift);
                return true;
            }
            Key::Enter => {
                self.actions.push(Action::Submitted(id));
                return true;
            }
            Key::Letter('a') if m.ctrl => {
                self.move_cursor(id, 0, false);
                self.move_cursor(id, end, true);
                return true;
            }
            Key::Letter('v') if m.ctrl => {
                self.actions.push(Action::Paste);
                return true;
            }
            Key::Letter(c @ ('c' | 'x')) if m.ctrl => {
                // Passwords stay where they are.
                if !selected.is_empty() && self.field(id).hidden.is_none() {
                    self.actions.push(Action::Copy(selected));
                    if c == 'x' {
                        self.delete(id, selection);
                    }
                }
                return true;
            }
            _ => return false,
        };
        let to = self.target(id, motion);
        let cursor = self.field(id).cursor;
        if matches!(key, Key::Backspace | Key::Delete) {
            self.delete(id, if selection.is_empty() { cursor.min(to)..cursor.max(to) } else { selection });
        } else if !selection.is_empty() && !m.shift && !m.ctrl {
            // Letting go of a selection goes to its end on that side.
            let lines = &self.node(id).lines.as_ref().unwrap().1;
            let Kind::Entry(f) = &self.node(id).kind else { return true };
            let x = |at| cursor_x(lines, f.place(at));
            let start_is_left = x(selection.start) <= x(selection.end);
            let to = if start_is_left == (key == Key::Left) { selection.start } else { selection.end };
            self.move_cursor(id, to, false);
        } else {
            self.move_cursor(id, to, m.shift);
        }
        true
    }

    fn delete(&mut self, id: Id, range: std::ops::Range<usize>) {
        if !range.is_empty() {
            self.field(id).replace(range, "");
            self.edited(id);
            self.actions.push(Action::Changed(id));
        }
    }

    /// Where typed text goes, for input methods. None if nowhere.
    pub fn text_input(&mut self) -> Option<TextInput> {
        let id = self.focused_entry()?;
        self.lay_out_entry(id);
        let n = self.node(id);
        let (area, lines) = (n.content(), &n.lines.as_ref().unwrap().1);
        let Kind::Entry(f) = &n.kind else { return None };
        let x = text_left(area, lines) + cursor_x(lines, f.place(f.shown().1)) - f.scroll;
        let cursor = Rect { x, w: 1.0, ..line_in(area, lines) };
        Some(TextInput { entry: id, cursor, text: f.text.clone(), selection: f.selection() })
    }
}
