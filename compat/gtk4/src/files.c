/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Choosing files: the widget, the dialogs around it, and GtkFileDialog. */
#include "cells.h"
#include <gdk/gdkkeysyms.h>
#include <string.h>

G_GNUC_BEGIN_IGNORE_DEPRECATIONS

#define F(w) GTK_FILE_CHOOSER_WIDGET_P(w)
#define SAVE GTK_FILE_CHOOSER_ACTION_SAVE
#define FOLDER GTK_FILE_CHOOSER_ACTION_SELECT_FOLDER
#define WHAT "standard::name,standard::display-name,standard::type,standard::size,standard::icon,standard::content-type," \
             "standard::is-hidden,standard::is-backup,time::modified,access::can-write"
enum { ICON, NAME, SIZE, TIME, FILE_, INFO, BYTES, SECONDS, IS_FOLDER, SENSITIVE, COLUMNS };

typedef struct {
    char *id;
    GtkWidget *widget, *box;
    char **options;
} Choice;
static void choice_free(gpointer data) {
    Choice *c = data;
    g_free(c->id);
    g_strfreev(c->options);
    g_free(c);
}

/* ---- What is in a folder ---- */

static void enter(GtkFileChooserWidget *w, GFile *folder);

static char *size_text(goffset n) {
    return g_format_size(n);
}
static char *time_text(gint64 t) {
    GDateTime *d = g_date_time_new_from_unix_local(t), *now = g_date_time_new_now_local();
    char *s = NULL;
    if (d && now) {
        GTimeSpan ago = g_date_time_difference(now, d);
        gboolean today = g_date_time_get_year(d) == g_date_time_get_year(now) &&
                         g_date_time_get_day_of_year(d) == g_date_time_get_day_of_year(now);
        s = g_date_time_format(d, today ? "%H:%M" : ago >= 0 && ago < 6 * G_TIME_SPAN_DAY ? "%a %H:%M"
                                      : g_date_time_get_year(d) == g_date_time_get_year(now) ? "%-e %b" : "%-e %b %Y");
    }
    g_clear_pointer(&d, g_date_time_unref);
    g_clear_pointer(&now, g_date_time_unref);
    return s ? s : g_strdup("");
}
static gboolean is_folder(GFileInfo *i) {
    GFileType t = g_file_info_get_file_type(i);
    return t == G_FILE_TYPE_DIRECTORY || t == G_FILE_TYPE_MOUNTABLE || t == G_FILE_TYPE_SHORTCUT;
}
static gboolean fits(GtkTreeModel *m, GtkTreeIter *i, gpointer data) {
    GtkFileChooserWidget *w = data;
    GFileInfo *info;
    gboolean folder, yes = TRUE;
    gtk_tree_model_get(m, i, INFO, &info, IS_FOLDER, &folder, -1);
    if (!info)
        return FALSE;
    if (!F(w)->hidden && (g_file_info_get_is_hidden(info) || g_file_info_get_is_backup(info)))
        yes = FALSE;
    if (yes && !folder && F(w)->action == FOLDER)
        yes = TRUE; /* seen, but they can't be chosen */
    else if (yes && !folder && F(w)->filter)
        yes = gtk_filter_match(GTK_FILTER(F(w)->filter), G_OBJECT(info));
    const char *key = gtk_editable_get_text(GTK_EDITABLE(F(w)->search));
    if (yes && F(w)->search_mode && *key) {
        char *a = g_utf8_casefold(g_file_info_get_display_name(info), -1), *b = g_utf8_casefold(key, -1);
        yes = strstr(a, b) != NULL;
        g_free(a), g_free(b);
    }
    g_object_unref(info);
    return yes;
}
static int compare(GtkTreeModel *m, GtkTreeIter *a, GtkTreeIter *b, gpointer data) {
    int column = GPOINTER_TO_INT(data), id, r = 0;
    gboolean x, y;
    GtkSortType order = GTK_SORT_ASCENDING;
    gtk_tree_model_get(m, a, IS_FOLDER, &x, -1);
    gtk_tree_model_get(m, b, IS_FOLDER, &y, -1);
    gtk_tree_sortable_get_sort_column_id(GTK_TREE_SORTABLE(m), &id, &order);
    if (x != y) /* folders are on top, always */
        return (x ? -1 : 1) * (order == GTK_SORT_ASCENDING ? 1 : -1);
    if (column == BYTES || column == SECONDS) {
        gint64 p, q;
        gtk_tree_model_get(m, a, column, &p, -1);
        gtk_tree_model_get(m, b, column, &q, -1);
        r = p < q ? -1 : p > q;
    }
    if (!r) {
        char *p, *q;
        gtk_tree_model_get(m, a, NAME, &p, -1);
        gtk_tree_model_get(m, b, NAME, &q, -1);
        char *c = g_utf8_casefold(p ? p : "", -1), *d = g_utf8_casefold(q ? q : "", -1);
        char *e = g_utf8_collate_key_for_filename(c, -1), *f = g_utf8_collate_key_for_filename(d, -1);
        r = strcmp(e, f);
        g_free(p), g_free(q), g_free(c), g_free(d), g_free(e), g_free(f);
    }
    return r;
}
static void add_row(GtkFileChooserWidget *w, GFile *folder, GFileInfo *i) {
    GFile *f = g_file_get_child(folder, g_file_info_get_name(i));
    gboolean dir = is_folder(i);
    gint64 t = g_file_info_get_attribute_uint64(i, G_FILE_ATTRIBUTE_TIME_MODIFIED);
    goffset n = g_file_info_has_attribute(i, G_FILE_ATTRIBUTE_STANDARD_SIZE) ? g_file_info_get_size(i) : 0;
    char *size = dir ? g_strdup("") : size_text(n), *time = time_text(t);
    gtk_list_store_insert_with_values(F(w)->store, NULL, -1, ICON, g_file_info_get_icon(i), NAME,
                                      g_file_info_get_display_name(i), SIZE, size, TIME, time, FILE_, f, INFO, i, BYTES,
                                      (gint64) n, SECONDS, t, IS_FOLDER, dir, SENSITIVE, dir || F(w)->action != FOLDER, -1);
    g_free(size), g_free(time);
    g_object_unref(f);
}
static void show_message(GtkFileChooserWidget *w, const char *text) {
    gtk_label_set_text(GTK_LABEL(F(w)->message), text ? text : "");
    gtk_widget_set_visible(F(w)->message, text != NULL);
}
/* The file that was asked for is there now, perhaps. */
static void select_wanted(GtkFileChooserWidget *w) {
    GtkTreeIter i;
    if (!F(w)->wanted || !gtk_tree_model_get_iter_first(F(w)->filtered, &i))
        return;
    do {
        GFile *f;
        gtk_tree_model_get(F(w)->filtered, &i, FILE_, &f, -1);
        gboolean same = f && g_file_equal(f, F(w)->wanted);
        g_clear_object(&f);
        if (same) {
            GtkTreePath *p = gtk_tree_model_get_path(F(w)->filtered, &i);
            gtk_tree_view_set_cursor(GTK_TREE_VIEW(F(w)->list), p, NULL, FALSE);
            gtk_tree_view_scroll_to_cell(GTK_TREE_VIEW(F(w)->list), p, NULL, TRUE, 0.5, 0);
            gtk_tree_path_free(p);
            g_clear_object(&F(w)->wanted);
            return;
        }
    } while (gtk_tree_model_iter_next(F(w)->filtered, &i));
}
static void some_files(GObject *o, GAsyncResult *r, gpointer data) {
    GtkFileChooserWidget *w = data;
    GFileEnumerator *e = G_FILE_ENUMERATOR(o);
    GError *error = NULL;
    GList *l = g_file_enumerator_next_files_finish(e, r, &error);
    if (g_error_matches(error, G_IO_ERROR, G_IO_ERROR_CANCELLED) || !F(w)->box) {
        /* It shows something else by now. */
    } else if (l) {
        for (GList *k = l; k; k = k->next)
            add_row(w, g_file_enumerator_get_container(e), k->data);
        g_file_enumerator_next_files_async(e, 200, G_PRIORITY_DEFAULT, F(w)->loading, some_files, g_object_ref(w));
    } else {
        if (error)
            show_message(w, error->message);
        select_wanted(w);
    }
    g_list_free_full(l, g_object_unref);
    g_clear_error(&error);
    g_object_unref(w);
}
static void opened(GObject *o, GAsyncResult *r, gpointer data) {
    GtkFileChooserWidget *w = data;
    GError *error = NULL;
    GFileEnumerator *e = g_file_enumerate_children_finish(G_FILE(o), r, &error);
    if (e) {
        g_file_enumerator_next_files_async(e, 200, G_PRIORITY_DEFAULT, F(w)->loading, some_files, g_object_ref(w));
        g_object_unref(e);
    } else if (!g_error_matches(error, G_IO_ERROR, G_IO_ERROR_CANCELLED) && F(w)->box) {
        show_message(w, error->message);
    }
    g_clear_error(&error);
    g_object_unref(w);
}
static void load(GtkFileChooserWidget *w) {
    if (F(w)->loading)
        g_cancellable_cancel(F(w)->loading);
    g_clear_object(&F(w)->loading);
    F(w)->loading = g_cancellable_new();
    gtk_list_store_clear(F(w)->store);
    show_message(w, NULL);
    if (F(w)->folder)
        g_file_enumerate_children_async(F(w)->folder, WHAT, G_FILE_QUERY_INFO_NONE, G_PRIORITY_DEFAULT, F(w)->loading,
                                        opened, g_object_ref(w));
}
static gboolean changed_later(gpointer data) {
    GtkFileChooserWidget *w = data;
    F(w)->reload = 0;
    /* What was chosen stays so. */
    GFile *f = NULL;
    GList *l = gtk_tree_selection_get_selected_rows(gtk_tree_view_get_selection(GTK_TREE_VIEW(F(w)->list)), NULL);
    GtkTreeIter i;
    if (l && gtk_tree_model_get_iter(F(w)->filtered, &i, l->data))
        gtk_tree_model_get(F(w)->filtered, &i, FILE_, &f, -1);
    g_list_free_full(l, (GDestroyNotify) gtk_tree_path_free);
    if (f && !F(w)->wanted)
        F(w)->wanted = g_object_ref(f);
    g_clear_object(&f);
    load(w);
    return G_SOURCE_REMOVE;
}
static void folder_changed(GFileMonitor *m, GFile *f, GFile *other, GFileMonitorEvent e, GtkFileChooserWidget *w) {
    if (e != G_FILE_MONITOR_EVENT_CHANGED && e != G_FILE_MONITOR_EVENT_ATTRIBUTE_CHANGED && !F(w)->reload)
        F(w)->reload = g_timeout_add(300, changed_later, w);
}

