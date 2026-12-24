/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* What classes remember besides their properties. */
#pragma once
#include "../knight/knight.h"

typedef struct KgWindow KgWindow;
typedef struct KgMuxer KgMuxer;

typedef struct {
    int for_size, min, nat, min_base, nat_base;
} KgSize;

#define GTK_WIDGET_FIELDS \
    KnNode node; char **applied; \
    GtkWidget *first, *last, *prev, *next, *focus_child; \
    GPtrArray *controllers, *surfaces; \
    GHashTable *groups, *disabled_actions, *template_children; \
    GtkStateFlags states; \
    GtkTextDirection direction; \
    unsigned realized : 1, mapped : 1, unshown : 1, stale : 1, stale_child : 1, dying : 1; \
    unsigned redraw : 1, drawn : 1, expand_known : 1, hexpands : 1, vexpands : 1, styled : 1; \
    int x, y, width, height, baseline; \
    int given_w, given_h, given_base; \
    double given_x, given_y; \
    KgSize sizes[2][4]; \
    unsigned char n_sizes[2]; \
    KnStyle css; \
    GList *mnemonics, *ticks; \
    GtkStyleContext *context; \
    PangoContext *pango; \
    GtkATContext *at; \
    KgWindow *window; \
    char *id;
#define GDK_SURFACE_FIELDS KgWindow *window; GdkSurface *above; gboolean gone;
#define GTK_LAYOUT_MANAGER_FIELDS GtkWidget *widget; GHashTable *children;
#define GTK_EVENT_CONTROLLER_FIELDS GdkEvent *event;
#define GTK_CALLBACK_ACTION_FIELDS GtkShortcutFunc f; gpointer data; GDestroyNotify free;
#define GTK_GESTURE_FIELDS \
    gboolean on, ending; GtkEventSequenceState state; double x, y, start_x, start_y; \
    int pressed; guint32 time; GList *group; GdkEvent *last;
#define GTK_GESTURE_CLICK_FIELDS int presses; guint32 last_time; double last_x, last_y; int last_button;
#define GTK_GESTURE_LONG_PRESS_FIELDS guint timer;
#define GTK_EVENT_CONTROLLER_KEY_FIELDS GtkIMContext *im;
#define GTK_SHORTCUT_CONTROLLER_FIELDS GListModel *list;
#define GTK_GESTURE_SWIPE_FIELDS double old_x, old_y, vx, vy; guint32 old_time;
#define GTK_EVENT_CONTROLLER_SCROLL_FIELDS double left_x, left_y;
#define GTK_APPLICATION_FIELDS GList *windows; GHashTable *accels; guint next_id; GtkBuilder *menu_builder; gulong muxed;
#define GTK_APPLICATION_WINDOW_FIELDS GSimpleActionGroup *actions; guint number; GtkShortcutsWindow *help; GtkWidget *menubar;
#define GTK_WINDOW_FIELDS \
    int min_w, min_h, max_w, max_h, wait_state; gboolean shown, sized, keys, own_bar, gone; \
    GtkWindowGroup *group; guint idle; GtkWidget *before; GList *children;
#define GTK_WINDOW_GROUP_FIELDS GList *windows;
#define GTK_POPOVER_FIELDS \
    GtkWidget *contents; int dx, dy; gboolean opening; int popup_w, popup_h; KnPlace place; GtkWidget *old_focus;
#define GTK_LABEL_FIELDS \
    char *shown; GArray *spans; gunichar mnemonic; int sel_from, sel_to; PangoLayout *pango_layout; \
    GArray *links; gboolean pressed; PangoAttrList *markup_attrs;
#define GTK_TEXT_FIELDS gboolean inserting; double grab_x; gboolean width_known; char *shown_text; int sel_a, sel_b; gboolean dragging;
#define GTK_ENTRY_FIELDS GtkWidget *inner; GtkWidget *icons[2]; gboolean activatable[2]; guint pulse;
#define GTK_ENTRY_BUFFER_FIELDS GString *string;
#define GTK_BUILDER_FIELDS \
    GHashTable *objects; GSList *order; char *domain; GObject *template_object; GType template_type; void *later;
