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
#define GTK_APPLICATION_FIELDS GList *windows; GHashTable *accels; GHashTable *menus; guint next_id; GtkBuilder *menu_builder;
#define GTK_APPLICATION_WINDOW_FIELDS GSimpleActionGroup *actions; guint number; GtkShortcutsWindow *help; GtkWidget *menubar;
#define GTK_WINDOW_FIELDS \
    int width, height, min_w, min_h; gboolean shown, sized, active; \
    GtkWindowGroup *group; GtkWidget *frame; GtkWidget *last_focus;
#define GTK_WINDOW_GROUP_FIELDS GList *windows;
#define GTK_POPOVER_FIELDS \
    GtkWidget *contents; int dx, dy; gboolean pointing, up; int popup_w, popup_h; GtkWidget *old_focus;
#define GTK_LABEL_FIELDS \
    char *shown; GArray *spans; gunichar mnemonic; int sel_from, sel_to; PangoLayout *pango_layout; \
    GArray *links; gboolean pressed; PangoAttrList *markup_attrs;
#define GTK_TEXT_FIELDS gboolean inserting; double grab_x; gboolean width_known; char *shown_text; int sel_a, sel_b; gboolean dragging;
#define GTK_ENTRY_FIELDS GtkWidget *inner; GtkWidget *icons[2]; gboolean activatable[2]; guint pulse;
#define GTK_ENTRY_BUFFER_FIELDS GString *string;
#define GTK_CSS_PROVIDER_FIELDS char *css; gboolean loaded;
#define GTK_STYLE_CONTEXT_FIELDS GtkWidget *widget; GtkStateFlags states; GSList *saved;
#define GTK_BUILDER_FIELDS \
    GHashTable *objects; GSList *order; char *domain; GObject *template_object; GType template_type; void *later;
#define GTK_BUILDER_C_SCOPE_FIELDS GHashTable *symbols;
