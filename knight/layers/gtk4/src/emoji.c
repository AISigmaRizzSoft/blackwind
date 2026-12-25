/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Choosing an emoji: a group at a time, or the ones that a search finds. */
#include "internal.h"

typedef struct {
    const char *text, *name;
    int group;
} KgEmoji;
extern const KgEmoji kg_emoji[];
extern const char *const kg_emoji_groups[];

#define E(c) GTK_EMOJI_CHOOSER_P(c)
#define COLUMNS 9
#define RECENT 27
#define MOST 90 /* found by a search */

/* The ones used last are where the real one keeps them too. */
static GSettings *settings(void) {
    static GSettings *s;
    static gboolean tried;
    const char *id = "org.gtk.gtk4.Settings.EmojiChooser";
    if (!tried) {
        GSettingsSchemaSource *all = g_settings_schema_source_get_default();
        GSettingsSchema *one = all ? g_settings_schema_source_lookup(all, id, TRUE) : NULL;
        if (one) {
            s = g_settings_new(id);
            g_settings_schema_unref(one);
        }
        tried = TRUE;
    }
    return s;
}
#define KEPT "a((aussasasu)u)"
/* Its text, with the tone of skin where there is one. */
static char *text_of(GVariant *kept) {
    GString *s = g_string_new(NULL);
    GVariantIter *codes;
    guint32 tone, c;
    g_variant_get(kept, "((aussasasu)u)", &codes, NULL, NULL, NULL, NULL, NULL, &tone);
    while (g_variant_iter_next(codes, "u", &c))
        if (c || tone)
            g_string_append_unichar(s, c ? c : tone);
    g_variant_iter_free(codes);
    return g_string_free(s, FALSE);
}
static void remember(const KgEmoji *e) {
    if (!settings())
        return;
    GVariantBuilder all, codes;
    g_variant_builder_init(&all, G_VARIANT_TYPE(KEPT));
    g_variant_builder_init(&codes, G_VARIANT_TYPE("au"));
    for (const char *p = e->text; *p; p = g_utf8_next_char(p))
        g_variant_builder_add(&codes, "u", g_utf8_get_char(p));
    g_variant_builder_add(&all, "((aussasasu)u)", &codes, e->name, e->name, NULL, NULL, e->group, 0);
    GVariant *old = g_settings_get_value(settings(), "recently-used-emoji");
    for (gsize i = 0, n = 1; i < g_variant_n_children(old) && n < RECENT; i++) {
        GVariant *one = g_variant_get_child_value(old, i);
        char *text = text_of(one);
        if (strcmp(text, e->text)) {
            g_variant_builder_add_value(&all, one);
            n++;
        }
        g_free(text);
        g_variant_unref(one);
    }
    g_variant_unref(old);
    g_settings_set_value(settings(), "recently-used-emoji", g_variant_builder_end(&all));
}

