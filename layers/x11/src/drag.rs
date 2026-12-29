// SPDX-License-Identifier: MIT
//! Drag and drop between X11 apps and the rest of the desktop.
//!
//! X11 has no part in it: the app where a drag begins follows the pointer, looks
//! which window it is over and talks to that (this is called XDND). That goes on
//! as it is between two apps here. When the pointer is over a window of another
//! layer, a window of ours takes its place and passes everything on. And when
//! something of another layer comes here, that window plays the source.
use crate::server::*;
use bw_abi::keep;
use bw_native::Kind;
use bwwm::{COPY, MOVE_HERE};
use x11rb_protocol::protocol::xproto::*;

const VERSION: u32 = 5;
const ESCAPE: u8 = 9;

#[derive(Default)]
pub struct Drag {
    out: Option<Out>,
    over: Option<Over>,
    /// The offer behind what comes from elsewhere, or that we made ourselves.
    offer: u32,
    /// Buttons are only down as far as the app knows.
    loose: bool,
}

keep!(struct Drag { out, over, offer, loose });

/// An app here is where the drag began.
struct Out {
    client: u32,
    window: u32,
    /// Offered to the compositor, which tells us where the pointer is now.
    offered: bool,
    /// It talks to our window at the moment.
    entered: bool,
    /// What the window of the other layer would do.
    action: u32,
    /// The app has let go over our window and wants to hear how it went.
    dropped: bool,
    done: Option<u32>,
}

keep!(struct Out { client, window, offered, entered, action, dropped, done });

/// The app here that something is dragged over.
struct Over {
    window: u32,
    version: u32,
    /// It has to answer before it hears of the next position.
    waiting: bool,
    again: Option<(i32, i32)>,
    action: u32,
}

keep!(struct Over { window, version, waiting, again, action });

impl Server {
    fn drag_event(&mut self, to: u32, name: &str, data: [u32; 5]) {
        let e = ClientMessageEvent {
            response_type: CLIENT_MESSAGE_EVENT | 0x80,
            format: 32,
            sequence: 0,
            window: to,
            type_: self.atom(name),
            data: ClientMessageData::from(data),
        };
        self.event(Self::owner(to), e);
    }

    fn action_name(&mut self, action: u32) -> u32 {
        match action {
            0 => 0,
            MOVE_HERE => self.atom("XdndActionMove"),
            _ => self.atom("XdndActionCopy"),
        }
    }

    fn action_number(&self, name: u32) -> u32 {
        match self.atom_name(name) {
            b"XdndActionMove" => MOVE_HERE,
            _ => COPY,
        }
    }

    pub fn forget_drag(&mut self, c: u32) {
        if self.drag.out.as_ref().is_some_and(|o| o.client == c) {
            self.drag.out = None;
            self.cover(false);
            // The selection takes the offer along.
        }
        if self.drag.over.as_ref().is_some_and(|o| Self::owner(o.window) == c) {
            self.drag.over = None;
        }
    }

    // Drags that begin here.

    /// Whether a window is the picture of what is being dragged. It is right
    /// under the pointer, and apps count on being the ones who look what is
    /// below.
    pub fn is_carried(&mut self, id: u32) -> bool {
        let kind = self.atom("_NET_WM_WINDOW_TYPE_DND");
        let says = self.numbers(id, "_NET_WM_WINDOW_TYPE").is_some_and(|k| k.contains(&kind));
        let source = self.drag.out.as_ref().is_some_and(|o| o.client == Self::owner(id));
        self.windows[&id].free && (says || source)
    }

    fn mark_popups(&mut self, client: u32) {
        for w in self.windows[&ROOT].children.clone() {
            if Self::owner(w) == client && self.windows[&w].free {
                self.mark(w);
            }
        }
    }

    /// Whether the compositor has the pointer because of a drag from here.
    pub fn is_dragging(&self) -> bool {
        self.drag.out.as_ref().is_some_and(|o| o.offered)
    }

    /// Put our window over the whole screen, or take it away.
    fn cover(&mut self, on: bool) {
        if self.windows[&BRIDGE].mapped == on {
            return;
        }
        let (w, h) = (self.screen.0 as i32, self.screen.1 as i32);
        let window = self.windows.get_mut(&BRIDGE).unwrap();
        (window.mapped, window.w, window.h) = (on, w, h);
        let (response_type, sequence, event, window) = (MAP_NOTIFY_EVENT, 0, ROOT, BRIDGE);
        if on {
            let root = self.windows.get_mut(&ROOT).unwrap();
            root.children.retain(|c| *c != BRIDGE);
            root.children.push(BRIDGE);
            self.tell_configured(BRIDGE);
            let e = MapNotifyEvent { response_type, sequence, event, window, override_redirect: true };
            self.tell(ROOT, EventMask::SUBSTRUCTURE_NOTIFY, e);
        } else {
            let (response_type, from_configure) = (UNMAP_NOTIFY_EVENT, false);
            let e = UnmapNotifyEvent { response_type, sequence, event, window, from_configure };
            self.tell(ROOT, EventMask::SUBSTRUCTURE_NOTIFY, e);
        }
        self.pointer_maybe_moved();
    }

