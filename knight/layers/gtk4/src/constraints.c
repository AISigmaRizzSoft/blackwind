/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* A layout from rules such as "this one's end is that one's start minus 12". */
#include "internal.h"
#include <math.h>
#include <string.h>

#define C(c) GTK_CONSTRAINT_P(c)
#define G(g) GTK_CONSTRAINT_GUIDE_P(g)
#define CL(l) GTK_CONSTRAINT_LAYOUT_P(l)

/* ---- Finding values that fit the rules best ---- */

/* Rules have ranks. One of a higher rank is never broken to please any number of lower ones. */
enum { MUST, STRONG, MEDIUM, MILD, WHIM, RANKS };
typedef struct {
    double *of; /* what each value counts */
    double is;
    GtkConstraintRelation relation;
    int rank;
    double weight;
} Rule;
typedef struct {
    int values;
    GArray *rules;
} Rules;

static void rules_free(Rules *r) {
    for (guint i = 0; i < r->rules->len; i++)
        g_free(g_array_index(r->rules, Rule, i).of);
    g_array_unref(r->rules);
}
/* Which column to improve with, by the first rank that isn't settled */
static gboolean improves(const double *cost, int columns, int c) {
    for (int k = 0; k < RANKS; k++) {
        double v = cost[k * columns + c];
        if (fabs(v) > 1e-7)
            return v < 0;
    }
    return FALSE;
}
/* The simplex method. Every value is the difference of two that aren't negative, and every rule has one or two
 * more that say how far from right it is. */
static double *solve(const Rules *r) {
    int m = r->rules->len, n = r->values, columns = 2 * n + 2 * m + 1, last = columns - 1;
    double *t = g_new0(double, (gsize) m * columns), *cost = g_new0(double, (gsize) RANKS * columns);
    int *base = g_new(int, m);
    for (int i = 0; i < m; i++) {
        const Rule *a = &g_array_index(r->rules, Rule, i);
        double *row = t + (gsize) i * columns, sign = a->is < 0 ? -1 : 1;
        for (int v = 0; v < n; v++) {
            row[2 * v] = sign * a->of[v];
            row[2 * v + 1] = -sign * a->of[v];
        }
        int more = 2 * n + 2 * i, less = more + 1; /* what is over, and what is short */
        row[more] = -sign, row[less] = sign, row[last] = sign * a->is;
        base[i] = sign > 0 ? less : more;
        if (a->relation != GTK_CONSTRAINT_RELATION_GE)
            cost[a->rank * columns + more] = a->weight;
        if (a->relation != GTK_CONSTRAINT_RELATION_LE)
            cost[a->rank * columns + less] = a->weight;
        for (int k = 0; k < RANKS; k++) {
            double paid = cost[k * columns + base[i]];
            if (paid)
                for (int c = 0; c < columns; c++)
                    cost[k * columns + c] -= paid * row[c];
        }
    }
    for (int turn = 0; turn < 50 * (m + n) + 100; turn++) {
        int in = -1, out = -1;
        /* The first that helps, so that it can't go in circles */
        for (int c = 0; c < last && in < 0; c++)
            if (improves(cost, columns, c))
                in = c;
        if (in < 0)
            break;
        double best = 0;
        for (int i = 0; i < m; i++) {
            double by = t[(gsize) i * columns + in];
            if (by <= 1e-9)
                continue;
            double far = t[(gsize) i * columns + last] / by;
            if (out < 0 || far < best - 1e-9 || (far < best + 1e-9 && base[i] < base[out]))
                out = i, best = far;
        }
        if (out < 0)
            break;
        double *row = t + (gsize) out * columns, by = row[in];
        for (int c = 0; c < columns; c++)
            row[c] /= by;
        for (int i = 0; i < m + RANKS; i++) {
            double *other = i < m ? t + (gsize) i * columns : cost + (gsize) (i - m) * columns, f = other[in];
            if (i == out || f == 0)
                continue;
            for (int c = 0; c < columns; c++)
                other[c] -= f * row[c];
        }
        base[out] = in;
    }
    double *values = g_new0(double, n);
    for (int i = 0; i < m; i++)
        if (base[i] < 2 * n)
            values[base[i] / 2] += (base[i] % 2 ? -1 : 1) * t[(gsize) i * columns + last];
    g_free(t);
    g_free(cost);
    g_free(base);
    return values;
}

