// SPDX-License-Identifier: MIT
//! Pointer and keyboard.
use crate::earlier::{object, objects, Globals};
use crate::{keep_alive, Id, State};
use bw_abi::{keep, In, Keep, Out, State as Written};
use bwos::unix::sealed_file;
use std::collections::BTreeSet;
use std::io::{Error, Result};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use wayland_protocols::xdg::shell::server::xdg_wm_base::XdgWmBase;
use wayland_server::backend::ObjectId;
use wayland_server::protocol::{
    wl_keyboard::{self, KeyState, KeymapFormat, WlKeyboard},
    wl_pointer::{self, Axis, AxisSource, ButtonState, WlPointer},
    wl_seat::{self, Capability, WlSeat},
    wl_surface::WlSurface,
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};
use xkbcommon::xkb;

/// Keys repeat this often per second, after this many milliseconds.
pub const REPEAT: (i32, i32) = (25, 600);

/// An app that doesn't read what we send is lost once there is no room for more, and
/// a mouse can fill that in half a second. So after this many moves an app has to
/// answer, and after twice as many without an answer it only gets the last one.
const MOVES: u32 = 64;

/// What an app was told about the pointer.
struct Told {
    base: XdgWmBase,
    /// How many moves since it last answered.
    moves: u32,
    /// The question that it hasn't answered yet.
    asked: Option<u32>,
    /// It doesn't know where the pointer is now.
    behind: bool,
}
keep!(struct Told { base with object, moves, asked, behind });

pub struct Seat {
    keymap: OwnedFd,
    keymap_size: u32,
    keymap_text: String,
    xkb: xkb::State,
    /// Keys pressed while an app of ours had the focus.
    held: BTreeSet<u32>,
    pointers: Vec<WlPointer>,
    keyboards: Vec<WlKeyboard>,
    /// The toplevel the compositor gave the focus to.
    focus: Option<Id>,
    /// The surface that gets keys: the focused one, or a menu on it.
    keyboard_on: Option<Id>,
    /// Surface under the pointer and position on it.
    pub pointer_on: Option<(Id, i32, i32)>,
    buttons: BTreeSet<u32>,
    last_serial: u32,
    /// The window whose title bar the pointer is on, and where on that.
    pub on_bar: Option<(Id, i32, i32)>,
    told: Vec<Told>,
    /// The number of the last time that the pointer came to a surface
    pub entered: Option<u32>,
    /// The window that the pointer is on, where on its main surface, and where the corner of the window was then
    pointed: Option<(Id, Point, Point)>,
}

type Point = (i32, i32);

/// The modifiers and layouts that are held, latched and locked. The layouts themselves are loaded again.
const MODS: [xkb::StateComponent; 3] = [xkb::STATE_MODS_DEPRESSED, xkb::STATE_MODS_LATCHED, xkb::STATE_MODS_LOCKED];
const LAYOUTS: [xkb::StateComponent; 3] =
    [xkb::STATE_LAYOUT_DEPRESSED, xkb::STATE_LAYOUT_LATCHED, xkb::STATE_LAYOUT_LOCKED];

