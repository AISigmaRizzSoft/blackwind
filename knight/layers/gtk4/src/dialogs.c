/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Dialogs, messages, and opening things with other programs. */
#include "internal.h"
#include <gdk/gdkkeysyms.h>
#include <string.h>

G_GNUC_BEGIN_IGNORE_DEPRECATIONS

#define ACROSS GTK_ORIENTATION_HORIZONTAL
#define DOWN GTK_ORIENTATION_VERTICAL

/* ---- GtkDialog ---- */

#define D(d) GTK_DIALOG_P(d)

static GQuark response_quark(void) {
    return g_quark_from_static_string("kg-response");
}
static void set_response(GtkWidget *w, int id) {
    int *n = g_new(int, 1);
    *n = id;
    g_object_set_qdata_full(G_OBJECT(w), response_quark(), n, g_free);
}
static int response_of(GtkWidget *w) {
    int *n = g_object_get_qdata(G_OBJECT(w), response_quark());
    return n ? *n : GTK_RESPONSE_NONE;
}

GtkWidget *kg_dialog_action_area(GtkDialog *d) {
    return D(d)->actions;
}
GtkWidget *gtk_dialog_get_content_area(GtkDialog *d) {
    return D(d)->area;
}
GtkWidget *gtk_dialog_get_header_bar(GtkDialog *d) {
    return D(d)->bar;
}
void gtk_dialog_response(GtkDialog *d, int id) {
    g_signal_emit_by_name(d, "response", id);
}
static void action_used(GtkWidget *w, GtkDialog *d) {
    gtk_dialog_response(d, response_of(w));
}
void gtk_dialog_add_action_widget(GtkDialog *d, GtkWidget *w, int id) {
    gboolean known = g_object_get_qdata(G_OBJECT(w), response_quark()) != NULL;
    set_response(w, id);
    if (!known) {
        if (GTK_IS_BUTTON(w))
            g_signal_connect_object(w, "clicked", G_CALLBACK(action_used), d, 0);
        else if (gtk_widget_class_get_activate_signal(GTK_WIDGET_GET_CLASS(w)))
            g_signal_connect_object(w, g_signal_name(gtk_widget_class_get_activate_signal(GTK_WIDGET_GET_CLASS(w))),
                                    G_CALLBACK(action_used), d, 0);
    }
    if (W(w)->parent)
        return;
    if (D(d)->bar) {
        if (id == GTK_RESPONSE_CANCEL || id == GTK_RESPONSE_CLOSE || id == GTK_RESPONSE_HELP)
            gtk_header_bar_pack_start(GTK_HEADER_BAR(D(d)->bar), w);
        else
            gtk_header_bar_pack_end(GTK_HEADER_BAR(D(d)->bar), w);
        if (id == GTK_RESPONSE_CANCEL)
            gtk_header_bar_set_show_title_buttons(GTK_HEADER_BAR(D(d)->bar), FALSE);
        return;
    }
    gtk_widget_set_visible(D(d)->action_box, TRUE);
    gtk_box_append(GTK_BOX(D(d)->actions), w);
}
GtkWidget *gtk_dialog_add_button(GtkDialog *d, const char *text, int id) {
    GtkWidget *b = gtk_button_new_with_mnemonic(text);
    gtk_dialog_add_action_widget(d, b, id);
    return b;
}
static void add_buttons(GtkDialog *d, const char *text, va_list args) {
    for (; text; text = va_arg(args, const char *))
        gtk_dialog_add_button(d, text, va_arg(args, int));
}
void gtk_dialog_add_buttons(GtkDialog *d, const char *text, ...) {
    va_list args;
    va_start(args, text);
    add_buttons(d, text, args);
    va_end(args);
}
GtkWidget *gtk_dialog_new_with_buttons(const char *title, GtkWindow *parent, GtkDialogFlags flags, const char *text, ...) {
    GtkWidget *w = g_object_new(GTK_TYPE_DIALOG, "title", title, "transient-for", parent, "modal",
                                (flags & GTK_DIALOG_MODAL) != 0, "destroy-with-parent",
                                (flags & GTK_DIALOG_DESTROY_WITH_PARENT) != 0, "use-header-bar",
                                (flags & GTK_DIALOG_USE_HEADER_BAR) != 0, NULL);
    va_list args;
    va_start(args, text);
    add_buttons(GTK_DIALOG(w), text, args);
    va_end(args);
    return w;
}
static GtkWidget *find_response(GtkWidget *in, int id) {
    for (GtkWidget *c = in ? W(in)->first : NULL; c; c = W(c)->next) {
        if (g_object_get_qdata(G_OBJECT(c), response_quark()) && response_of(c) == id)
            return c;
        GtkWidget *found = find_response(c, id);
        if (found)
            return found;
    }
    return NULL;
}
GtkWidget *gtk_dialog_get_widget_for_response(GtkDialog *d, int id) {
    return find_response(GTK_WIDGET(d), id);
}
int gtk_dialog_get_response_for_widget(GtkDialog *d, GtkWidget *w) {
    return response_of(w);
}
void gtk_dialog_set_default_response(GtkDialog *d, int id) {
    GtkWidget *w = gtk_dialog_get_widget_for_response(d, id);
    if (w)
        gtk_window_set_default_widget(GTK_WINDOW(d), w);
    if (w && D(d)->bar)
        gtk_widget_add_css_class(w, "suggested-action");
}
void gtk_dialog_set_response_sensitive(GtkDialog *d, int id, gboolean on) {
    GtkWidget *w = gtk_dialog_get_widget_for_response(d, id);
    if (w)
        gtk_widget_set_sensitive(w, on);
}
static gboolean dialog_close_request(GtkWindow *w) {
    g_object_ref(w);
    gtk_dialog_response(GTK_DIALOG(w), GTK_RESPONSE_DELETE_EVENT);
    gboolean r = GTK_WINDOW_CLASS(g_type_class_peek(GTK_TYPE_WINDOW))->close_request(w);
    g_object_unref(w);
    return r;
}
static void dialog_close(GtkDialog *d) {
    gtk_window_close(GTK_WINDOW(d));
}
void gtk_dialog__changed(GtkDialog *d, int prop) {
    if (D(d)->use_header_bar != 1 || D(d)->bar)
        return;
    D(d)->bar = gtk_header_bar_new();
    gtk_window_set_titlebar(GTK_WINDOW(d), D(d)->bar);
    gtk_widget_add_css_class(D(d)->bar, "titlebar");
}
void gtk_dialog__init(GtkDialog *d) {
    D(d)->box = gtk_box_new(DOWN, 0);
    D(d)->area = gtk_box_new(DOWN, 0);
    D(d)->action_box = gtk_box_new(ACROSS, 0);
    D(d)->actions = gtk_box_new(ACROSS, 0);
    gtk_widget_add_css_class(D(d)->box, "dialog-vbox");
    gtk_widget_add_css_class(D(d)->area, "dialog-content-area");
    gtk_widget_add_css_class(D(d)->action_box, "dialog-action-box");
    gtk_widget_add_css_class(D(d)->actions, "dialog-action-area");
    gtk_widget_set_vexpand(D(d)->area, TRUE);
    gtk_widget_set_hexpand(D(d)->actions, TRUE);
    gtk_widget_set_halign(D(d)->actions, GTK_ALIGN_END);
    gtk_box_set_homogeneous(GTK_BOX(D(d)->actions), TRUE);
    gtk_box_append(GTK_BOX(D(d)->action_box), D(d)->actions);
    gtk_box_append(GTK_BOX(D(d)->box), D(d)->area);
    gtk_box_append(GTK_BOX(D(d)->box), D(d)->action_box);
    gtk_widget_set_visible(D(d)->action_box, FALSE);
    gtk_window_set_child(GTK_WINDOW(d), D(d)->box);
    gtk_widget_add_css_class(GTK_WIDGET(d), "dialog");
}
void gtk_dialog__class_init(GtkDialogClass *c) {
    GTK_WINDOW_CLASS(c)->close_request = dialog_close_request;
    c->close = dialog_close;
    gtk_widget_class_add_binding_signal(GTK_WIDGET_CLASS(c), GDK_KEY_Escape, 0, "close", NULL);
}

