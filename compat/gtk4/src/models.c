/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Lists: selections, filters, sorting and everything else that sits on a GListModel.
 * Models that change what others have make their whole list again and then tell only
 * about the part that is different. */
#include "internal.h"
#include <string.h>

/* ---- GtkBitset: ranges in order, that don't touch ---- */

typedef struct {
    guint from, to; /* the last one is in it */
} Range;
struct _GtkBitset {
    int refs;
    GArray *ranges;
};
#define RANGE(b, i) g_array_index((b)->ranges, Range, i)

GtkBitset *gtk_bitset_new_empty(void) {
    GtkBitset *b = g_new(GtkBitset, 1);
    b->refs = 1;
    b->ranges = g_array_new(FALSE, FALSE, sizeof(Range));
    return b;
}
GtkBitset *gtk_bitset_ref(GtkBitset *b) {
    g_atomic_int_inc(&b->refs);
    return b;
}
void gtk_bitset_unref(GtkBitset *b) {
    if (g_atomic_int_dec_and_test(&b->refs)) {
        g_array_unref(b->ranges);
        g_free(b);
    }
}
GtkBitset *gtk_bitset_copy(const GtkBitset *b) {
    GtkBitset *n = gtk_bitset_new_empty();
    g_array_append_vals(n->ranges, b->ranges->data, b->ranges->len);
    return n;
}
GtkBitset *gtk_bitset_new_range(guint from, guint n) {
    GtkBitset *b = gtk_bitset_new_empty();
    gtk_bitset_add_range(b, from, n);
    return b;
}
gboolean gtk_bitset_is_empty(const GtkBitset *b) {
    return !b->ranges->len;
}
/* The first range that ends at or after a value */
static guint range_at(const GtkBitset *b, guint v) {
    guint low = 0, high = b->ranges->len;
    while (low < high) {
        guint mid = (low + high) / 2;
        if (RANGE(b, mid).to < v)
            low = mid + 1;
        else
            high = mid;
    }
    return low;
}
gboolean gtk_bitset_contains(const GtkBitset *b, guint v) {
    guint i = range_at(b, v);
    return i < b->ranges->len && RANGE(b, i).from <= v;
}
guint64 gtk_bitset_get_size_in_range(const GtkBitset *b, guint first, guint last) {
    guint64 n = 0;
    for (guint i = range_at(b, first); i < b->ranges->len && RANGE(b, i).from <= last; i++)
        n += (guint64) MIN(last, RANGE(b, i).to) - MAX(first, RANGE(b, i).from) + 1;
    return n;
}
guint64 gtk_bitset_get_size(const GtkBitset *b) {
    return gtk_bitset_get_size_in_range(b, 0, G_MAXUINT);
}
gboolean gtk_bitset_equals(const GtkBitset *a, const GtkBitset *b) {
    return a->ranges->len == b->ranges->len &&
           (!a->ranges->len || !memcmp(a->ranges->data, b->ranges->data, a->ranges->len * sizeof(Range)));
}
guint gtk_bitset_get_nth(const GtkBitset *b, guint n) {
    for (guint i = 0; i < b->ranges->len; i++) {
        guint more = RANGE(b, i).to - RANGE(b, i).from;
        if (n <= more)
            return RANGE(b, i).from + n;
        n -= more + 1;
    }
    return 0;
}
guint gtk_bitset_get_minimum(const GtkBitset *b) {
    return b->ranges->len ? RANGE(b, 0).from : G_MAXUINT;
}
guint gtk_bitset_get_maximum(const GtkBitset *b) {
    return b->ranges->len ? RANGE(b, b->ranges->len - 1).to : 0;
}
void gtk_bitset_remove_all(GtkBitset *b) {
    g_array_set_size(b->ranges, 0);
}
static gboolean combined(int how, gboolean a, gboolean b) {
    return how == '|' ? a || b : how == '&' ? a && b : how == '-' ? a && !b : a != b;
}
/* Goes over every place where one of them starts or stops. */
static void combine(GtkBitset *a, const GtkBitset *b, int how) {
    GArray *out = g_array_new(FALSE, FALSE, sizeof(Range));
    guint i = 0, j = 0;
    guint64 at = 0, end = (guint64) G_MAXUINT + 1;
    while (at < end) {
        while (i < a->ranges->len && RANGE(a, i).to < at)
            i++;
        while (j < b->ranges->len && RANGE(b, j).to < at)
            j++;
        gboolean any_a = i < a->ranges->len, any_b = j < b->ranges->len;
        gboolean in_a = any_a && RANGE(a, i).from <= at, in_b = any_b && RANGE(b, j).from <= at;
        guint64 next = end;
        if (any_a)
            next = MIN(next, in_a ? (guint64) RANGE(a, i).to + 1 : RANGE(a, i).from);
        if (any_b)
            next = MIN(next, in_b ? (guint64) RANGE(b, j).to + 1 : RANGE(b, j).from);
        if (combined(how, in_a, in_b)) {
            Range *last = out->len ? &g_array_index(out, Range, out->len - 1) : NULL;
            if (last && (guint64) last->to + 1 == at)
                last->to = next - 1;
            else
                g_array_append_val(out, ((Range) {at, next - 1}));
        }
        at = next;
    }
    g_array_unref(a->ranges);
    a->ranges = out;
}
void gtk_bitset_union(GtkBitset *a, const GtkBitset *b) {
    combine(a, b, '|');
}
void gtk_bitset_intersect(GtkBitset *a, const GtkBitset *b) {
    combine(a, b, '&');
}
void gtk_bitset_subtract(GtkBitset *a, const GtkBitset *b) {
    combine(a, b, '-');
}
void gtk_bitset_difference(GtkBitset *a, const GtkBitset *b) {
    combine(a, b, '^');
}
static void with_range(GtkBitset *b, guint from, guint to, int how) {
    GtkBitset one = {1, g_array_new(FALSE, FALSE, sizeof(Range))};
    g_array_append_val(one.ranges, ((Range) {from, to}));
    combine(b, &one, how);
    g_array_unref(one.ranges);
}
void gtk_bitset_add_range(GtkBitset *b, guint from, guint n) {
    if (n)
        with_range(b, from, from + n - 1, '|');
}
void gtk_bitset_remove_range(GtkBitset *b, guint from, guint n) {
    if (n)
        with_range(b, from, from + n - 1, '-');
}
void gtk_bitset_add_range_closed(GtkBitset *b, guint from, guint to) {
    with_range(b, from, to, '|');
}
void gtk_bitset_remove_range_closed(GtkBitset *b, guint from, guint to) {
    with_range(b, from, to, '-');
}
gboolean gtk_bitset_add(GtkBitset *b, guint v) {
    if (gtk_bitset_contains(b, v))
        return FALSE;
    with_range(b, v, v, '|');
    return TRUE;
}
gboolean gtk_bitset_remove(GtkBitset *b, guint v) {
    if (!gtk_bitset_contains(b, v))
        return FALSE;
    with_range(b, v, v, '-');
    return TRUE;
}
void gtk_bitset_add_rectangle(GtkBitset *b, guint from, guint w, guint h, guint stride) {
    for (guint y = 0; y < h; y++)
        gtk_bitset_add_range(b, from + y * stride, w);
}
void gtk_bitset_remove_rectangle(GtkBitset *b, guint from, guint w, guint h, guint stride) {
    for (guint y = 0; y < h; y++)
        gtk_bitset_remove_range(b, from + y * stride, w);
}
/* What is at `at` and after it goes up or down. */
static void move(GtkBitset *b, guint at, gint64 by) {
    GArray *out = g_array_new(FALSE, FALSE, sizeof(Range));
    for (guint i = 0; i < b->ranges->len; i++) {
        gint64 from = RANGE(b, i).from, to = RANGE(b, i).to;
        if (from < at && to >= at) {
            g_array_append_val(out, ((Range) {from, at - 1}));
            from = at;
        }
        if (from >= at) {
            from = MAX(from + by, 0);
            to = MIN(to + by, G_MAXUINT);
        }
        if (to < from)
            continue;
        Range *last = out->len ? &g_array_index(out, Range, out->len - 1) : NULL;
        if (last && (gint64) last->to + 1 >= from)
            last->to = to;
        else
            g_array_append_val(out, ((Range) {from, to}));
    }
    g_array_unref(b->ranges);
    b->ranges = out;
}
void gtk_bitset_shift_left(GtkBitset *b, guint n) {
    move(b, 0, -(gint64) n);
}
void gtk_bitset_shift_right(GtkBitset *b, guint n) {
    move(b, 0, n);
}
void gtk_bitset_splice(GtkBitset *b, guint at, guint gone, guint added) {
    gtk_bitset_remove_range(b, at, gone);
    move(b, at + gone, (gint64) added - gone);
}

typedef struct {
    const GtkBitset *set;
    guint range, value;
    gboolean valid;
} Iter;
G_STATIC_ASSERT(sizeof(Iter) <= sizeof(GtkBitsetIter));
#define IT(i) ((Iter *) (i))
static gboolean iter_out(Iter *i, guint *value) {
    if (value)
        *value = i->valid ? i->value : 0;
    return i->valid;
}
static gboolean iter_begin(GtkBitsetIter *iter, const GtkBitset *b, guint range, guint value, guint *out) {
    *IT(iter) = (Iter) {b, range, value, range < b->ranges->len};
    return iter_out(IT(iter), out);
}
gboolean gtk_bitset_iter_init_first(GtkBitsetIter *i, const GtkBitset *b, guint *value) {
    return iter_begin(i, b, 0, gtk_bitset_get_minimum(b), value);
}
gboolean gtk_bitset_iter_init_last(GtkBitsetIter *i, const GtkBitset *b, guint *value) {
    return iter_begin(i, b, b->ranges->len - 1, gtk_bitset_get_maximum(b), value);
}
gboolean gtk_bitset_iter_init_at(GtkBitsetIter *i, const GtkBitset *b, guint at, guint *value) {
    guint r = range_at(b, at);
    return iter_begin(i, b, r, r < b->ranges->len ? MAX(at, RANGE(b, r).from) : 0, value);
}
gboolean gtk_bitset_iter_next(GtkBitsetIter *iter, guint *value) {
    Iter *i = IT(iter);
    if (i->valid && i->value < RANGE(i->set, i->range).to)
        i->value++;
    else if (i->valid && ++i->range < i->set->ranges->len)
        i->value = RANGE(i->set, i->range).from;
    else
        i->valid = FALSE;
    return iter_out(i, value);
}
gboolean gtk_bitset_iter_previous(GtkBitsetIter *iter, guint *value) {
    Iter *i = IT(iter);
    if (i->valid && i->value > RANGE(i->set, i->range).from)
        i->value--;
    else if (i->valid && i->range > 0)
        i->value = RANGE(i->set, --i->range).to;
    else
        i->valid = FALSE;
    return iter_out(i, value);
}
guint gtk_bitset_iter_get_value(const GtkBitsetIter *i) {
    return IT(i)->valid ? IT(i)->value : 0;
}
gboolean gtk_bitset_iter_is_valid(const GtkBitsetIter *i) {
    return IT(i)->valid;
}
static gpointer iter_copy(gpointer p) {
    return g_memdup2(p, sizeof(GtkBitsetIter));
}
G_DEFINE_BOXED_TYPE(GtkBitsetIter, gtk_bitset_iter, iter_copy, g_free)

