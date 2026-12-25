/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* GtkWidget: the tree, sizes and places, states and focus. Every widget has a
 * node in libknight, which styles and draws it. */
#define _GNU_SOURCE
#include "internal.h"
#include <dlfcn.h>
#include <math.h>
#include <math.h>
#include <string.h>

static guint sig_destroy, sig_show, sig_hide, sig_map, sig_unmap, sig_realize, sig_unrealize, sig_flags, sig_direction,
    sig_mnemonic, sig_move_focus, sig_keynav;
static GtkTextDirection default_direction = GTK_TEXT_DIR_LTR;

GtkWidgetClassPrivate *kg_class(GtkWidgetClass *c) {
    GType type = G_TYPE_FROM_CLASS(c);
    if (!c->priv || c->priv->type != type) {
        /* A class starts as a copy of its parent. */
        GtkWidgetClassPrivate *p = g_new0(GtkWidgetClassPrivate, 1);
        if (c->priv)
            *p = *c->priv;
        p->type = type;
        p->template = NULL;
        p->scope = NULL;
        p->children = NULL;
        p->shortcuts = g_list_copy(p->shortcuts);
        if (p->actions) {
            GHashTable *copy = g_hash_table_new(g_str_hash, g_str_equal);
            GHashTableIter i;
            gpointer k, v;
            g_hash_table_iter_init(&i, p->actions);
            while (g_hash_table_iter_next(&i, &k, &v))
                g_hash_table_insert(copy, k, v);
            p->actions = copy;
        }
        c->priv = p;
    }
    return c->priv;
}

/* ---- The node ---- */

static GHashTable *widgets;

GtkWidget *kg_widget_of(KnNode n) {
    return widgets ? g_hash_table_lookup(widgets, &n) : NULL;
}

/* Who shows a widget? */
enum { NOBODY, ENGINE, PARENT };

static unsigned engine_states(GtkStateFlags s) {
    static const struct {
        GtkStateFlags gtk;
        unsigned kn;
    } map[] = {
        {GTK_STATE_FLAG_ACTIVE, KN_ACTIVE},
        {GTK_STATE_FLAG_PRELIGHT, KN_HOVER},
        {GTK_STATE_FLAG_SELECTED, KN_CHECKED},
        {GTK_STATE_FLAG_CHECKED, KN_CHECKED},
        {GTK_STATE_FLAG_INSENSITIVE, KN_DISABLED},
        {GTK_STATE_FLAG_INCONSISTENT, KN_INDETERMINATE},
        {GTK_STATE_FLAG_FOCUSED, KN_FOCUS},
        {GTK_STATE_FLAG_BACKDROP, KN_BACKDROP},
        {GTK_STATE_FLAG_DROP_ACTIVE, KN_DROP},
        {GTK_STATE_FLAG_FOCUS_VISIBLE, KN_FOCUS_VISIBLE},
        {GTK_STATE_FLAG_FOCUS_WITHIN, KN_FOCUS_WITHIN},
    };
    unsigned out = 0;
    for (guint i = 0; i < G_N_ELEMENTS(map); i++)
        if (s & map[i].gtk)
            out |= map[i].kn;
    return out;
}

static void apply_classes(GtkWidget *w) {
    GtkWidgetFields *f = W(w);
    for (char **c = f->applied; c && *c; c++)
        if (!f->css_classes || !g_strv_contains((const char *const *) f->css_classes, *c))
            kn_set_class(f->node, *c, FALSE);
    for (char **c = f->css_classes; c && *c; c++)
        kn_set_class(f->node, *c, TRUE);
    g_strfreev(f->applied);
    f->applied = g_strdupv(f->css_classes);
}

KnNode kg_node(GtkWidget *w) {
    GtkWidgetFields *f = W(w);
    if (!f->node && kg_open()) {
        int kind = GTK_IS_LABEL(w) || GTK_IS_INSCRIPTION(w) ? KN_TEXT : GTK_IS_TEXT(w) ? KN_ENTRY : KN_BOX;
        f->node = kn_node(kind, gtk_widget_get_css_name(w));
        if (!widgets)
            widgets = g_hash_table_new_full(g_int64_hash, g_int64_equal, g_free, NULL);
        g_hash_table_insert(widgets, g_memdup2(&f->node, sizeof f->node), w);
        if (f->name)
            kn_set_id(f->node, f->name);
        apply_classes(w);
        kn_set_states(f->node, engine_states(f->states));
        kn_set_visible(f->node, f->visible && !f->unshown);
        if (f->opacity != 1)
            kn_set_opacity(f->node, f->opacity);
        if (f->overflow == GTK_OVERFLOW_HIDDEN)
            kn_set_clip(f->node, TRUE);
    }
    return f->node;
}

const KnStyle *kg_css(GtkWidget *w) {
    GtkWidgetFields *f = W(w);
    if (!f->styled) {
        kg_css_settle();
        f->css.size = sizeof f->css;
        kn_style(kg_node(w), &f->css);
        f->styled = 1;
    }
    return &f->css;
}

float kg_side(const KnStyle *s, int side) {
    return s->border[side] + s->padding[side];
}

KgWindow *kg_window_of(GtkWidget *w) {
    for (; w; w = W(w)->parent)
        if (W(w)->window)
            return W(w)->window;
    return NULL;
}

static void wants_frame(GtkWidget *w) {
    KgWindow *window = kg_window_of(w);
    if (window)
        kg_window_wants(window);
}

/* Styles of this and all that is in it may be different now. */
static void look_changed(GtkWidget *w) {
    KgWindow *window = kg_window_of(w);
    if (window) {
        window->restyle = TRUE;
        kg_window_wants(window);
    } else {
        W(w)->styled = 0;
    }
}

static gboolean sizes_differ(const KnStyle *a, const KnStyle *b) {
    return memcmp(a, b, G_STRUCT_OFFSET(KnStyle, opacity)) || a->weight != b->weight || a->italic != b->italic ||
           strcmp(a->font, b->font);
}

static void system_changed(GtkWidget *w, GtkSystemSetting what) {
    GTK_WIDGET_GET_CLASS(w)->system_setting_changed(w, what);
}

void kg_restyle(GtkWidget *w) {
    GtkWidgetFields *f = W(w);
    if (!f->visible)
        return;
    KnStyle now;
    memset(&now, 0, sizeof now);
    now.size = sizeof now;
    kn_style(kg_node(w), &now);
    if (!f->styled || sizes_differ(&f->css, &now)) {
        f->css = now;
        gtk_widget_queue_resize(w);
        g_clear_object(&f->pango);
        f->redraw = 1;
    } else if (f->css.color != now.color) {
        f->css = now;
        f->redraw = 1;
    }
    f->css = now;
    f->styled = 1;
    for (GtkWidget *c = f->first; c; c = W(c)->next)
        if (!W(c)->window || !W(c)->window->popup)
            kg_restyle(c);
}

/* ---- States ---- */

static void set_states(GtkWidget *w, GtkStateFlags new) {
    GtkWidgetFields *f = W(w);
    GtkStateFlags old = f->states;
    if (old == new)
        return;
    f->states = new;
    if (f->node)
        kn_set_states(f->node, engine_states(new));
    look_changed(w);
    GtkStateFlags passed = GTK_STATE_FLAG_INSENSITIVE | GTK_STATE_FLAG_BACKDROP;
    if ((old ^ new) & passed)
        for (GtkWidget *c = f->first; c; c = W(c)->next) {
            GtkStateFlags own = W(c)->states & ~passed;
            if (!W(c)->sensitive)
                own |= GTK_STATE_FLAG_INSENSITIVE;
            set_states(c, own | (new & passed));
        }
    if ((old ^ new) & GTK_STATE_FLAG_INSENSITIVE && new & GTK_STATE_FLAG_INSENSITIVE)
        kg_forget(w);
    g_signal_emit(w, sig_flags, 0, old);
}

void kg_state(GtkWidget *w, GtkStateFlags flag, gboolean on) {
    set_states(w, on ? W(w)->states | flag : W(w)->states & ~flag);
}

void gtk_widget_set_state_flags(GtkWidget *w, GtkStateFlags flags, gboolean clear) {
    GtkStateFlags dir = GTK_STATE_FLAG_DIR_LTR | GTK_STATE_FLAG_DIR_RTL;
    set_states(w, clear ? flags | (W(w)->states & dir) : W(w)->states | flags);
}

void gtk_widget_unset_state_flags(GtkWidget *w, GtkStateFlags flags) {
    set_states(w, W(w)->states & ~flags);
}

GtkStateFlags gtk_widget_get_state_flags(GtkWidget *w) {
    return W(w)->states;
}

gboolean gtk_widget_is_sensitive(GtkWidget *w) {
    return !(W(w)->states & GTK_STATE_FLAG_INSENSITIVE);
}

gboolean gtk_widget_is_visible(GtkWidget *w) {
    for (; w; w = W(w)->parent)
        if (!W(w)->visible)
            return FALSE;
    return TRUE;
}

gboolean gtk_widget_is_drawable(GtkWidget *w) {
    return W(w)->visible && W(w)->mapped;
}

gboolean gtk_widget_get_mapped(GtkWidget *w) {
    return W(w)->mapped;
}

gboolean gtk_widget_get_realized(GtkWidget *w) {
    return W(w)->realized;
}

gboolean gtk_widget_in_destruction(GtkWidget *w) {
    return W(w)->dying;
}

gboolean gtk_widget_get_child_visible(GtkWidget *w) {
    return !W(w)->unshown;
}

/* ---- Showing ---- */

void gtk_widget_realize(GtkWidget *w) {
    GtkWidgetFields *f = W(w);
    if (f->realized)
        return;
    if (f->parent && !W(f->parent)->realized)
        gtk_widget_realize(f->parent);
    kg_node(w);
    g_signal_emit(w, sig_realize, 0);
}

void gtk_widget_unrealize(GtkWidget *w) {
    if (W(w)->realized) {
        g_signal_emit(w, sig_unrealize, 0);
        W(w)->realized = W(w)->mapped = 0;
    }
}

static gboolean should_map(GtkWidget *w) {
    GtkWidgetFields *f = W(w);
    return f->visible && !f->unshown && !f->mapped && f->parent && W(f->parent)->mapped && !f->window;
}

void gtk_widget_map(GtkWidget *w) {
    if (W(w)->mapped)
        return;
    gtk_widget_realize(w);
    g_signal_emit(w, sig_map, 0);
}

void gtk_widget_unmap(GtkWidget *w) {
    if (W(w)->mapped) {
        g_signal_emit(w, sig_unmap, 0);
        kg_forget(w);
    }
}

static void real_realize(GtkWidget *w) {
    W(w)->realized = 1;
}

static void real_unrealize(GtkWidget *w) {
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        gtk_widget_unrealize(c);
    W(w)->realized = 0;
}

