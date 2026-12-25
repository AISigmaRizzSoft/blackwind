/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* OpenGL: contexts without a window, what they draw as pictures, areas in windows and shaders.
 *
 * Windows are pictures in memory here, so everything drawn is read back from the GPU. */
#include "internal.h"
#include <epoxy/egl.h>
#include <epoxy/gl.h>
#include <string.h>

#define C(c) GDK_GL_CONTEXT_P(c)
#define A(a) GTK_GL_AREA_P(a)
#define B(b) GDK_GL_TEXTURE_BUILDER_P(b)
#define S(s) GSK_GL_SHADER_P(s)
GdkTexture *kg_texture_of(cairo_surface_t *take);

/* ---- Which GPU ---- */

static EGLDisplay egl(void) {
    static EGLDisplay found = EGL_NO_DISPLAY;
    static gsize once;
    if (!g_once_init_enter(&once))
        return found;
    const char *has = NULL;
    if (epoxy_has_egl())
        has = eglQueryString(EGL_NO_DISPLAY, EGL_EXTENSIONS);
    /* A real one first, as Mesa's way without one would draw in software next to other drivers. */
    if (has && strstr(has, "EGL_EXT_platform_device") && strstr(has, "EGL_EXT_device")) {
        EGLDeviceEXT all[16];
        EGLint n = 0;
        if (!eglQueryDevicesEXT(G_N_ELEMENTS(all), all, &n))
            n = 0;
        for (int i = 0; i < n && found == EGL_NO_DISPLAY; i++) {
            const char *can = eglQueryDeviceStringEXT(all[i], EGL_EXTENSIONS);
            if (!can || !strstr(can, "EGL_EXT_device_drm"))
                continue;
            EGLDisplay d = eglGetPlatformDisplayEXT(EGL_PLATFORM_DEVICE_EXT, all[i], NULL);
            if (d != EGL_NO_DISPLAY && eglInitialize(d, NULL, NULL))
                found = d;
        }
    }
    if (found == EGL_NO_DISPLAY && has && strstr(has, "EGL_MESA_platform_surfaceless")) {
        EGLDisplay d = eglGetPlatformDisplayEXT(EGL_PLATFORM_SURFACELESS_MESA, EGL_DEFAULT_DISPLAY, NULL);
        if (d != EGL_NO_DISPLAY && eglInitialize(d, NULL, NULL))
            found = d;
    }
    if (found != EGL_NO_DISPLAY && !epoxy_has_egl_extension(found, "EGL_KHR_surfaceless_context")) {
        eglTerminate(found);
        found = EGL_NO_DISPLAY;
    }
    g_once_init_leave(&once, 1);
    return found;
}

gboolean gdk_display_prepare_gl(GdkDisplay *d, GError **error) {
    if (egl() != EGL_NO_DISPLAY)
        return TRUE;
    g_set_error(error, GDK_GL_ERROR, GDK_GL_ERROR_NOT_AVAILABLE, "No driver for OpenGL works here");
    return FALSE;
}

/* ---- Contexts ---- */

static GPrivate current = G_PRIVATE_INIT(g_object_unref);

