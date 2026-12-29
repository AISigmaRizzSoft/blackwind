#!/bin/sh
# SPDX-License-Identifier: MIT
# For data-control.yaml.
expect() {
    for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do
        got=$("$@" 2>/dev/null)
        [ "$got" = "$want" ] && return
        sleep 0.1
    done
    echo "$* got '$got' instead of '$want'"
    exit 1
}
# There is no shell that could ask the user.
mkdir -p "$XDG_CONFIG_HOME/blackwind"
echo 'defaults: {clipboard: allow}' >"$XDG_CONFIG_HOME/blackwind/permissions.yaml"
printf 'schön €' | waycopy || exit 1
want='schön €'
expect waypaste
! command -v xclip >/dev/null || expect xclip -o -selection clipboard -t UTF8_STRING
printf 'selected' | waycopy -p || exit 1
want=selected
expect waypaste -p
want='schön €'
expect waypaste
command -v xclip >/dev/null || { echo 'without the part with X11: needs xclip'; exit 0; }
printf 'from X11' | xclip -i -selection clipboard || exit 1
want='from X11'
expect waypaste -t UTF8_STRING
