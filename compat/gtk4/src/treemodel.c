/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* The older lists and trees with columns: paths, references, stores, and what filters
 * and sorts them. */
#include "cells.h"
#include <gobject/gvaluecollector.h>
#include <string.h>

G_GNUC_BEGIN_IGNORE_DEPRECATIONS

/* ---- Paths ---- */

struct _GtkTreePath {
    int depth, room;
    int *at;
};

GtkTreePath *gtk_tree_path_new(void) {
    return g_new0(GtkTreePath, 1);
}
static void path_room(GtkTreePath *p, int n) {
    if (n > p->room)
        p->at = g_renew(int, p->at, p->room = MAX(n, 2 * p->room));
}
void gtk_tree_path_append_index(GtkTreePath *p, int i) {
    path_room(p, p->depth + 1);
    p->at[p->depth++] = i;
}
void gtk_tree_path_prepend_index(GtkTreePath *p, int i) {
    path_room(p, p->depth + 1);
    memmove(p->at + 1, p->at, sizeof(int) * p->depth++);
    p->at[0] = i;
}
GtkTreePath *gtk_tree_path_new_first(void) {
    GtkTreePath *p = gtk_tree_path_new();
    gtk_tree_path_append_index(p, 0);
    return p;
}
GtkTreePath *gtk_tree_path_new_from_string(const char *s) {
    g_return_val_if_fail(s, NULL);
    GtkTreePath *p = gtk_tree_path_new();
    while (*s) {
        char *end;
        gint64 n = g_ascii_strtoll(s, &end, 10);
        if (end == s || n < 0 || n > G_MAXINT || (*end && *end != ':')) {
            gtk_tree_path_free(p);
            return NULL;
        }
        gtk_tree_path_append_index(p, n);
        s = *end ? end + 1 : end;
    }
    if (!p->depth) {
        gtk_tree_path_free(p);
        return NULL;
    }
    return p;
}
GtkTreePath *gtk_tree_path_new_from_indices(int first, ...) {
    GtkTreePath *p = gtk_tree_path_new();
    va_list ap;
    va_start(ap, first);
    for (int i = first; i != -1; i = va_arg(ap, int))
        gtk_tree_path_append_index(p, i);
    va_end(ap);
    return p;
}
GtkTreePath *gtk_tree_path_new_from_indicesv(int *at, gsize n) {
    GtkTreePath *p = gtk_tree_path_new();
    for (gsize i = 0; i < n; i++)
        gtk_tree_path_append_index(p, at[i]);
    return p;
}
char *gtk_tree_path_to_string(GtkTreePath *p) {
    if (!p->depth)
        return NULL;
    GString *s = g_string_new(NULL);
    for (int i = 0; i < p->depth; i++)
        g_string_append_printf(s, i ? ":%d" : "%d", p->at[i]);
    return g_string_free(s, FALSE);
}
int gtk_tree_path_get_depth(GtkTreePath *p) {
    return p->depth;
}
int *gtk_tree_path_get_indices(GtkTreePath *p) {
    return p->depth ? p->at : NULL;
}
int *gtk_tree_path_get_indices_with_depth(GtkTreePath *p, int *depth) {
    if (depth)
        *depth = p->depth;
    return p->at;
}
void gtk_tree_path_free(GtkTreePath *p) {
    if (p) {
        g_free(p->at);
        g_free(p);
    }
}
GtkTreePath *gtk_tree_path_copy(const GtkTreePath *p) {
    return p ? gtk_tree_path_new_from_indicesv(p->at, p->depth) : NULL;
}
int gtk_tree_path_compare(const GtkTreePath *a, const GtkTreePath *b) {
    for (int i = 0; i < a->depth && i < b->depth; i++)
        if (a->at[i] != b->at[i])
            return a->at[i] < b->at[i] ? -1 : 1;
    return (a->depth > b->depth) - (a->depth < b->depth);
}
void gtk_tree_path_next(GtkTreePath *p) {
    g_return_if_fail(p->depth > 0);
    p->at[p->depth - 1]++;
}
gboolean gtk_tree_path_prev(GtkTreePath *p) {
    if (!p->depth || !p->at[p->depth - 1])
        return FALSE;
    p->at[p->depth - 1]--;
    return TRUE;
}
gboolean gtk_tree_path_up(GtkTreePath *p) {
    if (!p->depth)
        return FALSE;
    p->depth--;
    return TRUE;
}
void gtk_tree_path_down(GtkTreePath *p) {
    gtk_tree_path_append_index(p, 0);
}
gboolean gtk_tree_path_is_ancestor(GtkTreePath *p, GtkTreePath *below) {
    return p->depth < below->depth && !(p->depth && memcmp(p->at, below->at, sizeof(int) * p->depth));
}
gboolean gtk_tree_path_is_descendant(GtkTreePath *p, GtkTreePath *above) {
    return gtk_tree_path_is_ancestor(above, p);
}

GtkTreeIter *gtk_tree_iter_copy(GtkTreeIter *i) {
    return g_memdup2(i, sizeof *i);
}
void gtk_tree_iter_free(GtkTreeIter *i) {
    g_free(i);
}
G_DEFINE_BOXED_TYPE(GtkTreeIter, gtk_tree_iter, gtk_tree_iter_copy, gtk_tree_iter_free)

/* ---- What works with every model ---- */

void gtk_tree_model_row_changed(GtkTreeModel *m, GtkTreePath *p, GtkTreeIter *i) {
    g_signal_emit_by_name(m, "row-changed", p, i);
}
void gtk_tree_model_row_inserted(GtkTreeModel *m, GtkTreePath *p, GtkTreeIter *i) {
    g_signal_emit_by_name(m, "row-inserted", p, i);
}
void gtk_tree_model_row_has_child_toggled(GtkTreeModel *m, GtkTreePath *p, GtkTreeIter *i) {
    g_signal_emit_by_name(m, "row-has-child-toggled", p, i);
}
void gtk_tree_model_row_deleted(GtkTreeModel *m, GtkTreePath *p) {
    g_signal_emit_by_name(m, "row-deleted", p);
}
void gtk_tree_model_rows_reordered(GtkTreeModel *m, GtkTreePath *p, GtkTreeIter *i, int *order) {
    g_signal_emit_by_name(m, "rows-reordered", p, i, order);
}
void gtk_tree_model_rows_reordered_with_length(GtkTreeModel *m, GtkTreePath *p, GtkTreeIter *i, int *order, int n) {
    g_return_if_fail(gtk_tree_model_iter_n_children(m, i) == n);
    gtk_tree_model_rows_reordered(m, p, i, order);
}
void gtk_tree_sortable_sort_column_changed(GtkTreeSortable *s) {
    g_signal_emit_by_name(s, "sort-column-changed");
}

gboolean gtk_tree_model_get_iter_from_string(GtkTreeModel *m, GtkTreeIter *i, const char *s) {
    GtkTreePath *p = gtk_tree_path_new_from_string(s);
    gboolean there = p && gtk_tree_model_get_iter(m, i, p);
    gtk_tree_path_free(p);
    return there;
}
char *gtk_tree_model_get_string_from_iter(GtkTreeModel *m, GtkTreeIter *i) {
    GtkTreePath *p = gtk_tree_model_get_path(m, i);
    char *s = p ? gtk_tree_path_to_string(p) : NULL;
    gtk_tree_path_free(p);
    return s;
}
gboolean gtk_tree_model_get_iter_first(GtkTreeModel *m, GtkTreeIter *i) {
    GtkTreePath *p = gtk_tree_path_new_first();
    gboolean there = gtk_tree_model_get_iter(m, i, p);
    gtk_tree_path_free(p);
    return there;
}
gboolean gtk_tree_model_iter_previous(GtkTreeModel *m, GtkTreeIter *i) {
    GtkTreeModelIface *f = GTK_TREE_MODEL_GET_IFACE(m);
    if (f->iter_previous)
        return f->iter_previous(m, i);
    GtkTreePath *p = gtk_tree_model_get_path(m, i);
    gboolean there = p && gtk_tree_path_prev(p) && gtk_tree_model_get_iter(m, i, p);
    if (!there)
        i->stamp = 0;
    gtk_tree_path_free(p);
    return there;
}
void gtk_tree_model_get_valist(GtkTreeModel *m, GtkTreeIter *i, va_list ap) {
    for (int c; (c = va_arg(ap, int)) != -1;) {
        if (c < 0 || c >= gtk_tree_model_get_n_columns(m)) {
            g_warning("%s: Invalid column number %d accessed (remember to end your list of columns with a -1)", G_STRLOC,
                      c);
            return;
        }
        GValue v = G_VALUE_INIT;
        char *error = NULL;
        gtk_tree_model_get_value(m, i, c, &v);
        G_VALUE_LCOPY(&v, ap, 0, &error);
        if (error) {
            g_warning("%s: %s", G_STRLOC, error);
            g_free(error);
            return;
        }
        g_value_unset(&v);
    }
}
void gtk_tree_model_get(GtkTreeModel *m, GtkTreeIter *i, ...) {
    va_list ap;
    va_start(ap, i);
    gtk_tree_model_get_valist(m, i, ap);
    va_end(ap);
}
static gboolean each(GtkTreeModel *m, GtkTreePath *p, GtkTreeIter *up, GtkTreeModelForeachFunc f, gpointer data) {
    GtkTreeIter i;
    gboolean stop = FALSE;
    if (!gtk_tree_model_iter_children(m, &i, up))
        return FALSE;
    gtk_tree_path_down(p);
    do {
        stop = f(m, p, &i, data) || each(m, p, &i, f, data);
        gtk_tree_path_next(p);
    } while (!stop && gtk_tree_model_iter_next(m, &i));
    gtk_tree_path_up(p);
    return stop;
}
void gtk_tree_model_foreach(GtkTreeModel *m, GtkTreeModelForeachFunc f, gpointer data) {
    GtkTreePath *p = gtk_tree_path_new();
    each(m, p, NULL, f, data);
    gtk_tree_path_free(p);
}

