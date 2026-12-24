/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Actions with names, and keys that do something. */
#include "internal.h"
#include <gobject/gvaluecollector.h>
#include <string.h>

/* ---- Finding actions ---- */

/* The part after the dot is the name in the group. Class actions have their whole name. */
static GActionGroup *own_group(GtkWidget *w, const char *prefix) {
    GActionGroup *g = W(w)->groups ? g_hash_table_lookup(W(w)->groups, prefix) : NULL;
    if (g)
        return g;
    if (GTK_IS_APPLICATION_WINDOW(w) && !strcmp(prefix, "win"))
        return G_ACTION_GROUP(w);
    if (GTK_IS_WINDOW(w) && !strcmp(prefix, "app")) {
        GtkApplication *app = gtk_window_get_application(GTK_WINDOW(w));
        GApplication *any = app ? G_APPLICATION(app) : g_application_get_default();
        return GTK_IS_APPLICATION(any) ? G_ACTION_GROUP(any) : NULL;
    }
    return NULL;
}

GActionGroup *kg_find_action(GtkWidget *w, const char *name, const char **rest, GtkWidget **owner) {
    const char *dot = strchr(name, '.');
    char *prefix = dot ? g_strndup(name, dot - name) : NULL;
    GActionGroup *found = NULL;
    *rest = dot ? dot + 1 : name;
    for (; w && !found; w = W(w)->parent) {
        *owner = w;
        GHashTable *own = KG_CLASS_OF(w)->actions;
        if (own && g_hash_table_contains(own, name))
            break;
        GActionGroup *g = prefix ? own_group(w, prefix) : NULL;
        if (g && g_action_group_has_action(g, *rest))
            found = g;
    }
    if (!w && !found)
        *owner = NULL;
    g_free(prefix);
    return found;
}

static gboolean off(GtkWidget *w, const char *name) {
    return W(w)->disabled_actions && g_hash_table_contains(W(w)->disabled_actions, name);
}

static GVariant *property_state(GtkWidget *w, GParamSpec *p) {
    GValue v = G_VALUE_INIT;
    g_object_get_property(G_OBJECT(w), p->name, &v);
    GVariant *out = NULL;
    if (G_VALUE_HOLDS_BOOLEAN(&v))
        out = g_variant_new_boolean(g_value_get_boolean(&v));
    else if (G_VALUE_HOLDS_INT(&v))
        out = g_variant_new_int32(g_value_get_int(&v));
    else if (G_VALUE_HOLDS_UINT(&v))
        out = g_variant_new_uint32(g_value_get_uint(&v));
    else if (G_VALUE_HOLDS_STRING(&v))
        out = g_variant_new_string(g_value_get_string(&v) ? g_value_get_string(&v) : "");
    else if (G_VALUE_HOLDS_ENUM(&v)) {
        GEnumValue *e = g_enum_get_value(G_PARAM_SPEC_ENUM(p)->enum_class, g_value_get_enum(&v));
        out = g_variant_new_string(e ? e->value_nick : "");
    }
    g_value_unset(&v);
    return out ? g_variant_ref_sink(out) : NULL;
}

static const GVariantType *property_type(GParamSpec *p) {
    return G_IS_PARAM_SPEC_BOOLEAN(p) ? NULL
           : G_IS_PARAM_SPEC_INT(p)   ? G_VARIANT_TYPE_INT32
           : G_IS_PARAM_SPEC_UINT(p)  ? G_VARIANT_TYPE_UINT32
                                      : G_VARIANT_TYPE_STRING;
}

/* Whether there is such an action, and what it is like. */
gboolean kg_action_state(GtkWidget *w, const char *name, gboolean *enabled, const GVariantType **type, GVariant **state) {
    const char *rest;
    GtkWidget *owner = NULL;
    GActionGroup *g = kg_find_action(w, name, &rest, &owner);
    if (g)
        return g_action_group_query_action(g, rest, enabled, type, NULL, NULL, state);
    if (!owner)
        return FALSE;
    KgClassAction *a = g_hash_table_lookup(KG_CLASS_OF(owner)->actions, name);
    if (enabled)
        *enabled = !off(owner, name);
    if (type)
        *type = a->property ? property_type(a->property) : a->parameter;
    if (state)
        *state = a->property ? property_state(owner, a->property) : NULL;
    return TRUE;
}

static void run_property(GtkWidget *w, GParamSpec *p, GVariant *args) {
    if (G_IS_PARAM_SPEC_BOOLEAN(p)) {
        gboolean on;
        g_object_get(w, p->name, &on, NULL);
        g_object_set(w, p->name, !on, NULL);
    } else if (args && g_variant_is_of_type(args, G_VARIANT_TYPE_INT32)) {
        g_object_set(w, p->name, g_variant_get_int32(args), NULL);
    } else if (args && g_variant_is_of_type(args, G_VARIANT_TYPE_UINT32)) {
        g_object_set(w, p->name, g_variant_get_uint32(args), NULL);
    } else if (args && g_variant_is_of_type(args, G_VARIANT_TYPE_STRING)) {
        const char *s = g_variant_get_string(args, NULL);
        GEnumValue *e = G_IS_PARAM_SPEC_ENUM(p) ? g_enum_get_value_by_nick(G_PARAM_SPEC_ENUM(p)->enum_class, s) : NULL;
        if (e)
            g_object_set(w, p->name, e->value, NULL);
        else if (G_IS_PARAM_SPEC_STRING(p))
            g_object_set(w, p->name, s, NULL);
    }
}

