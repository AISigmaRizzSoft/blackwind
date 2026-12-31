# BlackWind

A full-stack, system-portable desktop environment, built mainly to flex and troll,
that a COSMIC user should still be able to daily drive.

Status: **M2b, real screens**. There is a desktop with panels to arrange as you like, launcher, Alt+Tab
and notifications, a settings window, and themes, all on BlackWind's own UI engine. Terminals, GTK and Qt programs and Chromium run too,
through Wayland or our own X server, and share the clipboard and drag and drop. Windows programs run in Wine
with a driver of our own, and need neither. It runs in a window on the desktop you
have, or as a session of its own that drives the screen, keyboard and mouse itself.

![Switching windows with Alt+Tab](testing/scenarios/shell-switcher.png)

## Try it

Needs Rust and a C compiler on Linux 5.4 or later, and libxkbcommon, libinput 1.19, libseat and libudev.
[DEPENDS.md](DEPENDS.md) lists everything, also for Arch, and what is optional. On Debian and Ubuntu:

```bash
sudo apt install gcc libc6-dev pkg-config libxkbcommon-dev libinput-dev libseat-dev libudev-dev fonts-dejavu-core
```

This opens BlackWind in a window on the X11 or Wayland desktop you are using:

```bash
./run.sh
```

Close the window to end it. Nothing is installed. The apps in its launcher are your real ones, with your real
files. What runs is in [`sessions/nested.yaml`](sessions/nested.yaml).

- Your desktop keeps its own shortcuts, such as Super and Alt+Tab. Tap Ctrl+Shift to send those to BlackWind,
  and again to stop. The window's title says so when the desktop allows it.
- The keyboard layout is the system's, from `localectl`. Set `XKB_DEFAULT_LAYOUT` for another, such as
  `XKB_DEFAULT_LAYOUT=de ./run.sh`.
- The clipboard isn't shared with your desktop.
- A program that only runs once, such as Firefox, may open its window on your desktop, or complain, if it is
  open there already.
- On Wayland, a desktop that doesn't draw title bars for others, such as GNOME, shows the window without one.
  With a scaled screen the picture is enlarged, so it is blurry.

## Install it

```bash
./install.sh
```

Then choose BlackWind in your greeter. Run it as yourself; it asks for root once it has built. Run it again to
update. Everything is in `/opt/blackwind`, except the file that greeters look for,
`/usr/share/wayland-sessions/blackwind.desktop`. This removes all of it:

```bash
/opt/blackwind/uninstall.sh
```

- Real screens are new, and tested in a virtual machine only. Ctrl+Alt+F3 leads to a text console if something
  is wrong, and Ctrl+Alt with the F key of your session leads back.
- The graphics card puts the windows together if it can, and takes the pictures of apps that draw with it as they
  are. The log says `draws from the memory of apps, without copies` then. Other windows are copied by the processor.
- It uses all monitors on one graphics card, each at its preferred size. Settings has a map of them if there are
  several: drag them to where they stand, choose the main one, which has the panels, or turn one off. This is kept in
  `~/.config/blackwind/monitors.yaml`. Monitors on a second graphics card stay off.
