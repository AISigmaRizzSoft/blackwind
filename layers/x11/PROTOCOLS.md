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
| `BIG-REQUESTS` | none | Complete | Up to 64 MiB. |
| `XC-MISC` | 1.1 | Complete | Which numbers for resources are free. |
| `MIT-SHM` | 1.2 | Partial | Images in System V segments and in files. No shared pixmaps, which X.org can refuse too. See [`src/shm.rs`](src/shm.rs). |
| `DOUBLE-BUFFER` | 1.0 | Complete | See [`src/buffers.rs`](src/buffers.rs). |
| `RENDER` | 0.10 | Partial | Pictures, compositing, glyphs, gradients, and trapezoids. No disjoint or conjoint operators. See [`src/render.rs`](src/render.rs). |
| `XFIXES` | 6.0 | Partial | Regions, selections, cursors, and shapes. Pointer barriers and news about cursors do nothing. |
| `SHAPE` | 1.1 | Complete | Bounding, clip, and input shapes. |
| `RANDR` | 1.5 | Partial | Which monitors there are, and news about them. Apps can't change them. All say 60 Hz. |
| `X-Resource` | 1.2 | Complete | For the app's own things. What others have isn't told. Bytes are only counted for pixmaps. |
| `Generic Event Extension` | 1.0 | Complete | Only a version. |
| `XInputExtension` | 2.4 | Partial | One pointer and one keyboard, with events, queries, grabs, and gestures. Devices can't be changed. |
| `XKEYBOARD` | 1.0 | Partial | Keymap, names, lights, and state. Requests that would change something are ignored, since the keyboard is the user's. |
| `GLX` | 1.4 | Partial | Direct contexts, which draw with the graphics card through DRI3. No drawing commands over the connection. See [`src/glx.rs`](src/glx.rs). |
| `SYNC` | 3.1 | Complete | Counters, alarms, fences, and waits. |
| `DRI3` | 1.2 | Complete | Only with a graphics card. Buffers of one plane, modifiers, and fences. |
| `Present` | 1.2 | Partial | Pixmaps, and news when they were shown. |
| `XFree86-VidModeExtension` | 2.2 | Queries | The mode of the main monitor. |
| `XINERAMA` | 1.1 | Complete | Which monitors there are, for old apps. |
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
- An app that turns the screen saver off with `SetScreenSaver` keeps the screen from locking in the same way, until it
  turns it on again or ends. So `xset s off` does nothing. Other times are ignored, and everybody is told ten minutes.
- `ForceScreenSaver` starts the time until the screen locks over, if a window of the app can be seen. It can't lock it.
- The user can keep apps from doing any of these with the permission to "keep the screen on".

### Left out on purpose

- `RECORD` tells an app about the input and requests of others. With what apps may know here, there would be nothing left
  that they don't get already. Without the extension they can say that it doesn't work.
- `X-Video` shows films that the graphics card scales and turns into colors. Players have used OpenGL or Vulkan for that
  for long, and fall back to those or to `MIT-SHM`. Without a card we would have to do all of it on the processor, as the
  player can too.
- `DRI2` is what there was before `DRI3`, and gives every app the memory of all others. `XVideo-MotionCompensation`,
  `XFree86-DRI` and `Xp` are of no use to anything that is still around.
- `SECURITY`, `SELinux` and `X-Access-Control-Extension` are about apps that share everything, which they don't here.
- `XFree86-Bigfont` saves memory with fonts from the server, of which we have one. xterm asks for it, but doesn't need it.
- `XWAYLAND` says that the server is Xwayland, which this isn't.

## TODO

- Touch screens and tablets as XInput devices, once BlackWind has them.
- Real refresh rates of monitors, and gamma curves and EDID as output properties, once BlackWind's display model has them.
- `DRI3` 1.4 and `Present` 1.4 for explicit synchronization with NVIDIA cards. This needs one to test it with, and the same
  in the compositor.
- `DPMS` beyond queries, once BlackWind turns monitors off.
- Notifications of `MIT-SCREEN-SAVER` when the screen gets locked.
- Pointer barriers of `XFIXES`, if an app turns up that needs them.
- The disjoint and conjoint operators of `RENDER`, and the blend modes of 0.11, if an app turns up that needs them.
  Cairo draws those itself then.

## Quick source map

| File | Main protocol area |
|---|---|
| [`src/main.rs`](src/main.rs) | Server startup, connections, compositor event routing |
| [`src/server.rs`](src/server.rs) | Core request dispatch, extension registry, resources, and protocol errors |
| [`src/window.rs`](src/window.rs) | Core windows and window requests |
| [`src/surface.rs`](src/surface.rs) | Pixmaps, image formats, and shared surfaces |
| [`src/ext.rs`](src/ext.rs) | BIG-REQUESTS, XC-MISC, XFIXES, SHAPE, RANDR, X-Resource, XINERAMA, VidMode |
| [`src/shm.rs`](src/shm.rs) | MIT-SHM |
| [`src/buffers.rs`](src/buffers.rs) | DOUBLE-BUFFER |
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
| [`src/saver.rs`](src/saver.rs) | MIT-SCREEN-SAVER, DPMS, and the core requests about the screen saver |
| [`src/selection.rs`](src/selection.rs) | Selections and clipboard |
| [`src/drag.rs`](src/drag.rs) | Drag-and-drop |
| [`src/input.rs`](src/input.rs) | Core keyboard and pointer input |
| [`src/keys.rs`](src/keys.rs) | Keyboard grabs that also get the keys of shortcuts |
| [`src/hotkeys.rs`](src/hotkeys.rs) | Shortcuts that apps have everywhere |
| [`src/warp.rs`](src/warp.rs) | Moving the pointer and keeping it in a window |
| [`src/cursor.rs`](src/cursor.rs) | Cursor resources and pointer state |
