// SPDX-License-Identifier: MIT
//! For toolkits that have their own idea of layout and input, like the ones that
//! stand in for GTK and Qt.
//!
//! They make trees of widgets that aren't in the window, any number of them, and
//! call the functions here instead of [`Ui::layout`], [`Ui::paint`] and
//! [`Ui::event`]. The engine still does styles, text, drawing and editing.
use crate::css::States;
use crate::input::{Action, Key, Modifiers};
use crate::style::Style;
use crate::text;
use crate::tree::{Id, Image, Kind, Rect, Ui};
use cosmic_text::Cursor;
use std::ops::Range;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Underline {
    #[default]
    No,
    Single,
    Double,
    /// Below everything that hangs down
    Low,
    /// What a spelling error has
    Wave,
}

/// How a part of a text differs from the rest.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Span {
    /// In bytes.
    pub range: Range<usize>,
    pub weight: Option<u16>,
    pub italic: Option<bool>,
    /// Fonts to use, best first.
    pub family: Vec<String>,
    pub underline: Underline,
    /// 0xAARRGGBB, not premultiplied. The same as the letters if there is none.
    pub underline_color: Option<u32>,
    pub strike: bool,
    pub overline: bool,
    /// How much higher it is than the rest, compared to the font size.
    pub rise: f32,
    /// Room between letters, compared to the font size.
    pub spacing: f32,
    /// How high its lines are, compared to usual.
    pub high: Option<f32>,
    /// Compared to the rest.
    pub scale: Option<f32>,
    /// 0xAARRGGBB, not premultiplied.
    pub color: Option<u32>,
    /// What is behind it, in the same way.
    pub background: Option<u32>,
}

/// What to leave out of a text that doesn't fit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Cut {
    #[default]
    Nothing,
    Start,
    Middle,
    End,
}

/// How a text is laid out.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Lines {
    pub wrap: bool,
    /// Break words too, if one doesn't fit.
    pub anywhere: bool,
    pub cut: Cut,
    /// The most lines to show, 0 if any number.
    pub most: usize,
    /// Where lines go if there is more room, from 0 to 1, across and down.
    pub at: (f32, f32),
    /// Where a line goes next to a longer one, from 0 to 1.
    pub justify: f32,
}

impl Lines {
    /// How far from the left a line of a text is.
    pub(crate) fn left(&self, room: f32, text: f32, line: f32) -> f32 {
        ((room - text).max(0.0) * self.at.0).round() + ((text - line).max(0.0) * self.justify).round()
    }
}

/// A picture on a widget, from its top left corner.
#[derive(Clone, PartialEq)]
pub struct Drawing {
    pub image: Image,
    pub x: f32,
    pub y: f32,
}

impl Ui {
    /// Whether it is a text that isn't edited.
    pub fn is_label(&self, id: Id) -> bool {
        matches!(self.node(id).kind, Kind::Label { .. })
    }

    pub fn is_entry(&self, id: Id) -> bool {
        matches!(self.node(id).kind, Kind::Entry(_))
    }

    /// Something to draw a tree of its own in, or a part of one.
    pub fn plain(&mut self, name: &str) -> Id {
        let id = self.column(0.0);
        self.set_name(id, name);
        id
    }

    /// The name of a widget in style sheets.
    pub fn set_name(&mut self, id: Id, name: &str) {
        if self.node(id).name != name {
            self.node_mut(id).name = name.into();
            self.mark(id);
        }
    }

    /// Take a widget out of what it is in, and keep it.
    pub fn detach(&mut self, id: Id) {
        let Some(p) = self.node(id).parent else { return };
        self.node_mut(p).children.retain(|c| *c != id);
        self.node_mut(id).parent = None;
        self.mark(p);
        self.mark(id);
    }

    pub fn parent(&self, id: Id) -> Option<Id> {
        self.node(id).parent
    }

    /// The outermost widget that this one is in.
    pub fn top(&self, id: Id) -> Id {
        let mut top = id;
        while let Some(p) = self.node(top).parent {
            top = p;
        }
        top
    }

    /// Put a widget without its margin here, counted from the one that it is in.
    pub fn put(&mut self, id: Id, at: Rect) {
        let n = self.node_mut(id);
        if n.local != at {
            n.local = at;
            self.redraw = true;
        }
    }

    /// Don't draw what is outside of a widget's padding.
    pub fn set_clip(&mut self, id: Id, on: bool) {
        self.node_mut(id).clip = on;
        self.redraw = true;
    }