/* ---- The way to the folder ---- */

static void way_used(GtkWidget *b, GtkFileChooserWidget *w) {
    GFile *f = g_object_ref(g_object_get_data(G_OBJECT(b), "kg-file"));
    enter(w, f);
    g_object_unref(f);
}
static char *shown_name(GFile *f) {
    GFile *home = g_file_new_for_path(g_get_home_dir());
    char *s;
    if (g_file_equal(f, home)) {
        s = g_strdup(_("Home"));
    } else if (!g_file_has_parent(f, NULL)) {
        s = g_file_is_native(f) ? g_strdup("/") : g_file_get_uri(f);
    } else {
        char *base = g_file_get_basename(f);
        s = g_filename_display_name(base);
        g_free(base);
    }
    g_object_unref(home);
    return s;
}
static void show_way(GtkFileChooserWidget *w) {
    GtkWidget *c;
    GFile *home = g_file_new_for_path(g_get_home_dir());
    while ((c = gtk_widget_get_first_child(F(w)->way)))
        gtk_box_remove(GTK_BOX(F(w)->way), c);
    GFile *f = g_object_ref(F(w)->folder);
    for (int depth = 0; f; depth++) {
        char *name = shown_name(f);
        GtkWidget *b = gtk_button_new_with_label(name);
        gtk_label_set_ellipsize(GTK_LABEL(gtk_button_get_child(GTK_BUTTON(b))), PANGO_ELLIPSIZE_MIDDLE);
        gtk_label_set_max_width_chars(GTK_LABEL(gtk_button_get_child(GTK_BUTTON(b))), 24);
        gtk_widget_add_css_class(b, "flat");
        if (depth)
            gtk_widget_add_css_class(b, "dim-label");
        g_object_set_data_full(G_OBJECT(b), "kg-file", g_object_ref(f), g_object_unref);
        g_signal_connect(b, "clicked", G_CALLBACK(way_used), w);
        gtk_box_prepend(GTK_BOX(F(w)->way), b);
        GFile *up = g_file_equal(f, home) ? NULL : g_file_get_parent(f);
        if (up) {
            GtkWidget *l = gtk_label_new("/");
            gtk_widget_add_css_class(l, "dim-label");
            if (g_file_has_parent(up, NULL))
                gtk_box_prepend(GTK_BOX(F(w)->way), l);
            else
                g_object_ref_sink(l), g_object_unref(l);
        }
        g_object_unref(f);
        f = up;
        g_free(name);
    }
    g_object_unref(home);
}
/* Which of the places it is */
static void show_place(GtkFileChooserWidget *w) {
    GtkListBox *l = GTK_LIST_BOX(F(w)->places);
    F(w)->quiet = TRUE;
    gtk_list_box_unselect_all(l);
    GtkListBoxRow *r;
    for (int i = 0; (r = gtk_list_box_get_row_at_index(l, i)); i++) {
        GFile *f = g_object_get_data(G_OBJECT(r), "kg-file");
        if (f && F(w)->folder && g_file_equal(f, F(w)->folder)) {
            gtk_list_box_select_row(l, r);
            break;
        }
    }
    F(w)->quiet = FALSE;
}
static void enter(GtkFileChooserWidget *w, GFile *folder) {
    if (!F(w)->folder || !g_file_equal(folder, F(w)->folder)) {
        g_set_object(&F(w)->folder, folder);
        if (F(w)->monitor)
            g_file_monitor_cancel(F(w)->monitor);
        g_clear_object(&F(w)->monitor);
        F(w)->monitor = g_file_monitor_directory(folder, G_FILE_MONITOR_NONE, NULL, NULL);
        if (F(w)->monitor)
            g_signal_connect_object(F(w)->monitor, "changed", G_CALLBACK(folder_changed), w, 0);
        gtk_file_chooser_widget__put_search_mode(w, FALSE);
        gtk_editable_set_text(GTK_EDITABLE(F(w)->search), "");
    }
    gtk_stack_set_visible_child(GTK_STACK(F(w)->top), F(w)->way_scroll);
    show_way(w);
    show_place(w);
    load(w);
    /* Going up again leads to where one was. */
}
static void go_up(GtkFileChooserWidget *w) {
    GFile *up = F(w)->folder ? g_file_get_parent(F(w)->folder) : NULL;
    if (up) {
        g_set_object(&F(w)->wanted, F(w)->folder);
        enter(w, up);
        g_object_unref(up);
    }
}

/* ---- Places ---- */

