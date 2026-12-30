// SPDX-License-Identifier: MIT
//! MIT-SCREEN-SAVER and DPMS: apps that keep the screen from locking or want to
//! know for how long nobody was there. When it locks is up to the user, and
//! nothing here can turn a monitor off. The requests of the core protocol for the
//! same are here too.
use crate::server::*;
use bwbus::{Bus, Call, May, Permits};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};
use x11rb_protocol::protocol::screensaver::*;
use x11rb_protocol::protocol::{dpms, Request as R};

/// There is no screen saver of the server.
const DISABLED: u8 = 3;
/// What apps hear about when the screen saver begins, in seconds. They have to be able to put it back after turning it
/// off, and the real one is for the user to know.
const USUAL_TIMEOUT: u16 = 600;
/// How long the screen stays awake for an app that starts the time over. It is over when the compositor has heard of it.
const RESET: Duration = Duration::from_secs(1);

pub struct Use {
    /// When the user last did something, with any app.
    at: Instant,
    /// The compositor tells us.
    asked: bool,
    /// Apps that keep the screen from locking, and how often they said so.
    holders: BTreeMap<u32, u32>,
    /// The slots of the windows that do so for them.
    awake: BTreeSet<u32>,
    /// Whether the user lets them.
    pub permits: Permits,
    /// Apps that turned the screen saver off with the core protocol.
    off: BTreeSet<u32>,
    /// Those that start the time over, and until when we do that.
    resets: BTreeMap<u32, Instant>,
}
bw_abi::keep!(struct Use { at, asked, holders, awake, permits = Permits::default(), off = BTreeSet::new(), resets = BTreeMap::new() });

impl Default for Use {
    fn default() -> Use {
        Use {
            at: Instant::now(),
            asked: false,
            holders: BTreeMap::new(),
            awake: BTreeSet::new(),
            permits: Permits::default(),
            off: BTreeSet::new(),
            resets: BTreeMap::new(),
        }
    }
}

impl Server {
    /// Milliseconds ago.
    pub fn was_used(&mut self, ago: u32) {
        let now = Instant::now();
        self.used.at = now.checked_sub(Duration::from_millis(ago.into())).unwrap_or(now);
    }

    /// Something came for a window, which is all we know if the compositor is an
    /// older one that doesn't tell us more.
    pub fn hears_input(&mut self) {
        if !self.used.asked {
            self.used.at = Instant::now();
        }
    }

    fn watch_use(&mut self) {
        if !self.used.asked {
            let r = self.display.watch_use(true);
            self.used.asked = matches!(r, Ok(true));
            self.sent(r.map(drop));
        }
    }

    /// Zero turns it off. Any other time is up to the user, and not to an app.
    pub fn set_saver(&mut self, c: u32, timeout: i16) {
        if timeout == 0 {
            self.used.off.insert(c);
        } else {
            self.used.off.remove(&c);
        }
    }

    pub fn saver_timeout(&self, c: u32) -> u16 {
        if self.used.off.iter().any(|o| self.same_app(c, *o)) {
            0
        } else {
            USUAL_TIMEOUT
        }
    }

    pub fn reset_saver(&mut self, c: u32) {
        self.used.resets.insert(c, Instant::now() + RESET);
    }

    /// When the first of those is over.
    pub fn saver_at(&self) -> Option<Instant> {
        self.used.resets.values().min().copied()
    }

