/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Choosing fonts: a list with a search, a text to try them, and the dialogs and buttons with them. */
#include "cells.h"
#include <math.h>
#include <string.h>

G_GNUC_BEGIN_IGNORE_DEPRECATIONS

#define FW(w) GTK_FONT_CHOOSER_WIDGET_P(w)
#define SAMPLE "The quick brown fox jumps over the lazy dog."

/* ---- GtkFontChooserWidget ---- */

static int by_name(gconstpointer a, gconstpointer b) {
    return g_utf8_collate(pango_font_family_get_name(*(PangoFontFamily **) a), pango_font_family_get_name(*(PangoFontFamily **) b));
}
static PangoFontMap *map_of(GtkFontChooserWidget *w) {
    return FW(w)->map ? FW(w)->map : pango_context_get_font_map(gtk_widget_get_pango_context(GTK_WIDGET(w)));
}
/* The rows: name, the font itself, family, face */
static void fill(GtkFontChooserWidget *w) {
    PangoFontFamily **families;
    GtkListStore *s = FW(w)->fonts;
    int n;
    FW(w)->quiet = TRUE;
    gtk_list_store_clear(s);
    pango_font_map_list_families(map_of(w), &families, &n);
    qsort(families, n, sizeof *families, by_name);
    for (int i = 0; i < n; i++) {
        PangoFontFace **faces;
        int m;
        pango_font_family_list_faces(families[i], &faces, &m);
        for (int k = 0; k < m; k++) {
            if (FW(w)->filter && !FW(w)->filter(families[i], faces[k], FW(w)->filter_data))
                continue;
            if (!(FW(w)->level & GTK_FONT_CHOOSER_LEVEL_STYLE) && k)
                break;
            PangoFontDescription *d = pango_font_face_describe(faces[k]);
            const char *family = pango_font_family_get_name(families[i]);
            char *name = FW(w)->level & GTK_FONT_CHOOSER_LEVEL_STYLE
                             ? g_strdup_printf("%s %s", family, pango_font_face_get_face_name(faces[k])) : g_strdup(family);
            gtk_list_store_insert_with_values(s, NULL, -1, 0, name, 1, d, 2, families[i], 3, faces[k], -1);
            pango_font_description_free(d);
            g_free(name);
        }
        g_free(faces);
    }
    g_free(families);
    FW(w)->quiet = FALSE;
}
static gboolean fits(GtkTreeModel *m, GtkTreeIter *i, gpointer data) {
    GtkFontChooserWidget *w = data;
    const char *key = gtk_editable_get_text(GTK_EDITABLE(FW(w)->search));
    char *name;
    if (!*key)
        return TRUE;
    gtk_tree_model_get(m, i, 0, &name, -1);
    char *a = g_utf8_casefold(name ? name : "", -1), *b = g_utf8_casefold(key, -1), **words = g_strsplit(b, " ", -1);
    gboolean yes = TRUE;
    for (int k = 0; words[k]; k++)
        yes = yes && strstr(a, words[k]);
    g_strfreev(words);
    g_free(a), g_free(b), g_free(name);
    return yes;
}
/* The text below shows the font. */
static void show_font(GtkFontChooserWidget *w) {
    if (!FW(w)->font_desc)
        return;
    PangoAttrList *l = pango_attr_list_new();
    pango_attr_list_insert(l, pango_attr_font_desc_new(FW(w)->font_desc));
    pango_attr_list_insert(l, pango_attr_fallback_new(FALSE));
    gtk_entry_set_attributes(GTK_ENTRY(FW(w)->preview), l);
    pango_attr_list_unref(l);
    double size = pango_font_description_get_size(FW(w)->font_desc) / (double) PANGO_SCALE;
    if (size > 0 && fabs(gtk_spin_button_get_value(GTK_SPIN_BUTTON(FW(w)->size)) - size) > 0.01) {
        FW(w)->quiet = TRUE;
        gtk_spin_button_set_value(GTK_SPIN_BUTTON(FW(w)->size), size);
        FW(w)->quiet = FALSE;
    }
}
static void put_desc(GtkFontChooserWidget *w, const PangoFontDescription *d) {
    char *s = pango_font_description_to_string(d);
    gtk_font_chooser_widget__put_font_desc(w, (PangoFontDescription *) d);
    gtk_font_chooser_widget__put_font(w, s);
    g_free(s);
}
/* The row that is like the font that is wanted */
static void find_row(GtkFontChooserWidget *w) {
    GtkTreeModel *m = FW(w)->filtered;
    GtkTreeIter i;
    if (!FW(w)->font_desc || !gtk_tree_model_get_iter_first(m, &i))
        return;
    const char *family = pango_font_description_get_family(FW(w)->font_desc);
    GtkTreeIter best;
    int points = 0;
    do {
        PangoFontDescription *d;
        gtk_tree_model_get(m, &i, 1, &d, -1);
        if (family && !g_ascii_strcasecmp(family, pango_font_description_get_family(d))) {
            int p = 2000 - abs((int) pango_font_description_get_weight(d) - (int) pango_font_description_get_weight(FW(w)->font_desc));
            p += 1000 * (pango_font_description_get_style(d) == pango_font_description_get_style(FW(w)->font_desc));
            p += 500 * (pango_font_description_get_stretch(d) == pango_font_description_get_stretch(FW(w)->font_desc));
            if (p > points)
                points = p, best = i;
        }
        pango_font_description_free(d);
    } while (gtk_tree_model_iter_next(m, &i));
    FW(w)->quiet = TRUE;
    if (points) {
        GtkTreePath *p = gtk_tree_model_get_path(m, &best);
        gtk_tree_view_set_cursor(GTK_TREE_VIEW(FW(w)->list), p, NULL, FALSE);
        gtk_tree_view_scroll_to_cell(GTK_TREE_VIEW(FW(w)->list), p, NULL, TRUE, 0.5, 0);
        gtk_tree_path_free(p);
    }
    FW(w)->quiet = FALSE;
}
static gboolean chosen_row(GtkFontChooserWidget *w, GtkTreeIter *i) {
    return gtk_tree_selection_get_selected(gtk_tree_view_get_selection(GTK_TREE_VIEW(FW(w)->list)), NULL, i);
}
static void row_chosen(GtkTreeSelection *s, GtkFontChooserWidget *w) {
    GtkTreeIter i;
    PangoFontDescription *d;
    if (FW(w)->quiet || !chosen_row(w, &i))
        return;
    gtk_tree_model_get(FW(w)->filtered, &i, 1, &d, -1);
    pango_font_description_set_size(d, gtk_spin_button_get_value(GTK_SPIN_BUTTON(FW(w)->size)) * PANGO_SCALE);
    put_desc(w, d);
    pango_font_description_free(d);
}
static void row_used(GtkTreeView *v, GtkTreePath *p, GtkTreeViewColumn *c, GtkFontChooserWidget *w) {
    g_signal_emit_by_name(w, "font-activated", FW(w)->font);
}
static void size_chosen(GtkSpinButton *b, GtkFontChooserWidget *w) {
    if (FW(w)->quiet || !FW(w)->font_desc)
        return;
    PangoFontDescription *d = pango_font_description_copy(FW(w)->font_desc);
    pango_font_description_set_size(d, gtk_spin_button_get_value(b) * PANGO_SCALE);
    put_desc(w, d);
    pango_font_description_free(d);
}
static void searched(GtkSearchEntry *e, GtkFontChooserWidget *w) {
    gtk_tree_model_filter_refilter(GTK_TREE_MODEL_FILTER(FW(w)->filtered));
}
static void text_typed(GtkEditable *e, GtkFontChooserWidget *w) {
    gtk_font_chooser_widget__put_preview_text(w, (char *) gtk_editable_get_text(e));
}
void gtk_font_chooser_widget__changed(GtkFontChooserWidget *w, int prop) {
    GtkFontChooserWidgetFields *f = FW(w);
    switch (prop) {
    case P_GTK_FONT_CHOOSER_WIDGET_FONT:
        if (f->font) {
            PangoFontDescription *d = pango_font_description_from_string(f->font);
            if (!f->font_desc || !pango_font_description_equal(d, f->font_desc)) {
                gtk_font_chooser_widget__put_font_desc(w, d);
                find_row(w);
            }
            pango_font_description_free(d);
        }
        break;
    case P_GTK_FONT_CHOOSER_WIDGET_FONT_DESC:
        if (f->font_desc) {
            char *s = pango_font_description_to_string(f->font_desc);
            gboolean new = g_strcmp0(s, f->font) != 0;
            gtk_font_chooser_widget__put_font(w, s);
            g_free(s);
            if (new && !chosen_row(w, &(GtkTreeIter) {0}))
                find_row(w);
            show_font(w);
        }
        break;
    case P_GTK_FONT_CHOOSER_WIDGET_PREVIEW_TEXT:
        if (f->preview_text && strcmp(f->preview_text, gtk_editable_get_text(GTK_EDITABLE(f->preview))))
            gtk_editable_set_text(GTK_EDITABLE(f->preview), f->preview_text);
        break;
    case P_GTK_FONT_CHOOSER_WIDGET_SHOW_PREVIEW_ENTRY:
        gtk_widget_set_visible(f->preview, f->show_preview_entry);
        break;
    case P_GTK_FONT_CHOOSER_WIDGET_LEVEL:
        gtk_widget_set_visible(f->size, !!(f->level & GTK_FONT_CHOOSER_LEVEL_SIZE));
        fill(w);
        find_row(w);
        break;
    }
}
static void remap(GtkFontChooserWidget *w) {
    fill(w);
    find_row(w);
}
static gpointer picked(GtkFontChooserWidget *w, int column) {
    GtkTreeIter i;
    gpointer o = NULL;
    if (chosen_row(w, &i))
        gtk_tree_model_get(FW(w)->filtered, &i, column, &o, -1);
    if (o)
        g_object_unref(o); /* the list has it */
    return o;
}
static PangoFontFamily *get_family(GtkFontChooser *c) {
    return picked(GTK_FONT_CHOOSER_WIDGET(c), 2);
}
static PangoFontFace *get_face(GtkFontChooser *c) {
    return picked(GTK_FONT_CHOOSER_WIDGET(c), 3);
}
static int get_size(GtkFontChooser *c) {
    return FW(c)->font_desc ? pango_font_description_get_size(FW(c)->font_desc) : -1;
}
static void set_filter(GtkFontChooser *c, GtkFontFilterFunc f, gpointer data, GDestroyNotify free) {
    if (FW(c)->filter_free)
        FW(c)->filter_free(FW(c)->filter_data);
    FW(c)->filter = f, FW(c)->filter_data = data, FW(c)->filter_free = free;
    remap(GTK_FONT_CHOOSER_WIDGET(c));
}
static void set_map(GtkFontChooser *c, PangoFontMap *m) {
    if (g_set_object(&FW(c)->map, m))
        remap(GTK_FONT_CHOOSER_WIDGET(c));
}
static PangoFontMap *get_map(GtkFontChooser *c) {
    return FW(c)->map ? g_object_ref(FW(c)->map) : NULL;
}
void gtk_font_chooser_widget__font_chooser(GtkFontChooserIface *f) {
    f->get_font_family = get_family;
    f->get_font_face = get_face;
    f->get_font_size = get_size;
    f->set_filter_func = set_filter;
    f->set_font_map = set_map;
    f->get_font_map = get_map;
}
static void widget_dispose(GObject *o) {
    g_clear_pointer(&FW(o)->box, gtk_widget_unparent);
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->dispose(o);
}
void gtk_font_chooser_widget__finalize(GtkFontChooserWidget *w) {
    if (FW(w)->filter_free)
        FW(w)->filter_free(FW(w)->filter_data);
    g_clear_object(&FW(w)->fonts);
    g_clear_object(&FW(w)->filtered);
    g_clear_object(&FW(w)->map);
}
void gtk_font_chooser_widget__class_init(GtkWidgetClass *c) {
    G_OBJECT_CLASS(c)->dispose = widget_dispose;
    gtk_widget_class_set_layout_manager_type(GTK_WIDGET_CLASS(c), GTK_TYPE_BIN_LAYOUT);
    gtk_widget_class_set_css_name(GTK_WIDGET_CLASS(c), "fontchooser");
}
void gtk_font_chooser_widget__init(GtkFontChooserWidget *w) {
    GtkFontChooserWidgetFields *f = FW(w);
    f->level = GTK_FONT_CHOOSER_LEVEL_STYLE | GTK_FONT_CHOOSER_LEVEL_SIZE;
    f->show_preview_entry = TRUE;
    f->box = gtk_box_new(DOWN, 6);
    gtk_widget_set_parent(f->box, GTK_WIDGET(w));
    f->search = gtk_search_entry_new();
    g_object_set(f->search, "placeholder-text", _("Search font name"), NULL);
    gtk_box_append(GTK_BOX(f->box), f->search);

    f->fonts = gtk_list_store_new(4, G_TYPE_STRING, PANGO_TYPE_FONT_DESCRIPTION, PANGO_TYPE_FONT_FAMILY, PANGO_TYPE_FONT_FACE);
    f->filtered = gtk_tree_model_filter_new(GTK_TREE_MODEL(f->fonts), NULL);
    gtk_tree_model_filter_set_visible_func(GTK_TREE_MODEL_FILTER(f->filtered), fits, w, NULL);
    f->list = gtk_tree_view_new();
    GtkTreeView *v = GTK_TREE_VIEW(f->list);
    GtkCellRenderer *r = gtk_cell_renderer_text_new();
    g_object_set(r, "ellipsize", PANGO_ELLIPSIZE_END, "size-points", 13.0, "ypad", 4, "xpad", 6, NULL);
    gtk_tree_view_insert_column_with_attributes(v, -1, NULL, r, "text", 0, "font-desc", 1, NULL);
    gtk_tree_view_set_fixed_height_mode(v, FALSE);
    gtk_tree_view_set_headers_visible(v, FALSE);
    gtk_tree_view_set_enable_search(v, FALSE);
    gtk_tree_view_set_model(v, f->filtered);
    gtk_tree_selection_set_mode(gtk_tree_view_get_selection(v), GTK_SELECTION_BROWSE);
    GtkWidget *scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(scroll), GTK_POLICY_NEVER, GTK_POLICY_AUTOMATIC);
    gtk_scrolled_window_set_has_frame(GTK_SCROLLED_WINDOW(scroll), TRUE);
    gtk_widget_set_size_request(scroll, 400, 300);
    gtk_widget_set_vexpand(scroll, TRUE);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), f->list);
    gtk_box_append(GTK_BOX(f->box), scroll);

    f->preview = gtk_entry_new();
    gtk_editable_set_text(GTK_EDITABLE(f->preview), SAMPLE);
    gtk_font_chooser_widget__put_preview_text(w, SAMPLE);
    gtk_box_append(GTK_BOX(f->box), f->preview);
    f->size = gtk_spin_button_new_with_range(1, 400, 1);
    gtk_spin_button_set_value(GTK_SPIN_BUTTON(f->size), 10);
    gtk_widget_set_halign(f->size, GTK_ALIGN_END);
    gtk_box_append(GTK_BOX(f->box), f->size);
    fill(w);
    put_desc(w, pango_context_get_font_description(gtk_widget_get_pango_context(GTK_WIDGET(w))));
    find_row(w);

    g_signal_connect(f->search, "search-changed", G_CALLBACK(searched), w);
    g_signal_connect(gtk_tree_view_get_selection(v), "changed", G_CALLBACK(row_chosen), w);
    g_signal_connect(f->list, "row-activated", G_CALLBACK(row_used), w);
    g_signal_connect(f->size, "value-changed", G_CALLBACK(size_chosen), w);
    g_signal_connect(f->preview, "changed", G_CALLBACK(text_typed), w);
}

