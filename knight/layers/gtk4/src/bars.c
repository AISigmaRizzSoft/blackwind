/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Numbers: GtkAdjustment, and the bars that show or change them. */
#include "internal.h"
#include <gdk/gdkkeysyms.h>
#include <math.h>
#include <string.h>

#define ACROSS GTK_ORIENTATION_HORIZONTAL
#define DOWN GTK_ORIENTATION_VERTICAL

/* ---- GtkAdjustment ---- */

#define A(a) GTK_ADJUSTMENT_P(a)

static double fit(GtkAdjustment *a, double v) {
    return MAX(A(a)->lower, MIN(v, A(a)->upper - A(a)->page_size));
}
void gtk_adjustment_set_value(GtkAdjustment *a, double v) {
    gtk_adjustment__put_value(a, fit(a, v));
}
void gtk_adjustment__changed(GtkAdjustment *a, int prop) {
    if (prop == P_GTK_ADJUSTMENT_VALUE)
        g_signal_emit_by_name(a, "value-changed");
    else
        g_signal_emit_by_name(a, "changed");
}
void gtk_adjustment_configure(GtkAdjustment *a, double value, double lower, double upper, double step, double page,
                              double size) {
    GtkAdjustmentFields *f = A(a);
    gboolean differs = f->lower != lower || f->upper != upper || f->step_increment != step || f->page_increment != page ||
                       f->page_size != size;
    static const int props[] = {P_GTK_ADJUSTMENT_LOWER, P_GTK_ADJUSTMENT_UPPER, P_GTK_ADJUSTMENT_STEP_INCREMENT,
                                P_GTK_ADJUSTMENT_PAGE_INCREMENT, P_GTK_ADJUSTMENT_PAGE_SIZE};
    g_object_freeze_notify(G_OBJECT(a));
    f->lower = lower;
    f->upper = upper;
    f->step_increment = step;
    f->page_increment = page;
    f->page_size = size;
    double v = MAX(lower, MIN(value, upper - size));
    gboolean moves = f->value != v;
    f->value = v;
    if (differs)
        for (guint i = 0; i < G_N_ELEMENTS(props); i++)
            g_object_notify_by_pspec(G_OBJECT(a), gtk_adjustment__props[props[i]]);
    if (differs)
        g_signal_emit_by_name(a, "changed");
    if (moves) {
        g_object_notify_by_pspec(G_OBJECT(a), gtk_adjustment__props[P_GTK_ADJUSTMENT_VALUE]);
        g_signal_emit_by_name(a, "value-changed");
    }
    g_object_thaw_notify(G_OBJECT(a));
}
GtkAdjustment *gtk_adjustment_new(double value, double lower, double upper, double step, double page, double size) {
    return g_object_new(GTK_TYPE_ADJUSTMENT, "lower", lower, "upper", upper, "step-increment", step, "page-increment",
                        page, "page-size", size, "value", value, NULL);
}
void gtk_adjustment_clamp_page(GtkAdjustment *a, double lower, double upper) {
    double v = A(a)->value;
    lower = CLAMP(lower, A(a)->lower, A(a)->upper);
    upper = CLAMP(upper, A(a)->lower, A(a)->upper);
    if (v + A(a)->page_size < upper)
        v = upper - A(a)->page_size;
    if (v > lower)
        v = lower;
    gtk_adjustment_set_value(a, v);
}
double gtk_adjustment_get_minimum_increment(GtkAdjustment *a) {
    double s = A(a)->step_increment, p = A(a)->page_increment;
    return s && p ? MIN(fabs(s), fabs(p)) : s ? fabs(s) : fabs(p);
}

/* ---- Widgets whose parts are placed by hand ---- */

static GQuark place_key(void) {
    return g_quark_from_static_string("kg-place");
}
typedef struct {
    KgMeasure measure;
    KgPlace place;
    gpointer data;
} Place;
static void place_measure(GtkWidget *w, GtkOrientation o, int f, int *min, int *nat, int *mb, int *nb) {
    Place *p = g_object_get_qdata(G_OBJECT(w), place_key());
    if (p && p->measure)
        p->measure(w, o, f, min, nat, mb, nb);
}
static void place_allocate(GtkWidget *w, int width, int height, int baseline) {
    Place *p = g_object_get_qdata(G_OBJECT(w), place_key());
    if (p && p->place)
        p->place(w, width, height, baseline);
}
static void place_dispose(GObject *o) {
    kg_unparent_all(GTK_WIDGET(o));
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->dispose(o);
}
static void place_class(gpointer c, gpointer data) {
    G_OBJECT_CLASS(c)->dispose = place_dispose;
    GTK_WIDGET_CLASS(c)->measure = place_measure;
    GTK_WIDGET_CLASS(c)->size_allocate = place_allocate;
}
GtkWidget *kg_place(const char *css_name, KgMeasure m, KgPlace a, gpointer data) {
    GtkWidget *w = g_object_new(kg_subtype(GTK_TYPE_WIDGET, "KgPlace", place_class), "css-name", css_name, NULL);
    Place *p = g_new0(Place, 1);
    *p = (Place) {m, a, data};
    g_object_set_qdata_full(G_OBJECT(w), place_key(), p, g_free);
    return w;
}
gpointer kg_place_data(GtkWidget *w) {
    Place *p = g_object_get_qdata(G_OBJECT(w), place_key());
    return p ? p->data : NULL;
}

/* ---- GtkRange ---- */

#define R(r) GTK_RANGE_P(r)

