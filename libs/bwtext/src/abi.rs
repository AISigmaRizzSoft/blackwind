// SPDX-License-Identifier: MIT
//! What crosses between programs and `libbwtext.so`. Programs use the rest of this crate instead.
use crate::{Cut, Fit, Font, Ink, Line, Mark, Motion, Shape, Span, Underline};
use stabby::{string::String as SString, vec::Vec as SVec};
use std::sync::OnceLock;

#[stabby::stabby]
pub struct Functions {
    pub fonts_installed: extern "C" fn() -> *mut (),
    /// The folder's name in the system's own form
    pub fonts_in_folder: extern "C" fn(SVec<u8>) -> *mut (),
    pub fonts_built_in: extern "C" fn() -> *mut (),
    pub fonts_share: extern "C" fn(*mut ()) -> *mut (),
    pub fonts_drop: extern "C" fn(*mut ()),
    pub widths: extern "C" fn(*mut (), SString, SVec<Part>, Letters) -> Widths,
    pub line_height: extern "C" fn(*mut (), Letters) -> f32,
    pub lay_out: extern "C" fn(*mut (), SString, SVec<Part>, Letters, Fitting) -> Made,
    pub text_share: extern "C" fn(*mut ()) -> *mut (),
    pub text_drop: extern "C" fn(*mut ()),
    /// One place or none: the line and what comes before it there
    pub hit: extern "C" fn(*mut (), f32, f32) -> SVec<[u64; 2]>,
    pub cursor: extern "C" fn(*mut (), u64) -> f32,
    pub between: extern "C" fn(*mut (), u64, u64) -> SVec<[f32; 2]>,
    pub moved: extern "C" fn(*mut (), u64, Motion) -> u64,
    pub marks: extern "C" fn(*mut ()) -> SVec<Marked>,
    /// Pixels, how many, and how many in a row
    pub draw: extern "C" fn(*mut (), *mut (), u64, u64, Ink, SVec<f32>),
}

impl bw_abi::Library for Functions {
    const NAME: &'static str = "bwtext";
    const MAJOR: u32 = 1;
}

static LOADED: OnceLock<&'static Functions> = OnceLock::new();

pub(crate) fn functions() -> &'static Functions {
    LOADED.get_or_init(bw_abi::load)
}

/// Load the library now, for those who can go on without it. Otherwise programs end if it can't be used.
pub fn ready() -> Result<(), String> {
    if LOADED.get().is_none() {
        let _ = LOADED.set(bw_abi::try_load()?);
    }
    Ok(())
}

fn names(of: &[String]) -> SVec<SString> {
    of.iter().map(|s| s.as_str().into()).collect()
}

/// A [`Font`]
#[stabby::stabby]
pub struct Letters {
    family: SVec<SString>,
    size: f32,
    /// 0 if as the font has it
    line_height: f32,
    weight: u16,
    italic: bool,
}

impl From<&Font> for Letters {
    fn from(f: &Font) -> Letters {
        let line_height = f.line_height.unwrap_or(0.0);
        Letters { family: names(&f.family), size: f.size, line_height, weight: f.weight, italic: f.italic }
    }
}

impl From<&Letters> for Font {
    fn from(l: &Letters) -> Font {
        let line_height = (l.line_height != 0.0).then_some(l.line_height);
        let family = l.family.iter().map(|s| s.to_string()).collect();
        Font { family, size: l.size, line_height, weight: l.weight, italic: l.italic }
    }
}

const UNDERLINES: [Underline; 5] =
    [Underline::No, Underline::Single, Underline::Double, Underline::Low, Underline::Wave];

/// A [`Span`]. Bits in `has` say which of the values that may be missing are there.
#[stabby::stabby]
pub struct Part {
    from: u64,
    to: u64,
    family: SVec<SString>,
    rise: f32,
    spacing: f32,
    high: f32,
    scale: f32,
    underline_color: u32,
    color: u32,
    background: u32,
    weight: u16,
    has: u8,
    underline: u8,
    italic: bool,
    strike: bool,
    overline: bool,
}

