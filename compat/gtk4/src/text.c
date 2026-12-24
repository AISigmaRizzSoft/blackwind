/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* GtkTextBuffer: a text as a list of lines, with tags, marks and undo. */
#include "text.h"

#define TABLE(t) GTK_TEXT_TAG_TABLE_P(t)
#define ANCHOR(a) GTK_TEXT_CHILD_ANCHOR_P(a)
#define OBJECT "\xef\xbf\xbc" /* U+FFFC */

/* ---- Lines ---- */

static KgLine *line_new(const char *text, int bytes) {
    KgLine *l = g_new0(KgLine, 1);
    l->text = g_strndup(text, bytes);
    l->bytes = bytes;
    l->chars = g_utf8_strlen(text, bytes);
    return l;
}
static void line_free(gpointer data) {
    KgLine *l = data;
    kg_shown_free(l->shown);
    g_free(l->text);
    g_clear_pointer(&l->spans, g_array_unref);
    g_clear_pointer(&l->things, g_array_unref);
    g_slist_free(l->marks);
    g_free(l);
}
static void thing_clear(gpointer data) {
    g_object_unref(((KgThing *) data)->object);
}
int kg_lines(GtkTextBuffer *b) {
    return B(b)->lines->len;
}
static KgLine *raw(GtkTextBuffer *b, int i) {
    return B(b)->lines->pdata[i];
}
KgLine *kg_line(GtkTextBuffer *b, int i) {
    GtkTextBufferFields *f = B(b);
    for (; f->good <= i; f->good++) {
        KgLine *l = raw(b, f->good), *p = f->good ? raw(b, f->good - 1) : NULL;
        l->index = f->good;
        l->start = p ? p->start + p->chars : 0;
    }
    return raw(b, i);
}
static int index_of(GtkTextBuffer *b, KgLine *l) {
    /* It may be right without a look at all of them. */
    if (l->index < B(b)->good && raw(b, l->index) == l)
        return l->index;
    kg_line(b, kg_lines(b) - 1);
    return l->index;
}
int kg_bytes_at(const KgLine *l, int chars) {
    if (l->bytes == l->chars)
        return CLAMP(chars, 0, l->bytes);
    return chars >= l->chars ? l->bytes : g_utf8_offset_to_pointer(l->text, chars) - l->text;
}
int kg_chars_at(const KgLine *l, int bytes) {
    return l->bytes == l->chars ? MIN(bytes, l->bytes) : g_utf8_pointer_to_offset(l->text, l->text + MIN(bytes, l->bytes));
}
/* How many characters end a line: \n, \r, both, or U+2029 */
static int ending(const KgLine *l) {
    const char *e = l->text + l->bytes;
    if (l->bytes >= 2 && e[-2] == '\r' && e[-1] == '\n')
        return 2;
    if (l->bytes && (e[-1] == '\n' || e[-1] == '\r'))
        return 1;
    return l->bytes >= 3 && !memcmp(e - 3, "\xe2\x80\xa9", 3);
}
int kg_line_end(GtkTextBuffer *b, const KgLine *l) {
    return l->chars - ending(l);
}

/* ---- Places ---- */

void kg_iter_set(GtkTextBuffer *b, GtkTextIter *i, int line, int at) {
    KgIter *k = IT(i);
    memset(i, 0, sizeof *i);
    k->buffer = b;
    k->stamp = B(b)->stamp;
    line = MAX(line, 0);
    at = MAX(at, 0);
    if (line >= kg_lines(b)) {
        line = kg_lines(b) - 1;
        at = G_MAXINT;
    }
    KgLine *l = kg_line(b, line);
    if (at >= l->chars) {
        if (line + 1 < kg_lines(b)) {
            l = kg_line(b, ++line);
            at = 0;
        } else {
            at = l->chars;
        }
    }
    k->line = l;
    k->index = line;
    k->at = at;
}
KgIter *kg_iter(const GtkTextIter *i) {
    KgIter *k = IT(i);
    if (k->stamp != B(k->buffer)->stamp)
        kg_iter_set(k->buffer, (GtkTextIter *) i, k->index, k->at);
    return k;
}
#define K(i) kg_iter(i)
static void go(const GtkTextIter *i, int line, int at) {
    kg_iter_set(IT(i)->buffer, (GtkTextIter *) i, line, at);
}

GtkTextIter *gtk_text_iter_copy(const GtkTextIter *i) {
    return g_memdup2(i, sizeof *i);
}
void gtk_text_iter_free(GtkTextIter *i) {
    g_free(i);
}
void gtk_text_iter_assign(GtkTextIter *i, const GtkTextIter *from) {
    *i = *from;
}
GtkTextBuffer *gtk_text_iter_get_buffer(const GtkTextIter *i) {
    return IT(i)->buffer;
}
int gtk_text_iter_get_offset(const GtkTextIter *i) {
    KgIter *k = K(i);
    return k->line->start + k->at;
}
int gtk_text_iter_get_line(const GtkTextIter *i) {
    return K(i)->index;
}
int gtk_text_iter_get_line_offset(const GtkTextIter *i) {
    return K(i)->at;
}
int gtk_text_iter_get_line_index(const GtkTextIter *i) {
    return kg_bytes_at(K(i)->line, IT(i)->at);
}
int gtk_text_iter_get_chars_in_line(const GtkTextIter *i) {
    return K(i)->line->chars;
}
int gtk_text_iter_get_bytes_in_line(const GtkTextIter *i) {
    return K(i)->line->bytes;
}
gunichar gtk_text_iter_get_char(const GtkTextIter *i) {
    KgIter *k = K(i);
    return k->at < k->line->chars ? g_utf8_get_char(k->line->text + kg_bytes_at(k->line, k->at)) : 0;
}
void gtk_text_iter_set_offset(GtkTextIter *i, int offset) {
    GtkTextBuffer *b = IT(i)->buffer;
    int low = 0, high = kg_lines(b) - 1;
    kg_line(b, high);
    if (offset < 0)
        low = high, offset = G_MAXINT;
    while (low < high) {
        int middle = (low + high + 1) / 2;
        if (raw(b, middle)->start <= offset)
            low = middle;
        else
            high = middle - 1;
    }
    go(i, low, offset - raw(b, low)->start);
}
void gtk_text_iter_set_line(GtkTextIter *i, int line) {
    go(i, line < 0 ? G_MAXINT : line, 0);
}
void gtk_text_iter_set_line_offset(GtkTextIter *i, int at) {
    KgIter *k = K(i);
    go(i, k->index, MIN(at, k->line->chars));
}
void gtk_text_iter_set_line_index(GtkTextIter *i, int bytes) {
    KgIter *k = K(i);
    go(i, k->index, kg_chars_at(k->line, bytes));
}
gboolean gtk_text_iter_is_start(const GtkTextIter *i) {
    return !K(i)->index && !IT(i)->at;
}
gboolean gtk_text_iter_is_end(const GtkTextIter *i) {
    KgIter *k = K(i);
    return k->at == k->line->chars;
}
gboolean gtk_text_iter_starts_line(const GtkTextIter *i) {
    return !K(i)->at;
}
gboolean gtk_text_iter_ends_line(const GtkTextIter *i) {
    KgIter *k = K(i);
    return k->at == kg_line_end(k->buffer, k->line);
}
int gtk_text_iter_compare(const GtkTextIter *a, const GtkTextIter *b) {
    KgIter *k = K(a), *l = K(b);
    return k->index != l->index ? (k->index < l->index ? -1 : 1) : (k->at > l->at) - (k->at < l->at);
}
gboolean gtk_text_iter_equal(const GtkTextIter *a, const GtkTextIter *b) {
    return !gtk_text_iter_compare(a, b);
}
gboolean gtk_text_iter_in_range(const GtkTextIter *i, const GtkTextIter *a, const GtkTextIter *b) {
    return gtk_text_iter_compare(i, a) >= 0 && gtk_text_iter_compare(i, b) < 0;
}
void gtk_text_iter_order(GtkTextIter *a, GtkTextIter *b) {
    if (gtk_text_iter_compare(a, b) > 0) {
        GtkTextIter c = *a;
        *a = *b;
        *b = c;
    }
}

gboolean gtk_text_iter_forward_char(GtkTextIter *i) {
    KgIter *k = K(i);
    if (k->at == k->line->chars)
        return FALSE;
    go(i, k->index, k->at + 1);
    return !gtk_text_iter_is_end(i);
}
gboolean gtk_text_iter_backward_char(GtkTextIter *i) {
    KgIter *k = K(i);
    if (k->at)
        go(i, k->index, k->at - 1);
    else if (k->index)
        go(i, k->index - 1, kg_line(k->buffer, k->index - 1)->chars - 1);
    else
        return FALSE;
    return TRUE;
}
gboolean gtk_text_iter_forward_chars(GtkTextIter *i, int n) {
    if (n < 0)
        return gtk_text_iter_backward_chars(i, -n);
    int old = gtk_text_iter_get_offset(i);
    if (!n)
        return FALSE;
    gtk_text_iter_set_offset(i, n > G_MAXINT - old ? -1 : old + n);
    return gtk_text_iter_get_offset(i) != old && !gtk_text_iter_is_end(i);
}
gboolean gtk_text_iter_backward_chars(GtkTextIter *i, int n) {
    if (n < 0)
        return gtk_text_iter_forward_chars(i, -n);
    int old = gtk_text_iter_get_offset(i);
    gtk_text_iter_set_offset(i, MAX(old - n, 0));
    return n && old;
}
gboolean gtk_text_iter_forward_line(GtkTextIter *i) {
    KgIter *k = K(i);
    go(i, k->index + 1, 0);
    return !gtk_text_iter_is_end(i);
}
gboolean gtk_text_iter_backward_line(GtkTextIter *i) {
    KgIter *k = K(i);
    if (!k->index && !k->at)
        return FALSE;
    go(i, k->index - 1, 0);
    return TRUE;
}
gboolean gtk_text_iter_forward_lines(GtkTextIter *i, int n) {
    if (n < 0)
        return gtk_text_iter_backward_lines(i, -n);
    if (!n)
        return FALSE;
    KgIter *k = K(i);
    go(i, n > G_MAXINT - k->index ? G_MAXINT : k->index + n, 0);
    return !gtk_text_iter_is_end(i);
}
gboolean gtk_text_iter_backward_lines(GtkTextIter *i, int n) {
    if (n < 0)
        return gtk_text_iter_forward_lines(i, -n);
    KgIter *k = K(i);
    if (!n || (!k->index && !k->at))
        return FALSE;
    go(i, MAX(k->index - n, 0), 0);
    return TRUE;
}
void gtk_text_iter_forward_to_end(GtkTextIter *i) {
    go(i, G_MAXINT, 0);
}
gboolean gtk_text_iter_forward_to_line_end(GtkTextIter *i) {
    KgIter *k = K(i);
    int end = kg_line_end(k->buffer, k->line);
    if (k->at < end) {
        go(i, k->index, end);
    } else {
        int next = k->index + 1;
        if (next >= kg_lines(k->buffer)) {
            go(i, G_MAXINT, 0);
            return FALSE;
        }
        go(i, next, kg_line_end(k->buffer, kg_line(k->buffer, next)));
    }
    return !gtk_text_iter_is_end(i);
}

/* ---- Tags ---- */