static gboolean across(gpointer w) {
    return gtk_orientable_get_orientation(GTK_ORIENTABLE(w)) == ACROSS;
}
static gboolean turned(GtkRange *r) {
    gboolean flip = across(r) && R(r)->flippable && gtk_widget_get_direction(GTK_WIDGET(r)) == GTK_TEXT_DIR_RTL;
    return R(r)->inverted != flip;
}
/* Where the slider is in the trough, from and to. */
static void slider_place(GtkRange *r, int *from, int *length) {
    GtkRangeFields *f = R(r);
    GtkOrientation o = across(r) ? ACROSS : DOWN;
    int space = gtk_widget_get_size(f->trough, o), n = kg_measure(f->slider, o, -1, FALSE);
    double lower = f->adjustment ? A(f->adjustment)->lower : 0, upper = f->adjustment ? A(f->adjustment)->upper : 0;
    double page = f->adjustment ? A(f->adjustment)->page_size : 0, value = f->adjustment ? A(f->adjustment)->value : 0;
    if (page > 0 && upper > lower && !f->fixed_size)
        n = CLAMP(round(space * page / (upper - lower)), n, MAX(space, n));
    double at = upper - lower - page > 0 ? CLAMP((value - lower) / (upper - lower - page), 0, 1) : 0;
    if (turned(r))
        at = 1 - at;
    *length = n;
    *from = floor((space - n) * at);
}
static void trough_measure(GtkWidget *w, GtkOrientation o, int f, int *min, int *nat, int *mb, int *nb) {
    GtkRange *r = kg_place_data(w);
    *min = *nat = MAX(0, kg_measure(R(r)->slider, o, -1, FALSE));
}
static void trough_place(GtkWidget *w, int width, int height, int baseline) {
    GtkRange *r = kg_place_data(w);
    GtkRangeFields *f = R(r);
    int at, n;
    gboolean x = across(r);
    slider_place(r, &at, &n);
    int thick = MAX(x ? height : width, kg_measure(f->slider, x ? DOWN : ACROSS, -1, FALSE));
    int side = ((x ? height : width) - thick) / 2;
    if (x)
        kg_put_at(f->slider, at, side, n, thick);
    else
        kg_put_at(f->slider, side, at, thick, n);
    GtkWidget *bars[2] = {f->fill, f->highlight};
    for (int i = 0; i < 2; i++) {
        if (!bars[i])
            continue;
        int end = at + n / 2, space = x ? width : height;
        if (!i) {
            double lower = A(f->adjustment)->lower, upper = A(f->adjustment)->upper;
            double part = upper > lower ? CLAMP((f->fill_level - lower) / (upper - lower), 0, 1) : 0;
            end = turned(r) ? space - round(space * part) : round(space * part);
        }
        int from = turned(r) ? end : 0, length = turned(r) ? space - end : end;
        length = MAX(length, kg_measure(bars[i], x ? ACROSS : DOWN, -1, FALSE));
        if (turned(r))
            from = space - length;
        if (x)
            kg_put_at(bars[i], from, 0, length, height);
        else
            kg_put_at(bars[i], 0, from, width, length);
    }
}
static void put_bars_in_order(GtkRange *r) {
    GtkWidget *before = NULL, *all[3] = {R(r)->fill, R(r)->highlight, R(r)->slider};
    for (int i = 0; i < 3; i++)
        if (all[i]) {
            gtk_widget_insert_after(all[i], R(r)->trough, before);
            before = all[i];
        }
}
void kg_range_highlight(GtkRange *r, gboolean on) {
    if (on && !R(r)->highlight) {
        R(r)->highlight = kg_plain("highlight");
        gtk_widget_add_css_class(R(r)->highlight, "top");
        put_bars_in_order(r);
    } else if (!on && R(r)->highlight) {
        gtk_widget_unparent(R(r)->highlight);
        R(r)->highlight = NULL;
    }
}
static double rounded(GtkRange *r, double v) {
    if (R(r)->round_digits >= 0) {
        double p = pow(10, R(r)->round_digits);
        v = floor(v * p + 0.5) / p;
    }
    return v;
}
static gboolean real_change(GtkRange *r, GtkScrollType s, double v) {
    if (R(r)->restrict_to_fill_level)
        v = MIN(v, MAX(A(R(r)->adjustment)->lower, R(r)->fill_level));
    gtk_adjustment_set_value(R(r)->adjustment, rounded(r, v));
    return FALSE;
}
static void ask(GtkRange *r, GtkScrollType s, double v) {
    gboolean handled = FALSE;
    g_signal_emit_by_name(r, "change-value", s, v, &handled);
}
static double value_at(GtkRange *r, double at, int length) {
    int space = gtk_widget_get_size(R(r)->trough, across(r) ? ACROSS : DOWN);
    GtkAdjustment *a = R(r)->adjustment;
    double part = space > length ? CLAMP(at / (space - length), 0, 1) : 0;
    if (turned(r))
        part = 1 - part;
    return A(a)->lower + part * (A(a)->upper - A(a)->page_size - A(a)->lower);
}
static double in_trough(GtkRange *r, double x, double y) {
    graphene_point_t p;
    if (!gtk_widget_compute_point(GTK_WIDGET(r), R(r)->trough, &GRAPHENE_POINT_INIT(x, y), &p))
        return 0;
    return across(r) ? p.x : p.y;
}
static void drag_begin(GtkGestureDrag *g, double x, double y, GtkRange *r) {
    GtkRangeFields *f = R(r);
    int at, n;
    slider_place(r, &at, &n);
    double p = in_trough(r, x, y), extra = f->scale ? 8 : 0;
    gboolean shift = gtk_event_controller_get_current_event_state(GTK_EVENT_CONTROLLER(g)) & GDK_SHIFT_MASK;
    guint button = gtk_gesture_single_get_current_button(GTK_GESTURE_SINGLE(g));
    gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
    if (gtk_widget_get_focusable(GTK_WIDGET(r)))
        gtk_widget_grab_focus(GTK_WIDGET(r));
    if (p >= at - extra && p < at + n + extra) {
        f->grab = p - at;
    } else if (button == GDK_BUTTON_PRIMARY && !shift) {
        f->grab = n / 2.0;
        ask(r, GTK_SCROLL_JUMP, value_at(r, p - f->grab, n));
    } else {
        gboolean back = (p < at) != turned(r);
        double page = A(f->adjustment)->page_increment;
        ask(r, back ? GTK_SCROLL_PAGE_BACKWARD : GTK_SCROLL_PAGE_FORWARD, A(f->adjustment)->value + (back ? -page : page));
        gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_DENIED);
        return;
    }
    f->dragging = TRUE;
    kg_state(f->slider, GTK_STATE_FLAG_ACTIVE, TRUE);
    gtk_widget_add_css_class(GTK_WIDGET(r), "dragging");
}
static void drag_update(GtkGestureDrag *g, double dx, double dy, GtkRange *r) {
    double x, y;
    int at, n;
    if (!R(r)->dragging || !gtk_gesture_drag_get_start_point(g, &x, &y))
        return;
    slider_place(r, &at, &n);
    ask(r, GTK_SCROLL_JUMP, value_at(r, in_trough(r, x + dx, y + dy) - R(r)->grab, n));
}
static void drag_end(GtkGestureDrag *g, double dx, double dy, GtkRange *r) {
    R(r)->dragging = FALSE;
    kg_state(R(r)->slider, GTK_STATE_FLAG_ACTIVE, FALSE);
    gtk_widget_remove_css_class(GTK_WIDGET(r), "dragging");
}
static void range_step(GtkRange *r, GtkScrollType s) {
    GtkAdjustment *a = R(r)->adjustment;
    double v = A(a)->value, step = A(a)->step_increment, page = A(a)->page_increment;
    gboolean flip = turned(r);
    switch (s) {
    case GTK_SCROLL_STEP_LEFT:
    case GTK_SCROLL_STEP_RIGHT:
        v += (s == GTK_SCROLL_STEP_RIGHT) != (flip && across(r)) ? step : -step;
        break;
    /* Up is more on a scale that lies, and on one that stands it's where the slider goes. */
    case GTK_SCROLL_STEP_UP:
    case GTK_SCROLL_STEP_DOWN:
        v += (s == GTK_SCROLL_STEP_DOWN) != (across(r) || flip) ? step : -step;
        break;
    case GTK_SCROLL_PAGE_UP:
    case GTK_SCROLL_PAGE_DOWN:
        v += (s == GTK_SCROLL_PAGE_DOWN) != (across(r) || flip) ? page : -page;
        break;
    case GTK_SCROLL_STEP_FORWARD:
    case GTK_SCROLL_STEP_BACKWARD:
        v += s == GTK_SCROLL_STEP_FORWARD ? step : -step;
        break;
    case GTK_SCROLL_PAGE_FORWARD:
    case GTK_SCROLL_PAGE_BACKWARD:
        v += s == GTK_SCROLL_PAGE_FORWARD ? page : -page;
        break;
    case GTK_SCROLL_START:
        v = A(a)->lower;
        break;
    case GTK_SCROLL_END:
        v = A(a)->upper - A(a)->page_size;
        break;
    default:
        return;
    }
    ask(r, s, CLAMP(v, A(a)->lower, MAX(A(a)->lower, A(a)->upper - A(a)->page_size)));
}
static gboolean wheel(GtkEventControllerScroll *c, double dx, double dy, GtkRange *r) {
    GtkAdjustment *a = R(r)->adjustment;
    if (!a || A(a)->upper - A(a)->lower <= A(a)->page_size)
        return FALSE;
    double d = dx ? dx : dy, step = pow(A(a)->page_size, 2.0 / 3.0);
    if (A(a)->page_size <= 0)
        step = across(r) && !dx ? -A(a)->step_increment : A(a)->step_increment;
    ask(r, GTK_SCROLL_JUMP, A(a)->value + d * step * (turned(r) && A(a)->page_size <= 0 ? -1 : 1));
    return TRUE;
}
static void adjustment_changed(GtkAdjustment *a, GtkRange *r) {
    gtk_widget_queue_allocate(R(r)->trough);
}
static void adjustment_moved(GtkAdjustment *a, GtkRange *r) {
    gtk_widget_queue_allocate(R(r)->trough);
    g_signal_emit_by_name(r, "value-changed");
}
static void range_measure(GtkWidget *w, GtkOrientation o, int f, int *min, int *nat, int *mb, int *nb) {
    gtk_widget_measure(R(w)->trough, o, -1, min, nat, NULL, NULL);
}
static void range_allocate(GtkWidget *w, int width, int height, int baseline) {
    int n = kg_measure(R(w)->trough, across(w) ? DOWN : ACROSS, -1, FALSE);
    if (!R(w)->scale)
        kg_put_at(R(w)->trough, 0, 0, width, height);
    else if (across(w))
        kg_put_at(R(w)->trough, 0, (height - n) / 2, width, n);
    else
        kg_put_at(R(w)->trough, (width - n) / 2, 0, n, height);
}
void gtk_range__init(GtkRange *r) {
    GtkRangeFields *f = R(r);
    f->round_digits = -1;
    f->fill_level = G_MAXDOUBLE;
    f->restrict_to_fill_level = TRUE;
    f->trough = kg_place("trough", trough_measure, trough_place, r);
    f->slider = kg_plain("slider");
    gtk_widget_set_parent(f->slider, f->trough);
    gtk_widget_set_parent(f->trough, GTK_WIDGET(r));
    GtkGesture *g = gtk_gesture_drag_new();
    gtk_gesture_single_set_button(GTK_GESTURE_SINGLE(g), 0);
    g_signal_connect(g, "drag-begin", G_CALLBACK(drag_begin), r);
    g_signal_connect(g, "drag-update", G_CALLBACK(drag_update), r);
    g_signal_connect(g, "drag-end", G_CALLBACK(drag_end), r);
    gtk_widget_add_controller(GTK_WIDGET(r), GTK_EVENT_CONTROLLER(g));
    GtkEventController *s = gtk_event_controller_scroll_new(GTK_EVENT_CONTROLLER_SCROLL_BOTH_AXES);
    g_signal_connect(s, "scroll", G_CALLBACK(wheel), r);
    gtk_widget_add_controller(GTK_WIDGET(r), s);
    kg_orientation_class(GTK_WIDGET(r));
    GtkAdjustment *a = gtk_adjustment_new(0, 0, 0, 0, 0, 0);
    gtk_range_set_adjustment(r, a);
}
static void range_unwatch(GtkRange *r) {
    if (R(r)->adjustment && R(r)->ids[0]) {
        g_signal_handler_disconnect(R(r)->adjustment, R(r)->ids[0]);
        g_signal_handler_disconnect(R(r)->adjustment, R(r)->ids[1]);
    }
    R(r)->ids[0] = R(r)->ids[1] = 0;
}
void gtk_range__finalize(GtkRange *r) {
    range_unwatch(r);
}
void gtk_range_set_adjustment(GtkRange *r, GtkAdjustment *a) {
    if (!a)
        a = gtk_adjustment_new(0, 0, 0, 0, 0, 0);
    if (a == R(r)->adjustment)
        return;
    range_unwatch(r);
    g_object_ref_sink(a);
    gtk_range__put_adjustment(r, a);
    g_object_unref(a);
    R(r)->ids[0] = g_signal_connect(a, "changed", G_CALLBACK(adjustment_changed), r);
    R(r)->ids[1] = g_signal_connect(a, "value-changed", G_CALLBACK(adjustment_moved), r);
    adjustment_changed(a, r);
}
void gtk_range__class_init(GtkRangeClass *c) {
    GtkWidgetClass *w = GTK_WIDGET_CLASS(c);
    c->change_value = real_change;
    c->move_slider = range_step;
    w->measure = range_measure;
    w->size_allocate = range_allocate;
    gtk_widget_class_set_css_name(w, "range");
}
void gtk_range__changed(GtkRange *r, int prop) {
    GtkRangeFields *f = R(r);
    switch (prop) {
    case P_GTK_RANGE_ORIENTATION:
        kg_orientation_class(GTK_WIDGET(r));
        gtk_widget_queue_resize(GTK_WIDGET(r));
        break;
    case P_GTK_RANGE_SHOW_FILL_LEVEL:
        if (f->show_fill_level && !f->fill) {
            f->fill = kg_plain("fill");
            put_bars_in_order(r);
        } else if (!f->show_fill_level && f->fill) {
            gtk_widget_unparent(f->fill);
            f->fill = NULL;
        }
        break;
    }
    gtk_widget_queue_allocate(f->trough);
}
double gtk_range_get_value(GtkRange *r) {
    return A(R(r)->adjustment)->value;
}
void gtk_range_set_value(GtkRange *r, double v) {
    if (R(r)->restrict_to_fill_level)
        v = MIN(v, MAX(A(R(r)->adjustment)->lower, R(r)->fill_level));
    gtk_adjustment_set_value(R(r)->adjustment, v);
}
void gtk_range_set_range(GtkRange *r, double min, double max) {
    GtkAdjustment *a = R(r)->adjustment;
    gtk_adjustment_configure(a, CLAMP(A(a)->value, min, max - A(a)->page_size), min, max, A(a)->step_increment,
                             A(a)->page_increment, A(a)->page_size);
}
void gtk_range_set_increments(GtkRange *r, double step, double page) {
    GtkAdjustment *a = R(r)->adjustment;
    gtk_adjustment_configure(a, A(a)->value, A(a)->lower, A(a)->upper, step, page, A(a)->page_size);
}
void gtk_range_set_flippable(GtkRange *r, gboolean on) {
    R(r)->flippable = on;
    gtk_widget_queue_allocate(R(r)->trough);
}
gboolean gtk_range_get_flippable(GtkRange *r) {
    return R(r)->flippable;
}
void gtk_range_set_slider_size_fixed(GtkRange *r, gboolean on) {
    R(r)->fixed_size = on;
    gtk_widget_queue_allocate(R(r)->trough);
}
gboolean gtk_range_get_slider_size_fixed(GtkRange *r) {
    return R(r)->fixed_size;
}
void gtk_range_get_range_rect(GtkRange *r, GdkRectangle *to) {
    graphene_rect_t b;
    *to = (GdkRectangle) {0};
    if (gtk_widget_compute_bounds(R(r)->trough, GTK_WIDGET(r), &b))
        *to = (GdkRectangle) {b.origin.x, b.origin.y, b.size.width, b.size.height};
}
void gtk_range_get_slider_range(GtkRange *r, int *from, int *to) {
    int at, n;
    slider_place(r, &at, &n);
    if (from)
        *from = at;
    if (to)
        *to = at + n;
}

