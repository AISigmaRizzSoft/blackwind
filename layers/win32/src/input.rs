// SPDX-License-Identifier: MIT
//! The pointer, the keyboard, and which window has it.
use crate::keyboard::Keyboard;
use crate::{Id, Key, Layer};
use bw32::{Drag, Notice};
use bw_app::titlebar::{Button, Used};
use bwos::{Access, Handle, SharedMemory};
use bwwm::{Shape, BOTTOM, LEFT, MAXIMIZED, MAX_CURSOR, MINIMIZED, RIGHT, TOP};
use std::collections::BTreeMap;
use std::io::Result;
use std::time::{Duration, Instant};

const REPEAT_DELAY: Duration = Duration::from_millis(500);
const REPEAT_EVERY: Duration = Duration::from_millis(33);
/// How far from a corner its two edges can be taken together.
const CORNER: i32 = 18;

#[derive(Clone, PartialEq)]
pub enum Look {
    Shape(Shape),
    Image { pixels: Vec<u32>, size: (u32, u32), hot: (u32, u32) },
}

bw_abi::keep!(enum Look { Shape(shape), Image { pixels, size, hot } });

impl Default for Look {
    fn default() -> Self {
        Look::Shape(Shape::Arrow)
    }
}

/// One of win32's own pointers.
pub fn shape(number: u32) -> Shape {
    match number {
        32513 => Shape::Text,
        32514 => Shape::Wait,
        32515 => Shape::Cross,
        32640 | 32646 => Shape::Move,
        32642 => Shape::ResizeDown,
        32643 => Shape::ResizeUp,
        32644 => Shape::ResizeX,
        32645 => Shape::ResizeY,
        32648 => Shape::Forbidden,
        32649 => Shape::Hand,
        32650 => Shape::Progress,
        32651 => Shape::Help,
        _ => Shape::Arrow,
    }
}

/// A picture that a program has sent. Too large ones aren't worth an error.
pub fn image(size: (u32, u32), hot: (u32, u32), memory: Option<Handle>) -> Option<Look> {
    let memory = SharedMemory::open(memory?, Access::ReadOnly).ok()?;
    if size.0 == 0 || size.1 == 0 || size.0 > MAX_CURSOR || size.1 > MAX_CURSOR {
        return Some(Look::default());
    }
    let mut pixels = vec![0; (size.0 * size.1) as usize];
    if memory.words() < pixels.len() {
        return None;
    }
    memory.copy_out(0, &mut pixels);
    Some(Look::Image { pixels, size, hot: (hot.0.min(size.0 - 1), hot.1.min(size.1 - 1)) })
}

pub struct Input {
    pub keyboard: Keyboard,
    /// The window with the keyboard, as the compositor says and as programs
    /// know it. They can differ while a dialog keeps its owner from being used.
    focused: Option<Key>,
    pub told: Option<Key>,
    told_program: Id,
    check: bool,
    /// Keys that are down, and what programs were told about them.
    down: BTreeMap<u32, Vec<(u32, u32)>>,
    repeat: Option<(u32, Instant)>,

    /// The window that the pointer is on, and what it looks like there if that is
    /// up to us.
    on: Option<(Key, Option<Shape>)>,
    shown: Option<Look>,
    /// Where it is on that window's screen.
    at: (i32, i32),
    buttons: u32,
    /// The window where a button went down that a program knows of.
    pressed_on: Option<Key>,
    /// A program let the user drag this window, so it won't see the button go up.
    dragged_by: Option<Key>,
    release: Option<Key>,
    /// A menu that has to close, unless its program is what was clicked.
    cancel: Option<Key>,
}

bw_abi::keep!(struct Input {
    keyboard, focused, told, told_program, check, down, repeat, on, shown, at, buttons, pressed_on, dragged_by, release,
    cancel
});

impl Input {
    pub fn new() -> Result<Input> {
        Ok(Input {
            keyboard: Keyboard::new()?,
            focused: None,
            told: None,
            told_program: 0,
            check: false,
            down: BTreeMap::new(),
            repeat: None,
            on: None,
            shown: None,
            at: (0, 0),
            buttons: 0,
            pressed_on: None,
            dragged_by: None,
            release: None,
            cancel: None,
        })
    }

    pub fn repeat_at(&self) -> Option<Instant> {
        self.repeat.map(|r| r.1)
    }

    pub fn is_pressed(&self) -> bool {
        self.buttons != 0
    }

    pub fn check_focus(&mut self) {
        self.check = true;
    }