GdkGLContext *gdk_display_create_gl_context(GdkDisplay *d, GError **error) {
    if (!gdk_display_prepare_gl(d, error))
        return NULL;
    static GType t;
    GTypeQuery about;
    g_type_query(GDK_TYPE_GL_CONTEXT, &about);
    if (!t)
        t = g_type_register_static_simple(GDK_TYPE_GL_CONTEXT, "KgGLContext", about.class_size, NULL, about.instance_size, NULL, 0);
    GdkGLContext *c = g_object_new(t, NULL);
    C(c)->screen = d;
    return c;
}
void gdk_gl_context__finalize(GdkGLContext *c) {
    if (C(c)->context)
        eglDestroyContext(egl(), C(c)->context);
}
static EGLContext create(GdkGLContext *c, GdkGLAPI api, int major, int minor, gboolean old, EGLContext with) {
    EGLDisplay d = egl();
    EGLConfig config = NULL;
    EGLint n = 0, wants[] = {EGL_SURFACE_TYPE, 0, EGL_RENDERABLE_TYPE, api == GDK_GL_API_GL ? EGL_OPENGL_BIT : EGL_OPENGL_ES2_BIT,
                             EGL_NONE};
    if (!epoxy_has_egl_extension(d, "EGL_KHR_no_config_context") && (!eglChooseConfig(d, wants, &config, 1, &n) || !n))
        return NULL;
    if (!eglBindAPI(api == GDK_GL_API_GL ? EGL_OPENGL_API : EGL_OPENGL_ES_API))
        return NULL;
    EGLint about[16], i = 0;
    about[i++] = EGL_CONTEXT_MAJOR_VERSION, about[i++] = major;
    about[i++] = EGL_CONTEXT_MINOR_VERSION, about[i++] = minor;
    if (api == GDK_GL_API_GL && (major > 3 || (major == 3 && minor >= 2))) {
        about[i++] = EGL_CONTEXT_OPENGL_PROFILE_MASK;
        about[i++] = old ? EGL_CONTEXT_OPENGL_COMPATIBILITY_PROFILE_BIT : EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT;
        if (C(c)->forward && !old)
            about[i++] = EGL_CONTEXT_OPENGL_FORWARD_COMPATIBLE, about[i++] = EGL_TRUE;
    }
    if (C(c)->debug)
        about[i++] = EGL_CONTEXT_OPENGL_DEBUG, about[i++] = EGL_TRUE;
    about[i] = EGL_NONE;
    return eglCreateContext(d, config, with, about);
}
gboolean gdk_gl_context_realize(GdkGLContext *c, GError **error) {
    static EGLContext shared[2];
    static GMutex lock;
    GdkGLContextFields *f = C(c);
    if (f->context)
        return TRUE;
    EGLenum before = eglQueryAPI();
    /* What is made in one can be used in all others that speak the same language. */
    g_mutex_lock(&lock);
    for (int es = 0; es < 2 && !f->context; es++) {
        GdkGLAPI api = es ? GDK_GL_API_GLES : GDK_GL_API_GL;
        if (!(f->allowed_apis & api))
            continue;
        int major = 3, minor = es ? 0 : 3;
        if (f->major > major || (f->major == major && f->minor > minor))
            major = f->major, minor = f->minor;
        if (!shared[es])
            shared[es] = create(c, api, major, minor, FALSE, EGL_NO_CONTEXT);
        EGLContext with = shared[es] ? shared[es] : EGL_NO_CONTEXT;
        f->context = create(c, api, major, minor, FALSE, with);
        if (!f->context && !es)
            f->legacy = (f->context = create(c, api, MAX(f->major, 3), f->major >= 3 ? f->minor : 0, TRUE, with)) != NULL;
        if (!f->context && es)
            f->context = create(c, api, 2, 0, FALSE, with);
        if (f->context)
            gdk_gl_context__put_api(c, api);
    }
    g_mutex_unlock(&lock);
    eglBindAPI(before);
    if (f->context)
        return TRUE;
    g_set_error(error, GDK_GL_ERROR, GDK_GL_ERROR_NOT_AVAILABLE, "Unable to create a GL context");
    return FALSE;
}
void gdk_gl_context_make_current(GdkGLContext *c) {
    GError *error = NULL;
    if (!gdk_gl_context_realize(c, &error)) {
        g_critical("Could not realize the GL context: %s", error->message);
        g_error_free(error);
        return;
    }
    eglBindAPI(C(c)->api == GDK_GL_API_GL ? EGL_OPENGL_API : EGL_OPENGL_ES_API);
    if (g_private_get(&current) == c && eglGetCurrentContext() == C(c)->context)
        return;
    if (!eglMakeCurrent(egl(), EGL_NO_SURFACE, EGL_NO_SURFACE, C(c)->context)) {
        g_warning("eglMakeCurrent failed: 0x%x", eglGetError());
        return;
    }
    if (g_private_get(&current) != c)
        g_private_replace(&current, g_object_ref(c));
    if (!C(c)->has_major) {
        int v = epoxy_gl_version();
        C(c)->has_major = v / 10, C(c)->has_minor = v % 10;
    }
}
void gdk_gl_context_clear_current(void) {
    if (!g_private_get(&current))
        return;
    eglMakeCurrent(egl(), EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
    g_private_replace(&current, NULL);
}
GdkGLContext *gdk_gl_context_get_current(void) {
    GdkGLContext *c = g_private_get(&current);
    /* Others may have changed it behind our back. */
    if (c && eglGetCurrentContext() != C(c)->context) {
        g_private_replace(&current, NULL);
        return NULL;
    }
    return c;
}
GdkDisplay *gdk_gl_context_get_display(GdkGLContext *c) {
    return C(c)->screen;
}
GdkSurface *gdk_gl_context_get_surface(GdkGLContext *c) {
    return C(c)->of;
}
void gdk_gl_context_get_version(GdkGLContext *c, int *major, int *minor) {
    if (C(c)->context && !C(c)->has_major) {
        GdkGLContext *was = gdk_gl_context_get_current();
        if (was)
            g_object_ref(was);
        gdk_gl_context_make_current(c);
        if (was)
            gdk_gl_context_make_current(was), g_object_unref(was);
        else
            gdk_gl_context_clear_current();
    }
    if (major)
        *major = C(c)->has_major;
    if (minor)
        *minor = C(c)->has_minor;
}
gboolean gdk_gl_context_is_legacy(GdkGLContext *c) {
    return C(c)->legacy || (C(c)->api == GDK_GL_API_GLES && C(c)->has_major == 2);
}
gboolean gdk_gl_context_is_shared(GdkGLContext *c, GdkGLContext *other) {
    return c == other || (C(c)->context && C(other)->context && C(c)->api == C(other)->api);
}
void gdk_gl_context_set_required_version(GdkGLContext *c, int major, int minor) {
    g_return_if_fail(!C(c)->context);
    C(c)->major = major, C(c)->minor = minor;
}
void gdk_gl_context_get_required_version(GdkGLContext *c, int *major, int *minor) {
    if (major)
        *major = C(c)->major;
    if (minor)
        *minor = C(c)->minor;
}
void gdk_gl_context_set_debug_enabled(GdkGLContext *c, gboolean on) {
    C(c)->debug = on;
}
gboolean gdk_gl_context_get_debug_enabled(GdkGLContext *c) {
    return C(c)->debug;
}
void gdk_gl_context_set_forward_compatible(GdkGLContext *c, gboolean on) {
    C(c)->forward = on;
}
gboolean gdk_gl_context_get_forward_compatible(GdkGLContext *c) {
    return C(c)->forward;
}
void gdk_gl_context_set_use_es(GdkGLContext *c, int es) {
    if (es >= 0)
        gdk_gl_context_set_allowed_apis(c, es ? GDK_GL_API_GLES : GDK_GL_API_GL);
}
gboolean gdk_gl_context_get_use_es(GdkGLContext *c) {
    return C(c)->api == GDK_GL_API_GLES;
}
GdkGLContext *gdk_surface_create_gl_context(GdkSurface *s, GError **error) {
    GdkGLContext *c = gdk_display_create_gl_context(gdk_surface_get_display(s), error);
    if (c)
        C(c)->of = s;
    return c;
}

/* ---- Pictures from the GPU ---- */

/* From what is bound for reading. */
static cairo_surface_t *read_back(int w, int h, gboolean flip, gboolean opaque, gboolean premultiplied) {
    cairo_surface_t *s = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, w, h);
    if (cairo_surface_status(s))
        return s;
    int stride = cairo_image_surface_get_stride(s);
    guchar *data = cairo_image_surface_get_data(s);
    gboolean ready = epoxy_is_desktop_gl() && G_BYTE_ORDER == G_LITTLE_ENDIAN;
    GLint align, row, buffer = 0;
    glGetIntegerv(GL_PACK_ALIGNMENT, &align);
    glGetIntegerv(GL_PACK_ROW_LENGTH, &row);
    glGetIntegerv(GL_PIXEL_PACK_BUFFER_BINDING, &buffer);
    glBindBuffer(GL_PIXEL_PACK_BUFFER, 0);
    glPixelStorei(GL_PACK_ALIGNMENT, 4);
    glPixelStorei(GL_PACK_ROW_LENGTH, 0);
    glReadPixels(0, 0, w, h, ready ? GL_BGRA : GL_RGBA, GL_UNSIGNED_BYTE, data);
    glPixelStorei(GL_PACK_ALIGNMENT, align);
    glPixelStorei(GL_PACK_ROW_LENGTH, row);
    glBindBuffer(GL_PIXEL_PACK_BUFFER, buffer);
    if (!ready || opaque || !premultiplied)
        for (int y = 0; y < h; y++) {
            guint32 *p = (guint32 *) (data + y * stride);
            for (int x = 0; x < w; x++) {
                const guchar *b = (const guchar *) (p + x);
                guint r = ready ? b[2] : b[0], g = b[1], l = ready ? b[0] : b[2], a = opaque ? 255 : b[3];
                if (!premultiplied && a != 255)
                    r = (r * a + 127) / 255, g = (g * a + 127) / 255, l = (l * a + 127) / 255;
                p[x] = a << 24 | r << 16 | g << 8 | l;
            }
        }
    if (flip) {
        guchar *line = g_malloc(stride);
        for (int y = 0; y < h / 2; y++) {
            guchar *up = data + y * stride, *down = data + (h - 1 - y) * stride;
            memcpy(line, up, stride);
            memcpy(up, down, stride);
            memcpy(down, line, stride);
        }
        g_free(line);
    }
    cairo_surface_mark_dirty(s);
    return s;
}

