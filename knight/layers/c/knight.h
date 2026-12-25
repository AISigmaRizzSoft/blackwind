/* SPDX-License-Identifier: MIT */
/* libknight for toolkits that stand in for others: widgets, styles, text and
 * windows. The toolkit decides where things go and what input means.
 *
 * Everything belongs to the thread that called kn_open. Text is UTF-8, positions
 * in it are bytes, and lengths are in pixels. Strings are copied. */
#pragma once
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif

/* Goes up when something here changes that is not only an addition. */
#define KN_VERSION 1

/* Connect to the desktop. 0 if that worked. */
int kn_open(int version, const char *app);

typedef struct {
    int x, y, width, height;
    int real_width, real_height; /* in millimetres, or 0 */
    int rate;                    /* in thousandths of a hertz, or 0 */
    int scale;
    char name[32];
} KnScreen;
/* How many there are. The first of them are described. */
int kn_screens(KnScreen *, int most);

/* ---- Widgets ---- */

typedef uint64_t KnNode; /* 0 is none */
enum { KN_BOX, KN_TEXT, KN_ENTRY };
enum { KN_HOVER = 1, KN_ACTIVE = 2, KN_FOCUS = 4, KN_FOCUS_VISIBLE = 8, KN_FOCUS_WITHIN = 16, KN_DISABLED = 32,
       KN_CHECKED = 64, KN_BACKDROP = 128, KN_INDETERMINATE = 256, KN_DROP = 512 };

KnNode kn_node(int kind, const char *name); /* not in anything yet */
void kn_free(KnNode); /* and all that is in it */
void kn_insert(KnNode parent, KnNode child, int at); /* -1 for the end */
void kn_detach(KnNode);
void kn_set_name(KnNode, const char *name);
void kn_set_id(KnNode, const char *id);
void kn_set_class(KnNode, const char *name, int on);
void kn_set_states(KnNode, unsigned states);
void kn_set_visible(KnNode, int on);
void kn_set_opacity(KnNode, double opacity);
void kn_set_clip(KnNode, int on); /* cut off what is outside */
/* The box inside of the margin, from the corner of what it is in. */
void kn_put(KnNode, double x, double y, double w, double h);
/* The innermost one at a point, or 0. If skip says yes, it and all in it don't count.
 * It must not call anything here. */
KnNode kn_at(KnNode top, double x, double y, int (*skip)(KnNode, void *), void *data);

/* ---- Styles ---- */

typedef struct {
    float margin[4], border[4], padding[4]; /* top, right, bottom, left */
    float min_width, min_height;
    float gap[2];    /* between the widgets in it, across and down */
    float icon_size; /* 0 if nobody said */
    int icon_style;  /* 0 what is asked for, 1 always symbolic, 2 never */
    float font_size;
    float line_height; /* times the font size, or 0 for what the font asks for */
    float opacity;
    uint32_t color, background; /* 0xAARRGGBB, not premultiplied */
    int weight, italic;
    char font[64]; /* the first family that is wanted */
} KnStyle;
void kn_style(KnNode, KnStyle *);
/* Style sheets of the toolkit and app, on top of the usual look. The theme comes
 * after it. Any rule of a higher level wins over all of the lower ones, and each level
 * has one style sheet. For each problem, say is called with the line and what it is. */
void kn_set_css(int level, const char *css, void (*say)(int line, const char *problem, void *), void *data);
int kn_color(const char *name, uint32_t *color); /* from @define-color; 0 if there is none */
int kn_is_dark(void);

/* ---- Pictures ---- */

typedef struct {
    int x, y, width, height; /* from the corner of the widget */
    const uint32_t *pixels;  /* 0xAARRGGBB, premultiplied, width * height of them */
} KnPicture;
/* What to draw below and above the widgets in one. Pixels are copied. */
void kn_set_pictures(KnNode, const KnPicture *below, int n_below, const KnPicture *above, int n_above);

/* Find the pictures that style sheets name. It may not use this library, and pixels are copied. */
typedef int (*KnFind)(const char *url, KnPicture *, void *data);
void kn_set_picture_source(KnFind, void *data);
/* A widget with all that is in it, at a scale. Pixels are there until the next call. */
void kn_paint(KnNode, double scale, KnPicture *);
/* Don't draw it with the rest, as something else has a picture of it. */
void kn_set_elsewhere(KnNode, int on);

