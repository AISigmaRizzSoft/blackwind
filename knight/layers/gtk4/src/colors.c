/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Choosing colors: samples, a palette, an editor, and the dialogs and buttons with them. */
#include "internal.h"
#include <gdk/gdkkeysyms.h>
#include <math.h>
#include <string.h>

G_GNUC_BEGIN_IGNORE_DEPRECATIONS

#define ACROSS GTK_ORIENTATION_HORIZONTAL
#define DOWN GTK_ORIENTATION_VERTICAL

/* Squares, to see through what a color lets through */
static void squares(GtkSnapshot *g, int w, int h) {
    gtk_snapshot_append_color(g, &(GdkRGBA) {0.8, 0.8, 0.8, 1}, &GRAPHENE_RECT_INIT(0, 0, w, h));
    for (int y = 0; y * 8 < h; y++)
        for (int x = y % 2; x * 8 < w; x += 2)
            gtk_snapshot_append_color(g, &(GdkRGBA) {0.55, 0.55, 0.55, 1}, &GRAPHENE_RECT_INIT(x * 8, y * 8, 8, 8));
}

/* ---- One color to click on. Some programs make these by name. ---- */

typedef struct {
    GtkWidget parent;
    GdkRGBA rgba;
    gboolean filled, selectable, menu, can_drag;
} GtkColorSwatch;
typedef struct {
    GtkWidgetClass parent;
} GtkColorSwatchClass;
enum { SW_RGBA = 1, SW_SELECTABLE, SW_MENU, SW_DRAG };
G_DEFINE_TYPE(GtkColorSwatch, gtk_color_swatch, GTK_TYPE_WIDGET)
#define SW(o) ((GtkColorSwatch *) (o))

