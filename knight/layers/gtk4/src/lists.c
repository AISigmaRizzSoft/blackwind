/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* GtkListBox and GtkFlowBox: rows that can be picked. Which ones there are, and in
 * what order, is what the tree of widgets says; there is no other list to keep. */
#include "internal.h"
#include <gdk/gdkkeysyms.h>
#include <string.h>

#define ACROSS GTK_ORIENTATION_HORIZONTAL
#define DOWN GTK_ORIENTATION_VERTICAL
#define L(b) GTK_LIST_BOX_P(b)
#define X(b) GTK_FLOW_BOX_P(b)
#define R(r) GTK_LIST_BOX_ROW_P(r)

/* The fields both have, which come first in each */
typedef struct {
    KG_ROWS_FIELDS
} Rows;
static Rows *rows_of(gpointer b) {
    return GTK_IS_LIST_BOX(b) ? (Rows *) &L(b)->cursor : (Rows *) &X(b)->cursor;
}
static gboolean is_row(GtkWidget *w) {
    return GTK_IS_LIST_BOX_ROW(w) || GTK_IS_FLOW_BOX_CHILD(w);
}
static gboolean shown(GtkWidget *r) {
    return W(r)->visible && !W(r)->unshown;
}
static GtkWidget *next_row(GtkWidget *b, GtkWidget *r, int by, gboolean only_shown) {
    for (r = r ? by > 0 ? W(r)->next : W(r)->prev : by > 0 ? W(b)->first : W(b)->last; r; r = by > 0 ? W(r)->next : W(r)->prev)
        if (is_row(r) && (!only_shown || shown(r)))
            return r;
    return NULL;
}
#define EACH(r, b) GtkWidget *r = next_row(GTK_WIDGET(b), NULL, 1, FALSE); r; r = next_row(GTK_WIDGET(b), r, 1, FALSE)
static GtkWidget *nth_row(gpointer b, int n) {
    if (n >= 0)
        for (EACH(r, b))
            if (!n--)
                return r;
    return NULL;
}
static int index_of(GtkWidget *r) {
    int n = 0;
    if (!W(r)->parent)
        return -1;
    while ((r = next_row(NULL, r, -1, FALSE)))
        n++;
    return n;
}
static GtkWidget *box_of(gpointer r) {
    GtkWidget *b = W(r)->parent;
    return b && (GTK_IS_LIST_BOX(b) || GTK_IS_FLOW_BOX(b)) ? b : NULL;
}

/* ---- Picking ---- */

static gboolean picked(GtkWidget *r) {
    return (gtk_widget_get_state_flags(r) & GTK_STATE_FLAG_SELECTED) != 0;
}
static GtkSelectionMode mode_of(GtkWidget *b) {
    return GTK_IS_LIST_BOX(b) ? L(b)->selection_mode : X(b)->selection_mode;
}
static gboolean pick(GtkWidget *r, gboolean on) {
    if (picked(r) == on || (on && GTK_IS_LIST_BOX_ROW(r) && !R(r)->selectable))
        return FALSE;
    kg_state(r, GTK_STATE_FLAG_SELECTED, on);
    return TRUE;
}
static gboolean pick_none(GtkWidget *b, GtkWidget *but) {
    gboolean other = FALSE;
    for (EACH(r, b))
        if (r != but)
            other |= pick(r, FALSE);
    return other;
}
static GtkWidget *first_picked(gpointer b) {
    for (EACH(r, b))
        if (picked(r))
            return r;
    return NULL;
}
static void say_picked(GtkWidget *b) {
    if (GTK_IS_LIST_BOX(b)) {
        g_signal_emit_by_name(b, "row-selected", first_picked(b));
        g_signal_emit_by_name(b, "selected-rows-changed");
    } else {
        g_signal_emit_by_name(b, "selected-children-changed");
    }
}
static void pick_range(GtkWidget *b, GtkWidget *from, GtkWidget *to, gboolean *other) {
    int a = index_of(from), c = index_of(to), i = 0;
    for (EACH(r, b)) {
        if (i >= MIN(a, c) && i <= MAX(a, c) && shown(r))
            *other |= pick(r, TRUE);
        i++;
    }
}
static void update_picked(GtkWidget *b, GtkWidget *r, gboolean modify, gboolean extend) {
    Rows *f = rows_of(b);
    gboolean other = FALSE, was = picked(r);
    GtkSelectionMode mode = mode_of(b);
    if (mode == GTK_SELECTION_NONE || (GTK_IS_LIST_BOX_ROW(r) && !R(r)->selectable))
        return;
    if (mode != GTK_SELECTION_MULTIPLE) {
        other = pick_none(b, r);
        other |= pick(r, mode == GTK_SELECTION_BROWSE || !modify || !was);
        f->anchor = r;
    } else if (extend) {
        if (!f->anchor)
            f->anchor = r;
        if (!modify)
            other = pick_none(b, NULL);
        pick_range(b, f->anchor, r, &other);
    } else {
        if (!modify)
            other = pick_none(b, r);
        other |= pick(r, modify ? !was : TRUE);
        f->anchor = r;
    }
    if (other)
        say_picked(b);
}
static void set_cursor(GtkWidget *b, GtkWidget *r, gboolean focus) {
    rows_of(b)->cursor = r;
    if (focus && r)
        gtk_widget_grab_focus(r);
}
static void use_row(GtkWidget *b, GtkWidget *r) {
    if (GTK_IS_LIST_BOX(b)) {
        if (!R(r)->activatable)
            return;
        g_object_ref(r);
        if (R(r)->action_name)
            kg_actionable_activate(r);
        g_signal_emit_by_name(b, "row-activated", r);
        g_object_unref(r);
    } else {
        g_signal_emit_by_name(b, "child-activated", r);
    }
}
static void pick_and_use(GtkWidget *b, GtkWidget *r, gboolean focus) {
    if (!r)
        return;
    g_object_ref(b);
    set_cursor(b, r, focus);
    update_picked(b, r, FALSE, FALSE);
    if (W(r)->parent == b)
        use_row(b, r);
    g_object_unref(b);
}

/* ---- Pointer and keys ---- */

