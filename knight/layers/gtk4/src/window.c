/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* GtkWindow, GtkPopover and GtkApplication. */
#include "internal.h"
#include <math.h>
#include <string.h>

#define F(w) GTK_WINDOW_P(w)
#define KW(w) W(w)->window

static GListStore *toplevels;

GListModel *gtk_window_get_toplevels(void) {
    if (!toplevels)
        toplevels = g_list_store_new(GTK_TYPE_WIDGET);
    return G_LIST_MODEL(toplevels);
}
GList *gtk_window_list_toplevels(void) {
    GListModel *m = gtk_window_get_toplevels();
    GList *l = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(m); i++) {
        gpointer w = g_list_model_get_item(m, i);
        l = g_list_append(l, w);
        g_object_unref(w);
    }
    return l;
}

/* ---- Sizes ---- */

static GtkWidget *bar_of(GtkWindow *w) {
    GtkWidget *b = F(w)->titlebar;
    return b && W(b)->visible && !F(w)->fullscreened ? b : NULL;
}

static void window_measure(GtkWidget *w, GtkOrientation o, int size, int *min, int *nat, int *mb, int *nb) {
    GtkWidget *bar = bar_of(GTK_WINDOW(w)), *child = F(w)->child;
    *min = *nat = 0;
    if (child && gtk_widget_should_layout(child))
        gtk_widget_measure(child, o, size, min, nat, NULL, NULL);
    if (!*nat)
        *nat = 200; /* or nobody would see it */
    if (bar) {
        int a, b;
        gtk_widget_measure(bar, o, size, &a, &b, NULL, NULL);
        if (o == GTK_ORIENTATION_VERTICAL)
            *min += a, *nat += b;
        else
            *min = MAX(*min, a), *nat = MAX(*nat, b);
    }
}

static void window_allocate(GtkWidget *w, int width, int height, int baseline) {
    GtkWidget *bar = bar_of(GTK_WINDOW(w)), *child = F(w)->child;
    int top = 0;
    if (F(w)->titlebar)
        gtk_widget_set_child_visible(F(w)->titlebar, bar != NULL);
    if (bar) {
        top = kg_measure(bar, GTK_ORIENTATION_VERTICAL, width, TRUE);
        kg_put_at(bar, 0, 0, width, top);
    }
    if (child && gtk_widget_should_layout(child))
        kg_put_at(child, 0, top, width, MAX(0, height - top));
}

/* As large as it needs to be, and as the app would like it. */
static void wanted_size(GtkWindow *w, int *width, int *height, gboolean least) {
    GtkWidget *me = GTK_WIDGET(w);
    int dw = least ? 0 : F(w)->default_width, dh = least ? 0 : F(w)->default_height, nw, nh;
    gtk_widget_measure(me, GTK_ORIENTATION_HORIZONTAL, -1, width, &nw, NULL, NULL);
    void kg_screen_size(int *w, int *h);
    int most_w, most_h;
    kg_screen_size(&most_w, &most_h);
    if (!least)
        *width = MAX(*width, MIN(dw > 0 ? dw : nw, most_w));
    gtk_widget_measure(me, GTK_ORIENTATION_VERTICAL, *width, height, &nh, NULL, NULL);
    if (!least)
        *height = MAX(*height, MIN(dh > 0 ? dh : nh, most_h));
}

static gboolean move_focus(GtkWidget *, GtkDirectionType);
static void window_layout(GtkWidget *me) {
    GtkWindow *w = GTK_WINDOW(me);
    KgWindow *k = KW(me);
    gboolean loose = !(k->state & (KN_MAXIMIZED | KN_FULLSCREEN));
    int mw, mh, xw = 0, xh = 0;
    /* Pictures and such may have come since the size was asked for. */
    if (F(w)->fresh && !F(w)->sized && loose)
        wanted_size(w, &k->width, &k->height, FALSE);
    wanted_size(w, &mw, &mh, TRUE);
    if (!F(w)->resizable) {
        wanted_size(w, &mw, &mh, FALSE);
        xw = mw, xh = mh;
        if (loose)
            k->width = mw, k->height = mh;
    }
    if (mw != F(w)->min_w || mh != F(w)->min_h || xw != F(w)->max_w || xh != F(w)->max_h) {
        F(w)->min_w = mw, F(w)->min_h = mh, F(w)->max_w = xw, F(w)->max_h = xh;
        kn_set_limits(k->number, mw, mh, xw, xh);
    }
    if (loose) {
        k->width = MAX(k->width, mw);
        k->height = MAX(k->height, kg_measure(me, GTK_ORIENTATION_VERTICAL, k->width, FALSE));
        gtk_window__put_default_width(w, k->width);
        gtk_window__put_default_height(w, k->height);
    }
    if (W(me)->given_w != k->width || W(me)->given_h != k->height)
        gtk_widget_allocate(me, k->width, k->height, -1, NULL);
    else
        kg_sync(me);
    /* Now it is known what comes first. */
    if (F(w)->fresh) {
        F(w)->fresh = FALSE;
        gtk_window_set_focus_visible(w, FALSE); /* until somebody uses the keys */
        if (!F(w)->focus_widget)
            move_focus(me, GTK_DIR_TAB_FORWARD);
    }
}

void kg_class_if(GtkWidget *w, const char *name, gboolean on) {
    if (on)
        gtk_widget_add_css_class(w, name);
    else
        gtk_widget_remove_css_class(w, name);
}

static void window_event(GtkWidget *me, const KnEvent *e) {
    GtkWindow *w = GTK_WINDOW(me);
    KgWindow *k = KW(me);
    if (e->kind == KN_CLOSED) {
        gtk_window_close(w);
        return;
    }
    if (e->kind != KN_CONFIGURE)
        return;
    gboolean first = !k->configured;
    gboolean was_loose = !(k->state & (KN_MAXIMIZED | KN_FULLSCREEN));
    k->state = e->state;
    gtk_window__put_maximized(w, (e->state & KN_MAXIMIZED) != 0);
    gtk_window__put_fullscreened(w, (e->state & KN_FULLSCREEN) != 0);
    kg_class_if(me, "maximized", F(w)->maximized);
    kg_class_if(me, "fullscreen", F(w)->fullscreened);
    F(w)->sized = e->width > 0 && e->height > 0;
    if (F(w)->sized) {
        k->width = e->width;
        k->height = e->height;
    } else if (first || !was_loose) {
        wanted_size(w, &k->width, &k->height, FALSE);
    }
    k->configured = TRUE;
    GdkToplevelState state = 0;
    state |= F(w)->maximized ? GDK_TOPLEVEL_STATE_MAXIMIZED : 0;
    state |= F(w)->fullscreened ? GDK_TOPLEVEL_STATE_FULLSCREEN : 0;
    state |= F(w)->is_active ? GDK_TOPLEVEL_STATE_FOCUSED : 0;
    GdkSurface *s = gtk_native_get_surface(GTK_NATIVE(w));
    gdk_surface__put_width(s, k->width);
    gdk_surface__put_height(s, k->height);
    g_object_set_data(G_OBJECT(s), "kg-state", GINT_TO_POINTER(state));
    kg_window_controls(w);
    gtk_widget_queue_allocate(me);
}

/* ---- Showing and closing ---- */

