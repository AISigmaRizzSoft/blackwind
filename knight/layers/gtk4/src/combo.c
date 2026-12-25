/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* GtkComboBox, GtkComboBoxText and GtkEntryCompletion: a tree view that pops up. */
#include "cells.h"
#include <string.h>

G_GNUC_BEGIN_IGNORE_DEPRECATIONS

/* ---- GtkComboBox ---- */

#define B(b) GTK_COMBO_BOX_P(b)

static GtkCellArea *combo_area(GtkCellLayout *l) {
    return gtk_cell_layout_get_area(GTK_CELL_LAYOUT(B(l)->cells));
}
void gtk_combo_box__cell_layout(GtkCellLayoutIface *f) {
    f->get_area = combo_area;
}
void kg_combo_cells(GtkComboBox *b) {
    gtk_widget_queue_resize(B(b)->cells);
    if (B(b)->column)
        gtk_tree_view_column_queue_resize(B(b)->column);
}

static GtkTreePath *active_path(GtkComboBox *b) {
    return B(b)->row ? gtk_tree_row_reference_get_path(B(b)->row) : NULL;
}
static void sensitivity(GtkComboBox *b) {
    GtkTreeIter i;
    gboolean some = B(b)->model && gtk_tree_model_get_iter_first(B(b)->model, &i);
    gtk_widget_set_sensitive(B(b)->button, B(b)->button_sensitivity == GTK_SENSITIVITY_ON ||
                                               (B(b)->button_sensitivity == GTK_SENSITIVITY_AUTO && some));
}
static void choose(GtkComboBox *b, GtkTreePath *p) {
    GtkComboBoxFields *f = B(b);
    GtkTreePath *old = active_path(b);
    gboolean same = old && p ? !gtk_tree_path_compare(old, p) : !old && !p && !f->row;
    gtk_tree_path_free(old);
    if (same)
        return;
    g_clear_pointer(&f->row, gtk_tree_row_reference_free);
    if (p && f->model)
        f->row = gtk_tree_row_reference_new(f->model, p);
    if (f->model)
        gtk_cell_view_set_displayed_row(GTK_CELL_VIEW(f->cells), f->row ? p : NULL);
    GObject *o = g_object_ref(G_OBJECT(b));
    g_signal_emit_by_name(b, "changed");
    g_object_notify(o, "active");
    if (f->id_column >= 0)
        g_object_notify(o, "active-id");
    g_object_unref(o);
}
int gtk_combo_box_get_active(GtkComboBox *b) {
    GtkTreePath *p = active_path(b);
    int at = p ? gtk_tree_path_get_indices(p)[0] : -1;
    gtk_tree_path_free(p);
    return at;
}
void gtk_combo_box_set_active(GtkComboBox *b, int at) {
    /* While it is made, the model may come after this. */
    B(b)->wanted = B(b)->model ? -1 : at;
    GtkTreePath *p = at >= 0 ? gtk_tree_path_new_from_indices(at, -1) : NULL;
    choose(b, p);
    gtk_tree_path_free(p);
}
gboolean gtk_combo_box_get_active_iter(GtkComboBox *b, GtkTreeIter *i) {
    GtkTreePath *p = active_path(b);
    gboolean there = p && gtk_tree_model_get_iter(B(b)->model, i, p);
    gtk_tree_path_free(p);
    return there;
}
void gtk_combo_box_set_active_iter(GtkComboBox *b, GtkTreeIter *i) {
    GtkTreePath *p = i ? gtk_tree_model_get_path(B(b)->model, i) : NULL;
    choose(b, p);
    gtk_tree_path_free(p);
}
const char *gtk_combo_box_get_active_id(GtkComboBox *b) {
    GtkTreeIter i;
    char *id = NULL;
    if (B(b)->id_column < 0 || !gtk_combo_box_get_active_iter(b, &i))
        return NULL;
    gtk_tree_model_get(B(b)->model, &i, B(b)->id_column, &id, -1);
    const char *kept = g_intern_string(id);
    g_free(id);
    return kept;
}
gboolean gtk_combo_box_set_active_id(GtkComboBox *b, const char *id) {
    GtkTreeIter i;
    if (!id) {
        gtk_combo_box_set_active(b, -1);
        return TRUE;
    }
    if (!B(b)->model) {
        g_free(B(b)->wanted_id);
        B(b)->wanted_id = g_strdup(id);
        return FALSE;
    }
    if (B(b)->id_column < 0 || !gtk_tree_model_get_iter_first(B(b)->model, &i))
        return FALSE;
    do {
        char *s = NULL;
        gtk_tree_model_get(B(b)->model, &i, B(b)->id_column, &s, -1);
        gboolean same = s && !strcmp(s, id);
        g_free(s);
        if (same) {
            gtk_combo_box_set_active_iter(b, &i);
            return TRUE;
        }
    } while (gtk_tree_model_iter_next(B(b)->model, &i));
    return FALSE;
}

