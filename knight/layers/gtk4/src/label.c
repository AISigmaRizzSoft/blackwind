/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* GtkLabel and GtkInscription: text to read. */
#include "internal.h"
#include <math.h>
#include <string.h>

#define F(l) GTK_LABEL_P(l)

/* ---- Markup ---- */

typedef struct {
    int start, end; /* in bytes */
    char *uri, *title;
    gboolean visited;
} Link;

static void can_focus(GtkLabel *);
static void free_link(gpointer p) {
    g_free(((Link *) p)->uri);
    g_free(((Link *) p)->title);
}

typedef struct {
    GString *out;
    int length;
    GArray *links;
} Markup;

/* Pango knows everything but links, so they are taken out before. */
static void start(GMarkupParseContext *c, const char *name, const char **keys, const char **values, gpointer data,
                  GError **error) {
    Markup *m = data;
    if (!strcmp(name, "a")) {
        Link l = {m->length, m->length};
        for (; *keys; keys++, values++) {
            if (!strcmp(*keys, "href"))
                l.uri = g_strdup(*values);
            else if (!strcmp(*keys, "title"))
                l.title = g_strdup(*values);
        }
        g_array_append_val(m->links, l);
        g_string_append(m->out, "<span underline=\"single\">");
        return;
    }
    g_string_append_printf(m->out, "<%s", name);
    for (; *keys; keys++, values++) {
        char *v = g_markup_escape_text(*values, -1);
        g_string_append_printf(m->out, " %s=\"%s\"", *keys, v);
        g_free(v);
    }
    g_string_append_c(m->out, '>');
}
static void end(GMarkupParseContext *c, const char *name, gpointer data, GError **error) {
    Markup *m = data;
    if (!strcmp(name, "a")) {
        g_array_index(m->links, Link, m->links->len - 1).end = m->length;
        g_string_append(m->out, "</span>");
    } else {
        g_string_append_printf(m->out, "</%s>", name);
    }
}
static void text(GMarkupParseContext *c, const char *s, gsize n, gpointer data, GError **error) {
    Markup *m = data;
    char *v = g_markup_escape_text(s, n);
    g_string_append(m->out, v);
    g_free(v);
    m->length += n;
}

void kg_parse_markup(const char *markup, char **plain, GArray **links, PangoAttrList **attrs, GError **error) {
    static const GMarkupParser parser = {start, end, text, NULL, NULL};
    Markup m = {g_string_new(NULL), 0, g_array_new(FALSE, FALSE, sizeof(Link))};
    g_array_set_clear_func(m.links, free_link);
    *plain = NULL;
    *attrs = NULL;
    GMarkupParseContext *c = g_markup_parse_context_new(&parser, 0, &m, NULL);
    gboolean ok = g_markup_parse_context_parse(c, "<markup>", -1, error) &&
                  g_markup_parse_context_parse(c, markup, -1, error) &&
                  g_markup_parse_context_parse(c, "</markup>", -1, error) &&
                  pango_parse_markup(m.out->str, -1, 0, attrs, plain, NULL, error);
    (void) ok;
    g_markup_parse_context_free(c);
    g_string_free(m.out, TRUE);
    if (links)
        *links = m.links;
    else
        g_array_unref(m.links);
}

static uint32_t argb(const PangoColor *c) {
    return 0xff000000u | (uint32_t) (c->red >> 8) << 16 | (uint32_t) (c->green >> 8) << 8 | c->blue >> 8;
}