/* What happened to a path when rows came, went or moved. False if it's gone. */
gboolean kg_path_inserted(GtkTreePath *p, const GtkTreePath *new) {
    int d = new->depth - 1;
    if (p->depth > d && !(d && memcmp(p->at, new->at, sizeof(int) * d)) && p->at[d] >= new->at[d])
        p->at[d]++;
    return TRUE;
}
gboolean kg_path_deleted(GtkTreePath *p, const GtkTreePath *old) {
    int d = old->depth - 1;
    if (p->depth > d && !(d && memcmp(p->at, old->at, sizeof(int) * d))) {
        if (p->at[d] == old->at[d])
            return FALSE;
        if (p->at[d] > old->at[d])
            p->at[d]--;
    }
    return TRUE;
}
gboolean kg_path_reordered(GtkTreePath *p, const GtkTreePath *up, const int *order, int n) {
    int d = up->depth;
    if (p->depth > d && !(d && memcmp(p->at, up->at, sizeof(int) * d)))
        for (int i = 0; i < n; i++)
            if (order[i] == p->at[d]) {
                p->at[d] = i;
                break;
            }
    return TRUE;
}

/* ---- References to rows ---- */

struct _GtkTreeRowReference {
    GObject *proxy;
    GtkTreeModel *model;
    GtkTreePath *path;
};

static GPtrArray *references(GObject *proxy) {
    return g_object_get_data(proxy, "kg-rows");
}
void gtk_tree_row_reference_inserted(GObject *proxy, GtkTreePath *p) {
    GPtrArray *all = references(proxy);
    for (guint i = 0; all && i < all->len; i++) {
        GtkTreeRowReference *r = all->pdata[i];
        if (r->path)
            kg_path_inserted(r->path, p);
    }
}
void gtk_tree_row_reference_deleted(GObject *proxy, GtkTreePath *p) {
    GPtrArray *all = references(proxy);
    for (guint i = 0; all && i < all->len; i++) {
        GtkTreeRowReference *r = all->pdata[i];
        if (r->path && !kg_path_deleted(r->path, p))
            g_clear_pointer(&r->path, gtk_tree_path_free);
    }
}
void gtk_tree_row_reference_reordered(GObject *proxy, GtkTreePath *p, GtkTreeIter *up, int *order) {
    GPtrArray *all = references(proxy);
    for (guint i = 0; all && i < all->len; i++) {
        GtkTreeRowReference *r = all->pdata[i];
        if (r->path)
            kg_path_reordered(r->path, p, order, gtk_tree_model_iter_n_children(r->model, p->depth ? up : NULL));
    }
}
static void row_came(GtkTreeModel *m, GtkTreePath *p, GtkTreeIter *i) {
    gtk_tree_row_reference_inserted(G_OBJECT(m), p);
}
static void row_went(GtkTreeModel *m, GtkTreePath *p) {
    gtk_tree_row_reference_deleted(G_OBJECT(m), p);
}
static void rows_moved(GtkTreeModel *m, GtkTreePath *p, GtkTreeIter *i, int *order) {
    gtk_tree_row_reference_reordered(G_OBJECT(m), p, i, order);
}
GtkTreeRowReference *gtk_tree_row_reference_new_proxy(GObject *proxy, GtkTreeModel *m, GtkTreePath *p) {
    GtkTreeIter i;
    if (!p->depth || !gtk_tree_model_get_iter(m, &i, p))
        return NULL;
    GPtrArray *all = references(proxy);
    if (!all) {
        g_object_set_data_full(proxy, "kg-rows", all = g_ptr_array_new(), (GDestroyNotify) g_ptr_array_unref);
        if (proxy == (GObject *) m) {
            g_signal_connect(m, "row-inserted", G_CALLBACK(row_came), NULL);
            g_signal_connect(m, "row-deleted", G_CALLBACK(row_went), NULL);
            g_signal_connect(m, "rows-reordered", G_CALLBACK(rows_moved), NULL);
        }
    }
    GtkTreeRowReference *r = g_new0(GtkTreeRowReference, 1);
    r->proxy = g_object_ref(proxy);
    r->model = g_object_ref(m);
    r->path = gtk_tree_path_copy(p);
    g_ptr_array_add(all, r);
    return r;
}
GtkTreeRowReference *gtk_tree_row_reference_new(GtkTreeModel *m, GtkTreePath *p) {
    return gtk_tree_row_reference_new_proxy(G_OBJECT(m), m, p);
}
GtkTreePath *gtk_tree_row_reference_get_path(GtkTreeRowReference *r) {
    return r ? gtk_tree_path_copy(r->path) : NULL;
}
GtkTreeModel *gtk_tree_row_reference_get_model(GtkTreeRowReference *r) {
    return r->model;
}
gboolean gtk_tree_row_reference_valid(GtkTreeRowReference *r) {
    return r && r->path;
}
void gtk_tree_row_reference_free(GtkTreeRowReference *r) {
    if (!r)
        return;
    g_ptr_array_remove_fast(references(r->proxy), r);
    gtk_tree_path_free(r->path);
    g_object_unref(r->model);
    g_object_unref(r->proxy);
    g_free(r);
}
GtkTreeRowReference *gtk_tree_row_reference_copy(GtkTreeRowReference *r) {
    GtkTreeRowReference *n = g_new0(GtkTreeRowReference, 1);
    n->proxy = g_object_ref(r->proxy);
    n->model = g_object_ref(r->model);
    n->path = gtk_tree_path_copy(r->path);
    g_ptr_array_add(references(r->proxy), n);
    return n;
}

/* ---- What to sort by ---- */

typedef struct {
    int id; /* column, or -1 for the default */
    GtkTreeIterCompareFunc by;
    gpointer data;
    GDestroyNotify free;
} Sort;
typedef struct {
    GArray *all;
    int id;
    GtkSortType order;
} Sorts;

static void sort_clear(gpointer data) {
    Sort *s = data;
    if (s->free)
        s->free(s->data);
}
static void sorts_init(Sorts *s) {
    s->all = g_array_new(FALSE, FALSE, sizeof(Sort));
    g_array_set_clear_func(s->all, sort_clear);
    s->id = GTK_TREE_SORTABLE_UNSORTED_SORT_COLUMN_ID;
}
static Sort *sort_of(Sorts *s, int id) {
    for (guint i = 0; i < s->all->len; i++)
        if (g_array_index(s->all, Sort, i).id == id)
            return &g_array_index(s->all, Sort, i);
    return NULL;
}
static void sort_put(Sorts *s, int id, GtkTreeIterCompareFunc by, gpointer data, GDestroyNotify free) {
    Sort *old = sort_of(s, id), new = {id, by, data, free};
    if (old)
        g_array_remove_index(s->all, old - (Sort *) s->all->data);
    if (by)
        g_array_append_val(s->all, new);
}

#define COMPARE(get)                                                                                                    \
    {                                                                                                                  \
        __typeof__(get(a)) x = get(a), y = get(b);                                                                     \
        return (x > y) - (x < y);                                                                                      \
    }
static int value_compare(const GValue *a, const GValue *b) {
    switch (G_TYPE_FUNDAMENTAL(G_VALUE_TYPE(a))) {
    case G_TYPE_BOOLEAN:
        COMPARE(!!g_value_get_boolean)
    case G_TYPE_CHAR:
        COMPARE(g_value_get_schar)
    case G_TYPE_UCHAR:
        COMPARE(g_value_get_uchar)
    case G_TYPE_INT:
        COMPARE(g_value_get_int)
    case G_TYPE_UINT:
        COMPARE(g_value_get_uint)
    case G_TYPE_LONG:
        COMPARE(g_value_get_long)
    case G_TYPE_ULONG:
        COMPARE(g_value_get_ulong)
    case G_TYPE_INT64:
        COMPARE(g_value_get_int64)
    case G_TYPE_UINT64:
        COMPARE(g_value_get_uint64)
    case G_TYPE_ENUM:
        COMPARE(g_value_get_enum)
    case G_TYPE_FLAGS:
        COMPARE(g_value_get_flags)
    case G_TYPE_FLOAT:
        COMPARE(g_value_get_float)
    case G_TYPE_DOUBLE:
        COMPARE(g_value_get_double)
    case G_TYPE_STRING: {
        const char *x = g_value_get_string(a), *y = g_value_get_string(b);
        return x && y ? g_utf8_collate(x, y) : !!x - !!y;
    }
    default:
        return 0;
    }
}
static int row_compare(GtkTreeModel *m, const Sorts *s, const Sort *by, GtkTreeIter *a, GtkTreeIter *b) {
    int r;
    if (by)
        r = by->by(m, a, b, by->data);
    else {
        GValue x = G_VALUE_INIT, y = G_VALUE_INIT;
        gtk_tree_model_get_value(m, a, s->id, &x);
        gtk_tree_model_get_value(m, b, s->id, &y);
        r = value_compare(&x, &y);
        g_value_unset(&x);
        g_value_unset(&y);
    }
    return s->order == GTK_SORT_DESCENDING ? -r : r;
}
/* Is there something to sort by? */
static gboolean sorts(Sorts *s) {
    return s->id >= 0 || (s->id == GTK_TREE_SORTABLE_DEFAULT_SORT_COLUMN_ID && sort_of(s, s->id));
}

