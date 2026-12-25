/* SPDX-License-Identifier: LGPL-2.1-or-later
 * Preloaded into an app, prints where all its widgets are, whichever GTK it uses.
 * PLACES is after how many milliseconds. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <gtk/gtk.h>

static int by_name(const void *a, const void *b) {
    return strcmp(*(char **) a, *(char **) b);
}
static void show(GtkWidget *w, GtkWidget *top, int depth) {
    graphene_rect_t r;
    if (!gtk_widget_get_mapped(w))
        return;
    if (!gtk_widget_compute_bounds(w, top, &r))
        r = GRAPHENE_RECT_INIT(-1, -1, -1, -1);
    char **classes = gtk_widget_get_css_classes(w);
    qsort(classes, g_strv_length(classes), sizeof *classes, by_name);
    char *all = g_strjoinv(".", classes);
    g_print("@%*s%s%s%s %g,%g %gx%g", depth, "", gtk_widget_get_css_name(w), *all ? "." : "", all, r.origin.x, r.origin.y,
            r.size.width, r.size.height);
    int m[4];
    gtk_widget_measure(w, GTK_ORIENTATION_HORIZONTAL, -1, &m[0], &m[1], NULL, NULL);
    gtk_widget_measure(w, GTK_ORIENTATION_VERTICAL, -1, &m[2], &m[3], NULL, NULL);
    g_print(" wants %d-%d %d-%d", m[0], m[1], m[2], m[3]);
    g_print(" grows %d%d", gtk_widget_compute_expand(w, GTK_ORIENTATION_HORIZONTAL),
            gtk_widget_compute_expand(w, GTK_ORIENTATION_VERTICAL));
    if (GTK_IS_LABEL(w)) {
        char *text = g_strescape(gtk_label_get_text(GTK_LABEL(w)), NULL);
        g_print(" \"%.30s\"", text);
        g_free(text);
    }
    g_print("\n");
    g_free(all);
    g_strfreev(classes);
    for (GtkWidget *c = gtk_widget_get_first_child(w); c; c = gtk_widget_get_next_sibling(c))
        show(c, top, depth + 1);
}

static gboolean now(gpointer data) {
    GListModel *all = gtk_window_get_toplevels();
    for (guint i = 0; i < g_list_model_get_n_items(all); i++) {
        GtkWidget *w = g_list_model_get_item(all, i);
        show(w, w, 0);
        GtkWidget *f = gtk_window_get_focus(GTK_WINDOW(w));
        g_print("focus: %s in %s\n", f ? gtk_widget_get_css_name(f) : "none",
                f && gtk_widget_get_parent(f) ? gtk_widget_get_css_name(gtk_widget_get_parent(f)) : "none");
        g_object_unref(w);
    }
    return G_SOURCE_REMOVE;
}

__attribute__((constructor)) static void start(void) {
    if (g_getenv("PLACES"))
        g_timeout_add(atoi(g_getenv("PLACES")), now, NULL);
}

/* The real one puts letters on whole pixels, ours where they belong. That is meant to
 * differ and would hide what isn't, so it's turned off. */
PangoContext *pango_font_map_create_context(PangoFontMap *map) {
    static PangoContext *(*real)(PangoFontMap *);
    static void (*set)(PangoContext *, gboolean);
    if (!real) {
        real = dlsym(RTLD_NEXT, "pango_font_map_create_context");
        set = dlsym(RTLD_NEXT, "pango_context_set_round_glyph_positions");
    }
    PangoContext *c = real(map);
    if (g_getenv("PLACES"))
        set(c, FALSE);
    return c;
}
void pango_context_set_round_glyph_positions(PangoContext *c, gboolean on) {}