static gboolean has(const KgLine *l, int at, GtkTextTag *t) {
    for (guint i = 0; l->spans && i < l->spans->len; i++) {
        KgSpan *s = &g_array_index(l->spans, KgSpan, i);
        if ((!t || s->tag == t) && s->from <= at && at < s->to)
            return TRUE;
    }
    return FALSE;
}
static int by_priority(gconstpointer a, gconstpointer b) {
    return TAG(*(GtkTextTag *const *) a)->priority - TAG(*(GtkTextTag *const *) b)->priority;
}
GPtrArray *kg_tags_at(const KgLine *l, int at) {
    GPtrArray *a = NULL;
    for (guint i = 0; l->spans && i < l->spans->len; i++) {
        KgSpan *s = &g_array_index(l->spans, KgSpan, i);
        if (s->from <= at && at < s->to) {
            if (!a)
                a = g_ptr_array_new();
            g_ptr_array_add(a, s->tag);
        }
    }
    if (a)
        g_ptr_array_sort(a, by_priority);
    return a;
}
/* If the character before it, maybe in another line, has it */
static gboolean had(GtkTextBuffer *b, const KgLine *l, int index, int at, GtkTextTag *t) {
    if (at)
        return has(l, at - 1, t);
    if (!index)
        return FALSE;
    KgLine *p = raw(b, index - 1);
    return has(p, p->chars - 1, t);
}
static gboolean toggles(GtkTextBuffer *b, const KgLine *l, int index, int at, GtkTextTag *t) {
    if (t)
        return has(l, at, t) != had(b, l, index, at, t);
    const KgLine *p = at ? l : index ? raw(b, index - 1) : NULL;
    int before = at ? at - 1 : p ? p->chars - 1 : 0;
    for (guint i = 0; l->spans && i < l->spans->len; i++) {
        KgSpan *s = &g_array_index(l->spans, KgSpan, i);
        if (s->from <= at && at < s->to && !(p && has(p, before, s->tag)))
            return TRUE;
    }
    for (guint i = 0; p && p->spans && i < p->spans->len; i++) {
        KgSpan *s = &g_array_index(p->spans, KgSpan, i);
        if (s->from <= before && before < s->to && !has(l, at, s->tag))
            return TRUE;
    }
    return FALSE;
}
GSList *gtk_text_iter_get_tags(const GtkTextIter *i) {
    GSList *all = NULL;
    GPtrArray *a = kg_tags_at(K(i)->line, IT(i)->at);
    for (guint n = a ? a->len : 0; n--;)
        all = g_slist_prepend(all, a->pdata[n]);
    if (a)
        g_ptr_array_unref(a);
    return all;
}
gboolean gtk_text_iter_has_tag(const GtkTextIter *i, GtkTextTag *t) {
    return has(K(i)->line, IT(i)->at, t);
}
gboolean gtk_text_iter_starts_tag(const GtkTextIter *i, GtkTextTag *t) {
    KgIter *k = K(i);
    if (t)
        return has(k->line, k->at, t) && !had(k->buffer, k->line, k->index, k->at, t);
    GSList *l = gtk_text_iter_get_toggled_tags(i, TRUE);
    g_slist_free(l);
    return l != NULL;
}
gboolean gtk_text_iter_ends_tag(const GtkTextIter *i, GtkTextTag *t) {
    KgIter *k = K(i);
    if (t)
        return !has(k->line, k->at, t) && had(k->buffer, k->line, k->index, k->at, t);
    GSList *l = gtk_text_iter_get_toggled_tags(i, FALSE);
    g_slist_free(l);
    return l != NULL;
}
gboolean gtk_text_iter_toggles_tag(const GtkTextIter *i, GtkTextTag *t) {
    KgIter *k = K(i);
    return toggles(k->buffer, k->line, k->index, k->at, t);
}
GSList *gtk_text_iter_get_toggled_tags(const GtkTextIter *i, gboolean on) {
    KgIter *k = K(i);
    GtkTextIter before = *i;
    GSList *out = NULL, *now = gtk_text_iter_get_tags(i), *old = gtk_text_iter_backward_char(&before) ? gtk_text_iter_get_tags(&before) : NULL;
    for (GSList *l = on ? now : old; l; l = l->next)
        if (!g_slist_find(on ? old : now, l->data))
            out = g_slist_append(out, l->data);
    g_slist_free(now);
    g_slist_free(old);
    (void) k;
    return out;
}
gboolean gtk_text_iter_forward_to_tag_toggle(GtkTextIter *i, GtkTextTag *t) {
    KgIter *k = K(i);
    GtkTextBuffer *b = k->buffer;
    int at = k->at;
    for (int n = k->index; n < kg_lines(b); n++, at = -1) {
        KgLine *l = raw(b, n);
        int best = G_MAXINT;
        if (at < 0 && toggles(b, l, n, 0, t))
            best = 0;
        for (guint s = 0; best && l->spans && s < l->spans->len; s++) {
            KgSpan *p = &g_array_index(l->spans, KgSpan, s);
            if (t && p->tag != t)
                continue;
            if (p->from > at && p->from < best && p->from)
                best = p->from;
            if (p->to > at && p->to < best && (p->to < l->chars || n + 1 == kg_lines(b)))
                best = p->to;
        }
        if (best < G_MAXINT) {
            go(i, n, best);
            return TRUE;
        }
    }
    go(i, G_MAXINT, 0);
    return FALSE;
}
gboolean gtk_text_iter_backward_to_tag_toggle(GtkTextIter *i, GtkTextTag *t) {
    KgIter *k = K(i);
    GtkTextBuffer *b = k->buffer;
    int at = k->at;
    for (int n = k->index; n >= 0; n--, at = G_MAXINT) {
        KgLine *l = raw(b, n);
        int best = -1;
        for (guint s = 0; l->spans && s < l->spans->len; s++) {
            KgSpan *p = &g_array_index(l->spans, KgSpan, s);
            if (t && p->tag != t)
                continue;
            if (p->from < at && p->from > best && p->from)
                best = p->from;
            if (p->to < at && p->to > best && p->to < l->chars)
                best = p->to;
        }
        if (best < 0 && at > 0 && toggles(b, l, n, 0, t))
            best = 0;
        if (best >= 0) {
            go(i, n, best);
            return TRUE;
        }
    }
    go(i, 0, 0);
    return FALSE;
}

static void span_add(KgLine *l, int from, int to, GtkTextTag *t) {
    if (from >= to)
        return;
    if (!l->spans)
        l->spans = g_array_new(FALSE, FALSE, sizeof(KgSpan));
    for (guint i = 0; i < l->spans->len;) {
        KgSpan *s = &g_array_index(l->spans, KgSpan, i);
        if (s->tag == t && s->from <= to && from <= s->to) {
            from = MIN(from, s->from);
            to = MAX(to, s->to);
            g_array_remove_index_fast(l->spans, i);
        } else {
            i++;
        }
    }
    g_array_append_vals(l->spans, &(KgSpan) {from, to, t}, 1);
}
static void span_remove(KgLine *l, int from, int to, GtkTextTag *t) {
    GArray *old = l->spans;
    l->spans = NULL;
    for (guint i = 0; old && i < old->len; i++) {
        KgSpan *s = &g_array_index(old, KgSpan, i);
        if ((t && s->tag != t) || s->to <= from || to <= s->from) {
            span_add(l, s->from, s->to, s->tag);
        } else {
            span_add(l, s->from, from, s->tag);
            span_add(l, to, s->to, s->tag);
        }
    }
    if (old)
        g_array_unref(old);
}

/* What the tags at a place say about something. The last one that does counts. */
#define SAYS(name, what, otherwise) \
    static gboolean says_##name(const KgLine *l, int at) { \
        gboolean out = otherwise; \
        GPtrArray *a = kg_tags_at(l, at); \
        for (guint i = 0; a && i < a->len; i++) \
            if (TAG(a->pdata[i])->what##_set) \
                out = TAG(a->pdata[i])->what; \
        if (a) \
            g_ptr_array_unref(a); \
        return out; \
    }
SAYS(invisible, invisible, FALSE)
SAYS(editable, editable, -1)
gboolean kg_hidden(GtkTextBuffer *b, const KgLine *l, int at) {
    return l->spans && says_invisible(l, at);
}
static gboolean hidden(const GtkTextIter *i) {
    KgIter *k = K(i);
    return kg_hidden(k->buffer, k->line, k->at);
}
gboolean gtk_text_iter_editable(const GtkTextIter *i, gboolean otherwise) {
    int says = says_editable(K(i)->line, IT(i)->at);
    return says < 0 ? otherwise : says;
}
gboolean gtk_text_iter_can_insert(const GtkTextIter *i, gboolean otherwise) {
    GtkTextIter before = *i;
    if (gtk_text_iter_editable(i, otherwise))
        return TRUE;
    /* Not inside of what can't be changed, but at its edges. */
    if (gtk_text_iter_is_start(i) || gtk_text_iter_is_end(i))
        return otherwise;
    gtk_text_iter_backward_char(&before);
    return gtk_text_iter_editable(&before, otherwise);
}
PangoLanguage *gtk_text_iter_get_language(const GtkTextIter *i) {
    PangoLanguage *out = gtk_get_default_language();
    GPtrArray *a = kg_tags_at(K(i)->line, IT(i)->at);
    for (guint n = 0; a && n < a->len; n++)
        if (TAG(a->pdata[n])->language_set)
            out = pango_language_from_string(TAG(a->pdata[n])->language);
    if (a)
        g_ptr_array_unref(a);
    return out;
}

/* ---- Text ---- */

static char *text_between(const GtkTextIter *a, const GtkTextIter *b, gboolean hidden_too, gboolean objects) {
    GtkTextIter from = *a, to = *b;
    gtk_text_iter_order(&from, &to);
    KgIter *f = K(&from), *t = K(&to);
    GString *s = g_string_new(NULL);
    for (int n = f->index; n <= t->index; n++) {
        KgLine *l = raw(f->buffer, n);
        int start = n == f->index ? f->at : 0, end = n == t->index ? t->at : l->chars;
        if (hidden_too && objects) {
            int x = kg_bytes_at(l, start);
            g_string_append_len(s, l->text + x, kg_bytes_at(l, end) - x);
            continue;
        }
        const char *p = l->text + kg_bytes_at(l, start);
        for (int i = start; i < end; i++) {
            const char *next = g_utf8_next_char(p);
            if ((hidden_too || !kg_hidden(f->buffer, l, i)) && (objects || strncmp(p, OBJECT, 3)))
                g_string_append_len(s, p, next - p);
            p = next;
        }
    }
    return g_string_free(s, FALSE);
}
char *gtk_text_iter_get_slice(const GtkTextIter *a, const GtkTextIter *b) {
    return text_between(a, b, TRUE, TRUE);
}
char *gtk_text_iter_get_text(const GtkTextIter *a, const GtkTextIter *b) {
    return text_between(a, b, TRUE, FALSE);
}
char *gtk_text_iter_get_visible_slice(const GtkTextIter *a, const GtkTextIter *b) {
    return text_between(a, b, FALSE, TRUE);
}
char *gtk_text_iter_get_visible_text(const GtkTextIter *a, const GtkTextIter *b) {
    return text_between(a, b, FALSE, FALSE);
}
char *gtk_text_buffer_get_text(GtkTextBuffer *b, const GtkTextIter *from, const GtkTextIter *to, gboolean hidden_too) {
    return text_between(from, to, hidden_too, FALSE);
}
char *gtk_text_buffer_get_slice(GtkTextBuffer *b, const GtkTextIter *from, const GtkTextIter *to, gboolean hidden_too) {
    return text_between(from, to, hidden_too, TRUE);
}
static GObject *thing(const GtkTextIter *i) {
    KgIter *k = K(i);
    for (guint n = 0; k->line->things && n < k->line->things->len; n++)
        if (g_array_index(k->line->things, KgThing, n).at == k->at)
            return g_array_index(k->line->things, KgThing, n).object;
    return NULL;
}
GdkPaintable *gtk_text_iter_get_paintable(const GtkTextIter *i) {
    GObject *o = thing(i);
    return GDK_IS_PAINTABLE(o) ? GDK_PAINTABLE(o) : NULL;
}
GtkTextChildAnchor *gtk_text_iter_get_child_anchor(const GtkTextIter *i) {
    GObject *o = thing(i);
    return GTK_IS_TEXT_CHILD_ANCHOR(o) ? GTK_TEXT_CHILD_ANCHOR(o) : NULL;
}
GSList *gtk_text_iter_get_marks(const GtkTextIter *i) {
    KgIter *k = K(i);
    GSList *out = NULL;
    for (GSList *l = k->line->marks; l; l = l->next)
        if (MARK(l->data)->at == k->at)
            out = g_slist_prepend(out, l->data);
    return out;
}

/* ---- Words and the like ---- */

static struct {
    GtkTextBuffer *buffer;
    int stamp, line, count;
    PangoLogAttr *attrs;
} last;

