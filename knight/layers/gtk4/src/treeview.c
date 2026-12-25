/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* GtkTreeView with its columns and selection.
 *
 * Rows that can be seen are nodes, those of closed ones aren't there. A flat list has
 * them from top to bottom, and is made again when it's needed after something came or
 * went. Heights are measured where one looks, and guessed elsewhere until there is time. */
#include "cells.h"
#include <math.h>
#include <string.h>

G_GNUC_BEGIN_IGNORE_DEPRECATIONS

#define V(v) GTK_TREE_VIEW_P(v)
#define C(c) GTK_TREE_VIEW_COLUMN_P(c)
#define SIDE 2 /* left and right of the cells of a column */
#define EXPANDER 18
#define EDGE 5 /* how near to its end a header changes the width */

typedef struct Node Node;
struct Node {
    Node *up;
    GPtrArray *in; /* while it is open */
    int at, flat;
    int height; /* or -1 */
    signed char parent; /* does it have rows? -1 if nobody asked */
    gboolean selected;
};
typedef struct KgTree {
    Node top;
    GPtrArray *flat;
    int *tops, room;
    gboolean flat_ok, tops_ok;
    int grain, header_h, wide, separator;
    GtkTreeModel *of;
    GtkTreeSortable *sorts; /* sorted by the headers in place of `of` */
    gulong ids[2];
    GList *columns;
    GtkWidget *header;
    GtkTreeSelection *selection;
    Node *cursor, *anchor, *hover, *pressed;
    GtkTreeViewColumn *focus;
    guint validate, resettle;
    gboolean quiet, sized;
    /* Editing */
    GtkWidget *edit;
    GtkTreeViewColumn *edit_column;
    Node *edit_row;
    GdkRectangle edit_at; /* from the row's top left corner */
    /* Go there as soon as there are places. */
    GtkTreeRowReference *go;
    GtkTreeViewColumn *go_column;
    gboolean go_align;
    float go_x, go_y;
    /* Widths by hand */
    GtkTreeViewColumn *resizing;
    int from_width;
    /* Search */
    GtkWidget *search;
    GtkEditable *entry;
    GtkTreeViewSearchEqualFunc equal;
    gpointer equal_data;
    GDestroyNotify equal_free;
    guint search_ends;
    /* Dragging */
    GtkDragSource *source;
    GtkEventController *dest;
    GtkTreeRowReference *dragged, *drop;
    GtkTreeViewDropPosition where;
    guint open_later;
    GtkTreeViewRowSeparatorFunc separates;
    gpointer separates_data;
    GDestroyNotify separates_free;
    GtkTreeViewColumnDropFunc column_drop;
    gpointer column_drop_data;
    GDestroyNotify column_drop_free;
} Tree;
#define T(v) (V(v)->t)

/* ---- Nodes ---- */

static void node_free(gpointer data) {
    Node *n = data;
    if (n->in)
        g_ptr_array_unref(n->in);
    g_free(n);
}
static Node *node_new(Node *up) {
    Node *n = g_new0(Node, 1);
    n->up = up;
    n->height = n->parent = -1;
    return n;
}
static guint count(const Node *n) {
    return n->in ? n->in->len : 0;
}
static void dirty(GtkTreeView *v) {
    T(v)->flat_ok = T(v)->tops_ok = FALSE;
}
static void flatten(Tree *t, Node *n) {
    for (guint i = 0; i < count(n); i++) {
        Node *c = n->in->pdata[i];
        c->at = i;
        c->flat = t->flat->len;
        g_ptr_array_add(t->flat, c);
        if (c->in)
            flatten(t, c);
    }
}
static GPtrArray *flat(GtkTreeView *v) {
    Tree *t = T(v);
    if (!t->flat_ok) {
        g_ptr_array_set_size(t->flat, 0);
        flatten(t, &t->top);
        t->flat_ok = TRUE;
    }
    return t->flat;
}
#define ROW(v, i) ((Node *) T(v)->flat->pdata[i])
static int height(GtkTreeView *v, const Node *n) {
    return n->height >= 0 ? n->height : T(v)->grain;
}
static const int *tops(GtkTreeView *v) {
    Tree *t = T(v);
    guint n = flat(v)->len;
    if (!t->tops_ok) {
        if ((int) n + 1 > t->room)
            t->tops = g_renew(int, t->tops, t->room = 2 * n + 8);
        t->tops[0] = 0;
        for (guint i = 0; i < n; i++)
            t->tops[i + 1] = t->tops[i] + height(v, ROW(v, i));
        t->tops_ok = TRUE;
    }
    return t->tops;
}
static int total(GtkTreeView *v) {
    return tops(v)[flat(v)->len];
}
static Node *node_at_y(GtkTreeView *v, int y) {
    const int *top = tops(v);
    int low = 0, high = flat(v)->len;
    if (y < 0 || y >= top[high])
        return NULL;
    while (high - low > 1) {
        int mid = (low + high) / 2;
        if (top[mid] <= y)
            low = mid;
        else
            high = mid;
    }
    return ROW(v, low);
}
static int top_of(GtkTreeView *v, Node *n) {
    return tops(v)[n->flat];
}
static int depth(const Node *n) {
    int d = -1;
    for (; n->up; n = n->up)
        d++;
    return d;
}
static GtkTreePath *node_path(GtkTreeView *v, Node *n) {
    GtkTreePath *p = gtk_tree_path_new();
    flat(v);
    for (; n->up; n = n->up)
        gtk_tree_path_prepend_index(p, n->at);
    return p;
}
/* The one at a path, if everything above is open */
static Node *node_of(GtkTreeView *v, GtkTreePath *p) {
    int d;
    const int *at = gtk_tree_path_get_indices_with_depth(p, &d);
    Node *n = &T(v)->top;
    for (int i = 0; n && i < d; i++)
        n = at[i] >= 0 && at[i] < (int) count(n) ? n->in->pdata[at[i]] : NULL;
    return n;
}
static gboolean node_iter(GtkTreeView *v, Node *n, GtkTreeIter *i) {
    GtkTreePath *p = node_path(v, n);
    gboolean there = T(v)->of && gtk_tree_model_get_iter(T(v)->of, i, p);
    gtk_tree_path_free(p);
    return there;
}
static gboolean has_rows(GtkTreeView *v, Node *n) {
    GtkTreeIter i;
    if (n->parent < 0)
        n->parent = node_iter(v, n, &i) && gtk_tree_model_iter_has_child(T(v)->of, &i);
    return n->parent;
}
static gboolean below(const Node *n, const Node *up) {
    for (; n; n = n->up)
        if (n == up)
            return TRUE;
    return FALSE;
}
static gboolean is_line(GtkTreeView *v, Node *n) {
    GtkTreeIter i;
    return T(v)->separates && node_iter(v, n, &i) && T(v)->separates(T(v)->of, &i, T(v)->separates_data);
}

static void redraw(GtkTreeView *v) {
    gtk_widget_queue_draw(GTK_WIDGET(v));
}
static void later(GtkTreeView *v);

/* ---- Columns ---- */

static GtkCellArea *column_area(GtkCellLayout *l) {
    GtkTreeViewColumn *c = GTK_TREE_VIEW_COLUMN(l);
    if (!C(c)->cell_area)
        gtk_tree_view_column__put_cell_area(c, gtk_cell_area_box_new());
    return C(c)->cell_area;
}
#define AREA(c) column_area(GTK_CELL_LAYOUT(c))
static GtkCellAreaContext *context(GtkTreeViewColumn *c) {
    if (!C(c)->context)
        C(c)->context = gtk_cell_area_create_context(AREA(c));
    return C(c)->context;
}
static GtkTreeViewColumn *first_shown(GtkTreeView *v) {
    for (GList *l = T(v)->columns; l; l = l->next)
        if (C(l->data)->visible)
            return l->data;
    return NULL;
}
static GtkTreeViewColumn *expander_column(GtkTreeView *v) {
    GtkTreeViewColumn *c = V(v)->expander_column;
    return c && C(c)->visible && g_list_find(T(v)->columns, c) ? c : first_shown(v);
}
static gboolean is_tree(GtkTreeView *v) {
    return T(v)->of && !(gtk_tree_model_get_flags(T(v)->of) & GTK_TREE_MODEL_LIST_ONLY);
}
/* Room before the cells */
static int indent(GtkTreeView *v, GtkTreeViewColumn *c, Node *n) {
    if (c != expander_column(v) || !is_tree(v))
        return 0;
    int d = depth(n);
    return d * V(v)->level_indentation + (V(v)->show_expanders ? (d + 1) * EXPANDER : 0);
}
static void column_changed_button(GtkTreeViewColumn *c);

void gtk_tree_view_column__init(GtkTreeViewColumn *c) {
    GtkTreeViewColumnFields *f = C(c);
    f->visible = TRUE;
    f->fixed_width = f->min_width = f->max_width = f->sort_column_id = -1;
    f->button = g_object_ref_sink(gtk_button_new());
    GtkWidget *box = gtk_box_new(ACROSS, 2);
    f->holder = gtk_box_new(ACROSS, 0);
    f->label = gtk_label_new("");
    f->arrow = gtk_image_new_from_icon_name("pan-down-symbolic");
    gtk_widget_add_css_class(f->arrow, "sort-indicator");
    gtk_widget_set_visible(f->arrow, FALSE);
    gtk_label_set_ellipsize(GTK_LABEL(f->label), PANGO_ELLIPSIZE_END);
    gtk_widget_set_hexpand(f->holder, TRUE);
    gtk_box_append(GTK_BOX(f->holder), f->label);
    gtk_box_append(GTK_BOX(box), f->holder);
    gtk_box_append(GTK_BOX(box), f->arrow);
    gtk_button_set_child(GTK_BUTTON(f->button), box);
    gtk_widget_set_focusable(f->button, FALSE);
    g_signal_connect_swapped(f->button, "clicked", G_CALLBACK(gtk_tree_view_column_clicked), c);
    column_changed_button(c);
}
static void column_dispose(GObject *o) {
    GtkTreeViewColumn *c = GTK_TREE_VIEW_COLUMN(o);
    if (C(c)->button) {
        g_signal_handlers_disconnect_by_data(C(c)->button, c);
        g_clear_object(&C(c)->button);
    }
    g_clear_object(&C(c)->context);
    G_OBJECT_CLASS(g_type_class_peek(G_TYPE_INITIALLY_UNOWNED))->dispose(o);
}
void gtk_tree_view_column__class_init(GInitiallyUnownedClass *k) {
    G_OBJECT_CLASS(k)->dispose = column_dispose;
}
void gtk_tree_view_column__cell_layout(GtkCellLayoutIface *f) {
    f->get_area = column_area;
}
static void column_changed_button(GtkTreeViewColumn *c) {
    GtkTreeViewColumnFields *f = C(c);
    GtkTreeView *v = f->view;
    gboolean can = v && V(v)->headers_clickable && f->clickable;
    if (!f->button)
        return;
    gtk_label_set_text(GTK_LABEL(f->label), f->title ? f->title : "");
    GtkWidget *now = f->widget ? f->widget : f->label, *old = gtk_widget_get_first_child(f->holder);
    if (now != old) {
        if (old == f->label)
            g_object_ref(old);
        if (old)
            gtk_box_remove(GTK_BOX(f->holder), old);
        gtk_box_append(GTK_BOX(f->holder), now);
    }
    gtk_widget_set_halign(f->holder, f->alignment < 0.33 ? GTK_ALIGN_FILL : f->alignment < 0.67 ? GTK_ALIGN_CENTER : GTK_ALIGN_END);
    gtk_image_set_from_icon_name(GTK_IMAGE(f->arrow),
                                 f->sort_order == GTK_SORT_ASCENDING ? "pan-down-symbolic" : "pan-up-symbolic");
    /* There is always room for the arrow of a column that can sort. */
    gtk_widget_set_visible(f->arrow, f->sort_indicator || f->sort_column_id >= 0);
    gtk_widget_set_opacity(f->arrow, f->sort_indicator ? 1 : 0);
    gtk_widget_set_can_target(f->button, can);
    gtk_widget_set_visible(f->button, f->visible);
}
void gtk_tree_view_column_queue_resize(GtkTreeViewColumn *c) {
    C(c)->wanted = C(c)->natural = 0;
    if (C(c)->context)
        gtk_cell_area_context_reset(C(c)->context);
    if (!C(c)->view)
        return;
    GtkTreeView *v = C(c)->view;
    for (guint i = 0; i < flat(v)->len; i++)
        ROW(v, i)->height = -1;
    T(v)->tops_ok = FALSE;
    gtk_widget_queue_resize(GTK_WIDGET(v));
    later(v);
}
static void sort_shown(GtkTreeSortable *m, GtkTreeViewColumn *c) {
    int id;
    GtkSortType order;
    gboolean mine = gtk_tree_sortable_get_sort_column_id(m, &id, &order) && id == C(c)->sort_column_id;
    if (C(c)->sort_column_id < 0)
        return;
    gtk_tree_view_column_set_sort_indicator(c, mine);
    if (mine)
        gtk_tree_view_column_set_sort_order(c, order);
}
static GtkTreeSortable *sorted_model(GtkTreeView *v) {
    return T(v)->sorts ? T(v)->sorts : GTK_IS_TREE_SORTABLE(T(v)->of) ? GTK_TREE_SORTABLE(T(v)->of) : NULL;
}
static void watch_sort(GtkTreeViewColumn *c) {
    if (C(c)->sortable)
        g_signal_handlers_disconnect_by_data(C(c)->sortable, c);
    g_clear_object(&C(c)->sortable);
    GtkTreeSortable *m = C(c)->view ? sorted_model(C(c)->view) : NULL;
    if (m && C(c)->sort_column_id >= 0) {
        C(c)->sortable = G_OBJECT(g_object_ref(m));
        g_signal_connect(C(c)->sortable, "sort-column-changed", G_CALLBACK(sort_shown), c);
        sort_shown(GTK_TREE_SORTABLE(C(c)->sortable), c);
    }
}
void gtk_tree_view_column__changed(GtkTreeViewColumn *c, int prop) {
    switch (prop) {
    case P_GTK_TREE_VIEW_COLUMN_WIDTH:
    case P_GTK_TREE_VIEW_COLUMN_X_OFFSET:
    case P_GTK_TREE_VIEW_COLUMN_CELL_AREA:
        return;
    case P_GTK_TREE_VIEW_COLUMN_SORT_COLUMN_ID:
        gtk_tree_view_column_set_clickable(c, C(c)->sort_column_id >= 0);
        if (C(c)->sort_column_id < 0)
            gtk_tree_view_column_set_sort_indicator(c, FALSE);
        watch_sort(c);
        break;
    case P_GTK_TREE_VIEW_COLUMN_SPACING:
        g_object_set(AREA(c), "spacing", C(c)->spacing, NULL);
        break;
    case P_GTK_TREE_VIEW_COLUMN_FIXED_WIDTH:
        C(c)->by_hand = 0;
        break;
    }
    column_changed_button(c);
    if (C(c)->view)
        gtk_widget_queue_resize(GTK_WIDGET(C(c)->view));
}
void gtk_tree_view_column_clicked(GtkTreeViewColumn *c) {
    GtkTreeView *v = C(c)->view;
    GtkTreeSortable *m = v ? sorted_model(v) : NULL;
    if (m && C(c)->sort_column_id >= 0) {
        int id;
        GtkSortType order;
        gboolean some = gtk_tree_sortable_get_sort_column_id(m, &id, &order);
        if (some && id == C(c)->sort_column_id) {
            if (order == GTK_SORT_ASCENDING)
                gtk_tree_sortable_set_sort_column_id(m, id, GTK_SORT_DESCENDING);
            else if (gtk_tree_sortable_has_default_sort_func(m))
                gtk_tree_sortable_set_sort_column_id(m, GTK_TREE_SORTABLE_DEFAULT_SORT_COLUMN_ID, GTK_SORT_ASCENDING);
            else
                gtk_tree_sortable_set_sort_column_id(m, id, GTK_SORT_ASCENDING);
        } else {
            gtk_tree_sortable_set_sort_column_id(m, C(c)->sort_column_id, GTK_SORT_ASCENDING);
        }
    }
    g_signal_emit_by_name(c, "clicked");
}
GtkTreeViewColumn *gtk_tree_view_column_new_with_area(GtkCellArea *a) {
    return g_object_new(GTK_TYPE_TREE_VIEW_COLUMN, "cell-area", a, NULL);
}
static void link_all(GtkTreeViewColumn *c, GtkCellRenderer *r, va_list ap) {
    for (const char *name; (name = va_arg(ap, const char *));)
        gtk_tree_view_column_add_attribute(c, r, name, va_arg(ap, int));
}
GtkTreeViewColumn *gtk_tree_view_column_new_with_attributes(const char *title, GtkCellRenderer *r, ...) {
    GtkTreeViewColumn *c = gtk_tree_view_column_new();
    va_list ap;
    gtk_tree_view_column_set_title(c, title);
    gtk_tree_view_column_pack_start(c, r, TRUE);
    va_start(ap, r);
    link_all(c, r, ap);
    va_end(ap);
    return c;
}
void gtk_tree_view_column_pack_start(GtkTreeViewColumn *c, GtkCellRenderer *r, gboolean expand) {
    gtk_cell_layout_pack_start(GTK_CELL_LAYOUT(c), r, expand);
}
void gtk_tree_view_column_pack_end(GtkTreeViewColumn *c, GtkCellRenderer *r, gboolean expand) {
    gtk_cell_layout_pack_end(GTK_CELL_LAYOUT(c), r, expand);
}
void gtk_tree_view_column_clear(GtkTreeViewColumn *c) {
    gtk_cell_layout_clear(GTK_CELL_LAYOUT(c));
}
void gtk_tree_view_column_add_attribute(GtkTreeViewColumn *c, GtkCellRenderer *r, const char *name, int column) {
    gtk_cell_layout_add_attribute(GTK_CELL_LAYOUT(c), r, name, column);
}
void gtk_tree_view_column_clear_attributes(GtkTreeViewColumn *c, GtkCellRenderer *r) {
    gtk_cell_layout_clear_attributes(GTK_CELL_LAYOUT(c), r);
}
void gtk_tree_view_column_set_attributes(GtkTreeViewColumn *c, GtkCellRenderer *r, ...) {
    va_list ap;
    gtk_tree_view_column_clear_attributes(c, r);
    va_start(ap, r);
    link_all(c, r, ap);
    va_end(ap);
}
void gtk_tree_view_column_set_cell_data_func(GtkTreeViewColumn *c, GtkCellRenderer *r, GtkTreeCellDataFunc f,
                                             gpointer data, GDestroyNotify free) {
    gtk_cell_layout_set_cell_data_func(GTK_CELL_LAYOUT(c), r, (GtkCellLayoutDataFunc) f, data, free);
}
void gtk_tree_view_column_cell_set_cell_data(GtkTreeViewColumn *c, GtkTreeModel *m, GtkTreeIter *i, gboolean expander,
                                             gboolean expanded) {
    if (m)
        gtk_cell_area_apply_attributes(AREA(c), m, i, expander, expanded);
}
void gtk_tree_view_column_cell_get_size(GtkTreeViewColumn *c, int *x, int *y, int *w, int *h) {
    GtkWidget *v = GTK_WIDGET(C(c)->view);
    int m = 0, n = 0;
    if (x)
        *x = 0;
    if (y)
        *y = 0;
    if (v)
        gtk_cell_area_get_preferred_width(AREA(c), context(c), v, &n, NULL);
    if (v)
        gtk_cell_area_get_preferred_height_for_width(AREA(c), context(c), v, MAX(n, C(c)->width), &m, NULL);
    if (w)
        *w = n;
    if (h)
        *h = m;
}
gboolean gtk_tree_view_column_cell_is_visible(GtkTreeViewColumn *c) {
    GList *l = gtk_cell_layout_get_cells(GTK_CELL_LAYOUT(c));
    gboolean yes = FALSE;
    for (GList *k = l; k; k = k->next)
        yes |= gtk_cell_renderer_get_visible(k->data);
    g_list_free(l);
    return yes;
}
gboolean gtk_tree_view_column_cell_get_position(GtkTreeViewColumn *c, GtkCellRenderer *r, int *x, int *w) {
    GdkRectangle in = {0, 0, C(c)->width - 2 * SIDE, 1}, out;
    if (!C(c)->view || !gtk_cell_area_has_renderer(AREA(c), r))
        return FALSE;
    gtk_cell_area_get_cell_allocation(AREA(c), context(c), GTK_WIDGET(C(c)->view), r, &in, &out);
    if (x)
        *x = out.x;
    if (w)
        *w = out.width;
    return TRUE;
}
void gtk_tree_view_column_focus_cell(GtkTreeViewColumn *c, GtkCellRenderer *r) {
    gtk_cell_area_set_focus_cell(AREA(c), r);
}
GtkWidget *gtk_tree_view_column_get_tree_view(GtkTreeViewColumn *c) {
    return (GtkWidget *) C(c)->view;
}
GtkWidget *gtk_tree_view_column_get_button(GtkTreeViewColumn *c) {
    return C(c)->button;
}

