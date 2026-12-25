/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Dragging things from one widget to another, in this or another app. */
#include "internal.h"
#include <gio/gunixinputstream.h>
#include <glib-unix.h>
#include <math.h>
#include <string.h>

#define D(d) GDK_DRAG_P(d)
#define O(o) GDK_DROP_P(o)
#define S(s) GTK_DRAG_SOURCE_P(s)
#define T(t) GTK_DROP_TARGET_P(t)

static GdkDrag *dragged; /* what comes from us */
static GdkDrop *over;    /* what is over one of our windows, or was dropped there */

static int to_desktop(GdkDragAction a) {
    return (a & GDK_ACTION_COPY ? KN_DRAG_COPY : 0) | (a & GDK_ACTION_MOVE ? KN_DRAG_MOVE : 0) |
           (a & GDK_ACTION_ASK ? KN_DRAG_ASK : 0);
}
static GdkDragAction from_desktop(int a) {
    return (a & KN_DRAG_COPY ? GDK_ACTION_COPY : 0) | (a & KN_DRAG_MOVE ? GDK_ACTION_MOVE : 0) |
           (a & KN_DRAG_ASK ? GDK_ACTION_ASK : 0);
}
gboolean gdk_drag_action_is_unique(GdkDragAction a) {
    return (a & (a - 1)) == 0;
}
static GdkDragAction one_of(GdkDragAction a) {
    return a & GDK_ACTION_COPY ? GDK_ACTION_COPY : a & GDK_ACTION_MOVE ? GDK_ACTION_MOVE : a & GDK_ACTION_LINK;
}

/* ---- What is next to the pointer ---- */

static void icon_layout(GtkWidget *w) {
    KgWindow *k = W(w)->window;
    k->width = MAX(1, kg_measure(w, GTK_ORIENTATION_HORIZONTAL, -1, TRUE));
    k->height = MAX(1, kg_measure(w, GTK_ORIENTATION_VERTICAL, k->width, TRUE));
    if (W(w)->given_w != k->width || W(w)->given_h != k->height)
        gtk_widget_allocate(w, k->width, k->height, -1, NULL);
    else
        kg_sync(w);
}
static void icon_event(GtkWidget *w, const KnEvent *e) {}
void gtk_drag_icon__init(GtkDragIcon *i) {
    KgWindow *k = W(i)->window = kg_window_new(GTK_WIDGET(i), TRUE);
    k->layout = icon_layout;
    k->event = icon_event;
    W(i)->visible = FALSE;
    gtk_widget__put_root(GTK_WIDGET(i), GTK_ROOT(i));
}
void gtk_drag_icon__finalize(GtkDragIcon *i) {
    kg_window_free(W(i)->window);
    W(i)->window = NULL;
}
void gtk_drag_icon__class_init(GtkDragIconClass *c) {
    gtk_widget_class_set_css_name(GTK_WIDGET_CLASS(c), "dnd");
    gtk_widget_class_set_layout_manager_type(GTK_WIDGET_CLASS(c), GTK_TYPE_BIN_LAYOUT);
}
GtkWidget *gtk_drag_icon_get_for_drag(GdkDrag *d) {
    if (!D(d)->icon)
        D(d)->icon = g_object_ref_sink(g_object_new(GTK_TYPE_DRAG_ICON, NULL));
    return D(d)->icon;
}
void gtk_drag_icon__changed(GtkDragIcon *i, int prop) {
    GtkWidget *w = GTK_WIDGET(i);
    if (prop != P_GTK_DRAG_ICON_CHILD || W(w)->mapped || !dragged || D(dragged)->icon != w)
        return;
    KgWindow *k = W(w)->window;
    W(w)->visible = TRUE;
    gtk_widget_realize(w);
    k->configured = TRUE;
    gtk_widget_map(w);
    kg_window_wants(k);
}
void gtk_drag_icon_set_from_paintable(GdkDrag *d, GdkPaintable *p, int x, int y) {
    GtkWidget *icon = gtk_drag_icon_get_for_drag(d), *picture = gtk_picture_new_for_paintable(p);
    gdk_drag_set_hotspot(d, x, y);
    gtk_picture_set_can_shrink(GTK_PICTURE(picture), FALSE);
    gtk_drag_icon_set_child(GTK_DRAG_ICON(icon), picture);
}
GtkWidget *gtk_drag_icon_create_widget_for_value(const GValue *v) {
    if (G_VALUE_HOLDS(v, G_TYPE_STRING))
        return gtk_label_new(g_value_get_string(v));
    if (G_VALUE_HOLDS(v, GDK_TYPE_PAINTABLE))
        return gtk_picture_new_for_paintable(g_value_get_object(v));
    if (G_VALUE_HOLDS(v, GDK_TYPE_RGBA)) {
        GdkRGBA *c = g_value_get_boxed(v);
        char *s = c ? gdk_rgba_to_string(c) : NULL;
        GtkWidget *l = gtk_label_new(s);
        g_free(s);
        return l;
    }
    return NULL;
}

