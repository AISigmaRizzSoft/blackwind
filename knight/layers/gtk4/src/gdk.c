/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Events, keys, colors, cursors and other small things of GDK. */
#include "internal.h"
#include <gobject/gvaluecollector.h>
#include <math.h>
#include <stdlib.h>
#include <string.h>
#include <xkbcommon/xkbcommon.h>

/* ---- Types that count references but aren't GObjects ---- */

typedef struct {
    gpointer (*ref)(gpointer);
    void (*unref)(gpointer);
} Counting;
static GQuark counting_quark(void) {
    return g_quark_from_static_string("kg-counting");
}
static Counting *counting(const GValue *v) {
    GType t = G_VALUE_TYPE(v);
    Counting *c = NULL;
    for (; t && !c; t = g_type_parent(t))
        c = g_type_get_qdata(t, counting_quark());
    return c;
}
static void value_init(GValue *v) {
    v->data[0].v_pointer = NULL;
}
static void value_free(GValue *v) {
    if (v->data[0].v_pointer)
        counting(v)->unref(v->data[0].v_pointer);
}
static void value_copy(const GValue *a, GValue *b) {
    b->data[0].v_pointer = a->data[0].v_pointer ? counting(a)->ref(a->data[0].v_pointer) : NULL;
}
static gpointer value_peek(const GValue *v) {
    return v->data[0].v_pointer;
}
static char *value_collect(GValue *v, guint n, GTypeCValue *c, guint flags) {
    v->data[0].v_pointer = c[0].v_pointer ? counting(v)->ref(c[0].v_pointer) : NULL;
    return NULL;
}
static char *value_lcopy(const GValue *v, guint n, GTypeCValue *c, guint flags) {
    gpointer *to = c[0].v_pointer;
    *to = v->data[0].v_pointer && !(flags & G_VALUE_NOCOPY_CONTENTS) ? counting(v)->ref(v->data[0].v_pointer)
                                                                      : v->data[0].v_pointer;
    return NULL;
}
static const GTypeValueTable values = {value_init, value_free,    value_copy, value_peek,
                                       "p",        value_collect, "p",        value_lcopy};

GType kg_fundamental(const char *name, GTypeInfo *info, gpointer (*ref)(gpointer), void (*unref)(gpointer),
                     GTypeFlags flags) {
    static const GTypeFundamentalInfo how = {G_TYPE_FLAG_CLASSED | G_TYPE_FLAG_INSTANTIATABLE | G_TYPE_FLAG_DERIVABLE |
                                             G_TYPE_FLAG_DEEP_DERIVABLE};
    info->value_table = &values;
    GType t = g_type_register_fundamental(g_type_fundamental_next(), name, info, &how, flags);
    Counting *c = g_new(Counting, 1);
    *c = (Counting) {ref, unref};
    g_type_set_qdata(t, counting_quark(), c);
    return t;
}

/* ---- Events ---- */

struct _GdkEvent {
    GTypeInstance instance;
    int refs;
    GdkEventType type;
    GdkSurface *surface;
    guint32 time;
    GdkModifierType state;
    double x, y, dx, dy;
    guint button, symbol, code;
    int key;
    gboolean in, precise;
    GdkCrossingMode mode;
    GdkNotifyType detail;
    char *text;
};

GType gdk_event_get_type(void) {
    static GType t;
    if (!t) {
        GTypeInfo info = {.class_size = sizeof(GTypeClass), .instance_size = sizeof(GdkEvent)};
        t = kg_fundamental("GdkEvent", &info, (gpointer) gdk_event_ref, (gpointer) gdk_event_unref, 0);
    }
    return t;
}

#define KIND(name, Name) \
    GType gdk_##name##_event_get_type(void) { \
        static GType t; \
        if (!t) \
            t = g_type_register_static_simple(GDK_TYPE_EVENT, "Gdk" #Name "Event", sizeof(GTypeClass), NULL, \
                                              sizeof(GdkEvent), NULL, 0); \
        return t; \
    }