    /// Fade a widget, on top of what the style says.
    pub fn set_opacity(&mut self, id: Id, opacity: f32) {
        self.node_mut(id).fade = opacity.clamp(0.0, 1.0);
        self.redraw = true;
    }

    /// What to draw below and above the widgets in this one.
    pub fn set_drawings(&mut self, id: Id, below: Vec<Drawing>, above: Vec<Drawing>) {
        let n = self.node_mut(id);
        if (&n.below, &n.above) != (&below, &above) {
            (n.below, n.above) = (below, above);
            self.redraw = true;
        }
    }

    pub fn set_states(&mut self, id: Id, states: States) {
        if self.node(id).states != states {
            self.node_mut(id).states = states;
            self.mark(id);
        }
    }

    /// The style as it is now.
    pub fn style(&mut self, id: Id) -> Rc<Style> {
        self.update_one(id);
        self.node(id).style.clone()
    }

    // Text.

    pub fn set_lines(&mut self, id: Id, how: Lines) {
        let Kind::Label { lines, .. } = &mut self.node_mut(id).kind else { return };
        if *lines != Some(how) {
            *lines = Some(how);
            self.text_changed(id);
            self.redraw = true;
        }
    }

    pub fn set_spans(&mut self, id: Id, new: Vec<Span>) {
        let Kind::Label { spans, .. } = &mut self.node_mut(id).kind else { return };
        if *spans != new {
            *spans = new;
            self.text_changed(id);
            self.redraw = true;
        }
    }

    /// The width of a label's longest word, and of all of it.
    pub fn text_widths(&mut self, id: Id) -> (f32, f32) {
        self.update_one(id);
        if let Some(w) = self.node(id).widths {
            return w;
        }
        let n = self.node(id);
        let Kind::Label { text, spans, .. } = &n.kind else { return (0.0, 0.0) };
        let (text, spans, style) = (text.clone(), spans.clone(), n.style.clone());
        let widths = self.fonts.get().widths(&text, &spans, &style);
        self.node_mut(id).widths = Some(widths);
        widths
    }

    /// How large a label's text is in this much space, and how far down its first
    /// line stands.
    pub fn text_size(&mut self, id: Id, width: Option<f32>) -> (f32, f32, f32) {
        self.update_one(id);
        self.lay_out_lines(id, width);
        let Some((_, b)) = &self.node(id).lines else { return (0.0, 0.0, 0.0) };
        let (w, h) = text::size(b);
        (w, h, b.layout_runs().next().map_or(0.0, |r| r.line_y))
    }

    /// The width of this text in a widget's font.
    pub fn width_of(&mut self, id: Id, text: &str) -> f32 {
        let style = self.style(id);
        text::size(&self.fonts.get().layout(text, &[], &style, None)).0
    }

    /// The height of a line, and where letters stand in it.
    pub fn line_height(&mut self, id: Id) -> (f32, f32) {
        let style = self.style(id);
        let b = self.fonts.get().layout("X", &[], &style, None);
        (text::size(&b).1, b.layout_runs().next().map_or(0.0, |r| r.line_y))
    }

    /// The place in a label's text at this point in its content, in bytes.
    pub fn text_at(&mut self, id: Id, x: f32, y: f32) -> usize {
        let area = self.node(id).content();
        self.lay_out_lines(id, Some(area.w));
        let n = self.node(id);
        let (Kind::Label { text, lines, .. }, Some((_, b))) = (&n.kind, &n.lines) else { return 0 };
        // The text may not be at the corner of its room.
        let (how, (wide, high)) = (lines.unwrap_or_default(), text::size(b));
        let y = y - ((area.h - high) * how.at.1).round();
        let run = b.layout_runs().find(|r| y < r.line_top + r.line_height).or(b.layout_runs().last());
        let x = x - run.map_or(0.0, |r| how.left(area.w, wide, r.line_w));
        let Some(c) = b.hit(x, y) else { return 0 };
        (text.split_inclusive('\n').take(c.line).map(str::len).sum::<usize>() + c.index).min(text.len())
    }

    // Showing.

