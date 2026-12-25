/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* What can be pressed: buttons, check buttons, switches and links. */
#include "internal.h"
#include <gdk/gdkkeysyms.h>
#include <math.h>
#include <string.h>

/* ---- GtkButton ---- */

#define B(b) GTK_BUTTON_P(b)

static void pressed(GtkGestureClick *g, int n, double x, double y, GtkWidget *w) {
    kg_state(w, GTK_STATE_FLAG_ACTIVE, TRUE);
    if (gtk_widget_get_focus_on_click(w) && !gtk_widget_has_focus(w))
        gtk_widget_grab_focus(w);
    gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
}
static void moved(GtkGesture *g, GdkEventSequence *s, GtkWidget *w) {
    double x, y;
    if (gtk_gesture_get_point(g, s, &x, &y))
        kg_state(w, GTK_STATE_FLAG_ACTIVE, gtk_widget_contains(w, x, y));
}
static void released(GtkGestureClick *g, int n, double x, double y, GtkWidget *w) {
    kg_state(w, GTK_STATE_FLAG_ACTIVE, FALSE);
    if (gtk_widget_contains(w, x, y))
        g_signal_emit_by_name(w, "clicked");
}
static void cancelled(GtkGesture *g, GdkEventSequence *s, GtkWidget *w) {
    kg_state(w, GTK_STATE_FLAG_ACTIVE, FALSE);
}
void gtk_button__init(GtkButton *b) {
    GtkGesture *g = gtk_gesture_click_new();
    B(b)->click = g;
    gtk_gesture_single_set_button(GTK_GESTURE_SINGLE(g), GDK_BUTTON_PRIMARY);
    gtk_event_controller_set_propagation_phase(GTK_EVENT_CONTROLLER(g), GTK_PHASE_CAPTURE);
    g_signal_connect(g, "pressed", G_CALLBACK(pressed), b);
    g_signal_connect(g, "update", G_CALLBACK(moved), b);
    g_signal_connect(g, "released", G_CALLBACK(released), b);
    g_signal_connect(g, "cancel", G_CALLBACK(cancelled), b);
    gtk_widget_add_controller(GTK_WIDGET(b), GTK_EVENT_CONTROLLER(g));
    gtk_widget_set_focusable(GTK_WIDGET(b), TRUE);
    gtk_widget_set_receives_default(GTK_WIDGET(b), TRUE);
}