static void add_place(GtkFileChooserWidget *w, GFile *f, const char *name, const char *icon, GIcon *gicon) {
    GtkWidget *row = gtk_list_box_row_new(), *box = gtk_box_new(ACROSS, 8), *l;
    char *own = name ? NULL : shown_name(f);
    l = gtk_label_new(name ? name : own);
    gtk_label_set_ellipsize(GTK_LABEL(l), PANGO_ELLIPSIZE_END);
    gtk_label_set_xalign(GTK_LABEL(l), 0);
    gtk_box_append(GTK_BOX(box), gicon ? gtk_image_new_from_gicon(gicon) : gtk_image_new_from_icon_name(icon));
    gtk_box_append(GTK_BOX(box), l);
    gtk_widget_set_margin_start(box, 8);
    gtk_widget_set_margin_end(box, 8);
    gtk_widget_set_margin_top(box, 6);
    gtk_widget_set_margin_bottom(box, 6);
    gtk_list_box_row_set_child(GTK_LIST_BOX_ROW(row), box);
    g_object_set_data_full(G_OBJECT(row), "kg-file", g_object_ref(f), g_object_unref);
    gtk_list_box_append(GTK_LIST_BOX(F(w)->places), row);
    g_free(own);
}
static void add_path(GtkFileChooserWidget *w, const char *path, const char *name, const char *icon) {
    if (!path)
        return;
    GFile *f = g_file_new_for_path(path);
    add_place(w, f, name, icon, NULL);
    g_object_unref(f);
}
static void fill_places(GtkFileChooserWidget *w) {
    static const struct {
        GUserDirectory dir;
        const char *icon;
    } own[] = {{G_USER_DIRECTORY_DESKTOP, "user-desktop-symbolic"}, {G_USER_DIRECTORY_DOCUMENTS, "folder-documents-symbolic"},
               {G_USER_DIRECTORY_DOWNLOAD, "folder-download-symbolic"}, {G_USER_DIRECTORY_MUSIC, "folder-music-symbolic"},
               {G_USER_DIRECTORY_PICTURES, "folder-pictures-symbolic"}, {G_USER_DIRECTORY_VIDEOS, "folder-videos-symbolic"}};
    gtk_list_box_remove_all(GTK_LIST_BOX(F(w)->places));
    add_path(w, g_get_home_dir(), _("Home"), "user-home-symbolic");
    for (int i = 0; i < (int) G_N_ELEMENTS(own); i++) {
        const char *p = g_get_user_special_dir(own[i].dir);
        if (p && strcmp(p, g_get_home_dir()) && g_file_test(p, G_FILE_TEST_IS_DIR))
            add_path(w, p, NULL, own[i].icon);
    }
    /* What the app offers, and what the user has marked in file managers */
    for (guint i = 0; F(w)->shortcuts && i < g_list_model_get_n_items(G_LIST_MODEL(F(w)->shortcuts)); i++) {
        GFile *f = g_list_model_get_item(G_LIST_MODEL(F(w)->shortcuts), i);
        add_place(w, f, NULL, "folder-symbolic", NULL);
        g_object_unref(f);
    }
    char *marks = g_build_filename(g_get_user_config_dir(), "gtk-3.0", "bookmarks", NULL), *text = NULL;
    if (g_file_get_contents(marks, &text, NULL, NULL)) {
        char **lines = g_strsplit(text, "\n", -1);
        for (int i = 0; lines[i]; i++) {
            char *name = strchr(lines[i], ' ');
            if (name)
                *name++ = 0;
            if (!strstr(lines[i], "://"))
                continue;
            GFile *f = g_file_new_for_uri(lines[i]);
            add_place(w, f, name, "folder-symbolic", NULL);
            g_object_unref(f);
        }
        g_strfreev(lines);
    }
    g_free(marks), g_free(text);
    GList *mounts = g_volume_monitor_get_mounts(F(w)->volumes);
    for (GList *l = mounts; l; l = l->next) {
        if (g_mount_is_shadowed(l->data))
            continue;
        GFile *f = g_mount_get_root(l->data);
        char *name = g_mount_get_name(l->data);
        GIcon *icon = g_mount_get_symbolic_icon(l->data);
        add_place(w, f, name, NULL, icon);
        g_object_unref(f), g_object_unref(icon), g_free(name);
    }
    g_list_free_full(mounts, g_object_unref);
    add_path(w, "/", _("Other Locations"), "drive-harddisk-symbolic");
    show_place(w);
}
static void place_chosen(GtkListBox *l, GtkListBoxRow *r, GtkFileChooserWidget *w) {
    GFile *f = r ? g_object_get_data(G_OBJECT(r), "kg-file") : NULL;
    if (f && !F(w)->quiet)
        enter(w, f);
}

/* ---- What is chosen ---- */

static GListStore *chosen(GtkFileChooserWidget *w) {
    GListStore *s = g_list_store_new(G_TYPE_FILE);
    GList *l = gtk_tree_selection_get_selected_rows(gtk_tree_view_get_selection(GTK_TREE_VIEW(F(w)->list)), NULL);
    for (GList *k = l; k; k = k->next) {
        GtkTreeIter i;
        GFile *f;
        gboolean ok;
        if (!gtk_tree_model_get_iter(F(w)->filtered, &i, k->data))
            continue;
        gtk_tree_model_get(F(w)->filtered, &i, FILE_, &f, SENSITIVE, &ok, -1);
        if (f && ok)
            g_list_store_append(s, f);
        g_clear_object(&f);
    }
    g_list_free_full(l, (GDestroyNotify) gtk_tree_path_free);
    return s;
}
/* "~/a", "/a/b", "a/b" or an address */
static GFile *file_from(GtkFileChooserWidget *w, const char *text) {
    if (*text == '~' && (!text[1] || text[1] == '/')) {
        char *p = g_build_filename(g_get_home_dir(), text + 1, NULL);
        GFile *f = g_file_new_for_path(p);
        g_free(p);
        return f;
    }
    if (strstr(text, "://"))
        return g_file_new_for_uri(text);
    if (*text == '/' || !F(w)->folder)
        return g_file_new_for_path(text);
    return strchr(text, '/') ? g_file_resolve_relative_path(F(w)->folder, text)
                             : g_file_get_child_for_display_name(F(w)->folder, text, NULL);
}
static GListModel *files_of(GtkFileChooserWidget *w) {
    GListStore *s;
    if (F(w)->typed) {
        s = g_list_store_new(G_TYPE_FILE);
        g_list_store_append(s, F(w)->typed);
    } else if (F(w)->action == SAVE) {
        const char *name = gtk_editable_get_text(GTK_EDITABLE(F(w)->name));
        s = g_list_store_new(G_TYPE_FILE);
        GFile *f = *name ? file_from(w, name) : NULL;
        if (f)
            g_list_store_append(s, f);
        g_clear_object(&f);
    } else {
        s = chosen(w);
        if (F(w)->action == FOLDER && !g_list_model_get_n_items(G_LIST_MODEL(s)) && F(w)->folder)
            g_list_store_append(s, F(w)->folder);
    }
    return G_LIST_MODEL(s);
}
static GtkWidget *root_window(GtkFileChooserWidget *w) {
    GtkRoot *r = gtk_widget_get_root(GTK_WIDGET(w));
    return GTK_IS_WINDOW(r) ? GTK_WIDGET(r) : NULL;
}
/* As if someone pressed "Open" */
static void answer(GtkFileChooserWidget *w) {
    GtkWidget *d = root_window(w);
    if (d && GTK_IS_FILE_CHOOSER_DIALOG(d)) {
        static const int yes[] = {GTK_RESPONSE_ACCEPT, GTK_RESPONSE_OK, GTK_RESPONSE_YES, GTK_RESPONSE_APPLY};
        for (int i = 0; i < 4; i++)
            if (gtk_dialog_get_widget_for_response(GTK_DIALOG(d), yes[i])) {
                gtk_dialog_response(GTK_DIALOG(d), yes[i]);
                return;
            }
        g_signal_emit_by_name(d, "activate-default");
    }
}
static void overwrite_said(GtkDialog *m, int id, GtkFileChooserWidget *w) {
    gtk_window_destroy(GTK_WINDOW(m));
    if (id == GTK_RESPONSE_ACCEPT) {
        F(w)->agreed = TRUE;
        answer(w);
        F(w)->agreed = FALSE;
    }
}
static void ask_overwrite(GtkFileChooserWidget *w, GFile *f) {
    char *name = shown_name(f), *in = F(w)->folder ? shown_name(F(w)->folder) : g_strdup("");
    GtkWidget *m = gtk_message_dialog_new(GTK_WINDOW(root_window(w)), GTK_DIALOG_MODAL, GTK_MESSAGE_QUESTION,
                                          GTK_BUTTONS_NONE, _("A file named “%s” already exists.  Do you want to replace it?"),
                                          name);
    gtk_message_dialog_format_secondary_text(
        GTK_MESSAGE_DIALOG(m), _("The file already exists in “%s”.  Replacing it will overwrite its contents."), in);
    gtk_dialog_add_buttons(GTK_DIALOG(m), _("_Cancel"), GTK_RESPONSE_CANCEL, _("_Replace"), GTK_RESPONSE_ACCEPT, NULL);
    gtk_widget_add_css_class(gtk_dialog_get_widget_for_response(GTK_DIALOG(m), GTK_RESPONSE_ACCEPT), "destructive-action");
    g_signal_connect_object(m, "response", G_CALLBACK(overwrite_said), w, 0);
    gtk_window_present(GTK_WINDOW(m));
    g_free(name), g_free(in);
}
/* Is there something to answer with? A folder is entered instead. */
static gboolean ready(GtkFileChooserWidget *w) {
    GListModel *l;
    gboolean yes = FALSE;
    g_clear_object(&F(w)->typed);
    if (gtk_stack_get_visible_child(GTK_STACK(F(w)->top)) == F(w)->location) {
        const char *text = gtk_editable_get_text(GTK_EDITABLE(F(w)->location));
        GFile *f = *text ? file_from(w, text) : NULL;
        GFileType t = f ? g_file_query_file_type(f, G_FILE_QUERY_INFO_NONE, NULL) : G_FILE_TYPE_UNKNOWN;
        if (t == G_FILE_TYPE_DIRECTORY && F(w)->action != FOLDER) {
            enter(w, f);
            gtk_widget_grab_focus(F(w)->list);
        } else if (f && t != G_FILE_TYPE_UNKNOWN && (F(w)->action != FOLDER || t == G_FILE_TYPE_DIRECTORY)) {
            F(w)->typed = g_object_ref(f);
            yes = TRUE;
        } else {
            gtk_widget_error_bell(F(w)->location);
        }
        g_clear_object(&f);
        return yes;
    }
    l = files_of(w);
    int n = g_list_model_get_n_items(l);
    GFile *first = n ? g_list_model_get_item(l, 0) : NULL;
    if (F(w)->action == FOLDER) {
        yes = n > 0;
    } else if (F(w)->action == SAVE) {
        GFileType t = first ? g_file_query_file_type(first, G_FILE_QUERY_INFO_NONE, NULL) : G_FILE_TYPE_UNKNOWN;
        if (!first) {
            gtk_widget_grab_focus(F(w)->name);
        } else if (t == G_FILE_TYPE_DIRECTORY) {
            gtk_editable_set_text(GTK_EDITABLE(F(w)->name), "");
            enter(w, first);
        } else if (t != G_FILE_TYPE_UNKNOWN && !F(w)->agreed) {
            ask_overwrite(w, first);
        } else {
            yes = TRUE;
        }
    } else if (n == 1 && g_file_query_file_type(first, G_FILE_QUERY_INFO_NONE, NULL) == G_FILE_TYPE_DIRECTORY) {
        enter(w, first);
    } else {
        yes = n > 0;
    }
    g_clear_object(&first);
    g_object_unref(l);
    return yes;
}