static const PangoLogAttr *attrs_of(GtkTextBuffer *b, int index) {
    KgLine *l = kg_line(b, index);
    if (last.buffer != b || last.stamp != B(b)->stamp || last.line != index) {
        g_free(last.attrs);
        last.attrs = g_new0(PangoLogAttr, l->chars + 1);
        pango_get_log_attrs(l->text, l->bytes, -1, gtk_get_default_language(), last.attrs, l->chars + 1);
        last.buffer = b;
        last.stamp = B(b)->stamp;
        last.line = index;
    }
    return last.attrs;
}
enum { WORD_START, WORD_END, SENTENCE_START, SENTENCE_END, CURSOR };
static gboolean is(const GtkTextIter *i, int what) {
    KgIter *k = K(i);
    const PangoLogAttr *a = attrs_of(k->buffer, k->index) + k->at;
    switch (what) {
        case WORD_START:
            return a->is_word_start;
        case WORD_END:
            return a->is_word_end;
        case SENTENCE_START:
            return a->is_sentence_start;
        case SENTENCE_END:
            return a->is_sentence_end;
        default:
            return a->is_cursor_position || !k->at || k->at == k->line->chars;
    }
}
/* The next place of a kind. FALSE, and at the end, if there isn't any. */
static gboolean seek(GtkTextIter *i, int what, int step, gboolean seen) {
    KgIter *k = K(i);
    int n = k->index, at = k->at + step;
    GtkTextIter old = *i;
    while (n >= 0 && n < kg_lines(k->buffer)) {
        KgLine *l = kg_line(k->buffer, n);
        gboolean final = n + 1 == kg_lines(k->buffer);
        if (at == G_MAXINT)
            at = l->chars - !final;
        attrs_of(k->buffer, n);
        for (; at >= 0 && at < l->chars + final; at += step) {
            const PangoLogAttr *a = last.attrs + at;
            if (seen && kg_hidden(k->buffer, l, at))
                continue;
            if (what == WORD_START    ? a->is_word_start
                : what == WORD_END     ? a->is_word_end
                : what == SENTENCE_START ? a->is_sentence_start
                : what == SENTENCE_END ? a->is_sentence_end
                                       : a->is_cursor_position || !at || at == l->chars) {
                go(i, n, at);
                return step < 0 || !gtk_text_iter_is_end(i);
            }
        }
        n += step;
        at = step > 0 ? 0 : G_MAXINT;
    }
    if (what == CURSOR && gtk_text_iter_equal(&old, i))
        go(i, step > 0 ? G_MAXINT : 0, 0);
    return FALSE;
}
static gboolean seek_many(GtkTextIter *i, int n, int ahead, int back, gboolean seen) {
    gboolean moved = FALSE, ok = TRUE;
    for (int left = ABS(n); left && ok; left--) {
        GtkTextIter old = *i;
        ok = seek(i, n > 0 ? ahead : back, n > 0 ? 1 : -1, seen);
        moved |= !gtk_text_iter_equal(&old, i);
    }
    return moved && !(n > 0 && gtk_text_iter_is_end(i));
}
#define MOVES(kind, ahead, back, forward_name, backward_name) \
    gboolean gtk_text_iter_forward_##forward_name(GtkTextIter *i) { \
        return seek_many(i, 1, ahead, back, FALSE); \
    } \
    gboolean gtk_text_iter_backward_##backward_name(GtkTextIter *i) { \
        return seek_many(i, -1, ahead, back, FALSE); \
    } \
    gboolean gtk_text_iter_forward_##forward_name##s(GtkTextIter *i, int n) { \
        return seek_many(i, n, ahead, back, FALSE); \
    } \
    gboolean gtk_text_iter_backward_##backward_name##s(GtkTextIter *i, int n) { \
        return seek_many(i, -n, ahead, back, FALSE); \
    }
#define SEEN_MOVES(ahead, back, forward_name, backward_name) \
    gboolean gtk_text_iter_forward_visible_##forward_name(GtkTextIter *i) { \
        return seek_many(i, 1, ahead, back, TRUE); \
    } \
    gboolean gtk_text_iter_backward_visible_##backward_name(GtkTextIter *i) { \
        return seek_many(i, -1, ahead, back, TRUE); \
    } \
    gboolean gtk_text_iter_forward_visible_##forward_name##s(GtkTextIter *i, int n) { \
        return seek_many(i, n, ahead, back, TRUE); \
    } \
    gboolean gtk_text_iter_backward_visible_##backward_name##s(GtkTextIter *i, int n) { \
        return seek_many(i, -n, ahead, back, TRUE); \
    }
MOVES(words, WORD_END, WORD_START, word_end, word_start)
MOVES(sentences, SENTENCE_END, SENTENCE_START, sentence_end, sentence_start)
MOVES(cursor, CURSOR, CURSOR, cursor_position, cursor_position)
SEEN_MOVES(WORD_END, WORD_START, word_end, word_start)
SEEN_MOVES(CURSOR, CURSOR, cursor_position, cursor_position)

gboolean gtk_text_iter_starts_word(const GtkTextIter *i) {
    return is(i, WORD_START);
}
gboolean gtk_text_iter_ends_word(const GtkTextIter *i) {
    return is(i, WORD_END);
}
gboolean gtk_text_iter_starts_sentence(const GtkTextIter *i) {
    return is(i, SENTENCE_START);
}
gboolean gtk_text_iter_ends_sentence(const GtkTextIter *i) {
    return is(i, SENTENCE_END);
}
gboolean gtk_text_iter_is_cursor_position(const GtkTextIter *i) {
    return is(i, CURSOR);
}
static gboolean inside(const GtkTextIter *i, gboolean sentence) {
    KgIter *k = K(i);
    const PangoLogAttr *a = attrs_of(k->buffer, k->index);
    for (int at = k->at; at >= 0; at--) {
        if (sentence ? a[at].is_sentence_start : a[at].is_word_start)
            return k->at < k->line->chars;
        if (sentence ? a[at].is_sentence_end : a[at].is_word_end)
            return FALSE;
    }
    return FALSE;
}
gboolean gtk_text_iter_inside_word(const GtkTextIter *i) {
    return inside(i, FALSE);
}
gboolean gtk_text_iter_inside_sentence(const GtkTextIter *i) {
    return inside(i, TRUE);
}

/* ---- With parts that aren't shown ---- */

int gtk_text_iter_get_visible_line_offset(const GtkTextIter *i) {
    KgIter *k = K(i);
    int n = 0;
    for (int at = 0; at < k->at; at++)
        n += !kg_hidden(k->buffer, k->line, at);
    return n;
}
int gtk_text_iter_get_visible_line_index(const GtkTextIter *i) {
    KgIter *k = K(i);
    int n = 0;
    for (int at = 0; at < k->at; at++)
        if (!kg_hidden(k->buffer, k->line, at))
            n += kg_bytes_at(k->line, at + 1) - kg_bytes_at(k->line, at);
    return n;
}
void gtk_text_iter_set_visible_line_offset(GtkTextIter *i, int offset) {
    KgIter *k = K(i);
    int at = 0;
    for (; at < k->line->chars; at++)
        if (!kg_hidden(k->buffer, k->line, at) && !offset--)
            break;
    go(i, k->index, at);
}
void gtk_text_iter_set_visible_line_index(GtkTextIter *i, int index) {
    KgIter *k = K(i);
    int at = 0;
    for (; at < k->line->chars; at++)
        if (!kg_hidden(k->buffer, k->line, at)) {
            if (index <= 0)
                break;
            index -= kg_bytes_at(k->line, at + 1) - kg_bytes_at(k->line, at);
        }
    go(i, k->index, at);
}
gboolean gtk_text_iter_forward_visible_line(GtkTextIter *i) {
    while (gtk_text_iter_forward_line(i))
        if (!hidden(i))
            return TRUE;
    return FALSE;
}
gboolean gtk_text_iter_backward_visible_line(GtkTextIter *i) {
    while (gtk_text_iter_backward_line(i))
        if (!hidden(i))
            return TRUE;
    return FALSE;
}
gboolean gtk_text_iter_forward_visible_lines(GtkTextIter *i, int n) {
    if (n < 0)
        return gtk_text_iter_backward_visible_lines(i, -n);
    gboolean ok = n > 0;
    while (ok && n--)
        ok = gtk_text_iter_forward_visible_line(i);
    return ok;
}
gboolean gtk_text_iter_backward_visible_lines(GtkTextIter *i, int n) {
    if (n < 0)
        return gtk_text_iter_forward_visible_lines(i, -n);
    gboolean ok = n > 0;
    while (ok && n--)
        ok = gtk_text_iter_backward_visible_line(i);
    return ok;
}

/* ---- Looking for something ---- */

gboolean gtk_text_iter_forward_find_char(GtkTextIter *i, GtkTextCharPredicate f, gpointer data, const GtkTextIter *limit) {
    if (limit && gtk_text_iter_compare(i, limit) >= 0)
        return FALSE;
    while (gtk_text_iter_forward_char(i) && !(limit && gtk_text_iter_compare(i, limit) >= 0))
        if (f(gtk_text_iter_get_char(i), data))
            return TRUE;
    return FALSE;
}
gboolean gtk_text_iter_backward_find_char(GtkTextIter *i, GtkTextCharPredicate f, gpointer data, const GtkTextIter *limit) {
    if (limit && gtk_text_iter_compare(i, limit) <= 0)
        return FALSE;
    while (gtk_text_iter_backward_char(i)) {
        if (f(gtk_text_iter_get_char(i), data))
            return TRUE;
        if (limit && gtk_text_iter_compare(i, limit) <= 0)
            break;
    }
    return FALSE;
}

/* Goes through a text by characters. */
typedef struct {
    GtkTextBuffer *b;
    KgLine *line;
    int index, at;
    const char *p;
    gboolean fold, seen, plain;
} Walk;

static gunichar step(Walk *w) {
    for (;;) {
        while (w->at >= w->line->chars) {
            if (w->index + 1 >= kg_lines(w->b))
                return 0;
            w->line = raw(w->b, ++w->index);
            w->at = 0;
            w->p = w->line->text;
        }
        gunichar c = g_utf8_get_char(w->p);
        int at = w->at++;
        w->p = g_utf8_next_char(w->p);
        if ((w->seen && kg_hidden(w->b, w->line, at)) || (w->plain && c == 0xfffc))
            continue;
        return w->fold ? g_unichar_tolower(g_unichar_toupper(c)) : c;
    }
}
static gboolean fits(Walk w, const gunichar *what, long n, GtkTextIter *end) {
    for (long i = 0; i < n; i++)
        if (step(&w) != what[i])
            return FALSE;
    kg_iter_set(w.b, end, w.index, w.at);
    return TRUE;
}
static gunichar *wanted(const char *s, GtkTextSearchFlags f, long *n) {
    gunichar *u = g_utf8_to_ucs4_fast(s, -1, n);
    for (long i = 0; f & GTK_TEXT_SEARCH_CASE_INSENSITIVE && i < *n; i++)
        u[i] = g_unichar_tolower(g_unichar_toupper(u[i]));
    return u;
}
static Walk walk(const GtkTextIter *i, GtkTextSearchFlags f) {
    KgIter *k = K(i);
    return (Walk) {k->buffer, k->line, k->index, k->at, k->line->text + kg_bytes_at(k->line, k->at),
                   (f & GTK_TEXT_SEARCH_CASE_INSENSITIVE) != 0, (f & GTK_TEXT_SEARCH_VISIBLE_ONLY) != 0,
                   (f & GTK_TEXT_SEARCH_TEXT_ONLY) != 0};
}
gboolean gtk_text_iter_forward_search(const GtkTextIter *i, const char *s, GtkTextSearchFlags f, GtkTextIter *start,
                                      GtkTextIter *end, const GtkTextIter *limit) {
    GtkTextIter a, b;
    long n;
    if (limit && gtk_text_iter_compare(i, limit) >= 0)
        return FALSE;
    gunichar *what = wanted(s, f, &n);
    gboolean found = FALSE;
    Walk w = walk(i, f);
    while (n && !found) {
        Walk here = w;
        gunichar c = step(&w);
        if (!c)
            break;
        /* Where it began, without what was left out */
        here.at = w.at - 1;
        here.index = w.index;
        here.line = w.line;
        here.p = w.line->text + (w.line == here.line ? (g_utf8_prev_char(w.p) - w.line->text) : 0);
        if (c != what[0] || !fits(here, what, n, &b))
            continue;
        kg_iter_set(w.b, &a, here.index, here.at);
        found = !limit || gtk_text_iter_compare(&b, limit) <= 0;
        break;
    }
    g_free(what);
    if (found && start)
        *start = a;
    if (found && end)
        *end = b;
    return found;
}
gboolean gtk_text_iter_backward_search(const GtkTextIter *i, const char *s, GtkTextSearchFlags f, GtkTextIter *start,
                                       GtkTextIter *end, const GtkTextIter *limit) {
    long n;
    GtkTextIter b, a = *i;
    gunichar *what = wanted(s, f, &n);
    gboolean found = FALSE;
    while (n && !found && gtk_text_iter_backward_char(&a)) {
        if (limit && gtk_text_iter_compare(&a, limit) < 0)
            break;
        found = fits(walk(&a, f), what, n, &b) && gtk_text_iter_compare(&b, i) <= 0;
    }
    g_free(what);
    if (found && start)
        *start = a;
    if (found && end)
        *end = b;
    return found;
}

/* ---- Changing the text ---- */

