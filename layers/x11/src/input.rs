// SPDX-License-Identifier: MIT
//! The pointer, the keyboard and focus: which app hears of what.
//!
//! Unlike on other servers, an app only gets what is meant for its own
//! windows. The compositor doesn't give us anything else in the first place.
use crate::cursor::Cursor;
use crate::gestures;
use crate::keymap::Keymap;
use crate::server::*;
use crate::warp::Asked;
use crate::xinput::Wheel;
use bw_abi::{keep, In, Keep, Out, State};
use bwwm::Motion;
use std::io::Result;
use std::time::{Duration, Instant};
use x11rb_protocol::protocol::xproto::*;

pub const REPEAT_DELAY: Duration = Duration::from_millis(500);
pub const REPEAT_EVERY: Duration = Duration::from_millis(33);
/// Grabs waiting for a key or button. One app doesn't need many.
const MAX_GRABS: usize = 4096;
/// Focus is wherever the pointer is, or nowhere.
const POINTER_ROOT: u32 = 1;

/// The window for keys, and what should happen when it is gone.
pub struct Focus(pub u32, pub InputFocus);

impl Keep for Focus {
    fn write(&self, out: &mut Out) -> State {
        (self.0, u8::from(self.1)).write(out)
    }
    fn read(state: &State, from: &mut In) -> std::result::Result<Self, String> {
        let (window, revert): (u32, u8) = Keep::read(state, from)?;
        Ok(Focus(window, revert.into()))
    }
}

pub struct Input {
    pub keymap: Keymap,
    pub focus: Focus,
    /// The top that the user chose.
    pub active: Option<u32>,
    /// On the screen.
    pub pointer: (i32, i32),
    /// The top that the compositor says the pointer is on.
    pub over: Option<u32>,
    /// The window the pointer is in. The root if it isn't in any of ours.
    pub inside: u32,
    /// As in events: the first button is 0x100.
    pub buttons: u16,
    down: [u8; 32],
    pub pointer_grab: Option<Grab>,
    pub keyboard_grab: Option<Grab>,
    button_grabs: Vec<Waiting>,
    key_grabs: Vec<Waiting>,
    /// The key being held, and when it repeats next.
    held: Option<(u8, Instant)>,
    /// Parts of a notch of the wheel.
    wheel: (i32, i32),
    pub grab_cursor: Option<Cursor>,
    /// All of the scrolling so far, for apps that can do it smoothly.
    pub scrolled: Wheel,
    /// A button is only there because of the wheel.
    pub emulated: bool,
    /// A key is only there because it is being held.
    pub repeating: bool,
    /// The compositor wants popups to go.
    pub dismiss: bool,
    pub asked: Asked,
    /// What fingers do on the touchpad right now, if an app hears it.
    pub gesture: Option<gestures::Now>,
}

keep!(
    struct Input {
        keymap, focus, active, pointer, over, inside, buttons, down, pointer_grab, keyboard_grab, button_grabs,
        key_grabs, held, wheel, grab_cursor, scrolled, emulated, repeating, dismiss,
        asked = Asked::default(), gesture = None
    }
);

#[derive(Clone, Copy)]
pub struct Grab {
    pub client: u32,
    pub window: u32,
    pub owner_events: bool,
    pub mask: u32,
    /// Ends when all buttons or this key are up.
    pub until_up: Option<u8>,
    /// Started by itself, when a button went down.
    pub implicit: bool,
    /// Made with the input extension. The mask is of its kind, and so are the
    /// events.
    pub xi: bool,
    /// What the pointer looks like meanwhile, if not zero.
    pub cursor: u32,
    /// The window that the pointer should stay in, if not zero.
    pub confine: u32,
}

keep!(struct Grab { client, window, owner_events, mask, until_up, implicit, xi, cursor, confine = 0 });

#[derive(Clone, Copy)]
struct Waiting {
    grab: Grab,
    /// Zero for any.
    detail: u8,
    modifiers: u16,
}

keep!(struct Waiting { grab, detail, modifiers });

impl Input {
    pub fn new() -> Result<Input> {
        Ok(Input {
            keymap: Keymap::new()?,
            focus: Focus(0, InputFocus::NONE),
            active: None,
            pointer: (0, 0),
            over: None,
            inside: ROOT,
            buttons: 0,
            down: [0; 32],
            pointer_grab: None,
            keyboard_grab: None,
            button_grabs: vec![],
            key_grabs: vec![],
            held: None,
            wheel: (0, 0),
            grab_cursor: None,
            scrolled: Wheel::default(),
            emulated: false,
            repeating: false,
            dismiss: false,
            asked: Asked::default(),
            gesture: None,
        })
    }

    fn state(&self) -> u16 {
        self.keymap.active() | self.buttons
    }

    /// The compositor takes over the button that is down.
    pub fn release_for_drag(&mut self) {
        self.buttons = 0;
        self.pointer_grab = None;
    }

    pub fn repeat_at(&self) -> Option<Instant> {
        self.held.map(|h| h.1)
    }
}

/// How focus or the pointer went from one window to another, from the point of
/// view of each window.
#[derive(PartialEq, Clone, Copy)]
enum Way {
    Leave,
    Enter,
}

impl Server {
    /// The window, its parent and so on, up to the root.
    pub fn up(&self, id: u32) -> Vec<u32> {
        let next = |w: &u32| self.windows.get(w).map(|w| w.parent).filter(|p| *p != 0);
        std::iter::successors(Some(id).filter(|w| self.windows.contains_key(w)), next).collect()
    }

