#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-2.1-or-later
"""Compare what places.c printed for two libraries, and say only where differences start:

    why.py OURS REAL

    names   widgets that only one has, or that have other classes
    grows   whether it wants more room than it needs, across and down
    wants   other sizes wanted, though all that is in the widget wants the same
    places  other places in the parent, though the parent has the same size"""
import difflib
import re
import sys


class Node:
    def __init__(self, line):
        m = re.match(r'@( *)(\S+) (\S+),(\S+) ([\d.]+)x([\d.]+) wants (\S+) (\S+) grows (\d+) ?(.*)', line)
        self.depth, self.name, self.text = len(m[1]), m[2], m[10]
        self.at = tuple(float(m[i]) for i in range(3, 7))
        self.wants, self.grows = (m[7], m[8]), m[9]
        self.kids = []

    @property
    def kind(self):
        return self.name.split(".")[0]


def read(path):
    top = Node("@ all 0,0 0x0 wants 0 0 grows 00")
    top.depth = -1
    way = [top]
    for line in open(path, errors="replace"):
        n = Node(line)
        while way[-1].depth >= n.depth:
            way.pop()
        way[-1].kids.append(n)
        way.append(n)
    return top


said = {}


def say(kind, way, text):
    # Alike ones once, with how often.
    key = (kind, " > ".join(way[-3:]), text)
    said.setdefault(key, 0)
    said[key] += 1


def rel(n, up):
    return (n.at[0] - up.at[0], n.at[1] - up.at[1], n.at[2], n.at[3])


def close(a, b):
    return all(abs(x - y) < 0.6 for x, y in zip(a, b))


def compare(a, b, way):
    """Whether all wants in it are the same."""
    pairs = []
    match = difflib.SequenceMatcher(None, [k.kind for k in a.kids], [k.kind for k in b.kids], False)
    same = True
    ours, real = [], []
    for op, a0, a1, b0, b1 in match.get_opcodes():
        if op == "equal":
            pairs += zip(a.kids[a0:a1], b.kids[b0:b1])
        else:
            ours += a.kids[a0:a1]
            real += b.kids[b0:b1]
    # The order can be another one.
    for n in list(ours):
        m = next((m for m in real if m.name == n.name), None) or next((m for m in real if m.kind == n.kind), None)
        if m:
            pairs.append((n, m))
            ours.remove(n)
            real.remove(m)
    for kind, nodes in ("ours", ours), ("real", real):
        for n in nodes:
            same = False
            say("names", way, f"only {kind}: {n.name}")
    for x, y in pairs:
        inner = way + [y.name + (" " + y.text if y.text else "")]
        if x.name != y.name:
            say("names", inner, f"ours is {x.name}")
        fine = compare(x, y, inner)
        if x.grows != y.grows and [k.grows for k in x.kids] == [k.grows for k in y.kids]:
            say("grows", inner, f"ours {x.grows}, real {y.grows}")
        if x.wants != y.wants:
            if fine:
                say("wants", inner, f"ours {' x '.join(x.wants)}, real {' x '.join(y.wants)}")
            same = False
        elif close(a.at[2:], b.at[2:]) and not close(rel(x, a), rel(y, b)):
            say("places", inner, "ours %g,%g %gx%g, real %g,%g %gx%g" % (rel(x, a) + rel(y, b)))
        same &= fine
    return same


compare(read(sys.argv[1]), read(sys.argv[2]), [])
for (kind, way, text), n in sorted(said.items(), key=lambda s: s[0][0]):
    print(f"{kind:6} {way}: {text}" + (f" ({n} times)" if n > 1 else ""))
