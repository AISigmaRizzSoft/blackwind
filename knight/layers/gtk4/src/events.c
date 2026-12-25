/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Who gets the pointer and the keyboard, and what controllers make of it. */
#include "internal.h"
#include <math.h>
#include <string.h>

#define C(c) GTK_EVENT_CONTROLLER_P(c)
#define G(g) GTK_GESTURE_P(g)

static KgWindow *over;         /* window with the pointer */
static double px, py;          /* where it is there */
static GtkWidget *grab;        /* gets everything until the buttons are up */
static int held;               /* how many of them are down */
static GPtrArray *hovered;     /* what the pointer is in, from the inside */
static KgWindow *keys;         /* window with the keyboard */
static GList *active;          /* gestures that go on */
static GdkEvent *current;      /* the last event */
static int edge;               /* of the window, where it can be resized */
static GtkWidget *tip_for;
static guint tip_timer;

GdkEvent *gtk_get_current_event(void) {
    return current ? gdk_event_ref(current) : NULL;
}

/* A point in the content of a widget, from one in its window. */
static void to_widget(GtkWidget *w, double x, double y, double *ox, double *oy) {
    KgWindow *window = kg_window_of(w);
    const KnStyle *s = window ? kg_css(window->widget) : NULL;
    if (!window) {
        *ox = *oy = 0;
        return;
    }
    gtk_widget_translate_coordinates(window->widget, w, x - kg_side(s, 3), y - kg_side(s, 0), ox, oy);
}

/* ---- Controllers and widgets ---- */

void kg_controller_set_widget(GtkEventController *c, GtkWidget *w) {
    if (!w)
        gtk_event_controller_reset(c);
    gtk_event_controller__put_widget(c, w);
}

static void attached(GtkEventController *c, GtkWidget *w) {
    if (GTK_IS_EVENT_CONTROLLER_MOTION(c) && hovered && g_ptr_array_find(hovered, w, NULL))
        gtk_event_controller_motion__put_contains_pointer(GTK_EVENT_CONTROLLER_MOTION(c), TRUE);
}

void gtk_widget_add_controller(GtkWidget *w, GtkEventController *c) {
    g_return_if_fail(GTK_IS_WIDGET(w) && GTK_IS_EVENT_CONTROLLER(c) && !C(c)->widget);
    if (!W(w)->controllers)
        W(w)->controllers = g_ptr_array_new();
    g_ptr_array_add(W(w)->controllers, c); /* and its reference */
    kg_controller_set_widget(c, w);
    attached(c, w);
}

void gtk_widget_remove_controller(GtkWidget *w, GtkEventController *c) {
    if (W(w)->controllers && g_ptr_array_remove(W(w)->controllers, c)) {
        kg_controller_set_widget(c, NULL);
        g_object_unref(c);
    }
}

GListModel *gtk_widget_observe_controllers(GtkWidget *w) {
    GPtrArray *a = W(w)->controllers;
    GListStore *l = g_list_store_new(GTK_TYPE_EVENT_CONTROLLER);
    for (guint i = 0; a && i < a->len; i++)
        g_list_store_append(l, a->pdata[i]);
    return G_LIST_MODEL(l);
}

GtkWidget *gtk_event_controller_get_widget(GtkEventController *c) {
    return C(c)->widget;
}
void gtk_event_controller_set_static_name(GtkEventController *c, const char *name) {
    gtk_event_controller_set_name(c, name);
}
GdkEvent *gtk_event_controller_get_current_event(GtkEventController *c) {
    return C(c)->event;
}
guint32 gtk_event_controller_get_current_event_time(GtkEventController *c) {
    return C(c)->event ? gdk_event_get_time(C(c)->event) : 0;
}
GdkDevice *gtk_event_controller_get_current_event_device(GtkEventController *c) {
    return C(c)->event ? gdk_event_get_device(C(c)->event) : NULL;
}
GdkModifierType gtk_event_controller_get_current_event_state(GtkEventController *c) {
    return C(c)->event ? gdk_event_get_modifier_state(C(c)->event) : 0;
}

/* ---- Gestures ---- */

/* Between 0 and what it is after so many milliseconds and pixels. */
#define DOUBLE_TIME 400
#define DOUBLE_DISTANCE 5
#define DRAG_THRESHOLD 8

static void stop_click(GtkGestureClick *c) {
    GTK_GESTURE_CLICK_P(c)->presses = 0;
    g_signal_emit_by_name(c, "stopped");
}

static void stop_timer(gpointer g) {
    if (GTK_GESTURE_LONG_PRESS_P(g)->timer) {
        g_source_remove(GTK_GESTURE_LONG_PRESS_P(g)->timer);
        GTK_GESTURE_LONG_PRESS_P(g)->timer = 0;
        g_signal_emit_by_name(g, "cancelled");
    }
}

