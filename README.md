# BlackWind

A full-stack, system-portable desktop environment, built mainly to flex and troll,
that a COSMIC user should still be able to daily drive.

Status: **M3, libknight engine**. BlackWind has its own UI engine, and a settings window made with it.
Terminals, GTK 4 and Qt 6 apps and Chromium run too. All of it is still on a screen in memory, so there is
nothing to log into yet.

![The settings window](testing/scenarios/settings-opened.png)

## Try it

Needs Rust on Linux 5.4 or later, and libxkbcommon (`libxkbcommon-dev` on Debian and Ubuntu). With `foot` and
`wl-clipboard` installed, it also tests those.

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
 bw-compositor   components        shell, greeter, tests
          \     /
     shared memory, one per layer  windows, pixels, input

     Wayland apps -- bw-wayland    is such a component, and a layer for all of them
```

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
| `shell/settings` | The settings window |
| `testing` | `bwtest`, its scenarios, and programs for it to run |

| Shortcut | Action |
|---|---|
| Alt+Tab | Next window |
| Super+Q | Close |
| Super+M | Maximize or restore |
| Super+left drag, Super+right drag | Move, resize |

A program can only do what its session file grants: `layer` to open windows, `debug` to watch and control
the session. systemb stamps every call with its sender and grants, so programs can't claim others.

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
- [Licensing](LICENSING.md): MIT, except the LGPL toolkit replacements
- [`tools/abi_census.py`](tools/abi_census.py): measures how much of GTK4, libadwaita and Qt6 real apps import