/* ---- GtkScale ---- */

#define L(s) GTK_SCALE_P(s)

/* Marks are in one widget for each side of the trough, which only holds them. */
static void nothing(GtkWidget *w, int width, int height, int baseline) {}
static void largest(GtkWidget *w, GtkOrientation o, int f, int *min, int *nat, int *mb, int *nb) {
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        if ((o == ACROSS) == across(kg_place_data(w)))
            *min += kg_measure(c, o, -1, FALSE), *nat += kg_measure(c, o, -1, TRUE);
        else
            *min = MAX(*min, kg_measure(c, o, -1, FALSE)), *nat = MAX(*nat, kg_measure(c, o, -1, TRUE));
}
static gboolean is_before(GtkPositionType side) {
    return side == GTK_POS_TOP || side == GTK_POS_LEFT;
}

typedef struct {
    double value;
    GtkPositionType side;
    GtkWidget *mark, *line, *text;
} Mark;

static char *value_text(GtkScale *s, double v) {
    return L(s)->format ? L(s)->format(s, v, L(s)->data) : g_strdup_printf("%.*f", L(s)->digits, v);
}
/* So that it doesn't move about while the value changes */
static int value_room(GtkScale *s) {
    int room = 0;
    GtkAdjustment *a = R(s)->adjustment;
    PangoLayout *l = gtk_widget_create_pango_layout(L(s)->value, NULL);
    for (int i = 0; i < 2; i++) {
        char *text = value_text(s, i ? A(a)->upper - A(a)->page_size : A(a)->lower);
        room = MAX(room, ceil(kn_width_of(kg_node(L(s)->value), text)));
        g_free(text);
    }
    g_object_unref(l);
    return room;
}
static void show_value(GtkScale *s) {
    if (!L(s)->value)
        return;
    char *text = value_text(s, gtk_range_get_value(GTK_RANGE(s)));
    gtk_label_set_label(GTK_LABEL(L(s)->value), text);
    gtk_widget_set_size_request(L(s)->value, value_room(s), -1);
    g_free(text);
    gtk_widget_queue_allocate(GTK_WIDGET(s));
}
/* How much room the parts around the trough need: top, right, bottom, left. */
static void around(GtkScale *s, int room[4]) {
    memset(room, 0, 4 * sizeof *room);
    static const int sides[] = {[GTK_POS_TOP] = 0, [GTK_POS_RIGHT] = 1, [GTK_POS_BOTTOM] = 2, [GTK_POS_LEFT] = 3};
    if (L(s)->value) {
        int side = sides[L(s)->value_pos];
        room[side] += kg_measure(L(s)->value, side % 2 ? ACROSS : DOWN, -1, TRUE);
    }
    int marks[4] = {0};
    for (guint i = 0; L(s)->marks && i < L(s)->marks->len; i++) {
        Mark *m = L(s)->marks->pdata[i];
        int side = sides[m->side];
        marks[side] = MAX(marks[side], kg_measure(m->mark, side % 2 ? ACROSS : DOWN, -1, TRUE));
    }
    for (int i = 0; i < 4; i++)
        room[i] += marks[i];
}
/* What the real one adds so that the trough can be in the middle. */
static int balance(GtkScale *s) {
    gboolean x = across(s);
    int value = 0, marks[2] = {0};
    if (L(s)->value && x == (L(s)->value_pos == GTK_POS_TOP || L(s)->value_pos == GTK_POS_BOTTOM))
        value = kg_measure(L(s)->value, x ? DOWN : ACROSS, -1, TRUE);
    for (guint i = 0; L(s)->marks && i < L(s)->marks->len; i++) {
        Mark *m = L(s)->marks->pdata[i];
        int *side = &marks[is_before(m->side)];
        if (m->text)
            return value;
        *side = MAX(*side, kg_measure(m->mark, x ? DOWN : ACROSS, -1, TRUE));
    }
    return MAX(value, marks[0] + marks[1]);
}
static void scale_measure(GtkWidget *w, GtkOrientation o, int f, int *min, int *nat, int *mb, int *nb) {
    int room[4];
    range_measure(w, o, f, min, nat, mb, nb);
    around(GTK_SCALE(w), room);
    int more = o == ACROSS ? room[1] + room[3] : room[0] + room[2];
    if ((o == ACROSS) != across(w))
        more += balance(GTK_SCALE(w));
    else {
        if (L(w)->value && across(w) == (L(w)->value_pos <= GTK_POS_RIGHT))
            more += kg_measure(L(w)->value, o, -1, TRUE);
        for (int i = 0; i < 2; i++)
            for (GtkWidget *m = L(w)->holders[i] ? W(L(w)->holders[i])->first : NULL; m; m = W(m)->next)
                *min = MAX(*min, kg_measure(m, o, -1, TRUE));
    }
    *min += more;
    if (L(w)->value && (o == ACROSS) != (L(w)->value_pos <= GTK_POS_RIGHT))
        *min = MAX(*min, kg_measure(L(w)->value, o, -1, TRUE));
    *nat = MAX(*nat + more, *min);
}
static void scale_allocate(GtkWidget *w, int width, int height, int baseline) {
    GtkRange *r = GTK_RANGE(w);
    GtkScale *s = GTK_SCALE(w);
    int room[4], n = kg_measure(R(w)->trough, across(w) ? DOWN : ACROSS, -1, FALSE), at, length;
    around(s, room);
    int x = room[3], y = room[0], tw = MAX(1, width - room[1] - room[3]), th = MAX(1, height - room[0] - room[2]);
    if (L(s)->value) {
        if (across(w))
            y += (th - n) / 2, th = n;
        else
            x += (tw - n) / 2, tw = n;
    } else if (across(w)) {
        y = MAX(room[0], MIN((height - n) / 2, height - room[2] - n)), th = n;
    } else {
        x = MAX(room[3], MIN((width - n) / 2, width - room[1] - n)), tw = n;
    }
    kg_put_at(R(w)->trough, x, y, tw, th);
    slider_place(r, &at, &length);
    if (L(s)->value) {
        int vw = kg_measure(L(s)->value, ACROSS, -1, TRUE), vh = kg_measure(L(s)->value, DOWN, -1, TRUE), vx, vy;
        int middle = at + length / 2;
        switch (L(s)->value_pos) {
        case GTK_POS_LEFT:
        case GTK_POS_RIGHT:
            vx = L(s)->value_pos == GTK_POS_LEFT ? 0 : width - vw;
            vy = across(w) ? y + (th - vh) / 2 : y + middle - vh / 2;
            break;
        default:
            vx = across(w) ? x + middle - vw / 2 : (width - vw) / 2;
            vy = L(s)->value_pos == GTK_POS_TOP ? 0 : height - vh;
        }
        /* It may stick out as far as the slider does. */
        float *pad = kg_css(w)->padding;
        kg_put_at(L(s)->value, CLAMP(vx, -pad[3], MAX(0, width - vw) + pad[1]),
                  CLAMP(vy, -pad[0], MAX(0, height - vh) + pad[2]), vw, vh);
    }
    /* The holders are as long as the trough, next to it. */
    int from_x[2] = {0}, from_y[2] = {0};
    for (int i = 0; i < 2; i++)
        if (L(s)->holders[i]) {
            int n = kg_measure(L(s)->holders[i], across(w) ? DOWN : ACROSS, -1, TRUE);
            from_x[i] = across(w) ? x : i ? x + tw : x - n;
            from_y[i] = across(w) ? (i ? y + th : y - n) : y;
            kg_put_at(L(s)->holders[i], from_x[i], from_y[i], across(w) ? tw : n, across(w) ? n : th);
        }
    GtkAdjustment *a = R(w)->adjustment;
    for (guint i = 0; L(s)->marks && i < L(s)->marks->len; i++) {
        Mark *m = L(s)->marks->pdata[i];
        double part = A(a)->upper > A(a)->lower ? (m->value - A(a)->lower) / (A(a)->upper - A(a)->lower) : 0;
        if (turned(r))
            part = 1 - part;
        int mw = kg_measure(m->mark, ACROSS, -1, TRUE), mh = kg_measure(m->mark, DOWN, -1, TRUE);
        int side = !is_before(m->side), dx = from_x[side], dy = from_y[side];
        if (across(w))
            kg_put_at(m->mark, CLAMP(x + length / 2 + round((tw - length) * part) - mw / 2, 0, MAX(0, width - mw)) - dx,
                      (m->side == GTK_POS_TOP ? y - mh : y + th) - dy, mw, mh);
        else
            kg_put_at(m->mark, (m->side == GTK_POS_LEFT ? x - mw : x + tw) - dx,
                      CLAMP(y + length / 2 + round((th - length) * part) - mh / 2, 0, MAX(0, height - mh)) - dy, mw, mh);
    }
}
static void scale_moved(GtkRange *r) {
    show_value(GTK_SCALE(r));
}
static void bind(GtkWidgetClass *c, guint key, GdkModifierType m, GtkScrollType s) {
    gtk_widget_class_add_binding_signal(c, key, m, "move-slider", "(i)", s);
}
void gtk_scale__class_init(GtkScaleClass *c) {
    GtkWidgetClass *w = GTK_WIDGET_CLASS(c);
    GTK_RANGE_CLASS(c)->value_changed = scale_moved;
    w->measure = scale_measure;
    w->size_allocate = scale_allocate;
    gtk_widget_class_set_css_name(w, "scale");
    gtk_widget_class_set_accessible_role(w, GTK_ACCESSIBLE_ROLE_SLIDER);
    bind(w, GDK_KEY_Left, 0, GTK_SCROLL_STEP_LEFT);
    bind(w, GDK_KEY_KP_Left, 0, GTK_SCROLL_STEP_LEFT);
    bind(w, GDK_KEY_Right, 0, GTK_SCROLL_STEP_RIGHT);
    bind(w, GDK_KEY_KP_Right, 0, GTK_SCROLL_STEP_RIGHT);
    bind(w, GDK_KEY_Up, 0, GTK_SCROLL_STEP_UP);
    bind(w, GDK_KEY_KP_Up, 0, GTK_SCROLL_STEP_UP);
    bind(w, GDK_KEY_Down, 0, GTK_SCROLL_STEP_DOWN);
    bind(w, GDK_KEY_KP_Down, 0, GTK_SCROLL_STEP_DOWN);
    bind(w, GDK_KEY_Page_Up, 0, GTK_SCROLL_PAGE_UP);
    bind(w, GDK_KEY_Page_Down, 0, GTK_SCROLL_PAGE_DOWN);
    bind(w, GDK_KEY_plus, 0, GTK_SCROLL_STEP_FORWARD);
    bind(w, GDK_KEY_KP_Add, 0, GTK_SCROLL_STEP_FORWARD);
    bind(w, GDK_KEY_minus, 0, GTK_SCROLL_STEP_BACKWARD);
    bind(w, GDK_KEY_KP_Subtract, 0, GTK_SCROLL_STEP_BACKWARD);
    bind(w, GDK_KEY_Home, 0, GTK_SCROLL_START);
    bind(w, GDK_KEY_End, 0, GTK_SCROLL_END);
}
static void free_mark(gpointer p) {
    if (((Mark *) p)->mark)
        gtk_widget_unparent(((Mark *) p)->mark);
    g_free(p);
}
static void value_shown(GtkScale *s) {
    GtkScaleFields *f = L(s);
    if (f->draw_value && !f->value) {
        f->value = g_object_new(GTK_TYPE_LABEL, "css-name", "value", NULL);
        gtk_widget_add_css_class(f->value, "top");
        gtk_widget_set_parent(f->value, GTK_WIDGET(s));
    } else if (!f->draw_value && f->value) {
        gtk_widget_unparent(f->value);
        f->value = NULL;
    }
    show_value(s);
    gtk_widget_queue_resize(GTK_WIDGET(s));
}
void gtk_scale__init(GtkScale *s) {
    R(s)->scale = TRUE;
    R(s)->flippable = TRUE;
    R(s)->fixed_size = TRUE;
    R(s)->round_digits = 1;
    L(s)->has_origin = TRUE;
    kg_range_highlight(GTK_RANGE(s), TRUE);
    gtk_widget_set_focusable(GTK_WIDGET(s), TRUE);
}
void gtk_scale__finalize(GtkScale *s) {
    if (L(s)->free)
        L(s)->free(L(s)->data);
    g_clear_pointer(&L(s)->marks, g_ptr_array_unref);
}
void gtk_scale__changed(GtkScale *s, int prop) {
    switch (prop) {
    case P_GTK_SCALE_DIGITS:
        gtk_range_set_round_digits(GTK_RANGE(s), L(s)->digits);
        show_value(s);
        break;
    case P_GTK_SCALE_HAS_ORIGIN:
        kg_range_highlight(GTK_RANGE(s), L(s)->has_origin);
        break;
    default:
        value_shown(s);
        static const char *const sides[] = {"left", "right", "top", "bottom"};
        for (int i = 0; L(s)->value && i < 4; i++)
            kg_class_if(L(s)->value, sides[i], i == (int) L(s)->value_pos);
    }
}
void gtk_scale_set_format_value_func(GtkScale *s, GtkScaleFormatValueFunc f, gpointer data, GDestroyNotify free) {
    if (L(s)->free)
        L(s)->free(L(s)->data);
    L(s)->format = f;
    L(s)->data = data;
    L(s)->free = free;
    show_value(s);
}
void gtk_scale_add_mark(GtkScale *s, double v, GtkPositionType side, const char *markup) {
    if (!L(s)->marks)
        L(s)->marks = g_ptr_array_new_with_free_func(free_mark);
    Mark *m = g_new0(Mark, 1);
    gboolean before = side == GTK_POS_TOP || side == GTK_POS_LEFT;
    m->value = v;
    m->side = across(s) ? (before ? GTK_POS_TOP : GTK_POS_BOTTOM) : (before ? GTK_POS_LEFT : GTK_POS_RIGHT);
    m->mark = g_object_new(GTK_TYPE_BOX, "css-name", "mark", "orientation", across(s) ? DOWN : ACROSS, NULL);
    m->line = kg_plain("indicator");
    gtk_widget_set_halign(m->line, GTK_ALIGN_CENTER);
    gtk_box_append(GTK_BOX(m->mark), m->line);
    if (markup) {
        m->text = gtk_label_new(NULL);
        gtk_label_set_markup(GTK_LABEL(m->text), markup);
        if (before)
            gtk_box_prepend(GTK_BOX(m->mark), m->text);
        else
            gtk_box_append(GTK_BOX(m->mark), m->text);
    }
    if (!L(s)->holders[!before]) {
        GtkWidget *h = L(s)->holders[!before] = kg_place("marks", largest, nothing, s);
        gtk_widget_add_css_class(h, before ? "top" : "bottom");
        gtk_widget_add_css_class(GTK_WIDGET(s), before ? "marks-before" : "marks-after");
        gtk_widget_insert_after(h, GTK_WIDGET(s), NULL);
    }
    gtk_widget_set_parent(m->mark, L(s)->holders[!before]);
    g_ptr_array_add(L(s)->marks, m);
}
void gtk_scale_clear_marks(GtkScale *s) {
    g_clear_pointer(&L(s)->marks, g_ptr_array_unref);
    for (int i = 0; i < 2; i++)
        g_clear_pointer(&L(s)->holders[i], gtk_widget_unparent);
    gtk_widget_remove_css_class(GTK_WIDGET(s), "marks-before");
    gtk_widget_remove_css_class(GTK_WIDGET(s), "marks-after");
    gtk_widget_queue_resize(GTK_WIDGET(s));
}
GtkWidget *gtk_scale_new(GtkOrientation o, GtkAdjustment *a) {
    return g_object_new(GTK_TYPE_SCALE, "orientation", o, "adjustment", a, NULL);
}
GtkWidget *gtk_scale_new_with_range(GtkOrientation o, double min, double max, double step) {
    int digits = fabs(step) >= 1 || step == 0 ? 0 : MIN(5, abs((int) floor(log10(fabs(step)))));
    GtkAdjustment *a = gtk_adjustment_new(min, min, max, step, 10 * step, 0);
    return g_object_new(GTK_TYPE_SCALE, "orientation", o, "adjustment", a, "digits", digits, NULL);
}

