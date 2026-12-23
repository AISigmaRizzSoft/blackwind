/* SPDX-License-Identifier: MIT */
#include <execinfo.h>
#include <stdio.h>
#include <stdlib.h>
/* Every stub ends up here. */
__attribute__((visibility("hidden"), noreturn)) void knight_missing(const char *name) {
    void *frames[8];
    fprintf(stderr, "libknight: not implemented: %s\ncalled from:\n", name);
    backtrace_symbols_fd(frames, backtrace(frames, 8), 2);
    _Exit(70);
}