static void real_map(GtkWidget *w) {
    W(w)->mapped = 1;
    W(w)->redraw = 1;
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        if (should_map(c))
            gtk_widget_map(c);
}

static void real_unmap(GtkWidget *w) {
    W(w)->mapped = 0;
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        gtk_widget_unmap(c);
}

static void real_show(GtkWidget *w) {
    if (!W(w)->visible)
        gtk_widget_set_visible(w, TRUE);
    if (should_map(w))
        gtk_widget_map(w);
}

static void real_hide(GtkWidget *w) {
    if (W(w)->visible)
        gtk_widget_set_visible(w, FALSE);
    gtk_widget_unmap(w);
}

void gtk_widget_show(GtkWidget *w) {
    gtk_widget_set_visible(w, TRUE);
}

void gtk_widget_hide(GtkWidget *w) {
    gtk_widget_set_visible(w, FALSE);
}

void gtk_widget_set_child_visible(GtkWidget *w, gboolean on) {
    GtkWidgetFields *f = W(w);
    if (f->unshown == !on)
        return;
    f->unshown = !on;
    if (f->node)
        kn_set_visible(f->node, on && f->visible);
    if (should_map(w))
        gtk_widget_map(w);
    else if (!on)
        gtk_widget_unmap(w);
    gtk_widget_queue_draw(w);
}

/* ---- The tree ---- */

static void root_changed(GtkWidget *w, GtkRoot *root) {
    GtkWidgetFields *f = W(w);
    if (f->root == root)
        return;
    if (f->root) {
        if (f->layout_manager && GTK_LAYOUT_MANAGER_GET_CLASS(f->layout_manager)->unroot)
            GTK_LAYOUT_MANAGER_GET_CLASS(f->layout_manager)->unroot(f->layout_manager);
        GTK_WIDGET_GET_CLASS(w)->unroot(w);
        gtk_widget__put_root(w, NULL);
    }
    if (root) {
        gtk_widget__put_root(w, root);
        GTK_WIDGET_GET_CLASS(w)->root(w);
        if (f->layout_manager && GTK_LAYOUT_MANAGER_GET_CLASS(f->layout_manager)->root)
            GTK_LAYOUT_MANAGER_GET_CLASS(f->layout_manager)->root(f->layout_manager);
        look_changed(w);
    }
}

static void real_root(GtkWidget *w) {
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        root_changed(c, W(w)->root);
    kg_watch_action(w);
}

static void real_unroot(GtkWidget *w) {
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        root_changed(c, NULL);
}

static void link_child(GtkWidget *p, GtkWidget *w, GtkWidget *before) {
    GtkWidgetFields *f = W(w), *pf = W(p);
    f->next = before;
    f->prev = before ? W(before)->prev : pf->last;
    *(f->prev ? &W(f->prev)->next : &pf->first) = w;
    *(before ? &W(before)->prev : &pf->last) = w;
    int at = 0;
    if (!before)
        at = -1;
    else
        for (GtkWidget *c = pf->first; c != w; c = W(c)->next)
            at += !W(c)->window;
    /* A popover has a window of its own. */
    if (!f->window)
        kn_insert(kg_node(p), kg_node(w), at);
}

static void unlink_child(GtkWidget *w) {
    GtkWidgetFields *f = W(w), *pf = W(f->parent);
    *(f->prev ? &W(f->prev)->next : &pf->first) = f->next;
    *(f->next ? &W(f->next)->prev : &pf->last) = f->prev;
    f->prev = f->next = NULL;
    if (!f->window && f->node)
        kn_detach(f->node);
}

static void children_changed(GtkWidget *p);

static void insert(GtkWidget *w, GtkWidget *p, GtkWidget *before) {
    GtkWidgetFields *f = W(w);
    if (f->parent == p) {
        if (before == w || f->next == before)
            return;
        unlink_child(w);
        link_child(p, w, before);
        gtk_widget_queue_resize(p);
        children_changed(p);
        return;
    }
    g_return_if_fail(!f->parent);
    g_object_ref_sink(w);
    link_child(p, w, before);
    gtk_widget__put_parent(w, p);
    GtkStateFlags passed = GTK_STATE_FLAG_INSENSITIVE | GTK_STATE_FLAG_BACKDROP;
    set_states(w, f->states | (W(p)->states & passed));
    if (W(p)->root)
        root_changed(w, W(p)->root);
    kg_actions_changed(w);
    look_changed(w);
    if (f->visible)
        gtk_widget_queue_resize(p);
    if (should_map(w))
        gtk_widget_map(w);
    children_changed(p);
}

void gtk_widget_set_parent(GtkWidget *w, GtkWidget *p) {
    g_return_if_fail(GTK_IS_WIDGET(w) && GTK_IS_WIDGET(p) && !W(w)->parent);
    insert(w, p, NULL);
}

void gtk_widget_insert_before(GtkWidget *w, GtkWidget *p, GtkWidget *next) {
    g_return_if_fail(GTK_IS_WIDGET(w) && GTK_IS_WIDGET(p));
    insert(w, p, next);
}

void gtk_widget_insert_after(GtkWidget *w, GtkWidget *p, GtkWidget *previous) {
    g_return_if_fail(GTK_IS_WIDGET(w) && GTK_IS_WIDGET(p));
    insert(w, p, previous ? W(previous)->next : W(p)->first);
}

void gtk_widget_unparent(GtkWidget *w) {
    g_return_if_fail(GTK_IS_WIDGET(w));
    GtkWidgetFields *f = W(w);
    GtkWidget *p = f->parent;
    if (!p)
        return;
    g_object_ref(w);
    if (f->root) {
        GtkWidget *focus = gtk_root_get_focus(f->root);
        if (focus && (focus == w || gtk_widget_is_ancestor(focus, w)))
            gtk_root_set_focus(f->root, NULL);
    }
    if (W(p)->focus_child == w)
        W(p)->focus_child = NULL;
    if (f->window)
        gtk_widget_set_visible(w, FALSE);
    gtk_widget_unmap(w);
    gtk_widget_unrealize(w);
    root_changed(w, NULL);
    unlink_child(w);
    gtk_widget__put_parent(w, NULL);
    /* Nobody has a picture of it now. */
    if (f->node && !f->window)
        kn_set_elsewhere(f->node, FALSE);
    f->shown_by = NOBODY;
    g_clear_pointer(&f->bend, gsk_transform_unref);
    GtkStateFlags own = f->states & ~(GTK_STATE_FLAG_INSENSITIVE | GTK_STATE_FLAG_BACKDROP | GTK_STATE_FLAG_PRELIGHT);
    set_states(w, f->sensitive ? own : own | GTK_STATE_FLAG_INSENSITIVE);
    if (f->visible && !W(p)->dying)
        gtk_widget_queue_resize(p);
    children_changed(p);
    g_object_unref(w);
    g_object_unref(w);
}

void kg_unparent_all(GtkWidget *w) {
    while (W(w)->first)
        gtk_widget_unparent(W(w)->first);
}

GtkWidget *gtk_widget_get_first_child(GtkWidget *w) {
    return W(w)->first;
}
GtkWidget *gtk_widget_get_last_child(GtkWidget *w) {
    return W(w)->last;
}
GtkWidget *gtk_widget_get_next_sibling(GtkWidget *w) {
    return W(w)->next;
}
GtkWidget *gtk_widget_get_prev_sibling(GtkWidget *w) {
    return W(w)->prev;
}

gboolean gtk_widget_is_ancestor(GtkWidget *w, GtkWidget *of) {
    while ((w = W(w)->parent))
        if (w == of)
            return TRUE;
    return FALSE;
}

GtkWidget *gtk_widget_get_ancestor(GtkWidget *w, GType type) {
    while (w && !g_type_is_a(G_OBJECT_TYPE(w), type))
        w = W(w)->parent;
    return w;
}

GtkNative *gtk_widget_get_native(GtkWidget *w) {
    return (GtkNative *) gtk_widget_get_ancestor(w, GTK_TYPE_NATIVE);
}

/* Lists of children and controllers that follow changes. */

static GQuark children_quark(void) {
    return g_quark_from_static_string("kg-children");
}

static void children_changed(GtkWidget *p) {
    GListStore *list = g_object_get_qdata(G_OBJECT(p), children_quark());
    if (!list)
        return;
    GPtrArray *all = g_ptr_array_new();
    for (GtkWidget *c = W(p)->first; c; c = W(c)->next)
        g_ptr_array_add(all, c);
    guint had = g_list_model_get_n_items(G_LIST_MODEL(list)), same = 0;
    while (same < MIN(had, all->len)) {
        GObject *o = g_list_model_get_item(G_LIST_MODEL(list), same);
        g_object_unref(o);
        if ((gpointer) o != all->pdata[same])
            break;
        same++;
    }
    if (same < had || same < all->len)
        g_list_store_splice(list, same, had - same, all->pdata + same, all->len - same);
    g_ptr_array_free(all, TRUE);
}

GListModel *gtk_widget_observe_children(GtkWidget *w) {
    GListStore *list = g_object_get_qdata(G_OBJECT(w), children_quark());
    if (!list) {
        list = g_list_store_new(GTK_TYPE_WIDGET);
        g_object_set_qdata_full(G_OBJECT(w), children_quark(), list, g_object_unref);
        children_changed(w);
    }
    return g_object_ref(G_LIST_MODEL(list));
}

/* For classes with a property for their only child, or one of a few. */
void kg_child_changed(GtkWidget *self, GtkWidget *old, GtkWidget *now) {
    if (old && W(old)->parent == self)
        gtk_widget_unparent(old);
    if (now && !W(now)->parent)
        gtk_widget_set_parent(now, self);
}

/* ---- Sizes ---- */

GtkSizeRequestMode gtk_widget_get_request_mode(GtkWidget *w) {
    GtkWidgetFields *f = W(w);
    if (f->layout_manager)
        return gtk_layout_manager_get_request_mode(f->layout_manager);
    return GTK_WIDGET_GET_CLASS(w)->get_request_mode(w);
}

static GtkSizeRequestMode real_request_mode(GtkWidget *w) {
    int wide = 0, tall = 0;
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next) {
        if (!W(c)->visible || W(c)->window)
            continue;
        GtkSizeRequestMode m = gtk_widget_get_request_mode(c);
        tall += m == GTK_SIZE_REQUEST_HEIGHT_FOR_WIDTH;
        wide += m == GTK_SIZE_REQUEST_WIDTH_FOR_HEIGHT;
    }
    return !wide && !tall ? GTK_SIZE_REQUEST_CONSTANT_SIZE
           : wide > tall  ? GTK_SIZE_REQUEST_WIDTH_FOR_HEIGHT
                          : GTK_SIZE_REQUEST_HEIGHT_FOR_WIDTH;
}

