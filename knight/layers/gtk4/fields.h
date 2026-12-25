/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* What classes remember besides their properties. */
#pragma once
#include "../c/knight.h"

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
    GskTransform *bend; unsigned bends : 1, pictured : 1, shown_by : 2, copied : 1, painting : 1; \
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
    int min_w, min_h, max_w, max_h, wait_state; gboolean shown, sized, keys, own_bar, gone, fresh; \
    GtkWindowGroup *group; guint idle; GtkWidget *before; GList *children;
#define GTK_WINDOW_GROUP_FIELDS GList *windows;
#define GTK_POPOVER_FIELDS \
    GtkWidget *contents; int dx, dy; gboolean opening; int popup_w, popup_h; KnPlace place; GtkWidget *old_focus;
#define GTK_LABEL_FIELDS \
    char *shown; GArray *spans; gunichar mnemonic; int sel_from, sel_to; PangoLayout *pango_layout; \
    GArray *links; gboolean dragging, dragged, quiet; PangoAttrList *markup_attrs; int link, menu_link; GtkWidget *menu;
#define GTK_TEXT_FIELDS gboolean typing, quiet, dragging, focused; int sel_a, sel_b, grab; gulong ids[4]; GPtrArray *undo; guint undone; GtkWidget *menu;
#define GTK_ENTRY_FIELDS GtkEntryCompletion *completes; GtkWidget *inner, *icons[2], *progress; guint pulse;
#define GTK_ENTRY_BUFFER_FIELDS GString *string;
#define GTK_BUILDER_FIELDS \
    GHashTable *objects; GSList *order, *delayed, *finals; const char *const *only; const char *file; \
    GType template_type; int depth;
#define GTK_BUILDER_CSCOPE_FIELDS GHashTable *symbols;
#define GTK_CUSTOM_LAYOUT_FIELDS GtkCustomRequestModeFunc mode; GtkCustomMeasureFunc measure; GtkCustomAllocateFunc allocate;
#define GTK_CENTER_LAYOUT_FIELDS GtkWidget *start, *center, *end; GtkOrientation orientation; GtkBaselinePosition base;
#define GTK_FIXED_LAYOUT_CHILD_FIELDS double x, y;
#define GTK_STACK_FIELDS GPtrArray *list; GListModel *model; GtkWidget *shown, *old; gint64 since; guint tick; int dx, dy, last_w, last_h; gboolean fade; double at;
#define GTK_REVEALER_FIELDS double at, from, to; gint64 since; guint tick;
#define GTK_VIEWPORT_FIELDS gulong ids[2];
#define GTK_SCROLLED_WINDOW_FIELDS GtkWidget *bars[2]; gboolean shown[2], busy, own_view, placed; double last[2], seen; gint64 in_use; guint wait, tick;
#define GTK_CONSTRAINT_FIELDS GtkConstraintLayout *layout;
#define GTK_CONSTRAINT_GUIDE_FIELDS GtkConstraintLayout *layout;
#define GTK_CONSTRAINT_LAYOUT_FIELDS GListStore *constraints, *guides;
#define GTK_ASSISTANT_FIELDS GListStore *list; GtkWidget *bar, *side, *stack, *area, *first, *buttons[6]; GtkAssistantPage *now; \
    GSList *seen; gboolean done; GtkAssistantPageFunc next; gpointer data; GDestroyNotify gone;
#define GTK_ASSISTANT_PAGE_FIELDS GtkAssistant *in; GtkWidget *label;
#define GDK_GL_CONTEXT_FIELDS void *context; GdkDisplay *screen; GdkSurface *of; int major, minor, has_major, has_minor; \
    gboolean debug, forward, legacy;
#define GDK_GL_TEXTURE_FIELDS GDestroyNotify gone; gpointer data;
#define GSK_GL_SHADER_FIELDS GPtrArray *all; int textures, size; guint program; GError *wrong;
#define GTK_GL_AREA_FIELDS GError *error; int major, minor, wide, high; guint frame, texture, depth; \
    gboolean resized, wanted; GdkTexture *shown;
