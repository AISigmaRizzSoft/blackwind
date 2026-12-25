/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* GtkIconView: the rows of a model side by side. */
#include "cells.h"
#include <gdk/gdkkeysyms.h>
#include <math.h>

G_GNUC_BEGIN_IGNORE_DEPRECATIONS

#define V(v) GTK_ICON_VIEW_P(v)
#define T(v) (V(v)->t)
#define ITEM(v, i) (&g_array_index(T(v)->items, Item, i))
#define COUNT(v) ((int) T(v)->items->len)

typedef struct {
    int x, y, w, h; /* with its padding */
    int row, column;
    gboolean known, selected;
} Item;
typedef struct KgIcons {
    GArray *items;
    GtkTreeModel *of;
    GtkCellAreaContext *context;
    gulong ids[2];
    int wide, one, columns, width, height; /* of an item at most; of all */
    int cursor, anchor, hover, pressed;
    gboolean quiet;
    GtkCellRenderer *text, *picture;
    GtkWidget *edit;
    int edit_item;
    GdkRectangle edit_at;
    GtkTreeRowReference *go;
    gboolean go_align;
    float go_x, go_y;
    /* Several with one pull */
    gboolean pulling;
    double from_x, from_y, to_x, to_y;
    GArray *before;
    GtkDragSource *source;
    GtkEventController *dest;
    int dragged, drop;
    GtkIconViewDropPosition where;
} Icons;

static GtkCellArea *icon_area(GtkCellLayout *l) {
    GtkIconView *v = GTK_ICON_VIEW(l);
    if (!V(v)->cell_area) {
        GtkCellArea *a = gtk_cell_area_box_new();
        gtk_orientable_set_orientation(GTK_ORIENTABLE(a), V(v)->item_orientation);
        g_object_set(a, "spacing", V(v)->spacing, NULL);
        gtk_icon_view__put_cell_area(v, a);
    }
    return V(v)->cell_area;
}
#define AREA(v) icon_area(GTK_CELL_LAYOUT(v))
void gtk_icon_view__cell_layout(GtkCellLayoutIface *f) {
    f->get_area = icon_area;
}
static GtkCellAreaContext *context(GtkIconView *v) {
    if (!T(v)->context)
        T(v)->context = gtk_cell_area_create_context(AREA(v));
    return T(v)->context;
}
static gboolean item_iter(GtkIconView *v, int n, GtkTreeIter *i) {
    return T(v)->of && n >= 0 && n < COUNT(v) && gtk_tree_model_iter_nth_child(T(v)->of, i, NULL, n);
}
static gboolean apply(GtkIconView *v, int n) {
    GtkTreeIter i;
    if (!item_iter(v, n, &i))
        return FALSE;
    gtk_cell_area_apply_attributes(AREA(v), T(v)->of, &i, FALSE, FALSE);
    return TRUE;
}
static int number(GtkIconView *v, GtkTreePath *p) {
    int n = p && gtk_tree_path_get_depth(p) ? gtk_tree_path_get_indices(p)[0] : -1;
    return n < COUNT(v) ? n : -1;
}
static GtkTreePath *path(int n) {
    return n < 0 ? NULL : gtk_tree_path_new_from_indices(n, -1);
}
static void redraw(GtkIconView *v) {
    gtk_widget_queue_draw(GTK_WIDGET(v));
}
static void forget_sizes(GtkIconView *v) {
    for (int i = 0; i < COUNT(v); i++)
        ITEM(v, i)->known = FALSE;
    T(v)->one = 0;
    if (T(v)->context)
        gtk_cell_area_context_reset(T(v)->context);
    gtk_widget_queue_resize(GTK_WIDGET(v));
}

/* ---- Places ---- */

static void sizes(GtkIconView *v) {
    Icons *t = T(v);
    GtkWidget *w = GTK_WIDGET(v);
    int one = V(v)->item_width > 0 ? V(v)->item_width : t->one;
    gboolean wider = FALSE;
    if (V(v)->item_width <= 0)
        for (int i = 0; i < COUNT(v); i++) {
            int m, n;
            if (ITEM(v, i)->known || !apply(v, i))
                continue;
            gtk_cell_area_get_preferred_width(AREA(v), context(v), w, &m, &n);
            if (n > one)
                one = n, wider = TRUE;
        }
    if (one != t->one)
        wider = TRUE;
    t->one = one;
    for (int i = 0; i < COUNT(v); i++)
        if ((wider || !ITEM(v, i)->known) && apply(v, i)) {
            int n;
            gtk_cell_area_get_preferred_height_for_width(AREA(v), context(v), w, one, NULL, &n);
            ITEM(v, i)->h = n + 2 * V(v)->item_padding;
            ITEM(v, i)->w = one + 2 * V(v)->item_padding;
            ITEM(v, i)->known = TRUE;
        }
}
static int columns_in(GtkIconView *v, int width) {
    int one = T(v)->one + 2 * V(v)->item_padding, gap = V(v)->column_spacing;
    if (V(v)->columns > 0)
        return V(v)->columns;
    return CLAMP((width - 2 * V(v)->margin + gap) / MAX(1, one + gap), 1, MAX(1, COUNT(v)));
}
/* Returns how high it all is. */
static int arrange(GtkIconView *v, int width, gboolean keep) {
    int margin = V(v)->margin, n = columns_in(v, width), y = margin, one = T(v)->one + 2 * V(v)->item_padding;
    int left = width - 2 * margin - n * one - (n - 1) * V(v)->column_spacing;
    /* What is left goes between them. */
    int more = V(v)->columns > 0 || left <= 0 || COUNT(v) < n ? 0 : left / n;
    gboolean rtl = gtk_widget_get_direction(GTK_WIDGET(v)) == GTK_TEXT_DIR_RTL;
    for (int i = 0; i < COUNT(v); i += n) {
        int high = 0;
        for (int k = i; k < MIN(i + n, COUNT(v)); k++)
            high = MAX(high, ITEM(v, k)->h);
        for (int k = i; keep && k < MIN(i + n, COUNT(v)); k++) {
            Item *it = ITEM(v, k);
            it->x = margin + (k - i) * (one + more + V(v)->column_spacing) + more / 2;
            if (rtl)
                it->x = width - it->x - one;
            it->y = y;
            it->w = one;
            it->h = high;
            it->row = i / n;
            it->column = k - i;
        }
        y += high + V(v)->row_spacing;
    }
    if (keep) {
        T(v)->columns = n;
        T(v)->width = MAX(width, 2 * margin + n * one + (n - 1) * V(v)->column_spacing);
    }
    return y - (COUNT(v) ? V(v)->row_spacing : 0) + margin;
}
static int scroll_x(GtkIconView *v) {
    return V(v)->hadjustment ? gtk_adjustment_get_value(V(v)->hadjustment) : 0;
}
static int scroll_y(GtkIconView *v) {
    return V(v)->vadjustment ? gtk_adjustment_get_value(V(v)->vadjustment) : 0;
}
static void measure(GtkWidget *w, GtkOrientation o, int f, int *min, int *nat, int *mb, int *nb) {
    GtkIconView *v = GTK_ICON_VIEW(w);
    sizes(v);
    int one = T(v)->one + 2 * V(v)->item_padding, n = V(v)->columns > 0 ? V(v)->columns : 1, m = 2 * V(v)->margin;
    if (o == ACROSS) {
        *min = m + n * one + (n - 1) * V(v)->column_spacing;
        n = V(v)->columns > 0 ? n : MAX(1, COUNT(v));
        *nat = m + n * one + (n - 1) * V(v)->column_spacing;
    } else {
        *nat = arrange(v, f > 0 ? f : m + n * one, FALSE);
        *min = f > 0 ? *nat : MIN(*nat, m + T(v)->one + 2 * V(v)->item_padding);
    }
}
static GtkSizeRequestMode mode(GtkWidget *w) {
    return GTK_SIZE_REQUEST_HEIGHT_FOR_WIDTH;
}
static void go(GtkIconView *v) {
    Icons *t = T(v);
    GtkTreePath *p = gtk_tree_row_reference_get_path(t->go);
    int n = number(v, p), size = gtk_widget_get_height(GTK_WIDGET(v)), now = scroll_y(v);
    gtk_tree_path_free(p);
    if (n >= 0 && V(v)->vadjustment) {
        Item *i = ITEM(v, n);
        if (t->go_align)
            now = i->y - t->go_y * (size - i->h);
        else if (i->y < now || i->h > size)
            now = i->y;
        else if (i->y + i->h > now + size)
            now = i->y + i->h - size;
        gtk_adjustment_set_value(V(v)->vadjustment, now);
    }
    g_clear_pointer(&t->go, gtk_tree_row_reference_free);
}
static void allocate(GtkWidget *w, int width, int height, int baseline) {
    GtkIconView *v = GTK_ICON_VIEW(w);
    Icons *t = T(v);
    sizes(v);
    t->height = arrange(v, width, TRUE);
    t->quiet = TRUE;
    kg_set_scrolling(V(v)->hadjustment, t->width, width);
    kg_set_scrolling(V(v)->vadjustment, MAX(t->height, height), height);
    if (t->go)
        go(v);
    t->quiet = FALSE;
    if (t->edit) {
        int high = kg_measure(t->edit, DOWN, -1, FALSE);
        GdkRectangle r = t->edit_at;
        r.x += ITEM(v, t->edit_item)->x - scroll_x(v);
        r.y += ITEM(v, t->edit_item)->y - scroll_y(v);
        kg_put_at(t->edit, r.x, r.y, MAX(r.width, kg_measure(t->edit, ACROSS, -1, FALSE)), MAX(high, r.height));
    }
}
static void moved(GtkAdjustment *a, GtkWidget *w) {
    if (!T(w)->quiet)
        gtk_widget_queue_allocate(w);
    gtk_widget_queue_draw(w);
}
static void cell_area_of(GtkIconView *v, int n, GdkRectangle *r) {
    Item *i = ITEM(v, n);
    int pad = V(v)->item_padding;
    *r = (GdkRectangle) {i->x + pad - scroll_x(v), i->y + pad - scroll_y(v), i->w - 2 * pad, i->h - 2 * pad};
}
static int item_at(GtkIconView *v, double x, double y) {
    x += scroll_x(v), y += scroll_y(v);
    for (int i = 0; i < COUNT(v); i++) {
        Item *k = ITEM(v, i);
        if (x >= k->x && y >= k->y && x < k->x + k->w && y < k->y + k->h)
            return i;
    }
    return -1;
}

