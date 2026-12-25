/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Widgets that need nothing special, and calls that have little to do here. */
#include <langinfo.h>
#include "internal.h"
#include <gdk/gdkkeysyms.h>
#include <math.h>
#include <string.h>

G_GNUC_BEGIN_IGNORE_DEPRECATIONS

#define ACROSS GTK_ORIENTATION_HORIZONTAL
#define DOWN GTK_ORIENTATION_VERTICAL

/* ---- GtkDrawingArea ---- */

#define DA(a) GTK_DRAWING_AREA_P(a)
void gtk_drawing_area_set_draw_func(GtkDrawingArea *a, GtkDrawingAreaDrawFunc f, gpointer data, GDestroyNotify free) {
    if (DA(a)->free)
        DA(a)->free(DA(a)->data);
    DA(a)->draw = f;
    DA(a)->data = data;
    DA(a)->free = free;
    gtk_widget_queue_draw(GTK_WIDGET(a));
}
static void area_measure(GtkWidget *w, GtkOrientation o, int size, int *min, int *nat, int *mb, int *nb) {
    *min = *nat = o == ACROSS ? DA(w)->content_width : DA(w)->content_height;
}
static void area_allocate(GtkWidget *w, int width, int height, int baseline) {
    g_signal_emit_by_name(w, "resize", width, height);
}
static void area_snapshot(GtkWidget *w, GtkSnapshot *s) {
    int width = gtk_widget_get_width(w), height = gtk_widget_get_height(w);
    if (!DA(w)->draw || !width || !height)
        return;
    cairo_t *c = gtk_snapshot_append_cairo(s, &GRAPHENE_RECT_INIT(0, 0, width, height));
    DA(w)->draw(GTK_DRAWING_AREA(w), c, width, height, DA(w)->data);
    cairo_destroy(c);
}
void gtk_drawing_area__class_init(GtkDrawingAreaClass *c) {
    GtkWidgetClass *w = GTK_WIDGET_CLASS(c);
    w->measure = area_measure;
    w->size_allocate = area_allocate;
    w->snapshot = area_snapshot;
}
void gtk_drawing_area__finalize(GtkDrawingArea *a) {
    if (DA(a)->free)
        DA(a)->free(DA(a)->data);
}
void gtk_drawing_area__changed(GtkDrawingArea *a, int prop) {
    gtk_widget_queue_resize(GTK_WIDGET(a));
}

/* ---- GtkCalendar ---- */

#define CA(c) GTK_CALENDAR_P(c)
static void calendar_show(GtkCalendar *c) {
    GtkCalendarFields *f = CA(c);
    GDateTime *first = g_date_time_new_local(f->year, f->month + 1, 1, 0, 0, 0), *now = g_date_time_new_now_local();
    if (!first || !now)
        return;
    int week_start = 1, y, m, d;
    /* What day weeks start with, according to the language: counted from a day that is a Sunday or a Monday */
    union { char *text; guint number; } day = {.text = nl_langinfo(_NL_TIME_WEEK_1STDAY)};
    int first_day = nl_langinfo(_NL_TIME_FIRST_WEEKDAY)[0];
    week_start = ((day.number == 19971201 ? 1 : 0) + first_day - 1) % 7;
    g_date_time_get_ymd(now, &y, &m, &d);
    char *title = g_strdup_printf("%d", f->year);
    char month[8];
    g_snprintf(month, sizeof month, "%d", f->month);
    gtk_stack_set_visible_child_name(GTK_STACK(f->months), month);
    gtk_label_set_label(GTK_LABEL(f->title), title);
    g_free(title);
    int before = (g_date_time_get_day_of_week(first) - week_start + 7) % 7;
    for (int i = 0; i < 42; i++) {
        GDateTime *at = g_date_time_add_days(first, i - before);
        int cy, cm, cd;
        g_date_time_get_ymd(at, &cy, &cm, &cd);
        GtkWidget *l = f->cells[i];
        char *s = g_strdup_printf("%d", cd);
        gboolean ours = cm == f->month + 1;
        gtk_label_set_label(GTK_LABEL(l), s);
        g_free(s);
        kg_class_if(l, "other-month", !ours);
        kg_class_if(l, "today", cy == y && cm == m && cd == d);
        kg_class_if(l, "marked", ours && f->marks & (1u << cd));
        kg_state(l, GTK_STATE_FLAG_SELECTED, ours && cd == f->day);
        g_object_set_data(G_OBJECT(l), "kg-day", GINT_TO_POINTER(cy * 10000 + cm * 100 + cd));
        if (i % 7 == 0) {
            s = g_strdup_printf("%d", g_date_time_get_week_of_year(at));
            gtk_label_set_label(GTK_LABEL(f->weeks[i / 7]), s);
            gtk_widget_set_visible(f->weeks[i / 7], f->show_week_numbers);
            g_free(s);
        }
        if (i < 7) {
            s = g_date_time_format(at, "%a");
            gtk_label_set_label(GTK_LABEL(f->names[i]), s);
            gtk_widget_set_visible(f->names[i], f->show_day_names);
            g_free(s);
        }
        g_date_time_unref(at);
    }
    g_date_time_unref(first);
    g_date_time_unref(now);
}
static void calendar_put(GtkCalendar *c, GDateTime *to) {
    int y, m, d, oy = CA(c)->year, om = CA(c)->month, od = CA(c)->day;
    g_date_time_get_ymd(to, &y, &m, &d);
    CA(c)->year = y;
    CA(c)->month = m - 1;
    CA(c)->day = d;
    calendar_show(c);
    if (y != oy)
        g_object_notify(G_OBJECT(c), "year");
    if (m - 1 != om)
        g_object_notify(G_OBJECT(c), "month");
    if (d != od)
        g_object_notify(G_OBJECT(c), "day");
    if (y != oy || m - 1 != om || d != od)
        g_signal_emit_by_name(c, "day-selected");
}
GDateTime *gtk_calendar_get_date(GtkCalendar *c) {
    return g_date_time_new_local(CA(c)->year, CA(c)->month + 1, CA(c)->day, 0, 0, 0);
}
void gtk_calendar_select_day(GtkCalendar *c, GDateTime *d) {
    calendar_put(c, d);
}
void gtk_calendar_mark_day(GtkCalendar *c, guint d) {
    if (d && d < 32)
        CA(c)->marks |= 1u << d;
    calendar_show(c);
}
void gtk_calendar_unmark_day(GtkCalendar *c, guint d) {
    if (d && d < 32)
        CA(c)->marks &= ~(1u << d);
    calendar_show(c);
}
gboolean gtk_calendar_get_day_is_marked(GtkCalendar *c, guint d) {
    return d && d < 32 && CA(c)->marks & (1u << d);
}
void gtk_calendar_clear_marks(GtkCalendar *c) {
    CA(c)->marks = 0;
    calendar_show(c);
}
static void calendar_go(GtkCalendar *c, int months, int days) {
    GDateTime *now = gtk_calendar_get_date(c), *m = g_date_time_add_months(now, months), *d = g_date_time_add_days(m, days);
    calendar_put(c, d);
    g_date_time_unref(now);
    g_date_time_unref(m);
    g_date_time_unref(d);
}
#define STEP(name, months, signal) \
    static void name(GtkWidget *b, GtkCalendar *c) { \
        calendar_go(c, months, 0); \
        g_signal_emit_by_name(c, signal); \
    }
