/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* GtkListView, GtkGridView and GtkColumnView: only the rows that can be seen are there,
 * and the ones that go out of sight are used again for others. How high the others are
 * is a guess until they have been seen. What stays in place while guesses get better is
 * the row at the top: the anchor. */
#include "internal.h"
#include <gdk/gdkkeysyms.h>
#include <math.h>
#include <string.h>

#define ACROSS GTK_ORIENTATION_HORIZONTAL
#define DOWN GTK_ORIENTATION_VERTICAL
#define V(v) GTK_LIST_BASE_P(v)
#define I(i) GTK_LIST_ITEM_P(i)
#define A(a) GTK_ADJUSTMENT_P(a)
#define T(t) GTK_COLUMN_VIEW_P(t)
#define C(c) GTK_COLUMN_VIEW_COLUMN_P(c)
#define NOWHERE GTK_INVALID_LIST_POSITION

/* ---- Factories ---- */

static void factory_say(GtkListItemFactory *f, const char *what, gpointer item) {
    if (GTK_IS_SIGNAL_LIST_ITEM_FACTORY(f))
        g_signal_emit_by_name(f, what, item);
}
static void factory_setup(GtkListItemFactory *f, gpointer item) {
    if (!GTK_IS_BUILDER_LIST_ITEM_FACTORY(f)) {
        factory_say(f, "setup", item);
        return;
    }
    GtkBuilderListItemFactoryFields *p = GTK_BUILDER_LIST_ITEM_FACTORY_P(f);
    GError *e = NULL;
    GBytes *text = p->bytes ? g_bytes_ref(p->bytes) : p->resource ? g_resources_lookup_data(p->resource, 0, &e) : NULL;
    if (text) {
        GtkBuilder *b = gtk_builder_new();
        gsize n;
        const char *s = g_bytes_get_data(text, &n);
        static const char *const names[] = {"\"GtkColumnViewCell\"", "\"GtkColumnViewRow\"", "\"GtkListHeader\""};
        GType types[] = {GTK_TYPE_COLUMN_VIEW_CELL, GTK_TYPE_COLUMN_VIEW_ROW, GTK_TYPE_LIST_HEADER}, type = GTK_TYPE_LIST_ITEM;
        for (int i = 0; i < 3; i++)
            if (g_strstr_len(s, n, names[i]))
                type = types[i];
        gtk_builder_set_current_object(b, item);
        if (p->scope)
            gtk_builder_set_scope(b, p->scope);
        gtk_builder_extend_with_template(b, item, type, s, n, &e);
        g_object_unref(b);
        g_bytes_unref(text);
    }
    if (e) {
        g_critical("Error building template for list item: %s", e->message);
        g_error_free(e);
    }
}
GtkListItemFactory *gtk_builder_list_item_factory_new_from_bytes(GtkBuilderScope *scope, GBytes *bytes) {
    return g_object_new(GTK_TYPE_BUILDER_LIST_ITEM_FACTORY, "bytes", bytes, "scope", scope, NULL);
}
GtkListItemFactory *gtk_builder_list_item_factory_new_from_resource(GtkBuilderScope *scope, const char *path) {
    return g_object_new(GTK_TYPE_BUILDER_LIST_ITEM_FACTORY, "resource", path, "scope", scope, NULL);
}

/* ---- What factories get ---- */

static void put_child(GtkWidget *holder, GtkWidget *child) {
    if (!holder)
        return;
    while (W(holder)->first)
        gtk_widget_unparent(W(holder)->first);
    if (child)
        gtk_widget_set_parent(child, holder);
}
void gtk_list_item__init(GtkListItem *i) {
    I(i)->activatable = I(i)->selectable = I(i)->focusable = TRUE;
    I(i)->position = NOWHERE;
}
void gtk_list_item__changed(GtkListItem *i, int prop) {
    GtkWidget *h = I(i)->holder;
    if (prop == P_GTK_LIST_ITEM_CHILD)
        put_child(h, I(i)->child);
    else if (prop == P_GTK_LIST_ITEM_FOCUSABLE && h)
        gtk_widget_set_focusable(h, I(i)->focusable);
    else if (prop == P_GTK_LIST_ITEM_ACTIVATABLE && h)
        kg_class_if(h, "activatable", I(i)->activatable);
}
/* A cell is a list item, whose own properties go by other names. */
#define CELL_GETS(type, name, otherwise) \
    type gtk_column_view_cell_get_##name(GtkColumnViewCell *c) { \
        return gtk_list_item_get_##name(GTK_LIST_ITEM(c)); \
    }
CELL_GETS(gpointer, item, NULL)
CELL_GETS(GtkWidget *, child, NULL)
CELL_GETS(guint, position, NOWHERE)
CELL_GETS(gboolean, selected, FALSE)
CELL_GETS(gboolean, focusable, FALSE)
void gtk_column_view_cell_set_child(GtkColumnViewCell *c, GtkWidget *w) {
    gtk_list_item_set_child(GTK_LIST_ITEM(c), w);
}
void gtk_column_view_cell_set_focusable(GtkColumnViewCell *c, gboolean on) {
    gtk_list_item_set_focusable(GTK_LIST_ITEM(c), on);
}
void gtk_list_header__changed(GtkListHeader *h, int prop) {
    if (prop == P_GTK_LIST_HEADER_CHILD)
        put_child(GTK_LIST_HEADER_P(h)->holder, GTK_LIST_HEADER_P(h)->child);
}

/* ---- Rows ---- */

typedef struct {
    GtkWidget *w;
    GtkListItem *item;
    GtkListItemFactory *by;
    GtkColumnViewColumn *column;
} Cell;
typedef struct {
    GtkWidget *view, *w;
    guint pos;
    GPtrArray *cells;
    GtkWidget *head;
    GtkListHeader *header;
} Row;

static GQuark row_quark(void) {
    return g_quark_from_static_string("kg-row");
}
static Row *row_of(GtkWidget *w) {
    return g_object_get_qdata(G_OBJECT(w), row_quark());
}
static GtkWidget *view_of(GtkWidget *w) {
    return GTK_IS_COLUMN_VIEW(w) ? T(w)->list : w;
}
static guint row_index(GtkWidget *v, guint pos) {
    guint low = 0, high = V(v)->rows->len;
    while (low < high) {
        guint mid = (low + high) / 2;
        if (((Row *) V(v)->rows->pdata[mid])->pos < pos)
            low = mid + 1;
        else
            high = mid;
    }
    return low;
}
static Row *live_row(GtkWidget *v, guint pos) {
    guint i = row_index(v, pos);
    Row *r = i < V(v)->rows->len ? V(v)->rows->pdata[i] : NULL;
    return r && r->pos == pos ? r : NULL;
}
static void cell_free(gpointer p) {
    Cell *c = p;
    factory_say(c->by, "teardown", c->item);
    I(c->item)->holder = NULL;
    g_object_unref(c->item);
    g_clear_object(&c->by);
    g_free(c);
}
static Cell *cell_new(GtkWidget *w, GtkListItemFactory *f, GtkColumnViewColumn *column) {
    Cell *c = g_new0(Cell, 1);
    c->w = w;
    c->by = f ? g_object_ref(f) : NULL;
    c->column = column;
    c->item = g_object_new(column ? GTK_TYPE_COLUMN_VIEW_CELL : GTK_TYPE_LIST_ITEM, NULL);
    I(c->item)->holder = w;
    if (f)
        factory_setup(f, c->item);
    put_child(w, I(c->item)->child);
    return c;
}

/* In a table the cells are beneath the titles. */
static void row_measure(GtkWidget *w, GtkOrientation o, int size, int *min, int *nat, int *mb, int *nb) {
    Row *r = row_of(w);
    if (!V(r->view)->table) {
        kg_bin_measure(w, o, size, min, nat, mb, nb);
        return;
    }
    for (guint i = 0; i < r->cells->len; i++) {
        Cell *c = r->cells->pdata[i];
        if (!C(c->column)->visible)
            continue;
        if (o == ACROSS) {
            *min += C(c->column)->w;
            *nat += C(c->column)->w;
        } else {
            *min = MAX(*min, kg_measure(c->w, o, C(c->column)->w, FALSE));
            *nat = MAX(*nat, *min);
        }
    }
}
static void row_allocate(GtkWidget *w, int width, int height, int baseline) {
    Row *r = row_of(w);
    if (!V(r->view)->table) {
        kg_bin_allocate(w, width, height, baseline);
        return;
    }
    for (guint i = 0; i < r->cells->len; i++) {
        Cell *c = r->cells->pdata[i];
        if (C(c->column)->visible)
            kg_put_at(c->w, C(c->column)->x, 0, C(c->column)->w, height);
    }
}
static gboolean row_focus(GtkWidget *w, GtkDirectionType d) {
    GtkWidget *in = W(w)->focus_child;
    gboolean forward = d == GTK_DIR_TAB_FORWARD || d == GTK_DIR_RIGHT, back = d == GTK_DIR_TAB_BACKWARD || d == GTK_DIR_LEFT;
    if (in && gtk_widget_child_focus(in, d))
        return TRUE;
    if (gtk_widget_is_focus(w) || (in && forward)) {
        if (forward)
            for (GtkWidget *c = in ? W(in)->next : W(w)->first; c; c = W(c)->next)
                if (gtk_widget_child_focus(c, d))
                    return TRUE;
        return FALSE;
    }
    if (in)
        return back && gtk_widget_grab_focus(w);
    if (gtk_widget_get_focusable(w) && gtk_widget_grab_focus(w))
        return TRUE;
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        if (gtk_widget_child_focus(c, d))
            return TRUE;
    return FALSE;
}
static void row_class(gpointer c, gpointer data) {
    GtkWidgetClass *w = c;
    w->measure = row_measure;
    w->size_allocate = row_allocate;
    w->focus = row_focus;
}
static void row_pressed(GtkGestureClick *g, int n, double x, double y, Row *r);
static void row_released(GtkGestureClick *g, int n, double x, double y, Row *r);
static void row_entered(GtkEventControllerMotion *c, double x, double y, Row *r);