    /// Work out where everything in a tree is. Its top is at the corner.
    pub fn settle(&mut self, top: Id) {
        self.settle_from(top, 0.0, 0.0);
    }
    fn settle_from(&mut self, top: Id, x: f32, y: f32) {
        self.update_tree(self.top(top));
        let mut todo = vec![(top, x, y)];
        while let Some((id, x, y)) = todo.pop() {
            let focused = self.focus == Some(id);
            let n = self.node_mut(id);
            let before = n.rect.w;
            n.rect = Rect { x: x + n.local.x, y: y + n.local.y, ..n.local };
            let (x, y, width) = (n.rect.x, n.rect.y, n.content().w);
            todo.extend(n.children.iter().map(|c| (*c, x, y)));
            let resized = n.rect.w != before;
            self.lay_out_lines(id, Some(width));
            // Its text may have been scrolled for another width, even for none.
            if focused && resized {
                self.show_cursor();
            }
        }
    }

    /// Draw a tree. See [`Ui::paint`]. Call [`Ui::settle`] first.
    pub fn paint_tree(&mut self, top: Id, pixels: &mut [u32], width: usize, scale: f32) {
        self.paint_from(top, pixels, width, scale);
    }

    /// Leave drawing a widget to something that uses [`Ui::picture`].
    pub fn set_elsewhere(&mut self, id: Id, on: bool) {
        if std::mem::replace(&mut self.node_mut(id).elsewhere, on) != on {
            self.redraw = true;
        }
    }

    /// A widget with all that is in it, and what sticks out, counted from its corner.
    pub fn picture(&mut self, id: Id, scale: f32) -> Option<Drawing> {
        let (was, redraw) = (std::mem::take(&mut self.node_mut(id).elsewhere), self.redraw);
        self.settle(id);
        let (all, at) = (self.reach(id, scale), self.node(id).rect);
        let (left, top) = ((at.x - all.x).max(0.0).ceil(), (at.y - all.y).max(0.0).ceil());
        let side = |v: f32| (v * scale).ceil().clamp(0.0, 8192.0) as usize;
        let (w, h) = (side(all.x + all.w - at.x + left), side(all.y + all.h - at.y + top));
        let mut pixels = vec![0; w * h];
        if !pixels.is_empty() {
            self.settle_from(id, left - at.x, top - at.y);
            self.paint_from(id, &mut pixels, w, scale);
        }
        self.node_mut(id).elsewhere = was;
        self.redraw = redraw;
        Some(Drawing { image: Image::new(w, h, pixels)?, x: -left, y: -top })
    }

    /// Whether any tree looks different from when this was last called.
    pub fn take_changes(&mut self) -> bool {
        let stale = self.has_stale();
        std::mem::take(&mut self.redraw) || stale
    }

    /// The innermost widget at a point. Those with `skip` don't count, and what
    /// is in them doesn't either.
    pub fn at(&self, top: Id, x: f32, y: f32, skip: &dyn Fn(Id) -> bool) -> Option<Id> {
        let n = self.node(top);
        if !n.visible || skip(top) {
            return None;
        }
        let inside = n.rect.contains(x, y);
        if n.clip && !inside {
            return None;
        }
        // Widgets can be outside of the one that they are in.
        n.children.iter().rev().find_map(|c| self.at(*c, x, y, skip)).or(inside.then_some(top))
    }

    // Editing. The entry has to have the focus.

    /// Give an entry the keyboard, or nothing.
    pub fn focus_entry(&mut self, id: Option<Id>) {
        if self.focus != id {
            if let Some(old) = self.focus.filter(|f| self.exists(*f)) {
                self.end_preedit(old);
            }
            self.focus = id;
            self.redraw = true;
        }
    }

    /// Whether the key means something in an entry. [`Ui::take_actions`] says what
    /// came of it.
    pub fn entry_key(&mut self, id: Id, key: Key, modifiers: Modifiers) -> bool {
        self.edit(id, key, modifiers)
    }

    /// Type something, or replace what is selected.
    pub fn entry_type(&mut self, id: Id, text: &str) {
        self.insert(id, text);
    }

    /// Where the entry's text is at this point across the window, in bytes.
    pub fn entry_at(&mut self, id: Id, x: f32) -> usize {
        self.position_at(id, x)
    }

    /// Select from the first to the second, where the cursor is then.
    pub fn select(&mut self, id: Id, from: usize, to: usize) {
        let text = self.text_of(id);
        let fit = |mut i: usize| {
            i = i.min(text.len());
            while !text.is_char_boundary(i) {
                i -= 1;
            }
            i
        };
        let (from, to) = (fit(from), fit(to));
        self.move_cursor(id, from, false);
        self.move_cursor(id, to, true);
    }