static int parent_number(GtkWindow *w) {
    GtkWindow *p = F(w)->transient_for;
    return p && KW(p) ? KW(p)->number : 0;
}

static void default_bar(GtkWindow *w) {
    if (F(w)->titlebar || !F(w)->decorated)
        return;
    GtkWidget *bar = gtk_header_bar_new();
    gtk_widget_add_css_class(bar, "titlebar");
    gtk_widget_add_css_class(bar, "default-decoration");
    F(w)->own_bar = TRUE;
    F(w)->titlebar = g_object_ref_sink(bar);
    gtk_widget_set_parent(bar, GTK_WIDGET(w));
}

static void window_realize(GtkWidget *me) {
    default_bar(GTK_WINDOW(me));
    GTK_WIDGET_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->realize(me);
}

static gboolean move_focus(GtkWidget *me, GtkDirectionType d) {
    if (gtk_widget_child_focus(me, d))
        return TRUE;
    /* Start again at the other end. */
    GtkWindow *w = GTK_WINDOW(me);
    if (!F(w)->focus_widget || (d != GTK_DIR_TAB_FORWARD && d != GTK_DIR_TAB_BACKWARD))
        return FALSE;
    GtkWidget *old = F(w)->focus_widget;
    for (GtkWidget *p = old; p; p = W(p)->parent)
        W(p)->focus_child = NULL;
    if (gtk_widget_child_focus(me, d))
        return TRUE;
    gtk_window_set_focus(w, old);
    return FALSE;
}

static void window_show(GtkWidget *me) {
    GtkWindow *w = GTK_WINDOW(me);
    gtk_widget_set_visible(me, TRUE);
    if (W(me)->mapped || F(w)->gone)
        return;
    if (!kg_open()) {
        g_critical("Can't open a window without a desktop");
        return;
    }
    gtk_widget_realize(me);
    int number = kn_window(F(w)->title ? F(w)->title : g_get_application_name());
    if (!number)
        return;
    F(w)->min_w = F(w)->min_h = F(w)->max_w = F(w)->max_h = 0;
    kn_set_parent(number, parent_number(w));
    if (F(w)->wait_state)
        kn_set_state(number, F(w)->wait_state, 1);
    kg_window_shown(KW(me), number);
    F(w)->fresh = TRUE;
    gtk_widget_map(me);
}

static void window_hide(GtkWidget *me) {
    gtk_widget_set_visible(me, FALSE);
    if (!W(me)->mapped)
        return;
    gtk_widget_unmap(me);
    kg_window_hidden(KW(me));
    KW(me)->state = 0;
    void kg_window_active(GtkWidget *, gboolean);
    F(me)->keys = FALSE;
    kg_window_active(me, FALSE);
}

static gboolean window_close_request(GtkWindow *w) {
    if (F(w)->hide_on_close) {
        gtk_widget_set_visible(GTK_WIDGET(w), FALSE);
        return TRUE;
    }
    return FALSE;
}

void gtk_window_close(GtkWindow *w) {
    if (F(w)->gone)
        return;
    g_object_ref(w);
    gboolean stop = FALSE;
    g_signal_emit_by_name(w, "close-request", &stop);
    if (!stop)
        gtk_window_destroy(w);
    g_object_unref(w);
}

void gtk_window_destroy(GtkWindow *w) {
    if (F(w)->gone)
        return;
    F(w)->gone = TRUE;
    g_object_ref(w);
    for (GList *l = gtk_window_list_toplevels(), *i = l; i; i = i->next) {
        GtkWindow *o = GTK_IS_WINDOW(i->data) ? i->data : NULL;
        if (o && o != w && F(o)->transient_for == w) {
            if (F(o)->destroy_with_parent)
                gtk_window_destroy(o);
            else
                gtk_window_set_transient_for(o, NULL);
        }
    }
    window_hide(GTK_WIDGET(w));
    guint at;
    if (g_list_store_find(toplevels, w, &at))
        g_list_store_remove(toplevels, at);
    if (F(w)->application)
        gtk_application_remove_window(F(w)->application, w);
    gtk_widget_unrealize(GTK_WIDGET(w));
    g_object_unref(w); /* the one that kept it open */
    g_object_unref(w);
}

void gtk_window_present_with_time(GtkWindow *w, guint32 time) {
    gtk_widget_set_visible(GTK_WIDGET(w), TRUE);
}
void gtk_window_present(GtkWindow *w) {
    gtk_window_present_with_time(w, 0);
}

static void set_state(GtkWindow *w, int state, gboolean on) {
    F(w)->wait_state = on ? F(w)->wait_state | state : F(w)->wait_state & ~state;
    if (KW(w)->number)
        kn_set_state(KW(w)->number, state, on);
}
void gtk_window_maximize(GtkWindow *w) {
    set_state(w, KN_MAXIMIZED, TRUE);
}
void gtk_window_unmaximize(GtkWindow *w) {
    set_state(w, KN_MAXIMIZED, FALSE);
}
void gtk_window_fullscreen(GtkWindow *w) {
    set_state(w, KN_FULLSCREEN, TRUE);
}
void gtk_window_fullscreen_on_monitor(GtkWindow *w, GdkMonitor *m) {
    gtk_window_fullscreen(w);
}
void gtk_window_unfullscreen(GtkWindow *w) {
    set_state(w, KN_FULLSCREEN, FALSE);
}
void gtk_window_minimize(GtkWindow *w) {
    if (KW(w)->number)
        kn_minimize(KW(w)->number);
}
void gtk_window_unminimize(GtkWindow *w) {}
gboolean gtk_window_is_maximized(GtkWindow *w) {
    return F(w)->maximized || (!KW(w)->configured && F(w)->wait_state & KN_MAXIMIZED);
}
gboolean gtk_window_is_fullscreen(GtkWindow *w) {
    return F(w)->fullscreened || (!KW(w)->configured && F(w)->wait_state & KN_FULLSCREEN);
}
gboolean gtk_window_is_suspended(GtkWindow *w) {
    return FALSE;
}
void gtk_window_set_default_size(GtkWindow *w, int width, int height) {
    g_object_freeze_notify(G_OBJECT(w));
    gtk_window__put_default_width(w, width);
    gtk_window__put_default_height(w, height);
    g_object_thaw_notify(G_OBJECT(w));
    KgWindow *k = KW(w);
    if (k->configured && !(k->state & (KN_MAXIMIZED | KN_FULLSCREEN))) {
        wanted_size(w, &k->width, &k->height, FALSE);
        gtk_widget_queue_allocate(GTK_WIDGET(w));
    }
}
void gtk_window_get_default_size(GtkWindow *w, int *width, int *height) {
    if (width)
        *width = F(w)->default_width;
    if (height)
        *height = F(w)->default_height;
}

/* ---- Focus ---- */

GtkWidget *gtk_window_get_focus(GtkWindow *w) {
    return F(w)->focus_widget;
}

void gtk_window_set_focus(GtkWindow *w, GtkWidget *to) {
    GtkWidget *old = F(w)->focus_widget;
    if (to && !gtk_widget_is_sensitive(to))
        return;
    if (old == to)
        return;
    if (old)
        g_object_ref(old);
    if (to)
        g_object_ref(to);
    for (GtkWidget *p = old; p && W(p)->parent; p = W(p)->parent)
        gtk_widget_set_focus_child(W(p)->parent, NULL);
    for (GtkWidget *p = to; p && W(p)->parent; p = W(p)->parent)
        gtk_widget_set_focus_child(W(p)->parent, p);
    gtk_window__put_focus_widget(w, to);
    if (F(w)->is_active)
        kg_focus_moved(old, to);
    g_clear_object(&old);
    g_clear_object(&to);
}