/* ---- What comes from us ---- */

GdkDrag *gdk_drag_begin(GdkSurface *s, GdkDevice *device, GdkContentProvider *content, GdkDragAction actions, double dx,
                        double dy) {
    KgWindow *k = GDK_SURFACE_P(s)->window;
    if (!k || !k->number || dragged)
        return NULL;
    GdkDrag *d = g_object_new(kg_subtype(GDK_TYPE_DRAG, "KgDrag", NULL), "device", device, "surface", s, "content", content,
                              "actions", actions, NULL);
    GdkContentFormats *f = gdk_content_formats_union_serialize_mime_types(gdk_content_provider_ref_formats(content));
    gdk_drag__put_formats(d, f);
    gdk_drag__put_actions(d, actions);
    gsize n;
    const char *const *names = gdk_content_formats_get_mime_types(f, &n);
    KgWindow *i = W(gtk_drag_icon_get_for_drag(d))->window;
    kg_window_shown(i, kn_drag_icon(0, 0));
    gboolean ok = kn_drag(k->number, i->number, names, n, to_desktop(actions));
    gdk_content_formats_unref(f);
    if (!ok) {
        g_object_unref(d);
        return NULL;
    }
    dragged = g_object_ref(d);
    return d;
}
void gdk_drag__finalize(GdkDrag *d) {
    if (D(d)->icon) {
        kg_window_hidden(W(D(d)->icon)->window);
        gtk_drag_icon_set_child(GTK_DRAG_ICON(D(d)->icon), NULL);
        g_object_unref(D(d)->icon);
    }
}
void gdk_drag_set_hotspot(GdkDrag *d, int x, int y) {
    D(d)->hot_x = x;
    D(d)->hot_y = y;
    if (D(d)->icon && W(D(d)->icon)->window->number)
        kn_set_hotspot(W(D(d)->icon)->window->number, x, y);
}
GdkSurface *gdk_drag_get_drag_surface(GdkDrag *d) {
    return gtk_native_get_surface(GTK_NATIVE(gtk_drag_icon_get_for_drag(d)));
}
void gdk_drag_drop_done(GdkDrag *d, gboolean success) {
    if (D(d)->icon)
        kg_window_hidden(W(D(d)->icon)->window);
}
static void drag_over(gboolean taken) {
    GdkDrag *d = dragged;
    if (!d)
        return;
    dragged = NULL;
    if (taken)
        g_signal_emit_by_name(d, "dnd-finished");
    else
        g_signal_emit_by_name(d, "cancel", D(d)->over ? GDK_DRAG_CANCEL_USER_CANCELLED : GDK_DRAG_CANCEL_NO_TARGET);
    gdk_drag_drop_done(d, taken);
    g_object_unref(d);
}

/* ---- GtkDragSource ---- */