static void end(GtkGesture *g, gboolean cancelled) {
    GtkGestureFields *f = G(g);
    if (!f->on || f->ending)
        return;
    f->ending = TRUE;
    g_object_ref(g);
    if (cancelled)
        g_signal_emit_by_name(g, "cancel", NULL);
    if (GTK_IS_GESTURE_CLICK(g)) {
        GtkGestureClickFields *c = GTK_GESTURE_CLICK_P(g);
        if (cancelled)
            stop_click(GTK_GESTURE_CLICK(g));
        else
            g_signal_emit_by_name(g, "released", MAX(c->presses, 1), f->x, f->y);
    } else if (GTK_IS_GESTURE_DRAG(g)) {
        g_signal_emit_by_name(g, "drag-end", f->x - f->start_x, f->y - f->start_y);
    } else if (GTK_IS_GESTURE_LONG_PRESS(g)) {
        stop_timer(g);
    } else if (GTK_IS_GESTURE_SWIPE(g) && !cancelled) {
        g_signal_emit_by_name(g, "swipe", GTK_GESTURE_SWIPE_P(g)->vx, GTK_GESTURE_SWIPE_P(g)->vy);
    }
    g_signal_emit_by_name(g, "end", NULL);
    f->on = f->ending = FALSE;
    f->pressed = 0;
    f->state = GTK_EVENT_SEQUENCE_NONE;
    active = g_list_remove(active, g);
    g_object_unref(g);
}

static gboolean long_pressed(gpointer g) {
    GTK_GESTURE_LONG_PRESS_P(g)->timer = 0;
    g_signal_emit_by_name(g, "pressed", G(g)->start_x, G(g)->start_y);
    return G_SOURCE_REMOVE;
}

static void begin(GtkGesture *g, GdkEvent *e, double x, double y) {
    GtkGestureFields *f = G(g);
    f->on = TRUE;
    f->state = GTK_EVENT_SEQUENCE_NONE;
    f->x = f->start_x = x;
    f->y = f->start_y = y;
    f->pressed = gdk_button_event_get_button(e);
    f->time = gdk_event_get_time(e);
    active = g_list_prepend(active, g);
    if (GTK_IS_GESTURE_CLICK(g)) {
        GtkGestureClickFields *c = GTK_GESTURE_CLICK_P(g);
        gboolean again = c->presses && c->last_button == f->pressed && f->time - c->last_time < DOUBLE_TIME &&
                         hypot(x - c->last_x, y - c->last_y) < DOUBLE_DISTANCE;
        c->presses = again ? c->presses + 1 : 1;
        c->last_button = f->pressed;
        c->last_time = f->time;
        c->last_x = x;
        c->last_y = y;
        g_signal_emit_by_name(g, "begin", NULL);
        g_signal_emit_by_name(g, "pressed", c->presses, x, y);
        return;
    }
    g_signal_emit_by_name(g, "begin", NULL);
    if (GTK_IS_GESTURE_DRAG(g)) {
        g_signal_emit_by_name(g, "drag-begin", x, y);
    } else if (GTK_IS_GESTURE_LONG_PRESS(g)) {
        double by = gtk_gesture_long_press_get_delay_factor(GTK_GESTURE_LONG_PRESS(g));
        GTK_GESTURE_LONG_PRESS_P(g)->timer = g_timeout_add(500 * by, long_pressed, g);
    } else if (GTK_IS_GESTURE_SWIPE(g)) {
        GtkGestureSwipeFields *s = GTK_GESTURE_SWIPE_P(g);
        s->old_x = x, s->old_y = y, s->old_time = f->time, s->vx = s->vy = 0;
    }
}

static void update(GtkGesture *g, GdkEvent *e, double x, double y) {
    GtkGestureFields *f = G(g);
    f->x = x;
    f->y = y;
    g_signal_emit_by_name(g, "update", NULL);
    double dx = x - f->start_x, dy = y - f->start_y;
    if (GTK_IS_GESTURE_CLICK(g)) {
        if (GTK_GESTURE_CLICK_P(g)->presses && hypot(dx, dy) >= DRAG_THRESHOLD)
            stop_click(GTK_GESTURE_CLICK(g));
    } else if (GTK_IS_GESTURE_DRAG(g)) {
        g_signal_emit_by_name(g, "drag-update", dx, dy);
        if (GTK_IS_GESTURE_PAN(g)) {
            gboolean across = GTK_GESTURE_PAN_P(g)->orientation == GTK_ORIENTATION_HORIZONTAL;
            GtkPanDirection d = across ? (dx < 0 ? GTK_PAN_DIRECTION_LEFT : GTK_PAN_DIRECTION_RIGHT)
                                       : (dy < 0 ? GTK_PAN_DIRECTION_UP : GTK_PAN_DIRECTION_DOWN);
            g_signal_emit_by_name(g, "pan", d, fabs(across ? dx : dy));
        }
    } else if (GTK_IS_DRAG_SOURCE(g)) {
        if (hypot(dx, dy) >= DRAG_THRESHOLD)
            kg_drag_from(GTK_DRAG_SOURCE(g), f->start_x, f->start_y);
    } else if (GTK_IS_GESTURE_LONG_PRESS(g)) {
        if (hypot(dx, dy) >= DRAG_THRESHOLD)
            stop_timer(g);
    } else if (GTK_IS_GESTURE_SWIPE(g)) {
        GtkGestureSwipeFields *s = GTK_GESTURE_SWIPE_P(g);
        double t = gdk_event_get_time(e) - s->old_time;
        if (t >= 10) {
            s->vx = (x - s->old_x) * 1000 / t;
            s->vy = (y - s->old_y) * 1000 / t;
            s->old_x = x, s->old_y = y, s->old_time = gdk_event_get_time(e);
        }
    }
}

/* Touch only. With one pointer these never start. */
static gboolean needs_fingers(GtkGesture *g) {
    return GTK_IS_GESTURE_ZOOM(g) || GTK_IS_GESTURE_ROTATE(g) || g_object_get_data(G_OBJECT(g), "kg-points") ||
           (GTK_IS_GESTURE_SINGLE(g) && gtk_gesture_single_get_touch_only(GTK_GESTURE_SINGLE(g))) ||
           GTK_IS_GESTURE_STYLUS(g) || GTK_GESTURE_P(g)->n_points > 1;
}