static void mark_put(GtkTextMark *m, GtkTextBuffer *b, KgLine *l, int at) {
    GtkTextMarkFields *f = MARK(m);
    if (f->line != l) {
        if (f->line)
            f->line->marks = g_slist_remove(f->line->marks, m);
        l->marks = g_slist_prepend(l->marks, m);
    }
    f->buffer = b;
    f->line = l;
    f->at = at;
}
/* The end of the line that starts at p, or NULL if it is the last one */
static const char *line_after(const char *p, const char *end) {
    for (; p < end; p++) {
        if (*p == '\n')
            return p + 1;
        if (*p == '\r')
            return p + 1 < end && p[1] == '\n' ? p + 2 : p + 1;
        if ((guchar) *p == 0xe2 && end - p >= 3 && !memcmp(p, "\xe2\x80\xa9", 3))
            return p + 3;
    }
    return NULL;
}
/* Everything that changes the text: takes away what is from a to b and puts something there. After it both are at
 * the end of that. */
static void splice(GtkTextBuffer *b, GtkTextIter *start, GtkTextIter *end, const char *text, int len, GObject *object) {
    GtkTextBufferFields *f = B(b);
    KgIter from = *K(start), to = *K(end);
    KgLine *a = from.line, *z = to.line;
    int new = g_utf8_strlen(text, len), cut = from.at + new, shift = cut - to.at;
    int head = kg_bytes_at(a, from.at), tail = kg_bytes_at(z, to.at);
    GString *all = g_string_sized_new(head + len + z->bytes - tail);
    g_string_append_len(all, a->text, head);
    g_string_append_len(all, text, len);
    g_string_append_len(all, z->text + tail, z->bytes - tail);

    /* Tags: what is put between two characters with one gets it, too. */
    KgLine joined = {0};
    for (guint i = 0; a->spans && i < a->spans->len; i++) {
        KgSpan *s = &g_array_index(a->spans, KgSpan, i);
        span_add(&joined, s->from, MIN(s->to, from.at), s->tag);
    }
    for (guint i = 0; z->spans && i < z->spans->len; i++) {
        KgSpan *s = &g_array_index(z->spans, KgSpan, i);
        if (s->to <= to.at)
            continue;
        gboolean both = s->from <= to.at && had(b, a, from.index, from.at, s->tag);
        span_add(&joined, both ? from.at : MAX(s->from, to.at) + shift, s->to + shift, s->tag);
    }

    GSList *marks = NULL;
    GArray *things = g_array_new(FALSE, FALSE, sizeof(KgThing));
    for (int n = from.index; n <= to.index; n++) {
        KgLine *l = raw(b, n);
        for (GSList *m = l->marks; m; m = m->next) {
            GtkTextMarkFields *k = MARK(m->data);
            gboolean before = n == from.index && k->at < from.at, after = n == to.index && k->at > to.at;
            k->at = before ? k->at : after ? k->at + shift : k->left_gravity ? from.at : cut;
            k->line = NULL;
            marks = g_slist_prepend(marks, m->data);
        }
        g_clear_pointer(&l->marks, g_slist_free);
        for (guint i = 0; l->things && i < l->things->len; i++) {
            KgThing t = g_array_index(l->things, KgThing, i);
            if (n == from.index && t.at < from.at) {
            } else if (n == to.index && t.at >= to.at) {
                t.at += shift;
            } else {
                if (GTK_IS_TEXT_CHILD_ANCHOR(t.object)) {
                    ANCHOR(t.object)->deleted = TRUE;
                    ANCHOR(t.object)->line = NULL;
                    while (ANCHOR(t.object)->widgets) {
                        GtkWidget *w = ANCHOR(t.object)->widgets->data;
                        ANCHOR(t.object)->widgets = g_list_remove(ANCHOR(t.object)->widgets, w);
                        if (GTK_IS_TEXT_VIEW(gtk_widget_get_parent(w)))
                            gtk_text_view_remove(GTK_TEXT_VIEW(gtk_widget_get_parent(w)), w);
                    }
                }
                g_object_unref(t.object);
                continue;
            }
            g_array_append_val(things, t);
        }
        if (l->things)
            g_array_set_clear_func(l->things, NULL);
        g_clear_pointer(&l->things, g_array_unref);
    }
    if (object) {
        KgThing t = {from.at, g_object_ref(object)};
        guint i = 0;
        while (i < things->len && g_array_index(things, KgThing, i).at < t.at)
            i++;
        g_array_insert_val(things, i, t);
    }

    /* Into lines again. The first stays the one it was. */
    GPtrArray *made = g_ptr_array_new();
    const char *p = all->str, *stop = all->str + all->len;
    gboolean final = to.index + 1 == (int) f->lines->len;
    for (;;) {
        const char *next = line_after(p, stop);
        g_ptr_array_add(made, line_new(p, (next ? next : stop) - p));
        if (!next || (next == stop && !final))
            break;
        p = next;
    }
    KgLine *first = made->pdata[0];
    kg_shown_changed(a);
    KgLine keep = *a;
    if (keep.spans)
        g_array_unref(keep.spans);
    g_free(keep.text);
    *a = *first;
    a->shown = keep.shown;
    a->index = keep.index;
    a->start = keep.start;
    g_free(first);
    made->pdata[0] = a;
    for (int n = from.index + 1; n <= to.index; n++)
        line_free(raw(b, n));
    int more = (int) made->len - (to.index - from.index + 1), old = f->lines->len;
    if (more > 0)
        g_ptr_array_set_size(f->lines, old + more);
    memmove(f->lines->pdata + from.index + made->len, f->lines->pdata + to.index + 1, (old - to.index - 1) * sizeof(gpointer));
    if (more < 0) {
        /* They are elsewhere in it now. */
        g_ptr_array_set_free_func(f->lines, NULL);
        g_ptr_array_set_size(f->lines, old + more);
        g_ptr_array_set_free_func(f->lines, line_free);
    }
    memcpy(f->lines->pdata + from.index, made->pdata, made->len * sizeof(gpointer));
    f->good = MIN(f->good, from.index + 1);
    f->stamp++;

    /* What was in the text goes to its lines. */
    int base = 0, end_line = from.index, end_at = cut;
    for (guint n = 0; n < made->len; n++) {
        KgLine *l = made->pdata[n];
        gboolean here = n + 1 == made->len;
        for (guint i = 0; joined.spans && i < joined.spans->len; i++) {
            KgSpan *s = &g_array_index(joined.spans, KgSpan, i);
            span_add(l, MAX(s->from - base, 0), MIN(s->to - base, l->chars), s->tag);
        }
        for (GSList *m = marks; m; m = m->next) {
            GtkTextMarkFields *k = MARK(m->data);
            if (!k->line && k->at >= base && (here || k->at < base + l->chars))
                mark_put(m->data, b, l, k->at - base);
        }
        for (guint i = 0; i < things->len; i++) {
            KgThing t = g_array_index(things, KgThing, i);
            if (t.at < base || t.at >= base + l->chars)
                continue;
            t.at -= base;
            if (!l->things) {
                l->things = g_array_new(FALSE, FALSE, sizeof(KgThing));
                g_array_set_clear_func(l->things, thing_clear);
            }
            g_array_append_val(l->things, t);
            if (GTK_IS_TEXT_CHILD_ANCHOR(t.object)) {
                ANCHOR(t.object)->buffer = b;
                ANCHOR(t.object)->line = l;
            }
        }
        if (cut >= base && (here || cut < base + l->chars)) {
            end_line = from.index + n;
            end_at = cut - base;
        }
        base += l->chars;
    }
    /* Marks at the very end of a line that has another after it */
    for (GSList *m = marks; m; m = m->next) {
        GtkTextMarkFields *k = MARK(m->data);
        KgLine *l = k->line;
        int at = index_of(b, l);
        if (k->at >= l->chars && at + 1 < kg_lines(b))
            mark_put(m->data, b, raw(b, at + 1), 0);
    }
    kg_iter_set(b, start, end_line, end_at);
    *end = *start;
    g_slist_free(marks);
    g_array_unref(things);
    g_ptr_array_unref(made);
    g_clear_pointer(&joined.spans, g_array_unref);
    g_string_free(all, TRUE);
}

/* ---- Undo ---- */

typedef struct {
    gboolean insert;
    int at;
    char *text;
} Step;
typedef struct {
    GArray *steps;
    int from, to; /* the selection before */
} Group;

static void group_free(gpointer data) {
    Group *g = data;
    g_array_unref(g->steps);
    g_free(g);
}
static void step_clear(gpointer data) {
    g_free(((Step *) data)->text);
}
static void undo_known(GtkTextBuffer *b) {
    gtk_text_buffer__put_can_undo(b, B(b)->enable_undo && B(b)->undone > 0);
    gtk_text_buffer__put_can_redo(b, B(b)->enable_undo && B(b)->undone < (int) B(b)->undo->len);
}
static void forget_undo(GtkTextBuffer *b) {
    g_ptr_array_set_size(B(b)->undo, 0);
    B(b)->saved = B(b)->modified ? -1 : 0;
    B(b)->undone = 0;
    B(b)->grouped = FALSE;
    undo_known(b);
}
static int offset_of(GtkTextMark *m) {
    KgLine *l = kg_line(MARK(m)->buffer, index_of(MARK(m)->buffer, MARK(m)->line));
    return l->start + MARK(m)->at;
}
static void remember(GtkTextBuffer *b, gboolean insert, int at, const char *text, int len) {
    GtkTextBufferFields *f = B(b);
    if (!f->enable_undo || f->irreversible || f->busy)
        return;
    if ((int) f->undo->len > f->undone) {
        g_ptr_array_set_size(f->undo, f->undone);
        if (f->saved > f->undone)
            f->saved = -1;
    }
    Group *g = f->undone ? f->undo->pdata[f->undone - 1] : NULL;
    Step *s = g && g->steps->len ? &g_array_index(g->steps, Step, g->steps->len - 1) : NULL;
    gboolean one = g_utf8_strlen(text, len) == 1, join = FALSE;
    if (s && one && s->insert == insert && !strchr(s->text, '\n') && *text != '\n' && f->saved != f->undone) {
        /* Letter by letter, up to the next word */
        int n = g_utf8_strlen(s->text, -1);
        gboolean word = !g_ascii_isspace(*text), was = !g_ascii_isspace(s->text[strlen(s->text) - 1]);
        if (insert && at == s->at + n && !(word && !was)) {
            char *t = g_strndup(text, len), *now = g_strconcat(s->text, t, NULL);
            g_free(t);
            g_free(s->text);
            s->text = now;
            join = TRUE;
        } else if (!insert && (at + 1 == s->at || at == s->at)) {
            char *t = g_strndup(text, len), *now = at == s->at ? g_strconcat(s->text, t, NULL) : g_strconcat(t, s->text, NULL);
            g_free(t);
            g_free(s->text);
            s->text = now;
            s->at = at;
            join = TRUE;
        }
    }
    if (join)
        return;
    if (!g || !f->user || !f->grouped) {
        g = g_new0(Group, 1);
        g->steps = g_array_new(FALSE, FALSE, sizeof(Step));
        g_array_set_clear_func(g->steps, step_clear);
        g->from = offset_of(f->bound);
        g->to = offset_of(f->insert);
        g_ptr_array_add(f->undo, g);
        f->undone++;
        f->grouped = f->user > 0;
        if (f->levels && f->undo->len > f->levels) {
            g_ptr_array_remove_index(f->undo, 0);
            f->undone--;
            f->saved--;
        }
    }
    Step new = {insert, at, g_strndup(text, len)};
    g_array_append_val(g->steps, new);
    undo_known(b);
}
static void replay(GtkTextBuffer *b, const Step *s, gboolean insert) {
    GtkTextIter from, to;
    gtk_text_buffer_get_iter_at_offset(b, &from, s->at);
    if (insert) {
        gtk_text_buffer_insert(b, &from, s->text, -1);
    } else {
        gtk_text_buffer_get_iter_at_offset(b, &to, s->at + g_utf8_strlen(s->text, -1));
        gtk_text_buffer_delete(b, &from, &to);
    }
    gtk_text_buffer_place_cursor(b, &from);
}
static void real_undo(GtkTextBuffer *b) {
    GtkTextBufferFields *f = B(b);
    if (!f->can_undo)
        return;
    Group *g = f->undo->pdata[f->undone - 1];
    f->busy++;
    gtk_text_buffer_begin_user_action(b);
    for (guint i = g->steps->len; i--;)
        replay(b, &g_array_index(g->steps, Step, i), !g_array_index(g->steps, Step, i).insert);
    GtkTextIter from, to;
    gtk_text_buffer_get_iter_at_offset(b, &from, g->from);
    gtk_text_buffer_get_iter_at_offset(b, &to, g->to);
    gtk_text_buffer_select_range(b, &to, &from);
    gtk_text_buffer_end_user_action(b);
    f->busy--;
    f->undone--;
    f->grouped = FALSE;
    gtk_text_buffer_set_modified(b, f->saved != f->undone);
    undo_known(b);
}
static void real_redo(GtkTextBuffer *b) {
    GtkTextBufferFields *f = B(b);
    if (!f->can_redo)
        return;
    Group *g = f->undo->pdata[f->undone];
    f->busy++;
    gtk_text_buffer_begin_user_action(b);
    for (guint i = 0; i < g->steps->len; i++)
        replay(b, &g_array_index(g->steps, Step, i), g_array_index(g->steps, Step, i).insert);
    gtk_text_buffer_end_user_action(b);
    f->busy--;
    f->undone++;
    f->grouped = FALSE;
    gtk_text_buffer_set_modified(b, f->saved != f->undone);
    undo_known(b);
}
void gtk_text_buffer_undo(GtkTextBuffer *b) {
    if (B(b)->can_undo)
        g_signal_emit_by_name(b, "undo");
}
void gtk_text_buffer_redo(GtkTextBuffer *b) {
    if (B(b)->can_redo)
        g_signal_emit_by_name(b, "redo");
}
guint gtk_text_buffer_get_max_undo_levels(GtkTextBuffer *b) {
    return B(b)->levels;
}
void gtk_text_buffer_set_max_undo_levels(GtkTextBuffer *b, guint n) {
    B(b)->levels = n;
}
void gtk_text_buffer_begin_irreversible_action(GtkTextBuffer *b) {
    if (!B(b)->irreversible++)
        forget_undo(b);
}
void gtk_text_buffer_end_irreversible_action(GtkTextBuffer *b) {
    if (B(b)->irreversible && !--B(b)->irreversible)
        forget_undo(b);
}
void gtk_text_buffer_begin_user_action(GtkTextBuffer *b) {
    if (!B(b)->user++) {
        B(b)->grouped = FALSE;
        g_signal_emit_by_name(b, "begin-user-action");
    }
}
void gtk_text_buffer_end_user_action(GtkTextBuffer *b) {
    if (B(b)->user && !--B(b)->user) {
        B(b)->grouped = FALSE;
        g_signal_emit_by_name(b, "end-user-action");
    }
}
gboolean gtk_text_buffer_get_modified(GtkTextBuffer *b) {
    return B(b)->modified;
}
void gtk_text_buffer_set_modified(GtkTextBuffer *b, gboolean on) {
    if (!on)
        B(b)->saved = B(b)->undone;
    if (B(b)->modified == !!on)
        return;
    B(b)->modified = !!on;
    g_signal_emit_by_name(b, "modified-changed");
}