/* ---- GtkFontChooserDialog ---- */

#define FD(d) GTK_FONT_CHOOSER_DIALOG_P(d)
#define INNER(d) GTK_FONT_CHOOSER(FD(d)->inner)

static PangoFontFamily *dialog_family(GtkFontChooser *d) {
    return get_family(INNER(d));
}
static PangoFontFace *dialog_face(GtkFontChooser *d) {
    return get_face(INNER(d));
}
static int dialog_size(GtkFontChooser *d) {
    return get_size(INNER(d));
}
static void dialog_filter(GtkFontChooser *d, GtkFontFilterFunc f, gpointer data, GDestroyNotify free) {
    set_filter(INNER(d), f, data, free);
}
static void dialog_set_map(GtkFontChooser *d, PangoFontMap *m) {
    set_map(INNER(d), m);
}
static PangoFontMap *dialog_get_map(GtkFontChooser *d) {
    return get_map(INNER(d));
}
void gtk_font_chooser_dialog__font_chooser(GtkFontChooserIface *f) {
    f->get_font_family = dialog_family;
    f->get_font_face = dialog_face;
    f->get_font_size = dialog_size;
    f->set_filter_func = dialog_filter;
    f->set_font_map = dialog_set_map;
    f->get_font_map = dialog_get_map;
}
static void dialog_used(GtkFontChooser *c, const char *font, GtkDialog *d) {
    g_signal_emit_by_name(d, "font-activated", font);
    gtk_dialog_response(d, GTK_RESPONSE_OK);
}
void gtk_font_chooser_dialog__init(GtkFontChooserDialog *d) {
    static const char *const same[] = {"font", "font-desc", "language", "level", "preview-text", "show-preview-entry"};
    FD(d)->inner = gtk_font_chooser_widget_new();
    for (int i = 0; i < (int) G_N_ELEMENTS(same); i++)
        g_object_bind_property(FD(d)->inner, same[i], d, same[i], G_BINDING_BIDIRECTIONAL | G_BINDING_SYNC_CREATE);
    gtk_widget_set_margin_start(FD(d)->inner, 12);
    gtk_widget_set_margin_end(FD(d)->inner, 12);
    gtk_widget_set_margin_top(FD(d)->inner, 12);
    gtk_widget_set_margin_bottom(FD(d)->inner, 12);
    gtk_box_append(GTK_BOX(gtk_dialog_get_content_area(GTK_DIALOG(d))), FD(d)->inner);
    g_signal_connect(FD(d)->inner, "font-activated", G_CALLBACK(dialog_used), d);
}
GtkWidget *gtk_font_chooser_dialog_new(const char *title, GtkWindow *parent) {
    GtkWidget *w = g_object_new(GTK_TYPE_FONT_CHOOSER_DIALOG, "title", title ? title : _("Pick a Font"), "transient-for",
                                parent, "use-header-bar", TRUE, NULL);
    gtk_dialog_add_buttons(GTK_DIALOG(w), _("_Cancel"), GTK_RESPONSE_CANCEL, _("_Select"), GTK_RESPONSE_OK, NULL);
    gtk_dialog_set_default_response(GTK_DIALOG(w), GTK_RESPONSE_OK);
    return w;
}

