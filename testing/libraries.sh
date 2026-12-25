#!/bin/sh
# SPDX-License-Identifier: MIT
# What programs do without the right version of a shared library: say so and end, but never crash.
set -e
cd "$(dirname "$0")/.."
here=$(mktemp -d)
trap 'rm -rf "$here"' EXIT
mkdir "$here/bin" "$here/lib"
cp target/debug/bw-settings "$here/bin/"

# expect STATUS TEXT
expect() {
    status=0
    said=$("$here/bin/bw-settings" 2>&1) || status=$?
    case $said in
    *"$2"*) [ "$status" = "$1" ] && return ;;
    esac
    echo "testing/libraries.sh: expected status $1 and \"$2\", but got $status and:" >&2
    echo "$said" >&2
    exit 1
}
fake() { echo "$1" | cc -shared -fPIC -x c - -o "$here/lib/lib${2:-bwbus}.so"; }

expect 1 "bw-settings: libbwbus.so is missing"
echo nonsense >"$here/lib/libbwbus.so"
expect 1 "libbwbus.so: file too short"
fake "int nothing;"
expect 1 "isn't a library of BlackWind"
fake "unsigned bw_abi_major(void) { return 999; }"
expect 1 "has ABI version 999, but version 1 is needed"
# The right one, in the folder where the installer puts it. Then all that is missing is a session.
cp target/debug/libbwbus.so "$here/lib/"
expect 1 "not started by systemb"

# Toolkits get an error instead, as the program isn't ours.
cp target/debug/libknight.so "$here/lib/"
cc -o "$here/bin/bw-settings" testing/apps/knight.c -L"$here/lib" -lknight -Wl,-rpath,'$ORIGIN/../lib'
export KNIGHT_FONTS=testing/fonts
expect 1 "libknight: kn_open: libknight_wayland.so is missing"
fake "unsigned bw_abi_major(void) { return 999; }" knight_wayland
expect 1 "libknight_wayland.so has ABI version 999, but version 1 is needed"
rm "$here/lib/libknight_wayland.so"
cp target/debug/libknight_wayland.so "$here/lib/"
WAYLAND_DISPLAY=none XDG_RUNTIME_DIR=/nonexistent expect 1 "libknight: kn_open: Wayland: "

# The engine is in one file only, which knows nothing of Wayland.
programs=$(find target/debug -maxdepth 1 -type f -perm -u+x)
found=$(grep -l cosmic_text $programs)
if [ "$found" != target/debug/libknight.so ] || grep -q wayland_client target/debug/libknight.so; then
    echo "testing/libraries.sh: the engine has to be in libknight.so alone, and nothing of Wayland. It is in:" >&2
    echo "$found" >&2
    exit 1
fi
