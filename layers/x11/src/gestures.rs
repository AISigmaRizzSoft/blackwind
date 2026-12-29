// SPDX-License-Identifier: MIT
//! What fingers do on a touchpad, as the X Input Extension has it since version 2.4. Apps can't hear of fingers that
//! just rest there.
use crate::server::*;
use crate::xinput::{fixed, POINTER, POINTER_SOURCE};
use bwwm::{Gesture, Motion, Touch, FINE, WHOLE};
use x11rb_protocol::protocol::xinput::*;
use x11rb_protocol::protocol::xproto::GE_GENERIC_EVENT;

/// The numbers of the events, each followed by those for going on and for the end.
const PINCH: u8 = 27;
const SWIPE: u8 = 30;

/// An app gets all events of a gesture, or none. There is no room for the last one in the masks that we keep, so the
/// others stand for it.
pub const PINCHES: u32 = 7 << PINCH;
pub const SWIPES: u32 = 3 << SWIPE;

/// The one that the user makes right now, and who hears of it.
pub struct Now {
    client: u32,
    window: u32,
    pinch: bool,
    fingers: u32,
    scale: u32,
    angle: i32,
}
bw_abi::keep!(struct Now { client, window, pinch, fingers, scale, angle });

impl Server {
    pub fn gesture(&mut self, what: Gesture) {
        match what {
            Gesture::Begin { touch, fingers } => {
                self.end_gesture(true);
                let pinch = match touch {
                    Touch::Swipe => false,
                    Touch::Pinch => true,
                    Touch::Hold => return,
                };
                let Some((client, window)) = self.hears_gesture(if pinch { PINCH } else { SWIPE }) else { return };
                self.input.gesture = Some(Now { client, window, pinch, fingers, scale: WHOLE as u32, angle: 0 });
                self.tell_gesture(0, Motion::default(), false);
            }
            Gesture::Turn { scale, angle } => {
                if let Some(n) = &mut self.input.gesture {
                    (n.scale, n.angle) = (scale, angle);
                }
            }
            Gesture::Move(by) => self.tell_gesture(1, by, false),
            Gesture::End { cancelled } => self.end_gesture(cancelled),
        }
    }

    fn end_gesture(&mut self, cancelled: bool) {
        self.tell_gesture(2, Motion::default(), cancelled);
        self.input.gesture = None;
    }

    /// The first window from the pointer up on which an app wants this, or the one that has grabbed the pointer.
    fn hears_gesture(&self, kind: u8) -> Option<(u32, u32)> {
        let source = self.input.inside;
        // As with other input, what happens on a title bar is about the window.
        let about = if source == ROOT { self.input.over? } else { source };
        let first = |only: Option<u32>| {
            self.up(source).into_iter().find_map(|w| {
                let mut to = self.listeners(w, kind).into_iter();
                to.find(|c| only.is_none_or(|o| o == *c) && self.may_watch(*c, about)).map(|c| (c, w))
            })
        };
        match self.input.pointer_grab {
            None => first(None),
            Some(g) if g.xi => {
                let own = first(Some(g.client)).filter(|_| g.owner_events);
                own.or((g.mask >> kind & 1 != 0).then_some((g.client, g.window)))
            }
            Some(_) => None,
        }
    }

    /// The step is 0 for the beginning, 1 for going on, and 2 for the end.
    fn tell_gesture(&mut self, step: u8, by: Motion, cancelled: bool) {
        let Some(n) = &mut self.input.gesture else { return };
        let Now { client, window, pinch, fingers, scale, .. } = *n;
        // It counts from the last time.
        let angle = std::mem::take(&mut n.angle);
        if !self.windows.contains_key(&window) {
            self.input.gesture = None;
            return;
        }
        let e = self.input_event(0, 0, window, self.input.inside, self.time(), 0);
        let (mods, group) = self.modifiers(client);
        let precise = |v: i32| v.saturating_mul(WHOLE / FINE);
        let flags = u32::from(cancelled);
        let swipe = GestureSwipeBeginEvent {
            response_type: GE_GENERIC_EVENT,
            extension: XINPUT.major,
            sequence: 0,
            length: 0,
            event_type: u16::from(SWIPE + step),
            deviceid: POINTER,
            time: e.time,
            detail: fingers,
            root: ROOT,
            event: window,
            child: e.child,
            root_x: fixed(e.root_x),
            root_y: fixed(e.root_y),
            event_x: fixed(e.event_x),
            event_y: fixed(e.event_y),
            delta_x: precise(by.x),
            delta_y: precise(by.y),
            delta_unaccel_x: precise(by.raw_x),
            delta_unaccel_y: precise(by.raw_y),
            sourceid: POINTER_SOURCE,
            mods,
            group,
            flags: flags.into(),
        };
        if !pinch {
            return self.long_event(client, swipe);
        }
        let event = GesturePinchBeginEvent {
            response_type: swipe.response_type,
            extension: swipe.extension,
            sequence: 0,
            length: 0,
            event_type: u16::from(PINCH + step),
            deviceid: swipe.deviceid,
            time: swipe.time,
            detail: swipe.detail,
            root: swipe.root,
            event: swipe.event,
            child: swipe.child,
            root_x: swipe.root_x,
            root_y: swipe.root_y,
            event_x: swipe.event_x,
            event_y: swipe.event_y,
            delta_x: swipe.delta_x,
            delta_y: swipe.delta_y,
            delta_unaccel_x: swipe.delta_unaccel_x,
            delta_unaccel_y: swipe.delta_unaccel_y,
            scale: scale.min(i32::MAX as u32) as i32,
            delta_angle: angle,
            sourceid: swipe.sourceid,
            mods: swipe.mods,
            group: swipe.group,
            flags: flags.into(),
        };
        self.long_event(client, event);
    }
}
