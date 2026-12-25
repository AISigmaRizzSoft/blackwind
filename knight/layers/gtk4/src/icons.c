/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Icons by name, and the widgets that show pictures. */
#include "internal.h"
#include <math.h>
#include <string.h>

/* ---- Finding them ---- */

typedef struct {
    char *path; /* without the end if it's a resource, too */
    int size, min, max;
    gboolean resource, symbolic;
} Found;
static void free_found(gpointer p) {
    g_free(((Found *) p)->path);
    g_free(p);
}

#define I(t) GTK_ICON_THEME_P(t)

static const char *const ends[] = {"-symbolic.symbolic.png", "-symbolic.svg", ".symbolic.png", ".svg", ".png", ".xpm"};

/* Icons of one theme: name to what there is. */
static GHashTable *themes; /* name of theme to it, or none */
static void remember(GHashTable *to, const char *file, char *take, int size, int min, int max, gboolean resource) {
    for (guint i = 0; i < G_N_ELEMENTS(ends); i++)
        if (g_str_has_suffix(file, ends[i])) {
            gboolean symbolic = i < 3;
            char *name = g_strndup(file, strlen(file) - strlen(ends[i]) + (i < 2 ? strlen("-symbolic") : 0));
            GPtrArray *all = g_hash_table_lookup(to, name);
            if (!all) {
                all = g_ptr_array_new_with_free_func(free_found);
                g_hash_table_insert(to, g_strdup(name), all);
            }
            Found *f = g_new0(Found, 1);
            *f = (Found) {take, size, min, max, resource, symbolic || g_str_has_suffix(name, "-symbolic")};
            g_ptr_array_add(all, f);
            g_free(name);
            return;
        }
    g_free(take);
}
static GHashTable *new_theme(void) {
    return g_hash_table_new_full(g_str_hash, g_str_equal, g_free, (GDestroyNotify) g_ptr_array_unref);
}
static void read_folder(GHashTable *to, const char *path, int size, int min, int max) {
    GDir *d = g_dir_open(path, 0, NULL);
    const char *name;
    while (d && (name = g_dir_read_name(d)))
        remember(to, name, g_build_filename(path, name, NULL), size, min, max, FALSE);
    if (d)
        g_dir_close(d);
}

typedef struct {
    GHashTable *icons;
    char **inherits;
} Theme;

static Theme *theme(GtkIconTheme *t, const char *name) {
    char *key = g_strdup_printf("%p/%s", t, name);
    Theme *found = themes ? g_hash_table_lookup(themes, key) : NULL;
    if (!themes)
        themes = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    if (found) {
        g_free(key);
        return found;
    }
    found = g_new0(Theme, 1);
    found->icons = new_theme();
    g_hash_table_insert(themes, key, found);
    /* The first index is the one that counts, but it can be in many places. */
    GKeyFile *index = NULL;
    for (char **p = I(t)->search_path; p && *p && !index; p++) {
        char *file = g_build_filename(*p, name, "index.theme", NULL);
        GKeyFile *k = g_key_file_new();
        g_key_file_set_list_separator(k, ',');
        if (g_key_file_load_from_file(k, file, 0, NULL))
            index = k;
        else
            g_key_file_unref(k);
        g_free(file);
    }
    if (!index)
        return found;
    found->inherits = g_key_file_get_string_list(index, "Icon Theme", "Inherits", NULL, NULL);
    const char *lists[] = {"Directories", "ScaledDirectories"};
    for (int l = 0; l < 2; l++) {
        char **folders = g_key_file_get_string_list(index, "Icon Theme", lists[l], NULL, NULL);
        for (char **f = folders; f && *f; f++) {
            int size = g_key_file_get_integer(index, *f, "Size", NULL);
            int scale = MAX(1, g_key_file_get_integer(index, *f, "Scale", NULL));
            int min = size, max = size;
            char *type = g_key_file_get_string(index, *f, "Type", NULL);
            if (scale > 1) {
                g_free(type);
                continue;
            }
            if (!g_strcmp0(type, "Scalable")) {
                min = g_key_file_get_integer(index, *f, "MinSize", NULL);
                max = g_key_file_get_integer(index, *f, "MaxSize", NULL);
                min = min ? min : size, max = max ? max : size;
            } else if (g_strcmp0(type, "Fixed")) {
                min = size - 2, max = size + 2;
            }
            g_free(type);
            for (char **p = I(t)->search_path; p && *p; p++) {
                char *path = g_build_filename(*p, name, *f, NULL);
                read_folder(found->icons, path, size, min, max);
                g_free(path);
            }
        }
        g_strfreev(folders);
    }
    g_key_file_unref(index);
    return found;
}

/* What apps bring along: PATH/SIZE/CONTEXT/NAME or PATH/NAME */
static void read_resources(GHashTable *to, const char *path, int size) {
    char **names = g_resources_enumerate_children(path, 0, NULL);
    for (char **n = names; n && *n; n++) {
        char *full = g_strconcat(path, *n, NULL);
        size_t len = strlen(*n);
        if (len && (*n)[len - 1] == '/') {
            int s = atoi(*n);
            read_resources(to, full, s ? s : size);
            g_free(full);
        } else {
            remember(to, *n, full, size ? size : 16, size ? size : 1, size ? size : 1024, TRUE);
        }
    }
    g_strfreev(names);
}

