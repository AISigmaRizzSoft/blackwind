// SPDX-License-Identifier: MIT
//! Windows that want all keys, also those of our shortcuts: virtual machines, remote desktops, and sessions in a window.
//! They get them while they have the keyboard. The user can always take them back, with Super+Escape unless that is
//! another one, and give them again.
use super::*;

impl Desktop {
    /// The window with the keyboard, if it wants all keys.
    fn wants_keys(&self) -> Option<&Window> {
        let focus = self.focus.filter(|_| !self.locked)?;
        self.find(focus).filter(|_| self.layers.get(&focus.0).is_some_and(|l| l.takes_keys.contains(&focus.1)))
    }

    /// Whether our shortcuts don't count now. What was begun before goes on: they do while the user switches windows or
    /// drags something.
    pub(super) fn gives_all_keys(&self) -> bool {
        self.cycle.is_none() && !self.is_carrying() && self.wants_keys().is_some_and(|w| !w.keys_refused)
    }

    /// The one that always works, if there is something to change.
    pub(super) fn shortcut_of_keys(&mut self, code: u32) -> bool {
        if !self.is_own("keys", code) || self.cycle.is_some() || self.is_carrying() {
            return false;
        }
        let Some((k, id, on)) = self.wants_keys().map(|w| (w.key, w.id, w.keys_refused)) else { return false };
        if let Some(w) = self.find_mut(k) {
            (w.keys_refused, w.keys_told) = (!on, true);
        }
        self.send(k, Event::Keys { window: k.1, on });
        self.tell_shell(Event::KeysTaken { id, on });
        true
    }

    /// See [`Request::TakeKeys`]. Asking again doesn't help if the user has said no.
    pub(super) fn take_keys(&mut self, k: Key, on: bool) {
        let Some(l) = self.layers.get_mut(&k.0) else { return };
        if on {
            l.takes_keys.insert(k.1);
            let on = !self.find(k).is_some_and(|w| w.keys_refused);
            self.send(k, Event::Keys { window: k.1, on });
        } else {
            l.takes_keys.remove(&k.1);
        }
    }

    /// Say it once for each window, or the user may not know how to get out.
    pub fn watch_keys(&mut self) {
        if !self.gives_all_keys() || !self.has_shell() {
            return;
        }
        let Some((k, id)) = self.wants_keys().filter(|w| !w.keys_told).map(|w| (w.key, w.id)) else { return };
        self.find_mut(k).into_iter().for_each(|w| w.keys_told = true);
        self.tell_shell(Event::KeysTaken { id, on: true });
    }
}