gboolean gtk_widget_activate_action_variant(GtkWidget *w, const char *name, GVariant *args) {
    const char *rest;
    GtkWidget *owner = NULL;
    GActionGroup *g = kg_find_action(w, name, &rest, &owner);
    if (args)
        g_variant_ref_sink(args);
    gboolean done = FALSE;
    if (g) {
        done = g_action_group_get_action_enabled(g, rest);
        if (done)
            g_action_group_activate_action(g, rest, args);
    } else if (owner && !off(owner, name)) {
        KgClassAction *a = g_hash_table_lookup(KG_CLASS_OF(owner)->actions, name);
        done = TRUE;
        if (a->property)
            run_property(owner, a->property, args);
        else
            a->activate(owner, name, args);
    }
    if (args)
        g_variant_unref(args);
    return done;
}

gboolean gtk_widget_activate_action(GtkWidget *w, const char *name, const char *format, ...) {
    GVariant *args = NULL;
    if (format) {
        va_list list;
        va_start(list, format);
        args = g_variant_new_va(format, NULL, &list);
        va_end(list);
    }
    return gtk_widget_activate_action_variant(w, name, args);
}

/* ---- Actions of classes ---- */

static void add_class_action(GtkWidgetClass *c, KgClassAction *a) {
    GtkWidgetClassPrivate *p = kg_class(c);
    if (!p->actions)
        p->actions = g_hash_table_new(g_str_hash, g_str_equal);
    g_hash_table_replace(p->actions, a->name, a);
}

void gtk_widget_class_install_action(GtkWidgetClass *c, const char *name, const char *type,
                                     GtkWidgetActionActivateFunc f) {
    KgClassAction *a = g_new0(KgClassAction, 1);
    a->name = g_strdup(name);
    a->parameter = type ? g_variant_type_new(type) : NULL;
    a->activate = f;
    add_class_action(c, a);
}

void gtk_widget_class_install_property_action(GtkWidgetClass *c, const char *name, const char *property) {
    KgClassAction *a = g_new0(KgClassAction, 1);
    a->name = g_strdup(name);
    a->property = g_object_class_find_property(G_OBJECT_CLASS(c), property);
    g_return_if_fail(a->property);
    add_class_action(c, a);
}

gboolean gtk_widget_class_query_action(GtkWidgetClass *c, guint index, GType *owner, const char **name,
                                       const GVariantType **type, const char **property) {
    GHashTable *all = kg_class(c)->actions;
    GHashTableIter i;
    gpointer v;
    if (!all)
        return FALSE;
    g_hash_table_iter_init(&i, all);
    while (g_hash_table_iter_next(&i, NULL, &v))
        if (!index--) {
            KgClassAction *a = v;
            *owner = G_TYPE_FROM_CLASS(c);
            *name = a->name;
            *type = a->property ? property_type(a->property) : a->parameter;
            *property = a->property ? a->property->name : NULL;
            return TRUE;
        }
    return FALSE;
}

void gtk_widget_action_set_enabled(GtkWidget *w, const char *name, gboolean on) {
    if (off(w, name) == !on)
        return;
    if (!W(w)->disabled_actions)
        W(w)->disabled_actions = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    if (on)
        g_hash_table_remove(W(w)->disabled_actions, name);
    else
        g_hash_table_add(W(w)->disabled_actions, g_strdup(name));
    kg_actions_changed(w);
}

void gtk_widget_insert_action_group(GtkWidget *w, const char *name, GActionGroup *g) {
    if (!W(w)->groups)
        W(w)->groups = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, g_object_unref);
    if (g)
        g_hash_table_replace(W(w)->groups, g_strdup(name), g_object_ref(g));
    else
        g_hash_table_remove(W(w)->groups, name);
    kg_actions_changed(w);
}

/* ---- Widgets that follow an action ---- */

typedef struct {
    GActionGroup *group;
    gulong ids[4];
} Watch;

static GQuark watch_quark(void) {
    return g_quark_from_static_string("kg-action-watch");
}

static void stop_watching(gpointer data) {
    Watch *w = data;
    for (int i = 0; i < 4 && w->group; i++)
        g_signal_handler_disconnect(w->group, w->ids[i]);
    g_clear_object(&w->group);
    g_free(w);
}

static char *action_of(gpointer w) {
    char *name = NULL;
    if (GTK_IS_ACTIONABLE(w))
        g_object_get(w, "action-name", &name, NULL);
    return name;
}

static void follow(GtkWidget *w, const char *name) {
    gboolean enabled = FALSE;
    const GVariantType *type = NULL;
    GVariant *state = NULL, *target = NULL;
    gboolean has = kg_action_state(w, name, &enabled, &type, &state);
    g_object_get(w, "action-target", &target, NULL);
    gboolean fits = !has || (!type ? !target : target && g_variant_is_of_type(target, type));
    gtk_widget_set_sensitive(w, has && enabled && fits);
    if (state && g_object_class_find_property(G_OBJECT_GET_CLASS(w), "active")) {
        gboolean on = target ? g_variant_equal(state, target)
                             : g_variant_is_of_type(state, G_VARIANT_TYPE_BOOLEAN) && g_variant_get_boolean(state);
        g_object_set_data(G_OBJECT(w), "kg-following", GINT_TO_POINTER(1));
        g_object_set(w, "active", on, NULL);
        g_object_set_data(G_OBJECT(w), "kg-following", NULL);
    }
    g_clear_pointer(&state, g_variant_unref);
    g_clear_pointer(&target, g_variant_unref);
}

static void group_changed(GtkWidget *w) {
    char *name = action_of(w);
    if (name)
        follow(w, name);
    g_free(name);
}