/* ---- What models have in common ---- */

static GPtrArray *new_items(void) {
    return g_ptr_array_new_with_free_func(g_object_unref);
}
static void watch(gpointer self, GListModel **watched, gpointer now, gpointer f) {
    if (*watched) {
        g_signal_handlers_disconnect_by_func(*watched, f, self);
        g_object_unref(*watched);
    }
    *watched = now ? g_object_ref(now) : NULL;
    if (now)
        g_signal_connect(now, "items-changed", G_CALLBACK(f), self);
}
/* For anything else that says "changed" */
static void follow(gpointer self, gpointer where, gpointer now, gpointer f) {
    GObject **watched = where;
    if (*watched) {
        g_signal_handlers_disconnect_by_func(*watched, f, self);
        g_object_unref(*watched);
    }
    *watched = now ? g_object_ref(now) : NULL;
    if (now)
        g_signal_connect(now, "changed", G_CALLBACK(f), self);
}
static void tell(gpointer self, guint *n_items, guint at, guint gone, guint added) {
    *n_items = *n_items - gone + added;
    g_object_ref(self);
    if (gone || added)
        g_list_model_items_changed(self, at, gone, added);
    if (gone != added)
        g_object_notify(self, "n-items");
    g_object_unref(self);
}
/* What of the source is new, although it can be the same object as before */
static GHashTable *fresh_ones(GListModel *m, guint at, guint added) {
    guint n = m ? g_list_model_get_n_items(m) : 0;
    if (!added || added >= n)
        return NULL;
    GHashTable *h = g_hash_table_new_full(NULL, NULL, g_object_unref, NULL);
    for (guint i = at; i < at + added; i++)
        g_hash_table_add(h, g_list_model_get_item(m, i));
    return h;
}
static void replace(gpointer self, GPtrArray **items, guint *n_items, GPtrArray *now, GHashTable *fresh) {
    GPtrArray *old = *items;
    guint n = old ? old->len : 0, head = 0, tail = 0;
#define SAME(a, b) (old->pdata[a] == now->pdata[b] && !(fresh && g_hash_table_contains(fresh, now->pdata[b])))
    while (head < n && head < now->len && SAME(head, head))
        head++;
    while (tail < n - head && tail < now->len - head && SAME(n - 1 - tail, now->len - 1 - tail))
        tail++;
#undef SAME
    *items = now;
    tell(self, n_items, head, n - head - tail, now->len - head - tail);
    g_clear_pointer(&old, g_ptr_array_unref);
    g_clear_pointer(&fresh, g_hash_table_unref);
}
static GType object_type(GListModel *m) {
    return G_TYPE_OBJECT;
}
static gpointer nth(GPtrArray *items, guint i) {
    return items && i < items->len ? g_object_ref(items->pdata[i]) : NULL;
}
/* Those that have all of their items */
#define KEEPS_ITEMS(name, NAME) \
    static guint name##_count(GListModel *m) { \
        return NAME##_P(m)->items ? NAME##_P(m)->items->len : 0; \
    } \
    static gpointer name##_item(GListModel *m, guint i) { \
        return nth(NAME##_P(m)->items, i); \
    } \
    void name##__g_list_model(GListModelInterface *c) { \
        c->get_item_type = object_type; \
        c->get_n_items = name##_count; \
        c->get_item = name##_item; \
    }
/* Those that show the items of another */
#define SHOWS_MODEL(name, NAME) \
    static guint name##_count(GListModel *m) { \
        return NAME##_P(m)->n_items; \
    } \
    static gpointer name##_item(GListModel *m, guint i) { \
        return NAME##_P(m)->watched ? g_list_model_get_item(NAME##_P(m)->watched, i) : NULL; \
    } \
    void name##__g_list_model(GListModelInterface *c) { \
        c->get_item_type = object_type; \
        c->get_n_items = name##_count; \
        c->get_item = name##_item; \
    }

/* ---- Sections ---- */

static void one_section(GtkSectionModel *m, guint at, guint *from, guint *to) {
    guint n = g_list_model_get_n_items(G_LIST_MODEL(m));
    *from = at < n ? 0 : n;
    *to = at < n ? n : G_MAXUINT;
}
void gtk_section_model__default_init(GtkSectionModelInterface *c) {
    c->get_section = one_section;
}
void gtk_section_model_sections_changed(GtkSectionModel *m, guint at, guint n) {
    g_signal_emit_by_name(m, "sections-changed", at, n);
}
static void section_of(GListModel *m, guint at, guint *from, guint *to) {
    if (GTK_IS_SECTION_MODEL(m)) {
        gtk_section_model_get_section(GTK_SECTION_MODEL(m), at, from, to);
        return;
    }
    guint n = m ? g_list_model_get_n_items(m) : 0;
    *from = at < n ? 0 : n;
    *to = at < n ? n : G_MAXUINT;
}
#define SAME_SECTIONS(name, NAME) \
    static void name##_section(GtkSectionModel *m, guint at, guint *from, guint *to) { \
        section_of(NAME##_P(m)->watched, at, from, to); \
    } \
    void name##__section_model(GtkSectionModelInterface *c) { \
        c->get_section = name##_section; \
    }

/* ---- GtkSelectionModel ---- */

static gboolean default_is_selected(GtkSelectionModel *m, guint at) {
    GtkBitset *b = gtk_selection_model_get_selection_in_range(m, at, 1);
    gboolean is = gtk_bitset_contains(b, at);
    gtk_bitset_unref(b);
    return is;
}
static GtkBitset *default_in_range(GtkSelectionModel *m, guint at, guint n) {
    GtkBitset *b = gtk_bitset_new_empty();
    for (guint i = at; i < at + n; i++)
        if (gtk_selection_model_is_selected(m, i))
            gtk_bitset_add(b, i);
    return b;
}
static gboolean set_range(GtkSelectionModel *m, guint at, guint n, gboolean on, gboolean rest) {
    GtkBitset *what = on ? gtk_bitset_new_range(at, n) : gtk_bitset_new_empty();
    GtkBitset *mask = rest ? gtk_bitset_new_range(0, g_list_model_get_n_items(G_LIST_MODEL(m))) : gtk_bitset_new_range(at, n);
    gboolean ok = gtk_selection_model_set_selection(m, what, mask);
    gtk_bitset_unref(what);
    gtk_bitset_unref(mask);
    return ok;
}
static gboolean default_select_item(GtkSelectionModel *m, guint at, gboolean rest) {
    return set_range(m, at, 1, TRUE, rest);
}
static gboolean default_unselect_item(GtkSelectionModel *m, guint at) {
    return set_range(m, at, 1, FALSE, FALSE);
}
static gboolean default_select_range(GtkSelectionModel *m, guint at, guint n, gboolean rest) {
    return set_range(m, at, n, TRUE, rest);
}
static gboolean default_unselect_range(GtkSelectionModel *m, guint at, guint n) {
    return set_range(m, at, n, FALSE, FALSE);
}
static gboolean default_select_all(GtkSelectionModel *m) {
    return gtk_selection_model_select_range(m, 0, g_list_model_get_n_items(G_LIST_MODEL(m)), FALSE);
}
static gboolean default_unselect_all(GtkSelectionModel *m) {
    return gtk_selection_model_unselect_range(m, 0, g_list_model_get_n_items(G_LIST_MODEL(m)));
}
static gboolean default_set(GtkSelectionModel *m, GtkBitset *what, GtkBitset *mask) {
    return FALSE;
}
void gtk_selection_model__default_init(GtkSelectionModelInterface *c) {
    c->is_selected = default_is_selected;
    c->get_selection_in_range = default_in_range;
    c->select_item = default_select_item;
    c->unselect_item = default_unselect_item;
    c->select_range = default_select_range;
    c->unselect_range = default_unselect_range;
    c->select_all = default_select_all;
    c->unselect_all = default_unselect_all;
    c->set_selection = default_set;
}
GtkBitset *gtk_selection_model_get_selection(GtkSelectionModel *m) {
    return gtk_selection_model_get_selection_in_range(m, 0, g_list_model_get_n_items(G_LIST_MODEL(m)));
}
void gtk_selection_model_selection_changed(GtkSelectionModel *m, guint at, guint n) {
    if (n)
        g_signal_emit_by_name(m, "selection-changed", at, n);
}

/* ---- GtkSingleSelection ---- */

#define S1(s) GTK_SINGLE_SELECTION_P(s)
SHOWS_MODEL(gtk_single_selection, GTK_SINGLE_SELECTION)
SAME_SECTIONS(gtk_single_selection, GTK_SINGLE_SELECTION)

