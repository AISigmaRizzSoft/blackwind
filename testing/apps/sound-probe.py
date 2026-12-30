# SPDX-License-Identifier: MIT
"""Opens the microphone for a moment to see what kind it is, without recording, as Wine does for every program that plays
sound. For sound-probe.yaml."""
import ctypes
import time

pulse = ctypes.CDLL("libpulse.so.0")
for name in ("pa_mainloop_new", "pa_mainloop_get_api", "pa_context_new", "pa_stream_new"):
    getattr(pulse, name).restype = ctypes.c_void_p
READY = {"context": 4, "stream": 2}
START_CORKED = 1


class Spec(ctypes.Structure):
    _fields_ = [("format", ctypes.c_int), ("rate", ctypes.c_uint32), ("channels", ctypes.c_uint8)]


loop = ctypes.c_void_p(pulse.pa_mainloop_new())
context = ctypes.c_void_p(pulse.pa_context_new(ctypes.c_void_p(pulse.pa_mainloop_get_api(loop)), b"probe"))


def wait(kind, thing):
    until = time.monotonic() + 5
    while (state := getattr(pulse, f"pa_{kind}_get_state")(thing)) != READY[kind]:
        if state > READY[kind] or time.monotonic() > until:
            raise SystemExit(f"the {kind} isn't ready, but {state}")
        pulse.pa_mainloop_iterate(loop, 0, None)
        time.sleep(0.001)


assert pulse.pa_context_connect(context, None, 0, None) == 0
wait("context", context)
for _ in range(5):
    stream = ctypes.c_void_p(pulse.pa_stream_new(context, b"format test stream", ctypes.byref(Spec(5, 48000, 2)), None))
    assert pulse.pa_stream_connect_record(stream, None, None, START_CORKED) == 0
    wait("stream", stream)
    pulse.pa_stream_disconnect(stream)
    pulse.pa_stream_unref(stream)
