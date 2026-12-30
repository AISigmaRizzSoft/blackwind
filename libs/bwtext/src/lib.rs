// SPDX-License-Identifier: MIT
//! Fonts, and text drawn with them. libknight and the compositor's own debug window use it.
//!
//! This crate is only the interface. Everything else is in `libbwtext.so`, from the folder `shared`, and is loaded when
//! it's first used.
//!
//! ```no_run
//! use bwtext::*;
//! let font = Font { size: 15.0, ..Font::default() };
//! let text = Fonts::installed().lay_out("Hello", &[], &font, None, Fit::default());
//! let (width, height) = text.size();
//! let mut pixels = vec![0; width as usize * height as usize];
//! text.draw(&mut pixels, width as usize, &Ink { color: [1.0; 4], ..Ink::default() }, &[]);
//! ```
pub mod abi;

use std::ops::Range;
use std::path::Path;
use std::rc::Rc;

/// What letters look like.
#[derive(Clone, Debug, PartialEq)]
pub struct Font {
    /// Names of fonts, best first. `sans-serif`, `serif` and `monospace` always exist.
    pub family: Vec<String>,
    pub size: f32,
    /// 400 is normal, and 700 is bold.
    pub weight: u16,
    pub italic: bool,
    /// How high lines are, compared to the size. None if as the font has it.
    pub line_height: Option<f32>,
}

impl Default for Font {
    fn default() -> Font {
        Font { family: vec![], size: 15.0, weight: 400, italic: false, line_height: None }
    }
}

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

/// How to fit a text into its width.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Fit {
    pub wrap: bool,
    /// Break words too, if one doesn't fit.
    pub anywhere: bool,
    pub cut: Cut,
    /// The most lines to show, 0 if any number.
    pub most: usize,
}

/// Where to go from a place in a text
#[stabby::stabby]
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    LeftWord,
    RightWord,
    Previous,
    Next,
    PreviousWord,
    NextWord,
}

/// One line of a text
#[stabby::stabby]
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Line {
    pub top: f32,
    pub height: f32,
    /// Where letters stand, from the top of the text
    pub base: f32,
    pub width: f32,
}

#[stabby::stabby]
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// An area behind letters, or a line above them
    Area,
    Line,
    /// Two lines, the second one below this one
    Double,
    /// Up and down again, starting here
    Wave,
}

/// Something that isn't a letter, to be drawn before them
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub shape: Shape,
    /// The number of its line
    pub line: usize,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    /// How thick it is, for lines
    pub h: f32,
    /// 0xAARRGGBB, not premultiplied. The same as the text if there is none.
    pub color: Option<u32>,
}

/// Where and how to draw a text
#[stabby::stabby]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ink {
    /// Where its top left corner is, before scaling
    pub x: f32,
    pub y: f32,
    /// Pixels for each unit
    pub scale: f32,
    /// Red, green, blue and how solid it is, from 0 to 1, for all that doesn't have a color of its own
    pub color: [f32; 4],
    /// Draw only in here: from the left and top to the right and bottom, in pixels
    pub clip: [f32; 4],
}

impl Default for Ink {
    fn default() -> Ink {
        Ink { x: 0.0, y: 0.0, scale: 1.0, color: [0.0, 0.0, 0.0, 1.0], clip: [0.0, 0.0, f32::MAX, f32::MAX] }
    }
}

/// Copies share the same fonts, so that a program's windows don't each load them.
pub struct Fonts {
    /// In the shared library
    raw: *mut (),
}

// SAFETY: they are behind a lock in there.
unsafe impl Send for Fonts {}
unsafe impl Sync for Fonts {}

impl Fonts {
    /// All fonts installed on this system, or only those in the folder `KNIGHT_FONTS` if there is such a variable.
    /// If there are none, it's [`Fonts::built_in`]. Slow, so do it once per program.
    pub fn installed() -> Fonts {
        Fonts { raw: (abi::functions().fonts_installed)() }
    }

    /// Only the fonts in a folder, or [`Fonts::built_in`]. The result looks the same everywhere.
    pub fn in_folder(folder: &Path) -> Fonts {
        // Names of folders don't have to be text.
        Fonts { raw: (abi::functions().fonts_in_folder)(folder.as_os_str().as_encoded_bytes().into()) }
    }

