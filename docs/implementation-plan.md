# BlackWind implementation plan

Based on the [design thread of 2026-12-15](design-thread-2026-12-15.pdf). Anything marked
**Proposal** is a suggestion that goes beyond the design and needs a yes or no from the author.

## 1. Summary

- The design is buildable on Linux. It is really three projects: a compositor and session, a UI
  toolkit, and a binary-compatible replacement for GTK4/libadwaita and Qt6. **The third is by far
  the largest.**
- Order the work so the desktop is usable *before* impersonation is finished. Ordinary Wayland apps
  using their own GTK and Qt can run on it from early on.
- libtasklet and lazy drawing are both accelerations. Each needs a slower path that always works, so
  build that path first and prove the fast one with a small experiment in parallel.
- Four parts of the design contradict each other or leave a gap (section 3). Settle those before
  freezing any interface.
- The language is decided: Rust, with C++ for Qt. Licensing (MIT, with LGPL toolkit
  replacements) and rewriting instead of forking are decided too. Four decisions remain (section 2).

## 2. Decisions needed first

| # | Decision | Proposal | Why it blocks |
|---|---|---|---|
| D1 | Implementation language | **Decided 2026-12-23:** Rust for the core, C++ for the Qt interface, C shims for GTK's variadic functions. The GTK layer was written in C against this, which the next work item in section 5 corrects | Everything. Qt6 apps need the C++ ABI whatever the core uses. Check that the custom OS can host the chosen toolchain. |
| D2 | Is NT a real target, or is the registry only an example? | **Decided 2026-12-25:** maybe one day, for the fun of it. Nothing waits for it. | On NT, the system's own window manager owns windows, so the compositor would need a different design. |
| D3 | How far down does impersonation go? | **Decided 2026-12-25:** GTK 2, 3 and 4 and libadwaita first. Qt comes after them, and after much research: QtGui and QtWidgets. Keep the real GLib/GObject/GIO and QtCore. Experiment 2 shows this split works. | Those lower libraries are not UI. Reimplementing them adds a lot of work and no visible result. |
| D4 | Licensing | **Decided 2026-12-23:** no clean-room rule. The GTK and Qt replacements keep the LGPL; everything else is MIT. See [LICENSING.md](../LICENSING.md). | It decides who may write the code and whether upstream source may be used. |
| D5 | Custom OS: what does its kernel offer? | **Said 2026-12-25:** layers for Linux's and NT's system calls at the moment. The checklist in 4.1 still has to be filled in. | It sets the lowest common denominator for shared memory, handle passing, executable mappings and GPU. |
| D6 | Rewrite the toolkits, or fork them? | **Decided 2026-12-23:** rewrite. Upstream GTK and Qt source may be consulted and reused inside the replacement libraries only. No GPL-only Qt modules. | It sets how the replacements are written. Reading the source also lowers the biggest risk from experiment 2, undocumented behaviour. |
| D7 | How far does native win32 go? | Windows, input and the clipboard first (4.4). **Decided 2026-12-25:** drawing win32 controls with libknight comes too, after Qt. | It decides whether win32 is one more interface layer or also a third toolkit to replace. |

## 3. Conflicts and gaps in the design

**3.1 The compositor takes no app connections, but the greeter, shell and test framework need it.**
The greeter uses "special compositor APIs", alt-tab needs the window list and thumbnails, and the
test framework needs surface and event data.
*Done in M1:* a fourth interface layer, `native`, beside X11, Wayland and win32. It is a library, so each
component using it is a layer of its own. Only components that systemb started and granted `layer` may
use it. The test tool uses a separate `debug` grant.
*Changed 2026-12-25:* apps whose toolkit is libknight will be small layers of their own too, with a weaker grant (see
the work item in section 5). All other apps still go through the layer for their protocol.

**3.2 "Writes its own records" and "has full access to the records" are different rules.**
With full access, one bug in the X11 layer exposes every window, including the lock screen.
*Proposal:* one shared memory segment per layer, writable only by that layer, with the compositor
owning global state such as stacking and focus. Layers lose nothing they need.

This also answers the design's open question. **Yes, put the shared memory interface in a library**
(`libbwwm`), so each layer doesn't reimplement it. But a library inside the layer's process can
only prevent mistakes. The compositor must still copy each record once, then validate the copy.

**3.3 Nothing owns window management.** Placement, tiling, workspaces, shortcuts, focus, decorations
and multi-monitor policy appear nowhere, and COSMIC users will expect tiling in particular.
*Proposal:* a policy module inside the compositor with a narrow internal interface. Focus and
stacking change on every click, so a separate process would add latency.

**3.4 "Works on any OS with IPC" is not enough for libtasklet.** The receiver must also be allowed
to map new executable code. Hardened kernels, some sandboxes and some app settings forbid this.
*Proposal:* every tasklet has an ordinary IPC equivalent, and refusal is a normal outcome.

## 4. Components

Sizes are relative: S, M, L, XL. They are judgement, not measurement.

### 4.1 OS abstraction library, `libbwos` (L)

A C-compatible interface with one implementation per platform, chosen at build time. It must cover:

- processes, threads, wait/wake, timers, event loop
- shared memory, **passing handles between processes**, local sockets, peer identity
- mapping executable code, and reporting that it is forbidden
- files, paths, configuration store (YAML or registry)
- displays, GPU buffers, input devices, seat and session control
- authentication, power and suspend

On Linux this means memfd, Unix sockets, epoll, DRM/KMS, GBM, libinput, logind through libseat, and PAM.

Notes:

- Shared memory cannot carry GPU buffer handles. The compositor protocol needs a socket beside it.
- Require a software renderer from day one. The custom OS may have no GPU driver at first, and
  automated tests need it too.
- It is statically linked into libraries loaded by other people's apps, so hide all its symbols and
  avoid global state. One process may contain several copies.

### 4.2 systemb (M)

