// SPDX-License-Identifier: MIT
//! The font for systems without any: the traditional 6 by 13 `fixed` of X servers, which is in the public domain.
//!
//! It is a list of pixels, but everything else wants outlines. So this makes a TrueType font of it, in which each
//! pixel is a square. Then it works like any other font, at any size.

pub const NAME: &str = "Fixed";
/// At this size, a pixel of it is a pixel.
pub const SIZE: f32 = ROWS as f32;

const WIDTH: u16 = 6;
const ROWS: usize = 13;
/// Rows above the line that letters stand on
const ASCENT: i16 = 11;
/// The side of a pixel
const UNIT: i16 = 100;

/// Characters with their pixels. A row is a byte, of which the highest bit is the leftmost pixel.
fn characters() -> impl Iterator<Item = (u16, &'static [u8])> {
    let all = include_bytes!("fixed.bin").as_chunks::<{ ROWS + 2 }>().0;
    all.iter().map(|c| (u16::from_le_bytes([c[0], c[1]]), &c[2..]))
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

/// Rectangles that make up a character: from the left and top to the right and bottom, in pixels.
fn rectangles(rows: &[u8]) -> Vec<[i16; 4]> {
    let mut all: Vec<[i16; 4]> = vec![];
    for (y, row) in rows.iter().enumerate() {
        let (y, mut x) = (y as i16, 0);
        while x < 8 {
            let length = (row << x).leading_ones() as i16;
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
    let up = |y: i16| (ASCENT - y) * UNIT;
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
    let mut all: Vec<_> = characters().collect();
    // The first glyph is for what is missing.
    all.sort_by_key(|c| c.0);
    let count = all.len() as u16;
    let (mut glyf, mut loca) = (vec![], vec![0]);
    for (_, rows) in &all {
        glyf.extend(outline(rows));
        loca.push(glyf.len() as u32);
    }
    let (wide, em) = (WIDTH * UNIT as u16, ROWS as u16 * UNIT as u16);
    let (ascent, descent) = (ASCENT * UNIT, (ASCENT - ROWS as i16) * UNIT);
    let mut t = Table::default();

    let codes: Vec<(u32, u32)> =
        all.iter().enumerate().filter(|(_, c)| c.0 != 0).map(|(i, c)| (c.0.into(), i as u32)).collect();
    t.u16(&[0, 1, 3, 10]).u32(&[12]).u16(&[12, 0]);
    t.u32(&[16 + 12 * codes.len() as u32, 0, codes.len() as u32]);
    let codes: Vec<u32> = codes.iter().flat_map(|(code, glyph)| [*code, *code, *glyph]).collect();
    t.u32(&codes);
    let cmap = t.end();

    t.u32(&[0x10000, 0x10000, 0, 0x5f0f3cf5]).u16(&[0b11, em]).u32(&[0; 4]);
    let head = t.i16(&[0, descent, wide as i16, ascent, 0, 6, 2, 1, 0]).end();
    t.u32(&[0x10000]).i16(&[ascent, descent, 0, wide as i16, 0, 0, wide as i16, 1, 0, 0, 0, 0, 0, 0, 0]);
    let hhea = t.u16(&[1]).end();
    // One width for all, and then only where each begins.
    t.u16(&[wide]);
    all.iter().for_each(|(_, rows)| {
        let left = rectangles(rows).iter().map(|r| r[0]).min().unwrap_or(0);
        t.i16(&[left * UNIT]);
    });
    let hmtx = t.end();
    let most = all.iter().map(|(_, rows)| rectangles(rows).len()).max().unwrap_or(0) as u16;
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

    // Normal weight and width. The line through letters is above the third pixel.
    t.u16(&[0, wide, 400, 5, 0]).i16(&[0, 0, 0, 0, 0, 0, 0, 0, UNIT, 4 * UNIT, 0]);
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
        assert_eq!(rectangles(&[0b1100_0100, 0b1100_0100, 0b1111_1100]), [[0, 0, 2, 2], [5, 0, 6, 2], [0, 2, 6, 3]]);
        assert!(rectangles(&[0; ROWS]).is_empty());
        for (code, rows) in characters() {
            let area: i16 = rectangles(rows).iter().map(|r| (r[2] - r[0]) * (r[3] - r[1])).sum();
            assert_eq!(area as u32, rows.iter().map(|r| r.count_ones()).sum(), "{code:#x}");
        }
    }
}