impl Keep for Seat {
    fn write(&self, out: &mut Out) -> Written {
        let mods = MODS.map(|part| self.xkb.serialize_mods(part));
        let layouts = LAYOUTS.map(|part| self.xkb.serialize_layout(part));
        Written::List(vec![
            (self.held.clone(), mods, layouts).write(out),
            objects::write(&self.pointers, out),
            objects::write(&self.keyboards, out),
            (self.focus, self.keyboard_on, self.pointer_on, self.buttons.clone(), self.last_serial).write(out),
            self.told.write(out),
            (self.entered, self.pointed).write(out),
        ])
    }
    fn read(state: &Written, from: &mut In) -> std::result::Result<Self, String> {
        let [keys, pointers, keyboards, on, told, newer @ ..] = state.list()? else { return Err("not a seat".into()) };
        let mut s = Seat::new().map_err(|e| e.to_string())?;
        let ([held, latched, locked], [a, b, c]): ([u32; 3], [u32; 3]);
        (s.held, [held, latched, locked], [a, b, c]) = Keep::read(keys, from)?;
        // It has to know which keys hold what, for when they go up.
        s.held.clone().into_iter().for_each(|code| s.turn(code, true));
        s.xkb.update_mask(held, latched, locked, a, b, c);
        (s.pointers, s.keyboards) = (objects::read(pointers, from)?, objects::read(keyboards, from)?);
        (s.focus, s.keyboard_on, s.pointer_on, s.buttons, s.last_serial) = Keep::read(on, from)?;
        s.told = Keep::read(told, from)?;
        if let [newer] = newer {
            (s.entered, s.pointed) = Keep::read(newer, from)?;
        }
        Ok(s)
    }
}

impl Seat {
    pub fn new() -> Result<Seat> {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        // Empty names mean the XKB_DEFAULT_* variables, or else a US keyboard.
        let keymap = xkb::Keymap::new_from_names(&context, "", "", "", "", None, xkb::KEYMAP_COMPILE_NO_FLAGS)
            .ok_or_else(|| Error::other("can't load the keyboard layout"))?;
        let keymap_text = keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);
        let text = [keymap_text.as_bytes(), &[0]].concat();
        Ok(Seat {
            keymap: sealed_file(&text)?,
            keymap_size: text.len() as u32,
            keymap_text,
            xkb: xkb::State::new(&keymap),
            held: BTreeSet::new(),
            pointers: vec![],
            keyboards: vec![],
            focus: None,
            keyboard_on: None,
            pointer_on: None,
            buttons: BTreeSet::new(),
            last_serial: 0,
            on_bar: None,
            told: vec![],
            entered: None,
            pointed: None,
        })
    }

    pub fn keymap(&self) -> (BorrowedFd<'_>, u32) {
        (self.keymap.as_fd(), self.keymap_size)
    }

    pub fn is_keymap(&self, text: &str) -> bool {
        self.keymap_text == text
    }

    fn turn(&mut self, code: u32, pressed: bool) {
        let direction = if pressed { xkb::KeyDirection::Down } else { xkb::KeyDirection::Up };
        // Wayland keymaps count from 8, for historical reasons.
        self.xkb.update_key((code + 8).into(), direction);
    }

    /// The compositor knows them, since other windows may have had the keyboard.
    fn set_locks(&mut self, on: u32) {
        let keymap = self.xkb.get_keymap();
        let bit = |name: &str| 1u32.checked_shl(keymap.mod_get_index(name)).unwrap_or(0);
        let (caps, num) = (bit(xkb::MOD_NAME_CAPS), bit(xkb::MOD_NAME_NUM));
        let get = |part| self.xkb.serialize_mods(part);
        let mut locked = get(xkb::STATE_MODS_LOCKED) & !(caps | num);
        locked |= if on & bwwm::CAPS_LOCK != 0 { caps } else { 0 };
        locked |= if on & bwwm::NUM_LOCK != 0 { num } else { 0 };
        let (held, latched) = (get(xkb::STATE_MODS_DEPRESSED), get(xkb::STATE_MODS_LATCHED));
        let [a, b, c] = LAYOUTS.map(|part| self.xkb.serialize_layout(part));
        self.xkb.update_mask(held, latched, locked, a, b, c);
    }

    pub fn modifiers(&self) -> [u32; 4] {
        let mods = |kind| self.xkb.serialize_mods(kind);
        [
            mods(xkb::STATE_MODS_DEPRESSED),
            mods(xkb::STATE_MODS_LATCHED),
            mods(xkb::STATE_MODS_LOCKED),
            self.xkb.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE),
        ]
    }
}

pub fn same_client(a: &impl Resource, b: &WlSurface) -> bool {
    a.id().same_client_as(&b.id())
}

