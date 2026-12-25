/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* GtkBuilder: makes objects from XML. The text becomes a tree of tags first. */
#include "internal.h"
#include <dlfcn.h>
#include <libintl.h>
#include <string.h>

typedef struct Tag Tag;
struct Tag {
    char *name;
    char **keys, **values;
    GString *text;
    Tag *parent, *first, *last, *next;
    int line, column;
};

#define B(b) GTK_BUILDER_P(b)

static void tag_free(Tag *t) {
    while (t->first) {
        Tag *c = t->first;
        t->first = c->next;
        tag_free(c);
    }
    g_free(t->name);
    g_strfreev(t->keys);
    g_strfreev(t->values);
    g_string_free(t->text, TRUE);
    g_free(t);
}

static Tag *tag_new(Tag *parent, const char *name, const char **keys, const char **values) {
    Tag *t = g_new0(Tag, 1);
    t->name = g_strdup(name);
    t->keys = g_strdupv((char **) keys);
    t->values = g_strdupv((char **) values);
    t->text = g_string_new(NULL);
    t->parent = parent;
    if (parent) {
        if (parent->last)
            parent->last->next = t;
        else
            parent->first = t;
        parent->last = t;
    }
    return t;
}

static const char *attr(const Tag *t, const char *key) {
    for (int i = 0; t->keys && t->keys[i]; i++)
        if (!strcmp(t->keys[i], key))
            return t->values[i];
    return NULL;
}
static const char *attr2(const Tag *t, const char *a, const char *b) {
    const char *v = attr(t, a);
    return v ? v : attr(t, b);
}
static gboolean is(const Tag *t, const char *name) {
    return !strcmp(t->name, name);
}
static gboolean truth(const char *s, gboolean otherwise) {
    if (!s || !*s)
        return otherwise;
    return strchr("tTyY1", *s) != NULL;
}

typedef struct {
    Tag *root, *at;
} Parse;
static void xml_start(GMarkupParseContext *c, const char *name, const char **keys, const char **values, gpointer data,
                      GError **error) {
    Parse *p = data;
    if (!p->at && p->root)
        return;
    p->at = tag_new(p->at, name, keys, values);
    g_markup_parse_context_get_position(c, &p->at->line, &p->at->column);
    if (!p->root)
        p->root = p->at;
}
static void xml_end(GMarkupParseContext *c, const char *name, gpointer data, GError **error) {
    Parse *p = data;
    if (p->at)
        p->at = p->at->parent;
}
static void xml_text(GMarkupParseContext *c, const char *text, gsize len, gpointer data, GError **error) {
    Parse *p = data;
    if (p->at)
        g_string_append_len(p->at->text, text, len);
}

static Tag *parse_xml(const char *text, gssize len, GError **error) {
    static const GMarkupParser parser = {xml_start, xml_end, xml_text};
    Parse p = {0};
    GMarkupParseContext *c = g_markup_parse_context_new(&parser, G_MARKUP_TREAT_CDATA_AS_TEXT, &p, NULL);
    gboolean ok = g_markup_parse_context_parse(c, text, len, error) && g_markup_parse_context_end_parse(c, error);
    g_markup_parse_context_free(c);
    if (!ok && p.root)
        tag_free(p.root);
    return ok ? p.root : NULL;
}

/* ---- Tags for the objects themselves ---- */

struct _GtkBuildableParseContext {
    const Tag *at;
    GSList *parsers;  /* Level, the one in use first */
    gpointer popped;
    gboolean pushed;
};
typedef struct {
    const GtkBuildableParser *parser;
    gpointer data;
} Level;

void gtk_buildable_parse_context_push(GtkBuildableParseContext *c, const GtkBuildableParser *p, gpointer data) {
    Level *l = g_new(Level, 1);
    *l = (Level) {p, data};
    c->parsers = g_slist_prepend(c->parsers, l);
    c->pushed = TRUE;
}
gpointer gtk_buildable_parse_context_pop(GtkBuildableParseContext *c) {
    gpointer d = c->popped;
    c->popped = NULL;
    return d;
}
const char *gtk_buildable_parse_context_get_element(GtkBuildableParseContext *c) {
    return c->at ? c->at->name : NULL;
}
GPtrArray *gtk_buildable_parse_context_get_element_stack(GtkBuildableParseContext *c) {
    GPtrArray *a = g_ptr_array_new();
    for (const Tag *t = c->at; t; t = t->parent)
        g_ptr_array_insert(a, 0, t->name);
    return a;
}
void gtk_buildable_parse_context_get_position(GtkBuildableParseContext *c, int *line, int *column) {
    if (line)
        *line = c->at ? c->at->line : 0;
    if (column)
        *column = c->at ? c->at->column : 0;
}

static gboolean replay(GtkBuildableParseContext *c, const Tag *t, GError **error) {
    Level *l = c->parsers->data;
    GError *e = NULL;
    static const char *none[] = {NULL};
    c->at = t;
    c->pushed = FALSE;
    if (l->parser->start_element)
        l->parser->start_element(c, t->name, t->keys ? (const char **) t->keys : none,
                                 t->values ? (const char **) t->values : none, l->data, &e);
    gboolean pushed = c->pushed;
    Level *in = c->parsers->data;
    if (!e && t->text->len && in->parser->text)
        in->parser->text(c, t->text->str, t->text->len, in->data, &e);
    for (const Tag *k = t->first; k && !e; k = k->next)
        replay(c, k, &e);
    c->at = t;
    if (pushed) {
        c->parsers = g_slist_delete_link(c->parsers, c->parsers);
        c->popped = in->data;
        g_free(in);
    }
    if (!e && l->parser->end_element)
        l->parser->end_element(c, t->name, l->data, &e);
    if (e && l->parser->error)
        l->parser->error(c, e, l->data);
    if (!e)
        return TRUE;
    g_propagate_error(error, e);
    return FALSE;
}

/* ---- Names of types and functions ---- */

static GType type_by_function(const char *name) {
    GType (*f)(void) = dlsym(RTLD_DEFAULT, name);
    return f ? f() : G_TYPE_INVALID;
}

static GType type_by_name(const char *name) {
    GType t = g_type_from_name(name);
    if (t)
        return t;
    /* GtkCheckButton is made by gtk_check_button_get_type. */
    for (int first = 0; first < 2 && !t; first++) {
        GString *s = g_string_new(NULL);
        for (int i = 0; name[i]; i++) {
            gboolean up = g_ascii_isupper(name[i]);
            if (up && ((i > 0 && !g_ascii_isupper(name[i - 1])) ||
                       (i > 2 && g_ascii_isupper(name[i - 1]) && g_ascii_isupper(name[i - 2])) ||
                       (first && i == 1 && g_ascii_isupper(name[0]))))
                g_string_append_c(s, '_');
            g_string_append_c(s, g_ascii_tolower(name[i]));
        }
        g_string_append(s, "_get_type");
        t = type_by_function(s->str);
        g_string_free(s, TRUE);
    }
    return t;
}

