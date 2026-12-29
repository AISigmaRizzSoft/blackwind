#!/bin/sh
# SPDX-License-Identifier: MIT
# Runs a program in Wine with our driver, for windows.yaml, windows-clipboard.yaml and
# update-wine.yaml.
# With --prepare, only build all that and make the folder that Wine needs.
export WINEPREFIX="$PWD/target/wine-bw" WINEDLLOVERRIDES="mscoree,mshtml=" WINEDEBUG="${WINEDEBUG:--all}"
unset TMPDIR DISPLAY WAYLAND_DISPLAY
wine=compat/wine/bw-wine
if [ "$1" = --prepare ]; then
    set -e
    compat/wine/build.sh
    mkdir -p target/windows
    for kind in x86_64 i686; do
        command -v $kind-w64-mingw32-gcc >/dev/null || continue
        $kind-w64-mingw32-gcc -O2 -Wall -Werror -mwindows -o target/windows/windows-$kind.exe testing/apps/windows.c -lgdi32
    done
    ! command -v x86_64-w64-mingw32-gcc >/dev/null || x86_64-w64-mingw32-gcc -O2 -Wall -Werror -mwindows \
        -o target/windows/fullscreen.exe testing/apps/fullscreen.c -lgdi32
    ! command -v x86_64-w64-mingw32-gcc >/dev/null || x86_64-w64-mingw32-gcc -O2 -Wall -Werror -mwindows \
        -o target/windows/opengl.exe testing/apps/opengl-windows.c -lgdi32 -lopengl32
    unset WIN32_DISPLAY
    # Made without the driver, as the prefix that somebody has already is.
    [ -f "$WINEPREFIX/system.reg" ] || { wineboot --init && wineserver --wait; }
    $wine cmd /c exit
    wineserver --kill
    exit
fi
end() { wineserver --kill; exit "$1"; }
case $1 in
windows-*)
    # A program that crashed would leave this.
    rm -f target/windows/said
    # Like from the launcher, with "Wine integration" turned on.
    mkdir -p target/windows/config/blackwind
    echo "wine-driver: true" >target/windows/config/blackwind/settings.yaml
    XDG_CONFIG_HOME="$PWD/target/windows/config" target/debug/bw-linux-apps --start \
        wine target/windows/$1.exe target/windows/said || end 1
    # How often it is told these depends on the time.
    grep -vE '^(active|leave|size 0)' target/windows/said | diff testing/apps/windows.txt - || end 1
    grep -q '^leave' target/windows/said || { echo "it never knew that the pointer had left"; end 1; }
    ;;
clipboard)
    printf 'schön €' | WAYLAND_DISPLAY=$TEST_WAYLAND wl-copy
    $wine notepad || end 1
    copied=$(WAYLAND_DISPLAY=$TEST_WAYLAND wl-paste --no-newline)
    [ "$copied" = 'schön €xXXX' ] || { echo "wl-paste got: $copied"; end 1; }
    ;;
*)
    $wine "$@" || end 1
    ;;
esac
end 0