static int line_kind(PangoUnderline u) {
    switch (u) {
    case PANGO_UNDERLINE_NONE:
        return KN_LINE_NONE;
    case PANGO_UNDERLINE_DOUBLE:
    case PANGO_UNDERLINE_DOUBLE_LINE:
        return KN_LINE_DOUBLE;
    case PANGO_UNDERLINE_LOW:
        return KN_LINE_LOW;
    case PANGO_UNDERLINE_ERROR:
    case PANGO_UNDERLINE_ERROR_LINE:
        return KN_LINE_WAVE;
    default:
        return KN_LINE_SINGLE;
    }
}
GArray *kg_spans_of(PangoAttrList *attrs, float font_size) {
    GArray *out = g_array_new(FALSE, FALSE, sizeof(KnSpan));
    PangoAttrIterator *i = attrs ? pango_attr_list_get_iterator(attrs) : NULL;
    if (!i)
        return out;
    do {
        KnSpan s = {sizeof s, .weight = -1, .italic = -1};
        pango_attr_iterator_range(i, &s.start, &s.end);
        GSList *all = pango_attr_iterator_get_attrs(i);
        double scale = 1;
        for (GSList *a = all; a; a = a->next) {
            PangoAttribute *v = a->data;
            const PangoFontDescription *f;
            switch ((int) v->klass->type) {
            case PANGO_ATTR_WEIGHT:
                s.weight = ((PangoAttrInt *) v)->value;
                break;
            case PANGO_ATTR_STYLE:
                s.italic = ((PangoAttrInt *) v)->value != PANGO_STYLE_NORMAL;
                break;
            case PANGO_ATTR_UNDERLINE:
                s.underline = line_kind(((PangoAttrInt *) v)->value);
                break;
            case PANGO_ATTR_UNDERLINE_COLOR:
                s.underline_color = argb(&((PangoAttrColor *) v)->color);
                break;
            case PANGO_ATTR_OVERLINE:
                s.overline = ((PangoAttrInt *) v)->value != PANGO_OVERLINE_NONE;
                break;
            case PANGO_ATTR_RISE:
                s.rise += ((PangoAttrInt *) v)->value / (double) PANGO_SCALE / font_size;
                break;
            case PANGO_ATTR_BASELINE_SHIFT: {
                int by = ((PangoAttrInt *) v)->value;
                s.rise += by == PANGO_BASELINE_SHIFT_SUPERSCRIPT ? 0.48 : by == PANGO_BASELINE_SHIFT_SUBSCRIPT ? -0.14
                          : by > 1024 || by < -1024 ? by / (double) PANGO_SCALE / font_size : 0;
                break;
            }
            case PANGO_ATTR_FONT_SCALE:
                if (((PangoAttrInt *) v)->value != PANGO_FONT_SCALE_NONE)
                    scale *= ((PangoAttrInt *) v)->value == PANGO_FONT_SCALE_SMALL_CAPS ? 0.8 : 0.65;
                break;
            case PANGO_ATTR_LETTER_SPACING:
                s.spacing = ((PangoAttrInt *) v)->value / (double) PANGO_SCALE / font_size;
                break;
            case PANGO_ATTR_LINE_HEIGHT:
                s.high = ((PangoAttrFloat *) v)->value;
                break;
            case PANGO_ATTR_STRIKETHROUGH:
                s.strike = ((PangoAttrInt *) v)->value;
                break;
            case PANGO_ATTR_SCALE:
                scale *= ((PangoAttrFloat *) v)->value;
                break;
            case PANGO_ATTR_SIZE:
                scale = ((PangoAttrSize *) v)->size / (double) PANGO_SCALE * 96 / 72 / font_size;
                break;
            case PANGO_ATTR_ABSOLUTE_SIZE:
                scale = ((PangoAttrSize *) v)->size / (double) PANGO_SCALE / font_size;
                break;
            case PANGO_ATTR_FAMILY:
                s.family = g_intern_string(((PangoAttrString *) v)->value);
                break;
            case PANGO_ATTR_FONT_DESC:
                f = ((PangoAttrFontDesc *) v)->desc;
                if (pango_font_description_get_set_fields(f) & PANGO_FONT_MASK_WEIGHT)
                    s.weight = pango_font_description_get_weight(f);
                if (pango_font_description_get_set_fields(f) & PANGO_FONT_MASK_STYLE)
                    s.italic = pango_font_description_get_style(f) != PANGO_STYLE_NORMAL;
                if (pango_font_description_get_set_fields(f) & PANGO_FONT_MASK_FAMILY)
                    s.family = g_intern_string(pango_font_description_get_family(f));
                if (pango_font_description_get_size(f) > 0)
                    scale = pango_font_description_get_size(f) / (double) PANGO_SCALE *
                            (pango_font_description_get_size_is_absolute(f) ? 1 : 96.0 / 72) / font_size;
                break;
            case PANGO_ATTR_FOREGROUND:
                s.color = argb(&((PangoAttrColor *) v)->color);
                break;
            case PANGO_ATTR_BACKGROUND:
                s.background = argb(&((PangoAttrColor *) v)->color);
                break;
            }
        }
        if (scale != 1)
            s.scale = scale;
        if (all)
            g_array_append_val(out, s);
        g_slist_free_full(all, (GDestroyNotify) pango_attribute_destroy);
    } while (pango_attr_iterator_next(i));
    pango_attr_iterator_destroy(i);
    return out;
}

/* "_Open" is "Open", with O as its key. "__" is one that is meant. */
char *kg_strip_mnemonic(const char *s, gunichar *key, int *at) {
    GString *out = g_string_new(NULL);
    gunichar own;
    if (!key)
        key = &own;
    *key = 0;
    for (; *s; s = g_utf8_next_char(s)) {
        if (*s == '_' && s[1]) {
            s++;
            if (*s != '_' && !*key) {
                *key = g_unichar_tolower(g_utf8_get_char(s));
                if (at)
                    *at = out->len;
            }
        }
        g_string_append_len(out, s, g_utf8_next_char(s) - s);
    }
    return g_string_free(out, FALSE);
}

/* ---- What the engine shows ---- */

