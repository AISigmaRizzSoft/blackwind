// SPDX-License-Identifier: MIT
//! Input methods: programs that make text of what the user types, for languages with more characters than keys.
//!
//! - Apps say where they have a text field, and what is in it (text-input).
//! - The input method hears of the field that is in use, and of the keys. It says what to put there (input-method).
//! - It has windows next to the text, for choosing between characters.
//! - Keys that it doesn't need come back from a virtual keyboard, which on-screen keyboards have, too.
//!
//! All of that is about Wayland apps only. An input method sees what the user types and can type itself, so the user has
//! to allow it.
use crate::earlier::{maybe, object, Globals};
use crate::seat::{same_client, REPEAT};
use crate::surface::{Rect, Role};
use crate::{Id, State};
use bw_abi::keep;
use bwbus::Bus;
use bwos::unix::sealed_file;
use std::collections::BTreeSet;
use std::fs::File;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::FileExt;
use wayland_protocols::wp::text_input::zv3::server::{
    zwp_text_input_manager_v3::{self, ZwpTextInputManagerV3},
    zwp_text_input_v3::{self, ChangeCause, ContentHint, ContentPurpose, ZwpTextInputV3},
};
use wayland_protocols_misc::zwp_input_method_v2::server::{
    zwp_input_method_keyboard_grab_v2::{self, ZwpInputMethodKeyboardGrabV2},
    zwp_input_method_manager_v2::{self, ZwpInputMethodManagerV2},
    zwp_input_method_v2::{self, ZwpInputMethodV2},
    zwp_input_popup_surface_v2::{self, ZwpInputPopupSurfaceV2},
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::server::{
    zwp_virtual_keyboard_manager_v1::{self, ZwpVirtualKeyboardManagerV1},
    zwp_virtual_keyboard_v1::{self, ZwpVirtualKeyboardV1},
};
use wayland_server::backend::ClientId;
use wayland_server::protocol::wl_keyboard::{KeyState, KeymapFormat};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum};
use xkbcommon::xkb;

pub const GLOBALS: Globals = &[
    ("zwp_text_input_manager_v3", |d, _| d.create_global::<State, ZwpTextInputManagerV3, ()>(1, ())),
    ("zwp_input_method_manager_v2", |d, _| d.create_global::<State, ZwpInputMethodManagerV2, ()>(1, ())),
    ("zwp_virtual_keyboard_manager_v1", |d, _| d.create_global::<State, ZwpVirtualKeyboardManagerV1, ()>(1, ())),
];

/// What the user allows. See [`State::may_app`].
const TYPING: &str = "typing";
/// The only error of an input method, for which the library has no name
const ROLE: u32 = 0;
/// Real layouts have about 60 KB.
const LARGEST_KEYMAP: usize = 1 << 20;
/// The highest code of a key that there is
const LAST_KEY: u32 = 0x2ff;

/// What an app says about its text field.
#[derive(Clone, Default, PartialEq)]
struct Field {
    on: bool,
    /// The text around the cursor, where that is in it, and the other end of the selection
    around: Option<(String, i32, i32)>,
    /// Whether the app changed the text, and not the input method
    by_app: bool,
    hint: u32,
    purpose: u32,
    /// The cursor, on the surface
    at: Option<Rect>,
}
keep!(struct Field { on, around, by_app, hint, purpose, at });

/// An app that can have text fields.
struct Input {
    resource: ZwpTextInputV3,
    next: Field,
    now: Field,
    commits: u32,
}
keep!(struct Input { resource with object, next, now, commits });

/// What an input method wants to do to the text.
#[derive(Default)]
struct Edit {
    /// Bytes before and after the cursor
    delete: Option<(u32, u32)>,
    commit: Option<String>,
    /// What isn't certain yet, with the cursor in it
    preedit: Option<(String, i32, i32)>,
}
keep!(struct Edit { delete, commit, preedit });

struct Method {
    resource: ZwpInputMethodV2,
    /// The user was asked about it, or doesn't have to be.
    asked: bool,
    /// The app whose text field it works on
    on: Option<ZwpTextInputV3>,
    told: Field,
    /// How often it was told something, and how often when it got this field.
    count: u32,
    since: u32,
    next: Edit,
    /// Gets the keys.
    grab: Option<ZwpInputMethodKeyboardGrabV2>,
    /// Keys that it saw go down
    down: BTreeSet<u32>,
}
keep!(struct Method { resource with object, asked, on with maybe, told, count, since, next, grab with maybe, down });

