#!/usr/bin/python3
# SPDX-License-Identifier: MIT
"""A window of SDL 2, like that of a game. A click makes it look around with the mouse, another one sets the mouse free,
and the third keeps it in the window. The title says how far the mouse went since the last click, and where the pointer
is."""
import ctypes
import sys

sdl = ctypes.CDLL("libSDL2-2.0.so.0")
sdl.SDL_CreateWindow.restype = sdl.SDL_CreateRenderer.restype = ctypes.c_void_p
sdl.SDL_CreateRenderer.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_uint32]
for name in ("SDL_SetWindowTitle", "SDL_SetWindowGrab", "SDL_RenderClear", "SDL_RenderPresent"):
    getattr(sdl, name).argtypes = [ctypes.c_void_p, ctypes.c_char_p if "Title" in name else ctypes.c_int][
        : 1 if "Render" in name else 2
    ]
sdl.SDL_GetError.restype = ctypes.c_char_p
CENTERED, SHOWN = 0x2FFF0000, 4
QUIT, MOTION, DOWN = 0x100, 0x400, 0x401


def fail(what):
    sys.exit(f"{what}: {sdl.SDL_GetError().decode()}")


name = sys.argv[1]
if sdl.SDL_Init(0x20) != 0:
    fail("SDL_Init")
window = sdl.SDL_CreateWindow(name.encode(), CENTERED, CENTERED, 300, 200, SHOWN)
renderer = sdl.SDL_CreateRenderer(window, -1, 1) if window else None
if not renderer:
    fail("no window")
event = (ctypes.c_int32 * 16)()
modes = ["free", "looks", "free", "stays"]
clicks, x, y, at = 0, 0, 0, (0, 0)
while True:
    sdl.SDL_RenderClear(renderer)
    sdl.SDL_RenderPresent(renderer)
    if not sdl.SDL_WaitEventTimeout(event, 100):
        continue
    if event[0] == QUIT:
        break
    if event[0] == MOTION:
        x, y, at = x + event[7], y + event[8], (event[5], event[6])
    elif event[0] == DOWN:
        clicks, x, y = clicks + 1, 0, 0
        mode = modes[clicks % 4]
        if sdl.SDL_SetRelativeMouseMode(int(mode == "looks")) != 0:
            fail("SDL_SetRelativeMouseMode")
        sdl.SDL_SetWindowGrab(window, int(mode == "stays"))
    else:
        continue
    place = "" if modes[clicks % 4] == "looks" else f", at {at[0]} {at[1]}"
    sdl.SDL_SetWindowTitle(window, f"{name} {modes[clicks % 4]}: {x} {y}{place}".encode())
    print(f"{name} {modes[clicks % 4]}: {x} {y}{place}", flush=True)
sdl.SDL_Quit()