/* ---- Sizes ---- */

/* What a row wants. Columns learn how wide they are to be. */
static void apply(GtkTreeView *v, GtkTreeViewColumn *c, Node *n, GtkTreeIter *i) {
    gboolean e = c == expander_column(v) && is_tree(v);
    gtk_cell_area_apply_attributes(AREA(c), T(v)->of, i, e && has_rows(v, n), n->in != NULL);
}
static gboolean settle_row(GtkTreeView *v, Node *n) {
    GtkTreeIter i;
    GtkWidget *w = GTK_WIDGET(v);
    gboolean wider = FALSE;
    int high = is_tree(v) && V(v)->show_expanders ? EXPANDER : 0;
    if (!node_iter(v, n, &i))
        return FALSE;
    if (is_line(v, n)) {
        n->height = 9;
        return FALSE;
    }
    for (GList *l = T(v)->columns; l; l = l->next) {
        GtkTreeViewColumn *c = l->data;
        int m, k, h, in = indent(v, c, n) + 2 * SIDE;
        if (!C(c)->visible)
            continue;
        apply(v, c, n, &i);
        gtk_cell_area_get_preferred_width(AREA(c), context(c), w, &m, &k);
        if (m + in > C(c)->wanted)
            C(c)->wanted = m + in, wider = TRUE;
        if (k + in > C(c)->natural)
            C(c)->natural = k + in, wider = TRUE;
        if (gtk_cell_area_get_request_mode(AREA(c)) == GTK_SIZE_REQUEST_HEIGHT_FOR_WIDTH && C(c)->width > in)
            gtk_cell_area_get_preferred_height_for_width(AREA(c), context(c), w, C(c)->width - in, &h, NULL);
        else
            gtk_cell_area_get_preferred_height(AREA(c), context(c), w, &h, NULL);
        high = MAX(high, h);
    }
    n->height = high + T(v)->separator;
    return wider;
}
/* Measure these rows. True if something is not as it was. */
static gboolean settle(GtkTreeView *v, int from, int to) {
    Tree *t = T(v);
    gboolean other = FALSE;
    for (int i = from; i < to; i++) {
        Node *n = ROW(v, i);
        int old = height(v, n);
        if (n->height >= 0)
            continue;
        if (V(v)->fixed_height_mode && t->sized) {
            n->height = t->grain;
        } else {
            other |= settle_row(v, n);
            if (!t->sized && n->height >= 0) {
                /* The first says how high the others are, for now. */
                t->grain = n->height;
                t->sized = TRUE;
                t->tops_ok = FALSE;
            }
        }
        if (height(v, n) != old)
            t->tops_ok = FALSE, other = TRUE;
    }
    return other;
}
static gboolean validate(gpointer data) {
    GtkTreeView *v = data;
    Tree *t = T(v);
    gint64 until = g_get_monotonic_time() + 6000;
    guint n = flat(v)->len, i = 0;
    int seen = 0, y = V(v)->vadjustment ? gtk_adjustment_get_value(V(v)->vadjustment) : 0;
    Node *first = node_at_y(v, y);
    int above = first ? top_of(v, first) : 0;
    gboolean other = FALSE;
    while (i < n && ROW(v, i)->height >= 0)
        i++;
    while (i < n && (++seen % 16 || g_get_monotonic_time() < until)) {
        other |= settle(v, i, i + 1);
        do
            i++;
        while (i < n && ROW(v, i)->height >= 0);
    }
    /* What one looks at stays where it is. */
    if (first && V(v)->vadjustment && y > 0 && top_of(v, first) != above) {
        kg_set_scrolling(V(v)->vadjustment, total(v), gtk_adjustment_get_page_size(V(v)->vadjustment));
        gtk_adjustment_set_value(V(v)->vadjustment, y + top_of(v, first) - above);
    }
    if (other)
        gtk_widget_queue_resize(GTK_WIDGET(v));
    if (i < n)
        return G_SOURCE_CONTINUE;
    t->validate = 0;
    return G_SOURCE_REMOVE;
}
static void later(GtkTreeView *v) {
    if (!T(v)->validate)
        T(v)->validate = g_idle_add_full(G_PRIORITY_DEFAULT_IDLE + 10, validate, v, NULL);
}

static int least(GtkTreeView *v, GtkTreeViewColumn *c, gboolean natural) {
    GtkTreeViewColumnFields *f = C(c);
    int w = natural ? MAX(f->wanted, f->natural) : f->wanted;
    if (V(v)->headers_visible)
        w = MAX(w, kg_measure(f->button, ACROSS, -1, TRUE));
    if (f->by_hand > 0)
        w = f->by_hand;
    else if (f->fixed_width > 0)
        w = f->fixed_width;
    if (f->min_width >= 0)
        w = MAX(w, f->min_width);
    if (f->max_width >= 0)
        w = MIN(w, f->max_width);
    return MAX(w, 1);
}
static void measure(GtkWidget *w, GtkOrientation o, int f, int *min, int *nat, int *mb, int *nb) {
    GtkTreeView *v = GTK_TREE_VIEW(w);
    settle(v, 0, MIN(flat(v)->len, 64));
    if (o == ACROSS) {
        for (GList *l = T(v)->columns; l; l = l->next)
            if (C(l->data)->visible) {
                *min += least(v, l->data, FALSE);
                *nat += least(v, l->data, TRUE);
            }
        *nat = MAX(*min, *nat);
    } else {
        *min = *nat = total(v);
        if (V(v)->headers_visible)
            *min = *nat = *min + kg_measure(T(v)->header, DOWN, -1, FALSE);
    }
}
static void place_header(GtkWidget *w, int width, int height, int baseline) {
    GtkTreeView *v = kg_place_data(w);
    for (GList *l = T(v)->columns; l; l = l->next)
        if (C(l->data)->visible)
            kg_put_at(C(l->data)->button, C(l->data)->x_offset, 0, C(l->data)->width, height);
}
static void measure_header(GtkWidget *w, GtkOrientation o, int f, int *min, int *nat, int *mb, int *nb) {
    GtkTreeView *v = kg_place_data(w);
    for (GList *l = T(v)->columns; l; l = l->next)
        if (C(l->data)->visible) {
            int m = kg_measure(C(l->data)->button, o, -1, FALSE), n = kg_measure(C(l->data)->button, o, -1, TRUE);
            *min = o == ACROSS ? *min + m : MAX(*min, m);
            *nat = o == ACROSS ? *nat + n : MAX(*nat, n);
        }
}
static void widths(GtkTreeView *v, int width) {
    int sum = 0, expands = 0, x = 0;
    GtkTreeViewColumn *last = NULL;
    GList *l;
    for (l = T(v)->columns; l; l = l->next)
        if (C(l->data)->visible) {
            sum += C(l->data)->now = least(v, l->data, FALSE);
            expands += C(l->data)->expand;
            last = l->data;
        }
    int extra = MAX(0, width - sum);
    /* First what they'd like, then the rest for those that take it, or for the last one. */
    for (int all = 0; all < 2; all++)
        for (l = T(v)->columns; l && extra; l = l->next) {
            GtkTreeViewColumnFields *f = C(l->data);
            int more = f->visible && f->by_hand <= 0 && f->fixed_width <= 0 && (all || f->expand)
                       ? MIN(extra, least(v, l->data, TRUE) - f->now) : 0;
            if (more > 0)
                f->now += more, extra -= more;
        }
    for (l = T(v)->columns; l; l = l->next) {
        GtkTreeViewColumnFields *f = C(l->data);
        if (!f->visible)
            continue;
        if (extra > 0 && (expands ? f->expand : l->data == last)) {
            int more = expands ? extra / expands : extra;
            f->now += more;
            extra -= more, expands--;
        }
    }
    gboolean rtl = gtk_widget_get_direction(GTK_WIDGET(v)) == GTK_TEXT_DIR_RTL;
    for (l = rtl ? g_list_last(T(v)->columns) : T(v)->columns; l; l = rtl ? l->prev : l->next)
        if (C(l->data)->visible) {
            gtk_tree_view_column__put_x_offset(l->data, x);
            if (C(l->data)->now != C(l->data)->width) {
                gtk_tree_view_column__put_width(l->data, C(l->data)->now);
                if (gtk_cell_area_get_request_mode(AREA(l->data)) == GTK_SIZE_REQUEST_HEIGHT_FOR_WIDTH) {
                    for (guint i = 0; i < flat(v)->len; i++)
                        ROW(v, i)->height = -1;
                    T(v)->tops_ok = FALSE;
                    later(v);
                }
            }
            x += C(l->data)->now;
        }
    T(v)->wide = x;
}
static int scroll_x(GtkTreeView *v) {
    return V(v)->hadjustment ? gtk_adjustment_get_value(V(v)->hadjustment) : 0;
}
static int scroll_y(GtkTreeView *v) {
    return V(v)->vadjustment ? gtk_adjustment_get_value(V(v)->vadjustment) : 0;
}
static int page(GtkTreeView *v) {
    return MAX(0, gtk_widget_get_height(GTK_WIDGET(v)) - T(v)->header_h);
}
static void place_children(GtkTreeView *v) {
    Tree *t = T(v);
    int w = gtk_widget_get_width(GTK_WIDGET(v)), h = gtk_widget_get_height(GTK_WIDGET(v));
    if (gtk_widget_get_visible(t->header))
        kg_put_at(t->header, -scroll_x(v), 0, MAX(t->wide, w), t->header_h);
    if (t->edit) {
        int high = kg_measure(t->edit, DOWN, -1, FALSE), wide = kg_measure(t->edit, ACROSS, -1, FALSE);
        GdkRectangle r = t->edit_at;
        r.x += C(t->edit_column)->x_offset - scroll_x(v);
        r.y += top_of(v, t->edit_row) - scroll_y(v) + t->header_h;
        kg_put_at(t->edit, r.x, r.y - MAX(0, high - r.height) / 2, MAX(r.width, wide), MAX(r.height, high));
    }
    if (t->search && gtk_widget_get_visible(t->search)) {
        int sw = MIN(w, MAX(200, kg_measure(t->search, ACROSS, -1, TRUE))), sh = kg_measure(t->search, DOWN, -1, TRUE);
        kg_put_at(t->search, w - sw - 8, h - sh - 8, sw, sh);
    }
}
static void go(GtkTreeView *v);
static void allocate(GtkWidget *w, int width, int height, int baseline) {
    GtkTreeView *v = GTK_TREE_VIEW(w);
    Tree *t = T(v);
    t->header_h = V(v)->headers_visible && t->columns ? kg_measure(t->header, DOWN, -1, FALSE) : 0;
    if (t->go)
        go(v);
    for (int again = 0; again < 8; again++) {
        widths(v, width);
        Node *a = node_at_y(v, CLAMP(scroll_y(v), 0, MAX(0, total(v) - page(v)))), *b = node_at_y(v, scroll_y(v) + page(v));
        int from = a ? a->flat : 0, to = b ? b->flat + 1 : (int) flat(v)->len;
        if (!settle(v, from, MIN(to, from + page(v) / 8 + 2)))
            break;
    }
    t->quiet = TRUE;
    kg_set_scrolling(V(v)->hadjustment, MAX(t->wide, width), width);
    kg_set_scrolling(V(v)->vadjustment, total(v), page(v));
    t->quiet = FALSE;
    if (t->go) {
        go(v);
        g_clear_pointer(&t->go, gtk_tree_row_reference_free);
    }
    place_children(v);
    if (flat(v)->len)
        later(v);
}
static void moved(GtkAdjustment *a, GtkWidget *w) {
    if (!T(w)->quiet)
        gtk_widget_queue_allocate(w);
    redraw(GTK_TREE_VIEW(w));
}

