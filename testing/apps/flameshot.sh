#!/bin/sh
# SPDX-License-Identifier: MIT
# Start Flameshot as the launcher does, and wait until the picture that it copies has
# the size that flameshot.yaml drags.
set -u
export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus"
HOME=$(mktemp -d)
export HOME
bw-linux-apps --start flameshot >"$HOME/log" 2>&1 &
app=$!
trap 'cat "$HOME/log"; kill $app; rm -rf "$HOME"' EXIT
# Not sooner, since wl-paste has a window of its own for a moment, which would take the
# keyboard from the editor.
for _ in $(seq 150); do
    grep -q 'saved to clipboard' "$HOME/log" && break
    sleep 0.1
done
sleep 0.5
wl-paste -t image/png >"$HOME/copied.png"
# Width and height, as in every PNG file.
size=$(od -An -j16 -N8 -tu1 "$HOME/copied.png" | tr -s ' ')
echo "the size is$size"
[ "$size" = " 0 0 1 145 0 0 1 125" ]