static GtkWidget *row_at(GtkWidget *b, double x, double y) {
    for (EACH(r, b)) {
        graphene_rect_t at;
        if (shown(r) && gtk_widget_compute_bounds(r, b, &at) &&
            graphene_rect_contains_point(&at, &GRAPHENE_POINT_INIT(x, y)))
            return r;
    }
    return NULL;
}
static gboolean one_click(GtkWidget *b) {
    return GTK_IS_LIST_BOX(b) ? L(b)->activate_on_single_click : X(b)->activate_on_single_click;
}
static void let_go(GtkWidget *b) {
    Rows *f = rows_of(b);
    if (f->pressed)
        kg_state(f->pressed, GTK_STATE_FLAG_ACTIVE, FALSE);
    f->pressed = NULL;
}
static void row_pressed(GtkGestureClick *g, int n, double x, double y, GtkWidget *b) {
    GtkWidget *r = row_at(b, x, y);
    let_go(b);
    if (!r || !gtk_widget_is_sensitive(r))
        return;
    rows_of(b)->pressed = r;
    kg_state(r, GTK_STATE_FLAG_ACTIVE, TRUE);
    if (n == 2 && !one_click(b)) {
        gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
        use_row(b, r);
    }
}
static void row_released(GtkGestureClick *g, int n, double x, double y, GtkWidget *b) {
    GtkWidget *r = row_at(b, x, y), *was = rows_of(b)->pressed;
    GdkModifierType m = gtk_event_controller_get_current_event_state(GTK_EVENT_CONTROLLER(g));
    g_object_ref(b);
    let_go(b);
    if (r && r == was) {
        gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
        gboolean modify = (m & GDK_CONTROL_MASK) != 0, extend = (m & GDK_SHIFT_MASK) != 0;
        if (one_click(b) && !modify && !extend) {
            pick_and_use(b, r, TRUE);
        } else {
            set_cursor(b, r, TRUE);
            update_picked(b, r, modify, extend);
        }
    }
    g_object_unref(b);
}

static int columns_of(GtkWidget *b) {
    /* As many as there are in the first line */
    GtkWidget *a = next_row(b, NULL, 1, TRUE);
    int n = 0;
    graphene_rect_t first, r;
    if (!a || !gtk_widget_compute_bounds(a, b, &first))
        return 1;
    for (GtkWidget *c = a; c; c = next_row(b, c, 1, TRUE), n++)
        if (!gtk_widget_compute_bounds(c, b, &r) ||
            (X(b)->orientation == ACROSS ? r.origin.y != first.origin.y : r.origin.x != first.origin.x))
            break;
    return MAX(n, 1);
}
static GtkWidget *step(GtkWidget *b, GtkWidget *from, int by) {
    GtkWidget *r = from;
    while (by && r) {
        GtkWidget *to = next_row(b, r, by, TRUE);
        if (!to)
            return GTK_IS_LIST_BOX(b) || r == from ? r : from;
        r = to;
        by += by > 0 ? -1 : 1;
    }
    return r;
}
static gboolean move_cursor(GtkWidget *b, GtkMovementStep s, int count, gboolean extend, gboolean modify, gpointer data) {
    GtkWidget *now = rows_of(b)->cursor, *to = NULL;
    gboolean flow = GTK_IS_FLOW_BOX(b), side = flow && X(b)->orientation == DOWN;
    if (!now)
        now = next_row(b, NULL, 1, TRUE);
    if (!now)
        return FALSE;
    switch (s) {
        case GTK_MOVEMENT_BUFFER_ENDS:
            to = next_row(b, NULL, count < 0 ? 1 : -1, TRUE);
            break;
        case GTK_MOVEMENT_DISPLAY_LINES:
            to = step(b, now, count * (flow && !side ? columns_of(b) : 1));
            break;
        case GTK_MOVEMENT_VISUAL_POSITIONS:
            to = flow ? step(b, now, count * (side ? columns_of(b) : 1)) : NULL;
            break;
        case GTK_MOVEMENT_PAGES: {
            int height = MAX(gtk_widget_get_height(now), 1), seen = 300;
            GtkWidget *view = gtk_widget_get_ancestor(b, GTK_TYPE_SCROLLED_WINDOW);
            if (view)
                seen = gtk_widget_get_height(view);
            to = step(b, now, count * MAX(1, seen / height) * (flow ? columns_of(b) : 1));
            break;
        }
        default:
            break;
    }
    if (!to || to == rows_of(b)->cursor) {
        GtkDirectionType d = s == GTK_MOVEMENT_VISUAL_POSITIONS ? count < 0 ? GTK_DIR_LEFT : GTK_DIR_RIGHT
                                                                 : count < 0 ? GTK_DIR_UP : GTK_DIR_DOWN;
        if (s == GTK_MOVEMENT_PAGES || s == GTK_MOVEMENT_BUFFER_ENDS)
            return TRUE;
        if (!gtk_widget_keynav_failed(b, d)) {
            GtkRoot *top = W(b)->root;
            return top && gtk_widget_child_focus(GTK_WIDGET(top), count < 0 ? GTK_DIR_TAB_BACKWARD : GTK_DIR_TAB_FORWARD);
        }
        return TRUE;
    }
    set_cursor(b, to, TRUE);
    if (!modify)
        update_picked(b, to, FALSE, extend);
    return TRUE;
}
static void cursor_used(GtkWidget *b) {
    pick_and_use(b, rows_of(b)->cursor, TRUE);
}
static void cursor_toggled(GtkWidget *b) {
    GtkWidget *r = rows_of(b)->cursor;
    if (!r)
        return;
    if (mode_of(b) == GTK_SELECTION_MULTIPLE || picked(r))
        update_picked(b, r, TRUE, FALSE);
    else
        pick_and_use(b, r, TRUE);
}
static void all_picked(GtkWidget *b) {
    gboolean other = FALSE;
    if (mode_of(b) != GTK_SELECTION_MULTIPLE)
        return;
    for (EACH(r, b))
        if (shown(r))
            other |= pick(r, TRUE);
    if (other)
        say_picked(b);
}
static void none_picked(GtkWidget *b) {
    if (mode_of(b) != GTK_SELECTION_BROWSE && pick_none(b, NULL))
        say_picked(b);
}
static void bind_move(GtkWidgetClass *c, guint a, guint b, GtkMovementStep s, int n) {
    for (int k = 0; k < 2; k++)
        for (int i = 0; i < 4; i++)
            gtk_widget_class_add_binding_signal(c, k ? b : a, (i & 1 ? GDK_SHIFT_MASK : 0) | (i & 2 ? GDK_CONTROL_MASK : 0),
                                                "move-cursor", "(iibb)", s, n, i & 1, i & 2);
}
static void override(GtkWidgetClass *c, const char *signal, gpointer f) {
    guint id = g_signal_lookup(signal, G_TYPE_FROM_CLASS(c));
    g_signal_override_class_closure(id, G_TYPE_FROM_CLASS(c), g_cclosure_new(G_CALLBACK(f), NULL, NULL));
}

