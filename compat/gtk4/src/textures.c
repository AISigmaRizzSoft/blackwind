/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Pictures: GdkPaintable, GdkTexture and what makes them. */
#include "internal.h"
#include <math.h>
#include <string.h>

GdkTexture *kg_texture_of(cairo_surface_t *take);
cairo_surface_t *kg_texture_surface(GdkTexture *);
GdkPaintable *kg_node_paintable(GskRenderNode *take, const graphene_size_t *size);

/* ---- GdkPaintable ---- */

static GdkPaintable *itself(GdkPaintable *p) {
    return g_object_ref(p);
}
static GdkPaintableFlags no_flags(GdkPaintable *p) {
    return 0;
}
static int no_size(GdkPaintable *p) {
    return 0;
}
static double from_size(GdkPaintable *p) {
    int w = gdk_paintable_get_intrinsic_width(p), h = gdk_paintable_get_intrinsic_height(p);
    return w > 0 && h > 0 ? (double) w / h : 0;
}
static void nothing(GdkPaintable *p, GdkSnapshot *s, double w, double h) {}
void gdk_paintable__default_init(GdkPaintableInterface *i) {
    i->snapshot = nothing;
    i->get_current_image = itself;
    i->get_flags = no_flags;
    i->get_intrinsic_width = no_size;
    i->get_intrinsic_height = no_size;
    i->get_intrinsic_aspect_ratio = from_size;
}
void gdk_paintable_snapshot(GdkPaintable *p, GdkSnapshot *s, double w, double h) {
    if (w <= 0 || h <= 0)
        return;
    gtk_snapshot_save(GTK_SNAPSHOT(s));
    GDK_PAINTABLE_GET_IFACE(p)->snapshot(p, s, w, h);
    gtk_snapshot_restore(GTK_SNAPSHOT(s));
}
void gdk_paintable_invalidate_contents(GdkPaintable *p) {
    g_signal_emit_by_name(p, "invalidate-contents");
}
void gdk_paintable_invalidate_size(GdkPaintable *p) {
    g_signal_emit_by_name(p, "invalidate-size");
}
void gdk_paintable_compute_concrete_size(GdkPaintable *p, double sw, double sh, double dw, double dh, double *cw,
                                         double *ch) {
    double w = gdk_paintable_get_intrinsic_width(p), h = gdk_paintable_get_intrinsic_height(p);
    double ratio = gdk_paintable_get_intrinsic_aspect_ratio(p);
    if (sw && sh) {
        *cw = sw, *ch = sh;
    } else if (sw) {
        *cw = sw;
        *ch = ratio ? sw / ratio : h ? h : dh;
    } else if (sh) {
        *ch = sh;
        *cw = ratio ? sh * ratio : w ? w : dw;
    } else if (w && h) {
        *cw = w, *ch = h;
    } else if (!ratio) {
        *cw = w ? w : dw, *ch = h ? h : dh;
    } else if (w) {
        *cw = w, *ch = w / ratio;
    } else if (h) {
        *cw = h * ratio, *ch = h;
    } else {
        *cw = MIN(dw, dh * ratio);
        *ch = *cw / ratio;
    }
}

