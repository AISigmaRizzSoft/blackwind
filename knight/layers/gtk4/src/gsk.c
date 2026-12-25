/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* What widgets draw by themselves: transforms, render nodes and GtkSnapshot.
 * Everything ends up in pictures that cairo makes. */
#include "internal.h"
#include <math.h>
#include <pango/pangocairo.h>
#include <string.h>

/* ---- GskTransform. NULL is the one that does nothing. ---- */

struct _GskTransform {
    int refs;
    GskTransformCategory category;
    graphene_matrix_t m;
};

GskTransform *gsk_transform_new(void) {
    return NULL;
}
GskTransform *gsk_transform_ref(GskTransform *t) {
    if (t)
        t->refs++;
    return t;
}
void gsk_transform_unref(GskTransform *t) {
    if (t && !--t->refs)
        g_free(t);
}
/* What m does happens before what next does. */
static GskTransform *before(GskTransform *next, const graphene_matrix_t *m, GskTransformCategory c) {
    GskTransform *t = g_new0(GskTransform, 1);
    t->refs = 1;
    t->category = next ? MIN(c, next->category) : c;
    if (next)
        graphene_matrix_multiply(m, &next->m, &t->m);
    else
        t->m = *m;
    gsk_transform_unref(next);
    return t;
}
GskTransform *gsk_transform_matrix(GskTransform *next, const graphene_matrix_t *m) {
    double a[6];
    GskTransformCategory c = GSK_TRANSFORM_CATEGORY_ANY;
    if (graphene_matrix_is_identity(m))
        return next;
    if (graphene_matrix_to_2d(m, &a[0], &a[1], &a[2], &a[3], &a[4], &a[5]))
        c = a[1] || a[2]                 ? GSK_TRANSFORM_CATEGORY_2D
            : a[0] != 1 || a[3] != 1 ? GSK_TRANSFORM_CATEGORY_2D_AFFINE
                                         : GSK_TRANSFORM_CATEGORY_2D_TRANSLATE;
    return before(next, m, c);
}
GskTransform *gsk_transform_transform(GskTransform *next, GskTransform *other) {
    return other ? before(next, &other->m, other->category) : next;
}
GskTransform *gsk_transform_translate_3d(GskTransform *next, const graphene_point3d_t *p) {
    graphene_matrix_t m;
    if (!p->x && !p->y && !p->z)
        return next;
    graphene_matrix_init_translate(&m, p);
    return before(next, &m, p->z ? GSK_TRANSFORM_CATEGORY_3D : GSK_TRANSFORM_CATEGORY_2D_TRANSLATE);
}
GskTransform *gsk_transform_translate(GskTransform *next, const graphene_point_t *p) {
    return gsk_transform_translate_3d(next, &GRAPHENE_POINT3D_INIT(p->x, p->y, 0));
}
GskTransform *gsk_transform_scale_3d(GskTransform *next, float x, float y, float z) {
    graphene_matrix_t m;
    if (x == 1 && y == 1 && z == 1)
        return next;
    graphene_matrix_init_scale(&m, x, y, z);
    return before(next, &m, z == 1 ? GSK_TRANSFORM_CATEGORY_2D_AFFINE : GSK_TRANSFORM_CATEGORY_3D);
}
GskTransform *gsk_transform_scale(GskTransform *next, float x, float y) {
    return gsk_transform_scale_3d(next, x, y, 1);
}
GskTransform *gsk_transform_skew(GskTransform *next, float x, float y) {
    graphene_matrix_t m;
    graphene_matrix_init_skew(&m, x * G_PI / 180, y * G_PI / 180);
    return before(next, &m, GSK_TRANSFORM_CATEGORY_2D);
}
GskTransform *gsk_transform_rotate(GskTransform *next, float angle) {
    graphene_matrix_t m;
    if (fmodf(angle, 360) == 0)
        return next;
    double a = angle * G_PI / 180, s = sin(a), c = cos(a);
    graphene_matrix_init_from_2d(&m, c, s, -s, c, 0, 0);
    return before(next, &m, GSK_TRANSFORM_CATEGORY_2D);
}
GskTransform *gsk_transform_rotate_3d(GskTransform *next, float angle, const graphene_vec3_t *axis) {
    graphene_matrix_t m;
    graphene_matrix_init_rotate(&m, angle, axis);
    return before(next, &m, GSK_TRANSFORM_CATEGORY_3D);
}
GskTransform *gsk_transform_perspective(GskTransform *next, float depth) {
    float v[16] = {1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, depth ? -1 / depth : 0, 0, 0, 0, 1};
    graphene_matrix_t m;
    graphene_matrix_init_from_float(&m, v);
    return before(next, &m, GSK_TRANSFORM_CATEGORY_ANY);
}
GskTransform *gsk_transform_invert(GskTransform *t) {
    graphene_matrix_t m;
    if (!t)
        return NULL;
    gboolean ok = graphene_matrix_inverse(&t->m, &m);
    GskTransformCategory c = t->category;
    gsk_transform_unref(t);
    return ok ? before(NULL, &m, c) : NULL;
}
GskTransformCategory gsk_transform_get_category(GskTransform *t) {
    return t ? t->category : GSK_TRANSFORM_CATEGORY_IDENTITY;
}
void gsk_transform_to_matrix(GskTransform *t, graphene_matrix_t *m) {
    if (t)
        *m = t->m;
    else
        graphene_matrix_init_identity(m);
}
void gsk_transform_to_2d(GskTransform *t, float *xx, float *yx, float *xy, float *yy, float *dx, float *dy) {
    graphene_matrix_t m;
    gsk_transform_to_matrix(t, &m);
    *xx = graphene_matrix_get_value(&m, 0, 0);
    *yx = graphene_matrix_get_value(&m, 0, 1);
    *xy = graphene_matrix_get_value(&m, 1, 0);
    *yy = graphene_matrix_get_value(&m, 1, 1);
    *dx = graphene_matrix_get_value(&m, 3, 0);
    *dy = graphene_matrix_get_value(&m, 3, 1);
}
/* As a move, a turn, a stretch and a skew, one after the other */
void gsk_transform_to_2d_components(GskTransform *t, float *skew_x, float *skew_y, float *sx, float *sy, float *angle,
                                    float *dx, float *dy) {
    float xx, yx, xy, yy;
    gsk_transform_to_2d(t, &xx, &yx, &xy, &yy, dx, dy);
    double a = atan2(yx, xx), c = cos(a), s = sin(a), u = c * xy + s * yy;
    *sx = hypot(xx, yx);
    *sy = -s * xy + c * yy;
    *skew_x = *sx > 0 ? atan(u / *sx) * 180 / G_PI : 0;
    *skew_y = 0;
    *angle = a * 180 / G_PI;
}
void gsk_transform_to_affine(GskTransform *t, float *sx, float *sy, float *dx, float *dy) {
    float a, b;
    gsk_transform_to_2d(t, sx, &a, &b, sy, dx, dy);
}
void gsk_transform_to_translate(GskTransform *t, float *dx, float *dy) {
    float a, b;
    gsk_transform_to_affine(t, &a, &b, dx, dy);
}
void gsk_transform_transform_bounds(GskTransform *t, const graphene_rect_t *r, graphene_rect_t *out) {
    if (t)
        graphene_matrix_transform_bounds(&t->m, r, out);
    else
        *out = *r;
}
void gsk_transform_transform_point(GskTransform *t, const graphene_point_t *p, graphene_point_t *out) {
    if (t)
        graphene_matrix_transform_point(&t->m, p, out);
    else
        *out = *p;
}
gboolean gsk_transform_equal(GskTransform *a, GskTransform *b) {
    return a == b || (a && b && graphene_matrix_near(&a->m, &b->m, 0.0001));
}
void gsk_transform_print(GskTransform *t, GString *s) {
    float v[6];
    gsk_transform_to_2d(t, &v[0], &v[1], &v[2], &v[3], &v[4], &v[5]);
    if (!t)
        g_string_append(s, "none");
    else if (t->category >= GSK_TRANSFORM_CATEGORY_2D_TRANSLATE)
        g_string_append_printf(s, "translate(%g, %g)", v[4], v[5]);
    else
        g_string_append_printf(s, "matrix(%g, %g, %g, %g, %g, %g)", v[0], v[1], v[2], v[3], v[4], v[5]);
}
char *gsk_transform_to_string(GskTransform *t) {
    GString *s = g_string_new(NULL);
    gsk_transform_print(t, s);
    return g_string_free(s, FALSE);
}
gboolean gsk_transform_parse(const char *s, GskTransform **out) {
    GskTransform *t = NULL;
    *out = NULL;
    s += strspn(s, " \n\t");
    if (!strcmp(s, "none") || !*s)
        return TRUE;
    /* The first one happens last. */
    while (*s) {
        size_t n = strspn(s, "abcdefghijklmnopqrstuvwxyz");
        char *name = g_strndup(s, n);
        double v[6] = {0};
        int count = 0;
        gboolean ok = s[n] == '(';
        s += n + ok;
        while (ok && count < 6 && *s && *s != ')') {
            char *end;
            v[count++] = g_ascii_strtod(s, &end);
            ok = end != s;
            s = end + strspn(end, " ,pxdeg");
        }
        ok = ok && *s == ')';
        if (ok && !strcmp(name, "translate"))
            t = gsk_transform_translate(t, &GRAPHENE_POINT_INIT(v[0], v[1]));
        else if (ok && !strcmp(name, "scale"))
            t = gsk_transform_scale(t, v[0], count > 1 ? v[1] : v[0]);
        else if (ok && !strcmp(name, "rotate"))
            t = gsk_transform_rotate(t, v[0]);
        else if (ok && !strcmp(name, "matrix")) {
            graphene_matrix_t m;
            graphene_matrix_init_from_2d(&m, v[0], v[1], v[2], v[3], v[4], v[5]);
            t = gsk_transform_matrix(t, &m);
        } else {
            ok = FALSE;
        }
        g_free(name);
        if (!ok) {
            gsk_transform_unref(t);
            return FALSE;
        }
        s += 1 + strspn(s + 1, " \n\t");
    }
    *out = t;
    return TRUE;
}

/* ---- GskRoundedRect ---- */