    /// An app has taken the selection for drags. Have it come to our window
    /// first, so that it says what it has.
    pub fn drag_begins(&mut self, client: u32, window: u32) {
        let inside = self.top_of(self.input.inside).unwrap_or(0);
        if self.input.buttons & 0x1f00 == 0 || !self.same_app(client, Self::owner(inside)) {
            return;
        }
        let out = Out { client, window, offered: false, entered: false, action: 0, dropped: false, done: None };
        self.drag.out = Some(out);
        self.mark_popups(client);
        self.cover(true);
    }

    /// All buttons are up, though the drag never came to the compositor.
    pub fn drag_over_early(&mut self) {
        if self.input.buttons & 0x1f00 == 0 && self.drag.out.as_ref().is_some_and(|o| !o.offered && !o.entered) {
            self.drag.out = None;
            self.cover(false);
        }
    }

    pub fn dragging(&mut self, source: u32, x: i32, y: i32, own: bool) {
        if !self.is_given(Kind::Dragged, source) || !self.is_dragging() {
            return;
        }
        self.cover(!own);
        self.pointer_moved(Some(self.input.over.unwrap_or(BRIDGE)), x, y);
        if own {
            // The two apps settle it between them.
            let r = self.display.accept(self.drag.offer, COPY);
            self.sent(r);
        }
    }

    pub fn drag_accepted(&mut self, source: u32, action: u32) {
        if !self.is_given(Kind::Dragged, source) {
            return;
        }
        if let Some(o) = &mut self.drag.out {
            o.action = action;
            self.send_status();
        }
    }

    fn send_status(&mut self) {
        if let Some((window, action)) = self.drag.out.as_ref().filter(|o| o.entered).map(|o| (o.window, o.action)) {
            let name = self.action_name(action);
            // Bit 1: wants to hear of all movement.
            self.drag_event(window, "XdndStatus", [BRIDGE, (action != 0) as u32 | 2, 0, 0, name]);
        }
    }

    /// Tell the app that the buttons are up.
    fn let_go(&mut self) {
        for b in 1..=5 {
            if self.input.buttons >> (7 + b) & 1 != 0 {
                self.button(b, false);
            }
        }
    }

    pub fn drag_dropped(&mut self, source: u32) {
        if self.is_given(Kind::Dragged, source) && self.is_dragging() {
            self.drag.out.as_mut().unwrap().offered = false;
            self.let_go();
            self.cover(false);
            self.pointer_moved(None, 0, 0);
        }
    }

    pub fn drag_cancelled(&mut self) {
        if let Some(o) = self.drag.out.as_mut().filter(|o| o.offered) {
            (o.offered, o.action) = (false, 0);
            let client = o.client;
            if self.windows[&BRIDGE].mapped || !self.has_keyboard(client) {
                // Nobody accepts anything on our window.
                self.send_status();
                self.let_go();
                self.cover(false);
                self.pointer_moved(None, 0, 0);
            } else {
                // Its last answer was from a window that it could drop on, so
                // it has to know that the user has changed their mind. GTK
                // crashes if the button goes up before it is done with that.
                self.drag.loose = true;
                self.deliver_key(ESCAPE, true);
                self.deliver_key(ESCAPE, false);
            }
        }
        self.finish_out(0);
    }

    /// The buttons of a drag that was cancelled can go up now: the app is done
    /// with it, or something new happens.
    pub fn end_cancelled(&mut self) {
        if std::mem::take(&mut self.drag.loose) {
            self.let_go();
            self.pointer_moved(None, 0, 0);
        }
    }

    pub fn drag_finished(&mut self, source: u32, action: u32) {
        if self.is_given(Kind::Dragged, source) {
            self.finish_out(action);
        }
    }

    /// The other layer is done. The app hears of it once it has let go, too.
    fn finish_out(&mut self, action: u32) {
        let Some(o) = &mut self.drag.out else { return };
        o.done = Some(action);
        if o.dropped {
            let window = o.window;
            self.drag.out = None;
            let name = self.action_name(action);
            self.drag_event(window, "XdndFinished", [BRIDGE, (action != 0) as u32, name, 0, 0]);
        } else if !o.entered {
            self.drag.out = None;
        }
    }

    // Drags that come here.

    pub fn drag_offered(&mut self, offer: u32, source: u32) {
        self.drag.offer = offer;
        if source == 0 {
            self.drag.over = None;
        }
    }

    pub fn is_dragged_over(&self, c: u32) -> bool {
        self.drag.over.as_ref().is_some_and(|o| self.same_app(c, Self::owner(o.window)))
    }