void kg_watch_action(GtkWidget *w) {
    if (!GTK_IS_ACTIONABLE(w) || !W(w)->root)
        return;
    char *name = action_of(w);
    const char *rest;
    GtkWidget *owner;
    if (!name) {
        g_object_set_qdata(G_OBJECT(w), watch_quark(), NULL);
        return;
    }
    Watch *watch = g_object_get_qdata(G_OBJECT(w), watch_quark());
    GActionGroup *g = kg_find_action(w, name, &rest, &owner);
    if (!watch || watch->group != g) {
        watch = g_new0(Watch, 1);
        if (g) {
            static const char *const names[] = {"action-added", "action-removed", "action-enabled-changed",
                                                "action-state-changed"};
            watch->group = g_object_ref(g);
            for (int i = 0; i < 4; i++) {
                char *detail = g_strdup_printf("%s::%s", names[i], rest);
                watch->ids[i] = g_signal_connect_swapped(g, detail, G_CALLBACK(group_changed), w);
                g_free(detail);
            }
        }
        g_object_set_qdata_full(G_OBJECT(w), watch_quark(), watch, stop_watching);
    }
    follow(w, name);
    g_free(name);
}

void kg_actions_changed(GtkWidget *w) {
    if (!W(w)->root)
        return;
    kg_watch_action(w);
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        kg_actions_changed(c);
}

/* What a button with an action does when it is pressed. TRUE if it has one. */
void kg_actionable_activate(GtkWidget *w) {
    char *name = action_of(w);
    if (!name || g_object_get_data(G_OBJECT(w), "kg-following")) {
        g_free(name);
        return;
    }
    GVariant *target = NULL;
    g_object_get(w, "action-target", &target, NULL);
    gtk_widget_activate_action_variant(w, name, target);
    g_clear_pointer(&target, g_variant_unref);
    g_free(name);
}

/* Classes of other libraries do this themselves, and call these for their properties. */
#define IFACE(a) GTK_ACTIONABLE_GET_IFACE(a)
const char *gtk_actionable_get_action_name(GtkActionable *a) {
    if (IFACE(a)->get_action_name)
        return IFACE(a)->get_action_name(a);
    char *name = action_of(a);
    const char *out = g_intern_string(name);
    g_free(name);
    return out;
}
void gtk_actionable_set_action_name(GtkActionable *a, const char *name) {
    if (IFACE(a)->set_action_name)
        IFACE(a)->set_action_name(a, name);
    else
        g_object_set(a, "action-name", name, NULL);
    kg_watch_action(GTK_WIDGET(a));
}
GVariant *gtk_actionable_get_action_target_value(GtkActionable *a) {
    GVariant *v = NULL;
    if (IFACE(a)->get_action_target_value)
        return IFACE(a)->get_action_target_value(a);
    g_object_get(a, "action-target", &v, NULL);
    if (v)
        g_variant_unref(v);
    return v;
}
void gtk_actionable_set_action_target_value(GtkActionable *a, GVariant *v) {
    if (v)
        g_variant_ref_sink(v);
    if (IFACE(a)->set_action_target_value)
        IFACE(a)->set_action_target_value(a, v);
    else
        g_object_set(a, "action-target", v, NULL);
    if (v)
        g_variant_unref(v);
    kg_watch_action(GTK_WIDGET(a));
}
void gtk_actionable_set_action_target(GtkActionable *a, const char *format, ...) {
    va_list list;
    va_start(list, format);
    gtk_actionable_set_action_target_value(a, format ? g_variant_new_va(format, NULL, &list) : NULL);
    va_end(list);
}
void gtk_actionable_set_detailed_action_name(GtkActionable *a, const char *detailed) {
    char *name = NULL;
    GVariant *target = NULL;
    GError *error = NULL;
    if (detailed && !g_action_parse_detailed_name(detailed, &name, &target, &error)) {
        g_warning("Can't parse the action %s: %s", detailed, error->message);
        g_error_free(error);
        return;
    }
    gtk_actionable_set_action_target_value(a, target);
    gtk_actionable_set_action_name(a, name);
    g_clear_pointer(&target, g_variant_unref);
    g_free(name);
}

/* ---- Names of keys ---- */

static const struct {
    const char *name, *label;
    GdkModifierType mask;
} modifiers[] = {
    {"Shift", "Shift", GDK_SHIFT_MASK},   {"Control", "Ctrl", GDK_CONTROL_MASK}, {"Primary", NULL, GDK_CONTROL_MASK},
    {"Ctrl", NULL, GDK_CONTROL_MASK},     {"Ctl", NULL, GDK_CONTROL_MASK},       {"Alt", "Alt", GDK_ALT_MASK},
    {"Mod1", NULL, GDK_ALT_MASK},         {"Super", "Super", GDK_SUPER_MASK},    {"Hyper", "Hyper", GDK_HYPER_MASK},
    {"Meta", "Meta", GDK_META_MASK},      {"Shft", NULL, GDK_SHIFT_MASK},        {"Release", NULL, 0},
};

