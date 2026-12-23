// SPDX-License-Identifier: MIT
//! Fonts, and turning text into lines of glyphs.
use crate::style::Style;
use cosmic_text::{fontdb, Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, Weight, Wrap};
use std::path::Path;

pub struct Fonts {
    pub(crate) system: FontSystem,
    pub(crate) glyphs: SwashCache,
}

impl Fonts {
    /// All fonts installed on this system, or None if there are none. Slow, so
    /// do it once per program.
    pub fn installed() -> Option<Fonts> {
        Fonts::from_system(FontSystem::new())
    }

    fn from_system(system: FontSystem) -> Option<Fonts> {
        (!system.db().is_empty()).then(|| Fonts { system, glyphs: SwashCache::new() })
    }

    /// Only the fonts in a folder. The result looks the same everywhere.
    pub fn in_folder(folder: &Path) -> Option<Fonts> {
        let mut db = fontdb::Database::new();
        db.load_fonts_dir(folder);
        Fonts::from_system(FontSystem::new_with_locale_and_db("en-US".into(), db))
    }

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

    /// Lay out text in lines of at most this width.
    pub(crate) fn layout(&mut self, text: &str, style: &Style, width: Option<f32>) -> Buffer {
        let family = self.family(&style.font_family);
        let slant = if style.italic { cosmic_text::Style::Italic } else { cosmic_text::Style::Normal };
        let attrs = Attrs::new().family(family).weight(Weight(style.font_weight)).style(slant);
        let metrics = Metrics::new(style.font_size, (style.font_size * style.line_height).round());
        let mut buffer = Buffer::new(&mut self.system, metrics);
        buffer.set_wrap(if width.is_some() { Wrap::WordOrGlyph } else { Wrap::None });
        buffer.set_size(width, None);
        buffer.set_text(text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.system, false);
        buffer
    }

    /// Width of the longest word, and of the text without line breaks added.
    pub(crate) fn widths(&mut self, text: &str, style: &Style) -> (f32, f32) {
        let whole = size(&self.layout(text, style, None)).0;
        let word = text.split_whitespace().max_by_key(|w| w.chars().count()).unwrap_or("");
        (size(&self.layout(word, style, None)).0.min(whole), whole)
    }
}

pub(crate) fn size(b: &Buffer) -> (f32, f32) {
    b.layout_runs().fold((0.0, 0.0), |(w, h), r| (r.line_w.ceil().max(w), h + r.line_height))
}
