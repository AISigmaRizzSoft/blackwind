// SPDX-License-Identifier: MIT
//! Sizes and positions. Widths are settled first, then the height each widget
//! needs at its width, since text gets taller as it gets narrower.
use crate::tree::{Align, Id, Kind, Rect, Ui};
use bwtext::{Cut, Fit};

/// How wide an entry or slider would like to be.
const FIELD_WIDTH: f32 = 180.0;

/// The least that is left of a text that may be cut off.
const CUT_WIDTH: f32 = 40.0;

/// The least a widget can do with, and what it would like.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
struct Want {
    min: f32,
    natural: f32,
}

impl Want {
    fn fixed(v: f32) -> Want {
        Want { min: v, natural: v }
    }

    /// With space around it, and at least this large.
    fn within(self, around: f32, border: f32, least: f32) -> Want {
        // Minimum sizes in CSS don't include margins.
        let f = |v: f32| (v + border).max(least) + around;
        Want { min: f(self.min), natural: f(self.natural.max(self.min)) }
    }
}

/// Divide space: everyone gets their minimum, then what they'd like as far as
/// it goes, and what is left goes to those that expand.
fn share(space: f32, wants: &[(Want, bool)]) -> Vec<f32> {
    let min: f32 = wants.iter().map(|(w, _)| w.min).sum();
    let more: f32 = wants.iter().map(|(w, _)| w.natural - w.min).sum();
    let part = if more > 0.0 { ((space - min) / more).clamp(0.0, 1.0) } else { 0.0 };
    let left = (space - min - more).max(0.0);
    let takers = wants.iter().filter(|(_, e)| *e).count() as f32;
    wants
        .iter()
        .map(|(w, expand)| w.min + (w.natural - w.min) * part + if *expand { left / takers } else { 0.0 })
        .collect()
}

/// Where to put things of these widths, from left to right and then below: in which row, and how far to the right.
fn flow(space: f32, spacing: f32, widths: &[f32]) -> Vec<(usize, f32)> {
    let (mut row, mut x) = (0, 0.0);
    let mut out = vec![];
    for w in widths {
        // Rounding must not break a row that just fits.
        if x > 0.0 && x + w > space + 0.5 {
            (row, x) = (row + 1, 0.0);
        }
        out.push((row, x));
        x += w + spacing;
    }
    out
}

impl Ui {
    fn shown(&self, id: Id) -> Vec<Id> {
        self.node(id).children.iter().copied().filter(|c| self.node(*c).visible).collect()
    }

    /// Expanding widgets make what they are in expand too.
    fn expands(&self, id: Id, vertical: bool) -> bool {
        let n = self.node(id);
        let own = if vertical { n.expand.1 } else { n.expand.0 };
        own || matches!(n.kind, Kind::Box { .. }) && self.shown(id).iter().any(|c| self.expands(*c, vertical))
    }

    fn spacing(&self, id: Id, count: usize) -> f32 {
        match self.node(id).kind {
            Kind::Box { spacing, .. } | Kind::Flow { spacing } => spacing * count.saturating_sub(1) as f32,
            _ => 0.0,
        }
    }

    fn is_row(&self, id: Id) -> bool {
        matches!(self.node(id).kind, Kind::Box { vertical: false, .. } | Kind::Button { .. })
    }