pub fn frame(p: &WlPointer) {
    if p.version() >= 5 {
        p.frame();
    }
}

impl State {
    pub fn serial(&mut self) -> u32 {
        self.seat.last_serial = self.seat.last_serial.wrapping_add(1);
        self.seat.last_serial
    }

    pub fn keyboard_client(&self) -> Option<Client> {
        self.surfaces.get(&self.seat.keyboard_on?)?.resource.client()
    }

    pub fn has_focus(&self, id: Id) -> bool {
        self.seat.focus == Some(id)
    }

    fn keyboards_on(&self, surface: &WlSurface) -> impl Iterator<Item = &WlKeyboard> {
        let surface = surface.clone();
        self.seat.keyboards.iter().filter(move |k| k.is_alive() && same_client(*k, &surface))
    }

    /// Those of the app that has the keyboard.
    pub fn keyboards_in_use(&self) -> impl Iterator<Item = &WlKeyboard> {
        let on = self.seat.keyboard_on.and_then(|id| self.surfaces.get(&id));
        on.into_iter().flat_map(|s| self.keyboards_on(&s.resource))
    }

    /// Our modifiers are different now.
    fn new_modifiers(&mut self) {
        if !self.modifiers_for_method() {
            self.use_own_keyboard(true);
        }
    }

    pub fn send_modifiers(&mut self) {
        let serial = self.serial();
        let [depressed, latched, locked, group] = self.seat.modifiers();
        self.keyboards_in_use().for_each(|k| k.modifiers(serial, depressed, latched, locked, group));
    }

    pub fn set_focus(&mut self, id: Id, focused: bool) {
        if focused {
            self.seat.focus = Some(id);
        } else if self.seat.focus == Some(id) {
            self.seat.focus = None;
        }
        if self.seat.focus.is_none() {
            // Their release will go to someone else.
            self.method_loses_keys();
            for code in std::mem::take(&mut self.seat.held) {
                self.seat.turn(code, false);
            }
        }
        self.update_keyboard();
    }

    /// Move the keyboard to the surface that should have it now.
    pub fn update_keyboard(&mut self) {
        let target = self.seat.focus.map(|f| self.grabbing_popup(f).unwrap_or(f));
        let target = target.filter(|t| self.surfaces.contains_key(t));
        let old = self.seat.keyboard_on;
        if target == old {
            return;
        }
        let before = self.keyboard_client().map(|c| c.id());
        if let Some(old) = old {
            self.typing_leaves(old);
        }
        let serial = self.serial();
        if let Some(s) = old.and_then(|id| self.surfaces.get(&id)) {
            self.keyboards_on(&s.resource).for_each(|k| k.leave(serial, &s.resource));
        }
        self.seat.keyboard_on = target;
        keep_alive(&mut self.seat.keyboards);
        // Before entering, as the protocol wants.
        if self.keyboard_client().map(|c| c.id()) != before {
            self.offer_clipboard();
        }
        if let Some(s) = target.and_then(|id| self.surfaces.get(&id)) {
            self.keyboards_on(&s.resource).for_each(|k| k.enter(serial, &s.resource, vec![]));
            self.send_modifiers();
            self.typing_enters(target.unwrap_or_default());
        }
    }

    /// The surface that gets keys.
    pub fn keyboard_on(&self) -> Option<Id> {
        self.seat.keyboard_on
    }

    pub fn key(&mut self, code: u32, pressed: bool) {
        // Skip releases of keys that were pressed elsewhere.
        if if pressed { !self.seat.held.insert(code) } else { !self.seat.held.remove(&code) } {
            return;
        }
        if !self.key_for_method(code, pressed) {
            if self.uses_virtual_keyboard() {
                self.use_own_keyboard(true);
            }
            let (serial, time) = (self.serial(), self.time());
            let state = if pressed { KeyState::Pressed } else { KeyState::Released };
            self.keyboards_in_use().for_each(|k| k.key(serial, time, code, state));
        }
        let before = self.seat.modifiers();
        self.seat.turn(code, pressed);
        if self.seat.modifiers() != before {
            self.new_modifiers();
        }
    }

