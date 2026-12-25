/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Style sheets of apps. libknight does all of the work: it gets our own few rules and
 * then what apps say. Style sheets of toolkits, such as that of libadwaita, are left
 * out, since how things look is up to the desktop. */
#include "internal.h"
static int find_picture(const char *, KnPicture *, void *);
static char *with_places(char *, GFile *);
#include <string.h>

extern const char kg_look[];

typedef struct {
    GtkStyleProvider *provider;
    guint priority, order;
} Use;
static GArray *uses;
static guint next_order;

#define C(p) GTK_CSS_PROVIDER_P(p)

static gint by_priority(gconstpointer a, gconstpointer b) {
    const Use *x = a, *y = b;
    return x->priority != y->priority ? (x->priority < y->priority ? -1 : 1) : (int) x->order - (int) y->order;
}

static void complain(int line, const char *problem, void *css) {
    fprintf(stderr, "gtk: style sheet line %d: %s\n", line, problem);
}

GList *kg_windows(void);

static guint soon;
static void set_level(GPtrArray *given, guint level, const char *text, void (*say)(int, const char *, void *)) {
    if (level < given->len && !strcmp(given->pdata[level], text))
        return;
    if (level < given->len)
        g_free(given->pdata[level]);
    else
        g_ptr_array_add(given, NULL);
    given->pdata[level] = g_strdup(text);
    kn_set_css(level + 1, text, say, NULL);
}
static gboolean apply(gpointer data) {
    soon = 0;
    if (!kg_is_open())
        return G_SOURCE_REMOVE;
    static GPtrArray *given; /* what was said for each level */
    void (*say)(int, const char *, void *) = g_getenv("KG_DEBUG_CSS") ? complain : NULL;
    if (!given)
        given = g_ptr_array_new_with_free_func(g_free);
    kn_set_css(0, kg_look, say, NULL);
    kn_set_picture_source(find_picture, NULL);
    guint level = 0;
    for (guint i = 0; uses && i < uses->len; i++) {
        Use *u = &g_array_index(uses, Use, i);
        if (u->priority > GTK_STYLE_PROVIDER_PRIORITY_THEME && GTK_IS_CSS_PROVIDER(u->provider) && C(u->provider)->text)
            set_level(given, level++, C(u->provider)->text, say);
    }
    while (level < given->len)
        set_level(given, level++, "", say);
    for (GList *l = kg_windows(); l; l = l->next) {
        KgWindow *w = l->data;
        w->restyle = TRUE;
        kg_window_wants(w);
    }
    return G_SOURCE_REMOVE;
}
void kg_css_changed(void) {
    if (soon)
        g_source_remove(soon);
    soon = 0;
    apply(NULL);
}
/* What was said about styles counts for what is asked from now on. */
void kg_css_settle(void) {
    if (soon)
        kg_css_changed();
}
/* Apps load one after another, so wait until they are done. */
static void css_changed_soon(void) {
    if (kg_is_open() && !soon)
        soon = g_idle_add_full(G_PRIORITY_HIGH, apply, NULL, NULL);
}

static void provider_changed(GtkStyleProvider *p) {
    css_changed_soon();
}
static void use(GtkStyleProvider *p, guint priority) {
    if (!uses)
        uses = g_array_new(FALSE, FALSE, sizeof(Use));
    for (guint i = 0; i < uses->len; i++)
        if (g_array_index(uses, Use, i).provider == p) {
            g_array_index(uses, Use, i).priority = priority;
            g_array_sort(uses, by_priority);
            css_changed_soon();
            return;
        }
    Use u = {g_object_ref(p), priority, next_order++};
    g_array_append_val(uses, u);
    g_array_sort(uses, by_priority);
    g_signal_connect(p, "gtk-private-changed", G_CALLBACK(provider_changed), NULL);
    if (priority > GTK_STYLE_PROVIDER_PRIORITY_THEME)
        css_changed_soon();
}
static void stop_using(GtkStyleProvider *p) {
    for (guint i = 0; uses && i < uses->len; i++)
        if (g_array_index(uses, Use, i).provider == p) {
            g_signal_handlers_disconnect_by_func(p, provider_changed, NULL);
            g_array_remove_index(uses, i);
            g_object_unref(p);
            css_changed_soon();
            return;
        }
}
void gtk_style_context_add_provider_for_display(GdkDisplay *d, GtkStyleProvider *p, guint priority) {
    use(p, priority);
}
void gtk_style_context_remove_provider_for_display(GdkDisplay *d, GtkStyleProvider *p) {
    stop_using(p);
}
void gtk_style_context_add_provider(GtkStyleContext *c, GtkStyleProvider *p, guint priority) {
    use(p, priority);
}
void gtk_style_context_remove_provider(GtkStyleContext *c, GtkStyleProvider *p) {
    stop_using(p);
}