static gboolean not_any_more(gpointer w) {
    kg_state(w, GTK_STATE_FLAG_ACTIVE, FALSE);
    g_object_unref(w);
    return G_SOURCE_REMOVE;
}
/* With the keyboard. It shows for a moment. */
static void button_activate(GtkButton *b) {
    if (!gtk_widget_is_sensitive(GTK_WIDGET(b)))
        return;
    kg_state(GTK_WIDGET(b), GTK_STATE_FLAG_ACTIVE, TRUE);
    g_timeout_add(100, not_any_more, g_object_ref(b));
    g_signal_emit_by_name(b, "clicked");
}
static void button_clicked(GtkButton *b) {
    kg_actionable_activate(GTK_WIDGET(b));
}
void kg_enter_and_space(GtkWidgetClass *c, const char *signal) {
    static const guint keys[] = {GDK_KEY_space, GDK_KEY_KP_Space, GDK_KEY_Return, GDK_KEY_ISO_Enter, GDK_KEY_KP_Enter};
    for (guint i = 0; i < G_N_ELEMENTS(keys); i++)
        gtk_widget_class_add_binding_signal(c, keys[i], 0, signal, NULL);
}
void gtk_button__class_init(GtkButtonClass *c) {
    GtkWidgetClass *w = GTK_WIDGET_CLASS(c);
    c->activate = button_activate;
    c->clicked = button_clicked;
    gtk_widget_class_set_css_name(w, "button");
    gtk_widget_class_set_layout_manager_type(w, GTK_TYPE_BIN_LAYOUT);
    gtk_widget_class_set_activate_signal_from_name(w, "activate");
    kg_enter_and_space(w, "activate");
    gtk_widget_class_set_accessible_role(w, GTK_ACCESSIBLE_ROLE_BUTTON);
}
/* With a label, an icon, or something that the app made. */
static void own_child(GtkButton *b, GtkWidget *child, gboolean text, gboolean icon) {
    B(b)->own_child = TRUE;
    gtk_button__put_child(b, child);
    B(b)->own_child = text || icon;
    if (!text)
        gtk_button__put_label(b, NULL);
    if (!icon)
        gtk_button__put_icon_name(b, NULL);
    kg_class_if(GTK_WIDGET(b), "text-button", text);
    kg_class_if(GTK_WIDGET(b), "image-button", icon);
}
void gtk_button_set_child(GtkButton *b, GtkWidget *child) {
    if (child != B(b)->child || !child)
        own_child(b, child, FALSE, FALSE);
}
void gtk_button__changed(GtkButton *b, int prop) {
    GtkButtonFields *f = B(b);
    GtkWidget *w = GTK_WIDGET(b);
    switch (prop) {
    case P_GTK_BUTTON_LABEL:
        if (f->label && f->own_child && GTK_IS_LABEL(f->child)) {
            gtk_label_set_label(GTK_LABEL(f->child), f->label);
        } else if (f->label) {
            GtkWidget *l = gtk_label_new(NULL);
            gtk_label_set_use_underline(GTK_LABEL(l), f->use_underline);
            gtk_label_set_label(GTK_LABEL(l), f->label);
            if (f->use_underline)
                gtk_label_set_mnemonic_widget(GTK_LABEL(l), w);
            if (f->can_shrink)
                gtk_label_set_ellipsize(GTK_LABEL(l), PANGO_ELLIPSIZE_END);
            own_child(b, l, TRUE, FALSE);
        }
        break;
    case P_GTK_BUTTON_ICON_NAME:
        if (f->icon_name && f->own_child && GTK_IS_IMAGE(f->child))
            gtk_image_set_from_icon_name(GTK_IMAGE(f->child), f->icon_name);
        else if (f->icon_name)
        {
            GtkWidget *i = gtk_image_new_from_icon_name(f->icon_name);
            gtk_widget_set_valign(i, GTK_ALIGN_CENTER);
            own_child(b, i, FALSE, TRUE);
        }
        break;
    case P_GTK_BUTTON_USE_UNDERLINE:
        if (f->own_child && GTK_IS_LABEL(f->child)) {
            gtk_label_set_use_underline(GTK_LABEL(f->child), f->use_underline);
            gtk_label_set_mnemonic_widget(GTK_LABEL(f->child), f->use_underline ? w : NULL);
        }
        break;
    case P_GTK_BUTTON_CAN_SHRINK:
        if (f->own_child && GTK_IS_LABEL(f->child))
            gtk_label_set_ellipsize(GTK_LABEL(f->child), f->can_shrink ? PANGO_ELLIPSIZE_END : PANGO_ELLIPSIZE_NONE);
        break;
    case P_GTK_BUTTON_HAS_FRAME:
        kg_class_if(w, "flat", !f->has_frame);
        break;
    case P_GTK_BUTTON_ACTION_NAME:
    case P_GTK_BUTTON_ACTION_TARGET:
        kg_watch_action(w);
        break;
    }
}
GtkWidget *gtk_button_new_from_icon_name(const char *name) {
    return g_object_new(GTK_TYPE_BUTTON, "icon-name", name, NULL);
}
GtkWidget *gtk_button_new_with_label(const char *label) {
    return g_object_new(GTK_TYPE_BUTTON, "label", label, NULL);
}
GtkWidget *gtk_button_new_with_mnemonic(const char *label) {
    return g_object_new(GTK_TYPE_BUTTON, "use-underline", TRUE, "label", label, NULL);
}

/* ---- GtkToggleButton ---- */

#define T(b) GTK_TOGGLE_BUTTON_P(b)

/* Those of which only one can be on know the ones before and after them. */
#define RING(type, F) \
    static void leave(type *b) { \
        if (F(b)->before) \
            F(F(b)->before)->after = F(b)->after; \
        if (F(b)->after) \
            F(F(b)->after)->before = F(b)->before; \
        F(b)->before = F(b)->after = NULL; \
    } \
    static type *first(type *b) { \
        while (F(b)->before) \
            b = F(b)->before; \
        return b; \
    }
#define leave toggle_leave
#define first toggle_first
RING(GtkToggleButton, T)
#undef leave
#undef first