static void picked(GtkFlowBox *b, GtkFlowBoxChild *child, GtkEmojiChooser *c) {
    char *text = g_strdup(gtk_label_get_text(GTK_LABEL(gtk_flow_box_child_get_child(child))));
    for (const KgEmoji *e = kg_emoji; e->text; e++)
        if (!strcmp(e->text, text))
            remember(e);
    g_object_ref(c);
    gtk_popover_popdown(GTK_POPOVER(c));
    g_signal_emit_by_name(c, "emoji-picked", text);
    g_object_unref(c);
    g_free(text);
}
static void add(GtkEmojiChooser *c, const char *text, const char *name) {
    GtkWidget *l = gtk_label_new(text), *child = gtk_flow_box_child_new();
    gtk_widget_add_css_class(child, "emoji");
    gtk_flow_box_child_set_child(GTK_FLOW_BOX_CHILD(child), l);
    if (name)
        gtk_widget_set_tooltip_text(child, name);
    gtk_flow_box_append(GTK_FLOW_BOX(E(c)->grid), child);
}
/* All words of the search are in the name. */
static gboolean found(const KgEmoji *e, char **words) {
    for (; *words; words++)
        if (!strstr(e->name, *words))
            return FALSE;
    return TRUE;
}
static void fill(GtkEmojiChooser *c) {
    char *text = g_utf8_strdown(gtk_editable_get_text(GTK_EDITABLE(E(c)->search)), -1);
    char **words = g_strsplit_set(g_strstrip(text), " ", -1);
    int n = 0;
    gtk_flow_box_remove_all(GTK_FLOW_BOX(E(c)->grid));
    if (!*text && !E(c)->group) {
        GVariant *kept = settings() ? g_settings_get_value(settings(), "recently-used-emoji") : NULL;
        for (gsize i = 0; kept && i < g_variant_n_children(kept); i++, n++) {
            GVariant *one = g_variant_get_child_value(kept, i);
            char *s = text_of(one);
            add(c, s, NULL);
            g_free(s);
            g_variant_unref(one);
        }
        g_clear_pointer(&kept, g_variant_unref);
    }
    for (const KgEmoji *e = kg_emoji; e->text; e++)
        if (*text ? n < MOST && found(e, words) : e->group == E(c)->group - 1) {
            add(c, e->text, e->name);
            n++;
        }
    gtk_label_set_text(GTK_LABEL(E(c)->none), *text ? _("No Results Found") : _("No Recent Emoji"));
    gtk_widget_set_visible(E(c)->none, !n);
    gtk_widget_set_visible(E(c)->scroll, n);
    gtk_adjustment_set_value(gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(E(c)->scroll)), 0);
    g_strfreev(words);
    g_free(text);
}
static void group_chosen(GtkToggleButton *b, GtkEmojiChooser *c) {
    if (!gtk_toggle_button_get_active(b))
        return;
    E(c)->group = GPOINTER_TO_INT(g_object_get_data(G_OBJECT(b), "kg-group"));
    if (*gtk_editable_get_text(GTK_EDITABLE(E(c)->search)))
        gtk_editable_set_text(GTK_EDITABLE(E(c)->search), "");
    fill(c);
}
static void shown(GtkWidget *w, gpointer data) {
    GtkEmojiChooser *c = GTK_EMOJI_CHOOSER(w);
    GVariant *kept = settings() ? g_settings_get_value(settings(), "recently-used-emoji") : NULL;
    int group = kept && g_variant_n_children(kept) ? 0 : 1;
    g_clear_pointer(&kept, g_variant_unref);
    gtk_editable_set_text(GTK_EDITABLE(E(c)->search), "");
    E(c)->group = group;
    if (gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(E(c)->groups[group])))
        fill(c);
    else
        gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(E(c)->groups[group]), TRUE);
    gtk_widget_grab_focus(E(c)->search);
}
/* Enter in the search takes the first one. */
static void first(GtkSearchEntry *s, GtkEmojiChooser *c) {
    GtkFlowBoxChild *f = gtk_flow_box_get_child_at_index(GTK_FLOW_BOX(E(c)->grid), 0);
    if (f)
        picked(GTK_FLOW_BOX(E(c)->grid), f, c);
}

