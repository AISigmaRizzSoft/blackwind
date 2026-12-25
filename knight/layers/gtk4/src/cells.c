/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Cells: what draws one value in a list or tree, and what places several next to
 * each other. */
#include "cells.h"
#include <gobject/gvaluecollector.h>
#include <math.h>
#include <string.h>

G_GNUC_BEGIN_IGNORE_DEPRECATIONS

#define R(c) GTK_CELL_RENDERER_P(c)
#define A(a) GTK_CELL_AREA_P(a)

/* ---- GtkCellEditable ---- */

void gtk_cell_editable_editing_done(GtkCellEditable *e) {
    g_signal_emit_by_name(e, "editing-done");
}
void gtk_cell_editable_remove_widget(GtkCellEditable *e) {
    g_signal_emit_by_name(e, "remove-widget");
}
void gtk_cell_editable_start_editing(GtkCellEditable *e, GdkEvent *event) {
    GTK_CELL_EDITABLE_GET_IFACE(e)->start_editing(e, event);
}

/* It ends once, however that comes about. */
static void end_edit(GtkCellEditable *e, gboolean canceled) {
    if (g_object_get_data(G_OBJECT(e), "kg-ended"))
        return;
    g_object_set_data(G_OBJECT(e), "kg-ended", GINT_TO_POINTER(1));
    g_object_ref(e);
    if (canceled)
        g_object_set(e, "editing-canceled", TRUE, NULL);
    gtk_cell_editable_editing_done(e);
    gtk_cell_editable_remove_widget(e);
    g_object_unref(e);
}
static void edit_used(GtkCellEditable *e) {
    end_edit(e, FALSE);
}
static gboolean end_later(gpointer e) {
    if (gtk_widget_get_parent(e) && !(gtk_widget_get_state_flags(e) & GTK_STATE_FLAG_FOCUS_WITHIN))
        end_edit(e, FALSE);
    return G_SOURCE_REMOVE;
}
static void edit_left(GtkEventControllerFocus *c, GtkCellEditable *e) {
    g_idle_add_full(G_PRIORITY_HIGH_IDLE, end_later, g_object_ref(e), g_object_unref);
}
static gboolean edit_key(GtkEventControllerKey *k, guint key, guint code, GdkModifierType m, GtkCellEditable *e) {
    if (key == GDK_KEY_Escape) {
        end_edit(e, TRUE);
        return TRUE;
    }
    if (key == GDK_KEY_Up || key == GDK_KEY_Down) {
        if (GTK_IS_SPIN_BUTTON(e) || GTK_IS_COMBO_BOX(e))
            return FALSE;
        end_edit(e, FALSE);
        return TRUE;
    }
    return FALSE;
}
static void edit_start(GtkCellEditable *e, GdkEvent *event) {
    GtkEventController *k = gtk_event_controller_key_new(), *f = gtk_event_controller_focus_new();
    gtk_event_controller_set_propagation_phase(k, GTK_PHASE_CAPTURE);
    g_signal_connect(k, "key-pressed", G_CALLBACK(edit_key), e);
    gtk_widget_add_controller(GTK_WIDGET(e), k);
    g_signal_connect(f, "leave", G_CALLBACK(edit_left), e);
    gtk_widget_add_controller(GTK_WIDGET(e), f);
    if (GTK_IS_ENTRY(e) || GTK_IS_SPIN_BUTTON(e))
        g_signal_connect(e, "activate", G_CALLBACK(edit_used), NULL);
}
void gtk_entry__cell_editable(GtkCellEditableIface *f) {
    f->start_editing = edit_start;
}
void gtk_spin_button__cell_editable(GtkCellEditableIface *f) {
    f->start_editing = edit_start;
}
void gtk_combo_box__cell_editable(GtkCellEditableIface *f) {
    f->start_editing = edit_start;
}

/* ---- GtkCellRenderer ---- */

void gtk_cell_renderer__init(GtkCellRenderer *r) {
    R(r)->xalign = R(r)->yalign = 0.5;
    R(r)->width = R(r)->height = -1;
    R(r)->visible = R(r)->sensitive = TRUE;
}
void gtk_cell_renderer__changed(GtkCellRenderer *r, int prop) {
    GdkRGBA c;
    switch (prop) {
    case P_GTK_CELL_RENDERER_CELL_BACKGROUND:
        if (R(r)->cell_background && gdk_rgba_parse(&c, R(r)->cell_background))
            gtk_cell_renderer__put_cell_background_rgba(r, &c);
        else if (R(r)->cell_background)
            g_warning("Don't know color '%s'", R(r)->cell_background);
        else
            gtk_cell_renderer__put_cell_background_rgba(r, NULL);
        break;
    case P_GTK_CELL_RENDERER_CELL_BACKGROUND_RGBA:
        gtk_cell_renderer__put_cell_background_set(r, R(r)->cell_background_rgba != NULL);
        break;
    }
}
void gtk_cell_renderer_set_padding(GtkCellRenderer *r, int x, int y) {
    gtk_cell_renderer__put_xpad(r, x);
    gtk_cell_renderer__put_ypad(r, y);
}
void gtk_cell_renderer_get_padding(GtkCellRenderer *r, int *x, int *y) {
    if (x)
        *x = R(r)->xpad;
    if (y)
        *y = R(r)->ypad;
}
void gtk_cell_renderer_set_alignment(GtkCellRenderer *r, float x, float y) {
    gtk_cell_renderer__put_xalign(r, x);
    gtk_cell_renderer__put_yalign(r, y);
}
void gtk_cell_renderer_get_alignment(GtkCellRenderer *r, float *x, float *y) {
    if (x)
        *x = R(r)->xalign;
    if (y)
        *y = R(r)->yalign;
}
void gtk_cell_renderer_set_fixed_size(GtkCellRenderer *r, int w, int h) {
    gtk_cell_renderer__put_width(r, w);
    gtk_cell_renderer__put_height(r, h);
}
void gtk_cell_renderer_get_fixed_size(GtkCellRenderer *r, int *w, int *h) {
    if (w)
        *w = R(r)->width;
    if (h)
        *h = R(r)->height;
}
gboolean gtk_cell_renderer_is_activatable(GtkCellRenderer *r) {
    return R(r)->visible && (R(r)->mode == GTK_CELL_RENDERER_MODE_EDITABLE || R(r)->mode == GTK_CELL_RENDERER_MODE_ACTIVATABLE);
}
GtkStateFlags gtk_cell_renderer_get_state(GtkCellRenderer *r, GtkWidget *w, GtkCellRendererState s) {
    GtkStateFlags f = w ? gtk_widget_get_state_flags(w) : 0;
    f &= ~(GTK_STATE_FLAG_FOCUSED | GTK_STATE_FLAG_PRELIGHT | GTK_STATE_FLAG_SELECTED);
    if ((r && !R(r)->sensitive) || s & GTK_CELL_RENDERER_INSENSITIVE)
        f |= GTK_STATE_FLAG_INSENSITIVE;
    if (s & GTK_CELL_RENDERER_SELECTED)
        f |= GTK_STATE_FLAG_SELECTED;
    if (s & GTK_CELL_RENDERER_PRELIT)
        f |= GTK_STATE_FLAG_PRELIGHT;
    if (s & GTK_CELL_RENDERER_FOCUSED)
        f |= GTK_STATE_FLAG_FOCUSED;
    if (s & GTK_CELL_RENDERER_EXPANDED)
        f |= GTK_STATE_FLAG_CHECKED;
    return f;
}

/* Sizes that are set count before what the class says. */
static void ask(GtkCellRenderer *r, GtkWidget *w, GtkOrientation o, int f, int *min, int *nat) {
    GtkCellRendererClass *c = GTK_CELL_RENDERER_GET_CLASS(r);
    int m = 0, n = 0, set = o == ACROSS ? R(r)->width : R(r)->height;
    if (set > -1)
        m = n = set;
    else if (o == ACROSS && f < 0)
        c->get_preferred_width(r, w, &m, &n);
    else if (o == ACROSS)
        c->get_preferred_width_for_height(r, w, f, &m, &n);
    else if (f < 0)
        c->get_preferred_height(r, w, &m, &n);
    else
        c->get_preferred_height_for_width(r, w, f, &m, &n);
    if (min)
        *min = m;
    if (nat)
        *nat = MAX(m, n);
}
void gtk_cell_renderer_get_preferred_width(GtkCellRenderer *r, GtkWidget *w, int *min, int *nat) {
    ask(r, w, ACROSS, -1, min, nat);
}
void gtk_cell_renderer_get_preferred_height(GtkCellRenderer *r, GtkWidget *w, int *min, int *nat) {
    ask(r, w, DOWN, -1, min, nat);
}
void gtk_cell_renderer_get_preferred_width_for_height(GtkCellRenderer *r, GtkWidget *w, int f, int *min, int *nat) {
    ask(r, w, ACROSS, f, min, nat);
}
void gtk_cell_renderer_get_preferred_height_for_width(GtkCellRenderer *r, GtkWidget *w, int f, int *min, int *nat) {
    ask(r, w, DOWN, f, min, nat);
}
void gtk_cell_renderer_get_preferred_size(GtkCellRenderer *r, GtkWidget *w, GtkRequisition *min, GtkRequisition *nat) {
    GtkRequisition m, n;
    ask(r, w, ACROSS, -1, &m.width, &n.width);
    ask(r, w, DOWN, m.width, &m.height, NULL);
    ask(r, w, DOWN, n.width, NULL, &n.height);
    if (min)
        *min = m;
    if (nat)
        *nat = n;
}
static GtkSizeRequestMode default_mode(GtkCellRenderer *r) {
    return GTK_SIZE_REQUEST_CONSTANT_SIZE;
}
static void zero(GtkCellRenderer *r, GtkWidget *w, int *min, int *nat) {
    *min = *nat = 0;
}
static void width_anyway(GtkCellRenderer *r, GtkWidget *w, int height, int *min, int *nat) {
    GTK_CELL_RENDERER_GET_CLASS(r)->get_preferred_width(r, w, min, nat);
}
static void height_anyway(GtkCellRenderer *r, GtkWidget *w, int width, int *min, int *nat) {
    GTK_CELL_RENDERER_GET_CLASS(r)->get_preferred_height(r, w, min, nat);
}
/* Where something of its natural size goes, by its alignment. */
static void aligned(GtkCellRenderer *r, GtkWidget *w, GtkCellRendererState s, const GdkRectangle *in, GdkRectangle *out) {
    int wide, high;
    gboolean rtl = w && gtk_widget_get_direction(w) == GTK_TEXT_DIR_RTL;
    ask(r, w, ACROSS, -1, NULL, &wide);
    wide = MIN(wide, in->width);
    ask(r, w, DOWN, wide, NULL, &high);
    high = MIN(high, in->height);
    out->x = in->x + (rtl ? 1 - R(r)->xalign : R(r)->xalign) * (in->width - wide);
    out->y = in->y + R(r)->yalign * (in->height - high);
    out->width = wide;
    out->height = high;
}
static void started(GtkCellRenderer *r, GtkCellEditable *e, const char *path) {}
static void canceled(GtkCellRenderer *r) {}
void gtk_cell_renderer__class_init(GtkCellRendererClass *c) {
    c->get_request_mode = default_mode;
    c->get_preferred_width = c->get_preferred_height = zero;
    c->get_preferred_width_for_height = width_anyway;
    c->get_preferred_height_for_width = height_anyway;
    c->get_aligned_area = aligned;
    c->editing_started = started;
    c->editing_canceled = canceled;
}

