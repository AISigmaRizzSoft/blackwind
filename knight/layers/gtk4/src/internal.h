/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* What the hand-written files share. */
#pragma once
#include "common.h"

/* What a class says about its widgets. GtkWidgetClass has a pointer to it. */
struct _GtkWidgetClassPrivate {
    GType type;
    char *css_name;
    GType layout;
    guint activate_signal;
    GtkAccessibleRole role;
    GBytes *template;
    char *template_file;
    GtkBuilderScope *scope;
    GList *children;  /* KgTemplateChild */
    GList *shortcuts; /* GtkShortcut */
    GHashTable *actions; /* name to KgClassAction */
};
typedef struct {
    char *name;
    gssize offset;
    gboolean internal;
    GType type;
} KgTemplateChild;
typedef struct {
    char *name;
    GVariantType *parameter;
    GtkWidgetActionActivateFunc activate;
    GParamSpec *property;
} KgClassAction;
GtkWidgetClassPrivate *kg_class(GtkWidgetClass *);
#define KG_CLASS_OF(w) kg_class(GTK_WIDGET_GET_CLASS(w))
#define W(w) GTK_WIDGET_P(w)

/* A window or popover, which has a picture of its own. */
struct KgWindow {
    int number; /* in libknight, or 0 if it isn't shown */
    GtkWidget *widget;
    GdkSurface *surface;
    int width, height, state;
    gboolean configured, wants, waiting, restyle, popup;
    guint idle;
    void (*layout)(GtkWidget *);
    void (*event)(GtkWidget *, const KnEvent *);
};

/* widget.c */
KnNode kg_node(GtkWidget *);
GtkWidget *kg_widget_of(KnNode);
const KnStyle *kg_css(GtkWidget *);
float kg_side(const KnStyle *, int side); /* top, right, bottom or left: border and padding */
KgWindow *kg_window_of(GtkWidget *);
void kg_sync(GtkWidget *); /* bring sizes and places up to date */
void kg_restyle(GtkWidget *root);
void kg_draw_below(GtkWidget *);
int kg_measure(GtkWidget *, GtkOrientation, int for_size, gboolean natural);
void kg_state(GtkWidget *, GtkStateFlags, gboolean on);
void kg_set_child(GtkWidget *self, GtkWidget **slot, GtkWidget *child);
void kg_unparent_all(GtkWidget *);
void kg_run_ticks(GtkWidget *root);
gboolean kg_focus_children(GtkWidget *, GtkDirectionType);
void kg_bin_measure(GtkWidget *, GtkOrientation, int, int *, int *, int *, int *);
void kg_bin_allocate(GtkWidget *, int, int, int);
void kg_put_at(GtkWidget *child, int x, int y, int w, int h);

/* layout.c */
void kg_orientation_class(GtkWidget *);

/* display.c */
gboolean kg_open(void);
gboolean kg_started(void);
gboolean kg_is_open(void);
GdkDisplay *kg_display(void);
GdkSeat *kg_seat(void);
GdkDevice *kg_pointer(void);
GdkDevice *kg_keyboard(void);
KgWindow *kg_window_new(GtkWidget *, gboolean popup);
void kg_window_free(KgWindow *);
void kg_window_wants(KgWindow *); /* a new picture, soon */
void kg_window_shown(KgWindow *, int number);
void kg_window_hidden(KgWindow *);
GdkFrameClock *kg_clock(void);
void kg_set_cursor(GtkWidget *);
gint64 kg_now(void);

/* window.c */
gboolean kg_window_key(GtkWidget *root, GdkEvent *, gboolean before); /* accelerators, and what nobody wanted */
int kg_window_edge(KgWindow *, double x, double y); /* sides to resize it by, as for kn_start_resize */
gboolean kg_window_blocked(KgWindow *); /* there is a dialog in front of it */
gboolean kg_run_wider_shortcuts(GtkWidget *root, GdkEvent *);
void kg_window_controls(GtkWindow *); /* what they show may be something else */
void kg_children_expand(GtkWidget *w, gboolean *h, gboolean *v); /* for compute_expand */
GtkWidget *kg_plain(const char *css_name); /* a widget that holds others in a layout */
void kg_tree(GtkWidget *w);
GtkLayoutManager *kg_layout_manager(GtkWidget *w);

void kg_class_if(GtkWidget *, const char *name, gboolean on);

/* bars.c */
/* Something that others are placed in by hand. */
typedef void (*KgPlace)(GtkWidget *, int width, int height, int baseline);
typedef void (*KgMeasure)(GtkWidget *, GtkOrientation, int for_size, int *min, int *nat, int *min_base, int *nat_base);
GtkWidget *kg_place(const char *css_name, KgMeasure, KgPlace, gpointer data);
gpointer kg_place_data(GtkWidget *);