STEP(year_back, -12, "prev-year")
STEP(month_back, -1, "prev-month")
STEP(month_on, 1, "next-month")
STEP(year_on, 12, "next-year")
static void day_pressed(GtkGestureClick *g, int n, double x, double y, GtkCalendar *c) {
    int d = GPOINTER_TO_INT(
        g_object_get_data(G_OBJECT(gtk_event_controller_get_widget(GTK_EVENT_CONTROLLER(g))), "kg-day"));
    GDateTime *t = g_date_time_new_local(d / 10000, d / 100 % 100, d % 100, 0, 0, 0);
    gtk_widget_grab_focus(GTK_WIDGET(c));
    calendar_put(c, t);
    g_date_time_unref(t);
}
static gboolean calendar_key(GtkWidget *w, GVariant *args, gpointer data) {
    int days;
    g_variant_get(args, "i", &days);
    calendar_go(GTK_CALENDAR(w), 0, days);
    return TRUE;
}
static void no_expand(GtkWidget *w, gboolean *across, gboolean *down) {}
void gtk_calendar__class_init(GtkWidgetClass *o) {
    GtkWidgetClass *c = GTK_WIDGET_CLASS(o);
    gtk_widget_class_set_layout_manager_type(c, GTK_TYPE_BOX_LAYOUT);
    c->compute_expand = no_expand;
    gtk_widget_class_set_css_name(c, "calendar");
    gtk_widget_class_add_binding(c, GDK_KEY_Left, 0, calendar_key, "i", -1);
    gtk_widget_class_add_binding(c, GDK_KEY_Right, 0, calendar_key, "i", 1);
    gtk_widget_class_add_binding(c, GDK_KEY_Up, 0, calendar_key, "i", -7);
    gtk_widget_class_add_binding(c, GDK_KEY_Down, 0, calendar_key, "i", 7);
}
void gtk_calendar__init(GtkCalendar *c) {
    GtkCalendarFields *f = CA(c);
    GtkWidget *me = GTK_WIDGET(c), *head = g_object_new(GTK_TYPE_BOX, "css-name", "header", NULL);
    g_object_set(kg_layout_manager(me), "orientation", DOWN, NULL);
    f->show_heading = f->show_day_names = TRUE;
    gtk_widget_add_css_class(me, "view");
    GCallback go[] = {G_CALLBACK(month_back), G_CALLBACK(month_on), G_CALLBACK(year_back), G_CALLBACK(year_on)};
    f->head = head;
    f->title = gtk_label_new("");
    /* The same room for every year */
    int wide = 0;
    for (char d = '0'; d <= '9'; d++) {
        char year[] = {d, d, d, d, 0};
        GtkWidget *l = g_object_ref_sink(gtk_label_new(year));
        wide = MAX(wide, kg_measure(l, ACROSS, -1, TRUE));
        g_object_unref(l);
    }
    gtk_widget_set_size_request(f->title, wide + 8, -1);
    gtk_widget_add_css_class(f->title, "year");
    f->months = gtk_stack_new();
    gtk_widget_add_css_class(f->months, "month");
    for (int i = 0; i < 12; i++) {
        GDateTime *t = g_date_time_new_utc(2000, i + 1, 1, 0, 0, 0);
        char *name = g_date_time_format(t, "%OB"), number[8];
        g_snprintf(number, sizeof number, "%d", i);
        gtk_stack_add_named(GTK_STACK(f->months), gtk_label_new(name), number);
        g_free(name);
        g_date_time_unref(t);
    }
    for (int i = 0; i < 4; i++) {
        GtkWidget *b = gtk_button_new_from_icon_name(i % 2 ? "pan-end-symbolic" : "pan-start-symbolic");
        g_signal_connect(b, "clicked", go[i], c);
        gtk_box_append(GTK_BOX(head), b);
        if (i % 2 == 0)
            gtk_box_append(GTK_BOX(head), i ? f->title : f->months);
        if (i == 1) {
            gtk_widget_set_hexpand(b, TRUE);
            gtk_widget_set_halign(b, GTK_ALIGN_START);
        }
    }
    gtk_widget_set_parent(head, me);
    f->grid = gtk_grid_new();
    gtk_grid_set_column_homogeneous(GTK_GRID(f->grid), TRUE);
    gtk_widget_set_vexpand(f->grid, TRUE);
    gtk_widget_set_parent(f->grid, me);
    for (int i = 0; i < 7; i++) {
        f->names[i] = gtk_label_new("");
        gtk_widget_add_css_class(f->names[i], "day-name");
        gtk_widget_set_hexpand(f->names[i], TRUE);
        gtk_widget_set_vexpand(f->names[i], TRUE);
        gtk_grid_attach(GTK_GRID(f->grid), f->names[i], i + 1, 0, 1, 1);
    }
    for (int i = 0; i < 6; i++) {
        f->weeks[i] = gtk_label_new("");
        gtk_widget_add_css_class(f->weeks[i], "week-number");
        gtk_grid_attach(GTK_GRID(f->grid), f->weeks[i], 0, i + 1, 1, 1);
    }
    for (int i = 0; i < 42; i++) {
        f->cells[i] = gtk_label_new("");
        gtk_widget_add_css_class(f->cells[i], "day-number");
        gtk_widget_set_hexpand(f->cells[i], TRUE);
        gtk_widget_set_vexpand(f->cells[i], TRUE);
        GtkGesture *g = gtk_gesture_click_new();
        g_signal_connect(g, "pressed", G_CALLBACK(day_pressed), c);
        gtk_widget_add_controller(f->cells[i], GTK_EVENT_CONTROLLER(g));
        gtk_grid_attach(GTK_GRID(f->grid), f->cells[i], i % 7 + 1, i / 7 + 1, 1, 1);
    }
    gtk_widget_set_focusable(me, TRUE);
    GDateTime *now = g_date_time_new_now_local();
    g_date_time_get_ymd(now, &f->year, &f->month, &f->day);
    f->month--;
    g_date_time_unref(now);
    calendar_show(c);
}
void gtk_calendar__changed(GtkCalendar *c, int prop) {
    int most = g_date_get_days_in_month(CA(c)->month + 1, MAX(CA(c)->year, 1));
    CA(c)->day = CLAMP(CA(c)->day, 1, most);
    gtk_widget_set_visible(CA(c)->head, CA(c)->show_heading);
    calendar_show(c);
}

/* ---- GtkStatusbar ---- */

#define SB(s) GTK_STATUSBAR_P(s)
typedef struct {
    guint context, id;
    char *text;
} Status;
static void status_show(GtkStatusbar *s) {
    GArray *a = SB(s)->stack;
    Status *top = a->len ? &g_array_index(a, Status, a->len - 1) : NULL;
    gtk_label_set_label(GTK_LABEL(SB(s)->label), top ? top->text : "");
}
guint gtk_statusbar_get_context_id(GtkStatusbar *s, const char *name) {
    for (guint i = 0; i < SB(s)->names->len; i++)
        if (!strcmp(SB(s)->names->pdata[i], name))
            return i + 1;
    g_ptr_array_add(SB(s)->names, g_strdup(name));
    return SB(s)->names->len;
}
guint gtk_statusbar_push(GtkStatusbar *s, guint context, const char *text) {
    Status one = {context, ++SB(s)->last, g_strdup(text)};
    g_array_append_val(SB(s)->stack, one);
    status_show(s);
    g_signal_emit_by_name(s, "text-pushed", context, text);
    return one.id;
}
static void status_remove(GtkStatusbar *s, guint context, guint id, gboolean all) {
    GArray *a = SB(s)->stack;
    for (guint i = a->len; i--;) {
        Status *one = &g_array_index(a, Status, i);
        if (one->context != context || (id && one->id != id))
            continue;
        g_free(one->text);
        g_array_remove_index(a, i);
        if (!all)
            break;
    }
    status_show(s);
}
void gtk_statusbar_pop(GtkStatusbar *s, guint context) {
    status_remove(s, context, 0, FALSE);
    g_signal_emit_by_name(s, "text-popped", context, gtk_label_get_label(GTK_LABEL(SB(s)->label)));
}
void gtk_statusbar_remove(GtkStatusbar *s, guint context, guint id) {
    status_remove(s, context, id, FALSE);
}
void gtk_statusbar_remove_all(GtkStatusbar *s, guint context) {
    status_remove(s, context, 0, TRUE);
}
void gtk_statusbar__class_init(GtkWidgetClass *c) {
    gtk_widget_class_set_layout_manager_type(GTK_WIDGET_CLASS(c), GTK_TYPE_BIN_LAYOUT);
    GTK_WIDGET_CLASS(c)->compute_expand = no_expand;
    gtk_widget_class_set_css_name(GTK_WIDGET_CLASS(c), "statusbar");
}
void gtk_statusbar__init(GtkStatusbar *s) {
    SB(s)->names = g_ptr_array_new_with_free_func(g_free);
    SB(s)->stack = g_array_new(FALSE, FALSE, sizeof(Status));
    SB(s)->label = gtk_label_new("");
    gtk_label_set_xalign(GTK_LABEL(SB(s)->label), 0);
    gtk_label_set_ellipsize(GTK_LABEL(SB(s)->label), PANGO_ELLIPSIZE_END);
    gtk_widget_set_hexpand(SB(s)->label, TRUE);
    GtkWidget *box = gtk_box_new(ACROSS, 0);
    gtk_box_append(GTK_BOX(box), SB(s)->label);
    gtk_widget_set_parent(box, GTK_WIDGET(s));
}
void gtk_statusbar__finalize(GtkStatusbar *s) {
    for (guint i = 0; i < SB(s)->stack->len; i++)
        g_free(g_array_index(SB(s)->stack, Status, i).text);
    g_array_unref(SB(s)->stack);
    g_ptr_array_unref(SB(s)->names);
}

/* ---- GtkMediaStream: apps can have their own. Files don't play here. ---- */

