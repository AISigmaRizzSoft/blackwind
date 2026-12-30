#!/bin/sh
# SPDX-License-Identifier: MIT
# For sound.yaml: `sound.sh serve` is PipeWire with a speaker and a microphone that aren't real, `sound.sh start` an app,
# `sound.sh check` looks at what is connected, and `sound.sh probe` is for sound-probe.yaml.
export XDG_CONFIG_HOME=/tmp/bw-test-sound/config XDG_STATE_HOME=/tmp/bw-test-sound/state
export PULSE_SERVER="unix:$XDG_RUNTIME_DIR/pulse/native"
case $1 in
serve)
    rm -rf /tmp/bw-test-sound
    mkdir -p $XDG_CONFIG_HOME/pipewire/pipewire.conf.d
    cat >$XDG_CONFIG_HOME/pipewire/pipewire.conf.d/test.conf <<END
context.objects = [
    { factory = adapter args = { factory.name = support.null-audio-sink node.name = speaker media.class = Audio/Sink audio.position = [ MONO ] } }
    { factory = adapter args = { factory.name = support.null-audio-sink node.name = mic media.class = Audio/Source/Virtual audio.position = [ MONO ] } }
]
END
    # WirePlumber doesn't start without a system bus. This one is only for it.
    dbus-daemon --session --nofork --nopidfile --address="unix:path=$XDG_RUNTIME_DIR/other-bus" &
    export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/other-bus" DBUS_SYSTEM_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/other-bus"
    pipewire &
    until pw-cli info 0 >/dev/null 2>&1; do sleep 0.1; done
    # Nothing for Bluetooth, which needs logind: version 0.5 has a name for that, and 0.4 only files to replace.
    mkdir -p $XDG_CONFIG_HOME/wireplumber/bluetooth.lua.d
    touch $XDG_CONFIG_HOME/wireplumber/bluetooth.lua.d/90-enable-all.lua
    if wireplumber --help | grep -q -- --profile; then wireplumber --profile main-embedded & else wireplumber & fi
    pipewire-pulse &
    until pactl info 2>/dev/null | grep -q 'Default Source: mic'; do sleep 0.1; done
    touch "$XDG_RUNTIME_DIR/sound-is-there"
    wait
    ;;
start)
    # Something that plays or records
    first=sound-is-there
    [ "$2" != pw-record ] || first=recorder
    until [ -e "$XDG_RUNTIME_DIR/$first" ]; do sleep 0.1; done
    shift
    exec "$@" >/dev/null
    ;;
probe)
    # A program that tries the microphone, and with "denied" one that then listens to it, too
    until [ -e "$XDG_RUNTIME_DIR/sound-is-there" ]; do sleep 0.1; done
    python3 testing/apps/sound-probe.py || exit
    [ "$2" = denied ] || exit 0
    # It gets as much as from a microphone, but only silence.
    timeout 5 parec | head -c 50000 >/tmp/bw-test-sound/heard
    head -c 50000 /dev/zero | cmp - /tmp/bw-test-sound/heard || exit
    ;;
check)
    # Which app is connected to which device.
    now() {
        pw-link -l 2>/dev/null | awk '
            /^[^ ]/ { sub(/:.*/, ""); from = $0 }
            /\|->/ { sub(/.*\|-> */, ""); sub(/:.*/, ""); print from " > " $0 }
        ' | sort -u
    }
    expect() {
        for _ in $(seq 80); do
            got=$(now)
            [ "$got" = "$1" ] && return
            sleep 0.1
        done
        echo "at $2: '$got' instead of '$1'"
        exit 1
    }
    # Everything else is at hand, and what the microphone would say goes nowhere until the user has decided.
    expect "blackwind.silence > parec
pacat > speaker
speaker > meter" "the question"
    # "This time"
    expect "mic > parec
pacat > speaker
speaker > meter" "the answer"
    touch "$XDG_RUNTIME_DIR/recorder"
    expect "blackwind.silence > pw-record
mic > parec
pacat > speaker
speaker > meter" "the second question"
    # "Never", and Settings says that the player has to be silent.
    expect "blackwind.silence > pw-record
mic > parec
pacat > blackwind.silence
speaker > meter" "the silent player"
    # bw-pipewire starts again, and has to ask again. The user allows it for all in Settings, except for one app.
    expect "blackwind.silence > parec
blackwind.silence > pw-record
pacat > blackwind.silence
speaker > meter" "the crash"
    expect "blackwind.silence > pw-record
mic > parec
pacat > blackwind.silence
speaker > meter" "allowing it for all"
    expect "mic > parec
mic > pw-record
pacat > speaker
speaker > meter" "the end of the rules"
    ;;
esac