/* Into the rows from outside goes to the one that is picked, and Tab leaves them all. */
static gboolean rows_focus(GtkWidget *b, GtkDirectionType d) {
    GtkWidget *in = W(b)->focus_child;
    if (in) {
        if (gtk_widget_child_focus(in, d))
            return TRUE;
        if (d == GTK_DIR_TAB_FORWARD || d == GTK_DIR_TAB_BACKWARD)
            return FALSE;
        int by = d == GTK_DIR_UP || d == GTK_DIR_LEFT ? -1 : 1;
        if (GTK_IS_LIST_BOX(b) && (d == GTK_DIR_LEFT || d == GTK_DIR_RIGHT))
            return FALSE;
        for (GtkWidget *r = next_row(b, in, by, TRUE); r; r = next_row(b, r, by, TRUE))
            if (gtk_widget_child_focus(r, d))
                return TRUE;
        return FALSE;
    }
    gboolean back = d == GTK_DIR_UP || d == GTK_DIR_TAB_BACKWARD;
    GtkWidget *r = first_picked(b);
    if (r && shown(r) && gtk_widget_child_focus(r, d))
        return TRUE;
    for (r = next_row(b, NULL, back ? -1 : 1, TRUE); r; r = next_row(b, r, back ? -1 : 1, TRUE))
        if (gtk_widget_child_focus(r, d))
            return TRUE;
    return FALSE;
}
/* A row is one place, and what is in it comes after that. */
static gboolean row_focus(GtkWidget *r, GtkDirectionType d) {
    GtkWidget *child = W(r)->first, *in = W(r)->focus_child;
    gboolean me = gtk_widget_is_focus(r), can = gtk_widget_get_focusable(r);
    if (in && gtk_widget_child_focus(in, d))
        return TRUE;
    if (me)
        return (d == GTK_DIR_TAB_FORWARD || d == GTK_DIR_RIGHT) && child && gtk_widget_child_focus(child, d);
    if (in)
        return (d == GTK_DIR_TAB_BACKWARD || d == GTK_DIR_LEFT) && can && gtk_widget_grab_focus(r);
    if (can && gtk_widget_grab_focus(r)) {
        GtkWidget *b = box_of(r);
        if (b) {
            rows_of(b)->cursor = r;
            update_picked(b, r, FALSE, FALSE);
        }
        return TRUE;
    }
    return child && gtk_widget_child_focus(child, d);
}
static void row_use(GtkWidget *r) {
    GtkWidget *b = box_of(r);
    if (b)
        pick_and_use(b, r, TRUE);
}
static gboolean row_grab(GtkWidget *r) {
    GtkWidget *b = box_of(r);
    if (b)
        rows_of(b)->cursor = r;
    return GTK_WIDGET_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->grab_focus(r);
}

/* ---- What is in it ---- */

typedef int (*Compare)(GtkWidget *, GtkWidget *, gpointer);
typedef gboolean (*Wanted)(GtkWidget *, gpointer);
typedef GtkWidget *(*Make)(gpointer, gpointer);