#define M(m) GTK_MEDIA_STREAM_P(m)
#define SAY(m, name) g_object_notify(G_OBJECT(m), name)
static gboolean no_play(GtkMediaStream *m) {
    return FALSE;
}
static void no_pause(GtkMediaStream *m) {}
static void no_seek(GtkMediaStream *m, gint64 to) {
    gtk_media_stream_seek_failed(m);
}
static void no_audio(GtkMediaStream *m, gboolean muted, double volume) {}
static void no_surface(GtkMediaStream *m, GdkSurface *s) {}
void gtk_media_stream__class_init(GtkMediaStreamClass *c) {
    c->play = no_play;
    c->pause = no_pause;
    c->seek = no_seek;
    c->update_audio = no_audio;
    c->realize = c->unrealize = no_surface;
}
void gtk_media_stream__init(GtkMediaStream *m) {
    M(m)->volume = 1;
}
gboolean gtk_media_stream_is_prepared(GtkMediaStream *m) {
    return M(m)->prepared;
}
gboolean gtk_media_stream_is_seekable(GtkMediaStream *m) {
    return M(m)->seekable;
}
gboolean gtk_media_stream_is_seeking(GtkMediaStream *m) {
    return M(m)->seeking;
}
gboolean gtk_media_stream_get_ended(GtkMediaStream *m) {
    return M(m)->ended;
}
void gtk_media_stream_play(GtkMediaStream *m) {
    if (M(m)->error || M(m)->playing)
        return;
    if (GTK_MEDIA_STREAM_GET_CLASS(m)->play(m)) {
        M(m)->playing = TRUE;
        SAY(m, "playing");
        if (M(m)->ended) {
            M(m)->ended = FALSE;
            SAY(m, "ended");
        }
    }
}
void gtk_media_stream_pause(GtkMediaStream *m) {
    if (!M(m)->playing)
        return;
    GTK_MEDIA_STREAM_GET_CLASS(m)->pause(m);
    M(m)->playing = FALSE;
    SAY(m, "playing");
}
void gtk_media_stream_set_playing(GtkMediaStream *m, gboolean on) {
    (on ? gtk_media_stream_play : gtk_media_stream_pause)(m);
}
void gtk_media_stream_seek(GtkMediaStream *m, gint64 to) {
    if (!M(m)->seekable || M(m)->error)
        return;
    M(m)->seeking = TRUE;
    SAY(m, "seeking");
    GTK_MEDIA_STREAM_GET_CLASS(m)->seek(m, to);
}
void gtk_media_stream__changed(GtkMediaStream *m, int prop) {
    if (prop == P_GTK_MEDIA_STREAM_MUTED || prop == P_GTK_MEDIA_STREAM_VOLUME)
        GTK_MEDIA_STREAM_GET_CLASS(m)->update_audio(m, M(m)->muted, M(m)->volume);
}
void gtk_media_stream_stream_prepared(GtkMediaStream *m, gboolean audio, gboolean video, gboolean seekable, gint64 length) {
    M(m)->has_audio = audio;
    M(m)->has_video = video;
    M(m)->seekable = seekable;
    M(m)->duration = length;
    M(m)->prepared = TRUE;
    const char *names[] = {"has-audio", "has-video", "seekable", "duration", "prepared"};
    for (int i = 0; i < 5; i++)
        SAY(m, names[i]);
}
void gtk_media_stream_stream_unprepared(GtkMediaStream *m) {
    M(m)->prepared = FALSE;
    SAY(m, "prepared");
}
void gtk_media_stream_stream_ended(GtkMediaStream *m) {
    M(m)->ended = TRUE;
    M(m)->playing = FALSE;
    SAY(m, "ended");
    SAY(m, "playing");
}
void gtk_media_stream_prepared(GtkMediaStream *m, gboolean a, gboolean v, gboolean s, gint64 length) {
    gtk_media_stream_stream_prepared(m, a, v, s, length);
}
void gtk_media_stream_unprepared(GtkMediaStream *m) {
    gtk_media_stream_stream_unprepared(m);
}
void gtk_media_stream_ended(GtkMediaStream *m) {
    gtk_media_stream_stream_ended(m);
}
void gtk_media_stream_update(GtkMediaStream *m, gint64 at) {
    M(m)->timestamp = at;
    SAY(m, "timestamp");
}
void gtk_media_stream_seek_success(GtkMediaStream *m) {
    M(m)->seeking = FALSE;
    SAY(m, "seeking");
}
void gtk_media_stream_seek_failed(GtkMediaStream *m) {
    gtk_media_stream_seek_success(m);
}
void gtk_media_stream_gerror(GtkMediaStream *m, GError *e) {
    g_clear_error(&M(m)->error);
    M(m)->error = e;
    M(m)->playing = FALSE;
    SAY(m, "error");
}
void gtk_media_stream_error_valist(GtkMediaStream *m, GQuark domain, int code, const char *format, va_list args) {
    gtk_media_stream_gerror(m, g_error_new_valist(domain, code, format, args));
}
void gtk_media_stream_error(GtkMediaStream *m, GQuark domain, int code, const char *format, ...) {
    va_list args;
    va_start(args, format);
    gtk_media_stream_error_valist(m, domain, code, format, args);
    va_end(args);
}

static void no_player(GtkMediaFile *f) {
    if (!GTK_MEDIA_FILE_P(f)->file && !GTK_MEDIA_FILE_P(f)->input_stream)
        return;
    gtk_media_stream_error(GTK_MEDIA_STREAM(f), G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED, "Sounds and videos can't be played yet");
}
void gtk_media_file__changed(GtkMediaFile *f, int prop) {
    if (GTK_IS_MEDIA_FILE(f) && GTK_MEDIA_FILE_GET_CLASS(f)->open)
        GTK_MEDIA_FILE_GET_CLASS(f)->open(f);
}
void gtk_media_file__class_init(GtkMediaFileClass *c) {
    c->open = no_player;
}
GType kg_media_file_type(void) {
    return kg_subtype(GTK_TYPE_MEDIA_FILE, "KgMediaFile", NULL);
}
GtkMediaStream *gtk_media_file_new_for_file(GFile *f) {
    return g_object_new(kg_media_file_type(), "file", f, NULL);
}
GtkMediaStream *gtk_media_file_new_for_input_stream(GInputStream *s) {
    return g_object_new(kg_media_file_type(), "input-stream", s, NULL);
}
static GFile *resource_file(const char *path) {
    char *uri = path ? g_strconcat("resource://", path, NULL) : NULL;
    GFile *f = uri ? g_file_new_for_uri(uri) : NULL;
    g_free(uri);
    return f;
}
GtkMediaStream *gtk_media_file_new_for_filename(const char *name) {
    GtkMediaStream *m = g_object_new(kg_media_file_type(), NULL);
    gtk_media_file_set_filename(GTK_MEDIA_FILE(m), name);
    return m;
}
GtkMediaStream *gtk_media_file_new_for_resource(const char *path) {
    GtkMediaStream *m = g_object_new(kg_media_file_type(), NULL);
    gtk_media_file_set_resource(GTK_MEDIA_FILE(m), path);
    return m;
}
void gtk_media_file_set_filename(GtkMediaFile *f, const char *name) {
    GFile *file = name ? g_file_new_for_path(name) : NULL;
    gtk_media_file_set_file(f, file);
    g_clear_object(&file);
}
void gtk_media_file_set_resource(GtkMediaFile *f, const char *path) {
    GFile *file = resource_file(path);
    gtk_media_file_set_file(f, file);
    g_clear_object(&file);
}
void gtk_media_file_clear(GtkMediaFile *f) {
    gtk_media_file_set_file(f, NULL);
}

/* ---- GtkMediaControls and GtkVideo ---- */

#define MC(c) GTK_MEDIA_CONTROLS_P(c)
static char *time_text(gint64 t) {
    t /= G_USEC_PER_SEC;
    return t >= 3600 ? g_strdup_printf("%d:%02d:%02d", (int) (t / 3600), (int) (t / 60 % 60), (int) (t % 60))
                     : g_strdup_printf("%d:%02d", (int) (t / 60), (int) (t % 60));
}
static void controls_show(GtkMediaControls *c) {
    GtkMediaControlsFields *f = MC(c);
    GtkMediaStream *m = f->media_stream;
    f->busy = TRUE;
    gint64 at = m ? M(m)->timestamp : 0, all = m ? M(m)->duration : 0;
    char *a = time_text(at), *b = time_text(all - at), *left = g_strdup_printf("-%s", b);
    gtk_label_set_label(GTK_LABEL(f->time), m ? a : "");
    gtk_label_set_label(GTK_LABEL(f->left), m && all ? left : "");
    g_free(a), g_free(b), g_free(left);
    gtk_button_set_icon_name(GTK_BUTTON(f->play),
                             m && M(m)->playing ? "media-playback-pause-symbolic" : "media-playback-start-symbolic");
    gtk_range_set_range(GTK_RANGE(f->bar), 0, MAX(all, 1) / 1e6);
    gtk_range_set_value(GTK_RANGE(f->bar), at / 1e6);
    gtk_widget_set_sensitive(f->bar, m && M(m)->seekable);
    gtk_widget_set_sensitive(f->play, m && !M(m)->error);
    gtk_scale_button_set_value(GTK_SCALE_BUTTON(f->volume), !m ? 1 : M(m)->muted ? 0 : M(m)->volume);
    gtk_widget_set_sensitive(f->volume, m && (!M(m)->prepared || M(m)->has_audio));
    f->busy = FALSE;
}
static void controls_play(GtkWidget *b, GtkMediaControls *c) {
    GtkMediaStream *m = MC(c)->media_stream;
    if (m)
        gtk_media_stream_set_playing(m, !M(m)->playing);
}
static void controls_seek(GtkRange *r, GtkMediaControls *c) {
    if (!MC(c)->busy && MC(c)->media_stream)
        gtk_media_stream_seek(MC(c)->media_stream, gtk_range_get_value(r) * 1e6);
}
static void controls_volume(GtkScaleButton *b, double value, GtkMediaControls *c) {
    GtkMediaStream *m = MC(c)->media_stream;
    if (MC(c)->busy || !m)
        return;
    gtk_media_stream_set_muted(m, value == 0);
    gtk_media_stream_set_volume(m, value);
}
static void media_notify(GtkMediaStream *m, GParamSpec *p, GtkMediaControls *c) {
    controls_show(c);
}
void gtk_media_controls_set_media_stream(GtkMediaControls *c, GtkMediaStream *m) {
    if (MC(c)->media_stream)
        g_signal_handlers_disconnect_by_func(MC(c)->media_stream, media_notify, c);
    if (m)
        g_signal_connect_object(m, "notify", G_CALLBACK(media_notify), c, 0);
    gtk_media_controls__put_media_stream(c, m);
    controls_show(c);
}
void gtk_media_controls__class_init(GtkMediaControlsClass *c) {
    gtk_widget_class_set_layout_manager_type(GTK_WIDGET_CLASS(c), GTK_TYPE_BIN_LAYOUT);
    gtk_widget_class_set_css_name(GTK_WIDGET_CLASS(c), "controls");
}
void gtk_media_controls__init(GtkMediaControls *c) {
    GtkWidget *box = gtk_box_new(ACROSS, 6);
    MC(c)->play = gtk_button_new();
    gtk_widget_add_css_class(MC(c)->play, "flat");
    MC(c)->time = gtk_label_new("");
    MC(c)->left = gtk_label_new("");
    MC(c)->bar = gtk_scale_new(ACROSS, NULL);
    MC(c)->volume = gtk_volume_button_new();
    gtk_widget_set_hexpand(MC(c)->bar, TRUE);
    GtkWidget *times = gtk_box_new(ACROSS, 0);
    gtk_box_append(GTK_BOX(times), MC(c)->time);
    gtk_box_append(GTK_BOX(times), MC(c)->bar);
    gtk_box_append(GTK_BOX(times), MC(c)->left);
    gtk_box_append(GTK_BOX(box), MC(c)->play);
    gtk_box_append(GTK_BOX(box), times);
    gtk_box_append(GTK_BOX(box), MC(c)->volume);
    gtk_widget_set_hexpand(GTK_WIDGET(c), FALSE);
    g_signal_connect(MC(c)->volume, "value-changed", G_CALLBACK(controls_volume), c);
    gtk_widget_set_parent(box, GTK_WIDGET(c));
    g_signal_connect(MC(c)->play, "clicked", G_CALLBACK(controls_play), c);
    g_signal_connect(MC(c)->bar, "value-changed", G_CALLBACK(controls_seek), c);
    controls_show(c);
}
GtkWidget *gtk_media_controls_new(GtkMediaStream *m) {
    return g_object_new(GTK_TYPE_MEDIA_CONTROLS, "media-stream", m, NULL);
}