/* ---- Rows of stores, and of what shows other models ---- */

typedef struct Row Row;
struct Row {
    Row *up;
    GPtrArray *in;
    guint at;
    /* In a store */
    GValue *values;
    /* In a filter or something sorted: which row it is in the other model */
    int from;
    gboolean known; /* 'in' is right */
};

static void row_free(gpointer data) {
    Row *r = data;
    if (r->in)
        g_ptr_array_unref(r->in);
    g_free(r);
}
static guint row_count(const Row *r) {
    return r->in ? r->in->len : 0;
}
static Row *row_nth(const Row *r, int n) {
    return n >= 0 && (guint) n < row_count(r) ? r->in->pdata[n] : NULL;
}
static void row_put(Row *up, guint at, Row *r) {
    if (!up->in)
        up->in = g_ptr_array_new_with_free_func(row_free);
    r->up = up;
    r->at = at;
    g_ptr_array_insert(up->in, at, r);
}
/* Where it is among its siblings. The numbers are only put right when needed. */
static guint row_at(Row *r) {
    GPtrArray *in = r->up->in;
    if (r->at >= in->len || in->pdata[r->at] != r)
        for (guint i = 0; i < in->len; i++)
            ((Row *) in->pdata[i])->at = i;
    return r->at;
}
static GtkTreePath *row_path(Row *r) {
    GtkTreePath *p = gtk_tree_path_new();
    for (; r->up; r = r->up)
        gtk_tree_path_append_index(p, row_at(r));
    for (int i = 0, j = p->depth - 1; i < j; i++, j--) {
        int t = p->at[i];
        p->at[i] = p->at[j], p->at[j] = t;
    }
    return p;
}

typedef struct KgStore {
    Row top;
    GtkTreeModel *model;
    int stamp;
    Sorts sorts;
    /* A store */
    int columns;
    GType *types;
    gboolean list;
    /* Of another model */
    GtkTreeModel *of;
    GtkTreeRowReference *root;
    gboolean filter;
    GtkTreeModelFilterVisibleFunc shows;
    gpointer shows_data, modify_data;
    GDestroyNotify shows_free, modify_free;
    int shows_column;
    GtkTreeModelFilterModifyFunc modify;
} Store;

static Store *store_new(gpointer model) {
    Store *s = g_new0(Store, 1);
    s->model = model;
    s->stamp = g_random_int() | 1;
    s->shows_column = -1;
    sorts_init(&s->sorts);
    return s;
}
static Store *S(gpointer m) {
    if (GTK_IS_LIST_STORE(m))
        return GTK_LIST_STORE_P(m)->s;
    if (GTK_IS_TREE_STORE(m))
        return GTK_TREE_STORE_P(m)->s;
    return GTK_IS_TREE_MODEL_SORT(m) ? GTK_TREE_MODEL_SORT_P(m)->s : GTK_TREE_MODEL_FILTER_P(m)->s;
}
static gboolean give(Store *s, GtkTreeIter *i, Row *r) {
    *i = (GtkTreeIter) {r ? s->stamp : 0, r, NULL, NULL};
    return r != NULL;
}
static Row *row_of(Store *s, GtkTreeIter *i) {
    return i ? i->user_data : &s->top;
}
#define IS_MINE(s, i) ((i) && (i)->stamp == (s)->stamp && (i)->user_data)

static void fill(Store *, Row *);

static gboolean model_get_iter(GtkTreeModel *m, GtkTreeIter *i, GtkTreePath *p) {
    Store *s = S(m);
    Row *r = p->depth ? &s->top : NULL;
    for (int d = 0; r && d < p->depth; d++) {
        fill(s, r);
        r = row_nth(r, p->at[d]);
    }
    return give(s, i, r);
}
static GtkTreePath *model_get_path(GtkTreeModel *m, GtkTreeIter *i) {
    g_return_val_if_fail(IS_MINE(S(m), i), NULL);
    return row_path(i->user_data);
}
static gboolean model_step(GtkTreeModel *m, GtkTreeIter *i, int by) {
    Store *s = S(m);
    g_return_val_if_fail(IS_MINE(s, i), FALSE);
    Row *r = i->user_data;
    return give(s, i, row_nth(r->up, (int) row_at(r) + by));
}
static gboolean model_next(GtkTreeModel *m, GtkTreeIter *i) {
    return model_step(m, i, 1);
}
static gboolean model_previous(GtkTreeModel *m, GtkTreeIter *i) {
    return model_step(m, i, -1);
}
static gboolean model_nth(GtkTreeModel *m, GtkTreeIter *i, GtkTreeIter *up, int n) {
    Store *s = S(m);
    Row *r = row_of(s, up);
    fill(s, r);
    return give(s, i, row_nth(r, n));
}
static gboolean model_children(GtkTreeModel *m, GtkTreeIter *i, GtkTreeIter *up) {
    return model_nth(m, i, up, 0);
}
static int model_count(GtkTreeModel *m, GtkTreeIter *i) {
    Store *s = S(m);
    Row *r = row_of(s, i);
    fill(s, r);
    return row_count(r);
}
static gboolean model_has(GtkTreeModel *m, GtkTreeIter *i) {
    return model_count(m, i) > 0;
}
static gboolean model_parent(GtkTreeModel *m, GtkTreeIter *i, GtkTreeIter *below) {
    Row *up = ((Row *) below->user_data)->up;
    return give(S(m), i, up->up ? up : NULL);
}

static void tell_inserted(Store *s, Row *r) {
    GtkTreeIter i;
    GtkTreePath *p = row_path(r);
    give(s, &i, r);
    gtk_tree_model_row_inserted(s->model, p, &i);
    if (r->up->up && row_count(r->up) == 1) {
        gtk_tree_path_up(p);
        give(s, &i, r->up);
        gtk_tree_model_row_has_child_toggled(s->model, p, &i);
    }
    gtk_tree_path_free(p);
}
static void tell_toggled(Store *s, Row *r) {
    GtkTreeIter i;
    GtkTreePath *p = row_path(r);
    give(s, &i, r);
    gtk_tree_model_row_has_child_toggled(s->model, p, &i);
    gtk_tree_path_free(p);
}
static void tell_changed(Store *s, Row *r) {
    GtkTreeIter i;
    GtkTreePath *p = row_path(r);
    give(s, &i, r);
    gtk_tree_model_row_changed(s->model, p, &i);
    gtk_tree_path_free(p);
}
static void tell_moved(Store *s, Row *up, int *order) {
    GtkTreeIter i;
    GtkTreePath *p = row_path(up);
    give(s, &i, up);
    gtk_tree_model_rows_reordered(s->model, p, up->up ? &i : NULL, order);
    gtk_tree_path_free(p);
}
/* Take it out and tell. */
static void take_out(Store *s, Row *r) {
    GtkTreePath *p = row_path(r);
    Row *up = r->up;
    g_ptr_array_remove_index(up->in, row_at(r));
    gtk_tree_model_row_deleted(s->model, p);
    if (up->up && !row_count(up)) {
        GtkTreeIter i;
        gtk_tree_path_up(p);
        give(s, &i, up);
        gtk_tree_model_row_has_child_toggled(s->model, p, &i);
    }
    gtk_tree_path_free(p);
}
/* One row goes elsewhere among its siblings. */
static void move(Store *s, Row *r, guint to) {
    Row *up = r->up;
    guint n = row_count(up), from = row_at(r);
    if (to >= n)
        to = n - 1;
    if (from == to)
        return;
    int *order = g_new(int, n);
    for (guint i = 0; i < n; i++)
        order[i] = i == to ? from : i + (from < to ? i >= from && i < to : -(i > to && i <= from));
    gpointer *d = up->in->pdata;
    if (from < to)
        memmove(d + from, d + from + 1, sizeof *d * (to - from));
    else
        memmove(d + to + 1, d + to, sizeof *d * (from - to));
    d[to] = r;
    tell_moved(s, up, order);
    g_free(order);
}
static void put_in_order(Store *s, Row *up, const int *order) {
    guint n = row_count(up);
    gpointer *old = g_memdup2(up->in->pdata, sizeof(gpointer) * n);
    for (guint i = 0; i < n; i++)
        up->in->pdata[i] = old[order[i]];
    g_free(old);
}