    /// Width including margins.
    fn want_width(&mut self, id: Id) -> Want {
        let children = self.shown(id);
        let wants: Vec<Want> = children.iter().map(|c| self.want_width(*c)).collect();
        let largest = |f: fn(&Want) -> f32| wants.iter().map(f).fold(0.0, f32::max);
        let n = self.node(id);
        let inner = match &n.kind {
            Kind::Label { text, wrap, cut, .. } => {
                let shrinks = *wrap || *cut;
                let cut = *cut;
                let (min, natural) = match n.widths {
                    Some(w) => w,
                    None => {
                        let (text, style) = (text.clone(), n.style.clone());
                        self.fonts.widths(&text, &[], &style.font())
                    }
                };
                self.node_mut(id).widths = Some((min, natural));
                Want {
                    min: if cut {
                        natural.min(CUT_WIDTH)
                    } else if shrinks {
                        min
                    } else {
                        natural
                    },
                    natural,
                }
            }
            Kind::Switch { .. } => {
                let s = n.part("slider");
                Want::fixed((s.min_width + s.margin.width()) * 2.0)
            }
            Kind::Image { size, .. } => Want::fixed(size.0),
            Kind::Slider { .. } | Kind::Entry(_) => Want { min: 40.0, natural: FIELD_WIDTH },
            Kind::Flow { .. } => {
                let gaps = self.spacing(id, wants.len());
                Want { min: largest(|w| w.min), natural: wants.iter().map(|w| w.natural).sum::<f32>() + gaps }
            }
            _ if self.is_row(id) => {
                let gaps = self.spacing(id, wants.len());
                Want {
                    min: wants.iter().map(|w| w.min).sum::<f32>() + gaps,
                    natural: wants.iter().map(|w| w.natural).sum::<f32>() + gaps,
                }
            }
            _ => Want { min: largest(|w| w.min), natural: largest(|w| w.natural) },
        };
        let s = &self.node(id).style;
        let want = inner.within(s.margin.width(), s.border.width() + s.padding.width(), s.min_width);
        let most = s.max_width.min(self.node(id).max_width) + s.margin.width();
        Want { min: want.min.min(most), natural: want.natural.min(most) }
    }

    /// Height including margins, when it gets this width including margins.
    fn want_height(&mut self, id: Id, width: f32) -> Want {
        let s = self.node(id).style.clone();
        let mut width = width;
        if self.node(id).align.0 != Align::Fill {
            width = width.min(self.want_width(id).natural);
        }
        let inside = (width - s.inset().width()).max(0.0);
        let children = self.shown(id);
        let inner = match &self.node(id).kind {
            Kind::Label { .. } => {
                self.lay_out_text(id, inside);
                Want::fixed(self.node(id).lines.as_ref().unwrap().1.size().1)
            }
            Kind::Switch { .. } => {
                let p = self.node(id).part("slider");
                Want::fixed(p.min_height + p.margin.height())
            }
            Kind::Slider { .. } => {
                let n = self.node(id);
                Want::fixed(n.part("slider").min_height.max(n.part("trough").min_height))
            }
            Kind::Image { size, .. } => Want::fixed(size.1),
            Kind::Entry(_) => Want::fixed(self.fonts.line_height(&s.font())),
            Kind::Flow { .. } => {
                let rows = self.flow_rows(id, inside, &children);
                Want::fixed(rows.last().map_or(0.0, |r| r.y + r.h))
            }
            _ if self.is_row(id) => {
                let widths = self.row_widths(id, inside, &children);
                let wants: Vec<Want> = children.iter().zip(widths).map(|(c, w)| self.want_height(*c, w)).collect();
                Want {
                    min: wants.iter().map(|w| w.min).fold(0.0, f32::max),
                    natural: wants.iter().map(|w| w.natural).fold(0.0, f32::max),
                }
            }
            kind => {
                let scrolls = matches!(kind, Kind::Scroll { .. });
                let wants: Vec<Want> = children.iter().map(|c| self.want_height(*c, inside)).collect();
                let gaps = self.spacing(id, wants.len());
                Want {
                    min: if scrolls { 0.0 } else { wants.iter().map(|w| w.min).sum::<f32>() + gaps },
                    natural: wants.iter().map(|w| w.natural).sum::<f32>() + gaps,
                }
            }
        };
        inner.within(s.margin.height(), s.border.height() + s.padding.height(), s.min_height)
    }

