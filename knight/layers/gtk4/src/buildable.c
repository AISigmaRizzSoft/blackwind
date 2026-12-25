/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* What GtkBuilder does with children and tags that aren't common to all. */
#include "internal.h"
#include <libintl.h>
#include <string.h>

G_GNUC_BEGIN_IGNORE_DEPRECATIONS

/* ---- Tags ---- */

typedef struct {
    char *name, **keys, **values, *text;
    int depth;
} Row;
typedef struct {
    GPtrArray *rows;
    int depth;
} Rows;

static void row_free(gpointer data) {
    Row *r = data;
    g_free(r->name);
    g_strfreev(r->keys);
    g_strfreev(r->values);
    g_free(r->text);
    g_free(r);
}

static void row_start(GtkBuildableParseContext *c, const char *name, const char **keys, const char **values,
                      gpointer data, GError **error) {
    Rows *r = data;
    Row *row = g_new0(Row, 1);
    row->name = g_strdup(name);
    row->keys = g_strdupv((char **) keys);
    row->values = g_strdupv((char **) values);
    row->text = g_strdup("");
    row->depth = r->depth++;
    g_ptr_array_add(r->rows, row);
}
static void row_text(GtkBuildableParseContext *c, const char *text, gsize len, gpointer data, GError **error) {
    Rows *r = data;
    Row *row = r->rows->pdata[r->rows->len - 1];
    g_free(row->text);
    row->text = g_strndup(text, len);
}
static void row_end(GtkBuildableParseContext *c, const char *name, gpointer data, GError **error) {
    ((Rows *) data)->depth--;
}

static const char *get(const Row *r, const char *key) {
    for (int i = 0; r->keys[i]; i++)
        if (!strcmp(r->keys[i], key))
            return r->values[i];
    return NULL;
}
static const char *said(GtkBuilder *b, const Row *r) {
    const char *t = get(r, "translatable"), *context = get(r, "context"), *d = gtk_builder_get_translation_domain(b);
    if (!t || !strchr("yYtT1", *t) || !*r->text)
        return r->text;
    return context ? g_dpgettext2(d, context, r->text) : g_dgettext(d, r->text);
}

static gboolean known_tag(GtkBuildable *o, GObject *child, const char *tag) {
    if (!strcmp(tag, "style") || !strcmp(tag, "layout") || !strcmp(tag, "accessibility"))
        return GTK_IS_WIDGET(o);
    if (!strcmp(tag, "attributes"))
        return GTK_IS_LABEL(o) || GTK_IS_ENTRY(o) || GTK_IS_TEXT(o) || (child && GTK_IS_CELL_RENDERER(child));
    if (!strcmp(tag, "cell-packing"))
        return child && GTK_IS_CELL_RENDERER(child);
    if (!strcmp(tag, "items"))
        return GTK_IS_STRING_LIST(o) || GTK_IS_COMBO_BOX_TEXT(o) || GTK_IS_DROP_DOWN(o);
    if (!strcmp(tag, "marks"))
        return GTK_IS_SCALE(o);
    if (!strcmp(tag, "offsets"))
        return GTK_IS_LEVEL_BAR(o);
    if (!strcmp(tag, "constraints"))
        return GTK_IS_CONSTRAINT_LAYOUT(o);
    if (!strcmp(tag, "widgets"))
        return GTK_IS_SIZE_GROUP(o);
    if (!strcmp(tag, "action-widgets"))
        return GTK_IS_DIALOG(o) || GTK_IS_INFO_BAR(o);
    if (!strcmp(tag, "responses"))
        return GTK_IS_DIALOG(o);
    if (!strcmp(tag, "columns") || !strcmp(tag, "data"))
        return GTK_IS_LIST_STORE(o) || GTK_IS_TREE_STORE(o);
    if (!strcmp(tag, "mime-types") || !strcmp(tag, "patterns") || !strcmp(tag, "suffixes"))
        return GTK_IS_FILE_FILTER(o);
    return FALSE;
}