/* ---- Sorting ---- */

/* The row as the function to compare wants it: in a store that is its own, else the
 * other model's. */
static void of_iter(Store *, Row *, GtkTreeIter *);
typedef struct {
    Store *s;
    Sort by, *b;
    GtkTreeIter *iters;
} Sorting;
static int by_order(const void *a, const void *b, void *data) {
    Sorting *g = data;
    int x = *(const int *) a, y = *(const int *) b;
    int r = row_compare(g->s->of ? g->s->of : g->s->model, &g->s->sorts, g->b, &g->iters[x], &g->iters[y]);
    return r ? r : (x > y) - (x < y);
}
/* New order for rows, or null if it is right already. */
static int *sorted(Store *s, Row *up) {
    guint n = row_count(up);
    Sorting g = {s};
    Sort *b = sort_of(&s->sorts, s->sorts.id);
    if (n < 2)
        return NULL;
    if (b)
        g.by = *b, g.b = &g.by;
    g.iters = g_new(GtkTreeIter, n);
    int *order = g_new(int, n);
    gboolean same = TRUE;
    for (guint i = 0; i < n; i++) {
        order[i] = i;
        of_iter(s, up->in->pdata[i], &g.iters[i]);
    }
    if (sorts(&s->sorts))
        g_qsort_with_data(order, n, sizeof(int), by_order, &g);
    else if (s->of) /* as in the other model */
        for (guint i = 0; i < n; i++)
            order[((Row *) up->in->pdata[i])->from] = i;
    for (guint i = 0; same && i < n; i++)
        same = order[i] == (int) i;
    if (same)
        g_clear_pointer(&order, g_free);
    g_free(g.iters);
    return order;
}
static void sort_all(Store *s, Row *up) {
    int *order = sorted(s, up);
    if (order) {
        put_in_order(s, up, order);
        tell_moved(s, up, order);
        g_free(order);
    }
    for (guint i = 0; i < row_count(up); i++)
        sort_all(s, up->in->pdata[i]);
}
/* Where a row belongs. It may be among the others already. */
static guint place_for(Store *s, Row *up, Row *r) {
    GtkTreeIter a, b;
    guint n = row_count(up), low = 0, high = n, own = G_MAXUINT;
    Sort *by = sort_of(&s->sorts, s->sorts.id);
    GtkTreeModel *m = s->of ? s->of : s->model;
    of_iter(s, r, &a);
    if (r->up && n && row_nth(up, row_at(r)) == r) {
        own = r->at, high--;
        /* If it is fine where it is, it stays. */
        Row *before = own ? up->in->pdata[own - 1] : NULL, *after = own + 1 < n ? up->in->pdata[own + 1] : NULL;
        gboolean fine = TRUE;
        if (before) {
            of_iter(s, before, &b);
            fine = row_compare(m, &s->sorts, by, &b, &a) <= 0;
        }
        if (fine && after) {
            of_iter(s, after, &b);
            fine = row_compare(m, &s->sorts, by, &a, &b) <= 0;
        }
        if (fine)
            return own;
    }
    while (low < high) {
        guint mid = (low + high) / 2;
        of_iter(s, up->in->pdata[mid + (mid >= own)], &b);
        if (row_compare(m, &s->sorts, by, &b, &a) <= 0)
            low = mid + 1;
        else
            high = mid;
    }
    return low;
}

static gboolean sortable_get(GtkTreeSortable *m, int *id, GtkSortType *order) {
    Store *s = S(m);
    if (id)
        *id = s->sorts.id;
    if (order)
        *order = s->sorts.order;
    return s->sorts.id >= 0;
}
static void sortable_set(GtkTreeSortable *m, int id, GtkSortType order) {
    Store *s = S(m);
    if (s->sorts.id == id && s->sorts.order == order)
        return;
    if (id == GTK_TREE_SORTABLE_DEFAULT_SORT_COLUMN_ID)
        g_return_if_fail(s->of || sort_of(&s->sorts, id));
    s->sorts.id = id;
    s->sorts.order = order;
    gtk_tree_sortable_sort_column_changed(m);
    if (sorts(&s->sorts) || s->of)
        sort_all(s, &s->top);
}
static void sortable_function(GtkTreeSortable *m, int id, GtkTreeIterCompareFunc by, gpointer data, GDestroyNotify free) {
    Store *s = S(m);
    sort_put(&s->sorts, id, by, data, free);
    if (s->sorts.id == id && sorts(&s->sorts))
        sort_all(s, &s->top);
}
static void sortable_default(GtkTreeSortable *m, GtkTreeIterCompareFunc by, gpointer data, GDestroyNotify free) {
    sortable_function(m, GTK_TREE_SORTABLE_DEFAULT_SORT_COLUMN_ID, by, data, free);
}
static gboolean sortable_has_default(GtkTreeSortable *m) {
    return sort_of(&S(m)->sorts, GTK_TREE_SORTABLE_DEFAULT_SORT_COLUMN_ID) != NULL;
}
static void sortable_iface(GtkTreeSortableIface *f) {
    f->get_sort_column_id = sortable_get;
    f->set_sort_column_id = sortable_set;
    f->set_sort_func = sortable_function;
    f->set_default_sort_func = sortable_default;
    f->has_default_sort_func = sortable_has_default;
}

/* ---- GtkListStore and GtkTreeStore ---- */

static void values_free(Store *s, Row *r) {
    for (guint i = 0; i < row_count(r); i++)
        values_free(s, r->in->pdata[i]);
    for (int c = 0; r->values && c < s->columns; c++)
        if (G_IS_VALUE(&r->values[c]))
            g_value_unset(&r->values[c]);
    g_clear_pointer(&r->values, g_free);
}
static void store_free(Store *s) {
    values_free(s, &s->top);
    g_clear_pointer(&s->top.in, g_ptr_array_unref);
    g_array_unref(s->sorts.all);
    g_free(s->types);
    g_free(s);
}
static GtkTreeModelFlags store_flags(GtkTreeModel *m) {
    return GTK_TREE_MODEL_ITERS_PERSIST | (S(m)->list ? GTK_TREE_MODEL_LIST_ONLY : 0);
}
static int store_columns(GtkTreeModel *m) {
    return S(m)->columns;
}
static GType store_type(GtkTreeModel *m, int c) {
    Store *s = S(m);
    g_return_val_if_fail(c >= 0 && c < s->columns, G_TYPE_INVALID);
    return s->types[c];
}
static void store_value(GtkTreeModel *m, GtkTreeIter *i, int c, GValue *v) {
    Store *s = S(m);
    g_return_if_fail(c >= 0 && c < s->columns);
    g_return_if_fail(IS_MINE(s, i));
    Row *r = i->user_data;
    g_value_init(v, s->types[c]);
    if (r->values && G_IS_VALUE(&r->values[c]))
        g_value_copy(&r->values[c], v);
}
static void store_model(GtkTreeModelIface *f) {
    f->get_flags = store_flags;
    f->get_n_columns = store_columns;
    f->get_column_type = store_type;
    f->get_iter = model_get_iter;
    f->get_path = model_get_path;
    f->get_value = store_value;
    f->iter_next = model_next;
    f->iter_previous = model_previous;
    f->iter_children = model_children;
    f->iter_has_child = model_has;
    f->iter_n_children = model_count;
    f->iter_nth_child = model_nth;
    f->iter_parent = model_parent;
}
static void store_types(Store *s, int n, const GType *types) {
    g_return_if_fail(!row_count(&s->top) && !s->columns);
    for (int i = 0; i < n; i++)
        if (!G_TYPE_IS_VALUE(types[i])) {
            g_warning("%s: Invalid type %s", G_STRLOC, g_type_name(types[i]));
            return;
        }
    s->types = g_memdup2(types, sizeof(GType) * n);
    s->columns = n;
}