static uint32_t part_of(uint32_t color, double alpha) {
    return (color & 0xffffff) | (uint32_t) ((color >> 24) * alpha) << 24;
}
static int bytes_in(const char *s, int chars) {
    return g_utf8_offset_to_pointer(s, chars) - s;
}
static void show_spans(GtkLabel *l) {
    GtkLabelFields *f = F(l);
    PangoAttrList *all = f->markup_attrs ? pango_attr_list_copy(f->markup_attrs) : pango_attr_list_new();
    if (f->attributes) {
        PangoAttrIterator *i = pango_attr_list_get_iterator(f->attributes);
        do {
            GSList *a = pango_attr_iterator_get_attrs(i);
            for (GSList *n = a; n; n = n->next)
                pango_attr_list_insert_before(all, n->data);
            g_slist_free(a);
        } while (pango_attr_iterator_next(i));
        pango_attr_iterator_destroy(i);
    }
    GArray *spans = kg_spans_of(all, kg_css(GTK_WIDGET(l))->font_size);
    int length = f->shown ? strlen(f->shown) : 0;
    for (guint i = 0; i < spans->len; i++) {
        KnSpan *s = &g_array_index(spans, KnSpan, i);
        s->end = MIN(s->end, length);
        s->start = MIN(s->start, s->end);
    }
    uint32_t accent = 0;
    for (guint i = 0; f->links && i < f->links->len; i++) {
        const Link *k = &g_array_index(f->links, Link, i);
        KnSpan s = {sizeof s, .start = k->start, .end = k->end, .weight = -1, .italic = -1};
        if (kn_color("accent_color", &accent))
            s.color = accent;
        if ((int) i == f->link && gtk_widget_has_visible_focus(GTK_WIDGET(l)))
            s.background = part_of(accent, 0.25);
        g_array_prepend_val(spans, s);
    }
    if (f->sel_from != f->sel_to && f->selectable) {
        KnSpan s = {sizeof s, .weight = -1, .italic = -1};
        s.start = bytes_in(f->shown, MIN(f->sel_from, f->sel_to));
        s.end = bytes_in(f->shown, MAX(f->sel_from, f->sel_to));
        if (kn_color("accent_bg_color", &accent))
            s.background = part_of(accent, gtk_widget_has_focus(GTK_WIDGET(l)) ? 0.5 : 0.3);
        g_array_append_val(spans, s);
    }
    kn_set_spans(kg_node(GTK_WIDGET(l)), (KnSpan *) spans->data, spans->len);
    g_array_unref(spans);
    pango_attr_list_unref(all);
    gtk_widget_queue_draw(GTK_WIDGET(l));
}

static void show_lines(GtkLabel *l) {
    GtkLabelFields *f = F(l);
    KnLines n = {sizeof n, f->wrap && !f->single_line_mode, f->wrap_mode != PANGO_WRAP_WORD, KN_CUT_NOTHING, 0, f->xalign, f->yalign};
    static const int cuts[] = {KN_CUT_NOTHING, KN_CUT_START, KN_CUT_MIDDLE, KN_CUT_END};
    n.cut = cuts[f->ellipsize];
    n.most = f->single_line_mode ? 1 : f->ellipsize || f->lines > 0 ? (f->wrap ? MAX(f->lines, 0) : 1) : 0;
    if (f->wrap && f->ellipsize && f->lines <= 0)
        n.most = 1;
    if (strchr(f->shown ? f->shown : "", '\n') && !f->wrap && !f->single_line_mode)
        n.most = 0;
    n.justify = f->justify == GTK_JUSTIFY_CENTER ? 0.5 : f->justify == GTK_JUSTIFY_RIGHT ? 1 : 0;
    if (n.wrap)
        n.x = MAX(n.x, n.justify);
    if (gtk_widget_get_direction(GTK_WIDGET(l)) == GTK_TEXT_DIR_RTL) {
        n.x = 1 - n.x;
        if (f->justify != GTK_JUSTIFY_CENTER)
            n.justify = 1 - n.justify;
    }
    kn_set_lines(kg_node(GTK_WIDGET(l)), &n);
}

/* Something can be done in it with the keyboard. */
static void can_focus(GtkLabel *l) {
    gtk_widget_set_focusable(GTK_WIDGET(l), F(l)->selectable || (F(l)->links && F(l)->links->len));
}

static void rebuild(GtkLabel *l) {
    GtkLabelFields *f = F(l);
    const char *from = f->label ? f->label : "";
    char *plain = NULL;
    GError *error = NULL;
    GtkWidget *old = f->mnemonic_widget;
    g_clear_pointer(&f->markup_attrs, pango_attr_list_unref);
    g_clear_pointer(&f->links, g_array_unref);
    f->mnemonic = 0;
    if (f->use_markup) {
        /* The _ is not in names of tags or their values if it is written well. */
        char *stripped = f->use_underline ? kg_strip_mnemonic(from, &f->mnemonic, NULL) : g_strdup(from);
        kg_parse_markup(stripped, &plain, &f->links, &f->markup_attrs, &error);
        g_free(stripped);
        if (error) {
            g_warning("Failed to set text '%s' from markup due to error parsing markup: %s", from, error->message);
            g_error_free(error);
        }
    } else if (f->use_underline) {
        plain = kg_strip_mnemonic(from, &f->mnemonic, NULL);
    } else {
        plain = g_strdup(from);
    }
    g_free(f->shown);
    f->shown = plain ? plain : g_strdup("");
    if (!g_utf8_validate(f->shown, -1, NULL)) {
        char *valid = g_utf8_make_valid(f->shown, -1);
        g_free(f->shown);
        f->shown = valid;
    }
    gtk_label__put_mnemonic_keyval(l, f->mnemonic ? gdk_unicode_to_keyval(f->mnemonic) : GDK_KEY_VoidSymbol);
    (void) old;
    kn_set_text(kg_node(GTK_WIDGET(l)), f->shown);
    f->sel_from = f->sel_to = 0;
    f->link = f->links && f->links->len ? 0 : -1;
    kg_class_if(GTK_WIDGET(l), "link", f->link >= 0);
    can_focus(l);
    show_spans(l);
    show_lines(l);
    g_clear_object(&f->pango_layout);
    gtk_widget_queue_resize(GTK_WIDGET(l));
}

/* ---- Sizes ---- */

