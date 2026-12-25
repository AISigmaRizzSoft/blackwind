/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Lines and curves: building them, reading them from SVG's notation, and finding places on them. */
#include "internal.h"
#include <math.h>
#include <pango/pangocairo.h>
#include <string.h>

typedef graphene_point_t P;
typedef struct {
    double x, y;
} V;
/* Each one starts where the last one ended. That point is in p[0]. */
typedef struct {
    GskPathOperation op;
    P p[4];
    float weight;
} Op;
typedef struct {
    Op *ops; /* the first one is a move */
    guint count;
    gboolean closed;
} Contour;
struct _GskPath {
    int refs;
    Contour *contours;
    guint count;
};
struct _GskPathBuilder {
    int refs;
    GArray *contours, *ops; /* ops of the one that isn't finished */
    P at;
};

static int points_of(GskPathOperation op) {
    return op == GSK_PATH_MOVE ? 1 : op == GSK_PATH_CLOSE || op == GSK_PATH_LINE ? 2 : op == GSK_PATH_CUBIC ? 4 : 3;
}
static P last(const Op *o) {
    return o->p[points_of(o->op) - 1];
}
static P point(double x, double y) {
    return (P) {x, y};
}

/* ---- Math on one curve ---- */

/* As p0 (1-t)^n + ..., with the weight of a conic */
static V place(const Op *o, double t) {
    double u = 1 - t;
    const P *p = o->p;
    switch (o->op) {
    case GSK_PATH_MOVE:
        return (V) {p[0].x, p[0].y};
    case GSK_PATH_CLOSE:
    case GSK_PATH_LINE:
        return (V) {p[0].x * u + p[1].x * t, p[0].y * u + p[1].y * t};
    case GSK_PATH_CUBIC: {
        double a = u * u * u, b = 3 * u * u * t, c = 3 * u * t * t, d = t * t * t;
        return (V) {a * p[0].x + b * p[1].x + c * p[2].x + d * p[3].x, a * p[0].y + b * p[1].y + c * p[2].y + d * p[3].y};
    }
    default: {
        double a = u * u, b = 2 * u * t * (o->op == GSK_PATH_CONIC ? o->weight : 1), c = t * t, s = a + b + c;
        return (V) {(a * p[0].x + b * p[1].x + c * p[2].x) / s, (a * p[0].y + b * p[1].y + c * p[2].y) / s};
    }
    }
}
/* How fast it goes where */
static V speed(const Op *o, double t) {
    double u = 1 - t;
    const P *p = o->p;
    switch (o->op) {
    case GSK_PATH_MOVE:
        return (V) {0, 0};
    case GSK_PATH_CLOSE:
    case GSK_PATH_LINE:
        return (V) {p[1].x - p[0].x, p[1].y - p[0].y};
    case GSK_PATH_CUBIC: {
        double a = 3 * u * u, b = 6 * u * t, c = 3 * t * t;
        return (V) {a * (p[1].x - p[0].x) + b * (p[2].x - p[1].x) + c * (p[3].x - p[2].x),
                    a * (p[1].y - p[0].y) + b * (p[2].y - p[1].y) + c * (p[3].y - p[2].y)};
    }
    default: {
        double w = o->op == GSK_PATH_CONIC ? o->weight : 1;
        double s = u * u + 2 * u * t * w + t * t, ds = 2 * (t - u) + 2 * w * (u - t);
        V v = place(o, t);
        double dx = 2 * (-u * p[0].x + (u - t) * w * p[1].x + t * p[2].x);
        double dy = 2 * (-u * p[0].y + (u - t) * w * p[1].y + t * p[2].y);
        return (V) {(dx - v.x * ds) / s, (dy - v.y * ds) / s};
    }
    }
}
/* The direction, also where a point is doubled and the speed is 0 */
static V direction(const Op *o, double t, gboolean end) {
    V v = speed(o, t);
    for (double e = 1e-4; hypot(v.x, v.y) < 1e-6 && e < 1; e *= 10)
        v = speed(o, end ? MAX(t - e, 0) : MIN(t + e, 1));
    double n = hypot(v.x, v.y);
    return n > 0 ? (V) {v.x / n, v.y / n} : (V) {1, 0};
}
static double length_to(const Op *o, double t) {
    static const double x[] = {0.1834346424956498, 0.5255324099163290, 0.7966664774136267, 0.9602898564975363};
    static const double w[] = {0.3626837833783620, 0.3137066458778873, 0.2223810344533745, 0.1012285362903763};
    double sum = 0;
    if (o->op == GSK_PATH_MOVE)
        return 0;
    if (points_of(o->op) == 2)
        return hypot(o->p[1].x - o->p[0].x, o->p[1].y - o->p[0].y) * t;
    int n = 8;
    for (int i = 0; i < n; i++)
        for (int k = 0; k < 8; k++) {
            double at = t * (i + 0.5 + (k & 1 ? 0.5 : -0.5) * x[k / 2]) / n;
            V v = speed(o, at);
            sum += w[k / 2] * hypot(v.x, v.y);
        }
    return sum * t / (2 * n);
}
static double t_at_length(const Op *o, double want) {
    double lo = 0, hi = 1, whole = length_to(o, 1);
    if (want <= 0 || whole <= 0)
        return 0;
    if (want >= whole)
        return 1;
    if (points_of(o->op) == 2)
        return want / whole;
    for (int i = 0; i < 24; i++) {
        double mid = (lo + hi) / 2;
        if (length_to(o, mid) < want)
            lo = mid;
        else
            hi = mid;
    }
    return (lo + hi) / 2;
}
static P mix(P a, P b, double t) {
    return point(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
}
/* In two at t */
static void split(const Op *o, double t, Op *a, Op *b) {
    Op s = *o;
    *a = *b = s;
    if (points_of(s.op) == 2) {
        a->p[1] = b->p[0] = mix(s.p[0], s.p[1], t);
    } else if (s.op == GSK_PATH_CUBIC) {
        P q = mix(s.p[0], s.p[1], t), r = mix(s.p[1], s.p[2], t), u = mix(s.p[2], s.p[3], t);
        P v = mix(q, r, t), w = mix(r, u, t), m = mix(v, w, t);
        a->p[1] = q, a->p[2] = v, a->p[3] = m;
        b->p[0] = m, b->p[1] = w, b->p[2] = u;
    } else if (points_of(s.op) == 3) {
        double w = s.op == GSK_PATH_CONIC ? s.weight : 1;
        double w1 = 1 - t + w * t, w2 = w * (1 - t) + t, wm = w1 * (1 - t) + w2 * t;
        P q = point((s.p[0].x * (1 - t) + w * s.p[1].x * t) / w1, (s.p[0].y * (1 - t) + w * s.p[1].y * t) / w1);
        P r = point((w * s.p[1].x * (1 - t) + s.p[2].x * t) / w2, (w * s.p[1].y * (1 - t) + s.p[2].y * t) / w2);
        V m = place(o, t);
        a->p[1] = q, a->p[2] = b->p[0] = point(m.x, m.y), b->p[1] = r;
        a->weight = w1 / sqrt(wm), b->weight = w2 / sqrt(wm);
    }
}
static Op part(const Op *o, double from, double to) {
    Op a, b, r = *o;
    if (to < 1)
        split(&r, to, &a, &b), r = a;
    if (from > 0 && to > 0)
        split(&r, from / to, &a, &b), r = b;
    if (r.op == GSK_PATH_CLOSE)
        r.op = GSK_PATH_LINE;
    return r;
}

/* ---- GskPathBuilder ---- */

static void add_op(GskPathBuilder *b, GskPathOperation op, const P *to, float weight) {
    if (!b->ops->len && op != GSK_PATH_MOVE) {
        Op start = {GSK_PATH_MOVE, {b->at}, 1};
        g_array_append_val(b->ops, start);
    }
    Op o = {.op = op, .weight = weight};
    if (op == GSK_PATH_MOVE) {
        o.p[0] = *to;
    } else {
        o.p[0] = b->at;
        memcpy(o.p + 1, to, sizeof(P) * (points_of(op) - 1));
    }
    g_array_append_val(b->ops, o);
    b->at = last(&o);
}
static void finish(GskPathBuilder *b) {
    if (!b->ops->len)
        return;
    Contour c = {.count = b->ops->len};
    c.closed = g_array_index(b->ops, Op, c.count - 1).op == GSK_PATH_CLOSE;
    c.ops = g_memdup2(b->ops->data, sizeof(Op) * c.count);
    g_array_append_val(b->contours, c);
    g_array_set_size(b->ops, 0);
}
GskPathBuilder *gsk_path_builder_new(void) {
    GskPathBuilder *b = g_new0(GskPathBuilder, 1);
    b->refs = 1;
    b->contours = g_array_new(FALSE, FALSE, sizeof(Contour));
    b->ops = g_array_new(FALSE, FALSE, sizeof(Op));
    return b;
}
GskPathBuilder *gsk_path_builder_ref(GskPathBuilder *b) {
    b->refs++;
    return b;
}
static void clear(GskPathBuilder *b) {
    for (guint i = 0; i < b->contours->len; i++)
        g_free(g_array_index(b->contours, Contour, i).ops);
    g_array_set_size(b->contours, 0);
    g_array_set_size(b->ops, 0);
}
void gsk_path_builder_unref(GskPathBuilder *b) {
    if (--b->refs)
        return;
    clear(b);
    g_array_unref(b->contours);
    g_array_unref(b->ops);
    g_free(b);
}
GskPath *gsk_path_builder_to_path(GskPathBuilder *b) {
    GskPath *p = g_new0(GskPath, 1);
    finish(b);
    p->refs = 1;
    p->count = b->contours->len;
    p->contours = g_memdup2(b->contours->data, sizeof(Contour) * p->count);
    g_array_set_size(b->contours, 0);
    b->at = point(0, 0);
    return p;
}
GskPath *gsk_path_builder_free_to_path(GskPathBuilder *b) {
    GskPath *p = gsk_path_builder_to_path(b);
    gsk_path_builder_unref(b);
    return p;
}
const P *gsk_path_builder_get_current_point(GskPathBuilder *b) {
    return &b->at;
}
void gsk_path_builder_move_to(GskPathBuilder *b, float x, float y) {
    finish(b);
    add_op(b, GSK_PATH_MOVE, &GRAPHENE_POINT_INIT(x, y), 1);
}
void gsk_path_builder_line_to(GskPathBuilder *b, float x, float y) {
    if (b->ops->len > 1 && b->at.x == x && b->at.y == y)
        return;
    add_op(b, GSK_PATH_LINE, &GRAPHENE_POINT_INIT(x, y), 1);
}
void gsk_path_builder_quad_to(GskPathBuilder *b, float x1, float y1, float x2, float y2) {
    add_op(b, GSK_PATH_QUAD, (P[]) {{x1, y1}, {x2, y2}}, 1);
}
void gsk_path_builder_cubic_to(GskPathBuilder *b, float x1, float y1, float x2, float y2, float x3, float y3) {
    add_op(b, GSK_PATH_CUBIC, (P[]) {{x1, y1}, {x2, y2}, {x3, y3}}, 1);
}
void gsk_path_builder_conic_to(GskPathBuilder *b, float x1, float y1, float x2, float y2, float weight) {
    g_return_if_fail(weight > 0);
    add_op(b, GSK_PATH_CONIC, (P[]) {{x1, y1}, {x2, y2}}, weight);
}
void gsk_path_builder_arc_to(GskPathBuilder *b, float x1, float y1, float x2, float y2) {
    gsk_path_builder_conic_to(b, x1, y1, x2, y2, M_SQRT1_2);
}
void gsk_path_builder_close(GskPathBuilder *b) {
    if (!b->ops->len)
        return;
    P start = g_array_index(b->ops, Op, 0).p[0];
    add_op(b, GSK_PATH_CLOSE, &start, 1);
    finish(b);
    b->at = start;
}
/* The same from where the last one ended */
#define X b->at.x
#define Y b->at.y
void gsk_path_builder_rel_move_to(GskPathBuilder *b, float x, float y) {
    gsk_path_builder_move_to(b, X + x, Y + y);
}
void gsk_path_builder_rel_line_to(GskPathBuilder *b, float x, float y) {
    gsk_path_builder_line_to(b, X + x, Y + y);
}
void gsk_path_builder_rel_quad_to(GskPathBuilder *b, float x1, float y1, float x2, float y2) {
    gsk_path_builder_quad_to(b, X + x1, Y + y1, X + x2, Y + y2);
}
void gsk_path_builder_rel_cubic_to(GskPathBuilder *b, float x1, float y1, float x2, float y2, float x3, float y3) {
    gsk_path_builder_cubic_to(b, X + x1, Y + y1, X + x2, Y + y2, X + x3, Y + y3);
}
void gsk_path_builder_rel_conic_to(GskPathBuilder *b, float x1, float y1, float x2, float y2, float weight) {
    gsk_path_builder_conic_to(b, X + x1, Y + y1, X + x2, Y + y2, weight);
}
void gsk_path_builder_rel_arc_to(GskPathBuilder *b, float x1, float y1, float x2, float y2) {
    gsk_path_builder_arc_to(b, X + x1, Y + y1, X + x2, Y + y2);
}
/* A part of an ellipse, given by where it ends: as the appendix of SVG 1.1 says it */
void gsk_path_builder_svg_arc_to(GskPathBuilder *b, float rx_, float ry_, float turn, gboolean large, gboolean sweep, float x,
                                 float y) {
    double rx = fabs(rx_), ry = fabs(ry_), f = turn * G_PI / 180, c = cos(f), s = sin(f), x0 = X, y0 = Y;
    if (x0 == x && y0 == y)
        return;
    if (rx == 0 || ry == 0) {
        gsk_path_builder_line_to(b, x, y);
        return;
    }
    double dx = (x0 - x) / 2, dy = (y0 - y) / 2, u = c * dx + s * dy, v = -s * dx + c * dy;
    double too_far = u * u / (rx * rx) + v * v / (ry * ry);
    if (too_far > 1)
        rx *= sqrt(too_far), ry *= sqrt(too_far);
    double below = rx * rx * v * v + ry * ry * u * u;
    double k = sqrt(MAX(rx * rx * ry * ry - below, 0) / below) * (!large == !sweep ? -1 : 1);
    double cu = k * rx * v / ry, cv = -k * ry * u / rx;
    double cx = c * cu - s * cv + (x0 + x) / 2, cy = s * cu + c * cv + (y0 + y) / 2;
    double a = atan2((v - cv) / ry, (u - cu) / rx), e = atan2((-v - cv) / ry, (-u - cu) / rx), d = e - a;
    if (sweep && d < 0)
        d += 2 * G_PI;
    if (!sweep && d > 0)
        d -= 2 * G_PI;
    int n = MAX((int) ceil(fabs(d) / (G_PI / 2) - 1e-6), 1);
    double half = d / n / 2, w = cos(half);
    for (int i = 0; i < n; i++) {
        double m = a + half * (2 * i + 1), t = a + half * (2 * i + 2);
        double mx = rx * cos(m) / w, my = ry * sin(m) / w, tx = rx * cos(t), ty = ry * sin(t);
        gboolean end = i == n - 1;
        gsk_path_builder_conic_to(b, cx + c * mx - s * my, cy + s * mx + c * my, end ? x : cx + c * tx - s * ty,
                                  end ? y : cy + s * tx + c * ty, w);
    }
}
void gsk_path_builder_rel_svg_arc_to(GskPathBuilder *b, float rx, float ry, float turn, gboolean large, gboolean sweep, float x,
                                     float y) {
    gsk_path_builder_svg_arc_to(b, rx, ry, turn, large, sweep, X + x, Y + y);
}
/* Rounds the corner at x1, y1, as arcTo() of a canvas in HTML does. */
void gsk_path_builder_html_arc_to(GskPathBuilder *b, float x1, float y1, float x2, float y2, float radius) {
    double ax = X - x1, ay = Y - y1, bx = x2 - x1, by = y2 - y1, a = hypot(ax, ay), c = hypot(bx, by);
    double cross = ax * by - ay * bx;
    if (radius <= 0 || a < 1e-9 || c < 1e-9 || fabs(cross) < 1e-6 * a * c) {
        gsk_path_builder_line_to(b, x1, y1);
        return;
    }
    double angle = acos(CLAMP((ax * bx + ay * by) / (a * c), -1, 1)), far = radius / tan(angle / 2);
    gsk_path_builder_line_to(b, x1 + ax / a * far, y1 + ay / a * far);
    gsk_path_builder_conic_to(b, x1, y1, x1 + bx / c * far, y1 + by / c * far, sin(angle / 2));
}
void gsk_path_builder_rel_html_arc_to(GskPathBuilder *b, float x1, float y1, float x2, float y2, float radius) {
    gsk_path_builder_html_arc_to(b, X + x1, Y + y1, X + x2, Y + y2, radius);
}
#undef X
#undef Y

/* Whole shapes stay out of the way of the current point. */
static void add_contour(GskPathBuilder *b, Contour c) {
    finish(b);
    b->at = last(&c.ops[c.count - 1]);
    g_array_append_val(b->contours, c);
}
void gsk_path_builder_add_path(GskPathBuilder *b, GskPath *p) {
    for (guint i = 0; i < p->count; i++) {
        Contour c = p->contours[i];
        c.ops = g_memdup2(c.ops, sizeof(Op) * c.count);
        add_contour(b, c);
    }
}
void gsk_path_builder_add_reverse_path(GskPathBuilder *b, GskPath *p) {
    for (guint i = p->count; i-- > 0;) {
        const Contour *c = &p->contours[i];
        P start = last(&c->ops[c->count - 1]);
        gsk_path_builder_move_to(b, start.x, start.y);
        for (guint k = c->count; k-- > 1;) {
            const Op *o = &c->ops[k];
            int n = points_of(o->op);
            P back[3];
            for (int j = 0; j < n - 1; j++)
                back[j] = o->p[n - 2 - j];
            /* The line that closed it comes first now. */
            if (o->op == GSK_PATH_CLOSE && o->p[0].x == o->p[1].x && o->p[0].y == o->p[1].y)
                continue;
            add_op(b, o->op == GSK_PATH_CLOSE ? GSK_PATH_LINE : o->op, back, o->weight);
        }
        if (c->closed)
            gsk_path_builder_close(b);
        else
            finish(b);
    }
}
void gsk_path_builder_add_cairo_path(GskPathBuilder *b, const cairo_path_t *p) {
    for (int i = 0; i < p->num_data; i += p->data[i].header.length) {
        const cairo_path_data_t *d = &p->data[i];
        switch (d->header.type) {
        case CAIRO_PATH_MOVE_TO:
            gsk_path_builder_move_to(b, d[1].point.x, d[1].point.y);
            break;
        case CAIRO_PATH_LINE_TO:
            gsk_path_builder_line_to(b, d[1].point.x, d[1].point.y);
            break;
        case CAIRO_PATH_CURVE_TO:
            gsk_path_builder_cubic_to(b, d[1].point.x, d[1].point.y, d[2].point.x, d[2].point.y, d[3].point.x, d[3].point.y);
            break;
        case CAIRO_PATH_CLOSE_PATH:
            gsk_path_builder_close(b);
        }
    }
    /* Cairo moves after it closes. That is no contour. */
    if (b->ops->len == 1)
        g_array_set_size(b->ops, 0);
}
static cairo_t *nowhere(void) {
    cairo_surface_t *s = cairo_image_surface_create(CAIRO_FORMAT_A8, 1, 1);
    cairo_t *c = cairo_create(s);
    cairo_surface_destroy(s);
    return c;
}
void gsk_path_builder_add_layout(GskPathBuilder *b, PangoLayout *l) {
    cairo_t *c = nowhere();
    cairo_set_tolerance(c, 0.05);
    pango_cairo_layout_path(c, l);
    cairo_path_t *p = cairo_copy_path(c);
    gsk_path_builder_add_cairo_path(b, p);
    cairo_path_destroy(p);
    cairo_destroy(c);
}
void gsk_path_builder_add_rect(GskPathBuilder *b, const graphene_rect_t *r_) {
    graphene_rect_t r;
    graphene_rect_normalize_r(r_, &r);
    float x = r.origin.x, y = r.origin.y, w = r.size.width, h = r.size.height;
    gsk_path_builder_move_to(b, x, y);
    add_op(b, GSK_PATH_LINE, &GRAPHENE_POINT_INIT(x + w, y), 1);
    add_op(b, GSK_PATH_LINE, &GRAPHENE_POINT_INIT(x + w, y + h), 1);
    add_op(b, GSK_PATH_LINE, &GRAPHENE_POINT_INIT(x, y + h), 1);
    gsk_path_builder_close(b);
}
void gsk_path_builder_add_rounded_rect(GskPathBuilder *b, const GskRoundedRect *r) {
    float x = r->bounds.origin.x, y = r->bounds.origin.y, x2 = x + r->bounds.size.width, y2 = y + r->bounds.size.height;
    const graphene_size_t *c = r->corner;
    gsk_path_builder_move_to(b, x + c[0].width, y);
    gsk_path_builder_line_to(b, x2 - c[1].width, y);
    gsk_path_builder_arc_to(b, x2, y, x2, y + c[1].height);
    gsk_path_builder_line_to(b, x2, y2 - c[2].height);
    gsk_path_builder_arc_to(b, x2, y2, x2 - c[2].width, y2);
    gsk_path_builder_line_to(b, x + c[3].width, y2);
    gsk_path_builder_arc_to(b, x, y2, x, y2 - c[3].height);
    gsk_path_builder_line_to(b, x, y + c[0].height);
    gsk_path_builder_arc_to(b, x, y, x + c[0].width, y);
    gsk_path_builder_close(b);
}
void gsk_path_builder_add_circle(GskPathBuilder *b, const P *at, float r) {
    float x = at->x, y = at->y;
    gsk_path_builder_move_to(b, x + r, y);
    gsk_path_builder_arc_to(b, x + r, y + r, x, y + r);
    gsk_path_builder_arc_to(b, x - r, y + r, x - r, y);
    gsk_path_builder_arc_to(b, x - r, y - r, x, y - r);
    gsk_path_builder_arc_to(b, x + r, y - r, x + r, y);
    gsk_path_builder_close(b);
}

/* ---- GskPath ---- */

GskPath *gsk_path_ref(GskPath *p) {
    p->refs++;
    return p;
}
void gsk_path_unref(GskPath *p) {
    if (--p->refs)
        return;
    for (guint i = 0; i < p->count; i++)
        g_free(p->contours[i].ops);
    g_free(p->contours);
    g_free(p);
}
gboolean gsk_path_is_empty(GskPath *p) {
    return !p->count;
}
gboolean gsk_path_is_closed(GskPath *p) {
    return p->count == 1 && p->contours[0].closed;
}
static void put(GString *s, const char *letter, const P *p, int n) {
    char x[G_ASCII_DTOSTR_BUF_SIZE];
    if (s->len)
        g_string_append_c(s, ' ');
    g_string_append(s, letter);
    for (int i = 0; i < n; i++) {
        g_string_append_printf(s, "%s%s", i ? ", " : " ", g_ascii_formatd(x, sizeof x, "%g", p[i].x));
        g_string_append_printf(s, " %s", g_ascii_formatd(x, sizeof x, "%g", p[i].y));
    }
}
void gsk_path_print(GskPath *p, GString *s) {
    char x[G_ASCII_DTOSTR_BUF_SIZE];
    for (guint i = 0; i < p->count; i++)
        for (guint k = 0; k < p->contours[i].count; k++) {
            const Op *o = &p->contours[i].ops[k];
            static const char *const letters[] = {"M", "Z", "L", "Q", "C", "O"};
            if (o->op == GSK_PATH_MOVE)
                put(s, "M", o->p, 1);
            else
                put(s, letters[o->op], o->p + 1, o->op == GSK_PATH_CLOSE ? 0 : points_of(o->op) - 1);
            if (o->op == GSK_PATH_CONIC)
                g_string_append_printf(s, ", %s", g_ascii_formatd(x, sizeof x, "%g", o->weight));
        }
}
char *gsk_path_to_string(GskPath *p) {
    GString *s = g_string_new(NULL);
    gsk_path_print(p, s);
    return g_string_free(s, FALSE);
}

static void skip(const char **s) {
    while (g_ascii_isspace(**s) || **s == ',')
        (*s)++;
}
static gboolean number(const char **s, double *v) {
    char *end;
    skip(s);
    if (!g_ascii_isdigit(**s) && !strchr("+-.", **s))
        return FALSE;
    *v = g_ascii_strtod(*s, &end);
    gboolean ok = end != *s;
    *s = end;
    return ok;
}
/* What SVG has for the "d" of a path, with O for conics */
GskPath *gsk_path_parse(const char *s) {
    GskPathBuilder *b = gsk_path_builder_new();
    char op = 0, before = 0;
    P control = {0, 0};
    skip(&s);
    while (*s) {
        double v[7];
        gboolean again = !g_ascii_isalpha(*s);
        if (!again)
            op = *s++;
        char u = g_ascii_toupper(op);
        int n = u == 'M' || u == 'L' || u == 'T' ? 2 : u == 'H' || u == 'V' ? 1 : u == 'C' ? 6 : u == 'S' || u == 'Q' ? 4
                : u == 'O' ? 5 : u == 'A' ? 7 : u == 'Z' ? 0 : -1;
        if (n < 0 || (again && !n) || (!before && u != 'M'))
            goto bad;
        for (int i = 0; i < n; i++)
            if (u == 'A' && (i == 3 || i == 4)) { /* these may stick together */
                skip(&s);
                if (*s != '0' && *s != '1')
                    goto bad;
                v[i] = *s++ == '1';
            } else if (!number(&s, &v[i])) {
                goto bad;
            }
        P at = b->at;
        if (op != u) {
            if (u == 'A')
                v[5] += at.x, v[6] += at.y;
            else if (u == 'V')
                v[0] += at.y;
            else if (u == 'H')
                v[0] += at.x;
            else
                for (int i = 0; i + 1 < n; i += 2)
                    v[i] += at.x, v[i + 1] += at.y;
        }
        gboolean cubic = before == 'C' || before == 'S', quad = before == 'Q' || before == 'T';
        P mirror = point(2 * at.x - control.x, 2 * at.y - control.y);
        switch (u) {
        case 'M':
            gsk_path_builder_move_to(b, v[0], v[1]);
            op = op == u ? 'L' : 'l'; /* more pairs are lines */
            break;
        case 'L':
            gsk_path_builder_line_to(b, v[0], v[1]);
            break;
        case 'H':
            gsk_path_builder_line_to(b, v[0], at.y);
            break;
        case 'V':
            gsk_path_builder_line_to(b, at.x, v[0]);
            break;
        case 'C':
            gsk_path_builder_cubic_to(b, v[0], v[1], v[2], v[3], v[4], v[5]);
            control = point(v[2], v[3]);
            break;
        case 'S':
            mirror = cubic ? mirror : at;
            gsk_path_builder_cubic_to(b, mirror.x, mirror.y, v[0], v[1], v[2], v[3]);
            control = point(v[0], v[1]);
            break;
        case 'Q':
            gsk_path_builder_quad_to(b, v[0], v[1], v[2], v[3]);
            control = point(v[0], v[1]);
            break;
        case 'T':
            control = quad ? mirror : at;
            gsk_path_builder_quad_to(b, control.x, control.y, v[0], v[1]);
            break;
        case 'O':
            if (v[4] <= 0)
                goto bad;
            gsk_path_builder_conic_to(b, v[0], v[1], v[2], v[3], v[4]);
            break;
        case 'A':
            gsk_path_builder_svg_arc_to(b, v[0], v[1], v[2], v[3], v[4], v[5], v[6]);
            break;
        case 'Z':
            gsk_path_builder_close(b);
        }
        before = u;
        skip(&s);
    }
    return gsk_path_builder_free_to_path(b);
bad:
    gsk_path_builder_unref(b);
    return NULL;
}

/* Kinds that aren't wanted become simpler ones, within half a pixel. */
static gboolean give(const Op *o, GskPathForeachFlags flags, GskPathForeachFunc f, gpointer data) {
    if (o->op == GSK_PATH_CONIC && !(flags & GSK_PATH_FOREACH_ALLOW_CONIC)) {
        /* An eighth of a circle at a time is close to a cubic. */
        if (flags & (GSK_PATH_FOREACH_ALLOW_CUBIC | GSK_PATH_FOREACH_ALLOW_QUAD)) {
            int n = flags & GSK_PATH_FOREACH_ALLOW_CUBIC ? 2 : 8;
            for (int i = 0; i < n; i++) {
                Op q = part(o, (double) i / n, (double) (i + 1) / n);
                double k = n == 2 ? 4.0 / 3 * q.weight / (1 + q.weight) : 0;
                P c[] = {q.p[0], n == 2 ? mix(q.p[0], q.p[1], k) : q.p[1], n == 2 ? mix(q.p[2], q.p[1], k) : q.p[2], q.p[2]};
                if (!f(n == 2 ? GSK_PATH_CUBIC : GSK_PATH_QUAD, c, n == 2 ? 4 : 3, 0, data))
                    return FALSE;
            }
            return TRUE;
        }
    } else if (o->op == GSK_PATH_QUAD && !(flags & GSK_PATH_FOREACH_ALLOW_QUAD)) {
        if (flags & GSK_PATH_FOREACH_ALLOW_CUBIC) {
            P c[] = {o->p[0], mix(o->p[0], o->p[1], 2.0 / 3), mix(o->p[2], o->p[1], 2.0 / 3), o->p[2]};
            return f(GSK_PATH_CUBIC, c, 4, 0, data);
        }
    } else if (o->op != GSK_PATH_CUBIC || flags & GSK_PATH_FOREACH_ALLOW_CUBIC) {
        return f(o->op, o->p, points_of(o->op), o->op == GSK_PATH_CONIC ? o->weight : 0, data);
    }
    double wide = 0;
    for (int i = 1; i < points_of(o->op); i++)
        wide += hypot(o->p[i].x - o->p[i - 1].x, o->p[i].y - o->p[i - 1].y);
    int n = CLAMP((int) ceil(sqrt(wide)), 4, 200);
    P from = o->p[0];
    for (int i = 1; i <= n; i++) {
        V v = place(o, (double) i / n);
        P line[] = {from, i == n ? last(o) : point(v.x, v.y)};
        if (!f(GSK_PATH_LINE, line, 2, 0, data))
            return FALSE;
        from = line[1];
    }
    return TRUE;
}
gboolean gsk_path_foreach(GskPath *p, GskPathForeachFlags flags, GskPathForeachFunc f, gpointer data) {
    for (guint i = 0; i < p->count; i++)
        for (guint k = 0; k < p->contours[i].count; k++)
            if (!give(&p->contours[i].ops[k], flags, f, data))
                return FALSE;
    return TRUE;
}
static gboolean to_cairo(GskPathOperation op, const P *p, gsize n, float weight, gpointer c) {
    if (op == GSK_PATH_MOVE)
        cairo_move_to(c, p[0].x, p[0].y);
    else if (op == GSK_PATH_LINE)
        cairo_line_to(c, p[1].x, p[1].y);
    else if (op == GSK_PATH_CUBIC)
        cairo_curve_to(c, p[1].x, p[1].y, p[2].x, p[2].y, p[3].x, p[3].y);
    else
        cairo_close_path(c);
    return TRUE;
}
void gsk_path_to_cairo(GskPath *p, cairo_t *c) {
    gsk_path_foreach(p, GSK_PATH_FOREACH_ALLOW_CUBIC, to_cairo, c);
}
gboolean gsk_path_get_bounds(GskPath *p, graphene_rect_t *r) {
    double x = HUGE_VAL, y = HUGE_VAL, x2 = -HUGE_VAL, y2 = -HUGE_VAL;
    for (guint i = 0; i < p->count; i++)
        for (guint k = 0; k < p->contours[i].count; k++) {
            const Op *o = &p->contours[i].ops[k];
            for (int j = 0; j < points_of(o->op); j++) {
                x = MIN(x, o->p[j].x), y = MIN(y, o->p[j].y);
                x2 = MAX(x2, o->p[j].x), y2 = MAX(y2, o->p[j].y);
            }
        }
    *r = p->count ? GRAPHENE_RECT_INIT(x, y, x2 - x, y2 - y) : *graphene_rect_zero();
    return p->count > 0;
}
gboolean gsk_path_get_stroke_bounds(GskPath *p, const GskStroke *s, graphene_rect_t *r) {
    cairo_t *c = nowhere();
    double x, y, x2, y2;
    gsk_path_to_cairo(p, c);
    gsk_stroke_to_cairo(s, c);
    cairo_stroke_extents(c, &x, &y, &x2, &y2);
    cairo_destroy(c);
    *r = GRAPHENE_RECT_INIT(x, y, x2 - x, y2 - y);
    return p->count > 0;
}
gboolean gsk_path_in_fill(GskPath *p, const P *at, GskFillRule rule) {
    cairo_t *c = nowhere();
    cairo_set_fill_rule(c, rule == GSK_FILL_RULE_EVEN_ODD ? CAIRO_FILL_RULE_EVEN_ODD : CAIRO_FILL_RULE_WINDING);
    gsk_path_to_cairo(p, c);
    gboolean in = cairo_in_fill(c, at->x, at->y);
    cairo_destroy(c);
    return in;
}

/* ---- Places on a path ---- */

typedef struct {
    gsize contour, idx;
    float t;
} Spot;
G_STATIC_ASSERT(sizeof(Spot) <= sizeof(GskPathPoint));
#define SPOT(p) ((Spot *) (p))

static const Op *op_at(GskPath *p, const GskPathPoint *at) {
    const Spot *s = (const Spot *) at;
    if (s->contour >= p->count || s->idx >= p->contours[s->contour].count)
        return NULL;
    return &p->contours[s->contour].ops[s->idx];
}
static void set_spot(GskPathPoint *to, gsize contour, gsize idx, float t) {
    memset(to, 0, sizeof *to);
    *SPOT(to) = (Spot) {contour, idx, t};
}
GskPathPoint *gsk_path_point_copy(GskPathPoint *p) {
    GskPathPoint *c = g_new(GskPathPoint, 1);
    *c = *p;
    return c;
}
void gsk_path_point_free(GskPathPoint *p) {
    g_free(p);
}
int gsk_path_point_compare(const GskPathPoint *a_, const GskPathPoint *b_) {
    Spot a = *SPOT(a_), b = *SPOT(b_);
    /* The end of one is the start of the next. */
    if (a.t == 1)
        a.idx++, a.t = 0;
    if (b.t == 1)
        b.idx++, b.t = 0;
    return a.contour != b.contour ? (a.contour < b.contour ? -1 : 1) : a.idx != b.idx ? (a.idx < b.idx ? -1 : 1)
           : a.t != b.t ? (a.t < b.t ? -1 : 1) : 0;
}
gboolean gsk_path_point_equal(const GskPathPoint *a, const GskPathPoint *b) {
    return !gsk_path_point_compare(a, b);
}
gboolean gsk_path_get_start_point(GskPath *p, GskPathPoint *r) {
    if (p->count)
        set_spot(r, 0, p->contours[0].count > 1, 0);
    return p->count > 0;
}
gboolean gsk_path_get_end_point(GskPath *p, GskPathPoint *r) {
    if (p->count)
        set_spot(r, p->count - 1, p->contours[p->count - 1].count - 1, 1);
    return p->count > 0;
}
static double far(const Op *o, double t, const P *to) {
    V v = place(o, t);
    return hypot(v.x - to->x, v.y - to->y);
}
gboolean gsk_path_get_closest_point(GskPath *p, const P *to, float threshold, GskPathPoint *r, float *distance) {
    double best = HUGE_VAL;
    for (guint i = 0; i < p->count; i++)
        for (guint k = p->contours[i].count > 1; k < p->contours[i].count; k++) {
            const Op *o = &p->contours[i].ops[k];
            int n = points_of(o->op) == 2 ? 1 : 24, near = 0;
            double d = HUGE_VAL, t;
            for (int j = 0; j <= n; j++) {
                double e = far(o, (double) j / n, to);
                if (e < d)
                    d = e, near = j;
            }
            if (points_of(o->op) == 2) {
                V v = speed(o, 0);
                double l = v.x * v.x + v.y * v.y;
                t = l > 0 ? CLAMP(((to->x - o->p[0].x) * v.x + (to->y - o->p[0].y) * v.y) / l, 0, 1) : 0;
            } else {
                double lo = MAX(near - 1.0, 0) / n, hi = MIN(near + 1.0, n) / n;
                for (int j = 0; j < 40; j++) {
                    double a = lo + (hi - lo) / 3, b = hi - (hi - lo) / 3;
                    if (far(o, a, to) < far(o, b, to))
                        hi = b;
                    else
                        lo = a;
                }
                t = (lo + hi) / 2;
            }
            d = far(o, t, to);
            if (d < best && d <= threshold) {
                best = d;
                set_spot(r, i, k, t);
            }
        }
    if (distance && best < HUGE_VAL)
        *distance = best;
    return best < HUGE_VAL;
}
void gsk_path_point_get_position(const GskPathPoint *at, GskPath *p, P *out) {
    const Op *o = op_at(p, at);
    g_return_if_fail(o);
    V v = place(o, SPOT(at)->t);
    *out = point(v.x, v.y);
}
/* The curve on the wanted side of the place: they differ at a corner. */
static const Op *side(const GskPathPoint *at, GskPath *p, gboolean after, double *t) {
    Spot s = *SPOT(at);
    if (!op_at(p, at))
        return NULL;
    const Contour *c = &p->contours[s.contour];
    if (after && s.t >= 1) {
        if (s.idx + 1 < c->count)
            s.idx++, s.t = 0;
        else if (c->closed && c->count > 1)
            s.idx = 1, s.t = 0;
    } else if (!after && s.t <= 0) {
        if (s.idx > 1)
            s.idx--, s.t = 1;
        else if (c->closed && c->count > 1)
            s.idx = c->count - 1, s.t = 1;
    }
    /* A line that closes nothing says nothing. */
    if (c->ops[s.idx].op == GSK_PATH_CLOSE && length_to(&c->ops[s.idx], 1) < 1e-6 && c->count > 2)
        s.idx = after ? 1 : s.idx - 1, s.t = !after;
    *t = s.t;
    return &c->ops[s.idx];
}
static V way(const GskPathPoint *at, GskPath *p, GskPathDirection d) {
    gboolean after = d == GSK_PATH_TO_END || d == GSK_PATH_FROM_END;
    double t = 0;
    const Op *o = side(at, p, after, &t);
    V v = o ? direction(o, t, !after) : (V) {1, 0};
    return d == GSK_PATH_TO_START || d == GSK_PATH_FROM_END ? (V) {-v.x, -v.y} : v;
}
void gsk_path_point_get_tangent(const GskPathPoint *at, GskPath *p, GskPathDirection d, graphene_vec2_t *out) {
    V v = way(at, p, d);
    graphene_vec2_init(out, v.x, v.y);
}
float gsk_path_point_get_rotation(const GskPathPoint *at, GskPath *p, GskPathDirection d) {
    V v = way(at, p, d);
    return atan2(v.y, v.x) * 180 / G_PI;
}
float gsk_path_point_get_curvature(const GskPathPoint *at, GskPath *p, GskPathDirection d, P *center) {
    double t = 0, e = 1e-4;
    const Op *o = side(at, p, d == GSK_PATH_TO_END || d == GSK_PATH_FROM_END, &t);
    if (!o || points_of(o->op) < 3)
        return 0;
    double a = MAX(t - e, 0), b = MIN(t + e, 1);
    V v = speed(o, t), q = speed(o, a), r = speed(o, b), w = {(r.x - q.x) / (b - a), (r.y - q.y) / (b - a)};
    double n = hypot(v.x, v.y);
    if (n < 1e-9)
        return 0;
    double k = (v.x * w.y - v.y * w.x) / (n * n * n);
    if (center && fabs(k) > 1e-9) {
        V at = place(o, t);
        *center = point(at.x - v.y / n / k, at.y + v.x / n / k);
    }
    return fabs(k) > 1e-9 ? k : 0;
}
void gsk_path_builder_add_segment(GskPathBuilder *b, GskPath *p, const GskPathPoint *from, const GskPathPoint *to) {
    Spot s = *SPOT(from), e = *SPOT(to);
    gboolean around = gsk_path_point_compare(from, to) >= 0;
    g_return_if_fail(op_at(p, from) && op_at(p, to));
    if (around && s.contour == e.contour && !p->contours[s.contour].closed && gsk_path_point_equal(from, to))
        return;
    gsize contour = s.contour;
    V start = place(op_at(p, from), s.t);
    gsk_path_builder_move_to(b, start.x, start.y);
    /* On to the end, over all that is between them, and past the end of the path if it is before the start */
    for (guint rounds = 0; rounds <= p->count + 1; rounds++) {
        const Contour *c = &p->contours[contour];
        gsize first = rounds ? 1 : MAX(s.idx, 1);
        gboolean here = contour == e.contour && !(rounds == 0 && around);
        gsize end = here ? e.idx : c->count - 1;
        if (rounds && !(c->closed && contour == s.contour && p->count == 1))
            gsk_path_builder_move_to(b, c->ops[0].p[0].x, c->ops[0].p[0].y);
        for (gsize i = first; i <= end && i < c->count; i++) {
            double a = !rounds && i == s.idx ? s.t : 0, z = here && i == e.idx ? e.t : 1;
            if (z <= a)
                continue;
            Op o = part(&c->ops[i], a, z);
            if (o.op == GSK_PATH_LINE && length_to(&o, 1) == 0)
                continue;
            add_op(b, o.op, o.p + 1, o.weight);
        }
        if (here)
            break;
        contour = around && c->closed && contour == e.contour ? contour : (contour + 1) % p->count;
    }
    finish(b);
}

/* ---- How long it is ---- */

struct _GskPathMeasure {
    int refs;
    GskPath *path;
    float tolerance;
    double length, *until; /* the length up to the end of each op */
};
GskPathMeasure *gsk_path_measure_new_with_tolerance(GskPath *p, float tolerance) {
    GskPathMeasure *m = g_new0(GskPathMeasure, 1);
    guint n = 0, all = 0;
    m->refs = 1;
    m->path = gsk_path_ref(p);
    m->tolerance = tolerance;
    for (guint i = 0; i < p->count; i++)
        all += p->contours[i].count;
    m->until = g_new(double, all + 1);
    for (guint i = 0; i < p->count; i++)
        for (guint k = 0; k < p->contours[i].count; k++)
            m->until[n++] = m->length += length_to(&p->contours[i].ops[k], 1);
    return m;
}
GskPathMeasure *gsk_path_measure_new(GskPath *p) {
    return gsk_path_measure_new_with_tolerance(p, 0.5);
}
GskPathMeasure *gsk_path_measure_ref(GskPathMeasure *m) {
    m->refs++;
    return m;
}
void gsk_path_measure_unref(GskPathMeasure *m) {
    if (--m->refs)
        return;
    gsk_path_unref(m->path);
    g_free(m->until);
    g_free(m);
}
GskPath *gsk_path_measure_get_path(GskPathMeasure *m) {
    return m->path;
}
float gsk_path_measure_get_tolerance(GskPathMeasure *m) {
    return m->tolerance;
}
float gsk_path_measure_get_length(GskPathMeasure *m) {
    return m->length;
}
gboolean gsk_path_measure_get_point(GskPathMeasure *m, float distance, GskPathPoint *r) {
    GskPath *p = m->path;
    guint n = 0;
    double want = CLAMP((double) distance, 0, m->length), before = 0;
    if (!p->count)
        return FALSE;
    for (guint i = 0; i < p->count; i++)
        for (guint k = 0; k < p->contours[i].count; k++, n++) {
            if (p->contours[i].ops[k].op != GSK_PATH_MOVE && want <= m->until[n]) {
                set_spot(r, i, k, t_at_length(&p->contours[i].ops[k], want - before));
                return TRUE;
            }
            before = m->until[n];
        }
    return gsk_path_get_end_point(p, r);
}
float gsk_path_point_get_distance(const GskPathPoint *at, GskPathMeasure *m) {
    const Op *o = op_at(m->path, at);
    guint n = SPOT(at)->idx;
    g_return_val_if_fail(o, 0);
    for (gsize i = 0; i < SPOT(at)->contour; i++)
        n += m->path->contours[i].count;
    return (n ? m->until[n - 1] : 0) + length_to(o, SPOT(at)->t);
}

/* ---- GskStroke ---- */

struct _GskStroke {
    float width, miter, offset, *dash;
    gsize n_dash;
    GskLineCap cap;
    GskLineJoin join;
};
GskStroke *gsk_stroke_new(float width) {
    GskStroke *s = g_new0(GskStroke, 1);
    s->width = width;
    s->miter = 4;
    return s;
}
GskStroke *gsk_stroke_copy(const GskStroke *o) {
    GskStroke *s = g_memdup2(o, sizeof *o);
    s->dash = g_memdup2(o->dash, sizeof(float) * o->n_dash);
    return s;
}
void gsk_stroke_free(GskStroke *s) {
    if (s)
        g_free(s->dash);
    g_free(s);
}
gboolean gsk_stroke_equal(gconstpointer a_, gconstpointer b_) {
    const GskStroke *a = a_, *b = b_;
    return a->width == b->width && a->miter == b->miter && a->offset == b->offset && a->cap == b->cap && a->join == b->join &&
           a->n_dash == b->n_dash && (!a->n_dash || !memcmp(a->dash, b->dash, sizeof(float) * a->n_dash));
}
void gsk_stroke_set_line_width(GskStroke *s, float v) {
    s->width = v;
}
float gsk_stroke_get_line_width(const GskStroke *s) {
    return s->width;
}
void gsk_stroke_set_line_cap(GskStroke *s, GskLineCap v) {
    s->cap = v;
}
GskLineCap gsk_stroke_get_line_cap(const GskStroke *s) {
    return s->cap;
}
void gsk_stroke_set_line_join(GskStroke *s, GskLineJoin v) {
    s->join = v;
}
GskLineJoin gsk_stroke_get_line_join(const GskStroke *s) {
    return s->join;
}
void gsk_stroke_set_miter_limit(GskStroke *s, float v) {
    s->miter = v;
}
float gsk_stroke_get_miter_limit(const GskStroke *s) {
    return s->miter;
}
void gsk_stroke_set_dash(GskStroke *s, const float *dash, gsize n) {
    float *new = n ? g_memdup2(dash, sizeof(float) * n) : NULL;
    g_free(s->dash);
    s->dash = new;
    s->n_dash = n;
}
const float *gsk_stroke_get_dash(const GskStroke *s, gsize *n) {
    if (n)
        *n = s->n_dash;
    return s->dash;
}
void gsk_stroke_set_dash_offset(GskStroke *s, float v) {
    s->offset = v;
}
float gsk_stroke_get_dash_offset(const GskStroke *s) {
    return s->offset;
}
void gsk_stroke_to_cairo(const GskStroke *s, cairo_t *c) {
    double *d = g_new(double, s->n_dash + 1);
    for (gsize i = 0; i < s->n_dash; i++)
        d[i] = s->dash[i];
    cairo_set_line_width(c, s->width);
    cairo_set_line_cap(c, (cairo_line_cap_t) s->cap);
    cairo_set_line_join(c, (cairo_line_join_t) s->join);
    cairo_set_miter_limit(c, s->miter);
    cairo_set_dash(c, d, s->n_dash, s->offset);
    g_free(d);
}
