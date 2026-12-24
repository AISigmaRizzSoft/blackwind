/* SPDX-License-Identifier: MIT */
/* Windows that want to be where the screen isn't, as after a larger one. */
#include <X11/Xlib.h>
#include <X11/Xutil.h>

int main( void )
{
    /* Beyond the corner, to the left of the screen, and partly over its edge. */
    static const struct { const char *title; int x, y, late; unsigned long color; } all[] = {
        { "Beyond", 3000, 2000, 0, 0x306090 }, { "Before", -900, 100, 1, 0x309060 }, { "Edge", 700, 300, 1, 0x903060 } };
    Display *dpy = XOpenDisplay( NULL );
    Window w;
    XEvent e;
    int i;

    if (!dpy) return 1;
    for (i = 0; i < 3; i++)
    {
        XSizeHints hints = { .flags = USPosition | PSize, .x = all[i].x, .y = all[i].y, .width = 240, .height = 120 };

        w = XCreateSimpleWindow( dpy, DefaultRootWindow( dpy ), all[i].x, all[i].y, 240, 120, 0, 0, all[i].color );
        XSetWMNormalHints( dpy, w, &hints );
        XStoreName( dpy, w, all[i].title );
        XSelectInput( dpy, w, KeyPressMask | ExposureMask );
        XMapWindow( dpy, w );
        do XNextEvent( dpy, &e ); while (e.type != Expose);
        if (all[i].late) XMoveWindow( dpy, w, all[i].x, all[i].y );
    }
    do XNextEvent( dpy, &e ); while (e.type != KeyPress);
    return 0;
}