static gboolean gesture(GtkGesture *g, GdkEvent *e, double x, double y) {
    GtkGestureFields *f = G(g);
    GdkEventType t = gdk_event_get_event_type(e);
    if (needs_fingers(g))
        return FALSE;
    if (t == GDK_BUTTON_PRESS || t == GDK_BUTTON_RELEASE || t == GDK_MOTION_NOTIFY) {
        g_clear_pointer(&f->last, gdk_event_unref);
        f->last = gdk_event_ref(e);
    }
    if (t == GDK_BUTTON_PRESS) {
        guint wanted = GTK_IS_GESTURE_SINGLE(g) ? gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(g)) : 1;
        if (f->on || (wanted && wanted != gdk_button_event_get_button(e)))
            return FALSE;
        begin(g, e, x, y);
    } else if (!f->on) {
        return FALSE;
    } else if (t == GDK_MOTION_NOTIFY) {
        update(g, e, x, y);
    } else if (t == GDK_BUTTON_RELEASE && (int) gdk_button_event_get_button(e) == f->pressed) {
        f->x = x;
        f->y = y;
        gboolean claimed = f->state == GTK_EVENT_SEQUENCE_CLAIMED;
        end(g, FALSE);
        return claimed;
    }
    return f->state == GTK_EVENT_SEQUENCE_CLAIMED;
}

static gboolean one_state(GtkGesture *g, GtkEventSequenceState s) {
    GtkGestureFields *f = G(g);
    if (!f->on || f->state == s || (f->state != GTK_EVENT_SEQUENCE_NONE && s == GTK_EVENT_SEQUENCE_NONE))
        return FALSE;
    f->state = s;
    g_signal_emit_by_name(g, "sequence-state-changed", NULL, s);
    if (s == GTK_EVENT_SEQUENCE_DENIED)
        end(g, TRUE);
    return TRUE;
}

gboolean gtk_gesture_set_state(GtkGesture *g, GtkEventSequenceState s) {
    g_object_ref(g);
    gboolean done = one_state(g, s);
    GList *group = g_list_copy(G(g)->group);
    for (GList *i = group; i; i = i->next)
        if (i->data != g)
            one_state(i->data, s);
    if (done && s == GTK_EVENT_SEQUENCE_CLAIMED) {
        /* Nothing below it goes on. */
        GtkWidget *mine = C(g)->widget;
        GList *others = g_list_copy_deep(active, (GCopyFunc) g_object_ref, NULL);
        for (GList *i = others; i; i = i->next) {
            GtkWidget *w = C(i->data)->widget;
            if (i->data == g || g_list_find(group, i->data) || !w || !mine)
                continue;
            if (w == mine || gtk_widget_is_ancestor(w, mine))
                end(i->data, TRUE);
        }
        g_list_free_full(others, g_object_unref);
    }
    g_list_free(group);
    g_object_unref(g);
    return done;
}

gboolean gtk_gesture_set_sequence_state(GtkGesture *g, GdkEventSequence *q, GtkEventSequenceState s) {
    return gtk_gesture_set_state(g, s);
}
GtkEventSequenceState gtk_gesture_get_sequence_state(GtkGesture *g, GdkEventSequence *q) {
    return G(g)->state;
}
gboolean gtk_gesture_is_active(GtkGesture *g) {
    return G(g)->on;
}
gboolean gtk_gesture_is_recognized(GtkGesture *g) {
    return G(g)->on;
}
gboolean gtk_gesture_handles_sequence(GtkGesture *g, GdkEventSequence *q) {
    return G(g)->on && !q;
}
GList *gtk_gesture_get_sequences(GtkGesture *g) {
    return G(g)->on ? g_list_prepend(NULL, NULL) : NULL;
}
GdkEventSequence *gtk_gesture_get_last_updated_sequence(GtkGesture *g) {
    return NULL;
}
GdkEvent *gtk_gesture_get_last_event(GtkGesture *g, GdkEventSequence *q) {
    return G(g)->last;
}
GdkDevice *gtk_gesture_get_device(GtkGesture *g) {
    return G(g)->on ? kg_pointer() : NULL;
}
gboolean gtk_gesture_get_point(GtkGesture *g, GdkEventSequence *q, double *x, double *y) {
    if (x)
        *x = G(g)->x;
    if (y)
        *y = G(g)->y;
    return G(g)->on;
}
gboolean gtk_gesture_get_bounding_box_center(GtkGesture *g, double *x, double *y) {
    return gtk_gesture_get_point(g, NULL, x, y);
}
gboolean gtk_gesture_get_bounding_box(GtkGesture *g, GdkRectangle *r) {
    *r = (GdkRectangle) {G(g)->x, G(g)->y, 0, 0};
    return G(g)->on;
}
guint gtk_gesture_single_get_current_button(GtkGestureSingle *g) {
    return G(g)->pressed;
}
GdkEventSequence *gtk_gesture_single_get_current_sequence(GtkGestureSingle *g) {
    return NULL;
}
gboolean gtk_gesture_drag_get_start_point(GtkGestureDrag *g, double *x, double *y) {
    if (x)
        *x = G(g)->start_x;
    if (y)
        *y = G(g)->start_y;
    return G(g)->on;
}
gboolean gtk_gesture_drag_get_offset(GtkGestureDrag *g, double *x, double *y) {
    if (x)
        *x = G(g)->x - G(g)->start_x;
    if (y)
        *y = G(g)->y - G(g)->start_y;
    return G(g)->on;
}
gboolean gtk_gesture_swipe_get_velocity(GtkGestureSwipe *g, double *x, double *y) {
    *x = GTK_GESTURE_SWIPE_P(g)->vx;
    *y = GTK_GESTURE_SWIPE_P(g)->vy;
    return G(g)->on;
}
double gtk_gesture_zoom_get_scale_delta(GtkGestureZoom *g) {
    return 1;
}
double gtk_gesture_rotate_get_angle_delta(GtkGestureRotate *g) {
    return 0;
}

