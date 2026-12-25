/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Menus from a GMenuModel, and the buttons that open them. */
#include "internal.h"
#include <gdk/gdkkeysyms.h>
#include <string.h>

#define ACROSS GTK_ORIENTATION_HORIZONTAL
#define DOWN GTK_ORIENTATION_VERTICAL

/* ---- GtkPopoverMenu ---- */

#define M(m) GTK_POPOVER_MENU_P(m)

static char *string_of(GMenuModel *m, int i, const char *name) {
    char *s = NULL;
    g_menu_model_get_item_attribute(m, i, name, "s", &s);
    return s;
}
static gboolean says(GMenuModel *m, int i, const char *name, const char *what) {
    char *s = string_of(m, i, name);
    gboolean is = s && !strcmp(s, what);
    g_free(s);
    return is;
}

static void close_all(GtkWidget *w) {
    for (GtkWidget *p = gtk_widget_get_ancestor(w, GTK_TYPE_POPOVER); p;) {
        GtkWidget *up = W(p)->parent ? gtk_widget_get_ancestor(W(p)->parent, GTK_TYPE_POPOVER) : NULL;
        gtk_popover_popdown(GTK_POPOVER(p));
        p = up && GTK_IS_POPOVER_MENU(up) ? up : NULL;
    }
}
static void chosen(GtkWidget *b, gpointer data) {
    close_all(b);
}
static void show_page(GtkPopoverMenu *m, const char *name) {
    gtk_stack_set_visible_child_name(GTK_STACK(M(m)->stack), name);
    gtk_popover_menu__put_visible_submenu(m, KG_CONST(name));
    GtkWidget *page = gtk_stack_get_visible_child(GTK_STACK(M(m)->stack));
    if (page && gtk_widget_get_mapped(GTK_WIDGET(m)))
        gtk_widget_child_focus(page, GTK_DIR_TAB_FORWARD);
}
static void open_submenu(GtkWidget *b, gpointer data) {
    GtkWidget *m = gtk_widget_get_ancestor(b, GTK_TYPE_POPOVER_MENU);
    const char *page = g_object_get_data(G_OBJECT(b), "kg-page");
    if (m && page)
        show_page(GTK_POPOVER_MENU(m), page);
}
static void hovered(GtkEventControllerMotion *c, double x, double y, GtkWidget *b) {
    if (gtk_widget_is_sensitive(b))
        gtk_widget_grab_focus(b);
}

static char *key_label(GtkWidget *w, GMenuModel *m, int i, const char *action, GVariant *target) {
    char *accel = string_of(m, i, "accel"), *text = NULL;
    GApplication *app = g_application_get_default();
    if (!accel && action && GTK_IS_APPLICATION(app)) {
        char *full = g_action_print_detailed_name(action, target);
        char **all = gtk_application_get_accels_for_action(GTK_APPLICATION(app), full);
        accel = all && *all ? g_strdup(*all) : NULL;
        g_strfreev(all);
        g_free(full);
    }
    guint key;
    GdkModifierType mods;
    if (accel && gtk_accelerator_parse(accel, &key, &mods) && key)
        text = gtk_accelerator_get_label(key, mods);
    g_free(accel);
    return text;
}