static gboolean tag_start(GtkBuildable *o, GtkBuilder *b, GObject *child, const char *tag, GtkBuildableParser *parser,
                          gpointer *data) {
    if (!known_tag(o, child, tag))
        return FALSE;
    Rows *r = g_new0(Rows, 1);
    r->rows = g_ptr_array_new_with_free_func(row_free);
    *data = r;
    *parser = (GtkBuildableParser) {row_start, row_end, row_text};
    return TRUE;
}

static const char *get_any(gconstpointer row, const char *key) {
    return get(row, key);
}
static void put_constraints(GtkBuildable *o, GtkBuilder *b, Rows *r) {
    void kg_constraint_from(GtkConstraintLayout *, GtkBuilder *, const char *tag,
                            const char *(*get)(gconstpointer, const char *), gconstpointer row);
    /* Guides first, as constraints are about them. */
    for (int guides = 1; guides >= 0; guides--)
        for (guint i = 1; i < r->rows->len; i++) {
            const Row *row = r->rows->pdata[i];
            if (guides == !strcmp(row->name, "guide"))
                kg_constraint_from(GTK_CONSTRAINT_LAYOUT(o), b, row->name, get_any, row);
        }
}
static void put_layout(GtkWidget *w, GtkBuilder *b, Rows *r) {
    GtkWidget *in = gtk_widget_get_parent(w);
    GtkLayoutManager *m = in ? gtk_widget_get_layout_manager(in) : NULL;
    GtkLayoutChild *c = m ? gtk_layout_manager_get_layout_child(m, w) : NULL;
    if (!c)
        return;
    for (guint i = 1; i < r->rows->len; i++) {
        const Row *row = r->rows->pdata[i];
        char *name = g_strdelimit(g_strdup(get(row, "name")), "_", '-');
        GParamSpec *p = name ? g_object_class_find_property(G_OBJECT_GET_CLASS(c), name) : NULL;
        GValue v = G_VALUE_INIT;
        GError *error = NULL;
        if (!p)
            g_warning("Unable to find layout property '%s' for children of layout managers of type '%s'",
                      name ? name : "", G_OBJECT_TYPE_NAME(m));
        else if (gtk_builder_value_from_string(b, p, said(b, row), &v, &error))
            g_object_set_property(G_OBJECT(c), name, &v);
        else
            g_warning("Failed to set property '%s': %s", name, error->message);
        g_clear_error(&error);
        if (G_IS_VALUE(&v))
            g_value_unset(&v);
        g_free(name);
    }
}

static void put_attributes(GtkBuildable *o, Rows *r) {
    GString *s = g_string_new(NULL);
    for (guint i = 1; i < r->rows->len; i++) {
        const Row *row = r->rows->pdata[i];
        const char *name = get(row, "name"), *value = get(row, "value"), *from = get(row, "start"), *to = get(row, "end");
        if (!name || !value)
            continue;
        if (s->len)
            g_string_append(s, ", ");
        gboolean quote = strstr(name, "font") || !strcmp(name, "family") || !strcmp(name, "language");
        gboolean truth = !strcasecmp(value, "true") || !strcasecmp(value, "yes");
        gboolean lie = !strcasecmp(value, "false") || !strcasecmp(value, "no");
        g_string_append_printf(s, "%s %s %s ", from ? from : "0", to ? to : "-1", name);
        g_string_append_printf(s, quote ? "\"%s\"" : "%s", truth ? "true" : lie ? "false" : value);
    }
    PangoAttrList *l = pango_attr_list_from_string(s->str);
    if (l)
        g_object_set(o, "attributes", l, NULL);
    else
        g_warning("Can't read these text attributes: %s", s->str);
    g_clear_pointer(&l, pango_attr_list_unref);
    g_string_free(s, TRUE);
}

