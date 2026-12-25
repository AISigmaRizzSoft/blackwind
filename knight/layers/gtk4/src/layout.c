/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Layout managers, and the widgets that do little more than using one. */
#include "internal.h"
#include <math.h>
#include <string.h>

/* ---- GtkLayoutManager ---- */

#define M(m) GTK_LAYOUT_MANAGER_P(m)

static GtkSizeRequestMode plain_mode(GtkLayoutManager *m, GtkWidget *w) {
    int wide = 0, tall = 0;
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next) {
        if (!gtk_widget_should_layout(c))
            continue;
        GtkSizeRequestMode mode = gtk_widget_get_request_mode(c);
        tall += mode == GTK_SIZE_REQUEST_HEIGHT_FOR_WIDTH;
        wide += mode == GTK_SIZE_REQUEST_WIDTH_FOR_HEIGHT;
    }
    return !wide && !tall ? GTK_SIZE_REQUEST_CONSTANT_SIZE
           : wide > tall  ? GTK_SIZE_REQUEST_WIDTH_FOR_HEIGHT
                          : GTK_SIZE_REQUEST_HEIGHT_FOR_WIDTH;
}
static void bin_measure(GtkLayoutManager *m, GtkWidget *w, GtkOrientation o, int size, int *min, int *nat, int *mb,
                        int *nb) {
    kg_bin_measure(w, o, size, min, nat, mb, nb);
}
static void bin_allocate(GtkLayoutManager *m, GtkWidget *w, int width, int height, int baseline) {
    kg_bin_allocate(w, width, height, baseline);
}
static GtkLayoutChild *create_child(GtkLayoutManager *m, GtkWidget *w, GtkWidget *child) {
    GType t = GTK_LAYOUT_MANAGER_GET_CLASS(m)->layout_child_type;
    return t ? g_object_new(t, "layout-manager", m, "child-widget", child, NULL) : NULL;
}
static void nothing(GtkLayoutManager *m) {}

void gtk_layout_manager__class_init(GtkLayoutManagerClass *c) {
    c->get_request_mode = plain_mode;
    c->measure = bin_measure;
    c->allocate = bin_allocate;
    c->create_layout_child = create_child;
    c->root = c->unroot = nothing;
}
void gtk_layout_manager__finalize(GtkLayoutManager *m) {
    g_clear_pointer(&M(m)->children, g_hash_table_unref);
}
GtkWidget *gtk_layout_manager_get_widget(GtkLayoutManager *m) {
    return M(m)->widget;
}
GtkSizeRequestMode gtk_layout_manager_get_request_mode(GtkLayoutManager *m) {
    return GTK_LAYOUT_MANAGER_GET_CLASS(m)->get_request_mode(m, M(m)->widget);
}
void gtk_layout_manager_layout_changed(GtkLayoutManager *m) {
    if (M(m)->widget)
        gtk_widget_queue_resize(M(m)->widget);
}

static void child_gone(gpointer m, GObject *child) {
    g_hash_table_steal(M(m)->children, child);
}
GtkLayoutChild *gtk_layout_manager_get_layout_child(GtkLayoutManager *m, GtkWidget *child) {
    static GQuark key;
    if (!key)
        key = g_quark_from_static_string("kg-layout-child");
    GtkLayoutChild *have = g_object_get_qdata(G_OBJECT(child), key);
    if (have && gtk_layout_child_get_layout_manager(have) == m)
        return have;
    have = GTK_LAYOUT_MANAGER_GET_CLASS(m)->create_layout_child(m, M(m)->widget, child);
    g_object_set_qdata_full(G_OBJECT(child), key, have, g_object_unref);
    (void) child_gone;
    return have;
}

/* Any property of them moves things. */
static void child_changed(gpointer child) {
    GtkLayoutManager *m = gtk_layout_child_get_layout_manager(child);
    if (m)
        gtk_layout_manager_layout_changed(m);
}

/* ---- Sharing space ---- */

static int by_gap(const void *a, const void *b, void *data) {
    const GtkRequestedSize *s = data;
    const GtkRequestedSize *x = &s[*(const guint *) a], *y = &s[*(const guint *) b];
    int gx = MAX(x->natural_size - x->minimum_size, 0), gy = MAX(y->natural_size - y->minimum_size, 0);
    return gx != gy ? gx - gy : (int) (*(const guint *) a) - (int) (*(const guint *) b);
}

/* Those that want the least more get it first, so that the others can share what is left evenly. */
int gtk_distribute_natural_allocation(int extra, guint n, GtkRequestedSize *s) {
    if (extra <= 0 || !n)
        return MAX(extra, 0);
    guint *order = g_new(guint, n);
    for (guint i = 0; i < n; i++)
        order[i] = i;
    g_qsort_with_data(order, n, sizeof *order, by_gap, s);
    for (guint i = 0; i < n && extra > 0; i++) {
        GtkRequestedSize *one = &s[order[i]];
        int share = (extra + (int) (n - i) - 1) / (int) (n - i);
        int gap = MIN(share, MAX(one->natural_size - one->minimum_size, 0));
        one->minimum_size += gap;
        extra -= gap;
    }
    g_free(order);
    return extra;
}

/* ---- In a row or column ---- */

typedef struct {
    GtkWidget *widget;
    gboolean expand;
} BoxChild;

static int box_children(GtkWidget *w, BoxChild **out, GtkOrientation o, int *expanding) {
    int n = 0;
    *expanding = 0;
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        n += gtk_widget_should_layout(c);
    BoxChild *list = *out = g_new(BoxChild, n + 1);
    n = 0;
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        if (gtk_widget_should_layout(c)) {
            list[n] = (BoxChild) {c, gtk_widget_compute_expand(c, o)};
            *expanding += list[n++].expand;
        }
    return n;
}

static int box_gap(GtkBoxLayoutFields *f, GtkWidget *w) {
    return f->spacing + (int) kg_css(w)->gap[f->orientation == GTK_ORIENTATION_VERTICAL];
}

/* How long each one gets. for_other is how wide the box is the other way. */
static void box_share(GtkBoxLayoutFields *f, GtkWidget *w, BoxChild *list, int n, int expanding, int size, int other,
                      GtkRequestedSize *to) {
    int extra = size - box_gap(f, w) * MAX(n - 1, 0), sum = 0;
    for (int i = 0; i < n; i++) {
        gtk_widget_measure(list[i].widget, f->orientation, other, &to[i].minimum_size, &to[i].natural_size, NULL, NULL);
        sum += to[i].minimum_size;
    }
    if (f->homogeneous && n) {
        int each = MAX(extra, 0) / n, rest = MAX(extra, 0) % n;
        for (int i = 0; i < n; i++)
            to[i].minimum_size = each + (i < rest);
        return;
    }
    extra = gtk_distribute_natural_allocation(MAX(extra - sum, 0), n, to);
    for (int i = 0; i < n && expanding; i++)
        if (list[i].expand) {
            int share = extra / expanding--;
            to[i].minimum_size += share;
            extra -= share;
        }
}

