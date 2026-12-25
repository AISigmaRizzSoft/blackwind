// SPDX-License-Identifier: MIT
// Calls every function of libknight in ways that it has to refuse. check.sh makes sure that none is missing.
#include <math.h>
#include <pthread.h>

#define REFUSED(code, call) (call, refused(code, #call))

static void refused(int code, const char *call) {
    if (kn_error() != code || !*kn_error_text()) {
        fprintf(stderr, "knight.c: expected error %d from %s, but got %d: %s\n", code, call, kn_error(),
                kn_error_text());
        exit(1);
    }
}

static void *another_thread(void *node) {
    REFUSED(KN_ERR_THREAD, kn_set_text(*(KnNode *)node, "x"));
    REFUSED(KN_ERR_THREAD, kn_window("x"));
    REFUSED(KN_ERR_THREAD, kn_open(KN_VERSION, "x"));
    return 0;
}

static int from_callback(KnNode n, void *data) {
    REFUSED(KN_ERR_BUSY, kn_free(n));
    REFUSED(KN_ERR_BUSY, kn_open(KN_VERSION, "x"));
    ++*(int *)data;
    return 0;
}

// Without a session it can't open, but nothing breaks.
static void use_it_closed(void) {
    KnEvent e = {sizeof e};
    REFUSED(KN_ERR_VERSION, kn_open(KN_VERSION + 1, "x"));
    REFUSED(KN_ERR_VERSION, kn_open(0, NULL));
    REFUSED(KN_ERR_NULL, kn_open(KN_VERSION, NULL));
    REFUSED(KN_ERR_CLOSED, kn_node(KN_BOX, "x"));
    REFUSED(KN_ERR_CLOSED, kn_is_dark());
    REFUSED(KN_ERR_CLOSED, kn_copied());
    REFUSED(KN_ERR_CLOSED, kn_fd());
    REFUSED(KN_ERR_CLOSED, kn_timeout());
    REFUSED(KN_ERR_CLOSED, kn_flush());
    REFUSED(KN_ERR_CLOSED, kn_drag_icon(0, 0));
    REFUSED(KN_ERR_CLOSED, kn_drag_finish(0));
    REFUSED(KN_ERR_CLOSED, kn_next(&e));
}

