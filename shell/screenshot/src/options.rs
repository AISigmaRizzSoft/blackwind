// SPDX-License-Identifier: MIT
//! What the tools make things with: a color and a size, right of the part. Positions are on the screen.
use crate::label::{Labels, BUTTON};
use crate::view::{Picture, Rect};
use bw_app::symbols::Symbol;
use knight::{Action, Event, Fonts, Id, Origin, Press, Ui};
use std::ops::RangeInclusive;

/// What the user can take hold of or click
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Shows the color, and opens the picker.
    Color,
    /// Picks a color from the screen.
    Eyedropper,
    /// Shows the size, and opens the slider.
    Size,
    Slider,
    /// The color picker, all of it
    Picker,
}

const GAP: i32 = 10;
const SLIDER: i32 = 180;
const KNOB: i32 = 30;
/// What the picker needs, with 12 around it
const PICKER: (i32, i32) = (232, 260);
const PANEL: u32 = 0xff2a_2736;
const TRACK: u32 = 0xff5b_5866;
const WHITE: u32 = 0xffff_ffff;

/// These come after the accent color.
const SWATCHES: [u32; 15] = [
    0xff00_0000,
    0xff5c_5c5c,
    0xffa8_a8a8,
    0xffff_ffff,
    0xff8a_5a3c,
    0xffe5_3935,
    0xfffb_8c00,
    0xfffd_d835,
    0xff7c_b342,
    0xff2e_9e5b,
    0xff26_c6da,
    0xff1e_88e5,
    0xff39_49ab,
    0xff8e_24aa,
    0xffec_407a,
];

/// The field to pick a color from, and small ones to click. It lives in the middle of our picture of the screen.
pub struct Picker {
    ui: Ui,
    field: Id,
    /// With their colors. The first one is the accent.
    swatches: Vec<(Id, u32)>,
    pub picture: Picture,
    /// One more with each new picture
    pub version: u32,
}

impl Picker {
    pub fn new(fonts: &Fonts, accent: u32) -> Picker {
        let mut ui = Ui::new(fonts.clone(), "Color");
        let mut css = "
            window { background: rgba(42, 39, 54, 0.96); border: none; border-radius: 12px; padding: 12px }
            .swatches { margin-top: 10px }
            .swatches button { padding: 0; min-width: 19px; min-height: 19px; border-radius: 10px }
            .swatches button { outline: 1px solid rgba(255, 255, 255, 0.25); outline-offset: -1px }
            .swatches button:checked { outline: 2px solid white; outline-offset: 0 }
        "
        .to_string();
        let field = ui.color_picker(accent);
        ui.set_label(field, "Color");
        ui.add(ui.root(), field);
        let row = ui.flow(8.0);
        ui.set_class(row, "swatches", true);
        ui.add(ui.root(), row);
        let mut swatches = vec![];
        for (i, color) in std::iter::once(accent).chain(SWATCHES).enumerate() {
            let button = ui.empty_button(Press::Radio);
            ui.set_class(button, &format!("c{i}"), true);
            let digits = color & 0xff_ffff;
            css += &format!(".c{i}, .c{i}:hover, .c{i}:active, .c{i}:checked {{ background: #{digits:06x} }}\n");
            ui.add(row, button);
            swatches.push((button, color));
        }
        for problem in ui.set_css(Origin::App, &css) {
            eprintln!("bw-screenshot: {problem}");
        }
        Picker { ui, field, swatches, picture: Picture::empty(PICKER.0, PICKER.1), version: 0 }
    }

    /// Have this color, and a picture of all of it.
    pub fn show(&mut self, color: u32) {
        self.ui.set_color(self.field, color);
        for (button, own) in &self.swatches {
            if self.ui.is_on(*button) != (*own == color) {
                self.ui.set_on(*button, *own == color);
            }
        }
        self.ui.layout(PICKER.0 as f32, PICKER.1 as f32);
        if self.ui.needs_paint() || self.version == 0 {
            self.ui.paint(&mut self.picture.pixels, PICKER.0 as usize, 1.0);
            self.version += 1;
        }
    }

    /// The button went down or up here, or else the pointer moved. Returns the color if that chose one.
    pub fn point(&mut self, (x, y): (i32, i32), pressed: Option<bool>) -> Option<u32> {
        let (x, y) = (x as f32, y as f32);
        self.ui.event(match pressed {
            Some(pressed) => Event::Button { button: 1, pressed, x, y },
            None => Event::PointerMove { x, y },
        });
        let last = self.ui.take_actions().into_iter().rev().find_map(|action| match action {
            Action::Changed(_) => Some(self.ui.color(self.field)),
            Action::Toggled(id, _) => self.swatches.iter().find(|s| s.0 == id).map(|s| s.1),
            _ => None,
        });
        if pressed == Some(false) {
            // Nothing in it is under the pointer any more, as far as it knows.
            self.ui.event(Event::PointerLeave);
        }
        last
    }
}