gboolean gtk_accelerator_parse(const char *text, guint *key, GdkModifierType *mods) {
    GdkModifierType m = 0;
    guint k = 0;
    gboolean ok = text != NULL;
    while (ok && *text == '<') {
        const char *end = strchr(text, '>');
        ok = FALSE;
        for (guint i = 0; end && i < G_N_ELEMENTS(modifiers); i++)
            if (strlen(modifiers[i].name) == (size_t) (end - text - 1) &&
                !g_ascii_strncasecmp(modifiers[i].name, text + 1, end - text - 1)) {
                m |= modifiers[i].mask;
                ok = TRUE;
            }
        if (ok)
            text = end + 1;
    }
    if (ok && *text) {
        k = gdk_keyval_from_name(text);
        if (k == GDK_KEY_VoidSymbol && g_utf8_strlen(text, -1) == 1)
            k = gdk_unicode_to_keyval(g_utf8_get_char(text));
        ok = k != GDK_KEY_VoidSymbol;
        k = ok ? gdk_keyval_to_lower(k) : 0;
    }
    if (!ok)
        k = m = 0;
    if (key)
        *key = k;
    if (mods)
        *mods = m;
    return ok && k;
}
gboolean gtk_accelerator_parse_with_keycode(const char *text, GdkDisplay *d, guint *key, guint **codes,
                                            GdkModifierType *mods) {
    if (codes)
        *codes = g_new0(guint, 1);
    return gtk_accelerator_parse(text, key, mods);
}
char *gtk_accelerator_name(guint key, GdkModifierType mods) {
    GString *s = g_string_new(NULL);
    for (guint i = 0; i < G_N_ELEMENTS(modifiers); i++)
        if (modifiers[i].label && mods & modifiers[i].mask)
            g_string_append_printf(s, "<%s>", modifiers[i].name);
    const char *name = gdk_keyval_name(gdk_keyval_to_lower(key));
    g_string_append(s, name ? name : "");
    return g_string_free(s, FALSE);
}
char *gtk_accelerator_name_with_keycode(GdkDisplay *d, guint key, guint code, GdkModifierType mods) {
    return gtk_accelerator_name(key, mods);
}
char *gtk_accelerator_get_label(guint key, GdkModifierType mods) {
    GString *s = g_string_new(NULL);
    for (guint i = 0; i < G_N_ELEMENTS(modifiers); i++)
        if (modifiers[i].label && mods & modifiers[i].mask)
            g_string_append_printf(s, "%s+", modifiers[i].label);
    gunichar c = gdk_keyval_to_unicode(key);
    if (c == ' ')
        g_string_append(s, "Space");
    else if (c == '\\')
        g_string_append(s, "Backslash");
    else if (c && g_unichar_isgraph(c))
        g_string_append_unichar(s, g_unichar_toupper(c));
    else {
        const char *name = gdk_keyval_name(gdk_keyval_to_lower(key));
        char *text = g_strdelimit(g_strdup(name ? name : ""), "_", ' ');
        g_string_append(s, text);
        g_free(text);
    }
    return g_string_free(s, FALSE);
}
char *gtk_accelerator_get_label_with_keycode(GdkDisplay *d, guint key, guint code, GdkModifierType mods) {
    return gtk_accelerator_get_label(key, mods);
}
gboolean gtk_accelerator_valid(guint key, GdkModifierType mods) {
    return key && (key < GDK_KEY_Shift_L || key > GDK_KEY_Hyper_R);
}
GdkModifierType gtk_accelerator_get_default_mod_mask(void) {
    return GDK_CONTROL_MASK | GDK_SHIFT_MASK | GDK_ALT_MASK | GDK_SUPER_MASK | GDK_HYPER_MASK | GDK_META_MASK;
}

/* ---- Triggers ---- */

GtkShortcutTrigger *gtk_never_trigger_get(void) {
    static GtkShortcutTrigger *t;
    if (!t)
        t = g_object_new(GTK_TYPE_NEVER_TRIGGER, NULL);
    return t;
}
GtkShortcutTrigger *gtk_keyval_trigger_new(guint key, GdkModifierType mods) {
    return g_object_new(GTK_TYPE_KEYVAL_TRIGGER, "keyval", key, "modifiers", mods, NULL);
}
GtkShortcutTrigger *gtk_mnemonic_trigger_new(guint key) {
    return g_object_new(GTK_TYPE_MNEMONIC_TRIGGER, "keyval", key, NULL);
}
GtkShortcutTrigger *gtk_alternative_trigger_new(GtkShortcutTrigger *a, GtkShortcutTrigger *b) {
    GtkShortcutTrigger *t = g_object_new(GTK_TYPE_ALTERNATIVE_TRIGGER, "first", a, "second", b, NULL);
    g_object_unref(a);
    g_object_unref(b);
    return t;
}

GtkShortcutTrigger *gtk_shortcut_trigger_parse_string(const char *text) {
    const char *bar = strchr(text, '|');
    if (bar && bar != text && bar[1]) {
        char *start = g_strndup(text, bar - text);
        GtkShortcutTrigger *a = gtk_shortcut_trigger_parse_string(start);
        GtkShortcutTrigger *b = gtk_shortcut_trigger_parse_string(bar + 1);
        g_free(start);
        if (a && b)
            return gtk_alternative_trigger_new(a, b);
        g_clear_object(&a);
        g_clear_object(&b);
        return NULL;
    }
    if (!strcmp(text, "never"))
        return g_object_ref(gtk_never_trigger_get());
    if (*text == '_') {
        guint key = gdk_keyval_from_name(text + 1);
        return key != GDK_KEY_VoidSymbol ? gtk_mnemonic_trigger_new(gdk_keyval_to_lower(key)) : NULL;
    }
    guint key;
    GdkModifierType mods;
    return gtk_accelerator_parse(text, &key, &mods) ? gtk_keyval_trigger_new(key, mods) : NULL;
}