static void keep_selected(GtkSingleSelection *s, guint at) {
    gpointer item = at != GTK_INVALID_LIST_POSITION && S1(s)->watched ? g_list_model_get_item(S1(s)->watched, at) : NULL;
    guint old = S1(s)->selected;
    gboolean other = item != (gpointer) S1(s)->selected_item;
    S1(s)->selected = item ? at : GTK_INVALID_LIST_POSITION;
    if (other) {
        g_clear_object(&S1(s)->selected_item);
        S1(s)->selected_item = item;
    } else {
        g_clear_object(&item);
    }
    if (old != S1(s)->selected)
        g_object_notify(G_OBJECT(s), "selected");
    if (other)
        g_object_notify(G_OBJECT(s), "selected-item");
}
static void select_one(GtkSingleSelection *s, guint at) {
    guint old = S1(s)->selected;
    if (at >= S1(s)->n_items)
        at = GTK_INVALID_LIST_POSITION;
    if (at == GTK_INVALID_LIST_POSITION && S1(s)->autoselect && S1(s)->n_items)
        at = 0;
    if (old == at)
        return;
    g_object_freeze_notify(G_OBJECT(s));
    keep_selected(s, at);
    guint first = MIN(old, at), last = MAX(old == GTK_INVALID_LIST_POSITION ? at : old, at == GTK_INVALID_LIST_POSITION ? old : at);
    if (first < S1(s)->n_items)
        gtk_selection_model_selection_changed(GTK_SELECTION_MODEL(s), first, MIN(last, S1(s)->n_items - 1) - first + 1);
    g_object_thaw_notify(G_OBJECT(s));
}
static void single_items(GListModel *m, guint at, guint gone, guint added, GtkSingleSelection *s) {
    guint sel = S1(s)->selected, n = S1(s)->n_items - gone + added, now = sel;
    g_object_freeze_notify(G_OBJECT(s));
    if (sel == GTK_INVALID_LIST_POSITION) {
        now = S1(s)->autoselect && n ? 0 : sel;
    } else if (sel >= at + gone) {
        now = sel - gone + added;
    } else if (sel >= at) {
        now = GTK_INVALID_LIST_POSITION;
        for (guint i = at; i < at + added && now == GTK_INVALID_LIST_POSITION; i++) {
            gpointer item = g_list_model_get_item(m, i);
            if (item == (gpointer) S1(s)->selected_item)
                now = i;
            g_clear_object(&item);
        }
        if (now == GTK_INVALID_LIST_POSITION && S1(s)->autoselect && n)
            now = MIN(at + (sel - at), n - 1);
    }
    if (now != sel || (now != GTK_INVALID_LIST_POSITION && now >= at && now < at + added))
        keep_selected(s, now);
    tell(s, &S1(s)->n_items, at, gone, added);
    if (now != GTK_INVALID_LIST_POSITION && now != sel && (now < at || now >= at + added) && !(sel >= at + gone))
        gtk_selection_model_selection_changed(GTK_SELECTION_MODEL(s), now, 1);
    g_object_thaw_notify(G_OBJECT(s));
}
static gboolean single_is(GtkSelectionModel *m, guint at) {
    return S1(m)->selected == at;
}
static GtkBitset *single_in_range(GtkSelectionModel *m, guint at, guint n) {
    guint s = S1(m)->selected;
    return s != GTK_INVALID_LIST_POSITION && s >= at && s - at < n ? gtk_bitset_new_range(s, 1) : gtk_bitset_new_empty();
}
static gboolean single_select(GtkSelectionModel *m, guint at, gboolean rest) {
    if (at < S1(m)->n_items)
        select_one(GTK_SINGLE_SELECTION(m), at);
    return at < S1(m)->n_items;
}
static gboolean single_unselect(GtkSelectionModel *m, guint at) {
    if (!S1(m)->can_unselect || S1(m)->autoselect)
        return FALSE;
    if (S1(m)->selected == at)
        select_one(GTK_SINGLE_SELECTION(m), GTK_INVALID_LIST_POSITION);
    return TRUE;
}
static gboolean no(void) {
    return FALSE;
}
void gtk_single_selection__selection_model(GtkSelectionModelInterface *c) {
    c->is_selected = single_is;
    c->get_selection_in_range = single_in_range;
    c->select_item = single_select;
    c->unselect_item = single_unselect;
    c->select_range = (gpointer) no;
    c->unselect_range = (gpointer) no;
    c->select_all = (gpointer) no;
    c->unselect_all = (gpointer) no;
}
void gtk_single_selection_set_selected(GtkSingleSelection *s, guint at) {
    select_one(s, at);
}
void gtk_single_selection__changed(GtkSingleSelection *s, int prop) {
    if (prop == P_GTK_SINGLE_SELECTION_MODEL) {
        guint old = S1(s)->n_items;
        watch(s, &S1(s)->watched, S1(s)->model, single_items);
        single_items(S1(s)->model, 0, old, S1(s)->model ? g_list_model_get_n_items(S1(s)->model) : 0, s);
    } else if (prop == P_GTK_SINGLE_SELECTION_AUTOSELECT && S1(s)->autoselect &&
               S1(s)->selected == GTK_INVALID_LIST_POSITION) {
        select_one(s, 0);
    }
}
void gtk_single_selection__init(GtkSingleSelection *s) {
    S1(s)->selected = GTK_INVALID_LIST_POSITION;
    S1(s)->autoselect = TRUE;
    S1(s)->item_type = G_TYPE_OBJECT;
}
void gtk_single_selection__finalize(GtkSingleSelection *s) {
    watch(s, &S1(s)->watched, NULL, single_items);
}

/* ---- GtkNoSelection ---- */

#define S0(s) GTK_NO_SELECTION_P(s)
SHOWS_MODEL(gtk_no_selection, GTK_NO_SELECTION)
SAME_SECTIONS(gtk_no_selection, GTK_NO_SELECTION)

static void none_items(GListModel *m, guint at, guint gone, guint added, GtkNoSelection *s) {
    tell(s, &S0(s)->n_items, at, gone, added);
}
static GtkBitset *none_in_range(GtkSelectionModel *m, guint at, guint n) {
    return gtk_bitset_new_empty();
}
void gtk_no_selection__selection_model(GtkSelectionModelInterface *c) {
    c->is_selected = (gpointer) no;
    c->get_selection_in_range = none_in_range;
}
void gtk_no_selection__changed(GtkNoSelection *s, int prop) {
    if (prop != P_GTK_NO_SELECTION_MODEL)
        return;
    guint old = S0(s)->n_items;
    watch(s, &S0(s)->watched, S0(s)->model, none_items);
    none_items(NULL, 0, old, S0(s)->model ? g_list_model_get_n_items(S0(s)->model) : 0, s);
}
void gtk_no_selection__init(GtkNoSelection *s) {
    S0(s)->item_type = G_TYPE_OBJECT;
}
void gtk_no_selection__finalize(GtkNoSelection *s) {
    watch(s, &S0(s)->watched, NULL, none_items);
}

/* ---- GtkMultiSelection ---- */

#define SM(s) GTK_MULTI_SELECTION_P(s)
SHOWS_MODEL(gtk_multi_selection, GTK_MULTI_SELECTION)
SAME_SECTIONS(gtk_multi_selection, GTK_MULTI_SELECTION)

static void multi_items(GListModel *m, guint at, guint gone, guint added, GtkMultiSelection *s) {
    gtk_bitset_splice(SM(s)->chosen, at, gone, added);
    tell(s, &SM(s)->n_items, at, gone, added);
}
static gboolean multi_is(GtkSelectionModel *m, guint at) {
    return gtk_bitset_contains(SM(m)->chosen, at);
}
static GtkBitset *multi_in_range(GtkSelectionModel *m, guint at, guint n) {
    GtkBitset *b = gtk_bitset_new_range(at, n);
    gtk_bitset_intersect(b, SM(m)->chosen);
    return b;
}
static gboolean multi_set(GtkSelectionModel *m, GtkBitset *what, GtkBitset *mask) {
    GtkBitset *now = gtk_bitset_copy(SM(m)->chosen), *new = gtk_bitset_copy(what), *all = gtk_bitset_new_range(0, SM(m)->n_items);
    gtk_bitset_subtract(now, mask);
    gtk_bitset_intersect(new, mask);
    gtk_bitset_intersect(new, all);
    gtk_bitset_union(now, new);
    GtkBitset *other = gtk_bitset_copy(now);
    gtk_bitset_difference(other, SM(m)->chosen);
    gtk_bitset_unref(SM(m)->chosen);
    SM(m)->chosen = now;
    if (!gtk_bitset_is_empty(other)) {
        guint a = gtk_bitset_get_minimum(other), b = gtk_bitset_get_maximum(other);
        gtk_selection_model_selection_changed(m, a, b - a + 1);
    }
    gtk_bitset_unref(other);
    gtk_bitset_unref(all);
    gtk_bitset_unref(new);
    return TRUE;
}
void gtk_multi_selection__selection_model(GtkSelectionModelInterface *c) {
    c->is_selected = multi_is;
    c->get_selection_in_range = multi_in_range;
    c->set_selection = multi_set;
}
void gtk_multi_selection__changed(GtkMultiSelection *s, int prop) {
    if (prop != P_GTK_MULTI_SELECTION_MODEL)
        return;
    guint old = SM(s)->n_items;
    watch(s, &SM(s)->watched, SM(s)->model, multi_items);
    multi_items(NULL, 0, old, SM(s)->model ? g_list_model_get_n_items(SM(s)->model) : 0, s);
}
void gtk_multi_selection__init(GtkMultiSelection *s) {
    SM(s)->chosen = gtk_bitset_new_empty();
    SM(s)->item_type = G_TYPE_OBJECT;
}
void gtk_multi_selection__finalize(GtkMultiSelection *s) {
    watch(s, &SM(s)->watched, NULL, multi_items);
    gtk_bitset_unref(SM(s)->chosen);
}

/* ---- GtkFilterListModel ---- */

#define F(m) GTK_FILTER_LIST_MODEL_P(m)
KEEPS_ITEMS(gtk_filter_list_model, GTK_FILTER_LIST_MODEL)

static void filter_items(GListModel *source, guint at, guint gone, guint added, GtkFilterListModel *m) {
    guint n = F(m)->watched ? g_list_model_get_n_items(F(m)->watched) : 0;
    GPtrArray *now = new_items();
    GArray *from = g_array_new(FALSE, FALSE, sizeof(guint));
    for (guint i = 0; i < n; i++) {
        gpointer item = g_list_model_get_item(F(m)->watched, i);
        if (!F(m)->with || gtk_filter_match(F(m)->with, item)) {
            g_ptr_array_add(now, item);
            g_array_append_val(from, i);
        } else {
            g_object_unref(item);
        }
    }
    g_clear_pointer(&F(m)->from, g_array_unref);
    F(m)->from = from;
    replace(m, &F(m)->items, &F(m)->n_items, now, fresh_ones(source, at, added));
}
static void filter_other(GtkFilter *f, GtkFilterChange change, GtkFilterListModel *m) {
    filter_items(NULL, 0, 0, 0, m);
}
static void filter_section(GtkSectionModel *m, guint at, guint *from, guint *to) {
    GArray *a = F(m)->from;
    if (!a || at >= a->len) {
        one_section(m, at, from, to);
        return;
    }
    guint s, e;
    section_of(F(m)->watched, g_array_index(a, guint, at), &s, &e);
    for (*from = at; *from > 0 && g_array_index(a, guint, *from - 1) >= s; --*from) {}
    for (*to = at + 1; *to < a->len && g_array_index(a, guint, *to) < e; ++*to) {}
}
void gtk_filter_list_model__section_model(GtkSectionModelInterface *c) {
    c->get_section = filter_section;
}
void gtk_filter_list_model__changed(GtkFilterListModel *m, int prop) {
    if (prop == P_GTK_FILTER_LIST_MODEL_MODEL)
        watch(m, &F(m)->watched, F(m)->model, filter_items);
    else if (prop == P_GTK_FILTER_LIST_MODEL_FILTER)
        follow(m, &F(m)->with, F(m)->filter, filter_other);
    else
        return;
    filter_items(NULL, 0, 0, 0, m);
}
void gtk_filter_list_model__init(GtkFilterListModel *m) {
    F(m)->item_type = G_TYPE_OBJECT;
}
void gtk_filter_list_model__finalize(GtkFilterListModel *m) {
    watch(m, &F(m)->watched, NULL, filter_items);
    follow(m, &F(m)->with, NULL, filter_other);
    g_clear_pointer(&F(m)->items, g_ptr_array_unref);
    g_clear_pointer(&F(m)->from, g_array_unref);
}

/* ---- GtkSortListModel ---- */

#define O(m) GTK_SORT_LIST_MODEL_P(m)
KEEPS_ITEMS(gtk_sort_list_model, GTK_SORT_LIST_MODEL)