void gtk_drag_source__init(GtkDragSource *s) {
    S(s)->actions = GDK_ACTION_COPY;
}
void gtk_drag_source__finalize(GtkDragSource *s) {
    g_clear_object(&S(s)->icon);
}
void gtk_drag_source_set_icon(GtkDragSource *s, GdkPaintable *p, int x, int y) {
    g_set_object(&S(s)->icon, p);
    S(s)->hot_x = x;
    S(s)->hot_y = y;
}
GdkDrag *gtk_drag_source_get_drag(GtkDragSource *s) {
    return S(s)->drag;
}
static void source_end(GtkDragSource *s, gboolean moved) {
    GdkDrag *d = S(s)->drag;
    S(s)->drag = NULL;
    g_signal_handlers_disconnect_by_data(d, s);
    g_signal_emit_by_name(s, "drag-end", d, moved);
    g_object_unref(d);
    g_object_unref(s);
}
static void source_done(GdkDrag *d, GtkDragSource *s) {
    source_end(s, D(d)->selected_action == GDK_ACTION_MOVE);
}
static void source_cancelled(GdkDrag *d, GdkDragCancelReason why, GtkDragSource *s) {
    gboolean handled = FALSE;
    g_signal_emit_by_name(s, "drag-cancel", d, why, &handled);
    source_end(s, FALSE);
}
void gtk_drag_source_drag_cancel(GtkDragSource *s) {
    if (S(s)->drag)
        source_cancelled(S(s)->drag, GDK_DRAG_CANCEL_USER_CANCELLED, s);
}
static GdkContentProvider *source_prepare(GtkDragSource *s, double x, double y) {
    return S(s)->content ? g_object_ref(S(s)->content) : NULL;
}
void gtk_drag_source__class_init(GObjectClass *c) {
    g_signal_override_class_closure(g_signal_lookup("prepare", G_TYPE_FROM_CLASS(c)), G_TYPE_FROM_CLASS(c),
                                    g_cclosure_new(G_CALLBACK(source_prepare), NULL, NULL));
}
void kg_drag_from(GtkDragSource *s, double x, double y) {
    GtkWidget *w = gtk_event_controller_get_widget(GTK_EVENT_CONTROLLER(s));
    GtkNative *n = gtk_widget_get_native(w);
    GdkContentProvider *content = NULL;
    if (S(s)->drag || dragged || !n)
        return;
    g_object_ref(s);
    gtk_gesture_set_state(GTK_GESTURE(s), GTK_EVENT_SEQUENCE_CLAIMED);
    g_signal_emit_by_name(s, "prepare", x, y, &content);
    GdkDevice *device = gtk_event_controller_get_current_event_device(GTK_EVENT_CONTROLLER(s));
    GdkDrag *d = content ? gdk_drag_begin(gtk_native_get_surface(n), device, content, S(s)->actions, 0, 0) : NULL;
    g_clear_object(&content);
    if (!d) {
        gtk_gesture_set_state(GTK_GESTURE(s), GTK_EVENT_SEQUENCE_DENIED);
        g_object_unref(s);
        return;
    }
    S(s)->drag = d;
    g_signal_connect(d, "dnd-finished", G_CALLBACK(source_done), s);
    g_signal_connect(d, "cancel", G_CALLBACK(source_cancelled), s);
    if (S(s)->icon)
        gtk_drag_icon_set_from_paintable(d, S(s)->icon, S(s)->hot_x, S(s)->hot_y);
    g_signal_emit_by_name(s, "drag-begin", d);
    if (!S(s)->icon && !gtk_drag_icon_get_child(GTK_DRAG_ICON(gtk_drag_icon_get_for_drag(d))))
        gtk_drag_icon_set_child(GTK_DRAG_ICON(gtk_drag_icon_get_for_drag(d)),
                                gtk_image_new_from_icon_name("text-x-generic"));
    kg_let_go();
}

/* ---- What comes to us ---- */