#define GTK_BUILDER_C_SCOPE_FIELDS GHashTable *symbols;
#define GTK_CUSTOM_LAYOUT_FIELDS GtkCustomRequestModeFunc mode; GtkCustomMeasureFunc measure; GtkCustomAllocateFunc allocate;
#define GTK_CENTER_LAYOUT_FIELDS GtkWidget *start, *center, *end; GtkOrientation orientation; GtkBaselinePosition base;
#define GTK_FIXED_LAYOUT_CHILD_FIELDS double x, y;
#define GTK_STACK_FIELDS GPtrArray *list; GtkWidget *old; gint64 since; guint tick;
#define GTK_REVEALER_FIELDS double at, from, to; gint64 since; guint tick;
#define GTK_VIEWPORT_FIELDS gulong ids[2];
#define GTK_SCROLLED_WINDOW_FIELDS GtkWidget *bars[2]; gboolean shown[2]; GtkWidget *view; gulong ids[2]; double vx, vy; guint tick; gint64 last;
#define GTK_PANED_FIELDS GtkWidget *handle; int start; int space;
#define GTK_ACTION_BAR_FIELDS GtkWidget *box, *start, *end, *revealer;
#define GTK_WINDOW_CONTROLS_FIELDS GtkWidget *root;
#define GTK_HEADER_BAR_FIELDS GtkWidget *handle, *center, *start, *end, *label, *controls[2];
#define GTK_SNAPSHOT_FIELDS GArray *states; int split;
#define GDK_TEXTURE_FIELDS cairo_surface_t *surface;
#define GTK_ICON_THEME_FIELDS GPtrArray *paths, *resources, *chain; GHashTable *found;
#define GTK_ICON_PAINTABLE_FIELDS char *resource; int size; cairo_surface_t *surface; gboolean tried;
#define GTK_PICTURE_FIELDS gulong ids[2];
#define GTK_IMAGE_FIELDS GdkPaintable *shown; gulong ids[2];
#define GTK_CSS_PROVIDER_FIELDS char *text;
#define GTK_STYLE_CONTEXT_FIELDS GtkWidget *widget;
#define GTK_BUTTON_FIELDS GtkGesture *click; gboolean own_child;
#define GTK_TOGGLE_BUTTON_FIELDS GtkToggleButton *before, *after;
#define GTK_CHECK_BUTTON_FIELDS GtkCheckButton *before, *after; GtkWidget *mark, *text;
#define GTK_SWITCH_FIELDS GtkWidget *slider; double at;
#define GTK_SPINNER_FIELDS guint tick; double at;
#define GTK_RANGE_FIELDS \
    GtkWidget *trough, *slider, *fill, *highlight; gboolean flippable, fixed_size, scale, dragging; \
    double grab; gulong ids[2]; double scroll;
#define GTK_SCALE_FIELDS \
    GtkWidget *value; GtkScaleFormatValueFunc format; gpointer data; GDestroyNotify free; GPtrArray *marks;
#define GTK_SCROLLBAR_FIELDS GtkWidget *range;
#define GTK_PROGRESS_BAR_FIELDS GtkWidget *trough, *bar, *shown; gboolean pulsing; double at; int way;
#define GTK_LEVEL_BAR_FIELDS GtkWidget *trough; GPtrArray *blocks; GHashTable *offsets;
#define GDK_CONTENT_PROVIDER_FIELDS GValue value; GBytes *bytes; char *type; GPtrArray *all;
#define GDK_CLIPBOARD_FIELDS gulong watch;
#define GDK_CONTENT_SERIALIZER_FIELDS \
    const char *type; GType gtype; GValue value; GOutputStream *stream; int priority; GCancellable *cancel; \
    gpointer data, task_data; GDestroyNotify free; GTask *task;
#define GDK_CONTENT_DESERIALIZER_FIELDS \
    const char *type; GType gtype; GValue value; GInputStream *stream; int priority; GCancellable *cancel; \
    gpointer data, task_data; GDestroyNotify free; GTask *task;
