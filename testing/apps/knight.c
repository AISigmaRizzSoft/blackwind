// SPDX-License-Identifier: MIT
// Uses all of libknight the way a toolkit would. Prints what doesn't work.
#include "../../knight/layers/c/knight.h"
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static KnNode top, title, text, entry, secret, box, menu, item;
static int window, popup, width = 420, height = 260, dirty, shown;

static void check(int good, const char *what) {
    if (!good) {
        fprintf(stderr, "knight.c: %s\n", what);
        exit(1);
    }
}

#include "knight-wrong.h"

static void problem(int line, const char *what, void *data) {
    check(line == 4 && *what, "a problem in the style sheet has the wrong line");
    ++*(int *)data;
}

static int skip(KnNode n, void *data) { return n == *(KnNode *)data; }

static void lay_out(void) {
    float w, h, base, y = 8;
    KnNode all[] = {title, text, entry, secret};
    for (int i = 0; i < 4; i++) {
        KnStyle s = {sizeof s};
        kn_style(all[i], &s);
        float side = s.padding[1] + s.padding[3] + s.border[1] + s.border[3];
        if (i < 2)
            kn_text_size(all[i], width - 32 - side, &w, &h, &base);
        else
            kn_line(all[i], &h, &base);
        h += s.padding[0] + s.padding[2] + s.border[0] + s.border[2];
        if (h < s.min_height)
            h = s.min_height;
        kn_put(all[i], 16, y, width - 32, h);
        y += h + 8;
    }
    kn_put(box, 16, y, 60, 40);
}

static void draw(void) {
    if (shown && dirty) {
        lay_out();
        dirty = !kn_draw(window, top, width, height);
    }
}

static void paste(void) {
    char data[256];
    int fd = kn_paste("text/plain;charset=utf-8"), n = 0, r;
    check(fd >= 0, "nothing to paste");
    kn_flush();
    // Ours, so we have to answer.
    for (;;) {
        KnEvent e = {sizeof e};
        while (kn_next(&e))
            if (e.kind == KN_SEND) {
                check(!strcmp(e.text, "text/plain;charset=utf-8"), "it wants another format");
                check(write(e.fd, "Pasted ", 7) == 7, "can't write");
                close(e.fd);
            }
        kn_flush();
        if ((r = read(fd, data + n, sizeof data - n - 1)) == 0)
            break;
        if (r > 0)
            n += r;
        else
            poll(&(struct pollfd){.fd = fd, .events = POLLIN}, 1, 10);
    }
    close(fd);
    data[n] = 0;
    kn_entry_type(entry, data);
}

static void key(const KnEvent *e) {
    if (e->key == KN_KEY_ESCAPE)
        exit(0);
    int wants = kn_entry_key(entry, e->key, e->modifiers);
    if (wants < 0 && *e->text)
        wants = kn_entry_type(entry, e->text);
    if (wants > 0 && wants & KN_COPY) {
        const char *format = "text/plain;charset=utf-8";
        check(!strcmp(kn_copied(), "typed"), "copied something else");
        kn_copy(&format, 1);
    }
    if (wants > 0 && wants & KN_PASTE)
        paste();
    if (wants > 0 && wants & KN_SUBMITTED)
        kn_set_spans(text, 0, 0), kn_set_text(text, kn_text(entry));
}

static void press(const KnEvent *e) {
    if (popup) {
        if (e->window == popup)
            kn_set_text(text, "Chosen from the menu.");
        kn_close(popup);
        popup = 0;
    } else if (e->button == 3) {
        KnPlace p = {sizeof p, e->x, e->y, 1, 1, KN_BOTTOM | KN_RIGHT, KN_BOTTOM | KN_RIGHT, 0, 0, 1, 1, 1};
        popup = kn_popup(window, &p, 160, 40);
        check(popup, "no popup");
    } else if (kn_at(top, e->x, e->y, 0, 0) == entry) {
        int at = kn_entry_at(entry, e->x);
        kn_select(entry, at, at);
    } else if (kn_at(top, e->x, e->y, 0, 0) == title) {
        kn_start_move(window);
    }
}