/* All in a group have the same list. */
void gtk_gesture_group(GtkGesture *g, GtkGesture *with) {
    GList *all = NULL;
    GList *a = G(g)->group, *b = G(with)->group;
    if (gtk_gesture_is_grouped_with(g, with))
        return;
    all = g_list_concat(a ? g_list_copy(a) : g_list_prepend(NULL, g), b ? g_list_copy(b) : g_list_prepend(NULL, with));
    for (GList *i = all; i; i = i->next) {
        g_list_free(G(i->data)->group);
        G(i->data)->group = g_list_copy(all);
    }
    g_list_free(all);
}
void gtk_gesture_ungroup(GtkGesture *g) {
    for (GList *i = G(g)->group; i; i = i->next)
        if (i->data != g)
            G(i->data)->group = g_list_remove(G(i->data)->group, g);
    g_clear_pointer(&G(g)->group, g_list_free);
}
GList *gtk_gesture_get_group(GtkGesture *g) {
    return G(g)->group ? g_list_copy(G(g)->group) : g_list_prepend(NULL, g);
}
gboolean gtk_gesture_is_grouped_with(GtkGesture *g, GtkGesture *with) {
    return g == with || g_list_find(G(g)->group, with);
}

void gtk_gesture__finalize(GtkGesture *g) {
    gtk_gesture_ungroup(g);
    active = g_list_remove(active, g);
    g_clear_pointer(&G(g)->last, gdk_event_unref);
}
void gtk_gesture_long_press__finalize(GtkGestureLongPress *g) {
    if (GTK_GESTURE_LONG_PRESS_P(g)->timer)
        g_source_remove(GTK_GESTURE_LONG_PRESS_P(g)->timer);
}
void gtk_gesture_single__init(GtkGestureSingle *g) {
    GTK_GESTURE_SINGLE_P(g)->button = GDK_BUTTON_PRIMARY;
}

void gtk_event_controller_reset(GtkEventController *c) {
    if (GTK_IS_GESTURE(c)) {
        end(GTK_GESTURE(c), TRUE);
    } else if (GTK_IS_EVENT_CONTROLLER_MOTION(c)) {
        GtkEventControllerMotion *m = GTK_EVENT_CONTROLLER_MOTION(c);
        gtk_event_controller_motion__put_is_pointer(m, FALSE);
        if (gtk_event_controller_motion__put_contains_pointer(m, FALSE))
            g_signal_emit_by_name(c, "leave");
    }
}

/* ---- Other controllers ---- */

static gboolean key(GtkEventControllerKey *c, GdkEvent *e) {
    gboolean done = FALSE, down = gdk_event_get_event_type(e) == GDK_KEY_PRESS;
    GtkIMContext *im = GTK_EVENT_CONTROLLER_KEY_P(c)->im;
    if (gdk_key_event_is_modifier(e))
        g_signal_emit_by_name(c, "modifiers", gdk_event_get_modifier_state(e), &done);
    if (im && gtk_im_context_filter_keypress(im, e)) {
        g_signal_emit_by_name(c, "im-update");
        return TRUE;
    }
    if (done)
        return TRUE;
    guint symbol = gdk_key_event_get_keyval(e), code = gdk_key_event_get_keycode(e);
    if (down)
        g_signal_emit_by_name(c, "key-pressed", symbol, code, gdk_event_get_modifier_state(e), &done);
    else
        g_signal_emit_by_name(c, "key-released", symbol, code, gdk_event_get_modifier_state(e));
    return done;
}

GtkIMContext *gtk_event_controller_key_get_im_context(GtkEventControllerKey *c) {
    return GTK_EVENT_CONTROLLER_KEY_P(c)->im;
}
void gtk_event_controller_key_set_im_context(GtkEventControllerKey *c, GtkIMContext *im) {
    g_set_object(&GTK_EVENT_CONTROLLER_KEY_P(c)->im, im);
}
void gtk_event_controller_key__finalize(GtkEventControllerKey *c) {
    g_clear_object(&GTK_EVENT_CONTROLLER_KEY_P(c)->im);
}
guint gtk_event_controller_key_get_group(GtkEventControllerKey *c) {
    return 0;
}
gboolean gtk_event_controller_key_forward(GtkEventControllerKey *c, GtkWidget *to) {
    if (!C(c)->event || !gtk_widget_get_realized(to))
        return FALSE;
    GPtrArray *a = W(to)->controllers;
    gboolean done = FALSE;
    for (int phase = GTK_PHASE_CAPTURE; phase <= GTK_PHASE_TARGET && !done; phase++)
        for (guint i = 0; a && i < a->len && !done; i++) {
            int p = phase == GTK_PHASE_CAPTURE ? GTK_PHASE_CAPTURE : phase == GTK_PHASE_BUBBLE ? GTK_PHASE_TARGET
                                                                                               : GTK_PHASE_BUBBLE;
            if (a->pdata[i] != (gpointer) c && C(a->pdata[i])->propagation_phase == p)
                done = kg_controller_handle(a->pdata[i], C(c)->event, 0, 0);
        }
    return done || kg_run_class_shortcuts(to, C(c)->event);
}