static GInputStream *drop_open(GdkDrop *o, const char *format) {
    if (O(o)->drag)
        return kg_pipe(D(O(o)->drag)->content, format);
    int fd = o == over ? kn_drag_read(format) : -1;
    return fd >= 0 ? g_unix_input_stream_new(fd, TRUE) : NULL;
}
void gdk_drop_read_async(GdkDrop *o, const char **names, int priority, GCancellable *cancel, GAsyncReadyCallback f,
                         gpointer data) {
    kg_read(g_task_new(o, cancel, f, data), O(o)->formats, names, (KgOpen) drop_open);
}
GInputStream *gdk_drop_read_finish(GdkDrop *o, GAsyncResult *r, const char **name, GError **error) {
    if (name)
        *name = g_task_get_task_data(G_TASK(r));
    return g_task_propagate_pointer(G_TASK(r), error);
}
void gdk_drop_read_value_async(GdkDrop *o, GType type, int priority, GCancellable *cancel, GAsyncReadyCallback f,
                               gpointer data) {
    kg_read_value(g_task_new(o, cancel, f, data), O(o)->formats, O(o)->drag ? D(O(o)->drag)->content : NULL, type, priority,
                  (KgOpen) drop_open);
}
const GValue *gdk_drop_read_value_finish(GdkDrop *o, GAsyncResult *r, GError **error) {
    return g_task_propagate_boolean(G_TASK(r), error) ? g_task_get_task_data(G_TASK(r)) : NULL;
}
void gdk_drop_status(GdkDrop *o, GdkDragAction actions, GdkDragAction best) {
    if (o != over || O(o)->dropped)
        return;
    gsize n;
    const char *const *names = gdk_content_formats_get_mime_types(O(o)->formats, &n);
    /* A link is a private matter, which the desktop doesn't know. */
    if (actions & GDK_ACTION_LINK && !to_desktop(actions))
        actions = best = GDK_ACTION_COPY;
    kn_drag_answer(actions && n ? names[0] : NULL, to_desktop(actions), to_desktop(best ? best : one_of(actions)));
}
void gdk_drop_finish(GdkDrop *o, GdkDragAction action) {
    if (O(o)->done)
        return;
    O(o)->done = TRUE;
    if (o == over && O(o)->dropped) {
        if (O(o)->drag)
            gdk_drag__put_selected_action(O(o)->drag, action);
        kn_drag_finish(action != 0);
        over = NULL;
        g_object_unref(o);
    }
}
void gdk_drop__finalize(GdkDrop *o) {
    g_clear_pointer(&O(o)->asked, g_hash_table_unref);
}

/* A controller says what it would do. */

static gboolean target_takes(GtkEventController *c, GdkDrop *o) {
    gpointer known;
    if (g_hash_table_lookup_extended(O(o)->asked, c, NULL, &known))
        return GPOINTER_TO_INT(known);
    gboolean yes = FALSE;
    g_signal_emit_by_name(c, "accept", o, &yes);
    g_hash_table_insert(O(o)->asked, c, GINT_TO_POINTER(yes));
    return yes;
}
static void value_ready(GObject *o, GAsyncResult *r, gpointer t);

static void target_enter(GtkEventController *c, GdkDrop *o, double x, double y) {
    GdkDragAction a = 0, all;
    kg_state(O(o)->widget, GTK_STATE_FLAG_DROP_ACTIVE, TRUE);
    if (GTK_IS_DROP_TARGET(c)) {
        all = T(c)->actions;
        gtk_drop_target__put_drop(GTK_DROP_TARGET(c), o);
        gtk_drop_target__put_current_drop(GTK_DROP_TARGET(c), o);
        g_signal_emit_by_name(c, "enter", x, y, &a);
        if (T(c)->preload)
            value_ready(NULL, NULL, c);
    } else {
        all = GTK_DROP_TARGET_ASYNC_P(c)->actions;
        g_signal_emit_by_name(c, "drag-enter", o, x, y, &a);
    }
    gdk_drop_status(o, a ? all : 0, a);
}
static void target_motion(GtkEventController *c, GdkDrop *o, double x, double y) {
    GdkDragAction a = 0, all;
    if (GTK_IS_DROP_TARGET(c)) {
        all = T(c)->actions;
        g_signal_emit_by_name(c, "motion", x, y, &a);
    } else {
        all = GTK_DROP_TARGET_ASYNC_P(c)->actions;
        g_signal_emit_by_name(c, "drag-motion", o, x, y, &a);
    }
    gdk_drop_status(o, a ? all : 0, a);
}
static void target_forget(GtkDropTarget *t) {
    if (T(t)->stop)
        g_cancellable_cancel(T(t)->stop);
    g_clear_object(&T(t)->stop);
    T(t)->dropped = FALSE;
    if (T(t)->value) {
        g_value_unset(T(t)->value);
        g_clear_pointer(&T(t)->value, g_free);
        g_object_notify(G_OBJECT(t), "value");
    }
    gtk_drop_target__put_drop(t, NULL);
    gtk_drop_target__put_current_drop(t, NULL);
}
static void target_leave(GdkDrop *o) {
    GtkEventController *c = O(o)->at;
    if (!c)
        return;
    O(o)->at = NULL;
    if (O(o)->widget)
        kg_state(O(o)->widget, GTK_STATE_FLAG_DROP_ACTIVE, FALSE);
    O(o)->widget = NULL;
    if (GTK_IS_DROP_TARGET(c)) {
        g_signal_emit_by_name(c, "leave");
        target_forget(GTK_DROP_TARGET(c));
    } else {
        g_signal_emit_by_name(c, "drag-leave", o);
    }
}

