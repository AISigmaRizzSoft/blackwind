# BlackWind implementation plan

This document records BlackWind's architecture, settled implementation choices, current status, and
the work that remains. The [README](../README.md) is the user guide; this file is for the project
itself. The original design discussion is in [design-thread-2026-12-15.pdf](design-thread-2026-12-15.pdf).

## Project shape

BlackWind is a desktop environment and a platform for its own programs. It has a compositor, a
session broker, a UI engine, and optional compatibility layers for Linux and Windows applications.
It can run as a nested desktop inside an existing X11 or Wayland session, or as a session that
drives the machine's displays and input devices.

The system is split so the core does not depend on other desktop standards:

```mermaid
flowchart TB
    Apps[Native and compatibility apps] --> Layers[Native · Wayland · X11 · Win32]
    Layers --> Compositor[Compositor]
    Shell[Shell · settings · lock screen] --> Native[Native layer]
    Native --> Compositor
    System[systemb: session and message bus] <--> Layers
    System <--> Shell
    Driver[bw-screen or bw-nested] <--> Compositor
    Compositor --> Display[Displays and input]
```

`systemb` starts and supervises programs, enforces their grants, and routes calls. The compositor
owns windows, focus, workspaces, tiling, input routing, and drawing. Layers adapt a client protocol
to the compositor's shared-memory interface. `bw-screen` drives real hardware; `bw-nested` presents
the same compositor in a window on another desktop.

| Area | Main code | Responsibility |
|---|---|---|
| Operating system access | `libs/bwos` | Linux services and the boundary for future OS ports |
| ABI loading and shared libraries | `libs/bw-abi`, `libs/*`, `layers/*/shared` | Versioned interfaces and runtime loading |
| Session broker | `systemb` | Process lifecycle, grants, app starts, and the system bus |
| Compositor | `compositor` | Windows, workspaces, tiling, focus, input, and scene composition |
| Screen driver | `screen` | DRM/KMS display and input; real-screen session entry point |
| UI engine | `knight/core` | Widgets, layout, CSS, text, drawing, accessibility model, input |
| Shell | `shell/desktop`, `shell/settings`, `shell/lock` | Desktop, panels, launcher, settings, and lock screen |
| Compatibility | `layers/wayland`, `layers/x11`, `layers/win32`, `compat/*` | Optional protocol and desktop integration |
| Tests and demos | `testing` | Scripted sessions, app fixtures, protocol probes, and visual checks |

## Architecture and settled choices

### Process and trust boundaries

- Programs receive only the capabilities granted by their session entry. `systemb` stamps calls
  with the sender and its grants; a caller cannot claim another program's identity.
- Each interface layer has its own shared-memory area. The compositor copies and validates records
  before using them. Shared memory is treated as untrusted input.
- Shell and application windows use the native layer. Wayland, X11, and Win32 are adapters for
  clients that need those interfaces.
- Screen capture, the lock state, clipboard routing, and drag-and-drop are coordinated by the
  compositor. Compatibility services translate external requests into those core operations.
- Test and debug access is capability-gated. It must not be available in a locked session.

### Libraries and language

The workspace is mainly Rust. The core and BlackWind libraries use MIT licensing. Toolkit
replacement code follows the relevant toolkit license; the Wine driver follows Wine's LGPL terms.
See [LICENSING.md](../LICENSING.md).

BlackWind's own shared libraries use interface crates and version checks. `bw-abi` loads them at
runtime and reports incompatible interfaces before calling across them. C interfaces validate
versions, struct sizes, pointers, strings, enum values, handles, and thread use; panics do not cross
the ABI boundary.

The `knight` engine is shared by BlackWind programs and the toolkit front ends. The GTK 4 front end
is being moved from C to Rust; C is retained for GTK's variadic entry points that Rust cannot
declare. The GTK and Qt application interfaces remain plain C ABI interfaces for compatibility.

### Compatibility boundaries

- **Wayland:** the layer serves apps that do not use Knight's native windows. The protocol set
  grows in response to real application needs.
