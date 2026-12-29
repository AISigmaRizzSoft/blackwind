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
# Each version has its own interface for drivers, so only these two are known.
case $(env -u TMPDIR wine --version 2>/dev/null) in
wine-9.0 | "wine-9.0 "*) headers=9.0 ;;
wine-11.23 | "wine-11.23 "*) headers=11.23 ;;
*) echo "This is for Wine 9.0 and 11.23. No other version's interface for drivers was tried." >&2; exit 1 ;;
esac

# Where Wine is: Debian and Ubuntu have a folder for each processor, others one.
if [ -d /usr/lib/x86_64-linux-gnu/wine ]; then
    wine64=/usr/lib/x86_64-linux-gnu/wine wine32=/usr/lib/i386-linux-gnu/wine
    windows_headers=/usr/include/wine/wine/windows
    # Without it, 32-bit Wine makes prefixes that can't run 64-bit programs.
    [ "$headers" != 9.0 ] || command -v /usr/lib/wine/wine64 >/dev/null ||
        { echo "Needs 64-bit Wine too, the package wine64." >&2; exit 1; }
else
    wine64=/usr/lib/wine wine32=/usr/lib/wine
    windows_headers=/usr/include/wine/windows
fi

# Wine's name for a processor, its folder, Rust's name and that of the compiler
# for Windows, and options.
build() {
    arch=$1 wine=$2 rust=$3 mingw=$4-w64-mingw32-gcc
    shift 4
    [ "$rust" = "$(rustc -vV | sed -n 's/^host: //p')" ] && target= dir=$kind || target="--target $rust" dir=$rust/$kind
    mkdir -p "$to/$arch-windows"
    flags="$* -std=gnu11 -O2 -g -Wall -Wno-unknown-pragmas -Werror -fshort-wchar -D_GNU_SOURCE -D__WINESRC__
        -D_WIN32_WINNT=0x0a00 -Iinclude/$headers -I$windows_headers -I${windows_headers%/wine/windows}/wine
        -I$root/libs/bw32/include"
    libs=$wine/$arch-windows
    "$mingw" $flags -ffreestanding -shared -nostdlib -Wl,--entry,$entry -Wl,--kill-at \
        -o "$to/$arch-windows/winebw.drv" dll.c winebw.def "$libs/libwinecrt0.a" "$libs/libkernel32.a" "$libs/libntdll.a"
    winebuild --builtin "$to/$arch-windows/winebw.drv"
    # A newer Wine runs 32-bit programs without a 32-bit side for Linux.
    [ -d "$wine/$arch-unix" ] || return 0
    (cd "$root" && cargo build -q --locked -p bw32-shared $option $target)
    mkdir -p "$to/$arch-unix"
    # Next to the driver, which finds it there.
    cp "$root/target/$dir/libbw32.so" "$to/$arch-unix/"
    gcc $flags -DWINE_UNIX_LIB -fPIC -fvisibility=hidden -shared -Wl,-soname,winebw.so -Wl,-z,defs \
        -Wl,-rpath,'$ORIGIN' -o "$to/$arch-unix/winebw.so" \
        main.c window.c screen.c input.c clipboard.c -L"$to/$arch-unix" -lbw32 \
        -L"$wine/$arch-unix" -l:win32u.so -l:ntdll.so -lpthread
}

mkdir -p "$to/bin"
install -m 755 bw-wine "$to/bin/wine"
# The startup code of a newer Wine needs things that only its own build tool
# adds, and this DLL needs none of it.
entry32=_DllMainCRTStartup@12 entry64=DllMainCRTStartup
[ "$headers" = 9.0 ] || entry32=_DllMain@12 entry64=DllMain
entry=$entry64
build x86_64 $wine64 x86_64-unknown-linux-gnu x86_64 -m64
if [ -f $wine32/i386-windows/libntdll.a ] && command -v i686-w64-mingw32-gcc >/dev/null &&
    { [ ! -d $wine64/i386-unix ] && [ $wine32 = $wine64 ] ||
      [ -d "$(rustc --print target-libdir --target i686-unknown-linux-gnu)" ]; }; then
    entry=$entry32
    build i386 $wine32 i686-unknown-linux-gnu i686 -m32 -msse2 -mstackrealign
else
    echo "without the driver for 32-bit programs" >&2
fi