/* Which column of the rows a property of a cell comes from, and where the cell stands */
static void put_cell(GtkBuildable *o, GtkBuilder *b, GtkCellRenderer *cell, const char *tag, Rows *r) {
    if (!GTK_IS_CELL_LAYOUT(o))
        return;
    GtkCellArea *a = gtk_cell_layout_get_area(GTK_CELL_LAYOUT(o));
    for (guint i = 1; i < r->rows->len; i++) {
        const Row *row = r->rows->pdata[i];
        char *name = g_strdelimit(g_strdup(get(row, "name")), "_", '-');
        if (name && !strcmp(tag, "attributes")) {
            gtk_cell_layout_add_attribute(GTK_CELL_LAYOUT(o), cell, name, atoi(row->text));
        } else if (name && a) {
            GParamSpec *p = gtk_cell_area_class_find_cell_property(GTK_CELL_AREA_GET_CLASS(a), name);
            GValue v = G_VALUE_INIT;
            if (p && gtk_builder_value_from_string(b, p, said(b, row), &v, NULL)) {
                gtk_cell_area_cell_set_property(a, cell, name, &v);
                g_value_unset(&v);
            }
        }
        g_free(name);
    }
}

static void put_columns(GtkBuildable *o, GtkBuilder *b, Rows *r) {
    GType *types = g_new0(GType, r->rows->len);
    int n = 0;
    for (guint i = 1; i < r->rows->len; i++) {
        const char *name = get(r->rows->pdata[i], "type");
        GType t = name ? gtk_builder_get_type_from_name(b, name) : 0;
        if (!t)
            g_warning("Unknown type %s specified in treemodel", name ? name : "");
        types[n++] = t ? t : G_TYPE_STRING;
    }
    if (GTK_IS_LIST_STORE(o))
        gtk_list_store_set_column_types(GTK_LIST_STORE(o), n, types);
    else
        gtk_tree_store_set_column_types(GTK_TREE_STORE(o), n, types);
    g_free(types);
}

static void put_data(GtkBuildable *o, GtkBuilder *b, Rows *r) {
    GtkTreeIter at;
    if (!GTK_IS_LIST_STORE(o))
        return;
    for (guint i = 1; i < r->rows->len; i++) {
        const Row *row = r->rows->pdata[i];
        if (row->depth == 1) {
            gtk_list_store_append(GTK_LIST_STORE(o), &at);
        } else if (get(row, "id")) {
            int column = atoi(get(row, "id"));
            GValue v = G_VALUE_INIT;
            GError *error = NULL;
            GType t = gtk_tree_model_get_column_type(GTK_TREE_MODEL(o), column);
            if (gtk_builder_value_from_string_type(b, t, said(b, row), &v, &error))
                gtk_list_store_set_value(GTK_LIST_STORE(o), &at, column, &v);
            else
                g_warning("%s", error->message);
            g_clear_error(&error);
            if (G_IS_VALUE(&v))
                g_value_unset(&v);
        }
    }
}

static int response_of(const char *s) {
    char *end;
    int n = g_ascii_strtoll(s, &end, 0);
    if (*s && !*end)
        return n;
    GEnumClass *c = g_type_class_ref(GTK_TYPE_RESPONSE_TYPE);
    GEnumValue *v = g_enum_get_value_by_nick(c, s);
    if (!v)
        v = g_enum_get_value_by_name(c, s);
    n = v ? v->value : GTK_RESPONSE_NONE;
    g_type_class_unref(c);
    return n;
}

static void put_responses(GtkBuildable *o, GtkBuilder *b, Rows *r) {
    for (guint i = 1; i < r->rows->len; i++) {
        const Row *row = r->rows->pdata[i];
        char *id = g_strstrip(g_strdup(row->text));
        GObject *w = gtk_builder_get_object(b, id);
        const char *response = get(row, "response"), *first = get(row, "default");
        if (GTK_IS_WIDGET(w) && response) {
            int n = response_of(response);
            if (GTK_IS_DIALOG(o)) {
                gtk_dialog_add_action_widget(GTK_DIALOG(o), GTK_WIDGET(w), n);
                if (first && strchr("tTyY1", *first))
                    gtk_dialog_set_default_response(GTK_DIALOG(o), n);
            } else {
                gtk_info_bar_add_action_widget(GTK_INFO_BAR(o), GTK_WIDGET(w), n);
            }
        }
        g_free(id);
    }
}