static void swatch_set(GObject *o, guint id, const GValue *v, GParamSpec *p) {
    if (id == SW_RGBA) {
        const GdkRGBA *c = g_value_get_boxed(v);
        SW(o)->filled = c != NULL;
        if (c)
            SW(o)->rgba = *c;
        gtk_widget_queue_draw(GTK_WIDGET(o));
    } else if (id == SW_SELECTABLE) {
        SW(o)->selectable = g_value_get_boolean(v);
    } else if (id == SW_MENU) {
        SW(o)->menu = g_value_get_boolean(v);
    } else {
        SW(o)->can_drag = g_value_get_boolean(v);
    }
}
static void swatch_get(GObject *o, guint id, GValue *v, GParamSpec *p) {
    if (id == SW_RGBA)
        g_value_set_boxed(v, SW(o)->filled ? &SW(o)->rgba : NULL);
    else
        g_value_set_boolean(v, id == SW_SELECTABLE ? SW(o)->selectable : id == SW_MENU ? SW(o)->menu : SW(o)->can_drag);
}
static void swatch_measure(GtkWidget *w, GtkOrientation o, int f, int *min, int *nat, int *mb, int *nb) {
    *min = *nat = 16;
}
static void swatch_snapshot(GtkWidget *w, GtkSnapshot *g) {
    int x = gtk_widget_get_width(w), y = gtk_widget_get_height(w);
    GtkStateFlags s = gtk_widget_get_state_flags(w);
    const GdkRGBA *c = &SW(w)->rgba;
    GskRoundedRect r;
    GdkRGBA line;
    gboolean light = c->red * 0.3 + c->green * 0.59 + c->blue * 0.11 > 0.6 || c->alpha < 0.5;
    gsk_rounded_rect_init_from_rect(&r, &GRAPHENE_RECT_INIT(0, 0, x, y), 6);
    gtk_widget_get_color(w, &line);
    if (SW(w)->filled) {
        gtk_snapshot_push_rounded_clip(g, &r);
        if (c->alpha < 1)
            squares(g, x, y);
        gtk_snapshot_append_color(g, c, &r.bounds);
        if (s & GTK_STATE_FLAG_PRELIGHT)
            gtk_snapshot_append_color(g, &(GdkRGBA) {1, 1, 1, 0.15}, &r.bounds);
        gtk_snapshot_pop(g);
        line.alpha *= 0.15;
    } else {
        line.alpha *= 0.3;
        GdkPaintable *p = kg_icon(w, "list-add-symbolic", 16);
        if (p)
            kg_draw_paintable(w, p, g, (x - 16) / 2, (y - 16) / 2, 16, 16);
        g_clear_object(&p);
    }
    gtk_snapshot_append_border(g, &r, (float[]) {1, 1, 1, 1}, (GdkRGBA[]) {line, line, line, line});
    if (s & GTK_STATE_FLAG_SELECTED && SW(w)->filled) {
        /* A tick that can be seen on it */
        cairo_t *cr = gtk_snapshot_append_cairo(g, &r.bounds);
        cairo_translate(cr, x / 2.0, y / 2.0);
        cairo_set_line_width(cr, 2.5);
        cairo_set_source_rgb(cr, !light, !light, !light);
        cairo_move_to(cr, -5, 0);
        cairo_line_to(cr, -1.5, 3.5);
        cairo_line_to(cr, 5, -3.5);
        cairo_stroke(cr);
        cairo_destroy(cr);
    }
    if (gtk_widget_has_visible_focus(w)) {
        gtk_widget_get_color(w, &line);
        gtk_snapshot_append_border(g, &r, (float[]) {2, 2, 2, 2}, (GdkRGBA[]) {line, line, line, line});
    }
}
static void swatch_use(GtkWidget *w) {
    g_signal_emit_by_name(w, "activate");
}
static void swatch_clicked(GtkGestureClick *g, int presses, double x, double y, GtkWidget *w) {
    if (SW(w)->selectable && SW(w)->filled)
        gtk_widget_set_state_flags(w, GTK_STATE_FLAG_SELECTED, FALSE);
    if (presses == 2 || !SW(w)->filled)
        swatch_use(w);
}
static gboolean swatch_key(GtkEventControllerKey *k, guint key, guint code, GdkModifierType m, GtkWidget *w) {
    if (key != GDK_KEY_space && key != GDK_KEY_Return && key != GDK_KEY_KP_Enter && key != GDK_KEY_ISO_Enter)
        return FALSE;
    if (SW(w)->selectable && SW(w)->filled && !(gtk_widget_get_state_flags(w) & GTK_STATE_FLAG_SELECTED))
        gtk_widget_set_state_flags(w, GTK_STATE_FLAG_SELECTED, FALSE);
    else
        swatch_use(w);
    return TRUE;
}
static void gtk_color_swatch_init(GtkColorSwatch *s) {
    GtkWidget *w = GTK_WIDGET(s);
    gtk_widget_set_size_request(w, 48, 32);
    s->selectable = s->menu = s->can_drag = TRUE;
    gtk_widget_set_focusable(w, TRUE);
    gtk_widget_add_css_class(w, "activatable");
    GtkGesture *g = gtk_gesture_click_new();
    g_signal_connect(g, "released", G_CALLBACK(swatch_clicked), s);
    gtk_widget_add_controller(w, GTK_EVENT_CONTROLLER(g));
    GtkEventController *k = gtk_event_controller_key_new();
    g_signal_connect(k, "key-pressed", G_CALLBACK(swatch_key), s);
    gtk_widget_add_controller(w, k);
}
static void gtk_color_swatch_class_init(GtkColorSwatchClass *c) {
    GObjectClass *o = G_OBJECT_CLASS(c);
    GtkWidgetClass *w = GTK_WIDGET_CLASS(c);
    o->set_property = swatch_set;
    o->get_property = swatch_get;
    w->measure = swatch_measure;
    w->snapshot = swatch_snapshot;
#define FLAGS (G_PARAM_READWRITE | G_PARAM_STATIC_STRINGS)
    g_object_class_install_property(o, SW_RGBA, g_param_spec_boxed("rgba", NULL, NULL, GDK_TYPE_RGBA, FLAGS));
    g_object_class_install_property(o, SW_SELECTABLE, g_param_spec_boolean("selectable", NULL, NULL, TRUE, FLAGS));
    g_object_class_install_property(o, SW_MENU, g_param_spec_boolean("has-menu", NULL, NULL, TRUE, FLAGS));
    g_object_class_install_property(o, SW_DRAG, g_param_spec_boolean("can-drag", NULL, NULL, TRUE, FLAGS));
    g_signal_new("activate", G_TYPE_FROM_CLASS(c), G_SIGNAL_RUN_FIRST | G_SIGNAL_ACTION, 0, NULL, NULL, NULL, G_TYPE_NONE, 0);
    gtk_widget_class_set_css_name(w, "colorswatch");
}
void kg_color_types(void) {
    g_type_ensure(gtk_color_swatch_get_type());
}
static GtkWidget *swatch_new(const GdkRGBA *c, gboolean selectable) {
    return g_object_new(gtk_color_swatch_get_type(), "rgba", c, "selectable", selectable, NULL);
}

/* ---- The editor: what can be pulled ---- */

typedef struct {
    float h, s, v, a;
} Hsva;
typedef enum { PLANE, HUE, ALPHA } Kind;
#define CW(c) GTK_COLOR_CHOOSER_WIDGET_P(c)

