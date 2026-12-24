/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Copying and pasting: formats, what turns values into bytes and back, and the
 * clipboard itself. */
#include "internal.h"
#include <gio/gunixinputstream.h>
#include <gio/gunixoutputstream.h>
#include <glib-unix.h>
#include <fcntl.h>
#include <gobject/gvaluecollector.h>
#include <string.h>

/* ---- GdkContentFormats ---- */

struct _GdkContentFormats {
    int refs;
    GPtrArray *names; /* interned, and NULL at the end */
    GArray *types;
};
struct _GdkContentFormatsBuilder {
    int refs;
    GPtrArray *names;
    GArray *types;
};

const char *gdk_intern_mime_type(const char *s) {
    if (!strchr(s, '/'))
        return NULL;
    char *low = g_ascii_strdown(s, -1);
    const char *in = g_intern_string(low);
    g_free(low);
    return in;
}
GdkContentFormatsBuilder *gdk_content_formats_builder_new(void) {
    GdkContentFormatsBuilder *b = g_new0(GdkContentFormatsBuilder, 1);
    *b = (GdkContentFormatsBuilder) {1, g_ptr_array_new(), g_array_new(TRUE, TRUE, sizeof(GType))};
    return b;
}
GdkContentFormatsBuilder *gdk_content_formats_builder_ref(GdkContentFormatsBuilder *b) {
    b->refs++;
    return b;
}
void gdk_content_formats_builder_unref(GdkContentFormatsBuilder *b) {
    if (--b->refs)
        return;
    g_ptr_array_unref(b->names);
    g_array_unref(b->types);
    g_free(b);
}
void gdk_content_formats_builder_add_mime_type(GdkContentFormatsBuilder *b, const char *name) {
    name = gdk_intern_mime_type(name);
    if (name && !g_ptr_array_find(b->names, name, NULL))
        g_ptr_array_add(b->names, (gpointer) name);
}
void gdk_content_formats_builder_add_gtype(GdkContentFormatsBuilder *b, GType t) {
    for (guint i = 0; i < b->types->len; i++)
        if (g_array_index(b->types, GType, i) == t)
            return;
    g_array_append_val(b->types, t);
}
void gdk_content_formats_builder_add_formats(GdkContentFormatsBuilder *b, const GdkContentFormats *f) {
    for (guint i = 0; f && i < f->types->len; i++)
        gdk_content_formats_builder_add_gtype(b, g_array_index(f->types, GType, i));
    for (guint i = 0; f && i + 1 < f->names->len; i++)
        gdk_content_formats_builder_add_mime_type(b, f->names->pdata[i]);
}
GdkContentFormats *gdk_content_formats_builder_to_formats(GdkContentFormatsBuilder *b) {
    GdkContentFormats *f = g_new0(GdkContentFormats, 1);
    *f = (GdkContentFormats) {1, b->names, b->types};
    g_ptr_array_add(f->names, NULL);
    b->names = g_ptr_array_new();
    b->types = g_array_new(TRUE, TRUE, sizeof(GType));
    return f;
}
GdkContentFormats *gdk_content_formats_builder_free_to_formats(GdkContentFormatsBuilder *b) {
    GdkContentFormats *f = gdk_content_formats_builder_to_formats(b);
    gdk_content_formats_builder_unref(b);
    return f;
}
GdkContentFormats *gdk_content_formats_new(const char **names, guint n) {
    GdkContentFormatsBuilder *b = gdk_content_formats_builder_new();
    for (guint i = 0; i < n; i++)
        gdk_content_formats_builder_add_mime_type(b, names[i]);
    return gdk_content_formats_builder_free_to_formats(b);
}
GdkContentFormats *gdk_content_formats_new_for_gtype(GType t) {
    GdkContentFormatsBuilder *b = gdk_content_formats_builder_new();
    gdk_content_formats_builder_add_gtype(b, t);
    return gdk_content_formats_builder_free_to_formats(b);
}
GdkContentFormats *gdk_content_formats_parse(const char *s) {
    char **parts = g_strsplit_set(s, " \t\n", -1);
    GdkContentFormatsBuilder *b = gdk_content_formats_builder_new();
    for (char **p = parts; *p; p++) {
        GType t = **p ? g_type_from_name(*p) : 0;
        if (t)
            gdk_content_formats_builder_add_gtype(b, t);
        else if (**p)
            gdk_content_formats_builder_add_mime_type(b, *p);
    }
    g_strfreev(parts);
    return gdk_content_formats_builder_free_to_formats(b);
}
GdkContentFormats *gdk_content_formats_ref(GdkContentFormats *f) {
    f->refs++;
    return f;
}
void gdk_content_formats_unref(GdkContentFormats *f) {
    if (--f->refs)
        return;
    g_ptr_array_unref(f->names);
    g_array_unref(f->types);
    g_free(f);
}
void gdk_content_formats_print(GdkContentFormats *f, GString *s) {
    const char *sep = "{ ";
    for (guint i = 0; i < f->types->len; i++, sep = ", ")
        g_string_append_printf(s, "%s%s", sep, g_type_name(g_array_index(f->types, GType, i)));
    for (guint i = 0; i + 1 < f->names->len; i++, sep = ", ")
        g_string_append_printf(s, "%s%s", sep, (char *) f->names->pdata[i]);
    g_string_append(s, *sep == '{' ? "{ }" : " }");
}
char *gdk_content_formats_to_string(GdkContentFormats *f) {
    GString *s = g_string_new(NULL);
    gdk_content_formats_print(f, s);
    return g_string_free(s, FALSE);
}
const GType *gdk_content_formats_get_gtypes(const GdkContentFormats *f, gsize *n) {
    if (n)
        *n = f->types->len;
    return f->types->len ? (const GType *) f->types->data : NULL;
}
const char *const *gdk_content_formats_get_mime_types(const GdkContentFormats *f, gsize *n) {
    if (n)
        *n = f->names->len - 1;
    return f->names->len > 1 ? (const char *const *) f->names->pdata : NULL;
}
GdkContentFormats *gdk_content_formats_union(GdkContentFormats *a, const GdkContentFormats *b) {
    GdkContentFormatsBuilder *x = gdk_content_formats_builder_new();
    gdk_content_formats_builder_add_formats(x, a);
    gdk_content_formats_builder_add_formats(x, b);
    gdk_content_formats_unref(a);
    return gdk_content_formats_builder_free_to_formats(x);
}
gboolean gdk_content_formats_contain_gtype(const GdkContentFormats *f, GType t) {
    for (guint i = 0; i < f->types->len; i++)
        if (g_type_is_a(g_array_index(f->types, GType, i), t))
            return TRUE;
    return FALSE;
}
gboolean gdk_content_formats_contain_mime_type(const GdkContentFormats *f, const char *name) {
    name = gdk_intern_mime_type(name);
    return name && g_ptr_array_find(f->names, name, NULL);
}
GType gdk_content_formats_match_gtype(const GdkContentFormats *a, const GdkContentFormats *b) {
    for (guint i = 0; i < a->types->len; i++)
        if (gdk_content_formats_contain_gtype(b, g_array_index(a->types, GType, i)))
            return g_array_index(a->types, GType, i);
    return G_TYPE_INVALID;
}
const char *gdk_content_formats_match_mime_type(const GdkContentFormats *a, const GdkContentFormats *b) {
    for (guint i = 0; i + 1 < a->names->len; i++)
        if (g_ptr_array_find(b->names, a->names->pdata[i], NULL))
            return a->names->pdata[i];
    return NULL;
}
gboolean gdk_content_formats_match(const GdkContentFormats *a, const GdkContentFormats *b) {
    return gdk_content_formats_match_gtype(a, b) != G_TYPE_INVALID || gdk_content_formats_match_mime_type(a, b);
}

