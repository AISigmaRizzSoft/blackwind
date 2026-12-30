// SPDX-License-Identifier: MIT
//! What the tools make things with: a color and a size, right of the part. Positions are on the screen.
use crate::label::{Labels, BUTTON};
use crate::view::{Picture, Rect};
use bw_app::symbols::Symbol;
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
    /// The colors of one hue: more of it to the right, and lighter to the top
    Shades,
    Hues,
    Swatch(usize),
    /// What is under the fields and swatches
    Picker,
}

/// Hue from 0 to 360, how much of it there is, and how light it is, both from 0 to 1
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsv(pub f32, pub f32, pub f32);

const GAP: i32 = 10;
const SLIDER: i32 = 180;
const KNOB: i32 = 30;
/// Around what is in the picker
const EDGE: i32 = 12;
const SHADES: i32 = 180;
const HUES: i32 = 18;
const SWATCH: i32 = 19;
/// In a row
const COLUMNS: usize = 8;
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

pub fn swatch(i: usize, accent: u32) -> u32 {
    i.checked_sub(1).and_then(|i| SWATCHES.get(i)).copied().unwrap_or(accent)
}

impl Hsv {
    pub fn color(self) -> u32 {
        let Hsv(hue, much, light) = self;
        let part = |n: f32, shift: u32| {
            let k = (n + hue / 60.0) % 6.0;
            let v = light - light * much * k.min(4.0 - k).clamp(0.0, 1.0);
            ((v * 255.0).round() as u32) << shift
        };
        0xff00_0000 | part(5.0, 16) | part(3.0, 8) | part(1.0, 0)
    }

    /// Of this color. What that doesn't say, like the hue of gray, stays as it was.
    pub fn of(color: u32, was: Option<Hsv>) -> Hsv {
        if let Some(was) = was.filter(|w| w.color() == color) {
            return was;
        }
        let was = was.unwrap_or(Hsv(0.0, 0.0, 0.0));
        let [r, g, b] = [16, 8, 0].map(|shift| (color >> shift & 0xff) as f32 / 255.0);
        let (most, least) = (r.max(g).max(b), r.min(g).min(b));
        let range = most - least;
        let hue = match range {
            0.0 => was.0,
            _ if most == r => (60.0 * (g - b) / range).rem_euclid(360.0),
            _ if most == g => 60.0 * (b - r) / range + 120.0,
            _ => 60.0 * (r - g) / range + 240.0,
        };
        Hsv(hue, if most == 0.0 { was.1 } else { range / most }, most)
    }

    /// The same after the pointer went here on one of the two fields.
    pub fn at(self, choice: Choice, r: Rect, (x, y): (i32, i32)) -> Hsv {
        let along = |at: i32, start: i32, long: i32| ((at - start) as f32 / (long - 1) as f32).clamp(0.0, 1.0);
        match choice {
            Choice::Hues => Hsv(along(y, r.y, r.h) * 360.0, self.1, self.2),
            _ => Hsv(self.0, along(x, r.x, r.w), 1.0 - along(y, r.y, r.h)),
        }
    }
}

/// What opens next to the buttons
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Popup {
    /// With what is in it
    Picker(Hsv),
    Slider,
}