typedef struct {
    gpointer item;
    guint at;
} Sorted;
static int in_order(gconstpointer a, gconstpointer b, gpointer m) {
    const Sorted *x = a, *y = b;
    int d = 0;
    if (O(m)->with_section)
        d = gtk_sorter_compare(O(m)->with_section, x->item, y->item);
    if (!d && O(m)->with)
        d = gtk_sorter_compare(O(m)->with, x->item, y->item);
    return d ? d : x->at < y->at ? -1 : 1;
}
static void sort_items(GListModel *source, guint at, guint gone, guint added, GtkSortListModel *m) {
    guint n = O(m)->watched ? g_list_model_get_n_items(O(m)->watched) : 0;
    Sorted *all = g_new(Sorted, n + 1);
    for (guint i = 0; i < n; i++)
        all[i] = (Sorted) {g_list_model_get_item(O(m)->watched, i), i};
    if (O(m)->with || O(m)->with_section)
        g_qsort_with_data(all, n, sizeof *all, in_order, m);
    GPtrArray *now = new_items();
    for (guint i = 0; i < n; i++)
        g_ptr_array_add(now, all[i].item);
    g_free(all);
    replace(m, &O(m)->items, &O(m)->n_items, now, fresh_ones(source, at, added));
}
static void sort_other(GtkSorter *s, GtkSorterChange change, GtkSortListModel *m) {
    sort_items(NULL, 0, 0, 0, m);
}
static void sort_section(GtkSectionModel *m, guint at, guint *from, guint *to) {
    GPtrArray *a = O(m)->items;
    if (!O(m)->with_section || !a || at >= a->len) {
        one_section(m, at, from, to);
        return;
    }
#define LIKE(i) (gtk_sorter_compare(O(m)->with_section, a->pdata[i], a->pdata[at]) == GTK_ORDERING_EQUAL)
    for (*from = at; *from > 0 && LIKE(*from - 1); --*from) {}
    for (*to = at + 1; *to < a->len && LIKE(*to); ++*to) {}
#undef LIKE
}
void gtk_sort_list_model__section_model(GtkSectionModelInterface *c) {
    c->get_section = sort_section;
}
void gtk_sort_list_model__changed(GtkSortListModel *m, int prop) {
    if (prop == P_GTK_SORT_LIST_MODEL_MODEL)
        watch(m, &O(m)->watched, O(m)->model, sort_items);
    else if (prop == P_GTK_SORT_LIST_MODEL_SORTER)
        follow(m, &O(m)->with, O(m)->sorter, sort_other);
    else if (prop == P_GTK_SORT_LIST_MODEL_SECTION_SORTER)
        follow(m, &O(m)->with_section, O(m)->section_sorter, sort_other);
    else
        return;
    sort_items(NULL, 0, 0, 0, m);
    if (prop == P_GTK_SORT_LIST_MODEL_SECTION_SORTER && O(m)->n_items)
        gtk_section_model_sections_changed(GTK_SECTION_MODEL(m), 0, O(m)->n_items);
}
void gtk_sort_list_model__init(GtkSortListModel *m) {
    O(m)->item_type = G_TYPE_OBJECT;
}
void gtk_sort_list_model__finalize(GtkSortListModel *m) {
    watch(m, &O(m)->watched, NULL, sort_items);
    follow(m, &O(m)->with, NULL, sort_other);
    follow(m, &O(m)->with_section, NULL, sort_other);
    g_clear_pointer(&O(m)->items, g_ptr_array_unref);
}

/* ---- GtkSliceListModel ---- */

#define C(m) GTK_SLICE_LIST_MODEL_P(m)
KEEPS_ITEMS(gtk_slice_list_model, GTK_SLICE_LIST_MODEL)
SAME_SECTIONS(gtk_slice_list_model, GTK_SLICE_LIST_MODEL)

static void slice_items(GListModel *source, guint at, guint gone, guint added, GtkSliceListModel *m) {
    guint n = C(m)->watched ? g_list_model_get_n_items(C(m)->watched) : 0;
    GPtrArray *now = new_items();
    for (guint i = 0; i < C(m)->size && C(m)->offset + i < n; i++)
        g_ptr_array_add(now, g_list_model_get_item(C(m)->watched, C(m)->offset + i));
    replace(m, &C(m)->items, &C(m)->n_items, now, fresh_ones(source, at, added));
}
void gtk_slice_list_model__changed(GtkSliceListModel *m, int prop) {
    if (prop == P_GTK_SLICE_LIST_MODEL_MODEL)
        watch(m, &C(m)->watched, C(m)->model, slice_items);
    else if (prop != P_GTK_SLICE_LIST_MODEL_OFFSET && prop != P_GTK_SLICE_LIST_MODEL_SIZE)
        return;
    slice_items(NULL, 0, 0, 0, m);
}
void gtk_slice_list_model__init(GtkSliceListModel *m) {
    C(m)->size = 10;
    C(m)->item_type = G_TYPE_OBJECT;
}
void gtk_slice_list_model__finalize(GtkSliceListModel *m) {
    watch(m, &C(m)->watched, NULL, slice_items);
    g_clear_pointer(&C(m)->items, g_ptr_array_unref);
}

/* ---- GtkMapListModel ---- */

/* The map is asked only when somebody wants the item, and then it stays. */
#define MM(m) GTK_MAP_LIST_MODEL_P(m)
SAME_SECTIONS(gtk_map_list_model, GTK_MAP_LIST_MODEL)

static void free_maybe(gpointer o) {
    g_clear_object(&o);
}
static guint map_count(GListModel *m) {
    return MM(m)->n_items;
}
static gpointer map_item(GListModel *m, guint i) {
    if (i >= MM(m)->n_items)
        return NULL;
    if (!MM(m)->map)
        return g_list_model_get_item(MM(m)->watched, i);
    gpointer *slot = &MM(m)->items->pdata[i];
    if (!*slot)
        *slot = MM(m)->map(g_list_model_get_item(MM(m)->watched, i), MM(m)->data);
    return *slot ? g_object_ref(*slot) : NULL;
}
void gtk_map_list_model__g_list_model(GListModelInterface *c) {
    c->get_item_type = object_type;
    c->get_n_items = map_count;
    c->get_item = map_item;
}
static void map_items(GListModel *source, guint at, guint gone, guint added, GtkMapListModel *m) {
    if (gone)
        g_ptr_array_remove_range(MM(m)->items, at, gone);
    for (guint i = 0; i < added; i++)
        g_ptr_array_insert(MM(m)->items, at, NULL);
    tell(m, &MM(m)->n_items, at, gone, added);
}
static void map_again(GtkMapListModel *m) {
    map_items(NULL, 0, MM(m)->n_items, MM(m)->watched ? g_list_model_get_n_items(MM(m)->watched) : 0, m);
}
void gtk_map_list_model_set_map_func(GtkMapListModel *m, GtkMapListModelMapFunc f, gpointer data, GDestroyNotify free) {
    if (MM(m)->free)
        MM(m)->free(MM(m)->data);
    MM(m)->map = f;
    MM(m)->data = data;
    MM(m)->free = free;
    MM(m)->has_map = f != NULL;
    map_again(m);
    g_object_notify(G_OBJECT(m), "has-map");
}
void gtk_map_list_model_set_model(GtkMapListModel *m, GListModel *model) {
    gtk_map_list_model__put_model(m, model);
}
void gtk_map_list_model__changed(GtkMapListModel *m, int prop) {
    if (prop != P_GTK_MAP_LIST_MODEL_MODEL)
        return;
    watch(m, &MM(m)->watched, MM(m)->model, map_items);
    map_again(m);
}
void gtk_map_list_model__init(GtkMapListModel *m) {
    MM(m)->items = g_ptr_array_new_with_free_func(free_maybe);
    MM(m)->item_type = G_TYPE_OBJECT;
}
void gtk_map_list_model__finalize(GtkMapListModel *m) {
    watch(m, &MM(m)->watched, NULL, map_items);
    if (MM(m)->free)
        MM(m)->free(MM(m)->data);
    g_ptr_array_unref(MM(m)->items);
}
GtkMapListModel *gtk_map_list_model_new(GListModel *model, GtkMapListModelMapFunc f, gpointer data, GDestroyNotify free) {
    GtkMapListModel *m = g_object_new(GTK_TYPE_MAP_LIST_MODEL, NULL);
    gtk_map_list_model_set_map_func(m, f, data, free);
    if (model) {
        gtk_map_list_model_set_model(m, model);
        g_object_unref(model);
    }
    return m;
}

/* ---- GtkFlattenListModel ---- */

#define FM(m) GTK_FLATTEN_LIST_MODEL_P(m)
KEEPS_ITEMS(gtk_flatten_list_model, GTK_FLATTEN_LIST_MODEL)

static void part_items(GListModel *part, guint at, guint gone, guint added, GtkFlattenListModel *m) {
    GPtrArray *now = new_items();
    for (guint i = 0; i < FM(m)->parts->len; i++) {
        GListModel *p = FM(m)->parts->pdata[i];
        for (guint k = 0, n = g_list_model_get_n_items(p); k < n; k++)
            g_ptr_array_add(now, g_list_model_get_item(p, k));
    }
    replace(m, &FM(m)->items, &FM(m)->n_items, now, fresh_ones(part, at, added));
}
static void flatten_items(GListModel *source, guint at, guint gone, guint added, GtkFlattenListModel *m) {
    for (guint i = 0; i < FM(m)->parts->len; i++)
        g_signal_handlers_disconnect_by_func(FM(m)->parts->pdata[i], part_items, m);
    g_ptr_array_set_size(FM(m)->parts, 0);
    for (guint i = 0, n = FM(m)->watched ? g_list_model_get_n_items(FM(m)->watched) : 0; i < n; i++) {
        GListModel *p = g_list_model_get_item(FM(m)->watched, i);
        g_ptr_array_add(FM(m)->parts, p);
        g_signal_connect(p, "items-changed", G_CALLBACK(part_items), m);
    }
    part_items(NULL, 0, 0, 0, m);
}
GListModel *gtk_flatten_list_model_get_model_for_item(GtkFlattenListModel *m, guint at) {
    for (guint i = 0; i < FM(m)->parts->len; i++) {
        guint n = g_list_model_get_n_items(FM(m)->parts->pdata[i]);
        if (at < n)
            return FM(m)->parts->pdata[i];
        at -= n;
    }
    return NULL;
}
static void flatten_section(GtkSectionModel *m, guint at, guint *from, guint *to) {
    guint start = 0;
    for (guint i = 0; i < FM(m)->parts->len; i++) {
        guint n = g_list_model_get_n_items(FM(m)->parts->pdata[i]);
        if (at < start + n) {
            *from = start;
            *to = start + n;
            return;
        }
        start += n;
    }
    *from = start;
    *to = G_MAXUINT;
}
void gtk_flatten_list_model__section_model(GtkSectionModelInterface *c) {
    c->get_section = flatten_section;
}
void gtk_flatten_list_model__changed(GtkFlattenListModel *m, int prop) {
    if (prop != P_GTK_FLATTEN_LIST_MODEL_MODEL)
        return;
    watch(m, &FM(m)->watched, FM(m)->model, flatten_items);
    flatten_items(NULL, 0, 0, 0, m);
}
void gtk_flatten_list_model__init(GtkFlattenListModel *m) {
    FM(m)->parts = new_items();
    FM(m)->item_type = G_TYPE_OBJECT;
}
void gtk_flatten_list_model__finalize(GtkFlattenListModel *m) {
    watch(m, &FM(m)->watched, NULL, flatten_items);
    for (guint i = 0; i < FM(m)->parts->len; i++)
        g_signal_handlers_disconnect_by_func(FM(m)->parts->pdata[i], part_items, m);
    g_ptr_array_unref(FM(m)->parts);
    g_clear_pointer(&FM(m)->items, g_ptr_array_unref);
}