void gdk_gl_texture_release(GdkGLTexture *t) {
    GDestroyNotify gone = GDK_GL_TEXTURE_P(t)->gone;
    GDK_GL_TEXTURE_P(t)->gone = NULL;
    if (gone)
        gone(GDK_GL_TEXTURE_P(t)->data);
}
void gdk_gl_texture__finalize(GdkGLTexture *t) {
    gdk_gl_texture_release(t);
}
GdkTexture *gdk_gl_texture_builder_build(GdkGLTextureBuilder *b, GDestroyNotify gone, gpointer data) {
    g_return_val_if_fail(B(b)->context && B(b)->id && B(b)->width > 0 && B(b)->height > 0, NULL);
    GdkGLContext *was = gdk_gl_context_get_current();
    if (was)
        g_object_ref(was);
    gdk_gl_context_make_current(B(b)->context);
    if (B(b)->sync && epoxy_gl_version() >= 30)
        glWaitSync(B(b)->sync, 0, GL_TIMEOUT_IGNORED);
    GLuint frame;
    GLint bound = 0;
    glGetIntegerv(GL_READ_FRAMEBUFFER_BINDING, &bound);
    glGenFramebuffers(1, &frame);
    glBindFramebuffer(GL_READ_FRAMEBUFFER, frame);
    glFramebufferTexture2D(GL_READ_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, B(b)->id, 0);
    GdkMemoryFormat f = B(b)->format;
    gboolean opaque = f == GDK_MEMORY_R8G8B8 || f == GDK_MEMORY_B8G8R8 || f == GDK_MEMORY_R16G16B16 ||
                      f == GDK_MEMORY_R16G16B16_FLOAT || f == GDK_MEMORY_R32G32B32_FLOAT ||
                      (f >= GDK_MEMORY_B8G8R8X8 && f <= GDK_MEMORY_X8B8G8R8);
    gboolean plain = f == GDK_MEMORY_B8G8R8A8 || f == GDK_MEMORY_A8R8G8B8 || f == GDK_MEMORY_R8G8B8A8 ||
                     f == GDK_MEMORY_A8B8G8R8 || f == GDK_MEMORY_R16G16B16A16 || f == GDK_MEMORY_R16G16B16A16_FLOAT ||
                     f == GDK_MEMORY_R32G32B32A32_FLOAT;
    cairo_surface_t *s;
    if (glCheckFramebufferStatus(GL_READ_FRAMEBUFFER) == GL_FRAMEBUFFER_COMPLETE) {
        s = read_back(B(b)->width, B(b)->height, FALSE, opaque, !plain);
    } else {
        g_warning("A texture of this kind can't be read back.");
        s = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, B(b)->width, B(b)->height);
    }
    glBindFramebuffer(GL_READ_FRAMEBUFFER, bound);
    glDeleteFramebuffers(1, &frame);
    if (was) {
        gdk_gl_context_make_current(was);
        g_object_unref(was);
    }
    GdkTexture *t = g_object_new(GDK_TYPE_GL_TEXTURE, "width", B(b)->width, "height", B(b)->height, NULL);
    GDK_TEXTURE_P(t)->surface = s;
    GDK_GL_TEXTURE_P(t)->gone = gone, GDK_GL_TEXTURE_P(t)->data = data;
    return t;
}
GdkTexture *gdk_gl_texture_new(GdkGLContext *c, guint id, int w, int h, GDestroyNotify gone, gpointer data) {
    GdkGLTextureBuilder *b = gdk_gl_texture_builder_new();
    gdk_gl_texture_builder_set_context(b, c);
    gdk_gl_texture_builder_set_id(b, id);
    gdk_gl_texture_builder_set_width(b, w);
    gdk_gl_texture_builder_set_height(b, h);
    GdkTexture *t = gdk_gl_texture_builder_build(b, gone, data);
    g_object_unref(b);
    return t;
}