static gboolean put(Store *s, Row *r, int c, GValue *v) {
    GValue other = G_VALUE_INIT;
    if (c < 0 || c >= s->columns) {
        g_warning("%s: Invalid column number %d added to iter (remember to end your list of columns with a -1)", G_STRLOC,
                  c);
        return FALSE;
    }
    if (!g_type_is_a(G_VALUE_TYPE(v), s->types[c])) {
        g_value_init(&other, s->types[c]);
        if (!g_value_transform(v, &other)) {
            g_warning("%s: Unable to convert from %s to %s", G_STRLOC, g_type_name(G_VALUE_TYPE(v)),
                      g_type_name(s->types[c]));
            g_value_unset(&other);
            return FALSE;
        }
        v = &other;
    }
    if (!r->values)
        r->values = g_new0(GValue, s->columns);
    if (!G_IS_VALUE(&r->values[c]))
        g_value_init(&r->values[c], s->types[c]);
    g_value_copy(v, &r->values[c]);
    if (v == &other)
        g_value_unset(&other);
    return TRUE;
}
/* Does a change of this column change the order? */
static gboolean matters(Store *s, int c) {
    return sorts(&s->sorts) && (c == s->sorts.id || sort_of(&s->sorts, s->sorts.id));
}
static void put_valist(Store *s, Row *r, va_list ap, gboolean *changed, gboolean *again) {
    for (int c; (c = va_arg(ap, int)) != -1;) {
        if (c < 0 || c >= s->columns) {
            g_warning("%s: Invalid column number %d added to iter (remember to end your list of columns with a -1)",
                      G_STRLOC, c);
            return;
        }
        GValue v = G_VALUE_INIT;
        char *error = NULL;
        G_VALUE_COLLECT_INIT(&v, s->types[c], ap, 0, &error);
        if (error) {
            g_warning("%s: %s", G_STRLOC, error);
            g_free(error);
            return;
        }
        *changed |= put(s, r, c, &v);
        *again |= matters(s, c);
        g_value_unset(&v);
    }
}
static void put_values(Store *s, Row *r, const int *columns, const GValue *v, int n, gboolean *changed, gboolean *again) {
    for (int i = 0; i < n; i++) {
        *changed |= put(s, r, columns[i], (GValue *) &v[i]);
        *again |= matters(s, columns[i]);
    }
}
static void after_put(Store *s, Row *r, gboolean changed, gboolean again) {
    if (again)
        move(s, r, place_for(s, r->up, r));
    if (changed)
        tell_changed(s, r);
}
static void insert(Store *s, GtkTreeIter *i, Row *up, int at, Row *r, gboolean by_value) {
    guint n = row_count(up);
    row_put(up, by_value ? place_for(s, up, r) : at < 0 || (guint) at > n ? n : (guint) at, r);
    give(s, i, r);
    tell_inserted(s, r);
}
/* The same among those of another one */
static void insert_by(Store *s, GtkTreeIter *i, Row *up, GtkTreeIter *by, int plus) {
    Row *sibling = by ? by->user_data : NULL;
    insert(s, i, sibling ? sibling->up : up, sibling ? (int) row_at(sibling) + plus : plus ? 0 : -1, g_new0(Row, 1), FALSE);
}
static gboolean remove_row(Store *s, GtkTreeIter *i) {
    Row *r = i->user_data, *next = row_nth(r->up, row_at(r) + 1);
    values_free(s, r);
    take_out(s, r);
    return give(s, i, next);
}
static void clear(Store *s) {
    while (row_count(&s->top)) {
        GtkTreeIter i;
        give(s, &i, row_nth(&s->top, row_count(&s->top) - 1));
        remove_row(s, &i);
    }
    s->stamp += 2;
}
static gboolean is_in(const Row *up, const Row *r) {
    for (guint i = 0; i < row_count(up); i++)
        if (up->in->pdata[i] == r || is_in(up->in->pdata[i], r))
            return TRUE;
    return FALSE;
}
static void move_by(Store *s, GtkTreeIter *i, GtkTreeIter *by, int plus) {
    Row *r = i->user_data, *b = by ? by->user_data : NULL;
    g_return_if_fail(!sorts(&s->sorts));
    g_return_if_fail(!b || b->up == r->up);
    guint to = b ? row_at(b) + plus : plus ? 0 : row_count(r->up) - 1;
    if (b && row_at(r) < to)
        to--;
    move(s, r, to);
}
static void reorder(Store *s, Row *up, int *order) {
    if (!row_count(up))
        return;
    g_return_if_fail(!sorts(&s->sorts));
    put_in_order(s, up, order);
    tell_moved(s, up, order);
}
static void swap(Store *s, GtkTreeIter *a, GtkTreeIter *b) {
    Row *x = a->user_data, *y = b->user_data;
    g_return_if_fail(x->up == y->up);
    guint i = row_at(x), j = row_at(y), n = row_count(x->up);
    if (i == j)
        return;
    int *order = g_new(int, n);
    for (guint k = 0; k < n; k++)
        order[k] = k == i ? j : k == j ? i : k;
    reorder(s, x->up, order);
    g_free(order);
}

/* A row that is dragged. */
static GdkContentProvider *drag_get(GtkTreeDragSource *m, GtkTreePath *p) {
    return gtk_tree_create_row_drag_content(GTK_TREE_MODEL(m), p);
}
static gboolean drag_delete(GtkTreeDragSource *m, GtkTreePath *p) {
    GtkTreeIter i;
    if (!gtk_tree_model_get_iter(GTK_TREE_MODEL(m), &i, p))
        return FALSE;
    remove_row(S(m), &i);
    return TRUE;
}
static gboolean drag_can(GtkTreeDragSource *m, GtkTreePath *p) {
    return TRUE;
}
static void copy_row(Store *s, Row *from, Row *to) {
    GtkTreeIter i;
    if (from->values) {
        to->values = g_new0(GValue, s->columns);
        for (int c = 0; c < s->columns; c++)
            if (G_IS_VALUE(&from->values[c])) {
                g_value_init(&to->values[c], s->types[c]);
                g_value_copy(&from->values[c], &to->values[c]);
            }
    }
    if (to->up)
        tell_inserted(s, to);
    for (guint k = 0; k < row_count(from); k++) {
        Row *r = g_new0(Row, 1);
        row_put(to, k, r);
        give(s, &i, r);
        copy_row(s, from->in->pdata[k], r);
    }
}
static gboolean drop_can(GtkTreeDragDest *m, GtkTreePath *to, const GValue *v) {
    GtkTreeModel *from;
    GtkTreePath *p = NULL;
    GtkTreeIter i;
    gboolean can = FALSE;
    Store *s = S(m);
    if (gtk_tree_get_row_drag_data(v, &from, &p) && from == s->model && !sorts(&s->sorts)) {
        can = s->list ? to->depth == 1 && to->at[0] <= (int) row_count(&s->top) : !gtk_tree_path_is_ancestor(p, to);
        if (can && to->depth > 1) {
            GtkTreePath *up = gtk_tree_path_copy(to);
            gtk_tree_path_up(up);
            can = gtk_tree_model_get_iter(s->model, &i, up);
            gtk_tree_path_free(up);
        }
    }
    gtk_tree_path_free(p);
    return can;
}
static gboolean drop_put(GtkTreeDragDest *m, GtkTreePath *to, const GValue *v) {
    GtkTreeModel *from;
    GtkTreePath *p = NULL;
    GtkTreeIter i, u;
    Store *s = S(m);
    gboolean done = FALSE;
    if (drop_can(m, to, v) && gtk_tree_get_row_drag_data(v, &from, &p) && gtk_tree_model_get_iter(from, &i, p)) {
        Row *up = &s->top, *r = g_new0(Row, 1);
        if (to->depth > 1) {
            GtkTreePath *q = gtk_tree_path_copy(to);
            gtk_tree_path_up(q);
            gtk_tree_model_get_iter(from, &u, q);
            up = u.user_data;
            gtk_tree_path_free(q);
        }
        row_put(up, MIN((guint) to->at[to->depth - 1], row_count(up)), r);
        copy_row(s, i.user_data, r);
        done = TRUE;
    }
    gtk_tree_path_free(p);
    return done;
}
static void drag_source(GtkTreeDragSourceIface *f) {
    f->row_draggable = drag_can;
    f->drag_data_get = drag_get;
    f->drag_data_delete = drag_delete;
}
static void drag_dest(GtkTreeDragDestIface *f) {
    f->drag_data_received = drop_put;
    f->row_drop_possible = drop_can;
}