static GtkSizeRequestMode box_mode(GtkLayoutManager *m, GtkWidget *w) {
    return plain_mode(m, w);
}

static void box_measure(GtkLayoutManager *m, GtkWidget *w, GtkOrientation o, int size, int *min, int *nat, int *mb, int *nb) {
    GtkBoxLayoutFields *f = GTK_BOX_LAYOUT_P(m);
    BoxChild *list;
    int expanding, n = box_children(w, &list, f->orientation, &expanding);
    *min = *nat = 0;
    if (o == f->orientation) {
        int most_min = 0, most_nat = 0, at = 0;
        for (int i = 0; i < n; i++) {
            int a, b, ab, bb;
            gtk_widget_measure(list[i].widget, o, size, &a, &b, &ab, &bb);
            most_min = MAX(most_min, a);
            most_nat = MAX(most_nat, b);
            if (o == GTK_ORIENTATION_VERTICAL && i == f->baseline_child && ab >= 0) {
                *mb = *min + at + ab;
                *nb = *nat + at + bb;
            }
            *min += a;
            *nat += b;
            at += box_gap(f, w);
        }
        if (f->homogeneous)
            *min = most_min * n, *nat = most_nat * n;
        *min += box_gap(f, w) * MAX(n - 1, 0);
        *nat += box_gap(f, w) * MAX(n - 1, 0);
        g_free(list);
        return;
    }
    GtkRequestedSize *sizes = g_new0(GtkRequestedSize, n + 1);
    if (size >= 0)
        box_share(f, w, list, n, expanding, size, -1, sizes);
    /* Above and below the baseline. */
    int above = -1, below = 0, above_nat = -1, below_nat = 0;
    for (int i = 0; i < n; i++) {
        int a, b, ab, bb;
        gtk_widget_measure(list[i].widget, o, size >= 0 ? sizes[i].minimum_size : -1, &a, &b, &ab, &bb);
        GtkAlign v = gtk_widget_get_valign(list[i].widget);
        if (ab >= 0 && (v == GTK_ALIGN_BASELINE_FILL || v == GTK_ALIGN_BASELINE_CENTER)) {
            above = MAX(above, ab);
            below = MAX(below, a - ab);
            above_nat = MAX(above_nat, bb);
            below_nat = MAX(below_nat, b - bb);
        }
        *min = MAX(*min, a);
        *nat = MAX(*nat, b);
        /* So that others can line up with what is in it. */
        if (ab >= 0 && o == GTK_ORIENTATION_VERTICAL && above < 0) {
            *mb = MAX(*mb, ab + (v == GTK_ALIGN_CENTER ? 0 : 0));
            *nb = MAX(*nb, bb);
        }
    }
    if (above >= 0) {
        *min = MAX(*min, above + below);
        *nat = MAX(*nat, above_nat + below_nat);
        int spare = *min - above - below, spare_nat = *nat - above_nat - below_nat;
        int by = f->baseline_position == GTK_BASELINE_POSITION_TOP ? 0 : f->baseline_position == GTK_BASELINE_POSITION_CENTER ? 1 : 2;
        *mb = above + spare * by / 2;
        *nb = above_nat + spare_nat * by / 2;
    }
    g_free(sizes);
    g_free(list);
}

static void box_allocate(GtkLayoutManager *m, GtkWidget *w, int width, int height, int baseline) {
    GtkBoxLayoutFields *f = GTK_BOX_LAYOUT_P(m);
    BoxChild *list;
    int expanding, n = box_children(w, &list, f->orientation, &expanding);
    gboolean down = f->orientation == GTK_ORIENTATION_VERTICAL;
    GtkRequestedSize *sizes = g_new0(GtkRequestedSize, n + 1);
    box_share(f, w, list, n, expanding, down ? height : width, down ? width : height, sizes);
    if (!down && baseline < 0) {
        /* The one that they have in common. */
        int above = -1, below = 0;
        for (int i = 0; i < n; i++) {
            int a, b, ab, bb;
            GtkAlign v = gtk_widget_get_valign(list[i].widget);
            if (v != GTK_ALIGN_BASELINE_FILL && v != GTK_ALIGN_BASELINE_CENTER)
                continue;
            gtk_widget_measure(list[i].widget, GTK_ORIENTATION_VERTICAL, sizes[i].minimum_size, &a, &b, &ab, &bb);
            if (bb >= 0) {
                above = MAX(above, bb);
                below = MAX(below, b - bb);
            }
        }
        if (above >= 0) {
            int spare = MAX(0, height - above - below);
            baseline = above + (f->baseline_position == GTK_BASELINE_POSITION_TOP      ? 0
                                : f->baseline_position == GTK_BASELINE_POSITION_CENTER ? spare / 2
                                                                                       : spare);
        }
    }
    gboolean right = !down && gtk_widget_get_direction(w) == GTK_TEXT_DIR_RTL;
    int at = 0;
    for (int i = 0; i < n; i++) {
        int size = sizes[i].minimum_size;
        GtkAllocation a = down ? (GtkAllocation) {0, at, width, size}
                               : (GtkAllocation) {right ? width - at - size : at, 0, size, height};
        gtk_widget_size_allocate(list[i].widget, &a, down ? -1 : baseline);
        at += size + box_gap(f, w);
    }
    g_free(sizes);
    g_free(list);
}

void gtk_box_layout__class_init(GtkBoxLayoutClass *o) {
    GtkLayoutManagerClass *c = (GtkLayoutManagerClass *) o;
    c->get_request_mode = box_mode;
    c->measure = box_measure;
    c->allocate = box_allocate;
}
void gtk_box_layout__changed(GtkBoxLayout *l, int prop) {
    gtk_layout_manager_layout_changed(GTK_LAYOUT_MANAGER(l));
}

/* ---- Orientation ---- */

static void orientation_class(GtkWidget *w) {
    gboolean down = gtk_orientable_get_orientation(GTK_ORIENTABLE(w)) == GTK_ORIENTATION_VERTICAL;
    gtk_widget_remove_css_class(w, down ? "horizontal" : "vertical");
    gtk_widget_add_css_class(w, down ? "vertical" : "horizontal");
}
void kg_orientation_class(GtkWidget *w) {
    orientation_class(w);
}
GtkOrientation gtk_orientable_get_orientation(GtkOrientable *w) {
    GtkOrientation o;
    g_object_get(w, "orientation", &o, NULL);
    return o;
}
void gtk_orientable_set_orientation(GtkOrientable *w, GtkOrientation o) {
    g_object_set(w, "orientation", o, NULL);
}