/* What the style and margins need in addition, across or down. */
static float around(GtkWidget *w, gboolean down) {
    const KnStyle *s = kg_css(w);
    return down ? kg_side(s, 0) + kg_side(s, 2) : kg_side(s, 1) + kg_side(s, 3);
}
static float margins(GtkWidget *w, gboolean down) {
    const KnStyle *s = kg_css(w);
    GtkWidgetFields *f = W(w);
    return down ? s->margin[0] + s->margin[2] + f->margin_top + f->margin_bottom
                : s->margin[1] + s->margin[3] + f->margin_start + f->margin_end;
}

static void size_groups(GtkWidget *w, GtkOrientation o, int *min, int *nat);

static void measure(GtkWidget *w, GtkOrientation o, int for_size, KgSize *out, gboolean alone) {
    GtkWidgetFields *f = W(w);
    gboolean down = o == GTK_ORIENTATION_VERTICAL;
    if (!f->visible) {
        *out = (KgSize) {for_size, 0, 0, -1, -1};
        return;
    }
    if (for_size >= 0) {
        GtkSizeRequestMode mode = gtk_widget_get_request_mode(w);
        if (mode == GTK_SIZE_REQUEST_CONSTANT_SIZE) {
            for_size = -1;
        } else {
            /* It will get at least what it needs. */
            KgSize other;
            measure(w, !o, -1, &other, FALSE);
            for_size = MAX(for_size, other.min);
        }
    }
    for (int i = 0; i < MIN(f->n_sizes[o], 4) && !alone; i++)
        if (f->sizes[o][i].for_size == for_size) {
            *out = f->sizes[o][i];
            return;
        }
    const KnStyle *s = kg_css(w);
    float extra = around(w, down), margin = margins(w, down);
    int inner = for_size < 0 ? -1 : MAX(0, (int) floorf(for_size - around(w, !down) - margins(w, !down)));
    int min = 0, nat = 0, min_base = -1, nat_base = -1;
    if (f->layout_manager)
        gtk_layout_manager_measure(f->layout_manager, w, o, inner, &min, &nat, &min_base, &nat_base);
    else
        GTK_WIDGET_GET_CLASS(w)->measure(w, o, inner, &min, &nat, &min_base, &nat_base);
    float least = MAX(min, down ? s->min_height : s->min_width) + extra;
    float want = MAX(nat, least - extra) + extra;
    int request = down ? f->height_request : f->width_request;
    least = MAX(least, request);
    want = MAX(want, least);
    *out = (KgSize) {for_size, ceilf(least + margin), ceilf(want + margin), -1, -1};
    if (down && min_base >= 0) {
        float above = kg_side(s, 0) + s->margin[0] + f->margin_top;
        out->min_base = min_base + above;
        out->nat_base = (nat_base >= 0 ? nat_base : min_base) + above;
    }
    if (alone)
        return;
    size_groups(w, o, &out->min, &out->nat);
    f->sizes[o][f->n_sizes[o] % 4] = *out;
    f->n_sizes[o] = f->n_sizes[o] >= 7 ? 4 : f->n_sizes[o] + 1;
}

void gtk_widget_measure(GtkWidget *w, GtkOrientation o, int for_size, int *min, int *nat, int *min_base, int *nat_base) {
    KgSize s;
    measure(w, o, for_size, &s, FALSE);
    if (min)
        *min = s.min;
    if (nat)
        *nat = s.nat;
    if (min_base)
        *min_base = s.min_base;
    if (nat_base)
        *nat_base = s.nat_base;
}

int kg_measure(GtkWidget *w, GtkOrientation o, int for_size, gboolean natural) {
    KgSize s;
    measure(w, o, for_size, &s, FALSE);
    return natural ? s.nat : s.min;
}

void gtk_widget_get_preferred_size(GtkWidget *w, GtkRequisition *min, GtkRequisition *nat) {
    gboolean tall = gtk_widget_get_request_mode(w) != GTK_SIZE_REQUEST_WIDTH_FOR_HEIGHT;
    GtkOrientation first = tall ? GTK_ORIENTATION_HORIZONTAL : GTK_ORIENTATION_VERTICAL;
    int a, b, c = 0, d = 0;
    gtk_widget_measure(w, first, -1, &a, &b, NULL, NULL);
    if (min) {
        gtk_widget_measure(w, !first, a, &c, NULL, NULL, NULL);
        *min = tall ? (GtkRequisition) {a, c} : (GtkRequisition) {c, a};
    }
    if (nat) {
        gtk_widget_measure(w, !first, b, NULL, &d, NULL, NULL);
        *nat = tall ? (GtkRequisition) {b, d} : (GtkRequisition) {d, b};
    }
}

static void real_measure(GtkWidget *w, GtkOrientation o, int for_size, int *min, int *nat, int *min_base, int *nat_base) {
    *min = *nat = 0;
}

void kg_bin_measure(GtkWidget *w, GtkOrientation o, int for_size, int *min, int *nat, int *min_base, int *nat_base) {
    *min = *nat = 0;
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next) {
        if (!gtk_widget_should_layout(c))
            continue;
        int m, n, mb = -1, nb = -1;
        gtk_widget_measure(c, o, for_size, &m, &n, &mb, &nb);
        *min = MAX(*min, m);
        *nat = MAX(*nat, n);
        if (mb >= 0)
            *min_base = MAX(*min_base, mb);
        if (nb >= 0)
            *nat_base = MAX(*nat_base, nb);
    }
}

void kg_bin_allocate(GtkWidget *w, int width, int height, int baseline) {
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        if (gtk_widget_should_layout(c))
            gtk_widget_allocate(c, width, height, baseline, NULL);
}

/* Sizes that several widgets share. */

static GQuark groups_quark(void) {
    return g_quark_from_static_string("kg-size-groups");
}

static void size_groups(GtkWidget *w, GtkOrientation o, int *min, int *nat) {
    GtkSizeGroupMode wanted = o == GTK_ORIENTATION_HORIZONTAL ? GTK_SIZE_GROUP_HORIZONTAL : GTK_SIZE_GROUP_VERTICAL;
    for (GSList *g = g_object_get_qdata(G_OBJECT(w), groups_quark()); g; g = g->next) {
        if (!(gtk_size_group_get_mode(g->data) & wanted))
            continue;
        for (GSList *i = gtk_size_group_get_widgets(g->data); i; i = i->next) {
            KgSize s;
            if (i->data == w || !gtk_widget_is_visible(i->data))
                continue;
            measure(i->data, o, -1, &s, TRUE);
            *min = MAX(*min, s.min);
            *nat = MAX(*nat, s.nat);
        }
    }
}

static GQuark members_quark(void) {
    return g_quark_from_static_string("kg-members");
}

GSList *gtk_size_group_get_widgets(GtkSizeGroup *g) {
    return g_object_get_qdata(G_OBJECT(g), members_quark());
}

static void left_group(gpointer group, GObject *w) {
    g_object_set_qdata(group, members_quark(), g_slist_remove(gtk_size_group_get_widgets(group), w));
    g_object_unref(group);
}

void gtk_size_group_add_widget(GtkSizeGroup *g, GtkWidget *w) {
    GSList *groups = g_object_get_qdata(G_OBJECT(w), groups_quark());
    if (g_slist_find(groups, g))
        return;
    g_object_set_qdata(G_OBJECT(w), groups_quark(), g_slist_append(groups, g));
    g_object_set_qdata(G_OBJECT(g), members_quark(), g_slist_append(gtk_size_group_get_widgets(g), w));
    g_object_weak_ref(G_OBJECT(w), left_group, g_object_ref(g));
    gtk_widget_queue_resize(w);
}

void gtk_size_group_remove_widget(GtkSizeGroup *g, GtkWidget *w) {
    GSList *groups = g_object_get_qdata(G_OBJECT(w), groups_quark());
    if (!g_slist_find(groups, g))
        return;
    g_object_set_qdata(G_OBJECT(w), groups_quark(), g_slist_remove(groups, g));
    g_object_weak_unref(G_OBJECT(w), left_group, g);
    left_group(g, G_OBJECT(w));
    gtk_widget_queue_resize(w);
}

void gtk_size_group__changed(GtkSizeGroup *g, int prop) {
    for (GSList *i = gtk_size_group_get_widgets(g); i; i = i->next)
        gtk_widget_queue_resize(i->data);
}

void gtk_widget_queue_resize(GtkWidget *w) {
    static int depth;
    /* The others in its groups have to know too. */
    if (depth < 2) {
        depth++;
        for (GSList *g = g_object_get_qdata(G_OBJECT(w), groups_quark()); g; g = g->next)
            for (GSList *i = gtk_size_group_get_widgets(g->data); i; i = i->next)
                if (i->data != w)
                    gtk_widget_queue_resize(i->data);
        depth--;
    }
    /* It may look different at the same size. */
    gtk_widget_queue_draw(w);
    for (GtkWidget *p = w; p; p = W(p)->window ? NULL : W(p)->parent) {
        GtkWidgetFields *f = W(p);
        f->n_sizes[0] = f->n_sizes[1] = 0;
        f->stale = 1;
        f->expand_known = 0;
    }
    wants_frame(w);
}

void gtk_widget_queue_allocate(GtkWidget *w) {
    W(w)->stale = 1;
    for (GtkWidget *p = W(w)->parent; p && !W(w)->window; p = W(p)->window ? NULL : W(p)->parent)
        W(p)->stale_child = 1;
    wants_frame(w);
}

void gtk_widget_queue_draw(GtkWidget *w) {
    W(w)->redraw = 1;
    if (W(w)->mapped)
        wants_frame(w);
}

gboolean gtk_widget_should_layout(GtkWidget *w) {
    return W(w)->visible && !W(w)->unshown && !GTK_IS_NATIVE(w);
}

static void compute_expand(GtkWidget *w) {
    GtkWidgetFields *f = W(w);
    if (f->expand_known)
        return;
    gboolean h = f->hexpand, v = f->vexpand;
    if (!f->hexpand_set || !f->vexpand_set) {
        gboolean ch = FALSE, cv = FALSE;
        GTK_WIDGET_GET_CLASS(w)->compute_expand(w, &ch, &cv);
        if (!f->hexpand_set)
            h = ch;
        if (!f->vexpand_set)
            v = cv;
    }
    f->hexpands = h;
    f->vexpands = v;
    f->expand_known = 1;
}

/* Most widgets keep what is in them to themselves. */
static void no_expand(GtkWidget *w, gboolean *h, gboolean *v) {
    *h = *v = FALSE;
}
void kg_children_expand(GtkWidget *w, gboolean *h, gboolean *v) {
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        if (!GTK_IS_NATIVE(c)) {
            *h |= gtk_widget_compute_expand(c, GTK_ORIENTATION_HORIZONTAL);
            *v |= gtk_widget_compute_expand(c, GTK_ORIENTATION_VERTICAL);
        }
}

gboolean gtk_widget_compute_expand(GtkWidget *w, GtkOrientation o) {
    if (!W(w)->visible)
        return FALSE;
    compute_expand(w);
    return o == GTK_ORIENTATION_HORIZONTAL ? W(w)->hexpands : W(w)->vexpands;
}