/* ---- Drawing ---- */

static void accent(GtkWidget *w, double alpha, GdkRGBA *c) {
    if (!gtk_style_context_lookup_color(gtk_widget_get_style_context(w), "accent_bg_color", c))
        gtk_widget_get_color(w, c);
    c->alpha *= alpha;
}
static void draw_item(GtkIconView *v, GtkSnapshot *g, int n, int x, int y, gboolean plain) {
    GtkWidget *w = GTK_WIDGET(v);
    Item *i = ITEM(v, n);
    int pad = V(v)->item_padding;
    GdkRectangle r = {x + pad, y + pad, i->w - 2 * pad, i->h - 2 * pad};
    GtkCellRendererState s = 0;
    GskRoundedRect round;
    GdkRGBA c;
    gsk_rounded_rect_init_from_rect(&round, &GRAPHENE_RECT_INIT(x, y, i->w, i->h), 6);
    if (!plain && (i->selected || n == T(v)->hover)) {
        if (i->selected) {
            accent(w, gtk_widget_has_focus(w) ? 0.4 : 0.28, &c);
            s |= GTK_CELL_RENDERER_SELECTED;
        } else {
            gtk_widget_get_color(w, &c);
            c.alpha *= 0.05;
            s |= GTK_CELL_RENDERER_PRELIT;
        }
        gtk_snapshot_push_rounded_clip(g, &round);
        gtk_snapshot_append_color(g, &c, &round.bounds);
        gtk_snapshot_pop(g);
    }
    if (!apply(v, n))
        return;
    gboolean focus = !plain && n == T(v)->cursor && gtk_widget_has_focus(w);
    gtk_cell_area_snapshot(AREA(v), context(v), w, g, &r, &r, s, focus);
    if (focus && gtk_window_get_focus_visible(GTK_WINDOW(gtk_widget_get_root(w)))) {
        accent(w, 0.8, &c);
        gtk_snapshot_append_border(g, &round, (float[]) {1, 1, 1, 1}, (GdkRGBA[]) {c, c, c, c});
    }
}
static void snapshot(GtkWidget *w, GtkSnapshot *g) {
    GtkIconView *v = GTK_ICON_VIEW(w);
    Icons *t = T(v);
    int from = scroll_y(v), to = from + gtk_widget_get_height(w), x = scroll_x(v);
    GdkRGBA c;
    gtk_snapshot_push_clip(g, &GRAPHENE_RECT_INIT(0, 0, gtk_widget_get_width(w), gtk_widget_get_height(w)));
    for (int i = 0; i < COUNT(v); i++)
        if (ITEM(v, i)->y + ITEM(v, i)->h > from && ITEM(v, i)->y < to)
            draw_item(v, g, i, ITEM(v, i)->x - x, ITEM(v, i)->y - from, FALSE);
    if (t->drop >= 0 && t->drop < COUNT(v)) {
        Item *i = ITEM(v, t->drop);
        int dx = i->x - x, dy = i->y - from;
        accent(w, 1, &c);
        if (t->where == GTK_ICON_VIEW_DROP_LEFT || t->where == GTK_ICON_VIEW_DROP_RIGHT)
            gtk_snapshot_append_color(
                g, &c, &GRAPHENE_RECT_INIT(dx + (t->where == GTK_ICON_VIEW_DROP_RIGHT ? i->w + 2 : -4), dy, 2, i->h));
        else if (t->where == GTK_ICON_VIEW_DROP_INTO) {
            GskRoundedRect r;
            gsk_rounded_rect_init_from_rect(&r, &GRAPHENE_RECT_INIT(dx, dy, i->w, i->h), 6);
            gtk_snapshot_append_border(g, &r, (float[]) {2, 2, 2, 2}, (GdkRGBA[]) {c, c, c, c});
        } else
            gtk_snapshot_append_color(
                g, &c, &GRAPHENE_RECT_INIT(dx, dy + (t->where == GTK_ICON_VIEW_DROP_BELOW ? i->h + 2 : -4), i->w, 2));
    }
    if (t->pulling) {
        graphene_rect_t r;
        graphene_rect_init(&r, t->from_x - x, t->from_y - from, t->to_x - t->from_x, t->to_y - t->from_y);
        graphene_rect_normalize(&r);
        GskRoundedRect b;
        gsk_rounded_rect_init_from_rect(&b, &r, 0);
        accent(w, 0.2, &c);
        gtk_snapshot_append_color(g, &c, &r);
        accent(w, 0.8, &c);
        gtk_snapshot_append_border(g, &b, (float[]) {1, 1, 1, 1}, (GdkRGBA[]) {c, c, c, c});
    }
    if (t->edit)
        gtk_widget_snapshot_child(w, t->edit, g);
    gtk_snapshot_pop(g);
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        gtk_widget_snapshot_child(w, c, g);
}
GdkPaintable *gtk_icon_view_create_drag_icon(GtkIconView *v, GtkTreePath *p) {
    int n = number(v, p);
    if (n < 0)
        return NULL;
    GtkSnapshot *g = gtk_snapshot_new();
    draw_item(v, g, n, 0, 0, TRUE);
    return gtk_snapshot_free_to_paintable(g, &GRAPHENE_SIZE_INIT(ITEM(v, n)->w, ITEM(v, n)->h));
}