/* ---- Signals that change the text ---- */

static void selection_known(GtkTextBuffer *b) {
    GtkTextBufferFields *f = B(b);
    int at = offset_of(f->insert);
    gtk_text_buffer__put_cursor_position(b, at);
    gtk_text_buffer__put_has_selection(b, at != offset_of(f->bound));
    if (f->clipboards)
        kg_text_publish(b);
}
static void changed_now(GtkTextBuffer *b) {
    if (!B(b)->busy)
        gtk_text_buffer_set_modified(b, TRUE);
    g_signal_emit_by_name(b, "changed");
    selection_known(b);
}
static void real_insert(GtkTextBuffer *b, GtkTextIter *i, const char *s, int len) {
    len = len < 0 ? (int) strlen(s) : len;
    GtkTextIter end = *i;
    remember(b, TRUE, gtk_text_iter_get_offset(i), s, len);
    splice(b, i, &end, s, len, NULL);
    changed_now(b);
    K(i);
}
static void real_delete(GtkTextBuffer *b, GtkTextIter *from, GtkTextIter *to) {
    char *s = gtk_text_iter_get_slice(from, to);
    remember(b, FALSE, gtk_text_iter_get_offset(from), s, strlen(s));
    g_free(s);
    splice(b, from, to, "", 0, NULL);
    changed_now(b);
}
static void insert_object(GtkTextBuffer *b, GtkTextIter *i, GObject *o) {
    GtkTextIter end = *i;
    remember(b, TRUE, gtk_text_iter_get_offset(i), OBJECT, 3);
    splice(b, i, &end, OBJECT, 3, o);
    changed_now(b);
}
static void real_paintable(GtkTextBuffer *b, GtkTextIter *i, GdkPaintable *p) {
    insert_object(b, i, G_OBJECT(p));
}
static void real_anchor(GtkTextBuffer *b, GtkTextIter *i, GtkTextChildAnchor *a) {
    insert_object(b, i, G_OBJECT(a));
}
void gtk_text_buffer_insert(GtkTextBuffer *b, GtkTextIter *i, const char *s, int len) {
    len = len < 0 ? (int) strlen(s) : len;
    const char *bad;
    if (!len)
        return;
    if (!g_utf8_validate(s, len, &bad)) {
        g_critical("gtk_text_buffer_insert: not UTF-8");
        return;
    }
    K(i);
    g_signal_emit_by_name(b, "insert-text", i, s, len);
}
void gtk_text_buffer_delete(GtkTextBuffer *b, GtkTextIter *from, GtkTextIter *to) {
    if (gtk_text_iter_equal(from, to))
        return;
    gtk_text_iter_order(from, to);
    g_signal_emit_by_name(b, "delete-range", from, to);
}
void gtk_text_buffer_insert_paintable(GtkTextBuffer *b, GtkTextIter *i, GdkPaintable *p) {
    K(i);
    g_signal_emit_by_name(b, "insert-paintable", i, p);
}
void gtk_text_buffer_insert_child_anchor(GtkTextBuffer *b, GtkTextIter *i, GtkTextChildAnchor *a) {
    K(i);
    g_object_ref(a);
    g_signal_emit_by_name(b, "insert-child-anchor", i, a);
    g_object_unref(a);
}
GtkTextChildAnchor *gtk_text_buffer_create_child_anchor(GtkTextBuffer *b, GtkTextIter *i) {
    GtkTextChildAnchor *a = gtk_text_child_anchor_new();
    gtk_text_buffer_insert_child_anchor(b, i, a);
    g_object_unref(a);
    return a;
}
void gtk_text_buffer_set_text(GtkTextBuffer *b, const char *s, int len) {
    GtkTextIter from, to;
    s = s ? s : "";
    gtk_text_buffer_begin_irreversible_action(b);
    gtk_text_buffer_get_bounds(b, &from, &to);
    gtk_text_buffer_delete(b, &from, &to);
    gtk_text_buffer_get_start_iter(b, &from);
    gtk_text_buffer_insert(b, &from, s, len);
    gtk_text_buffer_end_irreversible_action(b);
}
void gtk_text_buffer_insert_at_cursor(GtkTextBuffer *b, const char *s, int len) {
    GtkTextIter i;
    gtk_text_buffer_get_iter_at_mark(b, &i, B(b)->insert);
    gtk_text_buffer_insert(b, &i, s, len);
}
gboolean gtk_text_buffer_insert_interactive(GtkTextBuffer *b, GtkTextIter *i, const char *s, int len, gboolean otherwise) {
    if (!gtk_text_iter_can_insert(i, otherwise))
        return FALSE;
    gtk_text_buffer_begin_user_action(b);
    gtk_text_buffer_insert(b, i, s, len);
    gtk_text_buffer_end_user_action(b);
    return TRUE;
}
gboolean gtk_text_buffer_insert_interactive_at_cursor(GtkTextBuffer *b, const char *s, int len, gboolean otherwise) {
    GtkTextIter i;
    gtk_text_buffer_get_iter_at_mark(b, &i, B(b)->insert);
    return gtk_text_buffer_insert_interactive(b, &i, s, len, otherwise);
}
void gtk_text_buffer_insert_range(GtkTextBuffer *b, GtkTextIter *i, const GtkTextIter *from, const GtkTextIter *to) {
    /* Kept first: it may be the same text. */
    GtkTextIter a = *from, z = *to;
    gtk_text_iter_order(&a, &z);
    int start = gtk_text_iter_get_offset(&a), n = gtk_text_iter_get_offset(&z) - start, to_here = gtk_text_iter_get_offset(i);
    char *s = gtk_text_iter_get_slice(&a, &z);
    GArray *spans = g_array_new(FALSE, FALSE, sizeof(KgSpan)), *things = g_array_new(FALSE, FALSE, sizeof(KgThing));
    for (int l = K(&a)->index; l <= K(&z)->index; l++) {
        KgLine *line = kg_line(IT(&a)->buffer, l);
        for (guint k = 0; line->spans && k < line->spans->len; k++) {
            KgSpan p = g_array_index(line->spans, KgSpan, k);
            p.from = MAX(p.from + line->start - start, 0);
            p.to = MIN(p.to + line->start - start, n);
            if (p.from < p.to)
                g_array_append_val(spans, p);
        }
        for (guint k = 0; line->things && k < line->things->len; k++) {
            KgThing p = g_array_index(line->things, KgThing, k);
            p.at += line->start - start;
            if (p.at >= 0 && p.at < n && GDK_IS_PAINTABLE(p.object))
                g_array_append_val(things, p);
        }
    }
    gtk_text_buffer_begin_user_action(b);
    const char *p = s;
    int at = 0;
    for (guint k = 0; k <= things->len; k++) {
        int until = k < things->len ? g_array_index(things, KgThing, k).at : n;
        const char *q = g_utf8_offset_to_pointer(p, until - at);
        gtk_text_buffer_insert(b, i, p, q - p);
        if (k < things->len) {
            gtk_text_buffer_insert_paintable(b, i, GDK_PAINTABLE(g_array_index(things, KgThing, k).object));
            q = g_utf8_next_char(q);
            until++;
        }
        p = q;
        at = until;
    }
    for (guint k = 0; k < spans->len; k++) {
        KgSpan *q = &g_array_index(spans, KgSpan, k);
        GtkTextIter x, y;
        gtk_text_buffer_get_iter_at_offset(b, &x, to_here + q->from);
        gtk_text_buffer_get_iter_at_offset(b, &y, to_here + q->to);
        gtk_text_buffer_apply_tag(b, q->tag, &x, &y);
    }
    gtk_text_buffer_end_user_action(b);
    g_array_unref(spans);
    g_array_unref(things);
    g_free(s);
}
gboolean gtk_text_buffer_insert_range_interactive(GtkTextBuffer *b, GtkTextIter *i, const GtkTextIter *from,
                                                  const GtkTextIter *to, gboolean otherwise) {
    if (!gtk_text_iter_can_insert(i, otherwise))
        return FALSE;
    gtk_text_buffer_insert_range(b, i, from, to);
    return TRUE;
}
static void insert_tagged(GtkTextBuffer *b, GtkTextIter *i, const char *s, int len, GPtrArray *tags) {
    int at = gtk_text_iter_get_offset(i);
    gtk_text_buffer_insert(b, i, s, len);
    GtkTextIter from;
    gtk_text_buffer_get_iter_at_offset(b, &from, at);
    for (guint n = 0; n < tags->len; n++)
        gtk_text_buffer_apply_tag(b, tags->pdata[n], &from, i);
    g_ptr_array_unref(tags);
}
void gtk_text_buffer_insert_with_tags(GtkTextBuffer *b, GtkTextIter *i, const char *s, int len, GtkTextTag *first, ...) {
    GPtrArray *a = g_ptr_array_new();
    va_list l;
    va_start(l, first);
    for (GtkTextTag *t = first; t; t = va_arg(l, GtkTextTag *))
        g_ptr_array_add(a, t);
    va_end(l);
    insert_tagged(b, i, s, len, a);
}
void gtk_text_buffer_insert_with_tags_by_name(GtkTextBuffer *b, GtkTextIter *i, const char *s, int len, const char *first, ...) {
    GPtrArray *a = g_ptr_array_new();
    va_list l;
    va_start(l, first);
    for (const char *n = first; n; n = va_arg(l, const char *)) {
        GtkTextTag *t = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(b), n);
        if (t)
            g_ptr_array_add(a, t);
        else
            g_warning("There is no tag '%s'", n);
    }
    va_end(l);
    insert_tagged(b, i, s, len, a);
}
static void rgba_of(PangoAttribute *a, GdkRGBA *c) {
    PangoColor *p = &((PangoAttrColor *) a)->color;
    *c = (GdkRGBA) {p->red / 65535.0, p->green / 65535.0, p->blue / 65535.0, 1};
}
static GtkTextTag *tag_from(GtkTextBuffer *b, PangoAttrIterator *it) {
    GSList *all = pango_attr_iterator_get_attrs(it);
    GtkTextTag *t = all ? gtk_text_buffer_create_tag(b, NULL, NULL) : NULL;
    for (GSList *l = all; l; l = l->next) {
        PangoAttribute *a = l->data;
        int n = ((PangoAttrInt *) a)->value;
        GdkRGBA c;
        switch (a->klass->type) {
#define INT(kind, name) \
    case PANGO_ATTR_##kind: \
        g_object_set(t, name, n, NULL); \
        break;
            INT(STYLE, "style") INT(WEIGHT, "weight") INT(VARIANT, "variant") INT(STRETCH, "stretch")
            INT(UNDERLINE, "underline") INT(STRIKETHROUGH, "strikethrough") INT(RISE, "rise")
            INT(LETTER_SPACING, "letter-spacing") INT(OVERLINE, "overline") INT(FALLBACK, "fallback")
            INT(ALLOW_BREAKS, "allow-breaks") INT(TEXT_TRANSFORM, "text-transform")
            case PANGO_ATTR_SIZE:
                g_object_set(t, "size", n, NULL);
                break;
            case PANGO_ATTR_SCALE:
                g_object_set(t, "scale", ((PangoAttrFloat *) a)->value, NULL);
                break;
            case PANGO_ATTR_FAMILY:
                g_object_set(t, "family", ((PangoAttrString *) a)->value, NULL);
                break;
            case PANGO_ATTR_FONT_FEATURES:
                g_object_set(t, "font-features", ((PangoAttrFontFeatures *) a)->features, NULL);
                break;
            case PANGO_ATTR_FONT_DESC:
                g_object_set(t, "font-desc", ((PangoAttrFontDesc *) a)->desc, NULL);
                break;
            case PANGO_ATTR_FOREGROUND:
                rgba_of(a, &c);
                g_object_set(t, "foreground-rgba", &c, NULL);
                break;
            case PANGO_ATTR_BACKGROUND:
                rgba_of(a, &c);
                g_object_set(t, "background-rgba", &c, NULL);
                break;
            case PANGO_ATTR_UNDERLINE_COLOR:
                rgba_of(a, &c);
                g_object_set(t, "underline-rgba", &c, NULL);
                break;
            case PANGO_ATTR_STRIKETHROUGH_COLOR:
                rgba_of(a, &c);
                g_object_set(t, "strikethrough-rgba", &c, NULL);
                break;
            default:
                break;
#undef INT
        }
    }
    g_slist_free_full(all, (GDestroyNotify) pango_attribute_destroy);
    return t;
}
void gtk_text_buffer_insert_markup(GtkTextBuffer *b, GtkTextIter *i, const char *markup, int len) {
    PangoAttrList *attrs = NULL;
    char *text = NULL;
    GError *e = NULL;
    if (!pango_parse_markup(markup, len, 0, &attrs, &text, NULL, &e)) {
        g_warning("Invalid markup string: %s", e->message);
        g_error_free(e);
        return;
    }
    PangoAttrIterator *it = pango_attr_list_get_iterator(attrs);
    int n = strlen(text);
    do {
        int from, to;
        pango_attr_iterator_range(it, &from, &to);
        if (from >= n)
            break;
        to = MIN(to, n);
        GPtrArray *a = g_ptr_array_new();
        GtkTextTag *t = tag_from(b, it);
        if (t)
            g_ptr_array_add(a, t);
        insert_tagged(b, i, text + from, to - from, a);
    } while (pango_attr_iterator_next(it));
    pango_attr_iterator_destroy(it);
    pango_attr_list_unref(attrs);
    g_free(text);
}

