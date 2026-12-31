#!/bin/sh
# SPDX-License-Identifier: MIT
# What programs do without the right version of a shared library: say so and end, but never crash.
set -e
cd "$(dirname "$0")/.."
here=$(mktemp -d)
trap 'rm -rf "$here"' EXIT
mkdir "$here/bin" "$here/lib"
cp target/debug/bw-settings target/debug/bw-test-win32 "$here/bin/"
program=bw-settings

# expect STATUS TEXT
expect() {
    status=0
    said=$("$here/bin/$program" 2>&1) || status=$?
    case $said in
    *"$2"*) [ "$status" = "$1" ] && return ;;
    esac
    echo "testing/libraries.sh: expected status $1 and \"$2\", but got $status and:" >&2
    echo "$said" >&2
    exit 1
}
fake() { echo "$1" | cc -shared -fPIC -x c - -o "$here/lib/lib${2:-bw_app}.so"; }

expect 1 "bw-settings: libbw_app.so is missing"
echo nonsense >"$here/lib/libbw_app.so"
expect 1 "libbw_app.so: file too short"
fake "int nothing;"
expect 1 "isn't a library of BlackWind"
fake "unsigned bw_abi_major(void) { return 999; }"
expect 1 "has ABI version 999, but version 22 is needed"
# The right one, in the folder where the installer puts it. That one needs others.
cp target/debug/libbw_app.so "$here/lib/"
expect 1 "bw-settings: libbwbus.so is missing"
# Then all that is missing is a session.
cp target/debug/libbwbus.so "$here/lib/"
expect 1 "not started by systemb"

# A program whose own language isn't Rust would link to this one, but ours load it like the others.
program=bw-test-win32
export WIN32_DISPLAY=none
expect 1 "bw-test-win32: libbw32.so is missing"
fake "unsigned bw_abi_major(void) { return 999; }" bw32
expect 1 "libbw32.so has ABI version 999, but version 3 is needed"
program=bw-settings
# What C programs pass on is checked, all of it.
cc -Wall -Werror -Ilibs/bw32/include -o "$here/wrong" testing/apps/bw32-wrong.c -Ltarget/debug -lbw32 \
    -Wl,-rpath,"$PWD/target/debug"
for f in $(grep -oE '\bbw32_[a-z_]+\(' libs/bw32/include/bw32.h | sort -u); do
    grep -qF "$f" testing/apps/bw32-wrong.c || { echo "testing/apps/bw32-wrong.c: nothing calls $f)" >&2; exit 1; }
done
"$here/wrong" 2>/dev/null

# Toolkits get an error instead, as the program isn't ours.
cp target/debug/libknight.so "$here/lib/"
cc -o "$here/bin/bw-settings" testing/apps/knight.c -L"$here/lib" -lknight -Wl,-rpath,'$ORIGIN/../lib'
export KNIGHT_FONTS=testing/fonts
expect 1 "libknight: kn_open: libbwtext.so is missing"
cp target/debug/libbwtext.so "$here/lib/"
expect 1 "libknight: kn_open: libknight_wayland.so is missing"
fake "unsigned bw_abi_major(void) { return 999; }" knight_wayland
expect 1 "libknight_wayland.so has ABI version 999, but version 1 is needed"
rm "$here/lib/libknight_wayland.so"
cp target/debug/libknight_wayland.so "$here/lib/"
WAYLAND_DISPLAY=none XDG_RUNTIME_DIR=/nonexistent expect 1 "libknight: kn_open: Wayland: "

# The code of each library is in one file only, by something that it says.
programs=$(find target/debug -maxdepth 1 -type f -perm -u+x)
only_in() {
    found=$(grep -l "$2" $programs)
    [ "$found" = "target/debug/lib$1.so" ] && return
    echo "testing/libraries.sh: \"$2\" has to be in lib$1.so alone. It is in:" >&2
    echo "$found" >&2
    exit 1
}
only_in bwtext cosmic_text
only_in knight "the widget isn't a KN_TEXT"
only_in bwwm "compositor speaks a different protocol version"
only_in bw_native "window size out of range"
only_in bw_app "neither XDG_CONFIG_HOME nor HOME is set"
only_in cliche "it isn't a ZIP or TAR file"
only_in bw_dbus "ybnqiuxtdhsog"
only_in bw32 "is no size for a window"
if grep -q wayland_client target/debug/libknight.so; then
    echo "testing/libraries.sh: the engine has to know nothing of Wayland" >&2
    exit 1
fi
