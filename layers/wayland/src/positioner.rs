// SPDX-License-Identifier: MIT
//! Where menus and other popups go.
use crate::surface::Rect;
use crate::State;
use bw_abi::keep;
use std::sync::Mutex;
use wayland_protocols::xdg::shell::server::xdg_positioner::{
    self, Anchor, ConstraintAdjustment, Gravity, XdgPositioner,
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, Resource, WEnum};

/// Keeps sums from overflowing.
const LIMIT: i32 = 1 << 20;

/// Directions are -1, 0 or 1.
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    pub size: (i32, i32),
    /// Relative to the parent's geometry.
    anchor_rect: Rect,
    anchor: (i32, i32),
    gravity: (i32, i32),
    offset: (i32, i32),
    adjust: ConstraintAdjustment,
    /// To be placed again when the parent moves
    pub reactive: bool,
}
keep!(struct Placement { size, anchor_rect, anchor, gravity, offset, adjust with adjustment, reactive = false });

mod adjustment {
    use super::ConstraintAdjustment;
    use bw_abi::{In, Keep, Out, State};

    pub fn write(a: &ConstraintAdjustment, out: &mut Out) -> State {
        a.bits().write(out)
    }
    pub fn read(state: &State, from: &mut In) -> Result<ConstraintAdjustment, String> {
        u32::read(state, from).map(ConstraintAdjustment::from_bits_truncate)
    }
}

impl Default for Placement {
    fn default() -> Self {
        Placement {
            size: (0, 0),
            anchor_rect: Rect { x: 0, y: 0, w: 0, h: 0 },
            anchor: (0, 0),
            gravity: (0, 0),
            offset: (0, 0),
            adjust: ConstraintAdjustment::empty(),
            reactive: false,
        }
    }
}

/// One axis: start and length of the popup. `room` is the monitor.
struct Axis {
    size: i32,
    rect: (i32, i32),
    anchor: i32,
    gravity: i32,
    offset: i32,
    room: (i32, i32),
}

impl Axis {
    fn start(&self, turn: i32) -> i32 {
        let point = self.rect.0 + (self.anchor * turn + 1) * self.rect.1 / 2 + self.offset * turn;
        point + (self.gravity * turn - 1) * self.size / 2
    }

    fn fits(&self, start: i32) -> bool {
        start >= self.room.0 && start + self.size <= self.room.1
    }

    fn solve(&self, flip: bool, slide: bool, resize: bool) -> (i32, i32) {
        let start = self.start(1);
        if self.fits(start) {
            return (start, self.size);
        }
        if flip && self.fits(self.start(-1)) {
            return (self.start(-1), self.size);
        }
        let mut start = start;
        if slide {
            // If it can't fit at all, show its beginning.
            start = start.min(self.room.1 - self.size).max(self.room.0);
        }
        if resize && !self.fits(start) {
            let (from, to) = (start.max(self.room.0), (start + self.size).min(self.room.1));
            if to > from {
                return (from, to - from);
            }
        }
        (start, self.size)
    }
}

impl Placement {
    /// Below some text, or above if there is no room.
    pub fn next_to(text: Rect, size: (i32, i32)) -> Placement {
        let near = |v: i32| v.clamp(-LIMIT, LIMIT);
        let anchor_rect = Rect { x: near(text.x), y: near(text.y), w: near(text.w), h: near(text.h) };
        let adjust = ConstraintAdjustment::FlipY | ConstraintAdjustment::SlideX | ConstraintAdjustment::SlideY;
        Placement { size, anchor_rect, anchor: (-1, 1), gravity: (1, 1), offset: (0, 0), adjust, reactive: false }
    }

    pub fn is_complete(&self) -> bool {
        self.size.0 > 0 && self.size.1 > 0 && self.anchor_rect.w > 0 && self.anchor_rect.h > 0
    }

    /// Position relative to the parent's geometry, which is at `parent`. It
    /// should be on this monitor.
    pub fn place(&self, parent: (i32, i32), on: Rect) -> Rect {
        let (r, a) = (self.anchor_rect, self.adjust);
        let axis = |size, rect, anchor, gravity, offset, parent: i32, from: i32, room: i32| {
            let parent = parent.clamp(-LIMIT, LIMIT);
            Axis { size, rect, anchor, gravity, offset, room: (from - parent, from + room - parent) }
        };
        type C = ConstraintAdjustment;
        let (x, w) = axis(self.size.0, (r.x, r.w), self.anchor.0, self.gravity.0, self.offset.0, parent.0, on.x, on.w)
            .solve(a.contains(C::FlipX), a.contains(C::SlideX), a.contains(C::ResizeX));
        let (y, h) = axis(self.size.1, (r.y, r.h), self.anchor.1, self.gravity.1, self.offset.1, parent.1, on.y, on.h)
            .solve(a.contains(C::FlipY), a.contains(C::SlideY), a.contains(C::ResizeY));
        Rect { x, y, w, h }
    }
}

