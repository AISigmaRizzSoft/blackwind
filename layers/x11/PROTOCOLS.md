# X11 protocol support

This is the protocol inventory for `bw-x11`, BlackWind's standalone X server. It describes the
core X11 protocol and extensions the server advertises, with the main implementation areas and
known gaps. The server is not X.Org or Xwayland, and it does not aim to provide every X11 feature.

## Advertised extensions

`QueryExtension` advertises the extensions below. Advertising an extension does not mean every
request in it is implemented; unsupported requests may return errors or no-op where legacy client
compatibility requires it.

| Extension | Advertised version | Status | Implementation |
|---|---:|---|---|
| `BIG-REQUESTS` | 1.0 | Partial | Larger requests, bounded by the server's maximum request size. |
| `XCMisc` | 1.1 | Partial | XID range and list allocation queries. |
| `MIT-SHM` | 1.1 | Partial | SysV shared-memory image transfer; shared pixmaps are unavailable. |
| `RENDER` | 0.10 | Partial | Pictures, compositing, glyphs, gradients, and trapezoids. See [`src/render.rs`](src/render.rs). |
| `XFIXES` | 5.0 | Partial | Regions, selection notifications, cursor operations, and shape-region integration. |
| `SHAPE` | 1.1 | Partial | Bounding, clip, and input shapes with selection and query support. |
| `RANDR` | 1.5 | Partial | Monitor/output enumeration and notifications; host display configuration is not controlled by X clients. |
| `X-Resource` | 1.2 | Partial | Client identity queries; resource accounting responses are intentionally limited. |
| `Generic Event Extension` | 1.0 | Partial | Generic event framing used by supported extensions. |
| `XInputExtension` | XI 2.4 (XI2 capped at 2.4) | Partial | Core pointer/keyboard devices, event selection, queries, grabs, and gestures; no physical device management. |
| `XKEYBOARD` | 1.0 | Partial | Keymap, names, state, and event selection; many mutating requests are ignored. |
| `GLX` | 1.4 | Partial | GLX protocol backed by the layer's GPU path. See [`src/glx.rs`](src/glx.rs). |
| `SYNC` | queried at runtime | Partial | Counters, alarms, fences, and waits. |
| `DRI3` | 1.2 | Partial | Device and dma-buf import/export paths, modifiers, and fence transfer. |
| `Present` | 1.2 | Partial | Pixmap presentation and completion notifications. |
| `XFree86-VidModeExtension` | 2.2 | Partial | Compatibility queries against BlackWind's fixed monitor modes; mode changes are not supported. |
| `XINERAMA` | 1.1 | Partial | Reports BlackWind monitors as X screens. |
| `Composite` | 0.4 | Partial | Names for the pixels of windows, and windows with pixels of their own inside of others. No overlay window. See [`src/offscreen.rs`](src/offscreen.rs). |
| `DAMAGE` | 1.1 | Complete | For an app's own windows and pixmaps, with all four report levels. |
| `XTEST` | 2.2 | Partial | Keys, buttons, and motion, only for the app's own windows. |
| `MIT-SCREEN-SAVER` | 1.1 | Partial | How long the user has been away, and keeping the screen from locking. |
| `DPMS` | 1.2 | Queries | Says that monitors can't be turned off, which is so. |

The server also implements core X11 requests, window management hints and events, selections,
clipboard transfer, drag-and-drop, cursors, fonts, and drawing. See the source map below for the
main implementation modules. Windows are isolated by app: one app cannot inspect or inject input
into another app's windows.

### Moving and holding the pointer

- `WarpPointer` and `XIWarpPointer` move the pointer for the app that the user is in, and only on the window that it is
  on: a place outside of that becomes the nearest one inside. Whatever the mouse does meanwhile is added.
- The `confine_to` window of a grab keeps the pointer in it, as far as it is on the app's window. That can be a window
  that isn't shown itself, as Wine has. It ends for as long as the user is in another window.
- Raw motion of XI2 has the values with acceleration, and as raw ones those without. Moving the pointer makes none. The axes
  are relative ones, like those of any mouse.
- Pointer barriers of XFIXES do nothing.

### Gestures on a touchpad

- Apps that ask for XI 2.4 can select the events for fingers that swipe and pinch, with the rules of that version: all three
  events or none, and one app per window. X11 has nothing for fingers that rest. See [`src/gestures.rs`](src/gestures.rs).
- A gesture stays with the window where it began. The end says that it was cancelled if the window goes away meanwhile.
- `XIPassiveGrabDevice` for gestures succeeds, but does nothing.

### Holding the keyboard

- An app that grabs the keyboard, in the core protocol or with XI2, gets the keys of BlackWind's shortcuts too while its
  window has the keyboard, if the user lets it "have all keyboard shortcuts". Super+Escape takes them back. X11 has no
  way to tell the app about that, so its grab stays and it goes on getting all other keys.
- This begins when the grab has lasted for 0.3 seconds. It doesn't if the app has shown a window that places itself by
  then, or grabbed for one: that is a menu, and those keep no shortcut from the user.
- `GrabKey` and `XIPassiveGrabDevice` work while the user is in one of the app's own windows, also on the root window.
  BlackWind's own shortcuts go first.
- On the root window, they work everywhere if the user lets the app "have shortcuts everywhere". This needs Super, Ctrl
  or Alt, or a key that isn't for typing, such as F9 or the one to play. Others, and keys held for all combinations,
  still only work in the app, or it could read what is typed elsewhere. The grab succeeds in any case, and also if
  something that isn't an X11 app has these keys: the settings show that, and can choose others. The app hears of its own keys then.