static GType scope_type(GtkBuilderScope *s, GtkBuilder *b, const char *name) {
    return type_by_name(name);
}
static GType scope_type_function(GtkBuilderScope *s, GtkBuilder *b, const char *name) {
    return type_by_function(name);
}
static GClosure *scope_closure(GtkBuilderScope *s, GtkBuilder *b, const char *name, GtkBuilderClosureFlags flags,
                               GObject *o, GError **error) {
    GCallback f = GTK_IS_BUILDER_CSCOPE(s)
                      ? gtk_builder_cscope_lookup_callback_symbol(GTK_BUILDER_CSCOPE(s), name)
                      : NULL;
    if (!f)
        f = dlsym(RTLD_DEFAULT, name);
    if (!f) {
        g_set_error(error, GTK_BUILDER_ERROR, GTK_BUILDER_ERROR_INVALID_FUNCTION, "No function named `%s`.", name);
        return NULL;
    }
    gboolean swap = (flags & GTK_BUILDER_CLOSURE_SWAPPED) != 0;
    if (!o)
        o = B(b)->current_object;
    if (o)
        return swap ? g_cclosure_new_object_swap(f, o) : g_cclosure_new_object(f, o);
    return swap ? g_cclosure_new_swap(f, NULL, NULL) : g_cclosure_new(f, NULL, NULL);
}

void gtk_builder_scope__default_init(GtkBuilderScopeInterface *c) {
    c->get_type_from_name = scope_type;
    c->get_type_from_function = scope_type_function;
    c->create_closure = scope_closure;
}

#define SYMBOLS(s) GTK_BUILDER_CSCOPE_P(s)->symbols
void gtk_builder_cscope_add_callback_symbol(GtkBuilderCScope *s, const char *name, GCallback f) {
    if (!SYMBOLS(s))
        SYMBOLS(s) = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    g_hash_table_insert(SYMBOLS(s), g_strdup(name), f);
}
void gtk_builder_cscope_add_callback_symbols(GtkBuilderCScope *s, const char *name, GCallback f, ...) {
    va_list args;
    va_start(args, f);
    while (name) {
        gtk_builder_cscope_add_callback_symbol(s, name, f);
        name = va_arg(args, const char *);
        f = name ? va_arg(args, GCallback) : NULL;
    }
    va_end(args);
}
GCallback gtk_builder_cscope_lookup_callback_symbol(GtkBuilderCScope *s, const char *name) {
    return SYMBOLS(s) ? g_hash_table_lookup(SYMBOLS(s), name) : NULL;
}
void gtk_builder_cscope__finalize(GtkBuilderCScope *s) {
    g_clear_pointer(&SYMBOLS(s), g_hash_table_unref);
}

static GtkBuilderScope *scope_of(GtkBuilder *b) {
    if (!B(b)->scope)
        B(b)->scope = gtk_builder_cscope_new();
    return B(b)->scope;
}
GtkBuilderScope *gtk_builder_get_scope(GtkBuilder *b) {
    return scope_of(b);
}

GType gtk_builder_get_type_from_name(GtkBuilder *b, const char *name) {
    GtkBuilderScope *s = scope_of(b);
    GType t = GTK_BUILDER_SCOPE_VTABLE(s)->get_type_from_name(s, b, name);
    if (t && G_TYPE_IS_CLASSED(t))
        g_type_class_unref(g_type_class_ref(t));
    return t;
}

GClosure *gtk_builder_create_closure(GtkBuilder *b, const char *name, GtkBuilderClosureFlags flags, GObject *o,
                                     GError **error) {
    GtkBuilderScope *s = scope_of(b);
    return GTK_BUILDER_SCOPE_VTABLE(s)->create_closure(s, b, name, flags, o, error);
}

/* ---- Values from text ---- */

static gboolean bad(GError **error, const char *what, const char *string) {
    g_set_error(error, GTK_BUILDER_ERROR, GTK_BUILDER_ERROR_INVALID_VALUE, "Could not parse %s '%s'", what, string);
    return FALSE;
}

static gboolean enum_from(GType type, const char *s, int *out) {
    char *end;
    gint64 n = g_ascii_strtoll(s, &end, 0);
    if (*s && !*end) {
        *out = n;
        return TRUE;
    }
    GEnumClass *c = g_type_class_ref(type);
    GEnumValue *v = g_enum_get_value_by_name(c, s);
    if (!v)
        v = g_enum_get_value_by_nick(c, s);
    if (v)
        *out = v->value;
    g_type_class_unref(c);
    return v != NULL;
}

static gboolean flags_from(GType type, const char *s, guint *out) {
    char *end;
    guint64 n = g_ascii_strtoull(s, &end, 0);
    *out = 0;
    if (*s && !*end) {
        *out = n;
        return TRUE;
    }
    GFlagsClass *c = g_type_class_ref(type);
    char **parts = g_strsplit(s, "|", -1);
    gboolean ok = TRUE;
    for (char **p = parts; *p && ok; p++) {
        g_strstrip(*p);
        if (!**p)
            continue;
        GFlagsValue *v = g_flags_get_value_by_name(c, *p);
        if (!v)
            v = g_flags_get_value_by_nick(c, *p);
        if (v)
            *out |= v->value;
        else
            ok = FALSE;
    }
    g_strfreev(parts);
    g_type_class_unref(c);
    return ok;
}

/* A name in the file is relative to the file. */
static char *resource_near(GtkBuilder *b, const char *name) {
    if (*name == '/')
        return g_strdup(name);
    const char *at = B(b)->file;
    if (!at || !g_str_has_prefix(at, "resource://"))
        return NULL;
    char *dir = g_path_get_dirname(at + strlen("resource://"));
    char *full = g_build_path("/", dir, name, NULL);
    g_free(dir);
    return full;
}

static GFile *file_near(GtkBuilder *b, const char *name) {
    if (strstr(name, "://"))
        return g_file_new_for_uri(name);
    if (B(b)->file && g_str_has_prefix(B(b)->file, "resource://")) {
        char *r = resource_near(b, name), *uri = g_strconcat("resource://", r, NULL);
        GFile *f = g_file_new_for_uri(uri);
        g_free(uri);
        g_free(r);
        return f;
    }
    if (B(b)->file && !g_path_is_absolute(name)) {
        char *dir = g_path_get_dirname(B(b)->file);
        GFile *f = g_file_new_build_filename(dir, name, NULL);
        g_free(dir);
        return f;
    }
    return g_file_new_for_path(name);
}