/* ---- GtkDropTarget ---- */

static void finish_drop(GtkDropTarget *t) {
    GdkDrop *o = g_object_ref(T(t)->drop);
    gboolean taken = FALSE;
    if (T(t)->value)
        g_signal_emit_by_name(t, "drop", T(t)->value, O(o)->x, O(o)->y, &taken);
    GdkDragAction a = T(t)->actions & O(o)->actions;
    /* What the source prefers, if we moved it ourselves */
    if (O(o)->drag && D(O(o)->drag)->selected_action & a)
        a = D(O(o)->drag)->selected_action;
    target_forget(t);
    gdk_drop_finish(o, taken ? one_of(a) : 0);
    g_object_unref(o);
}
static void value_ready(GObject *o, GAsyncResult *r, gpointer data) {
    GtkDropTarget *t = data;
    if (r) {
        GError *error = NULL;
        const GValue *v = gdk_drop_read_value_finish(GDK_DROP(o), r, &error);
        if (v) {
            T(t)->value = g_new0(GValue, 1);
            g_value_init(T(t)->value, G_VALUE_TYPE(v));
            g_value_copy(v, T(t)->value);
            g_object_notify(G_OBJECT(t), "value");
        }
        gboolean stopped = g_error_matches(error, G_IO_ERROR, G_IO_ERROR_CANCELLED);
        g_clear_error(&error);
        if (!stopped) {
            g_clear_object(&T(t)->stop);
            if (T(t)->dropped)
                finish_drop(t);
        }
        g_object_unref(t);
        return;
    }
    if (T(t)->value || T(t)->stop)
        return;
    gsize n;
    const GType *types = T(t)->formats ? gdk_content_formats_get_gtypes(T(t)->formats, &n) : NULL;
    for (gsize i = 0; types && i < n; i++)
        if (gdk_content_formats_contain_gtype(O(T(t)->drop)->formats, types[i])) {
            T(t)->stop = g_cancellable_new();
            gdk_drop_read_value_async(T(t)->drop, types[i], G_PRIORITY_DEFAULT, T(t)->stop, value_ready, g_object_ref(t));
            return;
        }
}
GtkDropTarget *gtk_drop_target_new(GType type, GdkDragAction actions) {
    GdkContentFormats *f = type == G_TYPE_INVALID ? NULL : gdk_content_formats_new_for_gtype(type);
    GtkDropTarget *t = g_object_new(GTK_TYPE_DROP_TARGET, "formats", f, "actions", actions, NULL);
    if (f)
        gdk_content_formats_unref(f);
    return t;
}
void gtk_drop_target_set_gtypes(GtkDropTarget *t, GType *types, gsize n) {
    GdkContentFormatsBuilder *b = gdk_content_formats_builder_new();
    for (gsize i = 0; i < n; i++)
        gdk_content_formats_builder_add_gtype(b, types[i]);
    GdkContentFormats *f = gdk_content_formats_builder_free_to_formats(b);
    gtk_drop_target__put_formats(t, f);
    gdk_content_formats_unref(f);
}
const GType *gtk_drop_target_get_gtypes(GtkDropTarget *t, gsize *n) {
    if (n)
        *n = 0;
    return T(t)->formats ? gdk_content_formats_get_gtypes(T(t)->formats, n) : NULL;
}
void gtk_drop_target_reject(GtkDropTarget *t) {
    GdkDrop *o = T(t)->drop;
    if (!o)
        return;
    g_hash_table_insert(O(o)->asked, t, GINT_TO_POINTER(FALSE));
    gdk_drop_status(o, 0, 0);
}
static gboolean target_accept(GtkDropTarget *t, GdkDrop *o) {
    if (!(T(t)->actions & O(o)->actions))
        return FALSE;
    return !T(t)->formats || gdk_content_formats_match_gtype(T(t)->formats, O(o)->formats) != G_TYPE_INVALID;
}
static GdkDragAction target_would(GtkDropTarget *t, double x, double y) {
    return T(t)->drop ? one_of(T(t)->actions & O(T(t)->drop)->actions) : 0;
}
#define DEFAULT(name, f) \
    g_signal_override_class_closure(g_signal_lookup(name, G_TYPE_FROM_CLASS(c)), G_TYPE_FROM_CLASS(c), \
                                    g_cclosure_new(G_CALLBACK(f), NULL, NULL))
