/* SPDX-License-Identifier: MIT
 * Three seconds after a key it opens a dialog, wherever the user is by then. */
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <unistd.h>

int main(void) {
    Display *d = XOpenDisplay(NULL);
    if (!d) return 1;
    Window root = DefaultRootWindow(d), w = XCreateSimpleWindow(d, root, 0, 0, 300, 200, 0, 0, 0x1f9d6a);
    XStoreName(d, w, "Hidden");
    XSelectInput(d, w, KeyPressMask);
    XMapWindow(d, w);
    for (int done = 0;;) {
        XEvent e;
        XNextEvent(d, &e);
        if (e.type != KeyPress || done) continue;
        done = 1;
        sleep(3);
        Window o = XCreateSimpleWindow(d, root, 0, 0, 160, 80, 0, 0, 0xd9660a);
        XSetTransientForHint(d, o, w);
        XStoreName(d, o, "Dialog");
        XMapWindow(d, o);
    }
}