/* ---- What the rules are about ---- */

/* Everything with a place has four values, and the layout itself comes first. */
enum { X, Y, WIDE, HIGH };
typedef struct {
    GtkWidget *w;
    GHashTable *at; /* from widgets and guides to their number */
    Rules r;
} Plan;

static double *part(Plan *p, double **of) {
    return *of ? *of : (*of = g_new0(double, p->r.values));
}
static void rule(Plan *p, double *of, GtkConstraintRelation relation, double is, int strength) {
    Rule r = {of, is, relation, MUST, 1};
    if (strength < 0)
        r.rank = WHIM;
    else if (strength < GTK_CONSTRAINT_STRENGTH_MEDIUM)
        r.rank = MILD, r.weight = MAX(strength, 1);
    else if (strength < GTK_CONSTRAINT_STRENGTH_STRONG)
        r.rank = MEDIUM, r.weight = strength / (double) GTK_CONSTRAINT_STRENGTH_MEDIUM;
    else if (strength < GTK_CONSTRAINT_STRENGTH_REQUIRED)
        r.rank = STRONG, r.weight = 1 + (strength - GTK_CONSTRAINT_STRENGTH_STRONG) / 1e6;
    g_array_append_val(p->r.rules, r);
}
static void one(Plan *p, int thing, int what, GtkConstraintRelation relation, double is, int strength) {
    double *of = NULL;
    part(p, &of)[4 * thing + what] = 1;
    rule(p, of, relation, is, strength);
}
/* Where a widget's letters stand */
static double base_of(Plan *p, gpointer thing) {
    int m, n, bm = -1, bn = -1;
    if (GTK_IS_WIDGET(thing) && thing != p->w)
        gtk_widget_measure(thing, GTK_ORIENTATION_VERTICAL, -1, &m, &n, &bm, &bn);
    return bn;
}
static gboolean add_part(Plan *p, double *of, double *fixed, gpointer target, GtkConstraintAttribute a, double by) {
    int thing = target ? GPOINTER_TO_INT(g_hash_table_lookup(p->at, target)) - 1 : 0;
    if (thing < 0)
        return FALSE;
    double *v = of + 4 * thing;
    gboolean rtl = gtk_widget_get_direction(p->w) == GTK_TEXT_DIR_RTL;
    if (a == GTK_CONSTRAINT_ATTRIBUTE_START)
        a = rtl ? GTK_CONSTRAINT_ATTRIBUTE_RIGHT : GTK_CONSTRAINT_ATTRIBUTE_LEFT;
    if (a == GTK_CONSTRAINT_ATTRIBUTE_END)
        a = rtl ? GTK_CONSTRAINT_ATTRIBUTE_LEFT : GTK_CONSTRAINT_ATTRIBUTE_RIGHT;
    switch (a) {
    case GTK_CONSTRAINT_ATTRIBUTE_RIGHT:
        v[WIDE] += by;
        /* fall through */
    case GTK_CONSTRAINT_ATTRIBUTE_LEFT:
        v[X] += by;
        break;
    case GTK_CONSTRAINT_ATTRIBUTE_BOTTOM:
        v[HIGH] += by;
        /* fall through */
    case GTK_CONSTRAINT_ATTRIBUTE_TOP:
        v[Y] += by;
        break;
    case GTK_CONSTRAINT_ATTRIBUTE_WIDTH:
        v[WIDE] += by;
        break;
    case GTK_CONSTRAINT_ATTRIBUTE_HEIGHT:
        v[HIGH] += by;
        break;
    case GTK_CONSTRAINT_ATTRIBUTE_CENTER_X:
        v[X] += by, v[WIDE] += by / 2;
        break;
    case GTK_CONSTRAINT_ATTRIBUTE_CENTER_Y:
        v[Y] += by, v[HIGH] += by / 2;
        break;
    case GTK_CONSTRAINT_ATTRIBUTE_BASELINE: {
        double base = base_of(p, target);
        v[Y] += by;
        if (base >= 0)
            *fixed += by * base;
        else
            v[HIGH] += by;
        break;
    }
    default:
        break;
    }
    return TRUE;
}
static Plan plan(GtkLayoutManager *m, GtkWidget *w) {
    Plan p = {w, g_hash_table_new(NULL, NULL), {0, g_array_new(FALSE, FALSE, sizeof(Rule))}};
    GListStore *guides = CL(m)->guides, *all = CL(m)->constraints;
    int things = 0;
    g_hash_table_insert(p.at, w, GINT_TO_POINTER(++things));
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        if (gtk_widget_should_layout(c))
            g_hash_table_insert(p.at, c, GINT_TO_POINTER(++things));
    for (guint i = 0; i < g_list_model_get_n_items(G_LIST_MODEL(guides)); i++) {
        gpointer g = g_list_model_get_item(G_LIST_MODEL(guides), i);
        g_hash_table_insert(p.at, g, GINT_TO_POINTER(++things));
        g_object_unref(g);
    }
    p.r.values = 4 * things;
    one(&p, 0, X, GTK_CONSTRAINT_RELATION_EQ, 0, GTK_CONSTRAINT_STRENGTH_REQUIRED);
    one(&p, 0, Y, GTK_CONSTRAINT_RELATION_EQ, 0, GTK_CONSTRAINT_STRENGTH_REQUIRED);
    int number = 1;
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next) {
        if (!gtk_widget_should_layout(c))
            continue;
        for (int o = 0; o < 2; o++) {
            int min, nat;
            gtk_widget_measure(c, o ? GTK_ORIENTATION_VERTICAL : GTK_ORIENTATION_HORIZONTAL, -1, &min, &nat, NULL, NULL);
            one(&p, number, WIDE + o, GTK_CONSTRAINT_RELATION_GE, min, GTK_CONSTRAINT_STRENGTH_REQUIRED);
            one(&p, number, WIDE + o, GTK_CONSTRAINT_RELATION_EQ, nat, GTK_CONSTRAINT_STRENGTH_MEDIUM);
        }
        number++;
    }
    for (guint i = 0; i < g_list_model_get_n_items(G_LIST_MODEL(guides)); i++, number++) {
        GtkConstraintGuide *g = g_list_model_get_item(G_LIST_MODEL(guides), i);
        int sizes[2][3] = {{G(g)->min_width, G(g)->nat_width, G(g)->max_width},
                           {G(g)->min_height, G(g)->nat_height, G(g)->max_height}};
        for (int o = 0; o < 2; o++) {
            one(&p, number, WIDE + o, GTK_CONSTRAINT_RELATION_GE, sizes[o][0], GTK_CONSTRAINT_STRENGTH_REQUIRED);
            one(&p, number, WIDE + o, GTK_CONSTRAINT_RELATION_EQ, sizes[o][1], G(g)->strength);
            if (sizes[o][2] < G_MAXINT)
                one(&p, number, WIDE + o, GTK_CONSTRAINT_RELATION_LE, sizes[o][2], GTK_CONSTRAINT_STRENGTH_REQUIRED);
        }
        g_object_unref(g);
    }
    for (guint i = 0; i < g_list_model_get_n_items(G_LIST_MODEL(all)); i++) {
        GtkConstraint *c = g_list_model_get_item(G_LIST_MODEL(all), i);
        double *of = NULL, fixed = 0;
        part(&p, &of);
        if (add_part(&p, of, &fixed, C(c)->target, C(c)->target_attribute, 1) &&
            (C(c)->source_attribute == GTK_CONSTRAINT_ATTRIBUTE_NONE ||
             add_part(&p, of, &fixed, C(c)->source, C(c)->source_attribute, -C(c)->multiplier)))
            rule(&p, of, C(c)->relation, C(c)->constant - fixed, C(c)->strength);
        else
            g_free(of); /* about something that isn't there now */
        g_object_unref(c);
    }
    /* What nothing is said about is small, and at the start. */
    for (int v = 0; v < p.r.values; v++) {
        one(&p, v / 4, v % 4, GTK_CONSTRAINT_RELATION_EQ, 0, -1);
        if (v % 4 >= WIDE)
            one(&p, v / 4, v % 4, GTK_CONSTRAINT_RELATION_GE, 0, GTK_CONSTRAINT_STRENGTH_REQUIRED);
    }
    return p;
}
static void plan_free(Plan *p) {
    g_hash_table_unref(p->at);
    rules_free(&p->r);
}