/* events.c */
GdkEvent *kg_event_new(GdkEventType, KgWindow *, const KnEvent *);
void kg_event_place(GdkEvent *, double x, double y);
void kg_event_crossing(GdkEvent *, GdkCrossingMode, GdkNotifyType);
void kg_route(KgWindow *, const KnEvent *); /* pointer and keyboard */
gboolean kg_controller_handle(GtkEventController *, GdkEvent *, double x, double y);
void kg_controller_set_widget(GtkEventController *, GtkWidget *);
void kg_forget(GtkWidget *); /* it isn't shown any more */
void kg_focus_moved(GtkWidget *old, GtkWidget *now);
void kg_scroll_to_focus(GtkWidget *);
void kg_list_reach(GtkWidget *view, GtkWidget *);
void kg_scroll_property(GtkWidget *, GtkAdjustment *, gulong *, GCallback);
void kg_set_scrolling(GtkAdjustment *, double size, double page);
void kg_window_keys(KgWindow *, gboolean here);
void kg_pointer_check(void); /* what is under it may be something else now */
KgWindow *kg_pointer_window(double *x, double *y);
gboolean kg_run_shortcuts(GtkWidget *, GListModel *, GdkEvent *);
gboolean kg_run_class_shortcuts(GtkWidget *, GdkEvent *);
GType kg_fundamental(const char *name, GTypeInfo *, gpointer (*ref)(gpointer), void (*unref)(gpointer), GTypeFlags);
const char *kg_event_text(GdkEvent *);
int kg_event_key(GdkEvent *);
gboolean kg_mnemonic(GtkWidget *root, unsigned keyval);

/* actions.c */
GActionGroup *kg_find_action(GtkWidget *, const char *name, const char **rest, GtkWidget **owner);
gboolean kg_action_state(GtkWidget *, const char *name, gboolean *enabled, const GVariantType **type, GVariant **state);
void kg_watch_action(GtkWidget *); /* it implements GtkActionable: follow the action it has */
void kg_actionable_activate(GtkWidget *);
void kg_actions_changed(GtkWidget *);

/* style.c */
void kg_css_changed(void);
void kg_css_settle(void);

/* snapshot.c */
KnPicture kg_picture(GskRenderNode *, int width, int height);
void kg_node_draw(GskRenderNode *, cairo_t *);

/* label.c */
void kg_parse_markup(const char *markup, char **text, GArray **links, PangoAttrList **attrs, GError **);
char *kg_strip_mnemonic(const char *text, gunichar *key, int *at);
GArray *kg_spans_of(PangoAttrList *, float font_size);


/* buttons.c */
GtkWidget *kg_check_mark(gboolean radio);

/* icons.c */
GdkPaintable *kg_icon(GtkWidget *, const char *name, int size);
GdkPaintable *kg_gicon(GtkWidget *, GIcon *, int size);
void kg_draw_paintable(GtkWidget *, GdkPaintable *, GtkSnapshot *, double x, double y, double width, double height);

/* A type of our own, without properties. */
GType kg_subtype(GType parent, const char *name, GClassInitFunc);
#define KG_CONST(s) ((char *) (s))
/* clipboard.c and drag.c */
typedef GInputStream *(*KgOpen)(gpointer, const char *format);
void kg_read(GTask *, GdkContentFormats *, const char **names, KgOpen);
void kg_read_value(GTask *, GdkContentFormats *, GdkContentProvider *own, GType, int priority, KgOpen);
void kg_send(GdkContentProvider *, const char *format, int fd);
GInputStream *kg_pipe(GdkContentProvider *, const char *format);
GdkContentFormats *kg_formats(int (*get)(char *, int));
void kg_clipboard_event(const KnEvent *);
void kg_drag_event(KgWindow *, const KnEvent *);
void kg_drag_forget(GtkWidget *);
void kg_drag_from(GtkDragSource *, double x, double y);
void kg_let_go(void); /* the pointer is somebody else's until the buttons are up */
GPtrArray *kg_way_up(GtkWidget *);
/* Dialogs that give one thing back later */
typedef void (*KgTake)(GtkWidget *dialog, GTask *);
void kg_ask(gpointer source, GtkWidget *dialog, GtkWindow *parent, gboolean modal, GCancellable *, GAsyncReadyCallback,
            gpointer data, KgTake);
/* Texts that GTK's own translations have */
#define _(s) g_dgettext("gtk40", s)

GtkPositionType kg_grid_next(GtkGrid *);
/* Offer emoji there, or below it all; `insert` gets the widget and the text. */
void kg_choose_emoji(GtkWidget *, const GdkRectangle *at, GCallback insert);
