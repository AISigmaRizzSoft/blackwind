/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* GtkExpression: values that are worked out from other values, and watched. */
#include "internal.h"
#include <gobject/gvaluecollector.h>
#include <string.h>

typedef enum { CONSTANT, OBJECT, PROPERTY, CLOSURE } Kind;

struct _GtkExpression {
    GTypeInstance instance;
    int refs;
    Kind kind;
    GType type;
    GValue value;         /* CONSTANT */
    GObject *object;      /* OBJECT, a weak pointer */
    GtkExpression *inner; /* PROPERTY */
    GParamSpec *spec;
    GClosure *closure; /* CLOSURE */
    guint count;
    GtkExpression **params;
};
typedef struct {
    GTypeClass parent;
} ExpressionClass;

GtkExpression *gtk_expression_ref(GtkExpression *e) {
    g_atomic_int_inc(&e->refs);
    return e;
}

void gtk_expression_unref(GtkExpression *e) {
    if (!g_atomic_int_dec_and_test(&e->refs))
        return;
    if (G_IS_VALUE(&e->value))
        g_value_unset(&e->value);
    if (e->object)
        g_object_remove_weak_pointer(e->object, (gpointer *) &e->object);
    g_clear_pointer(&e->inner, gtk_expression_unref);
    g_clear_pointer(&e->closure, g_closure_unref);
    for (guint i = 0; i < e->count; i++)
        gtk_expression_unref(e->params[i]);
    g_free(e->params);
    g_type_free_instance(&e->instance);
}

GType gtk_expression_get_type(void) {
    static GType type;
    if (g_once_init_enter(&type)) {
        static GTypeInfo info = {.class_size = sizeof(ExpressionClass), .instance_size = sizeof(GtkExpression)};
        GType t = kg_fundamental("GtkExpression", &info, (gpointer) gtk_expression_ref, (gpointer) gtk_expression_unref,
                                 G_TYPE_FLAG_ABSTRACT);
        g_once_init_leave(&type, t);
    }
    return type;
}

#define KIND(low, Name) \
    GType gtk_##low##_expression_get_type(void) { \
        static GType type; \
        if (g_once_init_enter(&type)) { \
            static const GTypeInfo info = {.class_size = sizeof(ExpressionClass), \
                                           .instance_size = sizeof(GtkExpression)}; \
            GType t = g_type_register_static(gtk_expression_get_type(), "Gtk" #Name "Expression", &info, 0); \
            g_once_init_leave(&type, t); \
        } \
        return type; \
    }
KIND(constant, Constant)
KIND(object, Object)
KIND(property, Property)
KIND(closure, Closure)
KIND(cclosure, CClosure)

static GtkExpression *make(GType kind_type, Kind kind, GType type) {
    GtkExpression *e = (GtkExpression *) g_type_create_instance(kind_type);
    e->refs = 1;
    e->kind = kind;
    e->type = type;
    return e;
}

GtkExpression *gtk_constant_expression_new_for_value(const GValue *v) {
    GtkExpression *e = make(gtk_constant_expression_get_type(), CONSTANT, G_VALUE_TYPE(v));
    g_value_init(&e->value, G_VALUE_TYPE(v));
    g_value_copy(v, &e->value);
    return e;
}

GtkExpression *gtk_constant_expression_new(GType type, ...) {
    GValue v = G_VALUE_INIT;
    char *error = NULL;
    va_list args;
    va_start(args, type);
    G_VALUE_COLLECT_INIT(&v, type, args, G_VALUE_NOCOPY_CONTENTS, &error);
    va_end(args);
    if (error) {
        g_critical("%s", error);
        g_free(error);
        return NULL;
    }
    GtkExpression *e = gtk_constant_expression_new_for_value(&v);
    g_value_unset(&v);
    return e;
}

const GValue *gtk_constant_expression_get_value(GtkExpression *e) {
    return &e->value;
}

GtkExpression *gtk_object_expression_new(GObject *o) {
    GtkExpression *e = make(gtk_object_expression_get_type(), OBJECT, G_OBJECT_TYPE(o));
    e->object = o;
    g_object_add_weak_pointer(o, (gpointer *) &e->object);
    return e;
}