/* ---- What is chosen ---- */

static void tell(GtkIconView *v) {
    redraw(v);
    g_signal_emit_by_name(v, "selection-changed");
}
static gboolean clear_but(GtkIconView *v, int but) {
    gboolean other = FALSE;
    for (int i = 0; i < COUNT(v); i++)
        if (ITEM(v, i)->selected && i != but)
            ITEM(v, i)->selected = FALSE, other = TRUE;
    return other;
}
static gboolean put(GtkIconView *v, int n, gboolean on) {
    if (ITEM(v, n)->selected == on)
        return FALSE;
    ITEM(v, n)->selected = on;
    return TRUE;
}
static void cursor_to(GtkIconView *v, int n, gboolean extend, gboolean modify) {
    Icons *t = T(v);
    GtkSelectionMode m = V(v)->selection_mode;
    gboolean other = FALSE;
    t->cursor = n;
    if (m == GTK_SELECTION_MULTIPLE && extend && t->anchor >= 0) {
        int a = MIN(t->anchor, n), b = MAX(t->anchor, n);
        for (int i = 0; i < COUNT(v); i++)
            other |= put(v, i, (i >= a && i <= b) || (modify && ITEM(v, i)->selected));
    } else if (m != GTK_SELECTION_NONE) {
        if (modify && m != GTK_SELECTION_BROWSE) {
            gboolean on = !ITEM(v, n)->selected;
            other = (m == GTK_SELECTION_SINGLE && clear_but(v, n)) | put(v, n, on);
        } else {
            other = clear_but(v, n) | put(v, n, TRUE);
        }
        t->anchor = n;
    }
    redraw(v);
    if (other)
        tell(v);
}
void gtk_icon_view_select_path(GtkIconView *v, GtkTreePath *p) {
    int n = number(v, p);
    if (n < 0 || V(v)->selection_mode == GTK_SELECTION_NONE || ITEM(v, n)->selected)
        return;
    if (V(v)->selection_mode != GTK_SELECTION_MULTIPLE)
        clear_but(v, n);
    put(v, n, TRUE);
    tell(v);
}
void gtk_icon_view_unselect_path(GtkIconView *v, GtkTreePath *p) {
    int n = number(v, p);
    if (n >= 0 && put(v, n, FALSE))
        tell(v);
}
gboolean gtk_icon_view_path_is_selected(GtkIconView *v, GtkTreePath *p) {
    int n = number(v, p);
    return n >= 0 && ITEM(v, n)->selected;
}
GList *gtk_icon_view_get_selected_items(GtkIconView *v) {
    GList *l = NULL;
    for (int i = 0; i < COUNT(v); i++)
        if (ITEM(v, i)->selected)
            l = g_list_prepend(l, path(i));
    return l;
}
void gtk_icon_view_selected_foreach(GtkIconView *v, GtkIconViewForeachFunc f, gpointer data) {
    GList *all = gtk_icon_view_get_selected_items(v);
    for (GList *l = all; l; l = l->next)
        f(v, l->data, data);
    g_list_free_full(all, (GDestroyNotify) gtk_tree_path_free);
}
void gtk_icon_view_select_all(GtkIconView *v) {
    gboolean other = FALSE;
    if (V(v)->selection_mode != GTK_SELECTION_MULTIPLE)
        return;
    for (int i = 0; i < COUNT(v); i++)
        other |= put(v, i, TRUE);
    if (other)
        tell(v);
}
void gtk_icon_view_unselect_all(GtkIconView *v) {
    if (V(v)->selection_mode != GTK_SELECTION_BROWSE && clear_but(v, -1))
        tell(v);
}
void gtk_icon_view_item_activated(GtkIconView *v, GtkTreePath *p) {
    g_signal_emit_by_name(v, "item-activated", p);
}
static void activate(GtkIconView *v, int n) {
    GtkTreePath *p = path(n);
    gtk_icon_view_item_activated(v, p);
    gtk_tree_path_free(p);
}

/* ---- Editing ---- */

static void came(GtkCellArea *a, GtkCellRenderer *r, GtkCellEditable *e, GdkRectangle *at, const char *p, GtkIconView *v) {
    Icons *t = T(v);
    if (t->edit)
        gtk_cell_area_stop_editing(a, TRUE);
    t->edit = GTK_WIDGET(e);
    t->edit_at = *at;
    t->edit_at.x -= ITEM(v, t->edit_item)->x - scroll_x(v);
    t->edit_at.y -= ITEM(v, t->edit_item)->y - scroll_y(v);
    gtk_widget_set_parent(t->edit, GTK_WIDGET(v));
}
static void went(GtkCellArea *a, GtkCellRenderer *r, GtkCellEditable *e, GtkIconView *v) {
    if (T(v)->edit != GTK_WIDGET(e))
        return;
    gboolean here = gtk_widget_get_state_flags(T(v)->edit) & GTK_STATE_FLAG_FOCUS_WITHIN;
    T(v)->edit = NULL;
    gtk_widget_unparent(GTK_WIDGET(e));
    if (here && !gtk_widget_in_destruction(GTK_WIDGET(v)))
        gtk_widget_grab_focus(GTK_WIDGET(v));
}
static void stop_editing(GtkIconView *v, gboolean canceled) {
    if (T(v)->edit)
        gtk_cell_area_stop_editing(AREA(v), canceled);
}

/* ---- The model ---- */