- Raw key events of XI2 don't come from other apps, so push to talk that relies on them doesn't work there.

### Pixels of windows, and what was drawn

- Windows on the desktop always have pixels of their own, which only BlackWind's compositor puts together. So redirecting
  them automatically changes nothing, and doing it manually, or for all windows of the screen, is refused with `BadAccess`,
  as on a server where a compositing manager runs. `GetOverlayWindow` is refused, too.
- Windows inside of an app's window can be redirected both ways. This is what Wine does with those that the graphics card
  draws on.
- `NameWindowPixmap` works for every window of the app that has its own pixels and can be seen. The pixmap keeps the old
  pixels when the window gets another size.
- An app may ask what is drawn only on its own windows. It can ask about the root, but never hears anything.

### Input in place of the user

`XTEST` gets to the app's own windows while the user is in one of them, and never to the compositor or other apps. So
tools such as `xdotool` can't type into other apps. Steam Input wasn't tried yet. What an app holds down goes up when the
user leaves the app or the app ends.

### When nobody is there

- `ScreenSaverSuspend` keeps the screen from locking for as long as one of the app's windows can be seen: not when it is
  minimized or on a workspace that isn't shown.
- `ScreenSaverQueryInfo` counts what the user does in all apps, also those that aren't X11 ones. It can be a second off.
  An app's very first question may be answered before the X11 layer has heard from the compositor. Input from `XTEST`
  doesn't count. Notifications about the screen saver never come, and `SetAttributes` is refused.
- The older core requests `SetScreenSaver` and `ForceScreenSaver` have no effect.

### Left out on purpose

- `RECORD` tells an app about the input and requests of others. With what apps may know here, there would be nothing left
  that they don't get already. Without the extension they can say that it doesn't work.

## TODO

### Core and advertised extensions

- Review unsupported and no-op requests within each advertised extension and document compatibility
  behavior where it is intentional.
- Expand XI2 device and event support as BlackWind gains more input device types; touch screens and tablet
  devices are not currently exposed as XInput devices.
- Add complete RandR provider, output property, monitor mutation, gamma, transform, and mode behavior
  only where it can be backed by BlackWind's display model.
- Expand XKB controls, compatibility maps, indicators, and mutation behavior beyond the current
  keymap and state support.
- Review GLX and DRI3 version claims against the operations and formats actually supported by the
  selected GPU path.
- Add focused protocol or application coverage when implementing new behavior, especially for
  request errors and event ordering.

### Unadvertised X extensions

These common extensions are not currently advertised. Prioritize them against application needs;
this is not an exhaustive list of every X extension.

- [x] `Composite` — named pixmaps and redirected-window composition.
- [x] `Damage` — drawable damage notifications.
- [x] `RECORD` — left out on purpose, see above.
- [x] `XTEST` — synthetic input injection, within an app.
- [ ] `XRes` resource accounting beyond the limited `X-Resource` queries currently advertised.
- [x] `DPMS` — queries. Turning monitors off needs support in BlackWind's monitor control first.
- [x] `MIT-SCREEN-SAVER` — idle time and suspending.
- [ ] `XC-MISC` is advertised as `XCMisc`; continue expanding only if clients need additional requests.

## Quick source map

| File | Main protocol area |
|---|---|
| [`src/main.rs`](src/main.rs) | Server startup, connections, compositor event routing |
| [`src/server.rs`](src/server.rs) | Core request dispatch, extension registry, resources, and protocol errors |
| [`src/window.rs`](src/window.rs) | Core windows and window requests |
| [`src/surface.rs`](src/surface.rs) | Pixmaps, image formats, and shared surfaces |
| [`src/ext.rs`](src/ext.rs) | BIG-REQUESTS, XCMisc, MIT-SHM, XFIXES, SHAPE, RANDR, X-Resource, XINERAMA, VidMode |
| [`src/render.rs`](src/render.rs) | RENDER pictures, compositing, glyphs, and gradients |
| [`src/xinput.rs`](src/xinput.rs) | XI2 input extension |
| [`src/gestures.rs`](src/gestures.rs) | Its gestures on a touchpad |
| [`src/xinput1.rs`](src/xinput1.rs) | Legacy XInput extension |
| [`src/xkb.rs`](src/xkb.rs) | XKEYBOARD |
| [`src/sync.rs`](src/sync.rs) | SYNC counters, alarms, and fences |
| [`src/gpu.rs`](src/gpu.rs) | DRI3 and Present |
| [`src/glx.rs`](src/glx.rs) | GLX |
| [`src/offscreen.rs`](src/offscreen.rs) | Composite |
| [`src/damage.rs`](src/damage.rs) | DAMAGE |
| [`src/fake.rs`](src/fake.rs) | XTEST |
| [`src/saver.rs`](src/saver.rs) | MIT-SCREEN-SAVER and DPMS |
| [`src/selection.rs`](src/selection.rs) | Selections and clipboard |
| [`src/drag.rs`](src/drag.rs) | Drag-and-drop |
| [`src/input.rs`](src/input.rs) | Core keyboard and pointer input |
| [`src/keys.rs`](src/keys.rs) | Keyboard grabs that also get the keys of shortcuts |
| [`src/hotkeys.rs`](src/hotkeys.rs) | Shortcuts that apps have everywhere |
| [`src/warp.rs`](src/warp.rs) | Moving the pointer and keeping it in a window |
| [`src/cursor.rs`](src/cursor.rs) | Cursor resources and pointer state |
