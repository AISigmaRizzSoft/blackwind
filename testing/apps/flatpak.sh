#!/bin/sh
# SPDX-License-Identifier: MIT
# For flatpak.yaml.
export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus" XDG_DATA_HOME=/tmp/bw-test-flatpak
app=org.example.App
# The first word of a permission is what it is for.
now() {
    for table in screenshot inhibit; do
        flatpak permissions $table 2>/dev/null | tr '\t' ' ' | tr -s ' ' | grep "$table.*org.example"
    done | sed 's/ *0x00//; s/ *$//'
}
expect() {
    for _ in $(seq 40); do
        got=$(now)
        [ "$got" = "$1" ] && return
        sleep 0.1
    done
    echo "the store has '$got' instead of '$1'"
    exit 1
}
flatpak permission-set inhibit inhibit $app logout || exit 1
expect "inhibit inhibit $app logout"
expect "screenshot screenshot $app yes
inhibit inhibit $app logout,switch,suspend"
expect "screenshot screenshot $app no
inhibit inhibit $app logout,switch,suspend"
expect "inhibit inhibit $app logout"
