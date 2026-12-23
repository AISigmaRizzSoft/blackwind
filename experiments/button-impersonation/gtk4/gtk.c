/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* The part of GTK4's interface that a one-button app touches, on top of the
 * engine. Written against GTK's public headers; GLib is the real one. */
#include <glib-unix.h>
#include <gtk/gtk.h>
#include "../engine/knight.h"

struct _GtkWidgetPrivate { KnNode *node; int margin[4]; /* left top right bottom */ };
struct _GtkLabel { GtkWidget parent; };
typedef struct { GtkWidgetClass parent; } GtkLabelClass;
typedef struct { GtkApplication *app; char *title; GtkWidget *child; KnWindow *window; } GtkWindowPrivate;

G_DEFINE_ABSTRACT_TYPE_WITH_PRIVATE(GtkWidget, gtk_widget, G_TYPE_INITIALLY_UNOWNED)
G_DEFINE_TYPE(GtkBox, gtk_box, GTK_TYPE_WIDGET)
G_DEFINE_TYPE(GtkLabel, gtk_label, GTK_TYPE_WIDGET)
G_DEFINE_TYPE(GtkButton, gtk_button, GTK_TYPE_WIDGET)
G_DEFINE_TYPE_WITH_PRIVATE(GtkWindow, gtk_window, GTK_TYPE_WIDGET)
G_DEFINE_TYPE(GtkApplicationWindow, gtk_application_window, GTK_TYPE_WINDOW)
G_DEFINE_TYPE(GtkApplication, gtk_application, G_TYPE_APPLICATION)

static KnNode *node(gpointer w) { return GTK_WIDGET(w)->priv->node; }

/* ---- event loop ---- */

static void close_window(GtkWindow *w) {
    GtkWindowPrivate *p = gtk_window_get_instance_private(w);
    kn_window_free(p->window);
    p->window = NULL;
    if (p->app) g_application_release(G_APPLICATION(p->app));
    g_object_unref(w);
}

static gboolean pump(int fd, GIOCondition c, gpointer d) {
    KnEvent e;
    do {
        while (kn_next_event(&e)) {
            if (e.type == KN_CLICK) {
                g_signal_emit_by_name(e.owner, "clicked");
            } else if (e.type == KN_CLOSE) {
                gboolean handled = FALSE;
                g_signal_emit_by_name(e.owner, "close-request", &handled);
                if (!handled) close_window(e.owner);
            }
        }
    } while (kn_update());
    return G_SOURCE_CONTINUE;
}

/* ---- GtkWidget ---- */

static void gtk_widget_init(GtkWidget *w) {
    w->priv = gtk_widget_get_instance_private(w);
    w->priv->node = kn_node_new(KN_BOX, w);
}

static void gtk_widget_finalize(GObject *o) {
    kn_node_free(node(o));
    G_OBJECT_CLASS(gtk_widget_parent_class)->finalize(o);
}

static void gtk_widget_class_init(GtkWidgetClass *c) { G_OBJECT_CLASS(c)->finalize = gtk_widget_finalize; }

static void replace_node(gpointer w, int kind) {
    kn_node_free(node(w));
    GTK_WIDGET(w)->priv->node = kn_node_new(kind, w);
}

static void set_margin(GtkWidget *w, int side, int v) {
    int *m = w->priv->margin;
    m[side] = v;
    kn_set_margins(node(w), m[0], m[1], m[2], m[3]);
}
void gtk_widget_set_margin_start(GtkWidget *w, int v) { set_margin(w, 0, v); }
void gtk_widget_set_margin_top(GtkWidget *w, int v) { set_margin(w, 1, v); }
void gtk_widget_set_margin_end(GtkWidget *w, int v) { set_margin(w, 2, v); }
void gtk_widget_set_margin_bottom(GtkWidget *w, int v) { set_margin(w, 3, v); }
void gtk_widget_set_size_request(GtkWidget *w, int x, int y) { kn_set_min_size(node(w), MAX(x, 0), MAX(y, 0)); }

/* ---- GtkBox, GtkLabel, GtkButton ---- */

static void gtk_box_class_init(GtkBoxClass *c) {}
static void gtk_box_init(GtkBox *b) {}
GtkWidget *gtk_box_new(GtkOrientation o, int spacing) {
    if (o != GTK_ORIENTATION_VERTICAL) g_error("libknight: horizontal boxes are not implemented");
    GtkWidget *b = g_object_new(GTK_TYPE_BOX, NULL);
    kn_set_spacing(node(b), spacing);
    return b;
}
/* Simplification: children live until the process exits. */
void gtk_box_append(GtkBox *b, GtkWidget *child) {
    g_object_ref_sink(child);
    kn_append(node(b), node(child));
}