void gtk_cell_renderer_snapshot(GtkCellRenderer *r, GtkSnapshot *g, GtkWidget *w, const GdkRectangle *back,
                                const GdkRectangle *cell, GtkCellRendererState s) {
    GtkCellRendererClass *c = GTK_CELL_RENDERER_GET_CLASS(r);
    if (R(r)->cell_background_set && R(r)->cell_background_rgba && !(s & GTK_CELL_RENDERER_SELECTED))
        gtk_snapshot_append_color(g, R(r)->cell_background_rgba,
                                  &GRAPHENE_RECT_INIT(back->x, back->y, back->width, back->height));
    if (!c->snapshot || cell->width <= 0 || cell->height <= 0)
        return;
    gboolean faint = !R(r)->sensitive || s & GTK_CELL_RENDERER_INSENSITIVE;
    gtk_snapshot_push_clip(g, &GRAPHENE_RECT_INIT(back->x, back->y, back->width, back->height));
    if (faint)
        gtk_snapshot_push_opacity(g, 0.5);
    c->snapshot(r, g, w, back, cell, s);
    if (faint)
        gtk_snapshot_pop(g);
    gtk_snapshot_pop(g);
}
gboolean gtk_cell_renderer_activate(GtkCellRenderer *r, GdkEvent *e, GtkWidget *w, const char *path,
                                    const GdkRectangle *back, const GdkRectangle *cell, GtkCellRendererState s) {
    GtkCellRendererClass *c = GTK_CELL_RENDERER_GET_CLASS(r);
    return R(r)->mode == GTK_CELL_RENDERER_MODE_ACTIVATABLE && c->activate && c->activate(r, e, w, path, back, cell, s);
}
GtkCellEditable *gtk_cell_renderer_start_editing(GtkCellRenderer *r, GdkEvent *e, GtkWidget *w, const char *path,
                                                 const GdkRectangle *back, const GdkRectangle *cell,
                                                 GtkCellRendererState s) {
    GtkCellRendererClass *c = GTK_CELL_RENDERER_GET_CLASS(r);
    if (R(r)->mode != GTK_CELL_RENDERER_MODE_EDITABLE || !c->start_editing)
        return NULL;
    GtkCellEditable *edit = c->start_editing(r, e, w, path, back, cell, s);
    if (edit) {
        g_signal_emit_by_name(r, "editing-started", edit, path);
        gtk_cell_renderer__put_editing(r, TRUE);
    }
    return edit;
}
void gtk_cell_renderer_stop_editing(GtkCellRenderer *r, gboolean canceled) {
    if (R(r)->editing) {
        gtk_cell_renderer__put_editing(r, FALSE);
        if (canceled)
            g_signal_emit_by_name(r, "editing-canceled");
    }
}

/* ---- GtkCellRendererText ---- */

#define T(c) GTK_CELL_RENDERER_TEXT_P(c)

void gtk_cell_renderer_text__init(GtkCellRendererText *r) {
    GtkCellRendererTextFields *f = T(r);
    f->weight = 400;
    f->scale = 1;
    f->stretch = PANGO_STRETCH_NORMAL;
    f->width_chars = f->max_width_chars = f->wrap_width = -1;
    f->wrap_mode = PANGO_WRAP_CHAR;
    f->font_desc = pango_font_description_new();
    gtk_cell_renderer_set_alignment(GTK_CELL_RENDERER(r), 0, 0.5);
    gtk_cell_renderer_set_padding(GTK_CELL_RENDERER(r), 2, 2);
}
/* Font parts are kept apart, as each can be on or off. */
static void font_parts(GtkCellRendererText *r, const PangoFontDescription *d) {
    PangoFontMask m = d ? pango_font_description_get_set_fields(d) : 0;
    if (m & PANGO_FONT_MASK_FAMILY)
        gtk_cell_renderer_text__put_family(r, pango_font_description_get_family(d));
    if (m & PANGO_FONT_MASK_STYLE)
        gtk_cell_renderer_text__put_style(r, pango_font_description_get_style(d));
    if (m & PANGO_FONT_MASK_VARIANT)
        gtk_cell_renderer_text__put_variant(r, pango_font_description_get_variant(d));
    if (m & PANGO_FONT_MASK_WEIGHT)
        gtk_cell_renderer_text__put_weight(r, pango_font_description_get_weight(d));
    if (m & PANGO_FONT_MASK_STRETCH)
        gtk_cell_renderer_text__put_stretch(r, pango_font_description_get_stretch(d));
    if (m & PANGO_FONT_MASK_SIZE)
        gtk_cell_renderer_text__put_size(r, pango_font_description_get_size(d));
    gtk_cell_renderer_text__put_family_set(r, m & PANGO_FONT_MASK_FAMILY);
    gtk_cell_renderer_text__put_style_set(r, m & PANGO_FONT_MASK_STYLE);
    gtk_cell_renderer_text__put_variant_set(r, m & PANGO_FONT_MASK_VARIANT);
    gtk_cell_renderer_text__put_weight_set(r, m & PANGO_FONT_MASK_WEIGHT);
    gtk_cell_renderer_text__put_stretch_set(r, m & PANGO_FONT_MASK_STRETCH);
    gtk_cell_renderer_text__put_size_set(r, m & PANGO_FONT_MASK_SIZE);
}
void gtk_cell_renderer_text__changed(GtkCellRendererText *r, int prop) {
    GtkCellRendererTextFields *f = T(r);
    GdkRGBA c;
    switch (prop) {
#define SETS(NAME, name)                                                                                               \
    case P_GTK_CELL_RENDERER_TEXT_##NAME:                                                                              \
        gtk_cell_renderer_text__put_##name##_set(r, TRUE);                                                             \
        break;
        SETS(ALIGNMENT, align)
        SETS(ELLIPSIZE, ellipsize)
        SETS(FAMILY, family)
        SETS(LANGUAGE, language)
        SETS(RISE, rise)
        SETS(SCALE, scale)
        SETS(STRETCH, stretch)
        SETS(STRIKETHROUGH, strikethrough)
        SETS(STYLE, style)
        SETS(UNDERLINE, underline)
        SETS(VARIANT, variant)
        SETS(WEIGHT, weight)
#define COLOR(NAME, name)                                                                                              \
    case P_GTK_CELL_RENDERER_TEXT_##NAME:                                                                              \
        if (f->name && gdk_rgba_parse(&c, f->name))                                                                    \
            gtk_cell_renderer_text__put_##name##_rgba(r, &c);                                                          \
        else if (f->name)                                                                                              \
            g_warning("Don't know color '%s'", f->name);                                                               \
        else                                                                                                           \
            gtk_cell_renderer_text__put_##name##_rgba(r, NULL);                                                        \
        break;                                                                                                         \
    case P_GTK_CELL_RENDERER_TEXT_##NAME##_RGBA:                                                                       \
        gtk_cell_renderer_text__put_##name##_set(r, f->name##_rgba != NULL);                                           \
        break;
        COLOR(FOREGROUND, foreground)
        COLOR(BACKGROUND, background)
    case P_GTK_CELL_RENDERER_TEXT_SIZE:
        f->size_points = f->size / (double) PANGO_SCALE;
        gtk_cell_renderer_text__put_size_set(r, TRUE);
        break;
    case P_GTK_CELL_RENDERER_TEXT_SIZE_POINTS:
        gtk_cell_renderer_text__put_size(r, f->size_points * PANGO_SCALE);
        break;
    case P_GTK_CELL_RENDERER_TEXT_FONT: {
        PangoFontDescription *d = f->font ? pango_font_description_from_string(f->font) : NULL;
        font_parts(r, d);
        g_clear_pointer(&d, pango_font_description_free);
        break;
    }
    case P_GTK_CELL_RENDERER_TEXT_FONT_DESC:
        font_parts(r, f->font_desc);
        break;
    case P_GTK_CELL_RENDERER_TEXT_TEXT:
        if (f->marked) {
            f->marked = FALSE;
            g_clear_pointer(&f->attributes, pango_attr_list_unref);
        }
        break;
    case P_GTK_CELL_RENDERER_TEXT_MARKUP: {
        PangoAttrList *l = NULL;
        char *text = NULL;
        GError *error = NULL;
        if (f->markup && !pango_parse_markup(f->markup, -1, 0, &l, &text, NULL, &error)) {
            g_warning("Failed to set text '%s' from markup due to error parsing markup: %s", f->markup, error->message);
            g_error_free(error);
            break;
        }
        gtk_cell_renderer_text__put_text(r, text);
        gtk_cell_renderer_text__put_attributes(r, l);
        f->marked = l != NULL;
        g_clear_pointer(&l, pango_attr_list_unref);
        g_free(text);
        break;
    }
    case P_GTK_CELL_RENDERER_TEXT_EDITABLE:
        g_object_set(r, "mode", f->editable ? GTK_CELL_RENDERER_MODE_EDITABLE : GTK_CELL_RENDERER_MODE_INERT, NULL);
        gtk_cell_renderer_text__put_editable_set(r, TRUE);
        break;
    }
}
void gtk_cell_renderer_text_set_fixed_height_from_font(GtkCellRendererText *r, int rows) {
    T(r)->rows = rows;
}

static PangoLayout *text_layout(GtkCellRendererText *r, GtkWidget *w, GtkCellRendererState s) {
    GtkCellRendererTextFields *f = T(r);
    gboolean hint = f->placeholder_text && !(f->text && *f->text);
    PangoLayout *l = gtk_widget_create_pango_layout(w, hint ? f->placeholder_text : f->text ? f->text : "");
    PangoAttrList *a = f->attributes && !hint ? pango_attr_list_copy(f->attributes) : pango_attr_list_new();
    pango_layout_set_single_paragraph_mode(l, f->single_paragraph_mode);
/* Under what markup says */
#define PUT(attribute) pango_attr_list_insert_before(a, attribute)
    if (f->family_set && f->family)
        PUT(pango_attr_family_new(f->family));
    if (f->style_set)
        PUT(pango_attr_style_new(f->style));
    if (f->variant_set)
        PUT(pango_attr_variant_new(f->variant));
    if (f->weight_set)
        PUT(pango_attr_weight_new(f->weight));
    if (f->stretch_set)
        PUT(pango_attr_stretch_new(f->stretch));
    if (f->size_set && f->size > 0)
        PUT(pango_attr_size_new(f->size));
    if (f->scale_set && f->scale != 1)
        PUT(pango_attr_scale_new(f->scale));
    if (f->rise_set)
        PUT(pango_attr_rise_new(f->rise));
    if (f->language_set && f->language)
        PUT(pango_attr_language_new(pango_language_from_string(f->language)));
    if (f->strikethrough_set)
        PUT(pango_attr_strikethrough_new(f->strikethrough));
    if (f->underline_set)
        PUT(pango_attr_underline_new(f->underline));
    if (f->foreground_set && f->foreground_rgba && !(s & GTK_CELL_RENDERER_SELECTED)) {
        GdkRGBA c = *f->foreground_rgba;
        PUT(pango_attr_foreground_alpha_new(CLAMP(c.alpha, 0, 1) * 65535));
        PUT(pango_attr_foreground_new(c.red * 65535, c.green * 65535, c.blue * 65535));
    } else if (hint)
        PUT(pango_attr_foreground_alpha_new(35000));
    pango_layout_set_attributes(l, a);
    pango_attr_list_unref(a);
    if (f->align_set)
        pango_layout_set_alignment(l, f->alignment);
    else if (f->wrap_width > 0) {
        float x = R(r)->xalign;
        pango_layout_set_alignment(l, x < 0.33 ? PANGO_ALIGN_LEFT : x < 0.67 ? PANGO_ALIGN_CENTER : PANGO_ALIGN_RIGHT);
    }
    if (f->wrap_width > 0)
        pango_layout_set_wrap(l, f->wrap_mode);
    if (f->ellipsize_set)
        pango_layout_set_ellipsize(l, f->ellipsize);
    return l;
}
static int char_width(GtkWidget *w) {
    PangoFontMetrics *m = pango_context_get_metrics(gtk_widget_get_pango_context(w), NULL, NULL);
    int c = MAX(pango_font_metrics_get_approximate_char_width(m), pango_font_metrics_get_approximate_digit_width(m));
    pango_font_metrics_unref(m);
    return c;
}
static int row_height(GtkWidget *w, int rows) {
    PangoFontMetrics *m = pango_context_get_metrics(gtk_widget_get_pango_context(w), NULL, NULL);
    int h = pango_font_metrics_get_height(m);
    pango_font_metrics_unref(m);
    return PANGO_PIXELS_CEIL(h) * rows;
}
static GtkSizeRequestMode text_mode(GtkCellRenderer *r) {
    return T(r)->wrap_width > 0 ? GTK_SIZE_REQUEST_HEIGHT_FOR_WIDTH : GTK_SIZE_REQUEST_CONSTANT_SIZE;
}
static void text_width(GtkCellRenderer *r, GtkWidget *w, int *min, int *nat) {
    GtkCellRendererTextFields *f = T(r);
    PangoLayout *l = text_layout(GTK_CELL_RENDERER_TEXT(r), w, 0);
    int width, c = char_width(w), m, n;
    pango_layout_set_ellipsize(l, PANGO_ELLIPSIZE_NONE);
    pango_layout_set_width(l, -1);
    pango_layout_get_size(l, &width, NULL);
    m = n = width;
    if (f->ellipsize_set && f->ellipsize)
        m = MIN(width, c * MAX(f->width_chars, 3));
    else if (f->wrap_width > 0) {
        n = MIN(n, f->wrap_width * PANGO_SCALE);
        m = MIN(n, f->wrap_mode == PANGO_WRAP_CHAR ? 3 * c : n);
    }
    if (f->max_width_chars >= 0) {
        n = MIN(n, c * f->max_width_chars);
        if (f->ellipsize_set && f->ellipsize)
            m = MIN(m, n);
    }
    if (f->width_chars > 0) {
        m = MAX(m, c * f->width_chars);
        n = MAX(n, m);
    }
    *min = PANGO_PIXELS_CEIL(m) + 2 * R(r)->xpad;
    *nat = PANGO_PIXELS_CEIL(MAX(m, n)) + 2 * R(r)->xpad;
    g_object_unref(l);
}
static void text_height_for(GtkCellRenderer *r, GtkWidget *w, int width, int *min, int *nat) {
    int h;
    if (T(r)->rows > 0) {
        h = row_height(w, T(r)->rows);
    } else {
        PangoLayout *l = text_layout(GTK_CELL_RENDERER_TEXT(r), w, 0);
        if (width >= 0 && T(r)->wrap_width > 0)
            pango_layout_set_width(l, MAX(width - 2 * (int) R(r)->xpad, 0) * PANGO_SCALE);
        pango_layout_get_pixel_size(l, NULL, &h);
        g_object_unref(l);
    }
    *min = *nat = h + 2 * R(r)->ypad;
}
static void text_height(GtkCellRenderer *r, GtkWidget *w, int *min, int *nat) {
    int m, n;
    text_width(r, w, &m, &n);
    text_height_for(r, w, n, min, nat);
}
static void text_snapshot(GtkCellRenderer *r, GtkSnapshot *g, GtkWidget *w, const GdkRectangle *back,
                          const GdkRectangle *cell, GtkCellRendererState s) {
    GtkCellRendererTextFields *f = T(r);
    PangoLayout *l = text_layout(GTK_CELL_RENDERER_TEXT(r), w, s);
    int in = cell->width - 2 * R(r)->xpad, wide, high;
    gboolean rtl = gtk_widget_get_direction(w) == GTK_TEXT_DIR_RTL;
    PangoRectangle p;
    if (in <= 0) {
        g_object_unref(l);
        return;
    }
    if (f->wrap_width > 0 || (f->ellipsize_set && f->ellipsize) || f->align_set) {
        pango_layout_get_pixel_size(l, &wide, NULL);
        if (wide > in || f->align_set || f->wrap_width > 0)
            pango_layout_set_width(l, in * PANGO_SCALE);
    }
    pango_layout_get_pixel_extents(l, NULL, &p);
    wide = p.width, high = p.height;
    float x = rtl ? 1 - R(r)->xalign : R(r)->xalign, y = R(r)->yalign;
    int dx = pango_layout_get_width(l) >= 0 ? 0 : MAX(0, (int) (x * (in - wide)));
    int dy = MAX(0, (int) (y * (cell->height - 2 * (int) R(r)->ypad - high)));
    if (f->background_set && f->background_rgba && !(s & GTK_CELL_RENDERER_SELECTED))
        gtk_snapshot_append_color(g, f->background_rgba,
                                  &GRAPHENE_RECT_INIT(back->x, back->y, back->width, back->height));
    GdkRGBA c;
    gtk_widget_get_color(w, &c);
    gtk_snapshot_save(g);
    gtk_snapshot_translate(g, &GRAPHENE_POINT_INIT(cell->x + (int) R(r)->xpad + dx - (dx ? p.x : 0),
                                                   cell->y + (int) R(r)->ypad + dy));
    gtk_snapshot_append_layout(g, l, &c);
    gtk_snapshot_restore(g);
    g_object_unref(l);
}

