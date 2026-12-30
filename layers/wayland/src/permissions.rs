// SPDX-License-Identifier: MIT
//! What apps only get if the user allows it. The rules are systemb's, see [`Permits`].
use crate::{App, Id, State};
use bwbus::{Bus, May, Permits};
use std::os::fd::OwnedFd;
use wayland_server::{Client, Resource};

/// One app can have as many open.
const MOST_WAITING: usize = 64;

/// A tool without a window wants to read the clipboard.
struct Paste {
    app: u32,
    process: u32,
    offer: u32,
    format: String,
    to: OwnedFd,
}
bw_abi::keep!(struct Paste { app, process, offer, format, to });

#[derive(Default)]
pub struct Permissions {
    permits: Permits,
    pastes: Vec<Paste>,
}
bw_abi::keep!(struct Permissions { permits, pastes });

impl State {
    fn process_of(&self, client: &Client) -> u32 {
        client.get_credentials(&self.display).map_or(0, |c| c.pid as u32)
    }

    pub fn permissions_told(&mut self, call: &bwbus::Call) -> bool {
        self.permissions.permits.told(call)
    }

    /// Whether the app with this surface may do something. Not while the user is still being asked.
    pub fn may(&mut self, bus: &mut Bus, surface: Id, what: &str) -> bool {
        let Some(client) = self.surfaces.get(&surface).and_then(|s| s.resource.client()) else { return false };
        self.may_app(bus, &client, what)
    }

    pub fn may_app(&mut self, bus: &mut Bus, client: &Client, what: &str) -> bool {
        let (app, process) = (App::on(client).number, self.process_of(client));
        let answer = self.permissions.permits.may(bus, app, process, what);
        answer.map_err(|e| self.sent(Err(e))).is_ok_and(|a| a == May::Yes)
    }

    /// Reading the clipboard without being the app that the user is in.
    pub fn receive_unseen(&mut self, client: &Client, offer: u32, format: String, to: OwnedFd) {
        let (app, process) = (App::on(client).number, self.process_of(client));
        // One that was started from there isn't unseen, such as `wl-paste` in a terminal.
        let used = self.keyboard_client().map(|c| self.process_of(&c)).filter(|p| *p != 0);
        if used.is_some_and(|u| u == process || bwos::starters_of(process).contains(&u)) {
            return self.receive(offer, &format, to);
        }
        if self.permissions.pastes.iter().filter(|p| p.app == app).count() < MOST_WAITING {
            self.permissions.pastes.push(Paste { app, process, offer, format, to });
        }
        // Otherwise it gets nothing, as closing this says.
    }

    /// Give those what they want for whom the user has decided.
    pub fn paste_allowed(&mut self, bus: &mut Bus) {
        for p in std::mem::take(&mut self.permissions.pastes) {
            match self.permissions.permits.may(bus, p.app, p.process, "clipboard") {
                Ok(May::Yes) => self.receive(p.offer, &p.format, p.to),
                Ok(May::Wait) => self.permissions.pastes.push(p),
                Ok(May::No) => {}
                Err(e) => return self.sent(Err(e)),
            }
        }
    }
}