/* ---- Places ---- */

static void align(GtkAlign how, double *at, double *size, double natural) {
    if (how == GTK_ALIGN_FILL || natural >= *size)
        return;
    if (how == GTK_ALIGN_CENTER)
        *at += floor((*size - natural) / 2);
    else if (how == GTK_ALIGN_END)
        *at += *size - natural;
    *size = natural;
}

/* Whether any widget ever was turned or made larger, as that needs more work everywhere. */
static gboolean any_bends;

void gtk_widget_allocate(GtkWidget *w, int width, int height, int baseline, GskTransform *t) {
    GtkWidgetFields *f = W(w);
    float dx = 0, dy = 0;
    if (!t || gsk_transform_get_category(t) >= GSK_TRANSFORM_CATEGORY_2D_TRANSLATE) {
        if (t)
            gsk_transform_to_translate(t, &dx, &dy);
        gsk_transform_unref(t);
        t = NULL;
    }
    if (t || f->bend) {
        /* What isn't only somewhere else is drawn as a picture. */
        if (!gsk_transform_equal(t, f->bend))
            wants_frame(w);
        any_bends |= t != NULL;
        gsk_transform_unref(f->bend);
        f->bend = t;
        if (f->parent && t)
            W(f->parent)->bends = 1;
    }
    f->given_x = dx;
    f->given_y = dy;
    if (!f->visible)
        return;
    gboolean same = f->given_w == width && f->given_h == height && f->given_base == baseline;
    f->given_w = width;
    f->given_h = height;
    f->given_base = baseline;
    const KnStyle *s = kg_css(w);
    gboolean right = gtk_widget_get_direction(w) == GTK_TEXT_DIR_RTL;
    double x = right ? f->margin_end : f->margin_start, y = f->margin_top;
    double aw = MAX(0, width - f->margin_start - f->margin_end), ah = MAX(0, height - f->margin_top - f->margin_bottom);
    GtkAlign h = f->halign, v = f->valign;
    if (right && (h == GTK_ALIGN_START || h == GTK_ALIGN_END))
        h = h == GTK_ALIGN_START ? GTK_ALIGN_END : GTK_ALIGN_START;
    int extra_w = f->margin_start + f->margin_end, extra_h = f->margin_top + f->margin_bottom;
    if (h != GTK_ALIGN_FILL || v != GTK_ALIGN_FILL) {
        KgSize a, b;
        if (gtk_widget_get_request_mode(w) == GTK_SIZE_REQUEST_WIDTH_FOR_HEIGHT) {
            measure(w, GTK_ORIENTATION_VERTICAL, -1, &b, FALSE);
            int tall = v == GTK_ALIGN_FILL ? height : MIN(height, b.nat);
            measure(w, GTK_ORIENTATION_HORIZONTAL, tall, &a, FALSE);
        } else {
            measure(w, GTK_ORIENTATION_HORIZONTAL, -1, &a, FALSE);
            int wide = h == GTK_ALIGN_FILL ? width : MIN(width, a.nat);
            measure(w, GTK_ORIENTATION_VERTICAL, wide, &b, FALSE);
        }
        align(h == GTK_ALIGN_BASELINE_FILL ? GTK_ALIGN_FILL : h, &x, &aw, a.nat - extra_w);
        if (v == GTK_ALIGN_BASELINE_FILL) {
            /* All of it, as long as the text is where it should be. */
        } else if (v == GTK_ALIGN_BASELINE_CENTER) {
            double old = ah;
            align(GTK_ALIGN_CENTER, &y, &ah, b.nat - extra_h);
            if (baseline >= 0 && b.nat_base >= 0)
                y = CLAMP(baseline - b.nat_base + f->margin_top, f->margin_top, f->margin_top + old - ah);
            baseline = b.nat_base;
        } else {
            align(v, &y, &ah, b.nat - extra_h);
        }
    }
    x += s->margin[3];
    y += s->margin[0];
    aw = MAX(0, aw - s->margin[1] - s->margin[3]);
    ah = MAX(0, ah - s->margin[0] - s->margin[2]);
    f->x = x;
    f->y = y;
    int cw = MAX(0, aw - around(w, FALSE)), ch = MAX(0, ah - around(w, TRUE));
    int base = baseline < 0 ? -1 : baseline - (int) (y + kg_side(s, 0));
    double px = 0, py = 0;
    if (f->parent && !f->window) {
        const KnStyle *ps = kg_css(f->parent);
        px = kg_side(ps, 3);
        py = kg_side(ps, 0);
    }
    kn_put(kg_node(w), px + dx + x, py + dy + y, aw, ah);
    same = same && cw == f->width && ch == f->height && base == f->baseline;
    if (!same)
        f->redraw = 1;
    f->width = cw;
    f->height = ch;
    f->baseline = base;
    if (same && !f->stale) {
        kg_sync(w);
        return;
    }
    f->stale = f->stale_child = 0;
    if (f->layout_manager)
        gtk_layout_manager_allocate(f->layout_manager, w, cw, ch, base);
    else
        GTK_WIDGET_GET_CLASS(w)->size_allocate(w, cw, ch, base);
    for (GtkWidget *c = f->first; c; c = W(c)->next)
        if (W(c)->window && GTK_IS_POPOVER(c) && W(c)->mapped)
            gtk_popover_present(GTK_POPOVER(c));
}

void gtk_widget_size_allocate(GtkWidget *w, const GtkAllocation *a, int baseline) {
    gtk_widget_allocate(w, a->width, a->height, baseline,
                        gsk_transform_translate(NULL, &GRAPHENE_POINT_INIT(a->x, a->y)));
}

void kg_put_at(GtkWidget *c, int x, int y, int w, int h) {
    gtk_widget_size_allocate(c, &(GtkAllocation) {x, y, w, h}, -1);
}

/* Lay out only what asked for it. */
void kg_sync(GtkWidget *w) {
    GtkWidgetFields *f = W(w);
    if (!f->visible)
        return;
    if (f->stale) {
        gtk_widget_allocate(w, f->given_w, f->given_h, f->given_base,
                            f->bend ? gsk_transform_ref(f->bend) : gsk_transform_translate(NULL, &GRAPHENE_POINT_INIT(f->given_x, f->given_y)));
    } else if (f->stale_child) {
        f->stale_child = 0;
        for (GtkWidget *c = f->first; c; c = W(c)->next)
            if (!W(c)->window)
                kg_sync(c);
    }
}

static void real_size_allocate(GtkWidget *w, int width, int height, int baseline) {}

int gtk_widget_get_width(GtkWidget *w) {
    return W(w)->width;
}
int gtk_widget_get_height(GtkWidget *w) {
    return W(w)->height;
}
int gtk_widget_get_size(GtkWidget *w, GtkOrientation o) {
    return o == GTK_ORIENTATION_HORIZONTAL ? W(w)->width : W(w)->height;
}
int gtk_widget_get_baseline(GtkWidget *w) {
    return W(w)->baseline;
}
int gtk_widget_get_allocated_width(GtkWidget *w) {
    return W(w)->width + around(w, FALSE);
}
int gtk_widget_get_allocated_height(GtkWidget *w) {
    return W(w)->height + around(w, TRUE);
}
int gtk_widget_get_allocated_baseline(GtkWidget *w) {
    return W(w)->baseline < 0 ? -1 : W(w)->baseline + kg_side(kg_css(w), 0);
}

/* The corner of the content of a widget, in its window. */
static void corner(GtkWidget *w, double *x, double *y) {
    *x = *y = 0;
    for (; w; w = W(w)->window ? NULL : W(w)->parent) {
        const KnStyle *s = kg_css(w);
        *x += W(w)->x + W(w)->given_x + kg_side(s, 3);
        *y += W(w)->y + W(w)->given_y + kg_side(s, 0);
    }
}

/* From what a widget draws in to what the one above does. */
static void one_up(GtkWidget *w, graphene_matrix_t *m) {
    const KnStyle *s = kg_css(w);
    GtkWidgetFields *f = W(w);
    graphene_matrix_init_translate(m, &GRAPHENE_POINT3D_INIT(f->x + f->given_x + kg_side(s, 3), f->y + f->given_y + kg_side(s, 0), 0));
    if (f->bend) {
        graphene_matrix_t bend, all;
        gsk_transform_to_matrix(f->bend, &bend);
        graphene_matrix_multiply(m, &bend, &all);
        *m = all;
    }
}
static void to_window(GtkWidget *w, graphene_matrix_t *m) {
    graphene_matrix_init_identity(m);
    for (; w; w = W(w)->window ? NULL : W(w)->parent) {
        graphene_matrix_t one, all;
        one_up(w, &one);
        graphene_matrix_multiply(m, &one, &all);
        *m = all;
    }
}
/* Where a point of the window is on a flat thing that was turned. */
static gboolean back(const graphene_matrix_t *m, const graphene_point_t *p, graphene_point_t *out) {
    float v[16];
    graphene_matrix_to_float(m, v);
    double a = v[0] - v[3] * p->x, b = v[4] - v[7] * p->x, c = v[15] * p->x - v[12];
    double d = v[1] - v[3] * p->y, e = v[5] - v[7] * p->y, f = v[15] * p->y - v[13], det = a * e - b * d;
    if (fabs(det) < 1e-9)
        return FALSE;
    out->x = (c * e - b * f) / det;
    out->y = (a * f - c * d) / det;
    return TRUE;
}

gboolean gtk_widget_compute_point(GtkWidget *w, GtkWidget *to, const graphene_point_t *p, graphene_point_t *out) {
    double ax, ay, bx, by;
    if (kg_window_of(w) != kg_window_of(to) && gtk_widget_get_ancestor(w, GTK_TYPE_NATIVE) !=
                                                   gtk_widget_get_ancestor(to, GTK_TYPE_NATIVE)) {
        *out = GRAPHENE_POINT_INIT(0, 0);
        return FALSE;
    }
    if (any_bends) {
        graphene_matrix_t up, down;
        graphene_point_t in_window;
        to_window(w, &up);
        to_window(to, &down);
        graphene_matrix_transform_point(&up, p, &in_window);
        return back(&down, &in_window, out);
    }
    corner(w, &ax, &ay);
    corner(to, &bx, &by);
    *out = GRAPHENE_POINT_INIT(p->x + ax - bx, p->y + ay - by);
    return TRUE;
}

gboolean gtk_widget_compute_transform(GtkWidget *w, GtkWidget *to, graphene_matrix_t *out) {
    graphene_point_t p;
    gboolean ok = gtk_widget_compute_point(w, to, &GRAPHENE_POINT_INIT(0, 0), &p);
    if (any_bends && ok) {
        graphene_matrix_t up, down, other;
        to_window(w, &up);
        to_window(to, &down);
        if (!graphene_matrix_inverse(&down, &other))
            return FALSE;
        graphene_matrix_multiply(&up, &other, out);
        return TRUE;
    }
    graphene_matrix_init_translate(out, &GRAPHENE_POINT3D_INIT(p.x, p.y, 0));
    return ok;
}