GObject *gtk_object_expression_get_object(GtkExpression *e) {
    return e->object;
}

GtkExpression *gtk_property_expression_new_for_pspec(GtkExpression *inner, GParamSpec *spec) {
    GtkExpression *e = make(gtk_property_expression_get_type(), PROPERTY, spec->value_type);
    e->inner = inner;
    e->spec = spec;
    return e;
}

GtkExpression *gtk_property_expression_new(GType type, GtkExpression *inner, const char *name) {
    GParamSpec *spec = NULL;
    if (G_TYPE_IS_INTERFACE(type)) {
        gpointer c = g_type_default_interface_ref(type);
        spec = g_object_interface_find_property(c, name);
        g_type_default_interface_unref(c);
    } else if (g_type_is_a(type, G_TYPE_OBJECT)) {
        gpointer c = g_type_class_ref(type);
        spec = g_object_class_find_property(c, name);
        g_type_class_unref(c);
    }
    if (!spec) {
        g_critical("Type `%s` does not have a property named `%s`", g_type_name(type), name);
        return NULL;
    }
    return gtk_property_expression_new_for_pspec(inner, spec);
}

GtkExpression *gtk_property_expression_get_expression(GtkExpression *e) {
    return e->inner;
}
GParamSpec *gtk_property_expression_get_pspec(GtkExpression *e) {
    return e->spec;
}

static GtkExpression *closure_new(GType kind, GType type, GClosure *c, guint n, GtkExpression **params) {
    GtkExpression *e = make(kind, CLOSURE, type);
    e->closure = g_closure_ref(c);
    g_closure_sink(c);
    if (G_CLOSURE_NEEDS_MARSHAL(c))
        g_closure_set_marshal(c, g_cclosure_marshal_generic);
    e->count = n;
    e->params = g_memdup2(params, n * sizeof *params);
    return e;
}

GtkExpression *gtk_closure_expression_new(GType type, GClosure *c, guint n, GtkExpression **params) {
    return closure_new(gtk_closure_expression_get_type(), type, c, n, params);
}

GtkExpression *gtk_cclosure_expression_new(GType type, GClosureMarshal marshal, guint n, GtkExpression **params,
                                           GCallback f, gpointer data, GClosureNotify free) {
    GClosure *c = g_cclosure_new(f, data, free);
    if (marshal)
        g_closure_set_marshal(c, marshal);
    return closure_new(gtk_cclosure_expression_get_type(), type, c, n, params);
}

GType gtk_expression_get_value_type(GtkExpression *e) {
    return e->type;
}

gboolean gtk_expression_is_static(GtkExpression *e) {
    switch (e->kind) {
        case CONSTANT:
            return TRUE;
        case OBJECT:
            return FALSE;
        case PROPERTY:
            return e->inner && e->spec->flags & G_PARAM_CONSTRUCT_ONLY && gtk_expression_is_static(e->inner);
        case CLOSURE:
            for (guint i = 0; i < e->count; i++)
                if (!gtk_expression_is_static(e->params[i]))
                    return FALSE;
            return TRUE;
    }
    return FALSE;
}

/* What a property expression reads it from, with a reference. */
static GObject *source_of(GtkExpression *e, gpointer this_) {
    GObject *o = NULL;
    if (!e->inner) {
        o = this_ && G_IS_OBJECT(this_) ? g_object_ref(this_) : NULL;
    } else {
        GValue v = G_VALUE_INIT;
        if (gtk_expression_evaluate(e->inner, this_, &v)) {
            if (G_VALUE_HOLDS_OBJECT(&v))
                o = g_value_dup_object(&v);
            g_value_unset(&v);
        }
    }
    if (o && !g_type_is_a(G_OBJECT_TYPE(o), e->spec->owner_type))
        g_clear_object(&o);
    return o;
}