/* ---- Text ---- */

enum { KN_CUT_NOTHING, KN_CUT_START, KN_CUT_MIDDLE, KN_CUT_END };
typedef struct {
    int wrap;
    int anywhere; /* also in the middle of words, if one is too long */
    int cut;
    int most;     /* lines, or 0 for any number */
    float x, y;   /* where it goes in the space that is left, from 0 to 1 */
    float justify; /* where a line goes next to a longer one, from 0 to 1 */
} KnLines;
enum { KN_LINE_NONE, KN_LINE_SINGLE, KN_LINE_DOUBLE, KN_LINE_LOW, KN_LINE_WAVE };
typedef struct {
    int start, end;
    int weight, italic; /* -1 for like the rest */
    int underline, strike, overline; /* the first is one of KN_LINE_… */
    float scale;    /* 0 for like the rest */
    float rise, spacing; /* how much higher, and room between letters, compared to the font size */
    float high;     /* how high its lines are compared to usual, or 0 */
    uint32_t underline_color; /* 0 for like the letters */
    uint32_t color; /* 0 for like the rest */
    uint32_t background; /* 0 for none */
    const char *family;  /* names with "," between them, or NULL */
} KnSpan;
void kn_set_text(KnNode, const char *text);
void kn_set_lines(KnNode, const KnLines *);
void kn_set_spans(KnNode, const KnSpan *, int count);
void kn_text_widths(KnNode, float *longest_word, float *all);
void kn_text_size(KnNode, float width, float *w, float *h, float *baseline); /* any width if negative */
float kn_width_of(KnNode, const char *text);
void kn_line(KnNode, float *height, float *baseline);
int kn_text_at(KnNode, double x, double y); /* from the corner of the content */

/* ---- Entries ---- */

enum { KN_KEY_OTHER, KN_KEY_TAB, KN_KEY_ENTER, KN_KEY_ESCAPE, KN_KEY_SPACE, KN_KEY_BACKSPACE, KN_KEY_DELETE,
       KN_KEY_LEFT, KN_KEY_RIGHT, KN_KEY_UP, KN_KEY_DOWN, KN_KEY_HOME, KN_KEY_END, KN_KEY_PAGE_UP, KN_KEY_PAGE_DOWN,
       KN_KEY_LETTER = 0x100 /* plus the letter */ };
enum { KN_SHIFT = 1, KN_LOCK = 2, KN_CTRL = 4, KN_ALT = 8, KN_SUPER = 64 };
/* What an entry wants after a key or text. */
enum { KN_CHANGED = 1, KN_SUBMITTED = 2, KN_COPY = 4, KN_PASTE = 8 };

void kn_focus_entry(KnNode); /* or 0. Only this one shows a cursor. */
int kn_entry_key(KnNode, int key, unsigned modifiers); /* -1 if it means nothing there */
int kn_entry_type(KnNode, const char *text);
const char *kn_text(KnNode); /* until the next call */
const char *kn_copied(void); /* what KN_COPY is about */
int kn_entry_at(KnNode, double x); /* across the window */
void kn_select(KnNode, int from, int to);
void kn_selection(KnNode, int *from, int *to);
void kn_set_placeholder(KnNode, const char *text);
void kn_set_hidden(KnNode, const char *with); /* one character, or NULL */
float kn_entry_width(KnNode);
void kn_caret(KnNode, float at[4]); /* x, y, width and height in the window */

/* ---- Windows ---- */

enum { KN_MAXIMIZED = 1, KN_FULLSCREEN = 2, KN_RESIZING = 4, KN_ACTIVATED = 8 };
enum { KN_TOP = 1, KN_BOTTOM = 2, KN_LEFT = 4, KN_RIGHT = 8 };
typedef struct {
    int x, y, width, height; /* what it belongs to, in the parent */
    int anchor, gravity;     /* sides of that, and where to go from there */
    int dx, dy;
    int flip_x, flip_y;      /* if there is too little room */
    int grab;                /* closes when the user presses elsewhere */
} KnPlace;

