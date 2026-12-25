/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* A line of text: GtkEditable, GtkText and the widgets with one in them. */
#include "cells.h"
#include <gdk/gdkkeysyms.h>
#include <math.h>
#include <string.h>


static int bytes_in(const char *s, int chars) {
    int n = g_utf8_strlen(s, -1);
    return g_utf8_offset_to_pointer(s, chars < 0 || chars > n ? n : chars) - s;
}
static int chars_in(const char *s, int bytes) {
    return g_utf8_strlen(s, MIN(bytes, (int) strlen(s)));
}

/* ---- GtkEntryBuffer ---- */

#define B(b) GTK_ENTRY_BUFFER_P(b)
#define BC(b) GTK_ENTRY_BUFFER_GET_CLASS(b)

static const char *buffer_text(GtkEntryBuffer *b, gsize *n) {
    if (n)
        *n = B(b)->string->len;
    return B(b)->string->str;
}
static guint buffer_length(GtkEntryBuffer *b) {
    return g_utf8_strlen(B(b)->string->str, B(b)->string->len);
}
static guint buffer_insert(GtkEntryBuffer *b, guint at, const char *s, guint n) {
    if (!n)
        return 0;
    g_string_insert_len(B(b)->string, bytes_in(B(b)->string->str, at), s, g_utf8_offset_to_pointer(s, n) - s);
    gtk_entry_buffer_emit_inserted_text(b, at, s, n);
    return n;
}
static guint buffer_delete(GtkEntryBuffer *b, guint at, guint n) {
    if (n)
        gtk_entry_buffer_emit_deleted_text(b, at, n);
    return n;
}
static void buffer_inserted(GtkEntryBuffer *b, guint at, const char *s, guint n) {
    g_object_notify(G_OBJECT(b), "text");
    g_object_notify(G_OBJECT(b), "length");
}
/* It is still there while others hear about it. */
static void buffer_deleted(GtkEntryBuffer *b, guint at, guint n) {
    if (BC(b)->delete_text == buffer_delete) {
        int from = bytes_in(B(b)->string->str, at), to = bytes_in(B(b)->string->str, at + n);
        memset(B(b)->string->str + from, 0, to - from);
        g_string_erase(B(b)->string, from, to - from);
    }
    g_object_notify(G_OBJECT(b), "text");
    g_object_notify(G_OBJECT(b), "length");
}
void gtk_entry_buffer__class_init(GtkEntryBufferClass *c) {
    c->get_text = buffer_text;
    c->get_length = buffer_length;
    c->insert_text = buffer_insert;
    c->delete_text = buffer_delete;
    c->inserted_text = buffer_inserted;
    c->deleted_text = buffer_deleted;
}
void gtk_entry_buffer__init(GtkEntryBuffer *b) {
    B(b)->string = g_string_new(NULL);
}
void gtk_entry_buffer__finalize(GtkEntryBuffer *b) {
    memset(B(b)->string->str, 0, B(b)->string->len);
    g_string_free(B(b)->string, TRUE);
}
void gtk_entry_buffer__changed(GtkEntryBuffer *b, int prop) {
    if (prop == P_GTK_ENTRY_BUFFER_TEXT) {
        gtk_entry_buffer_set_text(b, B(b)->text, -1);
        g_clear_pointer(&B(b)->text, g_free);
    } else if (prop == P_GTK_ENTRY_BUFFER_MAX_LENGTH && B(b)->max_length > 0 &&
               gtk_entry_buffer_get_length(b) > (guint) B(b)->max_length) {
        gtk_entry_buffer_delete_text(b, B(b)->max_length, -1);
    }
}
GtkEntryBuffer *gtk_entry_buffer_new(const char *s, int n) {
    GtkEntryBuffer *b = g_object_new(GTK_TYPE_ENTRY_BUFFER, NULL);
    if (s)
        gtk_entry_buffer_set_text(b, s, n);
    return b;
}
gsize gtk_entry_buffer_get_bytes(GtkEntryBuffer *b) {
    gsize n = 0;
    BC(b)->get_text(b, &n);
    return n;
}
const char *gtk_entry_buffer_get_text(GtkEntryBuffer *b) {
    const char *s = BC(b)->get_text(b, NULL);
    return s ? s : "";
}
guint gtk_entry_buffer_get_length(GtkEntryBuffer *b) {
    return BC(b)->get_length(b);
}
guint gtk_entry_buffer_insert_text(GtkEntryBuffer *b, guint at, const char *s, int n) {
    guint length = gtk_entry_buffer_get_length(b);
    if (n < 0)
        n = g_utf8_strlen(s, -1);
    if (B(b)->max_length > 0)
        n = MIN(n, MAX(B(b)->max_length - (int) length, 0));
    return BC(b)->insert_text(b, MIN(at, length), s, n);
}
guint gtk_entry_buffer_delete_text(GtkEntryBuffer *b, guint at, int n) {
    guint length = gtk_entry_buffer_get_length(b);
    at = MIN(at, length);
    if (n < 0 || at + n > length)
        n = length - at;
    return BC(b)->delete_text(b, at, n);
}
void gtk_entry_buffer_set_text(GtkEntryBuffer *b, const char *s, int n) {
    g_object_freeze_notify(G_OBJECT(b));
    gtk_entry_buffer_delete_text(b, 0, -1);
    gtk_entry_buffer_insert_text(b, 0, s ? s : "", n);
    g_object_thaw_notify(G_OBJECT(b));
}
void gtk_entry_buffer_emit_inserted_text(GtkEntryBuffer *b, guint at, const char *s, guint n) {
    g_signal_emit_by_name(b, "inserted-text", at, s, n);
}
void gtk_entry_buffer_emit_deleted_text(GtkEntryBuffer *b, guint at, guint n) {
    g_signal_emit_by_name(b, "deleted-text", at, n);
}

/* ---- GtkEditable ---- */

#define EI(e) GTK_EDITABLE_VTABLE(e)
static GtkEditable *delegate_of(GtkEditable *e) {
    return EI(e)->get_delegate ? EI(e)->get_delegate(e) : NULL;
}
GtkEditable *gtk_editable_get_delegate(GtkEditable *e) {
    return delegate_of(e);
}
static const char *asked_text(GtkEditable *e) {
    return delegate_of(e) ? gtk_editable_get_text(delegate_of(e)) : "";
}
static void asked_insert(GtkEditable *e, const char *s, int n, int *at) {
    if (delegate_of(e))
        gtk_editable_insert_text(delegate_of(e), s, n, at);
}
static void asked_delete(GtkEditable *e, int from, int to) {
    if (delegate_of(e))
        gtk_editable_delete_text(delegate_of(e), from, to);
}
static gboolean asked_selection(GtkEditable *e, int *from, int *to) {
    return delegate_of(e) && gtk_editable_get_selection_bounds(delegate_of(e), from, to);
}
static void asked_select(GtkEditable *e, int from, int to) {
    if (delegate_of(e))
        gtk_editable_select_region(delegate_of(e), from, to);
}
static void default_insert(GtkEditable *e, const char *s, int n, int *at) {
    EI(e)->do_insert_text(e, s, n, at);
}
static void default_delete(GtkEditable *e, int from, int to) {
    EI(e)->do_delete_text(e, from, to);
}
void gtk_editable__default_init(GtkEditableInterface *c) {
    c->get_text = asked_text;
    c->do_insert_text = asked_insert;
    c->do_delete_text = asked_delete;
    c->get_selection_bounds = asked_selection;
    c->set_selection_bounds = asked_select;
    c->insert_text = default_insert;
    c->delete_text = default_delete;
}
const char *gtk_editable_get_text(GtkEditable *e) {
    return EI(e)->get_text(e);
}
void gtk_editable_set_text(GtkEditable *e, const char *s) {
    int at = 0;
    g_object_freeze_notify(G_OBJECT(e));
    gtk_editable_delete_text(e, 0, -1);
    gtk_editable_insert_text(e, s ? s : "", -1, &at);
    g_object_thaw_notify(G_OBJECT(e));
}
char *gtk_editable_get_chars(GtkEditable *e, int from, int to) {
    const char *s = gtk_editable_get_text(e);
    int a = bytes_in(s, MAX(from, 0)), b = bytes_in(s, to);
    return g_strndup(s + a, MAX(b - a, 0));
}
void gtk_editable_insert_text(GtkEditable *e, const char *s, int n, int *at) {
    int here = at ? *at : 0;
    EI(e)->do_insert_text(e, s, n < 0 ? (int) strlen(s) : n, &here);
    if (at)
        *at = here;
}
void gtk_editable_delete_text(GtkEditable *e, int from, int to) {
    EI(e)->do_delete_text(e, from, to);
}
gboolean gtk_editable_get_selection_bounds(GtkEditable *e, int *from, int *to) {
    int a = 0, b = 0;
    EI(e)->get_selection_bounds(e, &a, &b);
    if (from)
        *from = MIN(a, b);
    if (to)
        *to = MAX(a, b);
    return a != b;
}
void gtk_editable_delete_selection(GtkEditable *e) {
    int a, b;
    if (gtk_editable_get_selection_bounds(e, &a, &b))
        gtk_editable_delete_text(e, a, b);
}
void gtk_editable_select_region(GtkEditable *e, int from, int to) {
    EI(e)->set_selection_bounds(e, from, to);
}
void gtk_editable_set_position(GtkEditable *e, int at) {
    gtk_editable_select_region(e, at, at);
}
int gtk_editable_get_position(GtkEditable *e) {
    int at = 0;
    g_object_get(e, "cursor-position", &at, NULL);
    return at;
}
float gtk_editable_get_alignment(GtkEditable *e) {
    float x = 0;
    g_object_get(e, "xalign", &x, NULL);
    return x;
}
void gtk_editable_set_alignment(GtkEditable *e, float x) {
    g_object_set(e, "xalign", x, NULL);
}

static const char *const editable_names[] = {"text",     "cursor-position", "enable-undo",     "selection-bound",
                                             "editable", "width-chars",     "max-width-chars", "xalign"};
guint gtk_editable_install_properties(GObjectClass *c, guint first) {
    for (guint i = 0; i < G_N_ELEMENTS(editable_names); i++)
        g_object_class_override_property(c, first + i, editable_names[i]);
    return G_N_ELEMENTS(editable_names);
}
static gboolean is_editable_name(const char *name) {
    for (guint i = 0; i < G_N_ELEMENTS(editable_names); i++)
        if (!strcmp(name, editable_names[i]))
            return TRUE;
    return FALSE;
}
void kg_editable_property(GObject *o, const char *name, GValue *get, const GValue *set) {
    GtkEditable *d = delegate_of(GTK_EDITABLE(o));
    if (!d)
        return;
    if (get)
        g_object_get_property(G_OBJECT(d), name, get);
    else
        g_object_set_property(G_OBJECT(d), name, set);
}
gboolean gtk_editable_delegate_get_property(GObject *o, guint id, GValue *v, GParamSpec *p) {
    if (!is_editable_name(p->name))
        return FALSE;
    kg_editable_property(o, p->name, v, NULL);
    return TRUE;
}
gboolean gtk_editable_delegate_set_property(GObject *o, guint id, const GValue *v, GParamSpec *p) {
    if (!is_editable_name(p->name))
        return FALSE;
    kg_editable_property(o, p->name, NULL, v);
    return TRUE;
}
gboolean gtk_editable_delegate_get_accessible_platform_state(GtkEditable *e, GtkAccessiblePlatformState s) {
    return delegate_of(e) && gtk_widget_has_focus(GTK_WIDGET(delegate_of(e)));
}
static void delegate_changed(GtkEditable *d, GtkEditable *e) {
    g_signal_emit_by_name(e, "changed");
}
static void delegate_notify(GObject *d, GParamSpec *p, GObject *e) {
    if (is_editable_name(p->name))
        g_object_notify(e, p->name);
}
void gtk_editable_init_delegate(GtkEditable *e) {
    g_signal_connect(delegate_of(e), "notify", G_CALLBACK(delegate_notify), e);
    g_signal_connect(delegate_of(e), "changed", G_CALLBACK(delegate_changed), e);
}
void gtk_editable_finish_delegate(GtkEditable *e) {
    g_signal_handlers_disconnect_by_func(delegate_of(e), delegate_notify, e);
    g_signal_handlers_disconnect_by_func(delegate_of(e), delegate_changed, e);
}