    pub fn set_locks(&mut self, on: u32) {
        let before = self.seat.modifiers();
        self.seat.set_locks(on);
        if self.seat.modifiers() != before {
            self.new_modifiers();
        }
    }

    /// A modifier that was already down when we got the focus.
    pub fn key_held(&mut self, code: u32) {
        if self.seat.held.insert(code) {
            self.seat.turn(code, true);
            self.new_modifiers();
        }
    }

    fn pointers_on(&self, id: Id) -> (Option<&WlSurface>, Vec<&WlPointer>) {
        let Some(s) = self.surfaces.get(&id).map(|s| &s.resource) else { return (None, vec![]) };
        (Some(s), self.seat.pointers.iter().filter(|p| p.is_alive() && same_client(*p, s)).collect())
    }

    /// The pointer is at this point of a window's pixels.
    pub fn pointer_moved(&mut self, window: Id, x: i32, y: i32) {
        let Some(w) = self.windows.get(&window) else { return };
        let (x, y) = (x + w.area.x, y + w.area.y);
        self.seat.pointed = Some((window, (x, y), w.corner()));
        self.point(window, x, y);
    }

    /// Something may have moved to or from under the pointer in this window, while that stays where it is.
    pub fn point_again(&mut self, window: Id) {
        let Some((on, (x, y), corner)) = self.seat.pointed.filter(|p| p.0 == window) else { return };
        // While a button is held, apps that move what is under the pointer would only hear of what they did.
        if !self.seat.buttons.is_empty() || self.seat.on_bar.is_some() {
            return;
        }
        let Some(w) = self.windows.get(&on) else { return };
        // The compositor keeps the corner in its place.
        let new = w.corner();
        self.point(on, x.saturating_add(new.0 - corner.0), y.saturating_add(new.1 - corner.1));
    }

    fn point(&mut self, window: Id, x: i32, y: i32) {
        if self.seat.buttons.is_empty() {
            if self.point_at_bar(window, x, y) {
                return self.leave_pointer();
            }
            self.leave_bar();
        }
        let parts = self.parts(window);
        // While a button is held, everything goes where it was pressed.
        let held = self.seat.pointer_on.filter(|_| !self.seat.buttons.is_empty());
        let target = parts
            .iter()
            .rev()
            .map(|(id, dx, dy)| {
                let offset = self.content_offset(*id);
                (*id, x.saturating_sub(*dx).saturating_add(offset.0), y.saturating_sub(*dy).saturating_add(offset.1))
            })
            .find(|(id, x, y)| held.map_or_else(|| self.takes(*id, *x, *y), |(h, ..)| h == *id));
        let old = self.seat.pointer_on;
        if target == old {
            return;
        }
        if target.map(|t| t.0) != old.map(|o| o.0) {
            self.leave_pointer();
            self.seat.pointer_on = target;
            let serial = self.serial();
            let Some((id, x, y)) = target else { return };
            self.seat.entered = Some(serial);
            if let (Some(s), pointers) = self.pointers_on(id) {
                for p in pointers {
                    p.enter(serial, s, x as f64, y as f64);
                    frame(p);
                }
            }
        } else {
            self.seat.pointer_on = target;
            if self.may_tell() {
                self.tell_position();
            }
        }
    }

    /// The app that the pointer is on, if it can be asked.
    fn told(&mut self) -> Option<&mut Told> {
        let on = &self.surfaces.get(&self.seat.pointer_on?.0)?.resource;
        self.seat.told.iter_mut().find(|t| t.base.is_alive() && same_client(&t.base, on))
    }

    pub fn pointer_surface(&self) -> Option<ObjectId> {
        self.seat.pointer_on.and_then(|on| self.surfaces.get(&on.0)).map(|s| s.resource.id())
    }