GtkWidget *gtk_root_get_focus(GtkRoot *r) {
    if (GTK_IS_WINDOW(r))
        return F(r)->focus_widget;
    return NULL;
}
void gtk_root_set_focus(GtkRoot *r, GtkWidget *w) {
    if (GTK_IS_WINDOW(r))
        gtk_window_set_focus(GTK_WINDOW(r), w);
}
GdkDisplay *gtk_root_get_display(GtkRoot *r) {
    return kg_display();
}

static void backdrop(GtkWidget *w, gboolean on) {
    kg_state(w, GTK_STATE_FLAG_BACKDROP, on);
}

static gboolean settle(gpointer data) {
    GtkWindow *w = data;
    F(w)->idle = 0;
    gboolean on = F(w)->keys;
    if (on == F(w)->is_active)
        return G_SOURCE_REMOVE;
    g_object_ref(w);
    if (!on && F(w)->focus_widget)
        kg_focus_moved(F(w)->focus_widget, NULL);
    gtk_window__put_is_active(w, on);
    backdrop(GTK_WIDGET(w), !on);
    if (on) {
        if (F(w)->focus_widget)
            kg_focus_moved(NULL, F(w)->focus_widget);
        if (F(w)->application)
            gtk_application__put_active_window(F(w)->application, w);
    }
    g_object_unref(w);
    return G_SOURCE_REMOVE;
}

/* The keyboard came to a window or a popover, or left it. */
void kg_window_active(GtkWidget *me, gboolean here) {
    GtkRoot *r = GTK_IS_ROOT(me) ? GTK_ROOT(me) : W(me)->root;
    if (!GTK_IS_WINDOW(r))
        return;
    GtkWindow *w = GTK_WINDOW(r);
    F(w)->keys = here;
    g_clear_handle_id(&F(w)->idle, g_source_remove);
    /* It may only go to a popover of the same window. */
    if (here)
        settle(w);
    else if (W(w)->mapped)
        F(w)->idle = g_idle_add(settle, w);
    else
        settle(w);
}

/* ---- Keys ---- */

static gboolean run_accels(GtkWindow *w, GdkEvent *e) {
    GtkApplication *app = F(w)->application;
    if (!app || !GTK_APPLICATION_P(app)->accels)
        return FALSE;
    GHashTableIter i;
    gpointer action, accels;
    GtkWidget *from = F(w)->focus_widget ? F(w)->focus_widget : GTK_WIDGET(w);
    g_hash_table_iter_init(&i, GTK_APPLICATION_P(app)->accels);
    while (g_hash_table_iter_next(&i, &action, &accels))
        for (char **a = accels; *a; a++) {
            guint key;
            GdkModifierType mods;
            if (!gtk_accelerator_parse(*a, &key, &mods) || gdk_key_event_matches(e, key, mods) == GDK_KEY_MATCH_NONE)
                continue;
            char *name = NULL;
            GVariant *target = NULL;
            gboolean done = g_action_parse_detailed_name(action, &name, &target, NULL) &&
                            gtk_widget_activate_action_variant(from, name, target);
            g_free(name);
            g_clear_pointer(&target, g_variant_unref);
            if (done)
                return TRUE;
        }
    return FALSE;
}

gboolean kg_window_key(GtkWidget *root, GdkEvent *e, gboolean before) {
    if (!GTK_IS_WINDOW(root) || gdk_event_get_event_type(e) != GDK_KEY_PRESS)
        return FALSE;
    GdkModifierType mods = gdk_event_get_modifier_state(e) & gtk_accelerator_get_default_mod_mask();
    if (before)
        return run_accels(GTK_WINDOW(root), e);
    if (kg_run_wider_shortcuts(root, e))
        return TRUE;
    return mods == GDK_ALT_MASK && kg_mnemonic(root, gdk_key_event_get_keyval(e));
}

static void real_move_focus(GtkWidget *me, GtkDirectionType d) {
    if (GTK_IS_WINDOW(me)) {
        gtk_window_set_focus_visible(GTK_WINDOW(me), TRUE);
        GtkWidget *f = F(me)->focus_widget;
        if (!move_focus(me, d) && f)
            kg_state(f, GTK_STATE_FLAG_FOCUS_VISIBLE, TRUE);
    }
}
static gboolean window_focus(GtkWidget *me, GtkDirectionType d) {
    if (GTK_WIDGET_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->focus(me, d))
        return TRUE;
    return FALSE;
}
static void activate_focus(GtkWindow *w) {
    if (F(w)->focus_widget)
        gtk_widget_activate(F(w)->focus_widget);
}
static void activate_default(GtkWindow *w) {
    GtkWidget *d = F(w)->default_widget, *f = F(w)->focus_widget;
    if (d && gtk_widget_is_sensitive(d) && (!f || !gtk_widget_get_receives_default(f)))
        gtk_widget_activate(d);
    else if (f)
        gtk_widget_activate(f);
}
static void default_action(GtkWidget *w, const char *name, GVariant *args) {
    g_signal_emit_by_name(w, "activate-default");
}
static void minimize_action(GtkWidget *w, const char *name, GVariant *args) {
    gtk_window_minimize(GTK_WINDOW(w));
}
static void maximize_action(GtkWidget *w, const char *name, GVariant *args) {
    set_state(GTK_WINDOW(w), KN_MAXIMIZED, !F(w)->maximized);
}
static void close_action(GtkWidget *w, const char *name, GVariant *args) {
    gtk_window_close(GTK_WINDOW(w));
}

/* ---- The rest of GtkWindow ---- */

void gtk_window__changed(GtkWindow *w, int prop) {
    GtkWidget *me = GTK_WIDGET(w);
    switch (prop) {
    case P_GTK_WINDOW_TITLE:
        if (KW(w)->number)
            kn_set_title(KW(w)->number, F(w)->title ? F(w)->title : "");
        break;
    case P_GTK_WINDOW_TRANSIENT_FOR:
        if (KW(w)->number)
            kn_set_parent(KW(w)->number, parent_number(w));
        /* Its actions too. */
        if (F(w)->transient_for && F(F(w)->transient_for)->application && !F(w)->application)
            gtk_window_set_application(w, F(F(w)->transient_for)->application);
        kg_window_controls(w);
        break;
    /* An app that sets them wishes for it. */
    case P_GTK_WINDOW_MAXIMIZED:
        if (F(w)->maximized != ((KW(w)->state & KN_MAXIMIZED) != 0))
            set_state(w, KN_MAXIMIZED, F(w)->maximized);
        break;
    case P_GTK_WINDOW_FULLSCREENED:
        if (F(w)->fullscreened != ((KW(w)->state & KN_FULLSCREEN) != 0))
            set_state(w, KN_FULLSCREEN, F(w)->fullscreened);
        break;
    case P_GTK_WINDOW_FOCUS_VISIBLE:
        if (F(w)->focus_widget && F(w)->is_active)
            kg_state(F(w)->focus_widget, GTK_STATE_FLAG_FOCUS_VISIBLE, F(w)->focus_visible);
        break;
    case P_GTK_WINDOW_RESIZABLE:
    case P_GTK_WINDOW_DELETABLE:
        kg_window_controls(w);
        gtk_widget_queue_resize(me);
        break;
    case P_GTK_WINDOW_DECORATED:
        if (F(w)->own_bar)
            gtk_widget_set_visible(F(w)->titlebar, F(w)->decorated);
        else if (W(w)->realized)
            default_bar(w);
        gtk_widget_queue_resize(me);
        break;
    case P_GTK_WINDOW_DEFAULT_WIDTH:
    case P_GTK_WINDOW_DEFAULT_HEIGHT:
    case P_GTK_WINDOW_CHILD:
        /* The first focus goes to what is in the window, then to the title bar. */
        if (F(w)->child && F(w)->titlebar && W(F(w)->titlebar)->parent == me)
            gtk_widget_insert_before(F(w)->child, me, F(w)->titlebar);
        gtk_widget_queue_resize(me);
        break;
    }
}

