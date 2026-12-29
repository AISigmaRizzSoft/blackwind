// SPDX-License-Identifier: MIT
//! What games do with the pointer: relative-pointer tells them how the mouse
//! moves, and pointer-constraints keeps the pointer where it is, or in a part
//! of a surface.
//!
//! The compositor decides when a window holds the pointer, and that is only
//! while it has the keyboard. So the user can always get out.
use crate::earlier::{maybe, object, Globals};
use crate::surface::{region_bounds, Region};
use crate::{Id, State};
use bwwm::{Area, Hold, Motion, FINE};
use std::sync::Mutex;
use wayland_protocols::wp::pointer_constraints::zv1::server::{
    zwp_confined_pointer_v1::{self, ZwpConfinedPointerV1},
    zwp_locked_pointer_v1::{self, ZwpLockedPointerV1},
    zwp_pointer_constraints_v1::{self, Lifetime, ZwpPointerConstraintsV1},
};
use wayland_protocols::wp::relative_pointer::zv1::server::{
    zwp_relative_pointer_manager_v1::{self, ZwpRelativePointerManagerV1},
    zwp_relative_pointer_v1::{self, ZwpRelativePointerV1},
};
use wayland_server::protocol::{wl_pointer::WlPointer, wl_region::WlRegion, wl_surface::WlSurface};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum};

pub const GLOBALS: Globals = &[
    ("zwp_relative_pointer_manager_v1", |d, _| d.create_global::<State, ZwpRelativePointerManagerV1, ()>(1, ())),
    ("zwp_pointer_constraints_v1", |d, _| d.create_global::<State, ZwpPointerConstraintsV1, ()>(1, ())),
];

/// Tells an app how the mouse moves while one of its pointers is on a surface.
pub struct Relative {
    resource: ZwpRelativePointerV1,
    pointer: WlPointer,
}
bw_abi::keep!(struct Relative { resource with object, pointer with object });

/// What an app wants of the pointer while it is on a surface.
pub struct Constraint {
    /// One of these is there.
    lock: Option<ZwpLockedPointerV1>,
    confine: Option<ZwpConfinedPointerV1>,
    surface: Id,
    /// None for all of the surface. The other one counts from the next commit on.
    region: Option<Region>,
    next_region: Option<Option<Region>>,
    /// Where the app shows the pointer that it draws itself.
    hint: Option<(f64, f64)>,
    next_hint: Option<(f64, f64)>,
    /// It may hold the pointer again after it did.
    lasts: bool,
    active: bool,
    over: bool,
}
bw_abi::keep!(struct Constraint {
    lock with maybe, confine with maybe, surface, region, next_region, hint, next_hint, lasts, active, over
});

impl Constraint {
    fn turn(&mut self, on: bool) {
        if self.active == on || on && self.over {
            return;
        }
        self.active = on;
        self.over |= !on && !self.lasts;
        if let Some(l) = &self.lock {
            if on {
                l.locked()
            } else {
                l.unlocked()
            }
        }
        if let Some(c) = &self.confine {
            if on {
                c.confined()
            } else {
                c.unconfined()
            }
        }
    }

    fn is(&self, resource: &impl Resource) -> bool {
        let id = resource.id();
        self.lock.as_ref().is_some_and(|l| l.id() == id) || self.confine.as_ref().is_some_and(|c| c.id() == id)
    }
}

/// All of this, and what the compositor knows of it.
#[derive(Default)]
pub struct Holding {
    relatives: Vec<Relative>,
    constraints: Vec<Constraint>,
    /// What we asked for, for a record.
    asked: Option<(u32, Hold, Area)>,
    /// The compositor says that it is so.
    on: bool,
    /// Whether it tells us what mice do.
    watches: bool,
    /// Where to put the pointer once it is free, from where it was.
    shift: Option<(u32, (i32, i32))>,
    /// What an app that didn't keep up hasn't heard yet.
    pub owed: [i64; 4],
}
bw_abi::keep!(struct Holding { relatives, constraints, asked, on, watches, shift, owed });

impl State {
    /// The mouse was moved. Where the pointer is now comes separately, if it moved as well.
    pub fn mouse_moved(&mut self, by: Motion) {
        let new = [by.x, by.y, by.raw_x, by.raw_y];
        self.holding.owed.iter_mut().zip(new).for_each(|(o, n)| *o = o.saturating_add(n.into()));
        let Some(on) = self.pointer_surface() else { return self.holding.owed = Default::default() };
        let is_theirs = |r: &&Relative| r.resource.is_alive() && r.resource.id().same_client_as(&on);
        if self.holding.relatives.iter().any(|r| is_theirs(&r)) && !self.may_tell() {
            return;
        }
        self.tell_motion();
    }

