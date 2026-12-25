/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* One step after another, with buttons to go on and back. */
#include "internal.h"
#include <string.h>

G_GNUC_BEGIN_IGNORE_DEPRECATIONS
#define A(a) GTK_ASSISTANT_P(a)
#define P(p) GTK_ASSISTANT_PAGE_P(p)
#define DOWN GTK_ORIENTATION_VERTICAL
#define ACROSS GTK_ORIENTATION_HORIZONTAL
enum { CANCEL, BACK, NEXT, APPLY, CLOSE, LAST };

static int count(GtkAssistant *a) {
    return A(a)->list ? (int) g_list_model_get_n_items(G_LIST_MODEL(A(a)->list)) : 0;
}
/* Pages belong to the list, so this one needs no unref. */
static GtkAssistantPage *nth(GtkAssistant *a, int n) {
    GtkAssistantPage *p = n >= 0 ? g_list_model_get_item(G_LIST_MODEL(A(a)->list), n) : NULL;
    if (p)
        g_object_unref(p);
    return p;
}
static int index_of(GtkAssistant *a, GtkAssistantPage *p) {
    guint at;
    return p && A(a)->list && g_list_store_find(A(a)->list, p, &at) ? (int) at : -1;
}
static GtkAssistantPage *page_of(GtkAssistant *a, GtkWidget *w) {
    for (int i = 0; i < count(a); i++)
        if (P(nth(a, i))->child == w)
            return nth(a, i);
    return NULL;
}
/* Which page comes after one, or -1 */
static int after(GtkAssistant *a, int n) {
    if (A(a)->next)
        return A(a)->next(n, A(a)->data);
    for (n++; n < count(a); n++)
        if (gtk_widget_get_visible(P(nth(a, n))->child))
            return n;
    return -1;
}
/* The end of all pages that can be skipped, as nothing has to be done there, or -1 */
static int far(GtkAssistant *a) {
    int n = index_of(a, A(a)->now), steps = 0;
    while (n >= 0 && n < count(a) && P(nth(a, n))->page_type == GTK_ASSISTANT_PAGE_CONTENT && P(nth(a, n))->complete &&
           steps <= count(a))
        n = after(a, n), steps++;
    if (steps < 2 || n < 0 || n >= count(a))
        return -1;
    GtkAssistantPageType t = P(nth(a, n))->page_type;
    return t == GTK_ASSISTANT_PAGE_CONFIRM || t == GTK_ASSISTANT_PAGE_SUMMARY ? n : -1;
}

