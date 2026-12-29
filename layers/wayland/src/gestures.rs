// SPDX-License-Identifier: MIT
//! pointer-gestures: what fingers do on a touchpad, for the app that the pointer is on when it begins. Scrolling is
//! something else, and clicking by tapping too.
use crate::earlier::{object, objects, Globals};
use crate::seat::same_client;
use crate::State;
use bwwm::{Gesture, Touch, FINE, WHOLE};
use wayland_protocols::wp::pointer_gestures::zv1::server::{
    zwp_pointer_gesture_hold_v1::{self, ZwpPointerGestureHoldV1},
    zwp_pointer_gesture_pinch_v1::{self, ZwpPointerGesturePinchV1},
    zwp_pointer_gesture_swipe_v1::{self, ZwpPointerGestureSwipeV1},
    zwp_pointer_gestures_v1::{self, ZwpPointerGesturesV1},
};
use wayland_server::protocol::wl_surface::WlSurface;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New};

pub const GLOBALS: Globals =
    &[("zwp_pointer_gestures_v1", |d, _| d.create_global::<State, ZwpPointerGesturesV1, ()>(3, ()))];

/// Objects that apps hear of gestures with.
#[derive(Default)]
pub struct Gestures {
    swipes: Vec<ZwpPointerGestureSwipeV1>,
    pinches: Vec<ZwpPointerGesturePinchV1>,
    holds: Vec<ZwpPointerGestureHoldV1>,
    now: Option<Now>,
}
bw_abi::keep!(struct Gestures { swipes with objects, pinches with objects, holds with objects, now });

/// The one that the user makes right now.
struct Now {
    kind: Kind,
    surface: WlSurface,
    /// So many of the objects of this kind were there when it began. Others don't hear of it.
    known: usize,
    /// What an app that didn't keep up hasn't heard yet: way and angle.
    owed: Option<(i64, i64, i64)>,
    scale: u32,
}
bw_abi::keep!(struct Now { kind, surface with object, known, owed, scale });

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Swipe,
    Pinch,
    Hold,
}
bw_abi::keep!(
    enum Kind {
        Swipe {},
        Pinch {},
        Hold {},
    }
);

impl State {
    pub fn gesture(&mut self, what: Gesture) {
        match what {
            Gesture::Begin { touch, fingers } => self.begin_gesture(touch, fingers),
            Gesture::Turn { scale, angle } => {
                if let Some(n) = &mut self.gestures.now {
                    let (x, y, a) = n.owed.unwrap_or_default();
                    (n.owed, n.scale) = (Some((x, y, a.saturating_add(angle.into()))), scale);
                }
            }
            Gesture::Move(by) => {
                let Some(n) = &mut self.gestures.now else { return };
                let (x, y, a) = n.owed.unwrap_or_default();
                n.owed = Some((x.saturating_add(by.x.into()), y.saturating_add(by.y.into()), a));
                if self.may_tell() {
                    self.tell_gesture();
                }
            }
            Gesture::End { cancelled } => self.end_gesture(cancelled),
        }
    }

    fn begin_gesture(&mut self, touch: Touch, fingers: u32) {
        self.end_gesture(true);
        // It has to know where the pointer is.
        self.catch_up();
        let Some(surface) = self.seat.pointer_on.and_then(|on| self.surfaces.get(&on.0)).map(|s| s.resource.clone())
        else {
            return;
        };
        let (serial, time) = (self.serial(), self.time());
        let g = &self.gestures;
        let (kind, known) = match touch {
            Touch::Swipe => {
                let theirs = g.swipes.iter().filter(|s| same_client(*s, &surface));
                theirs.for_each(|s| s.begin(serial, time, &surface, fingers));
                (Kind::Swipe, g.swipes.len())
            }
            Touch::Pinch => {
                let theirs = g.pinches.iter().filter(|p| same_client(*p, &surface));
                theirs.for_each(|p| p.begin(serial, time, &surface, fingers));
                (Kind::Pinch, g.pinches.len())
            }
            Touch::Hold => {
                let theirs = g.holds.iter().filter(|h| same_client(*h, &surface));
                theirs.for_each(|h| h.begin(serial, time, &surface, fingers));
                (Kind::Hold, g.holds.len())
            }
        };
        self.gestures.now = Some(Now { kind, surface, known, owed: None, scale: WHOLE as u32 });
    }