/* ---- GtkText ---- */

#define T(t) GTK_TEXT_P(t)

typedef struct {
    char *text;
    int a, b;
} Old;
static void old_free(gpointer p) {
    g_free(((Old *) p)->text);
    g_free(p);
}

static const char *text_of(GtkText *t) {
    return gtk_entry_buffer_get_text(gtk_text_get_buffer(t));
}
/* a is where the selection starts and b where the cursor is, in characters. */
static void put_selection(GtkText *t, int a, int b, gboolean node_too) {
    const char *s = text_of(t);
    int n = g_utf8_strlen(s, -1);
    a = a < 0 ? n : MIN(a, n);
    b = b < 0 ? n : MIN(b, n);
    if (node_too)
        kn_select(kg_node(GTK_WIDGET(t)), bytes_in(s, a), bytes_in(s, b));
    int old_a = T(t)->sel_a, old_b = T(t)->sel_b;
    T(t)->sel_a = a;
    T(t)->sel_b = b;
    if (old_b != b)
        g_object_notify(G_OBJECT(t), "cursor-position");
    if (old_a != a)
        g_object_notify(G_OBJECT(t), "selection-bound");
    if (old_a != a || old_b != b)
        gtk_widget_queue_draw(GTK_WIDGET(t));
    gboolean any = a != b, edits = T(t)->editable;
    gtk_widget_action_set_enabled(GTK_WIDGET(t), "clipboard.copy", any && T(t)->visibility);
    gtk_widget_action_set_enabled(GTK_WIDGET(t), "clipboard.cut", any && edits && T(t)->visibility);
    gtk_widget_action_set_enabled(GTK_WIDGET(t), "selection.delete", any && edits);
    gtk_widget_action_set_enabled(GTK_WIDGET(t), "clipboard.paste", edits);
    gtk_widget_action_set_enabled(GTK_WIDGET(t), "misc.insert-emoji", edits);
    gtk_widget_action_set_enabled(GTK_WIDGET(t), "selection.select-all", n > 0);
}
static void show_text(GtkText *t) {
    kn_set_text(kg_node(GTK_WIDGET(t)), text_of(t));
    put_selection(t, T(t)->sel_a, T(t)->sel_b, TRUE);
    if (T(t)->propagate_text_width)
        gtk_widget_queue_resize(GTK_WIDGET(t));
    gtk_widget_queue_draw(GTK_WIDGET(t));
}
static void buffer_grew(GtkEntryBuffer *b, guint at, const char *s, guint n, GtkText *t) {
    if (T(t)->sel_a > (int) at)
        T(t)->sel_a += n;
    if (T(t)->sel_b > (int) at)
        T(t)->sel_b += n;
    if (!T(t)->typing)
        show_text(t);
    g_object_notify(G_OBJECT(t), "text");
    g_signal_emit_by_name(t, "changed");
}
static void buffer_shrank(GtkEntryBuffer *b, guint at, guint n, GtkText *t) {
    int *ends[] = {&T(t)->sel_a, &T(t)->sel_b};
    for (int i = 0; i < 2; i++)
        if (*ends[i] > (int) at)
            *ends[i] -= MIN((int) n, *ends[i] - (int) at);
    if (!T(t)->typing)
        show_text(t);
    g_object_notify(G_OBJECT(t), "text");
    g_signal_emit_by_name(t, "changed");
}
static void leave_buffer(GtkText *t) {
    for (int i = 0; i < 2; i++)
        if (T(t)->ids[i])
            g_signal_handler_disconnect(T(t)->buffer, T(t)->ids[i]);
    T(t)->ids[0] = T(t)->ids[1] = 0;
}
void gtk_text_set_buffer(GtkText *t, GtkEntryBuffer *b) {
    if (b && b == T(t)->buffer)
        return;
    leave_buffer(t);
    GtkEntryBuffer *own = b ? g_object_ref(b) : gtk_entry_buffer_new(NULL, 0);
    gtk_text__put_buffer(t, own);
    g_object_unref(own);
    T(t)->ids[0] = g_signal_connect_after(own, "inserted-text", G_CALLBACK(buffer_grew), t);
    T(t)->ids[1] = g_signal_connect_after(own, "deleted-text", G_CALLBACK(buffer_shrank), t);
    T(t)->sel_a = T(t)->sel_b = 0;
    show_text(t);
    g_object_notify(G_OBJECT(t), "text");
}
GtkEntryBuffer *gtk_text_get_buffer(GtkText *t) {
    if (!T(t)->buffer)
        gtk_text_set_buffer(t, NULL);
    return T(t)->buffer;
}
guint16 gtk_text_get_text_length(GtkText *t) {
    return gtk_entry_buffer_get_length(gtk_text_get_buffer(t));
}

/* Undoing goes back to how it was before each change. */
static void remember(GtkText *t) {
    if (!T(t)->enable_undo || !T(t)->visibility)
        return;
    Old *o = g_new(Old, 1);
    *o = (Old) {g_strdup(text_of(t)), T(t)->sel_a, T(t)->sel_b};
    g_ptr_array_set_size(T(t)->undo, T(t)->undo->len - T(t)->undone);
    T(t)->undone = 0;
    if (T(t)->undo->len > 200)
        g_ptr_array_remove_index(T(t)->undo, 0);
    g_ptr_array_add(T(t)->undo, o);
}
static void go_back(GtkText *t, gboolean back) {
    GPtrArray *u = T(t)->undo;
    if (!T(t)->editable || (back ? T(t)->undone >= u->len : !T(t)->undone))
        return;
    Old *o = u->pdata[back ? u->len - 1 - T(t)->undone : u->len - T(t)->undone];
    T(t)->undone += back ? 1 : -1;
    Old now = {g_strdup(text_of(t)), T(t)->sel_a, T(t)->sel_b};
    gtk_entry_buffer_set_text(gtk_text_get_buffer(t), o->text, -1);
    put_selection(t, o->a, o->b, TRUE);
    g_free(o->text);
    *o = now;
}

static void real_insert(GtkEditable *e, const char *s, int n, int *at) {
    char *copy = g_strndup(s, n < 0 ? strlen(s) : (gsize) n);
    guint added = gtk_entry_buffer_insert_text(gtk_text_get_buffer(GTK_TEXT(e)), *at, copy, -1);
    *at += added;
    g_free(copy);
}
static void real_delete(GtkEditable *e, int from, int to) {
    gtk_entry_buffer_delete_text(gtk_text_get_buffer(GTK_TEXT(e)), MAX(from, 0), to < 0 ? -1 : MAX(to - from, 0));
}
static void do_insert(GtkEditable *e, const char *s, int n, int *at) {
    if (n)
        g_signal_emit_by_name(e, "insert-text", s, n, at);
}
static void do_delete(GtkEditable *e, int from, int to) {
    if (from != to)
        g_signal_emit_by_name(e, "delete-text", from, to);
}
static const char *text_get(GtkEditable *e) {
    return text_of(GTK_TEXT(e));
}
static gboolean text_selection(GtkEditable *e, int *a, int *b) {
    *a = T(e)->sel_a;
    *b = T(e)->sel_b;
    return *a != *b;
}
static void text_select(GtkEditable *e, int a, int b) {
    put_selection(GTK_TEXT(e), a, b, TRUE);
}
void gtk_text__editable(GtkEditableInterface *c) {
    c->get_text = text_get;
    c->do_insert_text = do_insert;
    c->do_delete_text = do_delete;
    c->insert_text = real_insert;
    c->delete_text = real_delete;
    c->get_selection_bounds = text_selection;
    c->set_selection_bounds = text_select;
}

/* libknight changed its text. Do the same to the buffer, so that everyone gets
 * to have a say in it, and show what came out. */
static void after_edit(GtkText *t) {
    const char *was = text_of(t);
    KnNode node = kg_node(GTK_WIDGET(t));
    char *now = g_strdup(kn_text(node)), *old = g_strdup(was);
    int from, to, head = 0, a = strlen(old), b = strlen(now);
    kn_selection(node, &from, &to);
    if (!strcmp(now, old)) {
        put_selection(t, chars_in(now, from), chars_in(now, to), FALSE);
        goto out;
    }
    /* The cursor is right after what was typed. */
    while (head < a && head < b && head < to && old[head] == now[head])
        head++;
    while (head && ((old[head] & 0xc0) == 0x80 || (now[head] & 0xc0) == 0x80))
        head--;
    while (a > head && b > head && old[a - 1] == now[b - 1])
        a--, b--;
    while ((old[a] & 0xc0) == 0x80 || (now[b] & 0xc0) == 0x80)
        a++, b++;
    remember(t);
    g_object_ref(t);
    T(t)->typing = TRUE;
    int at = chars_in(old, head), end = chars_in(old, a);
    if (end > at)
        gtk_editable_delete_text(GTK_EDITABLE(t), at, end);
    if (b > head)
        gtk_editable_insert_text(GTK_EDITABLE(t), now + head, b - head, &at);
    T(t)->typing = FALSE;
    if (!strcmp(text_of(t), now)) {
        put_selection(t, chars_in(now, from), chars_in(now, to), FALSE);
        if (T(t)->propagate_text_width)
            gtk_widget_queue_resize(GTK_WIDGET(t));
        gtk_widget_queue_draw(GTK_WIDGET(t));
    } else {
        T(t)->sel_a = T(t)->sel_b = at;
        show_text(t);
    }
    g_object_unref(t);
out:
    g_free(now);
    g_free(old);
}

