// SPDX-License-Identifier: MIT
//! Windows and popups (xdg-shell), and how they become BlackWind windows.
use crate::decoration::Bar;
use crate::earlier::{object, objects, Globals};
use crate::gpu::Pixels;
use crate::icon::Picture;
use crate::positioner::Placement;
use crate::presentation::discard;
use crate::surface::{Rect, Role, Surface};
use crate::{output, App, Id, State};
use bw_abi::keep;
use bwbus::{map, Value};
use bwos::gpu::GraphicsMemory;
use bwos::SharedMemory;
use bwwm::changes::{catch_up, difference, write};
use bwwm::monitors::{Monitor, Place};
use bwwm::{
    Area, Popup, Record, FULLSCREEN, MAXIMIZED, MAX_BUFFERS, MAX_BUFFER_WORDS, MAX_WINDOWS, MINIMIZED, RESIZING, TILED,
};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::WpPresentationFeedback;
use wayland_protocols::xdg::shell::server::{
    xdg_popup::{self, XdgPopup},
    xdg_positioner::XdgPositioner,
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, State as Mark, WmCapabilities, XdgToplevel},
    xdg_wm_base::{self, XdgWmBase},
};
use wayland_protocols_misc::zwp_input_method_v2::server::zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2;
use wayland_server::backend::ClientId;
use wayland_server::protocol::wl_callback::WlCallback;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

/// Limits for one app, so that it can't use up what all of them share.
const APP_WINDOWS: usize = MAX_WINDOWS / 4;
const APP_BUFFER_WORDS: usize = MAX_BUFFER_WORDS / 4;

enum Kind {
    None,
    Toplevel {
        resource: XdgToplevel,
        title: String,
        app: String,
        /// The window that this is a dialog of.
        parent: Option<Id>,
        /// Maximized and full screen, as the app was last told or has asked.
        state: u32,
        /// The state to ask the compositor for, and whether it still has to
        /// answer. One at a time, or an app could flood the event queue.
        asked: bool,
        ask: bool,
        resizing: bool,
        tiled: bool,
        /// Last size asked for. Zero lets the app choose.
        size: (i32, i32),
    },
    Popup {
        resource: XdgPopup,
        parent: Id,
        placement: Placement,
        /// Relative to the parent's geometry.
        rect: Rect,
        /// Takes the keyboard, and closes when the user looks elsewhere.
        grab: bool,
    },
    /// A window of the input method. The text that it belongs to is on the parent.
    Method {
        parent: Option<Id>,
        rect: Rect,
        /// Where the text is on it, as it was told.
        text: Option<Rect>,
    },
}
keep!(
    enum Kind {
        None,
        Toplevel { resource with object, title, app, parent, state, asked, ask, resizing, tiled, size },
        Popup { resource with object, parent, placement, rect, grab },
        Method { parent, rect, text },
    }
);

impl Kind {
    /// What a popup is on, and where.
    fn is_on(&self) -> Option<(Id, Rect)> {
        match self {
            Kind::Popup { parent, rect, .. } => Some((*parent, *rect)),
            Kind::Method { parent, rect, .. } => Some(((*parent)?, *rect)),
            _ => None,
        }
    }
}

/// What makes a surface a window.
enum Handle {
    Shell(XdgSurface),
    Method(ZwpInputPopupSurfaceV2),
}

impl Handle {
    fn post_error(&self, error: xdg_surface::Error, why: &str) {
        match self {
            Handle::Shell(r) => r.post_error(error, why),
            Handle::Method(r) => r.post_error(error, why),
        }
    }
}

mod handle {
    use super::{object, Handle};
    use bw_abi::{In, Out, State};

    /// Earlier versions only had the first kind.
    pub fn write(handle: &Handle, out: &mut Out) -> State {
        match handle {
            Handle::Shell(r) => object::write(r, out),
            Handle::Method(r) => State::Map([("method".to_string(), object::write(r, out))].into()),
        }
    }
    pub fn read(state: &State, from: &mut In) -> Result<Handle, String> {
        match state.get("method") {
            Some(r) => object::read(r, from).map(Handle::Method),
            None => object::read(state, from).map(Handle::Shell),
        }
    }
}

/// A part of a window, with its position.
type Made = (Rc<Pixels>, i32, i32);

pub struct Window {
    resource: Handle,
    kind: Kind,
    /// The part that counts as the window, relative to the main surface.
    geometry: Option<Rect>,
    next_geometry: Option<Rect>,
    /// The app has been told a size, and has agreed to it.
    configured: bool,
    agreed: bool,
    /// The numbers of what it was told and may still agree to. None if a version before told it more than we know of.
    told: Option<Vec<u32>>,

    /// Its record. None while the window isn't shown.
    slot: Option<u32>,
    /// Drawn to in turns.
    buffers: [Option<(u32, SharedMemory)>; 2],
    front: usize,
    serial: u32,
    /// Counts what was drawn to the buffers, and what that was made of.
    content: u32,
    drawn: Vec<Made>,
    /// Where the buffer in front is different from the content before, and the
    /// other one from that in front. None if it has another size.
    fresh: Area,
    /// Parts of surfaces with new pixels, if that is all.
    painted: Vec<(Id, Rect)>,
    behind: Option<Area>,
    /// Whether an inlay was left out of that.
    inlaid: bool,
    /// What we last sent is on screen, so the other buffer is free.
    presented: bool,
    /// Something changed since, and whether that includes the picture.
    pub changed: bool,
    redraw: bool,
    /// Some of the picture is see-through.
    alpha: bool,
    waiting: Vec<WlCallback>,
    /// Asks when what we last sent is on screen.
    feedback: Vec<WpPresentationFeedback>,
    /// What the buffer covers, relative to the main surface.
    pub area: Rect,
    /// Where the geometry of a toplevel is on screen.
    pub at: (i32, i32),
    /// Where a test wants it
    placed: Option<bwwm::Place>,
    /// The monitors that it was told to be on, each as a bit.
    on: u32,
    /// The smallest and largest size. Zero is no limit.
    least: (i32, i32),
    most: (i32, i32),
    pub icon: Option<Arc<Picture>>,
    /// The compositor doesn't know that one yet.
    pub new_icon: bool,
    /// The title bar, if it is us who draw it.
    pub bar: Bar,
}
keep!(
    struct Window {
        resource with handle, kind, geometry, next_geometry, configured, agreed, slot, buffers, front, serial, content,
        drawn, fresh, painted, behind, inlaid, presented, changed, redraw, alpha, waiting with objects, area, at, on,
        least, most, icon = None, new_icon = false, feedback with objects = vec![],
        bar = Bar::default(), placed = None, told = None,
    }
);