#define VI(v) GTK_VIDEO_P(v)
static void video_plays(GtkMediaStream *m, GParamSpec *p, GtkVideo *v) {
    if (m == VI(v)->media_stream)
        gtk_widget_set_visible(VI(v)->start, !gtk_media_stream_get_playing(m));
}
static void video_pressed(GtkGesture *g, int n, double x, double y, GtkVideo *v) {
    if (VI(v)->media_stream)
        gtk_media_stream_set_playing(VI(v)->media_stream, !gtk_media_stream_get_playing(VI(v)->media_stream));
}
/* The controls are there while the pointer is. */
static void video_entered(GtkEventController *c, GParamSpec *p, GtkVideo *v) {
    gtk_revealer_set_reveal_child(GTK_REVEALER(VI(v)->revealer),
                                  gtk_event_controller_motion_contains_pointer(GTK_EVENT_CONTROLLER_MOTION(c)));
}
void gtk_video_set_media_stream(GtkVideo *v, GtkMediaStream *m) {
    if (m == VI(v)->media_stream)
        return;
    gtk_video__put_media_stream(v, m);
    gtk_picture_set_paintable(GTK_PICTURE(VI(v)->picture), m ? GDK_PAINTABLE(m) : NULL);
    gtk_media_controls_set_media_stream(GTK_MEDIA_CONTROLS(VI(v)->controls), m);
    gtk_widget_set_visible(VI(v)->start, !m || !gtk_media_stream_get_playing(m));
    if (m) {
        g_signal_connect_object(m, "notify::playing", G_CALLBACK(video_plays), v, 0);
        gtk_media_stream_set_loop(m, VI(v)->loop);
        if (VI(v)->autoplay)
            gtk_media_stream_play(m);
    }
}
void gtk_video__changed(GtkVideo *v, int prop) {
    if (prop == P_GTK_VIDEO_FILE) {
        GtkMediaStream *m = VI(v)->file ? gtk_media_file_new_for_file(VI(v)->file) : NULL;
        gtk_video_set_media_stream(v, m);
        g_clear_object(&m);
    } else if (prop == P_GTK_VIDEO_LOOP && VI(v)->media_stream) {
        gtk_media_stream_set_loop(VI(v)->media_stream, VI(v)->loop);
    }
}
void gtk_video__class_init(GtkVideoClass *c) {
    gtk_widget_class_set_layout_manager_type(GTK_WIDGET_CLASS(c), GTK_TYPE_BIN_LAYOUT);
    gtk_widget_class_set_css_name(GTK_WIDGET_CLASS(c), "video");
}
void gtk_video__init(GtkVideo *v) {
    GtkWidget *o = gtk_overlay_new();
    VI(v)->picture = gtk_picture_new();
    VI(v)->controls = gtk_media_controls_new(NULL);
    gtk_widget_add_css_class(VI(v)->controls, "osd");
    gtk_overlay_set_child(GTK_OVERLAY(o), VI(v)->picture);
    VI(v)->start = gtk_image_new_from_icon_name("media-playback-start-symbolic");
    const char *classes[] = {"circular", "large-icons", "osd", NULL};
    gtk_widget_set_css_classes(VI(v)->start, classes);
    gtk_widget_set_halign(VI(v)->start, GTK_ALIGN_CENTER);
    gtk_widget_set_valign(VI(v)->start, GTK_ALIGN_CENTER);
    gtk_overlay_add_overlay(GTK_OVERLAY(o), VI(v)->start);
    VI(v)->revealer = gtk_revealer_new();
    gtk_revealer_set_transition_type(GTK_REVEALER(VI(v)->revealer), GTK_REVEALER_TRANSITION_TYPE_CROSSFADE);
    gtk_widget_set_valign(VI(v)->revealer, GTK_ALIGN_END);
    gtk_widget_add_css_class(VI(v)->revealer, "bottom");
    gtk_revealer_set_child(GTK_REVEALER(VI(v)->revealer), VI(v)->controls);
    gtk_overlay_add_overlay(GTK_OVERLAY(o), VI(v)->revealer);
    gtk_overlay_set_measure_overlay(GTK_OVERLAY(o), VI(v)->revealer, TRUE);
    gtk_widget_set_parent(o, GTK_WIDGET(v));
    GtkGesture *g = gtk_gesture_click_new();
    g_signal_connect(g, "pressed", G_CALLBACK(video_pressed), v);
    gtk_widget_add_controller(o, GTK_EVENT_CONTROLLER(g));
    GtkEventController *c = gtk_event_controller_motion_new();
    g_signal_connect(c, "notify::contains-pointer", G_CALLBACK(video_entered), v);
    gtk_widget_add_controller(GTK_WIDGET(v), c);
}
GtkWidget *gtk_video_new_for_media_stream(GtkMediaStream *m) {
    return g_object_new(GTK_TYPE_VIDEO, "media-stream", m, NULL);
}
GtkWidget *gtk_video_new_for_file(GFile *f) {
    return g_object_new(GTK_TYPE_VIDEO, "file", f, NULL);
}
void gtk_video_set_filename(GtkVideo *v, const char *name) {
    GFile *f = name ? g_file_new_for_path(name) : NULL;
    gtk_video_set_file(v, f);
    g_clear_object(&f);
}
void gtk_video_set_resource(GtkVideo *v, const char *path) {
    GFile *f = resource_file(path);
    gtk_video_set_file(v, f);
    g_clear_object(&f);
}
GtkWidget *gtk_video_new_for_filename(const char *name) {
    GtkWidget *w = gtk_video_new();
    gtk_video_set_filename(GTK_VIDEO(w), name);
    return w;
}
GtkWidget *gtk_video_new_for_resource(const char *path) {
    GtkWidget *w = gtk_video_new();
    gtk_video_set_resource(GTK_VIDEO(w), path);
    return w;
}

/* ---- GtkScaleButton and GtkVolumeButton ---- */

#undef SB
#define SB(b) GTK_SCALE_BUTTON_P(b)
#define ADJ(a) GTK_ADJUSTMENT_P(a)