static GdkRGBA rgba_of(const Hsva *c) {
    GdkRGBA o = {0, 0, 0, c->a};
    gtk_hsv_to_rgb(c->h, c->s, c->v, &o.red, &o.green, &o.blue);
    return o;
}
static Hsva hsva_of(const GdkRGBA *c) {
    Hsva o = {0, 0, 0, c->alpha};
    gtk_rgb_to_hsv(c->red, c->green, c->blue, &o.h, &o.s, &o.v);
    return o;
}
static Kind kind_of(GtkWidget *w) {
    return GPOINTER_TO_INT(g_object_get_data(G_OBJECT(w), "kg-kind"));
}
static GtkColorChooserWidget *owner(GtkWidget *w) {
    return g_object_get_data(G_OBJECT(w), "kg-owner");
}
static void strip_measure(GtkWidget *w, GtkOrientation o, int f, int *min, int *nat, int *mb, int *nb) {
    static const int sizes[][2] = {{260, 190}, {24, 190}, {260, 24}};
    *min = *nat = sizes[kind_of(w)][o == DOWN];
}
static void strip_snapshot(GtkWidget *w, GtkSnapshot *g) {
    Hsva *c = CW(owner(w))->now;
    int x = gtk_widget_get_width(w), y = gtk_widget_get_height(w);
    Kind kind = kind_of(w);
    GskRoundedRect r;
    double px, py;
    gsk_rounded_rect_init_from_rect(&r, &GRAPHENE_RECT_INIT(0, 0, x, y), 6);
    gtk_snapshot_push_rounded_clip(g, &r);
    if (kind == PLANE) {
        GdkRGBA full = rgba_of(&(Hsva) {c->h, 1, 1, 1});
        gtk_snapshot_append_linear_gradient(g, &r.bounds, &GRAPHENE_POINT_INIT(0, 0), &GRAPHENE_POINT_INIT(x, 0),
                                            (GskColorStop[]) {{0, {1, 1, 1, 1}}, {1, full}}, 2);
        gtk_snapshot_append_linear_gradient(g, &r.bounds, &GRAPHENE_POINT_INIT(0, 0), &GRAPHENE_POINT_INIT(0, y),
                                            (GskColorStop[]) {{0, {0, 0, 0, 0}}, {1, {0, 0, 0, 1}}}, 2);
        px = c->s * x, py = (1 - c->v) * y;
    } else if (kind == HUE) {
        GskColorStop s[7];
        for (int i = 0; i < 7; i++)
            s[i] = (GskColorStop) {i / 6.0, rgba_of(&(Hsva) {i % 6 / 6.0, 1, 1, 1})};
        gtk_snapshot_append_linear_gradient(g, &r.bounds, &GRAPHENE_POINT_INIT(0, 0), &GRAPHENE_POINT_INIT(0, y), s, 7);
        px = x / 2.0, py = c->h * y;
    } else {
        GdkRGBA from = rgba_of(c), to = from;
        from.alpha = 0, to.alpha = 1;
        squares(g, x, y);
        gtk_snapshot_append_linear_gradient(g, &r.bounds, &GRAPHENE_POINT_INIT(0, 0), &GRAPHENE_POINT_INIT(x, 0),
                                            (GskColorStop[]) {{0, from}, {1, to}}, 2);
        px = c->a * x, py = y / 2.0;
    }
    /* Where it is now */
    px = CLAMP(px, 8, x - 8), py = CLAMP(py, 8, y - 8);
    GdkRGBA in = rgba_of(c), dark = {0, 0, 0, 0.5}, white = {1, 1, 1, 1};
    if (kind == HUE)
        in = rgba_of(&(Hsva) {c->h, 1, 1, 1});
    in.alpha = 1;
    gsk_rounded_rect_init_from_rect(&r, &GRAPHENE_RECT_INIT(px - 8, py - 8, 16, 16), 8);
    gtk_snapshot_append_border(g, &r, (float[]) {1, 1, 1, 1}, (GdkRGBA[]) {dark, dark, dark, dark});
    gsk_rounded_rect_init_from_rect(&r, &GRAPHENE_RECT_INIT(px - 7, py - 7, 14, 14), 7);
    gtk_snapshot_push_rounded_clip(g, &r);
    gtk_snapshot_append_color(g, &in, &r.bounds);
    gtk_snapshot_pop(g);
    gtk_snapshot_append_border(g, &r, (float[]) {2, 2, 2, 2}, (GdkRGBA[]) {white, white, white, white});
    gtk_snapshot_pop(g);
}
static void strip_class(gpointer c, gpointer data) {
    GtkWidgetClass *w = c;
    w->measure = strip_measure;
    w->snapshot = strip_snapshot;
}
static void edited(GtkColorChooserWidget *c) {
    GdkRGBA now = rgba_of(CW(c)->now);
    CW(c)->quiet = TRUE;
    gtk_color_chooser_widget__put_rgba(c, &now);
    CW(c)->quiet = FALSE;
}
static void strip_to(GtkWidget *w, double x, double y) {
    Hsva *c = CW(owner(w))->now;
    x = CLAMP(x / gtk_widget_get_width(w), 0, 1), y = CLAMP(y / gtk_widget_get_height(w), 0, 1);
    if (kind_of(w) == PLANE)
        c->s = x, c->v = 1 - y;
    else if (kind_of(w) == HUE)
        c->h = MIN(y, 0.9999);
    else
        c->a = x;
    edited(owner(w));
}
static void strip_begin(GtkGestureDrag *g, double x, double y, GtkWidget *w) {
    gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
    strip_to(w, x, y);
}
static void strip_move(GtkGestureDrag *g, double dx, double dy, GtkWidget *w) {
    double x, y;
    if (gtk_gesture_drag_get_start_point(g, &x, &y))
        strip_to(w, x + dx, y + dy);
}
static GtkWidget *strip_new(GtkColorChooserWidget *c, Kind kind) {
    GtkWidget *w = g_object_new(kg_subtype(GTK_TYPE_WIDGET, "KgColorStrip", strip_class), NULL);
    g_object_set_data(G_OBJECT(w), "kg-kind", GINT_TO_POINTER(kind));
    g_object_set_data(G_OBJECT(w), "kg-owner", c);
    GtkGesture *g = gtk_gesture_drag_new();
    g_signal_connect(g, "drag-begin", G_CALLBACK(strip_begin), w);
    g_signal_connect(g, "drag-update", G_CALLBACK(strip_move), w);
    gtk_widget_add_controller(w, GTK_EVENT_CONTROLLER(g));
    return w;
}