static void row_changed(GtkTreeModel *m, GtkTreePath *p, GtkTreeIter *i, GtkIconView *v) {
    int n = number(v, p);
    if (gtk_tree_path_get_depth(p) == 1 && n >= 0) {
        ITEM(v, n)->known = FALSE;
        gtk_widget_queue_resize(GTK_WIDGET(v));
    }
}
#define AFTER_NEW(n) (n) += (n) >= at
#define AFTER_GONE(n) (n) = (n) == at ? -1 : (n) - ((n) > at)
static void row_inserted(GtkTreeModel *m, GtkTreePath *p, GtkTreeIter *i, GtkIconView *v) {
    Item new = {0};
    int at = gtk_tree_path_get_indices(p)[0];
    if (gtk_tree_path_get_depth(p) != 1 || at > COUNT(v))
        return;
    stop_editing(v, TRUE);
    g_array_insert_val(T(v)->items, at, new);
    AFTER_NEW(T(v)->cursor), AFTER_NEW(T(v)->anchor);
    T(v)->hover = T(v)->pressed = -1;
    gtk_widget_queue_resize(GTK_WIDGET(v));
}
static void row_deleted(GtkTreeModel *m, GtkTreePath *p, GtkIconView *v) {
    int at = number(v, p);
    if (gtk_tree_path_get_depth(p) != 1 || at < 0)
        return;
    gboolean some = ITEM(v, at)->selected;
    stop_editing(v, TRUE);
    g_array_remove_index(T(v)->items, at);
    AFTER_GONE(T(v)->cursor), AFTER_GONE(T(v)->anchor);
    T(v)->hover = T(v)->pressed = -1;
    gtk_widget_queue_resize(GTK_WIDGET(v));
    if (some)
        tell(v);
}
static void reordered(GtkTreeModel *m, GtkTreePath *p, GtkTreeIter *i, int *order, GtkIconView *v) {
    if (gtk_tree_path_get_depth(p))
        return;
    stop_editing(v, TRUE);
    GArray *old = T(v)->items;
    int cursor = -1;
    T(v)->items = g_array_sized_new(FALSE, TRUE, sizeof(Item), old->len);
    for (int k = 0; k < (int) old->len; k++) {
        g_array_append_val(T(v)->items, g_array_index(old, Item, order[k]));
        if (order[k] == T(v)->cursor)
            cursor = k;
    }
    T(v)->cursor = T(v)->anchor = cursor;
    g_array_unref(old);
    gtk_widget_queue_resize(GTK_WIDGET(v));
}
static void leave(GtkIconView *v) {
    Icons *t = T(v);
    if (!t->of)
        return;
    stop_editing(v, TRUE);
    g_signal_handlers_disconnect_by_data(t->of, v);
    g_clear_pointer(&t->go, gtk_tree_row_reference_free);
    g_clear_object(&t->of);
    g_array_set_size(t->items, 0);
    t->cursor = t->anchor = t->hover = t->pressed = t->drop = -1;
}
static void model_changed(GtkIconView *v) {
    Icons *t = T(v);
    if (t->of == V(v)->model)
        return;
    gboolean some = clear_but(v, -1);
    leave(v);
    if (V(v)->model) {
        t->of = g_object_ref(V(v)->model);
        g_signal_connect(t->of, "row-changed", G_CALLBACK(row_changed), v);
        g_signal_connect(t->of, "row-inserted", G_CALLBACK(row_inserted), v);
        g_signal_connect(t->of, "row-deleted", G_CALLBACK(row_deleted), v);
        g_signal_connect(t->of, "rows-reordered", G_CALLBACK(reordered), v);
        g_array_set_size(t->items, gtk_tree_model_iter_n_children(t->of, NULL));
    }
    forget_sizes(v);
    if (some)
        tell(v);
}

/* ---- Places, for apps ---- */

GtkTreePath *gtk_icon_view_get_path_at_pos(GtkIconView *v, int x, int y) {
    return path(item_at(v, x, y));
}
gboolean gtk_icon_view_get_item_at_pos(GtkIconView *v, int x, int y, GtkTreePath **p, GtkCellRenderer **cell) {
    int n = item_at(v, x, y);
    if (p)
        *p = path(n);
    if (cell) {
        *cell = NULL;
        if (n >= 0 && apply(v, n)) {
            GdkRectangle r;
            cell_area_of(v, n, &r);
            *cell = gtk_cell_area_get_cell_at_position(AREA(v), context(v), GTK_WIDGET(v), &r, x, y, NULL);
        }
    }
    return n >= 0;
}
gboolean gtk_icon_view_get_cell_rect(GtkIconView *v, GtkTreePath *p, GtkCellRenderer *cell, GdkRectangle *r) {
    int n = number(v, p);
    if (n < 0)
        return FALSE;
    cell_area_of(v, n, r);
    if (cell && apply(v, n)) {
        GdkRectangle all = *r;
        gtk_cell_area_get_cell_allocation(AREA(v), context(v), GTK_WIDGET(v), cell, &all, r);
    }
    return TRUE;
}
gboolean gtk_icon_view_get_visible_range(GtkIconView *v, GtkTreePath **from, GtkTreePath **to) {
    int a = -1, b = -1, y = scroll_y(v), end = y + gtk_widget_get_height(GTK_WIDGET(v));
    for (int i = 0; i < COUNT(v); i++)
        if (ITEM(v, i)->y + ITEM(v, i)->h > y && ITEM(v, i)->y < end)
            a = a < 0 ? i : a, b = i;
    if (from)
        *from = path(a);
    if (to)
        *to = path(b);
    return a >= 0;
}
int gtk_icon_view_get_item_row(GtkIconView *v, GtkTreePath *p) {
    int n = number(v, p);
    return n < 0 ? -1 : ITEM(v, n)->row;
}
int gtk_icon_view_get_item_column(GtkIconView *v, GtkTreePath *p) {
    int n = number(v, p);
    return n < 0 ? -1 : ITEM(v, n)->column;
}
void gtk_icon_view_scroll_to_path(GtkIconView *v, GtkTreePath *p, gboolean align, float y, float x) {
    Icons *t = T(v);
    g_clear_pointer(&t->go, gtk_tree_row_reference_free);
    if (!t->of)
        return;
    t->go = gtk_tree_row_reference_new(t->of, p);
    t->go_align = align;
    t->go_x = x, t->go_y = y;
    gtk_widget_queue_allocate(GTK_WIDGET(v));
}
static void show_item(GtkIconView *v, int n) {
    GtkTreePath *p = path(n);
    gtk_icon_view_scroll_to_path(v, p, FALSE, 0, 0);
    gtk_tree_path_free(p);
}
void gtk_icon_view_set_cursor(GtkIconView *v, GtkTreePath *p, GtkCellRenderer *cell, gboolean edit) {
    int n = number(v, p);
    if (n < 0)
        return;
    T(v)->cursor = T(v)->anchor = n;
    gtk_cell_area_set_focus_cell(AREA(v), cell);
    show_item(v, n);
    redraw(v);
    if (edit && apply(v, n)) {
        GdkRectangle r;
        cell_area_of(v, n, &r);
        T(v)->edit_item = n;
        gtk_cell_area_activate(AREA(v), context(v), GTK_WIDGET(v), &r, 0, TRUE);
    }
}
gboolean gtk_icon_view_get_cursor(GtkIconView *v, GtkTreePath **p, GtkCellRenderer **cell) {
    if (p)
        *p = path(T(v)->cursor);
    if (cell)
        *cell = gtk_cell_area_get_focus_cell(AREA(v));
    return T(v)->cursor >= 0;
}