    pub fn pointer_changed(&mut self) {
        self.shown = None;
    }

    pub fn drag_began(&mut self, by: Option<Key>) {
        (self.dragged_by, self.pressed_on) = (by, None);
    }
}

/// Which edges a point is at, for a window of this size with this much around.
fn edges(x: i32, y: i32, w: i32, h: i32, grip: i32) -> u32 {
    let near = |v: i32, all: i32, limit: i32, less: u32, more: u32| match v {
        _ if v < limit => less,
        _ if v >= all - limit => more,
        _ => 0,
    };
    if near(x, w, grip, LEFT, RIGHT) | near(y, h, grip, TOP, BOTTOM) == 0 {
        return 0;
    }
    near(x, w, CORNER, LEFT, RIGHT) | near(y, h, CORNER, TOP, BOTTOM)
}

/// Where a point of a window's picture is.
struct Point {
    key: Key,
    /// On the session's screen.
    at: (i32, i32),
    /// In the title bar.
    bar: Option<(i32, i32)>,
    edges: u32,
}

impl Layer {
    fn locate(&self, slot: u32, x: i32, y: i32) -> Option<Point> {
        let key = *self.slots.get(&slot)?;
        let w = self.windows.get(&key)?;
        let view = &self.sessions[&key.0].view;
        if let Some(on) = w.full(view) {
            let at = (view.pixel(x - view.corner.0), view.pixel(y - view.corner.1));
            // Beside a smaller screen there is nothing.
            let at = (on.left + at.0.clamp(0, on.width() - 1), on.top + at.1.clamp(0, on.height() - 1));
            return Some(Point { key, at, bar: None, edges: 0 });
        }
        let fit = w.fit(view);
        let (v, grip) = (&fit.visible, fit.grip);
        let real = view.grow(grip);
        let at = (v.left + view.pixel(x - real), v.top + view.pixel(y - real));
        let (width, height) = (v.width() + 2 * grip, v.height() + 2 * grip);
        let on = if grip > 0 { edges(at.0 - v.left + grip, at.1 - v.top + grip, width, height, grip) } else { 0 };
        let b = &fit.bar;
        let holds = w.frame.as_ref().is_some_and(|f| f.holds());
        let inside = !b.is_empty() && at.0 >= b.left && at.0 < b.right && at.1 >= b.top && at.1 < b.bottom;
        let bar = (holds || (inside && on == 0)).then_some((at.0 - b.left, at.1 - b.top));
        Some(Point { key, at, bar, edges: on })
    }

    /// Light up the button of the title bar that the pointer is on, or none.
    fn point_bar(&mut self, key: Key, at: Option<(i32, i32)>) {
        let Some(w) = self.windows.get_mut(&key) else { return };
        if let Some(f) = &mut w.frame {
            f.point(at);
            w.dirty |= f.needs_paint();
        }
    }

    pub fn pointer_moved(&mut self, slot: u32, x: i32, y: i32) {
        let Some(p) = self.locate(slot, x, y) else { return };
        // The program goes on with what it has begun, wherever that leads.
        let busy = self.input.pressed_on.is_some();
        let disabled = self.windows[&p.key].is_disabled();
        let bar = p.bar.filter(|_| !busy && !disabled);
        self.point_bar(p.key, bar);
        let ours = !busy && (p.bar.is_some() || p.edges != 0);
        let shape = ours.then(|| Shape::for_edges(if disabled { 0 } else { p.edges }));
        let on = Some((p.key, shape));
        if self.input.on.map(|o| o.0) != Some(p.key) {
            // The compositor starts anew on each window.
            self.input.shown = None;
        }
        let was = std::mem::replace(&mut self.input.on, on);
        self.input.at = p.at;
        if !ours {
            self.tell_owner(p.key, Notice::PointerMove { window: p.key.1, x: p.at.0, y: p.at.1 });
        } else if was.is_some_and(|w| w.0 == p.key && w.1.is_none()) {
            self.tell_owner(p.key, Notice::PointerLeave { window: p.key.1 });
        }
        self.end_drag();
    }

    pub fn pointer_left(&mut self, slot: u32) {
        let Some(key) = self.slots.get(&slot).copied() else { return };
        self.point_bar(key, None);
        if self.input.on.take_if(|o| o.0 == key).is_some_and(|o| o.1.is_none()) {
            self.tell_owner(key, Notice::PointerLeave { window: key.1 });
        }
    }

