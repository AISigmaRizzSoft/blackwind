/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Widgets that show one of many or a part of others: stacks, revealers, notebooks,
 * scrolled windows, panes, frames and expanders. */
#include "internal.h"
#include <math.h>
#include <string.h>

#define ACROSS GTK_ORIENTATION_HORIZONTAL
#define DOWN GTK_ORIENTATION_VERTICAL

static gboolean moves(GtkWidget *w) {
    gboolean on = TRUE;
    GtkSettings *s = gtk_widget_get_settings(w);
    if (s)
        g_object_get(s, "gtk-enable-animations", &on, NULL);
    return on && W(w)->mapped;
}
/* Fast first, then slower. */
static double ease(double t) {
    t = CLAMP(t, 0, 1) - 1;
    return t * t * t + 1;
}
static GtkOrientable *orient(GtkWidget *w, GtkOrientation o) {
    gtk_orientable_set_orientation(GTK_ORIENTABLE(w), o);
    return GTK_ORIENTABLE(w);
}

/* ---- The pages of a stack or notebook, as a list with one that is selected ---- */

typedef struct {
    GObject parent;
    GPtrArray *list;
    GtkWidget *owner;
    guint (*selected)(GtkWidget *);
    void (*select)(GtkWidget *, guint);
} KgPages;
typedef struct {
    GObjectClass parent;
} KgPagesClass;
static GType kg_pages_get_type(void);
#define PAGES(o) ((KgPages *) (o))

static GType pages_type(GListModel *m) {
    return G_TYPE_OBJECT;
}
static guint pages_count(GListModel *m) {
    return PAGES(m)->owner ? PAGES(m)->list->len : 0;
}
static gpointer pages_item(GListModel *m, guint i) {
    return i < pages_count(m) ? g_object_ref(PAGES(m)->list->pdata[i]) : NULL;
}
static void pages_list(GListModelInterface *c) {
    c->get_item_type = pages_type;
    c->get_n_items = pages_count;
    c->get_item = pages_item;
}
static gboolean pages_is(GtkSelectionModel *m, guint i) {
    return PAGES(m)->owner && PAGES(m)->selected(PAGES(m)->owner) == i;
}
static GtkBitset *pages_which(GtkSelectionModel *m, guint from, guint n) {
    guint i = PAGES(m)->owner ? PAGES(m)->selected(PAGES(m)->owner) : GTK_INVALID_LIST_POSITION;
    return i == GTK_INVALID_LIST_POSITION ? gtk_bitset_new_empty() : gtk_bitset_new_range(i, 1);
}
static gboolean pages_select(GtkSelectionModel *m, guint i, gboolean alone) {
    if (i >= pages_count(G_LIST_MODEL(m)))
        return FALSE;
    PAGES(m)->select(PAGES(m)->owner, i);
    return TRUE;
}
static void pages_selection(GtkSelectionModelInterface *c) {
    c->is_selected = pages_is;
    c->get_selection_in_range = pages_which;
    c->select_item = pages_select;
}
G_DEFINE_TYPE_WITH_CODE(KgPages, kg_pages, G_TYPE_OBJECT, G_IMPLEMENT_INTERFACE(G_TYPE_LIST_MODEL, pages_list)
                                                              G_IMPLEMENT_INTERFACE(GTK_TYPE_SELECTION_MODEL, pages_selection))
static void kg_pages_init(KgPages *p) {}
static void kg_pages_finalize(GObject *o) {
    g_ptr_array_unref(PAGES(o)->list);
    if (PAGES(o)->owner)
        g_object_remove_weak_pointer(G_OBJECT(PAGES(o)->owner), (gpointer *) &PAGES(o)->owner);
    G_OBJECT_CLASS(kg_pages_parent_class)->finalize(o);
}
static void kg_pages_class_init(KgPagesClass *c) {
    G_OBJECT_CLASS(c)->finalize = kg_pages_finalize;
}
static GListModel *pages_new(GtkWidget *owner, GPtrArray *list, guint (*selected)(GtkWidget *),
                             void (*select)(GtkWidget *, guint)) {
    KgPages *p = g_object_new(kg_pages_get_type(), NULL);
    p->owner = owner;
    p->list = g_ptr_array_ref(list);
    p->selected = selected;
    p->select = select;
    g_object_add_weak_pointer(G_OBJECT(owner), (gpointer *) &p->owner);
    return G_LIST_MODEL(p);
}
static void pages_moved(GListModel *m, guint from, guint to) {
    guint n = m ? pages_count(m) : 0;
    if (from == GTK_INVALID_LIST_POSITION || from >= n)
        from = to;
    if (to == GTK_INVALID_LIST_POSITION || to >= n)
        to = from;
    if (from < n)
        gtk_selection_model_selection_changed(GTK_SELECTION_MODEL(m), MIN(from, to), ABS((int) from - (int) to) + 1);
}

/* ---- GtkStack ---- */

#define S(s) GTK_STACK_P(s)
#define SP(p) GTK_STACK_PAGE_P(p)

static int stack_find(GtkStack *s, GtkWidget *child) {
    for (guint i = 0; child && i < S(s)->list->len; i++)
        if (SP(S(s)->list->pdata[i])->child == child)
            return i;
    return -1;
}
static guint stack_selected(GtkWidget *w) {
    int i = stack_find(GTK_STACK(w), S(w)->visible_child);
    return i < 0 ? GTK_INVALID_LIST_POSITION : (guint) i;
}
static void stack_select(GtkWidget *w, guint i) {
    gtk_stack_set_visible_child(GTK_STACK(w), SP(S(w)->list->pdata[i])->child);
}
GtkStackPage *gtk_stack_get_page(GtkStack *s, GtkWidget *child) {
    int i = stack_find(s, child);
    return i < 0 ? NULL : S(s)->list->pdata[i];
}
GtkSelectionModel *gtk_stack_get_pages(GtkStack *s) {
    if (S(s)->model)
        return GTK_SELECTION_MODEL(g_object_ref(S(s)->model));
    S(s)->model = pages_new(GTK_WIDGET(s), S(s)->list, stack_selected, stack_select);
    g_object_add_weak_pointer(G_OBJECT(S(s)->model), (gpointer *) &S(s)->model);
    return GTK_SELECTION_MODEL(S(s)->model);
}

static void stack_measure(GtkWidget *w, GtkOrientation o, int f, int *min, int *nat, int *mb, int *nb) {
    GtkStackFields *s = S(w);
    gboolean all = o == ACROSS ? s->hhomogeneous : s->vhomogeneous;
    for (guint i = 0; i < s->list->len; i++) {
        GtkWidget *c = SP(s->list->pdata[i])->child;
        int a, b;
        if ((!all && c != s->visible_child) || !gtk_widget_get_visible(c))
            continue;
        gtk_widget_measure(c, o, f, &a, &b, NULL, NULL);
        *min = MAX(*min, a);
        *nat = MAX(*nat, b);
    }
    if (!all && s->interpolate_size && s->old) {
        int last = o == ACROSS ? s->last_w : s->last_h;
        *min = last + (*min - last) * s->at;
        *nat = last + (*nat - last) * s->at;
    }
}
static void stack_allocate(GtkWidget *w, int width, int height, int baseline) {
    GtkStackFields *s = S(w);
    double t = s->old ? s->at : 1;
    GtkWidget *c = s->visible_child;
    if (c && gtk_widget_should_layout(c))
        kg_put_at(c, s->dx * width * (1 - t), s->dy * height * (1 - t), MAX(width, kg_measure(c, ACROSS, -1, FALSE)),
                  MAX(height, kg_measure(c, DOWN, width, FALSE)));
    if (s->old && gtk_widget_should_layout(s->old))
        kg_put_at(s->old, -s->dx * width * t, -s->dy * height * t, MAX(width, kg_measure(s->old, ACROSS, -1, FALSE)),
                  MAX(height, kg_measure(s->old, DOWN, width, FALSE)));
}
static void fade(GtkWidget *w, double by) {
    kn_set_opacity(kg_node(w), gtk_widget_get_opacity(w) * by);
}
static void stack_settle(GtkStack *s) {
    GtkStackFields *f = S(s);
    if (f->old) {
        if (f->fade)
            fade(f->old, 1);
        gtk_widget_set_child_visible(f->old, FALSE);
        f->old = NULL;
    }
    if (f->visible_child && f->fade)
        fade(f->visible_child, 1);
    f->at = 1;
    f->fade = FALSE;
    f->dx = f->dy = 0;
    if (f->tick)
        gtk_widget_remove_tick_callback(GTK_WIDGET(s), f->tick);
    f->tick = 0;
    if (f->transition_running)
        gtk_stack__put_transition_running(s, FALSE);
    gtk_widget_set_overflow(GTK_WIDGET(s), GTK_OVERFLOW_VISIBLE);
}
static gboolean stack_tick(GtkWidget *w, GdkFrameClock *clock, gpointer data) {
    GtkStackFields *f = S(w);
    double t = (gdk_frame_clock_get_frame_time(clock) - f->since) / 1000.0 / MAX(f->transition_duration, 1);
    if (t >= 1 || !f->old) {
        f->tick = 0;
        stack_settle(GTK_STACK(w));
        gtk_widget_queue_resize(w);
        return G_SOURCE_REMOVE;
    }
    f->at = ease(t);
    if (f->fade) {
        fade(f->visible_child, f->at);
        fade(f->old, 1 - f->at);
    }
    if (f->interpolate_size)
        gtk_widget_queue_resize(w);
    else
        gtk_widget_queue_allocate(w);
    return G_SOURCE_CONTINUE;
}
static void stack_direction(GtkStackFields *f, int from, int to, GtkStackTransitionType type) {
    f->dx = f->dy = 0;
    gboolean on = to > from;
    switch (type) {
        case GTK_STACK_TRANSITION_TYPE_SLIDE_RIGHT:
        case GTK_STACK_TRANSITION_TYPE_OVER_RIGHT:
        case GTK_STACK_TRANSITION_TYPE_UNDER_RIGHT:
        case GTK_STACK_TRANSITION_TYPE_ROTATE_RIGHT:
            f->dx = -1;
            break;
        case GTK_STACK_TRANSITION_TYPE_SLIDE_LEFT:
        case GTK_STACK_TRANSITION_TYPE_OVER_LEFT:
        case GTK_STACK_TRANSITION_TYPE_UNDER_LEFT:
        case GTK_STACK_TRANSITION_TYPE_ROTATE_LEFT:
            f->dx = 1;
            break;
        case GTK_STACK_TRANSITION_TYPE_SLIDE_UP:
        case GTK_STACK_TRANSITION_TYPE_OVER_UP:
        case GTK_STACK_TRANSITION_TYPE_UNDER_UP:
            f->dy = 1;
            break;
        case GTK_STACK_TRANSITION_TYPE_SLIDE_DOWN:
        case GTK_STACK_TRANSITION_TYPE_OVER_DOWN:
        case GTK_STACK_TRANSITION_TYPE_UNDER_DOWN:
            f->dy = -1;
            break;
        case GTK_STACK_TRANSITION_TYPE_SLIDE_LEFT_RIGHT:
        case GTK_STACK_TRANSITION_TYPE_OVER_LEFT_RIGHT:
        case GTK_STACK_TRANSITION_TYPE_ROTATE_LEFT_RIGHT:
            f->dx = on ? 1 : -1;
            break;
        case GTK_STACK_TRANSITION_TYPE_SLIDE_UP_DOWN:
        case GTK_STACK_TRANSITION_TYPE_OVER_UP_DOWN:
        case GTK_STACK_TRANSITION_TYPE_OVER_DOWN_UP:
            f->dy = on ? 1 : -1;
            break;
        default:
            f->fade = TRUE;
    }
}
static void stack_show(GtkStack *s, GtkWidget *child) {
    GtkStackFields *f = S(s);
    GtkWidget *me = GTK_WIDGET(s), *before = f->shown;
    if (child == before)
        return;
    int from = stack_find(s, before), to = stack_find(s, child);
    stack_settle(s);
    f->last_w = W(me)->width;
    f->last_h = W(me)->height;
    f->shown = child;
    GtkWidget *focus = W(me)->root ? gtk_root_get_focus(W(me)->root) : NULL;
    gboolean had = before && focus && (focus == before || gtk_widget_is_ancestor(focus, before));
    if (child)
        gtk_widget_set_child_visible(child, TRUE);
    if (before && child && f->transition_type != GTK_STACK_TRANSITION_TYPE_NONE && f->transition_duration && moves(me)) {
        f->old = before;
        f->at = 0;
        stack_direction(f, from, to, f->transition_type);
        if (f->fade)
            fade(child, 0);
        else
            gtk_widget_set_overflow(me, GTK_OVERFLOW_HIDDEN);
        f->since = gdk_frame_clock_get_frame_time(kg_clock());
        f->tick = gtk_widget_add_tick_callback(me, stack_tick, NULL, NULL);
        gtk_stack__put_transition_running(s, TRUE);
    } else if (before) {
        gtk_widget_set_child_visible(before, FALSE);
    }
    if (had && child)
        gtk_widget_child_focus(child, GTK_DIR_TAB_FORWARD);
    GtkStackPage *p = gtk_stack_get_page(s, child);
    const char *name = p ? SP(p)->name : NULL;
    if (g_strcmp0(name, f->visible_child_name)) {
        g_free(f->visible_child_name);
        f->visible_child_name = g_strdup(name);
        g_object_notify(G_OBJECT(s), "visible-child-name");
    }
    pages_moved(f->model, from < 0 ? GTK_INVALID_LIST_POSITION : (guint) from,
                to < 0 ? GTK_INVALID_LIST_POSITION : (guint) to);
    gtk_widget_queue_resize(me);
}
/* If what is shown can't be, something else has to. */
static void stack_choose(GtkStack *s) {
    GtkStackFields *f = S(s);
    if (f->visible_child && gtk_widget_get_visible(f->visible_child))
        return;
    for (guint i = 0; i < f->list->len; i++) {
        GtkWidget *c = SP(f->list->pdata[i])->child;
        if (gtk_widget_get_visible(c)) {
            gtk_stack_set_visible_child(s, c);
            return;
        }
    }
}
void gtk_stack__changed(GtkStack *s, int prop) {
    GtkStackFields *f = S(s);
    if (prop == P_GTK_STACK_VISIBLE_CHILD) {
        if (f->visible_child && stack_find(s, f->visible_child) < 0)
            g_critical("Given child of type '%s' not found in GtkStack", G_OBJECT_TYPE_NAME(f->visible_child));
        else
            stack_show(s, f->visible_child);
    } else if (prop == P_GTK_STACK_VISIBLE_CHILD_NAME) {
        GtkWidget *c = f->visible_child_name ? gtk_stack_get_child_by_name(s, f->visible_child_name) : NULL;
        if (c) {
            gtk_stack_set_visible_child(s, c);
        } else {
            if (f->visible_child_name)
                g_warning("Child name '%s' not found in GtkStack", f->visible_child_name);
            GtkStackPage *p = gtk_stack_get_page(s, f->visible_child);
            g_free(f->visible_child_name);
            f->visible_child_name = p ? g_strdup(SP(p)->name) : NULL;
        }
    } else {
        gtk_widget_queue_resize(GTK_WIDGET(s));
    }
}
void gtk_stack_set_visible_child_full(GtkStack *s, const char *name, GtkStackTransitionType type) {
    GtkStackTransitionType old = S(s)->transition_type;
    S(s)->transition_type = type;
    gtk_stack_set_visible_child_name(s, name);
    S(s)->transition_type = old;
}
static void child_visible_changed(GtkWidget *c, GParamSpec *p, GtkStack *s) {
    stack_choose(s);
}
void gtk_stack_page__changed(GtkStackPage *p, int prop) {
    GtkStack *s = SP(p)->stack;
    if (s && prop == P_GTK_STACK_PAGE_NAME && SP(p)->child == S(s)->visible_child) {
        g_free(S(s)->visible_child_name);
        S(s)->visible_child_name = g_strdup(SP(p)->name);
        g_object_notify(G_OBJECT(s), "visible-child-name");
    }
}
void kg_stack_add_page(GtkStack *s, GtkStackPage *p) {
    GtkWidget *c = SP(p)->child;
    if (!c) {
        g_critical("GtkStackPage '%s' has no child", SP(p)->name ? SP(p)->name : "");
        return;
    }
    if (SP(p)->name && gtk_stack_get_child_by_name(s, SP(p)->name))
        g_warning("While adding page: duplicate child name in GtkStack: %s", SP(p)->name);
    SP(p)->stack = s;
    g_ptr_array_add(S(s)->list, g_object_ref(p));
    gtk_widget_set_child_visible(c, FALSE);
    gtk_widget_set_parent(c, GTK_WIDGET(s));
    g_signal_connect(c, "notify::visible", G_CALLBACK(child_visible_changed), s);
    if (S(s)->model)
        g_list_model_items_changed(S(s)->model, S(s)->list->len - 1, 0, 1);
    stack_choose(s);
    gtk_widget_queue_resize(GTK_WIDGET(s));
}
GtkStackPage *gtk_stack_add_titled(GtkStack *s, GtkWidget *child, const char *name, const char *title) {
    GtkStackPage *p = g_object_new(GTK_TYPE_STACK_PAGE, "child", child, "name", name, "title", title, NULL);
    kg_stack_add_page(s, p);
    g_object_unref(p);
    return p;
}
GtkStackPage *gtk_stack_add_named(GtkStack *s, GtkWidget *child, const char *name) {
    return gtk_stack_add_titled(s, child, name, NULL);
}
GtkStackPage *gtk_stack_add_child(GtkStack *s, GtkWidget *child) {
    return gtk_stack_add_titled(s, child, NULL, NULL);
}
GtkWidget *gtk_stack_get_child_by_name(GtkStack *s, const char *name) {
    for (guint i = 0; i < S(s)->list->len; i++)
        if (!g_strcmp0(SP(S(s)->list->pdata[i])->name, name))
            return SP(S(s)->list->pdata[i])->child;
    return NULL;
}
void gtk_stack_remove(GtkStack *s, GtkWidget *child) {
    int i = stack_find(s, child);
    if (i < 0)
        return;
    GtkStackPage *p = g_object_ref(S(s)->list->pdata[i]);
    stack_settle(s);
    g_signal_handlers_disconnect_by_func(child, child_visible_changed, s);
    SP(p)->stack = NULL;
    gboolean was = child == S(s)->visible_child;
    if (was) {
        gtk_stack__put_visible_child(s, NULL);
        S(s)->shown = NULL;
    }
    g_ptr_array_remove_index(S(s)->list, i);
    gtk_widget_unparent(child);
    if (S(s)->model)
        g_list_model_items_changed(S(s)->model, i, 1, 0);
    if (was && !W(s)->dying)
        stack_choose(s);
    g_object_unref(p);
}
static void stack_dispose(GObject *o) {
    while (S(o)->list->len)
        gtk_stack_remove(GTK_STACK(o), SP(S(o)->list->pdata[S(o)->list->len - 1])->child);
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->dispose(o);
}
void gtk_stack__init(GtkStack *s) {
    S(s)->list = g_ptr_array_new_with_free_func(g_object_unref);
    S(s)->at = 1;
}
void gtk_stack__finalize(GtkStack *s) {
    if (S(s)->model)
        g_object_remove_weak_pointer(G_OBJECT(S(s)->model), (gpointer *) &S(s)->model);
    g_ptr_array_unref(S(s)->list);
}
void gtk_stack__class_init(GtkWidgetClass *c) {
    GTK_WIDGET_CLASS(c)->compute_expand = kg_children_expand;
    G_OBJECT_CLASS(c)->dispose = stack_dispose;
    c->measure = stack_measure;
    c->size_allocate = stack_allocate;
    gtk_widget_class_set_css_name(c, "stack");
}