    /// Where the selection starts, and where the cursor is.
    pub fn selection(&self, id: Id) -> (usize, usize) {
        match &self.node(id).kind {
            Kind::Entry(f) => (f.anchor, f.cursor),
            _ => (0, 0),
        }
    }

    pub fn set_placeholder(&mut self, id: Id, text: &str) {
        if let Kind::Entry(f) = &mut self.node_mut(id).kind {
            f.placeholder = text.into();
            self.redraw = true;
        }
    }

    /// Show this instead of each character, for passwords.
    pub fn set_hidden(&mut self, id: Id, with: Option<char>) {
        if let Kind::Entry(f) = &mut self.node_mut(id).kind {
            f.hidden = with;
            self.edited(id);
        }
    }

    /// What there is to do about the entries since the last call.
    pub fn entry_actions(&mut self) -> Vec<Action> {
        self.take_actions()
    }

    /// The width of the text in an entry.
    pub fn entry_width(&mut self, id: Id) -> f32 {
        self.update_one(id);
        self.lay_out_entry(id);
        self.node(id).lines.as_ref().map_or(0.0, |l| text::size(&l.1).0)
    }

    /// Where the cursor of an entry is in the window.
    pub fn caret(&mut self, id: Id) -> Rect {
        self.lay_out_entry(id);
        let n = self.node(id);
        let (area, Kind::Entry(f)) = (n.content(), &n.kind) else { return Rect::default() };
        let lines = &n.lines.as_ref().unwrap().1;
        let at = f.place(f.shown().1);
        let x = lines.layout_runs().next().and_then(|r| r.cursor_position(&Cursor::new(0, at))).unwrap_or(0.0);
        Rect { x: crate::input::text_left(area, lines) + x - f.scroll, w: 1.0, ..crate::input::line_in(area, lines) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::Origin;
    use crate::Fonts;

    fn ui() -> Ui {
        Ui::new(Fonts::in_folder(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../testing/fonts").as_ref()).unwrap(), "x")
    }

    fn at(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    /// Selected while it had no size yet, the text has to be visible once it does.
    #[test]
    fn text_is_visible_after_growing() {
        let mut ui = ui();
        let top = ui.plain("window");
        let e = ui.entry("0", "");
        ui.add(top, e);
        ui.focus_entry(Some(e));
        ui.put(e, at(0.0, 0.0, 0.0, 0.0));
        ui.settle(top);
        ui.select(e, 0, 1);
        ui.put(e, at(0.0, 0.0, 100.0, 30.0));
        ui.settle(top);
        assert!(ui.caret(e).x > ui.node(e).content().x);
    }

    #[test]
    fn pictures_of_widgets() {
        let mut ui = ui();
        ui.set_css(Origin::App, "red { background: #ff0000 }");
        let (top, red) = (ui.plain("window"), ui.plain("red"));
        ui.add(top, red);
        ui.put(top, Rect { x: 0.0, y: 0.0, w: 20.0, h: 20.0 });
        ui.put(red, Rect { x: 10.0, y: 5.0, w: 3.0, h: 4.0 });
        let p = ui.picture(red, 1.0).unwrap();
        let red_ones = |pixels: &[u32]| pixels.iter().filter(|p| **p == 0xffff0000).count();
        assert_eq!(red_ones(p.image.pixels()), 12);
        assert_eq!(p.image.pixels()[(-p.y) as usize * p.image.width() + (-p.x) as usize], 0xffff0000);
        // Then it isn't drawn with the others.
        let mut pixels = vec![0; 400];
        for (on, count) in [(false, 12), (true, 0)] {
            ui.set_elsewhere(red, on);
            ui.settle(top);
            ui.paint_tree(top, &mut pixels, 20, 1.0);
            assert_eq!(red_ones(&pixels), count);
        }
        assert!(ui.picture(red, 1.0).is_some_and(|p| red_ones(p.image.pixels()) == 12));
    }

    #[test]
    fn focus_stays_when_others_hide() {
        let mut ui = ui();
        // Not in the tree of the window, as in a menu of a toolkit.
        let (top, entry, other) = (ui.plain("popover"), ui.entry("", ""), ui.plain("box"));
        ui.add(top, entry);
        ui.add(top, other);
        ui.focus_entry(Some(entry));
        ui.set_visible(other, false);
        assert_eq!(ui.focused(), Some(entry));
        ui.set_visible(top, false);
        assert_eq!(ui.focused(), None);
    }

    #[test]
    fn styles_follow_changes() {
        let mut ui = ui();
        let problems = ui
            .set_css(Origin::App, "a.on b { min-width: 7px } a:drop(active) b { min-width: 9px } a > c { color: red }");
        assert_eq!(problems, []);
        let (a, b, c, other) = (ui.plain("a"), ui.plain("b"), ui.plain("b"), ui.plain("a"));
        ui.add(a, b);
        ui.add(b, c);
        assert_eq!(ui.style(c).min_width, 0.0);
        ui.set_class(a, "on", true);
        ui.set_class(other, "on", true);
        assert_eq!((ui.style(b).min_width, ui.style(c).min_width), (7.0, 7.0));
        ui.set_states(a, States::DROP);
        assert_eq!(ui.style(c).min_width, 9.0);
        // On its own, and then in the one that changed while nobody looked at it.
        ui.detach(b);
        assert_eq!(ui.style(c).min_width, 0.0);
        ui.add(other, b);
        assert_eq!(ui.style(c).min_width, 7.0);
        ui.set_css(Origin::App, "");
        assert_eq!(ui.style(c).min_width, 0.0);
        assert_eq!((ui.top(c), ui.parent(b), ui.parent(a)), (other, Some(other), None));
    }

    #[test]
    fn places() {
        let mut ui = ui();
        let (top, a, b) = (ui.plain("a"), ui.plain("a"), ui.plain("a"));
        ui.add(top, a);
        ui.add(a, b);
        ui.put(top, at(0.0, 0.0, 100.0, 100.0));
        ui.put(a, at(10.0, 10.0, 50.0, 50.0));
        ui.put(b, at(5.0, 5.0, 10.0, 10.0));
        ui.settle(top);
        assert_eq!(ui.rect(b), at(15.0, 15.0, 10.0, 10.0));
        let find = |ui: &Ui, x, skip| ui.at(top, x, 20.0, &|id| Some(id) == skip);
        assert_eq!(find(&ui, 20.0, None), Some(b));
        assert_eq!(find(&ui, 20.0, Some(b)), Some(a));
        assert_eq!(find(&ui, 20.0, Some(a)), Some(top));
        assert_eq!(find(&ui, 30.0, None), Some(a));
        assert_eq!(find(&ui, 200.0, None), None);
        ui.set_visible(a, false);
        assert_eq!(find(&ui, 20.0, None), Some(top));
    }

    #[test]
    fn texts() {
        let mut ui = ui();
        let t = ui.text("some words that are long");
        ui.set_lines(t, Lines { wrap: true, ..Default::default() });
        let (word, all) = ui.text_widths(t);
        let (_, one, _) = ui.text_size(t, Some(all));
        let (w, two, _) = ui.text_size(t, Some(all * 0.6));
        assert!(word < w && w < all && two == one * 2.0, "{word} {w} {all} {one} {two}");
        ui.set_spans(t, vec![Span { range: 0..4, weight: Some(700), ..Default::default() }]);
        assert!(ui.text_widths(t).1 > all);
        // Not on the border of a character, and beyond the end.
        ui.set_text(t, "é");
        // What goes along with letters comes out as it went in.
        let more =
            crate::text::Extra { behind: 0x80112233, rise: -2.5, line: Underline::Wave, overline: true, strike: false };
        assert_eq!(crate::text::Extra::unpack(more.pack()), more);
        ui.set_spans(t, vec![Span { range: 1..400, underline: Underline::Single, ..Default::default() }]);
        ui.text_size(t, None);
        ui.set_text(t, "a long text that is cut");
        ui.set_lines(t, Lines { cut: Cut::End, ..Default::default() });
        let (w, h, _) = ui.text_size(t, Some(60.0));
        assert!(w <= 60.0 && h == one, "{w} {h}");
    }

    #[test]
    fn passwords_stay_hidden() {
        let mut ui = ui();
        let e = ui.entry("", "");
        ui.set_hidden(e, Some('•'));
        ui.entry_type(e, "aé");
        let wide = ui.entry_width(e);
        assert_eq!(ui.text_of(e), "aé");
        assert!((wide - ui.width_of(e, "••")).abs() < 0.1, "{wide}");
        ui.select(e, 0, usize::MAX);
        ui.entry_key(e, Key::Letter('c'), Modifiers { ctrl: true, ..Default::default() });
        assert!(!ui.entry_actions().iter().any(|a| matches!(a, Action::Copy(_))));
        assert_eq!(ui.selection(e), (0, 3));
    }
}