static void gtk_label_class_init(GtkLabelClass *c) {}
static void gtk_label_init(GtkLabel *l) { replace_node(l, KN_LABEL); }
void gtk_label_set_text(GtkLabel *l, const char *s) { kn_set_text(node(l), s); }
GtkWidget *gtk_label_new(const char *s) {
    GtkWidget *l = g_object_new(GTK_TYPE_LABEL, NULL);
    gtk_label_set_text(GTK_LABEL(l), s ? s : "");
    return l;
}

static void gtk_button_class_init(GtkButtonClass *c) {
    g_signal_new("clicked", GTK_TYPE_BUTTON, G_SIGNAL_RUN_FIRST | G_SIGNAL_ACTION,
                 G_STRUCT_OFFSET(GtkButtonClass, clicked), NULL, NULL, NULL, G_TYPE_NONE, 0);
}
static void gtk_button_init(GtkButton *b) { replace_node(b, KN_BUTTON); }
GtkWidget *gtk_button_new_with_label(const char *s) {
    GtkWidget *b = g_object_new(GTK_TYPE_BUTTON, NULL);
    kn_set_text(node(b), s);
    return b;
}

/* ---- GtkWindow ---- */

enum { PROP_0, PROP_APPLICATION, PROP_TITLE };

static void window_set(GObject *o, guint id, const GValue *v, GParamSpec *s) {
    GtkWindowPrivate *p = gtk_window_get_instance_private(GTK_WINDOW(o));
    if (id == PROP_APPLICATION) {
        p->app = g_value_get_object(v);
    } else if (id == PROP_TITLE) {
        g_free(p->title);
        p->title = g_value_dup_string(v);
    }
}

static void window_finalize(GObject *o) {
    GtkWindowPrivate *p = gtk_window_get_instance_private(GTK_WINDOW(o));
    g_free(p->title);
    g_clear_object(&p->child);
    G_OBJECT_CLASS(gtk_window_parent_class)->finalize(o);
}

static gboolean default_close(GtkWindow *w) { return FALSE; }

static void gtk_window_class_init(GtkWindowClass *c) {
    GObjectClass *o = G_OBJECT_CLASS(c);
    o->set_property = window_set;
    o->finalize = window_finalize;
    c->close_request = default_close;
    g_object_class_install_property(o, PROP_APPLICATION,
        g_param_spec_object("application", NULL, NULL, GTK_TYPE_APPLICATION, G_PARAM_WRITABLE));
    g_object_class_install_property(o, PROP_TITLE,
        g_param_spec_string("title", NULL, NULL, NULL, G_PARAM_WRITABLE));
    g_signal_new("close-request", GTK_TYPE_WINDOW, G_SIGNAL_RUN_LAST,
                 G_STRUCT_OFFSET(GtkWindowClass, close_request), g_signal_accumulator_true_handled,
                 NULL, NULL, G_TYPE_BOOLEAN, 0);
}
static void gtk_window_init(GtkWindow *w) {}
static void gtk_application_window_class_init(GtkApplicationWindowClass *c) {}
static void gtk_application_window_init(GtkApplicationWindow *w) {}

void gtk_window_set_child(GtkWindow *w, GtkWidget *child) {
    GtkWindowPrivate *p = gtk_window_get_instance_private(w);
    if (p->child) g_error("libknight: replacing a window's child is not implemented");
    p->child = g_object_ref_sink(child);
    kn_append(node(w), node(child));
}

void gtk_window_present(GtkWindow *w) {
    static gboolean watching;
    GtkWindowPrivate *p = gtk_window_get_instance_private(w);
    if (p->window) return;
    g_object_ref_sink(w);
    p->window = kn_window_new(node(w), p->title ? p->title : "");
    if (p->app) g_application_hold(G_APPLICATION(p->app));
    if (!watching) g_unix_fd_add(kn_fd(), G_IO_IN | G_IO_HUP, pump, NULL);
    watching = TRUE;
    pump(0, 0, NULL);
}

/* ---- GtkApplication ---- */

static void gtk_application_class_init(GtkApplicationClass *c) {}
static void gtk_application_init(GtkApplication *a) {}
GtkApplication *gtk_application_new(const char *id, GApplicationFlags flags) {
    return g_object_new(GTK_TYPE_APPLICATION, "application-id", id, "flags", flags, NULL);
}