static Found *best(GHashTable *in, const char *name, int size) {
    GPtrArray *all = g_hash_table_lookup(in, name);
    Found *found = NULL;
    int away = G_MAXINT;
    for (guint i = 0; all && i < all->len; i++) {
        Found *f = all->pdata[i];
        int d = size < f->min ? f->min - size : size > f->max ? (size - f->max) * 2 : 0;
        if (d < away)
            away = d, found = f;
    }
    return found;
}

static void visit(GtkIconTheme *t, GPtrArray *chain, const char *name) {
    for (guint i = 0; i < chain->len; i++)
        if (!strcmp(chain->pdata[i], name))
            return;
    g_ptr_array_add(chain, g_strdup(name));
    Theme *h = theme(t, name);
    for (char **i = h->inherits; i && *i; i++)
        if (strcmp(*i, "hicolor"))
            visit(t, chain, *i);
}

static void look(GtkIconTheme *);
char **gtk_icon_theme_get_icon_names(GtkIconTheme *t) {
    look(t);
    GHashTable *all = g_hash_table_new(g_str_hash, g_str_equal);
    for (guint i = 0; i <= I(t)->chain->len; i++) {
        GHashTableIter n;
        gpointer name;
        g_hash_table_iter_init(&n, i ? theme(t, I(t)->chain->pdata[i - 1])->icons : I(t)->found);
        while (g_hash_table_iter_next(&n, &name, NULL))
            g_hash_table_add(all, name);
    }
    GPtrArray *out = g_ptr_array_new();
    GHashTableIter n;
    gpointer name;
    g_hash_table_iter_init(&n, all);
    while (g_hash_table_iter_next(&n, &name, NULL))
        g_ptr_array_add(out, g_strdup(name));
    g_ptr_array_add(out, NULL);
    g_hash_table_unref(all);
    return (char **) g_ptr_array_free(out, FALSE);
}
static void forget(GtkIconTheme *t) {
    g_clear_pointer(&I(t)->chain, g_ptr_array_unref);
    g_clear_pointer(&I(t)->found, g_hash_table_unref);
    if (themes)
        g_hash_table_remove_all(themes);
}

static void look(GtkIconTheme *t) {
    GtkIconThemeFields *f = I(t);
    if (!f->chain) {
        f->chain = g_ptr_array_new_with_free_func(g_free);
        if (f->theme_name && *f->theme_name)
            visit(t, f->chain, f->theme_name);
        visit(t, f->chain, "Adwaita");
        visit(t, f->chain, "hicolor");
        /* Those that aren't in any theme. */
        f->found = new_theme();
        for (char **r = f->resource_path; r && *r; r++) {
            char *path = g_str_has_suffix(*r, "/") ? g_strdup(*r) : g_strconcat(*r, "/", NULL);
            read_resources(f->found, path, 0);
            g_free(path);
        }
        for (char **p = f->search_path; p && *p; p++)
            read_folder(f->found, *p, 48, 1, 1024);
    }
}
static Found *find(GtkIconTheme *t, const char *name, int size) {
    GtkIconThemeFields *f = I(t);
    look(t);
    Found *found = NULL;
    for (guint i = 0; !found && i < f->chain->len; i++)
        found = best(theme(t, f->chain->pdata[i])->icons, name, size);
    /* What an app brings is for what no theme has. */
    if (!found)
        found = best(f->found, name, size);
    return found;
}