/* ---- GtkSelectionFilterModel ---- */

#define SF(m) GTK_SELECTION_FILTER_MODEL_P(m)
KEEPS_ITEMS(gtk_selection_filter_model, GTK_SELECTION_FILTER_MODEL)

static void chosen_items(GListModel *source, guint at, guint gone, guint added, GtkSelectionFilterModel *m) {
    GPtrArray *now = new_items();
    for (guint i = 0, n = SF(m)->watched ? g_list_model_get_n_items(SF(m)->watched) : 0; i < n; i++)
        if (gtk_selection_model_is_selected(GTK_SELECTION_MODEL(SF(m)->watched), i))
            g_ptr_array_add(now, g_list_model_get_item(SF(m)->watched, i));
    replace(m, &SF(m)->items, &SF(m)->n_items, now, fresh_ones(source, at, added));
}
static void chosen_other(GtkSelectionModel *s, guint at, guint n, GtkSelectionFilterModel *m) {
    chosen_items(NULL, 0, 0, 0, m);
}
void gtk_selection_filter_model__changed(GtkSelectionFilterModel *m, int prop) {
    if (prop != P_GTK_SELECTION_FILTER_MODEL_MODEL)
        return;
    if (SF(m)->watched)
        g_signal_handlers_disconnect_by_func(SF(m)->watched, chosen_other, m);
    watch(m, &SF(m)->watched, SF(m)->model, chosen_items);
    if (SF(m)->watched)
        g_signal_connect(SF(m)->watched, "selection-changed", G_CALLBACK(chosen_other), m);
    chosen_items(NULL, 0, 0, 0, m);
}
void gtk_selection_filter_model__init(GtkSelectionFilterModel *m) {
    SF(m)->item_type = G_TYPE_OBJECT;
}
void gtk_selection_filter_model__finalize(GtkSelectionFilterModel *m) {
    if (SF(m)->watched)
        g_signal_handlers_disconnect_by_func(SF(m)->watched, chosen_other, m);
    watch(m, &SF(m)->watched, NULL, chosen_items);
    g_clear_pointer(&SF(m)->items, g_ptr_array_unref);
}

/* ---- GtkTreeListModel ---- */

#define TM(m) GTK_TREE_LIST_MODEL_P(m)
#define TR(r) GTK_TREE_LIST_ROW_P(r)

static guint tree_count(GListModel *m) {
    return TM(m)->items ? TM(m)->items->len : 0;
}
static gpointer tree_item(GListModel *m, guint i) {
    GtkTreeListRow *r = nth(TM(m)->items, i);
    if (!r || !TM(m)->passthrough)
        return r;
    gpointer item = TR(r)->item ? g_object_ref(TR(r)->item) : NULL;
    g_object_unref(r);
    return item;
}
void gtk_tree_list_model__g_list_model(GListModelInterface *c) {
    c->get_item_type = object_type;
    c->get_n_items = tree_count;
    c->get_item = tree_item;
}
static void add_rows(GPtrArray *to, GPtrArray *rows) {
    for (guint i = 0; rows && i < rows->len; i++) {
        g_ptr_array_add(to, g_object_ref(rows->pdata[i]));
        if (TR(rows->pdata[i])->expanded)
            add_rows(to, TR(rows->pdata[i])->rows);
    }
}
static void tree_refresh(GtkTreeListModel *m) {
    GPtrArray *now = new_items();
    add_rows(now, TM(m)->rows);
    replace(m, &TM(m)->items, &TM(m)->n_items, now, NULL);
}
static GListModel *kids_of(GtkTreeListRow *r) {
    if (!TR(r)->asked && TR(r)->tree) {
        TR(r)->asked = TRUE;
        TR(r)->kids = TM(TR(r)->tree)->make ? TM(TR(r)->tree)->make(TR(r)->item, TM(TR(r)->tree)->data) : NULL;
    }
    return TR(r)->kids;
}
static void kid_items(GListModel *kids, guint at, guint gone, guint added, GtkTreeListRow *r);
static void row_expand(GtkTreeListRow *r, gboolean on);
static GPtrArray *make_rows(GtkTreeListModel *m, GtkTreeListRow *up, GListModel *from, GPtrArray *rows, guint at, guint gone,
                            guint added) {
    if (gone) {
        for (guint i = at; i < at + gone; i++) {
            row_expand(rows->pdata[i], FALSE);
            TR(rows->pdata[i])->tree = NULL;
            TR(rows->pdata[i])->up = NULL;
        }
        g_ptr_array_remove_range(rows, at, gone);
    }
    for (guint i = at; i < at + added; i++) {
        GtkTreeListRow *r = g_object_new(GTK_TYPE_TREE_LIST_ROW, NULL);
        TR(r)->tree = m;
        TR(r)->up = up;
        TR(r)->depth = up ? TR(up)->depth + 1 : 0;
        TR(r)->item = g_list_model_get_item(from, i);
        g_ptr_array_insert(rows, i, r);
        if (TM(m)->autoexpand)
            row_expand(r, TRUE);
    }
    return rows;
}
static void row_expand(GtkTreeListRow *r, gboolean on) {
    if (TR(r)->expanded == on || (on && !kids_of(r)))
        return;
    TR(r)->expanded = on;
    if (on) {
        TR(r)->rows = new_items();
        TR(r)->children = g_object_ref(TR(r)->kids);
        g_signal_connect(TR(r)->kids, "items-changed", G_CALLBACK(kid_items), r);
        make_rows(TR(r)->tree, r, TR(r)->kids, TR(r)->rows, 0, 0, g_list_model_get_n_items(TR(r)->kids));
    } else {
        g_signal_handlers_disconnect_by_func(TR(r)->kids, kid_items, r);
        make_rows(TR(r)->tree, r, NULL, TR(r)->rows, 0, TR(r)->rows->len, 0);
        g_clear_pointer(&TR(r)->rows, g_ptr_array_unref);
        g_clear_object(&TR(r)->children);
    }
    g_object_notify(G_OBJECT(r), "expanded");
    g_object_notify(G_OBJECT(r), "children");
}
static void kid_items(GListModel *kids, guint at, guint gone, guint added, GtkTreeListRow *r) {
    make_rows(TR(r)->tree, r, kids, TR(r)->rows, at, gone, added);
    tree_refresh(TR(r)->tree);
}
static void root_items(GListModel *root, guint at, guint gone, guint added, GtkTreeListModel *m) {
    make_rows(m, NULL, root, TM(m)->rows, at, gone, added);
    tree_refresh(m);
}
gboolean gtk_tree_list_row_is_expandable(GtkTreeListRow *r) {
    return kids_of(r) != NULL;
}
void gtk_tree_list_row_set_expanded(GtkTreeListRow *r, gboolean on) {
    if (TR(r)->expanded == on || !TR(r)->tree)
        return;
    row_expand(r, on);
    tree_refresh(TR(r)->tree);
}
GtkTreeListRow *gtk_tree_list_row_get_parent(GtkTreeListRow *r) {
    return TR(r)->up ? g_object_ref(TR(r)->up) : NULL;
}
GtkTreeListRow *gtk_tree_list_row_get_child_row(GtkTreeListRow *r, guint i) {
    return nth(TR(r)->rows, i);
}
guint gtk_tree_list_row_get_position(GtkTreeListRow *r) {
    guint i;
    return TR(r)->tree && TM(TR(r)->tree)->items && g_ptr_array_find(TM(TR(r)->tree)->items, r, &i) ? i : 0;
}
gpointer gtk_tree_list_row_get_item(GtkTreeListRow *r) {
    return TR(r)->item ? g_object_ref(TR(r)->item) : NULL;
}
void gtk_tree_list_row__finalize(GtkTreeListRow *r) {
    if (TR(r)->expanded && TR(r)->kids)
        g_signal_handlers_disconnect_by_func(TR(r)->kids, kid_items, r);
    for (guint i = 0; TR(r)->rows && i < TR(r)->rows->len; i++)
        TR(TR(r)->rows->pdata[i])->up = NULL;
    g_clear_pointer(&TR(r)->rows, g_ptr_array_unref);
    g_clear_object(&TR(r)->kids);
}
GtkTreeListRow *gtk_tree_list_model_get_child_row(GtkTreeListModel *m, guint i) {
    return nth(TM(m)->rows, i);
}
GtkTreeListRow *gtk_tree_list_model_get_row(GtkTreeListModel *m, guint i) {
    return nth(TM(m)->items, i);
}
GtkTreeListModel *gtk_tree_list_model_new(GListModel *root, gboolean passthrough, gboolean autoexpand,
                                          GtkTreeListModelCreateModelFunc f, gpointer data, GDestroyNotify free) {
    GtkTreeListModel *m = g_object_new(GTK_TYPE_TREE_LIST_MODEL, "autoexpand", autoexpand, "passthrough", passthrough, NULL);
    TM(m)->make = f;
    TM(m)->data = data;
    TM(m)->free = free;
    TM(m)->model = g_object_ref(root);
    watch(m, &TM(m)->watched, root, root_items);
    g_object_unref(root);
    root_items(root, 0, 0, g_list_model_get_n_items(root), m);
    return m;
}
static void leave_rows(GPtrArray *rows) {
    for (guint i = 0; rows && i < rows->len; i++) {
        leave_rows(TR(rows->pdata[i])->rows);
        TR(rows->pdata[i])->tree = NULL;
    }
}
void gtk_tree_list_model__init(GtkTreeListModel *m) {
    TM(m)->rows = new_items();
    TM(m)->item_type = G_TYPE_OBJECT;
}
void gtk_tree_list_model__finalize(GtkTreeListModel *m) {
    watch(m, &TM(m)->watched, NULL, root_items);
    leave_rows(TM(m)->rows);
    if (TM(m)->free)
        TM(m)->free(TM(m)->data);
    g_clear_pointer(&TM(m)->items, g_ptr_array_unref);
    g_ptr_array_unref(TM(m)->rows);
}

/* ---- GtkStringList ---- */

#define SL(m) GTK_STRING_LIST_P(m)
KEEPS_ITEMS(gtk_string_list, GTK_STRING_LIST)

GtkStringObject *gtk_string_object_new(const char *s) {
    GtkStringObject *o = g_object_new(GTK_TYPE_STRING_OBJECT, NULL);
    GTK_STRING_OBJECT_P(o)->string = g_strdup(s);
    return o;
}
void gtk_string_list_splice(GtkStringList *m, guint at, guint gone, const char *const *add) {
    guint n = add ? g_strv_length((char **) add) : 0;
    if (gone)
        g_ptr_array_remove_range(SL(m)->items, at, gone);
    for (guint i = 0; i < n; i++)
        g_ptr_array_insert(SL(m)->items, at + i, gtk_string_object_new(add[i]));
    tell(m, &SL(m)->n_items, at, gone, n);
}
void gtk_string_list_append(GtkStringList *m, const char *s) {
    gtk_string_list_splice(m, SL(m)->items->len, 0, (const char *[]) {s, NULL});
}
void gtk_string_list_take(GtkStringList *m, char *s) {
    gtk_string_list_append(m, s);
    g_free(s);
}
void gtk_string_list_remove(GtkStringList *m, guint at) {
    gtk_string_list_splice(m, at, 1, NULL);
}
const char *gtk_string_list_get_string(GtkStringList *m, guint i) {
    return i < SL(m)->items->len ? GTK_STRING_OBJECT_P(SL(m)->items->pdata[i])->string : NULL;
}
void gtk_string_list__changed(GtkStringList *m, int prop) {
    if (prop != P_GTK_STRING_LIST_STRINGS || !SL(m)->strings)
        return;
    gtk_string_list_splice(m, 0, SL(m)->items->len, (const char *const *) SL(m)->strings);
    g_clear_pointer(&SL(m)->strings, g_strfreev);
}
void gtk_string_list__init(GtkStringList *m) {
    SL(m)->items = new_items();
    SL(m)->item_type = GTK_TYPE_STRING_OBJECT;
}
void gtk_string_list__finalize(GtkStringList *m) {
    g_ptr_array_unref(SL(m)->items);
}