/* ---- An area in a window ---- */

static GdkGLContext *area_create(GtkGLArea *a) {
    GError *error = NULL;
    GtkNative *n = gtk_widget_get_native(GTK_WIDGET(a));
    GdkGLContext *c = n ? gdk_surface_create_gl_context(gtk_native_get_surface(n), &error) : NULL;
    if (c) {
        gdk_gl_context_set_allowed_apis(c, A(a)->allowed_apis);
        gdk_gl_context_set_required_version(c, A(a)->major, A(a)->minor);
        gdk_gl_context_realize(c, &error);
    }
    if (error) {
        gtk_gl_area_set_error(a, error);
        g_error_free(error);
        g_clear_object(&c);
    }
    return c;
}
static void area_resize(GtkGLArea *a, int w, int h) {
    glViewport(0, 0, w, h);
}
static void area_realize(GtkWidget *w) {
    GtkGLArea *a = GTK_GL_AREA(w);
    GTK_WIDGET_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->realize(w);
    gtk_gl_area_set_error(a, NULL);
    GdkGLContext *c = NULL;
    g_signal_emit_by_name(a, "create-context", &c);
    if (!c && !A(a)->error) {
        GError *e = g_error_new(GDK_GL_ERROR, GDK_GL_ERROR_NOT_AVAILABLE, "OpenGL context creation failed");
        gtk_gl_area_set_error(a, e);
        g_error_free(e);
    }
    A(a)->context = c;
    A(a)->resized = A(a)->wanted = TRUE;
    g_object_notify(G_OBJECT(a), "context");
    if (c)
        g_object_notify(G_OBJECT(a), "api");
}
static void drop_buffers(GtkGLArea *a) {
    GtkGLAreaFields *f = A(a);
    if (f->frame)
        glDeleteFramebuffers(1, &f->frame);
    if (f->texture)
        glDeleteTextures(1, &f->texture);
    if (f->depth)
        glDeleteRenderbuffers(1, &f->depth);
    f->frame = f->texture = f->depth = 0;
    f->wide = f->high = 0;
}
static void area_unrealize(GtkWidget *w) {
    GtkGLArea *a = GTK_GL_AREA(w);
    if (A(a)->context) {
        gdk_gl_context_make_current(A(a)->context);
        drop_buffers(a);
        if (gdk_gl_context_get_current() == A(a)->context)
            gdk_gl_context_clear_current();
        g_clear_object(&A(a)->context);
        g_object_notify(G_OBJECT(a), "context");
    }
    g_clear_object(&A(a)->shown);
    gtk_gl_area_set_error(a, NULL);
    GTK_WIDGET_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->unrealize(w);
}
static void area_allocate(GtkWidget *w, int width, int height, int baseline) {
    A(w)->resized = TRUE;
}
void gtk_gl_area_attach_buffers(GtkGLArea *a) {
    GtkGLAreaFields *f = A(a);
    if (!f->context)
        return;
    int scale = gtk_widget_get_scale_factor(GTK_WIDGET(a));
    int w = MAX(1, gtk_widget_get_width(GTK_WIDGET(a)) * scale), h = MAX(1, gtk_widget_get_height(GTK_WIDGET(a)) * scale);
    gboolean deep = f->has_depth_buffer || f->has_stencil_buffer;
    gdk_gl_context_make_current(f->context);
    if (f->wide != w || f->high != h || !f->frame || deep != !!f->depth) {
        drop_buffers(a);
        f->wide = w, f->high = h;
        glGenFramebuffers(1, &f->frame);
        glGenTextures(1, &f->texture);
        glBindTexture(GL_TEXTURE_2D, f->texture);
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
        glTexImage2D(GL_TEXTURE_2D, 0, gdk_gl_context_is_legacy(f->context) ? GL_RGBA : GL_RGBA8, w, h, 0, GL_RGBA,
                     GL_UNSIGNED_BYTE, NULL);
        glBindTexture(GL_TEXTURE_2D, 0);
        if (deep) {
            glGenRenderbuffers(1, &f->depth);
            glBindRenderbuffer(GL_RENDERBUFFER, f->depth);
            glRenderbufferStorage(GL_RENDERBUFFER, f->has_stencil_buffer ? GL_DEPTH24_STENCIL8 : GL_DEPTH_COMPONENT24, w, h);
        }
        glBindFramebuffer(GL_FRAMEBUFFER, f->frame);
        glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, f->texture, 0);
        if (deep)
            glFramebufferRenderbuffer(GL_FRAMEBUFFER, GL_DEPTH_ATTACHMENT, GL_RENDERBUFFER, f->depth);
        if (f->has_stencil_buffer)
            glFramebufferRenderbuffer(GL_FRAMEBUFFER, GL_STENCIL_ATTACHMENT, GL_RENDERBUFFER, f->depth);
    }
    glBindFramebuffer(GL_FRAMEBUFFER, f->frame);
}
static void area_snapshot(GtkWidget *w, GtkSnapshot *s) {
    GtkGLArea *a = GTK_GL_AREA(w);
    GtkGLAreaFields *f = A(a);
    int width = gtk_widget_get_width(w), height = gtk_widget_get_height(w);
    if (f->error) {
        PangoLayout *l = gtk_widget_create_pango_layout(w, f->error->message);
        int lw, lh;
        pango_layout_set_width(l, width * PANGO_SCALE);
        pango_layout_set_alignment(l, PANGO_ALIGN_CENTER);
        pango_layout_get_pixel_size(l, &lw, &lh);
        GdkRGBA c;
        gtk_widget_get_color(w, &c);
        gtk_snapshot_save(s);
        gtk_snapshot_translate(s, &GRAPHENE_POINT_INIT(0, (height - lh) / 2));
        gtk_snapshot_append_layout(s, l, &c);
        gtk_snapshot_restore(s);
        g_object_unref(l);
        return;
    }
    if (!f->context || !width || !height)
        return;
    if (f->wanted || f->auto_render || f->resized || !f->shown) {
        gboolean done;
        gtk_gl_area_attach_buffers(a);
        if (f->has_depth_buffer)
            glEnable(GL_DEPTH_TEST);
        else
            glDisable(GL_DEPTH_TEST);
        if (f->resized) {
            f->resized = FALSE;
            g_signal_emit_by_name(a, "resize", f->wide, f->high);
        }
        f->wanted = FALSE;
        g_signal_emit_by_name(a, "render", f->context, &done);
        /* It may have used others. */
        gdk_gl_context_make_current(f->context);
        glBindFramebuffer(GL_FRAMEBUFFER, f->frame);
        g_clear_object(&f->shown);
        f->shown = kg_texture_of(read_back(f->wide, f->high, TRUE, FALSE, TRUE));
    }
    gtk_snapshot_append_texture(s, f->shown, &GRAPHENE_RECT_INIT(0, 0, width, height));
}
void gtk_gl_area__class_init(GtkGLAreaClass *o) {
    GtkWidgetClass *c = GTK_WIDGET_CLASS(o);
    c->realize = area_realize;
    c->unrealize = area_unrealize;
    c->size_allocate = area_allocate;
    c->snapshot = area_snapshot;
    o->create_context = area_create;
    o->resize = area_resize;
}
void gtk_gl_area__changed(GtkGLArea *a, int prop) {
    if (prop == P_GTK_GL_AREA_USE_ES)
        gtk_gl_area_set_allowed_apis(a, A(a)->use_es ? GDK_GL_API_GLES : GDK_GL_API_GL);
    else if (prop == P_GTK_GL_AREA_HAS_DEPTH_BUFFER || prop == P_GTK_GL_AREA_HAS_STENCIL_BUFFER)
        gtk_gl_area_queue_render(a);
}
GdkGLAPI gtk_gl_area_get_api(GtkGLArea *a) {
    return A(a)->context ? gdk_gl_context_get_api(A(a)->context) : 0;
}
void gtk_gl_area_queue_render(GtkGLArea *a) {
    A(a)->wanted = TRUE;
    gtk_widget_queue_draw(GTK_WIDGET(a));
}
void gtk_gl_area_make_current(GtkGLArea *a) {
    if (A(a)->context)
        gdk_gl_context_make_current(A(a)->context);
}
void gtk_gl_area_set_required_version(GtkGLArea *a, int major, int minor) {
    A(a)->major = major, A(a)->minor = minor;
}
void gtk_gl_area_get_required_version(GtkGLArea *a, int *major, int *minor) {
    if (major)
        *major = A(a)->major;
    if (minor)
        *minor = A(a)->minor;
}
void gtk_gl_area_set_error(GtkGLArea *a, const GError *e) {
    g_clear_error(&A(a)->error);
    if (e)
        A(a)->error = g_error_copy(e);
}
GError *gtk_gl_area_get_error(GtkGLArea *a) {
    return A(a)->error;
}

