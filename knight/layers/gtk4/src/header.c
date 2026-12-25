/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* The top of windows: GtkHeaderBar, GtkWindowHandle and GtkWindowControls. */
#include "internal.h"
#include <gdk/gdkkeysyms.h>
#include <string.h>

/* ---- GtkWindowHandle: what a window can be moved by ---- */

static GtkWindow *window_of(gpointer w) {
    GtkRoot *r = gtk_widget_get_root(w);
    return GTK_IS_WINDOW(r) ? GTK_WINDOW(r) : NULL;
}
static void do_title_action(GtkWidget *w, const char *setting) {
    GtkWindow *window = window_of(w);
    char *what = NULL;
    g_object_get(gtk_widget_get_settings(w), setting, &what, NULL);
    if (!window || !what)
        ;
    else if (!strcmp(what, "toggle-maximize"))
        gtk_widget_activate_action(w, "window.toggle-maximized", NULL);
    else if (!strcmp(what, "minimize"))
        gtk_window_minimize(window);
    else if (!strcmp(what, "menu"))
        gtk_widget_activate_action(w, "window.menu", NULL);
    g_free(what);
}
static void handle_pressed(GtkGestureClick *g, int n, double x, double y, GtkWidget *w) {
    guint button = gtk_gesture_single_get_current_button(GTK_GESTURE_SINGLE(g));
    if (button == GDK_BUTTON_PRIMARY && n == 2) {
        gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
        do_title_action(w, "gtk-titlebar-double-click");
    } else if (button == GDK_BUTTON_SECONDARY || button == GDK_BUTTON_MIDDLE) {
        gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
        do_title_action(w, button == GDK_BUTTON_MIDDLE ? "gtk-titlebar-middle-click" : "gtk-titlebar-right-click");
    }
}
static void handle_dragged(GtkGestureDrag *g, double dx, double dy, GtkWidget *w) {
    double x, y;
    if (!gtk_drag_check_threshold(w, 0, 0, dx, dy))
        return;
    KgWindow *k = kg_window_of(w);
    gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
    gtk_gesture_drag_get_start_point(g, &x, &y);
    if (k && k->number)
        kn_start_move(k->number);
    gtk_event_controller_reset(GTK_EVENT_CONTROLLER(g));
}
void gtk_window_handle__init(GtkWindowHandle *h) {
    GtkGesture *c = gtk_gesture_click_new(), *d = gtk_gesture_drag_new();
    gtk_gesture_single_set_button(GTK_GESTURE_SINGLE(c), 0);
    g_signal_connect(c, "pressed", G_CALLBACK(handle_pressed), h);
    g_signal_connect(d, "drag-update", G_CALLBACK(handle_dragged), h);
    gtk_widget_add_controller(GTK_WIDGET(h), GTK_EVENT_CONTROLLER(c));
    gtk_widget_add_controller(GTK_WIDGET(h), GTK_EVENT_CONTROLLER(d));
}
void gtk_window_handle__class_init(GtkWindowHandleClass *c) {
    GtkWidgetClass *w = (GtkWidgetClass *) c;
    gtk_widget_class_set_css_name(w, "windowhandle");
    gtk_widget_class_set_layout_manager_type(w, GTK_TYPE_BIN_LAYOUT);
}

/* ---- GtkWindowControls ---- */

#define C(c) GTK_WINDOW_CONTROLS_P(c)