void gtk_window_set_titlebar(GtkWindow *w, GtkWidget *bar) {
    GtkWidget *old = F(w)->titlebar;
    if (old == bar)
        return;
    if (bar)
        g_object_ref_sink(bar);
    F(w)->titlebar = bar;
    F(w)->own_bar = FALSE;
    if (old) {
        if (W(old)->parent == (GtkWidget *) w)
            gtk_widget_unparent(old);
        g_object_unref(old);
    }
    if (bar) {
        gtk_widget_set_parent(bar, GTK_WIDGET(w));
        gtk_widget_add_css_class(bar, "titlebar");
    } else if (W(w)->realized) {
        default_bar(w);
    }
    g_object_notify_by_pspec(G_OBJECT(w), gtk_window__props[P_GTK_WINDOW_TITLEBAR]);
    gtk_widget_queue_resize(GTK_WIDGET(w));
}
GtkWidget *gtk_window_get_titlebar(GtkWindow *w) {
    return F(w)->own_bar ? NULL : F(w)->titlebar;
}

void gtk_window_set_default_widget(GtkWindow *w, GtkWidget *d) {
    GtkWidget *old = F(w)->default_widget;
    if (old == d)
        return;
    if (old)
        gtk_widget_remove_css_class(old, "default");
    GtkWidget *f = F(w)->focus_widget;
    /* A button with the focus is what Enter presses. */
    if (d && (!f || !gtk_widget_get_receives_default(f)))
        gtk_widget_add_css_class(d, "default");
    gtk_window__put_default_widget(w, d);
}

void gtk_window_set_application(GtkWindow *w, GtkApplication *app) {
    GtkApplication *old = F(w)->application;
    if (old == app)
        return;
    if (old)
        gtk_application_remove_window(old, w);
    if (app)
        gtk_application_add_window(app, w);
}

static char *default_icon;
void gtk_window_set_default_icon_name(const char *name) {
    g_free(default_icon);
    default_icon = g_strdup(name);
}
const char *gtk_window_get_default_icon_name(void) {
    return default_icon;
}
void gtk_window_set_auto_startup_notification(gboolean on) {}
void gtk_window_set_interactive_debugging(gboolean on) {}

GtkWindowGroup *gtk_window_get_group(GtkWindow *w) {
    static GtkWindowGroup *any;
    if (w && F(w)->group)
        return F(w)->group;
    if (!any)
        any = gtk_window_group_new();
    return any;
}
gboolean gtk_window_has_group(GtkWindow *w) {
    return F(w)->group != NULL;
}
void gtk_window_group_add_window(GtkWindowGroup *g, GtkWindow *w) {
    if (F(w)->group == g)
        return;
    g_object_ref(g);
    if (F(w)->group)
        gtk_window_group_remove_window(F(w)->group, w);
    F(w)->group = g;
    GTK_WINDOW_GROUP_P(g)->windows = g_list_prepend(GTK_WINDOW_GROUP_P(g)->windows, w);
}
void gtk_window_group_remove_window(GtkWindowGroup *g, GtkWindow *w) {
    if (F(w)->group != g)
        return;
    GTK_WINDOW_GROUP_P(g)->windows = g_list_remove(GTK_WINDOW_GROUP_P(g)->windows, w);
    F(w)->group = NULL;
    g_object_unref(g);
}
GList *gtk_window_group_list_windows(GtkWindowGroup *g) {
    return g_list_copy(GTK_WINDOW_GROUP_P(g)->windows);
}

gboolean kg_window_blocked(KgWindow *k) {
    GtkWidget *me = k->widget;
    GtkWindow *w = GTK_IS_WINDOW(me) ? GTK_WINDOW(me) : NULL;
    if (!w)
        return FALSE;
    GListModel *m = gtk_window_get_toplevels();
    for (guint i = 0; i < g_list_model_get_n_items(m); i++) {
        gpointer other = g_list_model_get_item(m, i);
        g_object_unref(other);
        if (other == (gpointer) w || !GTK_IS_WINDOW(other) || !F(other)->modal || !W(other)->mapped)
            continue;
        for (GtkWindow *p = F(other)->transient_for; p; p = F(p)->transient_for)
            if (p == w)
                return TRUE;
    }
    return FALSE;
}

/* A few pixels at the border are for changing its size. */
int kg_window_edge(KgWindow *k, double x, double y) {
    GtkWindow *w = GTK_IS_WINDOW(k->widget) ? GTK_WINDOW(k->widget) : NULL;
    if (!w || !F(w)->resizable || !F(w)->decorated || k->state & (KN_MAXIMIZED | KN_FULLSCREEN))
        return 0;
    int near = 5, corner = 14;
    int s = (x < near ? KN_LEFT : x >= k->width - near ? KN_RIGHT : 0) |
            (y < near ? KN_TOP : y >= k->height - near ? KN_BOTTOM : 0);
    if (s & (KN_LEFT | KN_RIGHT))
        s |= y < corner ? KN_TOP : y >= k->height - corner ? KN_BOTTOM : 0;
    if (s & (KN_TOP | KN_BOTTOM))
        s |= x < corner ? KN_LEFT : x >= k->width - corner ? KN_RIGHT : 0;
    return s;
}

void gtk_window__init(GtkWindow *w) {
    W(w)->visible = FALSE;
    GtkWidget *me = GTK_WIDGET(w);
    KgWindow *k = KW(w) = kg_window_new(me, FALSE);
    k->layout = window_layout;
    k->event = window_event;
    F(w)->resizable = F(w)->decorated = F(w)->deletable = TRUE;
    gtk_widget__put_root(me, GTK_ROOT(w));
    W(w)->focusable = FALSE;
    W(w)->states |= GTK_STATE_FLAG_BACKDROP;
    gtk_widget_add_css_class(me, "background");
    gtk_widget_add_css_class(me, "csd");
    gtk_widget_set_overflow(me, GTK_OVERFLOW_HIDDEN);
    gtk_window_get_toplevels();
    g_object_ref_sink(w);
    g_list_store_append(toplevels, w);
    g_object_unref(w);
    g_object_ref(w); /* until gtk_window_destroy() */
}

void gtk_window__finalize(GtkWindow *w) {
    g_clear_handle_id(&F(w)->idle, g_source_remove);
    if (F(w)->group)
        gtk_window_group_remove_window(F(w)->group, w);
    kg_window_free(KW(w));
    KW(w) = NULL;
}