const NOWHERE: Rect = Rect { x: 0, y: 0, w: 0, h: 0 };

impl Window {
    /// Its record, if the compositor has seen that.
    pub fn shown_slot(&self) -> Option<usize> {
        self.slot.filter(|_| self.serial > 0).map(|s| s as usize)
    }

    pub fn is_shown(&self) -> bool {
        self.slot.is_some()
    }

    /// What stays in place on screen while the window changes its shape
    pub fn corner(&self) -> (i32, i32) {
        self.geometry.map_or((self.area.x, self.area.y), |g| (g.x, g.y))
    }

    fn new(resource: Handle) -> Window {
        Window {
            resource,
            kind: Kind::None,
            geometry: None,
            next_geometry: None,
            configured: false,
            agreed: false,
            told: Some(vec![]),
            slot: None,
            buffers: [None, None],
            front: 0,
            serial: 0,
            content: 0,
            drawn: vec![],
            fresh: Area::default(),
            painted: vec![],
            placed: None,
            behind: None,
            inlaid: false,
            presented: true,
            changed: false,
            redraw: false,
            alpha: false,
            waiting: vec![],
            feedback: vec![],
            area: NOWHERE,
            at: (0, 0),
            on: 0,
            least: (0, 0),
            most: (0, 0),
            icon: None,
            new_icon: false,
            bar: Bar::default(),
        }
    }

    /// None for popups.
    pub fn title_and_state(&self) -> Option<(&str, u32)> {
        match &self.kind {
            Kind::Toplevel { title, state, .. } => Some((title, *state)),
            _ => None,
        }
    }

    pub fn is_configured(&self) -> bool {
        self.configured
    }

    fn words(&self) -> usize {
        self.buffers.iter().flatten().map(|(_, b)| b.words()).sum()
    }

    /// Whether to draw it now.
    fn is_due(&self) -> bool {
        self.slot.is_some() && self.changed && self.presented
    }
}

/// A rectangle within `area`, counted from its corner.
fn within(r: Rect, area: Rect) -> Area {
    Area { x: (r.x - area.x) as u32, y: (r.y - area.y) as u32, w: r.w as u32, h: r.h as u32 }
}

impl State {
    /// The number of the app.
    fn owner(&self, id: Id) -> Option<u32> {
        App::of(&self.surfaces.get(&id)?.resource)
    }

    /// Something about a window's surfaces was committed.
    pub fn window_changed(&mut self, id: Id, redraw: bool) {
        let shown = self.surfaces.get(&id).is_some_and(|s| s.content.is_some());
        let Some(w) = self.windows.get_mut(&id) else { return };
        let geometry = w.next_geometry.take();
        let redraw = redraw || geometry.is_some() && geometry != w.geometry;
        w.geometry = geometry.or(w.geometry);
        let redraw = w.bar.commit() || redraw;
        if !shown {
            if w.slot.is_some() {
                // Hidden. Showing it again starts from the beginning.
                let always = matches!(w.kind, Kind::Method { .. });
                (w.configured, w.agreed) = (always, always);
                self.hide(id);
            } else if !w.configured && !matches!(w.kind, Kind::None) {
                w.configured = true;
                self.send_configure(id);
            }
            if let Some(s) = self.surfaces.get_mut(&id) {
                self.later.append(&mut s.frames);
                discard(&mut s.feedback);
            }
            return;
        }
        if matches!(w.kind, Kind::None) {
            return w.resource.post_error(xdg_surface::Error::NotConstructed, "surface has no role yet");
        }
        if !w.agreed {
            return w.resource.post_error(xdg_surface::Error::UnconfiguredBuffer, "drew before the first configure");
        }
        w.changed = true;
        w.redraw |= redraw;
        if w.slot.is_none() {
            self.show(id);
        }
        if redraw {
            self.point_again(id);
        }
    }

    /// A part of a surface has new pixels, and nothing else is different.
    pub fn window_painted(&mut self, id: Id, surface: Id, part: Rect) {
        let Some(w) = self.windows.get_mut(&id) else { return };
        match w.painted.iter_mut().find(|(s, _)| *s == surface) {
            Some((_, p)) => *p = p.union(&part),
            None => w.painted.push((surface, part)),
        }
    }

    /// Give a window a record. It appears once drawn.
    fn show(&mut self, id: Id) {
        if let Kind::Popup { parent, resource, .. } = &self.windows[&id].kind {
            if self.windows.get(parent).is_none_or(|p| p.slot.is_none()) {
                let resource = resource.clone();
                self.windows.get_mut(&id).unwrap().changed = false;
                return resource.popup_done();
            }
        }
        if let Kind::Method { parent, .. } = &self.windows[&id].kind {
            if parent.and_then(|p| self.windows.get(&p)?.slot).is_none() {
                // Until there is some text again.
                self.windows.get_mut(&id).unwrap().changed = false;
                return;
            }
        }
        let owner = self.owner(id);
        let theirs = self.windows.iter().filter(|(i, w)| w.slot.is_some() && self.owner(**i) == owner).count();
        // Counts closed ones too, until the compositor is done with them.
        let slots = self.slots.values().filter(|(o, _)| *o == owner).count();
        let slot = (0..MAX_WINDOWS as u32).find(|s| !self.slots.contains_key(s));
        let w = self.windows.get_mut(&id).unwrap();
        if theirs >= APP_WINDOWS {
            return w.resource.post_error(xdg_surface::Error::NotConstructed, "too many windows");
        }
        // If there is none now, `draw_waiting` tries again.
        let Some(slot) = slot.filter(|_| slots < APP_WINDOWS) else { return };
        w.slot = Some(slot);
        w.redraw = true;
        self.slots.insert(slot, (owner, Some(id)));
        let surface = &self.surfaces[&id].resource;
        output::tell(&self.outputs, surface, 0, self.monitors_of(id));
        self.windows.get_mut(&id).unwrap().on = self.monitors_of(id);
    }