/* ---- Buttons for the pages of a stack ---- */

#define SW(s) GTK_STACK_SWITCHER_P(s)
static void switcher_pressed(GtkToggleButton *b, GParamSpec *p, GtkStackSwitcher *s) {
    guint i;
    if (!SW(s)->busy && gtk_toggle_button_get_active(b) && g_ptr_array_find(SW(s)->buttons, b, &i))
        gtk_selection_model_select_item(SW(s)->pages, i, TRUE);
}
static void switcher_selection(GtkSelectionModel *m, guint from, guint n, GtkStackSwitcher *s) {
    SW(s)->busy = TRUE;
    for (guint i = 0; i < SW(s)->buttons->len; i++)
        gtk_toggle_button_set_active(SW(s)->buttons->pdata[i], gtk_selection_model_is_selected(m, i));
    SW(s)->busy = FALSE;
}
static void page_look(GtkStackPage *p, GParamSpec *spec, GtkWidget *b) {
    GtkWidget *in;
    if (SP(p)->icon_name) {
        in = gtk_image_new_from_icon_name(SP(p)->icon_name);
        gtk_widget_set_tooltip_text(b, SP(p)->title);
    } else {
        in = gtk_label_new(SP(p)->title);
        gtk_label_set_use_underline(GTK_LABEL(in), SP(p)->use_underline);
    }
    gtk_button_set_child(GTK_BUTTON(b), in);
    kg_class_if(b, "text-button", !SP(p)->icon_name);
    kg_class_if(b, "image-button", SP(p)->icon_name != NULL);
    kg_class_if(b, "needs-attention", SP(p)->needs_attention);
    gtk_widget_set_visible(b, SP(p)->visible && (SP(p)->icon_name || SP(p)->title));
}
static void switcher_fill(GListModel *m, guint from, guint gone, guint added, GtkStackSwitcher *s) {
    g_ptr_array_set_size(SW(s)->buttons, 0);
    kg_unparent_all(GTK_WIDGET(s));
    for (guint i = 0; m && i < g_list_model_get_n_items(m); i++) {
        GtkStackPage *p = g_list_model_get_item(m, i);
        GtkWidget *b = gtk_toggle_button_new();
        gtk_widget_set_focus_on_click(b, FALSE);
        g_ptr_array_add(SW(s)->buttons, b);
        gtk_widget_set_hexpand(b, TRUE);
        gtk_widget_set_vexpand(b, TRUE);
        gtk_widget_set_parent(b, GTK_WIDGET(s));
        g_signal_connect_object(p, "notify", G_CALLBACK(page_look), b, 0);
        page_look(p, NULL, b);
        g_signal_connect(b, "notify::active", G_CALLBACK(switcher_pressed), s);
        g_object_unref(p);
    }
    if (m)
        switcher_selection(SW(s)->pages, 0, 0, s);
}
static void unfollow_pages(GtkSelectionModel **m, gulong ids[2]) {
    if (!*m)
        return;
    g_signal_handler_disconnect(*m, ids[0]);
    g_signal_handler_disconnect(*m, ids[1]);
    g_clear_object(m);
}
void gtk_stack_switcher__changed(GtkStackSwitcher *s, int prop) {
    if (prop != P_GTK_STACK_SWITCHER_STACK) {
        kg_orientation_class(GTK_WIDGET(s));
        orient((GtkWidget *) gtk_widget_get_layout_manager(GTK_WIDGET(s)), SW(s)->orientation);
        return;
    }
    unfollow_pages(&SW(s)->pages, SW(s)->ids);
    if (SW(s)->stack) {
        SW(s)->pages = gtk_stack_get_pages(SW(s)->stack);
        SW(s)->ids[0] = g_signal_connect(SW(s)->pages, "items-changed", G_CALLBACK(switcher_fill), s);
        SW(s)->ids[1] = g_signal_connect(SW(s)->pages, "selection-changed", G_CALLBACK(switcher_selection), s);
    }
    switcher_fill((GListModel *) SW(s)->pages, 0, 0, 0, s);
}
void gtk_stack_switcher__init(GtkStackSwitcher *s) {
    SW(s)->buttons = g_ptr_array_new();
    gtk_widget_add_css_class(GTK_WIDGET(s), "linked");
    gtk_widget_set_hexpand(GTK_WIDGET(s), FALSE);
    gtk_widget_set_vexpand(GTK_WIDGET(s), FALSE);
}
void gtk_stack_switcher__finalize(GtkStackSwitcher *s) {
    unfollow_pages(&SW(s)->pages, SW(s)->ids);
    g_ptr_array_unref(SW(s)->buttons);
}
void gtk_stack_switcher__class_init(GtkWidgetClass *c) {
    gtk_widget_class_set_layout_manager_type(c, GTK_TYPE_BOX_LAYOUT);
    gtk_widget_class_set_css_name(c, "stackswitcher");
}

/* ---- GtkStackSidebar ---- */

#define SB(s) GTK_STACK_SIDEBAR_P(s)
static void sidebar_row(GtkListBox *l, GtkListBoxRow *row, GtkStackSidebar *s) {
    if (row && !SB(s)->busy && SB(s)->pages)
        gtk_selection_model_select_item(SB(s)->pages, gtk_list_box_row_get_index(row), TRUE);
}
static void sidebar_selection(GtkSelectionModel *m, guint from, guint n, GtkStackSidebar *s) {
    SB(s)->busy = TRUE;
    for (guint i = 0; i < g_list_model_get_n_items(G_LIST_MODEL(m)); i++)
        if (gtk_selection_model_is_selected(m, i))
            gtk_list_box_select_row(GTK_LIST_BOX(SB(s)->list), gtk_list_box_get_row_at_index(GTK_LIST_BOX(SB(s)->list), i));
    SB(s)->busy = FALSE;
}
static void sidebar_look(GtkStackPage *p, GParamSpec *spec, GtkWidget *row) {
    gtk_label_set_label(GTK_LABEL(gtk_list_box_row_get_child(GTK_LIST_BOX_ROW(row))), SP(p)->title ? SP(p)->title : "");
    gtk_widget_set_visible(row, SP(p)->visible && SP(p)->title);
    kg_class_if(row, "needs-attention", SP(p)->needs_attention);
}
static void sidebar_fill(GListModel *m, guint from, guint gone, guint added, GtkStackSidebar *s) {
    SB(s)->busy = TRUE;
    gtk_list_box_remove_all(GTK_LIST_BOX(SB(s)->list));
    for (guint i = 0; m && i < g_list_model_get_n_items(m); i++) {
        GtkStackPage *p = g_list_model_get_item(m, i);
        GtkWidget *row = gtk_list_box_row_new(), *text = gtk_label_new(NULL);
        gtk_label_set_xalign(GTK_LABEL(text), 0);
        gtk_widget_set_valign(text, GTK_ALIGN_CENTER);
        gtk_widget_set_halign(text, GTK_ALIGN_START);
        gtk_list_box_row_set_child(GTK_LIST_BOX_ROW(row), text);
        gtk_list_box_append(GTK_LIST_BOX(SB(s)->list), row);
        g_signal_connect_object(p, "notify", G_CALLBACK(sidebar_look), row, 0);
        sidebar_look(p, NULL, row);
        g_object_unref(p);
    }
    SB(s)->busy = FALSE;
    if (m)
        sidebar_selection(SB(s)->pages, 0, 0, s);
}
void gtk_stack_sidebar__changed(GtkStackSidebar *s, int prop) {
    unfollow_pages(&SB(s)->pages, SB(s)->ids);
    if (SB(s)->stack) {
        SB(s)->pages = gtk_stack_get_pages(SB(s)->stack);
        SB(s)->ids[0] = g_signal_connect(SB(s)->pages, "items-changed", G_CALLBACK(sidebar_fill), s);
        SB(s)->ids[1] = g_signal_connect(SB(s)->pages, "selection-changed", G_CALLBACK(sidebar_selection), s);
    }
    sidebar_fill((GListModel *) SB(s)->pages, 0, 0, 0, s);
}
void gtk_stack_sidebar__init(GtkStackSidebar *s) {
    GtkWidget *scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(scroll), GTK_POLICY_NEVER, GTK_POLICY_AUTOMATIC);
    SB(s)->list = gtk_list_box_new();
    gtk_widget_add_css_class(SB(s)->list, "navigation-sidebar");
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), SB(s)->list);
    gtk_widget_set_parent(scroll, GTK_WIDGET(s));
    gtk_widget_add_css_class(GTK_WIDGET(s), "sidebar");
    g_signal_connect(SB(s)->list, "row-selected", G_CALLBACK(sidebar_row), s);
}
void gtk_stack_sidebar__finalize(GtkStackSidebar *s) {
    unfollow_pages(&SB(s)->pages, SB(s)->ids);
}
void gtk_stack_sidebar__class_init(GtkWidgetClass *c) {
    gtk_widget_class_set_layout_manager_type(c, GTK_TYPE_BIN_LAYOUT);
    gtk_widget_class_set_css_name(c, "stacksidebar");
}