    /// Whether an app keeps up with the pointer. Asks it from time to time.
    pub fn may_tell(&mut self) -> bool {
        let serial = self.serial();
        let Some(t) = self.told() else { return true };
        t.moves += 1;
        if t.moves >= MOVES && t.asked.is_none() {
            t.asked = Some(serial);
            t.base.ping(serial);
        }
        t.behind = t.moves > 2 * MOVES;
        !t.behind
    }

    fn tell_position(&mut self) {
        let Some((id, x, y)) = self.seat.pointer_on else { return };
        let time = self.time();
        for p in self.pointers_on(id).1 {
            p.motion(time, x as f64, y as f64);
            frame(p);
        }
        if let Some(t) = self.told() {
            t.behind = false;
        }
    }

    /// Tell the app where the pointer is, if it doesn't know.
    pub fn catch_up(&mut self) {
        if self.told().is_some_and(|t| t.behind) {
            self.tell_motion();
            self.tell_gesture();
            self.tell_position();
        }
    }

    pub fn can_ask(&mut self, base: XdgWmBase) {
        self.seat.told.retain(|t| t.base.is_alive());
        self.seat.told.push(Told { base, moves: 0, asked: None, behind: false });
    }

    pub fn answered(&mut self, base: &XdgWmBase, serial: u32) {
        if let Some(t) = self.seat.told.iter_mut().find(|t| t.base == *base && t.asked == Some(serial)) {
            (t.moves, t.asked) = (0, None);
            self.catch_up();
        }
    }

    fn leave_pointer(&mut self) {
        let Some((id, ..)) = self.seat.pointer_on.take() else { return };
        self.holding.owed = Default::default();
        self.cursor = None;
        let serial = self.serial();
        if let (Some(s), pointers) = self.pointers_on(id) {
            for p in pointers {
                p.leave(serial, s);
                frame(p);
            }
        }
    }

    pub fn pointer_left(&mut self) {
        // The compositor only takes the pointer away from a held button when it
        // starts a move or resize. The release won't come.
        self.seat.buttons.clear();
        self.seat.pointed = None;
        self.leave_bar();
        self.leave_pointer();
    }

    /// This window isn't shown any more.
    pub fn pointer_without(&mut self, window: Id) {
        self.seat.pointed.take_if(|p| p.0 == window);
        // The release of a button that is down still goes there.
        if self.seat.buttons.is_empty() && self.seat.pointer_on.is_some_and(|on| self.root(on.0) == window) {
            self.leave_pointer();
        }
    }

    pub fn button(&mut self, button: u32, pressed: bool) {
        if self.seat.on_bar.is_some() {
            return self.press_bar(button, pressed);
        }
        // evdev codes for left, middle and right.
        let Some(code) = [0x110, 0x112, 0x111].get(button.wrapping_sub(1) as usize).copied() else { return };
        if if pressed { !self.seat.buttons.insert(code) } else { !self.seat.buttons.remove(&code) } {
            return;
        }
        self.catch_up();
        let (serial, time) = (self.serial(), self.time());
        let state = if pressed { ButtonState::Pressed } else { ButtonState::Released };
        let Some((id, ..)) = self.seat.pointer_on else { return };
        for p in self.pointers_on(id).1 {
            p.button(serial, time, code, state);
            frame(p);
        }
        // Closed while the button was down
        let root = self.root(id);
        if self.windows.get(&root).is_some_and(|w| !w.is_shown()) {
            self.pointer_without(root);
        }
    }

    pub fn scroll(&mut self, x: i32, y: i32) {
        self.catch_up();
        let time = self.time();
        let Some((id, ..)) = self.seat.pointer_on else { return };
        for p in self.pointers_on(id).1 {
            if p.version() >= 5 {
                p.axis_source(AxisSource::Wheel);
            }
            for (axis, amount) in [(Axis::VerticalScroll, y), (Axis::HorizontalScroll, x)] {
                if amount == 0 {
                    continue;
                }
                if p.version() >= 5 && amount % 120 == 0 {
                    p.axis_discrete(axis, amount / 120);
                }
                p.axis(time, axis, amount as f64 / 8.0);
            }
            frame(p);
        }
    }