/* ---- GtkFontDialog ---- */

#define D(d) GTK_FONT_DIALOG_P(d)

static gboolean wanted(const PangoFontFamily *family, const PangoFontFace *face, gpointer d) {
    GtkFilter *f = D(d)->filter;
    return !f || gtk_filter_match(f, G_OBJECT(face)) || gtk_filter_match(f, G_OBJECT(family));
}
static GtkWidget *font_dialog(GtkFontDialog *d, GtkWindow *parent, const PangoFontDescription *from, GtkFontChooserLevel level) {
    GtkWidget *w = gtk_font_chooser_dialog_new(D(d)->title, parent);
    if (D(d)->font_map)
        dialog_set_map(GTK_FONT_CHOOSER(w), D(d)->font_map);
    if (D(d)->filter)
        dialog_filter(GTK_FONT_CHOOSER(w), wanted, g_object_ref(d), g_object_unref);
    g_object_set(w, "level", level, NULL);
    if (from)
        g_object_set(w, "font-desc", from, NULL);
    return w;
}
static void take_family(GtkWidget *w, GTask *t) {
    PangoFontFamily *f = dialog_family(GTK_FONT_CHOOSER(w));
    g_task_return_pointer(t, f ? g_object_ref(f) : NULL, g_object_unref);
}
static void take_face(GtkWidget *w, GTask *t) {
    PangoFontFace *f = dialog_face(GTK_FONT_CHOOSER(w));
    g_task_return_pointer(t, f ? g_object_ref(f) : NULL, g_object_unref);
}
static void take_font(GtkWidget *w, GTask *t) {
    const PangoFontDescription *d = FW(FD(w)->inner)->font_desc;
    g_task_return_pointer(t, pango_font_description_copy(d), (GDestroyNotify) pango_font_description_free);
}
void gtk_font_dialog_choose_family(GtkFontDialog *d, GtkWindow *parent, PangoFontFamily *from, GCancellable *c,
                                   GAsyncReadyCallback f, gpointer data) {
    PangoFontDescription *p = pango_font_description_new();
    if (from)
        pango_font_description_set_family(p, pango_font_family_get_name(from));
    kg_ask(d, font_dialog(d, parent, from ? p : NULL, GTK_FONT_CHOOSER_LEVEL_FAMILY), parent, D(d)->modal, c, f, data, take_family);
    pango_font_description_free(p);
}
void gtk_font_dialog_choose_face(GtkFontDialog *d, GtkWindow *parent, PangoFontFace *from, GCancellable *c,
                                 GAsyncReadyCallback f, gpointer data) {
    PangoFontDescription *p = from ? pango_font_face_describe(from) : NULL;
    kg_ask(d, font_dialog(d, parent, p, GTK_FONT_CHOOSER_LEVEL_STYLE), parent, D(d)->modal, c, f, data, take_face);
    pango_font_description_free(p);
}
#define STYLE_AND_SIZE (GTK_FONT_CHOOSER_LEVEL_STYLE | GTK_FONT_CHOOSER_LEVEL_SIZE)
void gtk_font_dialog_choose_font(GtkFontDialog *d, GtkWindow *parent, PangoFontDescription *from, GCancellable *c,
                                 GAsyncReadyCallback f, gpointer data) {
    kg_ask(d, font_dialog(d, parent, from, STYLE_AND_SIZE), parent, D(d)->modal, c, f, data, take_font);
}
void gtk_font_dialog_choose_font_and_features(GtkFontDialog *d, GtkWindow *parent, PangoFontDescription *from,
                                              GCancellable *c, GAsyncReadyCallback f, gpointer data) {
    gtk_font_dialog_choose_font(d, parent, from, c, f, data);
}
PangoFontFamily *gtk_font_dialog_choose_family_finish(GtkFontDialog *d, GAsyncResult *r, GError **error) {
    return g_task_propagate_pointer(G_TASK(r), error);
}
PangoFontFace *gtk_font_dialog_choose_face_finish(GtkFontDialog *d, GAsyncResult *r, GError **error) {
    return g_task_propagate_pointer(G_TASK(r), error);
}
PangoFontDescription *gtk_font_dialog_choose_font_finish(GtkFontDialog *d, GAsyncResult *r, GError **error) {
    return g_task_propagate_pointer(G_TASK(r), error);
}
gboolean gtk_font_dialog_choose_font_and_features_finish(GtkFontDialog *d, GAsyncResult *r, PangoFontDescription **font,
                                                         char **features, PangoLanguage **language, GError **error) {
    PangoFontDescription *p = g_task_propagate_pointer(G_TASK(r), error);
    if (!p)
        return FALSE;
    if (font)
        *font = p;
    else
        pango_font_description_free(p);
    if (features)
        *features = g_strdup("");
    if (language)
        *language = pango_language_get_default();
    return TRUE;
}