static void constraint_measure(GtkLayoutManager *m, GtkWidget *w, GtkOrientation o, int size, int *min, int *nat, int *mb,
                               int *nb) {
    Plan p = plan(m, w);
    int mine = o == GTK_ORIENTATION_HORIZONTAL ? WIDE : HIGH, other = mine == WIDE ? HIGH : WIDE;
    if (size > 0)
        one(&p, 0, other, GTK_CONSTRAINT_RELATION_EQ, size, GTK_CONSTRAINT_STRENGTH_STRONG + 1000);
    double *v = solve(&p.r);
    *nat = ceil(v[mine] - 0.01);
    g_free(v);
    one(&p, 0, mine, GTK_CONSTRAINT_RELATION_EQ, 0, GTK_CONSTRAINT_STRENGTH_STRONG + 2000);
    v = solve(&p.r);
    *min = ceil(v[mine] - 0.01);
    *nat = MAX(*min, *nat);
    g_free(v);
    plan_free(&p);
}
static void constraint_allocate(GtkLayoutManager *m, GtkWidget *w, int width, int height, int baseline) {
    Plan p = plan(m, w);
    one(&p, 0, WIDE, GTK_CONSTRAINT_RELATION_EQ, width, GTK_CONSTRAINT_STRENGTH_REQUIRED);
    one(&p, 0, HIGH, GTK_CONSTRAINT_RELATION_EQ, height, GTK_CONSTRAINT_STRENGTH_REQUIRED);
    double *v = solve(&p.r);
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next) {
        int at = GPOINTER_TO_INT(g_hash_table_lookup(p.at, c));
        if (!at)
            continue;
        const double *r = v + 4 * (at - 1);
        GtkAllocation a = {floor(r[X] + 0.01), floor(r[Y] + 0.01), ceil(r[WIDE] - 0.01), ceil(r[HIGH] - 0.01)};
        int min_w = kg_measure(c, GTK_ORIENTATION_HORIZONTAL, -1, FALSE);
        a.width = MAX(a.width, min_w);
        a.height = MAX(a.height, kg_measure(c, GTK_ORIENTATION_VERTICAL, a.width, FALSE));
        gtk_widget_size_allocate(c, &a, -1);
    }
    g_free(v);
    plan_free(&p);
}