    /// Whether the pointer is on a surface of this app. Only that one may say
    /// what it looks like.
    pub fn pointer_belongs_to(&self, p: &WlPointer) -> bool {
        self.seat.pointer_on.and_then(|on| self.surfaces.get(&on.0)).is_some_and(|s| same_client(p, &s.resource))
    }

    /// Whether the user is pressing a button on a surface of this app.
    pub fn is_pressed_by(&self, id: Id, client: &Client) -> bool {
        let theirs =
            |id: Id| self.surfaces.get(&id).and_then(|s| s.resource.client()).is_some_and(|c| c.id() == client.id());
        !self.seat.buttons.is_empty() && theirs(id) && self.seat.pointer_on.is_some_and(|on| theirs(on.0))
    }

    /// Forget a surface that no longer exists.
    pub fn surface_gone(&mut self, id: Id) {
        if self.seat.pointer_on.is_some_and(|(p, ..)| p == id) {
            self.seat.pointer_on = None;
            self.seat.buttons.clear();
        }
        if self.seat.focus == Some(id) {
            self.set_focus(id, false);
        }
        self.update_keyboard();
    }
}

pub const GLOBALS: Globals = &[("wl_seat", |d, _| d.create_global::<State, WlSeat, ()>(7, ()))];

impl GlobalDispatch<WlSeat, ()> for State {
    fn bind(_: &mut Self, _: &DisplayHandle, _: &Client, new: New<WlSeat>, _: &(), init: &mut DataInit<'_, Self>) {
        let seat = init.init(new, ());
        seat.capabilities(Capability::Pointer | Capability::Keyboard);
        if seat.version() >= 2 {
            seat.name("seat0".into());
        }
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        seat: &WlSeat,
        request: wl_seat::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_seat::Request::GetPointer { id } => {
                let p = init.init(id, ());
                // The same as for others that this app has.
                let serial = state.seat.entered.unwrap_or(state.seat.last_serial);
                if let Some((id, x, y)) = state.seat.pointer_on {
                    if let Some(s) = state.surfaces.get(&id).filter(|s| same_client(&p, &s.resource)) {
                        p.enter(serial, &s.resource, x as f64, y as f64);
                        frame(&p);
                    }
                }
                keep_alive(&mut state.seat.pointers);
                state.seat.pointers.push(p);
            }
            wl_seat::Request::GetKeyboard { id } => {
                let k = init.init(id, ());
                k.keymap(KeymapFormat::XkbV1, state.seat.keymap.as_fd(), state.seat.keymap_size);
                if k.version() >= 4 {
                    k.repeat_info(REPEAT.0, REPEAT.1);
                }
                let serial = state.serial();
                let on = state.seat.keyboard_on.and_then(|id| state.surfaces.get(&id));
                if let Some(s) = on.filter(|s| same_client(&k, &s.resource)) {
                    k.enter(serial, &s.resource, vec![]);
                    let [depressed, latched, locked, group] = state.seat.modifiers();
                    k.modifiers(serial, depressed, latched, locked, group);
                }
                keep_alive(&mut state.seat.keyboards);
                state.seat.keyboards.push(k);
            }
            wl_seat::Request::GetTouch { .. } => {
                seat.post_error(wl_seat::Error::MissingCapability, "there is no touch screen");
            }
            _ => {}
        }
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        pointer: &WlPointer,
        request: wl_pointer::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let wl_pointer::Request::SetCursor { serial, surface, hotspot_x, hotspot_y } = request {
            state.set_cursor(pointer, surface, (hotspot_x, hotspot_y), serial);
        }
    }
}

impl Dispatch<WlKeyboard, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlKeyboard,
        _: wl_keyboard::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}