KIND(button, Button)
KIND(crossing, Crossing)
KIND(delete, Delete)
KIND(dnd, DND)
KIND(focus, Focus)
KIND(grab_broken, GrabBroken)
KIND(key, Key)
KIND(motion, Motion)
KIND(pad, Pad)
KIND(proximity, Proximity)
KIND(scroll, Scroll)
KIND(touch, Touch)
KIND(touchpad, Touchpad)

GType gdk_event_sequence_get_type(void) {
    static GType t;
    if (!t)
        t = g_pointer_type_register_static("GdkEventSequence");
    return t;
}

static GdkModifierType buttons;

GdkEvent *kg_event_new(GdkEventType type, KgWindow *w, const KnEvent *e) {
    GType t = GDK_TYPE_MOTION_EVENT;
    switch (type) {
    case GDK_BUTTON_PRESS:
    case GDK_BUTTON_RELEASE:
        t = GDK_TYPE_BUTTON_EVENT;
        break;
    case GDK_KEY_PRESS:
    case GDK_KEY_RELEASE:
        t = GDK_TYPE_KEY_EVENT;
        break;
    case GDK_ENTER_NOTIFY:
    case GDK_LEAVE_NOTIFY:
        t = GDK_TYPE_CROSSING_EVENT;
        break;
    case GDK_FOCUS_CHANGE:
        t = GDK_TYPE_FOCUS_EVENT;
        break;
    case GDK_SCROLL:
        t = GDK_TYPE_SCROLL_EVENT;
        break;
    case GDK_DELETE:
        t = GDK_TYPE_DELETE_EVENT;
        break;
    default:
        break;
    }
    GdkEvent *new = (GdkEvent *) g_type_create_instance(t);
    new->refs = 1;
    new->type = type;
    GdkSurface *s = w ? gtk_native_get_surface(GTK_NATIVE(w->widget)) : NULL;
    new->surface = s ? g_object_ref(s) : NULL;
    if (!e)
        return new;
    new->time = e->time;
    new->state = e->modifiers | buttons;
    new->x = e->x;
    new->y = e->y;
    new->button = e->button;
    if (type == GDK_BUTTON_PRESS || type == GDK_BUTTON_RELEASE) {
        GdkModifierType bit = e->button >= 1 && e->button <= 5 ? GDK_BUTTON1_MASK << (e->button - 1) : 0;
        buttons = type == GDK_BUTTON_PRESS ? buttons | bit : buttons & ~bit;
    }
    if (type == GDK_SCROLL) {
        new->dx = e->x;
        new->dy = e->y;
        new->precise = e->precise;
    }
    if (t == GDK_TYPE_KEY_EVENT) {
        new->symbol = e->symbol;
        new->code = e->code + 8;
        new->key = e->key;
        new->text = g_strdup(e->text);
    }
    return new;
}

void kg_event_place(GdkEvent *e, double x, double y) {
    e->x = x;
    e->y = y;
}
void kg_event_crossing(GdkEvent *e, GdkCrossingMode mode, GdkNotifyType detail) {
    e->mode = mode;
    e->detail = detail;
    e->in = e->type == GDK_ENTER_NOTIFY;
}
const char *kg_event_text(GdkEvent *e) {
    return e->text ? e->text : "";
}
int kg_event_key(GdkEvent *e) {
    return e->key;
}