static GtkWidget *item_new(GtkPopoverMenu *m, GMenuModel *model, int i, gboolean marks, const char *page, const char *how) {
    GtkWidget *me = GTK_WIDGET(m);
    char *action = string_of(model, i, "action"), *label = string_of(model, i, "label");
    GVariant *target = g_menu_model_get_item_attribute_value(model, i, "target", NULL), *state = NULL;
    GVariant *icon = g_menu_model_get_item_attribute_value(model, i, how ? "verb-icon" : "icon", NULL);
    if (how && !icon)
        icon = g_menu_model_get_item_attribute_value(model, i, "icon", NULL);
    gboolean enabled = TRUE, markup = says(model, i, "use-markup", "yes");
    if (action && !page)
        kg_action_state(me, action, &enabled, NULL, &state);
    gboolean tick = state && (target || g_variant_is_of_type(state, G_VARIANT_TYPE_BOOLEAN));
    GtkWidget *b = g_object_new(tick ? GTK_TYPE_TOGGLE_BUTTON : GTK_TYPE_BUTTON, "css-name", how ? "button" : "modelbutton", NULL);
    GtkWidget *box = gtk_box_new(ACROSS, 0);
    gtk_widget_add_css_class(b, "flat");
    if (how) {
        gtk_widget_add_css_class(b, icon ? "image-button" : "text-button");
        gtk_widget_add_css_class(b, "model");
    } else if (tick) {
        GtkWidget *mark = kg_check_mark(target != NULL);
        gtk_box_append(GTK_BOX(box), mark);
        g_object_bind_property(b, "active", mark, "visible", G_BINDING_DEFAULT);
        kg_state(mark, GTK_STATE_FLAG_CHECKED, TRUE);
        g_object_set_data(G_OBJECT(b), "kg-mark", mark);
    }
    if (icon) {
        GIcon *g = g_icon_deserialize(icon);
        if (g)
            gtk_box_append(GTK_BOX(box), gtk_image_new_from_gicon(g));
        g_clear_object(&g);
    }
    if (label && !(how && icon)) {
        GtkWidget *l = gtk_label_new(NULL);
        gtk_label_set_use_markup(GTK_LABEL(l), markup);
        gtk_label_set_use_underline(GTK_LABEL(l), TRUE);
        gtk_label_set_label(GTK_LABEL(l), label);
        gtk_label_set_xalign(GTK_LABEL(l), how ? 0.5 : 0);
        gtk_label_set_mnemonic_widget(GTK_LABEL(l), b);
        gtk_widget_set_hexpand(l, TRUE);
        if (marks && !tick && !how)
            gtk_widget_set_margin_start(l, 0);
        gtk_box_append(GTK_BOX(box), l);
    } else if (label) {
        char *plain = kg_strip_mnemonic(label, NULL, NULL);
        gtk_widget_set_tooltip_text(b, plain);
        g_free(plain);
    }
    if (page) {
        gtk_box_append(GTK_BOX(box), gtk_image_new_from_icon_name("pan-end-symbolic"));
        g_object_set_data_full(G_OBJECT(b), "kg-page", g_strdup(page), g_free);
        g_signal_connect(b, "clicked", G_CALLBACK(open_submenu), NULL);
    } else {
        char *keys = how ? NULL : key_label(me, model, i, action, target);
        if (keys) {
            GtkWidget *l = g_object_new(GTK_TYPE_LABEL, "css-name", "accelerator", "label", keys, NULL);
            gtk_box_append(GTK_BOX(box), l);
        }
        g_free(keys);
        g_signal_connect(b, "clicked", G_CALLBACK(chosen), NULL);
        if (target)
            gtk_actionable_set_action_target_value(GTK_ACTIONABLE(b), target);
        if (action)
            gtk_actionable_set_action_name(GTK_ACTIONABLE(b), action);
        else
            gtk_widget_set_sensitive(b, FALSE);
    }
    gtk_button_set_child(GTK_BUTTON(b), box);
    if (tick && !how) {
        /* Its place stays when the mark goes. */
        GtkWidget *mark = g_object_get_data(G_OBJECT(b), "kg-mark");
        gtk_widget_set_visible(mark, gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(b)));
    }
    GtkEventController *c = gtk_event_controller_motion_new();
    g_signal_connect(c, "enter", G_CALLBACK(hovered), b);
    gtk_widget_add_controller(b, c);
    g_clear_pointer(&icon, g_variant_unref);
    g_clear_pointer(&target, g_variant_unref);
    g_clear_pointer(&state, g_variant_unref);
    g_free(action);
    g_free(label);
    return b;
}

static void model_changed(GMenuModel *m, int at, int gone, int added, GtkPopoverMenu *p);
static void watch_model(GtkPopoverMenu *p, GMenuModel *m) {
    g_ptr_array_add(M(p)->models, g_object_ref(m));
    g_signal_connect(m, "items-changed", G_CALLBACK(model_changed), p);
}

static void fill_page(GtkPopoverMenu *p, GMenuModel *m, GtkWidget *box, const char *page, gboolean *any);

static gboolean hidden(GtkPopoverMenu *p, GMenuModel *m, int i) {
    char *when = string_of(m, i, "hidden-when"), *action = string_of(m, i, "action");
    gboolean enabled = FALSE, has = action && kg_action_state(GTK_WIDGET(p), action, &enabled, NULL, NULL), hide = FALSE;
    if (when)
        hide = !strcmp(when, "action-missing") ? !has : !strcmp(when, "action-disabled") ? !has || !enabled : FALSE;
    g_free(when);
    g_free(action);
    return hide;
}