    /// Where a window is, without its shadow.
    fn place_of(&self, id: Id) -> Place {
        let (x, y) = self.origin(id);
        let size = self.windows.get(&id).map(|w| w.geometry.unwrap_or(w.area));
        size.map_or((x, y, 0, 0), |s| (x, y, s.w, s.h))
    }

    /// The monitors that show some of it, each as a bit. The nearest one if none does.
    fn monitors_of(&self, id: Id) -> u32 {
        let (x, y, w, h) = self.place_of(id);
        let shows = |m: &Monitor| {
            let (mx, my, mw, mh) = m.place();
            x < mx + mw && y < my + mh && x.saturating_add(w) > mx && y.saturating_add(h) > my
        };
        let bits = self.monitors.all().iter().enumerate().map(|(i, m)| (shows(m) as u32) << i).sum();
        if bits == 0 {
            1 << self.monitors.of((x, y, w, h))
        } else {
            bits
        }
    }

    /// Tell windows that are on other monitors now.
    pub fn look_where(&mut self) {
        let shown: Vec<(Id, u32)> =
            self.windows.iter().filter(|w| w.1.slot.is_some()).map(|w| (*w.0, w.1.on)).collect();
        for (id, was) in shown {
            let is = self.monitors_of(id);
            if is != was {
                output::tell(&self.outputs, &self.surfaces[&id].resource, was, is);
                self.windows.get_mut(&id).unwrap().on = is;
            }
        }
    }

    /// The monitor that has most of a window.
    fn on(&self, id: Id) -> &Monitor {
        &self.monitors.all()[self.monitors.of(self.place_of(id))]
    }

    fn monitor_of(&self, id: Id) -> Rect {
        let (x, y, w, h) = self.on(id).place();
        Rect { x, y, w, h }
    }

    /// Take a window off the screen, along with popups on it.
    fn hide(&mut self, id: Id) {
        let Some(w) = self.windows.get_mut(&id) else { return };
        let Some(slot) = w.slot.take() else { return };
        self.later.append(&mut w.waiting);
        discard(&mut w.feedback);
        (w.presented, w.changed, w.serial) = (true, false, 0);
        w.new_icon = w.icon.is_some();
        self.buffer_words -= w.words();
        let old: Vec<u32> = w.buffers.iter_mut().filter_map(Option::take).map(|(n, _)| n).collect();
        if let Some((_, shows)) = self.slots.get_mut(&slot) {
            *shows = None;
        }
        self.slot_gone(slot);
        self.slot_sleeps(slot);
        self.slot_without_keys(slot);
        let r = self.compositor.remove(slot as usize);
        self.sent(r);
        for n in old {
            let r = self.compositor.detach(n);
            self.sent(r);
        }
        let on = self.windows.get_mut(&id).map_or(0, |w| std::mem::take(&mut w.on));
        if let Some(s) = self.surfaces.get(&id) {
            output::tell(&self.outputs, &s.resource, on, 0);
        }
        self.dismiss_popups(id);
        self.pointer_without(id);
        self.seat.on_bar.take_if(|b| b.0 == id);
        if self.has_focus(id) {
            self.set_focus(id, false);
        }
        self.update_keyboard();
    }

    fn popups_on(&self, id: Id) -> Vec<Id> {
        let on = |w: &Window| w.slot.is_some() && w.kind.is_on().is_some_and(|(parent, _)| parent == id);
        self.windows.iter().filter(|(_, w)| on(w)).map(|(id, _)| *id).collect()
    }

    fn dismiss_popups(&mut self, id: Id) {
        // Ends even if an app made a loop, since each one is hidden first.
        for p in self.popups_on(id) {
            self.close(p);
        }
    }

    /// Show a window in front, if the compositor agrees.
    pub fn activate(&mut self, id: Id) {
        let Some(w) = self.windows.get(&id).filter(|w| matches!(w.kind, Kind::Toplevel { .. })) else { return };
        if let Some(slot) = w.shown_slot() {
            let r = self.compositor.activate(slot);
            self.sent(r);
        }
    }

    /// The user wants this gone. An app may ask questions first, but a popup
    /// just disappears.
    pub fn close(&mut self, id: Id) {
        match self.windows.get(&id).map(|w| &w.kind) {
            Some(Kind::Toplevel { resource, .. }) => resource.close(),
            Some(Kind::Popup { resource, .. }) => {
                let resource = resource.clone();
                // Popups on top of it go first, as the protocol wants.
                self.hide(id);
                resource.popup_done();
            }
            Some(Kind::Method { .. }) => self.hide(id),
            _ => {}
        }
    }

    /// A window has moved. Some popups want to get out of the way of the edges of the screen again.
    pub fn place_again(&mut self) {
        let reactive = |w: &Window| matches!(w.kind, Kind::Popup { placement, .. } if placement.reactive);
        let all: Vec<Id> = self.windows.iter().filter(|(_, w)| w.slot.is_some() && reactive(w)).map(|w| *w.0).collect();
        for id in all {
            let Kind::Popup { parent, placement, rect, .. } = &self.windows[&id].kind else { continue };
            let (old, new) = (*rect, placement.place(self.origin(*parent), self.monitor_of(*parent)));
            if let Some(Kind::Popup { rect, .. }) =
                self.windows.get_mut(&id).map(|w| &mut w.kind).filter(|_| new != old)
            {
                *rect = new;
                self.send_configure(id);
            }
        }
    }