/* ---- GtkMessageDialog ---- */

#define MD(d) GTK_MESSAGE_DIALOG_P(d)

static void put_buttons(GtkMessageDialog *d) {
    GtkDialog *g = GTK_DIALOG(d);
    switch (MD(d)->buttons) {
        case GTK_BUTTONS_OK:
            gtk_dialog_add_button(g, "_OK", GTK_RESPONSE_OK);
            break;
        case GTK_BUTTONS_CLOSE:
            gtk_dialog_add_button(g, "_Close", GTK_RESPONSE_CLOSE);
            break;
        case GTK_BUTTONS_CANCEL:
            gtk_dialog_add_button(g, "_Cancel", GTK_RESPONSE_CANCEL);
            break;
        case GTK_BUTTONS_YES_NO:
            gtk_dialog_add_button(g, "_No", GTK_RESPONSE_NO);
            gtk_dialog_add_button(g, "_Yes", GTK_RESPONSE_YES);
            gtk_dialog_set_default_response(g, GTK_RESPONSE_YES);
            break;
        case GTK_BUTTONS_OK_CANCEL:
            gtk_dialog_add_button(g, "_Cancel", GTK_RESPONSE_CANCEL);
            gtk_dialog_add_button(g, "_OK", GTK_RESPONSE_OK);
            gtk_dialog_set_default_response(g, GTK_RESPONSE_OK);
            break;
        default:
            break;
    }
}
void gtk_message_dialog__changed(GtkMessageDialog *d, int prop) {
    switch (prop) {
        case P_GTK_MESSAGE_DIALOG_BUTTONS:
            put_buttons(d);
            break;
        case P_GTK_MESSAGE_DIALOG_TEXT:
        case P_GTK_MESSAGE_DIALOG_USE_MARKUP:
            gtk_label_set_use_markup(GTK_LABEL(MD(d)->title), MD(d)->use_markup);
            gtk_label_set_label(GTK_LABEL(MD(d)->title), MD(d)->text ? MD(d)->text : "");
            break;
        case P_GTK_MESSAGE_DIALOG_SECONDARY_TEXT:
        case P_GTK_MESSAGE_DIALOG_SECONDARY_USE_MARKUP:
            gtk_label_set_use_markup(GTK_LABEL(MD(d)->more), MD(d)->secondary_use_markup);
            gtk_label_set_label(GTK_LABEL(MD(d)->more), MD(d)->secondary_text ? MD(d)->secondary_text : "");
            gtk_widget_set_visible(MD(d)->more, MD(d)->secondary_text != NULL);
            kg_class_if(MD(d)->title, "title-2", MD(d)->secondary_text != NULL);
            break;
    }
}
static GtkWidget *message_label(void) {
    GtkWidget *l = gtk_label_new("");
    gtk_label_set_wrap(GTK_LABEL(l), TRUE);
    gtk_label_set_max_width_chars(GTK_LABEL(l), 60);
    gtk_label_set_justify(GTK_LABEL(l), GTK_JUSTIFY_CENTER);
    return l;
}
void gtk_message_dialog__init(GtkMessageDialog *d) {
    GtkWidget *area = gtk_dialog_get_content_area(GTK_DIALOG(d)), *bar = gtk_window_handle_new();
    MD(d)->box = gtk_box_new(DOWN, 10);
    MD(d)->title = message_label();
    MD(d)->more = message_label();
    gtk_widget_add_css_class(MD(d)->title, "title");
    gtk_widget_set_visible(MD(d)->more, FALSE);
    gtk_box_append(GTK_BOX(MD(d)->box), MD(d)->title);
    gtk_box_append(GTK_BOX(MD(d)->box), MD(d)->more);
    gtk_widget_set_margin_start(MD(d)->box, 30);
    gtk_widget_set_margin_end(MD(d)->box, 30);
    gtk_widget_set_margin_top(MD(d)->box, 10);
    gtk_widget_set_margin_bottom(MD(d)->box, 20);
    gtk_box_append(GTK_BOX(area), MD(d)->box);
    gtk_widget_set_halign(kg_dialog_action_area(GTK_DIALOG(d)), GTK_ALIGN_FILL);
    gtk_message_dialog__put_message_area(d, MD(d)->box);
    gtk_widget_add_css_class(bar, "titlebar");
    gtk_window_set_titlebar(GTK_WINDOW(d), bar);
    gtk_window_set_resizable(GTK_WINDOW(d), FALSE);
    gtk_widget_add_css_class(GTK_WIDGET(d), "message");
}
static GtkWidget *message_new(GtkWindow *parent, GtkDialogFlags flags, GtkMessageType type, GtkButtonsType buttons) {
    return g_object_new(GTK_TYPE_MESSAGE_DIALOG, "use-header-bar", 0, "message-type", type, "buttons", buttons,
                        "transient-for", parent, "modal", (flags & GTK_DIALOG_MODAL) != 0, "destroy-with-parent",
                        (flags & GTK_DIALOG_DESTROY_WITH_PARENT) != 0, NULL);
}
#define FORMAT(text, format) \
    char *text = NULL; \
    if (format) { \
        va_list args; \
        va_start(args, format); \
        text = g_strdup_vprintf(format, args); \
        va_end(args); \
    }