static void rows_changed(GtkComboBox *b) {
    sensitivity(b);
    gtk_widget_queue_resize(B(b)->cells);
}
static void row_gone(GtkTreeModel *m, GtkTreePath *p, GtkComboBox *b) {
    if (B(b)->row && !gtk_tree_row_reference_valid(B(b)->row)) {
        g_clear_pointer(&B(b)->row, gtk_tree_row_reference_free);
        g_signal_emit_by_name(b, "changed");
        g_object_notify(G_OBJECT(b), "active");
    }
    rows_changed(b);
}
static void row_new(GtkTreeModel *m, GtkTreePath *p, GtkTreeIter *i, GtkComboBox *b) {
    rows_changed(b);
}
static void row_other(GtkTreeModel *m, GtkTreePath *p, GtkTreeIter *i, GtkComboBox *b) {
    GtkTreePath *own = active_path(b);
    if (own && !gtk_tree_path_compare(own, p)) {
        gtk_widget_queue_resize(B(b)->cells);
        if (B(b)->has_entry)
            g_signal_emit_by_name(b, "changed");
    }
    gtk_tree_path_free(own);
}
static void combo_model(GtkComboBox *b) {
    GtkComboBoxFields *f = B(b);
    if (f->of == f->model)
        return;
    gboolean had = f->row != NULL;
    if (f->of) {
        g_signal_handlers_disconnect_by_data(f->of, b);
        g_clear_pointer(&f->row, gtk_tree_row_reference_free);
    }
    g_set_object(&f->of, f->model);
    gtk_cell_view_set_model(GTK_CELL_VIEW(f->cells), f->model);
    if (f->list)
        gtk_tree_view_set_model(GTK_TREE_VIEW(f->list), f->model);
    if (f->model) {
        /* References must know first. */
        GtkTreePath *p = gtk_tree_path_new_first();
        gtk_tree_row_reference_free(gtk_tree_row_reference_new(f->model, p));
        gtk_tree_path_free(p);
        g_signal_connect_after(f->model, "row-deleted", G_CALLBACK(row_gone), b);
        g_signal_connect(f->model, "row-inserted", G_CALLBACK(row_new), b);
        g_signal_connect(f->model, "row-changed", G_CALLBACK(row_other), b);
    }
    if (had)
        g_signal_emit_by_name(b, "changed");
    if (f->model && f->wanted >= 0)
        gtk_combo_box_set_active(b, f->wanted);
    if (f->model && f->wanted_id && gtk_combo_box_set_active_id(b, f->wanted_id))
        g_clear_pointer(&f->wanted_id, g_free);
    sensitivity(b);
}