/// What opens next to the buttons
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Popup {
    Picker,
    Slider,
}

/// The place for something with this size right of the part, or as near to that as the others let it be.
pub fn column(part: Rect, area: Rect, row: Rect, tools: Rect, others: &[Rect], (w, h): (i32, i32)) -> Rect {
    let y = (part.y + (part.h - h) / 2).clamp(area.y, (area.bottom() - h).max(area.y));
    let column = |x: i32| Rect { x, y, w, h };
    let is_in = |r: &Rect| area.overlap(*r) == Some(*r);
    let (outside, inside) = (column(part.right() + GAP), column(part.right() - GAP - w));
    let after = column(row.right() + GAP);
    let second = if is_in(&outside) { after } else { inside };
    let all = [outside, second, inside, after, column(tools.x - GAP - w)];
    let is_free = |r: &Rect| is_in(r) && [row, tools].iter().chain(others).all(|o| r.overlap(*o).is_none());
    all.into_iter().find(is_free).unwrap_or(Rect { x: area.right() - w, ..outside })
}

/// Where everything is, what is in front first. The buttons are right of the part if they can be, and not on the
/// others: the row below the part and the tools.
pub fn place(part: Rect, area: Rect, row: Rect, tools: Rect, color: bool, popup: Option<Popup>) -> Vec<(Choice, Rect)> {
    let buttons = if color { &[Choice::Color, Choice::Eyedropper, Choice::Size][..] } else { &[Choice::Size] };
    let high = buttons.len() as i32 * (BUTTON + GAP) - GAP;
    let column = column(part, area, row, tools, &[], (BUTTON, high));

    // Next to the buttons, with its middle there if it can be.
    let beside = |w: i32, h: i32, middle: i32| {
        let right = column.right() + GAP;
        let x = if right + w <= area.right() { right } else { (column.x - GAP - w).max(area.x) };
        Rect { x, y: (middle - h / 2).min(area.bottom() - h).max(area.y), w, h }
    };
    let mut places = vec![];
    match popup {
        Some(Popup::Picker) if color => {
            places.push((Choice::Picker, beside(PICKER.0, PICKER.1, column.y + high / 2)));
        }
        Some(Popup::Slider) => places.push((Choice::Slider, beside(BUTTON, SLIDER, column.bottom() - BUTTON / 2))),
        _ => {}
    }
    let at = |i: usize| Rect { y: column.y + i as i32 * (BUTTON + GAP), h: BUTTON, ..column };
    places.extend(buttons.iter().enumerate().map(|(i, button)| (*button, at(i))));
    places
}

/// Where the middle of the knob can be: the highest and the lowest.
fn ends(r: Rect) -> (i32, i32) {
    (r.y + BUTTON / 2, r.bottom() - 1 - BUTTON / 2)
}

/// Where the middle of the slider's knob is for this size. Small ones have more room, as one more matters more there.
fn knob(r: Rect, size: u32, sizes: &RangeInclusive<u32>) -> i32 {
    let ((top, bottom), (least, most)) = (ends(r), (*sizes.start() as f32, *sizes.end() as f32));
    let along = ((size as f32 - least) / (most - least)).clamp(0.0, 1.0).sqrt();
    bottom - ((bottom - top) as f32 * along).round() as i32
}

/// The size that the knob means here.
pub fn size_at(r: Rect, y: i32, sizes: &RangeInclusive<u32>) -> u32 {
    let ((top, bottom), (least, most)) = (ends(r), (*sizes.start() as f32, *sizes.end() as f32));
    let along = ((bottom - y) as f32 / (bottom - top) as f32).clamp(0.0, 1.0);
    (least + (most - least) * along * along).round() as u32
}

/// How far below the middle of the knob this is, if it is on it.
pub fn on_knob(r: Rect, size: u32, sizes: &RangeInclusive<u32>, y: i32) -> Option<i32> {
    Some(y - knob(r, size, sizes)).filter(|off| off.abs() <= KNOB / 2)
}

/// What one of them looks like
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub choice: Choice,
    pub at: Rect,
    pub color: u32,
    /// What it opens is there.
    pub is_open: bool,
    /// Of the picker's picture
    pub version: u32,
    pub size: u32,
    pub sizes: RangeInclusive<u32>,
}

