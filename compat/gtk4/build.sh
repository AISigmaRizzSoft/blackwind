#!/bin/sh
# SPDX-License-Identifier: LGPL-2.1-or-later
# Build the libraries that stand in for GTK 4 into target/gtk4.
#
#     compat/gtk4/build.sh [FOLDER WITH libknight.so]
#
# Needs a C compiler, Python, and what the real GTK 4 has for developers.
set -e
cd "$(dirname "$0")"
root=$(cd ../.. && pwd)
engine=${1:-$root/target/debug}
out=$root/target/gtk4
mkdir -p "$out/made" "$out/parts"
flags=$(pkg-config --cflags gtk4 gtk4-unix-print xkbcommon)
# Only if something changed, as this takes a while.
new=$(cat generate.py common.h fields.h | cksum)
if [ "$new" != "$(cat "$out/made/from" 2>/dev/null)" ]; then
    rm -f "$out"/parts/*.o
    for n in Gdk:1 Gsk:1 Gtk:4; do python3 generate.py "${n%:*}" "$out/made" "${n#*:}"; done
    echo "$new" >"$out/made/from"
fi
compile() {
    for f in src/*.c "$out"/made/*.c; do
        o=$out/parts/$(basename "$f" .c).o
        [ "$o" -nt "$f" ] && [ "$o" -nt "$out/made/from" ] && [ "$o" -nt src/internal.h ] && [ "$o" -nt ../knight/knight.h ] || echo "$f"
    done
}
compile | xargs -r -P"$(nproc)" -I{} sh -c "cc -c -O1 -g -fPIC -Wall -Wno-deprecated-declarations -Wno-unused-parameter -Wno-discarded-qualifiers \
    -Werror=incompatible-pointer-types -Werror=int-conversion -Werror=implicit-function-declaration \
    -DGTK_COMPILATION -I. -I'$out/made' -Isrc $flags {} -o '$out'/parts/\$(basename {} .c).o"
