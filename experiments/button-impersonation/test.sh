#!/bin/bash
# SPDX-License-Identifier: MIT
# Runs the same two binaries on the stock toolkits and on libknight, clicks the
# button three times with a real pointer, then closes the window.
cd "$(dirname "$0")" && mkdir -p build/shots
export GSK_RENDERER=cairo GTK_A11Y=none NO_AT_BRIDGE=1 KNIGHT_DUMP=1
unset WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS
fail() { echo "FAIL $*"; exit 1; }

run() { # toolkit, stock|knight
    local name=$1-$2 log=build/shots/$1-$2.log win
    exec {fd}<> <(:)
    Xvfb -displayfd $fd -screen 0 640x480x24 -nolisten tcp >/dev/null 2>&1 & xvfb=$!
    trap 'kill $app $xvfb 2>/dev/null' EXIT
    read -r -t 10 -u $fd n || fail "$name: no display"
    export DISPLAY=:$n
    [ "$2" = knight ] && export LD_LIBRARY_PATH=$PWD/build/knight
    ./build/counter-$1 >"$log" 2>&1 & app=$!
    win=$(timeout 15 xdotool search --sync --onlyvisible --name '^Counter$' | tail -1)
    [ -n "$win" ] || { cat "$log"; fail "$name: no window"; }
    sleep 0.7
    grep -oE '/[^ ]*(libgtk-4|libQt6(Gui|Widgets)|libknight)[^ ]*' /proc/$app/maps | sort -u >"$log.libs"
    import -window "$win" build/shots/$name-0.png
    eval "$(xdotool getwindowgeometry --shell "$win" | grep -E '^(WIDTH|HEIGHT)=')"
    for i in 1 2 3; do
        xdotool mousemove --window "$win" $((WIDTH / 2)) $((HEIGHT - 41)) click 1
        for _ in $(seq 50); do grep -q "clicked $i" "$log" && break; sleep 0.1; done
        grep -q "clicked $i" "$log" || { cat "$log"; fail "$name: click $i not seen"; }
    done
    xdotool mousemove 639 479; sleep 0.4
    import -window "$win" build/shots/$name-3.png
    ./build/close-window "$win"
    timeout 10 tail --pid=$app -f /dev/null || fail "$name: did not exit"
    wait $app; local status=$?
    grep -q closing "$log" || fail "$name: close handler not called"
    [ $status = 0 ] || { tail -5 "$log"; fail "$name: exit status $status"; }
    if [ "$2" = knight ]; then
        grep -vq "$PWD/build/knight/" "$log.libs" && fail "$name: a stock toolkit was loaded"
    else
        grep -q "$PWD/build/knight/" "$log.libs" && fail "$name: libknight was loaded"
    fi
    echo "ok   $name ${WIDTH}x$HEIGHT"
}

pids=()
for t in gtk4 qt6; do for v in stock knight; do (run $t $v) & pids+=($!); done; done
bad=0; for p in "${pids[@]}"; do wait $p || bad=1; done
[ $bad = 0 ] || exit 1
for i in 0 3; do
    n=$(compare -metric AE build/shots/gtk4-knight-$i.png build/shots/qt6-knight-$i.png null: 2>&1)
    [ "$n" = 0 ] || fail "after $i clicks, the two apps differ by $n pixels"
done
echo "ok   both apps draw identical pixels on libknight"