static void use_it_wrong(void) {
    const char *bad = "bad \xff text", *formats[] = {"text/plain", NULL};
    char small[4] = {1, 1, 1, 1};
    float f, four[4];
    int i, calls = 0;
    uint32_t color, pixel = 0;
    KnNode box = kn_node(KN_BOX, "box"), text = kn_node(KN_TEXT, "text"), entry = kn_node(KN_ENTRY, "entry");
    KnNode in = kn_node(KN_BOX, "box"), gone = kn_node(KN_BOX, "box"), never = 0x1234567800000001;
    int window = kn_window("wrong"), icon = kn_drag_icon(0, 0), nowhere = 9999;
    check(box && text && entry && in && gone && window && icon && !kn_error(), "can't make things to misuse");
    check(!kn_insert(box, in, -1) && !kn_free(gone), "can't use widgets rightly");
    check(!kn_free(0) && !kn_close(0) && !kn_focus_entry(0), "0 isn't fine");

    // Widgets
    REFUSED(KN_ERR_VALUE, kn_node(3, "x"));
    REFUSED(KN_ERR_VALUE, kn_node(-1, "x"));
    REFUSED(KN_ERR_NULL, kn_node(KN_BOX, NULL));
    REFUSED(KN_ERR_TEXT, kn_node(KN_BOX, bad));
    REFUSED(KN_ERR_NODE, kn_free(gone));
    REFUSED(KN_ERR_NODE, kn_free(never));
    REFUSED(KN_ERR_NODE, kn_insert(box, gone, 0));
    REFUSED(KN_ERR_NODE, kn_insert(0, box, 0));
    REFUSED(KN_ERR_VALUE, kn_insert(box, text, -2));
    REFUSED(KN_ERR_VALUE, kn_insert(box, box, 0));
    REFUSED(KN_ERR_VALUE, kn_insert(in, box, 0));
    REFUSED(KN_ERR_NODE, kn_detach(gone));
    REFUSED(KN_ERR_NULL, kn_set_name(box, NULL));
    REFUSED(KN_ERR_TEXT, kn_set_id(box, bad));
    REFUSED(KN_ERR_NODE, kn_set_class(gone, "x", 1));
    REFUSED(KN_ERR_VALUE, kn_set_states(box, 1 << 10));
    REFUSED(KN_ERR_NODE, kn_set_visible(gone, 1));
    REFUSED(KN_ERR_VALUE, kn_set_opacity(box, NAN));
    REFUSED(KN_ERR_NODE, kn_set_clip(gone, 1));
    REFUSED(KN_ERR_VALUE, kn_put(box, 0, 0, INFINITY, 1));
    REFUSED(KN_ERR_VALUE, kn_put(box, 1e300, 0, 1, 1));
    REFUSED(KN_ERR_VALUE, kn_at(box, NAN, 0, 0, 0));
    REFUSED(KN_ERR_NODE, kn_at(gone, 0, 0, 0, 0));
    kn_put(box, 0, 0, 10, 10);
    kn_at(box, 5, 5, from_callback, &calls);
    check(calls > 0, "nobody asked what to skip");

    // Styles and pictures
    KnStyle style = {0};
    REFUSED(KN_ERR_SIZE, kn_style(box, &style));
    style.size = sizeof style + 4;
    REFUSED(KN_ERR_SIZE, kn_style(box, &style));
    REFUSED(KN_ERR_NULL, kn_style(box, NULL));
    style.size = sizeof style;
    REFUSED(KN_ERR_NODE, kn_style(gone, &style));
    REFUSED(KN_ERR_VALUE, kn_set_css(-1, "", 0, 0));
    REFUSED(KN_ERR_VALUE, kn_set_css(1 << 16, "", 0, 0));
    REFUSED(KN_ERR_TEXT, kn_set_css(9, bad, 0, 0));
    REFUSED(KN_ERR_NULL, kn_color("x", NULL));
    REFUSED(KN_ERR_NULL, kn_color(NULL, &color));
    check(!kn_color("no-such-color", &color) && !kn_error(), "a color that isn't there is an error");
    KnPicture one = {sizeof one, 0, 0, 1, 1, &pixel}, p = one;
    REFUSED(KN_ERR_NULL, (p.pixels = NULL, kn_set_pictures(box, &p, 1, 0, 0)));
    REFUSED(KN_ERR_VALUE, (p = one, p.width = -1, kn_set_pictures(box, &p, 1, 0, 0)));
    REFUSED(KN_ERR_VALUE, (p = one, p.width = p.height = 1 << 20, kn_set_pictures(box, &p, 1, 0, 0)));
    REFUSED(KN_ERR_SIZE, (p = one, p.size = 0, kn_set_pictures(box, 0, 0, &p, 1)));
    REFUSED(KN_ERR_SIZE, kn_set_pictures(box, (KnPicture[]){one, {0}}, 2, 0, 0));
    REFUSED(KN_ERR_VALUE, kn_set_pictures(box, &one, -1, 0, 0));
    REFUSED(KN_ERR_NULL, kn_set_pictures(box, NULL, 1, 0, 0));
    REFUSED(KN_ERR_NULL, kn_set_picture_source(NULL, 0));
    REFUSED(KN_ERR_VALUE, kn_paint(box, 0, &one));
    REFUSED(KN_ERR_VALUE, kn_paint(box, NAN, &one));
    REFUSED(KN_ERR_NULL, kn_paint(box, 1, NULL));
    REFUSED(KN_ERR_NODE, kn_set_elsewhere(gone, 1));

    // Text
    KnLines lines = {sizeof lines}, l;
    KnSpan span = {sizeof span, .end = 1, .weight = -1, .italic = -1}, s;
    REFUSED(KN_ERR_KIND, kn_set_text(box, "x"));
    REFUSED(KN_ERR_TEXT, kn_set_text(text, bad));
    REFUSED(KN_ERR_VALUE, (l = lines, l.cut = 4, kn_set_lines(text, &l)));
    REFUSED(KN_ERR_VALUE, (l = lines, l.most = -1, kn_set_lines(text, &l)));
    REFUSED(KN_ERR_VALUE, (l = lines, l.x = NAN, kn_set_lines(text, &l)));
    REFUSED(KN_ERR_SIZE, (l = lines, l.size = 1, kn_set_lines(text, &l)));
    REFUSED(KN_ERR_KIND, kn_set_lines(entry, &lines));
    REFUSED(KN_ERR_NULL, kn_set_lines(text, NULL));
    REFUSED(KN_ERR_VALUE, (s = span, s.start = 2, kn_set_spans(text, &s, 1)));
    REFUSED(KN_ERR_VALUE, (s = span, s.start = -1, kn_set_spans(text, &s, 1)));
    REFUSED(KN_ERR_VALUE, (s = span, s.underline = 5, kn_set_spans(text, &s, 1)));
    REFUSED(KN_ERR_VALUE, (s = span, s.weight = 70000, kn_set_spans(text, &s, 1)));
    REFUSED(KN_ERR_VALUE, (s = span, s.scale = NAN, kn_set_spans(text, &s, 1)));
    REFUSED(KN_ERR_TEXT, (s = span, s.family = bad, kn_set_spans(text, &s, 1)));
    REFUSED(KN_ERR_SIZE, (s = span, s.size = 0, kn_set_spans(text, &s, 1)));
    REFUSED(KN_ERR_NULL, kn_set_spans(text, NULL, 1));
    REFUSED(KN_ERR_KIND, kn_text_widths(box, &f, &f));
    REFUSED(KN_ERR_VALUE, kn_text_size(text, NAN, &f, &f, &f));
    REFUSED(KN_ERR_NULL, kn_width_of(text, NULL));
    REFUSED(KN_ERR_NODE, kn_line(gone, &f, &f));
    REFUSED(KN_ERR_VALUE, kn_text_at(text, 0, -INFINITY));

    // Entries
    REFUSED(KN_ERR_KIND, kn_focus_entry(text));
    REFUSED(KN_ERR_NODE, kn_focus_entry(gone));
    REFUSED(KN_ERR_VALUE, kn_entry_key(entry, 15, 0));
    REFUSED(KN_ERR_VALUE, kn_entry_key(entry, -1, 0));
    REFUSED(KN_ERR_VALUE, kn_entry_key(entry, KN_KEY_LETTER + 0xd800, 0));
    REFUSED(KN_ERR_VALUE, kn_entry_key(entry, KN_KEY_END, 1 << 8));
    check(kn_entry_key(entry, KN_KEY_OTHER, 0) == -1 && !kn_error(), "another key is an error");
    REFUSED(KN_ERR_KIND, kn_entry_type(box, "x"));
    REFUSED(KN_ERR_TEXT, kn_entry_type(entry, bad));
    REFUSED(KN_ERR_NODE, kn_text(gone));
    REFUSED(KN_ERR_VALUE, kn_entry_at(entry, NAN));
    REFUSED(KN_ERR_VALUE, kn_select(entry, -2, 0));
    REFUSED(KN_ERR_KIND, kn_selection(text, &i, &i));
    REFUSED(KN_ERR_NULL, kn_set_placeholder(entry, NULL));
    REFUSED(KN_ERR_VALUE, kn_set_hidden(entry, "ab"));
    REFUSED(KN_ERR_VALUE, kn_set_hidden(entry, ""));
    REFUSED(KN_ERR_KIND, kn_entry_width(text));
    REFUSED(KN_ERR_KIND, kn_caret(box, four));
    REFUSED(KN_ERR_NULL, kn_caret(entry, NULL));

    // Windows
    KnPlace place = {sizeof place, 0, 0, 1, 1}, q;
    REFUSED(KN_ERR_TEXT, kn_window(bad));
    REFUSED(KN_ERR_WINDOW, kn_popup(nowhere, &place, 10, 10));
    REFUSED(KN_ERR_KIND, kn_popup(icon, &place, 10, 10));
    REFUSED(KN_ERR_VALUE, kn_popup(window, &place, 0, 10));
    REFUSED(KN_ERR_VALUE, (q = place, q.anchor = 16, kn_popup(window, &q, 10, 10)));
    REFUSED(KN_ERR_SIZE, (q = place, q.size = 4, kn_popup(window, &q, 10, 10)));
    REFUSED(KN_ERR_NULL, kn_popup(window, NULL, 10, 10));
    REFUSED(KN_ERR_KIND, kn_popup_move(window, &place, 10, 10));
    REFUSED(KN_ERR_WINDOW, kn_close(nowhere));
    REFUSED(KN_ERR_NULL, kn_set_title(window, NULL));
    REFUSED(KN_ERR_WINDOW, kn_set_parent(window, nowhere));
    REFUSED(KN_ERR_VALUE, kn_set_parent(window, window));
    REFUSED(KN_ERR_VALUE, kn_set_limits(window, -1, 0, 0, 0));
    REFUSED(KN_ERR_VALUE, kn_set_limits(window, 100, 0, 50, 0));
    REFUSED(KN_ERR_VALUE, kn_set_state(window, KN_MAXIMIZED | KN_FULLSCREEN, 1));
    REFUSED(KN_ERR_KIND, kn_minimize(icon));
    REFUSED(KN_ERR_WINDOW, kn_start_move(-1));
    REFUSED(KN_ERR_VALUE, kn_start_resize(window, 0));
    REFUSED(KN_ERR_VALUE, kn_start_resize(window, KN_TOP | KN_BOTTOM));
    REFUSED(KN_ERR_VALUE, kn_draw(window, box, 0, 10));
    REFUSED(KN_ERR_VALUE, kn_draw(window, box, 1 << 20, 1 << 20));
    REFUSED(KN_ERR_NODE, kn_draw(window, gone, 10, 10));
    REFUSED(KN_ERR_WINDOW, kn_draw(nowhere, box, 10, 10));
    REFUSED(KN_ERR_WINDOW, kn_want_frame(nowhere));
    REFUSED(KN_ERR_NULL, kn_set_cursor(NULL));

    // Events, the clipboard and dragging
    KnEvent e = {0};
    KnScreen screens[2] = {{sizeof *screens}, {sizeof *screens}};
    REFUSED(KN_ERR_SIZE, kn_next(&e));
    REFUSED(KN_ERR_NULL, kn_next(NULL));
    REFUSED(KN_ERR_VALUE, kn_screens(screens, -1));
    REFUSED(KN_ERR_NULL, kn_screens(NULL, 1));
    REFUSED(KN_ERR_SIZE, (screens[0].size = 0, kn_screens(screens, 1)));
    REFUSED(KN_ERR_NULL, kn_copy(formats, 2));
    REFUSED(KN_ERR_VALUE, kn_copy(formats, -1));
    REFUSED(KN_ERR_NULL, kn_formats(NULL, 1));
    REFUSED(KN_ERR_VALUE, kn_formats(small, -4));
    REFUSED(KN_ERR_NULL, kn_paste(NULL));
    REFUSED(KN_ERR_KIND, kn_set_hotspot(window, 0, 0));
    REFUSED(KN_ERR_KIND, kn_drag(window, window, formats, 1, KN_DRAG_COPY));
    REFUSED(KN_ERR_VALUE, kn_drag(window, icon, formats, 1, 8));
    REFUSED(KN_ERR_VALUE, kn_drag_formats(small, -1));
    REFUSED(KN_ERR_TEXT, kn_drag_read(bad));
    REFUSED(KN_ERR_VALUE, kn_drag_answer(NULL, 1 << 4, 0));
    check(small[0] == 1 && small[3] == 1, "wrote where it shouldn't");

    pthread_t t;
    pthread_create(&t, 0, another_thread, &text);
    pthread_join(t, 0);

    // It all still works.
    check(!kn_set_text(text, "fine") && !strcmp(kn_text(text), "fine") && !kn_error(), "it doesn't work anymore");
    check(!kn_close(window) && !kn_close(icon) && !kn_free(box) && !kn_free(text) && !kn_free(entry), "can't clean up");
}