/* ---- The layout ---- */

static void changed(gpointer m) {
    gtk_layout_manager_layout_changed(m);
}
void gtk_constraint_layout__init(GtkConstraintLayout *l) {
    CL(l)->constraints = g_list_store_new(GTK_TYPE_CONSTRAINT);
    CL(l)->guides = g_list_store_new(GTK_TYPE_CONSTRAINT_GUIDE);
}
static GtkSizeRequestMode constraint_mode(GtkLayoutManager *m, GtkWidget *w) {
    return GTK_SIZE_REQUEST_CONSTANT_SIZE;
}
static void constraint_dispose(GObject *o) {
    if (CL(o)->guides)
        gtk_constraint_layout_remove_all_constraints(GTK_CONSTRAINT_LAYOUT(o));
    while (CL(o)->guides && g_list_model_get_n_items(G_LIST_MODEL(CL(o)->guides))) {
        GtkConstraintGuide *g = g_list_model_get_item(G_LIST_MODEL(CL(o)->guides), 0);
        gtk_constraint_layout_remove_guide(GTK_CONSTRAINT_LAYOUT(o), g);
        g_object_unref(g);
    }
    g_clear_object(&CL(o)->constraints);
    g_clear_object(&CL(o)->guides);
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_LAYOUT_MANAGER))->dispose(o);
}
void gtk_constraint_layout__class_init(GtkConstraintLayoutClass *o) {
    GtkLayoutManagerClass *c = (GtkLayoutManagerClass *) o;
    G_OBJECT_CLASS(o)->dispose = constraint_dispose;
    c->get_request_mode = constraint_mode;
    c->measure = constraint_measure;
    c->allocate = constraint_allocate;
    c->layout_child_type = GTK_TYPE_CONSTRAINT_LAYOUT_CHILD;
}
void gtk_constraint_layout_add_constraint(GtkConstraintLayout *l, GtkConstraint *c) {
    if (C(c)->layout) {
        g_critical("A constraint can only be in one layout");
        return;
    }
    C(c)->layout = l;
    g_list_store_append(CL(l)->constraints, c);
    g_object_unref(c);
    changed(l);
}
void gtk_constraint_layout_remove_constraint(GtkConstraintLayout *l, GtkConstraint *c) {
    guint at;
    if (!g_list_store_find(CL(l)->constraints, c, &at))
        return;
    C(c)->layout = NULL;
    g_list_store_remove(CL(l)->constraints, at);
    changed(l);
}
void gtk_constraint_layout_remove_all_constraints(GtkConstraintLayout *l) {
    for (guint i = 0; i < g_list_model_get_n_items(G_LIST_MODEL(CL(l)->constraints)); i++) {
        GtkConstraint *c = g_list_model_get_item(G_LIST_MODEL(CL(l)->constraints), i);
        C(c)->layout = NULL;
        g_object_unref(c);
    }
    g_list_store_remove_all(CL(l)->constraints);
    changed(l);
}
void gtk_constraint_layout_add_guide(GtkConstraintLayout *l, GtkConstraintGuide *g) {
    G(g)->layout = l;
    g_list_store_append(CL(l)->guides, g);
    g_object_unref(g);
    changed(l);
}
void gtk_constraint_layout_remove_guide(GtkConstraintLayout *l, GtkConstraintGuide *g) {
    guint at;
    if (!g_list_store_find(CL(l)->guides, g, &at))
        return;
    G(g)->layout = NULL;
    g_list_store_remove(CL(l)->guides, at);
    changed(l);
}
GListModel *gtk_constraint_layout_observe_constraints(GtkConstraintLayout *l) {
    return g_object_ref(G_LIST_MODEL(CL(l)->constraints));
}
GListModel *gtk_constraint_layout_observe_guides(GtkConstraintLayout *l) {
    return g_object_ref(G_LIST_MODEL(CL(l)->guides));
}