static void press_close(GtkButton *b) {
    GtkWindow *w = window_of(b);
    if (w)
        gtk_window_close(w);
}
static void press_minimize(GtkButton *b) {
    GtkWindow *w = window_of(b);
    if (w)
        gtk_window_minimize(w);
}
static void press_maximize(GtkButton *b) {
    GtkWindow *w = window_of(b);
    if (w && gtk_window_is_maximized(w))
        gtk_window_unmaximize(w);
    else if (w)
        gtk_window_maximize(w);
}
static void add_control(GtkWidget *to, const char *name, const char *icon, GCallback f) {
    GtkWidget *b = gtk_button_new_from_icon_name(icon);
    gtk_widget_remove_css_class(b, "image-button");
    gtk_widget_add_css_class(b, name);
    gtk_widget_set_focusable(b, FALSE);
    gtk_widget_set_valign(b, GTK_ALIGN_CENTER);
    g_signal_connect(b, "clicked", f, NULL);
    gtk_widget_set_parent(b, to);
}
static void controls_update(GtkWindowControls *c) {
    GtkWidget *me = GTK_WIDGET(c);
    GtkWindow *w = window_of(c);
    char *layout = g_strdup(C(c)->decoration_layout);
    kg_unparent_all(me);
    kg_class_if(me, "start", C(c)->side == GTK_PACK_START);
    kg_class_if(me, "end", C(c)->side == GTK_PACK_END);
    if (!layout)
        g_object_get(gtk_widget_get_settings(me), "gtk-decoration-layout", &layout, NULL);
    char **sides = g_strsplit(layout ? layout : "", ":", 2);
    guint side = C(c)->side == GTK_PACK_START ? 0 : 1;
    char **names = g_strsplit(w && g_strv_length(sides) > side ? sides[side] : "", ",", 0);
    for (char **n = names; *n; n++) {
        gboolean dialog = w && gtk_window_get_transient_for(w);
        if (!strcmp(*n, "close") && gtk_window_get_deletable(w)) {
            add_control(me, "close", "window-close-symbolic", G_CALLBACK(press_close));
        } else if (!strcmp(*n, "minimize") && !dialog) {
            add_control(me, "minimize", "window-minimize-symbolic", G_CALLBACK(press_minimize));
        } else if (!strcmp(*n, "maximize") && gtk_window_get_resizable(w) && !dialog) {
            gboolean max = gtk_window_is_maximized(w);
            add_control(me, "maximize", max ? "window-restore-symbolic" : "window-maximize-symbolic",
                        G_CALLBACK(press_maximize));
        }
    }
    gtk_window_controls__put_empty(c, W(me)->first == NULL);
    kg_class_if(me, "empty", W(me)->first == NULL);
    g_strfreev(names);
    g_strfreev(sides);
    g_free(layout);
}
static void controls_root(GtkWidget *w) {
    GTK_WIDGET_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->root(w);
    controls_update(GTK_WINDOW_CONTROLS(w));
}
void gtk_window_controls__class_init(GtkWindowControlsClass *c) {
    GtkWidgetClass *w = (GtkWidgetClass *) c;
    w->root = controls_root;
    gtk_widget_class_set_css_name(w, "windowcontrols");
    gtk_widget_class_set_layout_manager_type(w, GTK_TYPE_BOX_LAYOUT);
}
void gtk_window_controls__init(GtkWindowControls *c) {
    C(c)->empty = TRUE;
    gtk_widget_add_css_class(GTK_WIDGET(c), "empty");
}
void gtk_window_controls__changed(GtkWindowControls *c, int prop) {
    if (prop != P_GTK_WINDOW_CONTROLS_EMPTY && gtk_widget_get_root(GTK_WIDGET(c)))
        controls_update(c);
}
static void update_all(GtkWidget *w) {
    if (GTK_IS_WINDOW_CONTROLS(w))
        controls_update(GTK_WINDOW_CONTROLS(w));
    else
        for (GtkWidget *c = W(w)->first, *next; c; c = next) {
            next = W(c)->next;
            update_all(c);
        }
}
void kg_window_controls(GtkWindow *w) {
    int now = 1 | gtk_window_is_maximized(w) << 1 | gtk_window_get_resizable(w) << 2 | gtk_window_get_deletable(w) << 3 |
              (gtk_window_get_transient_for(w) != NULL) << 4;
    if (GPOINTER_TO_INT(g_object_get_data(G_OBJECT(w), "kg-controls")) == now)
        return;
    g_object_set_data(G_OBJECT(w), "kg-controls", GINT_TO_POINTER(now));
    update_all(GTK_WIDGET(w));
}

/* ---- GtkHeaderBar ---- */

#define H(h) GTK_HEADER_BAR_P(h)

