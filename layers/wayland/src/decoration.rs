// SPDX-License-Identifier: MIT
//! xdg-decoration: title bars for apps that don't want to draw their own.
//!
//! Such a bar is on top of what the app counts as its window. The compositor
//! sees one window with both, and the app only hears about its own part.
use crate::earlier::{object, Globals};
use crate::surface::Rect;
use crate::{Id, State};
use bw_abi::keep;
use bw_app::titlebar::{Button, Look, TitleBar, Used};
use bwwm::{Shape, MAXIMIZED, MINIMIZED};
use knight::Fonts;
use std::rc::Rc;
use wayland_protocols::xdg::decoration::zv1::server::{
    zxdg_decoration_manager_v1::{self, ZxdgDecorationManagerV1},
    zxdg_toplevel_decoration_v1::{self, Mode, ZxdgToplevelDecorationV1},
};
use wayland_server::{
    backend::ClientId, Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

pub const NAME: &str = "zxdg_decoration_manager_v1";
pub const GLOBALS: Globals = &[(NAME, |d, _| d.create_global::<State, ZxdgDecorationManagerV1, ()>(2, ()))];

/// How title bars look here, and how high they are.
pub fn load() -> (Look, i32) {
    let look = Look::new(Fonts::installed());
    let height = TitleBar::new(&look, "", &Button::ALL, None).height;
    (look, height)
}

/// What an app and we have agreed on.
pub struct Decoration {
    resource: ZxdgToplevelDecorationV1,
    /// We draw the title bar.
    ours: bool,
    told: Option<bool>,
}
keep!(struct Decoration { resource with object, ours, told });

/// The title bar of a window.
#[derive(Default)]
pub struct Bar {
    pub decoration: Option<Decoration>,
    /// Whether the app was last told to leave room for one, and when.
    told: Option<(bool, u32)>,
    /// From the next commit on.
    next: bool,
    pub on: bool,
    /// Where it is, relative to the main surface.
    at: Option<Rect>,
    /// It looks different now.
    pub new: bool,
    bar: Option<TitleBar>,
    /// Its picture, which is as wide as this.
    drawn: (i32, Rc<Vec<u32>>),
}
keep!(struct Bar { decoration, told, next, on, at } new { new: true, bar: None, drawn: Default::default() });

impl Bar {
    /// The app has seen what we told it up to this one.
    pub fn agreed(&mut self, serial: u32) {
        if let Some((on, _)) = self.told.filter(|(_, told)| serial.wrapping_sub(*told) < 1 << 31) {
            self.next = on;
        }
    }

    /// The app has committed. Returns whether it has one now and hadn't before, or the other way.
    pub fn commit(&mut self) -> bool {
        let differs = self.on != self.next;
        if differs {
            (self.on, self.at, self.bar, self.new) = (self.next, None, None, true);
        }
        differs
    }

    /// Say with a configure event who draws it. Returns whether we do.
    pub fn tell(&mut self, serial: u32, fullscreen: bool) -> bool {
        if let Some(d) = self.decoration.as_mut().filter(|d| d.told != Some(d.ours)) {
            d.told = Some(d.ours);
            d.resource.configure(if d.ours { Mode::ServerSide } else { Mode::ClientSide });
        }
        let on = self.decoration.as_ref().is_some_and(|d| d.ours) && !fullscreen;
        if self.told.map_or(on, |t| t.0 != on) {
            self.told = Some((on, serial));
        }
        on
    }
}

impl State {
    /// How much is on top of the app's part of a window.
    pub fn bar_height(&self, id: Id) -> i32 {
        let on = self.windows.get(&id).is_some_and(|w| w.bar.on);
        if on {
            self.look.1
        } else {
            0
        }
    }

    fn title_bar(&mut self, id: Id) -> Option<&mut TitleBar> {
        let (title, state) = self.windows.get(&id)?.title_and_state()?;
        let (maximized, title) = (state & MAXIMIZED != 0, title.to_string());
        let look = &self.look.0;
        let Bar { bar, at, .. } = &mut self.windows.get_mut(&id).filter(|w| w.bar.on)?.bar;
        Some(bar.get_or_insert_with(|| {
            let mut bar = TitleBar::new(look, &title, &Button::ALL, None);
            bar.set_maximized(maximized);
            if let Some(at) = at {
                // After an update: it has to know where its buttons are before it is shown again.
                bar.draw(at.w, true);
            }
            bar
        }))
    }

    /// Its title, state or focus is another one.
    pub fn renew_bar(&mut self, id: Id) {
        let Some((title, state)) = self.windows.get(&id).filter(|w| w.bar.on).and_then(|w| w.title_and_state()) else {
            return;
        };
        let (maximized, title) = (state & MAXIMIZED != 0, title.to_string());
        if let Some(bar) = self.title_bar(id) {
            bar.set_title(&title);
            bar.set_maximized(maximized);
        }
        self.show_new_bar(id);
    }

    fn show_new_bar(&mut self, id: Id) {
        if let Some(w) = self.windows.get_mut(&id) {
            (w.bar.new, w.changed) = (true, true);
        }
    }

    /// The picture of a title bar for a window that has this place, and where it goes.
    pub fn draw_bar(&mut self, id: Id, geometry: Rect) -> Option<(Rc<Vec<u32>>, Rect)> {
        let (height, active) = (self.bar_height(id), self.has_focus(id));
        if height == 0 {
            return None;
        }
        let at = Rect { x: geometry.x, y: geometry.y.saturating_sub(height), w: geometry.w, h: height };
        if self.windows[&id].bar.at.is_some_and(|old| old.w != at.w) {
            // The pointer is elsewhere on it, or not at all. The next move tells.
            self.leave_bar();
        }
        let drawn = &self.windows[&id].bar;
        let is_old = drawn.new || drawn.drawn.0 != at.w;
        let new = if is_old { Some(self.title_bar(id)?.draw(at.w, active).to_vec()) } else { None };
        let bar = &mut self.windows.get_mut(&id)?.bar;
        bar.at = Some(at);
        if let Some(new) = new {
            // `draw` also has to put it in the window, if only the width is new.
            (bar.drawn, bar.new) = ((at.w, Rc::new(new)), true);
        }
        Some((bar.drawn.1.clone(), at))
    }

    /// Take what the pointer does at this point of a window, if that is on its title bar.
    pub fn point_at_bar(&mut self, id: Id, x: i32, y: i32) -> bool {
        let at = self.windows.get(&id).and_then(|w| w.bar.at);
        let (Some(at), Some(bar)) = (at, self.title_bar(id)) else { return false };
        // A button that went down there stays there.
        if !bar.holds() && !at.contains(x, y) {
            return false;
        }
        let (x, y) = (x.saturating_sub(at.x), y.saturating_sub(at.y));
        bar.point(Some((x, y)));
        if bar.needs_paint() {
            self.show_new_bar(id);
        }
        if self.seat.on_bar.is_none_or(|b| b.0 != id) {
            self.leave_bar();
            let r = self.compositor.pointer(Shape::Arrow);
            self.sent(r);
        }
        self.seat.on_bar = Some((id, x, y));
        true
    }

    pub fn leave_bar(&mut self) {
        let Some((id, ..)) = self.seat.on_bar.take() else { return };
        let Some(bar) = self.title_bar(id) else { return };
        bar.point(None);
        bar.set_holds(false);
        if bar.needs_paint() {
            self.show_new_bar(id);
        }
    }

    /// A button on the title bar where the pointer is.
    pub fn press_bar(&mut self, button: u32, pressed: bool) {
        let Some((id, x, y)) = self.seat.on_bar else { return };
        let Some(slot) = self.windows.get(&id).and_then(|w| w.shown_slot()) else { return };
        if pressed {
            // The app doesn't hear of this, so it can't.
            self.close_menus(id);
        }
        let Some(bar) = self.title_bar(id) else { return };
        let all = bar.press(button, pressed, x, y);
        self.show_new_bar(id);
        for used in all {
            let state = self.windows.get(&id).and_then(|w| w.title_and_state()).map_or(0, |t| t.1);
            match used {
                Used::Button(Button::Close) => self.close(id),
                Used::Button(Button::Maximize) | Used::Twice => {
                    self.want_state(id, MAXIMIZED, state & MAXIMIZED == 0);
                }
                Used::Button(Button::Minimize) => {
                    let r = self.compositor.set_state(slot, state | MINIMIZED);
                    self.sent(r);
                }
                Used::Move => {
                    let r = self.compositor.start_move(slot);
                    self.sent(r);
                }
            }
        }
    }

    /// An app wants to draw the title bar itself, or not. It hears of it at once, unless it isn't there yet.
    fn decorate(&mut self, id: Id, ours: bool) {
        let Some(w) = self.windows.get_mut(&id) else { return };
        let Some(d) = &mut w.bar.decoration else { return };
        // Each request gets an answer.
        (d.ours, d.told) = (ours, None);
        if w.is_configured() {
            self.send_configure(id);
        }
    }
}

impl Bar {
    /// The app takes the window away, which may not leave its decoration behind.
    pub fn check_end(&self) {
        if let Some(d) = self.decoration.as_ref().filter(|d| d.resource.is_alive()) {
            d.resource.post_error(zxdg_toplevel_decoration_v1::Error::Orphaned, "its window is gone");
        }
    }
}

impl GlobalDispatch<ZxdgDecorationManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<ZxdgDecorationManagerV1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(new, ());
    }
}

