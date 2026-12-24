/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* What text.c, which keeps texts, and textview.c, which shows them, share. */
#pragma once
#include "internal.h"

typedef struct {
    int from, to; /* in characters */
    GtkTextTag *tag;
} KgSpan;

/* A picture or a place for a widget: a character of its own (U+FFFC). */
typedef struct {
    int at;
    GObject *object;
} KgThing;

typedef struct KgLine KgLine;

/* What a view knows about a line: it stays with the line, so that changing one leaves the others alone. */
typedef struct KgShown KgShown;
struct KgShown {
    KgShown *next;
    GtkTextView *view;
    PangoLayout *layout;
    gboolean measured;
    int width, height; /* everything, with the space around it */
    int left, above, below, wrap_width;
    GArray *hidden;  /* KgSpan: what isn't in the layout */
    GdkRGBA *behind; /* of the whole paragraph */
};

struct KgLine {
    int index, start; /* right if index < KgText.good */
    char *text;       /* with its end */
    int bytes, chars;
    GArray *spans; /* KgSpan, or NULL. Those of one tag never touch */
    GSList *marks;
    GArray *things; /* KgThing, in order, or NULL */
    KgShown *shown;
};

typedef struct {
    GtkTextBuffer *buffer;
    KgLine *line;
    int index, at, stamp;
} KgIter;
G_STATIC_ASSERT(sizeof(KgIter) <= sizeof(GtkTextIter));

#define IT(i) ((KgIter *) (i))
#define B(b) GTK_TEXT_BUFFER_P(b)
#define TAG(t) GTK_TEXT_TAG_P(t)
#define MARK(m) GTK_TEXT_MARK_P(m)

KgIter *kg_iter(const GtkTextIter *); /* right again, if the text has changed */
int kg_lines(GtkTextBuffer *);
KgLine *kg_line(GtkTextBuffer *, int index);
void kg_iter_set(GtkTextBuffer *, GtkTextIter *, int line, int at);
int kg_line_end(GtkTextBuffer *, const KgLine *); /* where its text ends */
int kg_bytes_at(const KgLine *, int chars);
int kg_chars_at(const KgLine *, int bytes);
void kg_shown_free(KgShown *);
void kg_shown_changed(KgLine *); /* it has to be laid out again */
gboolean kg_hidden(GtkTextBuffer *, const KgLine *, int at);
GPtrArray *kg_tags_at(const KgLine *, int at); /* the strongest last. NULL if there are none */
GList *kg_anchor_widgets(GtkTextChildAnchor *);
void kg_text_publish(GtkTextBuffer *);