    fn row_widths(&mut self, id: Id, space: f32, children: &[Id]) -> Vec<f32> {
        let wants: Vec<_> = children.iter().map(|c| (self.want_width(*c), self.expands(*c, false))).collect();
        share(space - self.spacing(id, children.len()), &wants)
    }

    /// Where the children of a flow go inside of it.
    fn flow_rows(&mut self, id: Id, space: f32, children: &[Id]) -> Vec<Rect> {
        let gap = self.spacing(id, 2);
        let widths: Vec<f32> = children.iter().map(|c| self.want_width(*c).natural.min(space)).collect();
        let heights: Vec<f32> = children.iter().zip(&widths).map(|(c, w)| self.want_height(*c, *w).natural).collect();
        let places = flow(space, gap, &widths);
        let height = |row: usize| {
            let there = places.iter().zip(&heights).filter(|((r, _), _)| *r == row);
            there.map(|(_, h)| *h).fold(0.0, f32::max)
        };
        let top = |row: usize| (0..row).map(|r| height(r) + gap).sum();
        let place = |(&(row, x), &w): (&(usize, f32), &f32)| Rect { x, y: top(row), w, h: height(row) };
        places.iter().zip(&widths).map(place).collect()
    }

    /// Lay out a label's text if that wasn't done for this width yet.
    fn lay_out_text(&mut self, id: Id, width: f32) {
        let n = self.node(id);
        let Kind::Label { text, wrap, cut, .. } = &n.kind else { return };
        let cut = cut.then_some(width);
        // It gets whole pixels in the end, which can be less than this. The height has to be right for those too, but
        // rounding must not break a line that just fits.
        let width = (*wrap || cut.is_some()).then_some((width + 0.01).floor());
        if n.lines.as_ref().is_some_and(|(w, _)| *w == width) {
            return;
        }
        let (text, style) = (text.clone(), n.style.clone());
        let fit = match cut {
            Some(_) => Fit { cut: Cut::End, ..Fit::default() },
            None => Fit { wrap: true, anywhere: true, ..Fit::default() },
        };
        let lines = self.fonts.lay_out(&text, &[], &style.font(), cut.or(width), fit);
        self.node_mut(id).lines = Some((width, lines));
    }

    /// The same for a toolkit's own label.
    pub(crate) fn lay_out_lines(&mut self, id: Id, width: Option<f32>) {
        let n = self.node(id);
        let Kind::Label { text, spans, lines: Some(how), .. } = &n.kind else { return };
        let width = width.filter(|_| how.wrap || how.cut != Cut::Nothing).map(f32::ceil);
        if n.lines.as_ref().is_some_and(|(w, _)| *w == width) {
            return;
        }
        let (text, spans, how, style) = (text.clone(), spans.clone(), *how, n.style.clone());
        let lines = self.fonts.lay_out(&text, &spans, &style.font(), width, how.fit());
        self.node_mut(id).lines = Some((width, lines));
    }