static gboolean scroll(GtkEventControllerScroll *c, GdkEvent *e) {
    GtkEventControllerScrollFields *f = GTK_EVENT_CONTROLLER_SCROLL_P(c);
    double dx, dy;
    gboolean done = FALSE;
    gdk_scroll_event_get_deltas(e, &dx, &dy);
    if (gdk_event_get_modifier_state(e) & GDK_SHIFT_MASK && dx == 0) {
        dx = dy;
        dy = 0;
    }
    if (!(f->flags & GTK_EVENT_CONTROLLER_SCROLL_HORIZONTAL))
        dx = 0;
    if (!(f->flags & GTK_EVENT_CONTROLLER_SCROLL_VERTICAL))
        dy = 0;
    if (f->flags & GTK_EVENT_CONTROLLER_SCROLL_DISCRETE && gdk_scroll_event_get_unit(e) == GDK_SCROLL_UNIT_SURFACE) {
        /* About as far as a notch. */
        f->left_x += dx / 15;
        f->left_y += dy / 15;
        dx = trunc(f->left_x);
        dy = trunc(f->left_y);
        f->left_x -= dx;
        f->left_y -= dy;
    }
    if (dx != 0 || dy != 0)
        g_signal_emit_by_name(c, "scroll", dx, dy, &done);
    return done;
}
GdkScrollUnit gtk_event_controller_scroll_get_unit(GtkEventControllerScroll *c) {
    return C(c)->event ? gdk_scroll_event_get_unit(C(c)->event) : GDK_SCROLL_UNIT_WHEEL;
}

gboolean kg_controller_handle(GtkEventController *c, GdkEvent *e, double x, double y) {
    GdkEventType t = gdk_event_get_event_type(e);
    gboolean is_key = t == GDK_KEY_PRESS || t == GDK_KEY_RELEASE, done = FALSE;
    GdkEvent *before = C(c)->event;
    g_object_ref(c);
    C(c)->event = gdk_event_ref(e);
    if (GTK_IS_GESTURE(c)) {
        done = gesture(GTK_GESTURE(c), e, x, y);
    } else if (GTK_IS_EVENT_CONTROLLER_KEY(c)) {
        done = is_key && key(GTK_EVENT_CONTROLLER_KEY(c), e);
    } else if (GTK_IS_SHORTCUT_CONTROLLER(c)) {
        done = t == GDK_KEY_PRESS && kg_run_shortcuts(C(c)->widget, G_LIST_MODEL(c), e);
    } else if (GTK_IS_EVENT_CONTROLLER_MOTION(c)) {
        if (t == GDK_MOTION_NOTIFY)
            g_signal_emit_by_name(c, "motion", x, y);
    } else if (GTK_IS_EVENT_CONTROLLER_SCROLL(c)) {
        done = t == GDK_SCROLL && scroll(GTK_EVENT_CONTROLLER_SCROLL(c), e);
    } else if (GTK_IS_EVENT_CONTROLLER_LEGACY(c)) {
        g_signal_emit_by_name(c, "event", e, &done);
    }
    if (C(c)->event)
        gdk_event_unref(C(c)->event);
    C(c)->event = before;
    g_object_unref(c);
    return done;
}

/* ---- The way of an event ---- */

static gboolean phase(GtkWidget *w, GtkPropagationPhase p, GtkWidget *target, GdkEvent *e) {
    GPtrArray *a = W(w)->controllers;
    if (!a || !a->len)
        return FALSE;
    double x = 0, y = 0;
    to_widget(w, px, py, &x, &y);
    gboolean same = kg_window_of(w) == kg_window_of(target), done = FALSE;
    /* The list may change on the way. */
    GPtrArray *now = g_ptr_array_copy(a, (GCopyFunc) g_object_ref, NULL);
    g_ptr_array_set_free_func(now, g_object_unref);
    for (guint i = now->len; i-- > 0;) {
        GtkEventController *c = now->pdata[i];
        if (C(c)->widget == w && C(c)->propagation_phase == p && (same || C(c)->propagation_limit == GTK_LIMIT_NONE))
            done |= kg_controller_handle(c, e, x, y);
    }
    g_ptr_array_unref(now);
    return done;
}

static gboolean propagate(GtkWidget *target, GdkEvent *e) {
    GPtrArray *way = g_ptr_array_new_with_free_func(g_object_unref);
    for (GtkWidget *w = target; w; w = W(w)->parent)
        g_ptr_array_add(way, g_object_ref(w));
    GdkEvent *old = current;
    current = gdk_event_ref(e);
    gboolean done = FALSE, is_key = gdk_event_get_event_type(e) == GDK_KEY_PRESS;
    for (guint i = way->len; i-- > 0 && !done;)
        done = phase(way->pdata[i], GTK_PHASE_CAPTURE, target, e);
    if (!done)
        done = phase(target, GTK_PHASE_TARGET, target, e);
    for (guint i = 0; i < way->len && !done; i++) {
        done = phase(way->pdata[i], GTK_PHASE_BUBBLE, target, e);
        if (!done && is_key && gtk_widget_is_sensitive(way->pdata[i]))
            done = kg_run_class_shortcuts(way->pdata[i], e);
    }
    gdk_event_unref(current);
    current = old;
    g_ptr_array_unref(way);
    return done;
}