gboolean gtk_widget_compute_bounds(GtkWidget *w, GtkWidget *to, graphene_rect_t *out) {
    graphene_point_t p;
    const KnStyle *s = kg_css(w);
    if (any_bends) {
        graphene_matrix_t m;
        gboolean ok = gtk_widget_compute_transform(w, to, &m);
        graphene_rect_t r = GRAPHENE_RECT_INIT(-kg_side(s, 3), -kg_side(s, 0), W(w)->width + around(w, FALSE),
                                               W(w)->height + around(w, TRUE));
        graphene_rect_init(out, 0, 0, 0, 0);
        if (ok)
            graphene_matrix_transform_bounds(&m, &r, out);
        return ok;
    }
    gboolean ok = gtk_widget_compute_point(w, to, &GRAPHENE_POINT_INIT(-kg_side(s, 3), -kg_side(s, 0)), &p);
    if (ok)
        graphene_rect_init(out, p.x, p.y, W(w)->width + around(w, FALSE), W(w)->height + around(w, TRUE));
    else
        graphene_rect_init(out, 0, 0, 0, 0);
    return ok;
}

gboolean gtk_widget_translate_coordinates(GtkWidget *w, GtkWidget *to, double x, double y, double *ox, double *oy) {
    graphene_point_t p;
    gboolean ok = gtk_widget_compute_point(w, to, &GRAPHENE_POINT_INIT(x, y), &p);
    if (ox)
        *ox = p.x;
    if (oy)
        *oy = p.y;
    return ok;
}

void gtk_widget_get_allocation(GtkWidget *w, GtkAllocation *a) {
    GtkWidgetFields *f = W(w);
    *a = (GtkAllocation) {f->x + f->given_x, f->y + f->given_y, gtk_widget_get_allocated_width(w),
                          gtk_widget_get_allocated_height(w)};
}

static gboolean real_contains(GtkWidget *w, double x, double y) {
    const KnStyle *s = kg_css(w);
    x += kg_side(s, 3);
    y += kg_side(s, 0);
    return x >= 0 && y >= 0 && x < gtk_widget_get_allocated_width(w) && y < gtk_widget_get_allocated_height(w);
}

struct skipped {
    GtkPickFlags flags;
};

static int skip_picking(KnNode n, void *data) {
    GtkPickFlags flags = ((struct skipped *) data)->flags;
    GtkWidget *w = kg_widget_of(n);
    if (!w)
        return FALSE;
    return (!(flags & GTK_PICK_NON_TARGETABLE) && !W(w)->can_target) ||
           (!(flags & GTK_PICK_INSENSITIVE) && W(w)->states & GTK_STATE_FLAG_INSENSITIVE) || !W(w)->mapped;
}

/* The same without the engine, which doesn't know what is turned. */
static GtkWidget *pick_bent(GtkWidget *w, graphene_point_t p, GtkPickFlags flags) {
    GtkWidgetFields *f = W(w);
    if (!f->mapped || (!(flags & GTK_PICK_NON_TARGETABLE) && !f->can_target) ||
        (!(flags & GTK_PICK_INSENSITIVE) && f->states & GTK_STATE_FLAG_INSENSITIVE))
        return NULL;
    gboolean in = p.x >= 0 && p.y >= 0 && p.x < f->width && p.y < f->height;
    if (!in && f->overflow == GTK_OVERFLOW_HIDDEN)
        return NULL;
    for (GtkWidget *c = f->last; c; c = W(c)->prev) {
        graphene_matrix_t m;
        graphene_point_t q;
        if (W(c)->window)
            continue;
        one_up(c, &m);
        GtkWidget *found = back(&m, &p, &q) ? pick_bent(c, q, flags) : NULL;
        if (found)
            return found;
    }
    return gtk_widget_contains(w, p.x, p.y) ? w : NULL;
}

GtkWidget *gtk_widget_pick(GtkWidget *w, double x, double y, GtkPickFlags flags) {
    KgWindow *window = kg_window_of(w);
    if (!window || !W(w)->mapped)
        return NULL;
    if (any_bends)
        return pick_bent(w, GRAPHENE_POINT_INIT(x, y), flags);
    /* From the top, as that is what has a place. */
    double cx, cy;
    corner(w, &cx, &cy);
    KnNode n = kn_at(kg_node(window->widget), x + cx, y + cy, skip_picking, &(struct skipped) {flags});
    GtkWidget *found = kg_widget_of(n);
    return found && (found == w || gtk_widget_is_ancestor(found, w)) ? found
           : gtk_widget_contains(w, x, y)                            ? w
                                                                     : NULL;
}

void gtk_widget_set_size_request(GtkWidget *w, int width, int height) {
    if (width >= -1)
        gtk_widget__put_width_request(w, width);
    if (height >= -1)
        gtk_widget__put_height_request(w, height);
}

void gtk_widget_get_size_request(GtkWidget *w, int *width, int *height) {
    if (width)
        *width = W(w)->width_request;
    if (height)
        *height = W(w)->height_request;
}

/* ---- Directions ---- */

GtkTextDirection gtk_widget_get_direction(GtkWidget *w) {
    return W(w)->direction == GTK_TEXT_DIR_NONE ? default_direction : W(w)->direction;
}

void gtk_widget_set_direction(GtkWidget *w, GtkTextDirection d) {
    GtkTextDirection old = gtk_widget_get_direction(w);
    W(w)->direction = d;
    if (gtk_widget_get_direction(w) != old) {
        g_signal_emit(w, sig_direction, 0, old);
        gtk_widget_queue_resize(w);
    }
}

GtkTextDirection gtk_widget_get_default_direction(void) {
    return default_direction;
}

void gtk_widget_set_default_direction(GtkTextDirection d) {
    default_direction = d;
}

/* ---- Classes for style sheets ---- */

gboolean gtk_widget_has_css_class(GtkWidget *w, const char *name) {
    char **have = W(w)->css_classes;
    return have && g_strv_contains((const char *const *) have, name);
}

void gtk_widget_add_css_class(GtkWidget *w, const char *name) {
    g_return_if_fail(GTK_IS_WIDGET(w) && name);
    if (!*name || gtk_widget_has_css_class(w, name))
        return;
    GStrvBuilder *b = g_strv_builder_new();
    if (W(w)->css_classes)
        g_strv_builder_addv(b, (const char **) W(w)->css_classes);
    g_strv_builder_add(b, name);
    char **new = g_strv_builder_end(b);
    gtk_widget__put_css_classes(w, new);
    g_strfreev(new);
    g_strv_builder_unref(b);
}

void gtk_widget_remove_css_class(GtkWidget *w, const char *name) {
    if (!gtk_widget_has_css_class(w, name))
        return;
    GStrvBuilder *b = g_strv_builder_new();
    for (char **c = W(w)->css_classes; *c; c++)
        if (strcmp(*c, name))
            g_strv_builder_add(b, *c);
    char **new = g_strv_builder_end(b);
    gtk_widget__put_css_classes(w, new);
    g_strfreev(new);
    g_strv_builder_unref(b);
}

char **gtk_widget_get_css_classes(GtkWidget *w) {
    return W(w)->css_classes ? g_strdupv(W(w)->css_classes) : g_new0(char *, 1);
}

const char *gtk_widget_get_css_name(GtkWidget *w) {
    return W(w)->css_name ? W(w)->css_name : KG_CLASS_OF(w)->css_name;
}

const char *gtk_widget_get_name(GtkWidget *w) {
    return W(w)->name && *W(w)->name ? W(w)->name : G_OBJECT_TYPE_NAME(w);
}

/* ---- Focus ---- */

gboolean gtk_widget_is_focus(GtkWidget *w) {
    return W(w)->root && gtk_root_get_focus(W(w)->root) == w;
}

gboolean gtk_widget_has_visible_focus(GtkWidget *w) {
    GtkRoot *r = W(w)->root;
    return W(w)->has_focus && GTK_IS_WINDOW(r) && gtk_window_get_focus_visible(GTK_WINDOW(r));
}

GtkWidget *gtk_widget_get_focus_child(GtkWidget *w) {
    return W(w)->focus_child;
}

void gtk_widget_set_focus_child(GtkWidget *w, GtkWidget *child) {
    GTK_WIDGET_GET_CLASS(w)->set_focus_child(w, child);
}

static void real_set_focus_child(GtkWidget *w, GtkWidget *child) {
    W(w)->focus_child = child;
}

static gboolean can_focus(GtkWidget *w) {
    return W(w)->visible && !W(w)->unshown && gtk_widget_is_sensitive(w) && W(w)->can_focus;
}

gboolean gtk_widget_grab_focus(GtkWidget *w) {
    g_return_val_if_fail(GTK_IS_WIDGET(w), FALSE);
    if (!can_focus(w) || !W(w)->root)
        return FALSE;
    return GTK_WIDGET_GET_CLASS(w)->grab_focus(w);
}

static gboolean real_grab_focus(GtkWidget *w) {
    if (W(w)->focusable) {
        for (GtkWidget *p = W(w)->parent; p; p = W(p)->parent)
            if (!W(p)->can_focus)
                return FALSE;
        gtk_root_set_focus(W(w)->root, w);
        return TRUE;
    }
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        if (!GTK_IS_NATIVE(c) && gtk_widget_grab_focus(c))
            return TRUE;
    return FALSE;
}

gboolean gtk_widget_child_focus(GtkWidget *w, GtkDirectionType d) {
    g_return_val_if_fail(GTK_IS_WIDGET(w), FALSE);
    if (!can_focus(w) || !gtk_widget_is_drawable(w))
        return FALSE;
    return GTK_WIDGET_GET_CLASS(w)->focus(w, d);
}

struct target {
    GtkWidget *w;
    double main, cross;
};

static int by_place(const void *a, const void *b) {
    const struct target *x = a, *y = b;
    double d = x->main != y->main ? x->main - y->main : x->cross - y->cross;
    return d < 0 ? -1 : d > 0;
}