/* ---- The widget ---- */

static void row_used(GtkTreeView *v, GtkTreePath *p, GtkTreeViewColumn *c, GtkFileChooserWidget *w) {
    GtkTreeIter i;
    GFile *f;
    gboolean folder;
    if (!gtk_tree_model_get_iter(F(w)->filtered, &i, p))
        return;
    gtk_tree_model_get(F(w)->filtered, &i, FILE_, &f, IS_FOLDER, &folder, -1);
    if (folder)
        enter(w, f);
    else if (F(w)->action != FOLDER)
        answer(w);
    g_object_unref(f);
}
static void selection_changed(GtkTreeSelection *s, GtkFileChooserWidget *w) {
    if (F(w)->action != SAVE)
        return;
    GListStore *l = chosen(w);
    GFile *f = g_list_model_get_item(G_LIST_MODEL(l), 0);
    if (f && g_file_query_file_type(f, G_FILE_QUERY_INFO_NONE, NULL) != G_FILE_TYPE_DIRECTORY) {
        char *base = g_file_get_basename(f), *name = g_filename_display_name(base);
        gtk_editable_set_text(GTK_EDITABLE(F(w)->name), name);
        g_free(base), g_free(name);
    }
    g_clear_object(&f);
    g_object_unref(l);
}
static void refilter(GtkFileChooserWidget *w) {
    gtk_tree_model_filter_refilter(GTK_TREE_MODEL_FILTER(F(w)->filtered));
}
static void filter_chosen(GtkDropDown *d, GParamSpec *p, GtkFileChooserWidget *w) {
    if (!F(w)->quiet)
        gtk_file_chooser_widget__put_filter(w, gtk_drop_down_get_selected_item(d));
}
static void show_filters(GtkFileChooserWidget *w) {
    guint n = g_list_model_get_n_items(G_LIST_MODEL(F(w)->offered));
    gtk_widget_set_visible(F(w)->choose_filter, n > 0);
    F(w)->quiet = TRUE;
    for (guint i = 0; i < n; i++) {
        gpointer f = g_list_model_get_item(G_LIST_MODEL(F(w)->offered), i);
        if (f == F(w)->filter)
            gtk_drop_down_set_selected(GTK_DROP_DOWN(F(w)->choose_filter), i);
        g_object_unref(f);
    }
    F(w)->quiet = FALSE;
}
static void type_location(GtkFileChooserWidget *w, const char *text) {
    gtk_stack_set_visible_child(GTK_STACK(F(w)->top), F(w)->location);
    char *path = text ? g_strdup(text) : F(w)->folder ? g_file_get_parse_name(F(w)->folder) : g_strdup("");
    char *full = text || g_str_has_suffix(path, "/") ? g_strdup(path) : g_strconcat(path, "/", NULL);
    gtk_editable_set_text(GTK_EDITABLE(F(w)->location), full);
    gtk_widget_grab_focus(F(w)->location);
    gtk_editable_set_position(GTK_EDITABLE(F(w)->location), -1);
    g_free(path), g_free(full);
}
static gboolean key(GtkEventControllerKey *k, guint key, guint code, GdkModifierType m, GtkFileChooserWidget *w) {
    gboolean control = m & GDK_CONTROL_MASK, alt = m & GDK_ALT_MASK;
    GtkWidget *focus = gtk_root_get_focus(gtk_widget_get_root(GTK_WIDGET(w)));
    gboolean typing = focus && GTK_IS_EDITABLE(focus);
    if (key == GDK_KEY_Escape && gtk_stack_get_visible_child(GTK_STACK(F(w)->top)) == F(w)->location) {
        gtk_stack_set_visible_child(GTK_STACK(F(w)->top), F(w)->way_scroll);
        gtk_widget_grab_focus(F(w)->list);
    } else if (key == GDK_KEY_Escape && F(w)->search_mode) {
        gtk_file_chooser_widget__put_search_mode(w, FALSE);
        gtk_widget_grab_focus(F(w)->list);
    } else if (control && key == GDK_KEY_l) {
        type_location(w, NULL);
    } else if (control && key == GDK_KEY_f) {
        gtk_file_chooser_widget__put_search_mode(w, !F(w)->search_mode);
    } else if (control && key == GDK_KEY_h) {
        F(w)->hidden = !F(w)->hidden;
        refilter(w);
    } else if (alt && key == GDK_KEY_Up) {
        go_up(w);
    } else if (alt && key == GDK_KEY_Home) {
        GFile *f = g_file_new_for_path(g_get_home_dir());
        enter(w, f);
        g_object_unref(f);
    } else if (!typing && !control && !alt && key == GDK_KEY_BackSpace) {
        go_up(w);
    } else if (!typing && !control && !alt && (key == GDK_KEY_slash || key == GDK_KEY_asciitilde)) {
        type_location(w, key == GDK_KEY_slash ? "/" : "~/");
    } else {
        return FALSE;
    }
    return TRUE;
}
static void made_folder(GtkEntry *e, GtkFileChooserWidget *w) {
    GtkWidget *p = gtk_widget_get_ancestor(GTK_WIDGET(e), GTK_TYPE_POPOVER);
    const char *name = gtk_editable_get_text(GTK_EDITABLE(e));
    GFile *f = *name && F(w)->folder ? g_file_get_child_for_display_name(F(w)->folder, name, NULL) : NULL;
    GError *error = NULL;
    if (f && g_file_make_directory(f, NULL, &error)) {
        gtk_popover_popdown(GTK_POPOVER(p));
        gtk_editable_set_text(GTK_EDITABLE(e), "");
        enter(w, f);
    } else if (error) {
        show_message(w, error->message);
        gtk_popover_popdown(GTK_POPOVER(p));
    }
    g_clear_error(&error);
    g_clear_object(&f);
}
static void make_folder(GtkButton *b, GtkEntry *e) {
    g_signal_emit_by_name(e, "activate");
}
static GtkWidget *folder_button(GtkFileChooserWidget *w) {
    GtkWidget *b = gtk_menu_button_new(), *p = gtk_popover_new(), *box = gtk_box_new(DOWN, 6), *row = gtk_box_new(ACROSS, 6);
    GtkWidget *l = gtk_label_new(_("Folder Name")), *e = gtk_entry_new(), *ok = gtk_button_new_with_mnemonic(_("_Create"));
    gtk_menu_button_set_icon_name(GTK_MENU_BUTTON(b), "folder-new-symbolic");
    gtk_widget_set_tooltip_text(b, _("Create Folder"));
    gtk_label_set_xalign(GTK_LABEL(l), 0);
    gtk_widget_add_css_class(ok, "suggested-action");
    gtk_box_append(GTK_BOX(row), e);
    gtk_box_append(GTK_BOX(row), ok);
    gtk_box_append(GTK_BOX(box), l);
    gtk_box_append(GTK_BOX(box), row);
    gtk_widget_set_margin_start(box, 6), gtk_widget_set_margin_end(box, 6);
    gtk_widget_set_margin_top(box, 6), gtk_widget_set_margin_bottom(box, 6);
    gtk_popover_set_child(GTK_POPOVER(p), box);
    gtk_menu_button_set_popover(GTK_MENU_BUTTON(b), p);
    g_signal_connect(e, "activate", G_CALLBACK(made_folder), w);
    g_signal_connect(ok, "clicked", G_CALLBACK(make_folder), e);
    return b;
}
static void show_action(GtkFileChooserWidget *w) {
    gboolean save = F(w)->action == SAVE;
    gtk_widget_set_visible(F(w)->name_row, save);
    gtk_widget_set_visible(F(w)->new_folder, F(w)->create_folders && F(w)->action != GTK_FILE_CHOOSER_ACTION_OPEN);
    gtk_tree_selection_set_mode(gtk_tree_view_get_selection(GTK_TREE_VIEW(F(w)->list)),
                                F(w)->select_multiple && !save ? GTK_SELECTION_MULTIPLE : GTK_SELECTION_SINGLE);
}
void gtk_file_chooser_widget__changed(GtkFileChooserWidget *w, int prop) {
    switch (prop) {
    case P_GTK_FILE_CHOOSER_WIDGET_ACTION:
        show_action(w);
        if (F(w)->folder)
            load(w);
        break;
    case P_GTK_FILE_CHOOSER_WIDGET_CREATE_FOLDERS:
    case P_GTK_FILE_CHOOSER_WIDGET_SELECT_MULTIPLE:
        show_action(w);
        break;
    case P_GTK_FILE_CHOOSER_WIDGET_FILTER:
        refilter(w);
        show_filters(w);
        break;
    case P_GTK_FILE_CHOOSER_WIDGET_SEARCH_MODE:
        gtk_widget_set_visible(F(w)->search, F(w)->search_mode);
        if (F(w)->search_mode)
            gtk_widget_grab_focus(F(w)->search);
        refilter(w);
        break;
    }
}
static void enter_typed(GtkEntry *e, GtkFileChooserWidget *w) {
    answer(w);
}
static GtkTreeViewColumn *column(GtkFileChooserWidget *w, const char *title, int text, int sort, gboolean dim) {
    GtkCellRenderer *r = gtk_cell_renderer_text_new();
    GtkTreeViewColumn *c = gtk_tree_view_column_new_with_attributes(title, r, "text", text, "sensitive", SENSITIVE, NULL);
    if (dim)
        g_object_set(r, "xalign", 1.0f, "xpad", 6, NULL);
    else
        g_object_set(r, "ellipsize", PANGO_ELLIPSIZE_MIDDLE, "ypad", 4, NULL);
    gtk_tree_view_column_set_sort_column_id(c, sort);
    gtk_tree_view_append_column(GTK_TREE_VIEW(F(w)->list), c);
    return c;
}
static void widget_map(GtkWidget *w) {
    if (!F(w)->folder) {
        char *here = g_get_current_dir();
        gboolean from_home = !strcmp(here, "/");
        GFile *f = g_file_new_for_path(from_home ? g_get_home_dir() : here);
        enter(GTK_FILE_CHOOSER_WIDGET(w), f);
        g_object_unref(f);
        g_free(here);
    }
    GTK_WIDGET_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->map(w);
    gtk_widget_grab_focus(F(w)->action == SAVE ? F(w)->name : F(w)->list);
}
static void widget_dispose(GObject *o) {
    GtkFileChooserWidgetFields *f = F(o);
    if (f->loading)
        g_cancellable_cancel(f->loading);
    g_clear_object(&f->loading);
    g_clear_handle_id(&f->reload, g_source_remove);
    if (f->monitor)
        g_file_monitor_cancel(f->monitor);
    g_clear_object(&f->monitor);
    if (f->volumes)
        g_signal_handlers_disconnect_by_data(f->volumes, o);
    g_clear_object(&f->volumes);
    f->quiet = TRUE;
    g_clear_pointer(&f->box, gtk_widget_unparent);
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->dispose(o);
}
void gtk_file_chooser_widget__finalize(GtkFileChooserWidget *w) {
    g_clear_object(&F(w)->store);
    g_clear_object(&F(w)->filtered);
    g_clear_object(&F(w)->offered);
    g_clear_object(&F(w)->shortcuts);
    g_clear_object(&F(w)->folder);
    g_clear_object(&F(w)->wanted);
    g_clear_object(&F(w)->typed);
    g_ptr_array_unref(F(w)->choices);
}
void gtk_file_chooser_widget__class_init(GtkWidgetClass *c) {
    G_OBJECT_CLASS(c)->dispose = widget_dispose;
    GTK_WIDGET_CLASS(c)->map = widget_map;
    gtk_widget_class_set_layout_manager_type(GTK_WIDGET_CLASS(c), GTK_TYPE_BIN_LAYOUT);
    gtk_widget_class_set_css_name(GTK_WIDGET_CLASS(c), "filechooser");
}
void gtk_file_chooser_widget__init(GtkFileChooserWidget *w) {
    GtkFileChooserWidgetFields *f = F(w);
    f->create_folders = TRUE;
    f->choices = g_ptr_array_new_with_free_func(choice_free);
    f->offered = g_list_store_new(GTK_TYPE_FILE_FILTER);
    f->shortcuts = g_list_store_new(G_TYPE_FILE);
    gtk_file_chooser_widget__put_filters(w, G_LIST_MODEL(f->offered));
    gtk_file_chooser_widget__put_shortcut_folders(w, G_LIST_MODEL(f->shortcuts));
    f->box = gtk_box_new(DOWN, 0);
    gtk_widget_set_parent(f->box, GTK_WIDGET(w));

    /* The name, to save */
    f->name_row = gtk_box_new(ACROSS, 6);
    GtkWidget *l = gtk_label_new_with_mnemonic(_("_Name:"));
    f->name = gtk_entry_new();
    gtk_widget_set_hexpand(f->name, TRUE);
    gtk_label_set_mnemonic_widget(GTK_LABEL(l), f->name);
    gtk_box_append(GTK_BOX(f->name_row), l);
    gtk_box_append(GTK_BOX(f->name_row), f->name);
    gtk_widget_set_margin_start(f->name_row, 12), gtk_widget_set_margin_end(f->name_row, 12);
    gtk_widget_set_margin_top(f->name_row, 8), gtk_widget_set_margin_bottom(f->name_row, 8);
    gtk_box_append(GTK_BOX(f->box), f->name_row);
    g_signal_connect(f->name, "activate", G_CALLBACK(enter_typed), w);

    GtkWidget *halves = gtk_paned_new(ACROSS), *right = gtk_box_new(DOWN, 0), *bar = gtk_box_new(ACROSS, 6);
    gtk_widget_set_vexpand(halves, TRUE);
    gtk_box_append(GTK_BOX(f->box), halves);
    f->places = gtk_list_box_new();
    gtk_widget_add_css_class(f->places, "navigation-sidebar");
    GtkWidget *side = gtk_scrolled_window_new();
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(side), GTK_POLICY_NEVER, GTK_POLICY_AUTOMATIC);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(side), f->places);
    gtk_widget_set_size_request(side, 170, -1);
    gtk_paned_set_start_child(GTK_PANED(halves), side);
    gtk_paned_set_resize_start_child(GTK_PANED(halves), FALSE);
    gtk_paned_set_shrink_start_child(GTK_PANED(halves), FALSE);
    gtk_paned_set_end_child(GTK_PANED(halves), right);
    g_signal_connect(f->places, "row-activated", G_CALLBACK(place_chosen), w);

    f->top = gtk_stack_new();
    f->way = gtk_box_new(ACROSS, 0);
    f->way_scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(f->way_scroll), GTK_POLICY_EXTERNAL, GTK_POLICY_NEVER);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(f->way_scroll), f->way);
    gtk_stack_add_child(GTK_STACK(f->top), f->way_scroll);
    f->location = gtk_entry_new();
    gtk_stack_add_child(GTK_STACK(f->top), f->location);
    gtk_widget_set_hexpand(f->top, TRUE);
    g_signal_connect(f->location, "activate", G_CALLBACK(enter_typed), w);
    GtkWidget *find = gtk_toggle_button_new();
    gtk_button_set_icon_name(GTK_BUTTON(find), "edit-find-symbolic");
    g_object_bind_property(w, "search-mode", find, "active", G_BINDING_BIDIRECTIONAL);
    f->new_folder = folder_button(w);
    gtk_box_append(GTK_BOX(bar), f->top);
    gtk_box_append(GTK_BOX(bar), f->new_folder);
    gtk_box_append(GTK_BOX(bar), find);
    gtk_widget_set_margin_start(bar, 6), gtk_widget_set_margin_end(bar, 6);
    gtk_widget_set_margin_top(bar, 6), gtk_widget_set_margin_bottom(bar, 6);
    gtk_box_append(GTK_BOX(right), bar);
    f->search = gtk_search_entry_new();
    gtk_widget_set_visible(f->search, FALSE);
    gtk_widget_set_margin_start(f->search, 6), gtk_widget_set_margin_end(f->search, 6);
    gtk_widget_set_margin_bottom(f->search, 6);
    gtk_box_append(GTK_BOX(right), f->search);
    g_signal_connect_swapped(f->search, "search-changed", G_CALLBACK(refilter), w);
    f->message = gtk_label_new("");
    gtk_label_set_wrap(GTK_LABEL(f->message), TRUE);
    gtk_widget_add_css_class(f->message, "error");
    gtk_widget_set_visible(f->message, FALSE);
    gtk_box_append(GTK_BOX(right), f->message);

    f->store = gtk_list_store_new(COLUMNS, G_TYPE_ICON, G_TYPE_STRING, G_TYPE_STRING, G_TYPE_STRING, G_TYPE_FILE,
                                  G_TYPE_FILE_INFO, G_TYPE_INT64, G_TYPE_INT64, G_TYPE_BOOLEAN, G_TYPE_BOOLEAN);
    static const int sorts[] = {NAME, BYTES, SECONDS};
    for (int i = 0; i < 3; i++)
        gtk_tree_sortable_set_sort_func(GTK_TREE_SORTABLE(f->store), sorts[i], compare, GINT_TO_POINTER(sorts[i]), NULL);
    gtk_tree_sortable_set_sort_column_id(GTK_TREE_SORTABLE(f->store), NAME, GTK_SORT_ASCENDING);
    f->filtered = gtk_tree_model_filter_new(GTK_TREE_MODEL(f->store), NULL);
    gtk_tree_model_filter_set_visible_func(GTK_TREE_MODEL_FILTER(f->filtered), fits, w, NULL);
    f->list = gtk_tree_view_new_with_model(f->filtered);
    gtk_tree_view_set_search_column(GTK_TREE_VIEW(f->list), NAME);
    GtkTreeViewColumn *c = column(w, _("Name"), NAME, NAME, FALSE);
    GtkCellRenderer *r = gtk_cell_renderer_pixbuf_new();
    gtk_tree_view_column_set_expand(c, TRUE);
    gtk_tree_view_column_pack_start(c, r, FALSE);
    gtk_cell_layout_reorder(GTK_CELL_LAYOUT(c), r, 0);
    g_object_set(r, "xpad", 4, NULL);
    gtk_tree_view_column_set_attributes(c, r, "gicon", ICON, "sensitive", SENSITIVE, NULL);
    column(w, _("Size"), SIZE, BYTES, TRUE);
    column(w, _("Modified"), TIME, SECONDS, TRUE);
    /* Clicks on the titles go to the rows below the filter. */
    kg_tree_sort_by(GTK_TREE_VIEW(f->list), GTK_TREE_SORTABLE(f->store));
    GtkWidget *scroll = gtk_scrolled_window_new();
    gtk_widget_set_vexpand(scroll, TRUE);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), f->list);
    gtk_box_append(GTK_BOX(right), scroll);
    g_signal_connect(f->list, "row-activated", G_CALLBACK(row_used), w);
    g_signal_connect(gtk_tree_view_get_selection(GTK_TREE_VIEW(f->list)), "changed", G_CALLBACK(selection_changed), w);

    /* Below: what the app adds, and kinds of files */
    f->extra = gtk_box_new(ACROSS, 12);
    f->choose_filter = gtk_drop_down_new(NULL, gtk_property_expression_new(GTK_TYPE_FILE_FILTER, NULL, "name"));
    gtk_drop_down_set_model(GTK_DROP_DOWN(f->choose_filter), G_LIST_MODEL(f->offered));
    g_signal_connect(f->choose_filter, "notify::selected", G_CALLBACK(filter_chosen), w);
    gtk_widget_set_halign(f->choose_filter, GTK_ALIGN_END);
    gtk_widget_set_hexpand(f->choose_filter, TRUE);
    gtk_widget_set_visible(f->choose_filter, FALSE);
    gtk_box_append(GTK_BOX(f->extra), f->choose_filter);
    gtk_widget_set_margin_start(f->extra, 6), gtk_widget_set_margin_end(f->extra, 6);
    gtk_box_append(GTK_BOX(f->box), f->extra);

    GtkEventController *k = gtk_event_controller_key_new();
    gtk_event_controller_set_propagation_phase(k, GTK_PHASE_CAPTURE);
    g_signal_connect(k, "key-pressed", G_CALLBACK(key), w);
    gtk_widget_add_controller(GTK_WIDGET(w), k);
    f->volumes = g_volume_monitor_get();
    g_signal_connect_swapped(f->volumes, "mount-added", G_CALLBACK(fill_places), w);
    g_signal_connect_swapped(f->volumes, "mount-removed", G_CALLBACK(fill_places), w);
    g_signal_connect_object(f->shortcuts, "items-changed", G_CALLBACK(fill_places), w, G_CONNECT_SWAPPED);
    fill_places(w);
    show_action(w);
}

