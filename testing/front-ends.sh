#!/bin/sh
# SPDX-License-Identifier: MIT
# The settings "Unify user interface" and "Wine integration": where apps from the launcher look first.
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

# Wine. The real one is a script that says how it was called.
wine() {
    said=$(PATH="$here/real:$PATH" "$here/bin/bw-linux-apps" --start env "$@" sh -c 'wine a "b  c"' 2>/dev/null | tail -1)
}
mkdir -p "$here/real" "$here/home" "$here/lib/wine-driver/bin" "$here/lib/wine-driver/x86_64-unix"
touch "$here/lib/wine-driver/x86_64-unix/winebw.so"
cp compat/wine/bw-wine "$here/lib/wine-driver/bin/wine"
cat >"$here/real/wine" <<'END'
#!/bin/sh
[ "$1" != --version ] || { echo "wine-$VERSION (some system)"; exit; }
[ "$1" != reg ] || echo "$*" >>"$HOME/reg"
echo "${WINEDLLPATH:+driver} $1 $2"
END
chmod +x "$here/real/wine"
is() { [ "$said" = "$1" ] || { echo "testing/front-ends.sh: expected \"$1\" from wine, but got \"$said\"" >&2; exit 1; }; }
unset WINEPREFIX WINEDLLPATH BW_WINE_DRIVER
wine HOME="$here/home" WIN32_DISPLAY=x VERSION=9.0
is " a b  c"
echo "wine-driver: true" >"$settings"
wine HOME="$here/home" WIN32_DISPLAY=x VERSION=9.0
is "driver a b  c"
grep -q 'Graphics /d bw,x11,wayland /f' "$here/home/reg"
# What the user has chosen stays the second choice, and once is enough.
mkdir "$here/home/.wine"
printf '[Software\\\\Wine\\\\Drivers] 1\n#time=1\n"Graphics"="wayland"\n\n' >"$here/home/.wine/user.reg"
wine HOME="$here/home" WIN32_DISPLAY=x VERSION=9.0
grep -q 'Graphics /d bw,wayland /f' "$here/home/reg"
# Programs with WPF draw without 3D, unless somebody has set that already.
grep -q 'DisableHWAcceleration /t REG_DWORD /d 1 /f' "$here/home/reg"
sed -i 's/"wayland"/"bw,wayland"/' "$here/home/.wine/user.reg"
printf '[Software\\\\Microsoft\\\\Avalon.Graphics] 1\n"DisableHWAcceleration"=dword:00000000\n\n' >>"$here/home/.wine/user.reg"
rm "$here/home/reg"
wine HOME="$here/home" WIN32_DISPLAY=x VERSION=9.0
is "driver a b  c"
# Another version, or a session without the layer: as if there was no driver.
wine HOME="$here/home" WIN32_DISPLAY=x VERSION=9.10
is " a b  c"
wine -u WIN32_DISPLAY HOME="$here/home" VERSION=9.0
is " a b  c"
[ ! -e "$here/home/reg" ]
echo "wine-driver: false" >"$settings"

# It is the app itself afterwards, and one that isn't there is an error.
[ "$("$here/bin/bw-linux-apps" --start false || echo $?)" = 1 ]
said=$("$here/bin/bw-linux-apps" --start /no/such 2>&1) && exit 1
case $said in *"/no/such: "*) ;; *) echo "testing/front-ends.sh: $said" >&2; exit 1 ;; esac