gboolean gtk_builder_value_from_string_type(GtkBuilder *b, GType type, const char *s, GValue *v, GError **error) {
    char *end = NULL;
    g_value_init(v, type);
    switch (G_TYPE_FUNDAMENTAL(type)) {
        case G_TYPE_CHAR:
            g_value_set_schar(v, s[0]);
            return TRUE;
        case G_TYPE_UCHAR:
            g_value_set_uchar(v, s[0]);
            return TRUE;
        case G_TYPE_BOOLEAN:
            if (!*s || !strchr("tTfFyYnN01", *s))
                break;
            g_value_set_boolean(v, truth(s, FALSE));
            return TRUE;
        case G_TYPE_INT:
        case G_TYPE_LONG:
        case G_TYPE_INT64: {
            gint64 n = g_ascii_strtoll(s, &end, 0);
            if (end == s || *end)
                break;
            if (type == G_TYPE_INT)
                g_value_set_int(v, n);
            else if (type == G_TYPE_LONG)
                g_value_set_long(v, n);
            else
                g_value_set_int64(v, n);
            return TRUE;
        }
        case G_TYPE_UINT:
        case G_TYPE_ULONG:
        case G_TYPE_UINT64: {
            guint64 n = g_ascii_strtoull(s, &end, 0);
            if (end == s || *end)
                break;
            if (type == G_TYPE_UINT)
                g_value_set_uint(v, n);
            else if (type == G_TYPE_ULONG)
                g_value_set_ulong(v, n);
            else
                g_value_set_uint64(v, n);
            return TRUE;
        }
        case G_TYPE_FLOAT:
        case G_TYPE_DOUBLE: {
            double d = g_ascii_strtod(s, &end);
            if (end == s || *end)
                break;
            if (G_TYPE_FUNDAMENTAL(type) == G_TYPE_FLOAT)
                g_value_set_float(v, d);
            else
                g_value_set_double(v, d);
            return TRUE;
        }
        case G_TYPE_STRING:
            g_value_set_string(v, s);
            return TRUE;
        case G_TYPE_ENUM: {
            int n;
            if (!enum_from(type, s, &n))
                break;
            g_value_set_enum(v, n);
            return TRUE;
        }
        case G_TYPE_FLAGS: {
            guint n;
            if (!flags_from(type, s, &n))
                break;
            g_value_set_flags(v, n);
            return TRUE;
        }
        case G_TYPE_POINTER:
            if (type == G_TYPE_GTYPE) {
                GType t = gtk_builder_get_type_from_name(b, s);
                if (!t)
                    break;
                g_value_set_gtype(v, t);
                return TRUE;
            }
            break;
        case G_TYPE_VARIANT: {
            GVariant *g = g_variant_parse(NULL, s, NULL, NULL, error);
            if (!g)
                return FALSE;
            g_value_take_variant(v, g_variant_ref_sink(g));
            return TRUE;
        }
        case G_TYPE_BOXED:
            if (type == G_TYPE_STRV) {
                g_value_take_boxed(v, *s ? g_strsplit(s, "\n", 0) : g_new0(char *, 1));
                return TRUE;
            } else if (type == GDK_TYPE_RGBA) {
                GdkRGBA c;
                if (!gdk_rgba_parse(&c, s))
                    break;
                g_value_set_boxed(v, &c);
                return TRUE;
            } else if (type == PANGO_TYPE_ATTR_LIST) {
                PangoAttrList *l = pango_attr_list_from_string(s);
                if (!l)
                    break;
                g_value_take_boxed(v, l);
                return TRUE;
            } else if (type == PANGO_TYPE_FONT_DESCRIPTION) {
                g_value_take_boxed(v, pango_font_description_from_string(s));
                return TRUE;
            } else if (type == G_TYPE_DATE_TIME) {
                g_value_take_boxed(v, g_date_time_new_from_iso8601(s, NULL));
                return TRUE;
            } else if (type == G_TYPE_BYTES) {
                g_value_take_boxed(v, g_bytes_new(s, strlen(s)));
                return TRUE;
            } else if (type == GDK_TYPE_CONTENT_FORMATS) {
                g_value_take_boxed(v, gdk_content_formats_parse(s));
                return TRUE;
            } else if (type == GSK_TYPE_TRANSFORM) {
                GskTransform *t;
                if (!gsk_transform_parse(s, &t))
                    break;
                g_value_take_boxed(v, t);
                return TRUE;
            }
            break;
        case G_TYPE_INTERFACE:
        case G_TYPE_OBJECT:
            if (type == GDK_TYPE_PIXBUF || type == GDK_TYPE_PAINTABLE || type == GDK_TYPE_TEXTURE) {
                if (gtk_builder_get_object(b, s)) {
                    g_value_set_object(v, gtk_builder_get_object(b, s));
                    return TRUE;
                }
                GFile *f = file_near(b, s);
                GdkTexture *t = gdk_texture_new_from_file(f, error);
                g_object_unref(f);
                if (!t)
                    return FALSE;
                if (type == GDK_TYPE_PIXBUF) {
                    G_GNUC_BEGIN_IGNORE_DEPRECATIONS
                    g_value_take_object(v, gdk_pixbuf_get_from_texture(t));
                    G_GNUC_END_IGNORE_DEPRECATIONS
                    g_object_unref(t);
                } else {
                    g_value_take_object(v, t);
                }
                return TRUE;
            } else if (type == G_TYPE_FILE) {
                g_value_take_object(v, file_near(b, s));
                return TRUE;
            } else if (type == GDK_TYPE_CURSOR) {
                g_value_take_object(v, gdk_cursor_new_from_name(s, NULL));
                return TRUE;
            } else if (type == GTK_TYPE_SHORTCUT_TRIGGER) {
                GtkShortcutTrigger *t = gtk_shortcut_trigger_parse_string(s);
                if (!t)
                    break;
                g_value_take_object(v, t);
                return TRUE;
            } else if (type == GTK_TYPE_SHORTCUT_ACTION) {
                GtkShortcutAction *a = gtk_shortcut_action_parse_string(s);
                if (!a)
                    break;
                g_value_take_object(v, a);
                return TRUE;
            }
            GObject *o = gtk_builder_get_object(b, s);
            if (o && g_type_is_a(G_OBJECT_TYPE(o), type)) {
                g_value_set_object(v, o);
                return TRUE;
            }
            g_set_error(error, GTK_BUILDER_ERROR, GTK_BUILDER_ERROR_INVALID_VALUE,
                        o ? "Object named \"%s\" is not of type \"%s\"" : "No object named \"%s\" (%s)", s,
                        g_type_name(type));
            return FALSE;
        default:
            break;
    }
    return bad(error, g_type_name(type), s);
}

gboolean gtk_builder_value_from_string(GtkBuilder *b, GParamSpec *p, const char *s, GValue *v, GError **error) {
    if (G_IS_PARAM_SPEC_UNICHAR(p)) {
        g_value_init(v, G_TYPE_UINT);
        gunichar c = g_utf8_get_char_validated(s, -1);
        if (*s && (c == (gunichar) -1 || c == (gunichar) -2))
            return bad(error, "character", s);
        g_value_set_uint(v, *s ? c : 0);
        return TRUE;
    }
    if (G_IS_PARAM_SPEC_GTYPE(p)) {
        GType t = gtk_builder_get_type_from_name(b, s);
        if (!t)
            return bad(error, "type", s);
        g_value_init(v, G_TYPE_GTYPE);
        g_value_set_gtype(v, t);
        return TRUE;
    }
    if (G_IS_PARAM_SPEC_VARIANT(p)) {
        const GVariantType *t = G_PARAM_SPEC_VARIANT(p)->type;
        GVariant *g = g_variant_parse(g_variant_type_is_definite(t) ? t : NULL, s, NULL, NULL, error);
        if (!g)
            return FALSE;
        g_value_init(v, G_TYPE_VARIANT);
        g_value_take_variant(v, g_variant_ref_sink(g));
        return TRUE;
    }
    return gtk_builder_value_from_string_type(b, G_PARAM_SPEC_VALUE_TYPE(p), s, v, error);
}

/* ---- Objects ---- */

typedef struct {
    GObject *object;
    char *property, *id;                  /* an object that wasn't there yet */
    const Tag *bind, *expression, *signal; /* or one of these */
} Later;

typedef struct {
    GtkBuildable *object;
    GObject *child;
    char *tag;
    gpointer data;
} Final;

static GQuark id_quark(void) {
    return g_quark_from_static_string("gtk-builder-id");
}
const char *gtk_buildable_get_buildable_id(GtkBuildable *o) {
    GtkBuildableIface *c = GTK_BUILDABLE_VTABLE(o);
    return c->get_id ? c->get_id(o) : g_object_get_qdata(G_OBJECT(o), id_quark());
}
static void set_id(GObject *o, const char *id) {
    GtkBuildableIface *c = GTK_IS_BUILDABLE(o) ? GTK_BUILDABLE_VTABLE(o) : NULL;
    if (c && c->set_id)
        c->set_id(GTK_BUILDABLE(o), id);
    else
        g_object_set_qdata_full(o, id_quark(), g_strdup(id), g_free);
}