static GtkSizeRequestMode mode(GtkWidget *w) {
    return F(w)->wrap ? GTK_SIZE_REQUEST_HEIGHT_FOR_WIDTH : GTK_SIZE_REQUEST_CONSTANT_SIZE;
}

static void measure(GtkWidget *w, GtkOrientation o, int size, int *min, int *nat, int *mb, int *nb) {
    GtkLabelFields *f = F(w);
    KnNode n = kg_node(w);
    float word, all, each = kn_width_of(n, "0000000000") / 10;
    kn_text_widths(n, &word, &all);
    if (o == GTK_ORIENTATION_HORIZONTAL) {
        float want = all, least = all;
        if (f->ellipsize)
            least = MIN(all, kn_width_of(n, "…") + 2 * each);
        else if (f->wrap)
            least = f->wrap_mode == PANGO_WRAP_WORD ? word : MIN(word, each * 3);
        if (f->max_width_chars >= 0 && (f->wrap || f->ellipsize))
            want = MIN(all, MAX(f->max_width_chars, f->width_chars) * each);
        if (f->width_chars >= 0) {
            want = MAX(want, f->width_chars * each);
            if (f->wrap || f->ellipsize)
                least = MAX(least, f->width_chars * each);
        }
        if (f->wrap && !f->ellipsize && f->natural_wrap_mode != GTK_NATURAL_WRAP_NONE)
            want = MAX(want, least);
        *min = ceilf(least);
        *nat = MAX(*min, (int) ceilf(want));
        return;
    }
    float tw, th, base;
    gboolean any = f->wrap && size < 0;
    if (any) {
        /* As high as at its natural width. */
        int a, b;
        measure(w, GTK_ORIENTATION_HORIZONTAL, -1, &a, &b, mb, nb);
        size = b;
    }
    kn_text_size(n, size >= 0 && (f->wrap || f->ellipsize) ? size : -1, &tw, &th, &base);
    if (!f->shown || !*f->shown)
        kn_line(n, &th, &base);
    *min = *nat = ceilf(th);
    *mb = *nb = roundf(base);
    if (any && f->shown && *f->shown) {
        /* With enough room, only the line breaks in the text itself count. */
        kn_text_size(n, -1, &tw, &th, &base);
        *min = MIN(*min, ceilf(th));
        *mb = roundf(base);
    }
}

/* ---- Links ---- */

static Link *link_at(GtkLabel *l, double x, double y) {
    GtkLabelFields *f = F(l);
    if (!f->links || !f->links->len || !gtk_widget_contains(GTK_WIDGET(l), x, y))
        return NULL;
    int at = kn_text_at(kg_node(GTK_WIDGET(l)), x, y);
    for (guint i = 0; i < f->links->len; i++) {
        Link *k = &g_array_index(f->links, Link, i);
        if (at >= k->start && at < k->end)
            return k;
    }
    return NULL;
}
static void use_link(GtkLabel *l, Link *k) {
    gboolean done = FALSE;
    char *uri = g_strdup(k->uri);
    k->visited = TRUE;
    g_signal_emit_by_name(l, "activate-link", uri, &done);
    g_free(uri);
}

/* ---- Selecting ---- */