    /// Who gets told when something moves between windows: window, way, detail,
    /// and the child it was in or went to. Zero is outside of everything.
    fn crossing(&self, from: u32, to: u32) -> Vec<(u32, Way, NotifyDetail, u32)> {
        use NotifyDetail as D;
        use Way::*;
        let (a, b) = (self.up(from), self.up(to));
        let mut out = vec![];
        if from == to {
            return out;
        }
        let before = |list: &[u32], i: usize| if i == 0 { 0 } else { list[i - 1] };
        if let Some(i) = a.iter().position(|w| *w == to) {
            out.push((from, Leave, D::ANCESTOR, 0));
            (1..i).for_each(|j| out.push((a[j], Leave, D::VIRTUAL, a[j - 1])));
            out.push((to, Enter, D::INFERIOR, 0));
        } else if let Some(i) = b.iter().position(|w| *w == from) {
            out.push((from, Leave, D::INFERIOR, 0));
            (1..i).rev().for_each(|j| out.push((b[j], Enter, D::VIRTUAL, b[j - 1])));
            out.push((to, Enter, D::ANCESTOR, 0));
        } else {
            let common = a.iter().find(|w| b.contains(w));
            let end = |list: &[u32]| common.map_or(list.len(), |c| list.iter().position(|w| w == c).unwrap());
            for j in 0..end(&a) {
                out.push((a[j], Leave, if j == 0 { D::NONLINEAR } else { D::NONLINEAR_VIRTUAL }, before(&a, j)));
            }
            for j in (0..end(&b)).rev() {
                out.push((b[j], Enter, if j == 0 { D::NONLINEAR } else { D::NONLINEAR_VIRTUAL }, before(&b, j)));
            }
        }
        out
    }

    /// Fill in an event about the pointer or a key, as one window sees it.
    pub fn input_event(&self, kind: u8, detail: u8, window: u32, source: u32, time: u32, state: u16) -> KeyPressEvent {
        let (x, y) = self.input.pointer;
        let (left, top) = self.screen_origin(window);
        let up = self.up(source);
        let child = up.iter().position(|w| *w == window).filter(|i| *i > 0).map_or(0, |i| up[i - 1]);
        KeyPressEvent {
            response_type: kind,
            detail,
            sequence: 0,
            time,
            root: ROOT,
            event: window,
            child,
            root_x: x as i16,
            root_y: y as i16,
            event_x: (x - left) as i16,
            event_y: (y - top) as i16,
            state: state.into(),
            same_screen: true,
        }
    }

    /// Windows that an event passes, from where it happened up to a last one.
    /// Each comes with what doesn't get to its parent.
    fn passes(&self, source: u32, last: u32) -> Vec<u32> {
        let mut all = self.up(source);
        if let Some(i) = all.iter().position(|w| *w == last) {
            all.truncate(i + 1);
        }
        all
    }

    /// Send an event the ordinary way: to the first window that somebody wants
    /// it on. Returns that window and who.
    fn deliver(&mut self, e: KeyPressEvent, mask: u32, source: u32, last: u32, only: Option<Grab>) -> Option<Grab> {
        // Around a window, such as on the title bar we gave it, is the root. That
        // belongs to all, but what the user does there is about the window.
        let keys = u32::from(EventMask::KEY_PRESS | EventMask::KEY_RELEASE);
        let about = match source {
            ROOT if mask & keys != 0 => self.input.active?,
            ROOT => self.input.over?,
            BRIDGE => self.input.active?,
            _ => source,
        };
        for w in self.passes(source, last) {
            if only.is_none_or(|o| o.xi) {
                let mut to = self.listeners(w, e.response_type);
                to.retain(|c| only.is_none_or(|o| o.client == *c) && self.may_watch(*c, about));
                if let Some(first) = to.first().copied() {
                    let e = self.input_event(e.response_type, e.detail, w, source, e.time, e.state.into());
                    to.into_iter().for_each(|c| self.send_input(c, &e));
                    return Some(self.implicit_grab(first, w, true));
                }
            }
            let window = &self.windows[&w];
            let wants =
                |(c, m): (&u32, &u32)| (m & mask != 0 && only.is_none_or(|o| !o.xi && o.client == *c)).then_some(*c);
            let mut to: Vec<u32> = window.masks.iter().filter_map(wants).collect();
            let stop = window.dont_propagate & mask != 0;
            to.retain(|c| self.may_watch(*c, about));
            if let Some(first) = to.first().copied() {
                let e = self.input_event(e.response_type, e.detail, w, source, e.time, e.state.into());
                to.into_iter().for_each(|c| self.event(c, e));
                return Some(self.implicit_grab(first, w, false));
            }
            if stop {
                break;
            }
        }
        None
    }

    pub fn deliver_grabbed(&mut self, g: Grab, e: KeyPressEvent, mask: u32, source: u32, last: u32) {
        if g.owner_events && self.deliver(e, mask, source, last, Some(g)).is_some() {
            return;
        }
        let mask = if g.xi { 1 << e.response_type } else { mask };
        if g.mask & mask != 0 && self.windows.contains_key(&g.window) {
            let e = self.input_event(e.response_type, e.detail, g.window, source, e.time, e.state.into());
            if g.xi {
                self.send_input(g.client, &e);
            } else {
                self.event(g.client, e);
            }
        }
    }

