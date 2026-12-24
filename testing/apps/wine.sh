#!/bin/sh
# SPDX-License-Identifier: MIT
# Run Notepad on Windows' side of things, then see on Wayland's what it copied.
# With the name of another program, just run that.
# With --prepare, only make the folder that Wine needs, which takes a while.
export WINEPREFIX="$PWD/target/wine" WINEDEBUG=-all WINEDLLOVERRIDES="mscoree,mshtml="
# Wine 9.0 of Ubuntu crashes at once if this is set.
unset TMPDIR
if [ "$1" = --prepare ]; then
    [ -f "$WINEPREFIX/system.reg" ] || env -u DISPLAY -u WAYLAND_DISPLAY wineboot --init
    wineserver --wait
    exit
fi
if [ -n "$1" ]; then
    env -u WAYLAND_DISPLAY wine "$1" || exit
    exec env -u WAYLAND_DISPLAY wineserver --kill
fi
# Wine would rather use Wayland if it knew of it.
env -u WAYLAND_DISPLAY wine notepad || exit
copied=$(wl-paste --no-newline)
env -u WAYLAND_DISPLAY wineserver --kill
[ "$copied" = "hiXXX" ] || { echo "wl-paste got: $copied"; exit 1; }