static int length_of(GtkLabel *l) {
    return g_utf8_strlen(F(l)->shown, -1);
}
static void pick(GtkLabel *l, int from, int to) {
    GtkLabelFields *f = F(l);
    int n = length_of(l);
    from = from < 0 ? n : MIN(from, n), to = to < 0 ? n : MIN(to, n);
    if (from == f->sel_from && to == f->sel_to)
        return;
    f->sel_from = from, f->sel_to = to;
    if (f->selectable && from != to) {
        char *s = g_utf8_substring(f->shown, MIN(from, to), MAX(from, to));
        gdk_clipboard_set_text(gtk_widget_get_primary_clipboard(GTK_WIDGET(l)), s);
        g_free(s);
    }
    gtk_widget_action_set_enabled(GTK_WIDGET(l), "clipboard.copy", from != to);
    show_spans(l);
}
static int char_at(GtkLabel *l, double x, double y) {
    return g_utf8_pointer_to_offset(F(l)->shown, F(l)->shown + kn_text_at(kg_node(GTK_WIDGET(l)), x, y));
}
static gboolean in_word(GtkLabel *l, int at) {
    gunichar c = g_utf8_get_char(g_utf8_offset_to_pointer(F(l)->shown, at));
    return g_unichar_isalnum(c) || c == '_';
}
/* The start of a word before it, or the end of one after it */
static int word_from(GtkLabel *l, int at, int way) {
    int n = length_of(l);
#define NEXT (way > 0 ? at : at - 1)
#define MORE (way > 0 ? at < n : at > 0)
    while (MORE && !in_word(l, NEXT))
        at += way;
    while (MORE && in_word(l, NEXT))
        at += way;
#undef NEXT
#undef MORE
    return at;
}
static void copy(GtkLabel *l) {
    GtkLabelFields *f = F(l);
    if (!f->selectable || f->sel_from == f->sel_to)
        return;
    char *s = g_utf8_substring(f->shown, MIN(f->sel_from, f->sel_to), MAX(f->sel_from, f->sel_to));
    gdk_clipboard_set_text(gtk_widget_get_clipboard(GTK_WIDGET(l)), s);
    g_free(s);
}
static void move_cursor(GtkLabel *l, GtkMovementStep step, int by, gboolean select) {
    GtkLabelFields *f = F(l);
    if (!f->selectable)
        return;
    int to = f->sel_to, n = length_of(l);
    /* Without selecting, it goes to the end of what is selected first. */
    if (!select && f->sel_from != f->sel_to && step == GTK_MOVEMENT_VISUAL_POSITIONS)
        to = by < 0 ? MIN(f->sel_from, f->sel_to) : MAX(f->sel_from, f->sel_to);
    else if (step == GTK_MOVEMENT_LOGICAL_POSITIONS || step == GTK_MOVEMENT_VISUAL_POSITIONS)
        to = CLAMP(to + by, 0, n);
    else if (step == GTK_MOVEMENT_WORDS)
        for (int i = 0; i < ABS(by); i++)
            to = word_from(l, to, by < 0 ? -1 : 1);
    else
        to = by < 0 ? 0 : n;
    pick(l, select ? f->sel_from : to, to);
}
static void label_action(GtkWidget *w, const char *name, GVariant *arg) {
    GtkLabel *l = GTK_LABEL(w);
    GArray *links = F(l)->links;
    if (!strcmp(name, "clipboard.copy"))
        g_signal_emit_by_name(l, "copy-clipboard");
    else if (!strcmp(name, "selection.select-all"))
        pick(l, 0, -1);
    else if (links && F(l)->menu_link >= 0 && F(l)->menu_link < (int) links->len) {
        Link *k = &g_array_index(links, Link, F(l)->menu_link);
        if (!strcmp(name, "link.open"))
            use_link(l, k);
        else
            gdk_clipboard_set_text(gtk_widget_get_clipboard(w), k->uri);
    }
}
static void context_menu(GtkLabel *l, double x, double y) {
    GtkLabelFields *f = F(l);
    Link *k = link_at(l, x, y);
    if (!k && !f->selectable)
        return;
    f->menu_link = k ? (int) (k - (Link *) f->links->data) : -1;
    GMenu *all = g_menu_new(), *part = g_menu_new();
    if (k) {
        g_menu_append(part, "_Open Link", "link.open");
        g_menu_append(part, "Copy _Link Address", "link.copy");
    } else {
        g_menu_append(part, "_Copy", "clipboard.copy");
        g_menu_append(part, "Select _All", "selection.select-all");
    }
    g_menu_append_section(all, NULL, G_MENU_MODEL(part));
    if (f->extra_menu)
        g_menu_append_section(all, NULL, f->extra_menu);
    if (!f->menu) {
        f->menu = gtk_popover_menu_new_from_model(NULL);
        gtk_popover_set_has_arrow(GTK_POPOVER(f->menu), FALSE);
        gtk_popover_set_position(GTK_POPOVER(f->menu), GTK_POS_BOTTOM);
        gtk_widget_set_halign(f->menu, GTK_ALIGN_START);
        gtk_widget_set_parent(f->menu, GTK_WIDGET(l));
    }
    gtk_popover_menu_set_menu_model(GTK_POPOVER_MENU(f->menu), G_MENU_MODEL(all));
    g_object_unref(part);
    g_object_unref(all);
    gtk_popover_set_pointing_to(GTK_POPOVER(f->menu), &(GdkRectangle) {x, y, 1, 1});
    gtk_popover_popup(GTK_POPOVER(f->menu));
}

static void pressed(GtkGestureClick *g, int n, double x, double y, GtkLabel *l) {
    GtkLabelFields *f = F(l);
    guint button = gtk_gesture_single_get_current_button(GTK_GESTURE_SINGLE(g));
    Link *k = link_at(l, x, y);
    f->dragging = f->dragged = FALSE;
    if (button == GDK_BUTTON_SECONDARY && (k || f->selectable)) {
        gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
        context_menu(l, x, y);
        return;
    }
    if (button != GDK_BUTTON_PRIMARY || (!k && !f->selectable)) {
        gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_DENIED);
        return;
    }
    gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
    if (k)
        f->link = k - (Link *) f->links->data;
    f->quiet = TRUE;
    gtk_widget_grab_focus(GTK_WIDGET(l));
    f->quiet = FALSE;
    if (!f->selectable)
        return;
    int at = char_at(l, x, y);
    gboolean shift = gtk_event_controller_get_current_event_state(GTK_EVENT_CONTROLLER(g)) & GDK_SHIFT_MASK;
    if (n % 3 == 2) {
        int from = at, to = at, all = length_of(l);
        while (from > 0 && in_word(l, from - 1))
            from--;
        while (to < all && in_word(l, to))
            to++;
        pick(l, from, to == from ? MIN(to + 1, all) : to);
    } else if (n % 3 == 0) {
        pick(l, 0, -1);
    } else {
        pick(l, shift ? f->sel_from : at, at);
        f->dragging = TRUE;
    }
}
static void moved(GtkGesture *g, GdkEventSequence *s, GtkLabel *l) {
    double x, y;
    if (!F(l)->dragging || !gtk_gesture_get_point(g, s, &x, &y))
        return;
    int to = char_at(l, x, y);
    F(l)->dragged |= to != F(l)->sel_from;
    pick(l, F(l)->sel_from, to);
}
static void released(GtkGestureClick *g, int n, double x, double y, GtkLabel *l) {
    Link *k = link_at(l, x, y);
    F(l)->dragging = FALSE;
    if (k && !F(l)->dragged && gtk_gesture_single_get_current_button(GTK_GESTURE_SINGLE(g)) == GDK_BUTTON_PRIMARY)
        use_link(l, k);
}
static void motion(GtkEventControllerMotion *c, double x, double y, GtkLabel *l) {
    if (F(l)->links && F(l)->links->len)
        gtk_widget_set_cursor_from_name(GTK_WIDGET(l), link_at(l, x, y) ? "pointer" : F(l)->selectable ? "text" : NULL);
}