gboolean gtk_text_buffer_delete_interactive(GtkTextBuffer *b, GtkTextIter *from, GtkTextIter *to, gboolean otherwise) {
    gtk_text_iter_order(from, to);
    if (gtk_text_iter_equal(from, to))
        return FALSE;
    /* From the end, by parts that can and can't be changed */
    gboolean did = FALSE;
    int start = gtk_text_iter_get_offset(from);
    GtkTextIter end = *to;
    gtk_text_buffer_begin_user_action(b);
    while (gtk_text_iter_get_offset(&end) > start) {
        GtkTextIter a = end, before = end;
        gtk_text_iter_backward_char(&before);
        gboolean can = gtk_text_iter_editable(&before, otherwise);
        while (gtk_text_iter_backward_to_tag_toggle(&a, NULL) && gtk_text_iter_get_offset(&a) > start) {
            before = a;
            gtk_text_iter_backward_char(&before);
            if (gtk_text_iter_editable(&before, otherwise) != can)
                break;
        }
        if (gtk_text_iter_get_offset(&a) < start)
            gtk_text_iter_set_offset(&a, start);
        if (can) {
            gtk_text_buffer_delete(b, &a, &end);
            did = TRUE;
        }
        end = a;
    }
    gtk_text_buffer_end_user_action(b);
    gtk_text_buffer_get_iter_at_offset(b, from, start);
    *to = *from;
    return did;
}
gboolean gtk_text_buffer_backspace(GtkTextBuffer *b, GtkTextIter *i, gboolean interactive, gboolean otherwise) {
    GtkTextIter from = *i, to = *i;
    if (!gtk_text_iter_backward_cursor_position(&from) || gtk_text_iter_equal(&from, &to))
        return FALSE;
    if (interactive) {
        if (!gtk_text_buffer_delete_interactive(b, &from, &to, otherwise))
            return FALSE;
    } else {
        gtk_text_buffer_delete(b, &from, &to);
    }
    gtk_text_buffer_place_cursor(b, &from);
    *i = from;
    K(i);
    return TRUE;
}

/* ---- Places in it ---- */

int gtk_text_buffer_get_line_count(GtkTextBuffer *b) {
    return kg_lines(b);
}
int gtk_text_buffer_get_char_count(GtkTextBuffer *b) {
    KgLine *l = kg_line(b, kg_lines(b) - 1);
    return l->start + l->chars;
}
void gtk_text_buffer_get_iter_at_offset(GtkTextBuffer *b, GtkTextIter *i, int offset) {
    kg_iter_set(b, i, 0, 0);
    gtk_text_iter_set_offset(i, offset);
}
gboolean gtk_text_buffer_get_iter_at_line(GtkTextBuffer *b, GtkTextIter *i, int line) {
    kg_iter_set(b, i, line < 0 ? G_MAXINT : line, 0);
    return line >= 0 && line < kg_lines(b);
}
gboolean gtk_text_buffer_get_iter_at_line_offset(GtkTextBuffer *b, GtkTextIter *i, int line, int at) {
    if (!gtk_text_buffer_get_iter_at_line(b, i, line))
        return FALSE;
    int most = kg_line_end(b, raw(b, line));
    kg_iter_set(b, i, line, MIN(at, most));
    return at <= most;
}
gboolean gtk_text_buffer_get_iter_at_line_index(GtkTextBuffer *b, GtkTextIter *i, int line, int index) {
    if (!gtk_text_buffer_get_iter_at_line(b, i, line))
        return FALSE;
    KgLine *l = raw(b, line);
    int at = kg_chars_at(l, index), most = kg_line_end(b, l);
    kg_iter_set(b, i, line, MIN(at, most));
    return at <= most;
}
void gtk_text_buffer_get_start_iter(GtkTextBuffer *b, GtkTextIter *i) {
    kg_iter_set(b, i, 0, 0);
}
void gtk_text_buffer_get_end_iter(GtkTextBuffer *b, GtkTextIter *i) {
    kg_iter_set(b, i, G_MAXINT, 0);
}
void gtk_text_buffer_get_bounds(GtkTextBuffer *b, GtkTextIter *from, GtkTextIter *to) {
    kg_iter_set(b, from, 0, 0);
    kg_iter_set(b, to, G_MAXINT, 0);
}
void gtk_text_buffer_get_iter_at_mark(GtkTextBuffer *b, GtkTextIter *i, GtkTextMark *m) {
    if (!MARK(m)->line || MARK(m)->buffer != b) {
        g_critical("gtk_text_buffer_get_iter_at_mark: that mark isn't in this text");
        kg_iter_set(b, i, 0, 0);
        return;
    }
    kg_iter_set(b, i, index_of(b, MARK(m)->line), MARK(m)->at);
}
void gtk_text_buffer_get_iter_at_child_anchor(GtkTextBuffer *b, GtkTextIter *i, GtkTextChildAnchor *a) {
    KgLine *l = ANCHOR(a)->line;
    kg_iter_set(b, i, l ? index_of(b, l) : 0, 0);
    for (guint n = 0; l && l->things && n < l->things->len; n++)
        if (g_array_index(l->things, KgThing, n).object == (GObject *) a)
            kg_iter_set(b, i, index_of(b, l), g_array_index(l->things, KgThing, n).at);
}

/* ---- Marks ---- */

static void mark_moved(GtkTextBuffer *b, GtkTextMark *m, const GtkTextIter *i) {
    GtkTextIter to = *i;
    KgIter *k = K(&to);
    gboolean here = MARK(m)->line == k->line && MARK(m)->at == k->at;
    if (here && (m == B(b)->insert || m == B(b)->bound))
        return;
    mark_put(m, b, k->line, k->at);
    if (m == B(b)->insert || m == B(b)->bound)
        B(b)->grouped = FALSE;
    g_signal_emit_by_name(b, "mark-set", &to, m);
    if (m == B(b)->insert || m == B(b)->bound)
        selection_known(b);
}
void gtk_text_buffer_add_mark(GtkTextBuffer *b, GtkTextMark *m, const GtkTextIter *i) {
    if (MARK(m)->buffer) {
        g_critical("gtk_text_buffer_add_mark: that mark is in a text already");
        return;
    }
    if (MARK(m)->name && g_hash_table_contains(B(b)->marks, MARK(m)->name)) {
        g_critical("Mark %s already exists in buffer", MARK(m)->name);
        return;
    }
    g_object_ref(m);
    MARK(m)->deleted = FALSE;
    if (MARK(m)->name)
        g_hash_table_insert(B(b)->marks, g_strdup(MARK(m)->name), m);
    mark_moved(b, m, i);
}
GtkTextMark *gtk_text_buffer_create_mark(GtkTextBuffer *b, const char *name, const GtkTextIter *i, gboolean left) {
    GtkTextMark *m = name ? g_hash_table_lookup(B(b)->marks, name) : NULL;
    if (m) {
        mark_moved(b, m, i);
        return m;
    }
    m = gtk_text_mark_new(name, left);
    gtk_text_buffer_add_mark(b, m, i);
    g_object_unref(m);
    return m;
}
void gtk_text_buffer_move_mark(GtkTextBuffer *b, GtkTextMark *m, const GtkTextIter *i) {
    mark_moved(b, m, i);
}
void gtk_text_buffer_delete_mark(GtkTextBuffer *b, GtkTextMark *m) {
    if (MARK(m)->buffer != b || !MARK(m)->line)
        return;
    if (m == B(b)->insert || m == B(b)->bound) {
        g_warning("The cursor and the selection can't be deleted");
        return;
    }
    MARK(m)->line->marks = g_slist_remove(MARK(m)->line->marks, m);
    MARK(m)->line = NULL;
    MARK(m)->buffer = NULL;
    MARK(m)->deleted = TRUE;
    if (MARK(m)->name)
        g_hash_table_remove(B(b)->marks, MARK(m)->name);
    g_signal_emit_by_name(b, "mark-deleted", m);
    g_object_unref(m);
}
GtkTextMark *gtk_text_buffer_get_mark(GtkTextBuffer *b, const char *name) {
    return g_hash_table_lookup(B(b)->marks, name);
}
void gtk_text_buffer_move_mark_by_name(GtkTextBuffer *b, const char *name, const GtkTextIter *i) {
    GtkTextMark *m = gtk_text_buffer_get_mark(b, name);
    if (m)
        mark_moved(b, m, i);
    else
        g_warning("There is no mark '%s'", name);
}
void gtk_text_buffer_delete_mark_by_name(GtkTextBuffer *b, const char *name) {
    GtkTextMark *m = gtk_text_buffer_get_mark(b, name);
    if (m)
        gtk_text_buffer_delete_mark(b, m);
}
GtkTextMark *gtk_text_buffer_get_insert(GtkTextBuffer *b) {
    return B(b)->insert;
}
GtkTextMark *gtk_text_buffer_get_selection_bound(GtkTextBuffer *b) {
    return B(b)->bound;
}
void gtk_text_buffer_select_range(GtkTextBuffer *b, const GtkTextIter *ins, const GtkTextIter *bound) {
    GtkTextIter i = *ins, j = *bound;
    mark_moved(b, B(b)->insert, &i);
    mark_moved(b, B(b)->bound, &j);
}
void gtk_text_buffer_place_cursor(GtkTextBuffer *b, const GtkTextIter *i) {
    gtk_text_buffer_select_range(b, i, i);
}
gboolean gtk_text_buffer_get_selection_bounds(GtkTextBuffer *b, GtkTextIter *from, GtkTextIter *to) {
    GtkTextIter x, y;
    gtk_text_buffer_get_iter_at_mark(b, &x, B(b)->bound);
    gtk_text_buffer_get_iter_at_mark(b, &y, B(b)->insert);
    gtk_text_iter_order(&x, &y);
    if (from)
        *from = x;
    if (to)
        *to = y;
    return !gtk_text_iter_equal(&x, &y);
}
gboolean gtk_text_buffer_delete_selection(GtkTextBuffer *b, gboolean interactive, gboolean otherwise) {
    GtkTextIter from, to;
    if (!gtk_text_buffer_get_selection_bounds(b, &from, &to))
        return FALSE;
    if (interactive)
        return gtk_text_buffer_delete_interactive(b, &from, &to, otherwise);
    gtk_text_buffer_delete(b, &from, &to);
    return TRUE;
}