static gboolean follows(gpointer b) {
    char *name = NULL;
    g_object_get(b, "action-name", &name, NULL);
    g_free(name);
    return name != NULL;
}
static void toggle_clicked(GtkButton *b) {
    GtkToggleButton *t = GTK_TOGGLE_BUTTON(b);
    if (follows(b)) {
        kg_actionable_activate(GTK_WIDGET(b));
        return;
    }
    if (T(t)->active && (T(t)->before || T(t)->after))
        return;
    gtk_toggle_button_set_active(t, !T(t)->active);
}
void gtk_toggle_button__class_init(GtkToggleButtonClass *c) {
    GTK_BUTTON_CLASS(c)->clicked = toggle_clicked;
    gtk_widget_class_set_accessible_role(GTK_WIDGET_CLASS(c), GTK_ACCESSIBLE_ROLE_TOGGLE_BUTTON);
}
void gtk_toggle_button__init(GtkToggleButton *b) {
    gtk_widget_add_css_class(GTK_WIDGET(b), "toggle");
}
void gtk_toggle_button__finalize(GtkToggleButton *b) {
    toggle_leave(b);
}
void gtk_toggle_button__changed(GtkToggleButton *b, int prop) {
    if (prop != P_GTK_TOGGLE_BUTTON_ACTIVE)
        return;
    kg_state(GTK_WIDGET(b), GTK_STATE_FLAG_CHECKED, T(b)->active);
    if (T(b)->active)
        for (GtkToggleButton *o = toggle_first(b); o; o = T(o)->after)
            if (o != b)
                gtk_toggle_button_set_active(o, FALSE);
    g_signal_emit_by_name(b, "toggled");
}
void gtk_toggle_button_set_group(GtkToggleButton *b, GtkToggleButton *with) {
    toggle_leave(b);
    if (!with || with == b)
        return;
    T(b)->before = with;
    T(b)->after = T(with)->after;
    if (T(b)->after)
        T(T(b)->after)->before = b;
    T(with)->after = b;
}
void gtk_toggle_button_toggled(GtkToggleButton *b) {
    g_signal_emit_by_name(b, "toggled");
}

/* ---- GtkCheckButton ---- */

#define K(b) GTK_CHECK_BUTTON_P(b)

#define leave check_leave
#define first check_first
RING(GtkCheckButton, K)
#undef leave
#undef first