/* What only differs in the name. UP is how new rows of trees get a parent. */
#define STORE(Type, type, TYPE, UP, UP_OF)                                                                              \
    void type##__init(Type *m) {                                                                                       \
        Store *s = TYPE##_P(m)->s = store_new(m);                                                                      \
        s->list = GTK_IS_LIST_STORE(m);                                                                                \
        s->top.known = TRUE;                                                                                           \
    }                                                                                                                  \
    void type##__finalize(Type *m) {                                                                                   \
        store_free(TYPE##_P(m)->s);                                                                                    \
    }                                                                                                                  \
    void type##__tree_model(GtkTreeModelIface *f) {                                                                    \
        store_model(f);                                                                                                \
    }                                                                                                                  \
    void type##__tree_sortable(GtkTreeSortableIface *f) {                                                              \
        sortable_iface(f);                                                                                             \
    }                                                                                                                  \
    void type##__tree_drag_source(GtkTreeDragSourceIface *f) {                                                         \
        drag_source(f);                                                                                                \
    }                                                                                                                  \
    void type##__tree_drag_dest(GtkTreeDragDestIface *f) {                                                             \
        drag_dest(f);                                                                                                  \
    }                                                                                                                  \
    void type##_set_column_types(Type *m, int n, GType *types) {                                                       \
        store_types(S(m), n, types);                                                                                   \
    }                                                                                                                  \
    Type *type##_newv(int n, GType *types) {                                                                           \
        Type *m = g_object_new(type##_get_type(), NULL);                                                               \
        store_types(S(m), n, types);                                                                                   \
        return m;                                                                                                      \
    }                                                                                                                  \
    Type *type##_new(int n, ...) {                                                                                     \
        GType *types = g_new(GType, n);                                                                                \
        va_list ap;                                                                                                    \
        va_start(ap, n);                                                                                               \
        for (int i = 0; i < n; i++)                                                                                    \
            types[i] = va_arg(ap, GType);                                                                              \
        va_end(ap);                                                                                                    \
        Type *m = type##_newv(n, types);                                                                               \
        g_free(types);                                                                                                 \
        return m;                                                                                                      \
    }                                                                                                                  \
    void type##_set_value(Type *m, GtkTreeIter *i, int c, GValue *v) {                                                 \
        Store *s = S(m);                                                                                               \
        g_return_if_fail(IS_MINE(s, i));                                                                               \
        after_put(s, i->user_data, put(s, i->user_data, c, v), matters(s, c));                                         \
    }                                                                                                                  \
    void type##_set_valuesv(Type *m, GtkTreeIter *i, int *columns, GValue *v, int n) {                                 \
        Store *s = S(m);                                                                                               \
        gboolean changed = FALSE, again = FALSE;                                                                       \
        g_return_if_fail(IS_MINE(s, i));                                                                               \
        put_values(s, i->user_data, columns, v, n, &changed, &again);                                                  \
        after_put(s, i->user_data, changed, again);                                                                    \
    }                                                                                                                  \
    void type##_set_valist(Type *m, GtkTreeIter *i, va_list ap) {                                                      \
        Store *s = S(m);                                                                                               \
        gboolean changed = FALSE, again = FALSE;                                                                       \
        g_return_if_fail(IS_MINE(s, i));                                                                               \
        put_valist(s, i->user_data, ap, &changed, &again);                                                             \
        after_put(s, i->user_data, changed, again);                                                                    \
    }                                                                                                                  \
    void type##_set(Type *m, GtkTreeIter *i, ...) {                                                                    \
        va_list ap;                                                                                                    \
        va_start(ap, i);                                                                                               \
        type##_set_valist(m, i, ap);                                                                                   \
        va_end(ap);                                                                                                    \
    }                                                                                                                  \
    gboolean type##_remove(Type *m, GtkTreeIter *i) {                                                                  \
        g_return_val_if_fail(IS_MINE(S(m), i), FALSE);                                                                 \
        return remove_row(S(m), i);                                                                                    \
    }                                                                                                                  \
    void type##_clear(Type *m) {                                                                                       \
        clear(S(m));                                                                                                   \
    }                                                                                                                  \
    void type##_append(Type *m, GtkTreeIter *i UP) {                                                                   \
        insert(S(m), i, UP_OF, -1, g_new0(Row, 1), FALSE);                                                             \
    }                                                                                                                  \
    void type##_prepend(Type *m, GtkTreeIter *i UP) {                                                                  \
        insert(S(m), i, UP_OF, 0, g_new0(Row, 1), FALSE);                                                              \
    }                                                                                                                  \
    void type##_insert(Type *m, GtkTreeIter *i UP, int at) {                                                           \
        insert(S(m), i, UP_OF, at, g_new0(Row, 1), FALSE);                                                             \
    }                                                                                                                  \
    void type##_insert_before(Type *m, GtkTreeIter *i UP, GtkTreeIter *by) {                                           \
        insert_by(S(m), i, UP_OF, by, 0);                                                                              \
    }                                                                                                                  \
    void type##_insert_after(Type *m, GtkTreeIter *i UP, GtkTreeIter *by) {                                            \
        insert_by(S(m), i, UP_OF, by, 1);                                                                              \
    }                                                                                                                  \
    void type##_insert_with_values(Type *m, GtkTreeIter *i UP, int at, ...) {                                          \
        Store *s = S(m);                                                                                               \
        GtkTreeIter own;                                                                                               \
        Row *r = g_new0(Row, 1), *in = UP_OF;                                                                          \
        gboolean changed = FALSE, again = FALSE;                                                                       \
        va_list ap;                                                                                                    \
        va_start(ap, at);                                                                                              \
        put_valist(s, r, ap, &changed, &again);                                                                        \
        va_end(ap);                                                                                                    \
        insert(s, i ? i : &own, in, at, r, again);                                                                     \
    }                                                                                                                  \
    void type##_insert_with_valuesv(Type *m, GtkTreeIter *i UP, int at, int *columns, GValue *v, int n) {              \
        Store *s = S(m);                                                                                               \
        GtkTreeIter own;                                                                                               \
        Row *r = g_new0(Row, 1), *in = UP_OF;                                                                          \
        gboolean changed = FALSE, again = FALSE;                                                                       \
        put_values(s, r, columns, v, n, &changed, &again);                                                             \
        insert(s, i ? i : &own, in, at, r, again);                                                                     \
    }                                                                                                                  \
    gboolean type##_iter_is_valid(Type *m, GtkTreeIter *i) {                                                           \
        return IS_MINE(S(m), i) && is_in(&S(m)->top, i->user_data);                                                    \
    }                                                                                                                  \
    void type##_swap(Type *m, GtkTreeIter *a, GtkTreeIter *b) {                                                        \
        swap(S(m), a, b);                                                                                              \
    }                                                                                                                  \
    void type##_move_before(Type *m, GtkTreeIter *i, GtkTreeIter *by) {                                                \
        move_by(S(m), i, by, 0);                                                                                       \
    }                                                                                                                  \
    void type##_move_after(Type *m, GtkTreeIter *i, GtkTreeIter *by) {                                                 \
        move_by(S(m), i, by, 1);                                                                                       \
    }
#define COMMA ,
STORE(GtkListStore, gtk_list_store, GTK_LIST_STORE, , &S(m)->top)
STORE(GtkTreeStore, gtk_tree_store, GTK_TREE_STORE, COMMA GtkTreeIter *up, row_of(S(m), up))

void gtk_list_store_reorder(GtkListStore *m, int *order) {
    reorder(S(m), &S(m)->top, order);
}
void gtk_tree_store_reorder(GtkTreeStore *m, GtkTreeIter *up, int *order) {
    reorder(S(m), row_of(S(m), up), order);
}
gboolean gtk_tree_store_is_ancestor(GtkTreeStore *m, GtkTreeIter *i, GtkTreeIter *below) {
    for (Row *r = ((Row *) below->user_data)->up; r; r = r->up)
        if (r == i->user_data)
            return TRUE;
    return FALSE;
}
int gtk_tree_store_iter_depth(GtkTreeStore *m, GtkTreeIter *i) {
    int d = -1;
    for (Row *r = i->user_data; r->up; r = r->up)
        d++;
    return d;
}

/* ---- GtkTreeModelFilter and GtkTreeModelSort: rows of another model ---- */

/* Where the other model has it. Null if what this shows is gone. */
static GtkTreePath *of_path(Store *s, Row *r) {
    GtkTreePath *p = s->root ? gtk_tree_row_reference_get_path(s->root) : gtk_tree_path_new();
    int n = 0;
    if (!p)
        return NULL;
    for (Row *q = r; q->up; q = q->up)
        n++;
    path_room(p, p->depth + n);
    p->depth += n;
    for (int d = p->depth - 1; r->up; r = r->up, d--)
        p->at[d] = r->from;
    return p;
}
static void of_iter(Store *s, Row *r, GtkTreeIter *i) {
    if (!s->of) {
        give(s, i, r);
        return;
    }
    GtkTreePath *p = of_path(s, r);
    if (!p || !p->depth || !gtk_tree_model_get_iter(s->of, i, p))
        *i = (GtkTreeIter) {0};
    gtk_tree_path_free(p);
}
/* Above all rows, there is no iterator. */
static GtkTreeIter *of_up(Store *s, Row *r, GtkTreeIter *i) {
    if (!r->up && !s->root)
        return NULL;
    of_iter(s, r, i);
    return i;
}
static gboolean shows(Store *s, GtkTreeIter *i) {
    return !s->filter || GTK_TREE_MODEL_FILTER_GET_CLASS(s->model)->visible(GTK_TREE_MODEL_FILTER(s->model), s->of, i);
}
static gboolean filter_visible(GtkTreeModelFilter *m, GtkTreeModel *of, GtkTreeIter *i) {
    Store *s = S(m);
    if (s->shows)
        return s->shows(of, i, s->shows_data);
    if (s->shows_column < 0)
        return TRUE;
    GValue v = G_VALUE_INIT;
    gtk_tree_model_get_value(of, i, s->shows_column, &v);
    gboolean yes = g_value_get_boolean(&v);
    g_value_unset(&v);
    return yes;
}
/* Find out about the rows below, without telling. */
static void fill(Store *s, Row *up) {
    GtkTreeIter i, u;
    if (up->known || !s->of)
        return;
    up->known = TRUE;
    if (s->root && !gtk_tree_row_reference_valid(s->root))
        return;
    if (gtk_tree_model_iter_children(s->of, &i, of_up(s, up, &u))) {
        int n = 0;
        do {
            if (shows(s, &i)) {
                Row *r = g_new0(Row, 1);
                r->from = n;
                row_put(up, row_count(up), r);
            }
            n++;
        } while (gtk_tree_model_iter_next(s->of, &i));
    }
    int *order = s->filter ? NULL : sorted(s, up);
    if (order)
        put_in_order(s, up, order);
    g_free(order);
}
static Row *shown_from(Row *up, int from) {
    for (guint i = 0; i < row_count(up); i++)
        if (((Row *) up->in->pdata[i])->from == from)
            return up->in->pdata[i];
    return NULL;
}
/* The row above one in the other model, if it's here and its rows are known. Ends with
 * the depth in which the row is. */