    /// The grab that a button starts if this app got the press.
    fn implicit_grab(&self, client: u32, window: u32, xi: bool) -> Grab {
        let w = &self.windows[&window];
        let mask = match xi {
            true => w.input_masks.iter().filter(|(k, _)| k.0 == client).fold(0, |a, (_, m)| a | m),
            false => w.masks.get(&client).copied().unwrap_or(0),
        };
        let owner_events = !xi && mask & u32::from(EventMask::OWNER_GRAB_BUTTON) != 0;
        Grab { client, window, owner_events, mask, until_up: Some(0), implicit: true, xi, cursor: 0, confine: 0 }
    }

    // The pointer.

    fn cross_pointer(&mut self, from: u32, to: u32, mode: NotifyMode) {
        let time = self.time();
        let focus = self.input.focus.0;
        for (w, way, detail, child) in self.crossing(from, to) {
            let (kind, mask) = match way {
                Way::Enter => (ENTER_NOTIFY_EVENT, u32::from(EventMask::ENTER_WINDOW)),
                Way::Leave => (LEAVE_NOTIFY_EVENT, u32::from(EventMask::LEAVE_WINDOW)),
            };
            let mut e = self.input_event(kind, 0, w, w, time, self.input.state());
            e.child = child;
            let focused = focus == POINTER_ROOT || self.up(w).contains(&focus);
            for c in self.listeners(w, kind) {
                if self.input.pointer_grab.is_none_or(|g| g.xi && g.client == c && (g.owner_events || g.window == w)) {
                    self.send_crossing(c, &e, mode, detail, focused);
                }
            }
            let e = EnterNotifyEvent {
                response_type: kind,
                detail,
                sequence: 0,
                time,
                root: ROOT,
                event: w,
                child,
                root_x: e.root_x,
                root_y: e.root_y,
                event_x: e.event_x,
                event_y: e.event_y,
                state: e.state,
                mode,
                same_screen_focus: 2 | focused as u8,
            };
            match self.input.pointer_grab {
                None => self.tell(w, mask.into(), e),
                Some(g) if g.xi => {}
                Some(g) => {
                    let own = self.windows[&w].masks.get(&g.client).filter(|_| g.owner_events).copied().unwrap_or(0);
                    if (if w == g.window { g.mask } else { 0 } | own) & mask != 0 {
                        self.event(g.client, e);
                    }
                }
            }
        }
    }

    /// The deepest window at a point, if it is in this one.
    pub fn hit_in(&self, id: u32, (x, y): (i32, i32)) -> Option<u32> {
        let w = &self.windows[&id];
        let inside = |s: &Option<crate::region::Region>| s.as_ref().is_none_or(|s| s.contains(x, y));
        let b = w.border;
        let within = x >= -b && y >= -b && x < w.w + b && y < w.h + b;
        if !w.mapped || !within || !inside(&w.shape) || !inside(&w.input_shape) {
            return None;
        }
        if x < 0 || y < 0 || x >= w.w || y >= w.h {
            return Some(id);
        }
        let at = |c: &u32| {
            let c = &self.windows[c];
            (x - c.x - c.border, y - c.y - c.border)
        };
        w.children.iter().rev().find_map(|c| self.hit_in(*c, at(c))).or(Some(id))
    }

    fn hit(&self) -> u32 {
        let (x, y) = self.input.pointer;
        let at = |top: u32| {
            let w = &self.windows[&top];
            self.hit_in(top, (x - w.x - w.border, y - w.y - w.border))
        };
        // While a button is down the compositor keeps to one window, but the
        // pointer may be over another.
        if self.input.buttons & 0x1f00 != 0 {
            return self.windows[&ROOT].children.iter().rev().find_map(|c| at(*c)).unwrap_or(ROOT);
        }
        self.input.over.filter(|o| self.windows.contains_key(o)).and_then(at).unwrap_or(ROOT)
    }

    /// Look again which window the pointer is in.
    pub fn pointer_maybe_moved(&mut self) {
        let (old, new) = (self.input.inside, self.hit());
        if old != new {
            self.cross_pointer(old, new, NotifyMode::NORMAL);
            self.input.inside = new;
        }
    }

    pub fn pointer_moved(&mut self, top: Option<u32>, x: i32, y: i32) {
        let same = self.input.pointer == (x, y) && self.input.over == top;
        self.input.over = top;
        if top.is_some() {
            self.input.pointer = (x, y);
        }
        let before = self.input.inside;
        self.pointer_maybe_moved();
        if same || top.is_none() {
            return;
        }
        if self.input.inside != before {
            // Apps forget where the wheel was when the pointer comes back, and
            // without this the first turn would do nothing.
            self.tell_scrolled((true, true));
        }
        let (state, source) = (self.input.state(), self.input.inside);
        let buttons = (state & 0x1f00) as u32;
        let mask = u32::from(EventMask::POINTER_MOTION)
            | buttons
            | if buttons != 0 { u32::from(EventMask::BUTTON_MOTION) } else { 0 };
        let e = self.input_event(MOTION_NOTIFY_EVENT, 0, source, source, self.time(), state);
        match self.input.pointer_grab {
            Some(g) => self.deliver_grabbed(g, e, mask, source, ROOT),
            None => drop(self.deliver(e, mask, source, ROOT, None)),
        }
    }