/* The square or circle. */
static void mark_snapshot(GtkWidget *w, GtkSnapshot *s) {
    GtkStateFlags f = gtk_widget_get_state_flags(w);
    if (!(f & (GTK_STATE_FLAG_CHECKED | GTK_STATE_FLAG_INCONSISTENT)))
        return;
    double width = gtk_widget_get_width(w), height = gtk_widget_get_height(w), size = MIN(width, height);
    GdkRGBA color;
    gtk_widget_get_color(w, &color);
    cairo_t *c = gtk_snapshot_append_cairo(s, &GRAPHENE_RECT_INIT(0, 0, width, height));
    gdk_cairo_set_source_rgba(c, &color);
    cairo_translate(c, width / 2, height / 2);
    cairo_scale(c, size / 16, size / 16);
    cairo_set_line_width(c, 2);
    cairo_set_line_cap(c, CAIRO_LINE_CAP_ROUND);
    cairo_set_line_join(c, CAIRO_LINE_JOIN_ROUND);
    if (f & GTK_STATE_FLAG_INCONSISTENT) {
        cairo_move_to(c, -4, 0);
        cairo_line_to(c, 4, 0);
        cairo_stroke(c);
    } else if (!strcmp(gtk_widget_get_css_name(w), "radio")) {
        cairo_arc(c, 0, 0, 3.5, 0, 2 * G_PI);
        cairo_fill(c);
    } else {
        cairo_move_to(c, -4.5, 0.5);
        cairo_line_to(c, -1.5, 3.5);
        cairo_line_to(c, 4.5, -3.5);
        cairo_stroke(c);
    }
    cairo_destroy(c);
}
static void mark_measure(GtkWidget *w, GtkOrientation o, int for_size, int *min, int *nat, int *mb, int *nb) {}
static void mark_flags(GtkWidget *w, GtkStateFlags old) {
    gtk_widget_queue_draw(w);
}
static void mark_class(gpointer c, gpointer data) {
    GTK_WIDGET_CLASS(c)->snapshot = mark_snapshot;
    GTK_WIDGET_CLASS(c)->measure = mark_measure;
    GTK_WIDGET_CLASS(c)->state_flags_changed = mark_flags;
}
GtkWidget *kg_check_mark(gboolean radio) {
    return g_object_new(kg_subtype(GTK_TYPE_WIDGET, "KgCheckMark", mark_class), "css-name", radio ? "radio" : "check",
                        "valign", GTK_ALIGN_CENTER, "halign", GTK_ALIGN_CENTER, NULL);
}
static void show_mark(GtkCheckButton *b) {
    gboolean radio = K(b)->before || K(b)->after;
    GtkWidget *w = GTK_WIDGET(b);
    if (!K(b)->mark || (strcmp(gtk_widget_get_css_name(K(b)->mark), "radio") == 0) != radio) {
        if (K(b)->mark)
            gtk_widget_unparent(K(b)->mark);
        K(b)->mark = kg_check_mark(radio);
        gtk_widget_insert_after(K(b)->mark, w, NULL);
    }
    GtkStateFlags f = K(b)->inconsistent ? GTK_STATE_FLAG_INCONSISTENT : 0;
    f |= K(b)->active ? GTK_STATE_FLAG_CHECKED : 0;
    for (int i = 0; i < 2; i++) {
        kg_state(i ? K(b)->mark : w, GTK_STATE_FLAG_CHECKED, (f & GTK_STATE_FLAG_CHECKED) != 0);
        kg_state(i ? K(b)->mark : w, GTK_STATE_FLAG_INCONSISTENT, (f & GTK_STATE_FLAG_INCONSISTENT) != 0);
    }
}
static void check_activate(GtkCheckButton *b) {
    if (follows(b)) {
        kg_actionable_activate(GTK_WIDGET(b));
        return;
    }
    if (K(b)->active && (K(b)->before || K(b)->after))
        return;
    gtk_check_button_set_active(b, !K(b)->active);
}
static void check_released(GtkGestureClick *g, int n, double x, double y, GtkWidget *w) {
    kg_state(w, GTK_STATE_FLAG_ACTIVE, FALSE);
    kg_state(K(w)->mark, GTK_STATE_FLAG_ACTIVE, FALSE);
    if (gtk_widget_contains(w, x, y))
        g_signal_emit_by_name(w, "activate");
}
static void check_pressed(GtkGestureClick *g, int n, double x, double y, GtkWidget *w) {
    pressed(g, n, x, y, w);
    kg_state(K(w)->mark, GTK_STATE_FLAG_ACTIVE, TRUE);
}
static void check_cancelled(GtkGesture *g, GdkEventSequence *s, GtkWidget *w) {
    kg_state(w, GTK_STATE_FLAG_ACTIVE, FALSE);
    kg_state(K(w)->mark, GTK_STATE_FLAG_ACTIVE, FALSE);
}
void gtk_check_button__init(GtkCheckButton *b) {
    GtkGesture *g = gtk_gesture_click_new();
    gtk_gesture_single_set_button(GTK_GESTURE_SINGLE(g), GDK_BUTTON_PRIMARY);
    g_signal_connect(g, "pressed", G_CALLBACK(check_pressed), b);
    g_signal_connect(g, "released", G_CALLBACK(check_released), b);
    g_signal_connect(g, "cancel", G_CALLBACK(check_cancelled), b);
    gtk_widget_add_controller(GTK_WIDGET(b), GTK_EVENT_CONTROLLER(g));
    gtk_widget_set_focusable(GTK_WIDGET(b), TRUE);
    show_mark(b);
}
void gtk_check_button__finalize(GtkCheckButton *b) {
    check_leave(b);
}
static void check_expand(GtkWidget *w, gboolean *h, gboolean *v) {
    if (K(w)->child)
        *h = gtk_widget_compute_expand(K(w)->child, GTK_ORIENTATION_HORIZONTAL),
        *v = gtk_widget_compute_expand(K(w)->child, GTK_ORIENTATION_VERTICAL);
}
void gtk_check_button__class_init(GtkCheckButtonClass *c) {
    GtkWidgetClass *w = GTK_WIDGET_CLASS(c);
    c->activate = check_activate;
    w->compute_expand = check_expand;
    gtk_widget_class_set_css_name(w, "checkbutton");
    gtk_widget_class_set_layout_manager_type(w, GTK_TYPE_BOX_LAYOUT);
    gtk_widget_class_set_activate_signal_from_name(w, "activate");
    kg_enter_and_space(w, "activate");
    gtk_widget_class_set_accessible_role(w, GTK_ACCESSIBLE_ROLE_CHECKBOX);
}
void gtk_check_button_set_child(GtkCheckButton *b, GtkWidget *child) {
    if (child && child == K(b)->child)
        return;
    gtk_check_button__put_label(b, NULL);
    gtk_check_button__put_child(b, child);
    kg_class_if(GTK_WIDGET(b), "text-button", FALSE);
}
void gtk_check_button__changed(GtkCheckButton *b, int prop) {
    GtkCheckButtonFields *f = K(b);
    switch (prop) {
    case P_GTK_CHECK_BUTTON_ACTIVE:
        show_mark(b);
        if (f->active)
            for (GtkCheckButton *o = check_first(b); o; o = K(o)->after)
                if (o != b)
                    gtk_check_button_set_active(o, FALSE);
        g_signal_emit_by_name(b, "toggled");
        break;
    case P_GTK_CHECK_BUTTON_INCONSISTENT:
        show_mark(b);
        break;
    case P_GTK_CHECK_BUTTON_LABEL:
        if (f->text)
            gtk_widget_unparent(f->text);
        f->text = NULL;
        if (f->label) {
            gtk_check_button__put_child(b, NULL);
            f->text = f->use_underline ? gtk_label_new_with_mnemonic(f->label) : gtk_label_new(f->label);
            gtk_label_set_xalign(GTK_LABEL(f->text), 0);
            if (f->use_underline)
                gtk_label_set_mnemonic_widget(GTK_LABEL(f->text), GTK_WIDGET(b));
            gtk_widget_set_hexpand(f->text, TRUE);
            gtk_widget_set_parent(f->text, GTK_WIDGET(b));
        }
        kg_class_if(GTK_WIDGET(b), "text-button", f->label != NULL);
        break;
    case P_GTK_CHECK_BUTTON_USE_UNDERLINE:
        if (f->text) {
            gtk_label_set_use_underline(GTK_LABEL(f->text), f->use_underline);
            gtk_label_set_mnemonic_widget(GTK_LABEL(f->text), f->use_underline ? GTK_WIDGET(b) : NULL);
        }
        break;
    case P_GTK_CHECK_BUTTON_ACTION_NAME:
    case P_GTK_CHECK_BUTTON_ACTION_TARGET:
        kg_watch_action(GTK_WIDGET(b));
        break;
    }
}
void gtk_check_button_set_group(GtkCheckButton *b, GtkCheckButton *with) {
    check_leave(b);
    if (with && with != b) {
        K(b)->before = with;
        K(b)->after = K(with)->after;
        if (K(b)->after)
            K(K(b)->after)->before = b;
        K(with)->after = b;
        show_mark(with);
    }
    show_mark(b);
}
GtkWidget *gtk_check_button_new_with_label(const char *label) {
    return g_object_new(GTK_TYPE_CHECK_BUTTON, "label", label, NULL);
}
GtkWidget *gtk_toggle_button_new_with_mnemonic(const char *label) {
    return g_object_new(GTK_TYPE_TOGGLE_BUTTON, "label", label, "use-underline", TRUE, NULL);
}
GtkWidget *gtk_check_button_new_with_mnemonic(const char *label) {
    return g_object_new(GTK_TYPE_CHECK_BUTTON, "use-underline", TRUE, "label", label, NULL);
}

