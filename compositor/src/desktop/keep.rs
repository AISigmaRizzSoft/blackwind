// SPDX-License-Identifier: MIT
//! What the next version of the compositor has to know, so that neither the user nor any layer notices that there is one.
//! Things that are new should have a value for when an older version didn't write them.
use super::earlier::{Earlier, Place};
use super::*;
use bw_abi::{keep, In, Keep, Out, State};

impl Keep for Rect {
    fn write(&self, out: &mut Out) -> State {
        (self.x, self.y, self.w, self.h).write(out)
    }
    fn read(state: &State, from: &mut In) -> Result<Self, String> {
        let (x, y, w, h) = Keep::read(state, from)?;
        Ok(Rect { x, y, w, h })
    }
}

keep!(struct Layer {
    name, shell, locker, server, gone, buffers, watches = false, screenshot = false, motion = false, holder = None,
    awake = BTreeSet::new(), uses = None, told_use = None, takes_keys = BTreeSet::new(), history = false
});
keep!(struct Window {
    key, id, order, minimized, rect, record, icon = None, space, calls, buffer, inlay, presented, state, tile, loose, floats, given,
    given_at = Instant::now(), needs = (0, 0), keys_refused = false, keys_told = false, strays = 0, over = None,
    restore, place, anchor, asked, listed_on = 0, told, want, shows, turns, seen, slid
});
keep!(enum Drag { Move { window, dx, dy }, Resize { window, edges, from, rect, size } });
keep!(struct Icon { number, side, pixels });
keep!(struct Offer { layer, source, id, formats });
keep!(struct Carry { over, action, dropped });
keep!(enum Look { Shape(shape), Image { size, hot, pixels }, Large { factor, look } });
keep!(struct Habits { swap_escape, lock_keys, hover, lock_after, lock_asleep, tiling });
keep!(struct Hover { delay, margin });
keep!(struct Place { order, app, title, space, rect, fixed, maximized, minimized, focused, floats, taken });
keep!(struct Earlier { places, plans, until });
keep!(struct Desktop {
    locked, active, direct, locks, unlocks, locks_begun, layers, next_layer, windows, placed, last_id, last_icon = 0, monitors, ids, work, changed, told, tapped, focus,
    left, used, last_used, spaces, trees, aside, earlier, restored, unseen, habits, over, selects, pointer, pressed_at,
    hover, hover_at = (0, 0), grab, pressed_on, drag, buttons, keys, swapped, swallowed, cycle, offers, last_offer, carry, look,
    debug_window = false, shake = None, motion = None, holding = None, shifted = (0, 0), device = None, ahead = (0, 0),
    gesture = None, awake = None, film = false, kept = BTreeMap::new(), shortcuts = shortcuts::Shortcuts::default()
} new { dirty: true, debug: Default::default() });