static void row_cells(Row *r) {
    GtkColumnView *t = V(r->view)->table;
    if (!t) {
        g_ptr_array_add(r->cells, cell_new(r->w, V(r->view)->makes, NULL));
        return;
    }
    for (guint i = 0; i < g_list_model_get_n_items(G_LIST_MODEL(T(t)->all)); i++) {
        GtkColumnViewColumn *column = g_list_model_get_item(G_LIST_MODEL(T(t)->all), i);
        GtkWidget *w = g_object_new(kg_subtype(GTK_TYPE_WIDGET, "KgCell", NULL), "css-name", "cell", "layout-manager",
                                    gtk_bin_layout_new(), "visible", C(column)->visible, NULL);
        gtk_widget_set_parent(w, r->w);
        g_ptr_array_add(r->cells, cell_new(w, C(column)->factory, column));
        gtk_widget_set_focusable(w, FALSE);
        g_object_unref(column);
    }
}
static Row *row_new(GtkWidget *v) {
    Row *r = g_new0(Row, 1);
    r->view = v;
    r->w = g_object_new(kg_subtype(GTK_TYPE_WIDGET, "GtkListItemWidget", (GClassInitFunc) row_class), "css-name",
                        GTK_IS_GRID_VIEW(v) ? "child" : "row", "focusable", TRUE, NULL);
    g_object_set_qdata(G_OBJECT(r->w), row_quark(), r);
    g_object_ref_sink(r->w);
    gtk_widget_add_css_class(r->w, "activatable");
    GtkGesture *g = gtk_gesture_click_new();
    g_signal_connect(g, "pressed", G_CALLBACK(row_pressed), r);
    g_signal_connect(g, "released", G_CALLBACK(row_released), r);
    gtk_widget_add_controller(r->w, GTK_EVENT_CONTROLLER(g));
    GtkEventController *c = gtk_event_controller_motion_new();
    g_signal_connect(c, "enter", G_CALLBACK(row_entered), r);
    gtk_widget_add_controller(r->w, c);
    r->cells = g_ptr_array_new_with_free_func(cell_free);
    row_cells(r);
    return r;
}
static void item_put(GtkListItem *i, guint pos, gpointer item, gboolean selected) {
    if (item != (gpointer) I(i)->item) {
        gtk_list_item__put_item(i, item);
    }
    gtk_list_item__put_position(i, pos);
    gtk_list_item__put_selected(i, selected);
}
static void drop_head(Row *r) {
    if (!r->head)
        return;
    factory_say(V(r->view)->makes_head, "unbind", r->header);
    factory_say(V(r->view)->makes_head, "teardown", r->header);
    GTK_LIST_HEADER_P(r->header)->holder = NULL;
    g_clear_object(&r->header);
    g_clear_pointer(&r->head, gtk_widget_unparent);
}
/* Rows at which a section starts have its title above them. */
static void update_head(Row *r) {
    GtkWidget *v = r->view;
    guint from = NOWHERE, to = 0;
    if (V(v)->makes_head && GTK_IS_SECTION_MODEL(V(v)->watched))
        gtk_section_model_get_section(GTK_SECTION_MODEL(V(v)->watched), r->pos, &from, &to);
    if (from != r->pos) {
        drop_head(r);
        return;
    }
    gboolean new = !r->head;
    if (new) {
        r->head = g_object_new(kg_subtype(GTK_TYPE_WIDGET, "GtkListHeaderWidget", NULL), "css-name", "header", "layout-manager",
                               gtk_bin_layout_new(), NULL);
        r->header = g_object_new(GTK_TYPE_LIST_HEADER, NULL);
        GTK_LIST_HEADER_P(r->header)->holder = r->head;
        factory_setup(V(v)->makes_head, r->header);
        put_child(r->head, GTK_LIST_HEADER_P(r->header)->child);
        gtk_widget_insert_before(r->head, v, r->w);
    } else {
        factory_say(V(v)->makes_head, "unbind", r->header);
    }
    gpointer item = g_list_model_get_item(G_LIST_MODEL(V(v)->watched), r->pos);
    gtk_list_header__put_item(r->header, item);
    gtk_list_header__put_start(r->header, from);
    gtk_list_header__put_end(r->header, to);
    gtk_list_header__put_n_items(r->header, to - from);
    g_clear_object(&item);
    factory_say(V(v)->makes_head, "bind", r->header);
}
static void row_bind(Row *r, guint pos) {
    GtkWidget *v = r->view;
    gpointer item = g_list_model_get_item(G_LIST_MODEL(V(v)->watched), pos);
    gboolean selected = gtk_selection_model_is_selected(V(v)->watched, pos);
    r->pos = pos;
    for (guint i = 0; i < r->cells->len; i++) {
        Cell *c = r->cells->pdata[i];
        item_put(c->item, pos, item, selected);
        factory_say(c->by, "bind", c->item);
    }
    kg_state(r->w, GTK_STATE_FLAG_SELECTED, selected);
    g_clear_object(&item);
}
static void row_unbind(Row *r) {
    drop_head(r);
    for (guint i = 0; i < r->cells->len; i++) {
        Cell *c = r->cells->pdata[i];
        factory_say(c->by, "unbind", c->item);
        item_put(c->item, NOWHERE, NULL, FALSE);
    }
    kg_state(r->w, GTK_STATE_FLAG_SELECTED | GTK_STATE_FLAG_PRELIGHT | GTK_STATE_FLAG_ACTIVE, FALSE);
    r->pos = NOWHERE;
}
static void row_free(Row *r) {
    g_ptr_array_unref(r->cells);
    if (W(r->w)->parent)
        gtk_widget_unparent(r->w);
    g_object_unref(r->w);
    g_free(r);
}
static Row *need_row(GtkWidget *v, guint pos) {
    guint i = row_index(v, pos);
    GPtrArray *rows = V(v)->rows;
    Row *r = i < rows->len ? rows->pdata[i] : NULL;
    if (r && r->pos == pos)
        return r;
    gboolean used = V(v)->spare->len > 0;
    r = used ? g_ptr_array_remove_index(V(v)->spare, V(v)->spare->len - 1) : row_new(v);
    g_ptr_array_insert(rows, i, r);
    gtk_widget_insert_after(r->w, v, i ? ((Row *) rows->pdata[i - 1])->w : NULL);
    gtk_widget_set_child_visible(r->w, TRUE);
    row_bind(r, pos);
    update_head(r);
    return r;
}
static void let_row_go(GtkWidget *v, guint i) {
    Row *r = g_ptr_array_remove_index(V(v)->rows, i);
    row_unbind(r);
    if (V(v)->spare->len < 30) {
        gtk_widget_set_child_visible(r->w, FALSE);
        g_ptr_array_add(V(v)->spare, r);
    } else {
        row_free(r);
    }
}
static void drop_rows(GtkWidget *v) {
    while (V(v)->rows->len) {
        Row *r = g_ptr_array_remove_index(V(v)->rows, V(v)->rows->len - 1);
        row_unbind(r);
        row_free(r);
    }
    while (V(v)->spare->len)
        row_free(g_ptr_array_remove_index(V(v)->spare, V(v)->spare->len - 1));
}

/* ---- Lines: a row, or as many as there are columns of a grid ---- */

static guint lines(GtkWidget *v) {
    return (V(v)->n + V(v)->columns - 1) / V(v)->columns;
}
static double line_size(GtkWidget *v, guint line) {
    int s = line < V(v)->sizes->len ? g_array_index(V(v)->sizes, int, line) : 0;
    return s ? s : V(v)->guess;
}
static double line_top(GtkWidget *v, guint line) {
    double y = 0;
    for (guint i = 0; i < line; i++)
        y += line_size(v, i);
    return y;
}
static guint line_at(GtkWidget *v, double y, double *top) {
    guint n = lines(v), i;
    double at = 0;
    for (i = 0; i + 1 < n && at + line_size(v, i) <= y; i++)
        at += line_size(v, i);
    *top = at;
    return i;
}
static void forget_sizes(GtkWidget *v) {
    guint n = lines(v);
    g_array_set_size(V(v)->sizes, 0);
    g_array_set_size(V(v)->sizes, n);
}
static GtkOrientation along(GtkWidget *v) {
    return V(v)->orientation;
}
static GtkAdjustment *scroll_of(GtkWidget *v, GtkOrientation o) {
    return o == DOWN ? V(v)->vadjustment : V(v)->hadjustment;
}
/* Whether things are as large as they like, or only as they have to be. */
static gboolean likes(GtkWidget *v, GtkOrientation o) {
    return (o == DOWN ? V(v)->vscroll_policy : V(v)->hscroll_policy) == GTK_SCROLL_NATURAL;
}
/* Makes the rows of a line and says how high it is. */
static int measure_line(GtkWidget *v, guint line, int across) {
    guint cols = V(v)->columns;
    int size = 1, w = MAX(across / (int) cols, 1);
    for (guint i = line * cols; i < (line + 1) * cols && i < V(v)->n; i++) {
        Row *r = need_row(v, i);
        int h = kg_measure(r->w, along(v), across < 0 ? -1 : w, likes(v, along(v)));
        if (r->head)
            h += kg_measure(r->head, along(v), across, FALSE);
        size = MAX(size, h);
    }
    return size;
}
static gboolean line_known(GtkWidget *v, guint line, int size) {
    int *had = &g_array_index(V(v)->sizes, int, line);
    if (*had == size)
        return TRUE;
    *had = size;
    double all = 0;
    int n = 0;
    for (guint i = 0; i < V(v)->rows->len; i += V(v)->columns) {
        int s = g_array_index(V(v)->sizes, int, ((Row *) V(v)->rows->pdata[i])->pos / V(v)->columns);
        all += s;
        n += s > 0;
    }
    if (n)
        V(v)->guess = all / n;
    return FALSE;
}

