/* SPDX-License-Identifier: MIT */
/* How win32 programs talk to bw-win32, the layer for their windows. What it all
 * means is explained in src/lib.rs. The functions are in libbw32.so.
 *
 * Unless it says otherwise, functions return -1 if the layer is gone and can be
 * called from any thread. They return the same for what makes no sense, which
 * changes nothing and is printed. Texts are UTF-8.
 *
 * The first field of bw32_state and bw32_notice is their size, also if they are
 * filled in here: struct bw32_notice notice = { .size = sizeof(notice) }; */
#ifndef BW32_H
#define BW32_H

#include <stddef.h>
#include <stdint.h>

/* Goes up when something here changes that is not only an addition. */
#define BW32_VERSION 2

struct bw32_rect
{
    int32_t left, top, right, bottom;
};

struct bw32_state
{
    uint32_t size;
    uint32_t owner, style, ex_style;
    struct bw32_rect window, client;
    uint32_t frame_top, frame_side;
    uint32_t seen;
};

enum bw32_kind
{
    BW32_NOTHING,      /* something new that this doesn't know */
    BW32_SCREEN,       /* The main monitor, which begins at 0, 0: x and y are its size, rect the
                        * part without panels. number says how many others there are. */
    BW32_KEYBOARD,     /* bw32_type and the others know of it already */
    BW32_FOCUS,        /* on */
    BW32_POINTER_MOVE, /* x, y */
    BW32_POINTER_LEAVE,
    BW32_BUTTON,       /* number, on, x, y */
    BW32_WHEEL,        /* x, y */
    BW32_KEY,          /* scan, number is the virtual key, on */
    BW32_CONFIGURE,    /* rect, on for maximized, edges, number is the count */
    BW32_DRAGGED,      /* on when it begins */
    BW32_MINIMIZE,     /* on */
    BW32_CLOSE,
    BW32_CANCEL,
    BW32_SHOWN,
    BW32_CLIPBOARD,    /* text has a format per line */
    BW32_WANTED,       /* text is the format, fd where to write it */
};

struct bw32_monitor
{
    struct bw32_rect area, work;
};

struct bw32_notice
{
    uint32_t size;
    uint32_t kind, window;
    int32_t x, y;
    struct bw32_rect rect;
    uint32_t real_width, real_height;
    uint32_t on, number, scan, edges;
    int fd; /* yours to close, or -1 */
    char text[4096];
    struct bw32_monitor others[15];
};

/* Edges of a window. */
enum
{
    BW32_TOP = 1,
    BW32_BOTTOM = 2,
    BW32_LEFT = 4,
    BW32_RIGHT = 8,
};

struct bw32_client;

/* Null if that didn't work. version is BW32_VERSION. A session of zero is a new one.
 * The connection stays for as long as the program. */
const struct bw32_client *bw32_connect(uint32_t version, const char *display, uint64_t session, const char *name);
uint64_t bw32_session(const struct bw32_client *);
/* Can be read when there may be notices. Threads that somebody ends from outside
 * have to wait for that, and not in here. */
int bw32_fd(const struct bw32_client *);
/* Only from one thread. Waits this many milliseconds, or forever if negative.
 * Returns 1 for a notice, and 0 if there was none. */
int bw32_next(const struct bw32_client *, struct bw32_notice *, int time);

int bw32_window(const struct bw32_client *, uint32_t window, const struct bw32_state *);
int bw32_destroy(const struct bw32_client *, uint32_t window);
int bw32_title(const struct bw32_client *, uint32_t window, const char *utf8);
/* Null for all of it. Only the first 2048 count. */
int bw32_shape(const struct bw32_client *, uint32_t window, const struct bw32_rect *, size_t count);
/* The key is 0xRRGGBB, or -1 for none. */
int bw32_layered(const struct bw32_client *, uint32_t window, uint8_t alpha, int64_t key, int pixels);
/* Returns 0 if the layer is still busy, and nothing was shown. */
int bw32_show(const struct bw32_client *, uint32_t window, const uint32_t *pixels, uint32_t width,
              uint32_t height, struct bw32_rect damage);
/* Its icon, of at most 256 x 256 pixels like those of bw32_pointer_image, or null for none.
 * Returns 0 if the layer is from before there were any. */
int bw32_icon(const struct bw32_client *, uint32_t window, const uint32_t *pixels, uint32_t width, uint32_t height);
/* Behind that one, or 0 for the front and 1 for the back. */
int bw32_stack(const struct bw32_client *, uint32_t window, uint32_t after);
int bw32_foreground(const struct bw32_client *, uint32_t window);
/* Without edges it is moved. */
int bw32_drag(const struct bw32_client *, uint32_t window, uint32_t edges);
/* One of win32's own, or 0 for none. */
int bw32_pointer(const struct bw32_client *, uint32_t number);
int bw32_pointer_image(const struct bw32_client *, const uint32_t *pixels, uint32_t width, uint32_t height,
                       uint32_t x, uint32_t y);
/* Zero for the real screen. */
int bw32_mode(const struct bw32_client *, uint32_t width, uint32_t height);

int bw32_keep_clipboard(const struct bw32_client *);
int bw32_copied(const struct bw32_client *, const char *formats);
/* Takes the fd. */
int bw32_paste(const struct bw32_client *, const char *format, int fd);

/* What a key types. Held are 1 for Shift, 2 for Ctrl, 4 for Alt and 8 for Caps
 * Lock. Returns how many characters, -1 for an accent that waits, and -2 if the
 * key isn't one that depends on the layout. With keep, accents stay as they are. */
int bw32_type(const struct bw32_client *, uint32_t key, uint32_t held, int keep, uint16_t *text, int size);
/* Its scan code, virtual key, what it types in upper case, and whether that is an
 * accent that waits. Returns 0 if there is none. */
int bw32_key_info(const struct bw32_client *, int by_scan, uint32_t number, uint32_t info[4]);
/* The virtual key, plus 0x100 for Shift and 0x600 for AltGr. -1 if there is none. */
int bw32_key_for(const struct bw32_client *, uint32_t character);

#endif