/* As if it had been typed. */
static void type(GtkText *t, const char *s) {
    if (!T(t)->editable || !*s)
        return;
    kn_entry_type(kg_node(GTK_WIDGET(t)), s);
    after_edit(t);
}
static void copy(GtkText *t) {
    if (T(t)->sel_a == T(t)->sel_b)
        return;
    if (!T(t)->visibility) {
        gtk_widget_error_bell(GTK_WIDGET(t));
        return;
    }
    char *s = gtk_editable_get_chars(GTK_EDITABLE(t), MIN(T(t)->sel_a, T(t)->sel_b), MAX(T(t)->sel_a, T(t)->sel_b));
    gdk_clipboard_set_text(gtk_widget_get_clipboard(GTK_WIDGET(t)), s);
    g_free(s);
}
static void delete_selected(GtkText *t) {
    if (!T(t)->editable || T(t)->sel_a == T(t)->sel_b)
        return;
    remember(t);
    gtk_editable_delete_selection(GTK_EDITABLE(t));
}
static void cut(GtkText *t) {
    if (!T(t)->visibility)
        return;
    copy(t);
    delete_selected(t);
}
static void pasted(GObject *o, GAsyncResult *r, gpointer data) {
    char *s = gdk_clipboard_read_text_finish(GDK_CLIPBOARD(o), r, NULL);
    if (s && T(data)->truncate_multiline)
        s[strcspn(s, "\r\n")] = 0;
    if (s)
        type(data, s);
    g_free(s);
    g_object_unref(data);
}
static void paste(GtkText *t) {
    if (T(t)->editable)
        gdk_clipboard_read_text_async(gtk_widget_get_clipboard(GTK_WIDGET(t)), NULL, pasted, g_object_ref(t));
}
static void activated(GtkText *t) {
    if (T(t)->activates_default)
        gtk_widget_activate_default(GTK_WIDGET(t));
}
static void insert_at_cursor(GtkText *t, const char *s) {
    type(t, s);
}
static void insert_emoji(GtkText *t) {
    if (!T(t)->editable || gtk_text_get_input_hints(t) & GTK_INPUT_HINT_NO_EMOJI)
        return;
    kg_choose_emoji(GTK_WIDGET(t), NULL, G_CALLBACK(insert_at_cursor));
}
static void backspace(GtkText *t) {
    if (T(t)->editable) {
        kn_entry_key(kg_node(GTK_WIDGET(t)), KN_KEY_BACKSPACE, 0);
        after_edit(t);
    }
}

static gboolean text_key(GtkEventControllerKey *c, guint symbol, guint code, GdkModifierType m, GtkText *t) {
    GtkWidget *me = GTK_WIDGET(t);
    GdkEvent *e = gtk_event_controller_get_current_event(GTK_EVENT_CONTROLLER(c));
    int key = kg_event_key(e);
    gboolean ctrl = (m & GDK_CONTROL_MASK) != 0, shift = (m & GDK_SHIFT_MASK) != 0;
    if (m & (GDK_ALT_MASK | GDK_SUPER_MASK))
        return FALSE;
    if (key == KN_KEY_ENTER) {
        if (ctrl)
            return FALSE;
        g_signal_emit_by_name(t, "activate");
        return TRUE;
    }
    if (key == KN_KEY_TAB || key == KN_KEY_ESCAPE || key == KN_KEY_UP || key == KN_KEY_DOWN)
        return FALSE;
    if ((ctrl && symbol == GDK_KEY_Insert) || (ctrl && key == (KN_KEY_LETTER | 'c')))
        return g_signal_emit_by_name(t, "copy-clipboard"), TRUE;
    if ((shift && symbol == GDK_KEY_Delete) || (ctrl && key == (KN_KEY_LETTER | 'x')))
        return g_signal_emit_by_name(t, "cut-clipboard"), TRUE;
    if ((shift && symbol == GDK_KEY_Insert) || (ctrl && key == (KN_KEY_LETTER | 'v')))
        return g_signal_emit_by_name(t, "paste-clipboard"), TRUE;
    if (ctrl && key == (KN_KEY_LETTER | 'a')) {
        gtk_editable_select_region(GTK_EDITABLE(t), shift ? T(t)->sel_b : 0, shift ? T(t)->sel_b : -1);
        return TRUE;
    }
    if (ctrl && (key == (KN_KEY_LETTER | 'z') || key == (KN_KEY_LETTER | 'y'))) {
        go_back(t, key == (KN_KEY_LETTER | 'z') && !shift);
        return TRUE;
    }
    gboolean edits = key == KN_KEY_BACKSPACE || key == KN_KEY_DELETE || !(ctrl || key >= KN_KEY_LEFT);
    if (edits && !T(t)->editable)
        return FALSE;
    const char *typed = kg_event_text(e);
    if (key >= KN_KEY_BACKSPACE && key < KN_KEY_LETTER) {
        if (kn_entry_key(kg_node(me), key, (ctrl ? KN_CTRL : 0) | (shift ? KN_SHIFT : 0)) < 0)
            return FALSE;
        after_edit(t);
        return TRUE;
    }
    if (ctrl || !typed || !*typed || g_unichar_iscntrl(g_utf8_get_char(typed)))
        return FALSE;
    char *s = g_strdup(typed);
    type(t, s);
    g_free(s);
    return TRUE;
}

static int char_at(GtkText *t, double x) {
    GtkWidget *me = GTK_WIDGET(t), *top = GTK_WIDGET(gtk_widget_get_native(me));
    graphene_point_t at = GRAPHENE_POINT_INIT(x, 0);
    if (!top || !gtk_widget_compute_point(me, top, &at, &at))
        return 0;
    return chars_in(text_of(t), kn_entry_at(kg_node(me), at.x));
}
/* Around a place, for a double click */
static void word_at(GtkText *t, int at, int *from, int *to) {
    const char *s = text_of(t);
    int n = g_utf8_strlen(s, -1);
    *from = *to = at;
    if (!T(t)->visibility) {
        *from = 0, *to = n;
        return;
    }
#define PART(i) (g_unichar_isalnum(g_utf8_get_char(g_utf8_offset_to_pointer(s, i))) || \
                 g_utf8_get_char(g_utf8_offset_to_pointer(s, i)) == '_')
    while (*from > 0 && PART(*from - 1))
        --*from;
    while (*to < n && PART(*to))
        ++*to;
#undef PART
    if (*from == *to && *to < n)
        ++*to;
}
static void context_menu(GtkText *t, double x, double y) {
    GtkWidget *me = GTK_WIDGET(t);
    if (!T(t)->menu) {
        GMenu *all = g_menu_new(), *edit = g_menu_new(), *rest = g_menu_new();
        g_menu_append(edit, "Cu_t", "clipboard.cut");
        g_menu_append(edit, "_Copy", "clipboard.copy");
        g_menu_append(edit, "_Paste", "clipboard.paste");
        g_menu_append(edit, "_Delete", "selection.delete");
        g_menu_append(rest, "Select _All", "selection.select-all");
        g_menu_append(rest, "Insert _Emoji", "misc.insert-emoji");
        g_menu_append_section(all, NULL, G_MENU_MODEL(edit));
        g_menu_append_section(all, NULL, G_MENU_MODEL(rest));
        if (T(t)->extra_menu)
            g_menu_append_section(all, NULL, T(t)->extra_menu);
        T(t)->menu = gtk_popover_menu_new_from_model(G_MENU_MODEL(all));
        gtk_popover_set_has_arrow(GTK_POPOVER(T(t)->menu), FALSE);
        gtk_popover_set_position(GTK_POPOVER(T(t)->menu), GTK_POS_BOTTOM);
        gtk_widget_set_halign(T(t)->menu, GTK_ALIGN_START);
        gtk_widget_set_parent(T(t)->menu, me);
        g_object_unref(rest);
        g_object_unref(edit);
        g_object_unref(all);
    }
    gtk_popover_set_pointing_to(GTK_POPOVER(T(t)->menu), &(GdkRectangle) {x, y, 1, 1});
    gtk_popover_popup(GTK_POPOVER(T(t)->menu));
}
static void text_pressed(GtkGestureClick *g, int n, double x, double y, GtkText *t) {
    GtkWidget *me = GTK_WIDGET(t);
    guint button = gtk_gesture_single_get_current_button(GTK_GESTURE_SINGLE(g));
    int at = char_at(t, x), from = at, to = at;
    gboolean shift = gtk_event_controller_get_current_event_state(GTK_EVENT_CONTROLLER(g)) & GDK_SHIFT_MASK;
    gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
    if (!gtk_widget_has_focus(me)) {
        T(t)->quiet = TRUE;
        gtk_widget_grab_focus(me);
        T(t)->quiet = FALSE;
    }
    if (button == GDK_BUTTON_SECONDARY) {
        if (at < MIN(T(t)->sel_a, T(t)->sel_b) || at > MAX(T(t)->sel_a, T(t)->sel_b))
            put_selection(t, at, at, TRUE);
        context_menu(t, x, y);
        return;
    }
    if (button != GDK_BUTTON_PRIMARY)
        return;
    if (n % 3 == 2)
        word_at(t, at, &from, &to);
    else if (n % 3 == 0)
        from = 0, to = -1;
    else if (shift)
        from = T(t)->sel_a;
    put_selection(t, from, to, TRUE);
    T(t)->dragging = n % 3 == 1;
}
static void text_moved(GtkGesture *g, GdkEventSequence *s, GtkText *t) {
    double x, y;
    if (T(t)->dragging && gtk_gesture_get_point(g, s, &x, &y))
        put_selection(t, T(t)->sel_a, char_at(t, x), TRUE);
}
static void text_released(GtkGestureClick *g, int n, double x, double y, GtkText *t) {
    T(t)->dragging = FALSE;
}

static void text_measure(GtkWidget *w, GtkOrientation o, int f, int *min, int *nat, int *mb, int *nb) {
    GtkText *t = GTK_TEXT(w);
    float height, base;
    if (o == DOWN) {
        kn_line(kg_node(w), &height, &base);
        *min = *nat = ceil(height);
        *mb = *nb = round(base);
        return;
    }
    double one = kn_width_of(kg_node(w), "0");
    int least = T(t)->width_chars, most = T(t)->max_width_chars;
    *min = least >= 0 ? ceil(least * one) : 0;
    *nat = most >= 0 ? ceil(most * one) : least >= 0 ? *min : 150;
    if (T(t)->propagate_text_width) {
        int all = ceil(kn_entry_width(kg_node(w))) + 1;
        *min = MAX(*min, least >= 0 ? 0 : MIN(all, 20));
        *nat = MAX(most >= 0 ? MIN(all, ceil(most * one)) : all, *min);
    }
    *nat = MAX(*nat, *min);
}
static void text_allocate(GtkWidget *w, int width, int height, int baseline) {
    if (T(w)->menu)
        gtk_popover_present(GTK_POPOVER(T(w)->menu));
}
static void focus_changed(GtkWidget *w, GtkStateFlags old) {
    GtkText *t = GTK_TEXT(w);
    gboolean on = (gtk_widget_get_state_flags(w) & GTK_STATE_FLAG_FOCUSED) != 0;
    if (on == T(t)->focused)
        return;
    T(t)->focused = on;
    if (on)
        kn_focus_entry(kg_node(w));
    else
        kn_focus_entry(0);
    gtk_widget_queue_draw(w);
}
static gboolean text_grab(GtkWidget *w) {
    gboolean had = gtk_widget_is_focus(w);
    if (!GTK_WIDGET_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->grab_focus(w))
        return FALSE;
    if (!had && !T(w)->quiet && T(w)->editable)
        put_selection(GTK_TEXT(w), 0, -1, TRUE);
    return TRUE;
}
gboolean gtk_text_grab_focus_without_selecting(GtkText *t) {
    T(t)->quiet = TRUE;
    gboolean ok = gtk_widget_grab_focus(GTK_WIDGET(t));
    T(t)->quiet = FALSE;
    return ok;
}

