/* SPDX-License-Identifier: MIT */
/* Calls everything in bw32.h with a connection that isn't one. Nothing may crash, and each says no. */
#include "bw32.h"
#include <stdio.h>
#include <string.h>

static int failed;
#define NO(what, expected) \
    do \
    { \
        long long got = (long long)(what); \
        if (got != (expected)) failed = printf("%s returned %lld\n", #what, got); \
    } while (0)

int main(void)
{
    char not_a_connection[256] = {0};
    const struct bw32_client *all[] = {NULL, (void *)not_a_connection, (void *)1};
    struct bw32_state state = {.size = sizeof state};
    struct bw32_notice notice = {.size = sizeof notice};
    struct bw32_rect rect = {0};
    uint32_t pixel = 0, info[4];
    uint16_t text[4];
    unsigned i;

    NO(!bw32_connect(BW32_VERSION + 1, "x", 0, "x"), 1);
    NO(!bw32_connect(BW32_VERSION, NULL, 0, "x"), 1);
    NO(!bw32_connect(BW32_VERSION, "x", 0, "\xff"), 1);
    for (i = 0; i < 3; i++)
    {
        const struct bw32_client *c = all[i];
        NO(bw32_session(c), 0);
        NO(bw32_fd(c), -1);
        NO(bw32_next(c, &notice, 0), -1);
        NO(bw32_window(c, 1, &state), -1);
        NO(bw32_window(c, 1, NULL), -1);
        state.size--;
        NO(bw32_window(c, 1, &state), -1);
        state.size++;
        NO(bw32_destroy(c, 1), -1);
        NO(bw32_title(c, 1, "x"), -1);
        NO(bw32_shape(c, 1, &rect, 1), -1);
        NO(bw32_layered(c, 1, 0, -1, 0), -1);
        NO(bw32_show(c, 1, &pixel, 1, 1, rect), -1);
        NO(bw32_show(c, 1, &pixel, UINT32_MAX, UINT32_MAX, rect), -1);
        NO(bw32_stack(c, 1, 0), -1);
        NO(bw32_foreground(c, 1), -1);
        NO(bw32_drag(c, 1, 0), -1);
        NO(bw32_pointer(c, 0), -1);
        NO(bw32_pointer_image(c, &pixel, 1, 1, 0, 0), -1);
        NO(bw32_icon(c, 1, &pixel, 1, 1), -1);
        NO(bw32_icon(c, 1, &pixel, UINT32_MAX, UINT32_MAX), -1);
        NO(bw32_icon(c, 1, NULL, 0, 0), -1);
        NO(bw32_mode(c, 0, 0), -1);
        NO(bw32_keep_clipboard(c), -1);
        NO(bw32_copied(c, "x"), -1);
        NO(bw32_paste(c, "x", 9999), -1);
        NO(bw32_type(c, 65, 0, 0, text, 4), -2);
        NO(bw32_key_info(c, 0, 65, info), 0);
        NO(bw32_key_for(c, 'a'), -1);
    }
    return failed != 0;
}