/* What a snapshot or nothing looks like. */
typedef struct {
    GObject parent;
    GskRenderNode *node;
    double width, height;
} Still;
typedef GObjectClass StillClass;
static void still_paintable(GdkPaintableInterface *);
G_DEFINE_TYPE_WITH_CODE(Still, kg_still, G_TYPE_OBJECT, G_IMPLEMENT_INTERFACE(GDK_TYPE_PAINTABLE, still_paintable))
static void kg_still_init(Still *s) {}
static void still_finalize(GObject *o) {
    g_clear_pointer(&((Still *) o)->node, gsk_render_node_unref);
    G_OBJECT_CLASS(kg_still_parent_class)->finalize(o);
}
static void kg_still_class_init(StillClass *c) {
    c->finalize = still_finalize;
}
static void still_snapshot(GdkPaintable *p, GdkSnapshot *to, double w, double h) {
    Still *s = (Still *) p;
    if (!s->node)
        return;
    if (s->width > 0 && s->height > 0)
        gtk_snapshot_scale(GTK_SNAPSHOT(to), w / s->width, h / s->height);
    gtk_snapshot_append_node(GTK_SNAPSHOT(to), s->node);
}
static int still_width(GdkPaintable *p) {
    return ceil(((Still *) p)->width);
}
static int still_height(GdkPaintable *p) {
    return ceil(((Still *) p)->height);
}
static GdkPaintableFlags still_flags(GdkPaintable *p) {
    return GDK_PAINTABLE_STATIC_SIZE | GDK_PAINTABLE_STATIC_CONTENTS;
}
static void still_paintable(GdkPaintableInterface *i) {
    i->snapshot = still_snapshot;
    i->get_intrinsic_width = still_width;
    i->get_intrinsic_height = still_height;
    i->get_flags = still_flags;
}
GdkPaintable *kg_node_paintable(GskRenderNode *take, const graphene_size_t *size) {
    Still *s = g_object_new(kg_still_get_type(), NULL);
    s->node = take;
    graphene_rect_t b = {0};
    if (take)
        gsk_render_node_get_bounds(take, &b);
    s->width = size ? size->width : b.origin.x + b.size.width;
    s->height = size ? size->height : b.origin.y + b.size.height;
    return GDK_PAINTABLE(s);
}
GdkPaintable *gdk_paintable_new_empty(int w, int h) {
    return kg_node_paintable(NULL, &GRAPHENE_SIZE_INIT(w, h));
}

/* ---- Textures. All are cairo pictures inside. ---- */

#define T(t) GDK_TEXTURE_P(t)

GdkTexture *kg_texture_of(cairo_surface_t *take) {
    GdkTexture *t = g_object_new(GDK_TYPE_MEMORY_TEXTURE, "width", cairo_image_surface_get_width(take), "height",
                                 cairo_image_surface_get_height(take), NULL);
    T(t)->surface = take;
    return t;
}
cairo_surface_t *kg_texture_surface(GdkTexture *t) {
    return T(t)->surface;
}
void gdk_texture__finalize(GdkTexture *t) {
    g_clear_pointer(&T(t)->surface, cairo_surface_destroy);
}
static void texture_snapshot(GdkPaintable *p, GdkSnapshot *s, double w, double h) {
    gtk_snapshot_append_texture(GTK_SNAPSHOT(s), GDK_TEXTURE(p), &GRAPHENE_RECT_INIT(0, 0, w, h));
}
static int texture_width(GdkPaintable *p) {
    return T(p)->width;
}
static int texture_height(GdkPaintable *p) {
    return T(p)->height;
}
void gdk_texture__paintable(GdkPaintableInterface *i) {
    i->snapshot = texture_snapshot;
    i->get_flags = still_flags;
    i->get_intrinsic_width = texture_width;
    i->get_intrinsic_height = texture_height;
}
static guint texture_hash(GIcon *i) {
    return g_direct_hash(i);
}
static gboolean texture_equal(GIcon *a, GIcon *b) {
    return a == b;
}
void gdk_texture__g_icon(GIconIface *i) {
    i->hash = texture_hash;
    i->equal = texture_equal;
}
static GInputStream *texture_load(GLoadableIcon *i, int size, char **type, GCancellable *c, GError **error) {
    GBytes *b = gdk_texture_save_to_png_bytes(GDK_TEXTURE(i));
    GInputStream *s = g_memory_input_stream_new_from_bytes(b);
    g_bytes_unref(b);
    if (type)
        *type = g_strdup("image/png");
    return s;
}
void gdk_texture__g_loadable_icon(GLoadableIconIface *i) {
    i->load = texture_load;
}