/* ---- GtkColorChooserWidget ---- */

static char *said(const GdkRGBA *c, gboolean alpha) {
    int r = round(c->red * 255), g = round(c->green * 255), b = round(c->blue * 255), a = round(c->alpha * 255);
    return alpha && a < 255 ? g_strdup_printf("#%02X%02X%02X%02X", r, g, b, a) : g_strdup_printf("#%02X%02X%02X", r, g, b);
}
/* Shows the color that is chosen. */
static void show_color(GtkColorChooserWidget *c) {
    GtkColorChooserWidgetFields *f = CW(c);
    if (!f->rgba)
        return;
    if (!f->quiet)
        *(Hsva *) f->now = hsva_of(f->rgba);
    char *s = said(f->rgba, f->use_alpha);
    if (!gtk_widget_has_focus(GTK_WIDGET(gtk_editable_get_delegate(GTK_EDITABLE(f->hex)))))
        gtk_editable_set_text(GTK_EDITABLE(f->hex), s);
    g_free(s);
    g_object_set(f->sample, "rgba", f->rgba, NULL);
    for (int i = 0; i < 3; i++)
        gtk_widget_queue_draw(f->strips[i]);
    /* The same one in the palette, if it is there */
    GtkWidget *same = NULL;
    for (GList *l = f->swatches; l; l = l->next) {
        GtkColorSwatch *w = l->data;
        gboolean is = !same && gdk_rgba_equal(&w->rgba, f->rgba);
        if (is)
            same = l->data;
        if (is != !!(gtk_widget_get_state_flags(l->data) & GTK_STATE_FLAG_SELECTED)) {
            f->quiet = TRUE;
            if (is)
                gtk_widget_set_state_flags(l->data, GTK_STATE_FLAG_SELECTED, FALSE);
            else
                gtk_widget_unset_state_flags(l->data, GTK_STATE_FLAG_SELECTED);
            f->quiet = FALSE;
        }
    }
}
static void swatch_state(GtkWidget *w, GtkStateFlags old, GtkColorChooserWidget *c) {
    if (CW(c)->quiet || old & GTK_STATE_FLAG_SELECTED || !(gtk_widget_get_state_flags(w) & GTK_STATE_FLAG_SELECTED))
        return;
    gtk_color_chooser_widget__put_rgba(c, &SW(w)->rgba);
}
static void swatch_chosen(GtkWidget *w, GtkColorChooserWidget *c) {
    gtk_color_chooser_widget__put_rgba(c, &SW(w)->rgba);
    g_signal_emit_by_name(c, "color-activated", CW(c)->rgba);
}
static void open_editor(GtkWidget *w, GtkColorChooserWidget *c) {
    gtk_color_chooser_widget__put_show_editor(c, TRUE);
}
static GtkWidget *own_swatch(GtkColorChooserWidget *c, const GdkRGBA *rgba) {
    GtkWidget *w = swatch_new(rgba, TRUE);
    CW(c)->swatches = g_list_append(CW(c)->swatches, w);
    g_signal_connect(w, "state-flags-changed", G_CALLBACK(swatch_state), c);
    g_signal_connect(w, "activate", G_CALLBACK(swatch_chosen), c);
    return w;
}
/* Those made in the editor, for as long as the program runs */
static GArray *own_colors;
static void fill_custom(GtkColorChooserWidget *c) {
    GtkWidget *box = CW(c)->custom, *w;
    while ((w = gtk_widget_get_first_child(box))) {
        CW(c)->swatches = g_list_remove(CW(c)->swatches, w);
        gtk_box_remove(GTK_BOX(box), w);
    }
    w = swatch_new(NULL, FALSE);
    gtk_widget_set_tooltip_text(w, _("Custom color"));
    g_signal_connect(w, "activate", G_CALLBACK(open_editor), c);
    gtk_box_append(GTK_BOX(box), w);
    for (guint i = 0; own_colors && i < own_colors->len; i++)
        gtk_box_append(GTK_BOX(box), own_swatch(c, &g_array_index(own_colors, GdkRGBA, i)));
}
/* The editor's color joins the others. */
static void keep_custom(GtkColorChooserWidget *c) {
    if (!CW(c)->show_editor || !CW(c)->rgba)
        return;
    if (!own_colors)
        own_colors = g_array_new(FALSE, FALSE, sizeof(GdkRGBA));
    for (guint i = 0; i < own_colors->len; i++)
        if (gdk_rgba_equal(&g_array_index(own_colors, GdkRGBA, i), CW(c)->rgba)) {
            g_array_remove_index(own_colors, i);
            break;
        }
    g_array_prepend_vals(own_colors, CW(c)->rgba, 1);
    g_array_set_size(own_colors, MIN(own_colors->len, 8));
}
static void add_palette(GtkColorChooser *o, GtkOrientation way, int line, int n, GdkRGBA *colors) {
    GtkColorChooserWidget *c = GTK_COLOR_CHOOSER_WIDGET(o);
    GtkColorChooserWidgetFields *f = CW(c);
    if (f->own_palettes == 0 || !colors) {
        /* The first of an app replaces ours. */
        GtkWidget *w;
        while ((w = gtk_widget_get_first_child(f->palettes)))
            gtk_box_remove(GTK_BOX(f->palettes), w);
        g_clear_pointer(&f->swatches, g_list_free);
        fill_custom(c);
    }
    if (!colors)
        return;
    f->own_palettes++;
    GtkWidget *grid = gtk_grid_new();
    gtk_grid_set_row_spacing(GTK_GRID(grid), 4);
    gtk_grid_set_column_spacing(GTK_GRID(grid), 4);
    for (int i = 0; i < n; i++) {
        int a = i % MAX(1, line), b = i / MAX(1, line);
        gtk_grid_attach(GTK_GRID(grid), own_swatch(c, &colors[i]), way == ACROSS ? a : b, way == ACROSS ? b : a, 1, 1);
    }
    gtk_box_append(GTK_BOX(f->palettes), grid);
    show_color(c);
}
static void default_palette(GtkColorChooserWidget *c) {
    /* The colors that GNOME recommends for apps, five shades of each */
    static const char *const all =
        "99c1f162a0ea3584e41c71d81a5fb4" "8ff0a457e38933d17a2ec27e26a269" "f9f06bf8e45cf6d32df5c211e5a50a"
        "ffbe6fffa348ff7800e66100c64600" "f66151ed333be01b24c01c28a51d2d" "dc8addc061cb9141ac813d9c613583"
        "cdab8fb5835a986a44865e3c63452c" "fffffff6f5f4deddda" "c0bfbc9a9996" "77767b5e5c643d3846241f31000000";
    GdkRGBA colors[45];
    for (int i = 0; i < 45; i++) {
        char s[8] = "#";
        memcpy(s + 1, all + i * 6, 6);
        gdk_rgba_parse(&colors[i], s);
    }
    add_palette(GTK_COLOR_CHOOSER(c), DOWN, 5, 45, colors);
    CW(c)->own_palettes = 0;
}
static void hex_typed(GtkEditable *e, GtkColorChooserWidget *c) {
    GdkRGBA to;
    const char *s = gtk_editable_get_text(e);
    char *with = g_strconcat("#", s, NULL);
    if (CW(c)->rgba && gtk_widget_has_focus(GTK_WIDGET(gtk_editable_get_delegate(e))) &&
        (gdk_rgba_parse(&to, s) || gdk_rgba_parse(&to, with))) {
        if (!CW(c)->use_alpha)
            to.alpha = 1;
        gtk_color_chooser_widget__put_rgba(c, &to);
    }
    g_free(with);
}
static void hex_done(GtkEntry *e, GtkColorChooserWidget *c) {
    g_signal_emit_by_name(c, "color-activated", CW(c)->rgba);
}
void gtk_color_chooser_widget__changed(GtkColorChooserWidget *c, int prop) {
    GtkColorChooserWidgetFields *f = CW(c);
    if (prop == P_GTK_COLOR_CHOOSER_WIDGET_RGBA) {
        if (f->rgba && !f->use_alpha && f->rgba->alpha != 1)
            f->rgba->alpha = 1;
        show_color(c);
    } else if (prop == P_GTK_COLOR_CHOOSER_WIDGET_USE_ALPHA) {
        gtk_widget_set_visible(f->strips[ALPHA], f->use_alpha);
        show_color(c);
    } else if (prop == P_GTK_COLOR_CHOOSER_WIDGET_SHOW_EDITOR) {
        gtk_stack_set_visible_child(GTK_STACK(f->stack), f->show_editor ? f->editor : f->chooser);
        if (!f->show_editor)
            fill_custom(c), show_color(c);
    }
}
static void chooser_get(GtkColorChooser *c, GdkRGBA *to) {
    *to = *CW(c)->rgba;
}
static void chooser_set(GtkColorChooser *c, const GdkRGBA *from) {
    gtk_color_chooser_widget__put_rgba(GTK_COLOR_CHOOSER_WIDGET(c), (GdkRGBA *) from);
}
void gtk_color_chooser_widget__color_chooser(GtkColorChooserInterface *f) {
    f->get_rgba = chooser_get;
    f->set_rgba = chooser_set;
    f->add_palette = add_palette;
}
static void chooser_dispose(GObject *o) {
    GtkColorChooserWidgetFields *f = CW(o);
    g_clear_pointer(&f->swatches, g_list_free);
    f->quiet = TRUE;
    g_clear_pointer(&f->stack, gtk_widget_unparent);
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->dispose(o);
}
void gtk_color_chooser_widget__finalize(GtkColorChooserWidget *c) {
    g_free(CW(c)->now);
}
static void chooser_expand(GtkWidget *w, gboolean *across, gboolean *down) {}
void gtk_color_chooser_widget__class_init(GtkWidgetClass *c) {
    c->compute_expand = chooser_expand;
    G_OBJECT_CLASS(c)->dispose = chooser_dispose;
    gtk_widget_class_set_layout_manager_type(c, GTK_TYPE_BIN_LAYOUT);
    gtk_widget_class_set_css_name(c, "colorchooser");
}
void gtk_color_chooser_widget__init(GtkColorChooserWidget *c) {
    GtkColorChooserWidgetFields *f = CW(c);
    f->use_alpha = TRUE;
    f->now = g_new0(Hsva, 1);
    f->stack = gtk_stack_new();
    gtk_widget_set_parent(f->stack, GTK_WIDGET(c));

    f->chooser = gtk_box_new(DOWN, 12);
    f->palettes = gtk_box_new(DOWN, 12);
    f->custom = gtk_box_new(ACROSS, 4);
    GtkWidget *l = gtk_label_new(_("Custom"));
    gtk_label_set_xalign(GTK_LABEL(l), 0);
    gtk_widget_add_css_class(l, "heading");
    gtk_box_append(GTK_BOX(f->chooser), f->palettes);
    gtk_box_append(GTK_BOX(f->chooser), l);
    gtk_box_append(GTK_BOX(f->chooser), f->custom);
    gtk_stack_add_child(GTK_STACK(f->stack), f->chooser);

    f->editor = gtk_grid_new();
    gtk_grid_set_row_spacing(GTK_GRID(f->editor), 12);
    gtk_grid_set_column_spacing(GTK_GRID(f->editor), 12);
    gtk_widget_set_halign(f->editor, GTK_ALIGN_CENTER);
    for (int i = 0; i < 3; i++)
        f->strips[i] = strip_new(c, i);
    f->sample = swatch_new(&(GdkRGBA) {1, 1, 1, 1}, FALSE);
    gtk_widget_set_can_target(f->sample, FALSE);
    f->hex = gtk_entry_new();
    gtk_editable_set_width_chars(GTK_EDITABLE(f->hex), 10);
    gtk_widget_set_hexpand(f->hex, TRUE);
    g_signal_connect(f->hex, "changed", G_CALLBACK(hex_typed), c);
    g_signal_connect(f->hex, "activate", G_CALLBACK(hex_done), c);
    GtkWidget *row = gtk_box_new(ACROSS, 12);
    gtk_box_append(GTK_BOX(row), f->sample);
    gtk_box_append(GTK_BOX(row), f->hex);
    gtk_grid_attach(GTK_GRID(f->editor), row, 0, 0, 2, 1);
    gtk_grid_attach(GTK_GRID(f->editor), f->strips[PLANE], 0, 1, 1, 1);
    gtk_grid_attach(GTK_GRID(f->editor), f->strips[HUE], 1, 1, 1, 1);
    gtk_grid_attach(GTK_GRID(f->editor), f->strips[ALPHA], 0, 2, 1, 1);
    gtk_stack_add_child(GTK_STACK(f->stack), f->editor);
    fill_custom(c);
    default_palette(c);
    gtk_color_chooser_widget__put_rgba(c, &(GdkRGBA) {1, 1, 1, 1});
}

