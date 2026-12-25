// SPDX-License-Identifier: MIT
//! Fonts, and turning text into lines of glyphs.
use crate::driven::{Cut, Lines, Span, Underline};
use crate::style::{Style, NORMAL};
use cosmic_text::{
    fontdb, Attrs, Buffer, Ellipsize, EllipsizeHeightLimit, Family, FontSystem, Metrics, Shaping, SwashCache,
    TextDecoration, UnderlineStyle, Weight, Wrap,
};
use std::cell::{RefCell, RefMut};
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

/// Copies share the same fonts, so that a program's windows don't each load
/// them.
#[derive(Clone)]
pub struct Fonts(Rc<RefCell<Loaded>>);

pub(crate) struct Loaded {
    pub system: FontSystem,
    pub glyphs: SwashCache,
    /// See [`Loaded::around`].
    around: HashMap<fontdb::ID, (f32, f32)>,
}

impl Fonts {
    /// All fonts installed on this system, or None if there are none. Slow, so
    /// do it once per program.
    pub fn installed() -> Option<Fonts> {
        Fonts::from_system(FontSystem::new())
    }

    fn from_system(system: FontSystem) -> Option<Fonts> {
        (!system.db().is_empty())
            .then(|| Fonts(Rc::new(RefCell::new(Loaded { system, glyphs: SwashCache::new(), around: HashMap::new() }))))
    }

    /// Only the fonts in a folder. The result looks the same everywhere.
    pub fn in_folder(folder: &Path) -> Option<Fonts> {
        let mut db = fontdb::Database::new();
        db.load_fonts_dir(folder);
        Fonts::from_system(FontSystem::new_with_locale_and_db("en-US".into(), db))
    }

    pub(crate) fn get(&self) -> RefMut<'_, Loaded> {
        self.0.borrow_mut()
    }
}

impl Loaded {
    /// The first family that exists.
    fn family<'a>(&self, wanted: &'a [String]) -> Family<'a> {
        let exists =
            |name: &str| self.system.db().faces().any(|f| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)));
        for name in wanted {
            match name.as_str() {
                "monospace" => return Family::Monospace,
                "serif" => return Family::Serif,
                "sans-serif" | "system-ui" => break,
                n if exists(n) => return Family::Name(n),
                _ => {}
            }
        }
        for name in ["Inter", "Cantarell", "Noto Sans", "DejaVu Sans"] {
            if exists(name) {
                return Family::Name(name);
            }
        }
        Family::SansSerif
    }

    /// How high lines are for letters of a size.
    pub(crate) fn lines_of(&mut self, style: &Style) -> impl Fn(f32) -> f32 {
        let times = style.line_height;
        let own = if times == NORMAL { self.around(style) } else { (0.0, 0.0) };
        move |size| match times {
            NORMAL => (size * own.0).ceil() + (size * own.1).ceil(),
            _ => (size * times).round(),
        }
    }

    /// How far the letters of a font go up and down, for a size of 1.
    fn around(&mut self, style: &Style) -> (f32, f32) {
        let slant = if style.italic { fontdb::Style::Italic } else { fontdb::Style::Normal };
        let families = [self.family(&style.font_family)];
        let weight = Weight(style.font_weight);
        let query = fontdb::Query { families: &families, weight, stretch: fontdb::Stretch::Normal, style: slant };
        let Some(id) = self.system.db().query(&query) else { return (0.95, 0.25) };
        *self.around.entry(id).or_insert_with(|| {
            let Some(font) = self.system.get_font(id, weight) else { return (0.95, 0.25) };
            let m = font.metrics();
            let em = f32::from(m.units_per_em);
            (m.ascent / em, -m.descent / em)
        })
    }

    /// Lay out text in lines of at most this width.
    pub(crate) fn layout(&mut self, text: &str, spans: &[Span], style: &Style, width: Option<f32>) -> Buffer {
        let family = self.family(&style.font_family);
        let slant = if style.italic { cosmic_text::Style::Italic } else { cosmic_text::Style::Normal };
        let attrs = Attrs::new().family(family).weight(Weight(style.font_weight)).style(slant);
        let line = self.lines_of(style);
        let metrics = Metrics::new(style.font_size, line(style.font_size));
        let mut buffer = Buffer::new(&mut self.system, metrics);
        buffer.set_wrap(if width.is_some() { Wrap::WordOrGlyph } else { Wrap::None });
        buffer.set_size(width, None);
        match spans {
            [] => buffer.set_text(text, &attrs, Shaping::Advanced, None),
            _ => {
                // Without a span, a piece would be taken to be like the one before it.
                let rest = attrs.clone().metadata(usize::MAX);
                let families: Vec<_> =
                    spans.iter().map(|s| (!s.family.is_empty()).then(|| self.family(&s.family))).collect();
                let pieces = pieces(text, spans, &families, &attrs, style, &line);
                buffer.set_rich_text(pieces, &rest, Shaping::Advanced, None)
            }
        }
        buffer.shape_until_scroll(&mut self.system, false);
        buffer
    }

    /// Text for a toolkit that says in detail what it wants.
    pub(crate) fn layout_lines(
        &mut self,
        text: &str,
        spans: &[Span],
        style: &Style,
        width: Option<f32>,
        how: &Lines,
    ) -> Buffer {
        let wrap = how.wrap.then_some(width).flatten();
        let mut b = self.layout(text, spans, style, wrap);
        if how.wrap && !how.anywhere {
            b.set_wrap(Wrap::Word);
        }
        let (Some(width), true) = (width, how.cut != Cut::Nothing) else {
            b.shape_until_scroll(&mut self.system, false);
            return b;
        };
        let most = if how.wrap { how.most } else { 1 };
        let rows = b.layout_runs().count();
        if size(&b).0 > width || most > 0 && rows > most {
            let limit = EllipsizeHeightLimit::Lines(most.max(1));
            b.set_ellipsize(match how.cut {
                Cut::Start => Ellipsize::Start(limit),
                Cut::Middle => Ellipsize::Middle(limit),
                _ => Ellipsize::End(limit),
            });
            b.set_size(Some(width), None);
        }
        b.shape_until_scroll(&mut self.system, false);
        b
    }

    /// One line, with an ellipsis if it is too long.
    pub(crate) fn layout_cut(&mut self, text: &str, style: &Style, width: f32) -> Buffer {
        let mut b = self.layout(text, &[], style, None);
        if size(&b).0 > width {
            b.set_ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1)));
            b.set_size(Some(width), None);
            b.shape_until_scroll(&mut self.system, false);
        }
        b
    }

    /// Width of the longest word, and of the text without line breaks added.
    pub(crate) fn widths(&mut self, text: &str, spans: &[Span], style: &Style) -> (f32, f32) {
        let whole = size(&self.layout(text, spans, style, None)).0;
        // Lines also break inside of what people call a word, such as after a "/" or "-".
        let mut from = 0;
        let parts =
            unicode_linebreak::linebreaks(text).map(|(at, _)| text[std::mem::replace(&mut from, at)..at].trim_end());
        let word = parts.max_by_key(|w| w.chars().count()).unwrap_or("");
        (size(&self.layout(word, &[], style, None)).0.min(whole), whole)
    }
}