GskRoundedRect *gsk_rounded_rect_init(GskRoundedRect *r, const graphene_rect_t *b, const graphene_size_t *tl,
                                      const graphene_size_t *tr, const graphene_size_t *br, const graphene_size_t *bl) {
    graphene_size_t corners[4] = {*tl, *tr, *br, *bl};
    graphene_rect_normalize_r(b, &r->bounds);
    memcpy(r->corner, corners, sizeof corners);
    return gsk_rounded_rect_normalize(r);
}
GskRoundedRect *gsk_rounded_rect_init_copy(GskRoundedRect *r, const GskRoundedRect *from) {
    *r = *from;
    return r;
}
GskRoundedRect *gsk_rounded_rect_init_from_rect(GskRoundedRect *r, const graphene_rect_t *b, float radius) {
    graphene_size_t s = {radius, radius};
    return gsk_rounded_rect_init(r, b, &s, &s, &s, &s);
}
GskRoundedRect *gsk_rounded_rect_normalize(GskRoundedRect *r) {
    float f = 1, w = r->bounds.size.width, h = r->bounds.size.height;
    graphene_size_t *c = r->corner;
#define FIT(a, b, size) \
    if ((a) + (b) > (size)) \
        f = MIN(f, (size) / ((a) + (b)));
    FIT(c[0].width, c[1].width, w)
    FIT(c[3].width, c[2].width, w)
    FIT(c[0].height, c[3].height, h)
    FIT(c[1].height, c[2].height, h)
    for (int i = 0; i < 4; i++)
        c[i].width *= f, c[i].height *= f;
    return r;
}
GskRoundedRect *gsk_rounded_rect_offset(GskRoundedRect *r, float dx, float dy) {
    r->bounds.origin.x += dx;
    r->bounds.origin.y += dy;
    return r;
}
GskRoundedRect *gsk_rounded_rect_shrink(GskRoundedRect *r, float top, float right, float bottom, float left) {
    r->bounds.origin.x += left;
    r->bounds.origin.y += top;
    r->bounds.size.width = MAX(0, r->bounds.size.width - left - right);
    r->bounds.size.height = MAX(0, r->bounds.size.height - top - bottom);
    float dx[4] = {left, right, right, left}, dy[4] = {top, top, bottom, bottom};
    for (int i = 0; i < 4; i++) {
        graphene_size_t *c = &r->corner[i];
        c->width = c->width > 0 ? MAX(0, c->width - dx[i]) : 0;
        c->height = c->height > 0 ? MAX(0, c->height - dy[i]) : 0;
    }
    return r;
}
gboolean gsk_rounded_rect_is_rectilinear(const GskRoundedRect *r) {
    for (int i = 0; i < 4; i++)
        if (r->corner[i].width > 0 && r->corner[i].height > 0)
            return FALSE;
    return TRUE;
}
gboolean gsk_rounded_rect_contains_point(const GskRoundedRect *r, const graphene_point_t *p) {
    const graphene_rect_t *b = &r->bounds;
    if (!graphene_rect_contains_point(b, p))
        return FALSE;
    float x = p->x - b->origin.x, y = p->y - b->origin.y;
    for (int i = 0; i < 4; i++) {
        float cw = r->corner[i].width, ch = r->corner[i].height;
        float ex = i == 0 || i == 3 ? x : b->size.width - x, ey = i < 2 ? y : b->size.height - y;
        if (ex < cw && ey < ch && hypotf((cw - ex) / cw, (ch - ey) / ch) > 1)
            return FALSE;
    }
    return TRUE;
}
gboolean gsk_rounded_rect_contains_rect(const GskRoundedRect *r, const graphene_rect_t *o) {
    float x = o->origin.x, y = o->origin.y, w = o->size.width, h = o->size.height;
    return gsk_rounded_rect_contains_point(r, &GRAPHENE_POINT_INIT(x, y)) &&
           gsk_rounded_rect_contains_point(r, &GRAPHENE_POINT_INIT(x + w, y)) &&
           gsk_rounded_rect_contains_point(r, &GRAPHENE_POINT_INIT(x + w, y + h)) &&
           gsk_rounded_rect_contains_point(r, &GRAPHENE_POINT_INIT(x, y + h));
}
gboolean gsk_rounded_rect_intersects_rect(const GskRoundedRect *r, const graphene_rect_t *o) {
    return graphene_rect_intersection(&r->bounds, o, NULL);
}

static void rounded_path(cairo_t *c, const GskRoundedRect *r) {
    double x = r->bounds.origin.x, y = r->bounds.origin.y, w = r->bounds.size.width, h = r->bounds.size.height;
    const double k = 0.44771525016920655; /* from the corner to where the curve pulls */
    const graphene_size_t *a = r->corner;
    cairo_move_to(c, x + a[0].width, y);
    cairo_line_to(c, x + w - a[1].width, y);
    cairo_curve_to(c, x + w - a[1].width * k, y, x + w, y + a[1].height * k, x + w, y + a[1].height);
    cairo_line_to(c, x + w, y + h - a[2].height);
    cairo_curve_to(c, x + w, y + h - a[2].height * k, x + w - a[2].width * k, y + h, x + w - a[2].width, y + h);
    cairo_line_to(c, x + a[3].width, y + h);
    cairo_curve_to(c, x + a[3].width * k, y + h, x, y + h - a[3].height * k, x, y + h - a[3].height);
    cairo_line_to(c, x, y + a[0].height);
    cairo_curve_to(c, x, y + a[0].height * k, x + a[0].width * k, y, x + a[0].width, y);
    cairo_close_path(c);
}

/* ---- Nodes ---- */

struct _GskRenderNode {
    GTypeInstance instance;
    int refs;
    GskRenderNodeType type;
    graphene_rect_t bounds, inner;
    GskRenderNode **kids;
    guint count;
    GdkRGBA colors[4];
    float v[5], widths[4];
    int mode;
    GskRoundedRect outline;
    GskTransform *transform;
    cairo_surface_t *surface;
    GdkTexture *texture;
    GskColorStop *stops;
    gsize n_stops;
    graphene_point_t from, to;
    graphene_matrix_t matrix;
    graphene_vec4_t offset;
    GskShadow *shadows;
    PangoFont *font;
    PangoGlyphString *glyphs;
    char *message;
    GskPath *path;
    GskStroke *stroke;
    GskGLShader *shader;
    GBytes *args;
};

GType gsk_render_node_get_type(void) {
    static GType t;
    if (!t) {
        GTypeInfo info = {.class_size = sizeof(GTypeClass), .instance_size = sizeof(GskRenderNode)};
        t = kg_fundamental("GskRenderNode", &info, (gpointer) gsk_render_node_ref, (gpointer) gsk_render_node_unref, 0);
    }
    return t;
}
#define KIND(name, Name) \
    GType gsk_##name##_node_get_type(void) { \
        static GType t; \
        if (!t) \
            t = g_type_register_static_simple(GSK_TYPE_RENDER_NODE, "Gsk" #Name "Node", sizeof(GTypeClass), NULL, \
                                              sizeof(GskRenderNode), NULL, 0); \
        return t; \
    }
KIND(blend, Blend)
KIND(blur, Blur)
KIND(border, Border)
KIND(cairo, Cairo)
KIND(clip, Clip)
KIND(color_matrix, ColorMatrix)
KIND(color, Color)
KIND(conic_gradient, ConicGradient)
KIND(container, Container)
KIND(cross_fade, CrossFade)
KIND(debug, Debug)
KIND(fill, Fill)
KIND(gl_shader, GLShader)
KIND(inset_shadow, InsetShadow)
KIND(linear_gradient, LinearGradient)
KIND(mask, Mask)
KIND(opacity, Opacity)
KIND(outset_shadow, OutsetShadow)
KIND(radial_gradient, RadialGradient)
KIND(repeat, Repeat)
KIND(repeating_linear_gradient, RepeatingLinearGradient)
KIND(repeating_radial_gradient, RepeatingRadialGradient)
KIND(rounded_clip, RoundedClip)
KIND(shadow, Shadow)
KIND(stroke, Stroke)
KIND(subsurface, Subsurface)
KIND(text, Text)
KIND(texture, Texture)
KIND(texture_scale, TextureScale)
KIND(transform, Transform)

GskRenderNode *gsk_render_node_ref(GskRenderNode *n) {
    n->refs++;
    return n;
}
void gsk_render_node_unref(GskRenderNode *n) {
    if (!n || --n->refs)
        return;
    for (guint i = 0; i < n->count; i++)
        gsk_render_node_unref(n->kids[i]);
    g_free(n->kids);
    gsk_transform_unref(n->transform);
    g_clear_pointer(&n->surface, cairo_surface_destroy);
    g_clear_object(&n->texture);
    g_clear_object(&n->font);
    g_clear_pointer(&n->glyphs, pango_glyph_string_free);
    g_free(n->stops);
    g_free(n->shadows);
    g_free(n->message);
    g_clear_pointer(&n->path, gsk_path_unref);
    gsk_stroke_free(n->stroke);
    g_clear_object(&n->shader);
    g_clear_pointer(&n->args, g_bytes_unref);
    g_type_free_instance(&n->instance);
}
void gsk_render_node_get_bounds(GskRenderNode *n, graphene_rect_t *b) {
    *b = n->bounds;
}
GskRenderNodeType gsk_render_node_get_node_type(const GskRenderNode *n) {
    return n->type;
}
void gsk_value_set_render_node(GValue *v, GskRenderNode *n) {
    if (n)
        gsk_render_node_ref(n);
    gsk_value_take_render_node(v, n);
}
void gsk_value_take_render_node(GValue *v, GskRenderNode *n) {
    if (v->data[0].v_pointer)
        gsk_render_node_unref(v->data[0].v_pointer);
    v->data[0].v_pointer = n;
}
GskRenderNode *gsk_value_get_render_node(const GValue *v) {
    return v->data[0].v_pointer;
}
GskRenderNode *gsk_value_dup_render_node(const GValue *v) {
    return v->data[0].v_pointer ? gsk_render_node_ref(v->data[0].v_pointer) : NULL;
}
GBytes *gsk_render_node_serialize(GskRenderNode *n) {
    return g_bytes_new_static("", 0);
}

static GskRenderNode *new_node(GType t, GskRenderNodeType type, const graphene_rect_t *bounds) {
    GskRenderNode *n = (GskRenderNode *) g_type_create_instance(t);
    n->refs = 1;
    n->type = type;
    if (bounds)
        graphene_rect_normalize_r(bounds, &n->bounds);
    return n;
}
#define NEW(name, NAME, bounds) new_node(gsk_##name##_node_get_type(), GSK_##NAME##_NODE, bounds)

static GskRenderNode *with_child(GskRenderNode *n, GskRenderNode *child) {
    n->kids = g_renew(GskRenderNode *, n->kids, n->count + 1);
    n->kids[n->count++] = gsk_render_node_ref(child);
    return n;
}