    /// Something of another layer is over a top.
    pub fn drag_over(&mut self, top: u32, x: i32, y: i32) {
        if self.is_dragging() {
            return;
        }
        let Some((dx, dy)) = self.windows[&top].top.as_ref().map(|t| t.corner()) else { return };
        let w = &self.windows[&top];
        let at = (w.x + x - dx, w.y + y - dy);
        let inside = self.hit_in(top, (x - dx - w.border, y - dy - w.border));
        self.input.pointer = at;
        // The innermost window that knows about dragging.
        let mut found = None;
        for w in inside.map(|i| self.line(i)).unwrap_or_default() {
            if let Some(v) = self.numbers(w, "XdndAware").and_then(|v| v.first().copied()) {
                found = Some((w, v.min(VERSION)));
                break;
            }
        }
        if found.map(|f| f.0) != self.drag.over.as_ref().map(|o| o.window) {
            self.drag_left();
            let Some((window, version)) = found else { return };
            self.drag.over = Some(Over { window, version, waiting: false, again: None, action: 0 });
            let types = self.drag_types();
            let first = |i: usize| types.get(i).copied().unwrap_or(0);
            let head = version << 24 | (types.len() > 3) as u32;
            self.set_numbers(BRIDGE, "XdndTypeList", "ATOM", &types);
            self.drag_event(window, "XdndEnter", [BRIDGE, head, first(0), first(1), first(2)]);
        }
        self.send_position(at);
    }

    fn send_position(&mut self, at: (i32, i32)) {
        let Some(o) = &mut self.drag.over else { return };
        if o.waiting {
            o.again = Some(at);
            return;
        }
        o.waiting = true;
        let window = o.window;
        let (time, copy) = (self.time(), self.atom("XdndActionCopy"));
        let point = (at.0.clamp(0, 0xffff) as u32) << 16 | at.1.clamp(0, 0xffff) as u32;
        self.drag_event(window, "XdndPosition", [BRIDGE, 0, point, time, copy]);
    }

    pub fn drag_left(&mut self) {
        if let Some(o) = self.drag.over.take() {
            self.drag_event(o.window, "XdndLeave", [BRIDGE, 0, 0, 0, 0]);
            let r = self.display.accept(self.drag.offer, 0);
            self.sent(r);
        }
    }

    pub fn dropped_here(&mut self) {
        let time = self.time();
        match self.drag.over.as_ref().map(|o| o.window) {
            Some(window) => self.drag_event(window, "XdndDrop", [BRIDGE, 0, time, 0, 0]),
            // Between two apps here, or gone by now.
            None => {
                let r = self.display.finish(self.drag.offer, COPY);
                self.sent(r);
            }
        }
    }

    /// An app talks to our window as if it were another app's.
    pub fn drag_message(&mut self, c: u32, e: &[u8; 32]) {
        if e[0] & 0x7f != CLIENT_MESSAGE_EVENT || e[1] != 32 {
            return;
        }
        let number = |i: usize| u32::from_le_bytes(e[i..i + 4].try_into().unwrap());
        let d = [12, 16, 20, 24, 28].map(number);
        let name = self.atom_name(number(8)).to_vec();
        let is_out = self.drag.out.as_ref().is_some_and(|o| (o.client, o.window) == (c, d[0]));
        let is_over = self.drag.over.as_ref().is_some_and(|o| Self::owner(o.window) == c);
        match &name[..] {
            b"XdndEnter" if is_out => {
                let o = self.drag.out.as_mut().unwrap();
                o.entered = true;
                let first = !std::mem::replace(&mut o.offered, true);
                if first && !o.dropped && o.done.is_none() {
                    let list = if d[1] & 1 != 0 { self.numbers(d[0], "XdndTypeList") } else { None };
                    let types = list.unwrap_or_else(|| d[2..].iter().copied().filter(|t| *t != 0).collect());
                    self.give(Kind::Dragged, &types);
                } else if first {
                    self.drag.out.as_mut().unwrap().offered = false;
                }
            }
            b"XdndPosition" if is_out => self.send_status(),
            b"XdndLeave" if is_out => {
                let o = self.drag.out.as_mut().unwrap();
                o.entered = false;
                if o.done.is_some() {
                    self.drag.out = None;
                }
            }
            b"XdndDrop" if is_out => {
                let o = self.drag.out.as_mut().unwrap();
                o.dropped = true;
                if let Some(action) = o.done {
                    self.finish_out(action);
                }
            }
            b"XdndStatus" if is_over => {
                let action = if d[1] & 1 != 0 { self.action_number(d[4]) } else { 0 };
                let o = self.drag.over.as_mut().unwrap();
                (o.action, o.waiting) = (action, false);
                let again = o.again.take();
                let r = self.display.accept(self.drag.offer, action);
                self.sent(r);
                if let Some(at) = again {
                    self.send_position(at);
                }
            }
            b"XdndFinished" if is_over => {
                let o = self.drag.over.take().unwrap();
                let action = match o.version {
                    // Older ones don't say how it went.
                    ..5 => o.action,
                    _ if d[1] & 1 == 0 => 0,
                    _ => self.action_number(d[2]),
                };
                let r = self.display.finish(self.drag.offer, action);
                self.sent(r);
            }
            _ => {}
        }
    }
}