/* Go on to the next child in a direction. */
gboolean kg_focus_children(GtkWidget *w, GtkDirectionType d) {
    GArray *list = g_array_new(FALSE, FALSE, sizeof(struct target));
    gboolean tab = d == GTK_DIR_TAB_FORWARD || d == GTK_DIR_TAB_BACKWARD;
    gboolean down = d == GTK_DIR_UP || d == GTK_DIR_DOWN;
    gboolean back = d == GTK_DIR_TAB_BACKWARD || d == GTK_DIR_UP || d == GTK_DIR_LEFT;
    GtkWidget *now = W(w)->focus_child, *focus = W(w)->root ? gtk_root_get_focus(W(w)->root) : NULL;
    graphene_rect_t from;
    double mid = 0;
    if (!tab && focus && gtk_widget_compute_bounds(focus, w, &from))
        mid = down ? from.origin.x + from.size.width / 2 : from.origin.y + from.size.height / 2;
    int i = 0;
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next, i++) {
        if (!can_focus(c) || !W(c)->mapped || (GTK_IS_NATIVE(c) && c != now))
            continue;
        struct target t = {c, i, 0};
        graphene_rect_t r;
        if (!tab && gtk_widget_compute_bounds(c, w, &r)) {
            t.main = down ? r.origin.y : r.origin.x;
            float start = down ? r.origin.x : r.origin.y, size = down ? r.size.width : r.size.height;
            t.cross = fabs(start + size / 2 - mid);
        }
        g_array_append_val(list, t);
    }
    if (!tab)
        qsort(list->data, list->len, sizeof(struct target), by_place);
    int n = list->len, at = back ? n : -1;
    for (i = 0; i < n; i++)
        if (g_array_index(list, struct target, i).w == now)
            at = i;
    gboolean ok = at >= 0 && at < n && gtk_widget_child_focus(now, d);
    double line = at >= 0 && at < n ? g_array_index(list, struct target, at).main : 0;
    for (i = back ? at - 1 : at + 1; !ok && i >= 0 && i < n; i += back ? -1 : 1) {
        struct target *t = &g_array_index(list, struct target, i);
        /* Arrows don't go to what is beside it. */
        if (!tab && now && at >= 0 && at < n && t->main == line)
            continue;
        ok = gtk_widget_child_focus(t->w, d);
    }
    g_array_free(list, TRUE);
    return ok;
}

static gboolean real_focus(GtkWidget *w, GtkDirectionType d) {
    if (!W(w)->focusable)
        return kg_focus_children(w, d);
    gboolean inside = W(w)->focus_child != NULL, here = gtk_widget_is_focus(w);
    if (d == GTK_DIR_TAB_BACKWARD || d == GTK_DIR_UP || d == GTK_DIR_LEFT) {
        if (here)
            return FALSE;
        return kg_focus_children(w, d) || gtk_widget_grab_focus(w);
    }
    if (!inside && !here)
        return gtk_widget_grab_focus(w) || kg_focus_children(w, d);
    return kg_focus_children(w, d);
}

static void real_move_focus(GtkWidget *w, GtkDirectionType d) {
    GtkRoot *r = W(w)->root;
    if (GTK_IS_WINDOW(r) && (GtkWidget *) r != w)
        g_signal_emit(r, sig_move_focus, 0, d);
}

static gboolean real_keynav_failed(GtkWidget *w, GtkDirectionType d) {
    return d != GTK_DIR_TAB_FORWARD && d != GTK_DIR_TAB_BACKWARD;
}

gboolean gtk_widget_keynav_failed(GtkWidget *w, GtkDirectionType d) {
    gboolean r = FALSE;
    g_signal_emit(w, sig_keynav, 0, d, &r);
    return r;
}

static gboolean real_mnemonic(GtkWidget *w, gboolean cycling) {
    if (!cycling && KG_CLASS_OF(w)->activate_signal)
        return gtk_widget_activate(w);
    return gtk_widget_grab_focus(w);
}

gboolean gtk_widget_mnemonic_activate(GtkWidget *w, gboolean cycling) {
    gboolean done = TRUE;
    if (gtk_widget_is_sensitive(w))
        g_signal_emit(w, sig_mnemonic, 0, cycling, &done);
    return done;
}

GList *gtk_widget_list_mnemonic_labels(GtkWidget *w) {
    return g_list_copy(W(w)->mnemonics);
}
void gtk_widget_add_mnemonic_label(GtkWidget *w, GtkWidget *label) {
    W(w)->mnemonics = g_list_prepend(W(w)->mnemonics, label);
}
void gtk_widget_remove_mnemonic_label(GtkWidget *w, GtkWidget *label) {
    W(w)->mnemonics = g_list_remove(W(w)->mnemonics, label);
}

gboolean gtk_widget_activate(GtkWidget *w) {
    guint s = KG_CLASS_OF(w)->activate_signal;
    if (!s || !gtk_widget_is_sensitive(w))
        return FALSE;
    GSignalQuery q;
    g_signal_query(s, &q);
    if (q.return_type == G_TYPE_BOOLEAN) {
        gboolean r = FALSE;
        g_signal_emit(w, s, 0, &r);
        return r;
    }
    g_signal_emit(w, s, 0);
    return TRUE;
}

void gtk_widget_activate_default(GtkWidget *w) {
    gtk_widget_activate_action_variant(w, "default.activate", NULL);
}

void gtk_widget_error_bell(GtkWidget *w) {}

/* ---- Every frame ---- */

typedef struct {
    guint id;
    GtkTickCallback f;
    gpointer data;
    GDestroyNotify free;
    gboolean gone;
} Tick;

guint gtk_widget_add_tick_callback(GtkWidget *w, GtkTickCallback f, gpointer data, GDestroyNotify free) {
    static guint last;
    Tick *t = g_new0(Tick, 1);
    *t = (Tick) {++last, f, data, free, FALSE};
    W(w)->ticks = g_list_append(W(w)->ticks, t);
    wants_frame(w);
    return t->id;
}

void gtk_widget_remove_tick_callback(GtkWidget *w, guint id) {
    for (GList *i = W(w)->ticks; i; i = i->next)
        if (((Tick *) i->data)->id == id)
            ((Tick *) i->data)->gone = TRUE;
    wants_frame(w);
}

static void drop_ticks(GtkWidget *w, gboolean all) {
    for (GList *i = W(w)->ticks, *next; i; i = next) {
        Tick *t = i->data;
        next = i->next;
        if (all || t->gone) {
            W(w)->ticks = g_list_delete_link(W(w)->ticks, i);
            if (t->free)
                t->free(t->data);
            g_free(t);
        }
    }
}

void kg_run_ticks(GtkWidget *w) {
    if (!W(w)->mapped)
        return;
    g_object_ref(w);
    if (W(w)->ticks) {
        GList *now = g_list_copy(W(w)->ticks);
        for (GList *i = now; i; i = i->next) {
            Tick *t = i->data;
            if (!t->gone && t->f(w, kg_clock(), t->data) == G_SOURCE_REMOVE)
                t->gone = TRUE;
        }
        g_list_free(now);
        drop_ticks(w, FALSE);
        if (W(w)->ticks)
            wants_frame(w);
    }
    for (GtkWidget *c = W(w)->first, *next; c; c = next) {
        next = W(c)->next;
        if (!W(c)->window)
            kg_run_ticks(c);
    }
    g_object_unref(w);
}

GdkFrameClock *gtk_widget_get_frame_clock(GtkWidget *w) {
    return W(w)->realized || W(w)->root ? kg_clock() : NULL;
}

/* ---- Surroundings ---- */

GdkDisplay *gtk_widget_get_display(GtkWidget *w) {
    return kg_display();
}
GtkSettings *gtk_widget_get_settings(GtkWidget *w) {
    return gtk_settings_get_default();
}
GdkClipboard *gtk_widget_get_clipboard(GtkWidget *w) {
    return gdk_display_get_clipboard(kg_display());
}
GdkClipboard *gtk_widget_get_primary_clipboard(GtkWidget *w) {
    return gdk_display_get_primary_clipboard(kg_display());
}
int gtk_widget_get_scale_factor(GtkWidget *w) {
    return 1;
}

void gtk_widget_get_color(GtkWidget *w, GdkRGBA *c) {
    guint32 v = kg_css(w)->color;
    *c = (GdkRGBA) {(v >> 16 & 255) / 255.0f, (v >> 8 & 255) / 255.0f, (v & 255) / 255.0f, (v >> 24) / 255.0f};
}

void gtk_widget_set_cursor_from_name(GtkWidget *w, const char *name) {
    GdkCursor *c = name ? gdk_cursor_new_from_name(name, NULL) : NULL;
    gtk_widget_set_cursor(w, c);
    g_clear_object(&c);
}

static PangoFontMap *font_map(void) {
    return pango_cairo_font_map_get_default();
}

PangoContext *gtk_widget_create_pango_context(GtkWidget *w) {
    PangoContext *c = pango_font_map_create_context(font_map());
    const KnStyle *s = kg_css(w);
    PangoFontDescription *d = pango_font_description_new();
    pango_font_description_set_family(d, *s->font ? s->font : "sans-serif");
    pango_font_description_set_absolute_size(d, s->font_size * PANGO_SCALE);
    pango_font_description_set_weight(d, s->weight);
    pango_font_description_set_style(d, s->italic ? PANGO_STYLE_ITALIC : PANGO_STYLE_NORMAL);
    pango_context_set_font_description(c, d);
    pango_font_description_free(d);
    pango_context_set_base_dir(c, gtk_widget_get_direction(w) == GTK_TEXT_DIR_RTL ? PANGO_DIRECTION_RTL
                                                                                  : PANGO_DIRECTION_LTR);
    pango_context_set_language(c, pango_language_get_default());
    pango_cairo_context_set_resolution(c, 96);
    pango_context_set_round_glyph_positions(c, FALSE);
    return c;
}

PangoContext *gtk_widget_get_pango_context(GtkWidget *w) {
    if (!W(w)->pango)
        W(w)->pango = gtk_widget_create_pango_context(w);
    return W(w)->pango;
}

PangoLayout *gtk_widget_create_pango_layout(GtkWidget *w, const char *text) {
    PangoLayout *l = pango_layout_new(gtk_widget_get_pango_context(w));
    if (text)
        pango_layout_set_text(l, text, -1);
    return l;
}

PangoFontMap *gtk_widget_get_font_map(GtkWidget *w) {
    return NULL;
}
void gtk_widget_set_font_map(GtkWidget *w, PangoFontMap *m) {}
const cairo_font_options_t *gtk_widget_get_font_options(GtkWidget *w) {
    return NULL;
}
void gtk_widget_set_font_options(GtkWidget *w, const cairo_font_options_t *o) {}

void gtk_widget_trigger_tooltip_query(GtkWidget *w) {}

/* ---- Drawing ---- */

/* A widget as it looks now, larger or smaller. It's placed around its border. */
GskRenderNode *kg_widget_node(GtkWidget *w, double scale) {
    GdkTexture *kg_texture_of(cairo_surface_t *);
    GtkWidgetFields *f = W(w);
    KnPicture p = {sizeof p};
    if (f->painting || !f->mapped)
        return NULL;
    f->painting = 1;
    kg_draw_below(w);
    f->painting = 0;
    kn_paint(kg_node(w), scale, &p);
    if (!p.pixels)
        return NULL;
    cairo_surface_t *s = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, p.width, p.height);
    unsigned char *to = cairo_image_surface_get_data(s);
    for (int y = 0; to && y < p.height; y++)
        memcpy(to + y * cairo_image_surface_get_stride(s), p.pixels + (gsize) y * p.width, p.width * 4);
    cairo_surface_mark_dirty(s);
    GdkTexture *t = kg_texture_of(s);
    GskRenderNode *n = gsk_texture_node_new(t, &GRAPHENE_RECT_INIT(p.x, p.y, p.width / scale, p.height / scale));
    g_object_unref(t);
    return n;
}