- [Settings, Integration](#other-apps) needs two parts that `install.sh` builds if it can: the stand-in for GTK 4
  (`libgtk-4-dev` on Debian and Ubuntu, a C compiler and Python), and the driver for Wine, for which
  [its page](compat/wine/README.md) has the list. Without them, their switches are gray. Run it again after GTK was
  updated.
- The [lock screen](#lock-screen) is new too. The screen never turns off by itself.
- If the program that drives the screen crashes, it starts again and your windows are still there.
- If it returns to the greeter, `~/.local/state/blackwind/session.log` says why.
- The system's `PATH` stays as it is. systemb adds BlackWind's folder for the programs in its session.

## Test it

```bash
./check.sh
```

It also tests with real Linux apps, as far as they are installed, and says which ones it misses.

This runs everything CI does, ending with scripted sessions such as
[`click.yaml`](testing/scenarios/click.yaml): start a session, open a window, click it, compare the screen.
To test real screens and input, this starts Ubuntu in a virtual machine and logs in there. It needs QEMU, but not
root:

```bash
cargo build --release --workspace && testing/vm/screen.py
```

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
                   bw-dbus         a D-Bus session bus
                   bw-xdg          notifications, tray icons, screenshots and so on for them, over D-Bus
                   bw-linux-apps   puts them in the launcher
                   bw-pipewire     keeps them from the microphone and from playing sound, if you want that

  Windows programs -- bw-win32     a layer for their windows, through a driver for Wine

     Your desktop -- bw-nested     shows the compositor's screen in a window there
```

BlackWind is a platform of its own. The programs for Linux and Windows apps, and for running in a window, are optional: nothing else
knows about Wayland, X11, win32, D-Bus or `.desktop` files, and a session works without them.

| Directory | What it is |
|---|---|
| `libs/bwos` | The only code that calls the operating system |
| `libs/bw-abi` | Finds and loads our shared libraries, and checks that they fit |
| `libs/bwbus` | Messages and client for systemb's bus. `shared` in it is the library itself, `libbwbus.so` |
| `libs/bwwm` | Shared memory protocol between compositor and interface layers: `libbwwm.so`. The other libraries below consist of an interface and `shared` too |
| `libs/bwtext` | `libbwtext.so`: fonts, laying text out and drawing it, for libknight and the compositor's debug window. It brings a font for systems without any, and `psf2rust.py` there makes any PSF2 console font that one |
| `libs/bw-app` | `libbw_app.so`: connects the engine to a window, the keyboard and the user's settings |
| `libs/cliche` | `libcliche.so`: checks, installs and finds themes in the [Cliché format](cliche/core.md) |
| `shell/svg` | `bw-svg`, which draws SVG pictures for `libbw_app.so`. It locks itself in first, as SVG files can come from anyone |
| `knight/core` | libknight for our own programs. `engine` in it has the widgets, CSS, layout, drawing, input and accessibility, and `shared` makes `libknight.so` of it |
| `knight/layers/c` | The part of `libknight.so` for toolkits in other languages: plain C functions that check everything |
| `knight/layers/wayland` | `libknight_wayland.so`: windows for those toolkits |
| `knight/layers/gtk4` | A stand-in for GTK 4 that draws with `libknight.so` (being written) |
| `systemb` | Session broker |
| `compositor` | Windows, focus, input, drawing |
| `screen` | `bw-screen`, which shows that on the computer's own screen, with its keyboard and mouse |
| `layers/native` | `libbw_native.so`: BlackWind's own windows |
| `layers/wayland` | `bw-wayland`, which Wayland apps connect to |
| `layers/x11` | `bw-x11`, our own X server and window manager, which X11 apps connect to |
| `layers/win32` | `bw-win32`, windows as win32 programs know them: owners, styles, frames of their own |
| `libs/bw32` | `libbw32.so`: how win32 programs talk to `bw-win32`, for Rust and C |
| `shell/desktop` | `bw-shell`: background, icons, panels, quick settings, their editor, launcher, menus, Alt+Tab, notifications, tray |
| `shell/settings` | The settings window |
| `shell/lock` | `bw-lock`, which asks for the password while the screen is locked |
| `shell/clipboard` | `bw-clipboard`, which remembers what was copied and shows it on Super+C |
| `shell/screenshot` | `bw-screenshot`, which takes pictures of the screen when you press Print Screen |
| `shell/files` | `bw-files`, which has the user choose files and folders, for the settings and other programs |
| `compat/dbus` | `bw-dbus`, a D-Bus session bus. Starts services that apps call. `messages` in it is `libbw_dbus.so`, which reads and writes D-Bus messages |
| `compat/xdg` | `bw-xdg`, what Linux apps expect of a desktop: notifications, tray icons, files that the user chooses, screenshots, keeping the screen from locking, shortcuts, and how they should look |
| `compat/pipewire` | `bw-pipewire`, which has PipeWire keep to what apps may do. For as long as BlackWind has no sound service of its own |
| `compat/linux-apps` | `bw-linux-apps`, which finds installed Linux apps, and starts them with the front ends if the user wants that |
| `compat/nested` | `bw-nested`, a window on another X11 or Wayland desktop |
| `sessions` | The session to use, and the script that starts it |
| `install` | What `install.sh` needs |
| `compat/wine` | [The driver for Wine](compat/wine/README.md) |
| `testing` | `bwtest`, its scenarios, and programs for it to run |

| Shortcut | Action |
|---|---|
| Super | Launcher. Type to search, Enter to start, right click to put an app on the desktop or a panel. |
| Super+Enter | A terminal. The settings say which one, under Session. |
| Alt+Tab, Alt+Shift+Tab | Next or previous window. Escape cancels. |
| Super+Q | Close |
| Super+M | Maximize or restore |
| Super+H | Minimize |
| Super+1 to 9, Super+0 | Go to that workspace, or to the last one |
| Super+Ctrl+arrows | Next or previous workspace |
| Those for workspaces with Shift | Take the window along |
| Super+Y | Tile the windows of this workspace, or let them float again |
| Super+arrows | Go to the window there, also on another monitor |
| Super+Shift+arrows | Move the window there: among the tiles, or to the next monitor |
| Super+O | Tiles above each other instead of next to each other, or the other way around |
| Super+G | Let one window float above the tiles, or not |
| Super+L | Lock the screen |
| Print Screen | Take a [screenshot](#screenshots) |
| Super+C | [What was copied before](#clipboard-history) |
| Super+Escape | Take the keyboard back from an app that gets all keys, or give it again |
| Super+left drag, Super+right drag | Move, resize |

Games may keep the pointer to themselves while they have the keyboard. Super and Alt+Tab get you out.

On a touchpad, apps hear of fingers that swipe, pinch or rest, so that they can go back a page or zoom, for example. BlackWind
itself does nothing with these yet.

**Shortcuts** in the settings has other keys for all of these except those with the mouse, or none. It also starts apps with keys of your choice.

![Shortcuts in the settings](testing/scenarios/shortcuts-own.png)

Apps can have shortcuts that work while you use another one, such as to pause the music or mute a call, if you
[allow it](#permissions): X11 apps by grabbing keys of the root window, and others through the portal
`org.freedesktop.portal.GlobalShortcuts`. The settings list those of all open apps, and can change them too. If two want the
same keys, BlackWind goes first, then the apps that you start with keys, and then whoever asked first. An app gets no keys that
are for typing. Those that listen to the whole keyboard for push to talk, instead of saying which key they want, only hear it in their own window.
Session files from before this need `grants: [awake, shortcuts]` for `bw-xdg`.

Virtual machines, remote desktops and the like can ask for all keys, also those above, while their window has the
keyboard. A notification says so the first time.

X11 and Wayland apps that show a film can keep the screen from locking by itself, for as long as their window can be
seen. Many ask over D-Bus instead, through `org.freedesktop.ScreenSaver` or the portal `org.freedesktop.portal.Inhibit`,
which `bw-xdg` answers. These don't say which window it is for, so it lasts until the app takes it back or quits, even if
its window is hidden.

Wayland apps can also hear when you are away and back, so `swayidle` works, for example.

A program can only do what its session file grants: `layer` to open windows, `shell` to be the desktop, `screenshot`
to take pictures of the screen, `apps` to offer apps for the launcher, `screen` to show the screen and send input,
`awake` to keep the screen from locking, `shortcuts` to have some for apps, `permissions` to change what apps may do,
`lock` to unlock the screen, `debug` to watch and control the session. A program with a `launcher`
name isn't started with the session but from the launcher. [`nested.yaml`](sessions/nested.yaml)
is a complete session. systemb stamps every call with its sender and grants, so programs can't claim others.

systemb also knows which app each process belongs to, also if the process detaches itself. What you start in a terminal
counts as part of the terminal, unless the launcher has an entry for that program. This is what
[permissions](#permissions) go by. An app can't be told apart from another if a program outside of
BlackWind, such as systemd, starts it.

## Settings

`~/.config/blackwind/settings.yaml` holds what the settings window saves, plus `desktop`, the apps with an icon
there, and `panels`.

![Choosing a wallpaper](testing/scenarios/wallpaper-day.png)

`wallpaper` is the path of a PNG, JPEG, WebP, GIF or SVG file, or a wallpaper of an [installed theme](#themes). Of a GIF you see the first picture. Text in SVG files needs fonts that are installed for all users. The settings window lists those in your pictures folder, up to
three folders deep, and in `backgrounds` where the system keeps data (`XDG_DATA_DIRS`). Each monitor shows as much of
the picture as fits its shape. Color profiles are ignored, so photos in a wide gamut look a little pale.

`desktop-icons` says where the icons are: `nowhere`, `main` for the main monitor, or `all`.

Some of them change how all apps are used, whatever they are made with:

- `swap-escape`: Caps Lock and Escape change places. Shortcuts of the program that drives the screen, such as
  Ctrl+Alt+F3, aren't affected.
- `caps-lock`, `num-lock` and `scroll-lock`: whether these are on after logging in. All apps share them, and the
  lights of the keyboard show them.
- `hover`: the window under the pointer gets the keyboard, without coming to the front. The pointer has to stay for
  `hover-delay` (ms), and places within `hover-margin` (pixels) of an edge don't count, on either side of it. Nothing
  is selected while a menu, the launcher or Alt+Tab is open or a button is held.

`terminal` is the app that Super+Enter starts: its name in the launcher, or its id, such as `kitty` or `org.kde.konsole`.
Without it, BlackWind takes the first one that it knows. Only apps in the launcher can be started.

`shortcuts` has those that aren't as usual, such as `{close: Super+W, "start:kitty": Super+T}`. Empty text is for none, and the
names of keys are those of a US keyboard.

## Settings of apps

![Settings that an app describes](testing/scenarios/app-settings-changed.png)

The search in the settings window finds settings on all pages by name or description, and Enter opens the first one.
Each setting that was changed has a **Reset** button next to it, which is only a symbol in a narrow window.

An app can have its settings in the settings window, without any code there. It installs a file `APP.yaml` in
`blackwind/settings`, in `~/.local/share` or in another folder where the system keeps data (`XDG_DATA_DIRS`):

```yaml
name: Editor
program: editor
sections:
  - id: view
    title: View
    tags: [appearance]
    settings:
      - {key: wrap, name: Wrap lines, about: At the edge of the window, type: switch, default: false}
      - {key: width, name: Width, if: wrap, type: slider, min: 40, max: 200, step: 10, unit: letters, default: 80}
      - {key: tab, name: Tab, type: choice, choices: [2, 4, {value: 8, name: Eight}], default: 4}
subpages:
  - id: more
    title: Editor
    tags: [apps]
    sections: []
```

- `tags` says on which pages a section is, or the link to a subpage: `appearance`, `apps`, `display`, `input`,
  `integration`, `privacy`, `session`, `shortcuts` and `windows`. It can have several. Without any, or with one that
  isn't known, it is `apps`. The main page is only for BlackWind's own. Pages are sorted by title,
  and settings stay in their order.
- A section can also be a group: `{tag: brushes, title: Brushes, tags: [appearance]}`. Sections with the tag `brushes`
  are together on the pages of the group then, below its title. Without a `title`, there is only a line. The groups of
  BlackWind can be used too (`colors`, `desktop` and `themes`, all in Appearance), and those of other apps as `APP/TAG`.
  A group can't be in another one.
- On a page, sections without a group come first, then the groups, and then under "Apps" what apps have there without a
  group.
- `type` is `switch`, `slider` (whole numbers), `choice`, `text` (it can have a `placeholder`) or `color` (`"#RRGGBB"`).
  Each needs a `default`. With `if`, a setting is only shown while that switch, above it, is on.
- What the user chooses is in `~/.config/blackwind/apps/APP.yaml`, as `key: value`. What isn't there has its default.
- `program` is for programs of the session: this one gets a call `settings-changed` after each change.

A file that is wrong is listed under "Apps", with the reason.

BlackWind's own sections are in the code, and [a file](shell/settings/src/blackwind.yaml) says where they are, by their
`shell-unit`. A copy in `~/.local/share/blackwind/settings/blackwind.yaml` counts instead, for other tags.
With `header: false`, one of these sections doesn't show its title where a page or a group begins with it.

Programs of the session can show a page or section with the call `show` to `settings`, with `section: APP/ID`.

## Other apps

![The page about integration](testing/scenarios/settings-integration.png)

"Integration" in the settings is about apps that weren't made for BlackWind. The first two switches are off at first,
and count for apps that you open from the launcher afterwards.

- "Unify user interface", or `front-ends: true`, gives apps BlackWind's look. It is experimental: they get our stand-in
  for their toolkit, so far for GTK 4. Flatpak apps bring their own GTK and stay as they are.
- "Wine integration", or `wine-driver: true`, has Windows programs talk to BlackWind directly instead of through X11.
  It is for Wine 9.0 and 11.23; other versions, and Steam's Proton, stay as they are. There is no Direct3D, OpenGL or Vulkan yet.
  Close all programs of a Wine prefix for it to change over.
- "XDG", or `xdg-apps: false`, is about the apps that are installed on Linux. Without it, the launcher has none of them,
  and neither do Super+Enter and the desktop.
- Apps from Wine bottles aren't there yet.

## Icons of windows

![Windows with icons of their own](testing/scenarios/icons-switcher.png)

Panels and Alt+Tab show the icon that an app has for its window, and otherwise the one from the launcher. X11 apps say it
with `_NET_WM_ICON`, or with pixmaps in `WM_HINTS`, and Wayland apps with `xdg-toplevel-icon`, as pictures. An icon that is
only a name counts as none. Windows programs have one for the window or its class.

## Tiles

![Windows of all kinds as tiles](testing/scenarios/tiling-layers-all.png)

Super+Y, or "Tile windows" in the ⋮ menu, has the windows of a workspace share its room, and each workspace is on its
own. A new window takes half of the one in use, along its longer side. Dialogs, and windows with only one size, float
above. So does any other with Super+G. When tiling ends, all of them are as large as before, and where they were.

The space between tiles resizes them, and Super with the right button from anywhere on one. Dragging a tile shows where
it would go: the others make room there. A tile is never smaller than its app allows, as long as there is enough room.
Some apps don't say what they need, and just won't be smaller. They get that room as well, after a moment.

With `tiling: true` in the settings, workspaces have tiles from their first window on.

## Open apps again

After logging in, the apps that were open in the last session open again. Their windows go where they were: to the same
monitor, workspace and tile, in the same size and order. What is open inside is up to each app; when you log out, they are
asked to end and have 4 seconds to save it. "Open apps again" in the settings, or `reopen: false`, turns this off.

- It works after a crash or a power cut too, as the shell writes down what is open whenever that changes, and once a
  minute for windows that were only moved. The file is `~/.local/state/blackwind/session-screen.yaml`, and has the titles
  of your windows in it. Sessions in a window have one of their own.
- If the session ends within 20 seconds after opening them, one of them could be the reason. The next time none opens.
- Apps that weren't started from BlackWind's launcher, but from a terminal for example, open again if the launcher has an
  app with the name that their window goes by. What Steam has started doesn't, but Steam does.

## Update without logging out

`./install.sh` can run while you use BlackWind. A little later the shell says that another version is installed, and
"Restart BlackWind" in the ⋮ menu changes to it. Your windows stay as they are, also if you are just dragging one.

- systemb, the compositor, `wayland`, `x11`, `win32`, `dbus` and `xdg` write down all that they know, and the new version
  of each goes on from there in the same process, with all connections open. It first tries whether it can read that. If
  not, the old one simply goes on until you log in again. The notification at the end lists those.
- The shell, the lock screen, and the program that drives the screen start again. What was open in the shell closes, such
  as a menu, and monitors may blink. A locked screen stays locked.
- Linux apps and Windows programs stay connected, and don't notice. Only a session in a window has a part that always
  stays the old one, `nested`.
- If a Wayland app is stuck and has more waiting for it than there is room for, `wayland` stays the old one, too.
- With many pictures of apps in memory, their layer takes a moment: about 0.7 seconds for 400 MB.
- If an update changes how the compositor talks to programs, it needs a new session, and the notification says so.
- `~/.local/state/blackwind/session.log` says what happened.

## Lock screen

![A wrong password](testing/scenarios/lock-wrong.png)

Super+L and "Lock screen" in the menu lock it. It also locks when the computer wakes up, unless `lock-asleep` is false,
and after `lock-after` minutes without a key or the mouse, if that isn't 0. Something in full screen holds that up.

- The compositor does the locking. While locked it shows only the windows of `bw-lock`, and nothing else gets keys, the
  pointer or what was copied. If `bw-lock` crashes the screen stays locked, and it starts again.
- Only a program with the `lock` grant can unlock, and `bw-lock` is the only one that has it. Without such a program
  the screen can't be locked at all.
- The password is that of your user. PAM checks it with the rules in `/etc/pam.d/login`, or `/etc/pam.d/blackwind` if you
  make one. Nothing of ours runs as root.
- Apps go on while it is locked, but draw only once a second.
- Text consoles aren't part of the lock. Log in on one with Ctrl+Alt+F3 if something is wrong. If you started BlackWind
  from a console instead of a greeter, whoever goes there finds you logged in.
- After waking up, the monitor may show the old picture for a moment.

## Panels

![Dragging a clock onto the panel](testing/scenarios/panels-adding.png)

Everything on a panel is a widget. Right click the desktop or a panel and choose *Edit widgets*. Drag widgets onto a
panel, between panels, or back into the editor to remove them. Drag its title to move the editor out of the way. Drag a panel to another edge. Every change can be undone. There can be up to 8
panels, along a whole edge or only as long as they need.

Click a widget there to choose how it looks. The clock has the time alone, the date with it, or both large; the audio one
has a slider for the speaker or the microphone, or a button that opens both. *Automatic* goes by the room there is, so
the clock at the side of the screen has no date.

A panel can also hide until the pointer rests at its edge for a moment. Windows get its place then. It stays while
one of its menus is open, and the launcher brings it too. Between two monitors, where the pointer doesn't stop, it
takes a little longer to appear, so that just passing by doesn't bring it.

With several monitors, each panel can be on all of them, on the main one, or on a certain one. A panel that is on all
is the same everywhere, so changing one changes them all. Dragging a panel to another monitor moves it there. If its
monitor isn't connected, a panel isn't shown until it is again, unless no other panel is left.

The same as text, where `app` takes an app's id, and `monitor` is `main` (also if it is missing), `all` or a name such
as `HDMI-A-1`:

```yaml
version: 4
panels:
  - {edge: top, length: full, parts: [session, space, {clock: time}, space, tray, quick-settings]}
  - {edge: bottom, monitor: all, length: fit, hides: true, parts: [launcher, workspaces, {app: foot}, windows]}
quick-settings: [tiling, dark, screenshot, {audio: speaker}, {clock: large}]
desktop-widgets:
  - {widget: clock, at: [1000, 0], monitor: all}
```

The tray has the icons of apps that go on running without a window. Any program on systemb's bus can put an icon there,
with `tray-set`; apps for Linux do it over D-Bus (StatusNotifierItem). Not supported yet are the older way over X11 (XEMBED), icons of
Windows programs, and icons that exist only as SVG, which show the first letter of the app instead.

A file with an older `version`, or without one, gets what is new since then: the tray, the numbers for workspaces, and
the quick settings in place of the session menu. That menu is still on the desktop, and a widget to put back.

## Quick settings

![The quick settings](testing/scenarios/quick-settings-open.png)

The button at the right end of the panel opens them. They are made of the same widgets as the panels: small ones three
across, wide ones in a row of their own. While you edit widgets, click that button, and they open for dragging things in,
out and around. *Copied before* is what Super+C shows, and *Restart* starts BlackWind again without closing anything.

## Widgets on the desktop

![Widgets on the desktop of two monitors](testing/scenarios/desktop-widgets-open.png)

Drag any widget from the editor or a panel onto the desktop, and it stays there, behind all windows. Near an edge or the
middle of the screen, it goes exactly there. It can be on one monitor, the main one or all of them, as panels can.

In the file, `at` says where, in thousandths of the free room: `[0, 0]` is the upper left corner, `[1000, 1000]` the lower
right one, and `[500, 500]` the middle. So it stays in its corner on a monitor of another size.

## Widgets on the lock screen

![Choosing what is on the lock screen](testing/scenarios/lock-editor-other-monitor.png)

*Settings* → *Appearance* → *Lock screen* has a small picture of it. Drag the clock, the password and other widgets there
to where they should be, or use the arrows. On the lock screen itself, nothing can be moved.

Only widgets that are made for it can go there, which are clocks and audio so far. The password can be moved, but not
removed. It is in front of the others and has the keyboard, and if its monitor isn't connected, it goes to the main one.
If two widgets are in the same place, the later one is in front.

The file has them as `lock-screen`, in the same way as `desktop-widgets`:

```yaml
lock-screen:
  - {widget: {clock: large}, at: [500, 240], monitor: all}
  - {widget: password, at: [500, 700], monitor: all}
```

## Workspaces

![Numbers for workspaces on the panel](testing/scenarios/workspaces-first.png)

Each monitor has its own workspaces, and there is always one empty one at the end. Empty ones in between go away when you
leave them. The numbers on the panel go to a workspace, and the menu of a window in the window list can move it to
one. A window that you are dragging comes along too. Shortcuts work on the monitor where the pointer is, those with Shift
on the one with the window.

Window lists show what is on their monitor now, and the windows of monitors that have no list. Alt+Tab only has the
windows of workspaces that are shown. An app on another workspace can't take you there:
its number lights up instead. It also draws only once a second, to save power.

When a monitor is disconnected, the windows on it move to workspaces of the main one, and back when it returns.

## Choosing files

![Choosing pictures](testing/scenarios/files-two-pictures.png)

The window for opening and saving files is laid out like the classic one of Windows. Type a part of a name to find files,
or a path such as `~/Music` to go there. `*` and `?` work too. Double click or Enter opens, Backspace goes to the folder
above, and Ctrl or Shift choose several if the app can take them.

`bw-files` shows it. BlackWind's own programs ask it over the bus, and [its source](shell/files/src/main.rs) says how. Linux
apps ask through the desktop portal (`org.freedesktop.portal.FileChooser`), which `bw-xdg` answers:

- Those made with Chromium or Electron use the portal by themselves.
- Firefox does after `widget.use-xdg-desktop-portal.file-picker` is set to 1 in `about:config`.
- GTK apps have windows of their own. Those with GTK 3 use this one with `GTK_USE_PORTAL=1`, and those with GTK 4 with
  `GDK_DEBUG=portals`.
- Flatpak apps can ask, but can only open what their sandbox lets them see. That needs another portal, which isn't
  there yet.

## Clipboard history

![What was copied before](testing/apps/history-down.png)

Press Super+C for the texts and pictures that were copied before, newest first, at the pointer. Click one, or pick it with the arrows
and Enter, to put it on the clipboard again, then paste it as usual. Esc or a click elsewhere closes the list. It keeps
50 of them, in memory only, so they are gone after logging out. Pictures show small, and are kept if they are PNGs.
What a password manager marks as secret shows as dots, and keeps that mark when chosen. Delete takes the marked
entry out of the history, which doesn't empty the clipboard. Such a password leaves the history when the clipboard is
cleared, as password managers do after a while, and after 30 seconds in any case: they don't clear what something else
was copied over.

## Screenshots

![Writing and drawing on a screenshot](testing/scenarios/screenshot-tools-writing.png)

Press Print Screen. Every monitor stands still and darkens. Click a window to choose it, or the desktop for the whole monitor, or drag over an
area, which may reach from one monitor to the next. Adjust it by its handles, then copy or save it with the buttons below. Esc cancels.

The buttons on the left are for changing the picture, also outside of the chosen area:

| Tool | What it does | Scroll wheel |
|---|---|---|
| Select and move | Moves the area and its edges. Click something that you put on the picture to select it, drag it to move it, and press Delete to remove it. Of shapes, that means their lines. Selected shapes have handles at their corners and sides, or at the ends of a line. With Shift, those keep the proportions, or a line at steps of 15°. Double-click a text to change it | How thick or large the selected one is |
| Draw | Draws freely | How thick |
| Text | Click where to write, or on a text to change it. Shift and drag moves a text, also the one you are writing. Enter begins another line, and Esc or a click elsewhere ends the text | How large |
| Shape | Drag from one corner or end to the other. Another click on the button changes from rectangle to ellipse, arrow and line. With Shift, you get squares, circles, and lines at steps of 15° | How thick |
| Pixelate | Drag over what nobody should see. For a password, use large squares or draw over it: small ones can sometimes be guessed | How large the squares are |

![Picking a color](testing/scenarios/screenshot-options-shades.png)

On the right are a color, an eyedropper, and the thickness or size. They are for what is selected, or else for what you make next. While you
write, a color is for the letters that you have chosen, or for the next ones, so every letter of a text can have its own. A click on the
color or the size opens and closes the color picker or a slider. The first of the small colors is your accent color, which everything has
until you pick another one.

While nothing has options, a text says that this is where they will be.

Around a small area, the buttons go on in more rows and columns, away from it. At the edge of the screen, those that have no room are on
the other side, behind a line.

The picker is a libknight widget. The **+** at the accent colors in *Settings* shows the same one for a color of your own. There the
arrow keys work too, and Page Up and Page Down change the hue.

The eyedropper takes a color from anywhere on the screen. The ring around the pointer shows it in its upper half, and the color that you
have now in the lower one. Everything else is out of the way until you click, or press Esc.

Esc ends a text or unselects something before it cancels the screenshot, and closes the color picker or slider before that.

![The list of steps](testing/scenarios/screenshot-steps-list.png)

Text that you write can be chosen, copied, cut and pasted as in any text field, and a double click chooses a word. Shift and drag moves the
text instead, so with Shift only keys choose something.

The buttons below the area are undo, redo, the list of steps, save and copy. In the list, a click on a step goes back or forward to it, the wheel
goes one by one, and pointing at a step shows what it was about. Moving, resizing, coloring and deleting are steps too. Ctrl+Z is undo, and Ctrl+Y or
Ctrl+Shift+Z is redo.

### One window, or all but some

![Only one window](testing/scenarios/screenshot-windows-isolated.png)

The two buttons above the area are for windows. They are there before you choose an area, too.

- *Select window* is a list of all windows in the picture, with the taskbar and the wallpaper. Point at one to see where it is, and click it to
  choose its place.
- *Show and hide windows* is a list of all windows there are. A click on one hides it, so that you see what is behind it, or shows it
  again. That also brings in windows that were minimized or on another workspace. The button with the corners leaves only
  this window, and another click on that brings back the others.

Where no window is left, not even the wallpaper, the picture is transparent. The tool shows that as squares, and the PNG has real transparency. Menus
go with their window. All of this can be undone, and what you drew stays.

The tool doesn't ask for permission, because it is part of BlackWind: the session grants it `screenshot`, which lets a program take pictures,
get the picture of every single window, and cover the screen, and nothing more. A window is chosen as it is on the screen, with what covers it,
until you hide that.

### Apps that take screenshots

![Flameshot asks for a picture](testing/scenarios/portal-whole.png)

Linux apps ask for a picture of the screen through the desktop portal, which `bw-xdg` answers. BlackWind asks you,
and shows the picture that the app would get. With **Always** or **Never**, it [doesn't ask again](#permissions) for this app. Only the mouse can say yes, so
that typing never does by accident.

![Choosing what an app gets](testing/scenarios/portal-tool-chosen.png)

Some apps let you choose what they get. For those, the screenshot tool opens, with everything that it can do, so you can hide a password
first. Instead of saving and copying, there are buttons to give the picture to the app or to give it nothing, which Esc does too. *Never* is
for apps that keep asking. It makes sure that you mean it, and then this app can't open the tool any more. Without the tool, there is a simple question here as well.

[Flameshot](https://flameshot.org) 12 works. Open it from the launcher, then click its icon in the tray. It only uses the
portal on desktops that it knows, so the launcher tells it, and no other app, that this is GNOME too. From a terminal:

```bash
XDG_CURRENT_DESKTOP=BlackWind:GNOME flameshot gui
```

Copying from there needs a Flameshot that is running already.
`flameshot full` never finishes, and doesn't with a plain X server and D-Bus either. Not supported yet are sharing the screen,
picking a color, choosing files, and apps from Flatpak, which can't open the picture.

## Permissions

![What one app may do](testing/scenarios/permissions-allowed.png)

What an app may do when it asks BlackWind for it. You choose for each whether that is allowed, never allowed, or BlackWind asks you:

| Permission | Until you say otherwise | Where it counts |
|---|---|---|
| Take screenshots | Ask | The desktop portal |
| Read what you copy | Ask | Wayland tools without a window, such as clipboard managers. Not one that you start in the terminal that you are using |
| Listen to the microphone | Ask | Apps that use PipeWire or PulseAudio |
| Have shortcuts everywhere | Ask | X11 and the desktop portal. Not keys that are for typing |
| Type in other apps, and see what you type there | Ask | Input methods and virtual keyboards, in Wayland apps |
| Have all keyboard shortcuts | Allow | X11 and Wayland apps. Super+Escape still takes them back |
| Keep the screen on | Allow | Wayland, X11 and D-Bus |
| Show notifications | Allow | D-Bus |
| Play sound | Allow | Apps that use PipeWire or PulseAudio |

A question has four answers. **This time** and **Not now** count until the app ends, and for one picture only with screenshots.
**Always** and **Never** make a rule for the app. **Privacy** in the settings window lists the rules, and makes new ones: for an app
in the launcher, alone or with all that it starts, for a program or all programs in a folder, and for a Windows program
by the name of its file. If several rules fit, the most exact one counts: program, Windows program, app, folder, and then whatever started it.

An app that may not use the microphone or play sound doesn't notice: it hears silence, and nobody hears it. The same goes for as long as
you are being asked about it. BlackWind only asks once an app has recorded for half a second: many games open the microphone for a moment
without listening, because Wine looks what kind it is. While an app is held back, lists of speakers also show the one that nobody hears, "Silence, for apps that may not use sound".
This needs PipeWire with WirePlumber, and `bw-pipewire` in the session file. In a window on another desktop, that desktop's apps
stay as they are. Recording what the computer plays is no use of the microphone, and isn't asked about.

For a Flatpak, BlackWind also puts what you decide into Flatpak's own permission store, so it
counts on other desktops too. The store has nothing for the clipboard and keyboard shortcuts. A Flatpak that may neither use the microphone nor play sound is also cut
off from the sound service, from its next start. Once the rule is gone, what was there before comes back.

The rules are in `~/.config/blackwind/permissions.yaml`. BlackWind doesn't lock apps in, so they don't stop programs that want to harm you:
any program of yours could change that file, for example. An app can also use a sound card without PipeWire, if nothing else does. Cameras and other apps' windows aren't covered yet.

## Themes

"Global theme" in the settings has a picture of each global theme. The one in use is marked: that is the one that all
parts in use are from. If they aren't all from the same, there is one more called "Custom". The wallpapers are in groups
by where they are from: your own pictures, those of installed themes, those of each global theme and those of the system.

![Global themes](testing/scenarios/cliche-custom.png)

"Layouts" has three to begin with, and saves the current look under a name. That makes a folder
in `~/.config/blackwind/themes`. To share the theme, hand on the folder; to use someone else's, put it there. It
holds `theme.yaml` (colors and panels), and maybe `theme.css` and a picture called `wallpaper`. Nothing in it is ever run.

This format is provisional, and [Cliché](cliche/core.md) will replace it. The settings window can already install Cliché
themes from ZIP and TAR files and folders. They end up in `~/.local/share/blackwind/themes`. Before that, it shows who
made the theme and what is in it, and which one it replaces. Parts of a global theme can be turned off then,
and on or off later. There are two kinds so far:

- `cliche.global`, a pack of other themes. BlackWind uses its wallpaper, and its accent color if you want.
- `blackwind.wallpapers`, an experiment that a kind of Cliché itself will replace. It may change at any time.

![Installing a theme](testing/scenarios/cliche-install.png)

[`testing/cliche`](testing/cliche/org.example.harbor) has an example of both. This is the one with wallpapers:

```yaml
theme_format: 0
theme_kind: blackwind.wallpapers
theme_id: org.example.harbor.wallpapers
theme_name: Harbor wallpapers
wallpapers:
  - id: evening
    name: Evening
    author: Someone                       # Whoever made the theme if missing
    images: [evening.svg, evening-tall.svg]
```

Each monitor shows the image whose shape is closest to its own, and of those the smallest that is large enough.

## Making a window

[`shell/settings`](shell/settings/src/main.rs) shows how. The look is CSS: colors and widgets are in
[`base.css`](knight/core/engine/src/base.css), and the user can override anything in
`~/.config/blackwind/theme.css`. For example:

```css
@define-color accent #ff5c8a;
button { border-radius: 0 }
```

The keyboard layout comes from `XKB_DEFAULT_LAYOUT` and the related variables. Ctrl+Space turns on a small
input method for Japanese kana in BlackWind's own windows, which is there to test input methods with. It can't write kanji.
Other apps can use a real one such as Fcitx 5, once you [allow it](#permissions). Its own windows for choosing characters
appear at the text cursor.

## Documents

- [Design thread](docs/design-thread-2026-12-15.pdf): the original design, unchanged
- [Implementation plan](docs/implementation-plan.md): what has to be built, in what order, and what must be decided first
- [Experiment 1](experiments/tasklet-roundtrip/README.md): a working tasklet, with measurements
- [Experiment 2](experiments/button-impersonation/README.md): one GTK4 and one Qt6 app on a shared engine
- [Experiment 3](experiments/lazy-window/README.md): a window the compositor draws from its layout
- [Credits](CREDITS.md): the fonts by others
- [Licensing](LICENSING.md): MIT, except the LGPL toolkit replacements and Wine driver
- [`tools/abi_census.py`](tools/abi_census.py): measures how much of GTK4, libadwaita and Qt6 real apps import