/* The first icon is for nothing, the second for all, the others are for what is between. */
static void scale_icon(GtkScaleButton *b) {
    char **icons = SB(b)->icons;
    int n = icons ? g_strv_length(icons) : 0;
    GtkAdjustmentFields *a = ADJ(SB(b)->adjustment);
    double v = a->value;
    if (!n) {
        gtk_button_set_icon_name(GTK_BUTTON(SB(b)->button), "image-missing");
        return;
    }
    int i = 0;
    if (n > 1 && v >= a->upper && a->upper > a->lower)
        i = 1;
    else if (n > 2 && v > a->lower)
        i = MIN(n - 1, 2 + (int) ((v - a->lower) / ((a->upper - a->lower) / (n - 2))));
    gtk_button_set_icon_name(GTK_BUTTON(SB(b)->button), icons[i]);
}
static void scale_moved(GtkAdjustment *a, GtkScaleButton *b) {
    double v = ADJ(a)->value;
    if (gtk_scale_button__put_value(b, v))
        g_signal_emit_by_name(b, "value-changed", v);
    scale_icon(b);
    gtk_widget_set_sensitive(SB(b)->more, v < ADJ(a)->upper);
    gtk_widget_set_sensitive(SB(b)->less, v > ADJ(a)->lower);
}
static void scale_step(GtkWidget *w, GtkScaleButton *b) {
    GtkAdjustment *a = SB(b)->adjustment;
    double step = MAX(ADJ(a)->step_increment, (ADJ(a)->upper - ADJ(a)->lower) / 10);
    gtk_adjustment_set_value(a, ADJ(a)->value + (w == SB(b)->more ? step : -step));
}
static void scale_toggled(GtkToggleButton *t, GtkScaleButton *b) {
    if (gtk_toggle_button_get_active(t))
        gtk_popover_popup(GTK_POPOVER(SB(b)->popover));
    else
        gtk_popover_popdown(GTK_POPOVER(SB(b)->popover));
    gtk_scale_button__put_active(b, gtk_toggle_button_get_active(t));
}
static void scale_closed(GtkPopover *p, GtkScaleButton *b) {
    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(SB(b)->button), FALSE);
}
static void scale_popup(GtkScaleButton *b) {
    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(SB(b)->button), TRUE);
}
static void scale_popdown(GtkScaleButton *b) {
    scale_closed(NULL, b);
}
static gboolean scale_scroll(GtkEventController *c, double dx, double dy, GtkScaleButton *b) {
    GtkAdjustment *a = SB(b)->adjustment;
    gtk_adjustment_set_value(a, ADJ(a)->value - dy * ADJ(a)->step_increment);
    return TRUE;
}
void gtk_scale_button_set_adjustment(GtkScaleButton *b, GtkAdjustment *a) {
    if (!a)
        a = gtk_adjustment_new(0, 0, 100, 2, 20, 0);
    if (a == SB(b)->adjustment)
        return;
    if (SB(b)->adjustment)
        g_signal_handlers_disconnect_by_data(SB(b)->adjustment, b);
    gtk_scale_button__put_adjustment(b, a);
    g_signal_connect(a, "value-changed", G_CALLBACK(scale_moved), b);
    if (SB(b)->scale)
        gtk_range_set_adjustment(GTK_RANGE(SB(b)->scale), a);
    scale_moved(a, b);
}
double gtk_scale_button_get_value(GtkScaleButton *b) {
    return ADJ(SB(b)->adjustment)->value;
}
void gtk_scale_button_set_value(GtkScaleButton *b, double v) {
    gtk_adjustment_set_value(SB(b)->adjustment, v);
}
GtkWidget *gtk_scale_button_get_popup(GtkScaleButton *b) {
    return SB(b)->popover;
}
GtkWidget *gtk_scale_button_get_plus_button(GtkScaleButton *b) {
    return SB(b)->more;
}
GtkWidget *gtk_scale_button_get_minus_button(GtkScaleButton *b) {
    return SB(b)->less;
}
GtkWidget *gtk_scale_button_new(double min, double max, double step, const char **icons) {
    GtkWidget *w = g_object_new(GTK_TYPE_SCALE_BUTTON, "icons", icons, NULL);
    gtk_scale_button_set_adjustment(GTK_SCALE_BUTTON(w), gtk_adjustment_new(min, min, max, step, 10 * step, 0));
    return w;
}
void gtk_scale_button__changed(GtkScaleButton *b, int prop) {
    if (prop == P_GTK_SCALE_BUTTON_ICONS) {
        scale_icon(b);
    } else if (prop == P_GTK_SCALE_BUTTON_HAS_FRAME) {
        gtk_button_set_has_frame(GTK_BUTTON(SB(b)->button), SB(b)->has_frame);
    } else if (prop == P_GTK_SCALE_BUTTON_ORIENTATION) {
        GtkOrientation o = SB(b)->orientation;
        gboolean down = o == GTK_ORIENTATION_VERTICAL;
        gtk_orientable_set_orientation(GTK_ORIENTABLE(SB(b)->box), o);
        gtk_orientable_set_orientation(GTK_ORIENTABLE(SB(b)->scale), o);
        gtk_range_set_inverted(GTK_RANGE(SB(b)->scale), down);
        gtk_widget_set_size_request(SB(b)->scale, down ? -1 : 100, down ? 100 : -1);
        /* More is up, or right. */
        gtk_box_reorder_child_after(GTK_BOX(SB(b)->box), down ? SB(b)->less : SB(b)->more, SB(b)->scale);
    }
}
static void scale_button_dispose(GObject *o) {
    GtkScaleButton *b = GTK_SCALE_BUTTON(o);
    if (SB(b)->button) {
        g_signal_handlers_disconnect_by_data(SB(b)->adjustment, b);
        g_clear_pointer(&SB(b)->popover, gtk_widget_unparent);
        g_clear_pointer(&SB(b)->button, gtk_widget_unparent);
    }
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->dispose(o);
}
void gtk_scale_button__class_init(GtkScaleButtonClass *c) {
    G_OBJECT_CLASS(c)->dispose = scale_button_dispose;
    g_signal_override_class_handler("popup", G_TYPE_FROM_CLASS(c), G_CALLBACK(scale_popup));
    g_signal_override_class_handler("popdown", G_TYPE_FROM_CLASS(c), G_CALLBACK(scale_popdown));
    gtk_widget_class_set_layout_manager_type(GTK_WIDGET_CLASS(c), GTK_TYPE_BIN_LAYOUT);
    gtk_widget_class_set_css_name(GTK_WIDGET_CLASS(c), "scalebutton");
}
void gtk_scale_button__init(GtkScaleButton *b) {
    GtkScaleButtonFields *f = SB(b);
    f->orientation = GTK_ORIENTATION_VERTICAL;
    f->button = gtk_toggle_button_new();
    gtk_button_set_has_frame(GTK_BUTTON(f->button), FALSE);
    gtk_widget_set_parent(f->button, GTK_WIDGET(b));
    f->popover = gtk_popover_new();
    gtk_widget_add_css_class(f->popover, "scale-popup");
    gtk_widget_set_parent(f->popover, GTK_WIDGET(b));
    f->box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    f->more = gtk_button_new_from_icon_name("list-add-symbolic");
    f->less = gtk_button_new_from_icon_name("list-remove-symbolic");
    f->scale = gtk_scale_new(GTK_ORIENTATION_VERTICAL, NULL);
    gtk_widget_set_size_request(f->scale, -1, 100);
    gtk_range_set_inverted(GTK_RANGE(f->scale), TRUE);
    gtk_scale_set_draw_value(GTK_SCALE(f->scale), FALSE);
    GtkWidget *in[] = {f->more, f->scale, f->less};
    for (int i = 0; i < 3; i++) {
        if (i != 1) {
            gtk_button_set_has_frame(GTK_BUTTON(in[i]), FALSE);
            g_signal_connect(in[i], "clicked", G_CALLBACK(scale_step), b);
        }
        gtk_box_append(GTK_BOX(f->box), in[i]);
    }
    gtk_popover_set_child(GTK_POPOVER(f->popover), f->box);
    gtk_widget_add_css_class(GTK_WIDGET(b), "scale");
    g_signal_connect(f->button, "toggled", G_CALLBACK(scale_toggled), b);
    g_signal_connect(f->popover, "closed", G_CALLBACK(scale_closed), b);
    GtkEventController *c = gtk_event_controller_scroll_new(GTK_EVENT_CONTROLLER_SCROLL_VERTICAL);
    g_signal_connect(c, "scroll", G_CALLBACK(scale_scroll), b);
    gtk_widget_add_controller(GTK_WIDGET(b), c);
    gtk_scale_button_set_adjustment(b, NULL);
}

static gboolean volume_tip(GtkWidget *w, int x, int y, gboolean keys, GtkTooltip *t, gpointer data) {
    double v = gtk_scale_button_get_value(GTK_SCALE_BUTTON(w));
    char *s = v <= 0 ? g_strdup("Muted") : v >= 1 ? g_strdup("Full Volume") : g_strdup_printf("%d %%", (int) (v * 100 + 0.5));
    gtk_tooltip_set_text(t, s);
    g_free(s);
    return TRUE;
}
static void volume_changed(GtkWidget *w, double v, gpointer data) {
    gtk_widget_trigger_tooltip_query(w);
}
void gtk_volume_button__init(GtkVolumeButton *b) {
    const char *icons[] = {"audio-volume-muted-symbolic", "audio-volume-high-symbolic", "audio-volume-low-symbolic",
                           "audio-volume-medium-symbolic", NULL};
    gtk_scale_button_set_adjustment(GTK_SCALE_BUTTON(b), gtk_adjustment_new(0, 0, 1, 0.02, 0.2, 0));
    gtk_scale_button_set_icons(GTK_SCALE_BUTTON(b), icons);
    gtk_widget_set_has_tooltip(GTK_WIDGET(b), TRUE);
    g_signal_connect(b, "query-tooltip", G_CALLBACK(volume_tip), NULL);
    g_signal_connect(b, "value-changed", G_CALLBACK(volume_changed), NULL);
}
GtkWidget *gtk_volume_button_new(void) {
    return g_object_new(GTK_TYPE_VOLUME_BUTTON, NULL);
}

/* ---- Shortcuts, for people to read ---- */