    pub fn is_menu(&self, id: Id) -> bool {
        self.windows.get(&id).is_some_and(|w| matches!(w.kind, Kind::Popup { .. }))
    }

    /// A button goes down on this window. Its app sees that, also while it has a menu open, and closes that itself if it
    /// should go.
    pub fn keep_menus(&mut self, on: Id) {
        let app = |id: Id| self.surfaces.get(&id).and_then(|s| App::of(&s.resource));
        let mut closing = std::mem::take(&mut self.closing);
        closing.retain(|menu| app(*menu) != app(on));
        self.closing = closing;
    }

    /// Those that nobody kept
    pub fn close_clicked_away(&mut self) {
        std::mem::take(&mut self.closing).into_iter().for_each(|menu| self.close(menu));
    }

    pub fn remove_window(&mut self, id: Id) {
        self.hide(id);
        self.windows.remove(&id);
    }

    /// The last opened popup on a window that wants the keyboard.
    pub fn grabbing_popup(&self, id: Id) -> Option<Id> {
        let (mut at, mut found) = (id, None);
        // Limited in case an app made a loop.
        for _ in 0..MAX_WINDOWS {
            let grabs = |p: &Id| matches!(self.windows[p].kind, Kind::Popup { grab: true, .. });
            let Some(p) = self.popups_on(at).into_iter().filter(grabs).max() else { break };
            (at, found) = (p, Some(p));
        }
        found
    }

    /// Where a window's geometry is on screen, without our title bar.
    fn origin(&self, mut id: Id) -> (i32, i32) {
        let (mut x, mut y) = (0i32, 0i32);
        for _ in 0..MAX_WINDOWS {
            let Some(w) = self.windows.get(&id) else { break };
            let Some((parent, rect)) = w.kind.is_on() else {
                return (x.saturating_add(w.at.0), y.saturating_add(w.at.1).saturating_add(self.bar_height(id)));
            };
            (x, y) = (x.saturating_add(rect.x), y.saturating_add(rect.y));
            id = parent;
        }
        (x, y)
    }

    pub fn send_configure(&mut self, id: Id) {
        let (serial, focused) = (self.serial(), self.has_focus(id));
        let ((.., all_w, all_h), (.., free_w, free_h)) = (self.on(id).place(), self.on(id).work());
        let bar = self.look.1;
        let Some(w) = self.windows.get_mut(&id) else { return };
        let full = w.title_and_state().is_some_and(|t| t.1 & FULLSCREEN != 0);
        let bar = if w.bar.tell(serial, full) { bar } else { 0 };
        match &w.kind {
            Kind::None | Kind::Method { .. } => return,
            Kind::Toplevel { resource, state, resizing, tiled, size, .. } => {
                let marks = [
                    (state & MAXIMIZED != 0, Mark::Maximized),
                    (state & FULLSCREEN != 0, Mark::Fullscreen),
                    (*resizing, Mark::Resizing),
                    (focused, Mark::Activated),
                ];
                let edges = [Mark::TiledLeft, Mark::TiledRight, Mark::TiledTop, Mark::TiledBottom];
                let edges = edges.iter().filter(|_| *tiled && *state == 0 && resource.version() >= 2);
                let marks = marks.iter().filter(|(on, _)| *on).map(|(_, m)| m).chain(edges);
                let marks = marks.flat_map(|m| (*m as u32).to_ne_bytes());
                // The panels stay in front of a maximized window.
                let (width, height) = match *state {
                    0 => *size,
                    s if s & FULLSCREEN != 0 => (all_w, all_h),
                    _ => (free_w, free_h),
                };
                // Without what we put on top. Zero stays zero.
                let height = if height > bar { height - bar } else { height.min(1) };
                if resource.version() >= 4 {
                    // Apps that remember a larger size should shrink to fit.
                    resource.configure_bounds(free_w, free_h - bar);
                }
                resource.configure(width, height, marks.collect());
            }
            Kind::Popup { resource, rect, .. } => resource.configure(rect.x, rect.y, rect.w, rect.h),
        }
        if let Handle::Shell(resource) = &w.resource {
            resource.configure(serial);
            w.told.iter_mut().for_each(|t| t.push(serial));
        }
    }

    /// The compositor wants a different size or state.
    pub fn configure(&mut self, id: Id, width: u32, height: u32, bits: u32) {
        if let Some(Kind::Toplevel { state, asked, ask, resizing, tiled, size, .. }) =
            self.windows.get_mut(&id).map(|w| &mut w.kind)
        {
            if !*ask {
                *state = bits & (MAXIMIZED | FULLSCREEN);
            }
            *resizing = bits & RESIZING != 0;
            *tiled = bits & TILED != 0;
            *asked = false;
            *size = (width as i32, height as i32);
            self.renew_bar(id);
            self.send_configure(id);
        }
    }

    pub fn add_popup(&mut self, id: Id, resource: ZwpInputPopupSurfaceV2) {
        let kind = Kind::Method { parent: None, rect: NOWHERE, text: None };
        // Nobody asks these for a size.
        let w = Window { kind, configured: true, agreed: true, ..Window::new(Handle::Method(resource)) };
        self.windows.insert(id, w);
    }

    pub fn remove_popup(&mut self, id: Id, resource: &ZwpInputPopupSurfaceV2) {
        if self.windows.get(&id).is_some_and(|w| matches!(&w.resource, Handle::Method(r) if r == resource)) {
            self.remove_window(id);
        }
    }

    pub fn method_popups(&self) -> Vec<Id> {
        let is = |w: &Window| matches!(w.kind, Kind::Method { .. });
        self.windows.iter().filter(|(_, w)| is(w)).map(|(id, _)| *id).collect()
    }