/* ---- GdkFileList ---- */

static gpointer copy_files(gpointer l) {
    return g_slist_copy_deep(l, (GCopyFunc) (gpointer) g_object_ref, NULL);
}
static void free_files(gpointer l) {
    g_slist_free_full(l, g_object_unref);
}
GType gdk_file_list_get_type(void) {
    static GType t;
    if (!t)
        t = g_boxed_type_register_static("GdkFileList", copy_files, free_files);
    return t;
}
GSList *gdk_file_list_get_files(GdkFileList *l) {
    return g_slist_copy((GSList *) l);
}
GdkFileList *gdk_file_list_new_from_list(GSList *l) {
    return copy_files(l);
}
GdkFileList *gdk_file_list_new_from_array(GFile **files, gsize n) {
    GSList *l = NULL;
    while (n-- > 0)
        l = g_slist_prepend(l, g_object_ref(files[n]));
    return (GdkFileList *) l;
}

/* ---- Between values and bytes ---- */

typedef struct {
    const char *name;
    GType type;
    gpointer f, data;
} Turner;
static GArray *to_bytes, *from_bytes; /* the last ones win */

static void text_out(GdkContentSerializer *s) {
    const char *text = g_value_get_string(gdk_content_serializer_get_value(s));
    GError *error = NULL;
    if (g_output_stream_write_all(gdk_content_serializer_get_output_stream(s), text ? text : "", text ? strlen(text) : 0,
                                  NULL, NULL, &error))
        gdk_content_serializer_return_success(s);
    else
        gdk_content_serializer_return_error(s, error);
}
static void bytes_out(GdkContentSerializer *s, GBytes *take) {
    GError *error = NULL;
    gsize n;
    gconstpointer data = g_bytes_get_data(take, &n);
    if (g_output_stream_write_all(gdk_content_serializer_get_output_stream(s), data, n, NULL, NULL, &error))
        gdk_content_serializer_return_success(s);
    else
        gdk_content_serializer_return_error(s, error);
    g_bytes_unref(take);
}
static void texture_out(GdkContentSerializer *s) {
    bytes_out(s, gdk_texture_save_to_png_bytes(g_value_get_object(gdk_content_serializer_get_value(s))));
}
static void files_out(GdkContentSerializer *s) {
    const GValue *v = gdk_content_serializer_get_value(s);
    GString *text = g_string_new(NULL);
    GSList *one = G_VALUE_HOLDS(v, G_TYPE_FILE) ? g_slist_append(NULL, g_value_get_object(v)) : NULL;
    gboolean uris = !strcmp(gdk_content_serializer_get_mime_type(s), "text/uri-list");
    for (GSList *l = one ? one : g_value_get_boxed(v); l; l = l->next) {
        char *t = uris ? g_file_get_uri(l->data) : g_file_get_parse_name(l->data);
        g_string_append_printf(text, uris ? "%s\r\n" : l->next ? "%s " : "%s", t);
        g_free(t);
    }
    g_slist_free(one);
    bytes_out(s, g_string_free_to_bytes(text));
}
static void got_all(GObject *o, GAsyncResult *r, gpointer data) {
    GdkContentDeserializer *d = data;
    GError *error = NULL;
    if (g_output_stream_splice_finish(G_OUTPUT_STREAM(o), r, &error) < 0) {
        gdk_content_deserializer_return_error(d, error);
        return;
    }
    GBytes *b = g_memory_output_stream_steal_as_bytes(G_MEMORY_OUTPUT_STREAM(o));
    GValue *v = gdk_content_deserializer_get_value(d);
    gsize n;
    const char *bytes = g_bytes_get_data(b, &n);
    if (G_VALUE_HOLDS(v, G_TYPE_STRING)) {
        g_value_take_string(v, g_utf8_make_valid(bytes ? bytes : "", n));
    } else if (G_VALUE_HOLDS(v, GDK_TYPE_TEXTURE)) {
        GdkTexture *t = gdk_texture_new_from_bytes(b, &error);
        g_value_take_object(v, t);
    } else {
        char *text = g_strndup(bytes ? bytes : "", n), **uris = g_uri_list_extract_uris(text);
        GSList *files = NULL;
        for (guint i = g_strv_length(uris); i-- > 0;)
            files = g_slist_prepend(files, g_file_new_for_uri(uris[i]));
        if (G_VALUE_HOLDS(v, G_TYPE_FILE)) {
            g_value_set_object(v, files ? files->data : NULL);
            free_files(files);
        } else {
            g_value_take_boxed(v, files);
        }
        g_strfreev(uris);
        g_free(text);
    }
    g_bytes_unref(b);
    if (error)
        gdk_content_deserializer_return_error(d, error);
    else
        gdk_content_deserializer_return_success(d);
}
static void all_in(GdkContentDeserializer *d) {
    GOutputStream *o = g_memory_output_stream_new_resizable();
    g_output_stream_splice_async(o, gdk_content_deserializer_get_input_stream(d),
                                 G_OUTPUT_STREAM_SPLICE_CLOSE_SOURCE | G_OUTPUT_STREAM_SPLICE_CLOSE_TARGET,
                                 gdk_content_deserializer_get_priority(d), gdk_content_deserializer_get_cancellable(d),
                                 got_all, d);
    g_object_unref(o);
}