static void show_hidden(GtkText *t) {
    char with[7] = {0};
    if (!T(t)->visibility)
        g_unichar_to_utf8(T(t)->invisible_char_set && T(t)->invisible_char ? T(t)->invisible_char : 0x2022, with);
    kn_set_hidden(kg_node(GTK_WIDGET(t)), *with ? with : NULL);
}
void gtk_text__changed(GtkText *t, int prop) {
    GtkWidget *me = GTK_WIDGET(t);
    switch (prop) {
        case P_GTK_TEXT_TEXT:
            /* Kept by the buffer instead */
            gtk_editable_set_text(GTK_EDITABLE(t), T(t)->text);
            g_clear_pointer(&T(t)->text, g_free);
            break;
        case P_GTK_TEXT_PLACEHOLDER_TEXT:
            kn_set_placeholder(kg_node(me), T(t)->placeholder_text ? T(t)->placeholder_text : "");
            gtk_widget_queue_draw(me);
            break;
        case P_GTK_TEXT_VISIBILITY:
        case P_GTK_TEXT_INVISIBLE_CHAR:
        case P_GTK_TEXT_INVISIBLE_CHAR_SET:
            show_hidden(t);
            put_selection(t, T(t)->sel_a, T(t)->sel_b, FALSE);
            gtk_widget_queue_draw(me);
            break;
        case P_GTK_TEXT_MAX_LENGTH:
            gtk_entry_buffer_set_max_length(gtk_text_get_buffer(t), T(t)->max_length);
            break;
        case P_GTK_TEXT_EDITABLE:
            kg_class_if(me, "read-only", !T(t)->editable);
            put_selection(t, T(t)->sel_a, T(t)->sel_b, FALSE);
            break;
        case P_GTK_TEXT_EXTRA_MENU:
            g_clear_pointer(&T(t)->menu, gtk_widget_unparent);
            break;
        case P_GTK_TEXT_WIDTH_CHARS:
        case P_GTK_TEXT_MAX_WIDTH_CHARS:
        case P_GTK_TEXT_PROPAGATE_TEXT_WIDTH:
            gtk_widget_queue_resize(me);
            break;
    }
}
void gtk_text_set_invisible_char(GtkText *t, gunichar c) {
    T(t)->invisible_char_set = TRUE;
    gtk_text__put_invisible_char(t, c);
}
void gtk_text_unset_invisible_char(GtkText *t) {
    gtk_text__put_invisible_char_set(t, FALSE);
}
gunichar gtk_text_get_invisible_char(GtkText *t) {
    return T(t)->invisible_char_set ? T(t)->invisible_char : 0x2022;
}
static void (*generated_get)(GObject *, guint, GValue *, GParamSpec *);
static void text_property(GObject *o, guint id, GValue *v, GParamSpec *p) {
    if (id == P_GTK_TEXT_TEXT)
        g_value_set_string(v, text_of(GTK_TEXT(o)));
    else if (id == P_GTK_TEXT_CURSOR_POSITION)
        g_value_set_int(v, T(o)->sel_b);
    else if (id == P_GTK_TEXT_SELECTION_BOUND)
        g_value_set_int(v, T(o)->sel_a);
    else
        generated_get(o, id, v, p);
}
static void menu_action(GtkWidget *w, const char *name, GVariant *arg) {
    if (!strcmp(name, "clipboard.cut"))
        g_signal_emit_by_name(w, "cut-clipboard");
    else if (!strcmp(name, "clipboard.copy"))
        g_signal_emit_by_name(w, "copy-clipboard");
    else if (!strcmp(name, "clipboard.paste"))
        g_signal_emit_by_name(w, "paste-clipboard");
    else if (!strcmp(name, "selection.delete"))
        delete_selected(GTK_TEXT(w));
    else if (!strcmp(name, "selection.select-all"))
        put_selection(GTK_TEXT(w), 0, -1, TRUE);
    else if (!strcmp(name, "misc.insert-emoji"))
        g_signal_emit_by_name(w, "insert-emoji");
    else
        go_back(GTK_TEXT(w), !strcmp(name, "text.undo"));
}
static void with_class(GObjectClass *c, const char *signal, GCallback f) {
    g_signal_override_class_closure(g_signal_lookup(signal, G_TYPE_FROM_CLASS(c)), G_TYPE_FROM_CLASS(c),
                                    g_cclosure_new(f, NULL, NULL));
}
void gtk_text__class_init(GtkWidgetClass *o) {
    GObjectClass *g = G_OBJECT_CLASS(o);
    GtkWidgetClass *c = GTK_WIDGET_CLASS(o);
    generated_get = g->get_property;
    g->get_property = text_property;
    c->measure = text_measure;
    c->size_allocate = text_allocate;
    c->state_flags_changed = focus_changed;
    c->grab_focus = text_grab;
    static const char *const actions[] = {"clipboard.cut",    "clipboard.copy",       "clipboard.paste",
                                          "selection.delete", "selection.select-all", "text.undo", "text.redo",
                                          "misc.insert-emoji"};
    for (guint i = 0; i < G_N_ELEMENTS(actions); i++)
        gtk_widget_class_install_action(c, actions[i], NULL, menu_action);
    with_class(g, "activate", G_CALLBACK(activated));
    with_class(g, "copy-clipboard", G_CALLBACK(copy));
    with_class(g, "cut-clipboard", G_CALLBACK(cut));
    with_class(g, "paste-clipboard", G_CALLBACK(paste));
    with_class(g, "insert-at-cursor", G_CALLBACK(insert_at_cursor));
    with_class(g, "backspace", G_CALLBACK(backspace));
    with_class(g, "insert-emoji", G_CALLBACK(insert_emoji));
    gtk_widget_class_add_binding_signal(c, GDK_KEY_period, GDK_CONTROL_MASK, "insert-emoji", NULL);
    gtk_widget_class_add_binding_signal(c, GDK_KEY_semicolon, GDK_CONTROL_MASK, "insert-emoji", NULL);
    gtk_widget_class_set_activate_signal_from_name(c, "activate");
    gtk_widget_class_set_css_name(c, "text");
}
void gtk_text__init(GtkText *t) {
    GtkWidget *me = GTK_WIDGET(t);
    T(t)->undo = g_ptr_array_new_with_free_func(old_free);
    gtk_widget_set_focusable(me, TRUE);
    gtk_widget_set_overflow(me, GTK_OVERFLOW_HIDDEN);
    gtk_widget_set_cursor_from_name(me, "text");
    GtkEventController *k = gtk_event_controller_key_new();
    g_signal_connect(k, "key-pressed", G_CALLBACK(text_key), t);
    gtk_widget_add_controller(me, k);
    GtkGesture *g = gtk_gesture_click_new();
    gtk_gesture_single_set_button(GTK_GESTURE_SINGLE(g), 0);
    g_signal_connect(g, "pressed", G_CALLBACK(text_pressed), t);
    g_signal_connect(g, "update", G_CALLBACK(text_moved), t);
    g_signal_connect(g, "released", G_CALLBACK(text_released), t);
    gtk_widget_add_controller(me, GTK_EVENT_CONTROLLER(g));
}
void gtk_text__finalize(GtkText *t) {
    leave_buffer(t);
    g_ptr_array_unref(T(t)->undo);
}
void gtk_text_compute_cursor_extents(GtkText *t, gsize at, graphene_rect_t *strong, graphene_rect_t *weak) {
    GtkWidget *me = GTK_WIDGET(t);
    float r[4] = {0};
    graphene_point_t p = GRAPHENE_POINT_INIT(0, 0);
    kn_caret(kg_node(me), r);
    GtkWidget *top = GTK_WIDGET(gtk_widget_get_native(me));
    if (top && gtk_widget_compute_point(top, me, &GRAPHENE_POINT_INIT(r[0], r[1]), &p)) {}
    graphene_rect_t out = GRAPHENE_RECT_INIT(p.x, p.y, r[2], r[3]);
    if (strong)
        *strong = out;
    if (weak)
        *weak = out;
}

/* ---- Widgets with a text and something beside it ---- */

/* The text gets what the others leave. Icons are next to each other in the tree. */
static void row_measure(GtkWidget *w, GtkOrientation o, int f, int *min, int *nat, int *mb, int *nb) {
    int count = 0;
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next) {
        int a, b, ab = -1, bb = -1;
        if (!gtk_widget_should_layout(c) || GTK_IS_PROGRESS_BAR(c))
            continue;
        gtk_widget_measure(c, o, -1, &a, &b, &ab, &bb);
        if (o == ACROSS) {
            *min += a;
            *nat += b;
            count++;
        } else {
            *min = MAX(*min, a);
            *nat = MAX(*nat, b);
            if (GTK_IS_EDITABLE(c) && ab >= 0)
                *mb = ab, *nb = bb;
        }
    }
    if (o == DOWN && *mb >= 0) {
        /* The text is in the middle. */
        GtkWidget *t = NULL;
        for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
            t = GTK_IS_EDITABLE(c) ? c : t;
        int a = kg_measure(t, DOWN, -1, FALSE), b = kg_measure(t, DOWN, -1, TRUE);
        *mb += (*min - a) / 2;
        *nb += (*nat - b) / 2;
    }
    if (o == ACROSS && count > 1) {
        *min += (count - 1) * kg_css(w)->gap[0];
        *nat += (count - 1) * kg_css(w)->gap[0];
    }
}
static void row_allocate(GtkWidget *w, int width, int height, int baseline) {
    int taken = 0, count = 0, x = 0, gap = kg_css(w)->gap[0];
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        if (gtk_widget_should_layout(c) && !GTK_IS_PROGRESS_BAR(c)) {
            taken += GTK_IS_EDITABLE(c) ? 0 : kg_measure(c, ACROSS, -1, TRUE);
            count++;
        }
    taken += MAX(count - 1, 0) * gap;
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next) {
        if (!gtk_widget_should_layout(c))
            continue;
        if (GTK_IS_PROGRESS_BAR(c)) {
            int h = kg_measure(c, DOWN, width, TRUE);
            kg_put_at(c, 0, height - h, width, h);
            continue;
        }
        gboolean text = GTK_IS_EDITABLE(c);
        int cw = text ? MAX(width - taken, 0) : kg_measure(c, ACROSS, -1, TRUE), ch = height;
        kg_put_at(c, x, (height - ch) / 2, cw, ch);
        x += cw + gap;
    }
}
static gboolean text_focus(GtkText *inner) {
    return gtk_widget_grab_focus(GTK_WIDGET(inner));
}
static void inner_activated(GtkText *t, GtkWidget *w) {
    g_signal_emit_by_name(w, "activate");
}
static GtkWidget *inner_text(GtkWidget *w) {
    GtkWidget *t = gtk_text_new();
    gtk_widget_set_parent(t, w);
    g_signal_connect(t, "activate", G_CALLBACK(inner_activated), w);
    return t;
}
static void row_class(GtkWidgetClass *c, const char *name) {
    c->measure = row_measure;
    c->size_allocate = row_allocate;
    gtk_widget_class_set_css_name(c, name);
}
/* Same names there as here */
static void hand_down(GObject *from, GtkWidget *to, const char *name) {
    GParamSpec *p = g_object_class_find_property(G_OBJECT_GET_CLASS(from), name);
    GValue v = G_VALUE_INIT;
    if (!p || !g_object_class_find_property(G_OBJECT_GET_CLASS(to), name))
        return;
    g_value_init(&v, p->value_type);
    g_object_get_property(from, name, &v);
    g_object_set_property(G_OBJECT(to), name, &v);
    g_value_unset(&v);
}

/* ---- GtkEntry ---- */

#define E(e) GTK_ENTRY_P(e)

