#!/bin/sh
# SPDX-License-Identifier: MIT
# Copies between X11 and Wayland apps in both directions, and shows how it went
# as the title of the terminal it runs in.
title() { printf '\033]2;%s\007' "$1"; }
fail() { title "failed: $1"; read -r _; exit 1; }
many() { seq 1 400000; }

# X11 to Wayland.
printf 'grüße' | xclip -i -selection clipboard
[ "$(wl-paste --no-newline)" = 'grüße' ] || fail 'text from X11'
wl-paste --list-types | grep -q '^text/plain;charset=utf-8$' || fail 'types from X11'
printf 'picked' | xclip -i -selection primary
[ "$(wl-paste --primary --no-newline)" = picked ] || fail 'selection from X11'
many | xclip -i -selection clipboard -t image/png
[ "$(wl-paste --type image/png | md5sum)" = "$(many | md5sum)" ] || fail 'much from X11'

# Wayland to X11.
printf 'schön €' | wl-copy
[ "$(xclip -o -selection clipboard -t UTF8_STRING)" = 'schön €' ] || fail 'text from Wayland'
[ "$(xclip -o -selection clipboard -t STRING | od -An -tx1 | tr -d ' ')" = 736368f66e203f ] || fail 'old text'
xclip -o -selection clipboard -t TARGETS | grep -q '^UTF8_STRING$' || fail 'types from Wayland'
xclip -o -selection clipboard -t image/png 2>/dev/null && fail 'a type that is not there'
printf 'marked' | wl-copy --primary
[ "$(xclip -o -selection primary)" = marked ] || fail 'selection from Wayland'
many | wl-copy --type image/png
[ "$(xclip -o -selection clipboard -t image/png | md5sum)" = "$(many | md5sum)" ] || fail 'much from Wayland'

wl-copy --clear
xclip -o -selection clipboard 2>/dev/null && fail 'cleared'
title 'all fine'
read -r _
