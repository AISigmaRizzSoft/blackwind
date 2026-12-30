#!/bin/sh
# SPDX-License-Identifier: MIT
# Everything CI runs.
set -e
cd "$(dirname "$0")"
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
# Tests load our shared libraries, so those come first.
cargo build --workspace --locked
cargo test --workspace --locked --quiet
testing/libraries.sh
testing/front-ends.sh
target/debug/bwtest testing/scenarios/*.yaml

# Real apps, as far as they are installed.
mkdir -p target/apps
apps=
wine=
need() {
    scenario=$1
    shift
    for tool; do
        command -v "$tool" >/dev/null || { echo "skipped testing/apps/$scenario.yaml: needs $tool"; return 0; }
    done
    apps="$apps testing/apps/$scenario.yaml"
}
# Each function has to be called wrongly too.
for f in $(grep -oE '\bkn_[a-z_]+\(' knight/layers/c/knight.h | sort -u); do
    case $f in kn_error*) continue ;; esac
    grep -q "REFUSED(.*\b$f" testing/apps/knight-wrong.h || { echo "testing/apps/knight-wrong.h: nothing calls $f)"; exit 1; }
done
cc -O2 -Wall -Werror -o target/apps/knight testing/apps/knight.c -Ltarget/debug -lknight -Wl,-rpath,'$ORIGIN/../debug'
need knight
need foot foot wl-copy
need linux-apps foot gdbus
need xterm xterm xclip
need locks foot xterm
need again foot xterm
need update foot xterm
need fcitx foot fcitx5 /usr/share/fcitx5/inputmethod/anthy.conf
need clipboard xterm xclip wl-copy
need data-control waycopy waypaste
need history waycopy python3
need history-cleared python3
need mousepad-copy mousepad
need mousepad-settings mousepad gsettings
need flameshot flameshot wl-paste
need flatpak flatpak /usr/libexec/xdg-permission-store
need sound pipewire pipewire-pulse wireplumber pw-link parec dbus-daemon
need sound-probe pipewire pipewire-pulse wireplumber parec dbus-daemon python3
need x11-compare Xvfb
if cc -O2 -Wall -Werror -o target/apps/hidden testing/apps/hidden.c -lX11 2>/dev/null; then
    need hidden
else
    echo "skipped testing/apps/hidden.yaml: needs the headers of X11"
fi
if cc -O2 -Wall -Werror -o target/apps/opengl testing/apps/opengl.c -lGL -lX11 2>/dev/null &&
    cc -O2 -Wall -Werror -o target/apps/places testing/apps/places.c -lX11 2>/dev/null; then
    need opengl
    need places
else
    echo "skipped testing/apps/opengl.yaml and places.yaml: need the headers of OpenGL and X11"
fi
if pkg-config --exists gtk4 gtk4-unix-print 2>/dev/null; then
    knight/layers/gtk4/build.sh target/debug
    # shellcheck disable=SC2046
    cc -O2 -Wall -Werror -o target/apps/front-end testing/apps/front-end.c $(pkg-config --cflags --libs gtk4) \
        -Wl,-rpath,'$ORIGIN/../debug/front-ends'
    need front-end
else
    echo "skipped testing/apps/front-end.yaml: needs GTK 4's files for developers"
fi
need gtk3-x11 gtk3-widget-factory
need qt6-x11 /usr/lib/x86_64-linux-gnu/qt6/examples/widgets/widgets/calculator/calculator
need gtk4-x11 zenity
if python3 -c 'import gi; gi.require_version("Gtk", "3.0")' 2>/dev/null; then
    need drag python3
else
    echo "skipped testing/apps/drag.yaml: needs Python with GTK 3"
fi
if python3 -c 'import ctypes; ctypes.CDLL("libSDL2-2.0.so.0")' 2>/dev/null; then
    need sdl python3
else
    echo "skipped testing/apps/sdl.yaml: needs Python and SDL 2"
fi
if command -v wine wl-paste >/dev/null && testing/apps/wine.sh --prepare >/dev/null 2>&1; then
    need wine wine
    wine=yes
else
    echo "skipped testing/apps/wine.yaml: needs a Wine that works, and wl-paste"
fi
if testing/apps/windows.sh --prepare; then
    need windows
    need windows-clipboard wl-copy
    need update-wine wl-copy
    if [ -f target/windows/fullscreen.exe ]; then
        need fullscreen-win32
        need monitors-win32
        [ -z "$wine" ] || need fullscreen-x11
        [ -z "$wine" ] || need monitors-x11
    fi
    [ ! -f target/windows/opengl.exe ] || [ -z "$wine" ] || need opengl-wine
    [ ! -f target/wine-driver/i386-windows/winebw.drv ] || [ ! -f target/windows/windows-i686.exe ] || need windows-32bit
else
    echo "skipped testing/apps/windows*.yaml, update-wine.yaml and fullscreen*.yaml: compat/wine/README.md says what they need"
fi
[ -z "$apps" ] || target/debug/bwtest $apps