    pub fn button(&mut self, button: u8, pressed: bool) {
        let (state, source) = (self.input.state(), self.input.inside);
        let bit = if button <= 5 { 0x80 << button } else { 0 };
        let time = self.time();
        if pressed {
            self.input.buttons |= bit;
            let e = self.input_event(BUTTON_PRESS_EVENT, button, source, source, time, state);
            let mask = u32::from(EventMask::BUTTON_PRESS);
            self.raw_input(BUTTON_PRESS_EVENT, button as u32, Motion::default());
            if self.input.pointer_grab.is_none() {
                if let Some(g) = self.find_waiting(false, source, button, state) {
                    self.start_pointer_grab(Grab { until_up: Some(0), ..g });
                }
            }
            if let Some(g) = self.input.pointer_grab {
                self.deliver_grabbed(g, e, mask, source, ROOT);
            } else if let Some(grab) = self.deliver(e, mask, source, ROOT, None) {
                self.input.pointer_grab = Some(grab);
            }
        } else {
            self.input.buttons &= !bit;
            self.raw_input(BUTTON_RELEASE_EVENT, button as u32, Motion::default());
            let e = self.input_event(BUTTON_RELEASE_EVENT, button, source, source, time, state);
            let mask = u32::from(EventMask::BUTTON_RELEASE);
            match self.input.pointer_grab {
                Some(g) => self.deliver_grabbed(g, e, mask, source, ROOT),
                None => drop(self.deliver(e, mask, source, ROOT, None)),
            }
            if self.input.buttons == 0 && self.input.pointer_grab.is_some_and(|g| g.until_up.is_some()) {
                self.end_pointer_grab();
            }
            self.pointer_maybe_moved();
            self.drag_over_early();
        }
    }

    /// Say how far the wheel has come, to those who want to know.
    fn tell_scrolled(&mut self, which: (bool, bool)) {
        self.input.scrolled.moved = which;
        let (state, source) = (self.input.state(), self.input.inside);
        let e = self.input_event(MOTION_NOTIFY_EVENT, 0, source, source, self.time(), state);
        // No core event has a use for it.
        match self.input.pointer_grab {
            Some(g) if g.xi => self.deliver_grabbed(g, e, 0, source, ROOT),
            None => drop(self.deliver(e, 0, source, ROOT, None)),
            _ => {}
        }
        self.input.scrolled.moved = (false, false);
    }

    /// 120 is one notch, which counts as a click of an extra button.
    pub fn scroll(&mut self, x: i32, y: i32) {
        let w = &mut self.input.wheel;
        *w = (w.0.saturating_add(x), w.1.saturating_add(y));
        let notches = (w.0 / 120, w.1 / 120);
        *w = (w.0 % 120, w.1 % 120);
        // Some apps want every little bit of it, as movement of another axis.
        let s = &mut self.input.scrolled;
        s.total = (s.total.0.wrapping_add(x), s.total.1.wrapping_add(y));
        self.tell_scrolled((x != 0, y != 0));
        self.input.emulated = true;
        for (n, less, more) in [(notches.1, 4, 5), (notches.0, 6, 7)] {
            for _ in 0..n.unsigned_abs().min(50) {
                let b = if n < 0 { less } else { more };
                self.button(b, true);
                self.button(b, false);
            }
        }
        self.input.emulated = false;
    }

    /// Popups should go. Apps do that when they see a click outside.
    pub fn dismiss_popups(&mut self) {
        if std::mem::take(&mut self.input.dismiss) && self.input.pointer_grab.is_some_and(|g| g.until_up.is_none()) {
            let old = (self.input.pointer, self.input.over);
            self.pointer_moved(None, 0, 0);
            self.input.pointer = (-1, -1);
            self.button(1, true);
            self.button(1, false);
            (self.input.pointer, self.input.over) = old;
        }
    }

    /// None if we don't keep track of it.
    pub fn is_button_down(&self, button: u8) -> Option<bool> {
        (button <= 5).then(|| self.input.buttons & 0x80 << button != 0)
    }

    // Keys.

    pub fn is_down(&self, code: u8) -> bool {
        self.input.down[code as usize / 8] >> (code % 8) & 1 != 0
    }

    fn set_down(&mut self, code: u8, down: bool) {
        let byte = &mut self.input.down[code as usize / 8];
        *byte = *byte & !(1 << (code % 8)) | (down as u8) << (code % 8);
    }

    pub fn deliver_key(&mut self, code: u8, pressed: bool) {
        let time = self.time();
        let state = self.input.state();
        let (kind, mask) = match pressed {
            true => (KEY_PRESS_EVENT, u32::from(EventMask::KEY_PRESS)),
            false => (KEY_RELEASE_EVENT, u32::from(EventMask::KEY_RELEASE)),
        };
        let focus = self.input.focus.0;
        let inside = self.input.inside;
        // Keys go to the window with the pointer, if that is in the one with
        // focus.
        let (source, last) = match focus {
            POINTER_ROOT => (inside, ROOT),
            f if self.up(inside).contains(&f) => (inside, f),
            f => (f, f),
        };
        if pressed && self.input.keyboard_grab.is_none() {
            if let Some(g) = self.find_waiting(true, source, code, state) {
                self.start_keyboard_grab(Grab { until_up: Some(code), ..g });
            }
        }
        if !self.windows.contains_key(&source) && self.input.keyboard_grab.is_none() {
            return;
        }
        let e = self.input_event(kind, code, source, source, time, state);
        match self.input.keyboard_grab {
            Some(g) => self.deliver_grabbed(g, e, mask, source, last),
            None => drop(self.deliver(e, mask, source, last, None)),
        }
        if !pressed && self.input.keyboard_grab.is_some_and(|g| g.until_up == Some(code)) {
            self.end_keyboard_grab();
        }
    }