static gboolean is_ours(gpointer);
void gtk_widget_snapshot_child(GtkWidget *w, GtkWidget *child, GtkSnapshot *s) {
    void kg_snapshot_children(GtkSnapshot *);
    gboolean kg_snapshot_is_plain(GtkSnapshot *), kg_snapshot_is_live(GtkSnapshot *);
    GtkWidgetFields *f = W(child);
    if (f->window || !f->mapped)
        return;
    /* The engine draws it, unless something was done to it. */
    if (!f->bend && kg_snapshot_is_plain(s)) {
        kg_snapshot_children(s);
        f->shown_by = ENGINE;
        return;
    }
    float sx = 1, sy = 1, dx, dy;
    if (f->bend && gsk_transform_get_category(f->bend) >= GSK_TRANSFORM_CATEGORY_2D_AFFINE)
        gsk_transform_to_affine(f->bend, &sx, &sy, &dx, &dy);
    GskRenderNode *n = kg_widget_node(child, f->opacity > 0 ? CLAMP(MAX(fabsf(sx), fabsf(sy)), 1, 4) : 1);
    f->copied = 1;
    /* A thumbnail that an app makes on the side doesn't take the widget itself away. */
    if (f->shown_by != ENGINE || kg_snapshot_is_live(s) || is_ours(GTK_WIDGET_GET_CLASS(w)->snapshot))
        f->shown_by = PARENT;
    if (!n)
        return;
    gtk_snapshot_save(s);
    if (f->bend)
        gtk_snapshot_transform(s, f->bend);
    gtk_snapshot_translate(s, &GRAPHENE_POINT_INIT(f->given_x + f->x, f->given_y + f->y));
    gtk_snapshot_append_node(s, n);
    gtk_snapshot_restore(s);
    gsk_render_node_unref(n);
}

static void real_snapshot(GtkWidget *w, GtkSnapshot *s) {
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        gtk_widget_snapshot_child(w, c, s);
}

/* Our own widgets leave their children to the engine without saying so. */
static gboolean is_ours(gpointer f) {
    static GHashTable *known;
    static Dl_info me;
    gpointer yes;
    if (!known) {
        known = g_hash_table_new(NULL, NULL);
        dladdr((void *) is_ours, &me);
    }
    if (!g_hash_table_lookup_extended(known, f, NULL, &yes)) {
        Dl_info i;
        yes = GINT_TO_POINTER(dladdr(f, &i) && i.dli_fbase == me.dli_fbase);
        g_hash_table_insert(known, f, yes);
    }
    return yes != NULL;
}

/* Draw what widgets draw by themselves, if they asked for it. */
void kg_draw_below(GtkWidget *w) {
    GtkWidgetFields *f = W(w);
    if (!f->mapped)
        return;
    GtkWidgetClass *c = GTK_WIDGET_GET_CLASS(w);
    /* Pictures of widgets have to follow what those do. */
    if (f->redraw || f->pictured || f->bends) {
        f->redraw = 0;
        if (c->snapshot != real_snapshot || f->bends || f->pictured) {
            void kg_snapshot_split(GtkSnapshot *, GskRenderNode **, GskRenderNode **);
            void kg_snapshot_live(GtkSnapshot *);
            GtkSnapshot *s = gtk_snapshot_new();
            kg_snapshot_live(s);
            GskRenderNode *below, *above;
            gboolean all = is_ours(c->snapshot), any = FALSE, bends = FALSE;
            for (GtkWidget *i = f->first; i; i = W(i)->next)
                W(i)->shown_by = all && !W(i)->bend ? ENGINE : NOBODY, W(i)->copied = 0;
            c->snapshot(w, s);
            for (GtkWidget *i = f->first; i; i = W(i)->next) {
                if (W(i)->window || !W(i)->mapped)
                    continue;
                kn_set_elsewhere(kg_node(i), W(i)->shown_by != ENGINE);
                any |= W(i)->copied;
                bends |= W(i)->bend != NULL;
            }
            f->pictured = any;
            f->bends = bends;
            kg_snapshot_split(s, &below, &above);
            const KnStyle *css = kg_css(w);
            int left = kg_side(css, 3), top = kg_side(css, 0);
            KnPicture a = kg_picture(below, f->width, f->height), b = kg_picture(above, f->width, f->height);
            a.x += left, a.y += top, b.x += left, b.y += top;
            kn_set_pictures(f->node, &a, a.pixels ? 1 : 0, &b, b.pixels ? 1 : 0);
            g_free((void *) a.pixels);
            g_free((void *) b.pixels);
            g_clear_pointer(&below, gsk_render_node_unref);
            g_clear_pointer(&above, gsk_render_node_unref);
        }
    }
    for (GtkWidget *i = f->first; i; i = W(i)->next)
        if (!W(i)->window && (W(i)->shown_by == ENGINE || !W(i)->shown_by))
            kg_draw_below(i);
}

/* ---- Pictures of widgets ---- */

static GList *paintables;

static int widget_width(GdkPaintable *p) {
    GtkWidget *w = GTK_WIDGET_PAINTABLE_P(p)->widget;
    return w && W(w)->mapped ? gtk_widget_get_allocated_width(w) : 0;
}
static int widget_height(GdkPaintable *p) {
    GtkWidget *w = GTK_WIDGET_PAINTABLE_P(p)->widget;
    return w && W(w)->mapped ? gtk_widget_get_allocated_height(w) : 0;
}
static void widget_picture(GdkPaintable *p, GdkSnapshot *to, double width, double height) {
    GtkSnapshot *s = GTK_SNAPSHOT(to);
    int w = widget_width(p), h = widget_height(p);
    if (w <= 0 || h <= 0)
        return;
    GskRenderNode *n = kg_widget_node(GTK_WIDGET_PAINTABLE_P(p)->widget, CLAMP(MAX(width / w, height / h), 0.1, 4));
    if (!n)
        return;
    gtk_snapshot_push_clip(s, &GRAPHENE_RECT_INIT(0, 0, width, height));
    gtk_snapshot_save(s);
    gtk_snapshot_scale(s, width / w, height / h);
    gtk_snapshot_append_node(s, n);
    gtk_snapshot_restore(s);
    gtk_snapshot_pop(s);
    gsk_render_node_unref(n);
}
static GdkPaintable *widget_still(GdkPaintable *p) {
    GdkPaintable *kg_node_paintable(GskRenderNode *, const graphene_size_t *);
    int w = widget_width(p), h = widget_height(p);
    GskRenderNode *n = w > 0 && h > 0 ? kg_widget_node(GTK_WIDGET_PAINTABLE_P(p)->widget, 1) : NULL;
    return kg_node_paintable(n, &GRAPHENE_SIZE_INIT(w, h));
}
void gtk_widget_paintable__GdkPaintable(GdkPaintableInterface *i) {
    i->snapshot = widget_picture;
    i->get_current_image = widget_still;
    i->get_intrinsic_width = widget_width;
    i->get_intrinsic_height = widget_height;
}
void gtk_widget_paintable__init(GtkWidgetPaintable *p) {
    paintables = g_list_prepend(paintables, p);
}
void gtk_widget_paintable__finalize(GtkWidgetPaintable *p) {
    paintables = g_list_remove(paintables, p);
}
void gtk_widget_paintable__changed(GtkWidgetPaintable *p, int prop) {
    gdk_paintable_invalidate_size(GDK_PAINTABLE(p));
    gdk_paintable_invalidate_contents(GDK_PAINTABLE(p));
}
/* A window was drawn: tell those that show parts of it, if they changed. */
void kg_paintables_check(KgWindow *window) {
    GList *all = g_list_copy_deep(paintables, (GCopyFunc) g_object_ref, NULL);
    for (GList *i = all; i; i = i->next) {
        GtkWidgetPaintableFields *f = GTK_WIDGET_PAINTABLE_P(i->data);
        KnPicture p = {sizeof p};
        if (!f->widget || !W(f->widget)->mapped || kg_window_of(f->widget) != window)
            continue;
        int w = widget_width(i->data), h = widget_height(i->data);
        kn_paint(kg_node(f->widget), 1, &p);
        guint sum = 5381;
        for (gsize k = 0; p.pixels && k < (gsize) p.width * p.height; k++)
            sum = sum * 33 + p.pixels[k];
        if (w != f->seen_w || h != f->seen_h)
            gdk_paintable_invalidate_size(i->data);
        if (sum != f->seen)
            gdk_paintable_invalidate_contents(i->data);
        f->seen_w = w, f->seen_h = h, f->seen = sum;
    }
    g_list_free_full(all, g_object_unref);
}

/* ---- What the generated part asks for ---- */

void gtk_widget__changed(GtkWidget *w, int prop) {
    GtkWidgetFields *f = W(w);
    switch (prop) {
    case P_GTK_WIDGET_VISIBLE:
        if (f->node)
            kn_set_visible(f->node, f->visible && !f->unshown);
        if (f->visible)
            f->styled = 0, f->stale = 1, f->n_sizes[0] = f->n_sizes[1] = 0;
        if (f->parent && !f->window)
            gtk_widget_queue_resize(f->parent);
        g_signal_emit(w, f->visible ? sig_show : sig_hide, 0);
        break;
    case P_GTK_WIDGET_SENSITIVE: {
        gboolean above = f->parent && W(f->parent)->states & GTK_STATE_FLAG_INSENSITIVE;
        kg_state(w, GTK_STATE_FLAG_INSENSITIVE, !f->sensitive || above);
        break;
    }
    case P_GTK_WIDGET_NAME:
        if (f->node)
            kn_set_id(f->node, f->name ? f->name : "");
        look_changed(w);
        break;
    case P_GTK_WIDGET_CSS_CLASSES:
        if (f->node)
            apply_classes(w);
        look_changed(w);
        break;
    case P_GTK_WIDGET_OPACITY:
        if (f->node)
            kn_set_opacity(f->node, f->opacity);
        wants_frame(w);
        break;
    case P_GTK_WIDGET_OVERFLOW:
        if (f->node)
            kn_set_clip(f->node, f->overflow == GTK_OVERFLOW_HIDDEN);
        wants_frame(w);
        break;
    case P_GTK_WIDGET_HEXPAND:
        gtk_widget__put_hexpand_set(w, TRUE);
        gtk_widget_queue_resize(w);
        break;
    case P_GTK_WIDGET_VEXPAND:
        gtk_widget__put_vexpand_set(w, TRUE);
        gtk_widget_queue_resize(w);
        break;
    case P_GTK_WIDGET_WIDTH_REQUEST:
    case P_GTK_WIDGET_HEIGHT_REQUEST:
    case P_GTK_WIDGET_MARGIN_TOP:
    case P_GTK_WIDGET_MARGIN_BOTTOM:
    case P_GTK_WIDGET_MARGIN_START:
    case P_GTK_WIDGET_MARGIN_END:
    case P_GTK_WIDGET_HEXPAND_SET:
    case P_GTK_WIDGET_VEXPAND_SET:
        gtk_widget_queue_resize(w);
        break;
    case P_GTK_WIDGET_HALIGN:
    case P_GTK_WIDGET_VALIGN:
        gtk_widget_queue_allocate(w);
        break;
    case P_GTK_WIDGET_LAYOUT_MANAGER:
        if (f->layout_manager)
            GTK_LAYOUT_MANAGER_P(f->layout_manager)->widget = w;
        gtk_widget_queue_resize(w);
        break;
    case P_GTK_WIDGET_CURSOR:
        kg_set_cursor(w);
        break;
    case P_GTK_WIDGET_TOOLTIP_TEXT:
    case P_GTK_WIDGET_TOOLTIP_MARKUP:
        gtk_widget__put_has_tooltip(w, f->tooltip_text || f->tooltip_markup);
        break;
    }
}

