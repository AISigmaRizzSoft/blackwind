// SPDX-License-Identifier: MIT
//! Apps that move the pointer or keep it in a window. Games do both to look
//! around with the mouse, since X11 has no other way to say so.
//!
//! The compositor has the last word on both, so an app only gets this while the
//! user is in it, and only on its own window.
use crate::region::Rect;
use crate::server::*;
use bwwm::{Area, Hold, Motion};
use x11rb_protocol::protocol::xproto::{WarpPointerRequest, MOTION_NOTIFY_EVENT};

/// So many moves at once are of no use to anybody.
const MOST: usize = 64;

/// What we asked the compositor for.
#[derive(Default)]
pub struct Asked {
    /// Where the pointer should stay: the slot of a window, and a part of that.
    hold: Option<(u32, Area)>,
    /// How far we moved the pointer, for each time that the compositor hasn't
    /// done yet. What it says until then is from before.
    pub shifts: Vec<(i32, i32)>,
    /// It tells us what the mouse does, and not only where the pointer is.
    pub motion: bool,
}
bw_abi::keep!(struct Asked { hold, shifts } new { motion: false });

impl Asked {
    /// The compositor has done the oldest.
    pub fn done(&mut self) {
        if !self.shifts.is_empty() {
            self.shifts.remove(0);
        }
    }

    /// Where the pointer is after what the compositor hasn't done yet.
    pub fn ahead(&self, at: (i32, i32)) -> (i32, i32) {
        self.shifts.iter().fold(at, |a, b| (a.0 + b.0, a.1 + b.1))
    }
}

fn nearest(r: &Rect, (x, y): (i32, i32)) -> (i32, i32) {
    (x.min(r.x1 - 1).max(r.x0), y.min(r.y1 - 1).max(r.y0))
}

impl Server {
    /// The compositor says what the mouse did.
    pub fn mouse_moved(&mut self, by: Motion) {
        self.raw_input(MOTION_NOTIFY_EVENT, 0, by);
    }

    pub fn warp_pointer(&mut self, c: u32, r: WarpPointerRequest) -> Res {
        let from = (r.src_window, (r.src_x.into(), r.src_y.into()), (r.src_width.into(), r.src_height.into()));
        self.warp(c, from, r.dst_window, (r.dst_x.into(), r.dst_y.into()))
    }

    /// Move the pointer to a point of a window, or by that much without one. If
    /// there is a source, only if the pointer is in that part of it. No size is
    /// up to the edge.
    pub fn warp(&mut self, c: u32, from: (u32, (i32, i32), (i32, i32)), to: u32, (x, y): (i32, i32)) -> Res {
        let at = self.input.pointer;
        let (source, (left, top), (w, h)) = from;
        if source != 0 {
            let window = self.window(source)?;
            let (w, h) = (if w == 0 { window.w - left } else { w }, if h == 0 { window.h - top } else { h });
            let origin = self.screen_origin(source);
            let (px, py) = (at.0 - origin.0 - left, at.1 - origin.1 - top);
            if px < 0 || py < 0 || px >= w || py >= h || !self.up(self.input.inside).contains(&source) {
                return Ok(());
            }
        }
        let origin = if to == 0 {
            at
        } else {
            self.window(to)?;
            self.screen_origin(to)
        };
        if self.has_keyboard(c) {
            self.move_pointer((origin.0.saturating_add(x), origin.1.saturating_add(y)));
        }
        Ok(())
    }

    /// Apps ask where the pointer is right after they moved it, so don't wait for
    /// the compositor.
    fn move_pointer(&mut self, to: (i32, i32)) {
        let Some(top) = self.input.over.filter(|t| self.windows.contains_key(t)) else { return };
        let (Some(slot), area) = (self.slot(top), self.windows[&top].outer()) else { return };
        let to = nearest(&area, to);
        let by = (to.0 - self.input.pointer.0, to.1 - self.input.pointer.1);
        if by == (0, 0) || self.input.asked.shifts.len() >= MOST {
            return;
        }
        let r = self.display.shift_pointer(slot, by.0, by.1);
        if matches!(r, Ok(true)) {
            self.input.asked.shifts.push(by);
            self.pointer_moved(Some(top), to.0, to.1);
        }
        self.sent(r.map(drop));
    }

    /// Where a grab keeps the pointer, on the screen.
    fn confined(&self) -> Option<(u32, Rect)> {
        let g =
            self.input.pointer_grab.filter(|g| g.confine != 0 && g.confine != ROOT && self.has_keyboard(g.client))?;
        let w = self.windows.get(&g.confine).filter(|_| self.is_visible(g.confine))?;
        let top = self.input.over.filter(|t| self.windows.contains_key(t))?;
        let (x, y) = self.screen_origin(g.confine);
        let all = self.windows[&top].outer();
        let r = Rect::new(x, y, w.w, w.h).meet(&all);
        (!r.is_empty()).then_some((top, r))
    }

    /// Tell the compositor what has changed since the last round.
    pub fn update_hold(&mut self) {
        // XI_RawMotion
        let motion = !self.listeners(ROOT, 17).is_empty();
        if motion != self.input.asked.motion {
            let r = self.display.watch_motion(motion);
            self.input.asked.motion = motion && matches!(r, Ok(true));
            self.sent(r.map(drop));
        }
        let confined = self.confined();
        let hold = confined.and_then(|(top, r)| {
            let t = &self.windows[&top];
            let (left, above) = t.top.as_ref()?.corner();
            let (x, y) = ((r.x0 - t.x + left) as u32, (r.y0 - t.y + above) as u32);
            Some((self.slot(top)?, Area { x, y, w: r.w() as u32, h: r.h() as u32 }))
        });
        if hold == self.input.asked.hold {
            return;
        }
        if let Some((_, r)) = confined {
            // It has to be there first.
            self.move_pointer(nearest(&r, self.input.pointer));
        }
        let old = std::mem::replace(&mut self.input.asked.hold, hold);
        if let Some((slot, _)) = old.filter(|o| hold.is_none_or(|h| h.0 != o.0)) {
            let r = self.display.hold(slot, None, Area::default());
            self.sent(r.map(drop));
        }
        self.ask_hold();
    }

    fn ask_hold(&mut self) {
        if let Some((slot, area)) = self.input.asked.hold {
            let r = self.display.hold(slot, Some(Hold::Inside), area);
            self.sent(r.map(drop));
        }
    }

    /// After an update, since the compositor may be another version, too.
    pub fn hold_again(&mut self) {
        self.ask_hold();
    }

    /// The window in this slot is gone, and another one may come there.
    pub fn slot_gone(&mut self, slot: u32) {
        self.input.asked.hold.take_if(|h| h.0 == slot);
        self.slot_sleeps(slot);
        self.slot_without_keys(slot);
    }
}