/* ---- GtkBox ---- */

static GtkBoxLayout *box_layout(gpointer b) {
    return GTK_BOX_LAYOUT(gtk_widget_get_layout_manager(b));
}
void gtk_box__class_init(GtkBoxClass *c) {
    GTK_WIDGET_CLASS(c)->compute_expand = kg_children_expand;
    gtk_widget_class_set_layout_manager_type(GTK_WIDGET_CLASS(c), GTK_TYPE_BOX_LAYOUT);
    gtk_widget_class_set_css_name(GTK_WIDGET_CLASS(c), "box");
    gtk_widget_class_set_accessible_role(GTK_WIDGET_CLASS(c), GTK_ACCESSIBLE_ROLE_GENERIC);
}
void gtk_box__changed(GtkBox *b, int prop) {
    GtkBoxFields *f = GTK_BOX_P(b);
    GtkBoxLayout *l = W(b)->layout_manager ? box_layout(b) : NULL;
    if (!l) /* not yet */
        return;
    GtkBoxLayoutFields *to = GTK_BOX_LAYOUT_P(l);
    to->spacing = f->spacing;
    to->homogeneous = f->homogeneous;
    to->baseline_child = f->baseline_child;
    to->baseline_position = f->baseline_position;
    to->orientation = f->orientation;
    if (prop == P_GTK_BOX_ORIENTATION)
        orientation_class(GTK_WIDGET(b));
    gtk_widget_queue_resize(GTK_WIDGET(b));
}
static void box_constructed(gpointer b) {
    GTK_BOX_LAYOUT_P(box_layout(b))->baseline_child = -1;
    gtk_box__changed(b, P_GTK_BOX_ORIENTATION);
}
void gtk_box_append(GtkBox *b, GtkWidget *w) {
    g_return_if_fail(!W(w)->parent);
    gtk_widget_insert_before(w, GTK_WIDGET(b), NULL);
}
void gtk_box_prepend(GtkBox *b, GtkWidget *w) {
    g_return_if_fail(!W(w)->parent);
    gtk_widget_insert_after(w, GTK_WIDGET(b), NULL);
}
void gtk_box_insert_child_after(GtkBox *b, GtkWidget *w, GtkWidget *after) {
    gtk_widget_insert_after(w, GTK_WIDGET(b), after);
}
void gtk_box_reorder_child_after(GtkBox *b, GtkWidget *w, GtkWidget *after) {
    if (w != after)
        gtk_widget_insert_after(w, GTK_WIDGET(b), after);
}
void gtk_box_remove(GtkBox *b, GtkWidget *w) {
    g_return_if_fail(W(w)->parent == (GtkWidget *) b);
    gtk_widget_unparent(w);
}

/* ---- In a grid ---- */

typedef struct {
    int first, n, *min, *nat, *base, *size, *at;
    gboolean *expand;
    int each[2]; /* of lines that all have the same size: at least, and wanted */
} Lines;

static void child_place(GtkGridLayout *m, GtkWidget *c, gboolean down, int *at, int *span) {
    GtkGridLayoutChildFields *f =
        GTK_GRID_LAYOUT_CHILD_P(gtk_layout_manager_get_layout_child(GTK_LAYOUT_MANAGER(m), c));
    *at = down ? f->row : f->column;
    *span = MAX(1, down ? f->row_span : f->column_span);
}

static void free_lines(Lines *l) {
    g_free(l->min), g_free(l->nat), g_free(l->base), g_free(l->size), g_free(l->at), g_free(l->expand);
}

/* What the rows or columns need. If other is given, it says how much there is the other way. */
static Lines grid_lines(GtkGridLayout *m, GtkWidget *w, GtkOrientation o, Lines *other, int gap, int other_gap) {
    GtkGridLayoutFields *f = GTK_GRID_LAYOUT_P(m);
    gboolean down = o == GTK_ORIENTATION_VERTICAL;
    Lines l = {.first = G_MAXINT};
    int last = G_MININT, at, span;
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        if (!GTK_IS_NATIVE(c)) {
            child_place(m, c, down, &at, &span);
            l.first = MIN(l.first, at);
            last = MAX(last, at + span);
        }
    l.n = l.first == G_MAXINT ? 0 : last - l.first;
    if (!l.n)
        l.first = 0;
    l.min = g_new0(int, l.n + 1), l.nat = g_new0(int, l.n + 1), l.base = g_new0(int, l.n + 1);
    l.size = g_new0(int, l.n + 1), l.at = g_new0(int, l.n + 1), l.expand = g_new0(gboolean, l.n + 1);
    for (int i = 0; i < l.n; i++)
        l.base[i] = -1;
    /* First the ones in a single line, then what the wide ones need in addition. */
    for (int wide = 0; wide < 2; wide++)
        for (GtkWidget *c = W(w)->first; c; c = W(c)->next) {
            if (!gtk_widget_should_layout(c))
                continue;
            child_place(m, c, down, &at, &span);
            if ((span > 1) != wide)
                continue;
            int size = -1, min, nat, mb, nb;
            if (other) {
                int oat, ospan;
                child_place(m, c, !down, &oat, &ospan);
                oat -= other->first;
                size = other->at[oat + ospan - 1] + other->size[oat + ospan - 1] - other->at[oat];
            }
            gtk_widget_measure(c, o, size, &min, &nat, &mb, &nb);
            at -= l.first;
            gboolean expand = gtk_widget_compute_expand(c, o), any = FALSE;
            if (!wide) {
                l.expand[at] |= expand;
                if (down && mb >= 0 && gtk_widget_get_valign(c) >= GTK_ALIGN_BASELINE_FILL) {
                    /* Keep room below it for what others have there. */
                    int old = l.base[at];
                    if (old >= 0) {
                        int more = MAX(old, mb) - mb, below = MAX(old, mb) - old;
                        l.min[at] += below, l.nat[at] += below;
                        min += more, nat += more;
                    }
                    l.base[at] = MAX(old, mb);
                }
                l.min[at] = MAX(l.min[at], min);
                l.nat[at] = MAX(l.nat[at], nat);
                continue;
            }
            int have = gap * (span - 1), want = have, growing = 0;
            for (int i = at; i < at + span; i++) {
                have += l.min[i];
                want += l.nat[i];
                any |= l.expand[i];
                growing += l.expand[i];
            }
            if (expand && !any)
                for (int i = at; i < at + span; i++)
                    l.expand[i] = TRUE, growing++;
            for (int i = at, left = growing ? growing : span; i < at + span; i++)
                if (!growing || l.expand[i]) {
                    int a = MAX(0, min - have) / left, b = MAX(0, nat - want) / left;
                    l.min[i] += a, have += a;
                    l.nat[i] += b, want += b;
                    left--;
                }
        }
    gboolean same = down ? f->row_homogeneous : f->column_homogeneous;
    int most = 0, most_nat = 0;
    for (int i = 0; i < l.n; i++) {
        l.nat[i] = MAX(l.nat[i], l.min[i]);
        most = MAX(most, l.min[i]);
        most_nat = MAX(most_nat, l.nat[i]);
    }
    /* In lines of the same size, those of hidden widgets count for the size but get none of it. */
    l.each[0] = same ? most : 0, l.each[1] = same ? most_nat : 0;
    for (int i = 0; i < l.n && same; i++)
        if (l.nat[i] > 0 || l.expand[i])
            l.min[i] = most, l.nat[i] = most_nat, l.expand[i] = TRUE;
    return l;
}