/// Where everything is, what is in front first. The buttons are right of the part if they can be, and not on the
/// others: the row below the part and the tools.
pub fn place(part: Rect, area: Rect, row: Rect, tools: Rect, color: bool, popup: Option<Popup>) -> Vec<(Choice, Rect)> {
    let buttons = if color { &[Choice::Color, Choice::Eyedropper, Choice::Size][..] } else { &[Choice::Size] };
    let high = buttons.len() as i32 * (BUTTON + GAP) - GAP;
    let y = (part.y + (part.h - high) / 2).clamp(area.y, (area.bottom() - high).max(area.y));
    let column = |x: i32| Rect { x, y, w: BUTTON, h: high };
    let is_in = |r: &Rect| area.overlap(*r) == Some(*r);
    let (outside, inside) = (column(part.right() + GAP), column(part.right() - GAP - BUTTON));
    let after = column(row.right() + GAP);
    let second = if is_in(&outside) { after } else { inside };
    let all = [outside, second, inside, after, column(tools.x - GAP - BUTTON)];
    let is_free = |r: &Rect| is_in(r) && r.overlap(row).is_none() && r.overlap(tools).is_none();
    let column = all.into_iter().find(is_free).unwrap_or(Rect { x: area.right() - BUTTON, ..outside });

    // Next to the buttons, with its middle there if it can be.
    let beside = |w: i32, h: i32, middle: i32| {
        let right = column.right() + GAP;
        let x = if right + w <= area.right() { right } else { (column.x - GAP - w).max(area.x) };
        Rect { x, y: (middle - h / 2).min(area.bottom() - h).max(area.y), w, h }
    };
    let mut places = vec![];
    match popup {
        Some(Popup::Picker(_)) if color => {
            let (w, h) = (2 * EDGE + SHADES + GAP + HUES, 2 * EDGE + SHADES + GAP + 2 * SWATCH + 8);
            let panel = beside(w, h, column.y + high / 2);
            let shades = Rect { x: panel.x + EDGE, y: panel.y + EDGE, w: SHADES, h: SHADES };
            places.push((Choice::Shades, shades));
            places.push((Choice::Hues, Rect { x: shades.right() + GAP, w: HUES, ..shades }));
            let step = (w - 2 * EDGE - SWATCH) / (COLUMNS as i32 - 1);
            places.extend((0..=SWATCHES.len()).map(|i| {
                let (along, down) = ((i % COLUMNS) as i32, (i / COLUMNS) as i32);
                let (x, y) = (shades.x + along * step, shades.bottom() + GAP + down * (SWATCH + 8));
                (Choice::Swatch(i), Rect { x, y, w: SWATCH, h: SWATCH })
            }));
            places.push((Choice::Picker, panel));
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
    pub hsv: Hsv,
    pub size: u32,
    pub sizes: RangeInclusive<u32>,
}

impl Shown {
    pub fn draw(&self, frame: &mut Picture, labels: &mut Labels, accent: u32, bright: u32) {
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
            Choice::Swatch(i) => {
                let color = swatch(i, accent);
                // On the chosen one, and a thin one so that dark ones can be seen.
                let ring = if color == self.color { WHITE } else { TRACK };
                disc(middle, SWATCH as u32 + if color == self.color { 4 } else { 0 }, ring);
                disc(middle, SWATCH as u32 - 2, color);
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
            Choice::Picker => frame.put(labels.back(r.w, r.h), (r.x, r.y)),
            Choice::Shades | Choice::Hues => {
                for y in 0..r.h {
                    for x in 0..r.w {
                        let at = (r.x + x, r.y + y);
                        let hsv = if self.choice == Choice::Hues { Hsv(0.0, 1.0, 1.0) } else { self.hsv };
                        frame.fill(Rect { x: at.0, y: at.1, w: 1, h: 1 }, hsv.at(self.choice, r, at).color());
                    }
                }
                let Hsv(hue, much, light) = self.hsv;
                let along = |part: f32, long: i32| (part * (long - 1) as f32).round() as i32;
                if self.choice == Choice::Hues {
                    let y = r.y + along(hue / 360.0, r.h);
                    frame.fill(Rect { x: r.x - 3, y: y - 3, w: r.w + 6, h: 7 }, PANEL);
                    frame.fill(Rect { x: r.x - 2, y: y - 2, w: r.w + 4, h: 5 }, WHITE);
                    frame.fill(Rect { x: r.x, y: y - 1, w: r.w, h: 3 }, Hsv(hue, 1.0, 1.0).color());
                } else {
                    let at = (r.x + along(much, r.w), r.y + along(1.0 - light, r.h));
                    frame.line(at, at, 17, PANEL);
                    frame.line(at, at, 15, WHITE);
                    frame.line(at, at, 11, self.color);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors() {
        for color in SWATCHES.into_iter().chain([0xff8b_6cff, 0xffff_0000, 0xff00_ff01]) {
            assert_eq!(Hsv::of(color, None).color(), color, "{color:x}");
        }
        assert_eq!(Hsv(360.0, 1.0, 1.0).color(), 0xffff_0000);
        // Gray and black have no hue of their own.
        let blue = Some(Hsv(240.0, 0.5, 0.5));
        assert_eq!(Hsv::of(0xff80_8080, blue).0, 240.0);
        assert_eq!(Hsv::of(0xff00_0000, blue), Hsv(240.0, 0.5, 0.0));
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
            for popup in [Popup::Picker(Hsv(0.0, 0.0, 0.0)), Popup::Slider] {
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
