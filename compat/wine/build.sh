#!/bin/sh
# SPDX-License-Identifier: LGPL-2.1-or-later
# Builds the driver for the Wine that is installed, into target/wine-driver: for
# 64-bit programs, and for 32-bit ones if everything for those is there. See
# README.md for what that is. With --release, into target/release/wine-driver.
set -e
cd "$(dirname "$0")"
root=$(cd ../.. && pwd)
to=$root/target/wine-driver kind=debug option=
[ "$1" != --release ] || { to=$root/target/release/wine-driver kind=release option=--release; }
case $(wine --version 2>/dev/null) in
wine-9.0*) ;;
*) echo "This is for Wine 9.0, whose interface for drivers no other version has." >&2; exit 1 ;;
esac
# Without it, 32-bit Wine makes prefixes that can't run 64-bit programs.
command -v /usr/lib/wine/wine64 >/dev/null || { echo "Needs 64-bit Wine too, the package wine64." >&2; exit 1; }

# Wine's name for a processor, those of Debian, Rust and the compiler for
# Windows, and options.
build() {
    arch=$1 wine=/usr/lib/$2/wine rust=$3 mingw=$4-w64-mingw32-gcc
    shift 4
    [ "$rust" = "$(rustc -vV | sed -n 's/^host: //p')" ] && target= dir=$kind || target="--target $rust" dir=$rust/$kind
    (cd "$root" && cargo build -q --locked -p bw32-shared $option $target)
    mkdir -p "$to/$arch-unix" "$to/$arch-windows"
    flags="$* -std=gnu11 -O2 -g -Wall -Wno-unknown-pragmas -Werror -fshort-wchar -D_GNU_SOURCE -D__WINESRC__
        -D_WIN32_WINNT=0x0a00 -Iinclude -I/usr/include/wine/wine/windows -I/usr/include/wine
        -I$root/libs/bw32/include"
    # Next to the driver, which finds it there.
    cp "$root/target/$dir/libbw32.so" "$to/$arch-unix/"
    gcc $flags -DWINE_UNIX_LIB -fPIC -fvisibility=hidden -shared -Wl,-soname,winebw.so -Wl,-z,defs \
        -Wl,-rpath,'$ORIGIN' -o "$to/$arch-unix/winebw.so" \
        main.c window.c screen.c input.c clipboard.c -L"$to/$arch-unix" -lbw32 \
        -L"$wine/$arch-unix" -l:win32u.so -l:ntdll.so -lpthread
    libs=$wine/$arch-windows
    "$mingw" $flags -ffreestanding -shared -nostdlib -Wl,--entry,$entry -Wl,--kill-at \
        -o "$to/$arch-windows/winebw.drv" dll.c winebw.def "$libs/libwinecrt0.a" "$libs/libkernel32.a" "$libs/libntdll.a"
    winebuild --builtin "$to/$arch-windows/winebw.drv"
}

mkdir -p "$to/bin"
install -m 755 bw-wine "$to/bin/wine"
entry=DllMainCRTStartup
build x86_64 x86_64-linux-gnu x86_64-unknown-linux-gnu x86_64 -m64
rust32=$(rustc --print target-libdir --target i686-unknown-linux-gnu)
if [ -f /usr/lib/i386-linux-gnu/wine/i386-windows/libntdll.a ] && [ -d "$rust32" ] && command -v i686-w64-mingw32-gcc >/dev/null; then
    entry=_DllMainCRTStartup@12
    build i386 i386-linux-gnu i686-unknown-linux-gnu i686 -m32 -msse2 -mstackrealign
else
    echo "without the driver for 32-bit programs" >&2
fi