struct Keymap {
    file: OwnedFd,
    size: u32,
    /// The same that our keyboard has
    ours: bool,
}
keep!(struct Keymap { file, size, ours });

struct Virtual {
    resource: ZwpVirtualKeyboardV1,
    number: u32,
    /// A new layout, which isn't read before the user allows it to type
    coming: Option<(OwnedFd, u32)>,
    keymap: Option<Keymap>,
    modifiers: [u32; 4],
    /// Keys that are down in the app
    down: BTreeSet<u32>,
}
keep!(struct Virtual { resource with object, number, coming, keymap, modifiers, down });

/// What input methods and virtual keyboards did, in that order, until we ask whether they may.
enum Did {
    Edit(Edit, u32),
    Keymap(u32, OwnedFd, u32),
    Key(u32, u32, bool),
    Modifiers(u32, [u32; 4]),
    Gone(u32),
}
keep!(
    enum Did {
        Edit(edit, serial),
        Keymap(keyboard, file, size),
        Key(keyboard, code, pressed),
        Modifiers(keyboard, modifiers),
        Gone(keyboard),
    }
);

#[derive(Default)]
pub struct Typing {
    inputs: Vec<Input>,
    method: Option<Method>,
    keyboards: Vec<Virtual>,
    last_keyboard: u32,
    /// The one that the app with the keyboard heard from last, if not ours.
    used: Option<u32>,
    did: Vec<Did>,
}
keep!(struct Typing { inputs, method, keyboards, last_keyboard, used, did });

impl Method {
    fn done(&mut self) {
        self.resource.done();
        self.count = self.count.wrapping_add(1);
    }

    /// Say what is different in the text field.
    fn tell(&mut self, field: &Field) {
        if let Some((text, cursor, anchor)) = field.around.clone().filter(|_| field.around != self.told.around) {
            let at = |n: i32| n.max(0) as u32;
            self.resource.surrounding_text(text, at(cursor), at(anchor));
            self.resource.text_change_cause(if field.by_app { ChangeCause::Other } else { ChangeCause::InputMethod });
        }
        if (field.hint, field.purpose) != (self.told.hint, self.told.purpose) {
            let purpose = ContentPurpose::try_from(field.purpose).unwrap_or(ContentPurpose::Normal);
            self.resource.content_type(ContentHint::from_bits_truncate(field.hint), purpose);
        }
        self.told = field.clone();
        self.done();
    }

    fn hears(&self) -> Option<&ZwpInputMethodKeyboardGrabV2> {
        self.grab.as_ref().filter(|g| self.on.is_some() && g.is_alive())
    }
}

impl State {
    /// The text field that is in use.
    fn field(&self) -> Option<&Input> {
        let on = &self.surfaces.get(&self.keyboard_on()?)?.resource;
        self.typing.inputs.iter().rfind(|i| i.now.on && same_client(&i.resource, on))
    }

    /// Another surface has the keyboard, or none.
    pub fn typing_leaves(&mut self, surface: Id) {
        self.use_own_keyboard(false);
        let left = self.surfaces.get(&surface).map(|s| &s.resource);
        for i in self.typing.inputs.iter_mut() {
            if let Some(s) = left.filter(|s| same_client(&i.resource, s)) {
                i.resource.leave(s);
            }
            // It has to say all this again when it comes back.
            (i.now, i.next) = Default::default();
        }
    }

    pub fn typing_enters(&mut self, surface: Id) {
        let Some(s) = self.surfaces.get(&surface).map(|s| &s.resource) else { return };
        self.typing.inputs.iter().filter(|i| same_client(&i.resource, s)).for_each(|i| i.resource.enter(s));
    }