/* Where red, green, blue and alpha are, in bytes. Alpha -1 for none. */
typedef struct {
    int size, r, g, b, a;
    gboolean premultiplied, wide, real; /* 16 bits, floating point */
} Layout;
static Layout layout_of(GdkMemoryFormat f) {
    switch (f) {
    case GDK_MEMORY_B8G8R8A8_PREMULTIPLIED: return (Layout) {4, 2, 1, 0, 3, TRUE};
    case GDK_MEMORY_A8R8G8B8_PREMULTIPLIED: return (Layout) {4, 1, 2, 3, 0, TRUE};
    case GDK_MEMORY_R8G8B8A8_PREMULTIPLIED: return (Layout) {4, 0, 1, 2, 3, TRUE};
    case GDK_MEMORY_A8B8G8R8_PREMULTIPLIED: return (Layout) {4, 3, 2, 1, 0, TRUE};
    case GDK_MEMORY_B8G8R8A8: return (Layout) {4, 2, 1, 0, 3};
    case GDK_MEMORY_A8R8G8B8: return (Layout) {4, 1, 2, 3, 0};
    case GDK_MEMORY_R8G8B8A8: return (Layout) {4, 0, 1, 2, 3};
    case GDK_MEMORY_A8B8G8R8: return (Layout) {4, 3, 2, 1, 0};
    case GDK_MEMORY_B8G8R8X8: return (Layout) {4, 2, 1, 0, -1};
    case GDK_MEMORY_X8R8G8B8: return (Layout) {4, 1, 2, 3, -1};
    case GDK_MEMORY_R8G8B8X8: return (Layout) {4, 0, 1, 2, -1};
    case GDK_MEMORY_X8B8G8R8: return (Layout) {4, 3, 2, 1, -1};
    case GDK_MEMORY_R8G8B8: return (Layout) {3, 0, 1, 2, -1};
    case GDK_MEMORY_B8G8R8: return (Layout) {3, 2, 1, 0, -1};
    case GDK_MEMORY_G8A8_PREMULTIPLIED: return (Layout) {2, 0, 0, 0, 1, TRUE};
    case GDK_MEMORY_G8A8: return (Layout) {2, 0, 0, 0, 1};
    case GDK_MEMORY_G8: return (Layout) {1, 0, 0, 0, -1};
    case GDK_MEMORY_A8: return (Layout) {1, 0, 0, 0, 0, TRUE};
    case GDK_MEMORY_R16G16B16: return (Layout) {6, 0, 1, 2, -1, FALSE, TRUE};
    case GDK_MEMORY_R16G16B16A16_PREMULTIPLIED: return (Layout) {8, 0, 1, 2, 3, TRUE, TRUE};
    case GDK_MEMORY_R16G16B16A16: return (Layout) {8, 0, 1, 2, 3, FALSE, TRUE};
    case GDK_MEMORY_R32G32B32_FLOAT: return (Layout) {12, 0, 1, 2, -1, FALSE, FALSE, TRUE};
    case GDK_MEMORY_R32G32B32A32_FLOAT_PREMULTIPLIED: return (Layout) {16, 0, 1, 2, 3, TRUE, FALSE, TRUE};
    case GDK_MEMORY_R32G32B32A32_FLOAT: return (Layout) {16, 0, 1, 2, 3, FALSE, FALSE, TRUE};
    default: return (Layout) {0};
    }
}
static guint part(const guchar *p, const Layout *l, int at) {
    if (at < 0)
        return 255;
    if (l->wide)
        return ((const guint16 *) p)[at] >> 8;
    if (l->real)
        return CLAMP(((const float *) p)[at], 0, 1) * 255 + 0.5f;
    return p[at];
}
static void put(guchar *p, const Layout *l, int at, guint v) {
    if (at < 0)
        return;
    if (l->wide)
        ((guint16 *) p)[at] = v * 257;
    else if (l->real)
        ((float *) p)[at] = v / 255.0f;
    else
        p[at] = v;
}
GdkTexture *gdk_memory_texture_new(int w, int h, GdkMemoryFormat format, GBytes *bytes, gsize stride) {
    Layout l = layout_of(format);
    cairo_surface_t *s = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, w, h);
    gsize size;
    const guchar *data = g_bytes_get_data(bytes, &size);
    if (!l.size) {
        g_warning("Textures of format %d can't be used here yet.", format);
    } else if (cairo_surface_status(s) == CAIRO_STATUS_SUCCESS && size >= stride * (h - 1) + (gsize) w * l.size) {
        for (int y = 0; y < h; y++) {
            const guchar *in = data + y * stride;
            guint32 *out = (guint32 *) (cairo_image_surface_get_data(s) + y * cairo_image_surface_get_stride(s));
            for (int x = 0; x < w; x++, in += l.size) {
                guint r = part(in, &l, l.r), g = part(in, &l, l.g), b = part(in, &l, l.b), a = part(in, &l, l.a);
                if (!l.premultiplied && a != 255)
                    r = (r * a + 127) / 255, g = (g * a + 127) / 255, b = (b * a + 127) / 255;
                out[x] = a << 24 | r << 16 | g << 8 | b;
            }
        }
        cairo_surface_mark_dirty(s);
    }
    GdkTexture *t = g_object_new(GDK_TYPE_MEMORY_TEXTURE, "width", w, "height", h, NULL);
    T(t)->surface = s;
    return t;
}
GdkMemoryFormat gdk_texture_get_format(GdkTexture *t) {
    return GDK_MEMORY_DEFAULT;
}
void gdk_texture_download(GdkTexture *t, guchar *data, gsize stride) {
    cairo_surface_t *s = T(t)->surface;
    for (int y = 0; y < T(t)->height; y++)
        memcpy(data + y * stride, cairo_image_surface_get_data(s) + y * cairo_image_surface_get_stride(s), T(t)->width * 4);
}