static int widest(GtkWidget *v, gboolean natural) {
    int all = 0;
    for (guint i = 0; i < V(v)->rows->len; i++) {
        Row *r = V(v)->rows->pdata[i];
        all = MAX(all, kg_measure(r->w, !along(v), -1, natural));
        if (r->head)
            all = MAX(all, kg_measure(r->head, !along(v), -1, natural));
    }
    return all;
}
static void view_measure(GtkWidget *v, GtkOrientation o, int size, int *min, int *nat, int *mb, int *nb) {
    if (!V(v)->n)
        return;
    /* A few, so that there is something to go by */
    guint some = !V(v)->across ? 20 : !V(v)->rows->len;
    for (guint i = 0; i < MIN(V(v)->n, some); i++)
        need_row(v, i);
    if (o != along(v)) {
        *min = widest(v, FALSE) * V(v)->least;
        *nat = MAX(widest(v, TRUE) * MIN(V(v)->most, V(v)->n), *min);
        return;
    }
    guint n = lines(v), cols = V(v)->columns;
    double all = 0;
    if (V(v)->most > 1 && size > 0) {
        cols = CLAMP(size / MAX(widest(v, likes(v, !along(v))), 1), V(v)->least, V(v)->most);
        n = (V(v)->n + cols - 1) / cols;
    }
    double tallest = 0, sum = 0;
    for (guint i = 0; i < V(v)->rows->len; i++) {
        Row *r = V(v)->rows->pdata[i];
        int s = kg_measure(r->w, o, size < 0 ? -1 : size / (int) cols, likes(v, o)) + (r->head ? kg_measure(r->head, o, size, FALSE) : 0);
        sum += s;
        tallest = MAX(tallest, s);
    }
    if (V(v)->most > 1)
        all = tallest * n;
    else
        all = V(v)->rows->len ? sum / V(v)->rows->len * n : 0;
    *min = MIN(tallest, all);
    *nat = MAX(MIN(all, 1e6), *min);
}
static void view_allocate(GtkWidget *v, int width, int height, int baseline) {
    GtkListBaseFields *f = V(v);
    gboolean down = along(v) == DOWN;
    int room = down ? height : width, across = down ? width : height;
    if (f->busy)
        return;
    f->busy = TRUE;
    if (!f->n) {
        for (guint i = f->rows->len; i--;)
            let_row_go(v, i);
        kg_set_scrolling(f->hadjustment, width, width);
        kg_set_scrolling(f->vadjustment, height, height);
        f->busy = FALSE;
        return;
    }
    need_row(v, MIN(f->anchor, f->n - 1));
    int least = widest(v, FALSE), wide = MAX(across, least * (int) f->least);
    guint cols = f->most > 1 ? CLAMP(across / MAX(widest(v, likes(v, !along(v))), 1), f->least, f->most) : 1;
    if (cols != f->columns || f->sizes->len != (f->n + cols - 1) / cols) {
        f->columns = cols;
        forget_sizes(v);
    } else if (wide != f->across) {
        forget_sizes(v);
    }
    f->across = wide;
    f->anchor = MIN(f->anchor, f->n - 1);
    guint first = 0, last = 0, n = lines(v);
    double top = 0, start = 0;
    for (int tries = 0; tries < 12; tries++) {
        double all = line_top(v, n);
        top = line_top(v, f->anchor / cols) + f->delta;
        gboolean held = top < 0 || top > all - room;
        top = CLAMP(top, 0, MAX(0, all - room));
        first = line_at(v, top, &start);
        if (held || f->delta < 0) {
            f->anchor = first * cols;
            f->delta = top - start;
        }
        gboolean same = TRUE;
        double y = start;
        for (last = first; last < n; last++) {
            same &= line_known(v, last, measure_line(v, last, wide));
            y += line_size(v, last);
            if (y > top + room)
                break;
        }
        last = MIN(last, n - 1);
        if (same)
            break;
    }
    guint from = first * cols, to = MIN((last + 1) * cols, f->n) - 1;
    for (guint i = f->rows->len; i--;) {
        Row *r = f->rows->pdata[i];
        if ((r->pos < from || r->pos > to) && !(gtk_widget_get_state_flags(r->w) & GTK_STATE_FLAG_FOCUS_WITHIN))
            let_row_go(v, i);
    }
    kg_set_scrolling(scroll_of(v, along(v)), line_top(v, n), room);
    if (scroll_of(v, along(v)))
        gtk_adjustment_set_value(scroll_of(v, along(v)), top);
    kg_set_scrolling(scroll_of(v, !along(v)), wide, across);
    GtkAdjustment *side = scroll_of(v, !along(v));
    double shift = side ? A(side)->value : 0;
    int w = wide / cols;
    for (guint i = 0; i < f->rows->len; i++) {
        Row *r = f->rows->pdata[i];
        guint line = r->pos / cols;
        int y = round(line_top(v, line) - top), size = line_size(v, line), x = (r->pos % cols) * w - shift;
        if (r->head) {
            int h = kg_measure(r->head, along(v), wide, FALSE);
            kg_put_at(r->head, down ? -shift : y, down ? y : -shift, down ? wide : h, down ? h : wide);
            y += h;
            size -= h;
        }
        kg_put_at(r->w, down ? x : y, down ? y : x, down ? w : size, down ? size : w);
    }
    f->busy = FALSE;
}
static void view_scrolled(GtkAdjustment *a, GtkWidget *v) {
    GtkListBaseFields *f = V(v);
    if (f->busy)
        return;
    if (a == scroll_of(v, along(v)) && f->n) {
        double top;
        guint line = line_at(v, A(a)->value, &top);
        f->anchor = line * f->columns;
        f->delta = A(a)->value - top;
    }
    gtk_widget_queue_allocate(v);
}
/* So that a row can be seen. It is there after this, but not in its place yet. */
static Row *reach(GtkWidget *v, guint pos) {
    GtkListBaseFields *f = V(v);
    int room = gtk_widget_get_size(v, along(v));
    if (pos >= f->n)
        return NULL;
    if (f->sizes->len != lines(v))
        forget_sizes(v);
    guint line = pos / f->columns;
    line_known(v, line, measure_line(v, line, f->across ? f->across : -1));
    double top = line_top(v, f->anchor / f->columns) + f->delta, at = line_top(v, line), size = line_size(v, line);
    if (at < top) {
        f->anchor = pos;
        f->delta = 0;
    } else if (room && at + size > top + room) {
        f->anchor = pos;
        f->delta = MIN(0, size - room);
    }
    gtk_widget_queue_allocate(v);
    return need_row(v, pos);
}
void kg_list_reach(GtkWidget *v, GtkWidget *w) {
    while (w && W(w)->parent != v)
        w = W(w)->parent;
    Row *r = w ? row_of(w) : NULL;
    if (r && r->pos != NOWHERE && !V(v)->busy)
        reach(v, r->pos);
}

/* ---- The model ---- */

static void view_items(GListModel *m, guint at, guint gone, guint added, GtkWidget *v) {
    GtkListBaseFields *f = V(v);
    gboolean had_focus = FALSE;
    f->n = f->n - gone + added;
    for (guint i = f->rows->len; i--;) {
        Row *r = f->rows->pdata[i];
        if (r->pos >= at + gone) {
            r->pos += added - gone;
            for (guint k = 0; k < r->cells->len; k++)
                gtk_list_item__put_position(((Cell *) r->cells->pdata[k])->item, r->pos);
        } else if (r->pos >= at) {
            had_focus |= (gtk_widget_get_state_flags(r->w) & GTK_STATE_FLAG_FOCUS_WITHIN) != 0;
            let_row_go(v, i);
        }
    }
    for (guint i = 0; i < f->rows->len; i++)
        update_head(f->rows->pdata[i]);
    if (f->columns == 1 && at + gone <= f->sizes->len) {
        if (gone)
            g_array_remove_range(f->sizes, at, gone);
        int *zeros = g_new0(int, added + 1);
        g_array_insert_vals(f->sizes, at, zeros, added);
        g_free(zeros);
    } else {
        forget_sizes(v);
    }
    guint *all[] = {&f->anchor, &f->now, &f->from};
    for (int i = 0; i < 3; i++)
        if (*all[i] != NOWHERE) {
            if (all[i] == &f->anchor && f->delta <= 0 && *all[i] <= at)
                *all[i] = MIN(*all[i], f->n ? f->n - 1 : 0); /* At the top it stays there. */
            else if (*all[i] >= at + gone)
                *all[i] += added - gone;
            else if (*all[i] >= at)
                *all[i] = MIN(*all[i], f->n ? f->n - 1 : 0);
        }
    if (had_focus && f->n && gtk_widget_get_mapped(v)) {
        Row *r = reach(v, MIN(f->now == NOWHERE ? at : f->now, f->n - 1));
        if (r)
            gtk_widget_grab_focus(r->w);
    }
    gtk_widget_queue_resize(v);
}
static void view_selected(GtkSelectionModel *m, guint at, guint n, GtkWidget *v) {
    for (guint i = row_index(v, at); i < V(v)->rows->len; i++) {
        Row *r = V(v)->rows->pdata[i];
        if (r->pos >= at + n)
            break;
        gboolean on = gtk_selection_model_is_selected(m, r->pos);
        for (guint k = 0; k < r->cells->len; k++)
            gtk_list_item__put_selected(((Cell *) r->cells->pdata[k])->item, on);
        kg_state(r->w, GTK_STATE_FLAG_SELECTED, on);
    }
}
static void view_model(GtkWidget *v, GtkSelectionModel *m) {
    GtkListBaseFields *f = V(v);
    guint old = f->n;
    if (f->watched == m)
        return;
    if (f->watched) {
        g_signal_handlers_disconnect_by_func(f->watched, view_items, v);
        g_signal_handlers_disconnect_by_func(f->watched, view_selected, v);
    }
    for (guint i = f->rows->len; i--;)
        let_row_go(v, i);
    GtkSelectionModel *before = f->watched;
    f->watched = m ? g_object_ref(m) : NULL;
    if (m) {
        g_signal_connect(m, "items-changed", G_CALLBACK(view_items), v);
        g_signal_connect(m, "selection-changed", G_CALLBACK(view_selected), v);
    }
    f->anchor = 0;
    f->delta = 0;
    f->now = f->from = NOWHERE;
    view_items(NULL, 0, old, m ? g_list_model_get_n_items(G_LIST_MODEL(m)) : 0, v);
    g_clear_object(&before);
}
static void view_factory(GtkWidget *v, GtkListItemFactory *f) {
    drop_rows(v);
    g_set_object(&V(v)->makes, f);
    gtk_widget_queue_resize(v);
}
static void view_headers(GtkWidget *v, GtkListItemFactory *f) {
    for (guint i = 0; i < V(v)->rows->len; i++)
        drop_head(V(v)->rows->pdata[i]);
    g_set_object(&V(v)->makes_head, f);
    for (guint i = 0; i < V(v)->rows->len; i++)
        update_head(V(v)->rows->pdata[i]);
    forget_sizes(v);
    gtk_widget_queue_resize(v);
}

/* ---- Picking ---- */

static void pick(GtkWidget *v, guint pos, gboolean modify, gboolean extend) {
    GtkSelectionModel *m = V(v)->watched;
    if (extend && V(v)->from != NOWHERE) {
        guint a = MIN(V(v)->from, pos), b = MAX(V(v)->from, pos);
        if (gtk_selection_model_select_range(m, a, b - a + 1, !modify))
            return;
    }
    if (modify && gtk_selection_model_is_selected(m, pos))
        gtk_selection_model_unselect_item(m, pos);
    else
        gtk_selection_model_select_item(m, pos, !modify);
    V(v)->from = pos;
}
static void use(GtkWidget *v, guint pos) {
    g_signal_emit_by_name(V(v)->table ? GTK_WIDGET(V(v)->table) : v, "activate", pos);
}
static gboolean can(Row *r, gboolean use) {
    GtkListItem *i = r->cells->len ? ((Cell *) r->cells->pdata[0])->item : NULL;
    return !i || (use ? I(i)->activatable : I(i)->selectable);
}
static void row_pressed(GtkGestureClick *g, int n, double x, double y, Row *r) {
    GtkWidget *v = r->view;
    GdkModifierType m = gtk_event_controller_get_current_event_state(GTK_EVENT_CONTROLLER(g));
    if (r->pos == NOWHERE)
        return;
    if (gtk_gesture_single_get_current_button(GTK_GESTURE_SINGLE(g)) != GDK_BUTTON_PRIMARY)
        return;
    g_object_ref(v);
    kg_state(r->w, GTK_STATE_FLAG_ACTIVE, TRUE);
    guint pos = r->pos;
    V(v)->now = pos;
    if (gtk_widget_get_focusable(r->w))
        gtk_widget_grab_focus(r->w);
    if (!V(v)->one_click) {
        if (n == 1 && can(r, FALSE))
            pick(v, pos, (m & GDK_CONTROL_MASK) != 0, (m & GDK_SHIFT_MASK) != 0);
        if (n == 2 && can(r, TRUE)) {
            gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
            use(v, pos);
        }
    }
    g_object_unref(v);
}
static void row_released(GtkGestureClick *g, int n, double x, double y, Row *r) {
    GtkWidget *v = r->view;
    kg_state(r->w, GTK_STATE_FLAG_ACTIVE, FALSE);
    if (r->pos == NOWHERE || !V(v)->one_click || !can(r, TRUE) || !gtk_widget_contains(r->w, x, y))
        return;
    g_object_ref(v);
    guint pos = r->pos;
    pick(v, pos, FALSE, FALSE);
    use(v, pos);
    g_object_unref(v);
}
static void row_entered(GtkEventControllerMotion *c, double x, double y, Row *r) {
    if (V(r->view)->one_click && r->pos != NOWHERE && can(r, FALSE))
        pick(r->view, r->pos, FALSE, FALSE);
}

/* ---- Keys ---- */