/* ---- GtkCssProvider ---- */

struct _GtkCssSection {
    int refs;
    GFile *file;
    GtkCssLocation start, end;
};
GtkCssSection *gtk_css_section_new(GFile *f, const GtkCssLocation *start, const GtkCssLocation *end) {
    GtkCssSection *s = g_new0(GtkCssSection, 1);
    *s = (GtkCssSection) {1, f ? g_object_ref(f) : NULL, *start, *end};
    return s;
}
GtkCssSection *gtk_css_section_ref(GtkCssSection *s) {
    s->refs++;
    return s;
}
void gtk_css_section_unref(GtkCssSection *s) {
    if (--s->refs)
        return;
    g_clear_object(&s->file);
    g_free(s);
}
GtkCssSection *gtk_css_section_get_parent(const GtkCssSection *s) {
    return NULL;
}
GFile *gtk_css_section_get_file(const GtkCssSection *s) {
    return s->file;
}
const GtkCssLocation *gtk_css_section_get_start_location(const GtkCssSection *s) {
    return &s->start;
}
const GtkCssLocation *gtk_css_section_get_end_location(const GtkCssSection *s) {
    return &s->end;
}
char *gtk_css_section_to_string(const GtkCssSection *s) {
    char *name = s->file ? g_file_get_parse_name(s->file) : g_strdup("<data>");
    char *out = g_strdup_printf("%s:%" G_GSIZE_FORMAT ":%" G_GSIZE_FORMAT, name, s->start.lines + 1, s->start.line_chars + 1);
    g_free(name);
    return out;
}
void gtk_css_section_print(const GtkCssSection *s, GString *to) {
    char *text = gtk_css_section_to_string(s);
    g_string_append(to, text);
    g_free(text);
}

void gtk_css_provider__finalize(GtkCssProvider *p) {
    g_free(C(p)->text);
}