    /// Show a window of the input method next to some text on another one, if that is known. None hides it.
    pub fn place_popup(&mut self, id: Id, at: Option<(Id, Option<Rect>)>) {
        let at = at.filter(|(on, _)| self.windows.get(on).is_some_and(|w| w.slot.is_some()));
        let Some(Kind::Method { parent, .. }) = self.windows.get(&id).map(|w| &w.kind) else { return };
        if *parent != at.map(|a| a.0) {
            self.hide(id);
            let shown = self.surfaces.get(&id).is_some_and(|s| s.content.is_some());
            let w = self.windows.get_mut(&id).unwrap();
            w.kind = Kind::Method { parent: at.map(|a| a.0), rect: NOWHERE, text: None };
            w.changed = shown;
        }
        let Some((on, text)) = at else { return };
        let Some(size) = self.bounds(&self.parts(id)) else { return };
        let Some(area) = self.windows[&on].geometry.or_else(|| self.bounds(&self.parts(on))) else { return };
        // An app that doesn't say where gets it in its corner.
        let text = text.map(|t| Rect { x: t.x.saturating_sub(area.x), y: t.y.saturating_sub(area.y), ..t });
        let text = text.unwrap_or(Rect { x: 0, y: area.h, w: 0, h: 0 });
        let new = Placement::next_to(text, (size.w, size.h)).place(self.origin(on), self.monitor_of(on));
        let w = self.windows.get_mut(&id).unwrap();
        let Kind::Method { rect, text: told, .. } = &mut w.kind else { return };
        w.changed |= *rect != new;
        *rect = new;
        let there = Rect { x: text.x.saturating_sub(new.x), y: text.y.saturating_sub(new.y), ..text };
        if let (true, Handle::Method(resource)) = (told.replace(there) != Some(there), &w.resource) {
            resource.text_input_rectangle(there.x, there.y, there.w, there.h);
        }
    }

    /// Popups that want the keyboard go when the user does something else.
    pub fn close_menus(&mut self, id: Id) {
        for p in self.popups_on(id) {
            if matches!(self.windows[&p].kind, Kind::Popup { grab: true, .. }) {
                self.close(p);
            }
        }
    }

    pub fn focus(&mut self, id: Id, focused: bool) {
        if !focused {
            self.close_menus(id);
        }
        self.set_focus(id, focused);
        self.renew_bar(id);
        self.send_configure(id);
    }

    /// The app wants to turn a state on or off.
    pub fn want_state(&mut self, id: Id, bit: u32, on: bool) {
        let Some(w) = self.windows.get_mut(&id) else { return };
        let Kind::Toplevel { state, ask, .. } = &mut w.kind else { return };
        *state = if on { *state | bit } else { *state & !bit };
        if w.slot.is_some() {
            // The compositor answers with the new size.
            *ask = true;
        } else if w.configured {
            self.send_configure(id);
        }
    }

    pub fn presented(&mut self, id: Id, serial: u32) {
        let time = self.time();
        if let Some(w) = self.windows.get_mut(&id).filter(|w| w.serial == serial) {
            w.presented = true;
            w.waiting.drain(..).for_each(|c| c.done(time));
            let feedback = std::mem::take(&mut w.feedback);
            self.tell_presented(feedback, self.monitors.of(self.place_of(id)));
        }
    }

    pub fn set_direct(&mut self, direct: bool) {
        self.direct = direct;
        // With copies again, or without.
        self.windows.values_mut().for_each(|w| (w.changed, w.redraw) = (true, true));
    }

    /// After an update: draw what is on the screen without a copy once more, to know when its app gets it back.
    pub fn show_inlays_again(&mut self) {
        self.windows.values_mut().filter(|w| w.inlaid).for_each(|w| (w.changed, w.redraw) = (true, true));
    }

    fn due(&self) -> Vec<Id> {
        self.windows.iter().filter(|(_, w)| w.is_due()).map(|(id, _)| *id).collect()
    }

    /// Graphics memory that windows wait for.
    pub fn waits(&self) -> Vec<Rc<GraphicsMemory>> {
        self.due().into_iter().flat_map(|id| self.unfinished(id)).collect()
    }

    /// Send windows that changed to the compositor.
    pub fn draw_waiting(&mut self) {
        // Windows that had to wait for a record.
        let due = |w: &Window| w.slot.is_none() && w.changed;
        let ids: Vec<Id> = self.windows.iter().filter(|(_, w)| due(w)).map(|(id, _)| *id).collect();
        for id in ids {
            if self.windows.get(&id).is_some_and(due) {
                self.show(id);
            }
        }
        for id in self.due() {
            // An earlier one may have taken this one down.
            if self.windows.get(&id).is_some_and(Window::is_due) && self.unfinished(id).is_empty() {
                self.draw(id);
                // It may be larger now.
                self.look_where();
            }
        }
        for w in self.windows.values_mut().filter(|w| w.serial > 0) {
            if let (Kind::Toplevel { state, asked: asked @ false, ask: ask @ true, .. }, Some(slot)) =
                (&mut w.kind, w.slot)
            {
                (*asked, *ask) = (true, false);
                if let Err(e) = self.compositor.set_state(slot as usize, *state) {
                    self.lost.get_or_insert(e);
                }
            }
        }
    }

    /// For tests: whether anything still has to get on screen.
    pub fn is_drawing(&self) -> bool {
        self.windows.values().any(|w| w.changed || w.slot.is_some() && !w.presented)
    }

    /// Whether a window is this one, or a dialog of it at any depth.
    fn belongs_to(&self, mut id: Id, to: Id) -> bool {
        // Loops can't be made, but a version before may have left one.
        for _ in 0..=self.windows.len() {
            if id == to {
                return true;
            }
            match self.windows.get(&id).map(|w| &w.kind) {
                Some(Kind::Toplevel { parent: Some(parent), .. }) => id = *parent,
                _ => return false,
            }
        }
        false
    }

    /// Whether an app may not draw on this yet, as it doesn't know anything about its window.
    pub fn is_too_early(&self, id: Id) -> bool {
        self.windows.get(&id).is_some_and(|w| !w.configured && matches!(w.resource, Handle::Shell(_)))
    }