/* ---- GtkRevealer ---- */

#define R(r) GTK_REVEALER_P(r)

static GtkOrientation reveal_way(GtkRevealer *r) {
    switch (R(r)->transition_type) {
        case GTK_REVEALER_TRANSITION_TYPE_SLIDE_LEFT:
        case GTK_REVEALER_TRANSITION_TYPE_SLIDE_RIGHT:
        case GTK_REVEALER_TRANSITION_TYPE_SWING_LEFT:
        case GTK_REVEALER_TRANSITION_TYPE_SWING_RIGHT:
            return ACROSS;
        default:
            return DOWN;
    }
}
static gboolean reveal_slides(GtkRevealer *r) {
    return R(r)->transition_type != GTK_REVEALER_TRANSITION_TYPE_CROSSFADE &&
           R(r)->transition_type != GTK_REVEALER_TRANSITION_TYPE_NONE;
}
static void revealer_measure(GtkWidget *w, GtkOrientation o, int f, int *min, int *nat, int *mb, int *nb) {
    GtkRevealer *r = GTK_REVEALER(w);
    GtkWidget *c = R(r)->child;
    if (!c || !gtk_widget_get_visible(c))
        return;
    gboolean slides = reveal_slides(r) && reveal_way(r) == o;
    /* How wide it is when it is all there */
    if (f >= 0 && reveal_slides(r) && reveal_way(r) != o && R(r)->at > 0)
        f = MAX(f, kg_measure(c, o == ACROSS ? DOWN : ACROSS, -1, FALSE));
    gtk_widget_measure(c, o, f, min, nat, NULL, NULL);
    if (slides) {
        *min = round(*min * R(r)->at);
        *nat = round(*nat * R(r)->at);
    }
}
static void revealer_allocate(GtkWidget *w, int width, int height, int baseline) {
    GtkRevealer *r = GTK_REVEALER(w);
    GtkWidget *c = R(r)->child;
    if (!c || !gtk_widget_should_layout(c))
        return;
    int cw = MAX(width, kg_measure(c, ACROSS, -1, FALSE)), ch = height, x = 0, y = 0;
    if (reveal_slides(r) && reveal_way(r) == ACROSS && R(r)->at < 1)
        cw = MAX(width, kg_measure(c, ACROSS, height, TRUE));
    ch = MAX(height, kg_measure(c, DOWN, cw, reveal_slides(r) && reveal_way(r) == DOWN && R(r)->at < 1));
    if (R(r)->transition_type == GTK_REVEALER_TRANSITION_TYPE_SLIDE_DOWN)
        y = height - ch;
    if (R(r)->transition_type == GTK_REVEALER_TRANSITION_TYPE_SLIDE_RIGHT)
        x = width - cw;
    kg_put_at(c, x, y, cw, ch);
}
static void reveal_to(GtkRevealer *r, double at) {
    GtkRevealerFields *f = R(r);
    gboolean shown = at >= 1;
    f->at = at;
    if (f->child) {
        gtk_widget_set_child_visible(f->child, at > 0);
        fade(f->child, f->transition_type == GTK_REVEALER_TRANSITION_TYPE_CROSSFADE ? at : 1);
    }
    gtk_widget_queue_resize(GTK_WIDGET(r));
    if (at == f->to)
        gtk_revealer__put_child_revealed(r, shown);
}
static gboolean reveal_tick(GtkWidget *w, GdkFrameClock *clock, gpointer data) {
    GtkRevealerFields *f = R(w);
    double t = (gdk_frame_clock_get_frame_time(clock) - f->since) / 1000.0 / MAX(f->transition_duration, 1);
    if (t >= 1) {
        f->tick = 0;
        reveal_to(GTK_REVEALER(w), f->to);
        return G_SOURCE_REMOVE;
    }
    reveal_to(GTK_REVEALER(w), f->from + (f->to - f->from) * ease(t));
    return G_SOURCE_CONTINUE;
}
void gtk_revealer__changed(GtkRevealer *r, int prop) {
    GtkRevealerFields *f = R(r);
    if (prop == P_GTK_REVEALER_CHILD) {
        reveal_to(r, f->at);
    } else if (prop == P_GTK_REVEALER_REVEAL_CHILD) {
        f->from = f->at;
        f->to = f->reveal_child;
        if (moves(GTK_WIDGET(r)) && f->transition_duration && f->transition_type != GTK_REVEALER_TRANSITION_TYPE_NONE) {
            f->since = gdk_frame_clock_get_frame_time(kg_clock());
            if (!f->tick)
                f->tick = gtk_widget_add_tick_callback(GTK_WIDGET(r), reveal_tick, NULL, NULL);
        } else {
            if (f->tick)
                gtk_widget_remove_tick_callback(GTK_WIDGET(r), f->tick);
            f->tick = 0;
            reveal_to(r, f->to);
        }
    } else if (prop == P_GTK_REVEALER_TRANSITION_TYPE) {
        reveal_to(r, f->at);
    }
}
static void revealer_unmap(GtkWidget *w) {
    GtkRevealerFields *f = R(w);
    GTK_WIDGET_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->unmap(w);
    if (f->tick) {
        gtk_widget_remove_tick_callback(w, f->tick);
        f->tick = 0;
        reveal_to(GTK_REVEALER(w), f->to);
    }
}
static void revealer_expand(GtkWidget *w, gboolean *h, gboolean *v) {
    GtkWidget *c = gtk_revealer_get_child(GTK_REVEALER(w));
    if (c) {
        *h = gtk_widget_compute_expand(c, ACROSS);
        *v = gtk_widget_compute_expand(c, DOWN);
    }
}
void gtk_revealer__init(GtkRevealer *r) {
    gtk_widget_set_overflow(GTK_WIDGET(r), GTK_OVERFLOW_HIDDEN);
}
void gtk_revealer__class_init(GtkWidgetClass *c) {
    GTK_WIDGET_CLASS(c)->compute_expand = revealer_expand;
    c->measure = revealer_measure;
    c->size_allocate = revealer_allocate;
    c->unmap = revealer_unmap;
    gtk_widget_class_set_css_name(c, "revealer");
}

/* ---- GtkViewport ---- */

#define V(v) GTK_VIEWPORT_P(v)
#define A(a) GTK_ADJUSTMENT_P(a)

static void viewport_measure(GtkWidget *w, GtkOrientation o, int f, int *min, int *nat, int *mb, int *nb) {
    if (V(w)->child)
        gtk_widget_measure(V(w)->child, o, f, min, nat, NULL, NULL);
}
void kg_set_scrolling(GtkAdjustment *a, double size, double page) {
    if (a)
        gtk_adjustment_configure(a, A(a)->value, 0, MAX(size, page), page * 0.1, page * 0.9, page);
}
static void viewport_allocate(GtkWidget *w, int width, int height, int baseline) {
    GtkViewportFields *f = V(w);
    int cw = width, ch = height;
    if (f->child && gtk_widget_get_visible(f->child)) {
        GtkWidget *c = f->child;
        gboolean tall = gtk_widget_get_request_mode(c) != GTK_SIZE_REQUEST_WIDTH_FOR_HEIGHT;
        gboolean nat_w = f->hscroll_policy == GTK_SCROLL_NATURAL, nat_h = f->vscroll_policy == GTK_SCROLL_NATURAL;
        if (tall) {
            cw = MAX(width, kg_measure(c, ACROSS, -1, nat_w));
            ch = MAX(height, kg_measure(c, DOWN, cw, nat_h));
        } else {
            ch = MAX(height, kg_measure(c, DOWN, -1, nat_h));
            cw = MAX(width, kg_measure(c, ACROSS, ch, nat_w));
        }
    }
    g_object_freeze_notify(G_OBJECT(w));
    kg_set_scrolling(f->hadjustment, cw, width);
    kg_set_scrolling(f->vadjustment, ch, height);
    g_object_thaw_notify(G_OBJECT(w));
    if (f->child && gtk_widget_should_layout(f->child))
        kg_put_at(f->child, f->hadjustment ? -round(A(f->hadjustment)->value) : 0,
                  f->vadjustment ? -round(A(f->vadjustment)->value) : 0, cw, ch);
}
static void viewport_moved(GtkAdjustment *a, GtkWidget *w) {
    gtk_widget_queue_allocate(w);
}
/* A property for an adjustment. There is always one, and it is followed. */
void kg_scroll_property(GtkWidget *w, GtkAdjustment *a, gulong *id, GCallback f) {
    if (a)
        *id = g_signal_connect_object(a, "value-changed", f, w, 0);
    gtk_widget_queue_allocate(w);
}
/* There is always one. */
void gtk_viewport_set_hadjustment(GtkViewport *w, GtkAdjustment *a) {
    gtk_viewport__put_hadjustment(w, a ? a : gtk_adjustment_new(0, 0, 0, 0, 0, 0));
}
void gtk_viewport_set_vadjustment(GtkViewport *w, GtkAdjustment *a) {
    gtk_viewport__put_vadjustment(w, a ? a : gtk_adjustment_new(0, 0, 0, 0, 0, 0));
}
void gtk_viewport__changed(GtkViewport *v, int prop) {
    if (prop == P_GTK_VIEWPORT_HADJUSTMENT || prop == P_GTK_VIEWPORT_VADJUSTMENT) {
        GtkAdjustment *a = prop == P_GTK_VIEWPORT_HADJUSTMENT ? V(v)->hadjustment : V(v)->vadjustment;
        kg_scroll_property(GTK_WIDGET(v), a, &V(v)->ids[0], G_CALLBACK(viewport_moved));
    } else {
        gtk_widget_queue_resize(GTK_WIDGET(v));
    }
}
void gtk_viewport__init(GtkViewport *v) {
    V(v)->scroll_to_focus = TRUE;
    gtk_widget_set_overflow(GTK_WIDGET(v), GTK_OVERFLOW_HIDDEN);
}
void gtk_viewport__class_init(GtkWidgetClass *c) {
    GTK_WIDGET_CLASS(c)->compute_expand = kg_children_expand;
    c->measure = viewport_measure;
    c->size_allocate = viewport_allocate;
    gtk_widget_class_set_css_name(c, "viewport");
}
static void reach(GtkAdjustment *a, double from, double size) {
    if (!a)
        return;
    double v = A(a)->value, page = A(a)->page_size;
    if (from + size > v + page)
        v = MIN(from + size - page, from);
    if (from < v)
        v = from;
    gtk_adjustment_set_value(a, v);
}
void gtk_viewport_scroll_to(GtkViewport *v, GtkWidget *w, GtkScrollInfo *info) {
    graphene_rect_t r;
    if (V(v)->child && gtk_widget_compute_bounds(w, V(v)->child, &r)) {
        reach(V(v)->hadjustment, r.origin.x, r.size.width);
        reach(V(v)->vadjustment, r.origin.y, r.size.height);
    }
    if (info)
        gtk_scroll_info_unref(info);
}
/* The focus went to this widget, so it should be seen. */
void kg_scroll_to_focus(GtkWidget *w) {
    for (GtkWidget *at = W(w)->parent; at; at = W(at)->parent)
        if (GTK_IS_LIST_BASE(at))
            kg_list_reach(at, w);
        else if (GTK_IS_VIEWPORT(at) && V(at)->scroll_to_focus && w != V(at)->child)
            gtk_viewport_scroll_to(GTK_VIEWPORT(at), w, NULL);
}

/* ---- GtkScrolledWindow ---- */

#define X(s) GTK_SCROLLED_WINDOW_P(s)