struct _GdkTextureDownloader {
    GdkTexture *texture;
    GdkMemoryFormat format;
};
GdkTextureDownloader *gdk_texture_downloader_new(GdkTexture *t) {
    GdkTextureDownloader *d = g_new0(GdkTextureDownloader, 1);
    d->texture = g_object_ref(t);
    return d;
}
GdkTextureDownloader *gdk_texture_downloader_copy(const GdkTextureDownloader *d) {
    GdkTextureDownloader *n = gdk_texture_downloader_new(d->texture);
    n->format = d->format;
    return n;
}
void gdk_texture_downloader_free(GdkTextureDownloader *d) {
    g_object_unref(d->texture);
    g_free(d);
}
void gdk_texture_downloader_set_texture(GdkTextureDownloader *d, GdkTexture *t) {
    g_set_object(&d->texture, t);
}
GdkTexture *gdk_texture_downloader_get_texture(const GdkTextureDownloader *d) {
    return d->texture;
}
void gdk_texture_downloader_set_format(GdkTextureDownloader *d, GdkMemoryFormat f) {
    d->format = f;
}
GdkMemoryFormat gdk_texture_downloader_get_format(const GdkTextureDownloader *d) {
    return d->format;
}
void gdk_texture_downloader_download_into(const GdkTextureDownloader *d, guchar *data, gsize stride) {
    Layout l = layout_of(d->format);
    cairo_surface_t *s = T(d->texture)->surface;
    g_return_if_fail(l.size);
    for (int y = 0; y < T(d->texture)->height; y++) {
        const guint32 *in = (const guint32 *) (cairo_image_surface_get_data(s) + y * cairo_image_surface_get_stride(s));
        guchar *out = data + y * stride;
        for (int x = 0; x < T(d->texture)->width; x++, out += l.size) {
            guint a = in[x] >> 24, r = in[x] >> 16 & 255, g = in[x] >> 8 & 255, b = in[x] & 255;
            if (!l.premultiplied && a && a != 255)
                r = MIN(255, r * 255 / a), g = MIN(255, g * 255 / a), b = MIN(255, b * 255 / a);
            put(out, &l, l.r, r);
            put(out, &l, l.g, g);
            put(out, &l, l.b, b);
            put(out, &l, l.a, a);
        }
    }
}
GBytes *gdk_texture_downloader_download_bytes(const GdkTextureDownloader *d, gsize *stride) {
    Layout l = layout_of(d->format);
    g_return_val_if_fail(l.size, NULL);
    *stride = ((gsize) T(d->texture)->width * l.size + 15) & ~(gsize) 15;
    gsize size = *stride * T(d->texture)->height;
    guchar *data = g_malloc0(size);
    gdk_texture_downloader_download_into(d, data, *stride);
    return g_bytes_new_take(data, size);
}

/* ---- To and from files ---- */