void gtk_window__class_init(GtkWindowClass *c) {
    GtkWidgetClass *w = GTK_WIDGET_CLASS(c);
    w->measure = window_measure;
    w->size_allocate = window_allocate;
    w->show = window_show;
    w->hide = window_hide;
    w->realize = window_realize;
    w->focus = window_focus;
    w->move_focus = real_move_focus;
    c->activate_default = activate_default;
    c->activate_focus = activate_focus;
    c->close_request = window_close_request;
    gtk_widget_class_set_css_name(w, "window");
    gtk_widget_class_set_accessible_role(w, GTK_ACCESSIBLE_ROLE_WINDOW);
    gtk_widget_class_install_action(w, "default.activate", NULL, default_action);
    gtk_widget_class_install_action(w, "window.minimize", NULL, minimize_action);
    gtk_widget_class_install_action(w, "window.toggle-maximized", NULL, maximize_action);
    gtk_widget_class_install_action(w, "window.close", NULL, close_action);
    static const struct {
        guint key;
        GdkModifierType mods;
        GtkDirectionType d;
    } moves[] = {
        {GDK_KEY_Tab, 0, GTK_DIR_TAB_FORWARD},
        {GDK_KEY_Tab, GDK_CONTROL_MASK, GTK_DIR_TAB_FORWARD},
        {GDK_KEY_Tab, GDK_SHIFT_MASK, GTK_DIR_TAB_BACKWARD},
        {GDK_KEY_Tab, GDK_SHIFT_MASK | GDK_CONTROL_MASK, GTK_DIR_TAB_BACKWARD},
        {GDK_KEY_Up, 0, GTK_DIR_UP},
        {GDK_KEY_Down, 0, GTK_DIR_DOWN},
        {GDK_KEY_Left, 0, GTK_DIR_LEFT},
        {GDK_KEY_Right, 0, GTK_DIR_RIGHT},
        {GDK_KEY_KP_Up, 0, GTK_DIR_UP},
        {GDK_KEY_KP_Down, 0, GTK_DIR_DOWN},
        {GDK_KEY_KP_Left, 0, GTK_DIR_LEFT},
        {GDK_KEY_KP_Right, 0, GTK_DIR_RIGHT},
    };
    for (guint i = 0; i < G_N_ELEMENTS(moves); i++)
        gtk_widget_class_add_binding_signal(w, moves[i].key, moves[i].mods, "move-focus", "(i)", moves[i].d);
    gtk_widget_class_add_binding_signal(w, GDK_KEY_space, 0, "activate-focus", NULL);
    gtk_widget_class_add_binding_signal(w, GDK_KEY_KP_Space, 0, "activate-focus", NULL);
    gtk_widget_class_add_binding_signal(w, GDK_KEY_Return, 0, "activate-default", NULL);
    gtk_widget_class_add_binding_signal(w, GDK_KEY_KP_Enter, 0, "activate-default", NULL);
    gtk_widget_class_add_binding_signal(w, GDK_KEY_ISO_Enter, 0, "activate-default", NULL);
}

/* ---- GtkPopover ---- */

#define P(p) GTK_POPOVER_P(p)

static void popover_measure(GtkWidget *w, GtkOrientation o, int size, int *min, int *nat, int *mb, int *nb) {
    gtk_widget_measure(P(w)->contents, o, size, min, nat, NULL, NULL);
}
static void popover_allocate(GtkWidget *w, int width, int height, int baseline) {
    gtk_widget_allocate(P(w)->contents, width, height, -1, NULL);
}

static void popover_size(GtkWidget *me, int *width, int *height) {
    int min;
    gtk_widget_measure(me, GTK_ORIENTATION_HORIZONTAL, -1, &min, width, NULL, NULL);
    gtk_widget_measure(me, GTK_ORIENTATION_VERTICAL, *width, &min, height, NULL, NULL);
    *width = MAX(*width, 1);
    *height = MAX(*height, 1);
}

static void popover_layout(GtkWidget *me) {
    KgWindow *k = KW(me);
    int w, h;
    popover_size(me, &w, &h);
    if ((w != P(me)->popup_w || h != P(me)->popup_h) && !P(me)->opening) {
        /* Its picture will be another size, so it has to be placed again. */
        gtk_popover_present(GTK_POPOVER(me));
        return;
    }
    if (W(me)->given_w != k->width || W(me)->given_h != k->height)
        gtk_widget_allocate(me, k->width, k->height, -1, NULL);
    else
        kg_sync(me);
}

static void popover_event(GtkWidget *me, const KnEvent *e) {
    KgWindow *k = KW(me);
    if (e->kind == KN_CLOSED) {
        gtk_popover_popdown(GTK_POPOVER(me));
    } else if (e->kind == KN_PLACED) {
        k->width = e->width;
        k->height = e->height;
        k->configured = TRUE;
        GdkSurface *s = gtk_native_get_surface(GTK_NATIVE(me));
        gdk_surface__put_width(s, k->width);
        gdk_surface__put_height(s, k->height);
        g_object_set_data(G_OBJECT(s), "kg-x", GINT_TO_POINTER((int) e->x));
        g_object_set_data(G_OBJECT(s), "kg-y", GINT_TO_POINTER((int) e->y));
        kg_window_wants(k);
    }
}
int gdk_popup_get_position_x(GdkPopup *p) {
    return GPOINTER_TO_INT(g_object_get_data(G_OBJECT(p), "kg-x"));
}
int gdk_popup_get_position_y(GdkPopup *p) {
    return GPOINTER_TO_INT(g_object_get_data(G_OBJECT(p), "kg-y"));
}

static KnPlace popover_place(GtkPopover *p, int width) {
    GtkWidget *parent = W(p)->parent;
    KgWindow *in = kg_window_of(parent);
    graphene_rect_t r = {{0}};
    if (P(p)->pointing_to) {
        GdkRectangle *a = P(p)->pointing_to;
        double x, y;
        gtk_widget_translate_coordinates(parent, in->widget, a->x, a->y, &x, &y);
        r = GRAPHENE_RECT_INIT(x, y, a->width, a->height);
    } else {
        if (!gtk_widget_compute_bounds(parent, in->widget, &r))
            r = GRAPHENE_RECT_INIT(0, 0, 1, 1);
    }
    /* From the corner of the window instead of its content. */
    const KnStyle *s = kg_css(in->widget);
    r.origin.x += kg_side(s, 3);
    r.origin.y += kg_side(s, 0);
    KnPlace at = {sizeof at, floorf(r.origin.x), floorf(r.origin.y), MAX(1, ceilf(r.size.width)), MAX(1, ceilf(r.size.height)),
                  0, 0, P(p)->dx, P(p)->dy, 1, 1, P(p)->autohide};
    switch (P(p)->position) {
    case GTK_POS_TOP:
        at.anchor = at.gravity = KN_TOP;
        break;
    case GTK_POS_LEFT:
        at.anchor = at.gravity = KN_LEFT;
        break;
    case GTK_POS_RIGHT:
        at.anchor = at.gravity = KN_RIGHT;
        break;
    default:
        at.anchor = at.gravity = KN_BOTTOM;
    }
    gboolean down = P(p)->position == GTK_POS_TOP || P(p)->position == GTK_POS_BOTTOM;
    GtkAlign h = gtk_widget_get_halign(GTK_WIDGET(p)), v = gtk_widget_get_valign(GTK_WIDGET(p));
    if (down && h == GTK_ALIGN_START)
        at.anchor |= KN_LEFT, at.gravity |= KN_RIGHT;
    else if (down && h == GTK_ALIGN_END)
        at.anchor |= KN_RIGHT, at.gravity |= KN_LEFT;
    else if (!down && v == GTK_ALIGN_START)
        at.anchor |= KN_TOP, at.gravity |= KN_BOTTOM;
    else if (!down && v == GTK_ALIGN_END)
        at.anchor |= KN_BOTTOM, at.gravity |= KN_TOP;
    /* Some room, where the arrow would be. */
    int gap = P(p)->has_arrow ? 4 : 0;
    at.dy += P(p)->position == GTK_POS_BOTTOM ? gap : P(p)->position == GTK_POS_TOP ? -gap : 0;
    at.dx += P(p)->position == GTK_POS_RIGHT ? gap : P(p)->position == GTK_POS_LEFT ? -gap : 0;
    return at;
}