/* ---- GtkColorChooserDialog ---- */

#define CD(d) GTK_COLOR_CHOOSER_DIALOG_P(d)
#define INNER(d) GTK_COLOR_CHOOSER_WIDGET(CD(d)->inner)

static void dialog_get(GtkColorChooser *d, GdkRGBA *to) {
    *to = *CW(CD(d)->inner)->rgba;
}
static void dialog_set(GtkColorChooser *d, const GdkRGBA *from) {
    gtk_color_chooser_widget__put_rgba(INNER(d), (GdkRGBA *) from);
}
static void dialog_palette(GtkColorChooser *d, GtkOrientation way, int line, int n, GdkRGBA *colors) {
    add_palette(GTK_COLOR_CHOOSER(CD(d)->inner), way, line, n, colors);
}
void gtk_color_chooser_dialog__color_chooser(GtkColorChooserInterface *f) {
    f->get_rgba = dialog_get;
    f->set_rgba = dialog_set;
    f->add_palette = dialog_palette;
}
static void dialog_color(GtkColorChooserWidget *c, GParamSpec *p, GtkColorChooserDialog *d) {
    if (!CD(d)->rgba || !gdk_rgba_equal(CD(d)->rgba, CW(c)->rgba))
        gtk_color_chooser_dialog__put_rgba(d, CW(c)->rgba);
}
static void dialog_used(GtkColorChooserWidget *c, GdkRGBA *rgba, GtkColorChooserDialog *d) {
    g_signal_emit_by_name(d, "color-activated", rgba);
    gtk_dialog_response(GTK_DIALOG(d), GTK_RESPONSE_OK);
}
static void dialog_response(GtkDialog *d, int id) {
    if (id == GTK_RESPONSE_OK)
        keep_custom(INNER(d));
}
void gtk_color_chooser_dialog__changed(GtkColorChooserDialog *d, int prop) {
    if (prop == P_GTK_COLOR_CHOOSER_DIALOG_RGBA && CD(d)->rgba && !gdk_rgba_equal(CD(d)->rgba, CW(CD(d)->inner)->rgba))
        gtk_color_chooser_widget__put_rgba(INNER(d), CD(d)->rgba);
    else if (prop == P_GTK_COLOR_CHOOSER_DIALOG_USE_ALPHA)
        gtk_color_chooser_widget__put_use_alpha(INNER(d), CD(d)->use_alpha);
    else if (prop == P_GTK_COLOR_CHOOSER_DIALOG_SHOW_EDITOR)
        gtk_color_chooser_widget__put_show_editor(INNER(d), CD(d)->show_editor);
}
static void show_palette(GtkWidget *w, GtkColorChooserDialog *d) {
    keep_custom(INNER(d));
    gtk_color_chooser_widget__put_show_editor(INNER(d), FALSE);
}
void gtk_color_chooser_dialog__init(GtkColorChooserDialog *d) {
    CD(d)->use_alpha = TRUE;
    CD(d)->inner = gtk_color_chooser_widget_new();
    GtkWidget *box = gtk_dialog_get_content_area(GTK_DIALOG(d));
    for (int i = 0; i < 4; i++)
        (i == 0   ? gtk_widget_set_margin_start
         : i == 1 ? gtk_widget_set_margin_end
         : i == 2 ? gtk_widget_set_margin_top
                  : gtk_widget_set_margin_bottom)(CD(d)->inner, 18);
    gtk_box_append(GTK_BOX(box), CD(d)->inner);
    GtkWidget *back = gtk_button_new_from_icon_name("go-previous-symbolic");
    gtk_widget_set_halign(back, GTK_ALIGN_START);
    gtk_widget_set_margin_start(back, 18);
    gtk_widget_set_margin_bottom(back, 18);
    g_object_bind_property(CD(d)->inner, "show-editor", back, "visible", G_BINDING_SYNC_CREATE);
    g_signal_connect(back, "clicked", G_CALLBACK(show_palette), d);
    gtk_box_append(GTK_BOX(box), back);
    g_signal_connect(CD(d)->inner, "notify::rgba", G_CALLBACK(dialog_color), d);
    g_signal_connect(CD(d)->inner, "color-activated", G_CALLBACK(dialog_used), d);
    gtk_color_chooser_dialog__put_rgba(d, CW(CD(d)->inner)->rgba);
    gtk_window_set_resizable(GTK_WINDOW(d), FALSE);
}
void gtk_color_chooser_dialog__class_init(GtkDialogClass *c) {
    c->response = dialog_response;
}
static void dialog_buttons(GtkWidget *w) {
    gtk_dialog_add_buttons(GTK_DIALOG(w), _("_Cancel"), GTK_RESPONSE_CANCEL, _("_Select"), GTK_RESPONSE_OK, NULL);
    gtk_dialog_set_default_response(GTK_DIALOG(w), GTK_RESPONSE_OK);
}
GtkWidget *gtk_color_chooser_dialog_new(const char *title, GtkWindow *parent) {
    GtkWidget *w = g_object_new(GTK_TYPE_COLOR_CHOOSER_DIALOG, "title", title ? title : _("Pick a Color"), "transient-for",
                                parent, "use-header-bar", TRUE, NULL);
    dialog_buttons(w);
    return w;
}