/* ---- With the keyboard ---- */

static gboolean label_focus(GtkWidget *w, GtkDirectionType way) {
    GtkLabelFields *f = F(w);
    int n = f->links ? f->links->len : 0;
    if (!gtk_widget_get_focusable(w))
        return FALSE;
    gboolean on = way == GTK_DIR_TAB_FORWARD || way == GTK_DIR_RIGHT || way == GTK_DIR_DOWN;
    if (!gtk_widget_is_focus(w)) {
        if (n)
            f->link = on ? 0 : n - 1;
        return gtk_widget_grab_focus(w);
    }
    /* From one link to the next */
    int to = f->link + (on ? 1 : -1);
    if (!n || to < 0 || to >= n)
        return FALSE;
    f->link = to;
    show_spans(GTK_LABEL(w));
    return TRUE;
}
static gboolean label_grab(GtkWidget *w) {
    gboolean had = gtk_widget_is_focus(w);
    if (!GTK_WIDGET_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->grab_focus(w))
        return FALSE;
    if (F(w)->selectable && !had && !F(w)->quiet && (!F(w)->links || !F(w)->links->len))
        pick(GTK_LABEL(w), 0, -1);
    return TRUE;
}
static void state_changed(GtkWidget *w, GtkStateFlags old) {
    GtkLabelFields *f = F(w);
    if ((old ^ gtk_widget_get_state_flags(w)) & (GTK_STATE_FLAG_FOCUSED | GTK_STATE_FLAG_FOCUS_VISIBLE) &&
        (f->link >= 0 || f->sel_from != f->sel_to))
        show_spans(GTK_LABEL(w));
}
static void use_current(GtkLabel *l) {
    if (F(l)->links && F(l)->link >= 0 && F(l)->link < (int) F(l)->links->len)
        use_link(l, &g_array_index(F(l)->links, Link, F(l)->link));
    else
        gtk_widget_activate_default(GTK_WIDGET(l));
}
static gboolean activate_link(GtkLabel *l, const char *uri) {
    GtkRoot *r = gtk_widget_get_root(GTK_WIDGET(l));
    gtk_show_uri(GTK_IS_WINDOW(r) ? GTK_WINDOW(r) : NULL, uri, GDK_CURRENT_TIME);
    return TRUE;
}
const char *gtk_label_get_current_uri(GtkLabel *l) {
    double x, y;
    KgWindow *w = kg_pointer_window(&x, &y);
    if (!w || w != kg_window_of(GTK_WIDGET(l)))
        return NULL;
    gtk_widget_translate_coordinates(w->widget, GTK_WIDGET(l), x, y, &x, &y);
    Link *k = link_at(l, x, y);
    return k ? k->uri : NULL;
}

/* ---- The rest ---- */

static gboolean mnemonic_activate(GtkWidget *w, gboolean cycling) {
    return F(w)->mnemonic_widget ? gtk_widget_mnemonic_activate(F(w)->mnemonic_widget, cycling) : FALSE;
}

void gtk_label__changed(GtkLabel *l, int prop) {
    switch (prop) {
    case P_GTK_LABEL_LABEL:
    case P_GTK_LABEL_USE_MARKUP:
    case P_GTK_LABEL_USE_UNDERLINE:
        rebuild(l);
        break;
    case P_GTK_LABEL_ATTRIBUTES:
        show_spans(l);
        gtk_widget_queue_resize(GTK_WIDGET(l));
        break;
    case P_GTK_LABEL_MNEMONIC_WIDGET:
    case P_GTK_LABEL_MNEMONIC_KEYVAL:
    case P_GTK_LABEL_EXTRA_MENU:
        break;
    case P_GTK_LABEL_SELECTABLE:
        can_focus(l);
        gtk_widget_set_cursor_from_name(GTK_WIDGET(l), F(l)->selectable ? "text" : NULL);
        gtk_widget_action_set_enabled(GTK_WIDGET(l), "selection.select-all", F(l)->selectable);
        pick(l, 0, 0);
        break;
    default:
        show_lines(l);
        gtk_widget_queue_resize(GTK_WIDGET(l));
    }
}