    fn update_keymap(&mut self, code: u8, pressed: bool) {
        if self.input.keymap.update(code, pressed) {
            let request = Mapping::KEYBOARD;
            let e = MappingNotifyEvent {
                response_type: MAPPING_NOTIFY_EVENT,
                sequence: 0,
                request,
                first_keycode: 8,
                count: 248,
            };
            // Others see that the layout is another one.
            let old = self.clients.iter().filter(|(_, c)| !c.keyboard.on);
            old.map(|(c, _)| *c).collect::<Vec<_>>().into_iter().for_each(|c| self.event(c, e));
        }
        self.tell_state();
    }

    /// A key by its code from the compositor.
    pub fn key(&mut self, code: u32, pressed: bool) {
        let Ok(code @ 8..) = u8::try_from(code.saturating_add(8)) else { return };
        if pressed == self.is_down(code) {
            return;
        }
        self.set_down(code, pressed);
        // Events have the modifiers from before.
        self.raw_input(if pressed { KEY_PRESS_EVENT } else { KEY_RELEASE_EVENT }, code as u32, Motion::default());
        self.deliver_key(code, pressed);
        self.update_keymap(code, pressed);
        if pressed {
            self.input.held = self.input.keymap.repeats(code).then(|| (code, Instant::now() + REPEAT_DELAY));
        } else {
            self.input.held.take_if(|h| h.0 == code);
        }
    }

    pub fn set_locks(&mut self, on: u32) {
        self.input.keymap.set_locks(on);
        self.tell_state();
    }

    pub fn key_held(&mut self, code: u32) {
        if let Ok(code @ 8..) = u8::try_from(code.saturating_add(8)) {
            self.set_down(code, true);
            self.update_keymap(code, true);
        }
    }

    pub fn repeat_key(&mut self) {
        let now = Instant::now();
        if let Some((code, at)) = self.input.held.filter(|h| h.1 <= now) {
            self.input.held = Some((code, now.max(at) + REPEAT_EVERY));
            self.input.repeating = true;
            self.deliver_key(code, false);
            self.deliver_key(code, true);
            self.input.repeating = false;
        }
    }

    // Focus.

    fn cross_focus(&mut self, from: u32, to: u32, mode: NotifyMode) {
        for (window, way, detail, _) in self.crossing(from, to) {
            let response_type = if way == Way::Enter { FOCUS_IN_EVENT } else { FOCUS_OUT_EVENT };
            let mut e = self.input_event(response_type, 0, window, window, self.time(), 0);
            e.child = 0;
            for c in self.listeners(window, response_type) {
                self.send_crossing(c, &e, mode, detail, true);
            }
            let e = FocusInEvent { response_type, detail, sequence: 0, event: window, mode };
            self.tell(window, EventMask::FOCUS_CHANGE, e);
        }
    }

    pub fn set_focus(&mut self, window: u32, revert: InputFocus) {
        let old = std::mem::replace(&mut self.input.focus, Focus(window, revert)).0;
        let mode = if self.input.keyboard_grab.is_some() { NotifyMode::WHILE_GRABBED } else { NotifyMode::NORMAL };
        self.cross_focus(old, window, mode);
    }

    /// The compositor gave the keyboard to a top, or took it.
    pub fn focus_top(&mut self, top: u32, focused: bool) {
        if focused {
            self.input.active = Some(top);
            let c = Self::owner(top);
            self.selections.used = (c, self.clients.get(&c).and_then(|c| c.program.clone()));
            self.mark(top);
            self.tell_state();
            self.raise(top);
            let (takes, asks) = self.focus_hints(top);
            if takes {
                self.set_focus(top, InputFocus::PARENT);
            }
            if asks {
                let time = self.time();
                self.send_protocol(top, "WM_TAKE_FOCUS", time);
            }
        } else if self.input.active == Some(top) {
            self.input.active = None;
            self.mark(top);
            self.input.held = None;
            // Nobody will tell us when they go up.
            for code in 8..=255 {
                if self.is_down(code) {
                    self.set_down(code, false);
                    self.deliver_key(code, false);
                }
            }
            self.input.keymap.release();
            self.tell_state();
            self.input.dismiss = true;
            self.set_focus(0, InputFocus::NONE);
        }
        self.show_active();
    }

    /// Whether an app's window has the keyboard now.
    pub fn has_keyboard(&self, c: u32) -> bool {
        self.input.active.is_some_and(|t| self.same_app(c, Self::owner(t)))
    }

    pub fn set_input_focus(&mut self, c: u32, r: SetInputFocusRequest) -> Res {
        if r.focus > POINTER_ROOT {
            self.window(r.focus)?;
            if !self.is_visible(r.focus) {
                return Err(Fail(BAD_MATCH, r.focus));
            }
        }
        // Only between windows of the app that the user is using.
        if self.has_keyboard(c) && (r.focus <= POINTER_ROOT || self.may_watch(c, r.focus)) && r.focus != ROOT {
            self.set_focus(r.focus, r.revert_to);
        }
        Ok(())
    }

