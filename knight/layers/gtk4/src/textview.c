/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* GtkTextView. Every line has a Pango layout of its own, made when it comes into sight. Until then its height is a
 * guess, which gets better while nothing else happens. */
#include "text.h"

#define V(v) GTK_TEXT_VIEW_P(v)
#define ANCHOR(a) GTK_TEXT_CHILD_ANCHOR_P(a)
#define ACROSS GTK_ORIENTATION_HORIZONTAL
#define DOWN GTK_ORIENTATION_VERTICAL
#define ADJ(a) gtk_adjustment_get_value(a)

typedef struct {
    GtkWidget *child;
    GtkTextChildAnchor *anchor; /* or else */
    int x, y;
} Child;

/* ---- Laying out ---- */

void kg_shown_free(KgShown *s) {
    while (s) {
        KgShown *next = s->next;
        g_clear_object(&s->layout);
        g_clear_pointer(&s->hidden, g_array_unref);
        g_clear_pointer(&s->behind, gdk_rgba_free);
        V(s->view)->dirty = TRUE;
        g_free(s);
        s = next;
    }
}
static void shown_old(KgShown *s) {
    g_clear_object(&s->layout);
    s->measured = FALSE;
    V(s->view)->dirty = TRUE;
}
void kg_shown_changed(KgLine *l) {
    for (KgShown *s = l->shown; s; s = s->next) {
        shown_old(s);
        gtk_widget_queue_allocate(GTK_WIDGET(s->view));
        gtk_widget_queue_draw(GTK_WIDGET(s->view));
    }
}
static GtkTextBuffer *buffer(GtkTextView *v) {
    return gtk_text_view_get_buffer(v);
}
static KgShown *shown(GtkTextView *v, KgLine *l) {
    for (KgShown *s = l->shown; s; s = s->next)
        if (s->view == v)
            return s;
    return NULL;
}
static int gutter(GtkTextView *v, GtkTextWindowType t) {
    GtkWidget *g = V(v)->gutters[t - GTK_TEXT_WINDOW_LEFT];
    gboolean side = t == GTK_TEXT_WINDOW_LEFT || t == GTK_TEXT_WINDOW_RIGHT;
    return g && gtk_widget_get_visible(g) ? kg_measure(g, side ? ACROSS : DOWN, -1, TRUE) : 0;
}
static int one_line(GtkTextView *v) {
    if (!V(v)->grain) {
        PangoLayout *p = gtk_widget_create_pango_layout(GTK_WIDGET(v), "X");
        pango_layout_get_pixel_size(p, NULL, &V(v)->grain);
        g_object_unref(p);
    }
    return V(v)->grain + V(v)->pixels_above_lines + V(v)->pixels_below_lines;
}
/* Where the lines start. The last is the height of all. */
static const int *tops(GtkTextView *v) {
    GtkTextViewFields *f = V(v);
    GtkTextBuffer *b = buffer(v);
    int n = kg_lines(b);
    if (!f->dirty && f->tops_stamp == B(b)->stamp && f->tops_lines == n)
        return f->tops;
    if (f->tops_room < n + 1) {
        f->tops_room = (n + 1) * 3 / 2;
        f->tops = g_renew(int, f->tops, f->tops_room);
    }
    int y = 0, guess = one_line(v);
    for (int i = 0; i < n; i++) {
        KgShown *s = shown(v, kg_line(b, i));
        f->tops[i] = y;
        y += s && s->height >= 0 ? s->height : guess;
    }
    f->tops[n] = y;
    f->tops_lines = n;
    f->tops_stamp = B(b)->stamp;
    f->dirty = FALSE;
    return f->tops;
}
static int line_at(GtkTextView *v, int y) {
    const int *t = tops(v);
    int low = 0, high = V(v)->tops_lines - 1;
    while (low < high) {
        int m = (low + high + 1) / 2;
        if (t[m] <= y)
            low = m;
        else
            high = m - 1;
    }
    /* Lines that aren't shown have no height. */
    while (low > 0 && t[low] == t[low + 1])
        low--;
    return low;
}
/* From characters in a line to bytes in its layout, and back */
static int to_layout(KgLine *l, KgShown *s, int at) {
    int out = kg_bytes_at(l, at);
    for (guint i = 0; s->hidden && i < s->hidden->len; i++) {
        KgSpan *h = &g_array_index(s->hidden, KgSpan, i);
        if (h->from < at)
            out -= kg_bytes_at(l, MIN(h->to, at)) - kg_bytes_at(l, h->from);
    }
    return out;
}
static int from_layout(KgLine *l, KgShown *s, int index) {
    for (guint i = 0; s->hidden && i < s->hidden->len; i++) {
        KgSpan *h = &g_array_index(s->hidden, KgSpan, i);
        if (kg_bytes_at(l, h->from) <= index)
            index += kg_bytes_at(l, h->to) - kg_bytes_at(l, h->from);
    }
    return kg_chars_at(l, index);
}