static void go(GtkWidget *v, guint pos, gboolean select, gboolean modify, gboolean extend) {
    Row *r = reach(v, pos);
    if (!r)
        return;
    V(v)->now = pos;
    if (!gtk_widget_grab_focus(r->w))
        gtk_widget_child_focus(r->w, GTK_DIR_TAB_FORWARD);
    if (select && can(r, FALSE))
        pick(v, pos, modify, extend);
}
static guint current(GtkWidget *v) {
    GtkListBaseFields *f = V(v);
    for (guint i = 0; i < f->rows->len; i++) {
        Row *r = f->rows->pdata[i];
        if (gtk_widget_get_state_flags(r->w) & GTK_STATE_FLAG_FOCUS_WITHIN)
            return r->pos;
    }
    return f->now != NOWHERE && f->now < f->n ? f->now : MIN(f->anchor, f->n ? f->n - 1 : 0);
}
static gboolean move(GtkWidget *w, GVariant *args, gpointer data) {
    GtkWidget *v = view_of(w);
    GtkListBaseFields *f = V(v);
    guint key;
    gboolean modify, extend;
    g_variant_get(args, "(ubb)", &key, &modify, &extend);
    if (!f->n)
        return FALSE;
    gint64 pos = current(v), by = 0;
    gboolean down = along(v) == DOWN;
    int cols = f->columns;
    switch (key) {
        case GDK_KEY_Up:
            by = down ? -cols : cols > 1 ? -1 : 0;
            break;
        case GDK_KEY_Down:
            by = down ? cols : cols > 1 ? 1 : 0;
            break;
        case GDK_KEY_Left:
            by = !down ? -cols : f->most > 1 ? -1 : 0;
            break;
        case GDK_KEY_Right:
            by = !down ? cols : f->most > 1 ? 1 : 0;
            break;
        case GDK_KEY_Home:
            by = -pos;
            break;
        case GDK_KEY_End:
            by = f->n - 1 - pos;
            break;
        case GDK_KEY_Page_Up:
        case GDK_KEY_Page_Down:
            by = MAX(1, (int) (gtk_widget_get_size(v, along(v)) / MAX(f->guess, 1))) * cols * (key == GDK_KEY_Page_Up ? -1 : 1);
            by = CLAMP(pos + by, 0, (gint64) f->n - 1) - pos;
            break;
    }
    if (!by)
        return key != GDK_KEY_Left && key != GDK_KEY_Right;
    if (pos + by < 0 || pos + by >= f->n) {
        if (by > 0 && cols > 1 && pos / cols < lines(v) - 1)
            by = f->n - 1 - pos;
        else
            return !gtk_widget_keynav_failed(w, by < 0 ? GTK_DIR_UP : GTK_DIR_DOWN) || TRUE;
    }
    go(v, pos + by, !modify || extend, FALSE, extend);
    return TRUE;
}
static gboolean view_focus(GtkWidget *v, GtkDirectionType d) {
    GtkWidget *in = W(v)->focus_child;
    GtkListBaseFields *f = V(v);
    if (!f->n)
        return FALSE;
    if (!in) {
        guint pos = f->now;
        if (pos == NOWHERE || pos >= f->n) {
            GtkBitset *b = gtk_selection_model_get_selection(f->watched);
            pos = gtk_bitset_is_empty(b) ? MIN(f->anchor + (f->delta > 0 ? f->columns : 0), f->n - 1) : gtk_bitset_get_minimum(b);
            gtk_bitset_unref(b);
        }
        Row *r = reach(v, pos);
        f->now = pos;
        return r && gtk_widget_child_focus(r->w, d);
    }
    if (gtk_widget_child_focus(in, d))
        return TRUE;
    gboolean tab = d == GTK_DIR_TAB_FORWARD || d == GTK_DIR_TAB_BACKWARD;
    gint64 pos = current(v), by = 0;
    if (tab)
        by = f->tab == GTK_LIST_TAB_ALL ? d == GTK_DIR_TAB_FORWARD ? 1 : -1 : 0;
    else if (d == GTK_DIR_UP || d == GTK_DIR_DOWN)
        by = d == GTK_DIR_UP ? -(int) f->columns : f->columns;
    else if (f->most > 1)
        by = d == GTK_DIR_LEFT ? -1 : 1;
    if (!by || pos + by < 0 || pos + by >= f->n)
        return FALSE;
    go(v, pos + by, FALSE, FALSE, FALSE);
    return TRUE;
}
static gboolean view_grab(GtkWidget *w) {
    GtkWidget *v = view_of(w);
    if (!V(v)->n)
        return FALSE;
    go(v, current(v), FALSE, FALSE, FALSE);
    return TRUE;
}
static void view_action(GtkWidget *w, const char *name, GVariant *args) {
    GtkWidget *v = view_of(w);
    guint pos;
    gboolean modify, extend;
    if (!V(v)->watched)
        return;
    if (!strcmp(name, "list.select-item")) {
        g_variant_get(args, "(ubb)", &pos, &modify, &extend);
        pick(v, pos, modify, extend);
    } else if (!strcmp(name, "list.activate-item")) {
        use(v, g_variant_get_uint32(args));
    } else if (!strcmp(name, "list.scroll-to-item")) {
        reach(v, g_variant_get_uint32(args));
    } else if (!strcmp(name, "list.select-all")) {
        gtk_selection_model_select_all(V(v)->watched);
    } else {
        gtk_selection_model_unselect_all(V(v)->watched);
    }
}
static gboolean enter_key(GtkWidget *w, GVariant *args, gpointer data) {
    GtkWidget *v = view_of(w);
    Row *r = live_row(v, current(v));
    if (!r || !gtk_widget_is_focus(r->w) || !can(r, TRUE))
        return FALSE;
    use(v, r->pos);
    return TRUE;
}
static gboolean space_key(GtkWidget *w, GVariant *args, gpointer data) {
    GtkWidget *v = view_of(w);
    Row *r = live_row(v, current(v));
    if (!r || !gtk_widget_is_focus(r->w) || !can(r, FALSE))
        return FALSE;
    gboolean modify, extend;
    g_variant_get(args, "(bb)", &modify, &extend);
    pick(v, r->pos, modify, extend);
    return TRUE;
}
static void view_keys(GtkWidgetClass *c) {
    static const guint keys[][2] = {{GDK_KEY_Up, GDK_KEY_KP_Up}, {GDK_KEY_Down, GDK_KEY_KP_Down}, {GDK_KEY_Left, GDK_KEY_KP_Left},
                                    {GDK_KEY_Right, GDK_KEY_KP_Right}, {GDK_KEY_Home, GDK_KEY_KP_Home}, {GDK_KEY_End, GDK_KEY_KP_End},
                                    {GDK_KEY_Page_Up, GDK_KEY_KP_Page_Up}, {GDK_KEY_Page_Down, GDK_KEY_KP_Page_Down}};
    for (guint i = 0; i < G_N_ELEMENTS(keys); i++)
        for (int k = 0; k < 2; k++)
            for (int m = 0; m < 4; m++)
                gtk_widget_class_add_binding(c, keys[i][k], (m & 1 ? GDK_CONTROL_MASK : 0) | (m & 2 ? GDK_SHIFT_MASK : 0), move,
                                             "(ubb)", keys[i][0], m & 1, m & 2);
    gtk_widget_class_add_binding(c, GDK_KEY_Return, 0, enter_key, NULL);
    gtk_widget_class_add_binding(c, GDK_KEY_KP_Enter, 0, enter_key, NULL);
    gtk_widget_class_add_binding(c, GDK_KEY_ISO_Enter, 0, enter_key, NULL);
    for (int m = 0; m < 4; m++)
        gtk_widget_class_add_binding(c, GDK_KEY_space, (m & 1 ? GDK_CONTROL_MASK : 0) | (m & 2 ? GDK_SHIFT_MASK : 0), space_key,
                                     "(bb)", m & 1, m & 2);
    gtk_widget_class_install_action(c, "list.select-item", "(ubb)", view_action);
    gtk_widget_class_install_action(c, "list.activate-item", "u", view_action);
    gtk_widget_class_install_action(c, "list.scroll-to-item", "u", view_action);
    gtk_widget_class_install_action(c, "list.select-all", NULL, view_action);
    gtk_widget_class_install_action(c, "list.unselect-all", NULL, view_action);
    gtk_widget_class_add_binding_action(c, GDK_KEY_a, GDK_CONTROL_MASK, "list.select-all", NULL);
    gtk_widget_class_add_binding_action(c, GDK_KEY_a, GDK_CONTROL_MASK | GDK_SHIFT_MASK, "list.unselect-all", NULL);
}

/* ---- GtkListBase ---- */

static GtkSizeRequestMode view_mode(GtkWidget *v) {
    return along(v) == DOWN ? GTK_SIZE_REQUEST_HEIGHT_FOR_WIDTH : GTK_SIZE_REQUEST_WIDTH_FOR_HEIGHT;
}
static void view_dispose(GObject *o) {
    GtkWidget *v = GTK_WIDGET(o);
    view_model(v, NULL);
    view_headers(v, NULL);
    drop_rows(v);
    g_clear_object(&V(v)->makes);
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->dispose(o);
}
void gtk_list_base__class_init(GtkWidgetClass *o) {
    GtkWidgetClass *c = GTK_WIDGET_CLASS(o);
    G_OBJECT_CLASS(o)->dispose = view_dispose;
    c->measure = view_measure;
    c->size_allocate = view_allocate;
    c->get_request_mode = view_mode;
    c->focus = view_focus;
    c->grab_focus = view_grab;
    view_keys(c);
}
void gtk_list_base__init(GtkListBase *v) {
    GtkListBaseFields *f = V(v);
    f->orientation = DOWN;
    f->rows = g_ptr_array_new();
    f->spare = g_ptr_array_new();
    f->sizes = g_array_new(FALSE, TRUE, sizeof(int));
    f->columns = f->least = f->most = 1;
    f->guess = 24;
    f->now = f->from = NOWHERE;
    gtk_widget_set_overflow(GTK_WIDGET(v), GTK_OVERFLOW_HIDDEN);
}
void gtk_list_base__finalize(GtkListBase *v) {
    g_ptr_array_unref(V(v)->rows);
    g_ptr_array_unref(V(v)->spare);
    g_array_unref(V(v)->sizes);
}
void gtk_list_base__changed(GtkListBase *v, int prop) {
    GtkWidget *me = GTK_WIDGET(v);
    if (prop == P_GTK_LIST_BASE_HADJUSTMENT)
        kg_scroll_property(me, V(v)->hadjustment, &V(v)->ids[0], G_CALLBACK(view_scrolled));
    else if (prop == P_GTK_LIST_BASE_VADJUSTMENT)
        kg_scroll_property(me, V(v)->vadjustment, &V(v)->ids[1], G_CALLBACK(view_scrolled));
    gtk_widget_queue_resize(me);
}
static void scroll_to(GtkWidget *v, guint pos, GtkListScrollFlags flags, GtkScrollInfo *info) {
    if (pos < V(v)->n) {
        reach(v, pos);
        if (flags & GTK_LIST_SCROLL_FOCUS)
            go(v, pos, FALSE, FALSE, FALSE);
        if (flags & GTK_LIST_SCROLL_SELECT)
            pick(v, pos, FALSE, FALSE);
    }
    if (info)
        gtk_scroll_info_unref(info);
}

/* ---- GtkListView ---- */

