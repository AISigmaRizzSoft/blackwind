// SPDX-License-Identifier: MIT
//! Makes a TrueType font of [`fallback`], for systems without any fonts.
//!
//! That one is a list of pixels, but everything else wants outlines. So each pixel becomes a square. Then it works like
//! any other font, at any size.
use crate::fallback::{ASCENT, CHARACTERS, HEIGHT, NAME, PIXELS, WIDTH};

/// At this size, a pixel of it is a pixel.
pub const SIZE: f32 = HEIGHT as f32;

/// The side of a pixel
const UNIT: i16 = 100;
/// Bytes for a row of pixels
const ROW: usize = WIDTH.div_ceil(8);

fn glyphs() -> impl Iterator<Item = &'static [u8]> {
    PIXELS.chunks_exact(ROW * HEIGHT)
}

#[derive(Default)]
struct Table(Vec<u8>);

impl Table {
    fn u16(&mut self, all: &[u16]) -> &mut Table {
        all.iter().for_each(|v| self.0.extend(v.to_be_bytes()));
        self
    }
    fn i16(&mut self, all: &[i16]) -> &mut Table {
        all.iter().for_each(|v| self.0.extend(v.to_be_bytes()));
        self
    }
    fn u32(&mut self, all: &[u32]) -> &mut Table {
        all.iter().for_each(|v| self.0.extend(v.to_be_bytes()));
        self
    }
    fn end(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.0)
    }
}

/// Rectangles that make up a glyph: from the left and top to the right and bottom, in pixels.
fn rectangles(rows: &[u8]) -> Vec<[i16; 4]> {
    let mut all: Vec<[i16; 4]> = vec![];
    for (y, row) in rows.chunks_exact(ROW).enumerate() {
        let is_set = |x: &i16| row[*x as usize / 8] << (x % 8) & 0x80 != 0;
        let (y, mut x) = (y as i16, 0);
        while x < WIDTH as i16 {
            let length = (x..WIDTH as i16).take_while(is_set).count() as i16;
            if length > 0 {
                // The same as in the row above only makes that one higher.
                match all.iter_mut().find(|r| (r[0], r[2], r[3]) == (x, x + length, y)) {
                    Some(r) => r[3] = y + 1,
                    None => all.push([x, y, x + length, y + 1]),
                }
            }
            x += length.max(1);
        }
    }
    all
}

fn outline(rows: &[u8]) -> Vec<u8> {
    let all = rectangles(rows);
    if all.is_empty() {
        return vec![];
    }
    let edge = |i: usize, best: fn(i16, i16) -> i16| all.iter().map(|r| r[i]).reduce(best).unwrap_or(0);
    let up = |y: i16| (ASCENT as i16 - y) * UNIT;
    let mut t = Table::default();
    let (left, right) = (edge(0, i16::min) * UNIT, edge(2, i16::max) * UNIT);
    t.i16(&[all.len() as i16, left, up(edge(3, i16::max)), right, up(edge(1, i16::min))]);
    let ends: Vec<u16> = (0..all.len() as u16).map(|i| i * 4 + 3).collect();
    t.u16(&ends);
    // No instructions, and all points are corners.
    t.u16(&[0]);
    t.0.resize(t.0.len() + all.len() * 4, 1);
    let points = all.iter().flat_map(|&[x0, y0, x1, y1]| [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]);
    let (across, along): (Vec<_>, Vec<_>) = points.map(|(x, y)| (x * UNIT, up(y))).unzip();
    for places in [across, along] {
        let mut before = 0;
        let steps: Vec<i16> = places.iter().map(|p| p - std::mem::replace(&mut before, *p)).collect();
        t.i16(&steps);
    }
    t.0.resize(t.0.len().next_multiple_of(4), 0);
    t.end()
}