/* Rows and columns without anything in them take no room, not even for the gap. */
static void grid_share(Lines *l, int size, int gap, gboolean same) {
    int sum = 0, gaps = 0, growing = 0;
    GtkRequestedSize *s = g_new0(GtkRequestedSize, l->n + 1);
    for (int i = 0; i < l->n; i++) {
        s[i] = (GtkRequestedSize) {NULL, l->min[i], l->nat[i]};
        sum += l->min[i];
        gaps += (l->nat[i] > 0 || l->expand[i]) ? gap : 0;
        growing += l->expand[i];
    }
    gaps = MAX(0, gaps - gap);
    if (same && l->n) {
        int used = 0, i = 0, room = MAX(0, size - gaps);
        for (int k = 0; k < l->n; k++)
            used += l->nat[k] > 0 || l->expand[k];
        for (int k = 0; k < l->n; k++)
            if (l->nat[k] > 0 || l->expand[k]) {
                s[k].minimum_size = room / used + (i < room % used);
                i++;
            }
    } else {
        int extra = gtk_distribute_natural_allocation(MAX(0, size - gaps - sum), l->n, s);
        for (int i = 0; i < l->n; i++)
            if (l->expand[i]) {
                int share = extra / growing--;
                s[i].minimum_size += share;
                extra -= share;
            }
    }
    int at = 0;
    for (int i = 0; i < l->n; i++) {
        l->at[i] = at;
        l->size[i] = MAX(0, s[i].minimum_size);
        if (l->nat[i] > 0 || l->expand[i])
            at += l->size[i] + gap;
    }
    g_free(s);
}

static int grid_gap(GtkGridLayoutFields *f, GtkWidget *w, gboolean down) {
    return (down ? f->row_spacing : f->column_spacing) + (int) kg_css(w)->gap[down];
}

static void grid_measure(GtkLayoutManager *m, GtkWidget *w, GtkOrientation o, int size, int *min, int *nat, int *mb, int *nb) {
    GtkGridLayoutFields *f = GTK_GRID_LAYOUT_P(m);
    gboolean down = o == GTK_ORIENTATION_VERTICAL;
    int gap = grid_gap(f, w, down), other_gap = grid_gap(f, w, !down);
    Lines other = {0}, l;
    if (size >= 0) {
        other = grid_lines(GTK_GRID_LAYOUT(m), w, !o, NULL, other_gap, gap);
        grid_share(&other, size, other_gap, down ? f->column_homogeneous : f->row_homogeneous);
    }
    l = grid_lines(GTK_GRID_LAYOUT(m), w, o, size >= 0 ? &other : NULL, gap, other_gap);
    *min = *nat = 0;
    int gaps = 0, base = f->baseline_row - l.first;
    for (int i = 0; i < l.n; i++) {
        if (down && i == base && l.base[i] >= 0) {
            *mb = *min + gaps + l.base[i];
            *nb = *nat + gaps + l.base[i];
        }
        *min += l.min[i];
        *nat += l.nat[i];
        gaps += (l.nat[i] > 0 || l.expand[i]) ? gap : 0;
    }
    if (down ? f->row_homogeneous : f->column_homogeneous)
        *min = l.each[0] * l.n, *nat = l.each[1] * l.n;
    *min += MAX(0, gaps - gap);
    *nat += MAX(0, gaps - gap);
    free_lines(&l);
    free_lines(&other);
}

static void grid_allocate(GtkLayoutManager *m, GtkWidget *w, int width, int height, int baseline) {
    GtkGridLayoutFields *f = GTK_GRID_LAYOUT_P(m);
    int gx = grid_gap(f, w, FALSE), gy = grid_gap(f, w, TRUE);
    Lines cols = grid_lines(GTK_GRID_LAYOUT(m), w, GTK_ORIENTATION_HORIZONTAL, NULL, gx, gy);
    grid_share(&cols, width, gx, f->column_homogeneous);
    Lines rows = grid_lines(GTK_GRID_LAYOUT(m), w, GTK_ORIENTATION_VERTICAL, &cols, gy, gx);
    grid_share(&rows, height, gy, f->row_homogeneous);
    gboolean right = gtk_widget_get_direction(w) == GTK_TEXT_DIR_RTL;
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next) {
        if (!gtk_widget_should_layout(c))
            continue;
        int x, y, wide, tall;
        child_place(GTK_GRID_LAYOUT(m), c, FALSE, &x, &wide);
        child_place(GTK_GRID_LAYOUT(m), c, TRUE, &y, &tall);
        x -= cols.first, y -= rows.first;
        GtkAllocation a = {cols.at[x], rows.at[y], 0, 0};
        a.width = cols.at[x + wide - 1] + cols.size[x + wide - 1] - a.x;
        a.height = rows.at[y + tall - 1] + rows.size[y + tall - 1] - a.y;
        if (right)
            a.x = width - a.x - a.width;
        int base = -1;
        if (tall == 1 && rows.base[y] >= 0)
            base = rows.base[y] + MAX(0, rows.size[y] - rows.nat[y]) / 2;
        gtk_widget_size_allocate(c, &a, base);
    }
    free_lines(&rows);
    free_lines(&cols);
}

void gtk_grid_layout__class_init(GtkGridLayoutClass *o) {
    GtkLayoutManagerClass *c = (GtkLayoutManagerClass *) o;
    c->get_request_mode = plain_mode;
    c->measure = grid_measure;
    c->allocate = grid_allocate;
    c->layout_child_type = GTK_TYPE_GRID_LAYOUT_CHILD;
}
void gtk_grid_layout__changed(GtkGridLayout *l, int prop) {
    gtk_layout_manager_layout_changed(GTK_LAYOUT_MANAGER(l));
}
void gtk_grid_layout_child__changed(GtkGridLayoutChild *c, int prop) {
    child_changed(c);
}
GtkBaselinePosition gtk_grid_layout_get_row_baseline_position(GtkGridLayout *l, int row) {
    return GTK_BASELINE_POSITION_CENTER;
}
void gtk_grid_layout_set_row_baseline_position(GtkGridLayout *l, int row, GtkBaselinePosition p) {}