#define FORMAT_ESCAPED(text, format) \
    char *text = NULL; \
    if (format) { \
        va_list args; \
        va_start(args, format); \
        text = g_markup_vprintf_escaped(format, args); \
        va_end(args); \
    }
GtkWidget *gtk_message_dialog_new(GtkWindow *parent, GtkDialogFlags flags, GtkMessageType type, GtkButtonsType buttons,
                                  const char *format, ...) {
    FORMAT(text, format)
    GtkWidget *w = message_new(parent, flags, type, buttons);
    g_object_set(w, "text", text, NULL);
    g_free(text);
    return w;
}
GtkWidget *gtk_message_dialog_new_with_markup(GtkWindow *parent, GtkDialogFlags flags, GtkMessageType type,
                                              GtkButtonsType buttons, const char *format, ...) {
    FORMAT_ESCAPED(text, format)
    GtkWidget *w = message_new(parent, flags, type, buttons);
    gtk_message_dialog_set_markup(GTK_MESSAGE_DIALOG(w), text);
    g_free(text);
    return w;
}
void gtk_message_dialog_set_markup(GtkMessageDialog *d, const char *text) {
    g_object_set(d, "use-markup", TRUE, "text", text, NULL);
}
void gtk_message_dialog_format_secondary_text(GtkMessageDialog *d, const char *format, ...) {
    FORMAT(text, format)
    g_object_set(d, "secondary-use-markup", FALSE, "secondary-text", text, NULL);
    g_free(text);
}
void gtk_message_dialog_format_secondary_markup(GtkMessageDialog *d, const char *format, ...) {
    FORMAT_ESCAPED(text, format)
    g_object_set(d, "secondary-use-markup", TRUE, "secondary-text", text, NULL);
    g_free(text);
}