    /// Do what input methods and virtual keyboards want, and tell them what is new.
    pub fn update_typing(&mut self, bus: &mut Bus) {
        let of = |m: &Method| m.resource.client();
        let used = self.field().is_some();
        let method = self.typing.method.as_ref().filter(|m| used || !m.asked).and_then(of);
        let may = method.is_some_and(|client| self.may_app(bus, &client, TYPING));
        for did in std::mem::take(&mut self.typing.did) {
            match did {
                Did::Edit(edit, serial) => self.edit(edit, serial),
                Did::Gone(k) => self.keyboard_gone(k),
                Did::Keymap(k, file, size) => {
                    if let Some(k) = self.keyboard(k) {
                        k.coming = Some((file, size));
                    }
                }
                Did::Key(k, code, pressed) if self.may_press(bus, k) => self.press(k, code, pressed),
                Did::Modifiers(k, modifiers) if self.may_press(bus, k) => self.hold(k, modifiers),
                _ => {}
            }
        }

        let field = self.field().filter(|_| may).map(|i| (i.resource.clone(), i.now.clone()));
        let Some(m) = &mut self.typing.method else { return };
        m.asked = true;
        let leaves = m.on.is_some() && m.on.as_ref() != field.as_ref().map(|f| &f.0);
        if leaves {
            m.on = None;
            m.resource.deactivate();
            m.done();
        }
        if let Some((resource, field)) = field {
            if m.on.is_none() {
                m.resource.activate();
                (m.on, m.told, m.next) = (Some(resource), Field::default(), Edit::default());
                m.tell(&field);
                m.since = m.count;
            } else if m.told != field {
                m.tell(&field);
            }
        }
        if leaves {
            self.use_own_keyboard(true);
        }
        self.place_popups();
    }

    /// The windows of the input method go next to the text.
    fn place_popups(&mut self) {
        let on = self.typing.method.as_ref().is_some_and(|m| m.on.is_some());
        let at = self.field().filter(|_| on).map(|i| i.now.at);
        let at = at.and_then(|at| Some((self.keyboard_on()?, at)));
        for id in self.method_popups() {
            self.place_popup(id, at);
        }
    }

    fn edit(&mut self, edit: Edit, serial: u32) {
        let Some(m) = &self.typing.method else { return };
        // Something that was meant for another field. If only the text is another one, losing what the user typed would
        // be worse than being a little late.
        if (serial.wrapping_sub(m.since) as i32) < 0 {
            return;
        }
        let Some(i) = m.on.as_ref().and_then(|on| self.typing.inputs.iter().find(|i| i.resource == *on)) else {
            return;
        };
        if !i.now.on {
            return;
        }
        if let Some((text, begin, end)) = edit.preedit.filter(|p| !p.0.is_empty()) {
            i.resource.preedit_string(Some(text), begin, end);
        }
        if let Some((before, after)) = edit.delete {
            i.resource.delete_surrounding_text(before, after);
        }
        if let Some(text) = edit.commit {
            i.resource.commit_string(Some(text));
        }
        i.resource.done(i.commits);
    }

    // Our keyboard

    /// A key for the input method. False if it is for the app.
    pub fn key_for_method(&mut self, code: u32, pressed: bool) -> bool {
        let (serial, time) = (self.serial(), self.time());
        let Some(m) = &mut self.typing.method else { return false };
        let grab = m.hears().cloned();
        // The release goes to whoever knows that it is down.
        if if pressed { grab.is_none() } else { !m.down.remove(&code) } {
            return false;
        }
        if pressed {
            m.down.insert(code);
        }
        if let Some(g) = grab {
            g.key(serial, time, code, if pressed { KeyState::Pressed } else { KeyState::Released });
        }
        true
    }

    /// The releases will go to someone else.
    pub fn method_loses_keys(&mut self) {
        let down = self.typing.method.as_ref().map(|m| m.down.clone()).unwrap_or_default();
        for code in down {
            self.key_for_method(code, false);
        }
    }

    /// Modifiers for the input method. False if they are for the app.
    pub fn modifiers_for_method(&mut self) -> bool {
        let serial = self.serial();
        let [depressed, latched, locked, group] = self.seat.modifiers();
        let Some(g) = self.typing.method.as_ref().and_then(Method::hears) else { return false };
        g.modifiers(serial, depressed, latched, locked, group);
        // It passes them on if it can.
        let theirs = g.client().map(|c| c.id());
        theirs.is_some() && self.typing.keyboards.iter().any(|k| k.resource.client().map(|c| c.id()) == theirs)
    }

    /// The app hears from our keyboard again.
    pub fn use_own_keyboard(&mut self, says_modifiers: bool) {
        let used = self.typing.used.take();
        let keyboard = used.and_then(|n| self.typing.keyboards.iter().find(|k| k.number == n));
        let foreign = keyboard.is_none_or(|k| k.keymap.as_ref().is_none_or(|m| !m.ours));
        for k in self.typing.keyboards.iter_mut() {
            k.down.clear();
        }
        if used.is_some() && foreign {
            let (file, size) = self.seat.keymap();
            self.keyboards_in_use().for_each(|k| k.keymap(KeymapFormat::XkbV1, file, size));
        }
        if says_modifiers {
            self.send_modifiers();
        }
    }