GdkEvent *gdk_event_ref(GdkEvent *e) {
    e->refs++;
    return e;
}
void gdk_event_unref(GdkEvent *e) {
    if (--e->refs)
        return;
    g_clear_object(&e->surface);
    g_free(e->text);
    g_type_free_instance(&e->instance);
}
GdkEventType gdk_event_get_event_type(GdkEvent *e) {
    return e->type;
}
GdkSurface *gdk_event_get_surface(GdkEvent *e) {
    return e->surface;
}
GdkSeat *gdk_event_get_seat(GdkEvent *e) {
    return kg_seat();
}
GdkDevice *gdk_event_get_device(GdkEvent *e) {
    return e->type == GDK_KEY_PRESS || e->type == GDK_KEY_RELEASE || e->type == GDK_FOCUS_CHANGE ? kg_keyboard()
                                                                                                 : kg_pointer();
}
GdkDeviceTool *gdk_event_get_device_tool(GdkEvent *e) {
    return NULL;
}
guint32 gdk_event_get_time(GdkEvent *e) {
    return e->time;
}
GdkDisplay *gdk_event_get_display(GdkEvent *e) {
    return kg_display();
}
GdkEventSequence *gdk_event_get_event_sequence(GdkEvent *e) {
    return NULL;
}
GdkModifierType gdk_event_get_modifier_state(GdkEvent *e) {
    return e->state;
}
gboolean gdk_event_get_position(GdkEvent *e, double *x, double *y) {
    gboolean has = e->type == GDK_MOTION_NOTIFY || e->type == GDK_BUTTON_PRESS || e->type == GDK_BUTTON_RELEASE ||
                   e->type == GDK_ENTER_NOTIFY || e->type == GDK_LEAVE_NOTIFY || e->type == GDK_SCROLL;
    *x = has ? e->x : NAN;
    *y = has ? e->y : NAN;
    return has;
}
gboolean gdk_event_get_axes(GdkEvent *e, double **axes, guint *n) {
    *axes = NULL;
    *n = 0;
    return FALSE;
}
gboolean gdk_event_get_axis(GdkEvent *e, GdkAxisUse use, double *v) {
    double x, y;
    if (!gdk_event_get_position(e, &x, &y) || (use != GDK_AXIS_X && use != GDK_AXIS_Y))
        return FALSE;
    *v = use == GDK_AXIS_X ? x : y;
    return TRUE;
}
GdkTimeCoord *gdk_event_get_history(GdkEvent *e, guint *n) {
    *n = 0;
    return NULL;
}
gboolean gdk_event_get_pointer_emulated(GdkEvent *e) {
    return FALSE;
}
gboolean gdk_event_triggers_context_menu(GdkEvent *e) {
    return e && e->type == GDK_BUTTON_PRESS && e->button == GDK_BUTTON_SECONDARY;
}
guint gdk_button_event_get_button(GdkEvent *e) {
    return e->button;
}
GdkCrossingMode gdk_crossing_event_get_mode(GdkEvent *e) {
    return e->mode;
}
GdkNotifyType gdk_crossing_event_get_detail(GdkEvent *e) {
    return e->detail;
}
gboolean gdk_crossing_event_get_focus(GdkEvent *e) {
    return e->in;
}
gboolean gdk_focus_event_get_in(GdkEvent *e) {
    return e->in;
}
GdkScrollDirection gdk_scroll_event_get_direction(GdkEvent *e) {
    return e->precise    ? GDK_SCROLL_SMOOTH
           : e->dy < 0   ? GDK_SCROLL_UP
           : e->dy > 0   ? GDK_SCROLL_DOWN
           : e->dx < 0   ? GDK_SCROLL_LEFT
                         : GDK_SCROLL_RIGHT;
}
void gdk_scroll_event_get_deltas(GdkEvent *e, double *dx, double *dy) {
    if (dx)
        *dx = e->dx;
    if (dy)
        *dy = e->dy;
}
GdkScrollUnit gdk_scroll_event_get_unit(GdkEvent *e) {
    return e->precise ? GDK_SCROLL_UNIT_SURFACE : GDK_SCROLL_UNIT_WHEEL;
}
gboolean gdk_scroll_event_is_stop(GdkEvent *e) {
    return FALSE;
}
guint gdk_key_event_get_keyval(GdkEvent *e) {
    return e->symbol;
}
guint gdk_key_event_get_keycode(GdkEvent *e) {
    return e->code;
}
GdkModifierType gdk_key_event_get_consumed_modifiers(GdkEvent *e) {
    return gdk_keyval_to_unicode(e->symbol) ? GDK_SHIFT_MASK | GDK_LOCK_MASK : 0;
}
guint gdk_key_event_get_layout(GdkEvent *e) {
    return 0;
}
guint gdk_key_event_get_level(GdkEvent *e) {
    return e->state & GDK_SHIFT_MASK ? 1 : 0;
}
gboolean gdk_key_event_is_modifier(GdkEvent *e) {
    return (e->symbol >= GDK_KEY_Shift_L && e->symbol <= GDK_KEY_Hyper_R) || e->symbol == GDK_KEY_ISO_Level3_Shift ||
           e->symbol == GDK_KEY_Mode_switch || e->symbol == GDK_KEY_Num_Lock;
}