/* ---- GtkColorDialog ---- */

static void color_free(gpointer c) {
    gdk_rgba_free(c);
}
static void take_color(GtkWidget *w, GTask *t) {
    g_task_return_pointer(t, gdk_rgba_copy(CW(CD(w)->inner)->rgba), color_free);
}
void gtk_color_dialog_choose_rgba(GtkColorDialog *d, GtkWindow *parent, const GdkRGBA *from, GCancellable *c,
                                  GAsyncReadyCallback f, gpointer data) {
    GtkWidget *w = gtk_color_chooser_dialog_new(GTK_COLOR_DIALOG_P(d)->title, parent);
    gtk_color_chooser_dialog__put_use_alpha(GTK_COLOR_CHOOSER_DIALOG(w), GTK_COLOR_DIALOG_P(d)->with_alpha);
    if (from)
        dialog_set(GTK_COLOR_CHOOSER(w), from);
    kg_ask(d, w, parent, GTK_COLOR_DIALOG_P(d)->modal, c, f, data, take_color);
}
GdkRGBA *gtk_color_dialog_choose_rgba_finish(GtkColorDialog *d, GAsyncResult *r, GError **error) {
    return g_task_propagate_pointer(G_TASK(r), error);
}

/* ---- Buttons that show a color and ask for another ---- */