#define LV(v) GTK_LIST_VIEW_P(v)
void gtk_list_view__class_init(GtkWidgetClass *c) {
    gtk_widget_class_set_css_name(GTK_WIDGET_CLASS(c), "listview");
}
void gtk_list_view__init(GtkListView *v) {
    gtk_widget_add_css_class(GTK_WIDGET(v), "view");
}
void gtk_list_view__changed(GtkListView *v, int prop) {
    GtkWidget *w = GTK_WIDGET(v);
    switch (prop) {
        case P_GTK_LIST_VIEW_MODEL:
            view_model(w, LV(v)->model);
            break;
        case P_GTK_LIST_VIEW_FACTORY:
            view_factory(w, LV(v)->factory);
            break;
        case P_GTK_LIST_VIEW_HEADER_FACTORY:
            view_headers(w, LV(v)->header_factory);
            break;
        case P_GTK_LIST_VIEW_SHOW_SEPARATORS:
            kg_class_if(w, "separators", LV(v)->show_separators);
            break;
        case P_GTK_LIST_VIEW_SINGLE_CLICK_ACTIVATE:
            V(v)->one_click = LV(v)->single_click_activate;
            break;
        case P_GTK_LIST_VIEW_TAB_BEHAVIOR:
            V(v)->tab = LV(v)->tab_behavior;
            break;
    }
}
void gtk_list_view_scroll_to(GtkListView *v, guint pos, GtkListScrollFlags flags, GtkScrollInfo *info) {
    scroll_to(GTK_WIDGET(v), pos, flags, info);
}

/* ---- GtkGridView ---- */

#define GV(v) GTK_GRID_VIEW_P(v)
void gtk_grid_view__class_init(GtkWidgetClass *c) {
    gtk_widget_class_set_css_name(GTK_WIDGET_CLASS(c), "gridview");
}
void gtk_grid_view__init(GtkGridView *v) {
    gtk_widget_add_css_class(GTK_WIDGET(v), "view");
    GV(v)->min_columns = 1;
    V(v)->most = GV(v)->max_columns = 7;
}
void gtk_grid_view__changed(GtkGridView *v, int prop) {
    GtkWidget *w = GTK_WIDGET(v);
    switch (prop) {
        case P_GTK_GRID_VIEW_MODEL:
            view_model(w, GV(v)->model);
            break;
        case P_GTK_GRID_VIEW_FACTORY:
            view_factory(w, GV(v)->factory);
            break;
        case P_GTK_GRID_VIEW_MIN_COLUMNS:
        case P_GTK_GRID_VIEW_MAX_COLUMNS:
            V(v)->least = MAX(GV(v)->min_columns, 1);
            V(v)->most = MAX(GV(v)->max_columns, V(v)->least);
            gtk_widget_queue_resize(w);
            break;
        case P_GTK_GRID_VIEW_SINGLE_CLICK_ACTIVATE:
            V(v)->one_click = GV(v)->single_click_activate;
            break;
        case P_GTK_GRID_VIEW_TAB_BEHAVIOR:
            V(v)->tab = GV(v)->tab_behavior;
            break;
    }
}
void gtk_grid_view_scroll_to(GtkGridView *v, guint pos, GtkListScrollFlags flags, GtkScrollInfo *info) {
    scroll_to(GTK_WIDGET(v), pos, flags, info);
}

/* ---- GtkColumnViewSorter: by the titles that were clicked, the last one first ---- */

#define CS(s) GTK_COLUMN_VIEW_SORTER_P(s)
static GtkOrdering by_columns(GtkSorter *s, gpointer a, gpointer b) {
    for (guint i = 0; i < CS(s)->by->len; i++) {
        GtkSorter *one = C(CS(s)->by->pdata[i])->sorter;
        GtkOrdering d = one ? gtk_sorter_compare(one, a, b) : GTK_ORDERING_EQUAL;
        if (d)
            return g_array_index(CS(s)->down, GtkSortType, i) == GTK_SORT_DESCENDING ? -d : d;
    }
    return GTK_ORDERING_EQUAL;
}
static GtkSorterOrder columns_order(GtkSorter *s) {
    return CS(s)->by->len ? GTK_SORTER_ORDER_PARTIAL : GTK_SORTER_ORDER_NONE;
}
void gtk_column_view_sorter__class_init(GtkColumnViewSorterClass *c) {
    GTK_SORTER_CLASS(c)->compare = by_columns;
    GTK_SORTER_CLASS(c)->get_order = columns_order;
}
void gtk_column_view_sorter__init(GtkColumnViewSorter *s) {
    CS(s)->by = g_ptr_array_new_with_free_func(g_object_unref);
    CS(s)->down = g_array_new(FALSE, FALSE, sizeof(GtkSortType));
}
void gtk_column_view_sorter__finalize(GtkColumnViewSorter *s) {
    g_ptr_array_unref(CS(s)->by);
    g_array_unref(CS(s)->down);
}
guint gtk_column_view_sorter_get_n_sort_columns(GtkColumnViewSorter *s) {
    return CS(s)->by->len;
}
GtkColumnViewColumn *gtk_column_view_sorter_get_nth_sort_column(GtkColumnViewSorter *s, guint i, GtkSortType *how) {
    if (i >= CS(s)->by->len) {
        *how = GTK_SORT_ASCENDING;
        return NULL;
    }
    *how = g_array_index(CS(s)->down, GtkSortType, i);
    return CS(s)->by->pdata[i];
}

/* ---- GtkColumnView ---- */

static guint column_count(gpointer t) {
    return g_list_model_get_n_items(G_LIST_MODEL(T(t)->all));
}
/* Not a reference, since the list has one. */
static GtkColumnViewColumn *column_at(gpointer t, guint i) {
    GtkColumnViewColumn *c = g_list_model_get_item(G_LIST_MODEL(T(t)->all), i);
    g_object_unref(c);
    return c;
}
static void show_order(GtkColumnView *t) {
    GtkColumnViewSorter *s = GTK_COLUMN_VIEW_SORTER(T(t)->sorter);
    for (guint i = 0; i < column_count(t); i++) {
        GtkColumnViewColumn *c = column_at(t, i);
        gboolean first = CS(s)->by->len && CS(s)->by->pdata[0] == c, down = FALSE;
        if (!C(c)->arrow)
            continue;
        if (first)
            down = g_array_index(CS(s)->down, GtkSortType, 0) == GTK_SORT_DESCENDING;
        gtk_widget_set_opacity(C(c)->arrow, first ? 1 : 0);
        gtk_widget_set_visible(C(c)->arrow, C(c)->sorter != NULL);
        gtk_image_set_from_icon_name(GTK_IMAGE(C(c)->arrow), down ? "pan-down-symbolic" : "pan-up-symbolic");
    }
    gtk_column_view_sorter__put_primary_sort_column(s, CS(s)->by->len ? CS(s)->by->pdata[0] : NULL);
    gtk_column_view_sorter__put_primary_sort_order(s, CS(s)->by->len ? g_array_index(CS(s)->down, GtkSortType, 0) : 0);
}
static void sort_by(GtkColumnView *t, GtkColumnViewColumn *c, GtkSortType how) {
    GtkSorter *s = T(t)->sorter;
    guint i;
    if (!c) {
        g_ptr_array_set_size(CS(s)->by, 0);
        g_array_set_size(CS(s)->down, 0);
    } else {
        g_object_ref(c);
        if (g_ptr_array_find(CS(s)->by, c, &i)) {
            g_ptr_array_remove_index(CS(s)->by, i);
            g_array_remove_index(CS(s)->down, i);
        }
        g_ptr_array_insert(CS(s)->by, 0, c);
        g_array_prepend_val(CS(s)->down, how);
    }
    show_order(t);
    gtk_sorter_changed(s, GTK_SORTER_CHANGE_DIFFERENT);
}
void gtk_column_view_sort_by_column(GtkColumnView *t, GtkColumnViewColumn *c, GtkSortType how) {
    if (c && !C(c)->sorter)
        return;
    sort_by(t, c, how);
}
static void title_clicked(GtkWidget *b, GtkColumnViewColumn *c) {
    GtkColumnView *t = C(c)->column_view;
    if (!t || !C(c)->sorter)
        return;
    GtkSorter *s = T(t)->sorter;
    gboolean down = CS(s)->by->len && CS(s)->by->pdata[0] == c && g_array_index(CS(s)->down, GtkSortType, 0) == GTK_SORT_ASCENDING;
    sort_by(t, c, down ? GTK_SORT_DESCENDING : GTK_SORT_ASCENDING);
}
static void title_menu(GtkGestureClick *g, int n, double x, double y, GtkColumnViewColumn *c) {
    if (!C(c)->header_menu)
        return;
    GtkWidget *b = C(c)->title_button, *menu = g_object_get_data(G_OBJECT(b), "kg-menu");
    if (!menu) {
        menu = gtk_popover_menu_new_from_model(C(c)->header_menu);
        gtk_popover_set_has_arrow(GTK_POPOVER(menu), FALSE);
        gtk_widget_set_halign(menu, GTK_ALIGN_START);
        gtk_widget_set_parent(menu, b);
        g_object_set_data(G_OBJECT(b), "kg-menu", menu);
    }
    gtk_popover_set_pointing_to(GTK_POPOVER(menu), &(GdkRectangle) {x, y, 1, 1});
    gtk_popover_popup(GTK_POPOVER(menu));
}
static void column_look(GtkColumnViewColumn *c) {
    if (!C(c)->title_button)
        return;
    gtk_label_set_label(GTK_LABEL(C(c)->title_label), C(c)->title ? C(c)->title : "");
    gtk_widget_set_visible(C(c)->title_button, C(c)->visible);
    gtk_widget_set_visible(C(c)->arrow, C(c)->sorter != NULL);
    kg_class_if(C(c)->title_button, "sortable", C(c)->sorter != NULL);
}
static void column_join(GtkColumnView *t, GtkColumnViewColumn *c) {
    GtkWidget *box = gtk_box_new(ACROSS, 4);
    C(c)->column_view = t;
    C(c)->title_button = gtk_button_new();
    C(c)->title_label = gtk_label_new(NULL);
    C(c)->arrow = gtk_image_new_from_icon_name("pan-down-symbolic");
    gtk_widget_set_opacity(C(c)->arrow, 0);
    gtk_widget_set_hexpand(C(c)->title_label, TRUE);
    gtk_label_set_xalign(GTK_LABEL(C(c)->title_label), 0);
    gtk_box_append(GTK_BOX(box), C(c)->title_label);
    gtk_box_append(GTK_BOX(box), C(c)->arrow);
    gtk_button_set_child(GTK_BUTTON(C(c)->title_button), box);
    g_signal_connect(C(c)->title_button, "clicked", G_CALLBACK(title_clicked), c);
    GtkGesture *g = gtk_gesture_click_new();
    gtk_gesture_single_set_button(GTK_GESTURE_SINGLE(g), GDK_BUTTON_SECONDARY);
    g_signal_connect(g, "pressed", G_CALLBACK(title_menu), c);
    gtk_widget_add_controller(C(c)->title_button, GTK_EVENT_CONTROLLER(g));
    column_look(c);
    g_object_notify(G_OBJECT(c), "column-view");
}
static void column_leave(GtkColumnView *t, GtkColumnViewColumn *c) {
    GtkSorter *s = T(t)->sorter;
    guint i;
    if (g_ptr_array_find(CS(s)->by, c, &i)) {
        g_ptr_array_remove_index(CS(s)->by, i);
        g_array_remove_index(CS(s)->down, i);
        gtk_sorter_changed(s, GTK_SORTER_CHANGE_DIFFERENT);
    }
    GtkWidget *b = C(c)->title_button, *menu = g_object_get_data(G_OBJECT(b), "kg-menu");
    if (menu)
        gtk_widget_unparent(menu);
    g_signal_handlers_disconnect_by_data(b, c);
    gtk_widget_unparent(b);
    C(c)->title_button = C(c)->title_label = C(c)->arrow = NULL;
    C(c)->column_view = NULL;
    g_object_notify(G_OBJECT(c), "column-view");
}
/* The rows get other cells. */
static void columns_changed(GtkColumnView *t) {
    drop_rows(T(t)->list);
    gtk_widget_queue_resize(T(t)->list);
    gtk_widget_queue_resize(T(t)->head);
}
void gtk_column_view_insert_column(GtkColumnView *t, guint at, GtkColumnViewColumn *c) {
    g_return_if_fail(!C(c)->column_view || C(c)->column_view == t);
    g_object_ref(c);
    if (C(c)->column_view == t)
        gtk_column_view_remove_column(t, c);
    column_join(t, c);
    at = MIN(at, column_count(t));
    gtk_widget_insert_after(C(c)->title_button, T(t)->head, at ? C(column_at(t, at - 1))->title_button : NULL);
    g_list_store_insert(T(t)->all, at, c);
    columns_changed(t);
    g_object_unref(c);
}
void gtk_column_view_append_column(GtkColumnView *t, GtkColumnViewColumn *c) {
    gtk_column_view_insert_column(t, column_count(t), c);
}
void gtk_column_view_remove_column(GtkColumnView *t, GtkColumnViewColumn *c) {
    guint i;
    if (!g_list_store_find(T(t)->all, c, &i))
        return;
    g_object_ref(c);
    drop_rows(T(t)->list);
    column_leave(t, c);
    g_list_store_remove(T(t)->all, i);
    columns_changed(t);
    g_object_unref(c);
}
void gtk_column_view_column__init(GtkColumnViewColumn *c) {
    C(c)->visible = TRUE;
    C(c)->fixed_width = -1;
}
void gtk_column_view_column__changed(GtkColumnViewColumn *c, int prop) {
    GtkColumnView *t = C(c)->column_view;
    column_look(c);
    if (!t)
        return;
    if (prop == P_GTK_COLUMN_VIEW_COLUMN_FACTORY || prop == P_GTK_COLUMN_VIEW_COLUMN_VISIBLE)
        columns_changed(t);
    if (prop == P_GTK_COLUMN_VIEW_COLUMN_SORTER)
        show_order(t);
    gtk_widget_queue_resize(GTK_WIDGET(t));
    gtk_widget_queue_resize(T(t)->list);
}