/* What the editor says is given to whoever listens to the cell. */
typedef struct {
    GtkCellRenderer *cell;
    char *path;
} Edit;
static void edit_free(gpointer data, GClosure *c) {
    Edit *e = data;
    g_object_unref(e->cell);
    g_free(e->path);
    g_free(e);
}
static void text_done(GtkCellEditable *w, Edit *e) {
    gboolean canceled = FALSE;
    g_object_get(w, "editing-canceled", &canceled, NULL);
    gtk_cell_renderer_stop_editing(e->cell, canceled);
    if (!canceled)
        g_signal_emit_by_name(e->cell, "edited", e->path, gtk_editable_get_text(GTK_EDITABLE(w)));
}
static GtkCellEditable *edit_with(GtkCellRenderer *r, const char *path, gpointer w, GCallback done) {
    Edit *e = g_new0(Edit, 1);
    e->cell = g_object_ref(r);
    e->path = g_strdup(path);
    g_signal_connect_data(w, "editing-done", done, e, edit_free, 0);
    gtk_widget_add_css_class(w, "cell-editor");
    return GTK_CELL_EDITABLE(w);
}
static GtkCellEditable *text_edit(GtkCellRenderer *r, GdkEvent *event, GtkWidget *w, const char *path,
                                  const GdkRectangle *back, const GdkRectangle *cell, GtkCellRendererState s) {
    if (!T(r)->editable)
        return NULL;
    GtkWidget *e = gtk_entry_new();
    gtk_editable_set_width_chars(GTK_EDITABLE(e), 1);
    gtk_editable_set_text(GTK_EDITABLE(e), T(r)->text ? T(r)->text : "");
    gtk_entry_set_alignment(GTK_ENTRY(e), R(r)->xalign);
    gtk_editable_select_region(GTK_EDITABLE(e), 0, -1);
    return edit_with(r, path, e, G_CALLBACK(text_done));
}
void gtk_cell_renderer_text__class_init(GtkCellRendererTextClass *k) {
    GtkCellRendererClass *c = GTK_CELL_RENDERER_CLASS(k);
    c->get_request_mode = text_mode;
    c->get_preferred_width = text_width;
    c->get_preferred_height = text_height;
    c->get_preferred_height_for_width = text_height_for;
    c->snapshot = text_snapshot;
    c->start_editing = text_edit;
}

/* ---- GtkCellRendererSpin ---- */

static void spin_done(GtkCellEditable *w, Edit *e) {
    text_done(w, e);
}
static GtkCellEditable *spin_edit(GtkCellRenderer *r, GdkEvent *event, GtkWidget *w, const char *path,
                                  const GdkRectangle *back, const GdkRectangle *cell, GtkCellRendererState s) {
    GtkCellRendererSpinFields *f = GTK_CELL_RENDERER_SPIN_P(r);
    if (!T(r)->editable || !f->adjustment)
        return NULL;
    GtkWidget *e = gtk_spin_button_new(f->adjustment, f->climb_rate, f->digits);
    if (T(r)->text)
        gtk_spin_button_set_value(GTK_SPIN_BUTTON(e), g_strtod(T(r)->text, NULL));
    return edit_with(r, path, e, G_CALLBACK(spin_done));
}
void gtk_cell_renderer_spin__class_init(GtkCellRendererTextClass *k) {
    GTK_CELL_RENDERER_CLASS(k)->start_editing = spin_edit;
}

/* ---- GtkCellRendererCombo ---- */

static void combo_changed(GtkComboBox *w, Edit *e) {
    GtkTreeIter i;
    if (gtk_combo_box_get_active_iter(w, &i))
        g_signal_emit_by_name(e->cell, "changed", e->path, &i);
}
static void combo_done(GtkCellEditable *w, Edit *e) {
    GtkCellRendererComboFields *f = GTK_CELL_RENDERER_COMBO_P(e->cell);
    GtkComboBox *b = GTK_COMBO_BOX(w);
    gboolean canceled = FALSE;
    char *text = NULL;
    GtkTreeIter i;
    g_object_get(w, "editing-canceled", &canceled, NULL);
    gtk_cell_renderer_stop_editing(e->cell, canceled);
    if (canceled)
        return;
    if (gtk_combo_box_get_has_entry(b))
        text = g_strdup(gtk_editable_get_text(GTK_EDITABLE(gtk_combo_box_get_child(b))));
    else if (gtk_combo_box_get_active_iter(b, &i) && f->text_column >= 0)
        gtk_tree_model_get(f->model, &i, f->text_column, &text, -1);
    g_signal_emit_by_name(e->cell, "edited", e->path, text);
    g_free(text);
}
static GtkCellEditable *combo_edit(GtkCellRenderer *r, GdkEvent *event, GtkWidget *w, const char *path,
                                   const GdkRectangle *back, const GdkRectangle *cell, GtkCellRendererState s) {
    GtkCellRendererComboFields *f = GTK_CELL_RENDERER_COMBO_P(r);
    GtkTreeIter i;
    if (!T(r)->editable || f->text_column < 0)
        return NULL;
    GtkWidget *b = g_object_new(GTK_TYPE_COMBO_BOX, "has-entry", f->has_entry, NULL);
    GtkComboBox *c = GTK_COMBO_BOX(b);
    gtk_combo_box_set_model(c, f->model);
    if (f->has_entry) {
        gtk_combo_box_set_entry_text_column(c, f->text_column);
        gtk_editable_set_text(GTK_EDITABLE(gtk_combo_box_get_child(c)), T(r)->text ? T(r)->text : "");
    } else {
        GtkCellRenderer *t = gtk_cell_renderer_text_new();
        gtk_cell_layout_pack_start(GTK_CELL_LAYOUT(b), t, TRUE);
        gtk_cell_layout_set_attributes(GTK_CELL_LAYOUT(b), t, "text", f->text_column, NULL);
    }
    if (f->model && gtk_tree_model_get_iter_first(f->model, &i))
        do {
            char *t = NULL;
            gtk_tree_model_get(f->model, &i, f->text_column, &t, -1);
            gboolean same = t && !g_strcmp0(t, T(r)->text);
            g_free(t);
            if (same) {
                gtk_combo_box_set_active_iter(c, &i);
                break;
            }
        } while (gtk_tree_model_iter_next(f->model, &i));
    Edit *e = g_new0(Edit, 1);
    e->cell = g_object_ref(r);
    e->path = g_strdup(path);
    g_signal_connect_data(b, "changed", G_CALLBACK(combo_changed), e, edit_free, 0);
    return edit_with(r, path, b, G_CALLBACK(combo_done));
}
void gtk_cell_renderer_combo__init(GtkCellRendererCombo *r) {
    GTK_CELL_RENDERER_COMBO_P(r)->text_column = -1;
    GTK_CELL_RENDERER_COMBO_P(r)->has_entry = TRUE;
}
void gtk_cell_renderer_combo__class_init(GtkCellRendererTextClass *k) {
    GTK_CELL_RENDERER_CLASS(k)->start_editing = combo_edit;
}

/* ---- GtkCellRendererAccel ---- */

/* A label that waits for keys. */
typedef struct {
    GtkWidget w;
    gboolean canceled;
} KgKeys;
typedef struct {
    GtkWidgetClass c;
} KgKeysClass;
static void keys_editable(GtkCellEditableIface *f) {
    f->start_editing = edit_start;
}
static GType kg_keys_get_type(void);
G_DEFINE_TYPE_WITH_CODE(KgKeys, kg_keys, GTK_TYPE_WIDGET, G_IMPLEMENT_INTERFACE(GTK_TYPE_CELL_EDITABLE, keys_editable))
static void keys_get(GObject *o, guint id, GValue *v, GParamSpec *p) {
    g_value_set_boolean(v, ((KgKeys *) o)->canceled);
}
static void keys_set(GObject *o, guint id, const GValue *v, GParamSpec *p) {
    ((KgKeys *) o)->canceled = g_value_get_boolean(v);
}
static void keys_dispose(GObject *o) {
    kg_unparent_all(GTK_WIDGET(o));
    G_OBJECT_CLASS(kg_keys_parent_class)->dispose(o);
}
static void kg_keys_class_init(KgKeysClass *c) {
    G_OBJECT_CLASS(c)->get_property = keys_get;
    G_OBJECT_CLASS(c)->set_property = keys_set;
    G_OBJECT_CLASS(c)->dispose = keys_dispose;
    g_object_class_override_property(G_OBJECT_CLASS(c), 1, "editing-canceled");
    gtk_widget_class_set_layout_manager_type(GTK_WIDGET_CLASS(c), GTK_TYPE_BIN_LAYOUT);
    gtk_widget_class_set_css_name(GTK_WIDGET_CLASS(c), "accel");
}
static void kg_keys_init(KgKeys *k) {
    gtk_widget_set_focusable(GTK_WIDGET(k), TRUE);
    gtk_widget_set_parent(gtk_label_new(g_dgettext("gtk40", "New accelerator…")), GTK_WIDGET(k));
}
static gboolean accel_key(GtkEventControllerKey *c, guint key, guint code, GdkModifierType m, Edit *e) {
    KgKeys *w = (KgKeys *) gtk_event_controller_get_widget(GTK_EVENT_CONTROLLER(c));
    GdkEvent *event = gtk_event_controller_get_current_event(GTK_EVENT_CONTROLLER(c));
    gboolean other = GTK_CELL_RENDERER_ACCEL_P(e->cell)->accel_mode == GTK_CELL_RENDERER_ACCEL_MODE_OTHER;
    if (event && gdk_key_event_is_modifier(event))
        return TRUE;
    m &= gtk_accelerator_get_default_mod_mask();
    key = gdk_keyval_to_lower(key);
    GtkCellRenderer *r = g_object_ref(e->cell);
    char *path = g_strdup(e->path);
    gboolean clear = !m && key == GDK_KEY_BackSpace, stop = !m && key == GDK_KEY_Escape;
    if (!clear && !stop && !other && !gtk_accelerator_valid(key, m)) {
        g_free(path);
        g_object_unref(r);
        return TRUE;
    }
    end_edit(GTK_CELL_EDITABLE(w), stop);
    gtk_cell_renderer_stop_editing(r, stop);
    if (clear)
        g_signal_emit_by_name(r, "accel-cleared", path);
    else if (!stop)
        g_signal_emit_by_name(r, "accel-edited", path, key, m, code);
    g_free(path);
    g_object_unref(r);
    return TRUE;
}
static GtkCellEditable *accel_edit(GtkCellRenderer *r, GdkEvent *event, GtkWidget *w, const char *path,
                                   const GdkRectangle *back, const GdkRectangle *cell, GtkCellRendererState s) {
    if (!T(r)->editable)
        return NULL;
    GtkWidget *k = g_object_new(kg_keys_get_type(), NULL);
    GtkEventController *c = gtk_event_controller_key_new();
    Edit *e = g_new0(Edit, 1);
    e->cell = g_object_ref(r);
    e->path = g_strdup(path);
    gtk_event_controller_set_propagation_phase(c, GTK_PHASE_CAPTURE);
    g_signal_connect_data(c, "key-pressed", G_CALLBACK(accel_key), e, edit_free, 0);
    gtk_widget_add_controller(k, c);
    return GTK_CELL_EDITABLE(k);
}
void gtk_cell_renderer_accel__changed(GtkCellRendererAccel *r, int prop) {
    GtkCellRendererAccelFields *f = GTK_CELL_RENDERER_ACCEL_P(r);
    char *s = !f->accel_key && !f->keycode ? g_strdup(g_dgettext("gtk40", "Disabled"))
              : gtk_accelerator_get_label_with_keycode(NULL, f->accel_key, f->keycode, f->accel_mods);
    g_object_set(r, "text", s, NULL);
    g_free(s);
}
void gtk_cell_renderer_accel__class_init(GtkCellRendererTextClass *k) {
    GTK_CELL_RENDERER_CLASS(k)->start_editing = accel_edit;
}