/* ---- What the pointer is over ---- */

static void crossing(GtkWidget *w, GdkEventType type, gboolean is_pointer) {
    kg_state(w, GTK_STATE_FLAG_PRELIGHT, type == GDK_ENTER_NOTIFY);
    GPtrArray *a = W(w)->controllers;
    double x, y;
    to_widget(w, px, py, &x, &y);
    for (guint i = a ? a->len : 0; i-- > 0;) {
        if (i >= a->len || !GTK_IS_EVENT_CONTROLLER_MOTION(a->pdata[i]))
            continue;
        GtkEventControllerMotion *m = GTK_EVENT_CONTROLLER_MOTION(a->pdata[i]);
        gtk_event_controller_motion__put_is_pointer(m, is_pointer);
        if (!gtk_event_controller_motion__put_contains_pointer(m, type == GDK_ENTER_NOTIFY))
            continue;
        if (type == GDK_ENTER_NOTIFY)
            g_signal_emit_by_name(m, "enter", x, y);
        else
            g_signal_emit_by_name(m, "leave");
    }
}

static void update_cursor(void) {
    static const char *const edges[] = {
        [KN_TOP] = "n-resize", [KN_BOTTOM] = "s-resize", [KN_LEFT] = "w-resize", [KN_RIGHT] = "e-resize",
        [KN_TOP | KN_LEFT] = "nw-resize", [KN_TOP | KN_RIGHT] = "ne-resize",
        [KN_BOTTOM | KN_LEFT] = "sw-resize", [KN_BOTTOM | KN_RIGHT] = "se-resize",
    };
    if (edge) {
        kn_set_cursor(edges[edge]);
        return;
    }
    for (guint i = 0; hovered && i < hovered->len; i++) {
        GdkCursor *c = W(hovered->pdata[i])->cursor;
        for (; c && !gdk_cursor_get_name(c); c = gdk_cursor_get_fallback(c)) {}
        if (c) {
            kn_set_cursor(gdk_cursor_get_name(c));
            return;
        }
    }
    if (over)
        kn_set_cursor("default");
}

void kg_set_cursor(GtkWidget *w) {
    if (hovered && g_ptr_array_find(hovered, w, NULL))
        update_cursor();
}

static void hide_tip(void);
static gboolean show_tip(gpointer);

static void hover(GtkWidget *target) {
    if (!hovered)
        hovered = g_ptr_array_new();
    if ((hovered->len ? hovered->pdata[0] : NULL) == target)
        return;
    GPtrArray *old = hovered;
    hovered = g_ptr_array_new();
    for (GtkWidget *w = target; w; w = W(w)->window ? NULL : W(w)->parent)
        g_ptr_array_add(hovered, w);
    for (guint i = 0; i < old->len; i++) {
        GtkWidget *w = old->pdata[i];
        if (!w)
            continue;
        /* kg_forget() looks here too. */
        old->pdata[i] = NULL;
        if (!g_ptr_array_find(hovered, w, NULL))
            crossing(w, GDK_LEAVE_NOTIFY, FALSE);
        else if (i == 0)
            crossing(w, GDK_ENTER_NOTIFY, FALSE);
    }
    g_ptr_array_unref(old);
    for (guint i = hovered->len; i-- > 0;)
        if (i < hovered->len)
            crossing(hovered->pdata[i], GDK_ENTER_NOTIFY, i == 0);
    update_cursor();
    hide_tip();
    if (target)
        tip_timer = g_timeout_add(500, show_tip, NULL);
}

static GtkWidget *under_pointer(void) {
    if (!over || !W(over->widget)->mapped)
        return NULL;
    const KnStyle *s = kg_css(over->widget);
    GtkWidget *w = gtk_widget_pick(over->widget, px - kg_side(s, 3), py - kg_side(s, 0), GTK_PICK_DEFAULT);
    return w ? w : over->widget;
}

void kg_pointer_check(void) {
    if (!grab)
        hover(under_pointer());
}

KgWindow *kg_pointer_window(double *x, double *y) {
    *x = px;
    *y = py;
    return over;
}

/* ---- Tooltips ---- */

static int tip_window;
static KnNode tip_node, tip_text;

static void hide_tip(void) {
    g_clear_handle_id(&tip_timer, g_source_remove);
    if (tip_window) {
        kn_close(tip_window);
        kn_free(tip_node);
        tip_window = 0;
    }
    tip_for = NULL;
}