static gboolean fail(const GtkBuilder *b, const Tag *t, GError **error, int code, const char *format, ...)
    G_GNUC_PRINTF(5, 6);
static gboolean fail(const GtkBuilder *b, const Tag *t, GError **error, int code, const char *format, ...) {
    va_list args;
    va_start(args, format);
    char *text = g_strdup_vprintf(format, args);
    va_end(args);
    g_set_error(error, GTK_BUILDER_ERROR, code, "%s:%d:%d %s", B(b)->file ? B(b)->file : ".", t->line, t->column, text);
    g_free(text);
    return FALSE;
}

static void prefix(const GtkBuilder *b, const Tag *t, GError **error) {
    if (error && *error)
        g_prefix_error(error, "%s:%d:%d ", B(b)->file ? B(b)->file : ".", t->line, t->column);
}

/* What it says in the user's language. */
static char *said(GtkBuilder *b, const Tag *t) {
    if (!truth(attr(t, "translatable"), FALSE) || !t->text->len)
        return g_strdup(t->text->str);
    const char *context = attr(t, "context"), *domain = B(b)->translation_domain;
    return g_strdup(context ? g_dpgettext2(domain, context, t->text->str) : g_dgettext(domain, t->text->str));
}

static void name_object(GtkBuilder *b, const char *id, GObject *o) {
    if (!B(b)->objects)
        B(b)->objects = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, g_object_unref);
    g_hash_table_insert(B(b)->objects, g_strdup(id), g_object_ref(o));
}
void gtk_builder_expose_object(GtkBuilder *b, const char *id, GObject *o) {
    set_id(o, id);
    name_object(b, id, o);
}
GObject *gtk_builder_get_object(GtkBuilder *b, const char *id) {
    return B(b)->objects && id ? g_hash_table_lookup(B(b)->objects, id) : NULL;
}
GSList *gtk_builder_get_objects(GtkBuilder *b) {
    return g_slist_copy(B(b)->order);
}

static GObject *build_object(GtkBuilder *, const Tag *, GObject *parent, GError **);
static gboolean build_inside(GtkBuilder *, const Tag *, GObject *, const Tag *from, GError **);

static GtkExpression *build_expression(GtkBuilder *, const Tag *, GError **);

static gboolean is_expression(const Tag *t) {
    return is(t, "lookup") || is(t, "constant") || is(t, "closure");
}

static GtkExpression *build_lookup(GtkBuilder *b, const Tag *t, GError **error) {
    const char *name = attr(t, "name"), *type_name = attr(t, "type");
    if (!name) {
        fail(b, t, error, GTK_BUILDER_ERROR_MISSING_ATTRIBUTE, "<lookup> requires attribute 'name'");
        return NULL;
    }
    GtkExpression *inner = NULL;
    if (t->first) {
        if (!(inner = build_expression(b, t->first, error)))
            return NULL;
    } else {
        char *id = g_strstrip(g_strdup(t->text->str));
        GObject *o = *id ? gtk_builder_get_object(b, id) : NULL;
        if (*id && !o)
            fail(b, t, error, GTK_BUILDER_ERROR_INVALID_ID, "Can't find object '%s'", id);
        gboolean lost = *id && !o;
        g_free(id);
        if (lost)
            return NULL;
        if (o)
            inner = gtk_object_expression_new(o);
    }
    GType type = type_name ? gtk_builder_get_type_from_name(b, type_name)
                           : inner ? gtk_expression_get_value_type(inner) : 0;
    GtkExpression *e = type ? gtk_property_expression_new(type, inner, name) : NULL;
    if (!e) {
        if (inner)
            gtk_expression_unref(inner);
        fail(b, t, error, GTK_BUILDER_ERROR_INVALID_PROPERTY, "Can't look up '%s' in type '%s'", name,
             type_name ? type_name : "?");
    }
    return e;
}

static GtkExpression *build_expression(GtkBuilder *b, const Tag *t, GError **error) {
    if (is(t, "lookup"))
        return build_lookup(b, t, error);
    const char *type_name = attr(t, "type");
    GType type = type_name ? gtk_builder_get_type_from_name(b, type_name) : 0;
    if (type_name && !type) {
        fail(b, t, error, GTK_BUILDER_ERROR_INVALID_VALUE, "Invalid type '%s'", type_name);
        return NULL;
    }
    if (is(t, "constant")) {
        if (!type) {
            GObject *o = gtk_builder_get_object(b, t->text->str);
            if (!o)
                fail(b, t, error, GTK_BUILDER_ERROR_INVALID_ID, "Can't find object '%s'", t->text->str);
            return o ? gtk_object_expression_new(o) : NULL;
        }
        GValue v = G_VALUE_INIT;
        char *text = said(b, t);
        GtkExpression *e = NULL;
        if (gtk_builder_value_from_string_type(b, type, text, &v, error))
            e = gtk_constant_expression_new_for_value(&v);
        if (G_IS_VALUE(&v))
            g_value_unset(&v);
        g_free(text);
        return e;
    }
    const char *function = attr(t, "function");
    if (!is(t, "closure") || !function || !type) {
        fail(b, t, error, GTK_BUILDER_ERROR_INVALID_TAG, "<%s> isn't an expression, or it needs a function and a type",
             t->name);
        return NULL;
    }
    GPtrArray *params = g_ptr_array_new();
    GClosure *c = NULL;
    GtkExpression *e = NULL;
    const Tag *k = t->first;
    for (; k; k = k->next) {
        GtkExpression *p = build_expression(b, k, error);
        if (!p)
            break;
        g_ptr_array_add(params, p);
    }
    if (!k) {
        const char *id = attr(t, "object");
        GObject *o = id ? gtk_builder_get_object(b, id) : NULL;
        c = gtk_builder_create_closure(b, function, truth(attr(t, "swapped"), id != NULL) ? GTK_BUILDER_CLOSURE_SWAPPED : 0,
                                       o, error);
    }
    if (c)
        e = gtk_closure_expression_new(type, c, params->len, (GtkExpression **) params->pdata);
    else
        g_ptr_array_foreach(params, (GFunc) (gpointer) gtk_expression_unref, NULL);
    g_ptr_array_unref(params);
    return e;
}

static void later(GtkBuilder *b, Later l) {
    Later *copy = g_new(Later, 1);
    *copy = l;
    copy->object = g_object_ref(l.object);
    copy->property = g_strdup(l.property);
    B(b)->delayed = g_slist_prepend(B(b)->delayed, copy);
}

static GParamSpec *spec_of(GObjectClass *c, const char *name) {
    char *clean = g_strdelimit(g_strdup(name), "_", '-');
    GParamSpec *p = g_object_class_find_property(c, clean);
    g_free(clean);
    return p;
}

static gboolean named_by_id(GType t) {
    if (!g_type_is_a(t, G_TYPE_OBJECT) && !G_TYPE_IS_INTERFACE(t))
        return FALSE;
    return t != GDK_TYPE_PIXBUF && t != GDK_TYPE_PAINTABLE && t != GDK_TYPE_TEXTURE && t != G_TYPE_FILE &&
           t != GDK_TYPE_CURSOR && t != GTK_TYPE_SHORTCUT_TRIGGER && t != GTK_TYPE_SHORTCUT_ACTION;
}