/* ---- Buttons that show a font and ask for another ---- */

static GtkWindow *window_of(gpointer w) {
    GtkRoot *r = gtk_widget_get_root(w);
    return GTK_IS_WINDOW(r) ? GTK_WINDOW(r) : NULL;
}
static GtkWidget *font_button(GtkWidget *w, GtkWidget **name, GtkWidget **size, GCallback clicked) {
    GtkWidget *b = gtk_button_new(), *box = gtk_box_new(ACROSS, 0);
    *name = gtk_label_new("");
    *size = gtk_label_new("");
    gtk_widget_set_hexpand(*name, TRUE);
    gtk_widget_add_css_class(b, "font");
    gtk_box_append(GTK_BOX(box), *name);
    GtkWidget *second = gtk_box_new(ACROSS, 0);
    gtk_box_append(GTK_BOX(second), gtk_separator_new(DOWN));
    gtk_box_append(GTK_BOX(second), *size);
    gtk_box_append(GTK_BOX(box), second);
    gtk_widget_set_hexpand(w, FALSE);
    gtk_button_set_child(GTK_BUTTON(b), box);
    gtk_widget_set_parent(b, w);
    g_signal_connect(b, "clicked", clicked, w);
    return b;
}
/* "Sans Bold", and "12" */
static void show_name(const PangoFontDescription *d, GtkWidget *name, GtkWidget *size, gboolean use_font, gboolean use_size) {
    PangoAttrList *l = NULL;
    if (!d) {
        gtk_label_set_text(GTK_LABEL(name), _("None"));
        gtk_widget_set_visible(W(size)->parent, FALSE);
    } else {
        PangoFontDescription *plain = pango_font_description_copy(d);
        char number[32];
        g_snprintf(number, sizeof number, "%g", pango_font_description_get_size(d) / (double) PANGO_SCALE);
        if (use_font) {
            if (!use_size)
                pango_font_description_unset_fields(plain, PANGO_FONT_MASK_SIZE);
            l = pango_attr_list_new();
            pango_attr_list_insert(l, pango_attr_font_desc_new(plain));
        }
        pango_font_description_unset_fields(plain, PANGO_FONT_MASK_SIZE);
        char *s = pango_font_description_to_string(plain);
        /* The usual style isn't in there. */
        gboolean usual = !(pango_font_description_get_set_fields(d) & (PANGO_FONT_MASK_WEIGHT | PANGO_FONT_MASK_STYLE)) ||
                         (pango_font_description_get_weight(d) == PANGO_WEIGHT_NORMAL &&
                          pango_font_description_get_style(d) == PANGO_STYLE_NORMAL);
        char *all = usual ? g_strconcat(s, " Regular", NULL) : g_strdup(s);
        gtk_label_set_text(GTK_LABEL(name), all);
        gtk_label_set_text(GTK_LABEL(size), number);
        g_free(s), g_free(all);
        pango_font_description_free(plain);
    }
    gtk_label_set_attributes(GTK_LABEL(name), l);
    g_clear_pointer(&l, pango_attr_list_unref);
}
static void button_class(GtkWidgetClass *c) {
    gtk_widget_class_set_layout_manager_type(c, GTK_TYPE_BIN_LAYOUT);
    gtk_widget_class_set_css_name(c, "fontbutton");
    gtk_widget_class_set_activate_signal_from_name(c, "activate");
}