static GtkEditable *entry_delegate(GtkEditable *e) {
    return GTK_EDITABLE(E(e)->inner);
}
void gtk_entry__editable(GtkEditableInterface *c) {
    c->get_delegate = entry_delegate;
}
GtkEntryBuffer *gtk_entry_get_buffer(GtkEntry *e) {
    return gtk_text_get_buffer(GTK_TEXT(E(e)->inner));
}
void gtk_entry_set_buffer(GtkEntry *e, GtkEntryBuffer *b) {
    gtk_text_set_buffer(GTK_TEXT(E(e)->inner), b);
    g_object_notify(G_OBJECT(e), "buffer");
}
guint16 gtk_entry_get_text_length(GtkEntry *e) {
    return gtk_text_get_text_length(GTK_TEXT(E(e)->inner));
}
gunichar gtk_entry_get_invisible_char(GtkEntry *e) {
    return gtk_text_get_invisible_char(GTK_TEXT(E(e)->inner));
}
void gtk_entry_set_invisible_char(GtkEntry *e, gunichar c) {
    gtk_text_set_invisible_char(GTK_TEXT(E(e)->inner), c);
}
void gtk_entry_unset_invisible_char(GtkEntry *e) {
    gtk_text_unset_invisible_char(GTK_TEXT(E(e)->inner));
}
float gtk_entry_get_alignment(GtkEntry *e) {
    return gtk_editable_get_alignment(GTK_EDITABLE(e));
}
void gtk_entry_set_alignment(GtkEntry *e, float x) {
    gtk_editable_set_alignment(GTK_EDITABLE(e), x);
}
void gtk_entry_reset_im_context(GtkEntry *e) {}
gboolean gtk_entry_grab_focus_without_selecting(GtkEntry *e) {
    return gtk_text_grab_focus_without_selecting(GTK_TEXT(E(e)->inner));
}

static void icon_event(GtkGestureClick *g, int n, double x, double y, GtkEntry *e) {
    GtkWidget *w = gtk_event_controller_get_widget(GTK_EVENT_CONTROLLER(g));
    int at = w == E(e)->icons[1];
    if (at ? !E(e)->secondary_icon_activatable : !E(e)->primary_icon_activatable)
        return;
    gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
    gboolean down = g_object_get_data(G_OBJECT(w), "kg-down") != NULL;
    g_object_set_data(G_OBJECT(w), "kg-down", GINT_TO_POINTER(!down));
    g_signal_emit_by_name(e, down ? "icon-release" : "icon-press", at);
}
static GtkWidget *entry_icon(GtkEntry *e, int at, gboolean make) {
    if (E(e)->icons[at] || !make)
        return E(e)->icons[at];
    GtkWidget *w = E(e)->icons[at] = gtk_image_new();
    gtk_widget_add_css_class(w, at ? "right" : "left");
    gtk_widget_insert_before(w, GTK_WIDGET(e), at ? NULL : E(e)->inner);
    GtkGesture *g = gtk_gesture_click_new();
    g_signal_connect(g, "pressed", G_CALLBACK(icon_event), e);
    g_signal_connect(g, "released", G_CALLBACK(icon_event), e);
    gtk_widget_add_controller(w, GTK_EVENT_CONTROLLER(g));
    gtk_widget_set_cursor_from_name(w, "default");
    return w;
}
static void emoji_icon(GtkEntry *e, GtkEntryIconPosition at, gpointer data) {
    if (at == GTK_ENTRY_ICON_SECONDARY)
        g_signal_emit_by_name(E(e)->inner, "insert-emoji");
}
static void show_icon(GtkEntry *e, int at) {
    GtkWidget *w = E(e)->icons[at];
    if (w)
        gtk_widget_set_visible(w, gtk_image_get_storage_type(GTK_IMAGE(w)) != GTK_IMAGE_EMPTY);
    g_object_notify(G_OBJECT(e), at ? "secondary-icon-storage-type" : "primary-icon-storage-type");
}
void gtk_entry_set_icon_from_icon_name(GtkEntry *e, GtkEntryIconPosition at, const char *name) {
    GtkWidget *w = entry_icon(e, at, name != NULL);
    if (w)
        gtk_image_set_from_icon_name(GTK_IMAGE(w), name);
    show_icon(e, at);
}
void gtk_entry_set_icon_from_gicon(GtkEntry *e, GtkEntryIconPosition at, GIcon *icon) {
    GtkWidget *w = entry_icon(e, at, icon != NULL);
    if (w)
        gtk_image_set_from_gicon(GTK_IMAGE(w), icon);
    show_icon(e, at);
}
void gtk_entry_set_icon_from_paintable(GtkEntry *e, GtkEntryIconPosition at, GdkPaintable *p) {
    GtkWidget *w = entry_icon(e, at, p != NULL);
    if (w)
        gtk_image_set_from_paintable(GTK_IMAGE(w), p);
    show_icon(e, at);
}
#define FROM_IMAGE(type, name, otherwise) \
    type gtk_entry_get_icon_##name(GtkEntry *e, GtkEntryIconPosition at) { \
        return E(e)->icons[at] ? gtk_image_get_##name(GTK_IMAGE(E(e)->icons[at])) : otherwise; \
    }
FROM_IMAGE(GtkImageType, storage_type, GTK_IMAGE_EMPTY)
FROM_IMAGE(GIcon *, gicon, NULL)
FROM_IMAGE(GdkPaintable *, paintable, NULL)
const char *gtk_entry_get_icon_name(GtkEntry *e, GtkEntryIconPosition at) {
    return E(e)->icons[at] ? gtk_image_get_icon_name(GTK_IMAGE(E(e)->icons[at])) : NULL;
}
void gtk_entry_set_icon_activatable(GtkEntry *e, GtkEntryIconPosition at, gboolean on) {
    if (at)
        gtk_entry__put_secondary_icon_activatable(e, on);
    else
        gtk_entry__put_primary_icon_activatable(e, on);
}
gboolean gtk_entry_get_icon_activatable(GtkEntry *e, GtkEntryIconPosition at) {
    return at ? E(e)->secondary_icon_activatable : E(e)->primary_icon_activatable;
}
void gtk_entry_set_icon_sensitive(GtkEntry *e, GtkEntryIconPosition at, gboolean on) {
    if (at)
        gtk_entry__put_secondary_icon_sensitive(e, on);
    else
        gtk_entry__put_primary_icon_sensitive(e, on);
}
gboolean gtk_entry_get_icon_sensitive(GtkEntry *e, GtkEntryIconPosition at) {
    return at ? E(e)->secondary_icon_sensitive : E(e)->primary_icon_sensitive;
}
void gtk_entry_set_icon_tooltip_text(GtkEntry *e, GtkEntryIconPosition at, const char *s) {
    if (entry_icon(e, at, s != NULL))
        gtk_widget_set_tooltip_text(E(e)->icons[at], s);
}
void gtk_entry_set_icon_tooltip_markup(GtkEntry *e, GtkEntryIconPosition at, const char *s) {
    if (entry_icon(e, at, s != NULL))
        gtk_widget_set_tooltip_markup(E(e)->icons[at], s);
}
char *gtk_entry_get_icon_tooltip_text(GtkEntry *e, GtkEntryIconPosition at) {
    return E(e)->icons[at] ? g_strdup(gtk_widget_get_tooltip_text(E(e)->icons[at])) : NULL;
}
char *gtk_entry_get_icon_tooltip_markup(GtkEntry *e, GtkEntryIconPosition at) {
    return E(e)->icons[at] ? g_strdup(gtk_widget_get_tooltip_markup(E(e)->icons[at])) : NULL;
}
void gtk_entry_set_icon_drag_source(GtkEntry *e, GtkEntryIconPosition at, GdkContentProvider *p, GdkDragAction a) {}
int gtk_entry_get_current_icon_drag_source(GtkEntry *e) {
    return -1;
}
void gtk_entry_get_icon_area(GtkEntry *e, GtkEntryIconPosition at, GdkRectangle *r) {
    graphene_rect_t b;
    *r = (GdkRectangle) {0};
    if (E(e)->icons[at] && gtk_widget_compute_bounds(E(e)->icons[at], GTK_WIDGET(e), &b))
        *r = (GdkRectangle) {b.origin.x, b.origin.y, b.size.width, b.size.height};
}
int gtk_entry_get_icon_at_pos(GtkEntry *e, int x, int y) {
    for (int i = 0; i < 2; i++) {
        GdkRectangle r;
        gtk_entry_get_icon_area(e, i, &r);
        if (gdk_rectangle_contains_point(&r, x, y))
            return i;
    }
    return -1;
}
static GtkProgressBar *entry_progress(GtkEntry *e) {
    if (!E(e)->progress) {
        E(e)->progress = g_object_new(GTK_TYPE_PROGRESS_BAR, "css-name", "progress", "can-target", FALSE, NULL);
        gtk_widget_set_parent(E(e)->progress, GTK_WIDGET(e));
    }
    return GTK_PROGRESS_BAR(E(e)->progress);
}
void gtk_entry_progress_pulse(GtkEntry *e) {
    gtk_progress_bar_pulse(entry_progress(e));
}
void gtk_entry__changed(GtkEntry *e, int prop) {
    switch (prop) {
        case P_GTK_ENTRY_COMPLETION:
            if (E(e)->completes)
                kg_completion_entry(E(e)->completes, NULL);
            E(e)->completes = E(e)->completion;
            if (E(e)->completes)
                kg_completion_entry(E(e)->completes, GTK_WIDGET(e));
            break;
        case P_GTK_ENTRY_HAS_FRAME:
            kg_class_if(GTK_WIDGET(e), "flat", !E(e)->has_frame);
            break;
        case P_GTK_ENTRY_PROGRESS_FRACTION:
            gtk_progress_bar_set_fraction(entry_progress(e), E(e)->progress_fraction);
            gtk_widget_set_visible(E(e)->progress, E(e)->progress_fraction > 0);
            break;
        case P_GTK_ENTRY_PROGRESS_PULSE_STEP:
            gtk_progress_bar_set_pulse_step(entry_progress(e), E(e)->progress_pulse_step);
            break;
        case P_GTK_ENTRY_PRIMARY_ICON_NAME:
            gtk_entry_set_icon_from_icon_name(e, 0, E(e)->primary_icon_name);
            break;
        case P_GTK_ENTRY_SECONDARY_ICON_NAME:
            gtk_entry_set_icon_from_icon_name(e, 1, E(e)->secondary_icon_name);
            break;
        case P_GTK_ENTRY_PRIMARY_ICON_GICON:
            gtk_entry_set_icon_from_gicon(e, 0, E(e)->primary_icon_gicon);
            break;
        case P_GTK_ENTRY_SECONDARY_ICON_GICON:
            gtk_entry_set_icon_from_gicon(e, 1, E(e)->secondary_icon_gicon);
            break;
        case P_GTK_ENTRY_PRIMARY_ICON_PAINTABLE:
            gtk_entry_set_icon_from_paintable(e, 0, E(e)->primary_icon_paintable);
            break;
        case P_GTK_ENTRY_SECONDARY_ICON_PAINTABLE:
            gtk_entry_set_icon_from_paintable(e, 1, E(e)->secondary_icon_paintable);
            break;
        case P_GTK_ENTRY_PRIMARY_ICON_TOOLTIP_TEXT:
            gtk_entry_set_icon_tooltip_text(e, 0, E(e)->primary_icon_tooltip_text);
            break;
        case P_GTK_ENTRY_SECONDARY_ICON_TOOLTIP_TEXT:
            gtk_entry_set_icon_tooltip_text(e, 1, E(e)->secondary_icon_tooltip_text);
            break;
        case P_GTK_ENTRY_PRIMARY_ICON_SENSITIVE:
        case P_GTK_ENTRY_SECONDARY_ICON_SENSITIVE:
            for (int i = 0; i < 2; i++)
                if (E(e)->icons[i])
                    gtk_widget_set_sensitive(E(e)->icons[i], gtk_entry_get_icon_sensitive(e, i));
            break;
        case P_GTK_ENTRY_PRIMARY_ICON_ACTIVATABLE:
        case P_GTK_ENTRY_SECONDARY_ICON_ACTIVATABLE:
            break;
        case P_GTK_ENTRY_SHOW_EMOJI_ICON:
            g_signal_handlers_disconnect_by_func(e, emoji_icon, NULL);
            if (E(e)->show_emoji_icon)
                g_signal_connect(e, "icon-release", G_CALLBACK(emoji_icon), NULL);
            gtk_entry_set_icon_from_icon_name(e, 1, E(e)->show_emoji_icon ? "face-smile-symbolic" : NULL);
            gtk_entry_set_icon_tooltip_text(e, 1, E(e)->show_emoji_icon ? _("Insert Emoji") : NULL);
            break;
        default:
            hand_down(G_OBJECT(e), E(e)->inner, gtk_entry__props[prop]->name);
    }
}
static gboolean entry_grab(GtkWidget *w) {
    return text_focus(GTK_TEXT(E(w)->inner));
}
static gboolean entry_mnemonic(GtkWidget *w, gboolean cycling) {
    return gtk_widget_grab_focus(w);
}
void gtk_entry__class_init(GtkEntryClass *o) {
    GtkWidgetClass *c = GTK_WIDGET_CLASS(o);
    row_class(c, "entry");
    c->grab_focus = entry_grab;
    c->mnemonic_activate = entry_mnemonic;
}
void gtk_entry__init(GtkEntry *e) {
    E(e)->inner = inner_text(GTK_WIDGET(e));
    gtk_editable_init_delegate(GTK_EDITABLE(e));
}
GtkWidget *gtk_entry_new_with_buffer(GtkEntryBuffer *b) {
    GtkWidget *w = gtk_entry_new();
    gtk_entry_set_buffer(GTK_ENTRY(w), b);
    return w;
}

