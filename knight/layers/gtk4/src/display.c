/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* The display, its devices, windows and when they are drawn. */
#include "internal.h"
#include <glib-unix.h>
#include <locale.h>
#include <stdlib.h>
#include <string.h>

static GdkDisplay *display;
static GdkSeat *seat;
static GdkDevice *pointer, *keyboard;
static GListStore *monitors;
static GdkClipboard *clipboards[2];
static GList *windows;
static GdkFrameClock *frame_clock;
static void frame_shown(void);
static gint64 frame_time, frames;
static gboolean started;

/* A type for something of which GTK's headers only have an abstract parent. */
GType kg_subtype(GType parent, const char *name, GClassInitFunc init) {
    GType t = g_type_from_name(name);
    if (!t) {
        GTypeQuery q;
        g_type_query(parent, &q);
        t = g_type_register_static_simple(parent, name, q.class_size, init, q.instance_size, NULL, 0);
    }
    return t;
}

gint64 kg_now(void) {
    return g_get_monotonic_time();
}

/* ---- Events ---- */

typedef struct {
    GSource source;
    gpointer tag;
} Source;

static gboolean prepare(GSource *s, int *timeout) {
    kn_flush();
    *timeout = kn_timeout();
    return *timeout == 0;
}

static gboolean check(GSource *s) {
    return g_source_query_unix_fd(s, ((Source *) s)->tag) || kn_timeout() == 0;
}

static KgWindow *by_number(int number) {
    for (GList *i = windows; i; i = i->next)
        if (number && ((KgWindow *) i->data)->number == number)
            return i->data;
    return NULL;
}

static gboolean dispatch(GSource *s, GSourceFunc f, gpointer data) {
    gboolean kg_tip_event(const KnEvent *);
    KnEvent e = {sizeof e};
    while (kn_next(&e)) {
        if (kg_tip_event(&e))
            continue;
        KgWindow *w = by_number(e.window);
        switch (e.kind) {
        case KN_GONE:
            g_message("Lost connection to the desktop");
            _exit(1);
        case KN_OVER:
        case KN_OVER_LEFT:
        case KN_DROPPED:
        case KN_DRAGGED:
        case KN_DRAG_DROPPED:
        case KN_DRAG_DONE:
            kg_drag_event(w, &e);
            break;
        case KN_SEND:
            if (e.down) {
                kg_drag_event(w, &e);
                break;
            }
            /* fall through */
        case KN_CLIPBOARD:
        case KN_LOST:
            kg_clipboard_event(&e);
            break;
        case KN_FRAME:
            if (w) {
                w->waiting = FALSE;
                frame_shown();
                if (w->wants)
                    kg_window_wants(w);
            }
            break;
        case KN_CONFIGURE:
        case KN_PLACED:
        case KN_CLOSED:
            if (w)
                w->event(w->widget, &e);
            break;
        case KN_KEYS:
            if (w)
                kg_window_keys(w, e.down);
            break;
        default:
            if (w)
                kg_route(w, &e);
        }
    }
    return G_SOURCE_CONTINUE;
}

static GSourceFuncs functions = {prepare, check, dispatch, NULL};

gboolean kg_is_open(void) {
    return display != NULL;
}

gboolean kg_started(void) {
    return started;
}

gboolean kg_open(void) {
    static gboolean tried;
    if (display || tried)
        return display != NULL;
    tried = TRUE;
    const char *id = g_get_prgname();
    GApplication *app = g_application_get_default();
    if (app && g_application_get_application_id(app))
        id = g_application_get_application_id(app);
    if (kn_open(KN_VERSION, id ? id : "gtk"))
        return FALSE;
    display = g_object_new(kg_subtype(GDK_TYPE_DISPLAY, "KgDisplay", NULL), NULL);
    GDK_DISPLAY_P(display)->rgba = GDK_DISPLAY_P(display)->composited = TRUE;
    seat = g_object_new(kg_subtype(GDK_TYPE_SEAT, "KgSeat", NULL), "display", display, NULL);
    GType device = kg_subtype(GDK_TYPE_DEVICE, "KgDevice", NULL);
    pointer = g_object_new(device, "display", display, "name", "Pointer", "seat", seat, "source", GDK_SOURCE_MOUSE, NULL);
    GDK_DEVICE_P(pointer)->has_cursor = TRUE;
    keyboard = g_object_new(device, "display", display, "name", "Keyboard", "seat", seat, "source", GDK_SOURCE_KEYBOARD,
                            NULL);
    GSource *s = g_source_new(&functions, sizeof(Source));
    ((Source *) s)->tag = g_source_add_unix_fd(s, kn_fd(), G_IO_IN | G_IO_ERR | G_IO_HUP);
    g_source_set_priority(s, GDK_PRIORITY_EVENTS);
    g_source_attach(s, NULL);
    kg_css_changed();
    g_signal_emit_by_name(gdk_display_manager_get(), "display-opened", display);
    return TRUE;
}