/* ---- GtkGrid ---- */

static GtkGridLayoutChild *cell(gpointer grid, GtkWidget *w) {
    return GTK_GRID_LAYOUT_CHILD(gtk_layout_manager_get_layout_child(kg_layout_manager(grid), w));
}
void gtk_grid__class_init(GtkGridClass *c) {
    GTK_WIDGET_CLASS(c)->compute_expand = kg_children_expand;
    gtk_widget_class_set_layout_manager_type(GTK_WIDGET_CLASS(c), GTK_TYPE_GRID_LAYOUT);
    gtk_widget_class_set_css_name(GTK_WIDGET_CLASS(c), "grid");
    gtk_widget_class_set_accessible_role(GTK_WIDGET_CLASS(c), GTK_ACCESSIBLE_ROLE_GENERIC);
}
void gtk_grid__changed(GtkGrid *g, int prop) {
    if (!W(g)->layout_manager)
        return;
    GtkGridFields *f = GTK_GRID_P(g);
    GtkGridLayoutFields *to = GTK_GRID_LAYOUT_P(W(g)->layout_manager);
    to->row_spacing = f->row_spacing;
    to->column_spacing = f->column_spacing;
    to->row_homogeneous = f->row_homogeneous;
    to->column_homogeneous = f->column_homogeneous;
    to->baseline_row = f->baseline_row;
    if (prop == P_GTK_GRID_ORIENTATION)
        orientation_class(GTK_WIDGET(g));
    gtk_widget_queue_resize(GTK_WIDGET(g));
}
void gtk_grid_attach(GtkGrid *g, GtkWidget *w, int column, int row, int width, int height) {
    g_return_if_fail(!W(w)->parent);
    gtk_widget_set_parent(w, GTK_WIDGET(g));
    g_object_set(cell(g, w), "column", column, "row", row, "column-span", width, "row-span", height, NULL);
}
/* Where those go that nobody says a place for */
GtkPositionType kg_grid_next(GtkGrid *g) {
    return gtk_orientable_get_orientation(GTK_ORIENTABLE(g)) == GTK_ORIENTATION_VERTICAL ? GTK_POS_BOTTOM : GTK_POS_RIGHT;
}
void gtk_grid_attach_next_to(GtkGrid *g, GtkWidget *w, GtkWidget *next, GtkPositionType side, int width, int height) {
    int column = 0, row = 0;
    if (next) {
        GtkGridLayoutChildFields *f = GTK_GRID_LAYOUT_CHILD_P(cell(g, next));
        column = side == GTK_POS_LEFT ? f->column - width : side == GTK_POS_RIGHT ? f->column + f->column_span : f->column;
        row = side == GTK_POS_TOP ? f->row - height : side == GTK_POS_BOTTOM ? f->row + f->row_span : f->row;
    } else {
        /* After, or before, all that are there. */
        gboolean any = FALSE;
        for (GtkWidget *c = W(g)->first; c; c = W(c)->next) {
            GtkGridLayoutChildFields *f = GTK_GRID_LAYOUT_CHILD_P(cell(g, c));
            if (side == GTK_POS_RIGHT)
                column = any ? MAX(column, f->column + f->column_span) : f->column + f->column_span;
            else if (side == GTK_POS_LEFT)
                column = any ? MIN(column, f->column - width) : f->column - width;
            else if (side == GTK_POS_BOTTOM)
                row = any ? MAX(row, f->row + f->row_span) : f->row + f->row_span;
            else
                row = any ? MIN(row, f->row - height) : f->row - height;
            any = TRUE;
        }
    }
    gtk_grid_attach(g, w, column, row, width, height);
}
void gtk_grid_remove(GtkGrid *g, GtkWidget *w) {
    g_return_if_fail(W(w)->parent == (GtkWidget *) g);
    gtk_widget_unparent(w);
}
void gtk_grid_query_child(GtkGrid *g, GtkWidget *w, int *column, int *row, int *width, int *height) {
    GtkGridLayoutChildFields *f = GTK_GRID_LAYOUT_CHILD_P(cell(g, w));
    if (column)
        *column = f->column;
    if (row)
        *row = f->row;
    if (width)
        *width = f->column_span;
    if (height)
        *height = f->row_span;
}
GtkWidget *gtk_grid_get_child_at(GtkGrid *g, int column, int row) {
    for (GtkWidget *c = W(g)->first; c; c = W(c)->next) {
        GtkGridLayoutChildFields *f = GTK_GRID_LAYOUT_CHILD_P(cell(g, c));
        if (column >= f->column && column < f->column + f->column_span && row >= f->row && row < f->row + f->row_span)
            return c;
    }
    return NULL;
}
static void shift(GtkGrid *g, gboolean rows, int at, int by) {
    GtkWidget *next;
    for (GtkWidget *c = W(g)->first; c; c = next) {
        next = W(c)->next;
        GtkGridLayoutChild *l = cell(g, c);
        GtkGridLayoutChildFields *f = GTK_GRID_LAYOUT_CHILD_P(l);
        int from = rows ? f->row : f->column, span = rows ? f->row_span : f->column_span;
        const char *place = rows ? "row" : "column", *size = rows ? "row-span" : "column-span";
        if (by < 0 && from == at && span == 1)
            gtk_widget_unparent(c);
        else if (from > at || (by > 0 && from == at))
            g_object_set(l, place, from + by, NULL);
        else if (from + span > at)
            g_object_set(l, size, span + by, NULL);
    }
}
void gtk_grid_insert_row(GtkGrid *g, int at) {
    shift(g, TRUE, at, 1);
}
void gtk_grid_insert_column(GtkGrid *g, int at) {
    shift(g, FALSE, at, 1);
}
void gtk_grid_remove_row(GtkGrid *g, int at) {
    shift(g, TRUE, at, -1);
}
void gtk_grid_remove_column(GtkGrid *g, int at) {
    shift(g, FALSE, at, -1);
}
void gtk_grid_insert_next_to(GtkGrid *g, GtkWidget *w, GtkPositionType side) {
    GtkGridLayoutChildFields *f = GTK_GRID_LAYOUT_CHILD_P(cell(g, w));
    if (side == GTK_POS_LEFT || side == GTK_POS_RIGHT)
        gtk_grid_insert_column(g, side == GTK_POS_LEFT ? f->column : f->column + f->column_span);
    else
        gtk_grid_insert_row(g, side == GTK_POS_TOP ? f->row : f->row + f->row_span);
}
GtkBaselinePosition gtk_grid_get_row_baseline_position(GtkGrid *g, int row) {
    return GTK_BASELINE_POSITION_CENTER;
}
void gtk_grid_set_row_baseline_position(GtkGrid *g, int row, GtkBaselinePosition p) {}