static GtkAdjustment *scrolled_by(GtkScrolledWindow *s, int down) {
    return down ? X(s)->vadjustment : X(s)->hadjustment;
}
static GtkPolicyType policy(GtkScrolledWindow *s, int down) {
    return down ? X(s)->vscrollbar_policy : X(s)->hscrollbar_policy;
}
static gboolean bar_needed(GtkScrolledWindow *s, int down) {
    GtkAdjustment *a = scrolled_by(s, down);
    GtkPolicyType p = policy(s, down);
    if (p == GTK_POLICY_ALWAYS)
        return TRUE;
    return p == GTK_POLICY_AUTOMATIC && a && A(a)->upper - A(a)->lower > A(a)->page_size + 0.5;
}
static void scrolled_measure(GtkWidget *w, GtkOrientation o, int f, int *min, int *nat, int *mb, int *nb) {
    GtkScrolledWindow *s = GTK_SCROLLED_WINDOW(w);
    GtkScrolledWindowFields *x = X(s);
    int down = o == DOWN, a = 0, b = 0, across = down ? 0 : 1;
    int lowest = down ? x->min_content_height : x->min_content_width;
    int most = down ? x->max_content_height : x->max_content_width;
    gboolean whole = down ? x->propagate_natural_height : x->propagate_natural_width;
    GtkPolicyType p = policy(s, down);
    /* The other bar takes room, unless it is above the content. */
    int bar = !x->overlay_scrolling && policy(s, across) != GTK_POLICY_NEVER && policy(s, across) != GTK_POLICY_EXTERNAL
                  ? kg_measure(x->bars[across], o, -1, FALSE) : 0;
    if (x->child && gtk_widget_get_visible(x->child))
        gtk_widget_measure(x->child, o, policy(s, across) == GTK_POLICY_NEVER ? f : -1, &a, &b, NULL, NULL);
    if (p != GTK_POLICY_NEVER) {
        int least = p == GTK_POLICY_EXTERNAL ? 0 : kg_measure(x->bars[down], o, -1, FALSE);
        GtkBorder in = {0};
        if (GTK_IS_SCROLLABLE(x->child))
            gtk_scrollable_get_border(GTK_SCROLLABLE(x->child), &in);
        least += down ? in.top + in.bottom : in.left + in.right;
        b = whole ? MAX(b, least) : least;
        a = least;
    }
    if (lowest > 0)
        a = MAX(a, lowest), b = MAX(b, lowest);
    if (most >= 0)
        b = MIN(b, MAX(most, lowest));
    *min = a + bar;
    *nat = MAX(a, b) + bar;
}
/* Only the content counts, not the bars. */
static void scrolled_expand(GtkWidget *w, gboolean *h, gboolean *v) {
    GtkWidget *c = X(w)->child;
    *h = c && gtk_widget_compute_expand(c, ACROSS);
    *v = c && gtk_widget_compute_expand(c, DOWN);
}
static void scrolled_allocate(GtkWidget *w, int width, int height, int baseline) {
    GtkScrolledWindow *s = GTK_SCROLLED_WINDOW(w);
    GtkScrolledWindowFields *x = X(s);
    int bw = kg_measure(x->bars[1], ACROSS, -1, FALSE), bh = kg_measure(x->bars[0], DOWN, -1, FALSE);
    gboolean left = x->window_placement == GTK_CORNER_TOP_RIGHT || x->window_placement == GTK_CORNER_BOTTOM_RIGHT;
    gboolean top = x->window_placement == GTK_CORNER_BOTTOM_LEFT || x->window_placement == GTK_CORNER_BOTTOM_RIGHT;
    x->busy = TRUE;
    /* A bar takes room from the content, which can make it need the other. */
    for (int i = 0; i < 3; i++) {
        int right = !x->overlay_scrolling && x->shown[1] ? bw : 0, below = !x->overlay_scrolling && x->shown[0] ? bh : 0;
        if (x->child && gtk_widget_should_layout(x->child))
            kg_put_at(x->child, left ? right : 0, top ? below : 0, MAX(width - right, 0), MAX(height - below, 0));
        gboolean h = bar_needed(s, 0), v = bar_needed(s, 1);
        if (h == x->shown[0] && v == x->shown[1])
            break;
        /* Not back and forth */
        x->shown[0] = i ? h || x->shown[0] : h;
        x->shown[1] = i ? v || x->shown[1] : v;
        if (x->overlay_scrolling)
            break;
    }
    for (int d = 0; d < 2; d++)
        gtk_widget_set_child_visible(x->bars[d], x->shown[d]);
    if (x->shown[0])
        kg_put_at(x->bars[0], left && x->shown[1] ? bw : 0, top ? 0 : height - bh, width - (x->shown[1] ? bw : 0), bh);
    if (x->shown[1]) {
        /* Not beside what stays in its place, such as titles of columns. */
        GtkBorder b = {0};
        if (GTK_IS_SCROLLABLE(x->child))
            gtk_scrollable_get_border(GTK_SCROLLABLE(x->child), &b);
        kg_put_at(x->bars[1], left ? 0 : width - bw, b.top + (top && x->shown[0] ? bh : 0), bw,
                  MAX(0, height - b.top - b.bottom - (x->shown[0] ? bh : 0)));
    }
    x->busy = FALSE;
}

/* Bars above the content only show while they are of use. */
#define STAYS (1500 * 1000)
static gboolean fade_bars(GtkWidget *w, GdkFrameClock *c, gpointer in) {
    double step = moves(w) ? 1 / 12.0 : 1;
    X(w)->seen = CLAMP(X(w)->seen + (in ? step : -step / 2), 0, 1);
    for (int d = 0; d < 2; d++)
        gtk_widget_set_opacity(X(w)->bars[d], X(w)->overlay_scrolling ? X(w)->seen : 1);
    if (X(w)->seen > 0 && X(w)->seen < 1)
        return G_SOURCE_CONTINUE;
    X(w)->tick = 0;
    return G_SOURCE_REMOVE;
}
static void start_fade(GtkWidget *w, gboolean in) {
    if (X(w)->tick)
        gtk_widget_remove_tick_callback(w, X(w)->tick);
    X(w)->tick = gtk_widget_add_tick_callback(w, fade_bars, GINT_TO_POINTER(in), NULL);
}
static gboolean bars_idle(gpointer w) {
    gint64 left = X(w)->in_use + STAYS - g_get_monotonic_time();
    for (int d = 0; d < 2; d++)
        if (gtk_widget_has_css_class(X(w)->bars[d], "hovering"))
            left = STAYS;
    X(w)->wait = left > 0 ? g_timeout_add(left / 1000 + 1, bars_idle, w) : 0;
    if (left <= 0)
        start_fade(w, FALSE);
    return G_SOURCE_REMOVE;
}
static void use_bars(GtkScrolledWindow *s) {
    GtkScrolledWindowFields *x = X(s);
    if (!W(s)->mapped || !(x->shown[0] || x->shown[1]))
        return;
    x->in_use = g_get_monotonic_time();
    if (!x->wait) {
        x->wait = g_timeout_add(STAYS / 1000, bars_idle, s);
        start_fade(GTK_WIDGET(s), TRUE);
    }
}
/* They are thin until the pointer is close. */
static void bars_pointer(GtkEventController *c, double x, double y, GtkScrolledWindow *s) {
    for (int d = 0; d < 2; d++) {
        graphene_rect_t r;
        GtkWidget *bar = X(s)->bars[d];
        gboolean held = gtk_widget_get_state_flags(bar) & GTK_STATE_FLAG_ACTIVE;
        gboolean near = X(s)->shown[d] && gtk_widget_compute_bounds(bar, GTK_WIDGET(s), &r) && x >= r.origin.x - 5 &&
                        y >= r.origin.y - 5 && x < r.origin.x + r.size.width + 5 && y < r.origin.y + r.size.height + 5;
        kg_class_if(bar, "hovering", held || near);
    }
    use_bars(s);
}
static void bars_leave(GtkEventController *c, GtkScrolledWindow *s) {
    for (int d = 0; d < 2; d++)
        if (!(gtk_widget_get_state_flags(X(s)->bars[d]) & GTK_STATE_FLAG_ACTIVE))
            gtk_widget_remove_css_class(X(s)->bars[d], "hovering");
}
void gtk_scrolled_window__finalize(GtkScrolledWindow *s) {
    g_clear_handle_id(&X(s)->wait, g_source_remove);
}
static void scrolled_adjusted(GtkAdjustment *a, GtkScrolledWindow *s) {
    if (!X(s)->busy && (bar_needed(s, 0) != X(s)->shown[0] || bar_needed(s, 1) != X(s)->shown[1]))
        gtk_widget_queue_allocate(GTK_WIDGET(s));
}
static void scrolled_moved(GtkAdjustment *a, GtkScrolledWindow *s) {
    int down = a == X(s)->vadjustment;
    double v = A(a)->value, end = A(a)->upper - A(a)->page_size;
    if (!X(s)->busy && v != X(s)->last[down] && end > A(a)->lower) {
        if (v <= A(a)->lower)
            g_signal_emit_by_name(s, "edge-reached", down ? GTK_POS_TOP : GTK_POS_LEFT);
        else if (v >= end)
            g_signal_emit_by_name(s, "edge-reached", down ? GTK_POS_BOTTOM : GTK_POS_RIGHT);
    }
    if (v != X(s)->last[down])
        use_bars(s);
    X(s)->last[down] = v;
}
static gboolean scroll_by(GtkScrolledWindow *s, int down, double d, gboolean pixels) {
    GtkAdjustment *a = scrolled_by(s, down);
    if (!a || !d || policy(s, down) == GTK_POLICY_NEVER)
        return FALSE;
    double old = A(a)->value, end = MAX(A(a)->upper - A(a)->page_size, A(a)->lower);
    double to = old + d * (pixels ? 1 : pow(A(a)->page_size, 2.0 / 3));
    if (end <= A(a)->lower)
        return FALSE;
    if (to < A(a)->lower || to > end)
        g_signal_emit_by_name(s, "edge-overshot",
                              down ? (d < 0 ? GTK_POS_TOP : GTK_POS_BOTTOM) : d < 0 ? GTK_POS_LEFT : GTK_POS_RIGHT);
    gtk_adjustment_set_value(a, to);
    return A(a)->value != old;
}
static gboolean scrolled_wheel(GtkEventControllerScroll *c, double dx, double dy, GtkScrolledWindow *s) {
    gboolean pixels = gtk_event_controller_scroll_get_unit(c) == GDK_SCROLL_UNIT_SURFACE;
    GdkModifierType m = gtk_event_controller_get_current_event_state(GTK_EVENT_CONTROLLER(c));
    if (m & GDK_SHIFT_MASK) {
        double t = dx;
        dx = dy, dy = t;
    }
    if (m & (GDK_CONTROL_MASK | GDK_ALT_MASK))
        return FALSE;
    gboolean h = scroll_by(s, 0, dx, pixels), v = scroll_by(s, 1, dy, pixels);
    return h || v;
}
static gboolean scroll_child(GtkScrolledWindow *s, GtkScrollType t, gboolean across, gpointer data) {
    GtkAdjustment *a = scrolled_by(s, !across);
    double v = A(a)->value;
    switch (t) {
        case GTK_SCROLL_STEP_BACKWARD:
        case GTK_SCROLL_STEP_UP:
        case GTK_SCROLL_STEP_LEFT:
            v -= A(a)->step_increment;
            break;
        case GTK_SCROLL_STEP_FORWARD:
        case GTK_SCROLL_STEP_DOWN:
        case GTK_SCROLL_STEP_RIGHT:
            v += A(a)->step_increment;
            break;
        case GTK_SCROLL_PAGE_BACKWARD:
        case GTK_SCROLL_PAGE_UP:
        case GTK_SCROLL_PAGE_LEFT:
            v -= A(a)->page_increment;
            break;
        case GTK_SCROLL_PAGE_FORWARD:
        case GTK_SCROLL_PAGE_DOWN:
        case GTK_SCROLL_PAGE_RIGHT:
            v += A(a)->page_increment;
            break;
        case GTK_SCROLL_START:
            v = A(a)->lower;
            break;
        case GTK_SCROLL_END:
            v = A(a)->upper;
            break;
        default:
            break;
    }
    gtk_adjustment_set_value(a, v);
    return TRUE;
}
static void follow_adjustment(GtkScrolledWindow *s, int down) {
    GtkAdjustment *a = scrolled_by(s, down);
    if (!a)
        return;
    gtk_scrollbar_set_adjustment(GTK_SCROLLBAR(X(s)->bars[down]), a);
    g_signal_connect_object(a, "changed", G_CALLBACK(scrolled_adjusted), s, 0);
    g_signal_connect_object(a, "value-changed", G_CALLBACK(scrolled_moved), s, 0);
    if (X(s)->child)
        g_object_set(X(s)->child, down ? "vadjustment" : "hadjustment", a, NULL);
}
void gtk_scrolled_window_set_child(GtkScrolledWindow *s, GtkWidget *child) {
    if (child && X(s)->child == child)
        return;
    if (child && X(s)->own_view && GTK_IS_VIEWPORT(X(s)->child) && V(X(s)->child)->child == child)
        return;
    if (X(s)->child) {
        if (X(s)->own_view)
            gtk_viewport_set_child(GTK_VIEWPORT(X(s)->child), NULL);
        g_object_set(X(s)->child, "hadjustment", NULL, "vadjustment", NULL, NULL);
        gtk_widget_unparent(X(s)->child);
    }
    X(s)->own_view = child && !GTK_IS_SCROLLABLE(child);
    if (X(s)->own_view) {
        GtkWidget *v = gtk_viewport_new(NULL, NULL);
        gtk_viewport_set_child(GTK_VIEWPORT(v), child);
        child = v;
    }
    gtk_scrolled_window__put_child(s, child);
}
/* There is always one. */
void gtk_scrolled_window_set_hadjustment(GtkScrolledWindow *w, GtkAdjustment *a) {
    gtk_scrolled_window__put_hadjustment(w, a ? a : gtk_adjustment_new(0, 0, 0, 0, 0, 0));
}
void gtk_scrolled_window_set_vadjustment(GtkScrolledWindow *w, GtkAdjustment *a) {
    gtk_scrolled_window__put_vadjustment(w, a ? a : gtk_adjustment_new(0, 0, 0, 0, 0, 0));
}
void gtk_scrolled_window__changed(GtkScrolledWindow *s, int prop) {
    GtkWidget *me = GTK_WIDGET(s), *c = X(s)->child;
    switch (prop) {
        case P_GTK_SCROLLED_WINDOW_CHILD:
            if (c && !GTK_IS_SCROLLABLE(c)) { /* through the property */
                g_object_ref(c);
                gtk_scrolled_window__put_child(s, NULL);
                gtk_scrolled_window_set_child(s, c);
                g_object_unref(c);
                return;
            }
            if (c) {
                g_object_set(c, "hadjustment", X(s)->hadjustment, "vadjustment", X(s)->vadjustment, NULL);
                gtk_widget_insert_after(c, me, NULL);
            }
            break;
        case P_GTK_SCROLLED_WINDOW_HADJUSTMENT:
        case P_GTK_SCROLLED_WINDOW_VADJUSTMENT: {
            int down = prop == P_GTK_SCROLLED_WINDOW_VADJUSTMENT;
            if (scrolled_by(s, down))
                follow_adjustment(s, down);
            break;
        }
        case P_GTK_SCROLLED_WINDOW_HAS_FRAME:
            kg_class_if(me, "frame", X(s)->has_frame);
            break;
        case P_GTK_SCROLLED_WINDOW_OVERLAY_SCROLLING:
            for (int d = 0; d < 2; d++)
                kg_class_if(X(s)->bars[d], "overlay-indicator", X(s)->overlay_scrolling),
                    gtk_widget_set_opacity(X(s)->bars[d], X(s)->overlay_scrolling ? X(s)->seen : 1);
            break;
    }
    gtk_widget_queue_resize(me);
}
void gtk_scrolled_window__init(GtkScrolledWindow *s) {
    GtkWidget *me = GTK_WIDGET(s);
    for (int d = 0; d < 2; d++) {
        GtkAdjustment *a = gtk_adjustment_new(0, 0, 0, 0, 0, 0);
        X(s)->bars[d] = gtk_scrollbar_new(d ? DOWN : ACROSS, a);
        gtk_widget_add_css_class(X(s)->bars[d], d ? "right" : "bottom");
        gtk_widget_add_css_class(X(s)->bars[d], "overlay-indicator");
        gtk_widget_set_opacity(X(s)->bars[d], 0);
        gtk_widget_set_child_visible(X(s)->bars[d], FALSE);
        gtk_widget_set_parent(X(s)->bars[d], me);
        if (d)
            gtk_scrolled_window__put_vadjustment(s, a);
        else
            gtk_scrolled_window__put_hadjustment(s, a);
    }
    GtkEventController *c = gtk_event_controller_scroll_new(GTK_EVENT_CONTROLLER_SCROLL_BOTH_AXES);
    g_signal_connect(c, "scroll", G_CALLBACK(scrolled_wheel), s);
    gtk_widget_add_controller(me, c);
    c = gtk_event_controller_motion_new();
    gtk_event_controller_set_propagation_phase(c, GTK_PHASE_CAPTURE);
    g_signal_connect(c, "motion", G_CALLBACK(bars_pointer), s);
    g_signal_connect(c, "leave", G_CALLBACK(bars_leave), s);
    gtk_widget_add_controller(me, c);
    g_signal_connect(s, "scroll-child", G_CALLBACK(scroll_child), NULL);
    gtk_widget_set_overflow(me, GTK_OVERFLOW_HIDDEN);
}
static void scroll_key(GtkWidgetClass *c, guint key, GtkScrollType t, gboolean across) {
    gtk_widget_class_add_binding_signal(c, key, GDK_CONTROL_MASK, "scroll-child", "(ib)", t, across);
}
void gtk_scrolled_window__class_init(GtkWidgetClass *c) {
    c->measure = scrolled_measure;
    c->compute_expand = scrolled_expand;
    c->size_allocate = scrolled_allocate;
    scroll_key(c, GDK_KEY_Left, GTK_SCROLL_STEP_BACKWARD, TRUE);
    scroll_key(c, GDK_KEY_Right, GTK_SCROLL_STEP_FORWARD, TRUE);
    scroll_key(c, GDK_KEY_Up, GTK_SCROLL_STEP_BACKWARD, FALSE);
    scroll_key(c, GDK_KEY_Down, GTK_SCROLL_STEP_FORWARD, FALSE);
    scroll_key(c, GDK_KEY_Page_Up, GTK_SCROLL_PAGE_BACKWARD, TRUE);
    scroll_key(c, GDK_KEY_Page_Down, GTK_SCROLL_PAGE_FORWARD, TRUE);
    scroll_key(c, GDK_KEY_Home, GTK_SCROLL_START, FALSE);
    scroll_key(c, GDK_KEY_End, GTK_SCROLL_END, FALSE);
    gtk_widget_class_set_css_name(c, "scrolledwindow");
}
void gtk_scrolled_window_set_policy(GtkScrolledWindow *s, GtkPolicyType h, GtkPolicyType v) {
    gtk_scrolled_window__put_hscrollbar_policy(s, h);
    gtk_scrolled_window__put_vscrollbar_policy(s, v);
}
void gtk_scrolled_window_get_policy(GtkScrolledWindow *s, GtkPolicyType *h, GtkPolicyType *v) {
    if (h)
        *h = X(s)->hscrollbar_policy;
    if (v)
        *v = X(s)->vscrollbar_policy;
}
GtkWidget *gtk_scrolled_window_get_hscrollbar(GtkScrolledWindow *s) {
    return X(s)->bars[0];
}
GtkWidget *gtk_scrolled_window_get_vscrollbar(GtkScrolledWindow *s) {
    return X(s)->bars[1];
}
void gtk_scrolled_window_set_placement(GtkScrolledWindow *s, GtkCornerType c) {
    gtk_scrolled_window__put_window_placement(s, c);
}
GtkCornerType gtk_scrolled_window_get_placement(GtkScrolledWindow *s) {
    return X(s)->window_placement;
}
void gtk_scrolled_window_unset_placement(GtkScrolledWindow *s) {
    gtk_scrolled_window__put_window_placement(s, GTK_CORNER_TOP_LEFT);
}

