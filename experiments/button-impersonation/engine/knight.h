/* SPDX-License-Identifier: MIT */
/* Toolkit-neutral engine API. Single-threaded. */
#pragma once
#ifdef __cplusplus
extern "C" {
#endif
typedef struct KnNode KnNode;
typedef struct KnWindow KnWindow;
enum { KN_BOX, KN_LABEL, KN_BUTTON };
enum { KN_CLICK = 1, KN_CLOSE = 2 };
typedef struct { int type; void *owner; } KnEvent;

KnNode *kn_node_new(int kind, void *owner);
void kn_node_free(KnNode *);
void kn_append(KnNode *parent, KnNode *child); /* boxes stack vertically */
void kn_set_text(KnNode *, const char *utf8);
void kn_set_spacing(KnNode *, int);
void kn_set_margins(KnNode *, int left, int top, int right, int bottom);
void kn_set_min_size(KnNode *, int w, int h);
void kn_measure(KnNode *, int *w, int *h);

KnWindow *kn_window_new(KnNode *root, const char *title); /* 0 if no display */
void kn_window_free(KnWindow *);
int kn_fd(void);
int kn_next_event(KnEvent *);
int kn_update(void); /* lay out and draw if anything changed; 1 if it drew */
#ifdef __cplusplus
}
#endif
