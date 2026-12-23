# Experiment 2: smallest impersonation

**Question:** can one unmodified GTK4 app and one unmodified Qt6 app run on a single shared layout
engine, or is Qt's binary layout too costly?

**Answer:** yes, they can, and Qt's binary layout is manageable. The compiler does most of that work.
The harder problem is behaviour that no header describes.

![Stock GTK4 and Qt6 above, the same two binaries on libknight below](result.png)

Top: the stock toolkits. Bottom: the same two binaries on libknight. The bottom two are identical
pixel for pixel.

```bash
make -j4 test
```

Needs Rust, a C++ compiler, `libgtk-4-dev qt6-base-dev xvfb xdotool imagemagick fonts-dejavu-core`, and
Ubuntu 24.04 on x86-64.

## What it does

- `apps/` holds two ordinary apps, built and linked against the stock toolkits only. Each subclasses a
  toolkit class and overrides a virtual function, to exercise struct sizes and vtable order.
- `engine/` is the shared Rust engine: layout, software drawing, X11 windows and input.
- `gtk4/` and `qt6/` are replacement libraries on top of it, using the real GLib and QtCore.
- `test.sh` runs each binary on both toolkits, clicks three times with a real pointer, checks the
  app's own callbacks ran, closes the window, and compares screenshots.

The app picks up libknight through `LD_LIBRARY_PATH`. The test checks that no stock GTK, QtGui or
QtWidgets library was loaded in that case.

## Findings

**Compiling the replacement against the stock public headers gives the right layout for free.** Struct
sizes, vtable order, symbol names and Qt's meta-objects (by running `moc` on the headers) all matched,
with no hand-written layouts.

**Missing functions can be stubbed automatically.** `stubs.py` adds every function the real library
exports. A stub stops the app and names the function and its caller, so apps produce their own to-do
list.

**Missing data cannot be stubbed.** Vtables and meta-objects must exist or the app will not start. They
also pull each other in: one `QPushButton` needed meta-objects for `QWindow`, `QScreen`, `QFont`,
`QPalette` and more.

**Headers do not say everything.** The real QtCore refuses to deliver events to widgets, leaving that to
QtWidgets. The app looked fine but its close handler silently never ran. A test caught it; nothing
crashed. Expect many of these, so each impersonated feature needs a test against the stock toolkit.

**Size so far:** engine 411 lines, GTK4 179, Qt6 253.

## How far this is from real apps

| App | Library | Functions needed | Implemented | Data missing |
|---|---|---:|---:|---:|
| GNOME Console | GTK4 | 75 | 3 | 0 |
| qpwgraph | QtGui | 112 | 4 | 2 |
| qpwgraph | QtWidgets | 333 | 19 | 9 |

GNOME Console also needs libadwaita and a terminal widget library that itself uses GTK4, so its real
need is larger.

## Not covered

Keyboard, focus, CSS, custom drawing, text shaping, horizontal layouts, high-DPI, Wayland, event filters,
libadwaita, and any toolkit version other than GTK 4.14 and Qt 6.4.

**This is not clean-room code.** It was written by an AI model that may have seen GTK and Qt source in
training, against headers that carry their own licences. Keep it as evidence. Do not copy it into
libknight unless decision D4 allows that.