#define REAL_MODIFIERS \
    (GDK_SHIFT_MASK | GDK_CONTROL_MASK | GDK_ALT_MASK | GDK_SUPER_MASK | GDK_HYPER_MASK | GDK_META_MASK)

GdkKeyMatch gdk_key_event_matches(GdkEvent *e, guint keyval, GdkModifierType mods) {
    GdkModifierType have = e->state & REAL_MODIFIERS;
    mods &= REAL_MODIFIERS;
    if (keyval == GDK_KEY_ISO_Left_Tab)
        keyval = GDK_KEY_Tab;
    guint symbol = e->symbol == GDK_KEY_ISO_Left_Tab ? GDK_KEY_Tab : e->symbol;
    if (have == mods && gdk_keyval_to_lower(symbol) == gdk_keyval_to_lower(keyval))
        return GDK_KEY_MATCH_EXACT;
    /* Shift was only needed to get to what is on the key. */
    if (have == (mods | GDK_SHIFT_MASK) && symbol == keyval && gdk_keyval_to_lower(keyval) == gdk_keyval_to_upper(keyval) &&
        gdk_keyval_to_unicode(keyval))
        return GDK_KEY_MATCH_EXACT;
    /* The Latin letter there, in other layouts. */
    if (have == mods && e->key > KN_KEY_LETTER && (guint) (e->key - KN_KEY_LETTER) == gdk_keyval_to_lower(keyval))
        return GDK_KEY_MATCH_PARTIAL;
    return GDK_KEY_MATCH_NONE;
}

gboolean gdk_key_event_get_match(GdkEvent *e, guint *keyval, GdkModifierType *mods) {
    if (e->type != GDK_KEY_PRESS && e->type != GDK_KEY_RELEASE)
        return FALSE;
    *keyval = gdk_keyval_to_lower(e->symbol);
    *mods = e->state & REAL_MODIFIERS;
    return TRUE;
}

/* ---- Keys ---- */

const char *gdk_keyval_name(guint k) {
    char name[64];
    if (k == GDK_KEY_Page_Up)
        return "Page_Up";
    if (k == GDK_KEY_Page_Down)
        return "Page_Down";
    return xkb_keysym_get_name(k, name, sizeof name) > 0 && strcmp(name, "NoSymbol") ? g_intern_string(name) : NULL;
}
guint gdk_keyval_from_name(const char *name) {
    xkb_keysym_t s = xkb_keysym_from_name(name, XKB_KEYSYM_NO_FLAGS);
    return s == XKB_KEY_NoSymbol ? GDK_KEY_VoidSymbol : s;
}
guint gdk_keyval_to_upper(guint k) {
    return xkb_keysym_to_upper(k);
}
guint gdk_keyval_to_lower(guint k) {
    return xkb_keysym_to_lower(k);
}
gboolean gdk_keyval_is_upper(guint k) {
    return !k || gdk_keyval_to_upper(k) == k;
}
gboolean gdk_keyval_is_lower(guint k) {
    return !k || gdk_keyval_to_lower(k) == k;
}
void gdk_keyval_convert_case(guint k, guint *lower, guint *upper) {
    if (lower)
        *lower = gdk_keyval_to_lower(k);
    if (upper)
        *upper = gdk_keyval_to_upper(k);
}
guint32 gdk_keyval_to_unicode(guint k) {
    guint32 c = xkb_keysym_to_utf32(k);
    return c < 32 || c == 127 ? 0 : c;
}
guint gdk_unicode_to_keyval(guint32 c) {
    return xkb_utf32_to_keysym(c);
}
gboolean gdk_display_map_keyval(GdkDisplay *d, guint keyval, GdkKeymapKey **keys, int *n) {
    *keys = NULL;
    *n = 0;
    return FALSE;
}
gboolean gdk_display_map_keycode(GdkDisplay *d, guint code, GdkKeymapKey **keys, guint **vals, int *n) {
    *n = 0;
    return FALSE;
}
gboolean gdk_display_translate_key(GdkDisplay *d, guint code, GdkModifierType state, int group, guint *keyval,
                                   int *effective, int *level, GdkModifierType *consumed) {
    return FALSE;
}