/* Places for the columns; how wide they all are comes out. */
static int table_columns(GtkColumnView *t, int width) {
    int all = 0, least = 0, expand = 0, x = 0, n = column_count(t);
    GtkRequestedSize sizes[MAX(n, 1)];
    GPtrArray *rows = V(T(t)->list)->rows;
    for (int i = 0; i < n; i++) {
        GtkColumnViewColumn *c = column_at(t, i);
        if (!C(c)->visible) {
            C(c)->w = 0;
            sizes[i] = (GtkRequestedSize) {c, 0, 0};
            continue;
        }
        int w = C(c)->fixed_width, min = w;
        if (w < 0) {
            min = kg_measure(C(c)->title_button, ACROSS, -1, FALSE);
            w = kg_measure(C(c)->title_button, ACROSS, -1, TRUE);
            for (guint k = 0; k < rows->len; k++) {
                Row *r = rows->pdata[k];
                if (i < (int) r->cells->len) {
                    GtkWidget *cell = ((Cell *) r->cells->pdata[i])->w;
                    w = MAX(w, kg_measure(cell, ACROSS, -1, TRUE));
                    min = MAX(min, kg_measure(cell, ACROSS, -1, FALSE));
                }
            }
            /* No jumping while they scroll by */
            w = MAX(w, width >= 0 && C(c)->dragged ? C(c)->dragged : 0);
            C(c)->dragged = w;
        }
        C(c)->w = w;
        sizes[i] = (GtkRequestedSize) {c, min, w};
        all += w;
        least += min;
        expand += C(c)->expand;
    }
    if (width >= 0 && width < all) {
        gtk_distribute_natural_allocation(MAX(width - least, 0), n, sizes);
        for (int i = 0; i < n; i++)
            C(column_at(t, i))->w = sizes[i].minimum_size;
    }
    int left = MAX(width - all, 0);
    for (int i = 0; i < n; i++) {
        GtkColumnViewColumn *c = column_at(t, i);
        if (C(c)->visible && C(c)->expand) {
            int part = left / expand--;
            C(c)->w += part;
            left -= part;
        }
        C(c)->x = x;
        x += C(c)->w;
    }
    return x;
}
static void table_measure(GtkWidget *w, GtkOrientation o, int size, int *min, int *nat, int *mb, int *nb) {
    GtkColumnView *t = GTK_COLUMN_VIEW(w);
    int a, b;
    if (o == ACROSS) {
        for (guint i = 0; i < MIN(V(T(t)->list)->n, 10) && !V(T(t)->list)->across; i++)
            need_row(T(t)->list, i);
        *nat = table_columns(t, -1);
        *min = T(t)->hscroll_policy == GTK_SCROLL_MINIMUM ? MIN(*nat, 50) : *nat;
        return;
    }
    table_columns(t, size);
    gtk_widget_measure(T(t)->list, o, size, &a, &b, NULL, NULL);
    int head = kg_measure(T(t)->head, o, -1, TRUE);
    *min = a + head;
    *nat = b + head;
}
static void head_measure(GtkWidget *w, GtkOrientation o, int size, int *min, int *nat, int *mb, int *nb) {
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        if (gtk_widget_should_layout(c)) {
            int n = kg_measure(c, o, -1, TRUE);
            *min = *nat = o == DOWN ? MAX(*nat, n) : *nat + n;
        }
}
static void head_allocate(GtkWidget *w, int width, int height, int baseline) {
    GtkColumnView *t = kg_place_data(w);
    for (guint i = 0; i < column_count(t); i++) {
        GtkColumnViewColumn *c = column_at(t, i);
        if (C(c)->visible)
            kg_put_at(C(c)->title_button, C(c)->x, 0, C(c)->w, height);
    }
}
static void table_allocate(GtkWidget *w, int width, int height, int baseline) {
    GtkColumnView *t = GTK_COLUMN_VIEW(w);
    int all = MAX(table_columns(t, width), width), head = kg_measure(T(t)->head, DOWN, -1, TRUE);
    kg_set_scrolling(T(t)->hadjustment, all, width);
    int x = T(t)->hadjustment ? round(A(T(t)->hadjustment)->value) : 0;
    kg_put_at(T(t)->head, -x, 0, all, head);
    kg_put_at(T(t)->list, -x, head, all, MAX(height - head, 0));
}
static void table_scrolled(GtkAdjustment *a, GtkWidget *w) {
    gtk_widget_queue_allocate(w);
}
/* Between two titles, a column can be made wider. */
static GtkColumnViewColumn *edge_at(GtkColumnView *t, double x) {
    for (guint i = 0; i < column_count(t); i++) {
        GtkColumnViewColumn *c = column_at(t, i);
        if (C(c)->visible && C(c)->resizable && fabs(x - C(c)->x - C(c)->w) < 6)
            return c;
    }
    return NULL;
}
static void edge_moved(GtkEventControllerMotion *m, double x, double y, GtkColumnView *t) {
    gtk_widget_set_cursor_from_name(T(t)->head, T(t)->drag || edge_at(t, x) ? "col-resize" : NULL);
}
static void edge_begin(GtkGestureDrag *g, double x, double y, GtkColumnView *t) {
    T(t)->drag = edge_at(t, x);
    if (T(t)->drag) {
        T(t)->drag_from = C(T(t)->drag)->w;
        gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
    }
}
static void edge_update(GtkGestureDrag *g, double dx, double dy, GtkColumnView *t) {
    if (T(t)->drag)
        gtk_column_view_column_set_fixed_width(T(t)->drag, MAX(20, T(t)->drag_from + dx));
}
static void edge_end(GtkGestureDrag *g, double dx, double dy, GtkColumnView *t) {
    T(t)->drag = NULL;
}
static void table_dispose(GObject *o) {
    GtkColumnView *t = GTK_COLUMN_VIEW(o);
    while (T(t)->all && column_count(t))
        gtk_column_view_remove_column(t, column_at(t, 0));
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->dispose(o);
}
static gboolean table_focus(GtkWidget *w, GtkDirectionType d) {
    if (d == GTK_DIR_TAB_FORWARD || d == GTK_DIR_TAB_BACKWARD || d == GTK_DIR_UP || d == GTK_DIR_DOWN)
        return kg_focus_children(w, d);
    return W(w)->focus_child && gtk_widget_child_focus(W(w)->focus_child, d);
}
void gtk_column_view__class_init(GtkWidgetClass *o) {
    GtkWidgetClass *c = GTK_WIDGET_CLASS(o);
    G_OBJECT_CLASS(o)->dispose = table_dispose;
    c->measure = table_measure;
    c->size_allocate = table_allocate;
    c->focus = table_focus;
    c->grab_focus = view_grab;
    gtk_widget_class_set_css_name(c, "columnview");
}
void gtk_column_view__init(GtkColumnView *t) {
    GtkWidget *me = GTK_WIDGET(t);
    T(t)->all = g_list_store_new(GTK_TYPE_COLUMN_VIEW_COLUMN);
    gtk_column_view__put_columns(t, G_LIST_MODEL(T(t)->all));
    GtkSorter *s = g_object_new(GTK_TYPE_COLUMN_VIEW_SORTER, NULL);
    gtk_column_view__put_sorter(t, s);
    g_object_unref(s);
    T(t)->head = kg_place("header", head_measure, head_allocate, t);
    gtk_widget_set_parent(T(t)->head, me);
    T(t)->list = gtk_list_view_new(NULL, NULL);
    V(T(t)->list)->table = t;
    gtk_widget_set_parent(T(t)->list, me);
    gtk_widget_set_overflow(me, GTK_OVERFLOW_HIDDEN);
    gtk_widget_add_css_class(me, "view");
    GtkEventController *m = gtk_event_controller_motion_new();
    g_signal_connect(m, "motion", G_CALLBACK(edge_moved), t);
    gtk_widget_add_controller(T(t)->head, m);
    GtkGesture *g = gtk_gesture_drag_new();
    gtk_event_controller_set_propagation_phase(GTK_EVENT_CONTROLLER(g), GTK_PHASE_CAPTURE);
    g_signal_connect(g, "drag-begin", G_CALLBACK(edge_begin), t);
    g_signal_connect(g, "drag-update", G_CALLBACK(edge_update), t);
    g_signal_connect(g, "drag-end", G_CALLBACK(edge_end), t);
    gtk_widget_add_controller(T(t)->head, GTK_EVENT_CONTROLLER(g));
}
void gtk_column_view__finalize(GtkColumnView *t) {
    g_clear_object(&T(t)->all);
}
void gtk_column_view__changed(GtkColumnView *t, int prop) {
    GtkWidget *me = GTK_WIDGET(t), *v = T(t)->list;
    if (!v)
        return;
    switch (prop) {
        case P_GTK_COLUMN_VIEW_MODEL:
            gtk_list_view_set_model(GTK_LIST_VIEW(v), T(t)->model);
            break;
        case P_GTK_COLUMN_VIEW_HEADER_FACTORY:
            gtk_list_view_set_header_factory(GTK_LIST_VIEW(v), T(t)->header_factory);
            break;
        case P_GTK_COLUMN_VIEW_SHOW_ROW_SEPARATORS:
            gtk_list_view_set_show_separators(GTK_LIST_VIEW(v), T(t)->show_row_separators);
            break;
        case P_GTK_COLUMN_VIEW_SHOW_COLUMN_SEPARATORS:
            kg_class_if(me, "column-separators", T(t)->show_column_separators);
            break;
        case P_GTK_COLUMN_VIEW_SINGLE_CLICK_ACTIVATE:
            V(v)->one_click = T(t)->single_click_activate;
            break;
        case P_GTK_COLUMN_VIEW_TAB_BEHAVIOR:
            V(v)->tab = T(t)->tab_behavior;
            break;
        case P_GTK_COLUMN_VIEW_HADJUSTMENT:
            kg_scroll_property(me, T(t)->hadjustment, &T(t)->ids[0], G_CALLBACK(table_scrolled));
            break;
        case P_GTK_COLUMN_VIEW_VADJUSTMENT:
            g_object_set(v, "vadjustment", T(t)->vadjustment, NULL);
            break;
        case P_GTK_COLUMN_VIEW_HSCROLL_POLICY:
            gtk_widget_queue_resize(me);
            break;
    }
}
void gtk_column_view_scroll_to(GtkColumnView *t, guint pos, GtkColumnViewColumn *c, GtkListScrollFlags flags,
                               GtkScrollInfo *info) {
    scroll_to(T(t)->list, pos, flags, info);
}