GdkDisplay *kg_display(void) {
    kg_open();
    return display;
}
GdkSeat *kg_seat(void) {
    return seat;
}
GdkDevice *kg_pointer(void) {
    return pointer;
}
GdkDevice *kg_keyboard(void) {
    return keyboard;
}

/* ---- Starting ---- */

gboolean gtk_init_check(void) {
    if (started)
        return TRUE;
    setlocale(LC_ALL, "");
    g_type_ensure(GTK_TYPE_WIDGET);
    void kg_color_types(void);
    kg_color_types();
    started = kg_open();
    return started;
}

void gtk_init(void) {
    if (!gtk_init_check()) {
        g_warning("Failed to open display");
        exit(1);
    }
}

gboolean gtk_is_initialized(void) {
    return started;
}
void gtk_disable_setlocale(void) {}
void gtk_disable_portals(void) {}
void gdk_disable_vulkan(void) {}
void gdk_set_allowed_backends(const char *b) {}

/* As in the headers this was built with. */
guint gtk_get_major_version(void) {
    return GTK_MAJOR_VERSION;
}
guint gtk_get_minor_version(void) {
    return GTK_MINOR_VERSION;
}
guint gtk_get_micro_version(void) {
    return GTK_MICRO_VERSION;
}
guint gtk_get_binary_age(void) {
    return GTK_BINARY_AGE;
}
guint gtk_get_interface_age(void) {
    return GTK_INTERFACE_AGE;
}
const char *gtk_check_version(guint major, guint minor, guint micro) {
    if (major != GTK_MAJOR_VERSION)
        return major > GTK_MAJOR_VERSION ? "GTK version too old (major mismatch)" : "GTK version too new (major mismatch)";
    return GTK_CHECK_VERSION(major, minor, micro) ? NULL : "GTK version too old (micro mismatch)";
}
GtkDebugFlags gtk_get_debug_flags(void) {
    return 0;
}
void gtk_set_debug_flags(GtkDebugFlags f) {}
PangoLanguage *gtk_get_default_language(void) {
    return pango_language_get_default();
}
GtkTextDirection gtk_get_locale_direction(void) {
    return GTK_TEXT_DIR_LTR;
}

/* ---- Displays ---- */

GdkDisplay *gdk_display_get_default(void) {
    return display;
}
GdkDisplay *gdk_display_open(const char *name) {
    return kg_display();
}
const char *gdk_display_get_name(GdkDisplay *d) {
    const char *name = g_getenv("WAYLAND_DISPLAY");
    return name ? name : "wayland-0";
}
gboolean gdk_display_is_closed(GdkDisplay *d) {
    return FALSE;
}
void gdk_display_close(GdkDisplay *d) {}
void gdk_display_beep(GdkDisplay *d) {}
void gdk_display_sync(GdkDisplay *d) {
    kn_flush();
}
void gdk_display_flush(GdkDisplay *d) {
    kn_flush();
}
gboolean gdk_display_is_rgba(GdkDisplay *d) {
    return TRUE;
}
gboolean gdk_display_is_composited(GdkDisplay *d) {
    return TRUE;
}
gboolean gdk_display_supports_input_shapes(GdkDisplay *d) {
    return FALSE;
}
gboolean gdk_display_supports_shadow_width(GdkDisplay *d) {
    return FALSE;
}
GdkSeat *gdk_display_get_default_seat(GdkDisplay *d) {
    return seat;
}
GList *gdk_display_list_seats(GdkDisplay *d) {
    return g_list_prepend(NULL, seat);
}
gboolean gdk_display_device_is_grabbed(GdkDisplay *d, GdkDevice *device) {
    return FALSE;
}
void gdk_display_notify_startup_complete(GdkDisplay *d, const char *id) {}
const char *gdk_display_get_startup_notification_id(GdkDisplay *d) {
    return NULL;
}
GdkAppLaunchContext *gdk_display_get_app_launch_context(GdkDisplay *d) {
    return g_object_new(GDK_TYPE_APP_LAUNCH_CONTEXT, NULL);
}
void gdk_app_launch_context_set_desktop(GdkAppLaunchContext *c, int desktop) {}
void gdk_app_launch_context_set_timestamp(GdkAppLaunchContext *c, guint32 time) {}
void gdk_app_launch_context_set_icon(GdkAppLaunchContext *c, GIcon *icon) {}
void gdk_app_launch_context_set_icon_name(GdkAppLaunchContext *c, const char *name) {}
gboolean gdk_display_get_setting(GdkDisplay *d, const char *name, GValue *v) {
    return FALSE;
}
GdkClipboard *gdk_display_get_clipboard(GdkDisplay *d) {
    if (!clipboards[0])
        clipboards[0] = g_object_new(GDK_TYPE_CLIPBOARD, "display", d, NULL);
    return clipboards[0];
}
GdkClipboard *gdk_display_get_primary_clipboard(GdkDisplay *d) {
    if (!clipboards[1])
        clipboards[1] = g_object_new(GDK_TYPE_CLIPBOARD, "display", d, NULL);
    return clipboards[1];
}