/* ---- GtkPasswordEntry ---- */

#define P(p) GTK_PASSWORD_ENTRY_P(p)

static GtkEditable *password_delegate(GtkEditable *e) {
    return GTK_EDITABLE(P(e)->inner);
}
void gtk_password_entry__editable(GtkEditableInterface *c) {
    c->get_delegate = password_delegate;
}
static void peek_changed(GtkPasswordEntry *p) {
    gboolean seen = gtk_text_get_visibility(GTK_TEXT(P(p)->inner));
    gtk_image_set_from_icon_name(GTK_IMAGE(P(p)->peek), seen ? "view-conceal-symbolic" : "view-reveal-symbolic");
    gtk_widget_set_tooltip_text(P(p)->peek, seen ? "Hide Text" : "Show Text");
}
static void peek_pressed(GtkGestureClick *g, int n, double x, double y, GtkPasswordEntry *p) {
    GtkText *t = GTK_TEXT(P(p)->inner);
    gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
    gtk_text_set_visibility(t, !gtk_text_get_visibility(t));
    peek_changed(p);
}
void gtk_password_entry__changed(GtkPasswordEntry *p, int prop) {
    if (prop == P_GTK_PASSWORD_ENTRY_SHOW_PEEK_ICON) {
        if (P(p)->show_peek_icon && !P(p)->peek) {
            P(p)->peek = gtk_image_new();
            GtkGesture *g = gtk_gesture_click_new();
            g_signal_connect(g, "released", G_CALLBACK(peek_pressed), p);
            gtk_widget_add_controller(P(p)->peek, GTK_EVENT_CONTROLLER(g));
            gtk_widget_set_cursor_from_name(P(p)->peek, "pointer");
            gtk_widget_set_parent(P(p)->peek, GTK_WIDGET(p));
            peek_changed(p);
        }
        if (P(p)->peek)
            gtk_widget_set_visible(P(p)->peek, P(p)->show_peek_icon);
        return;
    }
    hand_down(G_OBJECT(p), P(p)->inner, gtk_password_entry__props[prop]->name);
}
static gboolean password_grab(GtkWidget *w) {
    return text_focus(GTK_TEXT(P(w)->inner));
}
void gtk_password_entry__class_init(GtkWidgetClass *c) {
    row_class(c, "entry");
    c->grab_focus = password_grab;
    c->mnemonic_activate = entry_mnemonic;
}
static void caps_lock(GObject *o, GParamSpec *s, GtkPasswordEntry *p) {
    GdkDevice *k = kg_keyboard();
    gtk_widget_set_visible(P(p)->caps, k && gdk_device_get_caps_lock_state(k) && gtk_widget_has_focus(P(p)->inner));
}
void gtk_password_entry__init(GtkPasswordEntry *p) {
    P(p)->inner = inner_text(GTK_WIDGET(p));
    GtkEntryBuffer *b = gtk_password_entry_buffer_new();
    gtk_text_set_buffer(GTK_TEXT(P(p)->inner), b);
    g_object_unref(b);
    gtk_text_set_visibility(GTK_TEXT(P(p)->inner), FALSE);
    P(p)->caps = gtk_image_new_from_icon_name("caps-lock-symbolic");
    gtk_widget_set_tooltip_text(P(p)->caps, "Caps Lock is on");
    gtk_widget_add_css_class(P(p)->caps, "caps-lock-indicator");
    gtk_widget_set_visible(P(p)->caps, FALSE);
    gtk_widget_set_parent(P(p)->caps, GTK_WIDGET(p));
    if (kg_keyboard())
        g_signal_connect_object(kg_keyboard(), "notify::caps-lock-state", G_CALLBACK(caps_lock), p, 0);
    gtk_widget_add_css_class(GTK_WIDGET(p), "password");
    gtk_editable_init_delegate(GTK_EDITABLE(p));
}

/* ---- GtkSearchEntry ---- */

#define S(s) GTK_SEARCH_ENTRY_P(s)

static GtkEditable *search_delegate(GtkEditable *e) {
    return GTK_EDITABLE(S(e)->inner);
}
void gtk_search_entry__editable(GtkEditableInterface *c) {
    c->get_delegate = search_delegate;
}
static gboolean search_now(gpointer data) {
    S(data)->later = 0;
    g_signal_emit_by_name(data, "search-changed");
    return G_SOURCE_REMOVE;
}
static void search_changed(GtkText *t, GtkSearchEntry *s) {
    gboolean any = *gtk_editable_get_text(GTK_EDITABLE(t));
    gtk_widget_set_visible(S(s)->clear, any);
    g_clear_handle_id(&S(s)->later, g_source_remove);
    if (any && S(s)->search_delay)
        S(s)->later = g_timeout_add(S(s)->search_delay, search_now, s);
    else
        search_now(s);
}
static void search_clear(GtkGestureClick *g, int n, double x, double y, GtkSearchEntry *s) {
    gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
    gtk_editable_set_text(GTK_EDITABLE(S(s)->inner), "");
    gtk_widget_grab_focus(S(s)->inner);
}
static gboolean captured(GtkEventControllerKey *c, guint key, guint code, GdkModifierType m, GtkSearchEntry *s) {
    const char *text = kg_event_text(gtk_event_controller_get_current_event(GTK_EVENT_CONTROLLER(c)));
    if (gtk_widget_has_focus(S(s)->inner) || !text || !*text || *text == ' ' ||
        g_unichar_iscntrl(g_utf8_get_char(text)) || m & (GDK_CONTROL_MASK | GDK_ALT_MASK | GDK_SUPER_MASK))
        return FALSE;
    char *copy = g_strdup(text);
    g_signal_emit_by_name(s, "search-started");
    gtk_text_grab_focus_without_selecting(GTK_TEXT(S(s)->inner));
    put_selection(GTK_TEXT(S(s)->inner), -1, -1, TRUE);
    type(GTK_TEXT(S(s)->inner), copy);
    g_free(copy);
    return TRUE;
}
void gtk_search_entry_set_key_capture_widget(GtkSearchEntry *s, GtkWidget *w) {
    if (S(s)->capture) {
        gtk_widget_remove_controller(S(s)->capture, S(s)->keys);
        g_object_remove_weak_pointer(G_OBJECT(S(s)->capture), (gpointer *) &S(s)->capture);
    }
    S(s)->capture = w;
    if (!w)
        return;
    g_object_add_weak_pointer(G_OBJECT(w), (gpointer *) &S(s)->capture);
    S(s)->keys = gtk_event_controller_key_new();
    g_signal_connect_object(S(s)->keys, "key-pressed", G_CALLBACK(captured), s, 0);
    gtk_widget_add_controller(w, S(s)->keys);
}
GtkWidget *gtk_search_entry_get_key_capture_widget(GtkSearchEntry *s) {
    return S(s)->capture;
}
void gtk_search_entry__changed(GtkSearchEntry *s, int prop) {
    if (prop != P_GTK_SEARCH_ENTRY_SEARCH_DELAY)
        hand_down(G_OBJECT(s), S(s)->inner, gtk_search_entry__props[prop]->name);
}
static gboolean search_grab(GtkWidget *w) {
    return text_focus(GTK_TEXT(S(w)->inner));
}
void gtk_search_entry__class_init(GtkWidgetClass *c) {
    row_class(c, "entry");
    c->grab_focus = search_grab;
    c->mnemonic_activate = entry_mnemonic;
    gtk_widget_class_add_binding_signal(c, GDK_KEY_g, GDK_CONTROL_MASK, "next-match", NULL);
    gtk_widget_class_add_binding_signal(c, GDK_KEY_g, GDK_CONTROL_MASK | GDK_SHIFT_MASK, "previous-match", NULL);
    gtk_widget_class_add_binding_signal(c, GDK_KEY_Escape, 0, "stop-search", NULL);
}
void gtk_search_entry__init(GtkSearchEntry *s) {
    GtkWidget *me = GTK_WIDGET(s);
    S(s)->icon = gtk_image_new_from_icon_name("system-search-symbolic");
    gtk_widget_set_parent(S(s)->icon, me);
    S(s)->inner = inner_text(me);
    S(s)->clear = gtk_image_new_from_icon_name("edit-clear-symbolic");
    gtk_widget_set_visible(S(s)->clear, FALSE);
    gtk_widget_set_tooltip_text(S(s)->clear, "Clear Entry");
    gtk_widget_set_parent(S(s)->clear, me);
    GtkGesture *g = gtk_gesture_click_new();
    g_signal_connect(g, "released", G_CALLBACK(search_clear), s);
    gtk_widget_add_controller(S(s)->clear, GTK_EVENT_CONTROLLER(g));
    gtk_widget_add_css_class(me, "search");
    gtk_editable_init_delegate(GTK_EDITABLE(s));
    g_signal_connect(S(s)->inner, "changed", G_CALLBACK(search_changed), s);
}
void gtk_search_entry__finalize(GtkSearchEntry *s) {
    g_clear_handle_id(&S(s)->later, g_source_remove);
    if (S(s)->capture)
        g_object_remove_weak_pointer(G_OBJECT(S(s)->capture), (gpointer *) &S(s)->capture);
}

/* ---- GtkSpinButton ---- */

#define N(s) GTK_SPIN_BUTTON_P(s)
#define A(a) GTK_ADJUSTMENT_P(a)