/* Setting them to what they are already counts too. */
void gtk_widget_set_hexpand(GtkWidget *w, gboolean on) {
    gtk_widget__put_hexpand(w, on);
    gtk_widget__put_hexpand_set(w, TRUE);
}
void gtk_widget_set_vexpand(GtkWidget *w, gboolean on) {
    gtk_widget__put_vexpand(w, on);
    gtk_widget__put_vexpand_set(w, TRUE);
}
gboolean gtk_widget_get_hexpand(GtkWidget *w) {
    return W(w)->hexpand;
}
gboolean gtk_widget_get_vexpand(GtkWidget *w) {
    return W(w)->vexpand;
}

void gtk_widget_set_tooltip_text(GtkWidget *w, const char *text) {
    gtk_widget__put_tooltip_markup(w, NULL);
    gtk_widget__put_tooltip_text(w, KG_CONST(text));
}

void gtk_widget_set_layout_manager(GtkWidget *w, GtkLayoutManager *m) {
    GtkLayoutManager *old = W(w)->layout_manager;
    if (old)
        GTK_LAYOUT_MANAGER_P(old)->widget = NULL;
    gtk_widget__put_layout_manager(w, m);
    if (m)
        g_object_unref(m);
}

static void dispose(GObject *o) {
    GtkWidget *w = (GtkWidget *) o;
    W(w)->dying = 1;
    if (W(w)->parent)
        gtk_widget_unparent(w);
    else
        gtk_widget_set_visible(w, FALSE);
    g_signal_emit(w, sig_destroy, 0);
    GPtrArray *c = W(w)->controllers;
    W(w)->controllers = NULL;
    for (guint i = 0; c && i < c->len; i++) {
        kg_controller_set_widget(c->pdata[i], NULL);
        g_object_unref(c->pdata[i]);
    }
    g_clear_pointer(&c, g_ptr_array_unref);
    G_OBJECT_CLASS(g_type_class_peek_static(G_TYPE_INITIALLY_UNOWNED))->dispose(o);
}

void gtk_widget__finalize(GtkWidget *w) {
    GtkWidgetFields *f = W(w);
    kg_unparent_all(w);
    gsk_transform_unref(f->bend);
    drop_ticks(w, TRUE);
    kg_forget(w);
    if (f->node) {
        g_hash_table_remove(widgets, &f->node);
        kn_free(f->node);
    }
    for (GSList *g = g_object_get_qdata(G_OBJECT(w), groups_quark()); g; g = g->next) {}
    g_slist_free(g_object_steal_qdata(G_OBJECT(w), groups_quark()));
    g_strfreev(f->applied);
    g_clear_pointer(&f->groups, g_hash_table_unref);
    g_clear_pointer(&f->disabled_actions, g_hash_table_unref);
    g_clear_pointer(&f->template_children, g_hash_table_unref);
    g_clear_object(&f->context);
    g_clear_object(&f->pango);
    g_clear_object(&f->at);
    g_list_free(f->mnemonics);
    g_free(f->id);
}

/* While a widget is being made, its class isn't known until the last init. */
GtkLayoutManager *kg_layout_manager(GtkWidget *w) {
    GType layout = KG_CLASS_OF(w)->layout;
    if (layout && !W(w)->layout_manager)
        gtk_widget_set_layout_manager(w, g_object_new(layout, NULL));
    return W(w)->layout_manager;
}
GtkLayoutManager *gtk_widget_get_layout_manager(GtkWidget *w) {
    return kg_layout_manager(w);
}
static void constructed(GObject *o) {
    GtkWidget *w = (GtkWidget *) o;
    kg_layout_manager(w);
    if (W(w)->node) { /* made by the init of a parent class, with its name */
        kn_set_name(W(w)->node, gtk_widget_get_css_name(w));
        look_changed(w);
    }
    void kg_layout_ready(GtkWidget *);
    kg_layout_ready(w);
    G_OBJECT_CLASS(g_type_class_peek_static(G_TYPE_INITIALLY_UNOWNED))->constructed(o);
}

static void real_css_changed(GtkWidget *w, GtkCssStyleChange *c) {}
static void real_system_changed(GtkWidget *w, GtkSystemSetting s) {
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        system_changed(c, s);
}

/* Classes call these of their parents without a look. */
static void real_flags_changed(GtkWidget *w, GtkStateFlags old) {}
static void real_direction_changed(GtkWidget *w, GtkTextDirection old) {
    gtk_widget_queue_resize(w);
}

void gtk_widget__class_init(GtkWidgetClass *c) {
    GObjectClass *o = G_OBJECT_CLASS(c);
    o->dispose = dispose;
    o->constructed = constructed;
    c->show = real_show;
    c->hide = real_hide;
    c->map = real_map;
    c->unmap = real_unmap;
    c->realize = real_realize;
    c->unrealize = real_unrealize;
    c->root = real_root;
    c->unroot = real_unroot;
    c->size_allocate = real_size_allocate;
    c->get_request_mode = real_request_mode;
    c->measure = real_measure;
    c->mnemonic_activate = real_mnemonic;
    c->grab_focus = real_grab_focus;
    c->focus = real_focus;
    c->set_focus_child = real_set_focus_child;
    c->move_focus = real_move_focus;
    c->keynav_failed = real_keynav_failed;
    c->compute_expand = no_expand;
    c->css_changed = real_css_changed;
    c->system_setting_changed = real_system_changed;
    c->snapshot = real_snapshot;
    c->contains = real_contains;
    c->state_flags_changed = real_flags_changed;
    c->direction_changed = real_direction_changed;
    void kg_events_class(GtkWidgetClass *);
    kg_events_class(c);
    GtkWidgetClassPrivate *p = kg_class(c);
    p->css_name = "widget";
    p->role = GTK_ACCESSIBLE_ROLE_WIDGET;
    GType t = G_TYPE_FROM_CLASS(c);
    sig_destroy = g_signal_lookup("destroy", t);
    sig_show = g_signal_lookup("show", t);
    sig_hide = g_signal_lookup("hide", t);
    sig_map = g_signal_lookup("map", t);
    sig_unmap = g_signal_lookup("unmap", t);
    sig_realize = g_signal_lookup("realize", t);
    sig_unrealize = g_signal_lookup("unrealize", t);
    sig_flags = g_signal_lookup("state-flags-changed", t);
    sig_direction = g_signal_lookup("direction-changed", t);
    sig_mnemonic = g_signal_lookup("mnemonic-activate", t);
    sig_move_focus = g_signal_lookup("move-focus", t);
    sig_keynav = g_signal_lookup("keynav-failed", t);
}

void gtk_widget__init(GtkWidget *w) {
    GtkWidgetFields *f = W(w);
    /* A class can be on its own, so it may have to say this again. */
    f->visible = !g_type_is_a(G_OBJECT_TYPE(w), GTK_TYPE_NATIVE);
    f->baseline = f->given_base = -1;
    f->stale = 1;
    f->redraw = 1;
    f->states = 0;
}

/* ---- Classes ---- */

void gtk_widget_class_set_css_name(GtkWidgetClass *c, const char *name) {
    kg_class(c)->css_name = g_strdup(name);
}
const char *gtk_widget_class_get_css_name(GtkWidgetClass *c) {
    return kg_class(c)->css_name;
}
void gtk_widget_class_set_layout_manager_type(GtkWidgetClass *c, GType t) {
    kg_class(c)->layout = t;
}
GType gtk_widget_class_get_layout_manager_type(GtkWidgetClass *c) {
    return kg_class(c)->layout;
}
void gtk_widget_class_set_activate_signal(GtkWidgetClass *c, guint s) {
    kg_class(c)->activate_signal = s;
}
void gtk_widget_class_set_activate_signal_from_name(GtkWidgetClass *c, const char *name) {
    kg_class(c)->activate_signal = g_signal_lookup(name, G_TYPE_FROM_CLASS(c));
}
guint gtk_widget_class_get_activate_signal(GtkWidgetClass *c) {
    return kg_class(c)->activate_signal;
}
void gtk_widget_class_set_accessible_role(GtkWidgetClass *c, GtkAccessibleRole r) {
    kg_class(c)->role = r;
}
GtkAccessibleRole gtk_widget_class_get_accessible_role(GtkWidgetClass *c) {
    return kg_class(c)->role;
}

/* ---- For looking into apps: GTK_KNIGHT_TREE=1 prints what is in each window ---- */

static void print_tree(GtkWidget *w, int deep) {
    char **classes = gtk_widget_get_css_classes(w), *all = g_strjoinv(".", classes);
    graphene_rect_t r = {{0}};
    if (W(w)->parent && !gtk_widget_compute_bounds(w, W(w)->parent, &r)) {}
    const KnStyle *css = kg_css(w);
    g_printerr("%*s%s %s%s%s %g,%g %gx%g given %dx%d least %gx%g%s%s\n", deep * 2, "", G_OBJECT_TYPE_NAME(w), gtk_widget_get_css_name(w),
               *all ? "." : "", all, r.origin.x, r.origin.y, r.size.width, r.size.height, W(w)->given_w, W(w)->given_h,
               css->min_width, css->min_height, W(w)->visible ? "" : " hidden", W(w)->mapped ? "" : " unmapped");
    g_free(all);
    g_strfreev(classes);
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        print_tree(c, deep + 1);
}
static gboolean print_later(gpointer w) {
    print_tree(w, 0);
    return G_SOURCE_REMOVE;
}
void kg_tree(GtkWidget *w) {
    static int wanted = -1;
    if (wanted < 0)
        wanted = g_getenv("GTK_KNIGHT_TREE") != NULL;
    if (wanted)
        g_timeout_add_full(G_PRIORITY_DEFAULT, 300, print_later, g_object_ref(w), g_object_unref);
}