void gtk_popover_present(GtkPopover *p) {
    GtkWidget *me = GTK_WIDGET(p);
    KgWindow *k = KW(p), *in = W(p)->parent ? kg_window_of(W(p)->parent) : NULL;
    if (!W(p)->visible || !in || !in->number || !in->configured || P(p)->opening)
        return;
    P(p)->opening = TRUE;
    if (k->restyle) {
        k->restyle = FALSE;
        kg_restyle(me);
    }
    int w, h;
    popover_size(me, &w, &h);
    KnPlace at = popover_place(p, w);
    if (!k->number || w != P(p)->popup_w || h != P(p)->popup_h || memcmp(&at, &P(p)->place, sizeof at)) {
        P(p)->popup_w = w;
        P(p)->popup_h = h;
        P(p)->place = at;
        if (k->number && kn_popup_move(k->number, &at, w, h)) {
            P(p)->opening = FALSE;
            return;
        }
        if (k->number)
            kg_window_hidden(k);
        int number = kn_popup(in->number, &at, w, h);
        if (number)
            kg_window_shown(k, number);
        else
            g_idle_add_once((GSourceOnceFunc) gtk_popover_popdown, p);
    }
    P(p)->opening = FALSE;
}

static void popover_show(GtkWidget *me) {
    GtkPopover *p = GTK_POPOVER(me);
    gtk_widget_set_visible(me, TRUE);
    if (!W(me)->parent || W(me)->mapped || !W(W(me)->parent)->mapped)
        return;
    gtk_widget_realize(me);
    gtk_popover_present(p);
    gtk_widget_map(me);
    if (P(p)->autohide && W(me)->root) {
        P(p)->old_focus = gtk_root_get_focus(W(me)->root);
        if (P(p)->old_focus)
            g_object_add_weak_pointer(G_OBJECT(P(p)->old_focus), (gpointer *) &P(p)->old_focus);
        gtk_widget_child_focus(me, GTK_DIR_TAB_FORWARD);
    }
}

static void popover_hide(GtkWidget *me) {
    GtkPopover *p = GTK_POPOVER(me);
    gboolean was = W(me)->mapped;
    gtk_widget_set_visible(me, FALSE);
    if (!was)
        return;
    GtkWidget *old = P(p)->old_focus;
    if (old)
        g_object_remove_weak_pointer(G_OBJECT(old), (gpointer *) &P(p)->old_focus);
    P(p)->old_focus = NULL;
    if (W(me)->root) {
        GtkWidget *f = gtk_root_get_focus(W(me)->root);
        if (f && (f == me || gtk_widget_is_ancestor(f, me)))
            gtk_root_set_focus(W(me)->root, old && W(old)->mapped ? old : NULL);
    }
    gtk_widget_unmap(me);
    kg_window_hidden(KW(me));
    g_signal_emit_by_name(me, "closed");
}

void gtk_popover_popup(GtkPopover *p) {
    gtk_widget_set_visible(GTK_WIDGET(p), TRUE);
}
void gtk_popover_popdown(GtkPopover *p) {
    if (!W(p)->visible)
        return;
    g_object_ref(p);
    GtkWidget *up = W(p)->parent ? gtk_widget_get_ancestor(W(p)->parent, GTK_TYPE_POPOVER) : NULL;
    gtk_widget_set_visible(GTK_WIDGET(p), FALSE);
    if (P(p)->cascade_popdown && up)
        gtk_popover_popdown(GTK_POPOVER(up));
    g_object_unref(p);
}

void gtk_popover_set_child(GtkPopover *p, GtkWidget *w) {
    GtkWidget *old = P(p)->child;
    if (old == w)
        return;
    if (w)
        g_object_ref(w);
    if (old && W(old)->parent == P(p)->contents)
        gtk_widget_unparent(old);
    if (w)
        gtk_widget_set_parent(w, P(p)->contents);
    gtk_popover__put_child(p, w);
    if (w)
        g_object_unref(w);
}
void gtk_popover_set_offset(GtkPopover *p, int x, int y) {
    P(p)->dx = x;
    P(p)->dy = y;
}
void gtk_popover_get_offset(GtkPopover *p, int *x, int *y) {
    if (x)
        *x = P(p)->dx;
    if (y)
        *y = P(p)->dy;
}
void gtk_popover_set_default_widget(GtkPopover *p, GtkWidget *w) {
    if (P(p)->default_widget)
        gtk_widget_remove_css_class(P(p)->default_widget, "default");
    if (w)
        gtk_widget_add_css_class(w, "default");
    gtk_popover__put_default_widget(p, w);
}
gboolean gtk_popover_get_pointing_to(GtkPopover *p, GdkRectangle *r) {
    if (P(p)->pointing_to)
        *r = *P(p)->pointing_to;
    return P(p)->pointing_to != NULL;
}
void gtk_popover__changed(GtkPopover *p, int prop) {
    if (prop == P_GTK_POPOVER_POINTING_TO || prop == P_GTK_POPOVER_POSITION) {
        if (W(p)->mapped)
            gtk_popover_present(p);
    }
}
static void popover_default(GtkPopover *p) {
    if (P(p)->default_widget && gtk_widget_is_sensitive(P(p)->default_widget))
        gtk_widget_activate(P(p)->default_widget);
    else
        gtk_widget_activate_default(W(p)->parent);
}
static void popover_default_action(GtkWidget *w, const char *name, GVariant *args) {
    g_signal_emit_by_name(w, "activate-default");
}
static gboolean popover_escape(GtkWidget *w, GVariant *args, gpointer data) {
    if (!P(w)->autohide)
        return FALSE;
    gtk_popover_popdown(GTK_POPOVER(w));
    return TRUE;
}
static gboolean popover_focus(GtkWidget *w, GtkDirectionType d) {
    if (GTK_WIDGET_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->focus(w, d))
        return TRUE;
    if (!P(w)->autohide || (d != GTK_DIR_TAB_FORWARD && d != GTK_DIR_TAB_BACKWARD))
        return FALSE;
    /* Around and around. */
    for (GtkWidget *p = gtk_root_get_focus(W(w)->root); p && p != w; p = W(p)->parent)
        W(p)->focus_child = NULL;
    W(w)->focus_child = NULL;
    return kg_focus_children(w, d);
}