#define GTK_PANED_FIELDS GtkWidget *handle; double grab; gboolean dragging; int space, last;
#define GTK_ACTION_BAR_FIELDS GtkWidget *box, *start, *end, *revealer;
#define GTK_WINDOW_CONTROLS_FIELDS GtkWidget *root;
#define GTK_HEADER_BAR_FIELDS GtkWidget *handle, *center, *start, *end, *label, *controls[2];
#define GTK_SNAPSHOT_FIELDS GArray *states; int split; gboolean live;
#define GDK_TEXTURE_FIELDS cairo_surface_t *surface;
#define GTK_ICON_THEME_FIELDS GPtrArray *paths, *resources, *chain; GHashTable *found;
#define GTK_ICON_PAINTABLE_FIELDS cairo_surface_t *many; GdkRGBA colors[4]; gboolean plain; char *resource; int size; cairo_surface_t *surface; gboolean tried;
#define GTK_PICTURE_FIELDS gulong ids[2];
#define GTK_IMAGE_FIELDS int style; GdkPaintable *shown; gulong ids[2];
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
    GtkWidget *value; GtkScaleFormatValueFunc format; gpointer data; GDestroyNotify free; GPtrArray *marks; GtkWidget *holders[2];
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
#define GTK_STACK_PAGE_FIELDS GtkStack *stack;
#define GTK_STACK_SWITCHER_FIELDS GtkSelectionModel *pages; GPtrArray *buttons; gulong ids[2]; gboolean busy;
#define GTK_STACK_SIDEBAR_FIELDS GtkWidget *list; GtkSelectionModel *pages; gulong ids[2]; gboolean busy;
#define GTK_NOTEBOOK_FIELDS int scrolled; GPtrArray *list; GtkWidget *header, *tabs, *stack, *actions[2]; gboolean busy;
#define GTK_NOTEBOOK_PAGE_FIELDS GtkNotebook *book; GtkWidget *box; gulong gone;
#define GTK_EXPANDER_FIELDS GtkWidget *box, *title, *arrow;
#define GTK_SEARCH_BAR_FIELDS GtkWidget *revealer, *box, *center, *close; GtkEditable *entry; GtkEventController *keys;
#define GTK_PASSWORD_ENTRY_FIELDS GtkWidget *inner, *caps, *peek; GtkEventController *keys;
#define GTK_SEARCH_ENTRY_FIELDS GtkWidget *inner, *icon, *clear, *capture; guint later; GtkEventController *keys;
#define GTK_LOCK_BUTTON_FIELDS GtkWidget *image, *stack, *texts[2]; GPermission *watched; gulong id; GCancellable *asking; gboolean opening;
#define GTK_SPIN_BUTTON_FIELDS int chars; GtkWidget *inner, *up, *down; guint repeat; GtkWidget *held; gulong ids[2]; gboolean showing; double by;
#define GTK_EDITABLE_LABEL_FIELDS GtkWidget *stack, *label, *inner;
#define GTK_MENU_BUTTON_FIELDS GtkWidget *button, *box, *image, *text, *arrow; GtkMenuButtonCreatePopupFunc make; gpointer make_data; GDestroyNotify make_free; gulong closed; gboolean busy;
#define GTK_POPOVER_MENU_FIELDS GtkWidget *stack; GPtrArray *models; GHashTable *customs; guint later, pages; gboolean old;
#define GTK_POPOVER_MENU_BAR_FIELDS GPtrArray *items; GtkWidget *open;
#define GTK_DIALOG_FIELDS GtkWidget *box, *area, *actions, *action_box, *bar; GtkEventController *keys; gboolean built;
#define GTK_MESSAGE_DIALOG_FIELDS GtkWidget *box, *title, *more;
#define GTK_INFO_BAR_FIELDS GtkWidget *revealer, *box, *content, *actions, *close; int first;
#define GTK_SINGLE_SELECTION_FIELDS GListModel *watched; gboolean quiet;
#define GTK_MULTI_SELECTION_FIELDS GListModel *watched; GtkBitset *chosen;
#define GTK_NO_SELECTION_FIELDS GListModel *watched;
#define GTK_FILTER_LIST_MODEL_FIELDS GListModel *watched; GtkFilter *with; GPtrArray *items; GArray *from;
#define GTK_SORT_LIST_MODEL_FIELDS GListModel *watched; GtkSorter *with, *with_section; GPtrArray *items;
#define GTK_MAP_LIST_MODEL_FIELDS \
    GListModel *watched; GPtrArray *items; GtkMapListModelMapFunc map; gpointer data; GDestroyNotify free;