/* Put what @import names in its place. */
static char *with_imports(char *text, GFile *base, int depth) {
    char *at;
    /* They may be talked about in comments. Those become spaces, so that lines keep their numbers. */
    for (at = text; (at = strstr(at, "/*"));) {
        char *end = strstr(at + 2, "*/");
        end = end ? end + 2 : at + strlen(at);
        for (; at < end; at++)
            if (*at != '\n')
                *at = ' ';
    }
    while (depth < 8 && (at = strstr(text, "@import"))) {
        char *end = strchr(at, ';');
        if (!end)
            break;
        char *q = strpbrk(at, "\"'"), *more = NULL;
        if (q && q < end) {
            char *close = strchr(q + 1, *q);
            if (close && close < end) {
                char *name = g_strndup(q + 1, close - q - 1);
                GFile *folder = base ? g_file_get_parent(base) : NULL;
                GFile *f = strstr(name, "://") || !folder ? g_file_new_for_uri(name) : g_file_resolve_relative_path(folder, name);
                g_file_load_contents(f, NULL, &more, NULL, NULL, NULL);
                if (more)
                    more = with_places(with_imports(more, f, depth + 1), f);
                g_object_unref(f);
                g_clear_object(&folder);
                g_free(name);
            }
        }
        *at = 0;
        char *joined = g_strconcat(text, more ? more : "", end + 1, NULL);
        g_free(more);
        g_free(text);
        text = joined;
    }
    return text;
}
/* Pictures are named from the folder of the style sheet, and always in quotes for the engine. */
static char *with_places(char *text, GFile *base) {
    GString *out = g_string_new(NULL);
    GFile *folder = base ? g_file_get_parent(base) : NULL;
    char *at = text, *next;
    while ((next = strstr(at, "url("))) {
        char *from = next + 4, *end = strchr(from, ')');
        if (!end)
            break;
        g_string_append_len(out, at, from - at);
        char *name = g_strstrip(g_strndup(from, end - from));
        gsize n = strlen(name);
        if (n > 1 && (*name == '"' || *name == '\'') && name[n - 1] == *name) {
            name[n - 1] = 0;
            memmove(name, name + 1, n - 1);
        }
        GFile *f = !folder || strstr(name, "://") || g_str_has_prefix(name, "data:") ? NULL
                                                                                      : g_file_resolve_relative_path(folder, name);
        char *uri = f ? g_file_get_uri(f) : g_strdup(name);
        g_string_append_printf(out, "\"%s\"", uri);
        g_clear_object(&f);
        g_free(uri);
        g_free(name);
        at = end;
    }
    g_string_append(out, at);
    g_clear_object(&folder);
    g_free(text);
    return g_string_free(out, FALSE);
}
static int find_picture(const char *url, KnPicture *to, void *data) {
    static guint32 *pixels;
    GFile *f = g_file_new_for_uri(url);
    GInputStream *in = G_INPUT_STREAM(g_file_read(f, NULL, NULL));
    GdkPixbuf *b = in ? gdk_pixbuf_new_from_stream(in, NULL, NULL) : NULL;
    g_clear_object(&in);
    g_object_unref(f);
    if (!b)
        return FALSE;
    int w = gdk_pixbuf_get_width(b), h = gdk_pixbuf_get_height(b), n = gdk_pixbuf_get_n_channels(b);
    const guchar *data_ = gdk_pixbuf_read_pixels(b);
    pixels = g_renew(guint32, pixels, (gsize) w * h);
    for (int y = 0; y < h; y++)
        for (int x = 0; x < w; x++) {
            const guchar *p = data_ + (gsize) y * gdk_pixbuf_get_rowstride(b) + x * n;
            guint a = n > 3 ? p[3] : 255;
            pixels[(gsize) y * w + x] = a << 24 | (p[0] * a + 127) / 255 << 16 | (p[1] * a + 127) / 255 << 8 | (p[2] * a + 127) / 255;
        }
    *to = (KnPicture) {sizeof(KnPicture), 0, 0, w, h, pixels};
    g_object_unref(b);
    return TRUE;
}
static void load(GtkCssProvider *p, char *take, GFile *from) {
    g_free(C(p)->text);
    C(p)->text = with_places(with_imports(take, from, 0), from);
    g_signal_emit_by_name(p, "gtk-private-changed");
}
void gtk_css_provider_load_from_data(GtkCssProvider *p, const char *data, gssize n) {
    load(p, n < 0 ? g_strdup(data) : g_strndup(data, n), NULL);
}
void gtk_css_provider_load_from_string(GtkCssProvider *p, const char *text) {
    load(p, g_strdup(text), NULL);
}
void gtk_css_provider_load_from_bytes(GtkCssProvider *p, GBytes *b) {
    gsize n;
    const char *data = g_bytes_get_data(b, &n);
    load(p, g_strndup(data ? data : "", n), NULL);
}
void gtk_css_provider_load_from_file(GtkCssProvider *p, GFile *f) {
    char *text = NULL;
    GError *error = NULL;
    if (!g_file_load_contents(f, NULL, &text, NULL, NULL, &error)) {
        GtkCssLocation zero = {0};
        GtkCssSection *s = gtk_css_section_new(f, &zero, &zero);
        g_signal_emit_by_name(p, "parsing-error", s, error);
        gtk_css_section_unref(s);
        g_error_free(error);
        text = g_strdup("");
    }
    load(p, text, f);
}
void gtk_css_provider_load_from_path(GtkCssProvider *p, const char *path) {
    GFile *f = g_file_new_for_path(path);
    gtk_css_provider_load_from_file(p, f);
    g_object_unref(f);
}
void gtk_css_provider_load_from_resource(GtkCssProvider *p, const char *path) {
    char *uri = g_strconcat("resource://", path, NULL);
    GFile *f = g_file_new_for_uri(uri);
    gtk_css_provider_load_from_file(p, f);
    g_object_unref(f);
    g_free(uri);
}
void gtk_css_provider_load_named(GtkCssProvider *p, const char *name, const char *variant) {
    load(p, g_strdup(""), NULL);
}
char *gtk_css_provider_to_string(GtkCssProvider *p) {
    return g_strdup(C(p)->text ? C(p)->text : "");
}
GQuark gtk_css_parser_warning_quark(void) {
    return g_quark_from_static_string("gtk-css-parser-warning-quark");
}