- **X11:** `bw-x11` is a Rust server, not Xwayland. It implements the requests and extensions used
  by tested apps, and limits apps' ability to inspect or control other apps.
- **Win32:** `bw-win32` models windows directly. A thin Wine driver forwards requests and pixels;
  Wine continues to provide the rest of the Windows API.
- **D-Bus:** `bw-dbus` implements a D-Bus session bus, and nothing else. Programs of BlackWind can
  provide services on it, whose names apps can't take.
- **XDG:** `bw-xdg` is such a program. It has the services that Linux apps expect of a desktop, and turns
  them into calls to the shell. New portals belong there.
- **Nested mode:** `bw-nested` presents a BlackWind screen through the host desktop. It is an
  optional program and is not part of compositor policy.

## Current status

The project is at **M2b, real screens**. The desktop has a configurable panel shell, launcher,
window switcher, notifications, settings, themes, tiling, workspaces, multiple monitors, session
restore, and a lock screen. Native, Wayland, X11, and Wine applications can run; nested and real
screen sessions are supported. GTK and Qt toolkit impersonation remains a separate, large effort.

The implementation has advanced beyond parts of the original milestone names. In particular,
session restore, customizable panels, several monitors, GPU composition, the native Win32 layer,
and shared libraries already exist. Milestones below describe remaining outcomes, not a strict
historical sequence.

### Delivered foundations

- Linux OS support, the session broker, compositor, native layer, and scripted test framework.
- Shared-library ABI pattern for BlackWind's major libraries.
- Wayland, X11, and Win32 application layers, plus nested and real-screen entry points.
- Knight UI engine, settings, shell, notifications, themes, workspaces, tiling, multi-monitor
  placement, and session restoration.
- D-Bus services used by current apps, including notifications, tray icons, and screenshot portal
  support.
- Experiments for tasklets, a shared GTK/Qt engine, and lazy window drawing:
  [tasklet round trip](../experiments/tasklet-roundtrip/README.md),
  [button impersonation](../experiments/button-impersonation/README.md), and
  [lazy window](../experiments/lazy-window/README.md).

## Work ahead

### Reliability and usability

The local issue tracker is `/home/giygas/bw_bugs.md`; it is the live source for these reported
bugs. Keep its `[DONE]` markings in sync when fixes land.

- Stop test-framework environment variables from leaking into the launched session.
- Resolve windows reported as maximized while still using normal position and size.
- Update the audio popup's label when its slider changes.

### Desktop and Linux integration

- Add notification actions and click handling.
- The file chooser is there, for BlackWind settings and as an XDG portal. Flatpak apps also need the
  Documents portal, to reach files outside their sandbox.
- `org.freedesktop.appearance` is complete. Its `contrast` and `reduced-motion` say "no preference"
  until BlackWind has such settings.
- Add remaining portals, including screen sharing, with permission prompts.
- Shortcuts. The compositor knows all of them (`libs/bwbus/src/shortcuts.rs`): BlackWind's own, those that start an app,
  and those that apps want through X11 or the portal. Settings has a page to change them.
- Permission manager. systemb knows which app a process belongs to (`who-is`) and what the user lets it do (`may`),
  the shell asks, and Settings has a page with rules. That covers screenshots, reading the clipboard without a window,
  shortcuts everywhere, all keyboard shortcuts, keeping the screen on, notifications, the microphone and playing sound, and drives Flatpak's
  permission store and its override for sound.
- TODO, once there is a webcam to test with: permission for cameras. Through PipeWire it is like the microphone, but
  apps also open `/dev/video0` themselves. So apps that are denied a device need a fence, which would cover sound cards
  too, and Flatpaks their override for devices.
- A sound service of our own, instead of PipeWire and WirePlumber. It asks systemb for the permissions `microphone` and
  `sound` itself, and `bw-pipewire` goes.