/* ---- GtkDirectoryList and GtkBookmarkList ---- */

#define DL(m) GTK_DIRECTORY_LIST_P(m)
KEEPS_ITEMS(gtk_directory_list, GTK_DIRECTORY_LIST)

static void directory_loading(GtkDirectoryList *m, gboolean on) {
    if (DL(m)->loading == on)
        return;
    DL(m)->loading = on;
    g_object_notify(G_OBJECT(m), "loading");
}
static void directory_failed(GtkDirectoryList *m, GError *e) {
    g_clear_error(&DL(m)->error);
    DL(m)->error = e;
    directory_loading(m, FALSE);
    g_object_notify(G_OBJECT(m), "error");
}
/* The callbacks hold the cancellable, which knows the list for as long as there is one. */
static void directory_more(GObject *o, GAsyncResult *r, gpointer stop) {
    GFileEnumerator *e = G_FILE_ENUMERATOR(o);
    GError *error = NULL;
    GList *got = g_file_enumerator_next_files_finish(e, r, &error);
    GtkDirectoryList *m = g_object_get_data(stop, "kg-list");
    if (!m) {
        g_list_free_full(got, g_object_unref);
        g_clear_error(&error);
    } else if (!got) {
        g_object_set_data(stop, "kg-list", NULL);
        if (error)
            directory_failed(m, error);
        else
            directory_loading(m, FALSE);
    } else {
        guint old = DL(m)->items->len;
        for (GList *i = got; i; i = i->next) {
            GFile *f = g_file_enumerator_get_child(e, i->data);
            g_file_info_set_attribute_object(i->data, "standard::file", G_OBJECT(f));
            g_object_unref(f);
            g_ptr_array_add(DL(m)->items, i->data);
        }
        tell(m, &DL(m)->n_items, old, 0, g_list_length(got));
        g_list_free(got);
        g_file_enumerator_next_files_async(e, 100, DL(m)->io_priority, stop, directory_more, g_object_ref(stop));
    }
    g_object_unref(stop);
}
static void directory_opened(GObject *o, GAsyncResult *r, gpointer stop) {
    GError *error = NULL;
    GFileEnumerator *e = g_file_enumerate_children_finish(G_FILE(o), r, &error);
    GtkDirectoryList *m = g_object_get_data(stop, "kg-list");
    if (e && m)
        g_file_enumerator_next_files_async(e, 100, DL(m)->io_priority, stop, directory_more, g_object_ref(stop));
    else if (m)
        directory_failed(m, error);
    else
        g_clear_error(&error);
    g_clear_object(&e);
    g_object_unref(stop);
}
static void directory_stop(GtkDirectoryList *m) {
    if (!DL(m)->stop)
        return;
    g_object_set_data(G_OBJECT(DL(m)->stop), "kg-list", NULL);
    g_cancellable_cancel(DL(m)->stop);
    g_clear_object(&DL(m)->stop);
}
static void directory_event(GFileMonitor *w, GFile *f, GFile *other, GFileMonitorEvent e, GtkDirectoryList *m) {
    GPtrArray *items = DL(m)->items;
    GFile *gone = e == G_FILE_MONITOR_EVENT_DELETED || e == G_FILE_MONITOR_EVENT_MOVED_OUT || e == G_FILE_MONITOR_EVENT_RENAMED ||
                          e == G_FILE_MONITOR_EVENT_ATTRIBUTE_CHANGED ? f : NULL;
    GFile *new = e == G_FILE_MONITOR_EVENT_CREATED || e == G_FILE_MONITOR_EVENT_MOVED_IN ||
                         e == G_FILE_MONITOR_EVENT_ATTRIBUTE_CHANGED ? f : e == G_FILE_MONITOR_EVENT_RENAMED ? other : NULL;
    guint at = items->len, removed = 0;
    for (guint i = 0; gone && i < items->len; i++) {
        GFile *has = G_FILE(g_file_info_get_attribute_object(items->pdata[i], "standard::file"));
        if (has && g_file_equal(has, gone)) {
            at = i;
            removed = 1;
            break;
        }
    }
    GFileInfo *info = new && (!gone || removed || e == G_FILE_MONITOR_EVENT_RENAMED)
                          ? g_file_query_info(new, DL(m)->attributes ? DL(m)->attributes : "*", 0, NULL, NULL) : NULL;
    if (info)
        g_file_info_set_attribute_object(info, "standard::file", G_OBJECT(new));
    if (removed)
        g_ptr_array_remove_index(items, at);
    if (info)
        g_ptr_array_insert(items, at, info);
    tell(m, &DL(m)->n_items, at, removed, info != NULL);
}
static void directory_monitor(GtkDirectoryList *m) {
    if (DL(m)->monitor)
        g_signal_handlers_disconnect_by_func(DL(m)->monitor, directory_event, m);
    g_clear_object(&DL(m)->monitor);
    if (!DL(m)->file || !DL(m)->monitored)
        return;
    DL(m)->monitor = g_file_monitor_directory(DL(m)->file, G_FILE_MONITOR_WATCH_MOVES, NULL, NULL);
    if (DL(m)->monitor)
        g_signal_connect(DL(m)->monitor, "changed", G_CALLBACK(directory_event), m);
}
static void directory_start(GtkDirectoryList *m) {
    guint old = DL(m)->items->len;
    directory_stop(m);
    g_ptr_array_set_size(DL(m)->items, 0);
    tell(m, &DL(m)->n_items, 0, old, 0);
    g_clear_error(&DL(m)->error);
    if (!DL(m)->file) {
        directory_loading(m, FALSE);
        return;
    }
    directory_loading(m, TRUE);
    DL(m)->stop = g_cancellable_new();
    g_object_set_data(G_OBJECT(DL(m)->stop), "kg-list", m);
    g_file_enumerate_children_async(DL(m)->file, DL(m)->attributes ? DL(m)->attributes : "standard::name", 0,
                                    DL(m)->io_priority, DL(m)->stop, directory_opened, g_object_ref(DL(m)->stop));
}
gboolean gtk_directory_list_is_loading(GtkDirectoryList *m) {
    return DL(m)->loading;
}
void gtk_directory_list__changed(GtkDirectoryList *m, int prop) {
    if (prop == P_GTK_DIRECTORY_LIST_FILE || prop == P_GTK_DIRECTORY_LIST_ATTRIBUTES)
        directory_start(m);
    if (prop == P_GTK_DIRECTORY_LIST_FILE || prop == P_GTK_DIRECTORY_LIST_MONITORED)
        directory_monitor(m);
}
void gtk_directory_list__init(GtkDirectoryList *m) {
    DL(m)->items = new_items();
    DL(m)->io_priority = G_PRIORITY_DEFAULT;
    DL(m)->monitored = TRUE;
    DL(m)->item_type = G_TYPE_FILE_INFO;
}
void gtk_directory_list__finalize(GtkDirectoryList *m) {
    directory_stop(m);
    DL(m)->monitored = FALSE;
    directory_monitor(m);
    g_ptr_array_unref(DL(m)->items);
}

#define BL(m) GTK_BOOKMARK_LIST_P(m)
KEEPS_ITEMS(gtk_bookmark_list, GTK_BOOKMARK_LIST)
gboolean gtk_bookmark_list_is_loading(GtkBookmarkList *m) {
    return FALSE;
}
void gtk_bookmark_list__changed(GtkBookmarkList *m, int prop) {
    if (prop != P_GTK_BOOKMARK_LIST_FILENAME && prop != P_GTK_BOOKMARK_LIST_ATTRIBUTES)
        return;
    GBookmarkFile *b = g_bookmark_file_new();
    char *path = BL(m)->filename ? g_strdup(BL(m)->filename)
                                 : g_build_filename(g_get_user_data_dir(), "recently-used.xbel", NULL);
    GPtrArray *now = new_items();
    if (g_bookmark_file_load_from_file(b, path, NULL)) {
        char **uris = g_bookmark_file_get_uris(b, NULL);
        for (char **u = uris; *u; u++) {
            GFile *f = g_file_new_for_uri(*u);
            GFileInfo *info = g_file_is_native(f) ? g_file_query_info(f, BL(m)->attributes ? BL(m)->attributes : "standard::name",
                                                                       0, NULL, NULL) : NULL;
            if (info) {
                g_file_info_set_attribute_object(info, "standard::file", G_OBJECT(f));
                g_ptr_array_add(now, info);
            }
            g_object_unref(f);
        }
        g_strfreev(uris);
    }
    g_bookmark_file_free(b);
    g_free(path);
    replace(m, &BL(m)->items, &BL(m)->n_items, now, NULL);
}
void gtk_bookmark_list__init(GtkBookmarkList *m) {
    BL(m)->item_type = G_TYPE_FILE_INFO;
}
void gtk_bookmark_list__finalize(GtkBookmarkList *m) {
    g_clear_pointer(&BL(m)->items, g_ptr_array_unref);
}

/* ---- Filters ---- */

static gboolean always(GtkFilter *f, gpointer item) {
    return TRUE;
}
static GtkFilterMatch some(GtkFilter *f) {
    return GTK_FILTER_MATCH_SOME;
}
void gtk_filter__class_init(GtkFilterClass *c) {
    GTK_FILTER_CLASS(c)->match = always;
    GTK_FILTER_CLASS(c)->get_strictness = some;
}
void gtk_filter_changed(GtkFilter *f, GtkFilterChange how) {
    g_signal_emit_by_name(f, "changed", how);
}

#define CF(f) GTK_CUSTOM_FILTER_P(f)
static gboolean custom_match(GtkFilter *f, gpointer item) {
    return CF(f)->func ? CF(f)->func(item, CF(f)->data) : TRUE;
}
static GtkFilterMatch custom_strictness(GtkFilter *f) {
    return CF(f)->func ? GTK_FILTER_MATCH_SOME : GTK_FILTER_MATCH_ALL;
}
void gtk_custom_filter__class_init(GtkCustomFilterClass *c) {
    GTK_FILTER_CLASS(c)->match = custom_match;
    GTK_FILTER_CLASS(c)->get_strictness = custom_strictness;
}
void gtk_custom_filter_set_filter_func(GtkCustomFilter *f, GtkCustomFilterFunc func, gpointer data, GDestroyNotify free) {
    if (CF(f)->free)
        CF(f)->free(CF(f)->data);
    CF(f)->func = func;
    CF(f)->data = data;
    CF(f)->free = free;
    gtk_filter_changed(GTK_FILTER(f), GTK_FILTER_CHANGE_DIFFERENT);
}
GtkCustomFilter *gtk_custom_filter_new(GtkCustomFilterFunc func, gpointer data, GDestroyNotify free) {
    GtkCustomFilter *f = g_object_new(GTK_TYPE_CUSTOM_FILTER, NULL);
    gtk_custom_filter_set_filter_func(f, func, data, free);
    return f;
}
void gtk_custom_filter__finalize(GtkCustomFilter *f) {
    if (CF(f)->free)
        CF(f)->free(CF(f)->data);
}