static GtkWidget *add_page(GtkPopoverMenu *p, GMenuModel *m, const char *name, const char *title, const char *back) {
    GtkWidget *box = gtk_box_new(DOWN, 0);
    gboolean any = FALSE;
    gtk_stack_add_named(GTK_STACK(M(p)->stack), box, name);
    if (back) {
        GtkWidget *b = g_object_new(GTK_TYPE_BUTTON, "css-name", "modelbutton", NULL), *row = gtk_box_new(ACROSS, 0);
        GtkWidget *l = gtk_label_new_with_mnemonic(title);
        gtk_widget_add_css_class(b, "flat");
        gtk_widget_add_css_class(l, "title");
        gtk_widget_set_hexpand(l, TRUE);
        gtk_box_append(GTK_BOX(row), gtk_image_new_from_icon_name("pan-start-symbolic"));
        gtk_box_append(GTK_BOX(row), l);
        gtk_button_set_child(GTK_BUTTON(b), row);
        g_object_set_data_full(G_OBJECT(b), "kg-page", g_strdup(back), g_free);
        g_object_set_data(G_OBJECT(b), "kg-back", b);
        g_signal_connect(b, "clicked", G_CALLBACK(open_submenu), NULL);
        gtk_box_append(GTK_BOX(box), b);
    }
    watch_model(p, m);
    fill_page(p, m, box, name, &any);
    return box;
}

static void fill_page(GtkPopoverMenu *p, GMenuModel *m, GtkWidget *box, const char *page, gboolean *any) {
    gboolean apart = FALSE;
    for (int i = 0; i < g_menu_model_get_n_items(m); i++) {
        GMenuModel *section = g_menu_model_get_item_link(m, i, G_MENU_LINK_SECTION);
        GMenuModel *sub = g_menu_model_get_item_link(m, i, G_MENU_LINK_SUBMENU);
        char *custom = string_of(m, i, "custom");
        if (section) {
            char *title = string_of(m, i, "label"), *hint = string_of(m, i, "display-hint");
            GtkWidget *in = gtk_box_new(hint ? ACROSS : DOWN, 0);
            gboolean some = FALSE;
            watch_model(p, section);
            if (hint) {
                gtk_widget_add_css_class(in, hint);
                gtk_box_set_homogeneous(GTK_BOX(in), !strcmp(hint, "horizontal-buttons"));
                for (int k = 0; k < g_menu_model_get_n_items(section); k++)
                    if (!hidden(p, section, k)) {
                        GtkWidget *b = item_new(p, section, k, FALSE, NULL, hint);
                        gtk_widget_set_hexpand(b, !strcmp(hint, "circular-buttons") ? FALSE : TRUE);
                        gtk_box_append(GTK_BOX(in), b);
                        some = TRUE;
                    }
            } else {
                fill_page(p, section, in, page, &some);
            }
            if (some) {
                if (*any)
                    gtk_box_append(GTK_BOX(box), gtk_separator_new(ACROSS));
                if (title && *title) {
                    GtkWidget *l = gtk_label_new_with_mnemonic(title);
                    gtk_widget_add_css_class(l, "title");
                    gtk_label_set_xalign(GTK_LABEL(l), 0);
                    gtk_box_append(GTK_BOX(box), l);
                }
                gtk_box_append(GTK_BOX(box), in);
                *any = apart = TRUE;
            } else {
                g_object_ref_sink(in);
                g_object_unref(in);
            }
            g_free(title);
            g_free(hint);
        } else if (!hidden(p, m, i)) {
            if (apart) {
                gtk_box_append(GTK_BOX(box), gtk_separator_new(ACROSS));
                apart = FALSE;
            }
            if (sub) {
                char *title = string_of(m, i, "label"), *name = g_strdup_printf("%s/%u", page, ++M(p)->pages);
                add_page(p, sub, name, title ? title : "", page);
                gtk_box_append(GTK_BOX(box), item_new(p, m, i, FALSE, name, NULL));
                g_free(name);
                g_free(title);
            } else if (custom) {
                GtkWidget *slot = gtk_box_new(ACROSS, 0), *w = g_hash_table_lookup(M(p)->customs, custom);
                g_object_set_data_full(G_OBJECT(slot), "kg-custom", g_strdup(custom), g_free);
                gtk_box_append(GTK_BOX(box), slot);
                if (w) {
                    if (W(w)->parent)
                        gtk_widget_unparent(w);
                    gtk_widget_set_hexpand(w, TRUE);
                    gtk_box_append(GTK_BOX(slot), w);
                }
            } else {
                gtk_box_append(GTK_BOX(box), item_new(p, m, i, FALSE, NULL, NULL));
            }
            *any = TRUE;
        }
        g_clear_object(&section);
        g_clear_object(&sub);
        g_free(custom);
    }
}