gboolean gtk_text_mark_get_deleted(GtkTextMark *m) {
    return !MARK(m)->line;
}
GtkTextBuffer *gtk_text_mark_get_buffer(GtkTextMark *m) {
    return MARK(m)->line ? MARK(m)->buffer : NULL;
}
gboolean gtk_text_mark_get_visible(GtkTextMark *m) {
    return MARK(m)->visible;
}
void gtk_text_mark_set_visible(GtkTextMark *m, gboolean on) {
    MARK(m)->visible = on;
    if (MARK(m)->buffer)
        g_signal_emit_by_name(MARK(m)->buffer, "changed");
}

/* ---- Places for widgets ---- */

GtkTextChildAnchor *gtk_text_child_anchor_new_with_replacement(const char *s) {
    GtkTextChildAnchor *a = gtk_text_child_anchor_new();
    ANCHOR(a)->instead = g_strdup(s);
    return a;
}
void gtk_text_child_anchor__finalize(GtkTextChildAnchor *a) {
    g_free(ANCHOR(a)->instead);
    g_list_free(ANCHOR(a)->widgets);
}
gboolean gtk_text_child_anchor_get_deleted(GtkTextChildAnchor *a) {
    return ANCHOR(a)->deleted;
}
GtkWidget **gtk_text_child_anchor_get_widgets(GtkTextChildAnchor *a, guint *n) {
    guint i = 0;
    *n = g_list_length(ANCHOR(a)->widgets);
    GtkWidget **out = g_new0(GtkWidget *, *n + 1);
    for (GList *l = ANCHOR(a)->widgets; l; l = l->next)
        out[i++] = l->data;
    return out;
}

/* ---- Applying tags ---- */

static void each_line(GtkTextIter *from, GtkTextIter *to, GtkTextTag *t, gboolean on) {
    KgIter *f = K(from), *l = K(to);
    for (int n = f->index; n <= l->index; n++) {
        KgLine *line = raw(f->buffer, n);
        int a = n == f->index ? f->at : 0, z = n == l->index ? l->at : line->chars;
        if (a >= z || (!on && !line->spans))
            continue;
        if (on)
            span_add(line, a, z, t);
        else
            span_remove(line, a, z, t);
        kg_shown_changed(line);
    }
}
static void real_apply(GtkTextBuffer *b, GtkTextTag *t, const GtkTextIter *from, const GtkTextIter *to) {
    each_line((GtkTextIter *) from, (GtkTextIter *) to, t, TRUE);
}
static void real_remove(GtkTextBuffer *b, GtkTextTag *t, const GtkTextIter *from, const GtkTextIter *to) {
    each_line((GtkTextIter *) from, (GtkTextIter *) to, t, FALSE);
}
static void tag_signal(GtkTextBuffer *b, const char *signal, GtkTextTag *t, const GtkTextIter *from, const GtkTextIter *to) {
    GtkTextIter x = *from, y = *to;
    if (TAG(t)->table != gtk_text_buffer_get_tag_table(b)) {
        g_critical("A tag of another table can't be used here");
        return;
    }
    gtk_text_iter_order(&x, &y);
    if (!gtk_text_iter_equal(&x, &y))
        g_signal_emit_by_name(b, signal, t, &x, &y);
}
void gtk_text_buffer_apply_tag(GtkTextBuffer *b, GtkTextTag *t, const GtkTextIter *from, const GtkTextIter *to) {
    tag_signal(b, "apply-tag", t, from, to);
}
void gtk_text_buffer_remove_tag(GtkTextBuffer *b, GtkTextTag *t, const GtkTextIter *from, const GtkTextIter *to) {
    tag_signal(b, "remove-tag", t, from, to);
}
static GtkTextTag *named(GtkTextBuffer *b, const char *name) {
    GtkTextTag *t = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(b), name);
    if (!t)
        g_warning("Unknown tag '%s'", name);
    return t;
}
void gtk_text_buffer_apply_tag_by_name(GtkTextBuffer *b, const char *name, const GtkTextIter *from, const GtkTextIter *to) {
    GtkTextTag *t = named(b, name);
    if (t)
        gtk_text_buffer_apply_tag(b, t, from, to);
}
void gtk_text_buffer_remove_tag_by_name(GtkTextBuffer *b, const char *name, const GtkTextIter *from, const GtkTextIter *to) {
    GtkTextTag *t = named(b, name);
    if (t)
        gtk_text_buffer_remove_tag(b, t, from, to);
}
void gtk_text_buffer_remove_all_tags(GtkTextBuffer *b, const GtkTextIter *from, const GtkTextIter *to) {
    GtkTextIter x = *from, y = *to;
    gtk_text_iter_order(&x, &y);
    GHashTable *all = g_hash_table_new(NULL, NULL);
    for (int n = K(&x)->index; n <= K(&y)->index; n++) {
        KgLine *l = raw(b, n);
        for (guint i = 0; l->spans && i < l->spans->len; i++)
            g_hash_table_add(all, g_array_index(l->spans, KgSpan, i).tag);
    }
    GList *tags = g_hash_table_get_keys(all);
    for (GList *l = tags; l; l = l->next)
        gtk_text_buffer_remove_tag(b, l->data, &x, &y);
    g_list_free(tags);
    g_hash_table_unref(all);
}
GtkTextTag *gtk_text_buffer_create_tag(GtkTextBuffer *b, const char *name, const char *first, ...) {
    GtkTextTag *t = gtk_text_tag_new(name);
    if (!gtk_text_tag_table_add(gtk_text_buffer_get_tag_table(b), t)) {
        g_object_unref(t);
        return NULL;
    }
    if (first) {
        va_list l;
        va_start(l, first);
        g_object_set_valist(G_OBJECT(t), first, l);
        va_end(l);
    }
    g_object_unref(t);
    return t;
}

/* ---- Tables of tags ---- */

void gtk_text_tag_table__init(GtkTextTagTable *t) {
    TABLE(t)->tags = g_ptr_array_new_with_free_func(g_object_unref);
    TABLE(t)->names = g_hash_table_new(g_str_hash, g_str_equal);
}
void gtk_text_tag_table__finalize(GtkTextTagTable *t) {
    for (guint i = 0; i < TABLE(t)->tags->len; i++)
        TAG(TABLE(t)->tags->pdata[i])->table = NULL;
    g_ptr_array_unref(TABLE(t)->tags);
    g_hash_table_unref(TABLE(t)->names);
}
static void in_order(GtkTextTagTable *t) {
    for (guint i = 0; i < TABLE(t)->tags->len; i++)
        TAG(TABLE(t)->tags->pdata[i])->priority = i;
}
gboolean gtk_text_tag_table_add(GtkTextTagTable *t, GtkTextTag *g) {
    if (TAG(g)->table || (TAG(g)->name && g_hash_table_contains(TABLE(t)->names, TAG(g)->name))) {
        g_warning("A tag named '%s' is already in the tag table.", TAG(g)->name ? TAG(g)->name : "");
        return FALSE;
    }
    g_ptr_array_add(TABLE(t)->tags, g_object_ref(g));
    if (TAG(g)->name)
        g_hash_table_insert(TABLE(t)->names, TAG(g)->name, g);
    TAG(g)->table = t;
    TAG(g)->priority = TABLE(t)->tags->len - 1;
    g_signal_emit_by_name(t, "tag-added", g);
    return TRUE;
}
void gtk_text_tag_table_remove(GtkTextTagTable *t, GtkTextTag *g) {
    if (TAG(g)->table != t)
        return;
    g_object_ref(g);
    if (TAG(g)->name)
        g_hash_table_remove(TABLE(t)->names, TAG(g)->name);
    g_ptr_array_remove(TABLE(t)->tags, g);
    TAG(g)->table = NULL;
    in_order(t);
    g_signal_emit_by_name(t, "tag-removed", g);
    g_object_unref(g);
}
GtkTextTag *gtk_text_tag_table_lookup(GtkTextTagTable *t, const char *name) {
    return g_hash_table_lookup(TABLE(t)->names, name);
}
int gtk_text_tag_table_get_size(GtkTextTagTable *t) {
    return TABLE(t)->tags->len;
}
void gtk_text_tag_table_foreach(GtkTextTagTable *t, GtkTextTagTableForeach f, gpointer data) {
    GPtrArray *all = g_ptr_array_copy(TABLE(t)->tags, (GCopyFunc) (void (*)(void)) g_object_ref, NULL);
    for (guint i = 0; i < all->len; i++)
        f(all->pdata[i], data);
    g_ptr_array_unref(all);
}
static void table_child(GtkBuildable *t, GtkBuilder *b, GObject *child, const char *type) {
    if (GTK_IS_TEXT_TAG(child))
        gtk_text_tag_table_add(GTK_TEXT_TAG_TABLE(t), GTK_TEXT_TAG(child));
}
void gtk_text_tag_table__buildable(GtkBuildableIface *c) {
    c->add_child = table_child;
}

/* ---- Tags themselves ---- */

int gtk_text_tag_get_priority(GtkTextTag *t) {
    return TAG(t)->priority;
}
void gtk_text_tag_set_priority(GtkTextTag *t, int p) {
    GtkTextTagTable *a = TAG(t)->table;
    if (!a || p == TAG(t)->priority || p < 0 || p >= (int) TABLE(a)->tags->len)
        return;
    g_object_ref(t);
    g_ptr_array_remove(TABLE(a)->tags, t);
    g_ptr_array_insert(TABLE(a)->tags, p, t);
    in_order(a);
    g_signal_emit_by_name(a, "tag-changed", t, FALSE);
}
void gtk_text_tag_changed(GtkTextTag *t, gboolean size) {
    if (TAG(t)->table)
        g_signal_emit_by_name(TAG(t)->table, "tag-changed", t, size);
}
void gtk_text_tag__init(GtkTextTag *t) {
    TAG(t)->font_desc = pango_font_description_new();
}
static void colour_from(GtkTextTag *t, char **from, const char *rgba, const char *set) {
    GdkRGBA c;
    if (*from && gdk_rgba_parse(&c, *from))
        g_object_set(t, rgba, &c, NULL);
    else if (*from)
        g_warning("Don't know color '%s'", *from);
    else
        g_object_set(t, set, FALSE, NULL);
    g_clear_pointer(from, g_free);
}
/* The parts of a font from its description */
static void font_from(GtkTextTag *t) {
    PangoFontDescription *d = TAG(t)->font_desc;
    PangoFontMask m = d ? pango_font_description_get_set_fields(d) : 0;
    TAG(t)->inside = TRUE;
    if (m & PANGO_FONT_MASK_FAMILY)
        g_object_set(t, "family", pango_font_description_get_family(d), NULL);
    if (m & PANGO_FONT_MASK_STYLE)
        g_object_set(t, "style", pango_font_description_get_style(d), NULL);
    if (m & PANGO_FONT_MASK_VARIANT)
        g_object_set(t, "variant", pango_font_description_get_variant(d), NULL);
    if (m & PANGO_FONT_MASK_WEIGHT)
        g_object_set(t, "weight", (int) pango_font_description_get_weight(d), NULL);
    if (m & PANGO_FONT_MASK_STRETCH)
        g_object_set(t, "stretch", pango_font_description_get_stretch(d), NULL);
    if (m & PANGO_FONT_MASK_SIZE)
        g_object_set(t, "size", pango_font_description_get_size(d), NULL);
    TAG(t)->inside = FALSE;
}
void gtk_text_tag__changed(GtkTextTag *t, int prop) {
    GtkTextTagFields *f = TAG(t);
    const char *name = gtk_text_tag__props[prop]->name;
    if (prop == P_GTK_TEXT_TAG_NAME)
        return;
    switch (prop) {
        case P_GTK_TEXT_TAG_FOREGROUND:
            colour_from(t, &f->foreground, "foreground-rgba", "foreground-set");
            return;
        case P_GTK_TEXT_TAG_BACKGROUND:
            colour_from(t, &f->background, "background-rgba", "background-set");
            return;
        case P_GTK_TEXT_TAG_PARAGRAPH_BACKGROUND:
            colour_from(t, &f->paragraph_background, "paragraph-background-rgba", "paragraph-background-set");
            return;
        case P_GTK_TEXT_TAG_FOREGROUND_RGBA:
            gtk_text_tag__put_foreground_set(t, f->foreground_rgba != NULL);
            break;
        case P_GTK_TEXT_TAG_BACKGROUND_RGBA:
            gtk_text_tag__put_background_set(t, f->background_rgba != NULL);
            break;
        case P_GTK_TEXT_TAG_PARAGRAPH_BACKGROUND_RGBA:
            gtk_text_tag__put_paragraph_background_set(t, f->paragraph_background_rgba != NULL);
            break;
        case P_GTK_TEXT_TAG_FONT: {
            PangoFontDescription *d = f->font ? pango_font_description_from_string(f->font) : NULL;
            g_object_set(t, "font-desc", d, NULL);
            g_clear_pointer(&d, pango_font_description_free);
            g_clear_pointer(&f->font, g_free);
            return;
        }
        case P_GTK_TEXT_TAG_FONT_DESC:
            if (!f->inside)
                font_from(t);
            break;
        case P_GTK_TEXT_TAG_SIZE_POINTS:
            g_object_set(t, "size", (int) (f->size_points * PANGO_SCALE), NULL);
            return;
        default: {
            char *set = g_strconcat(name, "-set", NULL);
            if (g_object_class_find_property(G_OBJECT_GET_CLASS(t), set))
                g_object_set(t, set, TRUE, NULL);
            g_free(set);
        }
    }
    if (prop == P_GTK_TEXT_TAG_SIZE)
        f->size_points = (double) f->size / PANGO_SCALE;
    static const char *const looks[] = {"foreground", "background", "underline-rgba", "overline-rgba", "strikethrough", "paragraph"};
    gboolean size = TRUE;
    for (guint i = 0; i < G_N_ELEMENTS(looks); i++)
        size &= !g_str_has_prefix(name, looks[i]);
    gtk_text_tag_changed(t, size);
}