static gboolean show_tip(gpointer data) {
    tip_timer = 0;
    for (guint i = 0; hovered && i < hovered->len && !held; i++) {
        GtkWidget *w = hovered->pdata[i];
        if (!W(w)->has_tooltip || !over)
            continue;
        char *text = NULL;
        double x, y;
        to_widget(w, px, py, &x, &y);
        GtkTooltip *tip = g_object_new(GTK_TYPE_TOOLTIP, NULL);
        gboolean yes = FALSE;
        g_signal_emit_by_name(w, "query-tooltip", (int) x, (int) y, FALSE, tip, &yes);
        if (yes)
            text = g_strdup(g_object_get_data(G_OBJECT(tip), "kg-text"));
        g_object_unref(tip);
        if (!text || !*text) {
            g_free(text);
            continue;
        }
        float tw, th, base;
        KnStyle s = {sizeof s}, t = {sizeof t};
        tip_node = kn_node(KN_BOX, "tooltip");
        tip_text = kn_node(KN_TEXT, "label");
        kn_insert(tip_node, tip_text, 0);
        kn_set_text(tip_text, text);
        kn_set_lines(tip_text, &(KnLines) {sizeof(KnLines), .wrap = 1});
        kn_style(tip_node, &s);
        kn_style(tip_text, &t);
        kn_text_size(tip_text, 400, &tw, &th, &base);
        double iw = tw + kg_side(&t, 1) + kg_side(&t, 3), ih = th + kg_side(&t, 0) + kg_side(&t, 2);
        int width = ceil(iw + kg_side(&s, 1) + kg_side(&s, 3)), height = ceil(ih + kg_side(&s, 0) + kg_side(&s, 2));
        kn_put(tip_text, kg_side(&s, 3), kg_side(&s, 0), iw, ih);
        kn_put(tip_node, 0, 0, width, height);
        KnPlace p = {sizeof p, px, py, 1, 1, KN_BOTTOM, KN_BOTTOM, 0, 20, 0, 1, 0};
        tip_window = kn_popup(over->number, &p, width, height);
        tip_for = w;
        g_free(text);
        break;
    }
    return G_SOURCE_REMOVE;
}

/* It isn't a widget, so it draws itself. */
gboolean kg_tip_event(const KnEvent *e) {
    if (!tip_window || e->window != tip_window)
        return FALSE;
    if (e->kind == KN_PLACED)
        kn_draw(tip_window, tip_node, e->width, e->height);
    else if (e->kind == KN_CLOSED)
        hide_tip();
    return TRUE;
}

static gboolean real_query_tooltip(GtkWidget *w, int x, int y, gboolean keyboard, GtkTooltip *tip) {
    if (W(w)->tooltip_markup)
        gtk_tooltip_set_markup(tip, W(w)->tooltip_markup);
    else if (W(w)->tooltip_text)
        gtk_tooltip_set_text(tip, W(w)->tooltip_text);
    else
        return FALSE;
    return TRUE;
}
void kg_events_class(GtkWidgetClass *c) {
    c->query_tooltip = real_query_tooltip;
}
void gtk_tooltip_set_text(GtkTooltip *t, const char *text) {
    g_object_set_data_full(G_OBJECT(t), "kg-text", g_strdup(text), g_free);
}
void gtk_tooltip_set_markup(GtkTooltip *t, const char *markup) {
    char *text = NULL;
    if (markup)
        pango_parse_markup(markup, -1, 0, NULL, &text, NULL, NULL);
    g_object_set_data_full(G_OBJECT(t), "kg-text", text, g_free);
}
void gtk_tooltip_set_icon(GtkTooltip *t, GdkPaintable *p) {}
void gtk_tooltip_set_icon_from_icon_name(GtkTooltip *t, const char *name) {}
void gtk_tooltip_set_icon_from_gicon(GtkTooltip *t, GIcon *icon) {}
void gtk_tooltip_set_custom(GtkTooltip *t, GtkWidget *w) {}
void gtk_tooltip_set_tip_area(GtkTooltip *t, const GdkRectangle *r) {}

/* ---- From libknight ---- */

static void route_pointer(KgWindow *w, const KnEvent *e) {
    GdkEventType type = e->kind == KN_POINTER ? GDK_MOTION_NOTIFY
                        : e->kind == KN_SCROLL ? GDK_SCROLL
                        : e->down              ? GDK_BUTTON_PRESS
                                               : GDK_BUTTON_RELEASE;
    if (e->kind != KN_SCROLL) {
        over = w;
        px = e->x;
        py = e->y;
        if (e->kind == KN_BUTTON)
            hide_tip();
        int now = grab ? 0 : kg_window_edge(w, px, py);
        if (now != edge) {
            edge = now;
            update_cursor();
        }
        if (edge && type == GDK_BUTTON_PRESS && e->button == 1) {
            kn_start_resize(w->number, edge);
            return;
        }
    }
    if (kg_window_blocked(w))
        return;
    if (!grab)
        hover(under_pointer());
    GtkWidget *target = grab ? grab : hovered && hovered->len ? hovered->pdata[0] : NULL;
    if (!target)
        return;
    GdkEvent *event = kg_event_new(type, w, e);
    if (type == GDK_BUTTON_PRESS && held++ == 0) {
        grab = target;
        if (GTK_IS_WINDOW(W(target)->root))
            gtk_window_set_focus_visible(GTK_WINDOW(W(target)->root), FALSE);
    }
    gboolean sensitive = gtk_widget_is_sensitive(target);
    if (sensitive)
        propagate(target, event);
    if (type == GDK_BUTTON_RELEASE) {
        held = MAX(held - 1, 0);
        if (!held) {
            grab = NULL;
            /* Nobody told them how it ended. */
            while (active)
                end(active->data, TRUE);
            hover(under_pointer());
        }
    }
    gdk_event_unref(event);
}

void kg_let_go(void) {
    held = 0;
    grab = NULL;
    while (active)
        end(active->data, TRUE);
    hover(NULL);
    over = NULL;
}