static GtkEditable *spin_delegate(GtkEditable *e) {
    return GTK_EDITABLE(N(e)->inner);
}
void gtk_spin_button__editable(GtkEditableInterface *c) {
    c->get_delegate = spin_delegate;
}
static void spin_show(GtkSpinButton *s) {
    gboolean done = FALSE;
    if (N(s)->showing)
        return;
    N(s)->showing = TRUE;
    g_signal_emit_by_name(s, "output", &done);
    if (!done) {
        char *t = g_strdup_printf("%0.*f", N(s)->digits, A(N(s)->adjustment)->value);
        if (strcmp(t, gtk_editable_get_text(GTK_EDITABLE(s))))
            gtk_editable_set_text(GTK_EDITABLE(s), t);
        g_free(t);
    }
    N(s)->showing = FALSE;
    GtkAdjustment *a = N(s)->adjustment;
    gboolean edits = gtk_editable_get_editable(GTK_EDITABLE(s));
    gtk_widget_set_sensitive(N(s)->up, edits && (N(s)->wrap || A(a)->value < A(a)->upper - A(a)->page_size));
    gtk_widget_set_sensitive(N(s)->down, edits && (N(s)->wrap || A(a)->value > A(a)->lower));
}
static void spin_moved(GtkAdjustment *a, GtkSpinButton *s) {
    spin_show(s);
    if (N(s)->value != A(a)->value) {
        N(s)->value = A(a)->value;
        g_signal_emit_by_name(s, "value-changed");
        g_object_notify(G_OBJECT(s), "value");
    }
}
static void spin_width(GtkSpinButton *s) {
    int now = gtk_editable_get_width_chars(GTK_EDITABLE(N(s)->inner));
    if (now >= 0 && now != N(s)->chars)
        return; /* the app said how wide */
    char a[400], b[400];
    g_snprintf(a, sizeof a, "%.*f", N(s)->digits, A(N(s)->adjustment)->lower);
    g_snprintf(b, sizeof b, "%.*f", N(s)->digits, A(N(s)->adjustment)->upper);
    int n = MIN(MAX(strlen(a), strlen(b)), 10);
    N(s)->chars = n;
    gtk_editable_set_width_chars(GTK_EDITABLE(N(s)->inner), n);
}
static void spin_limits(GtkAdjustment *a, GtkSpinButton *s) {
    spin_width(s);
    spin_moved(a, s);
}
static void spin_leave(GtkSpinButton *s) {
    for (int i = 0; i < 2; i++)
        if (N(s)->ids[i])
            g_signal_handler_disconnect(N(s)->adjustment, N(s)->ids[i]);
    N(s)->ids[0] = N(s)->ids[1] = 0;
}
void gtk_spin_button_set_adjustment(GtkSpinButton *s, GtkAdjustment *a) {
    if (a && a == N(s)->adjustment)
        return;
    spin_leave(s);
    a = g_object_ref_sink(a ? a : gtk_adjustment_new(0, 0, 0, 0, 0, 0));
    gtk_spin_button__put_adjustment(s, a);
    g_object_unref(a);
    N(s)->ids[0] = g_signal_connect(a, "changed", G_CALLBACK(spin_limits), s);
    N(s)->ids[1] = g_signal_connect(a, "value-changed", G_CALLBACK(spin_moved), s);
    N(s)->value = A(a)->value;
    spin_limits(a, s);
}
static double snapped(GtkSpinButton *s, double v) {
    double step = A(N(s)->adjustment)->step_increment, low = A(N(s)->adjustment)->lower;
    return step ? low + round((v - low) / step) * step : v;
}
void gtk_spin_button_update(GtkSpinButton *s) {
    double v = 0;
    int got = 0;
    g_signal_emit_by_name(s, "input", &v, &got);
    if (!got) {
        char *end;
        const char *t = gtk_editable_get_text(GTK_EDITABLE(s));
        v = g_strtod(t, &end);
        if (end == t || *end)
            v = A(N(s)->adjustment)->value;
    } else if (got == GTK_INPUT_ERROR) {
        v = A(N(s)->adjustment)->value;
    }
    if (N(s)->snap_to_ticks)
        v = snapped(s, v);
    if (N(s)->digits <= 10)
        v = round(v * pow(10, N(s)->digits)) / pow(10, N(s)->digits);
    gtk_adjustment_set_value(N(s)->adjustment, v);
    spin_show(s);
}
double gtk_spin_button_get_value(GtkSpinButton *s) {
    return N(s)->adjustment ? A(N(s)->adjustment)->value : 0;
}
int gtk_spin_button_get_value_as_int(GtkSpinButton *s) {
    return round(gtk_spin_button_get_value(s));
}
void gtk_spin_button_set_value(GtkSpinButton *s, double v) {
    if (fabs(v - A(N(s)->adjustment)->value) > 1e-10)
        gtk_adjustment_set_value(N(s)->adjustment, v);
    else
        spin_show(s);
}
static void spin_by(GtkSpinButton *s, double by) {
    GtkAdjustment *a = N(s)->adjustment;
    double v = A(a)->value, low = A(a)->lower, high = A(a)->upper - A(a)->page_size;
    if (N(s)->wrap && ((by > 0 && v >= high) || (by < 0 && v <= low))) {
        gtk_adjustment_set_value(a, by > 0 ? low : high);
        g_signal_emit_by_name(s, "wrapped");
        return;
    }
    gtk_adjustment_set_value(a, N(s)->snap_to_ticks ? snapped(s, v + by) : v + by);
}
void gtk_spin_button_spin(GtkSpinButton *s, GtkSpinType how, double by) {
    GtkAdjustment *a = N(s)->adjustment;
    switch (how) {
        case GTK_SPIN_STEP_FORWARD:
            spin_by(s, by ? by : A(a)->step_increment);
            break;
        case GTK_SPIN_STEP_BACKWARD:
            spin_by(s, -(by ? by : A(a)->step_increment));
            break;
        case GTK_SPIN_PAGE_FORWARD:
            spin_by(s, A(a)->page_increment);
            break;
        case GTK_SPIN_PAGE_BACKWARD:
            spin_by(s, -A(a)->page_increment);
            break;
        case GTK_SPIN_HOME:
            spin_by(s, A(a)->lower - A(a)->value);
            break;
        case GTK_SPIN_END:
            spin_by(s, A(a)->upper - A(a)->page_size - A(a)->value);
            break;
        case GTK_SPIN_USER_DEFINED:
            spin_by(s, by);
            break;
    }
}
void gtk_spin_button_set_increments(GtkSpinButton *s, double step, double page) {
    GtkAdjustment *a = N(s)->adjustment;
    gtk_adjustment_configure(a, A(a)->value, A(a)->lower, A(a)->upper, step, page, A(a)->page_size);
}
void gtk_spin_button_get_increments(GtkSpinButton *s, double *step, double *page) {
    if (step)
        *step = A(N(s)->adjustment)->step_increment;
    if (page)
        *page = A(N(s)->adjustment)->page_increment;
}
void gtk_spin_button_set_range(GtkSpinButton *s, double low, double high) {
    GtkAdjustment *a = N(s)->adjustment;
    gtk_adjustment_configure(a, CLAMP(A(a)->value, low, high), low, high, A(a)->step_increment, A(a)->page_increment,
                             A(a)->page_size);
}
void gtk_spin_button_get_range(GtkSpinButton *s, double *low, double *high) {
    if (low)
        *low = A(N(s)->adjustment)->lower;
    if (high)
        *high = A(N(s)->adjustment)->upper;
}
void gtk_spin_button_configure(GtkSpinButton *s, GtkAdjustment *a, double climb, guint digits) {
    if (a)
        gtk_spin_button_set_adjustment(s, a);
    gtk_spin_button_set_digits(s, digits);
    gtk_spin_button_set_climb_rate(s, climb);
}
GtkWidget *gtk_spin_button_new(GtkAdjustment *a, double climb, guint digits) {
    GtkWidget *w = g_object_new(GTK_TYPE_SPIN_BUTTON, NULL);
    gtk_spin_button_configure(GTK_SPIN_BUTTON(w), a, climb, digits);
    return w;
}
GtkWidget *gtk_spin_button_new_with_range(double low, double high, double step) {
    int digits = fabs(step) >= 1 || step == 0 ? 0 : MIN(abs((int) floor(log10(fabs(step)))), 20);
    return gtk_spin_button_new(gtk_adjustment_new(low, low, high, step, 10 * step, 0), step, digits);
}
static gboolean spin_again(gpointer data) {
    GtkSpinButton *s = data;
    N(s)->repeat = g_timeout_add(60, spin_again, s);
    if (N(s)->climb_rate > 0)
        N(s)->by += N(s)->climb_rate / 20 * A(N(s)->adjustment)->step_increment;
    spin_by(s, N(s)->held == N(s)->up ? N(s)->by : -N(s)->by);
    return G_SOURCE_REMOVE;
}
static void spin_stop(GtkSpinButton *s) {
    g_clear_handle_id(&N(s)->repeat, g_source_remove);
    N(s)->held = NULL;
}
static void spin_pressed(GtkGestureClick *g, int n, double x, double y, GtkSpinButton *s) {
    GtkWidget *w = gtk_event_controller_get_widget(GTK_EVENT_CONTROLLER(g));
    gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
    gtk_widget_grab_focus(N(s)->inner);
    gtk_spin_button_update(s);
    spin_stop(s);
    N(s)->held = w;
    N(s)->by = A(N(s)->adjustment)->step_increment;
    spin_by(s, w == N(s)->up ? N(s)->by : -N(s)->by);
    N(s)->repeat = g_timeout_add(400, spin_again, s);
}
static void spin_released(GtkGestureClick *g, int n, double x, double y, GtkSpinButton *s) {
    spin_stop(s);
}
static gboolean spin_wheel(GtkEventControllerScroll *c, double dx, double dy, GtkSpinButton *s) {
    if (!dy)
        return FALSE;
    spin_by(s, -dy * A(N(s)->adjustment)->step_increment);
    return TRUE;
}
static gboolean spin_key(GtkEventControllerKey *c, guint symbol, guint code, GdkModifierType m, GtkSpinButton *s) {
    int key = kg_event_key(gtk_event_controller_get_current_event(GTK_EVENT_CONTROLLER(c)));
    if (!gtk_editable_get_editable(GTK_EDITABLE(s)))
        return FALSE;
    if (key == KN_KEY_UP || key == KN_KEY_DOWN || key == KN_KEY_PAGE_UP || key == KN_KEY_PAGE_DOWN) {
        gtk_spin_button_update(s);
        gtk_spin_button_spin(s, key == KN_KEY_UP ? GTK_SPIN_STEP_FORWARD : key == KN_KEY_DOWN ? GTK_SPIN_STEP_BACKWARD
                                : key == KN_KEY_PAGE_UP ? GTK_SPIN_PAGE_FORWARD : GTK_SPIN_PAGE_BACKWARD, 0);
        return TRUE;
    }
    if (key == KN_KEY_ENTER)
        gtk_spin_button_update(s);
    return FALSE;
}
static void spin_insert(GtkEditable *t, const char *s, int n, int *at, GtkSpinButton *self) {
    if (!N(self)->numeric || N(self)->showing)
        return;
    for (int i = 0; i < n; i++)
        if (!g_ascii_isdigit(s[i]) && !(s[i] == '-' && A(N(self)->adjustment)->lower < 0) && s[i] != '+' &&
            !((s[i] == '.' || s[i] == ',') && N(self)->digits)) {
            g_signal_stop_emission_by_name(t, "insert-text");
            gtk_widget_error_bell(GTK_WIDGET(self));
            return;
        }
}
static void spin_focus(GtkText *t, GParamSpec *p, GtkSpinButton *s) {
    if (!gtk_widget_has_focus(GTK_WIDGET(t)) && N(s)->adjustment)
        gtk_spin_button_update(s);
}
static void spin_measure(GtkWidget *w, GtkOrientation o, int f, int *min, int *nat, int *mb, int *nb) {
    if (N(w)->orientation == ACROSS) {
        row_measure(w, o, f, min, nat, mb, nb);
        return;
    }
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next) {
        int a, b;
        gtk_widget_measure(c, o, -1, &a, &b, NULL, NULL);
        *min = o == ACROSS ? MAX(*min, a) : *min + a;
        *nat = o == ACROSS ? MAX(*nat, b) : *nat + b;
    }
    if (o == DOWN)
        *min += 2 * kg_css(w)->gap[1], *nat += 2 * kg_css(w)->gap[1];
}
static void spin_allocate(GtkWidget *w, int width, int height, int baseline) {
    if (N(w)->orientation == ACROSS) {
        /* The same width for the text, whatever is on the buttons */
        int a = kg_measure(N(w)->down, ACROSS, -1, TRUE), b = kg_measure(N(w)->up, ACROSS, -1, TRUE);
        int gap = kg_css(w)->gap[0];
        kg_put_at(N(w)->inner, 0, 0, MAX(width - a - b - 2 * gap, 0), height);
        kg_put_at(N(w)->down, width - a - b - gap, 0, a, height);
        kg_put_at(N(w)->up, width - b, 0, b, height);
        return;
    }
    int up = kg_measure(N(w)->up, DOWN, -1, TRUE), down = kg_measure(N(w)->down, DOWN, -1, TRUE);
    int gap = kg_css(w)->gap[1];
    kg_put_at(N(w)->up, 0, 0, width, up);
    kg_put_at(N(w)->inner, 0, up + gap, width, MAX(height - up - down - 2 * gap, 0));
    kg_put_at(N(w)->down, 0, height - down, width, down);
}
void gtk_spin_button__changed(GtkSpinButton *s, int prop) {
    switch (prop) {
        case P_GTK_SPIN_BUTTON_VALUE: {
            double v = N(s)->value;
            N(s)->value = A(N(s)->adjustment)->value;
            gtk_spin_button_set_value(s, v);
            break;
        }
        case P_GTK_SPIN_BUTTON_DIGITS:
            spin_show(s);
            break;
        case P_GTK_SPIN_BUTTON_WRAP:
            spin_show(s);
            break;
        case P_GTK_SPIN_BUTTON_ORIENTATION:
            kg_orientation_class(GTK_WIDGET(s));
            gtk_editable_set_alignment(GTK_EDITABLE(N(s)->inner), N(s)->orientation == DOWN ? 0.5 : 0);
            gtk_widget_queue_resize(GTK_WIDGET(s));
            break;
        case P_GTK_SPIN_BUTTON_ACTIVATES_DEFAULT:
            hand_down(G_OBJECT(s), N(s)->inner, "activates-default");
            break;
    }
}
static gboolean spin_grab(GtkWidget *w) {
    return text_focus(GTK_TEXT(N(w)->inner));
}
static void spin_expand(GtkWidget *w, gboolean *h, gboolean *v) {
    *h = *v = FALSE;
}
static void spin_realize(GtkWidget *w) {
    GTK_WIDGET_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->realize(w);
    spin_show(GTK_SPIN_BUTTON(w)); /* somebody may listen to "output" now */
}
void gtk_spin_button__class_init(GtkWidgetClass *c) {
    c->measure = spin_measure;
    c->size_allocate = spin_allocate;
    c->grab_focus = spin_grab;
    c->realize = spin_realize;
    c->compute_expand = spin_expand;
    c->mnemonic_activate = entry_mnemonic;
    gtk_widget_class_set_css_name(c, "spinbutton");
}
static GtkWidget *spin_side(GtkSpinButton *s, const char *icon, const char *class) {
    GtkWidget *b = gtk_button_new_from_icon_name(icon);
    gtk_widget_add_css_class(b, class);
    gtk_widget_set_focusable(b, FALSE);
    GtkGesture *g = gtk_gesture_click_new();
    gtk_event_controller_set_propagation_phase(GTK_EVENT_CONTROLLER(g), GTK_PHASE_CAPTURE);
    g_signal_connect(g, "pressed", G_CALLBACK(spin_pressed), s);
    g_signal_connect(g, "released", G_CALLBACK(spin_released), s);
    g_signal_connect_swapped(g, "cancel", G_CALLBACK(spin_stop), s);
    gtk_widget_add_controller(b, GTK_EVENT_CONTROLLER(g));
    gtk_widget_set_parent(b, GTK_WIDGET(s));
    return b;
}
void gtk_spin_button__init(GtkSpinButton *s) {
    N(s)->inner = inner_text(GTK_WIDGET(s));
    gtk_widget_set_hexpand(N(s)->inner, TRUE);
    gtk_widget_set_vexpand(N(s)->inner, TRUE);
    N(s)->down = spin_side(s, "value-decrease-symbolic", "down");
    N(s)->up = spin_side(s, "value-increase-symbolic", "up");
    gtk_editable_init_delegate(GTK_EDITABLE(s));
    kg_orientation_class(GTK_WIDGET(s));
    GtkEventController *k = gtk_event_controller_key_new();
    gtk_event_controller_set_propagation_phase(k, GTK_PHASE_CAPTURE);
    g_signal_connect(k, "key-pressed", G_CALLBACK(spin_key), s);
    gtk_widget_add_controller(GTK_WIDGET(s), k);
    GtkEventController *w = gtk_event_controller_scroll_new(GTK_EVENT_CONTROLLER_SCROLL_VERTICAL |
                                                            GTK_EVENT_CONTROLLER_SCROLL_DISCRETE);
    g_signal_connect(w, "scroll", G_CALLBACK(spin_wheel), s);
    gtk_widget_add_controller(GTK_WIDGET(s), w);
    g_signal_connect(N(s)->inner, "insert-text", G_CALLBACK(spin_insert), s);
    g_signal_connect(N(s)->inner, "notify::has-focus", G_CALLBACK(spin_focus), s);
    gtk_spin_button_set_adjustment(s, NULL);
}
void gtk_spin_button__finalize(GtkSpinButton *s) {
    spin_stop(s);
    spin_leave(s);
}

