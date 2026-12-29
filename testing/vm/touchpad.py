#!/usr/bin/python3
# SPDX-License-Identifier: MIT
"""A touchpad for screen.py, in the virtual machine, as root. On it, three fingers go to the right, two go apart, and
four rest. It has the size and precision of one in a laptop."""
import fcntl, os, struct, time

SYN, KEY, ABS = 0, 1, 3
TOUCH, FINGER, TOOLS = 0x14A, 0x145, {1: 0x145, 2: 0x14D, 3: 0x14E, 4: 0x14F}
X, Y, SLOT, MT_X, MT_Y, ID = 0, 1, 0x2F, 0x35, 0x36, 0x39
# 40 units per millimetre.
WIDE, HIGH, FINE = 4400, 2800, 40

pad = os.open("/dev/uinput", os.O_WRONLY)
call = lambda number, value: fcntl.ioctl(pad, number, value)
for kind in KEY, ABS:
    call(0x40045564, kind)  # UI_SET_EVBIT
for key in 0x110, TOUCH, *TOOLS.values():
    call(0x40045565, key)  # UI_SET_KEYBIT
for prop in 0, 2:
    call(0x4004556E, prop)  # UI_SET_PROPBIT: it moves a pointer, and is a button itself
for axis, last, fine in (X, WIDE, FINE), (Y, HIGH, FINE), (MT_X, WIDE, FINE), (MT_Y, HIGH, FINE), (SLOT, 4, 0), (ID, 65535, 0):
    call(0x401C5504, struct.pack("Hxx6i", axis, 0, 0, last, 0, 0, fine))  # UI_ABS_SETUP
call(0x405C5503, struct.pack("HHHH80sI", 3, 1, 1, 1, b"Test Touchpad", 0))  # UI_DEV_SETUP
call(0x5501, 0)  # UI_DEV_CREATE
time.sleep(5)  # until it was noticed


def say(*events):
    now = b"".join(struct.pack("qqHHi", 0, 0, *e) for e in [*events, (SYN, 0, 0)])
    os.write(pad, now)
    time.sleep(0.012)


def fingers(places, steps):
    """Put them down, take them along to where the function says, and take them away."""
    count, last = len(places(0)), 0
    for step in range(steps + 1):
        events = []
        for i, (x, y) in enumerate(places(step / steps)):
            events.append((ABS, SLOT, i))
            if step == 0:
                last += 1
                events.append((ABS, ID, last))
            events += [(ABS, MT_X, int(x)), (ABS, MT_Y, int(y))]
            if i == 0:
                events += [(ABS, X, int(x)), (ABS, Y, int(y))]
        if step == 0:
            events += [(KEY, TOUCH, 1), (KEY, TOOLS[count], 1)]
        say(*events)
    up = [e for i in range(count) for e in ((ABS, SLOT, i), (ABS, ID, -1))]
    say(*up, (KEY, TOUCH, 0), (KEY, TOOLS[count], 0))
    time.sleep(1)


fingers(lambda t: [(800 + 700 * i + 1600 * t, 1400) for i in range(3)], 40)
fingers(lambda t: [(1900 - 1000 * t, 1400), (2500 + 1000 * t, 1400)], 40)
fingers(lambda t: [(700 + 800 * i, 1400 + t) for i in range(4)], 80)