/* ---- GtkScrollbar ---- */

#define Z(s) GTK_SCROLLBAR_P(s)

void gtk_scrollbar__init(GtkScrollbar *s) {
    Z(s)->range = g_object_new(GTK_TYPE_RANGE, NULL);
    gtk_widget_set_hexpand(Z(s)->range, TRUE);
    gtk_widget_set_vexpand(Z(s)->range, TRUE);
    gtk_widget_set_parent(Z(s)->range, GTK_WIDGET(s));
    gtk_widget_set_hexpand(GTK_WIDGET(s), FALSE);
    gtk_widget_set_vexpand(GTK_WIDGET(s), FALSE);
    kg_orientation_class(GTK_WIDGET(s));
}
void gtk_scrollbar__class_init(GtkWidgetClass *c) {
    gtk_widget_class_set_css_name(c, "scrollbar");
    gtk_widget_class_set_layout_manager_type(c, GTK_TYPE_BIN_LAYOUT);
    gtk_widget_class_set_accessible_role(c, GTK_ACCESSIBLE_ROLE_SCROLLBAR);
}
void gtk_scrollbar__changed(GtkScrollbar *s, int prop) {
    if (prop == P_GTK_SCROLLBAR_ORIENTATION) {
        kg_orientation_class(GTK_WIDGET(s));
        gtk_orientable_set_orientation(GTK_ORIENTABLE(Z(s)->range), Z(s)->orientation);
    } else {
        gtk_range_set_adjustment(GTK_RANGE(Z(s)->range), Z(s)->adjustment);
    }
}
GtkAdjustment *gtk_scrollbar_get_adjustment(GtkScrollbar *s) {
    return R(Z(s)->range)->adjustment;
}