static GtkWidget *color_button(GtkWidget *w, GtkWidget **sample, GCallback clicked) {
    GtkWidget *b = gtk_button_new();
    *sample = swatch_new(&(GdkRGBA) {0, 0, 0, 1}, FALSE);
    gtk_widget_set_can_target(*sample, FALSE);
    gtk_widget_set_focusable(*sample, FALSE);
    /* As large as the word, in the language of the user */
    GtkWidget *word = g_object_ref_sink(gtk_label_new(_("Black")));
    gtk_widget_set_size_request(*sample, kg_measure(word, ACROSS, -1, TRUE), kg_measure(word, DOWN, -1, TRUE));
    g_object_unref(word);
    gtk_widget_add_css_class(b, "color");
    gtk_button_set_child(GTK_BUTTON(b), *sample);
    gtk_widget_set_parent(b, w);
    g_signal_connect(b, "clicked", clicked, w);
    return b;
}
static GtkWindow *window_of(gpointer w) {
    GtkRoot *r = gtk_widget_get_root(w);
    return GTK_IS_WINDOW(r) ? GTK_WINDOW(r) : NULL;
}
static void button_class(GtkWidgetClass *c) {
    gtk_widget_class_set_layout_manager_type(c, GTK_TYPE_BIN_LAYOUT);
    gtk_widget_class_set_css_name(c, "colorbutton");
    gtk_widget_class_set_activate_signal_from_name(c, "activate");
}