/* ---- GtkCellRendererPixbuf ---- */

static GdkPaintable *pixbuf_of(GtkCellRenderer *r, GtkWidget *w, int *width, int *height) {
    GtkCellRendererPixbufFields *f = GTK_CELL_RENDERER_PIXBUF_P(r);
    int size = f->icon_size == GTK_ICON_SIZE_LARGE ? 32 : 16;
    GdkPixbuf *b = f->pixbuf;
    if (R(r)->is_expander && (R(r)->is_expanded ? f->pixbuf_expander_open : f->pixbuf_expander_closed))
        b = R(r)->is_expanded ? f->pixbuf_expander_open : f->pixbuf_expander_closed;
    GdkPaintable *p = NULL;
    *width = *height = size;
    if (f->icon_name)
        p = kg_icon(w, f->icon_name, size);
    else if (f->gicon)
        p = kg_gicon(w, f->gicon, size);
    else if (f->texture)
        p = g_object_ref(GDK_PAINTABLE(f->texture));
    else if (b)
        p = GDK_PAINTABLE(gdk_texture_new_for_pixbuf(b));
    else
        *width = *height = 0;
    if (p && !f->icon_name && !f->gicon) {
        *width = gdk_paintable_get_intrinsic_width(p);
        *height = gdk_paintable_get_intrinsic_height(p);
    }
    return p;
}
static void pixbuf_width(GtkCellRenderer *r, GtkWidget *w, int *min, int *nat) {
    int x, y;
    GdkPaintable *p = pixbuf_of(r, w, &x, &y);
    g_clear_object(&p);
    *min = *nat = x + 2 * R(r)->xpad;
}
static void pixbuf_height(GtkCellRenderer *r, GtkWidget *w, int *min, int *nat) {
    int x, y;
    GdkPaintable *p = pixbuf_of(r, w, &x, &y);
    g_clear_object(&p);
    *min = *nat = y + 2 * R(r)->ypad;
}
static void pixbuf_snapshot(GtkCellRenderer *r, GtkSnapshot *g, GtkWidget *w, const GdkRectangle *back,
                            const GdkRectangle *cell, GtkCellRendererState s) {
    int x, y;
    GdkPaintable *p = pixbuf_of(r, w, &x, &y);
    if (!p)
        return;
    GdkRectangle at;
    aligned(r, w, s, cell, &at);
    kg_draw_paintable(w, p, g, at.x + (int) R(r)->xpad, at.y + (int) R(r)->ypad, x, y);
    g_object_unref(p);
}
void gtk_cell_renderer_pixbuf__changed(GtkCellRendererPixbuf *r, int prop) {
    GtkCellRendererPixbufFields *f = GTK_CELL_RENDERER_PIXBUF_P(r);
    static gboolean inside;
    if (inside)
        return;
    /* The last one that was given is the one that counts. */
    inside = TRUE;
#define ONLY(NAME, name, put)                                                                                          \
    if (prop == P_GTK_CELL_RENDERER_PIXBUF_##NAME && f->name) {                                                        \
        if (f->icon_name && P_GTK_CELL_RENDERER_PIXBUF_ICON_NAME != prop)                                              \
            gtk_cell_renderer_pixbuf__put_icon_name(r, NULL);                                                          \
        if (f->gicon && P_GTK_CELL_RENDERER_PIXBUF_GICON != prop)                                                      \
            gtk_cell_renderer_pixbuf__put_gicon(r, NULL);                                                              \
        if (f->texture && P_GTK_CELL_RENDERER_PIXBUF_TEXTURE != prop)                                                  \
            gtk_cell_renderer_pixbuf__put_texture(r, NULL);                                                            \
        if (f->pixbuf && P_GTK_CELL_RENDERER_PIXBUF_PIXBUF != prop)                                                    \
            gtk_cell_renderer_pixbuf__put_pixbuf(r, NULL);                                                             \
    }
    ONLY(ICON_NAME, icon_name, )
    ONLY(GICON, gicon, )
    ONLY(TEXTURE, texture, )
    ONLY(PIXBUF, pixbuf, )
    inside = FALSE;
}
void gtk_cell_renderer_pixbuf__class_init(GtkCellRendererClass *k) {
    GtkCellRendererClass *c = GTK_CELL_RENDERER_CLASS(k);
    c->get_preferred_width = pixbuf_width;
    c->get_preferred_height = pixbuf_height;
    c->snapshot = pixbuf_snapshot;
}

/* ---- GtkCellRendererToggle ---- */

#define MARK 18
static void named(GtkWidget *w, const char *name, double alpha, GdkRGBA *c) {
    if (!gtk_style_context_lookup_color(gtk_widget_get_style_context(w), name, c))
        gtk_widget_get_color(w, c);
    c->alpha *= alpha;
}
static void toggle_width(GtkCellRenderer *r, GtkWidget *w, int *min, int *nat) {
    *min = *nat = MARK + 2 * R(r)->xpad;
}
static void toggle_height(GtkCellRenderer *r, GtkWidget *w, int *min, int *nat) {
    *min = *nat = MARK + 2 * R(r)->ypad;
}
static void toggle_snapshot(GtkCellRenderer *r, GtkSnapshot *g, GtkWidget *w, const GdkRectangle *back,
                            const GdkRectangle *cell, GtkCellRendererState s) {
    GtkCellRendererToggleFields *f = GTK_CELL_RENDERER_TOGGLE_P(r);
    GdkRectangle at;
    GdkRGBA line, fill, on;
    GskRoundedRect b;
    aligned(r, w, s, cell, &at);
    graphene_rect_t in = GRAPHENE_RECT_INIT(at.x + (int) R(r)->xpad, at.y + (int) R(r)->ypad, MARK, MARK);
    gsk_rounded_rect_init_from_rect(&b, &in, f->radio ? MARK / 2.0 : 5);
    gtk_widget_get_color(w, &line);
    line.alpha *= 0.4;
    named(w, "accent_bg_color", 1, &fill);
    named(w, "accent_fg_color", 1, &on);
    if (!f->active && !f->inconsistent) {
        gtk_snapshot_append_border(g, &b, (float[]) {1.5, 1.5, 1.5, 1.5}, (GdkRGBA[]) {line, line, line, line});
        return;
    }
    gtk_snapshot_push_rounded_clip(g, &b);
    gtk_snapshot_append_color(g, &fill, &in);
    gtk_snapshot_pop(g);
    graphene_point_t m = GRAPHENE_POINT_INIT(in.origin.x + MARK / 2.0, in.origin.y + MARK / 2.0);
    if (f->inconsistent) {
        gtk_snapshot_append_color(g, &on, &GRAPHENE_RECT_INIT(m.x - 5, m.y - 1, 10, 2));
    } else if (f->radio) {
        graphene_rect_t dot = GRAPHENE_RECT_INIT(m.x - 3, m.y - 3, 6, 6);
        gsk_rounded_rect_init_from_rect(&b, &dot, 3);
        gtk_snapshot_push_rounded_clip(g, &b);
        gtk_snapshot_append_color(g, &on, &dot);
        gtk_snapshot_pop(g);
    } else {
        cairo_t *c = gtk_snapshot_append_cairo(g, &in);
        gdk_cairo_set_source_rgba(c, &on);
        cairo_set_line_width(c, 2);
        cairo_set_line_cap(c, CAIRO_LINE_CAP_ROUND);
        cairo_set_line_join(c, CAIRO_LINE_JOIN_ROUND);
        cairo_move_to(c, m.x - 4, m.y + 0.5);
        cairo_line_to(c, m.x - 1, m.y + 3.5);
        cairo_line_to(c, m.x + 4.5, m.y - 3);
        cairo_stroke(c);
        cairo_destroy(c);
    }
}
static gboolean toggle_activate(GtkCellRenderer *r, GdkEvent *e, GtkWidget *w, const char *path, const GdkRectangle *back,
                                const GdkRectangle *cell, GtkCellRendererState s) {
    if (!GTK_CELL_RENDERER_TOGGLE_P(r)->activatable)
        return FALSE;
    g_signal_emit_by_name(r, "toggled", path);
    return TRUE;
}
void gtk_cell_renderer_toggle__init(GtkCellRendererToggle *r) {
    GTK_CELL_RENDERER_TOGGLE_P(r)->activatable = TRUE;
    g_object_set(r, "mode", GTK_CELL_RENDERER_MODE_ACTIVATABLE, NULL);
    gtk_cell_renderer_set_padding(GTK_CELL_RENDERER(r), 2, 2);
}
void gtk_cell_renderer_toggle__class_init(GtkCellRendererClass *k) {
    GtkCellRendererClass *c = GTK_CELL_RENDERER_CLASS(k);
    c->get_preferred_width = toggle_width;
    c->get_preferred_height = toggle_height;
    c->snapshot = toggle_snapshot;
    c->activate = toggle_activate;
}

/* ---- GtkCellRendererProgress ---- */