    pub fn tell_motion(&mut self) {
        let [x, y, raw_x, raw_y] = std::mem::take(&mut self.holding.owed).map(|v| v as f64 / FINE as f64);
        let Some(on) = self.pointer_surface().filter(|_| (x, y, raw_x, raw_y) != (0.0, 0.0, 0.0, 0.0)) else { return };
        let time = self.started.elapsed().as_micros() as u64;
        for r in self.holding.relatives.iter().filter(|r| r.resource.id().same_client_as(&on)) {
            r.resource.relative_motion((time >> 32) as u32, time as u32, x, y, raw_x, raw_y);
            crate::seat::frame(&r.pointer);
        }
    }

    /// What the app under the pointer wants, in the pixels of its window.
    fn wanted(&self) -> Option<(u32, Hold, Area)> {
        let (id, ..) = self.seat.pointer_on?;
        let c = self.holding.constraints.iter().find(|c| c.surface == id && !c.over)?;
        let window = self.root(id);
        let w = self.windows.get(&window)?;
        let size = self.surfaces.get(&id)?.content.as_ref().map(|c| (c.w, c.h))?;
        let at = self.content_offset(id);
        let whole = crate::surface::Rect { x: at.0, y: at.1, w: size.0, h: size.1 };
        let room = match &c.region {
            Some(r) => region_bounds(r, whole)?,
            None => whole,
        };
        let (_, dx, dy) = self.parts(window).into_iter().find(|p| p.0 == id)?;
        let place = |v: i32, at: i32, d: i32, area: i32| (v - at).saturating_add(d).saturating_sub(area);
        let (x, y) = (place(room.x, at.0, dx, w.area.x), place(room.y, at.1, dy, w.area.y));
        let side = |from: i32, size: i32| (from.max(0) as u32, (from.saturating_add(size)).max(0) as u32);
        let ((x, right), (y, bottom)) = (side(x, room.w), side(y, room.h));
        let area = Area { x, y, w: right.saturating_sub(x), h: bottom.saturating_sub(y) };
        let hold = if c.lock.is_some() { Hold::Still } else { Hold::Inside };
        Some((w.shown_slot()? as u32, hold, area))
    }

    /// Tell the compositor what has changed since the last round.
    pub fn update_holding(&mut self) {
        let h = &mut self.holding;
        h.relatives.retain(|r| r.resource.is_alive());
        let watches = !h.relatives.is_empty();
        if std::mem::replace(&mut h.watches, watches) != watches {
            let r = self.compositor.watch_motion(watches).map(drop);
            self.sent(r);
        }
        let wanted = self.wanted();
        if wanted != self.holding.asked {
            let old = std::mem::replace(&mut self.holding.asked, wanted);
            let other = old.filter(|o| wanted.is_none_or(|w| w.0 != o.0));
            if let Some((slot, ..)) = other {
                self.holding.on = false;
                self.holding.constraints.iter_mut().for_each(|c| c.turn(false));
                let r = self.compositor.hold(slot as usize, None, Area::default()).map(drop);
                self.sent(r);
            }
            if let Some((slot, hold, area)) = wanted {
                let r = self.compositor.hold(slot as usize, Some(hold), area).map(drop);
                self.sent(r);
            }
        }
        if let Some((slot, (x, y))) = self.holding.shift.take() {
            let r = self.compositor.shift_pointer(slot as usize, x, y).map(drop);
            self.sent(r);
        }
        // Another one may have come in the place of one that is gone.
        self.tell_holder();
    }

    fn tell_holder(&mut self) {
        let on = self.seat.pointer_on.filter(|_| self.holding.on && self.holding.asked.is_some());
        let Some((id, ..)) = on else { return };
        if let Some(c) = self.holding.constraints.iter_mut().find(|c| c.surface == id && !c.over) {
            c.turn(true);
        }
    }

    /// The compositor says whether the window holds the pointer.
    pub fn now_holds(&mut self, on: bool) {
        self.holding.on = on;
        if on {
            self.tell_holder();
        } else {
            self.holding.constraints.iter_mut().for_each(|c| c.turn(false));
        }
    }

    /// After an update, since the compositor may be another version, too.
    pub fn hold_again(&mut self) {
        self.holding.watches = false;
        if let Some((slot, hold, area)) = self.holding.asked {
            let r = self.compositor.hold(slot as usize, Some(hold), area).map(drop);
            self.sent(r);
        }
    }

    /// The window in this slot is gone, and another one may come there.
    pub fn slot_gone(&mut self, slot: u32) {
        self.holding.shift.take_if(|s| s.0 == slot);
        if self.holding.asked.take_if(|a| a.0 == slot).is_some() {
            self.now_holds(false);
        }
    }

