/* SPDX-License-Identifier: MIT */
/* An ordinary GTK4 app. Knows nothing about BlackWind. */
#include <gtk/gtk.h>

/* Subclassing puts GTK's struct sizes and class slots into this binary. */
typedef struct { GtkApplicationWindow parent; GtkWidget *label; int clicks; } CounterWindow;
typedef struct { GtkApplicationWindowClass parent; } CounterWindowClass;
G_DEFINE_TYPE(CounterWindow, counter_window, GTK_TYPE_APPLICATION_WINDOW)

static void clicked(GtkButton *button, gpointer data) {
    CounterWindow *w = data;
    char *text = g_strdup_printf("Clicked %d times", ++w->clicks);
    gtk_label_set_text(GTK_LABEL(w->label), text);
    g_free(text);
    g_print("clicked %d\n", w->clicks);
}

static gboolean close_request(GtkWindow *w) {
    g_print("closing\n");
    return GTK_WINDOW_CLASS(counter_window_parent_class)->close_request(w);
}

static void counter_window_class_init(CounterWindowClass *c) {
    GTK_WINDOW_CLASS(c)->close_request = close_request;
}

static void counter_window_init(CounterWindow *w) {
    GtkWidget *box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 12);
    gtk_widget_set_margin_start(box, 24);
    gtk_widget_set_margin_end(box, 24);
    gtk_widget_set_margin_top(box, 24);
    gtk_widget_set_margin_bottom(box, 24);
    w->label = gtk_label_new("Clicked 0 times");
    GtkWidget *button = gtk_button_new_with_label("Click me");
    gtk_widget_set_size_request(button, 200, -1);
    g_signal_connect(button, "clicked", G_CALLBACK(clicked), w);
    gtk_box_append(GTK_BOX(box), w->label);
    gtk_box_append(GTK_BOX(box), button);
    gtk_window_set_child(GTK_WINDOW(w), box);
}

static void activate(GApplication *app) {
    GtkWindow *w = g_object_new(counter_window_get_type(), "application", app, "title", "Counter", NULL);
    gtk_window_present(w);
}

int main(int argc, char **argv) {
    GtkApplication *app = gtk_application_new("org.example.Counter", G_APPLICATION_NON_UNIQUE);
    g_signal_connect(app, "activate", G_CALLBACK(activate), NULL);
    int status = g_application_run(G_APPLICATION(app), argc, argv);
    g_object_unref(app);
    return status;
}