- Build a native screenshot tool, part of the shell and reached by a shortcut. It covers every monitor,
  in front of everything, full-screen windows and panels too, which apps such as
  Flameshot can't do reliably on Wayland. It needs neither portals nor D-Bus. Choosing an area or a window, drawing,
  text, shapes, pixelating, saving and copying are there ([design](../design/screenshot-tool.png)). Still to do: the
  tool properties and "magic" operations, once they are designed, and the portal's question using the same interface.
- D-Bus services start on demand: `bw-dbus` finds them, systemb starts them. Apps need that to save
  their settings (dconf).
- Build the remaining daily-use controls and integrations: notification history and controls,
  screen/keyboard configuration, idle and power handling, and panel controls for sound, network,
  Bluetooth, and battery.
- A greeter is still future work. The lock screen is implemented and keeps the compositor locked
  if the locker crashes.

### Protocol and app coverage

- Implement Wayland protocols as app requirements establish their priority. The current support is
  intentionally a subset, not a claim of full protocol coverage.
- Continue growing the tested application set across GTK, Qt, X11, Wayland, and Wine.
- GTK 4 and libadwaita front ends are the first toolkit replacement target. Qt 6 follows after
  research and a working GTK path. Choose the real or replacement toolkit per app from a tested
  list; Flatpak apps need a suitable runtime or extension.
- Complete support needed for robust GTK/Qt front ends, including native windows, popups, layout,
  and application-specific behavior. Test each feature against the stock toolkit.
- Preserve application isolation while adding compatibility: malformed client input must not
  crash the compositor or reveal another app's windows or input.

### Performance and platform work

- Lazy drawing for Knight windows should allow the compositor to resize responsive UI while an app
  is busy. Keep the ordinary buffer path as a working fallback and enforce limits on app-provided
  layout data.
- Tasklets are an optional transport and format-evolution mechanism. The experiment found no speed
  gain over a shared-memory ring, so adoption depends on a concrete compatibility benefit and must
  retain an ordinary IPC fallback.
- Finish remaining graphics and display work as needed: non-linear GPU memory layouts, refresh
  synchronization, monitor modes/scaling/rotation, mirroring, and additional GPU arrangements.
- A future custom OS port should keep platform-specific changes inside `bwos`. It is not a blocker
  for Linux desktop work.
- Improve failure reporting for essential session components. `bw-screen` and `bw-nested` restart
  after crashes; a clear full-screen diagnostic for a crashed compositor or broker remains open.

## Milestones and completion criteria

| Milestone | Outcome | Status / exit condition |
|---|---|---|
| M1: headless platform | Broker, compositor, native layer, and scripted session checks | Delivered; a test session opens and interacts with a native window |
| M2: app layers and screens | Wayland apps, nested mode, then real displays and input | Core delivered; real-screen coverage is tested in a virtual machine, with hardware coverage still important |
| M3: Knight engine | Own UI engine and API for BlackWind programs | Delivered for current shell and settings needs; broad toolkit coverage is separate |
| M4: usable desktop | Shell, settings, Linux integration, portals, and daily-use details | In progress; finish the remaining desktop integrations and usability issues above |
| M5: toolkit front ends | GTK 4/libadwaita first, then Qt 6, with a growing tested app set | In progress; initial target is GNOME Console and qpwgraph running unmodified |
| M6: lazy drawing | Measurable benefit over the buffer path, with safe fallback | Not complete; benchmark and compatibility criteria above |
| M7: custom OS | Port platform calls behind `bwos` | Future work |
| M8: native Win32 | Windows apps through the Win32 layer and Wine driver | Core layer delivered; expand graphics and app coverage as needed |

## Working rules

1. Keep the system usable while toolkit replacement and performance work continue.
2. Prefer a small, tested compatibility surface over claiming complete protocol support.
3. Keep optional compatibility services outside the core and make their absence explicit.
4. Preserve a correct fallback for GPU, lazy drawing, and tasklet paths.
5. Test changes with real applications as well as protocol or unit fixtures when practical. The
   repository's `./check.sh` is the full project check; visual changes use `bwtest --update` only
   after reviewing the resulting screenshots.
6. Update this plan when architecture decisions or milestone status change. Use the issue tracker
   for concrete bugs and the plan for broader project direction.