/* ---- Shaders for parts of a window ---- */

typedef struct {
    char *name;
    GskGLUniformType type;
    int at;
} Uniform;
static const struct {
    const char *name;
    int size;
} types[] = {{"", 0}, {"float", 4}, {"int", 4}, {"uint", 4}, {"bool", 4}, {"vec2", 8}, {"vec3", 12}, {"vec4", 16}};

static void uniform_free(gpointer data) {
    Uniform *u = data;
    g_free(u->name);
    g_free(u);
}
static void scan(GskGLShader *s) {
    S(s)->all = g_ptr_array_new_with_free_func(uniform_free);
    gsize n;
    const char *text = g_bytes_get_data(S(s)->source, &n);
    char *copy = g_strndup(text, n);
    GRegex *notes = g_regex_new("//[^\\n]*|/\\*.*?\\*/", G_REGEX_DOTALL, 0, NULL);
    GRegex *line = g_regex_new("\\buniform\\s+(?:(?:lowp|mediump|highp)\\s+)?(\\w+)\\s+(\\w+)[^;]*;", 0, 0, NULL);
    char *bare = g_regex_replace_literal(notes, copy, -1, 0, " ", 0, NULL);
    GMatchInfo *m;
    g_regex_match(line, bare, 0, &m);
    for (; g_match_info_matches(m); g_match_info_next(m, NULL)) {
        char *type = g_match_info_fetch(m, 1), *name = g_match_info_fetch(m, 2);
        if (!strcmp(type, "sampler2D")) {
            if (g_str_has_prefix(name, "u_texture"))
                S(s)->textures = MAX(S(s)->textures, atoi(name + 9));
        } else {
            for (guint i = 1; i < G_N_ELEMENTS(types); i++)
                if (!strcmp(type, types[i].name)) {
                    Uniform *u = g_new(Uniform, 1);
                    *u = (Uniform) {g_strdup(name), i, S(s)->size};
                    S(s)->size += types[i].size;
                    g_ptr_array_add(S(s)->all, u);
                }
        }
        g_free(type);
        g_free(name);
    }
    g_match_info_free(m);
    g_regex_unref(notes);
    g_regex_unref(line);
    g_free(bare);
    g_free(copy);
}
void gsk_gl_shader__finalize(GskGLShader *s) {
    if (S(s)->all)
        g_ptr_array_unref(S(s)->all);
    g_clear_error(&S(s)->wrong);
}
GskGLShader *gsk_gl_shader_new_from_bytes(GBytes *b) {
    GskGLShader *s = g_object_new(GSK_TYPE_GL_SHADER, "source", b, NULL);
    scan(s);
    return s;
}
GskGLShader *gsk_gl_shader_new_from_resource(const char *path) {
    GBytes *b = g_resources_lookup_data(path, 0, NULL);
    g_return_val_if_fail(b, NULL);
    GskGLShader *s = g_object_new(GSK_TYPE_GL_SHADER, "source", b, "resource", path, NULL);
    scan(s);
    g_bytes_unref(b);
    return s;
}
int gsk_gl_shader_get_n_textures(GskGLShader *s) {
    return S(s)->textures;
}
int gsk_gl_shader_get_n_uniforms(GskGLShader *s) {
    return S(s)->all->len;
}
gsize gsk_gl_shader_get_args_size(GskGLShader *s) {
    return S(s)->size;
}
static const Uniform *at(GskGLShader *s, int i) {
    g_return_val_if_fail(i >= 0 && i < (int) S(s)->all->len, NULL);
    return S(s)->all->pdata[i];
}
const char *gsk_gl_shader_get_uniform_name(GskGLShader *s, int i) {
    return at(s, i)->name;
}
GskGLUniformType gsk_gl_shader_get_uniform_type(GskGLShader *s, int i) {
    return at(s, i)->type;
}
int gsk_gl_shader_get_uniform_offset(GskGLShader *s, int i) {
    return at(s, i)->at;
}
int gsk_gl_shader_find_uniform_by_name(GskGLShader *s, const char *name) {
    for (guint i = 0; i < S(s)->all->len; i++)
        if (!strcmp(at(s, i)->name, name))
            return i;
    return -1;
}
static void take(GskGLShader *s, GBytes *args, int i, gpointer out) {
    const Uniform *u = at(s, i);
    memcpy(out, (const char *) g_bytes_get_data(args, NULL) + u->at, types[u->type].size);
}
#define TAKE(name, type) \
    type gsk_gl_shader_get_arg_##name(GskGLShader *s, GBytes *args, int i) { \
        type v; \
        take(s, args, i, &v); \
        return v; \
    }