static void prepare(void) {
    if (to_bytes)
        return;
    to_bytes = g_array_new(FALSE, FALSE, sizeof(Turner));
    from_bytes = g_array_new(FALSE, FALSE, sizeof(Turner));
    static const char *const texts[] = {"text/plain", "text/plain;charset=utf-8"};
    gdk_content_register_serializer(GDK_TYPE_FILE_LIST, "text/plain;charset=utf-8", files_out, NULL, NULL);
    gdk_content_register_serializer(G_TYPE_FILE, "text/plain;charset=utf-8", files_out, NULL, NULL);
    gdk_content_register_serializer(GDK_TYPE_FILE_LIST, "text/uri-list", files_out, NULL, NULL);
    gdk_content_register_serializer(G_TYPE_FILE, "text/uri-list", files_out, NULL, NULL);
    gdk_content_register_serializer(GDK_TYPE_TEXTURE, "image/png", texture_out, NULL, NULL);
    gdk_content_register_deserializer("text/uri-list", GDK_TYPE_FILE_LIST, all_in, NULL, NULL);
    gdk_content_register_deserializer("text/uri-list", G_TYPE_FILE, all_in, NULL, NULL);
    static const char *const pictures[] = {"image/bmp", "image/gif", "image/jpeg", "image/tiff", "image/png"};
    for (guint i = 0; i < G_N_ELEMENTS(pictures); i++)
        gdk_content_register_deserializer(pictures[i], GDK_TYPE_TEXTURE, all_in, NULL, NULL);
    for (int i = 0; i < 2; i++) {
        gdk_content_register_serializer(G_TYPE_STRING, texts[i], text_out, NULL, NULL);
        gdk_content_register_deserializer(texts[i], G_TYPE_STRING, all_in, NULL, NULL);
    }
}
void gdk_content_register_serializer(GType type, const char *name, GdkContentSerializeFunc f, gpointer data,
                                     GDestroyNotify notify) {
    prepare();
    Turner t = {gdk_intern_mime_type(name), type, f, data};
    g_array_append_val(to_bytes, t);
}
void gdk_content_register_deserializer(const char *name, GType type, GdkContentDeserializeFunc f, gpointer data,
                                       GDestroyNotify notify) {
    prepare();
    Turner t = {gdk_intern_mime_type(name), type, f, data};
    g_array_append_val(from_bytes, t);
}
static Turner *turner(GArray *in, const char *name, GType type) {
    name = gdk_intern_mime_type(name);
    for (guint i = in->len; i-- > 0;) {
        Turner *t = &g_array_index(in, Turner, i);
        if (t->name == name && g_type_is_a(type, t->type))
            return t;
    }
    return NULL;
}
/* Everything that can also be had through one of these. */
static GdkContentFormats *more(GdkContentFormats *f, GArray *how, gboolean names) {
    GdkContentFormatsBuilder *b = gdk_content_formats_builder_new();
    gdk_content_formats_builder_add_formats(b, f);
    for (guint i = how->len; i-- > 0;) {
        Turner *t = &g_array_index(how, Turner, i);
        if (names && gdk_content_formats_contain_gtype(f, t->type))
            gdk_content_formats_builder_add_mime_type(b, t->name);
        else if (!names && gdk_content_formats_contain_mime_type(f, t->name))
            gdk_content_formats_builder_add_gtype(b, t->type);
    }
    gdk_content_formats_unref(f);
    return gdk_content_formats_builder_free_to_formats(b);
}
GdkContentFormats *gdk_content_formats_union_serialize_gtypes(GdkContentFormats *f) {
    prepare();
    return more(f, to_bytes, FALSE);
}
GdkContentFormats *gdk_content_formats_union_serialize_mime_types(GdkContentFormats *f) {
    prepare();
    return more(f, to_bytes, TRUE);
}
GdkContentFormats *gdk_content_formats_union_deserialize_gtypes(GdkContentFormats *f) {
    prepare();
    return more(f, from_bytes, FALSE);
}
GdkContentFormats *gdk_content_formats_union_deserialize_mime_types(GdkContentFormats *f) {
    prepare();
    return more(f, from_bytes, TRUE);
}