/* ---- Something in the middle ---- */

#define CL(m) GTK_CENTER_LAYOUT_P(m)

static void center_measure(GtkLayoutManager *m, GtkWidget *w, GtkOrientation o, int size, int *min, int *nat, int *mb, int *nb) {
    GtkCenterLayoutFields *f = CL(m);
    GtkWidget *all[3] = {f->start, f->center, f->end};
    int nats[3] = {0}, likes[3] = {0}, gaps = -1;
    for (int i = 0; i < 3; i++)
        gaps += all[i] && gtk_widget_should_layout(all[i]);
    gaps = MAX(gaps, 0) * kg_css(w)->gap[f->orientation == GTK_ORIENTATION_VERTICAL];
    *min = *nat = 0;
    if (o != f->orientation && size >= 0) {
        GtkRequestedSize s[3] = {{0}};
        int sum = 0;
        for (int i = 0; i < 3; i++)
            if (all[i] && gtk_widget_should_layout(all[i])) {
                gtk_widget_measure(all[i], f->orientation, -1, &s[i].minimum_size, &s[i].natural_size, NULL, NULL);
                sum += s[i].minimum_size;
            }
        gtk_distribute_natural_allocation(MAX(0, size - gaps - sum), 3, s);
        for (int i = 0; i < 3; i++)
            nats[i] = s[i].minimum_size;
    }
    for (int i = 0; i < 3; i++) {
        if (!all[i] || !gtk_widget_should_layout(all[i]))
            continue;
        int a, b, ab, bb;
        gtk_widget_measure(all[i], o, o == f->orientation || size < 0 ? size : nats[i], &a, &b, &ab, &bb);
        if (o == f->orientation) {
            *min += a;
            likes[i] = b;
        } else {
            *min = MAX(*min, a);
            *nat = MAX(*nat, b);
            *mb = MAX(*mb, ab);
            *nb = MAX(*nb, bb);
        }
    }
    if (o == f->orientation) {
        /* As much on both sides, for the middle to be in the middle. */
        *min += gaps;
        *nat = gaps + likes[1] + (all[1] && gtk_widget_should_layout(all[1]) ? 2 * MAX(likes[0], likes[2]) : likes[0] + likes[2]);
    }
}

static void center_allocate(GtkLayoutManager *m, GtkWidget *w, int width, int height, int baseline) {
    GtkCenterLayoutFields *f = CL(m);
    GtkWidget *all[3] = {f->start, f->center, f->end};
    gboolean down = f->orientation == GTK_ORIENTATION_VERTICAL;
    gboolean right = !down && gtk_widget_get_direction(w) == GTK_TEXT_DIR_RTL;
    int size = down ? height : width, other = down ? width : height, sum = 0;
    GtkRequestedSize s[3] = {{0}};
    for (int i = 0; i < 3; i++)
        if (all[i] && gtk_widget_should_layout(all[i])) {
            gtk_widget_measure(all[i], f->orientation, other, &s[i].minimum_size, &s[i].natural_size, NULL, NULL);
            sum += s[i].minimum_size;
        } else {
            all[i] = NULL;
        }
    int gap = kg_css(w)->gap[down], first = all[0] ? gap : 0, last = all[2] ? gap : 0;
    int gaps = all[1] ? first + last : first && last ? gap : 0;
    int extra = MAX(0, size - gaps - sum);
    if (f->shrink_center_last && all[1]) {
        int more = MIN(extra, s[1].natural_size - s[1].minimum_size);
        s[1].minimum_size += more;
        extra -= more;
        s[1].natural_size = s[1].minimum_size;
    }
    extra = gtk_distribute_natural_allocation(extra, 3, s);
    int len[3] = {s[0].minimum_size, s[1].minimum_size, s[2].minimum_size}, at[3];
    if (all[1]) {
        if (gtk_widget_compute_expand(all[1], f->orientation))
            /* As much as it can get while it stays in the middle. */
            len[1] = MAX(len[1], size - 2 * MAX(len[0] + first, len[2] + last));
        at[1] = CLAMP((size - len[1]) / 2, len[0] + first, MAX(len[0] + first, size - len[2] - last - len[1]));
        if (all[0] && gtk_widget_compute_expand(all[0], f->orientation))
            len[0] = at[1] - first;
        if (all[2] && gtk_widget_compute_expand(all[2], f->orientation))
            len[2] = size - at[1] - len[1] - last;
    } else {
        at[1] = 0;
        gboolean a = all[0] && gtk_widget_compute_expand(all[0], f->orientation);
        gboolean b = all[2] && gtk_widget_compute_expand(all[2], f->orientation);
        if (a)
            len[0] += b ? extra / 2 : extra;
        if (b)
            len[2] += size - gaps - len[0] - len[2];
    }
    at[0] = 0;
    at[2] = size - len[2];
    for (int i = 0; i < 3; i++) {
        if (!all[i])
            continue;
        GtkAllocation a = down ? (GtkAllocation) {0, at[i], width, len[i]}
                               : (GtkAllocation) {right ? size - at[i] - len[i] : at[i], 0, len[i], height};
        gtk_widget_size_allocate(all[i], &a, down ? -1 : baseline);
    }
}

void gtk_center_layout__class_init(GtkCenterLayoutClass *o) {
    GtkLayoutManagerClass *c = (GtkLayoutManagerClass *) o;
    c->get_request_mode = plain_mode;
    c->measure = center_measure;
    c->allocate = center_allocate;
}
void gtk_center_layout__init(GtkCenterLayout *m) {
    CL(m)->base = GTK_BASELINE_POSITION_CENTER;
}
#define PART(name, type, field) \
    void gtk_center_layout_set_##name(GtkCenterLayout *m, type v) { \
        CL(m)->field = v; \
        gtk_layout_manager_layout_changed(GTK_LAYOUT_MANAGER(m)); \
    } \
    type gtk_center_layout_get_##name(GtkCenterLayout *m) { \
        return CL(m)->field; \
    }
PART(start_widget, GtkWidget *, start)
PART(center_widget, GtkWidget *, center)
PART(end_widget, GtkWidget *, end)
PART(orientation, GtkOrientation, orientation)
PART(baseline_position, GtkBaselinePosition, base)