- Start, order, supervise and restart session programs; report readiness; shut down cleanly
- Message bus: names, calls, signals, handle passing, versioned schemas, per-program capabilities
- Session environment, autostart entries, crash-loop limits
- The list of apps that can be started. Some are in the session file; the rest are offered by programs with
  the `apps` grant, which know about apps from elsewhere.
- **systemb is the bus; D-Bus is emulated on top of it** (decided 2026-12-24, see 4.11).

**Registry quirks (the design's open question).** These break the 1:1 mapping:

| Registry | YAML |
|---|---|
| No lists, except lists of strings, and those cannot hold an empty string | Lists of anything, including maps |
| No boolean, float or null type | Has all three |
| Names ignore case | Names are case-sensitive |
| A key can hold a value and a subkey with the same name | A name appears once |
| Every key can have an unnamed default value | No equivalent |
| Key names cannot contain a backslash and have a length limit | No such limits |
| Order is not kept | Order matters in lists |
| 32-bit and 64-bit programs can see different views | One file |

*Proposal:* define one typed schema and support only what both can express: strings, integers,
booleans (stored as 0/1), lists of non-empty strings, and maps. Reject names that differ only by
case. Write lists of objects as maps with named entries. Use YAML 1.2 rules, so `no` stays a string.

### 4.3 Compositor (XL)

- Outputs: mode setting, hotplug, scaling, variable refresh, colour, direct scanout
- Rendering: damage tracking, occlusion, GPU and software renderers
- Scene: window records, stacking, focus, input routing, grabs, cursors
- Window management policy (3.3)
- Lock state, screen capture, clipboard and drag-and-drop *across* layers
- Headless mode with virtual displays and input, for tests

**Shared memory protocol.** Fixed-size versioned records, a sequence counter per record to detect
torn reads, and one event ring per direction. The compositor treats all of it as untrusted.

**Lazy drawing** needs more than sending a layout tree:

- Some content cannot be described as layout: video, games, custom-painted widgets. The tree
  needs *buffer nodes*, so one window can mix both.
- Fonts and images must match exactly, so pass them as handles instead of names.
- The app and the compositor may load different libknight versions during an upgrade. The format
  needs a version, and a mismatch must fall back to a normal buffer.
- The compositor now parses data that originated in apps. It needs limits on size, depth and drawing
  cost, plus fuzzing. Otherwise one bad app can freeze or crash the desktop.

[Experiment 3](../experiments/lazy-window/README.md) confirmed these and added four more:

- Send layout *rules*, not positions. The compositor can then resize a window while its app is busy.
- Parts whose layout runs app code can't do that. They need the app or a buffer node.
- Limit drawing by time. Limits on counts and area still allowed a scene that took about four frames.
- Share fonts between windows, and never parse an app's own font file in the compositor process.

### 4.4 Interface layers

| Layer | Size | Approach |
|---|---|---|
| Native | S | For the shell, greeter and tests (3.1) |
| Wayland | L | First app layer. Core protocol, xdg-shell, dmabuf, fractional scale, text input, clipboard. For apps that don't use libknight, which has native windows (see the work item in section 5) |
| X11 | XL | Our own X server, `bw-x11`. No Xwayland and no X.org code. |
| win32 | L | A native layer, `bw-win32`, with a matching passthrough driver for Wine |

**X11, decided 2026-12-24: a custom layer.** X.org's code is what BlackWind wants to get rid of, so Xwayland
is not used, not even at first. X apps get a new server, written in Rust from the protocol's documentation.

- `x11rb-protocol` (MIT or Apache-2.0) is generated from the protocol's description and can parse requests on
  the server's side. That leaves the behavior to write, not the message formats.
- No screen of its own: each top-level window becomes a BlackWind window. The layer is also the window
  manager that apps expect to find, so nothing else has to know the conventions for titles, icons and dialogs.
- Only what current apps use: windows, properties, selections, basic drawing, and the extensions listed below.
- Dropped: server-side fonts beyond a built-in minimum, connections over the network, clients of the other
  byte order, drivers, other window managers and compositors.
- *Proposal:* apps can't watch each other. In X any app can read every key and window. Here they see only
  their own, with exceptions the user grants, for example to a screenshot tool.

Steps, each with real apps as its test:

1. Windows, properties, input, drawing by the app (images and MIT-SHM): a small test client
2. Basic drawing and RENDER: xterm, then GTK 3 and Qt with their X11 backends
3. Selections shared with Wayland apps, menus, dialogs, drag and drop: a browser and an editor
4. Wine, as a large real-world test and until the win32 layer exists

*Done 2026-12-24:* all four steps. xterm, GTK 3 (Thunar, Mousepad), GTK 4 (Zenity), Qt 6, Chromium and Wine's
Notepad run and take input.

- Drawing is compared with X.org's: `bw-compare-x11` sends the same requests to `bw-x11` and Xvfb. Of 23
  groups, 19 give the same pixels. Wide lines, dashes and arcs differ in a few pixels along their edges.
- The proposal above is in place, and goes further: apps can't move, close, retitle or draw on each other's
  windows either, or see which keys and modifiers are held elsewhere. An app is a process or everything
  started from one terminal, so tools such as `xclip` and `xdotool` work within that. All programs of one Wine
  installation also count as one app, since they rely on each other. There are no exceptions to grant yet.
- The clipboard, the selection for the middle button, and drag and drop work between X11 and Wayland apps, in
  both directions. The compositor only knows offers, formats and pipes. Data goes straight from app to app
  layer, and only to the app that the user pastes or drops into.
- Dialogs open centered over their window and stay in front of it. Apps choose the pointer's shape or image.
- Layouts reach apps through XKB, made from the same keymap that libxkbcommon loads. Apps can read it, not
  change it. It isn't optional: a plain GTK 3 window crashes on the first key without it.
- `bw-rogue-x11` sends random and nearly right requests, and `bw-rogue-x11 spy` tries to watch another app.
  One app can still slow down the others with requests that take long, such as drawing in enormous windows,
  as on any X server with one thread.
- Extensions: BIG-REQUESTS, XC-MISC, MIT-SHM, RENDER, XFIXES, SHAPE, RANDR, XInput 1 and 2, XKB, GLX, SYNC, DRI3,
  Present, XFree86-VidMode, X-Resource and Generic Event. Every request of RANDR and XInput 1 gets a proper answer, since most
  apps quit at the first error.
  `bw-compare-x11` also checks that we refuse what Xvfb refuses, and nothing else.
- OpenGL: the app's own library (Mesa) draws, and the layer only says which kinds of surfaces there are. Apps
  that want the server to draw for them, as over a network, are refused. Steam's client needs this to start,
  and Wine to offer Direct3D.
- Graphics cards (DRI3 1.2 and Present 1.2): OpenGL and Vulkan apps draw with the card through their own driver
  and hand us the memory. We only take memory with the pixels line by line, so that the layer needs no graphics
  driver. If the app's driver keeps the processor out of its memory, Mesa's `libgbm` has the card copy it for us.
  If the card also puts the windows together, it takes that memory as it is (see M2b below). Otherwise, or if the
  window has more in that place, the layer copies each finished picture, at most 60 per second. `bw-x11 :N DEVICE` chooses the card, otherwise it is the computer's main one.
  AMD cards from before GFX9 (Vega) and those of Nvidia can't make such memory or don't say so. With them, and
  without any card, the processor draws as before. `x11: apps draw ...` in the log says which it is.
  `bw-test-gpu-x11` plays the driver, with shared memory instead of a card's. By hand, both ways were tried with
  Mesa in a virtual machine with a 3D card (QEMU's `virtio-gpu-gl-pci`). Vulkan works on an
  AMD card (Renoir), through the X11 layer.
- The Wayland layer takes such memory too (linux-dmabuf, version 4), with the same limits. A window waits until
  the card has finished its picture, and other apps don't. `bw-test-gpu-wayland` tests that.
  Mesa crashes apps if we offer this and the driver can't make such memory, so we ask the driver first.
- SYNC doesn't offer the counter for how long the user has been away, as that is not for every app to know.
- Processes count as one app if they share a session (in the sense of Unix) or if one started the other and
  both programs are in the same folder. Steam's browser changes a window of Steam's, for example.
- Apps may place their own windows. Games depend on it for full screen: `testing/apps/fullscreen.c` does it in
  four common ways, among them RPG Maker's, whose window has a second, black one behind it.

Left out, as none of the apps above need it:

- COMPOSITE, DAMAGE, XTEST and MIT-SCREEN-SAVER, and taking turns with apps while they are resized
  (`_NET_WM_SYNC_REQUEST`). Without XTEST, `xdotool` can't type.
- DRI3 1.4, whose signals live in the graphics driver, and arrangements of memory other than line by line
- Windows of one app embedded in another's (XEMBED), as old tray icons and plugins do
- Animated pointers stay at their first picture
- Several keyboards or pointers, and touch

The risk is the long tail: old apps rely on details that are written down nowhere. The answer is a list of
tested apps that grows, as with the toolkits.

**win32: native, with a passthrough driver for Wine.** The layer speaks the win32 model itself: window
handles in a tree, styles, owners, stacking, the non-client area, focus and activation, raw input, clipboard
formats, DPI. Translating those to X11 or Wayland and back is where they get lost today.

- `bw-win32` keeps that state and is an interface layer like the others.
- The Wine driver, in the place of `winex11.drv` or `winewayland.drv`, only passes calls and pixels through.
  Wine keeps doing everything else, such as loading programs, files, the registry and most of the API.
- Wine's driver interface is internal and changes between releases, so the driver is built for one Wine version
  at a time. Keeping it thin is what makes that bearable.
- The driver needs Wine's internal headers, so it is LGPL-2.1-or-later like Wine, in a directory of its
  own. The layer stays MIT.

*Done 2026-12-24:* windows, input and the clipboard, for 64-bit and 32-bit programs in Wine 9.0. Tested with a
program written for this, Notepad, and [Visions & Voices](https://www.rpgmakerweb.com/downloads), a game made
with RPG Maker VX, in sessions without X11 and Wayland.

- A program sends a window's styles, owner, and window and client rectangles. The layer works out the rest: who
  draws the title bar, what is a menu, which windows a dialog blocks, what can be resized. Programs with a title
  bar of their own keep it, and are moved, resized and maximized by it.
- Programs of one Wine prefix know of each other's windows. Others can't reach them or hear the user's input.
  `bw-rogue-win32` tries that, and sends random and nearly right requests.
- Old games ask for a small screen. They get one that is scaled up, and the real one doesn't change.
- The clipboard is shared with the other layers for text, HTML and pictures. Data goes from program to program
  only when pasted.
- The driver is about 1600 lines of C. What it leaves out is in [its README](../compat/wine/README.md). OpenGL
  is the most important: without it there is no Direct3D, and that RPG Maker game flickers in full screen.

### 4.5 libtasklet (L)

**Purpose, precisely.** Wayland and X11 apps already share pixel buffers, so the saving is in the
messages around them. A second benefit may matter more: the server can change its shared memory
format without breaking apps, because it supplies the code that talks to it.

**Who uses it.** Unmodified apps will never ask for a tasklet, but libknight can ask on their behalf.
So the real client is libknight, and the server is the interface layer, because the compositor
takes no app connections.

**Measured:** [experiment 1](../experiments/tasklet-roundtrip/README.md) found a tasklet no faster than an
ordinary shared memory ring or batched messages. All three avoid waking the server for every operation,
and that is where the time goes. So the second benefit is the real reason to have tasklets.

**Generating the DLL.** Tested here with GCC on x86-64: a normally linked program keeps *no*
relocation records for a marked section, so the engine cannot find that code's dependencies. Linking
with `--emit-relocs` keeps them. The test showed all three of a function's dependencies: a helper, a
constant table and a writable global.

*Proposal:* resolve dependencies in a build step after linking, embed the finished tasklets, and let
the API call choose one. This catches errors at build time and can include a 32-bit version for 32-bit
apps, which a running 64-bit program cannot extract from itself. Truly generating at run time is also
possible and flashier, but it ships larger binaries and moves failures to users.

**Rules for tasklet code:** no writable globals (state arrives through a pointer), no thread-local
storage, no exceptions across the boundary, and no library imports beyond a small supplied table. The
app may use a different C library from the server.

**Delivery on Linux:** a sealed memory file sent over the socket. With no imports, the receiver can map
it directly without the system's dynamic loader, which also helps on the custom OS.

**Trust:** the app must verify that the sender is its interface layer. In return, the server must
treat everything a tasklet writes as untrusted, because it runs inside the app. A tasklet can never
enforce security.

### 4.6 libknight (XL, the largest)

**The goal, from the author:** one setting themes all apps. They run already, so running them isn't the point. What
counts of a toolkit is what its apps can touch: functions, properties, signals, and their own CSS on top of the
theme. How the original does it inside doesn't matter, and isn't copied.

1. **Engine:** layout, CSS cascade and theming, text shaping, bidirectional text, images, animation,
   drawing, the versioned layout format
2. **Interaction:** hit testing, focus, input methods, clipboard, drag-and-drop, accessibility
3. **GTK4 + libadwaita interface**
4. **Qt6 interface**

**How big are the interfaces?** Measured with [`tools/abi_census.py`](../tools/abi_census.py) on
Ubuntu 24.04 packages (GTK 4.14.5, libadwaita 1.5.0, Qt 6.4.2):

| Library | Public exports | Imported by sample | Imported by only one app | Apps |
|---|---:|---:|---:|---:|
| GTK4 | 5,265 | 1,378 | 795 | 11 |
| libadwaita | 1,102 | 232 | 123 | 11 |
| QtCore | 5,655 | 1,062 | 681 | 4 |
| QtGui | 5,226 | 381 | 259 | 4 |
| QtWidgets | 7,170 | 1,778 | 978 | 4 |

What this says:

- Working from what apps import is the right method: 11 GTK apps need about a quarter of GTK4.
- **The long tail is long.** More than half of the imported GTK4 functions are used by just one app,
  so each new app brings new work. Four apps is too few to predict Qt coverage.
- Some apps are cheap first targets: GNOME Console needs 75 GTK functions, GNOME Clocks 82.
  GNOME Settings needs 646.
- These are lower bounds. They miss interface XML, properties and signals, and everything below.

[Experiment 2](../experiments/button-impersonation/README.md) ran a small GTK4 app and a small Qt6 app,
unmodified, on one engine. It suggests this method: compile each interface against the stock public
headers, generate a stub for every missing function so apps report what they need, and test every feature
against the stock toolkit.

Hard parts that symbol counts hide:

- **Undocumented behaviour:** the biggest risk after experiment 2. Mistakes can be silent, such as a close
  handler that never runs. Read the upstream source for each feature before writing it, then test it
  against the stock toolkit.

- **Qt:** apps subclass its classes and compile its header code into themselves. Class sizes, virtual
  function order and inline behaviour must match exactly. Building against the public headers handles
  most of this, for one toolkit version at a time.
- **QML:** many modern Qt apps, including much of KDE, use Qt Quick instead of widgets. That is a
  separate engine. *Proposal:* leave it out of the first version.
- **Private Qt interfaces:** one of the four apps, qt6ct, imports 28 private QtGui symbols.
- **Flatpak:** these apps bring their own toolkit, so replacing the system library does nothing.
  They need a BlackWind runtime or extension, and many libadwaita apps ship this way.

*Proposal:* choose real or impersonated toolkit **per app** from a tested list, defaulting to the real one.

### 4.7 Shell (L)

Wallpaper, icons, panels, panel menus and alt-tab, built on libknight's own API, making the shell its
first real user. *Proposal on the open question:* skip the full screen overview at first. It uses the
same thumbnails and window list as alt-tab, so it is easy to add later.

**Customizable desktop, added to the roadmap 2026-12-24.** The user decides what is on the desktop, not only
its colors. *Proposal:*

- The layout is data in the settings: any number of panels, each with its edge, size, screen and list of parts.
  Today's panel becomes the default layout, with no special case in the code.
- Launcher button, window list, clock and session menu become parts that can be added, removed and reordered.
  So can desktop widgets.
- An edit mode: drag parts around, add from a list, undo, reset. Everything also works by editing the file.
- Shortcuts, window placement, what the corners do, and wallpaper per screen are settings too.
- A theme is a folder with CSS, wallpaper and a layout, so a whole look can be shared as one thing. Themes
  contain no code.
- Parts from others run as separate programs that send libknight widgets over the bus, so a bad one can't
  take the panel down or read the user's windows.

### 4.8 Greeter and locker (M)

"Single process" cannot span login and lock: before login it runs as a system account, afterwards as
the user. *Proposal:* **one program, two modes.** A small privileged helper handles authentication, so
the drawing code never runs as root.

The compositor, not the locker, holds the lock. If the locker crashes, the screen stays locked.

*The locker is done:* `bw-lock` in `shell/lock`. The helper turned out to be PAM's own (`unix_chkpwd`), so nothing of
ours needs root. `bwos::auth` talks to PAM and `bwos::Naps` notices sleep. The greeter is still open.

### 4.9 Testing framework (M, build first)

- Script format, input injection, waiting on *state* instead of sleeping, screenshots
- Record a session and replay it; controllable clock
- Log, layout tree, surface and event dumps
- Runs headless in CI and on a real session

These interfaces can read every keystroke and window. They must be off by default, need explicit
enabling by the user, and never work while locked.

### 4.10 Missing for daily driving

COSMIC provides these and the design doesn't mention them:

- **BlackWind must build:** settings, notifications, launcher, portals (file picker, screenshots,
  screen sharing), permission prompts, display and keyboard configuration, idle and power handling,
  and panel controls for sound, network, Bluetooth and battery
- **Can be borrowed at first:** file manager, terminal, text editor, app store, screenshot tool

### 4.11 Linux compatibility, optional

**Decided 2026-12-24:** BlackWind is a platform of its own. Its core and its own programs know nothing of how
Linux desktops do things. Support for that comes as separate programs that speak systemb's bus on one side
and the Linux convention on the other. A session without them works, and just can't run Linux apps.

| Program | Linux convention | On BlackWind's side |
|---|---|---|
| `bw-wayland`, done | Wayland | An interface layer |
| `bw-linux-apps`, done | `.desktop` files, icon themes | Offers apps to systemb |
| `bw-dbus`, notifications, tray icons and screenshots done | D-Bus session bus | Calls on systemb's bus. It is the D-Bus daemon itself, so no other is needed. It passes file descriptors, with which Steam starts Proton. |
| Later, on `bw-dbus` | The other portals (screen sharing, choosing files), a permission manager for them, media keys, screen readers (AT-SPI), IBus and Fcitx | Shell, settings, libknight |
| `bw-x11`, done | X11, with our own server (4.4) | An interface layer |

### 4.12 When something crashes (M)

- The program that shows the session (`bw-screen`, `bw-nested`) starts again by itself, and the windows stay. *Done.*
  After too many crashes in a short time the session ends.
- If systemb, the compositor or another essential program crashes, that program shows an error on the full screen: what
  crashed, the last lines of the log, and a key that ends the session. *Not started.* It has to notice by itself, since
  nobody can tell it any more: its bus or output channel closes without the message that the session is over. So an
  ordinary end needs such a message first, and systemb must not stop the program when the compositor crashes. It draws
  the error with what it has loaded already, without the GPU.

## 5. Build order

```mermaid
flowchart LR
  M0[M0 Decisions and experiments] --> M1[M1 Headless skeleton]
  M1 --> M2[M2 Real screen, Wayland apps]
  M1 --> K[M3 libknight engine]
  M2 --> M4[M4 Daily-drivable session]
  K --> M4
  K --> M5[M5 Impersonation]
  M4 --> M6[M6 Lazy drawing and tasklets]
  M5 --> M6
  M4 --> M7[M7 Custom OS]
  M4 --> M8[M8 Native win32]
```

| Milestone | Contents | Done when |
|---|---|---|
| **M0** | Decisions D1–D6 and the three experiments below | Each experiment has a written yes or no |
| **M1, done** | `libbwos` for Linux, systemb, shared memory protocol, headless compositor, test framework | A script starts a session, opens a native window, clicks it and checks a screenshot, in CI |
| **M2a, done** | Wayland layer, basic window management, still on a screen in memory | A terminal, GTK 4 and Qt 6 apps and a browser run, take input and open menus |
| **Nested, done** | BlackWind in a window on an X11 or Wayland desktop, by an optional program. The compositor only knows a screen in shared memory | `./run.sh` on a real machine. `./install.sh` adds a session for greeters |
| **M2b, done in a virtual machine** | Real displays and input, by a program of its own. The compositor still only knows a screen in shared memory | A terminal and a browser are usable, from a greeter, on Ubuntu in a virtual machine. Still to do on real hardware |
| **M2c** | GPU buffers for apps and for drawing, done. A pointer drawn by the graphics card, done. Several monitors, done | A video plays smoothly at the size of a large monitor |
| **M3, done** | libknight engine with its own API, CSS, text, input methods, accessibility hooks | A small settings window runs, themed, with keyboard and non-Latin input |
| **M4a, done** | Shell: background, icons, panel, menus, launcher, Alt+Tab, notifications. Linux apps in the launcher, D-Bus emulation with notifications. Still on a screen in memory. | A Linux app is found in the launcher, started from it, shown on the panel, and notifies the user through D-Bus |
| **M4b, done** | X11 layer with our own server | xterm, a GTK 3 app, a Qt app on its X11 backend and a Wine program run, take input, and share the clipboard with Wayland apps |
| **M4c, done** | Customizable desktop: panels, an editor for them, themes | A user moves, adds and removes panels and their parts with the mouse, and hands the result to someone else as a theme |
| **M4d** | Greeter/locker, portals, the rest of 4.10 and 4.11 | A COSMIC user works on it for a week without switching back |
| **M5** | GTK4/libadwaita and Qt6 in parallel, growing the tested app list | First target: GNOME Console and qpwgraph run unmodified |
| **M6** | Lazy drawing for libknight windows, tasklets for the busiest messages | Lazy drawing beats the ordinary path in a benchmark, a server can change its ring format without breaking a running app, and turning either off breaks nothing |
| **M7** | Custom OS port | Changes stay inside `libbwos` |
| **M8, done** | Native win32 layer and its Wine driver | A win32 program with owned dialogs, menus and a custom title bar behaves as on Windows, without an X11 or Wayland layer in the session |

M5 is what makes BlackWind BlackWind. M4 is what makes it usable. Keeping them separate means a slow
M5 never blocks having a working desktop. M8 depends only on M4, so it can come before M5 to M7.

### Next work item: shared libraries, and GTK in Rust

**Asked for by the author on 2026-12-25. It comes before any further GTK or Qt feature.** No new C goes into the
GTK layer until it is done.

**What is wrong now**

- The engine, `knight/core`, is compiled into everything that uses it (`libs/bw-app`, `layers/win32`, `layers/x11`),
  and `libknight.so` contains another copy. Our other libraries are static too.
- `libknight.so` also contains a Wayland client, which is no business of the engine.
- `knight/layers/gtk4` is 47,000 lines of C, plus C that `generate.py` writes. That goes against D1, which allows C
  only for variadic functions.

**What it should be**

| Library | Language | Contents |
|---|---|---|
| `knight/core`, `libknight.so` | Rust, MIT | The engine, once. Programs, the shell and all layers load this one |
| `knight/layers/gtk4`, `libgtk-4.so.1` | Rust, LGPL | What is particular to GTK 4: its classes, functions and behaviour. Other major versions become layers next to it, each complete by itself |
| `libs/*` and `layers/native`, except `bwos` | Rust, MIT | A shared library each. `bwos` stays static |

- **Between our own libraries: [stabby](https://github.com/ZettaScaleLabs/stabby).** Each has a small interface crate
  with its types, its imports and one number, the major version of its ABI. Programs compare that number first and
  end with a message that names the library and both versions, instead of crashing.
- **No `gtk-shared` for now. Decided by the author on 2026-12-25:** the only reason to share is code that would exist
  twice, and nobody can predict how much that will be. So it is decided once all layers for GTK are built, by looking
  at what they really have in common.
- **The Knight front ends (`gtk4`, Qt's): plain `extern "C"`, not stabby,** both towards apps and
  towards `libknight.so`. Rust 1.97 can't define variadic functions, so those (54 in the headers of GTK 4.14) stay thin
  wrappers in C that pass on their arguments.
- **The engine checks everything that comes in through `extern "C"`,** as no compiler does it there:
  - the major version, before anything else works
  - the size of each struct, which the caller fills in as its first field
  - null pointers, lengths, text that isn't UTF-8, numbers that aren't in an enum
  - handles: one that was freed or never existed is refused, not followed
  - calls from the wrong thread, or before the library is open
  - panics, which never cross into the caller
  Each failure returns an error code, and what was wrong can be asked for as text. Nothing is ignored in silence.
  Tests call every function with wrong arguments.

**Tried out with a small library and program**

- Both sides must take types from the same interface crate. With a declaration each, stabby refuses a library that fits.
- If a type changes and the major version was forgotten, stabby notices when the function is first used, and the
  program ends. Its message is about 19 KB long, so the number has to be checked before anything else is called.

**Steps.** `./check.sh` passes after each, and only then does it go to `main`.

1. The interface crate, version check and shared library for the smallest one, `bwbus`. Installer, `run.sh` and tests
   learn to find libraries. An incompatible version becomes a test. **Done 2026-12-25,** and this is the pattern for
   the others:
   - `libs/bwbus` is the interface crate. It has the same Rust interface as before, so its users didn't change.
     `src/abi.rs` has what crosses over: a struct of functions, and the major version.
   - `libs/bwbus/shared` is `libbwbus.so`, with the actual code.
   - `libs/bw-abi` loads libraries when the program first needs them, not at link time. The system's loader would end
     the program with its own message about a missing symbol, before ours could say which versions don't fit.
     It looks next to the program and in the folder `lib` beside that one, and nowhere else.
   - After the number it compares the types too, so a forgotten new number gets a short message as well. Stabby's own
     comparison overlooks missing fields, so `bw-abi` has a stricter one.
   - Stabby's `Result` makes the compiler give up on larger types. `bw_abi::Outcome` replaces it.
   - `testing/libraries.sh` starts a real program without the library, with a broken one, with one that isn't ours and
     with another version.
2. The same for `knight/core`. Its Wayland client moves to a library of its own, and `knight/layers/c` becomes
   the checked `extern "C"` side of `libknight.so`. Check that no other file contains the engine. **Done 2026-12-25:**
   - `knight/core` is the interface crate, `knight/core/engine` the engine, and `knight/core/shared` makes
     `libknight.so` of that and `knight/layers/c`. Programs didn't change. `testing/libraries.sh` makes sure that the
     engine is in no other file.
   - `knight/layers/wayland` is the Wayland client. `libknight.so` loads it when a toolkit calls `kn_open`, so windows
     on something else could take its place.
   - An interface crate lists the functions of an object once. `bw_abi::table!` and `bw_abi::serve!` make both sides
     from that list, so they can't differ.
   - `knight.h` is version 2. Every struct starts with its size, functions return an error or have `kn_error`, and
     `kn_error_text` says it in words. Each kind of error is also printed once. `testing/apps/knight-wrong.h` calls
     every function wrongly, and `check.sh` fails if one is missing there. All 109 demos of GTK run without an error.
   - Not in the interface for our own programs yet, as none uses it: accessibility, and layout by a toolkit.
   - Found on the way, and older than this: GNOME's terminal showed no text with our GTK, because `AdwTabView` also
     draws its page for a thumbnail, which we took for drawing it in the window. Fixed.
3. The other libraries: `libbwwm.so`, `libbw_native.so`, `libbw32.so` and `libbw_app.so`. **Done 2026-12-25:**
   - The interface crates keep what is only data: types, constants, and how messages look as numbers. Everything
     that does something is in the library. `testing/libraries.sh` looks for each one's code in all other files.
   - Large things aren't copied on their way. Pixels and shared memory are lent for the length of a call. What a
     library keeps for longer, such as a picture that is still on screen, crosses as a `bw_abi::Keepsake`: it can be
     let go, or asked whether it is still there, without knowing what it is.
   - A program's windows belong to `libbw_app.so`, and `Session::ui` gives the program the same widgets.
   - `libbw32.so` has functions for C too, for the Wine driver. They check their arguments like those in `knight.h`:
     version, sizes, pointers, texts, and whether a connection is one. `build.sh` puts the library next to the driver, for
     both 64-bit and 32-bit programs.
   - Two crates stay static: `bwos`, and `bw-abi`, which is what finds the libraries.
4. `gtk4` in Rust. The C is replaced one file at a time in the same `libgtk-4.so.1`, so that it always
   runs, and the generator writes Rust. Each file is done when the comparison with stock GTK is no worse than before.
5. Native windows for the Knight front ends, see below.
6. Only then the rest of GTK 4 (printing, recent files, choosing apps and smaller things), and Qt 6.

**A setting for the front ends. Done 2026-12-25, asked for by the author.** "Theme other apps too" is off at first. When
it is on, apps from the launcher get `lib/front-ends` as the first folder of `LD_LIBRARY_PATH`. Only front ends are in
there, and they find `libknight.so` one folder up, so nothing else of ours gets in the way of an app's own libraries.

- `bw-linux-apps --start` does it, just before it becomes the app. So systemb and the shell still know nothing of
  Linux, and the setting counts for the next app without starting the session again.
- What an app starts inherits it, such as programs from a terminal. Flatpaks don't, and neither do setuid programs.
- `install.sh` builds the front end for GTK 4 if it can. Exceptions for single apps are still to come (section 4.6).

**Knight front ends use native windows, not Wayland. Asked for by the author on 2026-12-25,** so that apps with GTK or
Qt get lazy drawing in the compositor (M6) without a private Wayland extension.

- `knight/layers/native` becomes a library next to `knight/layers/wayland`, with the same functions, on top of
  `libbw_native.so`. `libknight.so` chooses when a toolkit calls `kn_open`: native in a BlackWind session, and Wayland
  where that isn't possible, such as on another desktop. `knight.h` and the front ends don't change.
- `bwwm` already has windows, popups, input, clipboard and dragging. Popups have to be placed and flipped at the edge
  of the screen by the library, which Wayland leaves to the layer.
- What is missing is the way in. `bw-native` gets its connection through the bus, with the `layer` grant. Apps from the
  launcher have neither, and those started in a terminal couldn't inherit it.
- **Decided by the author on 2026-12-25: apps connect directly.** Each one is a small layer of its own, with a new and
  weaker grant, `app`, instead of going through a program in between. Layers can't reach each other's memory already,
  and there is no further step for each picture and event.
- So a hostile app can talk to the compositor itself. Before any app gets the grant:
  - `app` allows only what an ordinary app needs: nothing of the shell, and no list of windows
  - the limits for each layer hold for apps, and there is one for how many can connect
  - the `hostile` scenarios run with this grant too
  - the format for lazy drawing gets fuzzed, once there is one
- Still to design: how systemb hands the connection to apps from the launcher, and what those started in a terminal
  do. Until then the latter use Wayland.

**Decided 2026-12-25:** use stabby. It is EPL-2.0 or Apache-2.0, and the FSF considers Apache-2.0 incompatible with
GPL-2.0-only. The front ends, which are what such apps link to, therefore don't use it themselves. `libknight.so`,
which they load, still does.

**Left out of M1 on purpose,** to be added when something needs it:

- Bus signals, and interface descriptions with versions
- Session files in the registry. The YAML reader already refuses what the registry can't hold.

**Left out of M2a:**

- Buffers in GPU memory. M2c brought them, see below.
- Drawing only what changed. It came later (`bwwm::changes`): layers compare new pictures with old ones, so apps
  that repaint everything cost less too, and `Record::changed` says what is different. For X11 and Wayland apps they
  only look at what was drawn. The compositor, or the program with the driver, redraws those places, and nothing if
  nothing changed. Without a graphics card, whole frames still go from the compositor to `bw-screen` and `bw-nested`,
  and those always tell the card or the desktop outside that everything is new.
- Fractional scale, input methods, touch, and window decorations for apps that don't draw their own
- Tiling. It came later (`compositor/src/tiles.rs` for the sums, `Desktop::arrange` for the rest): after anything
  has happened, the compositor compares what is on a workspace with its tiles and makes up for the difference, so
  that no single event has to. Layers hear that a window is a tile (`bwwm::TILED`) and say how small it can be
  (`Record::least`). Stacks of windows in one tile, as COSMIC has them, are still to do. `tiling*.yaml` test it.
- Opening apps again. It came later. The compositor describes all windows in terms of its own, and takes that
  description again in the next session (`compositor/src/desktop/earlier.rs`). It matches new windows by the name of
  their app, then by title. systemb says which apps run and asks them to end, and the shell keeps the file and starts
  the apps (`shell/desktop/src/memory.rs`). None of them knows of X11's or Wayland's own ways to do this.
  `again*.yaml` test it.
- Going on as another version without a new session. It came later. A program describes all its state in a form that
  says what is what (`bw_abi::Keep`, with the macro `keep!`), so that versions may differ in it. `bw_abi::hand_over`
  first runs the new program to try whether it can read that, and then replaces the old one in the same process, whose
  handles stay open. systemb begins with itself and then asks the others (`systemb/src/update.rs`). It, the compositor
  (`compositor/src/desktop/keep.rs`) and `dbus` can do this. While the shell starts again, the compositor keeps the pictures of its
  panels, so that nothing changes its size. Still to do, in this order: `win32`, `x11`, `wayland`, and `bw-screen`,
  which starts again for now. `update*.yaml` test it.
- An overview of all workspaces, their names, and dragging windows between them. The workspaces themselves came later
  (`compositor/src/spaces.rs`): each monitor has a row of its own, which only the compositor knows. Layers don't, so
  for apps a hidden workspace is like being covered. `workspaces*.yaml` and `hidden.yaml` test them.

**Left out of M2b:**

- Several things by the graphics card, which M2c began: the compositor says which window goes where, and `bw-screen`
  or `bw-nested` puts them together with OpenGL ES (`bwos::paint`, `bwwm::scene`), so that the compositor itself
  needs no driver. If a card can't do it, or fails later, the compositor draws as before, and the windows stay.
  `scenes.yaml` compares both ways of drawing.
- Pictures straight from the app's graphics memory work like this: a window can have one of them (`bwwm::Inlay`) on
  top of its own pixels, which are for title bars and shadows. Layers may use that after `Event::Direct`, and an app
  gets its memory back when the next picture is on screen. If that ends, layers copy again. The compositor only
  passes the memory on, and for screenshots asks the program with the driver if it can't read it. The `direct-*`
  scenarios test it. Still to do: memory that isn't arranged line by line.
- The graphics card moves the pointer. The program with the driver knows where the pointer is anyway, so the
  compositor only sends what it looks like (`Show::Pointer`), and moving it draws nothing. If the card can't, or the
  picture is too large for it, the compositor draws it. `bw-screen --draw-pointer` turns it off. `pointer.yaml` and
  `testing/vm/screen.py` test it.
- More than 60 frames a second, and showing frames exactly in step with the monitor
- Several monitors are parts of one large screen that begins at 0, 0. The program with the driver says where they are
  (`Input::Monitor`), and the compositor tells everyone (`Event::Monitor`, the main one first, and a workspace for
  each). `bw-screen` keeps the arrangement as rows from left to right (`screen/src/arrange.rs`), and Settings changes
  it with the methods `monitors` and `arrange`. Each monitor has pictures of its own on the graphics card, so a fast
  one doesn't wait for a slow one. Wayland apps get a `wl_output` for each, X11 apps RANDR and Xinerama, and win32
  programs a display for each, with the main one at 0, 0. `two-monitors.yaml`, `monitors*.yaml` and
  `testing/vm/screen.py` test it. Still to do: more than one graphics card, the same picture on two
- Choosing a resolution, scaling, rotation, and turning the monitor off when idle
- Settings for mice and touchpads, other than selecting windows by hovering. Touchpads tap to click and scroll naturally.
- The lights on the keyboard, touch screens, drawing tablets and gestures
- Graphics cards that are plugged in while it runs, unless the one in use has no monitor

**Left out of M3:**

- Animation, drag and drop, menus and other popups inside an app, lists with many rows, text over several lines
  that can be edited, and undo
- The versioned layout format, which nothing reads before lazy drawing in M6
- A connection to screen readers. The engine describes its windows in AccessKit's terms and carries out
  requests, but nothing passes them to AT-SPI yet. That belongs on top of `bw-dbus`.
- Real input methods. The engine supports unfinished text and says where the cursor is, but the only input
  method is a small built-in one for kana. IBus and Fcitx also belong on top of `bw-dbus`.
- Mirroring the layout for right-to-left languages. The text itself is handled.
- Fading a widget fades each part by itself, so overlapping parts show through. The CSS is a subset:
  no `calc()`, animations, `+` or `~`, attributes, or nested rules.
- Windows are drawn at scale 1, though the engine can draw at any scale

**Left out of M4a:**

- Files on the desktop, only apps can be there. There is no file manager yet either.
- Vector icons. Many Linux apps have nothing else, and show a letter instead.
- Buttons, icons and a history for notifications. `bw-dbus` reports one as closed only if the app closed it.
- Controls for sound, network, Bluetooth and battery on the panel, which need hardware to test
- More than one screen
- D-Bus services that start when called. `flameshot gui` needs that to copy if Flameshot isn't running yet
- Windows of the shell appear and disappear without animation

**Left out of M4c:**

- The real theme format. Its specification is being designed separately. Until then `libs/bw-app/src/themes.rs` has a
  small provisional one, which shouldn't grow and needn't stay compatible.
- Parts made by others, as separate programs that send widgets over the bus
- Desktop widgets, and icons that can be dragged. Those on the desktop are in the order they were added.
- Settings for shortcuts, window placement and corners of the screen, and a wallpaper for each monitor.
- Changing the panels with the keyboard alone, other than in the settings file. The editor's own buttons work,
  but selecting a part takes the mouse.
- Title bars of Linux and Windows apps keep the theme they started with until the next session

## 6. First experiments

Each is throwaway code that answers one question.

1. **Tasklet round trip. Done: [it works in Rust, but is not faster than a plain ring](../experiments/tasklet-roundtrip/README.md).** Extract a marked function and its dependencies, send it to another process,
   map it, call it. Compare with a plain message and with an ordinary shared memory ring.
   *If the ring is just as fast, tasklets are about format flexibility and flex, not speed. That is still
   a valid reason, but the design should say so.*
2. **Smallest impersonation. Done: [both run on one engine, pixel-identical](../experiments/button-impersonation/README.md).** One button window in GTK4 and in Qt6, unmodified binaries, one shared
   layout engine. *This is the riskiest assumption in the project. If Qt's binary layout is too
   costly, find out here.*
3. **Lazy window. Done: [it works, and resizing no longer waits for the app](../experiments/lazy-window/README.md).** One process sends a layout tree, another draws it, with one buffer node inside.
   Compare memory use and resize behaviour with an ordinary buffer.

## 7. Proposed non-goals

The design leaves this blank. Suggested for the first version:

- Qt Quick/QML, Qt5 and GTK3 impersonation (these apps still run with their real toolkits)
- Replacing the window manager on Windows
- Injecting code into a process that did not ask for it
- Being a general init system, or a D-Bus for other desktops

## 8. Proposed repository layout

Create each directory when its first code lands.

```
libs/bwos        OS abstraction
libs/bw-abi      loads our shared libraries and checks their versions
libs/bwbus       messages and client for the systemb bus
libs/bwwm        shared memory protocol, used by layers and compositor
libs/bw32        protocol between win32 programs and their layer
libs/tasklet     tasklet runtime and build step
knight/core      libknight.so: interface crate, engine, and the library itself
knight/layers/   what puts the engine in front of others: gtk4, and later qt6 and other versions
                 of GTK (being changed to this, see the next work item in section 5)
systemb/         session broker
compositor/
layers/          native (a library), wayland, x11, win32
shell/           desktop, settings
compat/          optional programs for other systems' apps: dbus, linux-apps, wine, and nested
greeter/
testing/         test framework and scenarios
tools/           developer utilities
experiments/     throwaway code from section 6
docs/
```

Licences per directory are in [LICENSING.md](../LICENSING.md).