/* ---- GtkFileChooser: the widget itself, or the one in a dialog ---- */

#define FD(d) GTK_FILE_CHOOSER_DIALOG_P(d)
#define FN(n) GTK_FILE_CHOOSER_NATIVE_P(n)

static GtkFileChooserWidget *core(GtkFileChooser *c) {
    if (GTK_IS_FILE_CHOOSER_DIALOG(c))
        return GTK_FILE_CHOOSER_WIDGET(FD(c)->inner);
    if (GTK_IS_FILE_CHOOSER_NATIVE(c))
        return GTK_FILE_CHOOSER_WIDGET(FD(FN(c)->dialog)->inner);
    return GTK_FILE_CHOOSER_WIDGET(c);
}
void gtk_file_chooser_add_filter(GtkFileChooser *c, GtkFileFilter *f) {
    GtkFileChooserWidget *w = core(c);
    g_list_store_append(F(w)->offered, f);
    if (!F(w)->filter)
        gtk_file_chooser_widget__put_filter(w, f);
    show_filters(w);
}
void gtk_file_chooser_remove_filter(GtkFileChooser *c, GtkFileFilter *f) {
    GtkFileChooserWidget *w = core(c);
    guint at;
    if (g_list_store_find(F(w)->offered, f, &at))
        g_list_store_remove(F(w)->offered, at);
    if (F(w)->filter == f)
        gtk_file_chooser_widget__put_filter(w, NULL);
    show_filters(w);
}
gboolean gtk_file_chooser_add_shortcut_folder(GtkFileChooser *c, GFile *f, GError **error) {
    g_list_store_append(F(core(c))->shortcuts, f);
    return TRUE;
}
static gboolean same_file(gconstpointer a, gconstpointer b) {
    return g_file_equal(G_FILE(a), G_FILE(b));
}
gboolean gtk_file_chooser_remove_shortcut_folder(GtkFileChooser *c, GFile *f, GError **error) {
    guint at;
    if (g_list_store_find_with_equal_func(F(core(c))->shortcuts, f, same_file, &at)) {
        g_list_store_remove(F(core(c))->shortcuts, at);
        return TRUE;
    }
    g_set_error(error, GTK_FILE_CHOOSER_ERROR, GTK_FILE_CHOOSER_ERROR_NONEXISTENT, "Shortcut doesn't exist");
    return FALSE;
}
gboolean gtk_file_chooser_set_current_folder(GtkFileChooser *c, GFile *f, GError **error) {
    if (f)
        enter(core(c), f);
    return TRUE;
}
GFile *gtk_file_chooser_get_current_folder(GtkFileChooser *c) {
    GFile *f = F(core(c))->folder;
    return f ? g_object_ref(f) : NULL;
}
void gtk_file_chooser_set_current_name(GtkFileChooser *c, const char *name) {
    gtk_editable_set_text(GTK_EDITABLE(F(core(c))->name), name ? name : "");
}
char *gtk_file_chooser_get_current_name(GtkFileChooser *c) {
    return g_strdup(gtk_editable_get_text(GTK_EDITABLE(F(core(c))->name)));
}
gboolean gtk_file_chooser_set_file(GtkFileChooser *c, GFile *f, GError **error) {
    GtkFileChooserWidget *w = core(c);
    GFile *up = f ? g_file_get_parent(f) : NULL;
    if (F(w)->action == SAVE && f) {
        char *base = g_file_get_basename(f), *name = g_filename_display_name(base);
        gtk_editable_set_text(GTK_EDITABLE(F(w)->name), name);
        g_free(base), g_free(name);
    }
    g_set_object(&F(w)->wanted, f);
    if (up || f)
        enter(w, up ? up : f);
    g_clear_object(&up);
    return TRUE;
}
GListModel *gtk_file_chooser_get_files(GtkFileChooser *c) {
    return files_of(core(c));
}
GFile *gtk_file_chooser_get_file(GtkFileChooser *c) {
    GListModel *l = files_of(core(c));
    GFile *f = g_list_model_get_item(l, 0);
    g_object_unref(l);
    return f;
}
static Choice *find_choice(GtkFileChooserWidget *w, const char *id) {
    for (guint i = 0; i < F(w)->choices->len; i++) {
        Choice *c = F(w)->choices->pdata[i];
        if (!strcmp(c->id, id))
            return c;
    }
    return NULL;
}
void gtk_file_chooser_add_choice(GtkFileChooser *o, const char *id, const char *label, const char **options,
                                 const char **labels) {
    GtkFileChooserWidget *w = core(o);
    Choice *c = g_new0(Choice, 1);
    c->id = g_strdup(id);
    c->options = g_strdupv((char **) options);
    if (options) {
        c->box = gtk_box_new(ACROSS, 6);
        c->widget = gtk_drop_down_new_from_strings(labels);
        gtk_box_append(GTK_BOX(c->box), gtk_label_new(label));
        gtk_box_append(GTK_BOX(c->box), c->widget);
    } else {
        c->box = c->widget = gtk_check_button_new_with_label(label);
    }
    gtk_widget_insert_before(c->box, F(w)->extra, F(w)->choose_filter);
    g_ptr_array_add(F(w)->choices, c);
}
void gtk_file_chooser_remove_choice(GtkFileChooser *o, const char *id) {
    Choice *c = find_choice(core(o), id);
    if (c) {
        gtk_widget_unparent(c->box);
        g_ptr_array_remove(F(core(o))->choices, c);
    }
}
void gtk_file_chooser_set_choice(GtkFileChooser *o, const char *id, const char *to) {
    Choice *c = find_choice(core(o), id);
    if (c && c->options) {
        for (int i = 0; c->options[i]; i++)
            if (!strcmp(c->options[i], to))
                gtk_drop_down_set_selected(GTK_DROP_DOWN(c->widget), i);
    } else if (c) {
        gtk_check_button_set_active(GTK_CHECK_BUTTON(c->widget), !g_strcmp0(to, "true"));
    }
}
const char *gtk_file_chooser_get_choice(GtkFileChooser *o, const char *id) {
    Choice *c = find_choice(core(o), id);
    if (!c)
        return NULL;
    if (!c->options)
        return gtk_check_button_get_active(GTK_CHECK_BUTTON(c->widget)) ? "true" : "false";
    guint n = gtk_drop_down_get_selected(GTK_DROP_DOWN(c->widget));
    return n < g_strv_length(c->options) ? c->options[n] : NULL;
}