/* ---- GtkInfoBar ---- */

#define IB(b) GTK_INFO_BAR_P(b)

static void bar_used(GtkWidget *w, GtkInfoBar *b) {
    gtk_info_bar_response(b, response_of(w));
}
void gtk_info_bar_response(GtkInfoBar *b, int id) {
    g_signal_emit_by_name(b, "response", id);
}
void gtk_info_bar_add_action_widget(GtkInfoBar *b, GtkWidget *w, int id) {
    set_response(w, id);
    g_signal_connect_object(w, GTK_IS_BUTTON(w) ? "clicked" : "activate", G_CALLBACK(bar_used), b, 0);
    if (!W(w)->parent)
        gtk_box_append(GTK_BOX(IB(b)->actions), w);
}
void gtk_info_bar_remove_action_widget(GtkInfoBar *b, GtkWidget *w) {
    gtk_box_remove(GTK_BOX(IB(b)->actions), w);
}
GtkWidget *gtk_info_bar_add_button(GtkInfoBar *b, const char *text, int id) {
    GtkWidget *w = gtk_button_new_with_mnemonic(text);
    gtk_info_bar_add_action_widget(b, w, id);
    return w;
}
static void bar_buttons(GtkInfoBar *b, const char *text, va_list args) {
    for (; text; text = va_arg(args, const char *))
        gtk_info_bar_add_button(b, text, va_arg(args, int));
}
void gtk_info_bar_add_buttons(GtkInfoBar *b, const char *text, ...) {
    va_list args;
    va_start(args, text);
    bar_buttons(b, text, args);
    va_end(args);
}
GtkWidget *gtk_info_bar_new_with_buttons(const char *text, ...) {
    GtkWidget *w = gtk_info_bar_new();
    va_list args;
    va_start(args, text);
    bar_buttons(GTK_INFO_BAR(w), text, args);
    va_end(args);
    return w;
}
void gtk_info_bar_add_child(GtkInfoBar *b, GtkWidget *w) {
    gtk_box_append(GTK_BOX(IB(b)->content), w);
}
void gtk_info_bar_remove_child(GtkInfoBar *b, GtkWidget *w) {
    gtk_box_remove(GTK_BOX(IB(b)->content), w);
}
void gtk_info_bar_set_response_sensitive(GtkInfoBar *b, int id, gboolean on) {
    GtkWidget *w = find_response(IB(b)->actions, id);
    if (w)
        gtk_widget_set_sensitive(w, on);
}
void gtk_info_bar_set_default_response(GtkInfoBar *b, int id) {
    GtkWidget *w = find_response(IB(b)->actions, id);
    if (w)
        gtk_widget_add_css_class(w, "default");
}
static void bar_close(GtkInfoBar *b) {
    if (IB(b)->show_close_button)
        gtk_info_bar_response(b, GTK_RESPONSE_CLOSE);
}
void gtk_info_bar__changed(GtkInfoBar *b, int prop) {
    static const char *const kinds[] = {"info", "warning", "question", "error"};
    for (int i = 0; i < 4; i++)
        kg_class_if(GTK_WIDGET(b), kinds[i], i == (int) IB(b)->message_type);
    gtk_revealer_set_reveal_child(GTK_REVEALER(IB(b)->revealer), IB(b)->revealed);
    gtk_widget_set_visible(IB(b)->close, IB(b)->show_close_button);
}
void gtk_info_bar__init(GtkInfoBar *b) {
    IB(b)->revealer = gtk_revealer_new();
    IB(b)->box = gtk_box_new(ACROSS, 0);
    IB(b)->content = gtk_box_new(ACROSS, 0);
    IB(b)->actions = gtk_box_new(ACROSS, 6);
    IB(b)->close = gtk_button_new();
    gtk_button_set_child(GTK_BUTTON(IB(b)->close), gtk_image_new_from_icon_name("window-close-symbolic"));
    gtk_widget_add_css_class(IB(b)->close, "close");
    gtk_widget_set_valign(IB(b)->close, GTK_ALIGN_CENTER);
    gtk_widget_set_visible(IB(b)->close, FALSE);
    gtk_widget_set_hexpand(IB(b)->content, TRUE);
    gtk_box_append(GTK_BOX(IB(b)->box), IB(b)->content);
    gtk_box_append(GTK_BOX(IB(b)->box), IB(b)->actions);
    gtk_box_append(GTK_BOX(IB(b)->box), IB(b)->close);
    gtk_revealer_set_reveal_child(GTK_REVEALER(IB(b)->revealer), TRUE);
    gtk_revealer_set_child(GTK_REVEALER(IB(b)->revealer), IB(b)->box);
    gtk_widget_set_parent(IB(b)->revealer, GTK_WIDGET(b));
    gtk_widget_add_css_class(GTK_WIDGET(b), "info");
    g_signal_connect_swapped(IB(b)->close, "clicked", G_CALLBACK(bar_close), b);
}
void gtk_info_bar__class_init(GtkWidgetClass *c) {
    gtk_widget_class_set_layout_manager_type(c, GTK_TYPE_BIN_LAYOUT);
    gtk_widget_class_set_css_name(c, "infobar");
}