    /// Only the one font that is in the library itself. It has pixels, but many letters.
    pub fn built_in() -> Fonts {
        Fonts { raw: (abi::functions().fonts_built_in)() }
    }

    /// The width of a text's longest word, and of the text without line breaks added.
    pub fn widths(&self, text: &str, spans: &[Span], font: &Font) -> (f32, f32) {
        let w = (abi::functions().widths)(self.raw, text.into(), abi::spans(spans), font.into());
        (w.word, w.whole)
    }

    /// How high a line is.
    pub fn line_height(&self, font: &Font) -> f32 {
        (abi::functions().line_height)(self.raw, font.into())
    }

    /// Work out where the letters of a text go. Without a width there is no need to fit it into anything.
    pub fn lay_out(&self, text: &str, spans: &[Span], font: &Font, width: Option<f32>, fit: Fit) -> Text {
        let (spans, fit) = (abi::spans(spans), abi::Fitting::new(width, fit));
        let made = (abi::functions().lay_out)(self.raw, text.into(), spans, font.into(), fit);
        Text { raw: made.raw, lines: made.lines.to_vec().into(), from_right: made.from_right }
    }

    /// Give them to another of our libraries.
    #[doc(hidden)]
    pub fn into_raw(self) -> *mut () {
        std::mem::ManuallyDrop::new(self).raw
    }

    /// # Safety
    /// The pointer has to come from [`Fonts::into_raw`], and be used once.
    #[doc(hidden)]
    pub unsafe fn from_raw(raw: *mut ()) -> Fonts {
        Fonts { raw }
    }
}

impl Clone for Fonts {
    fn clone(&self) -> Fonts {
        Fonts { raw: (abi::functions().fonts_share)(self.raw) }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        (abi::functions().fonts_drop)(self.raw)
    }
}

/// A text that is laid out. It keeps its fonts. Copies are cheap.
pub struct Text {
    /// In the shared library
    raw: *mut (),
    lines: Rc<[Line]>,
    from_right: bool,
}

impl Text {
    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    pub fn size(&self) -> (f32, f32) {
        self.lines.iter().fold((0.0, 0.0), |(w, h), l| (l.width.ceil().max(w), h + l.height))
    }

    /// Whether it starts at the right, and nobody has given it a width to do that in.
    pub fn from_right(&self) -> bool {
        self.from_right
    }

    /// Which line of the original text is at a point, and the place in it in bytes.
    pub fn hit(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        let h = (abi::functions().hit)(self.raw, x, y);
        h.first().map(|[line, at]| (*line as usize, *at as usize))
    }

    /// How far from the left a place in the first line is.
    pub fn cursor(&self, at: usize) -> f32 {
        (abi::functions().cursor)(self.raw, at as u64)
    }

    /// The parts between two places in the first line: where each starts, and its width. There can be several if the
    /// text goes in both directions.
    pub fn between(&self, from: usize, to: usize) -> Vec<(f32, f32)> {
        (abi::functions().between)(self.raw, from as u64, to as u64).iter().map(|[x, w]| (*x, *w)).collect()
    }

    /// Where a movement in the first line ends.
    pub fn moved(&self, from: usize, motion: Motion) -> usize {
        (abi::functions().moved)(self.raw, from as u64, motion) as usize
    }

    /// What is to be drawn before [`Text::draw`].
    pub fn marks(&self) -> Vec<Mark> {
        (abi::functions().marks)(self.raw).iter().map(Mark::from).collect()
    }

    /// Draw the letters into `width` pixels per row, 0xAARRGGBB with colors premultiplied. Each line can start further
    /// to the right than the text does, by what `left` says.
    pub fn draw(&self, pixels: &mut [u32], width: usize, ink: &Ink, left: &[f32]) {
        let (at, length) = (pixels.as_mut_ptr().cast(), pixels.len() as u64);
        (abi::functions().draw)(self.raw, at, length, width as u64, *ink, left.into())
    }
}

impl Clone for Text {
    fn clone(&self) -> Text {
        let raw = (abi::functions().text_share)(self.raw);
        Text { raw, lines: self.lines.clone(), from_right: self.from_right }
    }
}

impl Drop for Text {
    fn drop(&mut self) {
        (abi::functions().text_drop)(self.raw)
    }
}