/* ---- GtkSwitch ---- */

#define S(s) GTK_SWITCH_P(s)

static void switch_measure(GtkWidget *w, GtkOrientation o, int for_size, int *min, int *nat, int *mb, int *nb) {
    int n = kg_measure(S(w)->slider, o, -1, TRUE);
    *min = *nat = o == GTK_ORIENTATION_HORIZONTAL ? 2 * n : n;
}
static void switch_allocate(GtkWidget *w, int width, int height, int baseline) {
    int n = kg_measure(S(w)->slider, GTK_ORIENTATION_HORIZONTAL, -1, TRUE);
    int h = MIN(height, kg_measure(S(w)->slider, GTK_ORIENTATION_VERTICAL, -1, TRUE));
    gboolean right = S(w)->active != (gtk_widget_get_direction(w) == GTK_TEXT_DIR_RTL);
    kg_put_at(S(w)->slider, right ? width - n : 0, (height - h) / 2, n, h);
}
static void switch_activate(GtkSwitch *s) {
    if (follows(s))
        kg_actionable_activate(GTK_WIDGET(s));
    else
        gtk_switch_set_active(s, !S(s)->active);
}
static void switch_released(GtkGestureClick *g, int n, double x, double y, GtkWidget *w) {
    kg_state(w, GTK_STATE_FLAG_ACTIVE, FALSE);
    if (gtk_widget_contains(w, x, y))
        switch_activate(GTK_SWITCH(w));
}
void gtk_switch__init(GtkSwitch *s) {
    GtkGesture *g = gtk_gesture_click_new();
    gtk_gesture_single_set_button(GTK_GESTURE_SINGLE(g), GDK_BUTTON_PRIMARY);
    g_signal_connect(g, "pressed", G_CALLBACK(pressed), s);
    g_signal_connect(g, "released", G_CALLBACK(switch_released), s);
    g_signal_connect(g, "cancel", G_CALLBACK(cancelled), s);
    gtk_widget_add_controller(GTK_WIDGET(s), GTK_EVENT_CONTROLLER(g));
    gtk_widget_set_focusable(GTK_WIDGET(s), TRUE);
    S(s)->slider = kg_plain("slider");
    gtk_widget_set_parent(S(s)->slider, GTK_WIDGET(s));
}
void gtk_switch__class_init(GtkWidgetClass *c) {
    c->measure = switch_measure;
    c->size_allocate = switch_allocate;
    gtk_widget_class_set_css_name(c, "switch");
    g_signal_override_class_handler("activate", G_TYPE_FROM_CLASS(c), G_CALLBACK(switch_activate));
    gtk_widget_class_set_activate_signal_from_name(c, "activate");
    kg_enter_and_space(c, "activate");
    gtk_widget_class_set_accessible_role(c, GTK_ACCESSIBLE_ROLE_SWITCH);
}
void gtk_switch__changed(GtkSwitch *s, int prop) {
    gboolean handled = FALSE;
    switch (prop) {
    case P_GTK_SWITCH_ACTIVE:
        gtk_widget_queue_allocate(GTK_WIDGET(s));
        g_signal_emit_by_name(s, "state-set", S(s)->active, &handled);
        if (!handled)
            gtk_switch_set_state(s, S(s)->active);
        break;
    case P_GTK_SWITCH_STATE:
        kg_state(GTK_WIDGET(s), GTK_STATE_FLAG_CHECKED, S(s)->state);
        gtk_switch_set_active(s, S(s)->state);
        break;
    case P_GTK_SWITCH_ACTION_NAME:
    case P_GTK_SWITCH_ACTION_TARGET:
        kg_watch_action(GTK_WIDGET(s));
        break;
    }
}