    pub fn saver_request(&mut self, c: u32, request: R) -> Res {
        match request {
            R::ScreensaverQueryVersion(_) => {
                // The answer to the next question may take a moment.
                self.watch_use();
                let (server_major_version, server_minor_version) = (1, 1);
                self.reply(c, QueryVersionReply { sequence: 0, length: 0, server_major_version, server_minor_version });
            }
            R::ScreensaverQueryInfo(r) => {
                self.drawable_depth(r.drawable)?;
                self.watch_use();
                let ms_since_user_input = self.used.at.elapsed().as_millis().try_into().unwrap_or(u32::MAX);
                let r = QueryInfoReply {
                    state: DISABLED,
                    sequence: 0,
                    length: 0,
                    saver_window: 0,
                    ms_until_server: 0,
                    ms_since_user_input,
                    event_mask: 0,
                    kind: Kind::BLANKED,
                };
                self.reply(c, r);
            }
            // It never begins, so there is nothing to tell.
            R::ScreensaverSelectInput(r) => drop(self.drawable_depth(r.drawable)?),
            // What it looks like is not up to an app.
            R::ScreensaverSetAttributes(r) => return Err(Fail(BAD_ACCESS, r.drawable)),
            R::ScreensaverUnsetAttributes(r) => drop(self.drawable_depth(r.drawable)?),
            R::ScreensaverSuspend(r) => {
                let n = self.used.holders.entry(c).or_default();
                *n = if r.suspend != 0 { n.saturating_add(1) } else { n.saturating_sub(1) };
                self.used.holders.retain(|_, n| *n > 0);
            }

            R::DpmsGetVersion(_) => {
                let (server_major_version, server_minor_version) = (1, 2);
                let r = dpms::GetVersionReply { sequence: 0, length: 0, server_major_version, server_minor_version };
                self.reply(c, r);
            }
            R::DpmsCapable(_) => self.reply(c, dpms::CapableReply { sequence: 0, length: 0, capable: false }),
            R::DpmsGetTimeouts(_) => {
                let (standby_timeout, suspend_timeout, off_timeout) = (0, 0, 0);
                let r =
                    dpms::GetTimeoutsReply { sequence: 0, length: 0, standby_timeout, suspend_timeout, off_timeout };
                self.reply(c, r);
            }
            R::DpmsInfo(_) => {
                self.reply(
                    c,
                    dpms::InfoReply { sequence: 0, length: 0, power_level: dpms::DPMSMode::ON, state: false },
                );
            }
            R::DpmsEnable(_) | R::DpmsForceLevel(_) => return Err(Fail(BAD_MATCH, 0)),
            R::DpmsDisable(_) | R::DpmsSetTimeouts(_) | R::DpmsSelectInput(_) => {}
            _ => return Err(Fail(BAD_REQUEST, 0)),
        }
        Ok(())
    }

    /// Tell the compositor which windows keep the screen from locking. It counts
    /// only while they can be seen.
    pub fn update_awake(&mut self, bus: &mut Bus) {
        let now = Instant::now();
        self.used.resets.retain(|_, until| *until > now);
        let holders = self.used.holders.keys().chain(&self.used.off).chain(self.used.resets.keys());
        let holders: BTreeSet<u32> = holders.copied().collect();
        if holders.is_empty() && self.used.awake.is_empty() {
            return;
        }
        let mut allowed = vec![];
        for h in &holders {
            let process = self.clients.get(h).map_or(0, |c| c.process);
            match self.used.permits.may(bus, *h, process, "awake") {
                Ok(May::Yes) => allowed.push(*h),
                Ok(_) => {}
                Err(e) => {
                    self.sent::<()>(Err(e));
                    return;
                }
            }
        }
        let for_holder = |id: u32| allowed.iter().any(|h| self.same_app(*h, Self::owner(id)));
        let tops = self.windows[&ROOT].children.iter().filter(|w| for_holder(**w));
        let shown = |w: &u32| self.windows[w].top.as_ref()?.shown_in();
        let wanted: BTreeSet<u32> = tops.filter_map(shown).collect();
        let changed: Vec<(u32, bool)> =
            wanted.symmetric_difference(&self.used.awake).map(|s| (*s, wanted.contains(s))).collect();
        for (slot, on) in changed {
            let r = self.display.stay_awake(slot, on);
            if on && matches!(r, Ok(true)) {
                self.used.awake.insert(slot);
            } else {
                self.used.awake.remove(&slot);
            }
            self.sent(r.map(drop));
        }
    }

    pub fn permissions_told(&mut self, call: &Call) -> bool {
        let known = self.used.permits.told(call);
        self.hotkeys.changed |= known;
        known
    }

    /// An app is gone.
    pub fn forget_holder(&mut self, c: u32) {
        self.used.holders.remove(&c);
        self.used.off.remove(&c);
        self.used.resets.remove(&c);
    }

    /// Another window may come there.
    pub fn slot_sleeps(&mut self, slot: u32) {
        self.used.awake.remove(&slot);
    }
}