GdkKeyMatch gtk_shortcut_trigger_trigger(GtkShortcutTrigger *t, GdkEvent *e, gboolean mnemonics) {
    if (gdk_event_get_event_type(e) != GDK_KEY_PRESS)
        return GDK_KEY_MATCH_NONE;
    if (GTK_IS_KEYVAL_TRIGGER(t))
        return gdk_key_event_matches(e, gtk_keyval_trigger_get_keyval(GTK_KEYVAL_TRIGGER(t)),
                                     gtk_keyval_trigger_get_modifiers(GTK_KEYVAL_TRIGGER(t)));
    if (GTK_IS_MNEMONIC_TRIGGER(t))
        return mnemonics && gdk_keyval_to_lower(gdk_key_event_get_keyval(e)) ==
                                gtk_mnemonic_trigger_get_keyval(GTK_MNEMONIC_TRIGGER(t))
                   ? GDK_KEY_MATCH_EXACT
                   : GDK_KEY_MATCH_NONE;
    if (GTK_IS_ALTERNATIVE_TRIGGER(t)) {
        GtkAlternativeTrigger *a = GTK_ALTERNATIVE_TRIGGER(t);
        return MAX(gtk_shortcut_trigger_trigger(gtk_alternative_trigger_get_first(a), e, mnemonics),
                   gtk_shortcut_trigger_trigger(gtk_alternative_trigger_get_second(a), e, mnemonics));
    }
    return GDK_KEY_MATCH_NONE;
}

static void print_trigger(GtkShortcutTrigger *t, GString *s, gboolean label) {
    char *text = NULL;
    if (GTK_IS_KEYVAL_TRIGGER(t)) {
        guint key = gtk_keyval_trigger_get_keyval(GTK_KEYVAL_TRIGGER(t));
        GdkModifierType mods = gtk_keyval_trigger_get_modifiers(GTK_KEYVAL_TRIGGER(t));
        text = label ? gtk_accelerator_get_label(key, mods) : gtk_accelerator_name(key, mods);
    } else if (GTK_IS_MNEMONIC_TRIGGER(t)) {
        guint key = gtk_mnemonic_trigger_get_keyval(GTK_MNEMONIC_TRIGGER(t));
        text = label ? gtk_accelerator_get_label(key, GDK_ALT_MASK) : g_strdup_printf("_%s", gdk_keyval_name(key));
    } else if (GTK_IS_ALTERNATIVE_TRIGGER(t)) {
        print_trigger(gtk_alternative_trigger_get_first(GTK_ALTERNATIVE_TRIGGER(t)), s, label);
        g_string_append(s, label ? ", " : "|");
        print_trigger(gtk_alternative_trigger_get_second(GTK_ALTERNATIVE_TRIGGER(t)), s, label);
    } else if (!label) {
        text = g_strdup("never");
    }
    g_string_append(s, text ? text : "");
    g_free(text);
}
void gtk_shortcut_trigger_print(GtkShortcutTrigger *t, GString *s) {
    print_trigger(t, s, FALSE);
}
gboolean gtk_shortcut_trigger_print_label(GtkShortcutTrigger *t, GdkDisplay *d, GString *s) {
    gsize old = s->len;
    print_trigger(t, s, TRUE);
    return s->len > old;
}
char *gtk_shortcut_trigger_to_string(GtkShortcutTrigger *t) {
    GString *s = g_string_new(NULL);
    print_trigger(t, s, FALSE);
    return g_string_free(s, FALSE);
}
char *gtk_shortcut_trigger_to_label(GtkShortcutTrigger *t, GdkDisplay *d) {
    GString *s = g_string_new(NULL);
    print_trigger(t, s, TRUE);
    return g_string_free(s, FALSE);
}
int gtk_shortcut_trigger_compare(gconstpointer a, gconstpointer b) {
    char *x = gtk_shortcut_trigger_to_string((gpointer) a), *y = gtk_shortcut_trigger_to_string((gpointer) b);
    int r = strcmp(x, y);
    g_free(x);
    g_free(y);
    return r;
}
gboolean gtk_shortcut_trigger_equal(gconstpointer a, gconstpointer b) {
    return a == b || !gtk_shortcut_trigger_compare(a, b);
}
guint gtk_shortcut_trigger_hash(gconstpointer a) {
    char *x = gtk_shortcut_trigger_to_string((gpointer) a);
    guint h = g_str_hash(x);
    g_free(x);
    return h;
}

/* ---- What shortcuts do ---- */

static GtkShortcutAction *the_only(GType t) {
    static GHashTable *all;
    if (!all)
        all = g_hash_table_new(NULL, NULL);
    GtkShortcutAction *a = g_hash_table_lookup(all, GSIZE_TO_POINTER(t));
    if (!a) {
        a = g_object_new(t, NULL);
        g_hash_table_insert(all, GSIZE_TO_POINTER(t), a);
    }
    return a;
}
GtkShortcutAction *gtk_nothing_action_get(void) {
    return the_only(GTK_TYPE_NOTHING_ACTION);
}
GtkShortcutAction *gtk_activate_action_get(void) {
    return the_only(GTK_TYPE_ACTIVATE_ACTION);
}
GtkShortcutAction *gtk_mnemonic_action_get(void) {
    return the_only(GTK_TYPE_MNEMONIC_ACTION);
}
GtkShortcutAction *gtk_signal_action_new(const char *name) {
    return g_object_new(GTK_TYPE_SIGNAL_ACTION, "signal-name", name, NULL);
}
GtkShortcutAction *gtk_named_action_new(const char *name) {
    return g_object_new(GTK_TYPE_NAMED_ACTION, "action-name", name, NULL);
}
GtkShortcutAction *gtk_callback_action_new(GtkShortcutFunc f, gpointer data, GDestroyNotify free) {
    GtkShortcutAction *a = g_object_new(GTK_TYPE_CALLBACK_ACTION, NULL);
    GtkCallbackActionFields *c = GTK_CALLBACK_ACTION_P(a);
    c->f = f;
    c->data = data;
    c->free = free;
    return a;
}
void gtk_callback_action__finalize(GtkCallbackAction *a) {
    GtkCallbackActionFields *c = GTK_CALLBACK_ACTION_P(a);
    if (c->free)
        c->free(c->data);
}