/* ---- GtkLinkButton ---- */

static void link_clicked(GtkButton *b) {
    gboolean handled = FALSE;
    g_signal_emit_by_name(b, "activate-link", &handled);
    if (!handled) {
        GtkRoot *r = gtk_widget_get_root(GTK_WIDGET(b));
        gtk_show_uri(GTK_IS_WINDOW(r) ? GTK_WINDOW(r) : NULL, GTK_LINK_BUTTON_P(b)->uri, kg_now() / 1000);
    }
    gtk_link_button_set_visited(GTK_LINK_BUTTON(b), TRUE);
}
void gtk_link_button__class_init(GtkButtonClass *c) {
    GTK_BUTTON_CLASS(c)->clicked = link_clicked;
    gtk_widget_class_set_accessible_role(GTK_WIDGET_CLASS(c), GTK_ACCESSIBLE_ROLE_LINK);
}
void gtk_link_button__init(GtkLinkButton *b) {
    gtk_button_set_has_frame(GTK_BUTTON(b), FALSE);
    gtk_widget_add_css_class(GTK_WIDGET(b), "link");
    gtk_widget_set_cursor_from_name(GTK_WIDGET(b), "pointer");
    kg_state(GTK_WIDGET(b), GTK_STATE_FLAG_LINK, TRUE);
}
void gtk_link_button__changed(GtkLinkButton *b, int prop) {
    if (prop == P_GTK_LINK_BUTTON_URI && !gtk_widget_get_tooltip_text(GTK_WIDGET(b)))
        gtk_widget_set_tooltip_text(GTK_WIDGET(b), GTK_LINK_BUTTON_P(b)->uri);
}
GtkWidget *gtk_link_button_new(const char *uri) {
    return g_object_new(GTK_TYPE_LINK_BUTTON, "uri", uri, "label", uri, NULL);
}
GtkWidget *gtk_link_button_new_with_label(const char *uri, const char *label) {
    return g_object_new(GTK_TYPE_LINK_BUTTON, "uri", uri, "label", label ? label : uri, NULL);
}