/* ---- GtkPaned ---- */

#define P(p) GTK_PANED_P(p)

static int handle_size(GtkPaned *p) {
    GtkPanedFields *f = P(p);
    if (!f->start_child || !f->end_child || !gtk_widget_get_visible(f->start_child) || !gtk_widget_get_visible(f->end_child))
        return 0;
    return MAX(kg_measure(f->handle, f->orientation, -1, FALSE), 1);
}
static void paned_measure(GtkWidget *w, GtkOrientation o, int size, int *min, int *nat, int *mb, int *nb) {
    GtkPaned *p = GTK_PANED(w);
    GtkPanedFields *f = P(p);
    GtkWidget *kids[] = {f->start_child, f->end_child};
    gboolean shrinks[] = {f->shrink_start_child, f->shrink_end_child};
    for (int i = 0; i < 2; i++) {
        int a, b;
        if (!kids[i] || !gtk_widget_get_visible(kids[i]))
            continue;
        gtk_widget_measure(kids[i], o, o == f->orientation ? size : -1, &a, &b, NULL, NULL);
        if (o == f->orientation) {
            *min += shrinks[i] ? 0 : a;
            *nat += b;
        } else {
            *min = MAX(*min, a);
            *nat = MAX(*nat, b);
        }
    }
    if (o == f->orientation) {
        *min += handle_size(p);
        *nat += handle_size(p);
    }
}
static void paned_allocate(GtkWidget *w, int width, int height, int baseline) {
    GtkPaned *p = GTK_PANED(w);
    GtkPanedFields *f = P(p);
    gboolean across = f->orientation == ACROSS;
    int all = across ? width : height, side = across ? height : width, bar = handle_size(p);
    GtkWidget *a = f->start_child, *b = f->end_child;
    gtk_widget_set_child_visible(f->handle, bar > 0);
    if (!bar) {
        GtkWidget *only = a && gtk_widget_get_visible(a) ? a : b;
        if (only && gtk_widget_should_layout(only))
            kg_put_at(only, 0, 0, width, height);
        return;
    }
    int least_a = kg_measure(a, f->orientation, side, FALSE), least_b = kg_measure(b, f->orientation, side, FALSE);
    int room = MAX(all - bar, 0);
    int low = f->shrink_start_child ? 0 : least_a, high = room - (f->shrink_end_child ? 0 : least_b);
    int at = f->position;
    if (!f->position_set) {
        int na = kg_measure(a, f->orientation, side, TRUE), nb = kg_measure(b, f->orientation, side, TRUE);
        if (f->resize_start_child == f->resize_end_child)
            at = na + nb ? (gint64) room * na / (na + nb) : room / 2;
        else
            at = f->resize_start_child ? room - nb : na;
    } else if (f->space > 0 && f->space != room) {
        if (f->resize_start_child && f->resize_end_child)
            at = round((double) f->last * room / f->space);
        else if (f->resize_start_child)
            at = f->last + room - f->space;
    }
    at = CLAMP(at, low, MAX(high, low));
    f->space = room;
    f->last = at;
    g_object_freeze_notify(G_OBJECT(p));
    if (f->min_position != low)
        f->min_position = low, g_object_notify(G_OBJECT(p), "min-position");
    if (f->max_position != MAX(high, low))
        f->max_position = MAX(high, low), g_object_notify(G_OBJECT(p), "max-position");
    if (f->position != at)
        f->position = at, g_object_notify(G_OBJECT(p), "position");
    g_object_thaw_notify(G_OBJECT(p));
    int sa = MAX(at, least_a), sb = MAX(room - at, least_b);
    if (across) {
        kg_put_at(a, at - sa, 0, sa, height);
        kg_put_at(f->handle, at, 0, bar, height);
        kg_put_at(b, at + bar, 0, sb, height);
    } else {
        kg_put_at(a, 0, at - sa, width, sa);
        kg_put_at(f->handle, 0, at, width, bar);
        kg_put_at(b, 0, at + bar, width, sb);
    }
}
static gboolean on_handle(GtkPaned *p, double x, double y) {
    double at = P(p)->orientation == ACROSS ? x : y, slack = P(p)->wide_handle ? 2 : 4;
    int bar = handle_size(p);
    return bar && at >= P(p)->position - slack && at < P(p)->position + bar + slack;
}
static void paned_begin(GtkGestureDrag *g, double x, double y, GtkPaned *p) {
    if (!on_handle(p, x, y)) {
        gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_DENIED);
        return;
    }
    gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
    P(p)->dragging = TRUE;
    P(p)->grab = P(p)->position;
}
static void paned_update(GtkGestureDrag *g, double dx, double dy, GtkPaned *p) {
    if (P(p)->dragging)
        gtk_paned_set_position(p, CLAMP(P(p)->grab + (P(p)->orientation == ACROSS ? dx : dy), P(p)->min_position,
                                        P(p)->max_position));
}
static void paned_end(GtkGestureDrag *g, double dx, double dy, GtkPaned *p) {
    P(p)->dragging = FALSE;
}
static void paned_motion(GtkEventControllerMotion *c, double x, double y, GtkPaned *p) {
    gboolean on = on_handle(p, x, y) || P(p)->dragging;
    gtk_widget_set_cursor_from_name(GTK_WIDGET(p), !on ? NULL : P(p)->orientation == ACROSS ? "col-resize" : "row-resize");
}
void gtk_paned_set_position(GtkPaned *p, int at) {
    P(p)->space = 0;
    if (at >= 0)
        gtk_paned__put_position(p, at);
    gtk_paned__put_position_set(p, at >= 0);
    gtk_widget_queue_allocate(GTK_WIDGET(p));
}
void gtk_paned__changed(GtkPaned *p, int prop) {
    if (prop == P_GTK_PANED_ORIENTATION) {
        kg_orientation_class(GTK_WIDGET(p));
        orient(P(p)->handle, P(p)->orientation == ACROSS ? DOWN : ACROSS);
    } else if (prop == P_GTK_PANED_WIDE_HANDLE) {
        kg_class_if(P(p)->handle, "wide", P(p)->wide_handle);
    } else if (prop == P_GTK_PANED_POSITION && !P(p)->position_set) {
        P(p)->position_set = TRUE;
    } else if (prop == P_GTK_PANED_START_CHILD && P(p)->start_child) {
        gtk_widget_insert_after(P(p)->start_child, GTK_WIDGET(p), NULL);
    }
    if (prop == P_GTK_PANED_POSITION)
        P(p)->space = 0;
    gtk_widget_queue_resize(GTK_WIDGET(p));
}
void gtk_paned__init(GtkPaned *p) {
    P(p)->handle = gtk_separator_new(DOWN);
    gtk_widget_remove_css_class(P(p)->handle, "vertical");
    gtk_widget_set_parent(P(p)->handle, GTK_WIDGET(p));
    kg_orientation_class(GTK_WIDGET(p));
    GtkGesture *g = gtk_gesture_drag_new();
    gtk_event_controller_set_propagation_phase(GTK_EVENT_CONTROLLER(g), GTK_PHASE_CAPTURE);
    g_signal_connect(g, "drag-begin", G_CALLBACK(paned_begin), p);
    g_signal_connect(g, "drag-update", G_CALLBACK(paned_update), p);
    g_signal_connect(g, "drag-end", G_CALLBACK(paned_end), p);
    gtk_widget_add_controller(GTK_WIDGET(p), GTK_EVENT_CONTROLLER(g));
    GtkEventController *m = gtk_event_controller_motion_new();
    g_signal_connect(m, "motion", G_CALLBACK(paned_motion), p);
    gtk_widget_add_controller(GTK_WIDGET(p), m);
    gtk_widget_set_overflow(GTK_WIDGET(p), GTK_OVERFLOW_HIDDEN);
}
void gtk_paned__class_init(GtkWidgetClass *c) {
    GTK_WIDGET_CLASS(c)->compute_expand = kg_children_expand;
    c->measure = paned_measure;
    c->size_allocate = paned_allocate;
    gtk_widget_class_set_css_name(c, "paned");
}

/* ---- GtkFrame and GtkAspectRatioFrame ---- */

#define F(f) GTK_FRAME_P(f)