/* ---- GtkFileChooserDialog ---- */

static const char *const shared[] = {"action", "create-folders", "filter", "select-multiple"};

static gboolean says_yes(int id) {
    return id == GTK_RESPONSE_ACCEPT || id == GTK_RESPONSE_OK || id == GTK_RESPONSE_YES || id == GTK_RESPONSE_APPLY;
}
static void before_response(GtkDialog *d, int id, gpointer data) {
    if (says_yes(id) && !ready(GTK_FILE_CHOOSER_WIDGET(FD(d)->inner)))
        g_signal_stop_emission_by_name(d, "response");
}
void gtk_file_chooser_dialog__init(GtkFileChooserDialog *d) {
    FD(d)->create_folders = TRUE;
    FD(d)->inner = gtk_file_chooser_widget_new(GTK_FILE_CHOOSER_ACTION_OPEN);
    for (int i = 0; i < (int) G_N_ELEMENTS(shared); i++)
        g_object_bind_property(FD(d)->inner, shared[i], d, shared[i], G_BINDING_BIDIRECTIONAL | G_BINDING_SYNC_CREATE);
    gtk_file_chooser_dialog__put_filters(d, G_LIST_MODEL(F(FD(d)->inner)->offered));
    gtk_file_chooser_dialog__put_shortcut_folders(d, G_LIST_MODEL(F(FD(d)->inner)->shortcuts));
    gtk_widget_set_vexpand(FD(d)->inner, TRUE);
    gtk_box_append(GTK_BOX(gtk_dialog_get_content_area(GTK_DIALOG(d))), FD(d)->inner);
    gtk_window_set_default_size(GTK_WINDOW(d), 780, 520);
    g_signal_connect(d, "response", G_CALLBACK(before_response), NULL);
}
static GtkWidget *dialog(const char *title, GtkWindow *parent, GtkFileChooserAction a) {
    return g_object_new(GTK_TYPE_FILE_CHOOSER_DIALOG, "title", title ? title : a == SAVE ? _("Save File") : a == FOLDER ? _("Select a Folder") : _("Select a File"),
                        "action", a, "transient-for", parent, "use-header-bar", TRUE, NULL);
}
GtkWidget *gtk_file_chooser_dialog_new(const char *title, GtkWindow *parent, GtkFileChooserAction a, const char *button, ...) {
    GtkWidget *w = dialog(title, parent, a);
    va_list args;
    int id = 0;
    va_start(args, button);
    for (const char *b = button; b; b = va_arg(args, const char *)) {
        id = va_arg(args, int);
        GtkWidget *k = gtk_dialog_add_button(GTK_DIALOG(w), b, id);
        if (says_yes(id)) {
            gtk_dialog_set_default_response(GTK_DIALOG(w), id);
            gtk_widget_add_css_class(k, "suggested-action");
        }
    }
    va_end(args);
    return w;
}
static void two_buttons(GtkWidget *w, const char *accept, const char *cancel) {
    GtkFileChooserAction a = FD(w)->action;
    gtk_dialog_add_button(GTK_DIALOG(w), cancel ? cancel : _("_Cancel"), GTK_RESPONSE_CANCEL);
    GtkWidget *b = gtk_dialog_add_button(GTK_DIALOG(w), accept ? accept : a == SAVE ? _("_Save") : a == FOLDER ? _("_Select") : _("_Open"), GTK_RESPONSE_ACCEPT);
    gtk_widget_add_css_class(b, "suggested-action");
    gtk_dialog_set_default_response(GTK_DIALOG(w), GTK_RESPONSE_ACCEPT);
}