/* ---- GtkSpinner and GtkSeparator ---- */

static void spinner_snapshot(GtkWidget *w, GtkSnapshot *s) {
    GtkSpinnerFields *f = GTK_SPINNER_P(w);
    if (!f->spinning)
        return;
    double width = gtk_widget_get_width(w), height = gtk_widget_get_height(w), size = MIN(width, height);
    GdkRGBA color;
    gtk_widget_get_color(w, &color);
    cairo_t *c = gtk_snapshot_append_cairo(s, &GRAPHENE_RECT_INIT(0, 0, width, height));
    cairo_translate(c, width / 2, height / 2);
    cairo_rotate(c, f->at * 2 * G_PI);
    cairo_set_line_width(c, size / 8);
    cairo_set_line_cap(c, CAIRO_LINE_CAP_ROUND);
    for (int i = 0; i < 12; i++) {
        cairo_set_source_rgba(c, color.red, color.green, color.blue, color.alpha * (i + 1) / 12);
        cairo_arc(c, 0, 0, size * 0.42, i * G_PI / 8, (i + 1) * G_PI / 8);
        cairo_stroke(c);
    }
    cairo_destroy(c);
}
static gboolean spin(GtkWidget *w, GdkFrameClock *clock, gpointer data) {
    GTK_SPINNER_P(w)->at = fmod(gdk_frame_clock_get_frame_time(clock) / 1e6, 1);
    gtk_widget_queue_draw(w);
    return G_SOURCE_CONTINUE;
}
static void spinner_measure(GtkWidget *w, GtkOrientation o, int for_size, int *min, int *nat, int *mb, int *nb) {
    *min = *nat = 16;
}
void gtk_spinner__class_init(GtkWidgetClass *c) {
    c->snapshot = spinner_snapshot;
    c->measure = spinner_measure;
    gtk_widget_class_set_css_name(c, "spinner");
}
void gtk_spinner__changed(GtkSpinner *s, int prop) {
    GtkSpinnerFields *f = GTK_SPINNER_P(s);
    gboolean moves = TRUE;
    g_object_get(gtk_widget_get_settings(GTK_WIDGET(s)), "gtk-enable-animations", &moves, NULL);
    if (f->spinning && !f->tick && moves)
        f->tick = gtk_widget_add_tick_callback(GTK_WIDGET(s), spin, NULL, NULL);
    else if (!f->spinning && f->tick) {
        gtk_widget_remove_tick_callback(GTK_WIDGET(s), f->tick);
        f->tick = 0;
    }
    kg_state(GTK_WIDGET(s), GTK_STATE_FLAG_CHECKED, f->spinning);
    gtk_widget_queue_draw(GTK_WIDGET(s));
}
void gtk_spinner_start(GtkSpinner *s) {
    gtk_spinner_set_spinning(s, TRUE);
}
void gtk_spinner_stop(GtkSpinner *s) {
    gtk_spinner_set_spinning(s, FALSE);
}
void gtk_separator__class_init(GtkWidgetClass *c) {
    gtk_widget_class_set_css_name(c, "separator");
}
void gtk_separator__init(GtkSeparator *s) {
    kg_orientation_class(GTK_WIDGET(s));
}
void gtk_separator__changed(GtkSeparator *s, int prop) {
    kg_orientation_class(GTK_WIDGET(s));
}

/* ---- GtkLockButton ---- */