static void frame_measure(GtkWidget *w, GtkOrientation o, int size, int *min, int *nat, int *mb, int *nb) {
    GtkWidget *kids[] = {F(w)->label_widget, F(w)->child};
    for (int i = 0; i < 2; i++) {
        int a, b;
        if (!kids[i] || !gtk_widget_get_visible(kids[i]))
            continue;
        gtk_widget_measure(kids[i], o, size, &a, &b, NULL, NULL);
        *min = o == DOWN ? *min + a : MAX(*min, a);
        *nat = o == DOWN ? *nat + b : MAX(*nat, b);
    }
}
static void frame_place(GtkFrame *w, GtkAllocation *a) {
    GtkWidget *l = F(w)->label_widget;
    int top = l && gtk_widget_get_visible(l) ? kg_measure(l, DOWN, W(w)->width, TRUE) : 0;
    *a = (GtkAllocation) {0, top, W(w)->width, MAX(W(w)->height - top, 0)};
}
static void frame_allocate(GtkWidget *w, int width, int height, int baseline) {
    GtkWidget *l = F(w)->label_widget;
    if (l && gtk_widget_should_layout(l)) {
        int n = MIN(kg_measure(l, ACROSS, -1, TRUE), width);
        kg_put_at(l, (width - n) * F(w)->label_xalign, 0, n, kg_measure(l, DOWN, n, TRUE));
    }
    if (F(w)->child && gtk_widget_should_layout(F(w)->child)) {
        GtkAllocation a;
        GTK_FRAME_GET_CLASS(w)->compute_child_allocation(GTK_FRAME(w), &a);
        gtk_widget_size_allocate(F(w)->child, &a, -1);
    }
}
void gtk_frame__init(GtkFrame *f) {
    gtk_widget_set_overflow(GTK_WIDGET(f), GTK_OVERFLOW_HIDDEN);
}
void gtk_frame__changed(GtkFrame *f, int prop) {
    if (prop == P_GTK_FRAME_LABEL) {
        GtkWidget *l = F(f)->label ? gtk_label_new(F(f)->label) : NULL;
        gtk_frame__put_label_widget(f, l);
    } else if (prop == P_GTK_FRAME_LABEL_WIDGET) {
        GtkWidget *l = F(f)->label_widget;
        for (GtkWidget *c = W(f)->first, *next; c; c = next) {
            next = W(c)->next;
            if (c != l && c != F(f)->child)
                gtk_widget_unparent(c);
        }
        if (l && !W(l)->parent)
            gtk_widget_set_parent(l, GTK_WIDGET(f));
    }
    gtk_widget_queue_resize(GTK_WIDGET(f));
}
void gtk_frame_set_label_align(GtkFrame *f, float x) {
    gtk_frame__put_label_xalign(f, x);
}
float gtk_frame_get_label_align(GtkFrame *f) {
    return F(f)->label_xalign;
}
void gtk_frame__class_init(GtkFrameClass *c) {
    GTK_WIDGET_CLASS(c)->compute_expand = kg_children_expand;
    GtkWidgetClass *w = GTK_WIDGET_CLASS(c);
    w->measure = frame_measure;
    w->size_allocate = frame_allocate;
    c->compute_child_allocation = frame_place;
    gtk_widget_class_set_css_name(w, "frame");
}

#define Q(f) GTK_ASPECT_FRAME_P(f)
static void aspect_allocate(GtkWidget *w, int width, int height, int baseline) {
    GtkWidget *c = Q(w)->child;
    if (!c || !gtk_widget_should_layout(c))
        return;
    double ratio = Q(w)->ratio;
    if (Q(w)->obey_child) {
        int nw = kg_measure(c, ACROSS, -1, TRUE), nh = kg_measure(c, DOWN, -1, TRUE);
        ratio = nw && nh ? (double) nw / nh : 1;
    }
    int cw = width, ch = height;
    if (ratio * height > width)
        ch = width / ratio + 0.5;
    else
        cw = ratio * height + 0.5;
    kg_put_at(c, Q(w)->xalign * (width - cw), Q(w)->yalign * (height - ch), cw, ch);
}
void gtk_aspect_frame__class_init(GtkWidgetClass *c) {
    GTK_WIDGET_CLASS(c)->compute_expand = kg_children_expand;
    c->measure = kg_bin_measure;
    c->size_allocate = aspect_allocate;
    gtk_widget_class_set_css_name(c, "aspectframe");
}
void gtk_aspect_frame__changed(GtkAspectFrame *f, int prop) {
    gtk_widget_queue_resize(GTK_WIDGET(f));
}

/* ---- GtkExpander ---- */

#define E(e) GTK_EXPANDER_P(e)

static void expander_toggle(GtkExpander *e) {
    gtk_expander_set_expanded(e, !E(e)->expanded);
}
static void expander_clicked(GtkGestureClick *g, int n, double x, double y, GtkExpander *e) {
    gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
    g_signal_emit_by_name(e, "activate");
}
void gtk_expander__changed(GtkExpander *e, int prop) {
    switch (prop) {
        case P_GTK_EXPANDER_EXPANDED:
            kg_state(E(e)->arrow, GTK_STATE_FLAG_CHECKED, E(e)->expanded);
            gtk_image_set_from_icon_name(GTK_IMAGE(W(E(e)->arrow)->first),
                                         E(e)->expanded ? "pan-down-symbolic" : "pan-end-symbolic");
            if (E(e)->child)
                gtk_widget_set_visible(E(e)->child, E(e)->expanded);
            break;
        case P_GTK_EXPANDER_CHILD:
            if (E(e)->child) {
                gtk_box_append(GTK_BOX(E(e)->box), E(e)->child);
                gtk_widget_set_visible(E(e)->child, E(e)->expanded);
            }
            break;
        case P_GTK_EXPANDER_LABEL_WIDGET:
            if (E(e)->label_widget)
                gtk_box_append(GTK_BOX(E(e)->title), E(e)->label_widget);
            break;
        case P_GTK_EXPANDER_LABEL:
        case P_GTK_EXPANDER_USE_UNDERLINE:
        case P_GTK_EXPANDER_USE_MARKUP:
            if (prop == P_GTK_EXPANDER_LABEL && !E(e)->label) {
                gtk_expander_set_label_widget(e, NULL);
                break;
            }
            if (!GTK_IS_LABEL(E(e)->label_widget))
                gtk_expander_set_label_widget(e, gtk_label_new(NULL));
            g_object_set(E(e)->label_widget, "use-underline", E(e)->use_underline, "use-markup", E(e)->use_markup, "label",
                         E(e)->label, NULL);
            break;
    }
}
/* These have a place of their own instead of being right below the expander. */
void gtk_expander_set_child(GtkExpander *e, GtkWidget *c) {
    if (E(e)->child && E(e)->child != c)
        gtk_box_remove(GTK_BOX(E(e)->box), E(e)->child);
    gtk_expander__put_child(e, c);
}
void gtk_expander_set_label_widget(GtkExpander *e, GtkWidget *c) {
    if (E(e)->label_widget && E(e)->label_widget != c)
        gtk_box_remove(GTK_BOX(E(e)->title), E(e)->label_widget);
    gtk_expander__put_label_widget(e, c);
}
GtkWidget *gtk_expander_new_with_mnemonic(const char *label) {
    return g_object_new(GTK_TYPE_EXPANDER, "label", label, "use-underline", TRUE, NULL);
}
void gtk_expander__init(GtkExpander *e) {
    GtkWidget *me = GTK_WIDGET(e);
    E(e)->box = gtk_box_new(DOWN, 0);
    E(e)->title = g_object_new(GTK_TYPE_BOX, "css-name", "title", NULL);
    E(e)->arrow = g_object_new(GTK_TYPE_BOX, "css-name", "expander", NULL);
    gtk_box_append(GTK_BOX(E(e)->arrow), gtk_image_new_from_icon_name("pan-end-symbolic"));
    gtk_box_append(GTK_BOX(E(e)->title), E(e)->arrow);
    gtk_box_append(GTK_BOX(E(e)->box), E(e)->title);
    gtk_widget_set_parent(E(e)->box, me);
    gtk_widget_set_focusable(me, TRUE);
    GtkGesture *g = gtk_gesture_click_new();
    g_signal_connect(g, "released", G_CALLBACK(expander_clicked), e);
    gtk_widget_add_controller(E(e)->title, GTK_EVENT_CONTROLLER(g));
}
void gtk_expander__class_init(GtkWidgetClass *c) {
    GTK_WIDGET_CLASS(c)->compute_expand = kg_children_expand;
    guint id = g_signal_lookup("activate", G_TYPE_FROM_CLASS(c));
    if (id) {
        g_signal_override_class_closure(id, G_TYPE_FROM_CLASS(c), g_cclosure_new(G_CALLBACK(expander_toggle), NULL, NULL));
        gtk_widget_class_set_activate_signal(c, id);
    }
    static const guint keys[] = {GDK_KEY_space, GDK_KEY_KP_Space, GDK_KEY_Return, GDK_KEY_KP_Enter};
    for (guint i = 0; i < G_N_ELEMENTS(keys); i++)
        gtk_widget_class_add_binding_signal(c, keys[i], 0, "activate", NULL);
    gtk_widget_class_set_layout_manager_type(c, GTK_TYPE_BIN_LAYOUT);
    gtk_widget_class_set_css_name(c, "expander-widget");
}

/* ---- GtkSearchBar ---- */

#define H(s) GTK_SEARCH_BAR_P(s)

static void search_close(GtkSearchBar *s) {
    gtk_search_bar_set_search_mode(s, FALSE);
}
static void search_changed(GtkSearchBar *s, gboolean on) {
    gtk_revealer_set_reveal_child(GTK_REVEALER(H(s)->revealer), on);
    if (!H(s)->entry)
        return;
    if (on)
        gtk_widget_grab_focus(GTK_WIDGET(H(s)->entry));
    else
        gtk_editable_set_text(H(s)->entry, "");
}
static gboolean search_key(GtkEventControllerKey *c, guint key, guint code, GdkModifierType m, GtkSearchBar *s) {
    if (!H(s)->entry || !gtk_widget_get_mapped(GTK_WIDGET(s)))
        return FALSE;
    if (H(s)->search_mode_enabled)
        return key == GDK_KEY_Escape ? search_close(s), TRUE : FALSE;
    GdkEvent *e = gtk_event_controller_get_current_event(GTK_EVENT_CONTROLLER(c));
    const char *text = kg_event_text(e);
    if (!text || !*text || g_unichar_iscntrl(g_utf8_get_char(text)) || *text == ' ' ||
        m & (GDK_CONTROL_MASK | GDK_ALT_MASK | GDK_SUPER_MASK))
        return FALSE;
    char *copy = g_strdup(text);
    gtk_search_bar_set_search_mode(s, TRUE);
    int at = 0;
    gtk_editable_insert_text(H(s)->entry, copy, -1, &at);
    gtk_editable_set_position(H(s)->entry, at);
    g_free(copy);
    return TRUE;
}
void gtk_search_bar_set_search_mode(GtkSearchBar *s, gboolean on) {
    gtk_search_bar__put_search_mode_enabled(s, on);
}
gboolean gtk_search_bar_get_search_mode(GtkSearchBar *s) {
    return H(s)->search_mode_enabled;
}
void gtk_search_bar_connect_entry(GtkSearchBar *s, GtkEditable *e) {
    if (H(s)->entry) {
        g_signal_handlers_disconnect_by_func(H(s)->entry, search_close, s);
        g_object_remove_weak_pointer(G_OBJECT(H(s)->entry), (gpointer *) &H(s)->entry);
    }
    H(s)->entry = e;
    if (!e)
        return;
    g_object_add_weak_pointer(G_OBJECT(e), (gpointer *) &H(s)->entry);
    if (GTK_IS_SEARCH_ENTRY(e))
        g_signal_connect_object(e, "stop-search", G_CALLBACK(search_close), s, G_CONNECT_SWAPPED);
}
void gtk_search_bar__changed(GtkSearchBar *s, int prop) {
    switch (prop) {
        case P_GTK_SEARCH_BAR_SEARCH_MODE_ENABLED:
            search_changed(s, H(s)->search_mode_enabled);
            break;
        case P_GTK_SEARCH_BAR_SHOW_CLOSE_BUTTON:
            gtk_widget_set_visible(H(s)->close, H(s)->show_close_button);
            break;
        case P_GTK_SEARCH_BAR_CHILD:
            if (H(s)->child)
                gtk_center_box_set_center_widget(GTK_CENTER_BOX(H(s)->box), H(s)->child);
            if (H(s)->child && GTK_IS_EDITABLE(H(s)->child))
                gtk_search_bar_connect_entry(s, GTK_EDITABLE(H(s)->child));
            break;
        case P_GTK_SEARCH_BAR_KEY_CAPTURE_WIDGET: {
            GtkWidget *w = H(s)->keys ? gtk_event_controller_get_widget(H(s)->keys) : NULL;
            if (w)
                gtk_widget_remove_controller(w, H(s)->keys);
            H(s)->keys = NULL;
            if (H(s)->key_capture_widget) {
                H(s)->keys = gtk_event_controller_key_new();
                gtk_event_controller_set_propagation_phase(H(s)->keys, GTK_PHASE_BUBBLE);
                g_signal_connect_object(H(s)->keys, "key-pressed", G_CALLBACK(search_key), s, 0);
                g_object_add_weak_pointer(G_OBJECT(H(s)->keys), (gpointer *) &H(s)->keys);
                gtk_widget_add_controller(H(s)->key_capture_widget, H(s)->keys);
            }
            break;
        }
    }
}
void gtk_search_bar_set_child(GtkSearchBar *s, GtkWidget *c) {
    if (H(s)->child && H(s)->child != c)
        gtk_center_box_set_center_widget(GTK_CENTER_BOX(H(s)->box), NULL);
    gtk_search_bar__put_child(s, c);
}
void gtk_search_bar__init(GtkSearchBar *s) {
    H(s)->revealer = gtk_revealer_new();
    H(s)->box = gtk_center_box_new();
    H(s)->close = gtk_button_new_from_icon_name("window-close-symbolic");
    gtk_widget_add_css_class(H(s)->close, "close");
    gtk_widget_set_visible(H(s)->close, FALSE);
    g_signal_connect_swapped(H(s)->close, "clicked", G_CALLBACK(search_close), s);
    gtk_center_box_set_end_widget(GTK_CENTER_BOX(H(s)->box), H(s)->close);
    gtk_revealer_set_child(GTK_REVEALER(H(s)->revealer), H(s)->box);
    gtk_widget_set_hexpand(H(s)->box, TRUE);
    gtk_widget_set_parent(H(s)->revealer, GTK_WIDGET(s));
}
void gtk_search_bar__finalize(GtkSearchBar *s) {
    if (H(s)->entry)
        g_object_remove_weak_pointer(G_OBJECT(H(s)->entry), (gpointer *) &H(s)->entry);
    if (H(s)->keys)
        g_object_remove_weak_pointer(G_OBJECT(H(s)->keys), (gpointer *) &H(s)->keys);
}
void gtk_search_bar__class_init(GtkWidgetClass *c) {
    GTK_WIDGET_CLASS(c)->compute_expand = kg_children_expand;
    gtk_widget_class_set_layout_manager_type(c, GTK_TYPE_BIN_LAYOUT);
    gtk_widget_class_set_css_name(c, "searchbar");
}