GskRenderNode *gsk_color_node_new(const GdkRGBA *c, const graphene_rect_t *b) {
    GskRenderNode *n = NEW(color, COLOR, b);
    n->colors[0] = *c;
    return n;
}
GskRenderNode *gsk_container_node_new(GskRenderNode **kids, guint count) {
    GskRenderNode *n = NEW(container, CONTAINER, NULL);
    for (guint i = 0; i < count; i++) {
        with_child(n, kids[i]);
        if (i)
            graphene_rect_union(&n->bounds, &kids[i]->bounds, &n->bounds);
        else
            n->bounds = kids[i]->bounds;
    }
    return n;
}
GskRenderNode *gsk_cairo_node_new(const graphene_rect_t *b) {
    return NEW(cairo, CAIRO, b);
}
cairo_t *gsk_cairo_node_get_draw_context(GskRenderNode *n) {
    if (!n->surface) {
        cairo_rectangle_t r = {n->bounds.origin.x, n->bounds.origin.y, n->bounds.size.width, n->bounds.size.height};
        n->surface = cairo_recording_surface_create(CAIRO_CONTENT_COLOR_ALPHA, &r);
    }
    return cairo_create(n->surface);
}
cairo_surface_t *gsk_cairo_node_get_surface(GskRenderNode *n) {
    return n->surface;
}
GskRenderNode *gsk_texture_node_new(GdkTexture *t, const graphene_rect_t *b) {
    GskRenderNode *n = NEW(texture, TEXTURE, b);
    n->texture = g_object_ref(t);
    return n;
}
GskRenderNode *gsk_texture_scale_node_new(GdkTexture *t, const graphene_rect_t *b, GskScalingFilter f) {
    GskRenderNode *n = NEW(texture_scale, TEXTURE_SCALE, b);
    n->texture = g_object_ref(t);
    n->mode = f;
    return n;
}
static GskRenderNode *with_stops(GskRenderNode *n, const GskColorStop *stops, gsize count) {
    n->stops = g_memdup2(stops, sizeof *stops * count);
    n->n_stops = count;
    return n;
}
GskRenderNode *gsk_linear_gradient_node_new(const graphene_rect_t *b, const graphene_point_t *from,
                                            const graphene_point_t *to, const GskColorStop *stops, gsize count) {
    GskRenderNode *n = with_stops(NEW(linear_gradient, LINEAR_GRADIENT, b), stops, count);
    n->from = *from;
    n->to = *to;
    return n;
}
GskRenderNode *gsk_repeating_linear_gradient_node_new(const graphene_rect_t *b, const graphene_point_t *from,
                                                      const graphene_point_t *to, const GskColorStop *stops,
                                                      gsize count) {
    GskRenderNode *n = with_stops(NEW(repeating_linear_gradient, REPEATING_LINEAR_GRADIENT, b), stops, count);
    n->from = *from;
    n->to = *to;
    return n;
}
static GskRenderNode *radial(GskRenderNode *n, const graphene_point_t *center, float h, float v, float start, float end) {
    n->from = *center;
    n->v[0] = h, n->v[1] = v, n->v[2] = start, n->v[3] = end;
    return n;
}
GskRenderNode *gsk_radial_gradient_node_new(const graphene_rect_t *b, const graphene_point_t *center, float h, float v,
                                            float start, float end, const GskColorStop *stops, gsize count) {
    return radial(with_stops(NEW(radial_gradient, RADIAL_GRADIENT, b), stops, count), center, h, v, start, end);
}
GskRenderNode *gsk_repeating_radial_gradient_node_new(const graphene_rect_t *b, const graphene_point_t *center, float h,
                                                      float v, float start, float end, const GskColorStop *stops,
                                                      gsize count) {
    return radial(with_stops(NEW(repeating_radial_gradient, REPEATING_RADIAL_GRADIENT, b), stops, count), center, h, v,
                  start, end);
}
GskRenderNode *gsk_conic_gradient_node_new(const graphene_rect_t *b, const graphene_point_t *center, float rotation,
                                           const GskColorStop *stops, gsize count) {
    return radial(with_stops(NEW(conic_gradient, CONIC_GRADIENT, b), stops, count), center, rotation, 0, 0, 0);
}
GskRenderNode *gsk_border_node_new(const GskRoundedRect *o, const float widths[4], const GdkRGBA colors[4]) {
    GskRenderNode *n = NEW(border, BORDER, &o->bounds);
    n->outline = *o;
    memcpy(n->widths, widths, sizeof n->widths);
    memcpy(n->colors, colors, sizeof n->colors);
    return n;
}
static GskRenderNode *shadow(GskRenderNode *n, const GskRoundedRect *o, const GdkRGBA *c, float dx, float dy, float spread,
                             float blur) {
    n->outline = *o;
    n->colors[0] = *c;
    n->v[0] = dx, n->v[1] = dy, n->v[2] = spread, n->v[3] = blur;
    return n;
}
GskRenderNode *gsk_inset_shadow_node_new(const GskRoundedRect *o, const GdkRGBA *c, float dx, float dy, float spread,
                                         float blur) {
    return shadow(NEW(inset_shadow, INSET_SHADOW, &o->bounds), o, c, dx, dy, spread, blur);
}
GskRenderNode *gsk_outset_shadow_node_new(const GskRoundedRect *o, const GdkRGBA *c, float dx, float dy, float spread,
                                          float blur) {
    graphene_rect_t b = o->bounds;
    float out = MAX(0, spread + blur);
    graphene_rect_inset(&b, MIN(0, -out + dx), MIN(0, -out + dy));
    b.size.width += fabsf(dx);
    b.size.height += fabsf(dy);
    return shadow(NEW(outset_shadow, OUTSET_SHADOW, &b), o, c, dx, dy, spread, blur);
}
GskRenderNode *gsk_transform_node_new(GskRenderNode *child, GskTransform *t) {
    GskRenderNode *n = with_child(NEW(transform, TRANSFORM, NULL), child);
    n->transform = gsk_transform_ref(t);
    gsk_transform_transform_bounds(t, &child->bounds, &n->bounds);
    return n;
}
GskRenderNode *gsk_opacity_node_new(GskRenderNode *child, float o) {
    GskRenderNode *n = with_child(NEW(opacity, OPACITY, &child->bounds), child);
    n->v[0] = CLAMP(o, 0, 1);
    return n;
}
GskRenderNode *gsk_color_matrix_node_new(GskRenderNode *child, const graphene_matrix_t *m, const graphene_vec4_t *o) {
    GskRenderNode *n = with_child(NEW(color_matrix, COLOR_MATRIX, &child->bounds), child);
    n->matrix = *m;
    n->offset = *o;
    return n;
}
GskRenderNode *gsk_repeat_node_new(const graphene_rect_t *b, GskRenderNode *child, const graphene_rect_t *one) {
    GskRenderNode *n = with_child(NEW(repeat, REPEAT, b), child);
    n->inner = one ? *one : child->bounds;
    return n;
}
GskRenderNode *gsk_clip_node_new(GskRenderNode *child, const graphene_rect_t *clip) {
    GskRenderNode *n = with_child(NEW(clip, CLIP, NULL), child);
    graphene_rect_normalize_r(clip, &n->inner);
    if (!graphene_rect_intersection(&n->inner, &child->bounds, &n->bounds))
        n->bounds = *graphene_rect_zero();
    return n;
}
GskRenderNode *gsk_rounded_clip_node_new(GskRenderNode *child, const GskRoundedRect *clip) {
    GskRenderNode *n = with_child(NEW(rounded_clip, ROUNDED_CLIP, NULL), child);
    n->outline = *clip;
    if (!graphene_rect_intersection(&clip->bounds, &child->bounds, &n->bounds))
        n->bounds = *graphene_rect_zero();
    return n;
}
GskRenderNode *gsk_shadow_node_new(GskRenderNode *child, const GskShadow *s, gsize count) {
    GskRenderNode *n = with_child(NEW(shadow, SHADOW, &child->bounds), child);
    n->shadows = g_memdup2(s, sizeof *s * count);
    n->n_stops = count;
    for (gsize i = 0; i < count; i++) {
        graphene_rect_t b = child->bounds;
        graphene_rect_offset(&b, s[i].dx, s[i].dy);
        graphene_rect_union(&n->bounds, &b, &n->bounds);
    }
    return n;
}
static GskRenderNode *of_two(GskRenderNode *n, GskRenderNode *a, GskRenderNode *b) {
    graphene_rect_union(&a->bounds, &b->bounds, &n->bounds);
    return with_child(with_child(n, a), b);
}
GskRenderNode *gsk_blend_node_new(GskRenderNode *bottom, GskRenderNode *top, GskBlendMode mode) {
    GskRenderNode *n = of_two(NEW(blend, BLEND, NULL), bottom, top);
    n->mode = mode;
    return n;
}
GskRenderNode *gsk_cross_fade_node_new(GskRenderNode *start, GskRenderNode *end, float progress) {
    GskRenderNode *n = of_two(NEW(cross_fade, CROSS_FADE, NULL), start, end);
    n->v[0] = CLAMP(progress, 0, 1);
    return n;
}
GskRenderNode *gsk_gl_shader_node_new(GskGLShader *shader, const graphene_rect_t *b, GBytes *args, GskRenderNode **kids,
                                      guint count) {
    GskRenderNode *n = NEW(gl_shader, GL_SHADER, b);
    n->shader = g_object_ref(shader);
    n->args = g_bytes_ref(args);
    for (guint i = 0; i < count; i++)
        with_child(n, kids[i]);
    return n;
}
guint gsk_gl_shader_node_get_n_children(const GskRenderNode *n) {
    return n->count;
}
GskRenderNode *gsk_gl_shader_node_get_child(const GskRenderNode *n, guint i) {
    return n->kids[i];
}
GskGLShader *gsk_gl_shader_node_get_shader(const GskRenderNode *n) {
    return n->shader;
}
GBytes *gsk_gl_shader_node_get_args(const GskRenderNode *n) {
    return n->args;
}
GskRenderNode *gsk_mask_node_new(GskRenderNode *source, GskRenderNode *mask, GskMaskMode mode) {
    GskRenderNode *n = of_two(NEW(mask, MASK, NULL), source, mask);
    n->bounds = source->bounds;
    n->mode = mode;
    return n;
}
GskRenderNode *gsk_text_node_new(PangoFont *f, PangoGlyphString *g, const GdkRGBA *c, const graphene_point_t *at) {
    PangoRectangle ink;
    pango_glyph_string_extents(g, f, &ink, NULL);
    if (!ink.width || !ink.height)
        return NULL;
    pango_extents_to_pixels(&ink, NULL);
    GskRenderNode *n = NEW(text, TEXT, &GRAPHENE_RECT_INIT(at->x + ink.x - 1, at->y + ink.y - 1, ink.width + 2, ink.height + 2));
    n->font = g_object_ref(f);
    /* Not pango_glyph_string_copy: VTE makes these by hand, with no room noted, and Pango copies nothing then. */
    n->glyphs = pango_glyph_string_new();
    pango_glyph_string_set_size(n->glyphs, g->num_glyphs);
    memcpy(n->glyphs->glyphs, g->glyphs, g->num_glyphs * sizeof *g->glyphs);
    if (g->log_clusters)
        memcpy(n->glyphs->log_clusters, g->log_clusters, g->num_glyphs * sizeof *g->log_clusters);
    else
        memset(n->glyphs->log_clusters, 0, g->num_glyphs * sizeof *n->glyphs->log_clusters);
    n->colors[0] = *c;
    n->from = *at;
    return n;
}
GskRenderNode *gsk_blur_node_new(GskRenderNode *child, float radius) {
    GskRenderNode *n = with_child(NEW(blur, BLUR, &child->bounds), child);
    n->v[0] = radius;
    graphene_rect_inset(&n->bounds, -radius, -radius);
    return n;
}
static GskRenderNode *along(GskRenderNode *n, GskRenderNode *child, GskPath *p, const graphene_rect_t *within) {
    n->path = gsk_path_ref(p);
    if (!graphene_rect_intersection(within, &child->bounds, &n->bounds))
        n->bounds = *graphene_rect_zero();
    return with_child(n, child);
}
GskRenderNode *gsk_fill_node_new(GskRenderNode *child, GskPath *p, GskFillRule rule) {
    graphene_rect_t r;
    gsk_path_get_bounds(p, &r);
    GskRenderNode *n = along(NEW(fill, FILL, NULL), child, p, &r);
    n->mode = rule;
    return n;
}
GskRenderNode *gsk_stroke_node_new(GskRenderNode *child, GskPath *p, const GskStroke *stroke) {
    graphene_rect_t r;
    gsk_path_get_stroke_bounds(p, stroke, &r);
    GskRenderNode *n = along(NEW(stroke, STROKE, NULL), child, p, &r);
    n->stroke = gsk_stroke_copy(stroke);
    return n;
}
GskRenderNode *gsk_debug_node_new(GskRenderNode *child, char *message) {
    GskRenderNode *n = with_child(NEW(debug, DEBUG, &child->bounds), child);
    n->message = message;
    return n;
}
GskRenderNode *gsk_subsurface_node_new(GskRenderNode *child, gpointer s) {
    return with_child(NEW(subsurface, SUBSURFACE, &child->bounds), child);
}