    pub fn complain_early(&self, id: Id) {
        if let Some(w) = self.windows.get(&id) {
            w.resource.post_error(xdg_surface::Error::UnconfiguredBuffer, "drew before the first configure");
        }
    }

    /// For tests: put a window somewhere. The place is for its corner, without shadows.
    pub fn place_window(&mut self, body: &Value) -> Result<Value, String> {
        let number = |key: &str| body.get(key).and_then(Value::int).ok_or(format!("{key} must be a number"));
        let (app, surface) = (number("app")?, number("surface")?);
        let [x, y] = ["x", "y"].map(|k| number(k).and_then(|v| i32::try_from(v).map_err(|e| e.to_string())));
        let (x, y) = (x?, y?);
        let is_it = |s: &Surface| {
            s.resource.id().protocol_id() as i64 == surface && App::of(&s.resource).map(i64::from) == Some(app)
        };
        let id = *self.surfaces.iter().find(|(_, s)| is_it(s)).ok_or("no such surface")?.0;
        let w = self.windows.get_mut(&id).ok_or("it has no window")?;
        if w.placed.is_none_or(|p| (p.x, p.y) != (x, y)) {
            w.placed = Some(bwwm::Place { x, y, count: w.placed.map_or(1, |p| p.count.wrapping_add(1)) });
            w.changed = true;
        }
        Ok(map([("there", (w.shown_slot().is_some() && w.at == (x, y)).into())]))
    }

    fn draw(&mut self, id: Id) {
        let parts = self.parts(id);
        let Some(area) = self.bounds(&parts) else { return };
        let geometry = self.windows[&id].geometry.and_then(|g| g.overlap(&area)).unwrap_or(area);
        let bar = self.draw_bar(id, geometry);
        // What the app has together with our title bar.
        let with_bar = |r: Rect| bar.as_ref().map_or(r, |(_, at)| r.union(at));
        let (area, geometry) = (with_bar(area), with_bar(geometry));
        let bar_height = bar.as_ref().map_or(0, |(_, at)| at.h);
        let w = &self.windows[&id];
        let slot = w.slot.unwrap() as usize;
        let mut record = Record { width: area.w as u32, height: area.h as u32, ..Default::default() };
        record.geometry = within(geometry, area);
        let input = self.input_bounds(&parts).and_then(|r| r.overlap(&area));
        let input = input.map(with_bar).or(bar.as_ref().map(|(_, at)| *at));
        record.input = input.map_or(Area::default(), |r| within(r, area));
        match &w.kind {
            Kind::Toplevel { title, app, parent, .. } => {
                (record.title, record.app) = (title.clone(), app.clone());
                record.owner = parent.and_then(|p| self.windows.get(&p)?.slot);
                // Apps with a shadow have their edges there.
                let above = |h: i32| if h > 0 { h.saturating_add(bar_height) } else { 0 };
                let size = |(w, h): (i32, i32)| (w.max(0) as u32, above(h) as u32);
                (record.least, record.most) = (size(w.least), size(w.most));
                record.place = w.placed;
                record.grip = geometry == area && (w.least != w.most || w.most == (0, 0));
            }
            kind @ (Kind::Popup { .. } | Kind::Method { .. }) => {
                // `hide` takes popups down before their parent.
                let Some((on, rect)) = kind.is_on() else { return };
                let above = self.bar_height(on);
                let Some(parent) = self.windows.get(&on).and_then(|p| p.slot) else { return };
                record.popup = Some(Popup { parent, x: rect.x, y: rect.y.saturating_add(above) });
            }
            Kind::None => return,
        }

        let mut old = None;
        let inlay = self.uncopied(&parts, area);
        let mut rest = parts.clone();
        if let Some((i, ..)) = &inlay {
            rest.remove(*i);
        }
        let made_of = |(id, x, y): &(Id, i32, i32)| Some((self.surfaces[id].content.as_ref()?.pixels.clone(), *x, *y));
        let made_of: Vec<_> = rest.iter().filter(|_| inlay.is_some()).filter_map(made_of).collect();
        let w = &self.windows[&id];
        // Often only what the card draws is new.
        let same = |(a, b): (&Made, &Made)| Rc::ptr_eq(&a.0, &b.0) && (a.1, a.2) == (b.1, b.2);
        let is_same = inlay.is_some()
            && w.area == area
            && w.drawn.len() == made_of.len()
            && w.drawn.iter().zip(&made_of).all(same);
        let new = w.inlaid != inlay.is_some() || w.redraw && !is_same || w.bar.on && w.bar.new;
        // Only some parts, if that is enough.
        let painted = w.painted.iter().filter_map(|(s, r)| {
            let (_, x, y) = rest.iter().find(|(part, ..)| part == s)?;
            Rect { x: r.x.saturating_add(*x), y: r.y.saturating_add(*y), ..*r }.overlap(&area)
        });
        let painted = painted.reduce(|a, b| a.union(&b));
        let part = if new || w.area != area { Some(area) } else { painted };
        if let Some(part) = part {
            let (pixels, alpha) = self.compose(&rest, part, bar.as_ref().map(|(pixels, at)| (&pixels[..], *at)));
            let alpha = alpha || part != area && w.alpha;
            let width = area.w as usize;
            let all = Area { x: 0, y: 0, w: area.w as u32, h: area.h as u32 };
            let at = within(part, area);
            let front = w.buffers[w.front].as_ref().filter(|_| (w.area.w, w.area.h) == (area.w, area.h));
            let same_size = w.content > 0 && front.is_some();
            let changed = front.filter(|_| same_size).map_or(Some(all), |(_, f)| difference(f, width, at, &pixels));
            if let Some(changed) = changed {
                let (need, back) = (width * area.h as usize, w.front ^ 1);
                let have = w.buffers[back].as_ref().map_or(0, |(_, b)| b.words());
                if have < need || have > need * 4 {
                    // A little extra, so that resizing doesn't need one each time.
                    let size = need + need / 8;
                    let owner = self.owner(id);
                    let theirs: usize =
                        self.windows.iter().filter(|(i, _)| self.owner(**i) == owner).map(|(_, w)| w.words()).sum();
                    let slots = self.slots.len() * 2 + 2;
                    if theirs + size > APP_BUFFER_WORDS
                        || self.buffer_words + size > MAX_BUFFER_WORDS
                        || slots > MAX_BUFFERS
                    {
                        return w.resource.post_error(xdg_surface::Error::InvalidSize, "windows use too much memory");
                    }
                    self.last_buffer = self.last_buffer.wrapping_add(1);
                    let n = self.last_buffer;
                    let memory = match SharedMemory::create(size * 4) {
                        Ok(m) => m,
                        Err(e) => return self.sent(Err(e)),
                    };
                    let r = self.compositor.attach(n, &memory);
                    self.sent(r);
                    self.buffer_words += memory.words();
                    self.buffer_words -= have;
                    old = self.windows.get_mut(&id).unwrap().buffers[back].replace((n, memory));
                    self.windows.get_mut(&id).unwrap().behind = None;
                }
                let w = self.windows.get_mut(&id).unwrap();
                let memory = &w.buffers[back].as_ref().unwrap().1;
                if let Some((_, front)) = w.buffers[w.front].as_ref().filter(|_| same_size) {
                    catch_up(front, memory, width, w.behind.unwrap_or(all));
                }
                write(memory, width, changed, at, &pixels);
                w.front = back;
                (w.content, w.fresh, w.behind) = (w.content.wrapping_add(1), changed, same_size.then_some(changed));
            }
            let w = self.windows.get_mut(&id).unwrap();
            (w.drawn, w.inlaid, w.area, w.alpha) = (made_of, inlay.is_some(), area, alpha);
        }

        let w = self.windows.get_mut(&id).unwrap();
        for (part, ..) in &parts {
            let s = self.surfaces.get_mut(part).unwrap();
            w.waiting.append(&mut s.frames);
            w.feedback.append(&mut s.feedback);
            s.hurry = false;
        }
        let first = w.serial == 0;
        w.serial += 1;
        w.painted.clear();
        w.bar.new = false;
        (w.changed, w.redraw, w.presented) = (false, false, false);
        record.content = w.content;
        record.changed = w.fresh;
        record.inlay = inlay.as_ref().map(|i| i.1);
        record.serial = w.serial;
        record.alpha = w.alpha;
        record.buffer = w.buffers[w.front].as_ref().unwrap().0;
        if let Kind::Toplevel { state, ask, asked, .. } = &mut w.kind {
            if first {
                // It may have been maximized before it was shown.
                (*ask, *asked) = (*state != 0, false);
            }
        }
        self.compositor.write(slot, &record);
        self.compositor.keep(slot, record.serial, inlay.map(|(.., lent)| lent as Rc<dyn std::any::Any>));
        let mut r = self.compositor.commit(slot);
        if let Some((n, _)) = old {
            r = r.and(self.compositor.detach(n));
        }
        self.sent(r);
        self.send_icon(id);
        if first {
            self.update_keyboard();
        }
    }
}