static Row *shown_above(Store *s, GtkTreePath *p, int *depth) {
    Row *r = &s->top;
    int d = 0;
    if (s->root) {
        GtkTreePath *root = gtk_tree_row_reference_get_path(s->root);
        gboolean in = root && gtk_tree_path_is_ancestor(root, p);
        d = root ? root->depth : 0;
        gtk_tree_path_free(root);
        if (!in)
            return NULL;
    }
    for (; r && d < p->depth - 1; d++)
        r = shown_from(r, p->at[d]);
    *depth = d;
    return r;
}
static void show(Store *s, Row *up, int from) {
    Row *r = g_new0(Row, 1);
    r->from = from;
    r->up = up;
    guint at = 0;
    if (!s->filter && sorts(&s->sorts))
        at = place_for(s, up, r);
    else
        while (at < row_count(up) && ((Row *) up->in->pdata[at])->from < from)
            at++;
    row_put(up, at, r);
    tell_inserted(s, r);
    /* It may have been there all along, with others below. */
    if (shown_from(up, from) == r) {
        fill(s, r);
        if (row_count(r))
            tell_toggled(s, r);
    }
}
/* One row changed: it may come, go, or be elsewhere. */
static void again(Store *s, Row *up, int from, GtkTreeIter *i, gboolean tell) {
    Row *r = shown_from(up, from);
    gboolean yes = shows(s, i);
    if (r && !yes)
        take_out(s, r);
    else if (!r && yes)
        show(s, up, from);
    else if (r) {
        if (!s->filter && sorts(&s->sorts))
            move(s, r, place_for(s, up, r));
        if (tell)
            tell_changed(s, r);
    }
}
static void of_changed(GtkTreeModel *of, GtkTreePath *p, GtkTreeIter *i, Store *s) {
    int d;
    Row *up = shown_above(s, p, &d);
    if (up && up->known)
        again(s, up, p->at[d], i, TRUE);
}
static void of_inserted(GtkTreeModel *of, GtkTreePath *p, GtkTreeIter *i, Store *s) {
    int d;
    Row *up = shown_above(s, p, &d);
    if (!up || !up->known)
        return;
    for (guint k = 0; k < row_count(up); k++) {
        Row *r = up->in->pdata[k];
        r->from += r->from >= p->at[d];
    }
    if (shows(s, i))
        show(s, up, p->at[d]);
}
static void of_deleted(GtkTreeModel *of, GtkTreePath *p, Store *s) {
    int d;
    if (s->root && !gtk_tree_row_reference_valid(s->root)) {
        while (row_count(&s->top))
            take_out(s, row_nth(&s->top, row_count(&s->top) - 1));
        return;
    }
    Row *up = shown_above(s, p, &d), *gone;
    if (!up || !up->known)
        return;
    gone = shown_from(up, p->at[d]);
    for (guint k = 0; k < row_count(up); k++) {
        Row *r = up->in->pdata[k];
        r->from -= r->from > p->at[d];
    }
    if (gone)
        take_out(s, gone);
}
static void of_toggled(GtkTreeModel *of, GtkTreePath *p, GtkTreeIter *i, Store *s) {
    int d;
    Row *up = shown_above(s, p, &d);
    if (!up || !up->known)
        return;
    again(s, up, p->at[d], i, FALSE);
    Row *r = shown_from(up, p->at[d]);
    if (r && !r->known)
        tell_toggled(s, r);
}
static int by_from(const void *a, const void *b, void *data) {
    gpointer *rows = data;
    return ((Row *) rows[*(const int *) a])->from - ((Row *) rows[*(const int *) b])->from;
}
static void of_reordered(GtkTreeModel *of, GtkTreePath *p, GtkTreeIter *i, int *order, Store *s) {
    int d;
    GtkTreePath *below = gtk_tree_path_copy(p);
    gtk_tree_path_down(below);
    Row *up = shown_above(s, below, &d);
    gtk_tree_path_free(below);
    if (!up || !up->known || !row_count(up))
        return;
    int n = gtk_tree_model_iter_n_children(of, p->depth ? i : NULL), *now = g_new(int, n);
    for (int k = 0; k < n; k++)
        now[order[k]] = k;
    guint own = row_count(up);
    for (guint k = 0; k < own; k++) {
        Row *r = up->in->pdata[k];
        r->from = now[r->from];
    }
    g_free(now);
    if (!s->filter && sorts(&s->sorts))
        return;
    int *mine = g_new(int, own);
    for (guint k = 0; k < own; k++)
        mine[k] = k;
    g_qsort_with_data(mine, own, sizeof(int), by_from, up->in->pdata);
    put_in_order(s, up, mine);
    tell_moved(s, up, mine);
    g_free(mine);
}

static void of_model(Store *s, GtkTreeModel *of) {
    if (s->of) {
        g_signal_handlers_disconnect_by_data(s->of, s);
        g_clear_pointer(&s->top.in, g_ptr_array_unref);
        g_object_unref(s->of);
    }
    s->of = of ? g_object_ref(of) : NULL;
    if (of) {
        g_signal_connect(of, "row-changed", G_CALLBACK(of_changed), s);
        g_signal_connect(of, "row-inserted", G_CALLBACK(of_inserted), s);
        g_signal_connect(of, "row-deleted", G_CALLBACK(of_deleted), s);
        g_signal_connect(of, "row-has-child-toggled", G_CALLBACK(of_toggled), s);
        g_signal_connect(of, "rows-reordered", G_CALLBACK(of_reordered), s);
    }
}
static GtkTreeModelFlags of_flags(GtkTreeModel *m) {
    Store *s = S(m);
    return s->of ? gtk_tree_model_get_flags(s->of) & GTK_TREE_MODEL_LIST_ONLY : 0;
}
static int of_columns(GtkTreeModel *m) {
    Store *s = S(m);
    return s->modify ? s->columns : s->of ? gtk_tree_model_get_n_columns(s->of) : 0;
}
static GType of_type(GtkTreeModel *m, int c) {
    Store *s = S(m);
    return s->modify ? s->types[c] : gtk_tree_model_get_column_type(s->of, c);
}
static void of_value(GtkTreeModel *m, GtkTreeIter *i, int c, GValue *v) {
    Store *s = S(m);
    GtkTreeIter from;
    g_return_if_fail(IS_MINE(s, i));
    if (s->modify) {
        g_value_init(v, s->types[c]);
        s->modify(m, i, v, c, s->modify_data);
        return;
    }
    of_iter(s, i->user_data, &from);
    gtk_tree_model_get_value(s->of, &from, c, v);
}
static void of_iface(GtkTreeModelIface *f) {
    store_model(f);
    f->get_flags = of_flags;
    f->get_n_columns = of_columns;
    f->get_column_type = of_type;
    f->get_value = of_value;
}
static gboolean to_own(Store *s, GtkTreePath *p, Row **out) {
    int d;
    Row *up;
    if (!p->depth)
        return FALSE;
    /* Rows that nobody asked for yet may be on the way. */
    Row *r = &s->top;
    GtkTreePath *root = s->root ? gtk_tree_row_reference_get_path(s->root) : NULL;
    for (d = root ? root->depth : 0; r && d < p->depth - 1; d++) {
        fill(s, r);
        r = shown_from(r, p->at[d]);
    }
    gtk_tree_path_free(root);
    if (r)
        fill(s, r);
    up = shown_above(s, p, &d);
    *out = up ? shown_from(up, p->at[d]) : NULL;
    return *out != NULL;
}

#define OF_OTHER(Type, type)                                                                                            \
    void type##_convert_iter_to_child_iter(Type *m, GtkTreeIter *of, GtkTreeIter *i) {                                 \
        of_iter(S(m), i->user_data, of);                                                                               \
    }                                                                                                                  \
    gboolean type##_convert_child_iter_to_iter(Type *m, GtkTreeIter *i, GtkTreeIter *of) {                             \
        Store *s = S(m);                                                                                               \
        Row *r = NULL;                                                                                                 \
        GtkTreePath *p = gtk_tree_model_get_path(s->of, of);                                                           \
        gboolean there = p && to_own(s, p, &r);                                                                        \
        gtk_tree_path_free(p);                                                                                         \
        give(s, i, r);                                                                                                 \
        return there;                                                                                                  \
    }                                                                                                                  \
    GtkTreePath *type##_convert_child_path_to_path(Type *m, GtkTreePath *of) {                                         \
        Row *r = NULL;                                                                                                 \
        return to_own(S(m), of, &r) ? row_path(r) : NULL;                                                              \
    }                                                                                                                  \
    GtkTreePath *type##_convert_path_to_child_path(Type *m, GtkTreePath *p) {                                          \
        GtkTreeIter i;                                                                                                 \
        return model_get_iter(GTK_TREE_MODEL(m), &i, p) ? of_path(S(m), i.user_data) : NULL;                           \
    }                                                                                                                  \
    void type##_clear_cache(Type *m) {}                                                                                \
    void type##__tree_model(GtkTreeModelIface *f) {                                                                    \
        of_iface(f);                                                                                                   \
    }                                                                                                                  \
    void type##__tree_drag_source(GtkTreeDragSourceIface *f) {                                                         \
        f->row_draggable = of_drag_can;                                                                                \
        f->drag_data_get = of_drag_get;                                                                                \
        f->drag_data_delete = of_drag_delete;                                                                          \
    }