/* Looking into them. */
#define CONST(type, name, what) \
    type gsk_##name(const GskRenderNode *n) { \
        return what; \
    }
CONST(const GdkRGBA *, color_node_get_color, &n->colors[0])
CONST(guint, container_node_get_n_children, n->count)
CONST(GdkTexture *, texture_node_get_texture, n->texture)
CONST(GdkTexture *, texture_scale_node_get_texture, n->texture)
CONST(GskScalingFilter, texture_scale_node_get_filter, n->mode)
CONST(const graphene_point_t *, linear_gradient_node_get_start, &n->from)
CONST(const graphene_point_t *, linear_gradient_node_get_end, &n->to)
CONST(gsize, linear_gradient_node_get_n_color_stops, n->n_stops)
CONST(gsize, radial_gradient_node_get_n_color_stops, n->n_stops)
CONST(gsize, conic_gradient_node_get_n_color_stops, n->n_stops)
CONST(const graphene_point_t *, radial_gradient_node_get_center, &n->from)
CONST(const graphene_point_t *, conic_gradient_node_get_center, &n->from)
CONST(float, conic_gradient_node_get_rotation, n->v[0])
CONST(float, conic_gradient_node_get_angle, (90 - n->v[0]) * G_PI / 180)
CONST(float, radial_gradient_node_get_hradius, n->v[0])
CONST(float, radial_gradient_node_get_vradius, n->v[1])
CONST(float, radial_gradient_node_get_start, n->v[2])
CONST(float, radial_gradient_node_get_end, n->v[3])
CONST(const GskRoundedRect *, border_node_get_outline, &n->outline)
CONST(const float *, border_node_get_widths, n->widths)
CONST(const GdkRGBA *, border_node_get_colors, n->colors)
CONST(const GskRoundedRect *, inset_shadow_node_get_outline, &n->outline)
CONST(const GdkRGBA *, inset_shadow_node_get_color, &n->colors[0])
CONST(float, inset_shadow_node_get_dx, n->v[0])
CONST(float, inset_shadow_node_get_dy, n->v[1])
CONST(float, inset_shadow_node_get_spread, n->v[2])
CONST(float, inset_shadow_node_get_blur_radius, n->v[3])
CONST(const GskRoundedRect *, outset_shadow_node_get_outline, &n->outline)
CONST(const GdkRGBA *, outset_shadow_node_get_color, &n->colors[0])
CONST(float, outset_shadow_node_get_dx, n->v[0])
CONST(float, outset_shadow_node_get_dy, n->v[1])
CONST(float, outset_shadow_node_get_spread, n->v[2])
CONST(float, outset_shadow_node_get_blur_radius, n->v[3])
CONST(GskRenderNode *, transform_node_get_child, n->kids[0])
CONST(GskTransform *, transform_node_get_transform, n->transform)
CONST(GskRenderNode *, opacity_node_get_child, n->kids[0])
CONST(float, opacity_node_get_opacity, n->v[0])
CONST(GskRenderNode *, color_matrix_node_get_child, n->kids[0])
CONST(const graphene_matrix_t *, color_matrix_node_get_color_matrix, &n->matrix)
CONST(const graphene_vec4_t *, color_matrix_node_get_color_offset, &n->offset)
CONST(GskRenderNode *, repeat_node_get_child, n->kids[0])
CONST(const graphene_rect_t *, repeat_node_get_child_bounds, &n->inner)
CONST(GskRenderNode *, clip_node_get_child, n->kids[0])
CONST(const graphene_rect_t *, clip_node_get_clip, &n->inner)
CONST(GskRenderNode *, rounded_clip_node_get_child, n->kids[0])
CONST(const GskRoundedRect *, rounded_clip_node_get_clip, &n->outline)
CONST(GskRenderNode *, shadow_node_get_child, n->kids[0])
CONST(gsize, shadow_node_get_n_shadows, n->n_stops)
CONST(GskRenderNode *, blend_node_get_bottom_child, n->kids[0])
CONST(GskRenderNode *, blend_node_get_top_child, n->kids[1])
CONST(GskBlendMode, blend_node_get_blend_mode, n->mode)
CONST(GskRenderNode *, cross_fade_node_get_start_child, n->kids[0])
CONST(GskRenderNode *, cross_fade_node_get_end_child, n->kids[1])
CONST(float, cross_fade_node_get_progress, n->v[0])
CONST(GskRenderNode *, mask_node_get_source, n->kids[0])
CONST(GskRenderNode *, mask_node_get_mask, n->kids[1])
CONST(GskMaskMode, mask_node_get_mask_mode, n->mode)
CONST(PangoFont *, text_node_get_font, n->font)
CONST(gboolean, text_node_has_color_glyphs, FALSE)
CONST(guint, text_node_get_num_glyphs, n->glyphs->num_glyphs)
CONST(const GdkRGBA *, text_node_get_color, &n->colors[0])
CONST(const graphene_point_t *, text_node_get_offset, &n->from)
CONST(GskRenderNode *, blur_node_get_child, n->kids[0])
CONST(float, blur_node_get_radius, n->v[0])
CONST(GskRenderNode *, debug_node_get_child, n->kids[0])
CONST(const char *, debug_node_get_message, n->message)
CONST(GskRenderNode *, subsurface_node_get_child, n->kids[0])
CONST(gpointer, subsurface_node_get_subsurface, NULL)
CONST(GskRenderNode *, fill_node_get_child, n->kids[0])
CONST(GskPath *, fill_node_get_path, n->path)
CONST(GskFillRule, fill_node_get_fill_rule, n->mode)
CONST(GskRenderNode *, stroke_node_get_child, n->kids[0])
CONST(GskPath *, stroke_node_get_path, n->path)
CONST(const GskStroke *, stroke_node_get_stroke, n->stroke)
GskRenderNode *gsk_container_node_get_child(const GskRenderNode *n, guint i) {
    return n->kids[i];
}
const GskShadow *gsk_shadow_node_get_shadow(const GskRenderNode *n, gsize i) {
    return &n->shadows[i];
}
const PangoGlyphInfo *gsk_text_node_get_glyphs(const GskRenderNode *n, guint *count) {
    if (count)
        *count = n->glyphs->num_glyphs;
    return n->glyphs->glyphs;
}
#define STOPS(name) \
    const GskColorStop *gsk_##name##_gradient_node_get_color_stops(const GskRenderNode *n, gsize *count) { \
        if (count) \
            *count = n->n_stops; \
        return n->stops; \
    }
STOPS(linear)
STOPS(radial)
STOPS(conic)

/* ---- Drawing them ---- */

cairo_surface_t *kg_texture_surface(GdkTexture *);

static void rect(cairo_t *c, const graphene_rect_t *r) {
    cairo_rectangle(c, r->origin.x, r->origin.y, r->size.width, r->size.height);
}
static void stops(cairo_pattern_t *p, const GskRenderNode *n) {
    for (gsize i = 0; i < n->n_stops; i++) {
        const GdkRGBA *c = &n->stops[i].color;
        cairo_pattern_add_color_stop_rgba(p, n->stops[i].offset, c->red, c->green, c->blue, c->alpha);
    }
}
static GdkRGBA stop_at(const GskRenderNode *n, float at) {
    const GskColorStop *s = n->stops;
    for (gsize i = 1; i < n->n_stops; i++)
        if (at < s[i].offset) {
            float d = s[i].offset - s[i - 1].offset, t = d > 0 ? CLAMP((at - s[i - 1].offset) / d, 0, 1) : 1;
#define MIX(a) s[i - 1].color.a + (s[i].color.a - s[i - 1].color.a) * t
            return (GdkRGBA) {MIX(red), MIX(green), MIX(blue), MIX(alpha)};
        }
    return s[n->n_stops - 1].color;
}

/* A soft edge: many rings, each a little of it. */
static void soft(cairo_t *c, const GskRenderNode *n, gboolean inside) {
    float spread = n->v[2], blur = n->v[3];
    int steps = blur > 0 ? CLAMP((int) blur, 2, 12) : 1;
    GdkRGBA color = n->colors[0];
    cairo_save(c);
    if (inside) {
        rounded_path(c, &n->outline);
        cairo_clip(c);
    } else {
        rect(c, &n->bounds);
        rounded_path(c, &n->outline);
        cairo_set_fill_rule(c, CAIRO_FILL_RULE_EVEN_ODD);
        cairo_clip(c);
        cairo_set_fill_rule(c, CAIRO_FILL_RULE_WINDING);
    }
    /* So that all of them on top of each other are as strong as it should be. */
    double each = 1 - pow(1 - MIN(color.alpha, 0.999), 1.0 / steps);
    for (int i = 0; i < steps; i++) {
        float by = steps > 1 ? blur / 2 - blur * i / (steps - 1) : 0;
        GskRoundedRect r = n->outline;
        gsk_rounded_rect_offset(&r, n->v[0], n->v[1]);
        float in = inside ? spread + by : -(spread + by);
        gsk_rounded_rect_shrink(&r, in, in, in, in);
        cairo_set_source_rgba(c, color.red, color.green, color.blue, each);
        if (inside) {
            graphene_rect_t all = n->outline.bounds;
            graphene_rect_inset(&all, -blur - fabsf(n->v[0]) - 1, -blur - fabsf(n->v[1]) - 1);
            rect(c, &all);
            cairo_set_fill_rule(c, CAIRO_FILL_RULE_EVEN_ODD);
        }
        rounded_path(c, &r);
        cairo_fill(c);
    }
    cairo_restore(c);
}