/* ---- GtkStyleContext ---- */

#define X(c) GTK_STYLE_CONTEXT_P(c)

GtkStyleContext *gtk_widget_get_style_context(GtkWidget *w) {
    static GQuark key;
    if (!key)
        key = g_quark_from_static_string("kg-style-context");
    GtkStyleContext *c = g_object_get_qdata(G_OBJECT(w), key);
    if (!c) {
        c = g_object_new(GTK_TYPE_STYLE_CONTEXT, NULL);
        X(c)->widget = w;
        g_object_set_qdata_full(G_OBJECT(w), key, c, g_object_unref);
    }
    return c;
}
void gtk_style_context_add_class(GtkStyleContext *c, const char *name) {
    gtk_widget_add_css_class(X(c)->widget, name);
}
void gtk_style_context_remove_class(GtkStyleContext *c, const char *name) {
    gtk_widget_remove_css_class(X(c)->widget, name);
}
gboolean gtk_style_context_has_class(GtkStyleContext *c, const char *name) {
    return gtk_widget_has_css_class(X(c)->widget, name);
}
void gtk_style_context_save(GtkStyleContext *c) {}
void gtk_style_context_restore(GtkStyleContext *c) {}
void gtk_style_context_set_state(GtkStyleContext *c, GtkStateFlags f) {}
GtkStateFlags gtk_style_context_get_state(GtkStyleContext *c) {
    return gtk_widget_get_state_flags(X(c)->widget);
}
void gtk_style_context_set_scale(GtkStyleContext *c, int scale) {}
int gtk_style_context_get_scale(GtkStyleContext *c) {
    return 1;
}
static GdkRGBA rgba(uint32_t v) {
    return (GdkRGBA) {(v >> 16 & 255) / 255.0f, (v >> 8 & 255) / 255.0f, (v & 255) / 255.0f, (v >> 24) / 255.0f};
}
void gtk_style_context_get_color(GtkStyleContext *c, GdkRGBA *color) {
    gtk_widget_get_color(X(c)->widget, color);
}
gboolean gtk_style_context_lookup_color(GtkStyleContext *c, const char *name, GdkRGBA *color) {
    uint32_t v;
    if (soon) {
        g_source_remove(soon);
        apply(NULL);
    }
    if (!kg_open() || !kn_color(name, &v))
        return FALSE;
    *color = rgba(v);
    return TRUE;
}
static void sides(const float v[4], GtkBorder *b) {
    *b = (GtkBorder) {.top = v[0], .right = v[1], .bottom = v[2], .left = v[3]};
}
void gtk_style_context_get_border(GtkStyleContext *c, GtkBorder *b) {
    sides(kg_css(X(c)->widget)->border, b);
}
void gtk_style_context_get_padding(GtkStyleContext *c, GtkBorder *b) {
    sides(kg_css(X(c)->widget)->padding, b);
}
void gtk_style_context_get_margin(GtkStyleContext *c, GtkBorder *b) {
    sides(kg_css(X(c)->widget)->margin, b);
}
char *gtk_style_context_to_string(GtkStyleContext *c, GtkStyleContextPrintFlags f) {
    return g_strdup(gtk_widget_get_css_name(X(c)->widget));
}

/* ---- GtkSettings ---- */

GtkSettings *gtk_settings_get_default(void) {
    static GtkSettings *s;
    if (!s && gdk_display_get_default()) {
        s = g_object_new(GTK_TYPE_SETTINGS, "gtk-decoration-layout", "icon:minimize,maximize,close",
                         "gtk-dialogs-use-header", TRUE, NULL);
        const char *none = g_getenv("GTK_ENABLE_ANIMATIONS"), *icons = g_getenv("KG_ICONS");
        if (none && !strcmp(none, "0"))
            g_object_set(s, "gtk-enable-animations", FALSE, NULL);
        if (icons)
            g_object_set(s, "gtk-icon-theme-name", icons, NULL);
    }
    return s;
}
GtkSettings *gtk_settings_get_for_display(GdkDisplay *d) {
    return gtk_settings_get_default();
}
void gtk_settings_reset_property(GtkSettings *s, const char *name) {
    GParamSpec *p = g_object_class_find_property(G_OBJECT_GET_CLASS(s), name);
    if (p)
        g_object_set_property(G_OBJECT(s), name, g_param_spec_get_default_value(p));
}
