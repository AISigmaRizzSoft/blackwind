// SPDX-License-Identifier: MIT
//! What Linux apps expect of a desktop, as specified by freedesktop.org (XDG): notifications, tray icons, keeping
//! the screen from locking, and the portal with files that the user chooses, pictures of the screen and how apps should
//! look.
//!
//!     bw-xdg
//!
//! These are services on D-Bus. This program gets their names from `bw-dbus`, which has to be `dbus` in the session
//! file, and turns calls to them into calls to our shell. The bus itself knows nothing of them.
mod appearance;
mod apps;
mod awake;
mod files;
mod notifications;
mod portal;
mod tray;

use apps::Apps;
use awake::Awake;
use bwbus::{map, until_session_ends, Bus, Call, HAND_OVER, SYSTEMB};
use bwos::{wait, Wait};
use notifications::Notifications;
use portal::Portal;
use std::io::{ErrorKind, Result};
use std::time::Duration;
use tray::Tray;

const SERVICES: [&str; 4] = [notifications::NAME, tray::NAME, portal::NAME, awake::NAME];
/// How often to look whether the shell is back.
const RETRY: Duration = Duration::from_secs(1);

struct Services {
    apps: Apps,
    notifications: Notifications,
    tray: Tray,
    portal: Portal,
    awake: Awake,
}

/// All that the next version of this program has to know.
struct Whole {
    bus: Bus,
    /// By which systemb has asked for it.
    call: Call,
    services: Services,
}

bw_abi::keep!(struct Services { apps, notifications, tray, portal, awake = Awake::default() });
bw_abi::keep!(struct Whole { bus, call, services });

impl Services {
    /// Do what the messages led to, until there is nothing more.
    fn deliver(&mut self, bus: &mut Bus) -> Result<()> {
        let Services { apps, notifications, tray, portal, awake } = self;
        loop {
            for (from, m) in std::mem::take(&mut apps.calls) {
                if m.path == tray::PATH {
                    tray.call(apps, from, &m);
                } else if portal::is_ours(&m.path) {
                    portal.call(apps, bus, awake, from, &m)?;
                } else if awake::is_ours(&m.path) {
                    awake.call(apps, bus, from, &m)?;
                } else {
                    notifications.call(apps, bus, from, &m)?;
                }
            }
            tray.follow(apps, bus)?;
            portal.follow(apps, bus)?;
            awake.follow(apps, bus)?;
            if apps.calls.is_empty() && apps.answers.is_empty() && apps.heard.is_empty() {
                return apps.flush();
            }
        }
    }
}

fn begin() -> Result<(Bus, Services)> {
    let mut bus = Bus::connect()?;
    let apps = Apps::connect(&mut bus, &SERVICES, &tray::LISTEN)?;
    bus.ready()?;
    let (notifications, tray, portal, awake) = Default::default();
    Ok((bus, Services { apps, notifications, tray, portal, awake }))
}

fn serve(bus: &mut Bus, s: &mut Services) -> Result<Call> {
    loop {
        let mut hands_over = None;
        loop {
            s.deliver(bus)?;
            // The last thing before waiting: some may have come in while we called others.
            let Some(call) = bus.next_call()? else { break };
            if call.member == HAND_OVER && call.from == SYSTEMB {
                hands_over = Some(call);
                continue;
            }
            bus.reply(&call, Ok((map([]), vec![])))?;
            s.notifications.told(&mut s.apps, &call);
            s.tray.told(&mut s.apps, &call);
            s.portal.told(&mut s.apps, &call);
        }
        if let Some(call) = hands_over {
            return Ok(call);
        }
        let again = (s.tray.waits() || s.portal.waits()).then_some(RETRY);
        let again = again.into_iter().chain(s.awake.patience()).min();
        if wait(&[Wait::read(bus.source()), s.apps.wait()], again)?[1] {
            s.apps.receive()?;
        }
    }
}

fn run(earlier: Option<Whole>) -> Result<()> {
    let (mut bus, mut s) = match earlier {
        Some(mut w) => {
            w.bus.took_over(&w.call)?;
            // The version before may have had fewer.
            w.services.apps.add_names(&SERVICES)?;
            (w.bus, w.services)
        }
        None => begin()?,
    };
    loop {
        match serve(&mut bus, &mut s) {
            Ok(call) => {
                let all = Whole { bus, call, services: s };
                all.bus.hand_over(&all.call, &all)?;
                // It didn't work.
                (bus, s) = (all.bus, all.services);
            }
            Err(e) if e.kind() == ErrorKind::ConnectionReset => {
                // At the end of the session, all leave at the same time.
                wait(&[Wait::read(bus.source())], Some(RETRY))?;
                while bus.next_call()?.is_some() {}
                return Err(e);
            }
            Err(e) => return Err(e),
        }
    }
}

fn main() -> Result<()> {
    let earlier = bw_abi::take_over::<Whole>();
    until_session_ends(run(earlier))
}