    pub fn button(&mut self, slot: u32, button: u32, pressed: bool, at: (i32, i32)) {
        let bit = 1 << (button & 31);
        self.input.buttons = self.input.buttons & !bit | if pressed { bit } else { 0 };
        let Some(p) = self.locate(slot, at.0, at.1) else {
            // Its window is gone, but the program has to know.
            if let Some(k) = self.input.pressed_on.take().filter(|_| !pressed) {
                let (x, y) = self.input.at;
                self.tell(self.input.told_program, Notice::Button { window: k.1, button, pressed, x, y });
            }
            return;
        };
        let w = self.windows.get_mut(&p.key).unwrap();
        let ours = self.input.pressed_on.is_none() && button == 1 && (p.bar.is_some() || p.edges != 0);
        if ours && w.is_disabled() {
            return;
        }
        if !ours {
            if pressed {
                // It closes its menus itself.
                self.input.cancel.take_if(|c| c.0 == p.key.0);
                self.input.pressed_on = Some(p.key);
            } else if self.input.buttons == 0 {
                self.input.pressed_on = None;
            }
            let (window, (x, y)) = (p.key.1, p.at);
            return self.tell_owner(p.key, Notice::Button { window, button, pressed, x, y });
        }
        if pressed && p.edges != 0 {
            return self.start_drag(p.key, Drag::Size(p.edges), false);
        }
        let Some(f) = &mut w.frame else { return };
        let (x, y) = p.bar.unwrap_or((-1, -1));
        let used = f.press(button, pressed, x, y);
        w.dirty = true;
        let (slot, level, can) = (slot, w.level, w.can_maximize());
        for used in used {
            let r = match used {
                Used::Move => {
                    self.start_drag(p.key, Drag::Move, false);
                    Ok(())
                }
                Used::Button(Button::Close) => {
                    self.tell_owner(p.key, Notice::Close { window: p.key.1 });
                    Ok(())
                }
                Used::Button(Button::Minimize) => self.display.set_state(slot, MINIMIZED),
                Used::Button(Button::Maximize) | Used::Twice if can => self.display.set_state(slot, level ^ MAXIMIZED),
                _ => Ok(()),
            };
            self.sent(r);
        }
    }

    pub fn scroll(&mut self, slot: u32, x: i32, y: i32) {
        if let Some(k) = self.slots.get(&slot).copied() {
            self.tell_owner(k, Notice::Wheel { window: k.1, x, y });
        }
    }

    pub fn settled(&mut self, slot: u32) {
        self.input.buttons = 0;
        self.input.release = self.input.dragged_by.take();
        let Some(key) = self.slots.get(&slot).copied() else { return };
        if self.windows.get_mut(&key).unwrap().drag.take().is_some() {
            self.tell_owner(key, Notice::Dragged { window: key.1, began: false });
        }
    }

    /// Tell a program that the button is up with which a window was dragged.
    fn end_drag(&mut self) {
        if let Some(k) = self.input.release.take() {
            let (x, y) = self.input.at;
            self.tell_owner(k, Notice::Button { window: k.1, button: 1, pressed: false, x, y });
        }
    }

    pub fn asked_to_close(&mut self, slot: u32) {
        let Some(key) = self.slots.get(&slot).copied() else { return };
        if self.is_popup(key) {
            self.input.cancel = Some(key);
        } else if !self.windows[&key].is_disabled() {
            self.tell_owner(key, Notice::Close { window: key.1 });
        }
    }

    /// Close menus, now that it is known what was clicked.
    pub fn cancel_menus(&mut self) {
        if let Some(k) = self.input.cancel.take() {
            self.tell_owner(k, Notice::Cancel { window: k.1 });
        }
        self.end_drag();
    }

    pub fn show_pointer(&mut self) {
        let Some((key, ours)) = self.input.on else { return };
        let program = self.windows.get(&key).and_then(|w| self.programs.get(&w.program));
        let Some(program) = program else { return };
        let look = ours.map(Look::Shape).unwrap_or_else(|| program.pointer.clone());
        if self.input.shown.as_ref() == Some(&look) {
            return;
        }
        let r = match &look {
            Look::Shape(s) => self.display.pointer(*s),
            Look::Image { pixels, size, hot } => self.display.pointer_image(pixels, *size, *hot),
        };
        self.input.shown = Some(look);
        self.sent(r);
    }