static void set_all(GtkLabel *l, const char *s, gboolean markup, gboolean underline) {
    GtkLabelFields *f = F(l);
    if (f->use_markup == markup && f->use_underline == underline && !g_strcmp0(f->label, s))
        return;
    g_object_freeze_notify(G_OBJECT(l));
    /* Not before all three are what they should be, since the old text may not be valid markup. */
    char *old = f->label;
    f->label = NULL;
    f->use_markup = markup != FALSE;
    f->use_underline = underline != FALSE;
    g_free(old);
    if (!gtk_label__put_label(l, KG_CONST(s ? s : "")))
        rebuild(l);
    g_object_notify_by_pspec(G_OBJECT(l), gtk_label__props[P_GTK_LABEL_USE_MARKUP]);
    g_object_thaw_notify(G_OBJECT(l));
}
GtkWidget *gtk_label_new(const char *s) {
    GtkWidget *l = g_object_new(GTK_TYPE_LABEL, NULL);
    if (s && *s)
        gtk_label_set_text(GTK_LABEL(l), s);
    return l;
}
GtkWidget *gtk_label_new_with_mnemonic(const char *s) {
    GtkWidget *l = g_object_new(GTK_TYPE_LABEL, NULL);
    gtk_label_set_text_with_mnemonic(GTK_LABEL(l), s);
    return l;
}
void gtk_label_set_text(GtkLabel *l, const char *s) {
    set_all(l, s, FALSE, FALSE);
}
void gtk_label_set_markup(GtkLabel *l, const char *s) {
    set_all(l, s, TRUE, FALSE);
}
void gtk_label_set_text_with_mnemonic(GtkLabel *l, const char *s) {
    set_all(l, s, FALSE, TRUE);
}
void gtk_label_set_markup_with_mnemonic(GtkLabel *l, const char *s) {
    set_all(l, s, TRUE, TRUE);
}
const char *gtk_label_get_text(GtkLabel *l) {
    return F(l)->shown ? F(l)->shown : "";
}
void gtk_label_select_region(GtkLabel *l, int from, int to) {
    pick(l, from, to);
}
gboolean gtk_label_get_selection_bounds(GtkLabel *l, int *from, int *to) {
    if (from)
        *from = MIN(F(l)->sel_from, F(l)->sel_to);
    if (to)
        *to = MAX(F(l)->sel_from, F(l)->sel_to);
    return F(l)->sel_from != F(l)->sel_to;
}
PangoLayout *gtk_label_get_layout(GtkLabel *l) {
    if (!F(l)->pango_layout) {
        F(l)->pango_layout = gtk_widget_create_pango_layout(GTK_WIDGET(l), gtk_label_get_text(l));
        if (F(l)->markup_attrs)
            pango_layout_set_attributes(F(l)->pango_layout, F(l)->markup_attrs);
    }
    if (F(l)->wrap)
        pango_layout_set_width(F(l)->pango_layout, W(l)->width * PANGO_SCALE);
    return F(l)->pango_layout;
}
void gtk_label_get_layout_offsets(GtkLabel *l, int *x, int *y) {
    if (x)
        *x = 0;
    if (y)
        *y = 0;
}

void gtk_label__init(GtkLabel *l) {
    GtkWidget *w = GTK_WIDGET(l);
    F(l)->shown = g_strdup("");
    F(l)->mnemonic_keyval = GDK_KEY_VoidSymbol;
    GtkGesture *g = gtk_gesture_click_new();
    g_signal_connect(g, "pressed", G_CALLBACK(pressed), l);
    g_signal_connect(g, "released", G_CALLBACK(released), l);
    g_signal_connect(g, "update", G_CALLBACK(moved), l);
    gtk_gesture_single_set_button(GTK_GESTURE_SINGLE(g), 0);
    F(l)->link = F(l)->menu_link = -1;
    gtk_widget_add_controller(w, GTK_EVENT_CONTROLLER(g));
    GtkEventController *m = gtk_event_controller_motion_new();
    g_signal_connect(m, "motion", G_CALLBACK(motion), l);
    gtk_widget_add_controller(w, m);
}
void gtk_label__finalize(GtkLabel *l) {
    GtkLabelFields *f = F(l);
    g_free(f->shown);
    g_clear_pointer(&f->markup_attrs, pango_attr_list_unref);
    g_clear_pointer(&f->links, g_array_unref);
    g_clear_object(&f->pango_layout);
}
/* Only where there is a cursor to move; elsewhere the arrows go to other widgets. */
static gboolean key_moves(GtkWidget *w, GVariant *args, gpointer data) {
    int step, by;
    gboolean select;
    g_variant_get(args, "(iib)", &step, &by, &select);
    if (!F(w)->selectable)
        return FALSE;
    g_signal_emit_by_name(w, "move-cursor", step, by, select);
    return TRUE;
}
/* Sizes in it are for a size of the font. */
static void css_changed(GtkWidget *w, GtkCssStyleChange *c) {
    if (F(w)->markup_attrs || F(w)->attributes || F(w)->sel_from != F(w)->sel_to)
        show_spans(GTK_LABEL(w));
}
void gtk_label__class_init(GtkWidgetClass *o) {
    GtkWidgetClass *c = GTK_WIDGET_CLASS(o);
    c->get_request_mode = mode;
    c->measure = measure;
    c->mnemonic_activate = mnemonic_activate;
    c->css_changed = css_changed;
    c->focus = label_focus;
    c->grab_focus = label_grab;
    c->state_flags_changed = state_changed;
    static const char *const actions[] = {"clipboard.copy", "selection.select-all", "link.open", "link.copy"};
    for (guint i = 0; i < G_N_ELEMENTS(actions); i++)
        gtk_widget_class_install_action(c, actions[i], NULL, label_action);
    static const struct {
        guint key;
        GdkModifierType with;
        GtkMovementStep step;
        int by;
    } moves[] = {
        {GDK_KEY_Left, 0, GTK_MOVEMENT_VISUAL_POSITIONS, -1},     {GDK_KEY_Right, 0, GTK_MOVEMENT_VISUAL_POSITIONS, 1},
        {GDK_KEY_Left, GDK_CONTROL_MASK, GTK_MOVEMENT_WORDS, -1}, {GDK_KEY_Right, GDK_CONTROL_MASK, GTK_MOVEMENT_WORDS, 1},
        {GDK_KEY_Home, 0, GTK_MOVEMENT_DISPLAY_LINE_ENDS, -1},    {GDK_KEY_End, 0, GTK_MOVEMENT_DISPLAY_LINE_ENDS, 1},
        {GDK_KEY_Home, GDK_CONTROL_MASK, GTK_MOVEMENT_BUFFER_ENDS, -1},
        {GDK_KEY_End, GDK_CONTROL_MASK, GTK_MOVEMENT_BUFFER_ENDS, 1},
    };
    for (guint i = 0; i < G_N_ELEMENTS(moves); i++) {
        gtk_widget_class_add_binding_signal(c, moves[i].key, moves[i].with | GDK_SHIFT_MASK, "move-cursor", "(iib)",
                                            moves[i].step, moves[i].by, TRUE);
        gtk_widget_class_add_binding(c, moves[i].key, moves[i].with, key_moves, "(iib)", moves[i].step, moves[i].by, FALSE);
    }
    gtk_widget_class_add_binding_signal(c, GDK_KEY_c, GDK_CONTROL_MASK, "copy-clipboard", NULL);
    gtk_widget_class_add_binding_action(c, GDK_KEY_a, GDK_CONTROL_MASK, "selection.select-all", NULL);
    static const guint enter[] = {GDK_KEY_Return, GDK_KEY_KP_Enter, GDK_KEY_ISO_Enter};
    for (guint i = 0; i < G_N_ELEMENTS(enter); i++)
        gtk_widget_class_add_binding_signal(c, enter[i], 0, "activate-current-link", NULL);
    g_signal_override_class_handler("move-cursor", G_TYPE_FROM_CLASS(c), G_CALLBACK(move_cursor));
    g_signal_override_class_handler("copy-clipboard", G_TYPE_FROM_CLASS(c), G_CALLBACK(copy));
    g_signal_override_class_handler("activate-current-link", G_TYPE_FROM_CLASS(c), G_CALLBACK(use_current));
    gtk_widget_class_set_css_name(c, "label");
    gtk_widget_class_set_accessible_role(c, GTK_ACCESSIBLE_ROLE_LABEL);
    g_signal_override_class_handler("activate-link", G_TYPE_FROM_CLASS(c), G_CALLBACK(activate_link));
}