#define BOTH(Name, name, NAME, Stream, stream_name) \
    const char *name##_get_mime_type(Name *s) { return NAME##_P(s)->type; } \
    GType name##_get_gtype(Name *s) { return NAME##_P(s)->gtype; } \
    Stream *name##_get_##stream_name(Name *s) { return NAME##_P(s)->stream; } \
    int name##_get_priority(Name *s) { return NAME##_P(s)->priority; } \
    GCancellable *name##_get_cancellable(Name *s) { return NAME##_P(s)->cancel; } \
    gpointer name##_get_user_data(Name *s) { return NAME##_P(s)->data; } \
    gpointer name##_get_task_data(Name *s) { return NAME##_P(s)->task_data; } \
    void name##_set_task_data(Name *s, gpointer data, GDestroyNotify free) { \
        if (NAME##_P(s)->free) \
            NAME##_P(s)->free(NAME##_P(s)->task_data); \
        NAME##_P(s)->task_data = data; \
        NAME##_P(s)->free = free; \
    } \
    void name##_return_error(Name *s, GError *error) { \
        GTask *t = NAME##_P(s)->task; \
        g_task_return_error(t, error); \
        g_object_unref(t); \
    } \
    void name##_return_success(Name *s) { \
        GTask *t = NAME##_P(s)->task; \
        g_task_return_boolean(t, TRUE); \
        g_object_unref(t); \
    } \
    void name##__finalize(Name *s) { \
        name##_set_task_data(s, NULL, NULL); \
        g_clear_object(&NAME##_P(s)->stream); \
        g_clear_object(&NAME##_P(s)->cancel); \
        if (G_VALUE_TYPE(&NAME##_P(s)->value)) \
            g_value_unset(&NAME##_P(s)->value); \
    }
BOTH(GdkContentSerializer, gdk_content_serializer, GDK_CONTENT_SERIALIZER, GOutputStream, output_stream)
BOTH(GdkContentDeserializer, gdk_content_deserializer, GDK_CONTENT_DESERIALIZER, GInputStream, input_stream)
const GValue *gdk_content_serializer_get_value(GdkContentSerializer *s) {
    return &GDK_CONTENT_SERIALIZER_P(s)->value;
}
GValue *gdk_content_deserializer_get_value(GdkContentDeserializer *s) {
    return &GDK_CONTENT_DESERIALIZER_P(s)->value;
}

void gdk_content_serialize_async(GOutputStream *o, const char *name, const GValue *v, int priority, GCancellable *cancel,
                                 GAsyncReadyCallback f, gpointer data) {
    prepare();
    GTask *task = g_task_new(o, cancel, f, data);
    Turner *t = turner(to_bytes, name, G_VALUE_TYPE(v));
    if (!t) {
        g_task_return_new_error(task, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED, "Can't make %s of this", name);
        g_object_unref(task);
        return;
    }
    GdkContentSerializer *s = g_object_new(GDK_TYPE_CONTENT_SERIALIZER, NULL);
    GdkContentSerializerFields *p = GDK_CONTENT_SERIALIZER_P(s);
    p->type = gdk_intern_mime_type(name);
    p->gtype = G_VALUE_TYPE(v);
    g_value_init(&p->value, G_VALUE_TYPE(v));
    g_value_copy(v, &p->value);
    p->stream = g_object_ref(o);
    p->priority = priority;
    p->cancel = cancel ? g_object_ref(cancel) : NULL;
    p->data = t->data;
    p->task = task;
    g_task_set_task_data(task, s, g_object_unref);
    ((GdkContentSerializeFunc) t->f)(s);
}
gboolean gdk_content_serialize_finish(GAsyncResult *r, GError **error) {
    return g_task_propagate_boolean(G_TASK(r), error);
}
void gdk_content_deserialize_async(GInputStream *in, const char *name, GType type, int priority, GCancellable *cancel,
                                   GAsyncReadyCallback f, gpointer data) {
    prepare();
    GTask *task = g_task_new(in, cancel, f, data);
    Turner *t = turner(from_bytes, name, type);
    if (!t) {
        g_task_return_new_error(task, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED, "Can't make %s of %s", g_type_name(type), name);
        g_object_unref(task);
        return;
    }
    GdkContentDeserializer *s = g_object_new(GDK_TYPE_CONTENT_DESERIALIZER, NULL);
    GdkContentDeserializerFields *p = GDK_CONTENT_DESERIALIZER_P(s);
    p->type = gdk_intern_mime_type(name);
    p->gtype = type;
    g_value_init(&p->value, type);
    p->stream = g_object_ref(in);
    p->priority = priority;
    p->cancel = cancel ? g_object_ref(cancel) : NULL;
    p->data = t->data;
    p->task = task;
    g_task_set_task_data(task, s, g_object_unref);
    ((GdkContentDeserializeFunc) t->f)(s);
}
gboolean gdk_content_deserialize_finish(GAsyncResult *r, GValue *v, GError **error) {
    if (!g_task_propagate_boolean(G_TASK(r), error))
        return FALSE;
    g_value_copy(&GDK_CONTENT_DESERIALIZER_P(g_task_get_task_data(G_TASK(r)))->value, v);
    return TRUE;
}

/* ---- GdkContentProvider ---- */

#define P(p) GDK_CONTENT_PROVIDER_P(p)

static GdkContentFormats *real_formats(GdkContentProvider *p) {
    GdkContentFormatsBuilder *b = gdk_content_formats_builder_new();
    if (G_VALUE_TYPE(&P(p)->value))
        gdk_content_formats_builder_add_gtype(b, G_VALUE_TYPE(&P(p)->value));
    if (P(p)->type)
        gdk_content_formats_builder_add_mime_type(b, P(p)->type);
    for (guint i = 0; P(p)->all && i < P(p)->all->len; i++) {
        GdkContentFormats *f = gdk_content_provider_ref_formats(P(p)->all->pdata[i]);
        gdk_content_formats_builder_add_formats(b, f);
        gdk_content_formats_unref(f);
    }
    return gdk_content_formats_builder_free_to_formats(b);
}
static GdkContentFormats *real_storable(GdkContentProvider *p) {
    return gdk_content_provider_ref_formats(p);
}
static gboolean real_value(GdkContentProvider *p, GValue *v, GError **error) {
    if (G_VALUE_TYPE(&P(p)->value) && g_type_is_a(G_VALUE_TYPE(&P(p)->value), G_VALUE_TYPE(v))) {
        g_value_copy(&P(p)->value, v);
        return TRUE;
    }
    for (guint i = 0; P(p)->all && i < P(p)->all->len; i++)
        if (gdk_content_provider_get_value(P(p)->all->pdata[i], v, NULL))
            return TRUE;
    g_set_error(error, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED, "There is no %s", G_VALUE_TYPE_NAME(v));
    return FALSE;
}
static void wrote(GObject *o, GAsyncResult *r, gpointer task) {
    GError *error = NULL;
    if (GDK_IS_CONTENT_PROVIDER(o) ? gdk_content_provider_write_mime_type_finish(GDK_CONTENT_PROVIDER(o), r, &error)
                                   : gdk_content_serialize_finish(r, &error))
        g_task_return_boolean(task, TRUE);
    else
        g_task_return_error(task, error);
    g_object_unref(task);
}
static void real_write(GdkContentProvider *p, const char *name, GOutputStream *o, int priority, GCancellable *cancel,
                       GAsyncReadyCallback f, gpointer data) {
    GTask *task = g_task_new(p, cancel, f, data);
    if (P(p)->bytes) {
        GError *error = NULL;
        gsize n;
        gconstpointer bytes = g_bytes_get_data(P(p)->bytes, &n);
        if (g_output_stream_write_all(o, bytes, n, NULL, cancel, &error))
            g_task_return_boolean(task, TRUE);
        else
            g_task_return_error(task, error);
        g_object_unref(task);
        return;
    }
    for (guint i = 0; P(p)->all && i < P(p)->all->len; i++) {
        GdkContentProvider *one = P(p)->all->pdata[i];
        GdkContentFormats *has = gdk_content_formats_union_serialize_mime_types(gdk_content_provider_ref_formats(one));
        gboolean yes = gdk_content_formats_contain_mime_type(has, name);
        gdk_content_formats_unref(has);
        if (yes) {
            gdk_content_provider_write_mime_type_async(one, name, o, priority, cancel, wrote, task);
            return;
        }
    }
    if (G_VALUE_TYPE(&P(p)->value)) {
        gdk_content_serialize_async(o, name, &P(p)->value, priority, cancel, wrote, task);
        return;
    }
    g_task_return_new_error(task, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED, "There is no %s", name);
    g_object_unref(task);
}
static gboolean real_write_finish(GdkContentProvider *p, GAsyncResult *r, GError **error) {
    return g_task_propagate_boolean(G_TASK(r), error);
}
static void with_clipboard(GdkContentProvider *p, GdkClipboard *c) {}
void gdk_content_provider__class_init(GdkContentProviderClass *c) {
    c->attach_clipboard = with_clipboard;
    c->detach_clipboard = with_clipboard;
    c->ref_formats = real_formats;
    c->ref_storable_formats = real_storable;
    c->get_value = real_value;
    c->write_mime_type_async = real_write;
    c->write_mime_type_finish = real_write_finish;
}
void gdk_content_provider__finalize(GdkContentProvider *p) {
    if (G_VALUE_TYPE(&P(p)->value))
        g_value_unset(&P(p)->value);
    g_clear_pointer(&P(p)->bytes, g_bytes_unref);
    g_clear_pointer(&P(p)->all, g_ptr_array_unref);
    g_free(P(p)->type);
}
GdkContentProvider *gdk_content_provider_new_for_value(const GValue *v) {
    GdkContentProvider *p = g_object_new(GDK_TYPE_CONTENT_PROVIDER, NULL);
    g_value_init(&P(p)->value, G_VALUE_TYPE(v));
    g_value_copy(v, &P(p)->value);
    return p;
}
static void collect(GValue *v, GType type, va_list args) {
    char *error = NULL;
    memset(v, 0, sizeof *v);
    G_VALUE_COLLECT_INIT(v, type, args, 0, &error);
    if (error) {
        g_warning("%s", error);
        g_free(error);
    }
}
GdkContentProvider *gdk_content_provider_new_typed(GType type, ...) {
    va_list args;
    GValue v;
    va_start(args, type);
    collect(&v, type, args);
    va_end(args);
    GdkContentProvider *p = gdk_content_provider_new_for_value(&v);
    g_value_unset(&v);
    return p;
}
GdkContentProvider *gdk_content_provider_new_for_bytes(const char *name, GBytes *b) {
    GdkContentProvider *p = g_object_new(GDK_TYPE_CONTENT_PROVIDER, NULL);
    P(p)->type = g_strdup(name);
    P(p)->bytes = g_bytes_ref(b);
    return p;
}
GdkContentProvider *gdk_content_provider_new_union(GdkContentProvider **all, gsize n) {
    GdkContentProvider *p = g_object_new(GDK_TYPE_CONTENT_PROVIDER, NULL);
    P(p)->all = g_ptr_array_new_with_free_func(g_object_unref);
    for (gsize i = 0; i < n; i++)
        g_ptr_array_add(P(p)->all, all[i]); /* they are given to us */
    return p;
}

/* ---- GdkClipboard ---- */

#define C(c) GDK_CLIPBOARD_P(c)

static GdkClipboard *shared(void) {
    return gdk_display_get_clipboard(gdk_display_get_default());
}
static void set_formats(GdkClipboard *c, GdkContentFormats *take) {
    gdk_clipboard__put_formats(c, take);
    gdk_content_formats_unref(take);
    g_signal_emit_by_name(c, "changed");
}
GdkContentFormats *kg_formats(int (*get)(char *, int)) {
    char *list = g_malloc0(16384);
    get(list, 16384);
    char **names = g_strsplit(list, "\n", -1);
    GdkContentFormatsBuilder *b = gdk_content_formats_builder_new();
    for (char **n = names; *n; n++)
        if (strchr(*n, '/'))
            gdk_content_formats_builder_add_mime_type(b, *n);
    g_strfreev(names);
    g_free(list);
    return gdk_content_formats_union_deserialize_gtypes(gdk_content_formats_builder_free_to_formats(b));
}
void gdk_clipboard__init(GdkClipboard *c) {
    C(c)->formats = gdk_content_formats_new(NULL, 0);
}
gboolean gdk_clipboard_is_local(GdkClipboard *c) {
    return C(c)->content != NULL;
}
static void offer(GdkClipboard *c) {
    GdkContentFormats *f = gdk_content_formats_union_serialize_mime_types(gdk_content_provider_ref_formats(C(c)->content));
    gsize n;
    const char *const *names = gdk_content_formats_get_mime_types(f, &n);
    if (c == shared())
        kn_copy(names, n);
    set_formats(c, f);
}
static void content_changed(GdkContentProvider *p, GdkClipboard *c) {
    offer(c);
}
static void let_go(GdkClipboard *c) {
    GdkContentProvider *old = C(c)->content;
    if (!old)
        return;
    g_signal_handler_disconnect(old, C(c)->watch);
    GDK_CONTENT_PROVIDER_GET_CLASS(old)->detach_clipboard(old, c);
    C(c)->content = NULL;
    g_object_unref(old);
}
gboolean gdk_clipboard_set_content(GdkClipboard *c, GdkContentProvider *p) {
    if (p == C(c)->content)
        return TRUE;
    let_go(c);
    if (p) {
        C(c)->content = g_object_ref(p);
        C(c)->watch = g_signal_connect(p, "content-changed", G_CALLBACK(content_changed), c);
        GDK_CONTENT_PROVIDER_GET_CLASS(p)->attach_clipboard(p, c);
        offer(c);
    } else {
        if (c == shared())
            kn_copy(NULL, 0);
        set_formats(c, gdk_content_formats_new(NULL, 0));
    }
    g_object_notify(G_OBJECT(c), "local");
    g_object_notify(G_OBJECT(c), "content");
    return TRUE;
}
void gdk_clipboard_set_value(GdkClipboard *c, const GValue *v) {
    GdkContentProvider *p = gdk_content_provider_new_for_value(v);
    gdk_clipboard_set_content(c, p);
    g_object_unref(p);
}
void gdk_clipboard_set_valist(GdkClipboard *c, GType type, va_list args) {
    GValue v;
    collect(&v, type, args);
    gdk_clipboard_set_value(c, &v);
    g_value_unset(&v);
}
void gdk_clipboard_set(GdkClipboard *c, GType type, ...) {
    va_list args;
    va_start(args, type);
    gdk_clipboard_set_valist(c, type, args);
    va_end(args);
}
void gdk_clipboard_set_text(GdkClipboard *c, const char *text) {
    gdk_clipboard_set(c, G_TYPE_STRING, text);
}
void gdk_clipboard_set_texture(GdkClipboard *c, GdkTexture *t) {
    gdk_clipboard_set(c, GDK_TYPE_TEXTURE, t);
}

static void read_done(GObject *o, GAsyncResult *r, gpointer out) {
    gdk_content_provider_write_mime_type_finish(GDK_CONTENT_PROVIDER(o), r, NULL);
    g_output_stream_close(out, NULL, NULL);
    g_object_unref(out);
}
void kg_send(GdkContentProvider *p, const char *format, int fd) {
    GOutputStream *o = g_unix_output_stream_new(fd, TRUE);
    if (p)
        gdk_content_provider_write_mime_type_async(p, format, o, G_PRIORITY_DEFAULT, NULL, read_done, o);
    else
        g_object_unref(o);
}
/* Bytes of one format, from ourselves through a pipe. */
GInputStream *kg_pipe(GdkContentProvider *p, const char *format) {
    int fds[2];
    if (!g_unix_open_pipe(fds, FD_CLOEXEC, NULL))
        return NULL;
    g_unix_set_fd_nonblocking(fds[0], TRUE, NULL);
    kg_send(p, format, fds[1]);
    return g_unix_input_stream_new(fds[0], TRUE);
}
void kg_clipboard_event(const KnEvent *e) {
    GdkClipboard *c = shared();
    if (e->kind == KN_SEND) {
        g_unix_set_fd_nonblocking(e->fd, FALSE, NULL);
        kg_send(C(c)->content, e->text, e->fd);
    } else if (e->kind == KN_LOST) {
        let_go(c);
        g_object_notify(G_OBJECT(c), "local");
        g_object_notify(G_OBJECT(c), "content");
    } else if (!C(c)->content) {
        set_formats(c, kg_formats(kn_formats));
    }
}

/* ---- Reading it ---- */

static GInputStream *open_format(GdkClipboard *c, const char *name) {
    if (C(c)->content)
        return kg_pipe(C(c)->content, name);
    int fd = c == shared() ? kn_paste(name) : -1;
    return fd >= 0 ? g_unix_input_stream_new(fd, TRUE) : NULL;
}
/* Also for what is dropped */
void kg_read(GTask *task, GdkContentFormats *formats, const char **names, KgOpen open) {
    for (; names && *names; names++)
        if (gdk_content_formats_contain_mime_type(formats, *names)) {
            GInputStream *in = open(g_task_get_source_object(task), *names);
            if (!in)
                break;
            g_task_set_task_data(task, (gpointer) gdk_intern_mime_type(*names), NULL);
            g_task_return_pointer(task, in, g_object_unref);
            g_object_unref(task);
            return;
        }
    g_task_return_new_error(task, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED, "There is nothing like that");
    g_object_unref(task);
}
void gdk_clipboard_read_async(GdkClipboard *c, const char **names, int priority, GCancellable *cancel,
                              GAsyncReadyCallback f, gpointer data) {
    kg_read(g_task_new(c, cancel, f, data), C(c)->formats, names, (KgOpen) open_format);
}
GInputStream *gdk_clipboard_read_finish(GdkClipboard *c, GAsyncResult *r, const char **name, GError **error) {
    if (name)
        *name = g_task_get_task_data(G_TASK(r));
    return g_task_propagate_pointer(G_TASK(r), error);
}
static void free_value(gpointer v) {
    if (G_VALUE_TYPE((GValue *) v))
        g_value_unset(v);
    g_free(v);
}
static void value_read(GObject *o, GAsyncResult *r, gpointer task) {
    GError *error = NULL;
    if (gdk_content_deserialize_finish(r, g_task_get_task_data(task), &error))
        g_task_return_boolean(task, TRUE);
    else
        g_task_return_error(task, error);
    g_object_unref(task);
}
void kg_read_value(GTask *task, GdkContentFormats *formats, GdkContentProvider *own, GType type, int priority, KgOpen open) {
    GValue *v = g_new0(GValue, 1);
    GCancellable *cancel = g_task_get_cancellable(task);
    prepare();
    g_value_init(v, type);
    g_task_set_task_data(task, v, free_value);
    if (own && gdk_content_provider_get_value(own, v, NULL)) {
        g_task_return_boolean(task, TRUE);
        g_object_unref(task);
        return;
    }
    for (guint i = from_bytes->len; i-- > 0;) {
        Turner *t = &g_array_index(from_bytes, Turner, i);
        if (!g_type_is_a(type, t->type) || !gdk_content_formats_contain_mime_type(formats, t->name))
            continue;
        GInputStream *in = open(g_task_get_source_object(task), t->name);
        if (!in)
            continue;
        gdk_content_deserialize_async(in, t->name, type, priority, cancel, value_read, task);
        g_object_unref(in);
        return;
    }
    g_task_return_new_error(task, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED, "There is no %s", g_type_name(type));
    g_object_unref(task);
}
void gdk_clipboard_read_value_async(GdkClipboard *c, GType type, int priority, GCancellable *cancel, GAsyncReadyCallback f,
                                    gpointer data) {
    kg_read_value(g_task_new(c, cancel, f, data), C(c)->formats, C(c)->content, type, priority, (KgOpen) open_format);
}
const GValue *gdk_clipboard_read_value_finish(GdkClipboard *c, GAsyncResult *r, GError **error) {
    return g_task_propagate_boolean(G_TASK(r), error) ? g_task_get_task_data(G_TASK(r)) : NULL;
}
void gdk_clipboard_read_text_async(GdkClipboard *c, GCancellable *cancel, GAsyncReadyCallback f, gpointer data) {
    gdk_clipboard_read_value_async(c, G_TYPE_STRING, G_PRIORITY_DEFAULT, cancel, f, data);
}
char *gdk_clipboard_read_text_finish(GdkClipboard *c, GAsyncResult *r, GError **error) {
    const GValue *v = gdk_clipboard_read_value_finish(c, r, error);
    return v ? g_value_dup_string(v) : NULL;
}
void gdk_clipboard_read_texture_async(GdkClipboard *c, GCancellable *cancel, GAsyncReadyCallback f, gpointer data) {
    gdk_clipboard_read_value_async(c, GDK_TYPE_TEXTURE, G_PRIORITY_DEFAULT, cancel, f, data);
}
GdkTexture *gdk_clipboard_read_texture_finish(GdkClipboard *c, GAsyncResult *r, GError **error) {
    const GValue *v = gdk_clipboard_read_value_finish(c, r, error);
    return v ? g_value_dup_object(v) : NULL;
}
/* The desktop keeps what was copied after an app is gone. */
void gdk_clipboard_store_async(GdkClipboard *c, int priority, GCancellable *cancel, GAsyncReadyCallback f, gpointer data) {
    GTask *task = g_task_new(c, cancel, f, data);
    g_task_return_boolean(task, TRUE);
    g_object_unref(task);
}
gboolean gdk_clipboard_store_finish(GdkClipboard *c, GAsyncResult *r, GError **error) {
    return g_task_propagate_boolean(G_TASK(r), error);
}