static void add(PangoAttrList *l, int from, int to, PangoAttribute *a) {
    a->start_index = from;
    a->end_index = to;
    pango_attr_list_insert(l, a);
}
static PangoAttribute *coloured(PangoAttribute *(*make)(guint16, guint16, guint16), const GdkRGBA *c) {
    return make(c->red * 65535, c->green * 65535, c->blue * 65535);
}
static void attrs_from(PangoAttrList *l, int from, int to, GtkTextTag *tag, double *scale) {
    GtkTextTagFields *t = TAG(tag);
#define IF(name, make) \
    if (t->name##_set) \
        add(l, from, to, make);
    IF(family, pango_attr_family_new(t->family ? t->family : ""))
    IF(style, pango_attr_style_new(t->style))
    IF(variant, pango_attr_variant_new(t->variant))
    IF(weight, pango_attr_weight_new(t->weight))
    IF(stretch, pango_attr_stretch_new(t->stretch))
    IF(size, pango_attr_size_new(t->size))
    IF(underline, pango_attr_underline_new(t->underline))
    IF(overline, pango_attr_overline_new(t->overline))
    IF(strikethrough, pango_attr_strikethrough_new(t->strikethrough))
    IF(rise, pango_attr_rise_new(t->rise))
    IF(letter_spacing, pango_attr_letter_spacing_new(t->letter_spacing))
    IF(line_height, pango_attr_line_height_new(t->line_height))
    IF(fallback, pango_attr_fallback_new(t->fallback))
    IF(font_features, pango_attr_font_features_new(t->font_features ? t->font_features : ""))
    IF(allow_breaks, pango_attr_allow_breaks_new(t->allow_breaks))
    IF(insert_hyphens, pango_attr_insert_hyphens_new(t->insert_hyphens))
    IF(show_spaces, pango_attr_show_new(t->show_spaces))
    IF(text_transform, pango_attr_text_transform_new(t->text_transform))
    IF(language, pango_attr_language_new(pango_language_from_string(t->language)))
#undef IF
    if (t->scale_set) {
        *scale *= t->scale;
        add(l, from, to, pango_attr_scale_new(*scale));
    }
    if (t->foreground_set && t->foreground_rgba) {
        add(l, from, to, coloured(pango_attr_foreground_new, t->foreground_rgba));
        if (t->foreground_rgba->alpha < 1)
            add(l, from, to, pango_attr_foreground_alpha_new(MAX(t->foreground_rgba->alpha * 65535, 1)));
    }
    if (t->background_set && t->background_rgba) {
        add(l, from, to, coloured(pango_attr_background_new, t->background_rgba));
        if (t->background_rgba->alpha < 1)
            add(l, from, to, pango_attr_background_alpha_new(MAX(t->background_rgba->alpha * 65535, 1)));
    }
    if (t->underline_rgba_set && t->underline_rgba)
        add(l, from, to, coloured(pango_attr_underline_color_new, t->underline_rgba));
    if (t->strikethrough_rgba_set && t->strikethrough_rgba)
        add(l, from, to, coloured(pango_attr_strikethrough_color_new, t->strikethrough_rgba));
}

static void thing_size(GtkTextView *v, KgThing *t, int *w, int *h) {
    *w = *h = 0;
    if (GDK_IS_PAINTABLE(t->object)) {
        *w = gdk_paintable_get_intrinsic_width(GDK_PAINTABLE(t->object));
        *h = gdk_paintable_get_intrinsic_height(GDK_PAINTABLE(t->object));
        *w = *w ? *w : 16;
        *h = *h ? *h : 16;
        return;
    }
    for (GList *l = V(v)->overlays; l; l = l->next) {
        Child *c = l->data;
        if (c->anchor == (gpointer) t->object && gtk_widget_get_visible(c->child)) {
            *w = MAX(*w, kg_measure(c->child, ACROSS, -1, TRUE));
            *h = MAX(*h, kg_measure(c->child, DOWN, *w, TRUE));
        }
    }
}

/* What a paragraph is like, from the tags at its start */
typedef struct {
    int left, right, indent, above, below, inside;
    GtkJustification justify;
    GtkWrapMode wrap;
    PangoTabArray *tabs;
    const GdkRGBA *behind;
} Paragraph;

static Paragraph paragraph(GtkTextView *v, KgLine *l) {
    GtkTextViewFields *f = V(v);
    Paragraph p = {f->left_margin, f->right_margin, f->indent, f->pixels_above_lines, f->pixels_below_lines,
                   f->pixels_inside_wrap, f->justification, f->wrap_mode, f->tabs, NULL};
    GPtrArray *tags = l->chars ? kg_tags_at(l, 0) : NULL;
    int more_left = 0, more_right = 0;
    for (guint i = 0; tags && i < tags->len; i++) {
        GtkTextTagFields *t = TAG(tags->pdata[i]);
        if (t->left_margin_set && t->accumulative_margin)
            more_left += t->left_margin;
        else if (t->left_margin_set)
            p.left = t->left_margin;
        if (t->right_margin_set && t->accumulative_margin)
            more_right += t->right_margin;
        else if (t->right_margin_set)
            p.right = t->right_margin;
#define TAKE(to, name) \
    if (t->name##_set) \
        p.to = t->name;
        TAKE(indent, indent)
        TAKE(above, pixels_above_lines)
        TAKE(below, pixels_below_lines)
        TAKE(inside, pixels_inside_wrap)
        TAKE(justify, justification)
        TAKE(wrap, wrap_mode)
        TAKE(tabs, tabs)
#undef TAKE
        if (t->paragraph_background_set)
            p.behind = t->paragraph_background_rgba;
    }
    if (tags)
        g_ptr_array_unref(tags);
    p.left += more_left;
    p.right += more_right;
    return p;
}
static int text_width(GtkTextView *v) {
    return MAX(W(v)->width - gutter(v, GTK_TEXT_WINDOW_LEFT) - gutter(v, GTK_TEXT_WINDOW_RIGHT), 1);
}

static KgShown *lay_out(GtkTextView *v, int index) {
    GtkTextBuffer *b = buffer(v);
    KgLine *l = kg_line(b, index);
    KgShown *s = shown(v, l);
    if (!s) {
        s = g_new0(KgShown, 1);
        s->view = v;
        s->height = -1;
        s->next = l->shown;
        l->shown = s;
    }
    if (s->layout)
        return s;
    Paragraph p = paragraph(v, l);
    int end = kg_line_end(b, l), width = text_width(v);
    GString *text = NULL;
    g_clear_pointer(&s->hidden, g_array_unref);
    for (guint i = 0; l->spans && i < l->spans->len; i++)
        if (TAG(g_array_index(l->spans, KgSpan, i).tag)->invisible_set) {
            /* Those that aren't in it, by where they start */
            s->hidden = g_array_new(FALSE, FALSE, sizeof(KgSpan));
            text = g_string_new(NULL);
            for (int at = 0; at < end;) {
                int from = at;
                gboolean gone = kg_hidden(b, l, at);
                while (at < end && kg_hidden(b, l, at) == gone)
                    at++;
                if (gone)
                    g_array_append_vals(s->hidden, &(KgSpan) {from, at, NULL}, 1);
                else
                    g_string_append_len(text, l->text + kg_bytes_at(l, from), kg_bytes_at(l, at) - kg_bytes_at(l, from));
            }
            break;
        }
    s->layout = pango_layout_new(gtk_widget_get_pango_context(GTK_WIDGET(v)));
    if (text)
        pango_layout_set_text(s->layout, text->str, text->len);
    else
        pango_layout_set_text(s->layout, l->text, kg_bytes_at(l, end));

    if (l->spans || l->things) {
        PangoAttrList *a = pango_attr_list_new();
        /* From one change of the tags to the next, as the order counts */
        GArray *cuts = g_array_new(FALSE, FALSE, sizeof(int));
        for (guint i = 0; l->spans && i < l->spans->len; i++) {
            KgSpan *x = &g_array_index(l->spans, KgSpan, i);
            g_array_append_val(cuts, x->from);
            g_array_append_val(cuts, x->to);
        }
        int kg_by_int(gconstpointer, gconstpointer);
        g_array_sort(cuts, kg_by_int);
        for (guint i = 0; i + 1 < cuts->len; i++) {
            int from = g_array_index(cuts, int, i), to = g_array_index(cuts, int, i + 1);
            GPtrArray *tags = from < to ? kg_tags_at(l, from) : NULL;
            double scale = 1;
            for (guint n = 0; tags && n < tags->len; n++)
                attrs_from(a, to_layout(l, s, from), to_layout(l, s, to), tags->pdata[n], &scale);
            if (tags)
                g_ptr_array_unref(tags);
        }
        g_array_unref(cuts);
        for (guint i = 0; l->things && i < l->things->len; i++) {
            KgThing *t = &g_array_index(l->things, KgThing, i);
            int w, h, at = to_layout(l, s, t->at);
            thing_size(v, t, &w, &h);
            PangoRectangle r = {0, -h * PANGO_SCALE, w * PANGO_SCALE, h * PANGO_SCALE};
            add(a, at, at + 3, pango_attr_shape_new_with_data(&r, &r, t->object, NULL, NULL));
        }
        pango_layout_set_attributes(s->layout, a);
        pango_attr_list_unref(a);
    }
    if (p.tabs)
        pango_layout_set_tabs(s->layout, p.tabs);
    pango_layout_set_spacing(s->layout, p.inside * PANGO_SCALE);
    pango_layout_set_indent(s->layout, p.indent * PANGO_SCALE);
    int room = MAX(width - p.left - p.right, 1);
    if (p.wrap != GTK_WRAP_NONE) {
        pango_layout_set_width(s->layout, room * PANGO_SCALE);
        pango_layout_set_wrap(s->layout, p.wrap == GTK_WRAP_CHAR   ? PANGO_WRAP_CHAR
                                         : p.wrap == GTK_WRAP_WORD ? PANGO_WRAP_WORD
                                                                   : PANGO_WRAP_WORD_CHAR);
    }
    gboolean rtl = gtk_widget_get_direction(GTK_WIDGET(v)) == GTK_TEXT_DIR_RTL;
    if (p.justify == GTK_JUSTIFY_CENTER)
        pango_layout_set_alignment(s->layout, PANGO_ALIGN_CENTER);
    else if (p.justify == GTK_JUSTIFY_RIGHT)
        pango_layout_set_alignment(s->layout, rtl ? PANGO_ALIGN_LEFT : PANGO_ALIGN_RIGHT);
    else if (p.justify == GTK_JUSTIFY_FILL)
        pango_layout_set_justify(s->layout, TRUE);
    int w, h;
    pango_layout_get_pixel_size(s->layout, &w, &h);
    s->left = p.left;
    if (p.wrap == GTK_WRAP_NONE && w < room)
        s->left += p.justify == GTK_JUSTIFY_CENTER ? (room - w) / 2 : p.justify == GTK_JUSTIFY_RIGHT ? room - w : 0;
    s->above = p.above;
    s->below = p.below;
    s->width = p.left + p.right + w;
    g_clear_pointer(&s->behind, gdk_rgba_free);
    if (p.behind)
        s->behind = gdk_rgba_copy(p.behind);
    h += p.above + p.below;
    /* All of it, with its end, is hidden. */
    if (s->hidden && !text->len && l->chars > end && kg_hidden(b, l, end))
        h = 0;
    if (h != s->height) {
        if (h != (s->height < 0 ? one_line(v) : s->height))
            V(v)->dirty = TRUE;
        s->height = h;
    }
    s->measured = TRUE;
    V(v)->wide = MAX(V(v)->wide, s->width);
    if (text)
        g_string_free(text, TRUE);
    return s;
}
int kg_by_int(gconstpointer a, gconstpointer b) {
    return *(const int *) a - *(const int *) b;
}

/* ---- Where things are ---- */

static int left_of(GtkTextView *v) {
    return gutter(v, GTK_TEXT_WINDOW_LEFT);
}
static int top_of(GtkTextView *v) {
    return gutter(v, GTK_TEXT_WINDOW_TOP);
}
/* What is shown of the text: the first line starts at y = 0, above it is the margin. */
static int seen_x(GtkTextView *v) {
    return V(v)->hadjustment ? round(ADJ(V(v)->hadjustment)) : 0;
}
static int seen_y(GtkTextView *v) {
    return (V(v)->vadjustment ? round(ADJ(V(v)->vadjustment)) : 0) - V(v)->top_margin;
}
static void put(GtkTextView *v, int y) {
    gboolean old = V(v)->quiet;
    V(v)->quiet = TRUE;
    if (V(v)->vadjustment)
        gtk_adjustment_set_value(V(v)->vadjustment, y + V(v)->top_margin);
    V(v)->quiet = old;
}
static void configure(GtkTextView *v) {
    GtkTextViewFields *f = V(v);
    gboolean old = f->quiet;
    f->quiet = TRUE;
    const int *t = tops(v);
    kg_set_scrolling(f->hadjustment, f->wrap_mode == GTK_WRAP_NONE ? f->wide + 2 : f->page_w, f->page_w);
    kg_set_scrolling(f->vadjustment, t[f->tops_lines] + f->top_margin + f->bottom_margin, f->page_h);
    f->quiet = old;
}
static gboolean settled(gpointer data);
/* Lay out what is in sight, without moving the line at the top. */
static void settle(GtkTextView *v) {
    GtkTextViewFields *f = V(v);
    for (int round = 0; round < 8; round++) {
        int y = seen_y(v), first = line_at(v, y), away = y - tops(v)[first], n = f->tops_lines;
        gboolean new = FALSE;
        for (int i = first; i < n && f->tops[i] < y + f->page_h; i++) {
            KgShown *s = shown(v, kg_line(buffer(v), i));
            new |= !s || !s->measured;
            lay_out(v, i);
        }
        if (f->dirty) {
            tops(v);
            configure(v);
            put(v, f->tops[first] + away);
        }
        if (!new)
            break;
    }
    if (!f->validate)
        f->validate = g_timeout_add(30, settled, v);
}
/* A bit of what isn't in sight */
static gboolean settled(gpointer data) {
    GtkTextView *v = data;
    GtkTextViewFields *f = V(v);
    GtkTextBuffer *b = buffer(v);
    gint64 until = g_get_monotonic_time() + 4000;
    int n = kg_lines(b), done = 0, wide = f->wide, y = seen_y(v), first = line_at(v, y), away = y - tops(v)[first];
    for (int i = 0; i < n; i++) {
        KgShown *s = shown(v, kg_line(b, i));
        if (s && s->measured)
            continue;
        s = lay_out(v, i);
        /* Only its size */
        if (i < first || f->tops[MIN(i, f->tops_lines - 1)] > y + f->page_h)
            g_clear_object(&s->layout);
        if (++done % 16 == 0 && g_get_monotonic_time() > until)
            break;
    }
    if (f->dirty || wide != f->wide) {
        tops(v);
        configure(v);
        put(v, f->tops[first] + away);
        gtk_widget_queue_allocate(GTK_WIDGET(v));
    }
    if (done)
        return G_SOURCE_CONTINUE;
    f->validate = 0;
    return G_SOURCE_REMOVE;
}
static void all_old(GtkTextView *v) {
    GtkTextBuffer *b = V(v)->buffer;
    for (int i = 0; b && i < kg_lines(b); i++) {
        KgShown *s = shown(v, kg_line(b, i));
        if (s)
            shown_old(s);
    }
    V(v)->grain = 0;
    V(v)->wide = 0;
    V(v)->dirty = TRUE;
}

/* The cursor before a character, in the text */
static GdkRectangle cursor_at(GtkTextView *v, const GtkTextIter *i, GdkRectangle *weak) {
    KgIter *k = kg_iter(i);
    KgShown *s = lay_out(v, k->index);
    PangoRectangle a, z;
    int index = to_layout(k->line, s, MIN(k->at, kg_line_end(k->buffer, k->line))), y = tops(v)[k->index] + s->above;
    pango_layout_get_cursor_pos(s->layout, index, &a, &z);
    if (weak)
        *weak = (GdkRectangle) {s->left + PANGO_PIXELS(z.x), y + PANGO_PIXELS(z.y), 0, PANGO_PIXELS(z.height)};
    return (GdkRectangle) {s->left + PANGO_PIXELS(a.x), y + PANGO_PIXELS(a.y), 0, PANGO_PIXELS(a.height)};
}
void gtk_text_view_get_cursor_locations(GtkTextView *v, const GtkTextIter *i, GdkRectangle *strong, GdkRectangle *weak) {
    GtkTextIter here;
    if (!i)
        gtk_text_buffer_get_iter_at_mark(buffer(v), &here, gtk_text_buffer_get_insert(buffer(v)));
    GdkRectangle r = cursor_at(v, i ? i : &here, weak);
    if (strong)
        *strong = r;
}
void gtk_text_view_get_iter_location(GtkTextView *v, const GtkTextIter *i, GdkRectangle *r) {
    KgIter *k = kg_iter(i);
    KgShown *s = lay_out(v, k->index);
    PangoRectangle a;
    pango_layout_index_to_pos(s->layout, to_layout(k->line, s, MIN(k->at, kg_line_end(k->buffer, k->line))), &a);
    *r = (GdkRectangle) {s->left + PANGO_PIXELS(a.x), tops(v)[k->index] + s->above + PANGO_PIXELS(a.y),
                         PANGO_PIXELS(a.width), PANGO_PIXELS(a.height)};
}
gboolean gtk_text_view_get_iter_at_position(GtkTextView *v, GtkTextIter *i, int *trailing, int x, int y) {
    GtkTextBuffer *b = buffer(v);
    int n = line_at(v, y);
    KgLine *l = kg_line(b, n);
    KgShown *s = lay_out(v, n);
    int index, after;
    gboolean in = pango_layout_xy_to_index(s->layout, (x - s->left) * PANGO_SCALE, (y - tops(v)[n] - s->above) * PANGO_SCALE,
                                           &index, &after);
    kg_iter_set(b, i, n, MIN(from_layout(l, s, index), kg_line_end(b, l)));
    if (trailing)
        *trailing = after;
    return in;
}
gboolean gtk_text_view_get_iter_at_location(GtkTextView *v, GtkTextIter *i, int x, int y) {
    int after = 0;
    gboolean in = gtk_text_view_get_iter_at_position(v, i, &after, x, y);
    if (after && !gtk_text_iter_ends_line(i))
        gtk_text_iter_forward_chars(i, after);
    return in;
}
void gtk_text_view_get_line_at_y(GtkTextView *v, GtkTextIter *i, int y, int *top) {
    int n = line_at(v, y);
    lay_out(v, n);
    kg_iter_set(buffer(v), i, n, 0);
    if (top)
        *top = tops(v)[n];
}
void gtk_text_view_get_line_yrange(GtkTextView *v, const GtkTextIter *i, int *y, int *height) {
    KgIter *k = kg_iter(i);
    KgShown *s = lay_out(v, k->index);
    if (y)
        *y = tops(v)[k->index];
    if (height)
        *height = s->height;
}
void gtk_text_view_get_visible_rect(GtkTextView *v, GdkRectangle *r) {
    *r = (GdkRectangle) {seen_x(v), seen_y(v), V(v)->page_w, V(v)->page_h};
}
/* Where parts of the widget start, in it */
static void part(GtkTextView *v, GtkTextWindowType t, int *x, int *y) {
    *x = t == GTK_TEXT_WINDOW_TEXT || t == GTK_TEXT_WINDOW_TOP || t == GTK_TEXT_WINDOW_BOTTOM ? left_of(v)
         : t == GTK_TEXT_WINDOW_RIGHT ? left_of(v) + V(v)->page_w : 0;
    *y = t == GTK_TEXT_WINDOW_TEXT || t == GTK_TEXT_WINDOW_LEFT || t == GTK_TEXT_WINDOW_RIGHT ? top_of(v)
         : t == GTK_TEXT_WINDOW_BOTTOM ? top_of(v) + V(v)->page_h : 0;
}
void gtk_text_view_buffer_to_window_coords(GtkTextView *v, GtkTextWindowType t, int x, int y, int *wx, int *wy) {
    int px, py;
    part(v, t, &px, &py);
    if (wx)
        *wx = x - seen_x(v) + left_of(v) - px;
    if (wy)
        *wy = y - seen_y(v) + top_of(v) - py;
}
void gtk_text_view_window_to_buffer_coords(GtkTextView *v, GtkTextWindowType t, int wx, int wy, int *x, int *y) {
    int px, py;
    part(v, t, &px, &py);
    if (x)
        *x = wx + px - left_of(v) + seen_x(v);
    if (y)
        *y = wy + py - top_of(v) + seen_y(v);
}

/* ---- Scrolling ---- */

static void go_to(GtkTextView *v, const GtkTextIter *i, double margin, gboolean align, double ax, double ay) {
    GtkTextViewFields *f = V(v);
    if (f->page_h <= 0 || f->page_w <= 0)
        return;
    /* Again, as what comes into sight may turn out to have another height */
    for (int round = 0; round < 3; round++) {
        GdkRectangle r = cursor_at(v, i, NULL);
        configure(v);
        int y = seen_y(v), x = seen_x(v), mx = f->page_w * margin, my = f->page_h * margin;
        if (align) {
            y = r.y - my - (f->page_h - 2 * my - r.height) * ay;
            x = r.x - mx - (f->page_w - 2 * mx) * ax;
        } else {
            if (r.y + r.height > y + f->page_h - my)
                y = r.y + r.height - f->page_h + my;
            if (r.y < y + my)
                y = r.y - my;
        }
        if (!align || f->wide > f->page_w) {
            /* A bit more than the cursor to the sides */
            if (r.x + 2 > x + f->page_w - mx)
                x = r.x + 2 - f->page_w + mx;
            if (r.x < x + mx)
                x = r.x - mx;
        }
        /* The first line takes the space above it along. */
        if (!align && r.y <= 0)
            y = -f->top_margin;
        if (f->hadjustment)
            gtk_adjustment_set_value(f->hadjustment, r.x <= f->left_margin && !align ? 0 : x);
        put(v, y);
        settle(v);
    }
    gtk_widget_queue_allocate(GTK_WIDGET(v));
    gtk_widget_queue_draw(GTK_WIDGET(v));
}
static void later(GtkTextView *v) {
    GtkTextViewFields *f = V(v);
    GtkTextMark *m = f->scroll_to;
    f->scroll_to = NULL;
    if (m && gtk_text_mark_get_buffer(m) == buffer(v)) {
        GtkTextIter i;
        gtk_text_buffer_get_iter_at_mark(buffer(v), &i, m);
        go_to(v, &i, f->scroll_margin, f->scroll_align, f->scroll_x, f->scroll_y);
    }
    g_clear_object(&m);
}
void gtk_text_view_scroll_to_mark(GtkTextView *v, GtkTextMark *m, double margin, gboolean align, double x, double y) {
    GtkTextViewFields *f = V(v);
    g_set_object(&f->scroll_to, m);
    f->scroll_margin = margin;
    f->scroll_align = align;
    f->scroll_x = x;
    f->scroll_y = y;
    /* When it has its size, or now */
    if (f->page_h > 0 && gtk_widget_get_mapped(GTK_WIDGET(v)))
        later(v);
    else
        gtk_widget_queue_allocate(GTK_WIDGET(v));
}
void gtk_text_view_scroll_mark_onscreen(GtkTextView *v, GtkTextMark *m) {
    gtk_text_view_scroll_to_mark(v, m, 0, FALSE, 0, 0);
}
gboolean gtk_text_view_scroll_to_iter(GtkTextView *v, GtkTextIter *i, double margin, gboolean align, double x, double y) {
    int old = seen_y(v);
    go_to(v, i, margin, align, x, y);
    return old != seen_y(v);
}
static void show_cursor(GtkTextView *v) {
    gtk_text_view_scroll_mark_onscreen(v, gtk_text_buffer_get_insert(buffer(v)));
}
gboolean gtk_text_view_move_mark_onscreen(GtkTextView *v, GtkTextMark *m) {
    GtkTextIter i;
    gtk_text_buffer_get_iter_at_mark(buffer(v), &i, m);
    GdkRectangle r = cursor_at(v, &i, NULL);
    int y = seen_y(v), to = r.y < y ? y : r.y + r.height > y + V(v)->page_h ? y + V(v)->page_h - r.height : r.y;
    if (to == r.y)
        return FALSE;
    gtk_text_view_get_iter_at_location(v, &i, r.x, to + (r.y < y ? r.height - 1 : 0));
    gtk_text_buffer_move_mark(buffer(v), m, &i);
    return TRUE;
}
gboolean gtk_text_view_place_cursor_onscreen(GtkTextView *v) {
    GtkTextBuffer *b = buffer(v);
    if (!gtk_text_view_move_mark_onscreen(v, gtk_text_buffer_get_insert(b)))
        return FALSE;
    GtkTextIter i;
    gtk_text_buffer_get_iter_at_mark(b, &i, gtk_text_buffer_get_insert(b));
    gtk_text_buffer_place_cursor(b, &i);
    return TRUE;
}
static void moved(GtkAdjustment *a, GtkWidget *w) {
    gtk_widget_queue_allocate(w);
    gtk_widget_queue_draw(w);
}

/* ---- Moving by lines as they are shown ---- */

static PangoLayoutLine *display_line(GtkTextView *v, const GtkTextIter *i, KgShown **s, int *number) {
    KgIter *k = kg_iter(i);
    *s = lay_out(v, k->index);
    pango_layout_index_to_line_x((*s)->layout, to_layout(k->line, *s, MIN(k->at, kg_line_end(k->buffer, k->line))), FALSE, number, NULL);
    return pango_layout_get_line_readonly((*s)->layout, *number);
}
static gboolean by_display(GtkTextView *v, GtkTextIter *i, int count, int x) {
    GtkTextBuffer *b = buffer(v);
    KgShown *s;
    int number, n = kg_iter(i)->index, step = count > 0 ? 1 : -1;
    gboolean ok = TRUE;
    display_line(v, i, &s, &number);
    for (; count; count -= step) {
        if (number + step >= 0 && number + step < pango_layout_get_line_count(s->layout)) {
            number += step;
            continue;
        }
        int to = n + step;
        while (to >= 0 && to < kg_lines(b) && !lay_out(v, to)->height)
            to += step;
        if (to < 0 || to >= kg_lines(b)) {
            ok = FALSE;
            break;
        }
        n = to;
        s = lay_out(v, n);
        number = step > 0 ? 0 : pango_layout_get_line_count(s->layout) - 1;
    }
    if (!ok) {
        kg_iter_set(b, i, step > 0 ? G_MAXINT : 0, 0);
        return FALSE;
    }
    int index, after;
    KgLine *l = kg_line(b, n);
    PangoRectangle r;
    PangoLayoutIter *p = pango_layout_get_iter(s->layout);
    for (int k = 0; k < number; k++)
        pango_layout_iter_next_line(p);
    pango_layout_iter_get_line_extents(p, NULL, &r);
    pango_layout_iter_free(p);
    PangoLayoutLine *line = pango_layout_get_line_readonly(s->layout, number);
    pango_layout_line_x_to_index(line, (x - s->left) * PANGO_SCALE - r.x, &index, &after);
    /* Behind the last one is the next line, if it goes on there. */
    if (after && index + after >= line->start_index + line->length && number + 1 < pango_layout_get_line_count(s->layout))
        after = 0;
    kg_iter_set(b, i, n, MIN(from_layout(l, s, index) + after, kg_line_end(b, l)));
    return TRUE;
}
gboolean gtk_text_view_forward_display_line(GtkTextView *v, GtkTextIter *i) {
    return by_display(v, i, 1, cursor_at(v, i, NULL).x) && !gtk_text_iter_is_end(i);
}
gboolean gtk_text_view_backward_display_line(GtkTextView *v, GtkTextIter *i) {
    return by_display(v, i, -1, cursor_at(v, i, NULL).x);
}
gboolean gtk_text_view_backward_display_line_start(GtkTextView *v, GtkTextIter *i) {
    KgShown *s;
    int number;
    KgIter *k = kg_iter(i);
    PangoLayoutLine *l = display_line(v, i, &s, &number);
    int at = from_layout(k->line, s, l->start_index);
    if (at == k->at)
        return FALSE;
    kg_iter_set(k->buffer, i, k->index, at);
    return TRUE;
}
gboolean gtk_text_view_forward_display_line_end(GtkTextView *v, GtkTextIter *i) {
    KgShown *s;
    int number;
    KgIter *k = kg_iter(i);
    PangoLayoutLine *l = display_line(v, i, &s, &number);
    int at = from_layout(k->line, s, l->start_index + l->length);
    if (number + 1 < pango_layout_get_line_count(s->layout) && at > 0)
        at--;
    if (at == k->at)
        return FALSE;
    kg_iter_set(k->buffer, i, k->index, at);
    return TRUE;
}
gboolean gtk_text_view_starts_display_line(GtkTextView *v, const GtkTextIter *i) {
    KgShown *s;
    int number;
    KgIter *k = kg_iter(i);
    PangoLayoutLine *l = display_line(v, i, &s, &number);
    return to_layout(k->line, s, k->at) == l->start_index;
}
gboolean gtk_text_view_move_visually(GtkTextView *v, GtkTextIter *i, int count) {
    GtkTextIter old = *i;
    if (count > 0)
        gtk_text_iter_forward_visible_cursor_positions(i, count);
    else
        gtk_text_iter_backward_visible_cursor_positions(i, -count);
    return !gtk_text_iter_equal(&old, i) && !gtk_text_iter_is_end(i);
}

/* ---- The cursor ---- */

static gboolean blink(gpointer data) {
    GtkTextView *v = data;
    V(v)->blink_on = !V(v)->blink_on;
    /* Not for ever */
    if (kg_now() - V(v)->typed > 10 * G_USEC_PER_SEC && V(v)->blink_on) {
        V(v)->blink = 0;
        gtk_widget_queue_draw(GTK_WIDGET(v));
        return G_SOURCE_REMOVE;
    }
    gtk_widget_queue_draw(GTK_WIDGET(v));
    return G_SOURCE_CONTINUE;
}
void gtk_text_view_reset_cursor_blink(GtkTextView *v) {
    g_clear_handle_id(&V(v)->blink, g_source_remove);
    V(v)->blink_on = TRUE;
    V(v)->typed = kg_now();
    gboolean on = TRUE;
    g_object_get(gtk_settings_get_default(), "gtk-cursor-blink", &on, NULL);
    if (V(v)->focused && on)
        V(v)->blink = g_timeout_add(600, blink, v);
    gtk_widget_queue_draw(GTK_WIDGET(v));
}

/* ---- Drawing ---- */

static GdkRGBA colour(const char *name, double alpha) {
    guint32 v = 0xff888888;
    kn_color(name, &v);
    return (GdkRGBA) {(v >> 16 & 255) / 255.0, (v >> 8 & 255) / 255.0, (v & 255) / 255.0, (v >> 24) / 255.0 * alpha};
}
static void selected(GtkTextView *v, GtkSnapshot *g, int n, KgLine *l, KgShown *s, int from, int to, const GdkRGBA *c) {
    int a = to_layout(l, s, from), z = to_layout(l, s, MIN(to, kg_line_end(buffer(v), l))), count = pango_layout_get_line_count(s->layout);
    PangoLayoutIter *p = pango_layout_get_iter(s->layout);
    for (int k = 0; k < count; k++, pango_layout_iter_next_line(p)) {
        PangoLayoutLine *line = pango_layout_iter_get_line_readonly(p);
        PangoRectangle r;
        int *ranges, many, y0, y1, end = line->start_index + line->length;
        if (a > end || z < line->start_index || (a == z && !(to > z)))
            continue;
        pango_layout_iter_get_line_extents(p, NULL, &r);
        pango_layout_iter_get_line_yrange(p, &y0, &y1);
        float y = tops(v)[n] + s->above + PANGO_PIXELS(y0), h = PANGO_PIXELS(y1) - PANGO_PIXELS(y0);
        pango_layout_line_get_x_ranges(line, a, z, &ranges, &many);
        for (int i = 0; i < many; i++) {
            float x0 = PANGO_PIXELS(ranges[2 * i]), x1 = PANGO_PIXELS(ranges[2 * i + 1]);
            if (x1 > x0)
                gtk_snapshot_append_color(g, c, &GRAPHENE_RECT_INIT(s->left + x0, y, x1 - x0, h));
        }
        g_free(ranges);
        /* Its end, up to the edge */
        if (k == count - 1 && to > kg_line_end(buffer(v), l)) {
            float x = s->left + PANGO_PIXELS(r.x + r.width);
            gtk_snapshot_append_color(g, c, &GRAPHENE_RECT_INIT(x, y, MAX(MAX(V(v)->wide, V(v)->page_w) - x, 4), h));
        }
    }
    pango_layout_iter_free(p);
}
static void draw_text(GtkTextView *v, GtkSnapshot *g) {
    GtkTextViewFields *f = V(v);
    GtkTextBuffer *b = buffer(v);
    GtkTextIter from, to, here;
    int y = seen_y(v), first = line_at(v, y);
    gboolean any = gtk_text_buffer_get_selection_bounds(b, &from, &to);
    gtk_text_buffer_get_iter_at_mark(b, &here, gtk_text_buffer_get_insert(b));
    KgIter *a = kg_iter(&from), *z = kg_iter(&to), *c = kg_iter(&here);
    GdkRGBA mark = colour("accent", f->focused ? 0.5 : 0.3), text;
    gtk_widget_get_color(GTK_WIDGET(v), &text);
    for (int n = first; n < f->tops_lines && tops(v)[n] < y + f->page_h; n++) {
        KgLine *l = kg_line(b, n);
        KgShown *s = lay_out(v, n);
        int top = tops(v)[n];
        if (!s->height)
            continue;
        if (s->behind)
            gtk_snapshot_append_color(g, s->behind, &GRAPHENE_RECT_INIT(0, top, MAX(f->wide, f->page_w), s->height));
        if (any && n >= a->index && n <= z->index)
            selected(v, g, n, l, s, n == a->index ? a->at : 0, n == z->index ? z->at : l->chars, &mark);
        gtk_snapshot_save(g);
        gtk_snapshot_translate(g, &GRAPHENE_POINT_INIT(s->left, top + s->above));
        gtk_snapshot_append_layout(g, s->layout, &text);
        for (guint i = 0; l->things && i < l->things->len; i++) {
            KgThing *t = &g_array_index(l->things, KgThing, i);
            PangoRectangle r;
            int w, h;
            if (!GDK_IS_PAINTABLE(t->object) || kg_hidden(b, l, t->at))
                continue;
            thing_size(v, t, &w, &h);
            int index = to_layout(l, s, t->at), number;
            pango_layout_index_to_pos(s->layout, index, &r);
            pango_layout_index_to_line_x(s->layout, index, FALSE, &number, NULL);
            gtk_snapshot_save(g);
            gtk_snapshot_translate(g, &GRAPHENE_POINT_INIT(PANGO_PIXELS(r.x), PANGO_PIXELS(r.y)));
            gdk_paintable_snapshot(GDK_PAINTABLE(t->object), GDK_SNAPSHOT(g), w, h);
            gtk_snapshot_restore(g);
        }
        gtk_snapshot_restore(g);
        if (n == c->index && f->cursor_visible && f->focused && f->blink_on && (f->editable || !any)) {
            GdkRectangle r = cursor_at(v, &here, NULL);
            if (f->overwrite && !gtk_text_iter_ends_line(&here)) {
                gtk_text_view_get_iter_location(v, &here, &r);
                gtk_snapshot_append_color(g, &mark, &GRAPHENE_RECT_INIT(r.x, r.y, r.width, r.height));
            } else {
                gtk_snapshot_append_color(g, &text, &GRAPHENE_RECT_INIT(r.x, r.y, 1, r.height));
            }
        }
    }
}
static void nothing(GtkTextView *v, GtkTextViewLayer l, GtkSnapshot *g) {}
static void snapshot(GtkWidget *w, GtkSnapshot *g) {
    GtkTextView *v = GTK_TEXT_VIEW(w);
    GtkTextViewClass *c = GTK_TEXT_VIEW_GET_CLASS(v);
    if (V(v)->page_w <= 0 || V(v)->page_h <= 0)
        return;
    settle(v);
    gtk_snapshot_push_clip(g, &GRAPHENE_RECT_INIT(left_of(v), top_of(v), V(v)->page_w, V(v)->page_h));
    gtk_snapshot_translate(g, &GRAPHENE_POINT_INIT(left_of(v) - seen_x(v), top_of(v) - seen_y(v)));
    c->snapshot_layer(v, GTK_TEXT_VIEW_LAYER_BELOW_TEXT, g);
    draw_text(v, g);
    c->snapshot_layer(v, GTK_TEXT_VIEW_LAYER_ABOVE_TEXT, g);
    gtk_snapshot_pop(g);
    for (GtkWidget *k = W(w)->first; k; k = W(k)->next)
        gtk_widget_snapshot_child(w, k, g);
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        gtk_widget_snapshot_child(w, c, g);
}

/* ---- Sizes ---- */

static void measure(GtkWidget *w, GtkOrientation o, int f, int *min, int *nat, int *mb, int *nb) {
    GtkTextView *v = GTK_TEXT_VIEW(w);
    GtkTextBuffer *b = buffer(v);
    /* All of a short text: it may have a place that is as high as it is. */
    if (kg_lines(b) < 500)
        for (int i = 0; i < kg_lines(b); i++) {
            KgShown *s = shown(v, kg_line(b, i));
            if (!s || !s->measured)
                lay_out(v, i);
        }
    int across = left_of(v) + gutter(v, GTK_TEXT_WINDOW_RIGHT), down = top_of(v) + gutter(v, GTK_TEXT_WINDOW_BOTTOM);
    if (o == ACROSS)
        *min = *nat = across + V(v)->left_margin + V(v)->right_margin;
    else
        *min = *nat = down + tops(v)[V(v)->tops_lines] + V(v)->top_margin + V(v)->bottom_margin;
}
static void place_children(GtkTextView *v) {
    GtkTextBuffer *b = buffer(v);
    int x0 = left_of(v) - seen_x(v), y0 = top_of(v) - seen_y(v);
    for (GList *k = V(v)->overlays; k; k = k->next) {
        Child *c = k->data;
        if (!gtk_widget_get_visible(c->child))
            continue;
        int w = kg_measure(c->child, ACROSS, -1, TRUE), h = kg_measure(c->child, DOWN, w, TRUE), x = c->x, y = c->y;
        if (c->anchor) {
            GtkTextIter i;
            GdkRectangle r;
            if (!ANCHOR(c->anchor)->line)
                continue;
            gtk_text_buffer_get_iter_at_child_anchor(b, &i, c->anchor);
            int n = kg_iter(&i)->index;
            gboolean seen = tops(v)[n + 1] > seen_y(v) && tops(v)[n] < seen_y(v) + V(v)->page_h;
            gtk_widget_set_child_visible(c->child, seen);
            if (!seen)
                continue;
            gtk_text_view_get_iter_location(v, &i, &r);
            x = r.x;
            y = r.y;
        }
        kg_put_at(c->child, x0 + x, y0 + y, w, h);
    }
}
static void allocate(GtkWidget *w, int width, int height, int baseline) {
    GtkTextView *v = GTK_TEXT_VIEW(w);
    GtkTextViewFields *f = V(v);
    int left = left_of(v), right = gutter(v, GTK_TEXT_WINDOW_RIGHT), up = top_of(v), low = gutter(v, GTK_TEXT_WINDOW_BOTTOM);
    int pw = MAX(width - left - right, 0), ph = MAX(height - up - low, 0);
    if (pw != f->page_w) {
        int y = seen_y(v), first = line_at(v, y), away = y - tops(v)[first];
        f->page_w = pw;
        all_old(v);
        f->page_h = ph;
        for (int i = first; i < kg_lines(buffer(v)) && i < first + 200; i++)
            lay_out(v, i);
        configure(v);
        if (first)
            put(v, tops(v)[first] + away);
        if (!f->hadjustment || f->wrap_mode != GTK_WRAP_NONE)
            gtk_widget_queue_resize(w);
    }
    f->page_h = ph;
    if (pw > 0 && ph > 0) {
        configure(v);
        settle(v);
        configure(v);
        if (f->scroll_to)
            later(v);
    }
    int sizes[4] = {left, right, up, low};
    for (int i = 0; i < 4; i++)
        if (f->gutters[i] && gtk_widget_should_layout(f->gutters[i])) {
            if (i < 2)
                kg_put_at(f->gutters[i], i ? width - right : 0, up, sizes[i], ph);
            else
                kg_put_at(f->gutters[i], left, i == 3 ? height - low : 0, pw, sizes[i]);
        }
    place_children(v);
    if (f->menu)
        gtk_popover_present(GTK_POPOVER(f->menu));
}

/* ---- Widgets in it ---- */

static void add_child(GtkTextView *v, GtkWidget *w, GtkTextChildAnchor *a, int x, int y) {
    Child *c = g_new0(Child, 1);
    *c = (Child) {w, a ? g_object_ref(a) : NULL, x, y};
    V(v)->overlays = g_list_append(V(v)->overlays, c);
    gtk_widget_set_parent(w, GTK_WIDGET(v));
    if (a && ANCHOR(a)->line)
        kg_shown_changed(ANCHOR(a)->line);
}
void gtk_text_view_add_child_at_anchor(GtkTextView *v, GtkWidget *w, GtkTextChildAnchor *a) {
    ANCHOR(a)->widgets = g_list_append(ANCHOR(a)->widgets, w);
    add_child(v, w, a, 0, 0);
}
void gtk_text_view_add_overlay(GtkTextView *v, GtkWidget *w, int x, int y) {
    add_child(v, w, NULL, x, y);
}
void gtk_text_view_move_overlay(GtkTextView *v, GtkWidget *w, int x, int y) {
    for (GList *l = V(v)->overlays; l; l = l->next) {
        Child *c = l->data;
        if (c->child == w)
            c->x = x, c->y = y;
    }
    gtk_widget_queue_allocate(GTK_WIDGET(v));
}
void gtk_text_view_remove(GtkTextView *v, GtkWidget *w) {
    for (int i = 0; i < 4; i++)
        if (V(v)->gutters[i] == w) {
            gtk_text_view_set_gutter(v, i + GTK_TEXT_WINDOW_LEFT, NULL);
            return;
        }
    for (GList *l = V(v)->overlays; l; l = l->next) {
        Child *c = l->data;
        if (c->child != w)
            continue;
        V(v)->overlays = g_list_delete_link(V(v)->overlays, l);
        if (c->anchor) {
            ANCHOR(c->anchor)->widgets = g_list_remove(ANCHOR(c->anchor)->widgets, w);
            if (ANCHOR(c->anchor)->line)
                kg_shown_changed(ANCHOR(c->anchor)->line);
            g_object_unref(c->anchor);
        }
        g_free(c);
        gtk_widget_unparent(w);
        return;
    }
}
GtkWidget *gtk_text_view_get_gutter(GtkTextView *v, GtkTextWindowType t) {
    return t >= GTK_TEXT_WINDOW_LEFT && t <= GTK_TEXT_WINDOW_BOTTOM ? V(v)->gutters[t - GTK_TEXT_WINDOW_LEFT] : NULL;
}
void gtk_text_view_set_gutter(GtkTextView *v, GtkTextWindowType t, GtkWidget *w) {
    if (t < GTK_TEXT_WINDOW_LEFT || t > GTK_TEXT_WINDOW_BOTTOM)
        return;
    GtkWidget **slot = &V(v)->gutters[t - GTK_TEXT_WINDOW_LEFT], *old = *slot;
    *slot = w;
    kg_child_changed(GTK_WIDGET(v), old, w);
    gtk_widget_queue_resize(GTK_WIDGET(v));
}

/* ---- Changing it ---- */

static void place(GtkTextView *v, GtkTextIter *i, gboolean extend) {
    if (extend)
        gtk_text_buffer_move_mark(buffer(v), gtk_text_buffer_get_insert(buffer(v)), i);
    else
        gtk_text_buffer_place_cursor(buffer(v), i);
}
static void after_edit(GtkTextView *v) {
    V(v)->column = -1;
    show_cursor(v);
    gtk_text_view_reset_cursor_blink(v);
}
static void typed(GtkTextView *v, const char *s) {
    GtkTextBuffer *b = buffer(v);
    gboolean some = gtk_text_buffer_get_has_selection(b);
    GtkTextIter i, next;
    if (some || V(v)->overwrite)
        gtk_text_buffer_begin_user_action(b);
    gtk_text_buffer_delete_selection(b, TRUE, V(v)->editable);
    gtk_text_buffer_get_iter_at_mark(b, &i, gtk_text_buffer_get_insert(b));
    if (!some && V(v)->overwrite && !gtk_text_iter_ends_line(&i) && *s != '\n') {
        next = i;
        gtk_text_iter_forward_cursor_position(&next);
        gtk_text_buffer_delete_interactive(b, &i, &next, V(v)->editable);
    }
    if (gtk_text_iter_can_insert(&i, V(v)->editable))
        gtk_text_buffer_insert(b, &i, s, -1);
    else
        gtk_widget_error_bell(GTK_WIDGET(v));
    if (some || V(v)->overwrite)
        gtk_text_buffer_end_user_action(b);
    after_edit(v);
}
static void words(GtkTextIter *i, int count) {
    if (count > 0)
        gtk_text_iter_forward_visible_word_ends(i, count);
    else if (count < 0 && !gtk_text_iter_backward_visible_word_starts(i, -count))
        gtk_text_iter_set_offset(i, 0);
}
static void move_cursor(GtkTextView *v, GtkMovementStep step, int count, gboolean extend) {
    GtkTextViewFields *f = V(v);
    GtkTextBuffer *b = buffer(v);
    GtkTextIter i, from, to;
    int column = -1;
    gboolean some = gtk_text_buffer_get_selection_bounds(b, &from, &to);
    if (!f->cursor_visible && step != GTK_MOVEMENT_HORIZONTAL_PAGES) {
        /* Nothing to see of it: the text moves instead. */
        GtkAdjustment *a = f->vadjustment;
        if (a && step == GTK_MOVEMENT_DISPLAY_LINES)
            gtk_adjustment_set_value(a, ADJ(a) + count * one_line(v));
        else if (a && step == GTK_MOVEMENT_PAGES)
            gtk_adjustment_set_value(a, ADJ(a) + count * f->page_h * 0.9);
        else if (a && step == GTK_MOVEMENT_BUFFER_ENDS)
            gtk_adjustment_set_value(a, count > 0 ? gtk_adjustment_get_upper(a) : 0);
        return;
    }
    gtk_text_buffer_get_iter_at_mark(b, &i, gtk_text_buffer_get_insert(b));
    switch (step) {
        case GTK_MOVEMENT_LOGICAL_POSITIONS:
        case GTK_MOVEMENT_VISUAL_POSITIONS:
            if (some && !extend)
                i = count > 0 ? to : from;
            else
                gtk_text_view_move_visually(v, &i, count);
            break;
        case GTK_MOVEMENT_WORDS:
            words(&i, count);
            break;
        case GTK_MOVEMENT_DISPLAY_LINES:
            if (some && !extend)
                i = count > 0 ? to : from;
            column = f->column >= 0 ? f->column : cursor_at(v, &i, NULL).x;
            by_display(v, &i, count, column);
            break;
        case GTK_MOVEMENT_PAGES: {
            GdkRectangle r = cursor_at(v, &i, NULL);
            int by = count * MAX(f->page_h - one_line(v), one_line(v));
            column = f->column >= 0 ? f->column : r.x;
            int y = r.y + r.height / 2 + by;
            if (f->vadjustment)
                gtk_adjustment_set_value(f->vadjustment, ADJ(f->vadjustment) + by);
            settle(v);
            if (y < 0)
                gtk_text_buffer_get_start_iter(b, &i);
            else if (y >= tops(v)[f->tops_lines])
                gtk_text_buffer_get_end_iter(b, &i);
            else
                gtk_text_view_get_iter_at_location(v, &i, column, y);
            break;
        }
        case GTK_MOVEMENT_DISPLAY_LINE_ENDS:
            if (count > 0)
                gtk_text_view_forward_display_line_end(v, &i);
            else
                gtk_text_view_backward_display_line_start(v, &i);
            break;
        case GTK_MOVEMENT_PARAGRAPH_ENDS:
            if (count > 0 && !gtk_text_iter_ends_line(&i))
                gtk_text_iter_forward_to_line_end(&i);
            else if (count < 0)
                gtk_text_iter_set_line_offset(&i, 0);
            break;
        case GTK_MOVEMENT_PARAGRAPHS:
            if (count > 0)
                gtk_text_iter_forward_to_line_end(&i);
            else if (gtk_text_iter_get_line_offset(&i))
                gtk_text_iter_set_line_offset(&i, 0);
            else
                gtk_text_iter_backward_line(&i);
            break;
        case GTK_MOVEMENT_BUFFER_ENDS:
            gtk_text_buffer_get_iter_at_offset(b, &i, count > 0 ? -1 : 0);
            break;
        default:
            break;
    }
    place(v, &i, extend);
    f->column = column;
    show_cursor(v);
    gtk_text_view_reset_cursor_blink(v);
}
static void delete_from(GtkTextView *v, GtkDeleteType type, int count) {
    GtkTextBuffer *b = buffer(v);
    GtkTextIter i, j;
    if (type == GTK_DELETE_CHARS && gtk_text_buffer_delete_selection(b, TRUE, V(v)->editable)) {
        after_edit(v);
        return;
    }
    gtk_text_buffer_get_iter_at_mark(b, &i, gtk_text_buffer_get_insert(b));
    j = i;
    switch (type) {
        case GTK_DELETE_CHARS:
            gtk_text_iter_forward_cursor_positions(&j, count);
            break;
        case GTK_DELETE_WORD_ENDS:
            words(&j, count);
            break;
        case GTK_DELETE_WORDS:
            words(&i, -1);
            words(&j, 1);
            break;
        case GTK_DELETE_DISPLAY_LINE_ENDS:
            if (count > 0)
                gtk_text_view_forward_display_line_end(v, &j);
            else
                gtk_text_view_backward_display_line_start(v, &j);
            break;
        case GTK_DELETE_PARAGRAPH_ENDS:
            if (count > 0)
                gtk_text_iter_forward_to_line_end(&j);
            else
                gtk_text_iter_set_line_offset(&j, 0);
            break;
        case GTK_DELETE_WHITESPACE:
            while (gtk_text_iter_backward_char(&i) && strchr(" \t", gtk_text_iter_get_char(&i)))
                ;
            if (!strchr(" \t", gtk_text_iter_get_char(&i)))
                gtk_text_iter_forward_char(&i);
            while (gtk_text_iter_get_char(&j) == ' ' || gtk_text_iter_get_char(&j) == '\t')
                gtk_text_iter_forward_char(&j);
            break;
        default:
            gtk_text_iter_set_line_offset(&i, 0);
            gtk_text_iter_set_line_offset(&j, 0);
            gtk_text_iter_forward_lines(&j, count);
    }
    if (!gtk_text_iter_equal(&i, &j) && !gtk_text_buffer_delete_interactive(b, &i, &j, V(v)->editable))
        gtk_widget_error_bell(GTK_WIDGET(v));
    after_edit(v);
}
static void backspace(GtkTextView *v) {
    GtkTextBuffer *b = buffer(v);
    GtkTextIter i;
    if (!gtk_text_buffer_delete_selection(b, TRUE, V(v)->editable)) {
        gtk_text_buffer_get_iter_at_mark(b, &i, gtk_text_buffer_get_insert(b));
        gtk_text_buffer_backspace(b, &i, TRUE, V(v)->editable);
    }
    after_edit(v);
}
static GdkClipboard *clipboard(GtkTextView *v) {
    return gtk_widget_get_clipboard(GTK_WIDGET(v));
}
static void cut(GtkTextView *v) {
    gtk_text_buffer_cut_clipboard(buffer(v), clipboard(v), V(v)->editable);
    after_edit(v);
}
static void copy(GtkTextView *v) {
    gtk_text_buffer_copy_clipboard(buffer(v), clipboard(v));
}
static void paste(GtkTextView *v) {
    gtk_text_buffer_paste_clipboard(buffer(v), clipboard(v), NULL, V(v)->editable);
}
static void paste_done(GtkTextBuffer *b, GdkClipboard *c, GtkTextView *v) {
    if (gtk_widget_has_focus(GTK_WIDGET(v)))
        after_edit(v);
}
static void overwrite(GtkTextView *v) {
    gtk_text_view__put_overwrite(v, !V(v)->overwrite);
}
static void select_all(GtkTextView *v, gboolean on) {
    GtkTextIter a, z;
    gtk_text_buffer_get_bounds(buffer(v), &a, &z);
    if (!on)
        gtk_text_buffer_get_iter_at_mark(buffer(v), &a, gtk_text_buffer_get_insert(buffer(v)));
    gtk_text_buffer_select_range(buffer(v), on ? &z : &a, &a);
}
static void set_anchor(GtkTextView *v) {
    GtkTextIter i;
    gtk_text_buffer_get_iter_at_mark(buffer(v), &i, gtk_text_buffer_get_insert(buffer(v)));
    gtk_text_buffer_place_cursor(buffer(v), &i);
}
static void cursor_shown(GtkTextView *v) {
    gtk_text_view__put_cursor_visible(v, !V(v)->cursor_visible);
}
static void undo(GtkTextView *v, gboolean back) {
    if (!V(v)->editable)
        return;
    if (back)
        gtk_text_buffer_undo(buffer(v));
    else
        gtk_text_buffer_redo(buffer(v));
    after_edit(v);
}

static gboolean key(GtkEventControllerKey *c, guint symbol, guint code, GdkModifierType m, GtkTextView *v) {
    GdkEvent *e = gtk_event_controller_get_current_event(GTK_EVENT_CONTROLLER(c));
    int k = kg_event_key(e);
    gboolean ctrl = (m & GDK_CONTROL_MASK) != 0, shift = (m & GDK_SHIFT_MASK) != 0;
    if (V(v)->im && gtk_im_context_filter_keypress(V(v)->im, e))
        return TRUE;
    if (m & (GDK_ALT_MASK | GDK_SUPER_MASK))
        return FALSE;
#define EMIT(...) (g_signal_emit_by_name(v, __VA_ARGS__), TRUE)
#define MOVE(step, count) EMIT("move-cursor", step, count, shift)
    switch (k) {
        case KN_KEY_LEFT:
        case KN_KEY_RIGHT:
            return MOVE(ctrl ? GTK_MOVEMENT_WORDS : GTK_MOVEMENT_VISUAL_POSITIONS, k == KN_KEY_LEFT ? -1 : 1);
        case KN_KEY_UP:
        case KN_KEY_DOWN:
            return MOVE(ctrl ? GTK_MOVEMENT_PARAGRAPHS : GTK_MOVEMENT_DISPLAY_LINES, k == KN_KEY_UP ? -1 : 1);
        case KN_KEY_HOME:
        case KN_KEY_END:
            return MOVE(ctrl ? GTK_MOVEMENT_BUFFER_ENDS : GTK_MOVEMENT_DISPLAY_LINE_ENDS, k == KN_KEY_HOME ? -1 : 1);
        case KN_KEY_BACKSPACE:
            if (!ctrl)
                return EMIT("backspace");
            return EMIT("delete-from-cursor", shift ? GTK_DELETE_PARAGRAPH_ENDS : GTK_DELETE_WORD_ENDS, -1);
        case KN_KEY_DELETE:
            if (shift && !ctrl)
                return EMIT("cut-clipboard");
            return EMIT("delete-from-cursor", !ctrl ? GTK_DELETE_CHARS : shift ? GTK_DELETE_PARAGRAPH_ENDS : GTK_DELETE_WORD_ENDS, 1);
        case KN_KEY_ENTER:
            if (ctrl || !gtk_text_view_get_editable(v))
                return FALSE;
            return EMIT("insert-at-cursor", "\n");
        case KN_KEY_TAB:
            if (ctrl || shift || !V(v)->accepts_tab || !V(v)->editable)
                return FALSE;
            return EMIT("insert-at-cursor", "\t");
        case KN_KEY_ESCAPE:
            return FALSE;
        case KN_KEY_LETTER | 'a':
        case KN_KEY_LETTER | '/':
            if (ctrl)
                return EMIT("select-all", !shift);
            break;
        case KN_KEY_LETTER | 'c':
            if (ctrl && !shift)
                return EMIT("copy-clipboard");
            break;
        case KN_KEY_LETTER | 'x':
            if (ctrl && !shift)
                return EMIT("cut-clipboard");
            break;
        case KN_KEY_LETTER | 'v':
            if (ctrl && !shift)
                return EMIT("paste-clipboard");
            break;
        case KN_KEY_LETTER | 'z':
            if (ctrl)
                return undo(v, !shift), TRUE;
            break;
        case KN_KEY_LETTER | 'y':
            if (ctrl && !shift)
                return undo(v, FALSE), TRUE;
            break;
    }
    if (symbol == GDK_KEY_Page_Up || symbol == GDK_KEY_Page_Down)
        return MOVE(ctrl ? GTK_MOVEMENT_HORIZONTAL_PAGES : GTK_MOVEMENT_PAGES, symbol == GDK_KEY_Page_Up ? -1 : 1);
    if (symbol == GDK_KEY_Insert)
        return ctrl ? EMIT("copy-clipboard") : shift ? EMIT("paste-clipboard") : EMIT("toggle-overwrite");
    const char *text = kg_event_text(e);
    if (ctrl || !text || !*text || g_unichar_iscntrl(g_utf8_get_char(text)))
        return FALSE;
    GtkTextIter i;
    gtk_text_buffer_get_iter_at_mark(buffer(v), &i, gtk_text_buffer_get_insert(buffer(v)));
    if (!gtk_text_iter_can_insert(&i, V(v)->editable))
        return FALSE;
    char *s = g_strdup(text);
    typed(v, s);
    g_free(s);
    return TRUE;
}
gboolean gtk_text_view_im_context_filter_keypress(GtkTextView *v, GdkEvent *e) {
    return V(v)->im && gtk_im_context_filter_keypress(V(v)->im, e);
}
void gtk_text_view_reset_im_context(GtkTextView *v) {}

/* ---- The pointer ---- */

static gboolean extend(GtkTextView *v, GtkTextExtendSelection by, const GtkTextIter *at, GtkTextIter *from, GtkTextIter *to) {
    *from = *to = *at;
    if (by == GTK_TEXT_EXTEND_SELECTION_LINE) {
        gtk_text_iter_set_line_offset(from, 0);
        gtk_text_iter_forward_line(to);
    } else if (gtk_text_iter_inside_word(at)) {
        if (!gtk_text_iter_starts_word(from))
            gtk_text_iter_backward_word_start(from);
        gtk_text_iter_forward_word_end(to);
    } else if (gtk_text_iter_ends_word(at)) {
        gtk_text_iter_backward_word_start(from);
    } else if (!gtk_text_iter_ends_line(at)) {
        gtk_text_iter_forward_char(to);
    }
    return GDK_EVENT_PROPAGATE;
}
static void around(GtkTextView *v, int n, const GtkTextIter *at, GtkTextIter *from, GtkTextIter *to) {
    gboolean stop;
    *from = *to = *at;
    if (n > 1)
        g_signal_emit_by_name(v, "extend-selection", n == 2 ? GTK_TEXT_EXTEND_SELECTION_WORD : GTK_TEXT_EXTEND_SELECTION_LINE, at, from,
                              to, &stop);
}
static void text_at(GtkTextView *v, double x, double y, GtkTextIter *i) {
    int bx, by;
    gtk_text_view_window_to_buffer_coords(v, GTK_TEXT_WINDOW_WIDGET, x, y, &bx, &by);
    gtk_text_view_get_iter_at_location(v, i, bx, by);
}
static void context_menu(GtkTextView *v, double x, double y) {
    GtkWidget *w = GTK_WIDGET(v);
    if (!V(v)->menu) {
        GMenu *all = g_menu_new(), *undo = g_menu_new(), *edit = g_menu_new(), *rest = g_menu_new();
        g_menu_append(undo, "_Undo", "text.undo");
        g_menu_append(undo, "_Redo", "text.redo");
        g_menu_append(edit, "Cu_t", "clipboard.cut");
        g_menu_append(edit, "_Copy", "clipboard.copy");
        g_menu_append(edit, "_Paste", "clipboard.paste");
        g_menu_append(edit, "_Delete", "selection.delete");
        g_menu_append(rest, "Select _All", "selection.select-all");
        g_menu_append(rest, "Insert _Emoji", "misc.insert-emoji");
        g_menu_append_section(all, NULL, G_MENU_MODEL(edit));
        g_menu_append_section(all, NULL, G_MENU_MODEL(undo));
        g_menu_append_section(all, NULL, G_MENU_MODEL(rest));
        if (V(v)->extra_menu)
            g_menu_append_section(all, NULL, V(v)->extra_menu);
        V(v)->menu = gtk_popover_menu_new_from_model(G_MENU_MODEL(all));
        gtk_popover_set_has_arrow(GTK_POPOVER(V(v)->menu), FALSE);
        gtk_popover_set_position(GTK_POPOVER(V(v)->menu), GTK_POS_BOTTOM);
        gtk_widget_set_halign(V(v)->menu, GTK_ALIGN_START);
        gtk_widget_set_parent(V(v)->menu, w);
        g_object_unref(all);
        g_object_unref(undo);
        g_object_unref(edit);
        g_object_unref(rest);
    }
    gtk_popover_set_pointing_to(GTK_POPOVER(V(v)->menu), &(GdkRectangle) {x, y, 1, 1});
    gtk_popover_popup(GTK_POPOVER(V(v)->menu));
}
static void pressed(GtkGestureClick *g, int n, double x, double y, GtkTextView *v) {
    GtkTextBuffer *b = buffer(v);
    guint button = gtk_gesture_single_get_current_button(GTK_GESTURE_SINGLE(g));
    GtkTextIter i, from, to;
    gboolean shift = gtk_event_controller_get_current_event_state(GTK_EVENT_CONTROLLER(g)) & GDK_SHIFT_MASK;
    gtk_widget_grab_focus(GTK_WIDGET(v));
    text_at(v, x, y, &i);
    gtk_text_view_reset_cursor_blink(v);
    V(v)->column = -1;
    if (button == GDK_BUTTON_SECONDARY) {
        gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
        if (!gtk_text_buffer_get_selection_bounds(b, &from, &to) || gtk_text_iter_compare(&i, &from) < 0 ||
            gtk_text_iter_compare(&i, &to) > 0)
            gtk_text_buffer_place_cursor(b, &i);
        context_menu(v, x, y);
        return;
    }
    if (button == GDK_BUTTON_MIDDLE) {
        gboolean on = TRUE;
        g_object_get(gtk_settings_get_default(), "gtk-enable-primary-paste", &on, NULL);
        gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
        if (on)
            gtk_text_buffer_paste_clipboard(b, gtk_widget_get_primary_clipboard(GTK_WIDGET(v)), &i, V(v)->editable);
        return;
    }
    if (button != GDK_BUTTON_PRIMARY)
        return;
    /* A single click may be for others, too, such as a link. */
    if (n > 1)
        gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
    n = (n - 1) % 3 + 1;
    around(v, n, &i, &from, &to);
    if (shift && n == 1)
        gtk_text_buffer_move_mark(b, gtk_text_buffer_get_insert(b), &i);
    else
        gtk_text_buffer_select_range(b, &to, &from);
    V(v)->dragging = n;
    V(v)->x_offset = gtk_text_iter_get_offset(&from);
    V(v)->y_offset = gtk_text_iter_get_offset(&to);
    if (shift && n == 1) {
        gtk_text_buffer_get_iter_at_mark(b, &from, gtk_text_buffer_get_selection_bound(b));
        V(v)->x_offset = V(v)->y_offset = gtk_text_iter_get_offset(&from);
    }
}
static void dragged(GtkGestureDrag *g, double dx, double dy, GtkTextView *v) {
    double x, y;
    GtkTextIter i, from, to, a, z;
    if (!V(v)->dragging || (V(v)->dragging == 1 && ABS(dx) < 3 && ABS(dy) < 3 && !gtk_text_buffer_get_has_selection(buffer(v))))
        return;
    gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
    gtk_gesture_drag_get_start_point(g, &x, &y);
    text_at(v, x + dx, y + dy, &i);
    around(v, V(v)->dragging, &i, &from, &to);
    gtk_text_buffer_get_iter_at_offset(buffer(v), &a, V(v)->x_offset);
    gtk_text_buffer_get_iter_at_offset(buffer(v), &z, V(v)->y_offset);
    if (gtk_text_iter_compare(&from, &a) < 0)
        gtk_text_buffer_select_range(buffer(v), &from, &z);
    else
        gtk_text_buffer_select_range(buffer(v), &to, &a);
    show_cursor(v);
}
static void drag_ended(GtkGestureDrag *g, double dx, double dy, GtkTextView *v) {
    V(v)->dragging = 0;
}

/* ---- The object ---- */

static void text_changed(GtkTextBuffer *b, GtkTextView *v) {
    gtk_widget_queue_draw(GTK_WIDGET(v));
    if (V(v)->hadjustment && V(v)->vadjustment)
        gtk_widget_queue_allocate(GTK_WIDGET(v));
    else
        gtk_widget_queue_resize(GTK_WIDGET(v));
    /* In a scrolled window that is as high as it, too */
    GtkWidget *p = gtk_widget_get_parent(GTK_WIDGET(v));
    if (GTK_IS_SCROLLED_WINDOW(p) && (gtk_scrolled_window_get_propagate_natural_height(GTK_SCROLLED_WINDOW(p)) ||
                                      gtk_scrolled_window_get_max_content_height(GTK_SCROLLED_WINDOW(p)) >= 0))
        gtk_widget_queue_resize(GTK_WIDGET(v));
}
static void mark_set(GtkTextBuffer *b, GtkTextIter *i, GtkTextMark *m, GtkTextView *v) {
    if (m == gtk_text_buffer_get_insert(b) || m == gtk_text_buffer_get_selection_bound(b)) {
        gboolean some = gtk_text_buffer_get_has_selection(b);
        gtk_widget_action_set_enabled(GTK_WIDGET(v), "clipboard.copy", some);
        gtk_widget_action_set_enabled(GTK_WIDGET(v), "clipboard.cut", some && V(v)->editable);
        gtk_widget_action_set_enabled(GTK_WIDGET(v), "selection.delete", some && V(v)->editable);
        if (m == gtk_text_buffer_get_insert(b))
            V(v)->column = -1;
        gtk_widget_queue_draw(GTK_WIDGET(v));
    }
}
static void undo_known(GtkTextView *v) {
    GtkTextBuffer *b = V(v)->buffer;
    gtk_widget_action_set_enabled(GTK_WIDGET(v), "text.undo", V(v)->editable && b && gtk_text_buffer_get_can_undo(b));
    gtk_widget_action_set_enabled(GTK_WIDGET(v), "text.redo", V(v)->editable && b && gtk_text_buffer_get_can_redo(b));
    gtk_widget_action_set_enabled(GTK_WIDGET(v), "clipboard.paste", V(v)->editable);
    gtk_widget_action_set_enabled(GTK_WIDGET(v), "misc.insert-emoji", V(v)->editable);
}
static void leave(GtkTextView *v, GtkTextBuffer *b) {
    GtkTextViewFields *f = V(v);
    for (guint i = 0; i < G_N_ELEMENTS(f->from_buffer); i++)
        g_clear_signal_handler(&f->from_buffer[i], b);
    if (gtk_widget_get_realized(GTK_WIDGET(v)))
        gtk_text_buffer_remove_selection_clipboard(b, gtk_widget_get_primary_clipboard(GTK_WIDGET(v)));
    for (int n = 0; n < kg_lines(b); n++)
        for (KgShown **s = &kg_line(b, n)->shown; *s;) {
            if ((*s)->view == v) {
                KgShown *gone = *s;
                *s = gone->next;
                gone->next = NULL;
                kg_shown_free(gone);
            } else {
                s = &(*s)->next;
            }
        }
    f->tops_lines = -1;
    f->wide = 0;
    g_clear_object(&f->scroll_to);
}
static GtkTextBuffer *create_buffer(GtkTextView *v) {
    return gtk_text_buffer_new(NULL);
}
void gtk_text_view_set_buffer(GtkTextView *v, GtkTextBuffer *b) {
    GtkTextViewFields *f = V(v);
    if (b == f->buffer && b)
        return;
    GtkTextBuffer *old = f->buffer ? g_object_ref(f->buffer) : NULL;
    GtkTextBuffer *made = b ? NULL : GTK_TEXT_VIEW_GET_CLASS(v)->create_buffer(v);
    b = b ? b : made;
    if (old)
        leave(v, old);
    gtk_text_view__put_buffer(v, b);
    g_clear_object(&old);
    g_clear_object(&made);
    f->dirty = TRUE;
    f->column = -1;
    f->from_buffer[0] = g_signal_connect(b, "changed", G_CALLBACK(text_changed), v);
    f->from_buffer[1] = g_signal_connect(b, "mark-set", G_CALLBACK(mark_set), v);
    f->from_buffer[2] = g_signal_connect(b, "paste-done", G_CALLBACK(paste_done), v);
    f->from_buffer[3] = g_signal_connect_swapped(b, "notify::can-undo", G_CALLBACK(undo_known), v);
    f->from_buffer[4] = g_signal_connect_swapped(b, "notify::can-redo", G_CALLBACK(undo_known), v);
    if (gtk_widget_get_realized(GTK_WIDGET(v)))
        gtk_text_buffer_add_selection_clipboard(b, gtk_widget_get_primary_clipboard(GTK_WIDGET(v)));
    undo_known(v);
    GtkTextIter i;
    gtk_text_buffer_get_iter_at_mark(b, &i, gtk_text_buffer_get_insert(b));
    mark_set(b, &i, gtk_text_buffer_get_insert(b), v);
    gtk_widget_queue_resize(GTK_WIDGET(v));
}
GtkTextBuffer *gtk_text_view_get_buffer(GtkTextView *v) {
    if (!V(v)->buffer)
        gtk_text_view_set_buffer(v, NULL);
    return V(v)->buffer;
}
PangoContext *gtk_text_view_get_ltr_context(GtkTextView *v) {
    return gtk_widget_get_pango_context(GTK_WIDGET(v));
}
PangoContext *gtk_text_view_get_rtl_context(GtkTextView *v) {
    return gtk_widget_get_pango_context(GTK_WIDGET(v));
}
static void realize(GtkWidget *w) {
    GTK_WIDGET_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->realize(w);
    gtk_text_buffer_add_selection_clipboard(buffer(GTK_TEXT_VIEW(w)), gtk_widget_get_primary_clipboard(w));
}
static void unrealize(GtkWidget *w) {
    if (V(w)->buffer)
        gtk_text_buffer_remove_selection_clipboard(V(w)->buffer, gtk_widget_get_primary_clipboard(w));
    GTK_WIDGET_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->unrealize(w);
}
static void flags_changed(GtkWidget *w, GtkStateFlags old) {
    GtkTextView *v = GTK_TEXT_VIEW(w);
    gboolean on = (gtk_widget_get_state_flags(w) & GTK_STATE_FLAG_FOCUSED) != 0;
    if (on == V(v)->focused)
        return;
    V(v)->focused = on;
    gtk_text_view_reset_cursor_blink(v);
}
static void css_changed(GtkWidget *w, GtkCssStyleChange *c) {
    all_old(GTK_TEXT_VIEW(w));
    gtk_widget_queue_resize(w);
}
static void menu_action(GtkWidget *w, const char *name, GVariant *arg) {
    GtkTextView *v = GTK_TEXT_VIEW(w);
    if (!strcmp(name, "clipboard.cut"))
        g_signal_emit_by_name(w, "cut-clipboard");
    else if (!strcmp(name, "clipboard.copy"))
        g_signal_emit_by_name(w, "copy-clipboard");
    else if (!strcmp(name, "clipboard.paste"))
        g_signal_emit_by_name(w, "paste-clipboard");
    else if (!strcmp(name, "selection.delete"))
        g_signal_emit_by_name(w, "delete-from-cursor", GTK_DELETE_CHARS, 1);
    else if (!strcmp(name, "selection.select-all"))
        g_signal_emit_by_name(w, "select-all", TRUE);
    else if (!strcmp(name, "misc.insert-emoji"))
        g_signal_emit_by_name(w, "insert-emoji");
    else
        undo(v, !strcmp(name, "text.undo"));
}
void gtk_text_view__changed(GtkTextView *v, int prop) {
    GtkWidget *w = GTK_WIDGET(v);
    switch (prop) {
        case P_GTK_TEXT_VIEW_HADJUSTMENT:
            kg_scroll_property(w, V(v)->hadjustment, &V(v)->ids[0], G_CALLBACK(moved));
            break;
        case P_GTK_TEXT_VIEW_VADJUSTMENT:
            kg_scroll_property(w, V(v)->vadjustment, &V(v)->ids[1], G_CALLBACK(moved));
            break;
        case P_GTK_TEXT_VIEW_MONOSPACE:
            kg_class_if(w, "monospace", V(v)->monospace);
            break;
        case P_GTK_TEXT_VIEW_EDITABLE:
            undo_known(v);
            break;
        case P_GTK_TEXT_VIEW_EXTRA_MENU:
            g_clear_pointer(&V(v)->menu, gtk_widget_unparent);
            break;
        case P_GTK_TEXT_VIEW_BUFFER:
            break;
        case P_GTK_TEXT_VIEW_CURSOR_VISIBLE:
        case P_GTK_TEXT_VIEW_OVERWRITE:
            gtk_widget_queue_draw(w);
            break;
        default:
            all_old(v);
            gtk_widget_queue_resize(w);
    }
}
static void dispose(GObject *o) {
    GtkTextView *v = GTK_TEXT_VIEW(o);
    while (V(v)->overlays)
        gtk_text_view_remove(v, ((Child *) V(v)->overlays->data)->child);
    for (int i = 0; i < 4; i++)
        if (V(v)->gutters[i])
            gtk_text_view_set_gutter(v, i + GTK_TEXT_WINDOW_LEFT, NULL);
    g_clear_handle_id(&V(v)->blink, g_source_remove);
    g_clear_handle_id(&V(v)->validate, g_source_remove);
    if (V(v)->buffer) {
        leave(v, V(v)->buffer);
        gtk_text_view__put_buffer(v, NULL);
    }
    G_OBJECT_CLASS(g_type_class_peek(GTK_TYPE_WIDGET))->dispose(o);
}
void gtk_text_view__finalize(GtkTextView *v) {
    g_free(V(v)->tops);
}
static void with_class(GtkTextViewClass *c, const char *signal, GCallback f) {
    g_signal_override_class_closure(g_signal_lookup(signal, G_TYPE_FROM_CLASS(c)), G_TYPE_FROM_CLASS(c),
                                    g_cclosure_new(f, NULL, NULL));
}
static void type_emoji(GtkTextView *v, const char *s) {
    g_signal_emit_by_name(v, "insert-at-cursor", s);
}
static void insert_emoji(GtkTextView *v) {
    GdkRectangle r;
    if (!V(v)->editable || gtk_text_view_get_input_hints(v) & GTK_INPUT_HINT_NO_EMOJI)
        return;
    gtk_text_view_get_cursor_locations(v, NULL, &r, NULL);
    gtk_text_view_buffer_to_window_coords(v, GTK_TEXT_WINDOW_WIDGET, r.x, r.y, &r.x, &r.y);
    r.width = MAX(r.width, 1);
    kg_choose_emoji(GTK_WIDGET(v), &r, G_CALLBACK(type_emoji));
}
void gtk_text_view__class_init(GtkTextViewClass *c) {
    GtkWidgetClass *w = GTK_WIDGET_CLASS(c);
    G_OBJECT_CLASS(c)->dispose = dispose;
    w->measure = measure;
    w->size_allocate = allocate;
    w->snapshot = snapshot;
    w->realize = realize;
    w->unrealize = unrealize;
    w->state_flags_changed = flags_changed;
    w->css_changed = css_changed;
    c->move_cursor = move_cursor;
    c->set_anchor = set_anchor;
    c->insert_at_cursor = typed;
    c->delete_from_cursor = delete_from;
    c->backspace = backspace;
    c->cut_clipboard = cut;
    c->copy_clipboard = copy;
    c->paste_clipboard = paste;
    c->toggle_overwrite = overwrite;
    c->create_buffer = create_buffer;
    c->snapshot_layer = nothing;
    c->extend_selection = extend;
    c->insert_emoji = insert_emoji;
    gtk_widget_class_add_binding_signal(w, GDK_KEY_period, GDK_CONTROL_MASK, "insert-emoji", NULL);
    gtk_widget_class_add_binding_signal(w, GDK_KEY_semicolon, GDK_CONTROL_MASK, "insert-emoji", NULL);
    with_class(c, "select-all", G_CALLBACK(select_all));
    with_class(c, "toggle-cursor-visible", G_CALLBACK(cursor_shown));
    static const char *const actions[] = {"clipboard.cut",    "clipboard.copy",       "clipboard.paste",
                                          "selection.delete", "selection.select-all", "text.undo", "text.redo",
                                          "misc.insert-emoji"};
    for (guint i = 0; i < G_N_ELEMENTS(actions); i++)
        gtk_widget_class_install_action(w, actions[i], NULL, menu_action);
    gtk_widget_class_set_css_name(w, "textview");
    gtk_widget_class_set_accessible_role(w, GTK_ACCESSIBLE_ROLE_TEXT_BOX);
}
void gtk_text_view__init(GtkTextView *v) {
    GtkWidget *w = GTK_WIDGET(v);
    V(v)->column = -1;
    V(v)->blink_on = TRUE;
    gtk_widget_add_css_class(w, "view");
    gtk_widget_set_focusable(w, TRUE);
    gtk_widget_set_overflow(w, GTK_OVERFLOW_HIDDEN);
    gtk_widget_set_cursor_from_name(w, "text");
    GtkEventController *k = gtk_event_controller_key_new();
    g_signal_connect(k, "key-pressed", G_CALLBACK(key), v);
    gtk_widget_add_controller(w, k);
    GtkGesture *g = gtk_gesture_click_new();
    gtk_gesture_single_set_button(GTK_GESTURE_SINGLE(g), 0);
    g_signal_connect(g, "pressed", G_CALLBACK(pressed), v);
    gtk_widget_add_controller(w, GTK_EVENT_CONTROLLER(g));
    GtkGesture *d = gtk_gesture_drag_new();
    g_signal_connect(d, "drag-update", G_CALLBACK(dragged), v);
    g_signal_connect(d, "drag-end", G_CALLBACK(drag_ended), v);
    gtk_widget_add_controller(w, GTK_EVENT_CONTROLLER(d));
}