    /// A window is no longer on the desktop.
    pub fn window_gone(&mut self, key: Key) {
        let i = &mut self.input;
        i.focused.take_if(|k| *k == key);
        i.on.take_if(|o| o.0 == key);
        i.cancel.take_if(|k| *k == key);
        i.dragged_by.take_if(|k| *k == key);
        i.check = true;
    }

    // The keyboard.

    pub fn focused(&mut self, slot: u32, focused: bool) {
        let key = self.slots.get(&slot).copied();
        if focused {
            self.input.focused = key;
        } else if key.is_none() || self.input.focused == key {
            self.input.focused = None;
        }
        self.input.check = true;
    }

    /// Tell programs who has the keyboard now, if that is somebody else.
    pub fn settle_focus(&mut self) {
        if !std::mem::take(&mut self.input.check) {
            return;
        }
        let mut to = self.input.focused;
        if let Some(k) = to.filter(|k| self.windows[k].is_disabled()) {
            // The dialog that it waits for gets it instead.
            let can = |o: &Key, l: &Layer| {
                let w = &l.windows[o];
                w.is_visible() && !w.is_disabled() && !l.is_popup(*o) && l.owners(*o).contains(&k)
            };
            let dialog = self.windows.keys().rev().find(|o| o.0 == k.0 && can(o, self)).copied();
            if let Some(slot) = dialog.and_then(|d| self.windows[&d].slot) {
                let r = self.display.activate(slot);
                self.sent(r);
                return;
            }
            to = dialog.or(to);
        }
        let old = self.input.told;
        if to == old {
            return;
        }
        let program = std::mem::replace(&mut self.input.told_program, 0);
        for (scan, key) in std::mem::take(&mut self.input.down).into_values().flatten() {
            let window = old.map_or(0, |k| k.1);
            self.tell(program, Notice::Key { window, scan, key, pressed: false });
        }
        (self.input.repeat, self.input.told) = (None, to);
        self.input.keyboard.release();
        let mark = [old, to].into_iter().flatten();
        mark.for_each(|k| self.windows.get_mut(&k).into_iter().for_each(|w| w.dirty = true));
        // Within a session the next one is news enough.
        if let Some(k) = old.filter(|o| to.is_none_or(|t| t.0 != o.0)) {
            self.tell(program, Notice::Focus { window: k.1, focused: false });
        }
        if let Some(k) = to {
            self.input.told_program = self.windows[&k].program;
            self.tell_owner(k, Notice::Focus { window: k.1, focused: true });
        }
        if old.map(|k| k.0) != to.map(|k| k.0) {
            self.tell_offered();
        }
    }

    pub fn key(&mut self, code: u32, pressed: bool) {
        self.settle_focus();
        if self.input.keyboard.update(code, pressed) {
            let notice = Notice::Keyboard(self.input.keyboard.keys.clone());
            let all: Vec<Id> = self.programs.iter().filter(|(_, p)| p.session.is_some()).map(|(id, _)| *id).collect();
            all.into_iter().for_each(|id| self.tell(id, notice.clone()));
        }
        let keys = match pressed {
            true => self.input.keyboard.translate(code),
            // What it was when it went down, whatever has changed since.
            false => self.input.down.remove(&code).unwrap_or_default(),
        };
        self.send_keys(&keys, pressed);
        if pressed {
            self.input.repeat = self.input.keyboard.repeats(code).then(|| (code, Instant::now() + REPEAT_DELAY));
            self.input.down.insert(code, keys);
        } else {
            self.input.repeat.take_if(|r| r.0 == code);
        }
    }

    fn send_keys(&mut self, keys: &[(u32, u32)], pressed: bool) {
        let Some(k) = self.input.told else { return };
        for (scan, key) in keys {
            self.tell(self.input.told_program, Notice::Key { window: k.1, scan: *scan, key: *key, pressed });
        }
    }

    pub fn repeat_key(&mut self) {
        let now = Instant::now();
        if let Some((code, at)) = self.input.repeat.filter(|r| r.1 <= now) {
            let keys = self.input.down.get(&code).cloned().unwrap_or_default();
            self.send_keys(&keys, true);
            self.input.repeat = Some((code, now.max(at) + REPEAT_EVERY));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_and_corners() {
        let at = |x, y| edges(x, y, 200, 100, 6);
        assert_eq!((at(50, 50), at(3, 50), at(196, 50), at(100, 97)), (0, LEFT, RIGHT, BOTTOM));
        assert_eq!((at(3, 10), at(190, 97), at(10, 10)), (LEFT | TOP, RIGHT | BOTTOM, 0));
    }
}