static void show_buttons(GtkAssistant *a) {
    GtkAssistantFields *f = A(a);
    if (!f->now)
        return;
    gboolean on[6] = {FALSE}, use[6], complete = P(f->now)->complete;
    for (int i = 0; i < 6; i++)
        use[i] = complete;
    use[CANCEL] = use[BACK] = TRUE;
    int focus = -1;
    switch (P(f->now)->page_type) {
    case GTK_ASSISTANT_PAGE_INTRO:
        on[CANCEL] = on[NEXT] = TRUE;
        focus = NEXT;
        break;
    case GTK_ASSISTANT_PAGE_CONTENT:
        on[CANCEL] = on[BACK] = on[NEXT] = TRUE;
        on[LAST] = far(a) >= 0;
        focus = NEXT;
        break;
    case GTK_ASSISTANT_PAGE_CONFIRM:
        on[CANCEL] = on[BACK] = on[APPLY] = TRUE;
        focus = APPLY;
        break;
    case GTK_ASSISTANT_PAGE_SUMMARY:
        on[CLOSE] = TRUE;
        focus = CLOSE;
        break;
    case GTK_ASSISTANT_PAGE_PROGRESS:
        on[CANCEL] = on[BACK] = on[NEXT] = TRUE;
        use[CANCEL] = use[BACK] = !complete;
        focus = NEXT;
        break;
    default:
        break;
    }
    if (f->done)
        on[CANCEL] = on[BACK] = FALSE;
    on[BACK] = on[BACK] && f->seen;
    for (int i = 0; i < 6; i++) {
        gtk_widget_set_visible(f->buttons[i], on[i]);
        gtk_widget_set_sensitive(f->buttons[i], use[i]);
    }
    f->first = focus >= 0 ? f->buttons[focus] : NULL;
    if (W(a)->mapped)
        gtk_window_set_default_widget(GTK_WINDOW(a), f->first);
}
static void show_titles(GtkAssistant *a) {
    for (int i = 0; i < count(a); i++) {
        GtkAssistantPage *p = nth(a, i);
        gtk_label_set_text(GTK_LABEL(P(p)->label), P(p)->title ? P(p)->title : "");
        gtk_widget_set_visible(P(p)->label, P(p)->title && *P(p)->title && gtk_widget_get_visible(P(p)->child));
        kg_class_if(P(p)->label, "highlight", p == A(a)->now);
    }
    if (A(a)->now)
        gtk_window_set_title(GTK_WINDOW(a), P(A(a)->now)->title);
}
/* What is on the page, or else the button to go on with */
static void focus_first(GtkAssistant *a) {
    GtkWidget *b = A(a)->first;
    if (!gtk_widget_child_focus(P(A(a)->now)->child, GTK_DIR_TAB_FORWARD) && b && gtk_widget_get_sensitive(b))
        gtk_widget_grab_focus(b);
    gtk_window_set_default_widget(GTK_WINDOW(a), b);
}
static void go(GtkAssistant *a, GtkAssistantPage *p, gboolean remember) {
    GtkAssistantFields *f = A(a);
    if (p == f->now || !p)
        return;
    if (f->now && remember && P(f->now)->page_type != GTK_ASSISTANT_PAGE_PROGRESS)
        f->seen = g_slist_prepend(f->seen, f->now);
    f->now = p;
    show_titles(a);
    /* This may change what the page is like. */
    if (W(a)->mapped)
        g_signal_emit_by_name(a, "prepare", P(p)->child);
    if (f->now != p)
        return;
    gtk_stack_set_visible_child(GTK_STACK(f->stack), P(p)->child);
    show_buttons(a);
    if (W(a)->mapped)
        focus_first(a);
}

static void press(GtkWidget *button, GtkAssistant *a) {
    int what = 0;
    while (A(a)->buttons[what] != button)
        what++;
    GtkAssistantPage *now = A(a)->now;
    switch (what) {
    case CANCEL:
        g_signal_emit_by_name(a, "cancel");
        break;
    case BACK:
        gtk_assistant_previous_page(a);
        break;
    case NEXT:
        gtk_assistant_next_page(a);
        break;
    case LAST:
        gtk_assistant_set_current_page(a, far(a));
        break;
    case CLOSE:
        g_signal_emit_by_name(a, "close");
        break;
    case APPLY:
        g_object_ref(a);
        g_signal_emit_by_name(a, "apply");
        if (A(a)->now == now && now) {
            int n = after(a, index_of(a, now));
            if (n >= 0 && n < count(a))
                gtk_assistant_set_current_page(a, n);
            else
                g_signal_emit_by_name(a, "close");
        }
        g_object_unref(a);
    }
}

/* ---- The window ---- */