/* ---- GtkEditableLabel ---- */

#define L(l) GTK_EDITABLE_LABEL_P(l)

static GtkEditable *label_delegate(GtkEditable *e) {
    return GTK_EDITABLE(L(e)->inner);
}
void gtk_editable_label__editable(GtkEditableInterface *c) {
    c->get_delegate = label_delegate;
}
void gtk_editable_label_start_editing(GtkEditableLabel *l) {
    gtk_editable_label__put_editing(l, TRUE);
}
void gtk_editable_label_stop_editing(GtkEditableLabel *l, gboolean keep) {
    if (!L(l)->editing)
        return;
    if (keep)
        gtk_label_set_text(GTK_LABEL(L(l)->label), gtk_editable_get_text(GTK_EDITABLE(L(l)->inner)));
    else
        gtk_editable_set_text(GTK_EDITABLE(L(l)->inner), gtk_label_get_text(GTK_LABEL(L(l)->label)));
    gtk_editable_label__put_editing(l, FALSE);
    if (gtk_widget_get_root(GTK_WIDGET(l)))
        gtk_widget_grab_focus(GTK_WIDGET(l));
}
void gtk_editable_label__changed(GtkEditableLabel *l, int prop) {
    if (prop != P_GTK_EDITABLE_LABEL_EDITING)
        return;
    gtk_stack_set_visible_child_name(GTK_STACK(L(l)->stack), L(l)->editing ? "entry" : "label");
    kg_class_if(GTK_WIDGET(l), "editing", L(l)->editing);
    if (L(l)->editing)
        gtk_widget_grab_focus(L(l)->inner);
}
static void label_text(GtkEditable *t, GtkEditableLabel *l) {
    if (!L(l)->editing)
        gtk_label_set_text(GTK_LABEL(L(l)->label), gtk_editable_get_text(t));
}
static void label_clicked(GtkGestureClick *g, int n, double x, double y, GtkEditableLabel *l) {
    if (!L(l)->editing && gtk_editable_get_editable(GTK_EDITABLE(l)) && gtk_widget_is_sensitive(GTK_WIDGET(l)))
        gtk_editable_label_start_editing(l);
}
static void label_done(GtkText *t, GtkEditableLabel *l) {
    gtk_editable_label_stop_editing(l, TRUE);
}
static gboolean label_key(GtkEventControllerKey *c, guint symbol, guint code, GdkModifierType m, GtkEditableLabel *l) {
    if (L(l)->editing && symbol == GDK_KEY_Escape)
        return gtk_editable_label_stop_editing(l, FALSE), TRUE;
    if (!L(l)->editing && (symbol == GDK_KEY_Return || symbol == GDK_KEY_KP_Enter) &&
        gtk_editable_get_editable(GTK_EDITABLE(l)))
        return gtk_editable_label_start_editing(l), TRUE;
    return FALSE;
}
static void label_focus(GtkText *t, GParamSpec *p, GtkEditableLabel *l) {
    if (L(l)->editing && !gtk_widget_is_focus(GTK_WIDGET(t)))
        gtk_editable_label_stop_editing(l, TRUE);
}
void gtk_editable_label__class_init(GtkEditableLabelClass *c) {
    gtk_widget_class_set_layout_manager_type(GTK_WIDGET_CLASS(c), GTK_TYPE_BIN_LAYOUT);
    gtk_widget_class_set_css_name(GTK_WIDGET_CLASS(c), "editablelabel");
}
void gtk_editable_label__init(GtkEditableLabel *l) {
    GtkWidget *me = GTK_WIDGET(l);
    gtk_widget_set_focusable(me, TRUE);
    L(l)->stack = gtk_stack_new();
    L(l)->label = gtk_label_new("");
    gtk_label_set_xalign(GTK_LABEL(L(l)->label), 0);
    gtk_label_set_ellipsize(GTK_LABEL(L(l)->label), PANGO_ELLIPSIZE_END);
    L(l)->inner = gtk_text_new();
    gtk_stack_add_named(GTK_STACK(L(l)->stack), L(l)->label, "label");
    gtk_stack_add_named(GTK_STACK(L(l)->stack), L(l)->inner, "entry");
    gtk_widget_set_parent(L(l)->stack, me);
    gtk_editable_init_delegate(GTK_EDITABLE(l));
    g_signal_connect(L(l)->inner, "changed", G_CALLBACK(label_text), l);
    g_signal_connect(L(l)->inner, "activate", G_CALLBACK(label_done), l);
    g_signal_connect(L(l)->inner, "notify::has-focus", G_CALLBACK(label_focus), l);
    GtkGesture *g = gtk_gesture_click_new();
    g_signal_connect(g, "released", G_CALLBACK(label_clicked), l);
    gtk_widget_add_controller(L(l)->label, GTK_EVENT_CONTROLLER(g));
    GtkEventController *k = gtk_event_controller_key_new();
    g_signal_connect(k, "key-pressed", G_CALLBACK(label_key), l);
    gtk_widget_add_controller(me, k);
}
GtkWidget *gtk_editable_label_new(const char *s) {
    GtkWidget *w = g_object_new(GTK_TYPE_EDITABLE_LABEL, NULL);
    gtk_editable_set_text(GTK_EDITABLE(w), s ? s : "");
    return w;
}
