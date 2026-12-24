#!/bin/sh
# SPDX-License-Identifier: MIT
# Starts BlackWind. Installed, this is /opt/blackwind/bin/blackwind.
#
#     start.sh [SESSION.yaml]
#
# On an X11 or Wayland desktop it opens a window there, and closing that ends
# it. From a greeter or a text console it fills the screen. BlackWind can't
# drive a real screen by itself yet, so cage does that part.
#
# It stays apart from a desktop around it: it has its own D-Bus and its own
# folder for sockets. Your files and settings are your own.
set -e
here=$(cd "$(dirname "$0")" && pwd)
session=${1:-$here/../sessions/nested.yaml}
programs=$here
[ -x "$programs/systemb" ] || programs=$here/../target/release

if [ -z "$DISPLAY$WAYLAND_DISPLAY" ]; then
    # A greeter shows no messages, so they go to a file.
    log=${XDG_STATE_HOME:-$HOME/.local/state}/blackwind
    mkdir -p "$log"
    exec >"$log/session.log" 2>&1
    command -v cage >/dev/null || { echo "BlackWind needs cage to use the whole screen"; exit 1; }
    # -s: Ctrl+Alt+F1 and so on keep working. With more than one screen, use one.
    exec cage -d -s -m last -- "$here/$(basename "$0")" "$session"
fi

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
"$programs/systemb" "$session"