#define SR(f) GTK_STRING_FILTER_P(f)
static char *comparable(const char *s, gboolean ignore_case) {
    if (!s || !*s)
        return NULL;
    char *n = g_utf8_normalize(s, -1, G_NORMALIZE_ALL);
    if (!n || !ignore_case)
        return n;
    char *folded = g_utf8_casefold(n, -1);
    g_free(n);
    return folded;
}
static gboolean string_match(GtkFilter *f, gpointer item) {
    GValue v = G_VALUE_INIT;
    if (!SR(f)->ready)
        return TRUE;
    if (!SR(f)->expression || !gtk_expression_evaluate(SR(f)->expression, item, &v))
        return FALSE;
    char *s = comparable(g_value_get_string(&v), SR(f)->ignore_case);
    gboolean is = FALSE;
    if (s)
        is = SR(f)->match_mode == GTK_STRING_FILTER_MATCH_MODE_EXACT ? !strcmp(s, SR(f)->ready)
             : SR(f)->match_mode == GTK_STRING_FILTER_MATCH_MODE_PREFIX ? g_str_has_prefix(s, SR(f)->ready)
                                                                         : strstr(s, SR(f)->ready) != NULL;
    g_free(s);
    g_value_unset(&v);
    return is;
}
static GtkFilterMatch string_strictness(GtkFilter *f) {
    return SR(f)->ready ? SR(f)->expression ? GTK_FILTER_MATCH_SOME : GTK_FILTER_MATCH_NONE : GTK_FILTER_MATCH_ALL;
}
void gtk_string_filter__class_init(GtkStringFilterClass *c) {
    GTK_FILTER_CLASS(c)->match = string_match;
    GTK_FILTER_CLASS(c)->get_strictness = string_strictness;
}
void gtk_string_filter__init(GtkStringFilter *f) {
    SR(f)->ignore_case = TRUE;
    SR(f)->match_mode = GTK_STRING_FILTER_MATCH_MODE_SUBSTRING;
}
void gtk_string_filter__finalize(GtkStringFilter *f) {
    g_free(SR(f)->ready);
}
void gtk_string_filter__changed(GtkStringFilter *f, int prop) {
    char *old = SR(f)->ready;
    SR(f)->ready = comparable(SR(f)->search, SR(f)->ignore_case);
    GtkFilterChange how = GTK_FILTER_CHANGE_DIFFERENT;
    if (prop == P_GTK_STRING_FILTER_SEARCH) {
        if (!SR(f)->ready || (old && strstr(old, SR(f)->ready)))
            how = GTK_FILTER_CHANGE_LESS_STRICT;
        else if (!old || strstr(SR(f)->ready, old))
            how = GTK_FILTER_CHANGE_MORE_STRICT;
    }
    g_free(old);
    gtk_filter_changed(GTK_FILTER(f), how);
}

#define BF(f) GTK_BOOL_FILTER_P(f)
static gboolean bool_match(GtkFilter *f, gpointer item) {
    GValue v = G_VALUE_INIT;
    if (!BF(f)->expression || !gtk_expression_evaluate(BF(f)->expression, item, &v))
        return FALSE;
    gboolean on = g_value_get_boolean(&v);
    g_value_unset(&v);
    return on != BF(f)->invert;
}
void gtk_bool_filter__class_init(GtkBoolFilterClass *c) {
    GTK_FILTER_CLASS(c)->match = bool_match;
}
void gtk_bool_filter__changed(GtkBoolFilter *f, int prop) {
    gtk_filter_changed(GTK_FILTER(f), GTK_FILTER_CHANGE_DIFFERENT);
}

#define MF(f) GTK_MULTI_FILTER_P(f)
KEEPS_ITEMS(gtk_multi_filter, GTK_MULTI_FILTER)
static void inner_filter_changed(GtkFilter *inner, GtkFilterChange how, GtkFilter *f) {
    gtk_filter_changed(f, how);
}
static gboolean every_match(GtkFilter *f, gpointer item) {
    for (guint i = 0; i < MF(f)->items->len; i++)
        if (!gtk_filter_match(MF(f)->items->pdata[i], item))
            return FALSE;
    return TRUE;
}
static gboolean any_match(GtkFilter *f, gpointer item) {
    for (guint i = 0; i < MF(f)->items->len; i++)
        if (gtk_filter_match(MF(f)->items->pdata[i], item))
            return TRUE;
    return FALSE;
}
void gtk_every_filter__class_init(GtkFilterClass *c) {
    GTK_FILTER_CLASS(c)->match = every_match;
}
void gtk_any_filter__class_init(GtkFilterClass *c) {
    GTK_FILTER_CLASS(c)->match = any_match;
}
void gtk_multi_filter__init(GtkMultiFilter *f) {
    MF(f)->items = new_items();
    MF(f)->item_type = GTK_TYPE_FILTER;
}
void gtk_multi_filter__finalize(GtkMultiFilter *f) {
    for (guint i = 0; i < MF(f)->items->len; i++)
        g_signal_handlers_disconnect_by_func(MF(f)->items->pdata[i], inner_filter_changed, f);
    g_ptr_array_unref(MF(f)->items);
}
void gtk_multi_filter_append(GtkMultiFilter *f, GtkFilter *inner) {
    g_ptr_array_add(MF(f)->items, inner);
    g_signal_connect(inner, "changed", G_CALLBACK(inner_filter_changed), f);
    tell(f, &MF(f)->n_items, MF(f)->items->len - 1, 0, 1);
    gtk_filter_changed(GTK_FILTER(f), GTK_IS_EVERY_FILTER(f) ? GTK_FILTER_CHANGE_MORE_STRICT : GTK_FILTER_CHANGE_LESS_STRICT);
}
void gtk_multi_filter_remove(GtkMultiFilter *f, guint at) {
    if (at >= MF(f)->items->len)
        return;
    g_signal_handlers_disconnect_by_func(MF(f)->items->pdata[at], inner_filter_changed, f);
    g_ptr_array_remove_index(MF(f)->items, at);
    tell(f, &MF(f)->n_items, at, 1, 0);
    gtk_filter_changed(GTK_FILTER(f), GTK_IS_EVERY_FILTER(f) ? GTK_FILTER_CHANGE_LESS_STRICT : GTK_FILTER_CHANGE_MORE_STRICT);
}

/* ---- GtkFileFilter ---- */

#define FF(f) GTK_FILE_FILTER_P(f)
typedef struct {
    char kind; /* p a pattern of names, m a kind of file */
    char *text;
} Rule;
static void rule_free(gpointer r) {
    g_free(((Rule *) r)->text);
    g_free(r);
}
static void add_rule(GtkFileFilter *f, char kind, char *text) {
    Rule *r = g_new(Rule, 1);
    *r = (Rule) {kind, text};
    g_ptr_array_add(FF(f)->rules, r);
    gtk_filter_changed(GTK_FILTER(f), GTK_FILTER_CHANGE_LESS_STRICT);
}
void gtk_file_filter_add_pattern(GtkFileFilter *f, const char *s) {
    add_rule(f, 'p', g_strdup(s));
}
void gtk_file_filter_add_mime_type(GtkFileFilter *f, const char *s) {
    add_rule(f, 'm', g_strdup(s));
}
void gtk_file_filter_add_suffix(GtkFileFilter *f, const char *s) {
    /* In any case */
    GString *all = g_string_new("*.");
    for (const char *p = s; *p; p = g_utf8_next_char(p)) {
        gunichar c = g_utf8_get_char(p), low = g_unichar_tolower(c), up = g_unichar_toupper(c);
        if (low == up) {
            g_string_append_unichar(all, c);
        } else {
            g_string_append_c(all, '[');
            g_string_append_unichar(all, low);
            g_string_append_unichar(all, up);
            g_string_append_c(all, ']');
        }
    }
    add_rule(f, 'p', g_string_free(all, FALSE));
}
void gtk_file_filter_add_pixbuf_formats(GtkFileFilter *f) {
    gtk_file_filter_add_mime_type(f, "image/*");
}
const char **gtk_file_filter_get_attributes(GtkFileFilter *f) {
    static const char *all[] = {"standard::content-type", "standard::display-name", NULL};
    return all;
}
/* *, ? and [abc], with everything else as it is */
static gboolean like(const char *p, const char *s) {
    for (; *p; p = g_utf8_next_char(p)) {
        if (*p == '*') {
            for (p++;; s = g_utf8_next_char(s)) {
                if (like(p, s))
                    return TRUE;
                if (!*s)
                    return FALSE;
            }
        }
        if (!*s)
            return FALSE;
        if (*p == '[' && strchr(p + 1, ']')) {
            gboolean in = FALSE;
            for (p++; *p != ']'; p = g_utf8_next_char(p))
                in |= g_utf8_get_char(p) == g_utf8_get_char(s);
            if (!in)
                return FALSE;
        } else if (*p != '?' && g_utf8_get_char(p) != g_utf8_get_char(s)) {
            return FALSE;
        }
        s = g_utf8_next_char(s);
    }
    return !*s;
}
static gboolean file_match(GtkFilter *f, gpointer item) {
    if (!G_IS_FILE_INFO(item))
        return FALSE;
    const char *name = g_file_info_get_attribute_string(item, "standard::display-name");
    const char *type = g_file_info_get_attribute_string(item, "standard::content-type");
    for (guint i = 0; i < FF(f)->rules->len; i++) {
        Rule *r = FF(f)->rules->pdata[i];
        if (r->kind == 'p' ? name && like(r->text, name) : type && g_content_type_is_mime_type(type, r->text))
            return TRUE;
        if (r->kind == 'm' && type && g_str_has_suffix(r->text, "/*") && !strncmp(type, r->text, strlen(r->text) - 1))
            return TRUE;
    }
    return FALSE;
}
void gtk_file_filter__class_init(GtkFilterClass *c) {
    GTK_FILTER_CLASS(c)->match = file_match;
}
void gtk_file_filter__init(GtkFileFilter *f) {
    FF(f)->rules = g_ptr_array_new_with_free_func(rule_free);
}
void gtk_file_filter__finalize(GtkFileFilter *f) {
    g_ptr_array_unref(FF(f)->rules);
}
void gtk_file_filter__changed(GtkFileFilter *f, int prop) {
    /* Lists that came with g_object_new() */
    char **all = prop == P_GTK_FILE_FILTER_PATTERNS ? FF(f)->patterns : prop == P_GTK_FILE_FILTER_SUFFIXES ? FF(f)->suffixes
                 : prop == P_GTK_FILE_FILTER_MIME_TYPES ? FF(f)->mime_types : NULL;
    for (; all && *all; all++)
        if (prop == P_GTK_FILE_FILTER_PATTERNS)
            gtk_file_filter_add_pattern(f, *all);
        else if (prop == P_GTK_FILE_FILTER_SUFFIXES)
            gtk_file_filter_add_suffix(f, *all);
        else
            gtk_file_filter_add_mime_type(f, *all);
}
GVariant *gtk_file_filter_to_gvariant(GtkFileFilter *f) {
    GVariantBuilder b;
    g_variant_builder_init(&b, G_VARIANT_TYPE("a(us)"));
    for (guint i = 0; i < FF(f)->rules->len; i++) {
        Rule *r = FF(f)->rules->pdata[i];
        g_variant_builder_add(&b, "(us)", r->kind == 'p' ? 0 : 1, r->text);
    }
    return g_variant_new("(s@a(us))", FF(f)->name ? FF(f)->name : "", g_variant_builder_end(&b));
}
GtkFileFilter *gtk_file_filter_new_from_gvariant(GVariant *v) {
    GtkFileFilter *f = gtk_file_filter_new();
    const char *name, *text;
    GVariantIter *it;
    guint kind;
    g_variant_get(v, "(&sa(us))", &name, &it);
    gtk_file_filter_set_name(f, name);
    while (g_variant_iter_next(it, "(u&s)", &kind, &text))
        add_rule(f, kind ? 'm' : 'p', g_strdup(text));
    g_variant_iter_free(it);
    return f;
}

