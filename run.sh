#!/bin/sh
# SPDX-License-Identifier: MIT
# Builds BlackWind and opens it in a window on the desktop you are using:
#
#     ./run.sh [SESSION.yaml]
#
# Nothing is installed. sessions/start.sh says more.
set -e
[ -n "$DISPLAY$WAYLAND_DISPLAY" ] || { echo "run.sh: start this from a desktop, on X11 or Wayland" >&2; exit 1; }
cargo build --release --workspace --locked --manifest-path "$(dirname "$0")/Cargo.toml"
exec "$(dirname "$0")/sessions/start.sh" "$@"