/* ---- Places, for apps ---- */

static void cell_rect(GtkTreeView *v, Node *n, GtkTreeViewColumn *c, gboolean back, GdkRectangle *r) {
    *r = (GdkRectangle) {0};
    if (n && n->up) {
        flat(v);
        r->y = top_of(v, n) - scroll_y(v);
        r->height = height(v, n);
        if (!back)
            r->y += T(v)->separator / 2, r->height -= T(v)->separator;
    }
    if (c) {
        r->x = C(c)->x_offset - scroll_x(v);
        r->width = C(c)->width;
        if (!back) {
            int in = n && n->up ? indent(v, c, n) : 0;
            gboolean rtl = gtk_widget_get_direction(GTK_WIDGET(v)) == GTK_TEXT_DIR_RTL;
            r->x += SIDE + (rtl ? 0 : in);
            r->width -= 2 * SIDE + in;
        }
    }
}
void gtk_tree_view_get_cell_area(GtkTreeView *v, GtkTreePath *p, GtkTreeViewColumn *c, GdkRectangle *r) {
    cell_rect(v, p ? node_of(v, p) : NULL, c, FALSE, r);
}
void gtk_tree_view_get_background_area(GtkTreeView *v, GtkTreePath *p, GtkTreeViewColumn *c, GdkRectangle *r) {
    cell_rect(v, p ? node_of(v, p) : NULL, c, TRUE, r);
}
static GtkTreeViewColumn *column_at(GtkTreeView *v, int x) {
    for (GList *l = T(v)->columns; l; l = l->next)
        if (C(l->data)->visible && x >= C(l->data)->x_offset && x < C(l->data)->x_offset + C(l->data)->width)
            return l->data;
    return NULL;
}
gboolean gtk_tree_view_get_path_at_pos(GtkTreeView *v, int x, int y, GtkTreePath **p, GtkTreeViewColumn **column,
                                       int *cx, int *cy) {
    GtkTreeViewColumn *c = column_at(v, x + scroll_x(v));
    Node *n = y < 0 || y > page(v) ? NULL : node_at_y(v, y + scroll_y(v));
    GdkRectangle r;
    if (p)
        *p = NULL;
    if (column)
        *column = NULL;
    if (!n || !c)
        return FALSE;
    if (p)
        *p = node_path(v, n);
    if (column)
        *column = c;
    cell_rect(v, n, c, TRUE, &r);
    if (cx)
        *cx = x - r.x;
    if (cy)
        *cy = y - r.y;
    return TRUE;
}
gboolean gtk_tree_view_is_blank_at_pos(GtkTreeView *v, int x, int y, GtkTreePath **p, GtkTreeViewColumn **c, int *cx,
                                       int *cy) {
    GtkTreePath *own = NULL;
    GtkTreeViewColumn *column = NULL;
    GdkRectangle r, cell;
    GtkTreeIter i;
    if (!gtk_tree_view_get_path_at_pos(v, x, y, &own, &column, cx, cy))
        return TRUE;
    Node *n = node_of(v, own);
    cell_rect(v, n, column, FALSE, &r);
    if (p)
        *p = gtk_tree_path_copy(own);
    if (c)
        *c = column;
    gtk_tree_path_free(own);
    if (!node_iter(v, n, &i))
        return TRUE;
    apply(v, column, n, &i);
    GtkCellRenderer *at = gtk_cell_area_get_cell_at_position(AREA(column), context(column), GTK_WIDGET(v), &r, x, y, &cell);
    if (at)
        gtk_cell_renderer_get_aligned_area(at, GTK_WIDGET(v), 0, &cell, &r);
    return !at || x < r.x || y < r.y || x >= r.x + r.width || y >= r.y + r.height;
}
void gtk_tree_view_get_visible_rect(GtkTreeView *v, GdkRectangle *r) {
    *r = (GdkRectangle) {scroll_x(v), scroll_y(v), gtk_widget_get_width(GTK_WIDGET(v)), page(v)};
}
gboolean gtk_tree_view_get_visible_range(GtkTreeView *v, GtkTreePath **from, GtkTreePath **to) {
    if (!flat(v)->len)
        return FALSE;
    Node *a = node_at_y(v, scroll_y(v)), *b = node_at_y(v, scroll_y(v) + page(v) - 1);
    if (from)
        *from = node_path(v, a ? a : ROW(v, 0));
    if (to)
        *to = node_path(v, b ? b : ROW(v, flat(v)->len - 1));
    return TRUE;
}
#define CONVERT(from, to, dx, dy)                                                                                      \
    void gtk_tree_view_convert_##from##_to_##to##_coords(GtkTreeView *v, int x, int y, int *ox, int *oy) {             \
        if (ox)                                                                                                        \
            *ox = x + (dx);                                                                                            \
        if (oy)                                                                                                        \
            *oy = y + (dy);                                                                                            \
    }
CONVERT(widget, tree, scroll_x(v), scroll_y(v) - T(v)->header_h)
CONVERT(tree, widget, -scroll_x(v), T(v)->header_h - scroll_y(v))
CONVERT(widget, bin_window, 0, -T(v)->header_h)
CONVERT(bin_window, widget, 0, T(v)->header_h)
CONVERT(tree, bin_window, -scroll_x(v), -scroll_y(v))
CONVERT(bin_window, tree, scroll_x(v), scroll_y(v))

/* ---- Scrolling ---- */

static void go(GtkTreeView *v) {
    Tree *t = T(v);
    GtkTreePath *p = t->go ? gtk_tree_row_reference_get_path(t->go) : NULL;
    Node *n = p ? node_of(v, p) : NULL;
    gtk_tree_path_free(p);
    if (n && n->up && V(v)->vadjustment) {
        GtkAdjustment *a = V(v)->vadjustment;
        flat(v);
        settle(v, MAX(0, n->flat - 40), MIN((int) flat(v)->len, n->flat + 40));
        int y = top_of(v, n), h = height(v, n), size = page(v), now = scroll_y(v);
        if (t->go_align)
            now = y - t->go_y * (size - h);
        else if (y < now || h > size)
            now = y;
        else if (y + h > now + size)
            now = y + h - size;
        gtk_adjustment_configure(a, now, 0, MAX(total(v), size), size * 0.1, size * 0.9, size);
    }
    if (t->go_column && g_list_find(t->columns, t->go_column) && V(v)->hadjustment) {
        int x = C(t->go_column)->x_offset, w = C(t->go_column)->width, size = gtk_widget_get_width(GTK_WIDGET(v));
        int now = scroll_x(v);
        if (t->go_align)
            now = x - t->go_x * (size - w);
        else if (x < now || w > size)
            now = x;
        else if (x + w > now + size)
            now = x + w - size;
        gtk_adjustment_set_value(V(v)->hadjustment, now);
    }
}
void gtk_tree_view_scroll_to_cell(GtkTreeView *v, GtkTreePath *p, GtkTreeViewColumn *c, gboolean align, float y, float x) {
    Tree *t = T(v);
    g_clear_pointer(&t->go, gtk_tree_row_reference_free);
    if (p && t->of)
        t->go = gtk_tree_row_reference_new(t->of, p);
    t->go_column = c;
    t->go_align = align;
    t->go_x = x, t->go_y = y;
    gtk_widget_queue_allocate(GTK_WIDGET(v));
}
void gtk_tree_view_scroll_to_point(GtkTreeView *v, int x, int y) {
    if (x >= 0 && V(v)->hadjustment)
        gtk_adjustment_set_value(V(v)->hadjustment, x);
    if (y >= 0 && V(v)->vadjustment)
        gtk_adjustment_set_value(V(v)->vadjustment, y);
}
static void show_row(GtkTreeView *v, Node *n) {
    GtkTreePath *p = node_path(v, n);
    gtk_tree_view_scroll_to_cell(v, p, NULL, FALSE, 0, 0);
    gtk_tree_path_free(p);
}

/* ---- Drawing ---- */

static void named(GtkWidget *w, const char *name, double alpha, GdkRGBA *c) {
    if (!gtk_style_context_lookup_color(gtk_widget_get_style_context(w), name, c))
        gtk_widget_get_color(w, c);
    c->alpha *= alpha;
}
/* From each row to the ones that are in it */
static void draw_branches(GtkTreeView *v, GtkSnapshot *g, Node *n, int x, int y, int h, gboolean rtl) {
    int unit = EXPANDER + V(v)->level_indentation, d = depth(n);
    GdkRGBA c;
    gtk_widget_get_color(GTK_WIDGET(v), &c);
    c.alpha *= 0.3;
    for (int k = d; k > 0; k--, n = n->up) {
        int at = (k - 1) * unit + EXPANDER / 2;
        gboolean more = n->at + 1 < (int) n->up->in->len, own = k == d;
        if (more || own)
            gtk_snapshot_append_color(g, &c, &GRAPHENE_RECT_INIT(rtl ? x - at - 1 : x + at, y, 1, more ? h : h / 2 + 1));
        if (own)
            gtk_snapshot_append_color(g, &c, &GRAPHENE_RECT_INIT(rtl ? x - at - unit / 2 : x + at + 1, y + h / 2, unit / 2 - 1, 1));
    }
}
static void draw_row(GtkTreeView *v, GtkSnapshot *g, Node *n, int y, int width, gboolean plain) {
    GtkWidget *w = GTK_WIDGET(v);
    Tree *t = T(v);
    GtkTreeIter i;
    GdkRGBA c;
    int h = height(v, n);
    GtkCellRendererState s = 0;
    gboolean rtl = gtk_widget_get_direction(w) == GTK_TEXT_DIR_RTL, here = gtk_widget_has_focus(w);
    if (!node_iter(v, n, &i))
        return;
    if (is_line(v, n)) {
        gtk_widget_get_color(w, &c);
        c.alpha *= 0.15;
        gtk_snapshot_append_color(g, &c, &GRAPHENE_RECT_INIT(6, y + h / 2, width - 12, 1));
        return;
    }
    if (n->selected && !plain) {
        s |= GTK_CELL_RENDERER_SELECTED;
        named(w, "accent_bg_color", here || !gtk_widget_get_focusable(w) ? 0.4 : 0.28, &c);
        gtk_snapshot_append_color(g, &c, &GRAPHENE_RECT_INIT(0, y, width, h));
    } else if (n == t->hover && !plain) {
        s |= GTK_CELL_RENDERER_PRELIT;
        gtk_widget_get_color(w, &c);
        c.alpha *= 0.05;
        gtk_snapshot_append_color(g, &c, &GRAPHENE_RECT_INIT(0, y, width, h));
    }
    for (GList *l = t->columns; l; l = l->next) {
        GtkTreeViewColumn *col = l->data;
        int x = C(col)->x_offset, wide = C(col)->width, in = indent(v, col, n);
        GtkCellRendererState cs = s;
        if (!C(col)->visible || !wide)
            continue;
        apply(v, col, n, &i);
        GdkRectangle back = {x, y, wide, h};
        GdkRectangle cell = {x + SIDE + (rtl ? 0 : in), y + t->separator / 2, wide - 2 * SIDE - in, h - t->separator};
        if (C(col)->sort_indicator)
            cs |= GTK_CELL_RENDERER_SORTED;
        if (has_rows(v, n))
            cs |= GTK_CELL_RENDERER_EXPANDABLE | (n->in ? GTK_CELL_RENDERER_EXPANDED : 0);
        gtk_snapshot_push_clip(g, &GRAPHENE_RECT_INIT(x, y, wide, h));
        gboolean focus = here && n == t->cursor && col == t->focus && !plain;
        gtk_cell_area_snapshot(AREA(col), context(col), w, g, &back, &cell, cs, focus);
        if (in && V(v)->show_expanders && has_rows(v, n)) {
            GdkPaintable *p = kg_icon(w, n->in ? "pan-down-symbolic" : rtl ? "pan-start-symbolic" : "pan-end-symbolic", 16);
            int ex = rtl ? x + wide - SIDE - in + 1 : x + SIDE + in - EXPANDER + 1;
            if (p)
                kg_draw_paintable(w, p, g, ex, y + (h - 16) / 2, 16, 16);
            g_clear_object(&p);
        }
        if (in && V(v)->enable_tree_lines && V(v)->show_expanders)
            draw_branches(v, g, n, rtl ? x + wide - SIDE : x + SIDE, y, h, rtl);
        gtk_snapshot_pop(g);
        if (V(v)->enable_grid_lines & GTK_TREE_VIEW_GRID_LINES_VERTICAL && l->next) {
            gtk_widget_get_color(w, &c);
            c.alpha *= 0.12;
            gtk_snapshot_append_color(g, &c, &GRAPHENE_RECT_INIT(x + wide - 1, y, 1, h));
        }
    }
    if (V(v)->enable_grid_lines & GTK_TREE_VIEW_GRID_LINES_HORIZONTAL) {
        gtk_widget_get_color(w, &c);
        c.alpha *= 0.12;
        gtk_snapshot_append_color(g, &c, &GRAPHENE_RECT_INIT(0, y + h - 1, width, 1));
    }
    if (here && n == t->cursor && !plain && gtk_window_get_focus_visible(GTK_WINDOW(gtk_widget_get_root(w)))) {
        GskRoundedRect r;
        named(w, "accent_bg_color", 0.8, &c);
        gsk_rounded_rect_init_from_rect(&r, &GRAPHENE_RECT_INIT(1, y, width - 2, h), 3);
        gtk_snapshot_append_border(g, &r, (float[]) {1, 1, 1, 1}, (GdkRGBA[]) {c, c, c, c});
    }
}
static void snapshot(GtkWidget *w, GtkSnapshot *g) {
    GtkTreeView *v = GTK_TREE_VIEW(w);
    Tree *t = T(v);
    int y = scroll_y(v), x = scroll_x(v), width = MAX(gtk_widget_get_width(w), t->wide), n = flat(v)->len;
    const int *top = tops(v);
    Node *first = node_at_y(v, y);
    gtk_snapshot_push_clip(g, &GRAPHENE_RECT_INIT(0, t->header_h, gtk_widget_get_width(w), page(v)));
    gtk_snapshot_save(g);
    gtk_snapshot_translate(g, &GRAPHENE_POINT_INIT(-x, t->header_h - y));
    for (int i = first ? first->flat : n; i < n && top[i] < y + page(v); i++) {
        draw_row(v, g, ROW(v, i), top[i], width, FALSE);
        /* Someone may change things while the cells are asked. */
        n = flat(v)->len;
        top = tops(v);
    }
    GtkTreePath *p = t->drop ? gtk_tree_row_reference_get_path(t->drop) : NULL;
    Node *drop = p ? node_of(v, p) : NULL;
    gtk_tree_path_free(p);
    if (drop && drop->up) {
        GdkRGBA c;
        int dy = top_of(v, drop), h = height(v, drop);
        named(w, "accent_bg_color", 1, &c);
        if (t->where == GTK_TREE_VIEW_DROP_BEFORE || t->where == GTK_TREE_VIEW_DROP_AFTER) {
            int at = t->where == GTK_TREE_VIEW_DROP_AFTER ? dy + h : dy;
            gtk_snapshot_append_color(g, &c, &GRAPHENE_RECT_INIT(0, MAX(at - 1, 0), width, 2));
        } else {
            GskRoundedRect r;
            gsk_rounded_rect_init_from_rect(&r, &GRAPHENE_RECT_INIT(1, dy, width - 2, h), 3);
            gtk_snapshot_append_border(g, &r, (float[]) {2, 2, 2, 2}, (GdkRGBA[]) {c, c, c, c});
        }
    }
    gtk_snapshot_restore(g);
    if (t->edit)
        gtk_widget_snapshot_child(w, t->edit, g);
    gtk_snapshot_pop(g);
    if (gtk_widget_get_visible(t->header))
        gtk_widget_snapshot_child(w, t->header, g);
    if (t->search && gtk_widget_get_visible(t->search))
        gtk_widget_snapshot_child(w, t->search, g);
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        gtk_widget_snapshot_child(w, c, g);
}
GdkPaintable *gtk_tree_view_create_row_drag_icon(GtkTreeView *v, GtkTreePath *p) {
    Node *n = node_of(v, p);
    if (!n || !n->up)
        return NULL;
    GtkSnapshot *g = gtk_snapshot_new();
    int w = MIN(T(v)->wide, gtk_widget_get_width(GTK_WIDGET(v))), h = height(v, n);
    GdkRGBA c;
    named(GTK_WIDGET(v), "view_bg_color", 1, &c);
    gtk_snapshot_append_color(g, &c, &GRAPHENE_RECT_INIT(0, 0, w, h));
    draw_row(v, g, n, 0, w, TRUE);
    return gtk_snapshot_free_to_paintable(g, &GRAPHENE_SIZE_INIT(w, h));
}

