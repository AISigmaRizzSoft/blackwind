// SPDX-License-Identifier: MIT
//! Windows that hold the pointer: games that look around with the mouse, and those that don't want it to leave.
//! And what mice do, for apps that care about more than where the pointer is.
//!
//! The user can always get out, since a window only holds the pointer while it has the keyboard: with the Super key,
//! Alt+Tab, or whatever else brings another window.
use super::*;
use bwwm::{Hold, Motion, FINE};

/// What a layer asked for last.
pub struct Holder {
    pub(super) window: u32,
    hold: Hold,
    area: Area,
}
bw_abi::keep!(struct Holder { window, hold, area });

/// Who holds the pointer, and where on the screen it can be.
struct Held {
    key: Key,
    hold: Hold,
    room: Rect,
}

impl Rect {
    fn both(&self, o: Rect) -> Rect {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        Rect { x, y, w: (self.x + self.w).min(o.x + o.w) - x, h: (self.y + self.h).min(o.y + o.h) - y }
    }

    /// Only for those that aren't empty.
    fn nearest(&self, (x, y): (i32, i32)) -> (i32, i32) {
        (x.clamp(self.x, self.x + self.w - 1), y.clamp(self.y, self.y + self.h - 1))
    }
}

impl Desktop {
    fn held(&self) -> Option<Held> {
        if self.locked || self.drag.is_some() || self.is_carrying() || self.cycle.is_some() {
            return None;
        }
        let focus = self.focus?;
        let h = self.layers.get(&focus.0)?.holder.as_ref()?;
        let key = (focus.0, h.window);
        let w = self.find(key).filter(|w| !self.is_away(w) && self.root(key) == self.root(focus))?;
        let (all, side) = (w.pixels(), |v: u32| v.min(MAX_SIZE) as i32);
        let area = Rect { x: all.x + side(h.area.x), y: all.y + side(h.area.y), w: side(h.area.w), h: side(h.area.h) };
        // It could be on several monitors, but not beside them.
        let (sw, sh) = self.monitors.around();
        let room = all.both(area).both(Rect { x: 0, y: 0, w: sw, h: sh });
        if room.w <= 0 || room.h <= 0 {
            return None;
        }
        let begins = self.hover == Some(key) && room.contains(self.pointer.0, self.pointer.1);
        (self.holding == Some(key) || begins).then_some(Held { key, hold: h.hold, room })
    }

    /// Whether the window that holds the pointer still does, or another one does now.
    pub fn watch_holding(&mut self) {
        let held = self.held();
        let new = held.as_ref().map(|h| h.key);
        let old = std::mem::replace(&mut self.holding, new);
        if old != new {
            for (key, on) in [(old, false), (new, true)] {
                key.into_iter().for_each(|k| self.send(k, Event::Holding { window: k.1, on }));
            }
            if new.is_none() {
                // Others may be there meanwhile.
                self.update_pointer(false);
            }
        }
        // Its window may have moved away from under it.
        if let Some(h) = held.filter(|h| h.hold == Hold::Inside) {
            let to = h.room.nearest(self.pointer);
            if to != self.pointer {
                self.pointer = to;
                self.update_pointer(true);
            }
        }
    }

    /// Where the pointer gets to if it is meant to go there.
    pub(super) fn reach(&self, to: (i32, i32)) -> (i32, i32) {
        match self.held() {
            Some(h) if h.hold == Hold::Still => self.pointer,
            Some(h) => h.room.nearest(to),
            None => to,
        }
    }

    /// Where the pointer has to stay, if anywhere.
    pub fn room(&self) -> Option<Rect> {
        self.held().map(|h| match h.hold {
            Hold::Inside => h.room,
            Hold::Still => Rect { x: self.pointer.0, y: self.pointer.1, w: 1, h: 1 },
        })
    }

    pub(super) fn set_holder(&mut self, layer: u32, window: u32, hold: Option<(Hold, Area)>) {
        let Some(l) = self.layers.get_mut(&layer) else { return };
        match hold {
            Some((hold, area)) => l.holder = Some(Holder { window, hold, area }),
            None => drop(l.holder.take_if(|h| h.window == window)),
        }
        self.watch_holding();
    }

    /// See [`Request::ShiftPointer`].
    pub(super) fn shift_pointer(&mut self, key: Key, by: (i32, i32)) {
        let may = self.hover == Some(key)
            && self.focus.is_some_and(|f| f.0 == key.0)
            && self.drag.is_none()
            && !self.is_carrying();
        let from = self.pointer;
        if let Some(all) = self.find(key).filter(|_| may).map(Window::pixels).filter(|r| r.w > 0 && r.h > 0) {
            let to = all.nearest((from.0.saturating_add(by.0), from.1.saturating_add(by.1)));
            let to = self.reach(to);
            self.pointer = self.monitors.nearest(to.0, to.1);
        }
        let went = (self.pointer.0 - from.0, self.pointer.1 - from.1);
        self.shifted = (self.shifted.0 + went.0, self.shifted.1 + went.1);
        self.ahead = (self.ahead.0 + went.0, self.ahead.1 + went.1);
        self.send(key, Event::PointerShifted { window: key.1, x: went.0, y: went.1 });
        // Even if it went nowhere, since the layer thought that it would.
        self.update_pointer(true);
    }

    /// How far windows moved the pointer. The program with the mouse hears of it only now, so what it said meanwhile
    /// was without that.
    pub fn shifted(&self) -> (i32, i32) {
        self.shifted
    }

    pub fn take_shifted(&mut self) -> (i32, i32) {
        std::mem::take(&mut self.shifted)
    }

    /// A mouse did this. If the pointer goes along, that comes next.
    pub fn moved_mouse(&mut self, by: Motion) {
        self.active = Some(Instant::now());
        if let Some(k) = self.hover.filter(|k| self.layers.get(&k.0).is_some_and(|l| l.motion)) {
            self.send(k, Event::Motion { window: k.1, by });
        }
    }

    /// The pointer went here, says a program that only knows that. If it doesn't show the pointer itself, that can be
    /// elsewhere after a window has moved it.
    pub fn point_at(&mut self, x: i32, y: i32, is_ours: bool) {
        if let Some((from_x, from_y)) = self.device.replace((x, y)) {
            let by = |d: i32| d.saturating_mul(FINE);
            let (x, y) = (by(x.saturating_sub(from_x)), by(y.saturating_sub(from_y)));
            if (x, y) != (0, 0) {
                self.moved_mouse(Motion { x, y, raw_x: x, raw_y: y });
            }
        }
        if !is_ours {
            self.ahead = (0, 0);
        }
        self.move_pointer(x.saturating_add(self.ahead.0), y.saturating_add(self.ahead.1));
        if is_ours && (self.holding.is_some() || self.ahead != (0, 0)) {
            // It goes on from where it is.
            self.ahead = (self.pointer.0.saturating_sub(x), self.pointer.1.saturating_sub(y));
        }
    }

    /// The mouse is used elsewhere now.
    pub fn pointer_away(&mut self) {
        self.cancel_tap();
        self.end_gesture();
        (self.device, self.ahead) = (None, (0, 0));
    }
}