static void border(cairo_t *c, const GskRenderNode *n) {
    GskRoundedRect in = n->outline;
    const float *w = n->widths;
    const graphene_rect_t *b = &n->bounds;
    gsk_rounded_rect_shrink(&in, w[0], w[1], w[2], w[3]);
    gboolean same = TRUE;
    for (int i = 1; i < 4; i++)
        same = same && gdk_rgba_equal(&n->colors[0], &n->colors[i]);
    cairo_save(c);
    cairo_set_fill_rule(c, CAIRO_FILL_RULE_EVEN_ODD);
    rounded_path(c, &n->outline);
    rounded_path(c, &in);
    if (same) {
        gdk_cairo_set_source_rgba(c, &n->colors[0]);
        cairo_fill(c);
        cairo_restore(c);
        return;
    }
    cairo_clip(c);
    double x0 = b->origin.x, y0 = b->origin.y, x1 = x0 + b->size.width, y1 = y0 + b->size.height;
    double ix0 = x0 + w[3], iy0 = y0 + w[0], ix1 = x1 - w[1], iy1 = y1 - w[2];
    double sides[4][8] = {{x0, y0, x1, y0, ix1, iy0, ix0, iy0},
                          {x1, y0, x1, y1, ix1, iy1, ix1, iy0},
                          {x1, y1, x0, y1, ix0, iy1, ix1, iy1},
                          {x0, y1, x0, y0, ix0, iy0, ix0, iy1}};
    for (int i = 0; i < 4; i++) {
        if (w[i] <= 0)
            continue;
        cairo_move_to(c, sides[i][0], sides[i][1]);
        for (int j = 2; j < 8; j += 2)
            cairo_line_to(c, sides[i][j], sides[i][j + 1]);
        gdk_cairo_set_source_rgba(c, &n->colors[i]);
        cairo_fill(c);
    }
    cairo_restore(c);
}

/* A picture of a node, to change its pixels. */
static cairo_surface_t *pixels(GskRenderNode *n, const graphene_rect_t *r, int *x, int *y) {
    *x = floorf(r->origin.x);
    *y = floorf(r->origin.y);
    int w = ceilf(r->origin.x + r->size.width) - *x, h = ceilf(r->origin.y + r->size.height) - *y;
    cairo_surface_t *s = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, CLAMP(w, 1, 8192), CLAMP(h, 1, 8192));
    cairo_t *c = cairo_create(s);
    cairo_translate(c, -*x, -*y);
    gsk_render_node_draw(n, c);
    cairo_destroy(c);
    cairo_surface_flush(s);
    return s;
}

cairo_surface_t *kg_shader_draw(GskGLShader *, GBytes *args, int w, int h, float across, float down, cairo_surface_t **in,
                                int count);
static void shader(cairo_t *c, const GskRenderNode *n) {
    const graphene_rect_t *b = &n->bounds;
    double sx, sy, dx = 1, dy = 1;
    cairo_matrix_t m;
    cairo_get_matrix(c, &m);
    sx = hypot(m.xx, m.yx), sy = hypot(m.xy, m.yy);
    cairo_surface_get_device_scale(cairo_get_group_target(c), &dx, &dy);
    int w = CLAMP(ceil(b->size.width * sx * dx), 1, 8192), h = CLAMP(ceil(b->size.height * sy * dy), 1, 8192);
    cairo_surface_t *in[4];
    int count = MIN(n->count, 4);
    for (int i = 0; i < count; i++) {
        in[i] = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, w, h);
        cairo_t *k = cairo_create(in[i]);
        cairo_scale(k, w / b->size.width, h / b->size.height);
        cairo_translate(k, -b->origin.x, -b->origin.y);
        gsk_render_node_draw(n->kids[i], k);
        cairo_destroy(k);
        cairo_surface_flush(in[i]);
    }
    cairo_surface_t *out = kg_shader_draw(n->shader, n->args, w, h, b->size.width, b->size.height, in, count);
    cairo_translate(c, b->origin.x, b->origin.y);
    if (out) {
        cairo_scale(c, b->size.width / w, b->size.height / h);
        cairo_set_source_surface(c, out, 0, 0);
        cairo_paint(c);
        cairo_surface_destroy(out);
    } else {
        /* As loud as elsewhere */
        cairo_set_source_rgb(c, 1, 105 / 255.0, 180 / 255.0);
        cairo_rectangle(c, 0, 0, b->size.width, b->size.height);
        cairo_fill(c);
    }
    for (int i = 0; i < count; i++)
        cairo_surface_destroy(in[i]);
}

static void color_matrix(cairo_t *c, const GskRenderNode *n) {
    int x, y;
    cairo_surface_t *s = pixels(n->kids[0], &n->bounds, &x, &y);
    float m[16], o[4];
    graphene_matrix_to_float(&n->matrix, m);
    graphene_vec4_to_float(&n->offset, o);
    int w = cairo_image_surface_get_width(s), h = cairo_image_surface_get_height(s);
    for (int j = 0; j < h; j++) {
        guint32 *row = (guint32 *) (cairo_image_surface_get_data(s) + j * cairo_image_surface_get_stride(s));
        for (int i = 0; i < w; i++) {
            float a = (row[i] >> 24) / 255.0f, in[4] = {0, 0, 0, a}, out[4];
            for (int k = 0; k < 3 && a > 0; k++)
                in[k] = ((row[i] >> (16 - 8 * k)) & 255) / 255.0f / a;
            for (int k = 0; k < 4; k++)
                out[k] = CLAMP(in[0] * m[k] + in[1] * m[4 + k] + in[2] * m[8 + k] + in[3] * m[12 + k] + o[k], 0, 1);
            guint32 p = (guint32) (out[3] * 255 + 0.5f) << 24;
            for (int k = 0; k < 3; k++)
                p |= (guint32) (out[k] * out[3] * 255 + 0.5f) << (16 - 8 * k);
            row[i] = p;
        }
    }
    cairo_surface_mark_dirty(s);
    cairo_set_source_surface(c, s, x, y);
    cairo_paint(c);
    cairo_surface_destroy(s);
}

static void draw_texture(cairo_t *c, const GskRenderNode *n) {
    cairo_surface_t *s = kg_texture_surface(n->texture);
    if (!s || n->bounds.size.width <= 0 || n->bounds.size.height <= 0)
        return;
    double w = cairo_image_surface_get_width(s), h = cairo_image_surface_get_height(s);
    cairo_save(c);
    rect(c, &n->bounds);
    cairo_clip(c);
    cairo_translate(c, n->bounds.origin.x, n->bounds.origin.y);
    cairo_scale(c, n->bounds.size.width / w, n->bounds.size.height / h);
    cairo_set_source_surface(c, s, 0, 0);
    cairo_pattern_set_extend(cairo_get_source(c), CAIRO_EXTEND_PAD);
    cairo_pattern_set_filter(cairo_get_source(c), n->type == GSK_TEXTURE_SCALE_NODE && n->mode == GSK_SCALING_FILTER_NEAREST
                                                      ? CAIRO_FILTER_NEAREST
                                                      : CAIRO_FILTER_GOOD);
    cairo_paint(c);
    cairo_restore(c);
}

/* The alpha of what is below decides how much of the source can be seen. */
static void mask(cairo_t *c, const GskRenderNode *n) {
    int x, y;
    cairo_surface_t *m = pixels(n->kids[1], &n->bounds, &x, &y);
    if (n->mode != GSK_MASK_MODE_ALPHA) {
        int w = cairo_image_surface_get_width(m), h = cairo_image_surface_get_height(m);
        for (int j = 0; j < h; j++) {
            guint32 *row = (guint32 *) (cairo_image_surface_get_data(m) + j * cairo_image_surface_get_stride(m));
            for (int i = 0; i < w; i++) {
                guint32 p = row[i], a = p >> 24;
                float l = ((p >> 16 & 255) * 0.2126f + (p >> 8 & 255) * 0.7152f + (p & 255) * 0.0722f);
                guint32 v = n->mode == GSK_MASK_MODE_LUMINANCE       ? (guint32) l
                            : n->mode == GSK_MASK_MODE_INVERTED_ALPHA ? 255 - a
                                                                      : (guint32) (a - MIN(l, a));
                row[i] = v << 24;
            }
        }
        cairo_surface_mark_dirty(m);
    }
    cairo_push_group(c);
    gsk_render_node_draw(n->kids[0], c);
    cairo_pop_group_to_source(c);
    cairo_mask_surface(c, m, x, y);
    cairo_surface_destroy(m);
}

/* A few averages in a row are close to a normal distribution. */
static void average(guint32 *p, int n, int step, int size, guint32 *copy) {
    int left = size / 2;
    guint sum[4] = {0};
    for (int i = 0; i < n; i++)
        copy[i] = p[(gsize) i * step];
    for (int i = -left; i < n + left; i++) {
        /* What comes in, and what goes out */
        int in = i - left + size - 1, out = i - left - 1;
        for (int k = 0; k < 4; k++) {
            sum[k] += in >= 0 && in < n ? copy[in] >> (8 * k) & 255 : 0;
            sum[k] -= i > -left && out >= 0 && out < n ? copy[out] >> (8 * k) & 255 : 0;
        }
        if (i >= 0 && i < n) {
            guint32 v = 0;
            for (int k = 0; k < 4; k++)
                v |= (sum[k] + size / 2) / size << (8 * k);
            p[(gsize) i * step] = v;
        }
    }
}
static void blur(cairo_t *c, const GskRenderNode *n) {
    int x, y, size = (int) (n->v[0] / 2 * 1.88f + 0.5f) | 1;
    cairo_surface_t *s = pixels(n->kids[0], &n->bounds, &x, &y);
    int w = cairo_image_surface_get_width(s), h = cairo_image_surface_get_height(s);
    int stride = cairo_image_surface_get_stride(s) / 4;
    guint32 *p = (guint32 *) cairo_image_surface_get_data(s), *copy = g_new(guint32, MAX(w, h));
    for (int i = 0; i < 3 && size > 1; i++) {
        for (int j = 0; j < h; j++)
            average(p + (gsize) j * stride, w, 1, size, copy);
        for (int j = 0; j < w; j++)
            average(p + j, h, stride, size, copy);
    }
    g_free(copy);
    cairo_surface_mark_dirty(s);
    cairo_set_source_surface(c, s, x, y);
    cairo_paint(c);
    cairo_surface_destroy(s);
}