/* ---- GtkTreeSelection ---- */

#define S(s) GTK_TREE_SELECTION_P(s)

static void tell(GtkTreeSelection *s) {
    g_signal_emit_by_name(s, "changed");
}
static gboolean may(GtkTreeView *v, Node *n) {
    GtkTreeSelection *s = T(v)->selection;
    if (is_line(v, n))
        return FALSE;
    if (!S(s)->func)
        return TRUE;
    GtkTreePath *p = node_path(v, n);
    gboolean yes = S(s)->func(s, T(v)->of, p, n->selected, S(s)->data);
    gtk_tree_path_free(p);
    return yes;
}
static gboolean put(GtkTreeView *v, Node *n, gboolean on) {
    if (n->selected == on || !may(v, n))
        return FALSE;
    n->selected = on;
    redraw(v);
    return TRUE;
}
static gboolean clear_but(GtkTreeView *v, Node *but) {
    gboolean other = FALSE;
    GPtrArray *f = flat(v);
    for (guint i = 0; i < f->len; i++) {
        Node *n = f->pdata[i];
        if (n->selected && n != but)
            other |= put(v, n, FALSE);
    }
    return other;
}
static gboolean only(GtkTreeView *v, Node *n) {
    /* If the new one isn't allowed, the old one stays. */
    if (!n->selected && !may(v, n))
        return FALSE;
    gboolean other = clear_but(v, n);
    if (!n->selected) {
        n->selected = other = TRUE;
        redraw(v);
    }
    return other;
}
static gboolean range(GtkTreeView *v, Node *a, Node *b, gboolean on) {
    gboolean other = FALSE;
    GPtrArray *f = flat(v);
    int from = MIN(a->flat, b->flat), to = MAX(a->flat, b->flat);
    for (int i = from; i <= to; i++)
        other |= put(v, f->pdata[i], on);
    return other;
}
static Node *selected_one(GtkTreeView *v) {
    GPtrArray *f = flat(v);
    for (guint i = 0; i < f->len; i++)
        if (ROW(v, i)->selected)
            return ROW(v, i);
    return NULL;
}
void gtk_tree_selection__init(GtkTreeSelection *s) {
    S(s)->mode = GTK_SELECTION_SINGLE;
}
void gtk_tree_selection__finalize(GtkTreeSelection *s) {
    if (S(s)->free)
        S(s)->free(S(s)->data);
}
void gtk_tree_selection__changed(GtkTreeSelection *s, int prop) {
    GtkTreeView *v = S(s)->view;
    if (!v)
        return;
    if (S(s)->mode == GTK_SELECTION_NONE) {
        if (clear_but(v, NULL))
            tell(s);
    } else if (S(s)->mode != GTK_SELECTION_MULTIPLE) {
        Node *n = selected_one(v);
        if (n && clear_but(v, n))
            tell(s);
    }
}
void gtk_tree_selection_set_select_function(GtkTreeSelection *s, GtkTreeSelectionFunc f, gpointer data, GDestroyNotify free) {
    if (S(s)->free)
        S(s)->free(S(s)->data);
    S(s)->func = f;
    S(s)->data = data;
    S(s)->free = free;
}
GtkTreeSelectionFunc gtk_tree_selection_get_select_function(GtkTreeSelection *s) {
    return S(s)->func;
}
gpointer gtk_tree_selection_get_user_data(GtkTreeSelection *s) {
    return S(s)->data;
}
GtkTreeView *gtk_tree_selection_get_tree_view(GtkTreeSelection *s) {
    return S(s)->view;
}
gboolean gtk_tree_selection_get_selected(GtkTreeSelection *s, GtkTreeModel **m, GtkTreeIter *i) {
    g_return_val_if_fail(S(s)->mode != GTK_SELECTION_MULTIPLE, FALSE);
    if (i)
        memset(i, 0, sizeof *i);
    if (!S(s)->view)
        return FALSE;
    if (m)
        *m = T(S(s)->view)->of;
    Node *n = selected_one(S(s)->view);
    GtkTreeIter own;
    return n && node_iter(S(s)->view, n, i ? i : &own);
}
GList *gtk_tree_selection_get_selected_rows(GtkTreeSelection *s, GtkTreeModel **m) {
    GtkTreeView *v = S(s)->view;
    GList *all = NULL;
    if (!v)
        return NULL;
    if (m)
        *m = T(v)->of;
    for (guint i = 0; i < flat(v)->len; i++)
        if (ROW(v, i)->selected)
            all = g_list_prepend(all, node_path(v, ROW(v, i)));
    return g_list_reverse(all);
}
int gtk_tree_selection_count_selected_rows(GtkTreeSelection *s) {
    int n = 0;
    for (guint i = 0; S(s)->view && i < flat(S(s)->view)->len; i++)
        n += ROW(S(s)->view, i)->selected;
    return n;
}
void gtk_tree_selection_selected_foreach(GtkTreeSelection *s, GtkTreeSelectionForeachFunc f, gpointer data) {
    GtkTreeModel *m = NULL;
    GList *all = gtk_tree_selection_get_selected_rows(s, &m);
    for (GList *l = all; l; l = l->next) {
        GtkTreeIter i;
        if (gtk_tree_model_get_iter(m, &i, l->data))
            f(m, l->data, &i, data);
    }
    g_list_free_full(all, (GDestroyNotify) gtk_tree_path_free);
}
void gtk_tree_selection_select_path(GtkTreeSelection *s, GtkTreePath *p) {
    GtkTreeView *v = S(s)->view;
    Node *n = v ? node_of(v, p) : NULL;
    if (!n || !n->up || S(s)->mode == GTK_SELECTION_NONE || n->selected)
        return;
    if (S(s)->mode == GTK_SELECTION_MULTIPLE ? put(v, n, TRUE) : only(v, n)) {
        T(v)->anchor = n;
        tell(s);
    }
}
void gtk_tree_selection_unselect_path(GtkTreeSelection *s, GtkTreePath *p) {
    GtkTreeView *v = S(s)->view;
    Node *n = v ? node_of(v, p) : NULL;
    if (n && n->up && put(v, n, FALSE))
        tell(s);
}
gboolean gtk_tree_selection_path_is_selected(GtkTreeSelection *s, GtkTreePath *p) {
    Node *n = S(s)->view ? node_of(S(s)->view, p) : NULL;
    return n && n->selected;
}
static GtkTreePath *path_of(GtkTreeSelection *s, GtkTreeIter *i) {
    return S(s)->view && T(S(s)->view)->of ? gtk_tree_model_get_path(T(S(s)->view)->of, i) : NULL;
}
void gtk_tree_selection_select_iter(GtkTreeSelection *s, GtkTreeIter *i) {
    GtkTreePath *p = path_of(s, i);
    if (p)
        gtk_tree_selection_select_path(s, p);
    gtk_tree_path_free(p);
}
void gtk_tree_selection_unselect_iter(GtkTreeSelection *s, GtkTreeIter *i) {
    GtkTreePath *p = path_of(s, i);
    if (p)
        gtk_tree_selection_unselect_path(s, p);
    gtk_tree_path_free(p);
}
gboolean gtk_tree_selection_iter_is_selected(GtkTreeSelection *s, GtkTreeIter *i) {
    GtkTreePath *p = path_of(s, i);
    gboolean yes = p && gtk_tree_selection_path_is_selected(s, p);
    gtk_tree_path_free(p);
    return yes;
}
void gtk_tree_selection_select_all(GtkTreeSelection *s) {
    GtkTreeView *v = S(s)->view;
    g_return_if_fail(S(s)->mode == GTK_SELECTION_MULTIPLE);
    if (v && flat(v)->len && range(v, ROW(v, 0), ROW(v, flat(v)->len - 1), TRUE))
        tell(s);
}
void gtk_tree_selection_unselect_all(GtkTreeSelection *s) {
    if (S(s)->view && clear_but(S(s)->view, NULL))
        tell(s);
}
static void select_range(GtkTreeSelection *s, GtkTreePath *a, GtkTreePath *b, gboolean on) {
    GtkTreeView *v = S(s)->view;
    Node *x = v ? node_of(v, a) : NULL, *y = v ? node_of(v, b) : NULL;
    if (x && y && x->up && y->up && flat(v) && range(v, x, y, on))
        tell(s);
}
void gtk_tree_selection_select_range(GtkTreeSelection *s, GtkTreePath *a, GtkTreePath *b) {
    select_range(s, a, b, TRUE);
}
void gtk_tree_selection_unselect_range(GtkTreeSelection *s, GtkTreePath *a, GtkTreePath *b) {
    select_range(s, a, b, FALSE);
}
GtkTreeSelection *gtk_tree_view_get_selection(GtkTreeView *v) {
    return T(v)->selection;
}

/* ---- Opening and closing ---- */

static void stop_editing(GtkTreeView *v, gboolean canceled) {
    if (T(v)->edit)
        gtk_cell_area_stop_editing(AREA(T(v)->edit_column), canceled);
}
static void fill(GtkTreeView *v, Node *n) {
    GtkTreeIter i;
    int rows = 0;
    if (!T(v)->of)
        return;
    if (!n->up)
        rows = gtk_tree_model_iter_n_children(T(v)->of, NULL);
    else if (node_iter(v, n, &i))
        rows = gtk_tree_model_iter_n_children(T(v)->of, &i);
    n->in = g_ptr_array_new_full(rows, node_free);
    for (int k = 0; k < rows; k++)
        g_ptr_array_add(n->in, node_new(n));
    dirty(v);
}
/* These aren't there any more. */
static void forget(GtkTreeView *v, Node *n, Node *instead) {
    Tree *t = T(v);
    if (t->edit && below(t->edit_row, n))
        stop_editing(v, TRUE);
    if (below(t->cursor, n))
        t->cursor = instead;
    if (below(t->anchor, n))
        t->anchor = instead;
    if (below(t->hover, n))
        t->hover = NULL;
    if (below(t->pressed, n))
        t->pressed = NULL;
}
static gboolean any_selected(const Node *n) {
    if (n->selected)
        return TRUE;
    for (guint i = 0; i < count(n); i++)
        if (any_selected(n->in->pdata[i]))
            return TRUE;
    return FALSE;
}
static void resized(GtkTreeView *v) {
    dirty(v);
    gtk_widget_queue_resize(GTK_WIDGET(v));
    later(v);
}
static gboolean open_row(GtkTreeView *v, Node *n, gboolean all) {
    GtkTreeIter i;
    gboolean stop = FALSE, did = FALSE;
    if (!has_rows(v, n))
        return FALSE;
    if (!n->in) {
        GtkTreePath *p = node_path(v, n);
        if (!node_iter(v, n, &i)) {
            gtk_tree_path_free(p);
            return FALSE;
        }
        g_signal_emit_by_name(v, "test-expand-row", &i, p, &stop);
        /* The app may have filled the row just now, or taken it away. */
        n = node_of(v, p);
        if (stop || !n || !has_rows(v, n)) {
            gtk_tree_path_free(p);
            return FALSE;
        }
        fill(v, n);
        resized(v);
        did = TRUE;
        if (node_iter(v, n, &i))
            g_signal_emit_by_name(v, "row-expanded", &i, p);
        n = node_of(v, p);
        gtk_tree_path_free(p);
    }
    for (guint k = 0; all && n && k < count(n); k++)
        did |= open_row(v, n->in->pdata[k], TRUE);
    return did;
}
static gboolean close_row(GtkTreeView *v, Node *n) {
    GtkTreeIter i;
    gboolean stop = FALSE;
    if (!n->in)
        return FALSE;
    GtkTreePath *p = node_path(v, n);
    node_iter(v, n, &i);
    g_signal_emit_by_name(v, "test-collapse-row", &i, p, &stop);
    if (stop) {
        gtk_tree_path_free(p);
        return FALSE;
    }
    gboolean some = FALSE;
    for (guint k = 0; k < count(n); k++) {
        some |= any_selected(n->in->pdata[k]);
        forget(v, n->in->pdata[k], n);
    }
    g_clear_pointer(&n->in, g_ptr_array_unref);
    resized(v);
    g_signal_emit_by_name(v, "row-collapsed", &i, p);
    if (some)
        tell(T(v)->selection);
    gtk_tree_path_free(p);
    return TRUE;
}
gboolean gtk_tree_view_expand_row(GtkTreeView *v, GtkTreePath *p, gboolean all) {
    Node *n = node_of(v, p);
    return n && n->up && open_row(v, n, all);
}
gboolean gtk_tree_view_collapse_row(GtkTreeView *v, GtkTreePath *p) {
    Node *n = node_of(v, p);
    return n && n->up && close_row(v, n);
}
void gtk_tree_view_expand_to_path(GtkTreeView *v, GtkTreePath *p) {
    int d;
    const int *at = gtk_tree_path_get_indices_with_depth(p, &d);
    GtkTreePath *q = gtk_tree_path_new();
    for (int i = 0; i < d; i++) {
        gtk_tree_path_append_index(q, at[i]);
        gtk_tree_view_expand_row(v, q, FALSE);
    }
    gtk_tree_path_free(q);
}
void gtk_tree_view_expand_all(GtkTreeView *v) {
    for (guint i = 0; i < count(&T(v)->top); i++)
        open_row(v, T(v)->top.in->pdata[i], TRUE);
}
void gtk_tree_view_collapse_all(GtkTreeView *v) {
    for (guint i = 0; i < count(&T(v)->top); i++)
        close_row(v, T(v)->top.in->pdata[i]);
}
gboolean gtk_tree_view_row_expanded(GtkTreeView *v, GtkTreePath *p) {
    Node *n = node_of(v, p);
    return n && n->up && n->in;
}
static void map(GtkTreeView *v, Node *n, GtkTreeViewMappingFunc f, gpointer data) {
    for (guint i = 0; i < count(n); i++) {
        Node *c = n->in->pdata[i];
        if (!c->in)
            continue;
        GtkTreePath *p = node_path(v, c);
        f(v, p, data);
        gtk_tree_path_free(p);
        map(v, c, f, data);
    }
}
void gtk_tree_view_map_expanded_rows(GtkTreeView *v, GtkTreeViewMappingFunc f, gpointer data) {
    map(v, &T(v)->top, f, data);
}