static void forget_models(GtkPopoverMenu *p) {
    for (guint i = 0; i < M(p)->models->len; i++)
        g_signal_handlers_disconnect_by_func(M(p)->models->pdata[i], model_changed, p);
    g_ptr_array_set_size(M(p)->models, 0);
}
static void rebuild(GtkPopoverMenu *p) {
    g_clear_handle_id(&M(p)->later, g_source_remove);
    M(p)->old = FALSE;
    M(p)->pages = 0;
    forget_models(p);
    /* These stay. */
    GHashTableIter it;
    gpointer w;
    g_hash_table_iter_init(&it, M(p)->customs);
    while (g_hash_table_iter_next(&it, NULL, &w))
        if (W(w)->parent)
            gtk_widget_unparent(w);
    GtkWidget *c;
    while ((c = W(M(p)->stack)->first))
        gtk_stack_remove(GTK_STACK(M(p)->stack), c);
    if (M(p)->menu_model)
        add_page(p, M(p)->menu_model, "main", NULL, NULL);
}
static gboolean rebuild_later(gpointer data) {
    M(data)->later = 0;
    rebuild(data);
    return G_SOURCE_REMOVE;
}
static void model_changed(GMenuModel *m, int at, int gone, int added, GtkPopoverMenu *p) {
    M(p)->old = TRUE;
    if (gtk_widget_get_mapped(GTK_WIDGET(p)) && !M(p)->later)
        M(p)->later = g_idle_add(rebuild_later, p);
}
void gtk_popover_menu__changed(GtkPopoverMenu *p, int prop) {
    if (prop == P_GTK_POPOVER_MENU_MENU_MODEL)
        rebuild(p);
    else if (prop == P_GTK_POPOVER_MENU_VISIBLE_SUBMENU && M(p)->visible_submenu &&
             gtk_stack_get_child_by_name(GTK_STACK(M(p)->stack), M(p)->visible_submenu))
        gtk_stack_set_visible_child_name(GTK_STACK(M(p)->stack), M(p)->visible_submenu);
}
/* What the actions say may have changed since the last time. */
static void menu_show(GtkWidget *w) {
    if (!W(w)->mapped)
        rebuild(GTK_POPOVER_MENU(w));
    GTK_WIDGET_CLASS(g_type_class_peek(GTK_TYPE_POPOVER))->show(w);
}
static gboolean menu_key(GtkEventControllerKey *c, guint key, guint code, GdkModifierType m, GtkPopoverMenu *p) {
    GtkWidget *me = GTK_WIDGET(p), *focus = W(me)->root ? gtk_root_get_focus(W(me)->root) : NULL;
    GtkWidget *page = gtk_stack_get_visible_child(GTK_STACK(M(p)->stack));
    if (!page)
        return FALSE;
    if (focus && !gtk_widget_is_ancestor(focus, me))
        focus = NULL;
    if (focus && GTK_IS_EDITABLE(focus))
        return FALSE;
    if (key == GDK_KEY_Down || key == GDK_KEY_Up) {
        GtkDirectionType d = key == GDK_KEY_Down ? GTK_DIR_TAB_FORWARD : GTK_DIR_TAB_BACKWARD;
        if (!gtk_widget_child_focus(page, d)) {
            for (GtkWidget *w = focus; w && w != me; w = W(w)->parent)
                W(w)->focus_child = NULL;
            gtk_widget_child_focus(page, d);
        }
        return TRUE;
    }
    if (key == GDK_KEY_Right && focus && g_object_get_data(G_OBJECT(focus), "kg-page") &&
        !g_object_get_data(G_OBJECT(focus), "kg-back"))
        return open_submenu(focus, NULL), TRUE;
    if (key == GDK_KEY_Left) {
        GtkWidget *first = W(page)->first;
        if (first && g_object_get_data(G_OBJECT(first), "kg-back"))
            return open_submenu(first, NULL), TRUE;
    }
    return FALSE;
}
void gtk_popover_menu__init(GtkPopoverMenu *p) {
    M(p)->models = g_ptr_array_new_with_free_func(g_object_unref);
    M(p)->customs = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, g_object_unref);
    M(p)->stack = gtk_stack_new();
    gtk_stack_set_vhomogeneous(GTK_STACK(M(p)->stack), FALSE);
    gtk_popover_set_child(GTK_POPOVER(p), M(p)->stack);
    gtk_widget_add_css_class(GTK_WIDGET(p), "menu");
    GtkEventController *k = gtk_event_controller_key_new();
    g_signal_connect(k, "key-pressed", G_CALLBACK(menu_key), p);
    gtk_event_controller_set_propagation_phase(k, GTK_PHASE_CAPTURE);
    gtk_widget_add_controller(GTK_WIDGET(p), k);
}
void gtk_popover_menu__class_init(GtkPopoverClass *c) {
    GTK_WIDGET_CLASS(c)->show = menu_show;
}
void gtk_popover_menu__finalize(GtkPopoverMenu *p) {
    g_clear_handle_id(&M(p)->later, g_source_remove);
    forget_models(p);
    g_ptr_array_unref(M(p)->models);
    g_hash_table_unref(M(p)->customs);
}
GtkWidget *gtk_popover_menu_new_from_model_full(GMenuModel *m, GtkPopoverMenuFlags flags) {
    return g_object_new(GTK_TYPE_POPOVER_MENU, "flags", flags, "menu-model", m, NULL);
}
GtkWidget *gtk_popover_menu_new_from_model(GMenuModel *m) {
    return gtk_popover_menu_new_from_model_full(m, 0);
}
gboolean gtk_popover_menu_add_child(GtkPopoverMenu *p, GtkWidget *w, const char *id) {
    g_hash_table_insert(M(p)->customs, g_strdup(id), g_object_ref_sink(w));
    rebuild(p);
    return gtk_widget_get_parent(w) != NULL;
}
gboolean gtk_popover_menu_remove_child(GtkPopoverMenu *p, GtkWidget *w) {
    GHashTableIter it;
    gpointer k, v;
    g_hash_table_iter_init(&it, M(p)->customs);
    while (g_hash_table_iter_next(&it, &k, &v))
        if (v == w) {
            if (W(w)->parent)
                gtk_widget_unparent(w);
            g_hash_table_iter_remove(&it);
            return TRUE;
        }
    return FALSE;
}