impl Shown {
    pub fn draw(&self, frame: &mut Picture, labels: &mut Labels, picker: &Picture, accent: u32, bright: u32) {
        let r = self.at;
        let middle = (r.x + (r.w - 1) / 2, r.y + (r.h - 1) / 2);
        let back = if self.is_open { bright } else { accent };
        let mut disc = |at, width, color| frame.line(at, at, width, color);
        match self.choice {
            Choice::Color => {
                disc(middle, 35, back);
                disc(middle, 25, WHITE);
                disc(middle, 21, self.color);
            }
            Choice::Eyedropper => frame.put(labels.button(Symbol::Eyedropper, back), (r.x, r.y)),
            Choice::Size => {
                disc(middle, 35, back);
                let number = labels.number(self.size);
                frame.put(number, (middle.0 - (number.w - 1) / 2, middle.1 - (number.h - 1) / 2));
            }
            Choice::Slider => {
                let ((top, bottom), x) = (ends(r), middle.0);
                let y = knob(r, self.size, &self.sizes);
                frame.line((x, top), (x, bottom), BUTTON as u32 - 1, PANEL);
                frame.line((x, top), (x, bottom), 6, TRACK);
                frame.line((x, y), (x, bottom), 6, accent);
                frame.line((x, y), (x, y), KNOB as u32 - 1, accent);
                let number = labels.number(self.size);
                frame.put(number, (x - (number.w - 1) / 2, y - (number.h - 1) / 2));
            }
            Choice::Picker => frame.put(picker, (r.x, r.y)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picking() {
        let mut p = Picker::new(&Fonts::built_in(), 0xff8b_6cff);
        p.show(0xffff_0000);
        let shown = p.version;
        p.show(0xffff_0000);
        assert_eq!(p.version, shown);
        // Two rows of swatches fit below the field, and no more.
        let at = |p: &Picker, i: usize| {
            let r = p.ui.rect(p.swatches[i].0);
            ((r.x + r.w / 2.0) as i32, (r.y + r.h / 2.0) as i32)
        };
        assert_eq!((at(&p, 0), at(&p, 7).0, at(&p, 15)), ((21, 211), 210, (210, 238)));
        // The last one, when the button goes up. Then a drag on the field.
        let last = at(&p, 15);
        assert_eq!((p.point(last, Some(true)), p.point(last, Some(false))), (None, Some(SWATCHES[14])));
        p.show(SWATCHES[14]);
        assert!(p.version > shown && p.point((14, 14), Some(true)) == Some(0xffff_ffff));
        assert_eq!((p.point((14, 400), None), p.point((14, 400), Some(false))), (Some(0xff00_0000), None));
    }

    #[test]
    fn sliding() {
        let r = Rect { x: 0, y: 50, w: BUTTON, h: SLIDER };
        for sizes in [1..=96, 10..=96, 4..=96] {
            assert_eq!(size_at(r, 0, &sizes), 96);
            assert_eq!(size_at(r, 999, &sizes), *sizes.start());
            for size in sizes.clone() {
                let y = knob(r, size, &sizes);
                assert!(size_at(r, y, &sizes).abs_diff(size) <= 1, "{size}");
                assert_eq!(on_knob(r, size, &sizes, y + 5), Some(5));
            }
        }
    }

    #[test]
    fn placing() {
        let area = Rect { x: 0, y: 0, w: 900, h: 600 };
        let column = |part, row, tools| {
            for popup in [Popup::Picker, Popup::Slider] {
                let all = place(part, area, row, tools, true, Some(popup));
                assert!(all.iter().all(|(_, r)| area.overlap(*r) == Some(*r)), "{all:?}");
            }
            // Pixels have no color, and only the size is there.
            assert_eq!(place(part, area, row, tools, false, None).len(), 1);
            let all = place(part, area, row, tools, true, None);
            let [color, _, size] = all[..] else { panic!("{all:?}") };
            assert!(color.0 == Choice::Color && size.0 == Choice::Size && color.1.x == size.1.x);
            size.1.x
        };
        let row = Rect { x: 340, y: 450, w: 220, h: BUTTON };
        let tools = Rect { x: 154, y: 150, w: BUTTON, h: 220 };
        let part = Rect { x: 200, y: 100, w: 500, h: 340 };
        assert_eq!(column(part, row, tools), part.right() + GAP);
        // The whole monitor: inside of it.
        let part = Rect { x: 0, y: 0, w: 900, h: 600 };
        assert_eq!(column(part, Rect { y: 554, ..row }, Rect { x: 10, ..tools }), 854);
        // A small one, where the row is wider: after that.
        let part = Rect { x: 400, y: 400, w: 60, h: 40 };
        assert_eq!(column(part, Rect { x: 354, ..row }, Rect { x: 354, y: 210, ..tools }), 354 + 220 + GAP);
    }
}