    pub fn constraints_committed(&mut self, id: Id) {
        for c in self.holding.constraints.iter_mut().filter(|c| c.surface == id) {
            if let Some(r) = c.next_region.take() {
                c.region = r;
            }
            c.hint = c.next_hint.take().or(c.hint);
        }
    }

    pub fn constraints_gone(&mut self, id: Id) {
        self.holding.constraints.iter_mut().filter(|c| c.surface == id).for_each(|c| c.over = true);
    }

    fn end_constraint(&mut self, resource: &impl Resource) {
        let Some(i) = self.holding.constraints.iter().position(|c| c.is(resource)) else { return };
        let c = self.holding.constraints.remove(i);
        let on = self.seat.pointer_on.filter(|on| c.active && c.lock.is_some() && on.0 == c.surface);
        if let (Some((id, x, y)), Some((to_x, to_y)), Some((slot, ..))) = (on, c.hint, self.holding.asked) {
            // Only to a place on the surface.
            let to = (to_x.floor() as i32, to_y.floor() as i32);
            if self.takes(id, to.0, to.1) {
                self.holding.shift = Some((slot, (to.0.saturating_sub(x), to.1.saturating_sub(y))));
            }
        }
    }

    fn constraint(&mut self, resource: &impl Resource) -> Option<&mut Constraint> {
        self.holding.constraints.iter_mut().find(|c| c.is(resource))
    }
}

fn copy(region: Option<WlRegion>) -> Option<Region> {
    region.and_then(|r| Some(r.data::<Mutex<Region>>()?.lock().unwrap().clone()))
}

impl GlobalDispatch<ZwpRelativePointerManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<ZwpRelativePointerManagerV1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(new, ());
    }
}

impl Dispatch<ZwpRelativePointerManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwpRelativePointerManagerV1,
        request: zwp_relative_pointer_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_relative_pointer_manager_v1::Request::GetRelativePointer { id, pointer } = request {
            state.holding.relatives.push(Relative { resource: init.init(id, ()), pointer });
        }
    }
}

impl Dispatch<ZwpRelativePointerV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpRelativePointerV1,
        _: zwp_relative_pointer_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl GlobalDispatch<ZwpPointerConstraintsV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<ZwpPointerConstraintsV1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(new, ());
    }
}

impl Dispatch<ZwpPointerConstraintsV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &ZwpPointerConstraintsV1,
        request: zwp_pointer_constraints_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use zwp_pointer_constraints_v1::Request;
        let mut add = |surface: WlSurface, region, lifetime, lock, confine| {
            let Some(id) = surface.data::<Id>().copied() else { return };
            if state.holding.constraints.iter().any(|c| c.surface == id && !c.over) {
                let error = zwp_pointer_constraints_v1::Error::AlreadyConstrained;
                return resource.post_error(error, "the surface has this already");
            }
            state.holding.constraints.push(Constraint {
                lock,
                confine,
                surface: id,
                region: copy(region),
                next_region: None,
                hint: None,
                next_hint: None,
                lasts: lifetime == WEnum::Value(Lifetime::Persistent),
                active: false,
                over: !surface.is_alive(),
            });
        };
        match request {
            Request::LockPointer { id, surface, region, lifetime, .. } => {
                add(surface, region, lifetime, Some(init.init(id, ())), None)
            }
            Request::ConfinePointer { id, surface, region, lifetime, .. } => {
                add(surface, region, lifetime, None, Some(init.init(id, ())))
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpLockedPointerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &ZwpLockedPointerV1,
        request: zwp_locked_pointer_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let Some(c) = state.constraint(resource) else { return };
        match request {
            zwp_locked_pointer_v1::Request::SetCursorPositionHint { surface_x, surface_y } => {
                c.next_hint = Some((surface_x, surface_y))
            }
            zwp_locked_pointer_v1::Request::SetRegion { region } => c.next_region = Some(copy(region)),
            zwp_locked_pointer_v1::Request::Destroy => state.end_constraint(resource),
            _ => {}
        }
    }

    // The app may be gone without a word.
    fn destroyed(state: &mut Self, _: wayland_server::backend::ClientId, resource: &ZwpLockedPointerV1, _: &()) {
        state.holding.constraints.retain(|c| !c.is(resource));
    }
}

impl Dispatch<ZwpConfinedPointerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &ZwpConfinedPointerV1,
        request: zwp_confined_pointer_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let Some(c) = state.constraint(resource) else { return };
        match request {
            zwp_confined_pointer_v1::Request::SetRegion { region } => c.next_region = Some(copy(region)),
            zwp_confined_pointer_v1::Request::Destroy => state.end_constraint(resource),
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: wayland_server::backend::ClientId, resource: &ZwpConfinedPointerV1, _: &()) {
        state.holding.constraints.retain(|c| !c.is(resource));
    }
}