void gtk_drop_target__class_init(GObjectClass *c) {
    DEFAULT("accept", target_accept);
    DEFAULT("enter", target_would);
    DEFAULT("motion", target_would);
}

/* ---- GtkDropTargetAsync ---- */

static gboolean async_accept(GtkDropTargetAsync *t, GdkDrop *o) {
    GtkDropTargetAsyncFields *f = GTK_DROP_TARGET_ASYNC_P(t);
    return (f->actions & O(o)->actions) && (!f->formats || gdk_content_formats_match(f->formats, O(o)->formats));
}
static GdkDragAction async_would(GtkDropTargetAsync *t, GdkDrop *o, double x, double y) {
    return one_of(GTK_DROP_TARGET_ASYNC_P(t)->actions & O(o)->actions);
}
void gtk_drop_target_async__class_init(GObjectClass *c) {
    DEFAULT("accept", async_accept);
    DEFAULT("drag-enter", async_would);
    DEFAULT("drag-motion", async_would);
}
void gtk_drop_target_async_reject_drop(GtkDropTargetAsync *t, GdkDrop *o) {
    g_hash_table_insert(O(o)->asked, t, GINT_TO_POINTER(FALSE));
    gdk_drop_status(o, 0, 0);
}

/* ---- Over which widgets ---- */

static GPtrArray *inside; /* that what is dragged is in, from the inside */

static void tell_motion(GtkWidget *w, GdkDrop *o, const char *what, gboolean is, double x, double y) {
    GPtrArray *a = W(w)->controllers;
    for (guint i = 0; a && i < a->len; i++) {
        GtkDropControllerMotion *m = a->pdata[i];
        if (!GTK_IS_DROP_CONTROLLER_MOTION(m))
            continue;
        gboolean in = strcmp(what, "leave") != 0;
        gtk_drop_controller_motion__put_drop(m, in ? o : NULL);
        gtk_drop_controller_motion__put_contains_pointer(m, in);
        gtk_drop_controller_motion__put_is_pointer(m, in && is);
        if (in)
            g_signal_emit_by_name(m, what, x, y);
        else
            g_signal_emit_by_name(m, what);
    }
}
static void set_inside(GPtrArray *now, GdkDrop *o, double x, double y, GtkWidget *top) {
    GPtrArray *old = inside;
    inside = now;
    for (guint i = 0; old && i < old->len; i++)
        if (!now || !g_ptr_array_find(now, old->pdata[i], NULL))
            tell_motion(old->pdata[i], o, "leave", FALSE, 0, 0);
    for (guint i = now ? now->len : 0; i--;) {
        double wx, wy;
        gtk_widget_translate_coordinates(top, now->pdata[i], x, y, &wx, &wy);
        gboolean new = !old || !g_ptr_array_find(old, now->pdata[i], NULL);
        tell_motion(now->pdata[i], o, new ? "enter" : "motion", i == 0, wx, wy);
    }
    if (old)
        g_ptr_array_unref(old);
}
static void drop_moved(KgWindow *w, GdkDrop *o, double x, double y) {
    const KnStyle *s = kg_css(w->widget);
    x -= kg_side(s, 3);
    y -= kg_side(s, 0);
    GtkWidget *under = gtk_widget_pick(w->widget, x, y, GTK_PICK_DEFAULT);
    GPtrArray *way = kg_way_up(under ? under : w->widget);
    for (guint i = 0; i < way->len; i++)
        g_object_ref(way->pdata[i]);
    g_ptr_array_set_free_func(way, g_object_unref);
    g_ptr_array_ref(way);
    set_inside(way, o, x, y, w->widget);
    for (guint i = 0; i < way->len && o == over; i++) {
        GPtrArray *a = W(way->pdata[i])->controllers;
        for (guint k = 0; a && k < a->len; k++) {
            GtkEventController *c = a->pdata[k];
            if ((!GTK_IS_DROP_TARGET(c) && !GTK_IS_DROP_TARGET_ASYNC(c)) || !gtk_widget_is_sensitive(way->pdata[i]) ||
                gtk_event_controller_get_propagation_phase(c) == GTK_PHASE_NONE || !target_takes(c, o))
                continue;
            gboolean new = c != O(o)->at;
            if (new)
                target_leave(o);
            O(o)->at = c;
            O(o)->widget = way->pdata[i];
            gtk_widget_translate_coordinates(w->widget, way->pdata[i], x, y, &O(o)->x, &O(o)->y);
            (new ? target_enter : target_motion)(c, o, O(o)->x, O(o)->y);
            g_ptr_array_unref(way);
            return;
        }
    }
    g_ptr_array_unref(way);
    if (o != over)
        return;
    target_leave(o);
    gdk_drop_status(o, 0, 0);
}
static void drop_here(GdkDrop *o) {
    GtkEventController *c = O(o)->at;
    gboolean taken = FALSE;
    O(o)->dropped = TRUE;
    g_object_ref(o);
    set_inside(NULL, o, 0, 0, NULL);
    if (O(o)->widget)
        kg_state(O(o)->widget, GTK_STATE_FLAG_DROP_ACTIVE, FALSE);
    O(o)->at = NULL;
    O(o)->widget = NULL;
    if (c && GTK_IS_DROP_TARGET(c)) {
        GtkDropTarget *t = GTK_DROP_TARGET(c);
        T(t)->dropped = taken = TRUE;
        if (T(t)->value)
            finish_drop(t);
        else if (!T(t)->stop) {
            value_ready(NULL, NULL, t);
            taken = T(t)->stop != NULL;
        }
    } else if (c) {
        g_signal_emit_by_name(c, "drop", o, O(o)->x, O(o)->y, &taken);
    }
    if (!taken)
        gdk_drop_finish(o, 0);
    g_object_unref(o);
}
/* A widget goes away. */
void kg_drag_forget(GtkWidget *w) {
    if (over && O(over)->widget == w)
        target_leave(over);
    if (inside && g_ptr_array_find(inside, w, NULL))
        set_inside(NULL, over, 0, 0, NULL);
}