/* What pops up */
static void used(GtkTreeView *list, GtkTreePath *p, GtkTreeViewColumn *c, GtkComboBox *b) {
    GtkTreePath *own = gtk_tree_path_copy(p);
    g_object_ref(b);
    gtk_combo_box_popdown(b);
    choose(b, own);
    if (g_object_class_find_property(G_OBJECT_GET_CLASS(b), "editing-canceled") && gtk_widget_has_css_class(GTK_WIDGET(b), "cell-editor"))
        gtk_cell_editable_editing_done(GTK_CELL_EDITABLE(b)), gtk_cell_editable_remove_widget(GTK_CELL_EDITABLE(b));
    g_object_unref(b);
    gtk_tree_path_free(own);
}
static gboolean separates(GtkTreeModel *m, GtkTreeIter *i, gpointer b) {
    return B(b)->separates && B(b)->separates(m, i, B(b)->separates_data);
}
static void closed(GtkComboBox *b) {
    if (gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(B(b)->button)))
        gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(B(b)->button), FALSE);
    gtk_combo_box__put_popup_shown(b, FALSE);
}
static void make_popup(GtkComboBox *b) {
    GtkComboBoxFields *f = B(b);
    f->popup = gtk_popover_new();
    gtk_widget_add_css_class(f->popup, "menu");
    gtk_popover_set_has_arrow(GTK_POPOVER(f->popup), FALSE);
    gtk_widget_set_halign(f->popup, GTK_ALIGN_START);
    f->list = gtk_tree_view_new();
    GtkTreeView *v = GTK_TREE_VIEW(f->list);
    gtk_tree_view_set_headers_visible(v, FALSE);
    gtk_tree_view_set_hover_selection(v, TRUE);
    gtk_tree_view_set_activate_on_single_click(v, TRUE);
    gtk_tree_selection_set_mode(gtk_tree_view_get_selection(v), GTK_SELECTION_BROWSE);
    gtk_tree_view_set_row_separator_func(v, separates, b, NULL);
    gtk_tree_view_set_level_indentation(v, 12);
    f->column = gtk_tree_view_column_new_with_area(combo_area(GTK_CELL_LAYOUT(b)));
    gtk_tree_view_append_column(v, f->column);
    gtk_tree_view_set_model(v, f->model);
    f->scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(f->scroll), GTK_POLICY_NEVER, GTK_POLICY_AUTOMATIC);
    gtk_scrolled_window_set_max_content_height(GTK_SCROLLED_WINDOW(f->scroll), 400);
    gtk_scrolled_window_set_propagate_natural_height(GTK_SCROLLED_WINDOW(f->scroll), TRUE);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(f->scroll), f->list);
    gtk_popover_set_child(GTK_POPOVER(f->popup), f->scroll);
    gtk_widget_set_parent(f->popup, GTK_WIDGET(b));
    g_signal_connect(f->list, "row-activated", G_CALLBACK(used), b);
    g_signal_connect_swapped(f->popup, "closed", G_CALLBACK(closed), b);
}
static void popup(GtkComboBox *b) {
    GtkComboBoxFields *f = B(b);
    GtkTreeIter i;
    if (!f->model || !gtk_tree_model_get_iter_first(f->model, &i)) {
        closed(b);
        return;
    }
    if (!f->popup)
        make_popup(b);
    gtk_tree_view_expand_all(GTK_TREE_VIEW(f->list));
    gtk_widget_set_size_request(f->scroll, gtk_widget_get_width(GTK_WIDGET(b)) - 10, -1);
    GtkTreePath *p = active_path(b);
    if (p)
        gtk_tree_view_set_cursor(GTK_TREE_VIEW(f->list), p, NULL, FALSE);
    else
        gtk_tree_selection_unselect_all(gtk_tree_view_get_selection(GTK_TREE_VIEW(f->list)));
    gtk_tree_path_free(p);
    gtk_popover_popup(GTK_POPOVER(f->popup));
    gtk_widget_grab_focus(f->list);
    if (!gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(f->button)))
        gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(f->button), TRUE);
    gtk_combo_box__put_popup_shown(b, TRUE);
}
static gboolean popdown(GtkComboBox *b) {
    if (!B(b)->popup || !gtk_widget_get_visible(B(b)->popup))
        return FALSE;
    gtk_popover_popdown(GTK_POPOVER(B(b)->popup));
    return TRUE;
}
void gtk_combo_box_popup(GtkComboBox *b) {
    g_signal_emit_by_name(b, "popup");
}
void gtk_combo_box_popup_for_device(GtkComboBox *b, GdkDevice *d) {
    popup(b);
}
void gtk_combo_box_popdown(GtkComboBox *b) {
    popdown(b);
}
static void toggled(GtkToggleButton *t, GtkComboBox *b) {
    if (gtk_toggle_button_get_active(t) == B(b)->popup_shown)
        return;
    if (gtk_toggle_button_get_active(t))
        popup(b);
    else
        popdown(b);
}
static gboolean step(GtkComboBox *b, int from, int by) {
    int n = B(b)->model ? gtk_tree_model_iter_n_children(B(b)->model, NULL) : 0;
    GtkTreeIter i;
    for (int at = from; at >= 0 && at < n; at += by)
        if (gtk_tree_model_iter_nth_child(B(b)->model, &i, NULL, at) && !separates(B(b)->model, &i, b)) {
            gtk_combo_box_set_active(b, at);
            return TRUE;
        }
    return FALSE;
}
static void move_active(GtkComboBox *b, GtkScrollType t) {
    int now = gtk_combo_box_get_active(b), n = B(b)->model ? gtk_tree_model_iter_n_children(B(b)->model, NULL) : 0;
    switch (t) {
    case GTK_SCROLL_STEP_BACKWARD:
    case GTK_SCROLL_STEP_UP:
    case GTK_SCROLL_PAGE_UP:
        step(b, now < 0 ? n - 1 : now - 1, -1);
        break;
    case GTK_SCROLL_STEP_FORWARD:
    case GTK_SCROLL_STEP_DOWN:
    case GTK_SCROLL_PAGE_DOWN:
        step(b, now + 1, 1);
        break;
    case GTK_SCROLL_START:
        step(b, 0, 1);
        break;
    case GTK_SCROLL_END:
        step(b, n - 1, -1);
        break;
    default:
        break;
    }
}
static gboolean combo_key(GtkEventControllerKey *k, guint key, guint code, GdkModifierType m, GtkComboBox *b) {
    gboolean down = key == GDK_KEY_Down || key == GDK_KEY_KP_Down, up = key == GDK_KEY_Up || key == GDK_KEY_KP_Up;
    if (B(b)->popup_shown)
        return FALSE;
    if ((down || up) && m & GDK_ALT_MASK) {
        gtk_combo_box_popup(b);
        return TRUE;
    }
    if (down || up)
        g_signal_emit_by_name(b, "move-active", down ? GTK_SCROLL_STEP_DOWN : GTK_SCROLL_STEP_UP);
    return down || up;
}