/* ---- GtkAlertDialog ---- */

#define AD(d) GTK_ALERT_DIALOG_P(d)

static void alert_done(GtkDialog *w, int id, GTask *task) {
    GtkAlertDialog *d = g_task_get_source_object(task);
    if (g_object_get_data(G_OBJECT(task), "kg-done"))
        return;
    g_object_set_data(G_OBJECT(task), "kg-done", task);
    if (id < 0) {
        int cancel = AD(d)->cancel_button, n = AD(d)->buttons ? g_strv_length(AD(d)->buttons) : 0;
        if (cancel >= 0 || n < 2)
            g_task_return_int(task, cancel >= 0 ? cancel : 0);
        else
            g_task_return_new_error(task, GTK_DIALOG_ERROR, GTK_DIALOG_ERROR_DISMISSED, "Dismissed by user");
    } else {
        g_task_return_int(task, id);
    }
    if (id != GTK_RESPONSE_DELETE_EVENT)
        gtk_window_destroy(GTK_WINDOW(w));
}
static void alert_cancelled(GCancellable *c, GtkWindow *w) {
    gtk_window_destroy(w);
}
static void alert_gone(GtkWidget *w, GTask *task) {
    if (!g_object_get_data(G_OBJECT(task), "kg-done")) {
        g_object_set_data(G_OBJECT(task), "kg-done", task);
        g_task_return_new_error(task, GTK_DIALOG_ERROR, GTK_DIALOG_ERROR_CANCELLED, "Cancelled by application");
    }
    g_object_unref(task);
}
void gtk_alert_dialog_choose(GtkAlertDialog *d, GtkWindow *parent, GCancellable *c, GAsyncReadyCallback f, gpointer data) {
    GtkWidget *w = message_new(parent, AD(d)->modal ? GTK_DIALOG_MODAL : 0, GTK_MESSAGE_INFO, GTK_BUTTONS_NONE);
    GTask *task = g_task_new(d, c, f, data);
    g_object_set(w, "text", AD(d)->message, "secondary-text", AD(d)->detail, NULL);
    int n = AD(d)->buttons ? g_strv_length(AD(d)->buttons) : 0;
    if (!n)
        gtk_dialog_add_button(GTK_DIALOG(w), "_Close", 0);
    for (int i = 0; i < n; i++) {
        gtk_dialog_add_button(GTK_DIALOG(w), AD(d)->buttons[i], i);
        if (i == AD(d)->default_button)
            gtk_dialog_set_default_response(GTK_DIALOG(w), i);
    }
    g_signal_connect(w, "response", G_CALLBACK(alert_done), task);
    g_signal_connect(w, "destroy", G_CALLBACK(alert_gone), task);
    if (c)
        g_signal_connect_object(c, "cancelled", G_CALLBACK(alert_cancelled), w, 0);
    gtk_window_present(GTK_WINDOW(w));
}
int gtk_alert_dialog_choose_finish(GtkAlertDialog *d, GAsyncResult *r, GError **error) {
    GError *e = NULL;
    int n = g_task_propagate_int(G_TASK(r), &e);
    if (!e)
        return n;
    g_propagate_error(error, e);
    return AD(d)->cancel_button >= 0 ? AD(d)->cancel_button : 0;
}
void gtk_alert_dialog_show(GtkAlertDialog *d, GtkWindow *parent) {
    gtk_alert_dialog_choose(d, parent, NULL, NULL, NULL);
}
GtkAlertDialog *gtk_alert_dialog_new(const char *format, ...) {
    FORMAT(text, format)
    GtkAlertDialog *d = g_object_new(GTK_TYPE_ALERT_DIALOG, "message", text, NULL);
    g_free(text);
    return d;
}