/* ---- One rule ---- */

GtkConstraint *gtk_constraint_new(gpointer target, GtkConstraintAttribute ta, GtkConstraintRelation relation, gpointer source,
                                  GtkConstraintAttribute sa, double multiplier, double constant, int strength) {
    return g_object_new(GTK_TYPE_CONSTRAINT, "target", target, "target-attribute", ta, "relation", relation, "source", source,
                        "source-attribute", sa, "multiplier", multiplier, "constant", constant, "strength", strength, NULL);
}
GtkConstraint *gtk_constraint_new_constant(gpointer target, GtkConstraintAttribute ta, GtkConstraintRelation relation,
                                           double constant, int strength) {
    return gtk_constraint_new(target, ta, relation, NULL, GTK_CONSTRAINT_ATTRIBUTE_NONE, 1, constant, strength);
}
gboolean gtk_constraint_is_required(GtkConstraint *c) {
    return C(c)->strength == GTK_CONSTRAINT_STRENGTH_REQUIRED;
}
gboolean gtk_constraint_is_attached(GtkConstraint *c) {
    return C(c)->layout != NULL;
}
gboolean gtk_constraint_is_constant(GtkConstraint *c) {
    return !C(c)->source && C(c)->source_attribute == GTK_CONSTRAINT_ATTRIBUTE_NONE;
}

/* ---- Room with nothing in it ---- */

void gtk_constraint_guide__init(GtkConstraintGuide *g) {
    G(g)->max_width = G(g)->max_height = G_MAXINT;
    G(g)->strength = GTK_CONSTRAINT_STRENGTH_MEDIUM;
}
void gtk_constraint_guide__changed(GtkConstraintGuide *g, int prop) {
    if (G(g)->layout && prop != P_GTK_CONSTRAINT_GUIDE_NAME)
        changed(G(g)->layout);
}
#define SIZE(what) \
    void gtk_constraint_guide_set_##what##_size(GtkConstraintGuide *g, int w, int h) { \
        g_object_set(g, #what "-width", w, #what "-height", h, NULL); \
    } \
    void gtk_constraint_guide_get_##what##_size(GtkConstraintGuide *g, int *w, int *h) { \
        if (w) \
            *w = G(g)->what##_width; \
        if (h) \
            *h = G(g)->what##_height; \
    }
SIZE(min)
SIZE(nat)
SIZE(max)

/* ---- Rules that look like what they make: "H:|-[one(==two)]-12-[two]-|" ---- */

typedef struct {
    const char *line, *at;
    int number;
    GHashTable *views;
    GtkConstraintLayout *layout;
    gboolean down;
    double gaps[2];
    GList *made;
    GError **error;
} Reader;

/* What is said about a size or a gap */
typedef struct {
    GtkConstraintRelation relation;
    gpointer source;
    GtkConstraintAttribute attribute;
    double times, more;
    int strength;
} Said;