/// The whole font, as it would be in a file.
pub fn font() -> Vec<u8> {
    let count = glyphs().count() as u16;
    let (mut glyf, mut loca) = (vec![], vec![0]);
    for rows in glyphs() {
        glyf.extend(outline(rows));
        loca.push(glyf.len() as u32);
    }
    let (wide, em) = (WIDTH as u16 * UNIT as u16, HEIGHT as u16 * UNIT as u16);
    let (ascent, descent) = (ASCENT as i16 * UNIT, (ASCENT as i16 - HEIGHT as i16) * UNIT);
    let mut t = Table::default();

    t.u16(&[0, 1, 3, 10]).u32(&[12]).u16(&[12, 0]);
    t.u32(&[16 + 12 * CHARACTERS.len() as u32, 0, CHARACTERS.len() as u32]);
    t.u32(CHARACTERS.as_flattened());
    let cmap = t.end();

    t.u32(&[0x10000, 0x10000, 0, 0x5f0f3cf5]).u16(&[0b11, em]).u32(&[0; 4]);
    let head = t.i16(&[0, descent, wide as i16, ascent, 0, 6, 2, 1, 0]).end();
    t.u32(&[0x10000]).i16(&[ascent, descent, 0, wide as i16, 0, 0, wide as i16, 1, 0, 0, 0, 0, 0, 0, 0]);
    let hhea = t.u16(&[1]).end();
    // One width for all, and then only where each begins.
    t.u16(&[wide]);
    glyphs().for_each(|rows| {
        let left = rectangles(rows).iter().map(|r| r[0]).min().unwrap_or(0);
        t.i16(&[left * UNIT]);
    });
    let hmtx = t.end();
    let most = glyphs().map(|rows| rectangles(rows).len()).max().unwrap_or(0) as u16;
    let maxp = t.u32(&[0x10000]).u16(&[count, most * 4, most, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0]).end();

    let names = [(1, NAME), (2, "Regular"), (4, NAME), (6, NAME)];
    t.u16(&[0, names.len() as u16, 6 + 12 * names.len() as u16]);
    let mut text = Table::default();
    for (what, name) in names {
        let name: Vec<u16> = name.encode_utf16().collect();
        t.u16(&[3, 1, 0x409, what, name.len() as u16 * 2, text.0.len() as u16]);
        text.u16(&name);
    }
    t.0.extend(text.end());
    let name = t.end();

    // Normal weight and width. The line through letters is at a third of their height.
    t.u16(&[0, wide, 400, 5, 0]).i16(&[0, 0, 0, 0, 0, 0, 0, 0, UNIT, (ASCENT as i16 + 1) / 3 * UNIT, 0]);
    t.u16(&[0; 5]).u32(&[0; 4]).u32(&[0x20202020]).u16(&[0x40, 0x20, 0xffff]);
    let os2 = t.i16(&[ascent, descent, 0, ascent, -descent]).end();
    let post = t.u32(&[0x30000, 0]).i16(&[0, UNIT]).u32(&[1, 0, 0, 0, 0]).end();
    let loca = t.u32(&loca).end();

    let tables = [
        (b"OS/2", os2),
        (b"cmap", cmap),
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", hmtx),
        (b"loca", loca),
        (b"maxp", maxp),
        (b"name", name),
        (b"post", post),
    ];
    let mut at = 12 + 16 * tables.len() as u32;
    t.u32(&[0x10000]).u16(&[tables.len() as u16, 128, 3, tables.len() as u16 * 16 - 128]);
    let mut content = vec![];
    for (tag, table) in tables {
        let length = table.len() as u32;
        let mut table = table;
        table.resize(table.len().next_multiple_of(4), 0);
        let sum = table.as_chunks().0.iter().fold(0, |s: u32, c| s.wrapping_add(u32::from_be_bytes(*c)));
        t.0.extend(tag);
        t.u32(&[sum, at, length]);
        at += table.len() as u32;
        content.extend(table);
    }
    t.0.extend(content);
    t.end()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangles_cover_the_pixels() {
        for (i, rows) in glyphs().enumerate() {
            let area: i16 = rectangles(rows).iter().map(|r| (r[2] - r[0]) * (r[3] - r[1])).sum();
            assert_eq!(area as u32, rows.iter().map(|r| r.count_ones()).sum(), "glyph {i}");
        }
    }

    /// The parts of the module have to agree with each other.
    #[test]
    fn characters_have_glyphs() {
        assert!(PIXELS.len().is_multiple_of(ROW * HEIGHT) && (1..=HEIGHT).contains(&ASCENT));
        let count = glyphs().count() as u32;
        assert!(CHARACTERS.iter().all(|[first, last, glyph]| first <= last && glyph + last - first < count));
        assert!(CHARACTERS.windows(2).all(|c| c[0][1] < c[1][0]));
    }
}