gboolean gtk_expression_evaluate(GtkExpression *e, gpointer this_, GValue *out) {
    switch (e->kind) {
        case CONSTANT:
            g_value_init(out, e->type);
            g_value_copy(&e->value, out);
            return TRUE;
        case OBJECT:
            if (!e->object)
                return FALSE;
            g_value_init(out, e->type);
            g_value_set_object(out, e->object);
            return TRUE;
        case PROPERTY: {
            GObject *o = source_of(e, this_);
            if (!o)
                return FALSE;
            g_object_get_property(o, e->spec->name, out);
            g_object_unref(o);
            return G_IS_VALUE(out);
        }
        case CLOSURE: {
            GValue *v = g_newa0(GValue, e->count + 1);
            gboolean ok = TRUE;
            for (guint i = 0; ok && i < e->count; i++)
                ok = gtk_expression_evaluate(e->params[i], this_, &v[i + 1]);
            if (ok) {
                if (this_ && G_IS_OBJECT(this_)) {
                    g_value_init(&v[0], G_OBJECT_TYPE(this_));
                    g_value_set_object(&v[0], this_);
                } else {
                    g_value_init(&v[0], G_TYPE_OBJECT);
                }
                g_value_init(out, e->type);
                g_closure_invoke(e->closure, out, e->count + 1, v, NULL);
            }
            for (guint i = 0; i <= e->count; i++)
                if (G_IS_VALUE(&v[i]))
                    g_value_unset(&v[i]);
            return ok;
        }
    }
    return FALSE;
}

/* ---- Watching ---- */

typedef struct {
    GWeakRef from;
    gulong id;
} Sub;

struct _GtkExpressionWatch {
    int refs;
    gboolean on;
    GtkExpression *e;
    gpointer this_;
    GtkExpressionNotify notify;
    gpointer data;
    GDestroyNotify free;
    GSList *subs;
};

GtkExpressionWatch *gtk_expression_watch_ref(GtkExpressionWatch *w) {
    g_atomic_int_inc(&w->refs);
    return w;
}

void gtk_expression_watch_unref(GtkExpressionWatch *w) {
    if (!g_atomic_int_dec_and_test(&w->refs))
        return;
    gtk_expression_unref(w->e);
    g_free(w);
}

static void changed(GObject *o, GParamSpec *p, gpointer data);

static void follow(GtkExpressionWatch *w, GtkExpression *e) {
    if (e->kind == CLOSURE) {
        for (guint i = 0; i < e->count; i++)
            follow(w, e->params[i]);
    } else if (e->kind == PROPERTY) {
        if (e->inner)
            follow(w, e->inner);
        GObject *o = e->spec->flags & G_PARAM_CONSTRUCT_ONLY ? NULL : source_of(e, w->this_);
        if (!o)
            return;
        char *signal = g_strconcat("notify::", e->spec->name, NULL);
        Sub *s = g_new0(Sub, 1);
        g_weak_ref_init(&s->from, o);
        s->id = g_signal_connect(o, signal, G_CALLBACK(changed), w);
        w->subs = g_slist_prepend(w->subs, s);
        g_free(signal);
        g_object_unref(o);
    }
}

static void unfollow(GtkExpressionWatch *w) {
    while (w->subs) {
        Sub *s = w->subs->data;
        w->subs = g_slist_delete_link(w->subs, w->subs);
        GObject *o = g_weak_ref_get(&s->from);
        if (o) {
            g_signal_handler_disconnect(o, s->id);
            g_object_unref(o);
        }
        g_weak_ref_clear(&s->from);
        g_free(s);
    }
}

static void changed(GObject *o, GParamSpec *p, gpointer data) {
    GtkExpressionWatch *w = data;
    gtk_expression_watch_ref(w);
    unfollow(w);
    follow(w, w->e);
    w->notify(w->data);
    gtk_expression_watch_unref(w);
}

static void this_gone(gpointer data, GObject *o) {
    GtkExpressionWatch *w = data;
    w->this_ = NULL;
    gtk_expression_watch_unwatch(w);
}

GtkExpressionWatch *gtk_expression_watch(GtkExpression *e, gpointer this_, GtkExpressionNotify notify, gpointer data,
                                         GDestroyNotify free) {
    GtkExpressionWatch *w = g_new0(GtkExpressionWatch, 1);
    w->refs = 1;
    w->on = TRUE;
    w->e = gtk_expression_ref(e);
    w->notify = notify;
    w->data = data;
    w->free = free;
    if (this_ && G_IS_OBJECT(this_)) {
        w->this_ = this_;
        g_object_weak_ref(this_, this_gone, w);
    }
    follow(w, e);
    return w;
}