static GtkTreePath *of_path_of(gpointer m, GtkTreePath *p) {
    GtkTreeIter i;
    return model_get_iter(m, &i, p) ? of_path(S(m), i.user_data) : NULL;
}
static gboolean of_drag_can(GtkTreeDragSource *m, GtkTreePath *p) {
    GtkTreePath *q = of_path_of(m, p);
    Store *s = S(m);
    gboolean can = q && (!GTK_IS_TREE_DRAG_SOURCE(s->of) ||
                         gtk_tree_drag_source_row_draggable(GTK_TREE_DRAG_SOURCE(s->of), q));
    gtk_tree_path_free(q);
    return can;
}
static GdkContentProvider *of_drag_get(GtkTreeDragSource *m, GtkTreePath *p) {
    GtkTreePath *q = of_path_of(m, p);
    GdkContentProvider *c = q ? gtk_tree_drag_source_drag_data_get(GTK_TREE_DRAG_SOURCE(S(m)->of), q) : NULL;
    gtk_tree_path_free(q);
    return c;
}
static gboolean of_drag_delete(GtkTreeDragSource *m, GtkTreePath *p) {
    GtkTreePath *q = of_path_of(m, p);
    gboolean done = q && gtk_tree_drag_source_drag_data_delete(GTK_TREE_DRAG_SOURCE(S(m)->of), q);
    gtk_tree_path_free(q);
    return done;
}

OF_OTHER(GtkTreeModelSort, gtk_tree_model_sort)
OF_OTHER(GtkTreeModelFilter, gtk_tree_model_filter)

static void of_free(Store *s) {
    of_model(s, NULL);
    if (s->shows_free)
        s->shows_free(s->shows_data);
    if (s->modify_free)
        s->modify_free(s->modify_data);
    gtk_tree_row_reference_free(s->root);
    store_free(s);
}
void gtk_tree_model_sort__init(GtkTreeModelSort *m) {
    GTK_TREE_MODEL_SORT_P(m)->s = store_new(m);
    GTK_TREE_MODEL_SORT_P(m)->s->sorts.id = GTK_TREE_SORTABLE_DEFAULT_SORT_COLUMN_ID;
}
void gtk_tree_model_sort__finalize(GtkTreeModelSort *m) {
    of_free(S(m));
}
void gtk_tree_model_sort__tree_sortable(GtkTreeSortableIface *f) {
    sortable_iface(f);
}
void gtk_tree_model_sort__changed(GtkTreeModelSort *m, int prop) {
    if (prop == P_GTK_TREE_MODEL_SORT_MODEL) {
        S(m)->top.known = FALSE;
        of_model(S(m), GTK_TREE_MODEL_SORT_P(m)->model);
        fill(S(m), &S(m)->top);
    }
}
GtkTreeModel *gtk_tree_model_sort_new_with_model(GtkTreeModel *of) {
    return g_object_new(GTK_TYPE_TREE_MODEL_SORT, "model", of, NULL);
}
gboolean gtk_tree_model_sort_iter_is_valid(GtkTreeModelSort *m, GtkTreeIter *i) {
    return IS_MINE(S(m), i) && is_in(&S(m)->top, i->user_data);
}
void gtk_tree_model_sort_reset_default_sort_func(GtkTreeModelSort *m) {
    Store *s = S(m);
    sort_put(&s->sorts, GTK_TREE_SORTABLE_DEFAULT_SORT_COLUMN_ID, NULL, NULL, NULL);
    if (s->sorts.id == GTK_TREE_SORTABLE_DEFAULT_SORT_COLUMN_ID)
        sort_all(s, &s->top);
}

void gtk_tree_model_filter__class_init(GtkTreeModelFilterClass *c) {
    c->visible = filter_visible;
}
void gtk_tree_model_filter__init(GtkTreeModelFilter *m) {
    GTK_TREE_MODEL_FILTER_P(m)->s = store_new(m);
    S(m)->filter = TRUE;
}
void gtk_tree_model_filter__finalize(GtkTreeModelFilter *m) {
    of_free(S(m));
}
static void refill(Store *s) {
    g_clear_pointer(&s->top.in, g_ptr_array_unref);
    s->top.known = FALSE;
    fill(s, &s->top);
}
void gtk_tree_model_filter__changed(GtkTreeModelFilter *m, int prop) {
    Store *s = S(m);
    GtkTreePath *root = GTK_TREE_MODEL_FILTER_P(m)->virtual_root;
    if (prop == P_GTK_TREE_MODEL_FILTER_CHILD_MODEL) {
        /* A reference to the root must hear about changes before this does. */
        if (GTK_TREE_MODEL_FILTER_P(m)->child_model && root && !s->root)
            s->root = gtk_tree_row_reference_new(GTK_TREE_MODEL_FILTER_P(m)->child_model, root);
        of_model(s, GTK_TREE_MODEL_FILTER_P(m)->child_model);
    } else if (prop == P_GTK_TREE_MODEL_FILTER_VIRTUAL_ROOT && s->of && root && !s->root) {
        GtkTreeModel *of = g_object_ref(s->of);
        s->root = gtk_tree_row_reference_new(of, root);
        of_model(s, of);
        g_object_unref(of);
    }
}
GtkTreeModel *gtk_tree_model_filter_new(GtkTreeModel *of, GtkTreePath *root) {
    return g_object_new(GTK_TYPE_TREE_MODEL_FILTER, "child-model", of, "virtual-root", root, NULL);
}
GtkTreeModel *gtk_tree_model_filter_get_model(GtkTreeModelFilter *m) {
    return S(m)->of;
}
void gtk_tree_model_filter_set_visible_func(GtkTreeModelFilter *m, GtkTreeModelFilterVisibleFunc f, gpointer data,
                                            GDestroyNotify free) {
    Store *s = S(m);
    g_return_if_fail(!s->shows);
    s->shows = f;
    s->shows_data = data;
    s->shows_free = free;
    refill(s);
}
void gtk_tree_model_filter_set_visible_column(GtkTreeModelFilter *m, int c) {
    S(m)->shows_column = c;
    refill(S(m));
}
void gtk_tree_model_filter_set_modify_func(GtkTreeModelFilter *m, int n, GType *types, GtkTreeModelFilterModifyFunc f,
                                           gpointer data, GDestroyNotify free) {
    Store *s = S(m);
    s->columns = n;
    s->types = g_memdup2(types, sizeof(GType) * n);
    s->modify = f;
    s->modify_data = data;
    s->modify_free = free;
}
static void refilter(Store *s, Row *up) {
    GtkTreeIter i, u;
    if (!up->known || !gtk_tree_model_iter_children(s->of, &i, of_up(s, up, &u)))
        return;
    int n = 0;
    do {
        again(s, up, n, &i, TRUE);
        n++;
    } while (gtk_tree_model_iter_next(s->of, &i));
    for (guint k = 0; k < row_count(up); k++)
        refilter(s, up->in->pdata[k]);
}
void gtk_tree_model_filter_refilter(GtkTreeModelFilter *m) {
    fill(S(m), &S(m)->top);
    refilter(S(m), &S(m)->top);
}

/* ---- Rows that are dragged ---- */

typedef struct {
    GtkTreeModel *model;
    GtkTreePath *path;
} KgRowData;
static gpointer data_copy(gpointer from) {
    KgRowData *d = g_memdup2(from, sizeof *d);
    g_object_ref(d->model);
    d->path = gtk_tree_path_copy(d->path);
    return d;
}
static void data_free(gpointer data) {
    KgRowData *d = data;
    g_object_unref(d->model);
    gtk_tree_path_free(d->path);
    g_free(d);
}
GType gtk_tree_row_data_get_type(void) {
    static GType t;
    return t ? t : (t = g_boxed_type_register_static("GtkTreeRowData", data_copy, data_free));
}
GdkContentProvider *gtk_tree_create_row_drag_content(GtkTreeModel *m, GtkTreePath *p) {
    KgRowData d = {m, p};
    return gdk_content_provider_new_typed(GTK_TYPE_TREE_ROW_DATA, &d);
}
gboolean gtk_tree_get_row_drag_data(const GValue *v, GtkTreeModel **m, GtkTreePath **p) {
    if (!G_VALUE_HOLDS(v, GTK_TYPE_TREE_ROW_DATA) || !g_value_get_boxed(v))
        return FALSE;
    KgRowData *d = g_value_get_boxed(v);
    if (m)
        *m = d->model;
    if (p)
        *p = gtk_tree_path_copy(d->path);
    return TRUE;
}
