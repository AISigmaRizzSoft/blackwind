#!/bin/sh
# SPDX-License-Identifier: MIT
# Builds BlackWind and opens it in a window on the desktop you are using:
#
#     ./run.sh [SESSION.yaml]
#
# Without an argument it runs sessions/nested.yaml. Closing the window ends it.
# Nothing is installed, and it stays apart from your desktop: it has its own
# D-Bus and its own folder for sockets. Your files and settings are your own.
set -e
cd "$(dirname "$0")"
session=${1:-sessions/nested.yaml}
[ -n "$DISPLAY$WAYLAND_DISPLAY" ] || { echo "run.sh: start this from a desktop, on X11 or Wayland" >&2; exit 1; }
cargo build --release --workspace --locked

outer=${XDG_RUNTIME_DIR:-/nonexistent}
inner=$(mktemp -d "${XDG_RUNTIME_DIR:-/tmp}/blackwind-XXXXXX")
trap 'rm -rf "$inner"' EXIT
trap 'exit 130' INT TERM HUP
# The window is on the outer desktop, whose socket needs a full path now.
case $WAYLAND_DISPLAY in
'' | /*) ;;
*) export WAYLAND_DISPLAY="$outer/$WAYLAND_DISPLAY" ;;
esac
# Sound still goes to the outer one.
[ ! -S "$outer/pulse/native" ] || export PULSE_SERVER="${PULSE_SERVER:-unix:$outer/pulse/native}"
[ ! -S "$outer/pipewire-0" ] || export PIPEWIRE_RUNTIME_DIR="${PIPEWIRE_RUNTIME_DIR:-$outer}"
export XDG_RUNTIME_DIR="$inner" DBUS_SESSION_BUS_ADDRESS="unix:path=$inner/bus"
unset AT_SPI_BUS_ADDRESS SESSION_MANAGER DESKTOP_STARTUP_ID XDG_ACTIVATION_TOKEN
# The keyboard layout, unless you set XKB_DEFAULT_LAYOUT yourself. Never set it
# to nothing, that is a keyboard without letters.
if [ -z "$XKB_DEFAULT_LAYOUT" ]; then
    unset XKB_DEFAULT_LAYOUT
    layout() { localectl status 2>/dev/null | sed -n "s/^ *X11 $1: *//p"; }
    name=$(layout Layout) variant=$(layout Variant)
    [ -z "$name" ] || export XKB_DEFAULT_LAYOUT="$name"
    [ -z "$name" ] || [ -z "$variant" ] || export XKB_DEFAULT_VARIANT="$variant"
fi
target/release/systemb "$session"