static void update_heads(GtkListBox *b) {
    GtkWidget *before = NULL, *me = GTK_WIDGET(b);
    if (!L(b)->head || L(b)->heading)
        return;
    L(b)->heading = TRUE;
    for (EACH(r, me)) {
        if (shown(r)) {
            L(b)->head(GTK_LIST_BOX_ROW(r), before ? GTK_LIST_BOX_ROW(before) : NULL, L(b)->head_data);
            before = r;
        }
        if (R(r)->header)
            gtk_widget_set_child_visible(R(r)->header, shown(r));
    }
    L(b)->heading = FALSE;
}
static void rows_changed(GtkWidget *b) {
    if (GTK_IS_LIST_BOX(b)) {
        update_heads(GTK_LIST_BOX(b));
        if (L(b)->placeholder)
            gtk_widget_set_child_visible(L(b)->placeholder, !next_row(b, NULL, 1, TRUE));
    }
    gtk_widget_queue_resize(b);
}
static void filter_row(GtkWidget *b, GtkWidget *r) {
    Rows *f = rows_of(b);
    gtk_widget_set_child_visible(r, !f->filter || ((Wanted) f->filter)(r, f->filter_data));
}
static void row_visibility(GtkWidget *r, GParamSpec *p, gpointer data) {
    GtkWidget *b = box_of(r);
    if (b)
        rows_changed(b);
}
static void insert_row(GtkWidget *b, GtkWidget *w, int at) {
    Rows *f = rows_of(b);
    GtkWidget *r = w, *after = NULL;
    if (!is_row(w)) {
        r = GTK_IS_LIST_BOX(b) ? gtk_list_box_row_new() : gtk_flow_box_child_new();
        if (GTK_IS_LIST_BOX(b))
            gtk_list_box_row_set_child(GTK_LIST_BOX_ROW(r), w);
        else
            gtk_flow_box_child_set_child(GTK_FLOW_BOX_CHILD(r), w);
    }
    if (f->sort) {
        for (after = next_row(b, NULL, -1, FALSE); after; after = next_row(b, after, -1, FALSE))
            if (((Compare) f->sort)(after, r, f->sort_data) <= 0)
                break;
    } else {
        after = at < 0 ? NULL : at > 0 ? nth_row(b, at - 1) : NULL;
        if (at < 0 || (at > 0 && !after))
            after = next_row(b, NULL, -1, FALSE);
    }
    gtk_widget_insert_after(r, b, after);
    g_signal_connect(r, "notify::visible", G_CALLBACK(row_visibility), NULL);
    filter_row(b, r);
    rows_changed(b);
}
static void drop_header(GtkWidget *r) {
    GtkWidget *h = GTK_IS_LIST_BOX_ROW(r) ? R(r)->header : NULL;
    if (h) {
        R(r)->header = NULL;
        gtk_widget_unparent(h);
        g_object_unref(h);
    }
}
static void take_row(GtkWidget *b, GtkWidget *r) {
    Rows *f = rows_of(b);
    gboolean was = picked(r);
    g_signal_handlers_disconnect_by_func(r, row_visibility, NULL);
    if (f->pressed == r)
        let_go(b);
    if (f->cursor == r)
        f->cursor = NULL;
    if (f->anchor == r)
        f->anchor = NULL;
    if (was)
        kg_state(r, GTK_STATE_FLAG_SELECTED, FALSE);
    drop_header(r);
    gtk_widget_unparent(r);
    if (was && !gtk_widget_in_destruction(b))
        say_picked(b);
    rows_changed(b);
}
static void remove_row(GtkWidget *b, GtkWidget *w) {
    GtkWidget *r = w;
    if (GTK_IS_LIST_BOX(b) && w == L(b)->placeholder) {
        gtk_list_box_set_placeholder(GTK_LIST_BOX(b), NULL);
        return;
    }
    if (!is_row(r) && W(w)->parent && W(W(w)->parent)->parent == b)
        r = W(w)->parent;
    if (W(r)->parent != b || !is_row(r)) {
        for (EACH(o, b))
            if (GTK_IS_LIST_BOX_ROW(o) && R(o)->header == w) {
                drop_header(o);
                return;
            }
        g_warning("It isn't in this list");
        return;
    }
    g_object_ref(r);
    take_row(b, r);
    g_object_unref(r);
}
static void remove_all(GtkWidget *b) {
    GtkWidget *r;
    while ((r = next_row(b, NULL, 1, FALSE)))
        take_row(b, r);
}
static void sort_rows(GtkWidget *b) {
    Rows *f = rows_of(b);
    if (!f->sort)
        return;
    GPtrArray *all = g_ptr_array_new();
    for (EACH(r, b))
        g_ptr_array_add(all, r);
    /* From one side to the other, so that those that are equal stay as they are. */
    for (guint i = 1; i < all->len; i++)
        for (guint k = i; k && ((Compare) f->sort)(all->pdata[k - 1], all->pdata[k], f->sort_data) > 0; k--) {
            gpointer t = all->pdata[k];
            all->pdata[k] = all->pdata[k - 1];
            all->pdata[k - 1] = t;
        }
    GtkWidget *after = NULL;
    for (guint i = 0; i < all->len; i++) {
        if (W(all->pdata[i])->prev != after)
            gtk_widget_insert_after(all->pdata[i], b, after);
        after = all->pdata[i];
    }
    g_ptr_array_unref(all);
    rows_changed(b);
}
static void filter_rows(GtkWidget *b) {
    for (EACH(r, b))
        filter_row(b, r);
    rows_changed(b);
}
static void set_func(gpointer *f, gpointer *data, GDestroyNotify *free, gpointer nf, gpointer nd, GDestroyNotify nn) {
    if (*free)
        (*free)(*data);
    *f = nf;
    *data = nd;
    *free = nn;
}
static void model_items(GListModel *m, guint at, guint gone, guint added, GtkWidget *b) {
    Rows *f = rows_of(b);
    while (gone--) {
        GtkWidget *r = nth_row(b, at);
        if (r)
            take_row(b, r);
    }
    for (guint i = at; i < at + added; i++) {
        gpointer item = g_list_model_get_item(m, i);
        GtkWidget *w = ((Make) f->make)(item, f->make_data);
        if (g_object_is_floating(w))
            g_object_ref_sink(w);
        insert_row(b, w, i);
        g_object_unref(w);
        g_object_unref(item);
    }
}
static void bind_model(GtkWidget *b, GListModel *m, gpointer make, gpointer data, GDestroyNotify free) {
    Rows *f = rows_of(b);
    if (f->watched) {
        g_signal_handlers_disconnect_by_func(f->watched, model_items, b);
        g_clear_object(&f->watched);
    }
    remove_all(b);
    set_func(&f->make, &f->make_data, &f->make_free, make, data, free);
    if (!m)
        return;
    f->watched = g_object_ref(m);
    g_signal_connect(m, "items-changed", G_CALLBACK(model_items), b);
    model_items(m, 0, 0, g_list_model_get_n_items(m), b);
}
static void rows_free(GtkWidget *b) {
    Rows *f = rows_of(b);
    if (f->watched)
        g_signal_handlers_disconnect_by_func(f->watched, model_items, b);
    g_clear_object(&f->watched);
    set_func(&f->make, &f->make_data, &f->make_free, NULL, NULL, NULL);
    set_func(&f->filter, &f->filter_data, &f->filter_free, NULL, NULL, NULL);
    set_func(&f->sort, &f->sort_data, &f->sort_free, NULL, NULL, NULL);
}
static void rows_init(GtkWidget *b) {
    GtkGesture *g = gtk_gesture_click_new();
    g_signal_connect(g, "pressed", G_CALLBACK(row_pressed), b);
    g_signal_connect(g, "released", G_CALLBACK(row_released), b);
    g_signal_connect_swapped(g, "stopped", G_CALLBACK(let_go), b);
    g_signal_connect_swapped(g, "cancel", G_CALLBACK(let_go), b);
    gtk_widget_add_controller(b, GTK_EVENT_CONTROLLER(g));
}
static void rows_class(GtkWidgetClass *c) {
    c->focus = rows_focus;
    override(c, "move-cursor", move_cursor);
    override(c, "select-all", all_picked);
    override(c, "unselect-all", none_picked);
    bind_move(c, GDK_KEY_Home, GDK_KEY_KP_Home, GTK_MOVEMENT_BUFFER_ENDS, -1);
    bind_move(c, GDK_KEY_End, GDK_KEY_KP_End, GTK_MOVEMENT_BUFFER_ENDS, 1);
    bind_move(c, GDK_KEY_Up, GDK_KEY_KP_Up, GTK_MOVEMENT_DISPLAY_LINES, -1);
    bind_move(c, GDK_KEY_Down, GDK_KEY_KP_Down, GTK_MOVEMENT_DISPLAY_LINES, 1);
    bind_move(c, GDK_KEY_Page_Up, GDK_KEY_KP_Page_Up, GTK_MOVEMENT_PAGES, -1);
    bind_move(c, GDK_KEY_Page_Down, GDK_KEY_KP_Page_Down, GTK_MOVEMENT_PAGES, 1);
    gtk_widget_class_add_binding_signal(c, GDK_KEY_a, GDK_CONTROL_MASK, "select-all", NULL);
    gtk_widget_class_add_binding_signal(c, GDK_KEY_a, GDK_CONTROL_MASK | GDK_SHIFT_MASK, "unselect-all", NULL);
}