static void entry_changed(GtkEditable *e, GtkComboBox *b);
/* With an entry, the text of the chosen row goes there. */
static char *entry_text(GtkComboBox *b, const char *path) {
    GtkTreeIter i;
    char *text = NULL;
    if (B(b)->entry_text_column >= 0 && gtk_tree_model_get_iter_from_string(B(b)->model, &i, path))
        gtk_tree_model_get(B(b)->model, &i, B(b)->entry_text_column, &text, -1);
    return text;
}
static void combo_changed(GtkComboBox *b) {
    GtkTreePath *p = active_path(b);
    if (B(b)->has_entry && p && GTK_IS_EDITABLE(B(b)->child)) {
        char *s = gtk_tree_path_to_string(p), *text = NULL;
        g_signal_emit_by_name(b, "format-entry-text", s, &text);
        g_signal_handlers_block_by_func(B(b)->child, entry_changed, b);
        gtk_editable_set_text(GTK_EDITABLE(B(b)->child), text ? text : "");
        g_signal_handlers_unblock_by_func(B(b)->child, entry_changed, b);
        g_free(s);
        g_free(text);
    }
    gtk_tree_path_free(p);
}
static void entry_changed(GtkEditable *e, GtkComboBox *b) {
    /* What is typed isn't one of the rows. */
    if (B(b)->row) {
        g_clear_pointer(&B(b)->row, gtk_tree_row_reference_free);
        g_object_notify(G_OBJECT(b), "active");
    }
    g_signal_emit_by_name(b, "changed");
}
void gtk_combo_box_set_child(GtkComboBox *b, GtkWidget *w) {
    GtkComboBoxFields *f = B(b);
    if (!f->button || f->child == w)
        return;
    GtkWidget *old = f->child;
    if (old) {
        g_signal_handlers_disconnect_by_data(old, b);
        gtk_box_remove(GTK_BOX(gtk_widget_get_parent(old)), old);
    }
    gtk_widget_set_visible(f->cells, !w && !f->has_entry);
    if (w && f->has_entry) {
        gtk_box_prepend(GTK_BOX(f->box), w);
        gtk_widget_set_hexpand(w, TRUE);
        if (GTK_IS_EDITABLE(w)) {
            gtk_widget_add_css_class(w, "combo");
            g_signal_connect(w, "changed", G_CALLBACK(entry_changed), b);
        }
    } else if (w) {
        gtk_box_prepend(GTK_BOX(gtk_button_get_child(GTK_BUTTON(f->button))), w);
        gtk_widget_set_hexpand(w, TRUE);
    }
    gtk_combo_box__put_child(b, w);
}
void gtk_combo_box__changed(GtkComboBox *b, int prop) {
    switch (prop) {
    case P_GTK_COMBO_BOX_MODEL:
        combo_model(b);
        break;
    case P_GTK_COMBO_BOX_BUTTON_SENSITIVITY:
        sensitivity(b);
        break;
    case P_GTK_COMBO_BOX_HAS_FRAME:
        gtk_button_set_has_frame(GTK_BUTTON(B(b)->button), B(b)->has_frame);
        break;
    case P_GTK_COMBO_BOX_ACTIVE_ID:
        gtk_combo_box_set_active_id(b, B(b)->active_id);
        break;
    case P_GTK_COMBO_BOX_ID_COLUMN:
        if (B(b)->wanted_id && gtk_combo_box_set_active_id(b, B(b)->wanted_id))
            g_clear_pointer(&B(b)->wanted_id, g_free);
        break;
    }
}
void gtk_combo_box_set_row_separator_func(GtkComboBox *b, GtkTreeViewRowSeparatorFunc s, gpointer data, GDestroyNotify free) {
    if (B(b)->separates_free)
        B(b)->separates_free(B(b)->separates_data);
    B(b)->separates = s;
    B(b)->separates_data = data;
    B(b)->separates_free = free;
}
GtkTreeViewRowSeparatorFunc gtk_combo_box_get_row_separator_func(GtkComboBox *b) {
    return B(b)->separates;
}