/* Text for keys: "a b" is one or the other, "a&b" both, "a+b" one after the other and "a...b" a range. */
static void add_key(GtkShortcutLabel *l, const char *text, const char *look) {
    GtkWidget *w = gtk_label_new(text);
    gtk_widget_add_css_class(w, look);
    gtk_widget_set_parent(w, GTK_WIDGET(l));
}
static gboolean add_keys(GtkShortcutLabel *l, const char *text, int depth) {
    const char *cuts[] = {" ", "&", "+", "..."}, *between[] = {"/", "+", NULL, "\u22ef"};
    guint key;
    GdkModifierType mods;
    if (depth == G_N_ELEMENTS(cuts)) {
        if (!gtk_accelerator_parse(text, &key, &mods))
            return FALSE;
        /* The key "+" isn't there to cut at. */
        char *all = mods ? gtk_accelerator_get_label(0, mods) : NULL, **names = all ? g_strsplit(all, "+", -1) : NULL;
        for (char **n = names; n && *n; n++) {
            if (!**n)
                continue;
            add_key(l, *n, "keycap");
            gtk_widget_set_size_request(W(l)->last, 50, -1);
            if (key)
                add_key(l, "+", "dim-label");
        }
        g_strfreev(names);
        g_free(all);
        if (key) {
            static const struct { guint key; const char *sign; } signs[] = {
                {GDK_KEY_Left, "\u2190"}, {GDK_KEY_Up, "\u2191"}, {GDK_KEY_Right, "\u2192"},
                {GDK_KEY_Down, "\u2193"}, {GDK_KEY_space, "\u2423"}, {GDK_KEY_Return, "\u23ce"},
            };
            char *name = NULL;
            for (guint i = 0; i < G_N_ELEMENTS(signs); i++)
                if (signs[i].key == key)
                    name = g_strdup(signs[i].sign);
            if (!name)
                name = gtk_accelerator_get_label(key, 0);
            add_key(l, name, "keycap");
            g_free(name);
        }
        return TRUE;
    }
    char **parts = g_strsplit(text, cuts[depth], -1);
    gboolean good = TRUE;
    for (int i = 0; parts[i] && good; i++) {
        if (i && between[depth])
            add_key(l, between[depth], "dim-label");
        good = add_keys(l, parts[i], depth + 1);
    }
    g_strfreev(parts);
    return good;
}
void gtk_shortcut_label__class_init(GtkWidgetClass *c) {
    gtk_widget_class_set_layout_manager_type(c, GTK_TYPE_BOX_LAYOUT);
    gtk_widget_class_set_css_name(c, "shortcut");
}
void gtk_shortcut_label__changed(GtkShortcutLabel *l, int prop) {
    GtkShortcutLabelFields *f = GTK_SHORTCUT_LABEL_P(l);
    while (W(l)->first)
        gtk_widget_unparent(W(l)->first);
    if (!f->accelerator || !*f->accelerator)
        add_key(l, f->disabled_text ? f->disabled_text : "", "dim-label");
    else if (!add_keys(l, f->accelerator, 0))
        g_warning("Failed to parse %s, part of accelerator '%s'", f->accelerator, f->accelerator);
}

#define SH(s) GTK_SHORTCUTS_SHORTCUT_P(s)
void gtk_shortcuts_shortcut__class_init(GtkWidgetClass *c) {
    gtk_widget_class_set_layout_manager_type(GTK_WIDGET_CLASS(c), GTK_TYPE_BOX_LAYOUT);
    gtk_widget_class_set_css_name(GTK_WIDGET_CLASS(c), "shortcut");
}
void gtk_shortcuts_shortcut__init(GtkShortcutsShortcut *s) {
    GtkWidget *box = gtk_box_new(DOWN, 0);
    g_object_set(kg_layout_manager(GTK_WIDGET(s)), "spacing", 12, NULL);
    SH(s)->keys = gtk_shortcut_label_new("");
    SH(s)->text = gtk_label_new("");
    SH(s)->more = gtk_label_new("");
    gtk_widget_add_css_class(SH(s)->more, "dim-label");
    gtk_widget_set_visible(SH(s)->more, FALSE);
    gtk_widget_set_valign(SH(s)->keys, GTK_ALIGN_CENTER);
    gtk_widget_set_size_request(SH(s)->keys, 130, -1);
    gtk_label_set_xalign(GTK_LABEL(SH(s)->text), 0);
    gtk_label_set_xalign(GTK_LABEL(SH(s)->more), 0);
    gtk_widget_set_valign(box, GTK_ALIGN_CENTER);
    gtk_box_append(GTK_BOX(box), SH(s)->text);
    gtk_box_append(GTK_BOX(box), SH(s)->more);
    gtk_widget_set_parent(SH(s)->keys, GTK_WIDGET(s));
    gtk_widget_set_parent(box, GTK_WIDGET(s));
}
void gtk_shortcuts_shortcut__changed(GtkShortcutsShortcut *s, int prop) {
    static const char *const gestures[] = {NULL, "Pinch", "Stretch", "Rotate clockwise", "Rotate counterclockwise",
                                           "Two-finger swipe left", "Two-finger swipe right", NULL, "Swipe left", "Swipe right"};
    if (prop == P_GTK_SHORTCUTS_SHORTCUT_ACCELERATOR)
        gtk_shortcut_label_set_accelerator(GTK_SHORTCUT_LABEL(SH(s)->keys), SH(s)->accelerator ? SH(s)->accelerator : "");
    if (prop == P_GTK_SHORTCUTS_SHORTCUT_TITLE)
        gtk_label_set_label(GTK_LABEL(SH(s)->text), SH(s)->title ? SH(s)->title : "");
    if (prop == P_GTK_SHORTCUTS_SHORTCUT_SHORTCUT_TYPE && SH(s)->shortcut_type < G_N_ELEMENTS(gestures) &&
        gestures[SH(s)->shortcut_type])
        gtk_shortcut_label_set_disabled_text(GTK_SHORTCUT_LABEL(SH(s)->keys), gestures[SH(s)->shortcut_type]);
    if (prop == P_GTK_SHORTCUTS_SHORTCUT_SUBTITLE) {
        gtk_label_set_label(GTK_LABEL(SH(s)->more), SH(s)->subtitle ? SH(s)->subtitle : "");
        gtk_widget_set_visible(SH(s)->more, SH(s)->subtitle && *SH(s)->subtitle);
    }
}
void gtk_shortcuts_group__init(GtkShortcutsGroup *g) {
    gtk_orientable_set_orientation(GTK_ORIENTABLE(g), DOWN);
    gtk_box_set_spacing(GTK_BOX(g), 10);
    GTK_SHORTCUTS_GROUP_P(g)->label = gtk_label_new("");
    gtk_widget_add_css_class(GTK_SHORTCUTS_GROUP_P(g)->label, "heading");
    gtk_label_set_xalign(GTK_LABEL(GTK_SHORTCUTS_GROUP_P(g)->label), 0);
    gtk_box_append(GTK_BOX(g), GTK_SHORTCUTS_GROUP_P(g)->label);
}
void gtk_shortcuts_group__changed(GtkShortcutsGroup *g, int prop) {
    const char *t = GTK_SHORTCUTS_GROUP_P(g)->title;
    gtk_label_set_label(GTK_LABEL(GTK_SHORTCUTS_GROUP_P(g)->label), t ? t : "");
}
void gtk_shortcuts_group_add_shortcut(GtkShortcutsGroup *g, GtkShortcutsShortcut *s) {
    gtk_box_append(GTK_BOX(g), GTK_WIDGET(s));
}
void gtk_shortcuts_section__init(GtkShortcutsSection *s) {
    GtkWidget *flow = GTK_SHORTCUTS_SECTION_P(s)->flow = gtk_flow_box_new(), *scroll = gtk_scrolled_window_new();
    gtk_flow_box_set_selection_mode(GTK_FLOW_BOX(flow), GTK_SELECTION_NONE);
    gtk_flow_box_set_column_spacing(GTK_FLOW_BOX(flow), 24);
    gtk_flow_box_set_row_spacing(GTK_FLOW_BOX(flow), 24);
    gtk_flow_box_set_max_children_per_line(GTK_FLOW_BOX(flow), 3);
    gtk_widget_set_margin_top(flow, 18);
    gtk_widget_set_margin_bottom(flow, 18);
    gtk_widget_set_margin_start(flow, 18);
    gtk_widget_set_margin_end(flow, 18);
    gtk_widget_set_valign(flow, GTK_ALIGN_START);
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(scroll), GTK_POLICY_NEVER, GTK_POLICY_AUTOMATIC);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), flow);
    gtk_widget_set_vexpand(scroll, TRUE);
    gtk_widget_set_hexpand(scroll, TRUE);
    gtk_box_append(GTK_BOX(s), scroll);
}
void gtk_shortcuts_section_add_group(GtkShortcutsSection *s, GtkShortcutsGroup *g) {
    gtk_widget_set_valign(GTK_WIDGET(g), GTK_ALIGN_START);
    gtk_flow_box_append(GTK_FLOW_BOX(GTK_SHORTCUTS_SECTION_P(s)->flow), GTK_WIDGET(g));
}
#define SW(w) GTK_SHORTCUTS_WINDOW_P(w)
void gtk_shortcuts_window__init(GtkShortcutsWindow *w) {
    GtkWidget *bar = gtk_header_bar_new();
    SW(w)->stack = gtk_stack_new();
    SW(w)->switcher = gtk_stack_switcher_new();
    gtk_stack_switcher_set_stack(GTK_STACK_SWITCHER(SW(w)->switcher), GTK_STACK(SW(w)->stack));
    gtk_header_bar_set_title_widget(GTK_HEADER_BAR(bar), gtk_label_new("Shortcuts"));
    gtk_widget_add_css_class(gtk_header_bar_get_title_widget(GTK_HEADER_BAR(bar)), "title");
    gtk_window_set_titlebar(GTK_WINDOW(w), bar);
    gtk_window_set_title(GTK_WINDOW(w), "Shortcuts");
    gtk_window_set_child(GTK_WINDOW(w), SW(w)->stack);
    gtk_window_set_default_size(GTK_WINDOW(w), 760, 560);
}
void gtk_shortcuts_window_add_section(GtkShortcutsWindow *w, GtkShortcutsSection *s) {
    GtkShortcutsSectionFields *f = GTK_SHORTCUTS_SECTION_P(s);
    gtk_stack_add_titled(GTK_STACK(SW(w)->stack), GTK_WIDGET(s), f->section_name ? f->section_name : "shortcuts",
                         f->title ? f->title : "Shortcuts");
    if (W(SW(w)->stack)->first != W(SW(w)->stack)->last) {
        GtkHeaderBar *bar = GTK_HEADER_BAR(gtk_window_get_titlebar(GTK_WINDOW(w)));
        if (gtk_header_bar_get_title_widget(bar) != SW(w)->switcher)
            gtk_header_bar_set_title_widget(bar, SW(w)->switcher);
    }
}
/* ---- For screen readers. libknight has none yet, so nobody asks. ---- */