/* ---- Keys and the pointer ---- */

static gboolean move_cursor(GtkIconView *v, GtkMovementStep step, int by, gboolean extend, gboolean modify) {
    int n = COUNT(v), at = T(v)->cursor, to = at, columns = MAX(1, T(v)->columns);
    if (!n)
        return FALSE;
    if (at < 0) {
        to = by > 0 ? 0 : n - 1;
    } else if (step == GTK_MOVEMENT_LOGICAL_POSITIONS || step == GTK_MOVEMENT_VISUAL_POSITIONS) {
        to = at + (gtk_widget_get_direction(GTK_WIDGET(v)) == GTK_TEXT_DIR_RTL ? -by : by);
    } else if (step == GTK_MOVEMENT_DISPLAY_LINES) {
        to = at + by * columns;
    } else if (step == GTK_MOVEMENT_PAGES) {
        int rows = gtk_widget_get_height(GTK_WIDGET(v)) / MAX(1, ITEM(v, at)->h + V(v)->row_spacing);
        to = at + by * columns * MAX(1, rows);
        while (to < 0)
            to += columns;
        while (to >= n)
            to -= columns;
    } else if (step == GTK_MOVEMENT_BUFFER_ENDS) {
        to = by > 0 ? n - 1 : 0;
    }
    if (to < 0 || to >= n || to == at)
        return FALSE;
    if (modify && !extend) {
        T(v)->cursor = to;
        redraw(v);
    } else {
        cursor_to(v, to, extend, modify);
    }
    show_item(v, to);
    return TRUE;
}
static void select_cursor(GtkIconView *v) {
    if (T(v)->cursor >= 0)
        cursor_to(v, T(v)->cursor, FALSE, FALSE);
}
static void toggle_cursor(GtkIconView *v) {
    if (T(v)->cursor >= 0)
        cursor_to(v, T(v)->cursor, FALSE, TRUE);
}
static gboolean activate_cursor(GtkIconView *v) {
    GdkRectangle r;
    int n = T(v)->cursor;
    if (n < 0 || !apply(v, n))
        return FALSE;
    cell_area_of(v, n, &r);
    T(v)->edit_item = n;
    if (!gtk_cell_area_get_focus_cell(AREA(v)) || !gtk_cell_area_activate(AREA(v), context(v), GTK_WIDGET(v), &r, 0, FALSE))
        activate(v, n);
    return TRUE;
}
static gboolean emit_move(GtkIconView *v, GtkMovementStep step, int by, GdkModifierType m) {
    gboolean done = FALSE;
    g_signal_emit_by_name(v, "move-cursor", step, by, !!(m & GDK_SHIFT_MASK), !!(m & GDK_CONTROL_MASK), &done);
    return done;
}
static gboolean key(GtkEventControllerKey *k, guint key, guint code, GdkModifierType m, GtkIconView *v) {
    gboolean done = FALSE, control = m & GDK_CONTROL_MASK;
    if (T(v)->edit || m & (GDK_ALT_MASK | GDK_SUPER_MASK))
        return FALSE;
    switch (key) {
    case GDK_KEY_Left:
    case GDK_KEY_KP_Left:
        return emit_move(v, GTK_MOVEMENT_VISUAL_POSITIONS, -1, m);
    case GDK_KEY_Right:
    case GDK_KEY_KP_Right:
        return emit_move(v, GTK_MOVEMENT_VISUAL_POSITIONS, 1, m);
    case GDK_KEY_Up:
    case GDK_KEY_KP_Up:
        return emit_move(v, GTK_MOVEMENT_DISPLAY_LINES, -1, m);
    case GDK_KEY_Down:
    case GDK_KEY_KP_Down:
        return emit_move(v, GTK_MOVEMENT_DISPLAY_LINES, 1, m);
    case GDK_KEY_Page_Up:
        return emit_move(v, GTK_MOVEMENT_PAGES, -1, m);
    case GDK_KEY_Page_Down:
        return emit_move(v, GTK_MOVEMENT_PAGES, 1, m);
    case GDK_KEY_Home:
        return emit_move(v, GTK_MOVEMENT_BUFFER_ENDS, -1, m);
    case GDK_KEY_End:
        return emit_move(v, GTK_MOVEMENT_BUFFER_ENDS, 1, m);
    case GDK_KEY_space:
        g_signal_emit_by_name(v, control ? "toggle-cursor-item" : "select-cursor-item");
        return TRUE;
    case GDK_KEY_Return:
    case GDK_KEY_ISO_Enter:
    case GDK_KEY_KP_Enter:
        g_signal_emit_by_name(v, "activate-cursor-item", &done);
        return done;
    case GDK_KEY_a:
    case GDK_KEY_A:
        if (control)
            g_signal_emit_by_name(v, m & GDK_SHIFT_MASK ? "unselect-all" : "select-all");
        return control;
    }
    return FALSE;
}
static void pressed(GtkGestureClick *g, int presses, double x, double y, GtkIconView *v) {
    Icons *t = T(v);
    GdkModifierType m = gtk_event_controller_get_current_event_state(GTK_EVENT_CONTROLLER(g));
    gboolean extend = m & GDK_SHIFT_MASK, modify = m & GDK_CONTROL_MASK;
    int n = item_at(v, x, y);
    t->pressed = -1;
    if (t->edit)
        stop_editing(v, FALSE);
    gtk_widget_grab_focus(GTK_WIDGET(v));
    if (n < 0) {
        if (!extend && !modify && V(v)->selection_mode != GTK_SELECTION_BROWSE && clear_but(v, -1))
            tell(v);
        return;
    }
    gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
    if (!extend && !modify && apply(v, n)) {
        GdkRectangle r;
        GtkCellRendererMode mode = 0;
        cell_area_of(v, n, &r);
        GtkCellRenderer *cell = gtk_cell_area_get_cell_at_position(AREA(v), context(v), GTK_WIDGET(v), &r, x, y, NULL);
        if (cell)
            g_object_get(cell, "mode", &mode, NULL);
        t->edit_item = n;
        if ((mode == GTK_CELL_RENDERER_MODE_ACTIVATABLE ||
             (mode == GTK_CELL_RENDERER_MODE_EDITABLE && t->cursor == n && ITEM(v, n)->selected)) &&
            kg_area_click(AREA(v), context(v), GTK_WIDGET(v),
                          gtk_event_controller_get_current_event(GTK_EVENT_CONTROLLER(g)), x, y, &r, 0))
            return;
    }
    if (presses == 2 && !extend && !modify) {
        activate(v, n);
        return;
    }
    if (!(ITEM(v, n)->selected && t->source && !extend && !modify))
        cursor_to(v, n, extend, modify);
    t->pressed = n;
}
static void released(GtkGestureClick *g, int presses, double x, double y, GtkIconView *v) {
    GdkModifierType m = gtk_event_controller_get_current_event_state(GTK_EVENT_CONTROLLER(g));
    int n = item_at(v, x, y);
    if (n < 0 || n != T(v)->pressed)
        return;
    T(v)->pressed = -1;
    if (m & (GDK_SHIFT_MASK | GDK_CONTROL_MASK))
        return;
    if (T(v)->source)
        cursor_to(v, n, FALSE, FALSE);
    if (V(v)->activate_on_single_click && presses == 1)
        activate(v, n);
}
static void motion(GtkEventControllerMotion *m, double x, double y, GtkIconView *v) {
    int n = item_at(v, x, y);
    if (n != T(v)->hover)
        T(v)->hover = n, redraw(v);
}
static void left(GtkEventControllerMotion *m, GtkIconView *v) {
    T(v)->hover = -1;
    redraw(v);
}
static void pull_begin(GtkGestureDrag *g, double x, double y, GtkIconView *v) {
    Icons *t = T(v);
    if (V(v)->selection_mode != GTK_SELECTION_MULTIPLE || item_at(v, x, y) >= 0) {
        gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_DENIED);
        return;
    }
    t->from_x = t->to_x = x + scroll_x(v), t->from_y = t->to_y = y + scroll_y(v);
    g_array_set_size(t->before, 0);
    for (int i = 0; i < COUNT(v); i++)
        g_array_append_val(t->before, ITEM(v, i)->selected);
}
static void pull(GtkGestureDrag *g, double dx, double dy, GtkIconView *v) {
    Icons *t = T(v);
    double x, y;
    gboolean other = FALSE;
    GdkModifierType m = gtk_event_controller_get_current_event_state(GTK_EVENT_CONTROLLER(g));
    if (!t->pulling && hypot(dx, dy) < 6)
        return;
    if (!t->pulling)
        gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
    t->pulling = TRUE;
    gtk_gesture_drag_get_start_point(g, &x, &y);
    t->to_x = x + dx + scroll_x(v), t->to_y = y + dy + scroll_y(v);
    GdkRectangle r = {MIN(t->from_x, t->to_x), MIN(t->from_y, t->to_y), fabs(t->to_x - t->from_x) + 1, fabs(t->to_y - t->from_y) + 1};
    for (int i = 0; i < COUNT(v); i++) {
        Item *k = ITEM(v, i);
        gboolean was = i < (int) t->before->len && g_array_index(t->before, gboolean, i);
        gboolean in = gdk_rectangle_intersect(&r, &(GdkRectangle) {k->x, k->y, k->w, k->h}, NULL);
        other |= put(v, i, m & GDK_CONTROL_MASK ? was != in : in || (was && m & GDK_SHIFT_MASK));
    }
    redraw(v);
    if (other)
        tell(v);
}
static void pull_end(GtkGestureDrag *g, double dx, double dy, GtkIconView *v) {
    T(v)->pulling = FALSE;
    redraw(v);
}

