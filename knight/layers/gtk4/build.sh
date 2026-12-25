#!/bin/sh
# SPDX-License-Identifier: LGPL-2.1-or-later
# Build the library that stands in for GTK 4 into the folder `front-ends` next to libknight.so. Only front ends go
# there, as that folder comes first in LD_LIBRARY_PATH for apps from the launcher.
#
#     knight/layers/gtk4/build.sh [FOLDER WITH libknight.so]
#
# Needs a C compiler, Python, and what the real GTK 4 has for developers.
set -e
engine=$(cd "${1:-$(dirname "$0")/../../../target/debug}" && pwd)
cd "$(dirname "$0")"
root=$(cd ../../.. && pwd)
out=$root/target/gtk4
mkdir -p "$out/made" "$out/parts" "$engine/front-ends"
flags=$(pkg-config --cflags gtk4 gtk4-unix-print xkbcommon gio-unix-2.0)
# Only if something changed, as this takes a while. Another GTK has other functions.
new=$({ cat generate.py common.h fields.h; pkg-config --modversion gtk4; } | cksum)
if [ "$new" != "$(cat "$out/made/from" 2>/dev/null)" ]; then
    rm -f "$out"/parts/*.o
    for n in Gdk:1 Gsk:1 Gtk:4; do python3 generate.py "${n%:*}" "$out/made" "${n#*:}"; done
    echo "$new" >"$out/made/from"
fi
[ "$out/made/emoji-list.c" -nt emoji.py ] || python3 emoji.py >"$out/made/emoji-list.c"
# The style sheet goes into the library.
{
    echo '/* SPDX-License-Identifier: LGPL-2.1-or-later */ const char kg_look[] = {'
    od -An -v -tu1 gtk.css | sed 's/ *\([0-9]\+\)/\1,/g'
    echo '0};'
} >"$out/made/look.new"
cmp -s "$out/made/look.new" "$out/made/look.c" || mv "$out/made/look.new" "$out/made/look.c"
rm -f "$out/made/look.new"
compile() {
    for f in src/*.c "$out"/made/*.c; do
        o=$out/parts/$(basename "$f" .c).o
        [ "$o" -nt "$f" ] && [ "$o" -nt "$out/made/from" ] && [ "$o" -nt src/internal.h ] && [ "$o" -nt ../c/knight.h ] || echo "$f"
    done
}
compile | xargs -r -P"$(nproc)" -I{} sh -c "cc -c -O1 -g -fPIC -Wall -Wno-deprecated-declarations -Wno-unused-parameter -Wno-discarded-qualifiers \
    -Werror=incompatible-pointer-types -Werror=int-conversion -Werror=implicit-function-declaration \
    -DGTK_COMPILATION -I. -I'$out/made' -Isrc $flags {} -o '$out'/parts/\$(basename {} .c).o"
# What isn't written yet says so when it's called, instead of keeping apps from starting.
real=$(pkg-config --variable=libdir gtk4)/libgtk-4.so.1
symbols() { awk 'NF == 3 && $2 ~ /[TWDBVR]/ { sub(/@.*/, "", $3); print $3 }' | LC_ALL=C sort -u; }
nm -D "$real" | symbols >"$out/made/wanted"
ls "$out"/parts/*.o | grep -v '/none-yet\.o$' | xargs nm | symbols | LC_ALL=C comm -23 "$out/made/wanted" - >"$out/made/missing"
{
    echo '/* SPDX-License-Identifier: LGPL-2.1-or-later */ long kg_missing(const char *);'
    sed 's/.*/long &(void); long &(void) { return kg_missing("&"); }/' "$out/made/missing"
} >"$out/made/missing.c.new"
if [ ! -e "$out/parts/none-yet.o" ] || ! cmp -s "$out/made/missing.c.new" "$out/made/missing.txt"; then
    mv "$out/made/missing.c.new" "$out/made/missing.txt"
    cc -c -O1 -fPIC -x c "$out/made/missing.txt" -o "$out/parts/none-yet.o"
fi
rm -f "$out/made/missing.c.new"
cc -shared -o "$engine/front-ends/libgtk-4.so.1" -Wl,-soname,libgtk-4.so.1 -Wl,--no-undefined -Wl,-rpath,'$ORIGIN/..' "$out"/parts/*.o \
    -L"$engine" -lknight $(pkg-config --libs gio-unix-2.0 gmodule-2.0 pangocairo pangoft2 gdk-pixbuf-2.0 graphene-gobject-1.0 xkbcommon epoxy) -lm