/* 1: there is a value, 0: later or not at all, -1: an error */
static int property_value(GtkBuilder *b, const Tag *t, GObjectClass *c, GObject *o, GParamSpec **spec, GValue *v,
                          char **id, GError **error) {
    const char *name = attr(t, "name");
    GParamSpec *p = *spec = name ? spec_of(c, name) : NULL;
    if (!p) {
        fail(b, t, error, GTK_BUILDER_ERROR_INVALID_PROPERTY, "Invalid property: %s.%s", G_OBJECT_CLASS_NAME(c),
             name ? name : "");
        return -1;
    }
    GType type = G_PARAM_SPEC_VALUE_TYPE(p);
    if (attr2(t, "bind-source", "bind_source") || (attr2(t, "bind-property", "bind_property"))) {
        if (!t->text->len)
            return 0;
    }
    if (t->first && is_expression(t->first)) {
        GtkExpression *e = build_expression(b, t->first, error);
        if (!e)
            return -1;
        g_value_init(v, gtk_expression_get_type());
        gtk_value_take_expression(v, e);
        return 1;
    }
    if (t->first) {
        GObject *in = build_object(b, t->first, NULL, error);
        if (!in)
            return -1;
        g_value_init(v, type);
        if (!g_type_is_a(G_OBJECT_TYPE(in), type)) {
            fail(b, t, error, GTK_BUILDER_ERROR_INVALID_VALUE, "%s can't be the value of %s", G_OBJECT_TYPE_NAME(in),
                 name);
            return -1;
        }
        g_value_set_object(v, in);
        return 1;
    }
    char *text = said(b, t);
    if (named_by_id(type)) {
        g_strstrip(text);
        GObject *in = gtk_builder_get_object(b, text);
        if (!in) {
            *id = text;
            return 0;
        }
        g_value_init(v, type);
        g_value_set_object(v, in);
        g_free(text);
        return 1;
    }
    gboolean ok = gtk_builder_value_from_string(b, p, text, v, error);
    g_free(text);
    if (!ok) {
        prefix(b, t, error);
        return -1;
    }
    return 1;
}

static gboolean is_property(const Tag *t) {
    return is(t, "property");
}

static void put_property(GtkBuilder *b, GObject *o, GParamSpec *p, const GValue *v) {
    GtkBuildableIface *c = GTK_IS_BUILDABLE(o) ? GTK_BUILDABLE_VTABLE(o) : NULL;
    if (c && c->set_buildable_property)
        c->set_buildable_property(GTK_BUILDABLE(o), b, p->name, v);
    else
        g_object_set_property(o, p->name, v);
}

static gboolean apply_property(GtkBuilder *b, const Tag *t, GObject *o, GError **error) {
    GParamSpec *p;
    GValue v = G_VALUE_INIT;
    char *id = NULL;
    int got = property_value(b, t, G_OBJECT_GET_CLASS(o), o, &p, &v, &id, error);
    if (got > 0)
        put_property(b, o, p, &v);
    else if (!got && id)
        later(b, (Later) {.object = o, .property = KG_CONST(p->name), .id = id});
    if (G_IS_VALUE(&v))
        g_value_unset(&v);
    if (got >= 0 && attr2(t, "bind-source", "bind_source"))
        later(b, (Later) {.object = o, .property = KG_CONST(p->name), .bind = t});
    else if (got >= 0 && attr2(t, "bind-property", "bind_property"))
        later(b, (Later) {.object = o, .property = KG_CONST(p->name), .bind = t});
    return got >= 0;
}

static GObject *construct(GtkBuilder *b, const Tag *t, const Tag **rest, GError **error) {
    const char *class = attr(t, "class"), *function = attr2(t, "type-func", "type_func"), *maker = attr(t, "constructor");
    GtkBuilderScope *scope = scope_of(b);
    GType type = 0;
    if (function)
        type = GTK_BUILDER_SCOPE_VTABLE(scope)->get_type_from_function(scope, b, function);
    else if (class)
        type = gtk_builder_get_type_from_name(b, class);
    if (!type) {
        fail(b, t, error, GTK_BUILDER_ERROR_INVALID_VALUE, "Invalid object type '%s'", class ? class : function ? function : "");
        return NULL;
    }
    if (!g_type_is_a(type, G_TYPE_OBJECT) || G_TYPE_IS_ABSTRACT(type)) {
        fail(b, t, error, GTK_BUILDER_ERROR_OBJECT_TYPE_REFUSED, "Can't make a '%s'", g_type_name(type));
        return NULL;
    }
    GObjectClass *c = g_type_class_ref(type);
    guint n = 0, room = 0;
    for (const Tag *k = t->first; k; k = k->next)
        room++;
    const char **names = g_new0(const char *, room + 1);
    GValue *values = g_new0(GValue, room + 1);
    GObject *o = NULL;
    const Tag *end = t->first;
    GList *others = NULL;
    for (; end && is_property(end); end = end->next) {
        const char *name = attr(end, "name");
        GParamSpec *p = name ? spec_of(c, name) : NULL;
        if (!p || !(p->flags & (G_PARAM_CONSTRUCT | G_PARAM_CONSTRUCT_ONLY)) || maker) {
            others = g_list_append(others, (gpointer) end);
            continue;
        }
        char *id = NULL;
        int got = property_value(b, end, c, NULL, &p, &values[n], &id, error);
        if (got > 0) {
            names[n++] = p->name;
        } else if (got < 0) {
            goto out;
        } else if (id && p->flags & G_PARAM_CONSTRUCT_ONLY) {
            fail(b, end, error, GTK_BUILDER_ERROR_INVALID_ID, "Object '%s' has to come before the one that needs it", id);
            g_free(id);
            goto out;
        } else {
            g_free(id);
            others = g_list_append(others, (gpointer) end);
            continue;
        }
        if (attr2(end, "bind-source", "bind_source") || attr2(end, "bind-property", "bind_property"))
            others = g_list_append(others, (gpointer) end);
    }
    if (maker) {
        GObject *(*make)(void) = dlsym(RTLD_DEFAULT, maker);
        if (!make) {
            fail(b, t, error, GTK_BUILDER_ERROR_INVALID_VALUE, "No function named `%s`", maker);
            goto out;
        }
        o = make();
        if (G_IS_INITIALLY_UNOWNED(o))
            g_object_ref_sink(o);
    } else {
        o = g_object_new_with_properties(type, n, names, values);
        if (G_IS_INITIALLY_UNOWNED(o))
            g_object_ref_sink(o);
    }
    if (GTK_IS_BUILDER_LIST_ITEM_FACTORY(o) && !GTK_BUILDER_LIST_ITEM_FACTORY_P(o)->scope)
        gtk_builder_list_item_factory__put_scope(GTK_BUILDER_LIST_ITEM_FACTORY(o), scope);
    B(b)->order = g_slist_prepend(B(b)->order, o);
    const char *id = attr(t, "id");
    if (id) {
        if (gtk_builder_get_object(b, id)) {
            fail(b, t, error, GTK_BUILDER_ERROR_DUPLICATE_ID, "Duplicate object ID '%s'", id);
            o = NULL;
            goto out;
        }
        gtk_builder_expose_object(b, id, o);
    }
    for (GList *l = others; l; l = l->next)
        if (!apply_property(b, l->data, o, error)) {
            o = NULL;
            break;
        }
out:
    for (guint i = 0; i < room; i++)
        if (G_IS_VALUE(&values[i]))
            g_value_unset(&values[i]);
    g_free(values);
    g_free(names);
    g_list_free(others);
    g_type_class_unref(c);
    *rest = end;
    return o;
}