void gtk_icon_theme__init(GtkIconTheme *t) {
    GPtrArray *paths = g_ptr_array_new();
    g_ptr_array_add(paths, g_build_filename(g_get_user_data_dir(), "icons", NULL));
    g_ptr_array_add(paths, g_build_filename(g_get_home_dir(), ".icons", NULL));
    for (const char *const *d = g_get_system_data_dirs(); *d; d++)
        g_ptr_array_add(paths, g_build_filename(*d, "icons", NULL));
    for (const char *const *d = g_get_system_data_dirs(); *d; d++)
        g_ptr_array_add(paths, g_build_filename(*d, "pixmaps", NULL));
    g_ptr_array_add(paths, NULL);
    I(t)->search_path = (char **) g_ptr_array_free(paths, FALSE);
}
void gtk_icon_theme__changed(GtkIconTheme *t, int prop) {
    forget(t);
    if (prop != P_GTK_ICON_THEME_ICON_NAMES)
        g_signal_emit_by_name(t, "changed");
}
void gtk_icon_theme__finalize(GtkIconTheme *t) {
    forget(t);
}
GtkIconTheme *gtk_icon_theme_get_for_display(GdkDisplay *d) {
    static GtkIconTheme *t;
    if (!t) {
        t = g_object_new(GTK_TYPE_ICON_THEME, "display", d, NULL);
        GtkSettings *s = gtk_settings_get_default();
        if (s)
            g_object_bind_property(s, "gtk-icon-theme-name", t, "theme-name", G_BINDING_SYNC_CREATE);
    }
    return t;
}
static char **longer(char **list, const char *with) {
    guint n = list ? g_strv_length(list) : 0;
    char **out = g_new0(char *, n + 2);
    for (guint i = 0; i < n; i++)
        out[i] = g_strdup(list[i]);
    out[n] = g_strdup(with);
    return out;
}
void gtk_icon_theme_add_resource_path(GtkIconTheme *t, const char *path) {
    char **all = longer(I(t)->resource_path, path);
    g_object_set(t, "resource-path", all, NULL);
    g_strfreev(all);
}
void gtk_icon_theme_add_search_path(GtkIconTheme *t, const char *path) {
    char **all = longer(I(t)->search_path, path);
    g_object_set(t, "search-path", all, NULL);
    g_strfreev(all);
}
gboolean gtk_icon_theme_has_icon(GtkIconTheme *t, const char *name) {
    return name && find(t, name, 16);
}
gboolean gtk_icon_theme_has_gicon(GtkIconTheme *t, GIcon *icon) {
    if (G_IS_THEMED_ICON(icon)) {
        for (const char *const *n = g_themed_icon_get_names(G_THEMED_ICON(icon)); *n; n++)
            if (gtk_icon_theme_has_icon(t, *n))
                return TRUE;
        return FALSE;
    }
    return TRUE;
}
int *gtk_icon_theme_get_icon_sizes(GtkIconTheme *t, const char *name) {
    int *sizes = g_new0(int, 2);
    Found *f = find(t, name, 48);
    if (f)
        sizes[0] = f->max > f->min + 8 ? -1 : f->size;
    return sizes;
}

/* ---- An icon ---- */

#define P(p) GTK_ICON_PAINTABLE_P(p)

static GtkIconPaintable *paintable_of(const Found *f, const char *name, int size) {
    GtkIconPaintable *p = g_object_new(GTK_TYPE_ICON_PAINTABLE, "icon-name", name, NULL);
    P(p)->is_symbolic = f->symbolic;
    P(p)->size = size;
    if (f->resource)
        P(p)->resource = g_strdup(f->path);
    else
        P(p)->file = g_file_new_for_path(f->path);
    return p;
}
GtkIconPaintable *gtk_icon_theme_lookup_icon(GtkIconTheme *t, const char *name, const char **fallbacks, int size, int scale,
                                             GtkTextDirection dir, GtkIconLookupFlags flags) {
    static GHashTable *made; /* the same icon is wanted again and again */
    char *key = g_strdup_printf("%p/%s/%d/%d", t, name ? name : "", size, flags);
    if (!made)
        made = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, g_object_unref);
    GtkIconPaintable *p = I(t)->chain ? g_hash_table_lookup(made, key) : NULL;
    if (p) {
        g_free(key);
        return g_object_ref(p);
    }
    Found *f = NULL;
    size = MAX(size, 1);
    if (name && flags & GTK_ICON_LOOKUP_FORCE_SYMBOLIC && !g_str_has_suffix(name, "-symbolic")) {
        char *s = g_strconcat(name, "-symbolic", NULL);
        f = find(t, s, size);
        g_free(s);
    }
    if (!f && name && flags & GTK_ICON_LOOKUP_FORCE_REGULAR && g_str_has_suffix(name, "-symbolic")) {
        char *s = g_strndup(name, strlen(name) - strlen("-symbolic"));
        f = find(t, s, size);
        g_free(s);
    }
    if (!f && name)
        f = find(t, name, size);
    for (; !f && fallbacks && *fallbacks; fallbacks++)
        f = find(t, *fallbacks, size);
    if (!f && name && !g_str_has_suffix(name, "-symbolic")) {
        char *s = g_strconcat(name, "-symbolic", NULL);
        f = find(t, s, size);
        g_free(s);
    }
    /* Others leave parts off from the end: network-wired-secure is a network-wired. */
    if (!f && name) {
        gboolean symbolic = g_str_has_suffix(name, "-symbolic");
        char *s = g_strndup(name, strlen(name) - (symbolic ? strlen("-symbolic") : 0)), *dash;
        while (!f && (dash = strrchr(s, '-'))) {
            *dash = 0;
            char *less = g_strconcat(s, symbolic ? "-symbolic" : "", NULL);
            f = find(t, less, size);
            g_free(less);
        }
        g_free(s);
    }
    if (!f)
        f = find(t, "image-missing-symbolic", size);
    static const Found nothing;
    p = paintable_of(f ? f : &nothing, name, size);
    g_hash_table_replace(made, key, g_object_ref(p));
    return p;
}
GtkIconPaintable *gtk_icon_paintable_new_for_file(GFile *file, int size, int scale) {
    GtkIconPaintable *p = g_object_new(GTK_TYPE_ICON_PAINTABLE, "file", file, NULL);
    char *name = g_file_get_basename(file);
    P(p)->size = size;
    P(p)->is_symbolic = name && strstr(name, "symbolic") != NULL;
    g_free(name);
    return p;
}
GtkIconPaintable *gtk_icon_theme_lookup_by_gicon(GtkIconTheme *t, GIcon *icon, int size, int scale, GtkTextDirection dir,
                                                 GtkIconLookupFlags flags) {
    while (G_IS_EMBLEMED_ICON(icon))
        icon = g_emblemed_icon_get_icon(G_EMBLEMED_ICON(icon));
    if (G_IS_THEMED_ICON(icon)) {
        const char *const *n = g_themed_icon_get_names(G_THEMED_ICON(icon));
        return gtk_icon_theme_lookup_icon(t, n[0], (const char **) n + 1, size, scale, dir, flags);
    }
    if (G_IS_FILE_ICON(icon))
        return gtk_icon_paintable_new_for_file(g_file_icon_get_file(G_FILE_ICON(icon)), size, scale);
    GtkIconPaintable *p = g_object_new(GTK_TYPE_ICON_PAINTABLE, NULL);
    P(p)->size = size;
    if (G_IS_LOADABLE_ICON(icon)) {
        GInputStream *s = g_loadable_icon_load(G_LOADABLE_ICON(icon), size, NULL, NULL, NULL);
        GdkPixbuf *b = s ? gdk_pixbuf_new_from_stream_at_scale(s, size, size, TRUE, NULL, NULL) : NULL;
        if (b) {
            GdkTexture *x = gdk_texture_new_for_pixbuf(b);
            cairo_surface_t *kg_texture_surface(GdkTexture *);
            P(p)->surface = cairo_surface_reference(kg_texture_surface(x));
            g_object_unref(x);
            g_object_unref(b);
        }
        g_clear_object(&s);
    }
    P(p)->tried = TRUE;
    return p;
}
gboolean gtk_icon_paintable_is_symbolic(GtkIconPaintable *p) {
    return P(p)->is_symbolic;
}
void gtk_icon_paintable__finalize(GtkIconPaintable *p) {
    g_free(P(p)->resource);
    g_clear_pointer(&P(p)->surface, cairo_surface_destroy);
    g_clear_pointer(&P(p)->many, cairo_surface_destroy);
}
GdkTexture *kg_texture_of(cairo_surface_t *);
cairo_surface_t *kg_texture_surface(GdkTexture *);