    /// Say how far the fingers went, if the app doesn't know.
    pub fn tell_gesture(&mut self) {
        let time = self.time();
        let g = &mut self.gestures;
        let Some(n) = &mut g.now else { return };
        let Some((x, y, angle)) = n.owed.take() else { return };
        let (x, y) = (x as f64 / FINE as f64, y as f64 / FINE as f64);
        match n.kind {
            Kind::Swipe => {
                let theirs = g.swipes.iter().take(n.known).filter(|s| same_client(*s, &n.surface));
                theirs.for_each(|s| s.update(time, x, y));
            }
            Kind::Pinch => {
                let (scale, angle) = (n.scale as f64 / WHOLE as f64, angle as f64 / WHOLE as f64);
                let theirs = g.pinches.iter().take(n.known).filter(|p| same_client(*p, &n.surface));
                theirs.for_each(|p| p.update(time, x, y, scale, angle));
            }
            Kind::Hold => {}
        }
    }

    fn end_gesture(&mut self, cancelled: bool) {
        self.tell_gesture();
        let Some(n) = self.gestures.now.take() else { return };
        let (serial, time, cancelled) = (self.serial(), self.time(), cancelled.into());
        let g = &self.gestures;
        match n.kind {
            Kind::Swipe => {
                let theirs = g.swipes.iter().take(n.known).filter(|s| same_client(*s, &n.surface));
                theirs.for_each(|s| s.end(serial, time, cancelled));
            }
            Kind::Pinch => {
                let theirs = g.pinches.iter().take(n.known).filter(|p| same_client(*p, &n.surface));
                theirs.for_each(|p| p.end(serial, time, cancelled));
            }
            Kind::Hold => {
                let theirs = g.holds.iter().take(n.known).filter(|h| same_client(*h, &n.surface));
                theirs.for_each(|h| h.end(serial, time, cancelled));
            }
        }
    }
}

impl GlobalDispatch<ZwpPointerGesturesV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<ZwpPointerGesturesV1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(new, ());
    }
}

impl Dispatch<ZwpPointerGesturesV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwpPointerGesturesV1,
        request: zwp_pointer_gestures_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use zwp_pointer_gestures_v1::Request;
        match request {
            Request::GetSwipeGesture { id, .. } => state.gestures.swipes.push(init.init(id, ())),
            Request::GetPinchGesture { id, .. } => state.gestures.pinches.push(init.init(id, ())),
            Request::GetHoldGesture { id, .. } => state.gestures.holds.push(init.init(id, ())),
            _ => {}
        }
    }
}

/// These can only be destroyed.
macro_rules! listens {
    ($($kind:ty: $module:ident, $list:ident, $which:ident;)*) => {
        $(impl Dispatch<$kind, ()> for State {
            fn request(
                _: &mut Self,
                _: &Client,
                _: &$kind,
                _: $module::Request,
                _: &(),
                _: &DisplayHandle,
                _: &mut DataInit<'_, Self>,
            ) {
            }

            fn destroyed(state: &mut Self, _: wayland_server::backend::ClientId, gone: &$kind, _: &()) {
                let g = &mut state.gestures;
                let Some(i) = g.$list.iter().position(|o| o == gone) else { return };
                g.$list.remove(i);
                if let Some(n) = g.now.as_mut().filter(|n| n.kind == Kind::$which && i < n.known) {
                    n.known -= 1;
                }
            }
        })*
    };
}
listens! {
    ZwpPointerGestureSwipeV1: zwp_pointer_gesture_swipe_v1, swipes, Swipe;
    ZwpPointerGesturePinchV1: zwp_pointer_gesture_pinch_v1, pinches, Pinch;
    ZwpPointerGestureHoldV1: zwp_pointer_gesture_hold_v1, holds, Hold;
}