impl Dispatch<ZxdgDecorationManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        manager: &ZxdgDecorationManagerV1,
        request: zxdg_decoration_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let zxdg_decoration_manager_v1::Request::GetToplevelDecoration { id: new, toplevel } = request else { return };
        let id = toplevel.data::<Id>().copied().unwrap_or(0);
        let resource = init.init(new, id);
        // One for a window that is gone does nothing.
        let Some(w) = state.windows.get_mut(&id).filter(|w| w.title_and_state().is_some()) else { return };
        if w.bar.decoration.is_some() {
            let error = zxdg_toplevel_decoration_v1::Error::AlreadyConstructed;
            return resource.post_error(error, "window has a decoration already");
        }
        if manager.version() < 2 && state.surfaces.get(&id).is_some_and(|s| s.has_buffer()) {
            let error = zxdg_toplevel_decoration_v1::Error::UnconfiguredBuffer;
            return resource.post_error(error, "too late, the window has a buffer");
        }
        w.bar.decoration = Some(Decoration { resource, ours: true, told: None });
        // Those that have a preference say so before they commit.
        state.decorate(id, true);
    }
}

impl Dispatch<ZxdgToplevelDecorationV1, Id> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &ZxdgToplevelDecorationV1,
        request: zxdg_toplevel_decoration_v1::Request,
        id: &Id,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            zxdg_toplevel_decoration_v1::Request::SetMode { mode } => match mode {
                WEnum::Value(mode) => state.decorate(*id, mode == Mode::ServerSide),
                WEnum::Unknown(_) => {
                    resource.post_error(zxdg_toplevel_decoration_v1::Error::InvalidMode, "unknown mode");
                }
            },
            zxdg_toplevel_decoration_v1::Request::UnsetMode => state.decorate(*id, true),
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &ZxdgToplevelDecorationV1, id: &Id) {
        if let Some(w) = state.windows.get_mut(id) {
            if w.bar.decoration.take_if(|d| d.resource == *resource).is_some() {
                (w.bar.told, w.bar.next) = (None, false);
            }
        }
    }
}