void gtk_center_box__class_init(GtkWidgetClass *c) {
    gtk_widget_class_set_layout_manager_type(GTK_WIDGET_CLASS(c), GTK_TYPE_CENTER_LAYOUT);
    gtk_widget_class_set_css_name(GTK_WIDGET_CLASS(c), "box");
}
void gtk_center_box__changed(GtkCenterBox *b, int prop) {
    GtkCenterBoxFields *f = GTK_CENTER_BOX_P(b);
    if (!W(b)->layout_manager)
        return;
    GtkCenterLayoutFields *to = CL(W(b)->layout_manager);
    to->start = f->start_widget;
    to->center = f->center_widget;
    to->end = f->end_widget;
    to->orientation = f->orientation;
    to->base = f->baseline_position;
    to->shrink_center_last = f->shrink_center_last;
    /* That is also the way of the keyboard. */
    GtkWidget *me = GTK_WIDGET(b);
    if (f->start_widget && W(f->start_widget)->parent == me && W(me)->first != f->start_widget)
        gtk_widget_insert_after(f->start_widget, me, NULL);
    if (f->end_widget && W(f->end_widget)->parent == me && W(me)->last != f->end_widget)
        gtk_widget_insert_before(f->end_widget, me, NULL);
    gtk_widget_queue_resize(GTK_WIDGET(b));
}

/* ---- On top of each other ---- */

static gboolean measured(GtkLayoutManager *m, GtkWidget *w, GtkWidget *c) {
    GtkWidget *main = GTK_IS_OVERLAY(w) ? GTK_OVERLAY_P(w)->child : W(w)->first;
    return c == main || GTK_OVERLAY_LAYOUT_CHILD_P(gtk_layout_manager_get_layout_child(m, c))->measure;
}
static void overlay_measure(GtkLayoutManager *m, GtkWidget *w, GtkOrientation o, int size, int *min, int *nat, int *mb, int *nb) {
    *min = *nat = 0;
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next) {
        if (!gtk_widget_should_layout(c) || !measured(m, w, c))
            continue;
        int a, b, ab, bb;
        gtk_widget_measure(c, o, size, &a, &b, &ab, &bb);
        *min = MAX(*min, a);
        *nat = MAX(*nat, b);
        *mb = MAX(*mb, ab);
        *nb = MAX(*nb, bb);
    }
}
static void overlay_allocate(GtkLayoutManager *m, GtkWidget *w, int width, int height, int baseline) {
    GtkWidget *main = GTK_IS_OVERLAY(w) ? GTK_OVERLAY_P(w)->child : W(w)->first;
    if (main && gtk_widget_should_layout(main))
        gtk_widget_allocate(main, width, height, baseline, NULL);
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next) {
        if (c == main || !gtk_widget_should_layout(c))
            continue;
        GtkAllocation a;
        gboolean placed = FALSE;
        if (GTK_IS_OVERLAY(w))
            g_signal_emit_by_name(w, "get-child-position", c, &a, &placed);
        if (!placed)
            a = (GtkAllocation) {0, 0, MAX(width, kg_measure(c, GTK_ORIENTATION_HORIZONTAL, -1, FALSE)),
                                 MAX(height, kg_measure(c, GTK_ORIENTATION_VERTICAL, width, FALSE))};
        /* How it looks can depend on the edges it is at. */
        if (GTK_IS_OVERLAY(w)) {
            GtkAlign x = gtk_widget_get_halign(c), y = gtk_widget_get_valign(c);
            gboolean back = gtk_widget_get_direction(c) == GTK_TEXT_DIR_RTL;
            kg_class_if(c, "left", x == (back ? GTK_ALIGN_END : GTK_ALIGN_START));
            kg_class_if(c, "right", x == (back ? GTK_ALIGN_START : GTK_ALIGN_END));
            kg_class_if(c, "top", y == GTK_ALIGN_START);
            kg_class_if(c, "bottom", y == GTK_ALIGN_END);
        }
        gtk_widget_size_allocate(c, &a, -1);
    }
}
void gtk_overlay_layout__class_init(GtkOverlayLayoutClass *o) {
    GtkLayoutManagerClass *c = (GtkLayoutManagerClass *) o;
    c->get_request_mode = plain_mode;
    c->measure = overlay_measure;
    c->allocate = overlay_allocate;
    c->layout_child_type = GTK_TYPE_OVERLAY_LAYOUT_CHILD;
}
void gtk_overlay_layout_child__changed(GtkOverlayLayoutChild *c, int prop) {
    child_changed(c);
}

static GtkOverlayLayoutChild *over(GtkOverlay *o, GtkWidget *w) {
    return GTK_OVERLAY_LAYOUT_CHILD(gtk_layout_manager_get_layout_child(W(o)->layout_manager, w));
}
static void overlay_expand(GtkWidget *w, gboolean *h, gboolean *v) {
    GtkWidget *c = GTK_OVERLAY_P(w)->child;
    *h = c && gtk_widget_compute_expand(c, GTK_ORIENTATION_HORIZONTAL);
    *v = c && gtk_widget_compute_expand(c, GTK_ORIENTATION_VERTICAL);
}
void gtk_overlay__class_init(GtkWidgetClass *c) {
    GTK_WIDGET_CLASS(c)->compute_expand = overlay_expand;
    gtk_widget_class_set_layout_manager_type(GTK_WIDGET_CLASS(c), GTK_TYPE_OVERLAY_LAYOUT);
    gtk_widget_class_set_css_name(GTK_WIDGET_CLASS(c), "overlay");
}
void gtk_overlay__changed(GtkOverlay *o, int prop) {
    /* What is below everything else comes first. */
    GtkWidget *c = GTK_OVERLAY_P(o)->child;
    if (c && W(c)->parent == (GtkWidget *) o)
        gtk_widget_insert_after(c, GTK_WIDGET(o), NULL);
}
void gtk_overlay_add_overlay(GtkOverlay *o, GtkWidget *w) {
    gtk_widget_insert_before(w, GTK_WIDGET(o), NULL);
}
void gtk_overlay_remove_overlay(GtkOverlay *o, GtkWidget *w) {
    if (W(w)->parent == (GtkWidget *) o)
        gtk_widget_unparent(w);
}
void gtk_overlay_set_measure_overlay(GtkOverlay *o, GtkWidget *w, gboolean on) {
    gtk_overlay_layout_child_set_measure(over(o, w), on);
}
gboolean gtk_overlay_get_measure_overlay(GtkOverlay *o, GtkWidget *w) {
    return gtk_overlay_layout_child_get_measure(over(o, w));
}
void gtk_overlay_set_clip_overlay(GtkOverlay *o, GtkWidget *w, gboolean on) {
    gtk_overlay_layout_child_set_clip_overlay(over(o, w), on);
}
gboolean gtk_overlay_get_clip_overlay(GtkOverlay *o, GtkWidget *w) {
    return gtk_overlay_layout_child_get_clip_overlay(over(o, w));
}