void gtk_popover__init(GtkPopover *p) {
    W(p)->visible = FALSE;
    KgWindow *k = KW(p) = kg_window_new(GTK_WIDGET(p), TRUE);
    k->layout = popover_layout;
    k->event = popover_event;
    P(p)->position = GTK_POS_BOTTOM;
    P(p)->autohide = P(p)->has_arrow = TRUE;
    P(p)->contents = kg_plain("contents");
    gtk_widget_set_layout_manager(P(p)->contents, gtk_bin_layout_new());
    gtk_widget_set_parent(P(p)->contents, GTK_WIDGET(p));
    gtk_widget_set_overflow(P(p)->contents, GTK_OVERFLOW_HIDDEN);
    gtk_widget_add_css_class(GTK_WIDGET(p), "background");
}
void gtk_popover__finalize(GtkPopover *p) {
    kg_window_free(KW(p));
    KW(p) = NULL;
}
void gtk_popover__class_init(GtkPopoverClass *c) {
    GtkWidgetClass *w = GTK_WIDGET_CLASS(c);
    w->measure = popover_measure;
    w->size_allocate = popover_allocate;
    w->show = popover_show;
    w->hide = popover_hide;
    w->focus = popover_focus;
    c->activate_default = popover_default;
    gtk_widget_class_set_css_name(w, "popover");
    gtk_widget_class_install_action(w, "default.activate", NULL, popover_default_action);
    gtk_widget_class_add_binding(w, GDK_KEY_Escape, 0, popover_escape, NULL);
    gtk_widget_class_add_binding_signal(w, GDK_KEY_Return, 0, "activate-default", NULL);
    gtk_widget_class_add_binding_signal(w, GDK_KEY_KP_Enter, 0, "activate-default", NULL);
}

/* ---- A widget without anything of its own ---- */

GtkWidget *kg_plain(const char *css_name) {
    GtkWidget *w = g_object_new(kg_subtype(GTK_TYPE_WIDGET, "KgPlain", NULL), "css-name", css_name, NULL);
    return w;
}

/* ---- GtkApplication ---- */

#define A(a) GTK_APPLICATION_P(a)

static void startup(GApplication *g) {
    GtkApplication *a = GTK_APPLICATION(g);
    G_APPLICATION_CLASS(g_type_class_peek_static(G_TYPE_APPLICATION))->startup(g);
    gtk_init();
    const char *base = g_application_get_resource_base_path(g);
    if (!base)
        return;
    char *under = g_strdup(base), *icons;
    if (g_str_has_suffix(under, "/"))
        under[strlen(under) - 1] = 0;
    icons = g_strconcat(under, "/icons/", NULL);
    gtk_icon_theme_add_resource_path(gtk_icon_theme_get_for_display(kg_display()), icons);
    g_free(icons);
    static const char *const menus[] = {"/gtk/menus.ui", "/gtk/menus-common.ui"};
    for (guint i = 0; i < G_N_ELEMENTS(menus); i++) {
        char *path = g_strconcat(under, menus[i], NULL);
        if (g_resources_get_info(path, 0, NULL, NULL, NULL)) {
            if (!A(a)->menu_builder)
                A(a)->menu_builder = gtk_builder_new();
            gtk_builder_add_from_resource(A(a)->menu_builder, path, NULL);
        }
        g_free(path);
    }
    g_free(under);
    GObject *bar = A(a)->menu_builder ? gtk_builder_get_object(A(a)->menu_builder, "menubar") : NULL;
    if (G_IS_MENU_MODEL(bar))
        gtk_application_set_menubar(a, G_MENU_MODEL(bar));
}

static void shutdown_app(GApplication *g) {
    while (A(g)->windows)
        gtk_window_destroy(A(g)->windows->data);
    G_APPLICATION_CLASS(g_type_class_peek_static(G_TYPE_APPLICATION))->shutdown(g);
}

static void real_window_added(GtkApplication *a, GtkWindow *w) {
    GtkApplicationFields *f = A(a);
    f->windows = g_list_prepend(f->windows, w);
    if (GTK_IS_APPLICATION_WINDOW(w)) {
        GTK_APPLICATION_WINDOW_P(w)->number = ++f->next_id;
        char *path = g_application_get_resource_base_path(G_APPLICATION(a))
                         ? g_strconcat(g_application_get_resource_base_path(G_APPLICATION(a)), "/gtk/help-overlay.ui", NULL)
                         : NULL;
        if (path && !GTK_APPLICATION_WINDOW_P(w)->help && g_resources_get_info(path, 0, NULL, NULL, NULL)) {
            GtkBuilder *b = gtk_builder_new_from_resource(path);
            GObject *help = gtk_builder_get_object(b, "help_overlay");
            if (GTK_IS_SHORTCUTS_WINDOW(help))
                gtk_application_window_set_help_overlay(GTK_APPLICATION_WINDOW(w), GTK_SHORTCUTS_WINDOW(help));
            g_object_unref(b);
        }
        g_free(path);
    }
    g_application_hold(G_APPLICATION(a));
    gtk_window__put_application(w, a);
    if (!f->active_window)
        gtk_application__put_active_window(a, w);
    kg_actions_changed(GTK_WIDGET(w));
}
static void real_window_removed(GtkApplication *a, GtkWindow *w) {
    A(a)->windows = g_list_remove(A(a)->windows, w);
    if (A(a)->active_window == w)
        gtk_application__put_active_window(a, A(a)->windows ? A(a)->windows->data : NULL);
    gtk_window__put_application(w, NULL);
    g_application_release(G_APPLICATION(a));
}

void gtk_application_add_window(GtkApplication *a, GtkWindow *w) {
    if (!g_application_get_is_registered(G_APPLICATION(a))) {
        g_critical("New application windows must be added after the GApplication::startup signal has been emitted.");
        return;
    }
    if (!g_list_find(A(a)->windows, w))
        g_signal_emit_by_name(a, "window-added", w);
}
void gtk_application_remove_window(GtkApplication *a, GtkWindow *w) {
    if (g_list_find(A(a)->windows, w))
        g_signal_emit_by_name(a, "window-removed", w);
}
GList *gtk_application_get_windows(GtkApplication *a) {
    return A(a)->windows;
}
GtkWindow *gtk_application_get_window_by_id(GtkApplication *a, guint id) {
    for (GList *i = A(a)->windows; i; i = i->next)
        if (GTK_IS_APPLICATION_WINDOW(i->data) && GTK_APPLICATION_WINDOW_P(i->data)->number == id)
            return i->data;
    return NULL;
}
GMenu *gtk_application_get_menu_by_id(GtkApplication *a, const char *id) {
    GObject *o = A(a)->menu_builder ? gtk_builder_get_object(A(a)->menu_builder, id) : NULL;
    return G_IS_MENU(o) ? G_MENU(o) : NULL;
}
guint gtk_application_inhibit(GtkApplication *a, GtkWindow *w, GtkApplicationInhibitFlags f, const char *why) {
    return 1;
}
void gtk_application_uninhibit(GtkApplication *a, guint cookie) {}

