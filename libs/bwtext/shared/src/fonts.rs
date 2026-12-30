// SPDX-License-Identifier: MIT
//! Fonts, and turning text into lines of glyphs.
use crate::{fallback, truetype};
use cosmic_text::{
    fontdb, Attrs, Buffer, Cursor, Ellipsize, EllipsizeHeightLimit, Family, FontSystem, Metrics, Shaping, SwashCache,
    TextDecoration, UnderlineStyle, Weight, Wrap,
};
use interface::{Cut, Fit, Font, Motion, Span, Underline};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub type Fonts = Arc<Mutex<Loaded>>;

pub struct Loaded {
    pub system: FontSystem,
    pub glyphs: SwashCache,
    /// See [`Loaded::around`].
    around: HashMap<fontdb::ID, (f32, f32)>,
    /// Only the font that is always there
    built_in: bool,
}

// The interface crate promises that threads can share them.
const _: () = {
    const fn shareable<T: Send + Sync>() {}
    shareable::<Fonts>()
};

pub fn installed() -> Fonts {
    match std::env::var_os("KNIGHT_FONTS") {
        Some(folder) => in_folder(Path::new(&folder)),
        None => some(FontSystem::new()),
    }
}

pub fn in_folder(folder: &Path) -> Fonts {
    let mut db = fontdb::Database::new();
    db.load_fonts_dir(folder);
    some(with(db))
}

pub fn built_in() -> Fonts {
    some(with(fontdb::Database::new()))
}

fn with(db: fontdb::Database) -> FontSystem {
    FontSystem::new_with_locale_and_db("en-US".into(), db)
}

/// These fonts, or the one that is always there.
fn some(mut system: FontSystem) -> Fonts {
    let built_in = system.db().is_empty();
    if built_in {
        let mut db = fontdb::Database::new();
        db.load_font_data(truetype::font());
        db.set_sans_serif_family(fallback::NAME);
        db.set_serif_family(fallback::NAME);
        db.set_monospace_family(fallback::NAME);
        system = with(db);
    }
    Arc::new(Mutex::new(Loaded { system, glyphs: SwashCache::new(), around: HashMap::new(), built_in }))
}

pub fn lock(fonts: &Mutex<Loaded>) -> MutexGuard<'_, Loaded> {
    fonts.lock().unwrap_or_else(PoisonError::into_inner)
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
    pub fn lines_of(&mut self, font: &Font) -> impl Fn(f32) -> f32 {
        let times = font.line_height;
        let own = if times.is_none() { self.around(font) } else { (0.0, 0.0) };
        let (letters, built_in) = (self.letters(), self.built_in);
        move |size| match (times, letters(size)) {
            (None, size) => (size * own.0).ceil() + (size * own.1).ceil(),
            (Some(times), least) => (size * times).round().max(if built_in { least } else { 0.0 }),
        }
    }

    /// The size that letters get instead of this one. Pixels are only sharp if they are whole ones, unless that would
    /// make letters far too large.
    fn letters(&self) -> impl Fn(f32) -> f32 {
        let (built_in, own) = (self.built_in, truetype::SIZE);
        move |size| match (size / own).round() {
            times if built_in && times > 0.0 => times * own,
            _ => size,
        }
    }

    /// How far the letters of a font go up and down, for a size of 1.
    fn around(&mut self, font: &Font) -> (f32, f32) {
        let slant = if font.italic { fontdb::Style::Italic } else { fontdb::Style::Normal };
        let families = [self.family(&font.family)];
        let weight = Weight(font.weight);
        let query = fontdb::Query { families: &families, weight, stretch: fontdb::Stretch::Normal, style: slant };
        let Some(id) = self.system.db().query(&query) else { return (0.95, 0.25) };
        *self.around.entry(id).or_insert_with(|| {
            let Some(font) = self.system.get_font(id, weight) else { return (0.95, 0.25) };
            let m = font.metrics();
            let em = f32::from(m.units_per_em);
            (m.ascent / em, -m.descent / em)
        })
    }

    pub fn lay_out(&mut self, text: &str, spans: &[Span], font: &Font, width: Option<f32>, fit: Fit) -> Buffer {
        let slant = if font.italic { cosmic_text::Style::Italic } else { cosmic_text::Style::Normal };
        let attrs = Attrs::new().family(self.family(&font.family)).weight(Weight(font.weight)).style(slant);
        let (line, letters) = (self.lines_of(font), self.letters());
        let mut b = Buffer::new(&mut self.system, Metrics::new(letters(font.size), line(font.size)));
        let wrap = width.filter(|_| fit.wrap);
        b.set_wrap(match wrap {
            Some(_) if fit.anywhere => Wrap::WordOrGlyph,
            Some(_) => Wrap::Word,
            None => Wrap::None,
        });
        b.set_size(wrap, None);
        match spans {
            [] => b.set_text(text, &attrs, Shaping::Advanced, None),
            _ => {
                // Without a span, a piece would be taken to be like the one before it.
                let rest = attrs.clone().metadata(usize::MAX);
                let families: Vec<_> =
                    spans.iter().map(|s| (!s.family.is_empty()).then(|| self.family(&s.family))).collect();
                let pieces = pieces(text, spans, &families, &attrs, font, &|size| (letters(size), line(size)));
                b.set_rich_text(pieces, &rest, Shaping::Advanced, None)
            }
        }
        b.shape_until_scroll(&mut self.system, false);
        let (Some(width), true) = (width, fit.cut != Cut::Nothing) else { return b };
        let most = if fit.wrap { fit.most } else { 1 };
        if self::width(&b) > width || most > 0 && b.layout_runs().count() > most {
            let limit = EllipsizeHeightLimit::Lines(most.max(1));
            b.set_ellipsize(match fit.cut {
                Cut::Start => Ellipsize::Start(limit),
                Cut::Middle => Ellipsize::Middle(limit),
                _ => Ellipsize::End(limit),
            });
            b.set_size(Some(width), None);
            b.shape_until_scroll(&mut self.system, false);
        }
        b
    }

    pub fn widths(&mut self, text: &str, spans: &[Span], font: &Font) -> (f32, f32) {
        let whole = width(&self.lay_out(text, spans, font, None, Fit::default()));
        // Lines also break inside of what people call a word, such as after a "/" or "-".
        let mut from = 0;
        let parts =
            unicode_linebreak::linebreaks(text).map(|(at, _)| text[std::mem::replace(&mut from, at)..at].trim_end());
        let word = parts.max_by_key(|w| w.chars().count()).unwrap_or("");
        (width(&self.lay_out(word, &[], font, None, Fit::default())).min(whole), whole)
    }
}

