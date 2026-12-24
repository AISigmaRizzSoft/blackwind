# BlackWind

A full-stack, system-portable desktop environment, built mainly to flex and troll,
that a COSMIC user should still be able to daily drive.

Status: **M8, Windows programs**. There is a desktop with a panel, launcher, Alt+Tab and notifications, and a
settings window, all on BlackWind's own UI engine. Terminals, GTK and Qt programs and Chromium run too,
through Wayland or our own X server, and share the clipboard and drag and drop. Windows programs run in Wine
with a driver of our own, and need neither. All of it is still on a screen in memory, so there is nothing to
log into yet.

![Switching windows with Alt+Tab](testing/scenarios/shell-switcher.png)

## Try it

Needs Rust on Linux 5.4 or later, and libxkbcommon (`libxkbcommon-dev` on Debian and Ubuntu). It also tests
with real Linux apps, as far as they are installed, and says which ones it misses.

```bash
./check.sh
```

This runs everything CI does, ending with scripted sessions such as
[`click.yaml`](testing/scenarios/click.yaml): start a session, open a window, click it, compare the screen.
After an intended visual change, run `target/debug/bwtest --update SCENARIO.yaml` and look at the new images.

## How it fits together

```
        session.yaml
             |
          systemb ---------------- starts programs, routes calls between them
          /     \
 bw-compositor   components        shell, settings, tests
          \     /
     shared memory, one per layer  windows, pixels, input

     Linux apps -- bw-wayland      a layer for all of their windows
                   bw-x11          an X server that is a layer, too
                   bw-dbus         D-Bus, turned into calls on systemb's bus
                   bw-linux-apps   puts them in the launcher

  Windows programs -- bw-win32     a layer for their windows, through a driver for Wine
```

BlackWind is a platform of its own. The programs for Linux and Windows apps are optional: nothing else
knows about Wayland, X11, win32, D-Bus or `.desktop` files, and a session works without them.

| Directory | What it is |
|---|---|
| `libs/bwos` | The only code that calls the operating system |
| `libs/bwbus` | Messages and client for systemb's bus |
| `libs/bwwm` | Shared memory protocol between compositor and interface layers |
| `libs/knight` | libknight's engine: widgets, CSS, layout, text, drawing, input, accessibility |
| `libs/bw-app` | Connects the engine to a window, the keyboard and the user's settings |
| `systemb` | Session broker |
| `compositor` | Windows, focus, input, drawing |
| `layers/native` | Library for BlackWind's own windows |
| `layers/wayland` | `bw-wayland`, which Wayland apps connect to |
| `layers/x11` | `bw-x11`, our own X server and window manager, which X11 apps connect to |
| `layers/win32` | `bw-win32`, windows as win32 programs know them: owners, styles, frames of their own |
| `libs/bw32` | How win32 programs talk to `bw-win32`, for Rust and C |
| `shell/desktop` | `bw-shell`: background, icons, panel, launcher, menus, Alt+Tab, notifications |
| `shell/settings` | The settings window |
| `compat/dbus` | `bw-dbus`, a D-Bus session bus on top of systemb |
| `compat/linux-apps` | `bw-linux-apps`, which finds installed Linux apps |
| `compat/wine` | [The driver for Wine 9.0](compat/wine/README.md) |
| `testing` | `bwtest`, its scenarios, and programs for it to run |

| Shortcut | Action |
|---|---|
| Super | Launcher. Type to search, Enter to start, right click to put an app on the desktop. |
| Alt+Tab, Alt+Shift+Tab | Next or previous window. Escape cancels. |
| Super+Q | Close |
| Super+M | Maximize or restore |
| Super+H | Minimize |
| Super+left drag, Super+right drag | Move, resize |

A program can only do what its session file grants: `layer` to open windows, `shell` to be the desktop,
`apps` to offer apps for the launcher, `debug` to watch and control the session. A program with a `launcher`
name isn't started with the session but from the launcher. [`linux-apps.yaml`](testing/sessions/linux-apps.yaml)
is a complete session. systemb stamps every call with its sender and grants, so programs can't claim others.

## Settings

`~/.config/blackwind/settings.yaml` holds what the settings window saves, plus `wallpaper`, the path of a PNG
file, and `desktop`, the apps with an icon there.

## Making a window

[`shell/settings`](shell/settings/src/main.rs) shows how. The look is CSS: colors and widgets are in
[`base.css`](libs/knight/src/base.css), and the user can override anything in
`~/.config/blackwind/theme.css`. For example:

```css
@define-color accent #ff5c8a;
button { border-radius: 0 }
```

The keyboard layout comes from `XKB_DEFAULT_LAYOUT` and the related variables. Ctrl+Space turns on a small
input method for Japanese kana, which is there to test input methods with. It can't write kanji.

## Documents

- [Design thread](docs/design-thread-2026-12-15.pdf): the original design, unchanged
- [Implementation plan](docs/implementation-plan.md): what has to be built, in what order, and what must be decided first
- [Experiment 1](experiments/tasklet-roundtrip/README.md): a working tasklet, with measurements
- [Experiment 2](experiments/button-impersonation/README.md): one GTK4 and one Qt6 app on a shared engine
- [Experiment 3](experiments/lazy-window/README.md): a window the compositor draws from its layout
- [Licensing](LICENSING.md): MIT, except the LGPL toolkit replacements and Wine driver
- [`tools/abi_census.py`](tools/abi_census.py): measures how much of GTK4, libadwaita and Qt6 real apps import