/* ---- What the model says ---- */

static Node *above(GtkTreeView *v, GtkTreePath *p, int *at) {
    GtkTreePath *q = gtk_tree_path_copy(p);
    *at = gtk_tree_path_get_indices(p)[gtk_tree_path_get_depth(p) - 1];
    gtk_tree_path_up(q);
    Node *n = node_of(v, q);
    gtk_tree_path_free(q);
    return n;
}
static void row_changed(GtkTreeModel *m, GtkTreePath *p, GtkTreeIter *i, GtkTreeView *v) {
    Node *n = node_of(v, p);
    if (!n || !n->up)
        return;
    int old = height(v, n);
    if (V(v)->fixed_height_mode || (T(v)->sized && !settle_row(v, n) && height(v, n) == old)) {
        redraw(v);
        return;
    }
    T(v)->tops_ok = FALSE;
    gtk_widget_queue_resize(GTK_WIDGET(v));
}
static void row_inserted(GtkTreeModel *m, GtkTreePath *p, GtkTreeIter *i, GtkTreeView *v) {
    int at;
    Node *up = above(v, p, &at);
    if (!up)
        return;
    up->parent = 1;
    if (up->up && !up->in) {
        redraw(v);
        return;
    }
    if (!up->in)
        up->in = g_ptr_array_new_with_free_func(node_free);
    if (at <= (int) up->in->len)
        g_ptr_array_insert(up->in, at, node_new(up));
    resized(v);
}
static void row_toggled(GtkTreeModel *m, GtkTreePath *p, GtkTreeIter *i, GtkTreeView *v) {
    Node *n = node_of(v, p);
    if (!n || !n->up)
        return;
    n->parent = gtk_tree_model_iter_has_child(m, i);
    if (!n->parent && n->in) {
        for (guint k = 0; k < count(n); k++)
            forget(v, n->in->pdata[k], n);
        g_clear_pointer(&n->in, g_ptr_array_unref);
        resized(v);
    }
    redraw(v);
}
static void row_deleted(GtkTreeModel *m, GtkTreePath *p, GtkTreeView *v) {
    int at;
    Node *up = above(v, p, &at);
    if (!up || at >= (int) count(up)) {
        if (up)
            up->parent = -1;
        return;
    }
    Node *n = up->in->pdata[at], *next = NULL;
    /* The cursor goes to the next one, or to the one before. */
    if (at + 1 < (int) count(up))
        next = up->in->pdata[at + 1];
    else if (at)
        next = up->in->pdata[at - 1];
    else if (up->up)
        next = up;
    gboolean some = any_selected(n), was = below(T(v)->cursor, n);
    forget(v, n, next);
    g_ptr_array_remove_index(up->in, at);
    if (!up->in->len) {
        up->parent = -1;
        if (up->up)
            g_clear_pointer(&up->in, g_ptr_array_unref);
    }
    resized(v);
    if (some)
        tell(T(v)->selection);
    if (was)
        g_signal_emit_by_name(v, "cursor-changed");
}
static void rows_reordered(GtkTreeModel *m, GtkTreePath *p, GtkTreeIter *i, int *order, GtkTreeView *v) {
    Node *n = node_of(v, p);
    if (!n || count(n) < 2)
        return;
    gpointer *old = g_memdup2(n->in->pdata, sizeof(gpointer) * n->in->len);
    for (guint k = 0; k < n->in->len; k++)
        n->in->pdata[k] = old[order[k]];
    g_free(old);
    dirty(v);
    gtk_widget_queue_allocate(GTK_WIDGET(v));
    redraw(v);
}
static void leave(GtkTreeView *v) {
    Tree *t = T(v);
    if (!t->of)
        return;
    stop_editing(v, TRUE);
    g_signal_handlers_disconnect_by_data(t->of, v);
    g_clear_pointer(&t->go, gtk_tree_row_reference_free);
    g_clear_pointer(&t->drop, gtk_tree_row_reference_free);
    g_clear_pointer(&t->dragged, gtk_tree_row_reference_free);
    t->cursor = t->anchor = t->hover = t->pressed = NULL;
    g_clear_pointer(&t->top.in, g_ptr_array_unref);
    g_clear_object(&t->of);
    dirty(v);
}
static void model_changed(GtkTreeView *v) {
    Tree *t = T(v);
    if (t->of == V(v)->model)
        return;
    gboolean some = t->of && any_selected(&t->top);
    leave(v);
    t->sized = FALSE;
    if (V(v)->model) {
        t->of = g_object_ref(V(v)->model);
        g_signal_connect(t->of, "row-changed", G_CALLBACK(row_changed), v);
        g_signal_connect(t->of, "row-inserted", G_CALLBACK(row_inserted), v);
        g_signal_connect(t->of, "row-has-child-toggled", G_CALLBACK(row_toggled), v);
        g_signal_connect(t->of, "row-deleted", G_CALLBACK(row_deleted), v);
        g_signal_connect(t->of, "rows-reordered", G_CALLBACK(rows_reordered), v);
        fill(v, &t->top);
        if (V(v)->search_column < 0)
            for (int c = 0, n = gtk_tree_model_get_n_columns(t->of); c < n; c++)
                if (g_type_is_a(gtk_tree_model_get_column_type(t->of, c), G_TYPE_STRING)) {
                    gtk_tree_view_set_search_column(v, c);
                    break;
                }
    }
    for (GList *l = t->columns; l; l = l->next) {
        C(l->data)->wanted = C(l->data)->natural = 0;
        if (C(l->data)->context)
            gtk_cell_area_context_reset(C(l->data)->context);
        watch_sort(l->data);
    }
    resized(v);
    if (some)
        tell(t->selection);
}

/* ---- The cursor ---- */

static gboolean edit_cell(GtkTreeView *v, Node *n, GtkTreeViewColumn *c, gboolean edit_only) {
    GtkTreeIter i;
    GdkRectangle r;
    if (!c || !node_iter(v, n, &i))
        return FALSE;
    apply(v, c, n, &i);
    cell_rect(v, n, c, FALSE, &r);
    r.y += T(v)->header_h;
    T(v)->edit_row = n;
    return gtk_cell_area_activate(AREA(c), context(c), GTK_WIDGET(v), &r, n->selected ? GTK_CELL_RENDERER_SELECTED : 0,
                                  edit_only);
}
static void cursor_to(GtkTreeView *v, Node *n, gboolean select, gboolean extend, gboolean modify) {
    Tree *t = T(v);
    GtkTreeSelection *s = t->selection;
    GtkSelectionMode m = S(s)->mode;
    gboolean other = FALSE, moved = t->cursor != n;
    if (t->edit && t->edit_row != n)
        stop_editing(v, FALSE);
    t->cursor = n;
    if (!t->focus || !C(t->focus)->visible)
        t->focus = first_shown(v);
    if (select && m != GTK_SELECTION_NONE) {
        if (m == GTK_SELECTION_MULTIPLE && extend && t->anchor && flat(v)) {
            int a = MIN(t->anchor->flat, n->flat), b = MAX(t->anchor->flat, n->flat);
            if (!modify)
                for (guint i = 0; i < t->flat->len; i++)
                    if (((int) i < a || (int) i > b) && ROW(v, i)->selected)
                        other |= put(v, ROW(v, i), FALSE);
            other |= range(v, t->anchor, n, TRUE);
        } else if (m == GTK_SELECTION_MULTIPLE && modify) {
            other = put(v, n, !n->selected);
            t->anchor = n;
        } else if (m == GTK_SELECTION_SINGLE && modify && n->selected) {
            other = put(v, n, FALSE);
        } else {
            other = only(v, n);
            t->anchor = n;
        }
    } else if (!select && !extend) {
        t->anchor = n;
    }
    redraw(v);
    GtkTreeView *alive = g_object_ref(v);
    if (other)
        tell(s);
    if (moved)
        g_signal_emit_by_name(v, "cursor-changed");
    g_object_unref(alive);
}
void gtk_tree_view_set_cursor_on_cell(GtkTreeView *v, GtkTreePath *p, GtkTreeViewColumn *c, GtkCellRenderer *r,
                                      gboolean edit) {
    Tree *t = T(v);
    if (!t->of)
        return;
    Node *n = node_of(v, p);
    if (!n || !n->up)
        return;
    if (c && C(c)->visible) {
        t->focus = c;
        gtk_cell_area_set_focus_cell(AREA(c), r);
    }
    cursor_to(v, n, TRUE, FALSE, FALSE);
    if (t->cursor != n)
        return;
    show_row(v, n);
    if (edit && c) {
        if (gtk_widget_get_width(GTK_WIDGET(v)) > 0 && gtk_widget_get_root(GTK_WIDGET(v)))
            edit_cell(v, n, c, TRUE);
    }
}
void gtk_tree_view_set_cursor(GtkTreeView *v, GtkTreePath *p, GtkTreeViewColumn *c, gboolean edit) {
    gtk_tree_view_set_cursor_on_cell(v, p, c, NULL, edit);
}
void gtk_tree_view_get_cursor(GtkTreeView *v, GtkTreePath **p, GtkTreeViewColumn **c) {
    if (p)
        *p = T(v)->cursor ? node_path(v, T(v)->cursor) : NULL;
    if (c)
        *c = T(v)->focus;
}
void gtk_tree_view_row_activated(GtkTreeView *v, GtkTreePath *p, GtkTreeViewColumn *c) {
    g_signal_emit_by_name(v, "row-activated", p, c);
}
static void activate(GtkTreeView *v, Node *n) {
    GtkTreePath *p = node_path(v, n);
    gtk_tree_view_row_activated(v, p, T(v)->focus ? T(v)->focus : first_shown(v));
    gtk_tree_path_free(p);
}

static gboolean move_cursor(GtkTreeView *v, GtkMovementStep step, int by, gboolean extend, gboolean modify) {
    Tree *t = T(v);
    int n = flat(v)->len, at = t->cursor ? t->cursor->flat : -1, to = at;
    if (!n)
        return FALSE;
    switch (step) {
    case GTK_MOVEMENT_DISPLAY_LINES:
        to = at < 0 ? 0 : at + by;
        while (to >= 0 && to < n && is_line(v, ROW(v, to)))
            to += by > 0 ? 1 : -1;
        if (to < 0 || to >= n)
            to = at;
        break;
    case GTK_MOVEMENT_PAGES: {
        int y = (at < 0 ? 0 : tops(v)[at]) + by * page(v);
        Node *x = node_at_y(v, CLAMP(y, 0, total(v) - 1));
        to = x ? x->flat : at;
        if (to == at)
            to = by > 0 ? n - 1 : 0;
        break;
    }
    case GTK_MOVEMENT_BUFFER_ENDS:
        to = by > 0 ? n - 1 : 0;
        break;
    case GTK_MOVEMENT_LOGICAL_POSITIONS:
    case GTK_MOVEMENT_VISUAL_POSITIONS: {
        GtkDirectionType d = by > 0 ? GTK_DIR_RIGHT : GTK_DIR_LEFT;
        GList *l = g_list_find(t->columns, t->focus);
        if (l && gtk_cell_area_focus(AREA(t->focus), d)) {
            redraw(v);
            return TRUE;
        }
        for (l = l ? (by > 0 ? l->next : l->prev) : t->columns; l; l = by > 0 ? l->next : l->prev)
            if (C(l->data)->visible) {
                t->focus = l->data;
                gtk_cell_area_focus(AREA(t->focus), d);
                gtk_tree_view_scroll_to_cell(v, NULL, t->focus, FALSE, 0, 0);
                redraw(v);
                return TRUE;
            }
        return FALSE;
    }
    default:
        return FALSE;
    }
    if (to < 0)
        return FALSE;
    Node *x = ROW(v, to);
    if (to == at && x->selected)
        return step != GTK_MOVEMENT_DISPLAY_LINES;
    /* With control, only the cursor goes. */
    cursor_to(v, x, !modify || extend, extend, modify);
    if (t->cursor)
        show_row(v, t->cursor);
    return TRUE;
}
static gboolean select_all(GtkTreeView *v) {
    if (S(T(v)->selection)->mode != GTK_SELECTION_MULTIPLE)
        return FALSE;
    gtk_tree_selection_select_all(T(v)->selection);
    return TRUE;
}
static gboolean unselect_all(GtkTreeView *v) {
    if (S(T(v)->selection)->mode != GTK_SELECTION_MULTIPLE)
        return FALSE;
    gtk_tree_selection_unselect_all(T(v)->selection);
    return TRUE;
}
static gboolean select_cursor_row(GtkTreeView *v, gboolean edit) {
    Tree *t = T(v);
    if (!t->cursor)
        return FALSE;
    cursor_to(v, t->cursor, TRUE, FALSE, FALSE);
    if (!t->cursor)
        return TRUE;
    if (edit && t->focus && gtk_cell_area_get_focus_cell(AREA(t->focus)) && edit_cell(v, t->cursor, t->focus, FALSE))
        return TRUE;
    activate(v, t->cursor);
    return TRUE;
}
static gboolean toggle_cursor_row(GtkTreeView *v) {
    if (!T(v)->cursor)
        return FALSE;
    cursor_to(v, T(v)->cursor, TRUE, FALSE, TRUE);
    return TRUE;
}
static gboolean open_cursor_row(GtkTreeView *v, gboolean logical, gboolean open, gboolean all) {
    Node *n = T(v)->cursor;
    if (!n || !has_rows(v, n))
        return FALSE;
    return open ? open_row(v, n, all) : close_row(v, n);
}
static gboolean select_cursor_parent(GtkTreeView *v) {
    Node *n = T(v)->cursor;
    if (!n || !n->up->up)
        return FALSE;
    cursor_to(v, n->up, TRUE, FALSE, FALSE);
    if (T(v)->cursor)
        show_row(v, T(v)->cursor);
    return TRUE;
}