fn width(b: &Buffer) -> f32 {
    b.layout_runs().map(|r| r.line_w.ceil()).fold(0.0, f32::max)
}

pub struct Text {
    /// Moving the cursor needs it to be changeable, but doesn't change how it looks.
    pub buffer: RefCell<Buffer>,
    pub fonts: Fonts,
}

impl Text {
    pub fn new(buffer: Buffer, fonts: Fonts) -> Text {
        Text { buffer: RefCell::new(buffer), fonts }
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        self.buffer.borrow().hit(x, y).map(|c| (c.line, c.index))
    }

    pub fn cursor(&self, at: usize) -> f32 {
        let b = self.buffer.borrow();
        let x = b.layout_runs().next().and_then(|r| r.cursor_position(&Cursor::new(0, at)));
        x.unwrap_or(0.0)
    }

    pub fn between(&self, from: usize, to: usize) -> Vec<[f32; 2]> {
        let b = self.buffer.borrow();
        let first = b.layout_runs().next();
        let parts = first.iter().flat_map(|r| r.highlight(Cursor::new(0, from), Cursor::new(0, to)));
        parts.map(|(x, w)| [x, w]).collect()
    }

    pub fn moved(&self, from: usize, motion: Motion) -> usize {
        use cosmic_text::Motion as To;
        let to = match motion {
            Motion::Left => To::Left,
            Motion::Right => To::Right,
            Motion::LeftWord => To::LeftWord,
            Motion::RightWord => To::RightWord,
            Motion::Previous => To::Previous,
            Motion::Next => To::Next,
            Motion::PreviousWord => To::PreviousWord,
            Motion::NextWord => To::NextWord,
        };
        let mut b = self.buffer.borrow_mut();
        b.cursor_motion(&mut lock(&self.fonts).system, Cursor::new(0, from), None, to).map_or(from, |(c, _)| c.index)
    }
}

/// What glyphs carry along to where they are drawn, as cosmic-text has no
/// room for it but one number.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Extra {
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
    font: &Font,
    metrics: &dyn Fn(f32) -> (f32, f32),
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
            more.rise += s.rise * font.size;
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
            let (letters, height) = metrics(font.size * scale);
            a.metrics_opt = Some(Metrics::new(letters, (height * high.unwrap_or(1.0)).round()).into());
        }
        (&text[w[0]..w[1]], a)
    };
    ends.windows(2).map(piece).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extras_fit_into_a_number() {
        let more = Extra { behind: 0x80112233, rise: -2.5, line: Underline::Wave, overline: true, strike: false };
        assert_eq!(Extra::unpack(more.pack()), more);
        assert_eq!(Extra::unpack(usize::MAX), Extra::default());
    }

    #[test]
    fn there_is_always_a_font() {
        for fonts in [built_in(), in_folder(Path::new("/nonexistent"))] {
            let mut f = lock(&fonts);
            let (own, wide) = (truetype::SIZE, fallback::WIDTH as f32);
            let names = ["Whatever".to_string(), "monospace".into()];
            for font in [
                Font { size: own * 1.2, ..Font::default() },
                Font { size: own * 0.7, weight: 700, italic: true, family: names.into(), ..Font::default() },
            ] {
                let b = f.lay_out("Some letters, 0-9", &[], &font, None, Fit::default());
                let run = b.layout_runs().next().unwrap();
                assert!(run.glyphs.iter().all(|g| g.glyph_id != 0 && g.w == wide), "{:?}", run.glyphs);
                assert_eq!((run.line_w, run.line_height), (17.0 * wide, truetype::SIZE));
            }
        }
    }
}