#define GTK_SLICE_LIST_MODEL_FIELDS GListModel *watched; GPtrArray *items;
#define GTK_FLATTEN_LIST_MODEL_FIELDS GListModel *watched; GPtrArray *items, *parts;
#define GTK_SELECTION_FILTER_MODEL_FIELDS GListModel *watched; GPtrArray *items;
#define GTK_TREE_LIST_MODEL_FIELDS \
    GPtrArray *items, *rows; GListModel *watched; GtkTreeListModelCreateModelFunc make; gpointer data; GDestroyNotify free;
#define GTK_TREE_LIST_ROW_FIELDS GtkTreeListModel *tree; GtkTreeListRow *up; GPtrArray *rows; GListModel *kids; gboolean asked;
#define GTK_CUSTOM_FILTER_FIELDS GtkCustomFilterFunc func; gpointer data; GDestroyNotify free;
#define GTK_STRING_FILTER_FIELDS char *ready;
#define GTK_MULTI_FILTER_FIELDS GPtrArray *items;
#define GTK_MULTI_SORTER_FIELDS GPtrArray *items;
#define GTK_CUSTOM_SORTER_FIELDS GCompareDataFunc func; gpointer data; GDestroyNotify free;
#define GTK_FILE_FILTER_FIELDS GPtrArray *rules;
#define GTK_STRING_LIST_FIELDS GPtrArray *items;
#define GTK_DIRECTORY_LIST_FIELDS GPtrArray *items; GCancellable *stop; GFileMonitor *monitor;
#define GTK_BOOKMARK_LIST_FIELDS GPtrArray *items;
#define KG_ROWS_FIELDS \
    GtkWidget *cursor, *anchor, *pressed; GListModel *watched; gpointer make, make_data; GDestroyNotify make_free; \
    gpointer filter, filter_data; GDestroyNotify filter_free; gpointer sort, sort_data; GDestroyNotify sort_free;
#define GTK_LIST_BOX_FIELDS \
    KG_ROWS_FIELDS GtkWidget *placeholder, *drop; GtkAdjustment *adjustment; \
    GtkListBoxUpdateHeaderFunc head; gpointer head_data; GDestroyNotify head_free; gboolean heading;
#define GTK_FLOW_BOX_FIELDS KG_ROWS_FIELDS
#define GTK_LIST_BOX_ROW_FIELDS GtkWidget *header;
#define GTK_LIST_ITEM_FIELDS GtkWidget *holder;
#define GTK_LIST_HEADER_FIELDS GtkWidget *holder;
#define GTK_LIST_BASE_FIELDS \
    GtkSelectionModel *watched; GtkListItemFactory *makes, *makes_head; GPtrArray *rows, *spare; GArray *sizes; \
    guint n, columns, least, most, anchor, now, from; double delta, guess; int across; gulong ids[2]; \
    gboolean one_click, busy, wants_focus; GtkListTabBehavior tab; GtkColumnView *table;
#define GTK_COLUMN_VIEW_FIELDS GListStore *all; GtkWidget *head, *list; GtkColumnViewColumn *drag; double drag_from; gulong ids[2];
#define GTK_COLUMN_VIEW_COLUMN_FIELDS GtkWidget *title_button, *title_label, *arrow; int x, w, dragged;
#define GTK_COLUMN_VIEW_SORTER_FIELDS GPtrArray *by; GArray *down;
#define GTK_DROP_DOWN_FIELDS \
    GtkWidget *button, *shown, *popup, *list, *search, *arrow, *empty, *stack; GtkListItem *item; GtkListItemFactory *own, *own_list; \
    GtkSingleSelection *chosen, *offered; GtkFilterListModel *filtered; gboolean busy;