/* ---- Search by typing ---- */

static gboolean begins(GtkTreeModel *m, int column, const char *key, GtkTreeIter *i, gpointer data) {
    GValue v = G_VALUE_INIT, s = G_VALUE_INIT;
    gboolean other = TRUE;
    gtk_tree_model_get_value(m, i, column, &v);
    g_value_init(&s, G_TYPE_STRING);
    if (g_value_transform(&v, &s) && g_value_get_string(&s)) {
        char *a = g_utf8_normalize(g_value_get_string(&s), -1, G_NORMALIZE_ALL);
        char *b = g_utf8_normalize(key, -1, G_NORMALIZE_ALL);
        char *x = a ? g_utf8_casefold(a, -1) : NULL, *y = b ? g_utf8_casefold(b, -1) : NULL;
        other = !(x && y && g_str_has_prefix(x, y));
        g_free(a), g_free(b), g_free(x), g_free(y);
    }
    g_value_unset(&v);
    g_value_unset(&s);
    return other;
}
static void find(GtkTreeView *v, int from, int by) {
    Tree *t = T(v);
    const char *key = gtk_editable_get_text(t->entry);
    int n = flat(v)->len;
    if (!*key || !n || V(v)->search_column < 0)
        return;
    for (int k = 0; k < n; k++) {
        GtkTreeIter i;
        Node *x = ROW(v, ((from + k * by) % n + n) % n);
        if (node_iter(v, x, &i) &&
            !(t->equal ? t->equal : begins)(t->of, V(v)->search_column, key, &i, t->equal_data)) {
            cursor_to(v, x, TRUE, FALSE, FALSE);
            if (t->cursor)
                show_row(v, t->cursor);
            return;
        }
    }
}
static void search_over(GtkTreeView *v) {
    Tree *t = T(v);
    g_clear_handle_id(&t->search_ends, g_source_remove);
    if (!t->search || !gtk_widget_get_visible(t->search))
        return;
    gtk_widget_set_visible(t->search, FALSE);
    gtk_widget_grab_focus(GTK_WIDGET(v));
}
static gboolean search_old(gpointer v) {
    T(v)->search_ends = 0;
    search_over(v);
    return G_SOURCE_REMOVE;
}
static void searched(GtkEditable *e, GtkTreeView *v) {
    if (T(v)->search && e == GTK_EDITABLE(T(v)->search)) {
        if (!gtk_widget_get_visible(T(v)->search))
            return;
        g_clear_handle_id(&T(v)->search_ends, g_source_remove);
        T(v)->search_ends = g_timeout_add_seconds(5, search_old, v);
    }
    find(v, T(v)->cursor && flat(v) ? T(v)->cursor->flat : 0, 1);
}
static gboolean search_key(GtkEventControllerKey *k, guint key, guint code, GdkModifierType m, GtkTreeView *v) {
    Tree *t = T(v);
    int at = t->cursor && flat(v) ? t->cursor->flat : 0;
    switch (key) {
    case GDK_KEY_Escape:
        search_over(v);
        return TRUE;
    case GDK_KEY_Return:
    case GDK_KEY_KP_Enter:
        search_over(v);
        if (t->cursor)
            activate(v, t->cursor);
        return TRUE;
    case GDK_KEY_Up:
        find(v, at - 1, -1);
        return TRUE;
    case GDK_KEY_Down:
        find(v, at + 1, 1);
        return TRUE;
    }
    return FALSE;
}
static gboolean start_search(GtkTreeView *v) {
    Tree *t = T(v);
    if (!V(v)->enable_search || !t->of || V(v)->search_column < 0 || (t->entry && t->entry != GTK_EDITABLE(t->search)))
        return FALSE;
    if (!t->search) {
        t->search = gtk_entry_new();
        gtk_widget_add_css_class(t->search, "tree-search");
        gtk_entry_set_icon_from_icon_name(GTK_ENTRY(t->search), GTK_ENTRY_ICON_PRIMARY, "edit-find-symbolic");
        gtk_widget_set_visible(t->search, FALSE);
        gtk_widget_set_parent(t->search, GTK_WIDGET(v));
        GtkEventController *k = gtk_event_controller_key_new(), *f = gtk_event_controller_focus_new();
        gtk_event_controller_set_propagation_phase(k, GTK_PHASE_CAPTURE);
        g_signal_connect(k, "key-pressed", G_CALLBACK(search_key), v);
        gtk_widget_add_controller(t->search, k);
        g_signal_connect_swapped(f, "leave", G_CALLBACK(search_over), v);
        gtk_widget_add_controller(t->search, f);
        t->entry = GTK_EDITABLE(t->search);
        g_signal_connect(t->entry, "changed", G_CALLBACK(searched), v);
    }
    gtk_editable_set_text(t->entry, "");
    gtk_widget_set_visible(t->search, TRUE);
    gtk_widget_grab_focus(t->search);
    g_clear_handle_id(&t->search_ends, g_source_remove);
    t->search_ends = g_timeout_add_seconds(5, search_old, v);
    return TRUE;
}
void gtk_tree_view_set_search_entry(GtkTreeView *v, GtkEditable *e) {
    Tree *t = T(v);
    if (t->entry && t->entry != (GtkEditable *) t->search) {
        g_signal_handlers_disconnect_by_data(t->entry, v);
        g_object_unref(t->entry);
    }
    t->entry = e ? g_object_ref(e) : (GtkEditable *) t->search;
    if (e)
        g_signal_connect(e, "changed", G_CALLBACK(searched), v);
}
GtkEditable *gtk_tree_view_get_search_entry(GtkTreeView *v) {
    return T(v)->entry != (GtkEditable *) T(v)->search ? T(v)->entry : NULL;
}
GtkTreeViewSearchEqualFunc gtk_tree_view_get_search_equal_func(GtkTreeView *v) {
    return T(v)->equal ? T(v)->equal : begins;
}
void gtk_tree_view_set_search_equal_func(GtkTreeView *v, GtkTreeViewSearchEqualFunc f, gpointer data, GDestroyNotify free) {
    if (T(v)->equal_free)
        T(v)->equal_free(T(v)->equal_data);
    T(v)->equal = f;
    T(v)->equal_data = data;
    T(v)->equal_free = free;
}

/* ---- Keys and the pointer ---- */

static gboolean emit_move(GtkTreeView *v, GtkMovementStep step, int by, GdkModifierType m) {
    gboolean done = FALSE;
    g_signal_emit_by_name(v, "move-cursor", step, by, !!(m & GDK_SHIFT_MASK), !!(m & GDK_CONTROL_MASK), &done);
    return done;
}
static gboolean key(GtkEventControllerKey *k, guint key, guint code, GdkModifierType m, GtkTreeView *v) {
    gboolean done = FALSE, control = m & GDK_CONTROL_MASK, shift = m & GDK_SHIFT_MASK;
    Node *n = T(v)->cursor;
    if (T(v)->edit || m & (GDK_ALT_MASK | GDK_SUPER_MASK))
        return FALSE;
    switch (key) {
    case GDK_KEY_Up:
    case GDK_KEY_KP_Up:
        return emit_move(v, GTK_MOVEMENT_DISPLAY_LINES, -1, m);
    case GDK_KEY_Down:
    case GDK_KEY_KP_Down:
        return emit_move(v, GTK_MOVEMENT_DISPLAY_LINES, 1, m);
    case GDK_KEY_Page_Up:
    case GDK_KEY_KP_Page_Up:
        return emit_move(v, GTK_MOVEMENT_PAGES, -1, m);
    case GDK_KEY_Page_Down:
    case GDK_KEY_KP_Page_Down:
        return emit_move(v, GTK_MOVEMENT_PAGES, 1, m);
    case GDK_KEY_Home:
    case GDK_KEY_KP_Home:
        return emit_move(v, GTK_MOVEMENT_BUFFER_ENDS, -1, m);
    case GDK_KEY_End:
    case GDK_KEY_KP_End:
        return emit_move(v, GTK_MOVEMENT_BUFFER_ENDS, 1, m);
    case GDK_KEY_Left:
    case GDK_KEY_Right:
    case GDK_KEY_KP_Left:
    case GDK_KEY_KP_Right: {
        gboolean right = key == GDK_KEY_Right || key == GDK_KEY_KP_Right;
        gboolean open = right == (gtk_widget_get_direction(GTK_WIDGET(v)) != GTK_TEXT_DIR_RTL);
        if (n && has_rows(v, n) && (n->in == NULL) == open)
            g_signal_emit_by_name(v, "expand-collapse-cursor-row", FALSE, open, shift, &done);
        else if (!open && n && n->up->up)
            g_signal_emit_by_name(v, "select-cursor-parent", &done);
        return done || emit_move(v, GTK_MOVEMENT_VISUAL_POSITIONS, right ? 1 : -1, m);
    }
    case GDK_KEY_BackSpace:
        g_signal_emit_by_name(v, "select-cursor-parent", &done);
        return done;
    case GDK_KEY_plus:
    case GDK_KEY_KP_Add:
    case GDK_KEY_asterisk:
    case GDK_KEY_KP_Multiply:
        g_signal_emit_by_name(v, "expand-collapse-cursor-row", TRUE, TRUE,
                              key == GDK_KEY_asterisk || key == GDK_KEY_KP_Multiply, &done);
        if (done)
            return TRUE;
        break;
    case GDK_KEY_minus:
    case GDK_KEY_KP_Subtract:
        g_signal_emit_by_name(v, "expand-collapse-cursor-row", TRUE, FALSE, shift, &done);
        if (done)
            return TRUE;
        break;
    case GDK_KEY_space:
    case GDK_KEY_KP_Space:
        if (control)
            g_signal_emit_by_name(v, "toggle-cursor-row", &done);
        else
            g_signal_emit_by_name(v, "select-cursor-row", TRUE, &done);
        return done;
    case GDK_KEY_Return:
    case GDK_KEY_ISO_Enter:
    case GDK_KEY_KP_Enter:
        g_signal_emit_by_name(v, "select-cursor-row", TRUE, &done);
        return done;
    case GDK_KEY_a:
    case GDK_KEY_A:
    case GDK_KEY_slash:
        if (control) {
            g_signal_emit_by_name(v, shift ? "unselect-all" : "select-all", &done);
            return done;
        }
        break;
    case GDK_KEY_f:
        if (control) {
            g_signal_emit_by_name(v, "start-interactive-search", &done);
            return done;
        }
        break;
    }
    gunichar u = gdk_keyval_to_unicode(key);
    if (!control && u && g_unichar_isgraph(u) && start_search(v)) {
        char s[7] = {0};
        g_unichar_to_utf8(u, s);
        gtk_editable_set_text(T(v)->entry, s);
        gtk_editable_set_position(T(v)->entry, -1);
        return TRUE;
    }
    return FALSE;
}
static Node *at_place(GtkTreeView *v, double x, double y, GtkTreeViewColumn **c) {
    Tree *t = T(v);
    if (y < t->header_h || y >= gtk_widget_get_height(GTK_WIDGET(v)) || x < 0)
        return NULL;
    *c = column_at(v, x + scroll_x(v));
    return node_at_y(v, y - t->header_h + scroll_y(v));
}
static gboolean on_expander(GtkTreeView *v, Node *n, GtkTreeViewColumn *c, double x) {
    if (!c || c != expander_column(v) || !is_tree(v) || !V(v)->show_expanders || !has_rows(v, n))
        return FALSE;
    int in = indent(v, c, n), from = C(c)->x_offset + SIDE + in - EXPANDER;
    if (gtk_widget_get_direction(GTK_WIDGET(v)) == GTK_TEXT_DIR_RTL)
        from = C(c)->x_offset + C(c)->width - SIDE - in;
    x += scroll_x(v);
    return x >= from - 2 && x < from + EXPANDER;
}
static void pressed(GtkGestureClick *g, int presses, double x, double y, GtkTreeView *v) {
    Tree *t = T(v);
    GtkTreeViewColumn *c = NULL;
    guint button = gtk_gesture_single_get_current_button(GTK_GESTURE_SINGLE(g));
    GdkEvent *e = gtk_event_controller_get_current_event(GTK_EVENT_CONTROLLER(g));
    GdkModifierType m = gtk_event_controller_get_current_event_state(GTK_EVENT_CONTROLLER(g));
    Node *n = at_place(v, x, y, &c);
    gboolean extend = m & GDK_SHIFT_MASK, modify = m & GDK_CONTROL_MASK;
    t->pressed = NULL;
    if (y < t->header_h)
        return;
    if (!t->edit)
        gtk_widget_grab_focus(GTK_WIDGET(v));
    else if (t->edit_row != n)
        stop_editing(v, FALSE);
    if (button == 1 || button == 2)
        gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
    if (!n) {
        return;
    }
    if (on_expander(v, n, c, x)) {
        if (button == 1 && presses == 1) {
            if (n->in)
                close_row(v, n);
            else
                open_row(v, n, extend);
        }
        return;
    }
    if (c) {
        t->focus = c;
        if (button == 1 && !extend && !modify) {
            GdkRectangle r;
            GtkTreeIter i;
            gboolean known = n == t->cursor && n->selected;
            node_iter(v, n, &i);
            apply(v, c, n, &i);
            cell_rect(v, n, c, FALSE, &r);
            r.y += t->header_h;
            GtkCellRenderer *cell = gtk_cell_area_get_cell_at_position(AREA(c), context(c), GTK_WIDGET(v), &r, x, y, NULL);
            GtkCellRendererMode mode = 0;
            if (cell)
                g_object_get(cell, "mode", &mode, NULL);
            /* Something to switch is switched at once. Text only in the row one is in. */
            if (mode == GTK_CELL_RENDERER_MODE_ACTIVATABLE || (mode == GTK_CELL_RENDERER_MODE_EDITABLE && known && presses == 1)) {
                GtkTreePath *p = node_path(v, n);
                if (mode == GTK_CELL_RENDERER_MODE_ACTIVATABLE)
                    cursor_to(v, n, TRUE, FALSE, FALSE);
                n = node_of(v, p);
                gtk_tree_path_free(p);
                if (!n || !node_iter(v, n, &i))
                    return;
                apply(v, c, n, &i);
                t->edit_row = n;
                if (kg_area_click(AREA(c), context(c), GTK_WIDGET(v), e, x, y, &r, 0))
                    return;
            }
        }
    }
    if (button == 1 && presses == 2 && !extend && !modify) {
        activate(v, n);
        return;
    }
    if (button == 1 || (button == 3 && !n->selected)) {
        /* One of several may be meant to be dragged with the others. */
        if (n->selected && !extend && !modify && t->source && S(t->selection)->mode == GTK_SELECTION_MULTIPLE && button == 1) {
            t->pressed = n;
            t->cursor = n;
            return;
        }
        cursor_to(v, n, TRUE, extend, modify);
        t->pressed = t->cursor;
    }
}
static void released(GtkGestureClick *g, int presses, double x, double y, GtkTreeView *v) {
    GtkTreeViewColumn *c = NULL;
    GdkModifierType m = gtk_event_controller_get_current_event_state(GTK_EVENT_CONTROLLER(g));
    Node *n = at_place(v, x, y, &c);
    if (gtk_gesture_single_get_current_button(GTK_GESTURE_SINGLE(g)) != 1 || !n || n != T(v)->pressed)
        return;
    T(v)->pressed = NULL;
    if (m & (GDK_SHIFT_MASK | GDK_CONTROL_MASK))
        return;
    if (T(v)->source && only(v, n))
        tell(T(v)->selection);
    if (V(v)->activate_on_single_click && presses == 1)
        activate(v, n);
}
static void hover(GtkTreeView *v, Node *n) {
    if (n == T(v)->hover)
        return;
    T(v)->hover = n;
    redraw(v);
    if (!n)
        return;
    if (V(v)->hover_selection && S(T(v)->selection)->mode != GTK_SELECTION_NONE && !n->selected)
        cursor_to(v, n, TRUE, FALSE, FALSE);
    if (V(v)->hover_expand && T(v)->hover && !T(v)->hover->in)
        open_row(v, T(v)->hover, FALSE);
}
static GtkTreeViewColumn *edge_at(GtkTreeView *v, double x) {
    for (GList *l = T(v)->columns; l; l = l->next)
        if (C(l->data)->visible && C(l->data)->resizable && fabs(x - C(l->data)->x_offset - C(l->data)->width) <= EDGE)
            return l->data;
    return NULL;
}
static void motion(GtkEventControllerMotion *m, double x, double y, GtkTreeView *v) {
    GtkTreeViewColumn *c;
    hover(v, at_place(v, x, y, &c));
    gboolean edge = y < T(v)->header_h && edge_at(v, x + scroll_x(v));
    gtk_widget_set_cursor_from_name(T(v)->header, edge || T(v)->resizing ? "col-resize" : NULL);
}
static void left(GtkEventControllerMotion *m, GtkTreeView *v) {
    hover(v, NULL);
}
/* Ends of headers can be pulled. */
static void resize_begin(GtkGestureDrag *g, double x, double y, GtkTreeView *v) {
    GtkTreeViewColumn *c = edge_at(v, x);
    if (!c) {
        gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_DENIED);
        return;
    }
    gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
    T(v)->resizing = c;
    T(v)->from_width = C(c)->width;
}
static void resize_by(GtkGestureDrag *g, double dx, double dy, GtkTreeView *v) {
    GtkTreeViewColumn *c = T(v)->resizing;
    if (!c)
        return;
    C(c)->by_hand = MAX(12, T(v)->from_width + (int) dx);
    gtk_widget_queue_resize(GTK_WIDGET(v));
    gtk_widget_queue_allocate(T(v)->header);
    redraw(v);
}
static void resize_end(GtkGestureDrag *g, double dx, double dy, GtkTreeView *v) {
    T(v)->resizing = NULL;
}
static void focus_here(GtkEventController *c, GtkTreeView *v) {
    if (!T(v)->cursor && flat(v)->len && gtk_widget_has_focus(GTK_WIDGET(v))) {
        Node *n = selected_one(v);
        T(v)->cursor = n ? n : ROW(v, 0);
        T(v)->focus = first_shown(v);
    }
    redraw(v);
}

