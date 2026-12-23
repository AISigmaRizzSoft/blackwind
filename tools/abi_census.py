#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Count how much of GTK4, libadwaita and Qt6 a set of apps really imports.

    mkdir debs root && cd debs
    apt-get download libgtk-4-1 libadwaita-1-0 libqt6core6t64 libqt6gui6t64 \\
        libqt6widgets6t64 nautilus qbittorrent ...
    for d in *.deb; do dpkg-deb -x "$d" "../root/$d"; done
    python3 abi_census.py ../root

Only binaries that link a toolkit directly (DT_NEEDED) count towards it. Without
that check, Qt5 and GTK3 apps match by symbol name and inflate the result.
Counts are ELF imports only: they miss GtkBuilder XML, QML, GObject properties
and signals, vtable slots, and code inlined from headers.
"""
import os
import subprocess
import sys
from collections import Counter
from concurrent.futures import ThreadPoolExecutor

LIBS = {
    "gtk4": "libgtk-4.so.1",
    "adwaita": "libadwaita-1.so.0",
    "QtCore": "libQt6Core.so.6",
    "QtGui": "libQt6Gui.so.6",
    "QtWidgets": "libQt6Widgets.so.6",
}
# The toolkits import each other; they are not apps.
TOOLKIT_PACKAGES = ("libgtk-4", "libadwaita", "libqt6")


def readelf(*args):
    return subprocess.run(["readelf", "-W", *args], capture_output=True,
                          text=True, errors="replace").stdout


def inspect(path):
    """Return (exported names, imported names, dynamic section text)."""
    defined, undefined = set(), set()
    for line in readelf("--dyn-syms", path).splitlines():
        f = line.split()
        if len(f) < 8 or not f[0].rstrip(":").isdigit() or f[4] == "LOCAL":
            continue
        name, _, version = f[7].partition("@")
        if f[6] == "UND":
            undefined.add(name)
        elif "PRIVATE" not in version and name not in ("_init", "_fini"):
            defined.add(name)
    return defined, undefined, readelf("-d", path)


def main(root):
    paths = []
    for dirpath, _, files in os.walk(root):
        for name in files:
            p = os.path.join(dirpath, name)
            if os.path.isfile(p) and not os.path.islink(p):
                with open(p, "rb") as fh:
                    if fh.read(4) == b"\x7fELF":
                        paths.append(p)
    with ThreadPoolExecutor() as pool:
        elfs = dict(zip(paths, pool.map(inspect, paths)))

    exports = {}
    for lib, soname in LIBS.items():
        for p, (defined, _, _) in elfs.items():
            if os.path.basename(p).startswith(soname):
                exports[lib] = defined
        if lib not in exports:
            sys.exit(f"{soname} not found under {root}")

    used = {}
    for p, (_, undefined, dynamic) in elfs.items():
        app = os.path.relpath(p, root).split(os.sep)[0].split("_")[0]
        if app.startswith(TOOLKIT_PACKAGES):
            continue
        for lib, soname in LIBS.items():
            if f"[{soname}]" in dynamic:
                hits = undefined & exports[lib]
                if hits:
                    used.setdefault(app, {}).setdefault(lib, set()).update(hits)

    for app in sorted(used):
        print(f"{app:24}", "  ".join(f"{k}={len(v)}" for k, v in used[app].items()))
    print(f"\n{'library':10} {'exports':>8} {'imported':>9} {'by 1 app':>9} {'apps':>5}")
    for lib in LIBS:
        sets = [u[lib] for u in used.values() if lib in u]
        n = Counter(s for one in sets for s in one)
        single = sum(c == 1 for c in n.values())
        print(f"{lib:10} {len(exports[lib]):8} {len(n):9} {single:9} {len(sets):5}")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(sys.argv[1])