/* ---- GtkPopoverMenuBar ---- */

#define MB(b) GTK_POPOVER_MENU_BAR_P(b)

static void bar_closed(GtkPopover *p, GtkPopoverMenuBar *b) {
    GtkWidget *item = gtk_widget_get_parent(GTK_WIDGET(p));
    kg_state(item, GTK_STATE_FLAG_SELECTED, FALSE);
    if (MB(b)->open == item)
        MB(b)->open = NULL;
}
static void bar_open(GtkPopoverMenuBar *b, GtkWidget *item) {
    if (MB(b)->open == item)
        return;
    GtkWidget *old = MB(b)->open;
    if (old)
        gtk_popover_popdown(g_object_get_data(G_OBJECT(old), "kg-menu"));
    MB(b)->open = item;
    kg_state(item, GTK_STATE_FLAG_SELECTED, TRUE);
    gtk_popover_popup(g_object_get_data(G_OBJECT(item), "kg-menu"));
}
static void bar_pressed(GtkGestureClick *g, int n, double x, double y, GtkPopoverMenuBar *b) {
    bar_open(b, gtk_event_controller_get_widget(GTK_EVENT_CONTROLLER(g)));
}
static void bar_hovered(GtkEventControllerMotion *c, double x, double y, GtkPopoverMenuBar *b) {
    if (MB(b)->open)
        bar_open(b, gtk_event_controller_get_widget(GTK_EVENT_CONTROLLER(c)));
}
static void bar_model_changed(GMenuModel *m, int at, int gone, int added, GtkPopoverMenuBar *b);
void gtk_popover_menu_bar__changed(GtkPopoverMenuBar *b, int prop) {
    GtkWidget *me = GTK_WIDGET(b);
    kg_unparent_all(me);
    MB(b)->open = NULL;
    GMenuModel *m = MB(b)->menu_model;
    for (int i = 0; m && i < g_menu_model_get_n_items(m); i++) {
        GMenuModel *sub = g_menu_model_get_item_link(m, i, G_MENU_LINK_SUBMENU);
        char *label = string_of(m, i, "label");
        if (!sub)
            continue;
        GtkWidget *item = g_object_new(GTK_TYPE_BOX, "css-name", "item", NULL);
        gtk_box_append(GTK_BOX(item), gtk_label_new_with_mnemonic(label ? label : ""));
        GtkWidget *menu = gtk_popover_menu_new_from_model(sub);
        gtk_popover_set_has_arrow(GTK_POPOVER(menu), FALSE);
        gtk_widget_set_halign(menu, GTK_ALIGN_START);
        gtk_widget_set_parent(menu, item);
        g_object_set_data(G_OBJECT(item), "kg-menu", menu);
        g_signal_connect(menu, "closed", G_CALLBACK(bar_closed), b);
        GtkGesture *g = gtk_gesture_click_new();
        g_signal_connect(g, "pressed", G_CALLBACK(bar_pressed), b);
        gtk_widget_add_controller(item, GTK_EVENT_CONTROLLER(g));
        GtkEventController *c = gtk_event_controller_motion_new();
        g_signal_connect(c, "enter", G_CALLBACK(bar_hovered), b);
        gtk_widget_add_controller(item, c);
        gtk_widget_set_parent(item, me);
        g_object_unref(sub);
        g_free(label);
    }
    if (m && !g_signal_handler_find(m, G_SIGNAL_MATCH_FUNC | G_SIGNAL_MATCH_DATA, 0, 0, NULL, bar_model_changed, b))
        g_signal_connect_object(m, "items-changed", G_CALLBACK(bar_model_changed), b, 0);
}
static void bar_model_changed(GMenuModel *m, int at, int gone, int added, GtkPopoverMenuBar *b) {
    if (m == MB(b)->menu_model)
        gtk_popover_menu_bar__changed(b, 0);
}
void gtk_popover_menu_bar__class_init(GtkWidgetClass *c) {
    gtk_widget_class_set_layout_manager_type(c, GTK_TYPE_BOX_LAYOUT);
    gtk_widget_class_set_css_name(c, "menubar");
}
GtkWidget *gtk_popover_menu_bar_new_from_model(GMenuModel *m) {
    return g_object_new(GTK_TYPE_POPOVER_MENU_BAR, "menu-model", m, NULL);
}
gboolean gtk_popover_menu_bar_add_child(GtkPopoverMenuBar *b, GtkWidget *w, const char *id) {
    return FALSE;
}
gboolean gtk_popover_menu_bar_remove_child(GtkPopoverMenuBar *b, GtkWidget *w) {
    return FALSE;
}