static void route_key(KgWindow *w, const KnEvent *e) {
    GtkWidget *target = w->widget;
    GtkRoot *root = W(target)->root ? W(target)->root : (GtkRoot *) target;
    GtkWidget *focus = GTK_IS_ROOT(root) ? gtk_root_get_focus(root) : NULL;
    /* A popover without focus in it still gets keys first. */
    if (focus && (!w->popup || focus == target || gtk_widget_is_ancestor(focus, target)))
        target = focus;
    hide_tip();
    GdkEvent *event = kg_event_new(e->down ? GDK_KEY_PRESS : GDK_KEY_RELEASE, w, e);
    GtkWidget *top = GTK_IS_ROOT(root) ? g_object_ref(GTK_WIDGET(root)) : NULL;
    if (gtk_widget_get_mapped(target) && !kg_window_blocked(w)) {
        GdkEvent *old = current;
        current = event;
        gboolean done = top && kg_window_key(top, event, TRUE);
        current = old;
        if (!done && !propagate(target, event) && top)
            kg_window_key(top, event, FALSE);
    }
    g_clear_object(&top);
    gdk_event_unref(event);
}

void kg_route(KgWindow *w, const KnEvent *e) {
    g_object_ref(w->widget);
    GtkWidget *widget = w->widget;
    switch (e->kind) {
    case KN_POINTER:
    case KN_BUTTON:
    case KN_SCROLL:
        route_pointer(w, e);
        break;
    case KN_POINTER_LEFT:
        /* With a button down this means that the desktop moves or resizes the window
         * now, and keeps the release to itself. */
        if (over == w)
            kg_let_go();
        break;
    case KN_KEY:
        route_key(w, e);
        break;
    }
    g_object_unref(widget);
}

/* ---- Focus ---- */

static void focus_controllers(GtkWidget *w, gboolean contains, gboolean is) {
    GPtrArray *a = W(w)->controllers;
    for (guint i = a ? a->len : 0; i-- > 0;) {
        if (i >= a->len || !GTK_IS_EVENT_CONTROLLER_FOCUS(a->pdata[i]))
            continue;
        GtkEventControllerFocus *c = a->pdata[i];
        gtk_event_controller_focus__put_is_focus(c, is);
        if (gtk_event_controller_focus__put_contains_focus(c, contains))
            g_signal_emit_by_name(c, contains ? "enter" : "leave");
    }
}

GPtrArray *kg_way_up(GtkWidget *w) {
    GPtrArray *a = g_ptr_array_new_with_free_func(g_object_unref);
    for (; w; w = W(w)->parent)
        g_ptr_array_add(a, g_object_ref(w));
    return a;
}

/* The widget with the keyboard is another one now. Either may be missing. */
void kg_focus_moved(GtkWidget *old, GtkWidget *now) {
    GPtrArray *from = kg_way_up(old), *to = kg_way_up(now);
    for (guint i = 0; i < from->len; i++) {
        GtkWidget *w = from->pdata[i];
        gboolean stays = g_ptr_array_find(to, w, NULL);
        if (i == 0) {
            kg_state(w, GTK_STATE_FLAG_FOCUSED | GTK_STATE_FLAG_FOCUS_VISIBLE, FALSE);
            gtk_widget__put_has_focus(w, FALSE);
        }
        if (!stays)
            kg_state(w, GTK_STATE_FLAG_FOCUS_WITHIN, FALSE);
        focus_controllers(w, stays, FALSE);
    }
    for (guint i = to->len; i-- > 0;) {
        GtkWidget *w = to->pdata[i];
        GtkStateFlags f = GTK_STATE_FLAG_FOCUS_WITHIN;
        if (i == 0) {
            f |= GTK_STATE_FLAG_FOCUSED;
            if (GTK_IS_WINDOW(W(w)->root) && gtk_window_get_focus_visible(GTK_WINDOW(W(w)->root)))
                f |= GTK_STATE_FLAG_FOCUS_VISIBLE;
        }
        kg_state(w, f, TRUE);
        if (i == 0)
            gtk_widget__put_has_focus(w, TRUE);
        focus_controllers(w, TRUE, i == 0);
    }
    g_ptr_array_unref(from);
    g_ptr_array_unref(to);
    if (now && W(now)->mapped)
        kg_scroll_to_focus(now);
}

void kg_window_keys(KgWindow *w, gboolean here) {
    void kg_window_active(GtkWidget *, gboolean);
    keys = here ? w : keys == w ? NULL : keys;
    kg_window_active(w->widget, here);
}

/* ---- Widgets that go away ---- */

void kg_forget(GtkWidget *w) {
    if (tip_for == w)
        hide_tip();
    if (grab && (grab == w || gtk_widget_is_ancestor(grab, w)))
        grab = NULL;
    for (guint i = 0; hovered && i < hovered->len; i++)
        if (hovered->pdata[i] == w) {
            /* Everything up to here is in it. */
            for (guint n = 0; n <= i; n++) {
                GtkWidget *gone = hovered->pdata[0];
                g_ptr_array_remove_index(hovered, 0);
                if (!W(gone)->dying)
                    crossing(gone, GDK_LEAVE_NOTIFY, FALSE);
            }
            break;
        }
    kg_drag_forget(w);
    GPtrArray *a = W(w)->controllers;
    for (guint i = 0; a && i < a->len; i++)
        if (GTK_IS_GESTURE(a->pdata[i]))
            gtk_event_controller_reset(a->pdata[i]);
    if (W(w)->window) {
        if (over == W(w)->window)
            over = NULL;
        if (keys == W(w)->window)
            keys = NULL;
    }
}

gboolean gtk_drag_check_threshold(GtkWidget *w, int x, int y, int nx, int ny) {
    return abs(nx - x) > DRAG_THRESHOLD || abs(ny - y) > DRAG_THRESHOLD;
}
