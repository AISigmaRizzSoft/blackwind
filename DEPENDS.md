# Dependencies

What BlackWind needs to be built and to run on Linux 5.4 or later, and what is only for some of its features. A program
or library that isn't here isn't needed. In particular, BlackWind uses no X server, Wayland library, `dbus-daemon`, GTK or Qt.

Cargo gets the Rust libraries by itself, in the versions of [`Cargo.lock`](Cargo.lock). Without a network, run
`cargo fetch --locked` beforehand.

## In short

To build and run it with nothing optional. On Debian and Ubuntu:

```bash
sudo apt install gcc libc6-dev pkg-config libxkbcommon-dev libinput-dev libseat-dev libudev-dev fonts-dejavu-core
```

On Arch:

```bash
sudo pacman -S --needed base-devel libxkbcommon libinput seatd systemd-libs ttf-dejavu
```

The first was tried in a bare Ubuntu 24.04: it builds everything, and what it builds runs. The names for Arch are
those of its packages, but nobody has tried them in a bare system yet.

Rust comes from [rustup](https://rustup.rs), or the package `rustup` on Arch.

## Building

### Mandatory

| What | Debian, Ubuntu | Arch | For |
|---|---|---|---|
| Rust, the version in [`rust-toolchain.toml`](rust-toolchain.toml) | rustup | `rustup` | Everything. rustup gets the right version by itself |
| A C compiler and linker | `gcc`, `libc6-dev` | `gcc` | Linking, and a little C in a Rust library |
| pkg-config | `pkg-config` | `pkgconf` | Finding the libraries below |
| libxkbcommon | `libxkbcommon-dev` | `libxkbcommon` | Keyboard layouts |
| libinput 1.19 or later | `libinput-dev` | `libinput` | Keyboard, mouse and touchpad on a real screen |
| libseat | `libseat-dev` | `seatd` | Using the screen without root |
| libudev | `libudev-dev` | `systemd-libs` | Finding monitors and input devices |

The last three are for `bw-screen`, but the build has no way to leave that out yet.

### Optional

`install.sh` builds these parts if it finds what they need, and goes on without them otherwise.

| Part | Debian, Ubuntu | Arch |
|---|---|---|
| [Stand-in for GTK 4](README.md#other-apps), so GTK 4 apps look like BlackWind | `libgtk-4-dev`, `python3`, `binutils` | `gtk4`, `python`, `binutils` |
| [Driver for Wine](compat/wine/README.md), for Wine 9.0 or 11.23 only | `wine`, `wine64`, `wine64-tools`, `libwine-dev`, `gcc-mingw-w64-x86-64` | `wine`, `mingw-w64-gcc` |
| The same for 32-bit programs | [more packages](compat/wine/README.md#what-it-needs) | nothing more |

`install.sh` itself needs `sudo` or `doas`, unless it runs as root. `run.sh` doesn't.

## Running

### Mandatory

| What | Debian, Ubuntu | Arch | For |
|---|---|---|---|
| libxkbcommon, with the keyboard layouts | `libxkbcommon0`, `xkb-data` | `libxkbcommon`, `xkeyboard-config` | Everything that has a keyboard |
| A font | `fonts-dejavu-core` | `ttf-dejavu` | Everything that shows text. Any TrueType or OpenType font will do. Without one, everything uses a pixel font that BlackWind brings, with European, Greek, Cyrillic and Hebrew letters, but no emoji, Arabic or East Asian ones |
| libgcc | `libgcc-s1` | `libgcc` | All programs. Practically every system has it |

To drive the screen itself, instead of running in a window on another desktop:

| What | Debian, Ubuntu | Arch | For |
|---|---|---|---|
| libinput, libseat, libudev | `libinput10`, `libseat1`, `libudev1` | `libinput`, `seatd`, `systemd-libs` | `bw-screen` |
| logind or a running seatd | `systemd` or `seatd` | `systemd` or `seatd` | Access to the screen and input devices |
| A graphics driver of the kernel with mode setting (KMS) | | | Showing something |

In a window, it needs an X11 or Wayland desktop instead.

### Optional

BlackWind looks for these when it needs them, so they can be installed later. Without one, only what the last column says is missing.

| What | Debian, Ubuntu | Arch | Without it |
|---|---|---|---|
| Graphics card support: `libgbm`, and `libEGL` with OpenGL ES 2 | `libgbm1`, `libegl1`, `libgl1-mesa-dri` | `mesa`, `libglvnd` | The processor puts the windows together, and apps can't draw with the graphics card |
| PAM, with rules for `login` | `libpam0g`, `login` | `pam`, `util-linux` | The screen can't be locked |
| fontconfig's configuration | `fontconfig-config` | `fontconfig` | Fonts are only found in the usual folders, and the user's choice of them doesn't count |
| PipeWire with WirePlumber | `pipewire`, `wireplumber` | `pipewire`, `wireplumber` | The audio widgets can't change the volume, and the permissions for the microphone and sound do nothing. Apps can still use another sound service |
| PipeWire's stand-in for PulseAudio | `pipewire-pulse` | `pipewire-pulse` | Many apps have no sound, unless PulseAudio runs |
| A terminal, such as foot or kitty | `foot` | `foot` | Super+Enter has nothing to start |
| An input method, such as Fcitx 5 | `fcitx5` | `fcitx5` | Nothing but keys to type with, so no Chinese, Japanese or Korean in apps |
| `localectl` | `systemd` | `systemd` | The keyboard is a US one, unless `XKB_DEFAULT_LAYOUT` says otherwise |
| `fusermount3` | `fuse3` | `fuse3` | Folders that apps mounted may be left in `$XDG_RUNTIME_DIR` after logging out |
| Flatpak, and its permission store | `flatpak`, `xdg-desktop-portal` | `flatpak`, `xdg-desktop-portal` | No Flatpak apps, or [permissions](README.md#permissions) only count in BlackWind |
| Wine | `wine` | `wine` | No Windows programs. Versions other than 9.0 and 11.23 go through X11 |
| GTK 4 | `libgtk-4-1` | `gtk4` | The stand-in for it has no use. GTK 4 apps need it in any case |
| A greeter | `greetd`, `gdm3`, … | `greetd`, `gdm`, … | Start `/opt/blackwind/bin/blackwind` from a text console |

## Testing

`cargo test` needs a font, `tar` and Python 3. The scenarios in `testing/scenarios` bring their own, but need Mesa with its driver for the
processor (`libgbm1`, `libegl1` and `libgl1-mesa-dri` on Ubuntu, `mesa` on Arch), and foot for one of them.
`./check.sh` also uses what is installed of the following, and says what it skips. [`ci.yml`](.github/workflows/ci.yml) has a
list of packages for Ubuntu.

- **Stand-ins and drivers:** all that is optional for building, and the headers of X11 and OpenGL
- **Apps:** foot, xterm, Mousepad, Flameshot, Flatpak, Zenity, Fcitx 5 with Anthy, the examples of GTK 3 and Qt 6
- **Tools:** xclip, wl-clipboard, waycopy and waypaste, Xvfb, `gdbus` and `gsettings`, Python 3 with GTK 3, SDL 2
- **Sound:** PipeWire with `pipewire-pulse`, WirePlumber, `pw-link`, `parec`, `dbus-daemon`

`libs/bwtext/psf2rust.py`, which changes the font for systems without any, needs Python 3.

`testing/vm/screen.py` needs QEMU for x86-64 with `qemu-img`, Python 3 and the network, and is much faster with `/dev/kvm`.

## Keeping this up to date

Whoever adds a library, a command that BlackWind runs or a file that it expects adds it here, in the same commit. This
shows what the programs link:

```bash
objdump -p target/release/bw-* target/release/systemb target/release/lib*.so | grep NEEDED | sort | uniq -c
```