/* ---- GtkScrollInfo ---- */

struct _GtkScrollInfo {
    int refs;
    gboolean x, y;
};
GtkScrollInfo *gtk_scroll_info_new(void) {
    GtkScrollInfo *i = g_new(GtkScrollInfo, 1);
    *i = (GtkScrollInfo) {1, TRUE, TRUE};
    return i;
}
GtkScrollInfo *gtk_scroll_info_ref(GtkScrollInfo *i) {
    g_atomic_int_inc(&i->refs);
    return i;
}
void gtk_scroll_info_unref(GtkScrollInfo *i) {
    if (g_atomic_int_dec_and_test(&i->refs))
        g_free(i);
}
void gtk_scroll_info_set_enable_horizontal(GtkScrollInfo *i, gboolean on) {
    i->x = on;
}
void gtk_scroll_info_set_enable_vertical(GtkScrollInfo *i, gboolean on) {
    i->y = on;
}
gboolean gtk_scroll_info_get_enable_horizontal(GtkScrollInfo *i) {
    return i->x;
}
gboolean gtk_scroll_info_get_enable_vertical(GtkScrollInfo *i) {
    return i->y;
}

/* ---- GtkTreeExpander ---- */

#define TE(e) GTK_TREE_EXPANDER_P(e)
static void expander_look(GtkTreeExpander *e) {
    GtkTreeListRow *r = TE(e)->list_row;
    GtkWidget *me = GTK_WIDGET(e), *child = TE(e)->child;
    for (GtkWidget *c = W(me)->first, *next; c; c = next) {
        next = W(c)->next;
        if (c != child)
            gtk_widget_unparent(c);
    }
    TE(e)->arrow = NULL;
    if (!r)
        return;
    GtkWidget *after = NULL;
    for (guint i = 0; TE(e)->indent_for_depth && i < gtk_tree_list_row_get_depth(r); i++) {
        GtkWidget *w = kg_plain("indent");
        gtk_widget_insert_after(w, me, after);
        after = w;
    }
    gboolean open = gtk_tree_list_row_get_expanded(r), can = gtk_tree_list_row_is_expandable(r);
    if (can && !TE(e)->hide_expander) {
        TE(e)->arrow = g_object_new(GTK_TYPE_IMAGE, "css-name", "expander", "icon-name",
                                    open ? "pan-down-symbolic" : "pan-end-symbolic", NULL);
        kg_state(TE(e)->arrow, GTK_STATE_FLAG_CHECKED, open);
        gtk_widget_insert_after(TE(e)->arrow, me, after);
    } else if (TE(e)->indent_for_icon) {
        gtk_widget_insert_after(kg_plain("indent"), me, after);
    }
    gtk_widget_action_set_enabled(me, "listitem.expand", can && !open);
    gtk_widget_action_set_enabled(me, "listitem.collapse", can && open);
}
static void expander_notify(GtkTreeListRow *r, GParamSpec *p, GtkTreeExpander *e) {
    if (!strcmp(p->name, "expanded"))
        expander_look(e);
    else if (!strcmp(p->name, "item"))
        g_object_notify(G_OBJECT(e), "item");
}
gpointer gtk_tree_expander_get_item(GtkTreeExpander *e) {
    return TE(e)->list_row ? gtk_tree_list_row_get_item(TE(e)->list_row) : NULL;
}
void gtk_tree_expander_set_list_row(GtkTreeExpander *e, GtkTreeListRow *r) {
    if (r == TE(e)->list_row)
        return;
    if (TE(e)->id)
        g_signal_handler_disconnect(TE(e)->list_row, TE(e)->id);
    TE(e)->id = r ? g_signal_connect(r, "notify", G_CALLBACK(expander_notify), e) : 0;
    gtk_tree_expander__put_list_row(e, r);
    g_object_notify(G_OBJECT(e), "item");
}
static void expander_dispose(GObject *o) {
    gtk_tree_expander_set_list_row(GTK_TREE_EXPANDER(o), NULL);
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->dispose(o);
}
void gtk_tree_expander__changed(GtkTreeExpander *e, int prop) {
    if (prop != P_GTK_TREE_EXPANDER_CHILD && prop != P_GTK_TREE_EXPANDER_ITEM)
        expander_look(e);
}
static void expander_action(GtkWidget *w, const char *name, GVariant *args) {
    GtkTreeListRow *r = TE(w)->list_row;
    if (r)
        gtk_tree_list_row_set_expanded(r, !strcmp(name, "listitem.expand") ? TRUE : !strcmp(name, "listitem.collapse")
                                              ? FALSE : !gtk_tree_list_row_get_expanded(r));
}
static void expander_pressed(GtkGestureClick *g, int n, double x, double y, GtkTreeExpander *e) {
    graphene_rect_t r;
    if (TE(e)->arrow && gtk_widget_compute_bounds(TE(e)->arrow, GTK_WIDGET(e), &r) && x >= r.origin.x - 4 &&
        x < r.origin.x + r.size.width + 4) {
        gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
        expander_action(GTK_WIDGET(e), "listitem.toggle-expand", NULL);
    }
}
void gtk_tree_expander__class_init(GtkTreeExpanderClass *o) {
    GtkWidgetClass *c = GTK_WIDGET_CLASS(o);
    G_OBJECT_CLASS(o)->dispose = expander_dispose;
    gtk_widget_class_set_layout_manager_type(c, GTK_TYPE_BOX_LAYOUT);
    gtk_widget_class_set_css_name(c, "treeexpander");
    gtk_widget_class_install_action(c, "listitem.expand", NULL, expander_action);
    gtk_widget_class_install_action(c, "listitem.collapse", NULL, expander_action);
    gtk_widget_class_install_action(c, "listitem.toggle-expand", NULL, expander_action);
    gtk_widget_class_add_binding_action(c, GDK_KEY_plus, 0, "listitem.expand", NULL);
    gtk_widget_class_add_binding_action(c, GDK_KEY_KP_Add, 0, "listitem.expand", NULL);
    gtk_widget_class_add_binding_action(c, GDK_KEY_Right, GDK_SHIFT_MASK, "listitem.expand", NULL);
    gtk_widget_class_add_binding_action(c, GDK_KEY_minus, 0, "listitem.collapse", NULL);
    gtk_widget_class_add_binding_action(c, GDK_KEY_KP_Subtract, 0, "listitem.collapse", NULL);
    gtk_widget_class_add_binding_action(c, GDK_KEY_Left, GDK_SHIFT_MASK, "listitem.collapse", NULL);
    gtk_widget_class_add_binding_action(c, GDK_KEY_space, GDK_CONTROL_MASK, "listitem.toggle-expand", NULL);
}
void gtk_tree_expander__init(GtkTreeExpander *e) {
    TE(e)->indent_for_depth = TE(e)->indent_for_icon = TRUE;
    gtk_widget_set_focusable(GTK_WIDGET(e), TRUE);
    GtkGesture *g = gtk_gesture_click_new();
    g_signal_connect(g, "pressed", G_CALLBACK(expander_pressed), e);
    gtk_widget_add_controller(GTK_WIDGET(e), GTK_EVENT_CONTROLLER(g));
}

/* ---- GtkDropDown ---- */

#define DD(d) GTK_DROP_DOWN_P(d)