#define DB(b) GTK_FONT_DIALOG_BUTTON_P(b)
static void show_new(GtkFontDialogButton *b) {
    gtk_widget_set_visible(DB(b)->number, DB(b)->level >= GTK_FONT_LEVEL_FONT);
    show_name(DB(b)->font_desc, DB(b)->name, DB(b)->number, DB(b)->use_font, DB(b)->use_size);
    gtk_widget_set_sensitive(DB(b)->button, DB(b)->dialog != NULL);
}
static void got_font(GObject *d, GAsyncResult *r, gpointer data) {
    PangoFontDescription *p = gtk_font_dialog_choose_font_finish(GTK_FONT_DIALOG(d), r, NULL);
    if (p)
        gtk_font_dialog_button__put_font_desc(data, p);
    pango_font_description_free(p);
    g_object_unref(data);
}
static void got_family(GObject *d, GAsyncResult *r, gpointer data) {
    PangoFontFamily *f = gtk_font_dialog_choose_family_finish(GTK_FONT_DIALOG(d), r, NULL);
    if (f) {
        PangoFontDescription *p = pango_font_description_new();
        pango_font_description_set_family(p, pango_font_family_get_name(f));
        gtk_font_dialog_button__put_font_desc(data, p);
        pango_font_description_free(p);
        g_object_unref(f);
    }
    g_object_unref(data);
}
static void got_face(GObject *d, GAsyncResult *r, gpointer data) {
    PangoFontFace *f = gtk_font_dialog_choose_face_finish(GTK_FONT_DIALOG(d), r, NULL);
    if (f) {
        PangoFontDescription *p = pango_font_face_describe(f);
        gtk_font_dialog_button__put_font_desc(data, p);
        pango_font_description_free(p);
        g_object_unref(f);
    }
    g_object_unref(data);
}
static void new_asks(GtkWidget *w, GtkFontDialogButton *b) {
    GtkFontDialog *d = DB(b)->dialog;
    if (!d)
        return;
    GtkFontChooserLevel l = DB(b)->level == GTK_FONT_LEVEL_FAMILY ? GTK_FONT_CHOOSER_LEVEL_FAMILY
                            : DB(b)->level == GTK_FONT_LEVEL_FACE ? GTK_FONT_CHOOSER_LEVEL_STYLE
                                                                  : STYLE_AND_SIZE;
    kg_ask(d, font_dialog(d, window_of(b), DB(b)->font_desc, l), window_of(b), D(d)->modal, NULL,
           l == GTK_FONT_CHOOSER_LEVEL_FAMILY  ? got_family
           : l == GTK_FONT_CHOOSER_LEVEL_STYLE ? got_face
                                               : got_font,
           g_object_ref(b),
           l == GTK_FONT_CHOOSER_LEVEL_FAMILY  ? take_family
           : l == GTK_FONT_CHOOSER_LEVEL_STYLE ? take_face
                                               : take_font);
}
void gtk_font_dialog_button__changed(GtkFontDialogButton *b, int prop) {
    show_new(b);
}
static void new_activate(GtkFontDialogButton *b) {
    gtk_widget_activate(DB(b)->button);
}
static void new_dispose(GObject *o) {
    g_clear_pointer(&DB(o)->button, gtk_widget_unparent);
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->dispose(o);
}
void gtk_font_dialog_button__class_init(GtkFontDialogButtonClass *c) {
    G_OBJECT_CLASS(c)->dispose = new_dispose;
    button_class(GTK_WIDGET_CLASS(c));
    g_signal_override_class_handler("activate", G_TYPE_FROM_CLASS(c), G_CALLBACK(new_activate));
}
void gtk_font_dialog_button__init(GtkFontDialogButton *b) {
    DB(b)->level = GTK_FONT_LEVEL_FONT;
    DB(b)->button = font_button(GTK_WIDGET(b), &DB(b)->name, &DB(b)->number, G_CALLBACK(new_asks));
    DB(b)->font_desc = pango_font_description_from_string("Sans 12");
    show_new(b);
}