/* ---- GtkListBox ---- */

static void list_measure(GtkWidget *b, GtkOrientation o, int size, int *min, int *nat, int *mb, int *nb) {
    for (GtkWidget *c = W(b)->first; c; c = W(c)->next) {
        int a, n;
        if (!shown(c))
            continue;
        gtk_widget_measure(c, o, size, &a, &n, NULL, NULL);
        *min = o == ACROSS ? MAX(*min, a) : *min + a;
        *nat = o == ACROSS ? MAX(*nat, n) : *nat + n;
    }
}
static void list_allocate(GtkWidget *b, int width, int height, int baseline) {
    int y = 0;
    if (L(b)->placeholder && shown(L(b)->placeholder))
        kg_put_at(L(b)->placeholder, 0, 0, width, height);
    for (EACH(r, b)) {
        if (!shown(r))
            continue;
        GtkWidget *all[2] = {R(r)->header, r};
        for (int i = 0; i < 2; i++)
            if (all[i] && shown(all[i])) {
                int h = kg_measure(all[i], DOWN, width, FALSE);
                kg_put_at(all[i], 0, y, width, h);
                y += h;
            }
    }
}
static GtkSizeRequestMode by_width(GtkWidget *w) {
    return GTK_SIZE_REQUEST_HEIGHT_FOR_WIDTH;
}
static void list_compute_expand(GtkWidget *b, gboolean *x, gboolean *y) {
    for (EACH(r, b))
        *x |= gtk_widget_compute_expand(r, ACROSS);
}
void gtk_list_box__class_init(GtkWidgetClass *c) {
    rows_class(c);
    c->measure = list_measure;
    c->size_allocate = list_allocate;
    c->get_request_mode = by_width;
    c->compute_expand = list_compute_expand;
    override(c, "activate-cursor-row", cursor_used);
    override(c, "toggle-cursor-row", cursor_toggled);
    gtk_widget_class_add_binding_signal(c, GDK_KEY_space, 0, "toggle-cursor-row", NULL);
    gtk_widget_class_add_binding_signal(c, GDK_KEY_space, GDK_CONTROL_MASK, "toggle-cursor-row", NULL);
    static const guint keys[] = {GDK_KEY_Return, GDK_KEY_ISO_Enter, GDK_KEY_KP_Enter};
    for (int i = 0; i < 3; i++)
        gtk_widget_class_add_binding_signal(c, keys[i], 0, "activate-cursor-row", NULL);
    gtk_widget_class_set_css_name(c, "list");
}
void gtk_list_box__init(GtkListBox *b) {
    L(b)->selection_mode = GTK_SELECTION_SINGLE;
    L(b)->activate_on_single_click = TRUE;
    rows_init(GTK_WIDGET(b));
}
void gtk_list_box__finalize(GtkListBox *b) {
    rows_free(GTK_WIDGET(b));
    if (L(b)->head_free)
        L(b)->head_free(L(b)->head_data);
    g_clear_object(&L(b)->adjustment);
}
void gtk_list_box__changed(GtkListBox *b, int prop) {
    if (prop == P_GTK_LIST_BOX_SELECTION_MODE) {
        GtkWidget *me = GTK_WIDGET(b), *one = first_picked(b);
        gboolean other = FALSE;
        if (L(b)->selection_mode == GTK_SELECTION_NONE)
            other = pick_none(me, NULL);
        else if (L(b)->selection_mode != GTK_SELECTION_MULTIPLE)
            other = pick_none(me, one);
        if (other)
            say_picked(me);
    } else if (prop == P_GTK_LIST_BOX_SHOW_SEPARATORS) {
        kg_class_if(GTK_WIDGET(b), "separators", L(b)->show_separators);
    }
}
void gtk_list_box_insert(GtkListBox *b, GtkWidget *w, int at) {
    insert_row(GTK_WIDGET(b), w, at);
}
void gtk_list_box_append(GtkListBox *b, GtkWidget *w) {
    insert_row(GTK_WIDGET(b), w, -1);
}
void gtk_list_box_prepend(GtkListBox *b, GtkWidget *w) {
    insert_row(GTK_WIDGET(b), w, 0);
}
void gtk_list_box_remove(GtkListBox *b, GtkWidget *w) {
    remove_row(GTK_WIDGET(b), w);
}
void gtk_list_box_remove_all(GtkListBox *b) {
    remove_all(GTK_WIDGET(b));
}
GtkListBoxRow *gtk_list_box_get_selected_row(GtkListBox *b) {
    return (GtkListBoxRow *) first_picked(b);
}
GtkListBoxRow *gtk_list_box_get_row_at_index(GtkListBox *b, int i) {
    return (GtkListBoxRow *) nth_row(b, i);
}
GtkListBoxRow *gtk_list_box_get_row_at_y(GtkListBox *b, int y) {
    return (GtkListBoxRow *) row_at(GTK_WIDGET(b), 1, y);
}
void gtk_list_box_select_row(GtkListBox *b, GtkListBoxRow *r) {
    if (r)
        update_picked(GTK_WIDGET(b), GTK_WIDGET(r), FALSE, FALSE);
    else if (pick_none(GTK_WIDGET(b), NULL))
        say_picked(GTK_WIDGET(b));
}
void gtk_list_box_unselect_row(GtkListBox *b, GtkListBoxRow *r) {
    if (pick(GTK_WIDGET(r), FALSE))
        say_picked(GTK_WIDGET(b));
}
void gtk_list_box_select_all(GtkListBox *b) {
    all_picked(GTK_WIDGET(b));
}
void gtk_list_box_unselect_all(GtkListBox *b) {
    none_picked(GTK_WIDGET(b));
}
static GList *picked_list(gpointer b) {
    GList *l = NULL;
    for (EACH(r, b))
        if (picked(r))
            l = g_list_prepend(l, r);
    return g_list_reverse(l);
}
GList *gtk_list_box_get_selected_rows(GtkListBox *b) {
    return picked_list(b);
}
void gtk_list_box_selected_foreach(GtkListBox *b, GtkListBoxForeachFunc f, gpointer data) {
    GList *l = picked_list(b);
    for (GList *i = l; i; i = i->next)
        f(b, i->data, data);
    g_list_free(l);
}
void gtk_list_box_set_placeholder(GtkListBox *b, GtkWidget *w) {
    if (L(b)->placeholder)
        gtk_widget_unparent(L(b)->placeholder);
    L(b)->placeholder = w;
    if (w)
        gtk_widget_insert_before(w, GTK_WIDGET(b), NULL);
    rows_changed(GTK_WIDGET(b));
}
void gtk_list_box_set_adjustment(GtkListBox *b, GtkAdjustment *a) {
    g_set_object(&L(b)->adjustment, a);
}
GtkAdjustment *gtk_list_box_get_adjustment(GtkListBox *b) {
    GtkWidget *up = W(b)->parent;
    return L(b)->adjustment ? L(b)->adjustment : up && GTK_IS_SCROLLABLE(up) ? gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(up)) : NULL;
}
void gtk_list_box_set_filter_func(GtkListBox *b, GtkListBoxFilterFunc f, gpointer data, GDestroyNotify free) {
    Rows *r = rows_of(b);
    set_func(&r->filter, &r->filter_data, &r->filter_free, f, data, free);
    filter_rows(GTK_WIDGET(b));
}
void gtk_list_box_set_sort_func(GtkListBox *b, GtkListBoxSortFunc f, gpointer data, GDestroyNotify free) {
    Rows *r = rows_of(b);
    set_func(&r->sort, &r->sort_data, &r->sort_free, f, data, free);
    sort_rows(GTK_WIDGET(b));
}
void gtk_list_box_set_header_func(GtkListBox *b, GtkListBoxUpdateHeaderFunc f, gpointer data, GDestroyNotify free) {
    if (L(b)->head_free)
        L(b)->head_free(L(b)->head_data);
    L(b)->head = f;
    L(b)->head_data = data;
    L(b)->head_free = free;
    if (!f)
        for (EACH(r, b))
            drop_header(r);
    rows_changed(GTK_WIDGET(b));
}
void gtk_list_box_invalidate_filter(GtkListBox *b) {
    filter_rows(GTK_WIDGET(b));
}
void gtk_list_box_invalidate_sort(GtkListBox *b) {
    sort_rows(GTK_WIDGET(b));
}
void gtk_list_box_invalidate_headers(GtkListBox *b) {
    rows_changed(GTK_WIDGET(b));
}
void gtk_list_box_bind_model(GtkListBox *b, GListModel *m, GtkListBoxCreateWidgetFunc f, gpointer data, GDestroyNotify free) {
    bind_model(GTK_WIDGET(b), m, f, data, free);
}
void gtk_list_box_drag_highlight_row(GtkListBox *b, GtkListBoxRow *r) {
    gtk_list_box_drag_unhighlight_row(b);
    L(b)->drop = GTK_WIDGET(r);
    kg_state(GTK_WIDGET(r), GTK_STATE_FLAG_DROP_ACTIVE, TRUE);
}
void gtk_list_box_drag_unhighlight_row(GtkListBox *b) {
    for (EACH(r, b))
        if (r == L(b)->drop)
            kg_state(r, GTK_STATE_FLAG_DROP_ACTIVE, FALSE);
    L(b)->drop = NULL;
}

