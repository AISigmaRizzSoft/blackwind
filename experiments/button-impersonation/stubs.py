#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Fill in the rest of a real library's interface.

    stubs.py REAL_LIBRARY OUT_PREFIX OBJECT...

Writes OUT_PREFIX.s, with a stub for every function REAL_LIBRARY exports that
the objects don't define, and OUT_PREFIX.map, which copies its symbol versions.
A stub stops the program and names the missing function. Missing *data* cannot
be stubbed, so an app that needs it fails at load time instead.
"""
import subprocess
import sys


def symbols(path, *flags):
    out = subprocess.run(["readelf", "-W", *flags, path], capture_output=True, text=True, check=True).stdout
    for line in out.splitlines():
        f = line.split()
        if len(f) >= 8 and f[0].rstrip(":").isdigit() and f[6] != "UND" and f[4] in ("GLOBAL", "WEAK"):
            name, _, version = f[7].partition("@")
            yield name, version.lstrip("@"), f[3]


real, prefix, *objects = sys.argv[1:]
ours = {n for o in objects for n, _, _ in symbols(o, "-s")}
exports = {n: (v, t) for n, v, t in symbols(real, "--dyn-syms") if n != v and t in ("FUNC", "OBJECT")}

with open(prefix + ".s", "w") as s:
    s.write('.section .note.GNU-stack,"",@progbits\n.text\n')
    count = 0
    for i, (name, (_, kind)) in enumerate(exports.items()):
        if name in ours or kind != "FUNC":
            continue
        count += 1
        s.write(f'.globl "{name}"\n.type "{name}",@function\n"{name}":\n'
                f'  leaq .Ln{i}(%rip), %rdi\n  jmp knight_missing\n'
                f'.section .rodata\n.Ln{i}: .asciz "{name}"\n.text\n')

versions = {}
for name, (version, _) in exports.items():
    versions.setdefault(version, []).append(name)
with open(prefix + ".map", "w") as m:
    for version, names in versions.items():
        if version:
            m.write(version + " {\n" + "".join(f'  "{n}";\n' for n in names) + "};\n")

done = sum(1 for n in exports if n in ours and exports[n][1] == "FUNC")
print(f"{prefix}: {done} functions implemented, {count} stubbed")