#define OB(b) GTK_FONT_BUTTON_P(b)
static void show_old(GtkFontButton *b) {
    gtk_widget_set_visible(OB(b)->number, !!(OB(b)->level & GTK_FONT_CHOOSER_LEVEL_SIZE));
    show_name(OB(b)->font_desc, OB(b)->name, OB(b)->number, OB(b)->use_font, OB(b)->use_size);
}
void gtk_font_button__changed(GtkFontButton *b, int prop) {
    if (prop == P_GTK_FONT_BUTTON_FONT && OB(b)->font) {
        PangoFontDescription *d = pango_font_description_from_string(OB(b)->font);
        if (!OB(b)->font_desc || !pango_font_description_equal(d, OB(b)->font_desc))
            gtk_font_button__put_font_desc(b, d);
        pango_font_description_free(d);
    } else if (prop == P_GTK_FONT_BUTTON_FONT_DESC && OB(b)->font_desc) {
        char *s = pango_font_description_to_string(OB(b)->font_desc);
        gtk_font_button__put_font(b, s);
        g_free(s);
    }
    show_old(b);
}
static void old_response(GtkDialog *d, int id, GtkFontButton *b) {
    if (id == GTK_RESPONSE_OK) {
        gtk_font_button__put_font_desc(b, FW(FD(d)->inner)->font_desc);
        g_signal_emit_by_name(b, "font-set");
    }
    gtk_window_destroy(GTK_WINDOW(d));
}
static void old_asks(GtkWidget *w, GtkFontButton *b) {
    GtkWidget *d = gtk_font_chooser_dialog_new(OB(b)->title, window_of(b));
    gtk_window_set_modal(GTK_WINDOW(d), OB(b)->modal);
    if (OB(b)->filter)
        dialog_filter(GTK_FONT_CHOOSER(d), OB(b)->filter, OB(b)->filter_data, NULL);
    if (OB(b)->map)
        dialog_set_map(GTK_FONT_CHOOSER(d), OB(b)->map);
    g_object_set(d, "level", OB(b)->level, "show-preview-entry", OB(b)->show_preview_entry, "font-desc", OB(b)->font_desc, NULL);
    if (OB(b)->preview_text)
        g_object_set(d, "preview-text", OB(b)->preview_text, NULL);
    g_signal_connect_object(d, "response", G_CALLBACK(old_response), b, 0);
    gtk_window_present(GTK_WINDOW(d));
}
static int old_size(GtkFontChooser *b) {
    return OB(b)->font_desc ? pango_font_description_get_size(OB(b)->font_desc) : -1;
}
static PangoFontFamily *old_family(GtkFontChooser *b) {
    const char *name = OB(b)->font_desc ? pango_font_description_get_family(OB(b)->font_desc) : NULL;
    return name ? pango_font_map_get_family(OB(b)->map ? OB(b)->map : pango_cairo_font_map_get_default(), name) : NULL;
}
static PangoFontFace *old_face(GtkFontChooser *b) {
    PangoFontFamily *f = old_family(b);
    return f ? pango_font_family_get_face(f, NULL) : NULL;
}
static void old_filter(GtkFontChooser *b, GtkFontFilterFunc f, gpointer data, GDestroyNotify free) {
    if (OB(b)->filter_free)
        OB(b)->filter_free(OB(b)->filter_data);
    OB(b)->filter = f, OB(b)->filter_data = data, OB(b)->filter_free = free;
}
static void old_set_map(GtkFontChooser *b, PangoFontMap *m) {
    g_set_object(&OB(b)->map, m);
}
static PangoFontMap *old_get_map(GtkFontChooser *b) {
    return OB(b)->map ? g_object_ref(OB(b)->map) : NULL;
}
void gtk_font_button__font_chooser(GtkFontChooserIface *f) {
    f->get_font_size = old_size;
    f->get_font_family = old_family;
    f->get_font_face = old_face;
    f->set_filter_func = old_filter;
    f->set_font_map = old_set_map;
    f->get_font_map = old_get_map;
}
static void old_activate(GtkFontButton *b) {
    gtk_widget_activate(OB(b)->button);
}
static void old_dispose(GObject *o) {
    g_clear_pointer(&OB(o)->button, gtk_widget_unparent);
    old_filter(GTK_FONT_CHOOSER(o), NULL, NULL, NULL);
    g_clear_object(&OB(o)->map);
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->dispose(o);
}
void gtk_font_button__class_init(GtkWidgetClass *c) {
    G_OBJECT_CLASS(c)->dispose = old_dispose;
    button_class(GTK_WIDGET_CLASS(c));
    g_signal_override_class_handler("activate", G_TYPE_FROM_CLASS(c), G_CALLBACK(old_activate));
}
void gtk_font_button__init(GtkFontButton *b) {
    OB(b)->modal = OB(b)->show_preview_entry = TRUE;
    OB(b)->level = STYLE_AND_SIZE;
    OB(b)->button = font_button(GTK_WIDGET(b), &OB(b)->name, &OB(b)->number, G_CALLBACK(old_asks));
    gtk_font_button__put_font(b, "Sans 12");
}
GtkWidget *gtk_font_button_new_with_font(const char *font) {
    return g_object_new(GTK_TYPE_FONT_BUTTON, "font", font, NULL);
}