pub const GLOBALS: Globals = &[("xdg_wm_base", |d, _| d.create_global::<State, XdgWmBase, ()>(5, ()))];

impl GlobalDispatch<XdgWmBase, ()> for State {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<XdgWmBase>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        state.can_ask(init.init(new, ()));
    }
}

impl Dispatch<XdgWmBase, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        base: &XdgWmBase,
        request: xdg_wm_base::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            xdg_wm_base::Request::Pong { serial } => state.answered(base, serial),
            xdg_wm_base::Request::CreatePositioner { id } => drop(init.init(id, Mutex::new(Placement::default()))),
            xdg_wm_base::Request::GetXdgSurface { id, surface } => {
                let n = surface.data::<Id>().copied().unwrap_or(0);
                let resource = init.init(id, n);
                let taken = state.windows.contains_key(&n);
                match state.surfaces.get_mut(&n).map(|s| &mut s.role) {
                    Some(role @ (Role::None | Role::Window)) if !taken => *role = Role::Window,
                    _ => return base.post_error(xdg_wm_base::Error::Role, "surface already has a role"),
                }
                if state.surfaces[&n].has_buffer() {
                    return base.post_error(xdg_wm_base::Error::InvalidSurfaceState, "surface has a buffer already");
                }
                state.windows.insert(n, Window::new(Handle::Shell(resource)));
            }
            _ => {}
        }
    }
}

impl Dispatch<XdgSurface, Id> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &XdgSurface,
        request: xdg_surface::Request,
        id: &Id,
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let taken = state.windows.get(id).is_none_or(|w| !matches!(w.kind, Kind::None));
        let fail = || resource.post_error(xdg_surface::Error::AlreadyConstructed, "surface already has a role");
        match request {
            xdg_surface::Request::GetToplevel { id: new } => {
                let toplevel = init.init(new, *id);
                if taken {
                    return fail();
                }
                if toplevel.version() >= 5 {
                    let can = [WmCapabilities::Maximize, WmCapabilities::Fullscreen];
                    toplevel.wm_capabilities(can.iter().flat_map(|c| (*c as u32).to_ne_bytes()).collect());
                }
                let kind = Kind::Toplevel {
                    resource: toplevel,
                    title: String::new(),
                    app: String::new(),
                    parent: None,
                    state: 0,
                    asked: false,
                    ask: false,
                    resizing: false,
                    tiled: false,
                    size: (0, 0),
                };
                let (x, y, ..) = state.monitors.main().place();
                let w = state.windows.get_mut(id).unwrap();
                // Until it is somewhere.
                (w.kind, w.at) = (kind, (x, y));
            }
            xdg_surface::Request::GetPopup { id: new, parent, positioner } => {
                let popup = init.init(new, *id);
                if taken {
                    return fail();
                }
                let parent = parent.and_then(|p| p.data::<Id>().copied()).filter(|p| p != id);
                let Some(parent) = parent.filter(|p| state.windows.contains_key(p)) else {
                    return resource.post_error(xdg_wm_base::Error::InvalidPopupParent, "popup needs a parent");
                };
                let Some(placement) = placement(&positioner) else {
                    return resource.post_error(xdg_wm_base::Error::InvalidPositioner, "positioner is incomplete");
                };
                let rect = placement.place(state.origin(parent), state.monitor_of(parent));
                state.windows.get_mut(id).unwrap().kind =
                    Kind::Popup { resource: popup, parent, placement, rect, grab: false };
            }
            xdg_surface::Request::SetWindowGeometry { x, y, width: w, height: h } => {
                if w < 1 || h < 1 {
                    return resource.post_error(xdg_surface::Error::InvalidSize, "geometry must have a size");
                }
                if let Some(window) = state.windows.get_mut(id) {
                    window.next_geometry = Some(Rect { x, y, w, h });
                }
            }
            xdg_surface::Request::AckConfigure { serial } => {
                if let Some(w) = state.windows.get_mut(id) {
                    if let Some(told) = &mut w.told {
                        let Some(i) = told.iter().position(|t| *t == serial) else {
                            return resource
                                .post_error(xdg_surface::Error::InvalidSerial, "that isn't to be agreed to");
                        };
                        // Those before it are settled too.
                        told.drain(..=i);
                    }
                    w.bar.agreed(serial);
                    w.agreed = w.configured;
                    // It may have a new place, for which nothing has to be drawn.
                    w.changed |= w.slot.is_some() && matches!(w.kind, Kind::Popup { .. });
                }
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, _: &XdgSurface, id: &Id) {
        state.remove_window(*id);
    }
}