static gboolean wrong(Reader *r, int code, const char *what) {
    if (r->error && !*r->error)
        g_set_error(r->error, GTK_CONSTRAINT_VFL_PARSER_ERROR, code, "%d:%d: %s", r->number + 1, (int) (r->at - r->line) + 1,
                    what);
    return FALSE;
}
static void space(Reader *r) {
    while (g_ascii_isspace(*r->at))
        r->at++;
}
static gboolean next_is(Reader *r, const char *s) {
    space(r);
    if (!g_str_has_prefix(r->at, s))
        return FALSE;
    r->at += strlen(s);
    return TRUE;
}
static char *word(Reader *r) {
    const char *from = (space(r), r->at);
    while (g_ascii_isalnum(*r->at) || *r->at == '_')
        r->at++;
    return g_strndup(from, r->at - from);
}
static gboolean number(Reader *r, double *out) {
    char *end;
    space(r);
    if (!g_ascii_isdigit(*r->at) && *r->at != '.')
        return FALSE;
    *out = g_ascii_strtod(r->at, &end);
    r->at = end;
    return TRUE;
}
static gboolean view_named(Reader *r, gpointer *out) {
    char *name = word(r);
    gboolean known = !strcmp(name, "super") || (r->views && g_hash_table_lookup_extended(r->views, name, NULL, NULL));
    *out = known && r->views ? g_hash_table_lookup(r->views, name) : NULL;
    g_free(name);
    return known || wrong(r, GTK_CONSTRAINT_VFL_PARSER_ERROR_INVALID_VIEW, "Unable to find a view with this name");
}
static gboolean attribute(const char *name, GtkConstraintAttribute *out) {
    GEnumClass *c = g_type_class_ref(GTK_TYPE_CONSTRAINT_ATTRIBUTE);
    GEnumValue *v = g_enum_get_value_by_nick(c, name);
    if (v)
        *out = v->value;
    else if (!strcmp(name, "centerX"))
        *out = GTK_CONSTRAINT_ATTRIBUTE_CENTER_X;
    else if (!strcmp(name, "centerY"))
        *out = GTK_CONSTRAINT_ATTRIBUTE_CENTER_Y;
    g_type_class_unref(c);
    return v || g_str_has_prefix(name, "center");
}
/* ">=view.width * 2 + 10 @strong" */
static gboolean predicate(Reader *r, Said *s) {
    *s = (Said) {GTK_CONSTRAINT_RELATION_EQ, NULL, GTK_CONSTRAINT_ATTRIBUTE_NONE, 1, 0, GTK_CONSTRAINT_STRENGTH_REQUIRED};
    if (next_is(r, ">="))
        s->relation = GTK_CONSTRAINT_RELATION_GE;
    else if (next_is(r, "<="))
        s->relation = GTK_CONSTRAINT_RELATION_LE;
    else
        next_is(r, "==");
    if (!number(r, &s->more)) {
        if (!view_named(r, &s->source))
            return FALSE;
        s->attribute = r->down ? GTK_CONSTRAINT_ATTRIBUTE_HEIGHT : GTK_CONSTRAINT_ATTRIBUTE_WIDTH;
        if (next_is(r, ".")) {
            char *name = word(r);
            gboolean good = attribute(name, &s->attribute);
            g_free(name);
            if (!good)
                return wrong(r, GTK_CONSTRAINT_VFL_PARSER_ERROR_INVALID_ATTRIBUTE, "Unknown attribute");
        }
        double v;
        gboolean by = next_is(r, "*"), over = !by && next_is(r, "/");
        if (by || over) {
            if (!number(r, &v) || (over && !v))
                return wrong(r, GTK_CONSTRAINT_VFL_PARSER_ERROR_INVALID_SYMBOL, "Expected a positive number");
            s->times = by ? v : 1 / v;
        }
        gboolean plus = next_is(r, "+"), minus = !plus && next_is(r, "-");
        if (plus || minus) {
            if (!number(r, &v))
                return wrong(r, GTK_CONSTRAINT_VFL_PARSER_ERROR_INVALID_SYMBOL, "Expected a positive number");
            s->more = plus ? v : -v;
        }
    }
    if (next_is(r, "@")) {
        double v;
        if (number(r, &v)) {
            s->strength = v;
            return TRUE;
        }
        char *name = word(r);
        GEnumClass *c = g_type_class_ref(GTK_TYPE_CONSTRAINT_STRENGTH);
        GEnumValue *e = g_enum_get_value_by_nick(c, name);
        g_free(name);
        if (e)
            s->strength = e->value;
        g_type_class_unref(c);
        if (!e)
            return wrong(r, GTK_CONSTRAINT_VFL_PARSER_ERROR_INVALID_PRIORITY, "Expected a number or the name of a strength");
    }
    return TRUE;
}
/* "(>=10, <=20)" */
static gboolean predicates(Reader *r, GArray *out) {
    Said s;
    do {
        if (!predicate(r, &s))
            return FALSE;
        g_array_append_val(out, s);
    } while (next_is(r, ","));
    return next_is(r, ")") || wrong(r, GTK_CONSTRAINT_VFL_PARSER_ERROR_INVALID_SYMBOL, "Expected \")\"");
}
static void make(Reader *r, gpointer target, GtkConstraintAttribute ta, GtkConstraintRelation relation, gpointer source,
                 GtkConstraintAttribute sa, double times, double more, int strength) {
    r->made = g_list_prepend(r->made, gtk_constraint_new(target, ta, relation, source, sa, times, more, strength));
}
static gboolean read_line(Reader *r) {
    GtkConstraintAttribute start = GTK_CONSTRAINT_ATTRIBUTE_START, end = GTK_CONSTRAINT_ATTRIBUTE_END;
    if (next_is(r, "V:")) {
        r->down = TRUE;
        start = GTK_CONSTRAINT_ATTRIBUTE_TOP, end = GTK_CONSTRAINT_ATTRIBUTE_BOTTOM;
    } else {
        next_is(r, "H:");
    }
    gpointer before = NULL;
    gboolean any = FALSE, super = FALSE;
    if (next_is(r, "|"))
        any = super = TRUE;
    GArray *said = g_array_new(FALSE, FALSE, sizeof(Said));
    gboolean good = TRUE;
    for (;;) {
        /* What is between them */
        Said plain = {GTK_CONSTRAINT_RELATION_EQ, NULL, GTK_CONSTRAINT_ATTRIBUTE_NONE, 1, 0, GTK_CONSTRAINT_STRENGTH_REQUIRED};
        g_array_set_size(said, 0);
        space(r);
        if (!*r->at)
            break;
        if (next_is(r, "-")) {
            space(r);
            if (*r->at == '[' || *r->at == '|') {
                plain.more = r->gaps[r->down];
                g_array_append_val(said, plain);
            } else {
                good = next_is(r, "(") ? predicates(r, said) : number(r, &plain.more);
                if (good && !said->len)
                    g_array_append_val(said, plain);
                if (!good || !next_is(r, "-")) {
                    good = wrong(r, GTK_CONSTRAINT_VFL_PARSER_ERROR_INVALID_SYMBOL, "Expected how large the gap is, and \"-\"");
                    break;
                }
            }
        } else {
            g_array_append_val(said, plain);
        }
        gpointer view = NULL;
        gboolean last = next_is(r, "|");
        if (!last && (!next_is(r, "[") || !view_named(r, &view))) {
            good = wrong(r, GTK_CONSTRAINT_VFL_PARSER_ERROR_INVALID_SYMBOL, "Expected a view");
            break;
        }
        for (guint i = 0; any && i < said->len; i++) {
            const Said *s = &g_array_index(said, Said, i);
            make(r, view, last ? end : start, s->relation, before, super ? start : end, 1, s->more, s->strength);
        }
        if (last) {
            space(r);
            good = !*r->at || wrong(r, GTK_CONSTRAINT_VFL_PARSER_ERROR_INVALID_SYMBOL, "Nothing can be after the last \"|\"");
            break;
        }
        g_array_set_size(said, 0);
        if (next_is(r, "(") && !(good = predicates(r, said)))
            break;
        for (guint i = 0; i < said->len; i++) {
            const Said *s = &g_array_index(said, Said, i);
            make(r, view, r->down ? GTK_CONSTRAINT_ATTRIBUTE_HEIGHT : GTK_CONSTRAINT_ATTRIBUTE_WIDTH, s->relation, s->source,
                 s->attribute, s->times, s->more, s->strength);
        }
        if (!next_is(r, "]")) {
            good = wrong(r, GTK_CONSTRAINT_VFL_PARSER_ERROR_INVALID_SYMBOL, "Expected \"]\"");
            break;
        }
        before = view, any = TRUE, super = FALSE;
    }
    g_array_unref(said);
    return good;
}