static cairo_surface_t *pixels(GtkIconPaintable *p) {
    if (P(p)->tried)
        return P(p)->surface;
    P(p)->tried = TRUE;
    GInputStream *s = NULL;
    GdkPixbuf *b = NULL;
    if (P(p)->resource)
        s = g_resources_open_stream(P(p)->resource, 0, NULL);
    else if (P(p)->file)
        s = G_INPUT_STREAM(g_file_read(P(p)->file, NULL, NULL));
    if (s)
        b = gdk_pixbuf_new_from_stream_at_scale(s, P(p)->size, P(p)->size, TRUE, NULL, NULL);
    if (b) {
        GdkTexture *t = gdk_texture_new_for_pixbuf(b);
        P(p)->surface = cairo_surface_reference(kg_texture_surface(t));
        g_object_unref(t);
        g_object_unref(b);
    }
    g_clear_object(&s);
    return P(p)->surface;
}
/* Symbolic icons may have parts in the colors for errors, warnings and success. */
static cairo_surface_t *in_colors(GtkIconPaintable *p, const GdkRGBA *c, gsize n) {
    GtkIconPaintableFields *f = P(p);
    if (f->plain || n < 4)
        return NULL;
    if (f->many && !memcmp(f->colors, c, sizeof f->colors))
        return f->many;
    char *text = NULL;
    gsize len = 0;
    if (f->resource) {
        GBytes *b = g_resources_lookup_data(f->resource, 0, NULL);
        if (b)
            text = g_strndup(g_bytes_get_data(b, NULL), g_bytes_get_size(b));
        g_clear_pointer(&b, g_bytes_unref);
    } else if (f->file) {
        g_file_load_contents(f->file, NULL, &text, &len, NULL, NULL);
    }
    char *start = text ? strstr(text, "<svg") : NULL;
    char *in = start ? strchr(start, '>') : NULL;
    if (!in || !(strstr(in, "\"warning\"") || strstr(in, "\"error\"") || strstr(in, "\"success\""))) {
        f->plain = TRUE;
        g_free(text);
        return NULL;
    }
    GString *made = g_string_new_len(text, in + 1 - text);
    const char *what[] = {"rect,circle,path", ".error", ".warning", ".success"};
    g_string_append(made, "<style type=\"text/css\">");
    for (int i = 0; i < 4; i++) {
        char alpha[G_ASCII_DTOSTR_BUF_SIZE];
        g_string_append_printf(made, "%s{fill:rgb(%d,%d,%d) !important;fill-opacity:%s}", what[i], (int) round(c[i].red * 255),
                               (int) round(c[i].green * 255), (int) round(c[i].blue * 255),
                               g_ascii_dtostr(alpha, sizeof alpha, c[i].alpha));
    }
    g_string_append(made, "</style>");
    g_string_append(made, in + 1);
    g_free(text);
    GInputStream *s = g_memory_input_stream_new_from_data(made->str, made->len, NULL);
    GdkPixbuf *b = gdk_pixbuf_new_from_stream_at_scale(s, f->size, f->size, TRUE, NULL, NULL);
    g_clear_pointer(&f->many, cairo_surface_destroy);
    if (b) {
        GdkTexture *t = gdk_texture_new_for_pixbuf(b);
        f->many = cairo_surface_reference(kg_texture_surface(t));
        memcpy(f->colors, c, sizeof f->colors);
        g_object_unref(t);
        g_object_unref(b);
    } else {
        f->plain = TRUE;
    }
    g_object_unref(s);
    g_string_free(made, TRUE);
    return f->many;
}
static void draw_colored(GtkSymbolicPaintable *i, GdkSnapshot *to, double w, double h, const GdkRGBA *colors, gsize n) {
    GtkIconPaintable *p = GTK_ICON_PAINTABLE(i);
    GtkSnapshot *s = GTK_SNAPSHOT(to);
    cairo_surface_t *many = P(p)->is_symbolic ? in_colors(p, colors, n) : NULL, *picture = many ? many : pixels(p);
    if (!picture)
        return;
    double pw = cairo_image_surface_get_width(picture), ph = cairo_image_surface_get_height(picture);
    double f = MIN(w / pw, h / ph);
    graphene_rect_t at = GRAPHENE_RECT_INIT((w - pw * f) / 2, (h - ph * f) / 2, pw * f, ph * f);
    GdkTexture *t = kg_texture_of(cairo_surface_reference(picture));
    if (P(p)->is_symbolic && !many) {
        GdkRGBA black = {0, 0, 0, 1};
        gtk_snapshot_push_mask(s, GSK_MASK_MODE_ALPHA);
        gtk_snapshot_append_texture(s, t, &at);
        gtk_snapshot_pop(s);
        gtk_snapshot_append_color(s, n ? &colors[0] : &black, &at);
        gtk_snapshot_pop(s);
    } else {
        gtk_snapshot_append_texture(s, t, &at);
    }
    g_object_unref(t);
}
static void draw_plain(GdkPaintable *p, GdkSnapshot *s, double w, double h) {
    draw_colored(GTK_SYMBOLIC_PAINTABLE(p), s, w, h, NULL, 0);
}
static int icon_size(GdkPaintable *p) {
    return P(p)->size;
}
static GdkPaintableFlags icon_flags(GdkPaintable *p) {
    return GDK_PAINTABLE_STATIC_SIZE | GDK_PAINTABLE_STATIC_CONTENTS;
}
void gtk_icon_paintable__paintable(GdkPaintableInterface *i) {
    i->snapshot = draw_plain;
    i->get_intrinsic_width = icon_size;
    i->get_intrinsic_height = icon_size;
    i->get_flags = icon_flags;
}
void gtk_icon_paintable__symbolic_paintable(GtkSymbolicPaintableInterface *i) {
    i->snapshot_symbolic = draw_colored;
}
static void as_usual(GtkSymbolicPaintable *p, GdkSnapshot *s, double w, double h, const GdkRGBA *c, gsize n) {
    gdk_paintable_snapshot(GDK_PAINTABLE(p), s, w, h);
}
void gtk_symbolic_paintable__default_init(GtkSymbolicPaintableInterface *i) {
    i->snapshot_symbolic = as_usual;
}
void gtk_symbolic_paintable_snapshot_symbolic(GtkSymbolicPaintable *p, GdkSnapshot *s, double w, double h,
                                              const GdkRGBA *c, gsize n) {
    gtk_snapshot_save(GTK_SNAPSHOT(s));
    GTK_SYMBOLIC_PAINTABLE_GET_IFACE(p)->snapshot_symbolic(p, s, w, h, c, n);
    gtk_snapshot_restore(GTK_SNAPSHOT(s));
}