TAKE(float, float)
TAKE(int, gint32)
TAKE(uint, guint32)
TAKE(bool, gboolean)
#define PUT(name, type) \
    void gsk_shader_args_builder_set_##name(GskShaderArgsBuilder *b, int i, type v) { \
        memcpy(b->data + at(b->shader, i)->at, &v, sizeof v); \
    }
struct _GskShaderArgsBuilder {
    int refs;
    GskGLShader *shader;
    guchar *data;
};
PUT(float, float)
PUT(int, gint32)
PUT(uint, guint32)
PUT(bool, gboolean)
#define VEC(n) \
    void gsk_gl_shader_get_arg_vec##n(GskGLShader *s, GBytes *args, int i, graphene_vec##n##_t *out) { \
        float v[n]; \
        take(s, args, i, v); \
        graphene_vec##n##_init_from_float(out, v); \
    } \
    void gsk_shader_args_builder_set_vec##n(GskShaderArgsBuilder *b, int i, const graphene_vec##n##_t *in) { \
        float v[n]; \
        graphene_vec##n##_to_float(in, v); \
        memcpy(b->data + at(b->shader, i)->at, v, sizeof v); \
    }
VEC(2)
VEC(3)
VEC(4)
GskShaderArgsBuilder *gsk_shader_args_builder_new(GskGLShader *s, GBytes *first) {
    GskShaderArgsBuilder *b = g_new0(GskShaderArgsBuilder, 1);
    b->refs = 1;
    b->shader = g_object_ref(s);
    b->data = g_malloc0(S(s)->size + 1);
    if (first && g_bytes_get_size(first) == (gsize) S(s)->size && S(s)->size)
        memcpy(b->data, g_bytes_get_data(first, NULL), S(s)->size);
    return b;
}
GskShaderArgsBuilder *gsk_shader_args_builder_ref(GskShaderArgsBuilder *b) {
    b->refs++;
    return b;
}
void gsk_shader_args_builder_unref(GskShaderArgsBuilder *b) {
    if (--b->refs)
        return;
    g_object_unref(b->shader);
    g_free(b->data);
    g_free(b);
}
GBytes *gsk_shader_args_builder_to_args(GskShaderArgsBuilder *b) {
    return g_bytes_new(b->data, S(b->shader)->size);
}
GBytes *gsk_shader_args_builder_free_to_args(GskShaderArgsBuilder *b) {
    GBytes *args = gsk_shader_args_builder_to_args(b);
    gsk_shader_args_builder_unref(b);
    return args;
}
GBytes *gsk_gl_shader_format_args_va(GskGLShader *s, va_list v) {
    GskShaderArgsBuilder *b = gsk_shader_args_builder_new(s, NULL);
    const char *name;
    while ((name = va_arg(v, const char *))) {
        int i = gsk_gl_shader_find_uniform_by_name(s, name);
        if (i < 0) {
            g_critical("No uniform named '%s' in the shader", name);
            break;
        }
        switch (at(s, i)->type) {
        case GSK_GL_UNIFORM_TYPE_FLOAT: gsk_shader_args_builder_set_float(b, i, va_arg(v, double)); break;
        case GSK_GL_UNIFORM_TYPE_INT: gsk_shader_args_builder_set_int(b, i, va_arg(v, int)); break;
        case GSK_GL_UNIFORM_TYPE_UINT: gsk_shader_args_builder_set_uint(b, i, va_arg(v, guint)); break;
        case GSK_GL_UNIFORM_TYPE_BOOL: gsk_shader_args_builder_set_bool(b, i, va_arg(v, gboolean)); break;
        case GSK_GL_UNIFORM_TYPE_VEC2: gsk_shader_args_builder_set_vec2(b, i, va_arg(v, const graphene_vec2_t *)); break;
        case GSK_GL_UNIFORM_TYPE_VEC3: gsk_shader_args_builder_set_vec3(b, i, va_arg(v, const graphene_vec3_t *)); break;
        case GSK_GL_UNIFORM_TYPE_VEC4: gsk_shader_args_builder_set_vec4(b, i, va_arg(v, const graphene_vec4_t *)); break;
        default: break;
        }
    }
    return gsk_shader_args_builder_free_to_args(b);
}
GBytes *gsk_gl_shader_format_args(GskGLShader *s, ...) {
    va_list v;
    va_start(v, s);
    GBytes *b = gsk_gl_shader_format_args_va(s, v);
    va_end(v);
    return b;
}