GList *gtk_constraint_layout_add_constraints_from_descriptionv(GtkConstraintLayout *l, const char *const lines[], gsize n,
                                                               int across, int down, GHashTable *views, GError **error) {
    Reader r = {.views = views, .layout = l, .gaps = {across >= 0 ? across : 8, down >= 0 ? down : 8}, .error = error};
    for (gsize i = 0; i < n; i++) {
        r.line = r.at = lines[i];
        r.number = i;
        r.down = FALSE;
        if (!read_line(&r)) {
            g_list_free_full(r.made, g_object_unref);
            return NULL;
        }
    }
    r.made = g_list_reverse(r.made);
    for (GList *c = r.made; c; c = c->next)
        gtk_constraint_layout_add_constraint(l, c->data);
    return r.made;
}
GList *gtk_constraint_layout_add_constraints_from_description(GtkConstraintLayout *l, const char *const lines[], gsize n,
                                                              int across, int down, GError **error, const char *view, ...) {
    GHashTable *views = g_hash_table_new(g_str_hash, g_str_equal);
    va_list more;
    va_start(more, view);
    for (const char *name = view; name; name = va_arg(more, const char *))
        g_hash_table_insert(views, (gpointer) name, va_arg(more, gpointer));
    va_end(more);
    GList *made = gtk_constraint_layout_add_constraints_from_descriptionv(l, lines, n, across, down, views, error);
    g_hash_table_unref(views);
    return made;
}