    pub fn uses_virtual_keyboard(&self) -> bool {
        self.typing.used.is_some()
    }

    // Virtual keyboards

    fn keyboard(&mut self, number: u32) -> Option<&mut Virtual> {
        self.typing.keyboards.iter_mut().find(|k| k.number == number)
    }

    fn may_press(&mut self, bus: &mut Bus, number: u32) -> bool {
        let Some(client) = self.keyboard(number).and_then(|k| k.resource.client()) else { return false };
        // Otherwise the user would be asked for nothing.
        self.keyboard_on().is_some() && self.may_app(bus, &client, TYPING)
    }

    /// Apps trust us with these, so it must be a good one that can't change.
    fn check_keymap(&self, file: OwnedFd, size: u32) -> Result<Keymap, String> {
        let bytes = size as usize;
        if !(1..=LARGEST_KEYMAP).contains(&bytes) {
            return Err(format!("it has {bytes} bytes"));
        }
        let file = File::from(file);
        // Others could have us wait forever.
        if !file.metadata().map_err(|e| e.to_string())?.is_file() {
            return Err("it isn't in a file".into());
        }
        let mut text = vec![0; bytes];
        file.read_exact_at(&mut text, 0).map_err(|e| e.to_string())?;
        text.truncate(text.iter().position(|b| *b == 0).unwrap_or(text.len()));
        let text = String::from_utf8(text).map_err(|e| e.to_string())?;
        let ours = self.seat.is_keymap(&text);
        if !ours {
            let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
            let format = xkb::KEYMAP_FORMAT_TEXT_V1;
            xkb::Keymap::new_from_string(&context, text.clone(), format, xkb::KEYMAP_COMPILE_NO_FLAGS)
                .ok_or("it makes no sense")?;
        }
        let text = [text.as_bytes(), &[0]].concat();
        Ok(Keymap { file: sealed_file(&text).map_err(|e| e.to_string())?, size: text.len() as u32, ours })
    }

    /// Have the app hear from this one. False if it can't.
    fn use_keyboard(&mut self, number: u32) -> bool {
        if let Some((file, size)) = self.keyboard(number).and_then(|k| k.coming.take()) {
            let keymap = self.check_keymap(file, size);
            if self.typing.used == Some(number) {
                self.use_own_keyboard(true);
            }
            let Some(k) = self.keyboard(number) else { return false };
            match keymap {
                Ok(keymap) => k.keymap = Some(keymap),
                Err(why) => {
                    let why = format!("the layout can't be used: {why}");
                    k.resource.post_error(zwp_virtual_keyboard_v1::Error::NoKeymap, why);
                    return false;
                }
            }
        }
        let used = self.typing.used;
        if used != Some(number) {
            let find = |n: u32| self.typing.keyboards.iter().find(|k| k.number == n);
            let was_ours = used.is_none_or(|n| find(n).is_some_and(|k| k.keymap.as_ref().is_some_and(|m| m.ours)));
            let Some(keymap) = find(number).and_then(|k| k.keymap.as_ref()) else { return false };
            if !(was_ours && keymap.ours) {
                let (file, size) = (keymap.file.as_fd(), keymap.size);
                self.keyboards_in_use().for_each(|k| k.keymap(KeymapFormat::XkbV1, file, size));
            }
            self.typing.used = Some(number);
            self.send_virtual_modifiers(number);
        }
        true
    }

    fn send_virtual_modifiers(&mut self, number: u32) {
        let serial = self.serial();
        let Some([depressed, latched, locked, group]) = self.keyboard(number).map(|k| k.modifiers) else { return };
        self.keyboards_in_use().for_each(|k| k.modifiers(serial, depressed, latched, locked, group));
    }

    fn press(&mut self, number: u32, code: u32, pressed: bool) {
        if !self.use_keyboard(number) {
            return;
        }
        let (serial, time) = (self.serial(), self.time());
        let Some(k) = self.keyboard(number) else { return };
        if if pressed { !k.down.insert(code) } else { !k.down.remove(&code) } {
            return;
        }
        let state = if pressed { KeyState::Pressed } else { KeyState::Released };
        self.keyboards_in_use().for_each(|k| k.key(serial, time, code, state));
    }

    fn hold(&mut self, number: u32, modifiers: [u32; 4]) {
        let Some(k) = self.keyboard(number) else { return };
        k.modifiers = modifiers;
        // This says them too, if the app heard from another one last.
        let is_new = self.typing.used != Some(number);
        if self.use_keyboard(number) && !is_new {
            self.send_virtual_modifiers(number);
        }
    }