gboolean gtk_expression_watch_evaluate(GtkExpressionWatch *w, GValue *out) {
    return w->on && gtk_expression_evaluate(w->e, w->this_, out);
}

void gtk_expression_watch_unwatch(GtkExpressionWatch *w) {
    if (!w->on)
        return;
    w->on = FALSE;
    unfollow(w);
    if (w->this_)
        g_object_weak_unref(w->this_, this_gone, w);
    w->this_ = NULL;
    if (w->free)
        w->free(w->data);
    gtk_expression_watch_unref(w);
}

typedef struct {
    GObject *target;
    char *property;
    GtkExpressionWatch *watch;
} Bind;

static void target_gone(gpointer data, GObject *o) {
    Bind *b = data;
    b->target = NULL;
    gtk_expression_watch_unwatch(b->watch);
}

static void bind_notify(gpointer data) {
    Bind *b = data;
    GValue v = G_VALUE_INIT;
    if (!gtk_expression_watch_evaluate(b->watch, &v))
        return;
    g_object_set_property(b->target, b->property, &v);
    g_value_unset(&v);
}

static void bind_free(gpointer data) {
    Bind *b = data;
    if (b->target)
        g_object_weak_unref(b->target, target_gone, b);
    g_free(b->property);
    g_free(b);
}

GtkExpressionWatch *gtk_expression_bind(GtkExpression *e, gpointer target, const char *property, gpointer this_) {
    Bind *b = g_new0(Bind, 1);
    b->target = target;
    b->property = g_strdup(property);
    g_object_weak_ref(target, target_gone, b);
    b->watch = gtk_expression_watch(e, this_, bind_notify, b, bind_free);
    gtk_expression_unref(e);
    bind_notify(b);
    return b->watch;
}

/* ---- In values and properties ---- */

void gtk_value_take_expression(GValue *v, GtkExpression *e) {
    GtkExpression *old = v->data[0].v_pointer;
    v->data[0].v_pointer = e;
    if (old)
        gtk_expression_unref(old);
}
void gtk_value_set_expression(GValue *v, GtkExpression *e) {
    gtk_value_take_expression(v, e ? gtk_expression_ref(e) : NULL);
}
GtkExpression *gtk_value_get_expression(const GValue *v) {
    return v->data[0].v_pointer;
}
GtkExpression *gtk_value_dup_expression(const GValue *v) {
    GtkExpression *e = v->data[0].v_pointer;
    return e ? gtk_expression_ref(e) : NULL;
}

static void param_init(GParamSpec *p) {}
static void param_default(GParamSpec *p, GValue *v) {
    v->data[0].v_pointer = NULL;
}
static gboolean param_validate(GParamSpec *p, GValue *v) {
    return FALSE;
}
static int param_compare(GParamSpec *p, const GValue *a, const GValue *b) {
    return (a->data[0].v_pointer > b->data[0].v_pointer) - (a->data[0].v_pointer < b->data[0].v_pointer);
}

GType gtk_param_expression_get_type(void) {
    static GType type;
    if (g_once_init_enter(&type)) {
        const GParamSpecTypeInfo info = {.instance_size = sizeof(GtkParamSpecExpression),
                                         .n_preallocs = 0,
                                         .instance_init = param_init,
                                         .value_type = gtk_expression_get_type(),
                                         .value_set_default = param_default,
                                         .value_validate = param_validate,
                                         .values_cmp = param_compare};
        g_once_init_leave(&type, g_param_type_register_static("GtkParamSpecExpression", &info));
    }
    return type;
}

GParamSpec *gtk_param_spec_expression(const char *name, const char *nick, const char *blurb, GParamFlags flags) {
    GParamSpec *p = g_param_spec_internal(gtk_param_expression_get_type(), name, nick, blurb, flags);
    p->value_type = gtk_expression_get_type();
    return p;
}