    /// A window can't be seen any more.
    pub fn window_hidden(&mut self, id: u32) {
        for grab in [self.input.pointer_grab, self.input.keyboard_grab].into_iter().flatten() {
            if grab.window == id || !self.is_visible(grab.window) {
                self.drop_grabs_if(|g| g.window == grab.window);
            }
        }
        let focus = self.input.focus.0;
        if focus > POINTER_ROOT && focus != ROOT && !self.is_visible(focus) {
            let visible = |w: &u32| *w != ROOT && self.is_visible(*w);
            let parent = self.up(focus).into_iter().find(visible).filter(|_| self.input.focus.1 == InputFocus::PARENT);
            let to = parent.or(self.input.active.filter(visible)).unwrap_or(0);
            self.set_focus(to, InputFocus::PARENT);
        }
    }

    /// Forget a window that is no more.
    pub fn window_gone(&mut self, id: u32) {
        let i = &mut self.input;
        i.button_grabs.retain(|g| g.grab.window != id);
        i.key_grabs.retain(|g| g.grab.window != id);
        i.over.take_if(|w| *w == id);
        i.active.take_if(|w| *w == id);
        if i.inside == id {
            i.inside = ROOT;
        }
        if i.focus.0 == id {
            i.focus = Focus(0, InputFocus::NONE);
        }
        self.drop_grabs_if(|g| g.window == id);
    }

    // Grabs.

    fn start_pointer_grab(&mut self, g: Grab) {
        let from = self.input.pointer_grab.filter(|g| !g.implicit).map_or(self.input.inside, |g| g.window);
        self.input.pointer_grab = None;
        self.cross_pointer(from, g.window, NotifyMode::GRAB);
        self.input.pointer_grab = Some(g);
        // It may have been freed since.
        self.input.grab_cursor = self.cursor(g.cursor).ok();
    }

    fn end_pointer_grab(&mut self) {
        self.input.grab_cursor = None;
        if let Some(g) = self.input.pointer_grab.take().filter(|g| !g.implicit) {
            self.cross_pointer(g.window, self.input.inside, NotifyMode::UNGRAB);
        }
    }

    fn start_keyboard_grab(&mut self, g: Grab) {
        let from = self.input.keyboard_grab.take().map_or(self.input.focus.0, |g| g.window);
        self.cross_focus(from, g.window, NotifyMode::GRAB);
        self.input.keyboard_grab = Some(g);
    }

    fn end_keyboard_grab(&mut self) {
        if let Some(g) = self.input.keyboard_grab.take() {
            self.cross_focus(g.window, self.input.focus.0, NotifyMode::UNGRAB);
        }
    }

    fn drop_grabs_if(&mut self, which: impl Fn(&Grab) -> bool) {
        if self.input.pointer_grab.as_ref().is_some_and(&which) {
            self.end_pointer_grab();
        }
        if self.input.keyboard_grab.as_ref().is_some_and(&which) {
            self.end_keyboard_grab();
        }
    }

    /// An app is gone.
    pub fn drop_grabs(&mut self, c: u32) {
        self.drop_grabs_if(|g| g.client == c);
        self.input.button_grabs.retain(|g| g.grab.client != c);
        self.input.key_grabs.retain(|g| g.grab.client != c);
        self.hotkeys.changed = true;
    }

    /// Whether an app may take all input now. It has to be one the user is
    /// doing something with.
    pub fn is_used(&self, c: u32) -> bool {
        self.has_keyboard(c) || self.input.over.is_some_and(|t| self.same_app(c, Self::owner(t)))
    }

    /// Grab the keyboard or the pointer now.
    pub fn start_grab(&mut self, keys: bool, grab: Grab) -> GrabStatus {
        let status = self.may_grab(
            grab.client,
            grab.window,
            if keys { self.input.keyboard_grab } else { self.input.pointer_grab },
        );
        match keys {
            _ if status != GrabStatus::SUCCESS => {}
            true => self.start_keyboard_grab(grab),
            false => self.start_pointer_grab(grab),
        }
        status
    }

    /// Grab them once this key or button goes down.
    pub fn wait_for_grab(&mut self, keys: bool, grab: Grab, detail: u8, modifiers: u16) -> Res {
        self.add_waiting(keys, Waiting { grab, detail, modifiers })
    }

    fn may_grab(&self, c: u32, window: u32, other: Option<Grab>) -> GrabStatus {
        let over = self.input.over.is_some_and(|t| self.same_app(c, Self::owner(t)));
        if other.is_some_and(|g| g.client != c) || !self.has_keyboard(c) && !over {
            GrabStatus::ALREADY_GRABBED
        } else if window != ROOT && !self.is_visible(window) {
            GrabStatus::NOT_VIEWABLE
        } else {
            GrabStatus::SUCCESS
        }
    }

    pub fn grab_pointer(&mut self, c: u32, r: GrabPointerRequest) -> Res {
        self.window(r.grab_window)?;
        let mut status = self.may_grab(c, r.grab_window, self.input.pointer_grab);
        if r.confine_to != 0 {
            self.window(r.confine_to)?;
            if status == GrabStatus::SUCCESS && !self.is_visible(r.confine_to) {
                status = GrabStatus::NOT_VIEWABLE;
            }
        }
        if status == GrabStatus::SUCCESS {
            let (mask, owner_events) = (r.event_mask.into(), r.owner_events);
            let grab = Grab {
                client: c,
                window: r.grab_window,
                owner_events,
                mask,
                until_up: None,
                implicit: false,
                xi: false,
                cursor: r.cursor,
                confine: r.confine_to,
            };
            self.start_pointer_grab(grab);
        }
        self.reply(c, GrabPointerReply { status, sequence: 0, length: 0 });
        Ok(())
    }