    fn keyboard_gone(&mut self, number: u32) {
        let down = self.keyboard(number).map(|k| k.down.clone()).unwrap_or_default();
        down.into_iter().for_each(|code| self.press(number, code, false));
        if self.typing.used == Some(number) {
            self.use_own_keyboard(true);
        }
        self.typing.keyboards.retain(|k| k.number != number);
    }
}

macro_rules! managers {
    ($($kind:ident),*) => {
        $(impl GlobalDispatch<$kind, ()> for State {
            fn bind(
                _: &mut Self,
                _: &DisplayHandle,
                _: &Client,
                new: New<$kind>,
                _: &(),
                init: &mut DataInit<'_, Self>,
            ) {
                init.init(new, ());
            }
        })*
    };
}
managers!(ZwpTextInputManagerV3, ZwpInputMethodManagerV2, ZwpVirtualKeyboardManagerV1);

impl Dispatch<ZwpTextInputManagerV3, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwpTextInputManagerV3,
        request: zwp_text_input_manager_v3::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_text_input_manager_v3::Request::GetTextInput { id, .. } = request {
            let resource = init.init(id, ());
            let on = state.keyboard_on().and_then(|id| state.surfaces.get(&id));
            if let Some(s) = on.filter(|s| same_client(&resource, &s.resource)) {
                resource.enter(&s.resource);
            }
            let (next, now) = Default::default();
            state.typing.inputs.push(Input { resource, next, now, commits: 0 });
        }
    }
}

impl Dispatch<ZwpTextInputV3, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &ZwpTextInputV3,
        request: zwp_text_input_v3::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use zwp_text_input_v3::Request::*;
        let on = state.keyboard_on().and_then(|id| state.surfaces.get(&id));
        let in_use = on.is_some_and(|s| same_client(resource, &s.resource));
        let Some(i) = state.typing.inputs.iter_mut().find(|i| i.resource == *resource) else { return };
        match request {
            Enable => i.next = Field { on: true, ..Field::default() },
            Disable => i.next = Field::default(),
            SetSurroundingText { text, cursor, anchor } => i.next.around = Some((text, cursor, anchor)),
            SetTextChangeCause { cause } => i.next.by_app = cause == WEnum::Value(ChangeCause::Other),
            SetContentType { hint, purpose } => {
                i.next.hint = hint.into_result().map_or(0, |h| h.bits());
                i.next.purpose = purpose.into_result().map_or(0, |p| p as u32);
            }
            SetCursorRectangle { x, y, width: w, height: h } => {
                i.next.at = Some(Rect { x, y, w: w.max(0), h: h.max(0) })
            }
            Commit => {
                i.commits = i.commits.wrapping_add(1);
                // Late news from an app that has just lost the keyboard don't count.
                if in_use {
                    i.now = i.next.clone();
                }
                i.next.by_app = false;
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &ZwpTextInputV3, _: &()) {
        state.typing.inputs.retain(|i| i.resource != *resource);
    }
}

impl Dispatch<ZwpInputMethodManagerV2, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwpInputMethodManagerV2,
        request: zwp_input_method_manager_v2::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_input_method_manager_v2::Request::GetInputMethod { input_method, .. } = request {
            let resource = init.init(input_method, ());
            if state.typing.method.is_some() {
                return resource.unavailable();
            }
            state.typing.method = Some(Method {
                resource,
                asked: false,
                on: None,
                told: Field::default(),
                count: 0,
                since: 0,
                next: Edit::default(),
                grab: None,
                down: BTreeSet::new(),
            });
        }
    }
}

