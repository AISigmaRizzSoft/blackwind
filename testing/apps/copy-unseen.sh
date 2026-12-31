#!/bin/sh
# SPDX-License-Identifier: MIT
# For copy-unseen.yaml: this has no window, and a terminal is in use.
paste() { xclip -o -selection "$1" 2>/dev/null; }
fail() { echo "$1"; exit 1; }
sleep 1.5
for selection in clipboard primary; do
    # Not from here, and the user hasn't said that this may see it.
    before=$(paste $selection)
    [ -z "$before" ] || fail "reads '$before' from another app"
    printf 'secret' | xclip -i -selection $selection || exit 1
    sleep 0.2
    [ "$(paste $selection)" = secret ] || fail "$selection doesn't have what this copied"
done
# From here on the user allows it, and copies something in the terminal.
for _ in $(seq 100); do
    [ "$(paste clipboard)" = later ] && exit
    sleep 0.05
done
fail "can't see what the user copied, though that is allowed"