/// What glyphs carry along to where they are drawn, as cosmic-text has no
/// room for it but one number.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct Extra {
    pub behind: u32,
    pub rise: f32,
    pub line: Underline,
    pub overline: bool,
    pub strike: bool,
}

impl Extra {
    pub fn pack(self) -> usize {
        let rise = ((self.rise * 8.0).round() as i16 as u16 as u64) << 32;
        let lines = self.line as u64 | u64::from(self.overline) << 3 | u64::from(self.strike) << 4;
        (u64::from(self.behind) | rise | lines << 48) as usize
    }

    pub fn unpack(v: usize) -> Extra {
        // The rest of a text that has spans, see [`Loaded::layout`]
        if v == usize::MAX {
            return Extra::default();
        }
        let v = v as u64;
        Extra {
            behind: v as u32,
            rise: f32::from((v >> 32) as u16 as i16) / 8.0,
            line: match v >> 48 & 7 {
                1 => Underline::Single,
                2 => Underline::Double,
                3 => Underline::Low,
                4 => Underline::Wave,
                _ => Underline::No,
            },
            overline: v >> 51 & 1 != 0,
            strike: v >> 52 & 1 != 0,
        }
    }
}

/// A text in pieces that look the same. Later spans count more.
fn pieces<'a>(
    text: &'a str,
    spans: &[Span],
    families: &[Option<Family<'a>>],
    attrs: &Attrs<'a>,
    style: &Style,
    height: &dyn Fn(f32) -> f32,
) -> Vec<(&'a str, Attrs<'a>)> {
    let mut ends: Vec<usize> = spans.iter().flat_map(|s| [s.range.start, s.range.end]).chain([0, text.len()]).collect();
    ends.retain(|e| text.is_char_boundary(*e));
    ends.sort_unstable();
    ends.dedup();
    let piece = |w: &[usize]| {
        let (mut a, mut scale, mut high, mut more) = (attrs.clone(), 1.0, None, Extra::default());
        let mut line = TextDecoration::new();
        let here = spans.iter().zip(families).filter(|(s, _)| s.range.start <= w[0] && s.range.end >= w[1]);
        for (s, family) in here {
            a.weight = s.weight.map_or(a.weight, Weight);
            if let Some(i) = s.italic {
                a.style = if i { cosmic_text::Style::Italic } else { cosmic_text::Style::Normal };
            }
            a.family = family.unwrap_or(a.family);
            if s.underline != Underline::No {
                more.line = s.underline;
                line.underline = UnderlineStyle::Single;
                line.underline_color_opt = s.underline_color.map(cosmic_text::Color);
            }
            more.overline |= s.overline;
            more.rise += s.rise * style.font_size;
            if s.spacing != 0.0 {
                a = a.letter_spacing(s.spacing);
            }
            high = s.high.or(high);
            line.strikethrough |= s.strike;
            more.strike |= s.strike;
            scale *= s.scale.unwrap_or(1.0);
            if let Some(c) = s.color {
                a.color_opt = Some(cosmic_text::Color(c));
            }
            if let Some(c) = s.background {
                more.behind = c;
            }
        }
        a.text_decoration = line;
        a.metadata = more.pack();
        if scale != 1.0 || high.is_some() {
            let size = style.font_size * scale;
            a.metrics_opt = Some(Metrics::new(size, (height(size) * high.unwrap_or(1.0)).round()).into());
        }
        (&text[w[0]..w[1]], a)
    };
    ends.windows(2).map(piece).collect()
}

pub(crate) fn size(b: &Buffer) -> (f32, f32) {
    b.layout_runs().fold((0.0, 0.0), |(w, h), r| (r.line_w.ceil().max(w), h + r.line_height))
}
