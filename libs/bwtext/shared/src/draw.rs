// SPDX-License-Identifier: MIT
//! Drawing the letters, and what goes with them.
use crate::fonts::{lock, Extra, Text};
use interface::{Ink, Mark, Shape, Underline};

impl Text {
    pub fn marks(&self) -> Vec<Mark> {
        let (b, mut marks) = (self.buffer.borrow(), vec![]);
        for (line, run) in b.layout_runs().enumerate() {
            let ends = |glyphs: &[cosmic_text::LayoutGlyph]| {
                let from = glyphs.iter().map(|g| g.x).fold(f32::MAX, f32::min);
                (from, glyphs.iter().map(|g| g.x + g.w).fold(f32::MIN, f32::max) - from)
            };
            for part in run.glyphs.chunk_by(|a, b| a.metadata == b.metadata) {
                let more = Extra::unpack(part[0].metadata);
                let ((x, w), color) = (ends(part), part[0].color_opt.map(|c| c.0));
                let area = Mark { shape: Shape::Area, line, x, y: run.line_top, w, h: run.line_height, color };
                if more.behind != 0 {
                    marks.push(Mark { color: Some(more.behind), ..area });
                }
                if more.overline {
                    marks.push(Mark { y: run.line_top - more.rise, h: 1.0, ..area });
                }
            }
            for d in run.decorations {
                // They come joined with what is between them.
                for part in run.glyphs[d.glyph_range.clone()].chunk_by(|a, b| a.metadata == b.metadata) {
                    let (more, (x, w)) = (Extra::unpack(part[0].metadata), ends(part));
                    let place = |m: &cosmic_text::DecorationMetrics| {
                        (run.line_y - more.rise - m.offset * d.font_size, (m.thickness * d.font_size).max(1.0))
                    };
                    if more.line != Underline::No {
                        let (mut y, h) = place(&d.data.underline_metrics);
                        if more.line == Underline::Low {
                            y = y.max(run.line_top + run.line_height - 2.0);
                        }
                        let shape = match more.line {
                            Underline::Double => Shape::Double,
                            Underline::Wave => Shape::Wave,
                            _ => Shape::Line,
                        };
                        let color = d.data.text_decoration.underline_color_opt.or(d.color_opt).map(|c| c.0);
                        marks.push(Mark { shape, line, x, y, w, h, color });
                    }
                    if more.strike {
                        let (y, h) = place(&d.data.strikethrough_metrics);
                        marks.push(Mark { shape: Shape::Line, line, x, y, w, h, color: d.color_opt.map(|c| c.0) });
                    }
                }
            }
        }
        marks
    }

    pub fn draw(&self, pixels: &mut [u32], width: usize, ink: &Ink, left: &[f32]) {
        let height = pixels.len().checked_div(width).unwrap_or(0);
        // Pixels are in when their middle is.
        let end = |v: f32, most: usize| (v - 0.5).ceil().clamp(0.0, most as f32) as i32;
        let [x0, y0, x1, y1] = ink.clip;
        let (x0, y0, x1, y1) = (end(x0, width), end(y0, height), end(x1, width), end(y1, height));
        let base = cosmic_text::Color::rgb(0, 0, 0);
        let (b, fonts) = (self.buffer.borrow(), &mut *lock(&self.fonts));
        for (line, run) in b.layout_runs().enumerate() {
            let x = ink.x + left.get(line).unwrap_or(&0.0);
            for g in run.glyphs {
                let color = g.color_opt.map_or(ink.color, |c| faded(c, ink.color[3]));
                let rise = Extra::unpack(g.metadata).rise;
                let at = (x * ink.scale, ((ink.y + run.line_y - rise) * ink.scale).round());
                let p = g.physical(at, ink.scale);
                let Some(image) = fonts.glyphs.get_image(&mut fonts.system, p.cache_key) else { continue };
                // Emoji come with their own colors.
                let own = matches!(image.content, cosmic_text::SwashContent::Color);
                fonts.glyphs.with_pixels(&mut fonts.system, p.cache_key, base, |gx, gy, c| {
                    let (px, py) = (p.x + gx, p.y + gy);
                    if px < x0 || py < y0 || px >= x1 || py >= y1 {
                        return;
                    }
                    let pixel = &mut pixels[py as usize * width + px as usize];
                    if own {
                        blend(pixel, faded(c, ink.color[3]), 1.0);
                    } else {
                        blend(pixel, color, f32::from(c.a()) / 255.0);
                    }
                });
            }
        }
    }
}

