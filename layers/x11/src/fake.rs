// SPDX-License-Identifier: MIT
//! XTEST: apps that press keys and buttons in place of the user.
//!
//! On other X servers, this is how any app can do anything as the user. Here it
//! gets only to the windows of the same app, and only while the user is in them.
//! It never leaves this server, so the desktop and other apps don't hear of it.
use crate::server::*;
use crate::sync::Condition;
use bw_abi::keep;
use x11rb_protocol::protocol::xproto::*;
use x11rb_protocol::protocol::xtest::*;
use x11rb_protocol::protocol::Request as R;

/// Buttons after this one don't exist.
const LAST_BUTTON: u8 = 32;
/// The first key.
const FIRST_KEY: u8 = 8;
/// Nobody needs to wait longer than this many milliseconds.
const LONGEST: u32 = 60_000;

/// Something to do for an app.
#[derive(Clone, Copy)]
pub struct Fake {
    /// As in core events.
    kind: u8,
    detail: u8,
    at: (i32, i32),
}
keep!(struct Fake { kind, detail, at });

/// What an app holds down: its number, whether that is a key, and which.
pub type Pressed = Vec<(u32, bool, u8)>;

impl Server {
    pub fn fake_request(&mut self, c: u32, request: R) -> Res {
        match request {
            R::XtestGetVersion(_) => {
                self.reply(c, GetVersionReply { sequence: 0, length: 0, major_version: 2, minor_version: 2 });
                Ok(())
            }
            R::XtestCompareCursor(r) => {
                // One is whatever the pointer looks like now.
                let other = match r.cursor {
                    0 => None,
                    1 => self.input.grab_cursor.clone().or_else(|| self.pointer_look(self.input.inside)),
                    id => Some(self.cursor(id)?),
                };
                let same = match (&self.window(r.window)?.cursor, &other) {
                    (Some(a), Some(b)) => std::rc::Rc::ptr_eq(a, b),
                    (None, None) => true,
                    _ => false,
                };
                self.reply(c, CompareCursorReply { same, sequence: 0, length: 0 });
                Ok(())
            }
            R::XtestFakeInput(r) => {
                let good = match r.type_ {
                    KEY_PRESS_EVENT | KEY_RELEASE_EVENT => r.detail >= FIRST_KEY,
                    BUTTON_PRESS_EVENT | BUTTON_RELEASE_EVENT => (1..=LAST_BUTTON).contains(&r.detail),
                    MOTION_NOTIFY_EVENT => r.detail <= 1,
                    // The others are for devices of the first input extension.
                    _ => false,
                };
                if !good {
                    return Err(Fail(BAD_VALUE, r.detail as u32));
                }
                let fake = Fake { kind: r.type_, detail: r.detail, at: (r.root_x.into(), r.root_y.into()) };
                if r.time == 0 {
                    self.do_fake(c, fake);
                } else {
                    let until = self.time().wrapping_add(r.time.min(LONGEST));
                    self.clients.get_mut(&c).unwrap().waits_for = Some(Condition::Fake(until, fake));
                }
                Ok(())
            }
            // Nobody can keep others from going on, so there is nothing to be exempt from.
            R::XtestGrabControl(_) => Ok(()),
            other => self.saver_request(c, other),
        }
    }

    fn pointer_look(&self, window: u32) -> Option<crate::cursor::Cursor> {
        self.up(window).into_iter().find_map(|w| self.windows[&w].cursor.clone())
    }

    pub fn do_fake(&mut self, c: u32, f: Fake) {
        let over = self.input.over.is_some_and(|t| self.same_app(c, Self::owner(t)));
        let is_button = [BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT].contains(&f.kind);
        let pressed = [KEY_PRESS_EVENT, BUTTON_PRESS_EVENT].contains(&f.kind);
        let held = (c, !is_button, f.detail);
        let mine = self.pressed.contains(&held);
        // What it holds down it may always let go.
        let may = if is_button { over && self.has_keyboard(c) } else { self.has_keyboard(c) };
        if !(may || mine && !pressed) {
            return self.say(c, "wants to use other apps in place of the user, which has no effect".into());
        }
        if f.kind == MOTION_NOTIFY_EVENT {
            let to = if f.detail == 1 { 0 } else { ROOT };
            let _ = self.warp(c, (0, (0, 0), (0, 0)), to, f.at);
            return;
        }
        self.pressed.retain(|p| *p != held);
        // Such as when the user holds it, too.
        let down = if is_button { self.is_button_down(f.detail) } else { Some(self.is_down(f.detail)) };
        if down.unwrap_or(mine) == pressed {
            return;
        }
        if pressed {
            self.pressed.push(held);
        }
        if is_button {
            self.button(f.detail, pressed);
        } else {
            self.key((f.detail - FIRST_KEY) as u32, pressed);
        }
    }

    /// An app is gone, so nobody else would do that.
    pub fn release_fakes(&mut self, c: u32) {
        for (_, is_key, detail) in self.pressed.iter().filter(|p| p.0 == c).copied().collect::<Vec<_>>() {
            let kind = if is_key { KEY_RELEASE_EVENT } else { BUTTON_RELEASE_EVENT };
            self.do_fake(c, Fake { kind, detail, at: (0, 0) });
        }
        self.pressed.retain(|p| p.0 != c);
    }
}