/* All shaders share one context. */
static GdkGLContext *painter(GError **error) {
    static GdkGLContext *c;
    if (!c && (c = gdk_display_create_gl_context(gdk_display_get_default(), error)) && !gdk_gl_context_realize(c, error))
        g_clear_object(&c);
    if (c)
        gdk_gl_context_make_current(c);
    return c;
}
static GLuint compile(GLenum kind, const char *head, const char *text, gssize n, const char *tail, GError **error) {
    const char *parts[] = {head, text, tail};
    GLint sizes[] = {-1, n, -1}, good, length;
    GLuint s = glCreateShader(kind);
    glShaderSource(s, 3, parts, sizes);
    glCompileShader(s);
    glGetShaderiv(s, GL_COMPILE_STATUS, &good);
    if (good)
        return s;
    glGetShaderiv(s, GL_INFO_LOG_LENGTH, &length);
    char *why = g_malloc0(length + 1);
    glGetShaderInfoLog(s, length, NULL, why);
    g_set_error(error, GDK_GL_ERROR, GDK_GL_ERROR_COMPILATION_FAILED, "Compilation failure in shader.\nError Message: %s", why);
    g_free(why);
    glDeleteShader(s);
    return 0;
}
static gboolean link_up(GskGLShader *s, GError **error) {
    const char *head = epoxy_is_desktop_gl() ? "#version 150\n#define GSK_GL3 1\n"
                                             : "#version 300 es\n#define GSK_GLES 1\n#define GSK_GLES3 1\nprecision highp float;\n";
    char *top = g_strconcat(head,
                            "uniform vec2 kg_size;\nin vec2 kg_uv;\nout vec4 kg_color;\n"
                            "vec4 GskTexture(sampler2D s, vec2 at) { return texture(s, at); }\n#line 1\n",
                            NULL);
    char *corner = g_strconcat(head, "in vec2 kg_at;\nout vec2 kg_uv;\n", NULL);
    gsize n;
    const char *text = g_bytes_get_data(S(s)->source, &n);
    GLuint v = compile(GL_VERTEX_SHADER, corner, "", 0,
                       "void main() { gl_Position = vec4(kg_at * 2.0 - 1.0, 0.0, 1.0); kg_uv = kg_at; }\n", error);
    GLuint f = v ? compile(GL_FRAGMENT_SHADER, top, text, n,
                           "\nvoid main() { vec4 c; mainImage(c, kg_uv * kg_size, kg_size, kg_uv); kg_color = c; }\n", error)
                 : 0;
    g_free(top);
    g_free(corner);
    if (f) {
        GLint good;
        S(s)->program = glCreateProgram();
        glAttachShader(S(s)->program, v);
        glAttachShader(S(s)->program, f);
        glBindAttribLocation(S(s)->program, 0, "kg_at");
        glLinkProgram(S(s)->program);
        glGetProgramiv(S(s)->program, GL_LINK_STATUS, &good);
        if (!good) {
            g_set_error(error, GDK_GL_ERROR, GDK_GL_ERROR_LINK_FAILED, "Linking failure in shader");
            glDeleteProgram(S(s)->program);
            S(s)->program = 0;
        }
        glDeleteShader(f);
    }
    if (v)
        glDeleteShader(v);
    return S(s)->program != 0;
}
gboolean gsk_gl_shader_compile(GskGLShader *s, GskRenderer *r, GError **error) {
    GdkGLContext *was = gdk_gl_context_get_current();
    if (was)
        g_object_ref(was);
    if (!S(s)->program && !S(s)->wrong && painter(&S(s)->wrong))
        link_up(s, &S(s)->wrong);
    if (was) {
        gdk_gl_context_make_current(was);
        g_object_unref(was);
    }
    if (S(s)->wrong && error)
        *error = g_error_copy(S(s)->wrong);
    return S(s)->program != 0;
}
/* What a shader makes of pictures, or nothing if it can't */
cairo_surface_t *kg_shader_draw(GskGLShader *s, GBytes *args, int w, int h, float across, float down, cairo_surface_t **in,
                                int count) {
    if (!gsk_gl_shader_compile(s, NULL, NULL))
        return NULL;
    GdkGLContext *was = gdk_gl_context_get_current();
    if (was)
        g_object_ref(was);
    painter(NULL);
    static GLuint corners, order;
    if (!corners) {
        static const float at[] = {0, 0, 1, 0, 0, 1, 1, 1};
        glGenVertexArrays(1, &order);
        glBindVertexArray(order);
        glGenBuffers(1, &corners);
        glBindBuffer(GL_ARRAY_BUFFER, corners);
        glBufferData(GL_ARRAY_BUFFER, sizeof at, at, GL_STATIC_DRAW);
        glEnableVertexAttribArray(0);
        glVertexAttribPointer(0, 2, GL_FLOAT, GL_FALSE, 0, NULL);
    }
    GLuint frame, out, pictures[4] = {0};
    glGenFramebuffers(1, &frame);
    glGenTextures(1, &out);
    glActiveTexture(GL_TEXTURE0);
    glBindTexture(GL_TEXTURE_2D, out);
    glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, w, h, 0, GL_RGBA, GL_UNSIGNED_BYTE, NULL);
    glBindFramebuffer(GL_FRAMEBUFFER, frame);
    glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, out, 0);
    glViewport(0, 0, w, h);
    glClearColor(0, 0, 0, 0);
    glClear(GL_COLOR_BUFFER_BIT);
    glUseProgram(S(s)->program);
    glUniform2f(glGetUniformLocation(S(s)->program, "kg_size"), across, down);
    count = MIN(count, 4);
    glGenTextures(4, pictures);
    for (int i = 0; i < count; i++) {
        char name[16];
        g_snprintf(name, sizeof name, "u_texture%d", i + 1);
        int iw = cairo_image_surface_get_width(in[i]), ih = cairo_image_surface_get_height(in[i]);
        const guint32 *from = (const guint32 *) cairo_image_surface_get_data(in[i]);
        guchar *rgba = g_malloc((gsize) iw * ih * 4);
        for (int p = 0; p < iw * ih; p++) {
            rgba[4 * p] = from[p] >> 16, rgba[4 * p + 1] = from[p] >> 8, rgba[4 * p + 2] = from[p];
            rgba[4 * p + 3] = from[p] >> 24;
        }
        glActiveTexture(GL_TEXTURE0 + i);
        glBindTexture(GL_TEXTURE_2D, pictures[i]);
        glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, iw, ih, 0, GL_RGBA, GL_UNSIGNED_BYTE, rgba);
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
        glUniform1i(glGetUniformLocation(S(s)->program, name), i);
        g_free(rgba);
    }
    const char *data = args ? g_bytes_get_data(args, NULL) : NULL;
    for (guint i = 0; data && i < S(s)->all->len; i++) {
        const Uniform *u = at(s, i);
        GLint to = glGetUniformLocation(S(s)->program, u->name);
        float v[4];
        gint32 n;
        memcpy(v, data + u->at, types[u->type].size);
        memcpy(&n, data + u->at, 4);
        switch (u->type) {
        case GSK_GL_UNIFORM_TYPE_FLOAT: glUniform1f(to, v[0]); break;
        case GSK_GL_UNIFORM_TYPE_UINT: glUniform1ui(to, n); break;
        case GSK_GL_UNIFORM_TYPE_VEC2: glUniform2fv(to, 1, v); break;
        case GSK_GL_UNIFORM_TYPE_VEC3: glUniform3fv(to, 1, v); break;
        case GSK_GL_UNIFORM_TYPE_VEC4: glUniform4fv(to, 1, v); break;
        default: glUniform1i(to, n);
        }
    }
    glBindVertexArray(order);
    glDrawArrays(GL_TRIANGLE_STRIP, 0, 4);
    cairo_surface_t *made = read_back(w, h, FALSE, FALSE, TRUE);
    glDeleteFramebuffers(1, &frame);
    glDeleteTextures(1, &out);
    glDeleteTextures(4, pictures);
    if (was) {
        gdk_gl_context_make_current(was);
        g_object_unref(was);
    }
    return made;
}
