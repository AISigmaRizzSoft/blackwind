#!/bin/sh
# SPDX-License-Identifier: MIT
# Removes everything that install.sh put on the system:
#
#     /opt/blackwind/uninstall.sh
set -e
if [ "$(id -u)" != 0 ]; then
    command -v sudo >/dev/null && exec sudo /opt/blackwind/uninstall.sh "$@"
    exec doas /opt/blackwind/uninstall.sh "$@"
fi
cd /
rm -f /usr/share/wayland-sessions/blackwind.desktop
rm -rf /opt/blackwind/bin /opt/blackwind/lib /opt/blackwind/sessions /opt/blackwind/settings
rm -f /opt/blackwind/LICENSE /opt/blackwind/uninstall.sh
rmdir /opt/blackwind 2>/dev/null || echo "Kept /opt/blackwind, it has files that aren't from BlackWind."
if [ "$1" != --quiet ]; then
    echo "BlackWind is removed. Each user's own settings are still in ~/.config/blackwind,"
    echo "and what is known of the last session in ~/.local/state/blackwind."
fi
exit 0