/* ---- From descriptions of windows ---- */

static int named(GType type, const char *s, int none) {
    GEnumClass *c = g_type_class_ref(type);
    GEnumValue *v = s ? g_enum_get_value_by_nick(c, s) : NULL;
    int out = v ? v->value : s && g_ascii_isdigit(*s) ? atoi(s) : none;
    if (s && !v && !g_ascii_isdigit(*s))
        g_warning("Unknown value '%s' in a constraint", s);
    g_type_class_unref(c);
    return out;
}
static gpointer object_named(GtkBuilder *b, const char *name) {
    if (!name || !strcmp(name, "super"))
        return NULL;
    gpointer o = gtk_builder_get_object(b, name);
    if (!o)
        g_warning("Unable to find '%s' for a constraint", name);
    return o;
}
void kg_constraint_from(GtkConstraintLayout *l, GtkBuilder *b, const char *tag, const char *(*get)(gconstpointer, const char *),
                        gconstpointer row) {
    if (!strcmp(tag, "guide")) {
        GtkConstraintGuide *g = gtk_constraint_guide_new();
        const char *sizes[] = {"min-width", "min-height", "nat-width", "nat-height", "max-width", "max-height"};
        for (guint i = 0; i < G_N_ELEMENTS(sizes); i++)
            if (get(row, sizes[i]))
                g_object_set(g, sizes[i], atoi(get(row, sizes[i])), NULL);
        if (get(row, "strength"))
            gtk_constraint_guide_set_strength(g, named(GTK_TYPE_CONSTRAINT_STRENGTH, get(row, "strength"), 0));
        if (get(row, "name")) {
            gtk_constraint_guide_set_name(g, get(row, "name"));
            gtk_builder_expose_object(b, get(row, "name"), G_OBJECT(g));
        }
        gtk_constraint_layout_add_guide(l, g);
        return;
    }
    const char *times = get(row, "multiplier"), *more = get(row, "constant");
    gtk_constraint_layout_add_constraint(
        l, gtk_constraint_new(object_named(b, get(row, "target")),
                              named(GTK_TYPE_CONSTRAINT_ATTRIBUTE, get(row, "target-attribute"), 0),
                              named(GTK_TYPE_CONSTRAINT_RELATION, get(row, "relation"), GTK_CONSTRAINT_RELATION_EQ),
                              object_named(b, get(row, "source")),
                              named(GTK_TYPE_CONSTRAINT_ATTRIBUTE, get(row, "source-attribute"), 0),
                              times ? g_ascii_strtod(times, NULL) : 1, more ? g_ascii_strtod(more, NULL) : 0,
                              named(GTK_TYPE_CONSTRAINT_STRENGTH, get(row, "strength"), GTK_CONSTRAINT_STRENGTH_REQUIRED)));
}