static void show_title(GtkHeaderBar *h) {
    GtkWindow *w = window_of(h);
    const char *title = w ? gtk_window_get_title(w) : NULL;
    if (!title && w)
        title = g_get_application_name() ? g_get_application_name() : g_get_prgname();
    if (H(h)->label)
        gtk_label_set_text(GTK_LABEL(H(h)->label), title ? title : "");
}
static void own_title(GtkHeaderBar *h) {
    H(h)->label = gtk_label_new(NULL);
    gtk_widget_add_css_class(H(h)->label, "title");
    gtk_widget_set_valign(H(h)->label, GTK_ALIGN_CENTER);
    gtk_label_set_ellipsize(GTK_LABEL(H(h)->label), PANGO_ELLIPSIZE_END);
    gtk_label_set_single_line_mode(GTK_LABEL(H(h)->label), TRUE);
    gtk_label_set_width_chars(GTK_LABEL(H(h)->label), 5);
    gtk_center_box_set_center_widget(GTK_CENTER_BOX(H(h)->center), H(h)->label);
    show_title(h);
}
static void title_buttons(GtkHeaderBar *h) {
    for (int i = 0; i < 2; i++) {
        if (H(h)->show_title_buttons && !H(h)->controls[i]) {
            GtkWidget *c = H(h)->controls[i] = gtk_window_controls_new(i ? GTK_PACK_END : GTK_PACK_START);
            g_object_bind_property(h, "decoration-layout", c, "decoration-layout", G_BINDING_SYNC_CREATE);
            g_object_bind_property(c, "empty", c, "visible", G_BINDING_SYNC_CREATE | G_BINDING_INVERT_BOOLEAN);
            if (i)
                gtk_box_append(GTK_BOX(H(h)->end), c);
            else
                gtk_box_prepend(GTK_BOX(H(h)->start), c);
        } else if (!H(h)->show_title_buttons && H(h)->controls[i]) {
            gtk_widget_unparent(H(h)->controls[i]);
            H(h)->controls[i] = NULL;
        }
    }
}
static void header_root(GtkWidget *w) {
    GTK_WIDGET_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->root(w);
    GtkWindow *window = window_of(w);
    if (window)
        g_signal_connect_object(window, "notify::title", G_CALLBACK(show_title), w, G_CONNECT_SWAPPED);
    show_title(GTK_HEADER_BAR(w));
}
static void header_unroot(GtkWidget *w) {
    GtkWindow *window = window_of(w);
    if (window)
        g_signal_handlers_disconnect_by_func(window, show_title, w);
    GTK_WIDGET_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->unroot(w);
}
void gtk_header_bar__class_init(GtkWidgetClass *c) {
    c->root = header_root;
    c->unroot = header_unroot;
    gtk_widget_class_set_css_name(c, "headerbar");
    gtk_widget_class_set_layout_manager_type(c, GTK_TYPE_BIN_LAYOUT);
}
void gtk_header_bar__init(GtkHeaderBar *h) {
    GtkHeaderBarFields *f = H(h);
    f->handle = gtk_window_handle_new();
    f->center = g_object_new(GTK_TYPE_CENTER_BOX, "css-name", "box", NULL);
    f->start = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    f->end = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_widget_add_css_class(f->start, "start");
    gtk_widget_add_css_class(f->end, "end");
    gtk_center_box_set_start_widget(GTK_CENTER_BOX(f->center), f->start);
    gtk_center_box_set_end_widget(GTK_CENTER_BOX(f->center), f->end);
    gtk_window_handle_set_child(GTK_WINDOW_HANDLE(f->handle), f->center);
    gtk_widget_set_parent(f->handle, GTK_WIDGET(h));
    f->show_title_buttons = TRUE;
    title_buttons(h);
    own_title(h);
}
void gtk_header_bar__changed(GtkHeaderBar *h, int prop) {
    if (prop == P_GTK_HEADER_BAR_SHOW_TITLE_BUTTONS)
        title_buttons(h);
}
void gtk_header_bar_set_title_widget(GtkHeaderBar *h, GtkWidget *w) {
    if (w && w == H(h)->title_widget)
        return;
    H(h)->label = NULL;
    if (w)
        gtk_center_box_set_center_widget(GTK_CENTER_BOX(H(h)->center), w);
    gtk_header_bar__put_title_widget(h, w);
    if (!w)
        own_title(h);
}
void gtk_header_bar_pack_start(GtkHeaderBar *h, GtkWidget *w) {
    gtk_box_append(GTK_BOX(H(h)->start), w);
}
void gtk_header_bar_pack_end(GtkHeaderBar *h, GtkWidget *w) {
    gtk_box_prepend(GTK_BOX(H(h)->end), w);
}
void gtk_header_bar_remove(GtkHeaderBar *h, GtkWidget *w) {
    GtkWidget *p = gtk_widget_get_parent(w);
    if (p == H(h)->start || p == H(h)->end)
        gtk_box_remove(GTK_BOX(p), w);
    else if (p == H(h)->center)
        gtk_header_bar_set_title_widget(h, NULL);
}