/* ---- GtkActionBar ---- */

#define AB(a) GTK_ACTION_BAR_P(a)
void gtk_action_bar__init(GtkActionBar *a) {
    AB(a)->revealer = gtk_revealer_new();
    AB(a)->box = gtk_center_box_new();
    AB(a)->start = gtk_box_new(ACROSS, 0);
    AB(a)->end = gtk_box_new(ACROSS, 0);
    gtk_widget_add_css_class(AB(a)->start, "start");
    gtk_widget_add_css_class(AB(a)->end, "end");
    gtk_center_box_set_start_widget(GTK_CENTER_BOX(AB(a)->box), AB(a)->start);
    gtk_center_box_set_end_widget(GTK_CENTER_BOX(AB(a)->box), AB(a)->end);
    gtk_revealer_set_transition_type(GTK_REVEALER(AB(a)->revealer), GTK_REVEALER_TRANSITION_TYPE_SLIDE_UP);
    gtk_revealer_set_child(GTK_REVEALER(AB(a)->revealer), AB(a)->box);
    gtk_revealer_set_reveal_child(GTK_REVEALER(AB(a)->revealer), TRUE);
    gtk_widget_set_parent(AB(a)->revealer, GTK_WIDGET(a));
}
void gtk_action_bar__class_init(GtkWidgetClass *c) {
    gtk_widget_class_set_layout_manager_type(c, GTK_TYPE_BIN_LAYOUT);
    gtk_widget_class_set_css_name(c, "actionbar");
}
void gtk_action_bar__changed(GtkActionBar *a, int prop) {
    gtk_revealer_set_reveal_child(GTK_REVEALER(AB(a)->revealer), AB(a)->revealed);
}
void gtk_action_bar_pack_start(GtkActionBar *a, GtkWidget *w) {
    gtk_box_append(GTK_BOX(AB(a)->start), w);
}
void gtk_action_bar_pack_end(GtkActionBar *a, GtkWidget *w) {
    gtk_box_prepend(GTK_BOX(AB(a)->end), w);
}
void gtk_action_bar_set_center_widget(GtkActionBar *a, GtkWidget *w) {
    gtk_center_box_set_center_widget(GTK_CENTER_BOX(AB(a)->box), w);
}
GtkWidget *gtk_action_bar_get_center_widget(GtkActionBar *a) {
    return gtk_center_box_get_center_widget(GTK_CENTER_BOX(AB(a)->box));
}
void gtk_action_bar_remove(GtkActionBar *a, GtkWidget *w) {
    if (W(w)->parent == AB(a)->start || W(w)->parent == AB(a)->end)
        gtk_box_remove(GTK_BOX(W(w)->parent), w);
    else if (w == gtk_action_bar_get_center_widget(a))
        gtk_action_bar_set_center_widget(a, NULL);
}

/* ---- GtkNotebook ---- */

#define N(n) GTK_NOTEBOOK_P(n)
#define NP(p) GTK_NOTEBOOK_PAGE_P(p)

static int book_find(GtkNotebook *n, GtkWidget *child) {
    for (guint i = 0; i < N(n)->list->len; i++)
        if (NP(N(n)->list->pdata[i])->child == child)
            return i;
    return -1;
}
static GtkNotebookPage *book_page(GtkNotebook *n, GtkWidget *child) {
    int i = book_find(n, child);
    return i < 0 ? NULL : N(n)->list->pdata[i];
}
static void tab_pressed(GtkGestureClick *g, int presses, double x, double y, GtkNotebookPage *p) {
    if (NP(p)->book) {
        gtk_notebook_set_current_page(NP(p)->book, book_find(NP(p)->book, NP(p)->child));
        gtk_widget_grab_focus(GTK_WIDGET(NP(p)->book));
    }
}
static void tabs_measure(GtkWidget *w, GtkOrientation o, int f, int *min, int *nat, int *mb, int *nb) {
    GtkNotebook *n = kg_place_data(w);
    gboolean beside = N(n)->tab_pos <= GTK_POS_RIGHT;
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next) {
        int m = kg_measure(c, o, -1, FALSE), x = kg_measure(c, o, -1, TRUE);
        if ((o == DOWN) != beside)
            *min = MAX(*min, m), *nat = MAX(*nat, x);
        else
            *min = N(n)->scrollable ? MAX(*min, m) : *min + m, *nat += x;
    }
}
/* One after another, and the current one can be seen. */
static void tabs_place(GtkWidget *w, int width, int height, int baseline) {
    GtkNotebook *n = kg_place_data(w);
    gboolean beside = N(n)->tab_pos <= GTK_POS_RIGHT;
    GtkOrientation o = beside ? DOWN : ACROSS;
    int room = beside ? height : width, all = 0, least = 0, growing = 0, at = 0, from = 0, to = 0;
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next) {
        all += kg_measure(c, o, -1, TRUE);
        least += kg_measure(c, o, -1, FALSE);
        growing += W(c)->hexpand;
    }
    double less = all > room && all > least ? MIN(1, (double) (all - room) / (all - least)) : 0;
    int spare = MAX(0, room - all), i = 0;
    int *sizes = g_newa(int, N(n)->list->len + 1);
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next, i++) {
        int like = kg_measure(c, o, -1, TRUE), size = like - floor((like - kg_measure(c, o, -1, FALSE)) * less);
        if (W(c)->hexpand) {
            size += spare / growing;
            spare -= spare / growing--;
        }
        sizes[i] = size;
        if (i == N(n)->page)
            from = at, to = at + size;
        at += size;
    }
    N(n)->scrolled = CLAMP(N(n)->scrolled, MAX(0, to - room), MAX(0, from));
    N(n)->scrolled = CLAMP(N(n)->scrolled, 0, MAX(0, at - room));
    gtk_widget_set_overflow(w, at > room ? GTK_OVERFLOW_HIDDEN : GTK_OVERFLOW_VISIBLE);
    at = -N(n)->scrolled, i = 0;
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next) {
        kg_put_at(c, beside ? 0 : at, beside ? at : 0, beside ? width : sizes[i], beside ? sizes[i] : height);
        at += sizes[i++];
    }
}
static void number_tabs(GtkNotebook *n) {
    for (guint i = 0; i < N(n)->list->len; i++) {
        GtkNotebookPage *p = N(n)->list->pdata[i];
        if (!NP(p)->tab) {
            char *text = NP(p)->tab_label ? g_strdup(NP(p)->tab_label) : g_strdup_printf("Page %u", i + 1);
            GtkWidget *l = W(NP(p)->box)->first;
            if (l)
                gtk_label_set_text(GTK_LABEL(l), text);
            else
                gtk_box_append(GTK_BOX(NP(p)->box), gtk_label_new(text));
            g_free(text);
        }
        kg_state(NP(p)->box, GTK_STATE_FLAG_CHECKED, (int) i == N(n)->page);
        gtk_widget_set_hexpand(NP(p)->box, NP(p)->tab_expand);
        if (NP(p)->position != (int) i) {
            NP(p)->position = i;
            g_object_notify(G_OBJECT(p), "position");
        }
    }
}
static void put_tab(GtkNotebookPage *p) {
    GtkWidget *box = NP(p)->box;
    while (W(box)->first)
        gtk_box_remove(GTK_BOX(box), W(box)->first);
    if (NP(p)->tab) {
        gtk_box_append(GTK_BOX(box), NP(p)->tab);
    }
}
static void switch_page(GtkNotebook *n, GtkWidget *child, guint i) {
    N(n)->page = i;
    gtk_stack_set_visible_child(GTK_STACK(N(n)->stack), child);
    number_tabs(n);
    gtk_widget_queue_allocate(N(n)->tabs);
    g_object_notify(G_OBJECT(n), "page");
}
int gtk_notebook_insert_page_menu(GtkNotebook *n, GtkWidget *child, GtkWidget *tab, GtkWidget *menu, int at) {
    GtkNotebookPage *p = g_object_new(GTK_TYPE_NOTEBOOK_PAGE, "child", child, "tab", tab, "menu", menu, NULL);
    if (at < 0 || at > (int) N(n)->list->len)
        at = N(n)->list->len;
    NP(p)->book = n;
    NP(p)->position = -1;
    NP(p)->box = g_object_new(GTK_TYPE_BOX, "css-name", "tab", NULL);
    gtk_widget_set_layout_manager(NP(p)->box, gtk_bin_layout_new());
    GtkGesture *g = gtk_gesture_click_new();
    g_signal_connect(g, "pressed", G_CALLBACK(tab_pressed), p);
    gtk_widget_add_controller(NP(p)->box, GTK_EVENT_CONTROLLER(g));
    put_tab(p);
    GtkWidget *before = at < (int) N(n)->list->len ? NP(N(n)->list->pdata[at])->box : NULL;
    gtk_widget_insert_before(NP(p)->box, N(n)->tabs, before);
    g_ptr_array_insert(N(n)->list, at, p);
    if (N(n)->page >= at && N(n)->list->len > 1)
        N(n)->page++;
    gtk_stack_add_child(GTK_STACK(N(n)->stack), child);
    number_tabs(n);
    if (N(n)->pages)
        g_list_model_items_changed(N(n)->pages, at, 0, 1);
    g_signal_emit_by_name(n, "page-added", child, at);
    if (N(n)->page < 0)
        gtk_notebook_set_current_page(n, at);
    return at;
}
void kg_notebook_add_page(GtkNotebook *n, GtkNotebookPage *from) {
    int at = gtk_notebook_insert_page_menu(n, NP(from)->child, NP(from)->tab, NP(from)->menu, -1);
    GtkNotebookPage *p = N(n)->list->pdata[at];
    g_object_set(p, "tab-expand", NP(from)->tab_expand, "tab-fill", NP(from)->tab_fill, "reorderable",
                 NP(from)->reorderable, "detachable", NP(from)->detachable, NULL);
    if (NP(from)->tab_label)
        g_object_set(p, "tab-label", NP(from)->tab_label, NULL);
}
int gtk_notebook_insert_page(GtkNotebook *n, GtkWidget *c, GtkWidget *tab, int at) {
    return gtk_notebook_insert_page_menu(n, c, tab, NULL, at);
}
int gtk_notebook_append_page(GtkNotebook *n, GtkWidget *c, GtkWidget *tab) {
    return gtk_notebook_insert_page_menu(n, c, tab, NULL, -1);
}
int gtk_notebook_append_page_menu(GtkNotebook *n, GtkWidget *c, GtkWidget *tab, GtkWidget *menu) {
    return gtk_notebook_insert_page_menu(n, c, tab, menu, -1);
}
int gtk_notebook_prepend_page(GtkNotebook *n, GtkWidget *c, GtkWidget *tab) {
    return gtk_notebook_insert_page_menu(n, c, tab, NULL, 0);
}
int gtk_notebook_prepend_page_menu(GtkNotebook *n, GtkWidget *c, GtkWidget *tab, GtkWidget *menu) {
    return gtk_notebook_insert_page_menu(n, c, tab, menu, 0);
}
void gtk_notebook_remove_page(GtkNotebook *n, int at) {
    if (at < 0)
        at = (int) N(n)->list->len - 1;
    if (at < 0 || at >= (int) N(n)->list->len)
        return;
    GtkNotebookPage *p = g_object_ref(N(n)->list->pdata[at]);
    GtkWidget *child = g_object_ref(NP(p)->child);
    int now = N(n)->page, left = N(n)->list->len - 1;
    if (now == at && left && !W(n)->dying)
        gtk_notebook_set_current_page(n, at < left ? at + 1 : at - 1);
    NP(p)->book = NULL;
    put_tab(p);
    if (NP(p)->tab && W(NP(p)->tab)->parent)
        gtk_box_remove(GTK_BOX(NP(p)->box), NP(p)->tab);
    gtk_widget_unparent(NP(p)->box);
    NP(p)->box = NULL;
    g_ptr_array_remove_index(N(n)->list, at);
    gtk_stack_remove(GTK_STACK(N(n)->stack), child);
    if (!left)
        N(n)->page = -1;
    else if (N(n)->page > at)
        N(n)->page--;
    number_tabs(n);
    if (N(n)->pages)
        g_list_model_items_changed(N(n)->pages, at, 1, 0);
    if (!W(n)->dying)
        g_signal_emit_by_name(n, "page-removed", child, at);
    g_object_unref(child);
    g_object_unref(p);
}
void gtk_notebook_detach_tab(GtkNotebook *n, GtkWidget *child) {
    gtk_notebook_remove_page(n, book_find(n, child));
}
void gtk_notebook_set_current_page(GtkNotebook *n, int at) {
    if (at < 0)
        at = (int) N(n)->list->len - 1;
    if (at < 0 || at >= (int) N(n)->list->len || at == N(n)->page)
        return;
    GtkWidget *c = NP(N(n)->list->pdata[at])->child;
    g_object_ref(n);
    g_signal_emit_by_name(n, "switch-page", c, at);
    g_object_unref(n);
}
int gtk_notebook_get_current_page(GtkNotebook *n) {
    return N(n)->page;
}
int gtk_notebook_get_n_pages(GtkNotebook *n) {
    return N(n)->list->len;
}
GtkWidget *gtk_notebook_get_nth_page(GtkNotebook *n, int at) {
    if (at < 0)
        at = (int) N(n)->list->len - 1;
    return at >= 0 && at < (int) N(n)->list->len ? NP(N(n)->list->pdata[at])->child : NULL;
}
GtkNotebookPage *gtk_notebook_get_page(GtkNotebook *n, GtkWidget *c) {
    return book_page(n, c);
}
int gtk_notebook_page_num(GtkNotebook *n, GtkWidget *c) {
    return book_find(n, c);
}
void gtk_notebook_next_page(GtkNotebook *n) {
    if (N(n)->page + 1 < (int) N(n)->list->len)
        gtk_notebook_set_current_page(n, N(n)->page + 1);
}
void gtk_notebook_prev_page(GtkNotebook *n) {
    if (N(n)->page > 0)
        gtk_notebook_set_current_page(n, N(n)->page - 1);
}
void gtk_notebook_reorder_child(GtkNotebook *n, GtkWidget *c, int to) {
    int from = book_find(n, c);
    if (from < 0)
        return;
    if (to < 0 || to >= (int) N(n)->list->len)
        to = (int) N(n)->list->len - 1;
    if (from == to)
        return;
    GtkWidget *shown = gtk_notebook_get_nth_page(n, MAX(N(n)->page, 0));
    gpointer p = g_object_ref(N(n)->list->pdata[from]);
    g_ptr_array_remove_index(N(n)->list, from);
    g_ptr_array_insert(N(n)->list, to, p);
    GtkWidget *before = to + 1 < (int) N(n)->list->len ? NP(N(n)->list->pdata[to + 1])->box : NULL;
    gtk_widget_insert_before(NP(p)->box, N(n)->tabs, before);
    N(n)->page = book_find(n, shown);
    number_tabs(n);
    if (N(n)->pages)
        g_list_model_items_changed(N(n)->pages, MIN(from, to), ABS(from - to) + 1, ABS(from - to) + 1);
    g_signal_emit_by_name(n, "page-reordered", c, to);
}
static guint book_selected(GtkWidget *w) {
    return N(w)->page < 0 ? GTK_INVALID_LIST_POSITION : (guint) N(w)->page;
}
static void book_select(GtkWidget *w, guint i) {
    gtk_notebook_set_current_page(GTK_NOTEBOOK(w), i);
}
GListModel *gtk_notebook_get_pages(GtkNotebook *n) {
    if (N(n)->pages)
        return g_object_ref(N(n)->pages);
    N(n)->pages = pages_new(GTK_WIDGET(n), N(n)->list, book_selected, book_select);
    g_object_add_weak_pointer(G_OBJECT(N(n)->pages), (gpointer *) &N(n)->pages);
    return N(n)->pages;
}