static char *progress_text(GtkCellRenderer *r) {
    GtkCellRendererProgressFields *f = GTK_CELL_RENDERER_PROGRESS_P(r);
    return f->text ? g_strdup(f->text) : f->pulse >= 0 ? g_strdup("") : g_strdup_printf("%d%%", f->value);
}
static void progress_width(GtkCellRenderer *r, GtkWidget *w, int *min, int *nat) {
    char *s = progress_text(r);
    PangoLayout *l = gtk_widget_create_pango_layout(w, s);
    int wide;
    pango_layout_get_pixel_size(l, &wide, NULL);
    *min = MAX(40, wide + 8) + 2 * R(r)->xpad;
    *nat = MAX(80, wide + 8) + 2 * R(r)->xpad;
    g_object_unref(l);
    g_free(s);
}
static void progress_height(GtkCellRenderer *r, GtkWidget *w, int *min, int *nat) {
    *min = *nat = row_height(w, 1) + 4 + 2 * R(r)->ypad;
}
static void progress_snapshot(GtkCellRenderer *r, GtkSnapshot *g, GtkWidget *w, const GdkRectangle *back,
                              const GdkRectangle *cell, GtkCellRendererState s) {
    GtkCellRendererProgressFields *f = GTK_CELL_RENDERER_PROGRESS_P(r);
    gboolean down = f->orientation == DOWN, back_to = f->inverted;
    if (!down && gtk_widget_get_direction(w) == GTK_TEXT_DIR_RTL)
        back_to = !back_to;
    graphene_rect_t in = GRAPHENE_RECT_INIT(cell->x + (int) R(r)->xpad, cell->y + (int) R(r)->ypad,
                                            cell->width - 2 * (int) R(r)->xpad, cell->height - 2 * (int) R(r)->ypad);
    GskRoundedRect b;
    GdkRGBA trough, fill, c;
    gtk_widget_get_color(w, &c);
    trough = c;
    trough.alpha *= 0.15;
    named(w, "accent_bg_color", 1, &fill);
    gsk_rounded_rect_init_from_rect(&b, &in, 5);
    gtk_snapshot_push_rounded_clip(g, &b);
    gtk_snapshot_append_color(g, &trough, &in);
    double from = 0, part = CLAMP(f->value, 0, 100) / 100.0;
    if (f->pulse >= 0) {
        int at = f->pulse % 24;
        part = 0.2;
        from = f->pulse ? 0.8 * (at < 12 ? at : 24 - at) / 12 : 0;
    } else if (back_to)
        from = 1 - part;
    graphene_rect_t bar = in;
    if (down) {
        bar.origin.y += in.size.height * from;
        bar.size.height *= part;
    } else {
        bar.origin.x += in.size.width * from;
        bar.size.width *= part;
    }
    if (bar.size.width > 0 && bar.size.height > 0)
        gtk_snapshot_append_color(g, &fill, &bar);
    gtk_snapshot_pop(g);
    char *t = progress_text(r);
    PangoLayout *l = gtk_widget_create_pango_layout(w, t);
    int wide, high;
    pango_layout_get_pixel_size(l, &wide, &high);
    gtk_snapshot_save(g);
    gtk_snapshot_translate(g, &GRAPHENE_POINT_INIT(floor(in.origin.x + (in.size.width - wide) * f->text_xalign),
                                                   floor(in.origin.y + (in.size.height - high) * f->text_yalign)));
    gtk_snapshot_append_layout(g, l, &c);
    gtk_snapshot_restore(g);
    g_object_unref(l);
    g_free(t);
}
void gtk_cell_renderer_progress__init(GtkCellRendererProgress *r) {
    GTK_CELL_RENDERER_PROGRESS_P(r)->pulse = -1;
    GTK_CELL_RENDERER_PROGRESS_P(r)->text_xalign = GTK_CELL_RENDERER_PROGRESS_P(r)->text_yalign = 0.5;
}
void gtk_cell_renderer_progress__class_init(GtkCellRendererClass *k) {
    GtkCellRendererClass *c = GTK_CELL_RENDERER_CLASS(k);
    c->get_preferred_width = progress_width;
    c->get_preferred_height = progress_height;
    c->snapshot = progress_snapshot;
}

/* ---- GtkCellRendererSpinner ---- */

static int spinner_size(GtkCellRenderer *r) {
    return GTK_CELL_RENDERER_SPINNER_P(r)->size == GTK_ICON_SIZE_LARGE ? 32 : 16;
}
static void spinner_width(GtkCellRenderer *r, GtkWidget *w, int *min, int *nat) {
    *min = *nat = spinner_size(r) + 2 * R(r)->xpad;
}
static void spinner_height(GtkCellRenderer *r, GtkWidget *w, int *min, int *nat) {
    *min = *nat = spinner_size(r) + 2 * R(r)->ypad;
}
static void spinner_snapshot(GtkCellRenderer *r, GtkSnapshot *g, GtkWidget *w, const GdkRectangle *back,
                             const GdkRectangle *cell, GtkCellRendererState s) {
    GtkCellRendererSpinnerFields *f = GTK_CELL_RENDERER_SPINNER_P(r);
    GdkRectangle at;
    GdkRGBA c;
    double size = spinner_size(r), from = (f->pulse % 12) * G_PI / 6;
    if (!f->active)
        return;
    aligned(r, w, s, cell, &at);
    double x = at.x + (int) R(r)->xpad, y = at.y + (int) R(r)->ypad;
    cairo_t *cr = gtk_snapshot_append_cairo(g, &GRAPHENE_RECT_INIT(x, y, size, size));
    gtk_widget_get_color(w, &c);
    gdk_cairo_set_source_rgba(cr, &c);
    cairo_set_line_width(cr, size / 8);
    cairo_arc(cr, x + size / 2, y + size / 2, size * 0.4, from, from + 1.5 * G_PI);
    cairo_stroke(cr);
    cairo_destroy(cr);
}
void gtk_cell_renderer_spinner__class_init(GtkCellRendererClass *k) {
    GtkCellRendererClass *c = GTK_CELL_RENDERER_CLASS(k);
    c->get_preferred_width = spinner_width;
    c->get_preferred_height = spinner_height;
    c->snapshot = spinner_snapshot;
}

/* ---- GtkCellAreaContext: the most that any row wanted ---- */

#define C(c) GTK_CELL_AREA_CONTEXT_P(c)