GtkShortcutAction *gtk_shortcut_action_parse_string(const char *s) {
    if (!strcmp(s, "nothing"))
        return g_object_ref(gtk_nothing_action_get());
    if (!strcmp(s, "activate"))
        return g_object_ref(gtk_activate_action_get());
    if (!strcmp(s, "mnemonic-activate"))
        return g_object_ref(gtk_mnemonic_action_get());
    gboolean action = g_str_has_prefix(s, "action("), signal = g_str_has_prefix(s, "signal(");
    if ((!action && !signal) || !g_str_has_suffix(s, ")"))
        return NULL;
    char *name = g_strndup(s + 7, strlen(s) - 8);
    GtkShortcutAction *a = action ? gtk_named_action_new(name) : gtk_signal_action_new(name);
    g_free(name);
    return a;
}

void gtk_shortcut_action_print(GtkShortcutAction *a, GString *s) {
    if (GTK_IS_NOTHING_ACTION(a))
        g_string_append(s, "nothing");
    else if (GTK_IS_ACTIVATE_ACTION(a))
        g_string_append(s, "activate");
    else if (GTK_IS_MNEMONIC_ACTION(a))
        g_string_append(s, "mnemonic-activate");
    else if (GTK_IS_NAMED_ACTION(a))
        g_string_append_printf(s, "action(%s)", gtk_named_action_get_action_name(GTK_NAMED_ACTION(a)));
    else if (GTK_IS_SIGNAL_ACTION(a))
        g_string_append_printf(s, "signal(%s)", gtk_signal_action_get_signal_name(GTK_SIGNAL_ACTION(a)));
    else
        g_string_append_printf(s, "callback<%p>", a);
}
char *gtk_shortcut_action_to_string(GtkShortcutAction *a) {
    GString *s = g_string_new(NULL);
    gtk_shortcut_action_print(a, s);
    return g_string_free(s, FALSE);
}

/* A part of the arguments as what a signal wants. */
static gboolean to_value(GVariant *v, GType t, GValue *out) {
    g_value_init(out, t);
    if (g_variant_is_of_type(v, G_VARIANT_TYPE_BOOLEAN) && t == G_TYPE_BOOLEAN)
        g_value_set_boolean(out, g_variant_get_boolean(v));
    else if (g_variant_is_of_type(v, G_VARIANT_TYPE_INT32) && G_TYPE_IS_ENUM(t))
        g_value_set_enum(out, g_variant_get_int32(v));
    else if (g_variant_is_of_type(v, G_VARIANT_TYPE_UINT32) && G_TYPE_IS_FLAGS(t))
        g_value_set_flags(out, g_variant_get_uint32(v));
    else if (g_variant_is_of_type(v, G_VARIANT_TYPE_STRING) && t == G_TYPE_STRING)
        g_value_set_string(out, g_variant_get_string(v, NULL));
    else {
        GValue from = G_VALUE_INIT;
        g_dbus_gvariant_to_gvalue(v, &from);
        gboolean ok = g_value_transform(&from, out);
        g_value_unset(&from);
        return ok;
    }
    return TRUE;
}

static gboolean emit(GtkWidget *w, const char *name, GVariant *args) {
    guint id;
    GQuark detail;
    GSignalQuery q;
    if (!g_signal_parse_name(name, G_OBJECT_TYPE(w), &id, &detail, FALSE))
        return FALSE;
    g_signal_query(id, &q);
    GValue *v = g_new0(GValue, q.n_params + 1), result = G_VALUE_INIT;
    g_value_init_from_instance(&v[0], w);
    gboolean tuple = args && g_variant_is_of_type(args, G_VARIANT_TYPE_TUPLE), ok = TRUE;
    guint n = !args ? 0 : tuple ? g_variant_n_children(args) : 1;
    for (guint i = 0; i < q.n_params && ok; i++) {
        GVariant *part = i >= n ? NULL : tuple ? g_variant_get_child_value(args, i) : g_variant_ref(args);
        ok = part && to_value(part, q.param_types[i] & ~G_SIGNAL_TYPE_STATIC_SCOPE, &v[i + 1]);
        g_clear_pointer(&part, g_variant_unref);
    }
    if (ok) {
        GType t = q.return_type & ~G_SIGNAL_TYPE_STATIC_SCOPE;
        if (t != G_TYPE_NONE)
            g_value_init(&result, t);
        g_signal_emitv(v, id, detail, &result);
        if (t == G_TYPE_BOOLEAN)
            ok = g_value_get_boolean(&result);
        if (t != G_TYPE_NONE)
            g_value_unset(&result);
    }
    for (guint i = 0; i <= q.n_params; i++)
        if (G_IS_VALUE(&v[i]))
            g_value_unset(&v[i]);
    g_free(v);
    return ok;
}