GdkTexture *gdk_texture_new_for_pixbuf(GdkPixbuf *p) {
    GBytes *b = gdk_pixbuf_read_pixel_bytes(p);
    GdkTexture *t = gdk_memory_texture_new(gdk_pixbuf_get_width(p), gdk_pixbuf_get_height(p),
                                           gdk_pixbuf_get_has_alpha(p) ? GDK_MEMORY_R8G8B8A8 : GDK_MEMORY_R8G8B8, b,
                                           gdk_pixbuf_get_rowstride(p));
    g_bytes_unref(b);
    return t;
}
static GdkTexture *of_pixbuf(GdkPixbuf *take) {
    if (!take)
        return NULL;
    GdkTexture *t = gdk_texture_new_for_pixbuf(take);
    g_object_unref(take);
    return t;
}
GdkTexture *gdk_texture_new_from_bytes(GBytes *bytes, GError **error) {
    GInputStream *s = g_memory_input_stream_new_from_bytes(bytes);
    GdkTexture *t = of_pixbuf(gdk_pixbuf_new_from_stream(s, NULL, error));
    g_object_unref(s);
    return t;
}
GdkTexture *gdk_texture_new_from_file(GFile *f, GError **error) {
    GBytes *b = g_file_load_bytes(f, NULL, NULL, error);
    if (!b)
        return NULL;
    GdkTexture *t = gdk_texture_new_from_bytes(b, error);
    g_bytes_unref(b);
    return t;
}
GdkTexture *gdk_texture_new_from_filename(const char *path, GError **error) {
    GFile *f = g_file_new_for_path(path);
    GdkTexture *t = gdk_texture_new_from_file(f, error);
    g_object_unref(f);
    return t;
}
GdkTexture *gdk_texture_new_from_resource(const char *path) {
    GError *error = NULL;
    GBytes *b = g_resources_lookup_data(path, 0, &error);
    GdkTexture *t = b ? gdk_texture_new_from_bytes(b, &error) : NULL;
    g_clear_pointer(&b, g_bytes_unref);
    if (!t) {
        g_critical("%s: %s", path, error->message);
        g_error_free(error);
    }
    return t;
}
static cairo_status_t collect(void *to, const unsigned char *data, unsigned n) {
    g_byte_array_append(to, data, n);
    return CAIRO_STATUS_SUCCESS;
}
GBytes *gdk_texture_save_to_png_bytes(GdkTexture *t) {
    GByteArray *a = g_byte_array_new();
    cairo_surface_write_to_png_stream(T(t)->surface, collect, a);
    return g_byte_array_free_to_bytes(a);
}
gboolean gdk_texture_save_to_png(GdkTexture *t, const char *path) {
    return cairo_surface_write_to_png(T(t)->surface, path) == CAIRO_STATUS_SUCCESS;
}
GdkPixbuf *gdk_pixbuf_get_from_texture(GdkTexture *t) {
    GdkTextureDownloader *d = gdk_texture_downloader_new(t);
    gsize stride;
    gdk_texture_downloader_set_format(d, GDK_MEMORY_R8G8B8A8);
    GBytes *b = gdk_texture_downloader_download_bytes(d, &stride);
    GdkPixbuf *p = gdk_pixbuf_new_from_bytes(b, GDK_COLORSPACE_RGB, TRUE, 8, T(t)->width, T(t)->height, stride);
    g_bytes_unref(b);
    gdk_texture_downloader_free(d);
    return p;
}
GdkPixbuf *gdk_pixbuf_get_from_surface(cairo_surface_t *from, int x, int y, int w, int h) {
    cairo_surface_t *s = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, w, h);
    cairo_t *c = cairo_create(s);
    cairo_set_source_surface(c, from, -x, -y);
    cairo_paint(c);
    cairo_destroy(c);
    GdkTexture *t = kg_texture_of(s);
    GdkPixbuf *p = gdk_pixbuf_get_from_texture(t);
    g_object_unref(t);
    return p;
}
void gdk_cairo_set_source_pixbuf(cairo_t *c, const GdkPixbuf *p, double x, double y) {
    GdkTexture *t = gdk_texture_new_for_pixbuf((GdkPixbuf *) p);
    cairo_set_source_surface(c, T(t)->surface, x, y);
    g_object_unref(t);
}
