// SPDX-License-Identifier: MIT
//! idle-inhibit: apps that show a film keep the screen from locking. It counts
//! only while the user can see the window, which is up to the compositor.
use crate::earlier::Globals;
use crate::{Id, State};
use bwbus::Bus;
use std::collections::BTreeSet;
use wayland_protocols::wp::idle_inhibit::zv1::server::{
    zwp_idle_inhibit_manager_v1::{self, ZwpIdleInhibitManagerV1},
    zwp_idle_inhibitor_v1::{self, ZwpIdleInhibitorV1},
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

pub const GLOBALS: Globals =
    &[("zwp_idle_inhibit_manager_v1", |d, _| d.create_global::<State, ZwpIdleInhibitManagerV1, ()>(1, ()))];

#[derive(Default)]
pub struct Awake {
    /// The surface of each inhibitor. It may be gone.
    surfaces: Vec<Id>,
    /// The windows that the compositor knows of.
    slots: BTreeSet<u32>,
}
bw_abi::keep!(struct Awake { surfaces, slots });

impl State {
    /// The window that a surface is in, if both are shown.
    fn window_showing(&self, id: Id) -> Option<u32> {
        self.surfaces.get(&id)?.content.as_ref()?;
        self.windows.get(&self.root(id))?.shown_slot().map(|s| s as u32)
    }

    /// Tell the compositor which windows keep the screen from locking now.
    pub fn update_awake(&mut self, bus: &mut Bus) {
        let surfaces: Vec<(Id, u32)> =
            self.awake.surfaces.iter().filter_map(|id| Some((*id, self.window_showing(*id)?))).collect();
        let allowed = surfaces.into_iter().filter(|(id, _)| self.may(bus, *id, "awake"));
        let wanted: BTreeSet<u32> = allowed.map(|(_, slot)| slot).collect();
        let changed: Vec<u32> = wanted.symmetric_difference(&self.awake.slots).copied().collect();
        for slot in changed {
            let on = wanted.contains(&slot);
            let r = self.compositor.stay_awake(slot as usize, on);
            // An older compositor doesn't know this, but may be replaced by one that does.
            if on && matches!(r, Ok(true)) {
                self.awake.slots.insert(slot);
            } else {
                self.awake.slots.remove(&slot);
            }
            self.sent(r.map(drop));
        }
    }

    /// Another window may come there.
    pub fn slot_sleeps(&mut self, slot: u32) {
        self.awake.slots.remove(&slot);
    }
}

impl GlobalDispatch<ZwpIdleInhibitManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<ZwpIdleInhibitManagerV1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(new, ());
    }
}

impl Dispatch<ZwpIdleInhibitManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwpIdleInhibitManagerV1,
        request: zwp_idle_inhibit_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_idle_inhibit_manager_v1::Request::CreateInhibitor { id, surface } = request {
            // No surface has the number 0.
            let of = surface.data::<Id>().copied().unwrap_or(0);
            init.init(id, of);
            state.awake.surfaces.push(of);
        }
    }
}

/// Knows its surface.
impl Dispatch<ZwpIdleInhibitorV1, Id> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpIdleInhibitorV1,
        _: zwp_idle_inhibitor_v1::Request,
        _: &Id,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    // Also if the app is gone without a word.
    fn destroyed(state: &mut Self, _: ClientId, _: &ZwpIdleInhibitorV1, of: &Id) {
        let one = state.awake.surfaces.iter().position(|id| id == of);
        one.map(|i| state.awake.surfaces.swap_remove(i));
    }
}