fn placement(positioner: &XdgPositioner) -> Option<Placement> {
    let p = *positioner.data::<Mutex<Placement>>()?.lock().unwrap();
    p.is_complete().then_some(p)
}

/// The window's role object is gone, but its surface may get a new one.
fn strip(state: &mut State, id: Id) {
    state.hide(id);
    if let Some(w) = state.windows.get_mut(&id) {
        if let Handle::Shell(resource) = &w.resource {
            // It may still agree to what it was told as the old one.
            *w = Window { told: w.told.take(), ..Window::new(Handle::Shell(resource.clone())) };
        }
    }
}

impl Dispatch<XdgToplevel, Id> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &XdgToplevel,
        request: xdg_toplevel::Request,
        id: &Id,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let Some(w) = state.windows.get_mut(id) else { return };
        let slot = w.slot.map(|s| s as usize);
        match request {
            xdg_toplevel::Request::SetAppId { app_id } => {
                if let Kind::Toplevel { app, .. } = &mut w.kind {
                    w.changed |= slot.is_some() && *app != app_id;
                    *app = app_id;
                }
            }
            xdg_toplevel::Request::SetTitle { title: new } => {
                if let Kind::Toplevel { title, .. } = &mut w.kind {
                    w.changed |= slot.is_some() && *title != new;
                    *title = new;
                }
                state.renew_bar(*id);
            }
            // The compositor checks that the user is holding a button.
            xdg_toplevel::Request::Move { .. } => {
                if let Some(slot) = slot {
                    let r = state.compositor.start_move(slot);
                    state.sent(r);
                }
            }
            xdg_toplevel::Request::Resize { edges, .. } => {
                // These have the same bits as ours.
                let edges = edges.into_result().map_or(0, |e| e as u32);
                if let Some(slot) = slot {
                    let r = state.compositor.start_resize(slot, edges);
                    state.sent(r);
                }
            }
            xdg_toplevel::Request::SetMaximized => state.want_state(*id, MAXIMIZED, true),
            xdg_toplevel::Request::UnsetMaximized => state.want_state(*id, MAXIMIZED, false),
            xdg_toplevel::Request::SetFullscreen { .. } => state.want_state(*id, FULLSCREEN, true),
            xdg_toplevel::Request::UnsetFullscreen => state.want_state(*id, FULLSCREEN, false),
            xdg_toplevel::Request::SetMinimized => {
                if let Some(slot) = slot {
                    let r = state.compositor.set_state(slot, MINIMIZED);
                    state.sent(r);
                }
            }
            xdg_toplevel::Request::SetParent { parent: new } => {
                let new = new.and_then(|p| p.data::<Id>().copied());
                if new.is_some_and(|p| state.belongs_to(p, *id)) {
                    return resource
                        .post_error(xdg_toplevel::Error::InvalidParent, "that is the window or one of its own");
                }
                let Some(w) = state.windows.get_mut(id) else { return };
                if let Kind::Toplevel { parent, .. } = &mut w.kind {
                    *parent = new;
                    w.changed |= slot.is_some();
                }
            }
            // They count from the next commit on, but nobody would notice.
            xdg_toplevel::Request::SetMinSize { width, height } => w.least = (width, height),
            xdg_toplevel::Request::SetMaxSize { width, height } => w.most = (width, height),
            xdg_toplevel::Request::Destroy => w.bar.check_end(),
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, _: &XdgToplevel, id: &Id) {
        strip(state, *id);
    }
}

impl Dispatch<XdgPopup, Id> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &XdgPopup,
        request: xdg_popup::Request,
        id: &Id,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let Some(Kind::Popup { parent, .. }) = state.windows.get(id).map(|w| &w.kind) else { return };
        let (origin, on) = (state.origin(*parent), state.monitor_of(*parent));
        let Some(Kind::Popup { placement: current, rect, grab, .. }) = state.windows.get_mut(id).map(|w| &mut w.kind)
        else {
            return;
        };
        match request {
            xdg_popup::Request::Grab { .. } => {
                *grab = true;
                state.update_keyboard();
            }
            xdg_popup::Request::Reposition { positioner, token } => {
                let Some(new) = placement(&positioner) else {
                    return resource.post_error(xdg_wm_base::Error::InvalidPositioner, "positioner is incomplete");
                };
                *current = new;
                *rect = new.place(origin, on);
                resource.repositioned(token);
                state.send_configure(*id);
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, _: &XdgPopup, id: &Id) {
        strip(state, *id);
    }
}