GtkATContext *gtk_at_context_create(GtkAccessibleRole role, GtkAccessible *a, GdkDisplay *d) {
    return g_object_new(kg_subtype(GTK_TYPE_AT_CONTEXT, "KgATContext", NULL), "accessible-role", role, "accessible", a,
                        "display", d, NULL);
}
void gtk_accessible_update_state(GtkAccessible *a, GtkAccessibleState s, ...) {}
void gtk_accessible_update_property(GtkAccessible *a, GtkAccessibleProperty p, ...) {}
void gtk_accessible_update_relation(GtkAccessible *a, GtkAccessibleRelation r, ...) {}
void gtk_accessible_update_state_value(GtkAccessible *a, int n, GtkAccessibleState s[], const GValue v[]) {}
void gtk_accessible_update_property_value(GtkAccessible *a, int n, GtkAccessibleProperty p[], const GValue v[]) {}
void gtk_accessible_update_relation_value(GtkAccessible *a, int n, GtkAccessibleRelation r[], const GValue v[]) {}
void gtk_accessible_reset_state(GtkAccessible *a, GtkAccessibleState s) {}
void gtk_accessible_reset_property(GtkAccessible *a, GtkAccessibleProperty p) {}
void gtk_accessible_reset_relation(GtkAccessible *a, GtkAccessibleRelation r) {}
void gtk_accessible_announce(GtkAccessible *a, const char *text, GtkAccessibleAnnouncementPriority p) {}
void gtk_accessible_update_next_accessible_sibling(GtkAccessible *a, GtkAccessible *to) {}
void gtk_accessible_set_accessible_parent(GtkAccessible *a, GtkAccessible *parent, GtkAccessible *next) {}
void gtk_accessible_state_init_value(GtkAccessibleState s, GValue *v) {
    gboolean number = s == GTK_ACCESSIBLE_STATE_CHECKED || s == GTK_ACCESSIBLE_STATE_PRESSED ||
                      s == GTK_ACCESSIBLE_STATE_INVALID || s == GTK_ACCESSIBLE_STATE_EXPANDED ||
                      s == GTK_ACCESSIBLE_STATE_SELECTED;
    g_value_init(v, s == GTK_ACCESSIBLE_STATE_CHECKED || s == GTK_ACCESSIBLE_STATE_PRESSED ? GTK_TYPE_ACCESSIBLE_TRISTATE
                    : s == GTK_ACCESSIBLE_STATE_INVALID                                    ? GTK_TYPE_ACCESSIBLE_INVALID_STATE
                    : number                                                               ? G_TYPE_INT
                                                                                           : G_TYPE_BOOLEAN);
}
void gtk_accessible_property_init_value(GtkAccessibleProperty p, GValue *v) {
    switch (p) {
    case GTK_ACCESSIBLE_PROPERTY_AUTOCOMPLETE:
        g_value_init(v, GTK_TYPE_ACCESSIBLE_AUTOCOMPLETE);
        break;
    case GTK_ACCESSIBLE_PROPERTY_ORIENTATION:
        g_value_init(v, GTK_TYPE_ORIENTATION);
        break;
    case GTK_ACCESSIBLE_PROPERTY_SORT:
        g_value_init(v, GTK_TYPE_ACCESSIBLE_SORT);
        break;
    case GTK_ACCESSIBLE_PROPERTY_LEVEL:
        g_value_init(v, G_TYPE_INT);
        break;
    case GTK_ACCESSIBLE_PROPERTY_HAS_POPUP:
    case GTK_ACCESSIBLE_PROPERTY_MODAL:
    case GTK_ACCESSIBLE_PROPERTY_MULTI_LINE:
    case GTK_ACCESSIBLE_PROPERTY_MULTI_SELECTABLE:
    case GTK_ACCESSIBLE_PROPERTY_READ_ONLY:
    case GTK_ACCESSIBLE_PROPERTY_REQUIRED:
        g_value_init(v, G_TYPE_BOOLEAN);
        break;
    case GTK_ACCESSIBLE_PROPERTY_VALUE_MAX:
    case GTK_ACCESSIBLE_PROPERTY_VALUE_MIN:
    case GTK_ACCESSIBLE_PROPERTY_VALUE_NOW:
        g_value_init(v, G_TYPE_DOUBLE);
        break;
    default:
        g_value_init(v, G_TYPE_STRING);
    }
}
void gtk_accessible_relation_init_value(GtkAccessibleRelation r, GValue *v) {
    switch (r) {
    case GTK_ACCESSIBLE_RELATION_ACTIVE_DESCENDANT:
    case GTK_ACCESSIBLE_RELATION_ERROR_MESSAGE:
        g_value_init(v, GTK_TYPE_ACCESSIBLE);
        break;
    case GTK_ACCESSIBLE_RELATION_COL_INDEX_TEXT:
    case GTK_ACCESSIBLE_RELATION_ROW_INDEX_TEXT:
        g_value_init(v, G_TYPE_STRING);
        break;
    case GTK_ACCESSIBLE_RELATION_CONTROLS:
    case GTK_ACCESSIBLE_RELATION_DESCRIBED_BY:
    case GTK_ACCESSIBLE_RELATION_DETAILS:
    case GTK_ACCESSIBLE_RELATION_FLOW_TO:
    case GTK_ACCESSIBLE_RELATION_LABELLED_BY:
    case GTK_ACCESSIBLE_RELATION_OWNS:
        g_value_init(v, G_TYPE_POINTER);
        break;
    default:
        g_value_init(v, G_TYPE_INT);
    }
}

/* ---- Drawing like widgets, from before GTK 4 ---- */