    pub fn ungrab_pointer(&mut self, c: u32) {
        if self.input.pointer_grab.is_some_and(|g| g.client == c) {
            self.end_pointer_grab();
            self.end_cancelled();
        }
    }

    pub fn change_pointer_grab(&mut self, c: u32, mask: u32, cursor: u32) -> Res {
        let cursor = if cursor == 0 { None } else { Some(self.cursor(cursor)?) };
        if let Some(g) = self.input.pointer_grab.as_mut().filter(|g| g.client == c && !g.implicit && !g.xi) {
            g.mask = mask;
            self.input.grab_cursor = cursor;
        }
        Ok(())
    }

    pub fn grab_keyboard(&mut self, c: u32, r: GrabKeyboardRequest) -> Res {
        self.window(r.grab_window)?;
        let status = self.may_grab(c, r.grab_window, self.input.keyboard_grab);
        if status == GrabStatus::SUCCESS {
            let grab = Grab {
                client: c,
                window: r.grab_window,
                owner_events: r.owner_events,
                mask: 3,
                until_up: None,
                implicit: false,
                xi: false,
                cursor: 0,
                confine: 0,
            };
            self.start_keyboard_grab(grab);
        }
        self.reply(c, GrabKeyboardReply { status, sequence: 0, length: 0 });
        Ok(())
    }

    pub fn ungrab_keyboard(&mut self, c: u32) {
        if self.input.keyboard_grab.is_some_and(|g| g.client == c) {
            self.end_keyboard_grab();
        }
    }

    /// A grab that waits for this key or button, the outermost window first.
    fn find_waiting(&self, keys: bool, source: u32, detail: u8, state: u16) -> Option<Grab> {
        let all = if keys { &self.input.key_grabs } else { &self.input.button_grabs };
        let fits = |w: &&Waiting, id: u32| {
            w.grab.window == id
                && (w.detail == 0 || w.detail == detail)
                && (w.modifiers & 0x8000 != 0 || w.modifiers == state & 0xff)
                && self.may_watch(w.grab.client, source)
        };
        self.up(source).into_iter().rev().find_map(|id| all.iter().find(|w| fits(w, id))).map(|w| w.grab)
    }

    fn add_waiting(&mut self, keys: bool, new: Waiting) -> Res {
        let all = if keys { &mut self.input.key_grabs } else { &mut self.input.button_grabs };
        let same = |w: &Waiting| (w.grab.window, w.detail, w.modifiers) == (new.grab.window, new.detail, new.modifiers);
        if all.iter().any(|w| same(w) && w.grab.client != new.grab.client) {
            return Err(Fail(BAD_ACCESS, new.grab.window));
        }
        all.retain(|w| !same(w));
        if all.iter().filter(|w| w.grab.client == new.grab.client).count() >= MAX_GRABS {
            return Err(Fail(BAD_ALLOC, 0));
        }
        all.push(new);
        self.hotkeys.changed |= keys;
        Ok(())
    }

    pub fn grab_button(&mut self, client: u32, r: GrabButtonRequest) -> Res {
        self.window(r.grab_window)?;
        if r.confine_to != 0 {
            self.window(r.confine_to)?;
        }
        let (mask, owner_events) = (r.event_mask.into(), r.owner_events);
        let grab = Grab {
            client,
            window: r.grab_window,
            owner_events,
            mask,
            until_up: None,
            implicit: false,
            xi: false,
            cursor: r.cursor,
            confine: r.confine_to,
        };
        self.add_waiting(false, Waiting { grab, detail: r.button.into(), modifiers: r.modifiers.into() })
    }