    fn place(&mut self, id: Id, space: Rect) {
        let (align, style) = (self.node(id).align, self.node(id).style.clone());
        let mut r = space;
        let position = |a: Align, start: f32, room: f32, size: f32| match a {
            Align::Fill | Align::Start => start,
            Align::Center => start + (room - size) / 2.0,
            Align::End => start + room - size,
        };
        if align.0 != Align::Fill {
            r.w = self.want_width(id).natural.min(space.w);
            r.x = position(align.0, space.x, space.w, r.w);
        }
        if align.1 != Align::Fill {
            r.h = self.want_height(id, r.w).natural.min(space.h);
            r.y = position(align.1, space.y, space.h, r.h);
        }
        // Whole pixels keep edges sharp.
        let (x, y) = (r.x.round(), r.y.round());
        let r = Rect { x, y, w: (r.x + r.w).round() - x, h: (r.y + r.h).round() - y };
        self.node_mut(id).rect = r.shrink(style.margin.0);
        let inside = self.node(id).content();
        self.lay_out_text(id, inside.w);

        let children = self.shown(id);
        if self.is_row(id) {
            let widths = self.row_widths(id, inside.w, &children);
            let gap = self.spacing(id, 2);
            let mut x = inside.x;
            for (c, w) in children.into_iter().zip(widths) {
                self.place(c, Rect { x, w, ..inside });
                x += w + gap;
            }
            return;
        }
        if matches!(self.node(id).kind, Kind::Flow { .. }) {
            for (c, r) in children.iter().zip(self.flow_rows(id, inside.w, &children)) {
                self.place(*c, Rect { x: inside.x + r.x, y: inside.y + r.y, ..r });
            }
            return;
        }
        let mut wants = vec![];
        for c in &children {
            wants.push((self.want_height(*c, inside.w), self.expands(*c, true)));
        }
        let gap = self.spacing(id, 2);
        let mut space = inside.h - self.spacing(id, children.len());
        let mut y = inside.y;
        if let Kind::Scroll { offset, content } = &mut self.node_mut(id).kind {
            *content = wants.iter().map(|w| w.0.natural).sum();
            *offset = offset.clamp(0.0, (*content - inside.h).max(0.0)).round();
            space = content.max(inside.h);
            y -= *offset;
        }
        for (c, h) in children.into_iter().zip(share(space, &wants)) {
            self.place(c, Rect { y, h, ..inside });
            y += h + gap;
        }
    }

    /// Work out where everything goes in a window of this size.
    pub fn layout(&mut self, width: f32, height: f32) {
        self.sync();
        self.update_styles();
        if !std::mem::take(&mut self.relayout) && self.size == (width, height) {
            return;
        }
        self.size = (width, height);
        self.redraw = true;
        self.place(self.root(), Rect { x: 0.0, y: 0.0, w: width, h: height });
        self.show_cursor();
        self.hover_again();
    }

    /// The height that shows everything at this width.
    pub fn height_for(&mut self, width: f32) -> f32 {
        self.update_styles();
        let height = self.want_height(self.root(), width).natural.ceil();
        self.measured();
        height
    }

    /// Trying other widths has laid out texts for those. Have them as they are shown again.
    fn measured(&mut self) {
        let (width, height) = self.size;
        if !self.relayout && width > 0.0 {
            self.place(self.root(), Rect { x: 0.0, y: 0.0, w: width, h: height });
        }
    }

    /// The smallest size that shows everything, and the one that looks best.
    pub fn wanted_size(&mut self) -> ((f32, f32), (f32, f32)) {
        self.update_styles();
        let w = self.want_width(self.root());
        let least = self.want_height(self.root(), w.min).min;
        let best = self.want_height(self.root(), w.natural).natural;
        self.measured();
        ((w.min.ceil(), least.ceil()), (w.natural.ceil(), best.ceil()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flowing() {
        assert_eq!(flow(100.0, 10.0, &[40.0, 50.0, 30.0]), [(0, 0.0), (0, 50.0), (1, 0.0)]);
        // One that is too wide still gets a row, and nothing makes an empty one.
        assert_eq!(flow(20.0, 10.0, &[40.0, 20.0, 5.0]), [(0, 0.0), (1, 0.0), (2, 0.0)]);
        assert_eq!(flow(0.0, 10.0, &[]), []);
    }

    #[test]
    fn sharing() {
        let w = |min, natural| Want { min, natural };
        assert_eq!(share(100.0, &[(w(10.0, 20.0), false), (w(10.0, 40.0), true)]), [20.0, 80.0]);
        assert_eq!(share(40.0, &[(w(10.0, 20.0), false), (w(10.0, 40.0), true)]), [15.0, 25.0]);
        assert_eq!(share(5.0, &[(w(10.0, 20.0), false)]), [10.0]);
        assert_eq!(
            share(30.0, &[(w(0.0, 0.0), true), (w(10.0, 10.0), false), (w(0.0, 0.0), true)]),
            [10.0, 10.0, 10.0]
        );
    }
}