#define GTK_TREE_EXPANDER_FIELDS GtkWidget *arrow; gulong id;
#define GDK_DRAG_FIELDS int hot_x, hot_y; GtkWidget *icon; gboolean over;
#define GDK_DROP_FIELDS GHashTable *asked; GtkEventController *at; GtkWidget *widget; double x, y; gboolean dropped, done;
#define GTK_DRAG_SOURCE_FIELDS GdkPaintable *icon; int hot_x, hot_y; GdkDrag *drag; double x, y;
#define GTK_DROP_TARGET_FIELDS GCancellable *stop; gboolean dropped;
#define GTK_DROP_TARGET_ASYNC_FIELDS gboolean rejected;
#define GTK_DRAG_ICON_FIELDS GtkWidget *focus;
#define GTK_DRAWING_AREA_FIELDS GtkDrawingAreaDrawFunc draw; gpointer data; GDestroyNotify free;
#define GTK_CALENDAR_FIELDS GtkWidget *head, *months, *title, *grid, *cells[42], *names[7], *weeks[6]; guint32 marks; int hidden_day;
#define GTK_STATUSBAR_FIELDS GtkWidget *label; GPtrArray *names; GArray *stack; guint last;
#define GTK_MEDIA_CONTROLS_FIELDS GtkWidget *play, *time, *left, *bar, *volume; gboolean busy; gulong id;
#define GTK_SCALE_BUTTON_FIELDS GtkWidget *button, *popover, *box, *scale, *more, *less;
#define GTK_VIDEO_FIELDS GtkWidget *start, *revealer, *picture, *controls;
#define GTK_SHORTCUTS_WINDOW_FIELDS GtkWidget *stack, *switcher;
#define GTK_SHORTCUTS_SECTION_FIELDS GtkWidget *flow;
#define GTK_SHORTCUTS_SHORTCUT_FIELDS GtkWidget *keys, *text, *more;
#define GTK_SHORTCUTS_GROUP_FIELDS GtkWidget *label;
#define GTK_TEXT_BUFFER_FIELDS \
    GPtrArray *lines; int good, stamp; GHashTable *marks; GtkTextMark *insert, *bound; gboolean modified; int user, irreversible; \
    GPtrArray *undo; int undone, saved, busy; gboolean grouped; guint levels, idle; GSList *clipboards; gulong ids[2];
#define GTK_TEXT_TAG_TABLE_FIELDS GPtrArray *tags; GHashTable *names;
#define GTK_TEXT_TAG_FIELDS GtkTextTagTable *table; int priority; gboolean inside;
#define GTK_TEXT_MARK_FIELDS GtkTextBuffer *buffer; struct KgLine *line; int at; gboolean visible, deleted;
#define GTK_TEXT_CHILD_ANCHOR_FIELDS GtkTextBuffer *buffer; struct KgLine *line; gboolean deleted; GList *widgets; char *instead;
#define GTK_TEXT_VIEW_FIELDS \
    int *tops; int tops_room, tops_stamp, tops_lines; gboolean dirty, quiet, dragging, focused, blink_on; int grain; \
    GtkTextMark *scroll_to; double scroll_margin, scroll_x, scroll_y; gboolean scroll_align; \
    gulong ids[2], from_buffer[8]; guint blink, validate; int column, x_offset, y_offset, page_w, page_h, wide; \
    GtkWidget *menu; GtkIMContext *im; GtkWidget *gutters[4]; GList *overlays; GtkTextMark *anchor, *drag_from; gint64 typed;