static void constructed(GObject *o) {
    GtkComboBox *b = GTK_COMBO_BOX(o);
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->constructed(o);
    if (B(b)->has_entry && !B(b)->child) {
        gtk_widget_set_visible(B(b)->cells, FALSE);
        gtk_combo_box_set_child(b, gtk_entry_new());
        gtk_widget_set_hexpand(B(b)->button, FALSE);
    }
    if (GTK_IS_COMBO_BOX_TEXT(b)) {
        if (!B(b)->model) {
            GtkListStore *m = gtk_list_store_new(2, G_TYPE_STRING, G_TYPE_STRING);
            gtk_combo_box_set_model(b, GTK_TREE_MODEL(m));
            g_object_unref(m);
        }
        gtk_combo_box_set_entry_text_column(b, 0);
        gtk_combo_box_set_id_column(b, 1);
        GtkCellRenderer *r = gtk_cell_renderer_text_new();
        gtk_cell_layout_pack_start(GTK_CELL_LAYOUT(b), r, TRUE);
        gtk_cell_layout_set_attributes(GTK_CELL_LAYOUT(b), r, "text", 0, NULL);
    } else if (B(b)->has_entry && B(b)->entry_text_column >= 0 &&
               !gtk_cell_layout_get_cells(GTK_CELL_LAYOUT(b))) {
        gtk_combo_box_set_entry_text_column(b, B(b)->entry_text_column);
    }
}
void gtk_combo_box_set_entry_text_column(GtkComboBox *b, int c) {
    gtk_combo_box__put_entry_text_column(b, c);
    GList *cells = gtk_cell_layout_get_cells(GTK_CELL_LAYOUT(b));
    if (B(b)->has_entry && !cells && !GTK_IS_COMBO_BOX_TEXT(b)) {
        GtkCellRenderer *r = gtk_cell_renderer_text_new();
        gtk_cell_layout_pack_start(GTK_CELL_LAYOUT(b), r, TRUE);
        gtk_cell_layout_set_attributes(GTK_CELL_LAYOUT(b), r, "text", c, NULL);
    }
    g_list_free(cells);
}
/* What is inside wants all of the box, but the box not all of the window. */
static void combo_expand(GtkWidget *w, gboolean *h, gboolean *v) {
    GtkWidget *c = B(w)->child;
    *h = c && gtk_widget_compute_expand(c, ACROSS);
    *v = c && gtk_widget_compute_expand(c, DOWN);
}
static gboolean mnemonic(GtkWidget *w, gboolean cycling) {
    return gtk_widget_grab_focus(B(w)->has_entry && B(w)->child ? B(w)->child : B(w)->button);
}
static gboolean grab(GtkWidget *w) {
    return mnemonic(w, FALSE);
}
static void combo_dispose(GObject *o) {
    GtkComboBox *b = GTK_COMBO_BOX(o);
    GtkComboBoxFields *f = B(b);
    if (f->of)
        g_signal_handlers_disconnect_by_data(f->of, b);
    g_clear_object(&f->of);
    g_clear_pointer(&f->row, gtk_tree_row_reference_free);
    if (f->separates_free)
        f->separates_free(f->separates_data);
    f->separates_free = NULL, f->separates = NULL;
    if (f->child)
        g_signal_handlers_disconnect_by_data(f->child, b);
    f->column = NULL;
    f->list = NULL;
    g_clear_pointer(&f->popup, gtk_widget_unparent);
    g_clear_pointer(&f->wanted_id, g_free);
    if (f->button)
        g_signal_handlers_disconnect_by_data(f->button, b);
    if (f->box) {
        gtk_combo_box__put_child(b, NULL);
        g_clear_pointer(&f->box, gtk_widget_unparent);
        f->button = NULL;
    }
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->dispose(o);
    g_clear_object(&f->cells);
}
void gtk_combo_box__init(GtkComboBox *b) {
    GtkComboBoxFields *f = B(b);
    f->active = f->id_column = f->entry_text_column = f->wanted = -1;
    f->has_frame = f->popup_fixed_width = TRUE;
    f->box = gtk_box_new(ACROSS, 0);
    gtk_widget_add_css_class(f->box, "linked");
    f->button = gtk_toggle_button_new();
    gtk_widget_add_css_class(f->button, "combo");
    gtk_widget_remove_css_class(f->button, "toggle");
    gtk_widget_set_hexpand(f->button, TRUE);
    GtkWidget *in = gtk_box_new(ACROSS, 0);
    f->cells = g_object_ref_sink(gtk_cell_view_new());
    gtk_cell_view_set_fit_model(GTK_CELL_VIEW(f->cells), TRUE);
    gtk_widget_set_hexpand(f->cells, TRUE);
    gtk_box_append(GTK_BOX(in), f->cells);
    gtk_box_append(GTK_BOX(in), g_object_new(GTK_TYPE_IMAGE, "css-name", "arrow", "icon-name", "pan-down-symbolic", NULL));
    gtk_button_set_child(GTK_BUTTON(f->button), in);
    gtk_box_append(GTK_BOX(f->box), f->button);
    gtk_widget_set_parent(f->box, GTK_WIDGET(b));
    g_signal_connect(f->button, "toggled", G_CALLBACK(toggled), b);
    GtkEventController *k = gtk_event_controller_key_new();
    g_signal_connect(k, "key-pressed", G_CALLBACK(combo_key), b);
    gtk_widget_add_controller(GTK_WIDGET(b), k);
    sensitivity(b);
}
void gtk_combo_box__class_init(GtkComboBoxClass *c) {
    GtkWidgetClass *w = GTK_WIDGET_CLASS(c);
    G_OBJECT_CLASS(c)->constructed = constructed;
    G_OBJECT_CLASS(c)->dispose = combo_dispose;
    w->mnemonic_activate = mnemonic;
    w->grab_focus = grab;
    w->compute_expand = combo_expand;
    c->changed = combo_changed;
    c->format_entry_text = entry_text;
    c->activate = gtk_combo_box_popup;
    GType t = G_TYPE_FROM_CLASS(c);
    g_signal_override_class_handler("popup", t, G_CALLBACK(popup));
    g_signal_override_class_handler("popdown", t, G_CALLBACK(popdown));
    g_signal_override_class_handler("move-active", t, G_CALLBACK(move_active));
    gtk_widget_class_set_layout_manager_type(w, GTK_TYPE_BIN_LAYOUT);
    gtk_widget_class_set_css_name(w, "combobox");
    gtk_widget_class_set_activate_signal_from_name(w, "activate");
    gtk_widget_class_set_accessible_role(w, GTK_ACCESSIBLE_ROLE_COMBO_BOX);
}

GtkWidget *gtk_combo_box_new_with_entry(void) {
    return g_object_new(GTK_TYPE_COMBO_BOX, "has-entry", TRUE, NULL);
}
GtkWidget *gtk_combo_box_new_with_model_and_entry(GtkTreeModel *m) {
    return g_object_new(GTK_TYPE_COMBO_BOX, "has-entry", TRUE, "model", m, NULL);
}

/* ---- GtkComboBoxText ---- */

GtkWidget *gtk_combo_box_text_new_with_entry(void) {
    return g_object_new(GTK_TYPE_COMBO_BOX_TEXT, "has-entry", TRUE, NULL);
}

#define STORE(b) GTK_LIST_STORE(gtk_combo_box_get_model(GTK_COMBO_BOX(b)))

void gtk_combo_box_text_insert(GtkComboBoxText *b, int at, const char *id, const char *text) {
    gtk_list_store_insert_with_values(STORE(b), NULL, at, 0, text, 1, id, -1);
    if (id && !g_strcmp0(id, B(b)->wanted_id))
        gtk_combo_box_set_active_id(GTK_COMBO_BOX(b), id);
}
void gtk_combo_box_text_append(GtkComboBoxText *b, const char *id, const char *text) {
    gtk_combo_box_text_insert(b, -1, id, text);
}
void gtk_combo_box_text_prepend(GtkComboBoxText *b, const char *id, const char *text) {
    gtk_combo_box_text_insert(b, 0, id, text);
}
void gtk_combo_box_text_insert_text(GtkComboBoxText *b, int at, const char *text) {
    gtk_combo_box_text_insert(b, at, NULL, text);
}
void gtk_combo_box_text_append_text(GtkComboBoxText *b, const char *text) {
    gtk_combo_box_text_insert(b, -1, NULL, text);
}
void gtk_combo_box_text_prepend_text(GtkComboBoxText *b, const char *text) {
    gtk_combo_box_text_insert(b, 0, NULL, text);
}
void gtk_combo_box_text_remove(GtkComboBoxText *b, int at) {
    GtkTreeIter i;
    if (gtk_tree_model_iter_nth_child(GTK_TREE_MODEL(STORE(b)), &i, NULL, at))
        gtk_list_store_remove(STORE(b), &i);
}
void gtk_combo_box_text_remove_all(GtkComboBoxText *b) {
    gtk_list_store_clear(STORE(b));
}
char *gtk_combo_box_text_get_active_text(GtkComboBoxText *b) {
    GtkTreeIter i;
    char *text = NULL;
    if (B(b)->has_entry && GTK_IS_EDITABLE(B(b)->child))
        return g_strdup(gtk_editable_get_text(GTK_EDITABLE(B(b)->child)));
    if (gtk_combo_box_get_active_iter(GTK_COMBO_BOX(b), &i))
        gtk_tree_model_get(GTK_TREE_MODEL(STORE(b)), &i, 0, &text, -1);
    return text;
}