/* What they are like now. Some screens don't say. */
static void read_monitors(void) {
    KnScreen all[16];
    for (int i = 0; i < G_N_ELEMENTS(all); i++)
        all[i].size = sizeof *all;
    int n = CLAMP(kn_screens(all, G_N_ELEMENTS(all)), 0, (int) G_N_ELEMENTS(all));
    if (!n) {
        all[0] = (KnScreen) {sizeof(KnScreen), 0, 0, 1920, 1080, 0, 0, 60000, 1, "Screen-1"};
        n = 1;
    }
    for (int i = 0; i < n; i++) {
        GdkMonitor *m = g_list_model_get_item(G_LIST_MODEL(monitors), i);
        if (!m) {
            m = g_object_new(GDK_TYPE_MONITOR, "display", display, NULL);
            GDK_MONITOR_P(m)->geometry = g_new0(GdkRectangle, 1);
            GDK_MONITOR_P(m)->valid = TRUE;
            g_list_store_append(monitors, m);
        }
        GdkMonitorFields *f = GDK_MONITOR_P(m);
        *f->geometry = (GdkRectangle) {all[i].x, all[i].y, all[i].width, all[i].height};
        f->width_mm = all[i].real_width, f->height_mm = all[i].real_height;
        f->refresh_rate = all[i].rate;
        f->scale = f->scale_factor = all[i].scale;
        if (g_strcmp0(f->connector, all[i].name)) {
            g_free(f->connector);
            f->connector = g_strdup(all[i].name);
        }
        g_object_unref(m);
    }
}
GListModel *gdk_display_get_monitors(GdkDisplay *d) {
    if (!monitors)
        monitors = g_list_store_new(GDK_TYPE_MONITOR);
    read_monitors();
    return G_LIST_MODEL(monitors);
}
/* The room that a new window has at most */
void kg_screen_size(int *w, int *h) {
    *w = *h = 0;
    GListModel *all = gdk_display_get_monitors(display);
    for (guint i = 0; i < g_list_model_get_n_items(all); i++) {
        GdkMonitor *m = g_list_model_get_item(all, i);
        *w = MAX(*w, GDK_MONITOR_P(m)->geometry->width);
        *h = MAX(*h, GDK_MONITOR_P(m)->geometry->height);
        g_object_unref(m);
    }
}
GdkMonitor *gdk_display_get_monitor_at_surface(GdkDisplay *d, GdkSurface *s) {
    GdkMonitor *m = g_list_model_get_item(gdk_display_get_monitors(d), 0);
    g_object_unref(m);
    return m;
}
void gdk_monitor_get_geometry(GdkMonitor *m, GdkRectangle *r) {
    *r = *GDK_MONITOR_P(m)->geometry;
}
gboolean gdk_monitor_is_valid(GdkMonitor *m) {
    return TRUE;
}