/* Classes and places matter before the first picture, but not before now. */
static void tag_end(GtkBuildable *o, GtkBuilder *b, GObject *child, const char *tag, gpointer data) {
    Rows *r = data;
    /* Others may want the first row before everything is there. */
    if (!strcmp(tag, "columns"))
        put_columns(o, b, r);
    else if (!strcmp(tag, "data"))
        put_data(o, b, r);
    if (strcmp(tag, "style"))
        return;
    for (guint i = 1; i < r->rows->len; i++) {
        const char *name = get(r->rows->pdata[i], "name");
        if (name)
            gtk_widget_add_css_class(GTK_WIDGET(o), name);
    }
}

static void tag_finished(GtkBuildable *o, GtkBuilder *b, GObject *child, const char *tag, gpointer data) {
    Rows *r = data;
    if (!strcmp(tag, "layout"))
        put_layout(GTK_WIDGET(o), b, r);
    else if (!strcmp(tag, "attributes") && !child)
        put_attributes(o, r);
    else if (child && GTK_IS_CELL_RENDERER(child))
        put_cell(o, b, GTK_CELL_RENDERER(child), tag, r);
    else if (!strcmp(tag, "columns") || !strcmp(tag, "data"))
        ;
    else if (!strcmp(tag, "constraints"))
        put_constraints(o, b, r);
    else if (!strcmp(tag, "action-widgets"))
        put_responses(o, b, r);
    else
        for (guint i = 1; i < r->rows->len; i++) {
            const Row *row = r->rows->pdata[i];
            if (!strcmp(tag, "items") && GTK_IS_STRING_LIST(o)) {
                gtk_string_list_append(GTK_STRING_LIST(o), said(b, row));
            } else if (!strcmp(tag, "items") && GTK_IS_COMBO_BOX_TEXT(o)) {
                gtk_combo_box_text_append(GTK_COMBO_BOX_TEXT(o), get(row, "id"), said(b, row));
            } else if (!strcmp(tag, "marks")) {
                GtkPositionType at = GTK_POS_BOTTOM;
                const char *where = get(row, "position"), *value = get(row, "value");
                if (where)
                    at = !strcmp(where, "top") ? GTK_POS_TOP : !strcmp(where, "left") ? GTK_POS_LEFT
                         : !strcmp(where, "right") ? GTK_POS_RIGHT : GTK_POS_BOTTOM;
                gtk_scale_add_mark(GTK_SCALE(o), value ? g_ascii_strtod(value, NULL) : 0, at,
                                   *row->text ? said(b, row) : NULL);
            } else if (!strcmp(tag, "offsets") && get(row, "name") && get(row, "value")) {
                gtk_level_bar_add_offset_value(GTK_LEVEL_BAR(o), get(row, "name"), g_ascii_strtod(get(row, "value"), NULL));
            } else if (!strcmp(tag, "widgets") && get(row, "name")) {
                GObject *w = gtk_builder_get_object(b, get(row, "name"));
                if (GTK_IS_WIDGET(w))
                    gtk_size_group_add_widget(GTK_SIZE_GROUP(o), GTK_WIDGET(w));
            } else if (!strcmp(tag, "mime-types")) {
                gtk_file_filter_add_mime_type(GTK_FILE_FILTER(o), row->text);
            } else if (!strcmp(tag, "patterns")) {
                gtk_file_filter_add_pattern(GTK_FILE_FILTER(o), row->text);
            } else if (!strcmp(tag, "suffixes")) {
                gtk_file_filter_add_suffix(GTK_FILE_FILTER(o), row->text);
            } else if (!strcmp(tag, "attributes") && get(row, "name")) {
                if (GTK_IS_CELL_LAYOUT(o))
                    gtk_cell_layout_add_attribute(GTK_CELL_LAYOUT(o), GTK_CELL_RENDERER(child), get(row, "name"),
                                                  atoi(row->text));
            }
        }
    g_ptr_array_unref(r->rows);
    g_free(r);
}

/* ---- Children ---- */