/* With depth: every point on the screen is looked up in the flat picture. */
static void turned(cairo_t *c, const GskRenderNode *n) {
    int x, y, ox, oy;
    float v[16];
    graphene_matrix_t m;
    graphene_rect_t most = GRAPHENE_RECT_INIT(-4096, -4096, 8192, 8192), b;
    if (!graphene_rect_intersection(&n->bounds, &most, &b))
        return;
    cairo_surface_t *from = pixels(n->kids[0], &n->kids[0]->bounds, &x, &y);
    int w = cairo_image_surface_get_width(from), h = cairo_image_surface_get_height(from);
    int stride = cairo_image_surface_get_stride(from) / 4;
    const guint32 *p = (const guint32 *) cairo_image_surface_get_data(from);
    ox = floorf(b.origin.x), oy = floorf(b.origin.y);
    int tw = CLAMP((int) ceilf(b.size.width) + 1, 1, 4096), th = CLAMP((int) ceilf(b.size.height) + 1, 1, 4096);
    cairo_surface_t *to = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, tw, th);
    gsk_transform_to_matrix(n->transform, &m);
    graphene_matrix_to_float(&m, v);
    for (int j = 0; j < th; j++) {
        guint32 *row = (guint32 *) (cairo_image_surface_get_data(to) + j * cairo_image_surface_get_stride(to));
        for (int i = 0; i < tw; i++) {
            double px = ox + i + 0.5, py = oy + j + 0.5;
            double a1 = v[0] - v[3] * px, b1 = v[4] - v[7] * px, c1 = v[15] * px - v[12];
            double a2 = v[1] - v[3] * py, b2 = v[5] - v[7] * py, c2 = v[15] * py - v[13], det = a1 * b2 - b1 * a2;
            if (fabs(det) < 1e-9)
                continue;
            double fx = (c1 * b2 - b1 * c2) / det, fy = (a1 * c2 - c1 * a2) / det;
            /* Behind who looks at it */
            if (v[3] * fx + v[7] * fy + v[15] <= 0)
                continue;
            fx -= x + 0.5, fy -= y + 0.5;
            int ix = (int) floor(fx), iy = (int) floor(fy);
            if (ix < -1 || iy < -1 || ix >= w || iy >= h)
                continue;
            double rx = fx - ix, ry = fy - iy, all[4] = {0};
            for (int k = 0; k < 4; k++) {
                int sx = ix + (k & 1), sy = iy + (k >> 1);
                if (sx < 0 || sy < 0 || sx >= w || sy >= h)
                    continue;
                double part = (k & 1 ? rx : 1 - rx) * (k >> 1 ? ry : 1 - ry);
                guint32 s = p[(gsize) sy * stride + sx];
                for (int q = 0; q < 4; q++)
                    all[q] += part * (s >> (8 * q) & 255);
            }
            for (int q = 0; q < 4; q++)
                row[i] |= (guint32) (all[q] + 0.5) << (8 * q);
        }
    }
    cairo_surface_mark_dirty(to);
    cairo_set_source_surface(c, to, ox, oy);
    cairo_paint(c);
    cairo_surface_destroy(to);
    cairo_surface_destroy(from);
}

static const cairo_operator_t blends[] = {
    CAIRO_OPERATOR_OVER,       CAIRO_OPERATOR_MULTIPLY,   CAIRO_OPERATOR_SCREEN,     CAIRO_OPERATOR_OVERLAY,
    CAIRO_OPERATOR_DARKEN,     CAIRO_OPERATOR_LIGHTEN,    CAIRO_OPERATOR_COLOR_DODGE, CAIRO_OPERATOR_COLOR_BURN,
    CAIRO_OPERATOR_HARD_LIGHT, CAIRO_OPERATOR_SOFT_LIGHT, CAIRO_OPERATOR_DIFFERENCE, CAIRO_OPERATOR_EXCLUSION,
    CAIRO_OPERATOR_HSL_COLOR,  CAIRO_OPERATOR_HSL_HUE,    CAIRO_OPERATOR_HSL_SATURATION, CAIRO_OPERATOR_HSL_LUMINOSITY,
};

void gsk_render_node_draw(GskRenderNode *n, cairo_t *c) {
    cairo_pattern_t *p = NULL;
    cairo_save(c);
    switch (n->type) {
    case GSK_BLUR_NODE:
        blur(c, n);
        break;
    case GSK_CONTAINER_NODE:
    case GSK_DEBUG_NODE:
    case GSK_SUBSURFACE_NODE:
        for (guint i = 0; i < n->count; i++)
            gsk_render_node_draw(n->kids[i], c);
        break;
    case GSK_CAIRO_NODE:
        if (n->surface) {
            rect(c, &n->bounds);
            cairo_clip(c);
            cairo_set_source_surface(c, n->surface, 0, 0);
            cairo_paint(c);
        }
        break;
    case GSK_COLOR_NODE:
        gdk_cairo_set_source_rgba(c, &n->colors[0]);
        rect(c, &n->bounds);
        cairo_fill(c);
        break;
    case GSK_LINEAR_GRADIENT_NODE:
    case GSK_REPEATING_LINEAR_GRADIENT_NODE:
        p = cairo_pattern_create_linear(n->from.x, n->from.y, n->to.x, n->to.y);
        stops(p, n);
        cairo_pattern_set_extend(p, n->type == GSK_LINEAR_GRADIENT_NODE ? CAIRO_EXTEND_PAD : CAIRO_EXTEND_REPEAT);
        rect(c, &n->bounds);
        cairo_set_source(c, p);
        cairo_fill(c);
        break;
    case GSK_RADIAL_GRADIENT_NODE:
    case GSK_REPEATING_RADIAL_GRADIENT_NODE:
        rect(c, &n->bounds);
        cairo_clip(c);
        cairo_translate(c, n->from.x, n->from.y);
        cairo_scale(c, MAX(n->v[0], 0.01), MAX(n->v[1], 0.01));
        p = cairo_pattern_create_radial(0, 0, n->v[2], 0, 0, n->v[3]);
        stops(p, n);
        cairo_pattern_set_extend(p, n->type == GSK_RADIAL_GRADIENT_NODE ? CAIRO_EXTEND_PAD : CAIRO_EXTEND_REPEAT);
        cairo_set_source(c, p);
        cairo_paint(c);
        break;
    case GSK_CONIC_GRADIENT_NODE: {
        /* Slices like those of a cake. */
        double far = n->bounds.size.width + n->bounds.size.height, start = (n->v[0] - 90) * G_PI / 180;
        rect(c, &n->bounds);
        cairo_clip(c);
        cairo_translate(c, n->from.x, n->from.y);
        for (int i = 0; i < 180; i++) {
            GdkRGBA color = stop_at(n, (i + 0.5f) / 180);
            gdk_cairo_set_source_rgba(c, &color);
            cairo_move_to(c, 0, 0);
            cairo_arc(c, 0, 0, far, start + i * G_PI / 90, start + (i + 1.2) * G_PI / 90);
            cairo_fill(c);
        }
        break;
    }
    case GSK_BORDER_NODE:
        border(c, n);
        break;
    case GSK_TEXTURE_NODE:
    case GSK_TEXTURE_SCALE_NODE:
        draw_texture(c, n);
        break;
    case GSK_INSET_SHADOW_NODE:
    case GSK_OUTSET_SHADOW_NODE:
        soft(c, n, n->type == GSK_INSET_SHADOW_NODE);
        break;
    case GSK_TRANSFORM_NODE: {
        float v[6];
        if (gsk_transform_get_category(n->transform) < GSK_TRANSFORM_CATEGORY_2D) {
            turned(c, n);
            break;
        }
        gsk_transform_to_2d(n->transform, &v[0], &v[1], &v[2], &v[3], &v[4], &v[5]);
        cairo_matrix_t m = {v[0], v[1], v[2], v[3], v[4], v[5]};
        if (fabs(m.xx * m.yy - m.xy * m.yx) > 1e-9) {
            cairo_transform(c, &m);
            gsk_render_node_draw(n->kids[0], c);
        }
        break;
    }
    case GSK_OPACITY_NODE:
        if (n->v[0] <= 0)
            break;
        rect(c, &n->bounds);
        cairo_clip(c);
        cairo_push_group(c);
        gsk_render_node_draw(n->kids[0], c);
        cairo_pop_group_to_source(c);
        cairo_paint_with_alpha(c, n->v[0]);
        break;
    case GSK_COLOR_MATRIX_NODE:
        color_matrix(c, n);
        break;
    case GSK_REPEAT_NODE: {
        const graphene_rect_t *one = &n->inner, *b = &n->bounds;
        rect(c, b);
        cairo_clip(c);
        if (one->size.width <= 0 || one->size.height <= 0)
            break;
        int x0 = floorf((b->origin.x - one->origin.x) / one->size.width);
        int y0 = floorf((b->origin.y - one->origin.y) / one->size.height);
        for (int y = y0; one->origin.y + y * one->size.height < b->origin.y + b->size.height; y++)
            for (int x = x0; one->origin.x + x * one->size.width < b->origin.x + b->size.width; x++) {
                cairo_save(c);
                cairo_translate(c, x * one->size.width, y * one->size.height);
                rect(c, one);
                cairo_clip(c);
                gsk_render_node_draw(n->kids[0], c);
                cairo_restore(c);
            }
        break;
    }
    case GSK_CLIP_NODE:
        rect(c, &n->inner);
        cairo_clip(c);
        gsk_render_node_draw(n->kids[0], c);
        break;
    case GSK_ROUNDED_CLIP_NODE:
        rounded_path(c, &n->outline);
        cairo_clip(c);
        gsk_render_node_draw(n->kids[0], c);
        break;
    case GSK_SHADOW_NODE:
        for (gsize i = 0; i < n->n_stops; i++) {
            const GskShadow *s = &n->shadows[i];
            int x, y;
            cairo_surface_t *shape = pixels(n->kids[0], &n->kids[0]->bounds, &x, &y);
            gdk_cairo_set_source_rgba(c, &s->color);
            cairo_mask_surface(c, shape, x + s->dx, y + s->dy);
            cairo_surface_destroy(shape);
        }
        gsk_render_node_draw(n->kids[0], c);
        break;
    case GSK_BLEND_NODE:
        cairo_push_group(c);
        gsk_render_node_draw(n->kids[0], c);
        cairo_push_group(c);
        gsk_render_node_draw(n->kids[1], c);
        cairo_pop_group_to_source(c);
        cairo_set_operator(c, blends[n->mode < (int) G_N_ELEMENTS(blends) ? n->mode : 0]);
        cairo_paint(c);
        cairo_pop_group_to_source(c);
        cairo_paint(c);
        break;
    case GSK_CROSS_FADE_NODE:
        cairo_push_group(c);
        for (int i = 0; i < 2; i++) {
            cairo_push_group(c);
            gsk_render_node_draw(n->kids[i], c);
            cairo_pop_group_to_source(c);
            cairo_set_operator(c, i ? CAIRO_OPERATOR_ADD : CAIRO_OPERATOR_SOURCE);
            cairo_paint_with_alpha(c, i ? n->v[0] : 1 - n->v[0]);
        }
        cairo_pop_group_to_source(c);
        cairo_paint(c);
        break;
    case GSK_GL_SHADER_NODE:
        shader(c, n);
        break;
    case GSK_MASK_NODE:
        mask(c, n);
        break;
    case GSK_FILL_NODE:
        cairo_set_fill_rule(c, n->mode == GSK_FILL_RULE_EVEN_ODD ? CAIRO_FILL_RULE_EVEN_ODD : CAIRO_FILL_RULE_WINDING);
        /* fallthrough */
    case GSK_STROKE_NODE: {
        gboolean plain = n->kids[0]->type == GSK_COLOR_NODE;
        if (!plain) {
            cairo_push_group(c);
            gsk_render_node_draw(n->kids[0], c);
            cairo_pop_group_to_source(c);
        } else {
            gdk_cairo_set_source_rgba(c, &n->kids[0]->colors[0]);
            rect(c, &n->kids[0]->bounds);
            cairo_clip(c);
        }
        gsk_path_to_cairo(n->path, c);
        if (n->type == GSK_FILL_NODE) {
            cairo_fill(c);
        } else {
            gsk_stroke_to_cairo(n->stroke, c);
            cairo_stroke(c);
        }
        break;
    }
    case GSK_TEXT_NODE:
        gdk_cairo_set_source_rgba(c, &n->colors[0]);
        cairo_translate(c, n->from.x, n->from.y);
        pango_cairo_show_glyph_string(c, n->font, n->glyphs);
        break;
    default:
        for (guint i = 0; i < n->count; i++)
            gsk_render_node_draw(n->kids[i], c);
    }
    g_clear_pointer(&p, cairo_pattern_destroy);
    cairo_restore(c);
}
void kg_node_draw(GskRenderNode *n, cairo_t *c) {
    gsk_render_node_draw(n, c);
}

