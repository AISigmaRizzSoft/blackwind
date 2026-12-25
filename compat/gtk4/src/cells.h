/* SPDX-License-Identifier: LGPL-2.1-or-later */
#pragma once
#include "internal.h"

#define ACROSS GTK_ORIENTATION_HORIZONTAL
#define DOWN GTK_ORIENTATION_VERTICAL

/* cells.c */
void kg_area_func(GtkCellArea *, GtkCellRenderer *, GtkCellLayoutDataFunc, gpointer, GDestroyNotify, gpointer layout);
gboolean kg_area_click(GtkCellArea *, GtkCellAreaContext *, GtkWidget *, GdkEvent *, double x, double y,
                       const GdkRectangle *, GtkCellRendererState);
/* combo.c */
void kg_combo_cells(GtkComboBox *); /* they are others now */
/* treemodel.c */
gboolean kg_path_inserted(GtkTreePath *, const GtkTreePath *);
gboolean kg_path_deleted(GtkTreePath *, const GtkTreePath *);
gboolean kg_path_reordered(GtkTreePath *, const GtkTreePath *up, const int *order, int n);
void kg_completion_entry(GtkEntryCompletion *, GtkWidget *entry);
void kg_tree_sort_by(GtkTreeView *, GtkTreeSortable *); /* headers sort this, not the model that is shown */
