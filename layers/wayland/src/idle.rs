// SPDX-License-Identifier: MIT
//! ext-idle-notify: apps that want to know when the user is away, such as swayidle or a chat. The compositor tells us
//! when the user did something with any app, and whether something keeps the screen from locking.
use crate::earlier::{object, Globals};
use crate::State;
use std::time::{Duration, Instant};
use wayland_protocols::ext::idle_notify::v1::server::{
    ext_idle_notification_v1::{self, ExtIdleNotificationV1},
    ext_idle_notifier_v1::{self, ExtIdleNotifierV1},
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

pub const GLOBALS: Globals = &[("ext_idle_notifier_v1", |d, _| d.create_global::<State, ExtIdleNotifierV1, ()>(2, ()))];

/// We hear of a use up to about this much later, so nothing shorter can be told apart.
const SHORTEST: Duration = Duration::from_secs(1);

/// What an app waits for.
pub struct Notice {
    resource: ExtIdleNotificationV1,
    after: Duration,
    since: Instant,
    /// Films and the like don't matter.
    only_input: bool,
    idle: bool,
}
bw_abi::keep!(struct Notice { resource with object, after, since, only_input, idle });

pub struct Idle {
    notices: Vec<Notice>,
    /// The compositor tells us.
    asked: bool,
    /// When the user last did something.
    used: Instant,
    /// Something keeps the screen from locking.
    awake: bool,
    /// When that was last over.
    freed: Instant,
}
bw_abi::keep!(struct Idle { notices, asked, used, awake, freed });

impl Default for Idle {
    fn default() -> Idle {
        let now = Instant::now();
        Idle { notices: vec![], asked: false, used: now, awake: false, freed: now }
    }
}

impl Idle {
    /// When this is over if nothing happens. None is never.
    fn ends(&self, n: &Notice) -> Option<Instant> {
        match n.only_input {
            true => Some(n.since.max(self.used) + n.after),
            false => (!self.awake).then(|| n.since.max(self.used).max(self.freed) + n.after),
        }
    }

    /// How long nothing has to be told.
    pub fn patience(&self) -> Option<Duration> {
        let next = self.notices.iter().filter(|n| self.asked && !n.idle).filter_map(|n| self.ends(n)).min();
        next.map(|at| at.saturating_duration_since(Instant::now()))
    }
}

impl State {
    pub fn was_used(&mut self, ago: u32, awake: bool) {
        let (now, idle) = (Instant::now(), &mut self.idle);
        idle.used = idle.used.max(now.checked_sub(Duration::from_millis(ago.into())).unwrap_or(idle.used));
        if idle.awake && !awake {
            idle.freed = now;
        }
        idle.awake = awake;
    }

    /// Tell apps what is different now.
    pub fn update_idle(&mut self) {
        // Without the compositor's help, we would take a user of other apps for one that is away.
        if self.idle.notices.is_empty() || !self.idle.asked {
            return;
        }
        let now = Instant::now();
        let mut notices = std::mem::take(&mut self.idle.notices);
        for n in &mut notices {
            let idle = self.idle.ends(n).is_some_and(|at| at <= now);
            if idle != n.idle {
                n.idle = idle;
                if idle {
                    n.resource.idled()
                } else {
                    n.resource.resumed()
                }
            }
        }
        self.idle.notices = notices;
    }

    fn watch_use(&mut self) {
        if !self.idle.asked {
            let r = self.compositor.watch_use(true);
            self.idle.asked = matches!(r, Ok(true));
            self.sent(r.map(drop));
        }
    }
}

impl GlobalDispatch<ExtIdleNotifierV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<ExtIdleNotifierV1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(new, ());
    }
}

impl Dispatch<ExtIdleNotifierV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ExtIdleNotifierV1,
        request: ext_idle_notifier_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use ext_idle_notifier_v1::Request::*;
        // There is only one seat.
        let (id, timeout, only_input) = match request {
            GetIdleNotification { id, timeout, .. } => (id, timeout, false),
            GetInputIdleNotification { id, timeout, .. } => (id, timeout, true),
            _ => return,
        };
        let after = Duration::from_millis(timeout.into()).max(SHORTEST);
        let notice = Notice { resource: init.init(id, ()), after, since: Instant::now(), only_input, idle: false };
        state.idle.notices.push(notice);
        state.watch_use();
    }
}

impl Dispatch<ExtIdleNotificationV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ExtIdleNotificationV1,
        _: ext_idle_notification_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    // Also if the app is gone without a word.
    fn destroyed(state: &mut Self, _: ClientId, resource: &ExtIdleNotificationV1, _: &()) {
        state.idle.notices.retain(|n| n.resource.id() != resource.id());
    }
}