GdkDisplayManager *gdk_display_manager_get(void) {
    static GdkDisplayManager *m;
    if (!m)
        m = g_object_new(GDK_TYPE_DISPLAY_MANAGER, NULL);
    return m;
}
GdkDisplay *gdk_display_manager_get_default_display(GdkDisplayManager *m) {
    return display;
}
GSList *gdk_display_manager_list_displays(GdkDisplayManager *m) {
    return display ? g_slist_prepend(NULL, display) : NULL;
}
GdkDisplay *gdk_display_manager_open_display(GdkDisplayManager *m, const char *name) {
    return kg_display();
}

GdkSeatCapabilities gdk_seat_get_capabilities(GdkSeat *s) {
    return GDK_SEAT_CAPABILITY_POINTER | GDK_SEAT_CAPABILITY_KEYBOARD;
}
GdkDevice *gdk_seat_get_pointer(GdkSeat *s) {
    return pointer;
}
GdkDevice *gdk_seat_get_keyboard(GdkSeat *s) {
    return keyboard;
}
GList *gdk_seat_get_devices(GdkSeat *s, GdkSeatCapabilities c) {
    GList *l = c & GDK_SEAT_CAPABILITY_KEYBOARD ? g_list_prepend(NULL, keyboard) : NULL;
    return c & GDK_SEAT_CAPABILITY_POINTER ? g_list_prepend(l, pointer) : l;
}
GList *gdk_seat_get_tools(GdkSeat *s) {
    return NULL;
}
GdkSurface *gdk_device_get_surface_at_position(GdkDevice *d, double *x, double *y) {
    double a = 0, b = 0;
    KgWindow *w = d == pointer ? kg_pointer_window(&a, &b) : NULL;
    if (x)
        *x = a;
    if (y)
        *y = b;
    return w ? w->surface : NULL;
}

/* ---- Frames ---- */

GdkFrameClock *kg_clock(void) {
    if (!frame_clock)
        frame_clock = g_object_new(kg_subtype(GDK_TYPE_FRAME_CLOCK, "KgFrameClock", NULL), NULL);
    return frame_clock;
}

gint64 gdk_frame_clock_get_frame_time(GdkFrameClock *c) {
    return frame_time ? frame_time : (frame_time = kg_now());
}
gint64 gdk_frame_clock_get_frame_counter(GdkFrameClock *c) {
    return frames;
}
void gdk_frame_clock_request_phase(GdkFrameClock *c, GdkFrameClockPhase p) {
    for (GList *i = windows; i; i = i->next)
        kg_window_wants(i->data);
}
void gdk_frame_clock_begin_updating(GdkFrameClock *c) {}
void gdk_frame_clock_end_updating(GdkFrameClock *c) {}
/* The last frames, for apps that measure themselves */
struct _GdkFrameTimings {
    int refs;
    gint64 number, at, shown;
};
static GdkFrameTimings *history[128];

GdkFrameTimings *gdk_frame_timings_ref(GdkFrameTimings *t) {
    t->refs++;
    return t;
}
void gdk_frame_timings_unref(GdkFrameTimings *t) {
    if (!--t->refs)
        g_free(t);
}
static gint64 interval_now(void) {
    int rate = gdk_monitor_get_refresh_rate(gdk_display_get_monitor_at_surface(display, NULL));
    return rate > 0 ? 1000000000LL / rate : 16667;
}
static void remember_frame(void) {
    GdkFrameTimings **t = &history[frames % G_N_ELEMENTS(history)];
    if (*t)
        gdk_frame_timings_unref(*t);
    *t = g_new0(GdkFrameTimings, 1);
    **t = (GdkFrameTimings) {1, frames, frame_time, 0};
}
static void frame_shown(void) {
    GdkFrameTimings *t = history[frames % G_N_ELEMENTS(history)];
    if (t && !t->shown)
        t->shown = kg_now();
}
gint64 gdk_frame_timings_get_frame_counter(GdkFrameTimings *t) {
    return t->number;
}
gboolean gdk_frame_timings_get_complete(GdkFrameTimings *t) {
    return t->shown || t->number < frames;
}
gint64 gdk_frame_timings_get_frame_time(GdkFrameTimings *t) {
    return t->at;
}
gint64 gdk_frame_timings_get_presentation_time(GdkFrameTimings *t) {
    return t->shown;
}
gint64 gdk_frame_timings_get_predicted_presentation_time(GdkFrameTimings *t) {
    return t->shown ? t->shown : t->at + interval_now();
}
gint64 gdk_frame_timings_get_refresh_interval(GdkFrameTimings *t) {
    return interval_now();
}
gint64 gdk_frame_clock_get_history_start(GdkFrameClock *c) {
    return MAX(1, frames + 1 - (gint64) G_N_ELEMENTS(history));
}
GdkFrameTimings *gdk_frame_clock_get_timings(GdkFrameClock *c, gint64 frame) {
    if (frame < 0)
        return NULL;
    GdkFrameTimings *t = history[frame % G_N_ELEMENTS(history)];
    return t && t->number == frame ? t : NULL;
}
GdkFrameTimings *gdk_frame_clock_get_current_timings(GdkFrameClock *c) {
    return gdk_frame_clock_get_timings(c, frames);
}
double gdk_frame_clock_get_fps(GdkFrameClock *c) {
    gint64 first = MAX(gdk_frame_clock_get_history_start(c), frames - 60);
    GdkFrameTimings *from = gdk_frame_clock_get_timings(c, first), *to = gdk_frame_clock_get_current_timings(c);
    return from && to && to->at > from->at ? (to->number - from->number) * 1e6 / (to->at - from->at) : 0;
}
void gdk_frame_clock_get_refresh_info(GdkFrameClock *c, gint64 base, gint64 *interval, gint64 *next) {
    if (interval)
        *interval = interval_now();
    if (next)
        *next = base + interval_now();
}

