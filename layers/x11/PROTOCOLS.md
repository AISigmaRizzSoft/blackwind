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
| `XInputExtension` | XI 2.2 (XI2 capped at 2.2) | Partial | Core pointer/keyboard devices, event selection, queries, and grabs; no physical device management. |
| `XKEYBOARD` | 1.0 | Partial | Keymap, names, state, and event selection; many mutating requests are ignored. |
| `GLX` | 1.4 | Partial | GLX protocol backed by the layer's GPU path. See [`src/glx.rs`](src/glx.rs). |
| `SYNC` | queried at runtime | Partial | Counters, alarms, fences, and waits. |
| `DRI3` | 1.2 | Partial | Device and dma-buf import/export paths, modifiers, and fence transfer. |
| `Present` | 1.2 | Partial | Pixmap presentation and completion notifications. |
| `XFree86-VidModeExtension` | 2.2 | Partial | Compatibility queries against BlackWind's fixed monitor modes; mode changes are not supported. |
| `XINERAMA` | 1.1 | Partial | Reports BlackWind monitors as X screens. |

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

## TODO

### Core and advertised extensions

- Review unsupported and no-op requests within each advertised extension and document compatibility
  behavior where it is intentional.
- Expand XI2 device and event support as BlackWind gains more input device types; touch and tablet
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

- [ ] `Composite` — named pixmaps and redirected-window composition.
- [ ] `Damage` — drawable damage notifications.
- [ ] `RECORD` — observing selected client protocol activity.
- [ ] `XTEST` — synthetic input injection (requires a design compatible with app isolation).
- [ ] `XRes` resource accounting beyond the limited `X-Resource` queries currently advertised.
- [ ] `DPMS` — display power management, if supported by BlackWind's monitor control.
- [ ] `MIT-SCREEN-SAVER` — screen-saver state and control.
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
| [`src/xinput1.rs`](src/xinput1.rs) | Legacy XInput extension |
| [`src/xkb.rs`](src/xkb.rs) | XKEYBOARD |
| [`src/sync.rs`](src/sync.rs) | SYNC counters, alarms, and fences |
| [`src/gpu.rs`](src/gpu.rs) | DRI3 and Present |
| [`src/glx.rs`](src/glx.rs) | GLX |
| [`src/selection.rs`](src/selection.rs) | Selections and clipboard |
| [`src/drag.rs`](src/drag.rs) | Drag-and-drop |
| [`src/input.rs`](src/input.rs) | Core keyboard and pointer input |
| [`src/warp.rs`](src/warp.rs) | Moving the pointer and keeping it in a window |
| [`src/cursor.rs`](src/cursor.rs) | Cursor resources and pointer state |