/* ---- GtkFileChooserNative: ours is the desktop's ---- */

static void native_response(GtkDialog *d, int id, GtkFileChooserNative *n) {
    gtk_widget_set_visible(GTK_WIDGET(d), FALSE);
    if (GTK_NATIVE_DIALOG_P(n)->visible) {
        g_object_ref(n);
        gtk_native_dialog__put_visible(GTK_NATIVE_DIALOG(n), FALSE);
        g_signal_emit_by_name(n, "response", id == GTK_RESPONSE_DELETE_EVENT ? GTK_RESPONSE_CANCEL : id);
        g_object_unref(n);
    }
}
static gboolean native_close(GtkWindow *w, gpointer n) {
    gtk_dialog_response(GTK_DIALOG(w), GTK_RESPONSE_CANCEL);
    return TRUE;
}
static void native_show(GtkNativeDialog *n) {
    GtkWidget *d = FN(n)->dialog;
    if (!FN(n)->labeled)
        two_buttons(d, FN(n)->accept_label, FN(n)->cancel_label);
    FN(n)->labeled = TRUE;
    if (GTK_NATIVE_DIALOG_P(n)->title)
        gtk_window_set_title(GTK_WINDOW(d), GTK_NATIVE_DIALOG_P(n)->title);
    gtk_window_set_modal(GTK_WINDOW(d), GTK_NATIVE_DIALOG_P(n)->modal);
    gtk_window_set_transient_for(GTK_WINDOW(d), GTK_NATIVE_DIALOG_P(n)->transient_for);
    gtk_window_present(GTK_WINDOW(d));
}
static void native_hide(GtkNativeDialog *n) {
    if (FN(n)->dialog)
        gtk_widget_set_visible(FN(n)->dialog, FALSE);
}
static void native_dispose(GObject *o) {
    if (FN(o)->dialog) {
        g_signal_handlers_disconnect_by_data(FN(o)->dialog, o);
        gtk_window_destroy(GTK_WINDOW(FN(o)->dialog));
        g_clear_object(&FN(o)->dialog);
    }
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_NATIVE_DIALOG))->dispose(o);
}
void gtk_file_chooser_native__class_init(GtkFileChooserNativeClass *c) {
    G_OBJECT_CLASS(c)->dispose = native_dispose;
    GTK_NATIVE_DIALOG_CLASS(c)->show = native_show;
    GTK_NATIVE_DIALOG_CLASS(c)->hide = native_hide;
}
void gtk_file_chooser_native__init(GtkFileChooserNative *n) {
    GtkWidget *d = FN(n)->dialog = g_object_ref(dialog(NULL, NULL, GTK_FILE_CHOOSER_ACTION_OPEN));
    FN(n)->create_folders = TRUE;
    for (int i = 0; i < (int) G_N_ELEMENTS(shared); i++)
        g_object_bind_property(d, shared[i], n, shared[i], G_BINDING_BIDIRECTIONAL | G_BINDING_SYNC_CREATE);
    gtk_file_chooser_native__put_filters(n, FD(d)->filters);
    gtk_file_chooser_native__put_shortcut_folders(n, FD(d)->shortcut_folders);
    g_signal_connect(d, "response", G_CALLBACK(native_response), n);
    g_signal_connect(d, "close-request", G_CALLBACK(native_close), n);
}
GtkFileChooserNative *gtk_file_chooser_native_new(const char *title, GtkWindow *parent, GtkFileChooserAction a,
                                                  const char *accept, const char *cancel) {
    return g_object_new(GTK_TYPE_FILE_CHOOSER_NATIVE, "title", title, "action", a, "transient-for", parent, "accept-label",
                        accept, "cancel-label", cancel, NULL);
}

