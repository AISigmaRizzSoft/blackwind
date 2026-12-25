<!-- SPDX-License-Identifier: MIT -->
# Work queue

What the author asked for and isn't done yet, in the order it came in. Larger plans are in section 5 of the
[implementation plan](implementation-plan.md). Remove an entry when it is done and tested.

## 1. Full screen on one monitor stays when another monitor gets the focus

**Asked for on 2026-12-25.** SLARPG is in full screen on one monitor. Focusing something on the other one hides the
black window behind the game and shows the bar.

**Wanted:** what is in full screen on a monitor stays exactly as it is, all of its windows included, until something
on that same monitor takes its place.

**Probable cause,** from reading `restack` in `compositor/src/desktop.rs`, not reproduced yet: `in_front` keeps only
the topmost listed window of the other monitor above the panels, and only if that window itself is in full screen. An
app like this one has two: the black one, which is in full screen, and the game in front of it, which may not be. With
the focus elsewhere, neither qualifies. It also needs an ordinary window to have the focus, so the desktop or a panel of
the other monitor might do the same to any app.

**Test:** two monitors, an app with a black window in full screen and a smaller one in front of it, then focus a
window, the desktop and a menu on the other monitor. Nothing may change on the first.