static gboolean add_special(GtkBuildable *o, GObject *c, GtkWidget *w, const char *type) {
#define TYPE(name) (type && !strcmp(type, name))
    if (!w)
        return FALSE;
    if (GTK_IS_ASSISTANT(o))
        return gtk_assistant_append_page(GTK_ASSISTANT(o), w), TRUE;
    if (GTK_IS_DIALOG(o) && TYPE("action"))
        return gtk_dialog_add_action_widget(GTK_DIALOG(o), w, GTK_RESPONSE_NONE), TRUE;
    if (GTK_IS_WINDOW(o) && TYPE("titlebar"))
        return gtk_window_set_titlebar(GTK_WINDOW(o), w), TRUE;
    if (GTK_IS_INFO_BAR(o)) {
        if (TYPE("action"))
            gtk_info_bar_add_action_widget(GTK_INFO_BAR(o), w, GTK_RESPONSE_NONE);
        else
            gtk_info_bar_add_child(GTK_INFO_BAR(o), w);
        return TRUE;
    }
    if (GTK_IS_HEADER_BAR(o)) {
        if (TYPE("title"))
            gtk_header_bar_set_title_widget(GTK_HEADER_BAR(o), w);
        else if (TYPE("end"))
            gtk_header_bar_pack_end(GTK_HEADER_BAR(o), w);
        else
            gtk_header_bar_pack_start(GTK_HEADER_BAR(o), w);
        return TRUE;
    }
    if (GTK_IS_ACTION_BAR(o)) {
        if (TYPE("center"))
            gtk_action_bar_set_center_widget(GTK_ACTION_BAR(o), w);
        else if (TYPE("end"))
            gtk_action_bar_pack_end(GTK_ACTION_BAR(o), w);
        else
            gtk_action_bar_pack_start(GTK_ACTION_BAR(o), w);
        return TRUE;
    }
    if (GTK_IS_CENTER_BOX(o)) {
        if (TYPE("center"))
            gtk_center_box_set_center_widget(GTK_CENTER_BOX(o), w);
        else if (TYPE("end"))
            gtk_center_box_set_end_widget(GTK_CENTER_BOX(o), w);
        else
            gtk_center_box_set_start_widget(GTK_CENTER_BOX(o), w);
        return TRUE;
    }
    if (GTK_IS_OVERLAY(o) && TYPE("overlay"))
        return gtk_overlay_add_overlay(GTK_OVERLAY(o), w), TRUE;
    if (GTK_IS_STACK(o))
        return gtk_stack_add_child(GTK_STACK(o), w), TRUE;
    if (GTK_IS_NOTEBOOK(o)) {
        GtkNotebook *n = GTK_NOTEBOOK(o);
        if (TYPE("tab"))
            gtk_notebook_set_tab_label(n, gtk_notebook_get_nth_page(n, -1), w);
        else if (TYPE("action-start"))
            gtk_notebook_set_action_widget(n, w, GTK_PACK_START);
        else if (TYPE("action-end"))
            gtk_notebook_set_action_widget(n, w, GTK_PACK_END);
        else
            gtk_notebook_append_page(n, w, NULL);
        return TRUE;
    }
    if (GTK_IS_PANED(o)) {
        if (TYPE("end") || (!TYPE("start") && gtk_paned_get_start_child(GTK_PANED(o))))
            gtk_paned_set_end_child(GTK_PANED(o), w);
        else
            gtk_paned_set_start_child(GTK_PANED(o), w);
        /* The first keeps its size, if nobody says which it is. */
        if (!TYPE("start") && !TYPE("end") && w == gtk_paned_get_start_child(GTK_PANED(o)))
            gtk_paned_set_resize_start_child(GTK_PANED(o), FALSE);
        return TRUE;
    }
    if (GTK_IS_FRAME(o) && TYPE("label"))
        return gtk_frame_set_label_widget(GTK_FRAME(o), w), TRUE;
    if (GTK_IS_EXPANDER(o) && TYPE("label"))
        return gtk_expander_set_label_widget(GTK_EXPANDER(o), w), TRUE;
    if (GTK_IS_LIST_BOX(o)) {
        if (TYPE("placeholder"))
            gtk_list_box_set_placeholder(GTK_LIST_BOX(o), w);
        else
            gtk_list_box_append(GTK_LIST_BOX(o), w);
        return TRUE;
    }
    if (GTK_IS_FLOW_BOX(o))
        return gtk_flow_box_append(GTK_FLOW_BOX(o), w), TRUE;
    if (GTK_IS_POPOVER_MENU(o) && type)
        return gtk_popover_menu_add_child(GTK_POPOVER_MENU(o), w, type);
    if (GTK_IS_POPOVER_MENU_BAR(o) && type)
        return gtk_popover_menu_bar_add_child(GTK_POPOVER_MENU_BAR(o), w, type);
    if (GTK_IS_FIXED(o))
        return gtk_fixed_put(GTK_FIXED(o), w, 0, 0), TRUE;
    if (GTK_IS_GRID(o))
        return gtk_grid_attach_next_to(GTK_GRID(o), w, NULL, kg_grid_next(GTK_GRID(o)), 1, 1), TRUE;
    if (GTK_IS_SHORTCUTS_WINDOW(o) && GTK_IS_SHORTCUTS_SECTION(w))
        return gtk_shortcuts_window_add_section(GTK_SHORTCUTS_WINDOW(o), GTK_SHORTCUTS_SECTION(w)), TRUE;
    if (GTK_IS_SHORTCUTS_SECTION(o) && GTK_IS_SHORTCUTS_GROUP(w))
        return gtk_shortcuts_section_add_group(GTK_SHORTCUTS_SECTION(o), GTK_SHORTCUTS_GROUP(w)), TRUE;
    if (GTK_IS_BOX(o))
        return gtk_box_append(GTK_BOX(o), w), TRUE;
    if (GTK_IS_TEXT_VIEW(o))
        return gtk_text_view_add_overlay(GTK_TEXT_VIEW(o), w, 0, 0), TRUE;
    GParamSpec *p = g_object_class_find_property(G_OBJECT_GET_CLASS(o), "child");
    /* Other libraries have their own way, and use the usual one inside of theirs. */
    if (p && p->flags & G_PARAM_WRITABLE && p->value_type == GTK_TYPE_WIDGET &&
        g_str_has_prefix(g_type_name(p->owner_type), "Gtk"))
        return g_object_set(o, "child", w, NULL), TRUE;
    return FALSE;
#undef TYPE
}