static GObject *build_object(GtkBuilder *b, const Tag *t, GObject *parent, GError **error) {
    if (!is(t, "object")) {
        fail(b, t, error, GTK_BUILDER_ERROR_UNHANDLED_TAG, "Unhandled tag: <%s>", t->name);
        return NULL;
    }
    const Tag *rest;
    GObject *o = construct(b, t, &rest, error);
    return o && build_inside(b, t, o, rest, error) ? o : NULL;
}

static gboolean custom_tag(GtkBuilder *b, const Tag *t, GObject *o, GObject *child, GError **error) {
    GtkBuildableIface *c = GTK_IS_BUILDABLE(o) ? GTK_BUILDABLE_VTABLE(o) : NULL;
    GtkBuildableParser parser = {0};
    gpointer data = NULL;
    if (!c || !c->custom_tag_start || !c->custom_tag_start(GTK_BUILDABLE(o), b, child, t->name, &parser, &data))
        return fail(b, t, error, GTK_BUILDER_ERROR_UNHANDLED_TAG, "Unhandled tag: <%s> in %s", t->name,
                    G_OBJECT_TYPE_NAME(o));
    GtkBuildableParseContext context = {0};
    gtk_buildable_parse_context_push(&context, &parser, data);
    gboolean ok = replay(&context, t, error);
    g_slist_free_full(context.parsers, g_free);
    if (!ok)
        return FALSE;
    if (c->custom_tag_end)
        c->custom_tag_end(GTK_BUILDABLE(o), b, child, t->name, data);
    Final *f = g_new(Final, 1);
    *f = (Final) {g_object_ref(GTK_BUILDABLE(o)), child ? g_object_ref(child) : NULL, g_strdup(t->name), data};
    B(b)->finals = g_slist_prepend(B(b)->finals, f);
    return TRUE;
}

static GObject *internal_child(GtkBuilder *b, const Tag *t, GObject *o, const char *name) {
    /* It can belong to something further out. */
    for (GObject *at = o; at; at = GTK_IS_WIDGET(at) ? (GObject *) gtk_widget_get_parent(GTK_WIDGET(at)) : NULL) {
        GtkBuildableIface *c = GTK_IS_BUILDABLE(at) ? GTK_BUILDABLE_VTABLE(at) : NULL;
        GObject *in = c && c->get_internal_child ? c->get_internal_child(GTK_BUILDABLE(at), b, name) : NULL;
        if (in)
            return in;
    }
    return NULL;
}

static gboolean build_child(GtkBuilder *b, const Tag *t, GObject *o, GError **error) {
    const char *type = attr(t, "type"), *internal = attr2(t, "internal-child", "internal_child");
    GObject *child = NULL;
    for (const Tag *k = t->first; k; k = k->next) {
        if (is(k, "placeholder"))
            continue;
        if (is(k, "object")) {
            if (internal) {
                child = internal_child(b, k, o, internal);
                if (!child)
                    return fail(b, k, error, GTK_BUILDER_ERROR_INVALID_VALUE, "Unknown internal child: %s", internal);
                if (attr(k, "id"))
                    gtk_builder_expose_object(b, attr(k, "id"), child);
                if (!build_inside(b, k, child, k->first, error))
                    return FALSE;
                continue;
            }
            child = build_object(b, k, o, error);
            if (!child)
                return FALSE;
            GtkBuildableIface *c = GTK_IS_BUILDABLE(o) ? GTK_BUILDABLE_VTABLE(o) : NULL;
            if (c && c->add_child)
                c->add_child(GTK_BUILDABLE(o), b, child, type);
            else if (G_IS_LIST_STORE(o))
                g_list_store_append(G_LIST_STORE(o), child);
            else
                return fail(b, t, error, GTK_BUILDER_ERROR_INVALID_TAG, "%s can't have children", G_OBJECT_TYPE_NAME(o));
        } else if (!custom_tag(b, k, o, child, error)) {
            return FALSE;
        }
    }
    return TRUE;
}

static gboolean build_inside(GtkBuilder *b, const Tag *t, GObject *o, const Tag *from, GError **error) {
    for (const Tag *k = from; k; k = k->next) {
        if (is_property(k)) {
            if (!apply_property(b, k, o, error))
                return FALSE;
        } else if (is(k, "child")) {
            if (!build_child(b, k, o, error))
                return FALSE;
        } else if (is(k, "signal")) {
            if (!attr(k, "name") || !attr(k, "handler"))
                return fail(b, k, error, GTK_BUILDER_ERROR_MISSING_ATTRIBUTE, "<signal> requires a name and a handler");
            later(b, (Later) {.object = o, .signal = k});
        } else if (is(k, "binding")) {
            if (!attr(k, "name") || !k->first)
                return fail(b, k, error, GTK_BUILDER_ERROR_MISSING_ATTRIBUTE, "<binding> requires a name and an expression");
            later(b, (Later) {.object = o, .property = KG_CONST(attr(k, "name")), .expression = k});
        } else if (!is(k, "placeholder") && !custom_tag(b, k, o, NULL, error)) {
            return FALSE;
        }
    }
    return TRUE;
}

/* ---- Menus ---- */

static void menu_attributes(GtkBuilder *b, const Tag *t, GMenuItem *item) {
    for (int i = 0; t->keys && t->keys[i]; i++)
        if (strcmp(t->keys[i], "id"))
            g_menu_item_set_attribute(item, t->keys[i], "s", t->values[i]);
    for (const Tag *k = t->first; k; k = k->next) {
        const char *name = attr(k, "name"), *type = attr(k, "type");
        if (!is(k, "attribute") || !name)
            continue;
        char *text = said(b, k);
        if (!type) {
            g_menu_item_set_attribute(item, name, "s", text);
        } else {
            GError *error = NULL;
            GVariant *v = g_variant_parse(G_VARIANT_TYPE(type), text, NULL, NULL, &error);
            if (v)
                g_menu_item_set_attribute_value(item, name, v);
            else
                g_warning("Menu attribute '%s': %s", name, error->message);
            g_clear_error(&error);
        }
        g_free(text);
    }
}

static GMenu *build_menu(GtkBuilder *b, const Tag *t) {
    GMenu *m = g_menu_new();
    for (const Tag *k = t->first; k; k = k->next) {
        if (!is(k, "item") && !is(k, "section") && !is(k, "submenu"))
            continue;
        GMenuItem *item = g_menu_item_new(NULL, NULL);
        menu_attributes(b, k, item);
        if (!is(k, "item")) {
            GMenu *in = build_menu(b, k);
            g_menu_item_set_link(item, k->name, G_MENU_MODEL(in));
            g_object_unref(in);
        }
        for (const Tag *l = k->first; l; l = l->next)
            if (is(l, "link") && attr(l, "name")) {
                GMenu *in = build_menu(b, l);
                g_menu_item_set_link(item, attr(l, "name"), G_MENU_MODEL(in));
                g_object_unref(in);
            }
        g_menu_append_item(m, item);
        g_object_unref(item);
    }
    if (attr(t, "id")) {
        name_object(b, attr(t, "id"), G_OBJECT(m));
        g_object_set_qdata_full(G_OBJECT(m), id_quark(), g_strdup(attr(t, "id")), g_free);
    }
    return m;
}

/* ---- Finishing ---- */