/* What a widget drew, and where. It may be a little larger than the widget. */
KnPicture kg_picture(GskRenderNode *n, int width, int height) {
    KnPicture p = {sizeof p};
    graphene_rect_t b, most = GRAPHENE_RECT_INIT(-128, -128, width + 256, height + 256);
    if (!n || !graphene_rect_intersection(&n->bounds, &most, &b) || b.size.width < 0.1 || b.size.height < 0.1)
        return p;
    cairo_surface_t *s = pixels(n, &b, &p.x, &p.y);
    p.width = cairo_image_surface_get_width(s);
    p.height = cairo_image_surface_get_height(s);
    guint32 *out = g_new(guint32, (gsize) p.width * p.height);
    for (int y = 0; y < p.height; y++)
        memcpy(out + (gsize) y * p.width, cairo_image_surface_get_data(s) + y * cairo_image_surface_get_stride(s), p.width * 4);
    p.pixels = out;
    cairo_surface_destroy(s);
    return p;
}

gboolean gsk_renderer_realize(GskRenderer *r, GdkSurface *s, GError **error) {
    return TRUE;
}
gboolean gsk_renderer_realize_for_display(GskRenderer *r, GdkDisplay *d, GError **error) {
    return TRUE;
}
void gsk_renderer_unrealize(GskRenderer *r) {}
gboolean gsk_renderer_is_realized(GskRenderer *r) {
    return TRUE;
}
GskRenderer *gsk_renderer_new_for_surface(GdkSurface *s) {
    return g_object_new(GSK_TYPE_CAIRO_RENDERER, NULL);
}
void gsk_renderer_render(GskRenderer *r, GskRenderNode *n, const cairo_region_t *region) {}

GdkTexture *kg_texture_of(cairo_surface_t *take);
GdkTexture *gsk_renderer_render_texture(GskRenderer *r, GskRenderNode *n, const graphene_rect_t *view) {
    int x, y;
    return kg_texture_of(pixels(n, view ? view : &n->bounds, &x, &y));
}

/* ---- GtkSnapshot ---- */

typedef enum {
    SAVED = 1000,
    ROOT,
    SECOND, /* the first of two children is there */
    PICTURE, /* for a shader */
} Special;

typedef struct {
    int kind; /* one of these or a GskRenderNodeType */
    int of;   /* which kind there will be a second child of */
    GPtrArray *nodes; /* none if saved */
    GskTransform *transform;
    graphene_rect_t a, b;
    GskRoundedRect rounded;
    graphene_matrix_t matrix;
    graphene_vec4_t offset;
    GskShadow *shadows;
    gsize count;
    double value;
    int mode;
    GskRenderNode *first;
    char *message;
    GskPath *path;
    GskStroke *stroke;
    GskGLShader *shader;
    GBytes *args;
} State;

#define S(s) GTK_SNAPSHOT_P(s)

static State *top(GtkSnapshot *s) {
    return &g_array_index(S(s)->states, State, S(s)->states->len - 1);
}
static State *group_of(GtkSnapshot *s) {
    for (guint i = S(s)->states->len; i-- > 0;) {
        State *t = &g_array_index(S(s)->states, State, i);
        if (t->nodes)
            return t;
    }
    return NULL;
}
static State *push(GtkSnapshot *s, int kind) {
    State t = {.kind = kind, .nodes = g_ptr_array_new_with_free_func((GDestroyNotify) gsk_render_node_unref)};
    g_array_append_val(S(s)->states, t);
    return top(s);
}
void gtk_snapshot__init(GtkSnapshot *s) {
    S(s)->states = g_array_new(FALSE, TRUE, sizeof(State));
    S(s)->split = -1;
    push(s, ROOT);
}
static void drop(State *t) {
    g_clear_pointer(&t->nodes, g_ptr_array_unref);
    g_clear_pointer(&t->first, gsk_render_node_unref);
    gsk_transform_unref(t->transform);
    g_free(t->shadows);
    g_free(t->message);
    g_clear_pointer(&t->path, gsk_path_unref);
    gsk_stroke_free(t->stroke);
    g_clear_object(&t->shader);
    g_clear_pointer(&t->args, g_bytes_unref);
}
void gtk_snapshot__finalize(GtkSnapshot *s) {
    for (guint i = 0; i < S(s)->states->len; i++)
        drop(&g_array_index(S(s)->states, State, i));
    g_array_unref(S(s)->states);
}
GtkSnapshot *gtk_snapshot_new(void) {
    return g_object_new(GTK_TYPE_SNAPSHOT, NULL);
}

static void append(GtkSnapshot *s, GskRenderNode *take) {
    if (!take)
        return;
    GskTransform *t = top(s)->transform;
    if (t) {
        GskRenderNode *n = gsk_transform_node_new(take, t);
        gsk_render_node_unref(take);
        take = n;
    }
    g_ptr_array_add(group_of(s)->nodes, take);
}
void gtk_snapshot_append_node(GtkSnapshot *s, GskRenderNode *n) {
    if (!n)
        return;
    append(s, gsk_render_node_ref(n));
}

static GskRenderNode *collect(State *t) {
    if (t->nodes->len == 1)
        return gsk_render_node_ref(t->nodes->pdata[0]);
    return gsk_container_node_new((GskRenderNode **) t->nodes->pdata, t->nodes->len);
}

static int second(int kind) {
    return kind == GSK_BLEND_NODE || kind == GSK_CROSS_FADE_NODE || kind == GSK_MASK_NODE;
}

void gtk_snapshot_pop(GtkSnapshot *s) {
    while (top(s)->kind == SAVED)
        gtk_snapshot_restore(s);
    State t = *top(s);
    if (t.kind == ROOT) {
        g_warning("Too many gtk_snapshot_pop() calls.");
        return;
    }
    g_array_set_size(S(s)->states, S(s)->states->len - 1);
    GskRenderNode *child = collect(&t), *n = NULL;
    if (t.kind == PICTURE) {
        guint i = S(s)->states->len;
        while (i-- > 0 && g_array_index(S(s)->states, State, i).kind != GSK_GL_SHADER_NODE)
            ;
        g_ptr_array_add(g_array_index(S(s)->states, State, i).nodes, child);
        drop(&t);
        return;
    }
    if (second(t.kind)) {
        State *next = push(s, SECOND);
        next->of = t.kind;
        next->mode = t.mode;
        next->value = t.value;
        next->first = child;
        drop(&t);
        return;
    }
    switch (t.kind == SECOND ? t.of : t.kind) {
    case GSK_OPACITY_NODE:
        n = t.value >= 1 ? gsk_render_node_ref(child) : gsk_opacity_node_new(child, t.value);
        break;
    case GSK_BLUR_NODE:
        n = gsk_blur_node_new(child, t.value);
        break;
    case GSK_COLOR_MATRIX_NODE:
        n = gsk_color_matrix_node_new(child, &t.matrix, &t.offset);
        break;
    case GSK_REPEAT_NODE:
        n = gsk_repeat_node_new(&t.a, child, t.count ? &t.b : NULL);
        break;
    case GSK_CLIP_NODE:
        n = gsk_clip_node_new(child, &t.a);
        break;
    case GSK_ROUNDED_CLIP_NODE:
        n = gsk_rounded_clip_node_new(child, &t.rounded);
        break;
    case GSK_SHADOW_NODE:
        n = gsk_shadow_node_new(child, t.shadows, t.count);
        break;
    case GSK_BLEND_NODE:
        n = gsk_blend_node_new(t.first, child, t.mode);
        break;
    case GSK_CROSS_FADE_NODE:
        n = gsk_cross_fade_node_new(t.first, child, t.value);
        break;
    case GSK_FILL_NODE:
        n = gsk_fill_node_new(child, t.path, t.mode);
        break;
    case GSK_STROKE_NODE:
        n = gsk_stroke_node_new(child, t.path, t.stroke);
        break;
    case GSK_MASK_NODE:
        n = gsk_mask_node_new(child, t.first, t.mode);
        break;
    case GSK_GL_SHADER_NODE:
        n = gsk_gl_shader_node_new(t.shader, &t.a, t.args, (GskRenderNode **) t.nodes->pdata,
                                   MIN(t.nodes->len, (guint) gsk_gl_shader_get_n_textures(t.shader)));
        break;
    default:
        n = gsk_render_node_ref(child);
    }
    gsk_render_node_unref(child);
    append(s, n);
    drop(&t);
}

void gtk_snapshot_push_debug(GtkSnapshot *s, const char *message, ...) {
    push(s, GSK_DEBUG_NODE);
}
void gtk_snapshot_push_opacity(GtkSnapshot *s, double v) {
    push(s, GSK_OPACITY_NODE)->value = v;
}
void gtk_snapshot_push_blur(GtkSnapshot *s, double v) {
    push(s, GSK_BLUR_NODE)->value = v;
}
void gtk_snapshot_push_color_matrix(GtkSnapshot *s, const graphene_matrix_t *m, const graphene_vec4_t *o) {
    State *t = push(s, GSK_COLOR_MATRIX_NODE);
    t->matrix = *m;
    t->offset = *o;
}
void gtk_snapshot_push_repeat(GtkSnapshot *s, const graphene_rect_t *b, const graphene_rect_t *child) {
    State *t = push(s, GSK_REPEAT_NODE);
    t->a = *b;
    if (child)
        t->b = *child, t->count = 1;
}
void gtk_snapshot_push_clip(GtkSnapshot *s, const graphene_rect_t *b) {
    push(s, GSK_CLIP_NODE)->a = *b;
}
void gtk_snapshot_push_rounded_clip(GtkSnapshot *s, const GskRoundedRect *b) {
    push(s, GSK_ROUNDED_CLIP_NODE)->rounded = *b;
}
void gtk_snapshot_push_shadow(GtkSnapshot *s, const GskShadow *shadows, gsize n) {
    State *t = push(s, GSK_SHADOW_NODE);
    t->shadows = g_memdup2(shadows, sizeof *shadows * n);
    t->count = n;
}
void gtk_snapshot_push_blend(GtkSnapshot *s, GskBlendMode m) {
    push(s, GSK_BLEND_NODE)->mode = m;
}
void gtk_snapshot_push_mask(GtkSnapshot *s, GskMaskMode m) {
    push(s, GSK_MASK_NODE)->mode = m;
}
void gtk_snapshot_push_fill(GtkSnapshot *s, GskPath *p, GskFillRule rule) {
    State *t = push(s, GSK_FILL_NODE);
    t->path = gsk_path_ref(p);
    t->mode = rule;
}
void gtk_snapshot_push_stroke(GtkSnapshot *s, GskPath *p, const GskStroke *stroke) {
    State *t = push(s, GSK_STROKE_NODE);
    t->path = gsk_path_ref(p);
    t->stroke = gsk_stroke_copy(stroke);
}
void gtk_snapshot_append_fill(GtkSnapshot *s, GskPath *p, GskFillRule rule, const GdkRGBA *c) {
    graphene_rect_t r;
    gsk_path_get_bounds(p, &r);
    gtk_snapshot_push_fill(s, p, rule);
    gtk_snapshot_append_color(s, c, &r);
    gtk_snapshot_pop(s);
}
void gtk_snapshot_append_stroke(GtkSnapshot *s, GskPath *p, const GskStroke *stroke, const GdkRGBA *c) {
    graphene_rect_t r;
    gsk_path_get_stroke_bounds(p, stroke, &r);
    gtk_snapshot_push_stroke(s, p, stroke);
    gtk_snapshot_append_color(s, c, &r);
    gtk_snapshot_pop(s);
}
void gtk_snapshot_push_cross_fade(GtkSnapshot *s, double v) {
    push(s, GSK_CROSS_FADE_NODE)->value = v;
}
/* One picture after another is popped, and then the shader itself. */
void gtk_snapshot_push_gl_shader(GtkSnapshot *s, GskGLShader *shader, const graphene_rect_t *b, GBytes *take) {
    State *t = push(s, GSK_GL_SHADER_NODE);
    t->shader = g_object_ref(shader);
    t->args = take;
    t->a = *b;
    for (int i = gsk_gl_shader_get_n_textures(shader); i > 0; i--)
        push(s, PICTURE);
}
void gtk_snapshot_gl_shader_pop_texture(GtkSnapshot *s) {
    gtk_snapshot_pop(s);
}