/* ---- Rectangles and colors ---- */

static gpointer kg_rectangle_copy(gpointer);
G_DEFINE_BOXED_TYPE(GdkRectangle, gdk_rectangle, kg_rectangle_copy, g_free)
static gpointer kg_rectangle_copy(gpointer r) {
    return g_memdup2(r, sizeof(GdkRectangle));
}
gboolean gdk_rectangle_equal(const GdkRectangle *a, const GdkRectangle *b) {
    return !memcmp(a, b, sizeof *a);
}
gboolean gdk_rectangle_contains_point(const GdkRectangle *r, int x, int y) {
    return x >= r->x && y >= r->y && x < r->x + r->width && y < r->y + r->height;
}
gboolean gdk_rectangle_intersect(const GdkRectangle *a, const GdkRectangle *b, GdkRectangle *to) {
    int x = MAX(a->x, b->x), y = MAX(a->y, b->y);
    int r = MIN(a->x + a->width, b->x + b->width), t = MIN(a->y + a->height, b->y + b->height);
    gboolean any = r > x && t > y;
    if (to)
        *to = any ? (GdkRectangle) {x, y, r - x, t - y} : (GdkRectangle) {x, y, 0, 0};
    return any;
}
void gdk_rectangle_union(const GdkRectangle *a, const GdkRectangle *b, GdkRectangle *to) {
    int x = MIN(a->x, b->x), y = MIN(a->y, b->y);
    int r = MAX(a->x + a->width, b->x + b->width), t = MAX(a->y + a->height, b->y + b->height);
    *to = (GdkRectangle) {x, y, r - x, t - y};
}

G_DEFINE_BOXED_TYPE(GdkRGBA, gdk_rgba, gdk_rgba_copy, gdk_rgba_free)
GdkRGBA *gdk_rgba_copy(const GdkRGBA *c) {
    return g_memdup2(c, sizeof *c);
}
void gdk_rgba_free(GdkRGBA *c) {
    g_free(c);
}
gboolean gdk_rgba_equal(gconstpointer a, gconstpointer b) {
    const GdkRGBA *x = a, *y = b;
    return x->red == y->red && x->green == y->green && x->blue == y->blue && x->alpha == y->alpha;
}
guint gdk_rgba_hash(gconstpointer p) {
    const GdkRGBA *c = p;
    return (guint) (c->red * 255) | (guint) (c->green * 255) << 8 | (guint) (c->blue * 255) << 16 |
           (guint) (c->alpha * 255) << 24;
}
gboolean gdk_rgba_is_clear(const GdkRGBA *c) {
    return c->alpha < 0.5f / 255;
}
gboolean gdk_rgba_is_opaque(const GdkRGBA *c) {
    return c->alpha > 254.5f / 255;
}

static float number(const char **s, float whole) {
    char *end;
    double v = g_ascii_strtod(*s, &end);
    if (*end == '%') {
        v = v / 100;
        end++;
    } else {
        v /= whole;
    }
    while (*end == ' ' || *end == ',' || *end == '/')
        end++;
    *s = end;
    return CLAMP(v, 0, 1);
}