/* ---- Items that go elsewhere ---- */

static GdkContentProvider *drag_prepare(GtkDragSource *s, double x, double y, GtkIconView *v) {
    int n = item_at(v, x, y);
    GdkContentProvider *data = NULL;
    if (n < 0 || T(v)->edit || !GTK_IS_TREE_DRAG_SOURCE(T(v)->of))
        return NULL;
    GtkTreePath *p = path(n);
    if (gtk_tree_drag_source_row_draggable(GTK_TREE_DRAG_SOURCE(T(v)->of), p))
        data = gtk_tree_drag_source_drag_data_get(GTK_TREE_DRAG_SOURCE(T(v)->of), p);
    if (data) {
        GdkPaintable *icon = gtk_icon_view_create_drag_icon(v, p);
        gtk_drag_source_set_icon(s, icon, x + scroll_x(v) - ITEM(v, n)->x, y + scroll_y(v) - ITEM(v, n)->y);
        g_clear_object(&icon);
        T(v)->go_align = FALSE;
        g_object_set_data_full(G_OBJECT(s), "kg-row", gtk_tree_row_reference_new(T(v)->of, p),
                               (GDestroyNotify) gtk_tree_row_reference_free);
    }
    gtk_tree_path_free(p);
    return data;
}
static void drag_over(GtkDragSource *s, GdkDrag *d, gboolean delete, GtkIconView *v) {
    GtkTreeRowReference *r = g_object_get_data(G_OBJECT(s), "kg-row");
    GtkTreePath *p = r && delete ? gtk_tree_row_reference_get_path(r) : NULL;
    if (p && GTK_IS_TREE_DRAG_SOURCE(T(v)->of))
        gtk_tree_drag_source_drag_data_delete(GTK_TREE_DRAG_SOURCE(T(v)->of), p);
    gtk_tree_path_free(p);
    g_object_set_data(G_OBJECT(s), "kg-row", NULL);
}
void gtk_icon_view_unset_model_drag_source(GtkIconView *v) {
    if (T(v)->source)
        gtk_widget_remove_controller(GTK_WIDGET(v), GTK_EVENT_CONTROLLER(T(v)->source));
    T(v)->source = NULL;
}
void gtk_icon_view_enable_model_drag_source(GtkIconView *v, GdkModifierType b, GdkContentFormats *f, GdkDragAction a) {
    gtk_icon_view_unset_model_drag_source(v);
    T(v)->source = gtk_drag_source_new();
    gtk_drag_source_set_actions(T(v)->source, a);
    g_signal_connect(T(v)->source, "prepare", G_CALLBACK(drag_prepare), v);
    g_signal_connect(T(v)->source, "drag-end", G_CALLBACK(drag_over), v);
    gtk_widget_add_controller(GTK_WIDGET(v), GTK_EVENT_CONTROLLER(T(v)->source));
}
void gtk_icon_view_set_drag_dest_item(GtkIconView *v, GtkTreePath *p, GtkIconViewDropPosition pos) {
    T(v)->drop = p ? number(v, p) : -1;
    T(v)->where = pos;
    redraw(v);
}
void gtk_icon_view_get_drag_dest_item(GtkIconView *v, GtkTreePath **p, GtkIconViewDropPosition *pos) {
    if (p)
        *p = path(T(v)->drop);
    if (pos)
        *pos = T(v)->where;
}
gboolean gtk_icon_view_get_dest_item_at_pos(GtkIconView *v, int x, int y, GtkTreePath **p, GtkIconViewDropPosition *pos) {
    int n = item_at(v, x, y);
    if (p)
        *p = path(n);
    if (n < 0)
        return FALSE;
    double in = (x + scroll_x(v) - ITEM(v, n)->x) / (double) ITEM(v, n)->w;
    if (pos)
        *pos = in < 0.25 ? GTK_ICON_VIEW_DROP_LEFT : in > 0.75 ? GTK_ICON_VIEW_DROP_RIGHT : GTK_ICON_VIEW_DROP_INTO;
    return TRUE;
}
static GtkTreePath *drop_path(GtkIconView *v, double x, double y, const GValue *value) {
    GtkTreePath *p = NULL;
    GtkIconViewDropPosition pos = 0;
    if (gtk_icon_view_get_dest_item_at_pos(v, x, y, &p, &pos)) {
        if (pos == GTK_ICON_VIEW_DROP_INTO)
            pos = GTK_ICON_VIEW_DROP_RIGHT;
        gtk_icon_view_set_drag_dest_item(v, p, pos);
        if (pos == GTK_ICON_VIEW_DROP_RIGHT)
            gtk_tree_path_next(p);
    } else {
        gtk_icon_view_set_drag_dest_item(v, NULL, 0);
        p = path(COUNT(v));
    }
    if (!GTK_IS_TREE_DRAG_DEST(T(v)->of) ||
        (value && !gtk_tree_drag_dest_row_drop_possible(GTK_TREE_DRAG_DEST(T(v)->of), p, value)))
        g_clear_pointer(&p, gtk_tree_path_free);
    return p;
}
static GdkDragAction drop_motion(GtkDropTarget *d, double x, double y, GtkIconView *v) {
    GtkTreePath *p = drop_path(v, x, y, gtk_drop_target_get_value(d));
    gboolean ok = p != NULL;
    gtk_tree_path_free(p);
    return !ok ? 0 : gtk_drop_target_get_actions(d) & GDK_ACTION_MOVE ? GDK_ACTION_MOVE : GDK_ACTION_COPY;
}
static void drop_leave(GtkDropTarget *d, GtkIconView *v) {
    gtk_icon_view_set_drag_dest_item(v, NULL, 0);
}
static gboolean dropped(GtkDropTarget *d, const GValue *value, double x, double y, GtkIconView *v) {
    GtkTreePath *p = drop_path(v, x, y, value);
    gboolean done = p && gtk_tree_drag_dest_drag_data_received(GTK_TREE_DRAG_DEST(T(v)->of), p, value);
    gtk_tree_path_free(p);
    drop_leave(d, v);
    return done;
}
void gtk_icon_view_unset_model_drag_dest(GtkIconView *v) {
    if (T(v)->dest)
        gtk_widget_remove_controller(GTK_WIDGET(v), T(v)->dest);
    T(v)->dest = NULL;
}
void gtk_icon_view_enable_model_drag_dest(GtkIconView *v, GdkContentFormats *f, GdkDragAction a) {
    gsize n = 0;
    const GType *types = f ? gdk_content_formats_get_gtypes(f, &n) : NULL;
    GtkDropTarget *d = gtk_drop_target_new(G_TYPE_INVALID, a);
    GType row = GTK_TYPE_TREE_ROW_DATA;
    gtk_icon_view_unset_model_drag_dest(v);
    gtk_drop_target_set_gtypes(d, n ? (GType *) types : &row, n ? n : 1);
    gtk_drop_target_set_preload(d, TRUE);
    g_signal_connect(d, "motion", G_CALLBACK(drop_motion), v);
    g_signal_connect(d, "leave", G_CALLBACK(drop_leave), v);
    g_signal_connect(d, "drop", G_CALLBACK(dropped), v);
    T(v)->dest = GTK_EVENT_CONTROLLER(d);
    gtk_widget_add_controller(GTK_WIDGET(v), T(v)->dest);
}

