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
# Exactly what the session starts.
programs=$(sed -n 's/^ *run: *//p' sessions/nested.yaml)
for p in systemb $programs; do
    [ -x "target/release/$p" ] || fail "target/release/$p is missing"
done

echo "Installing to $dir"
[ ! -e "$dir" ] || $root "$dir/uninstall.sh" --quiet
# First, so that whatever fails after this can be cleaned up.
$root install -D -m 755 install/uninstall.sh "$dir/uninstall.sh"
$root install -d -m 755 "$dir/bin" "$dir/sessions" "$(dirname "$entry")"
for p in systemb $programs; do
    $root install -m 755 "target/release/$p" "$dir/bin/$p"
done
$root install -m 755 sessions/start.sh "$dir/bin/blackwind"
$root install -m 644 sessions/nested.yaml "$dir/sessions/nested.yaml"
$root install -m 644 LICENSE "$dir/LICENSE"
$root install -m 644 install/blackwind.desktop "$entry"

echo "Done. Choose BlackWind in your greeter, or run $dir/bin/blackwind for a window."
command -v cage >/dev/null ||
    echo "The greeter's entry needs cage, which isn't installed. Your distribution has a package for it."
echo "To remove it: $dir/uninstall.sh"