impl Dispatch<ZwpInputMethodV2, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &ZwpInputMethodV2,
        request: zwp_input_method_v2::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use zwp_input_method_v2::Request::*;
        // There may be others that were told to go.
        let keymap = state.seat.keymap();
        let modifiers = state.seat.modifiers();
        let m = state.typing.method.as_mut().filter(|m| m.resource == *resource);
        match request {
            GetInputPopupSurface { id, surface } => {
                let n = surface.data::<Id>().copied().unwrap_or(0);
                let is_ours = m.is_some();
                let popup = init.init(id, n);
                let taken = state.windows.contains_key(&n);
                match state.surfaces.get_mut(&n).map(|s| &mut s.role) {
                    Some(role @ (Role::None | Role::Window)) if !taken => *role = Role::Window,
                    _ => return resource.post_error(ROLE, "surface already has a role"),
                }
                if is_ours {
                    state.add_popup(n, popup);
                }
            }
            GrabKeyboard { keyboard } => {
                let grab = init.init(keyboard, ());
                grab.keymap(KeymapFormat::XkbV1, keymap.0, keymap.1);
                grab.repeat_info(REPEAT.0, REPEAT.1);
                if let Some(m) = m {
                    let [depressed, latched, locked, group] = modifiers;
                    grab.modifiers(0, depressed, latched, locked, group);
                    m.grab = Some(grab);
                }
            }
            CommitString { text } => {
                if let Some(m) = m {
                    m.next.commit = Some(text);
                }
            }
            SetPreeditString { text, cursor_begin, cursor_end } => {
                if let Some(m) = m {
                    m.next.preedit = Some((text, cursor_begin, cursor_end));
                }
            }
            DeleteSurroundingText { before_length, after_length } => {
                if let Some(m) = m {
                    m.next.delete = Some((before_length, after_length));
                }
            }
            Commit { serial } => {
                if let Some(edit) = m.map(|m| std::mem::take(&mut m.next)) {
                    state.typing.did.push(Did::Edit(edit, serial));
                }
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &ZwpInputMethodV2, _: &()) {
        let Some(m) = state.typing.method.take_if(|m| m.resource == *resource) else { return };
        // What wasn't certain yet goes away.
        if let Some(i) = m.on.and_then(|on| state.typing.inputs.iter().find(|i| i.resource == on)) {
            i.resource.done(i.commits);
        }
        state.use_own_keyboard(true);
        state.place_popups();
    }
}

impl Dispatch<ZwpInputMethodKeyboardGrabV2, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpInputMethodKeyboardGrabV2,
        _: zwp_input_method_keyboard_grab_v2::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &ZwpInputMethodKeyboardGrabV2, _: &()) {
        let Some(m) = &mut state.typing.method else { return };
        if m.grab.take_if(|g| *g == *resource).is_some() {
            state.use_own_keyboard(true);
        }
    }
}

impl Dispatch<ZwpInputPopupSurfaceV2, Id> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpInputPopupSurfaceV2,
        _: zwp_input_popup_surface_v2::Request,
        _: &Id,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &ZwpInputPopupSurfaceV2, id: &Id) {
        state.remove_popup(*id, resource);
    }
}

impl Dispatch<ZwpVirtualKeyboardManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwpVirtualKeyboardManagerV1,
        request: zwp_virtual_keyboard_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_virtual_keyboard_manager_v1::Request::CreateVirtualKeyboard { id, .. } = request {
            state.typing.last_keyboard += 1;
            let number = state.typing.last_keyboard;
            let resource = init.init(id, number);
            state.typing.keyboards.push(Virtual {
                resource,
                number,
                coming: None,
                keymap: None,
                modifiers: [0; 4],
                down: BTreeSet::new(),
            });
        }
    }
}

impl Dispatch<ZwpVirtualKeyboardV1, u32> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &ZwpVirtualKeyboardV1,
        request: zwp_virtual_keyboard_v1::Request,
        number: &u32,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use zwp_virtual_keyboard_v1::{Error, Request::*};
        let (k, has_keymap) = (*number, |s: &State| {
            let coming = s.typing.did.iter().any(|d| matches!(d, Did::Keymap(k, ..) if k == number));
            coming
                || s.typing.keyboards.iter().any(|k| k.number == *number && (k.keymap.is_some() || k.coming.is_some()))
        });
        match request {
            // The other format is for keyboards without one, of which there are none.
            Keymap { fd, size, .. } => state.typing.did.push(Did::Keymap(k, fd, size)),
            Key { .. } | Modifiers { .. } if !has_keymap(state) => {
                resource.post_error(Error::NoKeymap, "there is no layout yet");
            }
            Key { key, state: down, .. } if key <= LAST_KEY => state.typing.did.push(Did::Key(k, key, down == 1)),
            Modifiers { mods_depressed, mods_latched, mods_locked, group } => {
                state.typing.did.push(Did::Modifiers(k, [mods_depressed, mods_latched, mods_locked, group]))
            }
            _ => {}
        }
    }

    // It may have typed something just before.
    fn destroyed(state: &mut Self, _: ClientId, _: &ZwpVirtualKeyboardV1, number: &u32) {
        state.typing.did.push(Did::Gone(*number));
    }
}