static GtkIconLookupFlags icon_style(GtkWidget *w) {
    int style = kg_css(w)->icon_style;
    return style == 1 ? GTK_ICON_LOOKUP_FORCE_SYMBOLIC : style == 2 ? GTK_ICON_LOOKUP_FORCE_REGULAR : 0;
}
GdkPaintable *kg_icon(GtkWidget *w, const char *name, int size) {
    return GDK_PAINTABLE(gtk_icon_theme_lookup_icon(gtk_icon_theme_get_for_display(gdk_display_get_default()), name, NULL,
                                                    size, 1, GTK_TEXT_DIR_LTR, icon_style(w)));
}
GdkPaintable *kg_gicon(GtkWidget *w, GIcon *icon, int size) {
    if (GDK_IS_PAINTABLE(icon))
        return GDK_PAINTABLE(g_object_ref(icon));
    return GDK_PAINTABLE(gtk_icon_theme_lookup_by_gicon(gtk_icon_theme_get_for_display(gdk_display_get_default()), icon,
                                                        size, 1, GTK_TEXT_DIR_LTR, icon_style(w)));
}
void kg_draw_paintable(GtkWidget *w, GdkPaintable *p, GtkSnapshot *s, double x, double y, double width, double height) {
    if (width <= 0 || height <= 0)
        return;
    gtk_snapshot_save(s);
    gtk_snapshot_translate(s, &GRAPHENE_POINT_INIT(x, y));
    if (GTK_IS_SYMBOLIC_PAINTABLE(p)) {
        GdkRGBA c[4] = {{0}, {0.8, 0, 0, 1}, {0.9, 0.6, 0, 1}, {0.2, 0.7, 0.3, 1}};
        gtk_widget_get_color(w, &c[0]);
        gtk_symbolic_paintable_snapshot_symbolic(GTK_SYMBOLIC_PAINTABLE(p), s, width, height, c, 4);
    } else {
        gdk_paintable_snapshot(p, s, width, height);
    }
    gtk_snapshot_restore(s);
}