static gboolean draw(gpointer data) {
    KgWindow *w = data;
    w->idle = 0;
    if (!w->configured || w->waiting || !w->number)
        return G_SOURCE_REMOVE;
    w->wants = FALSE;
    frame_time = kg_now();
    frames++;
    remember_frame();
    GtkWidget *widget = g_object_ref(w->widget);
    g_signal_emit_by_name(kg_clock(), "update");
    kg_run_ticks(widget);
    /* Callbacks may close it. */
    if (!g_list_find(windows, w) || !w->number) {
        g_object_unref(widget);
        return G_SOURCE_REMOVE;
    }
    /* Laying out can change styles again, but only so often. */
    for (int i = 0; i < 4; i++) {
        if (w->restyle) {
            w->restyle = FALSE;
            kg_restyle(widget);
        }
        w->layout(widget);
        if (!w->restyle)
            break;
    }
    if (g_list_find(windows, w) && w->number && w->configured) {
        kg_draw_below(widget);
        if (!kn_draw(w->number, kg_node(widget), w->width, w->height))
            w->wants = w->waiting = TRUE;
        else if (w->wants) {
            kn_want_frame(w->number);
            w->waiting = TRUE;
        }
        kg_pointer_check();
        void kg_paintables_check(KgWindow *);
        kg_paintables_check(w);
    }
    g_object_unref(widget);
    return G_SOURCE_REMOVE;
}

void kg_window_wants(KgWindow *w) {
    w->wants = TRUE;
    if (!w->idle && w->configured && !w->waiting && w->number)
        w->idle = g_idle_add_full(GDK_PRIORITY_REDRAW, draw, w, NULL);
}

/* ---- Windows ---- */

/* Interfaces such as GdkToplevel have properties, which are kept in a table. */
static GQuark values_quark(void) {
    return g_quark_from_static_string("kg-values");
}

static void free_value(gpointer v) {
    g_value_unset(v);
    g_free(v);
}

static void get_value(GObject *o, guint id, GValue *v, GParamSpec *s) {
    GHashTable *t = g_object_get_qdata(o, values_quark());
    GValue *have = t ? g_hash_table_lookup(t, s->name) : NULL;
    if (have)
        g_value_copy(have, v);
    else if (!strcmp(s->name, "parent"))
        g_value_set_object(v, GDK_SURFACE_P(o)->above);
}

static void set_value(GObject *o, guint id, const GValue *v, GParamSpec *s) {
    GHashTable *t = g_object_get_qdata(o, values_quark());
    if (!t) {
        t = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, free_value);
        g_object_set_qdata_full(o, values_quark(), t, (GDestroyNotify) g_hash_table_unref);
    }
    GValue *copy = g_new0(GValue, 1);
    g_value_init(copy, G_VALUE_TYPE(v));
    g_value_copy(v, copy);
    g_hash_table_insert(t, g_strdup(s->name), copy);
    KgWindow *w = GDK_SURFACE_P(o)->window;
    if (!strcmp(s->name, "title") && w && w->number)
        kn_set_title(w->number, g_value_get_string(v));
}