#define GTK_LIST_STORE_FIELDS struct KgStore *s;
#define GTK_TREE_STORE_FIELDS struct KgStore *s;
#define GTK_TREE_MODEL_SORT_FIELDS struct KgStore *s;
#define GTK_TREE_MODEL_FILTER_FIELDS struct KgStore *s;
#define GTK_CELL_RENDERER_TEXT_FIELDS int rows; gboolean marked;
#define GTK_CELL_AREA_CONTEXT_FIELDS int width, height; GArray *sizes;
#define GTK_CELL_AREA_FIELDS GPtrArray *cells; char *path; GArray *siblings;
#define GTK_CELL_VIEW_FIELDS GtkTreeModel *of; GtkTreeRowReference *row; gboolean own;
#define GTK_TREE_VIEW_FIELDS struct KgTree *t;
#define GTK_TREE_VIEW_COLUMN_FIELDS \
    GtkTreeView *view; GtkWidget *button, *holder, *label, *arrow; GtkCellAreaContext *context; \
    int wanted, natural, now, by_hand; GObject *sortable;
#define GTK_TREE_SELECTION_FIELDS GtkTreeView *view; GtkTreeSelectionFunc func; gpointer data; GDestroyNotify free;
#define GTK_COMBO_BOX_FIELDS \
    GtkWidget *box, *button, *cells, *popup, *list, *scroll; GtkTreeViewColumn *column; GtkTreeModel *of; \
    GtkTreeRowReference *row; int wanted; char *wanted_id; \
    GtkTreeViewRowSeparatorFunc separates; gpointer separates_data; GDestroyNotify separates_free;
#define GTK_ENTRY_COMPLETION_FIELDS \
    GtkWidget *entry, *popup, *list, *scroll; GtkEventController *keys; GtkTreeModel *filter; GtkCellRenderer *cell; \
    char *key; guint soon; gboolean quiet; \
    GtkEntryCompletionMatchFunc match; gpointer match_data; GDestroyNotify match_free;
#define GTK_ICON_VIEW_FIELDS struct KgIcons *t;
#define GTK_COLOR_CHOOSER_WIDGET_FIELDS \
    gpointer now; GtkWidget *stack, *chooser, *editor, *palettes, *custom, *strips[3], *sample, *hex; GList *swatches; \
    int own_palettes; gboolean quiet;
#define GTK_COLOR_CHOOSER_DIALOG_FIELDS GtkWidget *inner;
#define GTK_COLOR_DIALOG_BUTTON_FIELDS GtkWidget *button, *sample;
#define GTK_COLOR_BUTTON_FIELDS GtkWidget *button, *sample;
#define KG_FONT_FILTER GtkFontFilterFunc filter; gpointer filter_data; GDestroyNotify filter_free; PangoFontMap *map;
#define GTK_FONT_CHOOSER_WIDGET_FIELDS \
    GtkWidget *box, *search, *list, *preview, *size; GtkListStore *fonts; GtkTreeModel *filtered; gboolean quiet; KG_FONT_FILTER
#define GTK_FONT_CHOOSER_DIALOG_FIELDS GtkWidget *inner;
#define GTK_FONT_DIALOG_BUTTON_FIELDS GtkWidget *button, *name, *number;
#define GTK_FONT_BUTTON_FIELDS GtkWidget *button, *name, *number; KG_FONT_FILTER
#define GTK_FILE_CHOOSER_WIDGET_FIELDS \
    GtkWidget *box, *name_row, *name, *places, *top, *way, *way_scroll, *location, *search, *message, *list, *extra, \
        *choose_filter, *new_folder; \
    GtkListStore *store; GtkTreeModel *filtered; GListStore *offered, *shortcuts; GPtrArray *choices; \
    GFile *folder, *wanted, *typed; GCancellable *loading; GFileMonitor *monitor; GVolumeMonitor *volumes; guint reload; \
    gboolean hidden, quiet, agreed;
#define GTK_FILE_CHOOSER_DIALOG_FIELDS GtkWidget *inner;
#define GTK_FILE_CHOOSER_NATIVE_FIELDS GtkWidget *dialog; gboolean labeled;

#define GTK_EMOJI_CHOOSER_FIELDS \
    GtkWidget *search, *scroll, *grid, *none, *groups[10]; int group;
#define GTK_WIDGET_PAINTABLE_FIELDS int seen_w, seen_h; guint seen;