/* ---- GtkEntryCompletion ---- */

#define E(c) GTK_ENTRY_COMPLETION_P(c)

static GtkCellArea *completion_area(GtkCellLayout *l) {
    GtkEntryCompletion *c = GTK_ENTRY_COMPLETION(l);
    if (!E(c)->cell_area)
        gtk_entry_completion__put_cell_area(c, gtk_cell_area_box_new());
    return E(c)->cell_area;
}
void gtk_entry_completion__cell_layout(GtkCellLayoutIface *f) {
    f->get_area = completion_area;
}
static char *folded(const char *s) {
    char *n = s ? g_utf8_normalize(s, -1, G_NORMALIZE_ALL) : NULL, *f = n ? g_utf8_casefold(n, -1) : NULL;
    g_free(n);
    return f;
}
static char *row_text(GtkEntryCompletion *c, GtkTreeIter *i) {
    char *s = NULL;
    if (E(c)->text_column >= 0)
        gtk_tree_model_get(E(c)->model, i, E(c)->text_column, &s, -1);
    return s;
}
static gboolean fits(GtkTreeModel *m, GtkTreeIter *i, gpointer data) {
    GtkEntryCompletion *c = data;
    if (!E(c)->key)
        return FALSE;
    if (E(c)->match)
        return E(c)->match(c, E(c)->key, i, E(c)->match_data);
    char *s = row_text(c, i), *f = folded(s);
    gboolean yes = f && g_str_has_prefix(f, E(c)->key);
    g_free(s);
    g_free(f);
    return yes;
}
static void completion_close(GtkEntryCompletion *c) {
    if (E(c)->popup)
        gtk_popover_popdown(GTK_POPOVER(E(c)->popup));
}
static gboolean completion_open(GtkEntryCompletion *c) {
    return E(c)->popup && gtk_widget_get_visible(E(c)->popup);
}
static gboolean match_selected(GtkEntryCompletion *c, GtkTreeModel *m, GtkTreeIter *i) {
    char *s = row_text(c, i);
    if (s && E(c)->entry) {
        gtk_editable_set_text(GTK_EDITABLE(E(c)->entry), s);
        gtk_editable_set_position(GTK_EDITABLE(E(c)->entry), -1);
    }
    g_free(s);
    return TRUE;
}
static void completion_used(GtkTreeView *v, GtkTreePath *p, GtkTreeViewColumn *col, GtkEntryCompletion *c) {
    GtkTreeIter i, from;
    gboolean done;
    if (!gtk_tree_model_get_iter(E(c)->filter, &i, p))
        return;
    gtk_tree_model_filter_convert_iter_to_child_iter(GTK_TREE_MODEL_FILTER(E(c)->filter), &from, &i);
    E(c)->quiet = TRUE;
    g_object_ref(c);
    completion_close(c);
    g_signal_emit_by_name(c, "match-selected", E(c)->model, &from, &done);
    E(c)->quiet = FALSE;
    g_object_unref(c);
}
static gboolean completion_key(GtkEventControllerKey *k, guint key, guint code, GdkModifierType m, GtkEntryCompletion *c) {
    GtkTreeView *v;
    GtkTreePath *p = NULL;
    if (!completion_open(c))
        return FALSE;
    v = GTK_TREE_VIEW(E(c)->list);
    GtkTreeSelection *s = gtk_tree_view_get_selection(v);
    GtkTreeIter i;
    int n = gtk_tree_model_iter_n_children(E(c)->filter, NULL), at = -1;
    if (gtk_tree_selection_get_selected(s, NULL, &i)) {
        p = gtk_tree_model_get_path(E(c)->filter, &i);
        at = gtk_tree_path_get_indices(p)[0];
    }
    gboolean done = FALSE;
    switch (key) {
    case GDK_KEY_Escape:
        completion_close(c);
        done = TRUE;
        break;
    case GDK_KEY_Return:
    case GDK_KEY_KP_Enter:
        if (p)
            completion_used(v, p, NULL, c), done = TRUE;
        else
            completion_close(c);
        break;
    case GDK_KEY_Tab:
        completion_close(c);
        break;
    case GDK_KEY_Up:
    case GDK_KEY_Down:
        at += key == GDK_KEY_Down ? 1 : at < 0 ? n : -1;
        if (at < 0 || at >= n) {
            gtk_tree_selection_unselect_all(s);
        } else {
            GtkTreePath *q = gtk_tree_path_new_from_indices(at, -1);
            gtk_tree_view_set_cursor(v, q, NULL, FALSE);
            gtk_tree_path_free(q);
        }
        done = TRUE;
        break;
    }
    gtk_tree_path_free(p);
    return done;
}
static void make_completion_popup(GtkEntryCompletion *c) {
    E(c)->popup = g_object_ref_sink(gtk_popover_new());
    gtk_popover_set_autohide(GTK_POPOVER(E(c)->popup), FALSE);
    gtk_popover_set_has_arrow(GTK_POPOVER(E(c)->popup), FALSE);
    gtk_widget_add_css_class(E(c)->popup, "menu");
    gtk_widget_set_halign(E(c)->popup, GTK_ALIGN_START);
    gtk_widget_set_can_focus(E(c)->popup, FALSE);
    E(c)->list = gtk_tree_view_new_with_model(E(c)->filter);
    GtkTreeView *v = GTK_TREE_VIEW(E(c)->list);
    gtk_tree_view_set_headers_visible(v, FALSE);
    gtk_tree_view_set_enable_search(v, FALSE);
    gtk_tree_view_set_show_expanders(v, FALSE);
    gtk_tree_view_set_hover_selection(v, TRUE);
    gtk_tree_view_set_activate_on_single_click(v, TRUE);
    gtk_widget_set_focusable(E(c)->list, FALSE);
    gtk_tree_view_append_column(v, gtk_tree_view_column_new_with_area(completion_area(GTK_CELL_LAYOUT(c))));
    g_signal_connect(v, "row-activated", G_CALLBACK(completion_used), c);
    E(c)->scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(E(c)->scroll), GTK_POLICY_NEVER, GTK_POLICY_AUTOMATIC);
    gtk_scrolled_window_set_max_content_height(GTK_SCROLLED_WINDOW(E(c)->scroll), 260);
    gtk_scrolled_window_set_propagate_natural_height(GTK_SCROLLED_WINDOW(E(c)->scroll), TRUE);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(E(c)->scroll), E(c)->list);
    gtk_popover_set_child(GTK_POPOVER(E(c)->popup), E(c)->scroll);
}
char *gtk_entry_completion_compute_prefix(GtkEntryCompletion *c, const char *key) {
    GtkTreeIter i;
    char *prefix = NULL;
    if (E(c)->text_column < 0 || !E(c)->model || !gtk_tree_model_get_iter_first(E(c)->model, &i))
        return NULL;
    do {
        char *s = row_text(c, &i);
        if (s && g_str_has_prefix(s, key)) {
            if (!prefix) {
                prefix = g_strdup(s);
            } else {
                char *a = prefix, *b = s;
                while (*a && g_utf8_get_char(a) == g_utf8_get_char(b))
                    a = g_utf8_next_char(a), b = g_utf8_next_char(b);
                *a = 0;
            }
        }
        g_free(s);
    } while (gtk_tree_model_iter_next(E(c)->model, &i));
    return prefix;
}
static gboolean insert_prefix(GtkEntryCompletion *c, const char *prefix) {
    GtkEditable *e = GTK_EDITABLE(E(c)->entry);
    const char *now = gtk_editable_get_text(e);
    if (prefix && g_str_has_prefix(prefix, now) && strlen(prefix) > strlen(now)) {
        int at = g_utf8_strlen(now, -1);
        E(c)->quiet = TRUE;
        gtk_editable_set_text(e, prefix);
        gtk_editable_select_region(e, at, -1);
        E(c)->quiet = FALSE;
    }
    return TRUE;
}
void gtk_entry_completion_insert_prefix(GtkEntryCompletion *c) {
    gboolean done;
    if (!E(c)->entry)
        return;
    char *p = gtk_entry_completion_compute_prefix(c, gtk_editable_get_text(GTK_EDITABLE(E(c)->entry)));
    if (p)
        g_signal_emit_by_name(c, "insert-prefix", p, &done);
    g_free(p);
}
void gtk_entry_completion_complete(GtkEntryCompletion *c) {
    if (!E(c)->filter || !E(c)->entry)
        return;
    g_free(E(c)->key);
    E(c)->key = folded(gtk_editable_get_text(GTK_EDITABLE(E(c)->entry)));
    gtk_tree_model_filter_refilter(GTK_TREE_MODEL_FILTER(E(c)->filter));
    int n = gtk_tree_model_iter_n_children(E(c)->filter, NULL);
    if (!n)
        g_signal_emit_by_name(c, "no-matches");
    if (!E(c)->popup_completion)
        return;
    if (!n || (n == 1 && !E(c)->popup_single_match) || !gtk_widget_get_mapped(E(c)->entry)) {
        completion_close(c);
        return;
    }
    if (!E(c)->popup)
        make_completion_popup(c);
    if (gtk_widget_get_parent(E(c)->popup) != E(c)->entry)
        gtk_widget_set_parent(E(c)->popup, E(c)->entry);
    gtk_tree_selection_unselect_all(gtk_tree_view_get_selection(GTK_TREE_VIEW(E(c)->list)));
    gtk_widget_set_size_request(E(c)->scroll, E(c)->popup_set_width ? gtk_widget_get_width(E(c)->entry) - 10 : -1, -1);
    gtk_popover_popup(GTK_POPOVER(E(c)->popup));
}
static gboolean complete_now(gpointer data) {
    GtkEntryCompletion *c = data;
    E(c)->soon = 0;
    if (E(c)->inline_completion)
        gtk_entry_completion_insert_prefix(c);
    gtk_entry_completion_complete(c);
    return G_SOURCE_REMOVE;
}
static void completion_typed(GtkEditable *e, GtkEntryCompletion *c) {
    if (E(c)->quiet)
        return;
    g_clear_handle_id(&E(c)->soon, g_source_remove);
    if ((int) g_utf8_strlen(gtk_editable_get_text(e), -1) < MAX(1, E(c)->minimum_key_length) ||
        !(gtk_widget_get_state_flags(GTK_WIDGET(e)) & GTK_STATE_FLAG_FOCUS_WITHIN))
        completion_close(c);
    else
        E(c)->soon = g_timeout_add(100, complete_now, c);
}
static void entry_gone(GtkEntryCompletion *c) {
    kg_completion_entry(c, NULL);
}
/* Called by the entry it belongs to. */
void kg_completion_entry(GtkEntryCompletion *c, GtkWidget *entry) {
    if (E(c)->entry) {
        g_signal_handlers_disconnect_by_data(E(c)->entry, c);
        g_clear_handle_id(&E(c)->soon, g_source_remove);
        if (E(c)->popup && gtk_widget_get_parent(E(c)->popup))
            gtk_widget_unparent(E(c)->popup);
        if (E(c)->keys)
            gtk_widget_remove_controller(E(c)->entry, E(c)->keys);
        E(c)->keys = NULL;
    }
    E(c)->entry = entry;
    if (entry) {
        g_signal_connect(entry, "changed", G_CALLBACK(completion_typed), c);
        E(c)->keys = gtk_event_controller_key_new();
        gtk_event_controller_set_propagation_phase(E(c)->keys, GTK_PHASE_CAPTURE);
        g_signal_connect(E(c)->keys, "key-pressed", G_CALLBACK(completion_key), c);
        gtk_widget_add_controller(entry, E(c)->keys);
        GtkEventController *f = gtk_event_controller_focus_new();
        g_signal_connect_object(f, "leave", G_CALLBACK(completion_close), c, G_CONNECT_SWAPPED);
        gtk_widget_add_controller(entry, f);
        g_signal_connect_swapped(entry, "destroy", G_CALLBACK(entry_gone), c);
    }
}
void gtk_entry_completion__changed(GtkEntryCompletion *c, int prop) {
    if (prop == P_GTK_ENTRY_COMPLETION_MODEL) {
        g_clear_object(&E(c)->filter);
        if (E(c)->model) {
            E(c)->filter = gtk_tree_model_filter_new(E(c)->model, NULL);
            gtk_tree_model_filter_set_visible_func(GTK_TREE_MODEL_FILTER(E(c)->filter), fits, c, NULL);
        }
        if (E(c)->list)
            gtk_tree_view_set_model(GTK_TREE_VIEW(E(c)->list), E(c)->filter);
    }
}
void gtk_entry_completion_set_text_column(GtkEntryCompletion *c, int column) {
    if (E(c)->text_column == column)
        return;
    gtk_entry_completion__put_text_column(c, column);
    if (!E(c)->cell) {
        E(c)->cell = gtk_cell_renderer_text_new();
        gtk_cell_layout_pack_start(GTK_CELL_LAYOUT(c), E(c)->cell, TRUE);
    }
    gtk_cell_layout_add_attribute(GTK_CELL_LAYOUT(c), E(c)->cell, "text", column);
}
void gtk_entry_completion_set_match_func(GtkEntryCompletion *c, GtkEntryCompletionMatchFunc f, gpointer data,
                                         GDestroyNotify free) {
    if (E(c)->match_free)
        E(c)->match_free(E(c)->match_data);
    E(c)->match = f;
    E(c)->match_data = data;
    E(c)->match_free = free;
}
GtkWidget *gtk_entry_completion_get_entry(GtkEntryCompletion *c) {
    return E(c)->entry;
}
const char *gtk_entry_completion_get_completion_prefix(GtkEntryCompletion *c) {
    return E(c)->key;
}
GtkEntryCompletion *gtk_entry_completion_new_with_area(GtkCellArea *a) {
    return g_object_new(GTK_TYPE_ENTRY_COMPLETION, "cell-area", a, NULL);
}
void gtk_entry_completion__init(GtkEntryCompletion *c) {
    E(c)->text_column = -1;
    E(c)->minimum_key_length = 1;
    E(c)->popup_completion = E(c)->popup_set_width = E(c)->popup_single_match = TRUE;
}
static void completion_dispose(GObject *o) {
    GtkEntryCompletion *c = GTK_ENTRY_COMPLETION(o);
    kg_completion_entry(c, NULL);
    if (E(c)->list)
        g_signal_handlers_disconnect_by_data(E(c)->list, c);
    E(c)->list = NULL;
    g_clear_object(&E(c)->popup);
    g_clear_object(&E(c)->filter);
    gtk_entry_completion_set_match_func(c, NULL, NULL, NULL);
    G_OBJECT_CLASS(g_type_class_peek(G_TYPE_OBJECT))->dispose(o);
}
void gtk_entry_completion__finalize(GtkEntryCompletion *c) {
    g_free(E(c)->key);
}
void gtk_entry_completion__class_init(GObjectClass *c) {
    c->dispose = completion_dispose;
    g_signal_override_class_handler("match-selected", G_TYPE_FROM_CLASS(c), G_CALLBACK(match_selected));
    g_signal_override_class_handler("insert-prefix", G_TYPE_FROM_CLASS(c), G_CALLBACK(insert_prefix));
}
