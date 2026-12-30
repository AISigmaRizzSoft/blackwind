#!/bin/sh
# SPDX-License-Identifier: MIT
# Builds BlackWind and installs it on Linux, or updates it:
#
#     ./install.sh
#
# Everything goes to /opt/blackwind, plus one file that makes greeters offer it:
# /usr/share/wayland-sessions/blackwind.desktop. To remove both again:
#
#     /opt/blackwind/uninstall.sh
set -e
cd "$(dirname "$0")"
dir=/opt/blackwind
entry=/usr/share/wayland-sessions/blackwind.desktop
fail() { echo "install.sh: $*" >&2; exit 1; }

[ -z "$SUDO_USER$DOAS_USER" ] || fail "run it as yourself. It asks for root when it needs it, after building"
if [ "$(id -u)" = 0 ]; then
    root=
elif command -v sudo >/dev/null; then
    root=sudo
elif command -v doas >/dev/null; then
    root=doas
else
    fail "needs sudo or doas"
fi
if [ -e "$dir" ] && [ ! -x "$dir/uninstall.sh" ]; then
    fail "$dir exists, but isn't from this script. Move it away first"
fi

cargo build --release --workspace --locked
# What the session starts, and what those start themselves.
programs="$(sed -n 's/^ *run: *//p' sessions/*.yaml | sort -u) bw-svg"
for p in systemb $programs; do
    [ -x "target/release/$p" ] || fail "target/release/$p is missing"
done

libraries=$(sed -n 's/^ *const NAME: .*"\(.*\)";$/\1/p' libs/*/src/abi.rs layers/*/src/abi.rs compat/*/*/src/abi.rs knight/core/src/abi.rs knight/layers/*/src/abi.rs)
for l in $libraries; do
    [ -f "target/release/lib$l.so" ] || fail "target/release/lib$l.so is missing"
done

# The front ends for apps of other toolkits. BlackWind works without them.
front_ends=
if pkg-config --exists gtk4 gtk4-unix-print 2>/dev/null && command -v python3 cc >/dev/null; then
    echo "Building the front end for GTK 4"
    if knight/layers/gtk4/build.sh target/release >target/front-ends.log 2>&1; then
        front_ends=target/release/front-ends/libgtk-4.so.1
    else
        echo "That didn't work, so GTK 4 apps will keep their own look. target/front-ends.log says why."
    fi
else
    echo "Left out the front end for GTK 4, so its apps will keep their own look. It needs a C compiler, Python"
    echo "and GTK's files for developers, such as libgtk-4-dev."
fi

# The driver for Wine, too.
wine_driver=
if command -v wine >/dev/null; then
    echo "Building the driver for Wine"
    rm -rf target/release/wine-driver
    if compat/wine/build.sh --release >target/wine-driver.log 2>&1; then
        wine_driver=target/release/wine-driver
    else
        rm -rf target/release/wine-driver
        echo "That didn't work, so Windows programs will use X11. target/wine-driver.log says why."
        echo "It needs Wine 9.0 or 11.23 and some files for developers, see compat/wine/README.md."
    fi
fi

echo "Installing to $dir"
[ ! -e "$dir" ] || $root "$dir/uninstall.sh" --quiet
# First, so that whatever fails after this can be cleaned up.
$root install -D -m 755 install/uninstall.sh "$dir/uninstall.sh"
$root install -d -m 755 "$dir/bin" "$dir/lib" "$dir/sessions" "$dir/settings" "$(dirname "$entry")"
for p in systemb $programs; do
    $root install -m 755 "target/release/$p" "$dir/bin/$p"
done
for l in $libraries; do
    $root install -m 644 "target/release/lib$l.so" "$dir/lib/lib$l.so"
done
for f in $front_ends; do
    $root install -D -m 644 "$f" "$dir/lib/front-ends/$(basename "$f")"
    $root install -m 644 LICENSES/LGPL-2.1-or-later.txt "$dir/lib/LICENSE-front-ends"
done
if [ -n "$wine_driver" ]; then
    (cd "$wine_driver" && find . -type f) | while read -r f; do
        $root install -D -m 755 "$wine_driver/$f" "$dir/lib/wine-driver/$f"
    done
    $root install -m 644 LICENSES/LGPL-2.1-or-later.txt "$dir/lib/wine-driver/LICENSE"
fi
$root install -m 755 sessions/start.sh "$dir/bin/blackwind"
$root install -m 644 sessions/*.yaml "$dir/sessions/"
$root install -m 644 shell/settings/src/blackwind.yaml "$dir/settings/"
$root install -m 644 LICENSE "$dir/LICENSE"
$root install -m 644 install/blackwind.desktop "$entry"

echo "Done. Choose BlackWind in your greeter, or run $dir/bin/blackwind for a window."
echo "To remove it: $dir/uninstall.sh"