/* ---- Sorters ---- */

static GtkOrdering all_equal(GtkSorter *s, gpointer a, gpointer b) {
    return a == b ? GTK_ORDERING_EQUAL : GTK_ORDERING_SMALLER;
}
static GtkSorterOrder partly(GtkSorter *s) {
    return GTK_SORTER_ORDER_PARTIAL;
}
void gtk_sorter__class_init(GtkSorterClass *c) {
    GTK_SORTER_CLASS(c)->compare = all_equal;
    GTK_SORTER_CLASS(c)->get_order = partly;
}
void gtk_sorter_changed(GtkSorter *s, GtkSorterChange how) {
    g_signal_emit_by_name(s, "changed", how);
}

#define CS(s) GTK_CUSTOM_SORTER_P(s)
static GtkOrdering custom_compare(GtkSorter *s, gpointer a, gpointer b) {
    return CS(s)->func ? gtk_ordering_from_cmpfunc(CS(s)->func(a, b, CS(s)->data)) : GTK_ORDERING_EQUAL;
}
void gtk_custom_sorter__class_init(GtkCustomSorterClass *c) {
    GTK_SORTER_CLASS(c)->compare = custom_compare;
}
void gtk_custom_sorter_set_sort_func(GtkCustomSorter *s, GCompareDataFunc f, gpointer data, GDestroyNotify free) {
    if (CS(s)->free)
        CS(s)->free(CS(s)->data);
    CS(s)->func = f;
    CS(s)->data = data;
    CS(s)->free = free;
    gtk_sorter_changed(GTK_SORTER(s), GTK_SORTER_CHANGE_DIFFERENT);
}
GtkCustomSorter *gtk_custom_sorter_new(GCompareDataFunc f, gpointer data, GDestroyNotify free) {
    GtkCustomSorter *s = g_object_new(GTK_TYPE_CUSTOM_SORTER, NULL);
    gtk_custom_sorter_set_sort_func(s, f, data, free);
    return s;
}
void gtk_custom_sorter__finalize(GtkCustomSorter *s) {
    if (CS(s)->free)
        CS(s)->free(CS(s)->data);
}

#define SS(s) GTK_STRING_SORTER_P(s)
static char *sort_key(GtkSorter *s, gpointer item) {
    GValue v = G_VALUE_INIT;
    if (!gtk_expression_evaluate(SS(s)->expression, item, &v))
        return NULL;
    const char *text = g_value_get_string(&v);
    char *folded = text ? SS(s)->ignore_case ? g_utf8_casefold(text, -1) : g_strdup(text) : NULL, *key = folded;
    if (folded && SS(s)->collation != GTK_COLLATION_NONE) {
        key = SS(s)->collation == GTK_COLLATION_FILENAME ? g_utf8_collate_key_for_filename(folded, -1)
                                                          : g_utf8_collate_key(folded, -1);
        g_free(folded);
    }
    g_value_unset(&v);
    return key;
}
static GtkOrdering string_compare(GtkSorter *s, gpointer a, gpointer b) {
    if (!SS(s)->expression)
        return GTK_ORDERING_EQUAL;
    char *x = sort_key(s, a), *y = sort_key(s, b);
    int d = g_strcmp0(x, y);
    g_free(x);
    g_free(y);
    return gtk_ordering_from_cmpfunc(d);
}
void gtk_string_sorter__class_init(GtkStringSorterClass *c) {
    GTK_SORTER_CLASS(c)->compare = string_compare;
}
void gtk_string_sorter__init(GtkStringSorter *s) {
    SS(s)->ignore_case = TRUE;
    SS(s)->collation = GTK_COLLATION_UNICODE;
}
void gtk_string_sorter__changed(GtkStringSorter *s, int prop) {
    gtk_sorter_changed(GTK_SORTER(s), GTK_SORTER_CHANGE_DIFFERENT);
}

#define NS(s) GTK_NUMERIC_SORTER_P(s)
static gboolean number_of(GtkSorter *s, gpointer item, double *out) {
    GValue v = G_VALUE_INIT, d = G_VALUE_INIT;
    g_value_init(&d, G_TYPE_DOUBLE);
    gboolean ok = gtk_expression_evaluate(NS(s)->expression, item, &v) && g_value_transform(&v, &d);
    *out = g_value_get_double(&d);
    if (G_VALUE_TYPE(&v))
        g_value_unset(&v);
    return ok;
}
static GtkOrdering numeric_compare(GtkSorter *s, gpointer a, gpointer b) {
    double x, y;
    if (!NS(s)->expression)
        return GTK_ORDERING_EQUAL;
    gboolean has_x = number_of(s, a, &x) && x == x, has_y = number_of(s, b, &y) && y == y;
    if (!has_x || !has_y)
        return has_x ? GTK_ORDERING_SMALLER : has_y ? GTK_ORDERING_LARGER : GTK_ORDERING_EQUAL;
    int d = x < y ? -1 : x > y;
    return NS(s)->sort_order == GTK_SORT_DESCENDING ? -d : d;
}
void gtk_numeric_sorter__class_init(GtkNumericSorterClass *c) {
    GTK_SORTER_CLASS(c)->compare = numeric_compare;
}
void gtk_numeric_sorter__changed(GtkNumericSorter *s, int prop) {
    gtk_sorter_changed(GTK_SORTER(s), GTK_SORTER_CHANGE_DIFFERENT);
}

#define MS(s) GTK_MULTI_SORTER_P(s)
KEEPS_ITEMS(gtk_multi_sorter, GTK_MULTI_SORTER)
static void inner_sorter_changed(GtkSorter *inner, GtkSorterChange how, GtkSorter *s) {
    gtk_sorter_changed(s, how);
}
static GtkOrdering multi_compare(GtkSorter *s, gpointer a, gpointer b) {
    GtkOrdering d = GTK_ORDERING_EQUAL;
    for (guint i = 0; !d && i < MS(s)->items->len; i++)
        d = gtk_sorter_compare(MS(s)->items->pdata[i], a, b);
    return d;
}
void gtk_multi_sorter__class_init(GtkMultiSorterClass *c) {
    GTK_SORTER_CLASS(c)->compare = multi_compare;
}
void gtk_multi_sorter__init(GtkMultiSorter *s) {
    MS(s)->items = new_items();
    MS(s)->item_type = GTK_TYPE_SORTER;
}
void gtk_multi_sorter__finalize(GtkMultiSorter *s) {
    for (guint i = 0; i < MS(s)->items->len; i++)
        g_signal_handlers_disconnect_by_func(MS(s)->items->pdata[i], inner_sorter_changed, s);
    g_ptr_array_unref(MS(s)->items);
}
void gtk_multi_sorter_append(GtkMultiSorter *s, GtkSorter *inner) {
    g_ptr_array_add(MS(s)->items, inner);
    g_signal_connect(inner, "changed", G_CALLBACK(inner_sorter_changed), s);
    tell(s, &MS(s)->n_items, MS(s)->items->len - 1, 0, 1);
    gtk_sorter_changed(GTK_SORTER(s), GTK_SORTER_CHANGE_MORE_STRICT);
}
void gtk_multi_sorter_remove(GtkMultiSorter *s, guint at) {
    if (at >= MS(s)->items->len)
        return;
    g_signal_handlers_disconnect_by_func(MS(s)->items->pdata[at], inner_sorter_changed, s);
    g_ptr_array_remove_index(MS(s)->items, at);
    tell(s, &MS(s)->n_items, at, 1, 0);
    gtk_sorter_changed(GTK_SORTER(s), GTK_SORTER_CHANGE_LESS_STRICT);
}

/* Rows of a tree are sorted next to their siblings, under their parents. */
#define TS(s) GTK_TREE_LIST_ROW_SORTER_P(s)
static GtkOrdering tree_compare(GtkSorter *s, gpointer a, gpointer b) {
    if (a == b)
        return GTK_ORDERING_EQUAL;
    if (!GTK_IS_TREE_LIST_ROW(a) || !GTK_IS_TREE_LIST_ROW(b))
        return GTK_ORDERING_EQUAL;
    GtkTreeListRow *x = a, *y = b;
    guint dx = TR(x)->depth, dy = TR(y)->depth;
    while (TR(x)->depth > dy)
        x = TR(x)->up;
    while (TR(y)->depth > dx)
        y = TR(y)->up;
    if (x == y)
        return dx < dy ? GTK_ORDERING_SMALLER : GTK_ORDERING_LARGER;
    while (TR(x)->up != TR(y)->up) {
        x = TR(x)->up;
        y = TR(y)->up;
    }
    GtkOrdering d = TS(s)->sorter ? gtk_sorter_compare(TS(s)->sorter, TR(x)->item, TR(y)->item) : GTK_ORDERING_EQUAL;
    if (d || !TR(x)->tree)
        return d;
    GPtrArray *in = TR(x)->up ? TR(TR(x)->up)->rows : TM(TR(x)->tree)->rows;
    guint i = 0, k = 0;
    g_ptr_array_find(in, x, &i);
    g_ptr_array_find(in, y, &k);
    return i < k ? GTK_ORDERING_SMALLER : GTK_ORDERING_LARGER;
}
void gtk_tree_list_row_sorter__class_init(GtkTreeListRowSorterClass *c) {
    GTK_SORTER_CLASS(c)->compare = tree_compare;
}
void gtk_tree_list_row_sorter__changed(GtkTreeListRowSorter *s, int prop) {
    if (TS(s)->sorter)
        g_signal_connect_object(TS(s)->sorter, "changed", G_CALLBACK(inner_sorter_changed), s, 0);
    gtk_sorter_changed(GTK_SORTER(s), GTK_SORTER_CHANGE_DIFFERENT);
}