static gboolean connect_signal(GtkBuilder *b, Later *l, GError **error) {
    const Tag *t = l->signal;
    const char *id = attr(t, "object"), *swapped = attr(t, "swapped");
    GObject *o = id ? gtk_builder_get_object(b, id) : NULL;
    if (id && !o)
        return fail(b, t, error, GTK_BUILDER_ERROR_INVALID_ID, "Can't find object '%s'", id);
    guint signal;
    GQuark detail;
    if (!g_signal_parse_name(attr(t, "name"), G_OBJECT_TYPE(l->object), &signal, &detail, FALSE))
        return fail(b, t, error, GTK_BUILDER_ERROR_INVALID_SIGNAL, "Invalid signal '%s' for type '%s'", attr(t, "name"),
                    G_OBJECT_TYPE_NAME(l->object));
    GClosure *c = gtk_builder_create_closure(b, attr(t, "handler"),
                                             truth(swapped, id != NULL) ? GTK_BUILDER_CLOSURE_SWAPPED : 0, o, error);
    if (!c)
        return FALSE;
    g_signal_connect_closure_by_id(l->object, signal, detail, c, truth(attr(t, "after"), FALSE));
    return TRUE;
}

static gboolean do_later(GtkBuilder *b, Later *l, GError **error) {
    if (l->signal)
        return connect_signal(b, l, error);
    if (l->id) {
        GObject *o = gtk_builder_get_object(b, l->id);
        if (!o) {
            g_set_error(error, GTK_BUILDER_ERROR, GTK_BUILDER_ERROR_INVALID_ID, "%s: Object with ID %s not found",
                        B(b)->file ? B(b)->file : ".", l->id);
            return FALSE;
        }
        g_object_set(l->object, l->property, o, NULL);
        return TRUE;
    }
    if (l->bind) {
        const char *id = attr2(l->bind, "bind-source", "bind_source");
        const char *name = attr2(l->bind, "bind-property", "bind_property");
        const char *flags = attr2(l->bind, "bind-flags", "bind_flags");
        GObject *o = id ? gtk_builder_get_object(b, id) : B(b)->current_object;
        guint f = 0;
        if (!o)
            return fail(b, l->bind, error, GTK_BUILDER_ERROR_INVALID_ID, "Can't find object '%s'", id ? id : "");
        if (flags && !flags_from(G_TYPE_BINDING_FLAGS, flags, &f))
            return fail(b, l->bind, error, GTK_BUILDER_ERROR_INVALID_VALUE, "Invalid flags '%s'", flags);
        g_object_bind_property(o, name ? name : l->property, l->object, l->property, f | (flags ? 0 : G_BINDING_SYNC_CREATE));
        return TRUE;
    }
    GtkExpression *e = build_expression(b, l->expression->first, error);
    if (!e)
        return FALSE;
    gtk_expression_bind(e, l->object, l->property, B(b)->current_object);
    return TRUE;
}

static gboolean finish(GtkBuilder *b, GError **error) {
    gboolean ok = TRUE;
    /* Properties first, signals last: setting them up shouldn't call handlers. */
    GSList *delayed = g_slist_reverse(B(b)->delayed);
    B(b)->delayed = NULL;
    for (int signals = 0; signals < 2; signals++) {
        for (GSList *l = delayed; l && ok; l = l->next)
            if ((((Later *) l->data)->signal != NULL) == signals)
                ok = do_later(b, l->data, error);
        if (signals)
            break;
        GSList *finals = g_slist_reverse(B(b)->finals);
        B(b)->finals = NULL;
        for (GSList *l = finals; l; l = l->next) {
            Final *f = l->data;
            GtkBuildableIface *c = GTK_BUILDABLE_VTABLE(f->object);
            if (ok && c->custom_finished)
                c->custom_finished(f->object, b, f->child, f->tag, f->data);
        }
        for (GSList *l = finals; l; l = l->next) {
            Final *f = l->data;
            g_object_unref(f->object);
            g_clear_object(&f->child);
            g_free(f->tag);
            g_free(f);
        }
        g_slist_free(finals);
        for (GSList *l = B(b)->order; l && ok; l = l->next) {
            GtkBuildableIface *c = GTK_IS_BUILDABLE(l->data) ? GTK_BUILDABLE_VTABLE(l->data) : NULL;
            if (c && c->parser_finished)
                c->parser_finished(l->data, b);
        }
    }
    for (GSList *l = delayed; l; l = l->next) {
        Later *x = l->data;
        g_object_unref(x->object);
        g_free(x->property);
        g_free(x->id);
        g_free(x);
    }
    g_slist_free(delayed);
    return ok;
}

static gboolean wanted(GtkBuilder *b, const Tag *t) {
    const char *id = attr(t, "id");
    return !B(b)->only || (id && g_strv_contains(B(b)->only, id));
}

static gboolean build_top(GtkBuilder *b, const Tag *t, GObject *self, GError **error) {
    for (const Tag *k = t->first; k; k = k->next) {
        if (is(k, "requires")) {
            continue;
        } else if (is(k, "object")) {
            if (wanted(b, k)) {
                if (!build_object(b, k, NULL, error))
                    return FALSE;
            } else {
                /* One of those that are asked for may be inside. */
                if (!build_top(b, k, self, error))
                    return FALSE;
            }
        } else if (is(k, "child") && B(b)->only) {
            if (!build_top(b, k, self, error))
                return FALSE;
        } else if (is(k, "menu")) {
            if (wanted(b, k)) {
                GMenu *m = build_menu(b, k);
                B(b)->order = g_slist_prepend(B(b)->order, m);
            }
        } else if (is(k, "template")) {
            const char *name = attr(k, "class");
            if (!self)
                return fail(b, k, error, GTK_BUILDER_ERROR_UNHANDLED_TAG, "Not expecting to handle a template");
            GType type = name ? g_type_from_name(name) : 0;
            if (type != B(b)->template_type)
                return fail(b, k, error, GTK_BUILDER_ERROR_TEMPLATE_MISMATCH,
                            "Parsed template definition for type '%s', expected type '%s'", name ? name : "",
                            g_type_name(B(b)->template_type));
            name_object(b, name, self);
            if (!build_inside(b, k, self, k->first, error))
                return FALSE;
        } else if (!B(b)->only) {
            return fail(b, k, error, GTK_BUILDER_ERROR_UNHANDLED_TAG, "Unhandled tag: <%s>", k->name);
        }
    }
    return TRUE;
}

static gboolean build(GtkBuilder *b, const char *text, gssize len, const char *file, const char **only, GObject *self,
                      GError **error) {
    GError *e = NULL;
    Tag *root = parse_xml(text, len < 0 ? (gssize) strlen(text) : len, &e);
    char *domain = NULL;
    const char *old = B(b)->file;
    B(b)->file = file;
    B(b)->only = only && *only ? only : NULL;
    if (root && !is(root, "interface") && !is(root, "template"))
        fail(b, root, &e, GTK_BUILDER_ERROR_UNHANDLED_TAG, "Unhandled tag: <%s>", root->name);
    if (root && !e) {
        if (attr(root, "domain")) {
            domain = g_steal_pointer(&B(b)->translation_domain);
            B(b)->translation_domain = g_strdup(attr(root, "domain"));
        }
        if (is(root, "template")) {
            Tag top = {.first = root};
            build_top(b, &top, self, &e);
        } else {
            build_top(b, root, self, &e);
        }
        GError *e2 = NULL;
        if (!finish(b, e ? &e2 : &e))
            g_clear_error(&e2);
        if (domain) {
            g_free(B(b)->translation_domain);
            B(b)->translation_domain = domain;
        }
    }
    if (root)
        tag_free(root);
    B(b)->file = old;
    B(b)->only = NULL;
    if (!e)
        return TRUE;
    g_propagate_error(error, e);
    return FALSE;
}