static GHashTable *accels_of(GtkApplication *a) {
    if (!A(a)->accels)
        A(a)->accels = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, (GDestroyNotify) g_strfreev);
    return A(a)->accels;
}
/* "app.quit" and "app.quit()" may be spelled in more than one way. */
static char *spelled(const char *detailed) {
    char *name = NULL, *out;
    GVariant *target = NULL;
    if (!g_action_parse_detailed_name(detailed, &name, &target, NULL))
        return g_strdup(detailed);
    out = g_action_print_detailed_name(name, target);
    g_free(name);
    g_clear_pointer(&target, g_variant_unref);
    return out;
}
void gtk_application_set_accels_for_action(GtkApplication *a, const char *action, const char *const *accels) {
    char *name = spelled(action);
    if (accels && *accels)
        g_hash_table_replace(accels_of(a), name, g_strdupv((char **) accels));
    else {
        g_hash_table_remove(accels_of(a), name);
        g_free(name);
    }
}
char **gtk_application_get_accels_for_action(GtkApplication *a, const char *action) {
    char *name = spelled(action);
    char **have = g_hash_table_lookup(accels_of(a), name);
    g_free(name);
    return have ? g_strdupv(have) : g_new0(char *, 1);
}
char **gtk_application_get_actions_for_accel(GtkApplication *a, const char *accel) {
    GPtrArray *out = g_ptr_array_new();
    GHashTableIter i;
    gpointer action, list;
    guint key, k;
    GdkModifierType mods, m;
    gtk_accelerator_parse(accel, &key, &mods);
    g_hash_table_iter_init(&i, accels_of(a));
    while (g_hash_table_iter_next(&i, &action, &list))
        for (char **s = list; *s; s++)
            if (gtk_accelerator_parse(*s, &k, &m) && k == key && m == mods)
                g_ptr_array_add(out, g_strdup(action));
    g_ptr_array_add(out, NULL);
    return (char **) g_ptr_array_free(out, FALSE);
}
char **gtk_application_list_action_descriptions(GtkApplication *a) {
    guint n;
    char **keys = (char **) g_hash_table_get_keys_as_array(accels_of(a), &n), **out = g_new0(char *, n + 1);
    for (guint i = 0; i < n; i++)
        out[i] = g_strdup(keys[i]);
    g_free(keys);
    return out;
}
void gtk_application__finalize(GtkApplication *a) {
    g_clear_pointer(&A(a)->accels, g_hash_table_unref);
    g_clear_object(&A(a)->menu_builder);
    g_list_free(A(a)->windows);
}
void gtk_application__class_init(GtkApplicationClass *c) {
    GApplicationClass *g = G_APPLICATION_CLASS(c);
    g->startup = startup;
    g->shutdown = shutdown_app;
    c->window_added = real_window_added;
    c->window_removed = real_window_removed;
}

/* ---- GtkApplicationWindow: its own actions, with "win." ---- */

#define AW(w) GTK_APPLICATION_WINDOW_P(w)

static void relay_added(GActionGroup *g, const char *name, gpointer w) {
    g_action_group_action_added(w, name);
}
static void relay_removed(GActionGroup *g, const char *name, gpointer w) {
    g_action_group_action_removed(w, name);
}
static void relay_enabled(GActionGroup *g, const char *name, gboolean on, gpointer w) {
    g_action_group_action_enabled_changed(w, name, on);
}
static void relay_state(GActionGroup *g, const char *name, GVariant *v, gpointer w) {
    g_action_group_action_state_changed(w, name, v);
}
static GActionGroup *actions_of(gpointer w) {
    if (!AW(w)->actions) {
        GSimpleActionGroup *g = AW(w)->actions = g_simple_action_group_new();
        g_signal_connect(g, "action-added", G_CALLBACK(relay_added), w);
        g_signal_connect(g, "action-removed", G_CALLBACK(relay_removed), w);
        g_signal_connect(g, "action-enabled-changed", G_CALLBACK(relay_enabled), w);
        g_signal_connect(g, "action-state-changed", G_CALLBACK(relay_state), w);
    }
    return G_ACTION_GROUP(AW(w)->actions);
}
static char **group_list(GActionGroup *w) {
    return g_action_group_list_actions(actions_of(w));
}
static gboolean group_query(GActionGroup *w, const char *name, gboolean *on, const GVariantType **type,
                            const GVariantType **state_type, GVariant **hint, GVariant **state) {
    return g_action_group_query_action(actions_of(w), name, on, type, state_type, hint, state);
}
static void group_activate(GActionGroup *w, const char *name, GVariant *v) {
    g_action_group_activate_action(actions_of(w), name, v);
}
static void group_change(GActionGroup *w, const char *name, GVariant *v) {
    g_action_group_change_action_state(actions_of(w), name, v);
}
void gtk_application_window__g_action_group(GActionGroupInterface *i) {
    i->list_actions = group_list;
    i->query_action = group_query;
    i->activate_action = group_activate;
    i->change_action_state = group_change;
}
static GAction *map_lookup(GActionMap *w, const char *name) {
    return g_action_map_lookup_action(G_ACTION_MAP(actions_of(w)), name);
}
static void map_add(GActionMap *w, GAction *a) {
    gboolean first = !AW(w)->actions;
    g_action_map_add_action(G_ACTION_MAP(actions_of(w)), a);
    if (first || W(w)->root)
        kg_actions_changed(GTK_WIDGET(w));
}
static void map_remove(GActionMap *w, const char *name) {
    g_action_map_remove_action(G_ACTION_MAP(actions_of(w)), name);
}
void gtk_application_window__g_action_map(GActionMapInterface *i) {
    i->lookup_action = map_lookup;
    i->add_action = map_add;
    i->remove_action = map_remove;
}
void gtk_application_window__finalize(GtkApplicationWindow *w) {
    if (AW(w)->actions) {
        g_signal_handlers_disconnect_by_data(AW(w)->actions, w);
        g_object_unref(AW(w)->actions);
    }
    if (AW(w)->help)
        gtk_window_destroy(GTK_WINDOW(AW(w)->help));
    g_clear_object(&AW(w)->help);
}
guint gtk_application_window_get_id(GtkApplicationWindow *w) {
    return AW(w)->number;
}
GtkShortcutsWindow *gtk_application_window_get_help_overlay(GtkApplicationWindow *w) {
    return AW(w)->help;
}
static void show_help(GSimpleAction *a, GVariant *v, gpointer w) {
    if (AW(w)->help)
        gtk_window_present(GTK_WINDOW(AW(w)->help));
}
void gtk_application_window_set_help_overlay(GtkApplicationWindow *w, GtkShortcutsWindow *help) {
    if (help)
        g_object_ref(help);
    if (AW(w)->help)
        g_object_unref(AW(w)->help);
    AW(w)->help = help;
    if (!help)
        return;
    gtk_window_set_modal(GTK_WINDOW(help), TRUE);
    gtk_window_set_hide_on_close(GTK_WINDOW(help), TRUE);
    gtk_window_set_transient_for(GTK_WINDOW(help), GTK_WINDOW(w));
    if (!map_lookup(G_ACTION_MAP(w), "show-help-overlay")) {
        GSimpleAction *a = g_simple_action_new("show-help-overlay", NULL);
        g_signal_connect(a, "activate", G_CALLBACK(show_help), w);
        map_add(G_ACTION_MAP(w), G_ACTION(a));
        g_object_unref(a);
    }
}