/* ---- GtkImage ---- */

#define M(i) GTK_IMAGE_P(i)

static int size_of(GtkWidget *w) {
    if (M(w)->pixel_size >= 0)
        return M(w)->pixel_size;
    float size = kg_css(w)->icon_size;
    return size > 0 ? size : 16;
}
static void unwatch(gpointer from, gulong ids[2]) {
    for (int i = 0; i < 2; i++)
        if (ids[i] && from)
            g_signal_handler_disconnect(from, ids[i]);
    ids[0] = ids[1] = 0;
}
static void watch(gpointer from, GtkWidget *w, gulong ids[2]) {
    ids[0] = g_signal_connect_swapped(from, "invalidate-contents", G_CALLBACK(gtk_widget_queue_draw), w);
    ids[1] = g_signal_connect_swapped(from, "invalidate-size", G_CALLBACK(gtk_widget_queue_resize), w);
}
static GdkPaintable *shown(GtkImage *i) {
    GtkImageFields *f = M(i);
    int size = size_of(GTK_WIDGET(i)), style = icon_style(GTK_WIDGET(i));
    if (style != f->style) {
        f->style = style;
        if (f->icon_name || f->gicon)
            g_clear_object(&f->shown);
    }
    if (f->shown && f->storage_type != GTK_IMAGE_PAINTABLE && gdk_paintable_get_intrinsic_width(f->shown) != size &&
        f->storage_type != GTK_IMAGE_EMPTY)
        g_clear_object(&f->shown);
    if (f->shown)
        return f->shown;
    if (f->icon_name)
        f->shown = kg_icon(GTK_WIDGET(i), f->icon_name, size);
    else if (f->gicon)
        f->shown = kg_gicon(GTK_WIDGET(i), f->gicon, size);
    return f->shown;
}
static void image_measure(GtkWidget *w, GtkOrientation o, int for_size, int *min, int *nat, int *mb, int *nb) {
    *min = *nat = size_of(w);
}
static void image_snapshot(GtkWidget *w, GtkSnapshot *s) {
    GdkPaintable *p = shown(GTK_IMAGE(w));
    if (!p)
        return;
    double width = gtk_widget_get_width(w), height = gtk_widget_get_height(w), size = size_of(w), r;
    double pw = MIN(size, width), ph = MIN(size, height);
    if (M(w)->storage_type == GTK_IMAGE_PAINTABLE)
        pw = width, ph = height;
    r = gdk_paintable_get_intrinsic_aspect_ratio(p);
    if (r <= 0)
        r = 1;
    if (pw / ph > r)
        pw = ph * r;
    else
        ph = pw / r;
    kg_draw_paintable(w, p, s, floor((width - pw) / 2), floor((height - ph) / 2), pw, ph);
}
static void image_css(GtkWidget *w, GtkCssStyleChange *c) {
    gtk_widget_queue_draw(w);
}
void gtk_image__class_init(GtkWidgetClass *c) {
    c->measure = image_measure;
    c->snapshot = image_snapshot;
    c->css_changed = image_css;
    gtk_widget_class_set_css_name(c, "image");
}
void gtk_image__init(GtkImage *i) {
    M(i)->pixel_size = -1;
}
void gtk_image__finalize(GtkImage *i) {
    unwatch(M(i)->shown, M(i)->ids);
    g_clear_object(&M(i)->shown);
}
/* Only one of them counts. */
static void only(GtkImage *i, GtkImageType type) {
    static gboolean busy;
    if (busy)
        return;
    busy = TRUE;
    g_object_freeze_notify(G_OBJECT(i));
    unwatch(M(i)->shown, M(i)->ids);
    g_clear_object(&M(i)->shown);
    if (type != GTK_IMAGE_ICON_NAME)
        gtk_image__put_icon_name(i, NULL);
    if (type != GTK_IMAGE_GICON)
        gtk_image__put_gicon(i, NULL);
    if (type != GTK_IMAGE_PAINTABLE) {
        gtk_image__put_paintable(i, NULL);
        gtk_image__put_file(i, NULL);
        gtk_image__put_resource(i, NULL);
    }
    if (type == GTK_IMAGE_PAINTABLE && M(i)->paintable) {
        M(i)->shown = g_object_ref(M(i)->paintable);
        watch(M(i)->shown, GTK_WIDGET(i), M(i)->ids);
    }
    gtk_image__put_storage_type(i, type);
    busy = FALSE;
    g_object_thaw_notify(G_OBJECT(i));
    gtk_widget_queue_resize(GTK_WIDGET(i));
    gtk_widget_queue_draw(GTK_WIDGET(i));
}
static void paintable_from(GtkImage *i, GdkTexture *take) {
    gtk_image__put_paintable(i, (gpointer) take);
    g_clear_object(&take);
}
void gtk_image__changed(GtkImage *i, int prop) {
    GtkImageFields *f = M(i);
    switch (prop) {
    case P_GTK_IMAGE_ICON_NAME:
        if (f->icon_name)
            only(i, GTK_IMAGE_ICON_NAME);
        else if (f->storage_type == GTK_IMAGE_ICON_NAME)
            only(i, GTK_IMAGE_EMPTY);
        break;
    case P_GTK_IMAGE_GICON:
        if (f->gicon)
            only(i, GTK_IMAGE_GICON);
        else if (f->storage_type == GTK_IMAGE_GICON)
            only(i, GTK_IMAGE_EMPTY);
        break;
    case P_GTK_IMAGE_PAINTABLE:
        if (f->paintable)
            only(i, GTK_IMAGE_PAINTABLE);
        else if (f->storage_type == GTK_IMAGE_PAINTABLE)
            only(i, GTK_IMAGE_EMPTY);
        break;
    case P_GTK_IMAGE_FILE:
        if (f->file)
            paintable_from(i, gdk_texture_new_from_filename(f->file, NULL));
        break;
    case P_GTK_IMAGE_RESOURCE:
        if (f->resource)
            paintable_from(i, gdk_texture_new_from_resource(f->resource));
        break;
    case P_GTK_IMAGE_ICON_SIZE:
        gtk_widget_remove_css_class(GTK_WIDGET(i), "large-icons");
        gtk_widget_remove_css_class(GTK_WIDGET(i), "normal-icons");
        if (f->icon_size)
            gtk_widget_add_css_class(GTK_WIDGET(i), f->icon_size == GTK_ICON_SIZE_LARGE ? "large-icons" : "normal-icons");
        break;
    case P_GTK_IMAGE_PIXEL_SIZE:
        gtk_widget_queue_resize(GTK_WIDGET(i));
        gtk_widget_queue_draw(GTK_WIDGET(i));
        break;
    }
}
void gtk_image_clear(GtkImage *i) {
    only(i, GTK_IMAGE_EMPTY);
}
void gtk_image_set_from_icon_name(GtkImage *i, const char *name) {
    if (name)
        gtk_image__put_icon_name(i, KG_CONST(name));
    else
        gtk_image_clear(i);
}
void gtk_image_set_from_gicon(GtkImage *i, GIcon *icon) {
    if (icon)
        gtk_image__put_gicon(i, icon);
    else
        gtk_image_clear(i);
}
void gtk_image_set_from_paintable(GtkImage *i, GdkPaintable *p) {
    if (p)
        gtk_image__put_paintable(i, p);
    else
        gtk_image_clear(i);
}
void gtk_image_set_from_file(GtkImage *i, const char *path) {
    gtk_image_clear(i);
    gtk_image__put_file(i, KG_CONST(path));
}
void gtk_image_set_from_resource(GtkImage *i, const char *path) {
    gtk_image_clear(i);
    gtk_image__put_resource(i, KG_CONST(path));
}
void gtk_image_set_from_pixbuf(GtkImage *i, GdkPixbuf *p) {
    GdkTexture *t = p ? gdk_texture_new_for_pixbuf(p) : NULL;
    gtk_image_set_from_paintable(i, (GdkPaintable *) t);
    g_clear_object(&t);
}
#define NEW_IMAGE(name, type) \
    GtkWidget *gtk_image_new_from_##name(type v) { \
        GtkWidget *w = gtk_image_new(); \
        gtk_image_set_from_##name(GTK_IMAGE(w), v); \
        return w; \
    }
