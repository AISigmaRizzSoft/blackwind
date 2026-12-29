// SPDX-License-Identifier: MIT
//! Apps that have grabbed the keyboard get the keys of our shortcuts too, such as virtual machines and remote desktops.
//! The user can take them back at any time. X11 has no way to tell the app.
//!
//! Menus grab the keyboard as well, and nobody wants to lose Alt+Tab for those. They are windows that place themselves,
//! or the app shows one of these right after its grab.
use crate::input::Grab;
use crate::server::*;
use crate::window::Window;
use bwbus::{Bus, May};
use std::time::{Duration, Instant};

/// How long a grab has to last to count.
const LASTS: Duration = Duration::from_millis(300);

#[derive(Default)]
pub struct Keys {
    /// The window for which an app holds the keyboard, and since when
    held: Option<(u32, Instant)>,
    /// The app has shown a menu meanwhile, so it is for that.
    is_menu: bool,
    /// It has lasted long enough
    counts: bool,
    /// The slot of the window that the compositor knows of
    slot: Option<u32>,
}
bw_abi::keep!(struct Keys { held, is_menu, counts, slot });

impl Server {
    /// The window on the desktop for which an app holds the keyboard, if that is more than one key long.
    fn holds_keys(&self) -> Option<u32> {
        let g = self.input.keyboard_grab.filter(|g: &Grab| g.until_up.is_none())?;
        // Holding it for the whole screen means the window that the user is in.
        let top = if g.window == ROOT { self.input.active? } else { self.top_of(g.window)? };
        Some(top).filter(|t| !self.windows[t].free)
    }

    fn shows_menu(&self, app: u32) -> bool {
        let is_menu = |w: &Window| w.free && w.mapped && w.top.is_some();
        let all = &self.windows[&ROOT].children;
        all.iter().any(|w| is_menu(&self.windows[w]) && self.same_app(app, Self::owner(*w)))
    }

    /// Tell the compositor which window gets all keys.
    pub fn update_keys(&mut self, bus: &mut Bus) {
        let top = self.holds_keys();
        if self.keys.held.map(|h| h.0) != top {
            self.keys.held = top.map(|t| (t, Instant::now()));
            (self.keys.is_menu, self.keys.counts) = (false, false);
        }
        let mut wanted = None;
        if let Some((top, since)) = self.keys.held {
            let app = Self::owner(top);
            if !self.keys.counts {
                self.keys.is_menu |= self.shows_menu(app);
                self.keys.counts = since.elapsed() >= LASTS;
            }
            if self.keys.counts && !self.keys.is_menu {
                let process = self.clients.get(&app).map_or(0, |c| c.process);
                match self.used.permits.may(bus, app, process, "keys") {
                    Ok(May::Yes) => wanted = self.windows[&top].top.as_ref().and_then(|t| t.shown_in()),
                    Ok(_) => {}
                    Err(e) => {
                        self.sent::<()>(Err(e));
                        return;
                    }
                }
            }
        }
        if wanted == self.keys.slot {
            return;
        }
        if let Some(slot) = self.keys.slot.take() {
            let r = self.display.take_keys(slot, false);
            self.sent(r.map(drop));
        }
        if let Some(slot) = wanted {
            let r = self.display.take_keys(slot, true);
            // An older compositor doesn't know this, but may be replaced by one that does.
            self.keys.slot = matches!(r, Ok(true)).then_some(slot);
            self.sent(r.map(drop));
        }
    }

    /// When a grab begins to count.
    pub fn keys_at(&self) -> Option<Instant> {
        self.keys.held.filter(|_| !self.keys.counts).map(|(_, since)| since + LASTS)
    }

    /// Another window may come there.
    pub fn slot_without_keys(&mut self, slot: u32) {
        self.keys.slot.take_if(|s| *s == slot);
    }
}