static void values_class(GObjectClass *c, GType interface) {
    c->get_property = get_value;
    c->set_property = set_value;
    guint n;
    gpointer table = g_type_default_interface_ref(interface);
    GParamSpec **list = g_object_interface_list_properties(table, &n);
    for (guint i = 0; i < n; i++)
        g_object_class_override_property(c, 100 + i, list[i]->name);
    g_free(list);
}

static void toplevel_class(gpointer c, gpointer data) {
    values_class(c, GDK_TYPE_TOPLEVEL);
}
static void popup_class(gpointer c, gpointer data) {
    values_class(c, GDK_TYPE_POPUP);
}

static GType toplevel_type(void) {
    static GType t;
    if (!t) {
        static const GInterfaceInfo none = {NULL};
        GType new = kg_subtype(GDK_TYPE_SURFACE, "KgToplevel", toplevel_class);
        g_type_add_interface_static(new, GDK_TYPE_TOPLEVEL, &none);
        t = new;
    }
    return t;
}
static GType popup_type(void) {
    static GType t;
    if (!t) {
        static const GInterfaceInfo none = {NULL};
        GType new = kg_subtype(GDK_TYPE_SURFACE, "KgPopup", popup_class);
        g_type_add_interface_static(new, GDK_TYPE_POPUP, &none);
        t = new;
    }
    return t;
}

KgWindow *kg_window_new(GtkWidget *widget, gboolean popup) {
    KgWindow *w = g_new0(KgWindow, 1);
    w->widget = widget;
    w->popup = popup;
    w->restyle = TRUE;
    windows = g_list_append(windows, w);
    return w;
}

static GdkSurface *surface_of(KgWindow *w) {
    if (!w->surface && kg_open()) {
        w->surface = g_object_new(w->popup ? popup_type() : toplevel_type(), "display", display, "frame-clock", kg_clock(),
                                  NULL);
        GdkSurfaceFields *f = GDK_SURFACE_P(w->surface);
        f->window = w;
        f->scale = f->scale_factor = 1;
    }
    return w->surface;
}

void kg_window_shown(KgWindow *w, int number) {
    w->number = number;
    w->configured = FALSE;
    w->waiting = FALSE;
    w->restyle = TRUE;
    kg_tree(w->widget);
    gdk_surface__put_mapped(surface_of(w), TRUE);
}

void kg_window_hidden(KgWindow *w) {
    if (!w->number)
        return;
    kn_close(w->number);
    w->number = 0;
    w->configured = w->waiting = FALSE;
    g_clear_handle_id(&w->idle, g_source_remove);
    if (w->surface)
        gdk_surface__put_mapped(w->surface, FALSE);
}

void kg_window_free(KgWindow *w) {
    kg_window_hidden(w);
    windows = g_list_remove(windows, w);
    if (w->surface) {
        GDK_SURFACE_P(w->surface)->window = NULL;
        GDK_SURFACE_P(w->surface)->gone = TRUE;
        g_object_unref(w->surface);
    }
    g_free(w);
}

GdkSurface *gtk_native_get_surface(GtkNative *n) {
    KgWindow *w = GTK_WIDGET_P(n)->window;
    return w ? surface_of(w) : NULL;
}
GtkNative *gtk_native_get_for_surface(GdkSurface *s) {
    return GDK_SURFACE_P(s)->window ? (GtkNative *) GDK_SURFACE_P(s)->window->widget : NULL;
}
void gtk_native_get_surface_transform(GtkNative *n, double *x, double *y) {
    *x = *y = 0;
}
GskRenderer *gtk_native_get_renderer(GtkNative *n) {
    static GskRenderer *r;
    if (!r)
        r = g_object_new(GSK_TYPE_CAIRO_RENDERER, NULL);
    return r;
}
void gtk_native_realize(GtkNative *n) {
    gtk_widget_realize(GTK_WIDGET(n));
}
void gtk_native_unrealize(GtkNative *n) {
    gtk_widget_unrealize(GTK_WIDGET(n));
}

/* ---- What apps can do with their surfaces ---- */