pub(crate) fn spans(of: &[Span]) -> SVec<Part> {
    let part = |s: &Span| {
        let has = [
            s.weight.is_some(),
            s.italic.is_some(),
            s.underline_color.is_some(),
            s.high.is_some(),
            s.scale.is_some(),
            s.color.is_some(),
            s.background.is_some(),
        ];
        Part {
            from: s.range.start as u64,
            to: s.range.end as u64,
            family: names(&s.family),
            rise: s.rise,
            spacing: s.spacing,
            high: s.high.unwrap_or_default(),
            scale: s.scale.unwrap_or_default(),
            underline_color: s.underline_color.unwrap_or_default(),
            color: s.color.unwrap_or_default(),
            background: s.background.unwrap_or_default(),
            weight: s.weight.unwrap_or_default(),
            has: has.iter().enumerate().map(|(i, h)| u8::from(*h) << i).sum(),
            underline: s.underline as u8,
            italic: s.italic.unwrap_or_default(),
            strike: s.strike,
            overline: s.overline,
        }
    };
    of.iter().map(part).collect()
}

impl From<&Part> for Span {
    fn from(p: &Part) -> Span {
        let has = |bit: u8| p.has >> bit & 1 != 0;
        Span {
            range: p.from as usize..p.to as usize,
            weight: has(0).then_some(p.weight),
            italic: has(1).then_some(p.italic),
            family: p.family.iter().map(|s| s.to_string()).collect(),
            underline: UNDERLINES.get(p.underline as usize).copied().unwrap_or_default(),
            underline_color: has(2).then_some(p.underline_color),
            strike: p.strike,
            overline: p.overline,
            rise: p.rise,
            spacing: p.spacing,
            high: has(3).then_some(p.high),
            scale: has(4).then_some(p.scale),
            color: has(5).then_some(p.color),
            background: has(6).then_some(p.background),
        }
    }
}

const CUTS: [Cut; 4] = [Cut::Nothing, Cut::Start, Cut::Middle, Cut::End];

/// A [`Fit`], and the width if `bound`
#[stabby::stabby]
pub struct Fitting {
    most: u64,
    width: f32,
    bound: bool,
    wrap: bool,
    anywhere: bool,
    cut: u8,
}

impl Fitting {
    pub(crate) fn new(width: Option<f32>, f: Fit) -> Fitting {
        let (bound, width) = (width.is_some(), width.unwrap_or_default());
        Fitting { most: f.most as u64, width, bound, wrap: f.wrap, anywhere: f.anywhere, cut: f.cut as u8 }
    }

    pub fn get(&self) -> (Option<f32>, Fit) {
        let cut = CUTS.get(self.cut as usize).copied().unwrap_or_default();
        let fit = Fit { wrap: self.wrap, anywhere: self.anywhere, cut, most: self.most as usize };
        (self.bound.then_some(self.width), fit)
    }
}

#[stabby::stabby]
pub struct Widths {
    pub word: f32,
    pub whole: f32,
}

/// A text that was laid out
#[stabby::stabby]
pub struct Made {
    pub raw: *mut (),
    pub lines: SVec<Line>,
    pub from_right: bool,
}

/// A [`Mark`]
#[stabby::stabby]
pub struct Marked {
    line: u64,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    color: u32,
    colored: bool,
    shape: Shape,
}

impl From<Mark> for Marked {
    fn from(m: Mark) -> Marked {
        let (colored, color) = (m.color.is_some(), m.color.unwrap_or_default());
        Marked { line: m.line as u64, x: m.x, y: m.y, w: m.w, h: m.h, color, colored, shape: m.shape }
    }
}

impl From<&Marked> for Mark {
    fn from(m: &Marked) -> Mark {
        let color = m.colored.then_some(m.color);
        Mark { shape: m.shape, line: m.line as usize, x: m.x, y: m.y, w: m.w, h: m.h, color }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_arrive_as_they_were() {
        let all = Span {
            range: 1..5,
            weight: Some(700),
            italic: Some(false),
            family: vec!["A".into(), "é".into()],
            underline: Underline::Wave,
            underline_color: Some(1),
            strike: true,
            overline: true,
            rise: -0.5,
            spacing: 0.25,
            high: Some(1.5),
            scale: Some(0.8),
            color: Some(2),
            background: Some(3),
        };
        let given = [all, Span::default(), Span { color: Some(0), ..Span::default() }];
        assert_eq!(spans(&given).iter().map(Span::from).collect::<Vec<_>>(), given);
        for cut in CUTS {
            let fit = Fit { wrap: true, anywhere: false, cut, most: 3 };
            assert_eq!(Fitting::new(Some(2.0), fit).get(), (Some(2.0), fit));
        }
        assert_eq!(Fitting::new(None, Fit::default()).get().0, None);
        let font = Font { family: vec!["B".into()], line_height: Some(1.2), italic: true, ..Font::default() };
        assert_eq!(Font::from(&Letters::from(&font)), font);
    }
}