/* ---- GtkProgressBar ---- */

#define G(p) GTK_PROGRESS_BAR_P(p)

static void progress_measure(GtkWidget *w, GtkOrientation o, int f, int *min, int *nat, int *mb, int *nb) {
    *min = *nat = kg_measure(G(kg_place_data(w))->bar, o, -1, FALSE);
}
static void progress_place(GtkWidget *w, int width, int height, int baseline) {
    GtkProgressBar *p = kg_place_data(w);
    GtkProgressBarFields *f = G(p);
    gboolean x = across(p);
    int space = x ? width : height, least = kg_measure(f->bar, x ? ACROSS : DOWN, -1, FALSE);
    int n = f->pulsing ? MAX(least, space / 5) : f->fraction > 0 ? least + round((space - least) * f->fraction) : 0, at = 0;
    gboolean turn = f->inverted != (x && gtk_widget_get_direction(w) == GTK_TEXT_DIR_RTL);
    at = f->pulsing ? round((space - n) * f->at) : turn ? space - n : 0;
    gtk_widget_set_child_visible(f->bar, n > 0);
    if (x)
        kg_put_at(f->bar, at, 0, n, height);
    else
        kg_put_at(f->bar, 0, at, width, n);
}
static void show_text(GtkProgressBar *p) {
    GtkProgressBarFields *f = G(p);
    if (f->show_text && !f->shown) {
        f->shown = g_object_new(GTK_TYPE_LABEL, "css-name", "text", NULL);
        gtk_widget_insert_after(f->shown, GTK_WIDGET(p), NULL);
    } else if (!f->show_text && f->shown) {
        gtk_widget_unparent(f->shown);
        f->shown = NULL;
    }
    if (f->shown) {
        char *text = f->text ? g_strdup(f->text) : g_strdup_printf("%.0f\u200a%%", f->fraction * 100);
        gtk_label_set_label(GTK_LABEL(f->shown), text);
        gtk_label_set_ellipsize(GTK_LABEL(f->shown), f->ellipsize);
        g_free(text);
    }
}
static void lay_out(GtkProgressBar *p) {
    gboolean x = across(p);
    kg_orientation_class(GTK_WIDGET(p));
    /* The text is above the bar, or beside one that stands. */
    gtk_orientable_set_orientation(GTK_ORIENTABLE(kg_layout_manager(GTK_WIDGET(p))), x ? DOWN : ACROSS);
    gtk_widget_set_hexpand(G(p)->trough, x);
    gtk_widget_set_vexpand(G(p)->trough, !x);
    kg_class_if(G(p)->trough, "empty", G(p)->fraction <= 0);
    kg_class_if(G(p)->trough, "full", G(p)->fraction >= 1);
    /* The ends it reaches */
    gboolean turn = G(p)->inverted != (x && gtk_widget_get_direction(GTK_WIDGET(p)) == GTK_TEXT_DIR_RTL);
    gboolean first = !G(p)->pulsing && (!turn || G(p)->fraction >= 1);
    gboolean last = !G(p)->pulsing && (turn || G(p)->fraction >= 1);
    kg_class_if(G(p)->bar, "pulse", G(p)->pulsing);
    kg_class_if(G(p)->bar, "left", x && first);
    kg_class_if(G(p)->bar, "right", x && last);
    kg_class_if(G(p)->bar, "top", !x && first);
    kg_class_if(G(p)->bar, "bottom", !x && last);
}
void gtk_progress_bar__init(GtkProgressBar *p) {
    G(p)->trough = kg_place("trough", progress_measure, progress_place, p);
    G(p)->bar = kg_plain("progress");
    G(p)->pulse_step = 0.1;
    G(p)->way = 1;
    gtk_widget_set_parent(G(p)->bar, G(p)->trough);
    gtk_widget_set_parent(G(p)->trough, GTK_WIDGET(p));
    lay_out(p);
    /* It being wide or high is up to the app. */
    gtk_widget_set_hexpand(GTK_WIDGET(p), FALSE);
    gtk_widget_set_vexpand(GTK_WIDGET(p), FALSE);
}
void gtk_progress_bar__class_init(GtkWidgetClass *c) {
    gtk_widget_class_set_css_name(c, "progressbar");
    gtk_widget_class_set_layout_manager_type(c, GTK_TYPE_BOX_LAYOUT);
    gtk_widget_class_set_accessible_role(c, GTK_ACCESSIBLE_ROLE_PROGRESS_BAR);
}
void gtk_progress_bar__changed(GtkProgressBar *p, int prop) {
    if (prop == P_GTK_PROGRESS_BAR_FRACTION)
        G(p)->pulsing = FALSE;
    lay_out(p);
    show_text(p);
    gtk_widget_queue_allocate(G(p)->trough);
}
void gtk_progress_bar_set_fraction(GtkProgressBar *p, double v) {
    v = CLAMP(v, 0, 1);
    if (G(p)->pulsing && G(p)->fraction == v)
        gtk_progress_bar__changed(p, P_GTK_PROGRESS_BAR_FRACTION);
    gtk_progress_bar__put_fraction(p, v);
}
void gtk_progress_bar_pulse(GtkProgressBar *p) {
    GtkProgressBarFields *f = G(p);
    if (!f->pulsing) {
        f->pulsing = TRUE;
        f->at = 0;
        f->way = 1;
    } else {
        f->at += f->way * f->pulse_step;
        if (f->at >= 1 || f->at <= 0)
            f->way = f->at >= 1 ? -1 : 1;
        f->at = CLAMP(f->at, 0, 1);
    }
    lay_out(p);
    gtk_widget_queue_allocate(f->trough);
}