/* A window appears with the first kn_draw, which has to wait for KN_CONFIGURE. */
int kn_window(const char *title);
int kn_popup(int parent, const KnPlace *, int width, int height); /* 0 if it can't */
/* Another place and size, which KN_PLACED confirms. If 0, close it and open another. */
int kn_popup_move(int popup, const KnPlace *, int width, int height);
void kn_close(int window);
void kn_set_title(int window, const char *title);
void kn_set_parent(int window, int parent); /* or 0 */
void kn_set_limits(int window, int min_width, int min_height, int max_width, int max_height); /* 0 for none */
/* KN_MAXIMIZED or KN_FULLSCREEN */
void kn_set_state(int window, int state, int on);
void kn_minimize(int window);
/* While the button is down. The desktop does the rest. */
void kn_start_move(int window);
void kn_start_resize(int window, int sides);
/* Show this tree. 1 if it did, 0 if it has to wait for KN_CONFIGURE or KN_FRAME. */
int kn_draw(int window, KnNode top, int width, int height);
/* KN_FRAME will come at the right time for the next picture. */
void kn_want_frame(int window);
/* CSS names, such as "default", "text", "pointer" and "none". */
void kn_set_cursor(const char *name);

enum {
    KN_POINTER = 1, /* moved, or came in */
    KN_POINTER_LEFT,
    KN_BUTTON,      /* button: 1 left, 2 middle, 3 right, 8 back, 9 forward */
    KN_SCROLL,      /* x and y: notches of the wheel if precise is 0, pixels otherwise */
    KN_KEY,         /* code, symbol as in X11, key as above, and what it types. Again and again if held */
    KN_KEYS,        /* came to the window, or left if down is 0 */
    KN_CONFIGURE,   /* width and height, or 0 to choose; state */
    KN_PLACED,      /* a popup: x, y, width and height */
    KN_CLOSED,      /* the user wants it closed, or a popup should go away */
    KN_FRAME,
    KN_CLIPBOARD,   /* there is something else to paste */
    KN_SEND,        /* write what was copied to fd, in the format in text, and close it; or what is dragged, if down */
    KN_LOST,        /* someone else copied something */
    KN_GONE,        /* the desktop is gone */
    KN_OVER,        /* something is dragged over the window, to x and y; it just came in if down */
    KN_OVER_LEFT,
    KN_DROPPED,     /* it was let go there */
    KN_DRAGGED,     /* what we drag would do this where it is now: state has an action or 0 */
    KN_DRAG_DROPPED,/* and there it was let go */
    KN_DRAG_DONE,   /* somebody took it if state isn't 0 */
};
typedef struct {
    int kind, window;
    double x, y;
    uint32_t time; /* in milliseconds */
    unsigned modifiers;
    int button, down, precise;
    int code, symbol, key;
    int width, height, state;
    int fd;
    char text[128];
} KnEvent;

/* For an event loop: wait until this can be read, or for so many milliseconds if
 * it isn't -1, and then call kn_next until it returns 0. kn_flush before waiting. */
int kn_fd(void);
int kn_timeout(void);
int kn_next(KnEvent *);
void kn_flush(void);

/* ---- Clipboard ---- */

void kn_copy(const char *const *formats, int count); /* none to clear it */
int kn_formats(char *buffer, int size); /* a line for each, with what others have copied; returns the length */
int kn_paste(const char *format); /* a file descriptor to read from without waiting, or -1 */

/* ---- Dragging ---- */

enum { KN_DRAG_COPY = 1, KN_DRAG_MOVE = 2, KN_DRAG_ASK = 4 };
/* A window for a picture that moves with the pointer, which is at x and y in it.
 * kn_draw into it at any time after kn_drag, and kn_close it. */
int kn_drag_icon(int x, int y);
void kn_set_hotspot(int icon, int x, int y);
/* While a button is down in this window. After this only KN_DRAG... come until it was let go. */
int kn_drag(int window, int icon, const char *const *formats, int count, int actions);
/* What is dragged over one of our windows, or was dropped there: like kn_formats and kn_paste */
int kn_drag_formats(char *buffer, int size);
int kn_drag_read(const char *format);
/* Answer each KN_OVER: a format that is wanted, or NULL, and what could be done */
void kn_drag_answer(const char *format, int actions, int best);
/* After KN_DROPPED, once everything has been read */
void kn_drag_finish(int taken);

#ifdef __cplusplus
}
#endif