static void add_child(GtkBuildable *o, GtkBuilder *b, GObject *c, const char *type) {
    GtkWidget *w = GTK_IS_WIDGET(c) ? GTK_WIDGET(c) : NULL;
    if (GTK_IS_WIDGET(o)) {
        if (GTK_IS_EVENT_CONTROLLER(c)) {
            gtk_widget_add_controller(GTK_WIDGET(o), g_object_ref(GTK_EVENT_CONTROLLER(c)));
            return;
        }
        if (GTK_IS_LAYOUT_MANAGER(c)) {
            gtk_widget_set_layout_manager(GTK_WIDGET(o), g_object_ref(GTK_LAYOUT_MANAGER(c)));
            return;
        }
        if (GTK_IS_STACK(o) && GTK_IS_STACK_PAGE(c)) {
            void kg_stack_add_page(GtkStack *, GtkStackPage *);
            kg_stack_add_page(GTK_STACK(o), GTK_STACK_PAGE(c));
            return;
        }
        if (GTK_IS_NOTEBOOK(o) && GTK_IS_NOTEBOOK_PAGE(c)) {
            void kg_notebook_add_page(GtkNotebook *, GtkNotebookPage *);
            kg_notebook_add_page(GTK_NOTEBOOK(o), GTK_NOTEBOOK_PAGE(c));
            return;
        }
        if (GTK_IS_ASSISTANT(o) && GTK_IS_ASSISTANT_PAGE(c)) {
            void kg_assistant_add_page(GtkAssistant *, GtkAssistantPage *, int at);
            kg_assistant_add_page(GTK_ASSISTANT(o), GTK_ASSISTANT_PAGE(c), -1);
            return;
        }
        if (GTK_IS_COLUMN_VIEW(o) && GTK_IS_COLUMN_VIEW_COLUMN(c)) {
            gtk_column_view_append_column(GTK_COLUMN_VIEW(o), GTK_COLUMN_VIEW_COLUMN(c));
            return;
        }
        if (GTK_IS_TREE_VIEW(o) && GTK_IS_TREE_VIEW_COLUMN(c)) {
            gtk_tree_view_append_column(GTK_TREE_VIEW(o), GTK_TREE_VIEW_COLUMN(c));
            return;
        }
        if (GTK_IS_TREE_VIEW(o) && GTK_IS_TREE_SELECTION(c))
            return;
    }
    if (GTK_IS_CELL_LAYOUT(o) && GTK_IS_CELL_RENDERER(c)) {
        gtk_cell_layout_pack_start(GTK_CELL_LAYOUT(o), GTK_CELL_RENDERER(c), TRUE);
        return;
    }
    if (GTK_IS_SHORTCUT_CONTROLLER(o) && GTK_IS_SHORTCUT(c)) {
        gtk_shortcut_controller_add_shortcut(GTK_SHORTCUT_CONTROLLER(o), g_object_ref(GTK_SHORTCUT(c)));
        return;
    }
    if (GTK_IS_MULTI_FILTER(o) && GTK_IS_FILTER(c)) {
        gtk_multi_filter_append(GTK_MULTI_FILTER(o), g_object_ref(GTK_FILTER(c)));
        return;
    }
    if (GTK_IS_MULTI_SORTER(o) && GTK_IS_SORTER(c)) {
        gtk_multi_sorter_append(GTK_MULTI_SORTER(o), g_object_ref(GTK_SORTER(c)));
        return;
    }
    if (GTK_IS_TEXT_TAG_TABLE(o) && GTK_IS_TEXT_TAG(c)) {
        gtk_text_tag_table_add(GTK_TEXT_TAG_TABLE(o), GTK_TEXT_TAG(c));
        return;
    }
    if (add_special(o, c, w, type))
        return;
    if (w && GTK_IS_WIDGET(o))
        gtk_widget_set_parent(w, GTK_WIDGET(o));
    else
        g_warning("Cannot add an object of type %s to another object of type %s", G_OBJECT_TYPE_NAME(c),
                  G_OBJECT_TYPE_NAME(o));
}

