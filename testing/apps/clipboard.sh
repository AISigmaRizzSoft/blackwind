#!/bin/sh
# SPDX-License-Identifier: MIT
# Copies between X11 and Wayland apps in both directions, and shows how it went
# as the title of the terminal it runs in.
title() { printf '\033]2;%s\007' "$1"; }
fail() { title "failed: $1"; read -r _; exit 1; }
many() { seq 1 400000; }

# works WHAT COPY PASTE RESULT: copying and pasting with these commands gives
# this. Only the app in use may paste, and wl-paste is that for a moment, with a
# window of its own. Both also copy in the background and don't say when they
# have. So this is patient, and copies again after a while.
works() {
    for _ in 1 2 3 4 5 6 7 8; do
        eval "$2"
        for _ in 1 2 3 4 5 6 7 8; do
            [ "$(eval "$3" 2>/dev/null)" != "$4" ] || return 0
            sleep 0.05
        done
    done
    fail "$1"
}

# X11 to Wayland.
text="printf 'grüße' | xclip -i -selection clipboard"
works 'text from X11' "$text" 'wl-paste --no-newline' 'grüße'
works 'types from X11' "$text" "wl-paste --list-types | grep '^text/plain;charset=utf-8$'" 'text/plain;charset=utf-8'
works 'selection from X11' 'printf picked | xclip -i -selection primary' 'wl-paste --primary --no-newline' picked
works 'much from X11' 'many | xclip -i -selection clipboard -t image/png' \
    'wl-paste --type image/png | md5sum' "$(many | md5sum)"

# Wayland to X11.
text="printf 'schön €' | wl-copy"
works 'text from Wayland' "$text" 'xclip -o -selection clipboard -t UTF8_STRING' 'schön €'
works 'old text' "$text" "xclip -o -selection clipboard -t STRING | od -An -tx1 | tr -d ' '" 736368f66e203f
works 'types from Wayland' "$text" "xclip -o -selection clipboard -t TARGETS | grep '^UTF8_STRING$'" UTF8_STRING
xclip -o -selection clipboard -t image/png 2>/dev/null && fail 'a type that is not there'
works 'selection from Wayland' 'printf marked | wl-copy --primary' 'xclip -o -selection primary' marked
works 'much from Wayland' 'many | wl-copy --type image/png' \
    'xclip -o -selection clipboard -t image/png | md5sum' "$(many | md5sum)"

works cleared 'wl-copy --clear' 'xclip -o -selection clipboard || echo nothing' nothing
title 'all fine'
read -r _