int main(void) {
    use_it_closed();
    if (kn_open(KN_VERSION, "knight-test"))
        return 1;
    use_it_wrong();
    int problems = 0;
    kn_set_css(1, "text.fancy { color: #ff8800 }\n.title { font-weight: bold; padding: 6px }\n"
               "box { background: #4040a0; border-radius: 6px }\nbox { color: }\n"
               "popover { background: #303050; color: white; border-radius: 8px }",
               problem, &problems);
    check(problems == 1, "the broken style isn't a problem");

    top = kn_node(KN_BOX, "window");
    title = kn_node(KN_TEXT, "text");
    text = kn_node(KN_TEXT, "text");
    entry = kn_node(KN_ENTRY, "entry");
    secret = kn_node(KN_ENTRY, "entry");
    box = kn_node(KN_BOX, "box");
    kn_insert(top, text, -1);
    kn_insert(top, title, 0);
    kn_insert(top, entry, -1);
    kn_insert(top, secret, -1);
    kn_insert(top, box, -1);
    kn_insert(box, top, -1); // Makes no sense and does nothing.
    kn_set_class(title, "title", 1);
    kn_set_text(title, "libknight");
    kn_set_lines(title, &(KnLines){sizeof(KnLines), .x = 0.5});
    const char *words = "Text with bold and orange words, that is long enough to go on in another line.";
    kn_set_text(text, words);
    kn_set_lines(text, &(KnLines){sizeof(KnLines), .wrap = 1});
    KnSpan spans[] = {{sizeof(KnSpan), .start = 10, .end = 14, .weight = 700, .italic = -1, .underline = KN_LINE_DOUBLE},
                      {sizeof(KnSpan), .start = 19, .end = 25, .weight = -1, .italic = 1, .scale = 1.2, .color = 0xffff8800},
                      {sizeof(KnSpan), .start = 26, .end = 31, .weight = -1, .italic = -1, .rise = 0.3, .underline = KN_LINE_WAVE}};
    kn_set_spans(text, spans, 3);
    kn_set_placeholder(entry, "Type here");
    kn_set_hidden(secret, "•");
    kn_entry_type(secret, "secret");
    kn_focus_entry(entry);
    uint32_t pixels[24 * 24];
    for (int i = 0; i < 24 * 24; i++)
        pixels[i] = (i / 24 + i % 24) / 4 % 2 ? 0xffffffff : 0x80800000;
    kn_set_pictures(box, 0, 0, &(KnPicture){sizeof(KnPicture), 18, 8, 24, 24, pixels}, 1);
    kn_set_opacity(box, 0.8);

    menu = kn_node(KN_BOX, "popover");
    item = kn_node(KN_TEXT, "text");
    kn_set_text(item, "Menu item");
    kn_insert(menu, item, 0);
    kn_put(item, 12, 10, 136, 20);

    // Gone things are no problem.
    KnNode old = kn_node(KN_BOX, "old");
    kn_free(old);
    kn_put(old, 0, 0, 1, 1);
    kn_free(old);
    float a, b;
    kn_text_widths(text, &a, &b);
    check(a > 20 && b > 3 * a, "the widths make no sense");

    window = kn_window("Knight");
    kn_set_limits(window, 300, 200, 0, 0);
    dirty = 1;
    for (;;) {
        KnEvent e = {sizeof e};
        kn_flush();
        poll(&(struct pollfd){.fd = kn_fd(), .events = POLLIN}, 1, kn_timeout());
        while (kn_next(&e)) {
            switch (e.kind) {
            case KN_CONFIGURE:
                if (e.width)
                    width = e.width, height = e.height;
                shown = 1;
                kn_put(top, 0, 0, width, height);
                break;
            case KN_PLACED:
                kn_put(menu, 0, 0, e.width, e.height);
                kn_draw(e.window, menu, e.width, e.height);
                break;
            case KN_POINTER:
                if (e.window == window) {
                    KnNode over = kn_at(top, e.x, e.y, 0, 0);
                    check(kn_at(top, e.x, e.y, skip, &over) != over, "found what had to be skipped");
                    kn_set_cursor(over == entry ? "text" : over == box ? "pointer" : "default");
                    kn_set_states(box, over == box ? KN_HOVER : 0);
                }
                break;
            case KN_BUTTON:
                if (e.down)
                    press(&e);
                break;
            case KN_KEY:
                if (e.down)
                    key(&e);
                break;
            case KN_CLIPBOARD:
                if (kn_formats(0, 0) > 0)
                    kn_set_text(title, "copied");
                break;
            case KN_CLOSED:
                if (e.window == window)
                    return 0;
                kn_close(popup);
                popup = 0;
                break;
            case KN_GONE:
                return 0;
            }
            dirty = 1;
        }
        draw();
    }
}