static GObject *internal_child(GtkBuildable *o, GtkBuilder *b, const char *name) {
    if (GTK_IS_DIALOG(o)) {
        if (!strcmp(name, "content_area"))
            return G_OBJECT(gtk_dialog_get_content_area(GTK_DIALOG(o)));
        if (!strcmp(name, "action_area")) {
            GtkWidget *kg_dialog_action_area(GtkDialog *);
            return G_OBJECT(kg_dialog_action_area(GTK_DIALOG(o)));
        }
    }
    if (GTK_IS_TREE_VIEW(o) && !strcmp(name, "selection"))
        return G_OBJECT(gtk_tree_view_get_selection(GTK_TREE_VIEW(o)));
    if (GTK_IS_COMBO_BOX(o) && !strcmp(name, "entry"))
        return G_OBJECT(gtk_combo_box_get_child(GTK_COMBO_BOX(o)));
    return NULL;
}

static void put_id(GtkBuildable *o, const char *id) {
    char **slot = &W(o)->id;
    g_free(*slot);
    *slot = g_strdup(id);
}
static const char *read_id(GtkBuildable *o) {
    return W(o)->id;
}

static void setup(GtkBuildableIface *c) {
    c->add_child = add_child;
    c->custom_tag_start = tag_start;
    c->custom_tag_end = tag_end;
    c->custom_finished = tag_finished;
    c->get_internal_child = internal_child;
}

void gtk_widget__buildable(GtkBuildableIface *c) {
    setup(c);
    c->set_id = put_id;
    c->get_id = read_id;
}
#define SAME(name) \
    void name##__buildable(GtkBuildableIface *c) { \
        setup(c); \
    }
SAME(gtk_cell_area)
SAME(gtk_constraint_layout)
SAME(gtk_file_filter)
SAME(gtk_list_store)
SAME(gtk_multi_filter)
SAME(gtk_multi_sorter)
SAME(gtk_shortcut_controller)
SAME(gtk_size_group)
SAME(gtk_string_list)
SAME(gtk_text_tag_table)
SAME(gtk_tree_store)
SAME(gtk_tree_view_column)
SAME(gtk_entry_completion)

G_GNUC_END_IGNORE_DEPRECATIONS