void gtk_emoji_chooser__class_init(GtkPopoverClass *c) {
    gtk_widget_class_set_css_name(GTK_WIDGET_CLASS(c), "popover");
}
void gtk_emoji_chooser__init(GtkEmojiChooser *c) {
    static const char *const marks[] = {"recent", "people", "nature", "food", "travel", "activities", "objects", "symbols", "flags"};
    GtkWidget *box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0), *bar = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_widget_add_css_class(GTK_WIDGET(c), "emoji-picker");
    E(c)->search = gtk_search_entry_new();
    gtk_widget_add_css_class(E(c)->search, "emoji-searchbar");
    g_signal_connect_swapped(E(c)->search, "changed", G_CALLBACK(fill), c);
    g_signal_connect(E(c)->search, "activate", G_CALLBACK(first), c);
    g_signal_connect_swapped(E(c)->search, "stop-search", G_CALLBACK(gtk_popover_popdown), c);
    E(c)->grid = gtk_flow_box_new();
    gtk_flow_box_set_min_children_per_line(GTK_FLOW_BOX(E(c)->grid), COLUMNS);
    gtk_flow_box_set_max_children_per_line(GTK_FLOW_BOX(E(c)->grid), COLUMNS);
    gtk_widget_set_halign(E(c)->grid, GTK_ALIGN_START);
    gtk_flow_box_set_homogeneous(GTK_FLOW_BOX(E(c)->grid), TRUE);
    gtk_flow_box_set_selection_mode(GTK_FLOW_BOX(E(c)->grid), GTK_SELECTION_NONE);
    gtk_widget_set_valign(E(c)->grid, GTK_ALIGN_START);
    g_signal_connect(E(c)->grid, "child-activated", G_CALLBACK(picked), c);
    E(c)->scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(E(c)->scroll), GTK_POLICY_NEVER, GTK_POLICY_AUTOMATIC);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(E(c)->scroll), E(c)->grid);
    gtk_widget_set_vexpand(E(c)->scroll, TRUE);
    E(c)->none = gtk_label_new(NULL);
    gtk_widget_add_css_class(E(c)->none, "dim-label");
    gtk_widget_set_vexpand(E(c)->none, TRUE);
    gtk_widget_add_css_class(bar, "emoji-toolbar");
    gtk_box_set_homogeneous(GTK_BOX(bar), TRUE);
    for (guint i = 0; i < G_N_ELEMENTS(marks); i++) {
        GtkWidget *b = E(c)->groups[i] = gtk_toggle_button_new();
        char *icon = g_strdup_printf("emoji-%s-symbolic", marks[i]);
        gtk_button_set_icon_name(GTK_BUTTON(b), icon);
        g_free(icon);
        gtk_widget_add_css_class(b, "flat");
        gtk_widget_add_css_class(b, "emoji-section");
        gtk_widget_set_tooltip_text(b, i ? _(kg_emoji_groups[i - 1]) : _("Recent"));
        g_object_set_data(G_OBJECT(b), "kg-group", GINT_TO_POINTER(i));
        if (i)
            gtk_toggle_button_set_group(GTK_TOGGLE_BUTTON(b), GTK_TOGGLE_BUTTON(E(c)->groups[0]));
        g_signal_connect(b, "toggled", G_CALLBACK(group_chosen), c);
        gtk_box_append(GTK_BOX(bar), b);
    }
    gtk_box_append(GTK_BOX(box), E(c)->search);
    gtk_box_append(GTK_BOX(box), E(c)->scroll);
    gtk_box_append(GTK_BOX(box), E(c)->none);
    gtk_box_append(GTK_BOX(box), bar);
    gtk_widget_set_size_request(box, 380, 380);
    gtk_popover_set_child(GTK_POPOVER(c), box);
    g_signal_connect(c, "show", G_CALLBACK(shown), NULL);
}
GtkWidget *gtk_emoji_chooser_new(void) {
    return g_object_new(GTK_TYPE_EMOJI_CHOOSER, NULL);
}

/* The one of a widget with text: it's made once, and says what to insert. */
void kg_choose_emoji(GtkWidget *w, const GdkRectangle *at, GCallback insert) {
    GtkWidget *c = g_object_get_data(G_OBJECT(w), "gtk-emoji-chooser");
    if (!c) {
        c = gtk_emoji_chooser_new();
        g_object_set_data(G_OBJECT(w), "gtk-emoji-chooser", c);
        gtk_widget_set_parent(c, w);
        g_signal_connect_swapped(c, "emoji-picked", insert, w);
    }
    if (at)
        gtk_popover_set_pointing_to(GTK_POPOVER(c), at);
    gtk_popover_popup(GTK_POPOVER(c));
}