void gtk_assistant__init(GtkAssistant *a) {
    static const char *const names[] = {"_Cancel", "_Back", "_Next", "_Apply", "_Close", "_Finish"};
    static const int order[] = {CANCEL, LAST, BACK, NEXT, APPLY, CLOSE};
    GtkAssistantFields *f = A(a);
    GtkWidget *all = gtk_box_new(ACROSS, 0), *main = gtk_box_new(DOWN, 0);
    f->list = g_list_store_new(GTK_TYPE_ASSISTANT_PAGE);
    f->side = gtk_box_new(DOWN, 0);
    f->stack = gtk_stack_new();
    f->area = gtk_box_new(ACROSS, 6);
    gtk_widget_add_css_class(f->side, "sidebar");
    gtk_widget_set_hexpand(f->stack, TRUE);
    gtk_widget_set_vexpand(f->stack, TRUE);
    gtk_widget_set_halign(f->area, GTK_ALIGN_END);
    gtk_widget_set_margin_start(f->area, 6);
    gtk_widget_set_margin_end(f->area, 6);
    gtk_widget_set_margin_top(f->area, 6);
    gtk_widget_set_margin_bottom(f->area, 6);
    for (int i = 0; i < 6; i++) {
        GtkWidget *b = f->buttons[order[i]] = gtk_button_new_with_mnemonic(_(names[order[i]]));
        gtk_widget_set_visible(b, FALSE);
        g_signal_connect(b, "clicked", G_CALLBACK(press), a);
        gtk_box_append(GTK_BOX(f->area), b);
    }
    GtkSizeGroup *same = gtk_size_group_new(GTK_SIZE_GROUP_HORIZONTAL);
    for (int i = 0; i < 6; i++)
        gtk_size_group_add_widget(same, f->buttons[i]);
    g_object_unref(same);
    gtk_box_append(GTK_BOX(main), f->stack);
    gtk_box_append(GTK_BOX(main), f->area);
    gtk_box_append(GTK_BOX(all), f->side);
    gtk_box_append(GTK_BOX(all), main);
    gtk_window_set_child(GTK_WINDOW(a), all);
    gtk_widget_add_css_class(GTK_WIDGET(a), "assistant");
}
/* The buttons can be above everything. */
static void assistant_constructed(GObject *o) {
    GtkAssistant *a = GTK_ASSISTANT(o);
    GtkAssistantFields *f = A(a);
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WINDOW))->constructed(o);
    if (f->use_header_bar < 0) {
        gboolean use = FALSE;
        if (gtk_settings_get_default())
            g_object_get(gtk_settings_get_default(), "gtk-dialogs-use-header", &use, NULL);
        f->use_header_bar = use;
    }
    if (!f->use_header_bar)
        return;
    f->bar = gtk_header_bar_new();
    gtk_header_bar_set_show_title_buttons(GTK_HEADER_BAR(f->bar), FALSE);
    gtk_window_set_titlebar(GTK_WINDOW(a), f->bar);
    for (int i = 0; i < 6; i++) {
        GtkWidget *b = g_object_ref(f->buttons[i]);
        gtk_box_remove(GTK_BOX(f->area), b);
        if (i == CANCEL || i == BACK)
            gtk_header_bar_pack_start(GTK_HEADER_BAR(f->bar), b);
        else
            gtk_header_bar_pack_end(GTK_HEADER_BAR(f->bar), b);
        g_object_unref(b);
    }
    gtk_widget_set_visible(f->area, FALSE);
}
static void assistant_map(GtkWidget *w) {
    GtkAssistant *a = GTK_ASSISTANT(w);
    if (!A(a)->now)
        go(a, nth(a, after(a, -1)), FALSE);
    if (A(a)->now)
        g_signal_emit_by_name(a, "prepare", P(A(a)->now)->child);
    show_titles(a);
    show_buttons(a);
    GTK_WIDGET_CLASS(g_type_class_peek(GTK_TYPE_WINDOW))->map(w);
    if (A(a)->now)
        focus_first(a);
}
static gboolean assistant_close(GtkWindow *w) {
    GtkAssistant *a = GTK_ASSISTANT(w);
    gboolean end = A(a)->now && P(A(a)->now)->page_type == GTK_ASSISTANT_PAGE_SUMMARY;
    g_signal_emit_by_name(a, end || A(a)->done ? "close" : "cancel");
    return TRUE;
}
static void assistant_escape(GtkAssistant *a) {
    /* There is no way back from what is done. */
    if (!A(a)->done)
        g_signal_emit_by_name(a, "cancel");
}
static void assistant_dispose(GObject *o) {
    GtkAssistant *a = GTK_ASSISTANT(o);
    while (count(a))
        gtk_assistant_remove_page(a, 0);
    g_clear_object(&A(a)->list);
    if (A(a)->gone)
        A(a)->gone(A(a)->data);
    A(a)->gone = NULL, A(a)->next = NULL;
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WINDOW))->dispose(o);
}
void gtk_assistant__class_init(GtkWindowClass *c) {
    GTK_WIDGET_CLASS(c)->map = assistant_map;
    G_OBJECT_CLASS(c)->constructed = assistant_constructed;
    G_OBJECT_CLASS(c)->dispose = assistant_dispose;
    GTK_WINDOW_CLASS(c)->close_request = assistant_close;
    g_signal_override_class_closure(g_signal_lookup("escape", G_TYPE_FROM_CLASS(c)), G_TYPE_FROM_CLASS(c),
                                    g_cclosure_new(G_CALLBACK(assistant_escape), NULL, NULL));
    gtk_widget_class_add_binding_signal(GTK_WIDGET_CLASS(c), GDK_KEY_Escape, 0, "escape", NULL);
}
GtkWidget *gtk_assistant_new(void) {
    return g_object_new(GTK_TYPE_ASSISTANT, NULL);
}
GListModel *gtk_assistant_get_pages(GtkAssistant *a) {
    return g_object_ref(G_LIST_MODEL(A(a)->list));
}

