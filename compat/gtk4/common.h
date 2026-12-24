/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* For every file of the GTK libraries. */
#pragma once
#include <gtk/gtk.h>
#include <gtk/gtkunixprint.h>
#include <graphene-gobject.h>

/* What generate.py looks for, if someone defined it. */
#define HOOK __attribute__((weak))
#define WEAK __attribute__((weak))

/* Signals that stop at the first handler that says it did something. */
gboolean gtk_true_handled(GSignalInvocationHint *, GValue *, const GValue *, gpointer);

/* For a class with a property for a widget in it. */
void kg_child_changed(GtkWidget *self, GtkWidget *old, GtkWidget *now);

/* A property that a widget has from the text in it: one of these is NULL. */
void kg_editable_property(GObject *, const char *name, GValue *get, const GValue *set);

#include "fields.h"
#include "gdk-fields.h"
#include "gsk-fields.h"
#include "gtk-fields.h"