void gtk_render_background(GtkStyleContext *c, cairo_t *cr, double x, double y, double w, double h) {
    GtkWidget *of = GTK_STYLE_CONTEXT_P(c)->widget;
    if (!of)
        return;
    uint32_t b = kg_css(of)->background;
    cairo_save(cr);
    cairo_set_source_rgba(cr, (b >> 16 & 255) / 255.0, (b >> 8 & 255) / 255.0, (b & 255) / 255.0, (b >> 24) / 255.0);
    cairo_rectangle(cr, x, y, w, h);
    cairo_fill(cr);
    cairo_restore(cr);
}
void gtk_render_frame(GtkStyleContext *c, cairo_t *cr, double x, double y, double w, double h) {}
void gtk_render_focus(GtkStyleContext *c, cairo_t *cr, double x, double y, double w, double h) {}
void gtk_render_handle(GtkStyleContext *c, cairo_t *cr, double x, double y, double w, double h) {}
void gtk_render_activity(GtkStyleContext *c, cairo_t *cr, double x, double y, double w, double h) {}
void gtk_render_option(GtkStyleContext *c, cairo_t *cr, double x, double y, double w, double h) {}
void gtk_render_check(GtkStyleContext *c, cairo_t *cr, double x, double y, double w, double h) {}
static void own_color(GtkStyleContext *c, cairo_t *cr) {
    GdkRGBA color;
    gtk_style_context_get_color(c, &color);
    gdk_cairo_set_source_rgba(cr, &color);
}
void gtk_render_layout(GtkStyleContext *c, cairo_t *cr, double x, double y, PangoLayout *l) {
    cairo_save(cr);
    own_color(c, cr);
    cairo_move_to(cr, x, y);
    pango_cairo_show_layout(cr, l);
    cairo_restore(cr);
}
void gtk_render_line(GtkStyleContext *c, cairo_t *cr, double x0, double y0, double x1, double y1) {
    cairo_save(cr);
    own_color(c, cr);
    cairo_set_line_width(cr, 1);
    cairo_move_to(cr, x0 + 0.5, y0 + 0.5);
    cairo_line_to(cr, x1 + 0.5, y1 + 0.5);
    cairo_stroke(cr);
    cairo_restore(cr);
}
void gtk_render_arrow(GtkStyleContext *c, cairo_t *cr, double angle, double x, double y, double size) {
    cairo_save(cr);
    own_color(c, cr);
    cairo_translate(cr, x + size / 2, y + size / 2);
    cairo_rotate(cr, angle);
    cairo_move_to(cr, -size / 4, size / 8);
    cairo_line_to(cr, 0, -size / 8);
    cairo_line_to(cr, size / 4, size / 8);
    cairo_stroke(cr);
    cairo_restore(cr);
}
void gtk_render_expander(GtkStyleContext *c, cairo_t *cr, double x, double y, double w, double h) {
    gboolean open = gtk_style_context_get_state(c) & GTK_STATE_FLAG_CHECKED;
    gtk_render_arrow(c, cr, open ? G_PI : G_PI / 2, x, y, MIN(w, h));
}
void gtk_render_icon(GtkStyleContext *c, cairo_t *cr, GdkTexture *t, double x, double y) {
    int w = gdk_texture_get_width(t), h = gdk_texture_get_height(t);
    cairo_surface_t *s = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, w, h);
    gdk_texture_download(t, cairo_image_surface_get_data(s), cairo_image_surface_get_stride(s));
    cairo_surface_mark_dirty(s);
    cairo_save(cr);
    cairo_set_source_surface(cr, s, x, y);
    cairo_paint(cr);
    cairo_restore(cr);
    cairo_surface_destroy(s);
}
static cairo_t *drawn_at(GtkSnapshot *s, double x, double y, double w, double h) {
    return gtk_snapshot_append_cairo(s, &GRAPHENE_RECT_INIT(x, y, w, h));
}
void gtk_snapshot_render_background(GtkSnapshot *s, GtkStyleContext *c, double x, double y, double w, double h) {
    cairo_t *cr = drawn_at(s, x, y, w, h);
    gtk_render_background(c, cr, x, y, w, h);
    cairo_destroy(cr);
}
void gtk_snapshot_render_frame(GtkSnapshot *s, GtkStyleContext *c, double x, double y, double w, double h) {}
void gtk_snapshot_render_focus(GtkSnapshot *s, GtkStyleContext *c, double x, double y, double w, double h) {}
void gtk_snapshot_render_insertion_cursor(GtkSnapshot *s, GtkStyleContext *c, double x, double y, PangoLayout *l, int index,
                                          PangoDirection d) {
    PangoRectangle r;
    pango_layout_get_cursor_pos(l, index, &r, NULL);
    GdkRGBA color;
    gtk_style_context_get_color(c, &color);
    gtk_snapshot_append_color(s, &color, &GRAPHENE_RECT_INIT(x + PANGO_PIXELS(r.x), y + PANGO_PIXELS(r.y), 1,
                                                              PANGO_PIXELS(r.height)));
}

/* ---- Small structures ---- */

G_DEFINE_BOXED_TYPE(GtkRequisition, gtk_requisition, gtk_requisition_copy, gtk_requisition_free)
GtkRequisition *gtk_requisition_new(void) {
    return g_new0(GtkRequisition, 1);
}
GtkRequisition *gtk_requisition_copy(const GtkRequisition *r) {
    return g_memdup2(r, sizeof *r);
}
void gtk_requisition_free(GtkRequisition *r) {
    g_free(r);
}
G_DEFINE_BOXED_TYPE(GtkBorder, gtk_border, gtk_border_copy, gtk_border_free)
GtkBorder *gtk_border_new(void) {
    return g_new0(GtkBorder, 1);
}
GtkBorder *gtk_border_copy(const GtkBorder *b) {
    return g_memdup2(b, sizeof *b);
}
void gtk_border_free(GtkBorder *b) {
    g_free(b);
}

struct _GdkPopupLayout {
    int refs;
    GdkRectangle at;
    GdkGravity from, to;
    GdkAnchorHints hints;
    int dx, dy, shadow[4];
};
GdkPopupLayout *gdk_popup_layout_new(const GdkRectangle *at, GdkGravity from, GdkGravity to) {
    GdkPopupLayout *l = g_new0(GdkPopupLayout, 1);
    *l = (GdkPopupLayout) {.refs = 1, .at = *at, .from = from, .to = to};
    return l;
}
GdkPopupLayout *gdk_popup_layout_ref(GdkPopupLayout *l) {
    g_atomic_int_inc(&l->refs);
    return l;
}
void gdk_popup_layout_unref(GdkPopupLayout *l) {
    if (g_atomic_int_dec_and_test(&l->refs))
        g_free(l);
}
GdkPopupLayout *gdk_popup_layout_copy(GdkPopupLayout *l) {
    GdkPopupLayout *n = g_memdup2(l, sizeof *l);
    n->refs = 1;
    return n;
}
gboolean gdk_popup_layout_equal(GdkPopupLayout *a, GdkPopupLayout *b) {
    return !memcmp((char *) a + sizeof(int), (char *) b + sizeof(int), sizeof *a - sizeof(int));
}
void gdk_popup_layout_set_anchor_rect(GdkPopupLayout *l, const GdkRectangle *r) {
    l->at = *r;
}
const GdkRectangle *gdk_popup_layout_get_anchor_rect(GdkPopupLayout *l) {
    return &l->at;
}
void gdk_popup_layout_set_rect_anchor(GdkPopupLayout *l, GdkGravity g) {
    l->from = g;
}
GdkGravity gdk_popup_layout_get_rect_anchor(GdkPopupLayout *l) {
    return l->from;
}
void gdk_popup_layout_set_surface_anchor(GdkPopupLayout *l, GdkGravity g) {
    l->to = g;
}
GdkGravity gdk_popup_layout_get_surface_anchor(GdkPopupLayout *l) {
    return l->to;
}
void gdk_popup_layout_set_anchor_hints(GdkPopupLayout *l, GdkAnchorHints h) {
    l->hints = h;
}
GdkAnchorHints gdk_popup_layout_get_anchor_hints(GdkPopupLayout *l) {
    return l->hints;
}
void gdk_popup_layout_set_offset(GdkPopupLayout *l, int x, int y) {
    l->dx = x;
    l->dy = y;
}
void gdk_popup_layout_get_offset(GdkPopupLayout *l, int *x, int *y) {
    if (x)
        *x = l->dx;
    if (y)
        *y = l->dy;
}
void gdk_popup_layout_set_shadow_width(GdkPopupLayout *l, int left, int right, int top, int bottom) {
    memcpy(l->shadow, (int[]) {left, right, top, bottom}, sizeof l->shadow);
}
void gdk_popup_layout_get_shadow_width(GdkPopupLayout *l, int *left, int *right, int *top, int *bottom) {
    int *to[] = {left, right, top, bottom};
    for (int i = 0; i < 4; i++)
        if (to[i])
            *to[i] = l->shadow[i];
}

void gtk_native_dialog_destroy(GtkNativeDialog *d) {
    gtk_native_dialog_hide(d);
    g_object_run_dispose(G_OBJECT(d));
}
void gtk_im_context_simple_add_compose_file(GtkIMContextSimple *c, const char *file) {}
void gtk_im_context_simple_add_table(GtkIMContextSimple *c, guint16 *data, int longest, int n) {}
gboolean gtk_im_context_activate_osk(GtkIMContext *c, GdkEvent *e) {
    return FALSE;
}
void gtk_im_multicontext_set_context_id(GtkIMMulticontext *c, const char *id) {}
const char *gtk_im_multicontext_get_context_id(GtkIMMulticontext *c) {
    return "gtk-im-context-simple";
}
PangoLayout *gtk_scale_get_layout(GtkScale *s) {
    return NULL;
}
gboolean gtk_text_byte_begins_utf8_char(const char *b) {
    return (*b & 0xc0) != 0x80;
}
void gdk_surface_request_motion(GdkSurface *s) {}
cairo_region_t *gdk_pango_layout_get_clip_region(PangoLayout *l, int x, int y, const int *ranges, int n) {
    cairo_region_t *all = cairo_region_create();
    PangoLayoutIter *i = pango_layout_get_iter(l);
    do {
        PangoLayoutLine *line = pango_layout_iter_get_line_readonly(i);
        PangoRectangle r;
        pango_layout_iter_get_line_extents(i, NULL, &r);
        for (int k = 0; k < n; k++) {
            int *xs, many;
            if (ranges[k * 2] >= pango_layout_line_get_start_index(line) + pango_layout_line_get_length(line) ||
                ranges[k * 2 + 1] < pango_layout_line_get_start_index(line))
                continue;
            pango_layout_line_get_x_ranges(line, ranges[k * 2], ranges[k * 2 + 1], &xs, &many);
            for (int j = 0; j < many; j++) {
                cairo_rectangle_int_t c = {x + PANGO_PIXELS(xs[j * 2]), y + PANGO_PIXELS(r.y),
                                           PANGO_PIXELS(xs[j * 2 + 1] - xs[j * 2]), PANGO_PIXELS(r.height)};
                cairo_region_union_rectangle(all, &c);
            }
            g_free(xs);
        }
    } while (pango_layout_iter_next_line(i));
    pango_layout_iter_free(i);
    return all;
}