/* ---- GtkFileDialog ---- */

#define D(d) GTK_FILE_DIALOG_P(d)

static void take_one(GtkWidget *w, GTask *t) {
    g_task_return_pointer(t, gtk_file_chooser_get_file(GTK_FILE_CHOOSER(w)), g_object_unref);
}
static void take_all(GtkWidget *w, GTask *t) {
    g_task_return_pointer(t, gtk_file_chooser_get_files(GTK_FILE_CHOOSER(w)), g_object_unref);
}
static void ask(GtkFileDialog *d, GtkWindow *parent, GtkFileChooserAction a, gboolean several, GCancellable *c,
                GAsyncReadyCallback f, gpointer data) {
    GtkWidget *w = dialog(D(d)->title, parent, a);
    GtkFileChooser *o = GTK_FILE_CHOOSER(w);
    two_buttons(w, D(d)->accept_label, NULL);
    gtk_file_chooser_set_select_multiple(o, several);
    for (guint i = 0; D(d)->filters && i < g_list_model_get_n_items(D(d)->filters); i++) {
        GtkFileFilter *k = g_list_model_get_item(D(d)->filters, i);
        gtk_file_chooser_add_filter(o, k);
        g_object_unref(k);
    }
    if (D(d)->default_filter)
        gtk_file_chooser_set_filter(o, D(d)->default_filter);
    if (D(d)->initial_folder)
        gtk_file_chooser_set_current_folder(o, D(d)->initial_folder, NULL);
    if (D(d)->initial_file)
        gtk_file_chooser_set_file(o, D(d)->initial_file, NULL);
    if (D(d)->initial_name && a == SAVE)
        gtk_file_chooser_set_current_name(o, D(d)->initial_name);
    kg_ask(d, w, parent, D(d)->modal, c, f, data, several ? take_all : take_one);
}
/* The next one starts where this one ended. */
static void remember(GtkFileDialog *d, GFile *f) {
    GFile *up = f ? g_file_get_parent(f) : NULL;
    if (up)
        gtk_file_dialog__put_initial_folder(d, up);
    g_clear_object(&up);
}
#define ONE(name, action)                                                                                              \
    void gtk_file_dialog_##name(GtkFileDialog *d, GtkWindow *parent, GCancellable *c, GAsyncReadyCallback f,           \
                                gpointer data) {                                                                       \
        ask(d, parent, action, FALSE, c, f, data);                                                                     \
    }                                                                                                                  \
    GFile *gtk_file_dialog_##name##_finish(GtkFileDialog *d, GAsyncResult *r, GError **error) {                        \
        GFile *f = g_task_propagate_pointer(G_TASK(r), error);                                                         \
        remember(d, f);                                                                                                \
        return f;                                                                                                      \
    }
#define SEVERAL(name, action)                                                                                          \
    void gtk_file_dialog_##name(GtkFileDialog *d, GtkWindow *parent, GCancellable *c, GAsyncReadyCallback f,           \
                                gpointer data) {                                                                       \
        ask(d, parent, action, TRUE, c, f, data);                                                                      \
    }                                                                                                                  \
    GListModel *gtk_file_dialog_##name##_finish(GtkFileDialog *d, GAsyncResult *r, GError **error) {                   \
        return g_task_propagate_pointer(G_TASK(r), error);                                                             \
    }
ONE(open, GTK_FILE_CHOOSER_ACTION_OPEN)
ONE(save, SAVE)
ONE(select_folder, FOLDER)
SEVERAL(open_multiple, GTK_FILE_CHOOSER_ACTION_OPEN)
SEVERAL(select_multiple_folders, FOLDER)