impl Dispatch<XdgPositioner, Mutex<Placement>> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        resource: &XdgPositioner,
        request: xdg_positioner::Request,
        data: &Mutex<Placement>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let mut p = data.lock().unwrap();
        let fail = |why: &str| resource.post_error(xdg_positioner::Error::InvalidInput, why);
        let near = |v: i32| v.clamp(-LIMIT, LIMIT);
        match request {
            xdg_positioner::Request::SetReactive => p.reactive = true,
            xdg_positioner::Request::SetSize { width, height } => {
                if width < 1 || height < 1 {
                    return fail("size must be positive");
                }
                p.size = (near(width), near(height));
            }
            xdg_positioner::Request::SetAnchorRect { x, y, width, height } => {
                if width < 0 || height < 0 {
                    return fail("anchor size can't be negative");
                }
                // Empty is allowed, and common.
                p.anchor_rect = Rect { x: near(x), y: near(y), w: near(width).max(1), h: near(height).max(1) };
            }
            xdg_positioner::Request::SetAnchor { anchor: WEnum::Value(a) } => {
                p.anchor = match a {
                    Anchor::Top => (0, -1),
                    Anchor::Bottom => (0, 1),
                    Anchor::Left => (-1, 0),
                    Anchor::Right => (1, 0),
                    Anchor::TopLeft => (-1, -1),
                    Anchor::BottomLeft => (-1, 1),
                    Anchor::TopRight => (1, -1),
                    Anchor::BottomRight => (1, 1),
                    _ => (0, 0),
                }
            }
            xdg_positioner::Request::SetGravity { gravity: WEnum::Value(g) } => {
                p.gravity = match g {
                    Gravity::Top => (0, -1),
                    Gravity::Bottom => (0, 1),
                    Gravity::Left => (-1, 0),
                    Gravity::Right => (1, 0),
                    Gravity::TopLeft => (-1, -1),
                    Gravity::BottomLeft => (-1, 1),
                    Gravity::TopRight => (1, -1),
                    Gravity::BottomRight => (1, 1),
                    _ => (0, 0),
                }
            }
            xdg_positioner::Request::SetConstraintAdjustment { constraint_adjustment: WEnum::Value(c) } => {
                p.adjust = c;
            }
            xdg_positioner::Request::SetOffset { x, y } => p.offset = (near(x), near(y)),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 100x50 menu below a button at 10,10 sized 40x20.
    fn menu(adjust: ConstraintAdjustment) -> Placement {
        Placement {
            size: (100, 50),
            anchor_rect: Rect { x: 10, y: 10, w: 40, h: 20 },
            anchor: (-1, 1),
            gravity: (1, 1),
            offset: (0, 2),
            adjust,
            reactive: false,
        }
    }

    #[test]
    fn places_popups() {
        type C = ConstraintAdjustment;
        let at = |adjust, x, y| {
            let r = menu(adjust).place((x, y), Rect { x: 0, y: 0, w: 640, h: 400 });
            (r.x, r.y, r.w, r.h)
        };
        assert_eq!(at(C::empty(), 0, 0), (10, 32, 100, 50));
        // Too low: goes above the button instead.
        assert_eq!(at(C::FlipY, 0, 350), (10, -42, 100, 50));
        // Too far right.
        assert_eq!(at(C::SlideX, 580, 0), (-40, 32, 100, 50));
        assert_eq!(at(C::ResizeX, 580, 0), (10, 32, 50, 50));
        assert_eq!(at(C::empty(), 580, 0), (10, 32, 100, 50));
        // Flipping wouldn't help, so slide.
        assert_eq!(at(C::FlipX | C::SlideX, 635, 0), (-95, 32, 100, 50));
    }

    #[test]
    fn popup_larger_than_the_screen() {
        type C = ConstraintAdjustment;
        let r = menu(C::SlideX | C::SlideY | C::ResizeY).place((0, 0), Rect { x: 0, y: 0, w: 60, h: 40 });
        assert_eq!((r.x, r.y, r.w, r.h), (0, 0, 100, 40));
    }

    #[test]
    fn popup_on_another_monitor() {
        type C = ConstraintAdjustment;
        // To the right of one that is 600 wide, with the parent at its left edge.
        let on = Rect { x: 600, y: 100, w: 640, h: 400 };
        let r = menu(C::SlideX | C::FlipY).place((580, 450), on);
        assert_eq!((r.x, r.y, r.w, r.h), (20, -42, 100, 50));
    }
}