/* ---- Rows that go elsewhere ---- */

static gboolean may_drag(GtkTreeView *v, GtkTreePath *p) {
    return !GTK_IS_TREE_DRAG_SOURCE(T(v)->of) ||
           gtk_tree_drag_source_row_draggable(GTK_TREE_DRAG_SOURCE(T(v)->of), p);
}
static GdkContentProvider *drag_prepare(GtkDragSource *s, double x, double y, GtkTreeView *v) {
    GtkTreeViewColumn *c;
    Node *n = at_place(v, x, y, &c);
    if (!n || T(v)->edit || !GTK_IS_TREE_DRAG_SOURCE(T(v)->of))
        return NULL;
    GtkTreePath *p = node_path(v, n);
    GdkContentProvider *data = NULL;
    if (may_drag(v, p))
        data = gtk_tree_drag_source_drag_data_get(GTK_TREE_DRAG_SOURCE(T(v)->of), p);
    if (data) {
        GdkPaintable *icon = gtk_tree_view_create_row_drag_icon(v, p);
        gtk_drag_source_set_icon(s, icon, x + scroll_x(v), height(v, n) / 2);
        g_clear_object(&icon);
        g_clear_pointer(&T(v)->dragged, gtk_tree_row_reference_free);
        T(v)->dragged = gtk_tree_row_reference_new(T(v)->of, p);
    }
    gtk_tree_path_free(p);
    return data;
}
static void drag_over(GtkDragSource *s, GdkDrag *d, gboolean delete, GtkTreeView *v) {
    GtkTreePath *p = T(v)->dragged ? gtk_tree_row_reference_get_path(T(v)->dragged) : NULL;
    if (delete && p && GTK_IS_TREE_DRAG_SOURCE(T(v)->of))
        gtk_tree_drag_source_drag_data_delete(GTK_TREE_DRAG_SOURCE(T(v)->of), p);
    gtk_tree_path_free(p);
    g_clear_pointer(&T(v)->dragged, gtk_tree_row_reference_free);
}
void gtk_tree_view_unset_rows_drag_source(GtkTreeView *v) {
    if (T(v)->source)
        gtk_widget_remove_controller(GTK_WIDGET(v), GTK_EVENT_CONTROLLER(T(v)->source));
    T(v)->source = NULL;
}
void gtk_tree_view_enable_model_drag_source(GtkTreeView *v, GdkModifierType buttons, GdkContentFormats *f, GdkDragAction a) {
    gtk_tree_view_unset_rows_drag_source(v);
    T(v)->source = gtk_drag_source_new();
    gtk_drag_source_set_actions(T(v)->source, a);
    g_signal_connect(T(v)->source, "prepare", G_CALLBACK(drag_prepare), v);
    g_signal_connect(T(v)->source, "drag-end", G_CALLBACK(drag_over), v);
    gtk_widget_add_controller(GTK_WIDGET(v), GTK_EVENT_CONTROLLER(T(v)->source));
}
gboolean gtk_tree_view_get_dest_row_at_pos(GtkTreeView *v, int x, int y, GtkTreePath **p, GtkTreeViewDropPosition *pos) {
    int by;
    Node *n = node_at_y(v, y - T(v)->header_h + scroll_y(v));
    if (p)
        *p = NULL;
    if (!n)
        return FALSE;
    by = 100 * (y - T(v)->header_h + scroll_y(v) - top_of(v, n)) / MAX(1, height(v, n));
    if (p)
        *p = node_path(v, n);
    if (pos)
        *pos = !is_tree(v) ? (by < 50 ? GTK_TREE_VIEW_DROP_BEFORE : GTK_TREE_VIEW_DROP_AFTER)
               : by < 25   ? GTK_TREE_VIEW_DROP_BEFORE
               : by < 50   ? GTK_TREE_VIEW_DROP_INTO_OR_BEFORE
               : by < 75   ? GTK_TREE_VIEW_DROP_INTO_OR_AFTER
                           : GTK_TREE_VIEW_DROP_AFTER;
    return TRUE;
}
void gtk_tree_view_set_drag_dest_row(GtkTreeView *v, GtkTreePath *p, GtkTreeViewDropPosition pos) {
    g_clear_pointer(&T(v)->drop, gtk_tree_row_reference_free);
    if (p && T(v)->of)
        T(v)->drop = gtk_tree_row_reference_new(T(v)->of, p);
    T(v)->where = pos;
    redraw(v);
}
void gtk_tree_view_get_drag_dest_row(GtkTreeView *v, GtkTreePath **p, GtkTreeViewDropPosition *pos) {
    if (p)
        *p = T(v)->drop ? gtk_tree_row_reference_get_path(T(v)->drop) : NULL;
    if (pos)
        *pos = T(v)->where;
}
/* Where a new row would go. Null if it can't. */
static GtkTreePath *drop_path(GtkTreeView *v, double x, double y, const GValue *value) {
    GtkTreePath *p = NULL;
    GtkTreeViewDropPosition pos = GTK_TREE_VIEW_DROP_BEFORE;
    gboolean tree = is_tree(v);
    if (!gtk_tree_view_get_dest_row_at_pos(v, x, y, &p, &pos))
        p = gtk_tree_path_new_from_indices((int) count(&T(v)->top), -1);
    else {
        gtk_tree_view_set_drag_dest_row(v, p, pos);
        if (pos == GTK_TREE_VIEW_DROP_AFTER || (!tree && pos == GTK_TREE_VIEW_DROP_INTO_OR_AFTER))
            gtk_tree_path_next(p);
        else if (tree && pos != GTK_TREE_VIEW_DROP_BEFORE)
            gtk_tree_path_down(p);
    }
    if (!GTK_IS_TREE_DRAG_DEST(T(v)->of) ||
        (value && !gtk_tree_drag_dest_row_drop_possible(GTK_TREE_DRAG_DEST(T(v)->of), p, value)))
        g_clear_pointer(&p, gtk_tree_path_free);
    return p;
}
static gboolean open_waiting(gpointer data) {
    GtkTreeView *v = data;
    T(v)->open_later = 0;
    GtkTreePath *p = T(v)->drop ? gtk_tree_row_reference_get_path(T(v)->drop) : NULL;
    if (p && T(v)->where >= GTK_TREE_VIEW_DROP_INTO_OR_BEFORE)
        gtk_tree_view_expand_row(v, p, FALSE);
    gtk_tree_path_free(p);
    return G_SOURCE_REMOVE;
}
static GdkDragAction drop_motion(GtkDropTarget *d, double x, double y, GtkTreeView *v) {
    const GValue *value = gtk_drop_target_get_value(d);
    GtkTreePath *p = drop_path(v, x, y, value);
    if (!p)
        gtk_tree_view_set_drag_dest_row(v, NULL, 0);
    if (!T(v)->open_later)
        T(v)->open_later = g_timeout_add(600, open_waiting, v);
    GdkDragAction can = gtk_drop_target_get_actions(d);
    gboolean ok = p != NULL;
    gtk_tree_path_free(p);
    return !ok ? 0 : can & GDK_ACTION_MOVE ? GDK_ACTION_MOVE : GDK_ACTION_COPY;
}
static void drop_leave(GtkDropTarget *d, GtkTreeView *v) {
    g_clear_handle_id(&T(v)->open_later, g_source_remove);
    gtk_tree_view_set_drag_dest_row(v, NULL, 0);
}
static gboolean dropped(GtkDropTarget *d, const GValue *value, double x, double y, GtkTreeView *v) {
    GtkTreePath *p = drop_path(v, x, y, value);
    gboolean done = p && gtk_tree_drag_dest_drag_data_received(GTK_TREE_DRAG_DEST(T(v)->of), p, value);
    gtk_tree_path_free(p);
    drop_leave(d, v);
    return done;
}
void gtk_tree_view_unset_rows_drag_dest(GtkTreeView *v) {
    if (T(v)->dest)
        gtk_widget_remove_controller(GTK_WIDGET(v), T(v)->dest);
    T(v)->dest = NULL;
}
void gtk_tree_view_enable_model_drag_dest(GtkTreeView *v, GdkContentFormats *f, GdkDragAction a) {
    gsize n = 0;
    const GType *types = f ? gdk_content_formats_get_gtypes(f, &n) : NULL;
    GtkDropTarget *d = gtk_drop_target_new(G_TYPE_INVALID, a);
    GType row = GTK_TYPE_TREE_ROW_DATA;
    gtk_tree_view_unset_rows_drag_dest(v);
    gtk_drop_target_set_gtypes(d, n ? (GType *) types : &row, n ? n : 1);
    gtk_drop_target_set_preload(d, TRUE);
    g_signal_connect(d, "motion", G_CALLBACK(drop_motion), v);
    g_signal_connect(d, "leave", G_CALLBACK(drop_leave), v);
    g_signal_connect(d, "drop", G_CALLBACK(dropped), v);
    T(v)->dest = GTK_EVENT_CONTROLLER(d);
    gtk_widget_add_controller(GTK_WIDGET(v), T(v)->dest);
}

/* ---- Editing: the area says what is to be shown ---- */

static void editable_came(GtkCellArea *a, GtkCellRenderer *r, GtkCellEditable *e, GdkRectangle *at, const char *path,
                          GtkTreeViewColumn *c) {
    GtkTreeView *v = C(c)->view;
    Tree *t = T(v);
    if (t->edit)
        stop_editing(v, TRUE);
    t->edit = GTK_WIDGET(e);
    t->edit_column = c;
    flat(v);
    t->edit_at = *at;
    t->edit_at.x -= C(c)->x_offset - scroll_x(v);
    t->edit_at.y -= t->header_h + top_of(v, t->edit_row) - scroll_y(v);
    gtk_widget_set_parent(t->edit, GTK_WIDGET(v));
    gtk_widget_queue_allocate(GTK_WIDGET(v));
}
static void editable_went(GtkCellArea *a, GtkCellRenderer *r, GtkCellEditable *e, GtkTreeViewColumn *c) {
    GtkTreeView *v = C(c)->view;
    if (!v || T(v)->edit != GTK_WIDGET(e))
        return;
    gboolean here = gtk_widget_get_state_flags(T(v)->edit) & GTK_STATE_FLAG_FOCUS_WITHIN;
    T(v)->edit = NULL;
    gtk_widget_unparent(GTK_WIDGET(e));
    if (here && !gtk_widget_in_destruction(GTK_WIDGET(v)))
        gtk_widget_grab_focus(GTK_WIDGET(v));
    redraw(v);
}

/* ---- Columns of the view ---- */