gboolean gdk_rgba_parse(GdkRGBA *c, const char *s) {
    s += strspn(s, " \t\n");
    GdkRGBA out = {0, 0, 0, 1};
    if (*s == '#') {
        char *end;
        size_t n = strspn(++s, "0123456789abcdefABCDEF"), each = n <= 4 ? 1 : n == 6 || n == 8 ? 2 : n / 3;
        if ((n < 3 || n > 4) && n != 6 && n != 8 && n != 9 && n != 12)
            return FALSE;
        float v[4] = {0, 0, 0, 1};
        for (size_t i = 0; i * each < n; i++) {
            char part[5] = {0};
            memcpy(part, s + i * each, each);
            v[i] = strtoul(part, &end, 16) / (float) ((1 << 4 * each) - 1);
        }
        out = (GdkRGBA) {v[0], v[1], v[2], v[3]};
        s += n;
    } else if (g_str_has_prefix(s, "rgb")) {
        gboolean alpha = s[3] == 'a';
        s += 3 + alpha;
        s += strspn(s, " ");
        if (*s++ != '(')
            return FALSE;
        s += strspn(s, " ");
        out.red = number(&s, 255);
        out.green = number(&s, 255);
        out.blue = number(&s, 255);
        if (*s != ')')
            out.alpha = number(&s, 1);
        if (*s++ != ')')
            return FALSE;
    } else if (g_str_has_prefix(s, "hsl")) {
        s += 3 + (s[3] == 'a');
        if (*s++ != '(')
            return FALSE;
        float h = number(&s, 360), sat = number(&s, 100), l = number(&s, 100);
        if (*s != ')')
            out.alpha = number(&s, 1);
        if (*s++ != ')')
            return FALSE;
        gtk_hsv_to_rgb(h, 0, 0, &out.red, &out.green, &out.blue);
        float chroma = (1 - fabsf(2 * l - 1)) * sat;
        out.red = (out.red - 0.5f) * chroma + l;
        out.green = (out.green - 0.5f) * chroma + l;
        out.blue = (out.blue - 0.5f) * chroma + l;
    } else {
        PangoColor p;
        char *name = g_strstrip(g_strdup(s));
        gboolean clear = !g_ascii_strcasecmp(name, "transparent"), ok = clear || pango_color_parse(&p, name);
        g_free(name);
        if (!ok)
            return FALSE;
        out = clear ? (GdkRGBA) {0, 0, 0, 0}
                    : (GdkRGBA) {p.red / 65535.0f, p.green / 65535.0f, p.blue / 65535.0f, 1};
        s = "";
    }
    if (s[strspn(s, " \t\n")])
        return FALSE;
    if (c)
        *c = out;
    return TRUE;
}

char *gdk_rgba_to_string(const GdkRGBA *c) {
    int r = roundf(c->red * 255), g = roundf(c->green * 255), b = roundf(c->blue * 255);
    if (gdk_rgba_is_opaque(c))
        return g_strdup_printf("rgb(%d,%d,%d)", r, g, b);
    char alpha[G_ASCII_DTOSTR_BUF_SIZE];
    g_ascii_formatd(alpha, sizeof alpha, "%g", c->alpha);
    return g_strdup_printf("rgba(%d,%d,%d,%s)", r, g, b, alpha);
}

void gtk_hsv_to_rgb(float h, float s, float v, float *r, float *g, float *b) {
    /* Without saturation and brightness: the plain hue, for hsl() above. */
    if (s == 0 && v == 0)
        s = v = 1;
    float x = (h - floorf(h)) * 6, f = x - floorf(x);
    float p = v * (1 - s), q = v * (1 - s * f), t = v * (1 - s * (1 - f));
    switch ((int) x) {
    case 0: *r = v, *g = t, *b = p; break;
    case 1: *r = q, *g = v, *b = p; break;
    case 2: *r = p, *g = v, *b = t; break;
    case 3: *r = p, *g = q, *b = v; break;
    case 4: *r = t, *g = p, *b = v; break;
    default: *r = v, *g = p, *b = q; break;
    }
}
void gtk_rgb_to_hsv(float r, float g, float b, float *h, float *s, float *v) {
    float max = MAX(r, MAX(g, b)), min = MIN(r, MIN(g, b)), d = max - min;
    *v = max;
    *s = max > 0 ? d / max : 0;
    *h = d == 0 ? 0 : max == r ? (g - b) / d : max == g ? 2 + (b - r) / d : 4 + (r - g) / d;
    *h /= 6;
    if (*h < 0)
        *h += 1;
}