GdkSurface *gdk_surface_new_toplevel(GdkDisplay *d) {
    return g_object_new(toplevel_type(), "display", d, "frame-clock", kg_clock(), NULL);
}
GdkSurface *gdk_surface_new_popup(GdkSurface *parent, gboolean autohide) {
    GdkSurface *s = g_object_new(popup_type(), "display", display, "frame-clock", kg_clock(), NULL);
    GDK_SURFACE_P(s)->above = parent;
    return s;
}
void gdk_surface_destroy(GdkSurface *s) {
    GDK_SURFACE_P(s)->gone = TRUE;
}
gboolean gdk_surface_is_destroyed(GdkSurface *s) {
    return GDK_SURFACE_P(s)->gone;
}
void gdk_surface_hide(GdkSurface *s) {}
void gdk_surface_beep(GdkSurface *s) {}
void gdk_surface_queue_render(GdkSurface *s) {
    if (GDK_SURFACE_P(s)->window)
        kg_window_wants(GDK_SURFACE_P(s)->window);
}
void gdk_surface_request_layout(GdkSurface *s) {
    gdk_surface_queue_render(s);
}
void gdk_surface_set_input_region(GdkSurface *s, cairo_region_t *r) {}
void gdk_surface_set_opaque_region(GdkSurface *s, cairo_region_t *r) {}
cairo_surface_t *gdk_surface_create_similar_surface(GdkSurface *s, cairo_content_t c, int w, int h) {
    return cairo_image_surface_create(c == CAIRO_CONTENT_ALPHA ? CAIRO_FORMAT_A8 : CAIRO_FORMAT_ARGB32, w, h);
}
GdkCairoContext *gdk_surface_create_cairo_context(GdkSurface *s) {
    return g_object_new(kg_subtype(GDK_TYPE_CAIRO_CONTEXT, "KgCairoContext", NULL), NULL);
}
gboolean gdk_surface_translate_coordinates(GdkSurface *from, GdkSurface *to, double *x, double *y) {
    return from == to;
}
gboolean gdk_surface_get_device_position(GdkSurface *s, GdkDevice *d, double *x, double *y, GdkModifierType *mask) {
    double a = 0, b = 0;
    KgWindow *w = kg_pointer_window(&a, &b);
    if (x)
        *x = a;
    if (y)
        *y = b;
    if (mask)
        *mask = gdk_device_get_modifier_state(d);
    return w && w->surface == s;
}
void gdk_surface_set_device_cursor(GdkSurface *s, GdkDevice *d, GdkCursor *c) {
    kn_set_cursor(c && gdk_cursor_get_name(c) ? gdk_cursor_get_name(c) : "default");
}

static KgWindow *shown_window(gpointer toplevel) {
    KgWindow *w = GDK_SURFACE_P(toplevel)->window;
    return w && w->number ? w : NULL;
}
gboolean gdk_toplevel_minimize(GdkToplevel *t) {
    KgWindow *w = shown_window(t);
    if (w)
        kn_minimize(w->number);
    return w != NULL;
}
gboolean gdk_toplevel_lower(GdkToplevel *t) {
    return FALSE;
}
void gdk_toplevel_focus(GdkToplevel *t, guint32 time) {}
gboolean gdk_toplevel_show_window_menu(GdkToplevel *t, GdkEvent *e) {
    return FALSE;
}
gboolean gdk_toplevel_supports_edge_constraints(GdkToplevel *t) {
    return FALSE;
}
void gdk_toplevel_inhibit_system_shortcuts(GdkToplevel *t, GdkEvent *e) {}
void gdk_toplevel_restore_system_shortcuts(GdkToplevel *t) {}
void gdk_toplevel_begin_move(GdkToplevel *t, GdkDevice *d, int button, double x, double y, guint32 time) {
    KgWindow *w = shown_window(t);
    if (w)
        kn_start_move(w->number);
}
void gdk_toplevel_begin_resize(GdkToplevel *t, GdkSurfaceEdge e, GdkDevice *d, int button, double x, double y,
                               guint32 time) {
    static const int sides[] = {KN_TOP | KN_LEFT, KN_TOP, KN_TOP | KN_RIGHT, KN_LEFT, KN_RIGHT, KN_BOTTOM | KN_LEFT,
                                KN_BOTTOM, KN_BOTTOM | KN_RIGHT};
    KgWindow *w = shown_window(t);
    if (w && e < G_N_ELEMENTS(sides))
        kn_start_resize(w->number, sides[e]);
}
gboolean gdk_toplevel_titlebar_gesture(GdkToplevel *t, GdkTitlebarGesture g) {
    return FALSE;
}

GList *kg_windows(void) {
    return windows;
}
