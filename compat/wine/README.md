# The Wine driver

`winebw` stands in for `winex11.drv` or `winewayland.drv`: it passes windows, input and the clipboard between
[Wine](https://www.winehq.org) and [`bw-win32`](../../layers/win32), our layer for win32 windows. Windows
programs then run in a session that has neither X11 nor Wayland.

It is LGPL-2.1-or-later like Wine, whose internal headers it needs. Those that systems don't install are in
`include`, a folder for each version. See [LICENSING.md](../../LICENSING.md).

## Use

`install.sh` builds and installs it. "Wine integration" in the settings turns it on for apps from the launcher. To try
it from the source folder:

```bash
compat/wine/build.sh
```

```bash
WIN32_DISPLAY=win32-0 compat/wine/bw-wine notepad
```

`win32-0` is the name that the session file gives to `bw-win32`, as in
[`windows.yaml`](../../testing/sessions/windows.yaml). `bw-wine` enters the driver in the settings of the
Wine prefix, before X11 and Wayland, so the same prefix still works on other desktops. It also copies `winebw.drv`
into the prefix's `system32`, without which Wine doesn't find it in a prefix that was made without the driver.

The driver has no 3D, so it also tells Windows Presentation Foundation to draw without it, with `DisableHWAcceleration`
under `HKCU\Software\Microsoft\Avalon.Graphics`. Such programs then do the same in that prefix on other desktops, unless
you set the value to 0.

The launcher does it with `bin/wine`, the same script, in front of the real Wine in `PATH`. It leaves other versions than
9.0 and 11.23 alone.

## What it needs

**Wine 9.0 or 11.23**, since the interface for drivers is internal and changes between releases. Another
version needs its headers in `include`, a line in `build.sh` and `bw-wine`, and probably changes to the code:
`BW_NEW_WINE` marks where the two differ.

On Arch, with Wine 11.23, which runs 32-bit programs without any 32-bit files for Linux:

```bash
sudo pacman -S wine mingw-w64-gcc
```

On Ubuntu 24.04, with Wine 9.0:

```bash
sudo apt install wine wine64 wine64-tools libwine-dev gcc-mingw-w64-x86-64
```

For 32-bit programs too, which most old games are:

```bash
sudo dpkg --add-architecture i386 && sudo apt update && sudo apt install wine32:i386 libwine-dev:i386 gcc-mingw-w64-i686 gcc-multilib && rustup target add i686-unknown-linux-gnu
```

## How it works

| File | What it does |
|---|---|
| `main.c` | The table of functions that Wine calls, and the thread that listens to the layer |
| `window.c` | Styles, owners, places, pixels, title, shape, transparency |
| `screen.c` | The screen's size, and the smaller ones that games ask for |
| `input.c` | Keyboard, pointer and its pictures |
| `clipboard.c` | Copying and pasting |
| `dll.c` | The part that is a Windows DLL, which only loads the rest |

It talks to the layer through [`libs/bw32`](../../libs/bw32), which is MIT and also has a C interface,
[`bw32.h`](../../libs/bw32/include/bw32.h). `build.sh` puts that library, `libbw32.so`, next to the driver, where it has to stay.
All programs of one Wine prefix share a session at the layer. Its
secret number is kept on Wine's desktop window.

## Left out

- **OpenGL and Vulkan.** Direct3D needs one of them, so newer games won't run. DirectDraw works without, but
  Wine's own replacement has a bug that shows when a program flips between pictures in full screen: they
  alternate with an old one. RPG Maker VX does that. The same happens with Wine's X11 driver and the
  setting `renderer=no3d`, and goes away with OpenGL.
- Dropping files on a program, and dragging out of one
- Icons in the notification area, and the windows' own icons
- Moving the pointer or keeping it in a window, which games with a mouse camera do
- Scales other than 96 DPI, and more than one screen
- Input methods
