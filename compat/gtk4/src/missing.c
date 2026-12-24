/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* What is said when an app calls something that isn't here yet. */
#include "internal.h"

long kg_missing(const char *name) {
    static GHashTable *said;
    if (!said)
        said = g_hash_table_new(g_str_hash, g_str_equal);
    if (g_hash_table_add(said, (gpointer) name))
        fprintf(stderr, "gtk: %s isn't there yet\n", name);
    return 0;
}

/* Signals that return whether someone took care of it stop at the first who did. */
gboolean gtk_true_handled(GSignalInvocationHint *hint, GValue *sum, const GValue *one, gpointer data) {
    gboolean handled = g_value_get_boolean(one);
    g_value_set_boolean(sum, handled);
    return !handled;
}