gboolean gtk_builder_add_objects_from_string(GtkBuilder *b, const char *text, gssize len, const char **ids, GError **error) {
    return build(b, text, len, NULL, ids, NULL, error);
}
gboolean gtk_builder_add_from_string(GtkBuilder *b, const char *text, gssize len, GError **error) {
    return build(b, text, len, NULL, NULL, NULL, error);
}
gboolean gtk_builder_add_objects_from_file(GtkBuilder *b, const char *name, const char **ids, GError **error) {
    char *text;
    gsize len;
    if (!g_file_get_contents(name, &text, &len, error))
        return FALSE;
    gboolean ok = build(b, text, len, name, ids, NULL, error);
    g_free(text);
    return ok;
}
gboolean gtk_builder_add_from_file(GtkBuilder *b, const char *name, GError **error) {
    return gtk_builder_add_objects_from_file(b, name, NULL, error);
}
gboolean gtk_builder_add_objects_from_resource(GtkBuilder *b, const char *path, const char **ids, GError **error) {
    GBytes *bytes = g_resources_lookup_data(path, 0, error);
    if (!bytes)
        return FALSE;
    gsize len;
    const char *text = g_bytes_get_data(bytes, &len);
    char *uri = g_strconcat("resource://", path, NULL);
    gboolean ok = build(b, text ? text : "", len, uri, ids, NULL, error);
    g_free(uri);
    g_bytes_unref(bytes);
    return ok;
}
gboolean gtk_builder_add_from_resource(GtkBuilder *b, const char *path, GError **error) {
    return gtk_builder_add_objects_from_resource(b, path, NULL, error);
}

#define NEW_FROM(call) \
    GtkBuilder *b = gtk_builder_new(); \
    GError *error = NULL; \
    if (!call) \
        g_error("failed to add UI: %s", error->message); \
    return b;
GtkBuilder *gtk_builder_new_from_file(const char *name) {
    NEW_FROM(gtk_builder_add_from_file(b, name, &error))
}
GtkBuilder *gtk_builder_new_from_resource(const char *path) {
    NEW_FROM(gtk_builder_add_from_resource(b, path, &error))
}
GtkBuilder *gtk_builder_new_from_string(const char *text, gssize len) {
    NEW_FROM(gtk_builder_add_from_string(b, text, len, &error))
}

gboolean gtk_builder_extend_with_template(GtkBuilder *b, GObject *o, GType type, const char *text, gssize len,
                                          GError **error) {
    B(b)->template_type = type;
    return build(b, text, len, B(b)->file, NULL, o, error);
}

void gtk_builder__finalize(GtkBuilder *b) {
    g_slist_free_full(B(b)->order, g_object_unref);
    g_clear_pointer(&B(b)->objects, g_hash_table_unref);
}

/* ---- Templates of widget classes ---- */

void gtk_widget_class_set_template(GtkWidgetClass *c, GBytes *text) {
    kg_class(c)->template = g_bytes_ref(text);
}
void gtk_widget_class_set_template_from_resource(GtkWidgetClass *c, const char *path) {
    GError *error = NULL;
    GBytes *text = g_resources_lookup_data(path, 0, &error);
    if (!text) {
        g_critical("Unable to load resource for composite template for type '%s': %s", G_OBJECT_CLASS_NAME(c),
                   error->message);
        g_error_free(error);
        return;
    }
    kg_class(c)->template = text;
    kg_class(c)->template_file = g_strconcat("resource://", path, NULL);
}
void gtk_widget_class_set_template_scope(GtkWidgetClass *c, GtkBuilderScope *s) {
    kg_class(c)->scope = g_object_ref(s);
}
void gtk_widget_class_bind_template_callback_full(GtkWidgetClass *c, const char *name, GCallback f) {
    GtkWidgetClassPrivate *p = kg_class(c);
    if (!p->scope)
        p->scope = gtk_builder_cscope_new();
    if (GTK_IS_BUILDER_CSCOPE(p->scope))
        gtk_builder_cscope_add_callback_symbol(GTK_BUILDER_CSCOPE(p->scope), name, f);
}
void gtk_widget_class_bind_template_child_full(GtkWidgetClass *c, const char *name, gboolean internal, gssize offset) {
    GtkWidgetClassPrivate *p = kg_class(c);
    KgTemplateChild *t = g_new(KgTemplateChild, 1);
    *t = (KgTemplateChild) {g_strdup(name), offset, internal, p->type};
    p->children = g_list_prepend(p->children, t);
}

static GtkWidgetClassPrivate *template_of(GtkWidget *w, GType type) {
    gpointer c = g_type_class_peek(type);
    return c && g_type_is_a(G_OBJECT_TYPE(w), type) ? kg_class(c) : NULL;
}

void gtk_widget_init_template(GtkWidget *w) {
    GType type = G_OBJECT_TYPE(w);
    GtkWidgetClassPrivate *p = KG_CLASS_OF(w);
    if (!p->template) {
        g_critical("gtk_widget_init_template: %s has no template", g_type_name(type));
        return;
    }
    GtkBuilder *b = gtk_builder_new();
    if (p->scope)
        gtk_builder_set_scope(b, p->scope);
    gtk_builder_set_current_object(b, G_OBJECT(w));
    B(b)->file = p->template_file;
    gsize len;
    const char *text = g_bytes_get_data(p->template, &len);
    GError *error = NULL;
    if (!gtk_builder_extend_with_template(b, G_OBJECT(w), type, text, len, &error)) {
        g_critical("Error building template class '%s' for an instance of type '%s': %s", g_type_name(type),
                   G_OBJECT_TYPE_NAME(w), error->message);
        g_error_free(error);
        g_object_unref(b);
        return;
    }
    if (!W(w)->template_children)
        W(w)->template_children = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, g_object_unref);
    for (GList *l = p->children; l; l = l->next) {
        KgTemplateChild *t = l->data;
        GObject *o = gtk_builder_get_object(b, t->name);
        if (!o) {
            g_critical("Unable to retrieve child object '%s' from class template for type '%s' while building a '%s'",
                       t->name, g_type_name(type), G_OBJECT_TYPE_NAME(w));
            continue;
        }
        g_hash_table_insert(W(w)->template_children, g_strconcat(g_type_name(type), "/", t->name, NULL), g_object_ref(o));
        if (t->offset)
            *(GObject **) G_STRUCT_MEMBER_P(w, t->offset) = o;
    }
    g_object_unref(b);
}

GObject *gtk_widget_get_template_child(GtkWidget *w, GType type, const char *name) {
    char *key = g_strconcat(g_type_name(type), "/", name, NULL);
    GObject *o = W(w)->template_children ? g_hash_table_lookup(W(w)->template_children, key) : NULL;
    g_free(key);
    return o;
}

void gtk_widget_dispose_template(GtkWidget *w, GType type) {
    GtkWidgetClassPrivate *p = template_of(w, type);
    if (!p || !W(w)->template_children)
        return;
    for (GList *l = p->children; l; l = l->next) {
        KgTemplateChild *t = l->data;
        char *key = g_strconcat(g_type_name(type), "/", t->name, NULL);
        GObject *o = g_hash_table_lookup(W(w)->template_children, key);
        if (o) {
            g_object_ref(o);
            if (t->offset)
                *(GObject **) G_STRUCT_MEMBER_P(w, t->offset) = NULL;
            g_hash_table_remove(W(w)->template_children, key);
            if (GTK_IS_WIDGET(o) && gtk_widget_get_parent(GTK_WIDGET(o)) == w)
                gtk_widget_unparent(GTK_WIDGET(o));
            g_object_unref(o);
        }
        g_free(key);
    }
}