/* ---- Dialogs that give one thing back later ---- */

static gboolean ask_ends(GTask *task) {
    if (g_object_get_data(G_OBJECT(task), "kg-done"))
        return FALSE;
    g_object_set_data(G_OBJECT(task), "kg-done", task);
    return TRUE;
}
static void ask_done(GtkDialog *w, int id, GTask *task) {
    KgTake take = (KgTake) g_object_get_data(G_OBJECT(w), "kg-take");
    if (!ask_ends(task))
        return;
    if (id == GTK_RESPONSE_OK || id == GTK_RESPONSE_ACCEPT)
        take(GTK_WIDGET(w), task);
    else
        g_task_return_new_error(task, GTK_DIALOG_ERROR, GTK_DIALOG_ERROR_DISMISSED, "Dismissed by user");
    if (id != GTK_RESPONSE_DELETE_EVENT)
        gtk_window_destroy(GTK_WINDOW(w));
}
static void ask_gone(GtkWidget *w, GTask *task) {
    if (ask_ends(task))
        g_task_return_new_error(task, GTK_DIALOG_ERROR, GTK_DIALOG_ERROR_CANCELLED, "Cancelled by application");
    g_object_unref(task);
}
/* Shows a dialog. When it says OK, `take` gives the task what was chosen. */
void kg_ask(gpointer source, GtkWidget *w, GtkWindow *parent, gboolean modal, GCancellable *c, GAsyncReadyCallback f,
            gpointer data, KgTake take) {
    GTask *task = g_task_new(source, c, f, data);
    g_task_set_check_cancellable(task, FALSE);
    if (parent)
        gtk_window_set_transient_for(GTK_WINDOW(w), parent);
    gtk_window_set_modal(GTK_WINDOW(w), modal);
    g_object_set_data(G_OBJECT(w), "kg-take", take);
    g_signal_connect(w, "response", G_CALLBACK(ask_done), task);
    g_signal_connect(w, "destroy", G_CALLBACK(ask_gone), task);
    if (c)
        g_signal_connect_object(c, "cancelled", G_CALLBACK(alert_cancelled), w, 0);
    gtk_window_present(GTK_WINDOW(w));
}

