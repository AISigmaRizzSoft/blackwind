// SPDX-License-Identifier: MIT
//! keyboard-shortcuts-inhibit: apps that want all keys while their window has the keyboard, such as virtual machines and
//! remote desktops. The user can take them back at any time, which the compositor tells us.
use crate::earlier::{object, Globals};
use crate::{Id, State};
use bwbus::Bus;
use std::collections::{BTreeMap, BTreeSet};
use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::server::{
    zwp_keyboard_shortcuts_inhibit_manager_v1::{self, ZwpKeyboardShortcutsInhibitManagerV1},
    zwp_keyboard_shortcuts_inhibitor_v1::{self, ZwpKeyboardShortcutsInhibitorV1},
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

pub const GLOBALS: Globals = &[("zwp_keyboard_shortcuts_inhibit_manager_v1", |d, _| {
    d.create_global::<State, ZwpKeyboardShortcutsInhibitManagerV1, ()>(1, ())
})];

struct Inhibitor {
    resource: ZwpKeyboardShortcutsInhibitorV1,
    /// It may be gone.
    surface: Id,
    /// What the app knows, once it was told.
    told: Option<bool>,
}
bw_abi::keep!(struct Inhibitor { resource with object, surface, told });

#[derive(Default)]
pub struct Keys {
    inhibitors: Vec<Inhibitor>,
    /// The windows that the compositor knows of, and what it said to that.
    slots: BTreeMap<u32, Option<bool>>,
}
bw_abi::keep!(struct Keys { inhibitors, slots });

impl State {
    fn slot_of(&self, id: Id) -> Option<u32> {
        self.windows.get(&id)?.shown_slot().map(|s| s as u32)
    }

    /// Tell the compositor which windows want all keys now, and apps whether they get them.
    pub fn update_keys(&mut self, bus: &mut Bus) {
        if self.keys.inhibitors.is_empty() && self.keys.slots.is_empty() {
            return;
        }
        let shown: Vec<(Id, u32)> =
            self.keys.inhibitors.iter().filter_map(|i| Some((i.surface, self.slot_of(i.surface)?))).collect();
        let allowed = shown.into_iter().filter(|(id, _)| self.may(bus, *id, "keys"));
        let wanted: BTreeSet<u32> = allowed.map(|(_, slot)| slot).collect();
        let known: BTreeSet<u32> = self.keys.slots.keys().copied().collect();
        for slot in wanted.symmetric_difference(&known) {
            let on = wanted.contains(slot);
            let r = self.compositor.take_keys(*slot as usize, on);
            // An older compositor doesn't know this, but may be replaced by one that does.
            if on && matches!(r, Ok(true)) {
                self.keys.slots.insert(*slot, None);
            } else {
                self.keys.slots.remove(slot);
            }
            self.sent(r.map(drop));
        }
        // It begins with the keyboard. After that, only the user changes it.
        let focus = self.keyboard_on();
        let mut inhibitors = std::mem::take(&mut self.keys.inhibitors);
        for i in inhibitors.iter_mut().filter(|i| i.told.is_some() || focus == Some(i.surface)) {
            let now = self.slot_of(i.surface).and_then(|s| *self.keys.slots.get(&s)?);
            if now.is_some() && now != i.told {
                i.told = now;
                match now {
                    Some(true) => i.resource.active(),
                    _ => i.resource.inactive(),
                }
            }
        }
        self.keys.inhibitors = inhibitors;
    }

    /// The compositor says whether a window gets them.
    pub fn takes_keys(&mut self, slot: u32, on: bool) {
        self.keys.slots.entry(slot).and_modify(|s| *s = Some(on));
    }

    /// Another window may come there.
    pub fn slot_without_keys(&mut self, slot: u32) {
        self.keys.slots.remove(&slot);
    }
}

impl GlobalDispatch<ZwpKeyboardShortcutsInhibitManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<ZwpKeyboardShortcutsInhibitManagerV1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(new, ());
    }
}

impl Dispatch<ZwpKeyboardShortcutsInhibitManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        manager: &ZwpKeyboardShortcutsInhibitManagerV1,
        request: zwp_keyboard_shortcuts_inhibit_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use zwp_keyboard_shortcuts_inhibit_manager_v1::{Error, Request::InhibitShortcuts};
        if let InhibitShortcuts { id, surface, .. } = request {
            // No surface has the number 0.
            let surface = surface.data::<Id>().copied().unwrap_or(0);
            let resource = init.init(id, ());
            if state.keys.inhibitors.iter().any(|i| i.surface == surface) {
                return manager.post_error(Error::AlreadyInhibited, "this surface has one already");
            }
            state.keys.inhibitors.push(Inhibitor { resource, surface, told: None });
        }
    }
}

impl Dispatch<ZwpKeyboardShortcutsInhibitorV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpKeyboardShortcutsInhibitorV1,
        _: zwp_keyboard_shortcuts_inhibitor_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    // Also if the app is gone without a word.
    fn destroyed(state: &mut Self, _: ClientId, resource: &ZwpKeyboardShortcutsInhibitorV1, _: &()) {
        state.keys.inhibitors.retain(|i| i.resource.id() != resource.id());
    }
}