GtkWidget *gtk_notebook_get_tab_label(GtkNotebook *n, GtkWidget *c) {
    GtkNotebookPage *p = book_page(n, c);
    return p ? NP(p)->tab : NULL;
}
void gtk_notebook_set_tab_label(GtkNotebook *n, GtkWidget *c, GtkWidget *tab) {
    GtkNotebookPage *p = book_page(n, c);
    if (!p || NP(p)->tab == tab)
        return;
    GtkWidget *old = NP(p)->tab;
    if (old && W(old)->parent)
        gtk_box_remove(GTK_BOX(NP(p)->box), old);
    g_clear_object(&NP(p)->tab);
    NP(p)->tab = tab ? g_object_ref_sink(tab) : NULL;
    put_tab(p);
    number_tabs(n);
    g_object_notify(G_OBJECT(p), "tab");
}
void gtk_notebook_set_tab_label_text(GtkNotebook *n, GtkWidget *c, const char *text) {
    gtk_notebook_set_tab_label(n, c, text ? gtk_label_new(text) : NULL);
}
const char *gtk_notebook_get_tab_label_text(GtkNotebook *n, GtkWidget *c) {
    GtkWidget *t = gtk_notebook_get_tab_label(n, c);
    return t && GTK_IS_LABEL(t) ? gtk_label_get_text(GTK_LABEL(t)) : NULL;
}
void gtk_notebook_page__changed(GtkNotebookPage *p, int prop) {
    /* As in the real one, saying it before it is in a notebook has no effect. Apps look as if they knew. */
    if (!NP(p)->book && prop == P_GTK_NOTEBOOK_PAGE_TAB_EXPAND)
        NP(p)->tab_expand = FALSE;
    if (NP(p)->book && (prop == P_GTK_NOTEBOOK_PAGE_TAB_LABEL || prop == P_GTK_NOTEBOOK_PAGE_TAB_EXPAND))
        number_tabs(NP(p)->book);
}
GtkWidget *gtk_notebook_get_menu_label(GtkNotebook *n, GtkWidget *c) {
    GtkNotebookPage *p = book_page(n, c);
    return p ? NP(p)->menu : NULL;
}
void gtk_notebook_set_menu_label(GtkNotebook *n, GtkWidget *c, GtkWidget *w) {
    GtkNotebookPage *p = book_page(n, c);
    if (!p)
        return;
    g_clear_object(&NP(p)->menu);
    NP(p)->menu = w ? g_object_ref_sink(w) : NULL;
}
void gtk_notebook_set_menu_label_text(GtkNotebook *n, GtkWidget *c, const char *text) {
    gtk_notebook_set_menu_label(n, c, text ? gtk_label_new(text) : NULL);
}
const char *gtk_notebook_get_menu_label_text(GtkNotebook *n, GtkWidget *c) {
    GtkWidget *t = gtk_notebook_get_menu_label(n, c);
    return t && GTK_IS_LABEL(t) ? gtk_label_get_text(GTK_LABEL(t)) : NULL;
}
#define TAB_FLAG(name) \
    void gtk_notebook_set_tab_##name(GtkNotebook *n, GtkWidget *c, gboolean on) { \
        if (book_page(n, c)) \
            gtk_notebook_page__put_##name(book_page(n, c), on); \
    } \
    gboolean gtk_notebook_get_tab_##name(GtkNotebook *n, GtkWidget *c) { \
        return book_page(n, c) && NP(book_page(n, c))->name; \
    }
TAB_FLAG(reorderable)
TAB_FLAG(detachable)
void gtk_notebook_popup_enable(GtkNotebook *n) {
    gtk_notebook__put_enable_popup(n, TRUE);
}
void gtk_notebook_popup_disable(GtkNotebook *n) {
    gtk_notebook__put_enable_popup(n, FALSE);
}
void gtk_notebook_set_action_widget(GtkNotebook *n, GtkWidget *w, GtkPackType at) {
    if (N(n)->actions[at])
        gtk_widget_unparent(N(n)->actions[at]);
    N(n)->actions[at] = w;
    if (w)
        gtk_widget_insert_before(w, N(n)->header, at == GTK_PACK_START ? W(N(n)->header)->first : NULL);
}
GtkWidget *gtk_notebook_get_action_widget(GtkNotebook *n, GtkPackType at) {
    return N(n)->actions[at];
}
void gtk_notebook__changed(GtkNotebook *n, int prop) {
    GtkWidget *me = GTK_WIDGET(n);
    static const char *const sides[] = {"left", "right", "top", "bottom"};
    switch (prop) {
        case P_GTK_NOTEBOOK_SHOW_TABS:
            gtk_widget_set_visible(N(n)->header, N(n)->show_tabs);
            break;
        case P_GTK_NOTEBOOK_SHOW_BORDER:
            kg_class_if(me, "frame", N(n)->show_border);
            break;
        case P_GTK_NOTEBOOK_SCROLLABLE:
            gtk_widget_queue_resize(N(n)->tabs);
            break;
        case P_GTK_NOTEBOOK_PAGE: {
            int to = N(n)->page;
            N(n)->page = stack_find(GTK_STACK(N(n)->stack), S(N(n)->stack)->visible_child) < 0
                             ? -1 : book_find(n, S(N(n)->stack)->visible_child);
            gtk_notebook_set_current_page(n, to);
            break;
        }
        case P_GTK_NOTEBOOK_TAB_POS: {
            GtkPositionType at = N(n)->tab_pos;
            gboolean beside = at == GTK_POS_LEFT || at == GTK_POS_RIGHT, first = at == GTK_POS_LEFT || at == GTK_POS_TOP;
            for (int i = 0; i < 4; i++)
                kg_class_if(N(n)->header, sides[i], i == (int) at);
            orient((GtkWidget *) gtk_widget_get_layout_manager(me), beside ? ACROSS : DOWN);
            orient(N(n)->header, beside ? DOWN : ACROSS);
            gtk_widget_set_hexpand(N(n)->tabs, !beside);
            gtk_widget_set_vexpand(N(n)->tabs, beside);
            gtk_widget_queue_resize(N(n)->tabs);
            gtk_widget_insert_before(N(n)->header, me, first ? N(n)->stack : NULL);
            break;
        }
    }
}
static void notebook_dispose(GObject *o) {
    GtkNotebook *n = GTK_NOTEBOOK(o);
    W(n)->dying = 1;
    while (N(n)->list->len)
        gtk_notebook_remove_page(n, -1);
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->dispose(o);
}
static gboolean book_key(GtkWidget *w, GVariant *args, gpointer data) {
    int by = GPOINTER_TO_INT(data), count = N(w)->list->len;
    if (count > 1)
        gtk_notebook_set_current_page(GTK_NOTEBOOK(w), (N(w)->page + by + count) % count);
    return count > 1;
}
static gboolean book_arrow(GtkWidget *w, GVariant *args, gpointer data) {
    return gtk_widget_is_focus(w) && book_key(w, args, data);
}
void gtk_notebook__init(GtkNotebook *n) {
    GtkWidget *me = GTK_WIDGET(n);
    N(n)->list = g_ptr_array_new_with_free_func(g_object_unref);
    N(n)->page = -1;
    N(n)->header = g_object_new(GTK_TYPE_BOX, "css-name", "header", NULL);
    N(n)->tabs = kg_place("tabs", tabs_measure, tabs_place, n);
    N(n)->tab_pos = GTK_POS_TOP;
    gtk_widget_set_hexpand(N(n)->tabs, TRUE);
    gtk_box_append(GTK_BOX(N(n)->header), N(n)->tabs);
    gtk_widget_add_css_class(N(n)->header, "top");
    N(n)->stack = gtk_stack_new();
    gtk_widget_set_hexpand(N(n)->stack, TRUE);
    gtk_widget_set_vexpand(N(n)->stack, TRUE);
    gtk_widget_set_parent(N(n)->header, me);
    gtk_widget_set_parent(N(n)->stack, me);
    orient((GtkWidget *) gtk_widget_get_layout_manager(me), DOWN);
    gtk_widget_add_css_class(me, "frame");
    gtk_widget_set_focusable(me, TRUE);
    g_signal_connect_after(n, "switch-page", G_CALLBACK(switch_page), NULL);
}
void gtk_notebook__finalize(GtkNotebook *n) {
    if (N(n)->pages)
        g_object_remove_weak_pointer(G_OBJECT(N(n)->pages), (gpointer *) &N(n)->pages);
    N(n)->pages = NULL;
    g_ptr_array_unref(N(n)->list);
}
static void book_expand(GtkWidget *w, gboolean *h, gboolean *v) {
    for (guint i = 0; i < N(w)->list->len; i++) {
        *h |= gtk_widget_compute_expand(NP(N(w)->list->pdata[i])->child, ACROSS);
        *v |= gtk_widget_compute_expand(NP(N(w)->list->pdata[i])->child, DOWN);
    }
}
void gtk_notebook__class_init(GtkWidgetClass *c) {
    c->compute_expand = book_expand;
    G_OBJECT_CLASS(c)->dispose = notebook_dispose;
    gtk_widget_class_set_layout_manager_type(c, GTK_TYPE_BOX_LAYOUT);
    gtk_widget_class_set_css_name(c, "notebook");
    gtk_widget_class_add_shortcut(c, gtk_shortcut_new(gtk_keyval_trigger_new(GDK_KEY_Page_Down, GDK_CONTROL_MASK),
                                                      gtk_callback_action_new(book_key, GINT_TO_POINTER(1), NULL)));
    gtk_widget_class_add_shortcut(c, gtk_shortcut_new(gtk_keyval_trigger_new(GDK_KEY_Page_Up, GDK_CONTROL_MASK),
                                                      gtk_callback_action_new(book_key, GINT_TO_POINTER(-1), NULL)));
    gtk_widget_class_add_shortcut(c, gtk_shortcut_new(gtk_keyval_trigger_new(GDK_KEY_Right, 0),
                                                      gtk_callback_action_new(book_arrow, GINT_TO_POINTER(1), NULL)));
    gtk_widget_class_add_shortcut(c, gtk_shortcut_new(gtk_keyval_trigger_new(GDK_KEY_Left, 0),
                                                      gtk_callback_action_new(book_arrow, GINT_TO_POINTER(-1), NULL)));
}