static char *text_for(GtkDropDown *d, gpointer item) {
    GValue v = G_VALUE_INIT;
    if (DD(d)->expression && gtk_expression_evaluate(DD(d)->expression, item, &v)) {
        char *s = g_value_dup_string(&v);
        g_value_unset(&v);
        return s;
    }
    return GTK_IS_STRING_OBJECT(item) ? g_strdup(gtk_string_object_get_string(item)) : NULL;
}
static void own_setup(GtkListItemFactory *f, GtkListItem *i, GtkDropDown *d) {
    GtkWidget *box = gtk_box_new(ACROSS, 0), *l = gtk_label_new(NULL);
    gtk_label_set_xalign(GTK_LABEL(l), 0);
    gtk_widget_set_hexpand(l, TRUE);
    gtk_box_append(GTK_BOX(box), l);
    if (f == DD(d)->own_list) {
        GtkWidget *tick = gtk_image_new_from_icon_name("object-select-symbolic");
        gtk_box_append(GTK_BOX(box), tick);
    }
    gtk_list_item_set_child(i, box);
}
static void show_tick(GtkDropDown *d, GtkListItem *i) {
    GtkWidget *box = gtk_list_item_get_child(i), *tick = box ? W(box)->last : NULL;
    if (tick && GTK_IS_IMAGE(tick))
        gtk_widget_set_opacity(tick, gtk_list_item_get_item(i) == gtk_single_selection_get_selected_item(DD(d)->chosen));
}
static void own_bind(GtkListItemFactory *f, GtkListItem *i, GtkDropDown *d) {
    GtkWidget *box = gtk_list_item_get_child(i);
    char *s = text_for(d, gtk_list_item_get_item(i));
    gtk_label_set_label(GTK_LABEL(W(box)->first), s ? s : "");
    g_free(s);
    show_tick(d, i);
}
static GtkListItemFactory *own_factory(GtkDropDown *d) {
    GtkListItemFactory *f = gtk_signal_list_item_factory_new();
    g_signal_connect(f, "setup", G_CALLBACK(own_setup), d);
    g_signal_connect(f, "bind", G_CALLBACK(own_bind), d);
    return f;
}
/* What is on the button. Its widgets are made again only if somebody else makes them now. */
static void show_choice(GtkDropDown *d) {
    GtkDropDownFields *f = DD(d);
    GtkListItemFactory *by = f->factory ? f->factory : f->own;
    gpointer item = gtk_single_selection_get_selected_item(f->chosen);
    if (f->item) {
        if (I(f->item)->item)
            factory_say(g_object_get_data(G_OBJECT(f->item), "kg-by"), "unbind", f->item);
        if (g_object_get_data(G_OBJECT(f->item), "kg-by") != by) {
            factory_say(g_object_get_data(G_OBJECT(f->item), "kg-by"), "teardown", f->item);
            put_child(f->shown, NULL);
            I(f->item)->holder = NULL;
            g_clear_object(&f->item);
        }
    }
    if (!f->item) {
        f->item = g_object_new(GTK_TYPE_LIST_ITEM, NULL);
        g_object_set_data_full(G_OBJECT(f->item), "kg-by", g_object_ref(by), g_object_unref);
        I(f->item)->holder = f->shown;
        factory_setup(by, f->item);
        put_child(f->shown, I(f->item)->child);
        gtk_widget_set_focusable(f->shown, FALSE);
    }
    item_put(f->item, item ? gtk_single_selection_get_selected(f->chosen) : NOWHERE, item, FALSE);
    if (item)
        factory_say(by, "bind", f->item);
    gtk_widget_set_visible(f->shown, item != NULL);
    gtk_widget_set_sensitive(f->button, f->model && g_list_model_get_n_items(f->model));
}
static void choice_changed(GtkSingleSelection *s, GParamSpec *p, GtkDropDown *d) {
    show_choice(d);
    /* Who hears of one may look at the other. */
    g_object_freeze_notify(G_OBJECT(d));
    gtk_drop_down__put_selected(d, gtk_single_selection_get_selected(s));
    gtk_drop_down__put_selected_item(d, gtk_single_selection_get_selected_item(s));
    g_object_thaw_notify(G_OBJECT(d));
    GPtrArray *rows = V(DD(d)->list)->rows;
    for (guint i = 0; !DD(d)->list_factory && !DD(d)->factory && i < rows->len; i++)
        show_tick(d, ((Cell *) ((Row *) rows->pdata[i])->cells->pdata[0])->item);
}
static void drop_used(GtkListView *v, guint pos, GtkDropDown *d) {
    gpointer item = g_list_model_get_item(G_LIST_MODEL(DD(d)->offered), pos);
    guint n = DD(d)->model ? g_list_model_get_n_items(DD(d)->model) : 0;
    if (pos >= n || !DD(d)->filtered || gtk_filter_list_model_get_filter(DD(d)->filtered)) {
        for (pos = 0; pos < n; pos++) {
            gpointer o = g_list_model_get_item(DD(d)->model, pos);
            g_object_unref(o);
            if (o == item)
                break;
        }
    }
    g_clear_object(&item);
    gtk_popover_popdown(GTK_POPOVER(DD(d)->popup));
    if (pos < n)
        gtk_drop_down_set_selected(d, pos);
}
static void drop_opened(GtkToggleButton *b, GtkDropDown *d) {
    gboolean on = gtk_toggle_button_get_active(b);
    if (DD(d)->busy)
        return;
    DD(d)->busy = TRUE;
    if (on) {
        guint at = gtk_single_selection_get_selected(DD(d)->chosen);
        gtk_editable_set_text(GTK_EDITABLE(DD(d)->search), "");
        gtk_widget_set_size_request(DD(d)->popup, gtk_widget_get_width(GTK_WIDGET(d)), -1);
        gtk_single_selection_set_selected(DD(d)->offered, at);
        V(DD(d)->list)->now = at;
        gtk_popover_popup(GTK_POPOVER(DD(d)->popup));
        if (DD(d)->enable_search)
            gtk_widget_grab_focus(DD(d)->search);
        else if (at != NOWHERE)
            go(DD(d)->list, at, FALSE, FALSE, FALSE);
    } else {
        gtk_popover_popdown(GTK_POPOVER(DD(d)->popup));
    }
    DD(d)->busy = FALSE;
}
static void drop_closed(GtkPopover *p, GtkDropDown *d) {
    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(DD(d)->button), FALSE);
}
static void update_filter(GtkDropDown *d) {
    GtkFilter *f = NULL;
    const char *text = gtk_editable_get_text(GTK_EDITABLE(DD(d)->search));
    if (!DD(d)->filtered)
        return;
    if (DD(d)->enable_search && *text) {
        GtkExpression *e = DD(d)->expression ? gtk_expression_ref(DD(d)->expression)
                                              : gtk_property_expression_new(GTK_TYPE_STRING_OBJECT, NULL, "string");
        f = GTK_FILTER(gtk_string_filter_new(e));
        gtk_string_filter_set_match_mode(GTK_STRING_FILTER(f), DD(d)->search_match_mode);
        gtk_string_filter_set_search(GTK_STRING_FILTER(f), text);
    }
    gtk_filter_list_model_set_filter(DD(d)->filtered, f);
    g_clear_object(&f);
}
static void drop_searched(GtkWidget *s, GtkDropDown *d) {
    update_filter(d);
}
void gtk_drop_down_set_selected(GtkDropDown *d, guint at) {
    gtk_single_selection_set_selected(DD(d)->chosen, at);
}
void gtk_drop_down__changed(GtkDropDown *d, int prop) {
    GtkDropDownFields *f = DD(d);
    switch (prop) {
        case P_GTK_DROP_DOWN_MODEL:
            gtk_single_selection_set_model(f->chosen, f->model);
            g_clear_object(&f->filtered);
            f->filtered = gtk_filter_list_model_new(f->model ? g_object_ref(f->model) : NULL, NULL);
            gtk_single_selection_set_model(f->offered, G_LIST_MODEL(f->filtered));
            show_choice(d);
            break;
        case P_GTK_DROP_DOWN_FACTORY:
        case P_GTK_DROP_DOWN_LIST_FACTORY:
        case P_GTK_DROP_DOWN_EXPRESSION:
            gtk_list_view_set_factory(GTK_LIST_VIEW(f->list), NULL);
            gtk_list_view_set_factory(GTK_LIST_VIEW(f->list), f->list_factory ? f->list_factory : f->factory ? f->factory : f->own_list);
            show_choice(d);
            break;
        case P_GTK_DROP_DOWN_HEADER_FACTORY:
            gtk_list_view_set_header_factory(GTK_LIST_VIEW(f->list), f->header_factory);
            break;
        case P_GTK_DROP_DOWN_ENABLE_SEARCH:
            gtk_widget_set_visible(gtk_widget_get_parent(f->search), f->enable_search);
            break;
        case P_GTK_DROP_DOWN_SHOW_ARROW:
            gtk_widget_set_visible(f->arrow, f->show_arrow);
            break;
    }
}
static gboolean drop_grab(GtkWidget *w) {
    return gtk_widget_grab_focus(DD(w)->button);
}
static void drop_activate(GtkDropDown *d) {
    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(DD(d)->button), TRUE);
}
static void drop_dispose(GObject *o) {
    GtkDropDownFields *f = DD(o);
    if (f->chosen) {
        g_signal_handlers_disconnect_by_data(f->chosen, o);
        g_signal_handlers_disconnect_by_data(f->own, o);
        gtk_list_view_set_model(GTK_LIST_VIEW(f->list), NULL);
        g_signal_handlers_disconnect_by_data(f->own_list, o);
        g_signal_handlers_disconnect_by_data(f->button, o);
        g_signal_handlers_disconnect_by_data(f->popup, o);
        if (f->item)
            I(f->item)->holder = NULL;
        gtk_widget_unparent(f->popup);
        g_clear_object(&f->item);
        g_clear_object(&f->chosen);
        g_clear_object(&f->offered);
        g_clear_object(&f->filtered);
        g_clear_object(&f->own);
        g_clear_object(&f->own_list);
    }
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->dispose(o);
}
void gtk_drop_down__class_init(GtkDropDownClass *o) {
    GtkWidgetClass *c = GTK_WIDGET_CLASS(o);
    G_OBJECT_CLASS(o)->dispose = drop_dispose;
    c->grab_focus = drop_grab;
    gtk_widget_class_set_layout_manager_type(c, GTK_TYPE_BIN_LAYOUT);
    gtk_widget_class_set_css_name(c, "dropdown");
    g_signal_override_class_closure(g_signal_lookup("activate", G_TYPE_FROM_CLASS(o)), G_TYPE_FROM_CLASS(o),
                                    g_cclosure_new(G_CALLBACK(drop_activate), NULL, NULL));
    gtk_widget_class_set_activate_signal_from_name(c, "activate");
}
void gtk_drop_down__init(GtkDropDown *d) {
    GtkDropDownFields *f = DD(d);
    GtkWidget *me = GTK_WIDGET(d), *box = gtk_box_new(ACROSS, 0), *all = gtk_box_new(DOWN, 0), *top = gtk_box_new(ACROSS, 0);
    f->selected = NOWHERE;
    f->show_arrow = TRUE;
    f->own = own_factory(d);
    f->own_list = own_factory(d);
    f->chosen = gtk_single_selection_new(NULL);
    f->offered = gtk_single_selection_new(NULL);
    f->button = gtk_toggle_button_new();
    f->shown = g_object_new(kg_subtype(GTK_TYPE_WIDGET, "KgShown", NULL), "css-name", "cell", "layout-manager",
                            gtk_bin_layout_new(), "hexpand", TRUE, NULL);
    f->arrow = g_object_new(GTK_TYPE_IMAGE, "css-name", "arrow", "icon-name", "pan-down-symbolic", NULL);
    gtk_box_append(GTK_BOX(box), f->shown);
    gtk_box_append(GTK_BOX(box), f->arrow);
    gtk_button_set_child(GTK_BUTTON(f->button), box);
    gtk_widget_set_parent(f->button, me);
    f->popup = gtk_popover_new();
    gtk_widget_add_css_class(f->popup, "menu");
    gtk_popover_set_has_arrow(GTK_POPOVER(f->popup), FALSE);
    gtk_widget_set_halign(f->popup, GTK_ALIGN_START);
    f->search = gtk_search_entry_new();
    gtk_widget_set_hexpand(f->search, TRUE);
    gtk_widget_add_css_class(top, "dropdown-searchbar");
    gtk_box_append(GTK_BOX(top), f->search);
    gtk_widget_set_visible(top, FALSE);
    f->list = gtk_list_view_new(NULL, g_object_ref(f->own_list));
    gtk_list_view_set_model(GTK_LIST_VIEW(f->list), GTK_SELECTION_MODEL(f->offered));
    gtk_list_view_set_single_click_activate(GTK_LIST_VIEW(f->list), TRUE);
    GtkWidget *scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(scroll), GTK_POLICY_NEVER, GTK_POLICY_AUTOMATIC);
    gtk_scrolled_window_set_max_content_height(GTK_SCROLLED_WINDOW(scroll), 400);
    gtk_scrolled_window_set_propagate_natural_height(GTK_SCROLLED_WINDOW(scroll), TRUE);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), f->list);
    gtk_box_append(GTK_BOX(all), top);
    gtk_box_append(GTK_BOX(all), scroll);
    gtk_popover_set_child(GTK_POPOVER(f->popup), all);
    gtk_widget_set_parent(f->popup, me);
    g_signal_connect(f->button, "toggled", G_CALLBACK(drop_opened), d);
    g_signal_connect(f->popup, "closed", G_CALLBACK(drop_closed), d);
    g_signal_connect(f->list, "activate", G_CALLBACK(drop_used), d);
    g_signal_connect(f->search, "search-changed", G_CALLBACK(drop_searched), d);
    g_signal_connect(f->chosen, "notify::selected-item", G_CALLBACK(choice_changed), d);
    g_signal_connect(f->chosen, "notify::selected", G_CALLBACK(choice_changed), d);
    show_choice(d);
}
GtkWidget *gtk_drop_down_new_from_strings(const char *const *s) {
    return gtk_drop_down_new(G_LIST_MODEL(gtk_string_list_new(s)), NULL);
}