gboolean gtk_shortcut_action_activate(GtkShortcutAction *a, GtkShortcutActionFlags flags, GtkWidget *w, GVariant *args) {
    if (GTK_IS_CALLBACK_ACTION(a)) {
        GtkCallbackActionFields *c = GTK_CALLBACK_ACTION_P(a);
        return c->f(w, args, c->data);
    }
    if (GTK_IS_ACTIVATE_ACTION(a))
        return gtk_widget_activate(w);
    if (GTK_IS_MNEMONIC_ACTION(a))
        return gtk_widget_mnemonic_activate(w, !(flags & GTK_SHORTCUT_ACTION_EXCLUSIVE));
    if (GTK_IS_SIGNAL_ACTION(a))
        return emit(w, gtk_signal_action_get_signal_name(GTK_SIGNAL_ACTION(a)), args);
    if (GTK_IS_NAMED_ACTION(a))
        return gtk_widget_activate_action_variant(w, gtk_named_action_get_action_name(GTK_NAMED_ACTION(a)), args);
    return FALSE;
}

/* ---- Shortcuts and their controllers ---- */

GtkShortcut *gtk_shortcut_new(GtkShortcutTrigger *t, GtkShortcutAction *a) {
    GtkShortcut *s = g_object_new(GTK_TYPE_SHORTCUT, "trigger", t, "action", a, NULL);
    g_clear_object(&t);
    g_clear_object(&a);
    return s;
}
GtkShortcut *gtk_shortcut_new_with_arguments(GtkShortcutTrigger *t, GtkShortcutAction *a, const char *format, ...) {
    GtkShortcut *s = gtk_shortcut_new(t, a);
    if (format) {
        va_list list;
        va_start(list, format);
        GVariant *v = g_variant_ref_sink(g_variant_new_va(format, NULL, &list));
        va_end(list);
        gtk_shortcut_set_arguments(s, v);
        g_variant_unref(v);
    }
    return s;
}
GtkShortcutTrigger *gtk_shortcut_get_trigger(GtkShortcut *s) {
    return GTK_SHORTCUT_P(s)->trigger ? GTK_SHORTCUT_P(s)->trigger : gtk_never_trigger_get();
}
GtkShortcutAction *gtk_shortcut_get_action(GtkShortcut *s) {
    return GTK_SHORTCUT_P(s)->action ? GTK_SHORTCUT_P(s)->action : gtk_nothing_action_get();
}
GVariant *gtk_shortcut_get_arguments(GtkShortcut *s) {
    return GTK_SHORTCUT_P(s)->arguments;
}
void gtk_shortcut_set_trigger(GtkShortcut *s, GtkShortcutTrigger *t) {
    gtk_shortcut__put_trigger(s, t);
    g_clear_object(&t);
}
void gtk_shortcut_set_action(GtkShortcut *s, GtkShortcutAction *a) {
    gtk_shortcut__put_action(s, a);
    g_clear_object(&a);
}
void gtk_shortcut_set_arguments(GtkShortcut *s, GVariant *v) {
    gtk_shortcut__put_arguments(s, v);
}

static gboolean alt_only(GdkEvent *e) {
    return (gdk_event_get_modifier_state(e) & gtk_accelerator_get_default_mod_mask()) == GDK_ALT_MASK;
}

static gboolean try(GtkShortcut *s, GtkWidget *w, GdkEvent *e) {
    return gtk_shortcut_trigger_trigger(gtk_shortcut_get_trigger(s), e, alt_only(e)) != GDK_KEY_MATCH_NONE &&
           gtk_shortcut_action_activate(gtk_shortcut_get_action(s), GTK_SHORTCUT_ACTION_EXCLUSIVE, w,
                                        gtk_shortcut_get_arguments(s));
}

gboolean kg_run_shortcuts(GtkWidget *w, GListModel *list, GdkEvent *e) {
    gboolean done = FALSE;
    g_object_ref(list);
    for (guint i = 0; !done && i < g_list_model_get_n_items(list); i++) {
        GtkShortcut *s = g_list_model_get_item(list, i);
        done = GTK_IS_SHORTCUT(s) && try(s, w, e);
        g_object_unref(s);
    }
    g_object_unref(list);
    return done;
}

gboolean kg_run_class_shortcuts(GtkWidget *w, GdkEvent *e) {
    for (GList *i = KG_CLASS_OF(w)->shortcuts; i; i = i->next)
        if (try(i->data, w, e))
            return TRUE;
    return FALSE;
}

void gtk_widget_class_add_shortcut(GtkWidgetClass *c, GtkShortcut *s) {
    /* Those of the class itself come before those of its parents. */
    kg_class(c)->shortcuts = g_list_prepend(kg_class(c)->shortcuts, g_object_ref(s));
}
static void bind(GtkWidgetClass *c, guint key, GdkModifierType mods, GtkShortcutAction *a, GVariant *args) {
    GtkShortcut *s = gtk_shortcut_new(gtk_keyval_trigger_new(key, mods), a);
    if (args) {
        gtk_shortcut_set_arguments(s, g_variant_ref_sink(args));
        g_variant_unref(args);
    }
    gtk_widget_class_add_shortcut(c, s);
    g_object_unref(s);
}
#define ARGUMENTS(args, format) \
    GVariant *args = NULL; \
    if (format) { \
        va_list list; \
        va_start(list, format); \
        args = g_variant_new_va(format, NULL, &list); \
        va_end(list); \
    }
void gtk_widget_class_add_binding(GtkWidgetClass *c, guint key, GdkModifierType mods, GtkShortcutFunc f,
                                  const char *format, ...) {
    ARGUMENTS(args, format)
    bind(c, key, mods, gtk_callback_action_new(f, NULL, NULL), args);
}
void gtk_widget_class_add_binding_signal(GtkWidgetClass *c, guint key, GdkModifierType mods, const char *signal,
                                         const char *format, ...) {
    ARGUMENTS(args, format)
    bind(c, key, mods, gtk_signal_action_new(signal), args);
}
void gtk_widget_class_add_binding_action(GtkWidgetClass *c, guint key, GdkModifierType mods, const char *action,
                                         const char *format, ...) {
    ARGUMENTS(args, format)
    bind(c, key, mods, gtk_named_action_new(action), args);
}