/* ---- Pages ---- */

void gtk_assistant_page__changed(GtkAssistantPage *p, int prop) {
    if (P(p)->in) {
        show_titles(P(p)->in);
        show_buttons(P(p)->in);
    }
}
static void page_seen(GObject *w, GParamSpec *s, GtkAssistant *a) {
    show_titles(a);
    show_buttons(a);
}
void kg_assistant_add_page(GtkAssistant *a, GtkAssistantPage *p, int at) {
    GtkAssistantFields *f = A(a);
    int n = count(a);
    if (at < 0 || at > n)
        at = n;
    P(p)->in = a;
    P(p)->label = gtk_label_new(P(p)->title);
    gtk_label_set_xalign(GTK_LABEL(P(p)->label), 0);
    g_list_store_insert(f->list, at, p);
    gtk_box_insert_child_after(GTK_BOX(f->side), P(p)->label, at ? P(nth(a, at - 1))->label : NULL);
    gtk_stack_add_child(GTK_STACK(f->stack), P(p)->child);
    g_signal_connect(P(p)->child, "notify::visible", G_CALLBACK(page_seen), a);
    show_titles(a);
    if (W(a)->mapped && !f->now)
        go(a, nth(a, after(a, -1)), FALSE);
    show_buttons(a);
}
int gtk_assistant_insert_page(GtkAssistant *a, GtkWidget *w, int at) {
    int n = count(a);
    GtkAssistantPage *p = g_object_new(GTK_TYPE_ASSISTANT_PAGE, "child", w, NULL);
    kg_assistant_add_page(a, p, at);
    g_object_unref(p);
    return at < 0 || at > n ? n : at;
}
int gtk_assistant_append_page(GtkAssistant *a, GtkWidget *w) {
    return gtk_assistant_insert_page(a, w, -1);
}
int gtk_assistant_prepend_page(GtkAssistant *a, GtkWidget *w) {
    return gtk_assistant_insert_page(a, w, 0);
}
void gtk_assistant_remove_page(GtkAssistant *a, int n) {
    GtkAssistantFields *f = A(a);
    GtkAssistantPage *p = nth(a, n < 0 ? count(a) - 1 : n);
    if (!p)
        return;
    n = index_of(a, p);
    g_object_ref(p);
    if (p == f->now) {
        /* The next one, or else the last */
        int other = after(a, n);
        f->now = NULL;
        go(a, other >= 0 && other != n ? nth(a, other) : n > 0 ? nth(a, n - 1) : NULL, FALSE);
    }
    f->seen = g_slist_remove_all(f->seen, p);
    g_signal_handlers_disconnect_by_data(P(p)->child, a);
    gtk_box_remove(GTK_BOX(f->side), P(p)->label);
    P(p)->label = NULL, P(p)->in = NULL;
    gtk_stack_remove(GTK_STACK(f->stack), P(p)->child);
    g_list_store_remove(f->list, n);
    g_object_unref(p);
}
int gtk_assistant_get_n_pages(GtkAssistant *a) {
    return count(a);
}
GtkWidget *gtk_assistant_get_nth_page(GtkAssistant *a, int n) {
    GtkAssistantPage *p = nth(a, n < 0 ? count(a) - 1 : n);
    return p ? P(p)->child : NULL;
}
GtkAssistantPage *gtk_assistant_get_page(GtkAssistant *a, GtkWidget *w) {
    return page_of(a, w);
}
int gtk_assistant_get_current_page(GtkAssistant *a) {
    return index_of(a, A(a)->now);
}
void gtk_assistant_set_current_page(GtkAssistant *a, int n) {
    go(a, nth(a, n < 0 ? count(a) - 1 : n), TRUE);
}
void gtk_assistant_next_page(GtkAssistant *a) {
    int n = after(a, index_of(a, A(a)->now));
    if (n >= 0 && n < count(a))
        gtk_assistant_set_current_page(a, n);
    else
        g_critical("Page flow is broken. You may want to end it with a page of type GTK_ASSISTANT_PAGE_CONFIRM or "
                   "GTK_ASSISTANT_PAGE_SUMMARY.");
}
void gtk_assistant_previous_page(GtkAssistant *a) {
    GSList *l = A(a)->seen;
    while (l && !gtk_widget_get_visible(P(l->data)->child)) {
        A(a)->seen = g_slist_delete_link(l, l);
        l = A(a)->seen;
    }
    if (!l)
        return;
    GtkAssistantPage *p = l->data;
    A(a)->seen = g_slist_delete_link(l, l);
    go(a, p, FALSE);
}
void gtk_assistant_set_forward_page_func(GtkAssistant *a, GtkAssistantPageFunc f, gpointer data, GDestroyNotify gone) {
    if (A(a)->gone)
        A(a)->gone(A(a)->data);
    A(a)->next = f, A(a)->data = data, A(a)->gone = gone;
    show_buttons(a);
}
void gtk_assistant_commit(GtkAssistant *a) {
    g_clear_pointer(&A(a)->seen, g_slist_free);
    A(a)->done = TRUE;
    show_buttons(a);
}
void gtk_assistant_update_buttons_state(GtkAssistant *a) {
    show_buttons(a);
}
void gtk_assistant_add_action_widget(GtkAssistant *a, GtkWidget *w) {
    if (A(a)->bar)
        gtk_header_bar_pack_end(GTK_HEADER_BAR(A(a)->bar), w);
    else
        gtk_box_append(GTK_BOX(A(a)->area), w);
}
void gtk_assistant_remove_action_widget(GtkAssistant *a, GtkWidget *w) {
    if (A(a)->bar)
        gtk_header_bar_remove(GTK_HEADER_BAR(A(a)->bar), w);
    else
        gtk_box_remove(GTK_BOX(A(a)->area), w);
}
#define SAID(name, type, prop) \
    void gtk_assistant_set_page_##name(GtkAssistant *a, GtkWidget *w, type v) { \
        GtkAssistantPage *p = page_of(a, w); \
        if (p) \
            g_object_set(p, prop, v, NULL); \
    }
SAID(type, GtkAssistantPageType, "page-type")
SAID(title, const char *, "title")
SAID(complete, gboolean, "complete")
GtkAssistantPageType gtk_assistant_get_page_type(GtkAssistant *a, GtkWidget *w) {
    GtkAssistantPage *p = page_of(a, w);
    return p ? P(p)->page_type : GTK_ASSISTANT_PAGE_CONTENT;
}
const char *gtk_assistant_get_page_title(GtkAssistant *a, GtkWidget *w) {
    GtkAssistantPage *p = page_of(a, w);
    return p ? P(p)->title : NULL;
}
gboolean gtk_assistant_get_page_complete(GtkAssistant *a, GtkWidget *w) {
    GtkAssistantPage *p = page_of(a, w);
    return p && P(p)->complete;
}
G_GNUC_END_IGNORE_DEPRECATIONS