/* ---- Tooltips ---- */

gboolean gtk_icon_view_get_tooltip_context(GtkIconView *v, int x, int y, gboolean keyboard, GtkTreeModel **m,
                                           GtkTreePath **p, GtkTreeIter *i) {
    int n = keyboard ? T(v)->cursor : item_at(v, x, y);
    GtkTreeIter own;
    if (!item_iter(v, n, i ? i : &own))
        return FALSE;
    if (m)
        *m = T(v)->of;
    if (p)
        *p = path(n);
    return TRUE;
}
void gtk_icon_view_set_tooltip_cell(GtkIconView *v, GtkTooltip *tip, GtkTreePath *p, GtkCellRenderer *cell) {
    GdkRectangle r;
    if (gtk_icon_view_get_cell_rect(v, p, cell, &r))
        gtk_tooltip_set_tip_area(tip, &r);
}
void gtk_icon_view_set_tooltip_item(GtkIconView *v, GtkTooltip *tip, GtkTreePath *p) {
    gtk_icon_view_set_tooltip_cell(v, tip, p, NULL);
}
static gboolean tooltip(GtkWidget *w, int x, int y, gboolean keyboard, GtkTooltip *tip, gpointer data) {
    GtkIconView *v = GTK_ICON_VIEW(w);
    GtkTreeModel *m;
    GtkTreePath *p;
    GtkTreeIter i;
    char *s = NULL;
    if (V(v)->tooltip_column < 0 || !gtk_icon_view_get_tooltip_context(v, x, y, keyboard, &m, &p, &i))
        return FALSE;
    gtk_tree_model_get(m, &i, V(v)->tooltip_column, &s, -1);
    if (s) {
        gtk_tooltip_set_markup(tip, s);
        gtk_icon_view_set_tooltip_item(v, tip, p);
    }
    gtk_tree_path_free(p);
    g_free(s);
    return s != NULL;
}

/* ---- The widget ---- */