/// As parts from 0 to 1, less solid by as much as the text is
fn faded(c: cosmic_text::Color, by: f32) -> [f32; 4] {
    let (r, g, b, a) = c.as_rgba_tuple();
    let [r, g, b, a] = [r, g, b, a].map(|v| f32::from(v) / 255.0);
    [r, g, b, a * by]
}

fn blend(p: &mut u32, [r, g, b, a]: [f32; 4], cover: f32) {
    let a = a * cover;
    if a >= 1.0 {
        let q = |v: f32| (v * 255.0 + 0.5) as u32;
        *p = 0xff000000 | q(r) << 16 | q(g) << 8 | q(b);
    } else if a > 0.0 {
        let old = |shift: u32| (*p >> shift & 255) as f32 * (1.0 - a);
        let q = |v: f32, old: f32| (v * a * 255.0 + old + 0.5) as u32;
        *p = q(1.0, old(24)) << 24 | q(r, old(16)) << 16 | q(g, old(8)) << 8 | q(b, old(0));
    }
}

#[cfg(test)]
mod tests {
    use crate::fallback::{ASCENT, CHARACTERS, HEIGHT, PIXELS, WIDTH};
    use crate::fonts::{built_in, lock, Text};
    use interface::{Fit, Font, Ink, Shape, Span, Underline};

    fn text(what: &str, spans: &[Span]) -> Text {
        let (fonts, font) = (built_in(), Font { size: HEIGHT as f32, ..Font::default() });
        let buffer = lock(&fonts).lay_out(what, spans, &font, None, Fit::default());
        Text::new(buffer, fonts)
    }

    /// At its own size, the font has exactly the pixels it was made from.
    #[test]
    fn letters_are_sharp() {
        let (what, row) = ("Quick fox, LAZY dog: 0123456789", WIDTH.div_ceil(8));
        let width = what.len() * WIDTH;
        let mut pixels = vec![0xffffffff_u32; width * HEIGHT];
        text(what, &[]).draw(&mut pixels, width, &Ink::default(), &[]);
        for (i, c) in what.chars().enumerate() {
            let [first, _, glyph] = CHARACTERS.iter().find(|g| (g[0]..=g[1]).contains(&(c as u32))).unwrap();
            let glyph = &PIXELS[(glyph + c as u32 - first) as usize * row * HEIGHT..][..row * HEIGHT];
            for (x, y) in (0..HEIGHT).flat_map(|y| (0..WIDTH).map(move |x| (x, y))) {
                let set = glyph[y * row + x / 8] << (x % 8) & 0x80 != 0;
                let want = if set { 0xff000000 } else { 0xffffffff };
                assert_eq!(pixels[y * width + i * WIDTH + x], want, "{c} at {x}, {y}");
            }
        }
        // Not outside of where it may, or of the pixels.
        let mut pixels = vec![0; width * HEIGHT];
        let ink = Ink { x: 1.0, y: -2.0, scale: 2.0, clip: [2.0, 0.0, 9.0, 999.0], ..Ink::default() };
        text(what, &[]).draw(&mut pixels, width, &ink, &[]);
        assert!(pixels.iter().enumerate().all(|(i, p)| *p == 0 || (2..9).contains(&(i % width))));
        assert!(pixels.iter().any(|p| *p != 0));
    }

    #[test]
    fn marks() {
        let low = Span { range: 0..1, underline: Underline::Low, ..Span::default() };
        let more = Span { range: 1..3, strike: true, background: Some(7), color: Some(9), ..Span::default() };
        let marks = text("abcd", &[low, more]).marks();
        let found: Vec<_> = marks.iter().map(|m| (m.shape, m.x, m.w, m.color)).collect();
        let w = WIDTH as f32;
        let (low, strike) = ((Shape::Line, 0.0, w, None), (Shape::Line, w, 2.0 * w, Some(9)));
        assert_eq!(found, [(Shape::Area, w, 2.0 * w, Some(7)), low, strike]);
        // Below what hangs down
        assert!(marks[1].y >= ASCENT as f32);
    }
}