void kg_drag_event(KgWindow *w, const KnEvent *e) {
    switch (e->kind) {
    case KN_OVER:
        if (e->down || !over || O(over)->dropped) {
            if (over)
                gdk_drop_finish(over, 0);
            g_clear_object(&over);
            GdkContentFormats *f = dragged ? gdk_content_provider_ref_formats(D(dragged)->content) : kg_formats(kn_drag_formats);
            if (dragged)
                f = gdk_content_formats_union_deserialize_gtypes(gdk_content_formats_union_serialize_mime_types(f));
            GdkDevice *device = gdk_seat_get_pointer(gdk_display_get_default_seat(gdk_display_get_default()));
            over = g_object_new(kg_subtype(GDK_TYPE_DROP, "KgDrop", NULL), "device", device, "formats", f, "drag", dragged,
                                "surface", w ? w->surface : NULL, NULL);
            gdk_drop__put_actions(over, dragged ? D(dragged)->actions : GDK_ACTION_COPY | GDK_ACTION_MOVE);
            O(over)->asked = g_hash_table_new(NULL, NULL);
            gdk_content_formats_unref(f);
        }
        if (w)
            drop_moved(w, over, e->x, e->y);
        break;
    case KN_OVER_LEFT:
        if (!over || O(over)->dropped)
            break;
        set_inside(NULL, over, 0, 0, NULL);
        target_leave(over);
        g_clear_object(&over);
        break;
    case KN_DROPPED:
        if (over)
            drop_here(over);
        else
            kn_drag_finish(0);
        break;
    case KN_DRAGGED:
        if (dragged) {
            D(dragged)->over = e->state != 0;
            gdk_drag__put_selected_action(dragged, from_desktop(e->state));
        }
        break;
    case KN_DRAG_DROPPED:
        if (dragged)
            g_signal_emit_by_name(dragged, "drop-performed");
        break;
    case KN_DRAG_DONE:
        drag_over(e->state != 0);
        break;
    case KN_SEND:
        g_unix_set_fd_nonblocking(e->fd, FALSE, NULL);
        kg_send(dragged ? D(dragged)->content : NULL, e->text, e->fd);
        break;
    }
}