/* ---- Cursors ---- */

GdkCursor *gdk_cursor_new_from_name(const char *name, GdkCursor *fallback) {
    return g_object_new(GDK_TYPE_CURSOR, "name", name, "fallback", fallback, NULL);
}
GdkCursor *gdk_cursor_new_from_texture(GdkTexture *t, int x, int y, GdkCursor *fallback) {
    return g_object_new(GDK_TYPE_CURSOR, "texture", t, "hotspot-x", x, "hotspot-y", y, "fallback", fallback, NULL);
}

/* ---- Cairo ---- */

void gdk_cairo_set_source_rgba(cairo_t *c, const GdkRGBA *v) {
    cairo_set_source_rgba(c, v->red, v->green, v->blue, v->alpha);
}
void gdk_cairo_rectangle(cairo_t *c, const GdkRectangle *r) {
    cairo_rectangle(c, r->x, r->y, r->width, r->height);
}
void gdk_cairo_region(cairo_t *c, const cairo_region_t *r) {
    for (int i = 0; i < cairo_region_num_rectangles(r); i++) {
        cairo_rectangle_int_t a;
        cairo_region_get_rectangle(r, i, &a);
        cairo_rectangle(c, a.x, a.y, a.width, a.height);
    }
}

/* ---- Layouts of windows ---- */

struct _GdkToplevelLayout {
    int refs;
    gboolean resizable, maximized, fullscreen, knows_maximized, knows_fullscreen;
    GdkMonitor *monitor;
};
GdkToplevelLayout *gdk_toplevel_layout_new(void) {
    GdkToplevelLayout *l = g_new0(GdkToplevelLayout, 1);
    l->refs = 1;
    l->resizable = TRUE;
    return l;
}
GdkToplevelLayout *gdk_toplevel_layout_ref(GdkToplevelLayout *l) {
    l->refs++;
    return l;
}
void gdk_toplevel_layout_unref(GdkToplevelLayout *l) {
    if (!--l->refs)
        g_free(l);
}
GdkToplevelLayout *gdk_toplevel_layout_copy(GdkToplevelLayout *l) {
    GdkToplevelLayout *n = g_memdup2(l, sizeof *l);
    n->refs = 1;
    return n;
}
gboolean gdk_toplevel_layout_equal(GdkToplevelLayout *a, GdkToplevelLayout *b) {
    return !memcmp(&a->resizable, &b->resizable, sizeof *a - G_STRUCT_OFFSET(GdkToplevelLayout, resizable));
}
void gdk_toplevel_layout_set_resizable(GdkToplevelLayout *l, gboolean on) {
    l->resizable = on;
}
gboolean gdk_toplevel_layout_get_resizable(GdkToplevelLayout *l) {
    return l->resizable;
}
void gdk_toplevel_layout_set_maximized(GdkToplevelLayout *l, gboolean on) {
    l->maximized = on;
    l->knows_maximized = TRUE;
}
gboolean gdk_toplevel_layout_get_maximized(GdkToplevelLayout *l, gboolean *on) {
    *on = l->maximized;
    return l->knows_maximized;
}
void gdk_toplevel_layout_set_fullscreen(GdkToplevelLayout *l, gboolean on, GdkMonitor *m) {
    l->fullscreen = on;
    l->monitor = m;
    l->knows_fullscreen = TRUE;
}
gboolean gdk_toplevel_layout_get_fullscreen(GdkToplevelLayout *l, gboolean *on) {
    *on = l->fullscreen;
    return l->knows_fullscreen;
}
GdkMonitor *gdk_toplevel_layout_get_fullscreen_monitor(GdkToplevelLayout *l) {
    return l->monitor;
}
void gdk_toplevel_present(GdkToplevel *t, GdkToplevelLayout *l) {}