/* ---- The clipboard ---- */

GdkContentProvider *gtk_text_buffer_get_selection_content(GtkTextBuffer *b) {
    GtkTextIter from, to;
    gtk_text_buffer_get_selection_bounds(b, &from, &to);
    char *s = gtk_text_iter_get_visible_text(&from, &to);
    GdkContentProvider *p = gdk_content_provider_new_typed(G_TYPE_STRING, s);
    g_free(s);
    return p;
}
static gboolean publish(gpointer data) {
    GtkTextBuffer *b = data;
    B(b)->idle = 0;
    if (B(b)->has_selection)
        for (GSList *l = B(b)->clipboards; l; l = l->next) {
            GdkContentProvider *p = gtk_text_buffer_get_selection_content(b);
            gdk_clipboard_set_content(l->data, p);
            g_object_unref(p);
        }
    return G_SOURCE_REMOVE;
}
/* Soon: while it's being selected it changes all the time. */
void kg_text_publish(GtkTextBuffer *b) {
    if (!B(b)->idle && B(b)->has_selection)
        B(b)->idle = g_timeout_add(50, publish, b);
}
void gtk_text_buffer_add_selection_clipboard(GtkTextBuffer *b, GdkClipboard *c) {
    B(b)->clipboards = g_slist_prepend(B(b)->clipboards, c);
}
void gtk_text_buffer_remove_selection_clipboard(GtkTextBuffer *b, GdkClipboard *c) {
    B(b)->clipboards = g_slist_remove(B(b)->clipboards, c);
}
void gtk_text_buffer_copy_clipboard(GtkTextBuffer *b, GdkClipboard *c) {
    if (!B(b)->has_selection)
        return;
    GdkContentProvider *p = gtk_text_buffer_get_selection_content(b);
    gdk_clipboard_set_content(c, p);
    g_object_unref(p);
}
void gtk_text_buffer_cut_clipboard(GtkTextBuffer *b, GdkClipboard *c, gboolean otherwise) {
    gtk_text_buffer_begin_user_action(b);
    gtk_text_buffer_copy_clipboard(b, c);
    gtk_text_buffer_delete_selection(b, TRUE, otherwise);
    gtk_text_buffer_end_user_action(b);
}
typedef struct {
    GtkTextBuffer *buffer;
    GtkTextMark *at;
    gboolean otherwise;
} Paste;
static void pasted(GObject *o, GAsyncResult *r, gpointer data) {
    Paste *p = data;
    GtkTextBuffer *b = p->buffer;
    char *s = gdk_clipboard_read_text_finish(GDK_CLIPBOARD(o), r, NULL);
    if (s) {
        GtkTextIter i;
        gtk_text_buffer_begin_user_action(b);
        if (!p->at)
            gtk_text_buffer_delete_selection(b, TRUE, p->otherwise);
        gtk_text_buffer_get_iter_at_mark(b, &i, p->at ? p->at : B(b)->insert);
        gtk_text_buffer_insert_interactive(b, &i, s, -1, p->otherwise);
        gtk_text_buffer_end_user_action(b);
        g_free(s);
    }
    if (p->at)
        gtk_text_buffer_delete_mark(b, p->at);
    g_signal_emit_by_name(b, "paste-done", o);
    g_object_unref(b);
    g_free(p);
}
void gtk_text_buffer_paste_clipboard(GtkTextBuffer *b, GdkClipboard *c, GtkTextIter *at, gboolean otherwise) {
    Paste *p = g_new0(Paste, 1);
    p->buffer = g_object_ref(b);
    p->otherwise = otherwise;
    p->at = at ? gtk_text_buffer_create_mark(b, NULL, at, FALSE) : NULL;
    gdk_clipboard_read_text_async(c, NULL, pasted, p);
}

/* ---- The object ---- */

GtkTextBuffer *gtk_text_buffer_new(GtkTextTagTable *t) {
    return g_object_new(GTK_TYPE_TEXT_BUFFER, "tag-table", t, NULL);
}

static void tag_changed(GtkTextTagTable *t, GtkTextTag *g, gboolean size, GtkTextBuffer *b) {
    for (int n = 0; n < kg_lines(b); n++) {
        KgLine *l = raw(b, n);
        for (guint i = 0; l->spans && i < l->spans->len; i++)
            if (g_array_index(l->spans, KgSpan, i).tag == g) {
                kg_shown_changed(l);
                break;
            }
    }
}
static void tag_removed(GtkTextTagTable *t, GtkTextTag *g, GtkTextBuffer *b) {
    for (int n = 0; n < kg_lines(b); n++) {
        KgLine *l = raw(b, n);
        if (l->spans) {
            span_remove(l, 0, l->chars, g);
            kg_shown_changed(l);
        }
    }
}
GtkTextTagTable *gtk_text_buffer_get_tag_table(GtkTextBuffer *b) {
    if (!B(b)->tag_table) {
        GtkTextTagTable *t = gtk_text_tag_table_new();
        gtk_text_buffer__put_tag_table(b, t);
        g_object_unref(t);
    }
    return B(b)->tag_table;
}
void gtk_text_buffer__changed(GtkTextBuffer *b, int prop) {
    GtkTextBufferFields *f = B(b);
    switch (prop) {
        case P_GTK_TEXT_BUFFER_TEXT: {
            /* Kept in lines instead */
            char *s = f->text;
            f->text = NULL;
            if (s && f->lines)
                gtk_text_buffer_set_text(b, s, -1);
            g_free(s);
            break;
        }
        case P_GTK_TEXT_BUFFER_TAG_TABLE:
            if (f->tag_table) {
                f->ids[0] = g_signal_connect(f->tag_table, "tag-changed", G_CALLBACK(tag_changed), b);
                f->ids[1] = g_signal_connect(f->tag_table, "tag-removed", G_CALLBACK(tag_removed), b);
            }
            break;
        case P_GTK_TEXT_BUFFER_ENABLE_UNDO:
            forget_undo(b);
            break;
    }
}
static void (*generated_get)(GObject *, guint, GValue *, GParamSpec *);
static void buffer_get(GObject *o, guint id, GValue *v, GParamSpec *p) {
    GtkTextIter from, to;
    if (id != P_GTK_TEXT_BUFFER_TEXT) {
        generated_get(o, id, v, p);
        return;
    }
    gtk_text_buffer_get_bounds(GTK_TEXT_BUFFER(o), &from, &to);
    g_value_take_string(v, gtk_text_iter_get_text(&from, &to));
}
static void text_known(GtkTextBuffer *b) {
    g_object_notify_by_pspec(G_OBJECT(b), gtk_text_buffer__props[P_GTK_TEXT_BUFFER_TEXT]);
}
static void buffer_dispose(GObject *o) {
    GtkTextBuffer *b = GTK_TEXT_BUFFER(o);
    if (B(b)->tag_table && B(b)->ids[0]) {
        g_signal_handler_disconnect(B(b)->tag_table, B(b)->ids[0]);
        g_signal_handler_disconnect(B(b)->tag_table, B(b)->ids[1]);
        B(b)->ids[0] = 0;
    }
    g_clear_handle_id(&B(b)->idle, g_source_remove);
    G_OBJECT_CLASS(g_type_class_peek_static(G_TYPE_OBJECT))->dispose(o);
}
/* Classes such as GtkSourceBuffer call these of their parent without a look. */
static void nothing(GtkTextBuffer *b) {}
static void no_mark_set(GtkTextBuffer *b, const GtkTextIter *i, GtkTextMark *m) {}
static void no_mark_deleted(GtkTextBuffer *b, GtkTextMark *m) {}
static void no_paste_done(GtkTextBuffer *b, GdkClipboard *c) {}

void gtk_text_buffer__class_init(GtkTextBufferClass *c) {
    GObjectClass *g = G_OBJECT_CLASS(c);
    generated_get = g->get_property;
    g->get_property = buffer_get;
    g->dispose = buffer_dispose;
    c->insert_text = real_insert;
    c->insert_paintable = real_paintable;
    c->insert_child_anchor = real_anchor;
    c->delete_range = real_delete;
    c->apply_tag = real_apply;
    c->remove_tag = real_remove;
    c->undo = real_undo;
    c->redo = real_redo;
    c->changed = text_known;
    c->modified_changed = c->begin_user_action = c->end_user_action = nothing;
    c->mark_set = no_mark_set;
    c->mark_deleted = no_mark_deleted;
    c->paste_done = no_paste_done;
}
void gtk_text_buffer__init(GtkTextBuffer *b) {
    GtkTextBufferFields *f = B(b);
    GtkTextIter i;
    f->lines = g_ptr_array_new_with_free_func(line_free);
    g_ptr_array_add(f->lines, line_new("", 0));
    f->marks = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    f->undo = g_ptr_array_new_with_free_func(group_free);
    f->levels = 200;
    f->stamp = 1;
    kg_iter_set(b, &i, 0, 0);
    /* By hand, as signals need all of it */
    GtkTextMark **both[] = {&f->insert, &f->bound};
    for (int n = 0; n < 2; n++) {
        GtkTextMark *m = *both[n] = gtk_text_mark_new(n ? "selection_bound" : "insert", FALSE);
        MARK(m)->visible = !n;
        g_hash_table_insert(f->marks, g_strdup(MARK(m)->name), m);
        mark_put(m, b, raw(b, 0), 0);
    }
}
void gtk_text_buffer__finalize(GtkTextBuffer *b) {
    GtkTextBufferFields *f = B(b);
    for (guint n = 0; n < f->lines->len; n++) {
        KgLine *l = raw(b, n);
        for (GSList *m = l->marks; m; m = m->next) {
            MARK(m->data)->line = NULL;
            MARK(m->data)->buffer = NULL;
            g_object_unref(m->data);
        }
        for (guint i = 0; l->things && i < l->things->len; i++) {
            GObject *o = g_array_index(l->things, KgThing, i).object;
            if (GTK_IS_TEXT_CHILD_ANCHOR(o)) {
                ANCHOR(o)->line = NULL;
                ANCHOR(o)->deleted = TRUE;
            }
        }
    }
    g_ptr_array_unref(f->lines);
    g_hash_table_unref(f->marks);
    g_ptr_array_unref(f->undo);
    g_slist_free(f->clipboards);
}
