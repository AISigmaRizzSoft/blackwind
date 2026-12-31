#!/bin/sh
# SPDX-License-Identifier: MIT
# For copy-unseen.yaml: this has no window, and a terminal is in use.
paste() { xclip -o -selection "$1" 2>/dev/null; }
sleep 1.5
for selection in clipboard primary; do
    # Not from here, so it isn't ours to read.
    before=$(paste $selection)
    [ -z "$before" ] || { echo "reads '$before' from another app"; exit 1; }
    printf 'secret' | xclip -i -selection $selection || exit 1
    sleep 0.2
    [ "$(paste $selection)" = secret ] || { echo "$selection doesn't have what this copied"; exit 1; }
done
