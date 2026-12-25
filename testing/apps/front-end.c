// SPDX-License-Identifier: MIT
// A GTK 4 app for front-end.yaml. Its button ends it: well if the front end of
// libknight is used and the window has the size it should have by then. The first
// click only makes it hang for a while.
#include <dlfcn.h>
#include <gtk/gtk.h>
#include <stdlib.h>

static void clicked(GtkButton *button, gpointer window) {
    static gboolean again;
    if (!again) {
        again = TRUE;
        g_usleep(3 * G_USEC_PER_SEC);
        return;
    }
    // Without the border of the theme.
    int width = gtk_widget_get_width(window), height = gtk_widget_get_height(window);
    g_print("clicked at a size of %dx%d\n", width, height);
    exit(width == 474 && height == 344 ? 0 : 1);
}

static void activate(GtkApplication *app, gpointer data) {
    GtkWidget *window = gtk_application_window_new(app), *button = gtk_button_new_with_label("Click");
    gtk_window_set_title(GTK_WINDOW(window), "Front end");
    gtk_window_set_titlebar(GTK_WINDOW(window), gtk_header_bar_new());
    gtk_window_set_default_size(GTK_WINDOW(window), 400, 300);
    gtk_window_set_child(GTK_WINDOW(window), button);
    g_signal_connect(button, "clicked", G_CALLBACK(clicked), window);
    gtk_window_present(GTK_WINDOW(window));
}

int main(int argc, char **argv) {
    if (!dlsym(RTLD_DEFAULT, "kg_route")) {
        g_printerr("this is GTK's own library\n");
        return 2;
    }
    GtkApplication *app = gtk_application_new("org.blackwind.FrontEnd", G_APPLICATION_NON_UNIQUE);
    g_signal_connect(app, "activate", G_CALLBACK(activate), NULL);
    return g_application_run(G_APPLICATION(app), argc, argv);
}