#define LK(b) GTK_LOCK_BUTTON_P(b)
static void lock_look(GtkLockButton *b) {
    GPermission *p = LK(b)->permission;
    gboolean open = !p || g_permission_get_allowed(p);
    GtkWidget *me = GTK_WIDGET(b);
    gtk_widget_set_visible(me, p && (!open || g_permission_get_can_release(p)));
    gtk_widget_set_sensitive(me, open || g_permission_get_can_acquire(p));
    gtk_widget_set_tooltip_text(me, open                             ? LK(b)->tooltip_lock
                                    : g_permission_get_can_acquire(p) ? LK(b)->tooltip_unlock
                                                                      : LK(b)->tooltip_not_authorized);
    GIcon *icon = g_themed_icon_new_with_default_fallbacks(open ? "changes-prevent-symbolic" : "changes-allow-symbolic");
    gtk_image_set_from_gicon(GTK_IMAGE(LK(b)->image), icon);
    g_object_unref(icon);
    gtk_label_set_label(GTK_LABEL(LK(b)->texts[0]), LK(b)->text_lock);
    gtk_label_set_label(GTK_LABEL(LK(b)->texts[1]), LK(b)->text_unlock);
    gtk_stack_set_visible_child(GTK_STACK(LK(b)->stack), LK(b)->texts[!open]);
}
static void lock_done(GObject *p, GAsyncResult *r, gpointer data) {
    GtkLockButton *b = data;
    GError *e = NULL;
    if (LK(b)->opening)
        g_permission_acquire_finish(G_PERMISSION(p), r, &e);
    else
        g_permission_release_finish(G_PERMISSION(p), r, &e);
    if (e && !g_error_matches(e, G_IO_ERROR, G_IO_ERROR_CANCELLED))
        g_warning("Error changing a permission: %s", e->message);
    g_clear_error(&e);
    g_clear_object(&LK(b)->asking);
    lock_look(b);
    g_object_unref(b);
}
static void lock_clicked(GtkButton *b) {
    GPermission *p = LK(b)->permission;
    if (!p || LK(b)->asking)
        return;
    LK(b)->asking = g_cancellable_new();
    LK(b)->opening = !g_permission_get_allowed(p);
    (LK(b)->opening ? g_permission_acquire_async : g_permission_release_async)(p, LK(b)->asking, lock_done, g_object_ref(b));
}
void gtk_lock_button__changed(GtkLockButton *b, int prop) {
    if (prop == P_GTK_LOCK_BUTTON_PERMISSION) {
        g_clear_signal_handler(&LK(b)->id, LK(b)->watched);
        g_set_object(&LK(b)->watched, LK(b)->permission);
        if (LK(b)->watched)
            LK(b)->id = g_signal_connect_swapped(LK(b)->watched, "notify", G_CALLBACK(lock_look), b);
    }
    lock_look(b);
}
void gtk_lock_button__class_init(GtkButtonClass *c) {
    c->clicked = lock_clicked;
}
void gtk_lock_button__init(GtkLockButton *b) {
    GtkWidget *box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 6);
    LK(b)->text_lock = g_strdup(_("Lock"));
    LK(b)->text_unlock = g_strdup(_("Unlock"));
    LK(b)->tooltip_lock = g_strdup(_("Dialog is unlocked.\nClick to prevent further changes"));
    LK(b)->tooltip_unlock = g_strdup(_("Dialog is locked.\nClick to make changes"));
    LK(b)->tooltip_not_authorized = g_strdup(_("System policy prevents changes.\nContact your system administrator"));
    LK(b)->image = gtk_image_new();
    LK(b)->stack = gtk_stack_new();
    for (int i = 0; i < 2; i++) {
        LK(b)->texts[i] = gtk_label_new("");
        gtk_stack_add_child(GTK_STACK(LK(b)->stack), LK(b)->texts[i]);
    }
    gtk_box_append(GTK_BOX(box), LK(b)->image);
    gtk_box_append(GTK_BOX(box), LK(b)->stack);
    gtk_widget_set_halign(box, GTK_ALIGN_CENTER);
    gtk_button_set_child(GTK_BUTTON(b), box);
    gtk_widget_add_css_class(GTK_WIDGET(b), "lock");
    lock_look(b);
}
void gtk_lock_button__finalize(GtkLockButton *b) {
    g_clear_signal_handler(&LK(b)->id, LK(b)->watched);
    g_clear_object(&LK(b)->watched);
    if (LK(b)->asking)
        g_cancellable_cancel(LK(b)->asking);
    g_clear_object(&LK(b)->asking);
}