/* ---- GtkMenuButton ---- */

#define B(b) GTK_MENU_BUTTON_P(b)

static void button_look(GtkMenuButton *b) {
    static const char *const arrows[] = {"pan-up-symbolic", "pan-down-symbolic", "pan-start-symbolic", "pan-end-symbolic",
                                         "open-menu-symbolic"};
    GtkWidget *box = B(b)->box;
    gboolean plain = !B(b)->child && !B(b)->icon_name && !B(b)->label;
    while (W(box)->first && W(box)->first != B(b)->child)
        gtk_box_remove(GTK_BOX(box), W(box)->first);
    while (W(box)->last && W(box)->last != B(b)->child)
        gtk_box_remove(GTK_BOX(box), W(box)->last);
    if (B(b)->child) {
        if (!W(B(b)->child)->parent)
            gtk_box_append(GTK_BOX(box), B(b)->child);
        gtk_widget_set_hexpand(B(b)->child, TRUE);
    } else if (B(b)->icon_name) {
        gtk_box_append(GTK_BOX(box), gtk_image_new_from_icon_name(B(b)->icon_name));
    } else if (B(b)->label) {
        GtkWidget *l = B(b)->use_underline ? gtk_label_new_with_mnemonic(B(b)->label) : gtk_label_new(B(b)->label);
        gtk_widget_set_hexpand(l, TRUE);
        if (B(b)->can_shrink)
            gtk_label_set_ellipsize(GTK_LABEL(l), PANGO_ELLIPSIZE_END);
        gtk_box_append(GTK_BOX(box), l);
    }
    if (B(b)->direction != GTK_ARROW_NONE || plain) {
        if (plain || B(b)->label || B(b)->always_show_arrow) {
            GtkWidget *a = g_object_new(GTK_TYPE_IMAGE, "css-name", plain && B(b)->direction == GTK_ARROW_NONE ? "image" : "arrow",
                                        "icon-name", arrows[B(b)->direction], NULL);
            const char *ways[] = {"up", "down", "left", "right", NULL};
            if (ways[B(b)->direction])
                gtk_widget_add_css_class(a, ways[B(b)->direction]);
            gtk_box_append(GTK_BOX(box), a);
        }
    }
    gtk_widget_set_halign(box, plain || B(b)->icon_name ? GTK_ALIGN_CENTER : GTK_ALIGN_FILL);
    kg_class_if(B(b)->button, "image-button", B(b)->icon_name != NULL || plain);
    kg_class_if(B(b)->button, "text-button", B(b)->label != NULL);
    kg_class_if(B(b)->button, "arrow-button", B(b)->label || B(b)->always_show_arrow);
}
static void menu_closed(GtkPopover *p, GtkMenuButton *b) {
    if (B(b)->busy)
        return;
    B(b)->busy = TRUE;
    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(B(b)->button), FALSE);
    B(b)->busy = FALSE;
    gtk_menu_button__put_active(b, FALSE);
}
static void menu_open(GtkMenuButton *b, gboolean on) {
    if (B(b)->busy)
        return;
    if (on && B(b)->make)
        B(b)->make(b, B(b)->make_data);
    if (on && !B(b)->popover)
        on = FALSE;
    B(b)->busy = TRUE;
    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(B(b)->button), on);
    if (B(b)->popover) {
        if (on)
            gtk_popover_popup(B(b)->popover);
        else
            gtk_popover_popdown(B(b)->popover);
    }
    B(b)->busy = FALSE;
    gtk_menu_button__put_active(b, on);
}
static void button_toggled(GtkToggleButton *t, GtkMenuButton *b) {
    menu_open(b, gtk_toggle_button_get_active(t));
}
void gtk_menu_button_popup(GtkMenuButton *b) {
    menu_open(b, TRUE);
}
void gtk_menu_button_popdown(GtkMenuButton *b) {
    menu_open(b, FALSE);
}
static void place_popover(GtkMenuButton *b) {
    static const GtkPositionType sides[] = {GTK_POS_TOP, GTK_POS_BOTTOM, GTK_POS_LEFT, GTK_POS_RIGHT, GTK_POS_BOTTOM};
    if (B(b)->popover)
        gtk_popover_set_position(B(b)->popover, sides[B(b)->direction]);
}
void gtk_menu_button_set_popover(GtkMenuButton *b, GtkWidget *w) {
    if ((GtkWidget *) B(b)->popover == w)
        return;
    if (B(b)->popover) {
        menu_open(b, FALSE);
        g_signal_handlers_disconnect_by_func(B(b)->popover, menu_closed, b);
        GtkWidget *old = GTK_WIDGET(g_object_ref(B(b)->popover));
        gtk_menu_button__put_popover(b, NULL);
        gtk_widget_unparent(old);
        g_object_unref(old);
    }
    if (w) {
        gtk_widget_set_parent(w, GTK_WIDGET(b));
        g_signal_connect(w, "closed", G_CALLBACK(menu_closed), b);
        gtk_menu_button__put_popover(b, GTK_POPOVER(w));
        place_popover(b);
    }
    if (!w || !GTK_IS_POPOVER_MENU(w) || gtk_popover_menu_get_menu_model(GTK_POPOVER_MENU(w)) != B(b)->menu_model)
        gtk_menu_button__put_menu_model(b, NULL);
    gtk_widget_set_sensitive(B(b)->button, w || B(b)->make);
}
void gtk_menu_button_set_menu_model(GtkMenuButton *b, GMenuModel *m) {
    if (m == B(b)->menu_model)
        return;
    if (m) {
        g_object_ref(m);
        gtk_menu_button__put_menu_model(b, m);
        gtk_menu_button_set_popover(b, gtk_popover_menu_new_from_model(m));
        g_object_unref(m);
    } else {
        gtk_menu_button_set_popover(b, NULL);
    }
}
void gtk_menu_button_set_create_popup_func(GtkMenuButton *b, GtkMenuButtonCreatePopupFunc f, gpointer data,
                                           GDestroyNotify free) {
    if (B(b)->make_free)
        B(b)->make_free(B(b)->make_data);
    B(b)->make = f;
    B(b)->make_data = data;
    B(b)->make_free = free;
    gtk_widget_set_sensitive(B(b)->button, B(b)->popover || f);
}
void gtk_menu_button_set_child(GtkMenuButton *b, GtkWidget *w) {
    if (B(b)->child == w)
        return;
    if (B(b)->child && W(B(b)->child)->parent == B(b)->box)
        gtk_box_remove(GTK_BOX(B(b)->box), B(b)->child);
    if (w) {
        gtk_menu_button__put_icon_name(b, NULL);
        gtk_menu_button__put_label(b, NULL);
    }
    gtk_menu_button__put_child(b, w);
}
static gboolean primary_key(GtkWidget *w, GVariant *args, gpointer data) {
    if (!B(w)->primary)
        return FALSE;
    gtk_menu_button_popup(GTK_MENU_BUTTON(w));
    return TRUE;
}
void gtk_menu_button__changed(GtkMenuButton *b, int prop) {
    switch (prop) {
        case P_GTK_MENU_BUTTON_LABEL:
        case P_GTK_MENU_BUTTON_ICON_NAME:
            if (B(b)->child && (B(b)->label || B(b)->icon_name))
                gtk_menu_button_set_child(b, NULL);
            if (prop == P_GTK_MENU_BUTTON_LABEL && B(b)->label && B(b)->icon_name)
                gtk_menu_button__put_icon_name(b, NULL);
            else if (prop == P_GTK_MENU_BUTTON_ICON_NAME && B(b)->icon_name && B(b)->label)
                gtk_menu_button__put_label(b, NULL);
            button_look(b);
            break;
        case P_GTK_MENU_BUTTON_CHILD:
        case P_GTK_MENU_BUTTON_ALWAYS_SHOW_ARROW:
        case P_GTK_MENU_BUTTON_USE_UNDERLINE:
        case P_GTK_MENU_BUTTON_CAN_SHRINK:
            button_look(b);
            break;
        case P_GTK_MENU_BUTTON_DIRECTION:
            button_look(b);
            place_popover(b);
            break;
        case P_GTK_MENU_BUTTON_HAS_FRAME:
            gtk_button_set_has_frame(GTK_BUTTON(B(b)->button), B(b)->has_frame);
            break;
        case P_GTK_MENU_BUTTON_ACTIVE:
            menu_open(b, B(b)->active);
            break;
    }
}
static gboolean button_grab(GtkWidget *w) {
    return gtk_widget_grab_focus(B(w)->button);
}
void gtk_menu_button__init(GtkMenuButton *b) {
    B(b)->button = gtk_toggle_button_new();
    B(b)->box = gtk_box_new(ACROSS, 0);
    B(b)->direction = GTK_ARROW_DOWN;
    gtk_button_set_child(GTK_BUTTON(B(b)->button), B(b)->box);
    gtk_widget_set_halign(B(b)->box, GTK_ALIGN_FILL);
    gtk_widget_set_hexpand(B(b)->box, FALSE);
    gtk_widget_add_css_class(GTK_WIDGET(b), "popup");
    gtk_widget_set_parent(B(b)->button, GTK_WIDGET(b));
    gtk_widget_set_sensitive(B(b)->button, FALSE);
    g_signal_connect(B(b)->button, "toggled", G_CALLBACK(button_toggled), b);
    button_look(b);
}
static void menu_button_dispose(GObject *o) {
    GtkMenuButton *b = GTK_MENU_BUTTON(o);
    if (B(b)->popover)
        gtk_menu_button_set_popover(b, NULL);
    if (B(b)->make_free)
        B(b)->make_free(B(b)->make_data);
    B(b)->make_free = NULL;
    B(b)->make = NULL;
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->dispose(o);
}
void gtk_menu_button__class_init(GtkWidgetClass *c) {
    G_OBJECT_CLASS(c)->dispose = menu_button_dispose;
    c->grab_focus = button_grab;
    gtk_widget_class_set_layout_manager_type(c, GTK_TYPE_BIN_LAYOUT);
    gtk_widget_class_set_css_name(c, "menubutton");
    GtkShortcut *s = gtk_shortcut_new(gtk_keyval_trigger_new(GDK_KEY_F10, 0), gtk_callback_action_new(primary_key, NULL, NULL));
    gtk_widget_class_add_shortcut(c, s);
    g_object_unref(s);
    gtk_widget_class_set_activate_signal_from_name(c, "activate");
}