    /// Keys that an app grabs wherever the user is: the app, and the key with its modifiers.
    pub fn global_grabs(&self) -> impl Iterator<Item = (u32, (u8, u16))> + '_ {
        self.input.key_grabs.iter().filter(|w| w.grab.window == ROOT).map(|w| (w.grab.client, (w.detail, w.modifiers)))
    }

    pub fn global_grab(&self, client: u32, detail: u8, modifiers: u16) -> Option<Grab> {
        let is =
            |w: &&Waiting| (w.grab.client, w.grab.window, w.detail, w.modifiers) == (client, ROOT, detail, modifiers);
        self.input.key_grabs.iter().find(is).map(|w| w.grab)
    }

    pub fn grab_key(&mut self, client: u32, r: GrabKeyRequest) -> Res {
        self.window(r.grab_window)?;
        let owner_events = r.owner_events;
        let grab = Grab {
            client,
            window: r.grab_window,
            owner_events,
            mask: 3,
            until_up: None,
            implicit: false,
            xi: false,
            cursor: 0,
            confine: 0,
        };
        self.add_waiting(true, Waiting { grab, detail: r.key, modifiers: r.modifiers.into() })
    }

    pub fn remove_waiting(&mut self, keys: bool, c: u32, window: u32, detail: u8, modifiers: u16) -> Res {
        self.window(window)?;
        let all = if keys { &mut self.input.key_grabs } else { &mut self.input.button_grabs };
        all.retain(|w| {
            (w.grab.client, w.grab.window) != (c, window)
                || detail != 0 && w.detail != detail
                || modifiers & 0x8000 == 0 && w.modifiers != modifiers
        });
        self.hotkeys.changed |= keys;
        Ok(())
    }

    pub fn ungrab_button(&mut self, c: u32, r: UngrabButtonRequest) -> Res {
        self.remove_waiting(false, c, r.grab_window, r.button.into(), r.modifiers.into())
    }

    pub fn ungrab_key(&mut self, c: u32, r: UngrabKeyRequest) -> Res {
        self.remove_waiting(true, c, r.grab_window, r.key, r.modifiers.into())
    }

    // Questions.

    pub fn query_pointer(&mut self, c: u32, id: u32) -> Res {
        self.window(id)?;
        // What is held is only for the app that the user is using.
        let state = if self.is_used(c) { self.input.state() | (self.group(c) as u16) << 13 } else { 0 };
        let e = self.input_event(0, 0, id, self.input.inside, 0, state);
        let r = QueryPointerReply {
            same_screen: true,
            sequence: 0,
            length: 0,
            root: ROOT,
            child: e.child,
            root_x: e.root_x,
            root_y: e.root_y,
            win_x: e.event_x,
            win_y: e.event_y,
            mask: e.state,
        };
        self.reply(c, r);
        Ok(())
    }

    pub fn translate(&mut self, c: u32, r: TranslateCoordinatesRequest) -> Res {
        self.window(r.src_window)?;
        self.window(r.dst_window)?;
        let (from, to) = (self.screen_origin(r.src_window), self.screen_origin(r.dst_window));
        let (x, y) = (from.0 - to.0 + r.src_x as i32, from.1 - to.1 + r.src_y as i32);
        let on = |w: &&u32| {
            let w = &self.windows[*w];
            w.mapped && w.outer().contains(x, y)
        };
        let child = self.windows[&r.dst_window].children.iter().rev().find(on).copied().unwrap_or(0);
        let (dst_x, dst_y) = (x as i16, y as i16);
        self.reply(c, TranslateCoordinatesReply { same_screen: true, sequence: 0, length: 0, child, dst_x, dst_y });
        Ok(())
    }

    /// Keys that are down, for apps whose business that is.
    pub fn keys_for(&self, c: u32) -> [u8; 32] {
        if self.has_keyboard(c) {
            self.input.down
        } else {
            [0; 32]
        }
    }

    /// What is on these keys: how many symbols for each, and all of them.
    pub fn symbols(&self, c: u32, first: u8, count: u8) -> Res<(u8, Vec<u32>)> {
        if first < 8 || first as u32 + count as u32 > 256 {
            return Err(Fail(BAD_VALUE, first as u32));
        }
        let codes = (0..count).map(|i| first + i);
        let keymap = &self.input.keymap;
        Ok(match self.clients[&c].keyboard.on {
            true => (8, codes.flat_map(|c| keymap.both_layouts(c)).collect()),
            false => (4, codes.flat_map(|c| keymap.symbols(c)).collect()),
        })
    }

    pub fn keyboard_mapping(&mut self, c: u32, r: GetKeyboardMappingRequest) -> Res {
        let (keysyms_per_keycode, keysyms) = self.symbols(c, r.first_keycode, r.count)?;
        self.reply(c, GetKeyboardMappingReply { keysyms_per_keycode, sequence: 0, keysyms });
        Ok(())
    }

    pub fn send_event(&mut self, c: u32, r: SendEventRequest) -> Res {
        let inside = self.input.inside;
        let focus = self.input.focus.0;
        let to = match r.destination {
            0 => inside,
            1 if self.up(inside).contains(&focus) || focus <= POINTER_ROOT => inside,
            1 => focus,
            w => w,
        };
        self.window(to)?;
        let mut event = *r.event;
        event[0] |= 0x80;
        if to == BRIDGE {
            self.bridge_event(c, &event);
            return Ok(());
        }
        let kind = event[0] & 0x7f;
        let mask = u32::from(r.event_mask);
        let redirect = u32::from(EventMask::SUBSTRUCTURE_REDIRECT);
        if to == ROOT && mask & redirect != 0 {
            if kind == CLIENT_MESSAGE_EVENT {
                self.asked(c, ClientMessageEvent::from_bytes(&event));
            }
            return Ok(());
        }
        // An app can't type into another one.
        if (KEY_PRESS_EVENT..=MOTION_NOTIFY_EVENT).contains(&kind) && !self.may_watch(c, to) {
            return Ok(());
        }
        if mask == 0 {
            self.event(Self::owner(to), event);
            return Ok(());
        }
        let last = if r.propagate { ROOT } else { to };
        for w in self.passes(to, last) {
            if self.windows[&w].everyone() & mask != 0 {
                self.tell(w, mask.into(), event);
                break;
            }
        }
        Ok(())
    }
}

trait FromBytes {
    fn from_bytes(b: &[u8; 32]) -> Self;
}

impl FromBytes for ClientMessageEvent {
    fn from_bytes(b: &[u8; 32]) -> Self {
        let number = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        let data = ClientMessageData::from([12, 16, 20, 24, 28].map(number));
        ClientMessageEvent { response_type: b[0], format: b[1], sequence: 0, window: number(4), type_: number(8), data }
    }
}