/* ---- Opening things ---- */

static void uri_opened(GObject *o, GAsyncResult *r, gpointer data) {
    GError *e = NULL;
    if (g_app_info_launch_default_for_uri_finish(r, &e))
        g_task_return_boolean(data, TRUE);
    else
        g_task_return_error(data, e);
    g_object_unref(data);
}
static void open_uri(gpointer source, const char *uri, GCancellable *c, GAsyncReadyCallback f, gpointer data) {
    GTask *t = g_task_new(source, c, f, data);
    if (!uri || !g_uri_is_valid(uri, G_URI_FLAGS_NONE, NULL)) {
        g_task_return_new_error(t, G_IO_ERROR, G_IO_ERROR_INVALID_ARGUMENT, "Nothing to open");
        g_object_unref(t);
        return;
    }
    GdkAppLaunchContext *how = kg_display() ? gdk_display_get_app_launch_context(kg_display()) : NULL;
    g_app_info_launch_default_for_uri_async(uri, G_APP_LAUNCH_CONTEXT(how), c, uri_opened, t);
    g_clear_object(&how);
}
void gtk_uri_launcher_launch(GtkUriLauncher *l, GtkWindow *parent, GCancellable *c, GAsyncReadyCallback f, gpointer data) {
    open_uri(l, gtk_uri_launcher_get_uri(l), c, f, data);
}
gboolean gtk_uri_launcher_launch_finish(GtkUriLauncher *l, GAsyncResult *r, GError **error) {
    return g_task_propagate_boolean(G_TASK(r), error);
}
void gtk_file_launcher_launch(GtkFileLauncher *l, GtkWindow *parent, GCancellable *c, GAsyncReadyCallback f, gpointer data) {
    GFile *file = gtk_file_launcher_get_file(l);
    char *uri = file ? g_file_get_uri(file) : NULL;
    open_uri(l, uri, c, f, data);
    g_free(uri);
}
gboolean gtk_file_launcher_launch_finish(GtkFileLauncher *l, GAsyncResult *r, GError **error) {
    return g_task_propagate_boolean(G_TASK(r), error);
}
void gtk_file_launcher_open_containing_folder(GtkFileLauncher *l, GtkWindow *parent, GCancellable *c,
                                              GAsyncReadyCallback f, gpointer data) {
    GFile *file = gtk_file_launcher_get_file(l), *in = file ? g_file_get_parent(file) : NULL;
    char *uri = in ? g_file_get_uri(in) : NULL;
    open_uri(l, uri, c, f, data);
    g_free(uri);
    g_clear_object(&in);
}
gboolean gtk_file_launcher_open_containing_folder_finish(GtkFileLauncher *l, GAsyncResult *r, GError **error) {
    return g_task_propagate_boolean(G_TASK(r), error);
}
static void shown(GObject *o, GAsyncResult *r, gpointer data) {
    GError *e = NULL;
    if (!g_task_propagate_boolean(G_TASK(r), &e)) {
        g_warning("Can't open it: %s", e->message);
        g_error_free(e);
    }
}
void gtk_show_uri(GtkWindow *parent, const char *uri, guint32 time) {
    open_uri(parent, uri, NULL, shown, NULL);
}
void gtk_show_uri_full(GtkWindow *parent, const char *uri, guint32 time, GCancellable *c, GAsyncReadyCallback f,
                       gpointer data) {
    open_uri(parent, uri, c, f, data);
}
gboolean gtk_show_uri_full_finish(GtkWindow *parent, GAsyncResult *r, GError **error) {
    return g_task_propagate_boolean(G_TASK(r), error);
}

/* ---- GtkAboutDialog ---- */

#define AB(d) GTK_ABOUT_DIALOG_P(d)