#define DB(b) GTK_COLOR_DIALOG_BUTTON_P(b)
static void button_got(GObject *d, GAsyncResult *r, gpointer data) {
    GdkRGBA *c = gtk_color_dialog_choose_rgba_finish(GTK_COLOR_DIALOG(d), r, NULL);
    if (c)
        gtk_color_dialog_button_set_rgba(data, c);
    g_clear_pointer(&c, gdk_rgba_free);
    g_object_unref(data);
}
static void button_asks(GtkWidget *w, GtkColorDialogButton *b) {
    if (DB(b)->dialog)
        gtk_color_dialog_choose_rgba(DB(b)->dialog, window_of(b), DB(b)->rgba, NULL, button_got, g_object_ref(b));
}
void gtk_color_dialog_button__changed(GtkColorDialogButton *b, int prop) {
    if (prop == P_GTK_COLOR_DIALOG_BUTTON_RGBA)
        g_object_set(DB(b)->sample, "rgba", DB(b)->rgba, NULL);
    else
        gtk_widget_set_sensitive(DB(b)->button, DB(b)->dialog != NULL);
}
static void button_activate(GtkColorDialogButton *b) {
    gtk_widget_activate(DB(b)->button);
}
static void button_dispose(GObject *o) {
    g_clear_pointer(&DB(o)->button, gtk_widget_unparent);
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->dispose(o);
}
void gtk_color_dialog_button__class_init(GtkColorDialogButtonClass *c) {
    G_OBJECT_CLASS(c)->dispose = button_dispose;
    button_class(GTK_WIDGET_CLASS(c));
    g_signal_override_class_handler("activate", G_TYPE_FROM_CLASS(c), G_CALLBACK(button_activate));
}
void gtk_color_dialog_button__init(GtkColorDialogButton *b) {
    DB(b)->button = color_button(GTK_WIDGET(b), &DB(b)->sample, G_CALLBACK(button_asks));
    DB(b)->rgba = gdk_rgba_copy(&(GdkRGBA) {0, 0, 0, 1});
}

#define CB(b) GTK_COLOR_BUTTON_P(b)
static void old_response(GtkDialog *d, int id, GtkColorButton *b) {
    if (id == GTK_RESPONSE_OK) {
        GdkRGBA c;
        dialog_get(GTK_COLOR_CHOOSER(d), &c);
        gtk_color_button__put_rgba(b, &c);
        g_signal_emit_by_name(b, "color-set");
    }
    gtk_window_destroy(GTK_WINDOW(d));
}
static void old_asks(GtkWidget *w, GtkColorButton *b) {
    GtkWidget *d = gtk_color_chooser_dialog_new(CB(b)->title, window_of(b));
    gtk_window_set_modal(GTK_WINDOW(d), CB(b)->modal);
    g_object_set(d, "use-alpha", CB(b)->use_alpha, "rgba", CB(b)->rgba, "show-editor", CB(b)->show_editor, NULL);
    g_signal_connect_object(d, "response", G_CALLBACK(old_response), b, 0);
    gtk_window_present(GTK_WINDOW(d));
}
static void old_get(GtkColorChooser *b, GdkRGBA *to) {
    *to = *CB(b)->rgba;
}
static void old_set(GtkColorChooser *b, const GdkRGBA *from) {
    gtk_color_button__put_rgba(GTK_COLOR_BUTTON(b), (GdkRGBA *) from);
}
void gtk_color_button__color_chooser(GtkColorChooserInterface *f) {
    f->get_rgba = old_get;
    f->set_rgba = old_set;
}
void gtk_color_button__changed(GtkColorButton *b, int prop) {
    if (prop == P_GTK_COLOR_BUTTON_RGBA)
        g_object_set(CB(b)->sample, "rgba", CB(b)->rgba, NULL);
}
static void old_activate(GtkColorButton *b) {
    gtk_widget_activate(CB(b)->button);
}
static void old_dispose(GObject *o) {
    g_clear_pointer(&CB(o)->button, gtk_widget_unparent);
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->dispose(o);
}
void gtk_color_button__class_init(GtkWidgetClass *c) {
    G_OBJECT_CLASS(c)->dispose = old_dispose;
    button_class(GTK_WIDGET_CLASS(c));
    g_signal_override_class_handler("activate", G_TYPE_FROM_CLASS(c), G_CALLBACK(old_activate));
}
void gtk_color_button__init(GtkColorButton *b) {
    CB(b)->modal = TRUE;
    CB(b)->button = color_button(GTK_WIDGET(b), &CB(b)->sample, G_CALLBACK(old_asks));
    CB(b)->rgba = gdk_rgba_copy(&(GdkRGBA) {0, 0, 0, 1});
}
GtkWidget *gtk_color_button_new_with_rgba(const GdkRGBA *c) {
    return g_object_new(GTK_TYPE_COLOR_BUTTON, "rgba", c, NULL);
}