void gtk_snapshot_save(GtkSnapshot *s) {
    State t = {.kind = SAVED, .transform = gsk_transform_ref(top(s)->transform)};
    g_array_append_val(S(s)->states, t);
}
void gtk_snapshot_restore(GtkSnapshot *s) {
    if (top(s)->kind != SAVED) {
        g_warning("Too many gtk_snapshot_restore() calls.");
        return;
    }
    drop(top(s));
    g_array_set_size(S(s)->states, S(s)->states->len - 1);
}
#define MOVE(how) top(s)->transform = how
void gtk_snapshot_transform(GtkSnapshot *s, GskTransform *t) {
    MOVE(gsk_transform_transform(top(s)->transform, t));
}
void gtk_snapshot_transform_matrix(GtkSnapshot *s, const graphene_matrix_t *m) {
    MOVE(gsk_transform_matrix(top(s)->transform, m));
}
void gtk_snapshot_translate(GtkSnapshot *s, const graphene_point_t *p) {
    MOVE(gsk_transform_translate(top(s)->transform, p));
}
void gtk_snapshot_translate_3d(GtkSnapshot *s, const graphene_point3d_t *p) {
    MOVE(gsk_transform_translate_3d(top(s)->transform, p));
}
void gtk_snapshot_rotate(GtkSnapshot *s, float angle) {
    MOVE(gsk_transform_rotate(top(s)->transform, angle));
}
void gtk_snapshot_rotate_3d(GtkSnapshot *s, float angle, const graphene_vec3_t *axis) {
    MOVE(gsk_transform_rotate_3d(top(s)->transform, angle, axis));
}
void gtk_snapshot_scale(GtkSnapshot *s, float x, float y) {
    MOVE(gsk_transform_scale(top(s)->transform, x, y));
}
void gtk_snapshot_scale_3d(GtkSnapshot *s, float x, float y, float z) {
    MOVE(gsk_transform_scale_3d(top(s)->transform, x, y, z));
}
void gtk_snapshot_perspective(GtkSnapshot *s, float depth) {
    MOVE(gsk_transform_perspective(top(s)->transform, depth));
}

cairo_t *gtk_snapshot_append_cairo(GtkSnapshot *s, const graphene_rect_t *b) {
    GskRenderNode *n = gsk_cairo_node_new(b);
    cairo_t *c = gsk_cairo_node_get_draw_context(n);
    append(s, n);
    return c;
}
void gtk_snapshot_append_texture(GtkSnapshot *s, GdkTexture *t, const graphene_rect_t *b) {
    append(s, gsk_texture_node_new(t, b));
}
void gtk_snapshot_append_scaled_texture(GtkSnapshot *s, GdkTexture *t, GskScalingFilter f, const graphene_rect_t *b) {
    append(s, gsk_texture_scale_node_new(t, b, f));
}
void gtk_snapshot_append_color(GtkSnapshot *s, const GdkRGBA *c, const graphene_rect_t *b) {
    append(s, gsk_color_node_new(c, b));
}
void gtk_snapshot_append_linear_gradient(GtkSnapshot *s, const graphene_rect_t *b, const graphene_point_t *from,
                                         const graphene_point_t *to, const GskColorStop *stops, gsize n) {
    append(s, gsk_linear_gradient_node_new(b, from, to, stops, n));
}
void gtk_snapshot_append_repeating_linear_gradient(GtkSnapshot *s, const graphene_rect_t *b, const graphene_point_t *from,
                                                   const graphene_point_t *to, const GskColorStop *stops, gsize n) {
    append(s, gsk_repeating_linear_gradient_node_new(b, from, to, stops, n));
}
void gtk_snapshot_append_radial_gradient(GtkSnapshot *s, const graphene_rect_t *b, const graphene_point_t *center, float h,
                                         float v, float start, float end, const GskColorStop *stops, gsize n) {
    append(s, gsk_radial_gradient_node_new(b, center, h, v, start, end, stops, n));
}
void gtk_snapshot_append_repeating_radial_gradient(GtkSnapshot *s, const graphene_rect_t *b,
                                                   const graphene_point_t *center, float h, float v, float start,
                                                   float end, const GskColorStop *stops, gsize n) {
    append(s, gsk_repeating_radial_gradient_node_new(b, center, h, v, start, end, stops, n));
}
void gtk_snapshot_append_conic_gradient(GtkSnapshot *s, const graphene_rect_t *b, const graphene_point_t *center,
                                        float rotation, const GskColorStop *stops, gsize n) {
    append(s, gsk_conic_gradient_node_new(b, center, rotation, stops, n));
}
void gtk_snapshot_append_border(GtkSnapshot *s, const GskRoundedRect *o, const float w[4], const GdkRGBA c[4]) {
    append(s, gsk_border_node_new(o, w, c));
}
void gtk_snapshot_append_inset_shadow(GtkSnapshot *s, const GskRoundedRect *o, const GdkRGBA *c, float dx, float dy,
                                      float spread, float blur) {
    append(s, gsk_inset_shadow_node_new(o, c, dx, dy, spread, blur));
}
void gtk_snapshot_append_outset_shadow(GtkSnapshot *s, const GskRoundedRect *o, const GdkRGBA *c, float dx, float dy,
                                       float spread, float blur) {
    append(s, gsk_outset_shadow_node_new(o, c, dx, dy, spread, blur));
}
void gtk_snapshot_append_layout(GtkSnapshot *s, PangoLayout *l, const GdkRGBA *color) {
    PangoRectangle ink, logical;
    pango_layout_get_pixel_extents(l, &ink, &logical);
    PangoRectangle b;
    b.x = MIN(ink.x, logical.x) - 1, b.y = MIN(ink.y, logical.y) - 1;
    b.width = MAX(ink.x + ink.width, logical.x + logical.width) + 1 - b.x;
    b.height = MAX(ink.y + ink.height, logical.y + logical.height) + 1 - b.y;
    cairo_t *c = gtk_snapshot_append_cairo(s, &GRAPHENE_RECT_INIT(b.x, b.y, b.width, b.height));
    gdk_cairo_set_source_rgba(c, color);
    pango_cairo_show_layout(c, l);
    cairo_destroy(c);
}
void gtk_snapshot_render_layout(GtkSnapshot *s, GtkStyleContext *context, double x, double y, PangoLayout *l) {
    GdkRGBA color;
    gtk_style_context_get_color(context, &color);
    gtk_snapshot_save(s);
    gtk_snapshot_translate(s, &GRAPHENE_POINT_INIT(x, y));
    gtk_snapshot_append_layout(s, l, &color);
    gtk_snapshot_restore(s);
}

GskRenderNode *gtk_snapshot_to_node(GtkSnapshot *s) {
    while (S(s)->states->len > 1)
        if (top(s)->kind == SAVED)
            gtk_snapshot_restore(s);
        else
            gtk_snapshot_pop(s);
    State *root = top(s);
    return root->nodes->len ? collect(root) : NULL;
}
GskRenderNode *gtk_snapshot_free_to_node(GtkSnapshot *s) {
    GskRenderNode *n = gtk_snapshot_to_node(s);
    g_object_unref(s);
    return n;
}
GdkPaintable *kg_node_paintable(GskRenderNode *take, const graphene_size_t *size);
GdkPaintable *gtk_snapshot_to_paintable(GtkSnapshot *s, const graphene_size_t *size) {
    return kg_node_paintable(gtk_snapshot_to_node(s), size);
}
GdkPaintable *gtk_snapshot_free_to_paintable(GtkSnapshot *s, const graphene_size_t *size) {
    GdkPaintable *p = gtk_snapshot_to_paintable(s, size);
    g_object_unref(s);
    return p;
}

/* What is drawn with it goes into a window. Apps make others for what they do more with. */
void kg_snapshot_live(GtkSnapshot *s) {
    S(s)->live = TRUE;
}
gboolean kg_snapshot_is_live(GtkSnapshot *s) {
    return S(s)->live;
}
/* Whether what is added now ends up as it is. */
gboolean kg_snapshot_is_plain(GtkSnapshot *s) {
    if (!S(s)->live || top(s)->transform)
        return FALSE;
    for (guint i = 1; i < S(s)->states->len; i++)
        if (g_array_index(S(s)->states, State, i).kind != SAVED)
            return FALSE;
    return TRUE;
}
/* Children draw themselves, so what comes after them is a picture of its own. */
void kg_snapshot_children(GtkSnapshot *s) {
    if (S(s)->split < 0)
        S(s)->split = g_array_index(S(s)->states, State, 0).nodes->len;
}
void kg_snapshot_split(GtkSnapshot *s, GskRenderNode **below, GskRenderNode **above) {
    GskRenderNode *all = gtk_snapshot_to_node(s);
    GPtrArray *nodes = top(s)->nodes;
    guint at = S(s)->split < 0 ? nodes->len : MIN((guint) S(s)->split, nodes->len);
    if (all)
        gsk_render_node_unref(all);
    *below = at ? gsk_container_node_new((GskRenderNode **) nodes->pdata, at) : NULL;
    *above = nodes->len > at ? gsk_container_node_new((GskRenderNode **) nodes->pdata + at, nodes->len - at) : NULL;
    g_object_unref(s);
}