/* ---- GtkLevelBar ---- */

#define V(l) GTK_LEVEL_BAR_P(l)

static int blocks_of(GtkLevelBar *l) {
    return V(l)->mode == GTK_LEVEL_BAR_MODE_DISCRETE ? MAX(1, round(V(l)->max_value) - round(V(l)->min_value)) : 1;
}
static void level_measure(GtkWidget *w, GtkOrientation o, int f, int *min, int *nat, int *mb, int *nb) {
    GtkLevelBar *l = kg_place_data(w);
    int n = kg_measure(V(l)->blocks->pdata[0], o, -1, FALSE);
    *min = *nat = (o == ACROSS) == across(l) ? n * blocks_of(l) : n;
}
static void level_place(GtkWidget *w, int width, int height, int baseline) {
    GtkLevelBar *l = kg_place_data(w);
    GtkLevelBarFields *f = V(l);
    gboolean x = across(l), turn = f->inverted != (x && gtk_widget_get_direction(w) == GTK_TEXT_DIR_RTL);
    int space = x ? width : height, n = blocks_of(l);
    double part = f->max_value > f->min_value ? (f->value - f->min_value) / (f->max_value - f->min_value) : 0;
    for (guint i = 0; i < f->blocks->len; i++) {
        int at, length;
        if (n > 1) {
            at = space / n * i + MIN((int) i, space % n);
            length = space / n + ((int) i < space % n);
        } else {
            at = 0;
            length = i ? space : round(space * CLAMP(part, 0, 1));
        }
        if (turn)
            at = space - at - length;
        gtk_widget_set_child_visible(f->blocks->pdata[i], length > 0);
        if (x)
            kg_put_at(f->blocks->pdata[i], at, 0, length, height);
        else
            kg_put_at(f->blocks->pdata[i], 0, at, width, length);
    }
}
static void level_update(GtkLevelBar *l) {
    GtkLevelBarFields *f = V(l);
    /* One that isn't in blocks has a full one and an empty one on top. */
    int n = blocks_of(l) > 1 ? blocks_of(l) : 2;
    while ((int) f->blocks->len > n) {
        gtk_widget_unparent(f->blocks->pdata[f->blocks->len - 1]);
        g_ptr_array_set_size(f->blocks, f->blocks->len - 1);
    }
    while ((int) f->blocks->len < n) {
        GtkWidget *b = kg_plain("block");
        gtk_widget_set_parent(b, f->trough);
        g_ptr_array_add(f->blocks, b);
    }
    /* The full one is above the empty one, which is as long as all of it. */
    if (blocks_of(l) == 1)
        gtk_widget_insert_after(f->blocks->pdata[0], f->trough, f->blocks->pdata[1]);
    const char *level = NULL;
    double best = G_MAXDOUBLE;
    GHashTableIter i;
    gpointer name, at;
    g_hash_table_iter_init(&i, f->offsets);
    while (g_hash_table_iter_next(&i, &name, &at))
        if (f->value <= *(double *) at && *(double *) at < best)
            best = *(double *) at, level = name;
    int filled = blocks_of(l) > 1 ? round(f->value) - round(f->min_value) : 0;
    for (int k = 0; k < n; k++) {
        gboolean on = blocks_of(l) > 1 ? k < filled : k == 0;
        const char *classes[] = {on ? "filled" : "empty", on ? level : NULL, NULL};
        gtk_widget_set_css_classes(f->blocks->pdata[k], classes);
    }
    kg_orientation_class(GTK_WIDGET(l));
    kg_class_if(GTK_WIDGET(l), "discrete", f->mode == GTK_LEVEL_BAR_MODE_DISCRETE);
    kg_class_if(GTK_WIDGET(l), "continuous", f->mode != GTK_LEVEL_BAR_MODE_DISCRETE);
    gtk_widget_queue_resize(f->trough);
}
void gtk_level_bar__init(GtkLevelBar *l) {
    V(l)->max_value = 1;
    V(l)->blocks = g_ptr_array_new();
    V(l)->offsets = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, g_free);
    V(l)->trough = kg_place("trough", level_measure, level_place, l);
    gtk_widget_set_parent(V(l)->trough, GTK_WIDGET(l));
    gtk_level_bar_add_offset_value(l, GTK_LEVEL_BAR_OFFSET_LOW, 0.25);
    gtk_level_bar_add_offset_value(l, GTK_LEVEL_BAR_OFFSET_HIGH, 0.75);
    gtk_level_bar_add_offset_value(l, GTK_LEVEL_BAR_OFFSET_FULL, 1);
}
void gtk_level_bar__finalize(GtkLevelBar *l) {
    g_ptr_array_unref(V(l)->blocks);
    g_hash_table_unref(V(l)->offsets);
}
void gtk_level_bar__class_init(GtkWidgetClass *c) {
    gtk_widget_class_set_css_name(c, "levelbar");
    gtk_widget_class_set_layout_manager_type(c, GTK_TYPE_BIN_LAYOUT);
    gtk_widget_class_set_accessible_role(c, GTK_ACCESSIBLE_ROLE_METER);
}
void gtk_level_bar__changed(GtkLevelBar *l, int prop) {
    level_update(l);
}
void gtk_level_bar_add_offset_value(GtkLevelBar *l, const char *name, double v) {
    g_hash_table_replace(V(l)->offsets, g_strdup(name), g_memdup2(&v, sizeof v));
    level_update(l);
}
void gtk_level_bar_remove_offset_value(GtkLevelBar *l, const char *name) {
    if (name)
        g_hash_table_remove(V(l)->offsets, name);
    level_update(l);
}
gboolean gtk_level_bar_get_offset_value(GtkLevelBar *l, const char *name, double *v) {
    double *found = name ? g_hash_table_lookup(V(l)->offsets, name) : NULL;
    if (found && v)
        *v = *found;
    return found != NULL;
}
GtkWidget *gtk_level_bar_new_for_interval(double min, double max) {
    return g_object_new(GTK_TYPE_LEVEL_BAR, "min-value", min, "max-value", max, NULL);
}