/* Text and pictures may come from columns without the app making cells. */
static void own_cells(GtkIconView *v) {
    Icons *t = T(v);
    GtkCellLayout *l = GTK_CELL_LAYOUT(v);
    if (V(v)->pixbuf_column >= 0 && !t->picture) {
        t->picture = gtk_cell_renderer_pixbuf_new();
        gtk_cell_layout_pack_start(l, t->picture, FALSE);
        gtk_cell_layout_reorder(l, t->picture, 0);
    }
    if ((V(v)->text_column >= 0 || V(v)->markup_column >= 0) && !t->text) {
        t->text = gtk_cell_renderer_text_new();
        gtk_cell_layout_pack_end(l, t->text, FALSE);
    }
    if (t->picture) {
        gtk_cell_layout_clear_attributes(l, t->picture);
        if (V(v)->pixbuf_column >= 0)
            gtk_cell_layout_add_attribute(l, t->picture, "pixbuf", V(v)->pixbuf_column);
    }
    if (t->text) {
        gtk_cell_layout_clear_attributes(l, t->text);
        if (V(v)->markup_column >= 0)
            gtk_cell_layout_add_attribute(l, t->text, "markup", V(v)->markup_column);
        else if (V(v)->text_column >= 0)
            gtk_cell_layout_add_attribute(l, t->text, "text", V(v)->text_column);
        /* Unless it is told how wide they are, they are as wide as the widest. */
        int wrap = V(v)->item_width > 0 ? MAX(V(v)->item_width - 2 * V(v)->item_padding, 1) : -1;
        if (V(v)->item_orientation == DOWN)
            g_object_set(t->text, "alignment", PANGO_ALIGN_CENTER, "wrap-mode", PANGO_WRAP_WORD_CHAR, "wrap-width", wrap,
                         "xalign", 0.5, "yalign", 0.0, NULL);
        else
            g_object_set(t->text, "alignment", PANGO_ALIGN_LEFT, "wrap-mode", PANGO_WRAP_WORD_CHAR, "wrap-width", wrap,
                         "xalign", 0.0, "yalign", 0.5, NULL);
    }
}
void gtk_icon_view__changed(GtkIconView *v, int prop) {
    GtkWidget *w = GTK_WIDGET(v);
    switch (prop) {
    case P_GTK_ICON_VIEW_HADJUSTMENT:
        kg_scroll_property(w, V(v)->hadjustment, &T(v)->ids[0], G_CALLBACK(moved));
        return;
    case P_GTK_ICON_VIEW_VADJUSTMENT:
        kg_scroll_property(w, V(v)->vadjustment, &T(v)->ids[1], G_CALLBACK(moved));
        return;
    case P_GTK_ICON_VIEW_MODEL:
        model_changed(v);
        return;
    case P_GTK_ICON_VIEW_CELL_AREA:
        if (V(v)->cell_area) {
            g_signal_connect_object(V(v)->cell_area, "add-editable", G_CALLBACK(came), v, 0);
            g_signal_connect_object(V(v)->cell_area, "remove-editable", G_CALLBACK(went), v, 0);
        }
        return;
    case P_GTK_ICON_VIEW_SELECTION_MODE:
        if (V(v)->selection_mode != GTK_SELECTION_MULTIPLE && clear_but(v, -1))
            tell(v);
        return;
    case P_GTK_ICON_VIEW_TOOLTIP_COLUMN:
        g_signal_handlers_disconnect_by_func(v, tooltip, NULL);
        if (V(v)->tooltip_column >= 0)
            g_signal_connect(v, "query-tooltip", G_CALLBACK(tooltip), NULL);
        gtk_widget_set_has_tooltip(w, V(v)->tooltip_column >= 0);
        return;
    case P_GTK_ICON_VIEW_REORDERABLE:
        if (V(v)->reorderable) {
            GdkContentFormats *f = gdk_content_formats_new_for_gtype(GTK_TYPE_TREE_ROW_DATA);
            gtk_icon_view_enable_model_drag_source(v, GDK_BUTTON1_MASK, f, GDK_ACTION_MOVE);
            gtk_icon_view_enable_model_drag_dest(v, f, GDK_ACTION_MOVE);
            gdk_content_formats_unref(f);
        } else {
            gtk_icon_view_unset_model_drag_source(v);
            gtk_icon_view_unset_model_drag_dest(v);
        }
        return;
    case P_GTK_ICON_VIEW_ITEM_ORIENTATION:
        gtk_orientable_set_orientation(GTK_ORIENTABLE(AREA(v)), V(v)->item_orientation);
        own_cells(v);
        break;
    case P_GTK_ICON_VIEW_SPACING:
        g_object_set(AREA(v), "spacing", V(v)->spacing, NULL);
        break;
    case P_GTK_ICON_VIEW_PIXBUF_COLUMN:
    case P_GTK_ICON_VIEW_TEXT_COLUMN:
    case P_GTK_ICON_VIEW_MARKUP_COLUMN:
        own_cells(v);
        break;
    }
    forget_sizes(v);
}
static void css_changed(GtkWidget *w, GtkCssStyleChange *c) {
    forget_sizes(GTK_ICON_VIEW(w));
}
static void dispose(GObject *o) {
    GtkIconView *v = GTK_ICON_VIEW(o);
    leave(v);
    T(v)->source = NULL;
    T(v)->dest = NULL;
    g_clear_object(&T(v)->context);
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->dispose(o);
}
void gtk_icon_view__finalize(GtkIconView *v) {
    g_array_unref(T(v)->items);
    g_array_unref(T(v)->before);
    g_free(T(v));
}
void gtk_icon_view__init(GtkIconView *v) {
    GtkWidget *w = GTK_WIDGET(v);
    GtkIconViewFields *f = V(v);
    Icons *t = f->t = g_new0(Icons, 1);
    t->items = g_array_new(FALSE, TRUE, sizeof(Item));
    t->before = g_array_new(FALSE, FALSE, sizeof(gboolean));
    t->cursor = t->anchor = t->hover = t->pressed = t->drop = -1;
    f->columns = f->item_width = f->text_column = f->markup_column = f->pixbuf_column = f->tooltip_column = -1;
    f->row_spacing = f->column_spacing = f->margin = f->item_padding = 6;
    f->item_orientation = DOWN;
    f->selection_mode = GTK_SELECTION_SINGLE;
    gtk_widget_add_css_class(w, "view");
    gtk_widget_set_focusable(w, TRUE);
    gtk_widget_set_overflow(w, GTK_OVERFLOW_HIDDEN);
    GtkEventController *k = gtk_event_controller_key_new();
    g_signal_connect(k, "key-pressed", G_CALLBACK(key), v);
    gtk_widget_add_controller(w, k);
    GtkGesture *d = gtk_gesture_drag_new();
    g_signal_connect(d, "drag-begin", G_CALLBACK(pull_begin), v);
    g_signal_connect(d, "drag-update", G_CALLBACK(pull), v);
    g_signal_connect(d, "drag-end", G_CALLBACK(pull_end), v);
    gtk_widget_add_controller(w, GTK_EVENT_CONTROLLER(d));
    GtkGesture *g = gtk_gesture_click_new();
    g_signal_connect(g, "pressed", G_CALLBACK(pressed), v);
    g_signal_connect(g, "released", G_CALLBACK(released), v);
    gtk_widget_add_controller(w, GTK_EVENT_CONTROLLER(g));
    GtkEventController *m = gtk_event_controller_motion_new();
    g_signal_connect(m, "motion", G_CALLBACK(motion), v);
    g_signal_connect(m, "leave", G_CALLBACK(left), v);
    gtk_widget_add_controller(w, m);
    GtkEventController *c = gtk_event_controller_focus_new();
    g_signal_connect_swapped(c, "enter", G_CALLBACK(redraw), v);
    g_signal_connect_swapped(c, "leave", G_CALLBACK(redraw), v);
    gtk_widget_add_controller(w, c);
}
void gtk_icon_view__class_init(GtkWidgetClass *c) {
    GtkWidgetClass *w = c;
    GType t = G_TYPE_FROM_CLASS(c);
    G_OBJECT_CLASS(c)->dispose = dispose;
    w->measure = measure;
    w->get_request_mode = mode;
    w->size_allocate = allocate;
    w->snapshot = snapshot;
    w->css_changed = css_changed;
    g_signal_override_class_handler("move-cursor", t, G_CALLBACK(move_cursor));
    g_signal_override_class_handler("select-all", t, G_CALLBACK(gtk_icon_view_select_all));
    g_signal_override_class_handler("unselect-all", t, G_CALLBACK(gtk_icon_view_unselect_all));
    g_signal_override_class_handler("select-cursor-item", t, G_CALLBACK(select_cursor));
    g_signal_override_class_handler("toggle-cursor-item", t, G_CALLBACK(toggle_cursor));
    g_signal_override_class_handler("activate-cursor-item", t, G_CALLBACK(activate_cursor));
    gtk_widget_class_set_css_name(w, "iconview");
}
GtkWidget *gtk_icon_view_new_with_area(GtkCellArea *a) {
    return g_object_new(GTK_TYPE_ICON_VIEW, "cell-area", a, NULL);
}
GtkWidget *gtk_icon_view_new_with_model(GtkTreeModel *m) {
    return g_object_new(GTK_TYPE_ICON_VIEW, "model", m, NULL);
}
