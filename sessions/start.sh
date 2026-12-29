#!/bin/sh
# SPDX-License-Identifier: MIT
# Starts BlackWind. Installed, this is /opt/blackwind/bin/blackwind.
#
#     start.sh [SESSION.yaml]
#
# On an X11 or Wayland desktop it opens a window there, and closing that ends
# it. From a greeter or a text console it uses the whole screen.
#
# It stays apart from a desktop around it: it has its own D-Bus and its own
# folder for sockets. Your files and settings are your own.
set -e
here=$(cd "$(dirname "$0")" && pwd)
session=nested
programs=$here
[ -x "$programs/systemb" ] || programs=$here/../target/release

if [ -z "$DISPLAY$WAYLAND_DISPLAY" ]; then
    # A greeter shows no messages, so they go to a file.
    log=${XDG_STATE_HOME:-$HOME/.local/state}/blackwind
    mkdir -p "$log"
    exec >"$log/session.log" 2>&1
    session=screen
fi

outer=${XDG_RUNTIME_DIR:-/nonexistent}
inner=$(mktemp -d "${XDG_RUNTIME_DIR:-/tmp}/blackwind-XXXXXX")
# Services of Linux apps mount things in there, such as shared folders. Those must never be emptied.
clean() {
    for mounted in gvfs doc; do
        [ ! -e "$inner/$mounted" ] || fusermount3 -uqz "$inner/$mounted" 2>/dev/null || :
    done
    # Better a folder that stays than one that is still someone's.
    ! grep -qF " $inner/" /proc/self/mountinfo || return 0
    rm -rf "$inner"
}
trap clean EXIT
# Tells bw-dbus that it may start such services.
export BLACKWIND_KEEPS_MOUNTS=1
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
# Let Qt read the active color scheme and accent from the Settings portal.
export QT_QPA_PLATFORMTHEME="${QT_QPA_PLATFORMTHEME:-xdgdesktopportal}"
unset AT_SPI_BUS_ADDRESS SESSION_MANAGER DESKTOP_STARTUP_ID XDG_ACTIVATION_TOKEN
# What only tests need.
unset KNIGHT_FONTS COMPARE_SAVE BW_NAME BW_CHANNEL
# The keyboard layout, unless you set XKB_DEFAULT_LAYOUT yourself. Never set it
# to nothing, that is a keyboard without letters.
if [ -z "$XKB_DEFAULT_LAYOUT" ]; then
    unset XKB_DEFAULT_LAYOUT
    layout() { localectl status 2>/dev/null | sed -n "s/^ *X11 $1: *//p"; }
    name=$(layout Layout) variant=$(layout Variant)
    [ -z "$name" ] || export XKB_DEFAULT_LAYOUT="$name"
    [ -z "$name" ] || [ -z "$variant" ] || export XKB_DEFAULT_VARIANT="$variant"
fi
"$programs/systemb" "${1:-$here/../sessions/$session.yaml}"