/* ---- GtkListBoxRow ---- */

void gtk_list_box_row__changed(GtkListBoxRow *r, int prop) {
    switch (prop) {
        case P_GTK_LIST_BOX_ROW_ACTIVATABLE:
            kg_class_if(GTK_WIDGET(r), "activatable", R(r)->activatable);
            break;
        case P_GTK_LIST_BOX_ROW_SELECTABLE: {
            GtkWidget *b = box_of(r);
            if (!R(r)->selectable && pick(GTK_WIDGET(r), FALSE) && b)
                say_picked(b);
            break;
        }
        case P_GTK_LIST_BOX_ROW_ACTION_NAME:
        case P_GTK_LIST_BOX_ROW_ACTION_TARGET:
            kg_watch_action(GTK_WIDGET(r));
            break;
    }
}
static void row_expand(GtkWidget *w, gboolean *across, gboolean *down) {}
void gtk_list_box_row__class_init(GtkListBoxRowClass *o) {
    GtkWidgetClass *c = GTK_WIDGET_CLASS(o);
    o->activate = (gpointer) row_use;
    c->focus = row_focus;
    c->grab_focus = row_grab;
    c->compute_expand = row_expand;
    gtk_widget_class_set_activate_signal_from_name(c, "activate");
    gtk_widget_class_set_layout_manager_type(c, GTK_TYPE_BIN_LAYOUT);
    gtk_widget_class_set_css_name(c, "row");
}
void gtk_list_box_row__init(GtkListBoxRow *r) {
    R(r)->activatable = R(r)->selectable = TRUE;
    gtk_widget_set_focusable(GTK_WIDGET(r), TRUE);
    gtk_widget_add_css_class(GTK_WIDGET(r), "activatable");
}
void gtk_list_box_row__finalize(GtkListBoxRow *r) {
    g_clear_object(&R(r)->header);
}
int gtk_list_box_row_get_index(GtkListBoxRow *r) {
    return box_of(r) ? index_of(GTK_WIDGET(r)) : -1;
}
gboolean gtk_list_box_row_is_selected(GtkListBoxRow *r) {
    return picked(GTK_WIDGET(r));
}
void gtk_list_box_row_changed(GtkListBoxRow *r) {
    GtkWidget *b = box_of(r);
    if (!b)
        return;
    filter_row(b, GTK_WIDGET(r));
    sort_rows(b);
    rows_changed(b);
}
GtkWidget *gtk_list_box_row_get_header(GtkListBoxRow *r) {
    return R(r)->header;
}
void gtk_list_box_row_set_header(GtkListBoxRow *r, GtkWidget *h) {
    GtkWidget *b = box_of(r);
    if (R(r)->header == h)
        return;
    drop_header(GTK_WIDGET(r));
    if (!h)
        return;
    R(r)->header = g_object_ref_sink(h);
    if (b) {
        gtk_widget_insert_before(h, b, GTK_WIDGET(r));
        gtk_widget_queue_resize(b);
    }
}