NEW_IMAGE(icon_name, const char *)
NEW_IMAGE(gicon, GIcon *)
NEW_IMAGE(paintable, GdkPaintable *)
NEW_IMAGE(file, const char *)
NEW_IMAGE(resource, const char *)
NEW_IMAGE(pixbuf, GdkPixbuf *)

/* ---- GtkPicture ---- */

#define Q(p) GTK_PICTURE_P(p)

static void picture_measure(GtkWidget *w, GtkOrientation o, int for_size, int *min, int *nat, int *mb, int *nb) {
    GdkPaintable *p = Q(w)->paintable;
    double width = 0, height = 0;
    if (!p)
        return;
    int size = MAX(for_size, 0);
    gdk_paintable_compute_concrete_size(p, o == GTK_ORIENTATION_VERTICAL ? size : 0,
                                        o == GTK_ORIENTATION_VERTICAL ? 0 : size, 16, 16, &width, &height);
    *nat = ceil(o == GTK_ORIENTATION_VERTICAL ? height : width);
    *min = Q(w)->can_shrink ? 0 : o == GTK_ORIENTATION_VERTICAL ? gdk_paintable_get_intrinsic_height(p) : gdk_paintable_get_intrinsic_width(p);
    *nat = MAX(*nat, *min);
}
static GtkSizeRequestMode picture_mode(GtkWidget *w) {
    return GTK_SIZE_REQUEST_HEIGHT_FOR_WIDTH;
}
static void picture_snapshot(GtkWidget *w, GtkSnapshot *s) {
    GdkPaintable *p = Q(w)->paintable;
    double width = gtk_widget_get_width(w), height = gtk_widget_get_height(w);
    if (!p || width <= 0 || height <= 0)
        return;
    double r = gdk_paintable_get_intrinsic_aspect_ratio(p), pw = width, ph = height;
    GtkContentFit fit = Q(w)->content_fit;
    if (r > 0 && fit != GTK_CONTENT_FIT_FILL) {
        gboolean wide = width / height > r;
        if (wide == (fit != GTK_CONTENT_FIT_COVER))
            pw = height * r;
        else
            ph = width / r;
        int iw = gdk_paintable_get_intrinsic_width(p);
        if (fit == GTK_CONTENT_FIT_SCALE_DOWN && iw > 0 && iw < pw)
            pw = iw, ph = iw / r;
    }
    gtk_snapshot_push_clip(s, &GRAPHENE_RECT_INIT(0, 0, width, height));
    kg_draw_paintable(w, p, s, floor((width - ceil(pw)) / 2), floor((height - ceil(ph)) / 2), ceil(pw), ceil(ph));
    gtk_snapshot_pop(s);
}
void gtk_picture__class_init(GtkPictureClass *c) {
    GtkWidgetClass *w = GTK_WIDGET_CLASS(c);
    w->measure = picture_measure;
    w->get_request_mode = picture_mode;
    w->snapshot = picture_snapshot;
    gtk_widget_class_set_css_name(w, "picture");
}
void gtk_picture__init(GtkPicture *p) {
    gtk_widget_set_overflow(GTK_WIDGET(p), GTK_OVERFLOW_HIDDEN);
}
void gtk_picture__finalize(GtkPicture *p) {
    unwatch(Q(p)->paintable, Q(p)->ids);
}
gboolean gtk_picture__put_paintable(GtkPicture *self, GdkPaintable *v);
void gtk_picture_set_paintable(GtkPicture *p, GdkPaintable *v) {
    unwatch(Q(p)->paintable, Q(p)->ids);
    if (gtk_picture__put_paintable(p, v) && Q(p)->file) {
        g_clear_object(&Q(p)->file);
        g_object_notify(G_OBJECT(p), "file");
    }
    if (v)
        watch(v, GTK_WIDGET(p), Q(p)->ids);
}
void gtk_picture_set_file(GtkPicture *p, GFile *file) {
    GdkTexture *t = file ? gdk_texture_new_from_file(file, NULL) : NULL;
    gtk_picture_set_paintable(p, (GdkPaintable *) t);
    gtk_picture__put_file(p, file);
    g_clear_object(&t);
}
void gtk_picture_set_filename(GtkPicture *p, const char *path) {
    GFile *f = path ? g_file_new_for_path(path) : NULL;
    gtk_picture_set_file(p, f);
    g_clear_object(&f);
}
void gtk_picture_set_resource(GtkPicture *p, const char *path) {
    char *uri = g_strconcat("resource://", path, NULL);
    GFile *f = path ? g_file_new_for_uri(uri) : NULL;
    gtk_picture_set_file(p, f);
    g_clear_object(&f);
    g_free(uri);
}
void gtk_picture_set_pixbuf(GtkPicture *p, GdkPixbuf *b) {
    GdkTexture *t = b ? gdk_texture_new_for_pixbuf(b) : NULL;
    gtk_picture_set_paintable(p, (GdkPaintable *) t);
    g_clear_object(&t);
}
void gtk_picture__changed(GtkPicture *p, int prop) {
    if (prop == P_GTK_PICTURE_KEEP_ASPECT_RATIO)
        gtk_picture_set_content_fit(p, Q(p)->keep_aspect_ratio ? GTK_CONTENT_FIT_CONTAIN : GTK_CONTENT_FIT_FILL);
    gtk_widget_queue_resize(GTK_WIDGET(p));
    gtk_widget_queue_draw(GTK_WIDGET(p));
}
#define NEW_PICTURE(name, type) \
    GtkWidget *gtk_picture_new_for_##name(type v) { \
        GtkWidget *w = gtk_picture_new(); \
        gtk_picture_set_##name(GTK_PICTURE(w), v); \
        return w; \
    }
NEW_PICTURE(paintable, GdkPaintable *)
NEW_PICTURE(file, GFile *)
NEW_PICTURE(filename, const char *)
NEW_PICTURE(resource, const char *)
NEW_PICTURE(pixbuf, GdkPixbuf *)