/* ---- Where the app says ---- */

static void fixed_measure(GtkLayoutManager *m, GtkWidget *w, GtkOrientation o, int size, int *min, int *nat, int *mb, int *nb) {
    *min = *nat = 0;
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next) {
        if (!gtk_widget_should_layout(c))
            continue;
        int a, b;
        float x = 0, y = 0;
        GskTransform *t = gtk_fixed_layout_child_get_transform(
            GTK_FIXED_LAYOUT_CHILD(gtk_layout_manager_get_layout_child(m, c)));
        if (t && gsk_transform_get_category(t) >= GSK_TRANSFORM_CATEGORY_2D_TRANSLATE)
            gsk_transform_to_translate(t, &x, &y);
        gtk_widget_measure(c, o, -1, &a, &b, NULL, NULL);
        int at = o == GTK_ORIENTATION_VERTICAL ? y : x;
        *min = MAX(*min, a + at);
        *nat = MAX(*nat, b + at);
    }
}
static void fixed_allocate(GtkLayoutManager *m, GtkWidget *w, int width, int height, int baseline) {
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next) {
        if (!gtk_widget_should_layout(c))
            continue;
        GtkRequisition size;
        GskTransform *t = gtk_fixed_layout_child_get_transform(
            GTK_FIXED_LAYOUT_CHILD(gtk_layout_manager_get_layout_child(m, c)));
        gtk_widget_get_preferred_size(c, &size, NULL);
        gtk_widget_allocate(c, size.width, size.height, -1, t ? gsk_transform_ref(t) : NULL);
    }
}
void gtk_fixed_layout__class_init(GtkFixedLayoutClass *o) {
    GtkLayoutManagerClass *c = (GtkLayoutManagerClass *) o;
    c->measure = fixed_measure;
    c->allocate = fixed_allocate;
    c->layout_child_type = GTK_TYPE_FIXED_LAYOUT_CHILD;
}
void gtk_fixed_layout_child__changed(GtkFixedLayoutChild *c, int prop) {
    child_changed(c);
}
void gtk_fixed__class_init(GtkFixedClass *c) {
    GTK_WIDGET_CLASS(c)->compute_expand = kg_children_expand;
    gtk_widget_class_set_layout_manager_type(GTK_WIDGET_CLASS(c), GTK_TYPE_FIXED_LAYOUT);
}
void gtk_fixed__init(GtkFixed *f) {
    gtk_widget_set_overflow(GTK_WIDGET(f), GTK_OVERFLOW_HIDDEN);
}
static GtkFixedLayoutChild *fixed(GtkFixed *f, GtkWidget *w) {
    return GTK_FIXED_LAYOUT_CHILD(gtk_layout_manager_get_layout_child(W(f)->layout_manager, w));
}
void gtk_fixed_move(GtkFixed *f, GtkWidget *w, double x, double y) {
    GskTransform *t = gsk_transform_translate(NULL, &GRAPHENE_POINT_INIT(x, y));
    gtk_fixed_layout_child_set_transform(fixed(f, w), t);
    gsk_transform_unref(t);
}
void gtk_fixed_put(GtkFixed *f, GtkWidget *w, double x, double y) {
    gtk_widget_set_parent(w, GTK_WIDGET(f));
    gtk_fixed_move(f, w, x, y);
}
void gtk_fixed_remove(GtkFixed *f, GtkWidget *w) {
    if (W(w)->parent == (GtkWidget *) f)
        gtk_widget_unparent(w);
}
void gtk_fixed_get_child_position(GtkFixed *f, GtkWidget *w, double *x, double *y) {
    float a = 0, b = 0;
    GskTransform *t = gtk_fixed_layout_child_get_transform(fixed(f, w));
    if (t)
        gsk_transform_to_translate(t, &a, &b);
    if (x)
        *x = a;
    if (y)
        *y = b;
}
void gtk_fixed_set_child_transform(GtkFixed *f, GtkWidget *w, GskTransform *t) {
    gtk_fixed_layout_child_set_transform(fixed(f, w), t);
}
GskTransform *gtk_fixed_get_child_transform(GtkFixed *f, GtkWidget *w) {
    return gtk_fixed_layout_child_get_transform(fixed(f, w));
}

/* ---- Done by the app ---- */

static GtkSizeRequestMode custom_mode(GtkLayoutManager *m, GtkWidget *w) {
    GtkCustomLayoutFields *f = GTK_CUSTOM_LAYOUT_P(m);
    return f->mode ? f->mode(w) : GTK_SIZE_REQUEST_CONSTANT_SIZE;
}
static void custom_measure(GtkLayoutManager *m, GtkWidget *w, GtkOrientation o, int size, int *min, int *nat, int *mb, int *nb) {
    GTK_CUSTOM_LAYOUT_P(m)->measure(w, o, size, min, nat, mb, nb);
}
static void custom_allocate(GtkLayoutManager *m, GtkWidget *w, int width, int height, int baseline) {
    GTK_CUSTOM_LAYOUT_P(m)->allocate(w, width, height, baseline);
}
void gtk_custom_layout__class_init(GtkCustomLayoutClass *o) {
    GtkLayoutManagerClass *c = (GtkLayoutManagerClass *) o;
    c->get_request_mode = custom_mode;
    c->measure = custom_measure;
    c->allocate = custom_allocate;
}
GtkLayoutManager *gtk_custom_layout_new(GtkCustomRequestModeFunc mode, GtkCustomMeasureFunc measure,
                                        GtkCustomAllocateFunc allocate) {
    GtkLayoutManager *m = g_object_new(GTK_TYPE_CUSTOM_LAYOUT, NULL);
    GtkCustomLayoutFields *f = GTK_CUSTOM_LAYOUT_P(m);
    f->mode = mode;
    f->measure = measure;
    f->allocate = allocate;
    return m;
}

/* A widget has its layout manager only when it is complete, and may have got properties before. */
void kg_layout_ready(GtkWidget *w) {
    if (GTK_IS_BOX(w))
        box_constructed(w);
    else if (GTK_IS_GRID(w))
        gtk_grid__changed((GtkGrid *) w, P_GTK_GRID_ORIENTATION);
    else if (GTK_IS_CENTER_BOX(w))
        gtk_center_box__changed((GtkCenterBox *) w, P_GTK_CENTER_BOX_ORIENTATION);
}