static void context_reset(GtkCellAreaContext *c) {
    C(c)->minimum_width = C(c)->minimum_height = C(c)->natural_width = C(c)->natural_height = 0;
    if (C(c)->sizes)
        g_array_set_size(C(c)->sizes, 0);
}
static void context_allocate(GtkCellAreaContext *c, int w, int h) {
    C(c)->width = w;
    C(c)->height = h;
}
static void context_height(GtkCellAreaContext *c, int w, int *min, int *nat) {
    gtk_cell_area_context_get_preferred_height(c, min, nat);
}
static void context_width(GtkCellAreaContext *c, int h, int *min, int *nat) {
    gtk_cell_area_context_get_preferred_width(c, min, nat);
}
void gtk_cell_area_context__class_init(GtkCellAreaContextClass *c) {
    c->reset = context_reset;
    c->allocate = context_allocate;
    c->get_preferred_height_for_width = context_height;
    c->get_preferred_width_for_height = context_width;
}
void gtk_cell_area_context__finalize(GtkCellAreaContext *c) {
    g_clear_pointer(&C(c)->sizes, g_array_unref);
}
void gtk_cell_area_context_get_allocation(GtkCellAreaContext *c, int *w, int *h) {
    if (w)
        *w = C(c)->width;
    if (h)
        *h = C(c)->height;
}
#define CONTEXT(which)                                                                                                 \
    void gtk_cell_area_context_get_preferred_##which(GtkCellAreaContext *c, int *min, int *nat) {                      \
        if (min)                                                                                                       \
            *min = C(c)->minimum_##which;                                                                              \
        if (nat)                                                                                                       \
            *nat = C(c)->natural_##which;                                                                              \
    }                                                                                                                  \
    void gtk_cell_area_context_push_preferred_##which(GtkCellAreaContext *c, int min, int nat) {                       \
        if (min > C(c)->minimum_##which)                                                                               \
            gtk_cell_area_context__put_minimum_##which(c, min);                                                        \
        if (nat > C(c)->natural_##which)                                                                               \
            gtk_cell_area_context__put_natural_##which(c, nat);                                                        \
    }
CONTEXT(width)
CONTEXT(height)

/* ---- GtkCellArea, and GtkCellAreaBox as the one that places ---- */

typedef struct {
    char *name;
    int column;
} Link;
typedef struct {
    GtkCellRenderer *r;
    gboolean expand, align, fixed, end;
    GArray *links;
    GtkCellLayoutDataFunc func;
    gpointer data, layout;
    GDestroyNotify free;
    /* While sizes are worked out */
    int at, size;
} Cell;

static void link_clear(gpointer data) {
    g_free(((Link *) data)->name);
}
static void func_clear(Cell *c) {
    if (c->free)
        c->free(c->data);
    c->func = NULL, c->free = NULL;
}
static void cell_free(gpointer data) {
    Cell *c = data;
    func_clear(c);
    g_array_unref(c->links);
    g_object_unref(c->r);
    g_free(c);
}
static Cell *cell_of(GtkCellArea *a, GtkCellRenderer *r) {
    for (guint i = 0; i < A(a)->cells->len; i++) {
        Cell *c = A(a)->cells->pdata[i];
        if (c->r == r)
            return c;
    }
    return NULL;
}
#define EACH(a, c)                                                                                                     \
    for (guint n_ = 0; n_ < A(a)->cells->len; n_++)                                                                    \
        for (Cell *c = A(a)->cells->pdata[n_]; c; c = NULL)

static void pack(GtkCellArea *a, GtkCellRenderer *r, gboolean expand, gboolean align, gboolean fixed, gboolean end) {
    if (cell_of(a, r)) {
        g_warning("Refusing to add the same cell renderer to a %s twice", G_OBJECT_TYPE_NAME(a));
        return;
    }
    Cell *c = g_new0(Cell, 1);
    c->r = g_object_ref_sink(r);
    c->links = g_array_new(FALSE, FALSE, sizeof(Link));
    g_array_set_clear_func(c->links, link_clear);
    c->expand = expand, c->align = align, c->fixed = fixed, c->end = end;
    g_ptr_array_add(A(a)->cells, c);
}
static void area_add(GtkCellArea *a, GtkCellRenderer *r) {
    pack(a, r, FALSE, FALSE, TRUE, FALSE);
}
static void area_remove(GtkCellArea *a, GtkCellRenderer *r) {
    Cell *c = cell_of(a, r);
    if (!c)
        return;
    if (A(a)->focus_cell == r)
        gtk_cell_area_set_focus_cell(a, NULL);
    if (A(a)->edited_cell == r)
        gtk_cell_area_stop_editing(a, TRUE);
    g_ptr_array_remove(A(a)->cells, c);
}
static void area_foreach(GtkCellArea *a, GtkCellCallback f, gpointer data) {
    EACH(a, c)
        if (f(c->r, data))
            return;
}
gboolean gtk_cell_area_has_renderer(GtkCellArea *a, GtkCellRenderer *r) {
    return cell_of(a, r) != NULL;
}
void gtk_cell_area_box_pack_start(GtkCellAreaBox *b, GtkCellRenderer *r, gboolean expand, gboolean align, gboolean fixed) {
    pack(GTK_CELL_AREA(b), r, expand, align, fixed, FALSE);
}
void gtk_cell_area_box_pack_end(GtkCellAreaBox *b, GtkCellRenderer *r, gboolean expand, gboolean align, gboolean fixed) {
    pack(GTK_CELL_AREA(b), r, expand, align, fixed, TRUE);
}

/* Which column goes to which property */
void gtk_cell_area_attribute_connect(GtkCellArea *a, GtkCellRenderer *r, const char *name, int column) {
    Cell *c = cell_of(a, r);
    g_return_if_fail(c);
    if (!g_object_class_find_property(G_OBJECT_GET_CLASS(r), name)) {
        g_warning("Attempt to connect attribute '%s' to nonexistent property of a %s", name, G_OBJECT_TYPE_NAME(r));
        return;
    }
    gtk_cell_area_attribute_disconnect(a, r, name);
    Link l = {g_strdup(name), column};
    g_array_append_val(c->links, l);
}
void gtk_cell_area_attribute_disconnect(GtkCellArea *a, GtkCellRenderer *r, const char *name) {
    Cell *c = cell_of(a, r);
    for (guint i = 0; c && i < c->links->len; i++)
        if (!strcmp(g_array_index(c->links, Link, i).name, name)) {
            g_array_remove_index(c->links, i);
            return;
        }
}
int gtk_cell_area_attribute_get_column(GtkCellArea *a, GtkCellRenderer *r, const char *name) {
    Cell *c = cell_of(a, r);
    for (guint i = 0; c && i < c->links->len; i++)
        if (!strcmp(g_array_index(c->links, Link, i).name, name))
            return g_array_index(c->links, Link, i).column;
    return -1;
}
void kg_area_func(GtkCellArea *a, GtkCellRenderer *r, GtkCellLayoutDataFunc f, gpointer data, GDestroyNotify free,
                  gpointer layout) {
    Cell *c = cell_of(a, r);
    g_return_if_fail(c);
    func_clear(c);
    c->func = f, c->data = data, c->free = free, c->layout = layout;
}
static void area_apply(GtkCellArea *a, GtkTreeModel *m, GtkTreeIter *i, gboolean expander, gboolean expanded) {
    EACH(a, c) {
        GObject *o = G_OBJECT(c->r);
        g_object_freeze_notify(o);
        gtk_cell_renderer__put_is_expander(c->r, expander);
        gtk_cell_renderer__put_is_expanded(c->r, expanded);
        for (guint k = 0; k < c->links->len; k++) {
            Link *l = &g_array_index(c->links, Link, k);
            GValue v = G_VALUE_INIT;
            gtk_tree_model_get_value(m, i, l->column, &v);
            g_object_set_property(o, l->name, &v);
            g_value_unset(&v);
        }
        if (c->func)
            c->func(c->layout, c->r, m, i, c->data);
        g_object_thaw_notify(o);
    }
}
void gtk_cell_area_apply_attributes(GtkCellArea *a, GtkTreeModel *m, GtkTreeIter *i, gboolean expander, gboolean expanded) {
    g_free(A(a)->path);
    A(a)->path = gtk_tree_model_get_string_from_iter(m, i);
    g_signal_emit_by_name(a, "apply-attributes", m, i, expander, expanded);
}
const char *gtk_cell_area_get_current_path_string(GtkCellArea *a) {
    return A(a)->path;
}

static GtkOrientation across(GtkCellArea *a) {
    return GTK_IS_CELL_AREA_BOX(a) ? GTK_CELL_AREA_BOX_P(a)->orientation : ACROSS;
}
static int spacing(GtkCellArea *a) {
    return GTK_IS_CELL_AREA_BOX(a) ? GTK_CELL_AREA_BOX_P(a)->spacing : 0;
}
void gtk_cell_area_request_renderer(GtkCellArea *a, GtkCellRenderer *r, GtkOrientation o, GtkWidget *w, int f, int *min,
                                    int *nat) {
    ask(r, w, o, f, min, nat);
}
/* What a cell wanted in the rows that were measured so far */
static GtkRequestedSize *known(GtkCellAreaContext *x, guint i) {
    if (!x)
        return NULL;
    if (!C(x)->sizes)
        C(x)->sizes = g_array_new(FALSE, TRUE, sizeof(GtkRequestedSize));
    if (C(x)->sizes->len <= i)
        g_array_set_size(C(x)->sizes, i + 1);
    return &g_array_index(C(x)->sizes, GtkRequestedSize, i);
}
/* Along the cells: sizes add up. */
static void measure_along(GtkCellArea *a, GtkCellAreaContext *x, GtkWidget *w, int f, int *min, int *nat) {
    GtkOrientation o = across(a);
    int m = 0, n = 0, count = 0;
    EACH(a, c) {
        int cm, cn;
        GtkRequestedSize *s = known(x, n_);
        if (!R(c->r)->visible)
            continue;
        ask(c->r, w, o, f, &cm, &cn);
        if (s) {
            cm = s->minimum_size = MAX(s->minimum_size, cm);
            cn = s->natural_size = MAX(s->natural_size, cn);
        }
        m += cm, n += cn, count++;
    }
    int gaps = count ? (count - 1) * spacing(a) : 0;
    m += gaps, n += gaps;
    if (x) {
        if (o == ACROSS)
            gtk_cell_area_context_push_preferred_width(x, m, n);
        else
            gtk_cell_area_context_push_preferred_height(x, m, n);
    }
    if (min)
        *min = m;
    if (nat)
        *nat = n;
}
/* Give each its place in a size. */
static void place(GtkCellArea *a, GtkCellAreaContext *x, GtkWidget *w, int size) {
    guint n = 0, expands = 0;
    GtkRequestedSize *s = g_new0(GtkRequestedSize, A(a)->cells->len);
    int sum = 0;
    EACH(a, c) {
        if (!R(c->r)->visible)
            continue;
        GtkRequestedSize *k = c->fixed || c->align ? known(x, n_) : NULL;
        if (k && k->natural_size)
            s[n] = *k;
        else
            ask(c->r, w, across(a), -1, &s[n].minimum_size, &s[n].natural_size);
        s[n].data = c;
        sum += s[n].minimum_size;
        expands += c->expand;
        n++;
    }
    int extra = size - sum - (n ? (n - 1) * spacing(a) : 0);
    if (extra > 0)
        extra = gtk_distribute_natural_allocation(extra, n, s);
    int from = 0, to = size;
    for (guint i = 0; i < n; i++) {
        Cell *c = s[i].data;
        c->size = s[i].minimum_size;
        if (c->expand && extra > 0) {
            int more = extra / expands;
            c->size += more;
            extra -= more, expands--;
        }
        if (c->end) {
            to -= c->size;
            c->at = to;
            to -= spacing(a);
        } else {
            c->at = from;
            from += c->size + spacing(a);
        }
    }
    g_free(s);
}
static void measure_other(GtkCellArea *a, GtkCellAreaContext *x, GtkWidget *w, int f, int *min, int *nat) {
    int m = 0, n = 0;
    if (f >= 0)
        place(a, x, w, f);
    EACH(a, c) {
        int cm, cn;
        if (!R(c->r)->visible)
            continue;
        ask(c->r, w, !across(a), f < 0 ? -1 : c->size, &cm, &cn);
        m = MAX(m, cm), n = MAX(n, cn);
    }
    if (x && f < 0) {
        if (across(a) == ACROSS)
            gtk_cell_area_context_push_preferred_height(x, m, n);
        else
            gtk_cell_area_context_push_preferred_width(x, m, n);
    }
    if (min)
        *min = m;
    if (nat)
        *nat = n;
}
static void area_measure(GtkCellArea *a, GtkCellAreaContext *x, GtkWidget *w, GtkOrientation o, int f, int *min, int *nat) {
    (o == across(a) ? measure_along : measure_other)(a, x, w, f, min, nat);
}
static void area_width(GtkCellArea *a, GtkCellAreaContext *x, GtkWidget *w, int *min, int *nat) {
    area_measure(a, x, w, ACROSS, -1, min, nat);
}
static void area_height(GtkCellArea *a, GtkCellAreaContext *x, GtkWidget *w, int *min, int *nat) {
    area_measure(a, x, w, DOWN, -1, min, nat);
}
static void area_width_for(GtkCellArea *a, GtkCellAreaContext *x, GtkWidget *w, int f, int *min, int *nat) {
    area_measure(a, x, w, ACROSS, f, min, nat);
}
static void area_height_for(GtkCellArea *a, GtkCellAreaContext *x, GtkWidget *w, int f, int *min, int *nat) {
    area_measure(a, x, w, DOWN, f, min, nat);
}
static GtkSizeRequestMode area_mode(GtkCellArea *a) {
    EACH(a, c) {
        GtkSizeRequestMode m = gtk_cell_renderer_get_request_mode(c->r);
        if (m != GTK_SIZE_REQUEST_CONSTANT_SIZE)
            return m;
    }
    return GTK_SIZE_REQUEST_CONSTANT_SIZE;
}
static void area_alloc(GtkCellArea *a, GtkCellAreaContext *x, GtkWidget *w, const GdkRectangle *in, const GdkRectangle *back,
                       GtkCellAllocCallback f, gpointer data) {
    gboolean h = across(a) == ACROSS, flip = h && w && gtk_widget_get_direction(w) == GTK_TEXT_DIR_RTL;
    guint shown = 0, i = 0;
    place(a, x, w, h ? in->width : in->height);
    EACH(a, c)
        shown += R(c->r)->visible;
    EACH(a, c) {
        if (!R(c->r)->visible)
            continue;
        GdkRectangle r = *in, b = *back;
        if (h) {
            r.x += flip ? in->width - c->at - c->size : c->at;
            r.width = c->size;
            b.x = r.x, b.width = r.width;
        } else {
            r.y += c->at;
            r.height = c->size;
            b.y = r.y, b.height = r.height;
        }
        /* The outer ones reach the edges. */
        if (shown == 1)
            b = *back;
        i++;
        if (f(c->r, &r, &b, data))
            return;
    }
}
typedef struct {
    GtkCellArea *a;
    GtkSnapshot *g;
    GtkWidget *w;
    GtkCellRendererState s;
    gboolean focus;
} Drawing;
static gboolean draw_one(GtkCellRenderer *r, const GdkRectangle *in, const GdkRectangle *back, gpointer data) {
    Drawing *d = data;
    GtkCellRendererState s = d->s;
    if (d->focus && (A(d->a)->focus_cell == r || !A(d->a)->focus_cell))
        s |= GTK_CELL_RENDERER_FOCUSED;
    else
        s &= ~GTK_CELL_RENDERER_FOCUSED;
    if (A(d->a)->edited_cell != r || !A(d->a)->edit_widget)
        gtk_cell_renderer_snapshot(r, d->g, d->w, back, in, s);
    return FALSE;
}
static void area_snapshot(GtkCellArea *a, GtkCellAreaContext *x, GtkWidget *w, GtkSnapshot *g, const GdkRectangle *back,
                          const GdkRectangle *in, GtkCellRendererState s, gboolean focus) {
    Drawing d = {a, g, w, s, focus};
    gtk_cell_area_foreach_alloc(a, x, w, in, back, draw_one, &d);
}
typedef struct {
    GtkCellRenderer *r;
    double x, y;
    GdkRectangle at;
} Finding;
static gboolean find_one(GtkCellRenderer *r, const GdkRectangle *in, const GdkRectangle *back, gpointer data) {
    Finding *f = data;
    if (f->r ? f->r == r : f->x >= in->x && f->x < in->x + in->width && f->y >= in->y && f->y < in->y + in->height) {
        f->r = r;
        f->at = *in;
        return TRUE;
    }
    return FALSE;
}
void gtk_cell_area_get_cell_allocation(GtkCellArea *a, GtkCellAreaContext *x, GtkWidget *w, GtkCellRenderer *r,
                                       const GdkRectangle *in, GdkRectangle *out) {
    Finding f = {r};
    gtk_cell_area_foreach_alloc(a, x, w, in, in, find_one, &f);
    *out = f.at;
}
GtkCellRenderer *gtk_cell_area_get_cell_at_position(GtkCellArea *a, GtkCellAreaContext *x, GtkWidget *w,
                                                    const GdkRectangle *in, int px, int py, GdkRectangle *out) {
    Finding f = {NULL, px, py};
    gtk_cell_area_foreach_alloc(a, x, w, in, in, find_one, &f);
    /* Between cells, the first is meant. */
    if (!f.r && A(a)->cells->len) {
        f.r = ((Cell *) A(a)->cells->pdata[0])->r;
        gtk_cell_area_foreach_alloc(a, x, w, in, in, find_one, &f);
    }
    if (out)
        *out = f.at;
    return f.r;
}
void gtk_cell_area_inner_cell_area(GtkCellArea *a, GtkWidget *w, const GdkRectangle *in, GdkRectangle *out) {
    *out = *in;
}

/* Editing and using */
static void area_editable_gone(GtkCellEditable *e, GtkCellArea *a) {
    if (A(a)->edit_widget != e)
        return;
    GtkCellRenderer *r = A(a)->edited_cell;
    g_object_ref(e);
    if (r)
        g_object_ref(r);
    g_signal_handlers_disconnect_by_data(e, a);
    gtk_cell_area__put_edited_cell(a, NULL);
    gtk_cell_area__put_edit_widget(a, NULL);
    g_signal_emit_by_name(a, "remove-editable", r, e);
    g_clear_object(&r);
    g_object_unref(e);
}
gboolean gtk_cell_area_activate_cell(GtkCellArea *a, GtkWidget *w, GtkCellRenderer *r, GdkEvent *event,
                                     const GdkRectangle *in, GtkCellRendererState s) {
    if (!R(r)->sensitive || !R(r)->visible)
        return FALSE;
    if (R(r)->mode == GTK_CELL_RENDERER_MODE_ACTIVATABLE)
        return gtk_cell_renderer_activate(r, event, w, A(a)->path, in, in, s);
    if (R(r)->mode != GTK_CELL_RENDERER_MODE_EDITABLE)
        return FALSE;
    gtk_cell_area_stop_editing(a, TRUE);
    GtkCellEditable *e = gtk_cell_renderer_start_editing(r, event, w, A(a)->path, in, in, s);
    if (!e)
        return FALSE;
    g_object_ref_sink(e);
    gtk_cell_area__put_edited_cell(a, r);
    gtk_cell_area__put_edit_widget(a, e);
    g_signal_connect(e, "remove-widget", G_CALLBACK(area_editable_gone), a);
    char *path = g_strdup(A(a)->path);
    g_signal_emit_by_name(a, "add-editable", r, e, in, path);
    g_free(path);
    gtk_cell_editable_start_editing(e, event);
    gtk_widget_grab_focus(GTK_WIDGET(e));
    g_object_unref(e);
    return TRUE;
}
void gtk_cell_area_stop_editing(GtkCellArea *a, gboolean canceled) {
    if (A(a)->edit_widget)
        end_edit(A(a)->edit_widget, canceled);
}
gboolean kg_area_click(GtkCellArea *a, GtkCellAreaContext *x, GtkWidget *w, GdkEvent *event, double px, double py,
                       const GdkRectangle *in, GtkCellRendererState s) {
    GdkRectangle at;
    Finding f = {NULL, px, py};
    gtk_cell_area_foreach_alloc(a, x, w, in, in, find_one, &f);
    if (!f.r || !gtk_cell_renderer_is_activatable(f.r))
        return FALSE;
    at = f.at;
    gtk_cell_area_set_focus_cell(a, f.r);
    return gtk_cell_area_activate_cell(a, w, f.r, event, &at, s);
}
static int area_event(GtkCellArea *a, GtkCellAreaContext *x, GtkWidget *w, GdkEvent *e, const GdkRectangle *in,
                      GtkCellRendererState s) {
    double px, py;
    if (gdk_event_get_event_type(e) != GDK_BUTTON_PRESS || gdk_button_event_get_button(e) != 1 ||
        !gdk_event_get_position(e, &px, &py))
        return FALSE;
    GtkNative *n = gtk_widget_get_native(w);
    double sx, sy;
    graphene_point_t p;
    gtk_native_get_surface_transform(n, &sx, &sy);
    if (!gtk_widget_compute_point(GTK_WIDGET(n), w, &GRAPHENE_POINT_INIT(px - sx, py - sy), &p))
        return FALSE;
    return kg_area_click(a, x, w, e, p.x, p.y, in, s);
}
static gboolean area_activatable(GtkCellArea *a) {
    EACH(a, c)
        if (gtk_cell_renderer_is_activatable(c->r))
            return TRUE;
    return FALSE;
}
static gboolean area_activate(GtkCellArea *a, GtkCellAreaContext *x, GtkWidget *w, const GdkRectangle *in,
                              GtkCellRendererState s, gboolean edit_only) {
    GtkCellRenderer *r = A(a)->focus_cell;
    if (!r || !gtk_cell_renderer_is_activatable(r)) {
        r = NULL;
        EACH(a, c)
            if (!r && gtk_cell_renderer_is_activatable(c->r))
                r = c->r;
    }
    if (!r || (edit_only && R(r)->mode != GTK_CELL_RENDERER_MODE_EDITABLE))
        return FALSE;
    GdkRectangle at;
    gtk_cell_area_get_cell_allocation(a, x, w, r, in, &at);
    return gtk_cell_area_activate_cell(a, w, r, NULL, &at, s);
}
/* To the next cell that can be used. False when it leaves. */
static gboolean area_focus(GtkCellArea *a, GtkDirectionType d) {
    gboolean on = d == GTK_DIR_RIGHT || d == GTK_DIR_TAB_FORWARD || d == GTK_DIR_DOWN;
    int n = A(a)->cells->len, at = on ? -1 : n;
    if ((d == GTK_DIR_UP || d == GTK_DIR_DOWN) && across(a) == ACROSS && A(a)->focus_cell)
        return FALSE;
    EACH(a, c)
        if (c->r == A(a)->focus_cell)
            at = n_;
    for (at += on ? 1 : -1; at >= 0 && at < n; at += on ? 1 : -1) {
        Cell *c = A(a)->cells->pdata[at];
        if (gtk_cell_renderer_is_activatable(c->r)) {
            gtk_cell_area_set_focus_cell(a, c->r);
            return TRUE;
        }
    }
    gtk_cell_area_set_focus_cell(a, NULL);
    return FALSE;
}
void gtk_cell_area__changed(GtkCellArea *a, int prop) {
    if (prop == P_GTK_CELL_AREA_FOCUS_CELL)
        g_signal_emit_by_name(a, "focus-changed", A(a)->focus_cell, A(a)->path);
}

/* A cell that takes the focus for others */
typedef struct {
    GtkCellRenderer *r, *for_it;
} Sibling;
void gtk_cell_area_add_focus_sibling(GtkCellArea *a, GtkCellRenderer *r, GtkCellRenderer *for_it) {
    Sibling s = {r, for_it};
    if (!A(a)->siblings)
        A(a)->siblings = g_array_new(FALSE, FALSE, sizeof(Sibling));
    g_array_append_val(A(a)->siblings, s);
}
#define EACH_SIBLING(a, s)                                                                                             \
    for (guint n_ = 0; A(a)->siblings && n_ < A(a)->siblings->len; n_++)                                               \
        for (Sibling *s = &g_array_index(A(a)->siblings, Sibling, n_); s; s = NULL)
void gtk_cell_area_remove_focus_sibling(GtkCellArea *a, GtkCellRenderer *r, GtkCellRenderer *for_it) {
    EACH_SIBLING(a, s)
        if (s->r == r && s->for_it == for_it) {
            g_array_remove_index(A(a)->siblings, n_);
            return;
        }
}
gboolean gtk_cell_area_is_focus_sibling(GtkCellArea *a, GtkCellRenderer *r, GtkCellRenderer *for_it) {
    EACH_SIBLING(a, s)
        if (s->r == r && s->for_it == for_it)
            return TRUE;
    return FALSE;
}
const GList *gtk_cell_area_get_focus_siblings(GtkCellArea *a, GtkCellRenderer *r) {
    GList *l = NULL;
    EACH_SIBLING(a, s)
        if (s->r == r)
            l = g_list_append(l, s->for_it);
    g_object_set_data_full(G_OBJECT(r), "kg-siblings", l, (GDestroyNotify) g_list_free);
    return l;
}
GtkCellRenderer *gtk_cell_area_get_focus_from_sibling(GtkCellArea *a, GtkCellRenderer *r) {
    EACH_SIBLING(a, s)
        if (s->for_it == r)
            return s->r;
    return NULL;
}

/* What an area knows about each cell, as properties */
static GParamSpecPool *cell_props(void) {
    static GParamSpecPool *p;
    return p ? p : (p = g_param_spec_pool_new(FALSE));
}
void gtk_cell_area_class_install_cell_property(GtkCellAreaClass *c, guint id, GParamSpec *p) {
    p->param_id = id;
    g_param_spec_pool_insert(cell_props(), p, G_OBJECT_CLASS_TYPE(c));
}
GParamSpec *gtk_cell_area_class_find_cell_property(GtkCellAreaClass *c, const char *name) {
    return g_param_spec_pool_lookup(cell_props(), name, G_OBJECT_CLASS_TYPE(c), TRUE);
}
GParamSpec **gtk_cell_area_class_list_cell_properties(GtkCellAreaClass *c, guint *n) {
    guint count;
    return g_param_spec_pool_list(cell_props(), G_OBJECT_CLASS_TYPE(c), n ? n : &count);
}
void gtk_cell_area_cell_set_property(GtkCellArea *a, GtkCellRenderer *r, const char *name, const GValue *v) {
    GParamSpec *p = gtk_cell_area_class_find_cell_property(GTK_CELL_AREA_GET_CLASS(a), name);
    GValue own = G_VALUE_INIT;
    if (!p || !cell_of(a, r)) {
        g_warning("%s: cell area class '%s' has no cell property named '%s'", G_STRLOC, G_OBJECT_TYPE_NAME(a), name);
        return;
    }
    g_value_init(&own, p->value_type);
    if (g_value_transform(v, &own))
        GTK_CELL_AREA_GET_CLASS(a)->set_cell_property(a, r, p->param_id, &own, p);
    g_value_unset(&own);
}
void gtk_cell_area_cell_get_property(GtkCellArea *a, GtkCellRenderer *r, const char *name, GValue *v) {
    GParamSpec *p = gtk_cell_area_class_find_cell_property(GTK_CELL_AREA_GET_CLASS(a), name);
    if (!p || !cell_of(a, r)) {
        g_warning("%s: cell area class '%s' has no cell property named '%s'", G_STRLOC, G_OBJECT_TYPE_NAME(a), name);
        return;
    }
    if (!G_IS_VALUE(v))
        g_value_init(v, p->value_type);
    GValue own = G_VALUE_INIT;
    g_value_init(&own, p->value_type);
    GTK_CELL_AREA_GET_CLASS(a)->get_cell_property(a, r, p->param_id, &own, p);
    g_value_transform(&own, v);
    g_value_unset(&own);
}
void gtk_cell_area_cell_set_valist(GtkCellArea *a, GtkCellRenderer *r, const char *name, va_list ap) {
    for (; name; name = va_arg(ap, const char *)) {
        GParamSpec *p = gtk_cell_area_class_find_cell_property(GTK_CELL_AREA_GET_CLASS(a), name);
        GValue v = G_VALUE_INIT;
        char *error = NULL;
        if (!p)
            return;
        G_VALUE_COLLECT_INIT(&v, p->value_type, ap, 0, &error);
        if (error) {
            g_warning("%s: %s", G_STRLOC, error);
            g_free(error);
            return;
        }
        gtk_cell_area_cell_set_property(a, r, name, &v);
        g_value_unset(&v);
    }
}
void gtk_cell_area_cell_get_valist(GtkCellArea *a, GtkCellRenderer *r, const char *name, va_list ap) {
    for (; name; name = va_arg(ap, const char *)) {
        GValue v = G_VALUE_INIT;
        char *error = NULL;
        gtk_cell_area_cell_get_property(a, r, name, &v);
        if (!G_IS_VALUE(&v))
            return;
        G_VALUE_LCOPY(&v, ap, 0, &error);
        g_free(error);
        g_value_unset(&v);
    }
}
void gtk_cell_area_cell_set(GtkCellArea *a, GtkCellRenderer *r, const char *name, ...) {
    va_list ap;
    va_start(ap, name);
    gtk_cell_area_cell_set_valist(a, r, name, ap);
    va_end(ap);
}
void gtk_cell_area_cell_get(GtkCellArea *a, GtkCellRenderer *r, const char *name, ...) {
    va_list ap;
    va_start(ap, name);
    gtk_cell_area_cell_get_valist(a, r, name, ap);
    va_end(ap);
}
void gtk_cell_area_add_with_properties(GtkCellArea *a, GtkCellRenderer *r, const char *name, ...) {
    va_list ap;
    gtk_cell_area_add(a, r);
    va_start(ap, name);
    gtk_cell_area_cell_set_valist(a, r, name, ap);
    va_end(ap);
}
static void box_set(GtkCellArea *a, GtkCellRenderer *r, guint id, const GValue *v, GParamSpec *p) {
    Cell *c = cell_of(a, r);
    switch (id) {
    case 1:
        c->expand = g_value_get_boolean(v);
        break;
    case 2:
        c->align = g_value_get_boolean(v);
        break;
    case 3:
        c->fixed = g_value_get_boolean(v);
        break;
    case 4:
        c->end = g_value_get_enum(v) == GTK_PACK_END;
        break;
    }
}
static void box_get(GtkCellArea *a, GtkCellRenderer *r, guint id, GValue *v, GParamSpec *p) {
    Cell *c = cell_of(a, r);
    if (id == 4)
        g_value_set_enum(v, c->end ? GTK_PACK_END : GTK_PACK_START);
    else
        g_value_set_boolean(v, id == 1 ? c->expand : id == 2 ? c->align : c->fixed);
}

static GtkCellAreaContext *area_context(GtkCellArea *a) {
    return g_object_new(GTK_TYPE_CELL_AREA_CONTEXT, "area", a, NULL);
}
static GtkCellAreaContext *area_copy(GtkCellArea *a, GtkCellAreaContext *x) {
    GtkCellAreaContext *n = area_context(a);
    C(n)->minimum_width = C(x)->minimum_width, C(n)->natural_width = C(x)->natural_width;
    C(n)->minimum_height = C(x)->minimum_height, C(n)->natural_height = C(x)->natural_height;
    C(n)->sizes = C(x)->sizes ? g_array_copy(C(x)->sizes) : NULL;
    return n;
}
static void area_dispose(GObject *o) {
    GtkCellArea *a = GTK_CELL_AREA(o);
    if (A(a)->edit_widget)
        g_signal_handlers_disconnect_by_data(A(a)->edit_widget, a);
    g_ptr_array_set_size(A(a)->cells, 0);
    G_OBJECT_CLASS(g_type_class_peek(G_TYPE_INITIALLY_UNOWNED))->dispose(o);
}
void gtk_cell_area__class_init(GtkCellAreaClass *c) {
    G_OBJECT_CLASS(c)->dispose = area_dispose;
    c->add = area_add;
    c->remove = area_remove;
    c->foreach = area_foreach;
    c->foreach_alloc = area_alloc;
    c->event = area_event;
    c->snapshot = area_snapshot;
    c->apply_attributes = area_apply;
    c->create_context = area_context;
    c->copy_context = area_copy;
    c->get_request_mode = area_mode;
    c->get_preferred_width = area_width;
    c->get_preferred_height = area_height;
    c->get_preferred_width_for_height = area_width_for;
    c->get_preferred_height_for_width = area_height_for;
    c->focus = area_focus;
    c->is_activatable = area_activatable;
    c->activate = area_activate;
}
void gtk_cell_area__init(GtkCellArea *a) {
    A(a)->cells = g_ptr_array_new_with_free_func(cell_free);
}
void gtk_cell_area__finalize(GtkCellArea *a) {
    g_ptr_array_unref(A(a)->cells);
    g_free(A(a)->path);
    g_clear_pointer(&A(a)->siblings, g_array_unref);
}
void gtk_cell_area_box__class_init(GtkCellAreaClass *k) {
    GtkCellAreaClass *c = GTK_CELL_AREA_CLASS(k);
    c->set_cell_property = box_set;
    c->get_cell_property = box_get;
    static const char *const names[] = {"expand", "align", "fixed-size"};
    for (int i = 0; i < 3; i++)
        gtk_cell_area_class_install_cell_property(
            c, i + 1, g_param_spec_boolean(names[i], NULL, NULL, i == 2, G_PARAM_READWRITE | G_PARAM_STATIC_STRINGS));
    gtk_cell_area_class_install_cell_property(c, 4, g_param_spec_enum("pack-type", NULL, NULL, GTK_TYPE_PACK_TYPE,
                                                                       GTK_PACK_START,
                                                                       G_PARAM_READWRITE | G_PARAM_STATIC_STRINGS));
}

/* ---- GtkCellLayout: everything that has an area ---- */

static void in_front(GtkCellLayout *l, GtkCellRenderer *r, gboolean expand) {
    pack(gtk_cell_layout_get_area(l), r, expand, FALSE, TRUE, FALSE);
}
static void behind(GtkCellLayout *l, GtkCellRenderer *r, gboolean expand) {
    pack(gtk_cell_layout_get_area(l), r, expand, FALSE, TRUE, TRUE);
}
static void layout_clear(GtkCellLayout *l) {
    GtkCellArea *a = gtk_cell_layout_get_area(l);
    while (A(a)->cells->len)
        gtk_cell_area_remove(a, ((Cell *) A(a)->cells->pdata[0])->r);
}
static void layout_link(GtkCellLayout *l, GtkCellRenderer *r, const char *name, int column) {
    gtk_cell_area_attribute_connect(gtk_cell_layout_get_area(l), r, name, column);
}
static void layout_func(GtkCellLayout *l, GtkCellRenderer *r, GtkCellLayoutDataFunc f, gpointer data, GDestroyNotify free) {
    kg_area_func(gtk_cell_layout_get_area(l), r, f, data, free, l);
}
static void layout_unlink(GtkCellLayout *l, GtkCellRenderer *r) {
    Cell *c = cell_of(gtk_cell_layout_get_area(l), r);
    if (c)
        g_array_set_size(c->links, 0);
}
static void layout_reorder(GtkCellLayout *l, GtkCellRenderer *r, int to) {
    GPtrArray *cells = A(gtk_cell_layout_get_area(l))->cells;
    guint at;
    Cell *c = cell_of(gtk_cell_layout_get_area(l), r);
    if (c && g_ptr_array_find(cells, c, &at)) {
        g_ptr_array_steal_index(cells, at);
        g_ptr_array_insert(cells, to < 0 || to > (int) cells->len ? -1 : to, c);
    }
}
static GList *layout_cells(GtkCellLayout *l) {
    GList *all = NULL;
    EACH(gtk_cell_layout_get_area(l), c)
        all = g_list_append(all, c->r);
    return all;
}
/* Anything that shows an area shows something else after a change of it. */
static void changed(GtkCellLayout *l) {
    if (GTK_IS_WIDGET(l))
        gtk_widget_queue_resize(GTK_WIDGET(l));
    else if (GTK_IS_TREE_VIEW_COLUMN(l))
        gtk_tree_view_column_queue_resize(GTK_TREE_VIEW_COLUMN(l));
    if (GTK_IS_COMBO_BOX(l))
        kg_combo_cells(GTK_COMBO_BOX(l));
}
void gtk_cell_layout_pack_start(GtkCellLayout *l, GtkCellRenderer *r, gboolean expand) {
    GTK_CELL_LAYOUT_GET_IFACE(l)->pack_start(l, r, expand);
    changed(l);
}
void gtk_cell_layout_pack_end(GtkCellLayout *l, GtkCellRenderer *r, gboolean expand) {
    GTK_CELL_LAYOUT_GET_IFACE(l)->pack_end(l, r, expand);
    changed(l);
}
void gtk_cell_layout_clear(GtkCellLayout *l) {
    GTK_CELL_LAYOUT_GET_IFACE(l)->clear(l);
    changed(l);
}
void gtk_cell_layout_add_attribute(GtkCellLayout *l, GtkCellRenderer *r, const char *name, int column) {
    GTK_CELL_LAYOUT_GET_IFACE(l)->add_attribute(l, r, name, column);
    changed(l);
}
void gtk_cell_layout_set_cell_data_func(GtkCellLayout *l, GtkCellRenderer *r, GtkCellLayoutDataFunc f, gpointer data,
                                        GDestroyNotify free) {
    GTK_CELL_LAYOUT_GET_IFACE(l)->set_cell_data_func(l, r, f, data, free);
    changed(l);
}
void gtk_cell_layout_clear_attributes(GtkCellLayout *l, GtkCellRenderer *r) {
    GTK_CELL_LAYOUT_GET_IFACE(l)->clear_attributes(l, r);
    changed(l);
}
void gtk_cell_layout_set_attributes(GtkCellLayout *l, GtkCellRenderer *r, ...) {
    va_list ap;
    gtk_cell_layout_clear_attributes(l, r);
    va_start(ap, r);
    for (const char *name; (name = va_arg(ap, const char *));)
        gtk_cell_layout_add_attribute(l, r, name, va_arg(ap, int));
    va_end(ap);
}
void gtk_cell_layout__default_init(GtkCellLayoutIface *f) {
    f->pack_start = in_front;
    f->pack_end = behind;
    f->clear = layout_clear;
    f->add_attribute = layout_link;
    f->set_cell_data_func = layout_func;
    f->clear_attributes = layout_unlink;
    f->reorder = layout_reorder;
    f->get_cells = layout_cells;
}
static GtkCellArea *area_itself(GtkCellLayout *l) {
    return GTK_CELL_AREA(l);
}
void gtk_cell_area__cell_layout(GtkCellLayoutIface *f) {
    f->get_area = area_itself;
}

/* ---- GtkCellView: the cells of one row ---- */

#define V(v) GTK_CELL_VIEW_P(v)

static GtkCellArea *view_area(GtkCellLayout *l) {
    GtkCellView *v = GTK_CELL_VIEW(l);
    if (!V(v)->cell_area)
        gtk_cell_view__put_cell_area(v, gtk_cell_area_box_new());
    return V(v)->cell_area;
}
static GtkCellAreaContext *view_context(GtkCellView *v) {
    if (!V(v)->cell_area_context) {
        GtkCellAreaContext *x = gtk_cell_area_create_context(view_area(GTK_CELL_LAYOUT(v)));
        gtk_cell_view__put_cell_area_context(v, x);
        g_object_unref(x);
        V(v)->own = TRUE;
    }
    return V(v)->cell_area_context;
}
static gboolean view_row(GtkCellView *v) {
    GtkTreeIter i;
    GtkTreePath *p = V(v)->row ? gtk_tree_row_reference_get_path(V(v)->row) : NULL;
    gboolean there = p && gtk_tree_model_get_iter(V(v)->model, &i, p);
    if (there)
        gtk_cell_area_apply_attributes(view_area(GTK_CELL_LAYOUT(v)), V(v)->model, &i, FALSE, FALSE);
    gtk_tree_path_free(p);
    return there;
}
static void view_measure(GtkWidget *w, GtkOrientation o, int f, int *min, int *nat, int *mb, int *nb) {
    GtkCellView *v = GTK_CELL_VIEW(w);
    GtkCellArea *a = view_area(GTK_CELL_LAYOUT(w));
    GtkCellAreaContext *x = view_context(v);
    GtkTreeIter i;
    if (V(v)->own)
        gtk_cell_area_context_reset(x);
    if (V(v)->fit_model && V(v)->model) {
        /* As big as the biggest row, so that it stays the same. */
        int n = 0;
        if (gtk_tree_model_get_iter_first(V(v)->model, &i))
            do {
                int m, k;
                gtk_cell_area_apply_attributes(a, V(v)->model, &i, FALSE, FALSE);
                area_measure(a, x, w, o, o == DOWN ? f : -1, &m, &k);
                *min = MAX(*min, m), *nat = MAX(*nat, k);
            } while (++n < 200 && gtk_tree_model_iter_next(V(v)->model, &i));
        view_row(v);
        return;
    }
    if (V(v)->model && !view_row(v)) {
        if (o == DOWN)
            *min = *nat = row_height(w, 1);
        return;
    }
    area_measure(a, x, w, o, o == DOWN ? f : -1, min, nat);
}
static void view_snapshot(GtkWidget *w, GtkSnapshot *g) {
    GtkCellView *v = GTK_CELL_VIEW(w);
    if (V(v)->model && !view_row(v))
        return;
    GdkRectangle in = {0, 0, gtk_widget_get_width(w), gtk_widget_get_height(w)};
    if (V(v)->own)
        gtk_cell_area_context_reset(view_context(v));
    gtk_cell_area_snapshot(view_area(GTK_CELL_LAYOUT(w)), view_context(v), w, g, &in, &in,
                           V(v)->draw_sensitive ? 0 : GTK_CELL_RENDERER_INSENSITIVE, FALSE);
}
static void view_changed(GtkTreeModel *m, GtkTreePath *p, GtkTreeIter *i, GtkCellView *v) {
    GtkTreePath *own = V(v)->row ? gtk_tree_row_reference_get_path(V(v)->row) : NULL;
    if (own && !gtk_tree_path_compare(own, p))
        gtk_widget_queue_resize(GTK_WIDGET(v));
    gtk_tree_path_free(own);
}
void gtk_cell_view__changed(GtkCellView *v, int prop) {
    if (prop == P_GTK_CELL_VIEW_MODEL) {
        if (V(v)->of)
            g_signal_handlers_disconnect_by_data(V(v)->of, v);
        g_clear_object(&V(v)->of);
        g_clear_pointer(&V(v)->row, gtk_tree_row_reference_free);
        if (V(v)->model) {
            V(v)->of = g_object_ref(V(v)->model);
            g_signal_connect(V(v)->of, "row-changed", G_CALLBACK(view_changed), v);
        }
    }
    gtk_widget_queue_resize(GTK_WIDGET(v));
}
void gtk_cell_view_set_displayed_row(GtkCellView *v, GtkTreePath *p) {
    g_return_if_fail(V(v)->model);
    g_clear_pointer(&V(v)->row, gtk_tree_row_reference_free);
    if (p)
        V(v)->row = gtk_tree_row_reference_new(V(v)->model, p);
    gtk_widget_queue_resize(GTK_WIDGET(v));
}
GtkTreePath *gtk_cell_view_get_displayed_row(GtkCellView *v) {
    return V(v)->row ? gtk_tree_row_reference_get_path(V(v)->row) : NULL;
}
static void view_dispose(GObject *o) {
    GtkCellView *v = GTK_CELL_VIEW(o);
    if (V(v)->of)
        g_signal_handlers_disconnect_by_data(V(v)->of, v);
    g_clear_object(&V(v)->of);
    g_clear_pointer(&V(v)->row, gtk_tree_row_reference_free);
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->dispose(o);
}
void gtk_cell_view__class_init(GtkWidgetClass *c) {
    GtkWidgetClass *w = GTK_WIDGET_CLASS(c);
    G_OBJECT_CLASS(c)->dispose = view_dispose;
    w->measure = view_measure;
    w->snapshot = view_snapshot;
    gtk_widget_class_set_css_name(w, "cellview");
}
void gtk_cell_view__init(GtkCellView *v) {
    V(v)->draw_sensitive = TRUE;
}
void gtk_cell_view__cell_layout(GtkCellLayoutIface *f) {
    f->get_area = view_area;
}
GtkWidget *gtk_cell_view_new_with_context(GtkCellArea *a, GtkCellAreaContext *x) {
    return g_object_new(GTK_TYPE_CELL_VIEW, "cell-area", a, "cell-area-context", x, NULL);
}
static GtkWidget *view_of(GtkCellRenderer *r, const char *prop, gconstpointer value) {
    GtkWidget *v = gtk_cell_view_new();
    g_object_set(r, prop, value, NULL);
    gtk_cell_layout_pack_start(GTK_CELL_LAYOUT(v), r, TRUE);
    return v;
}
GtkWidget *gtk_cell_view_new_with_text(const char *s) {
    return view_of(gtk_cell_renderer_text_new(), "text", s);
}
GtkWidget *gtk_cell_view_new_with_markup(const char *s) {
    return view_of(gtk_cell_renderer_text_new(), "markup", s);
}
GtkWidget *gtk_cell_view_new_with_texture(GdkTexture *t) {
    return view_of(gtk_cell_renderer_pixbuf_new(), "texture", t);
}
