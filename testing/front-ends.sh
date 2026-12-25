#!/bin/sh
# SPDX-License-Identifier: MIT
# The setting "Theme other apps too": where apps from the launcher look for libraries first.
set -e
cd "$(dirname "$0")/.."
here=$(mktemp -d)
trap 'rm -rf "$here"' EXIT
mkdir -p "$here/bin" "$here/lib" "$here/config/blackwind"
cp target/debug/bw-linux-apps "$here/bin/"
cp target/debug/libbw_app.so target/debug/libbwbus.so "$here/lib/"
export XDG_CONFIG_HOME="$here/config"
settings=$here/config/blackwind/settings.yaml

# expect TEXT: what an app gets
expect() {
    got=$("$here/bin/bw-linux-apps" --start sh -c 'echo "${LD_LIBRARY_PATH-unset} $1"' sh 'a  b' 2>"$here/said")
    [ "$got" = "$1 a  b" ] && return
    echo "testing/front-ends.sh: expected \"$1\", but got \"$got\" and:" >&2
    cat "$here/said" >&2
    exit 1
}

unset LD_LIBRARY_PATH
expect unset
echo "front-ends: true" >"$settings"
expect unset
grep -q "there are no front ends" "$here/said"
mkdir "$here/lib/front-ends"
expect "$here/lib/front-ends"
export LD_LIBRARY_PATH=/a:/b
expect "$here/lib/front-ends:/a:/b"
echo "front-ends: false" >"$settings"
expect /a:/b
# It is the app itself afterwards, and one that isn't there is an error.
[ "$("$here/bin/bw-linux-apps" --start false || echo $?)" = 1 ]
said=$("$here/bin/bw-linux-apps" --start /no/such 2>&1) && exit 1
case $said in *"/no/such: "*) ;; *) echo "testing/front-ends.sh: $said" >&2; exit 1 ;; esac