int gtk_tree_view_insert_column(GtkTreeView *v, GtkTreeViewColumn *c, int at) {
    Tree *t = T(v);
    g_return_val_if_fail(!C(c)->view, -1);
    g_object_ref_sink(c);
    C(c)->view = v;
    t->columns = g_list_insert(t->columns, c, at);
    gtk_widget_set_parent(C(c)->button, t->header);
    g_signal_connect(AREA(c), "add-editable", G_CALLBACK(editable_came), c);
    g_signal_connect(AREA(c), "remove-editable", G_CALLBACK(editable_went), c);
    watch_sort(c);
    column_changed_button(c);
    gtk_tree_view_column_queue_resize(c);
    g_signal_emit_by_name(v, "columns-changed");
    return g_list_length(t->columns);
}
int gtk_tree_view_append_column(GtkTreeView *v, GtkTreeViewColumn *c) {
    return gtk_tree_view_insert_column(v, c, -1);
}
int gtk_tree_view_remove_column(GtkTreeView *v, GtkTreeViewColumn *c) {
    Tree *t = T(v);
    g_return_val_if_fail(C(c)->view == v, -1);
    if (t->edit && t->edit_column == c)
        stop_editing(v, TRUE);
    g_signal_handlers_disconnect_by_data(AREA(c), c);
    t->columns = g_list_remove(t->columns, c);
    if (t->focus == c)
        t->focus = first_shown(v);
    if (t->go_column == c)
        t->go_column = NULL;
    if (t->resizing == c)
        t->resizing = NULL;
    if (C(c)->button)
        gtk_widget_unparent(C(c)->button);
    C(c)->view = NULL;
    watch_sort(c);
    gtk_widget_queue_resize(GTK_WIDGET(v));
    if (!gtk_widget_in_destruction(GTK_WIDGET(v)))
        g_signal_emit_by_name(v, "columns-changed");
    g_object_unref(c);
    return g_list_length(t->columns);
}
int gtk_tree_view_insert_column_with_attributes(GtkTreeView *v, int at, const char *title, GtkCellRenderer *r, ...) {
    GtkTreeViewColumn *c = gtk_tree_view_column_new();
    va_list ap;
    if (V(v)->fixed_height_mode)
        gtk_tree_view_column_set_sizing(c, GTK_TREE_VIEW_COLUMN_FIXED);
    gtk_tree_view_column_set_title(c, title);
    gtk_tree_view_column_pack_start(c, r, TRUE);
    va_start(ap, r);
    link_all(c, r, ap);
    va_end(ap);
    return gtk_tree_view_insert_column(v, c, at);
}
int gtk_tree_view_insert_column_with_data_func(GtkTreeView *v, int at, const char *title, GtkCellRenderer *r,
                                               GtkTreeCellDataFunc f, gpointer data, GDestroyNotify free) {
    GtkTreeViewColumn *c = gtk_tree_view_column_new();
    gtk_tree_view_column_set_title(c, title);
    gtk_tree_view_column_pack_start(c, r, TRUE);
    gtk_tree_view_column_set_cell_data_func(c, r, f, data, free);
    return gtk_tree_view_insert_column(v, c, at);
}
guint gtk_tree_view_get_n_columns(GtkTreeView *v) {
    return g_list_length(T(v)->columns);
}
GtkTreeViewColumn *gtk_tree_view_get_column(GtkTreeView *v, int n) {
    return n < 0 ? NULL : g_list_nth_data(T(v)->columns, n);
}
GList *gtk_tree_view_get_columns(GtkTreeView *v) {
    return g_list_copy(T(v)->columns);
}
void gtk_tree_view_move_column_after(GtkTreeView *v, GtkTreeViewColumn *c, GtkTreeViewColumn *by) {
    Tree *t = T(v);
    g_return_if_fail(C(c)->view == v && c != by);
    t->columns = g_list_remove(t->columns, c);
    t->columns = g_list_insert(t->columns, c, by ? g_list_index(t->columns, by) + 1 : 0);
    gtk_widget_queue_resize(GTK_WIDGET(v));
    gtk_widget_queue_allocate(t->header);
    g_signal_emit_by_name(v, "columns-changed");
}
void gtk_tree_view_columns_autosize(GtkTreeView *v) {
    for (GList *l = T(v)->columns; l; l = l->next)
        gtk_tree_view_column_queue_resize(l->data);
}
void gtk_tree_view_set_column_drag_function(GtkTreeView *v, GtkTreeViewColumnDropFunc f, gpointer data, GDestroyNotify free) {
    if (T(v)->column_drop_free)
        T(v)->column_drop_free(T(v)->column_drop_data);
    T(v)->column_drop = f;
    T(v)->column_drop_data = data;
    T(v)->column_drop_free = free;
}

/* ---- Tooltips ---- */

gboolean gtk_tree_view_get_tooltip_context(GtkTreeView *v, int x, int y, gboolean keyboard, GtkTreeModel **m,
                                           GtkTreePath **p, GtkTreeIter *i) {
    GtkTreeViewColumn *c;
    Node *n = keyboard ? T(v)->cursor : at_place(v, x, y, &c);
    GtkTreeIter own;
    if (!n || !node_iter(v, n, i ? i : &own))
        return FALSE;
    if (m)
        *m = T(v)->of;
    if (p)
        *p = node_path(v, n);
    return TRUE;
}
void gtk_tree_view_set_tooltip_cell(GtkTreeView *v, GtkTooltip *tip, GtkTreePath *p, GtkTreeViewColumn *c, GtkCellRenderer *r) {
    GdkRectangle at;
    cell_rect(v, p ? node_of(v, p) : NULL, c, TRUE, &at);
    at.y += T(v)->header_h;
    if (!c)
        at.width = gtk_widget_get_width(GTK_WIDGET(v));
    if (!p)
        at.y = T(v)->header_h, at.height = page(v);
    gtk_tooltip_set_tip_area(tip, &at);
}
void gtk_tree_view_set_tooltip_row(GtkTreeView *v, GtkTooltip *tip, GtkTreePath *p) {
    gtk_tree_view_set_tooltip_cell(v, tip, p, NULL, NULL);
}
static gboolean tooltip(GtkWidget *w, int x, int y, gboolean keyboard, GtkTooltip *tip, gpointer data) {
    GtkTreeView *v = GTK_TREE_VIEW(w);
    GtkTreeModel *m;
    GtkTreePath *p;
    GtkTreeIter i;
    if (V(v)->tooltip_column < 0 || !gtk_tree_view_get_tooltip_context(v, x, y, keyboard, &m, &p, &i))
        return FALSE;
    GValue a = G_VALUE_INIT, s = G_VALUE_INIT;
    gtk_tree_model_get_value(m, &i, V(v)->tooltip_column, &a);
    g_value_init(&s, G_TYPE_STRING);
    gboolean some = g_value_transform(&a, &s) && g_value_get_string(&s);
    if (some) {
        gtk_tooltip_set_markup(tip, g_value_get_string(&s));
        gtk_tree_view_set_tooltip_row(v, tip, p);
    }
    g_value_unset(&a);
    g_value_unset(&s);
    gtk_tree_path_free(p);
    return some;
}

/* ---- The widget ---- */

void gtk_tree_view_set_row_separator_func(GtkTreeView *v, GtkTreeViewRowSeparatorFunc f, gpointer data, GDestroyNotify free) {
    if (T(v)->separates_free)
        T(v)->separates_free(T(v)->separates_data);
    T(v)->separates = f;
    T(v)->separates_data = data;
    T(v)->separates_free = free;
    gtk_tree_view_columns_autosize(v);
}
GtkTreeViewRowSeparatorFunc gtk_tree_view_get_row_separator_func(GtkTreeView *v) {
    return T(v)->separates;
}
GtkTreeViewGridLines gtk_tree_view_get_grid_lines(GtkTreeView *v) {
    return V(v)->enable_grid_lines;
}
void gtk_tree_view_set_grid_lines(GtkTreeView *v, GtkTreeViewGridLines g) {
    gtk_tree_view__put_enable_grid_lines(v, g);
}
gboolean gtk_tree_view_is_rubber_banding_active(GtkTreeView *v) {
    return FALSE;
}
void gtk_tree_view__changed(GtkTreeView *v, int prop) {
    GtkWidget *w = GTK_WIDGET(v);
    switch (prop) {
    case P_GTK_TREE_VIEW_HADJUSTMENT:
        kg_scroll_property(w, V(v)->hadjustment, &T(v)->ids[0], G_CALLBACK(moved));
        return;
    case P_GTK_TREE_VIEW_VADJUSTMENT:
        kg_scroll_property(w, V(v)->vadjustment, &T(v)->ids[1], G_CALLBACK(moved));
        return;
    case P_GTK_TREE_VIEW_MODEL:
        model_changed(v);
        return;
    case P_GTK_TREE_VIEW_HEADERS_VISIBLE:
        gtk_widget_set_visible(T(v)->header, V(v)->headers_visible);
        break;
    case P_GTK_TREE_VIEW_HEADERS_CLICKABLE:
        for (GList *l = T(v)->columns; l; l = l->next)
            column_changed_button(l->data);
        return;
    case P_GTK_TREE_VIEW_TOOLTIP_COLUMN:
        g_signal_handlers_disconnect_by_func(v, tooltip, NULL);
        if (V(v)->tooltip_column >= 0)
            g_signal_connect(v, "query-tooltip", G_CALLBACK(tooltip), NULL);
        gtk_widget_set_has_tooltip(w, V(v)->tooltip_column >= 0);
        return;
    case P_GTK_TREE_VIEW_REORDERABLE:
        if (V(v)->reorderable) {
            GdkContentFormats *f = gdk_content_formats_new_for_gtype(GTK_TYPE_TREE_ROW_DATA);
            gtk_tree_view_enable_model_drag_source(v, GDK_BUTTON1_MASK, f, GDK_ACTION_MOVE);
            gtk_tree_view_enable_model_drag_dest(v, f, GDK_ACTION_MOVE);
            gdk_content_formats_unref(f);
        } else {
            gtk_tree_view_unset_rows_drag_source(v);
            gtk_tree_view_unset_rows_drag_dest(v);
        }
        return;
    case P_GTK_TREE_VIEW_LEVEL_INDENTATION:
    case P_GTK_TREE_VIEW_SHOW_EXPANDERS:
    case P_GTK_TREE_VIEW_EXPANDER_COLUMN:
        gtk_tree_view_columns_autosize(v);
        break;
    }
    gtk_widget_queue_resize(w);
    redraw(v);
}
static void css_changed(GtkWidget *w, GtkCssStyleChange *c) {
    T(w)->sized = FALSE;
    gtk_tree_view_columns_autosize(GTK_TREE_VIEW(w));
}
static void dispose(GObject *o) {
    GtkTreeView *v = GTK_TREE_VIEW(o);
    Tree *t = T(v);
    leave(v);
    while (t->columns)
        gtk_tree_view_remove_column(v, t->columns->data);
    gtk_tree_view_set_search_entry(v, NULL);
    t->entry = NULL;
    g_clear_handle_id(&t->search_ends, g_source_remove);
    g_clear_handle_id(&t->validate, g_source_remove);
    g_clear_handle_id(&t->open_later, g_source_remove);
    g_clear_pointer(&t->search, gtk_widget_unparent);
    g_clear_pointer(&t->header, gtk_widget_unparent);
    t->source = NULL;
    t->dest = NULL;
    if (t->selection)
        S(t->selection)->view = NULL;
    g_clear_object(&t->selection);
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->dispose(o);
}
void gtk_tree_view__finalize(GtkTreeView *v) {
    Tree *t = T(v);
    if (t->equal_free)
        t->equal_free(t->equal_data);
    if (t->separates_free)
        t->separates_free(t->separates_data);
    if (t->column_drop_free)
        t->column_drop_free(t->column_drop_data);
    g_clear_object(&t->sorts);
    g_ptr_array_unref(t->flat);
    g_free(t->tops);
    g_free(t);
}
void gtk_tree_view__init(GtkTreeView *v) {
    GtkWidget *w = GTK_WIDGET(v);
    GtkTreeViewFields *f = V(v);
    Tree *t = f->t = g_new0(Tree, 1);
    t->flat = g_ptr_array_new();
    t->grain = 24;
    t->separator = 0;
    f->headers_visible = f->headers_clickable = f->enable_search = f->show_expanders = TRUE;
    f->search_column = f->tooltip_column = -1;
    t->header = kg_place("header", measure_header, place_header, v);
    gtk_widget_set_parent(t->header, w);
    t->selection = g_object_new(GTK_TYPE_TREE_SELECTION, NULL);
    S(t->selection)->view = v;
    gtk_widget_add_css_class(w, "view");
    gtk_widget_set_focusable(w, TRUE);
    gtk_widget_set_overflow(w, GTK_OVERFLOW_HIDDEN);

    GtkEventController *k = gtk_event_controller_key_new();
    g_signal_connect(k, "key-pressed", G_CALLBACK(key), v);
    gtk_widget_add_controller(w, k);
    GtkGesture *g = gtk_gesture_click_new();
    gtk_gesture_single_set_button(GTK_GESTURE_SINGLE(g), 0);
    g_signal_connect(g, "pressed", G_CALLBACK(pressed), v);
    g_signal_connect(g, "released", G_CALLBACK(released), v);
    gtk_widget_add_controller(w, GTK_EVENT_CONTROLLER(g));
    GtkEventController *m = gtk_event_controller_motion_new();
    g_signal_connect(m, "motion", G_CALLBACK(motion), v);
    g_signal_connect(m, "leave", G_CALLBACK(left), v);
    gtk_widget_add_controller(w, m);
    GtkEventController *c = gtk_event_controller_focus_new();
    g_signal_connect(c, "enter", G_CALLBACK(focus_here), v);
    g_signal_connect(c, "leave", G_CALLBACK(focus_here), v);
    gtk_widget_add_controller(w, c);
    GtkGesture *d = gtk_gesture_drag_new();
    gtk_event_controller_set_propagation_phase(GTK_EVENT_CONTROLLER(d), GTK_PHASE_CAPTURE);
    g_signal_connect(d, "drag-begin", G_CALLBACK(resize_begin), v);
    g_signal_connect(d, "drag-update", G_CALLBACK(resize_by), v);
    g_signal_connect(d, "drag-end", G_CALLBACK(resize_end), v);
    gtk_widget_add_controller(t->header, GTK_EVENT_CONTROLLER(d));
}
static void no_expand(GtkWidget *w, gboolean *across, gboolean *down) {}
void gtk_tree_view__class_init(GtkTreeViewClass *c) {
    GtkWidgetClass *w = GTK_WIDGET_CLASS(c);
    w->compute_expand = no_expand;
    G_OBJECT_CLASS(c)->dispose = dispose;
    w->measure = measure;
    w->size_allocate = allocate;
    w->snapshot = snapshot;
    w->css_changed = css_changed;
    c->move_cursor = move_cursor;
    c->select_all = select_all;
    c->unselect_all = unselect_all;
    c->select_cursor_row = select_cursor_row;
    c->toggle_cursor_row = toggle_cursor_row;
    c->expand_collapse_cursor_row = open_cursor_row;
    c->select_cursor_parent = select_cursor_parent;
    c->start_interactive_search = start_search;
    gtk_widget_class_set_css_name(w, "treeview");
    gtk_widget_class_set_accessible_role(w, GTK_ACCESSIBLE_ROLE_TREE_GRID);
}
/* The header scrolls with the rows, so it is there for them. */
static gboolean border(GtkScrollable *s, GtkBorder *b) {
    b->top = V(s)->headers_visible && T(s)->columns ? kg_measure(T(s)->header, DOWN, -1, FALSE) : 0;
    return TRUE;
}
void gtk_tree_view__scrollable(GtkScrollableInterface *f) {
    f->get_border = border;
}
void kg_tree_sort_by(GtkTreeView *v, GtkTreeSortable *m) {
    g_set_object(&T(v)->sorts, m);
    for (GList *l = T(v)->columns; l; l = l->next)
        watch_sort(l->data);
}
GtkWidget *gtk_tree_view_new_with_model(GtkTreeModel *m) {
    return g_object_new(GTK_TYPE_TREE_VIEW, "model", m, NULL);
}