#define L(c) GTK_SHORTCUT_CONTROLLER_P(c)->list

static GListModel *list_of(gpointer c) {
    if (!L(c)) {
        GListModel *given = GTK_SHORTCUT_CONTROLLER_P(c)->model;
        L(c) = given ? g_object_ref(given) : G_LIST_MODEL(g_list_store_new(GTK_TYPE_SHORTCUT));
        g_signal_connect_swapped(L(c), "items-changed", G_CALLBACK(g_list_model_items_changed), c);
    }
    return L(c);
}
static GType list_type(GListModel *m) {
    return GTK_TYPE_SHORTCUT;
}
static guint list_count(GListModel *m) {
    return g_list_model_get_n_items(list_of(m));
}
static gpointer list_item(GListModel *m, guint i) {
    return g_list_model_get_item(list_of(m), i);
}
void gtk_shortcut_controller__g_list_model(GListModelInterface *i) {
    i->get_item_type = list_type;
    i->get_n_items = list_count;
    i->get_item = list_item;
}
void gtk_shortcut_controller__finalize(GtkShortcutController *c) {
    if (L(c))
        g_signal_handlers_disconnect_by_data(L(c), c);
    g_clear_object(&L(c));
}
GtkEventController *gtk_shortcut_controller_new(void) {
    return g_object_new(GTK_TYPE_SHORTCUT_CONTROLLER, NULL);
}
GtkEventController *gtk_shortcut_controller_new_for_model(GListModel *m) {
    return g_object_new(GTK_TYPE_SHORTCUT_CONTROLLER, "model", m, NULL);
}
void gtk_shortcut_controller_add_shortcut(GtkShortcutController *c, GtkShortcut *s) {
    if (G_IS_LIST_STORE(list_of(c)))
        g_list_store_append(G_LIST_STORE(list_of(c)), s);
    g_object_unref(s);
}
void gtk_shortcut_controller_remove_shortcut(GtkShortcutController *c, GtkShortcut *s) {
    guint at;
    if (G_IS_LIST_STORE(list_of(c)) && g_list_store_find(G_LIST_STORE(list_of(c)), s, &at))
        g_list_store_remove(G_LIST_STORE(list_of(c)), at);
}
GtkShortcutScope gtk_shortcut_controller_get_scope(GtkShortcutController *c) {
    return GTK_SHORTCUT_CONTROLLER_P(c)->scope;
}
void gtk_shortcut_controller_set_scope(GtkShortcutController *c, GtkShortcutScope s) {
    gtk_shortcut_controller__put_scope(c, s);
}
GdkModifierType gtk_shortcut_controller_get_mnemonics_modifiers(GtkShortcutController *c) {
    return GTK_SHORTCUT_CONTROLLER_P(c)->mnemonic_modifiers;
}
void gtk_shortcut_controller_set_mnemonics_modifiers(GtkShortcutController *c, GdkModifierType m) {
    gtk_shortcut_controller__put_mnemonic_modifiers(c, m);
}

/* Those with a wider scope than their widget. */
static gboolean wider(GtkWidget *w, GdkEvent *e) {
    if (!W(w)->mapped || !gtk_widget_is_sensitive(w))
        return FALSE;
    GPtrArray *a = W(w)->controllers;
    for (guint i = 0; a && i < a->len; i++)
        if (GTK_IS_SHORTCUT_CONTROLLER(a->pdata[i]) &&
            GTK_SHORTCUT_CONTROLLER_P(a->pdata[i])->scope != GTK_SHORTCUT_SCOPE_LOCAL &&
            kg_run_shortcuts(w, a->pdata[i], e))
            return TRUE;
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        if (wider(c, e))
            return TRUE;
    return FALSE;
}
gboolean kg_run_wider_shortcuts(GtkWidget *root, GdkEvent *e) {
    return wider(root, e);
}

/* ---- Alt and a letter ---- */

static void find_mnemonics(GtkWidget *w, guint key, GPtrArray *to) {
    if (!W(w)->mapped)
        return;
    if (GTK_IS_LABEL(w) && gtk_label_get_mnemonic_keyval(GTK_LABEL(w)) == key) {
        GtkWidget *target = gtk_label_get_mnemonic_widget(GTK_LABEL(w));
        /* Without one it is for the button that it is in. */
        for (GtkWidget *p = W(w)->parent; p && !target; p = W(p)->parent)
            if (KG_CLASS_OF(p)->activate_signal || GTK_IS_MENU_BUTTON(p))
                target = p;
        if (target && gtk_widget_is_sensitive(target) && !g_ptr_array_find(to, target, NULL))
            g_ptr_array_add(to, target);
    }
    for (GtkWidget *c = W(w)->first; c; c = W(c)->next)
        find_mnemonics(c, key, to);
}

gboolean kg_mnemonic(GtkWidget *root, unsigned key) {
    GPtrArray *a = g_ptr_array_new();
    find_mnemonics(root, gdk_keyval_to_lower(key), a);
    gboolean done = FALSE;
    if (a->len) {
        /* If several have it, one after the other. */
        guint next = 0;
        for (guint i = 0; i < a->len; i++)
            if (gtk_widget_is_focus(a->pdata[i]))
                next = (i + 1) % a->len;
        done = gtk_widget_mnemonic_activate(a->pdata[next], a->len > 1);
    }
    g_ptr_array_unref(a);
    return done;
}