/* ---- GtkFlowBox ---- */

/* How many go in a line, and how wide each column is. A line is where the next one
 * goes: across, unless the box stands. */
static int flow_columns(GtkWidget *b, int room, int *widths, int limit) {
    GtkOrientation o = X(b)->orientation;
    int gap = o == ACROSS ? X(b)->column_spacing : X(b)->row_spacing, count = 0, widest = 0;
    GArray *sizes = g_array_new(FALSE, FALSE, sizeof(int));
    for (GtkWidget *r = next_row(b, NULL, 1, TRUE); r; r = next_row(b, r, 1, TRUE), count++) {
        int n = kg_measure(r, o, -1, TRUE);
        widest = MAX(widest, n);
        g_array_append_val(sizes, n);
    }
    int most = MIN(MIN(MAX((int) X(b)->max_children_per_line, 1), MAX(count, 1)), limit);
    int least = CLAMP((int) X(b)->min_children_per_line, 1, most), n;
    for (n = most; n > 0; n--) {
        int all = (n - 1) * gap;
        memset(widths, 0, n * sizeof *widths);
        for (int i = 0; i < count; i++)
            widths[i % n] = MAX(widths[i % n], X(b)->homogeneous ? widest : g_array_index(sizes, int, i));
        for (int i = 0; i < n; i++)
            all += widths[i];
        if (n <= least || room < 0 || all <= room)
            break;
    }
    g_array_unref(sizes);
    return MAX(n, 1);
}
#define MOST 256
static int spread(GtkWidget *b, int room, int *widths) {
    GtkOrientation o = X(b)->orientation;
    int gap = o == ACROSS ? X(b)->column_spacing : X(b)->row_spacing;
    int n = flow_columns(b, room, widths, MOST), left = room - (n - 1) * gap;
    for (int i = 0; i < n; i++)
        left -= widths[i];
    GtkAlign a = o == ACROSS ? gtk_widget_get_halign(b) : gtk_widget_get_valign(b);
    if (left < 0 || a == GTK_ALIGN_FILL)
        for (int i = 0; i < n; i++) {
            int part = left / (n - i);
            widths[i] = MAX(0, widths[i] + part);
            left -= part;
        }
    return n;
}
static int line_size(GtkWidget *b, GtkWidget **row, int n, const int *widths) {
    int size = 0;
    for (int i = 0; i < n && *row; i++, *row = next_row(b, *row, 1, TRUE))
        size = MAX(size, kg_measure(*row, !X(b)->orientation, widths[i], TRUE));
    return size;
}
static void flow_measure(GtkWidget *b, GtkOrientation o, int size, int *min, int *nat, int *mb, int *nb) {
    int widths[MOST], gap = X(b)->orientation == ACROSS ? X(b)->column_spacing : X(b)->row_spacing;
    if (o == X(b)->orientation) {
        int least = 0, n = flow_columns(b, -1, widths, MOST);
        for (GtkWidget *r = next_row(b, NULL, 1, TRUE); r; r = next_row(b, r, 1, TRUE))
            least = MAX(least, kg_measure(r, o, -1, FALSE));
        int few = MAX((int) X(b)->min_children_per_line, 1);
        *min = few * least + (few - 1) * gap;
        *nat = (n - 1) * gap;
        for (int i = 0; i < n; i++)
            *nat += widths[i];
        *nat = MAX(*nat, *min);
        return;
    }
    int n = spread(b, size, widths), all = 0, lines = 0;
    for (GtkWidget *r = next_row(b, NULL, 1, TRUE); r; lines++)
        all += line_size(b, &r, n, widths);
    *min = *nat = all + MAX(lines - 1, 0) * (int) (o == DOWN ? X(b)->row_spacing : X(b)->column_spacing);
}
static void flow_allocate(GtkWidget *b, int width, int height, int baseline) {
    gboolean lies = X(b)->orientation == ACROSS;
    int widths[MOST], n = spread(b, lies ? width : height, widths), y = 0;
    int gap = lies ? X(b)->column_spacing : X(b)->row_spacing, line_gap = lies ? X(b)->row_spacing : X(b)->column_spacing;
    for (GtkWidget *r = next_row(b, NULL, 1, TRUE); r;) {
        GtkWidget *c = r;
        int size = line_size(b, &r, n, widths), x = 0;
        for (int i = 0; i < n && c != r; i++, c = next_row(b, c, 1, TRUE)) {
            if (lies)
                kg_put_at(c, x, y, widths[i], size);
            else
                kg_put_at(c, y, x, size, widths[i]);
            x += widths[i] + gap;
        }
        y += size + line_gap;
    }
}
static GtkSizeRequestMode flow_mode(GtkWidget *b) {
    return X(b)->orientation == ACROSS ? GTK_SIZE_REQUEST_HEIGHT_FOR_WIDTH : GTK_SIZE_REQUEST_WIDTH_FOR_HEIGHT;
}
void gtk_flow_box__class_init(GtkWidgetClass *c) {
    GTK_WIDGET_CLASS(c)->compute_expand = kg_children_expand;
    rows_class(c);
    c->measure = flow_measure;
    c->size_allocate = flow_allocate;
    c->get_request_mode = flow_mode;
    override(c, "activate-cursor-child", cursor_used);
    override(c, "toggle-cursor-child", cursor_toggled);
    bind_move(c, GDK_KEY_Left, GDK_KEY_KP_Left, GTK_MOVEMENT_VISUAL_POSITIONS, -1);
    bind_move(c, GDK_KEY_Right, GDK_KEY_KP_Right, GTK_MOVEMENT_VISUAL_POSITIONS, 1);
    gtk_widget_class_add_binding_signal(c, GDK_KEY_space, 0, "toggle-cursor-child", NULL);
    gtk_widget_class_add_binding_signal(c, GDK_KEY_space, GDK_CONTROL_MASK, "toggle-cursor-child", NULL);
    static const guint keys[] = {GDK_KEY_Return, GDK_KEY_ISO_Enter, GDK_KEY_KP_Enter};
    for (int i = 0; i < 3; i++)
        gtk_widget_class_add_binding_signal(c, keys[i], 0, "activate-cursor-child", NULL);
    gtk_widget_class_set_css_name(c, "flowbox");
}
void gtk_flow_box__init(GtkFlowBox *b) {
    X(b)->selection_mode = GTK_SELECTION_SINGLE;
    X(b)->activate_on_single_click = TRUE;
    X(b)->max_children_per_line = 7;
    rows_init(GTK_WIDGET(b));
    kg_orientation_class(GTK_WIDGET(b));
}
void gtk_flow_box__finalize(GtkFlowBox *b) {
    rows_free(GTK_WIDGET(b));
}
void gtk_flow_box__changed(GtkFlowBox *b, int prop) {
    if (prop == P_GTK_FLOW_BOX_SELECTION_MODE) {
        if (X(b)->selection_mode != GTK_SELECTION_MULTIPLE &&
            pick_none(GTK_WIDGET(b), X(b)->selection_mode == GTK_SELECTION_NONE ? NULL : first_picked(b)))
            say_picked(GTK_WIDGET(b));
        return;
    }
    if (prop == P_GTK_FLOW_BOX_ORIENTATION)
        kg_orientation_class(GTK_WIDGET(b));
    gtk_widget_queue_resize(GTK_WIDGET(b));
}
void gtk_flow_box_insert(GtkFlowBox *b, GtkWidget *w, int at) {
    insert_row(GTK_WIDGET(b), w, at);
}
void gtk_flow_box_append(GtkFlowBox *b, GtkWidget *w) {
    insert_row(GTK_WIDGET(b), w, -1);
}
void gtk_flow_box_prepend(GtkFlowBox *b, GtkWidget *w) {
    insert_row(GTK_WIDGET(b), w, 0);
}
void gtk_flow_box_remove(GtkFlowBox *b, GtkWidget *w) {
    remove_row(GTK_WIDGET(b), w);
}
void gtk_flow_box_remove_all(GtkFlowBox *b) {
    remove_all(GTK_WIDGET(b));
}
GtkFlowBoxChild *gtk_flow_box_get_child_at_index(GtkFlowBox *b, int i) {
    return (GtkFlowBoxChild *) nth_row(b, i);
}
GtkFlowBoxChild *gtk_flow_box_get_child_at_pos(GtkFlowBox *b, int x, int y) {
    return (GtkFlowBoxChild *) row_at(GTK_WIDGET(b), x, y);
}
GList *gtk_flow_box_get_selected_children(GtkFlowBox *b) {
    return picked_list(b);
}
void gtk_flow_box_selected_foreach(GtkFlowBox *b, GtkFlowBoxForeachFunc f, gpointer data) {
    GList *l = picked_list(b);
    for (GList *i = l; i; i = i->next)
        f(b, i->data, data);
    g_list_free(l);
}
void gtk_flow_box_select_child(GtkFlowBox *b, GtkFlowBoxChild *c) {
    update_picked(GTK_WIDGET(b), GTK_WIDGET(c), FALSE, FALSE);
}
void gtk_flow_box_unselect_child(GtkFlowBox *b, GtkFlowBoxChild *c) {
    if (pick(GTK_WIDGET(c), FALSE))
        say_picked(GTK_WIDGET(b));
}
void gtk_flow_box_select_all(GtkFlowBox *b) {
    all_picked(GTK_WIDGET(b));
}
void gtk_flow_box_unselect_all(GtkFlowBox *b) {
    none_picked(GTK_WIDGET(b));
}
void gtk_flow_box_set_filter_func(GtkFlowBox *b, GtkFlowBoxFilterFunc f, gpointer data, GDestroyNotify free) {
    Rows *r = rows_of(b);
    set_func(&r->filter, &r->filter_data, &r->filter_free, f, data, free);
    filter_rows(GTK_WIDGET(b));
}
void gtk_flow_box_set_sort_func(GtkFlowBox *b, GtkFlowBoxSortFunc f, gpointer data, GDestroyNotify free) {
    Rows *r = rows_of(b);
    set_func(&r->sort, &r->sort_data, &r->sort_free, f, data, free);
    sort_rows(GTK_WIDGET(b));
}
void gtk_flow_box_invalidate_filter(GtkFlowBox *b) {
    filter_rows(GTK_WIDGET(b));
}
void gtk_flow_box_invalidate_sort(GtkFlowBox *b) {
    sort_rows(GTK_WIDGET(b));
}
void gtk_flow_box_set_hadjustment(GtkFlowBox *b, GtkAdjustment *a) {}
void gtk_flow_box_set_vadjustment(GtkFlowBox *b, GtkAdjustment *a) {}
void gtk_flow_box_bind_model(GtkFlowBox *b, GListModel *m, GtkFlowBoxCreateWidgetFunc f, gpointer data, GDestroyNotify free) {
    bind_model(GTK_WIDGET(b), m, f, data, free);
}
void gtk_flow_box_child__class_init(GtkFlowBoxChildClass *o) {
    GTK_WIDGET_CLASS(o)->compute_expand = kg_children_expand;
    GtkWidgetClass *c = GTK_WIDGET_CLASS(o);
    o->activate = (gpointer) row_use;
    c->focus = row_focus;
    c->grab_focus = row_grab;
    gtk_widget_class_set_activate_signal_from_name(c, "activate");
    gtk_widget_class_set_layout_manager_type(c, GTK_TYPE_BIN_LAYOUT);
    gtk_widget_class_set_css_name(c, "flowboxchild");
}
void gtk_flow_box_child__init(GtkFlowBoxChild *r) {
    gtk_widget_set_focusable(GTK_WIDGET(r), TRUE);
}
int gtk_flow_box_child_get_index(GtkFlowBoxChild *r) {
    return box_of(r) ? index_of(GTK_WIDGET(r)) : -1;
}
gboolean gtk_flow_box_child_is_selected(GtkFlowBoxChild *r) {
    return picked(GTK_WIDGET(r));
}
void gtk_flow_box_child_changed(GtkFlowBoxChild *r) {
    GtkWidget *b = box_of(r);
    if (!b)
        return;
    filter_row(b, GTK_WIDGET(r));
    sort_rows(b);
}