/* ---- GtkInscription: as large as it is told to be, whatever the text ---- */

#define I(l) GTK_INSCRIPTION_P(l)

static void inscription_show(GtkInscription *l) {
    GtkInscriptionFields *f = I(l);
    KnNode n = kg_node(GTK_WIDGET(l));
    static const int cuts[] = {KN_CUT_NOTHING, KN_CUT_START, KN_CUT_MIDDLE, KN_CUT_END};
    KnLines s = {sizeof s, TRUE, f->wrap_mode != PANGO_WRAP_WORD, cuts[f->text_overflow], MAX(1, MAX(f->min_lines, f->nat_lines)),
                 f->xalign, f->yalign, f->xalign};
    kn_set_text(n, f->text ? f->text : "");
    kn_set_lines(n, &s);
    GArray *spans = kg_spans_of(f->attributes, kg_css(GTK_WIDGET(l))->font_size);
    kn_set_spans(n, (KnSpan *) spans->data, spans->len);
    g_array_unref(spans);
}
void gtk_inscription__changed(GtkInscription *l, int prop) {
    inscription_show(l);
    if (prop != P_GTK_INSCRIPTION_TEXT && prop != P_GTK_INSCRIPTION_ATTRIBUTES)
        gtk_widget_queue_resize(GTK_WIDGET(l));
    else
        gtk_widget_queue_draw(GTK_WIDGET(l));
}
void gtk_inscription_set_markup(GtkInscription *l, const char *markup) {
    char *plain;
    PangoAttrList *attrs;
    kg_parse_markup(markup ? markup : "", &plain, NULL, &attrs, NULL);
    gtk_inscription_set_text(l, plain);
    gtk_inscription_set_attributes(l, attrs);
    g_free(plain);
    g_clear_pointer(&attrs, pango_attr_list_unref);
}
static void inscription_measure(GtkWidget *w, GtkOrientation o, int size, int *min, int *nat, int *mb, int *nb) {
    GtkInscriptionFields *f = I(w);
    float each = kn_width_of(kg_node(w), "0"), line, base;
    kn_line(kg_node(w), &line, &base);
    if (o == GTK_ORIENTATION_HORIZONTAL) {
        *min = ceilf(each * f->min_chars);
        *nat = MAX(*min, (int) ceilf(each * f->nat_chars));
    } else {
        *min = ceilf(line * MAX(f->min_lines, 1));
        *nat = MAX(*min, (int) ceilf(line * f->nat_lines));
        *mb = *nb = roundf(base);
    }
}
void gtk_inscription__init(GtkInscription *l) {
    I(l)->yalign = 0.5;
}
void gtk_inscription__class_init(GtkInscriptionClass *o) {
    GtkWidgetClass *c = GTK_WIDGET_CLASS(o);
    c->measure = inscription_measure;
    gtk_widget_class_set_css_name(c, "label");
}