static void about_text(GtkWidget *box, const char *text, const char *class, gboolean markup) {
    if (!text || !*text)
        return;
    GtkWidget *l = gtk_label_new(NULL);
    gtk_label_set_use_markup(GTK_LABEL(l), markup);
    gtk_label_set_label(GTK_LABEL(l), text);
    gtk_label_set_wrap(GTK_LABEL(l), TRUE);
    gtk_label_set_justify(GTK_LABEL(l), GTK_JUSTIFY_CENTER);
    gtk_label_set_max_width_chars(GTK_LABEL(l), 50);
    gtk_label_set_selectable(GTK_LABEL(l), TRUE);
    if (class)
        gtk_widget_add_css_class(l, class);
    gtk_box_append(GTK_BOX(box), l);
}
static void about_people(GtkWidget *box, const char *title, char **names) {
    if (!names || !*names)
        return;
    about_text(box, title, "heading", FALSE);
    char *all = g_strjoinv("\n", names);
    about_text(box, all, NULL, FALSE);
    g_free(all);
}
static void about_fill(GtkAboutDialog *d) {
    GtkAboutDialogFields *f = AB(d);
    GtkWidget *box = gtk_box_new(DOWN, 8), *scroll = gtk_scrolled_window_new();
    gtk_widget_set_margin_start(box, 24);
    gtk_widget_set_margin_end(box, 24);
    gtk_widget_set_margin_top(box, 18);
    gtk_widget_set_margin_bottom(box, 24);
    GtkWidget *logo = f->logo ? gtk_image_new_from_paintable(f->logo)
                              : f->logo_icon_name ? gtk_image_new_from_icon_name(f->logo_icon_name) : NULL;
    if (logo) {
        gtk_image_set_pixel_size(GTK_IMAGE(logo), 96);
        gtk_box_append(GTK_BOX(box), logo);
    }
    about_text(box, f->program_name ? f->program_name : g_get_application_name(), "title-1", FALSE);
    about_text(box, f->version, NULL, FALSE);
    about_text(box, f->comments, NULL, FALSE);
    if (f->website) {
        char *s = g_markup_printf_escaped("<a href=\"%s\">%s</a>", f->website, f->website_label ? f->website_label : f->website);
        about_text(box, s, NULL, TRUE);
        g_free(s);
    }
    about_text(box, f->copyright, "caption", FALSE);
    about_people(box, "Created by", f->authors);
    about_people(box, "Documented by", f->documenters);
    about_people(box, "Design by", f->artists);
    about_text(box, f->translator_credits, NULL, FALSE);
    about_text(box, f->license, "caption", FALSE);
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(scroll), GTK_POLICY_NEVER, GTK_POLICY_AUTOMATIC);
    gtk_scrolled_window_set_propagate_natural_height(GTK_SCROLLED_WINDOW(scroll), TRUE);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), box);
    gtk_window_set_child(GTK_WINDOW(d), scroll);
}
static void about_show(GtkWidget *w) {
    if (!W(w)->mapped)
        about_fill(GTK_ABOUT_DIALOG(w));
    GTK_WIDGET_CLASS(g_type_class_peek(GTK_TYPE_WINDOW))->show(w);
}
void gtk_about_dialog__class_init(GtkWindowClass *c) {
    GTK_WIDGET_CLASS(c)->show = about_show;
}
void gtk_about_dialog__init(GtkAboutDialog *d) {
    gtk_widget_add_css_class(GTK_WIDGET(d), "aboutdialog");
    gtk_window_set_title(GTK_WINDOW(d), "About");
    gtk_window_set_default_size(GTK_WINDOW(d), 460, 480);
}
void gtk_about_dialog_add_credit_section(GtkAboutDialog *d, const char *name, const char **people) {}
void gtk_show_about_dialog(GtkWindow *parent, const char *first, ...) {
    GtkWidget *w = gtk_about_dialog_new();
    va_list args;
    va_start(args, first);
    g_object_set_valist(G_OBJECT(w), first, args);
    va_end(args);
    if (parent) {
        gtk_window_set_transient_for(GTK_WINDOW(w), parent);
        gtk_window_set_modal(GTK_WINDOW(w), TRUE);
    }
    gtk_window_present(GTK_WINDOW(w));
}

G_GNUC_END_IGNORE_DEPRECATIONS
